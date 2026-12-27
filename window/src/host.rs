//! What the shell's panels get from the window: the tabs' own views in the places they leave for them
//! ([`SurfaceHost`]), the core's link and the actions ([`HostApi`]); and what command an action is.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use deckhand_core_client::env::Env;
use deckhand_kit::{ActionSpec, KitThemeExt as _};
use deckhand_protocol::command::Command;
use deckhand_protocol::command::files::FileMove;
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::PaneId;
use deckhand_shell::{Chosen, Copied, End, Finds, HostApi, Origin, Request, SAVE_AND_RENAME, SET_EDITOR, SurfaceHost, SurfaceKind, SurfaceMount};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Bounds, Context, Entity, EntityId, PathPromptOptions, Pixels, SharedString, Size, WeakEntity, Window, anchored, canvas, deferred, div, px};
use serde_json::{Value, json};

use crate::app::{After, DeckhandApp, NOT_YET};
use crate::commands::SETTINGS_FILES;
use crate::rename;
use crate::surfaces::{CommitFile, Surfaces, SurfacesEvent};

/// How long a secret stays on the clipboard.
const SECRET_FOR: Duration = Duration::from_secs(60);

pub struct Host {
    /// Set once the app is there: scripts start before it.
    app: RefCell<WeakEntity<DeckhandApp>>,
    places: RefCell<Option<Rc<Places>>>,
    look: crate::look::Look,
    pub replace: crate::replace::Replace,
    git: crate::git::act::Acts,
}

impl Host {
    pub fn new() -> Self {
        let look = crate::look::Look::default();
        let replace = crate::replace::Replace::new(look.plan.clone());
        Self { app: RefCell::new(WeakEntity::new_invalid()), places: RefCell::default(), look, replace, git: crate::git::act::Acts::default() }
    }

    /// Once whatever runs now is done: a script asks in the middle of an update.
    fn in_app(&self, cx: &mut App, f: impl FnOnce(&mut DeckhandApp, &mut Context<DeckhandApp>) + 'static) {
        let app = self.app.borrow().clone();
        cx.defer(move |cx| drop(app.update(cx, f)));
    }

    /// A script's command goes to the core, or not: each has one end.
    fn forward(&self, id: u64, origin: Origin, command: Command, cx: &mut App) {
        self.in_app(cx, move |app, cx| app.asks_for(id, origin, command, cx));
    }

    /// A move, once no unsaved text is in its way ([`rename`]). `save`: once that is saved.
    fn moves(&self, id: u64, origin: Origin, command: FileMove, save: bool, cx: &mut App) {
        let surfaces = self.places.borrow().as_ref().map(|places| places.surfaces.clone());
        let Some(surfaces) = surfaces.filter(|surfaces| rename::may_wait(surfaces, cx)) else { return self.forward(id, origin, command.into(), cx) };
        let app = self.app.borrow().clone();
        cx.spawn(async move |cx| {
            let ready = rename::ready(&surfaces, command.from.as_str().into(), save, cx).await;
            app.update(cx, |app, cx| match ready {
                Ok(()) => app.asks_for(id, origin, command.into(), cx),
                Err(refused) => app.ends(id, refused, cx),
            })
        })
        .detach();
    }

    pub fn set_app(&self, app: WeakEntity<DeckhandApp>) {
        *self.app.borrow_mut() = app;
    }

    pub fn set_places(&self, places: Rc<Places>) {
        *self.places.borrow_mut() = Some(places);
    }
}

impl HostApi for Host {
    /// (What no script may send at all isn't handed on by the shell: `deckhand_shell::is_never_a_scripts`.)
    fn send(&self, id: u64, request: Request, cx: &mut App) {
        let origin = request.origin();
        match request {
            Request::Command { command, .. } => match *command {
                Command::FileMove(it) => self.moves(id, origin, it, false, cx),
                ends @ (Command::Quit(_) | Command::UpdateInstall(_)) => self.in_app(cx, move |app, cx| {
                    if app.asks_first(&ends, After::Script(id), &origin, cx) {
                        return; // (its end comes with the user's answer)
                    }
                    app.asks_for(id, origin, ends, cx);
                }),
                command => self.forward(id, origin, command, cx),
            },
            Request::ModAction(call) => self.forward(id, origin, call.into(), cx),
            Request::OfTheWindow { command, .. } if command["type"] == SET_EDITOR => self.in_app(cx, move |app, cx| {
                let over = move |app: &mut DeckhandApp, done: Result<(), String>, cx: &mut Context<DeckhandApp>| {
                    app.ends(id, done.map_or_else(|why| Refusal::new(ErrorCode::NotNow, why).into(), |()| End::Ok(json!({}))), cx);
                };
                app.set_editor(&command, over, cx);
            }),
            Request::OfTheWindow { mut command, .. } if command["type"] == SAVE_AND_RENAME => {
                command["type"] = "file.move".into();
                match serde_json::from_value(command) {
                    Ok(Command::FileMove(it)) => self.moves(id, origin, it, true, cx),
                    Ok(_) => unreachable!("its type says which"),
                    Err(why) => self.in_app(cx, move |app, cx| app.ends(id, Refusal::new(ErrorCode::BadArguments, why.to_string()), cx)),
                }
            }
            // a plugin that is held: its question isn't here yet (W2-I T2)
            Request::OfTheWindow { .. } => self.in_app(cx, move |app, cx| app.ends(id, Refusal::new(ErrorCode::Unsupported, NOT_YET), cx)),
        }
    }

    fn pick_folder(&self, chosen: Chosen, cx: &mut App) {
        let asked = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose".into()) });
        cx.spawn(async move |_| {
            chosen(match asked.await {
                Ok(Ok(paths)) => Ok(paths.and_then(|paths| paths.into_iter().next())),
                Ok(Err(error)) => Err(error.to_string()),
                Err(_) => Err("the folder chooser did not open".into()),
            });
        })
        .detach();
    }

    fn copy_files(&self, paths: Vec<String>, cx: &mut App) {
        let app = self.app.borrow().clone();
        cx.defer(move |cx| drop(app.update(cx, |app, cx| app.machine().clipboard_set_files(&paths, cx))));
    }

    fn copy_secret(&self, text: String, cx: &mut App) {
        let app = self.app.borrow().clone();
        cx.defer(move |cx| {
            let Ok(Some(count)) = app.update(cx, |app, cx| app.machine().clipboard_secret(&text, cx)) else { return };
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SECRET_FOR).await;
                let _ = app.update(cx, |app, _| app.machine().clipboard_clear_if(count));
            })
            .detach();
        });
    }

    fn copied_files(&self, heard: Copied, cx: &mut App) {
        let app = self.app.borrow().clone();
        cx.defer(move |cx| heard(app.update(cx, |app, cx| app.machine().clipboard_files(cx)).unwrap_or_default()));
    }

    fn look(&self, request: Value, found: Finds, cx: &mut App) {
        let places = self.places.borrow().clone();
        self.look.ask(request, found, places.map(|places| places.surfaces.clone()), cx);
    }

    fn replace(&self, request: Value, told: Finds, cx: &mut App) {
        let (places, app) = (self.places.borrow().clone(), self.app.borrow().clone());
        let Some(places) = places else { return };
        self.replace.ask(request, told, places.surfaces.clone(), move |outcome, cx| drop(app.update(cx, |app, cx| app.replaced(outcome, cx))), cx);
    }

    fn git(&self, request: Value, found: Finds, cx: &mut App) {
        let places = self.places.borrow().clone();
        self.git.ask(request, found, places.map(|places| places.surfaces.clone()), cx);
    }

    fn run_action(&self, action: &'static ActionSpec, origin: Origin, cx: &mut App) {
        let app = self.app.borrow().clone();
        cx.defer(move |cx| drop(app.update(cx, |app, cx| app.run_action(action, Some(origin), cx))));
    }
}

impl SurfaceHost for Host {
    fn mount_surface(&self, req: SurfaceMount, window: &mut Window, cx: &mut App) -> AnyElement {
        let places = self.places.borrow().clone();
        let (Some(places), false) = (places, matches!(req.kind, SurfaceKind::ModSlot { .. })) else {
            return note("Nothing runs here now", cx);
        };
        if req.props["commit"].is_string() {
            // (a mod reads no files by a panel's piece)
            let of = serde_json::from_value::<CommitFile>(req.props).ok().filter(|_| !matches!(req.origin, Origin::Mod(_)));
            let Some(of) = of else { return note("This commit cannot be shown", cx) };
            let surfaces = places.surfaces.clone();
            let held = surfaces.downgrade();
            let _ = window.use_keyed_state(req.id, cx, |_, cx| {
                cx.on_release(move |_: &mut (), cx| drop(held.update(cx, |s, _| s.unmount_commit()))).detach();
            });
            return div().size_full().child(surfaces.update(cx, |s, cx| s.mount_commit(of, cx))).into_any_element();
        }
        let number = |key: &str| req.props[key].as_u64().unwrap_or(0);
        let wants = Wants { tab: Some(number("tab_id")).filter(|id| *id != 0).unwrap_or(number("tab")), session: number("session") };
        let place = window.use_keyed_state(req.id.clone(), cx, |_, cx| {
            cx.observe(&places.surfaces, |_, _, cx| cx.notify()).detach();
            cx.on_release(|place: &mut Place, cx| {
                place.show(0, cx);
                place.is_of(None, cx);
            })
            .detach();
            Place { id: cx.entity_id(), places, wants, shown: 0, pane: None }
        });
        let pane = req.props["pane"].as_str().and_then(|pane| pane.parse().ok());
        // (it is drawn right after this)
        place.update(cx, |place, cx| {
            place.wants = wants;
            place.is_of(pane, cx);
        });
        div().size_full().child(place).into_any_element()
    }
}

fn note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    let (p, t) = (cx.kit().palette(), cx.kit().typography());
    div().size_full().flex().items_center().justify_center().text_size(px(t.sm)).text_color(p.text.muted.hsla()).child(text.into()).into_any_element()
}

/// How much of a pane without the keyboard its ground covers: its text stays readable.
const DIM: f32 = 0.25;

/// Which tabs are in a place of some panel now.
pub struct Places {
    surfaces: Entity<Surfaces>,
    /// by tab: in how many
    shown: RefCell<BTreeMap<u64, usize>>,
    /// where they were last drawn
    at: RefCell<BTreeMap<u64, Bounds<Pixels>>>,
    /// The panes, each with the place that it is drawn in and where that was last: whatever it shows. For a moment one can be in two
    /// places, when another tab came into it. The place that came last is where it is.
    panes: RefCell<Vec<(PaneId, EntityId, Bounds<Pixels>)>>,
    window_visible: Cell<bool>,
}

impl Places {
    pub fn new(surfaces: Entity<Surfaces>, window_visible: bool) -> Self {
        Self { surfaces, shown: RefCell::default(), at: RefCell::default(), panes: RefCell::default(), window_visible: Cell::new(window_visible) }
    }

    pub fn has(&self, tab: u64) -> bool {
        self.window_visible.get() && self.shown.borrow().contains_key(&tab)
    }

    /// Where this tab is in the window, while some panel shows it.
    pub fn bounds(&self, tab: u64) -> Option<Bounds<Pixels>> {
        self.at.borrow().get(&tab).copied()
    }

    /// The room that this very pane was drawn in.
    pub fn room_of(&self, pane: PaneId) -> Option<Size<Pixels>> {
        self.panes.borrow().iter().rfind(|(of, ..)| *of == pane).map(|(.., at)| at.size)
    }

    /// The panes stand in another way: each says anew where it is drawn, also one that is where it was.
    pub fn draw_panes_anew(&self, cx: &mut App) {
        self.panes.borrow_mut().clear();
        self.surfaces.update(cx, |_, cx| cx.notify());
    }

    fn pane_drawn(&self, pane: PaneId, place: EntityId, bounds: Bounds<Pixels>, cx: &mut App) {
        let mut panes = self.panes.borrow_mut();
        let its = panes.iter_mut().find(|(of, by, _)| (*of, *by) == (pane, place));
        if its.as_ref().is_some_and(|(.., at)| *at == bounds) {
            return;
        }
        match its {
            Some((.., at)) => *at = bounds,
            None => panes.push((pane, place, bounds)),
        }
        drop(panes);
        self.tell(cx);
    }

    fn drawn(&self, tab: u64, bounds: Bounds<Pixels>, cx: &mut App) {
        if self.at.borrow_mut().insert(tab, bounds) != Some(bounds) {
            self.tell(cx);
        }
    }

    fn tell(&self, cx: &mut App) {
        let surfaces = self.surfaces.clone();
        cx.defer(move |cx| surfaces.update(cx, |_, cx| cx.emit(SurfacesEvent::Placed))); // not in the middle of a draw
    }

    /// A tab in a hidden window is not on screen.
    pub fn set_window_visible(&self, visible: bool, cx: &mut App) {
        if self.window_visible.replace(visible) != visible {
            let tabs: Vec<u64> = self.shown.borrow().keys().copied().collect();
            self.surfaces.update(cx, |s, cx| tabs.into_iter().for_each(|tab| s.set_visible(tab, visible, cx)));
        }
    }

    fn moved(&self, from: u64, to: u64, cx: &mut App) {
        let (mut left, mut came) = (false, false);
        {
            let mut shown = self.shown.borrow_mut();
            if to != 0 {
                let count = shown.entry(to).or_default();
                came = *count == 0;
                *count += 1;
            }
            if let Some(count) = shown.get_mut(&from) {
                *count -= 1;
                left = *count == 0;
            }
            shown.retain(|_, count| *count > 0);
        }
        if left {
            self.at.borrow_mut().remove(&from);
            self.tell(cx);
        }
        let visible = self.window_visible.get();
        self.surfaces.update(cx, |s, cx| {
            if left {
                s.set_visible(from, false, cx);
            }
            if came {
                s.set_visible(to, visible, cx);
                cx.notify(); // it can take the keyboard now
            }
        });
    }
}

/// The tab a panel asked for: by its id, else the one with the focus in that session (0: the session
/// on screen).
#[derive(Clone, Copy, PartialEq, Eq)]
struct Wants {
    tab: u64,
    session: u64,
}

/// One place of a panel's, while the panel draws it.
struct Place {
    id: EntityId,
    places: Rc<Places>,
    wants: Wants,
    /// 0: none
    shown: u64,
    /// The pane that this place is all of.
    pane: Option<PaneId>,
}

impl Place {
    /// It is another pane's from now on, or nobody's.
    fn is_of(&mut self, pane: Option<PaneId>, cx: &mut App) {
        let was = std::mem::replace(&mut self.pane, pane);
        if let Some(gone) = was.filter(|was| Some(*was) != pane) {
            self.places.panes.borrow_mut().retain(|(of, by, _)| (*of, *by) != (gone, self.id));
            self.places.tell(cx);
        }
    }

    fn show(&mut self, tab: u64, cx: &mut App) {
        let was = std::mem::replace(&mut self.shown, tab);
        if was != tab {
            let places = self.places.clone();
            cx.defer(move |cx| places.moved(was, tab, cx)); // not in the middle of a draw
        }
    }
}

impl Render for Place {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (surfaces, wants) = (self.places.surfaces.clone(), self.wants);
        let tab = match (wants, surfaces.read(cx)) {
            (Wants { tab: 0, session: 0 }, s) => s.active_tab(),
            (Wants { tab: 0, session }, s) => s.session_tab(session),
            (Wants { tab, .. }, _) => tab,
        };
        let view: Option<AnyView> = surfaces.update(cx, |s, cx| s.mount(tab, window, cx));
        self.show(if view.is_some() { tab } else { 0 }, cx);
        // (also of a pane whose tab isn't drawn: its size is that of what starts there)
        let measured = self.pane.map(|pane| {
            let (places, id) = (self.places.clone(), self.id);
            canvas(move |bounds, _, cx| places.pane_drawn(pane, id, bounds, cx), |_, _, _, _| {}).absolute().inset_0().size_full()
        });
        let Some(view) = view else {
            let why = if tab == 0 { "No tab is open here" } else { "This tab cannot be shown here" };
            return div().relative().size_full().children(measured).child(note(why, cx)).into_any_element();
        };
        let why = surfaces.read(cx).diff_note(tab).map(str::to_owned);
        let find = surfaces.read(cx).term_find(tab).cloned();
        let menu = surfaces.read(cx).link_menu(tab).map(|(menu, at)| deferred(anchored().position(at).snap_to_window().child(menu)).with_priority(1));
        let why = why.map(|why| div().flex_none().p(px(8.)).text_size(px(cx.kit().typography().sm)).text_color(cx.kit().palette().text.muted.hsla()).child(why));
        // (a veil that no click hears of)
        let veil = surfaces.read(cx).is_dimmed(tab).then(|| div().absolute().inset_0().bg(cx.kit().palette().bg.base.hsla().opacity(DIM)));
        let places = self.places.clone();
        let place = canvas(move |bounds, _, cx| places.drawn(tab, bounds, cx), |_, _, _, _| {}).absolute().inset_0().size_full();
        div()
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .child(place)
            .children(measured)
            .children(why)
            .child(div().relative().flex_1().min_h_0().w_full().overflow_hidden().child(view).children(find).children(veil).children(menu))
            .into_any_element()
    }
}

/// `window/defaults`: the app's own copy in its bundle, else the source tree's. True: the source's,
/// which is followed as it is edited.
pub fn defaults_dir() -> (PathBuf, bool) {
    let bundled = std::env::current_exe().ok().and_then(|exe| Some(exe.parent()?.parent()?.join("Resources/window/defaults")));
    match bundled.filter(|dir| dir.join("layouts/main.json").is_file()) {
        Some(dir) => (dir, false),
        None => (concat!(env!("CARGO_MANIFEST_DIR"), "/defaults").into(), true),
    }
}

/// Which of [`SETTINGS_FILES`] a project has.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct ProjectFiles {
    /// None: no project of this Mac's is on screen
    pub root: Option<PathBuf>,
    pub there: [bool; 2],
}

impl ProjectFiles {
    /// Asks the disk, which may take its time: never on the window's thread.
    pub fn look_up(root: Option<PathBuf>) -> Self {
        let there = SETTINGS_FILES.map(|(_, file)| root.as_ref().is_some_and(|root| root.join(file).is_file()));
        Self { root, there }
    }
}

/// Where Atlas's prompt may be, as the user set it ("": not).
#[derive(Clone, Default, PartialEq, Debug)]
pub struct AtlasFolder {
    pub own: String,
    /// the main folder, which it is in unless it has a place of its own
    pub main: String,
}

/// Where the files are that no project has for itself.
#[derive(Clone, Debug)]
pub struct UserFiles {
    /// pi's own folder and Claude Code's
    pi: PathBuf,
    claude: PathBuf,
    data: PathBuf,
}

impl AtlasFolder {
    pub fn of(views: &deckhand_protocol::view::Views) -> Self {
        use deckhand_protocol::command::desk::FolderKind;
        let folders = views.settings.as_ref().map_or(&[][..], |settings| &settings.folders);
        let chosen = |kind| folders.iter().find(|one| one.folder == kind && one.chosen).map(|one| one.path.as_str().to_owned()).unwrap_or_default();
        Self { own: chosen(FolderKind::Atlas), main: chosen(FolderKind::Main) }
    }
}

impl UserFiles {
    /// As the core finds them: pi_agent_dir (src/core/settings_files.odin), claude_config_dir
    /// (claude_reload.odin).
    pub fn new(env: &Env, data: PathBuf) -> Self {
        let home = PathBuf::from(env.get("HOME").unwrap_or_default());
        let claude = env.get("CLAUDE_CONFIG_DIR").map(PathBuf::from).filter(|dir| dir.is_absolute());
        Self { pi: deckhand_find::pi_dir(&home, env.get("PI_CODING_AGENT_DIR").as_deref()), claude: claude.unwrap_or_else(|| home.join(".claude")), data }
    }

    pub fn has(id: &str) -> bool {
        matches!(id, "edit_pi_settings" | "edit_pi_models" | "edit_pi_agents_md" | "edit_claude_settings" | "edit_claude_md" | "agent_prompt")
    }

    /// The file the action opens. For Atlas's prompt it asks the disk, which may take its time: never on
    /// the window's thread.
    pub fn path(&self, id: &str, atlas: &AtlasFolder) -> Option<PathBuf> {
        Some(match id {
            "edit_pi_settings" => self.pi.join("settings.json"),
            "edit_pi_models" => self.pi.join("models.json"),
            "edit_pi_agents_md" => self.pi.join("AGENTS.md"),
            "edit_claude_settings" => self.claude.join("settings.json"),
            "edit_claude_md" => self.claude.join("CLAUDE.md"),
            // agent_prompt_path (src/core/agent.odin): in the user's folder while that can be reached
            "agent_prompt" => {
                let there = |folder: &str| !folder.is_empty() && Path::new(folder).is_dir();
                let folder = match atlas {
                    AtlasFolder { own, .. } if !own.is_empty() => there(own).then(|| own.into()),
                    AtlasFolder { main, .. } => there(main).then(|| Path::new(main).join("atlas")),
                };
                folder.unwrap_or_else(|| self.data.join("atlas")).join("ATLAS.md")
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn the_users_files_are_where_the_core_looks() {
        let at = |env: &[(&str, &str)], id| UserFiles::new(&Env::fixed(false, env), "/data".into()).path(id, &AtlasFolder::default()).unwrap();
        let usual: &[(&str, &str)] = &[("HOME", "/me")];
        for (id, path) in [
            ("edit_pi_settings", "/me/.pi/agent/settings.json"),
            ("edit_pi_models", "/me/.pi/agent/models.json"),
            ("edit_pi_agents_md", "/me/.pi/agent/AGENTS.md"),
            ("edit_claude_settings", "/me/.claude/settings.json"),
            ("edit_claude_md", "/me/.claude/CLAUDE.md"),
            ("agent_prompt", "/data/atlas/ATLAS.md"),
        ] {
            assert!(UserFiles::has(id) && deckhand_kit::action(id).is_some());
            assert_eq!(at(usual, id), Path::new(path), "{id}");
        }
        for (dir, path) in [("/pi", "/pi"), ("~/pi", "/me/pi"), ("~", "/me"), ("pi", "/me/.pi/agent"), ("", "/me/.pi/agent")] {
            assert_eq!(at(&[("HOME", "/me"), ("PI_CODING_AGENT_DIR", dir)], "edit_pi_models"), Path::new(path).join("models.json"), "{dir}");
        }
        for (dir, path) in [("/cc", "/cc"), ("cc", "/me/.claude")] {
            assert_eq!(at(&[("HOME", "/me"), ("CLAUDE_CONFIG_DIR", dir)], "edit_claude_md"), Path::new(path).join("CLAUDE.md"), "{dir}");
        }

        let (dir, files) = (tempfile::tempdir().unwrap(), UserFiles::new(&Env::fixed(false, usual), "/data".into()));
        let there = dir.path().to_str().unwrap().to_owned();
        let prompt = |own: &str, main: &str| files.path("agent_prompt", &AtlasFolder { own: own.into(), main: main.into() }).unwrap();
        assert_eq!(prompt("", &there), dir.path().join("atlas/ATLAS.md"));
        assert_eq!(prompt(&there, "/gone"), dir.path().join("ATLAS.md"));
        for (own, main) in [("", "/gone"), ("/gone", there.as_str())] {
            assert_eq!(prompt(own, main), Path::new("/data/atlas/ATLAS.md"), "a folder that cannot be reached: {own} {main}");
        }
    }
}

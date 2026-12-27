//! What the shell's panels get from the window: the tabs' own views in the places they leave for them
//! ([`SurfaceHost`]), the core's link and the actions ([`HostApi`]); and what command an action is.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use deckhand_core_client::env::Env;
use deckhand_kit::{ActionSpec, KitThemeExt as _};
use deckhand_shell::{Chosen, Copied, Finds, HostApi, Origin, REVIEW_MOD, Request, SAVE_AND_RENAME, SET_EDITOR, SurfaceHost, SurfaceKind, SurfaceMount};
use deckhand_terminal::TermFont;
use deckhand_wire::commands::WindowCommand;
use deckhand_wire::msg::out;
use deckhand_wire::result::CommandResult;
use deckhand_wire::view_store::{View, ViewStore};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, AnyView, App, Bounds, Context, Entity, PathPromptOptions, Pixels, SharedString, WeakEntity, Window, anchored, canvas, deferred, div, px};
use serde_json::{Value, json};

use crate::app::DeckhandApp;
use crate::rename;
use crate::surfaces::{CommitFile, CoreLink, Surfaces, SurfacesEvent};

/// The ids of the commands scripts send.
const ID_PREFIX: &str = "script:";
/// TERM_TEXT_MIN and TERM_TEXT_MAX (src/core/term_text_core.odin).
const TEXT_PT: std::ops::RangeInclusive<u64> = 9..=28;
/// How long a secret stays on the clipboard.
const SECRET_FOR: Duration = Duration::from_secs(60);
const NOT_CONNECTED: &str = r#"{"ok":false,"error":"Deckhand is not connected to its background core"}"#;

pub struct Host {
    link: Rc<CoreLink>,
    /// Set once the app is there: scripts start before it.
    app: RefCell<WeakEntity<DeckhandApp>>,
    places: RefCell<Option<Rc<Places>>>,
    /// The commands scripts that are not the app's own asked for, and whose result has not come: by their
    /// message ids, whose each is and what it asks.
    asking: RefCell<BTreeMap<String, (Origin, Value)>>,
    look: crate::look::Look,
    pub replace: crate::replace::Replace,
    git: crate::git::act::Acts,
}

impl Host {
    pub fn new(link: Rc<CoreLink>) -> Self {
        let look = crate::look::Look::default();
        let replace = crate::replace::Replace::new(look.plan.clone());
        Self { link, app: RefCell::new(WeakEntity::new_invalid()), places: RefCell::default(), asking: RefCell::default(), look, replace, git: crate::git::act::Acts::default() }
    }

    /// `command` went to the core as message `id`, for a script of `origin`.
    pub fn asks(&self, id: &str, origin: Origin, command: &Value) {
        if origin != Origin::Bundled {
            self.asking.borrow_mut().insert(id.into(), (origin, command.clone()));
        }
    }

    /// The last result of message `id` came: whose script asked for it, unless that is the app's own.
    pub fn answered(&self, id: &str) -> Option<Origin> {
        self.asking.borrow_mut().remove(id).map(|(origin, _)| origin)
    }

    /// The core is gone, and every result with it.
    pub fn link_lost(&self) {
        self.asking.borrow_mut().clear();
    }

    /// Whether all that scripts asked for has its result.
    pub fn is_settled(&self) -> bool {
        self.asking.borrow().is_empty()
    }

    /// Whose script a confirmation the core parked is likely for, while the result that says it is on
    /// its way: the core sends its state first. Of several it may be for, the one trusted least.
    pub fn may_have_asked(&self, parked: &Value) -> Option<Origin> {
        let caller = &parked["caller"];
        if !matches!(caller["kind"].as_str().or(caller.as_str()), None | Some("ui")) {
            return None;
        }
        let trusted_least = |origin: &&Origin| match origin {
            Origin::Bundled => 0,
            Origin::UserOverride => 1,
            Origin::Mod(_) => 2,
        };
        let asking = self.asking.borrow();
        asking.values().filter(|(_, asked)| may_be_parked_as(asked, &parked["command"])).map(|(origin, _)| origin).max_by_key(trusted_least).cloned()
    }

    /// A script's command goes to the core.
    pub fn forward(&self, id: u64, origin: Origin, command: &Value, cx: &mut App) {
        let message = format!("{ID_PREFIX}{id}");
        let app = self.app.borrow().clone();
        let said = match as_the_windows(&origin, command) {
            Some(own) => out::window_command(&message, &own, true),
            None => out::command(&message, &command.to_string(), true, ""),
        };
        if !self.link.send(&said) {
            return cx.defer(move |cx| drop(app.update(cx, |app, cx| app.shell().read(cx).reply(id, NOT_CONNECTED))));
        }
        self.asks(&message, origin.clone(), command);
        let command = command.clone();
        cx.defer(move |cx| {
            drop(app.update(cx, |app, cx| {
                app.note_close(Some(&message), &origin, &command, cx);
                app.note_start(Some(&message), &origin, &command);
            }))
        });
    }

    /// A rename, once no unsaved text is in its way ([`rename`]). `save`: once that is saved.
    fn rename(&self, id: u64, origin: Origin, mut command: Value, save: bool, cx: &mut App) {
        command["type"] = "rename_path".into();
        let surfaces = self.places.borrow().as_ref().map(|places| places.surfaces.clone());
        let Some(surfaces) = surfaces.filter(|surfaces| rename::may_wait(surfaces, cx)) else { return self.forward(id, origin, &command, cx) };
        let app = self.app.borrow().clone();
        cx.spawn(async move |cx| {
            let ready = rename::ready(&surfaces, command["from"].as_str().unwrap_or_default().into(), save, cx).await;
            app.update(cx, |app, cx| match ready {
                Ok(()) => app.host().forward(id, origin, &command, cx),
                Err(refused) => app.shell().read(cx).reply(id, &refused.to_string()),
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

/// Whether the core may have parked `asked` as `parked`. It parks some commands in words of its own
/// (`confirm_gate`'s callers, src/core): a path made absolute, the tab that 0 stood for, fields left out.
/// So only another number or switch than the one asked for says that it is another command.
fn may_be_parked_as(asked: &Value, parked: &Value) -> bool {
    let other = |key: &String, value: &Value| match (value, &parked[key]) {
        (Value::Number(asked), Value::Number(parked)) => asked.as_u64() != Some(0) && asked != parked,
        (Value::Bool(asked), Value::Bool(parked)) => asked != parked,
        _ => false,
    };
    asked["type"] == parked["type"] && !asked.as_object().into_iter().flatten().any(|(key, value)| other(key, value))
}

/// Why a script may not send this, whoever's script it is. What the user answers in the
/// `ProtectedHostLayer` is that layer's alone to send: an approval's token, and the commands of its
/// buttons that approve a mod or drop a question. `mod_propose` is one of them because the core takes a
/// mod from this window as the user's own, and approved. A browser tab's own bars answer what its page
/// asks (they send by the link), and `holder_replace` is an answer to Deckhand too, as is `core_handover`, which leaves the core
/// that this app came with.
pub(crate) fn refusal(command: &Value) -> Option<String> {
    let kind = command["type"].as_str().unwrap_or_default();
    if matches!(
        kind,
        "mod_approve"
            | "mod_propose"
            | "cancel_confirmation"
            | "mod_ui_prompt_reply"
            | "browser_upload_answer"
            | "browser_permission"
            | "browser_dialog"
            | "browser_popup"
            | "browser_download"
            | "holder_replace"
            | "core_handover"
    ) {
        return Some(format!("a script may not send `{kind}`: the user answers in Deckhand's own prompt"));
    }
    let token = ["confirm", "confirm_token"].into_iter().find(|key| command.get(key).is_some())?;
    Some(format!("a script may not send `{token}`: the user confirms in Deckhand's own prompt"))
}

/// What a panel may ask that the core takes from the window alone: it is sent as the window's own.
/// Never for a mod, which the core refuses.
fn as_the_windows(origin: &Origin, command: &Value) -> Option<WindowCommand> {
    match command["type"].as_str().filter(|_| !matches!(origin, Origin::Mod(_)))? {
        "claude_status_dismiss" => Some(WindowCommand::ClaudeStatusDismiss { tab_id: command["tab_id"].as_u64()? }),
        // Setup's own press (`by_hand`). The core runs it only when its list says the same of the same item.
        "harness_install" if *origin == Origin::Bundled => {
            let text = |key: &str| command[key].as_str().unwrap_or_default().to_owned();
            Some(WindowCommand::HarnessInstall { item: text("item"), command: text("command"), dismiss: command["dismiss"] == true })
        }
        _ => None,
    }
}

/// A result as the script that asked gets it: that the user is asked, never the token of the answer.
pub fn script_result(result: &CommandResult) -> String {
    let mut result = result.clone();
    if let Some(asked) = &mut result.needs_confirmation {
        asked.token.clear();
    }
    serde_json::to_string(&result).expect("a result always encodes")
}

/// The script's request a result is for.
pub fn script_request(id: &str) -> Option<u64> {
    id.strip_prefix(ID_PREFIX)?.parse().ok()
}

impl HostApi for Host {
    fn send(&self, id: u64, request: Request, cx: &mut App) {
        let command = request.command();
        if command["type"] == REVIEW_MOD {
            // the window's own: it only asks
            let app = self.app.borrow().clone();
            return cx.defer(move |cx| {
                let _ = app.update(cx, |app, cx| {
                    let said = match app.review_mod(command["id"].as_str().unwrap_or_default(), cx) {
                        Ok(()) => json!({ "ok": true }),
                        Err(why) => json!({ "ok": false, "error": why }),
                    };
                    app.shell().read(cx).reply(id, &said.to_string());
                });
            });
        }
        if command["type"] == SET_EDITOR {
            // the window's own too: it keeps them
            let app = self.app.borrow().clone();
            return cx.defer(move |cx| {
                let over = move |app: &mut DeckhandApp, done, cx: &mut Context<DeckhandApp>| {
                    let said = match done {
                        Ok(()) => json!({ "ok": true }),
                        Err(why) => json!({ "ok": false, "error": why }),
                    };
                    app.shell().read(cx).reply(id, &said.to_string());
                };
                let _ = app.update(cx, |app, cx| app.set_editor(&command, over, cx));
            });
        }
        let Some(why) = refusal(&command) else {
            return match command["type"].as_str() {
                Some("rename_path") => self.rename(id, request.origin(), command, false, cx),
                Some(SAVE_AND_RENAME) => self.rename(id, request.origin(), command, true, cx),
                Some("quit" | "update_install") => {
                    let app = self.app.borrow().clone();
                    cx.defer(move |cx| {
                        let _ = app.update(cx, |app, cx| match app.asks_first(&request.origin(), &command, cx) {
                            // (as when the core asks: whatever comes of it is the user's)
                            true => app.shell().read(cx).reply(id, &json!({ "ok": false, "error": "needs_confirmation", "needs_confirmation": {} }).to_string()),
                            false => app.host().forward(id, request.origin(), &command, cx),
                        });
                    })
                }
                _ => self.forward(id, request.origin(), &command, cx),
            };
        };
        let refused = json!({ "ok": false, "error": why }).to_string();
        let app = self.app.borrow().clone();
        cx.defer(move |cx| drop(app.update(cx, |app, cx| app.shell().read(cx).reply(id, &refused))));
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
            cx.on_release(|place: &mut Place, cx| place.show(0, cx)).detach();
            Place { places, wants, shown: 0 }
        });
        place.update(cx, |place, _| place.wants = wants); // it is drawn right after this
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
    window_visible: Cell<bool>,
}

impl Places {
    pub fn new(surfaces: Entity<Surfaces>, window_visible: bool) -> Self {
        Self { surfaces, shown: RefCell::default(), at: RefCell::default(), window_visible: Cell::new(window_visible) }
    }

    pub fn has(&self, tab: u64) -> bool {
        self.window_visible.get() && self.shown.borrow().contains_key(&tab)
    }

    /// Where this tab is in the window, while some panel shows it.
    pub fn bounds(&self, tab: u64) -> Option<Bounds<Pixels>> {
        self.at.borrow().get(&tab).copied()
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
    places: Rc<Places>,
    wants: Wants,
    /// 0: none
    shown: u64,
}

impl Place {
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
        let Some(view) = view else {
            let why = if tab == 0 { "No tab is open here" } else { "This tab cannot be shown here" };
            return note(why, cx);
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

/// A mod's command pane as a shell reads it back: whatever its `mod.toml` has as a word is one word
/// (`commandLine`, window/defaults/panels/mods/model.js).
pub fn command_line(pane: &Value) -> String {
    let plain = |word: &str| !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+:,./-".contains(c));
    let quoted = |word: &str| if plain(word) { word.to_string() } else { format!("'{}'", word.replace('\'', r"'\''")) };
    std::iter::once(&pane["command"]).chain(pane["args"].as_array().into_iter().flatten()).filter_map(Value::as_str).map(quoted).collect::<Vec<_>>().join(" ")
}

// ---- actions ----

/// Actions that only move the core's focus: a page, a dialog, a field.
const FOCUS: &[(&str, &str)] = &[
    ("palette", "palette"),
    ("new_menu", "picker:new"),
    ("new_chat", "picker:new_chat"),
    ("new_session", "picker:new_session"),
    ("new_session_flags", "picker:new_session_flags"),
    ("new_claude_tab_flags", "picker:new_claude_tab_flags"),
    ("new_codex_tab_flags", "picker:new_codex_tab_flags"),
    ("new_agy_tab_flags", "picker:new_agy_tab_flags"),
    ("new_copilot_tab_flags", "picker:new_copilot_tab_flags"),
    ("claude_default_flags", "settings:claude_default_flags"),
    ("codex_default_flags", "settings:codex_default_flags"),
    ("agy_default_flags", "settings:agy_default_flags"),
    ("copilot_default_flags", "settings:copilot_default_flags"),
    ("pi_default_flags", "settings:pi_default_flags"),
    ("machine_add", "settings:machine_add"),
    ("machines_settings", "settings:machines"),
    ("chats_dir", "settings:chats_dir"),
    ("home_dir", "settings:main_folder"),
    ("claude_account_add", "settings:claude_accounts"),
    ("codex_account_add", "settings:codex_accounts"),
    ("agy_account_add", "settings:agy_accounts"),
    ("ask_agent", "atlas:chat"),
    ("atlas_tab_chat", "atlas:chat"),
    ("atlas_tab_inbox", "atlas:inbox"),
    ("atlas_tab_memory", "atlas:memory"),
    ("atlas_tab_history_safety", "atlas:log"),
    ("atlas_tab_skills_rules", "settings_crew"),
    ("notifications", "notifications"),
    ("settings", "settings"),
    ("quick_settings", "settings"),
    ("shortcuts", "shortcuts"),
    ("show_projects", "picker:projects"),
    ("show_chats", "picker:chats"),
    ("usage_page", "usage"),
    ("add_project", "picker:add_project"),
    ("rename_project", "picker:rename_project"),
    ("open_folder", "picker:open_folder"),
    ("filter", "sidebar_filter"),
    ("open_file", "palette:open_file"),
    ("peek_next_needing_you", "fleet"),
    ("show_fleet", "fleet"),
    ("new_dry_dock", "dry_dock"),
    ("job_new", "jobs:new"),
    ("show_tool_library", "settings_tools"),
    ("show_project_settings", "settings:project_files"),
    ("search_project", "project_search"),
];

/// Switches of the settings page, by their id in it: the command, and its argument that is on or off.
const SWITCHES: &[(&str, &str, &str)] = &[
    ("claude_skip_permissions", "set_claude_default_flags", "skip_permissions"),
    ("codex_full_access", "set_claude_default_flags", "skip_permissions"),
    ("claude_usage_statusline", "set_claude_usage", "statusline"),
    ("claude_usage_background", "set_claude_usage", "background"),
    ("atlas_learns", "set_atlas_learns", "on"),
    ("agent_notify", "set_notify", "on"),
    ("bell_dock", "set_notifications", "dock"),
    ("separate_core", "set_separate_core", "on"),
    ("remote_machines", "set_remote_machines", "on"),
    ("keep_sessions", "set_keep_sessions", "on"),
    ("tidy_projects", "set_tidy_projects", "on"),
    ("update_checks", "set_update_check", "on"),
];

/// The actions that open a settings file of the project on screen, and that file in it.
const SETTINGS_FILES: [(&str, &str); 2] = [("edit_project_settings", ".pi/settings.json"), ("edit_claude_project_settings", ".claude/settings.json")];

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

/// What an action's command is made from: the views as they are now, and the files that were there when
/// they were looked up last.
pub struct Now {
    views: Vec<(&'static str, Arc<View>)>,
    files: ProjectFiles,
}

impl Now {
    pub const VIEWS: [&'static str; 7] = ["status", "settings", "tabs", "panes", "sessions", "workspaces", "files"];

    pub fn of(views: &ViewStore, files: ProjectFiles) -> Self {
        Self { views: Self::VIEWS.into_iter().filter_map(|name| Some((name, views.get(name)?))).collect(), files }
    }

    /// The folder of the project on screen, if it is on this Mac.
    pub fn project_root(&self) -> Option<PathBuf> {
        let project = self.row("workspaces", "items", "id", &self.view("status")["session_project"]).filter(|p| p["machine"] == 0)?;
        project["cwd"].as_str().filter(|cwd| !cwd.is_empty()).map(PathBuf::from)
    }

    /// Null when the core has not sent it.
    pub fn view(&self, name: &str) -> &Value {
        self.views.iter().find(|(own, _)| *own == name).map_or(&Value::Null, |(_, view)| &view.value)
    }

    /// The row of a view's list that has `id` under `key`.
    fn row(&self, view: &str, list: &str, key: &str, id: &Value) -> Option<&Value> {
        self.view(view)[list].as_array()?.iter().find(|row| row[key] == *id)
    }

    /// Opens a file in the session on screen, or in Atlas's when there is none.
    pub fn open_file(&self, path: &Path) -> Value {
        let session = [&self.view("status")["current_session"], &self.view("sessions")["home"]].into_iter().filter_map(Value::as_u64).find(|id| *id != 0);
        json!({ "type": "open_file", "path": path, "session": session.unwrap_or(0) })
    }

    /// The setting of that switch.
    pub fn is_on(&self, id: &str) -> Option<bool> {
        self.row("settings", "items", "id", &id.into())?["value"].as_bool()
    }
}

/// The command of an action as things are now, as `src/core/ui_palette.odin`'s UI_ACTIONS has them.
/// `None`: it does not apply now, or this window cannot do it.
pub fn command_of(id: &str, now: &Now) -> Option<Value> {
    if let Some((_, widget)) = FOCUS.iter().find(|(own, _)| *own == id) {
        return Some(json!({ "type": "set_focus", "widget": widget }));
    }
    let (status, settings) = (now.view("status"), now.view("settings"));
    let on = |v: &Value, key: &str| v[key] == true;
    let session = status["current_session"].as_u64().filter(|id| *id != 0);
    let tab = || Tab::shown(now);
    let of_kind = |kind: &str| tab().filter(|t| t.row["kind"] == kind).map(|t| t.id);
    let simple = |kind: &str| Some(json!({ "type": kind }));
    if let Some(command) = numbered(id, now) {
        return command;
    }
    if let Some((_, command, argument)) = SWITCHES.iter().find(|(own, ..)| *own == id) {
        let mut command = json!({ "type": command, *argument: !now.is_on(id)? });
        if *argument == "skip_permissions" {
            command["harness"] = if id == "codex_full_access" { "codex" } else { "claude" }.into();
        }
        return Some(command);
    }
    match id {
        "new_shell_tab" => Some(json!({ "type": "new_shell_tab", "session": session? })),
        "new_claude_tab" | "new_codex_tab" | "new_agy_tab" | "new_copilot_tab" => {
            let harness = id.trim_start_matches("new_").trim_end_matches("_tab");
            Some(json!({ "type": "new_claude_tab", "session": session?, "harness": harness }))
        }
        "new_browser_tab" => Some(json!({ "type": "browser_open", "session": session?, "url": "" })),
        "browser_back" | "browser_forward" | "browser_reload" | "browser_external" | "browser_agent_stop" => Some(json!({ "type": id, "tab_id": of_kind("browser")? })),
        "browser_zoom_in" | "browser_zoom_out" | "browser_zoom_reset" => Some(json!({ "type": "browser_zoom", "tab_id": of_kind("browser")?, "step": id.trim_start_matches("browser_zoom_") })),
        "browser_devtools" => Some(json!({ "type": "browser_devtools", "tab_id": of_kind("browser")? })),
        "browser_agent_takeover" => Some(json!({ "type": "browser_agent_take_over", "tab_id": of_kind("browser")?, "on": true })),
        "browser_agent_handback" => Some(json!({ "type": "browser_agent_take_over", "tab_id": of_kind("browser")?, "on": false })),
        "browser_open_popup" => Some(json!({ "type": "browser_popup", "tab_id": of_kind("browser")?, "open": true })),
        "browser_downloads" => of_kind("browser").map(|_| json!({ "type": "browser_download", "download_id": 0, "op": "reveal" })),
        "app_inspect" => Some(json!({ "type": "app_inspect", "tab_id": of_kind("app")?, "on": true })),
        "close_tab" => {
            let tab = tab()?;
            (!on(tab.row, "pinned") && now.view("tabs")["main_tab"] != tab.id).then(|| json!({ "type": "close_tab", "tab_id": tab.id }))
        }
        "changes_open" | "restart_session" => Some(json!({ "type": id, "session": session? })),
        "close_session" => (!on(status, "home_open")).then_some(json!({ "type": id, "session": session? })),
        "mark_unread" => (!on(status, "home_open")).then_some(json!({ "type": "set_unread", "tab_id": tab()?.id, "unread": true })),
        "markdown_preview" => tab().filter(|t| t.row["kind"] == "markdown").map(|t| json!({ "type": "markdown_view", "tab_id": t.id, "source": !on(t.row, "source") })),
        "markdown_edit" => Some(json!({ "type": "markdown_open", "tab": of_kind("markdown")? })),
        "chat_instructions" => {
            let chats = now.row("workspaces", "items", "group", &"chats".into()).filter(|p| p["machine"] == 0 && p["missing"] != true)?;
            Some(now.open_file(&Path::new(chats["cwd"].as_str()?).join("AGENTS.md")))
        }
        "user_guide" => session.map(|_| json!({ "type": "markdown_open", "guide": true })),

        "show_sessions" | "show_jobs" => Some(json!({ "type": "set_left_tab", "tab": id.trim_start_matches("show_") })),
        "show_mods" | "atlas_tab_mods" => Some(json!({ "type": "set_left_tab", "tab": "mods", "keep_layout": true })),
        "atlas_tab_jobs" => Some(json!({ "type": "set_left_tab", "tab": "all_jobs", "keep_layout": true })),
        "toggle_left" => Some(json!({ "type": "set_layout", "left_open": !on(status, "left_open") })),
        "toggle_right" => Some(json!({ "type": "set_layout", "right_open": !on(status, "right_open") })),
        "toggle_agent" => Some(json!({ "type": "set_home", "open": !on(status, "home_open") })),
        "attention_view" => {
            let shown = on(status, "left_open") && status["left_tab"] == "sessions" && now.view("sessions")["view"] == "attention";
            Some(json!({ "type": "set_sidebar_view", "view": if shown { "projects" } else { "attention" } }))
        }
        "quick_running" | "quick_waiting" | "quick_pinned" | "show_hidden" => {
            let (field, shown) = match id {
                "show_hidden" => ("show_hidden", "show_hidden".to_string()),
                _ => (id.trim_start_matches("quick_"), id.replace("quick_", "only_")),
            };
            Some(json!({ "type": "set_filter", field: !on(now.view("sessions"), &shown) }))
        }
        "clear_filter" => Some(json!({ "type": "set_filter", "text": "", "running": false, "waiting": false, "pinned": false })),
        "deck_view" => match session {
            Some(_) => simple("show_no_session"),
            None => Some(json!({ "type": "focus_session", "session": *open_sessions(now).first()? })),
        },

        "split_right" | "split_down" => session.map(|_| json!({ "type": "split_pane", "direction": id.trim_start_matches("split_") })),
        "close_pane" | "equalize_panes" | "zoom_pane" => {
            let tab = tab()?;
            (Panes::of(now, tab.pane())?.count() > 1).then(|| match id {
                "close_pane" => json!({ "type": id, "pane": tab.pane() }),
                "equalize_panes" => json!({ "type": id, "session": session }),
                _ => json!({ "type": id }),
            })
        }
        "focus_pane_left" | "focus_pane_right" | "focus_pane_up" | "focus_pane_down" => {
            let direction = id.trim_start_matches("focus_pane_");
            Panes::of(now, tab()?.pane())?.beside(direction)?;
            Some(json!({ "type": "focus_pane", "direction": direction }))
        }
        "move_tab_left" | "move_tab_right" | "move_tab_up" | "move_tab_down" => {
            let (tab, direction) = (tab()?, id.trim_start_matches("move_tab_"));
            Some(match Panes::of(now, tab.pane())?.beside(direction) {
                Some(pane) => json!({ "type": "move_tab", "tab_id": tab.id, "pane": pane }), // (after its last tab)
                // as a new pane there, when it is not alone in its own
                None if tab.strip().len() > 1 => json!({ "type": "split_pane", "pane": tab.pane(), "direction": direction, "tab_id": tab.id }),
                None => return None,
            })
        }

        "look_warm" | "look_ghostty" | "look_standard" | "look_deckhand" => Some(json!({ "type": "set_theme", "name": id.trim_start_matches("look_") })),
        "appearance_system" | "appearance_light" | "appearance_dark" => Some(json!({ "type": "set_appearance", "mode": id.trim_start_matches("appearance_") })),
        "text_small" | "text_medium" | "text_default" | "text_large" => Some(json!({ "type": "set_text_size", "size": id.trim_start_matches("text_") })),
        "text_bigger" | "text_smaller" | "text_reset" => {
            let set = settings["term_text_pt"].as_u64()?;
            let size = if set == 0 { f32::from(TermFont::default().size) as u64 } else { set };
            let pt = match id {
                "text_reset" if set == 0 => return None,
                "text_reset" => return Some(json!({ "type": "set_terminal_text_size", "pt": 0 })),
                "text_bigger" => size + 1,
                _ => size - 1,
            };
            TEXT_PT.contains(&pt).then(|| json!({ "type": "set_terminal_text_size", "pt": pt }))
        }
        "reduce_motion" => settings.is_object().then(|| json!({ "type": "set_reduce_motion", "on": !on(settings, "reduce_motion") })),
        "dim_panes" => settings.is_object().then(|| json!({ "type": "set_dim_panes", "on": on(settings, "dim_panes_off") })),

        "next_needing_you" | "mark_all_read" | "rescan" | "refresh_usage" | "refresh_shell_env" | "copy_control_token" | "update_install" | "restart_without_mods" | "notifications_clear" => {
            simple(id)
        }
        "prev_needing_you" => Some(json!({ "type": "next_needing_you", "back": true })),
        "check_updates" => simple("update_check"),
        "agent_model" => simple("agent_model_picker"),
        "reload_all_pi" => simple("pi_reload_all"),
        "restart_updated_pi" => simple("pi_restart_updated"),
        "restart_changed_claude" => simple("claude_restart_changed"),
        "restart_updated_claude" => Some(json!({ "type": "claude_restart_changed", "update": true })),
        "restart_all_claude" => Some(json!({ "type": "claude_restart_changed", "all": true })),
        "jobs_pause_all" => simple("jobs_pause"),
        "jobs_resume_all" => simple("jobs_resume"),
        "jobs_stop_all" => simple("job_stop"),
        "notifications_read" => Some(json!({ "type": "notifications_mark_read", "all": true })),
        "setup" => Some(json!({ "type": "setup_sheet", "open": true })),
        "claude_held_send" | "claude_held_drop" => Some(json!({ "type": "claude_held", "tab_id": of_kind("claude")?, "op": id.trim_start_matches("claude_held_") })),
        "chats_dir_default" => Some(json!({ "type": "set_folder", "kind": "chats", "path": "" })),
        "files_toggle_ignored" => Some(json!({ "type": "set_files_hide_ignored", "hide": !now.view("files")["hide_ignored"].as_bool()? })),
        "diff_head" => tab().filter(|t| matches!(t.row["kind"].as_str(), Some("editor" | "markdown"))).map(|t| json!({ "type": "diff_file", "tab_id": t.id, "against": "head" })),
        "edit_project_settings" | "edit_claude_project_settings" => {
            // (what was found in another project says nothing of this one)
            let root = now.project_root().filter(|root| now.files.root.as_ref() == Some(root))?;
            let at = SETTINGS_FILES.iter().position(|(own, _)| *own == id)?;
            now.files.there[at].then(|| json!({ "type": "show_file", "path": root.join(SETTINGS_FILES[at].1) }))
        }
        "pin_project" | "unpin_project" | "hide_project" => {
            let project = now.row("workspaces", "items", "id", &now.view("workspaces")["selected"])?;
            keep(id, "project_id", &project["id"], project)
        }
        "pin_session" | "unpin_session" | "hide_session" => {
            let session = now.row("sessions", "open", "id", &session?.into()).filter(|s| s["machine"] == 0 && s["pi_session_id"].as_str().is_some_and(|id| !id.is_empty()))?;
            keep(id, "pi_session_id", &session["pi_session_id"], session)
        }
        "sort_projects" | "sort_sessions" | "sort_chats" => {
            let by = match id {
                "sort_projects" => &now.view("workspaces")["sort"],
                "sort_sessions" => &now.view("sessions")["sort"],
                _ => &now.view("sessions")["chat_sort"],
            };
            Some(json!({ "type": "set_sort", "section": id.trim_start_matches("sort_"), "by": after(&json!(["recent", "name", "created", "attention"]), by)? }))
        }
        "quit_stop_sessions" => Some(json!({ "type": "quit", "stop_sessions": true })),
        _ => bell(id.strip_prefix("bell_")?, now),
    }
}

/// `finished`, `os_finished`, `sound_finished`: whether that rings, how, and with what.
fn bell(id: &str, now: &Now) -> Option<Value> {
    let (field, kind) = id.split_once('_').unwrap_or(("bell", id));
    let row = now.row("settings", "notifications", "kind", &kind.into())?;
    let next = || after(&now.view("settings")["choices"][field], &row[field]);
    Some(match field {
        "bell" => json!({ "type": "set_notifications", kind: !row["bell"].as_bool()? }),
        "os" => json!({ "type": "set_notifications", "macos": { kind: next()? } }),
        _ => json!({ "type": "set_notifications", "sound": { kind: next()? } }),
    })
}

/// Pins, unpins or hides what `key` names, unless it is that already.
fn keep(id: &str, key: &str, value: &Value, row: &Value) -> Option<Value> {
    let (command, field, to, is) = match id.split_once('_')?.0 {
        "hide" => ("set_hidden", "hidden", true, row["hidden"] == true),
        verb => ("set_pinned", "pinned", verb == "pin", row["pinned"] == true),
    };
    (is != to).then(|| json!({ "type": command, key: value, field: to }))
}

/// The choice that follows `now`, around.
fn after(choices: &Value, now: &Value) -> Option<Value> {
    let choices = choices.as_array()?;
    let at = choices.iter().position(|choice| choice == now)?;
    choices.get((at + 1) % choices.len()).cloned()
}

/// Tabs by place, sessions by place and by when they were last shown. `None`: not one of them.
fn numbered(id: &str, now: &Now) -> Option<Option<Value>> {
    let current = now.view("status")["current_session"].as_u64().unwrap_or(0);
    let focus_tab = |id: u64| json!({ "type": "focus_tab", "tab_id": id });
    let focus_session = |id: u64| json!({ "type": "focus_session", "session": id });
    let step = |all: &[u64], at: u64, by: usize| {
        let to = match all.iter().position(|id| *id == at) {
            Some(i) => *all.get((i + by) % all.len())?,
            None => *all.first()?,
        };
        (to != at).then_some(to)
    };
    let place = |prefix: &str| id.strip_prefix(prefix)?.parse::<usize>().ok()?.checked_sub(1);
    if let Some(i) = place("tab_") {
        return Some(Tab::shown(now).and_then(|t| t.strip().get(i).copied()).map(focus_tab));
    }
    if let Some(i) = place("session_") {
        return Some(open_sessions(now).get(i).copied().map(focus_session));
    }
    Some(match id {
        "next_tab" | "prev_tab" => Tab::shown(now).and_then(|t| {
            let strip = t.strip();
            step(&strip, t.id, if id == "next_tab" { 1 } else { strip.len() - 1 }).map(focus_tab)
        }),
        "next_session" | "prev_session" => {
            let open = open_sessions(now);
            step(&open, current, if id == "next_session" { 1 } else { open.len().saturating_sub(1) }).map(focus_session)
        }
        "recent_session" | "least_recent_session" => {
            let rows = now.view("sessions")["open"].as_array().into_iter().flatten();
            let others = rows.filter(|s| s["home"] != true && s["id"] != current).map(|s| (s["shown_at"].as_u64().unwrap_or(0), s["id"].as_u64().unwrap_or(0)));
            let found = if id == "recent_session" { others.max() } else { others.min() };
            found.map(|(_, id)| focus_session(id))
        }
        _ => return None,
    })
}

/// This Mac's, in the sidebar's order.
fn open_sessions(now: &Now) -> Vec<u64> {
    let rows = now.view("sessions")["open"].as_array().into_iter().flatten();
    rows.filter(|s| s["home"] != true && s["machine"].as_u64().unwrap_or(0) == 0).filter_map(|s| s["id"].as_u64()).collect()
}

/// The tab with the focus, among the others.
struct Tab<'a> {
    id: u64,
    row: &'a Value,
    all: &'a [Value],
}

impl<'a> Tab<'a> {
    fn shown(now: &'a Now) -> Option<Self> {
        let id = now.view("status")["active_tab"].as_u64().filter(|id| *id != 0)?;
        let all = now.view("tabs")["items"].as_array()?;
        Some(Self { id, row: all.iter().find(|t| t["id"] == id)?, all })
    }

    fn pane(&self) -> u64 {
        self.row["pane"].as_u64().unwrap_or(0)
    }

    /// Its pane's tabs, in order.
    fn strip(&self) -> Vec<u64> {
        let same = |t: &&Value| ["session", "set", "pane"].iter().all(|key| t[key] == self.row[key]);
        self.all.iter().filter(same).filter_map(|t| t["id"].as_u64()).collect()
    }
}

/// The panes beside one, and that one.
struct Panes<'a> {
    all: &'a [Value],
    own: &'a Value,
}

impl<'a> Panes<'a> {
    fn of(now: &'a Now, pane: u64) -> Option<Self> {
        let sessions = now.view("panes")["sessions"].as_array()?;
        sessions.iter().flat_map(|s| [&s["panes"], &s["ide"]["panes"]]).filter_map(Value::as_array).find_map(|all| Some(Self { all, own: all.iter().find(|p| p["id"] == pane)? }))
    }

    fn count(&self) -> usize {
        self.all.len()
    }

    fn beside(&self, direction: &str) -> Option<u64> {
        self.own[direction].as_u64()
    }
}

#[cfg(test)]
mod tests {
    use deckhand_kit::ACTIONS;
    use deckhand_wire::msg::CoreMsg;

    use super::*;

    /// Six sessions; the first has a pane in the middle of four others, nine tabs in it, and the
    /// second of them, a `kind`, has the focus.
    fn now(kind: &str, project: &str, on: bool) -> Now {
        let tab = |id: u64, kind: &str| json!({ "id": id, "session": 1, "set": "", "pane": 5, "kind": kind, "source": false });
        let tabs: Vec<_> = (10..19).map(|id| tab(id, if id == 11 { kind } else { "shell" })).collect();
        let sessions: Vec<_> =
            (1..=6).map(|id| json!({ "id": id, "shown_at": if id == 1 { 9 } else { 9 - id }, "machine": 0, "pi_session_id": format!("pi{id}"), "pinned": on, "hidden": false })).collect();
        let switches: Vec<_> = SWITCHES.iter().map(|(id, ..)| json!({ "id": id, "value": on })).collect();
        let bells: Vec<_> = ["finished", "waiting", "errors", "jobs"].iter().map(|kind| json!({ "kind": kind, "bell": on, "os": "always", "sound": "none" })).collect();
        let views = json!({
            "status": { "current_session": 1, "active_tab": 11, "left_open": true, "left_tab": "sessions", "session_project": 2 },
            "settings": { "term_text_pt": 14, "reduce_motion": on, "dim_panes_off": on, "items": switches, "notifications": bells, "choices": { "os": ["never", "background", "always"], "sound": ["none", "tink"] } },
            "tabs": { "main_tab": 10, "items": tabs },
            "panes": { "sessions": [{ "session": 1, "panes": [{ "id": 5, "left": 6, "right": 7, "up": 8, "down": 9 }, { "id": 6, "right": 5 }] }] },
            "sessions": { "view": "projects", "sort": "recent", "chat_sort": "attention", "open": sessions },
            "workspaces": { "selected": 2, "sort": "name", "items": [{ "id": 2, "machine": 0, "cwd": project, "pinned": on, "hidden": false }, { "id": 3, "machine": 0, "group": "chats", "cwd": "/chats" }] },
            "files": { "hide_ignored": on },
        });
        let mut store = ViewStore::new();
        store.apply_msg(&CoreMsg::parse(&json!({ "type": "view.full", "rev": 1, "views": views }).to_string()).unwrap());
        Now::of(&store, ProjectFiles { root: Some(project.into()), there: [true; 2] })
    }

    // The core reads every command there is, for every kind of tab: its name, and each argument's.
    #[test]
    fn every_actions_command_is_one_the_core_has() {
        let schema: Value = serde_json::from_str(include_str!("../../schema/released-v1.json")).unwrap();
        let known = |command: &Value| {
            let one = schema["commands"].as_array().unwrap().iter().find(|c| c["type"] == command["type"]).unwrap_or_else(|| panic!("the core has no {command}"));
            // the schema is not the core's own word on these (New_Claude_Tab, Markdown_Open)
            let off = |arg: &str| [("new_claude_tab", "harness"), ("markdown_open", "path")].iter().any(|(kind, own)| command["type"] == *kind && arg == *own);
            let args: Vec<&str> = one["args"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap()).collect();
            for (name, value) in command.as_object().unwrap().iter().filter(|(name, _)| *name != "type") {
                assert!(args.contains(&name.as_str()) || off(name), "{command}: it takes {args:?}");
                assert!(value.as_i64().is_none_or(|n| n >= 0), "{command}: the core refuses a number below 0");
            }
            for need in one["args"].as_array().unwrap().iter().filter(|a| a["required"] == true).map(|a| a["name"].as_str().unwrap()) {
                assert!(command.get(need).is_some() || off(need), "{command}: without {need}");
            }
        };
        let mut never: Vec<&str> = ACTIONS.iter().filter(|a| a.command_type.is_some()).map(|a| a.id).collect();
        for kind in ["shell", "browser", "app", "markdown", "editor", "claude"] {
            let now = now(kind, "/p", kind == "app");
            for action in ACTIONS {
                if let Some(command) = command_of(action.id, &now) {
                    known(&command);
                    never.retain(|id| *id != action.id);
                }
            }
        }
        for id in never.extract_if(.., |id| UserFiles::has(id)) {
            let path = UserFiles::new(&Env::default(), "/data".into()).path(id, &AtlasFolder::default());
            known(&now("shell", "/p", false).open_file(&path.unwrap()));
        }
        // the prompt's own button, and what app.rs does itself
        assert_eq!(
            never,
            ["cancel_pending", "browser_find", "quit", "show_files", "show_tools", "recent_tab", "files_reveal_active", "save_file", "save_all", "recovered_files", "edit_ui"],
            "an action that names a command, and never gets one"
        );
    }

    /// The core has 0 for its own default (`Set_Terminal_Text_Size`, src/core/commands.odin), so a step
    /// that lands on it must not stop the next one.
    #[test]
    fn code_grows_and_shrinks_from_every_size() {
        let core = |pt: u64| if pt == 14 { 0 } else { pt };
        let step = |set: u64, id: &str| {
            let mut now = now("shell", "/p", false);
            let (_, settings) = now.views.iter_mut().find(|(name, _)| *name == "settings").unwrap();
            Arc::make_mut(settings).value["term_text_pt"] = set.into();
            command_of(id, &now).map(|command| core(command["pt"].as_u64().unwrap()))
        };
        assert_eq!([step(0, "text_bigger"), step(15, "text_smaller"), step(0, "text_smaller"), step(13, "text_bigger")], [Some(15), Some(0), Some(13), Some(0)]);
        for (id, last) in [("text_bigger", *TEXT_PT.end()), ("text_smaller", *TEXT_PT.start())] {
            let mut size = 0;
            for _ in 0..20 {
                size = step(size, id).unwrap_or(size);
            }
            assert_eq!(size, last, "{id}");
        }
        assert_eq!((step(20, "text_reset"), step(0, "text_reset")), (Some(0), None));
    }

    #[cfg(unix)] // (its paths are whole ones there)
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

    #[test]
    fn an_action_is_the_command_for_what_is_on_screen() {
        let now = now("browser", "/p", true);
        for (id, command) in [
            ("next_tab", json!({ "type": "focus_tab", "tab_id": 12 })),
            ("tab_1", json!({ "type": "focus_tab", "tab_id": 10 })),
            ("next_session", json!({ "type": "focus_session", "session": 2 })),
            ("prev_session", json!({ "type": "focus_session", "session": 6 })),
            ("recent_session", json!({ "type": "focus_session", "session": 2 })),
            ("close_tab", json!({ "type": "close_tab", "tab_id": 11 })),
            ("toggle_left", json!({ "type": "set_layout", "left_open": false })),
            ("move_tab_right", json!({ "type": "move_tab", "tab_id": 11, "pane": 7 })),
            ("keep_sessions", json!({ "type": "set_keep_sessions", "on": false })),
            ("codex_full_access", json!({ "type": "set_claude_default_flags", "harness": "codex", "skip_permissions": false })),
            ("dim_panes", json!({ "type": "set_dim_panes", "on": true })),
            ("bell_os_jobs", json!({ "type": "set_notifications", "macos": { "jobs": "never" } })),
            ("bell_waiting", json!({ "type": "set_notifications", "waiting": false })),
            ("sort_chats", json!({ "type": "set_sort", "section": "chats", "by": "recent" })),
            ("unpin_session", json!({ "type": "set_pinned", "pi_session_id": "pi1", "pinned": false })),
            ("text_bigger", json!({ "type": "set_terminal_text_size", "pt": 15 })),
            // pages of Settings now: the left column has none of these
            ("show_tool_library", json!({ "type": "set_focus", "widget": "settings_tools" })),
            ("show_project_settings", json!({ "type": "set_focus", "widget": "settings:project_files" })),
            ("filter", json!({ "type": "set_focus", "widget": "sidebar_filter" })),
            ("shortcuts", json!({ "type": "set_focus", "widget": "shortcuts" })),
            ("chat_instructions", json!({ "type": "open_file", "path": Path::new("/chats").join("AGENTS.md"), "session": 1 })),
        ] {
            assert_eq!(command_of(id, &now), Some(command), "{id}");
        }
        for id in ["tab_10", "session_7", "pin_session", "markdown_edit", "app_inspect"] {
            assert_eq!(command_of(id, &now), None, "{id}: there is none");
        }
        let nothing = Now::of(&ViewStore::new(), ProjectFiles::default());
        for id in ["close_tab", "next_tab", "new_shell_tab", "text_bigger", "zoom_pane"] {
            assert_eq!(command_of(id, &nothing), None, "{id}: before the core said anything");
        }
    }
}

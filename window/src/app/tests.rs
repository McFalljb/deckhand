//! The window as its user and its core have it. The core is played over a real socket ([`super::stand_in`]). The tabs' own screens
//! still speak what they did ([`Screens`]) until W2-I's T3 moves the files.

use std::cell::Cell;
use std::os::unix::net::UnixStream;

use deckhand_wire::frame::JSON_CHANNEL;
use deckhand_wire::transport::Options;
use deckhand_wire::{CoreMsg, Kind, OwnedFrame, Transport};
use gpui_kit::{InputEvent as _, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoopTextSystem, Pixels, Point, WindowVisibility};

use super::stand_in::{Core, Window};
use super::*;
use crate::protected::PromptKey;

mod protected;
mod tabs;

// ---- windows ----

fn open_app(launch: Launch) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
    open_app_with(launch, None, (300.0, 200.0))
}

/// Without the app's own panels, whose scripts are most of what opening a window takes: a test that needs
/// them opens it with [`open_app_from`] or [`Desk::with_panels`]. `user`: the user's own UI files.
fn open_app_with(launch: Launch, user: Option<&Path>, size: (f32, f32)) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
    open_app_from(defaults_with(|_| false).path(), launch, user, size)
}

/// `defaults`: the window's own UI files.
pub(super) fn open_app_from(defaults: &Path, launch: Launch, user: Option<&Path>, size: (f32, f32)) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
    open_with_data(defaults, launch, user, size, None)
}

fn open_with_data(defaults: &Path, launch: Launch, user: Option<&Path>, (width, height): (f32, f32), data_dir: Option<PathBuf>) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
    let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets));
    cx.update(init);
    let opening = cx.update(|cx| {
        let bounds = Bounds { origin: Default::default(), size: size(px(width), px(height)) };
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
        let shell = ShellOptions { defaults_dir: defaults.to_owned(), user_dir: user.map(Path::to_owned), watch: Watch::Nothing };
        open_desk(opts, launch, Setup { shell, data_dir, shot: false }, cx, |_, _, _| {})
    });
    cx.run_until_parked();
    let (handle, view) = ready(opening).unwrap();
    (cx, handle, view.upgrade().unwrap())
}

/// The window has a core, as far as it goes by that.
fn live(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>) {
    cx.update(|cx| view.update(cx, |v, cx| v.set_connection(ConnectionState::Connected(CoreInfo::default()), cx)));
}
/// The window shows these views, though it has no link.
fn shows(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, views: Value) {
    cx.update(|cx| view.update(cx, |v, cx| takes(v, views, cx)));
}
fn takes(v: &mut DeckhandApp, views: Value, cx: &mut Context<DeckhandApp>) {
    let views: Views = serde_json::from_value(views).unwrap();
    let step = v.shell.update(cx, |shell, cx| {
        shell.came(CoreIs::nobodys(), None);
        shell.step(CoreIs::nobodys(), &views, cx)
    });
    if let Some(step) = step {
        v.with_tabs(cx, |tabs, views, cx| tabs.shows(CoreIs::nobodys(), &step, views, false, cx));
        v.steps(&step, cx);
    }
}

// ---- the core's views ----

fn of(mut row: Value, changes: Value) -> Value {
    row.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
    row
}
fn session(id: &str, changes: Value) -> Value {
    of(
        json!({ "session": id, "title": "Fix login", "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": [], "created": 1, "unsent_comments": 0 }),
        changes,
    )
}
fn tab(id: &str, shows: Value) -> Value {
    json!({ "tab": id, "session": "ses_1", "title": "", "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": shows })
}
fn project(id: &str, folder: &Path) -> Value {
    json!({ "project": id, "name": "site", "folder": folder, "repository": true, "mark": "quiet", "unseen": false, "missing": false, "temporary": false, "hidden": false })
}
fn navigation(changes: Value) -> Value {
    let at = json!({ "left_open": true, "right_open": false, "left_width": 300, "right_width": 300, "drawer_width": 400, "drawer_pinned": false, "sidebar": "projects", "folded": [], "sort": {} });
    of(at, changes)
}
fn settings(settings: Value) -> Value {
    json!({
        "settings": settings, "policy": { "level": "balanced", "names": {}, "within": [], "unread": [] }, "accounts": [], "choices": [], "folders": [], "extensions": [], "usage_sources": [],
        "web": { "on": false, "listening": false, "browsers": [] }, "reachable": false, "machines_on": false, "memory_on": false, "memory_days": 0, "memory_links": [], "plugins_on": false,
        "plugins_paused": false, "plugins_hide_rows": false, "remote_panels": [], "setup_done": true
    })
}
fn machine(id: &str, name: &str, state: &str) -> Value {
    json!({ "machine": id, "name": name, "state": state, "os": "macos", "arch": "arm64" })
}
fn workspaces(machines: Value) -> Value {
    json!({ "here": machine("0123456789abcdef", "here", "here"), "machines": machines, "order": [], "recent": [], "docks": [], "recipes": [] })
}
fn focus(widget: &str) -> Value {
    json!({ "type": "view.focus", "widget": widget })
}

// ---- a desk ----

/// What a pane draws: the terminal of the active tab.
const TERMINAL: &str = "div().size_full().child(deckhand.Surface.new('active', { kind: 'terminal' }))";

/// Both ends of the link that the tabs' own screens still speak.
struct Screens {
    window: Arc<Transport>,
    core: Transport,
}

impl Screens {
    fn connect(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>) -> Self {
        let (window, core) = UnixStream::pair().unwrap();
        let open = |sock| Transport::open(Box::new(sock), Options::default()).unwrap();
        let link = Self { window: Arc::new(open(window)), core: open(core) };
        cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.link.connect(Some(link.window.clone()));
                v.surfaces.clone().unwrap().update(cx, |s, cx| s.on_link_up(false, cx));
            })
        });
        link
    }

    /// What they sent since the last call.
    fn sent(&self) -> Vec<Value> {
        self.window.send_json(r#"{"type":"barrier"}"#).unwrap();
        let mut sent = Vec::new();
        loop {
            let frame = self.core.recv_timeout(Duration::from_secs(60)).unwrap().expect("the barrier");
            if frame.channel != JSON_CHANNEL {
                continue; // what is typed in a terminal
            }
            let v: Value = serde_json::from_slice(&frame.payload).unwrap();
            if v["type"] == "barrier" {
                return sent;
            }
            sent.push(v);
        }
    }
}

fn json_frame(text: &str) -> OwnedFrame {
    OwnedFrame { channel: JSON_CHANNEL, kind: Kind::Data as u8, payload: text.as_bytes().to_vec() }
}
/// The tabs' screens hear this.
fn hear(cx: &mut HeadlessAppContext, surfaces: &Entity<Surfaces>, frames: Vec<OwnedFrame>) {
    cx.update(|cx| {
        surfaces.update(cx, |s, cx| {
            for frame in frames {
                s.handle_core_msg(&CoreMsg::parse(std::str::from_utf8(&frame.payload).unwrap()).unwrap(), cx);
            }
        })
    });
}

/// A window with the menus and a pane that shows the tab with the focus, and a core that has these tabs in session 1; the first
/// one has the focus.
struct Desk {
    cx: HeadlessAppContext,
    handle: AnyWindowHandle,
    view: Entity<DeckhandApp>,
    surfaces: Entity<Surfaces>,
    core: Core,
    screens: Screens,
    /// What the core shows now, whole.
    shown: Value,
    /// What the core was told, beside its commands.
    told: Vec<Value>,
    _dirs: [tempfile::TempDir; 2],
}

impl Desk {
    fn new(tabs: Value) -> Self {
        Self::made(tabs, "{}", TERMINAL)
    }

    /// The pane of its tabs draws `body`.
    fn drawn(tabs: Value, body: &str) -> Self {
        Self::made(tabs, "{}", body)
    }

    fn made(tabs: Value, keys: &str, body: &str) -> Self {
        Self::open(tabs, defaults_with(|_| false).path(), Self::fixture(keys, body), WINDOW_MIN)
    }

    /// The app's own panels are there too, around a pane as [`Self::new`]'s.
    fn with_panels(tabs: Value, keys: &str) -> Self {
        Self::open(tabs, &host::defaults_dir().0, Self::fixture(keys, TERMINAL), WINDOW_MIN)
    }

    fn fixture(keys: &str, body: &str) -> tempfile::TempDir {
        let user = tempfile::tempdir().unwrap();
        std::fs::write(user.path().join("keys.json"), keys).unwrap();
        fixture_panel(user.path(), "panes", "work", body);
        user
    }

    fn open(tabs: Value, defaults: &Path, user: tempfile::TempDir, size: (f32, f32)) -> Self {
        let app = open_app_from(defaults, Launch::None, Some(user.path()), size);
        Self::from_window(tabs, user, app)
    }

    fn from_window(tabs: Value, user: tempfile::TempDir, app: (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>)) -> Self {
        let (mut window, desk) = Window::with(app, "");
        let (surfaces, dir) = with_surfaces(&mut window.cx, window.handle, &window.view);
        window.cx.update(|cx| window.view.update(cx, |v, cx| v.start_menus(cx)));
        window.cx.update_window(window.handle, |_, window, _| window.activate_window()).unwrap();
        let mut window = window.begins(desk);
        let (peer, told) = window.welcomes();
        let Window { mut cx, handle, view, listener, place } = window;
        let screens = Screens::connect(&mut cx, &view);
        let mut desk = Self { cx, handle, view, surfaces, core: Core::new(peer, listener, place), screens, shown: json!({}), told, _dirs: [user, dir] };
        desk.tabs(tabs);
        desk
    }

    /// The core has these tabs now. Each: its number, its kind as the tabs' screens call it, and that kind's fields.
    fn tabs(&mut self, tabs: Value) -> Vec<Value> {
        let rows = tabs.as_array().unwrap();
        let active = rows.first().map_or(json!(0), |t| t[0].clone());
        let state: Vec<Value> = rows.iter().map(|t| json!({"id": t[0], "machine": 0, "cwd": "/w", "pane": 1, "kind": {t[1].as_str().unwrap(): t[2]}})).collect();
        let sessions = json!({"open_sessions": [{"id": 1, "active_tab": active}], "current_session": 1});
        let docs = json!({"docs": [{"id": 3, "path": FILE, "tabs": [7], "rev": 1, "saved_rev": 1, "recovery": "eligible"}]});
        hear(&mut self.cx, &self.surfaces, vec![json_frame(&json!({"type": "state.full", "state": {"sessions": sessions, "tabs:1": state, "docs": docs}}).to_string())]);

        let id = |t: &Value| format!("tab_{t}");
        let row = |t: &Value| {
            let shows = match t[1].as_str().unwrap() {
                "shell_tab" => json!({ "kind": "shell", "state": "running" }),
                "browser_tab" => json!({ "kind": "browser", "url": t[2]["url"], "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100 }),
                "app_tab" => json!({ "kind": "app", "state": "running", "argv": [], "inspected": false }),
                "markdown_tab" => json!({ "kind": "doc", "view": "page", "path": t[2]["path"] }),
                _ => json!({ "kind": "doc", "view": "editor", "path": t[2]["path"] }),
            };
            (id(&t[0]), tab(&id(&t[0]), shows))
        };
        let ids: Vec<String> = rows.iter().map(|t| id(&t[0])).collect();
        let mut desk = json!({ "atlas_open": false, "left_tab": "sessions", "session": "ses_1" });
        let mut leaf = json!({ "kind": "pane", "pane": "pane_1", "tabs": ids });
        if let Some(first) = ids.first() {
            (desk["tab"], leaf["active"]) = (json!(first), json!(first));
        }
        self.views(json!({
            "desk": desk, "navigation": navigation(json!({})), "sessions": { "ses_1": session("ses_1", json!({ "tabs": ids })) },
            "tabs": Value::Object(rows.iter().map(row).collect()), "panes": { "ses_1": { "main": { "nodes": [leaf], "focused": "pane_1" } } },
        }))
    }

    /// The core's views change so. What was asked of it meanwhile.
    fn views(&mut self, views: Value) -> Vec<Value> {
        self.shown = of(self.shown.take(), views);
        self.core.shows(&self.shown);
        self.settle()
    }

    /// What came of the window's link, until nothing is on its way.
    fn hears(&mut self) -> Vec<Value> {
        self.core.hears(&mut self.cx)
    }

    /// Draws until nothing moves, and does each command as the core would. What was asked of it, the documents' own too.
    fn settle(&mut self) -> Vec<Value> {
        let mut asked = Vec::new();
        for _ in 0..6 {
            draw(&mut self.cx, self.handle);
            let (commands, told): (Vec<Value>, Vec<Value>) = self.screens.sent().into_iter().partition(|m| m["type"] == "command");
            self.told.extend(told);
            for m in commands {
                let data = match m["command"]["type"].as_str().unwrap() {
                    "doc_open" => {
                        let text = if m["command"]["path"].as_str().is_some_and(|path| path.ends_with("links.md")) { "# One\n\n[a](https://a.test)\n" } else { "one two one\n" };
                        json!({"doc_id": 3, "rev": 1, "saved_rev": 1, "eol": "lf", "readonly": false, "dirty": false, "link_serial": "1", "mine_rev": 0, "history_rev": 0, "text": text})
                    }
                    "doc_edit" => json!({"rev": 2}),
                    "doc_save" => json!({"saved_rev": 2}),
                    _ => json!({}),
                };
                hear(&mut self.cx, &self.surfaces, vec![json_frame(&json!({"type": "result", "id": m["id"], "result": {"ok": true, "data": data}}).to_string())]);
                asked.push(m["command"].clone());
            }
            for m in self.hears() {
                if m["type"] == "command" {
                    self.core.ends(&m, json!({ "end": "ok", "reply": {} }));
                    asked.push(m["command"].clone());
                } else {
                    self.told.push(m);
                }
            }
        }
        asked
    }

    /// The window's word of itself, as often as it was told since the last call.
    fn facts(&mut self) -> Vec<Value> {
        self.settle();
        self.told.extract_if(.., |m| m["type"] == "facts").collect()
    }

    fn run(&mut self, id: &str) -> Vec<Value> {
        self.settle();
        self.runs(id);
        self.settle()
    }
    /// Only that: what comes of it is still to be heard.
    fn runs(&mut self, id: &str) {
        let action = deckhand_kit::action(id).unwrap();
        self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(action, None, cx)));
    }

    fn press(&mut self, keys: &'static str) -> Vec<Value> {
        self.settle();
        let key = gpui_kit::Keystroke::parse(keys).unwrap();
        self.cx.update_window(self.handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
        self.settle()
    }

    fn enabled(&mut self, ids: &[&str]) -> Vec<bool> {
        self.cx.update(|cx| ids.iter().map(|id| menubar::is_enabled(cx, id)).collect())
    }

    fn ui(&mut self, field: &str) -> Value {
        self.cx.read_entity(&self.view, |v, cx| v.shell.read(cx).state()["ui"][field].clone())
    }

    fn toasts(&mut self) -> usize {
        self.cx.update_window(self.handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap()
    }

    /// What this machine was had do since the last call, of what begins so.
    fn did(&mut self, what: &str) -> Vec<String> {
        self.cx.update(|cx| self.view.update(cx, |v, _| std::mem::take(&mut v.machine.did).into_iter().filter(|did| did.starts_with(what)).collect()))
    }

    /// Whether the tab's own view has the keyboard.
    fn focused(&mut self, tab: u64) -> bool {
        let surfaces = self.surfaces.clone();
        self.cx.update_window(self.handle, |_, window, cx| surfaces.read(cx).focus_handle(TabId::here(tab), cx).unwrap().is_focused(window)).unwrap()
    }

    fn blur(&mut self) {
        self.cx.update_window(self.handle, |_, window, cx| window.blur(cx)).unwrap();
    }

    /// A press in Settings, up to its answer.
    fn set_editor(&mut self, settings: Value) -> Result<(), String> {
        let answer = self.ask_editor(settings);
        self.cx.run_until_parked();
        answer.take().expect("an answer")
    }

    fn ask_editor(&mut self, mut settings: Value) -> Rc<Cell<Option<Result<(), String>>>> {
        settings["type"] = json!("set_editor");
        let answer = Rc::new(Cell::new(None));
        let to = answer.clone();
        self.cx.update(|cx| self.view.update(cx, |v, cx| v.set_editor(&settings, move |_, done, _| to.set(Some(done)), cx)));
        answer
    }
}

const FILE: &str = "/p/a.txt";

#[test]
fn check_reads_the_apps_files_and_the_users() {
    const {
        assert!(gpui_kit::GPUI_FAST, "W0-C locks gpui-fast backend");
    }
    let defaults = host::defaults_dir().0;
    let checked = |user: Option<&Path>| {
        let mut errors = Vec::new();
        (check_files(&defaults, user, &mut errors), String::from_utf8(errors).unwrap())
    };
    assert_eq!(checked(None), (0, String::new()));
    let user = tempfile::tempdir().unwrap();
    fixture_panel(user.path(), "mine", "kit_gallery", "div()");
    assert_eq!(checked(Some(user.path())), (0, String::new()));
    std::fs::write(user.path().join("panels/mine/main.js"), "export default class {").unwrap();
    let (status, errors) = checked(Some(user.path()));
    assert!(status == 1 && errors.contains("panels/mine"), "{status}: {errors}");
}

/// A panel in the user's folder that draws `body`.
pub(super) fn fixture_panel(user: &Path, name: &str, slot: &str, body: &str) {
    fixture_view(user, name, slot, "", body);
}

/// ...after `init`.
pub(super) fn fixture_view(user: &Path, name: &str, slot: &str, init: &str, body: &str) {
    let dir = user.join("panels").join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("panel.json"), json!({ "slot": slot }).to_string()).unwrap();
    let main = format!(
        "import {{ View, div }} from \"gpui-kit\";\nimport * as ui from \"deckhand-ui\";\nimport * as deckhand from \"deckhand\";\nexport default class extends View {{\n  init(props, cx) {{ {init} }}\n  render(cx) {{ return {body}; }}\n}}\n"
    );
    std::fs::write(dir.join("main.js"), main).unwrap();
}

#[test]
fn arguments_only_an_in_process_core_reads_are_said() {
    assert!(separate_core_notes(&AppArgs { dir: Some("/p".into()), claude: true, ..Default::default() }).is_empty());
    let notes = separate_core_notes(&AppArgs { fresh: true, token_kind: Some("script".into()), ..Default::default() });
    assert_eq!(notes.len(), 2);
    assert!(notes[0].starts_with("--fresh") && notes[1].starts_with("--print-token script"), "{notes:?}");
}

// ---- what the user does, and the core shows ----

/// The menus tick what the window shows, whoever turned to it, and the look that is drawn.
#[test]
fn the_menus_tick_the_mode_and_the_look_on_screen() {
    let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
    let ticked = |desk: &mut Desk| {
        let of = ["show_sessions", "show_files", "show_jobs", "show_mods", "settings_tab", "look_deckhand", "look_standard", "look_warm", "toggle_left", "appearance_dark", "reduce_motion"];
        desk.cx.update(|cx| of.into_iter().filter(|id| menubar::item_state(cx, id).unwrap().1).collect::<Vec<_>>())
    };
    let page = |left: &str| json!({ "atlas_open": false, "left_tab": left, "session": "ses_1", "tab": "tab_7" });
    let theme = |theme: &str| settings(json!([{ "name": "theme", "value": theme }]));
    for (left, widget, look, want) in [
        ("sessions", "", "deckhand", vec!["show_sessions", "look_deckhand", "toggle_left"]),
        ("jobs", "", "standard", vec!["show_jobs", "look_standard", "toggle_left"]),
        ("all_jobs", "", "warm", vec!["show_jobs", "look_warm", "toggle_left"]),
        ("plugins", "", "warm", vec!["show_mods", "look_warm", "toggle_left"]),
        ("sessions", "settings", "warm", vec!["settings_tab", "look_warm", "toggle_left"]),
        ("services", "", "warm", vec!["look_warm", "toggle_left"]),
    ] {
        let at = if widget.is_empty() { json!({}) } else { json!({ "focus": widget }) };
        desk.views(json!({ "desk": page(left), "navigation": navigation(at), "settings": theme(look) }));
        assert_eq!(ticked(&mut desk), want, "{left} {widget}");
    }
    let on = json!([{ "name": "theme", "value": "warm" }, { "name": "appearance", "value": "dark" }, { "name": "reduce_motion", "value": true }]);
    desk.views(json!({ "desk": page("sessions"), "navigation": navigation(json!({ "left_open": false })), "settings": settings(on) }));
    assert_eq!(ticked(&mut desk), ["show_sessions", "look_warm", "appearance_dark", "reduce_motion"]);
    desk.run("show_files");
    assert!(ticked(&mut desk).contains(&"show_files"));
}

// It is shown before the core answers. If that refuses it, it goes.
#[test]
fn what_the_core_refuses_to_open_is_closed_again() {
    let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
    desk.settle();
    desk.runs("settings");
    assert_eq!(desk.ui("settings_open"), json!(true));
    let asked = desk.hears().into_iter().find(|m| m["command"] == focus("settings")).unwrap();
    let toasts = desk.toasts();
    desk.core.ends(&asked, json!({ "end": "refused", "refusal": { "code": "not_now", "message": "Something is installed." } }));
    desk.settle();
    assert_eq!([desk.ui("settings_open"), desk.ui("settings_pending")], [Value::Null, Value::Null]);
    assert_eq!(desk.toasts(), toasts + 1);
}

/// A panel that runs `command` when it is pressed, and says how each ended.
fn asking(command: Value) -> String {
    format!("div().id('all').size_full().on_click(() => deckhand.command({command}).then((it) => deckhand.setUi({{ ended: [...(deckhand.store.getState().ui.ended ?? []), it] }})))")
}
fn middle() -> Point<Pixels> {
    gpui_kit::point(px(WINDOW_MIN.0 / 2.0), px(WINDOW_MIN.1 / 2.0))
}

fn script_runs(desk: &mut Desk, id: &str) {
    for origin in [Origin::Bundled, Origin::UserOverride] {
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.run_action(deckhand_kit::action(id).unwrap(), Some(origin), cx)));
        assert!(desk.settle().is_empty(), "{id}");
    }
}

#[test]
fn registry_pending_answers_need_the_protected_key() {
    for (id, key, expected) in [("confirm_pending", "enter", "confirm.accept"), ("cancel_pending", "escape", "confirm.cancel")] {
        let mut desk = Desk::new(json!([]));
        let question = json!({ "kind": "confirm", "command": "session.close", "summary": "Close it?", "may_cancel": true, "token": "f".repeat(32) });
        desk.views(json!({ "confirmations": { "ask_1": { "ask": "ask_1", "by": {"kind": "user_here"}, "at": 1, "asked": question } } }));
        desk.cx.advance_clock(crate::protected::ARM_DELAY);
        desk.press("tab");
        script_runs(&mut desk, id);
        assert!(desk.run(id).is_empty());
        let mut want = json!({ "type": expected, "ask": "ask_1" });
        if key == "enter" {
            want["token"] = json!("f".repeat(32));
        }
        assert_eq!(desk.press(key), [want]);
    }
}

#[test]
fn registry_explorer_and_settings_use_the_current_project() {
    let mut desk = Desk::new(json!([]));
    for id in ["files_reveal_finder", "settings_refresh"] {
        assert!(desk.cx.read_entity(&desk.view, |v, cx| v.does(id, v.now(cx), cx).is_none()));
    }
    let folder = tempfile::tempdir().unwrap();
    desk.views(json!({ "projects": { "prj_1": project("prj_1", folder.path()) }, "desk": { "atlas_open": false, "left_tab": "sessions", "project": "prj_1" } }));
    assert!(desk.run("files_reveal_finder").is_empty());
    assert!(desk.ui("explorer_ask").is_null(), "no right to reveal files");
    desk.views(json!({ "actions": {"can": ["file.reveal_outside"]} }));
    assert!(desk.run("files_reveal_finder").is_empty());
    assert_eq!(desk.ui("explorer_ask")["what"], "finder");
    assert_eq!(desk.enabled(&["edit_project_settings"]), [false]);
    std::fs::create_dir(folder.path().join(".pi")).unwrap();
    std::fs::write(folder.path().join(".pi/settings.json"), "{}").unwrap();
    assert!(desk.run("settings_refresh").is_empty());
    assert_eq!(desk.enabled(&["edit_project_settings"]), [true]);
}

#[test]
fn registry_answer_opens_only_the_inspector_for_an_open_item() {
    let mut desk = Desk::new(json!([]));
    let item = json!({ "asked": { "item": "one", "question": "Which?" }, "rev": 2, "state": { "state": "open" }, "free_text": true });
    let agent = tab("tab_1", json!({ "kind": "agent", "agent": "agt_1", "action_items": [item] }));
    desk.views(json!({ "actions": {"can": ["action_item.answer", "view.layout"]}, "tabs": { "tab_1": agent } }));
    assert!(desk.run("answer_action_item").is_empty()); // not in this session
    assert!(desk.ui("answer_open").is_null());
    desk.views(json!({ "sessions": { "ses_1": session("ses_1", json!({ "tabs": ["tab_1"] })) } }));
    script_runs(&mut desk, "answer_action_item");
    assert!(desk.ui("answer_open").is_null());
    assert_eq!(desk.run("answer_action_item"), [json!({ "type": "view.layout", "right_open": true })]);
    assert_eq!(desk.ui("answer_open"), true);
    desk.views(json!({ "navigation": navigation(json!({ "right_open": true })) }));
    assert!(desk.run("answer_action_item").is_empty());
}

fn inbox() -> Value {
    json!({ "actions": {"can": ["proposal.approve", "proposal.dismiss"]}, "atlas": { "name": "Atlas", "open": true, "mark": "quiet", "unread": 0, "memory_indexing": false,
        "proposals": [{ "proposal": "prop_1", "kind": "skill", "summary": "First", "at": 1, "scope": {"all": true} },
                      { "proposal": "prop_2", "kind": "skill", "summary": "Second", "at": 2, "scope": {"projects": ["prj_1"], "harnesses": ["claude"]} }] } })
}

#[test]
fn registry_atlas_reviews_only_the_selected_proposal_and_scope() {
    let mut desk = Desk::new(json!([]));
    desk.views(inbox());
    for (id, want) in [
        ("atlas_inbox_approve", json!({ "type": "proposal.approve", "proposal": "prop_2", "scope": {"harnesses": ["claude"]} })),
        ("atlas_inbox_dismiss", json!({ "type": "proposal.dismiss", "proposal": "prop_2", "remember": true })),
        ("atlas_inbox_dismiss_once", json!({ "type": "proposal.dismiss", "proposal": "prop_2" })),
    ] {
        let select = |desk: &mut Desk, value| desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("atlas_proposal", value, cx)));
        select(&mut desk, Value::Null);
        assert_eq!(desk.enabled(&[id]), [false]);
        assert!(desk.run(id).is_empty());
        assert!(prompt(&desk.cx, &desk.view).is_none());
        select(&mut desk, json!({"proposal": "prop_2", "scope": {"harnesses": ["claude"]}}));
        assert_eq!(desk.enabled(&[id]), [true]);
        desk.views(json!({ "actions": {"can": []} }));
        assert_eq!(desk.enabled(&[id]), [false]);
        desk.views(json!({ "actions": {"can": ["proposal.approve", "proposal.dismiss"]} }));
        assert_eq!(desk.enabled(&[id]), [true]);
        script_runs(&mut desk, id);
        assert!(prompt(&desk.cx, &desk.view).is_none());
        assert!(desk.run(id).is_empty());
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
        assert_eq!(desk.settle(), [want]);
    }
}

#[test]
fn registry_panel_proposals_require_consent_and_the_same_core_row() {
    for kind in ["proposal.approve", "proposal.dismiss"] {
        let command = json!({ "type": kind, "proposal": "prop_1" });
        let mut desk = Desk::drawn(json!([]), &asking(command.clone()));
        desk.views(inbox());
        for change in [false, true] {
            click(&mut desk.cx, desk.handle, middle());
            assert!(desk.settle().is_empty());
            if change {
                let mut changed = inbox();
                changed["atlas"]["proposals"][0]["summary"] = "Another change".into();
                desk.views(changed);
            }
            answer(&mut desk.cx, desk.handle, &desk.view, if change { Choice::Approve } else { Choice::Cancel });
            assert!(desk.settle().is_empty());
            assert_eq!(desk.ui("ended").as_array().unwrap().last().unwrap()["end"], "refused");
        }
        click(&mut desk.cx, desk.handle, middle());
        assert!(desk.settle().is_empty());
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
        assert_eq!(desk.settle(), [command]);
    }
}

// A question is not an end. Only the protected screen sees its token.
#[test]
fn a_question_does_not_end_a_panels_command() {
    let mut desk = Desk::drawn(json!([]), &asking(json!({ "type": "session.close", "session": "ses_1" })));
    desk.settle();
    click(&mut desk.cx, desk.handle, middle());
    let asked = desk.hears().into_iter().find(|m| m["command"]["type"] == "session.close").expect("the panel's command");
    let token = "f".repeat(32);
    let question = json!({ "kind": "confirm", "command": "session.close", "summary": "Close it?", "may_cancel": true, "token": token });
    desk.views(json!({ "confirmations": { "ask_1": { "ask": "ask_1", "by": {"kind": "user_here"}, "at": 1, "asked": question } } }));
    assert!(prompt(&desk.cx, &desk.view).is_some());
    assert!(!desk.cx.read_entity(&desk.view, |v, cx| v.shell.read(cx).state().to_string().contains(&token)));
    desk.core.answers(&asked, json!({ "state": "needs_confirmation", "ask": "ask_1", "summary": "Close it?", "may_cancel": true, "token": token }));
    assert!(desk.hears().iter().all(|m| m["type"] != "command"));
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
    let cancel = desk.hears().into_iter().find(|m| m["type"] == "command").expect("the user's answer");
    assert_eq!(cancel["command"], json!({ "type": "confirm.cancel", "ask": "ask_1" }));
    draw(&mut desk.cx, desk.handle);
    assert_eq!(desk.ui("ended"), Value::Null, "it isn't over");
    assert_eq!(desk.cx.read_entity(&desk.view, |v, _| v.askers.whose("ask_1".parse().unwrap()).cloned()), Some(Origin::UserOverride));
    desk.views(json!({ "confirmations": {} }));
    desk.core.ends(&cancel, json!({ "end": "ok", "reply": {} }));
    desk.hears();
    draw(&mut desk.cx, desk.handle);
    assert_eq!(desk.ui("ended"), Value::Null, "that was the end of the other one");
    desk.core
        .says(json!({ "type": "finished", "id": asked["id"], "serial": 3, "needs": { "epoch": "1", "rev": 1 }, "answer": { "end": "refused", "refusal": { "code": "declined", "message": "No." } } }));
    desk.settle();
    assert_eq!(desk.ui("ended")[0]["refusal"]["code"], "declined");
    assert!(desk.cx.read_entity(&desk.view, |v, cx| v.askers.is_empty() && !v.shell.read(cx).state().to_string().contains(&"f".repeat(32))));
}

// What wasn't sent did nothing; of what was sent only a core can tell what became of it, and perhaps none can. The panel hears which,
// and the core never hears what no panel may send.
#[test]
fn a_lost_link_ends_what_waits_and_nothing_a_panel_may_not_send_goes_out() {
    let mut desk = Desk::drawn(json!([]), &asking(json!({ "type": "project.rescan" })));
    desk.settle();
    click(&mut desk.cx, desk.handle, middle());
    let asked = desk.hears().into_iter().find(|m| m["command"]["type"] == "project.rescan").expect("the panel's command");
    desk.core.is_cut(&mut desk.cx);
    draw(&mut desk.cx, desk.handle);
    assert_eq!(desk.ui("ended"), Value::Null, "the next core may know");
    click(&mut desk.cx, desk.handle, middle());
    draw(&mut desk.cx, desk.handle);
    let offline = json!({ "end": "not_run", "why": "offline" });
    assert_eq!(desk.ui("ended"), json!([offline]));
    desk.core.welcomes(2, &desk.shown);
    let about = desk.hears().into_iter().find(|m| m["type"] == "command").expect("it is asked");
    assert_eq!(about["command"], json!({ "type": "request.outcome", "request": asked["id"] }));
    desk.core.ends(&about, json!({ "end": "ok", "reply": { "state": "unknown" } }));
    assert!(desk.settle().is_empty(), "and nothing is sent again");
    assert_eq!(desk.ui("ended"), json!([offline, { "end": "unknown" }]));
    assert!(desk.cx.read_entity(&desk.view, |v, _| v.asked.is_empty() && v.askers.is_empty()));

    let mut desk = Desk::drawn(json!([]), &asking(json!({ "type": "confirm.accept", "ask": "ask_1", "token": "f".repeat(32) })));
    desk.settle();
    click(&mut desk.cx, desk.handle, middle());
    assert!(desk.hears().iter().all(|m| m["type"] != "command"));
    draw(&mut desk.cx, desk.handle);
    assert_eq!(desk.ui("ended"), json!([{ "end": "not_run", "why": "not_allowed" }]));
}

// However often the views moved, and whatever else was said in between: one change of the panels' store, and then each end.
#[test]
fn what_comes_at_once_changes_the_panels_store_once() {
    const TIMES: usize = 10;
    let user = Desk::fixture("{}", "div()");
    let counts = "deckhand.store.subscribe((now, was) => { if (now.views !== was.views) deckhand.setUi({ changes: (now.ui.changes ?? 0) + 1 }); });";
    let command = "deckhand.command({ type: 'project.rescan' }).then((it) => { const { ui, views } = deckhand.store.getState(); deckhand.setUi({ ended: [...(ui.ended ?? []), [it.reply.n, views.sessions.ses_1.title]] }); })";
    fixture_view(user.path(), "panes", "work", counts, &format!("div().id('all').size_full().on_click(() => {{ for (let i = 0; i < {TIMES}; i++) void {command}; }})"));
    let mut desk = Desk::open(json!([]), defaults_with(|_| false).path(), user, WINDOW_MIN);
    desk.settle();
    click(&mut desk.cx, desk.handle, middle());
    let asked: Vec<Value> = desk.hears().into_iter().filter(|m| m["type"] == "command").collect();
    assert_eq!(asked.len(), TIMES);
    let before = desk.ui("changes").as_u64().expect("it counts");
    let all = asked.into_iter().enumerate().map(|(n, asked)| (json!({ "ses_1": session("ses_1", json!({ "title": n.to_string() })) }), asked, json!({ "n": n })));
    desk.core.moves_and_ends(all);
    desk.hears();
    draw(&mut desk.cx, desk.handle);
    // (whose promise goes on first is the test's scheduler's to choose)
    let mut ended = desk.ui("ended").as_array().unwrap().clone();
    ended.sort_by_key(|one| one[0].as_u64());
    assert_eq!(ended, (0..TIMES).map(|n| json!([n, (TIMES - 1).to_string()])).collect::<Vec<_>>());
    assert_eq!(desk.ui("changes").as_u64().unwrap() - before, 1);
}

// An action is no way around what a script may not send. The user's own menus and keys run them all.
#[test]
fn a_scripts_action_sends_nothing_a_script_may_not() {
    use deckhand_shell::HostApi as _;
    let mut desk = Desk::new(json!([[7, "browser_tab", { "url": "https://a.test" }]]));
    let mut page = desk.shown["tabs"]["tab_7"].clone();
    page["shows"]["popup"] = json!({ "ask": "ask_1", "url": "https://b.test" });
    desk.views(json!({ "tabs": { "tab_7": page } }));
    let host = desk.cx.read_entity(&desk.view, |v, _| v.host.clone());
    let mut refused = Vec::new();
    for action in ACTIONS {
        let command = desk.cx.read_entity(&desk.view, |v, cx| commands::command_of(action.id, v.now(cx)));
        if !command.as_ref().is_some_and(|command| commands::refused(command).is_some()) {
            continue;
        }
        for of in [Origin::Bundled, Origin::UserOverride] {
            desk.cx.update(|cx| desk.view.update(cx, |_, cx| host.run_action(action, of, cx)));
            assert!(desk.settle().is_empty(), "{}", action.id);
        }
        refused.push(action.id);
        assert_eq!(desk.run(action.id), [serde_json::to_value(command).unwrap()], "the user's own");
    }
    assert_eq!(refused, ["browser_agent_takeover", "browser_agent_handback", "browser_open_popup"]);
}

/// Of a command that is the user's own: until the core's first answer, and only once.
#[test]
fn a_command_is_timed_until_the_core_answers() {
    let mut desk = Desk::new(json!([]));
    desk.settle();
    let timed = |desk: &Desk| {
        let shot = desk.cx.read_entity(&desk.view, |v, cx| v.shell.read(cx).perf_snapshot());
        shot["commands"].as_array().unwrap().iter().map(|c| (c["type"].as_str().unwrap().to_string(), c["count"].as_u64().unwrap())).collect::<Vec<_>>()
    };
    desk.runs("rescan");
    let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert!(timed(&desk).is_empty());
    desk.core.ends(&asked, json!({ "end": "ok", "reply": {} }));
    desk.settle();
    assert_eq!(timed(&desk), [("project.rescan".to_string(), 1)]);
}

#[test]
fn the_dock_says_how_many_sessions_need_the_user() {
    const NEAR: &str = "1111111111111111";
    const FAR: &str = "2222222222222222";
    let mut desk = Desk::new(json!([]));
    let (near, far) = (format!("ses_6@{NEAR}"), format!("ses_7@{FAR}"));
    let rows = [("ses_1", "waiting"), ("ses_2", "question"), ("ses_3", "error"), ("ses_4", "unseen"), ("ses_5", "waiting"), (&near, "waiting"), (&far, "waiting")];
    let sessions = Value::Object(rows.map(|(id, mark)| (id.to_owned(), session(id, json!({ "mark": mark })))).into_iter().collect());
    let machines = |two: &str| json!({ "workspaces": workspaces(json!([machine(NEAR, "studio", "online"), machine(FAR, "far", two)])) });
    let on = |on: bool| json!({ "settings": settings(json!([{ "name": "notifications", "value": { "dock_badge": on } }])) });
    let atlas = json!({ "name": "Atlas", "open": false, "mark": "waiting", "unread": 0, "proposals": [], "memory_indexing": false, "session": "ses_5" });
    desk.did("");
    let mut badges = |views: Value| {
        desk.views(views);
        desk.did("badge")
    };
    assert_eq!(badges(of(machines("offline"), json!({ "sessions": sessions, "atlas": atlas }))), ["badge 3"], "neither Atlas's own, nor one that isn't connected");
    assert_eq!(badges(machines("online")), ["badge 4"]);
    assert!(badges(machines("online")).is_empty(), "the same");
    assert_eq!(badges(on(false)), ["badge 0"]);
    assert_eq!(badges(on(true)), ["badge 4"]);
    // without its core the window doesn't know of any, and with it, of the same ones
    desk.core.is_cut(&mut desk.cx);
    assert_eq!(desk.did("badge"), ["badge 0"]);
    desk.core.welcomes(1, &desk.shown);
    desk.hears();
    assert_eq!(desk.did("badge"), ["badge 4"]);
}

#[test]
fn the_windows_title_and_frame_follow_the_session_and_the_look() {
    const FAR: &str = "2222222222222222";
    let mut desk = Desk::new(json!([]));
    let title = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, _| window.window_title()).unwrap();
    desk.views(json!({ "projects": { "prj_3": project("prj_3", Path::new("/p")) }, "sessions": { "ses_1": session("ses_1", json!({ "project": "prj_3" })) } }));
    assert_eq!(title(&mut desk), "site · Fix login — Deckhand");
    let far = format!("ses_1@{FAR}");
    let shown = json!({ "atlas_open": false, "left_tab": "sessions", "session": far });
    desk.views(json!({ "desk": shown, "sessions": { &far: session(&far, json!({ "title": "" })) }, "workspaces": workspaces(json!([machine(FAR, "studio", "online")])) }));
    assert_eq!(title(&mut desk), "studio · Chat · Untitled session — Deckhand");
    desk.views(json!({ "desk": { "atlas_open": false, "left_tab": "sessions" }, "sessions": {} }));
    assert_eq!(title(&mut desk), "Deckhand");
    desk.did("");
    for (mode, does) in [("dark", vec!["wear dark"]), ("dark", vec![]), ("light", vec!["wear light"]), ("system", vec!["wear system"])] {
        desk.views(json!({ "settings": settings(json!([{ "name": "appearance", "value": mode }])) }));
        assert_eq!(desk.did("wear"), does, "{mode}");
    }
}

// The core reads the accounts again and again only while the user looks at them.
#[test]
fn the_core_hears_what_only_the_window_knows() {
    let mut desk = Desk::new(json!([]));
    let first = desk.facts();
    let first = first.last().expect("on each link");
    assert_eq!([&first["focused"], &first["hidden"], &first["usage_visible"], &first["scale"], &first["fps"]], [&json!(true), &json!(false), &json!(false), &json!(2.0), &json!(60)], "{first}");
    assert!(desk.facts().is_empty(), "nothing changed, nothing sent");
    let last = |desk: &mut Desk, what: &str| desk.facts().last().map(|facts| facts[what].clone());
    desk.views(json!({ "navigation": navigation(json!({ "focus": "usage" })) }));
    assert_eq!(last(&mut desk, "usage_visible"), Some(json!(true)));
    for (visibility, sees) in [(WindowVisibility::Hidden, false), (WindowVisibility::Visible, true)] {
        desk.cx.simulate_window_visibility_change(desk.handle, visibility);
        assert_eq!(last(&mut desk, "usage_visible"), Some(json!(sees)), "{visibility:?}");
    }
    desk.views(json!({ "navigation": navigation(json!({})) }));
    assert_eq!(last(&mut desk, "usage_visible"), Some(json!(false)));
    desk.cx.simulate_window_scale_factor_change(desk.handle, 1.0);
    assert_eq!(last(&mut desk, "scale"), Some(json!(1.0)), "moved to another screen");
    let screen = desk.cx.update_window(desk.handle, |_, window, cx| window.display(cx).unwrap().id()).unwrap();
    for hertz in [240, 144] {
        desk.cx.simulate_display_refresh_interval_change(screen, Some(Duration::from_secs_f64(1.0 / f64::from(hertz))));
        assert_eq!(last(&mut desk, "fps"), Some(json!(hertz)));
        assert_eq!(desk.cx.read_entity(&desk.surfaces, |s, cx| s.app_display(cx)), (hertz, 1.0));
    }
}

// By the very pane, not by what is in it: one that isn't drawn has no size, and one whose place is another's now has none either.
#[test]
fn the_core_hears_how_large_each_pane_is_that_is_drawn() {
    let places = "div().flex().size_full().child(div().w_1_2().h_full().child(deckhand.Surface.new('active', { kind: 'terminal', pane: 'pane_1' }))).when(this.two.value, (el) => el.child(div().w_1_2().h_full().child(deckhand.Surface.new('other', { kind: 'terminal', pane: 'pane_2' }))))";
    let user = Desk::fixture("{}", "div()");
    fixture_view(user.path(), "panes", "work", "this.two = deckhand.watch((s) => s.ui.two ?? true);", places);
    let mut desk = Desk::open(json!([[7, "shell_tab", {}]]), defaults_with(|_| false).path(), user, WINDOW_MIN);
    let split = json!({ "kind": "split", "split": "split_1", "side_by_side": true, "per_mille": 500 });
    let leaf = |pane: &str| json!({ "kind": "pane", "pane": pane, "within": "split_1", "tabs": [] });
    let sizes = |desk: &mut Desk| {
        desk.settle();
        let last = desk.told.extract_if(.., |m| m["type"] == "panes").last();
        last.map(|m| m["panes"].as_array().unwrap().iter().map(|one| (one["pane"].as_str().unwrap().to_owned(), one["grid"]["cols"].as_u64().unwrap())).collect::<Vec<_>>())
    };
    desk.told.clear();
    desk.views(json!({ "panes": { "ses_1": { "main": { "nodes": [split, leaf("pane_1"), leaf("pane_2")], "focused": "pane_1" } } } }));
    let both = sizes(&mut desk).expect("they are drawn");
    assert_eq!(both.iter().map(|(pane, _)| &**pane).collect::<Vec<_>>(), ["pane_1", "pane_2"]);
    assert!(both.iter().all(|(_, cols)| (10..WINDOW_MIN.0 as u64 / 2).contains(cols)), "{both:?}");
    desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("two", false.into(), cx)));
    assert_eq!(sizes(&mut desk), Some(vec![both[0].clone()]), "what isn't drawn any more has none");
    assert_eq!(sizes(&mut desk), None, "and it is said once");
}

// A panel names a tab's place by the tab: with another one in the same pane the new place is drawn first, and then the old one goes.
#[test]
fn a_pane_keeps_its_room_when_another_tab_is_in_it() {
    let place = "div().size_full().child(deckhand.Surface.new(this.tab.value, { kind: 'terminal', pane: 'pane_1' }))";
    let user = Desk::fixture("{}", "div()");
    fixture_view(user.path(), "panes", "work", "this.tab = deckhand.watch((s) => s.ui.tab ?? 'one');", place);
    let mut desk = Desk::open(json!([[7, "shell_tab", {}]]), defaults_with(|_| false).path(), user, WINDOW_MIN);
    let room = |desk: &Desk| desk.cx.read_entity(&desk.view, |v, _| v.places.as_ref().unwrap().room_of("pane_1".parse().unwrap()));
    let whole = room(&desk);
    assert!(whole.is_some());
    desk.told.clear();
    for tab in ["two", "one"] {
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("tab", tab.into(), cx)));
        desk.settle();
        assert_eq!(room(&desk), whole, "{tab}");
    }
    assert!(desk.told.iter().all(|m| m["type"] != "panes"), "the core hears of no other size: {:?}", desk.told);
}

// The menus are made without asking the disk, and hear of the files once somebody else did.
#[test]
fn the_menus_never_wait_for_the_disk() {
    let (with, without) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    std::fs::create_dir(with.path().join(".pi")).unwrap();
    std::fs::write(with.path().join(".pi/settings.json"), "{}").unwrap();
    let (mut cx, _, view) = open_app(Launch::None);
    live(&mut cx, &view);
    cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
    let to = |cx: &mut HeadlessAppContext, id: &str| {
        let projects = json!({ "prj_1": project("prj_1", with.path()), "prj_2": project("prj_2", without.path()) });
        shows(cx, &view, json!({ "desk": { "atlas_open": false, "left_tab": "sessions", "project": id }, "projects": projects }));
    };
    let enabled = |cx: &mut HeadlessAppContext| cx.update(|cx| ["edit_project_settings", "edit_claude_project_settings"].map(|id| menubar::is_enabled(cx, id)));
    cx.run_until_parked();
    to(&mut cx, "prj_1");
    assert_eq!(enabled(&mut cx), [false, false], "nobody looked yet: this thread did not");
    cx.run_until_parked();
    assert_eq!(enabled(&mut cx), [true, false]);
    let command = cx.read_entity(&view, |v, cx| commands::command_of("edit_project_settings", v.now(cx)));
    assert_eq!(serde_json::to_value(command).unwrap(), json!({ "type": "file.show", "path": with.path().join(".pi/settings.json") }));

    // what was found of a project that is no longer on screen
    to(&mut cx, "prj_2");
    assert_eq!(enabled(&mut cx), [false, false], "at once");
    cx.run_until_parked();
    let late = ProjectFiles::look_up(Some(with.path().into()));
    cx.update(|cx| view.update(cx, |v, cx| v.files_found(v.files_gen, late, cx)));
    assert_eq!(enabled(&mut cx), [false, false]);
    cx.read_entity(&view, |v, _| assert_eq!(v.files.root.as_deref(), Some(without.path())));
    // both on their way at once
    to(&mut cx, "prj_1");
    to(&mut cx, "prj_2");
    cx.run_until_parked();
    assert_eq!(enabled(&mut cx), [false, false]);

    // the same project twice, and the first answer comes last
    to(&mut cx, "prj_1");
    let settings = with.path().join(".pi/settings.json");
    let ask = |cx: &mut HeadlessAppContext| {
        let asked = cx.update(|cx| {
            view.update(cx, |v, cx| {
                v.look_up_files(cx);
                v.files_gen
            })
        });
        (asked, ProjectFiles::look_up(Some(with.path().into())))
    };
    std::fs::remove_file(&settings).unwrap();
    let (first, stale) = ask(&mut cx);
    std::fs::write(&settings, "{}").unwrap();
    let (second, newer) = ask(&mut cx);
    assert!(stale.there == [false, false] && newer.there == [true, false] && stale.root == newer.root);
    assert_eq!(enabled(&mut cx), [false, false], "neither is there yet");
    for (asked, files) in [(second, newer), (first, stale)] {
        cx.update(|cx| view.update(cx, |v, cx| v.files_found(asked, files, cx)));
        assert_eq!(enabled(&mut cx), [true, false]);
    }
}

#[test]
fn the_finder_shows_the_file_in_front_or_the_projects_folder() {
    let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}]]));
    let shown = |desk: &Desk| {
        desk.cx.read_entity(&desk.view, |v, cx| match v.does("reveal_file", v.now(cx), cx) {
            Some(Does::Reveal(path)) => path,
            _ => "nothing".into(),
        })
    };
    assert_eq!(shown(&desk), FILE);
    desk.tabs(json!([[7, "shell_tab", {}]]));
    assert_eq!(shown(&desk), "nothing", "a session with no project");
    desk.views(json!({ "projects": { "prj_2": project("prj_2", Path::new("/p")) }, "sessions": { "ses_1": session("ses_1", json!({ "project": "prj_2" })) } }));
    assert_eq!(shown(&desk), "/p");
}

/// Ten at once, the first of them in front, and what the disk lacks is only named.
#[test]
fn the_texts_that_were_kept_open_again() {
    let mut desk = Desk::new(json!([]));
    assert_eq!(desk.enabled(&["recovered_files"]), [false]);
    let row = |n: usize| (format!("r{n:02}"), json!({ "path": format!("/p/{n:02}"), "rev": 1, "at": 1, "bytes": 1, "diverged": false, "missing": n == 0, "drawn": false }));
    desk.views(json!({ "recoverable": Value::Object((0..13).map(row).collect()) }));
    assert_eq!(desk.enabled(&["recovered_files"]), [true]);
    let toasts = desk.toasts();
    let opened = desk.run("recovered_files");
    assert_eq!((opened.len(), desk.toasts()), (RECOVERED_MAX, toasts + 1));
    assert_eq!(opened[..2], [json!({ "type": "file.open", "path": "/p/01", "background": false }), json!({ "type": "file.open", "path": "/p/02", "background": true })]);
}

// ---- the command line ----

fn launch_at(dir: &str, claude: bool) -> Launch {
    Launch::from_args(AppArgs { dir: Some(dir.into()), claude, ..Default::default() })
}

// A harness whose program is still looked for counts for none: nothing starts until that is known.
#[test]
fn the_session_dir_starts_is_the_installed_harnesses() {
    let start = |rows: &[(&str, &str)]| -> StartView {
        let row = |(id, state): &(&str, &str)| json!({ "harness": id, "name": id, "state": state, "accounts": [], "skips_permissions": false });
        serde_json::from_value(json!({ "everywhere": rows.iter().map(row).collect::<Vec<_>>(), "projects": [] })).unwrap()
    };
    let project: ProjectId = "prj_3".parse().unwrap();
    let starts = |claude: bool, rows: &[(&str, &str)]| {
        let command = asked::launch_command(project, claude, Some(&start(rows)))?;
        let command = serde_json::to_value(command).unwrap();
        assert_eq!(command["place"], json!({ "kind": "session", "project": "prj_3" }));
        Some(command["harness"].as_str().unwrap().to_owned())
    };
    let ready = |ids: &[&'static str]| starts(false, &["antigravity", "claude", "codex", "copilot", "pi"].map(|id| (id, if ids.contains(&id) { "ready" } else { "missing" }))).unwrap();
    assert_eq!(
        [ready(&["pi", "claude", "codex"]), ready(&["copilot", "codex", "claude"]), ready(&["copilot", "codex"]), ready(&["copilot"]), ready(&["antigravity"])],
        ["pi", "claude", "codex", "copilot", "pi"]
    );
    assert_eq!(starts(false, &[]), None, "not gathered yet");
    assert_eq!(starts(false, &[("claude", "ready"), ("pi", "looking")]), None);
    assert_eq!(starts(true, &[("pi", "looking")]).as_deref(), Some("claude"), "--claude waits for nothing");
    assert!(asked::launch_command(project, false, None).is_none() && asked::launch_command(project, true, None).is_some());
}

#[test]
fn the_dir_argument_adds_its_project_then_starts_a_session() {
    assert_eq!(Launch::from_args(AppArgs::default()), Launch::None);
    assert_eq!(launch_at("sub", false), Launch::Add { dir: std::env::current_dir().unwrap().join("sub").to_string_lossy().into_owned(), claude: false }, "from this terminal's folder, not the core's");
    let mut desk = Desk::new(json!([]));
    let starts = |desk: &mut Desk, claude: bool| {
        desk.cx.update(|cx| {
            desk.view.update(cx, |v, cx| {
                v.launch = launch_at("/p", claude);
                v.launch_goes_on(cx);
            })
        });
        let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
        assert_eq!(asked["command"], json!({ "type": "project.add", "what": { "kind": "folder", "folder": "/p" } }));
        asked
    };
    let session = |harness: &str| json!({ "type": "agent.start", "harness": harness, "place": { "kind": "session", "project": "prj_9" }, "size": "not_laid_out" });
    let added = json!({ "end": "ok", "reply": { "project": "prj_9" } });
    // --claude: at once, and once
    let asked = starts(&mut desk, true);
    desk.core.ends(&asked, added.clone());
    assert_eq!(desk.settle(), [session("claude")]);
    assert!(desk.views(json!({ "docs": {} })).is_empty());

    // without it: once the core said what is installed
    let asked = starts(&mut desk, false);
    desk.core.ends(&asked, added);
    assert!(desk.settle().is_empty(), "which harness: not known yet");
    let start = |pi: &str| {
        let row = |id: &str, state: &str| json!({ "harness": id, "name": id, "state": state, "accounts": [], "skips_permissions": false });
        json!({ "start": { "everywhere": [row("claude", "ready"), row("pi", pi)], "projects": [] } })
    };
    assert!(desk.views(start("looking")).is_empty());
    assert_eq!(desk.views(start("missing")), [session("claude")]);
    assert!(desk.views(start("ready")).is_empty(), "started once");

    // a folder the core refuses starts nothing
    let asked = starts(&mut desk, true);
    desk.core.ends(&asked, json!({ "end": "refused", "refusal": { "code": "not_found", "message": "There is no such folder." } }));
    assert!(desk.settle().is_empty());
    assert_eq!(desk.cx.read_entity(&desk.view, |v, _| v.launch.clone()), Launch::None);
}

// The number of a project is one store's own: another store can have it for something else. So the folder is asked for anew.
#[test]
fn the_dir_arguments_session_starts_in_no_other_stores_project() {
    let session = |project: &str| json!({ "type": "agent.start", "harness": "claude", "place": { "kind": "session", "project": project }, "size": "not_laid_out" });
    let start = json!({ "everywhere": [{ "harness": "claude", "name": "x", "state": "ready", "accounts": [], "skips_permissions": false }], "projects": [] });
    // the link is cut while it isn't known yet what is installed, or before the answer could be told
    for is_told in [true, false] {
        let mut desk = Desk::new(json!([]));
        desk.cx.update(|cx| {
            desk.view.update(cx, |v, cx| {
                v.launch = launch_at("/p", false);
                v.launch_goes_on(cx);
            })
        });
        let adds = |desk: &mut Desk| desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
        let asked = adds(&mut desk);
        let answer = |project: &str| json!({ "state": "final", "answer": { "end": "ok", "reply": { "project": project } } });
        let needs = if is_told { 1 } else { 99 };
        desk.core.says(json!({ "type": "result", "id": asked["id"], "serial": 1, "needs": { "epoch": "1", "rev": needs }, "result": answer("prj_9") }));
        assert!(desk.settle().is_empty());
        desk.core.is_cut(&mut desk.cx);
        desk.shown["start"] = start.clone();
        desk.core.welcomes(2, &desk.shown);
        let again = adds(&mut desk);
        assert_eq!(again["command"], asked["command"], "{is_told}");
        desk.core.answers(&again, answer("prj_4"));
        assert_eq!(desk.settle(), [session("prj_4")], "{is_told}");
    }
}

// ---- what would be lost ----

// Whoever ends the core, by whichever way. (The panel's word is `job_form`.)
#[test]
fn a_job_that_is_written_is_not_lost_to_a_quit() {
    use deckhand_shell::{HostApi as _, Request};
    let mut desk = Desk::new(json!([]));
    let form = |desk: &mut Desk, state: Value| {
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("job_form", state, cx)));
        desk.settle();
    };
    let given_up = |desk: &Desk| desk.cx.read_entity(&desk.view, |v, cx| v.job_form(cx).given_up);
    let quit = json!({ "type": "quit", "stop_sessions": true });
    // nothing to lose: nobody is asked
    for state in [Value::Null, json!("new"), json!("edit")] {
        form(&mut desk, state);
        assert_eq!((desk.run("quit_stop_sessions"), prompt(&desk.cx, &desk.view)), (vec![quit.clone()], None));
    }
    // asked first, one question for all of it, and sent once the draft is given up
    form(&mut desk, json!("edit unsaved"));
    desk.cx.read_entity(&desk.view, |v, _| v.link.set_facts(|f| f.unsaved = vec!["/p/a.rs".into()]));
    assert_eq!((desk.run("quit_stop_sessions"), prompt(&desk.cx, &desk.view)), (vec![], Some(PromptKey::Quit)));
    desk.cx.read_entity(&layer(&desk.cx, &desk.view), |l, _| assert!(matches!(l.current(), Some(Prompt::Quit(q)) if q.job_draft && q.unsaved == ["/p/a.rs"])));
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
    assert!(desk.settle().is_empty() && !given_up(&desk));
    desk.run("quit_stop_sessions");
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert!(asked["command"] == quit && given_up(&desk));
    // it came to nothing: the draft counts again
    desk.core.ends(&asked, json!({ "end": "refused", "refusal": { "code": "not_now", "message": "No." } }));
    desk.settle();
    assert!(!given_up(&desk));

    // a panel's restart to update: its promise ends with the user's answer
    let host = desk.cx.read_entity(&desk.view, |v, _| v.host.clone());
    let update = |desk: &mut Desk| {
        let command = Box::new(commands::command(json!({ "type": "update.install" })));
        desk.cx.update(|cx| host.send(7, Request::Command { origin: Origin::Bundled, command }, cx));
        assert_eq!((desk.settle(), prompt(&desk.cx, &desk.view)), (vec![], Some(PromptKey::Quit)));
    };
    update(&mut desk);
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
    assert!(desk.settle().is_empty() && desk.cx.read_entity(&desk.view, |v, _| v.ending.is_none()));
    update(&mut desk);
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
    assert!(asked["command"]["type"] == "update.install" && given_up(&desk));
    desk.core.ends(&asked, json!({ "end": "refused", "refusal": { "code": "not_now", "message": "No." } }));
    desk.settle();
    assert!(!given_up(&desk), "a panel's came to nothing, too");
    update(&mut desk);
    answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
    assert_eq!(desk.settle(), [json!({ "type": "update.install" })]);
    // the core went meanwhile
    desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
    draw(&mut desk.cx, desk.handle);
    assert!(!given_up(&desk) && desk.cx.read_entity(&desk.view, |v, cx| v.job_form(cx).unsaved));
}

// The window goes with its core, but not with a draft in it: its text can still be copied.
#[test]
fn a_window_whose_core_quits_stays_for_a_draft() {
    for (state, ends, goes) in [("edit unsaved", true, false), ("edit unsaved, given up", false, false), ("edit unsaved, given up", true, true), ("edit", true, true)] {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        live(&mut cx, &view);
        cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", state.into(), cx)));
        cx.update(|cx| view.update(cx, |v, cx| v.core_quits("Deckhand quits.", ends, cx)));
        draw(&mut cx, handle);
        cx.read_entity(&view, |v, _| assert_eq!((v.quit_requested, matches!(v.connection, ConnectionState::Disconnected(_))), (goes, !goes), "{state} {ends}"));
        assert_eq!(prompt(&cx, &view), (!goes).then_some(PromptKey::Quit), "{state} {ends}");
    }
}

// ---- what is on screen ----

// A page of the panels' own is over the tabs: none of them is drawn, or gets the keyboard, till it goes.
#[test]
fn a_page_covers_the_tabs_while_it_is_open() {
    let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
    let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
    let covered = |cx: &mut HeadlessAppContext| {
        cx.run_until_parked();
        cx.read_entity(&surfaces, |s, _| s.is_covered())
    };
    let to = |cx: &mut HeadlessAppContext, left: &str, focus: &str, atlas: bool| {
        let at = if focus.is_empty() { json!({}) } else { json!({ "focus": focus }) };
        shows(cx, &view, json!({ "desk": { "atlas_open": atlas, "left_tab": left, "session": "ses_1" }, "navigation": navigation(at) }));
    };
    to(&mut cx, "sessions", "", false);
    assert!(!covered(&mut cx));
    for page in ["settings_open", "jobs_open", "atlas_open", "plugins_open"] {
        for open in [true, false] {
            cx.update(|cx| view.update(cx, |v, cx| v.set_ui(page, open.into(), cx)));
            assert_eq!(covered(&mut cx), open, "{page}");
        }
    }
    for (left, focus, atlas) in [
        ("jobs", "", false),
        ("all_jobs", "", false),
        ("services", "", false),
        ("plugins", "", false),
        ("sessions", "settings:machines", false),
        ("sessions", "jobs:new", false),
        ("sessions", "atlas:memory", false),
        ("sessions", "fleet", false),
        ("sessions", "usage", false),
        ("sessions", "atlas:inbox", true),
    ] {
        to(&mut cx, left, focus, atlas);
        assert!(covered(&mut cx), "{left} {focus} {atlas}");
        // Atlas's chat is a tab
        to(&mut cx, "sessions", "atlas:chat", atlas);
        assert!(!covered(&mut cx), "{left} {focus} {atlas}: it went");
        to(&mut cx, "sessions", "", true);
        assert!(!covered(&mut cx), "\u{2318}J has the keyboard in Atlas's terminal");
    }
}

// The badges are what is on screen now, though only the panel that changed is drawn again, and nothing is after it.
#[test]
fn a_badge_goes_with_its_panel() {
    let user = tempfile::tempdir().unwrap();
    fixture_panel(user.path(), "side", "sidebar", "div()");
    fixture_view(
        user.path(),
        "work",
        "work",
        "this.pane = deckhand.watch((s) => s.ui.pane ?? false);",
        "div().size_full().when(this.pane.value, (el) => el.child(deckhand.ModSlot.new('s', { mod: 'tidy', pane: 'main' })))",
    );
    let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
    // one draw, and nothing more happens
    let badges = |cx: &mut HeadlessAppContext| {
        draw(cx, handle);
        let labels = cx.read_entity(&layer(cx, &view), |l, _| l.origin_labels().to_vec());
        labels.into_iter().map(|l| (l.origin, f32::from(l.panel.left()))).collect::<Vec<_>>()
    };
    let mine = |left: f32| (crate::protected::Origin::UserOverride, left);
    let side = |cx: &mut HeadlessAppContext, open: bool| shows(cx, &view, json!({ "navigation": navigation(json!({ "left_open": open, "left_width": 200 })) }));
    // (a closed sidebar is 48 wide, and a line is between the two)
    assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)]);
    side(&mut cx, true);
    assert_eq!(badges(&mut cx), [mine(0.0), mine(201.0)]);
    side(&mut cx, false);
    assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)]);

    let pane = |cx: &mut HeadlessAppContext, on: bool| cx.update(|cx| view.update(cx, |v, cx| v.set_ui("pane", on.into(), cx)));
    pane(&mut cx, true);
    assert_eq!(badges(&mut cx), [(crate::protected::Origin::Mod("tidy".into()), 49.0), mine(0.0), mine(49.0)]);
    pane(&mut cx, false);
    assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)], "the hidden pane's went");

    // the same panel in another place: its new mark outlives the old one, and the sidebar's goes
    std::fs::create_dir(user.path().join("layouts")).unwrap();
    std::fs::write(user.path().join("layouts/main.json"), r#"{"name":"main","root":{"row":[{"slot":"work","grow":true}]}}"#).unwrap();
    // With no watcher, Help must still pick up the new layout without a reset.
    cx.update(|cx| {
        view.update(cx, |v, cx| v.start_menus(cx));
        let (action, enabled, _) = menubar::item(cx, "reload_ui_files").expect("Reload UI Files in Help");
        assert!(enabled);
        cx.dispatch_action(action.as_ref());
    });
    cx.run_until_parked();
    assert_eq!(badges(&mut cx), [mine(0.0)]);
}

#[test]
fn files_that_moved_are_read_again_once_for_many_and_at_once_for_deckhands_own() {
    let (mut cx, _, view) = open_app(Launch::None);
    let touched = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| ["files_touched", "git_touched"].map(|name| v.shell.read(cx).state()["ui"][name].as_u64().unwrap_or_default()));
    let pass = |cx: &mut HeadlessAppContext, time: Duration| {
        cx.advance_clock(time);
        cx.run_until_parked();
    };
    let moves = |cx: &mut HeadlessAppContext, files, git, ours| cx.update(|cx| view.update(cx, |v, cx| v.files_moved(Moved { files, git }, ours, cx)));
    (0..3).for_each(|_| moves(&mut cx, true, false, true));
    assert_eq!(touched(&cx), [0, 0]);
    pass(&mut cx, OURS_FOR);
    assert_eq!(touched(&cx), [1, 0]);

    // a build: it is said when it is done
    for _ in 0..60 {
        moves(&mut cx, true, false, false);
        pass(&mut cx, Duration::from_millis(50));
    }
    assert_eq!(touched(&cx), [1, 0]);
    pass(&mut cx, OTHERS_FOR);
    assert_eq!(touched(&cx), [2, 0]);

    // the user's own does not wait for the others
    moves(&mut cx, true, false, false);
    moves(&mut cx, true, false, true);
    moves(&mut cx, false, true, false);
    pass(&mut cx, OURS_FOR);
    assert_eq!(touched(&cx), [3, 1]);
    pass(&mut cx, OTHERS_FOR);
    assert_eq!(touched(&cx), [3, 1], "and nothing is said twice");
}

// Where the user's accounts are is in the core's views alone.
#[test]
fn an_accounts_folder_is_guarded_once_the_core_names_it() {
    let folder = tempfile::tempdir().unwrap();
    let dir = folder.path().canonicalize().unwrap();
    let sessions = dir.join("a.md");
    std::fs::write(&sessions, "made up").unwrap();
    assert!(!crate::look::guard().withholds(&sessions));
    let (mut cx, _, view) = open_app(Launch::None);
    let mut its = settings(json!([]));
    its["accounts"] = json!([{ "harness": "codex", "account": "work", "is_default": false, "can_remove": true, "folder": dir }]);
    shows(&mut cx, &view, json!({ "settings": its }));
    assert!(crate::look::guard().withholds(&sessions));
}

// The look a shot is asked for goes over the core's, and every panel is told.
#[test]
fn a_shots_look_is_what_its_panels_are_told() {
    let (mut cx, _, view) = open_app(Launch::None);
    for own in [json!([]), json!([{ "name": "theme", "value": "standard" }, { "name": "appearance", "value": "dark" }])] {
        shows(&mut cx, &view, json!({ "settings": settings(own) }));
        cx.update(|cx| view.update(cx, |v, cx| v.looks_like("warm", false, cx)));
        cx.run_until_parked();
        let told = cx.read_entity(&view, |v, cx| serde_json::to_value(&v.shell.read(cx).views().settings).unwrap()["settings"].clone());
        assert_eq!(told, json!([{ "name": "theme", "value": "warm" }, { "name": "appearance", "value": "light" }]));
        assert_eq!(cx.update(|cx| (cx.global::<ActiveTheme>().theme.name.clone(), cx.global::<ActiveTheme>().appearance)), ("warm".into(), ThemeAppearance::Light));
    }
}

pub(super) fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    cx.run_until_parked();
}

pub(super) fn with_surfaces(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>) -> (Entity<Surfaces>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let options = crate::surfaces::tests::options(dir.path());
    let surfaces = cx.update_window(handle, |_, window, cx| {
        view.update(cx, |v, cx| {
            v.start_surfaces(options, window, cx);
            v.surfaces.clone().unwrap()
        })
    });
    (surfaces.unwrap(), dir)
}

fn layer(cx: &HeadlessAppContext, view: &Entity<DeckhandApp>) -> Entity<ProtectedHostLayer> {
    cx.read_entity(view, |v, _| v.layer.upgrade().unwrap())
}

/// The user reads the prompt on screen, then clicks one of its buttons.
pub(super) fn answer(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>, choice: Choice) {
    draw(cx, handle);
    cx.advance_clock(crate::protected::ARM_DELAY);
    draw(cx, handle);
    let layer = layer(cx, view);
    let position = cx.read_entity(&layer, |l, _| l.button_center(choice)).expect("a prompt with this button is on screen");
    click(cx, handle, position);
}

pub(super) fn prompt(cx: &HeadlessAppContext, view: &Entity<DeckhandApp>) -> Option<PromptKey> {
    cx.read_entity(&layer(cx, view), |l, _| l.current().map(Prompt::key))
}

fn reload(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>) {
    let shell = cx.read_entity(view, |v, _| v.shell.clone());
    cx.update_window(handle, |_, window, cx| shell.update(cx, |shell, cx| shell.reload(window, cx))).unwrap();
}

fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, position: Point<Pixels>) {
    for event in [
        MouseMoveEvent { position, ..Default::default() }.to_platform_input(),
        MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }.to_platform_input(),
        MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }.to_platform_input(),
    ] {
        let _ = cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx));
        let _ = cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx));
    }
    cx.run_until_parked();
}

/// The window's own UI files, with those of its panels only that `has` names.
pub(super) fn defaults_with(has: impl Fn(&str) -> bool) -> tempfile::TempDir {
    let (shipped, dir) = (host::defaults_dir().0, tempfile::tempdir().unwrap());
    let link = |from: PathBuf, to: PathBuf, has: &dyn Fn(&str) -> bool| {
        for entry in std::fs::read_dir(from).unwrap().map(|entry| entry.unwrap()).filter(|entry| entry.file_name().to_str().is_some_and(has)) {
            std::os::unix::fs::symlink(entry.path(), to.join(entry.file_name())).unwrap();
        }
    };
    link(shipped.clone(), dir.path().into(), &|name| name != "panels");
    std::fs::create_dir(dir.path().join("panels")).unwrap();
    link(shipped.join("panels"), dir.path().join("panels"), &has);
    dir
}

// ---- shot ----

fn shot(args: ShotArgs, user: Option<&Path>) -> anyhow::Result<image::RgbaImage> {
    let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: user.map(Path::to_owned), watch: Watch::Nothing };
    draw_shot(&args, shell, None, |_, _| {}).map(|(image, _)| image)
}

/// The Finder's files over a terminal are the pane's round it (`takesFiles`, panels/work/main.js): the
/// terminal, which is drawn over that, does not swallow them.
#[test]
fn files_from_the_finder_reach_the_pane_through_its_terminal() {
    use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput};
    let surface = "div().size_full().child(deckhand.Surface.new('active', { kind: 'terminal' }))";
    let typed = "void deckhand.command({ type: 'file.open', path: paths.join(' ') })";
    let mut desk = Desk::drawn(json!([[7, "shell_tab", {}]]), &format!("ui.DropArea.new('pane').on_drop((paths) => {{ {typed}; }}).child({surface})"));
    assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.terminal(TabId::here(7u64)).is_some()), "it is on screen");
    let position = gpui_kit::point(px(320.), px(240.));
    let paths = ExternalPaths(["/d/a b.png".into(), "/d/c".into()].into_iter().collect());
    for event in [FileDropEvent::Entered { position, paths }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }] {
        desk.cx.update_window(desk.handle, |_, window, cx| window.dispatch_event(PlatformInput::FileDrop(event), cx)).unwrap();
        draw(&mut desk.cx, desk.handle);
    }
    assert_eq!(desk.settle(), [json!({ "type": "file.open", "path": "/d/a b.png /d/c" })]);
}

// ⌘L, ⌘F and ⌘G are the page's, or its bars', while a browser tab is on screen.
#[test]
fn a_browser_tab_keeps_its_keys() {
    let mut desk = Desk::new(json!([[7, "browser_tab", {"url": "https://a.test"}]]));
    assert_eq!(desk.enabled(&["goto_line", "find_in_file", "browser_find", "find_next", "find_prev", "find_replace", "term_find"]), [false, true, true, true, true, false, false]);
    assert!(desk.focused(7));
    desk.press("cmd-l");
    assert!(!desk.focused(7), "the address has the keyboard");
    for id in ["find_in_file", "browser_find"] {
        assert!(!desk.run(id).iter().any(|c| c["type"] == "view.focus"), "{id}: the core has no such field");
    }
    let does = desk.cx.read_entity(&desk.view, |v, cx| ["find_in_file", "browser_find", "find_next"].map(|id| matches!(v.does(id, v.now(cx), cx), Some(Does::Browser(_)))));
    assert_eq!(does, [true; 3]);
}

#[test]
fn the_editors_menu_items_work_wherever_the_keyboard_is() {
    for kind in ["editor_tab", "markdown_tab"] {
        let mut desk = Desk::with_panels(json!([[7, kind, {"path": if kind == "editor_tab" { FILE } else { "/p/a.md" }}]]), "{}");
        let all: Vec<&str> = deckhand_kit::code::COMMANDS.iter().map(|row| row.id).filter(|id| deckhand_kit::action(id).is_some()).collect();
        assert_eq!(desk.enabled(&all), vec![true; all.len()], "{kind}");
        // find looks in what is on screen: a preview stays one
        assert!(!desk.run("find_in_file").iter().any(|c| c["type"] == "markdown_view"), "{kind}");
        desk.press("shift-cmd-o");
        assert_eq!(desk.ui("quick_open"), true, "{kind}"); // (the panel has taken the `@` that is typed in it)
        // an edit in the source, wherever the user looks at the file
        desk.blur();
        desk.run("select_all_occurrences");
        assert!(desk.focused(7), "{kind}: the editor comes up");
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "2", cx)).unwrap();
        let edit = desk.settle().into_iter().find(|c| c["type"] == "doc_edit").expect("it was typed");
        assert_eq!(edit["ops"].as_array().unwrap().len(), 2, "{kind}: at both places: {edit}");
        desk.blur();
        let saved = desk.run("save_file");
        assert!(saved.iter().any(|c| c["type"] == "doc_save"), "{kind}: {saved:?}");
        assert!(!desk.focused(7), "{kind}: a save leaves the keyboard where it is");
        for id in ["goto_line", "find_in_file", "alt-cmd-f"] {
            desk.blur();
            if id == "alt-cmd-f" {
                desk.press(id)
            } else {
                desk.run(id)
            };
            let window = desk.handle;
            assert!(desk.cx.update_window(window, |_, window, cx| window.focused(cx).is_some()).unwrap(), "{kind}: {id} has the keyboard");
        }
    }
}

#[test]
fn the_changes_of_a_file_are_gone_to_from_the_menus() {
    let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]));
    assert_eq!(desk.enabled(&["next_change", "prev_change", "revert_change", "stage_change", "diff_head"]), [true; 5]);
    let view = desk.cx.update_window(desk.handle, |_, window, cx| desk.surfaces.update(cx, |s, cx| s.mount_editor(FILE, 7, window, cx))).unwrap();
    let text = desk.cx.read_entity(&view, |v, cx| v.editor().read(cx).text().to_string());
    let (first, rest) = text.split_once('\n').expect("two lines");
    let head = format!("{first} was\n{rest}");
    desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(deckhand_editor::git_marks::GitBase { head: head.clone(), index: Some(head.clone()) }), cx)));
    desk.settle();
    desk.blur();
    desk.run("next_change");
    assert!(desk.focused(7) && desk.cx.read_entity(&view, |v, _| v.peeked().is_some()));
    desk.run("revert_change");
    assert_eq!(desk.cx.read_entity(&view, |v, cx| v.editor().read(cx).text().to_string()), head);
    desk.tabs(json!([[8, "shell_tab", {}]]));
    assert_eq!(desk.enabled(&["next_change", "revert_change"]), [false; 2]);
}

// It is over the work area, whether a tab is there or not.
#[test]
fn a_commits_diff_has_its_keys_without_a_tab() {
    let mut desk = Desk::new(json!([]));
    let keys = ["find_in_file", "find_next", "next_change", "prev_change"];
    let can = |desk: &mut Desk| desk.cx.read_entity(&desk.view, |v, cx| keys.map(|id| v.does(id, v.now(cx), cx).is_some()));
    assert_eq!(can(&mut desk), [false; 4]);
    let of: crate::surfaces::CommitFile = serde_json::from_value(json!({"root": "/nowhere", "commit": "0123456", "path": "a.rs"})).unwrap();
    desk.cx.update(|cx| desk.surfaces.update(cx, |s, cx| drop(s.mount_commit(of, cx))));
    assert_eq!(can(&mut desk), [true; 4]);
}

// The editor's question about one file is over once there is another.
#[test]
fn of_two_files_whose_history_is_asked_for_the_last_is_shown() {
    let repo = crate::git::tests::Repo::new();
    let [a, b] = ["a.rs", "b.rs"].map(|name| repo.write(name, "one\n"));
    let mut desk = Desk::new(json!([]));
    desk.cx.update(|cx| {
        desk.view.update(cx, |v, cx| {
            v.show_history(a, None, cx);
            v.show_history(b, Some(BlameCommit { hash: "abc".into(), path: Some("old.rs".into()), ..BlameCommit::default() }), cx);
        })
    });
    desk.settle();
    let ask = desk.ui("ide_git_ask");
    assert_eq!((&ask["path"], &ask["hash"], &ask["was"], &ask["n"]), (&json!("b.rs"), &json!("abc"), &json!("old.rs"), &json!(1)));
    // nor is it waited for when the user asks for the branch's, or goes to another tab
    let ask_then = |desk: &mut Desk, then: &dyn Fn(&mut DeckhandApp, &mut Context<DeckhandApp>)| {
        desk.cx.update(|cx| {
            desk.view.update(cx, |v, cx| {
                v.show_history(repo.path("a.rs"), None, cx);
                then(v, cx);
            })
        });
        desk.settle();
        desk.ui("ide_git_ask")
    };
    assert_eq!(ask_then(&mut desk, &|v, cx| v.act(Does::Git("history"), None, cx)), json!({"what": "history", "n": 2}));
    let goes_on = |v: &mut DeckhandApp, cx: &mut Context<DeckhandApp>| {
        takes(v, json!({ "desk": { "atlas_open": false, "left_tab": "sessions", "session": "ses_1", "tab": "tab_7" } }), cx);
    };
    assert_eq!(ask_then(&mut desk, &goes_on), json!({"what": "history", "n": 2}));
}

#[test]
fn the_projects_search_looks_for_what_is_selected() {
    let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}]]));
    let search = focus("project_search");
    assert_eq!((desk.press("shift-cmd-f"), desk.ui("ide_search_text")), (vec![search.clone()], Value::Null));
    // (a match of its find is selected)
    desk.run("select_all_occurrences");
    let selected = desk.cx.read_entity(&desk.surfaces, |s, cx| s.selected_text(TabId::here(7u64), cx));
    assert!(!selected.is_empty());
    assert_eq!((desk.run("search_project"), desk.ui("ide_search_text")), (vec![search], json!(selected)));
    // its results, from wherever the keyboard is
    for (keys, step) in [("f4", "1 1"), ("f4", "2 1"), ("shift-f4", "3 -1")] {
        desk.press(keys);
        assert_eq!(desk.ui("ide_search_step"), step);
    }
}

#[test]
fn a_replace_in_the_project_is_the_users_and_is_undone_from_anywhere_once() {
    use deckhand_shell::{HostApi as _, Origin};
    let project = tempfile::tempdir().unwrap();
    let file = project.path().join("a.txt");
    std::fs::write(&file, "one one\n").unwrap();
    let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
    desk.blur();
    desk.press("shift-cmd-h");
    assert_eq!([desk.ui("ide_open"), desk.ui("ide_tab"), desk.ui("ide_replace_focus")], [json!(true), json!("search"), json!(1)]);
    assert_eq!(desk.enabled(&["undo_replace"]), [false]);

    let host = desk.cx.read_entity(&desk.view, |v, _| v.host.clone());
    let ask = |desk: &mut Desk, request: Value, look: bool| {
        let (tell, told) = async_channel::unbounded();
        desk.cx.update(|cx| if look { host.look(request, tell, cx) } else { host.replace(request, tell, cx) });
        desk.settle();
        std::iter::from_fn(|| told.try_recv().ok()).last().map(|said| serde_json::from_str::<Value>(&said).unwrap()).unwrap()
    };
    let plan = ask(&mut desk, json!({"type": "search", "root": project.path(), "text": "one", "replace": "two"}), true)["plan"].clone();
    assert_eq!(ask(&mut desk, json!({"plan": plan, "out": []}), false)["places"], 2);
    let text = || std::fs::read_to_string(&file).unwrap();
    assert_eq!((text(), desk.enabled(&["undo_replace"])), ("two two\n".into(), vec![true]));
    assert_eq!((&desk.ui("ide_replaced")["can_undo"], &desk.ui("ide_replaced")["undone"]), (&json!(true), &json!(false)));
    let undo = deckhand_kit::action("undo_replace").unwrap();
    desk.cx.update(|cx| host.run_action(undo, Origin::Mod("tidy".into()), cx));
    desk.settle();
    assert_eq!(text(), "two two\n", "a mod undoes nothing");
    desk.run("undo_replace");
    assert_eq!((text(), desk.enabled(&["undo_replace"])), ("one one\n".into(), vec![false]));
    assert_eq!((&desk.ui("ide_replaced")["can_undo"], &desk.ui("ide_replaced")["undone"]), (&json!(false), &json!(true)));
}

#[test]
fn a_function_key_is_the_terminals_own() {
    let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
    assert!(desk.focused(7));
    desk.press("f4");
    assert_eq!(desk.ui("ide_search_step"), Value::Null);
    desk.blur();
    desk.press("f4");
    assert_eq!(desk.ui("ide_search_step"), "1 1");
    // ⌃- too: a program undoes with it
    let bound = |desk: &mut Desk, keys: &'static str| {
        let keys = gpui_kit::Keystroke::parse(keys).unwrap();
        desk.cx
            .update_window(desk.handle, |_, window, _| window.bindings_for_action(&menubar::RunAction::new("go_back").unwrap()).iter().any(|b| b.keystrokes().iter().any(|k| k.inner() == &keys)))
            .unwrap()
    };
    assert!(bound(&mut desk, "ctrl--"));
    assert_eq!(desk.enabled(&["go_back", "go_forward", "goto_symbol"]), [false; 3]);
}

#[test]
fn the_terminals_find_bar_opens_and_closes() {
    let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
    let search = |desk: &mut Desk| desk.cx.read_entity(&desk.surfaces, |s, cx| (s.term_find(TabId::here(7u64)).is_some(), s.terminal(TabId::here(7u64)).unwrap().read(cx).search().is_some()));
    assert_eq!(desk.enabled(&["term_find", "find_in_file", "find_next", "find_replace", "browser_find"]), [true, true, false, false, false]);
    assert!(desk.focused(7));
    for open in ["cmd-f", "term_find"] {
        if open == "cmd-f" {
            desk.press(open)
        } else {
            desk.run(open)
        };
        assert_eq!((search(&mut desk), desk.focused(7)), ((true, true), false), "{open}");
        assert_eq!(desk.enabled(&["find_next", "find_prev"]), [true, true]);
        desk.press("escape");
        assert_eq!((search(&mut desk), desk.focused(7)), ((false, false), true), "{open}: closed, and the terminal has the keyboard");
        assert_eq!(desk.enabled(&["find_next"]), [false]);
    }
    desk.run("term_find");
    desk.tabs(json!([]));
    assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.term_find(TabId::here(7u64)).is_none()), "it goes with its tab");
}

/// The panel's change is not written under the text of an editor that has the same file with changes.
#[test]
fn a_setting_is_not_written_under_unsaved_text_of_its_file() {
    let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
    let (dir, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let (file, theirs) = (dir.path().join(editor_file::NAME), own.path().join("mine.json"));
    std::fs::write(&theirs, "{}").unwrap();
    std::os::unix::fs::symlink(&theirs, &file).unwrap();
    desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
    let change = |desk: &mut Desk| desk.set_editor(json!({"tab_size": 2}));
    // (by the name it has where the link leads)
    desk.tabs(json!([[7, "editor_tab", {"path": theirs.canonicalize().unwrap()}]]));
    desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
    desk.settle();
    assert!(change(&mut desk).unwrap_err().contains("not saved"));
    assert_eq!(desk.ui("editor")["tab_size"], 4, "the panels show what is so");
    assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "{}");
    desk.press("cmd-s");
    // (typed after the press, and before the window gets to write)
    let answer = desk.ask_editor(json!({"tab_size": 2}));
    desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
    desk.cx.run_until_parked();
    assert!(answer.take().unwrap().unwrap_err().contains("not saved"));
    desk.press("cmd-s");
    change(&mut desk).unwrap();
    assert!(std::fs::read_to_string(&theirs).unwrap().contains("tab_size"));
}

/// Another program has the lock, and is not waited for long: nothing is written, the user hears why, and the
/// panels show what is so all the while. The window goes on meanwhile.
#[test]
fn a_lock_on_the_editors_settings_does_not_hold_up_the_window() {
    let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(editor_file::NAME);
    desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
    // (the lock is of the opened folder, not of the process: this is another program's to the window)
    let theirs = std::fs::File::open(dir.path()).unwrap();
    theirs.lock().unwrap();
    let free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (enough, waits) = std::sync::mpsc::channel::<()>();
    let let_go = std::thread::spawn({
        let free = free.clone();
        move || {
            if waits.recv_timeout(Duration::from_secs(3)).is_err() {
                free.store(true, std::sync::atomic::Ordering::SeqCst);
            }
            drop(theirs);
        }
    });
    let answer = desk.ask_editor(json!({"autosave": "leave"}));
    assert_eq!((desk.ui("editor")["autosave"].clone(), answer.take()), (json!("off"), None), "it is not in force yet");
    desk.cx.run_until_parked();
    assert!(!free.load(std::sync::atomic::Ordering::SeqCst), "it waited for the lock");
    assert!(answer.take().unwrap().unwrap_err().contains("Try again"));
    assert_eq!((desk.ui("editor")["autosave"].clone(), file.exists()), (json!("off"), false));
    enough.send(()).unwrap();
    let_go.join().unwrap();
    // two presses at once are both written
    let asked = [json!({"tab_size": 2}), json!({"wrap_code": true})].map(|settings| desk.ask_editor(settings));
    desk.cx.run_until_parked();
    assert!(asked.iter().all(|answer| answer.take() == Some(Ok(()))));
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), json!({"tab_size": 2, "wrap_code": true}));
}

/// The window goes once what was chosen is in the file.
#[test]
fn closing_waits_for_a_setting_that_is_being_written() {
    let desk = &mut Desk::new(json!([[8, "shell_tab", {}]]));
    let dir = tempfile::tempdir().unwrap();
    desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
    let _asked = desk.ask_editor(json!({"autosave": "leave"}));
    let view = desk.view.clone();
    let closes = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, cx| view.update(cx, |v, cx| v.close(window, cx))).unwrap();
    for _again in 0..2 {
        assert!(closes(desk));
        assert!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_ok(), "the program would end, and the choice with it");
    }
    // what is written while it waits is asked about, as at any other time
    let form = |desk: &mut Desk, state: &str| desk.cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", state.into(), cx)));
    form(desk, "edit unsaved");
    desk.cx.run_until_parked();
    assert!(std::fs::read_to_string(dir.path().join(editor_file::NAME)).is_ok_and(|text| text.contains("leave")));
    assert_eq!(prompt(&desk.cx, &view), Some(PromptKey::Quit));
    answer(&mut desk.cx, desk.handle, &view, Choice::Cancel);
    // … also when the user agreed to lose something: a draft that was unsaved then may have more in it since
    for (agreed, then, asks) in [("edit", "edit unsaved", true), ("edit unsaved", "edit unsaved", true), ("edit unsaved", "edit", false)] {
        form(desk, agreed);
        let _asked = desk.ask_editor(json!({"autosave": "pause"}));
        let notice = QuitNotice { unsaved: vec![], job_draft: agreed != "edit", sessions_run_on: false, then: None };
        desk.cx.update_window(desk.handle, |_, window, cx| view.update(cx, |v, cx| v.leave(&notice, window, cx))).unwrap();
        form(desk, then);
        desk.cx.run_until_parked();
        assert_eq!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_ok(), asks);
        if asks {
            assert_eq!(prompt(&desk.cx, &view), Some(PromptKey::Quit));
            answer(&mut desk.cx, desk.handle, &view, Choice::Cancel);
        }
    }
    assert!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_err(), "the window closed");
}

/// A press in Settings, the file, the panels, and an editor that is open: one is the others'.
#[test]
fn the_editors_settings_are_the_files_the_panels_and_the_open_editors() {
    let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]));
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(editor_file::NAME);
    desk.cx.update(|cx| {
        desk.view.update(cx, |v, cx| {
            (v.data_dir, v.editor_file) = (Some(dir.path().into()), EditorFile::open(Some(dir.path())));
            v.watch_editor_file(cx);
        });
    });
    desk.set_editor(json!({"autosave": "leave", "final_newline": true})).unwrap();
    assert_eq!(desk.ui("editor")["autosave"], "leave");
    assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), json!({"autosave": "leave", "final_newline": true}));
    assert!(desk.set_editor(json!({"autosave": "always"})).is_err());

    // the keyboard goes to the other tab: the file is saved, and nobody is told so
    assert!(desk.focused(7));
    desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
    assert!(!desk.settle().iter().any(|asked| asked["type"] == "doc_save"));
    let toasts = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap();
    let before = toasts(&mut desk);
    let mut asked = desk.tabs(json!([[8, "shell_tab", {}], [7, "editor_tab", {"path": FILE}]]));
    asked.retain(|asked| asked["type"] == "doc_save");
    assert_eq!((asked.len(), toasts(&mut desk)), (1, before), "{asked:?}");

    // another program writes the file, and then breaks it: that is said once, and changes nothing
    std::fs::write(&file, r#"{"tab_size": 8}"#).unwrap();
    let mut until = |ready: &dyn Fn(&Value) -> bool| {
        let late = Instant::now() + Duration::from_secs(20);
        desk.cx.run_until_parked();
        while !ready(&desk.ui("editor")) {
            assert!(Instant::now() < late, "{}", desk.ui("editor"));
            std::thread::sleep(Duration::from_millis(20));
            desk.cx.run_until_parked();
        }
    };
    until(&|editor| editor["tab_size"] == 8 && editor["autosave"] == "off");
    std::fs::write(&file, "{").unwrap();
    until(&|editor| editor["problem"].as_str().unwrap().contains("cannot be read") && editor["tab_size"] == 8);
    // it is a link from now on: what is written where that leads counts too
    let own = tempfile::tempdir().unwrap();
    let theirs = own.path().join("mine.json");
    std::fs::write(&theirs, r#"{"tab_size": 3}"#).unwrap();
    std::fs::remove_file(&file).unwrap();
    std::os::unix::fs::symlink(&theirs, &file).unwrap();
    until(&|editor| editor["tab_size"] == 3);
    // (it is read once more when its folder begins to be watched: that is not what is meant)
    std::thread::sleep(Duration::from_millis(1500));
    until(&|editor| editor["tab_size"] == 3);
    std::fs::write(&theirs, r#"{"tab_size": 5}"#).unwrap();
    until(&|editor| editor["tab_size"] == 5);
    assert_eq!(toasts(&mut desk), before + 1);
}

#[test]
fn a_pages_field_has_the_keyboard_again_when_the_window_is_back() {
    let mut desk = Desk::new(json!([[9, "browser_tab", {"url": "https://a.test"}]]));
    let page = desk.cx.update(|cx| desk.surfaces.read(cx).browser(TabId::here(9u64), cx)).unwrap();
    desk.cx.update_window(desk.handle, |_, window, cx| page.update(cx, |page, cx| page.focus_address(window, cx))).unwrap();
    assert_eq!(desk.settle(), [focus("browser_url")]);
    for (visibility, widget) in [(WindowVisibility::Hidden, ""), (WindowVisibility::Visible, "browser_url")] {
        desk.cx.simulate_window_visibility_change(desk.handle, visibility);
        assert_eq!(desk.settle(), [focus(widget)]);
    }
    // it is where the keys go
    desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "ex.org", cx)).unwrap();
    assert_eq!(desk.press("enter"), [json!({ "type": "browser.navigate", "tab": "tab_9", "url": "ex.org" }), focus("")]);
}

#[test]
fn an_open_dropdown_covers_the_pages() {
    let user = tempfile::tempdir().unwrap();
    let init = "this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');";
    fixture_view(user.path(), "work", "work", init, "div().size_full().child(ui.Select.new(this.pick).w_full())");
    let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
    let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
    cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
    draw(&mut cx, handle);
    let covered = |cx: &HeadlessAppContext| cx.read_entity(&surfaces, |s, _| s.is_covered());
    let at = gpui_kit::point(px(100.0), px(10.0)); // right of the closed sidebar
    assert!(!covered(&cx));
    click(&mut cx, handle, at);
    assert!(covered(&cx), "its list is over the page");
    let escape = gpui_kit::Keystroke::parse("escape").unwrap();
    cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(escape, cx)).unwrap();
    draw(&mut cx, handle);
    assert!(!covered(&cx));

    // one that goes while it is open
    click(&mut cx, handle, at);
    assert!(covered(&cx));
    fixture_panel(user.path(), "work", "work", "div()");
    reload(&mut cx, handle, &view);
    draw(&mut cx, handle);
    assert!(!covered(&cx), "its panel was replaced");
}

// The inspector's panel is kept while it is hidden, and its dropdown is as open as it was.
#[test]
fn a_dropdown_in_a_hidden_inspector_covers_nothing() {
    let user = tempfile::tempdir().unwrap();
    let init = "this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');";
    fixture_view(user.path(), "aside", "inspector", init, "div().size_full().child(ui.Select.new(this.pick).w_full())");
    let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, Some(user.path()), WINDOW_MIN);
    let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
    cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
    // one draw, and nothing more happens
    let inspector = |cx: &mut HeadlessAppContext, open: bool| {
        shows(cx, &view, json!({ "desk": { "atlas_open": false, "left_tab": "sessions", "session": "ses_1" }, "navigation": navigation(json!({ "right_open": open, "right_width": 240 })) }));
        draw(cx, handle);
        cx.read_entity(&surfaces, |s, _| s.is_covered())
    };
    assert!(!inspector(&mut cx, true));
    click(&mut cx, handle, gpui_kit::point(px(WINDOW_MIN.0 - 100.0), px(10.0)));
    assert!(cx.read_entity(&surfaces, |s, _| s.is_covered()), "its list is over the page");
    assert!(inspector(&mut cx, true), "drawn again around it");
    assert!(!inspector(&mut cx, false), "it went with the inspector");
    assert!(inspector(&mut cx, true), "it came back open");
    assert!(!inspector(&mut cx, false));
}

#[test]
fn the_gallery_covers_the_pages_only_where_the_layout_has_it() {
    let (user, defaults) = (tempfile::tempdir().unwrap(), defaults_with(|name| name != "kit_gallery"));
    let (mut cx, handle, view) = open_app_from(defaults.path(), Launch::None, Some(user.path()), WINDOW_MIN);
    let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
    let covered = |cx: &HeadlessAppContext| cx.read_entity(&surfaces, |s, _| s.is_covered());
    let gallery = |cx: &mut HeadlessAppContext| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));
    gallery(&mut cx);
    assert!(!covered(&cx), "nothing is in it");
    fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
    reload(&mut cx, handle, &view);
    cx.run_until_parked();
    assert!(covered(&cx));
    std::fs::create_dir(user.path().join("layouts")).unwrap();
    let layout = |cx: &mut HeadlessAppContext, text: &str| {
        std::fs::write(user.path().join("layouts/main.json"), text).unwrap();
        reload(cx, handle, &view);
        draw(cx, handle);
        assert!(cx.read_entity(&view, |v, cx| v.gallery_open(cx)), "the switch is still on");
        covered(cx)
    };
    assert!(!layout(&mut cx, r#"{"name":"main","root":{"slot":"work"}}"#), "it has no place");
    assert!(!layout(&mut cx, r#"{"name":"main","root":{"row":[{"slot":"work"},{"slot":"kit_gallery"}]}}"#), "it is beside the page");
    assert!(layout(&mut cx, r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery","when":"ui.kit_gallery"}]}"#));
    let always = r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery"}]}"#;
    assert!(layout(&mut cx, always));
    std::fs::remove_dir_all(user.path().join("panels/gallery")).unwrap();
    assert!(!layout(&mut cx, always), "its panel went, and the layer is empty");
    fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
    assert!(layout(&mut cx, r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery","when":"ui.kit_gallery"}]}"#));
    gallery(&mut cx);
    assert!(!covered(&cx));

    // on, and off again before anything was drawn
    let shell = cx.read_entity(&view, |v, _| v.shell.clone());
    let set = move |cx: &mut App, open: bool| shell.update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter([("kit_gallery".into(), open.into())]), cx));
    cx.update(|cx| {
        view.update(cx, |_, cx| {
            set(cx, true);
            cx.defer(move |cx| set(cx, false));
        })
    });
    assert!(!covered(&cx));
}

#[test]
fn dialogs_and_the_gallery_cover_the_pages() {
    let user = tempfile::tempdir().unwrap();
    fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
    let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
    let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
    let covered = |cx: &mut HeadlessAppContext| {
        draw(cx, handle);
        cx.read_entity(&surfaces, |s, _| s.is_covered())
    };
    assert!(!covered(&mut cx));
    let overlays = cx.read_entity(&view, |v, cx| v.shell.read(cx).overlays().clone());
    let id = cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.open(deckhand_kit::OverlayKind::Palette, window, cx))).unwrap();
    assert!(covered(&mut cx));
    cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.request_close(id, window, cx))).unwrap();
    assert!(!covered(&mut cx));

    let gallery = |cx: &mut HeadlessAppContext| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));
    gallery(&mut cx);
    assert!(covered(&mut cx));
    gallery(&mut cx);
    assert!(!covered(&mut cx));
}

// Over whatever the user's files did, the chord brings the app's own UI back.
#[test]
fn the_chord_resets_to_the_shipped_ui() {
    let user = tempfile::tempdir().unwrap();
    std::fs::write(user.path().join("keys.json"), r#"{"palette":"cmd-y"}"#).unwrap();
    fixture_panel(user.path(), "mine", "sidebar", "div().child('mine')");
    let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
    cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
    shows(&mut cx, &view, json!({ "navigation": navigation(json!({ "left_width": 200 })) }));
    draw(&mut cx, handle);
    draw(&mut cx, handle);

    // the panel's place, badged as the user's own
    let labels = cx.read_entity(&layer(&cx, &view), |l, _| l.origin_labels().to_vec());
    assert!(matches!(&labels[..], [OriginLabel { origin: crate::protected::Origin::UserOverride, panel }] if panel.size.width > px(0.0)), "{labels:?}");

    let palette = || deckhand_kit::action("palette").unwrap();
    let shortcut = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| v.shell.read(cx).keys().shortcut(palette()).map(|k| k.to_string()));
    let bound = |cx: &mut HeadlessAppContext, keys: &'static str| {
        let typed = [gpui_kit::Keystroke::parse(keys).unwrap()];
        cx.update(|cx| {
            let keymap = cx.key_bindings();
            let (found, _) = keymap.borrow().bindings_for_input(&typed, &[]);
            found.iter().any(|b| b.action().partial_eq(&menubar::RunAction::new("palette").unwrap()))
        })
    };
    assert_eq!(shortcut(&cx).as_deref(), Some("cmd-y"));
    assert!(bound(&mut cx, "cmd-y") && !bound(&mut cx, "cmd-k"));
    // Quit's is known by what is bound now, not by what was
    let quits = |cx: &mut HeadlessAppContext| ["cmd-q", "cmd-u"].map(|keys| cx.update(|cx| menubar::quits(&gpui_kit::Keystroke::parse(keys).unwrap(), cx)));
    assert_eq!(quits(&mut cx), [true, false]);
    cx.update(|cx| menubar::rebind(cx, |spec| (spec.id == "quit").then(|| "cmd-u".into())));
    assert_eq!(quits(&mut cx), [false, true]);
    cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));

    let keystroke = gpui_kit::Keystroke::parse("ctrl-alt-shift-escape").unwrap();
    cx.update_window(handle, |_, window, cx| window.dispatch_event(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }.to_platform_input(), cx)).unwrap();
    draw(&mut cx, handle);
    assert_eq!(shortcut(&cx).as_deref(), Some("cmd-k"));
    assert!(bound(&mut cx, "cmd-k") && !bound(&mut cx, "cmd-y"), "the menus' keys follow");
    cx.read_entity(&view, |v, cx| {
        assert!(!v.gallery_open(cx));
        assert!(v.shell.read(cx).state()["panels"].get("mine").is_none());
    });
}

// One that got it wrote over the accounts of the Deckhand that was running.
#[cfg(unix)]
#[test]
fn a_test_is_never_given_this_users_data_folder() {
    assert_eq!(user_data_dir(), None);
}

#[test]
fn closing_with_unsaved_text_asks_first() {
    let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
    let may_close = |cx: &mut HeadlessAppContext| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap();
    assert!(may_close(&mut cx), "nothing to ask");
    cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = vec!["/p/a.rs".into()]));
    assert!(!may_close(&mut cx));
    answer(&mut cx, handle, &view, Choice::Cancel);
    assert!(prompt(&cx, &view).is_none());
    assert!(!may_close(&mut cx), "it is asked again");
    answer(&mut cx, handle, &view, Choice::Approve);
    assert!(cx.update_window(handle, |_, _, _| ()).is_err(), "the window closed");
}

/// What was not saved, or drafted, since the notice came up is asked about, however the notice is answered.
#[test]
fn a_notice_answered_late_loses_nothing_it_did_not_name() {
    use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
    type Says = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<DeckhandApp>);
    fn key(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, keys: &'static str) {
        let event = KeyDownEvent { keystroke: Keystroke::parse(keys).unwrap(), is_held: false, prefer_character_input: false };
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx)).unwrap();
    }
    let ways: [(&str, Says); 5] = [
        ("the key", |cx, handle, _| key(cx, handle, "cmd-q")),
        ("the menu", |cx, _, view| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("quit").unwrap(), None, cx)))),
        ("the Dock", |cx, handle, view| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.quit_from_outside(window, cx))).unwrap()),
        ("a click", |cx, handle, view| answer(cx, handle, view, Choice::Approve)),
        ("Enter", |cx, handle, _| ["shift-tab", "enter"].into_iter().for_each(|keys| key(cx, handle, keys))),
    ];
    // (the last: one new file with no name was named, and by now there are two)
    for (named, now, draft) in [(vec![], vec!["/p/a.rs"], false), (vec![], vec![], true), (vec![""], vec!["", ""], false)] {
        for (way, say) in ways.iter().filter(|(way, _)| named.is_empty() || ["a click", "Enter"].contains(way)) {
            let dir = tempfile::tempdir().unwrap();
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            live(&mut cx, &view);
            let unsaved = |cx: &mut HeadlessAppContext, paths: &[&str]| cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = paths.iter().map(|p| p.to_string()).collect()));
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.data_dir = Some(dir.path().into());
                    v.start_menus(cx);
                })
            });
            unsaved(&mut cx, &named);
            draw(&mut cx, handle);
            key(&mut cx, handle, "cmd-q");
            draw(&mut cx, handle);
            cx.advance_clock(crate::protected::ARM_DELAY);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}");
            unsaved(&mut cx, &now);
            if draft {
                cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", "new unsaved".into(), cx)));
            }
            say(&mut cx, handle, &view);
            cx.run_until_parked();
            assert!(cx.update_window(handle, |_, _, _| ()).is_ok(), "{way} lost {now:?}, a job: {draft}");
            assert!(!dir.path().join(QUIT_NOTICE_FILE).exists(), "{way}");
            let layer = layer(&cx, &view);
            cx.read_entity(&layer, |l, _| assert!(matches!(l.current(), Some(Prompt::Quit(q)) if q.job_draft == draft && q.unsaved.len() == now.len()), "{way}: it is asked about"));
            answer(&mut cx, handle, &view, Choice::Approve);
            cx.run_until_parked();
            assert!(cx.update_window(handle, |_, _, _| ()).is_err(), "{way}: a yes to that closes it");
        }
    }
}

#[test]
fn closing_says_once_that_the_sessions_run_on() {
    let dir = tempfile::tempdir().unwrap();
    let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
    live(&mut cx, &view);
    cx.update(|cx| view.update(cx, |v, _| v.data_dir = Some(dir.path().into())));
    assert!(!cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap());
    answer(&mut cx, handle, &view, Choice::Approve);
    assert!(cx.update_window(handle, |_, _, _| ()).is_err());
    assert!(dir.path().join(QUIT_NOTICE_FILE).exists());

    let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
    live(&mut cx, &view);
    cx.update(|cx| view.update(cx, |v, _| v.data_dir = Some(dir.path().into())));
    assert!(cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap(), "said already");
}

// docs/GUIDE.md, "How Deckhand runs".
#[test]
fn quitting_again_closes_the_window_unless_work_is_lost() {
    use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
    type Quits = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<DeckhandApp>);
    let key = |cx: &mut HeadlessAppContext, handle: AnyWindowHandle, is_held| {
        let event = KeyDownEvent { keystroke: Keystroke::parse("cmd-q").unwrap(), is_held, prefer_character_input: false };
        cx.update_window(handle, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx)).unwrap();
    };
    let ways: [(&str, Quits); 3] = [
        ("the key", |cx, handle, _| _ = cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("cmd-q").unwrap(), cx)).unwrap()),
        ("the menu", |cx, _, view| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("quit").unwrap(), None, cx)))),
        ("the Dock", |cx, handle, view| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.quit_from_outside(window, cx))).unwrap()),
    ];
    for (way, quit) in ways {
        for work in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            live(&mut cx, &view);
            cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.data_dir = Some(dir.path().into());
                    v.start_menus(cx);
                    v.link.set_facts(|f| f.unsaved = if work { vec!["/p/a.rs".into()] } else { vec![] });
                })
            });
            draw(&mut cx, handle);
            quit(&mut cx, handle, &view);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}");
            quit(&mut cx, handle, &view);
            assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}: too soon to have read it");
            cx.advance_clock(crate::protected::ARM_DELAY);
            draw(&mut cx, handle);
            key(&mut cx, handle, true);
            assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}: a key that is still held");
            quit(&mut cx, handle, &view);
            cx.run_until_parked();
            assert_eq!(cx.update_window(handle, |_, _, _| ()).is_err(), !work, "{way}, with work to lose: {work}");
            assert_eq!(dir.path().join(QUIT_NOTICE_FILE).exists(), !work, "{way}");
        }
    }
}

// Nothing goes on, nothing is drawn: 0 % CPU. What draws the window on a timer is found. (All of it here:
// a test's GPUI draws a changed view at once, and the frames of its app do not count that one.)
#[test]
fn an_idle_window_draws_nothing() {
    for (every, status) in [(None, 0), (Some(1500), 1)] {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        desk.settle();
        if let Some(ms) = every {
            let handle = desk.handle;
            desk.cx.update(|cx| {
                cx.spawn(async move |cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(ms)).await;
                        handle.update(cx, |_, window, _| window.refresh()).unwrap();
                    }
                })
                .detach()
            });
        }
        let mut driver = crate::autotest::Driver::new("scene.txt", "idle 2000\nquit_window\n");
        let (handle, view) = (desk.handle, desk.view.downgrade());
        let over = (0..2000).find_map(|_| match desk.cx.update(|cx| crate::script_host::tick(&mut driver, handle, &view, "/data", cx)) {
            crate::autotest::Next::Quit { status, .. } => Some(status),
            _ => {
                desk.cx.advance_clock(Duration::from_millis(16));
                desk.cx.run_until_parked();
                None
            }
        });
        assert_eq!(over, Some(status), "drawn every {every:?} ms");
    }
}

// A field's menu is macOS's own: it would stand on the user's screen until they end it, and the scene with it.
#[test]
fn a_script_opens_no_menu_of_the_systems() {
    let user = Desk::fixture("{}", "div()");
    fixture_view(user.path(), "panes", "work", "this.name = ui.InputState.new('Name', 'x');", "div().id('mine').child(ui.Input.new(this.name).label('Name'))");
    let mut desk = Desk::open(json!([]), defaults_with(|_| false).path(), user, WINDOW_MIN);
    for (step, status) in [("clicknode mine/input-state", 0), ("rclicknode mine/input-state", 1)] {
        let mut driver = crate::autotest::Driver::new("scene.txt", &format!("{step}\nquit_window\n"));
        let (handle, view) = (desk.handle, desk.view.downgrade());
        let over = (0..200).find_map(|_| match desk.cx.update(|cx| crate::script_host::tick(&mut driver, handle, &view, "/data", cx)) {
            crate::autotest::Next::Quit { status, .. } => Some(status),
            _ => {
                desk.cx.advance_clock(Duration::from_millis(100));
                None
            }
        });
        assert_eq!(over, Some(status), "{step}");
    }
}

// The real text and pixels, with no core, no network and no window on the screen.
#[cfg(target_os = "macos")]
#[test]
fn a_panel_is_drawn_offline() {
    let user = tempfile::tempdir().unwrap();
    fixture_panel(user.path(), "kit_gallery", "kit_gallery", "ui.Panel.new().child(ui.Button.new('go').label('Deckhand').variant('primary'))");
    let args = |dark, theme| ShotArgs { panel: Some("kit_gallery".into()), theme: Some(theme), dark: Some(dark), ..Default::default() };
    let dark = shot(args(true, "deckhand"), Some(user.path())).unwrap();
    // (two pixels to the point)
    assert_eq!((dark.width() * PANEL_SHOT_SIZE.1, dark.width() % PANEL_SHOT_SIZE.0), (dark.height() * PANEL_SHOT_SIZE.0, 0), "{}x{}", dark.width(), dark.height());
    let colors = |image: &image::RgbaImage| image.pixels().map(|p| p.0).collect::<std::collections::HashSet<_>>().len();
    assert!(colors(&dark) > 16, "text and a button are drawn: {} colors", colors(&dark));
    let light = |image: &image::RgbaImage| image.pixels().map(|p| u64::from(p.0[0]) + u64::from(p.0[1]) + u64::from(p.0[2])).sum::<u64>() / u64::from(image.width() * image.height());
    assert!(light(&dark) < 384 && light(&shot(args(false, "deckhand"), Some(user.path())).unwrap()) > 384);
    assert_ne!(dark, shot(args(true, "warm"), Some(user.path())).unwrap(), "another theme");
    let small = shot(ShotArgs { size: Some((400, 320)), ..args(true, "deckhand") }, Some(user.path())).unwrap();
    assert_eq!(small.width() * 320, small.height() * 400);

    let out = user.path().join("shots/gallery.png");
    save_shot(&dark, &out).unwrap();
    assert_eq!(image::open(&out).unwrap().into_rgba8(), dark);

    assert!(shot(ShotArgs { panel: Some("nothing".into()), ..Default::default() }, Some(user.path())).unwrap_err().to_string().contains("no panel nothing"));
    fixture_panel(user.path(), "kit_gallery", "kit_gallery", "nothing.here");
    assert!(shot(args(true, "deckhand"), Some(user.path())).is_err(), "a panel that throws is no picture of it");
}

// A page that covers the window is closed until something opens it: a shot of it does.
#[cfg(target_os = "macos")]
#[test]
fn a_shot_opens_the_page_it_is_of() {
    let of = |panel: &str| shot(ShotArgs { panel: Some(panel.into()), ..Default::default() }, None).unwrap();
    // (the first is always there. The other pages come with their panels: W5-B)
    assert!(of("kit_gallery") != of("status_bar"), "it is not on its shot");
}

#[test]
fn the_users_own_files_open_in_the_session_on_screen() {
    let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
    let files = UserFiles::new(&Env::fixed(false, &[("HOME", "/me")]), "/data".into());
    desk.cx.update(|cx| desk.view.update(cx, |v, _| v.user_files = files));
    for (id, path) in [("edit_pi_settings", "/me/.pi/agent/settings.json"), ("edit_claude_md", "/me/.claude/CLAUDE.md"), ("agent_prompt", "/data/atlas/ATLAS.md")] {
        assert_eq!(desk.run(id), [json!({ "type": "file.open", "path": path, "session": "ses_1" })], "{id}");
    }
    assert_eq!(desk.enabled(&["edit_pi_models", "agent_prompt"]), [true, true]);
}

#[test]
fn menu_items_that_once_did_nothing_do_something() {
    let mut desk = Desk::with_panels(json!([[7, "shell_tab", {}]]), "{}");
    for (keys, command) in [("cmd-/", focus("shortcuts")), ("alt-shift-cmd-f", focus("sidebar_filter"))] {
        assert_eq!(desk.press(keys), [command], "{keys}");
    }
    for open in [true, false] {
        desk.press("alt-cmd-u");
        assert_eq!(desk.cx.read_entity(&desk.view, |v, cx| (v.inspect_open(cx), v.gallery_open(cx))), (open, false));
        desk.run("edit_ui");
        assert_eq!(desk.ui("kit_gallery"), true);
        desk.run("edit_ui");
        assert_eq!(desk.ui("kit_gallery"), false);
    }
    assert_eq!(desk.run("show_tool_library"), [focus("settings_tools")]);
    assert_eq!(desk.run("show_project_settings"), [focus("settings:project_files")]);
    // a project's tools are a page that only this window knows of: Settings opens on it (and clears settings_page once consumed)
    let mut bare = Desk::new(json!([[7, "shell_tab", {}]]));
    assert_eq!(bare.run("show_tools"), [] as [Value; 0]);
    assert_eq!((bare.ui("settings_open"), bare.ui("settings_page")), (json!(true), json!("project_tools")));
    assert_eq!(desk.run("show_tools"), [] as [Value; 0]);
    assert_eq!((desk.ui("settings_open"), desk.ui("settings_page")), (json!(true), Value::Null));
    // git is asked by the IDE panel, each time anew; a file's commits are of its own checkout
    for (n, (id, what)) in [("git_branches", "branches"), ("git_sync", "sync"), ("git_history", "history")].into_iter().enumerate() {
        assert_eq!((desk.run(id), desk.ui("ide_git_ask")), (vec![], json!({"what": what, "n": n + 1})));
    }
    assert_eq!((desk.ui("ide_open"), desk.ui("ide_tab")), (json!(true), json!("history")));
    // the project's files take the keyboard each time, whether the drawer is open or not
    for n in 1..=2 {
        assert_eq!(desk.press("shift-cmd-e"), [] as [Value; 0]);
        assert_eq!((desk.ui("ide_open"), desk.ui("explorer_ask")), (json!(true), json!({"what": "focus", "n": n})));
    }
    // the file on screen is shown in the Explorer
    assert_eq!(desk.enabled(&["files_reveal_active"]), [false], "a terminal is no file");
    desk.tabs(json!([[7, "editor_tab", {"path": FILE}]]));
    desk.run("files_reveal_active");
    assert_eq!((desk.ui("ide_open"), desk.ui("ide_tab"), desk.ui("explorer_ask")["what"].clone()), (json!(true), json!("tree"), json!("reveal")));
}

// A copied secret is marked, goes after a minute, and goes with the window or the quit, whichever comes first; what the user copied since stays.
#[cfg(target_os = "macos")]
#[test]
fn a_secret_does_not_stay_on_the_clipboard_after_deckhand() {
    for (since, left) in [(None, None), (Some("mine"), Some("mine"))] {
        let (mut cx, _, view) = open_app(Launch::None);
        cx.update(|cx| view.update(cx, |v, cx| deckhand_shell::HostApi::copy_secret(&*v.host, "code".into(), cx)));
        cx.run_until_parked();
        let on_it = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| v.machine.clipboard());
        let (text, marks) = on_it(&cx);
        let marked = ["ConcealedType", "TransientType", "AutoGeneratedType"].iter().all(|kind| marks.contains(&format!("org.nspasteboard.{kind}")));
        assert!(text.as_deref() == Some("code") && marked, "{text:?} {marks:?}");
        if let Some(text) = since {
            cx.update(|cx| view.update(cx, |v, cx| v.machine.clipboard_set(text, cx)));
        }
        cx.advance_clock(Duration::from_secs(59));
        cx.run_until_parked();
        assert_eq!(on_it(&cx).0.as_deref(), Some(since.unwrap_or("code")));
        cx.advance_clock(Duration::from_secs(2));
        cx.run_until_parked();
        assert_eq!(on_it(&cx).0.as_deref(), left);
    }
    for (since, left) in [(None, None), (Some("mine"), Some("mine"))] {
        for quits in [false, true] {
            let (mut cx, handle, view) = open_app(Launch::None);
            cx.update(|cx| view.update(cx, |v, cx| deckhand_shell::HostApi::copy_secret(&*v.host, "code".into(), cx)));
            cx.run_until_parked();
            assert_eq!(cx.read_entity(&view, |v, _| v.machine.clipboard().0).as_deref(), Some("code"));
            if let Some(text) = since {
                cx.update(|cx| view.update(cx, |v, cx| v.machine.clipboard_set(text, cx)));
            }
            let seen = if quits {
                cx.update(|cx| cx.shutdown());
                cx.read_entity(&view, |v, _| v.machine.clipboard().0)
            } else {
                let seen = Rc::new(RefCell::new(None));
                let told = seen.clone();
                cx.update(|cx| cx.observe_release(&view, move |v, _| _ = told.replace(Some(v.machine.clipboard().0))).detach());
                drop(view);
                cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
                cx.run_until_parked();
                seen.take().expect("the closed window's view goes")
            };
            assert_eq!(seen.as_deref(), left, "quits: {quits}");
        }
    }
}

#[test]
fn an_attached_shot_obeys_recovery_before_reading_personal_files() {
    let data = tempfile::tempdir().unwrap();
    let user = data.path().join("ui");
    fixture_view(&user, "mine", "work", "deckhand.setUi({ ran:true });", "div()");
    std::fs::write(user.join("keys.json"), "{").unwrap();
    std::fs::write(data.path().join("ui-reset.json"), r#"{"epoch":7,"pending":true}"#).unwrap();
    let defaults = defaults_with(|_| false);
    let shell = ShellOptions { defaults_dir: defaults.path().into(), user_dir: Some(user.clone()), watch: Watch::Nothing };
    let args = ShotArgs { attach: true, size: Some((320, 200)), ..Default::default() };
    let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets));
    let (_, app) = open_shot(&mut cx, &args, shell, Some(data.path().to_owned())).unwrap();
    cx.read_entity(&app, |v, cx| assert!(v.shell.read(cx).ui("ran").is_none()));
    assert!(!user.join("keys.error").exists());
}

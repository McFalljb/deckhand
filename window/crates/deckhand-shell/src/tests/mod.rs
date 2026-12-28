//! The shell in a headless window, over the shipped `lib/`, layout and keys and a test's own panels.

mod columns;
mod components;
mod conformance;
mod inspect;
mod isolation;
mod perf;
mod reload;
#[path = "../../../tests/time_budget.rs"]
mod time_budget;
mod undo;

use std::{cell::RefCell, fs, path::Path, rc::Rc, sync::Arc, task::Poll};

use deckhand_kit::ActionSpec;
use deckhand_protocol::{command::desk::StateGetReply, error::ErrorCode, error::Refusal, hello::Welcome, view::Views};
use deckhand_shown::CoreIs;
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement as _, NoopTextSystem, ParentElement as _, Styled as _, Window, WindowBounds,
    WindowOptions, div, px, size,
};
use serde_json::{Map, Value, json};
use tempfile::TempDir;

use crate::{provider::Pane, *};

const DEFAULTS: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../defaults");

/// What the shell asked of the window.
#[derive(Default)]
struct FakeWindow {
    sent: RefCell<Vec<(u64, Request)>>,
    ran: RefCell<Vec<&'static str>>,
    mounted: RefCell<Vec<SurfaceMount>>,
    choosers: RefCell<Vec<Chosen>>,
    copied: RefCell<Vec<String>>,
    secrets: RefCell<Vec<String>>,
    looks: RefCell<Vec<(Value, Finds)>>,
    replaces: RefCell<Vec<Value>>,
    gits: RefCell<Vec<(Value, Finds)>>,
}

impl SurfaceHost for FakeWindow {
    fn mount_surface(&self, req: SurfaceMount, _: &mut Window, _: &mut App) -> AnyElement {
        self.mounted.borrow_mut().push(req);
        div().size_full().into_any_element()
    }
}

impl HostApi for FakeWindow {
    fn send(&self, id: u64, request: Request, _: &mut App) {
        self.sent.borrow_mut().push((id, request));
    }

    fn run_action(&self, action: &'static ActionSpec, _: Origin, _: &mut App) {
        self.ran.borrow_mut().push(action.id);
    }

    fn pick_folder(&self, chosen: Chosen, _: &mut App) {
        self.choosers.borrow_mut().push(chosen);
    }

    fn copy_files(&self, paths: Vec<String>, _: &mut App) {
        *self.copied.borrow_mut() = paths;
    }

    fn copy_secret(&self, text: String, _: &mut App) {
        self.secrets.borrow_mut().push(text);
    }

    fn copied_files(&self, heard: Copied, _: &mut App) {
        heard(self.copied.borrow().clone());
    }

    fn look(&self, request: Value, found: Finds, _: &mut App) {
        self.looks.borrow_mut().push((request, found));
    }

    fn replace(&self, request: Value, _: Finds, _: &mut App) {
        self.replaces.borrow_mut().push(request);
    }

    fn git(&self, request: Value, found: Finds, _: &mut App) {
        self.gits.borrow_mut().push((request, found));
    }
}

struct Rig {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    shell: Entity<Shell>,
    host: Rc<FakeWindow>,
    events: Rc<RefCell<Vec<ShellEvent>>>,
    defaults: TempDir,
    user: TempDir,
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (path, source) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
}

/// `main.js` of a panel that draws `body`, a JavaScript expression in its `render`.
fn panel(init: &str, body: &str) -> String {
    format!(
        r#"import {{ View, div }} from "gpui-kit";
import * as ui from "deckhand-ui";
import * as deckhand from "deckhand";
const {{ watch, command, action, run, setUi, store }} = deckhand;
let renders = 0;
const text = (what) => div().child(String(what)); // unlike a component's, its text is in the tree a test reads
export default class extends View {{
  init(props, cx) {{ {init} }}
  render(cx) {{ renders += 1; return {body}; }}
}}"#
    )
}

/// The files of a panel named `name` in `slot`.
fn in_slot(name: &str, slot: &str, main: &str) -> [(String, String); 2] {
    [(format!("panels/{name}/panel.json"), json!({ "slot": slot }).to_string()), (format!("panels/{name}/main.js"), main.into())]
}

impl Rig {
    /// `defaults` and `user` are files besides the shipped ones.
    fn new(defaults: &[(String, String)], user: &[(String, String)]) -> Self {
        Self::watching(defaults, user, Watch::Nothing)
    }

    fn watching(defaults: &[(String, String)], user: &[(String, String)], watch: Watch) -> Self {
        Self::on(HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets)), defaults, user, watch)
    }

    fn on(mut cx: HeadlessAppContext, defaults: &[(String, String)], user: &[(String, String)], watch: Watch) -> Self {
        let (own, theirs) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        for name in ["lib/store.js", "lib/words.js", "lib/zustand.js", "layouts/main.json", "keys.json"] {
            write(own.path(), &[(name, &fs::read_to_string(format!("{DEFAULTS}/{name}")).unwrap())]);
        }
        for (root, files) in [(&own, defaults), (&theirs, user)] {
            for (path, source) in files {
                write(root.path(), &[(path, source)]);
            }
        }
        let options = ShellOptions { defaults_dir: own.path().into(), user_dir: Some(theirs.path().into()), watch };
        let host = Rc::new(FakeWindow::default());
        let (events, told, api) = (Rc::<RefCell<Vec<ShellEvent>>>::default(), Rc::<RefCell<Option<Entity<Shell>>>>::default(), host.clone());
        let (log, made) = (events.clone(), told.clone());
        cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            crate::init(cx);
            // the theme names the system's font once this update is done: a change, for a panel drawn before it
            cx.new(|_| ()).update(cx, |_, _| ());
        });
        let opening = cx.update(|cx| {
            let bounds = Bounds { origin: Default::default(), size: size(px(1200.), px(800.)) };
            let options_ = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
            gpui_kit::open_window(options_, cx, move |window, cx| {
                let shell = Shell::open(options, api, window, cx).unwrap();
                cx.subscribe(&shell, move |_, event: &ShellEvent, _| log.borrow_mut().push(event.clone())).detach();
                *made.borrow_mut() = Some(shell.clone());
                cx.new(|_| Root(shell))
            })
        });
        cx.run_until_parked();
        let mut opening = std::pin::pin!(opening);
        let Poll::Ready(opened) = opening.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) else { panic!("the window did not open") };
        let window = opened.unwrap().0;
        let shell = told.borrow_mut().take().unwrap();
        let mut this = Self { cx, window, shell, host, events, defaults: own, user: theirs };
        this.settle();
        this
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        self.cx.run_until_parked();
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) -> R) -> R {
        let shell = self.shell.clone();
        let out = self.cx.update_window(self.window, |_, window, cx| shell.update(cx, |shell, cx| f(shell, window, cx))).unwrap();
        self.settle();
        out
    }

    /// All views there are, on a new core.
    fn full(&mut self, views: Value) {
        self.update(|shell, _, cx| whole(shell, views, cx));
    }

    /// These moved. (`_rev`: so that a test reads in order.)
    fn delta(&mut self, _rev: u64, views: Value) {
        self.update(|shell, _, cx| shows(shell, views, cx));
    }

    /// What the panel's script last described, and why it failed if it did.
    fn tree(&mut self, name: &str) -> String {
        let view = self.update(|shell, _, _| shell.panel_view(name));
        self.described(view)
    }

    fn pane(&mut self, mod_id: &str, pane: &str) -> String {
        let shown = self.update(|shell, _, _| shell.pane(mod_id, pane));
        match shown {
            Some(Pane::View(view)) => self.described(Ok(view)),
            Some(Pane::Failed(why)) => format!("failed: {why}"),
            None => "none".into(),
        }
    }

    fn described(&mut self, view: Result<Entity<gpui_shell::ScriptView>, String>) -> String {
        match view {
            Ok(view) => self.cx.update(|cx| {
                let view = view.read(cx);
                format!("{}{}", view.snapshot().map(|s| s.debug_tree()).unwrap_or_default(), view.build_error().map(|e| format!("\nerror: {e}")).unwrap_or_default())
            }),
            Err(why) => format!("failed: {why}"),
        }
    }

    fn sent(&self) -> Vec<Value> {
        self.host.sent.borrow().iter().map(|(_, request)| request.json()).collect()
    }

    fn problems(&mut self) -> Value {
        self.update(|shell, _, _| shell.state())["problems"].take()
    }

    fn user_file(&self, path: &str) -> Option<String> {
        fs::read_to_string(self.user.path().join(path)).ok()
    }

    /// Changes the user's files as an editor does; `""` deletes one.
    fn edit(&mut self, files: &[(&str, &str)]) {
        for (path, source) in files {
            if source.is_empty() { fs::remove_file(self.user.path().join(path)).unwrap() } else { write(self.user.path(), &[(path, source)]) }
        }
        self.update(Shell::reload);
    }

    fn mods(&mut self, mods: Vec<ModCode>) {
        self.update(|shell, _, cx| approved(shell, mods, cx));
    }

    // A test worker publishes a counter in its own store. Host panels follow jobs instead.
    fn tick(&mut self, n: u64) {
        let mut rows = self.update(|shell, _, _| json!(shell.views().plugins));
        for row in rows.as_object_mut().unwrap().values_mut() {
            row["data"]["tick"] = json!(n);
        }
        self.delta(n, json!({ "plugins": rows, "jobs": { "unread": n } }));
    }
}

fn approved(shell: &mut Shell, mods: Vec<ModCode>, cx: &mut Context<Shell>) {
    let mut rows = json!({});
    for one in &mods {
        let b = &one.bundle;
        let spec = &b.manifest;
        let panes = spec.panes.iter().flatten().filter(|p| !spec.panel_overrides.iter().flatten().any(|s| s.pane == p.id)).collect::<Vec<_>>();
        rows[b.plugin.to_string()] = json!({
            "about": { "plugin": b.plugin, "package": b.package, "approved": b.package, "generation": b.generation, "name": spec.name, "version": "1", "state": "running",
                "capabilities": b.capabilities, "errors": 0, "adds": { "panes": panes, "themes": spec.themes, "layouts": spec.layouts, "panel_overrides": spec.panel_overrides,
                "actions": [], "events": [], "link_handlers": [], "services": [] } },
            "shown": { "bars": [], "styles": [], "actions": [] }, "data": { "tick": 0, "own": format!("store-{}", b.plugin) }
        });
    }
    shows(shell, json!({ "plugins": rows }), cx);
    shell.run_mods(mods, cx);
}

/// What the core shows now: `views`, each with what a test doesn't say of it.
fn views_of(views: Value) -> Views {
    let mut all = Map::new();
    for (name, view) in views.as_object().unwrap() {
        let mut whole = match name.as_str() {
            "jobs" => json!({ "jobs": [], "broken": [], "paused": false, "unread": 0, "limits": {} }),
            "navigation" => {
                json!({ "left_open": true, "right_open": false, "left_width": 280, "right_width": 320, "drawer_width": 300, "drawer_pinned": false, "sidebar": "projects", "folded": [], "sort": {} })
            }
            "desk" => json!({ "atlas_open": false, "left_tab": "sessions" }),
            "settings" => json!({
                "settings": [], "policy": { "level": "strict", "names": {}, "within": [], "unread": [] }, "accounts": [], "choices": [], "folders": [], "extensions": [], "usage_sources": [],
                "web": { "on": false, "listening": false, "browsers": [] }, "reachable": false, "machines_on": false, "memory_on": false, "memory_days": 1, "memory_links": [], "plugins_on": true,
                "plugins_paused": false, "plugins_hide_rows": false, "remote_panels": [], "setup_done": true,
            }),
            _ => json!({}),
        };
        whole.as_object_mut().unwrap().extend(view.as_object().unwrap().clone());
        all.insert(name.clone(), whole);
    }
    serde_json::from_value(Value::Object(all)).unwrap_or_else(|why| panic!("{why}"))
}

fn session(id: u32, title: &str) -> Value {
    json!({ "session": format!("ses_{id}"), "title": title, "mark": "quiet", "unseen": false, "placement": "host", "missing": false, "hidden": false, "tabs": [], "created": 1, "unsent_comments": 0 })
}

fn look(theme: &str, appearance: &str) -> Value {
    json!({ "settings": [{ "name": "theme", "value": theme }, { "name": "appearance", "value": appearance }] })
}

thread_local! {
    static EPOCH: std::cell::Cell<u64> = const { std::cell::Cell::new(1) };
}
fn core() -> CoreIs {
    let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": EPOCH.get().to_string(), "os": "x", "arch": "x", "managed": false });
    let welcome = json!({ "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": { "kind": "user_here" }, "commands": [] });
    CoreIs::from(&serde_json::from_value::<Welcome>(welcome).unwrap())
}

fn whole(shell: &mut Shell, views: Value, cx: &mut Context<Shell>) {
    EPOCH.set(EPOCH.get() + 1);
    shell.came(core(), None);
    assert!(shell.step(core(), &views_of(views), cx).is_some_and(|step| step.anew));
}

/// The views that `views` names are so from now on.
fn shows(shell: &mut Shell, views: Value, cx: &mut Context<Shell>) {
    let (mut now, before) = (shell.views().clone(), shell.views().clone());
    let mut moved = views_of(views);
    moved.there().into_iter().for_each(|view| moved.take(view, &mut now));
    // (a view that wasn't there comes with a new subscription, and then all of them are whole)
    if before.there() == now.there() {
        let Some(moved) = before.diff(&now) else { return };
        shell.came(core(), Some(moved.into()));
    } else {
        shell.came(core(), None);
    }
    shell.step(core(), &now, cx);
    shell.shown().check(&now).unwrap();
}

/// A mod with one pane, `main`: its entry is a path in the mod, its files' are in the mod's `ui/`. `package`: any name for this
/// version of it.
fn a_mod(id: &str, package: &str, files: &[(&str, &str)]) -> ModCode {
    use sha2::Digest as _;
    let hash = |text: &str| sha2::Sha256::digest(text).iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    let of = |(i, (path, source)): (usize, &(&str, &str))| json!({ "path": path, "code": { "channel": i + 1, "bytes": source.len(), "hash": hash(source) } });
    let bundle = json!({
        "plugin": id, "package": hash(package), "generation": 1, "local": true, "capabilities": ["display"], "files": files.iter().enumerate().map(of).collect::<Vec<_>>(),
        "manifest": { "id": id, "version": "1", "api": 1, "name": id, "capabilities": ["display"], "panes": [{ "id": "main", "title": id, "kind": "panel", "entry": "ui/main.js" }] },
    });
    ModCode { bundle: serde_json::from_value(bundle).unwrap(), code: files.iter().map(|(_, source)| (*source).into()).collect() }
}

struct Root(Entity<Shell>);

impl gpui_kit::Render for Root {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().size_full().child(self.0.clone())
    }
}

#[test]
fn panels_draw_in_their_slots_and_only_what_changed_draws_again() {
    let sidebar = panel("this.one = watch((s) => s.views.sessions?.ses_1?.title);", "ui.Stack.new().spacing('sm').child(text(this.one.value)).child(text(`renders ${renders}`))");
    let jobs = panel("this.unread = watch((s) => s.views.jobs?.unread ?? 0);", "text(`unread ${this.unread.value}, renders ${renders}`)");
    let files = [in_slot("sidebar", "sidebar", &sidebar), in_slot("jobs", "work", &jobs)].concat();
    let mut rig = Rig::new(&files, &[]);
    assert_eq!(rig.problems(), json!({}));
    assert!(rig.tree("jobs").contains("unread 0, renders 1"), "{}", rig.tree("jobs"));
    rig.full(json!({ "navigation": { "left_width": 300 }, "sessions": { "ses_1": session(1, "One") }, "jobs": { "unread": 0 } }));
    let tree = rig.tree("sidebar");
    assert!(tree.contains("One") && tree.contains("renders 2"), "{tree}");
    assert!(rig.tree("jobs").contains("renders 1"), "its slice is what it was");

    rig.delta(2, json!({ "jobs": { "unread": 4 } }));
    assert!(rig.tree("jobs").contains("unread 4, renders 2"), "{}", rig.tree("jobs"));
    assert!(rig.tree("sidebar").contains("renders 2"), "another slice moved");
    rig.delta(3, json!({ "sessions": { "ses_1": session(1, "One"), "ses_2": session(2, "Two") } }));
    assert!(rig.tree("sidebar").contains("renders 2"), "the slice moved, but not what it selects");
    // two messages of one turn are one change for the scripts
    rig.update(|shell, _, cx| {
        for unread in [5, 6] {
            shows(shell, json!({ "jobs": { "unread": unread } }), cx);
        }
    });
    assert!(rig.tree("jobs").contains("unread 6, renders 3"), "{}", rig.tree("jobs"));
}

#[test]
fn a_panel_sends_as_the_user_and_hears_the_one_end() {
    let main = panel(
        "this.said = 'nothing'; cx.spawn(async () => { const it = await command({ type: 'session.close', session: 'ses_3' }); this.said = `${it.end} ${it.why ?? it.refusal?.code ?? ''}`; cx.notify(); }); run('palette'); setUi({ ide_open: true });",
        "text(this.said)",
    );
    for (user, origin) in [(false, Origin::Bundled), (true, Origin::UserOverride)] {
        for (end, said) in [
            (End::Ok(json!({})), "ok "),
            (End::Of(deckhand_session::End::NotRun(deckhand_session::WhyNot::Offline)), "not_run offline"),
            (End::Of(deckhand_session::End::Unknown(None)), "unknown "),
            (Refusal::new(ErrorCode::Busy, "It is.").into(), "refused busy"),
        ] {
            let files = in_slot("one", "work", &main);
            let mut rig = if user { Rig::new(&[], &files) } else { Rig::new(&files, &[]) };
            assert_eq!(rig.problems(), json!({}));
            let (id, request) = rig.host.sent.borrow()[0].clone();
            assert_eq!((rig.host.sent.borrow().len(), request.origin(), request.json()), (1, origin.clone(), json!({ "type": "session.close", "session": "ses_3" })));
            assert_eq!(*rig.host.ran.borrow(), ["palette"]);
            assert_eq!(rig.update(|shell, _, _| shell.state())["ui"]["ide_open"], json!(true));
            // the user is asked first: that is no end
            rig.update(|shell, _, _| shell.answered(id));
            assert!(rig.tree("one").contains("nothing"));
            rig.update(|shell, _, _| shell.ended(id, end));
            assert!(rig.tree("one").contains(said), "{}", rig.tree("one"));
        }
    }
}

/// What a panel is told of a command speaks of what its store shows by then.
#[test]
fn an_end_comes_after_the_views_it_speaks_of() {
    let main = panel(
        "this.said = ''; cx.spawn(async () => { await command({ type: 'setup.open', open: true }); this.said = `ended at ${store.getState().views.jobs.unread}`; cx.notify(); });",
        "text(this.said)",
    );
    let mut rig = Rig::new(&in_slot("one", "work", &main), &[]);
    rig.full(json!({ "jobs": { "unread": 1 } }));
    let id = rig.host.sent.borrow()[0].0;
    rig.update(|shell, _, cx| {
        shows(shell, json!({ "jobs": { "unread": 2 } }), cx);
        shell.ended(id, End::Ok(json!({})));
    });
    assert!(rig.tree("one").contains("ended at 2"), "{}", rig.tree("one"));
}

/// The user's prompt, and what answers it, never reach a script, by whatever way.
#[test]
fn no_script_has_a_token_or_answers_for_the_user() {
    let main = panel(
        "this.all = watch((s) => s); this.said = []; void command({ type: 'state.get' }).then((it) => { this.said.push(JSON.stringify(it)); cx.notify(); }); for (const type of ['confirm.accept', 'confirm.cancel', 'ask.answer', 'browser.answer_permission']) void command({ type, ask: 'ask_1', token: 'x' }).then((it) => { this.said.push(`${it.end} ${it.why}`); cx.notify(); });",
        "ui.Panel.new().child(text(this.said.join())).child(text(JSON.stringify(this.all.value)))",
    );
    let token = "ab".repeat(32);
    let ask = |text: &str| json!({ "ask_1": { "ask": "ask_1", "by": { "kind": "script" }, "at": 1, "asked": { "kind": "confirm", "command": "session.close", "summary": text, "may_cancel": true, "token": token } } });
    let mut rig = Rig::new(&in_slot("own", "work", &main), &in_slot("mine", "sidebar", &main));
    rig.full(json!({ "jobs": { "unread": 3 }, "confirmations": ask("one") }));
    rig.delta(2, json!({ "confirmations": ask("two") }));
    rig.delta(3, json!({ "jobs": { "unread": 4 }, "confirmations": ask("three") }));
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &panel("this.all = watch((s) => s);", "text(JSON.stringify(this.all.value))"))])]);
    // the core tells the window, which asks for a panel, of the questions that wait: they stay here
    let state = json!({ "projects": [], "sessions": [session(3, "Fix login")], "tabs": [], "agents": [], "asks": [ask("four")["ask_1"]], "machines": [], "after": "x" });
    drop(serde_json::from_value::<StateGetReply>(state.clone()).expect("it is such a reply"));
    assert_eq!(rig.sent(), [json!({ "type": "state.get" }), json!({ "type": "state.get" })]);
    let ids: Vec<u64> = rig.host.sent.borrow().iter().map(|(id, _)| *id).collect();
    for id in ids {
        let end = deckhand_session::End::Done { reply: serde_json::from_value(state.clone()).unwrap(), texts: vec![] };
        rig.update(|shell, _, _| {
            shell.answered(id);
            shell.ended(id, end);
        });
    }
    for tree in [rig.tree("own"), rig.tree("mine")] {
        assert!(tree.contains("Fix login") && !tree.contains("four"), "{tree}");
        assert_eq!(tree.matches("not_run not_allowed").count(), 4, "{tree}");
        assert!(tree.contains(r#"\"unread\":4"#) && !tree.contains(&token) && !tree.contains("confirmations"), "{tree}");
    }
    assert!(!rig.pane("tidy", "main").contains("confirmations"));
    assert!(rig.update(|shell, _, _| shell.views().confirmations.is_some()), "the window's own prompts have it");
}

#[test]
fn the_ui_slice_is_one_for_the_windows_panels_and_the_users() {
    let show = "text(`ui ${JSON.stringify([this.a.value, this.b.value])}`)";
    let init = "this.a = watch((s) => s.ui.a ?? null); this.b = watch((s) => s.ui.b ?? null);";
    let own = in_slot("own", "work", &panel(&format!("{init} setUi({{ a: 1 }});"), show));
    let theirs = in_slot("theirs", "work", &panel(&format!("{init} setUi({{ b: 2 }});"), show));
    let mut rig = Rig::new(&own, &theirs);
    for name in ["own", "theirs"] {
        assert!(rig.tree(name).contains("ui [1,2]"), "{name}: {}", rig.tree(name));
    }
    rig.update(|shell, _, cx| shell.set_ui(serde_json::from_value(json!({ "a": 5, "b": null })).unwrap(), cx));
    for name in ["own", "theirs"] {
        assert!(rig.tree(name).contains("ui [5,null]"), "{name}: {}", rig.tree(name));
    }
}

/// What a panel gave an id can be found by a scene script, and only once one plays: nothing is done for it before.
#[test]
fn named_elements_are_observed_for_a_scene_script_alone() {
    let work = panel("", "div().id('a-box').size_full().child('hello')");
    let mut rig = Rig::new(&in_slot("one", "work", &work), &[]);
    let found = |rig: &mut Rig| {
        rig.update(|_, window, cx| {
            window.refresh();
            cx.notify();
        });
        rig.update(|_, window, _| gpui_kit::base::test_support::snapshots(window).iter().filter(|one| one.path().last().is_some_and(|id| id.to_string() == "a-box")).count())
    };
    assert_eq!(rig.problems(), json!({}));
    assert_eq!(found(&mut rig), 0);
    crate::observe_named_elements();
    assert_eq!(found(&mut rig), 1);
}

#[test]
fn surfaces_and_origin_labels_are_the_hosts() {
    let work = panel("", "ui.Panel.new().child(deckhand.Surface.new('term-1', { kind: 'terminal', session: 3 })).child(deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'top' }))");
    let theirs = panel("", "ui.Panel.new().child(deckhand.Surface.new('ed', { kind: 'editor' }))");
    let mut rig = Rig::new(&in_slot("work", "work", &work), &in_slot("mine", "status_bar", &theirs));
    assert_eq!(rig.problems(), json!({}));
    let mounted = rig.host.mounted.borrow().clone();
    let of = |kind: &SurfaceKind| mounted.iter().find(|one| one.kind == *kind).unwrap_or_else(|| panic!("no {kind:?} in {mounted:?}"));
    let terminal = of(&SurfaceKind::Terminal);
    assert_eq!((terminal.id.as_ref(), &terminal.origin, &terminal.props["session"]), ("term-1", &Origin::Bundled, &json!(3)));
    assert_eq!(of(&SurfaceKind::CodeEditor).origin, Origin::UserOverride);
    assert_eq!(of(&SurfaceKind::ModSlot { mod_id: "tidy".into(), pane_id: "top".into() }).origin, Origin::Mod("tidy".into()));

    let labels = rig.update(|shell, _, _| shell.origin_labels());
    assert_eq!(labels.iter().map(|(origin, _)| origin.clone()).collect::<Vec<_>>(), [Origin::Mod("tidy".into()), Origin::UserOverride], "never the window's own");
    let [slot, bar] = [labels[0].1, labels[1].1];
    assert!(slot.size.width == px(1200.) && slot.size.height > px(300.), "half of the work slot: {slot:?}");
    assert!(bar.bottom() == px(800.) && bar.size.width == px(1200.), "at the window's bottom edge: {bar:?}");
    // what is no longer drawn has no label
    rig.edit(&[("panels/mine/main.js", ""), ("panels/mine/panel.json", "")]);
    assert_eq!(rig.update(|shell, _, _| shell.origin_labels()).len(), 1);
}

#[test]
fn only_what_the_layout_follows_draws_it_again() {
    let mut rig = Rig::new(&in_slot("own", "work", &panel("this.n = watch((s) => s.views.jobs?.unread);", "text(`own ${this.n.value}`)")), &[]);
    rig.full(json!({ "navigation": { "left_open": false, "left_width": 300, "drawer_width": 1 }, "jobs": { "unread": 1 } }));
    let told = Rc::<std::cell::Cell<u32>>::default();
    let (count, shell) = (told.clone(), rig.shell.clone());
    rig.cx.update(|cx| cx.observe(&shell, move |_, _| count.set(count.get() + 1)).detach());
    let after = |rig: &mut Rig, rev: u64, views: Value| {
        told.set(0);
        rig.delta(rev, views);
        told.get()
    };
    assert_eq!(after(&mut rig, 2, json!({ "jobs": { "unread": 2 } })), 0, "a panel's own");
    assert!(rig.tree("own").contains("own 2"));
    assert_eq!(after(&mut rig, 3, json!({ "navigation": { "left_open": false, "left_width": 300, "drawer_width": 2 } })), 0, "a field nothing follows");
    assert_eq!(after(&mut rig, 4, json!({ "navigation": { "left_open": true, "left_width": 300, "drawer_width": 2 } })), 1);
    assert_eq!(after(&mut rig, 5, json!({ "navigation": { "left_open": true, "left_width": 320, "drawer_width": 2 } })), 1);
    let set = |rig: &mut Rig, ui: Value| {
        told.set(0);
        rig.update(|shell, _, cx| shell.set_ui(serde_json::from_value(ui).unwrap(), cx));
        told.get()
    };
    assert_eq!(set(&mut rig, json!({ "typed": "x" })), 0);
    assert_eq!(set(&mut rig, json!({ "ide_open": true })), 1);
    assert_eq!(set(&mut rig, json!({ "ide_open": true })), 0);
    told.set(0);
    rig.mods(vec![]);
    assert_eq!(told.get(), 1, "the mods that run");
}

#[test]
fn a_page_over_the_window_is_told_of_as_it_comes_and_goes() {
    let mut rig = Rig::new(&[], &[]);
    let told = Rc::<std::cell::Cell<u32>>::default();
    let (count, shell) = (told.clone(), rig.shell.clone());
    rig.cx.update(|cx| cx.observe(&shell, move |_, _| count.set(count.get() + 1)).detach());
    let mut rev = 1;
    let mut open = |rig: &mut Rig, views: Value, ui: Value| {
        rev += 1;
        told.set(0);
        rig.delta(rev, views);
        rig.update(|shell, _, cx| shell.set_ui(serde_json::from_value(ui).unwrap(), cx));
        (rig.update(|shell, _, _| shell.page_open()), told.get())
    };
    let at = |left: &str, focus: &str, home: bool| json!({ "desk": { "left_tab": left, "atlas_open": home }, "navigation": if focus.is_empty() { json!({}) } else { json!({ "focus": focus }) } });
    let nothing = at("sessions", "", false);
    assert!(!open(&mut rig, nothing.clone(), json!({})).0);
    assert_eq!(open(&mut rig, nothing.clone(), json!({})), (false, 0));
    for ui in ["settings_open", "jobs_open", "atlas_open", "plugins_open"] {
        assert_eq!(open(&mut rig, nothing.clone(), json!({ ui: true })), (true, 1), "{ui}");
        assert_eq!(open(&mut rig, nothing.clone(), json!({ ui: false })), (false, 1), "{ui}");
    }
    for (left, focus) in [
        ("jobs", ""),
        ("all_jobs", ""),
        ("services", ""),
        ("plugins", ""),
        ("sessions", "settings:accounts"),
        ("sessions", "settings_tools"),
        ("sessions", "jobs:new"),
        ("files", "atlas:memory"),
        ("files", "atlas"),
        ("files", "usage"),
        ("files", "fleet"),
    ] {
        assert_eq!(open(&mut rig, at(left, focus, false), json!({})), (true, 1), "{left} {focus}");
        assert_eq!(open(&mut rig, nothing.clone(), json!({})), (false, 1), "{left} {focus}");
    }
    for (left, focus) in [("files", ""), ("tools", "palette"), ("sessions", "atlas:chat"), ("docks", "picker:new")] {
        assert_eq!(open(&mut rig, at(left, focus, false), json!({})), (false, 0), "{left} {focus}");
    }
    // Home is Atlas's chat, which is a tab
    assert!(!open(&mut rig, at("sessions", "", true), json!({})).0);
    assert_eq!(open(&mut rig, at("sessions", "atlas:inbox", true), json!({})), (true, 1));
    assert_eq!(open(&mut rig, at("sessions", "atlas:chat", true), json!({})), (false, 1));
}

#[test]
fn the_window_writes_down_how_long_it_takes() {
    let main = panel(
        "this.n = watch((s) => s.views.jobs?.unread); this.ask = () => void command({ type: 'setup.open', open: true }); this.ask(); this.ask();",
        "text(`n ${this.n.value} ${JSON.stringify(deckhand.perfSnapshot())}`)",
    );
    let other = panel("this.on = watch((s) => s.views.jobs?.paused);", "div().w_full().h(20).bg(this.on.value ? '#ff0000' : '#00ff00')");
    let mut rig = Rig::new(&in_slot("own", "work", &main), &[in_slot("theirs", "sidebar", &other), in_slot("bar", "status_bar", &other)].concat());
    assert_eq!(rig.problems(), json!({}));
    let now = |rig: &mut Rig| rig.update(|shell, _, _| shell.perf_snapshot());
    let drawn = |shot: &Value, name: &str| shot["panels"].as_array().unwrap().iter().find(|one| one["name"] == name).map_or(0, |one| one["count"].as_u64().unwrap());

    assert_eq!(now(&mut rig)["frames"]["count"], 0);
    rig.full(json!({ "navigation": { "left_open": true }, "jobs": { "unread": 0 } }));
    let before = now(&mut rig);
    assert!(drawn(&before, "own") > 0 && drawn(&before, "theirs") > 0, "{before}");
    rig.delta(2, json!({ "jobs": { "unread": 1 } }));
    let after = now(&mut rig);
    assert_eq!((drawn(&after, "own"), drawn(&after, "theirs")), (drawn(&before, "own") + 1, drawn(&before, "theirs")), "only the one that was drawn again");
    assert_eq!(after["frames"]["count"], 2);
    assert!(after["frames"]["last_ms"].as_f64() > Some(0.) && after["panels"][1]["last_ms"].as_f64() > Some(0.), "{after}");
    assert_eq!(now(&mut rig), after, "asking draws nothing");
    // GPUI draws a panel whose layout stays without anything around it
    rig.delta(3, json!({ "jobs": { "unread": 1, "paused": true } }));
    let colored = now(&mut rig);
    assert_eq!(["own", "theirs", "bar"].map(|name| drawn(&colored, name) - drawn(&after, name)), [0, 1, 1]);
    // two messages of one turn are one
    rig.update(|shell, _, cx| {
        for rev in [4, 5] {
            shows(shell, json!({ "jobs": { "unread": rev } }), cx);
        }
    });
    assert_eq!(now(&mut rig)["frames"]["count"], 4);

    assert_eq!(after["commands"], json!([]), "nothing is answered yet");
    let ids: Vec<u64> = rig.host.sent.borrow().iter().map(|(id, _)| *id).collect();
    rig.update(|shell, _, _| {
        shell.answered(ids[0]);
        shell.ended(ids[0], End::Ok(json!({}))); // it was asked about first
        shell.ended(ids[1], End::Of(deckhand_session::End::NotRun(deckhand_session::WhyNot::Offline))); // the core never had it
        shell.command_took("window", std::time::Duration::from_millis(57));
        shell.answered(99);
    });
    let commands = now(&mut rig)["commands"].take();
    assert_eq!(commands.as_array().unwrap().len(), 2, "{commands}");
    // Unlike the injected window sample, this one includes real scheduling time.
    let slow = u64::from(commands[0]["last_ms"].as_f64().unwrap() > 50.);
    assert_eq!((&commands[0]["type"], &commands[0]["count"], &commands[0]["slow_count"]), (&json!("setup.open"), &json!(1), &json!(slow)));
    assert_eq!((&commands[1]["type"], &commands[1]["last_ms"], &commands[1]["slow_count"]), (&json!("window"), &json!(57.), &json!(1)));
    // a script gets the same
    let tree = rig.tree("own");
    assert!(tree.contains("n 5") && tree.contains("frames") && tree.contains("slow_count"), "{tree}");
}

#[test]
fn a_mod_does_not_hear_how_long_the_window_takes() {
    let source = panel("try { this.said = JSON.stringify(deckhand.perfSnapshot()); } catch (e) { this.said = String(e); }", "text(this.said)");
    let user = in_slot("mine", "sidebar", &source);
    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &user);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    assert!(rig.pane("tidy", "main").contains("the mod tidy may not see how long the window takes"), "{}", rig.pane("tidy", "main"));
    assert!(rig.tree("mine").contains("frames"), "the user's own may: {}", rig.tree("mine"));
}

#[test]
fn panels_have_the_actions_by_their_words_and_a_mod_has_none() {
    let source = panel("this.said = JSON.stringify(deckhand.ACTIONS);", "text(`has ${this.said}`)");
    let user = in_slot("mine", "sidebar", &source);
    let mut rig = Rig::new(
        &in_slot(
            "own",
            "work",
            &panel(
                "this.said = [deckhand.ACTIONS.length, JSON.stringify(deckhand.ACTIONS[0])].join();",
                "div().child(text(this.said)).child(deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' }))",
            ),
        ),
        &user,
    );
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    let (pane, own) = (rig.pane("tidy", "main"), rig.tree("own"));
    assert!(pane.contains("has []"), "{pane}");
    assert!(own.contains(&format!("{},", deckhand_kit::ACTIONS.len())) && own.contains("Search or run a command") && own.contains("cmd-k"), "{own}");
    assert!(rig.tree("mine").contains("Search or run a command"), "the user's own may take the shipped palette's place");
}

#[test]
fn a_folder_is_chosen_as_the_user_clicks_one_at_a_time() {
    let init = "this.said = []; this.ask = async (when) => { try { this.said.push(`${when} ${await deckhand.pickFolder()}`); } catch (e) { this.said.push(`${when} refused`); } cx.notify(); }; this.ask('init'); cx.timer.after(20, () => this.ask('timer'));";
    let body = "div().id('all').size_full().on_click(() => { this.ask('click'); this.ask('again'); Promise.resolve().then(() => this.ask('later')); }).child(text(this.said.join()))";
    let mut rig = Rig::new(&in_slot("own", "work", &panel(init, body)), &[]);
    rig.cx.advance_clock(std::time::Duration::from_millis(100));
    rig.settle();
    assert_eq!(rig.host.choosers.borrow().len(), 0);
    let answer = |rig: &mut Rig, chosen| {
        rig.press(600., 400.);
        rig.settle();
        let mut open = rig.host.choosers.take();
        assert_eq!(open.len(), 1, "one for the click, and none while it is open");
        open.remove(0)(chosen);
        rig.settle();
        rig.tree("own")
    };
    let tree = answer(&mut rig, Ok(Some("/me/Some folder".into())));
    assert!(["init", "timer", "again", "later"].iter().all(|when| tree.contains(&format!("{when} refused"))), "{tree}");
    assert!(tree.contains("click /me/Some folder"), "{tree}");
    // it was closed without one, and could not open: the next click asks again all the same
    let tree = answer(&mut rig, Ok(None));
    assert!(tree.contains("click null"), "{tree}");
    let tree = answer(&mut rig, Err("no chooser".into()));
    assert!(tree.contains("click refused"), "{tree}");
}

#[test]
fn a_mod_asks_for_no_folder() {
    let init = "this.said = ''; this.ask = async () => { try { this.said = await deckhand.pickFolder(); } catch (e) { this.said = String(e); } cx.notify(); };";
    let source = panel(init, "div().id('all').size_full().on_click(() => void this.ask()).child(text(this.said))");
    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    rig.press(600., 400.);
    rig.settle();
    assert!(rig.pane("tidy", "main").contains("the mod tidy may not ask for a folder"), "{}", rig.pane("tidy", "main"));
    assert_eq!(rig.host.choosers.borrow().len(), 0);
}

#[test]
fn a_secret_is_copied_as_the_user_clicks_and_never_by_a_mod() {
    let init = "this.said = []; this.ask = (when) => { try { deckhand.copySecret(when); this.said.push(`${when} done`); } catch (e) { this.said.push(`${when} ${e}`); } cx.notify(); }; this.ask('init'); cx.timer.after(20, () => this.ask('timer'));";
    let body = "div().id('all').size_full().on_click(() => { this.ask('click'); Promise.resolve().then(() => this.ask('later')); }).child(text(this.said.join()))";
    let source = panel(init, body);
    let clicked = |rig: &mut Rig| {
        rig.cx.advance_clock(std::time::Duration::from_millis(100));
        rig.settle();
        rig.press(600., 400.);
        rig.settle();
        rig.host.secrets.take()
    };
    let mut rig = Rig::new(&in_slot("own", "work", &source), &[]);
    assert_eq!(clicked(&mut rig), ["click"], "{}", rig.tree("own"));
    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    assert_eq!(clicked(&mut rig), [""; 0]);
    assert!(rig.pane("tidy", "main").contains("a mod may not write the clipboard"), "{}", rig.pane("tidy", "main"));
}

/// What is asked of the files comes bit by bit, ends, and is let go of by whoever asked.
#[test]
fn a_panel_looks_something_up_until_it_stops() {
    let init = "this.said = []; this.read = async (on, name) => { for (let got; (got = await on.next()); ) { this.said.push(`${name}${got.n}`); if (got.n === 9) on.stop(); cx.notify(); } this.said.push(`${name} end`); cx.notify(); };
        for (const name of ['a', 'b']) void this.read(deckhand.look({ type: 'search', text: name }), name);
        const never = deckhand.look({ type: 'files' }); never.stop(); void this.read(never, 'c');";
    let mut rig = Rig::new(&in_slot("own", "work", &panel(init, "div().size_full().child(text(this.said.join()))")), &[]);
    rig.settle();
    assert_eq!(rig.problems(), json!({}));
    let looks = std::mem::take(&mut *rig.host.looks.borrow_mut());
    let asked: Vec<&Value> = looks.iter().map(|(request, _)| &request["text"]).collect();
    assert_eq!(asked, ["a", "b"], "what was let go of at once is not asked for");
    let [(_, a), (_, b)] = <[_; 2]>::try_from(looks).unwrap();
    a.try_send(json!({ "n": 1 }).to_string()).unwrap();
    rig.settle();
    a.try_send(json!({ "n": 2 }).to_string()).unwrap();
    drop(a);
    b.try_send(json!({ "n": 9 }).to_string()).unwrap();
    rig.settle();
    assert!(b.is_closed(), "nobody waits any more");
    let tree = rig.tree("own");
    for said in ["c end", "a1", "a2", "a end", "b9", "b end"] {
        assert!(tree.contains(said), "{said}: {tree}");
    }
}

#[test]
fn only_the_windows_own_panels_look_into_files() {
    let init = "this.said = 'nothing'; this.ask = () => { try { deckhand.look({ type: 'files' }); } catch (e) { this.said = String(e); } cx.notify(); };";
    let source = panel(init, "div().id('all').size_full().on_click(() => this.ask()).child(text(this.said))");
    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    rig.press(600., 400.);
    rig.settle();
    assert!(rig.pane("tidy", "main").contains("only Deckhand's own panels"), "{}", rig.pane("tidy", "main"));
    let mut rig = Rig::new(&[], &in_slot("mine", "work", &source));
    rig.press(600., 400.);
    rig.settle();
    assert!(rig.tree("mine").contains("only Deckhand's own panels"), "{}", rig.tree("mine"));
    assert_eq!(rig.host.looks.borrow().len(), 0);
}

/// It writes to the user's files: only the window's own panel may, in the handler of what the user did.
#[test]
fn only_the_users_press_in_the_windows_own_panel_replaces_in_files() {
    let init = "this.said = []; this.ask = () => { for (const does of [() => deckhand.replace({ plan: 1, out: [] }), () => run('undo_replace'), () => run('take_back'), () => run('connect_again'), () => run('restart_session_holder')]) try { does(); this.said.push('asked'); } catch (e) { this.said.push(String(e)); } cx.notify(); }; this.ask(); this.later = async () => { await null; this.ask(); };";
    let source = panel(init, "div().id('all').size_full().on_click(() => { this.ask(); void this.later(); }).child(text(this.said.join()))");
    let done = |rig: &Rig| (rig.host.replaces.borrow().len(), rig.host.ran.borrow().len());

    let mut rig = Rig::new(&in_slot("own", "work", &source), &[]);
    assert_eq!(done(&rig), (0, 0), "it is no press that makes a panel");
    rig.press(600., 400.);
    rig.settle();
    assert_eq!(done(&rig), (1, 4), "the press alone, and not what comes after it: {}", rig.tree("own"));

    let mut rig = Rig::new(&[], &in_slot("mine", "work", &source));
    rig.press(600., 400.);
    rig.settle();
    assert_eq!(done(&rig), (0, 4), "a panel of the user's own may undo, take the view, connect and restart the holder: {}", rig.tree("mine"));

    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    let source = source.replace("import * as ui", "import * as own").replace("watch, command, action, run, setUi, store", "action, run");
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    rig.press(600., 400.);
    rig.settle();
    assert_eq!(done(&rig), (0, 0));
    let said = rig.pane("tidy", "main");
    assert!(said.contains("only Deckhand's own panels replace in files") && said.contains("may not run the window's action `undo_replace`"), "{said}");
}

/// It changes files and reaches the network: the user's own press, in a panel of the window's own, and nothing else.
#[test]
fn git_does_only_what_the_user_pressed_in_the_windows_own_panels() {
    let init = "this.said = []; this.ask = async (when) => { try { const run = deckhand.git({ do: 'push', root: '/r', when }); this.said.push((await run.next()).ok); } catch (e) { this.said.push(`${when}: ${e}`); } cx.notify(); }; this.ask('init'); cx.timer.after(20, () => this.ask('timer'));";
    let body = "div().id('all').size_full().on_click(() => { void this.ask('click'); Promise.resolve().then(() => this.ask('later')); }).child(text(this.said.join()))";
    let source = panel(init, body);
    let asked = |rig: &mut Rig| {
        rig.cx.advance_clock(std::time::Duration::from_millis(100));
        rig.settle();
        rig.press(600., 400.);
        rig.settle();
        std::mem::take(&mut *rig.host.gits.borrow_mut())
    };
    let mut rig = Rig::new(&in_slot("own", "work", &source), &[]);
    let [(request, found)] = <[_; 1]>::try_from(asked(&mut rig)).unwrap();
    assert_eq!(request, json!({ "do": "push", "root": "/r", "when": "click" }));
    found.try_send(json!({ "ok": true }).to_string()).unwrap();
    rig.settle();
    let tree = rig.tree("own");
    assert!(tree.contains("true") && ["init", "timer", "later"].iter().all(|when| tree.contains(&format!("{when}: HostError")) || tree.contains(&format!("{when}: Error"))), "{tree}");

    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    assert!(asked(&mut rig).is_empty() && rig.pane("tidy", "main").contains("only Deckhand's own panels have git do something"), "{}", rig.pane("tidy", "main"));
    let mut rig = Rig::new(&[], &in_slot("mine", "work", &source));
    assert!(asked(&mut rig).is_empty() && rig.tree("mine").contains("only Deckhand's own panels have git do something"), "{}", rig.tree("mine"));
}

#[test]
fn a_panel_copies_files_and_asks_which_they_are_and_a_mod_does_not() {
    let folder = TempDir::new().unwrap();
    let file = folder.path().join("a.txt");
    fs::write(&file, "one").unwrap();
    let file = file.to_str().unwrap();
    let init = format!(
        "this.said = ''; this.ask = async () => {{ try {{ deckhand.copyFiles([{}]); const files = await deckhand.copiedFiles(); const [stamp, none] = await deckhand.fileStamps([...files, '/no/such']); this.said = `${{files}} ${{typeof stamp.file}} ${{stamp.empty}} ${{none}}`; }} catch (e) {{ this.said = String(e); }} cx.notify(); }};",
        json!(file)
    );
    let source = panel(&init, "div().id('all').size_full().on_click(() => void this.ask()).child(text(this.said))");
    let mut rig = Rig::new(&in_slot("own", "work", &source), &[]);
    rig.press(600., 400.);
    rig.settle();
    // (elsewhere it is not told which file one is: `null`)
    let said = format!("{file} {} false null", if cfg!(unix) { "string" } else { "object" });
    assert!(rig.tree("own").contains(&format!("{said:?}")), "{}", rig.tree("own"));

    let mut rig = Rig::new(&in_slot("own", "work", &panel("", "deckhand.ModSlot.new('slot', { mod: 'tidy', pane: 'main' })")), &[]);
    rig.mods(vec![a_mod("tidy", "h", &[("main.js", &source)])]);
    rig.press(600., 400.);
    rig.settle();
    assert!(rig.pane("tidy", "main").contains("the mod tidy may not see or copy files"), "{}", rig.pane("tidy", "main"));
    assert!(rig.host.copied.borrow().is_empty());
}

#[test]
fn a_panel_does_what_is_the_windows_own_only_as_the_user_clicks() {
    let asked = [
        json!({ "type": "review_mod", "id": "tidy" }),
        json!({ "type": "review_remote_panel", "machine": "00000000000000a2", "plugin": "board", "package": "11".repeat(32) }),
        json!({ "type": "set_editor", "autosave": "pause" }),
        json!({ "type": "save_and_rename", "from": "/a", "to": "/b" }),
        json!({ "type": "agent.install", "harness": "claude", "action": "install" }),
    ];
    asked.into_iter().for_each(only_as_the_user_clicks);
}

fn only_as_the_user_clicks(asked: Value) {
    let init = "this.said = []; this.ask = async (when) => { const { end, why } = await command(ASKED); this.said.push(why === 'not_allowed' ? `${when} refused` : when); cx.notify(); }; this.ask('init'); cx.timer.after(20, () => this.ask('timer'));".replace("ASKED", &asked.to_string());
    let body = "div().id('all').size_full().on_click(() => { this.ask('click'); Promise.resolve().then(() => this.ask('later')); }).child(text(this.said.join()))";
    let mut rig = Rig::new(&in_slot("own", "work", &panel(&init, body)), &[]);
    rig.cx.advance_clock(std::time::Duration::from_millis(100));
    rig.settle();
    assert_eq!(rig.sent(), Vec::<Value>::new());
    rig.press(600., 400.);
    rig.settle();
    assert_eq!(rig.sent(), [asked]);
    let tree = rig.tree("own");
    assert!(["init", "timer", "later"].iter().all(|when| tree.contains(&format!("{when} refused"))), "{tree}");
}

/// Each asks for the review under its own name; what was sent, in order.
fn reviews(rig: &Rig) -> Vec<String> {
    rig.sent().iter().map(|command| command["id"].as_str().unwrap().to_string()).collect()
}

const ASK: &str = "this.ask = (id) => { try { command({ type: 'review_mod', id }).catch(() => {}); } catch (e) {} };";

#[test]
fn an_action_a_script_dispatches_is_not_the_users() {
    let init = format!(
        "{ASK} this.focus = cx.focus_handle(); this.focus.focus(); this.who = 'key'; cx.bind_keys([{{ keystroke: 'cmd-j', action: 'review' }}]); this.heard = 0;
        this.by_script = (who) => {{ this.who = who; window.dispatch_action('review'); }}; cx.timer.after(20, () => this.by_script('timer'));"
    );
    let body = "div().id('all').size_full().track_focus(this.focus).on_action('review', (_, cx) => { this.heard += 1; this.ask(this.who); cx.notify(); })
        .on_click(() => { this.ask('click'); this.by_script('in a click'); }).child(text(`heard ${this.heard}`))";
    let mut rig = Rig::new(&[], &in_slot("own", "work", &panel(&init, body)));
    assert_eq!(rig.problems(), json!({}));
    rig.key("cmd-j");
    assert_eq!(reviews(&rig), ["key"], "{}", rig.tree("own"));
    rig.cx.advance_clock(std::time::Duration::from_millis(50));
    rig.settle();
    assert!(rig.tree("own").contains("heard 2"), "{}", rig.tree("own"));
    assert_eq!(reviews(&rig), ["key"]);
    rig.press(600., 400.);
    assert!(rig.tree("own").contains("heard 3"), "{}", rig.tree("own"));
    assert_eq!(reviews(&rig), ["key", "click"]);
}

#[test]
fn a_layer_a_script_closes_is_not_closed_by_the_user() {
    for (how, end) in [("escape", ""), ("close", "this.over.close();"), ("dismiss", "this.over.dismiss();"), ("commit", "this.over.commit();"), ("the one under it", "this.under.close();")] {
        let init = format!(
            "{ASK} this.said = []; this.under = ui.OverlayState.new('modal'); this.over = ui.OverlayState.new('modal'); this.under.open(); this.over.open();
            cx.timer.after(20, (cx) => {{ {end} cx.notify(); }});"
        );
        let body = "ui.Stack.new().size_full().child(text(`said ${this.said}`)).child(ui.FormModal.new(this.under, 'Under'))
            .child(ui.FormModal.new(this.over, 'Over').on_close((_, cx) => { this.said.push('closed'); this.ask('over'); cx.notify(); }))";
        let mut rig = Rig::new(&[], &in_slot("own", "work", &panel(&init, body)));
        assert_eq!(rig.problems(), json!({}), "{how}");
        rig.cx.advance_clock(std::time::Duration::from_millis(50));
        rig.settle();
        if end.is_empty() {
            rig.key("escape");
        }
        assert!(rig.tree("own").contains("said closed"), "{how}: {}", rig.tree("own"));
        assert_eq!(reviews(&rig), if end.is_empty() { vec!["over"] } else { vec![] }, "{how}");
    }
}

#[test]
fn a_mod_gets_no_bundled_only_view_no_diff_and_no_search() {
    use crate::trust::Trust;
    use deckhand_shown::Moved;
    let row = |id: &str, tick| {
        json!({
            "about": { "plugin": id, "package": "a".repeat(64), "name": id, "version": "1", "state": "running", "capabilities": [], "errors": 0 },
            "shown": { "bars": [], "styles": [], "actions": [] }, "data": { "tick": tick }
        })
    };
    let shown = |n| {
        views_of(json!({
            "plugins": { "tidy": row("tidy", n), "other": row("other", n + 1) }, "jobs": { "unread": n },
            "confirmations": { "ask_1": { "ask": "ask_1", "by": { "kind": "script" }, "at": n, "asked": { "kind": "terminal", "question": "Private?" } } },
            "file_tree": { "root": "/w", "checkouts": [], "expanded": [], "hide_ignored": false, "filter": "", "page": 1, "tree": { "rows": [], "pages": 1, "loading": false },
                "changes": [], "loading": false, "outline": [], "diff": { "text": format!("private {n}"), "loading": false },
                "search": { "text": "private", "hits": [], "more": n, "loading": false } }
        }))
    };
    let now = shown(2);
    for moved in [Moved::Whole, Moved::Part(Box::new(shown(1).diff(&now).unwrap()))] {
        let sees = |trust| serde_json::from_str::<Value>(&views::message(&now, &moved, &trust).unwrap()).unwrap();
        assert_eq!(sees(Trust::Mod("tidy".into())), json!({ "plugins": { "tidy": { "data": { "tick": 2 } } } }));
        for trust in [Trust::Bundled, Trust::User] {
            let panel = sees(trust);
            assert!(panel.get("confirmations").is_none());
            assert!(panel.get("file_tree").is_some() && panel.get("jobs").is_some());
        }
    }
}

#[test]
fn the_mods_slice_has_no_sources() {
    let one = a_mod("tidy", "v1", &[("main.js", "private"), ("lib.js", "also private")]);
    assert_eq!(
        views::mods_slice([&one.bundle].into_iter()),
        json!({ "items": [{ "id": "tidy", "hash": one.bundle.package, "caps": ["display"],
        "contributes": { "panes": [{ "id": "main", "title": "tidy", "kind": "panel", "entry": "ui/main.js" }] } }] })
    );
}

#[test]
fn a_jobs_delta_makes_no_messages_for_mods() {
    // The desk no longer builds even a shared redacted message for these panes.
    let before = views_of(json!({ "jobs": { "unread": 1 } }));
    let now = views_of(json!({ "jobs": { "unread": 2 } }));
    let moved = deckhand_shown::Moved::Part(Box::new(before.diff(&now).unwrap()));
    assert!(views::message(&now, &moved, &crate::trust::Trust::Bundled).is_some());
    for id in ["a", "b", "c", "d"] {
        assert!(views::message(&now, &moved, &crate::trust::Trust::Mod(id.into())).is_none(), "{id}");
    }
}

#[test]
fn a_closed_shell_leaves_nothing_behind() {
    let source = panel("this.modal = ui.OverlayState.new('modal'); this.modal.open();", "ui.FormModal.new(this.modal, 'One')");
    let mut rig = Rig::new(&in_slot("own", "work", &source), &[]);
    assert_eq!(rig.problems(), json!({}));
    let overlays = rig.update(|shell, _, _| shell.overlays().downgrade());
    let count = |cx: &App| cx.global::<crate::components::WindowOverlays>().count();
    assert_eq!(rig.cx.update(|cx| count(cx)), 1);
    let Rig { mut cx, window, shell, host: _host, events: _events, defaults: _defaults, user: _user } = rig;
    let weak = shell.downgrade();
    cx.update_window(window, |_, window, _| window.remove_window()).unwrap();
    drop(shell);
    cx.run_until_parked();
    // any update of the app drops what nothing holds
    cx.update(|cx| drop(cx.new(|_| ())));
    assert!(weak.upgrade().is_none() && overlays.upgrade().is_none(), "{} {}", weak.upgrade().is_none(), overlays.upgrade().is_none());
    assert_eq!(cx.update(|cx| count(cx)), 0);
}

/// The shipped panel, with the modules it takes from others.
fn shipped_overlays() -> Vec<(String, String)> {
    let mut files = vec![("panels/overlays/panel.json".into(), fs::read_to_string(format!("{DEFAULTS}/panels/overlays/panel.json")).unwrap())];
    for panel in ["overlays", "work", "modals", "ide", "sidebar", "settings"] {
        for file in fs::read_dir(format!("{DEFAULTS}/panels/{panel}")).unwrap() {
            let path = file.unwrap().path();
            if path.extension().is_some_and(|kind| kind == "js") && (panel == "overlays" || !path.ends_with("main.js")) {
                files.push((format!("panels/{panel}/{}", path.file_name().unwrap().to_str().unwrap()), fs::read_to_string(&path).unwrap()));
            }
        }
    }
    files
}

// What the core says just after a draw runs what the panel left for then, and that is nobody's: no `notify` there draws.
#[test]
fn setup_offers_an_install_whatever_the_core_says_as_it_opens() {
    let then = "store.setState((s) => ({ views: { ...s.views, start: { everywhere: [{ harness: 'claude', name: 'Claude Code', state: 'missing', install: { command: 'install-claude', update: false, runs_here: true } }], projects: [] } } }));";
    let mut rig = Rig::new(&[shipped_overlays(), in_slot("own", "work", &after_a_draw(then)).to_vec()].concat(), &[]);
    rig.full(json!({ "jobs": { "unread": 0 } }));
    assert_eq!(rig.problems(), json!({}));
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("welcome_open".to_string(), true.into())]), cx));
    let install = "Button :label(registered) :size(registered) :loading(";
    assert!(!rig.tree("overlays").contains(install), "{}", rig.tree("overlays"));
    drawn_as_the_core_speaks(&mut rig);
    let tree = rig.tree("overlays");
    assert!(tree.contains(install), "Install, which alone can be busy: {tree}");
}
/// What `views` drew, and then the core says something before what they left for after the draw has run.
fn drawn_as_the_core_speaks(rig: &mut Rig) {
    let shell = rig.shell.clone();
    let open = |shell: &mut Shell, cx: &mut Context<Shell>| shell.set_ui(Map::from_iter([("go".to_string(), true.into())]), cx);
    rig.cx.update_window(rig.window, |_, _, cx| shell.update(cx, open)).unwrap();
    rig.cx
        .update_window(rig.window, |_, window, cx| {
            window.draw(cx).clear(cx);
            shell.update(cx, |shell, cx| shows(shell, json!({ "jobs": { "unread": 1 } }), cx));
        })
        .unwrap();
    rig.settle();
}

/// A panel that is drawn once more when `ui.go` is set, and does `then` after that draw.
fn after_a_draw(then: &str) -> String {
    panel(
        "this.cx = cx; this.go = watch((s) => s.ui.go); this.said = 'nothing';",
        &format!("(() => {{ if (this.go.value && !this.asked) {{ this.asked = true; Promise.resolve().then(async () => {{ {then} }}); }} return text(`${{this.said}}, drawn ${{renders}}`); }})()"),
    )
}

#[test]
fn a_kept_cx_draws_its_own_view_though_nobodys_turn_runs_the_promise() {
    let then = "this.said = 'at once'; this.cx.notify(); await command({ type: 'setup.open', open: true }); this.said = 'answered'; this.cx.notify();";
    let mut rig = Rig::new(&in_slot("own", "work", &after_a_draw(then)), &[]);
    rig.full(json!({ "jobs": { "unread": 0 } }));
    drawn_as_the_core_speaks(&mut rig);
    assert!(rig.tree("own").contains("at once, drawn 3"), "{}", rig.tree("own"));
    let (asked, _) = rig.host.sent.borrow_mut().pop().unwrap();
    rig.update(|shell, _, _| shell.ended(asked, End::Ok(json!({}))));
    assert!(rig.tree("own").contains("answered, drawn 4"), "{}", rig.tree("own"));
    assert_eq!(rig.problems(), json!({}));
}

#[test]
fn panels_of_one_frame_each_draw_themselves() {
    let then = "this.said = 'at once'; this.cx.notify();";
    let files = [in_slot("own", "work", &after_a_draw(then)), in_slot("other", "sidebar", &after_a_draw(then))].concat();
    let mut rig = Rig::new(&files, &[]);
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("go".to_string(), true.into())]), cx));
    for name in ["own", "other"] {
        assert!(rig.tree(name).contains("at once, drawn 3"), "{name}: {}", rig.tree(name));
    }
}

// Else a panel would draw what took its place, or whoever's turn it is.
#[test]
fn the_cx_of_a_panel_that_was_replaced_draws_nothing() {
    let old = panel("globalThis.kept = cx;", "text('old')");
    let other = panel("this.n = 0;", "div().id('all').size_full().on_click(() => globalThis.kept.notify()).child(text(`other drawn ${renders}`))");
    let mut rig = Rig::new(&[], &[in_slot("old", "sidebar", &old), in_slot("own", "work", &other)].concat());
    rig.edit(&[("panels/old/main.js", &panel("", "text(`new drawn ${renders}`)"))]);
    let before = [rig.tree("old"), rig.tree("own")];
    assert!(before[0].contains("new drawn 1") && before[1].contains("other drawn 1"), "{before:?}");
    rig.press(600., 400.);
    rig.settle();
    assert_eq!([rig.tree("old"), rig.tree("own")], before);
    assert_eq!(rig.problems(), json!({}));
}

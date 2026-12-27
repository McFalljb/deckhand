//! The tabs that live in the window, with a core that shows them, asks for them and is lost: what is done for them is worked out by
//! `deckhand_shown::tabs`, which has the histories; this is what comes of it on the wire and on the screen.

use deckhand_kit::KitThemeExt as _;
use deckhand_protocol::frame::{Channel, Frame, Grid, SnapshotFormat};
use deckhand_terminal::{FileLink, LinkTarget, StreamState, TermPalette, TerminalEvent, TerminalView};
use gpui_kit::ClipboardItem;
use gpui_kit::test::TestQueryExt as _;

use super::*;

const SEVEN: &str = "tab_7";

fn id(tab: &str) -> TabId {
    tab.parse().unwrap()
}
fn shell_tab() -> Value {
    json!({ "kind": "shell", "state": "running", "folder": "/w" })
}
fn page_tab(url: &str) -> Value {
    json!({ "kind": "browser", "url": url, "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100 })
}
fn app_tab(state: &str, argv: &[&str]) -> Value {
    json!({ "kind": "app", "state": state, "argv": argv, "folder": "/", "inspected": false })
}
/// These tabs in one pane, and the first in front.
fn views_of(tabs: &[(&str, Value)]) -> Value {
    views_in(&[tabs])
}
/// The same with the tabs of each pane.
fn views_in(panes: &[&[(&str, Value)]]) -> Value {
    let all: Vec<_> = panes.concat();
    let ids: Vec<&str> = all.iter().map(|(id, _)| *id).collect();
    let leaf = |(n, tabs): (usize, &&[(&str, Value)])| {
        let within = (panes.len() > 1).then_some("split_1");
        let mut leaf = json!({ "kind": "pane", "pane": format!("pane_{}", n + 1), "tabs": tabs.iter().map(|(id, _)| *id).collect::<Vec<_>>() });
        tabs.first().inspect(|(id, _)| leaf["active"] = json!(id));
        within.inspect(|split| leaf["within"] = json!(split));
        leaf
    };
    let mut nodes: Vec<Value> = panes.iter().enumerate().map(leaf).collect();
    if panes.len() > 1 {
        nodes.insert(0, json!({ "kind": "split", "split": "split_1", "side_by_side": true, "per_mille": 500 }));
    }
    let mut desk = json!({ "atlas_open": false, "left_tab": "sessions", "session": "ses_1" });
    let mut row = json!({ "tabs": ids });
    ids.first().inspect(|front| (desk["tab"], row["active"]) = (json!(front), json!(front)));
    json!({
        "desk": desk, "sessions": { "ses_1": session("ses_1", row) }, "tabs": all.iter().map(|(id, shows)| (id.to_string(), tab(id, shows.clone()))).collect::<serde_json::Map<_, _>>(),
        "panes": { "ses_1": { "main": { "nodes": nodes, "focused": "pane_1" } } },
    })
}

impl Desk {
    fn tab<T>(&mut self, does: impl FnOnce(&mut Surfaces, &mut gpui_kit::Window, &mut Context<Surfaces>) -> T) -> T {
        let surfaces = self.surfaces.clone();
        let done = self.cx.update_window(self.handle, |_, window, cx| surfaces.update(cx, |s, cx| does(s, window, cx))).unwrap();
        self.cx.run_until_parked();
        done
    }
    fn terminal(&mut self, tab: &str) -> Entity<TerminalView> {
        self.tab(|s, window, cx| s.mount_terminal(id(tab), window, cx))
    }
    /// What the window told the core since the last call, of these.
    fn told_of(&mut self, what: &str) -> Vec<Value> {
        self.settle();
        self.told.extract_if(.., |m| m["type"] == what).collect()
    }
    /// ⌃ and what else is held now, and what was asked of the core for it.
    fn hold(&mut self, keys: &'static str) -> Vec<Value> {
        let modifiers = if keys.is_empty() { Modifiers::default() } else { Keystroke::parse(keys).unwrap().modifiers };
        let event = gpui_kit::PlatformInput::ModifiersChanged(gpui_kit::ModifiersChangedEvent { modifiers, capslock: Default::default() });
        self.cx.update_window(self.handle, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        self.settle()
    }
    fn covered(&mut self) -> bool {
        self.cx.read_entity(&self.surfaces, |s, _| s.is_covered())
    }
    fn walks(&mut self) -> bool {
        self.cx.read_entity(&self.view, |v, _| v.recent.walk().is_some())
    }
    /// The answer to the call that it has to give now.
    fn calls(&mut self, call: u64, what: Value) -> Value {
        self.core.says(json!({ "type": "call", "call": call, "what": what }));
        let mut answers = self.told_of("answer");
        answers.retain(|it| it["call"] == call);
        assert_eq!(answers.len(), 1, "{what} is answered once: {answers:?}");
        answers.remove(0)["answer"].take()
    }
}

fn go(tab: u64) -> Value {
    json!({ "type": "tab.focus", "tab": format!("tab_{tab}") })
}

// ---- which there are ----

// Of another machine's tabs the terminals are here, and nothing else: its pages and programs are in its own window.
#[test]
fn the_views_say_which_tabs_live_here_and_what_shows_them() {
    const AWAY: &str = "@00000000000000aa";
    let mut desk = Desk::new(json!([]));
    desk.views(json!({ "workspaces": workspaces(json!([machine("00000000000000aa", "far", "online")])) }));
    let kinds = [
        ("tab_1", json!({ "kind": "agent", "agent": "agt_1" }), Some(SurfaceKind::Terminal), true),
        ("tab_2", shell_tab(), Some(SurfaceKind::Terminal), true),
        ("tab_3", page_tab("https://a.test"), Some(SurfaceKind::Browser), false),
        ("tab_4", app_tab("exited", &["/bin/false"]), Some(SurfaceKind::App), false),
        ("tab_5", json!({ "kind": "atlas", "page": "inbox" }), None, false),
        ("tab_6", json!({ "kind": "doc", "view": "editor", "path": "/p/a" }), None, false),
    ];
    for away in [false, true] {
        let names: Vec<String> = kinds.iter().map(|(name, ..)| if away { format!("{name}{AWAY}") } else { (*name).into() }).collect();
        desk.views(views_of(&names.iter().zip(&kinds).map(|(name, (_, shows, ..))| (&**name, shows.clone())).collect::<Vec<_>>()));
        for (name, (_, shows, kind, is_terminal)) in names.iter().zip(&kinds) {
            let want = kind.filter(|_| !away || *is_terminal);
            let (is, twice, focus) = desk.tab(|s, window, cx| {
                let view = s.mount_tab(id(name), window, cx);
                assert_eq!(view, s.mount_tab(id(name), window, cx), "{name}: one view");
                (s.kind(id(name)), view.is_some(), s.focus_handle(id(name), cx).is_some())
            });
            assert_eq!((is, twice, focus), (want, want.is_some(), want.is_some()), "{name}: {shows}");
        }
        let why = desk.tab(|s, _, _| ["tab_6", "tab_9"].map(|name| s.why_not(id(name)).to_owned()));
        assert_eq!(why, [if away { "This tab cannot be shown here" } else { NOT_YET }, "This tab cannot be shown here"]);
    }
    desk.views(views_of(&[]));
    assert!(desk.tab(|s, window, cx| s.active_tab().is_none() && s.mount_tab(id("tab_2"), window, cx).is_none() && s.terminal(id("tab_2")).is_none()));
}

// ---- a link that is cut ----

/// What there is to lose: a terminal, a page and a program, and what the core and the window say of them, line by line.
struct Story {
    desk: Desk,
    /// The program writes a line in it for each time that it is started, and signals `ready`.
    runs: PathBuf,
    ready: PathBuf,
    argv: [String; 3],
    /// The core waits for the start that it asked for on this link.
    starts: bool,
}
impl Story {
    const LINES: usize = 11;

    fn new() -> Self {
        let desk = Desk::new(json!([]));
        let runs = desk._dirs[1].path().join("runs");
        let ready = desk._dirs[1].path().join("ready");
        assert!(std::process::Command::new("mkfifo").arg(&ready).status().expect("mkfifo").success());
        let does = format!("echo x >> '{0}'; : > '{1}'; exec sleep 60", runs.display(), ready.display());
        Self { desk, runs, ready, argv: ["/bin/sh".into(), "-c".into(), does], starts: false }
    }
    fn rows(&self, app: &str) -> [(&'static str, Value); 3] {
        [("tab_7", shell_tab()), ("tab_8", app_tab(app, &self.argv.each_ref().map(|it| &**it))), ("tab_9", page_tab("https://a.test"))]
    }
    fn line(&mut self, n: usize) {
        let [terminal, app, page] = self.rows(if n < 6 { "starting" } else { "running" });
        let desk = &mut self.desk;
        match n {
            0 => _ = desk.views(views_of(&[terminal])),
            1 => desk.attaches(SEVEN, "one"),
            2 => _ = desk.views(views_of(&[app, terminal])),
            3 => {
                let command = json!({ "type": "app.open", "session": "ses_1", "app": { "kind": "one_off", "argv": self.argv, "folder": "/" } });
                let answer = desk.calls(1003, json!({ "do": "tab", "tab": "tab_8", "by": { "kind": "user_here" }, "command": command }));
                assert_eq!(answer["end"], "ok", "{answer}");
                assert_eq!(desk.told_of("app.starts"), [json!({ "type": "app.starts", "tab": "tab_8", "attempt": 1 })]);
                self.starts = true;
            }
            4 => {
                desk.core.says(json!({ "type": "app.env", "tab": "tab_8", "attempt": 1, "env": { "PATH": "/usr/bin:/bin" } }));
                desk.settle();
                if std::mem::take(&mut self.starts) {
                    let ready = self.ready.clone();
                    let (tx, rx) = std::sync::mpsc::channel();
                    std::thread::spawn(move || {
                        let _ = std::fs::File::open(ready);
                        let _ = tx.send(());
                    });
                    rx.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("it never started: {:?}", desk.told));
                }
            }
            5 | 6 => _ = desk.views(views_of(&[app, terminal])),
            7 => _ = desk.views(views_of(&[page, app, terminal])),
            // another pane has the app
            8 => _ = desk.views(views_in(&[&[page], &[app, terminal]])),
            9 => _ = desk.views(views_of(&[terminal, app, page])),
            10 => desk.attaches(SEVEN, "two"),
            _ => unreachable!(),
        }
    }
    /// `anew`: the core that comes back was started anew, with the same store.
    fn is_cut(&mut self, anew: bool) {
        let Self { desk, starts, .. } = self;
        desk.core.is_cut(&mut desk.cx);
        desk.core.run += u64::from(anew);
        desk.told.clear();
        desk.core.welcomes(1, &desk.shown);
        *starts = false;
    }
    fn views_of_it(&mut self) -> [Option<gpui_kit::AnyView>; 2] {
        self.desk.tab(|s, window, cx| ["tab_8", "tab_9"].map(|tab| s.mount_tab(id(tab), window, cx)))
    }
}
impl Drop for Story {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.runs); // (which ends the program)
    }
}

impl Desk {
    /// The core answers the terminal's last attach on this link, with this text.
    #[track_caller]
    fn attaches(&mut self, tab: &str, text: &str) {
        self.settle();
        let asked = self.told.iter().rfind(|m| m["type"] == "terminal.attach" && m["tab"] == tab).expect("it is attached").clone();
        let grid = json!({ "cols": 20, "rows": 4, "width": 0, "height": 0 });
        self.core.says(json!({
            "type": "terminal.attached", "tab": tab, "to": { "attach": asked["attach"] }, "channel": 5, "run": text, "output": 0, "input": 0, "refused": 0, "takes": true, "grid": grid
        }));
        self.core.streams(&Frame::Snapshot { channel: Channel::new(5).unwrap(), offset: 0, grid: Grid { cols: 20, rows: 4, width: 0, height: 0 }, format: SnapshotFormat::Vt, bytes: text.as_bytes() });
        self.settle();
        let terminal = self.terminal(tab);
        let shown = self.cx.read_entity(&terminal, |t, _| (t.state(), String::from_utf8(t.terminal().unwrap().unwrapped_text().unwrap()).unwrap()));
        assert!(shown.0 == StreamState::Live && shown.1.contains(text), "{shown:?}");
    }
}

// Between any two lines: what the user has is what was there, nothing is started twice or by itself, and the next core hears of each
// once, and is asked for the terminal. A start that the lost core had asked for is that one's: it is over.
// (By day: before the program is started, as it waits for its environment, and as it runs beside a page.)
#[test]
#[cfg(target_os = "macos")]
fn a_link_cut_between_any_two_lines_loses_no_page_and_starts_no_program_again() {
    is_cut_after([2, 3, 8]);
}
#[test]
#[cfg(target_os = "macos")]
#[ignore = "the same for long: after each line there is"]
fn a_link_cut_after_each_line_loses_no_page_and_starts_no_program_again() {
    is_cut_after(0..Story::LINES);
}
#[cfg(target_os = "macos")]
fn is_cut_after(lines: impl IntoIterator<Item = usize>) {
    let _renderer = gpui_kit::platform::current_headless_renderer(); // the frames' device
    for (cut, anew) in lines.into_iter().flat_map(|cut| [(cut, false), (cut, true)]) {
        let mut story = Story::new();
        for n in 0..Story::LINES {
            story.line(n);
            if n != cut {
                continue;
            }
            let before = story.views_of_it();
            story.is_cut(anew);
            let told = story.desk.told_of("tab.report");
            let of = |kind: &str| told.iter().filter(|m| m["what"]["kind"] == kind).count();
            assert_eq!((of("app"), of("page")), (usize::from(n >= 2), usize::from(n >= 7)), "after {n}: {told:?}");
            assert_eq!(story.views_of_it(), before, "after {n}");
            assert!(story.desk.told_of("app.starts").is_empty(), "after {n}: nothing starts by itself");
            // (one that was on the screen a moment ago is still followed)
            let asked: Vec<Value> = story.desk.told.extract_if(.., |m| m["type"] == "terminal.attach").collect();
            assert_eq!(asked.len(), 1, "after {n}: {asked:?}");
            story.desk.told.extend(asked); // (the next line answers it)
        }
        let ran = std::fs::read_to_string(&story.runs).unwrap_or_default().lines().count();
        assert_eq!(ran, usize::from(cut != 3), "cut after {cut}, anew: {anew}");
        let status = story.desk.tab(|s, window, cx| (s.mount_tab(id("tab_8"), window, cx).is_some(), s.has_tab(id("tab_9"))));
        assert_eq!(status, (true, true), "cut after {cut}");
    }
}

// A row alone starts nothing, whatever it says of the program: not in a window that has just begun either.
#[test]
#[cfg(target_os = "macos")]
fn an_app_that_was_there_shows_that_it_ended_until_the_user_restarts_it() {
    let _renderer = gpui_kit::platform::current_headless_renderer();
    for state in ["starting", "running", "exited", "not_responding"] {
        let mut desk = Desk::new(json!([]));
        let ran = desk._dirs[1].path().join("ran");
        let argv = ["/usr/bin/touch", ran.to_str().unwrap()];
        desk.other_store(views_of(&[("tab_8", app_tab(state, &argv))]));
        let told = desk.told_of("tab.report");
        assert_eq!(told.iter().map(|m| (&m["what"]["tab"], &m["what"]["state"])).collect::<Vec<_>>(), [(&json!("tab_8"), &json!("exited"))], "{state}");
        assert!(desk.told_of("app.starts").is_empty() && !ran.exists());
        let answer = desk.calls(1001, json!({ "do": "tab", "tab": "tab_8", "by": { "kind": "user_here" }, "command": { "type": "app.restart", "tab": "tab_8" } }));
        assert_eq!((&answer["end"], desk.told_of("app.starts").len(), ran.exists()), (&json!("ok"), 1, false), "it waits for its environment");
    }
}

// ---- another store, whose tabs have the same numbers ----

impl Desk {
    /// The link is cut, and the next core has another store, with these views.
    fn other_store(&mut self, views: Value) {
        self.shown = of(self.shown.take(), views);
        self.core.is_cut(&mut self.cx);
        self.told.clear();
        self.core.welcomes(2, &self.shown);
        self.settle();
    }
    fn emits<E: 'static, T: gpui_kit::EventEmitter<E>>(&mut self, of: &Entity<T>, event: E) -> Vec<Value> {
        self.cx.update(|cx| of.update(cx, |_, cx| cx.emit(event)));
        self.settle()
    }
}

// The window's last picture still has the terminal that went, up to the next one. Whenever that lets go of it, the one that has its
// number by then stays attached.
#[test]
fn a_terminal_of_another_store_keeps_its_own_stream() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    desk.attaches(SEVEN, "one");
    desk.other_store(json!({}));
    let said: Vec<Value> = desk.told.iter().filter(|m| m["type"] == "terminal.attach" || m["type"] == "terminal.detach").map(|m| m["type"].clone()).collect();
    assert_eq!(said, ["terminal.attach", "terminal.detach", "terminal.attach"], "the session's own for the one before, that goes, and the new one's");
    desk.attaches(SEVEN, "two");
}

#[test]
fn a_tab_of_another_store_gets_the_keyboard_that_the_one_with_its_number_had() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    assert!(desk.focused(7));
    desk.other_store(json!({}));
    assert!(desk.focused(7));
}

#[test]
fn nothing_late_of_a_terminal_is_for_the_one_that_has_its_number_now() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    let find = |desk: &mut Desk| {
        desk.tab(|s, window, cx| {
            s.find_in_terminal(id(SEVEN), window, cx);
            s.term_find(id(SEVEN)).unwrap().clone()
        })
    };
    let (old, old_find) = (desk.terminal(SEVEN), find(&mut desk));
    desk.other_store(json!({}));
    assert_ne!(desk.terminal(SEVEN), old);
    let new_find = find(&mut desk);
    desk.told.clear();
    let asked = desk.emits(&old, TerminalEvent::OpenLink { link: url("https://a.test"), in_tab: false });
    desk.emits(&old, TerminalEvent::LinkMenu { link: url("https://a.test"), position: Point::default() });
    desk.emits(&old_find, gpui_kit::DismissEvent);
    let left = desk.tab(|s, _, _| (s.link_menu(id(SEVEN)).is_none(), s.term_find(id(SEVEN)) == Some(&new_find)));
    desk.cx.update(|cx| old.update(cx, |t, cx| t.set_visible(true, cx)));
    drop((old, old_find));
    let said = desk.told_of("terminal.detach").len() + desk.told_of("terminal.attach").len();
    assert_eq!((asked, left, said), (vec![], (true, true), 0));
}

// What the user does goes out a moment later: the core that has another tab with that number never hears of it.
#[test]
#[cfg(target_os = "macos")]
fn what_is_asked_for_a_tab_is_never_asked_for_another() {
    let _renderer = gpui_kit::platform::current_headless_renderer();
    for goes in [false, true] {
        let mut desk = Desk::new(json!([]));
        desk.views(views_of(&[("tab_8", app_tab("exited", &["/bin/false"])), ("tab_7", shell_tab())]));
        let (terminal, view) = (desk.terminal(SEVEN), desk.view.clone());
        let restart = desk.cx.update_window(desk.handle, |_, window, _| window.elements().into_iter().find(|e| e.label() == Some("Restart")).expect("its button").bounds().center()).unwrap();
        let shown = desk.shown.clone();
        desk.cx
            .update_window(desk.handle, |_, window, cx| {
                for event in [
                    MouseMoveEvent { position: restart, ..Default::default() }.to_platform_input(),
                    MouseDownEvent { button: MouseButton::Left, position: restart, click_count: 1, ..Default::default() }.to_platform_input(),
                    MouseUpEvent { button: MouseButton::Left, position: restart, click_count: 1, ..Default::default() }.to_platform_input(),
                ] {
                    window.dispatch_event(event, cx);
                }
                terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link: url("https://a.test"), in_tab: true }));
                cx.defer(move |cx| {
                    if goes {
                        view.update(cx, |v, cx| takes(v, shown, cx));
                    }
                });
            })
            .unwrap();
        let mut asked: Vec<String> = desk.settle().iter().map(|it| it["type"].as_str().unwrap().to_owned()).collect();
        asked.retain(|name| name != "view.focus");
        assert_eq!(asked, if goes { vec![] } else { vec!["app.restart", "terminal.open_link"] }, "its store is another one by then: {goes}");
    }
}

// ---- an agent ----

// Its tab is there before its program is: the terminal comes once that runs, and nothing else of the tab moves.
// Also when `terminal.gone` and the agent-ready delta arrive in one batch.
#[test]
fn an_agents_terminal_comes_once_its_program_runs() {
    for separate in [true, false] {
        let mut desk = Desk::new(json!([]));
        desk.views(of(views_of(&[("tab_7", json!({ "kind": "agent", "agent": "agt_1" }))]), json!({ "agents": {} })));
        let asked = desk.told_of("terminal.attach").pop().expect("it is on the screen");
        desk.core.says(json!({ "type": "terminal.gone", "tab": SEVEN, "to": { "attach": asked["attach"] }, "refusal": { "code": "not_found", "message": "There is no terminal in tab_7." } }));
        if separate {
            desk.settle();
            let terminal = desk.terminal(SEVEN);
            assert_eq!(desk.cx.read_entity(&terminal, |t, _| t.state()), StreamState::Closed);
        }
        let row = json!({ "agent": "agt_1", "run": 1, "harness": "pi", "role": "tab_agent", "activity": { "state": "idle" }, "placement": "host", "confinement": "none", "session": "ses_1", "tab": SEVEN });
        desk.shown = of(desk.shown.take(), json!({ "agents": { "agt_1": row } }));
        desk.core.shows(&desk.shown);
        desk.settle();
        desk.attaches(SEVEN, "hello");
    }
}

#[test]
fn plugin_and_doc_goto_follow_ups_from_a_terminal_never_cross_stores() {
    let package = "ab".repeat(32);
    let adds = json!({ "actions": [], "events": [], "panes": [], "link_handlers": [{ "id": "open", "pattern": r"https://plug\.test/.*", "action": "open" }], "services": [] });
    let about = json!({ "plugin": "links", "name": "links", "version": "1", "state": "running", "package": package, "capabilities": [], "errors": 0, "adds": adds });
    let plugins = json!({ "links": { "about": about, "shown": { "bars": [], "styles": [], "actions": [] }, "data": {} } });
    for goes in [false, true] {
        let mut desk = Desk::new(json!([]));
        desk.views(of(views_of(&[("tab_7", shell_tab())]), json!({ "plugins": plugins })));
        let (terminal, view, shown) = (desk.terminal(SEVEN), desk.view.clone(), desk.shown.clone());
        // Queued plugin.action from terminal link click
        desk.cx
            .update_window(desk.handle, |_, _, cx| {
                terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link: url("https://plug.test/1"), in_tab: false }));
                cx.defer(move |cx| {
                    if goes {
                        view.update(cx, |v, cx| takes(v, shown, cx));
                    }
                });
            })
            .unwrap();
        let asked: Vec<String> = desk.settle().into_iter().map(|it| it["type"].as_str().unwrap().to_owned()).collect();
        assert_eq!(asked, if goes { vec![] } else { vec!["plugin.action"] }, "plugin.action across store switch: {goes}");

        // Queued follow-up doc.goto after file.show reply
        let mut desk = Desk::new(json!([]));
        desk.views(views_of(&[("tab_7", shell_tab())]));
        let (terminal, view, shown) = (desk.terminal(SEVEN), desk.view.clone(), desk.shown.clone());
        desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link: file(Some(4), Some(9)), in_tab: false })));
        let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
        let reply = json!({ "tab": "tab_21", "session": "ses_1", "path": "/p/x.rs", "shown_as": "editor", "already_open": false });
        let req_id: deckhand_protocol::id::RequestId = serde_json::from_value(asked["id"].clone()).unwrap();
        let deckhand_protocol::message::Final::Ok(reply) = serde_json::from_value(json!({ "end": "ok", "reply": reply })).unwrap() else { unreachable!() };
        let end = deckhand_session::End::Done { reply: reply.reply, texts: vec![] };
        desk.cx
            .update_window(desk.handle, |_, _, cx| {
                view.update(cx, |v, cx| v.has_ended(req_id, end, cx));
                cx.defer(move |cx| {
                    if goes {
                        view.update(cx, |v, cx| takes(v, shown, cx));
                    }
                });
            })
            .unwrap();
        let asked: Vec<String> = desk.settle().into_iter().map(|it| it["type"].as_str().unwrap().to_owned()).collect();
        assert_eq!(asked, if goes { vec![] } else { vec!["doc.goto"] }, "doc.goto across store switch: {goes}");
    }
}

#[test]
fn what_is_too_much_to_type_at_once_is_said() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    desk.attaches(SEVEN, "one");
    let (terminal, before) = (desk.terminal(SEVEN), desk.toasts());
    for (bytes, said) in [(1, 0), ((8 << 20) + 1, 1)] {
        desk.cx.update(|cx| terminal.update(cx, |t, cx| t.input(&vec![b'x'; bytes], cx)));
        desk.settle();
        assert_eq!(desk.toasts(), before + said, "{bytes} bytes");
    }
}

// ---- what the core asks for ----

// Each has its one answer: also what is asked of a tab that went meanwhile, of one that isn't the kind, and by a tab with its id in
// another store.
#[test]
fn what_is_asked_of_a_tab_is_answered_once_and_a_late_call_goes_nowhere() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab()), ("tab_8", page_tab("https://a.test")), ("tab_9", app_tab("exited", &["/bin/false"]))]));
    let of = |tab: &str, command: Value| json!({ "do": "tab", "tab": tab, "by": { "kind": "user_here" }, "command": command });
    let mut call = 1000;
    let mut code = |desk: &mut Desk, what: Value| {
        call += 1;
        let answer = desk.calls(call, what);
        if answer["end"] == "ok" { "ok".to_owned() } else { answer["refusal"]["code"].as_str().unwrap().to_owned() }
    };
    let input = |tab: &str| json!({ "type": "app.call", "tab": tab, "method": "x" });
    for (what, want) in [
        (of("tab_9", input("tab_9")), "app_not_responding"),
        (of("tab_99", input("tab_99")), "gone"),
        (of("tab_99", json!({ "type": "browser.reload", "tab": "tab_99" })), "gone"),
        (of("tab_6", json!({ "type": "doc.keep", "doc": "doc_1" })), "unsupported"),
        (json!({ "do": "copy_selection", "tab": "tab_7" }), "not_found"),
        (json!({ "do": "copy_selection", "tab": "tab_99" }), "not_found"),
    ] {
        assert_eq!(code(&mut desk, what.clone()), want, "{what}");
    }
    // the store is another: its tab 8 is a page the window has never seen
    let page = |desk: &mut Desk| desk.tab(|s, window, cx| s.mount_tab(id("tab_8"), window, cx).unwrap());
    let before = page(&mut desk);
    desk.core.is_cut(&mut desk.cx);
    desk.core.welcomes(2, &desk.shown);
    desk.settle();
    assert_ne!(page(&mut desk), before);
}

#[test]
fn the_core_has_what_is_selected_in_a_terminal_copied() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    desk.attaches(SEVEN, "word");
    draw(&mut desk.cx, desk.handle);
    let position = Point { x: px(30.), y: px(12.) };
    for event in [
        MouseMoveEvent { position, ..Default::default() }.to_platform_input(),
        MouseDownEvent { button: MouseButton::Left, position, click_count: 2, ..Default::default() }.to_platform_input(),
        MouseUpEvent { button: MouseButton::Left, position, click_count: 2, ..Default::default() }.to_platform_input(),
    ] {
        desk.cx.update_window(desk.handle, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
    }
    let answer = desk.calls(1001, json!({ "do": "copy_selection", "tab": SEVEN }));
    assert_eq!((&answer["end"], desk.cx.update(|cx| cx.read_from_clipboard()).and_then(|it| it.text()).as_deref()), (&json!("ok"), Some("word")), "{answer}");
}

// ---- the panes ----

// A tab that moves is on the screen all the time, though its old place goes: a terminal isn't attached anew. What nobody sees isn't.
#[test]
fn a_tab_that_moves_to_another_pane_stays_as_it_is() {
    let places = "div().flex().size_full().when(!this.two.value, (el) => el.child(div().w_1_2().h_full().child(deckhand.Surface.new('one', { kind: 'terminal', tab: 'tab_7' })))).when(this.two.value, (el) => el.child(div().w_1_2().h_full().child(deckhand.Surface.new('two', { kind: 'terminal', tab: 'tab_7' }))))";
    let user = tempfile::tempdir().unwrap();
    fixture_view(user.path(), "panes", "work", "this.two = deckhand.watch((s) => s.ui.two ?? false);", places);
    let mut desk = Desk::open(json!([]), defaults_with(|_| false).path(), user, WINDOW_MIN);
    let attaches = |desk: &mut Desk| (desk.told_of("terminal.attach").len(), desk.told_of("terminal.detach").len());
    attaches(&mut desk);
    desk.views(views_of(&[("tab_7", shell_tab())]));
    let terminal = desk.terminal(SEVEN);
    assert_eq!(attaches(&mut desk), (1, 0));
    for two in [true, false] {
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("two", two.into(), cx)));
        assert_eq!((attaches(&mut desk), desk.terminal(SEVEN) == terminal), ((0, 0), true), "in pane {}", if two { 2 } else { 1 });
        assert!(desk.tab(|s, _, _| s.is_seen(id(SEVEN))));
    }
    // a hidden window shows nothing, and a tab that goes takes its terminal with it
    desk.cx.simulate_window_visibility_change(desk.handle, WindowVisibility::Hidden);
    desk.settle();
    assert!(!desk.tab(|s, _, _| s.is_seen(id(SEVEN))));
    desk.cx.simulate_window_visibility_change(desk.handle, WindowVisibility::Visible);
    attaches(&mut desk);
    desk.views(views_of(&[]));
    assert_eq!(attaches(&mut desk), (0, 1), "at once, whoever still has its view");
    drop(terminal);
    assert_eq!(attaches(&mut desk), (0, 0), "and once");
}

#[test]
fn a_pane_without_the_keyboard_is_dimmed_when_the_user_wants_it() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_in(&[&[("tab_7", shell_tab()), ("tab_8", shell_tab())], &[("tab_9", shell_tab())]]));
    for on in [true, false] {
        desk.views(json!({ "settings": settings(json!([{ "name": "dim_panes", "value": on }])) }));
        let dimmed = desk.tab(|s, _, _| ["tab_7", "tab_8", "tab_9", "tab_99"].map(|tab| s.is_dimmed(id(tab))));
        assert_eq!(dimmed, [false, false, on, false], "never what shares the pane that has it");
    }
}

#[test]
fn terminals_that_are_open_follow_every_change_of_the_look() {
    use deckhand_kit::{DeckhandTheme, apply_theme, set_preferences};
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab()), ("tab_8", shell_tab())]));
    let open = desk.terminal(SEVEN);
    let on_screen = |cx: &App, terminal: &Entity<TerminalView>| {
        let options = terminal.read(cx).options();
        let kit = cx.kit();
        assert_eq!(options.palette, TermPalette::of(kit.palette()));
        assert_eq!((&options.font.family, f32::from(options.font.size)), (&kit.typography().mono_family, kit.typography().mono));
        (options.palette.clone(), f32::from(options.font.size))
    };
    let mut after = |change: &dyn Fn(&mut App)| {
        desk.tab(|_, _, cx| change(cx));
        desk.cx.update(|cx| on_screen(cx, &open))
    };
    after(&|cx| apply_theme("warm", ThemeAppearance::Dark, cx));
    assert!(after(&|cx| apply_theme("warm", ThemeAppearance::Light, cx)).0.is_light());
    assert_eq!(after(&|cx| set_preferences(|p| p.code_size = 20.0, cx)).1, 20.0);
    // the user edits the look on screen: it has the same name and appearance
    let edited = after(&|cx| {
        let mut theme = DeckhandTheme::clone(&cx.kit().theme);
        theme.light.terminal.bg = theme.light.terminal.ansi[15];
        theme.light.terminal.ansi[1] = theme.light.terminal.ansi[2];
        cx.global_mut::<ActiveTheme>().theme = Arc::new(theme);
    });
    assert_eq!(edited.0.ansi[1], edited.0.ansi[2]);
    let later = desk.terminal("tab_8");
    assert_eq!(desk.cx.update(|cx| on_screen(cx, &later)), edited, "one that opens later");
}

// ---- what is clicked ----

fn url(url: &str) -> LinkTarget {
    LinkTarget::Url(url.into())
}
fn file(line: Option<u32>, column: Option<u32>) -> LinkTarget {
    LinkTarget::File(FileLink { path: "/p/x.rs".into(), line, column, anchor: None })
}
fn open(url: &str, outside: bool) -> Value {
    json!({ "type": "terminal.open_link", "tab": SEVEN, "url": url, "outside": outside })
}
impl Desk {
    fn clicks(&mut self, link: LinkTarget, in_tab: bool) -> Vec<Value> {
        let terminal = self.terminal(SEVEN);
        self.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link, in_tab })));
        self.settle()
    }
}

// `file.show` has no column, so the window goes there once it knows the tab.
#[test]
fn a_clicked_link_of_a_terminal_goes_to_the_core() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    assert_eq!(desk.clicks(url("https://a.test"), false), [open("https://a.test", true)]);
    assert_eq!(desk.clicks(url("https://a.test"), true), [open("https://a.test", false)]);
    let show = |line: Value| of(json!({ "type": "file.show", "path": "/p/x.rs", "session": "ses_1" }), line);
    assert_eq!(desk.clicks(file(None, None), false), [show(json!({}))]);
    for (column, then) in [(Some(9), vec![json!({ "type": "doc.goto", "tab": "tab_21", "line": 4, "column": 9 })]), (None, vec![])] {
        let terminal = desk.terminal(SEVEN);
        desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link: file(Some(4), column), in_tab: false })));
        let asked = desk.hears().into_iter().find(|m| m["type"] == "command").unwrap();
        assert_eq!(asked["command"], show(json!({ "line": 4 })));
        desk.core.ends(&asked, json!({ "end": "ok", "reply": { "tab": "tab_21", "session": "ses_1", "path": "/p/x.rs", "shown_as": "editor", "already_open": false } }));
        assert_eq!(desk.settle(), then);
    }
    let before = desk.toasts();
    assert!(desk.clicks(url("https://a.test/\u{7}"), false).is_empty());
    assert_eq!(desk.toasts(), before + 1, "and why is said");
}

#[test]
fn a_link_has_a_menu() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    let terminal = desk.terminal(SEVEN);
    let show = json!({ "type": "file.show", "path": "/p/x.rs", "line": 4, "session": "ses_1" });
    // which of its items is chosen: what is sent, or copied
    for (link, item, sent, copied) in [
        (url("https://a.test/x"), 1, Some(open("https://a.test/x", true)), None),
        (url("https://a.test/x"), 2, Some(open("https://a.test/x", false)), None),
        (url("https://a.test/x"), 3, None, Some("https://a.test/x")),
        (file(Some(4), None), 1, Some(show), None),
        (file(Some(4), None), 2, Some(json!({ "type": "file.reveal_outside", "path": "/p/x.rs" })), None),
        (file(Some(4), None), 3, None, Some("/p/x.rs")),
    ] {
        desk.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
        desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::LinkMenu { link: link.clone(), position: Point::default() })));
        desk.settle();
        assert!(desk.tab(|s, _, _| s.link_menu(id(SEVEN)).is_some()), "it is open");
        (0..item).for_each(|_| _ = desk.press("down"));
        let asked = desk.press("enter");
        assert!(desk.tab(|s, _, _| s.link_menu(id(SEVEN)).is_none()) && desk.focused(7), "it closed, and the terminal has the keyboard");
        let clip = desk.cx.update(|cx| cx.read_from_clipboard()).and_then(|c| c.text()).filter(|text| !text.is_empty());
        assert_eq!((asked, clip.as_deref()), (sent.into_iter().collect(), copied), "{link:?} {item}");
    }
}

// The first handler that a link matches has it, of a plugin that runs here; else it opens as ever.
#[test]
fn a_link_goes_to_the_plugin_that_is_for_it() {
    let mut desk = Desk::new(json!([]));
    desk.views(views_of(&[("tab_7", shell_tab())]));
    let opened = Rc::<RefCell<Vec<Value>>>::default();
    let heard = opened.clone();
    let surfaces = desk.surfaces.clone();
    desk.cx.update(|cx| {
        cx.subscribe(&surfaces, move |_, event, _| {
            if let SurfacesEvent::OpenPluginPane { plugin, pane, session } = event {
                heard.borrow_mut().push(json!([plugin, pane, session]));
            }
        })
        .detach();
    });
    let package = "ab".repeat(32);
    let plugin = |id: &str, state: &str, handlers: Value| {
        let adds = json!({ "actions": [], "events": [], "panes": [{ "id": "log", "title": "Log", "kind": "panel" }], "link_handlers": handlers, "services": [] });
        let about = json!({ "plugin": id, "name": id, "version": "1", "state": state, "package": package, "capabilities": [], "errors": 0, "adds": adds });
        (id.to_owned(), json!({ "about": about, "shown": { "bars": [], "styles": [], "actions": [] }, "data": {} }))
    };
    let bad = json!([{ "id": "a", "pattern": "(", "action": "x" }, { "id": "b", "pattern": r"(\w{100}){100}", "action": "x" }, { "id": "d", "pattern": "test", "pane": "gone" }, { "id": "e", "pattern": "test" }]);
    let all = |state: &str| {
        let tidy = json!([{ "id": "pr", "pattern": r"^https://git\.test/pull/\d+$", "action": "fetch" }, { "id": "all", "pattern": "git.test", "action": "", "pane": "log" }]);
        let of_all = [plugin("bad", "running", bad.clone()), plugin("early", "waiting_for_review", json!([{ "id": "x", "pattern": "git", "action": "never" }])), plugin("tidy", state, tidy)];
        json!({ "plugins": Value::Object(of_all.into_iter().chain([plugin("zlate", state, json!([{ "id": "pr", "pattern": "pull", "action": "never" }]))]).collect()) })
    };
    desk.views(all("running"));
    let action = json!({ "type": "plugin.action", "plugin": "tidy", "package": package, "action": "fetch", "session": "ses_1" });
    let [pull, log, other] = ["https://git.test/pull/12", "https://git.test/log", "https://a.test/"];
    assert_eq!((desk.clicks(url(pull), false), opened.take()), (vec![action], vec![]));
    assert_eq!((desk.clicks(url(log), false), opened.take()), (vec![], vec![json!(["tidy", "log", "ses_1"])]));
    assert_eq!((desk.clicks(url(other), false), opened.take()), (vec![open(other, true)], vec![]), "none is for it, nor any that can't be read");
    desk.views(all("disabled"));
    assert_eq!(desk.clicks(url(pull), false), [open(pull, true)], "they don't run any more");
}

// ---- tabs that come back ----

#[test]
fn the_last_tab_the_user_closed_comes_back() {
    let (one, two, others) = (("tab_7", page_tab("https://a.test/x")), ("tab_8", json!({ "kind": "agent", "agent": "agt_1" })), ("tab_9", shell_tab()));
    let mut desk = Desk::new(json!([]));
    let agent = json!({
        "agent": "agt_1", "run": 1, "harness": "codex", "role": "tab_agent", "activity": { "state": "idle" }, "placement": "host", "confinement": "none", "session": "ses_1", "tab": "tab_8", "conversation": "conv_0123"
    });
    desk.shown["agents"] = json!({ "agt_1": agent });
    let shows = |desk: &mut Desk, tabs: &[&(&str, Value)]| drop(desk.views(views_of(&tabs.iter().map(|it| (*it).clone()).collect::<Vec<_>>())));
    let can = |desk: &mut Desk| desk.enabled(&["reopen_closed_tab"])[0];
    let closes = |desk: &mut Desk, tab: &str, by: Origin| {
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.asks(commands::command(json!({ "type": "tab.close", "tab": tab })), by, After::Nothing, cx)));
        desk.settle();
    };
    shows(&mut desk, &[&one, &two, &others]);
    assert!(!can(&mut desk));
    assert_eq!(desk.run("close_tab"), [json!({ "type": "tab.close", "tab": "tab_7" })]);
    assert!(!can(&mut desk), "it is there yet");
    shows(&mut desk, &[&two, &others]);
    assert!(can(&mut desk));
    // by a panel's ×, and not by a plugin
    closes(&mut desk, "tab_8", Origin::Bundled);
    closes(&mut desk, "tab_9", Origin::Mod("m".into()));
    shows(&mut desk, &[]);
    let back = json!({ "type": "agent.resume", "what": { "kind": "conversation", "conversation": "conv_0123", "session": "ses_1" }, "size": "not_laid_out" });
    assert_eq!(desk.press("shift-cmd-t"), [back]);
    assert_eq!(desk.run("reopen_closed_tab"), [json!({ "type": "browser.open", "url": "https://a.test/x", "session": "ses_1" })]);
    assert!(!can(&mut desk));
    // what ran in a terminal is gone, which is said
    shows(&mut desk, &[&others]);
    closes(&mut desk, "tab_9", Origin::Bundled);
    shows(&mut desk, &[]);
    let before = desk.toasts();
    assert_eq!(desk.run("reopen_closed_tab"), [json!({ "type": "shell.open", "session": "ses_1", "folder": "/w", "size": "not_laid_out" })]);
    assert_eq!(desk.toasts(), before + 1);
    // files, each as it was shown
    for (kind, back) in [
        (json!({ "kind": "doc", "view": "editor", "path": "/w/a.rs" }), json!({ "type": "file.open", "path": "/w/a.rs", "session": "ses_1" })),
        (json!({ "kind": "doc", "view": "page", "path": "/w/a.md" }), json!({ "type": "doc.open_markdown", "path": "/w/a.md", "session": "ses_1" })),
        (json!({ "kind": "changes", "root": "/w" }), json!({ "type": "changes.open", "path": "/w", "session": "ses_1" })),
    ] {
        shows(&mut desk, &[&("tab_9", kind)]);
        closes(&mut desk, "tab_9", Origin::Bundled);
        shows(&mut desk, &[]);
        assert_eq!(desk.run("reopen_closed_tab"), [back]);
    }
    // a close that wasn't done after all: another's close later isn't theirs
    shows(&mut desk, &[&one]);
    desk.runs("close_tab");
    let asked = desk.hears().into_iter().find(|m| m["command"]["type"] == "tab.close").unwrap();
    desk.core.ends(&asked, json!({ "end": "refused", "refusal": { "code": "declined", "message": "No." } }));
    desk.settle();
    shows(&mut desk, &[]);
    assert!(!can(&mut desk));
}

/// With the keyboard in each kind of tab: nothing is asked of the core until ⌃ is let go of, and then only
/// for the tab used before this one. The list is there once ⌃ was held for a moment.
#[test]
fn ctrl_tab_goes_to_the_tab_used_last_wherever_the_keyboard_is() {
    let all =
        [json!([7, "editor_tab", { "path": FILE }]), json!([8, "shell_tab", {}]), json!([9, "browser_tab", { "url": "https://a.test" }]), json!([10, "app_tab", {}]), json!([11, "shell_tab", {}])];
    // (the core has them in this order, and the first has the keyboard)
    let front = |id: u64| Value::Array(all.iter().filter(|tab| tab[0] == id).chain(all.iter().filter(|tab| tab[0] != id)).cloned().collect());
    let name = |id: u64| json!(format!("tab_{id}"));
    let none: [Value; 0] = [];
    let mut desk = Desk::new(front(10));
    for (before, id) in [(10, 9), (9, 8), (8, 7), (7, 10)] {
        desk.tabs(front(id));
        assert!(desk.focused(id), "{id}");
        // quick: no list
        desk.hold("ctrl-a");
        assert_eq!(desk.press("ctrl-tab"), none, "{id}: nothing is chosen yet");
        assert_eq!(desk.ui("tab_switcher"), Value::Null);
        assert_eq!(desk.hold(""), [go(before)], "{id}");
        // held, there and back; a tab nobody looked at is last
        desk.press("ctrl-tab");
        desk.cx.advance_clock(HOLD);
        desk.settle();
        let list = desk.ui("tab_switcher");
        assert_eq!((&list["at"], &list["tabs"][0], &list["tabs"][1], &list["tabs"][4]), (&json!(1), &name(id), &name(before), &name(11)));
        desk.press("ctrl-tab");
        assert_eq!((desk.ui("tab_switcher")["at"].clone(), desk.hold("ctrl-shift-a")), (json!(2), vec![]));
        desk.press("ctrl-shift-tab");
        assert_eq!(desk.ui("tab_switcher")["at"], 1);
        // another key is nobody's (⌃J joins lines in the editor), and Esc leaves it as it was
        assert_eq!(desk.press("ctrl-j"), none);
        assert_eq!(desk.press("ctrl-alt-cmd-a"), none); // (a menu's own)
        desk.press("ctrl-escape");
        assert_eq!((desk.ui("tab_switcher"), desk.hold("")), (Value::Null, vec![]), "{id}");
        assert!(id == 8 || desk.press("ctrl-j").iter().any(|asked| asked["type"] == "doc_edit") == (id == 7), "{id}: the editor has its keys again");
    }
    // all the way around is no change
    (0..5).for_each(|_| drop(desk.press("ctrl-tab")));
    assert_eq!(desk.hold(""), none);
    // from the menu and the palette it is one step
    assert_eq!(desk.run("recent_tab"), [go(7)]);
}

#[test]
fn ctrl_tab_has_no_part_in_what_the_user_does_not_see() {
    let (one, two, three) = (json!([7, "shell_tab", {}]), json!([8, "shell_tab", {}]), json!([9, "shell_tab", {}]));
    let mut desk = Desk::with_panels(json!([one]), "{}");
    assert_eq!((desk.enabled(&["recent_tab"]), desk.press("ctrl-tab"), desk.hold("")), (vec![false], vec![], vec![]), "it is alone");
    desk.tabs(json!([two, one]));
    // the window isn't in front: a tab the core brings there wasn't looked at
    let other = desk.cx.open_window(size(px(100.), px(100.)), |_, cx| cx.new(|_| gpui_kit::Empty)).unwrap();
    desk.cx.update_window(other.into(), |_, window, _| window.activate_window()).unwrap();
    desk.cx.run_until_parked();
    assert!(!desk.cx.update_window(desk.handle, |_, window, _| window.is_window_active()).unwrap());
    desk.tabs(json!([two, one, three])); // and one that opens behind it
    desk.tabs(json!([one, two, three]));
    desk.cx.update_window(desk.handle, |_, window, _| window.activate_window()).unwrap();
    desk.settle();
    assert_eq!((desk.enabled(&["recent_tab"]), desk.press("ctrl-tab"), desk.hold("")), (vec![true], vec![], vec![go(8)]));
    desk.tabs(json!([two, one, three]));
    // the tab it is at closes meanwhile
    desk.press("ctrl-tab");
    desk.tabs(json!([two, three]));
    assert_eq!(desk.hold(""), [go(9)]);
    // nothing goes on behind a dialog
    desk.run("edit_ui");
    assert!(desk.covered());
    desk.blur(); // (the dialog has the keyboard, not the terminal, where the shortcut is nothing)
    assert_eq!((desk.press("ctrl-tab"), desk.hold("")), (vec![], vec![]));
    desk.run("edit_ui");
    assert!(!desk.covered());
    // a prompt comes over it: the walk is over, and the keys are the prompt's
    desk.press("ctrl-tab");
    assert!(desk.walks());
    desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.ask_about_core(CoreQuestion::KeepsStopping { crashes: 0 }, cx)));
    desk.settle();
    assert_eq!((desk.press("ctrl-tab"), desk.hold(""), desk.walks()), (vec![], vec![], false));
}

/// The user's own key for it is the switcher's alone, and with ⇧ whose it was before.
#[test]
fn a_key_the_user_gave_the_switcher_is_nobody_elses() {
    let tabs = json!([[7, "editor_tab", { "path": FILE }], [8, "shell_tab", {}]]);
    let edits = |asked: &[Value]| asked.iter().filter(|asked| asked["type"] == "doc_edit").count();
    // in an editor ⌥↑ moves a line, and ⌥⇧↑ copies it
    let mut desk = Desk::made(tabs.clone(), r#"{"recent_tab": "alt-down"}"#, TERMINAL);
    assert!(desk.focused(7));
    assert_eq!(edits(&desk.press("alt-down")), 0);
    assert_eq!(desk.hold(""), [go(8)]);
    assert_eq!((edits(&desk.press("alt-shift-down")), desk.walks()), (1, false));
    // (also when there is no other tab)
    desk.tabs(json!([tabs[0]]));
    assert_eq!((edits(&desk.press("alt-down")), desk.hold("")), (0, vec![]));

    // a menu's: ⇧⌘E is the files
    let mut desk = Desk::made(tabs.clone(), r#"{"recent_tab": "cmd-e"}"#, TERMINAL);
    let asks = |desk: &mut Desk| desk.cx.read_entity(&desk.view, |v, _| v.explorer_asks);
    let before = asks(&mut desk);
    desk.press("shift-cmd-e");
    assert!(asks(&mut desk) > before && !desk.walks());
    desk.press("cmd-e");
    assert_eq!(desk.hold(""), [go(8)]);

    // the first key of two is taken as well, and then the second
    let mut desk = Desk::made(tabs, r#"{"recent_tab": "ctrl-alt-j", "show_files": "ctrl-alt-shift-j ctrl-e"}"#, TERMINAL);
    let before = asks(&mut desk);
    desk.press("ctrl-alt-shift-j");
    assert!(asks(&mut desk) == before && !desk.walks());
    desk.press("ctrl-e");
    assert!(asks(&mut desk) > before);
    desk.press("ctrl-alt-j");
    assert_eq!(desk.hold(""), [go(8)]);
}

#[test]
fn no_way_to_the_last_tab_leads_behind_a_dialog() {
    let mut desk = Desk::with_panels(json!([[7, "editor_tab", { "path": FILE }], [8, "shell_tab", {}]]), r#"{"recent_tab": "f6"}"#);
    assert_eq!(desk.press("f6"), [go(8)]);
    desk.run("edit_ui");
    desk.blur(); // (the dialog has the keyboard)
    assert_eq!((desk.press("f6"), desk.run("recent_tab"), desk.enabled(&["recent_tab"])), (vec![], vec![], vec![false]));
    assert!(!desk.focused(7), "the file does not take it");
    desk.run("edit_ui");
    assert_eq!(desk.run("recent_tab"), [go(8)]);
}

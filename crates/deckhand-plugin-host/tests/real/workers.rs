//! What a worker hears, what it may, and what the core is told of it.

use std::{process::Command, thread, time::Duration};

use serde_json::{Value, json};

use crate::rig::{Core, Host, TOKEN, done, later, worker};

fn actions(ids: &[&str]) -> Value {
    json!({ "actions": ids.iter().map(|id| json!({ "id": id, "title": id })).collect::<Vec<_>>() })
}
fn within(ms: u64, mut more: Value) -> Value {
    more["budget"] = json!({ "memory_bytes": 16 << 20, "steps": 1_u64 << 50, "time_ms": ms });
    more
}
fn well() -> Value {
    json!({ "how": "well" })
}
/// The error that was reported, of a run of this kind.
#[track_caller]
fn failed(report: &Value, during: &str) -> String {
    assert_eq!((&report["how"], &report["during"]), (&json!("failed"), &json!(during)), "{report}");
    report["error"].as_str().unwrap().into()
}

#[test]
fn it_hears_what_its_manifest_names_and_does_its_actions() {
    let mut core = Core::new(&["read_state", "display"]);
    core.plans("plugin.register_action", done(json!({})));
    let source = r#"
        deck.on("tab.*", ({ event, tab, at }) => deck.log(event, tab, typeof at));
        deck.action("sync", ({ action, args }) => deck.log("sync", action, args));
        deck.action("plain", () => deck.log("plain"));
        deck.action({ id: "own", title: "Own", handler: () => deck.log("own") });
        try { deck.on("notice.posted", () => {}) } catch (e) { deck.log(e.message) }"#;
    let manifest = json!({
        "actions": [{ "id": "all", "title": "All", "handler": "sync" }, { "id": "one", "title": "One", "handler": "sync" }, { "id": "plain", "title": "Plain" }],
        "events": [{ "event": "tab.*" }],
    });
    let mut host = Host::start(&core, &[worker(source, manifest)]);
    host.says(r#"deck.on: "notice.posted" is not in plugin.toml's [[events]]"#);
    core.runs("plugin.register_action");
    core.happens(json!({ "event": "notice.posted", "kind": "job", "title": "Unheard" }));
    core.happens(json!({ "event": "tab.exited", "tab": "tab_7", "session": "ses_1", "outcome": { "result": "lost" } }));
    host.says("tab.exited\ttab_7\tnumber");
    core.happens(json!({ "event": "plugin.action", "plugin": "notes", "action": "one", "args": { "n": 1 } }));
    host.says(r#"sync	one	{"n":1}"#);
    for (action, says) in [("all", "sync\tall\tundefined"), ("plain", "plain"), ("own", "own")] {
        core.action(action);
        host.says(says);
    }
    let registered = core.asked("plugin.register_action");
    assert_eq!(registered, [json!({ "type": "plugin.register_action", "action": "own", "title": "Own" })], "the core has the others");
    assert_eq!(core.asked("plugin.report"), [json!({ "type": "plugin.report", "ended": well() })], "once, and not of each");
    let only = core.next_message("events.subscribe")["only"].to_string();
    assert!(only.contains("tab.exited") && !only.contains("notice.posted"), "{only}");
}

/// Without a list it hears all that it listens for, if it may read what the desk shows. What is its own it hears in any case.
#[test]
fn who_may_not_read_hears_only_its_own() {
    for (may, events, hears) in [(&["read_state"][..], Value::Null, true), (&["read_state"], json!([]), false), (&["display"], Value::Null, false)] {
        let mut core = Core::new(may);
        let mut manifest = actions(&["a"]);
        if !events.is_null() {
            manifest["events"] = events;
        }
        let source = if manifest["events"].is_null() { r#"deck.on("core.*", ({ event }) => deck.log(event));"# } else { "" };
        let mut host = Host::start(&core, &[worker(&format!("{source} deck.action('a', () => deck.log('a')); deck.log('loaded')"), manifest)]);
        host.says("loaded");
        core.happens(json!({ "event": "core.tick" }));
        core.action("a");
        if hears {
            host.says("core.tick");
        }
        host.says("a");
    }
}

/// What happens while it is loaded waits for it, and so does what happens in the middle of a call.
#[test]
fn nothing_that_happens_before_it_is_ready_is_lost() {
    let mut core = Core::new(&["read_state"]);
    core.plans("plugin.store", later());
    let source = r#"
        deck.on("core.tick", () => deck.log("tick"));
        deck.action("a", async () => { await deck.store.get(); deck.log("a") });
        await deck.store.get();
        deck.log("loaded");"#;
    let mut host = Host::start(&core, &[worker(source, actions(&["a"]))]);
    let store = core.runs("plugin.store");
    core.action("a");
    core.finishes(&store, done(json!({ "values": {} })));
    host.says("loaded");
    let store = core.runs("plugin.store");
    core.happens(json!({ "event": "core.tick" }));
    core.finishes(&store, done(json!({ "values": {} })));
    host.says("a");
    host.says("tick");
}

/// The core counts. So it is told of each failure, and of the first run after one that went well. The worker has no say in it.
#[test]
fn the_core_is_told_how_its_runs_end() {
    let mut core = Core::new(&[]);
    let source = r#"
        let n = 0;
        deck.action("good", () => {});
        deck.action("bad", async () => { await null; throw new Error("no " + ++n) });
        deck.action("lies", () => deck.call({ type: "plugin.report", ended: { how: "well" } }));"#;
    let _host = Host::start(&core, &[worker(source, actions(&["good", "bad", "lies"]))]);
    core.lets_in();
    ["good", "good", "bad", "nothing", "lies", "good", "good", "bad"].iter().for_each(|action| core.action(action));
    assert_eq!(core.report(), well());
    let error = failed(&core.report(), "handler");
    assert!(error.starts_with("Error: no 1\n") && error.contains("notes/worker/main.js:4:"), "{error}");
    assert!(failed(&core.report(), "handler").starts_with("Error: Deckhand says itself"));
    assert_eq!(core.report(), well());
    assert!(failed(&core.report(), "handler").starts_with("Error: no 2\n"), "the engine is the same");
}

#[test]
fn whoever_cant_be_counted_runs_no_more() {
    let refused = json!({ "how": "refused", "refusal": { "code": "switched_off", "message": "It is off." } });
    for (plan, says) in [(refused, "It is off."), (later(), "no answer")] {
        let mut core = Core::new(&[]);
        core.plans("plugin.report", plan);
        let mut host = Host::start(&core, &[worker("deck.action('a', () => { deck.log('a'); throw 1 }); deck.log('loaded')", actions(&["a"]))]);
        host.says("loaded");
        core.action("a");
        core.action("a");
        host.says("a");
        let (status, logged) = host.ended();
        assert!(status.success() && logged.len() == 1 && logged[0].starts_with("[notes] its worker has ended") && logged[0].contains(says), "{logged:?}");
    }
}

#[test]
fn a_worker_that_cant_be_loaded_is_reported_and_ends() {
    let long = "x".repeat((256 << 10) + 1);
    for (source, says) in [
        ("", "1 to 262144 bytes"),
        (&long, "1 to 262144 bytes"),
        ("\nthrow new Error('at load')", "Error: at load\n    at <anonymous> (notes/worker/main.js:2:"),
        ("import 'x'", "could not load"),
        ("deck.action({ id: 'own', title: 'Own', handler() {} })", "Error: Too many."),
        ("deck.action('own', () => {})", "needs a title"),
    ] {
        let mut core = Core::new(&["display"]);
        core.plans("plugin.register_action", json!({ "how": "refused", "refusal": { "code": "busy", "message": "Too many." } }));
        let host = Host::start(&core, &[worker(source, json!({}))]);
        let error = failed(&core.report(), "load");
        assert!(error.contains(says), "{error}");
        let (status, logged) = host.ended();
        assert!(status.success() && logged.len() == 1, "{logged:?}");
    }
}

/// The new engine begins anew, from the same source and on the same link. What waited for the old one is told to nobody.
#[test]
fn out_of_memory_it_is_loaded_again() {
    let source = r#"
        let n = 0;
        deck.log("fresh");
        deck.action("count", () => deck.log(++n));
        deck.action("waits", () => deck.log("told"));
        deck.action("bomb", async () => { await deck.store.get(); const a = []; for (;;) a.push({}) });"#;
    let start = |core: &mut Core| {
        core.plans("plugin.store", later());
        let mut host = Host::start(core, &[worker(source, actions(&["count", "waits", "bomb"]))]);
        host.says("fresh");
        core.action("count");
        host.says("1");
        core.action("bomb");
        let store = core.runs("plugin.store");
        core.action("waits");
        core.action("waits");
        (host, store)
    };
    let mut core = Core::new(&[]);
    let (mut host, store) = start(&mut core);
    core.finishes(&store, done(json!({ "values": {} })));
    assert_eq!(failed(&core.report(), "handler"), "memory limit exceeded");
    host.says("fresh");
    core.action("count");
    host.says("1");
    assert_eq!(core.report(), well());
    assert_eq!(core.asked("plugin.report").len(), 3, "of the first that went well, too");

    // (it was switched off with this failure)
    let mut core = Core::new(&[]);
    let (host, store) = start(&mut core);
    core.plans("plugin.report", json!({ "how": "refused", "refusal": { "code": "switched_off", "message": "It is off." } }));
    core.finishes(&store, done(json!({ "values": {} })));
    let (_, logged) = host.ended();
    assert!(logged.len() == 1 && logged[0].contains("It is off."), "{logged:?}");
}

/// Also what the core still has for it, because there was no room here for so many.
#[test]
fn a_new_engine_hears_only_what_happens_from_then_on() {
    let mut core = Core::new(&[]);
    core.plans("plugin.store", later());
    let source = r#"
        deck.log("fresh");
        deck.action("bomb", async () => { await deck.store.get(); new Uint8Array(32 << 20) });
        deck.action("old", () => deck.log("old"));
        deck.action("new", () => deck.log("new"));"#;
    let mut host = Host::start(&core, &[worker(source, within(15_000, actions(&["bomb", "old", "new"])))]);
    host.says("fresh");
    core.action("bomb");
    let store = core.runs("plugin.store");
    (0..1100).for_each(|_| core.action("old"));
    core.finishes(&store, done(json!({ "values": {} })));
    assert_eq!(failed(&core.report(), "handler"), "memory limit exceeded");
    host.says("fresh");
    core.action("new");
    host.says("new");
}

/// Its link is the same, and what it may is looked at each time.
#[test]
fn a_right_that_is_taken_away_counts_for_the_next_command() {
    let mut core = Core::new(&["read_state"]);
    core.plans("plugin.store", later());
    core.plans("state.get", done(json!({ "projects": [], "sessions": [], "tabs": [], "agents": [], "asks": [], "machines": [] })));
    let source = r#"
        deck.action("a", async () => {
            deck.log((await deck.state()).tabs.length);
            await deck.store.get();
            await deck.state().catch((e) => deck.log(e.code));
        });
        deck.log("loaded");"#;
    let mut host = Host::start(&core, &[worker(source, actions(&["a"]))]);
    host.says("loaded");
    core.action("a");
    host.says("0");
    let store = core.runs("plugin.store");
    core.may(&[]);
    core.finishes(&store, done(json!({ "values": {} })));
    host.says("user_only");
    assert_eq!(core.report(), well());
    let links = core.said(|line| line["is"] == "opened").len();
    assert_eq!(links, 2, "its own, and that of the test");

    // Then it is switched off.
    core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "The user switched it off." } }));
    let (status, logged) = host.ended();
    assert!(status.success() && logged == ["[notes] its worker has ended: The user switched it off."], "{logged:?}");
}

/// Nobody waits for the user in the middle of a run. What they agree to is done.
#[test]
fn what_the_user_has_to_agree_to_is_said_at_once() {
    let mut core = Core::new(&["run_process"]);
    core.plans("tab.close", done(json!({})));
    core.does(json!({ "do": "ask_first", "command": "tab.close", "words": "A program still runs there." }));
    let mut host = Host::start(&core, &[worker("await deck.call({ type: 'tab.close', tab: 'tab_1' }).catch((e) => deck.log(e.code, e.message)); deck.log('loaded')", json!({}))]);
    let said = host.logs();
    assert!(said.starts_with("[notes] needs_confirmation\tThe user is asked first: ") && said.contains("A program still runs there."), "{said}");
    host.says("loaded");
    let asked = core.next(|line| line["text"].as_str().is_some_and(|text| text.contains(r#""ask":"ask_"#)));
    let (_, ask) = asked["text"].as_str().unwrap().split_once(r#""ask":""#).unwrap();
    core.does(json!({ "do": "decide", "ask": ask.split('"').next(), "yes": true }));
    core.runs("tab.close");
}

/// A run's time counts what it waits for, but not the user's. What isn't over by then is cancelled.
#[test]
fn a_command_has_as_much_time_as_its_run() {
    let mut core = Core::new(&["read_state", "display"]);
    core.plans("state.get", later());
    core.plans("plugin.prompt", later());
    let source = r#"
        deck.action("asks", async () => deck.log(await deck.ui.input("Name?")));
        deck.action("reads", () => deck.state());"#;
    let mut host = Host::start(&core, &[worker(source, within(300, actions(&["asks", "reads"])))]);
    core.lets_in();
    core.action("asks");
    let prompt = core.runs("plugin.prompt");
    thread::sleep(Duration::from_millis(600));
    core.finishes(&prompt, done(json!({ "accepted": true, "value": "Ada" })));
    host.says("Ada");
    assert_eq!(core.report(), well());
    core.action("reads");
    let read = core.runs("state.get");
    assert!(host.logs().starts_with("[notes] state.get: no answer from Deckhand in time: "));
    assert_eq!(core.asked("request.cancel"), [json!({ "type": "request.cancel", "request": read["request"] })]);
    assert_eq!(core.asked("plugin.report").len(), 1, "the core took too long, and not the script");
}

/// Its time runs out while a command is on its way, for it does nothing else. That is its own doing all the same. (But for the rare
/// run whose time is over just before a command is sent: so there are more runs here than have to count)
#[test]
fn a_loop_over_commands_is_the_scripts_fault() {
    let mut core = Core::new(&[]);
    core.plans("plugin.store", done(json!({ "values": {} })));
    let source = "deck.action('a', async () => { for (;;) await deck.store.get() })";
    let _host = Host::start(&core, &[worker(source, within(200, actions(&["a"])))]);
    core.lets_in();
    (0..10).for_each(|_| core.action("a"));
    for _ in 0..3 {
        assert!(failed(&core.report(), "handler").starts_with("execution deadline exceeded"));
    }
}

/// Each output may have a megabyte, and here each byte of it takes six.
#[test]
fn the_end_of_a_program_comes_whole_and_whatever_its_code() {
    let mut core = Core::new(&["exec"]);
    core.plans("plugin.exec", done(json!({ "exec": "exec_7", "state": "running" })));
    let source = r#"
        deck.action("a", async () => {
            const run = deck.exec("git", ["fetch"], { cwd: "/tmp", timeout_s: 9 });
            deck.log("started", await run.started);
            const { code, stdout, stderr } = await run;
            deck.log(code, stdout.length, stderr.length, stdout === "\u0001".repeat(stdout.length));
        });"#;
    let mut host = Host::start(&core, &[worker(source, actions(&["a"]))]);
    core.lets_in();
    core.action("a");
    host.says("started\texec_7");
    let (out, bytes) = ("\u{1}".repeat(1 << 20), 1 << 20);
    core.happens(json!({ "event": "plugin.exec_done", "plugin": "notes", "status": { "exec": "exec_7", "state": "done", "exit": { "code": 4 }, "stdout": out, "stderr": out } }));
    host.says(&format!("4\t{bytes}\t{bytes}\ttrue"));
    assert_eq!(core.runs("plugin.exec")["command"]["command"], json!({ "kind": "argv", "argv": ["git", "fetch"] }));
}

/// The core was started anew, so nobody knows what happened meanwhile. A program can have ended then.
#[test]
fn it_is_told_that_it_missed_some_and_still_hears_of_its_programs() {
    let mut core = Core::new(&["exec", "read_state"]);
    core.plans("plugin.exec", done(json!({ "exec": "exec_7", "state": "running" })));
    core.plans("plugin.exec_status", done(json!({ "exec": "exec_7", "state": "done", "exit": { "code": 0 } })));
    let source = r#"
        deck.on("missed", () => deck.log("missed"));
        deck.action("a", async () => { const run = deck.exec("true"); await run.started; deck.log("started"); deck.log((await run).code) });"#;
    let mut host = Host::start(&core, &[worker(source, actions(&["a"]))]);
    core.lets_in();
    core.action("a");
    host.says("started");
    assert_eq!(core.report(), well(), "a report that is lost would be its end");
    core.does(json!({ "do": "restart", "keeps_store": true }));
    host.says("missed");
    host.says("0");
}

const UNKNOWN: &str = "Deckhand closed the connection: nobody can tell whether it was done.";

/// Nobody can say then whether it is stored. So the worker is told that, and it isn't asked for twice. Such a run says nothing
/// about the worker, whether it lets the error through or not, and the next one counts again.
#[test]
fn an_answer_that_is_lost_is_an_error_that_says_so() {
    let mut core = Core::new(&[]);
    let source = r#"
        deck.action("lets", () => deck.store.set({ n: 1 }));
        deck.action("takes", () => deck.store.set({ n: 2 }).catch((e) => deck.log(e.code, e.message)));
        deck.action("bad", () => { throw new Error("its own") });
        deck.action("good", () => {});"#;
    let mut host = Host::start(&core, &[worker(source, actions(&["lets", "takes", "bad", "good"]))]);
    core.lets_in();
    core.action("bad");
    failed(&core.report(), "handler");
    for (times, action) in (1..).zip(["lets", "takes"]) {
        core.plans("plugin.store", json!({ "how": "later", "did": true }));
        core.action(action);
        core.runs("plugin.store");
        core.does(json!({ "do": "restart", "keeps_store": true }));
        if action == "takes" {
            host.says(&format!("interrupted\t{UNKNOWN}"));
        }
        let said = host.logs();
        assert!(said.starts_with(&format!("[notes] plugin.store: {UNKNOWN} ")), "{said}");
        core.lets_in();
        assert_eq!(core.asked("plugin.store").len(), times);
    }
    core.action("good");
    assert_eq!(core.report(), well(), "it is the first since a failure");
    assert_eq!(core.asked("plugin.report").len(), 2, "of the bad one and of the good one");
}

/// Nobody knows what it lacks, so it isn't loaded. It didn't fail either.
#[test]
fn a_worker_that_gets_no_answer_while_it_loads_ends_without_a_report() {
    for (command, source) in [
        ("plugin.store", "await deck.store.set({ n: 1 }).catch(() => {}); deck.log('loaded')"),
        ("plugin.register_action", "try { deck.action({ id: 'own', title: 'Own', handler() {} }) } catch {}; deck.log('loaded')"),
    ] {
        let mut core = Core::new(&["display"]);
        core.plans(command, json!({ "how": "later", "did": true }));
        let host = Host::start(&core, &[worker(source, json!({}))]);
        core.runs(command);
        core.does(json!({ "do": "restart", "keeps_store": true }));
        let (status, logged) = host.ended();
        let end = format!("[notes] its worker has ended: it can't be loaded now, through no fault of its own: {command}: {UNKNOWN}");
        assert!(status.success() && logged == ["[notes] loaded".to_string(), end], "{logged:?}");
        assert_eq!((core.asked(command).len(), core.asked("plugin.report")), (1, vec![]));
    }
}

/// What waited for it is done by nobody, also if the script made nothing of the end.
#[test]
fn a_worker_that_is_let_in_no_more_begins_nothing() {
    let mut core = Core::new(&[]);
    core.plans("plugin.store", later());
    let source = r#"
        deck.action("warm", () => {});
        deck.action("waits", () => deck.store.get().catch(() => {}));
        deck.action("next", () => deck.log("next"));"#;
    let host = Host::start(&core, &[worker(source, actions(&["warm", "waits", "next"]))]);
    core.lets_in();
    core.action("warm");
    assert_eq!(core.report(), well());
    core.action("waits");
    core.runs("plugin.store");
    core.action("next");
    core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "The user switched it off." } }));
    let (_, logged) = host.ended();
    assert_eq!(logged.last().unwrap(), "[notes] its worker has ended: The user switched it off.");
    assert!(!logged.iter().any(|line| line.contains("next")), "{logged:?}");
}

#[test]
fn one_that_hangs_holds_up_no_other() {
    let mut core = Core::new(&[]);
    let hangs = worker("deck.action('a', () => { for (;;); }); deck.log('loaded')", within(3_600_000, actions(&["a"])));
    let goes_on = worker("let n = 0; deck.action('a', () => deck.log(++n)); deck.log('loaded')", actions(&["a"]));
    let mut host = Host::start(&core, &[hangs, goes_on]);
    host.says("loaded");
    host.says("loaded");
    for n in 1..=3 {
        core.action("a");
        host.says(&n.to_string());
    }
    assert_eq!(core.asked("plugin.report"), [json!({ "type": "plugin.report", "ended": well() })], "of the one that goes on");
    assert_eq!(host.ends_within(Duration::ZERO), None);
}

#[test]
fn its_token_is_nowhere_to_be_seen() {
    let core = Core::new(&[]);
    let source = "deck.log(JSON.stringify(Object.keys(deck)), typeof process); await deck.call({ type: 'nope' }).catch((e) => deck.log(e.message))";
    let mut host = Host::start(&core, &[worker(source, json!({}))]);
    let logged = [host.logs(), host.logs()].concat();
    // (its arguments and its environment, as `ps` of each system calls them)
    let with_environment: &[&str] = if cfg!(target_os = "linux") { &["eww"] } else { &["-ww", "-E"] };
    let shown = Command::new("ps").args(with_environment).args(["-o", "command=", "-p", &host.id().to_string()]).output().unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.contains("deckhand-plugin-host") && shown.contains("CARGO_PKG_NAME="), "{shown}");
    assert!(![&*shown, &logged].iter().any(|said| said.contains(TOKEN)) && logged.contains("There is no command"), "{logged}");

    // One that the core doesn't know.
    let mut stranger = worker("deck.log('loaded')", json!({}));
    stranger["token"] = json!(format!("{TOKEN}-of-yesterday"));
    let (status, logged) = Host::start(&core, &[stranger]).ended();
    assert!(status.success() && logged.len() == 1 && !logged[0].contains(TOKEN), "{logged:?}");
}

//! The sandbox's contract, from outside: what a script may do, and that nothing it tries gets it further. Each case of
//! an escape or a leak got through on stock QuickJS-NG 0.18.0, on a part of our patch or on a sandbox without that guard.
//! Each engine that is dropped here also checks that nothing leaked (`Drop for Vm`).

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::fmt::Write;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use deckhand_protocol::json::Typed;
use serde_json::{Value, json};

use super::vm::{MAX_ERROR_BYTES, MAX_LOG_LINE, MAX_LOG_TOTAL, Stop, Vm};
use super::*;

const FIXTURE: &str = include_str!("../../tests/conformance.js");
fn fixture() -> Manifest {
    Manifest { handlers: vec!["shared".into()], ..events(&["tab.*", "core.tick", "check", "throws", "rejects"]) }
}
/// For a test of another limit, on a busy machine too.
const AMPLE: Duration = Duration::from_secs(50);

// ---- the hosts ----------------------------------------------------------------------------------------------------

/// The host that conformance.js asks for.
#[derive(Default)]
struct Fixture {
    commands: Vec<Value>,
    focus: Option<Value>,
    logs: Vec<String>,
    delay: Duration,
}

impl Host for Fixture {
    fn call(&mut self, command: Command, _: Instant) -> Result<String, NoReply> {
        let command: Value = Typed::of(&command).read().unwrap();
        self.commands.push(command.clone());
        std::thread::sleep(self.delay);
        let refused = |code, message: &str| Err(NoReply { code, message: message.into() });
        let reply = match command["type"].as_str().unwrap() {
            "state.get" => json!({ "sessions": [{ "session": "ses_1", "name": "é ✓" }] }),
            "session.next_needing_you" => match self.focus.take() {
                Some(reply) => reply,
                None => return refused("not_allowed", "Focus unavailable."),
            },
            "plugin.register_action" => json!({}),
            "plugin.exec" => json!({ "exec": if command["command"]["line"] == "slow" { "exec_8" } else { "exec_7" }, "state": "queued" }),
            "plugin.exec_status" => json!({ "exec": "exec_8", "state": "done", "exit": { "signal": 9 } }),
            "plugin.prompt" => match command["question"].as_str().unwrap() {
                "Which?" => json!({ "accepted": true, "value": "b" }),
                "Sure?" => json!({ "accepted": true }),
                "Name?" => json!({ "accepted": false }),
                "Now?" => return refused("busy", "Another question is open."),
                _ => return refused("bad_arguments", "This can't be asked."),
            },
            "plugin.store" => json!({ "values": match command["set"].as_object() {
                Some(set) => set.iter().filter(|(_, value)| !value.is_null()).map(|(key, value)| (key.clone(), value.clone())).collect(),
                None => json!({ "n": 0 }),
            } }),
            "agent.list" => return refused("interrupted", "Deckhand closed the connection."),
            _ => return refused("not_found", "There is none."),
        };
        Ok(reply.to_string())
    }

    fn log(&mut self, line: &str) {
        self.logs.push(line.into());
    }
}

/// Answers every command the same way.
struct Always<F>(F);

impl<F: FnMut() -> Result<String, NoReply>> Host for Always<F> {
    fn call(&mut self, _: Command, _: Instant) -> Result<String, NoReply> {
        (self.0)()
    }
    fn log(&mut self, _: &str) {
        let _ = (self.0)();
    }
}

fn run(source: &str) -> Result<String, String> {
    run_within(source, Budget::default())
}

fn run_within(source: &str, budget: Budget) -> Result<String, String> {
    run_script(source, "test.js", &[], budget, &mut Fixture::default())
}

/// What this thread has computed: a script runs on it, and waiting for a processor isn't the script's doing.
fn cpu_time() -> Duration {
    rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime).try_into().unwrap()
}

fn load(source: &str, budget: Budget, host: &mut dyn Host) -> Result<Worker, String> {
    Worker::load(source, "m/worker/main.js", &Manifest::default(), budget, host)
}

/// A plugin.toml with these events.
fn events(names: &[&str]) -> Manifest {
    Manifest { events: Some(names.iter().map(|name| name.to_string()).collect()), handlers: vec![] }
}

/// One failure for every case that is wrong, so that a run shows them all.
fn all_right(cases: impl IntoIterator<Item = Result<(), String>>) {
    let wrong: Vec<String> = cases.into_iter().filter_map(Result::err).collect();
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

fn right(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok { Ok(()) } else { Err(what()) }
}

// ---- what scripts and workers see -----------------------------------------------------------------------------------

/// The steps are those at the top of conformance.js.
#[test]
fn conformance() {
    let mut host = Fixture::default();
    let mut worker = Worker::load(FIXTURE, "m/worker/main.js", &fixture(), Budget::default(), &mut host).unwrap();
    for (event, json, handler, fails) in [
        ("tab.exited", r#"{"n":1}"#, "", ""),
        ("tab.changed", r#"{"n":2}"#, "", ""),
        ("core.tick", r#"{"n":3}"#, "", ""),
        ("plugin.action", r#"{"action":"menu.two"}"#, "shared", ""),
        ("plugin.exec_done", r#"{"status":{"exec":"exec_7","state":"done","exit":{"code":4},"stdout":"out"}}"#, "", ""),
        ("missed", "{}", "", ""),
        ("throws", "{}", "", "TypeError: thrown on purpose"),
        ("rejects", "{}", "", "Error: rejected on purpose"),
        ("check", "{}", "", ""),
    ] {
        match worker.dispatch(event, json, handler, &mut host) {
            Ok(ran) => assert!(ran && fails.is_empty(), "{event}"),
            Err(error) => {
                assert!(!fails.is_empty() && error.starts_with(fails), "{event}: {error}");
                assert!(event != "throws" || error.contains("m/worker/main.js:"), "where it was thrown: {error}");
            }
        }
    }
    assert_eq!(host.logs, ["logged\t{\"a\":1}\t2", "conformance: ok"]);
    let title = format!("hello {}", "x".repeat(506));
    for want in [
        json!({ "type": "state.get" }),
        json!({ "type": "plugin.register_action", "action": "own", "title": "Own", "subtitle": "Mine" }),
        json!({ "type": "plugin.exec", "command": { "kind": "shell", "line": "slow" } }),
        json!({ "type": "plugin.exec", "command": { "kind": "argv", "argv": ["git", "status", "1"] }, "folder": "/w", "env": { "A": "b" }, "timeout_ms": 1500 }),
        json!({ "type": "plugin.exec_status", "exec": "exec_8" }),
        json!({ "type": "plugin.prompt", "kind": "choice", "question": "Which?", "items": ["a", "b"] }),
        json!({ "type": "plugin.prompt", "kind": "text", "question": "Name?", "placeholder": "x", "timeout_ms": 9 }),
        json!({ "type": "plugin.store", "get": ["n", "none"] }),
        json!({ "type": "plugin.store" }),
        json!({ "type": "plugin.store", "set": { "a": [1], "b": null, "c": false } }),
        json!({ "type": "plugin.bar_set", "bar": { "id": "b", "text": "t", "on": { "all": true } } }),
        json!({ "type": "plugin.bar_remove", "bar": "b", "on": { "session": "ses_1" } }),
        json!({ "type": "plugin.style_set", "style": { "on": { "kind": "session", "session": "ses_1" }, "color": "red" } }),
        json!({ "type": "plugin.style_clear", "which": { "match": { "kind": "file" } } }),
        json!({ "type": "notice.post", "title": title }),
    ] {
        assert!(host.commands.contains(&want), "{want} in {:#?}", host.commands);
    }
    assert_eq!(worker.dispatch("job.finished", "{}", "", &mut host), Ok(false), "an event nobody listens for");
}

#[test]
fn next_up_only_focuses_on_request_and_publishes_the_outcome_not_the_session() {
    let source = include_str!("../../../../examples/plugins/next-up/worker/main.js");
    let mut host = Fixture::default();
    let manifest = Manifest { handlers: vec!["next".into()], ..Manifest::default() };
    let mut worker = Worker::load(source, "worker/main.js", &manifest, Budget::default(), &mut host).unwrap();
    assert!(host.commands.is_empty());
    for (focus, last) in [(Some(json!({"session":"ses_1","tab":"tab_1"})), "Focused"), (Some(json!({})), "Nothing waiting"), (None, "Focus unavailable")] {
        host.focus = focus;
        assert_eq!(worker.dispatch("plugin.action", r#"{"action":"next"}"#, "next", &mut host), Ok(true));
        assert_eq!(host.commands, [json!({"type":"session.next_needing_you"}), json!({"type":"plugin.store","set":{"last":last}})]);
        host.commands.clear();
    }
}

/// Each value is read once, and what was looked at is what is sent. Otherwise this one would take the draft out.
#[test]
fn a_value_for_the_store_is_read_once() {
    let mut host = Fixture::default();
    let source = r#"const reads = ["draft", NaN]; await deck.store.set({ get draft() { return reads.shift() } })"#;
    run_script(source, "test.js", &[], Budget::default(), &mut host).unwrap();
    assert_eq!(host.commands, [json!({ "type": "plugin.store", "set": { "draft": "draft" } })]);
}

/// Without the action it would be another plugin than the one that the user approved.
#[test]
fn a_refused_registration_fails_the_load_whatever_the_worker_does() {
    let mut said = ["Too many actions.", "Another one."].into_iter();
    let mut host = Always(|| Err(NoReply { code: "busy", message: said.next().unwrap().into() }));
    let source = r#"for (const id of ["own", "more"]) try { deck.action({ id, title: "Own", handler() {} }) } catch {}"#;
    let error = load(source, Budget::default(), &mut host).err().unwrap();
    assert!(error.starts_with("Error: Too many actions."), "{error}");
}

/// Whichever way the end of a program is heard, what waits for it goes on, and that is a run.
#[test]
fn the_end_of_a_program_counts_as_a_run_also_when_it_was_missed() {
    for (event, json) in [("missed", "{}"), ("plugin.exec_done", r#"{"status":{"exec":"exec_8","state":"done","exit":{"code":0}}}"#)] {
        let mut host = Fixture::default();
        let mut worker = load(r#"deck.on("start", async () => deck.log((await deck.exec("slow")).exec))"#, Budget::default(), &mut host).unwrap();
        assert_eq!(worker.dispatch("start", "{}", "", &mut host), Ok(true));
        assert_eq!((worker.dispatch(event, json, "", &mut host), &*host.logs), (Ok(true), &["exec_8".to_string()][..]), "{event}");
        assert_eq!(worker.dispatch(event, json, "", &mut host), Ok(false), "{event}: nobody waits for one any more");
        // one that still runs
        let mut host = Fixture::default();
        assert_eq!(worker.dispatch("start", "{}", "", &mut host), Ok(true));
        let mut runs = Always(|| Ok(r#"{"exec":"exec_8","state":"running"}"#.into()));
        assert_eq!(worker.dispatch("missed", "{}", "", &mut runs), Ok(false), "it still runs");
        assert_eq!(worker.dispatch(event, json, "", &mut host), Ok(true), "{event}: and is heard of later");
    }
}

#[test]
fn script_results_and_errors() {
    let args = ["alpha", "--b\"\\\n\u{1}é"].map(String::from);
    let run = |source: &str| run_script(source, "test.js", &args, Budget::default(), &mut Fixture::default());
    all_right(
        [
            ("return {a: 1, b: [null, undefined], c: undefined}", r#"{"a":1,"b":[null,null]}"#),
            ("", "null"),
            ("return (await deck.state()).sessions.length", "1"),
            ("return deck.args", r#"["alpha","--b\"\\\n\u0001é"]"#),
            ("#!/usr/bin/env deckhand\nreturn 1 // no newline at the end", "1"),
            (r#"return "\ud800""#, r#""\ud800""#),
            // a rejection handled in the same run is not an error
            ("const p = Promise.reject(1); await null; p.catch(() => {}); return 2", "2"),
            // however many wait for their handler at once
            ("const all = Array.from({length: 500}, (_, i) => Promise.reject(i)); return (await Promise.allSettled(all)).length", "500"),
        ]
        .map(|(source, want)| {
            let got = run(source);
            right(got.as_deref() == Ok(want), || format!("{source}: {got:?}"))
        }),
    );
    all_right(
        [
            ("\n\nthrow new RangeError('boom')", "RangeError: boom\n    at <anonymous> (test.js:3:"),
            (r#"throw "text""#, "text"),
            ("throw null", "null"),
            (r#"throw """#, "(empty exception)"),
            (r#"Promise.reject(""); return 1"#, "(empty exception)"),
            (r#"Promise.reject(new Error("first")); throw """#, "(empty exception)"),
            ("throw {toString() { throw 1 }}", "uncaught exception"),
            ("return (", "SyntaxError"),
            (r#"Promise.reject(new Error("floating")); return 1"#, "Error: floating"),
            ("for (let i = 0; i < 100; i++) Promise.reject(i); return 1", "0"),
            ("await new Promise(() => {})", "waits for a promise"),
            ("return () => 1", "no JSON form"),
            ("return 1n", "TypeError"),
            ("const a = []; a.push(a); return a", "TypeError"),
            (r#"return "x".repeat(300000)"#, "exceeds 256 KiB"),
            // 300 KB in fewer characters than the limit
            (r#"await deck.call({type: "plugin.store", set: {s: "✓".repeat(1e5)}})"#, "Error: the command exceeds 256 KiB"),
            (r#"await deck.call({type: "agent.list"})"#, "Error: Deckhand closed the connection."),
            (r#"await deck.call({type: "tab.close", tab: "tab_9"})"#, "Error: There is none."),
            (r#"await deck.call({type: "nope"})"#, "Error: There is no command \"nope\"."),
            (r#"deck.on("tab.exited", () => {})"#, "only in a plugin's worker"),
            (r#"await deck.exec("ls")"#, "only in a plugin's worker"),
        ]
        .map(|(source, want)| {
            let got = run(source);
            let ok = got.as_ref().is_err_and(|error| error.contains(want) && !error.contains("deck:prelude") && error.len() <= MAX_ERROR_BYTES);
            right(ok, || format!("{source}: {got:?}"))
        }),
    );
    // one left out of many is still found
    let two_left = "Array.from({length: 500}, (_, i) => Promise.reject(i)).filter((_, i) => i !== 57 && i !== 90).forEach((p) => p.catch(() => {}))";
    assert_eq!(run(two_left), Err("57".into()));
}

#[test]
fn worker_load_failures() {
    let within = |time, steps| Budget { time, steps, ..Budget::default() };
    let (brief, ample) = (within(Duration::from_millis(100), u64::MAX), within(AMPLE, u64::MAX));
    all_right(
        [
            (r#"deck.on("x", () => {}"#, brief, "SyntaxError"),
            (r#"throw new Error("at load")"#, brief, "Error: at load"),
            (r#"await null; throw new Error("later")"#, brief, "Error: later"),
            (r#"import fs from "fs""#, brief, "could not load"),
            ("while (true) {}", brief, "execution deadline exceeded"),
            ("await new Promise(() => {})", brief, "waits for a promise"),
            ("const a = []; for (;;) a.push({})", ample, "memory limit exceeded"),
        ]
        .map(|(source, budget, want)| {
            let got = load(source, budget, &mut Fixture::default()).map(drop);
            right(got.as_ref().is_err_and(|error| error.contains(want)), || format!("{source}: {got:?}"))
        }),
    );
    for source in [r#"import "x"; let = 1"#, r#"import "x""#] {
        assert!(check_syntax(source, "f").is_err_and(|error| !error.is_empty()), "{source}");
    }
    assert_eq!(check_syntax("while (true) {} deck.nothing()", "f"), Ok(()), "parsed, never run");
}

/// `throw ""` is a failure for a worker as for a script, at the load and in a handler.
#[test]
fn empty_exceptions_are_errors() {
    let host = &mut Fixture::default();
    assert_eq!(load(r#"throw """#, Budget::default(), host).err().as_deref(), Some("(empty exception)"));
    let source = r#"deck.on("throws", () => { throw "" }); deck.on("rejects", async () => { throw "" }); deck.on("fine", () => {})"#;
    let mut worker = load(source, Budget::default(), host).unwrap();
    for event in ["throws", "rejects"] {
        assert_eq!(worker.dispatch(event, "{}", "", host), Err("(empty exception)".into()));
    }
    assert_eq!(worker.dispatch("fine", "{}", "", host), Ok(true));
}

#[test]
fn log_is_one_clean_line_and_capped() {
    let mut host = Fixture::default();
    let source = r#"
        console.log("a\n\x1b[31mb\tc\x7f\x9b2J", new Error("e").message);
        deck.log("é".repeat(4096));
        deck.log("\ud83d\ud83d half");
        for (let i = 0; i < 200; i++) deck.log("x".repeat(4000));"#;
    run_script(source, "test.js", &[], Budget::default(), &mut host).unwrap();
    assert_eq!(host.logs[0], "a  [31mb\tc  2J\te");
    assert_eq!(host.logs[1].len(), MAX_LOG_LINE);
    assert_eq!(host.logs[2], "\u{fffd} half");
    let total: usize = host.logs.iter().map(|line| line.len() + 1).sum();
    assert!(total <= MAX_LOG_TOTAL && total > MAX_LOG_TOTAL - 2 * MAX_LOG_LINE, "{total}");
}

// ---- time -----------------------------------------------------------------------------------------------------------

/// Each one ran past the deadline, for minutes or for ever, or shows that the ordinary ways are closed too.
/// What is left doesn't poll, but memory bounds it: a typed array's sort without a comparator takes half a second for the
/// largest array, and its comparisons have no context to poll with.
#[test]
fn time_limit_has_no_escape() {
    const LIMIT: Duration = Duration::from_millis(100);
    // these the parser compiles. The strings of the second differ, but have one hash once their case is folded
    let literal = format!("/[{}]/v", r"\p{RGI_Emoji}".repeat(1500));
    let one_hash = (0..35_000u32).map(|i| {
        let pairs = [i % 33, i / 33 % 33, i / 1089].map(|n| [0x4e00 + n, 0x9000 - 263 * n].map(|c| char::from_u32(c).unwrap()));
        pairs.into_iter().flatten().chain((0..16).map(|bit| if i >> bit & 1 == 1 { 'A' } else { 'a' })).collect::<String>()
    });
    let one_hash = format!(r"/[\q{{{}}}]/vi", one_hash.collect::<Vec<_>>().join("|"));
    let cases = [
        "while (true) {}",
        "for (;;) await null",
        "(function f() { Promise.resolve().then(f) })()",
        "try { while (true) {} } catch {} finally { while (true) {} }",
        "for (;;) { try { while (true) {} } catch {} }",
        "await (async () => { await null; while (true) {} })().catch(() => {}); return 1",
        r#"({toString() { while (true) {} }}) + """#,
        "return {toJSON() { while (true) {} }}",
        "throw {toString() { while (true) {} }}",
        "new Proxy({}, {ownKeys() { while (true) {} }}); for (const x of (function* () { while (true) yield 1 })()) {}",
        "[].join.call({length: 2**53 - 1})",
        "[].reverse.call({length: 2**53 - 1})",
        "[].slice.call({length: 2**32 - 1})",
        "[].splice.call({length: 2**53 - 1}, 0, 1)",
        "[].shift.call({length: 2**53 - 1})",
        "[].unshift.call({length: 2**53 - 3}, 1)",
        "[].copyWithin.call({length: 2**53 - 1}, 0, 1)",
        "[].indexOf.call({length: 2**53 - 1}, 1)",
        "[].sort.call({length: 2**53 - 1})",
        "Array(2**32 - 1).join()",
        "[].values.call({length: 2**53 - 1}).drop(2**52).next()",
        r#"const s = "a".repeat(4e6); s.indexOf("a".repeat(2e6) + "b")"#,
        r#"const s = "a".repeat(4e6); s.includes("a".repeat(2e6) + "b")"#,
        r#"const s = "a".repeat(4e6); s.split("a".repeat(2e6) + "b")"#,
        r#"const s = "a".repeat(4e6); s.replaceAll("a".repeat(2e6) + "b", "")"#,
        r#"const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).indexOf(y)"#,
        r#"const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).includes(y)"#,
        r#"const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array(1e5).fill(x).lastIndexOf(y)"#,
        r#"const s = "a".repeat(3e6), x = s + "b", y = s + "c"; Array.from({length: 1e5}, (_, i) => i % 2 ? x : y).sort()"#,
        r#"const s = "a".repeat(3e6); for (;;) s.toUpperCase()"#,
        "const u = new Uint8Array(8e6); for (;;) u.indexOf(9)",
        r#"/(a+)+$/.test("a".repeat(40) + "b")"#,
        r#"/^(a*)*?(?:\1b)/.test("a".repeat(3e5))"#,
        // compiling a regular expression: v1's patched engine never polled there
        r#"new RegExp("[" + "\\p{RGI_Emoji}".repeat(20000) + "]", "v")"#,
        r#"new RegExp("[" + "a-z\u00c0-\u024f".repeat(1e5) + "]", "iu")"#,
        &literal,
        &one_hash,
        r#"new RegExp("|".repeat(1e6))"#,
        r#"new RegExp("\\k<b>".repeat(4e5) + "(?<b>.)", "u")"#,
        r#"new RegExp("[\\p{RGI_Emoji}" + "&&\\p{RGI_Emoji}".repeat(5e4) + "]", "v")"#,
        r#"new RegExp("[\\q{" + Array.from({length: 1e5}, (_, i) => String.fromCodePoint(0x100 + 2 * i)).join("|") + "}]", "v")"#,
    ];
    all_right(cases.map(|source| {
        let begun = cpu_time();
        let got = run_within(source, Budget { time: LIMIT, steps: u64::MAX, ..Budget::default() });
        let took = cpu_time() - begun;
        let ok = got.as_ref().is_err_and(|error| error.starts_with(Stop::Time.text())) && took < LIMIT + Duration::from_millis(900);
        right(ok, || format!("{}: {got:?} after {took:?}", source.chars().take(200).collect::<String>()))
    }));
}

/// These took minutes: they are linear now, or refused at once.
#[test]
fn long_built_ins_are_not_quadratic() {
    all_right(
        [
            r#""\u0300\u0316".repeat(3e5).normalize("NFC")"#,
            r#"("a" + "\u0316\u0300".repeat(3e5)).normalize("NFD")"#,
            r#"("\u0300".repeat(3e5) + "x").localeCompare("\u0300\u0316".repeat(3e5))"#,
            "try { ((1n << 1000000n) - 1n).toString() } catch {}",
        ]
        .map(|source| {
            let got = run_within(source, Budget { time: Duration::from_secs(1), steps: u64::MAX, ..Budget::default() });
            right(got.is_ok(), || format!("{source}: {got:?}"))
        }),
    );
    let sorts = r#"const marks = "a" + "\u0300\u0316".repeat(40) + "b"; return marks.normalize("NFD") === "a" + "\u0316".repeat(40) + "\u0300".repeat(40) + "b""#;
    assert_eq!(run(sorts).as_deref(), Ok("true"));
}

/// The sandbox's own table of them: it takes a second or two, and more than fifty if each one is searched for.
#[test]
fn many_rejections_are_not_quadratic() {
    let source = "const all = Array.from({length: 1e5}, () => Promise.reject()); await Promise.allSettled(all)";
    let got = run_within(source, Budget { memory_bytes: 256 << 20, time: Duration::from_secs(10), steps: u64::MAX });
    assert_eq!(got.as_deref(), Ok("null"));
}

/// A source with very many variables took seconds before its first instruction.
#[test]
fn time_limit_covers_the_parser() {
    let mut source = String::from("let a");
    (0..60_000).for_each(|i| write!(source, ",a{i}").unwrap());
    (0..60_000).for_each(|i| write!(source, ";a{i}").unwrap());
    let begun = cpu_time();
    let got = run_within(&source, Budget { memory_bytes: 64 << 20, steps: u64::MAX, time: Duration::from_millis(100) });
    assert!(got.as_ref().is_err_and(|error| error.starts_with(Stop::Time.text())), "{got:?}");
    let took = cpu_time() - begun;
    assert!(took < Duration::from_secs(1), "{took:?}");
}

#[test]
fn step_budget_and_prompt_waits() {
    let mut vm = Vm::open(Budget { steps: 100_000, time: AMPLE, ..Budget::default() }).unwrap();
    let error = run_script_in(&mut vm, "while (true) {}", "test.js", &[], &mut Fixture::default()).unwrap_err();
    assert!(error.starts_with(Stop::Steps.text()) && error.contains("test.js:1:"), "{error}");
    assert!((100_000..200_000).contains(&vm.steps()), "{}", vm.steps());

    // the user's time answering a prompt is not the script's; a command's is
    let slow = |source: &str| {
        let mut host = Fixture { delay: Duration::from_millis(150), ..Fixture::default() };
        run_script(source, "test.js", &[], Budget { time: Duration::from_millis(100), ..Budget::default() }, &mut host)
    };
    assert_eq!(slow(r#"return await deck.ui.pick({prompt: "Which?", items: ["a"]})"#).as_deref(), Ok(r#""b""#));
    let got = slow("return await deck.state()");
    assert!(got.as_ref().is_err_and(|error| error.starts_with(Stop::Time.text())), "{got:?}");
}

// ---- memory ---------------------------------------------------------------------------------------------------------

#[test]
fn memory_limit_has_no_escape() {
    let budget = Budget { time: Duration::from_secs(20), steps: u64::MAX, ..Budget::default() };
    all_right(
        [
            "const a = []; while (true) a.push(new Array(1000).fill(1))",
            "const a = []; for (;;) { try { a.push({}) } catch {} }",
            r#"let s = "x".repeat(1e6); const a = []; for (;;) a.push(s + a.length + "y".repeat(1e5))"#,
            "new Uint8Array(1e9)",
            "Array(1e8).fill(0)",
            r#""x".repeat(5e8).length"#,
            "const m = new Map(); for (let i = 0; ; i++) m.set(i, i)",
            "let a = []; for (let i = 0; i < 1e7; i++) a = [a]",
            "const f = () => new Promise((r) => a.push(r)); const a = []; for (;;) f()",
            r#""x".repeat(1e6).replaceAll("x", "y".repeat(100))"#,
            // while the error's text is made
            "throw {toString() { const a = []; for (;;) a.push({}) }}",
            "const e = new Error(); Object.defineProperty(e, 'stack', {get() { const a = []; for (;;) a.push({}) }}); throw e",
        ]
        .map(|source| {
            let mut vm = Vm::open(budget).unwrap();
            let got = run_script_in(&mut vm, source, "test.js", &[], &mut Fixture::default());
            let ok = got.as_ref().is_err_and(|error| error == Stop::Memory.text()) && vm.is_dead() && vm.peak_bytes() <= budget.memory_bytes;
            right(ok, || format!("{source}: {got:?}, peak {}", vm.peak_bytes()))
        }),
    );
    // garbage alone never ends a run: cycles are collected before the limit, not only past it
    let garbage = "for (let i = 0; i < 3e5; i++) { const a = [new Array(10).fill(i)]; a.push(a) } return 1";
    assert_eq!(run_within(garbage, budget).as_deref(), Ok("1"));
}

/// Memory running out at any point, the parser, the compiler and the host's functions included: an error, never a crash.
#[test]
fn memory_limit_at_every_size() {
    let (mut loaded, mut refused) = (0, 0);
    for memory_bytes in (16 * 1024..2 * 1024 * 1024).step_by(4001) {
        let budget = Budget { memory_bytes, ..Budget::default() };
        match Worker::load(FIXTURE, "f", &fixture(), budget, &mut Fixture::default()) {
            Ok(_) => loaded += 1,
            Err(error) => {
                assert_eq!(error, Stop::Memory.text(), "{memory_bytes}");
                refused += 1;
            }
        }
    }
    assert!(loaded > 10 && refused > 10, "loaded {loaded}, refused {refused}");
}

/// Memory that runs out in one of the host's functions: as it reads the script's text, and as it hands over a reply.
#[test]
fn memory_limit_inside_the_host_functions() {
    let small = Budget { memory_bytes: 1024 * 1024, ..Budget::default() };
    let mut calls = 0;
    let mut host = Always(|| {
        calls += 1;
        Ok("x".repeat(2 * 1024 * 1024))
    });
    // read back as UTF-8, this text takes twice its memory
    let log = r#"const s = "é".repeat(4e5); deck.log(s)"#;
    assert_eq!(run_script(log, "test.js", &[], small, &mut host), Err(Stop::Memory.text().into()));
    let reply = "await deck.state()";
    assert_eq!(run_script(reply, "test.js", &[], small, &mut host), Err(Stop::Memory.text().into()));
    assert_eq!(calls, 1, "only the command got to the host");
}

/// A line over the log's total isn't even read: here reading it would take more memory than there is.
#[test]
fn a_full_log_costs_nothing() {
    let mut host = Fixture::default();
    let source = r#"for (let i = 0; i < 64; i++) deck.log("x".repeat(4096)); deck.log("é".repeat(4e5)); return 1"#;
    assert_eq!(run_script(source, "test.js", &[], Budget { memory_bytes: 1024 * 1024, ..Budget::default() }, &mut host).as_deref(), Ok("1"));
    assert_eq!(host.logs.len(), 63, "with its newline, the 64th is over the total");
}

#[test]
fn worker_goes_on_after_the_deadline() {
    let host = &mut Fixture::default();
    let source = r#"
        let n = 0;
        deck.on("spin", () => { while (true) {} });
        deck.on("compile", () => { try { new RegExp("[" + "\\p{RGI_Emoji}".repeat(20000) + "]", "v") } catch { n = 9 } });
        deck.on("count", () => { if (++n !== 2) throw new Error("n = " + n); });"#;
    let mut worker = load(source, Budget { time: Duration::from_millis(50), steps: u64::MAX, ..Budget::default() }, host).unwrap();
    let mut dispatch = |event| worker.dispatch(event, "{}", "", host);
    let got = dispatch("count");
    assert!(got.as_ref().is_err_and(|error| error.starts_with("Error: n = 1")), "{got:?}");
    for event in ["spin", "compile"] {
        let got = dispatch(event);
        assert!(got.as_ref().is_err_and(|error| error.starts_with(Stop::Time.text())), "{event}: {got:?}");
    }
    assert_eq!(dispatch("count"), Ok(true));
}

#[test]
fn worker_recovers_from_a_stop_and_dies_out_of_memory() {
    let host = &mut Fixture::default();
    let budget = Budget { steps: 5_000_000, time: Duration::from_secs(20), ..Budget::default() };
    let source = r#"
        let n = 0;
        deck.on("spin", () => { while (true) {} });
        deck.on("later", () => { Promise.resolve().then(() => { n = 10 }); while (true) {} });
        deck.on("bomb", () => { const a = []; while (true) a.push({}); });
        deck.on("count", () => { if (++n !== 2) throw new Error("n = " + n); });"#;
    let mut worker = load(source, budget, host).unwrap();
    let mut dispatch = |event| worker.dispatch(event, "{}", "", host);
    let starts = |got: Result<bool, String>, want: &str| assert!(got.as_ref().is_err_and(|error| error.starts_with(want)), "{want}: {got:?}");
    starts(dispatch("count"), "Error: n = 1");
    starts(dispatch("spin"), Stop::Steps.text());
    assert_eq!(dispatch("count"), Ok(true));
    // the jobs of a run that was stopped go first in the next one
    starts(dispatch("later"), Stop::Steps.text());
    assert_eq!(dispatch("nothing"), Ok(false));
    starts(dispatch("count"), "Error: n = 11");
    assert_eq!(dispatch("bomb"), Err(Stop::Memory.text().into()));
    assert_eq!(dispatch("count"), Err(Stop::Memory.text().into()));
    assert!(worker.is_dead());
}

/// `Error.stackTraceLimit` owns the value it is set to: each one is freed, and not while its own `valueOf` runs. (A leak
/// or a double free ends the process in `JS_FreeRuntime`.)
#[test]
fn stack_trace_limit_is_freed() {
    assert_eq!(run("Error.stackTraceLimit = {}; Error.stackTraceLimit = 10; return Error.stackTraceLimit").as_deref(), Ok("10"));
    let source = r#"
        let calls = 0;
        for (let i = 0; i < 100; i++) {
            Error.stackTraceLimit = {big: new Array(100).fill(i), valueOf() { calls++; Error.stackTraceLimit = 5; return this.big.length }};
            new Error("reads it");
        }
        Error.stackTraceLimit = {left: "in place"};
        return calls"#;
    assert_eq!(run(source).as_deref(), Ok("100"));
}

struct Counting;

thread_local! {
    /// The Rust memory that this thread holds, and the most it held.
    static HELD: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

#[global_allocator]
static COUNTING: Counting = Counting;

// SAFETY: it hands every call on to the system's allocator. Counting takes no memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let (held, most) = HELD.get();
        HELD.set((held + layout.size(), most.max(held + layout.size())));
        // SAFETY: the caller's promise is the same.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        let (held, most) = HELD.get();
        HELD.set((held.saturating_sub(layout.size()), most));
        // SAFETY: as above.
        unsafe { System.dealloc(block, layout) }
    }
}

/// Answers a command with itself, and keeps only sizes, so that what is measured is the sandbox's and one reply.
#[derive(Default)]
struct Echo {
    largest_command: usize,
    lines: usize,
    longest_line: usize,
    log_bytes: usize,
}

impl Host for Echo {
    fn call(&mut self, command: Command, _: Instant) -> Result<String, NoReply> {
        let command = Typed::of(&command).text().to_string();
        self.largest_command = self.largest_command.max(command.len());
        Ok(command)
    }

    fn log(&mut self, line: &str) {
        self.lines += 1;
        self.longest_line = self.longest_line.max(line.len());
        self.log_bytes += line.len() + 1;
    }
}

/// What the sandbox copies out of the engine has the size of its limits, not of the script's strings, and isn't kept until
/// the run ends. (The engine's own memory is C's, and not counted here.)
#[test]
fn host_memory_is_bounded() {
    let most_held = |source: &str| {
        let mut host = Echo::default();
        let (before, _) = HELD.get();
        HELD.set((before, before));
        let got = run_script(source, "test.js", &[], Budget { time: AMPLE, ..Budget::default() }, &mut host);
        (HELD.get().1 - before, got, host)
    };
    let (held, got, host) = most_held(r#"const s = "x".repeat(4 << 20); for (let i = 0; i < 64; i++) console.log(s); return s.length"#);
    assert_eq!(got.as_deref(), Ok("4194304"));
    assert_eq!((host.lines, host.longest_line), (63, MAX_LOG_LINE));
    assert!(host.log_bytes <= MAX_LOG_TOTAL && held < 64 * 1024, "{held} bytes for {} of logs", host.log_bytes);

    let source = r#"
        const s = "x".repeat(200 * 1024);
        let same = 0;
        for (let i = 0; i < 100; i++) if ((await deck.call({type: "plugin.store", set: {s}})).set.s === s) same++;
        return same"#;
    let (held, got, host) = most_held(source);
    assert_eq!(got.as_deref(), Ok("100"));
    assert!(host.largest_command > 200 * 1024 && held < 1024 * 1024, "{held} bytes for commands of {}", host.largest_command);

    let (held, got, _) = most_held(r#"const s = "x".repeat(4 << 20); for (let i = 0; i < 20; i++) Promise.reject(s); throw new Error(s)"#);
    assert!(got.is_err_and(|error| error.len() == MAX_ERROR_BYTES) && held < 64 * 1024, "{held} bytes for errors");
}

// ---- isolation ------------------------------------------------------------------------------------------------------

/// A script never gets hold of the functions on the stack: with the host's own one it could send any text as a command.
#[test]
fn host_callback_stays_private() {
    let mut host = Fixture::default();
    let source = r#"
        const taken = [];
        Error.stackTraceLimit = 50;
        Error.prepareStackTrace = (_, s) => { const f = s.map((f) => f.getFunction()); taken.push(...f); return f };
        const keep = (e) => { if (typeof e.stack !== "string") taken.push(e.stack) };
        for (const type of ["agent.list", "state.get"]) await deck.call({type}).catch(keep);
        await deck.call({type: "nope", s: "✓".repeat(1e5)}).catch(keep); // thrown inside host.call
        deck.log({toJSON() { keep(new Error("in deck.log")); const o = {}; Error.captureStackTrace(o); keep(o); return 1 }});
        for (const f of taken) if (typeof f === "function") try { f('{"type":"state.get"}\n{"type":"forged"}', true) } catch {}
        return taken.length"#;
    assert_eq!(run_script(source, "test.js", &[], Budget::default(), &mut host).as_deref(), Ok("0"));
    assert_eq!(host.commands.len(), 2, "{:?}", host.commands);
}

/// And the host's function refuses such text all the same.
#[test]
fn only_one_command_passes() {
    let deep = |depth: usize| format!(r#"{{"type":"plugin.store","set":{{"a":{}{}}}}}"#, "[".repeat(depth), "]".repeat(depth));
    let prompt = r#"{"type":"plugin.prompt","kind":"text","question":"?"}"#;
    for (text, name) in [(r#"{"type":"state.get"}"#, "state.get"), (prompt, "plugin.prompt"), (&deep(20), "plugin.store")] {
        assert_eq!(command::read(text.as_bytes()).unwrap().name().as_str(), name);
    }
    for text in [
        r#"{"type":"state.get"},"id":"other""#, // closes the frame's command and goes on
        r#"{"type":"state.get"} {"type":"agent.list"}"#,
        r#"{"type":"state.get"}}"#,
        r#"{"type":"state.get","type":"agent.list"}"#, // which one counts depends on the reader
        r#"{"type":"agent.list","type":"state.get"}"#,
        r#"{"type":1}"#,
        "{}",
        r#"[{"type":"state.get"}]"#,
        r#"["state.get"]"#,
        r#"["plugin.prompt","text"]"#,
        r#"{"type":"state.get""#,
        r#""state.get""#,
        "",
        "\\",
        &deep(1000),
    ] {
        assert!(command::read(text.as_bytes()).is_err(), "{text}");
    }
    assert!(command::read(b"{\"type\":\"\xff\"}").is_err());
}

/// A script may cut an emoji in half. The host still gets text that any JSON reader takes.
#[test]
fn half_characters_are_replaced() {
    let mut host = Fixture::default();
    let source = r#"return await deck.store.set({s: "🙂".slice(0, 1) + "a🙂\\ud83d", t: "🙂".slice(1)})"#;
    let got = run_script(source, "test.js", &[], Budget::default(), &mut host).unwrap();
    assert_eq!(serde_json::from_str::<Value>(&got).unwrap(), json!({ "s": "\u{fffd}a🙂\\ud83d", "t": "\u{fffd}" }));
}

/// Making the error that a call throws which can't be sent runs script code (the `valueOf` of Error.stackTraceLimit), which may
/// call the host: that must not change the first call's error.
#[test]
fn error_text_outlives_a_reentrant_call() {
    let mut calls = 0;
    let mut host = Always(|| {
        calls += 1;
        Err(NoReply { code: "busy", message: "z".repeat(16) })
    });
    let source = r#"
        let inside = false, nested = 0;
        Error.stackTraceLimit = {valueOf() {
            if (!inside) {
                inside = true;
                deck.call({type: "state.get"}).catch(() => {});
                nested++;
                inside = false;
            }
            return 10;
        }};
        let message = "";
        try { await deck.call({type: "outer", s: "✓".repeat(1e5)}) } catch (e) { message = e.message }
        return [message, nested > 0]"#;
    assert_eq!(run_script(source, "test.js", &[], Budget::default(), &mut host).as_deref(), Ok(r#"["the command exceeds 256 KiB",true]"#));
    assert!(calls > 0, "the call inside valueOf reached the host");
}

/// The manifest's events hold against a worker that rewrites what the language gives everyone: `deck.on` doesn't use it,
/// and an event that isn't declared doesn't enter the engine, whatever listens there.
#[test]
fn undeclared_events_never_reach_the_worker() {
    let host = &mut Fixture::default();
    let source = r#"
        const on = deck.on, taken = [];
        const yes = () => true;
        const take = function (...a) { taken.push(this, a); return this };
        const push = Array.prototype.push;
        taken.push = push;
        for (const name of ["includes", "some", "every", "indexOf", "push", "map", "filter", "forEach", "concat"]) Array.prototype[name] = take;
        for (const name of ["startsWith", "endsWith", "includes", "slice"]) String.prototype[name] = yes;
        Set.prototype.has = Map.prototype.has = yes;
        Map.prototype.set = Map.prototype.get = Promise.prototype.then = take;
        Function.prototype.call = Function.prototype.apply = Function.prototype.bind = take;
        Object.defineProperty(Array.prototype, "0", {configurable: true, set() { taken.push(this) }});
        for (const name of ["matcher", "handler", "job.finished"]) Object.defineProperty(Object.prototype, name, {configurable: true, set() { taken.push(this) }});
        Array.isArray = yes;
        JSON.parse = JSON.stringify = take;
        globalThis.TypeError = globalThis.String = globalThis.Promise = globalThis.Array = globalThis.Object = take;
        let refused = 0;
        for (const name of ["job.finished", "*", "tab", "t*"]) try { on(name, () => deck.log("leaked")) } catch { refused++ }
        on("tab.*", (event) => deck.log("tab " + event.n));
        if (refused !== 4 || taken.length !== 0) throw new Error("refused " + refused + ", taken " + taken.length);"#;
    let mut worker = Worker::load(source, "m/worker/main.js", &events(&["tab.*"]), Budget::default(), host).unwrap();
    for event in ["job.finished", "tab", "session.idle", "xtab.opened"] {
        assert_eq!(worker.dispatch(event, "{}", "", host), Ok(false), "{event}");
    }
    assert_eq!(worker.dispatch("tab.opened", r#"{"n":1}"#, "", host), Ok(true));
    assert_eq!(host.logs, ["tab 1"]);

    // the sandbox's own filter, with a handler that would match
    worker.events = events(&["session.idle"]).events;
    assert_eq!(worker.dispatch("tab.opened", r#"{"n":2}"#, "", host), Ok(false));
    assert_eq!(host.logs.len(), 1);

    let declared = |names: &[&str], event| is_declared(events(names).events.as_deref(), event);
    assert!(is_declared(None, "job.finished"), "a manifest that declares none: nothing is filtered");
    assert!(!declared(&[], "job.finished") && declared(&[], "plugin.action") && declared(&[], "plugin.exec_done") && declared(&[], MISSED));
    assert!(declared(&["tab.opened"], "tab.opened") && !declared(&["tab.opened"], "tab.opened2") && declared(&["*"], "x"));
}

/// A host that panics: the engine's C frames are left first, the script can't go on with the host, and the worker still works.
#[test]
fn a_panic_of_the_host_goes_on_to_the_caller() {
    let host = &mut Fixture::default();
    let source = r#"
        deck.on("ask", () => { deck.state().catch(() => {}); for (;;) { try { deck.log("again") } catch {} } });
        deck.on("say", () => deck.log("said"));"#;
    let mut worker = load(source, Budget::default(), host).unwrap();
    let mut calls = 0;
    let mut bad = Always(|| -> Result<String, NoReply> {
        calls += 1;
        panic!("in the host")
    });
    let panic = catch_unwind(AssertUnwindSafe(|| worker.dispatch("ask", "{}", "", &mut bad))).unwrap_err();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"in the host"));
    assert_eq!(calls, 1);
    assert_eq!(worker.dispatch("say", "{}", "", host), Ok(true));
    assert_eq!(host.logs, ["said"]);
}

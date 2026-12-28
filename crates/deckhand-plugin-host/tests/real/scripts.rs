//! `deckhand-plugin-host do`: one script, what it may, and the one object that comes of it whatever happens.

use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::OsStr,
    fs,
    os::unix::{ffi::OsStrExt, fs::symlink},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc::Receiver,
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Place, Who};
use deckhand_protocol::{
    authority::{self, Asker, Plugins},
    catalogue::{
        given::{self, Edge},
        names::Reader,
    },
    command::{Command as Sent, CommandName, agents::ImageData},
    json::Typed,
    message::read_command,
    plugin::PluginCapability,
    text::Secret,
};
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::rig::{Core, Ends, SOON, TOKEN, done, ends_within, later, lines};

const UNKNOWN: &str = "Deckhand closed the connection: nobody can tell whether it was done.";

fn a_script() -> Value {
    json!({ "kind": "script", "token": TOKEN })
}
fn an_agent(level: &str) -> Value {
    json!({ "kind": "agent", "agent": "agt_1", "level": level, "token": TOKEN })
}

/// A script that runs, in a folder of its own and as `steps.js`.
struct Script {
    program: Ends,
    out: Receiver<String>,
    log: Receiver<String>,
    _folder: TempDir,
}
struct Ended {
    code: i32,
    /// All of standard output.
    text: String,
    json: Value,
    log: Vec<String>,
}
/// `do` with these words. **It is never without a socket**: it would look for the core of whoever runs the tests.
fn command(socket: &Path, words: &[impl AsRef<OsStr>]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_deckhand-plugin-host"));
    command.arg("do").args(words).env("DECKHAND_SOCKET", socket).env("DECKHAND_TOKEN", TOKEN);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}
impl Script {
    fn start(socket: &Path, source: &str, words: &[&str]) -> Self {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("steps.js"), source).unwrap();
        let mut program = Ends(command(socket, &[&["steps.js"], words].concat()).current_dir(&folder).spawn().unwrap());
        let (out, log) = (lines(program.0.stdout.take().unwrap()), lines(program.0.stderr.take().unwrap()));
        Self { program, out, log, _folder: folder }
    }
    #[track_caller]
    fn ended(mut self) -> Ended {
        let status = ends_within(&mut self.program, SOON).expect("it ends");
        let (out, log): (Vec<_>, Vec<_>) = (self.out.iter().collect(), self.log.iter().collect());
        let [text] = &out[..] else { panic!("one line, and not {out:?}. {log:#?}") };
        let json: Value = serde_json::from_str(&text.replace(r"\ud800", "")).unwrap();
        let code = status.code().unwrap();
        assert_eq!((json["ok"] == true, json.get("error").is_some_and(Value::is_string)), (code == 0, code != 0), "{text}");
        assert!(!text.contains(TOKEN) && !log.iter().any(|line| line.contains(TOKEN)), "{text} {log:?}");
        Ended { code, text: text.clone(), json, log }
    }
}
impl Ended {
    #[track_caller]
    fn failed(&self, code: i32) -> &str {
        assert_eq!(self.code, code, "{} {:?}", self.text, self.log);
        self.json["error"].as_str().unwrap()
    }
}

/// It needs no core for this. What the script made goes through as it is, and what it logs is somewhere else.
#[test]
fn what_it_returns_and_what_it_was_given() {
    let nowhere = tempfile::tempdir().unwrap();
    let ran = |source: &str, words: &[&str]| Script::start(&nowhere.path().join("core.sock"), source, words).ended();
    for (source, text) in [
        ("return { b: 1, a: [1.50, 1e21] }", r#"{"ok":true,"result":{"b":1,"a":[1.5,1e+21]}}"#),
        ("return '\\ud800'", r#"{"ok":true,"result":"\ud800"}"#),
        ("#!/usr/bin/env deckhand\nawait null", r#"{"ok":true,"result":null}"#),
    ] {
        let ended = ran(source, &[]);
        assert_eq!((&*ended.text, ended.code, ended.log.len()), (text, 0, 0), "{source}");
    }

    // What stands behind `--` is the script's, byte for byte.
    let its = ["--cap", "exec", "--timeout=5", "", " a\tb\n", "--", "-", "007", "\"1\"", "[1]", "é", "null"];
    let ended = ran("return deck.args", &[&["one", "--cap", "focus", "two", "--"], &its[..]].concat());
    assert_eq!(ended.json["result"], json!([&["one", "two"], &its[..]].concat()));

    let ended = ran("console.log('a', 1); deck.log({ b: 2 }); return 3", &[]);
    assert_eq!((&ended.json["result"], ended.log), (&json!(3), vec!["a\t1".to_string(), r#"{"b":2}"#.into()]));

    let ended = ran("\nthrow new TypeError('its own')", &[]);
    assert!(ended.failed(1).starts_with("TypeError: its own\n    at <anonymous> (steps.js:2:"), "{}", ended.text);
    // Each flag is what stops it: without one the same script gets to its end.
    for (source, flag, says) in [
        ("const from = Date.now(); while (Date.now() - from < 400); return 1", "--timeout-ms=1e2", "execution deadline exceeded"),
        ("let n = 0; while (n < 100000) n++; return 1", "--max-steps=1000", "instruction budget exceeded"),
        ("new Uint8Array(2 << 20); return 1", "--max-memory-mb=1", "memory limit exceeded"),
    ] {
        assert_eq!(ran(source, &[]).json["result"], json!(1), "{source}");
        let ended = ran(source, &[flag]);
        assert!(ended.failed(1).contains(says), "{source}: {}", ended.text);
    }
    for (source, words, says) in [
        ("return (", &[][..], "SyntaxError"),
        ("await deck.state()", &[], "cannot connect to Deckhand"),
        ("await deck.exec('ls')", &[], "only in a plugin's worker"),
        ("await deck.call({ type: 'nope' })", &[], "There is no command \"nope\"."),
    ] {
        let ended = ran(source, words);
        assert!(ended.failed(1).contains(says), "{source}: {}", ended.text);
    }
}

#[test]
fn whoever_calls_it_wrongly_is_told_what_would_be_right() {
    let folder = tempfile::tempdir().unwrap();
    let nowhere = folder.path().join("core.sock");
    let ran = |words: &[&OsStr]| {
        let run = command(&nowhere, words).current_dir(&folder).output().unwrap();
        let (text, log) = (String::from_utf8(run.stdout).unwrap(), String::from_utf8(run.stderr).unwrap());
        assert_eq!((text.lines().count(), &*log), (1, ""), "{text}");
        let json: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["ok"], false);
        (run.status.code().unwrap(), json["error"].as_str().unwrap().to_string())
    };
    // (a script that would run says so)
    fs::write(folder.path().join("good.js"), "return 'it ran'").unwrap();
    for (line, says) in [
        ("", "file"),
        ("--cap focus", "file"),
        ("good.js --cap", "A value is missing after --cap"),
        ("good.js --cap exec", "`--cap` takes display, read_state, focus, send_text, run_process, file_write, network, harness_rules, and not \"exec\"."),
        ("good.js --cap display,service", "and not \"service\"."),
        ("good.js --cap Display", "and not \"Display\"."),
        ("good.js --cap focus --cap display", "Give it once, with commas between several: `--cap ONE,TWO`."),
        ("good.js --timeout-ms 99", "`--timeout-ms` is 100 to 600000, and not 99."),
        ("good.js --timeout-ms 600001", "`--timeout-ms` is 100 to 600000"),
        ("good.js --timeout-ms 5s", "--timeout-ms"),
        ("good.js --max-memory-mb 0", "`--max-memory-mb` is 1 to 256, and not 0."),
        ("good.js --max-memory-mb 257", "`--max-memory-mb` is 1 to 256"),
        ("good.js --max-steps 999", "`--max-steps` is 1000 to 1000000000, and not 999."),
        ("good.js --max-steps 1000000001", "`--max-steps` is 1000 to 1000000000"),
        ("good.js --max-steps 1000.5", "--max-steps"),
        ("good.js --max-steps 1e30", "--max-steps"),
        ("good.js --max-steps -1", "--max-steps"),
        ("good.js --what", "There is no argument `what` here."),
        ("good.js -h", "There is no flag \"-h\" here. What the script gets stands after `--`."),
        ("-x good.js", "There is no flag \"-x\" here."),
        // as they were in v1
        ("good.js --timeout 5", "`--timeout` is `--timeout-ms` now, in milliseconds."),
        ("good.js --max-mem-mb=5", "`--max-mem-mb` is `--max-memory-mb` now."),
        ("--max-instructions 5000 good.js", "`--max-instructions` is `--max-steps` now."),
        ("none.js", "there is no file none.js"),
        ("old.lua", "runs JavaScript"),
    ] {
        let words: Vec<_> = line.split_whitespace().map(OsStr::new).collect();
        let (code, why) = ran(&words);
        assert!(code == 2 && why.contains(says), "{line}: {code} {why}");
    }
    assert!(ran(&[OsStr::from_bytes(b"\xff.js")]).1.contains("isn't UTF-8"));

    let file = |name: &str, bytes: &[u8]| fs::write(folder.path().join(name), bytes).unwrap();
    symlink(folder.path().join("good.js"), folder.path().join("link.js")).unwrap();
    file("full.js", &[b' '; 1 << 20]);
    file("over.js", &[b' '; (1 << 20) + 1]);
    file("latin.js", b"return '\xe9'");
    for (name, code, says) in [("link.js", 2, "is a link"), (".", 2, "isn't a plain file"), ("over.js", 2, "larger than 1024 KiB"), ("latin.js", 1, "SyntaxError: it isn't UTF-8")] {
        let (was, why) = ran(&[name.as_ref()]);
        assert!(was == code && why.contains(says), "{name}: {was} {why}");
    }
    let full = command(&nowhere, &["full.js"]).current_dir(&folder).output().unwrap();
    assert_eq!((full.status.code(), &full.stdout[..]), (Some(0), &b"{\"ok\":true,\"result\":null}\n"[..]));

    for flag in ["--help", "-h", "help"] {
        let help = command(&nowhere, &[flag]).output().unwrap();
        let text = String::from_utf8(help.stdout).unwrap();
        assert!(help.status.success() && ["--cap", "--timeout-ms", "--max-memory-mb", "--max-steps"].iter().all(|flag| text.contains(flag)), "{text}");
    }
}

/// Nobody reads what it logs, or its result. It ends all the same, and says what it can.
#[test]
fn it_ends_also_if_nobody_listens() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("steps.js"), "for (let i = 0; i < 100; i++) deck.log('x'.repeat(4000)); return 1").unwrap();
    let start = |out: Stdio| Ends(command(&folder.path().join("core.sock"), &["steps.js"]).current_dir(&folder).stdout(out).spawn().unwrap());
    let mut program = start(Stdio::piped());
    let out = lines(program.0.stdout.take().unwrap());
    let status = ends_within(&mut program, SOON).expect("it ends");
    assert_eq!((status.code(), out.recv().unwrap()), (Some(0), r#"{"ok":true,"result":1}"#.into()));

    let nobody_reads = || {
        let (reader, writer) = std::io::pipe().unwrap();
        drop(reader);
        start(writer.into())
    };
    // (its log stays unread, too: so there is no room for that sentence either)
    assert_eq!(ends_within(&mut nobody_reads(), SOON).expect("it ends").code(), Some(1));
    let mut program = nobody_reads();
    let log: Vec<_> = lines(program.0.stderr.take().unwrap()).iter().collect();
    assert_eq!(ends_within(&mut program, SOON).expect("it ends").code(), Some(1));
    assert!(log.len() == 66 && log[65].starts_with("deckhand do: its result reached nobody"), "{} lines, and {:?}", log.len(), log.last());
}

/// It may have been done. So it says that, whatever the script makes of the error, and nothing is sent twice.
#[test]
fn a_lost_answer_is_neither_a_yes_nor_a_no() {
    const CLOSE: &str = "deck.call({ type: 'tab.close', tab: 'tab_1' })";
    for (source, says) in [(format!("await {CLOSE}"), "Error: "), (format!("await {CLOSE}.catch(() => {{ throw 'its own' }})"), "its own")] {
        for core_goes in [false, true] {
            let mut core = Core::with(a_script());
            core.plans("tab.close", json!({ "how": "later", "did": true }));
            let script = Script::start(&core.socket(), &source, &["--cap", "run_process", "--timeout-ms", "3000"]);
            core.runs("tab.close");
            if core_goes {
                drop(core);
            } else {
                core.does(json!({ "do": "restart", "keeps_store": true }));
                assert_eq!(core.asked("tab.close").len(), 1);
            }
            let ended = script.ended();
            let why = ended.failed(1);
            assert!(why.starts_with(says) && why.contains("nobody can tell whether it was done") && (core_goes || why.contains(UNKNOWN)), "{why}");
        }
    }
    // Of several, the one that may have been done is said: here the last of them, and then the first.
    let mut core = Core::with(a_script());
    core.plans("tab.close", json!({ "how": "later", "did": true }));
    let folder = tempfile::tempdir().unwrap();
    let comes = folder.path().join("core.sock");
    let source = format!("for (let n = 0; ; n++) try {{ await {CLOSE} }} catch (e) {{ if (n === 0) deck.log('none'); if (!e.message.includes('nothing was done')) throw 'its own' }}");
    let script = Script::start(&comes, &source, &["--cap", "run_process"]);
    script.log.recv_timeout(SOON).unwrap();
    symlink(core.socket(), &comes).unwrap();
    core.runs("tab.close");
    core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "It is off." } }));
    assert_eq!(script.ended().failed(1), "its own\ntab.close: It is off: nobody can tell whether it was done.");
    let source = format!("await {CLOSE}.catch(() => {{}}); await deck.state().catch((e) => deck.log(e.message)); throw 'its own'");
    let script = Script::start(&core.socket(), &source, &["--cap", "run_process,read_state"]);
    core.runs("tab.close");
    core.does(json!({ "do": "end_link", "link": 2, "why": { "code": "switched_off", "message": "It is off." } }));
    let ended = script.ended();
    assert_eq!((ended.failed(1), &*ended.log), ("its own\ntab.close: It is off: nobody can tell whether it was done.", &["It is off: nothing was done.".to_string()][..]));

    // One that takes too long, and one that the script goes on after.
    let mut core = Core::with(a_script());
    core.plans("tab.close", json!({ "how": "later", "did": true }));
    let ended = Script::start(&core.socket(), &format!("await {CLOSE}"), &["--cap", "run_process", "--timeout-ms", "300"]).ended();
    let why = ended.failed(1);
    assert!(why.starts_with("execution deadline exceeded") && why.contains("\ntab.close: no answer from Deckhand in time: "), "{why}");
    let script = Script::start(&core.socket(), &format!("return await {CLOSE}.catch((e) => e.code)"), &["--cap", "run_process"]);
    core.runs("tab.close");
    core.runs("tab.close");
    core.does(json!({ "do": "restart", "keeps_store": true }));
    let ended = script.ended();
    assert_eq!((ended.failed(1), &ended.json["result"]), (&*format!("tab.close: {UNKNOWN}"), &json!("interrupted")), "what it returned is there, too");
    // If it is known that nothing was done, the script's own word counts.
    let nowhere = tempfile::tempdir().unwrap();
    let ended = Script::start(&nowhere.path().join("core.sock"), &format!("return await {CLOSE}.catch((e) => e.code)"), &["--cap", "run_process", "--timeout-ms", "300"]).ended();
    assert_eq!((ended.code, ended.json["result"].is_string()), (0, true), "{}", ended.text);
}

/// Whoever doesn't give it its token has no script that reaches anything, and a refusal is the core's own word.
#[test]
fn what_the_core_says_goes_through() {
    let mut core = Core::with(a_script());
    core.plans("state.get", json!({ "how": "refused", "refusal": { "code": "busy", "message": "Later." } }));
    let ended = Script::start(&core.socket(), "return await deck.state().catch((e) => [e.code, e.message])", &[]).ended();
    assert_eq!(ended.json["result"], json!(["busy", "Later."]));
    let ended = Script::start(&core.socket(), "\n  await deck.state()", &[]).ended();
    assert!(ended.failed(1).starts_with("Error: Later.\n") && ended.text.contains("steps.js:2:"), "{}", ended.text);

    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("steps.js"), "return await deck.state()").unwrap();
    for (token, says) in [(Some("hunter2-of-yesterday"), "nothing was done"), (None, "no Deckhand token found")] {
        let mut stranger = command(&core.socket(), &["steps.js"]);
        stranger.current_dir(&folder).env_remove("DECKHAND_TOKEN").envs(token.map(|token| ("DECKHAND_TOKEN", token)));
        let run = stranger.output().unwrap();
        let text = String::from_utf8([run.stdout, run.stderr].concat()).unwrap();
        assert!(run.status.code() == Some(1) && text.contains(says) && !text.contains("hunter2"), "{text}");
    }
}

/// The question stays with the user when the script has ended, and what they agree to is done.
#[test]
fn what_the_user_has_to_agree_to_waits_for_them_and_not_for_the_script() {
    let mut core = Core::with(a_script());
    core.plans("tab.close", done(json!({})));
    core.does(json!({ "do": "ask_first", "command": "tab.close", "words": "A program still runs there." }));
    let script = Script::start(&core.socket(), "await deck.call({ type: 'tab.close', tab: 'tab_1' })", &["--cap", "run_process"]);
    let ended = script.ended();
    let why = ended.failed(1);
    assert!(why.starts_with("Error: The user is asked first: ") && why.contains("A program still runs there."), "{why}");
    core.next(|line| line["is"] == "closed");
    let asked = core.said(|line| line["text"].as_str().is_some_and(|text| text.contains(r#""ask":"ask_"#)));
    let (_, ask) = asked[0]["text"].as_str().unwrap().split_once(r#""ask":""#).unwrap();
    core.does(json!({ "do": "decide", "ask": ask.split('"').next(), "yes": true }));
    core.runs("tab.close");
}

/// What its caller's token does is what it does: no word of its arguments has it, and no program reads it there.
#[test]
fn its_token_is_in_no_argument() {
    let mut core = Core::with(a_script());
    core.plans("state.get", later());
    let script = Script::start(&core.socket(), "deck.log(typeof process, Object.keys(deck).join()); await deck.state().catch((e) => { throw e })", &["--timeout-ms", "2000"]);
    core.runs("state.get");
    let shown = Command::new("ps").args(["-ww", "-o", "args=", "-p", &script.program.0.id().to_string()]).output().unwrap();
    let shown = String::from_utf8_lossy(&shown.stdout).into_owned();
    assert!(shown.contains("do steps.js") && !shown.contains(TOKEN), "{shown}");
    core.does(json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "It is off." } }));
    let ended = script.ended();
    assert!(ended.failed(1).contains("It is off: "), "{}", ended.text);
}

// ---- rights ---------------------------------------------------------------------------------------------------------

/// As an example of the catalogue has it, or as it stands here: a command of each name that a capability is for, and of all that
/// agents have.
fn commands() -> BTreeMap<CommandName, Sent> {
    struct Nowhere;
    impl Edge for Nowhere {
        fn reader(&self) -> Reader<'_> {
            Reader::Line
        }
        fn whole(&self, path: &str) -> Result<String, String> {
            Ok(path.into())
        }
        fn input(&self) -> Result<String, String> {
            Ok("a text".into())
        }
        fn picture(&self, _: &str) -> Result<ImageData, String> {
            serde_json::from_value(json!({ "mime": "image/png", "data": "iVBORw0KGgo=" })).map_err(|why| why.to_string())
        }
        fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
            Ok([("plugin.toml".into(), format!("from {path}"))].into())
        }
    }
    let example = |name: &CommandName| {
        let entry = name.entry()?;
        let words = given::split(entry.example).unwrap();
        Some((*name, given::command(*name, given::words(entry.args, &words, &Nowhere).unwrap(), &Nowhere).unwrap()))
    };
    let mut commands: BTreeMap<_, _> = CommandName::ALL.iter().filter_map(example).collect();
    for it in [
        json!({ "type": "plugin.register_action", "action": "a", "title": "A" }),
        json!({ "type": "plugin.prompt", "kind": "confirm", "question": "?" }),
        json!({ "type": "plugin.store" }),
        json!({ "type": "plugin.report", "ended": { "how": "well" } }),
        json!({ "type": "plugin.exec", "command": { "kind": "shell", "line": "ls" } }),
        json!({ "type": "plugin.exec_status", "exec": "exec_1" }),
        json!({ "type": "plugin.exec_cancel", "exec": "exec_1" }),
        json!({ "type": "agent.rule.set", "harness": "pi", "row": "pi-subagents", "status": [], "update": "pi update" }),
        json!({ "type": "agent.rule.remove", "rule": "rule_1" }),
    ] {
        let it = read_command(it.to_string().as_bytes()).unwrap();
        commands.insert(it.name(), it);
    }
    let missing: Vec<_> = CommandName::ALL.iter().filter(|name| authority::row(**name).plugins != Plugins::Never && !commands.contains_key(name)).collect();
    assert!(missing.is_empty(), "a capability is for {missing:?}, so an example belongs here");
    commands
}

/// **No script gets more than its caller, nor more than was asked for.** Whoever calls, whatever they ask for and whatever the
/// command: it leaves only if a plugin with those capabilities may send it (`authority::offers`). And what the core answers then is
/// what it answers its caller, who sends the same without a script.
#[test]
fn a_script_may_what_was_asked_for_and_its_caller_may() {
    let commands = commands();
    let source =
        format!("const ends = {{}}; for (const it of {}) ends[it.type] = await deck.call(it).then(() => 'done', (e) => e.code); return ends", Typed::of(&commands.values().collect::<Vec<_>>()).text());
    let word = |it: &PluginCapability| Typed::of(it).text().trim_matches('"').to_string();
    let scripts: Vec<_> = PluginCapability::ALL.iter().copied().filter(|it| !matches!(it, PluginCapability::Exec | PluginCapability::Service | PluginCapability::UiOverride)).collect();
    let mut asked_for: Vec<_> = scripts.iter().map(|it| (vec![format!("--cap={}", word(it))], vec![*it])).collect();
    asked_for.push((vec!["--cap=".into()], vec![]));
    asked_for.push((vec![format!("--cap={}", scripts.iter().map(word).collect::<Vec<_>>().join(","))], scripts.clone()));
    asked_for.push((vec![], vec![PluginCapability::Display, PluginCapability::ReadState, PluginCapability::Focus]));

    let (mut left, mut stayed, mut refused) = (0, 0, 0);
    for caller in [a_script(), an_agent("strict"), an_agent("free")] {
        let mut core = Core::with(caller.clone());
        for name in commands.keys() {
            core.plans(name.as_str(), json!({ "how": "refused", "refusal": { "code": "gone", "message": "It got through." } }));
        }
        for (flag, may) in &asked_for {
            // (each time a new one: some commands are about what came before)
            core.does(json!({ "do": "restart", "keeps_store": false }));
            let soon = || Instant::now() + Duration::from_secs(20);
            let place = Place { socket: core.socket(), who: Who::Program { token: Secret::new(TOKEN) }, version: None };
            let mut client = Client::connect(place, soon()).unwrap();
            let mut itself = BTreeMap::new();
            for (name, command) in commands.iter().filter(|(name, _)| authority::offers(Asker::Plugin(may), **name)) {
                let end = match client.call_any(command.clone(), soon()).unwrap() {
                    Answer::Done(_) => "done",
                    Answer::Refused(refusal) => refusal.code().as_str(),
                    Answer::Asks(_) => "needs_confirmation",
                };
                itself.insert(*name, end);
            }
            drop(client);

            core.does(json!({ "do": "restart", "keeps_store": false }));
            let before = core.said(|line| line["is"] == "said").len();
            let flags: Vec<_> = flag.iter().map(String::as_str).chain(["--timeout-ms=20000"]).collect();
            let ended = Script::start(&core.socket(), &source, &flags).ended();
            assert_eq!(ended.code, 0, "{}", ended.text);
            let said = core.said(|line| line["is"] == "said");
            let sent: BTreeSet<String> = said[before..].iter().filter_map(|line| Some(serde_json::from_str::<Value>(line["text"].as_str()?).ok()?["command"]["type"].as_str()?.to_string())).collect();
            for name in commands.keys() {
                let what = format!("{} {} {flags:?} {name}", caller["kind"], caller["level"]);
                let end = itself.get(name);
                assert_eq!(sent.contains(name.as_str()), end.is_some(), "{what}");
                assert_eq!(ended.json["result"][name.as_str()], *end.unwrap_or(&"given_less"), "{what}");
                *(match end {
                    None => &mut stayed,
                    Some(&"gone") => &mut left,
                    Some(_) => &mut refused,
                }) += 1;
            }
        }
    }
    println!("{left} got through, {stayed} stayed here, {refused} were the core's to refuse or to ask about");
    assert!(left > 200 && stayed > 1000 && refused > 50);
}

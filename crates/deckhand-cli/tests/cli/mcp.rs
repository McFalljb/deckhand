//! `deckhand mcp`, as a harness has it: a program that answers lines, in front of the core's real engine. What the orders of
//! calls, cancels and answers can do to each other is tested in `src/mcp/tests.rs`, all of them.

use std::{
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::fs::{PermissionsExt, symlink},
    process::{Child, ChildStdin, Command, Stdio},
    sync::mpsc::{Receiver, channel},
    thread,
    time::{Duration, Instant},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_protocol::catalogue::{
    Does,
    given::{self, Named},
};
use serde_json::{Value, json};

use crate::rig::{Core, Desk, SOON, TOKEN};

/// Ends a program that hasn't ended by itself.
struct Program(Child);
impl Program {
    fn new(program: &mut Command) -> Self {
        Self(program.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().unwrap())
    }
    /// It does that by itself, within a second or so.
    fn ends(&mut self) -> Option<i32> {
        let began = Instant::now();
        loop {
            if let Some(ended) = self.0.try_wait().unwrap() {
                return ended.code();
            }
            assert!(began.elapsed() < Duration::from_secs(5), "it goes on");
            thread::sleep(Duration::from_millis(5));
        }
    }
}
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The harness's side: it runs the server, and reads what that says.
struct Harness {
    server: Program,
    to: Option<ChildStdin>,
    from: Receiver<Value>,
    /// What it hasn't looked at yet.
    said: Vec<Value>,
}
impl Harness {
    fn new(desk: &Desk, line: &str) -> Self {
        Self::of(&mut desk.deckhand(line))
    }
    fn of(program: &mut Command) -> Self {
        let mut server = Program::new(program);
        let (to, lines) = (server.0.stdin.take(), BufReader::new(server.0.stdout.take().unwrap()).lines());
        let (says, from) = channel();
        // (it ends with the server)
        thread::spawn(move || lines.map_while(Result::ok).try_for_each(|line| says.send(serde_json::from_str(&line).expect("each line is JSON"))));
        Self { server, to, from, said: vec![] }
    }
    fn writes(&mut self, bytes: &[u8]) {
        let to = self.to.as_mut().unwrap();
        to.write_all(bytes).unwrap();
        to.flush().unwrap();
    }
    fn says(&mut self, line: &Value) {
        self.writes(format!("{line}\n").as_bytes());
    }
    fn asks(&mut self, id: u64, method: &str, params: &Value) {
        self.says(&json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }));
    }
    fn calls(&mut self, id: u64, tool: &str, arguments: &Value) {
        self.asks(id, "tools/call", &json!({ "name": tool, "arguments": arguments }));
    }
    fn cancels(&mut self, id: u64) {
        self.says(&json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id, "reason": "x" } }));
    }
    /// The next line that is this one. What came before it stays.
    fn next(&mut self, is: impl Fn(&Value) -> bool) -> Value {
        loop {
            if let Some(at) = self.said.iter().position(&is) {
                return self.said.remove(at);
            }
            let line = self.from.recv_timeout(SOON).unwrap_or_else(|_| panic!("nothing more came after {:#?}", self.said));
            self.said.push(line);
        }
    }
    fn answer(&mut self, id: u64) -> Value {
        self.next(|line| line["id"] == id)
    }
    /// What a call gave: the text, and whether it failed.
    fn did(&mut self, id: u64) -> (String, bool) {
        let result = self.answer(id)["result"].take();
        (result["content"][0]["text"].as_str().unwrap().into(), result["isError"].as_bool().unwrap())
    }
    /// By name.
    fn tools(&mut self, id: u64) -> Vec<String> {
        self.asks(id, "tools/list", &json!({}));
        let answer = self.answer(id);
        answer["result"]["tools"].as_array().unwrap_or_else(|| panic!("{answer}")).iter().map(|tool| tool["name"].as_str().unwrap().into()).collect()
    }
    /// It says no more. What was still to come, and the exit code.
    fn ends(mut self) -> (Vec<Value>, Option<i32>) {
        drop(self.to.take());
        let code = self.server.ends();
        self.said.extend(self.from.iter());
        (self.said, code)
    }
}

fn agent(level: &str) -> Value {
    json!({ "kind": "agent", "agent": "agt_1", "level": level, "token": TOKEN })
}
/// What `deckhand-gen` has written of a harness's tools.
fn sample(name: &str) -> Value {
    let path = format!("{}/../../schema/v2/agent/mcp/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}
fn names(sample: &Value) -> Vec<&str> {
    sample["tools"].as_array().unwrap().iter().map(|tool| tool["name"].as_str().unwrap()).collect()
}

/// v1's `mcp_stream`, and what else a line can be.
#[test]
fn each_line_has_its_answer() {
    let core = Core::of(agent("free"));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    let begin = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": { "padding": "x".repeat(20_000), "protocolVersion": "2025-03-26" } }).to_string() + "\r\n";
    let (first, rest) = begin.split_at(9000);
    harness.writes(first.as_bytes());
    harness.writes(rest.as_bytes());
    let begun = harness.answer(1);
    assert_eq!((&begun["jsonrpc"], &begun["result"]["protocolVersion"], &begun["result"]["serverInfo"]["name"]), (&json!("2.0"), &json!("2025-03-26"), &json!("deckhand")));
    assert_eq!((&begun["result"]["capabilities"], &begun["result"]["instructions"]), (&json!({ "tools": { "listChanged": true } }), &sample("claude")["instructions"]));
    harness.asks(2, "initialize", &json!({}));
    assert_eq!(harness.answer(2)["result"]["protocolVersion"], "2025-06-18");

    // What nobody waits for has no answer: a notice, an answer, an empty line.
    harness.writes(b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n\n  \r\n{\"jsonrpc\":\"2.0\",\"id\":7,\"result\":{}}\n");
    let ids = [json!(7), json!("7"), json!("a\"b"), json!(-1.5), json!("")];
    let mut lines: Vec<_> = ids.iter().map(|id| (json!({ "jsonrpc": "2.0", "id": id, "method": "ping" }).to_string(), id.clone(), Value::Null)).collect();
    lines.extend([
        (r#"{"jsonrpc":"2.0","id":20,"method":"resources/list"}"#.to_string(), json!(20), json!(-32601)),
        (r#"{"jsonrpc":"2.0","id":21,"method":"tools/call","params":{"name":"unknown"}}"#.into(), json!(21), json!(-32602)),
        (r#"{"jsonrpc":"2.0","id":22,"method":"tools/call","params":{}}"#.into(), json!(22), json!(-32602)),
        (r#"{"jsonrpc":"2.0","id":null,"method":"ping"}"#.into(), Value::Null, json!(-32600)),
        (r#"[{"jsonrpc":"2.0","id":23,"method":"ping"}]"#.into(), Value::Null, json!(-32600)),
        (r#"{"jsonrpc":"2.0","id":24}"#.into(), Value::Null, json!(-32600)),
        ("not json".into(), Value::Null, json!(-32700)),
        (r#"{"jsonrpc":"2.0","id":25,"id":26,"method":"ping"}"#.into(), Value::Null, json!(-32700)),
        ("[".repeat(100_000), Value::Null, json!(-32700)),
        ("x".repeat((16 << 20) + 9), Value::Null, json!(-32600)),
    ]);
    for (line, id, code) in &lines {
        harness.writes(line.as_bytes());
        harness.writes(b"\n");
        let answer = harness.next(|_| true);
        let shown = &line[..80.min(line.len())];
        assert!(answer["jsonrpc"] == "2.0" && answer["id"] == *id && answer["error"]["code"] == *code, "{shown}: {answer}");
        assert_eq!(answer.get("result"), code.is_null().then_some(&json!({})), "{shown}: {answer}");
    }
    // The last line has no end, so nobody knows whether that is all of it.
    harness.writes(br#"{"jsonrpc":"2.0","id":3,"method":"ping"}"#);
    assert_eq!(harness.ends(), (vec![], Some(0)));
}

#[test]
fn a_harness_has_what_its_agent_may_use_and_nothing_if_nobody_knows() {
    let mut core = Core::of(agent("free"));
    for (line, name) in [("claude", "claude"), ("claude --no-shell", "claude-no-shell"), ("codex", "codex"), ("copilot --no-shell", "copilot-no-shell"), ("other", "other")] {
        let mut harness = Harness::new(&core.desk, &format!("mcp --profile {line}"));
        harness.asks(1, "tools/list", &json!({}));
        assert_eq!(harness.answer(1)["result"]["tools"], sample(name)["tools"], "{line}");
    }
    // Less is offered to one who may less, like a script.
    let less = Core::new();
    let mut harness = Harness::new(&less.desk, "mcp --profile claude");
    let (all, some) = (sample("claude"), harness.tools(1));
    assert!(!some.is_empty() && some.len() < names(&all).len() && some.iter().all(|tool| names(&all).contains(&tool.as_str())), "{some:?}");
    // A wrong token, and none. It hears why, as often as it asks, and there is no tool.
    for token in [Some("wrong"), None] {
        core.desk.token = token;
        let mut harness = Harness::new(&core.desk, "mcp --profile claude");
        harness.asks(1, "initialize", &json!({}));
        harness.asks(2, "tools/list", &json!({}));
        harness.asks(3, "tools/list", &json!({}));
        assert!(harness.answer(1)["result"]["instructions"].as_str().unwrap().starts_with("Deckhand couldn't be asked which tools you have: "));
        for id in [2, 3] {
            let answer = harness.answer(id);
            assert!(answer["error"]["code"] == -32603 && answer.get("result").is_none(), "{token:?}: {answer}");
        }
        // (nor is it found out by calling one)
        harness.calls(4, "wait", &json!({}));
        let (text, is_error) = harness.did(4);
        assert!(is_error && text.contains(if token.is_some() { "token" } else { "DECKHAND_TOKEN is not set" }), "{text}");
    }
    assert_eq!(core.asked(), Vec::<Value>::new());
}

/// A harness asks right after it has started its servers, and that can be before the core is there.
#[test]
fn a_list_that_is_asked_for_early_waits_for_the_core() {
    let core = Core::of(agent("free"));
    let late = core.desk.work().join("late.sock");
    let mut program = core.desk.deckhand("mcp --profile claude");
    program.env("DECKHAND_SOCKET", &late);
    let mut harness = Harness::of(&mut program);
    harness.asks(1, "tools/list", &json!({}));
    harness.asks(2, "ping", &json!({}));
    harness.answer(2);
    assert!(harness.said.is_empty(), "{:?}", harness.said);
    symlink(core.desk.socket(), &late).unwrap();
    assert_eq!(harness.answer(1)["result"]["tools"], sample("claude")["tools"]);
}

#[test]
fn a_harness_hears_that_its_tools_changed() {
    let mut core = Core::of(agent("free"));
    core.replies("agent.send", &json!({ "mail": "mail_3", "state": "delivered" }));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    // (it looks twice: at its start, and for the harness)
    core.next("closed");
    assert_eq!(harness.tools(1), names(&sample("claude")));
    core.next("closed");
    // From now on the token is a script's, which has only some of an agent's commands. Nobody says so to the server, but its
    // next call finds it out.
    core.does(json!({ "do": "begin" }));
    core.does(json!({ "do": "comes", "peer": { "kind": "script", "token": TOKEN } }));
    harness.calls(2, "wait", &json!({ "nonsense": 1 }));
    harness.did(2);
    harness.next(|line| line["method"] == "notifications/tools/list_changed");
    assert!(harness.tools(3).len() < names(&sample("claude")).len());
    assert_eq!(harness.ends(), (vec![], Some(0)));
}

/// `wait` and a question to the user can take an hour.
#[test]
fn a_long_call_holds_up_nothing_and_only_the_cancelled_one_ends() {
    let mut core = Core::of(agent("free"));
    core.plans("wait", json!({ "how": "later" }));
    core.plans("ask_user", json!({ "how": "later" }));
    core.replies("agent.send", &json!({ "mail": "mail_3", "state": "delivered" }));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    harness.calls(1, "wait", &json!({ "mail": ["mail_3"] }));
    let waits = core.next("runs")["request"].clone();
    harness.calls(2, "ask_user", &json!({ "question": "Which one?" }));
    let asks = core.next("runs")["request"].clone();
    harness.calls(3, "agent_send", &json!({ "agent": "agt_5", "text": "Hello." }));
    let (text, is_error) = harness.did(3);
    assert!(!is_error && text.contains("mail_3"), "{text}");
    // One that nobody made, and one that is over, are nobody's.
    harness.cancels(99);
    harness.cancels(3);
    harness.cancels(1);
    assert_eq!(core.sent("request.cancel")["request"], waits);
    core.does(json!({ "do": "finish", "request": asks, "does": { "then": { "how": "done", "reply": { "ask": "ask_7", "chosen": ["Both"] } } } }));
    let (text, is_error) = harness.did(2);
    assert!(!is_error && text.contains("Both"), "{text}");
    // (what the cancelled one still gave is said to nobody)
    let (said, code) = harness.ends();
    assert_eq!((said, code), (vec![], Some(0)));
    assert!(core.asked().iter().all(|command| command["type"] != "request.cancel"), "one was cancelled, once");
}

/// Whoever is cancelled while the user is asked wants no answer from them either.
#[test]
fn a_question_goes_away_with_its_call() {
    let mut core = Core::of(agent("free"));
    core.does(json!({ "do": "ask_first", "command": "agent.stop", "words": "x" }));
    core.replies("agent.stop", &json!({}));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    harness.calls(1, "agent_stop", &json!({ "agent": "agt_5" }));
    let ask = core.question();
    harness.cancels(1);
    core.sent("request.cancel");
    assert!(core.is_wrong(json!({ "do": "decide", "ask": ask, "yes": true })).contains("doesn't ask"), "the user is asked no more");
    let (said, _) = harness.ends();
    assert_eq!(said, Vec::<Value>::new());
    assert!(!core.has_run("agent.stop"));
}

#[test]
fn what_nobody_knows_is_said_and_never_done_again() {
    let mut core = Core::of(agent("free"));
    core.plans("agent.send", json!({ "how": "later", "did": true }));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    let tools = harness.tools(1);
    harness.calls(2, "agent_send", &json!({ "agent": "agt_5", "text": "Hello." }));
    core.next("runs");
    core.does(json!({ "do": "restart", "keeps_store": true }));
    let (text, is_error) = harness.did(2);
    assert!(is_error && text.contains("nobody can tell whether it was done") && text.contains("Look before trying again"), "{text}");
    // It goes on with the core that is there now.
    core.replies("agent.send", &json!({ "mail": "mail_4", "state": "delivered" }));
    harness.calls(3, "agent_send", &json!({ "agent": "agt_5", "text": "Again." }));
    assert!(harness.did(3).0.contains("mail_4"));
    assert_eq!(harness.tools(4), tools);
    // (what came before the core ran it is forgotten)
    let sent: Vec<_> = core.asked().into_iter().filter(|command| command["type"] == "agent.send").map(|command| command["text"].clone()).collect();
    assert_eq!(sent, ["Again."]);
}

/// What a tool gives is the command line's own page, and it goes on in the way that this agent can take.
#[test]
fn a_tool_gives_the_page_of_the_command_line() {
    let mut core = Core::of(agent("free"));
    let text: String = (0..2500).map(|i| format!("line {i} of a page\n")).collect();
    core.replies("browser.read", &json!({ "mode": "text", "url": "https://example.com/", "title": "A \"page\"", "text": text, "chars": 1, "truncated": false, "frames": 1 }));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude --no-shell");
    let (mut line, mut id, mut lines) = ("deckhand browser read tab_7 --mode text".to_string(), 0, String::new());
    loop {
        id += 1;
        harness.calls(id, "deckhand_read", &json!({ "command": line }));
        let ((page, is_error), typed) = (harness.did(id), core.desk.shell(&line).out);
        assert!(!is_error, "{page}");
        lines.extend(page.lines().filter_map(|line| line.strip_prefix("| ")).map(|line| format!("{line}\n")));
        let more = page.trim_end().lines().last().unwrap();
        let Some(more) = more.strip_prefix("More: ") else {
            assert_eq!(page, typed, "it is the same page");
            break;
        };
        let next = more.strip_prefix("`mcp__plugin_deckhand_deckhand__deckhand_read` with ").unwrap_or_else(|| panic!("{more}"));
        line = next.into();
    }
    assert!(id > 1);
    assert_eq!(lines, text + "\n");
    // As data, too.
    harness.calls(90, "deckhand_read", &json!({ "command": "browser read tab_7 --mode text --json" }));
    let page: Value = serde_json::from_str(&harness.did(90).0).unwrap();
    assert!(page["_by_others"].as_array().unwrap().contains(&json!("text")), "{page}");
    // What changes something is for the other tool.
    core.replies("tab.close", &json!({}));
    harness.calls(91, "deckhand_read", &json!({ "command": "tab close tab_7" }));
    let (text, is_error) = harness.did(91);
    assert!(is_error && text.contains("this tool only reads"), "{text}");
    harness.calls(92, "deckhand_run", &json!({ "command": "tab close tab_7" }));
    assert_eq!(harness.did(92), ("Done.\n".into(), false));
    assert_eq!(core.asked().iter().filter(|command| command["type"] == "tab.close").count(), 1);
}

/// What v1's 32 tools were for, as lines of its command line: that is what each of them made. (`peer_read` and `peer_write` had
/// four each.)
const V1: [&str; 38] = [
    "show",
    "state",
    "comments",
    "tabs",
    "open",
    "navigate",
    "back",
    "forward",
    "reload",
    "stop",
    "read",
    "screenshot",
    "wait",
    "click",
    "type",
    "press",
    "scroll",
    "select",
    "hover",
    "upload",
    "console",
    "network",
    "app list-declared",
    "app open",
    "app call",
    "app screenshot",
    "app input",
    "app events",
    "app restart",
    "app close",
    "peer list",
    "peer pending",
    "peer read",
    "peer wait",
    "peer send",
    "peer ask",
    "peer reply",
    "peer cancel",
];
/// This starts a program, and the two tools can't (§3.14 C). One that is open they can have run again.
const NEEDS_A_SHELL: [&str; 1] = ["app.open"];

/// An agent with a shell types it. One without has the same through `deckhand_read` and `deckhand_run`, and what reaches the core
/// is the same command.
#[test]
fn what_v1s_tools_did_an_agent_without_a_shell_can_do() {
    let mut core = Core::of(agent("free"));
    let mut harness = Harness::new(&core.desk, "mcp --profile codex --no-shell");
    let lines = crate::from_v1::lines();
    let mut id = 0;
    for tool in V1 {
        let of_it: Vec<_> = lines.iter().filter(|(v1, ..)| v1.strip_prefix(tool).is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))).collect();
        assert!(!of_it.is_empty(), "{tool}: no line of v1's is known");
        for (v1, line, command) in of_it {
            let (words, name) = (given::split(line).unwrap(), command["type"].as_str().unwrap());
            let Some((Named::Command(found), _)) = given::find(&words) else { panic!("{line}") };
            core.is_busy(name);
            id += 1;
            let by = if found.entry().unwrap().does == Does::Reads { "deckhand_read" } else { "deckhand_run" };
            harness.calls(id, by, &json!({ "command": line, "input": "line 1\nline 2\n" }));
            let ((text, is_error), asked) = (harness.did(id), core.asked());
            let needs_a_shell = NEEDS_A_SHELL.contains(&name);
            assert!(is_error && text.starts_with(if needs_a_shell { "deckhand: user_only\n" } else { "deckhand: busy\n" }), "{v1}: {line}: {text}");
            assert_eq!(asked, if needs_a_shell { vec![] } else { vec![command.clone()] }, "{v1}: {line}");
        }
    }
}

#[test]
fn a_refusal_is_a_result_and_says_what_this_agent_can_do() {
    let mut core = Core::of(agent("free"));
    core.plans("agent.stop", json!({ "how": "refused", "refusal": { "code": "not_found", "message": "There is no agent agt_5." } }));
    for (line, help) in [("claude", "`deckhand help"), ("claude --no-shell", "`mcp__plugin_deckhand_deckhand__deckhand_read` with `deckhand help")] {
        let mut harness = Harness::new(&core.desk, &format!("mcp --profile {line}"));
        harness.calls(1, "agent_stop", &json!({ "agent": "agt_5" }));
        let (text, is_error) = harness.did(1);
        assert!(is_error && text.starts_with("deckhand: not_found\n") && text.contains("There is no agent agt_5."), "{text}");
        assert_eq!(core.asked().len(), 1);
        // What is wrong with the arguments, nobody is asked.
        for (id, arguments) in [(2, json!({})), (3, json!({ "agent": "agt_5", "softly": true })), (4, json!({ "agent": 5 })), (5, json!([]))] {
            harness.calls(id, "agent_stop", &arguments);
            let (text, is_error) = harness.did(id);
            assert!(is_error && text.starts_with("deckhand: bad_arguments\n") && text.contains(help), "{arguments}: {text}");
        }
        assert_eq!(core.asked(), Vec::<Value>::new());
    }
}

/// It is written down what an agent has read: only once its harness has it.
#[test]
fn news_counts_as_read_once_the_harness_has_it() {
    let mut core = Core::of(agent("free"));
    let news = |seq: u64| json!({ "seq": seq, "at": 1, "news": { "kind": "action_item", "item": { "asked": { "item": "colour", "question": "Which?" }, "rev": 1, "state": { "state": "answered", "rev": 1, "chosen": [], "text": "Blue" }, "free_text": true } } });
    core.replies("wait", &json!({ "news": [news(4), news(5)], "running": [] }));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    harness.calls(1, "wait", &json!({}));
    let (text, is_error) = harness.did(1);
    assert!(!is_error && text.matches("Blue").count() == 2, "{text}");
    assert_eq!(core.sent("news.seen")["seq"], 5);
}

#[test]
fn a_picture_is_given_as_one() {
    let mut core = Core::of(agent("free"));
    let folder = core.desk.work().join("pictures");
    fs::create_dir(&folder).unwrap();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o700)).unwrap();
    let png = b"\x89PNG\r\n\x1a\nand what it shows".to_vec();
    let mut large = png.clone();
    large.resize(4 << 20, 0);
    let mut huge = png.clone();
    huge.resize((8 << 20) + 1, 0);
    let link = folder.join("link.png");
    symlink(folder.join("small.png"), &link).unwrap();
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    for (id, name, bytes, why) in [
        (1, "small.png", Some(&png), ""),
        (2, "large.png", Some(&large), "smaller part"),
        (6, "huge.png", Some(&huge), "more than 8388608 bytes"),
        (3, "page.png", Some(&b"<html>".to_vec()), "isn't a PNG"),
        (4, "link.png", None, "link.png"),
        (5, "gone.png", None, "gone.png"),
    ] {
        let path = folder.join(name);
        bytes.into_iter().for_each(|bytes| fs::write(&path, bytes).unwrap());
        let reply = json!({ "path": path, "width": 80, "height": 60, "bytes": 1, "scale": 1.0, "rect": { "x": 0, "y": 0, "w": 80, "h": 60 }, "on_screen": true });
        core.replies("browser.screenshot", &reply);
        harness.calls(id, "browser_screenshot", &json!({ "tab": "tab_7" }));
        let result = harness.answer(id)["result"].take();
        let (text, picture) = (result["content"][0]["text"].as_str().unwrap(), &result["content"][1]);
        assert!(result["isError"] == false && text.contains("80"), "{name}: {text}");
        if why.is_empty() {
            assert_eq!(*picture, json!({ "type": "image", "data": BASE64_STANDARD.encode(&png), "mimeType": "image/png" }));
            // An app's is the same.
            core.replies("app.screenshot", &json!({ "picture": reply, "seq": 1, "tick": 1 }));
            harness.calls(10, "app_screenshot", &json!({ "tab": "tab_7" }));
            assert_eq!(harness.answer(10)["result"]["content"][1], *picture);
        } else {
            assert!(picture.is_null() && text.contains("The picture itself isn't in this answer. The reason: ") && text.contains(why), "{name}: {text}");
        }
    }
}

#[test]
fn the_token_is_said_to_nobody() {
    let mut core = Core::of(agent("free"));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    let odd = TOKEN.replace('n', "\\u006e");
    for (id, token) in [(1, TOKEN), (2, odd.as_str())] {
        harness.writes(
            format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"tools/call\",\"params\":{{\"name\":\"agent_send\",\"arguments\":{{\"agent\":\"agt_5\",\"text\":\"{token}\"}}}}}}\n").as_bytes(),
        );
        let (text, is_error) = harness.did(id);
        assert!(is_error && text.contains("DECKHAND_TOKEN") && !text.contains(TOKEN) && !text.contains(&odd), "{text}");
    }
    for (line, code) in [
        (format!(r#"{{"jsonrpc":"2.0","id":3,"method":"{TOKEN}"}}"#), -32602),
        (format!(r#"{{"jsonrpc":"2.0","id":"{TOKEN}","method":"ping"}}"#), -32600),
        (format!(r#"{{"jsonrpc":"2.0","id":4,"{TOKEN}":1,"{TOKEN}":1}}"#), -32700),
    ] {
        harness.writes(format!("{line}\n").as_bytes());
        let answer = harness.next(|_| true);
        assert!(answer["error"]["code"] == code && !answer.to_string().contains(TOKEN), "{answer}");
    }
    assert_eq!(core.asked(), Vec::<Value>::new());
    // Nor what others say of it.
    core.replies("agent.send", &json!({ "mail": "mail_3", "state": "queued", "waits": format!("for {TOKEN}") }));
    harness.calls(5, "agent_send", &json!({ "agent": "agt_5", "text": "Hello." }));
    let (text, _) = harness.did(5);
    assert!(text.contains("<secret>") && !text.contains(TOKEN), "{text}");
}

/// Nobody reads a word of it, and a call would wait for an hour. It ends all the same, and what the call waited for with it.
#[test]
fn it_ends_with_its_input_or_when_nobody_reads() {
    let mut core = Core::of(agent("free"));
    core.plans("wait", json!({ "how": "later" }));
    let wait = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": { "name": "wait", "arguments": {} } });
    let mut server = Program::new(&mut core.desk.deckhand("mcp --profile claude"));
    let (mut to, unread) = (server.0.stdin.take().unwrap(), server.0.stdout.take());
    writeln!(to, "{wait}").unwrap();
    core.next("runs");
    // (more than a pipe holds, and not so many that it takes its harness for one who is gone)
    let long = "x".repeat(200);
    for id in 0..600 {
        writeln!(to, "{}", json!({ "jsonrpc": "2.0", "id": format!("{id}{long}"), "method": "ping" })).unwrap();
    }
    drop(to);
    assert_eq!(server.ends(), Some(0));
    core.next("closed");
    drop(unread);

    let mut server = Program::new(&mut core.desk.deckhand("mcp --profile claude"));
    let mut to = server.0.stdin.take().unwrap();
    writeln!(to, "{wait}").unwrap();
    core.next("runs");
    drop(server.0.stdout.take());
    writeln!(to, "{}", json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).unwrap();
    assert_eq!(server.ends(), Some(1));
}

#[test]
fn it_is_run_for_a_harness() {
    let desk = Desk::new();
    for line in ["mcp", "mcp --profile", "mcp --profile pi", "mcp --profile claude --softly", "mcp claude"] {
        let ran = desk.run(line);
        assert!(ran.code == Some(2) && ran.out.is_empty() && ran.err.contains("`deckhand mcp --profile HARNESS`"), "{line}: {ran:?}");
    }
    assert_eq!(desk.run("mcp --profile=antigravity --no-shell").code, Some(0));
    assert!(!desk.run("help").out.contains("mcp"));
}

#[test]
fn a_wait_cannot_skip_news_that_would_be_confirmed() {
    let mut core = Core::of(agent("free"));
    core.replies(
        "wait",
        &json!({
            "news": [{
                "seq": 4, "at": 1,
                "news": {
                    "kind": "mail", "mail": "mail_1", "from": "agt_2",
                    "title": "A question", "text": "Unseen message", "expects_reply": true
                }
            }],
            "running": [{
                "task": "task_1", "kind": "command", "title": "a build", "started": 0
            }]
        }),
    );
    let mut harness = Harness::new(&core.desk, "mcp --profile claude --no-shell");
    harness.calls(1, "deckhand_read", &json!({ "command": "wait --rest running" }));
    let (text, is_error) = harness.did(1);
    assert!(is_error && text.contains("--rest"), "{text}");
    assert!(core.asked().is_empty(), "no wait was sent");
}

#[test]
fn the_list_itself_finds_out_what_changed() {
    let mut core = Core::of(agent("free"));
    let mut harness = Harness::new(&core.desk, "mcp --profile claude");
    core.next("closed");
    let all = harness.tools(1);
    assert_eq!(all, names(&sample("claude")));
    core.next("closed");
    core.does(json!({ "do": "begin" }));
    core.does(json!({ "do": "comes", "peer": { "kind": "script", "token": TOKEN } }));
    let now = harness.tools(2);
    assert!(!now.is_empty() && now.len() < all.len(), "{now:?}");
    harness.next(|line| line["method"] == "notifications/tools/list_changed");
    assert_eq!(harness.tools(3), now);
}

#[test]
fn a_broken_output_takes_back_the_question_too() {
    let mut core = Core::of(agent("free"));
    core.does(json!({ "do": "ask_first", "command": "agent.stop", "words": "Stop it?" }));
    core.replies("agent.stop", &json!({}));
    let mut server = Program::new(&mut core.desk.deckhand("mcp --profile claude"));
    let mut to = server.0.stdin.take().unwrap();
    core.next("closed"); // the initial lookup
    writeln!(
        to,
        "{}",
        json!({
            "jsonrpc": "2.0", "id": 1, "method": "tools/call",
            "params": { "name": "agent_stop", "arguments": { "agent": "agt_5" } }
        })
    )
    .unwrap();
    let ask = core.question();
    drop(server.0.stdout.take());
    writeln!(to, "{}", json!({ "jsonrpc": "2.0", "id": 2, "method": "ping" })).unwrap();
    assert_eq!(server.ends(), Some(1));
    core.next("closed");
    assert!(core.is_wrong(json!({ "do": "decide", "ask": ask, "yes": true })).contains("doesn't ask"), "the user is asked no more");
    assert!(!core.has_run("agent.stop"));
}

#[test]
fn the_help_of_a_line_tool_names_only_lines_it_can_take() {
    let core = Core::of(agent("free"));
    let mut harness = Harness::new(&core.desk, "mcp --profile codex --no-shell");
    for (id, tool, there, gone) in [(1, "deckhand_read", vec!["app list"], vec!["app open", "app restart"]), (2, "deckhand_run", vec!["app list", "app restart"], vec!["app open"])] {
        harness.calls(id, tool, &json!({ "command": "help app" }));
        let (text, is_error) = harness.did(id);
        assert!(!is_error && there.iter().all(|line| text.contains(line)) && !gone.iter().any(|line| text.contains(line)), "{tool}: {text}");
        assert_eq!(text.contains("`mcp__deckhand__deckhand_run`"), tool == "deckhand_read", "{text}");
    }
    // Of one that the other tool takes it says all, and which one that is.
    harness.calls(3, "deckhand_read", &json!({ "command": "tab close --help" }));
    harness.calls(4, "deckhand_read", &json!({ "command": "help tab close" }));
    for id in [3, 4] {
        let (text, is_error) = harness.did(id);
        println!("{text}");
        assert!(is_error == (id == 3) && text.contains("`mcp__deckhand__deckhand_run`") && !text.contains("You may not use this"), "{text}");
    }
}

#[test]
fn json_before_the_command_means_the_same_in_a_tool() {
    let mut core = Core::of(agent("free"));
    core.replies("tab.close", &json!({}));
    let mut harness = Harness::new(&core.desk, "mcp --profile codex --no-shell");
    harness.calls(1, "deckhand_run", &json!({ "command": "deckhand --json tab close tab_7" }));
    let (text, is_error) = harness.did(1);
    assert!(!is_error, "{text}");
    assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), json!({}));
    assert_eq!(core.asked(), [json!({ "type": "tab.close", "tab": "tab_7" })]);
}

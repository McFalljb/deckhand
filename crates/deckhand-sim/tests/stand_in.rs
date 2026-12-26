//! Whole conversations with the program, over its pipes.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
};

use serde_json::{Value, json};

/// It ends with the test, also with one that fails.
struct Program(Child);
impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// What the program said after each line, and before the next. In a line `req_…_` stands for what the ids of a request begin
/// with: only the core knows it.
fn play(lines: impl IntoIterator<Item = String>) -> Vec<Vec<String>> {
    let program = Command::new(env!("CARGO_BIN_EXE_deckhand-sim")).arg("stand-in").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut program = Program(program.expect("the program is built"));
    let mut to = program.0.stdin.take().unwrap();
    let mut from = BufReader::new(program.0.stdout.take().unwrap()).lines();
    let mut epoch = String::new();
    let mut heard = vec![];
    for line in lines {
        let ids = format!("req_{epoch}_00000000000000a1_");
        writeln!(to, "{}", line.replace("req_…_", &ids)).unwrap();
        let mut these = vec![];
        while !these.last().is_some_and(|line: &String| [r#"{"is":"done""#, r#"{"is":"runs""#].iter().any(|last| line.starts_with(last))) {
            let line = from.next().expect("it says when it is done").unwrap();
            if let Some((_, rest)) = line.split_once(r#"store_epoch\":\""#) {
                epoch = rest[..16].into();
            }
            these.push(line.replace(&ids, "req_…_"));
        }
        heard.push(these);
    }
    drop(to);
    assert!(from.next().is_none() && program.0.wait().unwrap().success(), "it ends when its test has no more to say");
    heard
}

/// `…` stands for anything.
fn is(line: &str, wants: &str) -> bool {
    let (first, last) = (wants.split('…').next().unwrap(), wants.split('…').next_back().unwrap());
    let mut rest = line;
    let in_order = wants.split('…').all(|part| rest.split_once(part).map(|(_, after)| rest = after).is_some());
    in_order && line.starts_with(first) && line.ends_with(last)
}
/// Each line, and what the program says to it.
fn holds(talk: &[(Value, &[&str])]) {
    let heard = play(talk.iter().map(|(says, _)| says.to_string()));
    assert_eq!(heard.len(), talk.len());
    for ((says, wants), heard) in talk.iter().zip(heard) {
        assert!(wants.len() == heard.len() && wants.iter().zip(&heard).all(|(wants, line)| is(line, wants)), "after {says}\n{heard:#?}\nisn't\n{wants:#?}");
    }
}
const DONE: &str = r#"{"is":"done"…}"#;
fn say(link: u64, message: Value) -> Value {
    json!({ "do": "say", "link": link, "text": message.to_string() })
}
fn command(link: u64, seq: u64, command: Value) -> Value {
    say(link, json!({ "type": "command", "id": format!("req_…_{seq}"), "command": command }))
}
fn close(link: u64, seq: u64) -> Value {
    command(link, seq, json!({ "type": "tab.close", "tab": "tab_1" }))
}
fn outcome(link: u64, seq: u64, of: u64) -> Value {
    command(link, seq, json!({ "type": "request.outcome", "request": format!("req_…_{of}") }))
}
fn done() -> Value {
    json!({ "do": "does", "then": { "how": "done", "reply": {} } })
}
fn subscribe(link: u64, views: &[&str]) -> Value {
    let views: Vec<_> = views.iter().map(|view| json!({ "kind": "view", "view": view })).collect();
    say(link, json!({ "type": "view.subscribe", "views": views }))
}
fn open(link: u64) -> Value {
    json!({ "do": "open", "link": link, "peer": { "kind": "browser", "device": "dev_1", "key": "k" } })
}
fn hello(link: u64, received: u64) -> Value {
    let run = json!({ "id": "00000000000000a1", "received": received });
    say(link, json!({ "type": "hello", "protocol": { "speaks": 2, "accepts": 2 }, "client": { "kind": "browser", "key": "k" }, "run": run }))
}
/// What `lines` says of a browser that has come: `begin`, `open` and its hello.
fn came(begin: Value) -> Vec<(Value, &'static [&'static str])> {
    vec![(begin, &[DONE]), (open(1), &[DONE]), (hello(1, 0), &[r#"{"is":"message","link":1,"text":"{\"type\":\"welcome\"…}"#, DONE])]
}
fn begin() -> Value {
    json!({ "do": "begin" })
}

#[test]
fn the_example_is_what_it_says() {
    let mut example: Vec<(String, Vec<&str>)> = vec![];
    for line in include_str!("../src/stand_in/lines.rs").lines().filter_map(|line| line.strip_prefix("//! ")) {
        match line.split_at_checked(2) {
            Some(("> ", line)) => example.push((line.into(), vec![])),
            Some(("< ", line)) => example.last_mut().unwrap().1.push(line),
            _ => {}
        }
    }
    assert_eq!(example.len(), 8);
    let example: Vec<(Value, &[&str])> = example.iter().map(|(says, wants)| (serde_json::from_str(says).unwrap(), &wants[..])).collect();
    holds(&example);
}

#[test]
fn what_cant_be_is_wrong_and_nothing_of_it_is_done() {
    let mut talk = vec![(open(1), &[r#"{"is":"wrong","why":"`begin` comes first"}"#, DONE] as &[_])];
    talk.extend(came(begin()));
    talk.push((subscribe(1, &["tabs", "confirmations"]), &[r#"…view.full…"#, DONE]));
    let wrong: &[(Value, &'static [&'static str])] = &[
        (json!({ "do": "dance" }), &[r#"{"is":"wrong","why":"unknown variant `dance`…"#, DONE]),
        (json!({ "do": "time" }), &[r#"{"is":"wrong","why":"missing field `now`"}"#, DONE]),
        (json!({ "do": "time", "now": 1, "then": 2 }), &[r#"{"is":"wrong","why":"unknown field `then`…"#, DONE]),
        (open(1), &[r#"{"is":"wrong","why":"link 1 comes after link 1"}"#, DONE]),
        (json!({ "do": "close", "link": 2 }), &[r#"{"is":"wrong","why":"there was no link 2"}"#, DONE]),
        (json!({ "do": "show", "views": { "tabs": {}, "tabz": {} } }), &[r#"{"is":"wrong","why":"there is no view \"tabz\""}"#, DONE]),
        (json!({ "do": "show", "views": { "client": null } }), &[r#"{"is":"wrong","why":"the view `client` is the engine's own"}"#, DONE]),
        (json!({ "do": "show", "views": { "tabs": { "tab_1": {} } } }), &[r#"{"is":"wrong","why":"`tabs`: missing field…"#, DONE]),
        (json!({ "do": "show", "views": { "notifications": { "unread": 1, "rows": [], "colour": "red" } } }), &[r#"{"is":"wrong","why":"there is no field /notifications/colour"}"#, DONE]),
        (done(), &[r#"{"is":"wrong","why":"no command asks what it does"}"#, DONE]),
        (json!({ "do": "finish", "request": "req_…_1", "does": { "then": { "how": "later" } } }), &[r#"{"is":"wrong","why":"nobody waits for req_…_1"}"#, DONE]),
        (json!({ "do": "decide", "ask": "ask_1", "yes": true }), &[r#"{"is":"wrong","why":"the engine doesn't ask ask_1"}"#, DONE]),
        (json!({ "do": "send", "link": 1, "message": { "type": "pong", "n": 1 } }), &[r#"{"is":"wrong","why":"only the engine says \"pong\""}"#, DONE]),
        (json!({ "do": "send", "link": 1, "message": { "type": "toast" } }), &[r#"{"is":"wrong","why":"missing field…"#, DONE]),
        (
            json!({ "do": "send", "link": 1, "message": { "type": "terminal.gone", "tab": "tab_1", "to": { "attach": 1 }, "refusal": { "code": "gone", "message": "x" }, "why": 1 } }),
            &[r#"{"is":"wrong","why":"there is no field /why"}"#, DONE],
        ),
        // Also one that is `null`. A field that there is may be.
        (json!({ "do": "show", "views": { "notifications": { "unread": 1, "rows": [], "colour": null } } }), &[r#"{"is":"wrong","why":"there is no field /notifications/colour"}"#, DONE]),
        (json!({ "do": "send", "link": 1, "message": { "type": "toast", "text": "x", "tone": "info", "a/b": null } }), &[r#"{"is":"wrong","why":"there is no field /a~1b"}"#, DONE]),
        (json!({ "do": "send", "link": 1, "message": { "type": "doc.patch", "doc": "doc_1", "rev": 1, "by": "1", "changes": [], "saved": null } }), &[r#"…\"doc.patch\"…"#, DONE]),
        (json!({ "do": "end_link", "link": 1, "why": { "code": "busy", "message": "x", "colour": null } }), &[r#"{"is":"wrong","why":"there is no field /colour"}"#, DONE]),
        (
            json!({ "do": "end_link", "link": 1, "why": { "code": "busy", "message": "x", "detail": { "kind": "quota", "harness": "pi", "account": null, "colour": null } } }),
            &[r#"{"is":"wrong","why":"there is no field /detail/colour"}"#, DONE],
        ),
        (json!({ "do": "begin", "large_view": 1 << 30 }), &[r#"{"is":"wrong","why":"a message has at most…"#, DONE]),
    ];
    talk.extend(wrong.iter().cloned());
    // What a command does can be wrong, too. Then whoever sent it hears that something went wrong, and nobody sees a thing.
    let refused: &[&str] = &[r#"{"is":"wrong","why":"…"}"#, r#"{"is":"message","link":1,"text":"{\"type\":\"result\"…\"internal\"…}"#, DONE];
    for (seq, does) in (1..).zip([
        json!({ "do": "time", "now": 1 }),
        json!({ "do": "does", "views": { "tabs": {} }, "then": { "how": "done", "reply": { "tab": 1 } } }),
        json!({ "do": "does", "views": { "tabs": {} }, "then": { "how": "done", "reply": {}, "large": { "/text": "eA==" } } }),
        json!({ "do": "does", "views": { "tabz": {} }, "then": { "how": "done", "reply": {} } }),
        json!({ "do": "does", "views": { "tabs": {} }, "then": { "how": "done", "reply": { "tab": null } } }),
        json!({ "do": "does", "then": { "how": "refused", "refusal": { "code": "busy", "message": "No.", "colour": "red" } } }),
    ]) {
        talk.push((close(1, seq), &[r#"{"is":"runs",…}"#]));
        talk.push((does, refused));
    }
    talk.push((outcome(1, 9, 1), &[r#"…{\"state\":\"not_run\"}…"#, DONE]));
    holds(&talk);
}

#[test]
fn a_command_does_what_the_test_says() {
    let mut talk = came(begin());
    talk.push((subscribe(1, &["tabs", "confirmations"]), &[r#"…view.full…"#, DONE]));
    let ask_first = |words: Option<&str>| json!({ "do": "ask_first", "command": "tab.close", "words": words });
    let more: &[(Value, &'static [&'static str])] = &[
        // Refused, it has moved nothing. (A field that there is may be `null`, wherever it is.)
        (close(1, 1), &[r#"{"is":"runs",…}"#]),
        (
            json!({ "do": "does", "views": { "tabs": {} }, "then": { "how": "refused", "refusal": { "code": "busy", "message": "No.", "lift": null, "detail": { "kind": "quota", "harness": "pi", "account": null } } } }),
            &[r#"…\"type\":\"result\"…\"rev\":1}…\"busy\"…\"quota\"…"#, DONE],
        ),
        // The user is asked, and says yes; the view of it comes first.
        (ask_first(Some("npm would end.")), &[DONE]),
        (close(1, 2), &[r#"…view.delta…npm would end…\"may_cancel\":true…"#, r#"…\"state\":\"needs_confirmation\"…npm would end…"#, DONE]),
        (json!({ "do": "decide", "ask": "ask_1", "yes": true }), &[r#"{"is":"runs","request":"req_…_2",…}"#]),
        (json!({ "do": "does", "then": { "how": "later" } }), &[r#"…view.delta…\"ask_1\":null…"#, DONE]),
        // Something of it is done, and then the rest.
        (json!({ "do": "finish", "request": "req_…_2", "does": { "views": { "tabs": {} }, "then": { "how": "later", "did": true } } }), &[r#"…view.full…"#, DONE]),
        (json!({ "do": "finish", "request": "req_…_2", "does": { "then": { "how": "done", "reply": {} } } }), &[r#"…\"type\":\"finished\"…\"end\":\"ok\"…"#, DONE]),
        (json!({ "do": "finish", "request": "req_…_2", "does": { "then": { "how": "later" } } }), &[r#"{"is":"wrong","why":"nobody waits…"#, DONE]),
        // And no.
        (close(1, 3), &[r#"…view.delta…"#, r#"…needs_confirmation…"#, DONE]),
        (json!({ "do": "decide", "ask": "ask_2", "yes": false }), &[r#"…view.delta…"#, r#"…\"type\":\"finished\"…\"declined\"…"#, DONE]),
        (ask_first(None), &[DONE]),
        // It is cancelled while it waits.
        (close(1, 4), &[r#"{"is":"runs",…}"#]),
        (json!({ "do": "does", "then": { "how": "later" } }), &[r#"…\"pending\"…"#, DONE]),
        (command(1, 5, json!({ "type": "request.cancel", "request": "req_…_4" })), &[r#"…\"type\":\"result\"…"#, r#"…\"type\":\"finished\"…\"cancelled\"…"#, DONE]),
        // One that is about another machine's is asked about as well.
        (command(1, 6, json!({ "type": "tab.close", "tab": "tab_1@0707070707070707" })), &[r#"{"is":"runs",…}"#]),
        (done(), &[r#"…\"end\":\"ok\"…"#, DONE]),
    ];
    talk.extend(more.iter().cloned());
    holds(&talk);
}

/// Small ones, too, where the test wants to see that.
#[test]
fn what_is_too_large_comes_as_a_stream() {
    let mut talk = came(json!({ "do": "begin", "large_view": 90 }));
    let more: &[(Value, &'static [&'static str])] = &[
        (subscribe(1, &["tabs"]), &[r#"…\"view.full\"…"#, DONE]),
        (json!({ "do": "show", "views": { "tabs": {} } }), &[r#"…\"view.full\"…"#, DONE]),
        (subscribe(1, &["tabs", "client"]), &[r#"…\"view.large\"…\"channel\":1…"#, r#"{"is":"stream","link":1,"channel":1,"bytes":"…"}"#, DONE]),
        (command(1, 1, json!({ "type": "doc.image", "doc": "doc_1", "source": "a.png" })), &[r#"{"is":"runs",…}"#]),
        (
            json!({ "do": "does", "then": { "how": "done", "reply": { "kind": "png" }, "large": { "/image": "AAEC" } } }),
            &[r#"…\"image\":{\"bytes\":3,\"channel\":2,…"#, r#"{"is":"stream","link":1,"channel":2,"bytes":"AAEC"}"#, DONE],
        ),
        // Its bytes have to be there: what a reply says of a stream is the engine's.
        (command(1, 9, json!({ "type": "doc.image", "doc": "doc_1", "source": "a.png" })), &[r#"{"is":"runs",…}"#]),
        (
            json!({ "do": "does", "then": { "how": "done", "reply": { "kind": "png", "image": { "bytes": 3, "channel": 2, "hash": "05".repeat(32) } } } }),
            &[r#"{"is":"wrong","why":"a reply to doc.image: no stream comes for /image: its bytes belong in `large`"}"#, r#"…\"internal\"…"#, DONE],
        ),
        // Each of them, where there are two.
        (command(1, 10, json!({ "type": "doc.recover", "copy": "c", "action": "compare" })), &[r#"{"is":"runs",…}"#]),
        (
            json!({ "do": "does", "then": { "how": "done", "reply": { "disk": { "bytes": 3, "channel": 2, "hash": "05".repeat(32) } }, "large": { "/text": "AAEC" } } }),
            &[r#"{"is":"wrong","why":"a reply to doc.recover: no stream comes for /disk: its bytes belong in `large`"}"#, r#"…\"internal\"…"#, DONE],
        ),
        // One that is told of again comes without its stream, and one that ended meanwhile never had one.
        (command(1, 2, json!({ "type": "doc.image", "doc": "doc_1", "source": "a.png" })), &[r#"{"is":"runs",…}"#]),
        (json!({ "do": "does", "then": { "how": "later" } }), &[r#"…\"pending\"…"#, DONE]),
        (json!({ "do": "close", "link": 1 }), &[DONE]),
        (json!({ "do": "finish", "request": "req_…_2", "does": { "then": { "how": "done", "reply": { "kind": "png" }, "large": { "/image": "AAEC" } } } }), &[DONE]),
        (open(2), &[DONE]),
        (
            hello(2, 0),
            &[
                r#"…\"again\":{\"after\":0,\"up_to\":5}…"#,
                r#"…\"serial\":1,…"#,
                r#"…\"serial\":2,…"#,
                r#"…\"serial\":3,…"#,
                r#"…\"serial\":4,…"#,
                r#"…\"finished\"…\"serial\":5,…\"channel\":3,…"#,
                DONE,
            ],
        ),
    ];
    talk.extend(more.iter().cloned());
    holds(&talk);
}

/// With files, the documents are the core's own, and no test is asked what becomes of them.
#[test]
fn documents_are_the_cores_own_once_there_are_files() {
    let files = |path: &str| json!({ "do": "files", "files": [{ "path": path, "text": "ab", "tab": "tab_1" }] });
    let doc = |more: Value| {
        let mut it = json!({ "doc": "doc_1" });
        it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        it
    };
    let edit = |link: u64, seq: u64, insert: &str| command(link, seq, doc(json!({ "type": "doc.edit", "base_rev": 0, "changes": [{ "at": 1, "delete": 0, "insert": insert }] })));
    let opens = |link: u64, seq: u64| command(link, seq, json!({ "type": "doc.open", "target": { "kind": "tab", "tab": "tab_1" }, "attach": true }));
    let mut talk = came(begin());
    talk.extend([
        (edit(1, 1, "x"), &[r#"{"is":"runs",…}"#] as &[_]),
        (done(), &[r#"{"is":"wrong"…}"#, r#"…\"internal\"…"#, DONE]),
        (files("/etc/a.txt"), &[r#"{"is":"wrong","why":"/etc/a.txt isn't in /home/ada"}"#, DONE]),
        (files("/home/ada/a.txt"), &[DONE]),
        (subscribe(1, &["docs"]), &[r#"…view.full…"#, DONE]),
        (opens(1, 2), &[r#"…\"pending\"…"#, r#"…\"path\":\"@…/a.txt\",\"rev\":0…\"tabs\":[\"tab_1\"]…"#, r#"…\"oldest_base\":0…"#, r#"{"is":"stream","link":1,"channel":1,"bytes":"YWI="}"#, DONE]),
        (edit(1, 3, "x"), &[r#"…\"rev\":1…"#, r#"…\"reply\":{\"rev\":1,\"rebased\":false}…"#, DONE]),
        // A command that the core doesn't have yet is the test's.
        (command(1, 4, doc(json!({ "type": "doc.keep" }))), &[r#"{"is":"runs",…}"#]),
        (done(), &[r#"…\"ok\"…"#, DONE]),
        // The next core reads the file again.
        (json!({ "do": "restart", "keeps_store": true }), &[r#"{"is":"ended","link":1}"#, DONE]),
        (open(2), &[DONE]),
        (hello(2, 0), &[r#"…\"welcome\"…"#, DONE]),
        (opens(2, 5), &[r#"…\"pending\"…"#, r#"…\"rev\":0…"#, r#"{"is":"stream","link":2,"channel":1,"bytes":"YWI="}"#, DONE]),
    ]);
    holds(&talk);
}

/// What the next core knows of each, and that the views are as the test last showed them.
#[test]
fn a_restart_ends_every_link_and_keeps_what_was_stored() {
    let later = |did: bool| json!({ "do": "does", "then": { "how": "later", "did": did } });
    let mut talk = came(begin());
    let runs: &[&str] = &[r#"{"is":"runs",…}"#];
    let pending: &[&str] = &[r#"…\"pending\"…"#, DONE];
    talk.extend([
        (json!({ "do": "show", "views": { "tabs": {} } }), &[DONE] as &[_]),
        (close(1, 1), runs),
        (json!({ "do": "does", "views": { "actions": null }, "then": { "how": "done", "reply": {} } }), &[r#"…\"ok\"…"#, DONE]),
        (close(1, 2), runs),
        (later(true), pending),
        (close(1, 3), runs),
        (later(false), pending),
        (json!({ "do": "restart", "keeps_store": true, "version": "2.0" }), &[r#"{"is":"ended","link":1}"#, DONE]),
        (close(1, 4), &[DONE]),
        (open(2), &[DONE]),
        // It knows this run from before, and has no answers for it. The version is the new one.
        (hello(2, 0), &[r#"…\"epoch\":\"2\"…\"version\":\"2.0\"…"#, DONE]),
        (subscribe(2, &["tabs"]), &[r#"…{\"epoch\":\"2\",\"rev\":1},\"views\":{\"tabs\":{}}…"#, DONE]),
        (outcome(2, 5, 2), &[r#"…{\"state\":\"unknown\"}…"#, DONE]),
        (outcome(2, 6, 3), &[r#"…{\"state\":\"not_run\"}…"#, DONE]),
        (json!({ "do": "restart", "keeps_store": false }), &[r#"{"is":"ended","link":2}"#, DONE]),
        (open(3), &[DONE]),
        // A new store, and a clock that stood still: its runs begin anew. The version stays.
        (hello(3, 0), &[r#"…\"epoch\":\"1\"…\"version\":\"2.0\"…"#, DONE]),
        (subscribe(3, &["tabs"]), &[r#"…{\"epoch\":\"1\",\"rev\":1},\"views\":{\"tabs\":{}}…"#, DONE]),
    ]);
    holds(&talk);
}

#[test]
fn a_link_ends_with_the_reason_that_the_test_gives() {
    let mut talk = came(begin());
    talk.extend([
        (json!({ "do": "read", "link": 1, "on": false }), &[DONE] as &[_]),
        (close(1, 1), &[r#"{"is":"runs",…}"#]),
        (done(), &[DONE]),
        (json!({ "do": "end_link", "link": 1, "why": { "code": "switched_off", "message": "Web access is off." } }), &[DONE]),
        (json!({ "do": "read", "link": 1, "on": true }), &[r#"…\"type\":\"result\"…"#, r#"…\"type\":\"refused\"…\"switched_off\"…"#, r#"{"is":"ended","link":1}"#, DONE]),
        (close(1, 2), &[DONE]),
        (json!({ "do": "close", "link": 1 }), &[DONE]),
        // A browser that isn't paired any more.
        (json!({ "do": "open", "link": 2, "peer": { "kind": "browser", "device": "dev_1" } }), &[DONE]),
        (hello(2, 1), &[r#"…\"refused\"…\"not_accepting\"…"#, r#"{"is":"ended","link":2}"#, DONE]),
        // The core gives a link up that says nothing.
        (open(3), &[r#"{"is":"done","due":5000}"#]),
        (json!({ "do": "time", "now": 5000 }), &[r#"…\"refused\"…\"timeout\"…"#, r#"{"is":"ended","link":3}"#, DONE]),
    ]);
    holds(&talk);
}

/// Each comes with a token of its own, and may what the table of authority says of such a caller.
#[test]
fn agents_scripts_and_plugins_come_with_their_tokens() {
    let hash = "05".repeat(32);
    let open = |link: u64, peer: &Value| json!({ "do": "open", "link": link, "peer": peer });
    let hello = |link: u64, run: u64, client: Value| {
        let run = json!({ "id": format!("{run:016x}"), "received": 0 });
        say(link, json!({ "type": "hello", "protocol": { "speaks": 2, "accepts": 2 }, "client": client, "run": run }))
    };
    let agent = |level: &str| json!({ "kind": "agent", "agent": "agt_1", "level": level, "token": "a" });
    let plugin = |may: Value| json!({ "kind": "plugin", "plugin": "notes", "package": hash, "may": may, "token": "p" });
    let of_plugin = |hash: &str| json!({ "kind": "plugin", "token": "p", "package": hash });
    let note = |seq: u64| command(1, seq, json!({ "type": "memory.note", "text": "It is so." }));
    let program = |token: &str| json!({ "kind": "program", "token": token });
    let refused: &[&str] = &[r#"…\"refused\"…\"unknown_token\"…"#, r#"{"is":"ended"…}"#, DONE];
    holds(&[
        (begin(), &[DONE]),
        (open(1, &agent("free")), &[DONE]),
        (hello(1, 0xa1, program("a")), &[r#"…\"caller\":{\"kind\":\"agent\",\"agent\":\"agt_1\"…\"tab.close\"…"#, DONE]),
        (note(1), &[r#"{"is":"runs",…"by":{"kind":"agent","agent":"agt_1"…}"#]),
        (json!({ "do": "does", "then": { "how": "refused", "refusal": { "code": "busy", "message": "No." } } }), &[r#"…\"busy\"…"#, DONE]),
        // The level is the agent's, whichever link it was said with.
        (open(2, &agent("strict")), &[DONE]),
        (note(2), &[r#"…\"type\":\"result\"…\"refused\"…\"not_permitted\"…"#, DONE]),
        (hello(2, 2, program("b")), refused),
        (open(3, &json!({ "kind": "script", "token": "s" })), &[DONE]),
        (hello(3, 3, program("s")), &[r#"…\"caller\":{\"kind\":\"script\"}…"#, DONE]),
        (open(4, &plugin(json!(["read_state"]))), &[DONE]),
        (hello(4, 4, of_plugin(&hash)), &[r#"…\"caller\":{\"kind\":\"plugin\",\"plugin\":\"notes\"}…\"state.get\"…"#, DONE]),
        (open(5, &plugin(json!([]))), &[DONE]),
        (hello(5, 5, of_plugin(&"06".repeat(32))), refused),
        (open(6, &json!({ "kind": "script", "token": "p" })), &[r#"{"is":"wrong","why":"somebody else has this token"}"#, DONE]),
        // What a domain says that happened is for whoever listens for it. A plugin hears what is its own without that.
        (say(3, json!({ "type": "events.subscribe" })), &[DONE]),
        (json!({ "do": "happens", "what": { "event": "core.tick" } }), &[r#"{"is":"message","link":3,…\"core.tick\"…"#, DONE]),
        (json!({ "do": "happens", "what": { "event": "plugin.action", "plugin": "notes", "action": "a" } }), &[r#"{"is":"message","link":4,…\"plugin.action\"…"#, DONE]),
        (json!({ "do": "happens", "what": { "event": "command", "command": "help", "by": { "kind": "core" }, "ok": true } }), &[r#"{"is":"wrong","why":"the engine itself…"#, DONE]),
        (json!({ "do": "happens", "what": { "event": "core.tick", "colour": "red" } }), &[r#"{"is":"wrong","why":"there is no field /colour"}"#, DONE]),
        (open(6, &plugin(json!(["to_fly"]))), &[r#"{"is":"wrong","why":"unknown variant `to_fly`…"#, DONE]),
    ]);
}

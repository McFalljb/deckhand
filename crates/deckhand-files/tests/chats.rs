//! A chat of any harness, as all others read it: which file it is in, its turns, its title, and what of it is found by its words.

use deckhand_files::transcript::{Harness, Indexer, LinesError, PIECE, Piece, Said, antigravity, copilot, unpacked};
use serde_json::{Value, json};

const TIME: &str = "2026-12-01T10:00:00Z";
const AT: i64 = 1_796_119_200;
/// (In two parts: nobody is to find one here.)
const SECRET: &str = concat!("gh", "p_0123456789abcdefghijABCDEFGHIJ012345");
const ADDRESS: &str = "ada.lovelace@mail-canary.example";

#[test]
fn a_file_is_a_chat_by_its_way() {
    use Harness::{Antigravity, Claude, Codex, Copilot, Pi};
    let id = "6f1c2a5e-8d0b-4c1e-9a7f-1b2c3d4e5f60";
    // (of a helper, the file with the chat that started it)
    let is = |harness: Harness, way: &str, chat: &str, of: Option<&str>| {
        let named = harness.chat_at(&way.replace("ID", id)).unwrap_or_else(|| panic!("{way}"));
        assert_eq!((named.conversation, named.helper.map(|helper| helper.of)), (chat.replace("ID", id), of.map(|of| of.replace("ID", id))), "{way}");
    };
    is(Claude, "-work-app/ID.jsonl", "ID", None);
    is(Codex, "2026/12/01/rollout-2026-12-01T10-00-00-ID.jsonl", "ID", None);
    is(Codex, "2026/12/01/rollout-2026-12-01T10-00-00-ID.jsonl.zst", "ID", None);
    is(Codex, "2026/12/01/rollout-2026-12-01-ledger.jsonl", "2026-12-01-ledger", None);
    is(Copilot, "ID/events.jsonl", "ID", None);
    is(Pi, "--work-app--/2026-12-01T10-00-00-000Z_ID.jsonl", "ID", None);
    // (Atlas's are in one folder)
    is(Pi, "2026-12-01T10-00-00-000Z_ID.jsonl", "ID", None);
    is(Pi, "--work-app--/2026-12-01T10-00-00-000Z_ID/abc/run-0/session.jsonl", "abc/run-0", Some("--work-app--/2026-12-01T10-00-00-000Z_ID.jsonl"));
    is(Claude, "-work-app/ID/subagents/agent-1.jsonl", "ID/agent-1", Some("-work-app/ID.jsonl"));
    is(Antigravity, "conversation_summaries.db/ID", "ID", None);
    for (harness, way) in [
        (Claude, "-work-app/agent-1.jsonl"),
        (Claude, "-work-app/ID/subagents/other.jsonl"),
        (Claude, "-work-app/ID/tool-results/1.jsonl"),
        (Claude, "-work-app/notes.txt"),
        (Claude, "ID.jsonl"),
        (Codex, "2026/12/01/other.jsonl"),
        (Copilot, "ID/workspace.yaml"),
        (Pi, "--work-app--/2026_ID/abc/notes/session.jsonl"),
        (Pi, "--work-app--/.jsonl"),
    ] {
        assert_eq!(harness.chat_at(way), None, "{way}");
    }
}

// ---- made-up chats

fn read(harness: Harness, lines: &[Value]) -> (Indexer, Vec<Piece>) {
    let (mut indexer, mut pieces) = (Indexer::new(harness, 1, None), vec![]);
    lines.iter().for_each(|line| indexer.line(line.to_string().as_bytes(), &mut pieces));
    (indexer, pieces)
}
fn claude(role: &str, content: &Value) -> Value {
    json!({"type": role, "cwd": "/work/app", "timestamp": TIME, "message": {"role": role, "content": content}})
}
fn codex(payload: &Value) -> Value {
    json!({"type": "response_item", "timestamp": TIME, "payload": payload})
}
/// What is found of one call.
fn found(name: &str, arguments: &Value, failed: Option<bool>, output: &str) -> Option<String> {
    let call = claude("assistant", &json!([{"type": "tool_use", "id": "1", "name": name, "input": arguments}]));
    let mut result = json!({"type": "tool_result", "tool_use_id": "1", "content": output});
    failed.iter().for_each(|failed| result["is_error"] = json!(failed));
    let (_, mut pieces) = read(Harness::Claude, &[call, claude("user", &json!([result]))]);
    assert!(pieces.len() <= 1 && pieces.iter().all(|piece| piece.what == Said::Call));
    pieces.pop().map(|piece| piece.text.to_string())
}
fn ran(command: &str, failed: Option<bool>, output: &str) -> Option<String> {
    found("Bash", &json!({"command": command}), failed, output)
}

/// The same chat in all of them: a notice, a question, an answer with a call, what came of it, an answer.
fn same_chat(harness: Harness) -> Vec<Value> {
    let (notice, asked, output) = ("<command-name>/clear</command-name>", "Why does it stop?\nIt did before.", "error: no such table: widgets");
    let command = "sqlite3 app.db .schema";
    match harness {
        Harness::Claude => vec![
            claude("user", &json!(notice)),
            claude("user", &json!(asked)),
            claude("assistant", &json!([{"type": "text", "text": "Let me look."}, {"type": "tool_use", "id": "1", "name": "Bash", "input": {"command": command}}])),
            claude("user", &json!([{"type": "tool_result", "tool_use_id": "1", "is_error": true, "content": output}])),
            claude("assistant", &json!([{"type": "text", "text": "It has no table."}])),
        ],
        Harness::Codex => {
            let said = |role: &str, text: &str| codex(&json!({"type": "message", "role": role, "content": [{"type": "input_text", "text": text}]}));
            let shown = |kind: &str, text: &str| json!({"type": "event_msg", "timestamp": TIME, "payload": {"type": kind, "message": text}});
            vec![
                json!({"type": "session_meta", "timestamp": TIME, "payload": {"id": "own", "cwd": "/work/app", "source": "cli"}}),
                said("user", notice),
                said("user", asked),
                shown("user_message", asked),
                shown("agent_message", "Let me look."),
                said("assistant", "Let me look."),
                codex(&json!({"type": "function_call", "call_id": "1", "name": "shell_command", "arguments": json!({"command": command}).to_string()})),
                codex(&json!({"type": "function_call_output", "call_id": "1", "output": json!({"exit_code": 1, "stderr": output}).to_string()})),
                said("assistant", "It has no table."),
            ]
        }
        Harness::Copilot => {
            let event = |kind: &str, data: &Value| json!({"type": kind, "timestamp": TIME, "data": data});
            vec![
                event("session.start", &json!({"sessionId": "own", "context": {"cwd": "/work/app"}})),
                event("user.message", &json!({"content": notice})),
                event("user.message", &json!({"content": asked})),
                event("assistant.message", &json!({"content": "Let me look."})),
                event("assistant.message", &json!({"content": "A helper's.", "parentToolCallId": "9"})),
                event("tool.execution_start", &json!({"toolCallId": "1", "toolName": "bash", "arguments": {"command": command}})),
                event("tool.execution_complete", &json!({"toolCallId": "1", "success": false, "result": {"content": output}})),
                event("assistant.message", &json!({"content": "It has no table."})),
            ]
        }
        Harness::Pi | Harness::Antigravity => {
            let said = |message: &Value| json!({"type": "message", "timestamp": TIME, "message": message});
            vec![
                json!({"type": "session", "id": "own", "cwd": "/work/app", "timestamp": TIME}),
                said(&json!({"role": "user", "content": notice})),
                said(&json!({"role": "user", "content": asked})),
                said(&json!({"role": "assistant", "content": [{"type": "text", "text": "Let me look."}, {"type": "toolCall", "id": "1", "name": "bash", "arguments": {"command": command}}]})),
                said(&json!({"role": "toolResult", "toolCallId": "1", "toolName": "bash", "isError": true, "content": [{"type": "text", "text": output}]})),
                said(&json!({"role": "assistant", "content": [{"type": "text", "text": "It has no table."}]})),
            ]
        }
    }
}
const FOUR: [Harness; 4] = [Harness::Claude, Harness::Codex, Harness::Copilot, Harness::Pi];

#[test]
fn a_chat_is_the_same_whoever_wrote_it() {
    for harness in FOUR {
        let (indexer, pieces) = read(harness, &same_chat(harness));
        let seen: Vec<_> = pieces.iter().map(|it| (it.what, it.turn, it.at, it.text.split_once(' ').map_or("", |(_, rest)| rest))).collect();
        let wanted = [
            (Said::ByUser, 1, AT, "does it stop?\nIt did before."),
            (Said::ByAgent, 2, AT, "me look."),
            (Said::Call, 2, AT, "sqlite3 app.db .schema -> [error] error: no such table: widgets"),
            (Said::ByAgent, 3, AT, "has no table."),
        ];
        assert_eq!(seen, wanted, "{harness:?}");
        let about = indexer.reader().about();
        assert_eq!(
            (indexer.reader().title().map(|title| &**title), about.folder.as_deref(), about.turns, about.work.failed_calls),
            (Some("Why does it stop?"), Some("/work/app"), 3, Some(1)),
            "{harness:?}"
        );
        assert_eq!((about.started, about.ended, indexer.reader().is_a_persons()), (Some(AT), Some(AT), Some(true)), "{harness:?}");
        assert_eq!(about.conversation.as_deref(), (harness != Harness::Claude).then_some("own"), "{harness:?}");
    }
}

/// Stored after any line, and read on by another core.
#[test]
fn a_chat_goes_on_after_any_line() {
    for harness in FOUR {
        let lines = same_chat(harness);
        let whole = read(harness, &lines);
        for at in 0..=lines.len() {
            let (first, mut pieces) = read(harness, &lines[..at]);
            let mut then = Indexer::of_state(&first.state()).unwrap();
            assert_eq!(then, first);
            lines[at..].iter().for_each(|line| then.line(line.to_string().as_bytes(), &mut pieces));
            assert_eq!((then, pieces), whole, "{harness:?} after {at}");
        }
    }
    assert_eq!(Indexer::of_state("{\"another\": 1}"), None);
}

#[test]
fn a_chat_has_the_title_that_says_most() {
    let title = |harness, lines: &[Value]| read(harness, lines).0.reader().title().map(ToString::to_string);
    let (own, made, summary) = (json!({"type": "custom-title", "customTitle": "Mine"}), json!({"type": "ai-title", "aiTitle": "Made"}), json!({"type": "summary", "summary": "Sum"}));
    let asked = claude("user", &json!("  Fix\tthe login \nand more"));
    assert_eq!(title(Harness::Claude, std::slice::from_ref(&summary)).as_deref(), Some("Sum"));
    assert_eq!(title(Harness::Claude, &[summary.clone(), made.clone()]).as_deref(), Some("Made"));
    assert_eq!(title(Harness::Claude, &[made.clone(), asked.clone(), summary]).as_deref(), Some("Fix the login"));
    assert_eq!(title(Harness::Claude, &[own, asked, made]).as_deref(), Some("Mine"));
    let name = |name: &str| json!({"type": "session_info", "name": name});
    let goal = json!({"type": "custom", "customType": "pi-goal", "data": {"goal": {"objective": "Ship it"}}});
    let asked = json!({"type": "message", "message": {"role": "user", "content": "Asked"}});
    assert_eq!(title(Harness::Pi, std::slice::from_ref(&goal)).as_deref(), Some("Ship it"));
    assert_eq!(title(Harness::Pi, &[goal, asked.clone(), name("Named")]).as_deref(), Some("Named"));
    // an empty name takes it away
    assert_eq!(title(Harness::Pi, &[name("Named"), asked, name(" ")]).as_deref(), Some("Asked"));
    // and nobody makes one up
    assert_eq!(title(Harness::Pi, &[json!({"type": "session", "id": "1", "cwd": "/w"})]), None);
    let long = claude("user", &json!("ü".repeat(100)));
    assert_eq!(title(Harness::Claude, &[long]).unwrap(), "ü".repeat(40));
}

#[test]
fn a_programs_chat_is_nobodys() {
    let is = |harness, lines: &[Value]| read(harness, lines).0.reader().is_a_persons();
    let start = |source: Value| json!({"type": "session_meta", "payload": {"id": "1", "cwd": "/w", "source": source}});
    let said = codex(&json!({"type": "message", "role": "user", "content": "x"}));
    // (nothing is said in it so far)
    assert_eq!((is(Harness::Codex, &[start(json!("cli"))]), is(Harness::Codex, &[start(json!("cli")), said])), (None, Some(true)));
    assert_eq!(is(Harness::Codex, &[start(json!({"subagent": "review"}))]), Some(false));
    assert_eq!(is(Harness::Codex, &[codex(&json!({"type": "message", "role": "user", "content": "x"}))]), None, "no chat of Codex's begins like that");
    assert_eq!(is(Harness::Claude, &[json!({"type": "user", "isSidechain": true, "message": {"role": "user", "content": "x"}})]), Some(false));
    // one that a program began over the SDK, and a person goes on with
    let line = |by: &str| json!({"type": "user", "entrypoint": by, "message": {"role": "user", "content": "x"}});
    assert_eq!((is(Harness::Claude, &[line("sdk-ts")]), is(Harness::Claude, &[line("sdk-ts"), line("cli")])), (None, Some(true)));
}

// ---- what is found of a call: v1's cases (`memory_tool_fts_test.odin`), and more

#[test]
fn what_failed_was_built_or_was_changed_is_found() {
    let is = |found: Option<String>, wanted: &str| assert_eq!(found.as_deref(), Some(wanted));
    is(ran("sqlite3 app.db \"CREATE TABLE widgets (id INTEGER);\"", Some(false), "ok"), "Bash: sqlite3 app.db \"CREATE TABLE widgets (id INTEGER);\"");
    is(ran("cd app && ./build.sh test", Some(false), "compiling...\n42 tests passed in 1.2s\n\n"), "Bash: cd app && ./build.sh test -> 42 tests passed in 1.2s");
    is(ran("git log --oneline", None, "abc1234 feat: ship"), "Bash: git log --oneline");
    is(ran("cargo test one", Some(true), "warning: x\nerror[E0425]: cannot find value\n  at b.rs"), "Bash: cargo test one -> [error] error[E0425]: cannot find value");
    is(ran("cat list.txt | xargs cargo test", Some(false), "ok"), "Bash: cat list.txt | xargs cargo test -> ok");
    // it failed by its own words
    is(ran("./deploy.sh", None, "Process exited with code 3\nno room"), "Bash: ./deploy.sh -> [error] Process exited with code 3");
    is(ran("./deploy.sh", Some(false), "{\"exit_code\": 2, \"stderr\": \"it's \\\"full\\\": invalid\"}"), "Bash: ./deploy.sh -> [error] it's \"full\": invalid");
    // where no line says why, a little of the first
    is(ran("./noisy.sh", Some(true), "one\ntwo\nthree"), "Bash: ./noisy.sh -> [error] one");
    is(ran("./silent.sh", Some(true), ""), "Bash: ./silent.sh -> [error]");
    is(found("mcp__db__sql", &json!({"query": "select 1", "limit": 5}), Some(false), "1"), "mcp__db__sql: limit=5 query=select 1");
    is(found("Fetch", &json!({"url": "https://a.b"}), Some(true), "Error: 500"), "Fetch: url=https://a.b -> [error] Error: 500");
    // a change: which file, and not a word of its text, which an error can say again
    is(found("Edit", &json!({"file_path": "src/bill.rs", "old_string": "old", "new_string": "body"}), Some(false), "Edited"), "Edit: src/bill.rs");
    is(found("Edit", &json!({"file_path": "src/bill.rs", "old_string": "fail!()"}), Some(true), "String not found.\nString: fail!()"), "Edit: src/bill.rs -> [error] not found");
    let patch = "*** Begin Patch\n*** Update File: a.rs\n-body\n*** Add File: b.rs\n+body\n*** End Patch";
    is(found("apply_patch", &json!(patch), Some(false), "Done"), "apply_patch: a.rs, b.rs");
    is(ran(&format!("apply_patch <<'EOF'\n{patch}\nEOF"), Some(false), "Done"), "Bash: a.rs, b.rs");
    is(ran("git apply - <<EOF\n+body\nEOF", Some(false), ""), "Bash: git apply -");
}

#[test]
fn what_was_only_shown_or_did_well_is_not_found() {
    for command in ["ls -la src", "cat README.md", "/bin/cat a | head -3", "find . -name x", "tail -n 5 log && ls"] {
        assert_eq!(ran(command, Some(true), "Error: canary"), None, "{command}");
    }
    assert_eq!(ran("./step.sh", Some(false), "fine"), None);
    for (name, arguments) in
        [("Read", json!({"file_path": "a.rs"})), ("Glob", json!({"pattern": "*"})), ("BashOutput", json!({"bash_id": "1"})), ("write_stdin", json!({"chars": "x"})), ("Edit", json!({}))]
    {
        assert_eq!(found(name, &arguments, Some(true), "Error: canary"), None, "{name}");
    }
    // nobody knows what it was
    let alone = |name: &str| {
        let line = json!({"type": "message", "message": {"role": "toolResult", "toolCallId": "9", "toolName": name, "isError": true, "content": "Error: canary"}});
        read(Harness::Pi, &[line]).1.pop().map(|piece| piece.text.to_string())
    };
    assert_eq!((alone("bash"), alone("read"), alone("")), (None, None, None));
    assert_eq!(alone("fetch").as_deref(), Some("fetch -> [error] Error: canary"));
}

#[test]
fn nothing_of_a_command_that_can_show_a_secret_is_found() {
    for command in [
        "env | grep TOKEN",
        "echo ok && printenv HOME",
        "export MY_VAR=123; echo done",
        "security find-generic-password -w -s svc",
        "sudo sops -d secrets.enc.yaml",
        "echo \"$(op read op://vault/item)\"",
        "gh auth token",
        "aws sts get-caller-identity",
        "kubectl -n prod get secret db-creds -o yaml",
        "kubectl get pods,secrets",
        "eval \"e\"\"nv\"",
        "set",
        "cd x; set | sort",
        "declare -p",
        "typeset -x",
        "fish -c \"printenv\"",
        "nice -n 5 env",
        "stdbuf -oL printenv",
        "doas -u root env",
        "su -c \"env\"",
        "ssh -p 2222 deploy@prod \"printenv\"",
        "bash -c \"bash -c 'bash -c \\\"bash -c env\\\"'\"",
        "/usr/bin/env",
        "e\"\"nv",
        "p\\rintenv",
        "node -e \"console.log(process.env)\"",
        "python3 -c \"import os; print(os.environ)\"",
        "ruby -e \"p ENV['SECRET']\"",
        "gpg -qd key.gpg",
        "git diff ~/.ssh/id_rsa",
        "scp host:.ssh/config .",
        "git show HEAD:.env",
        "./build.sh --config auth.json",
        "openssl x509 -in certs/server.pem",
        "cargo test --key=/tmp/x.key",
        "curl --netrc-file ~/.netrc https://a.b",
    ] {
        assert_eq!(ran(command, Some(true), "Error: canary"), None, "{command}");
    }
    assert_eq!(found("Edit", &json!({"file_path": ".env", "new_string": "x"}), Some(true), "Error: canary"), None);
    assert_eq!(found("fetch", &json!({"options": {"files": ["a", "~/.aws/config"]}}), Some(true), "Error: canary"), None);
    // what only speaks of one is found, without it
    for command in ["set -euo pipefail; cargo test", "git commit -m 'hide the token'", "cargo test secrets", "pytest tests/environment.py"] {
        assert!(ran(command, Some(true), "Error: canary").is_some_and(|found| found.contains("canary")), "{command}");
    }
    assert_eq!(found("Edit", &json!({"file_path": "src/token.rs"}), Some(false), "ok").as_deref(), Some("Edit: src/token.rs"));
}

/// Wherever it is, also where a piece, a title or an output is cut, and in what is stored to go on.
#[test]
fn a_secret_is_in_no_piece_and_no_state() {
    let around = |n: usize| format!("{} {SECRET} after", "x".repeat(n));
    let nested = json!({"command": format!("curl -H \"X: {SECRET}\" https://a.b\nnext")}).to_string();
    let mut lines = vec![
        json!({"type": "custom-title", "customTitle": SECRET}),
        json!({"type": "ai-title", "aiTitle": around(60)}),
        claude("assistant", &json!([{"type": "tool_use", "id": "1", "name": "Bash", "input": nested}, {"type": "tool_use", "id": "2", "name": "Fetch", "input": {"a": {"b": [SECRET]}}}])),
        claude("user", &json!([{"type": "tool_result", "tool_use_id": "1", "is_error": true, "content": format!("Error: {}", around(330))}])),
        claude("user", &json!([{"type": "tool_result", "tool_use_id": "2", "is_error": true, "content": json!({"stderr": SECRET}).to_string()}])),
    ];
    lines.extend([PIECE - 50, PIECE - 20, PIECE - 1].map(|n| claude("user", &json!(around(n)))));
    // (without a space where the text could be cut)
    lines.push(claude("user", &json!(format!("{}/{SECRET}", "x".repeat(PIECE - 10)))));
    lines.push(claude("user", &json!(format!("{} {ADDRESS} said so", "x".repeat(PIECE - 15)))));
    for at in 1..=lines.len() {
        let (indexer, pieces) = read(Harness::Claude, &lines[..at]);
        for part in (0..SECRET.len() - 12).map(|n| &SECRET[n..n + 12]).chain(ADDRESS.split(['.', '@']).filter(|part| part.len() > 7)) {
            assert!(!indexer.state().contains(part) && pieces.iter().all(|piece| !piece.text.contains(part)), "{part} after line {at}");
        }
    }
    let (_, pieces) = read(Harness::Claude, &lines);
    assert!(pieces.iter().filter(|piece| piece.text.contains("[REDACTED]")).count() >= 4);
}

#[test]
fn a_long_text_is_in_pieces_between_its_words() {
    let words: String = (0..2000).map(|n| format!("wörd{n} ")).collect();
    let (_, pieces) = read(Harness::Claude, &[claude("user", &json!(words)), claude("user", &json!("ü".repeat(3000)))]);
    assert!(pieces.iter().all(|piece| piece.text.len() <= PIECE));
    let said = |turn: u32| pieces.iter().filter(|piece| piece.turn == turn).map(|piece| &*piece.text).collect::<Vec<_>>();
    assert_eq!((said(1).concat(), said(2).concat()), (words.trim().to_owned(), "ü".repeat(3000)));
    assert!(said(1).iter().skip(1).all(|part| part.starts_with(' ')), "a word was cut");
}

#[test]
fn antigravitys_list_is_read_as_its_program_writes_it() {
    let list = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db")).unwrap();
    let mut chats = antigravity::chats(list.clone()).unwrap();
    chats.sort_by_key(|chat| chat.written);
    let seen: Vec<_> = chats.iter().map(|it| (it.title.as_deref(), it.folder.as_deref(), it.parent.as_deref())).collect();
    let wanted = [(Some("Fix the login bug"), Some("/Users/x/proj"), None), (Some("Ünïcødé title ✓"), Some("/Users/x/proj two"), None), (None, None, Some("6f1c2a5e-8d0b-4c1e-9a7f-1b2c3d4e5f60"))];
    assert_eq!(seen, wanted);
    assert_eq!(chats[0].written, 1_795_168_800_123_456_000);
    // with a log beside it, or broken
    let mut with_log = list.clone();
    with_log[18..20].fill(2);
    assert_eq!(antigravity::chats(with_log).unwrap().len(), 3);
    assert!(antigravity::chats(list[..5000].to_vec()).is_err() && antigravity::chats(vec![]).is_err() && antigravity::chats(b"no list".to_vec()).is_err());
    assert_eq!(antigravity::file_of(Harness::Antigravity, "/a/conversation_summaries.db/1"), "/a/conversation_summaries.db");
    assert_eq!(antigravity::file_of(Harness::Pi, "/a/1.jsonl"), "/a/1.jsonl");
}

#[test]
fn an_old_copilot_says_its_folder_beside_the_chat() {
    let folder = |line: &str| copilot::folder_of_workspace(&format!("id: 1\n{line}\nbranch: main\n"));
    for line in ["cwd: /work/app", "cwd: \"/work/app\"", "cwd:   '/work/app'  "] {
        assert_eq!(folder(line).as_deref(), Some("/work/app"), "{line}");
    }
    for line in ["cwd: \"/work\\u0020app\"", "cwd: app", "cwd:", "  cwd: /in/another", "x: 1"] {
        assert_eq!(folder(line), None, "{line}");
    }
}

#[test]
fn a_packed_text_is_read_from_any_place() {
    let text: Vec<u8> = (0..200_000u32).flat_map(u32::to_le_bytes).collect();
    let packed = zstd::encode_all(&*text, 3).unwrap();
    for (from, most) in [(0, 10), (0, text.len() + 1), (700_001, 50_000), (text.len(), 5), (text.len() + 9, 5)] {
        let wanted = &text[from.min(text.len())..(from + most).min(text.len())];
        assert_eq!(unpacked(&packed, from as u64, most).unwrap(), wanted, "{from} {most}");
    }
    // cut off: what is there can be read, and its end says so
    let cut = &packed[..packed.len() / 2];
    assert_eq!(unpacked(cut, 0, 1000).unwrap(), text[..1000]);
    assert!(matches!(unpacked(cut, 0, text.len()), Err(LinesError::CutOff)));
    assert!(matches!(unpacked(b"no zstd at all", 0, 10), Err(LinesError::Damaged)) && unpacked(b"", 0, 10).unwrap().is_empty());
}

// ---- the reviews' tests

#[test]
fn a_checkpoint_holds_no_secret_from_metadata_or_call_ids() {
    let mut start = json!({"type": "session", "id": "one", "cwd": "/work"});
    start["cwd"] = json!(format!("/work/{SECRET}"));
    let message = json!({"type": "message", "message": {
        "role": "assistant", "model": SECRET,
        "content": [{"type": "toolCall", "id": SECRET, "name": "bash", "arguments": {"command": "cargo test"}}]
    }});
    let (indexer, _) = read(Harness::Pi, &[start, message]);
    assert!(!indexer.state().contains(SECRET));
}

#[test]
fn an_error_keeps_the_context_that_identifies_a_password() {
    let marker = "orchidCanary735";
    let output = json!({"password": marker}).to_string();
    let answer = ran("./job", Some(true), &output).unwrap();
    assert!(answer.contains("[error]"));
    assert!(!answer.contains(marker));
}

#[test]
fn antigravity_titles_are_cleaned_too() {
    let mut bytes = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/agy-sqlite/summaries.db")).unwrap();
    let old = b"Fix the login bug";
    let replacement = b"ada@canary.test  ";
    let at = bytes.windows(old.len()).position(|w| w == old).unwrap();
    bytes[at..at + old.len()].copy_from_slice(replacement);
    let chats = antigravity::chats(bytes).unwrap();
    assert!(chats.iter().all(|c| !c.title.as_deref().unwrap_or("").contains("ada@")));
}

#[test]
fn the_useful_result_survives_but_not_arbitrary_stdout() {
    let sql = ran("psql billing -f migrations.sql", Some(false), "starting\nALTER TABLE quotes RENAME COLUMN prc TO prc_v2\nfinished").unwrap();
    assert!(sql.contains("prc_v2"), "{sql}");
}

#[test]
fn of_a_build_the_summary_is_kept_and_not_its_last_line() {
    let build = ran("cargo test", Some(false), "compiling\n42 tests passed\nlocal_footer_marker").unwrap();
    assert!(build.contains("42 tests passed") && !build.contains("local_footer_marker"), "{build}");
}

#[test]
fn what_ran_out_of_memory_says_so() {
    let failure = ran("./runner", Some(true), "starting\nOOM killed").unwrap();
    assert!(failure.contains("OOM killed"), "{failure}");
}

#[test]
fn a_wrapper_does_not_cancel_a_suppression() {
    let argv = json!({"command": ["bash", "-lc", "cat README.md"]});
    assert_eq!(found("shell", &argv, Some(true), "Error: readmarker"), None);
}

#[test]
fn a_patch_does_not_cancel_a_suppression() {
    let mixed = "printenv\napply_patch <<'EOF'\n*** Begin Patch\n*** Update File: a.rs\n*** End Patch\nEOF";
    assert_eq!(ran(mixed, Some(true), "Error: refusedmarker"), None);
}

#[test]
fn a_failed_edit_says_nothing_of_its_text() {
    let edit = found("Edit", &json!({"file_path": "a.rs", "old_string": "editbodymarker"}), Some(true), "String not found: editbodymarker").unwrap();
    assert!(!edit.contains("editbodymarker"), "{edit}");
}

#[test]
fn the_outer_model_of_claude_counts() {
    let mut line = claude("assistant", &json!("finished"));
    line["model"] = json!("claude-sonnet-4-5");
    let (indexer, _) = read(Harness::Claude, &[line]);
    assert_eq!(indexer.reader().about().model.as_deref(), Some("claude-sonnet-4-5"));
}

#[test]
fn a_time_in_seconds_or_milliseconds_is_the_same() {
    for number in [AT, AT * 1000] {
        let line = json!({"type": "message", "message": {"role": "user", "timestamp": number, "content": "dated"}});
        let (indexer, pieces) = read(Harness::Pi, &[line]);
        assert_eq!(indexer.reader().about().ended, Some(AT));
        assert_eq!(pieces[0].at, AT);
    }
}

#[test]
fn the_latest_date_of_a_line_counts() {
    let line = json!({"type": "message", "timestamp": TIME, "message": {"role": "assistant", "timestamp": (AT + 60) * 1000, "content": "later"}});
    let (indexer, _) = read(Harness::Pi, &[line]);
    assert_eq!(indexer.reader().about().ended, Some(AT + 60));
}

#[test]
fn names_that_v1_passed_over_are_not_pi_chats() {
    for name in [".hidden", "private_key", "project-credentials"] {
        assert_eq!(Harness::Pi.chat_at(&format!("--w--/{name}.jsonl")), None, "{name}");
    }
    assert!(Harness::Pi.chat_at("--w--/ordinary.jsonl").is_some());
}

#[test]
fn a_file_that_does_not_begin_as_one_of_codex_is_none() {
    let start = json!({"type": "session_meta", "payload": {"id": "1", "cwd": "/w", "source": "cli"}}).to_string();
    let (mut indexer, mut pieces) = (Indexer::new(Harness::Codex, 1, None), vec![]);
    for line in ["not json", &start] {
        indexer.line(line.as_bytes(), &mut pieces);
    }
    assert_eq!(indexer.reader().is_a_persons(), Some(false));
}

#[test]
fn a_packed_chat_that_is_cut_off_says_so() {
    let whole = zstd::encode_all(&b"one\ntwo\nthree\n"[..], 3).unwrap();
    assert!(unpacked(&whole[..whole.len() - 8], 0, 100).is_err());
}

/// The first that its chat says, else what the folder is named for.
#[test]
fn a_helper_has_the_role_that_says_most() {
    let role = |folder: &str, lines: &[Value]| {
        let helper = Harness::Pi.chat_at(&format!("--w--/1_p1/{folder}/run-0/session.jsonl")).unwrap().helper;
        let mut indexer = Indexer::new(Harness::Pi, 1, helper.as_ref());
        lines.iter().for_each(|line| indexer.line(line.to_string().as_bytes(), &mut vec![]));
        indexer.reader().about().role.as_deref().map(str::to_owned)
    };
    let header = json!({"type": "session", "id": "r1", "cwd": "/w", "agentRole": "deckhand.reviewer"});
    let custom = json!({"type": "custom", "customType": "subagent", "data": {"agent": "scout"}});
    let told = json!({"type": "message", "message": {"role": "system", "content": "<active_agent name=\"planner\"/>"}});
    for (folder, lines, wanted) in [
        ("x", vec![header.clone(), custom.clone(), told.clone()], Some("deckhand.reviewer")),
        ("deckhand.worker", vec![custom.clone(), told.clone(), header], Some("scout")),
        ("deckhand.worker", vec![told], Some("planner")),
        ("deckhand.worker", vec![], Some("deckhand.worker")),
        ("check-deckhand.reviewer", vec![], Some("deckhand.reviewer")),
        ("worker", vec![], Some("deckhand.worker")),
        ("notes", vec![], None),
    ] {
        assert_eq!(role(folder, &lines).as_deref(), wanted, "{folder} {lines:?}");
    }
    // a chat of the user's own can speak of a role
    assert_eq!(read(Harness::Pi, &[custom]).0.reader().about().role, None);
}

#[test]
fn claudes_helpers_are_helpers() {
    assert!(Harness::Claude.chat_at("one/c1/subagents/agent-1.jsonl").is_some_and(|named| named.helper.is_some()));
}

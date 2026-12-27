//! A chat of any harness, as all others read it: which file it is in, its turns, its title, and what of it is found by its words.

use deckhand_files::transcript::{Damaged, Harness, Indexer, PIECE, Piece, Said, Unpacker, Work, antigravity, copilot};
use serde_json::{Value, json};
use std::io::Write;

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
        let whole = (whole.0.state(), whole.1);
        for at in 0..=lines.len() {
            let (first, mut pieces) = read(harness, &lines[..at]);
            let mut then = Indexer::of_state(&first.state()).unwrap();
            assert_eq!(then.state(), first.state());
            lines[at..].iter().for_each(|line| then.line(line.to_string().as_bytes(), &mut pieces));
            assert_eq!((then.state(), pieces), whole, "{harness:?} after {at}");
        }
    }
    assert_eq!(Indexer::of_state("{\"another\": 1}"), None);
}

/// Whatever stands between two lines and is none: the rest is there as if it weren't.
#[test]
fn a_broken_line_costs_only_itself() {
    for harness in FOUR {
        let lines: Vec<String> = same_chat(harness).iter().map(ToString::to_string).collect();
        let half = &lines[1][..lines[1].floor_char_boundary(lines[1].len() / 2)];
        for broken in [half.as_bytes(), &lines[1].as_bytes()[1..], b"not json", b"[]", b"{}", b"\xff\xfe\0", b"{\"type\": 7}"] {
            let (mut indexer, mut pieces) = (Indexer::new(harness, 1, None), vec![]);
            for (n, line) in lines.iter().enumerate() {
                // (Codex's file begins with its own line, or it is none of its)
                if n > 0 {
                    indexer.line(broken, &mut pieces);
                }
                indexer.line(line.as_bytes(), &mut pieces);
            }
            let (whole, wanted) = read(harness, &same_chat(harness));
            assert_eq!((indexer.reader().about(), pieces), (whole.reader().about(), wanted), "{harness:?}: {}", String::from_utf8_lossy(broken));
        }
    }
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
    assert_eq!((is(Harness::Codex, &[start(json!("cli"))]), is(Harness::Codex, &[start(json!("cli")), said.clone()])), (None, Some(true)));
    assert_eq!(is(Harness::Codex, &[start(json!({"subagent": "review"}))]), Some(false));
    // one that goes on from another has that one's first line, too, and is itself all the same
    let (own, _) = read(Harness::Codex, &[start(json!("cli")), json!({"type": "session_meta", "payload": {"id": "2", "cwd": "/old", "source": {"subagent": "review"}}}), said.clone()]);
    let about = own.reader().about();
    assert_eq!((own.reader().is_a_persons(), about.conversation.as_deref(), about.folder.as_deref()), (Some(true), Some("1"), Some("/w")));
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
    is(ran("./runner", Some(true), "starting\nOOM killed"), "Bash: ./runner -> [error] OOM killed");
    is(ran("psql billing -f migrations.sql", Some(false), "starting\nALTER TABLE quotes ADD b\nfinished"), "Bash: psql billing -f migrations.sql -> ALTER TABLE quotes ADD b");
    // (`-c` is a shell's only after a shell)
    is(found("shell", &json!({"command": ["psql", "-c", "UPDATE a SET b = 1"]}), Some(false), "UPDATE 1\n1 row changed"), "shell: psql -c 'UPDATE a SET b = 1' -> 1 row changed");
    is(found("mcp__db__sql", &json!({"query": "select 1", "limit": 5}), Some(false), "1"), "mcp__db__sql: limit=5 query=select 1");
    is(found("Fetch", &json!({"url": "https://a.b"}), Some(true), "Error: 500"), "Fetch: url=https://a.b -> [error] Error: 500");
    // a change: which file, and not a word of its text, which an error can say again
    is(found("Edit", &json!({"file_path": "src/bill.rs", "old_string": "old", "new_string": "body"}), Some(false), "Edited"), "Edit: src/bill.rs");
    is(found("Edit", &json!({"file_path": "src/bill.rs", "old_string": "fail!()"}), Some(true), "String not found.\nString: fail!()"), "Edit: src/bill.rs -> [error] not found");
    let patch = "*** Begin Patch\n*** Update File: a.rs\n-body\n*** Add File: b.rs\n+body\n*** End Patch";
    is(found("apply_patch", &json!(patch), Some(false), "Done"), "apply_patch: a.rs, b.rs");
    is(ran(&format!("apply_patch <<'EOF'\n{patch}\nEOF"), Some(false), "Done"), "Bash: a.rs, b.rs");
    is(ran("git apply - <<EOF\n+body\nEOF", Some(false), ""), "Bash: git apply -");
    // within the words of a shell's own
    is(ran("for x in a b; do cargo test $x; done", Some(false), "ok"), "Bash: for x in a b; do cargo test $x; done -> ok");
    is(ran("if true; then make; fi", Some(false), "built"), "Bash: if true; then make; fi -> built");
    // the first of its fields that says something is the command
    is(found("shell", &json!({"command": "", "cmd": "make"}), Some(false), "built"), "shell: make -> built");
}

/// v1's `memory_pr2_short_db_sql_cli_secret_redaction`: a short password that only its place tells is hidden, and the call is found.
#[test]
fn a_call_with_a_password_is_found_without_it() {
    // (put in place of `$P`: this file is to have no password)
    let with = |text: &str| text.replace("$P", "canary1");
    for (command, failed, output) in [
        ("PGPASSWORD=$P psql -c \"SELECT 1\"", false, "1 row"),
        ("MYSQL_PWD=$P mysql -e \"SHOW TABLES\"", false, "tables"),
        ("mysql -uroot -p$P -e \"SHOW TABLES\"", false, "tables"),
        (concat!("curl -u ", "admin:$P https://api.example.com/health"), true, "Error: 401 unauthorized"),
        ("psql postgres://app:$P@db/prod -c \"SELECT 1\"", false, "1 row"),
        ("sqlite3 app.db \"UPDATE users SET password='$P'\"", false, "1 row"),
        ("pytest tests/suite.py --token $P", true, "{\"exit_code\": 1, \"stderr\": \"AssertionError: DB_PASS=$P\"}"),
        ("bash -c 'set -euo pipefail; DB_PASS=$P ./build.sh test'", true, "Error: it failed with DB_PASS=$P"),
    ] {
        let found = ran(&with(command), Some(failed), &with(output)).unwrap_or_else(|| panic!("{command}"));
        assert!(!found.contains("canary1") && found.contains(" -> "), "{found}");
    }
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
        "cp ~/.config/gh/hosts.yml /tmp/x",
        "KEY=~/.ssh/id_rsa",
        // every way in which v1 knew that a shell is handed a command (`tool_calls_test.odin`)
        "bash -xc 'cat .env'",
        "sh -c -e 'cat .env.local'",
        "zsh -co errexit 'cat .env.local'",
        "fish --command='echo ok' -C 'cat .env.local'",
        "su -s /bin/sh -c 'cat .env.local'",
        "env -iS'cat .env.local'",
        "ssh prod 'cat credentials.json | jq .'",
        "bash -c -- 'sops -d secrets.yaml'",
        "zsh -oerrexit -c 'sops -d secrets.yaml'",
        "zsh -co errexit 'sops -d secrets.yaml'",
        "su -lc 'sops -d secrets.yaml'",
        "su --command='sops -d secrets.yaml'",
        "fish --command='sops -d secrets.yaml'",
        "fish -C 'sops -d secrets.yaml' -C 'echo ok'",
        "kubectl --all-namespaces get pods,secrets",
        "op --account work read op://vault/item/pw",
        "vault -namespace=prod kv get secret/prod",
        "gh --hostname corp auth token",
        "aws --profile prod secretsmanager get-secret-value",
        // and what it didn't
        "docker exec -it app env",
        "FOO=1 docker exec app env",
        "(docker exec app env)",
        "kubectl exec pod -- printenv",
        "find . -maxdepth 0 -exec env ;",
        "if true; then env; fi",
        "bash <<'EOF'\nprintenv\nEOF",
        "git commit -m \"$(printenv)\"",
        "timeout 5 git commit -m x; ssh host 'make; env'",
    ] {
        assert_eq!(ran(command, Some(true), "Error: canary"), None, "{command}");
    }
    assert_eq!(found("Edit", &json!({"file_path": ".env", "new_string": "x"}), Some(true), "Error: canary"), None);
    assert_eq!(found("fetch", &json!({"options": {"files": ["a", "~/.aws/config"]}}), Some(true), "Error: canary"), None);
    // what only speaks of one is found, without it
    for command in [
        "set -euo pipefail; cargo test",
        "git commit -m 'hide the token'",
        "cargo test secrets",
        "pytest tests/environment.py",
        "git commit -m 'Settings: export the table'",
        "git add -A && git commit -q -m \"$(cat <<'EOF'\nVault: it is read once, and set by env\n\nThe pass that shows it\nEOF\n)\"",
        "timeout 60 git commit -m 'eval nothing'",
        "git checkout feature/export",
        "cargo test -p app env",
        "npm run export",
    ] {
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

// ---- who is speaking, and what counts as a turn

/// Whether it is a person's follows from all of it, also over many steps.
#[test]
fn who_speaks_is_known_from_the_whole_chat() {
    let said = |by: Option<&str>| {
        let mut line = claude("user", &json!("x"));
        by.iter().for_each(|by| line["entrypoint"] = json!(by));
        line
    };
    let is = |lines: &[Value]| {
        // (stored after each line)
        let end = lines.iter().fold(Indexer::new(Harness::Claude, 1, None), |indexer, line| {
            let mut next = Indexer::of_state(&indexer.state()).unwrap();
            next.line(line.to_string().as_bytes(), &mut vec![]);
            next
        });
        end.reader().is_a_persons()
    };
    let (sdk, plain, person) = (said(Some("sdk-ts")), said(None), said(Some("cli")));
    assert_eq!(is(&[vec![sdk.clone()], vec![plain.clone(); 9]].concat()), None, "a program's, and nobody else said a word");
    assert_eq!(is(&[vec![sdk.clone()], vec![plain.clone(); 9], vec![person], vec![plain.clone(); 9]].concat()), Some(true), "a person came in the middle");
    assert_eq!(is(&[plain, sdk]), Some(true));
}

/// Each beginning of a text that a program wrote into a user's mouth, and one that only looks like it.
#[test]
fn what_a_program_put_into_a_users_mouth_is_no_turn() {
    for (notice, looks) in [
        ("[Request interrupted by user]", "[Request] interrupted"),
        ("<turn_aborted>", "<turn_abort>"),
        ("<command-name>/clear</command-name>", "<command>"),
        ("<command-message>x", "<command message>"),
        ("<command-args>x", "command-args"),
        ("<local-command-stdout>x", "<local-command>"),
        ("<local-command-stderr>x", "<local-stderr>"),
        ("<local-command-caveat>x", "<local-caveat>"),
        ("<bash-input>ls", "<bash>ls"),
        ("<bash-stdout>x", "bash-stdout"),
        ("<bash-stderr>x", "<stderr>"),
        ("<system-reminder>x", "What is a <system-reminder>?"),
        ("<user-memory-input>x", "<user-memory>"),
        ("Caveat: The messages below", "Caveat emptor"),
        ("<pi_subagents_notice id=1>", "<pi_subagents>"),
        ("Background shell sh1 exited", "Background shells are slow"),
        ("**From subagent-control** x", "**From subagents**"),
        ("<SYSTEM_MESSAGE>x", "<system_message>"),
        ("<CONTEXT_SUMMARY>x", "<CONTEXT>"),
        ("<task-notification>x", "<task>"),
        ("The conversation history before this point was compacted into", "The conversation history is long"),
        ("<environment_context>x", "<environment>"),
        ("<INSTRUCTIONS>x", "INSTRUCTIONS"),
        ("# AGENTS.md instructions for /work", "# AGENTS.md"),
        ("<permissions instructions>x", "<permissions>"),
        ("<collaboration_mode>x", "<collaboration>"),
    ] {
        for (text, turns) in [(notice.to_owned(), 0), (format!(" \n{notice}"), 0), (looks.to_owned(), 1), (format!("See: {notice}"), 1)] {
            let (indexer, pieces) = read(Harness::Claude, &[claude("user", &json!(text))]);
            assert_eq!((indexer.reader().about().turns, pieces.len()), (turns, turns as usize), "{text}");
        }
        // (an agent can say it)
        assert_eq!(read(Harness::Claude, &[claude("assistant", &json!(notice))]).0.reader().about().turns, 1, "{notice}");
    }
}

// ---- where a file ends

/// The last line of a chat counts without its end, and what comes later is in place of it.
#[test]
fn a_last_line_without_its_end_counts_and_is_not_counted_twice() {
    for harness in FOUR {
        let lines: Vec<String> = same_chat(harness).iter().map(ToString::to_string).collect();
        for at in 0..lines.len() {
            let (mut before, mut pieces) = (Indexer::new(harness, 1, None), vec![]);
            lines[..at].iter().for_each(|line| before.line(line.as_bytes(), &mut pieces));
            let (state, whole) = (before.state(), &lines[at]);
            let cut = whole.floor_char_boundary(whole.len() / 2);
            assert!(before.with_open_end(&whole.as_bytes()[..cut]).is_none() && before.with_open_end(b"").is_none(), "{harness:?}: half of line {at}");
            let (with, open) = before.with_open_end(whole.as_bytes()).unwrap();
            assert!(open.iter().all(|piece| piece.is_open) && before.state() == state);
            // it is the same as with its end, but for the mark
            let mut ended = vec![];
            before.line(whole.as_bytes(), &mut ended);
            assert!(ended.iter().all(|piece| !piece.is_open));
            ended.iter_mut().for_each(|piece| piece.is_open = true);
            assert_eq!((with, open), (before, ended), "{harness:?}: line {at}");
        }
    }
}

/// Whole, more to come, or broken: in pieces of any length, and of more than one frame.
#[test]
fn a_packed_file_says_how_it_ends() {
    let text: Vec<u8> = (0..30_000u32).flat_map(|n| (n * 7919 % 9973).to_le_bytes()).collect();
    let (first, second) = text.split_at(50_000);
    let packed = [zstd::encode_all(first, 3).unwrap(), zstd::encode_all(second, 1).unwrap()].concat();
    let unpack = |file: &[u8], piece: usize, room: usize| {
        let (mut unpacker, mut text) = (Unpacker::new().unwrap(), vec![]);
        for piece in file.chunks(piece) {
            let mut at = 0;
            loop {
                let had = text.len();
                at += unpacker.unpack(&piece[at..], &mut text, room)?;
                assert!(text.len() - had <= room);
                if text.len() - had < room {
                    break;
                }
            }
            assert_eq!(at, piece.len(), "it has room, and leaves some");
        }
        Ok::<_, Damaged>((text, unpacker.has_ended()))
    };
    for (piece, room) in [(1, 7), (1000, 100_000), (packed.len(), 1), (packed.len(), text.len()), (packed.len(), text.len() + 1)] {
        assert!(unpack(&packed, piece, room).unwrap() == (text.clone(), true), "{piece} {room}");
    }
    let (cut, broken) = (packed.len() - 8, packed.len() / 3);
    let (some, has_ended) = unpack(&packed[..cut], 500, 1000).unwrap();
    assert!(text.starts_with(&some) && !has_ended);
    let mut other = packed.clone();
    other[..4].fill(0);
    assert!(unpack(&other, 500, 1000).is_err());
    // (a changed byte can also say that more is to come, or be of no use; nothing breaks here)
    other.clone_from(&packed);
    other[broken] ^= 0xff;
    drop(unpack(&other, 500, 1000));
    assert!(Unpacker::new().unwrap().has_ended(), "one that its program has made and not written yet");
    // files as others have packed them: two in one, one with a part to pass over, and the largest window that is read and those above it
    let fixture = |name: &str| std::fs::read(format!("{}/../../tests/codex-zst/{name}.jsonl.zst", env!("CARGO_MANIFEST_DIR"))).unwrap();
    let is = |file: &[u8]| unpack(file, 1000, 100_000).map(|(text, has_ended)| (text.iter().filter(|byte| **byte == b'\n').count(), has_ended)).ok();
    let names = ["good", "skippable-prefix", "window-8m", "truncated", "huge-window", "garbage", "garbage-magic"];
    assert_eq!(names.map(|name| is(&fixture(name)).map(|it| it.1)), [Some(true), Some(true), Some(true), Some(false), None, None, None]);
    assert_eq!((is(&fixture("good")), is(&[fixture("good"), fixture("good")].concat())), (Some((61, true)), Some((122, true))));
    let with_window = |log| {
        let mut encoder = zstd::Encoder::new(Vec::new(), 1).unwrap();
        encoder.window_log(log).unwrap();
        encoder.write_all(b"one\n").and_then(|()| encoder.flush()).unwrap();
        encoder.finish().unwrap()
    };
    assert_eq!([23, 24].map(|log| is(&with_window(log))), [Some((1, true)), None]);
}

// ---- what a chat took

fn work(harness: Harness, lines: &[Value]) -> Work {
    read(harness, lines).0.reader().about().work.clone()
}

#[test]
fn what_a_chat_took_is_said_as_far_as_its_harness_says_it() {
    for harness in FOUR {
        let none = Some(0);
        let compacted = none.filter(|_| matches!(harness, Harness::Claude | Harness::Pi));
        let none = Work {
            calls: none,
            failed_calls: none,
            failed_in_a_row: none,
            interrupted: none,
            same_in_a_row: none,
            worked_later: none,
            asked_again: none,
            compacted,
            waits: none,
            waited: none,
            ..Work::default()
        };
        assert_eq!(work(harness, &[]), none, "{harness:?}");
        let its = work(harness, &same_chat(harness));
        assert_eq!((its.calls, its.failed_calls, its.failed_in_a_row, its.interrupted, its.tokens_in, its.cost), (Some(1), Some(1), Some(1), Some(0), None, None), "{harness:?}");
    }
    assert_eq!(work(Harness::Antigravity, &[]), Work::default());

    // Pi: each answer, a summary, and what Antigravity really took
    let answer = |usage: Value| json!({"type": "message", "message": {"role": "assistant", "content": "x", "usage": usage}});
    let its = work(
        Harness::Pi,
        &[
            answer(json!({"input": 2000, "output": 400, "cacheRead": 1000, "cost": {"total": 0.12}})),
            answer(json!({"input": 9, "output": 9, "agyActual": {"input": 100, "output": 50, "cacheRead": 7}})),
            json!({"type": "compaction", "summary": "s", "usage": {"input": 1, "output": 2, "cost": {"total": 0.000_001}}}),
        ],
    );
    assert_eq!((its.tokens_in, its.tokens_out, its.tokens_from_cache, its.cost), (Some(2101), Some(452), Some(1007), Some(120_001)));

    // Claude Code writes an answer once for each of its parts, each time with all that it took so far
    let part = |id: &str, out: u64| {
        let mut line = claude("assistant", &json!([{"type": "text", "text": "x"}]));
        (line["message"]["id"], line["message"]["usage"]) = (json!(id), json!({"input_tokens": 10, "output_tokens": out, "cache_read_input_tokens": 5}));
        line
    };
    let its = work(Harness::Claude, &[part("a", 1), claude("user", &json!("y")), part("a", 8), part("b", 3), part("", 1), part("", 1)]);
    assert_eq!((its.tokens_in, its.tokens_out, its.tokens_from_cache, its.cost), (Some(40), Some(13), Some(20), None));

    // Codex says each time what all of it took
    let count = |n: u64| json!({"type": "event_msg", "payload": {"type": "token_count", "info": {"total_token_usage": {"input_tokens": n, "output_tokens": 2, "cached_input_tokens": 3}}}});
    let its = work(Harness::Codex, &[count(10), count(30), json!({"type": "event_msg", "payload": {"type": "token_count", "info": null}})]);
    assert_eq!((its.tokens_in, its.tokens_out, its.tokens_from_cache, its.cost), (Some(30), Some(2), Some(3), None));
}

#[test]
fn a_row_of_failures_and_a_broken_turn_are_counted_once() {
    let call = |id: &str, command: &str, failed: bool, output: &str| {
        [
            json!({"type": "message", "message": {"role": "assistant", "content": [{"type": "toolCall", "id": id, "name": "bash", "arguments": {"command": command}}]}}),
            json!({"type": "message", "message": {"role": "toolResult", "toolCallId": id, "toolName": "bash", "isError": failed, "content": output}}),
        ]
    };
    let lines = [call("1", "./a", true, "no"), call("2", "./b", true, "no"), call("3", "./c", false, "fine"), call("4", "./d", false, "Process exited with code 1")].concat();
    let its = work(Harness::Pi, &lines);
    assert_eq!((its.calls, its.failed_calls, its.failed_in_a_row, its.interrupted), (Some(4), Some(3), Some(2), Some(0)));

    // a search that finds nothing says so as if it had failed
    let nothing = "Command exited with code 1";
    for (command, output, fails) in [
        ("rg -n 'pattern' src/", nothing, false),
        ("cd /tmp && grep -rn foo . | head", "(no output)\nCommand exited with code 1", false),
        ("cat f.txt | grep needle", "No matches found", false),
        ("git diff --quiet HEAD", nothing, false),
        ("command -v nonexist", nothing, false),
        ("sudo -u me rg x", nothing, false),
        ("sed -n 1,5p f.txt | rg needle", nothing, false),
        ("awk '{print $1}' f.txt | grep y", nothing, false),
        ("rg alpha src/; rg beta src/", nothing, false),
        ("diff a.txt b.txt", nothing, false),
        ("[ -f missing ]", nothing, false),
        ("awk '{print' f.txt | grep y", "awk: unexpected end of input at source line 1\nCommand exited with code 1", true),
        ("sed -n '0~2p' f.txt | grep y", "sed: 1: \"0~2p\": invalid command code ~\nCommand exited with code 1", true),
        ("git diff | grep y", "git: 'bad' is not a git command.\nCommand exited with code 1", true),
        ("./gen.sh && diff a.txt b.txt", nothing, true),
        ("npm test; test $? -eq 0", nothing, true),
        ("rg x", "Command exited with code 2", true),
        ("rg x", "Exit code 130", true),
        ("rg x /missing", "rg: /missing: No such file or directory\nCommand exited with code 1", true),
        ("grep -q x f && ./build.sh test", nothing, true),
        ("./build.sh test | grep FAIL", nothing, true),
        ("test -n x && ./deploy.sh", nothing, true),
        ("sed -i s/a/b/ f && rg x", nothing, true),
        ("git diff --stat", nothing, true),
    ] {
        assert_eq!(work(Harness::Pi, &call("1", command, true, output)).failed_calls, Some(u64::from(fails)), "{command}: {output}");
    }

    // what the user broke off is written down more than once
    let denied = call("1", "./a", true, "The tool use was rejected").to_vec();
    let user = |text: &str| json!({"type": "message", "message": {"role": "user", "content": text}});
    let stop = json!({"type": "message", "message": {"role": "assistant", "content": "x", "stopReason": "aborted"}});
    let lines = [vec![user("go")], denied, vec![user("[Request interrupted by user]"), stop.clone(), user("again"), stop]].concat();
    assert_eq!(work(Harness::Pi, &lines).interrupted, Some(2));
    let aborted = json!({"type": "event_msg", "payload": {"type": "turn_aborted"}});
    let told = codex(&json!({"type": "message", "role": "user", "content": [{"type": "input_text", "text": "<turn_aborted>\nx"}]}));
    // Claude Code can say it in an answer: as its own error, or in the words of the user's line. An agent that speaks of one says nothing
    let answer = |text: &str, is_error: bool| {
        let mut line = claude("assistant", &json!(text));
        line["isApiErrorMessage"] = json!(is_error);
        line
    };
    let lines = [
        answer("Request aborted by user.", true),
        claude("user", &json!("on")),
        answer("[Request interrupted by user]", false),
        claude("user", &json!("on")),
        answer("It was aborted by user ada.", false),
    ];
    assert_eq!(work(Harness::Claude, &lines).interrupted, Some(2));
    assert_eq!((work(Harness::Codex, &[aborted, told]).interrupted, work(Harness::Copilot, &[json!({"type": "abort", "data": {}})]).interrupted), (Some(1), Some(1)));
}

/// Pi's own lines, each so many seconds after the first.
fn pi_at(seconds: i64, mut message: Value) -> Value {
    message["timestamp"] = json!((1_790_000_000 + seconds) * 1000);
    json!({"type": "message", "message": message})
}
#[test]
fn how_a_chat_went_is_counted() {
    let user = |at, text: &str| pi_at(at, json!({"role": "user", "content": text}));
    let agent = |at, text: &str| pi_at(at, json!({"role": "assistant", "content": text}));
    let call = |id: &str, command: &str, failed: bool| {
        [
            pi_at(0, json!({"role": "assistant", "content": [{"type": "toolCall", "id": id, "name": "bash", "arguments": {"command": command}}]})),
            pi_at(0, json!({"role": "toolResult", "toolCallId": id, "toolName": "bash", "isError": failed, "content": if failed { "Error: no" } else { "fine" }})),
        ]
    };
    let work = |lines: &[Value]| work(Harness::Pi, lines);
    // the same call in a row; and one that failed, and then didn't
    let its = work(&[call("1", "./a", true), call("2", "./a", true), call("3", "./a", false), call("4", "./b", true), call("5", "./a", false)].concat());
    assert_eq!((its.same_in_a_row, its.worked_later), (Some(3), Some(1)));
    // the same words again, however they are spaced; not the same later on
    let its = work(&[user(0, "Try  again"), user(1, "try again"), user(2, "Now stop"), user(3, "try again")]);
    assert_eq!(its.asked_again, Some(1));
    // from half a minute to two hours it waited; and not while it was at work, or for a person who was away
    let its = work(&[user(0, "a"), agent(10, "x"), user(40, "b"), agent(50, "x"), user(79, "c"), agent(100, "x"), user(7300, "d"), agent(7400, "x"), user(14_601, "e")]);
    assert_eq!((its.waits, its.waited), (Some(2), Some(30 + 7200)));
    // its last answer says what it came to, and an error is what it ended with
    let failed = pi_at(9, json!({"role": "assistant", "content": "", "stopReason": "error", "errorMessage": "429 Too many requests"}));
    let stopped = pi_at(10, json!({"role": "assistant", "content": "", "stopReason": "aborted"}));
    let ended = |lines: &[Value]| {
        let its = work(lines);
        (its.outcome.map(|it| it.to_string()), its.end_error.map(|it| it.to_string()))
    };
    let done = agent(1, "Result: done");
    assert_eq!(ended(&[user(0, "a"), done.clone()]), (Some("done".into()), None));
    assert_eq!(ended(&[user(0, "a"), done.clone(), agent(2, "Bye.")]), (None, None));
    let (outcome, why) = ended(&[done.clone(), failed.clone()]);
    assert!(outcome.as_deref() == Some("error") && why.as_ref().is_some_and(|why| why.contains("429")), "{why:?}");
    assert_eq!(ended(&[failed.clone(), stopped]), (None, None), "that the user stops it is no error");
    assert_eq!(ended(&[failed, done]), (Some("done".into()), None));
    // summed up; not where a program only shows another's chat
    let compaction = |summary: &str, before: u64| json!({"type": "compaction", "summary": summary, "tokensBefore": before});
    let its = work(&[compaction("So far.", 9000), compaction("So far.", 9_000_000), compaction("This conversation is held by Google Antigravity.", 1)]);
    assert_eq!(its.compacted, Some(1));
    // a helper waits for no user
    let helper = Harness::Pi.chat_at("--w--/1_p1/x/run-0/session.jsonl").unwrap().helper.unwrap();
    let (mut indexer, mut pieces) = (Indexer::new(Harness::Pi, 1, Some(&helper)), vec![]);
    [agent(0, "x"), user(100, "b")].iter().for_each(|line| indexer.line(line.to_string().as_bytes(), &mut pieces));
    let its = &indexer.reader().about().work;
    assert_eq!((its.waits, its.waited, its.asked_again), (None, None, Some(0)));
}

// ---- the reviews' tests

/// Whatever stands in any field: no secret comes out, and none is stored. An address neither, but where it is a chat's name or place.
#[test]
fn whatever_field_has_a_secret_it_stays_there() {
    fn texts(value: &Value, at: &str, out: &mut Vec<String>) {
        match value {
            Value::String(_) => out.push(at.into()),
            Value::Array(all) => all.iter().enumerate().for_each(|(n, it)| texts(it, &format!("{at}/{n}"), out)),
            Value::Object(all) => all.iter().for_each(|(key, it)| texts(it, &format!("{at}/{key}"), out)),
            _ => {}
        }
    }
    let mut seen = 0;
    for harness in FOUR {
        let mut lines = same_chat(harness);
        lines.extend(match harness {
            Harness::Claude => vec![json!({"type": "custom-title", "customTitle": "Mine", "model": "m"}), json!({"type": "summary", "summary": "Sum"})],
            Harness::Codex => vec![json!({"type": "turn_context", "payload": {"model": "m"}})],
            Harness::Copilot => vec![json!({"type": "session.model_change", "data": {"newModel": "m"}})],
            _ => vec![json!({"type": "session_info", "name": "Mine"}), json!({"type": "custom", "customType": "x", "data": {"agentRole": "r"}})],
        });
        for (n, line) in lines.iter().enumerate() {
            let mut fields = vec![];
            texts(line, "", &mut fields);
            for (field, hidden) in fields.iter().flat_map(|field| [(field, SECRET), (field, ADDRESS)]) {
                let is_key = ["/id", "/cwd", "/sessionId"].iter().any(|key| field.ends_with(key));
                if hidden == ADDRESS && is_key {
                    continue;
                }
                let mut lines = lines.clone();
                let it = lines[n].pointer_mut(field).unwrap();
                *it = json!(format!("{} {hidden}", it.as_str().unwrap()));
                let helper = Harness::Pi.chat_at("--w--/1_p1/x/run-0/session.jsonl").unwrap().helper.filter(|_| harness == Harness::Pi);
                let (mut indexer, mut pieces) = (Indexer::new(harness, 1, helper.as_ref()), vec![]);
                lines.iter().for_each(|line| indexer.line(line.to_string().as_bytes(), &mut pieces));
                let all = format!("{} {pieces:?} {:?} {:?}", indexer.state(), indexer.reader().about(), indexer.reader().title());
                assert!(!all.contains(&hidden[4..16]) && !all.contains(&hidden[hidden.len() - 12..]), "{harness:?}, line {n}, {field}: {all}");
                seen += 1;
            }
        }
    }
    assert!(seen > 100, "only {seen} fields");
}

/// Only the name of its field says that a value is a secret. So an output is looked at as it was written, and what is in it again.
#[test]
fn an_error_keeps_the_context_that_identifies_a_password() {
    // (it speaks of an error itself, so its line is one that is kept)
    let marker = "failed orchid canary";
    let password = json!({"password": marker, "error": "it is invalid"});
    for output in [password.clone(), json!({"exit_code": 1, "output": password.to_string()}), json!({"stderr": json!({"inner": password.to_string()}).to_string()}), json!([password])] {
        let answer = ran("./job", Some(true), &output.to_string()).unwrap();
        assert!(answer.contains("[error]") && !answer.contains("canary"), "{answer}");
        assert!(answer.contains("it is invalid"), "{answer}");
    }
    // and so is what a tool was given
    let password = json!({"password": marker});
    for arguments in [password.clone(), json!({"body": password.to_string()})] {
        let answer = found("fetch", &arguments, Some(true), "Error: 500").unwrap();
        assert!(answer.starts_with("fetch: ") && !answer.contains("canary"), "{answer}");
    }
}

/// Also if that name is written with escapes, in an object or a list, and in JSON within JSON.
#[test]
fn an_escaped_field_name_still_identifies_its_value() {
    let object = r#"{"pass\u0077ord":"orchid canary","result":"1 row changed","error":"invalid input"}"#;
    for output in [object.to_owned(), format!("[{object}]"), format!(" [[{object}]]"), json!({"stdout": format!("[{object}]")}).to_string(), json!([[object]]).to_string()] {
        for (name, arguments, failed, kept) in [
            ("Bash", json!({"command": "./job"}), true, "invalid input"),
            ("other_tool", json!({}), true, "invalid input"),
            ("shell", json!({"command": ["psql", "-c", "UPDATE invoices SET settled = true"]}), false, "1 row changed"),
        ] {
            let answer = found(name, &arguments, Some(failed), &output).unwrap();
            assert!(answer.contains(kept) && !answer.contains("orchid") && !answer.contains("canary"), "{output}: {answer}");
        }
        for arguments in [json!(output), json!({"body": output})] {
            let answer = found("fetch", &arguments, Some(true), "Error: 500").unwrap();
            assert!(answer.starts_with("fetch: ") && !answer.contains("orchid") && !answer.contains("canary"), "{output}: {answer}");
        }
    }
}

/// An id with a secret in it names no chat, and a later one doesn't give it a name.
#[test]
fn a_chat_with_a_secret_for_its_name_is_nobodys() {
    let start = |id: &str| json!({"type": "session", "id": id, "cwd": "/work"});
    let said = json!({"type": "message", "message": {"role": "user", "content": "x"}});
    let (indexer, _) = read(Harness::Pi, &[start(SECRET), start("own"), said.clone()]);
    assert_eq!((indexer.reader().is_a_persons(), indexer.reader().about().conversation.as_deref()), (Some(false), None));
    assert_eq!(Harness::Pi.chat_at(&format!("--w--/1_{SECRET}.jsonl")), None);
    // (a home folder can be called like an address, and its chats are to have their project)
    let (indexer, _) = read(Harness::Pi, &[json!({"type": "session", "id": "own", "cwd": format!("/home/{ADDRESS}/app")}), said]);
    assert_eq!(indexer.reader().about().folder, Some(format!("/home/{ADDRESS}/app")));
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

/// Whatever starts a program, it is still that one.
#[test]
fn a_wrapper_changes_nothing() {
    let wrapped = |command: &str| {
        let quoted = format!("'{command}'");
        ["", "cd app && ", "FOO=1 ", "sudo -u me ", "nice -n 5 ", "timeout 30 ", "stdbuf -oL ", "nohup ", "command ", "devbox run -- ", "ssh -p 22 me@host ", "/usr/bin/time -p "]
            .map(|with| json!({"command": format!("{with}{command}")}))
            .into_iter()
            .chain(["bash -lc ", "sh -c ", "ssh host ", "sudo bash -o pipefail -c "].map(|with| json!({"command": format!("{with}{quoted}")})))
            .chain([json!({"command": ["bash", "-lc", command]}), json!({"cmd": ["/bin/zsh", "-c", command]}), json!({"command": [command]})])
            .chain([json!({"command": command.split(' ').collect::<Vec<_>>()})])
            .collect::<Vec<_>>()
    };
    for (command, output) in [("cat README.md", "Error: readmarker"), ("ls -la src", "Error: readmarker")] {
        for arguments in wrapped(command) {
            assert_eq!(found("shell", &arguments, Some(true), output), None, "{arguments}");
        }
    }
    for arguments in wrapped("cargo test one") {
        let build = found("shell", &arguments, Some(false), "compiling\n42 tests passed\nfootmarker").unwrap_or_else(|| panic!("{arguments}"));
        assert!(build.ends_with(" -> 42 tests passed"), "{arguments}: {build}");
    }
    // what is only spoken of isn't started, so nothing that a search shows is taken for a build's
    for command in ["rg cargo test src", "echo cargo test", "grep -rn 'make test' .", "rg 'CREATE TABLE' src"] {
        assert_eq!(ran(command, Some(false), "src/a.rs: 3 tests passed, table"), None, "{command}");
    }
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
fn a_model_of_pis_has_its_provider_wherever_it_is_said() {
    let model = |message: Value| {
        let mut line = json!({"type": "message", "message": {"role": "assistant", "content": "x"}});
        line["message"].as_object_mut().unwrap().extend(message.as_object().unwrap().clone());
        read(Harness::Pi, &[line]).0.reader().about().model.as_deref().map(str::to_owned)
    };
    assert_eq!(model(json!({"provider": "anthropic", "model": "opus-5"})).as_deref(), Some("anthropic/opus-5"));
    assert_eq!((model(json!({"model": "opus-5"})).as_deref(), model(json!({"provider": "anthropic"}))), (Some("opus-5"), None));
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
fn a_partial_usage_report_does_not_measure_zero() {
    let answer = |usage: Value| {
        json!({
            "type":"message",
            "message":{"role":"assistant","content":"done","usage":usage}
        })
    };
    let partial = work(Harness::Pi, &[answer(json!({"input":42}))]);
    assert_eq!((partial.tokens_in, partial.tokens_out, partial.tokens_from_cache), (Some(42), None, None));
    let measured = work(
        Harness::Pi,
        &[answer(json!({
            "input":42,"output":0,"cacheRead":0
        }))],
    );
    assert_eq!((measured.tokens_in, measured.tokens_out, measured.tokens_from_cache), (Some(42), Some(0), Some(0)));
}

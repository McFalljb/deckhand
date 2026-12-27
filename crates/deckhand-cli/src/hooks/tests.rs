//! What a harness's words come to, without a core: v1's own cases, and what isn't such a word. What a harness sees of a hook is in
//! `tests/cli/hooks.rs`.

use std::{env, process::Command};

use serde_json::{Value, json};

use super::*;

/// The facts, and with `conversation` before them the one that the report names.
fn said(word: &str, input: &Value) -> Value {
    said_in(word, input, None)
}
fn said_in(word: &str, input: &Value, started_with: Option<&str>) -> Value {
    let hook = HOOKS.iter().find(|hook| hook.word == word).unwrap_or_else(|| panic!("there is no {word}"));
    match (hook.saw)(word, Input::of(input), started_with) {
        None => json!(null),
        Some(Saw::Uses(skill)) => json!({ "uses": skill.to_string() }),
        Some(Saw::Reads(path)) => json!({ "reads": path }),
        Some(Saw::Report { conversation: None, facts }) => json!(facts),
        Some(Saw::Report { conversation: Some(names), facts }) => json!([[names], facts]),
    }
}
/// The same as a report without a conversation, and no word of what must stay here.
#[track_caller]
fn says(word: &str, input: Value, facts: Value) {
    let said = said(word, &input);
    assert_eq!(said, facts, "{word} {input}");
    assert!(!said.to_string().contains("SECRET"), "{said}");
}
const UUID: &str = "01a1d0d6-5353-7ff3-9308-ff91070ad530";

#[test]
fn claudes_turns() {
    says("prompt-submit", json!({ "prompt": "\n  Fix the login\nSECRET second line" }), json!([{ "fact": "turn_began", "prompt": "Fix the login" }]));
    says("prompt-submit", json!({ "prompt": "é".repeat(99) }), json!([{ "fact": "turn_began", "prompt": "é".repeat(99) }]));
    says("prompt-submit", json!({ "prompt": "\n \n" }), json!([{ "fact": "turn_began" }]));
    for (message, how) in [("SECRET Which one?  \n", "question"), ("SECRET Done.", "finished")] {
        says("stop", json!({ "last_assistant_message": message }), json!([{ "fact": "turn_ended", "how": how }]));
    }
    says("stop-failure", json!({ "error": "rate_limit", "error_details": "SECRET", "last_assistant_message": "SECRET?" }), json!([{ "fact": "turn_ended", "how": "failed" }]));
    says("notification", json!({ "notification_type": "idle_prompt" }), json!([{ "fact": "turn_ended" }]));
    for (kind, waits_for) in [("permission_prompt", "permission"), ("elicitation_dialog", "question"), ("elicitation_url_dialog", "question"), ("agent_needs_input", "question")] {
        let said = said("notification", &json!({ "notification_type": kind, "message": "SECRET" }));
        assert_eq!((&said[0]["fact"], &said[0]["dialog"], &said[0]["waits_for"]), (&json!("dialog_opened"), &json!(kind), &json!(waits_for)), "{said}");
        assert!(!said.to_string().contains("SECRET"));
    }
    says("model", json!({ "from_model": "a", "to_model": "claude-sonnet-5" }), json!([{ "fact": "model", "model": "claude-sonnet-5" }]));
}

#[test]
fn a_start_is_another_stretch_and_a_compaction_is_none() {
    let model = json!({ "fact": "model", "model": "m" });
    let over = json!({ "fact": "turn_ended" });
    for (source, resumed, facts) in [
        (json!("startup"), json!(false), json!([model, over])),
        (json!("clear"), json!(false), json!([model, over])),
        (json!("resume"), json!(true), json!([model, over])),
        (json!("fork"), json!(false), json!([model])),
        (json!(null), json!(false), json!([model])),
        (json!("compact"), json!(null), json!([model, { "fact": "compacted" }])),
    ] {
        let start = json!({ "session_id": "abc-1", "source": source, "cwd": "/w", "transcript_path": "/c/abc-1.jsonl", "model": "m", "permission_mode": "plan" });
        let mut names = json!({ "conversation": "conv_abc-1", "file": "/c/abc-1.jsonl", "folder": "/w", "permission_mode": "plan" });
        if !resumed.is_null() {
            names["resumed"] = resumed;
        }
        says("session-start", start, json!([[names], facts]));
    }
    // (a fork needn't say its model)
    for source in [json!("fork"), json!(null)] {
        let start = json!({ "session_id": "abc-1", "source": source, "cwd": "/w" });
        says("session-start", start, json!([[{ "conversation": "conv_abc-1", "folder": "/w", "resumed": false }], []]));
    }
    // (an id that nobody can name is left out. That no turn runs counts all the same)
    says("session-start", json!({ "session_id": "a b", "source": "startup" }), json!([over]));
    says("stop-failure", json!({ "session_id": "s", "permission_mode": "plan; rm" }), json!([[{ "conversation": "conv_s" }], [{ "fact": "turn_ended", "how": "failed" }]]));
}

#[test]
fn claudes_lists() {
    let todo = |content: &str, status: &str| json!({ "content": content, "status": status, "activeForm": "Doing" });
    let input = json!({ "tool_name": "TodoWrite", "tool_input": { "todos": [todo("A", "completed"), todo("B", "in_progress"), { "status": "pending" }, { "content": "C", "status": "?" }] } });
    let todos = json!([{ "text": "A", "state": "done", "doing": "Doing" }, { "text": "B", "state": "working", "doing": "Doing" }, { "text": "C", "state": "pending" }]);
    says("todos", input.clone(), json!([{ "fact": "todos", "todos": todos }]));
    let mut of_a_subagent = input;
    of_a_subagent["agent_id"] = json!("a1");
    says("todos", of_a_subagent, json!([{ "fact": "todos", "todos": todos, "subagent": "a1" }]));
    says("todos", json!({ "tool_name": "TodoWrite", "agent_id": "a\nb", "tool_input": { "todos": [todo("A", "pending")] } }), json!(null));
    let many = said("todos", &json!({ "tool_name": "TodoWrite", "tool_input": { "todos": vec![todo(&"é".repeat(400), "pending"); 300] } }));
    assert_eq!((many[0]["todos"].as_array().unwrap().len(), &many[0]["todos"][0]["text"]), (100, &json!("é".repeat(400))));

    let task = json!({ "task_id": "t1", "task_subject": "Sign in", "task_description": "SECRET" });
    says("task-created", task.clone(), json!([{ "fact": "todo", "todo": "t1", "text": "Sign in", "state": "pending" }]));
    says("task-completed", task, json!([{ "fact": "todo", "todo": "t1", "text": "Sign in", "state": "done" }]));
    let update = |input: Value| json!({ "tool_name": "TaskUpdate", "tool_input": input });
    let working = update(json!({ "taskId": "3", "status": "in_progress", "activeForm": "Doing it", "description": "SECRET" }));
    says("task-update", working, json!([{ "fact": "todo", "todo": "3", "doing": "Doing it", "state": "working" }]));
    says("task-update", update(json!({ "task_id": "3", "subject": "Renamed" })), json!([{ "fact": "todo", "todo": "3", "text": "Renamed" }]));
    says("task-update", update(json!({ "taskId": "3", "status": "deleted" })), json!([{ "fact": "todo", "todo": "3", "removed": true }]));
}

#[test]
fn what_claude_runs() {
    let launch = json!({ "tool_name": "Agent", "tool_input": { "subagent_type": "Explore", "description": "Find it", "model": "m", "prompt": "SECRET" } });
    says("agent-launch", launch, json!([{ "fact": "subagent_asked", "agent_type": "Explore", "title": "Find it", "model": "m" }]));
    says("agent-launch", json!({ "tool_name": "Task", "tool_input": {} }), json!([{ "fact": "subagent_asked", "agent_type": "general-purpose", "title": "general-purpose" }]));
    says("subagent-start", json!({ "agent_id": "a1", "agent_type": "Explore" }), json!([{ "fact": "task_began", "task": "a1", "kind": "subagent", "title": "Explore", "agent_type": "Explore" }]));
    says("agent-tool", json!({ "agent_id": "a1", "tool_name": "Grep", "tool_input": "SECRET" }), json!([{ "fact": "task_output", "task": "a1", "tool": "Grep" }]));
    let shell = |response: Value| json!({ "tool_name": "Bash", "tool_input": { "command": "npm run dev", "description": "Dev server" }, "tool_response": response });
    let began = json!([{ "fact": "task_began", "task": "7", "kind": "command", "title": "Dev server", "command": "npm run dev" }]);
    says("bash-bg", shell(json!({ "stdout": "SECRET", "backgroundTaskId": "7", "timedOutAfterMs": 120_000 })), began);

    let tasks = json!([
        { "id": "task-7", "type": "shell", "status": "running", "command": "tail -f x" }, { "id": "m1", "type": "monitor", "status": "pending", "description": "CI" },
        { "id": "a2", "type": "subagent", "status": "running", "agent_type": "Explore" }, { "id": "w1", "type": "workflow", "status": "queued", "name": "nightly" },
        { "id": "x", "type": "shell", "status": "over" }, { "type": "shell", "status": "running" },
        { "id": "task-", "type": "shell", "status": "running" }
    ]);
    let crons = json!([{ "id": "c1", "schedule": "0 9 * * *", "recurring": true, "prompt": "check it" }]);
    let running = json!([
        { "task": "task-7", "kind": "command", "title": "shell #task-7", "command": "tail -f x" }, { "task": "m1", "kind": "watch", "title": "CI" },
        { "task": "a2", "kind": "subagent", "title": "Explore", "agent_type": "Explore" }, { "task": "w1", "kind": "command", "title": "nightly" },
        { "task": "c1", "kind": "timer", "title": "wakeup", "command": "check it", "schedule": "0 9 * * *", "recurring": true }
    ]);
    let stop = json!({ "background_tasks": tasks, "session_crons": crons, "last_assistant_message": "SECRET" });
    // (what runs comes first: nobody hears of an end without it)
    says("stop", stop.clone(), json!([{ "fact": "tasks", "running": running, "background": true, "cut": true }, { "fact": "turn_ended", "how": "finished" }]));
    let mut of_a_subagent = stop;
    of_a_subagent["agent_id"] = json!("a1");
    of_a_subagent["agent_transcript_path"] = json!("/t/a.jsonl");
    let end = json!({ "fact": "task_ended", "task": "a1", "file": "/t/a.jsonl" });
    says("subagent-stop", of_a_subagent, json!([end, { "fact": "tasks", "running": running, "background": true, "cut": true }]));
    // (one that doesn't say what else runs says nothing of it)
    says("subagent-stop", json!({ "agent_id": "a1" }), json!([{ "fact": "task_ended", "task": "a1" }]));
    says("stop", json!({ "background_tasks": [] }), json!([{ "fact": "tasks", "background": true, "running": [] }, { "fact": "turn_ended", "how": "finished" }]));
    // (a task that isn't in the list has ended. So each that runs is in it, however many)
    let many: Vec<_> = (0..100).map(|i| json!({ "id": format!("t{i}"), "type": "shell", "status": "running" })).collect();
    assert_eq!(said("stop", &json!({ "background_tasks": many }))[0]["running"].as_array().unwrap().len(), 100);
    let many: Vec<_> = (0..=deckhand_protocol::activity::RUNNING_MAX).map(|i| json!({ "id": format!("t{i}"), "status": "running" })).collect();
    let cut = said("stop", &json!({ "background_tasks": many }));
    assert_eq!(cut[0]["cut"], true);
    assert_eq!(cut[0]["running"].as_array().unwrap().len(), deckhand_protocol::activity::RUNNING_MAX);
}

#[test]
fn codex_and_copilot() {
    let start = json!({ "session_id": UUID, "cwd": "/w", "source": "startup", "model": "gpt-6", "transcript_path": "/x" });
    let began = json!([[{ "conversation": format!("conv_{UUID}"), "folder": "/w", "resumed": false }], [{ "fact": "model", "model": "gpt-6" }]]);
    says("codex-session-start", start.clone(), began.clone());
    says("copilot-session-start", start, began);
    let begins = json!([[{ "conversation": format!("conv_{UUID}"), "resumed": false }], []]);
    says("copilot-session-start", json!({ "sessionId": UUID }), begins.clone());
    assert_eq!(said_in("copilot-session-start", &json!({}), Some(&format!(" {UUID} "))), begins);
    for bad in ["abc-1", "--resume", "01a1d0d6-5353-7ff3-9308-ff91070ad53z", "01a1d0d6-5353-7ff3-9308-ff91070ad530 x", ""] {
        says("codex-session-start", json!({ "session_id": bad, "source": "startup" }), json!(null));
    }
    for harness in ["codex", "copilot"] {
        says(&format!("{harness}-prompt-submit"), json!({ "prompt": " Fix it\nSECRET" }), json!([{ "fact": "turn_began", "prompt": "Fix it" }]));
        says(&format!("{harness}-stop"), json!({ "last_assistant_message": "SECRET Shall I?" }), json!([{ "fact": "turn_ended", "how": "question" }]));
    }
    let asks = said("codex-permission", &json!({ "tool_input": { "command": "SECRET" } }));
    assert_eq!((&asks[0]["waits_for"], asks.to_string().contains("SECRET")), (&json!("permission"), false));
    says("copilot-notification", json!({ "type": "idle_prompt" }), json!([{ "fact": "turn_ended" }]));
    assert_eq!(said("copilot-notification", &json!({ "notification_type": "elicitation_dialog" }))[0]["waits_for"], "question");
}

#[test]
fn antigravitys_subagents() {
    let call = |id: &str, name: &str, args: Value| json!({ "toolCall": { "id": id, "name": name, "args": args } });
    let began = |fields: Value| {
        let mut fact = json!({ "fact": "task_began", "kind": "subagent" });
        fact.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        json!([fact])
    };
    let role = json!({ "Role": "Researcher", "TypeName": "research", "Prompt": "SECRET", "Model": "pro" });
    says("agy-subagent-pre", call("c1", "invoke_subagent", role), began(json!({ "task": "c1", "title": "Researcher", "agent_type": "research", "model": "pro" })));
    let inherits = json!({ "TypeName": "research", "Model": "Inherit" });
    says("agy-subagent-pre", call("c2", "invoke_subagent", inherits), began(json!({ "task": "c2", "title": "research", "agent_type": "research" })));
    says("agy-subagent-pre", call("w", "run_workflow", json!({ "Description": "Fan out" })), began(json!({ "task": "w", "title": "Fan out", "agent_type": "workflow" })));
    let step = json!({ "stepIdx": 4, "toolCall": { "name": "invoke_subagent" } });
    says("agy-subagent-pre", step.clone(), began(json!({ "task": "step:4", "title": "subagent" })));
    let mut failed = step;
    failed["error"] = json!("SECRET");
    says("agy-subagent-post", failed, json!([{ "fact": "task_ended", "task": "step:4", "failed": true }]));
    says("agy-subagent-post", call("c1", "invoke_subagent", json!({})), json!(null));
    let kill = json!({ "Action": "kill", "ConversationIds": ["a", 3, "b"] });
    says("agy-subagent-post", call("m", "manage_subagents", kill), json!([{ "fact": "task_ended", "task": "a", "stopped": true }, { "fact": "task_ended", "task": "b", "stopped": true }]));
    let many = call("m", "manage_subagents", json!({ "Action": "kill", "ConversationIds": (0..40).map(|i| if i < 9 { json!(i) } else { json!(format!("c{i}")) }).collect::<Vec<_>>() }));
    assert_eq!(said("agy-subagent-post", &many).as_array().unwrap().len(), 16);
    says("agy-subagent-post", call("m", "manage_subagents", json!({ "Action": "kill_all" })), json!([{ "fact": "tasks", "running": [] }]));
    says("agy-stop", json!({ "fullyIdle": true }), json!([{ "fact": "tasks", "running": [] }]));
    says("agy-stop", json!({ "conversationId": "c", "fullyIdle": false }), json!(null));
    says(
        "agy-session-start",
        json!({ "conversationId": "c", "modelName": "pro", "transcriptPath": "/t" }),
        json!([[{ "conversation": "conv_c", "file": "/t", "resumed": false }], [{ "fact": "model", "model": "pro" }]]),
    );
}

#[test]
fn a_skill_is_used_when_it_is_called_or_its_file_is_read() {
    let calls = |skill: &str| json!({ "tool_name": "Skill", "tool_input": { "skill": skill } });
    for name in ["deploy-check", "deckhand-skills:deploy-check", "deckhand-project-skills:deploy-check"] {
        says("skill-use", calls(name), json!({ "uses": "deploy-check" }));
    }
    for name in ["others:deploy-check", "Deploy", "../x", "-x", ""] {
        says("skill-use", calls(name), json!(null));
    }
    let mut failed = calls("deploy-check");
    failed["tool_response"] = json!({ "is_error": true });
    says("skill-use", failed, json!(null));
    says("skill-use", json!({ "tool_name": "Read", "tool_input": { "file_path": "/a" } }), json!({ "reads": "/a" }));
    says("agy-post-tool-use", json!({ "toolCall": { "args": { "AbsolutePath": "/a" } } }), json!({ "reads": "/a" }));
    says("agy-post-tool-use", json!({ "Path": "/a", "error": "x" }), json!(null));

    let is_one = |path: &str| skills::below("/data", path).is_some_and(|skill| skill.to_string() == "my-skill");
    for folder in [
        "skills",
        "notes/skills",
        "harness-skills",
        "harness-skills/claude",
        "harness-skills/agy-plugin/skills",
        "harness-skills/pi-projects/0123456789abcdef",
        "harness-skills/claude-projects/0123456789abcdef/skills",
        "antigravity/profiles/me/config/plugins/deckhand-skills/skills",
    ] {
        assert!(is_one(&format!("/data/{folder}/my-skill/SKILL.md")), "{folder}");
    }
    for path in [
        "/data/my-skill/SKILL.md",
        "/data/skills/my-skill/README.md",
        "/data/skills/other/my-skill/SKILL.md",
        "/elsewhere/skills/my-skill/SKILL.md",
        "/data/harness-skills/../my-skill/SKILL.md",
        "/database/skills/my-skill/SKILL.md",
    ] {
        assert!(!is_one(path), "{path}");
    }
}

#[test]
fn only_the_first_line_of_a_prompt_or_workflow_title_leaves_here() {
    for end in ["\r", "\n", "\r\n"] {
        let text = format!("Review{end}SECRET second line");
        for word in ["prompt-submit", "codex-prompt-submit", "copilot-prompt-submit"] {
            says(word, json!({ "prompt": text }), json!([{ "fact": "turn_began", "prompt": "Review" }]));
        }
        let workflow = json!({
            "toolCall": {
                "id": "w", "name": "run_workflow",
                "args": { "Description": text }
            }
        });
        says(
            "agy-subagent-pre",
            workflow,
            json!([{
                "fact": "task_began", "task": "w", "kind": "subagent",
                "agent_type": "workflow", "title": "Review"
            }]),
        );
    }
}

/// The core hides what is secret, and knows a key only if all of it is there.
#[test]
fn a_long_line_ends_between_two_words() {
    let key = format!("glpat-{}", "x".repeat(20));
    for (before, kept) in [(485, 512), (486, 486), (500, 500), (511, 511), (512, 512)] {
        let line = input::line(&format!("{} {key} rest", "a".repeat(before))).unwrap();
        assert_eq!((line.as_str().len(), line.as_str().contains(&key)), (kept, before == 485), "{before}");
    }
    assert_eq!(input::line(&"k".repeat(513)), None);
    assert_eq!(input::line("k\u{0}\n l").unwrap().as_str(), "k l");
}

/// Every field of each hook's words, as something else than it should be, and gone.
#[test]
fn whatever_a_field_is_it_is_read_or_left_out() {
    let call = json!({ "id": "a", "name": "invoke_subagent", "args": { "Role": "r", "ConversationIds": ["a"], "Action": "kill", "Path": "/a" } });
    let tool = json!({ "todos": [{ "content": "x" }], "taskId": "1", "skill": "x", "subagent_type": "x" });
    let whole = json!({
        "session_id": UUID, "conversationId": "c", "source": "resume", "model": "m", "to_model": "m", "modelName": "m", "prompt": "p", "last_assistant_message": "x", "agent_id": "a",
        "background_tasks": [{ "id": "a", "status": "running" }], "session_crons": [{ "id": "a" }], "notification_type": "idle_prompt", "tool_name": "TodoWrite", "tool_input": tool,
        "tool_response": { "backgroundTaskId": "a" }, "toolCall": call, "fullyIdle": true, "permission_mode": "plan", "cwd": "/a", "task_id": "a"
    });
    for hook in HOOKS {
        for field in whole.as_object().unwrap().keys() {
            for other in [json!(null), json!(7), json!(true), json!(""), json!("\u{0}é\n"), json!("x".repeat(9999)), json!([[], {}, "", 1]), json!({ "id": [], "args": 1 })] {
                let mut input = whole.clone();
                input[field] = other;
                said(hook.word, &input);
            }
        }
        for nothing in [json!(null), json!(1), json!([]), json!("x")] {
            said(hook.word, &nothing);
        }
    }
}

/// The program that is shipped ends at a panic without a word. So this one runs itself, and looks at the end of that.
#[test]
fn a_panic_is_no_harnesss_business() {
    const INSIDE: &str = "HOOK_THAT_PANICS";
    if env::var_os(INSIDE).is_some() {
        // (and what it has to hear is said also if the time is up)
        assert!(super::says("late ", Instant::now()));
        HAS_SPOKEN.store(false, Ordering::Relaxed);
        answers_a_panic("{}");
        panic!("this is the one");
    }
    let mut again = Command::new(env::current_exe().unwrap());
    let ran = again.args(["--exact", "hooks::tests::a_panic_is_no_harnesss_business", "--nocapture"]).env(INSIDE, "1").output().unwrap();
    let out = String::from_utf8(ran.stdout).unwrap();
    assert!(ran.status.code() == Some(0) && out.ends_with("late {}") && ran.stderr.is_empty(), "{:?} {out:?} {:?}", ran.status, String::from_utf8(ran.stderr));
}

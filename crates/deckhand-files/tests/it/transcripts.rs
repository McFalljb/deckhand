//! What a line of each agent means.

use deckhand_files::transcript::{Call, Object, Outcome, Usage, claude, codex, copilot, parse, pi};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, failure_persistence: None, ..Default::default() })]
    #[test]
    fn a_line_of_any_text_is_no_trouble(line in "(\\\\|u|d83d|\\\\ud83d|\\\\ude00|\"|\\{|\\}|:|é|a){0,16}") {
        parse(line.as_bytes());
        parse(format!("{{\"a\":\"{line}\"}}").as_bytes());
    }
}

fn object(json: &str) -> Object {
    parse(json.as_bytes()).unwrap()
}

#[test]
fn half_an_emoji_costs_a_character_and_not_the_line() {
    let read = |json: &str| object(json)["a"].as_str().unwrap().to_owned();
    assert_eq!(read(r#"{"a":"x\ud83d"}"#), "x\u{fffd}");
    assert_eq!(read(r#"{"a":"\ude00\ud83d\ude00\\ud83d\ud83d\n"}"#), "\u{fffd}😀\\ud83d\u{fffd}\n");
    assert_eq!(read(r#"{"a":"\ud83d\ud83d\ude00\ud83dx"}"#), "\u{fffd}😀\u{fffd}x");
    assert_eq!(parse(b"{\"a\":\"\xff\"}").unwrap()["a"], "\u{fffd}");
    for text in ["", "[]", "1", "{", "{\"a\":\"\\u12\"}"] {
        assert!(parse(text.as_bytes()).is_none(), "{text}");
    }
}

fn origin(lines: &[&str]) -> (Option<bool>, Vec<bool>) {
    let mut origin = claude::Origin::default();
    let kept = lines.iter().map(|line| origin.see(&object(line))).collect();
    (origin.is_a_persons(), kept)
}

#[test]
fn a_claude_chat_is_a_persons_unless_its_first_lines_say_otherwise() {
    let own = r#"{"type":"user","isSidechain":false,"entrypoint":"cli"}"#;
    let sdk = r#"{"type":"user","entrypoint":"sdk-ts","userType":"external"}"#;
    let bare = r#"{"type":"assistant"}"#;
    let helper = r#"{"type":"user","isSidechain":true}"#;
    let attachment = r#"{"type":"attachment","entrypoint":"sdk-ts"}"#;
    let meta = r#"{"type":"user","isMeta":true,"entrypoint":"sdk-ts"}"#;
    let cases = [
        (vec![], Some(true)),
        (vec![own], Some(true)),
        // (a person can still go on with it)
        (vec![sdk], None),
        (vec![sdk, bare], None),
        // a person's, whatever comes later
        (vec![own, attachment, sdk], Some(true)),
        (vec![attachment, meta, own], Some(true)),
        (vec![attachment, meta], Some(true)),
        (vec![bare, sdk], Some(true)),
        (vec![sdk, own], Some(true)),
        (vec![helper], Some(false)),
    ];
    for (lines, is_a_persons) in cases {
        assert_eq!(origin(&lines).0, is_a_persons, "{lines:?}");
    }
    // a helper's line within a person's chat
    assert_eq!(origin(&[own, helper]), (Some(true), vec![true, false]));
}

#[test]
fn claude_lines_are_read() {
    let line = object(
        r#"{"type":"assistant","isSidechain":false,"costUSD":0.1,"isApiErrorMessage":true,"error":"rate_limit","message":{"id":"m1","model":"opus","role":"assistant","stop_reason":"end_turn","content":[
            {"type":"thinking","thinking":"..."},{"type":"text","text":" Done"},{"type":"text","text":""},{"type":"text","text":"Really "},{"type":"tool_use","id":"t1","name":"Read","input":{"path":"a"}}],
            "usage":{"input_tokens":5,"output_tokens":7.0,"cache_read_input_tokens":3,"cache_creation_input_tokens":-2}}}"#,
    );
    let claude::Line::Message(message) = claude::line(&line) else { panic!() };
    assert_eq!((message.is_user, message.is_turn, message.id, message.model, message.stop_reason), (false, true, Some("m1"), Some("opus"), Some("end_turn")));
    assert_eq!((message.is_api_error, message.error, message.has_thinking), (true, Some("rate_limit"), true));
    assert_eq!((message.text(), message.texts().next()), ("Done\nReally".into(), Some(" Done")));
    assert_eq!(message.calls().collect::<Vec<_>>(), [Call { id: "t1", name: "Read", arguments: Some(&serde_json::json!({ "path": "a" })) }]);
    assert_eq!(message.usage, Some(Usage { input: Some(5), output: Some(7), cache_read: Some(3), cache_write: None, cost: 0.1 }));

    let line = object(
        r#"{"type":"user","message":{"role":"user","usage":{},"content":[
            {"type":"tool_result","tool_use_id":"t1","is_error":true,"content":[{"type":"text","text":"a"},{"text":""},{"text":"b"}]},{"type":"tool_result","tool_use_id":"t2","content":"c"}]}}"#,
    );
    let claude::Line::Message(message) = claude::line(&line) else { panic!() };
    let outcomes: Vec<_> = message.outcomes().collect();
    assert_eq!(outcomes, [Outcome { id: "t1", is_error: Some(true), text: "a\n\nb".into() }, Outcome { id: "t2", is_error: None, text: "c".into() }]);
    assert_eq!((message.is_user, message.is_turn, message.usage), (true, true, None));

    // what isn't said counts for its usage, and none of its content is given: a kind that isn't known, and Claude's own
    let content =
        r#""message":{"role":"assistant","content":[{"type":"thinking"},{"type":"text","text":"x"},{"type":"tool_use","id":"t"},{"type":"tool_result","content":"y"}],"usage":{"output_tokens":7}}"#;
    for kind in [r#""type":"newmeta""#, r#""type":"assistant","isMeta":true"#, r#""type":"assistant","isCompactSummary":true"#, r#""kind":1"#] {
        let line = object(&format!("{{{kind},{content}}}"));
        let claude::Line::Message(message) = claude::line(&line) else { panic!() };
        assert_eq!((message.is_turn, message.usage.unwrap().output, message.has_thinking), (false, Some(7), true), "{kind}");
        assert_eq!((message.text(), message.texts().count(), message.calls().count(), message.outcomes().count()), (String::new(), 0, 0, 0), "{kind}");
    }

    assert_eq!(claude::line(&object(r#"{"type":"custom-title","customTitle":"T"}"#)), claude::Line::OwnTitle("T"));
    assert_eq!(claude::line(&object(r#"{"type":"ai-title","aiTitle":"T"}"#)), claude::Line::Title("T"));
    assert_eq!(claude::line(&object(r#"{"type":"summary","summary":"S"}"#)), claude::Line::Summary("S"));
    assert_eq!(claude::line(&object(r#"{"type":"system","subtype":"compact_boundary"}"#)), claude::Line::Compacted);
    for other in ["{}", r#"{"type":"system"}"#, r#"{"type":"user","message":{"role":"tool"}}"#, r#"{"type":"user","message":"x"}"#, r#"{"type":"summary","summary":1}"#] {
        assert_eq!(claude::line(&object(other)), claude::Line::Other, "{other}");
    }
}

#[test]
fn codex_lines_are_read() {
    let start = |json: &str| match codex::line(&object(json)) {
        codex::Line::Start(start) => (start.id.map(str::to_owned), start.source.map(str::to_owned), start.is_helper),
        other => panic!("{other:?}"),
    };
    assert_eq!(start(r#"{"type":"session_meta","payload":{"id":"1","source":{"subagent":"worker"}}}"#), (Some("1".into()), None, true));
    assert_eq!(start(r#"{"type":"session_meta","payload":{"source":"cli"}}"#), (None, Some("cli".into()), false));
    assert_eq!(start(r#"{"type":"session_meta","payload":{}}"#), (None, None, false));

    let cases = [
        (r#"{"type":"turn_context","payload":{"model":"m"}}"#, codex::Line::Model("m")),
        (
            r#"{"type":"response_item","payload":{"type":"message","role":"user","model":"m","content":[{"type":"input_text","text":" a"},{"type":"image","text":"no"},{"type":"text","text":"b "}]}}"#,
            codex::Line::Message(codex::Message { is_user: true, text: "a\nb".into(), model: Some("m"), is_shown: false }),
        ),
        (r#"{"type":"event_msg","payload":{"type":"agent_message","message":" a "}}"#, codex::Line::Message(codex::Message { is_user: false, text: "a".into(), model: None, is_shown: true })),
        (r#"{"type":"response_item","payload":{"type":"message","role":"developer","content":"x"}}"#, codex::Line::Other),
        (
            r#"{"type":"response_item","payload":{"type":"custom_tool_call","call_id":"c","name":"n","arguments":null,"input":"i"}}"#,
            codex::Line::Call(Call { id: "c", name: "n", arguments: Some(&"i".into()) }),
        ),
        (r#"{"type":"response_item","payload":{"type":"function_call_output","call_id":"c","output":"o"}}"#, codex::Line::Outcome(Outcome { id: "c", is_error: None, text: "o".into() })),
        (
            r#"{"type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":12,"output_tokens":34,"cached_input_tokens":56}}}}"#,
            codex::Line::Tokens(Some(Usage { input: Some(12), output: Some(34), cache_read: Some(56), ..Usage::default() })),
        ),
        (r#"{"type":"event_msg","payload":{"type":"token_count","info":null}}"#, codex::Line::Tokens(None)),
        (r#"{"type":"event_msg","payload":{"type":"turn_aborted"}}"#, codex::Line::Aborted),
        (r#"{"type":"event_msg"}"#, codex::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(codex::line(&object(json)), wanted, "{json}");
    }
}

#[test]
fn a_codex_message_and_its_twin_are_one_turn() {
    let mut turns = codex::Turns::default();
    let mut is_new = |is_user, text: &str, is_shown| turns.is_new(&codex::Message { is_user, text: text.into(), model: None, is_shown });
    assert!(is_new(true, "hello", false));
    assert!(!is_new(true, "hello", true));
    // the user says it again, twice
    assert!(is_new(true, "hello", false));
    assert!(is_new(true, "hello", false));
    // the other one answers the same, and there the shown one is first
    assert!(is_new(false, "hello", true));
    assert!(!is_new(false, "hello", false));
    assert!(is_new(false, "hello", true) && is_new(false, "other", false));
}

#[test]
fn copilot_lines_are_read() {
    let start = copilot::Start { is_resumed: false, id: Some("s"), folder: Some("/b"), model: Some("m"), time: Some("t") };
    let cases = [
        (r#"{"type":"session.start","data":{"sessionId":" s ","context":{"cwd":"a"},"cwd":"/b","selectedModel":"m","startTime":"t"}}"#, copilot::Line::Start(start)),
        (r#"{"type":"session.resume","data":{"context":{"cwd":"/a"},"cwd":"/b"}}"#, copilot::Line::Start(copilot::Start { is_resumed: true, id: None, folder: Some("/a"), model: None, time: None })),
        (r#"{"type":"session.model_change","data":{"newModel":"m"}}"#, copilot::Line::Model("m")),
        (r#"{"type":"user.message","data":{"content":" hi "}}"#, copilot::Line::User("hi")),
        (r#"{"type":"assistant.message","data":{"model":"m","content":"  Top answer  ","parentToolCallId":""}}"#, copilot::Line::Answer { text: "Top answer", model: Some("m") }),
        (r#"{"type":"assistant.message","data":{"parentToolCallId":"call-9","content":"a helper's"}}"#, copilot::Line::Other),
        (r#"{"type":"tool.execution_start","data":{"toolCallId":"c","toolName":"","name":"n","arguments":1}}"#, copilot::Line::Call(Call { id: "c", name: "n", arguments: Some(&1.into()) })),
        (r#"{"type":"abort","data":{}}"#, copilot::Line::Aborted),
        (r#"{"type":"abort"}"#, copilot::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(copilot::line(&object(json)), wanted, "{json}");
    }
    let outcomes = [
        (r#""success":true,"result":{"content":"r"}"#, Some(false), "r"),
        (r#""result":"r""#, None, "r"),
        (r#""success":true,"result":"r","error":{"message":"e"}"#, Some(true), "e"),
        (r#""result":"r","error":{}"#, Some(true), "r"),
        (r#""success":false,"error":"e""#, Some(true), "e"),
        (r#""success":false,"result":"r","error":"""#, Some(true), "r"),
    ];
    for (fields, is_error, text) in outcomes {
        let line = object(&format!(r#"{{"type":"tool.execution_complete","data":{{"toolCallId":"c",{fields}}}}}"#));
        assert_eq!(copilot::line(&line), copilot::Line::Outcome(Outcome { id: "c", is_error, text: text.into() }), "{fields}");
    }
}

#[test]
fn pi_lines_are_read() {
    let model = |json: &str| pi::header(&object(json)).unwrap().full_model();
    assert_eq!(model(r#"{"type":"session","provider":"anthropic","modelId":"m"}"#).unwrap(), "anthropic/m");
    assert_eq!(model(r#"{"type":"session","provider":"anthropic","modelId":"m","model":"x/y"}"#).unwrap(), "x/y");
    assert_eq!((model(r#"{"type":"session","modelId":"m"}"#), model(r#"{"type":"session","provider":"p"}"#)), (Some("m".into()), None));
    assert_eq!(pi::header(&object(r#"{"type":"message","id":"p1"}"#)), None);
    // an old Pi's first line, which is no header, still says where the chat was
    let old = object(r#"{"cwd":"/work/my-project"}"#);
    assert_eq!((pi::header(&old), pi::folder(&old)), (None, Some("/work/my-project")));
    assert_eq!((pi::folder(&object(r#"{"type":"session","cwd":"/w"}"#)), pi::folder(&object(r#"{"cwd":1}"#))), (Some("/w"), None));

    let line = object(
        r#"{"type":"message","message":{"role":"assistant","provider":"antigravity","model":"gemini-3","stopReason":"stop","timestamp":17,"content":[{"type":"text","text":"Hi"},
            {"type":"toolCall","id":"c1","name":"bash","arguments":{"cmd":"ls"}}],"usage":{"input":10,"output":5,"cacheRead":2,"cache_read_input_tokens":9,"cache_creation_input_tokens":4,
            "agyActual":{"input":100,"output":50,"cacheRead":"x"},"cost":{"total":0.25}}}}"#,
    );
    let pi::Line::Message(message) = pi::line(&line) else { panic!() };
    assert_eq!((message.is_user, message.provider, message.model, message.stop_reason, message.time), (false, Some("antigravity"), Some("gemini-3"), Some("stop"), Some(17_000)));
    assert_eq!((message.text(), message.calls().map(|call| call.name).collect::<Vec<_>>()), ("Hi".into(), vec!["bash"]));
    assert_eq!(message.usage, Some(Usage { input: Some(100), output: Some(50), cache_read: Some(2), cache_write: Some(4), cost: 0.25 }));

    let usage = Some(Usage { input: Some(1), ..Usage::default() });
    let data = object(r#"{"goal":1}"#);
    let outcome = |milliseconds| pi::Line::Outcome { tool: "bash", outcome: Outcome { id: "c", is_error: Some(false), text: "a\nb".into() }, time: None, milliseconds };
    let spaced = pi::Line::Outcome { tool: "bash", outcome: Outcome { id: "c", is_error: Some(false), text: "a\n\nb".into() }, time: None, milliseconds: None };
    let cases = [
        (r#"{"type":"session_info","name":"N"}"#, pi::Line::Name("N")),
        (r#"{"type":"model_change","provider":"p","modelId":"m"}"#, pi::Line::Model { provider: Some("p"), model: Some("m") }),
        (r#"{"type":"compaction","summary":"s","tokensBefore":9.0,"usage":{"input":1}}"#, pi::Line::Compacted { summary: Some("s"), tokens_before: 9, usage }),
        (r#"{"type":"branch_summary","usage":{"input":1}}"#, pi::Line::BranchSummary { usage }),
        (r#"{"type":"custom","customType":"pi-goal","data":{"goal":1}}"#, pi::Line::Custom { kind: "pi-goal", data: Some(&data) }),
        (
            r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"durationMs":-1,"details":{"durationMs":8},"content":[{"text":"a"},{"text":"b"}]}}"#,
            outcome(Some(8)),
        ),
        (r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"content":"a\nb"}}"#, outcome(None)),
        // an empty part between two is an empty line
        (r#"{"type":"message","message":{"role":"toolResult","toolName":"bash","toolCallId":"c","isError":false,"content":[{"text":""},{"text":"a"},{"text":""},{"text":"b"}]}}"#, spaced),
        // what the model was told isn't said by anybody, but it may name a helper's role
        (r#"{"type":"message","message":{"role":"developer","content":"x <active_agent name=\"Scout\"/>"}}"#, pi::Line::Instructions { role: Some("scout".into()) }),
        (r#"{"type":"message","message":{"role":"system","content":[{"type":"text","text":"x"},{"text":"<active_agent name='worker'/>"}]}}"#, pi::Line::Instructions { role: Some("worker".into()) }),
        (r#"{"type":"message","message":{"role":"system","content":"secret"}}"#, pi::Line::Instructions { role: None }),
        (r#"{"type":"message","message":{"role":"custom"}}"#, pi::Line::Other),
        ("{}", pi::Line::Other),
    ];
    for (json, wanted) in cases {
        assert_eq!(pi::line(&object(json)), wanted, "{json}");
    }
}

#[test]
fn a_helper_is_known_by_the_role_in_its_instructions() {
    let cases = [
        (r#"x <active_agent name="deckhand.worker"/> y"#, Some("deckhand.worker")),
        ("<active_agent name='Blender-Artist'>", Some("blender-artist")),
        (r#"<active_agent name="user"/> <active_agent id="1" name= "scout"/>"#, Some("scout")),
        (r#"<active_agent name="a/../b"/>"#, None),
        (r#"<active_agent name="unclosed/>"#, None),
        (r#"<active_agent name="a""#, None),
        ("<active_agent name=é>", None),
        ("", None),
    ];
    for (text, wanted) in cases {
        assert_eq!(pi::active_agent(text).as_deref(), wanted, "{text}");
    }
    assert_eq!((pi::role(" `Worker`: ").as_deref(), pi::role("a..b"), pi::role("-a"), pi::role(&"a".repeat(65))), (Some("worker"), None, None, None));
}

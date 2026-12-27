//! What holds for every type of the wire, asked of each of them with made-up values.

use proptest::{prelude::*, test_runner::TestRunner};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    command::{
        Command, CommandArgs, CommandName, EachCommand, Replied,
        agents::AgentRuleListReply,
        automation::JobListReply,
        desk::{AnsweredRequest, ConversationInfoReply, RequestOutcomeReply},
        each_command,
        files::{DocChange, DocEdit, DocImage},
        library::{InstructionRow, ProposalsReply, SqlReply, TemplateReply, ToolsReply},
        pages::AppCall,
    },
    error::ErrorCode,
    frame::{BadFrame, Frame},
    hello::{FirstMessage, read_hello},
    id::{DocId, HasIds, MachineId, StoreEpoch, TabId, addressed_to, told_by},
    json::{self, Json, Typed},
    limits::{
        APP_LINE_BYTES_MAX, APP_PARAMS_BYTES_MAX, CLIENT_BYTES_MAX, CLIENT_JSON, CORE_JSON, DOC_EDIT_BYTES_MAX, DOC_OPS_MAX, FRAME_BYTES_MAX, HELLO_BYTES_MAX, HOST_SETTINGS_BYTES_MAX,
        IMAGE_SOURCE_BYTES_MAX, WARNINGS_MAX,
    },
    message::{AppEnv, ClientMessage, CoreMessage, Event, Final, FromCore, Waits, WithReply, read_client, read_command, read_core, write},
    number::Count,
    plugin::HostSettings,
    sample::{Sample, Source},
    text::Secret,
    view::{AtlasView, AttentionView, HarnessChoice, JobsView, Mark, ProjectRow, SessionRow, SettingsView, StatusView, TabRow, ToolsView, UsageView},
};

const THERE: MachineId = MachineId([0x3f, 0x9a, 0x0c, 0x11, 0xd2, 0xe4, 0xb5, 0xa6]);

/// Asks `check` of many made-up values: it makes one from the bytes. Nothing in here is compiled for each type.
fn values(what: &str, cases: u32, check: &dyn Fn(Vec<u8>) -> Result<(), String>) {
    let mut runner = TestRunner::new(ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() });
    let bytes = proptest::collection::vec(any::<u8>(), 0..400);
    runner.run(&bytes, |bytes| check(bytes).map_err(TestCaseError::fail)).unwrap_or_else(|why| panic!("{what}: {why}"));
}
fn sample<T: Sample>(bytes: Vec<u8>) -> T {
    T::sample(&mut Source::new(bytes))
}
fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).unwrap()
}
fn holds(what: bool, why: impl Fn() -> String) -> Result<(), String> {
    if what { Ok(()) } else { Err(why()) }
}

/// Its text, once it was read again as the same value.
fn comes_back<T: Serialize + DeserializeOwned + PartialEq>(value: &T) -> Result<String, String> {
    let sent = text(write(value));
    let read = json::read::<T>(sent.as_bytes(), CORE_JSON).map_err(|why| format!("{why}: {sent}"))?;
    same(&sent, &text(write(&read)), read == *value)
}
fn same(sent: &str, again: &str, equal: bool) -> Result<String, String> {
    holds(equal && again == sent, || format!("{sent}\ncame back as\n{again}"))?;
    Ok(sent.into())
}

/// The ids in some JSON that say what they are of, and no machine: `tab_7`.
fn without_machine(json: &Value) -> Vec<String> {
    let bare = |text: &String| {
        let kinds = [
            "prj_", "ses_", "tab_", "pane_", "split_", "doc_", "com_", "ask_", "dl_", "ntc_", "trash_", "att_", "agt_", "task_", "mail_", "exec_", "chg_", "conv_", "run_", "note_", "grant_", "prop_",
            "rej_", "dock_", "recipe_", "tpl_", "rule_", "adopt_", "dev_",
        ];
        kinds.iter().filter_map(|kind| text.strip_prefix(kind)).any(|own| own.starts_with(|c: char| c.is_ascii_digit())) && !text.contains('@')
    };
    match json {
        Value::String(text) => Some(text).filter(|text| bare(text)).cloned().into_iter().collect(),
        Value::Array(items) => items.iter().flat_map(without_machine).collect(),
        Value::Object(map) => map.iter().flat_map(|(key, value)| Some(key).filter(|key| bare(key)).cloned().into_iter().chain(without_machine(value))).collect(),
        _ => vec![],
    }
}

/// Every id in a value is seen, so none of another machine's is ever taken for one of this machine's.
fn ids_are_all_seen<T: HasIds + Serialize + PartialEq + Clone>(mut value: T) -> Result<(), String> {
    value.each_id(&mut |machine| *machine = None);
    let ours = value.clone();
    let told = told_by(THERE, &mut value).is_ok();
    let theirs = write(&value);
    let back = addressed_to(THERE, &mut value).is_ok() && value == ours;
    holds(told && back, || format!("it isn't what it was: {}", String::from_utf8_lossy(&theirs)))?;
    names_a_machine(&theirs)
}
fn names_a_machine(json: &[u8]) -> Result<(), String> {
    let missed = without_machine(&serde_json::from_slice(json).unwrap());
    holds(missed.is_empty(), || format!("each_id misses {missed:?} in {}", String::from_utf8_lossy(json)))
}

fn arguments<C: CommandArgs>(bytes: Vec<u8>) -> Result<(), String> {
    let args: C = sample(bytes);
    comes_back(&args)?;
    ids_are_all_seen(args.clone())?;
    a_command(C::NAME, &args.into())
}
fn a_command(name: CommandName, command: &Command) -> Result<(), String> {
    let mut json: Value = serde_json::from_str(&comes_back(command)?).unwrap();
    holds(command.name() == name && json["type"] == name.as_str(), || format!("{name} is called {}", json["type"]))?;
    json["no_such_field"] = 1.into();
    holds(json::read::<Command>(&write(&json), CORE_JSON).is_err(), || format!("{name} takes a field it doesn't know"))
}

fn reply<C: CommandArgs>(bytes: Vec<u8>) -> Result<(), String> {
    let reply: C::Reply = sample(bytes);
    comes_back(&reply)?;
    let answer = Final::ok::<C>(&reply);
    holds(answer.clone().read::<C>().as_ref() == Ok(&reply), || format!("{answer:?}"))?;
    ids_are_all_seen(reply)?;
    let Final::Ok(WithReply { reply }) = answer else { unreachable!() };
    ids_by_name(C::NAME, reply)
}
/// The ids in a reply are seen too by who has the command's name alone, and in what became of an earlier request.
fn ids_by_name(name: CommandName, reply: Typed) -> Result<(), String> {
    let outcome = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::new(name, &reply).unwrap()) });
    for (name, mut json) in [(CommandName::RequestOutcome, Typed::of(&outcome)), (name, reply)] {
        name.ids_in_reply(&mut json, &mut |machine| *machine = Some(THERE)).unwrap();
        names_a_machine(json.text().as_bytes())?;
    }
    Ok(())
}

type Check = fn(Vec<u8>) -> Result<(), String>;
struct Checks(Vec<(CommandName, Check, Check)>);
impl EachCommand for Checks {
    fn visit<C: CommandArgs>(&mut self) {
        self.0.push((C::NAME, arguments::<C>, reply::<C>));
    }
}

#[test]
fn every_command_and_reply() {
    let mut all = Checks(vec![]);
    each_command(&mut all);
    assert_eq!(all.0.len(), CommandName::ALL.len());
    for (name, arguments, reply) in all.0 {
        values(name.as_str(), 8, &arguments);
        values(name.as_str(), 8, &reply);
    }
}

#[test]
fn every_message() {
    values("a client's", 1000, &|bytes| {
        let message: ClientMessage = sample(bytes);
        let sent = comes_back(&message)?;
        holds(read_client(sent.as_bytes()).as_ref() == Ok(&message), || sent.clone())?;
        ids_are_all_seen(message)
    });
    values("the core's", 1000, &|bytes| {
        let message: CoreMessage = sample(bytes);
        let sent = comes_back(&message)?;
        holds(matches!(read_core(sent.as_bytes()), Ok(FromCore::Message(read)) if read == message), || sent.clone())?;
        ids_are_all_seen(message)
    });
}

#[test]
fn every_command_has_a_name_and_a_sentence() {
    for name in CommandName::ALL {
        let words = name.as_str().split('.').flat_map(|part| part.split('_'));
        assert!(words.clone().count() <= 5 && words.clone().all(|word| !word.is_empty() && word.bytes().all(|b| b.is_ascii_lowercase())), "{name}");
        let about = name.about();
        assert!((10..=110).contains(&about.len()) && about.ends_with('.') && about.starts_with(|c: char| c.is_ascii_uppercase()), "{name}: {about}");
        assert_eq!(CommandName::from_name(name.as_str()), Some(*name));
    }
}

/// The id carries the store's epoch from the welcome through the command and the question to the outcome.
#[test]
fn a_request_from_before_a_new_epoch_is_never_said_not_to_have_run() {
    let now = StoreEpoch(4);
    for id in ["req_0000000000000003_00000000000000ff_7", "req_0000000000000004_00000000000000ff_7", "req_0000000000000005_00000000000000ff_7"] {
        let read = |command: Value| match read_client(&write(&json!({ "type": "command", "id": id, "command": command }))) {
            Ok(ClientMessage::Command(request)) => request,
            other => panic!("{other:?}"),
        };
        let Command::RequestOutcome(asked) = read(json!({ "type": "request.outcome", "request": id })).command else { panic!() };
        let sent = read(json!({ "type": "tab.close", "tab": "tab_1" }));
        assert_eq!((asked.request, sent.id.to_string().as_str()), (sent.id, id));
        let started = sent.may_start(now).map_err(|refusal| refusal.code());
        let expected = if sent.id.epoch == now { (json!("not_run"), Ok(())) } else { (json!("unknown"), Err(ErrorCode::Interrupted)) };
        assert_eq!((json!(RequestOutcomeReply::of_missing(asked.request, now))["state"].clone(), started), expected, "{id}");
    }
}

fn bad(text: &[u8]) -> (Option<String>, ErrorCode, String) {
    let bad = read_client(text).expect_err("refused");
    let request = if let Waits::Request(id) = bad.waits { Some(id.to_string()) } else { None };
    (request, bad.refusal.code(), bad.refusal.message().into())
}

#[test]
fn a_bad_message_is_told_what_is_wrong() {
    let id = "req_0000000000000003_00000000000000ff_3";
    let ask = |command: Value| bad(&write(&json!({ "type": "command", "id": id, "command": command })));
    let (request, code, _) = ask(json!({ "type": "tab.shut", "tab": "tab_1" }));
    assert_eq!((request.as_deref(), code), (Some(id), ErrorCode::UnknownCommand));
    let (request, code, why) = ask(json!({ "type": "tab.close", "tab": "ses_1" }));
    assert_eq!((request.as_deref(), code), (Some(id), ErrorCode::BadArguments));
    assert!(why.contains("tab.close") && why.contains("is a session, and a tab is wanted"), "{why}");
    assert!(ask(json!({ "type": "tab.close" })).2.contains("missing field `tab`"));
    assert!(ask(json!({ "type": "tab.close", "tab": "tab_1", "tab_id": 1 })).2.contains("unknown field `tab_id`"));
    assert!(ask(json!({ "type": "setting.set", "setting": { "name": "dim_panes", "value": true, "for": "me" } })).2.contains("unknown field `for`"));
    assert_eq!(bad(b"{\"type\":\"state.subscribe\"}").1, ErrorCode::BadMessage);
    assert_eq!(bad(b"{\"type\":\"command\",\"type\":\"ping\"}").1, ErrorCode::BadMessage);
    assert_eq!(bad(b"not json").1, ErrorCode::BadMessage);
}

/// A command that a program of ours sends on is refused as the core would refuse it, good or bad.
#[test]
fn a_command_by_itself_is_read_as_the_core_reads_it() {
    let id = "req_0000000000000003_00000000000000ff_3";
    let deep = format!(r#"{{"type":"app.call","tab":"tab_1","method":"a","params":{}1{}}}"#, "[".repeat(80), "]".repeat(80));
    let all = [
        r#"{"type":"tab.close","tab":"tab_1"}"#,
        r#"{"type":"tab.close"}"#,
        r#"{"type":"tab.close","tab":"x"}"#,
        r#"{"type":"tab.close","tab":"tab_1","x":1}"#,
        r#"{"type":"tab.shut"}"#,
        r#"{"type":"tab.close","tab":"tab_1","tab":"tab_2"}"#,
        "{}",
        &deep,
    ];
    for text in all {
        let whole = read_client(format!(r#"{{"type":"command","id":"{id}","command":{text}}}"#).as_bytes());
        match (read_command(text.as_bytes()), whole) {
            (Ok(command), Ok(ClientMessage::Command(request))) => assert_eq!(command, request.command),
            (Err(alone), Err(bad)) if text != "{}" => assert_eq!((alone.code(), alone.message()), (bad.refusal.code(), bad.refusal.message())),
            (Err(alone), Err(_)) => assert_eq!(alone.code(), ErrorCode::UnknownCommand),
            other => panic!("{text}: {other:?}"),
        }
    }
    assert_eq!(read_command(b"get it").unwrap_err().code(), ErrorCode::BadMessage);
}

/// Each token of a plugin host goes through its settings, and none into a sentence about them.
#[test]
fn a_plugin_hosts_settings_say_nothing_of_a_token() {
    let worker = json!({ "plugin": "notes", "package": "05".repeat(32), concat!("tok", "en"): "hunter2", "source": "x", "actions": [], "budget": { "memory_bytes": 1, "steps": 1, "time_ms": 1 } });
    let read = |json: Value| HostSettings::read(&write(&json));
    let settings = read(json!({ "socket": "/x/core.sock", "workers": [worker] })).unwrap();
    assert_eq!((settings.workers[0].token.reveal(), &settings.workers[0].events), ("hunter2", &None));
    let sent = settings.write().unwrap();
    assert_eq!(HostSettings::read(&sent[4..]), Ok(settings.clone()));
    assert_eq!(sent[..4], (sent.len() as u32 - 4).to_le_bytes());
    let token = "hunter2";
    for bad in [json!({ "socket": "/x", "workers": [{ "token": [token] }] }), json!({ "socket": "/x", "hunter2": 1 }), json!(["hunter2"])] {
        assert!(!read(bad).unwrap_err().to_string().contains("hunter2"));
    }
    assert!(!HostSettings::read(br#"{"hunter2":1,"hunter2":1}"#).unwrap_err().to_string().contains("hunter2"));
    let mut large = settings;
    large.workers[0].source = "x".repeat(HOST_SETTINGS_BYTES_MAX as usize);
    assert_eq!(large.write(), None);
}

/// Whoever waits for an answer is found, however bad the message is.
#[test]
fn a_bad_message_says_who_waits() {
    let id = "req_0000000000000003_00000000000000ff_3";
    let command = |args: &str| format!(r#"{{"type":"command","id":"{id}","command":{{"type":"app.call","tab":"tab_1","method":"a","params":{args}}}}}"#);
    let deep = "[".repeat(CLIENT_JSON.depth as usize) + &"]".repeat(CLIENT_JSON.depth as usize);
    let keys = format!("{{{}}}", (0..CLIENT_JSON.keys).map(|i| format!("\"{i}\":0")).collect::<Vec<_>>().join(","));
    let long = format!("\"{}\"", "x".repeat(CLIENT_BYTES_MAX as usize));
    let waits = |text: &str| read_client(text.as_bytes()).expect_err("refused").waits;
    for args in ["[]", "1", &deep, &keys, &long] {
        assert_eq!(waits(&command(args)), Waits::Request(id.parse().unwrap()), "{}", &args[..args.len().min(20)]);
    }
    for kind in ["command", "agent_command", "view.subscribe", "events.subscribe", "terminal.attach", "app.starts", "ping"] {
        assert_eq!(waits(&format!(r#"{{"type":"{kind}","n":{deep}}}"#)), Waits::Somebody, "{kind}");
    }
    assert_eq!([waits("no JSON"), waits(""), waits("{}"), waits(r#"{"type":7}"#), waits(r#"{"type":"hello"}"#)], [Waits::Somebody; 5]);
    // Whoever says hello waits for a welcome, and never for a request.
    assert_eq!(waits(&format!(r#"{{"type":"hello","id":"{id}"}}"#)), Waits::Somebody);
    for kind in ["panes", "facts", "received", "news.seen", "tab.report", "app.line", "answer", "terminal.detach", "of.a.later.build"] {
        assert_eq!(waits(&format!(r#"{{"type":"{kind}","x":1}}"#)), Waits::Nobody, "{kind}");
    }
}

/// Each at its exact value, and one past it.
#[test]
fn the_limits_are_where_they_say() {
    let nested = |depth: u32| format!("{{\"type\":\"ping\",\"n\":{}{}}}", "[".repeat(depth as usize - 1), "]".repeat(depth as usize - 1));
    let keys = |count: u32| format!("{{\"type\":\"ping\",{}}}", (1..count).map(|i| format!("\"{i}\":0")).collect::<Vec<_>>().join(","));
    let says = |text: String, words: &str| bad(text.as_bytes()).2.contains(words);
    assert!(!says(nested(CLIENT_JSON.depth), "nested too deeply") && says(nested(CLIENT_JSON.depth + 1), "nested too deeply"));
    assert!(!says(keys(CLIENT_JSON.keys), "too many keys") && says(keys(CLIENT_JSON.keys + 1), "too many keys"));

    let header = |length: u32| [&[0, 0, 0, 0, 7][..], &length.to_le_bytes()].concat();
    assert_eq!(Frame::split(&header(FRAME_BYTES_MAX), FRAME_BYTES_MAX), Ok(None), "it waits for the rest");
    assert_eq!(Frame::split(&header(FRAME_BYTES_MAX + 1), FRAME_BYTES_MAX), Err(BadFrame::TooLarge));

    let hello = |length: u32| {
        let start = concat!(r#"{"type":"hello","protocol":{"speaks":2,"accepts":2},"client":{"kind":"program","tok"#, r#"en":"t"}}"#);
        read_hello(format!("{start}{}", " ".repeat(length as usize - start.len())).as_bytes())
    };
    assert!(matches!(hello(HELLO_BYTES_MAX), FirstMessage::Hello { .. }));
    assert!(matches!(hello(HELLO_BYTES_MAX + 1), FirstMessage::Refuse(refused) if refused.refusal.code() == ErrorCode::TooLarge));
}

/// What a command's own rule refuses, on both sides of each limit. The refusal comes from reading the message.
#[test]
fn a_command_is_within_its_limits() {
    let read = |command: Command| read_client(&write(&json!({ "type": "command", "id": "req_0000000000000003_0000000000000001_1", "command": command }))).map(drop).map_err(|bad| bad.refusal.code());
    let refused = Err(ErrorCode::BadArguments);
    let count = |n: usize| Count::new(n as u64).unwrap();
    let edit = |inserts: &[usize]| DocEdit {
        doc: DocId::here(1),
        base_rev: count(1),
        changes: inserts.iter().map(|n| DocChange { at: count(0), delete: count(0), insert: "a".repeat(*n) }).collect(),
        group: None,
    };
    assert_eq!((read(edit(&[1; DOC_OPS_MAX]).into()), read(edit(&[1; DOC_OPS_MAX + 1]).into())), (Ok(()), refused));
    assert_eq!((read(edit(&[1, DOC_EDIT_BYTES_MAX - 1]).into()), read(edit(&[1, DOC_EDIT_BYTES_MAX]).into())), (Ok(()), refused));
    let image = |bytes: usize| read(DocImage { doc: DocId::here(1), source: "a".repeat(bytes) }.into());
    assert_eq!([image(0), image(1), image(IMAGE_SOURCE_BYTES_MAX), image(IMAGE_SOURCE_BYTES_MAX + 1)], [refused, Ok(()), Ok(()), refused]);

    let ended = |warnings: usize| {
        let fact = json!({ "fact": "task_ended", "task": "t", "warnings": vec!["w"; warnings] });
        read_client(&write(&json!({ "type": "command", "id": "req_0000000000000003_0000000000000001_1", "command": { "type": "agent.report", "facts": [fact] } })))
            .map(drop)
            .map_err(|bad| bad.refusal.code())
    };
    assert_eq!([ended(WARNINGS_MAX), ended(WARNINGS_MAX + 1)], [Ok(()), refused]);

    let call = |method: &str, params: &str| read(AppCall { tab: TabId::here(1), method: method.into(), params: Some(serde_json::from_str(params).unwrap()), timeout_ms: None }.into());
    let sized = |bytes: usize| format!(r#"{{"a":"{}"}}"#, "x".repeat(bytes - 8));
    assert_eq!((call("a", &sized(APP_PARAMS_BYTES_MAX)), call("a", &sized(APP_PARAMS_BYTES_MAX + 1))), (Ok(()), refused));
    for bad in ["[]", "1", r#"{"id":1}"#, r#"{"v":1}"#, r#"{"\u0074ype":1}"#, r#"{"a\u0000":1}"#] {
        assert_eq!(call("a", bad), refused, "{bad}");
    }
    let longest = "a".repeat(64);
    assert_eq!([call(&longest, "{}"), call(&(longest + "a"), "{}")], [Ok(()), refused]);
    for bad in ["", "1a", "a b", "ä", "tab.quit", "Tab.Quit", "hello"] {
        assert_eq!(call(bad, "{}"), refused, "{bad:?}");
    }

    let panes = |grid: serde_json::Value| read_client(&write(&json!({ "type": "panes", "panes": [{ "pane": "pane_1", "grid": grid }] }))).is_ok();
    // (the largest and one more: with a larger one the session holder refuses the terminal, and the emulator ends the core)
    for (cols, rows, fits) in [(0, 24, false), (80, 0, false), (1, 1, true), (2000, 1000, true), (2001, 1000, false), (2000, 1001, false)] {
        assert_eq!(panes(json!({ "cols": cols, "rows": rows, "width": 720, "height": 444 })), fits, "{cols} x {rows}");
    }
}

#[test]
fn the_room_of_panes_makes_sense_or_isnt_read() {
    let fits = json!({ "width": 1200, "height": 0, "cell_w": 7.8, "cell_h": 17, "around_w": 0, "around_h": 28.5 });
    let read = |name: &str, value: Value| {
        let mut room = fits.clone();
        room[name] = value;
        read_client(&write(&json!({ "type": "panes", "panes": [], "room": room })))
    };
    assert!(read("width", json!(65_535)).is_ok() && read("cell_w", json!(1)).is_ok() && read("cell_h", json!(1000)).is_ok());
    for (name, value) in [
        ("width", json!(65_536)),
        ("height", json!(65_536)),
        ("cell_w", json!(0)),
        ("cell_h", json!(-7.8)),
        ("cell_w", json!(1e-300)),
        ("cell_h", json!(1000.5)),
        ("around_w", json!(-1)),
        ("around_h", json!(1e300)),
    ] {
        let refused = read(name, value).unwrap_err();
        assert!(refused.refusal.code() == ErrorCode::BadMessage && refused.waits == Waits::Nobody, "{name}");
        assert!(refused.refusal.message().contains("points"), "{name}: {}", refused.refusal.message());
    }
}

/// An app gets the parameters byte for byte, and so does whoever asked it get the answer and the error's data.
#[test]
fn what_an_app_is_told_isnt_touched() {
    let theirs = r#"{ "b":18446744073709551617, "a":[1.0,  1e2,"\u00e9"] }"#;
    let sent = format!(r#"{{"type":"command","id":"req_0000000000000003_0000000000000001_1","command":{{"type":"app.call","tab":"tab_1","method":"scene.set","params":{theirs}}}}}"#);
    let read = read_client(sent.as_bytes()).unwrap();
    assert!(String::from_utf8(write(&read)).unwrap().contains(theirs));
    for answer in
        [format!(r#"{{"end":"ok","reply":{{"result":{theirs}}}}}"#), format!(r#"{{"end":"refused","refusal":{{"code":"app_error","message":"No.","detail":{{"kind":"app","data":{theirs}}}}}}}"#)]
    {
        let sent = format!(r#"{{"type":"finished","id":"req_0000000000000003_0000000000000001_1","serial":1,"needs":{{"epoch":"1","rev":1}},"answer":{answer}}}"#);
        let Ok(FromCore::Message(message)) = read_core(sent.as_bytes()) else { panic!("{answer}") };
        assert!(String::from_utf8(write(&message)).unwrap().contains(theirs), "{answer}");
    }
    let lines: Json = serde_json::from_str("{\n  \"a\": \"x\\ny\"\r\n}").unwrap();
    assert_eq!(lines.text(), r#"{   "a": "x\ny"  }"#, "a message can be a line itself");
}

/// The window hosts the apps: what goes between them passes through the core, and isn't touched there either.
#[test]
fn a_line_of_an_apps_goes_through_as_it_is() {
    let theirs = "{\"v\":1,\"type\":\"input\",\t\"n\":1e400, \"text\":\"é\\n\\\"\u{2028}\"}\r";
    let message = |kind: &str, line: &str| {
        let mut message = json!({ "type": kind, "tab": "tab_9", "line": line });
        if kind == "app.line" {
            message["attempt"] = json!(1);
        }
        write(&message)
    };
    let Ok(ClientMessage::AppLine(to)) = read_client(&message("app.line", theirs)) else { panic!() };
    let Ok(FromCore::Message(CoreMessage::AppSaid(from))) = read_core(&message("app.said", theirs)) else { panic!() };
    assert_eq!((to.line.as_str(), from.line.as_str()), (theirs, theirs));
    for (line, fits) in [("x".repeat(APP_LINE_BYTES_MAX as usize), true), ("x".repeat(APP_LINE_BYTES_MAX as usize + 1), false), ("{}\n{}".into(), false), ("{}\n".into(), false)] {
        assert_eq!((read_client(&message("app.line", &line)).is_ok(), read_core(&message("app.said", &line)).is_ok()), (fits, fits), "{line:.10}");
    }
    let env = AppEnv { tab: TabId::here(9), attempt: Count::from(1), env: [("DECKHAND_TOKEN".into(), Secret::new("hunter2"))].into() };
    assert!(!format!("{env:?}").contains("hunter2") && text(write(&CoreMessage::AppEnv(env))).contains("hunter2"), "it travels, and is never printed");
}

#[test]
fn an_agents_command_is_never_read_as_the_users() {
    let id = "req_0000000000000003_0000000000000001_1";
    let command = json!({ "type": "tab.close", "tab": "tab_1" });
    let rights_of = |role: &str, capability: &str| {
        json!({
            "role": role, "opens_tabs": true, "set": [],
            "bounds": {
                "level": "balanced", "control": "own_work", "reach": "own_session", "capabilities": { capability: "ask" }, "acts": {}, "confinement": "none", "shell": true
            }
        })
    };
    let rights = rights_of("tab_agent", "workspace");
    let read = |message: Value| read_client(&write(&message));
    assert!(matches!(read(json!({ "type": "agent_command", "id": id, "agent": "agt_1", "rights": rights, "command": command })), Ok(ClientMessage::AgentCommand(_))));
    assert!(read(json!({ "type": "visitor", "agent": "agt_1", "rights": rights })).is_ok());
    assert!(read(json!({ "type": "plugin_command", "id": id, "call": { "plugin": "sample", "package": "a".repeat(64), "action": "show" } })).is_ok());
    for (what, message) in [
        ("plugin without a package", json!({ "type": "plugin_command", "id": id, "call": { "plugin": "sample", "action": "show" } })),
        ("rights on the user's own", json!({ "type": "command", "id": id, "rights": rights, "command": command })),
        ("no rights", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "command": command })),
        ("rights nobody knows", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "rights": rights_of("user", "workspace"), "command": command })),
        ("a capability nobody knows", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "rights": rights_of("job", "root"), "command": command })),
    ] {
        assert!(read(message).is_err(), "{what}");
    }
}

/// Whether a client can send this command.
fn taken(command: Value) -> Result<(), String> {
    serde_json::from_value::<Command>(command).map(drop).map_err(|why| why.to_string())
}

/// v1's window switches a tool in several places at once, which is one change and one undo.
#[test]
fn each_choice_about_a_tool_says_where() {
    let activate = |places: &[Value]| {
        let choices: Vec<_> = places.iter().map(|place| json!({ "tool": "skill:review", "set": "off", "place": place })).collect();
        taken(json!({ "type": "library.tool_activate", "choices": choices }))
    };
    let (default, chats, project) = (json!({ "default": true }), json!({ "chats": true }), |n: u32| json!({ "project": format!("prj_{n}") }));
    // *Everywhere off* where a template has it on in one project, and where no default is
    assert_eq!(activate(&[default.clone(), project(2)]), Ok(()));
    assert_eq!(activate(&[project(1), project(3), project(2)]), Ok(()));
    assert_eq!(activate(&[default.clone(), chats.clone(), project(1)]), Ok(()));
    assert!(activate(&[]).is_err(), "a change of nothing");
    // what follows a template is one place, and the default is none
    for (command, place) in [("template_apply", &chats), ("template_apply", &project(1)), ("template_unlink", &chats), ("template_unlink", &project(1))] {
        let mut command = json!({ "type": format!("library.{command}"), "place": place });
        if command["type"] == "library.template_apply" {
            command["template"] = json!("tpl_1");
            command["pinned"] = json!(false);
        }
        assert_eq!(taken(command.clone()), Ok(()), "{command}");
        command["place"] = default.clone();
        assert!(taken(command.clone()).is_err(), "{command}");
    }
    let compared = |place: &Value, on: bool| json!({ "tool": "skill:review", "place": place, "on": on, "why": if on { "global" } else { "project" } });
    let all = json!([compared(&default, true), compared(&chats, false), compared(&project(1), true)]);
    assert_eq!(taken(json!({ "type": "library.tools", "place": chats, "compare": true })), Ok(()));
    assert_eq!(comes_back_as::<ToolsReply>(&json!({ "tools": [], "managed_only": { "everywhere": false, "here": "inherit", "on": false }, "compare": all })), Ok(()));

    let nowhere = [json!(null), json!({}), json!({ "default": false }), json!({ "project": null }), json!({ "project": "" }), json!({ "default": true, "project": "prj_1" }), json!("default")];
    for nowhere in &nowhere {
        assert!(activate(&[default.clone(), nowhere.clone()]).is_err(), "{nowhere}");
    }
    let mut commands = vec![
        json!({ "type": "library.tool_policy", "managed_only": "on" }),
        json!({ "type": "library.instruction_apply", "which": { "harness": "pi" } }),
        json!({ "type": "agent.configure", "harness": "pi", "set": { "kind": "model", "model": "m" } }),
        json!({ "type": "policy.set", "change": { "kind": "preset", "preset": "free" } }),
    ];
    for command in &mut commands {
        assert!(taken(command.clone()).unwrap_err().contains("missing field `place`"), "{command}");
        for (place, fits) in nowhere.iter().map(|place| (place, false)).chain([(&default, true), (&project(2), true), (&chats, false)]) {
            command["place"] = place.clone();
            assert_eq!(taken(command.clone()).is_ok(), fits, "{command}");
        }
    }
}

/// Where a skill is offered is said. Left out, it is never everywhere.
#[test]
fn a_scope_says_everywhere_or_names_something() {
    let nothing = [
        json!({}),
        json!({ "all": false }),
        json!({ "projects": [] }),
        json!({ "projects": ["prj_2"], "models": [] }),
        json!({ "all": true, "projects": ["prj_2"] }),
        json!({ "folders": [] }),
        json!({ "projects": null }),
    ];
    let something = [json!({ "all": true }), json!({ "projects": ["prj_2"] }), json!({ "folders": ["/srv/notes"] }), json!({ "harnesses": ["pi"], "models": ["m"] })];
    // whether it can be left out
    for (command, without) in [
        (json!({ "type": "skill.scope", "skill": "review" }), false),
        (json!({ "type": "skill.adopt", "which": { "source": "/x" } }), false),
        (json!({ "type": "skill.adopt", "which": { "all": true } }), false),
        (json!({ "type": "skill.write", "skill": "review", "op": "add" }), false),
        (json!({ "type": "skill.write", "skill": "review", "op": "update", "version": 3 }), true),
        (json!({ "type": "proposal.approve", "proposal": "prop_1" }), true),
    ] {
        assert_eq!(taken(command.clone()).is_ok(), without, "{command}");
        let with = |scope: &Value| {
            let mut command = command.clone();
            command["scope"] = scope.clone();
            taken(command)
        };
        for scope in &nothing {
            assert!(with(scope).is_err(), "{command} with {scope}");
        }
        for scope in &something {
            assert_eq!(with(scope), Ok(()), "{command} with {scope}");
        }
    }
}

/// What would count for more if it were left out, or were an empty list, is said.
#[test]
fn nothing_left_out_means_all_of_it() {
    let (all, session) = (json!({ "all": true }), json!({ "session": "ses_1" }));
    let bar = |on: Value| json!({ "type": "plugin.bar_set", "bar": { "id": "b", "text": "t", "on": on } });
    let profile = |field: &str, only: Value| json!({ "type": "agent.profile.set", "role": "scout", "scope": { "kind": "everywhere" }, "fields": { field: only } });
    let create = |more: Value| {
        let mut command = json!({ "type": "agent.profile.create", "role": "scout", "scope": { "kind": "everywhere" } });
        command.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        command
    };
    for (command, refused) in [
        (json!({ "type": "plugin.bar_set", "bar": { "id": "b", "text": "t" } }), "missing field `on`"),
        (json!({ "type": "plugin.bar_remove", "bar": "b" }), "missing field `on`"),
        (json!({ "type": "agent.restart", "which": { "kind": "changed" } }), "missing field `harness`"),
        (json!({ "type": "library.template_apply", "template": "tpl_1", "place": { "project": "prj_2" } }), "missing field `pinned`"),
        (create(json!({})), "`harnesses`"),
        (create(json!({ "fields": { "tools": { "all": true }, "projects": { "all": true } } })), "`harnesses`"),
        (profile("tools", json!({ "tools": [] })), "at least one"),
        (profile("harnesses", json!({ "harnesses": [] })), "at least one"),
        (profile("projects", json!({ "projects": [] })), "at least one"),
        (profile("projects", json!({})), "say which"),
    ] {
        let why = taken(command.clone()).expect_err(&command.to_string());
        assert!(why.contains(refused), "{command}: {why}");
    }
    for command in [
        bar(all.clone()),
        bar(session.clone()),
        json!({ "type": "plugin.bar_remove", "bar": "b", "on": session }),
        json!({ "type": "agent.restart", "which": { "kind": "changed", "harness": "claude", "offer": "version" } }),
        json!({ "type": "library.template_apply", "template": "tpl_1", "place": { "project": "prj_2" }, "pinned": false }),
        create(json!({ "fields": { "harnesses": all } })),
        create(json!({ "template": "reviewer", "fields": { "harnesses": { "harnesses": ["pi"] } } })),
        profile("tools", all.clone()),
        profile("tools", json!({ "tools": ["read"] })),
        profile("harnesses", all.clone()),
        profile("harnesses", json!({ "harnesses": ["pi"] })),
        profile("projects", all),
        profile("projects", json!({ "projects": ["prj_2"] })),
        profile("projects", json!({ "folders": ["~/notes"] })),
    ] {
        assert_eq!(taken(command.clone()), Ok(()), "{command}");
    }
}

/// A later build's reply goes through one that doesn't know its command, and comes to one that does. It is still said
/// that it was done.
#[test]
fn done_is_still_said_where_the_answer_got_lost() {
    let read = |outcome: Value| serde_json::from_value::<RequestOutcomeReply>(outcome).map_err(|why| why.to_string());
    let done = |answer: Value| json!({ "state": "done", "answer": answer });
    let newer = done(json!({ "command": "later.foo", "reply": { "a": 1 } }));
    let passed_on = serde_json::to_value(read(newer).unwrap()).unwrap();
    assert_eq!(passed_on, done(json!({ "command": "later.foo" })));
    for known in CommandName::ALL {
        let mut passed_on = passed_on.clone();
        passed_on["answer"]["command"] = known.as_str().into();
        assert_eq!(read(passed_on.clone()).map(|outcome| serde_json::to_value(outcome).unwrap()), Ok(passed_on), "{known}");
    }
    assert!(read(done(json!({ "command": "tab.close", "reply": 1 }))).is_err(), "an answer that is there is read as what it is");
}

/// What the core sends, read and written again.
fn comes_back_as<T: Serialize + DeserializeOwned>(value: &Value) -> Result<(), String> {
    let read = serde_json::from_value::<T>(value.clone()).map_err(|why| why.to_string())?;
    let again = serde_json::to_value(read).unwrap();
    holds(again == *value, || format!("{value}\ncame back as\n{again}"))
}

/// A harness's own instructions have a mode and a place before there is a file.
#[test]
fn a_file_that_isnt_there_has_no_hash() {
    let row = json!({ "target": { "kind": "harness", "harness": "pi" }, "mode": "append", "path": "/example/pi.md", "text": "", "tokens": 0, "read_only": false, "warnings": [] });
    assert_eq!(comes_back_as::<InstructionRow>(&row), Ok(()));
    let mut empty = row.clone();
    empty["hash"] = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".into();
    assert_eq!(comes_back_as::<InstructionRow>(&empty), Ok(()));
}

/// A job can be nobody's on purpose. That isn't the same as not saying whose it is: then its folder decides.
#[test]
fn a_job_can_be_nobodys() {
    let nobody = json!({ "kind": "nobody" });
    assert_eq!(taken(json!({ "type": "job.set_owner", "job": "job_1", "owner": nobody })), Ok(()));
    assert_eq!(taken(json!({ "type": "job.create", "owner": nobody })), Ok(()));
    assert_eq!(taken(json!({ "type": "job.set_owner", "job": "job_1" })), Ok(()));
}

/// A note that no command can name is told beside the jobs, so that it can be opened and mended, and no job is made up for it.
#[test]
fn a_note_without_an_id_is_there_to_be_mended() {
    let broken = json!([
        { "note": "/example/jobs/nameless.md", "name": "nameless", "why": "id: missing (a short stable id, e.g. id: 7f3a2c)" },
        { "note": "/example/jobs/copy.md", "name": "Morning copy", "why": "id a1 is also used by morning.md: give this note its own id" },
    ]);
    let view = json!({ "jobs": [], "broken": broken, "paused": false, "unread": 0, "limits": {} });
    assert_eq!(comes_back_as::<JobsView>(&view), Ok(()));
    assert_eq!(comes_back_as::<JobListReply>(&json!({ "jobs": [], "broken": broken, "paused": false, "unread": 0 })), Ok(()));
    for command in [json!({ "type": "job.run", "job": "" }), json!({ "type": "job.stop", "which": { "job": "" } })] {
        assert!(taken(command.clone()).is_err(), "{command}");
    }
}

/// While a job runs again, its last report, what that one left open and when it ended are still there.
#[test]
fn a_run_that_goes_on_hides_nothing_of_the_last() {
    let last = json!({ "run": "run_1", "status": "needs_you", "started": 5, "ended": 9, "read": false, "headline": "Two are red", "needs_you": ["Which one first?"] });
    let current = json!({ "run": "run_2", "started": 20, "turns": 3, "progress": "step 2 of 3", "output": "Looking at the first", "agent": "agt_4" });
    let job = json!({ "job": "job_1", "name": "Morning", "schedule": "manual", "schedule_words": "Manual", "enabled": true, "paused": false, "queued": false, "unread": 1, "placement": "host", "last": last, "current": current });
    assert_eq!(comes_back_as::<JobsView>(&json!({ "jobs": [job], "broken": [], "paused": false, "unread": 1, "limits": {} })), Ok(()));
}

/// v1's Settings lists the setups. For each project it says which one it follows, whether later edits reach it, whether
/// its tools are as the setup has them now, and what bringing them there would change.
#[test]
fn who_follows_a_setup_is_said() {
    let setup = json!({ "template": "tpl_1", "rev": 3, "name": "Review", "harness": "pi", "model": "m", "choices": [{ "tool": "skill:review", "set": "on" }, { "tool": "mcp:db", "set": "off" }] });
    let follows = |project: &str, applied_rev: u32, more: Value| {
        let place = if project == "chats" { json!({ "chats": true }) } else { json!({ "project": project }) };
        let mut link = json!({ "place": place, "template": "tpl_1", "applied_rev": applied_rev, "applied": [], "blocked": [], "overridden": [], "changes": [] });
        link.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        link
    };
    let links = [
        follows("prj_1", 3, json!({ "applied": ["skill:review", "mcp:db"] })),
        // edited since, and one that it doesn't set any more
        follows("prj_2", 2, json!({ "applied": ["skill:review", "mcp:db"], "changes": [{ "tool": "mcp:db", "set": "off" }, { "tool": "skill:old", "set": "inherit" }] })),
        follows("chats", 1, json!({ "pinned_rev": 1, "applied": ["skill:review"] })),
        follows(
            "prj_4",
            3,
            json!({ "overridden": ["skill:review"], "blocked": ["mcp:db"], "changes": [{ "tool": "skill:review", "set": "on", "why_not": "This project chose otherwise." }, { "tool": "mcp:db", "set": "off", "why_not": "It isn't there." }] }),
        ),
    ];
    let view = |templates: Value, links: Value| json!({ "place": { "chats": true }, "harnesses": [], "tools": [], "managed_only": { "everywhere": false, "here": "inherit", "on": false }, "instruction_files": [], "templates": templates, "links": links });
    assert_eq!(comes_back_as::<ToolsView>(&view(json!([setup]), json!(links))), Ok(()));
    let mut unread = view(json!([]), json!([]));
    unread["templates_problem"] = json!("setup-templates.json can't be read.");
    assert_eq!(comes_back_as::<ToolsView>(&unread), Ok(()));
    let reply = json!({ "template": "tpl_1", "rev": 3, "links": links });
    assert_eq!(comes_back_as::<TemplateReply>(&reply), Ok(()));
}

/// Two rules for one part of a harness's setup are two, and one of them can be removed.
#[test]
fn a_rule_is_not_the_row_it_is_for() {
    let rule = |rule: &str| json!({ "rule": rule, "harness": "pi", "row": "pi-subagents", "pending": false, "status": [], "by": { "kind": "user_here" } });
    assert_eq!(comes_back_as::<AgentRuleListReply>(&json!({ "rules": [rule("rule_1"), rule("rule_2")] })), Ok(()));
    let set = json!({ "type": "agent.rule.set", "harness": "pi", "row": "pi-subagents", "min_version": "1.2" });
    assert_eq!(taken(set), Ok(()));
    for command in ["agent.rule.approve", "agent.rule.reject", "agent.rule.remove"] {
        let with = |rule: &str| taken(json!({ "type": command, "rule": rule }));
        assert_eq!(with("rule_1"), Ok(()), "{command}");
        assert!(with("pi-subagents").is_err(), "{command} by the row, of which there can be several");
    }
}

/// Of each account by itself: whether it is read just now, whether its limit is reached whatever the numbers are, and
/// how it is.
#[test]
fn each_account_says_how_it_is() {
    let row = |state: Value, more: Value| {
        let mut row = json!({ "harness": "claude", "state": state, "refreshing": false, "limit_reached": false });
        row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        row
    };
    let limit = json!([{ "name": "", "percent": 40.0, "minutes": 300 }, { "name": "", "resets": 9 }]);
    let rows = [
        row(json!({ "kind": "not_read" }), json!({ "refreshing": true })),
        row(json!({ "kind": "read" }), json!({ "at": 5, "limits": limit })),
        row(json!({ "kind": "read" }), json!({ "at": 5, "limits": limit, "limit_reached": true })),
        row(json!({ "kind": "signed_out" }), json!({})),
        row(json!({ "kind": "no_limits", "paid_by": "bedrock" }), json!({ "at": 5 })),
        row(json!({ "kind": "not_read" }), json!({ "problem": "It didn't answer." })),
    ];
    assert_eq!(comes_back_as::<UsageView>(&json!({ "rows": rows, "roles": [] })), Ok(()));
}

/// v1's window opens no shell and no page in a session whose chat or folder is gone.
#[test]
fn a_session_says_that_it_is_missing() {
    for missing in [true, false] {
        let row = json!({
            "session": "ses_1", "title": "One", "mark": "working", "unseen": false, "placement": "host", "missing": missing, "hidden": false, "tabs": [], "created": 1, "unsent_comments": 0, "project": "prj_1"
        });
        assert_eq!(comes_back_as::<SessionRow>(&row), Ok(()));
    }
}

/// v1's `status_rank` (`agent_status.odin:792`), strongest first: of a session's tabs and a project's sessions, that one is
/// drawn. An error that the user looked at is still one, and an error or a question can be unseen, so each row says both.
#[test]
fn the_mark_is_the_dot_that_v1_draws() {
    let ranked = ["waiting", "error", "unseen", "question", "working", "exited", "quiet"];
    assert_eq!(serde_json::to_value(Mark::ALL).unwrap(), json!(ranked));
    assert!(Mark::ALL.is_sorted(), "the strongest is the least");
    for (mark, unseen) in ranked.iter().flat_map(|mark| [(mark, true), (mark, false)]) {
        let row = |more: Value| {
            let mut row = json!({ "mark": mark, "unseen": unseen });
            row.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            row
        };
        let tab = row(json!({ "tab": "tab_1", "session": "ses_1", "title": "zsh", "placement": "host", "preview": false, "pinned": false, "shows": { "kind": "shell", "state": "running" } }));
        let session = row(json!({ "session": "ses_1", "title": "One", "placement": "host", "missing": false, "hidden": false, "tabs": ["tab_1"], "created": 1, "unsent_comments": 0 }));
        let project = row(json!({ "project": "prj_1", "name": "app", "folder": "/example/app", "repository": true, "missing": false, "temporary": false, "hidden": false }));
        let first = row(json!({ "title": "One", "at": 5, "session": "ses_1", "tab": "tab_1" }));
        assert_eq!(comes_back_as::<TabRow>(&tab), Ok(()));
        assert_eq!(comes_back_as::<SessionRow>(&session), Ok(()));
        assert_eq!(comes_back_as::<ProjectRow>(&project), Ok(()));
        assert_eq!(comes_back_as::<AttentionView>(&json!({ "rows": [first], "proposals": 0, "mail": 0 })), Ok(()));
    }
}

/// v1's plugin `examples/mods/blocked-permission-bell`, line by line, with the events there are now. It rings once for a tab
/// that has waited for the user for five minutes. `tab.status_changed` is `tab.changed`, its `reason` is `waits_for`, and
/// `ts_unix` is `at`. An event looks only at its own tab, and `core.tick`, which comes every 30 seconds, at all.
#[test]
fn a_plugin_rings_for_whoever_waits() {
    const PATIENCE: u64 = 300_000;
    let rings = |events: &[(u64, &Value)]| {
        let mut blocked = std::collections::BTreeMap::<String, (u64, String, bool)>::new();
        let mut rung = vec![];
        let mut ring = |tab: &str, (since, reason, done): &mut (u64, String, bool), now: u64| {
            if !*done && now - *since >= PATIENCE {
                *done = true;
                rung.push(format!("{tab} {} {}", if reason.is_empty() { "permission" } else { reason }, (now - *since) / 60_000));
            }
        };
        for (n, (at, what)) in events.iter().enumerate() {
            assert_eq!(comes_back_as::<Event>(&json!({ "place": { "epoch": "1", "seq": n + 1 }, "at": at, "what": what })), Ok(()));
            let tab = what["tab"].as_str().unwrap_or_default().to_owned();
            match what["event"].as_str().unwrap() {
                "tab.changed" if ["waiting", "question"].contains(&what["to"].as_str().unwrap()) => {
                    let one = blocked.entry(tab.clone()).or_insert((*at, String::new(), false));
                    if let Some(reason) = what["waits_for"].as_str() {
                        one.1 = reason.into();
                    }
                    ring(&tab, one, *at);
                }
                "tab.changed" | "tab.exited" => drop(blocked.remove(&tab)),
                "core.tick" => blocked.iter_mut().for_each(|(tab, one)| ring(tab, one, *at)),
                _ => {}
            }
        }
        rung
    };
    let tick = json!({ "event": "core.tick" });
    let shell = |tab: &str, from: &str, to: &str| json!({ "event": "tab.changed", "tab": tab, "session": "ses_1", "from": from, "to": to });
    let mut sign_in = shell("tab_1", "working", "waiting");
    sign_in["waits_for"] = json!("sign_in");
    assert_eq!(rings(&[(0, &sign_in), (299_999, &tick), (330_000, &tick), (360_000, &tick)]), ["tab_1 sign_in 5"]);
    let exited = json!({ "event": "tab.exited", "tab": "tab_1", "session": "ses_1", "outcome": { "result": "lost" } });
    for goes_on in [&shell("tab_1", "waiting", "working"), &shell("tab_1", "waiting", "quiet"), &shell("tab_1", "waiting", "unseen"), &exited] {
        assert_eq!(rings(&[(0, &sign_in), (30_000, goes_on), (400_000, &tick)]), [""; 0]);
    }

    // An agent that ends its turn with a question waits, whatever goes on behind it and whatever is told first.
    let of_agent = |mut event: Value| {
        event.as_object_mut().unwrap().extend(json!({ "agent": "agt_1", "harness": "pi" }).as_object().unwrap().clone());
        event
    };
    let mut asks = of_agent(shell("tab_2", "working", "question"));
    asks["waits_for"] = json!("question");
    let ended = of_agent(json!({ "event": "turn.finished", "how": "question", "tab": "tab_2" }));
    for state in ["idle", "waiting_on_background"] {
        let mut to = json!({ "state": state });
        if state != "idle" {
            to["what"] = json!(["task_1"]);
        }
        let agent = of_agent(json!({ "event": "agent.changed", "from": { "state": "working" }, "to": to, "tab": "tab_2" }));
        for order in [[&ended, &agent, &asks], [&agent, &ended, &asks], [&asks, &ended, &agent], [&ended, &asks, &agent]] {
            let told = order.map(|event| (0, event));
            assert_eq!(rings(&[&told[..], &[(300_000, &tick)]].concat()), ["tab_2 question 5"], "{order:?}");
        }
    }
    // One wait, from a permission to a question.
    let mut goes_over = asks.clone();
    goes_over["from"] = json!("waiting");
    let allow = of_agent(shell("tab_2", "working", "waiting"));
    assert_eq!(rings(&[(0, &allow), (200_000, &goes_over), (300_000, &tick), (600_000, &tick)]), ["tab_2 question 5"]);
    assert_eq!(rings(&[(0, &allow), (300_000, &tick)]), ["tab_2 permission 5"]);
    // Two at once: the first goes on before the next tick, and what the second does isn't about it.
    let first = [(0, &sign_in), (310_000, &asks)];
    assert_eq!(rings(&[&first[..], &[(320_000, &shell("tab_1", "waiting", "working")), (330_000, &tick), (610_000, &tick)]].concat()), ["tab_2 question 5"]);
    assert_eq!(rings(&[&first[..], &[(330_000, &tick), (610_000, &tick)]].concat()), ["tab_1 sign_in 5", "tab_2 question 5"]);
    // An agent without a tab has none that could wait.
    let nowhere = json!({ "event": "agent.changed", "agent": "agt_1", "harness": "pi", "from": { "state": "working" }, "to": { "state": "needs_user", "ask": "ask_1" } });
    assert_eq!(rings(&[(0, &nowhere), (300_000, &tick)]), [""; 0]);
}

/// In v1 the user has one rule for closing pi's tabs and another for those of all other agents.
#[test]
fn a_harness_can_have_a_closing_rule_of_its_own() {
    let rule = |value: Value| json!({ "name": "close_confirm", "value": value });
    let rules = json!([rule(json!({ "kind": "agent", "rule": "never" })), rule(json!({ "kind": "agent", "rule": "always", "harness": "pi" })), rule(json!({ "kind": "shell", "rule": "auto" }))]);
    assert_eq!(comes_back_as::<crate::settings::Settings>(&rules), Ok(()));
    let set = |value: Value| taken(json!({ "type": "setting.set", "setting": rule(value) }));
    assert_eq!(set(json!({ "kind": "agent", "rule": "always", "harness": "pi" })), Ok(()));
    assert!(set(json!({ "kind": "shell", "rule": "always", "harness": "pi" })).unwrap_err().contains("only the tab of an agent"));
}

/// An offer is known by what changed: it can be put off or taken up by itself, and is there also when no agent runs. What it
/// takes is up to each agent: after an update of Deckhand one of pi's tabs has to read its part again, and another to start
/// again.
#[test]
fn every_change_of_a_harness_is_an_offer_of_its_own() {
    let kinds = ["files", "version", "integration", "extensions", "tools"];
    let mut offers: Vec<_> = kinds.iter().map(|offer| json!({ "harness": "pi", "offer": offer, "later": *offer == "tools" })).collect();
    offers[0]["files"] = json!({ "count": 3, "names": ["~/.pi/agent/settings.json"] });
    offers[1]["version"] = json!("0.80.1");
    offers.push(json!({ "harness": "codex", "offer": "files", "later": false, "files": { "count": 1 } }));
    let update = json!({ "state": "up_to_date", "checks": true, "later": false, "signed": true });
    assert_eq!(comes_back_as::<StatusView>(&json!({ "version": "2.0.0", "holder": "connected", "update": update, "offers": offers })), Ok(()));

    let tab = |tab: &str, needs: Value| json!({ "tab": tab, "session": "ses_1", "title": "pi", "mark": "working", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": { "kind": "agent", "agent": "agt_1", "needs": needs, "banner": { "kind": "quota", "text": "Its limit is reached.", "until": 9 } } });
    for (offer, state) in kinds.iter().flat_map(|offer| ["open", "queued", "doing", "by_hand"].map(|state| (offer, state))) {
        // the same offer: the first tab takes it with a reload, the second with a restart
        for (name, restart) in [("tab_1", false), ("tab_2", true)] {
            assert_eq!(comes_back_as::<TabRow>(&tab(name, json!([{ "offer": offer, "restart": restart, "state": state }]))), Ok(()));
        }
    }
    let both = json!([{ "offer": "files", "restart": false, "state": "queued" }, { "offer": "version", "restart": true, "state": "open", "runs": "0.79.0" }]);
    assert_eq!(comes_back_as::<TabRow>(&tab("tab_1", both)), Ok(()));

    let changed = |command: &str| json!({ "type": command, "which": { "kind": "changed", "harness": "pi" } });
    for command in [json!({ "type": "agent.reload_later", "harness": "pi" }), changed("agent.restart"), changed("agent.reload")] {
        assert!(taken(command.clone()).is_err(), "{command} doesn't say which");
        for offer in kinds {
            let mut said = command.clone();
            let place = if said["which"].is_null() { &mut said } else { &mut said["which"] };
            place["offer"] = json!(offer);
            assert_eq!(taken(said.clone()), Ok(()), "{said}");
        }
    }
}

/// Two things that can be so at once have a place each: a screen shows both.
#[test]
fn one_problem_doesnt_hide_another() {
    let atlas = json!({ "name": "Atlas", "open": true, "mark": "quiet", "unread": 0, "proposals": [], "memory_indexing": false, "notes_problem": "a.md has no end.", "proposals_problem": "proposals.json can't be read." });
    assert_eq!(comes_back_as::<AtlasView>(&atlas), Ok(()));
    let update = json!({ "state": "failed", "checks": true, "later": false, "signed": true, "problem": "It couldn't be loaded.", "cannot": "This copy is in a folder that can't be written." });
    assert_eq!(comes_back_as::<StatusView>(&json!({ "version": "2.0.0", "holder": "connected", "update": update, "offers": [] })), Ok(()));
    for (truncated, chats_left_out) in [(true, false), (false, true), (true, true)] {
        assert_eq!(comes_back_as::<SqlReply>(&json!({ "columns": ["n"], "rows": [[3.0]], "truncated": truncated, "chats_left_out": chats_left_out })), Ok(()));
    }
    // what it changes, and what runs with a yes
    let proposal = json!({ "proposal": "prop_1", "kind": "customization", "summary": "Only for pi", "at": 5, "scope": { "all": true }, "target": "skills/review/SKILL.md", "command": "skill.scope" });
    assert_eq!(comes_back_as::<ProposalsReply>(&json!({ "proposals": [proposal] })), Ok(()));
    // the account that was chosen, and the one that was used last
    for choice in [json!({ "account": "work", "last_account": "private" }), json!({ "last_account": "private" }), json!({ "account": "work" })] {
        let mut row = json!({ "harness": "claude", "project": "prj_1" });
        row.as_object_mut().unwrap().extend(choice.as_object().unwrap().clone());
        assert_eq!(comes_back_as::<HarnessChoice>(&row), Ok(()));
    }
    let info = json!({ "conversation": "conv_claude:1", "harness": "claude", "title": "One", "folder": "/example/app", "text": "", "changed": 5, "used": 9 });
    assert_eq!(comes_back_as::<ConversationInfoReply>(&info), Ok(()));
}

/// The user sees who a text is from before they send or drop it, whoever that is.
#[test]
fn a_text_that_waits_says_who_it_is_from() {
    for from in [
        json!({ "kind": "user_here" }),
        json!({ "kind": "script" }),
        json!({ "kind": "plugin", "plugin": "bell" }),
        json!({ "kind": "agent", "agent": "agt_2", "role": "atlas" }),
        json!({ "kind": "core" }),
    ] {
        let shows = json!({ "kind": "agent", "agent": "agt_1", "held": [{ "text": "Go on", "at": 5, "from": from, "maybe_there": false }], "held_why": "working", "held_revision": 3 });
        let mut tab = json!({ "tab": "tab_1", "session": "ses_1", "title": "claude", "mark": "working", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": shows });
        assert_eq!(comes_back_as::<TabRow>(&tab), Ok(()));
        tab["shows"]["held"][0].as_object_mut().unwrap().remove("from");
        assert!(comes_back_as::<TabRow>(&tab).unwrap_err().contains("from"), "nobody says who it is from");
    }
}

/// A session of files goes with its last tab. That isn't the same as one that somebody closed.
#[test]
fn a_session_that_closed_says_whether_it_was_empty() {
    for emptied in [true, false] {
        let closed = json!({ "event": "session.closed", "session": "ses_1", "by": { "kind": "user_here" }, "emptied": emptied });
        assert_eq!(comes_back_as::<Event>(&json!({ "place": { "epoch": "1", "seq": 1 }, "at": 5, "what": closed })), Ok(()));
    }
}

/// The flags of a project are what the user changes there, so their own window has them. Nobody else gets more than how many.
#[test]
fn a_harness_s_flags_can_be_changed_where_they_are() {
    let choices = json!([{ "harness": "pi", "project": "prj_1", "flag_count": 2, "flags": "--verbose --offline" }, { "harness": "codex", "flag_count": 1 }]);
    let mut view = serde_json::to_value(SettingsView::sample(&mut Source::new(vec![]))).unwrap();
    view["choices"] = choices;
    assert_eq!(comes_back_as::<SettingsView>(&view), Ok(()));
}

proptest! {
    #[test]
    fn no_bytes_make_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
        let _ = read_client(&bytes);
        let _ = read_core(&bytes);
    }

    /// One byte of a real message changed: it is read as something, or refused, and nothing worse.
    #[test]
    fn a_damaged_message_is_read_or_refused(seed in proptest::collection::vec(any::<u8>(), 0..200), at in any::<prop::sample::Index>(), byte in any::<u8>()) {
        let mut bytes = write(&ClientMessage::sample(&mut Source::new(seed)));
        let at = at.index(bytes.len());
        bytes[at] = byte;
        if let Ok(message) = read_client(&bytes) {
            prop_assert_eq!(read_client(&write(&message)), Ok(message));
        }
    }
}

#[test]
fn app_calls_refuse_line_ends_even_outside_the_params() {
    for space in ["\r", "\n", " "] {
        for call in [format!(r#"{{"type":"app.call",{space}"tab":"tab_1","method":"go"}}"#), format!(r#"{{"type":"app.call","tab":"tab_1","method":"go","params":{{"a":{space}1}}}}"#)] {
            let request = format!(r#"{{"type":"command","id":"req_0000000000000003_0000000000000001_1","command":{call}}}"#);
            assert_eq!(read_command(call.as_bytes()).is_ok(), space == " ");
            assert_eq!(read_client(request.as_bytes()).is_ok(), space == " ");
        }
    }
}

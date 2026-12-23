//! What holds for every type of the wire, asked of each of them with made-up values.

use proptest::{prelude::*, test_runner::TestRunner};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::{
    command::{Command, CommandArgs, CommandName, EachCommand, each_command},
    error::ErrorCode,
    frame::{BadFrame, Frame},
    hello::{FirstMessage, read_hello},
    id::{HasIds, MachineId, addressed_to, told_by},
    json,
    limits::{CLIENT_JSON, CORE_JSON, FRAME_BYTES_MAX, HELLO_BYTES_MAX},
    message::{ClientMessage, CoreMessage, Final, read_client, read_core, write},
    sample::{Sample, Source},
};

const THERE: MachineId = MachineId([0x3f, 0x9a, 0x0c, 0x11, 0xd2, 0xe4, 0xb5, 0xa6]);

fn values<T: Sample + std::fmt::Debug>(cases: u32, check: impl Fn(T) -> Result<(), TestCaseError>) {
    let mut runner = TestRunner::new(ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() });
    let bytes = proptest::collection::vec(any::<u8>(), 0..400);
    runner.run(&bytes, |bytes| check(T::sample(&mut Source::new(bytes)))).unwrap_or_else(|why| panic!("{}: {why}", std::any::type_name::<T>()));
}

fn comes_back<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(value: &T) -> Result<(), TestCaseError> {
    let bytes = write(value);
    let read = json::read::<T>(&bytes, CORE_JSON).map_err(|why| TestCaseError::fail(format!("{why}: {}", String::from_utf8_lossy(&bytes))))?;
    prop_assert_eq!(&read, value);
    prop_assert_eq!(write(&read), bytes, "the same value, the same bytes");
    Ok(())
}

/// The ids in some JSON that say what they are of, and no machine: `tab_7`.
fn without_machine(json: &Value) -> Vec<String> {
    let bare = |text: &String| {
        let kinds = [
            "prj_", "ses_", "tab_", "pane_", "split_", "doc_", "com_", "ask_", "dl_", "ntc_", "trash_", "att_", "agt_", "task_", "mail_", "exec_", "chg_", "conv_", "run_", "note_", "grant_", "prop_",
            "rej_", "dock_", "recipe_", "tpl_", "adopt_", "dev_",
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
fn ids_are_all_seen<T: HasIds + Serialize + PartialEq + Clone + std::fmt::Debug>(mut value: T) -> Result<(), TestCaseError> {
    value.each_id(&mut |machine| *machine = None);
    let ours = value.clone();
    prop_assert!(told_by(THERE, &mut value).is_ok());
    let missed = without_machine(&serde_json::to_value(&value).unwrap());
    prop_assert!(missed.is_empty(), "each_id misses {missed:?} in {value:?}");
    prop_assert!(addressed_to(THERE, &mut value).is_ok());
    prop_assert_eq!(value, ours);
    Ok(())
}

struct Everything {
    commands: u32,
}
impl EachCommand for Everything {
    fn visit<C: CommandArgs>(&mut self) {
        self.commands += 1;
        values::<C>(24, |args| {
            comes_back(&args)?;
            ids_are_all_seen(args.clone())?;
            let command: Command = args.into();
            prop_assert_eq!(command.name(), C::NAME);
            let mut json = serde_json::to_value(&command).unwrap();
            prop_assert_eq!(&json["type"], C::NAME.as_str());
            comes_back(&command)?;
            json["no_such_field"] = 1.into();
            prop_assert!(serde_json::from_value::<Command>(json).is_err(), "{} takes a field it doesn't know", C::NAME);
            Ok(())
        });
        values::<C::Reply>(24, |reply| {
            comes_back(&reply)?;
            ids_are_all_seen(reply.clone())?;
            // the same, by the command's name alone
            let mut json = serde_json::to_value(&reply).unwrap();
            C::NAME.ids_in_reply(&mut json, &mut |machine| *machine = Some(THERE)).unwrap();
            prop_assert_eq!(without_machine(&json), Vec::<String>::new());
            prop_assert_eq!(Final::ok::<C>(&reply).read::<C>(), Ok(reply));
            Ok(())
        });
    }
}

#[test]
fn every_command_and_reply() {
    let mut all = Everything { commands: 0 };
    each_command(&mut all);
    assert_eq!(all.commands as usize, CommandName::ALL.len());
}

#[test]
fn every_message() {
    values::<ClientMessage>(4000, |message| {
        comes_back(&message)?;
        prop_assert_eq!(read_client(&write(&message)), Ok(message.clone()));
        ids_are_all_seen(message)
    });
    values::<CoreMessage>(4000, |message| {
        comes_back(&message)?;
        prop_assert_eq!(read_core(&write(&message)), Ok(message.clone()));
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

fn bad(text: &[u8]) -> (Option<String>, ErrorCode, String) {
    let bad = read_client(text).expect_err("refused");
    (bad.request.map(|id| id.to_string()), bad.refusal.code(), bad.refusal.message().into())
}

#[test]
fn a_bad_message_is_told_what_is_wrong() {
    let id = "req_00000000000000ff_3";
    let ask = |command: Value| bad(&write(&json!({ "type": "command", "id": id, "command": command })));
    let (request, code, _) = ask(json!({ "type": "tab.shut", "tab": "tab_1" }));
    assert_eq!((request.as_deref(), code), (Some(id), ErrorCode::UnknownCommand));
    let (request, code, why) = ask(json!({ "type": "tab.close", "tab": "ses_1" }));
    assert_eq!((request.as_deref(), code), (Some(id), ErrorCode::BadArguments));
    assert!(why.contains("tab.close") && why.contains("is a session, and a tab is wanted"), "{why}");
    assert!(ask(json!({ "type": "tab.close" })).2.contains("missing field `tab`"));
    assert!(ask(json!({ "type": "tab.close", "tab": "tab_1", "tab_id": 1 })).2.contains("unknown field `tab_id`"));
    assert_eq!(bad(b"{\"type\":\"state.subscribe\"}").1, ErrorCode::BadMessage);
    assert_eq!(bad(b"{\"type\":\"command\",\"type\":\"ping\"}").1, ErrorCode::BadMessage);
    assert_eq!(bad(b"not json").1, ErrorCode::BadMessage);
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
        let start = r#"{"type":"hello","protocol":{"speaks":2,"accepts":2},"client":{"kind":"app","token":"t"}}"#;
        read_hello(format!("{start}{}", " ".repeat(length as usize - start.len())).as_bytes())
    };
    assert!(matches!(hello(HELLO_BYTES_MAX), FirstMessage::Hello { .. }));
    assert!(matches!(hello(HELLO_BYTES_MAX + 1), FirstMessage::Refuse(refused) if refused.refusal.code() == ErrorCode::TooLarge));
}

#[test]
fn an_agents_command_is_never_read_as_the_users() {
    let id = "req_0000000000000001_1";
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
    for (what, message) in [
        ("rights on the user's own", json!({ "type": "command", "id": id, "rights": rights, "command": command })),
        ("no rights", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "command": command })),
        ("rights nobody knows", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "rights": rights_of("user", "workspace"), "command": command })),
        ("a capability nobody knows", json!({ "type": "agent_command", "id": id, "agent": "agt_1", "rights": rights_of("job", "root"), "command": command })),
    ] {
        assert!(read(message).is_err(), "{what}");
    }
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

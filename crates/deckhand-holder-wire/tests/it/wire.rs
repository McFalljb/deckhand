//! Every message both ways, what a hostile or a newer program can send, and two versions on one link.

use deckhand_holder_wire::frame::{Frame, TYPES, Type, data_max, measure};
use deckhand_holder_wire::launch::{Confinement, Kind, Launch, Role, SANDBOX_HELPER, Service, Size};
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::{ChildKey, Instance, Versions};
use proptest::prelude::*;

fn parsed(bytes: &[u8]) -> Frame<'_> {
    assert_eq!(measure(bytes), Ok(bytes.len()));
    Frame::parse(bytes, Type::of(bytes[4]).unwrap().brings_the_lock()).unwrap()
}

fn key() -> impl Strategy<Value = ChildKey> {
    prop_oneof![1..5_u64, Just(u64::MAX), 1..u64::MAX].prop_map(|k| ChildKey::new(k).unwrap())
}
fn offset() -> impl Strategy<Value = u64> {
    prop_oneof![0..100_u64, Just(OFFSET_MAX - PIECE_MAX as u64), 0..OFFSET_MAX / 2]
}
fn size() -> impl Strategy<Value = Size> {
    (1..=COLUMNS_MAX, 1..=ROWS_MAX, any::<u16>(), any::<u16>()).prop_map(|(columns, rows, width, height)| Size { columns, rows, width, height })
}
fn text() -> impl Strategy<Value = String> {
    "[^\0]{0,20}"
}
fn path() -> impl Strategy<Value = String> {
    "/[^\0]{0,20}"
}
fn launch() -> impl Strategy<Value = Launch> {
    let service = (path(), path(), "[^\0\n]{0,20}").prop_map(|(log, run_lock, spec)| Role::Service(Service { log, run_lock, spec }));
    let role = prop_oneof![size().prop_map(Role::Terminal), service, Just(Role::Stdio)];
    let env = prop::collection::vec("[A-Z]{1,5}=[^\0]{0,9}", 0..4);
    (path(), prop::collection::vec(text(), 0..4), env, prop_oneof![Just(String::new()), path()], text(), role).prop_map(|(program, rest, env, cwd, label, role)| Launch {
        argv: std::iter::once(program).chain(rest).collect(),
        env,
        cwd,
        label,
        role,
        confinement: Confinement,
    })
}
/// A child that can be.
fn record() -> impl Strategy<Value = (Kind, ChildRecord)> {
    let number = any::<Option<i32>>();
    let step = prop::sample::select(vec![Step::Prepare, Step::Log, Step::Lock, Step::Folder, Step::Program, Step::Time]);
    let process = prop_oneof![
        Just(Process::Starting),
        Just(Process::Running),
        (step, any::<i32>()).prop_map(|(step, errno)| Process::Failed { step, errno }),
        (number.clone(), number, offset()).prop_map(|(code, signal, out_end)| Process::Ended { code, signal, out_end }),
    ];
    let program = (2..=i32::MAX, any::<u64>(), any::<Option<(u64, u64)>>()).prop_map(|(pid, born, file)| Program { pid, born, file: file.map(|(device, inode)| File { device, inode }) });
    let state = prop::sample::select(vec![InputState::Open, InputState::Closed, InputState::Broken]);
    let kind = prop::sample::select(Kind::ALL.to_vec());
    (kind, text(), process, program, (state, offset(), offset()), offset(), offset(), any::<u64>(), size(), any::<bool>()).prop_map(
        |(kind, label, mut process, program, (state, a, b), mut output_base, mut told, age_ms, size, adopted)| {
            let mut input = Input { state, accepted: a.max(b), written: a.min(b) };
            match (&process, state) {
                (Process::Failed { .. } | Process::Ended { .. }, InputState::Open) => input.state = InputState::Broken,
                (_, InputState::Closed) => input.written = input.accepted,
                _ => {}
            }
            if kind == Kind::Service {
                (input, output_base, told) = (Input { state: InputState::Broken, accepted: 0, written: 0 }, 0, 0);
            }
            if let Process::Ended { out_end, .. } = &mut process {
                *out_end = if kind == Kind::Service { 0 } else { *out_end };
                (output_base, told) = (output_base.min(*out_end), told.min(*out_end));
            }
            let program = matches!(process, Process::Running | Process::Ended { .. }).then_some(program);
            (
                kind,
                ChildRecord {
                    label,
                    process,
                    program,
                    input,
                    output_base,
                    told,
                    errors_end: if kind == Kind::Stdio { told } else { 0 },
                    age_ms,
                    size: (kind == Kind::Terminal).then_some(size),
                    adopted,
                },
            )
        },
    )
}

/// What any `ToHolder` needs, owned, so that a message can borrow it.
#[derive(Debug, Clone)]
struct Parts {
    key: ChildKey,
    offset: u64,
    number: u64,
    bytes: Vec<u8>,
    secret: Option<[u8; 32]>,
    path: String,
    launch: Launch,
    size: Size,
    record: (Kind, ChildRecord),
}
fn parts() -> impl Strategy<Value = Parts> {
    let bytes = prop::collection::vec(any::<u8>(), 0..60);
    (key(), offset(), any::<u64>(), bytes, any::<Option<[u8; 32]>>(), path(), launch(), size(), record()).prop_map(|(key, offset, number, bytes, secret, path, launch, size, record)| Parts {
        key,
        offset,
        number,
        bytes,
        secret,
        path,
        launch,
        size,
        record,
    })
}
impl Parts {
    fn to_holder(&self) -> Vec<ToHolder<'_>> {
        let Self { key, offset, .. } = *self;
        let (newest, ask, piece) = (self.number as u32 | 1, self.number, Piece { offset, bytes: &self.bytes });
        let wire = Versions { oldest: 1 + (self.number >> 32) as u32 % newest, newest };
        vec![
            ToHolder::Hello { wire, secret: self.secret.as_ref() },
            ToHolder::Upgrade { wire, program: &self.path },
            ToHolder::Stored { mark: &self.bytes },
            ToHolder::Spawn { key, launch: self.launch.clone() },
            ToHolder::Confirm { key, offset },
            ToHolder::Input { key, piece },
            ToHolder::CloseInput { key, offset },
            ToHolder::InputIfIdle { key, ask, needs: Needs::InFront, text: &self.bytes },
            ToHolder::InputIfIdle { key, ask, needs: Needs::LineEditing, text: &self.bytes },
            ToHolder::Resize { key, size: self.size },
            ToHolder::Signal { key, signal: (self.number % 64 + 1) as u8, whom: Whom::Process },
            ToHolder::Signal { key, signal: 64, whom: Whom::Group },
            ToHolder::Release { key },
            ToHolder::Front { key, ask: self.number },
            ToHolder::Ping { ask: self.number },
            ToHolder::Supervise(Supervise::Watch { program: &self.path }),
            ToHolder::Supervise(Supervise::Status),
            ToHolder::Supervise(Supervise::UsePrevious),
            ToHolder::Goodbye(Leave::Stay),
            ToHolder::Goodbye(Leave::Successor),
            ToHolder::Goodbye(Leave::EndAll),
            ToHolder::KeepLock,
            ToHolder::Keep { sessions: true },
            ToHolder::Keep { sessions: false },
        ]
    }
    fn to_core(&self) -> Vec<ToCore<'_>> {
        let Self { key, offset, .. } = *self;
        let (wire, piece) = (self.number as u32 | 1, Piece { offset, bytes: &self.bytes });
        let mut said = vec![
            ToCore::Welcome { wire, instance: Instance([7; 16]), mark: &self.bytes },
            ToCore::Holder(HolderRecord { pid: 9, revision: wire, after: After::Crash, upgrade_failed: Some(self.path.clone()), keeps_sessions: false }),
            ToCore::Holder(HolderRecord { pid: 9, revision: wire, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }),
            ToCore::Listed,
            ToCore::Output { key, piece },
            ToCore::Errors { key, piece },
            ToCore::FrontIs { key, ask: self.number, front: Front { group: 3, own: true, same_program: true, line_editing: false } },
            ToCore::Pong { ask: self.number },
            ToCore::Supervision(Supervision { attached: true, failures: wire, gave_up: false, previous: true }),
            ToCore::Bye { secret: self.secret.as_ref() },
            ToCore::LockHeld,
        ];
        said.push(ToCore::Child { key, kind: self.record.0, record: self.record.1.clone() });
        said.extend([InputResult::Written, InputResult::Busy, InputResult::Gone].map(|result| ToCore::InputResult { key, ask: self.number, result }));
        said.extend(Code::all().map(|code| ToCore::Refused { key: (offset % 2 == 0).then_some(key), code, wire, text: &self.path }));
        said
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn every_message_is_read_as_it_was_written(parts in parts()) {
        let mut seen = std::collections::BTreeSet::new();
        for m in parts.to_holder() {
            let mut out = vec![];
            m.put(&mut out).unwrap();
            seen.insert(out[4]);
            let frame = parsed(&out);
            prop_assert_eq!(ToHolder::read(&frame), Ok(m));
            prop_assert!(ToCore::read(&frame).is_err(), "a core doesn't take it for a holder's");
        }
        for m in parts.to_core() {
            let mut out = vec![];
            m.put(&mut out).unwrap();
            seen.insert(out[4]);
            let frame = parsed(&out);
            prop_assert_eq!(ToCore::read(&frame), Ok(m));
            prop_assert!(ToHolder::read(&frame).is_err(), "a holder doesn't take it for a core's");
        }
        prop_assert_eq!(seen.len(), TYPES.len(), "a type no message has");
    }

    /// Whatever arrives: an answer or a refusal, never a panic. What is read can be written again as the same.
    #[test]
    fn hostile_frames_are_only_refused(t in any::<u8>(), key in prop_oneof![0..3_u64, any::<u64>()], number in prop_oneof![0..9_u64, any::<u64>()], data in prop::collection::vec(any::<u8>(), 0..80)) {
        let data = &data[..data.len().min(data_max(t))];
        let frame = Frame { number_of_type: t, key, number, data, descriptor: Type::of(t).is_some_and(Type::brings_the_lock) };
        let mut out = vec![];
        if let Ok(m) = ToHolder::read(&frame) {
            m.put(&mut out).unwrap();
            prop_assert_eq!(ToHolder::read(&parsed(&out)), Ok(m));
        }
        out.clear();
        if let Ok(m) = ToCore::read(&frame) {
            m.put(&mut out).unwrap();
            prop_assert_eq!(ToCore::read(&parsed(&out)), Ok(m));
        }
    }

    /// A launch and a record with any byte changed or cut off.
    #[test]
    fn a_damaged_launch_is_refused_or_still_one(launch in launch(), record in record(), at in any::<prop::sample::Index>(), byte in any::<u8>(), cut in any::<bool>()) {
        let key = ChildKey::new(1).unwrap();
        let (mut a, mut b) = (vec![], vec![]);
        ToHolder::Spawn { key, launch }.put(&mut a).unwrap();
        ToCore::Child { key, kind: record.0, record: record.1 }.put(&mut b).unwrap();
        for whole in [&a, &b] {
            let frame = parsed(whole);
            let mut data = frame.data.to_vec();
            let i = at.index(data.len());
            if cut { data.truncate(i) } else { data[i] = byte }
            let frame = Frame { data: &data, ..frame };
            if let Ok(ToHolder::Spawn { launch, .. }) = ToHolder::read(&frame) {
                prop_assert!(!cut && launch.check().is_ok());
            }
            prop_assert!(!cut || ToCore::read(&frame).is_err());
        }
    }
}

fn code(t: Type, key: u64, number: u64, data: &[u8]) -> Option<Code> {
    ToHolder::read(&Frame { number_of_type: t as u8, key, number, data, descriptor: false }).err().map(|fault| fault.0)
}

/// Every number at its bound, and one beyond.
#[test]
fn numbers_end_where_they_should() {
    let message = Some(Code::Message);
    for (t, data) in [(Type::Confirm, &b""[..]), (Type::CloseInput, b""), (Type::Input, b"")] {
        assert_eq!(code(t, 1, OFFSET_MAX, data), None, "{t:?}");
        assert_eq!(code(t, 1, OFFSET_MAX + 1, data), message, "{t:?}");
        assert_eq!(code(t, 0, 0, data), message, "{t:?} for no child");
    }
    assert_eq!(code(Type::Input, 1, OFFSET_MAX - 1, b"ab"), message, "it would end beyond");
    let versions = |oldest: u64, newest: u64| oldest << 32 | newest;
    for (oldest, newest, want) in [(1, 1, None), (2, 3, None), (1, u64::from(u32::MAX), None), (0, 0, message), (0, 1, message), (1, 0, message), (3, 2, message)] {
        assert_eq!(code(Type::Hello, 0, versions(oldest, newest), b""), want, "{oldest} to {newest}");
        assert_eq!(code(Type::Upgrade, 0, versions(oldest, newest), b"/new"), want, "{oldest} to {newest}");
    }
    assert_eq!(code(Type::InputIfIdle, 0, 0, b"\x01"), message, "for no shell");
    assert_eq!(code(Type::InputIfIdle, 1, u64::MAX, b"\x01"), None, "its number is no offset");
    assert_eq!(code(Type::InputIfIdle, 1, 0, b"\x03"), message, "on what condition?");
    assert_eq!(code(Type::Hello, 7, versions(1, 1), b""), message, "a HELLO about a child");
    for length in [1, 31, 33] {
        assert_eq!(code(Type::Hello, 0, versions(1, 1), &[0; 40][..length]), message, "a secret of {length} bytes");
    }
    for (signal, want) in [(0, message), (1, None), (SIGNAL_MAX, None), (SIGNAL_MAX + 1, message)] {
        assert_eq!(code(Type::Signal, 1, signal, &[2]), want, "signal {signal}");
    }
    assert_eq!(code(Type::Signal, 1, 9, &[3]), message, "for whom?");
    let size = |columns: u16, rows: u16| [columns, rows, 0, 0].map(u16::to_le_bytes).concat();
    for (sides, want) in [((1, 1), None), ((COLUMNS_MAX, ROWS_MAX), None), ((0, 1), message), ((1, 0), message), ((COLUMNS_MAX + 1, 1), message), ((1, ROWS_MAX + 1), message)] {
        assert_eq!(code(Type::Resize, 1, 0, &size(sides.0, sides.1)), want, "{sides:?}");
    }
    assert_eq!(code(Type::Upgrade, 0, versions(1, 1), b"relative"), message);
    assert_eq!(code(Type::Upgrade, 0, versions(1, 1), b"/with\0zero"), message);
    assert_eq!(code(Type::Release, 1, 0, b"x"), message, "bytes where none belong");
}

/// What this end may not send, it doesn't: nothing is appended.
#[test]
fn nothing_is_sent_that_would_be_refused() {
    let key = ChildKey::new(1).unwrap();
    let long = vec![0; DATA_MAX + 1];
    let mut out = vec![];
    for m in [
        ToHolder::Stored { mark: &long[..MARK_MAX + 1] },
        ToHolder::Input { key, piece: Piece { offset: 0, bytes: &long[..PIECE_MAX + 1] } },
        ToHolder::InputIfIdle { key, ask: 0, needs: Needs::InFront, text: &long[..DATA_MAX] },
        ToHolder::Confirm { key, offset: OFFSET_MAX + 1 },
        ToHolder::Resize { key, size: Size { columns: 0, rows: 1, width: 0, height: 0 } },
        ToHolder::Signal { key, signal: 0, whom: Whom::Group },
        ToHolder::Upgrade { wire: WIRE, program: "here" },
        ToHolder::Hello { wire: Versions { oldest: 2, newest: 1 }, secret: None },
    ] {
        assert!(m.put(&mut out).is_err(), "{m:?}");
    }
    assert!(ToCore::Output { key, piece: Piece { offset: 0, bytes: &long[..PIECE_MAX + 1] } }.put(&mut out).is_err());
    assert!(out.is_empty());
    // the most there is goes through
    ToHolder::InputIfIdle { key, ask: 0, needs: Needs::InFront, text: &long[..DATA_MAX - 1] }.put(&mut out).unwrap();
    // a refusal is always sent, its text cut between two characters
    let text = "é".repeat(TEXT_MAX);
    out.clear();
    ToCore::Refused { key: None, code: Code::Other(77), wire: 1, text: &text }.put(&mut out).unwrap();
    let Ok(ToCore::Refused { code, text: got, .. }) = ToCore::read(&parsed(&out)) else { panic!() };
    assert_eq!((code, got), (Code::Other(77), &text[..TEXT_MAX]));
}

fn spawn(kind: u64, launch: &str) -> Result<ToHolder<'_>, Fault> {
    ToHolder::read(&Frame { number_of_type: Type::Spawn as u8, key: 1, number: kind, data: launch.as_bytes(), descriptor: false })
}
const STDIO: &str = r#"{"argv":["/bin/cat"],"env":[],"cwd":"","label":"","confinement":{}}"#;

/// A program that would run without a limit the core believes it has is never started.
#[test]
fn an_unknown_kind_or_limit_is_refused_never_ignored() {
    assert!(spawn(3, STDIO).is_ok());
    for kind in [0, SANDBOX_HELPER, 5, 255, u64::MAX, (1 << 32) + 3] {
        assert_eq!(spawn(kind, STDIO).unwrap_err().0, Code::Kind, "kind {kind}");
        // whatever else it says: of such a kind nothing can be judged
        assert_eq!(spawn(kind, "{}").unwrap_err().0, Code::Kind, "kind {kind}");
    }
    for limit in [r#"{"network":"none"}"#, r#"{"network":null}"#, r#"{"":{}}"#] {
        assert_eq!(spawn(3, &STDIO.replace("{}", limit)).unwrap_err().0, Code::Confinement, "{limit}");
    }
    // left out or misspelled is not the same as "no limits"
    for left_out in ["", r#","confinment":{}"#, r#","confinement":null"#] {
        assert_eq!(spawn(3, &STDIO.replace(r#","confinement":{}"#, left_out)).unwrap_err().0, Code::Confinement, "{left_out}");
    }
    for other_type in ["[]", "0", "\"none\""] {
        assert_eq!(spawn(3, &STDIO.replace("{}", other_type)).unwrap_err().0, Code::Launch, "{other_type}");
    }
    let twice = STDIO.replace(r#""confinement":{}"#, r#""confinement":{"a":1},"confinement":{}"#);
    assert_eq!(spawn(3, &twice).unwrap_err().0, Code::Launch, "said twice");
}

#[test]
fn a_launch_that_makes_no_sense_is_refused() {
    let launch = |argv: &str, env: &str, cwd: &str| format!(r#"{{"argv":[{argv}],"env":[{env}],"cwd":"{cwd}","label":"","confinement":{{}}}}"#);
    assert!(spawn(3, &launch(r#""/bin/ls","""#, r#""A=""#, "/")).is_ok());
    for bad in [
        launch("", "", ""),
        launch(r#""ls""#, "", ""),
        launch(r#""/bin/ls","a\u0000b""#, "", ""),
        launch(r#""/bin/ls""#, r#""A""#, ""),
        launch(r#""/bin/ls""#, r#""=x""#, ""),
        launch(r#""/bin/ls""#, r#""A=\u0000""#, ""),
        launch(r#""/bin/ls""#, "", "here"),
    ] {
        assert_eq!(spawn(3, &bad).unwrap_err().0, Code::Launch, "{bad}");
    }
    assert_eq!(spawn(1, STDIO).unwrap_err().0, Code::Launch, "a terminal without a size");
    assert_eq!(spawn(2, STDIO).unwrap_err().0, Code::Launch, "a service without its files");
    // a hostile depth
    assert_eq!(spawn(3, &STDIO.replace("[]", &"[".repeat(500_000))).unwrap_err().0, Code::Launch);
}

/// A newer holder says more about a child than this core knows, and an older one less.
#[test]
fn records_of_newer_and_older_holders_are_read() {
    let child = |json: &str| match ToCore::read(&Frame { number_of_type: Type::Child as u8, key: 1, number: 3, data: json.as_bytes(), descriptor: false }) {
        Ok(ToCore::Child { record, .. }) => record,
        other => panic!("{other:?}"),
    };
    let old = r#"{"label":"a","process":"running","program":{"pid":7,"born":1},"input":{"state":"open","accepted":5,"written":3},"output_base":9,"age_ms":4}"#;
    let new = r#"{"label":"a","sandbox":{"id":7},"process":"running","program":{"pid":7,"born":1,"threads":3},"input":{"state":"open","accepted":5,"written":3,"read":1},"output_base":9,"age_ms":4,"memory":[1,2]}"#;
    let known = ChildRecord {
        label: "a".into(),
        process: Process::Running,
        program: Some(Program { pid: 7, born: 1, file: None }),
        input: Input { state: InputState::Open, accepted: 5, written: 3 },
        output_base: 9,
        told: 0,
        errors_end: 0,
        age_ms: 4,
        size: None,
        adopted: false,
    };
    assert_eq!((child(old), child(new)), (known.clone(), known));
    let ended = child(&old.replace(r#""running""#, r#"{"ended":{"out_end":12,"core_dumped":true}}"#).replace("open", "broken"));
    assert_eq!(ended.process, Process::Ended { code: None, signal: None, out_end: 12 });
    // the other way: an older holder is asked to start something by a newer core
    let newer = STDIO.replace(r#""label":"""#, r#""label":"","priority":5"#);
    assert_eq!(spawn(3, &newer), spawn(3, STDIO), "a field that limits nothing is ignored");
    assert_eq!(spawn(3, &newer.replace("{}", r#"{"files":"none"}"#)).unwrap_err().0, Code::Confinement);
}

#[test]
fn a_service_receipt_is_required_even_on_an_older_holder() {
    let files = r#""service":{"log":"/log","run_lock":"/lock","spec":"abc"}"#;
    let attempt = r#"{"directory":"/try","device":2,"inode":3,"attempt":4}"#;
    let message = |limit: &str| STDIO.replace(r#""confinement":{}"#, &format!(r#"{files},"confinement":{{{limit}}}"#));
    let receipt = format!(r#""service_receipt":{attempt}"#);
    let text = message(&receipt);
    assert!(spawn(2, &text.replace(&format!("{{{receipt}}}"), &format!("[{attempt}]"))).is_err());
    let launch = spawn(2, &text).unwrap();
    let mut bytes = Vec::new();
    launch.put(&mut bytes).unwrap();
    let data: serde_json::Value = serde_json::from_slice(parsed(&bytes).data).unwrap();
    // This is the old reader's gate: it refuses anything but an empty object here.
    assert!(!data["confinement"].as_object().unwrap().is_empty());
    assert_eq!(data["confinement"]["service_receipt"], serde_json::from_str::<serde_json::Value>(attempt).unwrap());
    for kind in [1, 3] {
        assert_eq!(spawn(kind, &text).unwrap_err().0, Code::Confinement);
    }
    for wrong in [
        format!(r#"{receipt},"new_limit":1"#),
        receipt.replace("/try", "relative"),
        receipt.replace("4}", "0}"),
        receipt.replace("4}", r#"4,"new":1}"#),
        receipt.replace(attempt, "null"),
        format!("{receipt},{receipt}"),
        receipt.replace(attempt, r#"["/try",2,3,4]"#),
    ] {
        assert_eq!(spawn(2, &message(&wrong)).unwrap_err().0, Code::Confinement);
    }
}

//! `schema/holder-v2.json`: the holder's language, byte by byte. A holder outlives updates of the app, so from the
//! first release on the frozen part of that file never changes, and the rest only grows.

use deckhand_holder_wire::frame::{Frame, TYPES, Type};
use deckhand_holder_wire::launch::{Attempt, Confinement, Kind, Launch, Role, SANDBOX_HELPER, Service, Size};
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::state::{Child, Owner, State, Watch};
use deckhand_holder_wire::{ChildKey, Instance, Moment, Versions, handoff};
use serde_json::{Value, json};

const FROZEN: [&str; 4] = ["Hello", "Welcome", "Refused", "Upgrade"];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// By hand, from the documentation of the header alone: what is frozen can't be changed in one place.
#[test]
fn the_frozen_bytes() {
    let to_holder = |m: ToHolder<'_>| {
        let mut out = vec![];
        m.put(&mut out).unwrap();
        out
    };
    let to_core = |m: ToCore<'_>| {
        let mut out = vec![];
        m.put(&mut out).unwrap();
        out
    };
    let wire = Versions { oldest: 2, newest: 3 };
    // length, type, key, number, data
    let hello = [&[17, 0, 0, 0, 1][..], &[0; 8], &[3, 0, 0, 0, 2, 0, 0, 0]].concat();
    assert_eq!(to_holder(ToHolder::Hello { wire, secret: None }), hello);
    let hello = [&[49, 0, 0, 0, 1][..], &[0; 8], &[3, 0, 0, 0, 2, 0, 0, 0], &[9; 32]].concat();
    assert_eq!(to_holder(ToHolder::Hello { wire, secret: Some(&[9; 32]) }), hello);
    let upgrade = [&[21, 0, 0, 0, 4][..], &[0; 8], &[3, 0, 0, 0, 2, 0, 0, 0], b"/new"].concat();
    assert_eq!(to_holder(ToHolder::Upgrade { wire, program: "/new" }), upgrade);
    let welcome = [&[37, 0, 0, 0, 2][..], &[0; 8], &[3, 0, 0, 0, 0, 0, 0, 0], &[7; 16], b"mark"].concat();
    assert_eq!(to_core(ToCore::Welcome { wire: 3, instance: Instance([7; 16]), mark: b"mark" }), welcome);
    // the code, then the newest version the holder speaks, then the text
    let refused = |key: u8, code: u8| [&[23, 0, 0, 0, 3, key][..], &[0; 7], &[code, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0], b"no"].concat();
    assert_eq!(to_core(ToCore::Refused { key: None, code: Code::Wire, wire: 3, text: "no" }), refused(0, 1));
    assert_eq!(to_core(ToCore::Refused { key: ChildKey::new(5), code: Code::Gap, wire: 3, text: "no" }), refused(5, 22));
}

/// Also when the wire's version has risen and the rest of the file is a new one.
#[test]
fn the_frozen_part_of_the_file_never_changes() {
    let file: Value = serde_json::from_str(include_str!("../../../../schema/holder-v2.json")).unwrap();
    assert_eq!(schema()["frozen"], file["frozen"]);
}

/// The file says what this code does. After a change that is allowed, take the text that the failure names.
#[test]
fn the_file_is_this_language() {
    let now = schema();
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../schema/holder-v2.json");
    let was: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    if now != was {
        let new = concat!(env!("CARGO_TARGET_TMPDIR"), "/holder-v2.json");
        std::fs::write(new, serde_json::to_string_pretty(&now).unwrap() + "\n").unwrap();
        panic!("schema/holder-v2.json isn't what the code does; compare it with {new}");
    }
}

/// What the file holds is read, by itself, as what it says. So a program of today understands the bytes of the file's
/// time.
#[test]
fn the_bytes_in_the_file_are_read() {
    let file: Value = serde_json::from_str(include_str!("../../../../schema/holder-v2.json")).unwrap();
    let mut read = 0;
    for m in file["frozen"]["messages"].as_array().unwrap().iter().chain(file["messages"].as_array().unwrap()) {
        let text = m["bytes"].as_str().unwrap();
        let bytes: Vec<u8> = (0..text.len()).step_by(2).map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap()).collect();
        let frame = Frame::parse(&bytes, Type::of(bytes[4]).unwrap().brings_the_lock()).unwrap();
        let says = match m["from"].as_str().unwrap() {
            "core" => says(&ToHolder::read(&frame).unwrap()),
            _ => format!("{:?}", ToCore::read(&frame).unwrap()),
        };
        assert_eq!(says, m["says"]);
        read += 1;
    }
    assert!(read > TYPES.len());
}

/// All that a message says. (A `Launch` doesn't print what is in it.)
fn says(message: &ToHolder<'_>) -> String {
    let ToHolder::Spawn { key, launch } = message else { return format!("{message:?}") };
    let Launch { argv, env, cwd, label, role, confinement } = launch;
    format!("Spawn {{ key: {key:?}, launch: Launch {{ argv: {argv:?}, env: {env:?}, cwd: {cwd:?}, label: {label:?}, role: {role:?}, confinement: {confinement:?} }} }}")
}

/// There can be secrets in a program's arguments and in its environment.
#[test]
fn a_launch_is_printed_without_what_is_in_it() {
    let launch = Launch {
        argv: vec!["/bin/pi".into(), concat!("--k", "ey=abc").into()],
        env: vec![concat!("TOK", "EN=def").into()],
        cwd: "/w".into(),
        label: "a".into(),
        role: Role::Stdio,
        confinement: Confinement,
    };
    let message = ToHolder::Spawn { key: ChildKey::new(5).unwrap(), launch };
    assert_eq!(format!("{message:?}"), "Spawn { key: ChildKey(5), launch: Launch(pi, with 1 arguments and 1 variables) }");
}

fn schema() -> Value {
    let types: Vec<_> = TYPES.iter().map(|(t, most)| json!({ "type": *t as u8, "name": format!("{t:?}"), "data_max": most, "brings_the_lock": t.brings_the_lock() })).collect();
    let (frozen_types, types) = types.into_iter().partition::<Vec<_>, _>(|t| FROZEN.contains(&t["name"].as_str().unwrap()));
    let (frozen, messages) = messages().into_iter().partition::<Vec<_>, _>(|m| FROZEN.iter().any(|f| m["says"].as_str().unwrap().starts_with(f)));
    json!({
        "about": "The language between the core and the session holder, protocol v2. crates/deckhand-holder-wire/tests/it/schema.rs compares it with the code. From the first release on, 'frozen' never changes, and the rest only grows: no number gets another meaning.",
        "frozen": {
            "header": "length u32 (of what follows it), type u8, child key u64 (0: none), number u64, data; little-endian",
            "types": frozen_types,
            "HELLO": "number: the newest version the core speaks (its lower u32) and the oldest (its upper one). data: nothing, or the 32 bytes of a successor's secret",
            "WELCOME": "number: the version both speak. data: the holder's instance (16 bytes), then the mark it was last told",
            "REFUSED": "key: the child, or 0 for the link. number: the code. data: the newest version the holder speaks (u32), then text for people",
            "UPGRADE": "number: as in HELLO. data: the path of the new program",
            "messages": frozen,
            "handoff": {
                "started as": handoff::Taker::Real { socket: 5, keeper: 77 }.arguments("RUN", "DATA"),
                "tried as": handoff::Taker::Dry { socket: 5 }.arguments("RUN", "DATA"),
                "take": hex(&handoff::TAKE), "go": hex(&handoff::GO),
                "give": hex(&handoff::Give { descriptors: 5, state: 300 }.to_bytes()),
                "done": hex(&handoff::Took::Done.to_bytes()),
                "dry": hex(&handoff::Took::Dry { revision: 7, wire: Versions { oldest: 1, newest: 1 } }.to_bytes()),
            },
        },
        "wire": { "oldest": WIRE.oldest, "newest": WIRE.newest },
        "types": types,
        "codes": Code::all().map(|c| json!({ "code": c.number(), "name": format!("{c:?}") })).collect::<Vec<_>>(),
        "kinds": Kind::ALL.iter().map(|k| json!({ "kind": *k as u8, "name": format!("{k:?}") })).chain([json!({ "kind": SANDBOX_HELPER, "name": "SandboxHelper", "reserved": true })]).collect::<Vec<_>>(),
        "limits": {
            "offset": OFFSET_MAX, "signal": SIGNAL_MAX, "columns": COLUMNS_MAX, "rows": ROWS_MAX, "text": TEXT_MAX, "path": PATH_BYTES_MAX, "label": LABEL_MAX,
            "terminals": TERMINALS_MAX, "services": SERVICES_MAX, "stdio": STDIO_MAX,
            "output_held": OUTPUT_HELD_MAX, "errors_held": ERRORS_HELD_MAX, "input_held": INPUT_HELD_MAX,
        },
        "messages": messages,
        "state": { "version": deckhand_holder_wire::state::VERSION, "bytes": state() },
    })
}

fn messages() -> Vec<Value> {
    let key = ChildKey::new(5).unwrap();
    let piece = Piece { offset: 258, bytes: b"text" };
    let size = Size { columns: 80, rows: 24, width: 640, height: 384 };
    let launch = |role| Launch { argv: vec!["/bin/sh".into(), "-l".into()], env: vec!["A=1".into()], cwd: "/tmp".into(), label: "a".into(), role, confinement: Confinement };
    let service = Service { log: "/run/a.log".into(), run_lock: "/run/a.lock".into(), spec: "1f".into() };
    let input = Input { state: InputState::Open, accepted: 9, written: 4 };
    let record = |process, program| ChildRecord { label: "a".into(), process, program, input, output_base: 3, told: 7, errors_end: 0, age_ms: 1000, size: None, adopted: true };
    let no_input = |state, record: ChildRecord| ChildRecord { input: Input { state, accepted: 0, written: 0 }, output_base: 0, told: 0, ..record };
    let on_a_terminal = |record: ChildRecord| ChildRecord { size: Some(size), ..record };
    let program = Some(Program { pid: 77, born: 12, file: Some(File { device: 2, inode: 34 }) });
    // Written in, and never `WIRE`: what is frozen stays as it is when that rises
    let wire = Versions { oldest: 1, newest: 1 };
    let to_holder = [
        ToHolder::Hello { wire, secret: None },
        ToHolder::Hello { wire, secret: Some(&[9; 32]) },
        ToHolder::Upgrade { wire, program: "/new" },
        ToHolder::Stored { mark: b"mark" },
        ToHolder::Spawn { key, launch: launch(Role::Terminal(size)) },
        ToHolder::Spawn { key, launch: launch(Role::Service(service.clone())) },
        ToHolder::Spawn { key, launch: launch(Role::ReceiptedService(service, Attempt { directory: "/run/try".into(), device: 2, inode: 3, attempt: 4 })) },
        ToHolder::Spawn { key, launch: launch(Role::Stdio) },
        ToHolder::Confirm { key, offset: 258 },
        ToHolder::Input { key, piece },
        ToHolder::CloseInput { key, offset: 262 },
        ToHolder::InputIfIdle { key, ask: 6, needs: Needs::InFront, text: b"text" },
        ToHolder::InputIfIdle { key, ask: 6, needs: Needs::LineEditing, text: b"text" },
        ToHolder::Resize { key, size },
        ToHolder::Signal { key, signal: 2, whom: Whom::Process },
        ToHolder::Signal { key, signal: 2, whom: Whom::Group },
        ToHolder::Release { key },
        ToHolder::Front { key, ask: 6 },
        ToHolder::Ping { ask: 6 },
        ToHolder::Supervise(Supervise::Watch { program: "/core" }),
        ToHolder::Supervise(Supervise::Status),
        ToHolder::Supervise(Supervise::UsePrevious),
        ToHolder::Goodbye(Leave::Stay),
        ToHolder::Goodbye(Leave::Successor),
        ToHolder::Goodbye(Leave::EndAll),
        ToHolder::KeepLock,
        ToHolder::Keep { sessions: true },
        ToHolder::Keep { sessions: false },
    ];
    let holder = |after, upgrade_failed, keeps_sessions| ToCore::Holder(HolderRecord { pid: 70, revision: 1, after, upgrade_failed, keeps_sessions });
    let to_core = [
        ToCore::Welcome { wire: 1, instance: Instance([7; 16]), mark: b"mark" },
        ToCore::Refused { key: None, code: Code::Wire, wire: 1, text: "no" },
        ToCore::Refused { key: Some(key), code: Code::Gap, wire: 1, text: "no" },
        holder(After::Nothing, None, true),
        holder(After::Crash, Some("why".into()), true),
        holder(After::Goodbye, None, false),
        ToCore::Child { key, kind: Kind::Terminal, record: on_a_terminal(no_input(InputState::Open, record(Process::Starting, None))) },
        ToCore::Child { key, kind: Kind::Terminal, record: on_a_terminal(record(Process::Running, program)) },
        ToCore::Child { key, kind: Kind::Service, record: no_input(InputState::Broken, record(Process::Failed { step: Step::Program, errno: 2 }, None)) },
        ToCore::Child {
            key,
            kind: Kind::Stdio,
            record: ChildRecord { input: Input { state: InputState::Broken, ..input }, ..record(Process::Ended { code: Some(1), signal: None, out_end: 8 }, program) },
        },
        ToCore::Listed,
        ToCore::Output { key, piece },
        ToCore::Errors { key, piece },
        ToCore::InputResult { key, ask: 6, result: InputResult::Written },
        ToCore::InputResult { key, ask: 6, result: InputResult::Busy },
        ToCore::InputResult { key, ask: 6, result: InputResult::Gone },
        ToCore::FrontIs { key, ask: 6, front: Front { group: 77, own: true, same_program: true, line_editing: true } },
        ToCore::Pong { ask: 6 },
        ToCore::Supervision(Supervision { attached: true, failures: 0, gave_up: false, previous: true }),
        ToCore::Bye { secret: None },
        ToCore::Bye { secret: Some(&[9; 32]) },
        ToCore::LockHeld,
    ];
    let one = |from: &str, says: String, put: &dyn Fn(&mut Vec<u8>)| {
        let mut out = vec![];
        put(&mut out);
        json!({ "from": from, "says": says, "bytes": hex(&out) })
    };
    let core = to_holder.iter().map(|m| one("core", says(m), &|out| m.put(out).unwrap()));
    core.chain(to_core.iter().map(|m| one("holder", format!("{m:?}"), &|out| m.put(out).unwrap()))).collect()
}

fn state() -> String {
    let key = ChildKey::new(5).unwrap();
    let state = State {
        instance: Instance([7; 16]),
        mark: b"mark".to_vec(),
        keeps_sessions: true, // (left out, as a holder of before writes it)
        run_dir: "/run".into(),
        data_dir: "/data".into(),
        socket: "/run/s".into(),
        successor: None,
        watch: Watch::default(),
        children: vec![Child {
            key,
            kind: Kind::Stdio,
            label: "a".into(),
            process: Process::Running,
            program: Some(Program { pid: 77, born: 12, file: Some(File { device: 2, inode: 34 }) }),
            launched: Moment(1),
            size: None,
            adopted: false,
            released: false,
            input: Input { state: InputState::Open, accepted: 9, written: 6 },
            closing: true,
            queued: b"abc".to_vec(),
            queued_if_idle: 0,
            output_base: 3,
            told: 5,
            output: b"out".to_vec(),
            errors_base: 0,
            errors: vec![],
        }],
    };
    hex(&state.write(&[Owner::Listener, Owner::HolderLock, Owner::Input(key), Owner::Output(key), Owner::Errors(key)]).unwrap())
}

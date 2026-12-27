//! The state a holder hands over: whole or not at all.

use deckhand_holder_wire::launch::{Kind, Size};
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::secret::Secret;
use deckhand_holder_wire::state::{Child, Owner, State, Watch};
use deckhand_holder_wire::{ChildKey, Instance, Moment};
use proptest::prelude::*;

fn key(n: u64) -> ChildKey {
    ChildKey::new(n).unwrap()
}
const ENDED: Process = Process::Ended { code: Some(3), signal: None, out_end: 0 };

fn child(n: u64, kind: Kind) -> Child {
    let state = if kind == Kind::Service { InputState::Broken } else { InputState::Open };
    Child {
        key: key(n),
        kind,
        label: format!("child {n}"),
        process: Process::Running,
        program: Some(Program { pid: 100 + n as i32, born: n, file: Some(File { device: 1 << 40, inode: n }) }),
        launched: Moment(n),
        size: (kind == Kind::Terminal).then_some(Size { columns: 80, rows: 24, width: 0, height: 0 }),
        adopted: false,
        released: false,
        input: Input { state, accepted: 0, written: 0 },
        closing: false,
        queued: vec![],
        queued_if_idle: 0,
        output_base: 0,
        told: 0,
        output: vec![],
        errors_base: 0,
        errors: vec![],
    }
}
fn state(children: Vec<Child>) -> State {
    State {
        instance: Instance([9; 16]),
        mark: b"epoch and revision".to_vec(),
        keeps_sessions: false,
        run_dir: "/run".into(),
        data_dir: "/data".into(),
        socket: "/run/h.sock".into(),
        successor: None,
        watch: Watch { program: "/bin/core".into(), failures: 2, gave_up: false, start_at: Some(Moment(5)), awaited_since: None },
        children,
    }
}
/// The descriptors such children have.
fn owners(children: &[Child]) -> Vec<Owner> {
    let of = |c: &Child| match (c.kind, c.released, &c.process) {
        (Kind::Terminal, false, Process::Running | Process::Ended { .. }) => vec![Owner::Terminal(c.key)],
        (Kind::Stdio, false, Process::Running | Process::Ended { .. }) => {
            let input = (c.input.state == InputState::Open).then_some(Owner::Input(c.key));
            [Owner::Output(c.key), Owner::Errors(c.key)].into_iter().chain(input).collect()
        }
        _ => vec![],
    };
    [Owner::Listener, Owner::HolderLock].into_iter().chain(children.iter().flat_map(of)).collect()
}
fn everything() -> (State, Vec<Owner>) {
    let mut children = vec![child(1, Kind::Terminal), child(2, Kind::Service), child(3, Kind::Stdio), child(4, Kind::Stdio), child(5, Kind::Stdio), child(6, Kind::Stdio)];
    (children[0].output_base, children[0].told, children[0].output) = (1 << 40, (1 << 40) + 4, b"the screen".to_vec());
    (children[0].queued, children[0].queued_if_idle) = (b"ls\n".to_vec(), 3);
    (children[2].input, children[2].closing) = (Input { state: InputState::Open, accepted: 10, written: 7 }, true);
    children[2].queued = b"abc".to_vec();
    (children[2].errors_base, children[2].errors) = (4, b"warning".to_vec());
    children[3].process = Process::Ended { code: None, signal: Some(9), out_end: 12 };
    (children[3].input.state, children[3].output_base, children[3].output) = (InputState::Broken, 5, b"half".to_vec());
    (children[4].process, children[4].program) = (Process::Failed { step: Step::Program, errno: 2 }, None);
    children[4].input.state = InputState::Closed;
    (children[5].released, children[5].input.state) = (true, InputState::Closed);
    let mut state = state(children);
    state.successor = Some((Secret::take(&mut [5; 32]), Moment(77)));
    let mut owners = owners(&state.children);
    owners.push(Owner::Lock);
    (state, owners)
}

#[test]
fn everything_but_the_links_comes_across() {
    let (state, owners) = everything();
    let bytes = state.write(&owners).unwrap();
    assert_eq!(State::read(&bytes, owners.len()), Ok((state, owners)));
}

/// The promise of the frozen header, and of `deny what you don't know`.
#[test]
fn a_malformed_state_is_refused_whole() {
    let (state, owners) = everything();
    let good = state.write(&owners).unwrap();
    let refused = |what: &str, bytes: &[u8], descriptors: usize| {
        assert!(State::read(bytes, descriptors).is_err(), "{what}");
    };
    for cut in 0..good.len() {
        refused("cut short", &good[..cut], owners.len());
    }
    refused("a byte too many", &[&good[..], b"x"].concat(), owners.len());
    refused("a descriptor too many", &good, owners.len() + 1);
    refused("a descriptor too few", &good, owners.len() - 1);
    refused("a newer version", &[&good[..4], &[2, 0, 0, 0], &good[8..]].concat(), owners.len());
    refused("v1's", &[b"DHST", &good[4..]].concat(), owners.len());
    refused("a head as long as the address space", &[&good[..8], &[255; 4], &good[12..]].concat(), owners.len());

    // the head, changed as text
    let length = u32::from_le_bytes(good[8..12].try_into().unwrap()) as usize;
    let (head, rest) = (str::from_utf8(&good[12..][..length]).unwrap(), &good[12 + length..]);
    let changed = |from: &str, to: &str| {
        assert!(head.contains(from), "{from} isn't in {head}");
        let head = head.replacen(from, to, 1);
        [&good[..8], &(head.len() as u32).to_le_bytes(), head.as_bytes(), rest].concat()
    };
    assert!(State::read(&changed("child 1", "child 7"), owners.len()).is_ok(), "the changes themselves are sound");
    for (from, to) in [
        (r#"{"instance""#, r#"{"new":1,"instance""#),
        (r#""adopted":false"#, r#""adopted":false,"confinement":{"network":"none"}"#),
        (r#""state":"open""#, r#""state":"open","read":2"#),
        (r#""state":"open""#, r#""state":"closing""#),
        (r#""kind":"stdio""#, r#""kind":"sandbox_helper""#),
        (r#""queued":3"#, r#""queued":18446744073709551615"#),
        (r#""queued":3"#, r#""queued":4"#),
        (r#""queued":3"#, r#""queued":-1"#),
        (r#""accepted":10"#, r#""accepted":11"#),
        (r#""key":3"#, r#""key":0"#),
        (r#""key":3"#, r#""key":1"#),
        (r#""pid":101"#, r#""pid":1"#),
        (r#""pid":101"#, r#""pid":-1"#),
        (r#"["listener",0]"#, r#"["listener",1]"#),
        (r#"["listener",0]"#, r#"["lock",0]"#),
        (r#"["holder_lock",0]"#, r#"["holder_lock",1]"#),
        (r#"["holder_lock",0]"#, r#"["listener",0]"#),
        (r#"["lock",0]"#, r#"["holder_lock",0]"#),
        (r#"["input",3]"#, r#"["output",3]"#),
        (r#"["input",3]"#, r#"["input",1]"#),
        (r#"["input",3]"#, r#"["input",6]"#),
        (r#"["input",3]"#, r#"["input",99]"#),
        (r#""run_dir":"/run""#, r#""run_dir":"run""#),
        (r#""instance":"09"#, r#""instance":"0"#),
        (r#""instance":"09"#, r#""instance":"+9"#),
        (r#""rows":24"#, r#""rows":0"#),
    ] {
        refused(&format!("{from} -> {to}"), &changed(from, to), owners.len());
    }
}

/// The first child has ended, and so much of its last output is kept.
fn ended_terminal(s: &mut State, output: usize) {
    let c = &mut s.children[0];
    (c.output, c.queued, c.queued_if_idle, c.input.state) = (vec![7; output], vec![], 0, InputState::Closed);
    c.process = Process::Ended { code: None, signal: None, out_end: c.output_base + output as u64 };
}

/// What a terminal still held at its end is kept beyond the bound for all others.
#[test]
fn a_terminals_last_output_may_be_a_little_more() {
    let (good, owners) = everything();
    let fits = |output, runs: bool| {
        let mut state = good.clone();
        ended_terminal(&mut state, output);
        if runs {
            state.children[0].process = Process::Running;
            state.children[0].input.state = InputState::Open;
        }
        state.write(&owners).is_ok_and(|bytes| State::read(&bytes, owners.len()) == Ok((state, owners.clone())))
    };
    let most = OUTPUT_HELD_MAX + TERMINAL_LAST_MAX;
    assert_eq!([fits(most, false), fits(most + 1, false)], [true, false]);
    assert_eq!([fits(OUTPUT_HELD_MAX, true), fits(OUTPUT_HELD_MAX + 1, true)], [true, false]);
}

/// What a state may not say, one thing at a time. Neither end lets it through.
#[test]
fn what_cannot_be_is_refused_by_both_ends() {
    type Spoil = fn(&mut State);
    let rows: [(&str, Spoil); 31] = [
        ("a child still starting", |s| s.children[0].process = Process::Starting),
        ("running without a process", |s| s.children[0].program = None),
        ("failed, and yet with a process", |s| s.children[4].program = Some(Program { pid: 9, born: 1, file: None })),
        ("a terminal without a size", |s| s.children[0].size = None),
        ("a service with a size", |s| s.children[1].size = s.children[0].size),
        ("a service with output", |s| s.children[1].output = b"x".to_vec()),
        ("a terminal with error output", |s| s.children[0].errors = b"x".to_vec()),
        ("a terminal with an error stream offset", |s| s.children[0].errors_base = 1),
        ("a released child with output", |s| s.children[5].output = b"x".to_vec()),
        ("a released child that has ended", |s| s.children[5].process = ENDED),
        ("more written than accepted", |s| s.children[2].input.written = 11),
        ("input lost", |s| s.children[2].queued.clear()),
        ("a terminal whose input is to end", |s| s.children[0].closing = true),
        ("an end that is asked for, and came", |s| s.children[4].closing = true),
        ("closed with input left", |s| s.children[2].input.state = InputState::Closed),
        ("an end before the output's", |s| s.children[3].process = Process::Ended { code: None, signal: None, out_end: 8 }),
        ("an offset that overflows", |s| s.children[0].output_base = u64::MAX),
        ("more said than there is", |s| s.children[0].told = s.children[0].output_base + 11),
        ("output that ends beyond any stream", |s| s.children[0].output_base = OFFSET_MAX - 9),
        ("error output that does", |s| s.children[2].errors_base = OFFSET_MAX - 6),
        ("input that does", |s| s.children[2].input = Input { state: InputState::Open, accepted: OFFSET_MAX + 3, written: OFFSET_MAX }),
        ("more text for an idle shell than waits", |s| s.children[0].queued_if_idle = 4),
        ("text for an idle shell, for an agent", |s| (s.children[2].queued_if_idle, s.children[2].input.accepted) = (1, 9)),
        ("too much output", |s| s.children[0].output = vec![0; OUTPUT_HELD_MAX + 1]),
        ("a terminal that has ended and wasn't read to its end", |s| {
            ended_terminal(s, 10);
            s.children[0].process = Process::Ended { code: None, signal: None, out_end: s.children[0].output_base + 11 };
        }),
        ("an end that was to come and never did", |s| {
            let child = s.children.iter_mut().find(|c| c.closing).unwrap();
            (child.input.accepted, child.queued) = (child.input.written, vec![]);
        }),
        ("too much error output", |s| s.children[2].errors = vec![0; ERRORS_HELD_MAX + 1]),
        ("a long mark", |s| s.mark = vec![0; MARK_MAX + 1]),
        ("a long label", |s| s.children[1].label = "x".repeat(LABEL_MAX + 1)),
        ("a child twice", |s| s.children[1].key = s.children[0].key),
        ("a core that isn't a path", |s| s.watch.program = "core".into()),
    ];
    let (good, owners) = everything();
    assert_eq!(good.check(&owners), Ok(()));
    for (what, spoil) in rows {
        let mut state = good.clone();
        spoil(&mut state);
        assert!(state.write(&owners).is_err(), "{what}");
    }
    let without = |gone: Owner| owners.iter().copied().filter(|o| *o != gone).collect::<Vec<_>>();
    for gone in [Owner::Listener, Owner::HolderLock, Owner::Terminal(key(1)), Owner::Input(key(3)), Owner::Output(key(4))] {
        assert!(good.check(&without(gone)).is_err(), "without {gone:?}");
    }
    assert_eq!(good.check(&without(Owner::Lock)), Ok(()));
}

/// Text for an idle shell moves no offset. Refused, it leaves no trace; taken, it can wait before the numbered input.
#[test]
fn text_for_an_idle_shell_and_numbered_input_wait_together() {
    let waits = |queued: &[u8], queued_if_idle, accepted, written| {
        let mut c = child(1, Kind::Terminal);
        (c.queued, c.queued_if_idle, c.input.accepted, c.input.written) = (queued.to_vec(), queued_if_idle, accepted, written);
        let state = state(vec![c]);
        let owners = owners(&state.children);
        state.write(&owners).is_ok_and(|bytes| State::read(&bytes, owners.len()) == Ok((state, owners)))
    };
    assert!(waits(b"four", 0, 4, 0), "INPUT_IF_IDLE was refused: these wait");
    assert!(!waits(b"four", 0, 7, 0), "it was refused, and counted all the same");
    assert!(waits(b"lsfour", 2, 4, 0), "it was taken, a part was written, and then more input came");
    assert!(!waits(b"lsfour", 0, 4, 0) && !waits(b"lsfour", 2, 6, 0));
    // and to the last byte that a stream can have
    let last = |output_base, output: &[u8]| {
        let mut c = child(1, Kind::Terminal);
        (c.output_base, c.output) = (output_base, output.to_vec());
        let state = state(vec![c]);
        state.write(&owners(&state.children)).is_ok()
    };
    assert!(last(OFFSET_MAX - 1, b"x") && last(OFFSET_MAX, b"") && !last(OFFSET_MAX, b"x"));
}

/// The bound on each kind, exactly.
#[test]
fn there_are_only_so_many_children_of_each_kind() {
    for (kind, most) in [(Kind::Terminal, TERMINALS_MAX), (Kind::Service, SERVICES_MAX), (Kind::Stdio, STDIO_MAX)] {
        let full = state((1..=most as u64).map(|n| child(n, kind)).collect());
        let descriptors = owners(&full.children);
        assert!(descriptors.len() <= DESCRIPTORS_MAX);
        let bytes = full.write(&descriptors).unwrap();
        assert_eq!(State::read(&bytes, descriptors.len()).unwrap().0, full);
        let over = state((0..=most as u64).map(|n| child(n + 1, kind)).collect());
        assert!(over.check(&owners(&over.children)).is_err(), "{} of {kind:?}", most + 1);
    }
}

fn any_child(n: u64) -> impl Strategy<Value = Child> {
    let bytes = || prop::collection::vec(any::<u8>(), 0..40);
    let kind = prop::sample::select(Kind::ALL.to_vec());
    (kind, 0..5, bytes(), bytes(), bytes(), 0..1_u64 << 40, "\\PC{0,20}", 0..30_u64).prop_map(move |(kind, life, queued, output, errors, base, label, late)| {
        let mut c = child(n, kind);
        c.label = label;
        c.launched = Moment(base);
        if kind == Kind::Service {
            return c;
        }
        c.output_base = base;
        if kind == Kind::Stdio {
            c.errors_base = base / 2;
        }
        c.input = Input { state: InputState::Open, accepted: base + queued.len() as u64, written: base };
        match life {
            0 => {
                (c.released, c.input) = (true, Input { state: InputState::Closed, accepted: base, written: base });
                return c;
            }
            1 => {
                c.process = Process::Ended { code: Some(0), signal: None, out_end: base + output.len() as u64 + if kind == Kind::Stdio { late } else { 0 } };
                c.input.state = InputState::Broken;
            }
            2 => c.queued = queued,
            _ => {
                c.queued = queued;
                c.closing = kind == Kind::Stdio && !c.queued.is_empty();
            }
        }
        c.output = output;
        c.told = base + c.output.len() as u64 / 2;
        match kind {
            Kind::Stdio => c.errors = errors,
            // some of what waits is text for an idle shell
            _ => {
                c.queued_if_idle = c.queued.len().min(late as usize);
                c.input.accepted -= c.queued_if_idle as u64;
            }
        }
        c
    })
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn any_state_comes_across(children in (any_child(1), any_child(2), any_child(3)), secret in any::<Option<[u8; 32]>>(), mark in prop::collection::vec(any::<u8>(), 0..=MARK_MAX)) {
        let mut state = state(vec![children.0, children.1, children.2]);
        state.mark = mark;
        state.successor = secret.map(|mut s| (Secret::take(&mut s), Moment(1)));
        let owners = owners(&state.children);
        let bytes = state.write(&owners).unwrap();
        prop_assert_eq!(State::read(&bytes, owners.len()), Ok((state, owners)));
    }

    /// Any damage: refused, or another state in which everything still holds. Never a panic.
    #[test]
    fn a_damaged_state_is_refused_or_sound(changes in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..4)) {
        let (state, owners) = everything();
        let mut bytes = state.write(&owners).unwrap();
        for (at, byte) in changes {
            let at = at.index(bytes.len());
            bytes[at] = byte;
        }
        if let Ok((state, owners)) = State::read(&bytes, owners.len()) {
            prop_assert_eq!(state.check(&owners), Ok(()));
            prop_assert_eq!(state.write(&owners).unwrap(), bytes);
        }
    }
}

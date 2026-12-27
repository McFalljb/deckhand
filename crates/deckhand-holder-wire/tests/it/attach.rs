//! The first moments of a link: who is welcome, which version is spoken, and that neither end can be held up.

use std::time::Duration;

use deckhand_holder_wire::attach::*;
use deckhand_holder_wire::frame::{Frame, Type};
use deckhand_holder_wire::handoff::may_take_over;
use deckhand_holder_wire::launch::{Kind, Size};
use deckhand_holder_wire::limits::*;
use deckhand_holder_wire::message::{Code, Piece, ToCore};
use deckhand_holder_wire::record::*;
use deckhand_holder_wire::secret::Secret;
use deckhand_holder_wire::{ChildKey, Instance, Moment, Versions};

const fn speaks(oldest: u32, newest: u32) -> Versions {
    Versions { oldest, newest }
}
const START: Moment = Moment(1_000);

fn welcome(wire: u32) -> ToCore<'static> {
    ToCore::Welcome { wire, instance: Instance([1; 16]), mark: b"mark" }
}
fn holder() -> HolderRecord {
    HolderRecord { pid: 2, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }
}
fn child(key: u64, kind: Kind) -> ToCore<'static> {
    let input = Input { state: if kind == Kind::Service { InputState::Broken } else { InputState::Open }, accepted: 0, written: 0 };
    let size = (kind == Kind::Terminal).then_some(Size { columns: 80, rows: 24, width: 0, height: 0 });
    let program = Some(Program { pid: 7, born: 1, file: None });
    let record = ChildRecord { label: String::new(), process: Process::Running, program, input, output_base: 0, told: 0, errors_end: 0, age_ms: 0, size, adopted: false };
    ToCore::Child { key: ChildKey::new(key).unwrap(), kind, record }
}

#[test]
fn hello_answer_table() {
    let ours = speaks(2, 4);
    let secret = Secret::take(&mut [7; 32]);
    let (right, wrong) = (Some(secret.bytes()), Some(&[8; 32]));
    let rows = [
        // the lower of the two newest
        (speaks(1, 4), None, None, Ok(4)),
        (speaks(1, 3), None, None, Ok(3)),
        (speaks(2, 2), None, None, Ok(2)),
        (speaks(3, 9), None, None, Ok(4)),
        (speaks(1, 1), None, None, Err(Code::Wire)),
        // too new for this holder, which only an UPGRADE can change, and only on a link that is welcome
        (speaks(5, 9), None, None, Ok(4)),
        // a successor is awaited: only the one with the secret
        (speaks(1, 4), None, Some(&secret), Err(Code::Reserved)),
        (speaks(1, 4), wrong, Some(&secret), Err(Code::Reserved)),
        (speaks(1, 4), right, Some(&secret), Ok(4)),
        (speaks(1, 1), right, Some(&secret), Err(Code::Wire)),
        // none is: a secret changes nothing
        (speaks(1, 4), right, None, Ok(4)),
        (speaks(1, 4), wrong, None, Ok(4)),
    ];
    for (i, (core, brought, reserved, want)) in rows.into_iter().enumerate() {
        assert_eq!(answer_hello(ours, core, brought, reserved), want, "row {i}");
    }
}

/// Every pair of programs up to version 4: they speak the lower version, and both find the same one, or the one
/// that is too new for the other says so.
#[test]
fn two_versions_speak_the_lower_one() {
    let all = (1..=4).flat_map(|newest| (1..=newest).map(move |oldest| speaks(oldest, newest)));
    let (mut agreed, mut core_too_old, mut holder_too_old) = (0, 0, 0);
    for core in all.clone() {
        for holder in all.clone() {
            // an UPGRADE to such a holder is granted just when the core could attach to it afterwards
            assert_eq!(may_take_over(2, holder, 1, core).is_ok(), attaches(core, holder), "{core:?} to {holder:?}");
            let Ok(wire) = answer_hello(holder, core, None, None) else {
                assert!(core.newest < holder.oldest);
                core_too_old += 1;
                continue;
            };
            assert_eq!(wire, core.newest.min(holder.newest));
            match Attaching::new(core, START).take(welcome(wire), START) {
                Ok(None) => {
                    assert!(core.oldest <= wire && holder.oldest <= wire);
                    agreed += 1;
                }
                // it may still ask that holder to upgrade
                Err(AttachError::TooOld { wire: said }) => {
                    assert!(said == wire && holder.newest < core.oldest);
                    holder_too_old += 1;
                }
                other => panic!("{other:?}"),
            }
        }
    }
    assert!(agreed > 0 && core_too_old > 0 && holder_too_old > 0);
}

/// Whether they find a version that both speak.
fn attaches(core: Versions, holder: Versions) -> bool {
    answer_hello(holder, core, None, None).is_ok_and(|wire| Attaching::new(core, START).take(welcome(wire), START) == Ok(None))
}

/// What a holder says of a child is believed only if it can be true, at either end.
#[test]
fn a_child_whose_numbers_cannot_be_is_refused() {
    let key = ChildKey::new(1).unwrap();
    let program = Some(Program { pid: 7, born: 1, file: None });
    let ended = |out_end| Process::Ended { code: None, signal: None, out_end };
    let record = |accepted, written, output_base, process: &Process| {
        let state = if *process == Process::Running { InputState::Open } else { InputState::Broken };
        ChildRecord { label: String::new(), process: process.clone(), program, input: Input { state, accepted, written }, output_base, told: 0, errors_end: 0, age_ms: 0, size: None, adopted: false }
    };
    let with = |state, record: ChildRecord| ChildRecord { input: Input { state, ..record.input }, ..record };
    let size = Some(Size { columns: 80, rows: 24, width: 0, height: 0 });
    let failed = Process::Failed { step: Step::Program, errno: 2 };
    let beyond = OFFSET_MAX + 1;
    for (kind, record, sound) in [
        (Kind::Stdio, record(OFFSET_MAX, OFFSET_MAX, OFFSET_MAX, &ended(OFFSET_MAX)), true),
        (Kind::Stdio, record(5, 4, 9, &ended(9)), true),
        (Kind::Stdio, ChildRecord { told: 9, ..record(5, 4, 0, &ended(9)) }, true),
        (Kind::Stdio, ChildRecord { told: 10, ..record(5, 4, 0, &ended(9)) }, false),
        (Kind::Stdio, ChildRecord { told: OFFSET_MAX, ..record(5, 4, 0, &Process::Running) }, true),
        (Kind::Stdio, ChildRecord { told: beyond, ..record(5, 4, 0, &Process::Running) }, false),
        (Kind::Service, ChildRecord { told: 1, ..with(InputState::Broken, record(0, 0, 0, &Process::Running)) }, false),
        (Kind::Stdio, record(9, 4, 0, &Process::Running), true),
        (Kind::Stdio, with(InputState::Closed, record(9, 9, 0, &Process::Running)), true),
        (Kind::Stdio, with(InputState::Closed, record(9, 4, 0, &Process::Running)), false),
        (Kind::Stdio, with(InputState::Open, record(9, 4, 0, &ended(0))), false),
        (Kind::Stdio, ChildRecord { program: None, ..record(9, 4, 0, &failed) }, true),
        (Kind::Stdio, with(InputState::Open, ChildRecord { program: None, ..record(9, 4, 0, &failed) }), false),
        (Kind::Stdio, record(0, 0, 0, &failed), false),
        (Kind::Stdio, with(InputState::Open, ChildRecord { program: None, ..record(9, 0, 0, &Process::Starting) }), true),
        (Kind::Stdio, record(0, 0, 0, &Process::Starting), false),
        (Kind::Stdio, ChildRecord { program: None, ..record(0, 0, 0, &Process::Running) }, false),
        (Kind::Stdio, ChildRecord { program: Some(Program { pid: 1, born: 1, file: None }), ..record(0, 0, 0, &Process::Running) }, false),
        (Kind::Stdio, ChildRecord { size, ..record(0, 0, 0, &Process::Running) }, false),
        (Kind::Stdio, ChildRecord { label: "x".repeat(LABEL_MAX + 1), ..record(0, 0, 0, &Process::Running) }, false),
        (Kind::Terminal, ChildRecord { size, ..record(9, 4, 0, &Process::Running) }, true),
        (Kind::Terminal, record(9, 4, 0, &Process::Running), false),
        (Kind::Service, with(InputState::Broken, record(0, 0, 0, &Process::Running)), true),
        (Kind::Service, record(0, 0, 0, &Process::Running), false),
        (Kind::Service, ChildRecord { program: None, ..record(9, 4, 0, &failed) }, false),
        (Kind::Service, record(0, 0, 0, &ended(5)), false),
        (Kind::Stdio, record(beyond, 0, 0, &Process::Running), false),
        (Kind::Stdio, record(beyond, beyond, 0, &Process::Running), false),
        (Kind::Stdio, record(4, 5, 0, &Process::Running), false),
        (Kind::Stdio, record(0, 0, beyond, &Process::Running), false),
        (Kind::Stdio, record(0, 0, 0, &ended(beyond)), false),
        (Kind::Stdio, record(0, 0, 9, &ended(8)), false),
        (Kind::Terminal, ChildRecord { size: Some(Size { columns: 80, rows: 0, width: 0, height: 0 }), ..record(0, 0, 0, &Process::Running) }, false),
    ] {
        let (json, mut sent) = (serde_json::to_vec(&record).unwrap(), vec![]);
        let read = ToCore::read(&Frame { number_of_type: Type::Child as u8, key: 1, number: kind as u64, data: &json, descriptor: false });
        assert_eq!(read.is_ok(), sound, "{record:?}");
        let put = ToCore::Child { key, kind, record: record.clone() }.put(&mut sent);
        assert_eq!((put.is_ok(), sent.is_empty()), (sound, !sound), "{record:?}");
    }
}

#[test]
fn a_core_that_attaches_is_told_everything_once() {
    let mut a = Attaching::new(WIRE, START);
    for m in [welcome(1), ToCore::Holder(holder()), child(5, Kind::Stdio), child(3, Kind::Terminal), ToCore::LockHeld] {
        assert_eq!(a.take(m, START), Ok(None));
    }
    let all = a.take(ToCore::Listed, START).unwrap().unwrap();
    assert_eq!((all.wire, all.instance, &all.mark[..], all.holder, all.lock), (1, Instance([1; 16]), &b"mark"[..], holder(), true));
    assert_eq!(all.children.iter().map(|c| (c.0.get(), c.1)).collect::<Vec<_>>(), [(5, Kind::Stdio), (3, Kind::Terminal)]);
}

#[test]
fn a_message_out_of_its_turn_ends_the_link() {
    let refused = || ToCore::Refused { key: None, code: Code::Reserved, wire: 1, text: "later" };
    let piece = Piece { offset: 0, bytes: b"x" };
    let key = ChildKey::new(5).unwrap();
    let before: [&[ToCore]; 9] = [
        &[ToCore::Listed],
        &[child(5, Kind::Stdio)],
        &[ToCore::Output { key, piece }],
        &[welcome(1), welcome(1)],
        &[welcome(1), ToCore::Listed],
        &[welcome(1), ToCore::Output { key, piece }],
        &[welcome(1), ToCore::Holder(holder()), ToCore::Holder(holder())],
        &[welcome(1), child(5, Kind::Stdio), child(5, Kind::Service)],
        &[welcome(WIRE.newest + 1)],
    ];
    for said in before {
        let mut a = Attaching::new(WIRE, START);
        let last = said.iter().map(|m| a.take(m.clone(), START)).last().unwrap();
        assert!(matches!(last, Err(AttachError::Nonsense(_))), "{said:?}: {last:?}");
    }
    let said = Attaching::new(WIRE, START).take(refused(), START);
    assert_eq!(said, Err(AttachError::Refused { code: Code::Reserved, wire: 1, text: "later".into() }));
}

/// A holder that hangs, or that names children for ever, doesn't stop the core.
#[test]
fn a_core_waits_only_so_long() {
    let mut a = Attaching::new(WIRE, START);
    let first = a.deadline();
    assert_eq!(first, START.after(WELCOME_WAIT));
    let just_before = Moment(first.0 - 1);
    assert_eq!((a.wait(just_before), a.wait(first)), (Ok(()), Err(AttachError::Late)));
    assert_eq!(a.take(welcome(1), just_before), Ok(None));
    let last = a.deadline();
    assert_eq!(last, just_before.after(LIST_WAIT));
    // each new child comes in time, and still the end doesn't move
    let mut now = just_before;
    let mut named = 0;
    let end = loop {
        named += 1;
        now = now.after(Duration::from_millis(5));
        if let Err(e) = a.take(child(named, Kind::Stdio), now) {
            break e;
        }
    };
    assert_eq!(end, AttachError::Nonsense("more children than a holder has"));
    assert_eq!(named as usize, STDIO_MAX + 1);
    assert_eq!(a.take(child(1 << 40, Kind::Terminal), last), Err(AttachError::Late));
}

/// Somebody who never stops writing on an older link.
#[test]
fn hello_reads_only_so_much_and_so_long_from_an_older_link() {
    let mut drain = Drain::new(START);
    let mut bytes = 0;
    while drain.room(START, 65_536) > 0 {
        let n = drain.room(START, 65_536).min(1000);
        drain.took(n);
        bytes += n;
    }
    assert_eq!(bytes, DRAIN_BYTES_MAX);

    let mut drain = Drain::new(START);
    let end = START.after(DRAIN_WAIT);
    drain.took(1);
    assert_eq!(drain.room(Moment(end.0 - 1), 10), 10);
    assert_eq!(drain.room(end, 10), 0, "slow words count too");
}

#[test]
fn holder_start_table() {
    assert_eq!(holder_start(false), HolderStart::Launch);
    // one runs: never a second one
    assert_eq!(holder_start(true), HolderStart::Away);
}

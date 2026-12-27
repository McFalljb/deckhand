//! R3 proofs: one connection generation (`ConnGen`), frozen mirror on disconnect, `Unknown` in-flight resume,
//! contiguous `received` serials, `view_rev` barrier (same-link & cross-link rollback), view bounds & 30 s full retry,
//! `told_by` foreign-machine refusal, and terminal input/output sequence resume.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::{Caller, Placement},
    command::desk::{Done, RequestOutcome, SettingSet},
    error::ErrorCode,
    hello::{Again, CoreInfo, Welcome},
    id::{ClientId, MachineId, ProjectId, RequestId, SessionId, StoreEpoch},
    limits::VIEWS_BYTES_MAX,
    message::{ClientMessage, CoreMessage, Final, Finally, Finished, Pending, ResultMessage, Said, WithReply},
    number::{Count, Serial},
    settings::Setting,
    table::Table,
    text::Wall,
    version::PROTOCOL,
    view::{MachineState, Mark, ProjectRow, SessionRow, ViewDelta, ViewFull, ViewRev, Views},
};
use proptest::prelude::*;

use super::{TwoCores, confirm_ok, line};
use crate::machines::{
    ConnGen, FULL_RETRY_WAIT, FlightState, GateAction, InputStream, MIRROR_DELTA_BUDGET_MAX, OutputStream, OutputTake, RequestResume, ResumeEvent, ViewGate, current_gen, dispatch_on_link,
    is_current_gen, link_state, on_core_message, on_disconnect, views_of,
};

fn count(n: u64) -> Count {
    Count::new(n).unwrap()
}

fn rev(epoch: u64, r: u64) -> ViewRev {
    ViewRev { epoch: Serial::new(epoch).unwrap(), rev: count(r) }
}

fn req(epoch: u64, seq: u64) -> RequestId {
    RequestId { epoch: StoreEpoch(epoch), client: 7, seq: seq.into() }
}

fn ok_final() -> Final {
    Final::Ok(WithReply { reply: deckhand_protocol::json::Typed::of(&Done {}) })
}

fn session_views(machine: Option<MachineId>, id: u64, title: &str) -> Views {
    let mut sid = SessionId::here(id);
    sid.machine = machine;
    let row = SessionRow {
        session: sid,
        title: line(title),
        mark: Mark::Quiet,
        unseen: false,
        placement: Placement::Host,
        missing: false,
        hidden: false,
        tabs: vec![],
        created: Wall::at(100),
        unsent_comments: 0,
        pinned: None,
        project: None,
        main: None,
        active: None,
        conversation: None,
        on_disk: None,
        folder: None,
        used: None,
    };
    Views { sessions: Some(Table(BTreeMap::from([(sid, row)]))), ..Views::default() }
}

fn make_welcome(machine: MachineId, epoch: u64, store_epoch: u64, again: Option<Again>) -> Welcome {
    Welcome {
        protocol: PROTOCOL.speaks,
        core: CoreInfo {
            machine,
            name: line("Peer"),
            epoch: Serial::new(epoch).unwrap(),
            os: line("linux"),
            arch: line("amd64"),
            managed: true,
            version: Some(line("0.33.0")),
            runs_without_login: Some(true),
        },
        store_epoch: StoreEpoch(store_epoch),
        caller: Caller::UserElsewhere { machine: MachineId([1; 8]) },
        commands: vec![],
        again,
    }
}

#[test]
fn stale_connection_messages_and_late_close_are_completely_ignored() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    // Connection 1 connects and mirrors a session.
    let gen1 = cores.connect_a_to_b();
    assert_eq!(current_gen(cores.a.model(), cores.id_b), Some(gen1));
    assert!(is_current_gen(cores.a.model(), cores.id_b, gen1));

    // Connection 2 atomically takes over while connection 1 is still open!
    let gen2 = cores.connect_a_to_b();
    assert!(gen2 > gen1);
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen1));
    assert!(is_current_gen(cores.a.model(), cores.id_b, gen2));

    // Late ViewFull from old connection gen1 MUST be ignored (never overwrites gen2!).
    let stale_view = CoreMessage::ViewFull(ViewFull { at: rev(99, 99), views: session_views(None, 777, "stale") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, stale_view, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored, "stale connection message must be ignored");
    assert!(views_of(cores.a.model(), cores.id_b).and_then(|v| v.sessions.as_ref()).is_none_or(|t| !t.0.keys().any(|k| k.local.get() == 777)));

    // Late close from old connection gen1 MUST be ignored (gen2 stays Online!).
    let applied = cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, gen1, MachineState::Offline, Some(line("old dropped")), None))).unwrap();
    assert!(!applied, "stale connection close must be ignored");
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));
    assert_eq!(current_gen(cores.a.model(), cores.id_b), Some(gen2));

    // Dispatching on old gen1 is refused as Stale.
    let cmd = SettingSet { setting: Setting::DimPanes(false) }.into();
    let err = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, gen1, cmd)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Stale);
}

#[test]
fn disconnect_freezes_picture_and_only_remove_clears_it() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let gen1 = cores.connect_a_to_b();

    // Deliver a full view on gen1.
    let full = CoreMessage::ViewFull(ViewFull { at: rev(1, 1), views: session_views(None, 42, "running work") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, full, 256).map_err(|v| v.0)).unwrap();
    assert!(!eff.ignored);
    assert!(views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    // Disconnect freezes the picture and marks Offline with `since`; picture stays!
    cores.cut_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));
    let frozen = views_of(cores.a.model(), cores.id_b).expect("disconnect must keep frozen picture");
    assert!(frozen.sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    // Only MachineRemove takes it away.
    cores.a.asks(&mut cores.win_a, deckhand_protocol::command::desk::MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert!(views_of(cores.a.model(), cores.id_b).is_none());
    assert!(link_state(cores.a.model(), cores.id_b).is_none());
}

#[test]
fn lost_link_after_dispatch_means_unknown_never_offline_or_resent_under_new_id() {
    let peer = MachineId([9; 8]);
    let mut resume = RequestResume::new(ClientId(7));
    let gen1 = ConnGen::FIRST;
    resume.on_welcome(gen1, &make_welcome(peer, 1, 10, None)).unwrap();

    // Dispatch a command: gets RequestId(epoch=10, client=7, seq=1).
    let cmd = SettingSet { setting: Setting::DimPanes(false) }.into();
    let (id1, _) = resume.dispatch(gen1, cmd).unwrap();
    assert_eq!(id1, req(10, 1));
    assert_eq!(resume.in_flight().get(&id1).unwrap().state, FlightState::Dispatched);

    // Link drops before any answer arrives -> request MUST become Unknown, NEVER Completed/Refused(machine_offline),
    // and NEVER deleted or re-dispatched under a new id!
    resume.on_disconnect(gen1);
    let flight = resume.in_flight().get(&id1).expect("request must stay tracked as Unknown");
    assert_eq!(flight.state, FlightState::Unknown);
    assert!(!resume.is_completed(id1));

    // Peer restarts (welcome without `again`): resume asks `request.outcome { request: id1 }` (the ORIGINAL id!),
    // never re-sending the original command under a new id!
    let gen2 = gen1.next();
    let probes = resume.on_welcome(gen2, &make_welcome(peer, 2, 11, None)).unwrap();
    assert_eq!(probes.len(), 1);
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!("expected request.outcome probe") };
    assert_ne!(probe_req.id, id1);
    assert_eq!(probe_req.command, RequestOutcome { request: id1 }.into());

    // Even if a `Finished` arrives without its earlier `Pending` (after reconnect), it is accepted cleanly!
    let (id2, _) = resume.dispatch(gen2, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let (ev, ack) = resume.on_finished(gen2, Finished { id: id2, serial: count(1), needs: rev(2, 1), answer: ok_final() }).unwrap();
    assert!(matches!(ev, ResumeEvent::ResultForBarrier { id, .. } if id == id2));
    assert!(ack.is_some());
    assert!(resume.is_completed(id2));
}

#[test]
fn contiguous_received_serials_dedup_and_peer_violations() {
    let peer = MachineId([5; 8]);
    let mut resume = RequestResume::new(ClientId(7));
    let conn_gen = ConnGen::FIRST;
    let w = make_welcome(peer, 1, 1, None);
    resume.on_welcome(conn_gen, &w).unwrap();

    // Second welcome on the same link is a peer violation!
    assert!(resume.on_welcome(conn_gen, &w).is_err());

    let (r1, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let (r2, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();

    // Serial 2 arrives before serial 1 -> contiguous `received` MUST stay 0 (no `Received` ack sent over gap!).
    let (ev2, ack2) = resume.on_result(conn_gen, ResultMessage { id: r2, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: ok_final() }) }).unwrap();
    assert!(matches!(ev2, ResumeEvent::ResultForBarrier { id, .. } if id == r2));
    assert!(ack2.is_none(), "must not ack serial 2 while serial 1 is missing");
    assert_eq!(resume.received().get(), 0);

    // Serial 1 arrives -> contiguous watermark jumps to 2!
    let (ev1, ack1) = resume.on_result(conn_gen, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }).unwrap();
    assert!(matches!(ev1, ResumeEvent::ResultForBarrier { id, .. } if id == r1));
    assert_eq!(ack1, Some(ClientMessage::Received(deckhand_protocol::message::Received { serial: count(2) })));
    assert_eq!(resume.received().get(), 2);

    // Duplicate delivery of r1 is ignored cleanly.
    let (dup, _) = resume.on_result(conn_gen, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }).unwrap();
    assert_eq!(dup, ResumeEvent::Duplicate);

    // Answer for a request id we NEVER sent is a peer violation!
    let bogus = ResultMessage { id: req(1, 999), serial: count(3), needs: rev(1, 3), result: Said::Final(Finally { answer: ok_final() }) };
    assert!(resume.on_result(conn_gen, bogus).is_err());

    // Welcome with `again.after > our_received` triggers reconciliation of open requests.
    let (r3, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let _ = resume.on_result(conn_gen, ResultMessage { id: r3, serial: count(3), needs: rev(1, 3), result: Said::Pending(Pending {}) }).unwrap();
    resume.on_disconnect(conn_gen);
    let gen2 = conn_gen.next();
    let probes = resume.on_welcome(gen2, &make_welcome(peer, 1, 1, Some(Again { after: count(10), up_to: count(12) }))).unwrap();
    assert_eq!(resume.received().get(), 10);
    assert_eq!(probes.len(), 1);
}

#[test]
fn view_rev_barrier_holds_same_link_and_old_link_results_across_rollback() {
    let peer = MachineId([3; 8]);
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let now = Moment(1_000);

    // Apply initial full view at (epoch=5, rev=10).
    let v1 = session_views(None, 1, "one");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(5, 10), views: v1.clone() }, 200, now), GateAction::Applied(vec![]));

    // Result needing (epoch=5, rev=11) arrives BEFORE delta 11 -> MUST be held!
    let id1 = req(1, 1);
    assert!(gate.gate_result(ConnGen::FIRST, id1, ok_final(), rev(5, 11)).unwrap().is_none());
    assert_eq!(gate.held_count(), 1);

    // Result needing (epoch=5, rev=10) is already covered -> released immediately!
    let id0 = req(1, 2);
    assert!(gate.gate_result(ConnGen::FIRST, id0, ok_final(), rev(5, 10)).unwrap().is_some());

    // Delta advancing to (epoch=5, rev=11) releases id1!
    let v2 = session_views(None, 1, "two");
    let delta = ViewDelta { after: count(10), at: rev(5, 11), moved: v1.diff(&v2).unwrap() };
    let GateAction::Applied(released) = gate.take_delta(ConnGen::FIRST, delta, 100) else { panic!("expected applied") };
    assert_eq!(released.len(), 1);
    assert_eq!(released[0].id, id1);
    assert_eq!(gate.held_count(), 0);

    // Now hold a result needing (epoch=5, rev=20), then cut the link and reconnect on gen 2!
    let id_old = req(1, 3);
    assert!(gate.gate_result(ConnGen::FIRST, id_old, ok_final(), rev(5, 20)).unwrap().is_none());
    gate.on_disconnect();
    let gen2 = ConnGen::FIRST.next();
    gate.adopt_connection(gen2);

    // A delta on gen2 before gen2's first whole view MUST NOT release id_old (and requests full!).
    let bad_early_delta = ViewDelta { after: count(11), at: rev(5, 25), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(gen2, bad_early_delta, 100), GateAction::RequestFull);
    assert_eq!(gate.held_count(), 1, "old-link result must wait for new link's first whole view");

    // Peer's store was rolled back AND clock went backwards: new link's first whole view is (epoch=2, rev=1) < (5, 20)!
    // Promise 9: the new link's FIRST WHOLE VIEW satisfies id_old REGARDLESS of number!
    let GateAction::Applied(released2) = gate.take_full(gen2, ViewFull { at: rev(2, 1), views: v2 }, 200, now) else {
        panic!("expected full view applied");
    };
    assert_eq!(released2.len(), 1);
    assert_eq!(released2[0].id, id_old);
    assert_eq!(gate.held_count(), 0);
    gate.check();
}

#[test]
fn view_bounds_large_full_bad_delta_requests_once_and_bad_full_waits_30s() {
    let peer = MachineId([4; 8]);
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let mut now = Moment(10_000);

    // A large first view (> 4 MiB delta budget, <= VIEWS_BYTES_MAX) is allowed and never counts toward delta budget!
    let v1 = session_views(None, 1, "initial");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: v1.clone() }, 5 << 20, now), GateAction::Applied(vec![]));

    // Cumulative deltas up to 4 MiB apply; crossing 4 MiB asks ONCE for a whole view and ignores further deltas!
    let v2 = session_views(None, 1, "updated");
    let d1 = ViewDelta { after: count(1), at: rev(1, 2), moved: v1.diff(&v2).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d1, 3 << 20), GateAction::Applied(vec![]));

    let d2 = ViewDelta { after: count(2), at: rev(1, 3), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d2, 2 << 20), GateAction::RequestFull);

    // While waiting for full, further deltas are skipped (NOT asking again!) and frozen picture stays at v2!
    let d3 = ViewDelta { after: count(3), at: rev(1, 4), moved: v1.diff(&v2).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d3, 64), GateAction::Skip);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");

    // Out-of-step bad delta also asks ONCE and keeps the frozen picture intact.
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 5), views: v2.clone() }, 256, now), GateAction::Applied(vec![]));
    let gap_delta = ViewDelta { after: count(99), at: rev(1, 100), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, gap_delta, 100), GateAction::RequestFull);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");

    // A bad whole view (oversized or invalid JSON) does NOT ask immediately: waits 30 s!
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 6), views: v1.clone() }, (VIEWS_BYTES_MAX as usize) + 1, now), GateAction::Skip);
    assert_eq!(gate.due(now), None);
    assert_eq!(gate.due(now.after(Duration::from_secs(29))), None);
    now = now.after(FULL_RETRY_WAIT);
    assert_eq!(gate.due(now), Some(GateAction::RequestFull));
    assert_eq!(gate.due(now), None, "only asks once when timer fires");

    // Bad JSON in ViewLarge also waits 30 s and preserves frozen views!
    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 7), b"{not valid json", now), GateAction::Skip);
    assert!(gate.due(now.after(Duration::from_secs(10))).is_none());
    assert_eq!(gate.due(now.after(FULL_RETRY_WAIT)), Some(GateAction::RequestFull));
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");
    gate.check();
}

#[test]
fn untrusted_third_machine_ids_are_refused_in_full_large_and_delta_views() {
    let peer_b = MachineId([0xB; 8]);
    let third_c = MachineId([0xC; 8]);
    let mut gate = ViewGate::new(peer_b, ConnGen::FIRST);
    let now = Moment(1_000);

    // Establish a clean full view from peer B first.
    let good = session_views(None, 1, "clean");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: good.clone() }, 200, now), GateAction::Applied(vec![]));
    assert!(gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(peer_b, 1u64)));

    // Full view carrying a third machine's id MUST be refused (waits 30 s) and NEVER enter the frozen replica!
    let foreign_full = ViewFull { at: rev(1, 2), views: session_views(Some(third_c), 2, "evil") };
    assert_eq!(gate.take_full(ConnGen::FIRST, foreign_full, 200, now), GateAction::Skip);
    assert!(!gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(third_c, 2u64)));
    assert!(gate.full_retry_at().is_some());

    // ViewLarge bytes carrying a third machine's id MUST also be refused!
    let foreign_bytes = serde_json::to_vec(&session_views(Some(third_c), 3, "evil-large")).unwrap();
    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 3), &foreign_bytes, now), GateAction::Skip);
    assert!(!gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(third_c, 3u64)));

    // Reset with a clean full view, then send a delta with a third machine's id -> rejected + RequestFull!
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 4), views: good.clone() }, 200, now), GateAction::Applied(vec![]));
    let bad_next = Views {
        projects: Some(Table(BTreeMap::from([(
            ProjectId::on(third_c, 9u64),
            ProjectRow {
                project: ProjectId::on(third_c, 9u64),
                name: line("evil"),
                folder: deckhand_protocol::text::FileArg::new("@0123456789abcdef0123456789abcdef").unwrap(),
                repository: false,
                mark: Mark::Quiet,
                unseen: false,
                missing: false,
                temporary: false,
                hidden: false,
                pinned: None,
                parent: None,
                group: None,
                branch: None,
                used: None,
                created: None,
                dock: None,
                linked: None,
                elsewhere: None,
                launch_revision: None,
            },
        )]))),
        ..good.clone()
    };
    let mut bad_delta = Views { projects: Some(Table::default()), ..good.clone() }.diff(&bad_next).unwrap();
    let delta = ViewDelta { after: count(4), at: rev(1, 5), moved: std::mem::take(&mut bad_delta) };
    assert_eq!(gate.take_delta(ConnGen::FIRST, delta, 200), GateAction::RequestFull);
    gate.check();
}

#[test]
fn terminal_input_sequence_and_output_offset_resume_and_credit_isolation() {
    // InputStream: preserves Data vs Report, replays only unacked bytes for same run, NEVER replays into replacement child!
    let mut input = InputStream::new();
    assert!(input.push(true, b"early".to_vec()).is_err(), "cannot type before attached");
    assert_eq!(input.on_attached("run-1", 0, 0, true), (false, vec![]));

    let c1 = input.push(true, b"hello".to_vec()).unwrap();
    let c2 = input.push(false, b"\x1b[A".to_vec()).unwrap();
    let c3 = input.push(true, b"\n".to_vec()).unwrap();
    assert_eq!((c1.offset, c2.offset, c3.offset), (0, 5, 8));

    // Peer acks first 3 bytes ("hel") via Credit.
    input.on_ack(3);
    // Reconnect on SAME run with input=5 ("hello" already taken): only c2 (Report!) and c3 (Data!) replay!
    let (replaced, replay) = input.on_attached("run-1", 5, 0, true);
    assert!(!replaced);
    assert_eq!(replay.len(), 2);
    assert!(!replay[0].by_user && replay[0].offset == 5 && replay[0].bytes == b"\x1b[A");
    assert!(replay[1].by_user && replay[1].offset == 8 && replay[1].bytes == b"\n");

    // Refused count advances -> remaining unacked input was refused and MUST NOT replay!
    let (replaced, replay) = input.on_attached("run-1", 5, 1, true);
    assert!(!replaced && replay.is_empty());

    // Push more input, then child is replaced ("run-2") -> MUST drop unacked input and report replaced=true!
    let _ = input.push(true, b"rm -rf /tmp/x\n".to_vec()).unwrap();
    let (replaced, replay) = input.on_attached("run-2", 0, 0, true);
    assert!(replaced, "replacement child must be detected");
    assert!(replay.is_empty(), "must never replay input into a replacement child");

    // OutputStream: deduplicates overlaps, detects gaps, resets on snapshot, isolates credit by (ConnGen, attach_id)!
    let gen1 = ConnGen::FIRST;
    let gen2 = gen1.next();
    let mut out = OutputStream::new(gen1, 1);
    assert_eq!(out.on_data(gen1, 1, 0, b"abcde"), OutputTake::Bytes(b"abcde".to_vec()));
    assert_eq!(out.on_data(gen1, 1, 0, b"abc"), OutputTake::Duplicate);
    assert_eq!(out.on_data(gen1, 1, 3, b"defgh"), OutputTake::Bytes(b"fgh".to_vec()));
    assert_eq!(out.have_offset(), 8);
    assert_eq!(out.on_data(gen1, 1, 12, b"xyz"), OutputTake::Gap { expected: 8, got: 12 });

    // Reattach on gen2 with attach_id=2: old attachment credit MUST NOT leak to new stream!
    assert!(out.outstanding_credit() > 0);
    out.reattach(gen2, 2, "run-1");
    assert_eq!(out.outstanding_credit(), 0, "old credit must not transfer to new stream");
    assert_eq!(out.take_credit(gen1, 1), 0);
    assert_eq!(out.on_data(gen1, 1, 8, b"stale"), OutputTake::StaleAttachment);
    assert!(out.on_snapshot(gen2, 2, 100));
    assert_eq!(out.have_offset(), 100);
    assert_eq!(out.on_data(gen2, 2, 100, b"fresh"), OutputTake::Bytes(b"fresh".to_vec()));
    assert_eq!(out.take_credit(gen2, 2), 5);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// Randomized sequences of full views, deltas, bad deltas, held results, reconnects, and rollbacks
    /// preserve all `ViewGate` invariants and never release a result before its required view.
    #[test]
    fn view_gate_barrier_and_budget_hold_under_random_sequences(ops in proptest::collection::vec(0u8..7, 1..40)) {
        let peer = MachineId([0x77; 8]);
        let mut conn_gen = ConnGen::FIRST;
        let mut gate = ViewGate::new(peer, conn_gen);
        let mut now = Moment(1_000);
        let mut epoch = 1u64;
        let mut cur_rev = 0u64;
        let mut next_req = 1u64;
        let mut last_views = session_views(None, 1, "v0");

        for (step, op) in ops.into_iter().enumerate() {
            now = now.after(Duration::from_secs(5));
            match op {
                0 => {
                    // Valid full view on current gen.
                    cur_rev += 1;
                    last_views = session_views(None, 1, &format!("f{step}"));
                    let act = gate.take_full(conn_gen, ViewFull { at: rev(epoch, cur_rev), views: last_views.clone() }, 512, now);
                    if let GateAction::Applied(released) = act {
                        for r in released {
                            prop_assert!(r.from_gen < conn_gen || rev(epoch, cur_rev).covers(r.needs));
                        }
                    }
                }
                1 => {
                    // Valid delta on current gen (if we have a full).
                    let next_views = session_views(None, 1, &format!("d{step}"));
                    let moved = last_views.diff(&next_views).unwrap_or_default();
                    let delta = ViewDelta { after: count(cur_rev), at: rev(epoch, cur_rev + 1), moved };
                    let act = gate.take_delta(conn_gen, delta, 128);
                    if let GateAction::Applied(released) = act {
                        cur_rev += 1;
                        last_views = next_views;
                        for r in released {
                            prop_assert!(r.from_gen == conn_gen && rev(epoch, cur_rev).covers(r.needs));
                        }
                    }
                }
                2 => {
                    // Over-budget or out-of-step delta -> never corrupts frozen views!
                    let before = gate.views().cloned();
                    let delta = ViewDelta { after: count(cur_rev + 9), at: rev(epoch, cur_rev + 10), moved: Default::default() };
                    let act = gate.take_delta(conn_gen, delta, MIRROR_DELTA_BUDGET_MAX + 1);
                    prop_assert!(matches!(act, GateAction::RequestFull | GateAction::Skip));
                    prop_assert_eq!(gate.views(), before.as_ref());
                }
                3 => {
                    // Submit a result needing a future revision on current gen -> must stay held!
                    let id = req(epoch, next_req);
                    next_req += 1;
                    let future = rev(epoch, cur_rev + 3);
                    if let Ok(Some(rel)) = gate.gate_result(conn_gen, id, ok_final(), future) {
                        prop_assert!(gate.has_full_on_current());
                        prop_assert!(rev(epoch, cur_rev).covers(rel.needs));
                    }
                }
                4 => {
                    // Disconnect + reconnect on new gen (with optional rollback of epoch/rev!).
                    gate.on_disconnect();
                    conn_gen = conn_gen.next();
                    gate.adopt_connection(conn_gen);
                    if step % 2 == 0 {
                        epoch = 1;
                        cur_rev = 0;
                    } else {
                        epoch += 1;
                        cur_rev = 0;
                    }
                }
                5 => {
                    // Stale old-gen message -> MUST be skipped!
                    if conn_gen.0 > 1 {
                        let old = ConnGen(conn_gen.0 - 1);
                        let act = gate.take_full(old, ViewFull { at: rev(999, 999), views: session_views(None, 99, "stale") }, 128, now);
                        prop_assert_eq!(act, GateAction::Skip);
                    }
                }
                _ => {
                    // Bad full view -> waits 30 s, never corrupts frozen views.
                    let before = gate.views().cloned();
                    let act = gate.take_full(conn_gen, ViewFull { at: rev(epoch, cur_rev + 1), views: session_views(Some(MachineId([0xEE; 8])), 5, "bad") }, 128, now);
                    prop_assert_eq!(act, GateAction::Skip);
                    prop_assert_eq!(gate.views(), before.as_ref());
                }
            }
            gate.check();
        }
    }
}

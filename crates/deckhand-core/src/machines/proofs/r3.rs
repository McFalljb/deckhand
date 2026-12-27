//! R3 proofs: one active connection generation (`ConnGen`) monotonic across removal/re-pair,
//! frozen mirror on disconnect, `Unknown` in-flight resume & replay/probe safety,
//! contiguous `received` serials & bounded `completed`, held-result in-flight bounding,
//! full `view_rev` barrier (final, non-final, untold reconciled, same-link & cross-link rollback),
//! same-link backwards `ViewFull` rejection, view bounds & 30 s full retry,
//! full incoming boundary enforcement (`told_by`, `ids_in_reply`, third-machine `MachineId`, local `FileArg`),
//! accurate `MirrorUpdated` notifications, and terminal input/output attachment & credit conservation.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::{Caller, Placement},
    command::{
        Replied,
        desk::{AnsweredRequest, Done, FolderProject, MachineRemove, MachineSetEnabled, NewProject, ProjectAdd, ProjectReply, RequestOutcome, RequestOutcomeReply, SettingSet},
    },
    error::ErrorCode,
    hello::{Again, CoreInfo, Welcome},
    id::{AskId, ClientId, MachineId, ProjectId, RequestId, SessionId, StoreEpoch},
    limits::VIEWS_BYTES_MAX,
    message::{ClientMessage, CoreMessage, Final, Finally, Finished, NeedsConfirmation, Pending, ResultMessage, Said, WithReply},
    number::{Count, Serial},
    settings::Setting,
    table::Table,
    text::{FileArg, Text, Wall},
    version::PROTOCOL,
    view::{MachineStart, MachineState, Mark, ProjectRow, SessionRow, StartView, ViewDelta, ViewFull, ViewRev, Views},
};
use proptest::prelude::*;

use super::{TwoCores, confirm_ok, line};
use crate::machines::{
    BarrierPayload, COMPLETED_MAX, ConnGen, FULL_RETRY_WAIT, FlightState, GateAction, InputStream, MIRROR_DELTA_BUDGET_MAX, OutputStream, OutputTake, RequestResume, ResumeEvent, ViewGate,
    adopt_connection, current_gen, dispatch_on_link, is_current_gen, link_state, on_core_message, on_disconnect, on_view_large, views_of,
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
            arch: line("x86_64"),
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
    assert!(!eff.mirror_updated);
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

/// P0 #4: disconnecting immediately invalidates active `ConnGen` (so delayed `ViewFull`/`Welcome` on a disconnected
/// or disabled link are ignored), AND durable monotonic `ConnGen` survives removal + re-pairing!
#[test]
fn disconnected_and_removed_connection_generations_cannot_regain_ownership() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    let gen1 = cores.connect_a_to_b();
    let initial = CoreMessage::ViewFull(ViewFull { at: rev(10, 1), views: session_views(None, 10, "before-cut") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, initial, 200).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);

    // Disconnect gen1 -> gen1 is IMMEDIATELY no longer current!
    cores.cut_a_to_b();
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen1));
    assert_eq!(current_gen(cores.a.model(), cores.id_b), None);

    // Delayed ViewFull on disconnected gen1 MUST be ignored (frozen picture must NOT change!).
    let delayed_view = CoreMessage::ViewFull(ViewFull { at: rev(10, 2), views: session_views(None, 999, "mutated-after-cut") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, delayed_view, 200).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored);
    assert!(!eff.mirror_updated);
    assert!(views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 10u64)));
    assert!(!views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 999u64)));

    // Adopt gen2, then disable machines -> delayed Welcome on gen2 MUST NOT bring link back to Online!
    let gen2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    assert!(gen2 > gen1);
    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: false });
    let _ = cores.a.answer(&mut cores.win_a);
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen2));
    let delayed_welcome = CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None));
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen2, delayed_welcome, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored, "delayed Welcome on disabled/disconnected link must be ignored");
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));

    // Re-enable, remove B, and re-pair B -> durable ConnGen counter MUST NOT reset!
    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: true });
    let _ = cores.a.answer(&mut cores.win_a);
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    cores.b.asks(&mut cores.win_b, MachineRemove { machine: cores.id_a });
    confirm_ok(&mut cores.b, &mut cores.win_b);
    cores.pair_both();

    let gen_after_repair = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    assert!(gen_after_repair > gen2, "ConnGen must strictly increase across removal and re-pairing: {gen_after_repair:?} <= {gen2:?}");
    // Old pre-removal gen2 message & close MUST be ignored!
    assert!(!cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, gen2, MachineState::Offline, Some(line("pre-removal")), None))).unwrap());
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen2, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored);
}

#[test]
fn disconnect_freezes_picture_and_only_remove_clears_it() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let gen1 = cores.connect_a_to_b();

    // Deliver a full view on gen1.
    let full = CoreMessage::ViewFull(ViewFull { at: rev(10, 1), views: session_views(None, 42, "running work") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, full, 256).map_err(|v| v.0)).unwrap();
    assert!(!eff.ignored);
    assert!(eff.mirror_updated, "valid full view with 0 released results must report mirror_updated");
    assert!(views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    // Disconnect freezes the picture and marks Offline with `since`; picture stays!
    cores.cut_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));
    let frozen = views_of(cores.a.model(), cores.id_b).expect("disconnect must keep frozen picture");
    assert!(frozen.sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    // Only MachineRemove takes it away.
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert!(views_of(cores.a.model(), cores.id_b).is_none());
    assert!(link_state(cores.a.model(), cores.id_b).is_none());
}

#[test]
fn lost_link_after_dispatch_means_unknown_never_offline_or_resent_under_new_id() {
    let peer = MachineId([9; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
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

/// P1 #8: unreceived requests are probed even when `again.after == received` (immediately if `up_to == received`,
/// or automatically once replay reaches `up_to`); replacing an open link moves dispatched requests to `Unknown`;
/// and active probe IDs survive disconnects so a replayed probe answer never triggers `PeerViolation`!
#[test]
fn replay_probes_unreceived_requests_handles_open_replacement_and_preserves_probe_ids() {
    let peer = MachineId([9; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let g1 = ConnGen::FIRST;
    resume.on_welcome(g1, &make_welcome(peer, 1, 10, None)).unwrap();

    // Case 1: dispatch r1 and r2; peer received r1 (serial 1) but NEVER received r2!
    let (r1, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    let (r2, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();

    // Replace open connection WITHOUT calling on_disconnect first!
    let g2 = g1.next();
    // Peer sends `again: Some({ after: 0, up_to: 1 })` (will replay serial 1 for r1, has nothing for r2).
    let probes = resume.on_welcome(g2, &make_welcome(peer, 1, 10, Some(Again { after: count(0), up_to: count(1) }))).unwrap();
    assert!(probes.is_empty(), "waits for replay up to serial 1");
    assert_eq!(resume.in_flight().get(&r1).unwrap().state, FlightState::Unknown, "open-link replacement must move dispatched -> Unknown");
    assert_eq!(resume.in_flight().get(&r2).unwrap().state, FlightState::Unknown);

    // Replay delivers serial 1 (r1): `received` reaches `up_to == 1` -> MUST automatically emit a `request.outcome` probe for r2!
    let (ev, outbound) = resume.on_result_checked(g2, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }, |_| true).unwrap();
    assert!(matches!(ev, ResumeEvent::ResultForBarrier { id, .. } if id == r1));
    let probe_cmd = outbound.iter().find_map(|m| match m {
        ClientMessage::Command(req) => Some(req.clone()),
        _ => None,
    });
    let probe_req = probe_cmd.expect("reaching replay up_to must automatically probe remaining Unknown request r2");
    assert_eq!(probe_req.command, RequestOutcome { request: r2 }.into());

    // Case 2: Second cut AFTER peer answered `probe_req` at serial 2, BEFORE hub received serial 2!
    resume.on_disconnect(g2);
    let g3 = g2.next();
    let probes3 = resume.on_welcome(g3, &make_welcome(peer, 1, 10, Some(Again { after: count(1), up_to: count(2) }))).unwrap();
    assert!(probes3.is_empty());
    // Peer replays serial 2 = answer to `probe_req` (`NotRun`) -> MUST NOT trigger PeerViolation!
    let probe_reply = RequestOutcomeReply::NotRun(deckhand_protocol::command::desk::NoAnswer {});
    let (ev_probe, _) = resume
        .on_result_checked(g3, ResultMessage { id: probe_req.id, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&probe_reply) }) }, |_| true)
        .expect("replayed probe answer after disconnect must never trigger PeerViolation");
    assert!(matches!(ev_probe, ResumeEvent::Reconciled { target, outcome: RequestOutcomeReply::NotRun(_), .. } if target == r2));
    assert!(!resume.in_flight().contains_key(&r2));

    // Case 3: dispatch r3, cut before peer ever saw it (`after == received == 2`, `up_to == 2`) -> probes immediately!
    let (r3, _) = resume.dispatch(g3, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    resume.on_disconnect(g3);
    let g4 = g3.next();
    let probes4 = resume.on_welcome(g4, &make_welcome(peer, 1, 10, Some(Again { after: count(2), up_to: count(2) }))).unwrap();
    assert_eq!(probes4.len(), 1);
    let ClientMessage::Command(p3) = &probes4[0] else { panic!("expected probe") };
    assert_eq!(p3.command, RequestOutcome { request: r3 }.into());
}

#[test]
fn contiguous_received_serials_dedup_and_peer_violations() {
    let peer = MachineId([5; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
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

    // Answer for a request id we NEVER sent is a peer violation AND does not advance `received`!
    let bogus = ResultMessage { id: req(1, 999), serial: count(3), needs: rev(1, 3), result: Said::Final(Finally { answer: ok_final() }) };
    assert!(resume.on_result(conn_gen, bogus).is_err());
    assert_eq!(resume.received().get(), 2, "rejected unknown request id must not advance received");

    // Welcome with `again.after > our_received` triggers reconciliation of open requests.
    let (r3, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let _ = resume.on_result(conn_gen, ResultMessage { id: r3, serial: count(3), needs: rev(1, 3), result: Said::Pending(Pending {}) }).unwrap();
    resume.on_disconnect(conn_gen);
    let gen2 = conn_gen.next();
    let probes = resume.on_welcome(gen2, &make_welcome(peer, 1, 1, Some(Again { after: count(10), up_to: count(12) }))).unwrap();
    assert_eq!(resume.received().get(), 10);
    assert_eq!(probes.len(), 1);
}

/// P1 #9: held results count against `IN_FLIGHT_MAX`, gate overflow fails BEFORE advancing `received` / `completed`,
/// and `completed` stays bounded at `COMPLETED_MAX`.
#[test]
fn held_results_bound_dispatch_overflow_preserves_received_and_completed_is_bounded() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();

    // Hold 256 results behind missing view (one at a time).
    for i in 1..=256u64 {
        let (id, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap();
        let res = ResultMessage { id, serial: count(i), needs: rev(1, i + 100), result: Said::Final(Finally { answer: ok_final() }) };
        let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g, CoreMessage::Result(res), 64).map_err(|v| v.0)).unwrap();
    }
    // 257th dispatch MUST be refused with QueueFull while 256 results are held!
    let err = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap_err();
    assert_eq!(err.code(), ErrorCode::QueueFull);

    // Direct overflow check: when gate reports `can_hold == false`, `on_result_checked` returns `Err(QueueFull)`
    // WITHOUT advancing `received`, removing from `in_flight`, or inserting into `completed`!
    let peer = MachineId([8; 8]);
    let mut resume = RequestResume::new(peer, ClientId(9));
    resume.on_welcome(ConnGen::FIRST, &make_welcome(peer, 1, 1, None)).unwrap();
    let (id, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    let err = resume.on_result_checked(ConnGen::FIRST, ResultMessage { id, serial: count(1), needs: rev(1, 5), result: Said::Final(Finally { answer: ok_final() }) }, |_| false).unwrap_err();
    assert_eq!(err.0.code(), ErrorCode::QueueFull);
    assert_eq!(resume.received().get(), 0, "received must NOT advance on gate overflow");
    assert!(resume.in_flight().contains_key(&id), "request must stay in_flight on gate overflow");
    assert!(!resume.is_completed(id), "request must NOT enter completed on gate overflow");

    // Bound check on `completed`: completing COMPLETED_MAX + 50 requests keeps `completed_len() <= COMPLETED_MAX`.
    for i in 1..=(COMPLETED_MAX as u64 + 50) {
        let (rid, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
        let _ = resume.on_result(ConnGen::FIRST, ResultMessage { id: rid, serial: count(i), needs: rev(1, i), result: Said::Final(Finally { answer: ok_final() }) }).unwrap();
    }
    assert_eq!(resume.completed_len(), COMPLETED_MAX);
    resume.check();
}

/// P1 #10: `NeedsConfirmation`, `Pending` (with `needs`), and reconciled `Done(Untold)` ALL wait behind
/// the `view_rev` barrier on both same-link and cross-link!
#[test]
fn nonfinal_and_untold_reconciled_outcomes_pass_through_view_rev_barrier() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g1 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();

    // Establish initial view at rev (1, 10).
    let v10 = session_views(None, 1, "v10");
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::ViewFull(ViewFull { at: rev(1, 10), views: v10.clone() }), 128).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);

    // 1. `NeedsConfirmation` needing rev (1, 11) MUST be held until delta 11 arrives!
    let (id_ask, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap();
    let ask_msg = CoreMessage::Result(ResultMessage {
        id: id_ask,
        serial: count(1),
        needs: rev(1, 11),
        result: Said::NeedsConfirmation(NeedsConfirmation { ask: AskId::here(7), summary: Text::new("proceed?").unwrap(), may_cancel: true, token: None, detail: None }),
    });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, ask_msg, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.confirmations.is_empty(), "NeedsConfirmation must wait for rev 11");

    // 2. `Pending` needing rev (1, 11) MUST also be held until delta 11 arrives!
    let (id_pend, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(false) }.into())).unwrap();
    let pend_msg = CoreMessage::Result(ResultMessage { id: id_pend, serial: count(2), needs: rev(1, 11), result: Said::Pending(Pending {}) });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, pend_msg, 64).map_err(|v| v.0)).unwrap();
    assert!(eff.pending.is_empty(), "Pending must wait for rev 11");

    // Apply delta (1, 11) -> BOTH `NeedsConfirmation` (with peer-tagged AskId!) and `Pending` release!
    let v11 = session_views(None, 1, "v11");
    let d11 = ViewDelta { after: count(10), at: rev(1, 11), moved: v10.diff(&v11).unwrap() };
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::ViewDelta(d11), 64).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);
    assert_eq!(eff.confirmations.len(), 1);
    assert_eq!(eff.confirmations[0].0, id_ask);
    assert_eq!(eff.confirmations[0].1.ask.machine, Some(cores.id_b), "AskId must be tagged with peer");
    assert_eq!(eff.pending, vec![id_pend]);

    // 3. Reconciled `Done(Replied::Untold)` MUST ALSO wait behind the barrier across reconnect!
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, g1, MachineState::Offline, Some(line("cut")), None);
    });
    let g2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::Welcome(make_welcome(cores.id_b, 2, 2, None)), 128).map_err(|v| v.0)).unwrap();
    let probe_id = eff
        .send
        .iter()
        .find_map(|m| match m {
            ClientMessage::Command(r) if r.command == RequestOutcome { request: id_pend }.into() => Some(r.id),
            _ => None,
        })
        .expect("probe for id_pend");
    let untold = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::Untold("future.cmd".into())) });
    let eff = cores
        .a
        .tries(|cx| {
            on_core_message(
                cx,
                cores.id_b,
                g2,
                CoreMessage::Result(ResultMessage { id: probe_id, serial: count(1), needs: rev(2, 5), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&untold) }) }),
                128,
            )
            .map_err(|v| v.0)
        })
        .unwrap();
    assert!(eff.reconciled.is_empty(), "Done(Untold) must wait behind barrier before g2's first whole view");

    // Once g2's whole view at rev (2, 5) arrives, `Done(Untold)` releases!
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::ViewFull(ViewFull { at: rev(2, 5), views: v11 }), 128).map_err(|v| v.0)).unwrap();
    assert_eq!(eff.reconciled.len(), 1);
    assert_eq!(eff.reconciled[0].0, id_pend);
    assert!(matches!(&eff.reconciled[0].1, RequestOutcomeReply::Done(d) if matches!(d.answer.as_ref(), Replied::Untold(n) if n == "future.cmd")));
}

/// P1 #11: Live AND recovered replies tag structured IDs with `peer` via `CommandName::ids_in_reply`,
/// reject pre-tagged third-machine IDs, and `ViewGate` rejects third-machine `start.machines` and local-path `FileArg`!
#[test]
fn incoming_boundary_tags_live_and_recovered_replies_and_rejects_foreign_start_and_local_paths() {
    let peer = MachineId([0xB; 8]);
    let third = MachineId([0xC; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let g1 = ConnGen::FIRST;
    resume.on_welcome(g1, &make_welcome(peer, 1, 1, None)).unwrap();

    let add_cmd = || ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new("@0123456789abcdef0123456789abcdef").unwrap(), machine: None }) }.into();

    // 1. Live ProjectAdd reply gets its `ProjectId` tagged with `Some(peer)`!
    let (r1, _) = resume.dispatch(g1, add_cmd()).unwrap();
    let live_reply = Final::ok::<ProjectAdd>(&ProjectReply { project: ProjectId::here(55) });
    let (ev, _) = resume.on_result(g1, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: live_reply }) }).unwrap();
    let ResumeEvent::ResultForBarrier { answer, .. } = ev else { panic!("expected ResultForBarrier") };
    let parsed: ProjectReply = answer.read::<ProjectAdd>().unwrap();
    assert_eq!(parsed.project, ProjectId::on(peer, 55u64), "live reply ProjectId must be tagged with peer");

    // 2. Live reply containing a third-machine `ProjectId` triggers `PeerViolation(MixedMachines)`!
    let (r_evil, _) = resume.dispatch(g1, add_cmd()).unwrap();
    let evil_reply = Final::ok::<ProjectAdd>(&ProjectReply { project: ProjectId::on(third, 99u64) });
    let err = resume.on_result(g1, ResultMessage { id: r_evil, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: evil_reply }) }).unwrap_err();
    assert_eq!(err.0.code(), ErrorCode::MixedMachines);

    // 3. Recovered `request.outcome` `Done(ProjectAdd)` reply ALSO gets its `ProjectId` tagged with `Some(peer)`!
    resume.on_disconnect(g1);
    let g2 = g1.next();
    let probes = resume.on_welcome(g2, &make_welcome(peer, 2, 2, None)).unwrap();
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!("expected probe") };
    let recovered = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::ProjectAdd(ProjectReply { project: ProjectId::here(77) })) });
    let (ev2, _) =
        resume.on_result(g2, ResultMessage { id: probe_req.id, serial: count(1), needs: rev(2, 1), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&recovered) }) }).unwrap();
    let ResumeEvent::ResultForBarrier { id, answer, .. } = ev2 else { panic!("expected ResultForBarrier") };
    assert_eq!(id, r_evil);
    let parsed2: ProjectReply = answer.read::<ProjectAdd>().unwrap();
    assert_eq!(parsed2.project, ProjectId::on(peer, 77u64), "recovered reply ProjectId must be tagged with peer");

    // 4. `ViewGate` rejects `start.machines` for third machine C and local-path `FileArg` (`/Users/...`, `~/...`, `../...`)!
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let now = Moment(1_000);
    let bad_start = Views { start: Some(StartView { everywhere: vec![], projects: vec![], machines: Some(vec![MachineStart { machine: third, rows: vec![] }]), last: None }), ..Views::default() };
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: bad_start }, 128, now), GateAction::Skip);

    for bad_folder in ["/Users/victim/secret", "~/secret", "../escape", "@0123456789abcdef0123456789abcdef/../escape"] {
        let pid = ProjectId::here(1);
        let bad_views = Views {
            projects: Some(Table(BTreeMap::from([(
                pid,
                ProjectRow {
                    project: pid,
                    name: line("bad"),
                    folder: FileArg::new(bad_folder).unwrap(),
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
            ..Views::default()
        };
        assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 2), views: bad_views }, 128, now), GateAction::Skip, "{bad_folder} must be rejected");
    }
    gate.check();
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
    assert!(matches!(released[0].payload, BarrierPayload::Final { id, .. } if id == id1));
    assert_eq!(gate.held_count(), 0);

    // P1 #15: Same-link `ViewFull` with a backwards `ViewRev` (5, 9) < (5, 11) MUST be rejected!
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(5, 9), views: v1.clone() }, 200, now), GateAction::Skip);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "two", "backwards same-link full view must not overwrite replica");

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
    assert!(matches!(released2[0].payload, BarrierPayload::Final { id, .. } if id == id_old));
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

    // P1 #17: `on_view_large` sets `mirror_updated = false` on rejected payload and `true` on valid payload!
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g = cores.connect_a_to_b();
    let mut bad_eff = None;
    cores.a.does(|cx| bad_eff = Some(on_view_large(cx, cores.id_b, g, rev(9, 1), b"{corrupt")));
    assert!(!bad_eff.unwrap().mirror_updated, "rejected ViewLarge must NOT report mirror_updated");
    let good_bytes = serde_json::to_vec(&session_views(None, 55, "large-ok")).unwrap();
    let mut ok_eff = None;
    cores.a.does(|cx| ok_eff = Some(on_view_large(cx, cores.id_b, g, rev(9, 2), &good_bytes)));
    assert!(ok_eff.unwrap().mirror_updated, "valid ViewLarge must report mirror_updated even with 0 released results");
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
                folder: FileArg::new("@0123456789abcdef0123456789abcdef").unwrap(),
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

/// P1 #16: terminal `InputStream` binds `on_ack` to `(ConnGen, attach_id)` so stale credits never trim new input,
/// and `OutputStream::on_data` returns credit for complete duplicate chunks so duplicates cannot exhaust the window!
#[test]
fn terminal_input_sequence_and_output_offset_resume_and_credit_isolation() {
    let gen1 = ConnGen::FIRST;
    let gen2 = gen1.next();

    // InputStream: preserves Data vs Report, binds credits to `(ConnGen, attach_id)`, replays only unacked bytes for same run, NEVER replays into replacement child!
    let mut input = InputStream::new();
    assert!(input.push(true, b"early".to_vec()).is_err(), "cannot type before attached");
    assert_eq!(input.on_attached(gen1, 1, "run-1", 0, 0, true), (false, vec![]));

    let c1 = input.push(true, b"hello".to_vec()).unwrap();
    let c2 = input.push(false, b"\x1b[A".to_vec()).unwrap();
    let c3 = input.push(true, b"\n".to_vec()).unwrap();
    assert_eq!((c1.offset, c2.offset, c3.offset), (0, 5, 8));

    // Peer acks first 3 bytes ("hel") via Credit on current attachment `(gen1, 1)`.
    assert!(input.on_ack(gen1, 1, 3));
    // Reconnect on SAME run under new attachment `(gen2, 2)` with input=5 ("hello" already taken):
    let (replaced, replay) = input.on_attached(gen2, 2, "run-1", 5, 0, true);
    assert!(!replaced);
    assert_eq!(replay.len(), 2);
    assert!(!replay[0].by_user && replay[0].offset == 5 && replay[0].bytes == b"\x1b[A");
    assert!(replay[1].by_user && replay[1].offset == 8 && replay[1].bytes == b"\n");

    // P1 #16: Stale credit from prior attachment `(gen1, 1)` MUST be ignored and MUST NOT trim newly queued input!
    assert!(!input.on_ack(gen1, 1, 100), "stale input credit from prior attachment must be ignored");
    assert_eq!(input.acked_offset(), 5);
    assert_eq!(input.unacked_len(), 2);

    // Refused count advances -> remaining unacked input was refused and MUST NOT replay!
    let (replaced, replay) = input.on_attached(gen2, 3, "run-1", 5, 1, true);
    assert!(!replaced && replay.is_empty());

    // Push more input, then child is replaced ("run-2") -> MUST drop unacked input and report replaced=true!
    let _ = input.push(true, b"rm -rf /tmp/x\n".to_vec()).unwrap();
    let (replaced, replay) = input.on_attached(gen2, 4, "run-2", 0, 0, true);
    assert!(replaced, "replacement child must be detected");
    assert!(replay.is_empty(), "must never replay input into a replacement child");

    // OutputStream: deduplicates overlaps, returns credit on complete duplicates, detects gaps, resets on snapshot, isolates credit by (ConnGen, attach_id)!
    let mut out = OutputStream::new(gen1, 1);
    assert_eq!(out.on_data(gen1, 1, 0, b"abcde"), OutputTake::Bytes(b"abcde".to_vec()));
    assert_eq!(out.take_credit(gen1, 1), 5);
    // P1 #16: Complete duplicate MUST still return credit (peer spent 3 bytes of credit sending it!).
    assert_eq!(out.on_data(gen1, 1, 0, b"abc"), OutputTake::Duplicate);
    assert_eq!(out.take_credit(gen1, 1), 3, "complete duplicate must conserve/return credit");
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
                    // Valid full view on current gen (non-decreasing rev).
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

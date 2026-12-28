//! R3 proofs: one active connection generation (`ConnGen`) monotonic across removal/re-pair,
//! frozen mirror on disconnect, bounded request slots owning barrier & probe (zero barrier-full deadlock),
//! contiguous `received` serials & bounded `completed`, full `view_rev` barrier across cuts/rollbacks/restarts,
//! same-link backwards `ViewFull` rejection, view bounds & 30 s full retry,
//! full incoming boundary enforcement (`told_by`, `ids_in_reply`, all 4 `PathReply` commands live & recovered,
//! nested job `last.blocked`/`last.opened` host paths in full/large/delta views),
//! transition-derived `News::{MirrorUpdated, Disconnected}`, and terminal input/output credit isolation.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::{Caller, Placement},
    command::{
        Command, CommandName, Replied,
        automation::{BlockedAction, JobRow, JobSetLimits, OpenedByRun, RunRow, RunStatus},
        desk::{AnsweredRequest, Done, FolderProject, MachineRemove, MachineSetEnabled, NewProject, PathReply, ProjectAdd, ProjectReply, RequestOutcome, RequestOutcomeReply, SettingSet},
        files::{FileCreate, FileCreateFolder, FileMove, FileRestore},
    },
    error::{ErrorCode, Refusal},
    hello::{Again, CoreInfo, Refused, Welcome},
    id::{AskId, ClientId, JobId, MachineId, ProjectId, RequestId, RunId, SessionId, StoreEpoch, TrashId},
    limits::VIEWS_BYTES_MAX,
    message::{ClientMessage, CoreMessage, Final, Finally, Finished, NeedsConfirmation, Pending, ResultMessage, Said, WithReply},
    number::{Count, Serial},
    settings::Setting,
    table::Table,
    text::{FileArg, HostPath, Sha256, Text, Wall},
    version::PROTOCOL,
    view::{JobsView, MachineStart, MachineState, Mark, ProjectRow, SessionRow, StartView, ViewDelta, ViewFull, ViewRev, Views},
};
use proptest::prelude::*;

use super::{TwoCores, confirm_ok, line};
use crate::{
    engine::{io::Event, testing::Ends},
    machines::{
        COMPLETED_MAX, ConnGen, FULL_RETRY_WAIT, GateAction, IN_FLIGHT_MAX, InputStream, MIRROR_DELTA_BUDGET_MAX, News, OpenPhase, OutputStream, OutputTake, RECONNECT_AFTER, RequestResume, SlotState,
        ViewGate, adopt_connection, current_gen, dispatch_on_link, is_current_gen, link_state, on_core_message, on_disconnect, on_view_large, take_test_news, views_of,
    },
};

fn count(n: u64) -> Count {
    Count::new(n).unwrap()
}

pub(super) fn rev(epoch: u64, r: u64) -> ViewRev {
    ViewRev { epoch: Serial::new(epoch).unwrap(), rev: count(r) }
}

fn req(epoch: u64, seq: u64) -> RequestId {
    RequestId { epoch: StoreEpoch(epoch), client: 7, seq: seq.into() }
}

fn ok_final() -> Final {
    Final::Ok(WithReply { reply: deckhand_protocol::json::Typed::of(&Done {}) })
}

pub(super) fn session_views(machine: Option<MachineId>, id: u64, title: &str) -> Views {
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

pub(super) fn make_welcome(machine: MachineId, epoch: u64, store_epoch: u64, again: Option<Again>) -> Welcome {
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

pub(super) fn jobs_view_with_last(blocked_folder: Option<HostPath>, opened_folder: Option<HostPath>) -> Views {
    let run = RunRow {
        run: RunId::named("run-1").unwrap(),
        status: RunStatus::Ok,
        started: Wall::at(10),
        read: false,
        scheduled: None,
        ended: None,
        headline: None,
        needs_you: None,
        handled: None,
        cost_usd: None,
        turns: None,
        tokens: None,
        exit: None,
        blocked: blocked_folder.map(|f| vec![BlockedAction { tool: line("bash"), command: Text::new("ls").unwrap(), sha256: Sha256([0u8; 32]), folder: Some(f) }]),
        opened: opened_folder.map(|f| vec![OpenedByRun { folder: Some(f), project: None, session: None, conversation: None }]),
        handoff: None,
        steps: None,
        agent: None,
    };
    let job = JobRow {
        job: JobId::named("job-1").unwrap(),
        name: line("nightly"),
        schedule: line("0 9 * * *"),
        schedule_words: line("Every day at 9:00"),
        enabled: true,
        paused: false,
        queued: false,
        unread: Count::default(),
        placement: Placement::Host,
        owner: None,
        owner_name: None,
        owner_folder: None,
        owner_unknown: None,
        next: None,
        last: Some(run),
        current: None,
        recent: None,
        paused_why: None,
        broken: None,
        warnings: None,
        path: None,
        folder: None,
        project: None,
        note: None,
    };
    Views {
        jobs: Some(JobsView {
            jobs: vec![job],
            broken: vec![],
            paused: false,
            unread: Count::default(),
            limits: JobSetLimits {
                run_usd: None,
                run_seconds: Some(60),
                run_turns: Some(10),
                day_usd: Some(1.0),
                week_usd: None,
                month_usd: Some(10.0),
                at_once: Some(1),
                same_call: None,
                silent_seconds: None,
                failures: None,
            },
            no_folder: None,
            limit_reached: None,
        }),
        ..Views::default()
    }
}

#[test]
fn stale_connection_messages_and_late_close_are_completely_ignored() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    let gen1 = cores.connect_a_to_b();
    assert_eq!(current_gen(cores.a.model(), cores.id_b), Some(gen1));
    assert!(is_current_gen(cores.a.model(), cores.id_b, gen1));

    let gen2 = cores.connect_a_to_b();
    assert!(gen2 > gen1);
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen1));
    assert!(is_current_gen(cores.a.model(), cores.id_b, gen2));

    let stale_view = CoreMessage::ViewFull(ViewFull { at: rev(99, 99), views: session_views(None, 777, "stale") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, stale_view, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored, "stale connection message must be ignored");
    assert!(!eff.mirror_updated);
    assert!(views_of(cores.a.model(), cores.id_b).and_then(|v| v.sessions.as_ref()).is_none_or(|t| !t.0.keys().any(|k| k.local.get() == 777)));

    let applied = cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, gen1, MachineState::Offline, Some(line("old dropped")), None))).unwrap();
    assert!(!applied, "stale connection close must be ignored");
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));
    assert_eq!(current_gen(cores.a.model(), cores.id_b), Some(gen2));

    let cmd = SettingSet { setting: Setting::DimPanes(false) }.into();
    let err = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, gen1, cmd)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Stale);
}

#[test]
fn disconnected_and_removed_connection_generations_cannot_regain_ownership() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    let gen1 = cores.connect_a_to_b();
    let initial = CoreMessage::ViewFull(ViewFull { at: rev(10, 1), views: session_views(None, 10, "before-cut") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, initial, 200).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);

    cores.cut_a_to_b();
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen1));
    assert_eq!(current_gen(cores.a.model(), cores.id_b), None);

    let delayed_view = CoreMessage::ViewFull(ViewFull { at: rev(10, 2), views: session_views(None, 999, "mutated-after-cut") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, delayed_view, 200).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored);
    assert!(!eff.mirror_updated);
    assert!(views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 10u64)));
    assert!(!views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 999u64)));

    let gen2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    assert!(gen2 > gen1);
    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: false });
    let _ = cores.a.answer(&mut cores.win_a);
    assert!(!is_current_gen(cores.a.model(), cores.id_b, gen2));
    let delayed_welcome = CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None));
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen2, delayed_welcome, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored, "delayed Welcome on disabled/disconnected link must be ignored");
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));

    cores.a.asks(&mut cores.win_a, MachineSetEnabled { on: true });
    let _ = cores.a.answer(&mut cores.win_a);
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    cores.b.asks(&mut cores.win_b, MachineRemove { machine: cores.id_a });
    confirm_ok(&mut cores.b, &mut cores.win_b);
    cores.pair_both();

    let gen_after_repair = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    assert!(gen_after_repair > gen2, "ConnGen must strictly increase across removal and re-pairing: {gen_after_repair:?} <= {gen2:?}");
    assert!(!cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, gen2, MachineState::Offline, Some(line("pre-removal")), None))).unwrap());
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen2, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();
    assert!(eff.ignored);
}

#[test]
fn disconnect_freezes_picture_and_only_remove_clears_it() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let gen1 = cores.connect_a_to_b();

    let full = CoreMessage::ViewFull(ViewFull { at: rev(10, 1), views: session_views(None, 42, "running work") });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, gen1, full, 256).map_err(|v| v.0)).unwrap();
    assert!(!eff.ignored);
    assert!(eff.mirror_updated);
    assert!(views_of(cores.a.model(), cores.id_b).unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    cores.cut_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));
    let frozen = views_of(cores.a.model(), cores.id_b).expect("disconnect must keep frozen picture");
    assert!(frozen.sessions.as_ref().unwrap().0.contains_key(&SessionId::on(cores.id_b, 42u64)));

    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    assert!(views_of(cores.a.model(), cores.id_b).is_none());
    assert!(link_state(cores.a.model(), cores.id_b).is_none());
}

#[test]
fn lost_link_after_dispatch_means_uncertain_never_offline_or_resent_under_new_id() {
    let peer = MachineId([9; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let gen1 = ConnGen::FIRST;
    let now = Moment(1_000);
    resume.on_welcome(gen1, &make_welcome(peer, 1, 10, None)).unwrap();

    let cmd = SettingSet { setting: Setting::DimPanes(false) }.into();
    let (id1, _) = resume.dispatch(gen1, cmd).unwrap();
    assert_eq!(id1, req(10, 1));
    assert!(matches!(resume.slots().get(&id1).unwrap().state, SlotState::Open { phase: OpenPhase::Dispatched(g), .. } if g == gen1));

    // Link drops before any answer arrives -> slot becomes Uncertain, NEVER completed/offline, NEVER resent!
    resume.on_disconnect(gen1);
    assert!(matches!(resume.slots().get(&id1).unwrap().state, SlotState::Open { phase: OpenPhase::Uncertain, .. }));
    assert!(!resume.is_completed(id1));

    // Peer restarts (welcome without `again`): resume asks `request.outcome { request: id1 }` (the ORIGINAL id!).
    let gen2 = gen1.next();
    let probes = resume.on_welcome(gen2, &make_welcome(peer, 2, 11, None)).unwrap();
    assert_eq!(probes.len(), 1);
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!("expected request.outcome probe") };
    assert_ne!(probe_req.id, id1);
    assert_eq!(probe_req.command, RequestOutcome { request: id1 }.into());

    // Even if a `Finished` arrives without its earlier `Pending`, it is accepted cleanly via unified `on_answer`!
    let (id2, _) = resume.dispatch(gen2, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let batch = resume.on_answer(gen2, Finished { id: id2, serial: count(1), needs: rev(2, 1), answer: ok_final() }, now, |_| true).unwrap();
    assert_eq!(batch.released.len(), 1);
    assert_eq!(batch.released[0].id, id2);
    assert!(batch.send.iter().any(|m| matches!(m, ClientMessage::Received(_))));
    assert!(resume.is_completed(id2));
    resume.check();
}

/// Finding 4: repeated open-link replacements never exceed 1 active probe per unresolved target,
/// prior probe IDs survive advertised replay without triggering `PeerViolation`, and automatic probes
/// triggered at replay completion are NEVER dropped by the single inbound API!
#[test]
fn replay_probes_unreceived_requests_caps_active_probes_at_one_per_slot_and_never_drops_probes() {
    let peer = MachineId([9; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let now = Moment(1_000);
    let g1 = ConnGen::FIRST;
    resume.on_welcome(g1, &make_welcome(peer, 1, 10, None)).unwrap();

    // Case 1: dispatch r1 and r2; peer received r1 (serial 1) but NEVER received r2!
    let (r1, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    let (r2, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();

    // Replace open connection WITHOUT calling on_disconnect first.
    let g2 = g1.next();
    let probes = resume.on_welcome(g2, &make_welcome(peer, 1, 10, Some(Again { after: count(0), up_to: count(1) }))).unwrap();
    assert!(probes.is_empty(), "waits for replay up to serial 1");
    assert!(matches!(resume.slots().get(&r1).unwrap().state, SlotState::Open { phase: OpenPhase::Uncertain, .. }));
    assert!(matches!(resume.slots().get(&r2).unwrap().state, SlotState::Open { phase: OpenPhase::Uncertain, .. }));

    // Replay delivers serial 1 (r1): `received` reaches `up_to == 1` -> MUST return BOTH `Received` AND probe for r2!
    let batch = resume.on_answer(g2, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }, now, |_| true).unwrap();
    assert_eq!(batch.released.len(), 1);
    assert_eq!(batch.released[0].id, r1);
    assert!(batch.send.iter().any(|m| matches!(m, ClientMessage::Received(_))));
    let probe_req = batch
        .send
        .iter()
        .find_map(|m| match m {
            ClientMessage::Command(req) => Some(req.clone()),
            _ => None,
        })
        .expect("reaching replay up_to must automatically emit probe for remaining Uncertain r2");
    assert_eq!(probe_req.command, RequestOutcome { request: r2 }.into());
    assert_eq!(resume.active_probe_count(), 1);

    // Case 2: Second cut AFTER peer answered `probe_req` at serial 2, BEFORE hub received serial 2!
    resume.on_disconnect(g2);
    let g3 = g2.next();
    let probes3 = resume.on_welcome(g3, &make_welcome(peer, 1, 10, Some(Again { after: count(1), up_to: count(2) }))).unwrap();
    assert!(probes3.is_empty(), "keeps prior probe id during replay");
    assert_eq!(resume.active_probe_count(), 1);

    // Peer replays serial 2 = answer to `probe_req` (`NotRun`) -> matches slot's prior probe cleanly!
    let probe_reply = RequestOutcomeReply::NotRun(deckhand_protocol::command::desk::NoAnswer {});
    let batch_probe = resume
        .on_answer(g3, ResultMessage { id: probe_req.id, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&probe_reply) }) }, now, |_| true)
        .expect("replayed probe answer must match prior slot probe");
    assert!(matches!(batch_probe.reconciled.as_slice(), [(t, RequestOutcomeReply::NotRun(_))] if *t == r2));
    assert!(!resume.slots().contains_key(&r2));
    assert_eq!(resume.active_probe_count(), 0);

    // Case 3: Repeated open-link replacements (20x in a row!) with 1 unresolved target MUST NEVER exceed 1 active probe!
    let (r3, _) = resume.dispatch(g3, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    let mut cur_gen = g3;
    for _ in 0..20 {
        cur_gen = cur_gen.next();
        let probes = resume.on_welcome(cur_gen, &make_welcome(peer, 1, 10, Some(Again { after: count(2), up_to: count(2) }))).unwrap();
        assert_eq!(probes.len(), 1, "each replacement with no replay issues at most 1 probe for r3");
        assert_eq!(resume.active_probe_count(), 1, "active probes never exceed 1 per unresolved slot");
        resume.check();
    }
    let _ = r3;
}

/// Finding 2 (actual capacity property): **255 held finals + 1 pending/confirmation + `Finished`**,
/// with cuts before & after completion, replay before first whole view, and hub restart — ALL 256
/// terminals release once, and ONLY the 257th dispatch gets `QueueFull`!
#[test]
fn full_capacity_255_held_plus_pending_and_finished_never_deadlocks_across_cuts_replay_and_restart() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g1 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();

    let mut all_ids = Vec::with_capacity(IN_FLIGHT_MAX);
    // 1. Dispatch 255 requests and hold ALL 255 finals behind missing views (rev 101..=355).
    for i in 1..=(IN_FLIGHT_MAX as u64 - 1) {
        let (id, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap();
        let res = ResultMessage { id, serial: count(i), needs: rev(1, i + 100), result: Said::Final(Finally { answer: ok_final() }) };
        let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Result(res), 64).map_err(|v| v.0)).unwrap();
        assert!(eff.released.is_empty(), "held behind missing view");
        all_ids.push(id);
    }

    // 2. Dispatch the 256th request (fills IN_FLIGHT_MAX = 256).
    let (id_256, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(false) }.into())).unwrap();
    all_ids.push(id_256);

    // 3. ONLY the 257th dispatch is refused with `QueueFull`!
    let err = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap_err();
    assert_eq!(err.code(), ErrorCode::QueueFull);

    // 4. The 256th slot receives `Pending` AND `NeedsConfirmation` behind missing views -> mutates its EXISTING slot (ZERO QueueFull!).
    let pend_256 = ResultMessage { id: id_256, serial: count(256), needs: rev(1, 400), result: Said::Pending(Pending {}) };
    let eff_pend = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Result(pend_256), 64).map_err(|v| v.0)).unwrap();
    assert!(eff_pend.pending.is_empty());

    // 5. Cut link BEFORE `Finished` arrives, reconnect on g2, and replay `Finished` BEFORE g2's first whole view!
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, g1, MachineState::Offline, Some(line("cut before finished")), None);
    });
    let g2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores
        .a
        .tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, Some(Again { after: count(256), up_to: count(257) }))), 128).map_err(|v| v.0))
        .unwrap();

    // Legitimate `Finished` for id_256 arrives BEFORE first whole view -> MUST succeed (mutates slot 256 in place)!
    let fin_256 = Finished { id: id_256, serial: count(257), needs: rev(1, 401), answer: ok_final() };
    let eff_fin = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::Finished(fin_256), 64).map_err(|v| v.0)).unwrap();
    assert!(eff_fin.released.is_empty(), "still waiting for g2's first whole view");

    // 6. Cut link AFTER completion AND restart Hub A (`Ends::Killed`) with all 256 held terminals in durable journal!
    cores.a.does(|cx| {
        on_disconnect(cx, cores.id_b, g2, MachineState::Offline, Some(line("cut after finished")), None);
    });
    cores.a.restart(Ends::Killed);
    cores.win_a = cores.a.window();

    // Reconnect on g3 -> first valid whole view MUST release ALL 256 terminals ONCE in arrival order!
    let g3 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let eff_w3 = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g3, CoreMessage::Welcome(make_welcome(cores.id_b, 2, 2, None)), 128).map_err(|v| v.0)).unwrap();
    assert_eq!(eff_w3.send.len(), 1, "all 256 slots are already HeldTerminal -> only view.subscribe, zero probes!");

    let eff_full =
        cores.a.tries(|cx| on_core_message(cx, cores.id_b, g3, CoreMessage::ViewFull(ViewFull { at: rev(2, 1), views: session_views(None, 1, "recovered") }), 256).map_err(|v| v.0)).unwrap();
    assert!(eff_full.mirror_updated);
    let released_ids: Vec<RequestId> = eff_full.released.iter().map(|r| r.id).collect();
    assert_eq!(released_ids, all_ids, "all 256 terminals must release once in exact arrival order");

    // Capacity is completely freed: dispatching again succeeds!
    assert!(cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g3, SettingSet { setting: Setting::DimPanes(true) }.into())).is_ok());

    // Bound check on live `completed`: completing COMPLETED_MAX + 50 requests keeps `completed_len() == COMPLETED_MAX`.
    let peer = MachineId([8; 8]);
    let mut resume = RequestResume::new(peer, ClientId(9));
    resume.on_welcome(ConnGen::FIRST, &make_welcome(peer, 1, 1, None)).unwrap();
    for i in 1..=(COMPLETED_MAX as u64 + 50) {
        let (rid, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
        let _ = resume.on_answer(ConnGen::FIRST, ResultMessage { id: rid, serial: count(i), needs: rev(1, i), result: Said::Final(Finally { answer: ok_final() }) }, Moment(0), |_| true).unwrap();
    }
    assert_eq!(resume.completed_len(), COMPLETED_MAX);
    resume.check();
}

#[test]
fn contiguous_received_serials_dedup_and_peer_violations() {
    let peer = MachineId([5; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let conn_gen = ConnGen::FIRST;
    let now = Moment(1_000);
    let w = make_welcome(peer, 1, 1, None);
    resume.on_welcome(conn_gen, &w).unwrap();
    assert!(resume.on_welcome(conn_gen, &w).is_err(), "second welcome on same link is violation");

    let (r1, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let (r2, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();

    // Serial 2 arrives before serial 1 -> contiguous `received` stays 0.
    let b2 = resume.on_answer(conn_gen, ResultMessage { id: r2, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: ok_final() }) }, now, |_| true).unwrap();
    assert_eq!(b2.released.len(), 1);
    assert!(b2.send.is_empty(), "must not ack serial 2 while serial 1 is missing");
    assert_eq!(resume.received().get(), 0);

    // Serial 1 arrives -> contiguous watermark jumps to 2!
    let b1 = resume.on_answer(conn_gen, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }, now, |_| true).unwrap();
    assert_eq!(b1.released.len(), 1);
    assert_eq!(b1.send, vec![ClientMessage::Received(deckhand_protocol::message::Received { serial: count(2) })]);
    assert_eq!(resume.received().get(), 2);

    // Duplicate delivery of r1 is ignored cleanly.
    let dup = resume.on_answer(conn_gen, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: ok_final() }) }, now, |_| true).unwrap();
    assert!(dup.duplicate);

    // Answer for unknown request id is a peer violation AND does not advance `received`!
    let bogus = ResultMessage { id: req(1, 999), serial: count(3), needs: rev(1, 3), result: Said::Final(Finally { answer: ok_final() }) };
    assert!(resume.on_answer(conn_gen, bogus, now, |_| true).is_err());
    assert_eq!(resume.received().get(), 2);

    // Welcome with `again.after > our_received` and `after == up_to` adopts `after` and probes immediately!
    let (r3, _) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let _ = resume.on_answer(conn_gen, ResultMessage { id: r3, serial: count(3), needs: rev(1, 3), result: Said::Pending(Pending {}) }, now, |_| true).unwrap();
    resume.on_disconnect(conn_gen);
    let gen2 = conn_gen.next();
    let probes = resume.on_welcome(gen2, &make_welcome(peer, 1, 1, Some(Again { after: count(10), up_to: count(10) }))).unwrap();
    assert_eq!(resume.received().get(), 10);
    assert_eq!(probes.len(), 1);
}

#[test]
fn nonfinal_and_untold_reconciled_outcomes_pass_through_view_rev_barrier() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g1 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();

    let v10 = session_views(None, 1, "v10");
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::ViewFull(ViewFull { at: rev(1, 10), views: v10.clone() }), 128).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);

    let (id_ask, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(true) }.into())).unwrap();
    let ask_msg = CoreMessage::Result(ResultMessage {
        id: id_ask,
        serial: count(1),
        needs: rev(1, 11),
        result: Said::NeedsConfirmation(NeedsConfirmation { ask: AskId::here(7), summary: Text::new("proceed?").unwrap(), may_cancel: true, token: None, detail: None }),
    });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, ask_msg, 128).map_err(|v| v.0)).unwrap();
    assert!(eff.confirmations.is_empty());

    let (id_pend, _) = cores.a.tries(|cx| dispatch_on_link(cx, cores.id_b, g1, SettingSet { setting: Setting::DimPanes(false) }.into())).unwrap();
    let pend_msg = CoreMessage::Result(ResultMessage { id: id_pend, serial: count(2), needs: rev(1, 11), result: Said::Pending(Pending {}) });
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, pend_msg, 64).map_err(|v| v.0)).unwrap();
    assert!(eff.pending.is_empty());

    let v11 = session_views(None, 1, "v11");
    let d11 = ViewDelta { after: count(10), at: rev(1, 11), moved: v10.diff(&v11).unwrap() };
    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::ViewDelta(d11), 64).map_err(|v| v.0)).unwrap();
    assert!(eff.mirror_updated);
    assert_eq!(eff.confirmations.len(), 1);
    assert_eq!(eff.confirmations[0].0, id_ask);
    assert_eq!(eff.confirmations[0].1.ask.machine, Some(cores.id_b));
    assert_eq!(eff.pending, vec![id_pend]);

    // Reconciled `Done(Replied::Untold)` also waits behind barrier across reconnect!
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
    assert!(eff.reconciled.is_empty());

    let eff = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g2, CoreMessage::ViewFull(ViewFull { at: rev(2, 5), views: v11 }), 128).map_err(|v| v.0)).unwrap();
    assert_eq!(eff.reconciled.len(), 1);
    assert_eq!(eff.reconciled[0].0, id_pend);
    assert!(matches!(&eff.reconciled[0].1, RequestOutcomeReply::Done(d) if matches!(d.answer.as_ref(), Replied::Untold(n) if n == "future.cmd")));
}

/// Finding 5: live AND recovered replies tag structured IDs, reject pre-tagged third-machine IDs,
/// reject raw local paths in ALL 4 `PathReply` commands (`FileCreate`, `FileCreateFolder`, `FileMove`, `FileRestore`),
/// and `ViewGate` rejects third-machine `start.machines`, local-path `FileArg`, and nested job
/// `last.blocked[].folder` / `last.opened[].folder` host paths in full, large, AND delta views!
#[test]
fn incoming_boundary_enforces_ids_all_four_path_replies_and_nested_job_host_paths() {
    let peer = MachineId([0xB; 8]);
    let third = MachineId([0xC; 8]);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let mut conn_gen = ConnGen::FIRST;
    let now = Moment(1_000);
    resume.on_welcome(conn_gen, &make_welcome(peer, 1, 1, None)).unwrap();

    let handle_arg = FileArg::new("@0123456789abcdef0123456789abcdef").unwrap();
    let add_cmd = || ProjectAdd { what: NewProject::Folder(FolderProject { folder: handle_arg.clone(), machine: None }) }.into();

    // 1. Live ProjectAdd reply tags `ProjectId` with `Some(peer)` and rejects third-machine ID.
    let (r1, _) = resume.dispatch(conn_gen, add_cmd()).unwrap();
    let live_reply = Final::ok::<ProjectAdd>(&ProjectReply { project: ProjectId::here(55) });
    let b1 = resume.on_answer(conn_gen, ResultMessage { id: r1, serial: count(1), needs: rev(1, 1), result: Said::Final(Finally { answer: live_reply }) }, now, |_| true).unwrap();
    let parsed: ProjectReply = b1.released[0].answer.clone().read::<ProjectAdd>().unwrap();
    assert_eq!(parsed.project, ProjectId::on(peer, 55u64));

    let (r_evil, _) = resume.dispatch(conn_gen, add_cmd()).unwrap();
    let evil_reply = Final::ok::<ProjectAdd>(&ProjectReply { project: ProjectId::on(third, 99u64) });
    let err = resume.on_answer(conn_gen, ResultMessage { id: r_evil, serial: count(2), needs: rev(1, 2), result: Said::Final(Finally { answer: evil_reply }) }, now, |_| true).unwrap_err();
    assert_eq!(err.0.code(), ErrorCode::MixedMachines);

    // 2. Recovered `request.outcome` `Done(ProjectAdd)` also tags `ProjectId` with `Some(peer)` and rejects wrong command!
    resume.on_disconnect(conn_gen);
    conn_gen = conn_gen.next();
    let probes = resume.on_welcome(conn_gen, &make_welcome(peer, 2, 2, None)).unwrap();
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!("expected probe") };
    let wrong_cmd = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::SettingSet(Done {})) });
    assert_eq!(
        resume
            .on_answer(conn_gen, ResultMessage { id: probe_req.id, serial: count(1), needs: rev(2, 1), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&wrong_cmd) }) }, now, |_| {
                true
            })
            .unwrap_err()
            .0
            .code(),
        ErrorCode::BadMessage
    );
    let recovered = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(Replied::ProjectAdd(ProjectReply { project: ProjectId::here(77) })) });
    let b2 = resume
        .on_answer(conn_gen, ResultMessage { id: probe_req.id, serial: count(1), needs: rev(2, 1), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&recovered) }) }, now, |_| true)
        .unwrap();
    assert_eq!(b2.released[0].id, r_evil);
    assert_eq!(b2.released[0].answer.clone().read::<ProjectAdd>().unwrap().project, ProjectId::on(peer, 77u64));

    // 3. ALL 4 `PathReply` commands reject raw local paths BOTH live AND recovered via `request.outcome`!
    type PathCase = (CommandName, Command, fn(PathReply) -> Replied);
    let path_commands: [PathCase; 4] = [
        (CommandName::FileCreate, FileCreate { path: handle_arg.clone() }.into(), Replied::FileCreate),
        (CommandName::FileCreateFolder, FileCreateFolder { path: handle_arg.clone() }.into(), Replied::FileCreateFolder),
        (CommandName::FileMove, FileMove { from: handle_arg.clone(), to: handle_arg.clone() }.into(), Replied::FileMove),
        (CommandName::FileRestore, FileRestore { trash: TrashId::here(1) }.into(), Replied::FileRestore),
    ];
    let bad_path_reply = PathReply { path: FileArg::new("/Users/victim/secret.txt").unwrap() };
    let good_path_reply = PathReply { path: FileArg::new("@0123456789abcdef0123456789abcdef/ok.txt").unwrap() };

    let mut serial = 2u64;
    for (name, cmd, wrap) in path_commands {
        let (rid, _) = resume.dispatch(conn_gen, cmd).unwrap();
        // Live rejection of raw local path (slot & serial remain untouched!).
        let live_bad = Final::Ok(WithReply { reply: deckhand_protocol::json::Typed::of(&bad_path_reply) });
        let err = resume.on_answer(conn_gen, ResultMessage { id: rid, serial: count(serial), needs: rev(2, serial), result: Said::Final(Finally { answer: live_bad }) }, now, |_| true).unwrap_err();
        assert_eq!(err.0.code(), ErrorCode::BadMessage, "live {name:?} PathReply must reject raw local path");

        // Disconnect + reconnect so the same slot reconciles via `request.outcome`!
        resume.on_disconnect(conn_gen);
        conn_gen = conn_gen.next();
        let probes = resume.on_welcome(conn_gen, &make_welcome(peer, 3, 2, None)).unwrap();
        let ClientMessage::Command(pr) = &probes[0] else { panic!("expected probe") };
        serial = 1;
        let rec_bad = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(wrap(bad_path_reply.clone())) });
        let err = resume
            .on_answer(conn_gen, ResultMessage { id: pr.id, serial: count(serial), needs: rev(3, serial), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&rec_bad) }) }, now, |_| {
                true
            })
            .unwrap_err();
        assert_eq!(err.0.code(), ErrorCode::BadMessage, "recovered {name:?} PathReply must reject raw local path");

        // Safe remote handle succeeds cleanly!
        let rec_ok = RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(wrap(good_path_reply.clone())) });
        let ok = resume
            .on_answer(conn_gen, ResultMessage { id: pr.id, serial: count(serial), needs: rev(3, serial), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&rec_ok) }) }, now, |_| {
                true
            })
            .unwrap();
        assert_eq!(ok.released[0].id, rid);
        serial += 1;
    }

    // 4. `ViewGate` rejects `start.machines`, local `FileArg`, AND nested job `last.blocked[].folder` / `last.opened[].folder`
    // in FULL, LARGE, and DELTA views!
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let bad_start =
        Views { start: Some(StartView { everywhere: vec![], projects: vec![], machines: Some(vec![MachineStart { machine: third, rows: vec![] }]), last: None, installer: None }), ..Views::default() };
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: bad_start }, 128, now), GateAction::Skip);

    let secret_host = HostPath::new("/Users/victim/private").unwrap();
    let bad_blocked = jobs_view_with_last(Some(secret_host.clone()), None);
    let bad_opened = jobs_view_with_last(None, Some(secret_host));
    let clean_jobs = jobs_view_with_last(None, None);

    // Full view rejection:
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 2), views: bad_blocked.clone() }, 512, now), GateAction::Skip);
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 3), views: bad_opened.clone() }, 512, now), GateAction::Skip);

    // Large view rejection:
    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 4), &serde_json::to_vec(&bad_blocked).unwrap(), now), GateAction::Skip);
    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 5), &serde_json::to_vec(&bad_opened).unwrap(), now), GateAction::Skip);

    // Clean full view applies, then Delta view carrying `last.blocked[].folder` or `last.opened[].folder` is rejected!
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 6), views: clean_jobs.clone() }, 512, now), GateAction::Applied { whole: true });
    let d_blocked = ViewDelta { after: count(6), at: rev(1, 7), moved: clean_jobs.diff(&bad_blocked).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d_blocked, 256), GateAction::RequestFull);

    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 8), views: clean_jobs.clone() }, 512, now), GateAction::Applied { whole: true });
    let d_opened = ViewDelta { after: count(8), at: rev(1, 9), moved: clean_jobs.diff(&bad_opened).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d_opened, 256), GateAction::RequestFull);

    // Local-path `FileArg` in views:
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
        assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 10), views: bad_views }, 128, now), GateAction::Skip, "{bad_folder} must be rejected");
    }
    gate.check();
}

/// Finding 8: `News::MirrorUpdated` is emitted strictly from `GateAction::Applied` (NEVER on `Welcome`),
/// and `Refused`, explicit `on_disconnect`, and heartbeat timeout each emit `News::Disconnected` ONCE,
/// while stale/late closes emit NOTHING!
#[test]
fn news_mirror_updated_strictly_from_applied_views_and_disconnected_once_across_all_paths() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let _ = take_test_news();

    // 1. Adopt + Welcome: emits Connected, NEVER MirrorUpdated!
    let g1 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = take_test_news();
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::Welcome(make_welcome(cores.id_b, 1, 1, None)), 128).map_err(|v| v.0)).unwrap();
    let news_welcome = take_test_news();
    assert!(!news_welcome.iter().any(|n| matches!(n, News::MirrorUpdated(..))), "Welcome must NEVER emit MirrorUpdated: {news_welcome:?}");

    // 2. ViewFull Applied -> emits MirrorUpdated once!
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, CoreMessage::ViewFull(ViewFull { at: rev(1, 1), views: session_views(None, 1, "ok") }), 128).map_err(|v| v.0)).unwrap();
    assert_eq!(take_test_news(), vec![News::MirrorUpdated(cores.id_b, g1)]);

    // 3. Inbound `Refused` -> emits Disconnected ONCE; subsequent late `on_disconnect` for g1 emits NOTHING!
    let refused_msg = CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: Refusal::new(ErrorCode::NotAccepting, "nope") });
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g1, refused_msg, 64).map_err(|v| v.0)).unwrap();
    assert_eq!(take_test_news(), vec![News::Disconnected(cores.id_b, g1, MachineState::Refused)]);
    assert!(!cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, g1, MachineState::Offline, None, None))).unwrap());
    assert!(take_test_news().is_empty(), "late close after Refused must emit nothing");

    // 4. Explicit close -> emits Disconnected ONCE; second close emits NOTHING!
    let g2 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = take_test_news();
    assert!(cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, g2, MachineState::Offline, Some(line("closed")), None))).unwrap());
    assert_eq!(take_test_news(), vec![News::Disconnected(cores.id_b, g2, MachineState::Offline)]);
    assert!(!cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, g2, MachineState::Offline, None, None))).unwrap());
    assert!(take_test_news().is_empty(), "duplicate close must emit nothing");

    // 5. Heartbeat timeout -> emits Disconnected ONCE + ReconnectDue; late close emits NOTHING!
    let g3 = cores.a.tries(|cx| adopt_connection(cx, cores.id_b)).unwrap().0;
    let _ = cores.a.tries(|cx| on_core_message(cx, cores.id_b, g3, CoreMessage::Welcome(make_welcome(cores.id_b, 2, 1, None)), 128).map_err(|v| v.0)).unwrap();
    let _ = take_test_news();
    cores.a.there.0.borrow_mut().now += RECONNECT_AFTER.as_millis() as u64;
    cores.a.turn(Event::Deadline);
    let timeout_news = take_test_news();
    assert_eq!(timeout_news.iter().filter(|n| matches!(n, News::Disconnected(m, g, MachineState::Reconnecting) if *m == cores.id_b && *g == g3)).count(), 1, "{timeout_news:?}");
    assert!(!cores.a.tries(|cx| Ok(on_disconnect(cx, cores.id_b, g3, MachineState::Offline, None, None))).unwrap());
    assert!(take_test_news().is_empty(), "late close after timeout must emit nothing");
}

#[test]
fn view_rev_barrier_holds_same_link_and_old_link_results_across_rollback() {
    let peer = MachineId([3; 8]);
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let mut resume = RequestResume::new(peer, ClientId(7));
    let now = Moment(1_000);
    resume.on_welcome(ConnGen::FIRST, &make_welcome(peer, 5, 1, None)).unwrap();

    let v1 = session_views(None, 1, "one");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(5, 10), views: v1.clone() }, 200, now), GateAction::Applied { whole: true });

    // Result needing (5, 11) arrives before delta 11 -> held inside slot!
    let (id1, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let b1 = resume.on_answer(ConnGen::FIRST, ResultMessage { id: id1, serial: count(1), needs: rev(5, 11), result: Said::Final(Finally { answer: ok_final() }) }, now, |c| gate.covers(c)).unwrap();
    assert!(b1.released.is_empty());
    assert_eq!(resume.held_terminal_count(), 1);

    // Result needing (5, 10) is already covered -> released immediately!
    let (id0, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(false) }.into()).unwrap();
    let b0 = resume.on_answer(ConnGen::FIRST, ResultMessage { id: id0, serial: count(2), needs: rev(5, 10), result: Said::Final(Finally { answer: ok_final() }) }, now, |c| gate.covers(c)).unwrap();
    assert_eq!(b0.released.len(), 1);
    assert_eq!(b0.released[0].id, id0);

    // Delta advancing to (5, 11) releases id1!
    let v2 = session_views(None, 1, "two");
    let delta = ViewDelta { after: count(10), at: rev(5, 11), moved: v1.diff(&v2).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, delta, 100), GateAction::Applied { whole: false });
    let drained = resume.drain_covered(|c| gate.covers(c));
    assert_eq!(drained.released.len(), 1);
    assert_eq!(drained.released[0].id, id1);
    assert_eq!(resume.held_terminal_count(), 0);

    // Same-link backwards ViewFull (5, 9) < (5, 11) is rejected!
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(5, 9), views: v1.clone() }, 200, now), GateAction::Skip);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "two");

    // Hold a result needing (5, 20), cut link, reconnect on gen2, roll back peer ViewRev to (2, 1)!
    let (id_old, _) = resume.dispatch(ConnGen::FIRST, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let _ = resume.on_answer(ConnGen::FIRST, ResultMessage { id: id_old, serial: count(3), needs: rev(5, 20), result: Said::Final(Finally { answer: ok_final() }) }, now, |c| gate.covers(c)).unwrap();
    assert_eq!(resume.held_terminal_count(), 1);

    resume.on_disconnect(ConnGen::FIRST);
    gate.on_disconnect();
    let gen2 = ConnGen::FIRST.next();
    gate.adopt_connection(gen2);
    resume.on_welcome(gen2, &make_welcome(peer, 2, 1, None)).unwrap();

    let bad_early_delta = ViewDelta { after: count(11), at: rev(5, 25), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(gen2, bad_early_delta, 100), GateAction::RequestFull);
    assert_eq!(resume.held_terminal_count(), 1);

    // First whole view of gen2 releases id_old regardless of rolled-back rev (2, 1) < (5, 20)!
    assert_eq!(gate.take_full(gen2, ViewFull { at: rev(2, 1), views: v2 }, 200, now), GateAction::Applied { whole: true });
    let drained2 = resume.drain_covered(|c| gate.covers(c));
    assert_eq!(drained2.released.len(), 1);
    assert_eq!(drained2.released[0].id, id_old);
    assert_eq!(resume.held_terminal_count(), 0);
    gate.check();
    resume.check();
}

#[test]
fn broken_view_stream_freezes_only_its_current_generation_until_a_whole_retry() {
    use crate::machines::{LinkEffect, on_view_broken, take_pending_effects};
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let machine = cores.id_b;
    let old = cores.connect_a_to_b();
    let live = cores.connect_a_to_b();
    let at = |n| ViewRev { epoch: Serial::MAX, rev: count(n) };
    let full = |n, views| CoreMessage::ViewFull(ViewFull { at: at(n), views });
    let delta = |n, before: &Views, after: &Views| CoreMessage::ViewDelta(ViewDelta { at: at(n), after: count(n - 1), moved: before.diff(after).unwrap() });
    let a = session_views(None, 1, "first");
    let b = session_views(None, 1, "second");
    let send = |cores: &mut TwoCores, msg| cores.a.tries(|cx| on_core_message(cx, machine, live, msg, 128).map_err(|e| e.0)).unwrap();
    assert!(send(&mut cores, full(1, a.clone())).mirror_updated);
    cores.a.does(|cx| on_view_broken(cx, machine, old));
    assert!(send(&mut cores, delta(2, &a, &b)).mirror_updated);
    cores.a.does(|cx| on_view_broken(cx, machine, live));
    let ignored = send(&mut cores, delta(3, &b, &a));
    assert!(!ignored.mirror_updated && ignored.send.is_empty());
    assert_eq!(views_of(cores.a.model(), machine), Some(&session_views(Some(machine), 1, "second")));
    for second in 1..=FULL_RETRY_WAIT.as_secs() {
        cores.a.there.0.borrow_mut().now += 1_000;
        send(&mut cores, CoreMessage::Pong(deckhand_protocol::message::Pong { n: count(second) }));
        cores.a.turn(Event::Deadline);
        if second < FULL_RETRY_WAIT.as_secs() {
            assert!(!crate::machines::has_pending_effects(cores.a.model()));
        }
    }
    assert_eq!(cores.a.tries(|cx| Ok(take_pending_effects(cx, machine))).unwrap(), vec![LinkEffect::SubscribeWhole { machine, conn_gen: live }]);
    assert!(send(&mut cores, full(4, a.clone())).mirror_updated);
    assert!(send(&mut cores, delta(5, &a, &b)).mirror_updated);
}

#[test]
fn view_bounds_large_full_bad_delta_requests_once_and_bad_full_waits_30s() {
    let peer = MachineId([4; 8]);
    let mut gate = ViewGate::new(peer, ConnGen::FIRST);
    let mut now = Moment(10_000);

    let v1 = session_views(None, 1, "initial");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: v1.clone() }, 5 << 20, now), GateAction::Applied { whole: true });

    let v2 = session_views(None, 1, "updated");
    let d1 = ViewDelta { after: count(1), at: rev(1, 2), moved: v1.diff(&v2).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d1, 3 << 20), GateAction::Applied { whole: false });

    let d2 = ViewDelta { after: count(2), at: rev(1, 3), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d2, 2 << 20), GateAction::RequestFull);

    let d3 = ViewDelta { after: count(3), at: rev(1, 4), moved: v1.diff(&v2).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, d3, 64), GateAction::Skip);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");

    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 5), views: v2.clone() }, 256, now), GateAction::Applied { whole: true });
    let gap_delta = ViewDelta { after: count(99), at: rev(1, 100), moved: v2.diff(&v1).unwrap() };
    assert_eq!(gate.take_delta(ConnGen::FIRST, gap_delta, 100), GateAction::RequestFull);
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");

    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 6), views: v1.clone() }, (VIEWS_BYTES_MAX as usize) + 1, now), GateAction::Skip);
    assert_eq!(gate.due(now), None);
    assert_eq!(gate.due(now.after(Duration::from_secs(29))), None);
    now = now.after(FULL_RETRY_WAIT);
    assert_eq!(gate.due(now), Some(GateAction::RequestFull));
    assert_eq!(gate.due(now), None);

    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 7), b"{not valid json", now), GateAction::Skip);
    assert!(gate.due(now.after(Duration::from_secs(10))).is_none());
    assert_eq!(gate.due(now.after(FULL_RETRY_WAIT)), Some(GateAction::RequestFull));
    assert_eq!(gate.views().unwrap().sessions.as_ref().unwrap().0[&SessionId::on(peer, 1u64)].title.as_str(), "updated");
    gate.check();

    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let g = cores.connect_a_to_b();
    let mut bad_eff = None;
    cores.a.does(|cx| bad_eff = Some(on_view_large(cx, cores.id_b, g, rev(9, 1), b"{corrupt")));
    assert!(!bad_eff.unwrap().mirror_updated);
    let good_bytes = serde_json::to_vec(&session_views(None, 55, "large-ok")).unwrap();
    let mut ok_eff = None;
    cores.a.does(|cx| ok_eff = Some(on_view_large(cx, cores.id_b, g, rev(9, 2), &good_bytes)));
    assert!(ok_eff.unwrap().mirror_updated);
}

#[test]
fn untrusted_third_machine_ids_are_refused_in_full_large_and_delta_views() {
    let peer_b = MachineId([0xB; 8]);
    let third_c = MachineId([0xC; 8]);
    let mut gate = ViewGate::new(peer_b, ConnGen::FIRST);
    let now = Moment(1_000);

    let good = session_views(None, 1, "clean");
    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 1), views: good.clone() }, 200, now), GateAction::Applied { whole: true });
    assert!(gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(peer_b, 1u64)));

    let foreign_full = ViewFull { at: rev(1, 2), views: session_views(Some(third_c), 2, "evil") };
    assert_eq!(gate.take_full(ConnGen::FIRST, foreign_full, 200, now), GateAction::Skip);
    assert!(!gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(third_c, 2u64)));
    assert!(gate.full_retry_at().is_some());

    let foreign_bytes = serde_json::to_vec(&session_views(Some(third_c), 3, "evil-large")).unwrap();
    assert_eq!(gate.take_large(ConnGen::FIRST, rev(1, 3), &foreign_bytes, now), GateAction::Skip);
    assert!(!gate.views().unwrap().sessions.as_ref().unwrap().0.contains_key(&SessionId::on(third_c, 3u64)));

    assert_eq!(gate.take_full(ConnGen::FIRST, ViewFull { at: rev(1, 4), views: good.clone() }, 200, now), GateAction::Applied { whole: true });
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

#[test]
fn terminal_input_sequence_and_output_offset_resume_and_credit_isolation() {
    let gen1 = ConnGen::FIRST;
    let gen2 = gen1.next();

    let mut input = InputStream::new();
    assert!(input.push(true, b"early".to_vec()).is_err());
    assert_eq!(input.on_attached(gen1, 1, "run-1", 0, 0, true), (false, vec![]));

    let c1 = input.push(true, b"hello".to_vec()).unwrap();
    let c2 = input.push(false, b"\x1b[A".to_vec()).unwrap();
    let c3 = input.push(true, b"\n".to_vec()).unwrap();
    assert_eq!((c1.offset, c2.offset, c3.offset), (0, 5, 8));

    assert!(input.on_ack(gen1, 1, 3));
    let (replaced, replay) = input.on_attached(gen2, 2, "run-1", 5, 0, true);
    assert!(!replaced);
    assert_eq!(replay.len(), 2);
    assert!(!replay[0].by_user && replay[0].offset == 5 && replay[0].bytes == b"\x1b[A");
    assert!(replay[1].by_user && replay[1].offset == 8 && replay[1].bytes == b"\n");

    assert!(!input.on_ack(gen1, 1, 100));
    assert_eq!(input.acked_offset(), 5);
    assert_eq!(input.unacked_len(), 2);

    let (replaced, replay) = input.on_attached(gen2, 3, "run-1", 5, 1, true);
    assert!(!replaced && replay.is_empty());

    let _ = input.push(true, b"rm -rf /tmp/x\n".to_vec()).unwrap();
    let (replaced, replay) = input.on_attached(gen2, 4, "run-2", 0, 0, true);
    assert!(replaced);
    assert!(replay.is_empty());

    let mut out = OutputStream::new(gen1, 1);
    assert_eq!(out.on_data(gen1, 1, 0, b"abcde"), OutputTake::Bytes(b"abcde".to_vec()));
    assert_eq!(out.take_credit(gen1, 1), 5);
    assert_eq!(out.on_data(gen1, 1, 0, b"abc"), OutputTake::Duplicate);
    assert_eq!(out.take_credit(gen1, 1), 3);
    assert_eq!(out.on_data(gen1, 1, 3, b"defgh"), OutputTake::Bytes(b"fgh".to_vec()));
    assert_eq!(out.have_offset(), 8);
    assert_eq!(out.on_data(gen1, 1, 12, b"xyz"), OutputTake::Gap { expected: 8, got: 12 });

    assert!(out.outstanding_credit() > 0);
    out.reattach(gen2, 2, "run-1");
    assert_eq!(out.outstanding_credit(), 0);
    assert_eq!(out.take_credit(gen1, 1), 0);
    assert_eq!(out.on_data(gen1, 1, 8, b"stale"), OutputTake::StaleAttachment);
    assert!(out.on_snapshot(gen2, 2, 100));
    assert_eq!(out.have_offset(), 100);
    assert_eq!(out.on_data(gen2, 2, 100, b"fresh"), OutputTake::Bytes(b"fresh".to_vec()));
    assert_eq!(out.take_credit(gen2, 2), 5);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    /// Randomized sequences of full views, deltas, bad deltas, dispatched/held results, reconnects, and rollbacks
    /// preserve all `RequestResume` + `ViewGate` invariants and never release a result before its required view.
    #[test]
    fn view_gate_barrier_and_budget_hold_under_random_sequences(ops in proptest::collection::vec(0u8..7, 1..40)) {
        let peer = MachineId([0x77; 8]);
        let mut conn_gen = ConnGen::FIRST;
        let mut gate = ViewGate::new(peer, conn_gen);
        let mut resume = RequestResume::new(peer, ClientId(7));
        let mut now = Moment(1_000);
        let mut epoch = 1u64;
        let mut cur_rev = 0u64;
        let mut serial = 1u64;
        let mut last_views = session_views(None, 1, "v0");
        let mut req_meta: BTreeMap<RequestId, (ConnGen, ViewRev)> = BTreeMap::new();
        resume.on_welcome(conn_gen, &make_welcome(peer, epoch, 1, None)).unwrap();

        for (step, op) in ops.into_iter().enumerate() {
            now = now.after(Duration::from_secs(5));
            match op {
                0 => {
                    cur_rev += 1;
                    last_views = session_views(None, 1, &format!("f{step}"));
                    if let GateAction::Applied { .. } = gate.take_full(conn_gen, ViewFull { at: rev(epoch, cur_rev), views: last_views.clone() }, 512, now) {
                        let batch = resume.drain_covered(|c| gate.covers(c));
                        for r in batch.released {
                            let (from_gen, needs) = req_meta[&r.id];
                            prop_assert!(from_gen < conn_gen || rev(epoch, cur_rev).covers(needs));
                        }
                    }
                }
                1 => {
                    let next_views = session_views(None, 1, &format!("d{step}"));
                    let moved = last_views.diff(&next_views).unwrap_or_default();
                    let delta = ViewDelta { after: count(cur_rev), at: rev(epoch, cur_rev + 1), moved };
                    if let GateAction::Applied { .. } = gate.take_delta(conn_gen, delta, 128) {
                        cur_rev += 1;
                        last_views = next_views;
                        let batch = resume.drain_covered(|c| gate.covers(c));
                        for r in batch.released {
                            let (from_gen, needs) = req_meta[&r.id];
                            prop_assert!(from_gen == conn_gen && rev(epoch, cur_rev).covers(needs));
                        }
                    }
                }
                2 => {
                    let before = gate.views().cloned();
                    let delta = ViewDelta { after: count(cur_rev + 9), at: rev(epoch, cur_rev + 10), moved: Default::default() };
                    let act = gate.take_delta(conn_gen, delta, MIRROR_DELTA_BUDGET_MAX + 1);
                    prop_assert!(matches!(act, GateAction::RequestFull | GateAction::Skip));
                    prop_assert_eq!(gate.views(), before.as_ref());
                }
                3 => {
                    if let Ok((id, _)) = resume.dispatch(conn_gen, SettingSet { setting: Setting::DimPanes(true) }.into()) {
                        let future = rev(epoch, cur_rev + 3);
                        req_meta.insert(id, (conn_gen, future));
                        let s = serial;
                        serial += 1;
                        let batch = resume
                            .on_answer(conn_gen, ResultMessage { id, serial: count(s), needs: future, result: Said::Final(Finally { answer: ok_final() }) }, now, |c| gate.covers(c))
                            .unwrap();
                        for r in batch.released {
                            let (_, needs) = req_meta[&r.id];
                            prop_assert!(gate.has_full_on_current());
                            prop_assert!(rev(epoch, cur_rev).covers(needs));
                        }
                    }
                }
                4 => {
                    resume.on_disconnect(conn_gen);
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
                    serial = 1;
                    let _ = resume.on_welcome(conn_gen, &make_welcome(peer, epoch, 1, None)).unwrap();
                }
                5 => {
                    if conn_gen.0 > 1 {
                        let old = ConnGen(conn_gen.0 - 1);
                        let act = gate.take_full(old, ViewFull { at: rev(999, 999), views: session_views(None, 99, "stale") }, 128, now);
                        prop_assert_eq!(act, GateAction::Skip);
                    }
                }
                _ => {
                    let before = gate.views().cloned();
                    let act = gate.take_full(conn_gen, ViewFull { at: rev(epoch, cur_rev + 1), views: session_views(Some(MachineId([0xEE; 8])), 5, "bad") }, 128, now);
                    prop_assert_eq!(act, GateAction::Skip);
                    prop_assert_eq!(gate.views(), before.as_ref());
                }
            }
            gate.check();
            resume.check();
        }
    }
}

#[test]
fn private_reply_recovery_never_turns_uncertainty_or_refusal_into_success() {
    use crate::machines::{SavedSlot, TerminalOutcome};
    use deckhand_protocol::command::desk::NoAnswer;
    let saved = |seq, terminal| SavedSlot { id: req(1, seq), command: CommandName::ServiceLogs, terminal: Some(terminal) };
    let unknown = RequestOutcomeReply::Unknown(NoAnswer {});
    let denied = Refusal::new(ErrorCode::NoAccess, "private refusal detail");
    let slots = vec![saved(1, TerminalOutcome::Reconciled(unknown.clone())), saved(2, TerminalOutcome::Final(denied.into()))];
    let mut resume = RequestResume::from_saved(MachineId([5; 8]), ClientId(9), slots);
    assert!(!serde_json::to_string(&resume.to_saved()).unwrap().contains("private refusal detail"));
    let delivered = resume.drain_covered(|_| true);
    assert_eq!(delivered.reconciled, vec![(req(1, 1), unknown)]);
    assert!(matches!(&delivered.released[0].answer, Final::Refused(no) if no.refusal.code() == ErrorCode::NoAccess));
}

#[test]
fn r3_polish_legacy_journal_preserves_in_flight_and_held_slots() {
    let raw = r#"{"last_gen":4,"last_removed_clock":1,"resume":{"client_run":"0000000000000007","peer_epoch":"0000000000000001","next_seq":3,"received":1,"in_flight":[{"id":"req_0000000000000001_0000000000000007_2","command":"project.add"}],"completed":["req_0000000000000001_0000000000000007_1"],"probes":[]},"held":[{"payload":{"final":{"id":"req_0000000000000001_0000000000000007_1","answer":{"end":"ok","reply":{}}}},"needs":{"epoch":"1","rev":2}}]}"#;
    let journal: crate::machines::MachineJournal = serde_json::from_str(raw).unwrap();
    assert_eq!(journal.last_gen, 4);
    assert_eq!(journal.last_removed_clock, 1);
    assert_eq!(journal.slots.len(), 2);
    assert!(journal.slots.iter().any(|s| s.id.to_string() == "req_0000000000000001_0000000000000007_1" && s.terminal.is_some()));
    assert!(journal.slots.iter().any(|s| s.id.to_string() == "req_0000000000000001_0000000000000007_2" && s.terminal.is_none()));
    let re = serde_json::to_string(&journal).unwrap();
    assert!(re.contains("\"slots\"") && !re.contains("\"resume\"") && !re.contains("\"held\""));

    // Reversed completion order (req 2 finished before req 1): legacy migration preserves arrival order!
    let reversed = r#"{"last_gen":4,"last_removed_clock":0,"resume":{"client_run":"0000000000000007","peer_epoch":"0000000000000001","next_seq":3,"received":2,"in_flight":[],"completed":[],"probes":[]},"held":[{"payload":{"final":{"id":"req_0000000000000001_0000000000000007_2","answer":{"end":"ok","reply":{}}}},"needs":{"epoch":"1","rev":2}},{"payload":{"final":{"id":"req_0000000000000001_0000000000000007_1","answer":{"end":"ok","reply":{}}}},"needs":{"epoch":"1","rev":3}}]}"#;
    let journal: crate::machines::MachineJournal = serde_json::from_str(reversed).unwrap();
    let ids: Vec<String> = journal.slots.iter().map(|s| s.id.to_string()).collect();
    assert_eq!(ids, vec!["req_0000000000000001_0000000000000007_2", "req_0000000000000001_0000000000000007_1"]);
    let peer = MachineId([0x43; 8]);
    let mut resume = RequestResume::from_saved(peer, ClientId(0x99), journal.slots);
    let released = resume.drain_covered(|_| true);
    let released_ids: Vec<String> = released.released.iter().map(|r| r.id.to_string()).collect();
    assert_eq!(released_ids, ids);
}

#[test]
fn r3_polish_disconnect_preserves_unreleased_confirmation_until_next_whole_view() {
    let peer = MachineId([0x44; 8]);
    let mut resume = RequestResume::new(peer, ClientId(0x11));
    let mut gate = ViewGate::new_offline(peer, 0);
    let now = Moment(1_000);

    let g1 = ConnGen(1);
    gate.adopt_connection(g1);
    let _ = resume.on_welcome(g1, &make_welcome(peer, 1, 1, None)).unwrap();
    let _ = gate.take_full(g1, ViewFull { at: rev(1, 1), views: session_views(None, 1, "init") }, 64, now);

    let (req_id, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    let ask_wire = NeedsConfirmation { ask: AskId::here(1), summary: Text::new("Confirm?").unwrap(), token: None, may_cancel: true, detail: None };
    let ask_expected = NeedsConfirmation { ask: AskId::on(peer, 1), ..ask_wire.clone() };
    let msg = ResultMessage { id: req_id, serial: count(1), needs: rev(1, 5), result: Said::NeedsConfirmation(ask_wire) };
    let batch = resume.on_answer(g1, msg, now, |c| gate.covers(c)).unwrap();
    assert!(batch.confirmations.is_empty(), "held behind view_rev 5");

    // Disconnect BEFORE view_rev 5 arrives, reconnect on g2, and receive Running probe before whole view.
    resume.on_disconnect(g1);
    let g2 = ConnGen(2);
    gate.adopt_connection(g2);
    let probes = resume.on_welcome(g2, &make_welcome(peer, 1, 1, Some(Again { after: count(1), up_to: count(1) }))).unwrap();
    assert_eq!(probes.len(), 1);
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!() };
    let running_reply = RequestOutcomeReply::Running(deckhand_protocol::command::desk::NoAnswer {});
    let running_msg = ResultMessage { id: probe_req.id, serial: count(2), needs: rev(1, 6), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&running_reply) }) };
    let b2 = resume.on_answer(g2, running_msg, now, |c| gate.covers(c)).unwrap();
    assert!(b2.confirmations.is_empty());

    // First whole view of g2 releases the preserved NeedsConfirmation.
    let _ = gate.take_full(g2, ViewFull { at: rev(1, 6), views: session_views(None, 1, "after") }, 64, now);
    let released = resume.drain_covered(|c| gate.covers(c));
    assert_eq!(released.confirmations, vec![(req_id, ask_expected)]);
    resume.check();
}

#[test]
fn r3_polish_probe_uncertain_is_noop_during_advertised_replay() {
    let peer = MachineId([0x45; 8]);
    let mut resume = RequestResume::new(peer, ClientId(0x22));
    let mut gate = ViewGate::new_offline(peer, 0);
    let now = Moment(2_000);

    let g1 = ConnGen(1);
    gate.adopt_connection(g1);
    let _ = resume.on_welcome(g1, &make_welcome(peer, 1, 1, None)).unwrap();
    let (req_id, _) = resume.dispatch(g1, SettingSet { setting: Setting::DimPanes(true) }.into()).unwrap();
    resume.on_disconnect(g1);

    let g2 = ConnGen(2);
    gate.adopt_connection(g2);
    let probes = resume.on_welcome(g2, &make_welcome(peer, 1, 1, Some(Again { after: count(0), up_to: count(0) }))).unwrap();
    assert_eq!(probes.len(), 1);
    let ClientMessage::Command(probe_req) = &probes[0] else { panic!() };
    let probe_id = probe_req.id;
    resume.on_disconnect(g2);

    // On g3 peer advertises replay up_to = 1 (covering probe_id's answer!).
    let g3 = ConnGen(3);
    gate.adopt_connection(g3);
    let _ = gate.take_full(g3, ViewFull { at: rev(1, 2), views: session_views(None, 1, "ok") }, 64, now);
    let on_w = resume.on_welcome(g3, &make_welcome(peer, 1, 1, Some(Again { after: count(0), up_to: count(1) }))).unwrap();
    assert!(on_w.is_empty(), "waiting for replay");
    // Explicit probe_uncertain during replay must NOT retire probe_id!
    assert!(resume.probe_uncertain(g3).is_empty());

    // Now the replayed answer to probe_id resolves req_id cleanly instead of being discarded as duplicate.
    let not_run = RequestOutcomeReply::NotRun(deckhand_protocol::command::desk::NoAnswer {});
    let replayed = ResultMessage { id: probe_id, serial: count(1), needs: rev(1, 2), result: Said::Final(Finally { answer: Final::ok::<RequestOutcome>(&not_run) }) };
    let batch = resume.on_answer(g3, replayed, now, |c| gate.covers(c)).unwrap();
    assert!(!batch.duplicate);
    assert_eq!(batch.reconciled.len(), 1);
    assert_eq!(batch.reconciled[0].0, req_id);
    assert!(resume.slots().is_empty());
    resume.check();
}

#[test]
fn local_agent_and_installer_fields_never_enter_the_mirror() {
    use serde_json::json;
    let peer = MachineId([9; 8]);
    let gen1 = ConnGen::FIRST;
    let clean: Views = serde_json::from_value(json!({"agents":{},"start":{"everywhere":[],"projects":[]}})).unwrap();
    let row = json!({"harness":"pi","name":"Pi","state":"ready","install":{"item":"tool","target":"tool","command":"install","runs_here":false,"update":false,"copy":"/work/tool"}});
    let mut agent = clean.clone();
    agent.agents = Some(
        serde_json::from_value(json!({"agt_1":{"agent":"agt_1","run":1,"harness":"pi","role":"tab_agent","activity":{"state":"idle"},"placement":"host","confinement":"none","folder":"/work/agent"}}))
            .unwrap(),
    );
    let mut bad = vec![agent];
    for start in [
        json!({"everywhere":[row],"projects":[]}),
        json!({"everywhere":[],"projects":[{"project":ProjectId::here(1),"rows":[row]}]}),
        json!({"everywhere":[],"projects":[],"machines":[{"machine":peer,"rows":[row]}]}),
        json!({"everywhere":[],"projects":[],"installer":{"harness":"pi","tab":"tab_1"}}),
    ] {
        bad.push(Views { start: Some(serde_json::from_value(start).unwrap()), ..clean.clone() });
    }
    for views in bad {
        let mut gate = ViewGate::new(peer, gen1);
        assert_eq!(gate.take_full(gen1, ViewFull { at: rev(1, 1), views: clean.clone() }, 128, Moment(0)), GateAction::Applied { whole: true });
        let delta = ViewDelta { after: count(1), at: rev(1, 2), moved: clean.diff(&views).unwrap() };
        assert_eq!(gate.take_delta(gen1, delta, 512), GateAction::RequestFull);
        assert_eq!(gate.take_large(gen1, rev(1, 3), &serde_json::to_vec(&views).unwrap(), Moment(0)), GateAction::Skip);
        assert_eq!(gate.take_full(gen1, ViewFull { at: rev(1, 4), views }, 512, Moment(0)), GateAction::Skip);
        assert_eq!(gate.views(), Some(&clean));
    }
}

//! Two-core world proofs (plan §7 points 1, 5, 7 + W4-G R3):
//! Two real `Core`s connected over a made-up bidirectional wire with cuts between any two steps,
//! stalled `view.*` stream, hub killed mid-request & mid-held-result, both cores killed, store rolled back
//! on either side (asserting peer `Unknown` outcome!), remote's own window working alongside the hub,
//! and removal + re-pairing in between.

use deckhand_protocol::{
    command::{
        Command,
        desk::{FolderProject, MachineRemove, NewProject, ProjectAdd, ProjectReply, RequestOutcomeReply, SettingSet},
    },
    hello::{Client as HelloClient, MachineHello, write_hello},
    message::{CoreMessage, write},
    settings::Setting,
    text::FileArg,
    view::{MachineState, ViewName},
};

use super::{TwoCores, confirm_ok, enable_reachable, line};
use crate::{
    engine::{
        io::{Event, Peer},
        testing::{Desk, Ends},
    },
    machines::{
        LinkEffect, OUTCOME_POLL_WAIT, adopt_connection, complete_login, dispatch_on_link, link_state, on_core_message, on_disconnect, probe_unknown, record_of, removal_rev_of, take_pending_effects,
        views_of,
    },
};

/// Creates a fake in-memory directory on `desk` and returns a `ProjectAdd` command for it.
/// `ProjectAdd` is allowed for BOTH `UserHere` (window) and `UserElsewhere` (paired machine),
/// persists durably to `"projects"`, and updates `ViewName::Projects` inside `Selector::Mirror`.
fn project_add_on(desk: &Desk, path: &str) -> Command {
    desk.there.0.borrow().files.folder(path);
    ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new(path).expect("valid path"), machine: None }) }.into()
}

fn finish_looks(desk: &mut Desk) {
    while desk.is_at_work("Looks {") {
        desk.works("Looks {");
    }
}

fn project_count(desk: &Desk) -> usize {
    desk.there.0.borrow().store.keys().filter(|(t, _)| t == "projects").count()
}

/// Plan §7 point 1: across link cuts at every phase (before answer, after peer commits before reply arrives,
/// during replay), no command is lost or applied twice, in BOTH directions (A -> B and B -> A),
/// and returned reply IDs are tagged with the peer's `MachineId`.
#[test]
fn two_cores_no_command_lost_or_applied_twice_across_cuts_both_directions() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    // ---- Direction A -> B: dispatch, peer executes & commits, cut link BEFORE A receives reply!
    let _gen1 = cores.connect_a_to_b();
    let cmd1 = project_add_on(&cores.b, "/work/from-a-1");
    let req1 = cores.send_a_to_b(cmd1);
    finish_looks(&mut cores.b);
    // B has already executed `ProjectAdd` (1 project in B's store), but A has NOT read B's outbox yet!
    assert_eq!(project_count(&cores.b), 1, "B executed the command");
    assert!(cores.delivered_on_a.is_empty(), "A has not received the answer yet");

    // Cut the link right here!
    cores.cut_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Offline));

    // Reconnect A -> B with the SAME ClientRun: B's `Welcome.again` replays the missed answer,
    // A's `view.subscribe` delivers the full view, and A delivers `req1` EXACTLY ONCE without re-running it on B!
    let _gen2 = cores.connect_a_to_b();
    let rel1 = cores.delivered_on_a.iter().find(|r| r.id == req1).expect("req1 delivered after reconnect");
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req1).count(), 1, "req1 delivered exactly once");
    let reply1: ProjectReply = rel1.answer.clone().read::<ProjectAdd>().expect("typed ProjectReply");
    assert_eq!(reply1.project.machine, Some(cores.id_b), "reply ProjectId must be tagged with peer B");
    assert_eq!(project_count(&cores.b), 1, "command must NOT be applied twice on B");

    // ---- Direction B -> A: symmetrically connect B as client to A and run a real command on A!
    let (gen_b1, hello_b1) = cores.b.tries(|cx| adopt_connection(cx, cores.id_a)).unwrap();
    let link_a_for_b = cores.a.connects(&Peer::Machine { machine: cores.id_b });
    cores.a.turn(Event::Said { link: link_a_for_b, bytes: write_hello(&hello_b1) });
    for msg in cores.a.reads(link_a_for_b) {
        let len = write(&msg).len();
        let eff = cores.b.tries(|cx| on_core_message(cx, cores.id_a, gen_b1, msg, len).map_err(|v| v.0)).unwrap();
        for out in eff.send {
            cores.a.turn(Event::Said { link: link_a_for_b, bytes: write(&out) });
        }
    }
    let cmd_b1 = project_add_on(&cores.a, "/work/from-b-1");
    let (req_b1, msg_b1) = cores.b.tries(|cx| dispatch_on_link(cx, cores.id_a, gen_b1, cmd_b1)).unwrap();
    cores.a.turn(Event::Said { link: link_a_for_b, bytes: write(&msg_b1) });
    finish_looks(&mut cores.a);
    assert_eq!(project_count(&cores.a), 1);

    // Cut B -> A before B reads the answer, then reconnect B -> A!
    cores.a.turn(Event::Closed { link: link_a_for_b, by_them: false });
    cores.b.does(|cx| {
        on_disconnect(cx, cores.id_a, gen_b1, MachineState::Offline, Some(line("cut")), None);
    });
    let (gen_b2, hello_b2) = cores.b.tries(|cx| adopt_connection(cx, cores.id_a)).unwrap();
    let link_a_for_b2 = cores.a.connects(&Peer::Machine { machine: cores.id_b });
    cores.a.turn(Event::Said { link: link_a_for_b2, bytes: write_hello(&hello_b2) });
    let mut delivered_on_b = Vec::new();
    for _ in 0..8 {
        let msgs = cores.a.reads(link_a_for_b2);
        if msgs.is_empty() {
            break;
        }
        let mut outbound = Vec::new();
        for msg in msgs {
            let len = write(&msg).len();
            let eff = cores.b.tries(|cx| on_core_message(cx, cores.id_a, gen_b2, msg, len).map_err(|v| v.0)).unwrap();
            delivered_on_b.extend(eff.released);
            outbound.extend(eff.send);
        }
        for out in outbound {
            cores.a.turn(Event::Said { link: link_a_for_b2, bytes: write(&out) });
        }
    }
    assert_eq!(delivered_on_b.iter().filter(|r| r.id == req_b1).count(), 1, "B received its answer once after cut");
    let reply_b1: ProjectReply = delivered_on_b.iter().find(|r| r.id == req_b1).unwrap().answer.clone().read::<ProjectAdd>().unwrap();
    assert_eq!(reply_b1.project.machine, Some(cores.id_a), "B's reply ProjectId must be tagged with peer A");
    assert_eq!(project_count(&cores.a), 1, "A applied B's command once");
}

/// Plan §7 point 7: With `view.*` stalled, NO result is delivered until its `view_rev` is applied,
/// ALSO when the link is cut and resumed (or peer restarted / rolled back) in between!
#[test]
fn two_cores_stalled_view_stream_blocks_result_across_cut_and_rollback() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let _gen1 = cores.connect_a_to_b();
    assert!(views_of(cores.a.model(), cores.id_b).is_some(), "initial mirror arrived");

    // Stall the view.* stream from B -> A, then send a command that adds a project on B.
    cores.stall_views_b_to_a = true;
    let cmd1 = project_add_on(&cores.b, "/work/behind-stalled-view");
    let req1 = cores.send_a_to_b(cmd1);
    finish_looks(&mut cores.b);
    cores.pump_b_to_a();

    // Result arrived on the control stream, but view.* is stalled -> MUST NOT be delivered yet!
    assert!(!cores.delivered_on_a.iter().any(|r| r.id == req1), "result must NOT overtake stalled view.* stream");
    assert!(!cores.stalled_views_b_to_a.is_empty(), "view delta is stalled in transit");

    // Release the stalled view -> result is delivered immediately and the mirror already shows the project!
    let released = cores.flush_stalled_views_b_to_a();
    assert_eq!(released.iter().filter(|r| r.id == req1).count(), 1, "releasing stalled view must deliver held result");
    let projects = views_of(cores.a.model(), cores.id_b).unwrap().projects.as_ref().unwrap();
    assert!(projects.0.values().any(|r| r.name.as_str() == "behind-stalled-view"));
    for id in projects.0.keys() {
        assert_eq!(id.machine, Some(cores.id_b), "every mirrored project id must belong to B");
    }

    // Part 2: Stall view.* again, dispatch req2, receive Result on control stream (held!),
    // THEN cut the link AND roll back B's store + set B's clock backwards so B's new ViewRev is SMALLER!
    TwoCores::snapshot_store(&mut cores.b);
    let cmd2 = project_add_on(&cores.b, "/work/across-cut-and-rollback");
    let req2 = cores.send_a_to_b(cmd2);
    finish_looks(&mut cores.b);
    cores.pump_b_to_a();
    assert!(!cores.delivered_on_a.iter().any(|r| r.id == req2), "req2 held behind stalled view");

    // Drop stalled views, cut link, roll back B's store and wind B's wall clock back!
    cores.stalled_views_b_to_a.clear();
    cores.cut_a_to_b();
    cores.b.there.0.borrow_mut().wall = -10_000;
    cores.b.restart(Ends::PutBack);
    cores.stall_views_b_to_a = false;
    let _gen2 = cores.connect_a_to_b();

    // New link's FIRST whole view MUST release req2 regardless of its rolled-back ViewRev number!
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req2).count(), 1, "new link's first whole view must release old-link held result even after rollback");
}

/// Plan §7 point 5: Hub (Core A) and remote's own window (Core B's window) work together concurrently.
#[test]
fn two_cores_hub_and_remotes_own_window_work_together() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    cores.b.watch(&mut cores.win_b, &[ViewName::Projects]);
    let _gen = cores.connect_a_to_b();

    // Remote's own window adds a project on B, AND hub A adds a project on B.
    let cmd_win = project_add_on(&cores.b, "/work/from-b-window");
    cores.b.asks(&mut cores.win_b, cmd_win);
    finish_looks(&mut cores.b);
    let _ = cores.b.hears(&mut cores.win_b);

    let cmd_hub = project_add_on(&cores.b, "/work/from-a-hub");
    let req_hub = cores.send_a_to_b(cmd_hub);
    finish_looks(&mut cores.b);
    cores.pump_b_to_a();
    let _ = cores.b.hears(&mut cores.win_b);

    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req_hub).count(), 1);
    let b_win_projects = cores.win_b.views.views().projects.as_ref().unwrap();
    let a_mirror_projects = views_of(cores.a.model(), cores.id_b).unwrap().projects.as_ref().unwrap();
    for name in ["from-b-window", "from-a-hub"] {
        assert!(b_win_projects.0.values().any(|r| r.name.as_str() == name), "B's window sees {name}");
        assert!(a_mirror_projects.0.values().any(|r| r.name.as_str() == name), "A's mirror sees {name}");
    }
}

/// W4-G R3 (P0 #5 + P1 #18): Hub A killed *mid-request* AND *mid-held-result*, BOTH cores killed mid-request,
/// store rolled back on either side (explicitly asserting peer returns `Unknown`!), and removal + re-pairing in between!
#[test]
fn two_cores_both_killed_store_rollback_and_removal_plus_repairing() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    // Snapshot BOTH stores right after pairing (so we can test rolling back A as well as B!).
    TwoCores::snapshot_store(&mut cores.a);
    TwoCores::snapshot_store(&mut cores.b);

    let _gen1 = cores.connect_a_to_b();

    // 1. Dispatch command to B, let B commit it, then KILL B before A gets the reply!
    let cmd1 = project_add_on(&cores.b, "/work/before-b-kill");
    let req1 = cores.send_a_to_b(cmd1);
    finish_looks(&mut cores.b);
    assert_eq!(project_count(&cores.b), 1);
    cores.cut_a_to_b();
    cores.b.restart(Ends::Killed);
    let _gen2 = cores.connect_a_to_b();
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req1).count(), 1, "reconciled Done after B killed");
    let reply1: ProjectReply = cores.delivered_on_a.iter().find(|r| r.id == req1).unwrap().answer.clone().read::<ProjectAdd>().unwrap();
    assert_eq!(reply1.project.machine, Some(cores.id_b), "recovered reply after B kill must tag ProjectId with B");
    assert_eq!(project_count(&cores.b), 1);

    // 2. P0 #5: KILL HUB A *WHILE* one request is unresolved in flight AND another result is held behind stalled views!
    cores.stall_views_b_to_a = true;
    let cmd_held = project_add_on(&cores.b, "/work/held-before-a-kill");
    let req_held = cores.send_a_to_b(cmd_held);
    finish_looks(&mut cores.b);
    cores.pump_b_to_a();
    assert!(!cores.delivered_on_a.iter().any(|r| r.id == req_held), "req_held is held behind stalled view on A");

    let cmd_mid = project_add_on(&cores.b, "/work/mid-request-both-killed");
    let req_mid = cores.send_a_to_b(cmd_mid);
    finish_looks(&mut cores.b);
    assert_eq!(project_count(&cores.b), 3, "B committed both projects before crash");

    // Kill BOTH Hub A (with req_mid unresolved AND req_held in ViewGate!) AND Peer B!
    cores.stalled_views_b_to_a.clear();
    cores.stall_views_b_to_a = false;
    cores.b_link_for_a = None;
    cores.a.restart(Ends::Killed);
    cores.b.restart(Ends::Killed);
    cores.win_a = cores.a.window();
    cores.win_b = cores.b.window();
    assert!(record_of(cores.a.model(), cores.id_b).is_some());
    assert!(record_of(cores.b.model(), cores.id_a).is_some());

    // Reconnect A -> B: A's persisted journal reconciles `req_mid` via `request.outcome` against B (getting `Done`
    // with peer-tagged `ProjectId`!) AND B's first whole view releases persisted `req_held`!
    let _gen3 = cores.connect_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req_held).count(), 1, "persisted held result released after hub A kill");
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req_mid).count(), 1, "persisted mid-request id reconciled via request.outcome after both cores killed");
    let reply_mid: ProjectReply = cores.delivered_on_a.iter().find(|r| r.id == req_mid).unwrap().answer.clone().read::<ProjectAdd>().unwrap();
    assert_eq!(reply_mid.project.machine, Some(cores.id_b), "reconciled ProjectId after hub restart must carry peer B");

    // 3. P1 #18: Roll back B's store while an unacknowledged command was in flight -> peer MUST explicitly return `Unknown`!
    let cmd_rb = project_add_on(&cores.b, "/work/lost-to-b-rollback");
    let req_rb = cores.send_a_to_b(cmd_rb);
    finish_looks(&mut cores.b);
    cores.cut_a_to_b();
    cores.b.restart(Ends::PutBack);
    cores.win_b = cores.b.window();
    let gen4 = cores.connect_a_to_b();
    let _ = cores.pump_b_to_a();
    let probes = cores.a.tries(|cx| Ok(probe_unknown(cx, cores.id_b, gen4))).unwrap();
    assert!(probes.is_empty(), "already reconciled on Welcome without again");
    assert!(!cores.delivered_on_a.iter().any(|r| r.id == req_rb), "req_rb must not be falsely delivered after B rolled back");
    assert!(
        cores.reconciled_on_a.iter().any(|(id, outcome)| *id == req_rb && matches!(outcome, RequestOutcomeReply::Unknown(_))),
        "peer B must explicitly return RequestOutcomeReply::Unknown for rolled-back req_rb; got {:?}",
        cores.reconciled_on_a
    );

    // 4. Roll back A's store: A still has B paired from snapshot and can reconnect without duplicating B's state!
    cores.cut_a_to_b();
    cores.a.restart(Ends::PutBack);
    cores.win_a = cores.a.window();
    let _gen5 = cores.connect_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));

    // 5. Removal + re-pairing in between:
    // Capture login_rev before removal, remove B on A AND A on B, verify incoming hello is refused,
    // verify late login from before removal is refused, then re-pair cleanly and reconnect!
    let old_login_rev = removal_rev_of(cores.a.model(), cores.id_b);
    cores.a.asks(&mut cores.win_a, MachineRemove { machine: cores.id_b });
    confirm_ok(&mut cores.a, &mut cores.win_a);
    cores.b.asks(&mut cores.win_b, MachineRemove { machine: cores.id_a });
    confirm_ok(&mut cores.b, &mut cores.win_b);

    // Late login from before removal is refused.
    assert!(cores.a.tries(|cx| complete_login(cx, cores.id_b, old_login_rev)).is_err());

    // B trying to connect to A after removal is refused with NotAccepting!
    let link_refused = cores.a.connects(&Peer::Machine { machine: cores.id_b });
    cores.a.says_hello(link_refused, &HelloClient::Machine(MachineHello { machine: cores.id_b, name: line("Linux-B") }), None);
    assert!(cores.a.reads(link_refused).iter().any(|m| matches!(m, CoreMessage::Refused(_))));

    // Re-pair A and B cleanly and prove commands & views work again!
    cores.pair_both();
    if !crate::machines::is_reachable(cores.b.model()) {
        enable_reachable(&mut cores.b, &mut cores.win_b);
    }
    let _gen_repaired = cores.connect_a_to_b();
    assert_eq!(link_state(cores.a.model(), cores.id_b), Some(MachineState::Online));
    let req_after = cores.send_a_to_b(SettingSet { setting: Setting::DimPanes(false) }.into());
    cores.pump_b_to_a();
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req_after).count(), 1);
}

/// Finding 1 (live ClientRun vs durable obligations):
/// Snapshot A -> dispatch & complete command X on B -> restore A alone -> reconnect -> dispatch different command Y
/// against unchanged B -> distinct `RequestId`s (fresh `ClientId`) and BOTH X and Y have exact, distinct outcomes!
#[test]
fn two_cores_hub_rollback_allocates_fresh_client_run_and_never_reuses_request_ids() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();

    // Snapshot Hub A right after pairing.
    TwoCores::snapshot_store(&mut cores.a);

    // Dispatch & complete command X on unchanged B.
    let _g1 = cores.connect_a_to_b();
    let cmd_x = project_add_on(&cores.b, "/work/cmd-x");
    let req_x = cores.send_a_to_b(cmd_x);
    finish_looks(&mut cores.b);
    cores.pump_b_to_a();
    let rel_x = cores.delivered_on_a.iter().find(|r| r.id == req_x).expect("X delivered").clone();
    let reply_x: ProjectReply = rel_x.answer.read::<ProjectAdd>().expect("X ProjectReply");
    assert_eq!(project_count(&cores.b), 1);

    // Restore Hub A ALONE (`Ends::PutBack`) while Peer B remains unchanged!
    cores.cut_a_to_b();
    cores.a.restart(Ends::PutBack);
    cores.win_a = cores.a.window();

    // Reconnect A -> B and dispatch a DIFFERENT command Y against unchanged B.
    let _g2 = cores.connect_a_to_b();
    let cmd_y = project_add_on(&cores.b, "/work/cmd-y");
    let req_y = cores.send_a_to_b(cmd_y);
    assert_ne!(req_y, req_x, "restored hub must NEVER reuse RequestId after snapshot rollback");
    assert_ne!(req_y.client, req_x.client, "restored hub must allocate a fresh live ClientId");

    finish_looks(&mut cores.b);
    cores.pump_b_to_a();
    let rel_y = cores.delivered_on_a.iter().find(|r| r.id == req_y).expect("Y delivered").clone();
    let reply_y: ProjectReply = rel_y.answer.read::<ProjectAdd>().expect("Y ProjectReply");
    assert_ne!(reply_y.project, reply_x.project, "Y must receive its own ProjectId, NOT X's cached reply");
    assert_eq!(reply_y.project.machine, Some(cores.id_b));
    assert_eq!(project_count(&cores.b), 2, "B executed both distinct commands X and Y");

    let mirror = views_of(cores.a.model(), cores.id_b).unwrap().projects.as_ref().unwrap();
    assert!(mirror.0.values().any(|r| r.name.as_str() == "cmd-x"));
    assert!(mirror.0.values().any(|r| r.name.as_str() == "cmd-y"));
}

/// Restored `Running` request proof: because `engine/mod.rs::numbered` routes `Finished` to the original
/// pre-restart `ClientRun`, a restored request whose initial `request.outcome` probe returns `Running` MUST
/// schedule a follow-up `request.outcome` query via `Machines::due` until terminal resolution (never waiting
/// forever and never resending the original command).
#[test]
fn two_cores_restored_running_request_resolves_via_followup_outcome_poll() {
    let mut cores = TwoCores::new();
    cores.pair_both_and_reach();
    let _g1 = cores.connect_a_to_b();

    // Dispatch `ProjectAdd` to B, leaving it IN PROGRESS in B's `Looks` work queue (NOT finished yet!).
    let cmd = project_add_on(&cores.b, "/work/still-running");
    let req_id = cores.send_a_to_b(cmd);
    assert!(cores.b.is_at_work("Looks {"), "command is still running on peer B");
    assert_eq!(project_count(&cores.b), 0);

    // Kill & restart Hub A while `req_id` is STILL running on Peer B!
    if let Some(link) = cores.b_link_for_a.take() {
        cores.b.turn(Event::Closed { link, by_them: false });
    }
    cores.a.restart(Ends::Killed);
    cores.win_a = cores.a.window();

    // Reconnect A -> B under A's fresh ClientId: initial `request.outcome` probe receives `Running`!
    let g2 = cores.connect_a_to_b();
    assert!(cores.delivered_on_a.is_empty(), "command is still running on B");
    assert!(cores.reconciled_on_a.iter().any(|(id, o)| *id == req_id && matches!(o, RequestOutcomeReply::Running(_))), "initial probe must observe Running: {:?}", cores.reconciled_on_a);

    // Now B finishes `Looks`: B routes `Finished` to the pre-restart ClientRun, NOT to A's new link!
    finish_looks(&mut cores.b);
    assert_eq!(project_count(&cores.b), 1);
    cores.pump_b_to_a();
    assert!(cores.delivered_on_a.is_empty(), "new ClientRun does not receive pre-restart Finished directly");

    // Advance A's fake clock by OUTCOME_POLL_WAIT and fire Deadline -> emits follow-up `request.outcome`!
    cores.a.there.0.borrow_mut().now += OUTCOME_POLL_WAIT.as_millis() as u64;
    cores.a.turn(Event::Deadline);
    let mut effs = Vec::new();
    cores.a.does(|cx| effs = take_pending_effects(cx, cores.id_b));
    let link_b = cores.b_link_for_a.expect("b link");
    let mut sent_followup = false;
    for eff in effs {
        if let LinkEffect::Send { machine, conn_gen, messages } = eff {
            assert_eq!(machine, cores.id_b);
            assert_eq!(conn_gen, g2);
            for msg in messages {
                sent_followup = true;
                cores.b.turn(Event::Said { link: link_b, bytes: write(&msg) });
            }
        }
    }
    assert!(sent_followup, "deadline must emit follow-up request.outcome poll for restored Running slot");

    // Pump B -> A: follow-up probe returns `Done(ProjectAdd)` -> delivered ONCE with peer-tagged ProjectId!
    cores.pump_b_to_a();
    assert_eq!(cores.delivered_on_a.iter().filter(|r| r.id == req_id).count(), 1, "restored Running request resolved once via follow-up poll");
    let reply: ProjectReply = cores.delivered_on_a.iter().find(|r| r.id == req_id).unwrap().answer.clone().read::<ProjectAdd>().unwrap();
    assert_eq!(reply.project.machine, Some(cores.id_b));
    assert_eq!(project_count(&cores.b), 1, "original command was never resent");
}

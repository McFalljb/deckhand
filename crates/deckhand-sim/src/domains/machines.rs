//! `deckhand_core::machines` in the simulator: two real cores in one world (`run.desk` as hub A and a
//! second real `Desk` as peer B), proving plan §7 points 1, 5, and 7 across link cuts between every phase
//! (dispatch / wire delivery / peer work / answer pump), stalled view streams, racing connections, kills,
//! store rollbacks on either side, remote window edits, and removal + re-pairing.
//!
//! Strict judge contract:
//! - Preconditions may skip a step; once attempted, operations MUST succeed or match modeled failures (`QueueFull`).
//! - Two distinct histories:
//!   1. `all_allocated_ids`: IMMUTABLE monotonic set of every `RequestId` ever allocated by `dispatch_on_link`
//!      across the entire run (proves no ID reuse after hub rollback, power cut, restart, or remove + re-pair).
//!   2. `obligations` / `delivered` / `reconciled_*`: surviving hub-snapshot obligations tracked across
//!      `on_drive` and `copy` checkpoints (reconciliation checks are NEVER disabled after hub rollback!).
//! - Pending `MachineRemove` is tracked by `run.next_request()`, retiring expectations and crediting
//!   `"removed and ready to re-pair"` ONLY after observed confirmation (`Final::Ok`) and deletion (`record_of == None`).

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_core::{
    engine::{
        io::{Event, LinkId, Peer},
        testing::{Desk, Ends, Someone, setup},
    },
    machines::{
        ConnGen, LinkEffect, OUTCOME_POLL_WAIT, PairedHow, PublicKey, accept_pair_offer, adopt_connection, begin_pair_with_identity, cancel_pair, commit_pair_local, commit_pair_remote, current_gen,
        dispatch_on_link, is_enabled, is_reachable, link_state, on_core_message, on_disconnect, pending_handle_of, record_of, set_local_public_key, take_pending_effects, views_of,
    },
};
use deckhand_protocol::{
    command::desk::{ConfirmAccept, FolderProject, MachineRemove, MachineSetReachable, NewProject, ProjectAdd, ProjectReply, RequestOutcomeReply},
    error::ErrorCode,
    hello::write_hello,
    id::{MachineId, RequestId},
    message::{CoreMessage, Final, write},
    text::{FileArg, Line},
    view::{MachineState, ViewName},
};

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

fn line(s: &str) -> Line {
    Line::new(s).expect("valid line")
}

fn is_disk_full(run: &Run) -> bool {
    run.desk.there.0.borrow().trouble.is_some()
}

struct PeerCore {
    desk: Desk,
    win: Someone,
    id: MachineId,
    key: PublicKey,
}

impl PeerCore {
    fn new() -> Self {
        let mut s = setup();
        s.name = line("Sim-Peer-B");
        s.os = line("linux");
        s.arch = line("x86_64");
        let mut desk = Desk::of(s, &deckhand_core::engine::testing::ALL);
        {
            let mut w = desk.there.0.borrow_mut();
            w.store.insert(("store".into(), "null".into()), r#"{"epoch":"0000000000000002","run":"1","machine":"20406080a0c0e0f0"}"#.into());
            w.on_drive = w.store.clone();
        }
        desk.restart(Ends::Killed);

        let id = desk.model().engine.machine();
        let key = PublicKey([0x2B; 32]);
        desk.does(|cx| set_local_public_key(cx, key));
        let mut win = desk.window();
        desk.watch(&mut win, &[ViewName::Confirmations, ViewName::Projects]);
        let _ = desk.hears(&mut win);
        enable_reachable(&mut desk, &mut win);
        assert!(is_reachable(desk.model()), "peer must be reachable after enable_reachable");
        Self { desk, win, id, key }
    }

    fn step_one_look(&mut self) -> bool {
        if self.desk.is_at_work("Looks {") {
            self.desk.works("Looks {");
            true
        } else {
            false
        }
    }

    fn finish_looks(&mut self) {
        while self.step_one_look() {}
    }

    fn snapshot(&mut self) {
        let store = self.desk.there.0.borrow().store.clone();
        self.desk.there.0.borrow_mut().copy = Some(store);
    }

    fn restart(&mut self, how: Ends) {
        self.desk.restart(how);
        self.desk.does(|cx| set_local_public_key(cx, self.key));
        self.win = self.desk.window();
        self.desk.watch(&mut self.win, &[ViewName::Confirmations, ViewName::Projects]);
        let _ = self.desk.hears(&mut self.win);
    }

    fn stored_project_folders(&self) -> Vec<String> {
        self.desk
            .there
            .0
            .borrow()
            .store
            .iter()
            .filter(|((t, _), _)| t == "projects")
            .filter_map(|(_, row)| serde_json::from_str::<serde_json::Value>(row).ok()?.get("folder")?.as_str().map(str::to_owned))
            .collect()
    }
}

fn enable_reachable(desk: &mut Desk, win: &mut Someone) {
    if is_reachable(desk.model()) {
        return;
    }
    let _ = desk.hears(win);
    desk.asks(win, MachineSetReachable { on: true });
    if let Some((ask, _, token)) = desk.question(win) {
        desk.asks(win, ConfirmAccept { ask, token });
        let _ = desk.heard(win);
    }
}

#[derive(Clone, Default)]
struct HubCheckpoint {
    obligations: BTreeMap<RequestId, String>,
    delivered: BTreeSet<RequestId>,
    reconciled_not_run: BTreeSet<RequestId>,
    reconciled_unknown: BTreeSet<RequestId>,
}

#[derive(Default)]
pub struct Machines {
    peer: Option<PeerCore>,
    /// Current connection generation on `run.desk` -> `peer`.
    conn_gen: Option<ConnGen>,
    /// Previous (stale) generation kept to inject late stale messages / closes.
    stale_gen: Option<ConnGen>,
    /// Server-side link id on `peer` for `run.desk`.
    peer_link: Option<LinkId>,
    /// In-flight client frames dispatched on A, waiting to arrive on B in a separate simulation step.
    wire_a_to_b: VecDeque<(ConnGen, LinkId, Vec<u8>)>,
    /// Whether `view.*` stream from `peer` -> `run.desk` is currently stalled.
    stalling_views: bool,
    stalled_views: VecDeque<(ConnGen, CoreMessage, usize)>,
    /// Monotonic counter for distinct folders posted to `peer`.
    seq: u64,
    /// History 1 (IMMUTABLE across the entire run): every `RequestId` ever allocated by `dispatch_on_link`.
    all_allocated_ids: BTreeSet<RequestId>,
    /// History 1b (IMMUTABLE across hub rollbacks): every `RequestId` whose terminal answer was acknowledged
    /// via `Received` on peer B in any hub timeline (even while views were stalled before barrier release,
    /// so peer B may legitimately discard it and answer `Unknown` after a hub-only rollback).
    ever_acked_terminal: BTreeSet<RequestId>,
    /// Terminal answers received on the active link whose `Received` ack is in flight to peer B.
    pending_ack_terminals: Vec<(ConnGen, u64, RequestId)>,
    /// History 2 (checkpointed with hub store): surviving hub-snapshot obligations since last confirmed removal.
    obligations: BTreeMap<RequestId, String>,
    /// Requests whose final answer was delivered to hub A (at most once per hub timeline!).
    delivered: BTreeSet<RequestId>,
    /// Requests reconciled as `NotRun` by peer B.
    reconciled_not_run: BTreeSet<RequestId>,
    /// Requests reconciled as `Unknown` by peer B (e.g. after peer store rollback).
    reconciled_unknown: BTreeSet<RequestId>,
    /// Independent hub checkpoints aligned to `world.on_drive` (PowerCut) and `world.copy` (PutBack).
    on_drive_checkpoint: HubCheckpoint,
    copy_checkpoint: Option<HubCheckpoint>,
    seen_hub_starts: u64,
    seen_hub_lost: u64,
    seen_put_back_count: u64,
    /// Pending `MachineRemove` request index in `run.judge.book` awaiting confirmation + deletion.
    pending_remove: Option<usize>,
    /// Folders posted by `peer`'s own local window (plan §7 point 5).
    remote_window_titles: BTreeSet<String>,
    /// Whether `peer`'s store was ever rolled back.
    peer_rolled_back: bool,
}

impl Machines {
    fn snapshot_checkpoint(&self) -> HubCheckpoint {
        HubCheckpoint {
            obligations: self.obligations.clone(),
            delivered: self.delivered.clone(),
            reconciled_not_run: self.reconciled_not_run.clone(),
            reconciled_unknown: self.reconciled_unknown.clone(),
        }
    }

    fn restore_checkpoint(&mut self, cp: HubCheckpoint) {
        self.obligations = cp.obligations;
        self.delivered = cp.delivered;
        self.reconciled_not_run = cp.reconciled_not_run;
        self.reconciled_unknown = cp.reconciled_unknown;
    }

    fn sync_hub_lifecycle(&mut self, run: &mut Run) {
        let put_back_count = run.judge.reached.get("an older store was put back").copied().unwrap_or(0);
        if run.starts > self.seen_hub_starts {
            // Hub restarted! Live link & wire state are gone.
            self.conn_gen = None;
            self.stale_gen = None;
            self.peer_link = None;
            self.wire_a_to_b.clear();
            self.stalled_views.clear();
            self.pending_ack_terminals.clear();

            if put_back_count > self.seen_put_back_count {
                // `Ends::PutBack`: restore surviving obligations from the independent `copy_checkpoint`
                // while keeping `all_allocated_ids` IMMUTABLE and NEVER disabling reconciliation checks!
                let cp = self.copy_checkpoint.clone().unwrap_or_default();
                self.restore_checkpoint(cp);
            } else if run.lost > self.seen_hub_lost {
                // `Ends::PowerCut`: restore surviving obligations from `on_drive_checkpoint`.
                let cp = self.on_drive_checkpoint.clone();
                self.restore_checkpoint(cp);
            }
            // `Ends::Killed`: `world.store` survived intact -> `self.obligations` stays unchanged!

            self.seen_hub_starts = run.starts;
            self.seen_hub_lost = run.lost;
            self.seen_put_back_count = put_back_count;
        }

        self.observe_pending_remove(run);

        if !run.is_dead() {
            let (on_drive_synced, copy_synced) = {
                let world = run.desk.there.0.borrow();
                (world.on_drive == world.store, world.copy.as_ref() == Some(&world.store))
            };
            if on_drive_synced {
                self.on_drive_checkpoint = self.snapshot_checkpoint();
            }
            if copy_synced {
                self.copy_checkpoint = Some(self.snapshot_checkpoint());
            }
        }
    }

    fn observe_pending_remove(&mut self, run: &mut Run) {
        let Some(n) = self.pending_remove else { return };
        let Some(asked) = run.judge.book.get(n) else {
            self.pending_remove = None;
            return;
        };
        let end = asked.end.clone();
        let is_heard = asked.is_heard;
        match end {
            Some(Final::Ok(_)) => {
                if run.is_dead() {
                    return;
                }
                let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else {
                    self.pending_remove = None;
                    return;
                };
                // Only retire expectations & credit coverage after BOTH confirmed `Final::Ok` AND observed deletion!
                assert!(record_of(run.desk.model(), peer_id).is_none(), "confirmed MachineRemove must delete peer record on hub A");
                self.pending_remove = None;

                // Mirror removal on peer B so both sides are cleanly unpaired and ready to re-pair.
                let id_a = run.desk.model().engine.machine();
                if let Some(peer) = &mut self.peer
                    && record_of(peer.desk.model(), id_a).is_some()
                {
                    let _ = peer.desk.hears(&mut peer.win);
                    peer.desk.asks(&mut peer.win, MachineRemove { machine: id_a });
                    if let Some((ask, _, token)) = peer.desk.question(&mut peer.win) {
                        peer.desk.asks(&mut peer.win, ConfirmAccept { ask, token });
                        let _ = peer.desk.heard(&mut peer.win);
                    }
                }
                self.peer_link = None;
                self.conn_gen = None;
                self.stale_gen = None;
                self.wire_a_to_b.clear();
                self.stalled_views.clear();
                self.obligations.clear();
                self.delivered.clear();
                self.reconciled_not_run.clear();
                self.reconciled_unknown.clear();
                run.reached("removed and ready to re-pair");
            }
            Some(Final::Refused(_)) => {
                // Refused or cancelled: machine stays paired, expectations stay intact, no coverage credit!
                self.pending_remove = None;
            }
            None if is_heard => {
                self.pending_remove = None;
            }
            None => {}
        }
    }

    fn ensure_peer(&mut self, run: &mut Run) -> &mut PeerCore {
        if self.peer.is_none() {
            run.does(|cx| set_local_public_key(cx, PublicKey([0x1A; 32])));
            let mut peer = PeerCore::new();
            peer.snapshot();
            self.peer = Some(peer);
        }
        self.peer.as_mut().expect("just created")
    }

    fn is_paired_on_both(&self, run: &Run) -> bool {
        let Some(peer) = &self.peer else { return false };
        let id_a = run.desk.model().engine.machine();
        record_of(run.desk.model(), peer.id).is_some() && record_of(peer.desk.model(), id_a).is_some()
    }

    fn apply_effects(&mut self, run: &mut Run, peer_id: MachineId, eff: deckhand_core::machines::LinkEffects, outbound: &mut Vec<deckhand_protocol::message::ClientMessage>) {
        for rel in eff.released {
            assert!(self.delivered.insert(rel.id), "duplicate delivery of {} across link/cut", rel.id);
            self.ever_acked_terminal.insert(rel.id);
            let reply: ProjectReply = rel.answer.read::<ProjectAdd>().expect("delivered ProjectAdd reply must parse");
            assert_eq!(reply.project.machine, Some(peer_id), "delivered ProjectAdd reply must tag peer id");
            run.reached("remote result delivered through barrier");
        }
        for (target, outcome) in eff.reconciled {
            match outcome {
                RequestOutcomeReply::NotRun(_) => {
                    self.reconciled_not_run.insert(target);
                    run.reached("unreceived request reconciled as NotRun");
                }
                RequestOutcomeReply::Unknown(_) => {
                    self.reconciled_unknown.insert(target);
                }
                RequestOutcomeReply::Running(_) | RequestOutcomeReply::Done(_) | RequestOutcomeReply::Refused(_) => {}
            }
        }
        outbound.extend(eff.send);
    }

    fn flush_due_send_effects(&mut self, run: &mut Run) -> bool {
        if run.is_dead() {
            return false;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return false };
        let Some(cur_gen) = current_gen(run.desk.model(), peer_id) else { return false };
        let Some(link) = self.peer_link else { return false };
        let mut effs = Vec::new();
        run.does(|cx| effs = take_pending_effects(cx, peer_id));
        if run.is_dead() {
            return false;
        }
        let mut sent = false;
        if let Some(peer) = &mut self.peer {
            for eff in effs {
                if let LinkEffect::Send { conn_gen, messages, .. } = eff
                    && conn_gen == cur_gen
                {
                    for msg in messages {
                        peer.desk.turn(Event::Said { link, bytes: write(&msg) });
                        sent = true;
                    }
                }
            }
        }
        sent
    }

    fn pump_peer_to_hub(&mut self, run: &mut Run) -> bool {
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return false };
        let Some(conn_gen) = current_gen(run.desk.model(), peer_id) else { return false };
        let Some(link) = self.peer_link else { return false };
        if run.is_dead() || is_disk_full(run) {
            return false;
        }
        let mut moved = false;
        for _ in 0..16 {
            let msgs = {
                let Some(peer) = &mut self.peer else { break };
                peer.desk.reads(link)
            };
            if msgs.is_empty() {
                break;
            }
            moved = true;
            let mut outbound = Vec::new();
            for msg in msgs {
                let encoded = write(&msg).len();
                let is_view = matches!(msg, CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) | CoreMessage::ViewLarge(_));
                if is_view && self.stalling_views {
                    self.stalled_views.push_back((conn_gen, msg, encoded));
                    run.reached("view stream stalled");
                    continue;
                }
                if let Some((serial, id)) = match &msg {
                    CoreMessage::Result(r) if matches!(r.result, deckhand_protocol::message::Said::Final(_)) => Some((r.serial.get(), r.id)),
                    CoreMessage::Finished(f) => Some((f.serial.get(), f.id)),
                    _ => None,
                } {
                    self.pending_ack_terminals.push((conn_gen, serial, id));
                }
                let mut result = None;
                run.does(|cx| {
                    result = Some(on_core_message(cx, peer_id, conn_gen, msg, encoded));
                });
                if run.is_dead() {
                    return moved;
                }
                let eff = result.expect("ran").expect("honest two-core link must never raise PeerViolation");
                self.apply_effects(run, peer_id, eff, &mut outbound);
            }
            let Some(peer) = &mut self.peer else { break };
            for out in outbound {
                if let deckhand_protocol::message::ClientMessage::Received(ref r) = out {
                    let up_to = r.serial.get();
                    let acked = &mut self.ever_acked_terminal;
                    self.pending_ack_terminals.retain(|&(g, s, id)| {
                        if g == conn_gen && s <= up_to {
                            acked.insert(id);
                            false
                        } else {
                            g == conn_gen
                        }
                    });
                }
                peer.desk.turn(Event::Said { link, bytes: write(&out) });
            }
        }
        moved
    }

    fn flush_stalled(&mut self, run: &mut Run) {
        if run.is_dead() || is_disk_full(run) {
            return;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return };
        while let Some((conn_gen, msg, encoded)) = self.stalled_views.pop_front() {
            let mut result = None;
            run.does(|cx| {
                result = Some(on_core_message(cx, peer_id, conn_gen, msg, encoded));
            });
            if run.is_dead() {
                return;
            }
            let eff = result.expect("ran").expect("honest stalled view must never raise PeerViolation");
            let mut outbound = Vec::new();
            self.apply_effects(run, peer_id, eff, &mut outbound);
            if let (Some(peer), Some(link)) = (&mut self.peer, self.peer_link) {
                for out in outbound {
                    peer.desk.turn(Event::Said { link, bytes: write(&out) });
                }
            }
        }
    }

    fn reconnect_now(&mut self, run: &mut Run) -> bool {
        if run.is_dead() || is_disk_full(run) || self.pending_remove.is_some() || !self.is_paired_on_both(run) {
            return false;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return false };
        if !is_enabled(run.desk.model()) || !record_of(run.desk.model(), peer_id).is_some_and(|r| r.enabled) {
            return false;
        }
        let id_a = run.desk.model().engine.machine();
        let prev_gen = self.conn_gen;
        let mut adopted = None;
        run.does(|cx| {
            adopted = Some(adopt_connection(cx, peer_id));
        });
        if run.is_dead() {
            return false;
        }
        let (new_gen, hello) = adopted.expect("ran").expect("adopt_connection must succeed when paired, enabled, and disk writable");
        self.stale_gen = prev_gen.or(self.stale_gen);
        self.conn_gen = Some(new_gen);
        self.wire_a_to_b.clear();

        let Some(peer) = self.peer.as_mut() else { return false };
        enable_reachable(&mut peer.desk, &mut peer.win);
        let link = peer.desk.connects(&Peer::Machine { machine: id_a });
        peer.desk.turn(Event::Said { link, bytes: write_hello(&hello) });
        self.peer_link = Some(link);
        true
    }
}

impl Lane for Machines {
    const STEPS: &[Step<Self>] = &[
        ("pair", 6, Self::pair),
        ("connect", 7, Self::connect),
        ("send_command", 9, Self::send_command),
        ("deliver_to_peer", 10, Self::deliver_to_peer),
        ("step_peer_work", 9, Self::step_peer_work),
        ("pump_peer", 9, Self::pump_peer),
        ("remote_window", 5, Self::remote_window),
        ("toggle_view_stall", 5, Self::toggle_view_stall),
        ("cut_link", 5, Self::cut_link),
        ("stale_old_gen", 4, Self::stale_old_gen),
        ("peer_crash_or_rollback", 3, Self::peer_crash_or_rollback),
        ("remove_and_repair", 2, Self::remove_and_repair),
    ];
    const SOMETIMES: &[&str] =
        &["two cores paired", "view stream stalled", "remote result delivered through barrier", "stale connection ignored", "peer killed or rolled back", "removed and ready to re-pair"];

    fn always(&mut self, run: &mut Run) {
        self.sync_hub_lifecycle(run);
        if let Some(peer) = &self.peer {
            peer.desk.core.check();
            if !run.is_dead() && record_of(run.desk.model(), peer.id).is_some() {
                let folders = peer.stored_project_folders();
                let unique: BTreeSet<&String> = folders.iter().collect();
                assert_eq!(folders.len(), unique.len(), "duplicate project stored in peer store: {folders:?}");
            }
        }
    }

    fn heals(&mut self, run: &mut Run) {
        self.sync_hub_lifecycle(run);
        self.stalling_views = false;
        self.flush_stalled(run);
        while self.deliver_one(run) {}
        if let Some(peer) = &mut self.peer {
            peer.finish_looks();
        }
        self.flush_due_send_effects(run);
        self.pump_peer_to_hub(run);
    }

    fn at_rest(&mut self, run: &mut Run) {
        self.sync_hub_lifecycle(run);
        if run.is_dead() {
            return;
        }
        self.stalling_views = false;
        if let Some(peer_id) = self.peer.as_ref().map(|p| p.id)
            && self.is_paired_on_both(run)
            && current_gen(run.desk.model(), peer_id).is_none()
        {
            assert!(self.reconnect_now(run), "reconnect_now must succeed at rest when paired on both");
        }
        // Quiesce all in-flight wire frames, peer async looks, stalled views, reconciliation probes,
        // and any follow-up `request.outcome` polls for restored `Running` requests!
        for _ in 0..12 {
            let mut progress = false;
            while self.deliver_one(run) {
                progress = true;
            }
            if let Some(peer) = &mut self.peer {
                while peer.step_one_look() {
                    progress = true;
                }
            }
            if !self.stalled_views.is_empty() {
                self.flush_stalled(run);
                progress = true;
            }
            if self.flush_due_send_effects(run) {
                progress = true;
            }
            if self.pump_peer_to_hub(run) {
                progress = true;
            }
            if !progress {
                // Check if any restored `Running` slot is waiting on its `OUTCOME_POLL_WAIT` timer.
                let has_unresolved = self.obligations.keys().any(|id| !self.delivered.contains(id) && !self.reconciled_not_run.contains(id) && !self.reconciled_unknown.contains(id));
                if has_unresolved && self.is_paired_on_both(run) {
                    run.later(OUTCOME_POLL_WAIT);
                    if self.flush_due_send_effects(run) || self.pump_peer_to_hub(run) {
                        continue;
                    }
                }
                break;
            }
        }

        let paired_both = self.is_paired_on_both(run);
        let Some(peer) = &mut self.peer else { return };
        peer.desk.core.check();
        let peer_id = peer.id;

        if let Some(views) = views_of(run.desk.model(), peer_id)
            && let Some(projects) = &views.projects
        {
            for id in projects.0.keys() {
                assert_eq!(id.machine, Some(peer_id), "mirrored project id must carry peer identity");
            }
        }

        // NEVER disable reconciliation checks after hub rollback!
        // Every surviving hub-snapshot obligation in `self.obligations` MUST reach its exact terminal resolution.
        if paired_both {
            let peer_folders: BTreeSet<String> = peer.stored_project_folders().into_iter().collect();
            let mirror_names: BTreeSet<String> =
                views_of(run.desk.model(), peer_id).and_then(|v| v.projects.as_ref()).map(|t| t.0.values().map(|r| r.name.as_str().to_owned()).collect()).unwrap_or_default();

            if !self.peer_rolled_back {
                for (req_id, path) in &self.obligations {
                    let delivered = self.delivered.contains(req_id);
                    let not_run = self.reconciled_not_run.contains(req_id);
                    let discarded_after_hub_rollback = self.reconciled_unknown.contains(req_id) && self.ever_acked_terminal.contains(req_id);
                    assert!(
                        delivered || not_run || discarded_after_hub_rollback,
                        "surviving obligation {req_id} ({path}) was neither delivered, NotRun, nor peer-discarded after hub rollback at rest"
                    );
                    assert!(!(delivered && not_run), "obligation {req_id} both delivered and NotRun");
                    let name = path.rsplit('/').next().unwrap_or(path);
                    if delivered || discarded_after_hub_rollback {
                        assert!(peer_folders.contains(path), "delivered/committed {req_id} ({path}) missing from peer store");
                        assert!(mirror_names.contains(name), "delivered/committed {req_id} ({name}) missing from hub mirror");
                    } else {
                        assert!(!peer_folders.contains(path), "NotRun {req_id} ({path}) unexpectedly present in peer store");
                    }
                }
                for path in &self.remote_window_titles {
                    let name = path.rsplit('/').next().unwrap_or(path);
                    assert!(peer_folders.contains(path), "remote window project {path} missing from peer store");
                    assert!(mirror_names.contains(name), "remote window project {name} missing from hub mirror");
                }
            } else {
                for (req_id, path) in &self.obligations {
                    assert!(
                        self.delivered.contains(req_id) || self.reconciled_not_run.contains(req_id) || self.reconciled_unknown.contains(req_id),
                        "surviving obligation {req_id} ({path}) stranded after peer rollback"
                    );
                }
            }
        }
    }
}

impl Machines {
    fn deliver_one(&mut self, run: &mut Run) -> bool {
        let Some((frame_gen, link, bytes)) = self.wire_a_to_b.pop_front() else {
            return false;
        };
        let Some(peer) = self.peer.as_mut() else {
            return false;
        };
        let peer_id = peer.id;
        if current_gen(run.desk.model(), peer_id) != Some(frame_gen) || self.peer_link != Some(link) {
            return true;
        }
        peer.desk.turn(Event::Said { link, bytes });
        true
    }

    fn pair(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        self.observe_pending_remove(run);
        if run.is_dead() || is_disk_full(run) || self.pending_remove.is_some() || self.is_paired_on_both(run) || !is_enabled(run.desk.model()) {
            return None;
        }
        let id_a = run.desk.model().engine.machine();
        let peer_id;
        let peer_key;
        {
            let peer = self.ensure_peer(run);
            if run.is_dead() {
                return None;
            }
            peer_id = peer.id;
            peer_key = peer.key;
            enable_reachable(&mut peer.desk, &mut peer.win);
            if let Some(hb) = pending_handle_of(peer.desk.model(), id_a) {
                peer.desk.does(|cx| {
                    let _ = cancel_pair(cx, &hb);
                });
            }
        }
        if let Some(handle) = pending_handle_of(run.desk.model(), peer_id) {
            run.does(|cx| {
                let _ = cancel_pair(cx, &handle);
            });
            if run.is_dead() {
                return None;
            }
        }
        let mut step1 = None;
        run.does(|cx| {
            set_local_public_key(cx, PublicKey([0x1A; 32]));
            step1 = Some(begin_pair_with_identity(cx, peer_id, peer_key, "Sim-Peer-B", PairedHow::Ssh { target: line("me@sim-peer") }, &[line("100.64.0.9:7434")]));
        });
        if run.is_dead() {
            return None;
        }
        let (handle_a, offer) = step1.expect("ran").expect("begin_pair_with_identity must succeed when preconditions hold");
        let peer = self.peer.as_mut().expect("peer exists");
        let (handle_b, commit) = peer.desk.tries(|cx| accept_pair_offer(cx, offer, peer_key, &[line("100.64.0.9:7434")])).expect("accept_pair_offer must succeed");
        let resp_rev = commit.responder_removal_rev;
        let mut local_res = None;
        run.does(|cx| {
            local_res = Some(commit_pair_local(cx, &handle_a, commit));
        });
        if run.is_dead() {
            return None;
        }
        local_res.expect("ran").expect("commit_pair_local must succeed");
        peer.desk.tries(|cx| commit_pair_remote(cx, &handle_b, resp_rev)).expect("commit_pair_remote must succeed");
        peer.snapshot();
        run.reached("two cores paired");
        Some(())
    }

    fn connect(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if !self.reconnect_now(run) {
            return None;
        }
        self.pump_peer_to_hub(run);
        Some(())
    }

    /// Step 1 of command execution: dispatch on hub A and enqueue the bytes onto the simulated wire.
    fn send_command(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || is_disk_full(run) || self.pending_remove.is_some() || !self.is_paired_on_both(run) {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let conn_gen = current_gen(run.desk.model(), peer_id)?;
        if !matches!(link_state(run.desk.model(), peer_id), Some(MachineState::Online | MachineState::Stale)) {
            return None;
        }
        let link = self.peer_link?;
        self.seq += 1;
        let path = format!("/work/hub-cmd-{}", self.seq);
        if let Some(peer) = &self.peer {
            peer.desk.there.0.borrow().files.folder(&path);
        }
        let cmd = ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new(&path).expect("path"), machine: None }) }.into();
        let mut dispatched = None;
        run.does(|cx| {
            dispatched = Some(dispatch_on_link(cx, peer_id, conn_gen, cmd));
        });
        if run.is_dead() {
            return None;
        }
        match dispatched.expect("ran") {
            Ok((req_id, msg)) => {
                assert!(self.all_allocated_ids.insert(req_id), "request id {req_id} was reused across hub rollback or restart!");
                self.obligations.insert(req_id, path);
                self.wire_a_to_b.push_back((conn_gen, link, write(&msg)));
                Some(())
            }
            Err(refusal) => {
                assert_eq!(refusal.code(), ErrorCode::QueueFull, "unexpected dispatch_on_link failure when online & writable: {refusal:?}");
                None
            }
        }
    }

    fn deliver_to_peer(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || self.wire_a_to_b.is_empty() {
            return None;
        }
        self.deliver_one(run).then_some(())
    }

    fn step_peer_work(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() {
            return None;
        }
        self.peer.as_mut()?.step_one_look().then_some(())
    }

    fn pump_peer(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || is_disk_full(run) {
            return None;
        }
        let sent = self.flush_due_send_effects(run);
        let pumped = self.pump_peer_to_hub(run);
        (sent || pumped).then_some(())
    }

    fn remote_window(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() {
            return None;
        }
        let peer = self.peer.as_mut()?;
        self.seq += 1;
        let path = format!("/work/peer-win-{}", self.seq);
        peer.desk.there.0.borrow().files.folder(&path);
        peer.desk.asks(&mut peer.win, ProjectAdd { what: NewProject::Folder(FolderProject { folder: FileArg::new(&path).expect("path"), machine: None }) });
        peer.finish_looks();
        let _ = peer.desk.heard(&mut peer.win);
        self.remote_window_titles.insert(path);
        Some(())
    }

    fn toggle_view_stall(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || self.peer.is_none() {
            return None;
        }
        self.stalling_views = !self.stalling_views;
        if !self.stalling_views {
            self.flush_stalled(run);
            self.pump_peer_to_hub(run);
        }
        Some(())
    }

    fn cut_link(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || is_disk_full(run) {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let conn_gen = current_gen(run.desk.model(), peer_id)?;
        if let Some(link) = self.peer_link.take()
            && let Some(peer) = &mut self.peer
        {
            peer.desk.turn(Event::Closed { link, by_them: false });
        }
        self.wire_a_to_b.clear();
        self.stalled_views.clear();
        self.pending_ack_terminals.clear();
        run.does(|cx| {
            assert!(on_disconnect(cx, peer_id, conn_gen, MachineState::Offline, Some(line("sim cut")), None));
        });
        Some(())
    }

    fn stale_old_gen(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() {
            return None;
        }
        let stale = self.stale_gen?;
        let peer_id = self.peer.as_ref()?.id;
        let cur = current_gen(run.desk.model(), peer_id)?;
        if stale == cur {
            return None;
        }
        let state_before = link_state(run.desk.model(), peer_id);
        let mut applied = true;
        run.does(|cx| {
            applied = on_disconnect(cx, peer_id, stale, MachineState::Offline, Some(line("late stale close")), None);
        });
        assert!(!applied, "stale ConnGen close must be ignored");
        assert_eq!(link_state(run.desk.model(), peer_id), state_before);
        run.reached("stale connection ignored");
        Some(())
    }

    fn peer_crash_or_rollback(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        if run.is_dead() || is_disk_full(run) || self.peer.is_none() {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let conn_gen = current_gen(run.desk.model(), peer_id);
        self.peer_link = None;
        self.wire_a_to_b.clear();
        self.stalled_views.clear();
        self.pending_ack_terminals.clear();
        if let Some(g) = conn_gen {
            run.does(|cx| {
                let _ = on_disconnect(cx, peer_id, g, MachineState::Offline, Some(line("peer died")), None);
            });
            if run.is_dead() {
                return None;
            }
        }
        let rollback = dice.below(3) == 0;
        let peer = self.peer.as_mut()?;
        if rollback && peer.desk.there.0.borrow().copy.is_some() {
            peer.desk.there.0.borrow_mut().wall = -5_000;
            peer.restart(Ends::PutBack);
            self.peer_rolled_back = true;
        } else {
            peer.restart(Ends::Killed);
        }
        run.reached("peer killed or rolled back");
        Some(())
    }

    fn remove_and_repair(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        self.observe_pending_remove(run);
        if run.is_dead() || is_disk_full(run) || self.pending_remove.is_some() || !self.is_paired_on_both(run) || !run.is_here(crate::run::WINDOW) {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        // Request removal via `run.asks` and track by `run.next_request()`.
        // Obligations and coverage are ONLY retired/credited in `observe_pending_remove` after
        // observed confirmation (`Final::Ok`) and deletion (`record_of == None`)!
        let n = run.next_request();
        run.asks(crate::run::WINDOW, MachineRemove { machine: peer_id }, vec![Does::shared("machines", &peer_id, serde_json::Value::Null).loses("machines", &peer_id)]);
        self.pending_remove = Some(n);
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lane::{Dice, Lane};

    #[test]
    fn a_remote_project_is_shown_here_but_never_passed_to_a_third_viewer() {
        use deckhand_core::views::{See, build};
        use deckhand_protocol::caller::Caller;
        let mut run = Run::new(false);
        let mut m = Machines::default();
        let mut dice = Dice(42);
        m.pair(&mut run, &mut dice).unwrap();
        m.connect(&mut run, &mut dice).unwrap();
        m.send_command(&mut run, &mut dice).unwrap();
        m.at_rest(&mut run);
        let peer = m.peer.as_ref().unwrap();
        let projects = |who| build(&See { model: run.desk.model(), who, client: None }, &[ViewName::Projects]).projects.unwrap().0;
        let shown = projects(&Caller::UserHere {});
        assert!(shown.keys().any(|id| id.machine == Some(peer.id)));
        assert!(projects(&Caller::UserElsewhere { machine: MachineId([3; 8]) }).keys().all(|id| id.machine.is_none()));
        assert!(run.desk.there.0.borrow().store.keys().all(|(table, _)| table != "projects"));
        assert_eq!(peer.stored_project_folders().len(), 1);
    }

    #[test]
    fn stalled_view_acked_terminal_then_hub_rollback_reconciles_unknown_cleanly() {
        let mut run = Run::new(false);
        let mut m = Machines::default();
        let mut dice = Dice(42);
        assert!(m.pair(&mut run, &mut dice).is_some());
        assert!(m.connect(&mut run, &mut dice).is_some());
        assert!(m.is_paired_on_both(&run));

        // 1. Stall views and dispatch a remote ProjectAdd; snapshot hub A while obligation is outstanding.
        m.stalling_views = true;
        assert!(m.send_command(&mut run, &mut dice).is_some());
        assert_eq!(m.obligations.len(), 1);
        let req_id = *m.obligations.keys().next().unwrap();
        {
            let mut world = run.desk.there.0.borrow_mut();
            let snap = world.store.clone();
            world.copy = Some(snap);
        }
        m.sync_hub_lifecycle(&mut run);
        assert!(m.copy_checkpoint.as_ref().is_some_and(|cp| cp.obligations.contains_key(&req_id)));

        // 2. Peer executes and sends terminal; hub A acknowledges (`Received`) while terminal stays held behind stalled views.
        assert!(m.deliver_one(&mut run));
        m.peer.as_mut().unwrap().finish_looks();
        assert!(m.pump_peer_to_hub(&mut run));
        assert!(m.delivered.is_empty(), "terminal must remain held behind stalled views");
        assert!(m.ever_acked_terminal.contains(&req_id), "Received ack to peer must record acknowledged terminal");

        // 3. Roll back hub A alone (`Ends::PutBack`) to its outstanding-request snapshot; peer B legitimately discarded the acked result.
        run.dies_now(Ends::PutBack, true);
        run.look();
        m.at_rest(&mut run);
        assert!(m.reconciled_unknown.contains(&req_id), "peer B must report Unknown for the discarded acked result");
    }
}

//! `deckhand_core::machines` in the simulator: two real cores in one world (`run.desk` as hub A and a
//! second real `Desk` as peer B), proving plan §7 points 1, 5, and 7 across link cuts between every phase
//! (dispatch / wire delivery / peer work / answer pump), stalled view streams, racing connections, kills,
//! store rollbacks on either side, remote window edits, and removal + re-pairing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_core::{
    engine::{
        io::{Event, LinkId, Peer},
        testing::{Desk, Ends, Someone, setup},
    },
    machines::{
        ConnGen, PairedHow, PublicKey, accept_pair_offer, adopt_connection, begin_pair_with_identity, cancel_pair, commit_pair_local, commit_pair_remote, current_gen, dispatch_on_link, is_reachable,
        link_state, on_core_message, on_disconnect, pending_handle_of, record_of, set_local_public_key, views_of,
    },
};
use deckhand_protocol::{
    command::desk::{ConfirmAccept, FolderProject, MachineRemove, MachineSetReachable, NewProject, ProjectAdd, ProjectReply, RequestOutcomeReply},
    hello::write_hello,
    id::{MachineId, RequestId},
    message::{CoreMessage, write},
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
        // Distinct MachineId from `run.desk` so self-pairing never triggers.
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

#[derive(Default)]
pub struct Machines {
    peer: Option<PeerCore>,
    /// Current connection generation on `run.desk` -> `peer`.
    conn_gen: Option<ConnGen>,
    /// Previous (stale) generation kept to inject late stale messages / closes.
    stale_gen: Option<ConnGen>,
    /// Server-side link id on `peer` for `run.desk`.
    peer_link: Option<LinkId>,
    /// In-flight client frames dispatched on A, waiting to arrive on B in a separate simulation step!
    wire_a_to_b: VecDeque<(ConnGen, LinkId, Vec<u8>)>,
    /// Whether `view.*` stream from `peer` -> `run.desk` is currently stalled.
    stalling_views: bool,
    stalled_views: VecDeque<(ConnGen, CoreMessage, usize)>,
    /// Monotonic counter for distinct titles posted to `peer`.
    seq: u64,
    /// Dispatched requests since last removal: `RequestId -> folder path`.
    dispatched: BTreeMap<RequestId, String>,
    /// Requests whose final answer was delivered to hub A (at most once!).
    delivered: BTreeSet<RequestId>,
    /// Requests reconciled as `NotRun` by peer B.
    reconciled_not_run: BTreeSet<RequestId>,
    /// Requests reconciled as `Unknown` by peer B (e.g. after peer store rollback).
    reconciled_unknown: BTreeSet<RequestId>,
    /// Folders posted by `peer`'s own local window (plan §7 point 5).
    remote_window_titles: BTreeSet<String>,
    /// Whether `peer`'s store was ever rolled back (invalidating exact title counts for prior rolled-back ops).
    peer_rolled_back: bool,
}

impl Machines {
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

    fn pump_peer_to_hub(&mut self, run: &mut Run) -> bool {
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return false };
        let Some(conn_gen) = current_gen(run.desk.model(), peer_id) else { return false };
        let Some(link) = self.peer_link else { return false };
        if run.is_dead() {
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
                let mut result = None;
                run.does(|cx| {
                    result = Some(on_core_message(cx, peer_id, conn_gen, msg, encoded));
                });
                let eff = result.expect("ran").expect("honest two-core link must never raise PeerViolation");
                self.apply_effects(run, peer_id, eff, &mut outbound);
            }
            let Some(peer) = &mut self.peer else { break };
            for out in outbound {
                peer.desk.turn(Event::Said { link, bytes: write(&out) });
            }
        }
        moved
    }

    fn flush_stalled(&mut self, run: &mut Run) {
        if run.is_dead() {
            return;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return };
        while let Some((conn_gen, msg, encoded)) = self.stalled_views.pop_front() {
            let mut result = None;
            run.does(|cx| {
                result = Some(on_core_message(cx, peer_id, conn_gen, msg, encoded));
            });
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
        if run.is_dead() || !self.is_paired_on_both(run) {
            return false;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return false };
        let id_a = run.desk.model().engine.machine();
        let prev_gen = self.conn_gen;
        let mut adopted = None;
        run.does(|cx| {
            adopted = adopt_connection(cx, peer_id).ok();
        });
        let Some((new_gen, hello)) = adopted else { return false };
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
        if let Some(peer) = &self.peer {
            // Check BOTH cores' invariants on every step!
            peer.desk.core.check();
            if !run.is_dead() && record_of(run.desk.model(), peer.id).is_some() {
                // Verify no project folder was stored TWICE in peer's store!
                let folders = peer.stored_project_folders();
                let unique: BTreeSet<&String> = folders.iter().collect();
                assert_eq!(folders.len(), unique.len(), "duplicate project stored in peer store: {folders:?}");
            }
        }
    }

    fn heals(&mut self, run: &mut Run) {
        self.stalling_views = false;
        self.flush_stalled(run);
        while self.deliver_one(run) {}
        if let Some(peer) = &mut self.peer {
            peer.finish_looks();
        }
        self.pump_peer_to_hub(run);
    }

    fn at_rest(&mut self, run: &mut Run) {
        if run.is_dead() {
            return;
        }
        self.stalling_views = false;
        if let Some(peer_id) = self.peer.as_ref().map(|p| p.id)
            && self.is_paired_on_both(run)
            && current_gen(run.desk.model(), peer_id).is_none()
        {
            self.reconnect_now(run);
        }
        // Quiesce all in-flight wire frames, peer async looks, stalled views, and reconciliation probes!
        for _ in 0..8 {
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
            if self.pump_peer_to_hub(run) {
                progress = true;
            }
            if !progress {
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

        let hub_rolled_back = run.judge.reached.contains_key("an older store was put back");
        if paired_both && !hub_rolled_back {
            let peer_folders: BTreeSet<String> = peer.stored_project_folders().into_iter().collect();
            let mirror_names: BTreeSet<String> =
                views_of(run.desk.model(), peer_id).and_then(|v| v.projects.as_ref()).map(|t| t.0.values().map(|r| r.name.as_str().to_owned()).collect()).unwrap_or_default();

            if !self.peer_rolled_back {
                // Every dispatched request must either be delivered + stored on B (and mirrored on A!),
                // OR explicitly reconciled as `NotRun` + absent from B's store! Never silently dropped!
                for (req_id, path) in &self.dispatched {
                    let delivered = self.delivered.contains(req_id);
                    let not_run = self.reconciled_not_run.contains(req_id);
                    assert!(delivered || not_run, "dispatched request {req_id} ({path}) was neither delivered nor reconciled NotRun at rest");
                    assert!(!(delivered && not_run), "request {req_id} both delivered and NotRun");
                    let name = path.rsplit('/').next().unwrap_or(path);
                    if delivered {
                        assert!(peer_folders.contains(path), "delivered {req_id} ({path}) missing from peer store");
                        assert!(mirror_names.contains(name), "delivered {req_id} ({name}) missing from hub mirror");
                    } else {
                        assert!(!peer_folders.contains(path), "NotRun {req_id} ({path}) unexpectedly present in peer store");
                    }
                }
                // Every remote-window project must exist in peer B's store AND hub A's mirror!
                for path in &self.remote_window_titles {
                    let name = path.rsplit('/').next().unwrap_or(path);
                    assert!(peer_folders.contains(path), "remote window project {path} missing from peer store");
                    assert!(mirror_names.contains(name), "remote window project {name} missing from hub mirror");
                }
            } else {
                // Even after peer rollback, every dispatched request must reach a terminal resolution (delivered / NotRun / Unknown).
                for (req_id, path) in &self.dispatched {
                    assert!(
                        self.delivered.contains(req_id) || self.reconciled_not_run.contains(req_id) || self.reconciled_unknown.contains(req_id),
                        "dispatched request {req_id} ({path}) stranded after rollback"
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
            // Link was cut or replaced before this frame arrived on B; drop it on the wire!
            return true;
        }
        peer.desk.turn(Event::Said { link, bytes });
        true
    }

    fn pair(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || self.is_paired_on_both(run) {
            return None;
        }
        let peer_id;
        let peer_key;
        {
            let peer = self.ensure_peer(run);
            peer_id = peer.id;
            peer_key = peer.key;
            enable_reachable(&mut peer.desk, &mut peer.win);
        }
        if let Some(handle) = pending_handle_of(run.desk.model(), peer_id) {
            run.does(|cx| {
                let _ = cancel_pair(cx, &handle);
            });
        }
        let mut step1 = None;
        run.does(|cx| {
            set_local_public_key(cx, PublicKey([0x1A; 32]));
            step1 = begin_pair_with_identity(cx, peer_id, peer_key, "Sim-Peer-B", PairedHow::Ssh { target: line("me@sim-peer") }, &[line("100.64.0.9:7434")]).ok();
        });
        let (handle_a, offer) = step1?;
        let peer = self.peer.as_mut()?;
        let (handle_b, commit) = peer.desk.tries(|cx| accept_pair_offer(cx, offer, peer_key, &[line("100.64.0.9:7434")])).ok()?;
        let resp_rev = commit.responder_removal_rev;
        let mut committed_a = false;
        run.does(|cx| {
            committed_a = commit_pair_local(cx, &handle_a, commit).is_ok();
        });
        if !committed_a {
            return None;
        }
        peer.desk.tries(|cx| commit_pair_remote(cx, &handle_b, resp_rev)).ok()?;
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

    /// Step 1 of command execution: dispatch on hub A and enqueue the bytes onto the simulated wire (NO delivery/execution yet!).
    fn send_command(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || !self.is_paired_on_both(run) {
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
            dispatched = dispatch_on_link(cx, peer_id, conn_gen, cmd).ok();
        });
        let (req_id, msg) = dispatched?;
        self.dispatched.insert(req_id, path);
        self.wire_a_to_b.push_back((conn_gen, link, write(&msg)));
        Some(())
    }

    /// Step 2: deliver one queued wire frame from hub A into peer B (allowing cuts before delivery!).
    fn deliver_to_peer(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || self.wire_a_to_b.is_empty() {
            return None;
        }
        self.deliver_one(run).then_some(())
    }

    /// Step 3: let peer B finish one pending `Looks` work item (allowing cuts between execution and answer pumping!).
    fn step_peer_work(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() {
            return None;
        }
        self.peer.as_mut()?.step_one_look().then_some(())
    }

    /// Step 4: pump queued replies/views from peer B -> hub A.
    fn pump_peer(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() {
            return None;
        }
        self.pump_peer_to_hub(run).then_some(())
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
        if run.is_dead() {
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
        run.does(|cx| {
            on_disconnect(cx, peer_id, conn_gen, MachineState::Offline, Some(line("sim cut")), None);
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
        if run.is_dead() || self.peer.is_none() {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let conn_gen = current_gen(run.desk.model(), peer_id);
        self.peer_link = None;
        self.wire_a_to_b.clear();
        self.stalled_views.clear();
        if let Some(g) = conn_gen {
            run.does(|cx| {
                on_disconnect(cx, peer_id, g, MachineState::Offline, Some(line("peer died")), None);
            });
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
        // Credit removal ONLY when a window is actually attached to request `MachineRemove` on hub A!
        if run.is_dead() || !self.is_paired_on_both(run) || !run.is_here(crate::run::WINDOW) {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let id_a = run.desk.model().engine.machine();
        // Remove on peer B via confirmation.
        if let Some(peer) = &mut self.peer {
            let _ = peer.desk.hears(&mut peer.win);
            peer.desk.asks(&mut peer.win, MachineRemove { machine: id_a });
            if let Some((ask, _, token)) = peer.desk.question(&mut peer.win) {
                peer.desk.asks(&mut peer.win, ConfirmAccept { ask, token });
                let _ = peer.desk.heard(&mut peer.win);
            }
        }
        // Remove on hub A via `run.asks` so the simulator judge verifies the confirmation question and row deletion.
        run.asks(crate::run::WINDOW, MachineRemove { machine: peer_id }, vec![Does::shared("machines", &peer_id, serde_json::Value::Null).loses("machines", &peer_id)]);
        self.peer_link = None;
        self.conn_gen = None;
        self.stale_gen = None;
        self.wire_a_to_b.clear();
        self.stalled_views.clear();
        self.dispatched.clear();
        self.delivered.clear();
        self.reconciled_not_run.clear();
        self.reconciled_unknown.clear();
        run.reached("removed and ready to re-pair");
        Some(())
    }
}

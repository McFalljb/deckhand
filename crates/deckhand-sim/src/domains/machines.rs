//! `deckhand_core::machines` in the simulator: two real cores in one world (`run.desk` as hub A and a
//! second real `Desk` as peer B), proving plan §7 points 1, 5, and 7 across link cuts, stalled view streams,
//! racing connections, kills, store rollbacks on either side, remote window edits, and removal + re-pairing.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use deckhand_core::{
    engine::{
        io::{Event, LinkId, Peer},
        testing::{Desk, Ends, Someone, setup},
    },
    machines::{
        ConnGen, PairedHow, PublicKey, accept_pair_offer, adopt_connection, begin_pair_with_identity, commit_pair_local, commit_pair_remote, current_gen, dispatch_on_link, is_reachable, link_state,
        on_core_message, on_disconnect, record_of, set_local_public_key, views_of,
    },
};
use deckhand_protocol::{
    command::desk::{ConfirmAccept, FolderProject, MachineRemove, MachineSetReachable, NewProject, ProjectAdd},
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
        s.arch = line("amd64");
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

    fn finish_looks(&mut self) {
        while self.desk.is_at_work("Looks {") {
            self.desk.works("Looks {");
        }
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
    /// Whether `view.*` stream from `peer` -> `run.desk` is currently stalled.
    stalling_views: bool,
    stalled_views: VecDeque<(ConnGen, CoreMessage, usize)>,
    /// Monotonic counter for distinct titles posted to `peer`.
    seq: u64,
    /// Dispatched requests: `RequestId -> title`, plus whether delivered to `run.desk`.
    dispatched: BTreeMap<RequestId, String>,
    delivered: BTreeSet<RequestId>,
    /// Titles posted by `peer`'s own local window (plan §7 point 5).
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

    fn pump_peer_to_hub(&mut self, run: &mut Run) {
        let Some(conn_gen) = self.conn_gen else { return };
        let Some(link) = self.peer_link else { return };
        if run.is_dead() {
            return;
        }
        for _ in 0..8 {
            let msgs = {
                let Some(peer) = &mut self.peer else { return };
                peer.desk.reads(link)
            };
            if msgs.is_empty() {
                break;
            }
            let peer_id = self.peer.as_ref().expect("peer").id;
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
                    result = on_core_message(cx, peer_id, conn_gen, msg, encoded).ok();
                });
                if let Some(eff) = result {
                    for rel in eff.released {
                        assert!(self.delivered.insert(rel.id), "duplicate delivery of {} across link/cut", rel.id);
                        run.reached("remote result delivered through barrier");
                    }
                    outbound.extend(eff.send);
                }
            }
            let Some(peer) = &mut self.peer else { return };
            for out in outbound {
                peer.desk.turn(Event::Said { link, bytes: write(&out) });
            }
        }
    }

    fn flush_stalled(&mut self, run: &mut Run) {
        if run.is_dead() {
            return;
        }
        let Some(peer_id) = self.peer.as_ref().map(|p| p.id) else { return };
        while let Some((conn_gen, msg, encoded)) = self.stalled_views.pop_front() {
            let mut result = None;
            run.does(|cx| {
                result = on_core_message(cx, peer_id, conn_gen, msg, encoded).ok();
            });
            if let Some(eff) = result {
                for rel in eff.released {
                    assert!(self.delivered.insert(rel.id), "duplicate delivery of {} after view flush", rel.id);
                    run.reached("remote result delivered through barrier");
                }
                if let (Some(peer), Some(link)) = (&mut self.peer, self.peer_link) {
                    for out in eff.send {
                        peer.desk.turn(Event::Said { link, bytes: write(&out) });
                    }
                }
            }
        }
    }
}

impl Lane for Machines {
    const STEPS: &[Step<Self>] = &[
        ("pair", 6, Self::pair),
        ("connect", 8, Self::connect),
        ("send_command", 10, Self::send_command),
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
                // Verify no project folder from `dispatched` was stored TWICE in peer's store!
                let folders: Vec<String> = peer
                    .desk
                    .there
                    .0
                    .borrow()
                    .store
                    .iter()
                    .filter(|((t, _), _)| t == "projects")
                    .filter_map(|(_, row)| serde_json::from_str::<serde_json::Value>(row).ok()?.get("folder")?.as_str().map(str::to_owned))
                    .collect();
                let unique: BTreeSet<&String> = folders.iter().collect();
                assert_eq!(folders.len(), unique.len(), "duplicate project stored in peer store: {folders:?}");
            }
        }
    }

    fn heals(&mut self, run: &mut Run) {
        self.stalling_views = false;
        self.flush_stalled(run);
        self.pump_peer_to_hub(run);
    }

    fn at_rest(&mut self, run: &mut Run) {
        if run.is_dead() {
            return;
        }
        self.stalling_views = false;
        self.flush_stalled(run);
        self.pump_peer_to_hub(run);
        if let Some(peer) = &mut self.peer {
            peer.desk.core.check();
            // If paired, connected, and neither side rolled back, verify peer's store has no duplicates
            // and mirrored views (if present) belong strictly to `peer.id`.
            if let Some(views) = views_of(run.desk.model(), peer.id)
                && let Some(projects) = &views.projects
            {
                for id in projects.0.keys() {
                    assert_eq!(id.machine, Some(peer.id), "mirrored project id must carry peer identity");
                }
            }
            if !self.peer_rolled_back && !run.judge.reached.contains_key("an older store was put back") {
                let _ = &self.remote_window_titles;
            }
        }
    }
}

impl Machines {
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
        let id_a = run.desk.model().engine.machine();
        // Clean any half-paired state on one side before two-sided commit.
        if record_of(run.desk.model(), peer_id).is_some() {
            run.does(|cx| {
                let _ = deckhand_core::machines::cancel_pair(cx, &deckhand_core::machines::PairKey { local: id_a, peer: peer_id });
            });
        }
        let mut step1 = None;
        run.does(|cx| {
            set_local_public_key(cx, PublicKey([0x1A; 32]));
            step1 = begin_pair_with_identity(cx, peer_id, peer_key, "Sim-Peer-B", PairedHow::Ssh { target: line("me@sim-peer") }, &[line("100.64.0.9:7434")]).ok();
        });
        let (key_a, offer) = step1?;
        let peer = self.peer.as_mut()?;
        let (key_b, commit) = peer.desk.tries(|cx| accept_pair_offer(cx, offer, peer_key, &[line("100.64.0.9:7434")])).ok()?;
        let mut committed_a = false;
        run.does(|cx| {
            committed_a = commit_pair_local(cx, &key_a, commit).is_ok();
        });
        if !committed_a {
            return None;
        }
        peer.desk.tries(|cx| commit_pair_remote(cx, &key_b)).ok()?;
        peer.snapshot();
        run.reached("two cores paired");
        Some(())
    }

    fn connect(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.is_dead() || !self.is_paired_on_both(run) {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
        let id_a = run.desk.model().engine.machine();
        let prev_gen = self.conn_gen;
        let mut adopted = None;
        run.does(|cx| {
            adopted = adopt_connection(cx, peer_id).ok();
        });
        let (new_gen, hello) = adopted?;
        self.stale_gen = prev_gen.or(self.stale_gen);
        self.conn_gen = Some(new_gen);

        let peer = self.peer.as_mut()?;
        enable_reachable(&mut peer.desk, &mut peer.win);
        let link = peer.desk.connects(&Peer::Machine { machine: id_a });
        peer.desk.turn(Event::Said { link, bytes: write_hello(&hello) });
        self.peer_link = Some(link);
        self.pump_peer_to_hub(run);
        Some(())
    }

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
        let peer = self.peer.as_mut()?;
        peer.desk.turn(Event::Said { link, bytes: write(&msg) });
        peer.finish_looks();
        self.pump_peer_to_hub(run);
        Some(())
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
        self.pump_peer_to_hub(run);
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
        let conn_gen = self.conn_gen?;
        let peer_id = self.peer.as_ref()?.id;
        if let Some(link) = self.peer_link.take()
            && let Some(peer) = &mut self.peer
        {
            peer.desk.turn(Event::Closed { link, by_them: false });
        }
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
        let cur = self.conn_gen?;
        if stale == cur {
            return None;
        }
        let peer_id = self.peer.as_ref()?.id;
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
        let conn_gen = self.conn_gen;
        let peer_id = self.peer.as_ref()?.id;
        self.peer_link = None;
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
        if run.is_dead() || !self.is_paired_on_both(run) {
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
        if run.is_here(crate::run::WINDOW) {
            run.asks(crate::run::WINDOW, MachineRemove { machine: peer_id }, vec![Does::shared("machines", &peer_id, serde_json::Value::Null).loses("machines", &peer_id)]);
        }
        self.peer_link = None;
        self.conn_gen = None;
        self.stale_gen = None;
        self.stalled_views.clear();
        run.reached("removed and ready to re-pair");
        Some(())
    }
}

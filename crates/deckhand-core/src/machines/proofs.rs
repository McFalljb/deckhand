//! Proofs for W4-G R1 (records, two-sided pairing, targets/names, views, backoff, keeps_awake)
//! and R3 (connection generation, resume, ordering, deduplication, `view_rev` barrier, and two-core worlds).

mod r1;
mod r3;
mod r6;
mod routing;
mod two_cores;

use std::collections::VecDeque;

use deckhand_protocol::{
    command::{
        Command,
        desk::{ConfirmAccept, MachineSetReachable, RequestOutcomeReply},
    },
    hello::{Client as HelloClient, MachineHello, write_hello},
    id::{MachineId, RequestId},
    message::{CoreMessage, write},
    text::Line,
    view::{MachineState, ViewName},
};

use super::{
    ConnGen, LinkEffects, PairedHow, PublicKey, ReleasedResult, accept_pair_offer, adopt_connection, begin_pair_with_identity, commit_pair_local, commit_pair_remote, dispatch_on_link,
    on_core_message, on_disconnect, set_local_public_key,
};
use crate::engine::{
    io::{Event, LinkId, Peer},
    testing::{ALL, Cast, Desk, Ends, Heard, Someone, setup},
};

pub(super) fn line(s: &str) -> Line {
    Line::new(s).expect("valid line")
}

pub(super) fn make_desk(name: &str, os: &str, arch: &str, seed_byte: u8) -> Desk {
    let mut s = setup();
    s.name = line(name);
    s.os = line(os);
    s.arch = line(arch);
    let mut desk = Desk::of(s, &crate::engine::testing::ALL);
    let key = PublicKey([seed_byte; 32]);
    desk.does(|cx| set_local_public_key(cx, key));
    desk
}

/// Creates two real `Desk` cores with distinct `MachineId`s and Ed25519 public keys,
/// using real `deckhand_release::Target::HERE` spellings (`macos`/`arm64` and `linux`/`x86_64`).
pub(super) struct TwoCores {
    pub a: Desk,
    pub b: Desk,
    pub win_a: Someone,
    pub win_b: Someone,
    pub id_a: MachineId,
    pub id_b: MachineId,
    #[allow(dead_code)]
    pub key_a: PublicKey,
    pub key_b: PublicKey,
    /// Current connection from A (client) -> B (server).
    pub a_to_b_gen: Option<ConnGen>,
    pub b_link_for_a: Option<LinkId>,
    /// Stalled view messages from B -> A (simulates independent QUIC `view.*` stream lagging behind control).
    pub stalled_views_b_to_a: VecDeque<(ConnGen, CoreMessage, usize)>,
    pub stall_views_b_to_a: bool,
    /// All final results delivered through A's `view_rev` barrier.
    pub delivered_on_a: Vec<ReleasedResult>,
    /// All reconciled outcomes (`Done(Untold)`, `Running`, `NotRun`, `Unknown`) delivered through A's barrier.
    pub reconciled_on_a: Vec<(RequestId, RequestOutcomeReply)>,
}

impl TwoCores {
    pub fn new() -> Self {
        Self::with(None, None, false, &ALL)
    }
    fn pi() -> Self {
        static PI: Cast = Cast { domains: &crate::tables::WITH_PI, ..ALL };
        Self::with(None, None, false, &PI)
    }
    fn with(here: Option<Line>, there: Option<Line>, managed: bool, cast: &'static Cast) -> Self {
        let mut s_a = setup();
        s_a.version = here;
        s_a.name = line("Mac-A");
        s_a.os = line("macos");
        s_a.arch = line("arm64");
        let mut a = Desk::of(s_a, &crate::engine::testing::ALL);

        let mut s_b = setup();
        s_b.version = there;
        s_b.managed = managed;
        s_b.name = line("Linux-B");
        s_b.os = line("linux");
        s_b.arch = line("x86_64");
        // Seed B's world with a distinct machine id in its store before starting.
        let mut b = Desk::of(s_b, cast);
        {
            let mut w = b.there.0.borrow_mut();
            w.store.insert(("store".into(), "null".into()), r#"{"epoch":"0000000000000002","run":"1","machine":"1020304050607080"}"#.into());
            w.on_drive = w.store.clone();
        }
        b.restart(Ends::Killed);

        let id_a = a.model().engine.machine();
        let id_b = b.model().engine.machine();
        assert_ne!(id_a, id_b, "two cores must have distinct machine identities");

        let key_a = PublicKey([0x11; 32]);
        let key_b = PublicKey([0x22; 32]);
        a.does(|cx| set_local_public_key(cx, key_a));
        b.does(|cx| set_local_public_key(cx, key_b));

        let win_a = a.window();
        let win_b = b.window();

        Self {
            a,
            b,
            win_a,
            win_b,
            id_a,
            id_b,
            key_a,
            key_b,
            a_to_b_gen: None,
            b_link_for_a: None,
            stalled_views_b_to_a: VecDeque::new(),
            stall_views_b_to_a: false,
            delivered_on_a: Vec::new(),
            reconciled_on_a: Vec::new(),
        }
    }

    /// Pairs A and B using the full two-sided exchange with commits on both sides, and turns `reachable` ON on both.
    pub fn pair_both_and_reach(&mut self) {
        self.pair_both();
        enable_reachable(&mut self.a, &mut self.win_a);
        enable_reachable(&mut self.b, &mut self.win_b);
    }

    /// Two-sided pairing commit between A (initiator) and B (responder).
    pub fn pair_both(&mut self) {
        // Keys are live, not part of the restored store. Stand in for Service::prepare after a restart.
        for (desk, key) in [(&mut self.a, self.key_a), (&mut self.b, self.key_b)] {
            if super::local_public_key(desk.model()).is_none() {
                desk.does(|cx| set_local_public_key(cx, key));
            }
        }
        let (handle_a, offer) = self
            .a
            .tries(|cx| begin_pair_with_identity(cx, self.id_b, self.key_b, "Linux-B", PairedHow::Ssh { target: line("me@linux-b.local") }, &[line("100.64.0.2:7434")]))
            .expect("begin pair on A");
        let (handle_b, commit) = self.b.tries(|cx| accept_pair_offer(cx, offer, self.key_b, &[line("100.64.0.2:7434")])).expect("accept offer on B");
        let resp_rev = commit.responder_removal_rev;
        let committed_b = self.a.tries(|cx| commit_pair_local(cx, &handle_a, commit)).expect("commit local on A");
        assert_eq!(committed_b, self.id_b);
        let committed_a = self.b.tries(|cx| commit_pair_remote(cx, &handle_b, resp_rev)).expect("commit remote on B");
        assert_eq!(committed_a, self.id_a);
    }

    /// Opens a fresh connection from A to B (atomically bumping durable `ConnGen` on A) and pumps hello + welcome.
    pub fn connect_a_to_b(&mut self) -> ConnGen {
        let (conn_gen, hello) = self.a.tries(|cx| adopt_connection(cx, self.id_b)).expect("adopt connection on A");
        let link = self.b.connects(&Peer::Machine { machine: self.id_a });
        self.b.turn(Event::Said { link, bytes: write_hello(&hello) });
        self.a_to_b_gen = Some(conn_gen);
        self.b_link_for_a = Some(link);
        self.pump_b_to_a();
        conn_gen
    }

    /// Dispatches a command from A to B on A's current connection and delivers it into B's core.
    pub fn send_a_to_b(&mut self, command: Command) -> RequestId {
        let conn_gen = self.a_to_b_gen.expect("connected");
        let link = self.b_link_for_a.expect("b link");
        let (req_id, msg) = self.a.tries(|cx| dispatch_on_link(cx, self.id_b, conn_gen, command)).expect("dispatch");
        self.b.turn(Event::Said { link, bytes: write(&msg) });
        req_id
    }

    /// Pumps all queued messages from B -> A, respecting `stall_views_b_to_a`, and forwards any outbound responses back to B.
    pub fn pump_b_to_a(&mut self) -> Vec<LinkEffects> {
        let mut all_effects = Vec::new();
        for _ in 0..16 {
            let Some(conn_gen) = self.a_to_b_gen else { break };
            let Some(link) = self.b_link_for_a else { break };
            let messages = self.b.reads(link);
            if messages.is_empty() {
                break;
            }
            let mut outbound = Vec::new();
            for msg in messages {
                let encoded = write(&msg).len();
                let is_view = matches!(msg, CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) | CoreMessage::ViewLarge(_));
                if is_view && self.stall_views_b_to_a {
                    self.stalled_views_b_to_a.push_back((conn_gen, msg, encoded));
                    continue;
                }
                let eff = self.a.tries(|cx| on_core_message(cx, self.id_b, conn_gen, msg, encoded).map_err(|v| v.0)).expect("deliver message");
                self.delivered_on_a.extend(eff.released.clone());
                self.reconciled_on_a.extend(eff.reconciled.clone());
                outbound.extend(eff.send.clone());
                all_effects.push(eff);
            }
            for msg in outbound {
                self.b.turn(Event::Said { link, bytes: write(&msg) });
            }
        }
        all_effects
    }

    /// Flushes all stalled view messages from B -> A.
    pub fn flush_stalled_views_b_to_a(&mut self) -> Vec<ReleasedResult> {
        let mut released = Vec::new();
        while let Some((conn_gen, msg, encoded)) = self.stalled_views_b_to_a.pop_front() {
            let eff = self.a.tries(|cx| on_core_message(cx, self.id_b, conn_gen, msg, encoded).map_err(|v| v.0)).expect("deliver stalled view");
            released.extend(eff.released.clone());
            self.delivered_on_a.extend(eff.released);
            self.reconciled_on_a.extend(eff.reconciled);
            if let Some(link) = self.b_link_for_a {
                for out in eff.send {
                    self.b.turn(Event::Said { link, bytes: write(&out) });
                }
            }
        }
        released
    }

    /// Cuts the live link between A and B without notifying either side cleanly.
    pub fn cut_a_to_b(&mut self) {
        if let Some(link) = self.b_link_for_a.take() {
            self.b.turn(Event::Closed { link, by_them: false });
        }
        if let Some(conn_gen) = self.a_to_b_gen {
            self.a.does(|cx| {
                on_disconnect(cx, self.id_b, conn_gen, MachineState::Offline, Some(line("link cut")), None);
            });
        }
    }

    /// Saves a rollback snapshot of a core's store.
    pub fn snapshot_store(desk: &mut Desk) {
        let store = desk.there.0.borrow().store.clone();
        desk.there.0.borrow_mut().copy = Some(store);
    }

    /// Connects B -> A as a real machine client to prove bidirectional links.
    pub fn connect_b_to_a_hello(&mut self) -> (LinkId, Vec<CoreMessage>) {
        let link = self.a.connects(&Peer::Machine { machine: self.id_b });
        self.a.says_hello(link, &HelloClient::Machine(MachineHello { machine: self.id_b, name: line("Linux-B") }), None);
        let msgs = self.a.reads(link);
        (link, msgs)
    }
}

/// Turns `machine.set_reachable { on: true }` on via the confirmation question flow.
pub(super) fn enable_reachable(desk: &mut Desk, window: &mut Someone) {
    desk.asks(window, MachineSetReachable { on: true });
    let (ask, _summary, token) = desk.question(window).expect("set_reachable(true) must ask first");
    desk.asks(window, ConfirmAccept { ask, token });
    let heard = desk.heard(window);
    assert!(heard.iter().any(|h| matches!(h, Heard::Done | Heard::Finished(_))), "expected accept to finish: {heard:?}");
}

/// Confirms a pending question on `window` and asserts it finishes Ok.
pub(super) fn confirm_ok(desk: &mut Desk, window: &mut Someone) -> String {
    let (ask, summary, token) = desk.question(window).expect("expected confirmation question");
    desk.asks(window, ConfirmAccept { ask, token });
    let heard = desk.heard(window);
    assert!(heard.iter().any(|h| matches!(h, Heard::Done | Heard::Finished(_))), "expected confirm to finish: {heard:?}");
    summary
}

/// Watches `ViewName::Workspaces`, `ViewName::Settings`, and `ViewName::Start` on `who`.
pub(super) fn watch_machines(desk: &mut Desk, who: &mut Someone) {
    desk.watch(who, &[ViewName::Workspaces, ViewName::Settings, ViewName::Start]);
}

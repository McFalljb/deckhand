//! The session holder (docs/plans/rust-core-rewrite.md §3.4): it keeps terminals, services and stdio agents alive while
//! cores come and go. A library too, so that the simulator can step it.
//!
//! [`Holder`] is only its logic, as a value. It starts no thread, reads no clock, waits for nothing and has no descriptor;
//! the world it is turned in ([`deckhand_holder_wire::io`]) has all of that.
//!
//! - `link`: who may talk to it, for how long, and whole frames out of what they send. `queue`: what waits to be sent.
//! - `attach`: which link is the core's. `core`: what the attached core was told, and still has to hear.
//! - `obey`: what the attached core asks for, one message at a time.
//! - `child`: one child as a value. `children`: all of them, and what happens to them.
//! - `watch`: whether and when a core that is gone is started again.
//! - `upgrade`: another program goes on in its place. `end`: when it ends itself.
//! - `habits`: its limits and times.

#[cfg(panic = "abort")]
compile_error!("deckhand-holder catches panics, so it can't be built with panic = \"abort\" (the profile `release-cli` is the CLI's)");

mod attach;
mod child;
mod children;
mod core;
mod end;
mod habits;
mod link;
mod obey;
mod queue;
mod upgrade;
mod watch;

use std::collections::BTreeMap;

use deckhand_holder_wire::io::{HolderIo, LinkId, Readiness, Source};
use deckhand_holder_wire::record::After;
use deckhand_holder_wire::secret::Secret;
use deckhand_holder_wire::state::State;
use deckhand_holder_wire::{Instance, Moment};

use crate::child::Child;
use crate::children::Children;
use crate::core::Core;
use crate::end::Life;
use crate::habits::{CORE_WAIT, READ_MAX};
use crate::link::{Door, Link, Phase};
use crate::watch::Watch;

pub use crate::end::Over;
pub use crate::habits::Bounds;

/// Rises with every change of the holder's code. An upgrade never goes to a lower one.
pub const REVISION: u32 = 2;

/// Where a holder lives. It takes that along through its upgrades.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub run_dir: String,
    pub data_dir: String,
    /// The path its listener is bound to.
    pub socket: String,
}

/// What there was before this holder.
#[derive(Debug)]
pub enum Origin {
    Nothing(Place),
    /// An older holder, whose program this one has replaced in the same process.
    Upgraded(State),
    /// The same, but the new program didn't come up, and this copy of the older one goes on without being the children's
    /// parent. Nobody else may have them, so it does no upgrade and starts no core. `why`: for the core.
    Adopted {
        state: State,
        why: String,
    },
}

/// The holder. Turned from outside: see [`deckhand_holder_wire::io`].
#[derive(Debug)]
pub struct Holder<Io: HolderIo> {
    bounds: Bounds,
    pid: i32,
    place: Place,
    instance: Instance,
    /// The last mark of its store that a core told it.
    mark: Vec<u8>,
    /// Whether the children go on when their core is gone.
    keeps_sessions: bool,
    after: After,
    /// Why it has adopted its children.
    upgrade_failed: Option<String>,

    door: Door,
    links: BTreeMap<LinkId, Link<Io::Descriptor>>,
    /// The attached one. Its link is the oldest there is.
    core: Option<Core>,
    /// The only core that is welcome, until then.
    successor: Option<(Secret, Moment)>,
    /// A core is on its way that goes on with the children, whatever is kept: a successor was named, or this holder has just
    /// replaced another one. Until then they wait for it.
    expected: Option<Moment>,
    watch: Watch,

    children: Children,
    life: Life,
    scratch: Scratch,
}

/// Where a child's streams are read into. Of no meaning between two reads.
struct Scratch(Box<[u8]>);
impl std::fmt::Debug for Scratch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Scratch")
    }
}

impl<Io: HolderIo> Holder<Io> {
    /// Its listener is there already, in the world.
    pub fn new(io: &mut Io, origin: Origin, pid: i32, bounds: Bounds) -> Self {
        let now = io.now();
        let (state, failed) = match origin {
            Origin::Nothing(Place { run_dir, data_dir, socket }) => {
                let mut instance = Instance([0; 16]);
                io.random(&mut instance.0);
                let state = State { instance, mark: vec![], keeps_sessions: true, run_dir, data_dir, socket, successor: None, watch: Default::default(), children: vec![] };
                return Self::with(state, After::Nothing, None, pid, bounds, now);
            }
            Origin::Upgraded(state) => (state, None),
            Origin::Adopted { state, why } => (state, Some(why)),
        };
        io.log(format_args!("goes on from an older holder, with {} children{}", state.children.len(), if failed.is_some() { ", which it adopted" } else { "" }));
        Self::with(state, After::Upgrade, failed, pid, bounds, now)
    }

    fn with(state: State, after: After, upgrade_failed: Option<String>, pid: i32, bounds: Bounds, now: Moment) -> Self {
        let Bounds { wire: _, output, errors, input, queue } = bounds;
        assert!(output.min(errors).min(input).min(queue) > 0, "a holder has room for at least one byte of everything");
        let State { instance, mark, keeps_sessions, run_dir, data_dir, socket, successor, watch, children } = state;
        let adopts = upgrade_failed.is_some();
        Self {
            bounds,
            pid,
            place: Place { run_dir, data_dir, socket },
            instance,
            mark,
            keeps_sessions,
            after,
            upgrade_failed,
            door: Door::default(),
            links: BTreeMap::new(),
            core: None,
            successor,
            expected: (after == After::Upgrade).then(|| now.after(CORE_WAIT)),
            watch: if adopts { Watch::off() } else { Watch::new(watch) },
            children: Children::new(children.into_iter().map(|c| Child::from_state(c, adopts, now))),
            life: Life::On { idle: Some(now) },
            scratch: Scratch(vec![0; READ_MAX].into()),
        }
    }

    /// Everything it wants to hear of now, instead of what is in `wants`.
    pub fn interest(&self, wants: &mut Vec<Readiness>) {
        wants.clear();
        let mut want = |source, read, write| {
            if read || write {
                wants.push(Readiness { source, read, write });
            }
        };
        want(Source::Ends, true, false);
        want(Source::Listener, self.lets_in(), false);
        for (id, link) in &self.links {
            let news = self.core.as_ref().is_some_and(|c| c.link == *id && c.has_news());
            want(Source::Link(*id), self.hears(*id, &link.said, false), news || !link.said.queue.is_empty());
        }
        for (key, child) in self.children.iter() {
            let sent = self.core.as_ref().and_then(|c| c.output_sent(key));
            want(Source::Start(key), child.is_starting(), false);
            want(Source::Input(key), false, child.has_input_to_write());
            want(Source::Output(key), child.output_room(sent, self.bounds.output) > 0, false);
            want(Source::Errors(key), child.reads_errors(), false);
        }
    }

    /// When it has to be turned at the latest, even if nothing is ready.
    pub fn next_deadline(&self) -> Option<Moment> {
        let core = self.core.as_ref().and_then(|c| c.upgrade.as_ref()).map(|u| u.until);
        let successor = self.successor.as_ref().map(|s| s.1);
        let expected = self.expected.filter(|_| !self.keeps_sessions);
        let links = self.links.values().map(|l| l.said.deadline()).min();
        [self.children.next_deadline(), links, self.door.paused_until, self.watch.next_deadline(), successor, expected, core, self.life.deadline()].into_iter().flatten().min()
    }

    /// Does what can be done now, and never waits. What is ready is only a hint, and what is missing in it comes later.
    pub fn turn(&mut self, io: &mut Io, ready: &[Readiness]) {
        // whose time is over is judged by this. A call may take seconds, and what came meanwhile is ready in the next turn
        let began = io.now();
        for r in ready {
            if self.over().is_some() {
                return;
            }
            match r.source {
                Source::Listener => self.let_in(io),
                Source::Link(id) => {
                    if let Some(link) = self.links.get_mut(&id).filter(|_| r.write) {
                        link.said.queue.has_room();
                    }
                    if r.read {
                        self.hear_link(io, id);
                    }
                }
                Source::Start(key) => {
                    self.start_went(io, key);
                    self.write_input(io, key); // what came while it started
                }
                Source::Input(key) => self.input_has_room(io, key),
                Source::Output(key) => self.read_output(io, key),
                Source::Errors(key) => {
                    self.read_errors(io, key);
                }
                Source::Ends => self.some_ended(io),
            }
        }
        self.children_in_time(io, began);
        self.links_in_time(io, began);
        self.core_in_time(io, began);
        self.speak(io);
        self.upgrade_in_time(io, began);
        if self.over().is_some() {
            return; // the next one has the world now
        }
        self.end_in_time(io);
        if cfg!(debug_assertions) {
            self.check();
        }
    }

    /// It has ended, and isn't turned any more.
    pub fn over(&self) -> Option<Over> {
        self.life.over()
    }

    /// What holds after every turn. A release build doesn't ask.
    pub fn check(&self) {
        self.children.check(&self.bounds);
        self.watch.check();
        let attached: Vec<_> = self.links.iter().filter(|(_, l)| l.said.phase == Phase::Attached).map(|(id, _)| *id).collect();
        assert_eq!(attached, self.core.iter().map(|c| c.link).collect::<Vec<_>>(), "at most one core, and its link is there");
        if let Some(core) = &self.core {
            assert_eq!(self.links.first_key_value().map(|l| *l.0), Some(core.link), "every older link is closed");
            assert!(self.successor.is_none() && self.expected.is_none(), "nobody is awaited while a core is there");
            core.check(&self.children);
        }
        assert_eq!(self.watch.is_attached(), self.core.is_some());
        let waits = self.keeps_sessions || self.core.is_some() || self.expected.is_some();
        assert!(waits || self.children.iter().all(|(_, child)| child.is_released()), "nobody outlives the core that is to be kept by nobody");
        assert!(self.links.len() <= habits::OTHER_LINKS_MAX + 1, "more links than are let in");
        assert!(!self.life.is_ending() || (self.core.is_none() && self.door.shut), "nobody can come any more");
    }
}

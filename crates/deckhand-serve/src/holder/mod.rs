//! The link to the session holder. It lives in the core's one loop, beside the links to clients, and has no thread of its own.
//!
//! **What is told goes into one queue, in the order in which it was said,** the marks of the store among it. So nothing that
//! follows from a commit comes there before that commit's mark. Without a link it is lost, and the holder's next list says what
//! became of it.
//!
//! **There is always one, or it is looked for** ([`look`]). Only if nobody listens is one started. One that doesn't answer has its
//! programs still: then the core goes on without it, and asks again.

mod look;
#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, ErrorKind},
    mem,
    os::fd::{AsFd, AsRawFd, RawFd},
    rc::Rc,
    time::Duration,
};

use deckhand_core::engine::io::{FromHolder, Holder, HolderControl, Mark, Marked, ProcessId};
use deckhand_holder_wire::{
    Moment,
    attach::{AttachError, Attached, Attaching},
    frame::{Broken, Frame, measure},
    limits::{DATA_MAX, HEADER_BYTES, SILENCE_MAX, WIRE},
    message::{Code, Leave, Supervise, ToCore, ToHolder},
};
use deckhand_os::{
    framed::{Framed, Unreadable},
    machine,
    poll::{Ready, Want},
    process, sock,
    wake::Waker,
};
use rustix::process::Pid;

use crate::{io::HolderLink, launch::system::Waits, link::Links};
pub(crate) use look::beside;
use look::{Looked, Looking};
pub use look::{Looks, Not, There, looks};

/// A core that begins waits so long for its holder in all, however often it has to look for one: then it serves without. It is
/// less than a launch waits for the core, and what is under way by then goes on beside it.
pub const FIRST: Duration = Duration::from_secs(8);
/// A look that takes longer is named in the log.
const LOOK_MOST: Duration = FIRST;
/// So much is read and written in one round. No socket holds more, so what is there when a round begins is heard in it.
const AT_ONCE: usize = 256 << 10;
/// And no more than so many frames, unless something is due: each is a turn of the core, and the clients want theirs.
const FRAMES_AT_ONCE: usize = 64;
/// If less waits to be sent, the core may tell it something large.
const ROOM: usize = 256 << 10;
/// More than this waits only if the holder reads nothing and the core doesn't care. Then the link is of no use.
const WAITS_MOST: usize = 64 << 20;
/// After a link has ended, the next one is looked for at once. If that doesn't last either, after a second ([`Waits::link`]), then two, and so on,
/// up to the most.
const PAUSE_MOST: Duration = Duration::from_secs(30);

/// How the first look for a holder went.
#[derive(Debug, PartialEq, Eq)]
pub enum First {
    /// The core can begin: with a link, or without one. What the holder was told of the store.
    Goes(Marked),
    /// The holder keeps the place for another core.
    Reserved,
    /// This core was told to end meanwhile.
    ToldToEnd,
}

/// The core has a copy to speak with, and its loop one to hear from it.
#[derive(Clone)]
pub struct Link(Rc<RefCell<All>>);

struct All {
    /// How late it is ([`now`]).
    clock: fn() -> Moment,
    looks: Looks,
    /// Ends the loop's sleep.
    waker: Waker,
    /// They are told who the holder is.
    clients: Links,
    /// This program, or the one that it becomes, for the holder's watch over it.
    program: Option<String>,
    /// The core serves, so another one is to be started if it goes without a word.
    serves: bool,
    /// The holder has said on this link that it does that, for this program.
    is_watched: bool,
    /// What it was asked on this link that somebody waits for ([`Link::handed_on`]), and whether it has answered that.
    question: Option<u64>,
    has_heard: bool,
    /// The last commit that the store has.
    mark: Option<Mark>,
    /// How the core has left, or is about to, and whether its programs go on without it. `None`: it becomes `program`.
    leaves: Option<(Option<Leave>, Option<bool>)>,

    state: State,
    /// How long after the next loss a link is looked for again.
    pause: Duration,
    waits: Waits,
    /// The core knows of this link, so what it says is for this holder.
    is_told: bool,
    /// The core was told that there is no room, and waits for some.
    wants_room: bool,
    /// When it was asked last whether there is something to read, and whether there was. What comes later, while somebody else has
    /// their turn, nobody has looked for yet: so nobody is late, or silent, by any other clock.
    looked: Moment,
    is_ready: bool,
    /// Nothing can be written there any more, for good. What it still says is read out, and then the link has ended.
    is_deaf: bool,
    events: VecDeque<FromHolder>,
    /// Holders that this process has started, or that it may have started when it was another program still. Whoever is a child of it
    /// has to be reaped by it.
    children: Vec<Pid>,
    /// One is there, or may be, and couldn't be used the last time.
    is_away: bool,
    /// Last holder process identity observed (for verified stop on `holder.recover(stop: true)` or `holder.replace(stop: true)`).
    last_who: Option<ProcessId>,
    /// A `holder.recover` or `holder.replace(stop: true)` attempt is currently in flight; failure must emit `FromHolder::RecoverFailed`.
    recovering: bool,
    /// For the core's log.
    notes: Vec<String>,
}

enum State {
    /// There is no link, and one is looked for then.
    Apart {
        until: Moment,
    },
    /// `named_at`: when it is named in the log for taking so long, unless it was.
    Looking {
        it: Looking,
        named_at: Option<Moment>,
    },
    /// `HELLO` was said, and the holder's list isn't whole.
    Greeting {
        link: Framed,
        who: ProcessId,
        it: Attaching,
    },
    Attached(Talk),
    /// A session holder from another build is running; awaiting `holder.replace`.
    Foreign {
        who: ProcessId,
    },
    /// The user chose to continue without replacing a holder from another build.
    WithoutHolder,
    /// For good: it has heard the goodbye, or nobody is there to hear it. `reserved`: or it doesn't want this core.
    Over {
        reserved: bool,
    },
}
struct Talk {
    link: Framed,
    wire: u32,
    since: Moment,
    heard: Moment,
    /// When it was asked last whether it is there, and how often.
    asked: Moment,
    asks: u64,
}
impl State {
    fn link(&mut self) -> Option<&mut Framed> {
        match self {
            Self::Greeting { link, .. } | Self::Attached(Talk { link, .. }) => Some(link),
            Self::Apart { .. } | Self::Looking { .. } | Self::Foreign { .. } | Self::WithoutHolder | Self::Over { .. } => None,
        }
    }
}

fn now() -> Moment {
    Moment(machine::awake())
}

impl Link {
    /// Nobody is looked for before the first [`Self::wait`]. `program`: the core, as the holder can start it again.
    pub fn new(looks: Looks, clients: &Links, program: Option<String>, waits: Waits) -> Self {
        Self(Rc::new(RefCell::new(All {
            clock: now,
            looks,
            waker: clients.waker(),
            clients: clients.clone(),
            program,
            serves: false,
            is_watched: false,
            question: None,
            has_heard: false,
            mark: None,
            leaves: None,
            state: State::Apart { until: Moment(0) },
            pause: Duration::ZERO,
            waits,
            is_told: false,
            wants_room: false,
            looked: Moment(0),
            is_ready: false,
            is_deaf: false,
            events: VecDeque::new(),
            children: vec![],
            is_away: false,
            last_who: None,
            recovering: false,
            notes: vec![],
        })))
    }

    /// Before the core begins: waits until there is a link, or until it is clear that there is none for now, but no longer than
    /// `most` ([`FIRST`]). `sleeps`: as in [`Self::wait`].
    pub fn first(&self, most: Duration, is_told_to_end: impl Fn() -> bool, mut sleeps: impl FnMut(Option<Duration>, Option<Want<'_, ()>>) -> io::Result<Option<Ready<()>>>) -> io::Result<First> {
        let now = self.0.borrow().clock;
        let late = now().after(most);
        loop {
            self.wait(Some(late.since(now())), &mut sleeps)?;
            self.hear(true);
            let all = self.0.borrow();
            match &all.state {
                _ if is_told_to_end() => return Ok(First::ToldToEnd),
                State::Attached(_) => {
                    let Some(FromHolder::Attached(it)) = all.events.front() else { unreachable!("nobody has taken it yet") };
                    return Ok(First::Goes(Marked::read(&it.mark)));
                }
                State::Over { .. } => return Ok(First::Reserved),
                State::Foreign { .. } | State::WithoutHolder => return Ok(First::Goes(Marked::Unknown)),
                State::Apart { until } if *until > now() => return Ok(First::Goes(if all.is_away { Marked::Unknown } else { Marked::Nothing })),
                State::Apart { .. } | State::Looking { .. } | State::Greeting { .. } if late > now() => {}
                _ => return Ok(First::Goes(Marked::Unknown)),
            }
        }
    }
    /// The core serves: from now on another one is started if it goes without a word.
    pub fn serves(&self) {
        let all = &mut *self.0.borrow_mut();
        all.serves = true;
        if let State::Attached(_) = all.state {
            all.asks_for_the_watch();
        }
    }

    /// For a core that is about to become the program that this was made with, instead of all else: has the holder watch for that one
    /// from now on. The version of the wire on its link, which goes on to that program. `None`: there is no holder, and none can be
    /// started. An error: one is there, or may be, and can't be used now.
    pub fn watches_the_next(&self, most: Duration) -> Result<Option<u32>, String> {
        let (late, clients) = (now().after(most), self.0.borrow().clients.clone());
        let sleeps = |most, want: Option<Want<'_, ()>>| clients.wait(most, want);
        let cant = |e: io::Error| format!("nothing can be waited for: {e}");
        self.first(most, || false, sleeps).map_err(cant)?;
        self.serves();
        loop {
            if let Some(FromHolder::Attached(_)) = self.next() {
                mem::forget(self.0.clone()); // (it stays open while this process lives, whoever serves: its end would be a crash)
            }
            let (handed, is_attached) = (self.handed_on(), matches!(self.0.borrow().state, State::Attached(_)));
            if handed.is_ok() || !is_attached || late <= now() {
                return handed;
            }
            self.wait(Some(late.since(now())), sleeps).map_err(cant)?;
            self.hear(true);
        }
    }

    /// Whether this can go on to another program now, as with [`Self::watches_the_next`]: nothing waits to be sent, and the holder has
    /// answered a question that was put behind all that it was told before the first of these calls.
    pub fn handed_on(&self) -> Result<Option<u32>, String> {
        let all = &mut *self.0.borrow_mut();
        all.write();
        match &mut all.state {
            State::Attached(it) if all.question.is_none() && all.is_told => (all.question, all.has_heard, it.asked) = (Some(it.asks + 1), false, Moment(0)), // (so it is due)
            State::Attached(it) if all.is_watched && all.has_heard && !all.is_deaf && it.link.outgoing.waiting().is_empty() => return Ok(Some(it.wire)),
            State::Apart { .. } if !all.is_away => return Ok(None),
            _ => {}
        }
        Err("the session holder doesn't answer".into())
    }
    /// It doesn't go on to another program for now, and what it is told from here on needs another question.
    pub fn forgets(&self) {
        self.0.borrow_mut().question = None;
    }
    /// What goes on to that program at the very end, whatever the holder has said to it by then: it reads what it was told, and with
    /// nothing handed on it would take this for a crash. `None`: there is no holder.
    pub fn link(&self) -> Option<RawFd> {
        self.0.borrow_mut().state.link().map(|link| link.as_fd().as_raw_fd())
    }
    /// The core is about to become this program.
    pub fn becomes(&self, program: String) {
        self.0.borrow_mut().program = Some(program);
    }

    /// Sends what waits, then `sleeps` until something happens, here or there, but no longer than this, and does nothing else. After
    /// that [`Self::hear`].
    pub fn wait(&self, most: Option<Duration>, sleeps: impl FnOnce(Option<Duration>, Option<Want<'_, ()>>) -> io::Result<Option<Ready<()>>>) -> io::Result<()> {
        let mut all = self.0.borrow_mut();
        let now = (all.clock)();
        all.go_on(now);
        let most = all.next_due(now).map(|at| at.since(now)).into_iter().chain(most).min();
        let want = match &all.state {
            State::Greeting { link, .. } | State::Attached(Talk { link, .. }) => Some(Want { name: (), fd: link.as_fd(), read: true, write: !link.outgoing.waiting().is_empty() }),
            _ => None,
        };
        let ready = sleeps(most, want)?;
        (all.looked, all.is_ready) = ((all.clock)(), ready.is_some_and(|it| it.read));
        Ok(())
    }
    /// Takes in what has come: one round's share, or, with `all`, everything that was there when the round began. [`Self::next`]
    /// says what the core is told of it. **Nothing more is read before the core has heard all of that:** so a core that is slow
    /// makes the holder wait, and at last whoever prints so much.
    pub fn hear(&self, all: bool) {
        self.0.borrow_mut().hear(all);
    }
    pub fn next(&self) -> Option<FromHolder> {
        let mut all = self.0.borrow_mut();
        let event = all.events.pop_front()?;
        all.is_told |= matches!(event, FromHolder::Attached(_));
        Some(event)
    }
    /// For the core's log.
    pub fn notes(&self) -> Vec<String> {
        mem::take(&mut self.0.borrow_mut().notes)
    }

    /// The core has ended like this, and has said all. If there is no link just now, one is looked for: whoever goes without a
    /// goodbye has crashed, and is started again. Nothing is heard any more but [`Self::has_left`]. `how`: if none, the core becomes
    /// another program ([`Self::becomes`]), and the holder is to watch over that one.
    ///
    /// `keeps`: whether programs go on without a core, which this holder may not have been told yet. `None`: this core never knew.
    pub fn leave(&self, how: Option<Leave>, keeps: Option<bool>) {
        let all = &mut *self.0.borrow_mut();
        assert!(all.leaves.replace((how, keeps)).is_none(), "a core leaves once");
        (all.is_told, all.wants_room, all.pause, all.recovering) = (false, false, Duration::ZERO, false);
        all.events.clear();
        all.is_watched = false;
        match &mut all.state {
            State::Attached(_) => all.says_goodbye(),
            State::Apart { until } => *until = Moment(0),
            State::Foreign { .. } | State::WithoutHolder => all.state = State::Over { reserved: false },
            State::Looking { .. } | State::Greeting { .. } | State::Over { .. } => {}
        }
    }
    /// The goodbye was heard, or there is nobody who could hear it. Or the holder has read all, and watches over the next program.
    pub fn has_left(&self) -> bool {
        let all = self.0.borrow();
        matches!(all.state, State::Over { .. }) || matches!((&all.leaves, &all.state), (Some((None, _)), State::Attached(_)) if all.is_watched)
    }
    /// So long the end of a core waits for the goodbye in all.
    pub fn goodbye(&self) -> Duration {
        self.0.borrow().waits.goodbye
    }
    /// The holder keeps the place for another core, so this one has to go.
    pub fn is_reserved(&self) -> bool {
        matches!(self.0.borrow().state, State::Over { reserved: true })
    }

    /// Every invariant, between two rounds.
    pub fn check(&self) {
        let all = self.0.borrow();
        assert!(!all.is_told || matches!(all.state, State::Attached(_)), "the core believes in a link that has ended");
        assert!(!all.wants_room || all.is_told, "room is wanted where there is no link");
        assert!(all.pause <= PAUSE_MOST);
    }
}

impl Holder for Link {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        let all = &mut *self.0.borrow_mut();
        // (what is said before the core knows of a link is for the one before it)
        if all.is_told {
            all.add(&frame);
        }
    }
    fn has_room(&self) -> bool {
        let all = &mut *self.0.borrow_mut();
        let has_room = all.is_told && all.state.link().is_some_and(|link| link.outgoing.waiting().len() < ROOM);
        all.wants_room = all.is_told && !has_room;
        has_room
    }
    fn has_control(&self) -> bool {
        true
    }
    fn control_holder(&mut self, action: HolderControl) -> bool {
        self.0.borrow_mut().control_holder(action)
    }
}
impl HolderLink for Link {
    fn stored(&mut self, mark: Mark) {
        let all = &mut *self.0.borrow_mut();
        all.mark = Some(mark);
        if let State::Attached(_) = all.state {
            all.says_mark();
        }
    }
}

impl All {
    // ---- what goes
    fn add(&mut self, frame: &[u8]) {
        let Some(link) = self.state.link() else { return };
        if !link.outgoing.add(frame) {
            self.ends("it doesn't read what it is told", Some(PAUSE_MOST), (self.clock)());
        }
    }
    fn put(&mut self, words: &ToHolder<'_>) {
        let mut frame = vec![];
        words.put(&mut frame).expect("it is no longer than it may be");
        self.add(&frame);
    }
    fn says_mark(&mut self) {
        if let Some(mark) = self.mark {
            self.put(&ToHolder::Stored { mark: mark.text().as_bytes() });
        }
    }
    fn says_goodbye(&mut self) {
        let Some((how, keeps)) = self.leaves else { return };
        keeps.into_iter().for_each(|sessions| self.put(&ToHolder::Keep { sessions }));
        match how {
            Some(how) => self.put(&ToHolder::Goodbye(how)),
            None => self.asks_for_the_watch(),
        }
    }
    fn asks_for_the_watch(&mut self) {
        let Some(program) = self.program.take() else { return };
        let mut frame = vec![];
        match ToHolder::Supervise(Supervise::Watch { program: &program }).put(&mut frame) {
            Ok(()) => self.add(&frame),
            Err(why) => self.notes.push(format!("the session holder can't start this core again if it crashes: {}", why.1)),
        }
        self.program = Some(program);
    }
    fn write(&mut self) {
        let Some(link) = self.state.link() else { return };
        let mut left = AT_ONCE;
        while left > 0 && !link.outgoing.waiting().is_empty() {
            let waiting = link.outgoing.waiting();
            match sock::send(&*link, &waiting[..waiting.len().min(left)], &[]) {
                Ok(count) => {
                    link.outgoing.went(count);
                    left -= count;
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(_) => {
                    link.outgoing.went(link.outgoing.waiting().len());
                    self.is_deaf = true;
                }
            }
        }
        if self.wants_room && link.outgoing.waiting().len() < ROOM {
            self.wants_room = false;
            self.events.push_back(FromHolder::Room);
        }
    }

    // ---- time
    /// What is due, and what can be sent.
    fn go_on(&mut self, now: Moment) {
        match &mut self.state {
            State::Apart { until } if *until <= now => self.look(now),
            State::Attached(it) if it.asked.after(self.waits.ping) <= now => {
                (it.asked, it.asks) = (now, it.asks + 1);
                let ask = it.asks;
                self.put(&ToHolder::Ping { ask });
                self.reap();
            }
            _ => {}
        }
        self.write();
    }
    fn next_due(&self, now: Moment) -> Option<Moment> {
        match &self.state {
            _ if !self.events.is_empty() => Some(now),
            State::Greeting { .. } | State::Attached(_) if self.is_deaf => Some(now),
            State::Apart { until } => Some(*until),
            State::Greeting { it, .. } => Some(it.deadline()),
            State::Attached(it) => Some(it.asked.after(self.waits.ping).min(it.heard.after(SILENCE_MAX))),
            State::Looking { named_at, .. } => *named_at,
            State::Foreign { .. } | State::WithoutHolder | State::Over { .. } => None,
        }
    }

    fn control_holder(&mut self, action: HolderControl) -> bool {
        if self.leaves.is_some() {
            return false;
        }
        let now = (self.clock)();
        match action {
            HolderControl::Recover { pid, stop } => {
                if matches!(self.state, State::Attached(_) | State::Over { .. }) {
                    return false;
                }
                if stop {
                    let Some(who) = self.last_who.filter(|w| i32::try_from(w.pid).ok() == Some(pid) && w.started != 0) else {
                        return false;
                    };
                    self.reap();
                    match Looking::begin_after(move |say| look::stop_holder_process(who, say), self.looks.clone(), true, self.waker.clone()) {
                        Ok(it) => {
                            self.recovering = true;
                            self.pause = Duration::ZERO;
                            self.state = State::Looking { it, named_at: Some(now.after(LOOK_MOST)) };
                            true
                        }
                        Err(e) => {
                            self.notes.push(format!("cannot stop and restart session holder: {e}"));
                            false
                        }
                    }
                } else {
                    self.recovering = true;
                    self.pause = Duration::ZERO;
                    if matches!(self.state, State::Apart { .. } | State::WithoutHolder) {
                        self.look(now);
                    }
                    true
                }
            }
            HolderControl::Replace { pid, stop } => {
                let who = match self.state {
                    State::Foreign { who, .. } => Some(who),
                    _ => self.last_who,
                };
                let Some(who) = who.filter(|w| i32::try_from(w.pid).ok() == Some(pid)) else {
                    return false;
                };
                if !stop {
                    self.recovering = false;
                    self.state = State::WithoutHolder;
                    return true;
                }
                if who.started == 0 {
                    return false;
                }
                self.reap();
                match Looking::begin_after(move |say| look::stop_holder_process(who, say), self.looks.clone(), true, self.waker.clone()) {
                    Ok(it) => {
                        self.recovering = true;
                        self.pause = Duration::ZERO;
                        self.state = State::Looking { it, named_at: Some(now.after(LOOK_MOST)) };
                        true
                    }
                    Err(e) => {
                        self.notes.push(format!("cannot replace session holder: {e}"));
                        false
                    }
                }
            }
        }
    }

    // ---- a link begins
    fn look(&mut self, now: Moment) {
        self.reap();
        match Looking::begin(self.looks.clone(), self.leaves.is_none(), self.waker.clone()) {
            Ok(it) => self.state = State::Looking { it, named_at: Some(now.after(LOOK_MOST)) },
            Err(e) => {
                self.is_away = true;
                self.ends(&format!("nobody can look for it: {e}"), None, now);
            }
        }
    }
    fn was_looked_for(&mut self, now: Moment) {
        let State::Looking { it, named_at } = &mut self.state else { return };
        let Some(Looked { found, notes }) = it.end() else {
            if named_at.take_if(|at| *at <= now).is_some() {
                self.notes.push(format!("whoever looks for the session holder, or starts one, isn't back after {} s. The core goes on without one", LOOK_MOST.as_secs()));
            }
            return;
        };
        self.notes.extend(notes);
        self.is_away = !matches!(found, Err(Not::IsNone(_)));
        let there = match found {
            Ok(Some(there)) => there,
            // (that is only an answer if none was to be started: there is nobody to say goodbye to)
            Ok(None) => {
                if mem::take(&mut self.recovering) {
                    self.events.push_back(FromHolder::RecoverFailed);
                }
                self.state = State::Over { reserved: false };
                return;
            }
            Err(Not::Foreign { who, sessions, why }) => {
                self.notes.push(format!("session holder from another build (pid {}): {why}", who.pid));
                self.last_who = Some(who);
                self.recovering = false;
                self.state = State::Foreign { who };
                if let Some(pid) = i32::try_from(who.pid).ok().filter(|&p| p > 0) {
                    self.events.push_back(FromHolder::FromAnotherBuild { pid, sessions });
                }
                return;
            }
            Err(Not::IsAway(why) | Not::IsNone(why)) => return self.ends(&why, None, now),
        };
        self.last_who = Some(there.who);
        self.children.extend(there.child.into_iter().chain(Pid::from_raw(there.who.pid.cast_signed())));
        self.reap(); // (the system says of the others at once that they aren't its children)
        self.clients.starts_no_window(there.who);
        match Framed::new(there.link, HEADER_BYTES, HEADER_BYTES + DATA_MAX, WAITS_MOST) {
            Ok(link) => {
                self.state = State::Greeting { link, who: there.who, it: Attaching::new(WIRE, now) };
                self.put(&ToHolder::Hello { wire: WIRE, secret: None });
                self.write();
            }
            Err(e) => self.ends(&format!("its link can't be used: {e}"), None, now),
        }
    }
    fn attached(&mut self, it: Attached, now: Moment) {
        let State::Greeting { link, who, .. } = mem::replace(&mut self.state, State::Apart { until: now }) else { unreachable!("it was said there") };
        self.recovering = false;
        self.last_who = Some(who);
        self.state = State::Attached(Talk { link, wire: it.wire, since: now, heard: now, asked: now, asks: 0 });
        (self.is_watched, self.question, self.has_heard) = (false, None, false);
        self.says_mark();
        if self.leaves.is_some() {
            return self.says_goodbye();
        }
        if self.serves {
            self.asks_for_the_watch();
        }
        let failed = it.holder.upgrade_failed.as_ref().map(|why| format!(". It couldn't be replaced by a newer one: {why}")).unwrap_or_default();
        self.notes.push(format!("attached to the session holder (process {}, revision {}), which has {} programs{failed}", it.holder.pid, it.holder.revision, it.children.len()));
        self.events.push_back(FromHolder::Attached(it));
    }

    // ---- what comes
    fn hear(&mut self, all: bool) {
        if !self.events.is_empty() {
            return;
        }
        let now = self.looked;
        self.was_looked_for(now);
        let all = all || self.is_deaf;
        self.is_ready |= self.is_deaf;
        let (mut bytes, mut frames) = (0, 0);
        while mem::take(&mut self.is_ready) && bytes < AT_ONCE && (all || frames < FRAMES_AT_ONCE) {
            let Some(link) = self.state.link() else { return };
            match link.fill() {
                Ok(0) => return self.ends("it has closed the link", Some(Duration::ZERO), now),
                Ok(count) => bytes += count,
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => {
                    self.is_ready = true;
                    continue;
                }
                Err(e) => return self.ends(&format!("nothing can be read from it: {e}"), Some(Duration::ZERO), now),
            }
            self.is_ready = true;
            let next = link.next(|header| measure(header).map_err(|Broken| Unreadable::TooLong));
            let next = next.map(|message| message.map(|message| (message.bytes.to_vec(), message.descriptor.is_some())));
            if let State::Attached(it) = &mut self.state {
                it.heard = now;
            }
            let frame = match next {
                Ok(Some(frame)) => frame,
                Ok(None) => continue,
                Err(_) => return self.ends("what it says is no message", None, now),
            };
            frames += 1;
            self.said(frame, now);
        }
        // (whoever waits for a link is told that there is none before anybody sleeps again)
        match &self.state {
            State::Greeting { .. } | State::Attached(_) if self.is_deaf => self.ends("it takes nothing any more", Some(Duration::ZERO), now),
            State::Greeting { it, .. } if it.wait(now).is_err() => self.is_late(now),
            State::Attached(it) if it.heard.after(SILENCE_MAX) <= now => self.ends("it doesn't answer any more", None, now),
            _ => {}
        }
    }
    fn said(&mut self, (frame, has_descriptor): (Vec<u8>, bool), now: Moment) {
        let parsed = Frame::parse(&frame, has_descriptor);
        let said = parsed.as_ref().ok().and_then(|frame| ToCore::read(frame).ok());
        if let State::Greeting { who, it, .. } = &mut self.state {
            let who = *who;
            let Some(said) = said else { return self.ends("what it answers to a hello is no message", None, now) };
            return match it.take(said, now) {
                Ok(None) => {}
                Ok(Some(it)) => self.attached(it, now),
                Err(AttachError::Refused { code: Code::Reserved, .. }) => {
                    self.notes.push("the session holder waits for another core, so this one ends".into());
                    self.state = State::Over { reserved: true };
                }
                Err(AttachError::Late) => self.is_late(now),
                Err(AttachError::Refused { text, .. }) => self.ends(&format!("it refuses this core: {text}"), None, now),
                Err(AttachError::TooOld { wire }) => {
                    self.notes.push(format!("no link to the session holder: it is too old for this core, and speaks version {wire}"));
                    self.last_who = Some(who);
                    self.recovering = false;
                    self.state = State::Foreign { who };
                    (self.wants_room, self.is_ready, self.is_deaf) = (false, false, false);
                    if let Some(pid) = i32::try_from(who.pid).ok().filter(|&p| p > 0) {
                        self.events.push_back(FromHolder::FromAnotherBuild { pid, sessions: 0 });
                    }
                }
                Err(AttachError::Nonsense(what)) => self.ends(&format!("it answers a hello with {what}"), None, now),
            };
        }
        match said {
            // (else that something came is all that was asked)
            Some(ToCore::Pong { ask }) => return self.has_heard |= self.question == Some(ask),
            Some(ToCore::Supervision(_)) => return self.is_watched = true,
            Some(ToCore::Bye { .. }) if self.leaves.is_some() => return self.state = State::Over { reserved: false },
            Some(ToCore::Bye { .. }) => {
                self.pause = Duration::ZERO;
                self.ends("the session holder ended as requested", Some(Duration::ZERO), now);
                return;
            }
            Some(ToCore::Refused { key: None, text, .. }) => self.notes.push(format!("the session holder refuses something: {text}")),
            _ => {}
        }
        if self.leaves.is_none() {
            self.events.push_back(FromHolder::Said(frame));
        }
    }

    // ---- a link ends
    fn is_late(&mut self, now: Moment) {
        self.ends("it doesn't answer. What it runs goes on, and is found again once it does", None, now);
    }
    /// There is no link any more, or none came about. The next one is looked for after `pause`, or later if that went wrong before.
    /// `None`: it is no use at once.
    fn ends(&mut self, why: &str, pause: Option<Duration>, now: Moment) {
        self.notes.push(format!("no link to the session holder: {why}"));
        if matches!(&self.state, State::Attached(it) if it.since.after(PAUSE_MOST) <= now) {
            self.pause = Duration::ZERO;
        }
        let pause = self.pause.max(pause.unwrap_or(self.waits.link));
        self.pause = (pause * 2).clamp(self.waits.link, PAUSE_MOST);
        self.state = State::Apart { until: now.after(pause) };
        (self.wants_room, self.is_ready, self.is_deaf) = (false, false, false);
        if mem::take(&mut self.is_told) {
            self.events.push_back(FromHolder::Gone);
        } else {
            self.events.clear(); // (it never heard of it)
        }
        if mem::take(&mut self.recovering) {
            self.events.push_back(FromHolder::RecoverFailed);
        }
    }
    fn reap(&mut self) {
        self.children.retain(|child| matches!(process::reap(*child), Ok(None)));
    }
}

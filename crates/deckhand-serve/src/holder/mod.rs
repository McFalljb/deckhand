//! The link to the session holder. It lives in the core's one loop, beside the links to clients, and has no thread of its own.
//!
//! **What is told goes into one queue, in the order in which it was said,** the marks of the store among it. So nothing that
//! follows from a commit comes there before that commit's mark. Without a link it is lost, and the holder's next list says what
//! became of it.
//!
//! **There is always one, or it is looked for.** Whoever looks does so on a thread, since the system is asked who somebody is, and
//! a holder may have to be started: by the launcher's own code. Only if nobody listens is one started. One that doesn't answer
//! has its programs still: then the core goes on without it, and asks again.

#[cfg(test)]
mod tests;

use std::{
    cell::RefCell,
    collections::VecDeque,
    io::{self, ErrorKind},
    mem,
    os::fd::{AsFd, OwnedFd},
    path::PathBuf,
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_core::engine::io::{FromHolder, Holder, Mark, Marked, ProcessId};
use deckhand_holder_wire::{
    Moment,
    attach::{AttachError, Attached, Attaching, HolderStart, holder_start},
    frame::{Broken, Frame, measure},
    limits::{DATA_MAX, HEADER_BYTES, PING_EVERY, SILENCE_MAX, WIRE},
    message::{Code, Leave, Supervise, ToCore, ToHolder},
};
use deckhand_os::{
    framed::{Framed, Unreadable},
    lock, machine, places,
    poll::{Ready, Want},
    process, sock,
    wake::Waker,
};
use rustix::process::Pid;

use crate::{
    io::HolderLink,
    launch::{self, Reached, system::System},
    link::Links,
};

/// So much is read and written in one round. No socket holds more, so what is there when a round begins is heard in it.
const AT_ONCE: usize = 256 << 10;
/// And no more than so many frames, unless something is due: each is a turn of the core, and the clients want theirs.
const FRAMES_AT_ONCE: usize = 64;
/// If less waits to be sent, the core may tell it something large.
const ROOM: usize = 256 << 10;
/// More than this waits only if the holder reads nothing and the core doesn't care. Then the link is of no use.
const WAITS_MOST: usize = 64 << 20;
/// After a link has ended, the next one is looked for at once. If that doesn't last either, after a second, then two, and so on,
/// up to the most.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const PAUSE_MOST: Duration = Duration::from_secs(30);

/// Somebody who listens as a holder and is Deckhand's.
#[derive(Debug)]
pub struct There {
    /// Nothing was said on it yet.
    pub link: OwnedFd,
    pub who: ProcessId,
    /// It was started just now, and is this process's child: whoever starts it reaps it.
    pub child: Option<Pid>,
}
/// Why there is no holder for this core just now.
#[derive(Debug)]
pub enum Not {
    /// One is there, or may be, and can't be used.
    IsAway(String),
    /// Nobody is there, and none can be started.
    IsNone(String),
}
/// Looks for the holder, and says on the way what a log should have. With `true` one is started if nobody is there.
pub type Looks = Arc<dyn Fn(bool, &mut dyn FnMut(String)) -> Result<Option<There>, Not> + Send + Sync>;

/// As a launch does it. `files`: see [`launch::start_holder`].
pub fn looks(system: System, run: PathBuf, data: PathBuf, files: Option<u64>) -> Looks {
    Arc::new(move |starts, say| {
        let there = |it: Reached, child| There { link: it.link, who: ProcessId { pid: it.pid.as_raw_nonzero().get().unsigned_abs(), started: it.born }, child };
        let found = launch::reach_holder(&run, say);
        if holder_start(!matches!(found, Ok(None))) == HolderStart::Away || !starts {
            return found.map(|found| found.map(|it| there(it, None))).map_err(Not::IsAway);
        }
        let child = launch::start_holder(&system, &run, &data, files, Instant::now() + system.limit, say).map_err(|why| {
            // (a holder has this lock for as long as it lives)
            let is_none = matches!(lock::take(&places::run_v2(&run), Instant::now()), Ok(Some(_)));
            if is_none { Not::IsNone(why) } else { Not::IsAway(why) }
        })?;
        let found = launch::reach_holder(&run, say).and_then(|found| found.ok_or_else(|| "the session holder was started, and is gone again".into()));
        found.map(|found| Some(there(found, child))).map_err(Not::IsAway)
    })
}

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
    looks: Looks,
    /// Ends the loop's sleep.
    waker: Waker,
    /// They are told who the holder is.
    clients: Links,
    /// This program, for the holder's watch over it.
    program: Option<String>,
    /// The core serves, so another one is to be started if it goes without a word.
    serves: bool,
    /// The last commit that the store has.
    mark: Option<Mark>,
    /// How the core has left, or is about to, and whether its programs go on without it.
    leaves: Option<(Leave, Option<bool>)>,

    state: State,
    /// How long after the next loss a link is looked for again.
    pause: Duration,
    /// The core knows of this link, so what it says is for this holder.
    is_told: bool,
    /// The core was told that there is no room, and waits for some.
    wants_room: bool,
    /// The system says that there is something to read.
    is_ready: bool,
    events: VecDeque<FromHolder>,
    /// A holder that this process has started.
    child: Option<Pid>,
    /// One is there, or may be, and couldn't be used the last time.
    is_away: bool,
    /// For the core's log.
    notes: Vec<String>,
}

enum State {
    /// There is no link, and one is looked for then.
    Apart {
        until: Moment,
    },
    Looking(Receiver<Looked>),
    /// `HELLO` was said, and the holder's list isn't whole.
    Greeting {
        link: Framed,
        it: Attaching,
    },
    Attached(Talk),
    /// For good: it has heard the goodbye, or nobody is there to hear it. `reserved`: or it doesn't want this core.
    Over {
        reserved: bool,
    },
}
struct Talk {
    link: Framed,
    since: Moment,
    heard: Moment,
    /// When it was asked last whether it is there, and how often.
    asked: Moment,
    asks: u64,
}
struct Looked {
    found: Result<Option<There>, Not>,
    notes: Vec<String>,
}
impl State {
    fn link(&mut self) -> Option<&mut Framed> {
        match self {
            Self::Greeting { link, .. } | Self::Attached(Talk { link, .. }) => Some(link),
            Self::Apart { .. } | Self::Looking(_) | Self::Over { .. } => None,
        }
    }
}

fn now() -> Moment {
    Moment(machine::awake())
}

impl Link {
    /// Nobody is looked for before the first [`Self::wait`]. `program`: the core, as the holder can start it again.
    pub fn new(looks: Looks, clients: &Links, program: Option<String>) -> Self {
        Self(Rc::new(RefCell::new(All {
            looks,
            waker: clients.waker(),
            clients: clients.clone(),
            program,
            serves: false,
            mark: None,
            leaves: None,
            state: State::Apart { until: Moment(0) },
            pause: Duration::ZERO,
            is_told: false,
            wants_room: false,
            is_ready: false,
            events: VecDeque::new(),
            child: None,
            is_away: false,
            notes: vec![],
        })))
    }

    /// Before the core begins: waits until there is a link, or until it is clear that there is none for now.
    pub fn first(&self, clients: &Links, is_told_to_end: impl Fn() -> bool) -> io::Result<First> {
        loop {
            self.wait(None, |most, want| clients.wait(most, want))?;
            self.hear(true);
            let all = self.0.borrow();
            match &all.state {
                _ if is_told_to_end() => return Ok(First::ToldToEnd),
                State::Attached(_) => {
                    let Some(FromHolder::Attached(it)) = all.events.front() else { unreachable!("nobody has taken it yet") };
                    return Ok(First::Goes(Marked::read(&it.mark)));
                }
                State::Over { .. } => return Ok(First::Reserved),
                State::Apart { until } if *until > now() => return Ok(First::Goes(if all.is_away { Marked::Unknown } else { Marked::Nothing })),
                State::Apart { .. } | State::Looking(_) | State::Greeting { .. } => {}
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

    /// Sends what waits, then `sleeps` until something happens, here or there, but no longer than this. After that [`Self::hear`].
    pub fn wait(&self, most: Option<Duration>, sleeps: impl FnOnce(Option<Duration>, Option<Want<'_, ()>>) -> io::Result<Option<Ready<()>>>) -> io::Result<()> {
        let mut all = self.0.borrow_mut();
        let now = now();
        all.go_on(now);
        let most = all.next_due(now).map(|at| at.since(now)).into_iter().chain(most).min();
        let want = match &all.state {
            State::Greeting { link, .. } | State::Attached(Talk { link, .. }) => Some(Want { name: (), fd: link.as_fd(), read: true, write: !link.outgoing.waiting().is_empty() }),
            _ => None,
        };
        let ready = sleeps(most, want)?;
        all.is_ready = ready.is_some_and(|it| it.read);
        Ok(())
    }
    /// Takes in what has come: one round's share, or, with `all`, everything that was there when the round began. [`Self::next`]
    /// says what the core is told of it.
    pub fn hear(&self, all: bool) {
        self.0.borrow_mut().hear(all, now());
    }
    /// Until it says `None`: that is one round.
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
    /// goodbye has crashed, and is started again. Nothing is heard any more but [`Self::has_left`].
    ///
    /// `keeps`: whether programs go on without a core, which this holder may not have been told yet. `None`: this core never knew.
    pub fn leave(&self, how: Leave, keeps: Option<bool>) {
        let all = &mut *self.0.borrow_mut();
        assert!(all.leaves.replace((how, keeps)).is_none(), "a core leaves once");
        (all.is_told, all.wants_room) = (false, false);
        all.events.clear();
        match &mut all.state {
            State::Attached(_) => all.says_goodbye(),
            State::Apart { until } => *until = Moment(0),
            State::Looking(_) | State::Greeting { .. } | State::Over { .. } => {}
        }
    }
    /// The goodbye was heard, or there is nobody who could hear it.
    pub fn has_left(&self) -> bool {
        matches!(self.0.borrow().state, State::Over { .. })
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
        assert!(all.events.is_empty(), "the core was told all");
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
            self.ends("it doesn't read what it is told", Some(PAUSE_MOST), now());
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
        self.put(&ToHolder::Goodbye(how));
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
                // (it has gone. What it said before that still counts, and after it comes the end)
                Err(_) => link.outgoing.went(link.outgoing.waiting().len()),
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
            State::Attached(it) if it.asked.after(PING_EVERY) <= now => {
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
            State::Apart { until } => Some(*until),
            State::Greeting { it, .. } => Some(it.deadline()),
            State::Attached(it) => Some(it.asked.after(PING_EVERY).min(it.heard.after(SILENCE_MAX))),
            State::Looking(_) | State::Over { .. } => None,
        }
    }

    // ---- a link begins
    fn look(&mut self, now: Moment) {
        self.reap();
        /// (also if whoever looks breaks off)
        struct WakesAtTheEnd(Waker);
        impl Drop for WakesAtTheEnd {
            fn drop(&mut self) {
                self.0.wake();
            }
        }
        let (looks, wakes, starts) = (self.looks.clone(), WakesAtTheEnd(self.waker.clone()), self.leaves.is_none());
        let (to, from) = mpsc::channel();
        let begun = thread::Builder::new().name("the session holder".into()).spawn(move || {
            let (_wakes, to) = (wakes, to);
            let mut notes = vec![];
            let found = looks(starts, &mut |line| notes.push(line));
            let _ = to.send(Looked { found, notes }); // (an error: this core has ended)
        });
        match begun {
            Ok(_) => self.state = State::Looking(from),
            Err(e) => {
                self.is_away = true;
                self.ends(&format!("nobody can look for it: {e}"), None, now);
            }
        }
    }
    fn was_looked_for(&mut self, now: Moment) {
        let State::Looking(from) = &self.state else { return };
        let Looked { found, notes } = match from.try_recv() {
            Ok(looked) => looked,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Looked { found: Err(Not::IsAway("whoever looked for it broke off".into())), notes: vec![] },
        };
        self.notes.extend(notes);
        self.is_away = !matches!(found, Err(Not::IsNone(_)));
        let there = match found {
            Ok(Some(there)) => there,
            // (that is only an answer if none was to be started: there is nobody to say goodbye to)
            Ok(None) => return self.state = State::Over { reserved: false },
            Err(Not::IsAway(why) | Not::IsNone(why)) => return self.ends(&why, None, now),
        };
        self.child = there.child.or(self.child);
        self.clients.starts_no_window(there.who);
        match Framed::new(there.link, HEADER_BYTES, HEADER_BYTES + DATA_MAX, WAITS_MOST) {
            Ok(link) => {
                self.state = State::Greeting { link, it: Attaching::new(WIRE, now) };
                self.put(&ToHolder::Hello { wire: WIRE, secret: None });
                self.write();
            }
            Err(e) => self.ends(&format!("its link can't be used: {e}"), None, now),
        }
    }
    fn attached(&mut self, it: Attached, now: Moment) {
        let State::Greeting { link, .. } = mem::replace(&mut self.state, State::Apart { until: now }) else { unreachable!("it was said there") };
        self.state = State::Attached(Talk { link, since: now, heard: now, asked: now, asks: 0 });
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
    fn hear(&mut self, all: bool, now: Moment) {
        self.was_looked_for(now);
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
            let frame = match next.map(|message| message.map(|message| (message.bytes.to_vec(), message.descriptor.is_some()))) {
                Ok(Some(frame)) => frame,
                Ok(None) => continue,
                Err(_) => return self.ends("what it says is no message", None, now),
            };
            frames += 1;
            if let State::Attached(it) = &mut self.state {
                it.heard = now;
            }
            self.said(frame, now);
        }
        // (whoever waits for a link is told that there is none before anybody sleeps again)
        match &self.state {
            State::Greeting { it, .. } if it.wait(now).is_err() => self.is_late(now),
            State::Attached(it) if it.heard.after(SILENCE_MAX) <= now => self.ends("it doesn't answer any more", None, now),
            _ => {}
        }
    }
    fn said(&mut self, (frame, has_descriptor): (Vec<u8>, bool), now: Moment) {
        let parsed = Frame::parse(&frame, has_descriptor);
        let said = parsed.as_ref().ok().and_then(|frame| ToCore::read(frame).ok());
        if let State::Greeting { it, .. } = &mut self.state {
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
                Err(AttachError::TooOld { wire }) => self.ends(&format!("it is too old for this core, and speaks version {wire}"), None, now),
                Err(AttachError::Nonsense(what)) => self.ends(&format!("it answers a hello with {what}"), None, now),
            };
        }
        match said {
            // (that something came is all that was asked)
            Some(ToCore::Pong { .. } | ToCore::Supervision(_)) => return,
            Some(ToCore::Bye { .. }) if self.leaves.is_some() => return self.state = State::Over { reserved: false },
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
        let pause = self.pause.max(pause.unwrap_or(FIRST_PAUSE));
        self.pause = (pause * 2).clamp(FIRST_PAUSE, PAUSE_MOST);
        self.state = State::Apart { until: now.after(pause) };
        (self.wants_room, self.is_ready) = (false, false);
        if mem::take(&mut self.is_told) {
            self.events.push_back(FromHolder::Gone);
        } else {
            self.events.clear(); // (it never heard of it)
        }
    }
    fn reap(&mut self) {
        self.child = self.child.filter(|child| matches!(process::reap(*child), Ok(None)));
    }
}

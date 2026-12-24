//! Everybody who is connected, and the loop that the core lives in.
//!
//! **One record for each link,** from the moment that it is let in until its last word was read. What the core is told of a link,
//! and what is waited for, follows from its record each time anew. So nothing depends on a wake that was missed.
//!
//! **Nothing here waits but [`poll::wait`],** and nobody gets more than their share of a round: one read, one message and one
//! write for each link. A flood, or somebody who doesn't read, costs the others nothing but that.

mod run;
mod stream;
#[cfg(test)]
mod tests;
mod token;
mod who;
mod wire;

use std::{
    cell::RefCell,
    collections::{BTreeMap, VecDeque},
    io::{self, ErrorKind},
    os::fd::{AsFd, OwnedFd},
    rc::Rc,
    sync::{
        Arc,
        mpsc::{self, Receiver, SyncSender},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        inbox::Inbox,
        io::{Event, LinkId, MessageBus, Peer, ProcessId, Sent},
        outbox::{Next, Outbox, Sending},
    },
    limits::LINKS_MAX,
};
use deckhand_os::{
    poll::{self, Want},
    process, sock,
    wake::{self, Waker, Wakes},
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    frame::Channel,
    hello::Refused,
    message::{CoreMessage, write},
    version::PROTOCOL,
};

pub use run::{Around, End, Parts, live, serve};
pub use stream::ByteStream;
use token::Listening;
use who::Opener;
use wire::{Reading, Writing};

/// So many links are held at once: those that the core has, and some that are told why they can't be let in. With more, nobody
/// is let in for a while, and whoever connects waits.
const HELD_MOST: usize = LINKS_MAX + 64;
/// From the end of a link for the core until it is closed: for its last words to be sent and read. As in v1.
const LAST_WORDS: Duration = Duration::from_secs(2);
/// One read, and about as much is written to a link in one round.
const AT_ONCE: usize = 64 << 10;
/// So many wait at the door, and of so many the signature is looked at, at once.
const AT_THE_DOOR: usize = 16;
/// Nobody is let in for so long after the system had no descriptor left for the last one.
const LET_IN_AGAIN: Duration = Duration::from_millis(100);

/// What still comes from the other end.
#[derive(Debug, PartialEq)]
enum Comes {
    More,
    /// They have hung up. What they said before that still counts.
    HungUp,
    /// Nothing that could be read on, and what they are told of it.
    Broken(Refusal),
}

struct Link {
    stream: ByteStream,
    /// For the log: nothing that they say of themselves.
    name: String,
    /// The window, if it is one: nobody else speaks on its link.
    window: Option<Opener>,
    comes: Comes,
    reading: Reading,
    /// There can be more messages in what was read, and it isn't time for them yet. Until then nothing more is read.
    waits: bool,
    /// The inbox had no room for it.
    kept: Option<Vec<u8>>,
    /// Their hello is with the core. Nothing behind it is looked at before that has decided.
    says_hello: bool,
    outbox: Outbox,
    writing: Writing,
    /// It goes on when the system says that there is room.
    is_stuck: bool,
    /// Nobody reads what is sent any more.
    is_deaf: bool,
    /// The last word is sent, and nothing comes after it.
    has_said_all: bool,
    /// The core has ended it.
    is_dropped: bool,
    /// The core was told that it has ended. By then it is closed.
    until: Option<Instant>,
}

impl Link {
    fn new(stream: ByteStream, name: String, window: Option<Opener>) -> Self {
        Self {
            stream,
            name,
            window,
            comes: Comes::More,
            reading: Reading::default(),
            waits: false,
            kept: None,
            says_hello: false,
            outbox: Outbox::default(),
            writing: Writing::default(),
            is_stuck: false,
            is_deaf: false,
            has_said_all: false,
            is_dropped: false,
            until: None,
        }
    }
    /// Whether the core talks with them.
    fn is_open(&self) -> bool {
        !self.is_dropped && self.until.is_none()
    }

    // ---- what comes
    fn wants_to_read(&self) -> bool {
        if self.until.is_some() { self.comes != Comes::HungUp } else { self.comes == Comes::More && !self.waits && !self.is_dropped }
    }
    /// Reads once. After the end it is thrown away: then it only matters whether they have hung up.
    fn read(&mut self, into: &mut [u8]) {
        let count = match self.stream.read(into) {
            Ok(0) => return self.comes = Comes::HungUp,
            Ok(count) => count,
            Err(e) if e.kind() == ErrorKind::Interrupted => return,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                // (whoever reads nothing has gone, and everything that they said before is here by now)
                if self.is_deaf {
                    self.comes = Comes::HungUp;
                }
                return;
            }
            Err(e) if matches!(e.kind(), ErrorKind::ConnectionReset | ErrorKind::BrokenPipe) => return self.comes = Comes::HungUp,
            Err(_) => return self.breaks(Refusal::new(ErrorCode::BadMessage, "What was sent can't be read.")),
        };
        if self.until.is_some() {
            return;
        }
        if self.window.as_ref().is_some_and(|window| !window.still_speaks(self.stream.reads())) {
            return self.breaks(Refusal::new(ErrorCode::NotDeckhand, "Another program speaks on this link than the one that opened it."));
        }
        self.reading.came(&into[..count]);
        self.waits = true;
    }
    fn breaks(&mut self, why: Refusal) {
        // (after the end nobody is told anything any more)
        self.comes = if self.until.is_some() { Comes::HungUp } else { Comes::Broken(why) };
    }
    /// Gives the inbox what has come, as far as it has room and it is time for it. How many messages.
    fn hand_on(&mut self, id: LinkId, inbox: &mut Inbox) -> usize {
        let mut count = 0;
        self.says_hello &= !inbox.is_empty(id);
        while self.waits && !self.says_hello && self.is_open() {
            let is_hello = !self.reading.has_begun();
            match self.kept.take().map_or_else(|| self.reading.next(), |kept| Ok(Some(kept))) {
                Ok(Some(mut message)) => {
                    if inbox.put(id, &mut message) == Sent::No {
                        self.kept = Some(message);
                        break;
                    }
                    self.says_hello = is_hello;
                    count += 1;
                }
                Ok(None) => self.waits = false,
                Err(why) => {
                    self.waits = false;
                    self.breaks(why);
                }
            }
        }
        count
    }

    // ---- what goes
    /// Writes what goes now, up to a link's share. `true`: the core has to give it a view.
    fn write(&mut self) -> bool {
        let (mut left, mut wants_view) = (4 * AT_ONCE, false);
        while !self.is_stuck && !self.is_deaf && !self.has_said_all {
            if self.writing.waiting().is_empty() {
                wants_view |= self.writing.fill(&mut self.outbox, self.reading.has_frames()) == Next::AskForView;
            }
            if self.writing.waiting().is_empty() {
                if self.until.is_some() {
                    self.stream.say_no_more();
                    self.has_said_all = true;
                }
                break;
            }
            match self.stream.write(self.writing.waiting()) {
                Ok(count) => {
                    self.writing.went(count);
                    left = left.saturating_sub(count);
                    self.is_stuck = left == 0; // (the system says at once that it can go on: after the others)
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => self.is_stuck = true,
                Err(_) => self.is_deaf = true,
            }
        }
        wants_view
    }

    // ---- its end
    /// Whether the core has heard all of it, and is to be told that it has ended.
    fn is_over(&self, id: LinkId, inbox: &Inbox) -> bool {
        self.until.is_none() && (self.is_dropped || self.comes != Comes::More && !self.waits && !self.says_hello && inbox.is_empty(id))
    }
    /// The event for the core, and why it ended, for the log.
    fn ends(&mut self, id: LinkId) -> (Event, String) {
        assert!(self.until.is_none(), "a link ends once");
        let why = match &self.comes {
            _ if self.is_dropped => "this core ended it".into(),
            Comes::Broken(why) => {
                let last = CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: why.clone() });
                let _ = self.outbox.send(Sending::Message(write(&last)));
                why.message().to_string()
            }
            Comes::More | Comes::HungUp => "it hung up".into(),
        };
        // (no view comes any more, and the last words don't wait for one)
        self.outbox.ends();
        self.until = Some(Instant::now() + LAST_WORDS);
        (Event::Closed { link: id, by_them: !self.is_dropped && self.comes == Comes::HungUp }, why)
    }
    /// Whether it can be closed.
    fn is_gone(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| until <= now || self.comes == Comes::HungUp && (self.has_said_all || self.is_deaf))
    }

    fn check(&self, id: LinkId, inbox: &Inbox) {
        assert!(self.kept.is_none() || self.waits, "{id:?} keeps a message, and nobody comes back for it");
        assert!(!self.says_hello || self.waits, "{id:?} reads on before its hello was answered");
        assert!(!self.has_said_all || self.until.is_some(), "{id:?} was silenced, and the core doesn't know");
        assert!(self.until.is_none() || self.is_dropped || inbox.is_empty(id), "{id:?} ended before its last message was heard");
    }
}

/// Somebody comes in: over `core.sock`, or because another part of Deckhand has a link for them.
struct Arrival {
    stream: ByteStream,
    peer: Peer,
    name: String,
    window: Option<Opener>,
    /// Its signature was looked at, on a thread of its own.
    was_looked_at: bool,
}

/// For the threads that let somebody in and know who that is: the network edge.
#[derive(Clone)]
pub struct Door {
    arrivals: SyncSender<Arrival>,
    waker: Waker,
}
impl Door {
    /// `peer`: as it was proved. `false`: too many wait at the door just now, and this link was closed.
    pub fn open(&self, stream: ByteStream, peer: Peer) -> bool {
        let name = match &peer {
            Peer::Program { .. } => "a program",
            Peer::Browser { .. } => "a browser",
            Peer::Machine { .. } => "another machine",
        };
        let is_in = self.arrivals.try_send(Arrival { stream, peer, name: name.into(), window: None, was_looked_at: false }).is_ok();
        self.waker.wake();
        is_in
    }
}

/// All links. The core has a copy to send with, and the loop one to hear from them.
#[derive(Clone)]
pub struct Links(Rc<RefCell<All>>);

struct All {
    links: BTreeMap<LinkId, Link>,
    last: u64,
    inbox: Inbox,
    /// How many messages are in it, and how many of them belong to this round.
    in_inbox: usize,
    round: usize,
    /// The core hears of them before it hears from them.
    opened: VecDeque<(LinkId, Peer)>,
    /// They have room for a view.
    rooms: Vec<LinkId>,

    listening: Option<Listening>,
    /// The core has ended: nobody comes in any more.
    is_over: bool,
    let_in_again: Option<Instant>,
    door: Door,
    arrivals: Receiver<Arrival>,
    /// Of so many the signature is looked at just now.
    looked_at: usize,
    /// This core and the session holder: nobody whom they started is a window.
    starters: Vec<ProcessId>,

    wakes: Wakes,
    /// For the core's log.
    notes: Vec<String>,
    space: Box<[u8]>,
}

impl Links {
    pub fn new() -> io::Result<Self> {
        let (waker, wakes) = wake::pair()?;
        let (to, arrivals) = mpsc::sync_channel(AT_THE_DOOR);
        let me = rustix::process::getpid();
        let this = process::born(me).map(|started| ProcessId { pid: me.as_raw_nonzero().get() as u32, started });
        Ok(Self(Rc::new(RefCell::new(All {
            links: BTreeMap::new(),
            last: 0,
            inbox: Inbox::default(),
            in_inbox: 0,
            round: 0,
            opened: VecDeque::new(),
            rooms: vec![],
            listening: None,
            is_over: false,
            let_in_again: None,
            door: Door { arrivals: to, waker },
            arrivals,
            looked_at: 0,
            starters: this.into_iter().collect(),
            wakes,
            notes: vec![],
            space: vec![0; AT_ONCE].into(),
        }))))
    }
    pub fn door(&self) -> Door {
        self.0.borrow().door.clone()
    }
    /// Ends the loop's sleep: for every thread that has news for the core.
    pub fn waker(&self) -> Waker {
        self.0.borrow().door.waker.clone()
    }
    /// The session holder: from now on nobody whom it started is let in as the window.
    pub fn starts_no_window(&self, holder: ProcessId) {
        self.0.borrow_mut().starters.push(holder);
    }
    fn listen(&self, listening: Option<Listening>) {
        self.0.borrow_mut().listening = listening;
    }

    /// Sends what waits, and sleeps until something happens, but no longer than this. What the core is told of it, [`Self::next`]
    /// says, until it says `None`: that is one round.
    pub fn wait(&self, most: Option<Duration>) -> io::Result<()> {
        let mut all = self.0.borrow_mut();
        all.go_on();
        let ready = all.sleep(most)?;
        all.take_in(&ready);
        Ok(())
    }
    /// Everything that has come belongs to this round. For a deadline: no answer comes too late that was here before it.
    pub fn hear_all(&self) {
        let mut all = self.0.borrow_mut();
        all.round = all.in_inbox;
    }
    /// Not while somebody still works on the event before it.
    pub fn next(&self) -> Option<Event> {
        self.0.borrow_mut().next()
    }
    /// The core has ended. What was on its way is still sent, and then everybody is let go, whoever reads nothing soon after.
    fn part(&self) -> io::Result<()> {
        {
            let mut all = self.0.borrow_mut();
            (all.listening, all.is_over) = (None, true);
            for (id, link) in all.links.iter_mut().filter(|(_, link)| link.until.is_none()) {
                link.ends(*id);
            }
        }
        loop {
            let mut all = self.0.borrow_mut();
            all.go_on();
            all.links.retain(|_, link| !link.has_said_all && !link.is_deaf);
            if all.links.is_empty() {
                return Ok(());
            }
            drop(all);
            self.wait(None)?;
            while self.next().is_some() {}
        }
    }
    /// For the core's log.
    pub fn notes(&self) -> Vec<String> {
        std::mem::take(&mut self.0.borrow_mut().notes)
    }
    /// How many are held, those included that only have their last words to say.
    pub fn count(&self) -> usize {
        self.0.borrow().links.len()
    }
    /// Every invariant, between two rounds.
    pub fn check(&self) {
        let all = self.0.borrow();
        all.links.iter().for_each(|(id, link)| link.check(*id, &all.inbox));
        assert!(all.round <= all.in_inbox, "more belong to a round than there are");
        assert!(all.links.len() <= HELD_MOST && all.looked_at <= AT_THE_DOOR, "too many are held");
    }
}

#[derive(Clone, Copy)]
enum Ready {
    Wakes,
    Listener,
    Reads(LinkId),
    Writes(LinkId),
}

impl All {
    fn hand_on(&mut self) {
        for (id, link) in &mut self.links {
            self.in_inbox += link.hand_on(*id, &mut self.inbox);
        }
    }
    /// What the last round has made possible: a full inbox has room again, a hello is answered, and there is something to send.
    fn go_on(&mut self) {
        self.hand_on();
        self.rooms.extend(self.links.iter_mut().filter_map(|(id, link)| link.write().then_some(*id)));
    }

    /// Whether the next round has something to do that no descriptor tells of.
    fn is_busy(&self) -> bool {
        self.in_inbox > 0 || !self.rooms.is_empty() || self.links.iter().any(|(id, link)| link.is_over(*id, &self.inbox) || link.is_deaf && link.wants_to_read())
    }
    fn has_place(&self) -> bool {
        self.links.len() + self.looked_at < HELD_MOST && self.looked_at < AT_THE_DOOR
    }
    fn sleep(&mut self, most: Option<Duration>) -> io::Result<Vec<Ready>> {
        let now = Instant::now();
        let before = self.links.len();
        self.links.retain(|_, link| !link.is_gone(now));
        self.let_in_again = self.let_in_again.filter(|at| *at > now);
        // (whoever waits at the door for a place gets one of those)
        let is_busy = self.links.len() < before || self.is_busy();
        let ends = self.links.values().filter_map(|link| link.until).chain(self.let_in_again).map(|at| at.saturating_duration_since(now));
        let most = if is_busy { Some(Duration::ZERO) } else { ends.chain(most).min() };

        let mut wants = vec![Want { name: Ready::Wakes, fd: self.wakes.as_fd(), read: true, write: false }];
        let lets_in = self.has_place() && self.let_in_again.is_none();
        wants.extend(self.listening.iter().filter(|_| lets_in).map(|it| Want { name: Ready::Listener, fd: it.as_fd(), read: true, write: false }));
        for (id, link) in &self.links {
            wants.push(Want { name: Ready::Reads(*id), fd: link.stream.reads(), read: link.wants_to_read(), write: false });
            let writes = link.stream.writes().filter(|_| link.is_stuck && !link.is_deaf);
            wants.extend(writes.map(|fd| Want { name: Ready::Writes(*id), fd, read: false, write: true }));
        }
        Ok(poll::wait(&wants, most)?.into_iter().map(|it| it.name).collect())
    }

    fn take_in(&mut self, ready: &[Ready]) {
        for name in ready {
            match name {
                Ready::Wakes => self.wakes.clear(),
                Ready::Listener => self.let_in(),
                Ready::Reads(id) => self.links.get_mut(id).expect("it was just asked for").read(&mut self.space),
                Ready::Writes(id) => self.links.get_mut(id).expect("it was just asked for").is_stuck = false,
            }
        }
        for link in self.links.values_mut().filter(|link| link.is_deaf && link.wants_to_read()) {
            link.read(&mut self.space);
        }
        while self.links.len() < HELD_MOST
            && let Ok(arrival) = self.arrivals.try_recv()
        {
            self.looked_at -= usize::from(arrival.was_looked_at);
            self.comes_in(arrival);
        }
        self.hand_on();
        self.round = self.links.keys().filter(|id| !self.inbox.is_empty(**id)).count();
    }

    fn next(&mut self) -> Option<Event> {
        if let Some((link, peer)) = self.opened.pop_front() {
            return Some(Event::Opened { link, peer });
        }
        while let Some(link) = self.rooms.pop() {
            if self.open(link).is_some() {
                return Some(Event::Room { link });
            }
        }
        while self.round > 0 {
            (self.round, self.in_inbox) = (self.round - 1, self.in_inbox - 1);
            let (link, bytes) = self.inbox.take().expect("they were counted");
            // (nothing that came behind the last word of a link counts)
            if self.open(link).is_some() {
                return Some(Event::Said { link, bytes });
            }
        }
        let (id, link) = self.links.iter_mut().find(|(id, link)| link.is_over(**id, &self.inbox))?;
        let (event, why) = link.ends(*id);
        if link.window.is_some() || matches!(link.comes, Comes::Broken(_)) {
            self.notes.push(format!("the link to {} ended: {why}", link.name));
        }
        Some(event)
    }
    fn open(&mut self, link: LinkId) -> Option<&mut Link> {
        self.links.get_mut(&link).filter(|link| link.is_open())
    }

    // ---- who comes
    fn comes_in(&mut self, it: Arrival) {
        if self.is_over {
            return;
        }
        self.last += 1;
        let id = LinkId(self.last);
        self.links.insert(id, Link::new(it.stream, it.name, it.window));
        self.opened.push_back((id, it.peer));
    }
    fn let_in(&mut self) {
        // (whoever comes and goes at once takes no place, and there can be many of them)
        for _ in 0..AT_THE_DOOR {
            let Some(listening) = self.listening.as_ref().filter(|_| self.has_place()) else { return };
            match sock::accept(listening) {
                Ok(socket) => self.accept(socket),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return,
                Err(e) if matches!(e.kind(), ErrorKind::ConnectionAborted | ErrorKind::Interrupted) => {}
                Err(e) => {
                    self.notes.push(format!("nobody can be let in just now: {e}"));
                    self.let_in_again = Some(Instant::now() + LET_IN_AGAIN);
                    return;
                }
            }
        }
    }
    fn accept(&mut self, socket: OwnedFd) {
        let opener = match Opener::of(&socket) {
            Ok(opener) => opener,
            Err(why) => return self.notes.extend(why),
        };
        let stream = ByteStream::Socket(socket);
        if opener.may_be_window(&self.starters) {
            return self.look_at(stream, opener);
        }
        let name = format!("process {}", opener.pid());
        self.comes_in(Arrival { stream, peer: Peer::Program { line: opener.line, ours: None }, name, window: None, was_looked_at: false });
    }
    /// Whether it is the window. The answer comes in at the door.
    fn look_at(&mut self, stream: ByteStream, opener: Opener) {
        let door = self.door.clone();
        let looks = thread::Builder::new().name("whose signature".into()).spawn(move || {
            let (pid, line) = (opener.pid(), opener.line.clone());
            let (ours, name) = match opener.is_window() {
                Ok(signed) => (Some(signed), format!("the window (process {pid})")),
                Err(why) => (None, format!("process {pid}, whose signature isn't Deckhand's ({why})")),
            };
            let arrival = Arrival { stream, window: ours.map(|_| opener), peer: Peer::Program { line, ours }, name, was_looked_at: true };
            let _ = door.arrivals.send(arrival); // (an error: this core has ended)
            door.waker.wake();
        });
        match looks {
            Ok(_) => self.looked_at += 1,
            Err(e) => self.notes.push(format!("nobody can look whose window this is, so it has to come again: {e}")),
        }
    }
}

impl MessageBus for Links {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.outbox.send(Sending::Message(message)))
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.outbox.call(message))
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.outbox.view(message, beside.map(|(channel, bytes)| Sending::Stream(channel, bytes))))
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.outbox.send(Sending::Stream(channel, bytes)))
    }
    fn drop_link(&mut self, link: LinkId) {
        if let Some(link) = self.0.borrow_mut().open(link) {
            link.is_dropped = true;
        }
    }
}

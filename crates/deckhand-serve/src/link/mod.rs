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
        Broken, Core,
        inbox::Inbox,
        io::{Event, LinkId, MessageBus, Peer, ProcessId, Sent, Signed},
        outbox::{Next, Outbox, Sending},
    },
    limits::LINKS_MAX,
    model::Model,
};
use deckhand_os::{
    lock,
    poll::{self, Want},
    process, sock,
    wake::{self, Waker, Wakes},
};
use deckhand_protocol::{
    caller::Caller,
    error::{ErrorCode, Refusal},
    frame::Channel,
    hello::Refused,
    id::MachineId,
    message::{CoreMessage, write},
    version::PROTOCOL,
};

use crate::edge::machine::{Mailbox, Runner};
pub use run::{Around, End, Instead, Parts, live, part, serve, the_lock};
pub use stream::ByteStream;
pub(crate) use token::{Name as SocketName, pairing_socket};
use who::Opener;
pub(crate) use wire::Reading;
use wire::Writing;

/// So many links are held at once: those that the core has, and some that are told why they can't be let in. With more, nobody
/// is let in for a while, and whoever connects waits.
const HELD_MOST: usize = LINKS_MAX + 64;
/// From the end of a link for the core until it is closed: for its last words to be sent and read. As in v1. It is a courtesy:
/// whoever is slower than that asks again on their next link, and hears there how things stand.
///
/// It is all the time that the end of a core takes, too, unless the session holder stands still: and the next one waits for it
/// no longer than that. (Then the next one ends, and whoever launched it starts another.)
const LAST_WORDS: Duration = Duration::from_secs(2);
const _: () = assert!(LAST_WORDS.as_millis() < lock::OTHER_ENDS.as_millis());
/// (nor does a program that a worker had begun, which is asked to end and then killed)
const _: () = assert!(deckhand_files::program::AFTER.as_millis() < LAST_WORDS.as_millis());
/// One read, and about as much is written to a link in one round.
const AT_ONCE: usize = 64 << 10;
/// So many wait at the door, and of so many the signature is looked at, at once.
const AT_THE_DOOR: usize = 16;
/// Nobody is let in for so long after the system had no descriptor left for the last one. (macOS has hung up on that one, which
/// has to come again. Linux lets it wait.)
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

enum Transport {
    Local(ByteStream),
    Machine { mailbox: Box<Mailbox>, machine: MachineId, opened: bool },
}

struct Link {
    stream: Transport,
    /// For the log: nothing that they say of themselves.
    name: String,
    /// The window, if it is one: nobody else speaks on its link.
    window: Option<Opener>,
    comes: Comes,
    reading: Reading,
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
    fn new(stream: Transport, name: String, window: Option<Opener>) -> Self {
        Self {
            stream,
            name,
            window,
            comes: Comes::More,
            reading: Reading::default(),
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
    fn wants_to_read(&self, id: LinkId, inbox: &Inbox) -> bool {
        if self.until.is_some() { self.comes != Comes::HungUp } else { self.comes == Comes::More && !self.is_dropped && inbox.has_room(id) }
    }
    /// Reads once, and gives the inbox every message that is whole by then: nothing that could be heard waits here. After the
    /// end it is thrown away, and only matters for how they speak and whether they have hung up.
    fn read(&mut self, id: LinkId, into: &mut [u8], inbox: &mut Inbox) {
        let Transport::Local(stream) = &self.stream else { unreachable!("only descriptors are polled") };
        let count = match stream.read(into) {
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
            return self.reading.begins(into[0]);
        }
        if self.window.as_ref().is_some_and(|window| !window.still_speaks(stream.reads())) {
            return self.breaks(Refusal::new(ErrorCode::NotDeckhand, "Another program speaks on this link than the one that opened it."));
        }
        self.reading.came(&into[..count]);
        loop {
            match self.reading.next() {
                Ok(Some(said)) => inbox.put(id, said),
                Ok(None) => return,
                Err(why) => return self.breaks(why),
            }
        }
    }
    fn breaks(&mut self, why: Refusal) {
        // (after the end nobody is told anything any more)
        self.comes = if self.until.is_some() { Comes::HungUp } else { Comes::Broken(why) };
    }

    fn frames_mut(&mut self) -> &mut Outbox {
        match &mut self.stream {
            Transport::Machine { mailbox, .. } => &mut mailbox.terminals.frames,
            Transport::Local(_) => &mut self.outbox,
        }
    }

    // ---- what goes
    /// Writes what goes now, up to a link's share. `true`: the core has to give it a view.
    fn write(&mut self) -> bool {
        let mut left = 4 * AT_ONCE;
        let mut wants_view = match &mut self.stream {
            Transport::Machine { mailbox, .. } if !self.is_dropped && self.until.is_none() => mailbox.flush_views(),
            _ => false,
        };
        while !self.is_stuck && !self.is_deaf && !self.has_said_all {
            if self.writing.waiting().is_empty() {
                match self.reading.has_frames() {
                    Some(has_frames) => wants_view |= self.writing.fill(&mut self.outbox, has_frames) == Next::AskForView,
                    None if self.outbox.is_empty() || self.comes == Comes::HungUp => {}
                    // (their first byte says how to tell them. After the end it has as long for that as they have to read)
                    None => break,
                }
            }
            if self.writing.waiting().is_empty() {
                if self.until.is_some() {
                    match &mut self.stream {
                        Transport::Local(stream) => stream.say_no_more(),
                        Transport::Machine { mailbox, .. } => mailbox.finish(),
                    }
                    self.has_said_all = true;
                }
                break;
            }
            let bytes = self.writing.waiting();
            let wrote = match &self.stream {
                Transport::Local(stream) => stream.write(bytes),
                Transport::Machine { mailbox, .. } => mailbox.write(bytes),
            };
            match wrote {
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

    fn authorized(&mut self, model: &Model) -> bool {
        if let Transport::Machine { mailbox, machine, .. } = &self.stream
            && mailbox.machine(model) != Some(*machine)
        {
            self.retire();
            return false;
        }
        true
    }

    /// Revocation and replacement invalidate even the bytes already in either queue.
    fn retire(&mut self) {
        let Transport::Machine { mailbox, .. } = &mut self.stream else { unreachable!() };
        mailbox.input.close();
        self.is_deaf = true;
        self.is_dropped = true;
        self.comes = Comes::HungUp;
    }

    // ---- its end
    /// Whether the core has heard all of it, and is to be told that it has ended.
    fn is_over(&self, id: LinkId, inbox: &Inbox) -> bool {
        self.until.is_none() && (self.is_dropped || self.comes != Comes::More && inbox.is_empty(id))
    }
    /// The event for the core, and why it ended, for the log. Nothing that it said counts any more.
    fn ends(&mut self, id: LinkId, inbox: &mut Inbox, last_words: Duration) -> (Event, String) {
        assert!(self.until.is_none(), "a link ends once");
        inbox.forget(id);
        let why = match &self.comes {
            _ if self.is_dropped => "this core ended it".into(),
            Comes::Broken(why) => {
                self.outbox.ends(write(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: why.clone() })));
                why.message().to_string()
            }
            Comes::More | Comes::HungUp => "it hung up".into(),
        };
        // (no view comes any more, and nothing waits for one)
        self.outbox.no_views();
        self.until = Some(Instant::now() + last_words);
        (Event::Closed { link: id, by_them: !self.is_dropped && self.comes == Comes::HungUp }, why)
    }
    /// Whether it can be closed.
    fn is_gone(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| until <= now || self.comes == Comes::HungUp && (self.has_said_all || self.is_deaf))
    }

    fn check(&self, id: LinkId, inbox: &Inbox) {
        assert!(!self.has_said_all || self.until.is_some(), "{id:?} was silenced, and the core doesn't know");
        assert!(self.until.is_none() || inbox.is_empty(id), "{id:?} has ended, and something of it is still to be heard");
    }
}

/// Somebody comes in: over `core.sock`, or because another part of Deckhand has a link for them.
struct Arrival {
    stream: ByteStream,
    peer: Peer,
    name: String,
    window: Option<Opener>,
    /// Its signature was looked at, on a thread of its own. It has its number from before that: of two links the one that was
    /// opened last has the higher one, whoever was looked at first.
    was_looked_at: Option<LinkId>,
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
        let is_in = self.arrivals.try_send(Arrival { stream, peer, name: name.into(), window: None, was_looked_at: None }).is_ok();
        self.waker.wake();
        is_in
    }
}

/// All links. The core has a copy to send with, and the loop one to hear from them.
#[derive(Clone)]
pub struct Links(Rc<RefCell<All>>);

struct All {
    links: BTreeMap<LinkId, Link>,
    /// [`LAST_WORDS`]. A test has less time.
    last_words: Duration,
    /// What the last sleep has found, until it is taken in.
    ready: Vec<poll::Ready<Ready>>,
    last: u64,
    inbox: Inbox,
    /// Whose next message still belongs to this round. If all of them do ([`Links::hear`]), they begin anew until there is none.
    round: VecDeque<LinkId>,
    hears_all: bool,
    /// The core hears of them before it hears from them.
    opened: VecDeque<(LinkId, Peer)>,
    /// They have room for a view.
    rooms: Vec<LinkId>,
    /// They have room for more of their terminals.
    flows: Vec<LinkId>,

    listening: Option<OwnedFd>,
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
            last_words: LAST_WORDS,
            ready: vec![],
            last: 0,
            inbox: Inbox::default(),
            round: VecDeque::new(),
            hears_all: false,
            opened: VecDeque::new(),
            rooms: vec![],
            flows: vec![],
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
    fn listen(&self, listening: Option<OwnedFd>) {
        self.0.borrow_mut().listening = listening;
    }

    /// Sends what waits, and sleeps until something happens, but no longer than this. After that [`Self::hear`]: here nothing is
    /// read from anybody, so whoever wants to know when nothing was there asks the clock right after it. `beside`: what else is
    /// waited for, and what comes back is what that is ready for.
    pub fn wait(&self, most: Option<Duration>, beside: Option<Want<'_, ()>>) -> io::Result<Option<poll::Ready<()>>> {
        let mut all = self.0.borrow_mut();
        all.go_on();
        all.ready = all.sleep(most, beside)?;
        if all.ready.iter().any(|it| matches!(it.name, Ready::Wakes)) {
            all.wakes.clear(); // (before anybody looks for the news: whoever wakes it later has some that nobody has seen)
        }
        let beside = all.ready.iter().find(|it| matches!(it.name, Ready::Beside));
        Ok(beside.map(|it| poll::Ready { name: (), read: it.read, write: it.write }))
    }
    /// Takes in what has come: one round's share, or, with `all`, everything that was read. That is for a deadline: no answer comes
    /// too late that was here before it, and whoever says more and more doesn't put it off. [`Self::next`] says what the core is told
    /// of it, until it says `None`: that is one round.
    pub fn hear(&self, all: bool) {
        let mut links = self.0.borrow_mut();
        links.take_in();
        links.hears_all = all;
    }
    /// Not while somebody still works on the event before it.
    pub fn next(&self) -> Option<Event> {
        self.0.borrow_mut().next()
    }
    /// Number transports in acceptance order, not hello order. They are invisible to the
    /// engine until a whole first message arrives. A probe never takes an engine slot.
    pub(crate) fn incoming(&self, model: &Model, incoming: Vec<Mailbox>) {
        let mut all = self.0.borrow_mut();
        for mailbox in incoming {
            if !all.has_place() {
                break;
            }
            if let Some(machine) = mailbox.machine(model) {
                let id = all.number();
                let mut link = Link::new(Transport::Machine { mailbox: Box::new(mailbox), machine, opened: false }, "another machine".into(), None);
                link.reading.begins(0);
                all.links.insert(id, link);
            }
        }
    }

    /// Use the snapshot just published by the writer, including for idle links. Don't
    /// wait for the network task to notice revocation before freeing the engine slot.
    fn fence_machines(&self, core: &mut Core, runner: &Runner) -> Result<(), Broken> {
        let mut closed = vec![];
        {
            let All { links, inbox, last_words, .. } = &mut *self.0.borrow_mut();
            for (id, link) in links {
                let Transport::Machine { mailbox, machine, opened } = &mut link.stream else { continue };
                if mailbox.current(core.model(), runner, *machine) {
                    if *opened && !link.is_dropped && link.until.is_none() {
                        mailbox.terminals.flush(core.model(), *id);
                    }
                    continue;
                }
                let opened = *opened;
                link.retire();
                if link.until.is_none() {
                    let (event, _) = link.ends(*id, inbox, *last_words);
                    if opened {
                        closed.push(event);
                    }
                }
            }
        }
        for event in closed {
            core.turn(event)?;
        }
        Ok(())
    }

    /// Never hold the bus across a turn: the engine may send or end this very link.
    pub(crate) fn dispatch(&self, core: &mut Core, event: Event) -> Result<(), Broken> {
        let id = match &event {
            Event::Said { link, .. } | Event::OnChannel { link, .. } | Event::Room { link } | Event::Flows { link } => *link,
            Event::Closed { link, .. } => {
                // Only tear down the original, never-reused LinkId. A probe never opened one.
                if matches!(self.0.borrow().links[link].stream, Transport::Machine { opened: false, .. }) {
                    return Ok(());
                }
                return core.turn(event);
            }
            _ => return core.turn(event),
        };
        let hello = {
            let mut all = self.0.borrow_mut();
            let Some(link) = all.open(id) else { return Ok(()) };
            if !link.authorized(core.model()) {
                return Ok(());
            }
            match &mut link.stream {
                Transport::Machine { machine, opened, .. } if !*opened => {
                    *opened = true;
                    Some(*machine)
                }
                _ => None,
            }
        };
        let Some(machine) = hello else { return core.turn(event) };
        assert!(matches!(event, Event::Said { .. }), "a machine starts with a message");
        core.turn(Event::Opened { link: id, peer: Peer::Machine { machine } })?;
        if !self.0.borrow_mut().open(id).is_some_and(|link| link.authorized(core.model())) {
            return Ok(()); // The engine may have been full; preserve its refusal.
        }
        core.turn(event)?;
        let welcomed = core.model().engine.links().any(|(key, link)| *key == id && link.caller == Some(Caller::UserElsewhere { machine }));
        let mut all = self.0.borrow_mut();
        let Some(link) = all.open(id) else { return Ok(()) };
        if !welcomed {
            link.retire();
            return Ok(());
        }
        let Transport::Machine { mailbox, .. } = &link.stream else { unreachable!() };
        mailbox.welcome();
        // A failed hello can't evict a working connection. A successful one also
        // supersedes slower, still provisional transports of the same identity.
        for (_, older) in all.links.range_mut(..id) {
            if matches!(older.stream, Transport::Machine { machine: peer, .. } if peer == machine) {
                older.retire();
            }
        }
        Ok(())
    }

    /// The core has ended, and hears nobody any more. What was on its way is still sent.
    fn part(&self) {
        let all = &mut *self.0.borrow_mut();
        all.is_over = true;
        for (id, link) in all.links.iter_mut().filter(|(_, link)| link.until.is_none()) {
            link.ends(*id, &mut all.inbox, all.last_words);
        }
    }
    /// How long whoever is let go has for what was said last: two seconds, unless a test says less.
    pub fn set_last_words(&self, most: Duration) {
        self.0.borrow_mut().last_words = most;
    }
    pub(crate) fn last_words(&self) -> Duration {
        self.0.borrow().last_words
    }
    /// After [`Self::part`], after each round: whether everybody was let go. Whoever reads nothing is, soon.
    fn have_parted(&self) -> bool {
        let mut all = self.0.borrow_mut();
        all.go_on();
        all.links.retain(|_, link| !link.has_said_all && !link.is_deaf);
        all.links.is_empty()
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
        assert!(all.inbox.links().all(|id| all.links.contains_key(&id)), "nobody says something that is still to be heard");
        assert!(all.links.len() <= HELD_MOST && all.looked_at <= AT_THE_DOOR, "too many are held");
    }
}

#[derive(Clone, Copy)]
enum Ready {
    Beside,
    Wakes,
    Listener,
    Reads(LinkId),
    Writes(LinkId),
}

impl All {
    /// What the last round has made possible: there is something to send. (Whose inbox has room again is read from.)
    fn go_on(&mut self) {
        for (id, link) in &mut self.links {
            self.rooms.extend(link.write().then_some(*id));
            self.flows.extend(link.frames_mut().flows_again().then_some(*id));
        }
    }

    /// Whether the next round has something to do that no descriptor tells of.
    fn is_busy(&self) -> bool {
        let is_busy = |(id, link): (&LinkId, &Link)| {
            let queued = matches!(&link.stream, Transport::Machine { mailbox, .. } if link.is_open() && !mailbox.input.is_empty());
            queued || link.is_over(*id, &self.inbox) || link.is_deaf && link.wants_to_read(*id, &self.inbox)
        };
        self.inbox.links().next().is_some() || !self.rooms.is_empty() || !self.flows.is_empty() || self.links.iter().any(is_busy)
    }
    fn has_place(&self) -> bool {
        self.links.len() + self.looked_at < HELD_MOST && self.looked_at < AT_THE_DOOR
    }
    fn sleep(&mut self, most: Option<Duration>, beside: Option<Want<'_, ()>>) -> io::Result<Vec<poll::Ready<Ready>>> {
        let now = Instant::now();
        let before = self.links.len();
        self.links.retain(|_, link| !link.is_gone(now));
        self.let_in_again = self.let_in_again.filter(|at| *at > now);
        // (whoever waits at the door for a place gets one of those)
        let is_busy = self.links.len() < before || self.is_busy();
        let ends = self.links.values().filter_map(|link| link.until).chain(self.let_in_again).map(|at| at.saturating_duration_since(now));
        let most = if is_busy { Some(Duration::ZERO) } else { ends.chain(most).min() };

        let mut wants = vec![Want { name: Ready::Wakes, fd: self.wakes.as_fd(), read: true, write: false }];
        wants.extend(beside.map(|Want { name: (), fd, read, write }| Want { name: Ready::Beside, fd, read, write }));
        let lets_in = self.has_place() && self.let_in_again.is_none();
        wants.extend(self.listening.iter().filter(|_| lets_in).map(|it| Want { name: Ready::Listener, fd: it.as_fd(), read: true, write: false }));
        for (id, link) in &self.links {
            let Transport::Local(stream) = &link.stream else { continue };
            wants.push(Want { name: Ready::Reads(*id), fd: stream.reads(), read: link.wants_to_read(*id, &self.inbox), write: false });
            let writes = stream.writes().filter(|_| link.is_stuck && !link.is_deaf);
            wants.extend(writes.map(|fd| Want { name: Ready::Writes(*id), fd, read: false, write: true }));
        }
        poll::wait(&wants, most)
    }

    fn take_in(&mut self) {
        for it in std::mem::take(&mut self.ready) {
            match &it.name {
                Ready::Beside | Ready::Wakes => {}
                Ready::Listener => self.let_in(),
                Ready::Reads(id) => self.links.get_mut(id).expect("it was just asked for").read(*id, &mut self.space, &mut self.inbox),
                Ready::Writes(id) => self.links.get_mut(id).expect("it was just asked for").is_stuck = false,
            }
        }
        for (id, link) in &mut self.links {
            if let Transport::Machine { mailbox, .. } = &mut link.stream {
                link.is_stuck = false; // the pump wakes us whenever it takes a chunk
                if mailbox.input.is_closed() {
                    link.retire();
                } else if link.until.is_none()
                    && !link.is_dropped
                    && self.inbox.has_room(*id)
                    && let Ok(said) = mailbox.input.try_recv()
                {
                    self.inbox.put(*id, said);
                }
            } else if link.is_deaf && link.wants_to_read(*id, &self.inbox) {
                link.read(*id, &mut self.space, &mut self.inbox);
            }
        }
        while self.links.len() < HELD_MOST
            && let Ok(arrival) = self.arrivals.try_recv()
        {
            self.looked_at -= usize::from(arrival.was_looked_at.is_some());
            self.comes_in(arrival);
        }
        self.round = self.inbox.links().collect();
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
        while let Some(link) = self.flows.pop() {
            if self.open(link).is_some() {
                return Some(Event::Flows { link });
            }
        }
        while let Some(link) = self.whose_turn() {
            // (nothing that came behind the last word of a link counts)
            if self.open(link).is_some()
                && let Some(said) = self.inbox.take(link)
            {
                return Some(said.of(link));
            }
        }
        let (id, link) = self.links.iter_mut().find(|(id, link)| link.is_over(**id, &self.inbox))?;
        let (event, why) = link.ends(*id, &mut self.inbox, self.last_words);
        if link.window.is_some() || matches!(link.comes, Comes::Broken(_)) {
            self.notes.push(format!("the link to {} ended: {why}", link.name));
        }
        Some(event)
    }
    fn whose_turn(&mut self) -> Option<LinkId> {
        if self.hears_all && self.round.is_empty() {
            self.round = self.inbox.links().filter(|id| self.links[id].is_open()).collect();
        }
        self.round.pop_front()
    }
    fn open(&mut self, link: LinkId) -> Option<&mut Link> {
        self.links.get_mut(&link).filter(|link| link.is_open())
    }

    // ---- who comes
    fn comes_in(&mut self, it: Arrival) {
        if self.is_over {
            return;
        }
        let id = it.was_looked_at.unwrap_or_else(|| self.number());
        self.links.insert(id, Link::new(Transport::Local(it.stream), it.name, it.window));
        self.opened.push_back((id, it.peer));
    }
    fn number(&mut self) -> LinkId {
        self.last += 1;
        LinkId(self.last)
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
            return self.look_at(stream, opener, Opener::is_window);
        }
        let name = format!("process {}", opener.pid());
        self.comes_in(Arrival { stream, peer: Peer::Program { line: opener.line, ours: None }, name, window: None, was_looked_at: None });
    }
    /// Whether it is the window. The answer comes in at the door.
    fn look_at(&mut self, stream: ByteStream, opener: Opener, is_window: impl FnOnce(&Opener) -> Result<Signed, &'static str> + Send + 'static) {
        let (door, number) = (self.door.clone(), self.number());
        let looks = thread::Builder::new().name("whose signature".into()).spawn(move || {
            let (pid, line) = (opener.pid(), opener.line.clone());
            let (ours, name) = match is_window(&opener) {
                Ok(signed) => (Some(signed), format!("the window (process {pid})")),
                Err(why) => (None, format!("process {pid}, whose signature isn't Deckhand's ({why})")),
            };
            let arrival = Arrival { stream, window: ours.map(|_| opener), peer: Peer::Program { line, ours }, name, was_looked_at: Some(number) };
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
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| {
            let outbox = match &mut link.stream {
                Transport::Machine { mailbox, .. } => &mut mailbox.views,
                Transport::Local(_) => &mut link.outbox,
            };
            outbox.view(message, beside.map(|(channel, bytes)| Sending::Stream(channel, bytes)))
        })
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.outbox.send(Sending::Stream(channel, bytes)))
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        self.0.borrow_mut().open(to).map_or(Sent::No, |link| link.frames_mut().frame(frame))
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.0.borrow_mut().open(to).is_some_and(|link| link.frames_mut().flows(beside))
    }
    fn no_views(&mut self, to: LinkId) {
        if let Some(link) = self.0.borrow_mut().open(to) {
            if let Transport::Machine { mailbox, .. } = &mut link.stream {
                mailbox.views.no_views();
            } else {
                link.outbox.no_views();
            }
        }
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        if let Some(link) = self.0.borrow_mut().open(link) {
            link.outbox.ends(last);
            link.is_dropped = true;
        }
    }
}

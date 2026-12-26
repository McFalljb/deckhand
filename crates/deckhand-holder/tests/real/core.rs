//! A core as small as can be: it attaches, keeps what its children say as a real one stores it, and says again what the
//! holder's records show to be missing. **Every piece of output must begin where the last one ended**: so no byte is lost or
//! told twice, in any test that uses this.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_holder_wire::attach::{Attached, Attaching};
use deckhand_holder_wire::frame::{Broken, Frame, measure};
use deckhand_holder_wire::launch::{Kind, Launch};
use deckhand_holder_wire::limits::{DATA_MAX, HEADER_BYTES, PIECE_MAX, WIRE};
use deckhand_holder_wire::message::{Code, InputResult, Leave, Piece, ToCore, ToHolder, Whom};
use deckhand_holder_wire::record::{ChildRecord, Front, InputState, Process, Supervision};
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_os::framed::{Incoming, Unreadable};
use deckhand_os::{poll, sock};

use crate::rig::{Rig, SOON};

/// What a real core has in its store.
#[derive(Default)]
pub struct Kid {
    pub kind: Option<Kind>,
    pub record: Option<ChildRecord>,
    pub output: Vec<u8>,
    /// Where `output` begins, and what a terminal's holder threw away.
    pub from: u64,
    pub errors: Vec<u8>,
    /// All the input there ever is for it.
    pub input: Vec<u8>,
    pub input_ends: bool,
}

impl Kid {
    pub fn end(&self) -> u64 {
        self.from + self.output.len() as u64
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.output).into_owned()
    }
    pub fn process(&self) -> Process {
        self.record.as_ref().map_or(Process::Starting, |r| r.process.clone())
    }
    pub fn pid(&self) -> i32 {
        self.record.as_ref().and_then(|r| r.program).expect("it runs, or did").pid
    }
    /// How it ended, once all that it wrote is here.
    pub fn exit(&self) -> Option<(Option<i32>, Option<i32>)> {
        match self.process() {
            Process::Ended { code, signal, out_end } if self.kind == Some(Kind::Service) || self.end() >= out_end => Some((code, signal)),
            _ => None,
        }
    }
}

#[derive(Debug)]
#[allow(dead_code, reason = "shown when a test fails")]
pub enum News {
    Refused(Option<ChildKey>, Code, String),
    InputResult(u64, InputResult),
    Front(u64, Front),
    Pong(u64),
    Supervision(Supervision),
    Bye(Option<[u8; 32]>),
}

pub struct Core {
    place: PathBuf,
    pub holder: i32,
    socket: Option<OwnedFd>,
    incoming: Incoming,
    out: Vec<u8>,
    pub lock: Option<OwnedFd>,
    pub attached: Option<Attached>,
    pub kids: BTreeMap<u64, Kid>,
    pub news: Vec<News>,
    /// Doesn't confirm what stdio children write.
    pub silent: bool,
    asks: u64,
}

pub fn key(key: u64) -> ChildKey {
    ChildKey::new(key).unwrap()
}

/// The link has ended.
#[derive(Debug, PartialEq, Eq)]
pub struct Gone;

impl Core {
    pub fn new(rig: &mut Rig) -> Self {
        let mut core = Self::unattached(PathBuf::new(), 0);
        core.attach(rig);
        core
    }
    /// One that will attach there, to the holder with that number.
    pub fn unattached(place: PathBuf, holder: i32) -> Self {
        let incoming = Incoming::new(HEADER_BYTES, HEADER_BYTES + DATA_MAX);
        Self { place, holder, socket: None, incoming, out: vec![], lock: None, attached: None, kids: BTreeMap::new(), news: vec![], silent: false, asks: 0 }
    }
    pub fn attach_there(&mut self) -> Result<(), String> {
        self.attach_to(&self.place.clone(), None)
    }

    /// Attaches, as often as it takes until some holder is there.
    pub fn attach(&mut self, rig: &mut Rig) {
        let start = Instant::now();
        loop {
            if let Some(socket) = rig.socket()
                && self.attach_to(&socket, None).is_ok()
            {
                break;
            }
            assert!(start.elapsed() < SOON, "nobody to attach to\n{}", rig.log());
            std::thread::sleep(Duration::from_millis(5));
        }
        let attached = self.attached.as_ref().unwrap();
        rig.guard(attached.holder.pid);
        for (_, _, record) in &attached.children {
            record.program.filter(|_| record.process == Process::Running).into_iter().for_each(|p| rig.guard(p.pid));
        }
    }

    pub fn attach_to(&mut self, socket: &Path, secret: Option<&[u8; 32]>) -> Result<(), String> {
        self.leave();
        self.socket = Some(sock::connect(socket).map_err(|e| e.to_string())?);
        self.say(&ToHolder::Hello { wire: WIRE, secret });
        let start = Instant::now();
        let mut attaching = Attaching::new(WIRE, Moment(0));
        let attached = loop {
            let mut done = None;
            self.hear(Duration::from_secs(5), |core, said, along| {
                core.lock = along.or(core.lock.take());
                done = Some(attaching.take(said, Moment(0)));
                !matches!(done, Some(Ok(None))) // what comes after the last one isn't its business
            })
            .map_err(|Gone| "closed".to_string())?;
            match done {
                Some(Ok(Some(attached))) => break attached,
                Some(Err(why)) => return Err(format!("{why:?}")),
                _ => {}
            }
            if start.elapsed() > SOON {
                return Err("no answer".into());
            }
        };
        for (key, kind, record) in &attached.children {
            let kid = self.kids.entry(key.get()).or_default();
            (kid.kind, kid.record) = (Some(*kind), Some(record.clone()));
        }
        self.attached = Some(attached);
        for (key, kid) in &self.kids {
            if let Some(record) = &kid.record {
                let input = usize::try_from(record.input.accepted).unwrap();
                if kid.kind != Some(Kind::Service) {
                    ToHolder::Confirm { key: self::key(*key), offset: kid.end() }.put(&mut self.out).unwrap();
                }
                send_input(&mut self.out, *key, kid, input.min(kid.input.len()));
            }
        }
        Ok(())
    }

    /// Without a word, as if it had died.
    pub fn leave(&mut self) {
        (self.socket, self.attached, self.out) = (None, None, vec![]);
        self.incoming = Incoming::new(HEADER_BYTES, HEADER_BYTES + DATA_MAX);
    }

    /// Goes out at once, as far as there is room. That the link has ended is heard at the next turn.
    pub fn say(&mut self, words: &ToHolder<'_>) {
        words.put(&mut self.out).unwrap();
        let _ = self.flush();
    }

    /// Hears what comes until `take` has had enough, or nothing more is there. Waits for the first.
    fn hear(&mut self, most: Duration, mut take: impl FnMut(&mut Self, ToCore<'_>, Option<OwnedFd>) -> bool) -> Result<(), Gone> {
        self.flush()?;
        let mut wait = most;
        loop {
            let socket = self.socket.as_ref().ok_or(Gone)?;
            let want = [poll::Want { name: (), fd: socket.as_fd(), read: true, write: !self.out.is_empty() }];
            if poll::wait(&want, Some(wait)).unwrap().is_empty() {
                return Ok(());
            }
            self.flush()?;
            wait = Duration::ZERO;
            loop {
                let got = match sock::receive(self.socket.as_ref().ok_or(Gone)?, self.incoming.room()) {
                    Ok(got) if got.bytes == 0 => return self.gone(),
                    Ok(got) => got,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    Err(_) => return self.gone(),
                };
                self.incoming.came(got.bytes, got.fds).unwrap();
                let mut incoming = std::mem::replace(&mut self.incoming, Incoming::new(HEADER_BYTES, HEADER_BYTES + DATA_MAX));
                let message = incoming.next(|header| measure(header).map_err(|Broken| Unreadable::TooLong)).unwrap();
                let enough = message.is_some_and(|message| {
                    let frame = Frame::parse(message.bytes, message.descriptor.is_some()).unwrap();
                    take(self, ToCore::read(&frame).unwrap(), message.descriptor)
                });
                self.incoming = incoming;
                if enough {
                    return Ok(());
                }
            }
        }
    }
    fn gone(&mut self) -> Result<(), Gone> {
        (self.socket, self.attached) = (None, None);
        Err(Gone)
    }
    fn flush(&mut self) -> Result<(), Gone> {
        while !self.out.is_empty() {
            match sock::send(self.socket.as_ref().ok_or(Gone)?, &self.out, &[]) {
                Ok(count) => drop(self.out.drain(..count)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return Ok(()),
                // what it said before it went is still there to be read
                Err(_) => self.out.clear(),
            }
        }
        Ok(())
    }

    /// Hears for so long at most, and does what a core does with it.
    pub fn turn(&mut self, most: Duration) -> Result<(), Gone> {
        let mut confirm = vec![];
        let heard = self.hear(most, |core, said, _| {
            confirm.extend(core.take(said));
            false
        });
        for key in confirm {
            let offset = self.kids[&key].end();
            self.say(&ToHolder::Confirm { key: self::key(key), offset });
        }
        heard.and_then(|()| self.flush())
    }
    /// The child whose output has to be confirmed, if any.
    fn take(&mut self, said: ToCore<'_>) -> Option<u64> {
        match said {
            ToCore::Child { key, kind, record } => {
                let kid = self.kids.entry(key.get()).or_default();
                (kid.kind, kid.record) = (Some(kind), Some(record));
            }
            ToCore::Output { key, piece: Piece { offset, bytes } } => {
                let kid = self.kids.get_mut(&key.get()).expect("output of a child it knows");
                if kid.kind == Some(Kind::Terminal) && offset > kid.end() {
                    (kid.output, kid.from) = (vec![], offset);
                }
                assert_eq!(offset, kid.end(), "child {}: a byte is lost or told twice", key.get());
                kid.output.extend(bytes);
                return (kid.kind == Some(Kind::Stdio) && !self.silent).then_some(key.get());
            }
            ToCore::Errors { key, piece } => self.kids.get_mut(&key.get()).unwrap().errors.extend(piece.bytes),
            ToCore::Refused { key, code, text, .. } => self.news.push(News::Refused(key, code, text.into())),
            ToCore::InputResult { ask, result, .. } => self.news.push(News::InputResult(ask, result)),
            ToCore::FrontIs { ask, front, .. } => self.news.push(News::Front(ask, front)),
            ToCore::Pong { ask } => self.news.push(News::Pong(ask)),
            ToCore::Supervision(record) => self.news.push(News::Supervision(record)),
            ToCore::Bye { secret } => self.news.push(News::Bye(secret.copied())),
            _ => panic!("out of its turn: {said:?}"),
        }
        None
    }

    /// Goes on until that is so. The link must hold.
    pub fn until(&mut self, what: &str, mut is_so: impl FnMut(&mut Self) -> bool) {
        let start = Instant::now();
        while !is_so(self) {
            let heard = self.turn(Duration::from_millis(20));
            assert_eq!(heard, Ok(()), "the holder closed the link before: {what}. {:?}", self.news);
            assert!(start.elapsed() < SOON, "never: {what}. {:?} {:?}", self.news, self.kids.iter().map(|(k, kid)| (k, &kid.record, tail(&kid.output))).collect::<Vec<_>>());
        }
    }
    /// The next answer of the kind that is looked for.
    pub fn answer<T>(&mut self, what: &str, find: impl Fn(&News) -> Option<T>) -> T {
        let mut found = None;
        self.until(what, |core| {
            found = core.news.iter().position(|news| find(news).is_some()).map(|at| find(&core.news.remove(at)).unwrap());
            found.is_some()
        });
        found.unwrap()
    }

    // ---- what a core asks for

    pub fn keep_lock(&mut self, lock: &OwnedFd) {
        self.until("nothing waits before it", |core| core.out.is_empty());
        let mut frame = vec![];
        ToHolder::KeepLock.put(&mut frame).unwrap();
        assert_eq!(sock::send(self.socket.as_ref().unwrap(), &frame, &[lock.as_fd()]).unwrap(), frame.len());
    }

    pub fn start(&mut self, rig: &mut Rig, key: u64, mut launch: Launch) -> i32 {
        if launch.argv[0] == "/bin/sh" {
            launch.argv.push(rig.text("sh")); // (what it calls itself: the guard goes by the place's name)
        }
        self.spawn(key, launch);
        self.until("it runs", |core| !matches!(core.kids[&key].process(), Process::Starting));
        let kid = &self.kids[&key];
        assert!(matches!(kid.process(), Process::Running | Process::Ended { .. }), "{:?}", kid.record);
        rig.guard(kid.pid());
        kid.pid()
    }
    pub fn spawn(&mut self, key: u64, launch: Launch) {
        self.kids.insert(key, Kid { kind: Some(launch.kind()), ..Default::default() });
        self.say(&ToHolder::Spawn { key: self::key(key), launch });
    }
    pub fn input(&mut self, key: u64, bytes: &[u8]) {
        let kid = self.kids.get_mut(&key).unwrap();
        let from = kid.input.len();
        kid.input.extend(bytes);
        send_input(&mut self.out, key, kid, from);
        let _ = self.flush();
    }
    pub fn close_input(&mut self, key: u64) {
        let kid = self.kids.get_mut(&key).unwrap();
        (kid.input_ends, _) = (true, ());
        let offset = kid.input.len() as u64;
        self.say(&ToHolder::CloseInput { key: self::key(key), offset });
    }
    pub fn signal(&mut self, key: u64, signal: i32, whom: Whom) {
        self.say(&ToHolder::Signal { key: self::key(key), signal: signal as u8, whom });
    }
    pub fn release(&mut self, key: u64) {
        self.kids.remove(&key);
        self.say(&ToHolder::Release { key: self::key(key) });
    }
    pub fn front(&mut self, key: u64) -> Front {
        self.asks += 1;
        let ask = self.asks;
        self.say(&ToHolder::Front { key: self::key(key), ask });
        self.answer("what is in front", |news| if let News::Front(a, front) = news { (*a == ask).then_some(*front) } else { None })
    }
    /// Everything that was said before is done.
    pub fn ping(&mut self) {
        self.asks += 1;
        let ask = self.asks;
        self.say(&ToHolder::Ping { ask });
        self.answer("an answer", |news| matches!(news, News::Pong(a) if *a == ask).then_some(()));
    }
    pub fn refusal(&mut self) -> (Code, String) {
        self.answer("a refusal", |news| if let News::Refused(_, code, text) = news { Some((*code, text.clone())) } else { None })
    }
    /// Says goodbye, and hears the last word.
    pub fn goodbye(&mut self, leave: Leave) -> Option<[u8; 32]> {
        self.say(&ToHolder::Goodbye(leave));
        let secret = self.answer("its last word", |news| if let News::Bye(secret) = news { Some(*secret) } else { None });
        self.leave();
        secret
    }
    /// Asks for it, and hears until the link ends (`None`) or it is refused.
    pub fn upgrade(&mut self, program: &Path) -> Option<(Code, String)> {
        self.say(&ToHolder::Upgrade { wire: WIRE, program: program.to_str().unwrap() });
        let start = Instant::now();
        while self.turn(Duration::from_millis(20)).is_ok() {
            if let Some(at) = self.news.iter().position(|news| matches!(news, News::Refused(None, ..))) {
                let News::Refused(_, code, text) = self.news.remove(at) else { unreachable!() };
                return Some((code, text));
            }
            assert!(start.elapsed() < 2 * SOON, "neither happened nor refused");
        }
        None
    }

    pub fn until_text(&mut self, key: u64, text: &str) {
        self.until(text, |core| core.kids[&key].text().contains(text));
    }
    pub fn until_exit(&mut self, key: u64) -> (Option<i32>, Option<i32>) {
        self.until("it has ended", |core| core.kids[&key].exit().is_some());
        self.kids[&key].exit().unwrap()
    }
}

fn send_input(out: &mut Vec<u8>, key: u64, kid: &Kid, from: usize) {
    if kid.record.as_ref().is_some_and(|r| r.input.state != InputState::Open) {
        return;
    }
    for (i, bytes) in kid.input[from..].chunks(PIECE_MAX).enumerate() {
        ToHolder::Input { key: self::key(key), piece: Piece { offset: (from + i * PIECE_MAX) as u64, bytes } }.put(out).unwrap();
    }
    if kid.input_ends {
        ToHolder::CloseInput { key: self::key(key), offset: kid.input.len() as u64 }.put(out).unwrap();
    }
}

fn tail(bytes: &[u8]) -> String {
    String::from_utf8_lossy(&bytes[bytes.len().saturating_sub(200)..]).into_owned()
}

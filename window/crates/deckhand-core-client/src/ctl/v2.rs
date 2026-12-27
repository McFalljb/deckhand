//! `deckhand --ctl [--wait MS] JSON…`: a small client of the core, for scripts and tests. It sends each argument in its order,
//! waits until that is over, and prints each message that comes meanwhile on a line of its own, just as it came.
//!
//! An argument is a command (`{"type":"tab.close",…}`), or a whole message of a client's (`{"type":"events.subscribe"}`), which is
//! sent as it is. A whole `command` has an id of its sender's own, which says the run that this one then is (`ClientRun`). So all
//! commands beside it need an id of that run, too. What comes on a stream, like the text of a document, isn't printed.
//!
//! It is whoever the token in its environment was made for, never the window: that would end the link of the user's own.

use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{ErrorKind, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_os::places::{self, CORE_SOCKET};
use deckhand_os::poll::{self, Want};
use deckhand_os::sock;
use deckhand_protocol::frame::Frame;
use deckhand_protocol::hello::{Client, ClientRun, Hello, ProgramHello, Welcome, write_hello};
use deckhand_protocol::id::{ClientId, RequestId};
use deckhand_protocol::limits::FRAME_BYTES_MAX;
use deckhand_protocol::message::{ClientMessage, CoreMessage, Final, FromCore, Said, read_core};
use deckhand_protocol::number::Count;
use deckhand_protocol::text::Secret;
use deckhand_protocol::version::PROTOCOL;
use deckhand_trust::{Decision, Peer, core_peer_check, peer_read, peer_still};
use serde_json::Value;

use crate::env::Env;
use crate::gate::Checked;
use crate::programs::Programs;

const WELCOME: Duration = Duration::from_secs(5);
const ANSWER: Duration = Duration::from_secs(60);
/// While so many others wait to be let in.
const LET_IN_PAUSE: Duration = Duration::from_millis(10);
/// macOS says of a core that so many wait for that nobody listens there. So it is asked again so many times.
const REFUSED_TRIES: u32 = 5;
const PIECE: usize = 64 << 10;

/// `deckhand --ctl ARGS…` for this process. Its exit code: 0; 1 if something failed or was refused; 2 if it was called wrongly, and
/// then nothing was sent. `at`: this user's own core, which is started if it doesn't run. Another one never is.
/// `programs`: `None` if this app brings no core along.
pub fn run_v2(args: &[String], env: &Env, at: &Checked, programs: Option<&Programs>) -> i32 {
    let mut start = || start(programs.ok_or("this app brings no core along")?, at, &mut |note| eprintln!("deckhand --ctl: {note}"));
    let own = places::run_v2(at.run()).join(CORE_SOCKET);
    let ctl = Ctl { own, dial: &mut |path| sock::connect(path), start: &mut start, check: core_peer_check, welcome: WELCOME, answer: ANSWER };
    ctl.run(args, env, &mut std::io::stdout(), &mut std::io::stderr())
}

/// What the first says counts also if the second fails.
fn start(programs: &Programs, at: &Checked, note: &mut dyn FnMut(&str)) -> Result<(), String> {
    programs.install(at)?.notes.lines().for_each(&mut *note);
    programs.launch(at)?.notes.lines().for_each(note);
    Ok(())
}

struct Ctl<'a> {
    /// This user's own core.
    own: PathBuf,
    dial: &'a mut dyn FnMut(&Path) -> std::io::Result<OwnedFd>,
    /// Returns once that answers.
    start: &'a mut dyn FnMut() -> Result<(), String>,
    /// Who is at the other end. Before that is known nothing is sent.
    check: fn(RawFd) -> Result<Peer, String>,
    welcome: Duration,
    /// So long each answer is waited for.
    answer: Duration,
}

/// Why nothing more comes.
enum Ends {
    /// The core hung up, and said nothing of why.
    Closed,
    Why(String),
}
impl<T: std::fmt::Display> From<T> for Ends {
    fn from(why: T) -> Self {
        Self::Why(why.to_string())
    }
}
impl Ends {
    fn text(self) -> String {
        if let Self::Why(why) = self { why } else { "Deckhand closed the connection".into() }
    }
}

impl Ctl<'_> {
    fn run(self, args: &[String], env: &Env, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
        let mut says = |why: &str| drop(writeln!(err, "deckhand --ctl: {why}"));
        let (wait, asks) = match read(args) {
            Ok(read) => read,
            Err(why) => {
                says(&why);
                return 2;
            }
        };
        let run = match run_of(&asks) {
            Ok(run) => run,
            Err(why) => {
                says(&why);
                return 1;
            }
        };
        let [token, socket] = [env.get("DECKHAND_TOKEN"), env.get("DECKHAND_SOCKET")].map(|said| said.filter(|value| !value.is_empty()));
        let Some(token) = token else {
            says("DECKHAND_TOKEN must be set (Settings › Copy a control token gives it, and DECKHAND_SOCKET)");
            return 2;
        };
        let socket = socket.map_or_else(|| self.own.clone(), PathBuf::from);
        let answer = self.answer;
        let mut talk = match self.open(&socket, Secret::new(token), run, out) {
            Ok(talk) => talk,
            Err(why) => {
                says(&why.text());
                return 1;
            }
        };
        let mut code = 0;
        for (n, ask) in (1..).zip(asks) {
            match talk.ask(n, &ask, answer) {
                Ok(true) => {}
                Ok(false) => code = 1,
                Err(why) => {
                    says(&why.text());
                    return 1;
                }
            }
        }
        // (a core that ends while somebody only listens has refused nothing)
        if let Err(Ends::Why(why)) = talk.listen(Instant::now() + wait) {
            says(&why);
            return 1;
        }
        code
    }

    /// Nothing is sent before the check, and what comes with the welcome isn't lost.
    fn open<'o>(mut self, path: &Path, token: Secret, run: ClientId, out: &'o mut dyn Write) -> Result<Talk<'o>, Ends> {
        let socket = match self.connect(path) {
            Err(e) if matches!(e.kind(), ErrorKind::NotFound | ErrorKind::ConnectionRefused) && is_same(path, &self.own) => {
                (self.start)().map_err(|why| format!("cannot start Deckhand's core: {why}"))?;
                self.connect(path).map_err(|e| format!("Deckhand's core was started, and doesn't answer at {}: {e}", path.display()))?
            }
            socket => socket.map_err(|e| format!("cannot connect to {}: {e}", path.display()))?,
        };
        let peer = (self.check)(socket.as_raw_fd())?;
        let mut talk = Talk { socket, peer, came: vec![], run, welcome: None, out };
        let run = ClientRun { id: run, received: Count::default() };
        let hello = Hello { protocol: PROTOCOL, client: Client::Program(ProgramHello { token }), version: None, run: Some(run) };
        let until = Instant::now() + self.welcome;
        talk.send(&write_hello(&hello), until)?;
        match talk.next(until)?.ok_or("no welcome from Deckhand in time")?.1 {
            FromCore::Message(CoreMessage::Welcome(welcome)) if (PROTOCOL.accepts..=PROTOCOL.speaks).contains(&welcome.protocol) => talk.welcome = Some(welcome),
            FromCore::Message(CoreMessage::Refused(it)) => return Err(it.refusal.message().into()),
            _ => return Err("Deckhand sent something else than its welcome".into()),
        }
        Ok(talk)
    }

    fn connect(&mut self, path: &Path) -> std::io::Result<UnixStream> {
        let (until, mut refused) = (Instant::now() + self.welcome, 0);
        loop {
            match (self.dial)(path) {
                Err(e) if e.kind() == ErrorKind::WouldBlock && Instant::now() < until => {}
                Err(e) if e.kind() == ErrorKind::ConnectionRefused && refused < REFUSED_TRIES => refused += 1,
                socket => return socket.map(UnixStream::from),
            }
            std::thread::sleep(LET_IN_PAUSE);
        }
    }
}

/// How long to listen at the end, and what to send: read before anything is started or sent.
fn read(args: &[String]) -> Result<(Duration, Vec<Ask>), String> {
    let (wait, args) = match args {
        [flag, wait, rest @ ..] if flag == "--wait" => (wait.parse::<u32>().map_err(|_| format!("--wait takes milliseconds, not {wait}"))?, rest),
        args => (0, args),
    };
    let asks = args.iter().map(|text| {
        let Ok(Value::Object(fields)) = serde_json::from_str(text) else { return Err(format!("not a JSON object: {text}")) };
        let word = |name| fields.get(name).and_then(Value::as_str);
        let is_message = word("type").is_some_and(|kind| ClientMessage::KINDS.contains(&kind));
        Ok(match word("type") {
            Some("command" | "agent_command") => Ask::Request(text.clone(), word("id").and_then(|id| id.parse().ok())),
            _ if is_message => Ask::Message(text.clone()),
            _ => Ask::Command(text.clone()),
        })
    });
    Ok((Duration::from_millis(wait.into()), asks.collect::<Result<_, _>>()?))
}
enum Ask {
    Command(String),
    /// A whole message with a command in it. `None`: its id is missing or none, and nobody could be answered.
    Request(String, Option<RequestId>),
    /// One that has no answer.
    Message(String),
}
/// A core ends the link at a request of another run. And a run that its caller names can have sent commands before: one of ours with
/// the next number could get the answer of an old one, and never be done.
fn run_of(asks: &[Ask]) -> Result<ClientId, String> {
    let mut named = None;
    for (n, ask) in (1..).zip(asks) {
        let Ask::Request(_, id) = ask else { continue };
        let id = id.ok_or_else(|| format!("argument {n} needs an id: req_, the store's epoch, _, 16 digits 0-9 a-f for the run, _ and a number"))?;
        if *named.get_or_insert(id.client) != id.client {
            return Err(format!("argument {n} is of another run than the one before it"));
        }
    }
    if named.is_some() && asks.iter().any(|ask| matches!(ask, Ask::Command(_))) {
        return Err("beside a command with an id each needs one".into());
    }
    // (the keys of a hasher are random, and those of the next one are others)
    Ok(ClientId(named.unwrap_or_else(|| RandomState::new().build_hasher().finish())))
}
/// The core gives its programs the whole path of its socket, and ours can lead there through a link.
fn is_same(path: &Path, own: &Path) -> bool {
    let folder = |path: &Path| path.parent().and_then(|folder| folder.canonicalize().ok());
    path == own || path.file_name() == own.file_name() && folder(path).is_some_and(|it| Some(it) == folder(own))
}

struct Talk<'a> {
    socket: UnixStream,
    peer: Peer,
    came: Vec<u8>,
    run: ClientId,
    welcome: Option<Welcome>,
    out: &'a mut dyn Write,
}

impl Talk<'_> {
    /// Whether it was done.
    fn ask(&mut self, n: u64, ask: &Ask, within: Duration) -> Result<bool, Ends> {
        let until = Instant::now() + within;
        let (message, id) = match ask {
            Ask::Request(text, id) => (text.clone(), *id),
            Ask::Message(text) => (text.clone(), None),
            Ask::Command(text) => {
                let epoch = self.welcome.as_ref().expect("it was let in").store_epoch;
                let id = RequestId { epoch, client: self.run.0, seq: n.into() };
                (format!(r#"{{"type":"command","id":"{id}","command":{text}}}"#), Some(id))
            }
        };
        let after = self.welcome.as_ref().and_then(|w| w.again).map_or_default(|a| a.up_to);
        self.send(message.as_bytes(), until)?;
        let Some(id) = id else { return Ok(true) };
        loop {
            let answer = match self.hear(until)?.ok_or_else(|| format!("no answer to argument {n} in time"))? {
                FromCore::Message(CoreMessage::Result(it)) if it.id == id && it.serial > after => match it.result {
                    Said::Final(it) => it.answer,
                    // (its `finished` follows)
                    Said::Pending(_) | Said::NeedsConfirmation(_) => continue,
                },
                FromCore::Message(CoreMessage::Finished(it)) if it.id == id && it.serial > after => it.answer,
                _ => continue,
            };
            return Ok(matches!(answer, Final::Ok(_)));
        }
    }

    fn listen(&mut self, until: Instant) -> Result<(), Ends> {
        while self.hear(until)?.is_some() {}
        Ok(())
    }

    /// The next message, printed. `None`: the time is up. The core's last one is an error.
    fn hear(&mut self, until: Instant) -> Result<Option<FromCore>, Ends> {
        let Some((text, message)) = self.next(until)? else { return Ok(None) };
        let _ = writeln!(self.out, "{text}");
        match message {
            FromCore::Message(CoreMessage::Refused(it)) => Err(it.refusal.message().into()),
            message => Ok(Some(message)),
        }
    }

    fn next(&mut self, until: Instant) -> Result<Option<(String, FromCore)>, Ends> {
        loop {
            // (what is here already counts, also if the time is up)
            while let Some((frame, length)) = Frame::split(&self.came, FRAME_BYTES_MAX).map_err(|_| "Deckhand sent something that isn't a message")? {
                let message = if let Frame::Message(it) = frame { Some((String::from_utf8_lossy(it).into_owned(), read_core(it))) } else { None };
                self.came.drain(..length);
                if let Some((text, message)) = message {
                    return Ok(Some((text, message.map_err(|_| "Deckhand sent a message that can't be read")?)));
                }
            }
            if !self.waits(true, false, until)?.0 {
                return Ok(None);
            }
            self.read()?;
        }
    }

    /// If the core has hung up, what it said last is still heard: `next`.
    fn send(&mut self, message: &[u8], until: Instant) -> Result<(), Ends> {
        let mut bytes = vec![];
        Frame::Message(message).write(&mut bytes);
        let mut rest = &bytes[..];
        while !rest.is_empty() {
            match sock::send(&self.socket, rest, &[]) {
                Ok(sent) => rest = &rest[sent..],
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    // (the core may be waiting for us to read, before it reads itself)
                    let has_room = self.came.len() <= FRAME_BYTES_MAX as usize;
                    match self.waits(has_room, true, until)? {
                        (false, false) => return Err("Deckhand doesn't read what it is sent".into()),
                        (true, _) => self.read()?,
                        _ => {}
                    }
                }
                Err(_) if self.welcome.is_none() => return Ok(()),
                Err(_) => return Err(self.listen(until).err().unwrap_or(Ends::Closed)),
            }
        }
        Ok(())
    }

    /// Whether it can be read, and written. Neither: the time is up, also if there is more: a core that never stops sending keeps
    /// nobody here.
    fn waits(&self, read: bool, write: bool, until: Instant) -> Result<(bool, bool), Ends> {
        loop {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok((false, false));
            }
            let ready = poll::wait(&[Want { name: (), fd: self.socket.as_fd(), read, write }], Some(left))?;
            if let Some(it) = ready.first() {
                return Ok((it.read, it.write));
            }
        }
    }

    /// Takes in what is there, if it is still of whom the check passed.
    fn read(&mut self) -> Result<(), Ends> {
        let mut piece = [0; PIECE];
        match sock::receive(&self.socket, &mut piece) {
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(()),
            // (Linux says "reset" if the core had left something of ours unread)
            Err(e) if e.kind() != ErrorKind::ConnectionReset => Err(e.into()),
            Ok(it) if it.bytes > 0 => {
                match peer_still(self.peer, peer_read(self.socket.as_raw_fd())) {
                    Decision::Allow => {}
                    // (they have hung up, and said it before)
                    Decision::NoPeer if self.socket.peer_addr().is_err() => {}
                    _ => return Err("another program has taken the place of Deckhand's core".into()),
                }
                self.came.extend_from_slice(&piece[..it.bytes]);
                Ok(())
            }
            _ => Err(Ends::Closed),
        }
    }
}

#[cfg(test)]
mod tests;

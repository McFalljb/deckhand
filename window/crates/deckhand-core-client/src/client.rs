//! The window's link to its separate core (src/client_core.odin): the dial with its launches, the
//! framed hello and its peer checks, the skew handover at attach, and the reconnect policy after
//! the link ends. What runs on the UI thread (the replica, toasts, the give-up alert) is the
//! caller's; this module only decides and talks.
//!
//! - Dial: core.sock in the runtime dir; a core counts once its window.token is there. None
//!   answers: launch one every CORE_RELAUNCH_EVERY and try again, for up to CORE_START_WAIT (15 s).
//! - Hello: the peer is checked before a byte goes (this user, the core's code), and after every
//!   read. The reply's generation and version go through the skew table.
//! - Skew at attach (never a reconnect): a core that is not this app's is handed over to the
//!   bundled one (installed and made current; core_handover{to}), then the new core is dialled
//!   without launching (the old core starts it, with the holder's secret).
//! - Reconnect: at most RECONNECTS_MAX attempts in RECONNECTS_PER, a doubling backoff, and an
//!   outage the window waits out for RECONNECT_FOR (15 s) before it gives up.

use std::io::Read;
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_wire::frame::JSON_CHANNEL;
use deckhand_wire::hello::{HELLO_REPLY_MAX, HelloError, HelloReply};
use deckhand_wire::msg::out;
use deckhand_wire::skew::{Skew, core_skew_message};
use deckhand_wire::transport::Options;
use deckhand_wire::trust::{self, Decision, Peer};
use deckhand_wire::{CoreMsg, Kind, Transport};

use crate::env::Env;
use crate::login;
use crate::paths::{CORE_SOCK, core_refused_take, window_token_read};

pub const CLIENT_WAIT: Duration = Duration::from_millis(250);
pub const CORE_START_WAIT: Duration = Duration::from_secs(15);
pub const CORE_RELAUNCH_EVERY: Duration = Duration::from_secs(1);
pub const DIAL_POLL: Duration = Duration::from_millis(20);
pub const HELLO_WAIT: Duration = Duration::from_secs(5);
pub const RECONNECTS_MAX: u32 = 6;
pub const RECONNECTS_PER: Duration = Duration::from_secs(60);
pub const RECONNECT_FOR: Duration = CORE_START_WAIT;
pub const RECONNECT_BACKOFF: Duration = Duration::from_millis(250);
pub const RECONNECT_BACKOFF_MAX: Duration = Duration::from_secs(4);
pub const RECONNECT_PAUSE: Duration = Duration::from_secs(5);
pub const HANDOVER_REPLY_WAIT: Duration = Duration::from_secs(15);
pub const CORE_HANDOVER_WAIT: Duration = Duration::from_secs(180);

pub const LOST_NOTE: &str = "Not connected to Deckhand's background core yet. Try again in a moment.";
pub const RECONNECTING_TOAST: &str = "Reconnecting to Deckhand's background core…";
pub const RECONNECTED_TOAST: &str = "Reconnected to Deckhand's background core.";

/// Checks the process on a just-connected core.sock before a byte goes (tests: their own).
pub type PeerCheckFn = fn(RawFd) -> Result<Peer, String>;

/// The link is up: framed, its hello said.
pub struct Link {
    pub transport: Transport,
    pub hello: HelloReply,
    pub skew: Skew,
    pub peer: Peer,
    /// a core from an ended login was stopped for it (the caller says CORE_OTHER_LOGIN_TOAST)
    pub replaced_other_login: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DialError {
    pub why: String,
    /// it waited its whole start wait and no core said its hello (a reconnect's one final failure)
    pub timed_out: bool,
    /// nothing but the time was against it: a core may still come up. `runs`: one does, or this window launched it
    pub slow: bool,
    pub runs: bool,
    /// it was for the successor of a core that was handed over: that is never this window's to launch
    pub handed_over: bool,
    /// a core from before the bundle id flip refused this window: its pid (the user is told which it is)
    pub refused_identity_pid: Option<i32>,
    /// the core is of a newer generation, and it was not said to hand it over
    pub newer_generation: bool,
    /// the core runs in an ended GUI login (#202): its pid and start time (0: not known); no hello
    /// was sent. The dial replaces it.
    pub other_login: Option<(i32, i64)>,
}

impl DialError {
    fn new(why: impl Into<String>) -> DialError {
        DialError { why: why.into(), ..Default::default() }
    }
}

/// Whether the checked peer on core.sock is a core from an ended GUI login (tests: their own).
pub type OtherLoginFn = fn(&Env, &Path, RawFd, Peer) -> bool;

/// login::login_should_replace for the peer on fd, from its audit token.
pub fn core_other_login(env: &Env, run: &Path, fd: RawFd, peer: Peer) -> bool {
    let (_, tok) = trust::peer_read_token(fd);
    login::login_should_replace(env, run, &tok, peer.pid)
}

/// Stops a core by pid and start time (login::login_stop_pid; tests: a stand-in).
pub type StopFn = fn(i32, i64, Duration) -> bool;

/// A core from an ended GUI login (#202) gets its clean stop, by pid and start time. At most one
/// per dial (replaced): another one after it, or one that won't stop, is the dial's reason to fail.
pub fn replace_other_login(pid: i32, start: i64, replaced: &mut bool, stop: StopFn) -> Result<(), String> {
    if *replaced {
        return Err(format!("A Deckhand core from an earlier login (pid {pid}) is running again after it was stopped. Quit it in Activity Monitor (deckhand-core-serve), then open Deckhand again"));
    }
    if start != 0 && !stop(pid, start, login::CORE_OTHER_LOGIN_STOP_WAIT) {
        return Err(format!("A Deckhand core from an earlier login (pid {pid}) could not be stopped. Quit it in Activity Monitor (deckhand-core-serve), then open Deckhand again"));
    }
    *replaced = true; // start 0: it exited as this window connected, gone already
    Ok(())
}

/// The window's half of the framed hello on a stream connected to core.sock: the peer checked
/// (and a core from an ended login refused) before a byte goes.
fn hello(d: &Dial<'_>, mut s: UnixStream, token: &str) -> Result<Link, DialError> {
    use std::io::Write;
    let (app_version, wait) = (d.app_version.as_str(), d.hello_wait);
    let fd = s.as_raw_fd();
    let peer = (d.peer_check)(fd).map_err(DialError::new)?; // before a byte is sent
    if (d.other_login)(&d.env, &d.run, fd, peer) {
        let start = login::proc_start(peer.pid).unwrap_or(0); // while the socket ties the pid to it
        return Err(DialError { other_login: Some((peer.pid, start)), ..DialError::new(format!("the background core (pid {}) runs in a login that has ended", peer.pid)) });
    }
    let closed = || DialError::new("the background core closed the connection");
    s.write_all(out::hello_line(token).as_bytes()).map_err(|_| closed())?;
    let deadline = Instant::now() + wait;
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let nl = loop {
        let left = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()).ok_or_else(|| DialError {
            slow: true,
            runs: true,
            ..DialError::new("the background core did not answer the hello")
        })?;
        s.set_read_timeout(Some(left)).map_err(|_| closed())?;
        let n = match s.read(&mut chunk) {
            Ok(0) => return Err(closed()),
            Ok(n) => n,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
            Err(_) => return Err(closed()),
        };
        let now = trust::peer_read(fd);
        if trust::peer_still(peer, now) != Decision::Allow {
            return Err(DialError::new(format!("the process on core.sock changed ({})", trust::peer_change_text(peer, now))));
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.iter().position(|b| *b == b'\n') {
            break i;
        }
        if buf.len() > HELLO_REPLY_MAX {
            return Err(DialError::new("the background core's hello reply is too long"));
        }
    };
    let reply = HelloReply::parse(&String::from_utf8_lossy(&buf[..nl])).map_err(|e| {
        let pid = matches!(e, HelloError::Refused { identity: true, .. }).then_some(peer.pid);
        DialError { refused_identity_pid: pid, ..DialError::new(e.to_string()) }
    })?;
    s.set_read_timeout(None).map_err(|_| closed())?; // the transport's reads block
    let initial = buf[nl + 1..].to_vec();
    let peer_check = Box::new(move || trust::peer_still(peer, trust::peer_read(fd)) == Decision::Allow);
    let transport = Transport::open(Box::new(s), Options { peer_check: Some(peer_check), initial, ..Default::default() }).map_err(|e| DialError::new(format!("cannot start the core link: {e}")))?;
    let skew = reply.skew(app_version);
    Ok(Link { transport, hello: reply, skew, peer, replaced_other_login: d.replaced_other_login })
}

/// Launches a core (launch::client_core_launch; tests: a stand-in).
pub type LaunchFn<'a> = &'a mut dyn FnMut() -> Result<(), String>;

pub struct Dial<'a> {
    pub run: PathBuf,
    /// this window's release version ("" for a development build)
    pub app_version: String,
    /// None: never launch (a handover's successor is the old core's to start)
    pub launch: Option<LaunchFn<'a>>,
    pub peer_check: PeerCheckFn,
    pub other_login: OtherLoginFn,
    pub stop_other: StopFn,
    /// the environment the other-login check reads (its test hook)
    pub env: Env,
    /// a core from an ended login was replaced (every link after it says so)
    pub replaced_other_login: bool,
    pub start_wait: Duration,
    pub relaunch_every: Duration,
    pub hello_wait: Duration,
}

impl<'a> Dial<'a> {
    pub fn new(run: &Path, app_version: &str, launch: Option<LaunchFn<'a>>) -> Dial<'a> {
        Dial {
            run: run.to_path_buf(),
            app_version: app_version.into(),
            launch,
            peer_check: trust::core_peer_check,
            other_login: core_other_login,
            stop_other: login::login_stop_pid,
            env: Env::process(false),
            replaced_other_login: false,
            start_wait: CORE_START_WAIT,
            relaunch_every: CORE_RELAUNCH_EVERY,
            hello_wait: HELLO_WAIT,
        }
    }

    /// Dials core.sock until a core with a window token answers, launching one every
    /// relaunch_every while none does. A hello that fails is the dial's answer at once.
    pub fn dial(&mut self) -> Result<Link, DialError> {
        let path = self.run.join(CORE_SOCK);
        let mut deadline = Instant::now() + self.start_wait;
        let mut replaced = false; // a core from another login, in this dial (at most one)
        let mut last_launch: Option<Instant> = None;
        let _ = core_refused_take(&self.run); // an earlier core's: not this start's
        let mut refused: Option<String> = None;
        loop {
            if let Ok(s) = UnixStream::connect(&path) {
                if let Some(token) = window_token_read(&self.run) {
                    match hello(self, s, &token) {
                        Err(DialError { other_login: Some((pid, start)), .. }) => {
                            // its connection is closed (s went with hello); stopped, then one
                            // launched from this login, and the dial goes on as usual
                            replace_other_login(pid, start, &mut replaced, self.stop_other).map_err(DialError::new)?;
                            self.replaced_other_login = true;
                            deadline = Instant::now() + self.start_wait; // the stop took up to 20 s of it
                            last_launch = None;
                        }
                        r => return r,
                    }
                } else {
                    drop(s); // not a core's (yet): no window token
                }
            }
            if let Some(launch) = self.launch.as_mut()
                && last_launch.is_none_or(|t| t.elapsed() >= self.relaunch_every)
            {
                last_launch = Some(Instant::now());
                launch().map_err(DialError::new)?;
            }
            // a core that refused to start says why: told only if no core comes up
            if let Some(r) = core_refused_take(&self.run) {
                refused = Some(r);
            }
            if Instant::now() >= deadline {
                let mut why = if self.launch.is_some() { "Deckhand's background core did not start within 15 s" } else { "Deckhand's new background core did not start within 15 s" }.to_string();
                // (each launch after the first is refused while that core is not on core.sock yet: instance_message, src/core/instance.odin)
                let slow = refused.as_ref().is_none_or(|r| r.contains("deckhand-core-serve") && r.contains("holds core.lock"));
                if let Some(r) = refused {
                    why = format!("{why}. It said: {}", r.trim_end_matches('.'));
                }
                return Err(DialError { timed_out: true, slow, runs: self.launch.is_some(), ..DialError::new(why) });
            }
            std::thread::sleep(DIAL_POLL);
        }
    }
}

/// Whether the core the window found is handed over to this app's own, and to what (Ok(None):
/// keep it), or why the window can't start (client_core_handover_to). use_previous: the user's
/// Use previous core holds; bundled: this app's serve binary; self_hook: test mode's
/// DECKHAND_CORE_HANDOVER=self (installs nothing); ask: the newer-generation question (true: Use
/// This App's Core); install: core_install of the bundled binary.
pub fn handover_to(
    skew: Skew,
    use_previous: bool,
    bundled: Option<&Path>,
    self_hook: bool,
    ask: &mut dyn FnMut(&str) -> bool,
    install: &mut dyn FnMut(&Path) -> Result<PathBuf, String>,
) -> Result<Option<&'static str>, String> {
    if self_hook {
        return Ok(Some("self"));
    }
    let msg = core_skew_message(skew);
    let keep_or_fail = || msg.map_or(Ok(None), |m| Err(m.to_string()));
    match skew {
        Skew::Ok => return Ok(None), // a development build never hands over to another of its kind
        Skew::CoreOlder | Skew::CoreBelowMin | Skew::CoreOlderGeneration if use_previous => return keep_or_fail(),
        Skew::CoreNewerGeneration => {
            let m = msg.expect("a newer generation has its message");
            if !ask(&format!("{m}. Update Deckhand, or hand your sessions to this older app's core (they keep running).")) {
                return Err(m.to_string());
            }
        }
        _ => {}
    }
    let Some(bundled) = bundled else { return keep_or_fail() };
    if install(bundled).is_err() {
        return keep_or_fail();
    }
    Ok(Some("current"))
}

/// The core that came after a handover, if this window can work with it.
pub fn successor(link: Link) -> Result<Link, DialError> {
    match core_skew_message(link.skew) {
        Some(why) => Err(DialError { newer_generation: link.skew == Skew::CoreNewerGeneration, ..DialError::new(why) }),
        None => Ok(link),
    }
}

/// core_handover{to} on a link that is up (not subscribed yet), then the wait for the old core
/// to go: its connection ends. Ok: handed over (the link is gone).
pub fn handover(link: &Link, to: &str, reply_wait: Duration, end_wait: Duration) -> Result<(), String> {
    let cmd = format!(r#"{{"type":"core_handover","to":{}}}"#, serde_json::to_string(to).expect("a string encodes"));
    let _ = link.transport.send_json(&out::command("handover", &cmd, false, ""));
    let deadline = Instant::now() + reply_wait;
    let mut answer = None;
    let mut lost = false;
    while answer.is_none() && Instant::now() < deadline {
        match link.transport.recv_timeout(Duration::from_millis(50)) {
            Ok(Some(f)) if f.channel == JSON_CHANNEL && f.kind == Kind::Data as u8 => {
                if let Ok(CoreMsg::Result { id, result, .. }) = CoreMsg::parse(&String::from_utf8_lossy(&f.payload))
                    && id == "handover"
                {
                    answer = Some(result);
                }
            }
            Ok(_) => {}
            Err(_) => {
                lost = true;
                break;
            }
        }
    }
    if !lost {
        match answer {
            Some(r) if r.ok => {}
            Some(r) => return Err(format!("Deckhand's background core could not be updated: {}", r.error)),
            None => return Err("Deckhand's background core could not be updated: it did not answer".into()),
        }
    }
    let deadline = Instant::now() + end_wait;
    while !link.transport.is_closed() && Instant::now() < deadline {
        let _ = link.transport.recv_timeout(Duration::from_millis(100));
    }
    if !link.transport.is_closed() {
        return Err("Deckhand's background core did not finish its handover".into());
    }
    Ok(())
}

/// The attach (client_core_connect, before the subscribe): dial; a core the skew says to hand
/// over goes to `decide`'s target, and the new core is dialled without launching.
pub fn connect(d: &mut Dial<'_>, decide: impl FnOnce(&Link) -> Result<Option<&'static str>, String>, end_wait: Duration) -> Result<Link, DialError> {
    let link = d.dial()?;
    let Some(to) = decide(&link).map_err(DialError::new)? else { return Ok(link) };
    if let Err(why) = handover(&link, to, HANDOVER_REPLY_WAIT, end_wait) {
        if link.skew != Skew::CoreOlder && link.skew != Skew::Ok {
            return Err(DialError::new(why));
        }
        return Ok(link); // it works as it is: stay with it
    }
    drop(link);
    // the successor is the old core's to start: this one redial never launches; the caller's
    // launch stays for later reconnects (a crash)
    let launch = d.launch.take();
    let r = d.dial().and_then(successor);
    d.launch = launch;
    r.map_err(|e| DialError { handed_over: true, ..e })
}

/// At most RECONNECTS_MAX reconnects in any RECONNECTS_PER window that starts at the first one.
pub fn reconnect_allowed(since: &mut Option<Instant>, count: &mut u32, now: Instant) -> bool {
    if since.is_none_or(|s| now.saturating_duration_since(s) >= RECONNECTS_PER) {
        *since = Some(now);
        *count = 0;
    }
    *count += 1;
    *count <= RECONNECTS_MAX
}

/// What one turn of the reconnect policy did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Turn {
    /// backing off: nothing tried
    Wait,
    /// attached again (toast: say RECONNECTED_TOAST, the reconnecting one was up)
    Reconnected { toast: bool },
    /// failed; tried again after a backoff (toast: show RECONNECTING_TOAST now, the first time)
    Retry { why: String, toast: bool },
    /// no core to reconnect to: said once, then the window closes
    GaveUp(String),
}

/// client_core_tick's state for one lost link (the outage's retry state and the minute's budget).
#[derive(Clone, Debug, Default)]
pub struct Reconnect {
    since: Option<Instant>,
    count: u32,
    lost_at: Option<Instant>,
    tick_last: Option<Instant>,
    retry_at: Option<Instant>,
    retry_delay: Duration,
    toasted: bool,
    last_why: String,
    pub gave_up: bool,
}

impl Reconnect {
    /// One turn while the link is lost. attempt: one reconnect (Ok, or why and whether it was
    /// final: no core answered at all).
    pub fn tick(&mut self, now: Instant, attempt: &mut dyn FnMut() -> Result<(), (String, bool)>) -> Turn {
        if self.gave_up {
            return Turn::Wait;
        }
        let entered = Instant::now();
        let out = self.turn(now, attempt);
        self.tick_last = Some(now + entered.elapsed()); // this turn's end, on now's clock
        out
    }

    fn turn(&mut self, now: Instant, attempt: &mut dyn FnMut() -> Result<(), (String, bool)>) -> Turn {
        // no turn for a while (a sleep, a stop): the outage's 15 s start again
        if let (Some(_), Some(last)) = (self.lost_at, self.tick_last)
            && now.saturating_duration_since(last) >= RECONNECT_PAUSE
        {
            self.lost_at = Some(now);
            if self.retry_at.is_some() {
                self.retry_at = Some(now);
            }
        }
        if self.retry_at.is_some_and(|t| t > now) {
            return Turn::Wait;
        }
        let lost_at = *self.lost_at.get_or_insert(now);
        if !reconnect_allowed(&mut self.since, &mut self.count, now) {
            let last = if self.last_why.is_empty() { "the core stopped again" } else { &self.last_why };
            return self.give_up(format!("it tried to reach its background core {RECONNECTS_MAX} times in a minute (the core stopped, or refused or dropped the window), the last time: {last}"));
        }
        let started = Instant::now();
        match attempt() {
            Ok(()) => {
                let toast = self.toasted;
                self.outage_reset();
                Turn::Reconnected { toast }
            }
            Err((why, fin)) => {
                let outage = now.saturating_duration_since(lost_at) + started.elapsed();
                if fin || outage >= RECONNECT_FOR {
                    return self.give_up(why);
                }
                self.last_why = why.clone();
                self.retry_delay = if self.retry_delay.is_zero() { RECONNECT_BACKOFF } else { (self.retry_delay * 2).min(RECONNECT_BACKOFF_MAX) };
                self.retry_at = Some(now + self.retry_delay);
                let toast = !self.toasted;
                self.toasted = true;
                Turn::Retry { why, toast }
            }
        }
    }

    fn give_up(&mut self, why: String) -> Turn {
        self.gave_up = true;
        Turn::GaveUp(why)
    }

    /// The outage's retry state starts over (a reconnect worked, Take Back).
    pub fn outage_reset(&mut self) {
        self.retry_at = None;
        self.lost_at = None;
        self.retry_delay = Duration::ZERO;
        self.toasted = false;
        self.last_why.clear();
    }

    /// Take Back: the minute's budget starts over too.
    pub fn take_back(&mut self) {
        self.since = None;
        self.count = 0;
        self.gave_up = false;
        self.outage_reset();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::net::UnixListener;

    use super::*;
    use crate::paths::{CORE_REFUSED_FILE, WINDOW_TOKEN_FILE};

    fn any_peer(fd: RawFd) -> Result<Peer, String> {
        Ok(trust::peer_read(fd))
    }

    fn never_other(_: &Env, _: &Path, _: RawFd, _: Peer) -> bool {
        false
    }

    fn short_tmp() -> tempfile::TempDir {
        tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap()
    }

    fn write_token(run: &Path) -> String {
        let tok = "0123456789abcdef".repeat(4);
        let p = run.join(WINDOW_TOKEN_FILE);
        std::fs::write(&p, &tok).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        tok
    }

    const READY: &str = r#"{"id":"w","v":1,"result":{"ok":true,"data":{"framed":true,"generation":1,"version":"0.4.0","features":["control_plane_v6"],"core":"c0"}}}"#;

    /// A fake core on run/core.sock: takes the hello, answers `reply`, runs `then`, and keeps its
    /// end open until the window's closes (a peer that is gone fails the window's peer check).
    fn fake_core(run: &Path, reply: &'static str, then: impl FnOnce(&UnixStream) + Send + 'static) -> std::thread::JoinHandle<String> {
        let l = UnixListener::bind(run.join(CORE_SOCK)).unwrap();
        std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let mut w = s.try_clone().unwrap();
            // the reply line and the first frame in one write: the frame must reach the transport
            let mut bytes = format!("{reply}\n").into_bytes();
            deckhand_wire::frame::encode(&mut bytes, JSON_CHANNEL, Kind::Data, br#"{"type":"toast","text":"hi"}"#);
            w.write_all(&bytes).unwrap();
            then(&s);
            let _ = std::io::copy(&mut r, &mut std::io::sink());
            line
        })
    }

    #[test]
    fn dials_says_hello_and_keeps_the_bytes_after_it() {
        let t = short_tmp();
        let tok = write_token(t.path());
        let core = fake_core(t.path(), READY, |_| {});
        let mut d = Dial::new(t.path(), "0.4.0", None);
        d.peer_check = any_peer;
        d.other_login = never_other;
        let link = d.dial().unwrap();
        assert_eq!((link.skew, link.hello.version.as_str()), (Skew::Ok, "0.4.0"));
        let f = link.transport.recv_timeout(Duration::from_secs(60)).unwrap().unwrap();
        assert!(matches!(CoreMsg::parse(std::str::from_utf8(&f.payload).unwrap()).unwrap(), CoreMsg::Toast { .. }));
        drop(link);
        assert_eq!(core.join().unwrap(), out::hello_line(&tok));
    }

    #[test]
    fn hello_refusals_and_a_peer_check_that_fails() {
        let t = short_tmp();
        write_token(t.path());
        let refused = r#"{"result":{"ok":false,"error":"the window's code is not Deckhand's (Wrong_Identity)"}}"#;
        let core = fake_core(t.path(), refused, |_| {});
        let mut d = Dial::new(t.path(), "", None);
        d.peer_check = any_peer;
        d.other_login = never_other;
        let e = d.dial().err().unwrap();
        assert!(e.why.starts_with("the background core refused this window"), "{}", e.why);
        assert_eq!(e.refused_identity_pid, Some(std::process::id() as i32));
        core.join().unwrap();
    }

    fn not_a_byte_was_sent(l: &UnixListener) {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.set_read_timeout(Some(Duration::from_millis(200))); // EINVAL on macOS once the window has closed its end
        let mut b = [0u8; 8];
        assert_eq!(s.read(&mut b).expect("the window is gone"), 0, "not a byte before the check");
    }

    // Every Unix: a peer check that refuses ends the dial before the hello's first byte.
    #[test]
    fn a_refused_peer_gets_no_hello() {
        let t = short_tmp();
        write_token(t.path());
        let l = UnixListener::bind(t.path().join(CORE_SOCK)).unwrap();
        let mut d = Dial::new(t.path(), "", None);
        d.peer_check = |_| Err("the process on core.sock is not Deckhand's core: its code: Wrong_Identity".into());
        d.other_login = never_other;
        let e = d.dial().err().unwrap();
        assert!(e.why.contains("not Deckhand's core") && !e.timed_out, "{}", e.why);
        not_a_byte_was_sent(&l);
    }

    // macOS: the real check refuses this test binary (its code is not Deckhand's core). Linux has
    // no code signing: the same-user check is the whole check there.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_real_check_refuses_code_that_is_not_the_cores() {
        let t = short_tmp();
        write_token(t.path());
        let l = UnixListener::bind(t.path().join(CORE_SOCK)).unwrap();
        let mut d = Dial::new(t.path(), "", None);
        d.other_login = never_other;
        let e = d.dial().err().unwrap();
        assert!(e.why.contains("not Deckhand's core") || e.why.contains("not ours"), "{}", e.why);
        not_a_byte_was_sent(&l);
    }

    static OTHER_LOGIN_LEFT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    static STOPPED: std::sync::Mutex<Vec<(i32, i64)>> = std::sync::Mutex::new(Vec::new());

    fn other_while_left(_: &Env, _: &Path, _: RawFd, _: Peer) -> bool {
        use std::sync::atomic::Ordering;
        OTHER_LOGIN_LEFT.fetch_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1)).is_ok()
    }

    fn record_stop(pid: i32, start: i64, _: Duration) -> bool {
        STOPPED.lock().unwrap().push((pid, start));
        true
    }

    // #202: a core from an ended GUI login is told nothing, stopped by pid and start time, and a
    // core launched from this login answers; a second one in the same dial is its failure.
    #[test]
    fn a_core_from_an_ended_login_is_replaced_before_any_hello() {
        use std::sync::atomic::Ordering;
        let t = short_tmp();
        let tok = write_token(t.path());
        let l = UnixListener::bind(t.path().join(CORE_SOCK)).unwrap();
        let first = std::thread::spawn(move || {
            not_a_byte_was_sent(&l); // the old login's core: no hello
            // the core launched from this login: says its hello
            let (s, _) = l.accept().unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            (&s).write_all(format!("{READY}\n").as_bytes()).unwrap();
            let _ = std::io::copy(&mut r, &mut std::io::sink());
            line
        });
        OTHER_LOGIN_LEFT.store(1, Ordering::SeqCst);
        let mut launches = 0;
        let mut launch = || {
            launches += 1;
            Ok(())
        };
        let mut d = Dial::new(t.path(), "0.4.0", Some(&mut launch));
        d.peer_check = any_peer;
        d.other_login = other_while_left;
        d.stop_other = record_stop;
        let link = d.dial().unwrap();
        assert!(link.replaced_other_login);
        let stopped = STOPPED.lock().unwrap().clone();
        assert_eq!(stopped, vec![(std::process::id() as i32, login::proc_start(std::process::id() as i32).unwrap())], "by pid and start time");
        drop(link);
        drop(d);
        assert_eq!(launches, 1, "one launched from this login");
        assert_eq!(first.join().unwrap(), out::hello_line(&tok));
        // one stopped, and another from an ended login answers in the same dial: the dial fails
        let mut replaced = true;
        assert!(replace_other_login(7, 1, &mut replaced, record_stop).unwrap_err().contains("running again after it was stopped"));
        let mut replaced = false;
        assert!(replace_other_login(7, 1, &mut replaced, |_, _, _| false).unwrap_err().contains("could not be stopped"));
        assert!(replace_other_login(7, 0, &mut replaced, |_, _, _| panic!("start 0: gone already, never signalled")).is_ok() && replaced);
    }

    #[test]
    fn dial_launches_while_no_core_answers_then_times_out() {
        let t = short_tmp();
        let mut launches = 0;
        let mut launch = || {
            launches += 1;
            std::fs::write(t.path().join(CORE_REFUSED_FILE), "another core holds core.lock.").unwrap();
            Ok(())
        };
        let mut d = Dial::new(t.path(), "", Some(&mut launch));
        d.start_wait = Duration::from_secs(1);
        d.relaunch_every = Duration::from_millis(100);
        let e = d.dial().err().unwrap();
        assert!(e.timed_out);
        assert_eq!(e.why, "Deckhand's background core did not start within 15 s. It said: another core holds core.lock");
        drop(d);
        assert!((2..=11).contains(&launches), "again, but not at every look: {launches}");
        // a launch that fails is the dial's answer at once, never timed out
        let mut bad = || Err("Deckhand Core.app (its deckhand-core-serve) is missing from this copy of Deckhand".to_string());
        let e = Dial::new(t.path(), "", Some(&mut bad)).dial().err().unwrap();
        assert!(!e.timed_out && e.why.contains("missing"));
        let mut d = Dial::new(t.path(), "", None);
        d.start_wait = Duration::from_millis(50);
        assert_eq!(d.dial().err().unwrap().why, "Deckhand's new background core did not start within 15 s");
    }

    // What time alone can still help: a core that listens and has no answer yet, and one on its way to its socket.
    #[test]
    fn a_core_that_only_takes_long_is_slow() {
        let t = short_tmp();
        write_token(t.path());
        let silent = UnixListener::bind(t.path().join(CORE_SOCK)).unwrap();
        let mut d = Dial::new(t.path(), "", None);
        d.peer_check = any_peer;
        d.other_login = never_other;
        d.hello_wait = Duration::from_millis(50);
        let e = d.dial().err().unwrap();
        assert!(e.slow && e.runs && !e.timed_out, "{e:?}");
        drop(silent);

        // each launch after the first finds the lock taken, by the core of the first one or by another program
        let locked = |by: &str| format!("Deckhand is already running (or pi-desk is using the same data): process 7 ({by}) holds core.lock. Quit it first.");
        for (said, slow) in [
            (String::new(), true),
            (locked("/D/core/current/Deckhand Core.app/Contents/MacOS/deckhand-core-serve"), true),
            (locked("/Applications/Deckhand.app/Contents/MacOS/Deckhand"), false),
            ("An older Deckhand is running with the same data. Quit it first.".into(), false),
        ] {
            let t = short_tmp();
            let mut launch = || {
                if !said.is_empty() {
                    std::fs::write(t.path().join(CORE_REFUSED_FILE), &said).unwrap();
                }
                Ok(())
            };
            let mut d = Dial::new(t.path(), "", Some(&mut launch));
            d.start_wait = Duration::ZERO; // the launch alone took all of it, and what it says counts all the same
            let e = d.dial().err().unwrap();
            assert_eq!((e.slow, e.runs, e.timed_out), (slow, true, true), "{e:?}");
        }
        let mut d = Dial::new(t.path(), "", None);
        d.start_wait = Duration::from_millis(50);
        let e = d.dial().err().unwrap();
        assert!(e.slow && !e.runs, "whether another starts it is the supervisor's to say: {e:?}");
    }

    #[test]
    fn handover_decisions() {
        let bundled = Path::new("/B/deckhand-core-serve");
        let ok_install = &mut |_: &Path| Ok(PathBuf::from("/installed"));
        let bad_install = &mut |_: &Path| Err("disk full".to_string());
        let no = &mut |_: &str| false;
        let yes = &mut |_: &str| true;
        assert_eq!(handover_to(Skew::Ok, false, Some(bundled), false, no, ok_install), Ok(None));
        assert_eq!(handover_to(Skew::Ok, false, Some(bundled), true, no, ok_install), Ok(Some("self")));
        assert_eq!(handover_to(Skew::CoreOlder, false, Some(bundled), false, no, ok_install), Ok(Some("current")));
        assert_eq!(handover_to(Skew::CoreOlder, true, Some(bundled), false, no, ok_install), Ok(None), "Use previous core holds");
        assert_eq!(handover_to(Skew::CoreBelowMin, true, Some(bundled), false, no, ok_install), Err(core_skew_message(Skew::CoreBelowMin).unwrap().into()));
        assert_eq!(handover_to(Skew::CoreOlder, false, None, false, no, ok_install), Ok(None), "nothing bundled: it works as it is");
        assert_eq!(handover_to(Skew::CoreOlderGeneration, false, None, false, no, ok_install), Err(core_skew_message(Skew::CoreOlderGeneration).unwrap().into()));
        assert_eq!(handover_to(Skew::CoreOlder, false, Some(bundled), false, no, bad_install), Ok(None));
        assert!(handover_to(Skew::CoreBelowMin, false, Some(bundled), false, no, bad_install).is_err());
        assert_eq!(handover_to(Skew::CoreNewerGeneration, false, Some(bundled), false, no, ok_install), Err(core_skew_message(Skew::CoreNewerGeneration).unwrap().into()));
        assert_eq!(handover_to(Skew::CoreNewerGeneration, false, Some(bundled), false, yes, ok_install), Ok(Some("current")));
    }

    /// A core that takes its handover and goes; `comes`: what its successor says, if one is there then.
    fn core_handed_over(run: &Path, comes: Option<&'static str>) -> std::thread::JoinHandle<String> {
        write_token(run);
        let at = run.to_path_buf();
        let older = r#"{"result":{"ok":true,"data":{"framed":true,"generation":1,"version":"0.3.0"}}}"#;
        fake_core(run, older, move |s| {
            // takes core_handover{current}, says ok, starts its successor on a fresh core.sock, goes
            let mut stream = deckhand_wire::Stream::default();
            let mut r = s.try_clone().unwrap();
            let mut b = [0u8; 4096];
            let cmd = loop {
                let n = r.read(&mut b).unwrap();
                stream.feed(&b[..n]);
                if let Ok(f) = stream.next() {
                    break String::from_utf8(f.payload.to_vec()).unwrap();
                }
            };
            assert!(cmd.contains(r#""type":"core_handover","to":"current""#), "{cmd}");
            let mut reply = Vec::new();
            deckhand_wire::frame::encode(&mut reply, JSON_CHANNEL, Kind::Data, br#"{"type":"result","id":"handover","result":{"ok":true}}"#);
            let mut w: &UnixStream = s;
            w.write_all(&reply).unwrap();
            std::fs::remove_file(at.join(CORE_SOCK)).unwrap();
            if let Some(reply) = comes {
                fake_core(&at, reply, |_| {});
            }
            s.shutdown(std::net::Shutdown::Both).unwrap(); // the old core goes
        })
    }

    const OLDER_TO_CURRENT: fn(&Link) -> Result<Option<&'static str>, String> = |l| handover_to(l.skew, false, Some(Path::new("/b")), false, &mut |_| false, &mut |_| Ok(PathBuf::new()));

    #[test]
    fn a_successor_that_is_slow_is_known_as_one() {
        let t = short_tmp();
        let old = core_handed_over(t.path(), None);
        let mut launch = || panic!("the successor is not this window's to launch");
        let mut d = Dial::new(t.path(), "0.4.0", Some(&mut launch));
        (d.peer_check, d.other_login, d.start_wait) = (any_peer, never_other, Duration::from_millis(100));
        let e = connect(&mut d, OLDER_TO_CURRENT, Duration::from_secs(60)).err().unwrap();
        assert!(e.handed_over && e.slow && !e.runs, "{e:?}");
        old.join().unwrap();
    }

    #[test]
    fn connect_hands_an_older_core_over_and_dials_its_successor() {
        let t = short_tmp();
        let old = core_handed_over(t.path(), Some(READY));
        let mut launched = 0;
        let mut launch = || {
            launched += 1;
            Ok(())
        };
        let mut d = Dial::new(t.path(), "0.4.0", Some(&mut launch));
        d.peer_check = any_peer;
        d.other_login = never_other;
        let link = connect(&mut d, OLDER_TO_CURRENT, Duration::from_secs(60)).unwrap();
        assert_eq!(link.hello.version, "0.4.0", "the successor's link");
        old.join().unwrap();
        // the successor redial launched nothing, but the caller's launch stays: a later crash
        // (no core on core.sock) relaunches
        assert!(d.launch.is_some(), "the launch is kept for later reconnects");
        drop(link);
        std::fs::remove_file(t.path().join(CORE_SOCK)).unwrap();
        d.start_wait = Duration::from_millis(100);
        assert!(d.dial().err().unwrap().timed_out);
        drop(d);
        assert_eq!(launched, 1, "only the reconnect after the crash launched");
    }

    // After a handover the old core may have come back in place of its successor: this window cannot work with every one.
    #[test]
    fn a_core_this_window_cannot_work_with_is_no_successor() {
        for (reply, skew) in [
            (READY, Skew::Ok),
            (r#"{"result":{"ok":true,"data":{"framed":true,"generation":1,"version":"0.3.0"}}}"#, Skew::CoreOlder),
            (r#"{"result":{"ok":true,"data":{"framed":true,"generation":0,"version":"0.3.0"}}}"#, Skew::CoreOlderGeneration),
            (r#"{"result":{"ok":true,"data":{"framed":true,"generation":99,"version":"9.0.0"}}}"#, Skew::CoreNewerGeneration),
        ] {
            let t = short_tmp();
            write_token(t.path());
            let core = fake_core(t.path(), reply, |_| {});
            let mut d = Dial::new(t.path(), "0.4.0", None);
            (d.peer_check, d.other_login) = (any_peer, never_other);
            let link = d.dial().unwrap();
            assert_eq!(link.skew, skew);
            let said = successor(link).err().map(|e| (e.why, e.slow, e.newer_generation));
            assert_eq!(said, core_skew_message(skew).map(|why| (why.into(), false, skew == Skew::CoreNewerGeneration)));
            core.join().unwrap();

            // also at the first dial after the handover
            let t = short_tmp();
            let old = core_handed_over(t.path(), Some(reply));
            let mut d = Dial::new(t.path(), "0.4.0", None);
            (d.peer_check, d.other_login) = (any_peer, never_other);
            let said = connect(&mut d, OLDER_TO_CURRENT, Duration::from_secs(60)).map(|_| ()).map_err(|e| (e.why, e.slow, e.handed_over));
            assert_eq!(said, core_skew_message(skew).map_or(Ok(()), |why| Err((why.into(), false, true))));
            old.join().unwrap();
        }
    }

    #[test]
    fn reconnect_budget_and_backoff() {
        let (mut since, mut count) = (None, 0);
        let t0 = Instant::now();
        for _ in 0..RECONNECTS_MAX {
            assert!(reconnect_allowed(&mut since, &mut count, t0));
        }
        assert!(!reconnect_allowed(&mut since, &mut count, t0 + Duration::from_secs(59)));
        assert!(reconnect_allowed(&mut since, &mut count, t0 + RECONNECTS_PER), "a new minute");

        let mut r = Reconnect::default();
        let fail = &mut || Err(("the core stopped".to_string(), false));
        assert_eq!(r.tick(t0, fail), Turn::Retry { why: "the core stopped".into(), toast: true });
        assert_eq!(r.tick(t0 + Duration::from_millis(100), fail), Turn::Wait, "backing off 250 ms");
        assert_eq!(r.tick(t0 + Duration::from_millis(250), fail), Turn::Retry { why: "the core stopped".into(), toast: false });
        assert_eq!(r.tick(t0 + Duration::from_millis(500), fail), Turn::Wait, "then 500 ms");
        assert!(matches!(r.tick(t0 + Duration::from_millis(750), &mut || Ok(())), Turn::Reconnected { toast: true }));
        // an outage past RECONNECT_FOR gives up, once
        let mut r = Reconnect::default();
        let mut at = t0;
        let mut turns = 0;
        let gave = loop {
            turns += 1;
            match r.tick(at, fail) {
                Turn::GaveUp(why) => break why,
                _ => at += Duration::from_secs(4),
            }
        };
        assert_eq!(gave, "the core stopped");
        assert!(turns <= RECONNECTS_MAX as usize);
        assert_eq!(r.tick(at, fail), Turn::Wait);
        // a final failure (no core at all within its 15 s) gives up at once
        let mut r = Reconnect::default();
        assert_eq!(r.tick(t0, &mut || Err(("no core".into(), true))), Turn::GaveUp("no core".into()));
        // more than RECONNECTS_MAX attempts in a minute (each attached, then lost again)
        let mut r = Reconnect::default();
        for i in 0..RECONNECTS_MAX {
            assert!(matches!(r.tick(t0 + Duration::from_secs(i as u64), &mut || Ok(())), Turn::Reconnected { .. }));
        }
        assert!(matches!(r.tick(t0 + Duration::from_secs(7), fail), Turn::GaveUp(w) if w.contains("6 times in a minute")));
        r.take_back();
        assert!(matches!(r.tick(t0 + Duration::from_secs(8), &mut || Ok(())), Turn::Reconnected { toast: false }));
    }

    #[test]
    fn a_pause_restarts_the_outage_clock() {
        let t0 = Instant::now();
        let mut r = Reconnect::default();
        let fail = &mut || Err(("down".to_string(), false));
        assert!(matches!(r.tick(t0, fail), Turn::Retry { .. }));
        assert!(matches!(r.tick(t0 + Duration::from_secs(4), fail), Turn::Retry { .. }));
        // 20 s with no turn (the Mac slept): not an outage's time
        assert!(matches!(r.tick(t0 + Duration::from_secs(24), fail), Turn::Retry { .. }));
    }
}

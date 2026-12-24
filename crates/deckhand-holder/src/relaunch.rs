//! `relaunch`: carries sessions across an update of the macOS app. The app that is updating starts it right after it put
//! the new bundle in place, and then quits. While no app runs, the only thing that lets a new core have the holder at once
//! is the successor's secret, and this program has it meanwhile:
//!
//! 1. It listens on `<run>/v2/successor.sock` and says `ready` on its output.
//! 2. It reads the secret from its input: 64 hex digits and a newline. Without one it still does the next step.
//! 3. It waits until the app has ended, and opens the new one.
//! 4. The new app connects and says its pid in a line, gets the secret in a line, and answers `ok`. **It is checked in every
//!    way there is:** the user, the pid, the file it runs and its whole signature. Whoever fails is closed, and the next one is
//!    heard.
//! 5. It ends, at the latest when the secret is good for nothing any more.
//!
//! The secret is never in an argument, the environment, a file or the log.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use deckhand_holder_wire::limits::SUCCESSOR_WAIT;
use deckhand_holder_wire::secret::{Secret, wipe};
use deckhand_os::process::{self, Ends, Life};
use deckhand_os::{poll, sock};
use deckhand_trust::kernel::{peer_is, peer_read, peer_read_token, peer_still};
use deckhand_trust::secframework::{NotForked, check_peer};
use deckhand_trust::{Decision, WINDOW_IDS, own_uid};
use rustix::process::Pid;

use crate::args::Relaunch;
use crate::world::{Log, prepare, settle};

/// One that connects and then says nothing keeps the next one waiting for so long.
const PEER_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn relaunch(it: &Relaunch<'_>) -> ExitCode {
    settle();
    let old = Pid::from_raw(it.pid).map(|pid| (pid, process::born(pid).unwrap_or(0)));
    let place = prepare(it.run_dir);
    let path = place.as_ref().map(|p| p.join("successor.sock")).unwrap_or_default();
    let listener = place.and_then(|_| {
        let _ = std::fs::remove_file(&path); // one that was killed left it
        sock::listen(&path).map_err(|e| format!("{}: {e}", path.display()))
    });
    let _ = io::stdout().write_all(b"ready\n");
    let mut log = Log::new(&Path::new(it.run_dir).join("v2")); // the output is over by that
    let secret = read_secret(&mut io::stdin().lock());
    let until = Instant::now() + SUCCESSOR_WAIT;
    if let Some((pid, born)) = old {
        wait_for_end(pid, born);
    }
    // Not waited for: it may only end when the new app has started, and that wants its secret before
    let opens = Command::new("/usr/bin/open").arg(it.app).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").stdin(Stdio::null()).spawn();
    if let Err(e) = &opens {
        log.say(format_args!("the new app can't be opened: {e}"));
    }
    let served = match (listener, secret) {
        (Err(e), _) => Err(e),
        (_, None) => Err("the app that updated had no secret for the new one".into()),
        (Ok(listener), Some(secret)) => serve(&listener, &secret, Path::new(it.exe), until, &mut log),
    };
    let _ = std::fs::remove_file(&path);
    log.say(format_args!("{}", served.as_ref().map_or_else(|why| format!("the new app gets no secret, and its core waits for the holder: {why}"), |()| "the new app has the secret".into())));
    if let Ok(mut opens) = opens {
        let _ = opens.wait();
    }
    if served.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// `None`: what is there is no secret, or the app ended without one.
fn read_secret(from: &mut impl Read) -> Option<Secret> {
    let mut line = [0; 65];
    let secret = from.read_exact(&mut line).ok().filter(|()| line[64] == b'\n').and_then(|()| Secret::from_hex(&line[..64]));
    wipe(&mut line);
    secret
}

fn wait_for_end(pid: Pid, born: u64) {
    let mut ends = Ends::new().ok();
    if let Some(e) = &mut ends {
        let _ = e.watch(pid);
    }
    while process::life(pid, born) != Life::Ended {
        const LOOK_EVERY: Duration = Duration::from_millis(200); // also if it can't be watched
        match &ends {
            Some(ends) if poll::wait(&[poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }], Some(LOOK_EVERY)).is_ok_and(|r| r.is_empty()) => {}
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
}

fn serve(listener: &OwnedFd, secret: &Secret, exe: &Path, until: Instant, log: &mut Log) -> Result<(), String> {
    let new = File::open(exe).and_then(|f| f.metadata()).map_err(|e| format!("{}: {e}", exe.display()))?;
    loop {
        ready(listener, false, until).map_err(|_| "it didn't come in time")?;
        let Ok(socket) = sock::accept(listener) else { continue };
        match hand_over(&socket, secret, (new.dev(), new.ino()), until.min(Instant::now() + PEER_WAIT)) {
            Ok(()) => return Ok(()),
            Err(why) => log.say(format_args!("somebody else asked for the new app's secret: {why}")),
        }
    }
}

/// `Err`: it got nothing, or nobody knows whether it did.
fn hand_over(socket: &OwnedFd, secret: &Secret, new: (u64, u64), until: Instant) -> Result<(), String> {
    let system = |what: &'static str| move |e: io::Error| format!("{what}: {e}");
    let (peer, token) = peer_read_token(socket.as_raw_fd());
    let said = read_line(socket, until).map_err(system("it said no pid"))?;
    let pid: i32 = said.parse().map_err(|_| "it said no pid")?;
    let who = peer_is(own_uid(), pid.into(), peer);
    if who != Decision::Allow {
        return Err(format!("process {} says it is {pid}: {}", peer.pid, who.odin_name()));
    }
    if Pid::from_raw(pid).and_then(process::program) != Some(new) {
        return Err(format!("process {pid} doesn't run the new app"));
    }
    let proof = NotForked::proof().ok_or("no signature can be checked here")?;
    let code = check_peer(&proof, &token, WINDOW_IDS).0;
    if code != Decision::Allow {
        return Err(format!("process {pid} isn't signed as the app is: {}", code.odin_name()));
    }
    let still = peer_still(peer, peer_read(socket.as_raw_fd()));
    if still != Decision::Allow {
        return Err(format!("process {pid} is another one now: {}", still.odin_name()));
    }
    let mut line = [b'\n'; 65];
    let mut hex = secret.to_hex();
    line[..64].copy_from_slice(&hex);
    wipe(&mut hex);
    let sent = write_all(socket, &line, until);
    wipe(&mut line);
    sent.map_err(system("it left"))?;
    match read_line(socket, until) {
        Ok(ok) if ok == "ok" => Ok(()),
        _ => Err(format!("process {pid} didn't say that it has it")),
    }
}

fn ready(fd: impl AsFd, write: bool, until: Instant) -> io::Result<()> {
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        if !poll::wait(&[poll::Want { name: (), fd: fd.as_fd(), read: !write, write }], Some(left))?.is_empty() {
            return Ok(());
        }
    }
}

/// A short one, without its end.
fn read_line(socket: &OwnedFd, until: Instant) -> io::Result<String> {
    let mut line = vec![];
    while line.len() < 16 {
        let mut one = [0];
        match sock::receive(socket, &mut one) {
            Ok(got) if got.bytes == 0 => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(_) if one == *b"\n" => return String::from_utf8(line).map_err(|_| ErrorKind::InvalidData.into()),
            Ok(_) => line.push(one[0]),
            Err(e) if e.kind() == ErrorKind::WouldBlock => ready(socket, false, until)?,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Err(ErrorKind::InvalidData.into())
}

fn write_all(socket: &OwnedFd, mut bytes: &[u8], until: Instant) -> io::Result<()> {
    while !bytes.is_empty() {
        match sock::send(socket, bytes, &[]) {
            Ok(count) => bytes = &bytes[count..],
            Err(e) if e.kind() == ErrorKind::WouldBlock => ready(socket, true, until)?,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_secret_is_one() {
        let hex = "00112233445566778899aabbccddeeff".repeat(2);
        assert_eq!(read_secret(&mut format!("{hex}\n").as_bytes()).unwrap().to_hex(), hex.as_bytes());
        for bad in [String::new(), "\n".into(), hex.clone(), format!("{}\n", &hex[2..]), format!("{hex}00\n"), format!("{}\n", hex.to_uppercase())] {
            assert!(read_secret(&mut bad.as_bytes()).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_secret_isnt_kept_for_ever() {
        let folder = tempfile::tempdir().unwrap();
        let listener = sock::listen(&folder.path().join("s")).unwrap();
        let secret = Secret::from_hex("0f".repeat(32).as_bytes()).unwrap();
        let start = Instant::now();
        let served = serve(&listener, &secret, Path::new("/bin/ls"), start + Duration::from_millis(50), &mut Log::new(folder.path()));
        assert_eq!(served, Err("it didn't come in time".into()));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}

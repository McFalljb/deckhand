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
//! 5. It ends. When the secret is good for nothing any more, it and the socket are gone at the latest; if the old app hangs
//!    until then, the new one is opened without it, when that can be.
//!
//! The secret is never in an argument, the environment, a file or the log.

use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::fs::{FileTypeExt, MetadataExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use deckhand_holder_wire::limits::SUCCESSOR_WAIT;
use deckhand_holder_wire::secret::{Secret, wipe};
use deckhand_os::process::{self, Ends, Life};
use deckhand_os::{places, poll, sock};
use deckhand_trust::kernel::{peer_is, peer_read, peer_read_token, peer_still};
use deckhand_trust::secframework::{NotForked, check_peer};
use deckhand_trust::{Decision, WINDOW_IDS, own_uid};
use rustix::process::Pid;

use crate::args::Relaunch;
use crate::world::{Log, settle};

/// One that connects and then says nothing keeps the next one waiting for so long.
const PEER_WAIT: Duration = Duration::from_secs(2);

pub(crate) fn relaunch(it: &Relaunch<'_>) -> ExitCode {
    settle();
    process::let_through(libc::SIGTERM); // it ends this helper, as any program
    let old = Pid::from_raw(it.pid).map(|pid| (pid, process::born(pid).unwrap_or(0)));
    let door = places::prepare_run(Path::new(it.run_dir)).and_then(|place| Door::open(place.join("successor.sock")));
    let _ = io::stdout().write_all(b"ready\n");
    let mut log = Log::new(&Path::new(it.run_dir).join("v2")); // the output is over by that
    let gives = match (door, read_secret(&mut io::stdin().lock())) {
        (Err(e), _) => Err(e),
        (_, None) => Err("the app that updated had no secret for the new one".into()),
        (Ok(door), Some(secret)) => Ok((door, secret)),
    };
    let mut opens = None;
    let open = |log: &mut Log| {
        // Not waited for: it may only end when the new app has started, and that wants its secret before
        match Command::new("/usr/bin/open").arg(it.app).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").stdin(Stdio::null()).spawn() {
            Ok(child) => opens = Some(child),
            Err(e) => log.say(format_args!("the new app can't be opened: {e}")),
        }
    };
    let served = carry(old, gives, Instant::now() + SUCCESSOR_WAIT, open, Path::new(it.exe), &mut log);
    match &served {
        Ok(()) => log.say(format_args!("the new app has the secret")),
        Err(why) => log.say(format_args!("{NO_SECRET}: {why}")),
    }
    if let Some(mut opens) = opens {
        let _ = opens.wait();
    }
    if served.is_ok() { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

const NO_SECRET: &str = "the new app gets no secret, and its core waits for the holder";

/// Waits for the old app's end, opens the new one and gives it the secret. **When the time for that is over, the secret and
/// the socket are gone,** also if the old app still runs; then the new one is opened without them, whenever that can be.
fn carry(old: Option<(Pid, u64)>, gives: Result<(Door, Secret), String>, until: Instant, open: impl FnOnce(&mut Log), exe: &Path, log: &mut Log) -> Result<(), String> {
    let gives = gives.and_then(|gives| if has_ended(old, Some(until)) { Ok(gives) } else { Err("the old app didn't end in time".into()) });
    if gives.is_err() {
        has_ended(old, None);
    }
    open(log);
    let (door, secret) = gives?;
    serve(&door.listener, &secret, exe, until, log)
}

/// Where the new app comes for its secret. Dropping it takes the socket away.
struct Door {
    listener: OwnedFd,
    path: PathBuf,
    /// The socket's file: its device and number.
    file: (u64, u64),
}

impl Door {
    fn open(path: PathBuf) -> Result<Self, String> {
        let at = |e: io::Error| format!("{}: {e}", path.display());
        match path.symlink_metadata() {
            // one that was killed left it
            Ok(it) if it.file_type().is_socket() && u64::from(it.uid()) == u64::from(own_uid()) => std::fs::remove_file(&path).map_err(at)?,
            Ok(_) => return Err(format!("{}: something else is there", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => {}
            Err(e) => return Err(at(e)),
        }
        let listener = sock::listen(&path).map_err(at)?;
        let its = path.symlink_metadata().map_err(at)?;
        Ok(Self { listener, file: (its.dev(), its.ino()), path })
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        if self.path.symlink_metadata().is_ok_and(|it| (it.dev(), it.ino()) == self.file) {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// `None`: what is there is no secret, or the app ended without one.
fn read_secret(from: &mut impl Read) -> Option<Secret> {
    let mut line = [0; 65];
    let secret = from.read_exact(&mut line).ok().filter(|()| line[64] == b'\n').and_then(|()| Secret::from_hex(&line[..64]));
    wipe(&mut line);
    secret
}

/// Waits until it has. `false`: it is `until`, and it still runs.
fn has_ended(old: Option<(Pid, u64)>, until: Option<Instant>) -> bool {
    let Some((pid, born)) = old else { return true };
    let mut ends = Ends::new().ok();
    if let Some(e) = &mut ends {
        let _ = e.watch(pid);
    }
    while process::life(pid, born) != Life::Ended {
        const LOOK_EVERY: Duration = Duration::from_millis(200); // also if it can't be watched
        let left = until.map_or(LOOK_EVERY, |until| until.saturating_duration_since(Instant::now()).min(LOOK_EVERY));
        if left.is_zero() {
            return false;
        }
        match &ends {
            Some(ends) if poll::wait(&[poll::Want { name: (), fd: ends.as_fd(), read: true, write: false }], Some(left)).is_ok_and(|r| r.is_empty()) => {}
            _ => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    true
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
    say_secret(socket, secret, until).map_err(system("it left, or its time was over"))?;
    match read_line(socket, until) {
        Ok(ok) if ok == "ok" => Ok(()),
        _ => Err(format!("process {pid} didn't say that it has it")),
    }
}

/// Checking who asks can take a while, so the time is looked at once more: nothing is said that is good for nothing.
fn say_secret(socket: &OwnedFd, secret: &Secret, until: Instant) -> io::Result<()> {
    if Instant::now() >= until {
        return Err(ErrorKind::TimedOut.into());
    }
    let mut line = [b'\n'; 65];
    let mut hex = secret.to_hex();
    line[..64].copy_from_slice(&hex);
    wipe(&mut hex);
    let sent = write_all(socket, &line, until);
    wipe(&mut line);
    sent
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

    /// A socket's path has to be short on macOS, and the user's own folder for such things can have a long one. And nobody
    /// else may enter it.
    fn folder() -> tempfile::TempDir {
        tempfile::Builder::new().permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap()
    }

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
        let folder = folder();
        let listener = sock::listen(&folder.path().join("s")).unwrap();
        let secret = Secret::from_hex("0f".repeat(32).as_bytes()).unwrap();
        let start = Instant::now();
        let served = serve(&listener, &secret, Path::new("/bin/ls"), start + Duration::from_millis(50), &mut Log::new(folder.path()));
        assert_eq!(served, Err("it didn't come in time".into()));
        assert!(start.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn a_secret_whose_time_is_over_isnt_said() {
        let secret = Secret::from_hex("0f".repeat(32).as_bytes()).unwrap();
        let (ours, theirs) = sock::pair().unwrap();
        say_secret(&ours, &secret, Instant::now()).unwrap_err();
        drop(ours);
        assert_eq!(std::io::Read::read(&mut File::from(theirs), &mut [0; 9]).unwrap(), 0);
    }

    /// The time for the secret is over while the old app still runs.
    #[test]
    fn an_app_that_hangs_doesnt_keep_the_secret_alive() {
        let folder = folder();
        let path = folder.path().join("s");
        let mut old = Command::new("/bin/cat").stdin(Stdio::piped()).spawn().unwrap();
        let (gone, opened) = (std::sync::atomic::AtomicBool::new(false), std::sync::atomic::AtomicBool::new(false));
        let is = |it: &std::sync::atomic::AtomicBool| it.load(std::sync::atomic::Ordering::SeqCst);
        std::thread::scope(|threads| {
            let helper = threads.spawn(|| {
                let pid = Pid::from_child(&old);
                let gives = Door::open(path.clone()).map(|door| (door, Secret::from_hex("0f".repeat(32).as_bytes()).unwrap()));
                let open = |_: &mut Log| opened.store(true, std::sync::atomic::Ordering::SeqCst);
                carry(Some((pid, process::born(pid).unwrap())), gives, Instant::now() + Duration::from_millis(200), open, Path::new("/bin/ls"), &mut Log::new(folder.path()))
            });
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(2) {
                gone.fetch_or(start.elapsed() > Duration::from_millis(100) && !path.exists(), std::sync::atomic::Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(!is(&opened) && !helper.is_finished(), "the old app still runs");
            process::signal(Pid::from_child(&old), libc::SIGKILL).unwrap();
            assert_eq!(helper.join().unwrap(), Err("the old app didn't end in time".into()));
        });
        assert!(is(&gone), "the socket is gone while the old app runs, and the secret with it");
        assert!(is(&opened));
        old.wait().unwrap();
    }
}

//! One SSH process for the probe, copy and key exchange. No terminal, prompts, forwarding or shared master of our own.

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use super::{Failure, Identity, install::Package};
use deckhand_core::machines::{clean_target, validate_target};
use deckhand_os::{fd, poll, process::signal_group, sock};
use deckhand_release::Target;
use rustix::process::Pid;
use serde::{Serialize, de::DeserializeOwned};

const OPTIONS: &[&str] = &[
    "BatchMode=yes",
    "StrictHostKeyChecking=yes",
    "UpdateHostKeys=no",
    "ControlMaster=no",
    "ControlPath=none",
    "Tunnel=no",
    "ControlPersist=no",
    "ForkAfterAuthentication=no",
    "RequestTTY=no",
    "ClearAllForwardings=yes",
    "ForwardAgent=no",
    "ForwardX11=no",
    "PermitLocalCommand=no",
    "ConnectTimeout=15",
    "ServerAliveInterval=15",
    "ServerAliveCountMax=4",
];

/// The login shell gets one constant command. No target, local path or output from the peer is shell text.
/// An existing store with an unreadable identity is *not* an empty machine. A new install is exclusive.
const SCRIPT: &str = r#"set -eu
umask 077
os=$(uname -s)
arch=$(uname -m)
printf "deckhand %s %s\n" "$os" "$arch"
case "$os" in
Linux) data="$HOME/.local/share/deckhand"; run="$HOME/.local/state/deckhand/run"; bin=deckhand-core-serve ;;
Darwin) data="$HOME/Library/Application Support/Deckhand"; run="$data/run"; bin="Deckhand Core.app/Contents/MacOS/deckhand-core-serve" ;;
*) exit 64 ;;
esac
v="$data/v2"
core="$v/core/chosen/current/$bin"
empty() { test ! -e "$v/core.db" && test ! -e "$data/machine.pk8" && test ! -e "$v/machine.public"; }
if empty; then before=null; else before=$(head -c 512 "$v/machine.public"); fi
printf "%s\n" "$before"
if test -x "$core"; then echo installed; else echo missing; fi
IFS=" " read -r what count hash
if test "$what" = copy; then
  mkdir -p "$v"
  dir=$(mktemp -d "$v/.pair.XXXXXXXX")
  trap "rm -rf -- \"\$dir\"" EXIT
  trap "exit 129" HUP INT TERM
  head -c "$count" >"$dir/archive"
  if test "$os" = Darwin; then got=$(shasum -a 256 <"$dir/archive"); else got=$(sha256sum <"$dir/archive"); fi
  test "${got%% *}" = "$hash"
  mkdir "$dir/package"
  tar -xzf "$dir/archive" --strip-components=1 --no-same-owner --no-same-permissions -C "$dir/package"
  core="$dir/package/$bin"
  "$core" check
  read -r go
  test "$go" = install
  test ! -e "$v/core/chosen" || exit 65
  if test "$before" = null; then empty || exit 65; else test "$before" = "$(head -c 512 "$v/machine.public")"; fi
  "$core" install --data "$data" >/dev/null
  core="$v/core/chosen/current/$bin"
  rm -rf -- "$dir"
  trap - EXIT HUP INT TERM
else
  test "$what" = launch
fi
"$core" launch --run "$run" --data "$data" >/dev/null
"$core" pair-hub --run "$run" --data "$data"
"#;

/// Bounds an SSH reply separately from the much larger core archive.
pub(super) const LIMIT: u64 = 16 << 10;

pub(super) fn line(input: &mut impl BufRead) -> Result<Vec<u8>, Failure> {
    let mut bytes = Vec::new();
    input.take(LIMIT + 1).read_until(b'\n', &mut bytes)?;
    if bytes.len() as u64 > LIMIT || bytes.pop() != Some(b'\n') {
        return Err(Failure::Invalid);
    }
    Ok(bytes)
}

pub(super) fn receive<T: DeserializeOwned>(input: &mut impl BufRead) -> Result<T, Failure> {
    serde_json::from_slice(&line(input)?).map_err(|_| Failure::Invalid)
}
pub(super) fn send<T: Serialize>(out: &mut impl Write, value: &T) -> Result<(), Failure> {
    let bytes = serde_json::to_vec(value).map_err(|_| Failure::Invalid)?;
    if bytes.len() as u64 >= LIMIT {
        return Err(Failure::Invalid);
    }
    out.write_all(&bytes)?;
    out.write_all(b"\n")?;
    out.flush()?;
    Ok(())
}

impl From<io::Error> for Failure {
    fn from(_: io::Error) -> Self {
        Self::Offline
    }
}

pub struct Ssh {
    child: Child,
    input: BufReader<Session>,
    errors: OwnedFd,
}

// A peer sending one byte per timeout must not keep an install alive forever.
pub(super) struct Session {
    socket: OwnedFd,
    until: Instant,
    pub(super) stop: Option<Arc<AtomicBool>>,
}
impl Session {
    pub(super) fn new(socket: OwnedFd, seconds: u64) -> Self {
        Self { socket, until: Instant::now() + Duration::from_secs(seconds), stop: None }
    }
    fn ready(&self, read: bool) -> io::Result<()> {
        let until = self.until.min(Instant::now() + Duration::from_secs(30));
        let want = poll::Want { name: (), fd: self.socket.as_fd(), read, write: !read };
        loop {
            if self.stop.as_ref().is_some_and(|stop| stop.load(Ordering::Acquire)) {
                return Err(io::ErrorKind::ConnectionAborted.into());
            }
            let left = until.checked_duration_since(Instant::now()).ok_or(io::ErrorKind::TimedOut)?;
            let wait = if self.stop.is_some() { left.min(Duration::from_millis(50)) } else { left };
            if !poll::wait(&[want], Some(wait))?.is_empty() {
                return Ok(());
            }
        }
    }
}
impl AsFd for Session {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.socket.as_fd()
    }
}
impl Read for Session {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        self.ready(true)?;
        let got = sock::receive(&self.socket, out)?;
        if !got.fds.is_empty() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(got.bytes)
    }
}
impl Write for Session {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        self.ready(false)?;
        sock::send(&self.socket, bytes, &[])
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Ssh {
    fn drop(&mut self) {
        // Give the script a chance to remove its staging directory on EOF, without trusting it to exit.
        let session = self.input.get_mut();
        let _ = rustix::net::shutdown(&session.socket, rustix::net::Shutdown::Write);
        session.until = Instant::now() + Duration::from_millis(100);
        let _ = session.read(&mut [0; 1]);
        // Never wait before signalling: until reaped the leader's number cannot belong to another group.
        if let Some(pid) = Pid::from_raw(self.child.id() as i32) {
            let _ = signal_group(pid, libc::SIGKILL);
        }
        let _ = self.child.wait();
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Probe {
    pub target: Target,
    pub identity: Option<Identity>,
    pub installed: bool,
}

impl Ssh {
    /// `program` is resolved on the user's PATH, never supplied by the target.
    pub fn open(program: &Path, target: &str) -> Result<Self, Failure> {
        let target = validate_target(&clean_target(target)).map_err(|_| Failure::Target)?;
        let (a, b) = sock::pair()?;
        let (errors, err) = sock::pair()?;
        fd::may_wait(&b)?;
        fd::may_wait(&err)?;
        let mut cmd = Command::new(program);
        for option in OPTIONS {
            cmd.args(["-o", option]);
        }
        cmd.args(["--", target.as_str(), &format!("sh -c '{SCRIPT}'")]).process_group(0);
        let child = cmd.stdin(Stdio::from(b.try_clone()?)).stdout(Stdio::from(b)).stderr(Stdio::from(err)).spawn()?;
        Ok(Self { child, input: BufReader::new(Session::new(a, 240)), errors })
    }
    pub(super) fn stop_with(&mut self, stop: Arc<AtomicBool>) {
        self.input.get_mut().stop = Some(stop);
    }
    pub(super) fn stopped(&self) -> bool {
        self.input.get_ref().stop.as_ref().is_some_and(|stop| stop.load(Ordering::Acquire))
    }
    pub fn look(&mut self) -> Result<Probe, Failure> {
        let first = line(&mut self.input).map_err(|_| {
            // Discard all output. Only classify the batch-mode refusal; never copy diagnostic text to a view or a log.
            let mut buf = [0; 4096];
            let n = sock::receive(&self.errors, &mut buf).map_or(0, |got| got.bytes);
            let why = String::from_utf8_lossy(&buf[..n]);
            if ["Host key verification failed", "Permission denied", "Authentication failed", "keyboard-interactive"].iter().any(|s| why.contains(s)) { Failure::Login } else { Failure::Offline }
        })?;
        let target = match first.as_slice() {
            b"deckhand Linux x86_64" => Target::LinuxX86_64,
            b"deckhand Darwin x86_64" => Target::MacosX86_64,
            b"deckhand Darwin arm64" => Target::MacosArm64,
            _ => return Err(Failure::Unsupported),
        };
        let identity = receive(&mut self.input)?;
        let installed = match line(&mut self.input)?.as_slice() {
            b"installed" => true,
            b"missing" => false,
            _ => return Err(Failure::Invalid),
        };
        Ok(Probe { target, identity, installed })
    }
    pub(super) fn copy(&mut self, package: &Package) -> Result<(), Failure> {
        let out = self.input.get_mut();
        writeln!(out, "copy {} {}", package.bytes.len(), package.digest.sha256())?;
        out.write_all(&package.bytes)?;
        #[derive(serde::Deserialize)]
        struct Check {
            version: String,
            target: String,
        }
        let found: Check = receive(&mut self.input)?;
        if found.version != package.version.to_string() || found.target != package.target.to_string() {
            return Err(Failure::Package);
        }
        Ok(())
    }
    pub(super) fn start(&mut self, install: bool) -> Result<Identity, Failure> {
        self.input.get_mut().write_all(if install { b"install\n" } else { b"launch\n" })?;
        receive(&mut self.input)
    }
    pub(super) fn exchange<T: Serialize, U: DeserializeOwned>(&mut self, value: &T) -> Result<U, Failure> {
        send(self.input.get_mut(), value)?;
        receive(&mut self.input)
    }
}

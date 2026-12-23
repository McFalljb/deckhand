//! Runs git: the one place that starts it. Its arguments are a list, never a string for a shell; what it
//! prints is capped; it ends at a timeout, or when nobody waits for it any more, with all it started.
//!
//! There are two ways. A look ([`Git::looks`]) runs as the core's do (`GIT_FLAGS`, src/core/changes_run.odin):
//! with names that are no patterns, without optional locks, the repository's hooks or its file-system monitor, and it fetches nothing. What the
//! user asks for ([`Git::acts`]) is their own command, so it runs as the core runs their commit: with their
//! hooks. It never asks for anything: git's own helpers and the ssh agent have the keys, or it fails.

use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Of a look, unless it says otherwise.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Between SIGTERM, on which git takes its locks away, and SIGKILL (`changes_kill_grace` of the core).
const GRACE: Duration = Duration::from_secs(2);
/// What git said on its way is kept up to this; the end of it says why it failed.
const SAID_MAX: usize = 64 << 10;
/// How often it is asked whether anybody waits still.
const TICK: Duration = Duration::from_millis(50);
/// Once git ended, what it said is here at once. Something it left running may keep the pipe open (ssh's
/// `ControlPersist`): that is not waited for.
const DRAIN: Duration = Duration::from_millis(100);

/// Why git gave no answer.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// What it said as it ended
    Exit(String),
    TimedOut,
    /// Nobody waits for it
    Stopped,
    TooBig,
    NotStarted(String),
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Exit(said) => write!(f, "Git failed: {}", redact(said).lines().last().unwrap_or("it did not say why").trim_start_matches("fatal: ")),
            Self::TimedOut => write!(f, "Git took too long"),
            Self::Stopped => write!(f, "Stopped"),
            Self::TooBig => write!(f, "The file is too large to compare"),
            Self::NotStarted(why) => write!(f, "Git could not be started: {why}"),
        }
    }
}

/// `text` without the user and the password of any address in it.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        let host = after.find(|c: char| c == '/' || c.is_whitespace() || matches!(c, '\'' | '"' | '<' | '>')).unwrap_or(after.len());
        // (a password may have an @ of its own)
        rest = after[..host].rfind('@').map_or(after, |who| &after[who + 1..]);
    }
    out + rest
}

pub fn command() -> Command {
    #[allow(unused_mut)]
    let mut git = Command::new("git");
    // (devbox, which runs the tests, points Apple's git at a developer folder that has none; and no test
    // reads the user's own configuration, or reaches their keys)
    #[cfg(test)]
    git.env_remove("DEVELOPER_DIR").env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
    git
}

/// One run of git.
pub struct Git<'a> {
    git: Command,
    timeout: Duration,
    input: Option<&'a str>,
    stop: &'a dyn Fn() -> bool,
    hears: Option<&'a mut dyn FnMut(&str)>,
}

fn never() -> bool {
    false
}

impl<'a> Git<'a> {
    fn new(folder: &Path, own: &[&str]) -> Self {
        let mut git = command();
        git.args(["-c", "core.fsmonitor=false"]).args(own).arg("-C").arg(folder);
        // the repository is the folder's, whatever this program was started from
        for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY"] {
            git.env_remove(name);
        }
        git.env("LC_ALL", "C").env("GIT_TERMINAL_PROMPT", "0");
        Self { git, timeout: TIMEOUT, input: None, stop: &never, hears: None }
    }

    /// Reads, or writes the index alone.
    pub fn looks(folder: &Path) -> Self {
        let mut this = Self::new(folder, &["--no-optional-locks", "--literal-pathspecs", "-c", "core.hooksPath=/dev/null", "-c", "log.showSignature=false"]);
        // (a clone that has not everything fetches what is asked of it: only the user reaches the network)
        this.git.env("GIT_NO_LAZY_FETCH", "1");
        this
    }

    /// Does what the user pressed. `ssh`: the command git reaches others with ([`ssh_command`]).
    pub fn acts(folder: &Path, ssh: Option<&str>) -> Self {
        // nothing is ever stashed, whatever is configured
        let mut this = Self::new(folder, &["-c", "rebase.autoStash=false", "-c", "merge.autoStash=false", "-c", "core.askPass="]);
        for name in ["GIT_ASKPASS", "SSH_ASKPASS"] {
            this.git.env_remove(name);
        }
        this.git.env("SSH_ASKPASS_REQUIRE", "never").env("GIT_EDITOR", "true").env("GIT_SEQUENCE_EDITOR", "true").env("GIT_MERGE_AUTOEDIT", "no");
        if let Some(ssh) = ssh {
            this.git.env("GIT_SSH_COMMAND", ssh);
        }
        this
    }

    pub fn within(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// `stop` says when nobody waits any more.
    pub fn until(mut self, stop: &'a dyn Fn() -> bool) -> Self {
        self.stop = stop;
        self
    }

    /// `hears` is told what git says on its way, as it says it.
    pub fn telling(mut self, hears: &'a mut dyn FnMut(&str)) -> Self {
        self.hears = Some(hears);
        self
    }

    /// `input` is for it to read.
    pub fn reads(mut self, input: &'a str) -> Self {
        self.input = Some(input);
        self
    }

    /// What it prints: at most `cap` bytes.
    pub fn run<S: AsRef<OsStr>>(self, args: &[S], cap: usize) -> Result<Vec<u8>, Failed> {
        let Self { mut git, timeout, input, stop, mut hears } = self;
        if stop() {
            return Err(Failed::Stopped);
        }
        git.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        // in a group of its own: what it starts ends with it
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut git, 0);
        let mut child = git.spawn().map_err(|why| Failed::NotStarted(why.to_string()))?;
        let until = Instant::now() + timeout;
        let (tell, heard) = mpsc::channel();
        if let Some(mut pipe) = child.stdout.take() {
            let tell = tell.clone();
            std::thread::spawn(move || {
                let mut all = Vec::new();
                let _ = pipe.by_ref().take(cap as u64 + 1).read_to_end(&mut all);
                let _ = tell.send(Heard::Printed(all));
            });
        }
        if let Some(mut pipe) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut some = [0; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut some) {
                    let _ = tell.send(Heard::Said(some[..n].to_vec()));
                }
            });
        }
        if let Some((mut pipe, input)) = child.stdin.take().zip(input.map(str::to_owned)) {
            std::thread::spawn(move || drop(pipe.write_all(input.as_bytes())));
        }
        let (mut printed, mut said) = (None, Vec::new());
        let mut hear = |some: Vec<u8>| {
            if let Some(hears) = &mut hears {
                hears(&String::from_utf8_lossy(&some));
            }
            said.extend(some);
            let over = said.len().saturating_sub(SAID_MAX);
            said.drain(..over);
        };
        while printed.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            let failed = match heard.recv_timeout(left.min(TICK)) {
                Ok(Heard::Said(some)) => {
                    hear(some);
                    None
                }
                Ok(Heard::Printed(all)) if all.len() > cap => Some(Failed::TooBig),
                Ok(Heard::Printed(all)) => {
                    printed = Some(all);
                    None
                }
                Err(_) => None,
            };
            let failed = failed.or_else(|| (printed.is_none() && stop()).then_some(Failed::Stopped)).or_else(|| (printed.is_none() && left.is_zero()).then_some(Failed::TimedOut));
            if let Some(failed) = failed {
                end(&mut child);
                return Err(failed);
            }
        }
        // it printed all: it ends right after, unless a hook of its goes on without printing
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {}
                Err(why) => return Err(Failed::Exit(why.to_string())),
            }
            match heard.recv_timeout(Duration::from_millis(1)) {
                Ok(Heard::Said(some)) => hear(some),
                Err(RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(1)),
                _ => {}
            }
            let failed = if stop() { Some(Failed::Stopped) } else { (Instant::now() > until).then_some(Failed::TimedOut) };
            if let Some(failed) = failed {
                end(&mut child);
                return Err(failed);
            }
        };
        while let Ok(Heard::Said(some)) = heard.recv_timeout(DRAIN) {
            hear(some);
        }
        if status.success() { Ok(printed.unwrap_or_default()) } else { Err(Failed::Exit(String::from_utf8_lossy(&said).trim().to_owned())) }
    }
}

enum Heard {
    /// All of what it prints
    Printed(Vec<u8>),
    /// More of what it says
    Said(Vec<u8>),
}

/// Ends it and all it started: first so that it can take its locks away.
fn end(child: &mut Child) {
    #[cfg(unix)]
    {
        let group = child.id() as libc::pid_t;
        // SAFETY: the group is our child's own, which is not waited for yet: its number is still its.
        unsafe { libc::killpg(group, libc::SIGTERM) };
        let until = Instant::now() + GRACE;
        while Instant::now() < until && has_not_ended(group) {
            std::thread::sleep(Duration::from_millis(5));
        }
        // SAFETY: as above.
        unsafe { libc::killpg(group, libc::SIGKILL) };
    }
    let _ = child.kill();
    let _ = child.wait();
}

/// Whether our child runs still; it is not waited for by this.
#[cfg(unix)]
fn has_not_ended(pid: libc::pid_t) -> bool {
    // SAFETY: a zeroed siginfo_t is a valid out value, and pid is our child.
    unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == 0 && info.si_pid() == 0
    }
}

/// The ssh the repository's user has git use, so that it asks for nothing: a passphrase or a new host's key
/// is a failure to be told of. None: one that is not OpenSSH, which has another way to say it.
pub fn ssh_command(folder: &Path) -> Option<String> {
    let own =
        |key: &str| Git::looks(folder).run(&["config", "--get", key], 1 << 16).ok().and_then(|said| String::from_utf8(said).ok()).map(|said| said.trim().to_owned()).filter(|said| !said.is_empty());
    let some = |value: Result<String, std::env::VarError>| value.ok().filter(|value| !value.is_empty());
    let variant = some(std::env::var("GIT_SSH_VARIANT")).or_else(|| own("ssh.variant"));
    if variant.is_some_and(|variant| !matches!(variant.as_str(), "ssh" | "auto")) {
        return None;
    }
    // (in the order git itself has them)
    let program = |path: String| format!("'{}'", path.replace('\'', r"'\''"));
    let ssh = some(std::env::var("GIT_SSH_COMMAND")).or_else(|| own("core.sshCommand")).or_else(|| some(std::env::var("GIT_SSH")).map(program)).unwrap_or_else(|| "ssh".into());
    Some(format!("{ssh} -o BatchMode=yes"))
}

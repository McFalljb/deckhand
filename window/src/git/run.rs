//! Runs git: the one place that starts it. Its arguments are a list, never a string for a shell; what it
//! prints is capped; it ends at a timeout, or when nobody waits for it any more, with all it started.
//!
//! There are two ways. A look ([`Git::looks`]) runs read-only:
//! with literal pathspecs, without optional locks, the repository's hooks or its file-system monitor,
//! and without fetching missing objects. What the user asks for ([`Git::acts`]) is their own command, so it runs as a commit does: with their
//! hooks. It never asks for anything: git's own helpers and the ssh agent have the keys, or it fails.

use std::ffi::OsStr;
use std::io::{Read, Write as _};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

/// Of a look, unless it says otherwise.
const TIMEOUT: Duration = Duration::from_secs(5);
/// Between SIGTERM, on which git takes its locks away, and SIGKILL.
const GRACE: Duration = Duration::from_secs(2);
/// What git said on its way is kept up to this; the end of it says why it failed.
const SAID_MAX: usize = 64 << 10;
/// One record of [`Git::each`] is no longer.
const RECORD_MAX: usize = 8 << 20;
/// So many pieces of what git prints wait here for whoever takes them; then git waits.
const PIECES: usize = 32;
/// How often it is asked whether anybody waits still.
const TICK: Duration = Duration::from_millis(50);
/// Once git ended, what it said is here at once. Something it left running may keep the pipe open (ssh's
/// `ControlPersist`): that is not waited for.
const DRAIN: Duration = Duration::from_millis(100);

/// Why git gave no answer.
#[derive(Debug, PartialEq)]
pub enum Failed {
    /// What it said as it ended, without a password in it ([`exit`])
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
            Self::Exit(said) => write!(f, "Git failed: {}", said.lines().last().unwrap_or("it did not say why").trim_start_matches("fatal: ")),
            Self::TimedOut => write!(f, "Git took too long"),
            Self::Stopped => write!(f, "Stopped"),
            Self::TooBig => write!(f, "Git has more to say here than can be shown"),
            Self::NotStarted(why) => write!(f, "Git could not be started: {why}"),
        }
    }
}

/// `text` without the user and the password of any address in it. An address whose user part is written
/// against the rules (a password with a `/`, a space) loses more rather than less.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let (before, after) = rest.split_at(at + 3);
        out.push_str(before);
        // (as git reads one: anything may stand before the last @ of this part)
        let part = &after[..after.find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace()).unwrap_or(after.len())];
        let who = match part.rfind('@') {
            None if !is_host(part) => after[..after.find(['\n', '\r']).unwrap_or(after.len())].rfind('@'),
            who => who,
        };
        rest = who.map_or(after, |who| &after[who + 1..]);
    }
    out + rest
}

/// Whether an address can start so: with a host, and a port. If not, it is the start of a name or a password.
fn is_host(part: &str) -> bool {
    let part = part.trim_end_matches(['\'', '"', ',', '.', ')', '>', ']', ':']);
    let (host, port) = part.rsplit_once(':').filter(|_| !part.starts_with('[')).unwrap_or((part, ""));
    port.bytes().all(|c| c.is_ascii_digit()) && (host.contains('.') || host == "localhost" || host.starts_with('['))
}

/// Git ended for the reason it `said`. `cut`: the start of that is not there, and neither is all of its first line.
pub(super) fn exit(said: &[u8], cut: bool) -> Failed {
    let from = if cut { said.iter().position(|c| matches!(c, b'\n' | b'\r')).unwrap_or(said.len()) } else { 0 };
    Failed::Exit(redact(String::from_utf8_lossy(&said[from..]).trim()))
}

/// Git itself. (`/usr/bin/git` of a Mac is a program that looks for it first, each time: that takes longer than
/// git does for most of what a test asks.)
#[cfg(test)]
static GIT: std::sync::LazyLock<std::path::PathBuf> = std::sync::LazyLock::new(|| {
    let out = Command::new("git").arg("--exec-path").env_remove("DEVELOPER_DIR").output().unwrap();
    let git = Path::new(String::from_utf8_lossy(&out.stdout).trim()).join("git");
    if git.is_file() { git } else { "git".into() }
});

pub fn command() -> Command {
    #[cfg(not(test))]
    let git = Command::new("git");
    #[cfg(test)]
    let mut git = Command::new(&*GIT);
    // (devbox, which runs the tests, points Apple's git at a developer folder that has none; and no test
    // reads the user's own configuration, or reaches their keys: its home is a folder that is not there)
    #[cfg(test)]
    {
        let home = std::env::temp_dir().join("deckhand-tests-have-no-home");
        git.env_remove("DEVELOPER_DIR").env("HOME", &home).env("XDG_CONFIG_HOME", &home).env("GIT_CONFIG_GLOBAL", "/dev/null").env("GIT_CONFIG_NOSYSTEM", "1");
    }
    git
}

/// One run of git.
pub struct Git<'a> {
    git: Command,
    timeout: Duration,
    input: Option<&'a str>,
    stop: &'a dyn Fn() -> bool,
    hears: Option<&'a mut dyn FnMut(&str)>,
    /// An exit code that is an answer, too
    also: i32,
}

/// What becomes of what git prints.
enum Prints<'a> {
    /// It is the answer: at most so many bytes.
    Kept(usize),
    /// Nothing, however much it is.
    Dropped,
    /// Its records, each behind [`Git::RECORD`], one after the other; `false`: that was enough.
    Each(&'a mut dyn FnMut(&str) -> bool),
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
        Self { git, timeout: TIMEOUT, input: None, stop: &never, hears: None, also: 0 }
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
        // (what else the user's configuration would add to a command, the command itself says no to: repo.rs)
        let mut this = Self::new(folder, &["-c", "submodule.recurse=false", "-c", "core.askPass="]);
        for name in ["GIT_ASKPASS", "SSH_ASKPASS"] {
            this.git.env_remove(name);
        }
        this.git.env("SSH_ASKPASS_REQUIRE", "never").env("GIT_EDITOR", "true").env("GIT_SEQUENCE_EDITOR", "true").env("GIT_MERGE_AUTOEDIT", "no");
        if let Some(ssh) = ssh {
            this.git.env("GIT_SSH_COMMAND", ssh);
        }
        this
    }

    /// With this setting, whatever is configured.
    pub fn with(mut self, key: &str, value: &str) -> Self {
        self.git.args(["-c", &format!("{key}={value}")]);
        self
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

    /// Git answers with this exit code as well.
    pub fn or(mut self, code: i32) -> Self {
        self.also = code;
        self
    }

    /// Before each record of [`Self::each`]: `%x01` of a format.
    pub const RECORD: u8 = 1;

    /// What it prints: at most `cap` bytes.
    pub fn run<S: AsRef<OsStr>>(self, args: &[S], cap: usize) -> Result<Vec<u8>, Failed> {
        self.start(args, Prints::Kept(cap))
    }

    /// Has it change something: what it prints is nobody's, and no reason to end it.
    pub fn does<S: AsRef<OsStr>>(self, args: &[S]) -> Result<(), Failed> {
        self.start(args, Prints::Dropped).map(drop)
    }

    /// Gives `takes` each record it prints, as it comes, until that has enough.
    pub fn each<S: AsRef<OsStr>>(self, args: &[S], takes: &mut dyn FnMut(&str) -> bool) -> Result<(), Failed> {
        self.start(args, Prints::Each(takes)).map(drop)
    }

    fn start<S: AsRef<OsStr>>(self, args: &[S], mut prints: Prints) -> Result<Vec<u8>, Failed> {
        let Self { mut git, timeout, input, stop, mut hears, also } = self;
        if stop() {
            return Err(Failed::Stopped);
        }
        git.args(args).stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() }).stdout(Stdio::piped()).stderr(Stdio::piped());
        // in a group of its own: what it starts ends with it
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut git, 0);
        let mut child = git.spawn().map_err(|why| Failed::NotStarted(why.to_string()))?;
        let until = Instant::now() + timeout;
        let (tell, heard) = mpsc::sync_channel(PIECES);
        if let Some(mut pipe) = child.stdout.take() {
            let tell = tell.clone();
            let (cap, pieces) = match prints {
                Prints::Kept(cap) => (cap, false),
                Prints::Dropped => (0, false),
                Prints::Each(_) => (0, true),
            };
            std::thread::spawn(move || {
                let mut all = Vec::new();
                if cap > 0 {
                    let _ = pipe.by_ref().take(cap as u64 + 1).read_to_end(&mut all);
                } else {
                    let mut some = vec![0; 64 << 10];
                    while let Ok(n @ 1..) = pipe.read(&mut some) {
                        if pieces && tell.send(Heard::Piece(some[..n].to_vec())).is_err() {
                            return;
                        }
                    }
                }
                let _ = tell.send(Heard::Printed(all));
            });
        }
        if let Some(mut pipe) = child.stderr.take() {
            std::thread::spawn(move || {
                let mut some = [0; 4096];
                while let Ok(n @ 1..) = pipe.read(&mut some) {
                    if tell.send(Heard::Said(some[..n].to_vec())).is_err() {
                        return;
                    }
                }
            });
        }
        if let Some((mut pipe, input)) = child.stdin.take().zip(input.map(str::to_owned)) {
            std::thread::spawn(move || drop(pipe.write_all(input.as_bytes())));
        }
        let (mut printed, mut said, mut cut) = (None, Vec::new(), false);
        let mut record = Vec::new(); // what is not over yet
        let mut hear = |some: Vec<u8>| {
            if let Some(hears) = &mut hears {
                hears(&String::from_utf8_lossy(&some));
            }
            said.extend(some);
            let over = said.len().saturating_sub(SAID_MAX);
            said.drain(..over);
            cut |= over > 0;
        };
        while printed.is_none() {
            let left = until.saturating_duration_since(Instant::now());
            let failed = match heard.recv_timeout(left.min(TICK)) {
                Ok(Heard::Said(some)) => {
                    hear(some);
                    None
                }
                Ok(Heard::Piece(some)) => {
                    let Prints::Each(takes) = &mut prints else { unreachable!("only those have pieces") };
                    record.extend(some);
                    let mut from = 0;
                    while let Some(n) = record.get(from + 1..).and_then(|rest| rest.iter().position(|c| *c == Self::RECORD)) {
                        if !takes(&String::from_utf8_lossy(&record[from + 1..=from + n])) {
                            end(&mut child);
                            return Ok(Vec::new());
                        }
                        from += n + 1;
                    }
                    record.drain(..from);
                    (record.len() > RECORD_MAX).then_some(Failed::TooBig)
                }
                Ok(Heard::Printed(all)) if matches!(prints, Prints::Kept(cap) if all.len() > cap) => Some(Failed::TooBig),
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
        if !status.success() && (also == 0 || status.code() != Some(also)) {
            return Err(exit(&said, cut));
        }
        if let (Prints::Each(takes), Some(last)) = (prints, record.get(1..)) {
            takes(&String::from_utf8_lossy(last));
        }
        Ok(printed.unwrap_or_default())
    }
}

enum Heard {
    /// More of what it prints
    Piece(Vec<u8>),
    /// All of it, or that it was all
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
        let known = libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == 0;
        // (macOS tells of one that is only stopped, too, though it isn't asked)
        known && ![libc::CLD_EXITED, libc::CLD_KILLED, libc::CLD_DUMPED].contains(&info.si_code)
    }
}

/// The ssh the repository's user has git use, so that it asks for nothing: a passphrase or a new host's key
/// is a failure to be told of. None: one that is not OpenSSH, which has another way to say it.
pub fn ssh_command(folder: &Path) -> Option<String> {
    ssh_command_with(folder, std::env::var("GIT_SSH_VARIANT").ok(), std::env::var("GIT_SSH_COMMAND").ok(), std::env::var("GIT_SSH").ok())
}

fn ssh_command_with(folder: &Path, variant: Option<String>, cmd: Option<String>, ssh: Option<String>) -> Option<String> {
    let own =
        |key: &str| Git::looks(folder).run(&["config", "--get", key], 1 << 16).ok().and_then(|said| String::from_utf8(said).ok()).map(|said| said.trim().to_owned()).filter(|said| !said.is_empty());
    let some = |value: Option<String>| value.filter(|value| !value.is_empty());
    let variant = some(variant).or_else(|| own("ssh.variant"));
    if variant.is_some_and(|variant| !matches!(variant.as_str(), "ssh" | "auto")) {
        return None;
    }
    // (in the order git itself has them)
    let program = |path: String| format!("'{}'", path.replace('\'', r"'\''"));
    let ssh = some(cmd).or_else(|| own("core.sshCommand")).or_else(|| some(ssh).map(program)).unwrap_or_else(|| "ssh".into());
    Some(format!("{ssh} -o BatchMode=yes"))
}

#[cfg(test)]
mod env_tests {
    use std::collections::HashMap;

    use super::super::tests::Repo;
    use super::*;

    fn envs_of(cmd: &Command) -> HashMap<String, Option<String>> {
        cmd.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect()
    }

    #[test]
    fn looks_and_acts_shape_gits_environment() {
        let repo = Repo::new();
        let root = repo.path("");
        let looks = Git::looks(&root);
        let looks_envs = envs_of(&looks.git);
        let looks_args: Vec<String> = looks.git.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        for cleared in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY"] {
            assert_eq!(looks_envs.get(cleared), Some(&None), "looks clears {cleared}");
        }
        assert_eq!(looks_envs.get("GIT_NO_LAZY_FETCH"), Some(&Some("1".into())));
        assert_eq!(looks_envs.get("GIT_TERMINAL_PROMPT"), Some(&Some("0".into())));
        assert_eq!(looks_envs.get("GIT_CONFIG_GLOBAL"), Some(&Some("/dev/null".into())));
        assert_eq!(looks_envs.get("GIT_CONFIG_NOSYSTEM"), Some(&Some("1".into())));
        for flag in ["--no-optional-locks", "--literal-pathspecs", "core.hooksPath=/dev/null", "core.fsmonitor=false"] {
            assert!(looks_args.iter().any(|a| a == flag), "looks passes {flag}: {looks_args:?}");
        }

        let acts = Git::acts(&root, Some("my-ssh -o BatchMode=yes"));
        let acts_envs = envs_of(&acts.git);
        for cleared in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_PREFIX", "GIT_OBJECT_DIRECTORY", "GIT_ASKPASS", "SSH_ASKPASS"] {
            assert_eq!(acts_envs.get(cleared), Some(&None), "acts clears {cleared}");
        }
        assert_eq!(acts_envs.get("GIT_EDITOR"), Some(&Some("true".into())));
        assert_eq!(acts_envs.get("GIT_SEQUENCE_EDITOR"), Some(&Some("true".into())));
        assert_eq!(acts_envs.get("GIT_MERGE_AUTOEDIT"), Some(&Some("no".into())));
        assert_eq!(acts_envs.get("GIT_SSH_COMMAND"), Some(&Some("my-ssh -o BatchMode=yes".into())));
        assert_eq!(acts_envs.get("SSH_ASKPASS_REQUIRE"), Some(&Some("never".into())));

        // ssh_command precedence: GIT_SSH_VARIANT, GIT_SSH_COMMAND > core.sshCommand > GIT_SSH
        assert_eq!(ssh_command_with(&root, Some("plink".into()), None, None), None);
        assert_eq!(ssh_command_with(&root, Some("ssh".into()), Some("cmd -x".into()), Some("/bin/ssh".into())).as_deref(), Some("cmd -x -o BatchMode=yes"));
        assert_eq!(ssh_command_with(&root, None, None, Some("/my 'ssh'/bin".into())).as_deref(), Some("'/my '\\''ssh'\\''/bin' -o BatchMode=yes"));
        repo.git(&["config", "core.sshCommand", "cfg-ssh"]);
        assert_eq!(ssh_command_with(&root, None, None, Some("/bin/ssh".into())).as_deref(), Some("cfg-ssh -o BatchMode=yes"));
        assert_eq!(ssh_command_with(&root, Some("auto".into()), Some("env-ssh".into()), None).as_deref(), Some("env-ssh -o BatchMode=yes"));
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// Whatever becomes of the test, it is ended.
    struct Runs(Child);
    impl Drop for Runs {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    #[test]
    fn one_that_is_only_stopped_has_not_ended() {
        let mut cat = Runs(Command::new("/bin/cat").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap());
        let pid = cat.0.id() as libc::pid_t;
        assert!(has_not_ended(pid));
        // SAFETY: it is our child, and not waited for; a zeroed siginfo_t is a valid out value.
        unsafe {
            libc::kill(pid, libc::SIGSTOP);
            let mut info: libc::siginfo_t = std::mem::zeroed();
            assert_eq!(libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WSTOPPED | libc::WNOWAIT), 0);
            assert_eq!(info.si_code, libc::CLD_STOPPED);
        }
        assert!(has_not_ended(pid), "it goes on when somebody lets it");
        // SAFETY: as above.
        unsafe { libc::kill(pid, libc::SIGCONT) };
        drop(cat.0.stdin.take());
        // (its end of the pipe closes as it ends)
        cat.0.stdout.take().unwrap().read_to_end(&mut Vec::new()).unwrap();
        let until = Instant::now() + Duration::from_secs(10);
        while has_not_ended(pid) {
            assert!(Instant::now() < until, "it has ended, and nobody notices");
            std::thread::yield_now();
        }
        assert_eq!(cat.0.wait().unwrap().code(), Some(0), "it still waited to be reaped");
    }
}

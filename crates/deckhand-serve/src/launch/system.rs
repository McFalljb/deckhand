//! What an install and a launch use of the system they run on: the user's account, the names that Deckhand has in the
//! system's lists, and the system's own programs for that. The released program has [`System::here`] and no way to be told
//! anything else. A test makes one of its own, so that it never touches the user's.

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use deckhand_core::engine::HOLDER_NEEDS;
use deckhand_files::program::{Output, RunLimits, run};
use deckhand_holder_wire::limits::PING_EVERY;
use deckhand_os::lock;
use deckhand_os::places::{self, Account};
use deckhand_trust::AuditToken;

use super::login;
use crate::{handover, holder};

/// Neither version may start, stop or overwrite what is the other's, so none of these may begin with one of v1's:
/// `dev.deckhand.core.`, `dev.deckhand.hold.`, `deckhand-core.service`, `deckhand-core-` and `deckhand-holder-`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Names {
    /// What the labels of launchd's jobs begin with.
    pub holder_jobs: &'static str,
    pub core_jobs: &'static str,
    /// What systemd's scopes begin with.
    pub holder_scopes: &'static str,
    pub core_scopes: &'static str,
    /// The core's unit.
    pub unit: &'static str,
}

pub const V2: Names =
    Names { holder_jobs: "dev.deckhand.v2.hold.", core_jobs: "dev.deckhand.v2.core.", holder_scopes: "deckhand-v2-holder-", core_scopes: "deckhand-v2-core-", unit: "deckhand-core-v2.service" };

/// Who starts programs here, and the programs that ask for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Manager {
    Launchd { launchctl: PathBuf },
    Systemd { systemctl: PathBuf, systemd_run: PathBuf, loginctl: PathBuf },
}

#[derive(Clone, Debug)]
pub struct System {
    pub names: Names,
    /// `None`: the system has none for this user, as in a container that runs under any number. Then nothing is guessed: folders
    /// are said by name, and there is no unit.
    pub account: Option<Account>,
    pub manager: Manager,
    /// Whether whoever is at the other end of a socket runs in a login that has ended.
    pub is_left_over: fn(&System, &AuditToken) -> bool,
    /// The longest that a launch may take.
    pub limit: Duration,
    /// What a version that was just chosen has to do to stay.
    pub trial: handover::Limits,
    pub waits: Waits,
}

/// How long is waited, for what. A test has less time.
#[derive(Clone, Copy, Debug)]
pub struct Waits {
    /// A core that begins, for its session holder: [`holder::FIRST`].
    pub holder: Duration,
    /// After a link to the session holder that was of no use, for the next one. After each further one it is twice as long.
    pub link: Duration,
    /// Until the session holder is asked again whether it is there.
    pub ping: Duration,
    /// The end of a core, for the session holder in all. That can stand still for twice two seconds itself, while it starts a core and
    /// while it asks the system who a window is; and on macOS a goodbye counts for nothing that nobody has read when the process is
    /// gone.
    pub goodbye: Duration,
    /// Whoever launches, for a core to give its place to another version. Then they are told what keeps it from that. It is gone in no
    /// time mostly.
    pub in_the_way: Duration,
    /// Until it is tried again to write down that a version works. It works all the same.
    pub written_down: Duration,
    /// A core that begins, for another one that is just ending: [`lock::OTHER_ENDS`].
    pub other: Duration,
    /// Whoever launches, until the system is asked again what became of what it started. The first time it is three fifths of that.
    pub asks: Duration,
    /// Whoever launches, for the system's programs to start something, all of them together: [`super::SYSTEM_WAIT`].
    pub system: Duration,
    /// Somebody who listens and can't be seen, or lets nobody in: so long they are asked again.
    pub knocks: Duration,
    /// A process that is of no use to anybody, to end by itself.
    pub ends: Duration,
    /// The session holder, to end what it lets go of: [`HOLDER_NEEDS`].
    pub lets_go: Duration,
}
pub const WAITS: Waits = Waits {
    holder: holder::FIRST,
    link: Duration::from_secs(1),
    ping: PING_EVERY,
    goodbye: Duration::from_secs(5),
    in_the_way: Duration::from_secs(2),
    written_down: Duration::from_secs(1),
    other: lock::OTHER_ENDS,
    asks: Duration::from_millis(500),
    system: super::SYSTEM_WAIT,
    knocks: Duration::from_secs(2),
    ends: Duration::from_secs(4),
    lets_go: HOLDER_NEEDS,
};

/// What the system's programs may take, each time.
const TOOL_WAIT: Duration = Duration::from_secs(5);
const TOOL_SAYS_MOST: usize = 4 << 20;

impl System {
    pub fn here() -> Self {
        let manager = if cfg!(target_os = "macos") {
            Manager::Launchd { launchctl: "/bin/launchctl".into() }
        } else {
            Manager::Systemd { systemctl: tool("systemctl"), systemd_run: tool("systemd-run"), loginctl: tool("loginctl") }
        };
        Self { names: V2, account: places::account(), manager, is_left_over: login::is_left_over, limit: super::LIMIT, trial: handover::LIMITS, waits: WAITS }
    }

    /// The account's home and its runtime folder, if this is its own data folder. An error: why nothing may be done as if it were.
    pub(crate) fn own(&self, data: &Path) -> Result<(&Path, PathBuf), String> {
        let home = &self.account.as_ref().ok_or("the system has no account for this user")?.home;
        // An explicit install elsewhere must not even probe this user's sockets.
        if places::data_folders(home).iter().any(|folder| folder == data) {
            let own = places::folders(home)?;
            if own.data == data {
                return Ok((home, own.run));
            }
        }
        Err(format!("{} isn't this account's own data folder", data.display()))
    }

    /// All that a program gets which is started to go on by itself: the same whoever starts it, an agent's shell too, and no
    /// more than launchd and systemd give. The core asks the user's shell for the rest.
    pub fn environment(&self) -> Vec<(&'static str, OsString)> {
        let mut all = vec![("PATH", "/usr/bin:/bin:/usr/sbin:/sbin".into())];
        if let Some(Account { home, name, shell }) = &self.account {
            all.extend([("HOME", home.into()), ("USER", name.clone()), ("LOGNAME", name.clone()), ("SHELL", shell.into())]);
        }
        // where the user's own systemd is found
        let runtime = PathBuf::from(format!("/run/user/{}", rustix::process::getuid()));
        if cfg!(target_os = "linux") && runtime.is_dir() {
            all.push(("XDG_RUNTIME_DIR", runtime.into()));
        }
        all
    }

    /// One of the system's programs, to its end. An error: it didn't run, or it failed, and what it said.
    pub fn ask(&self, tool: &Path, arguments: &[&OsStr], until: Instant) -> Result<String, String> {
        self.ask_until(tool, arguments, until, &|| false)
    }

    pub(crate) fn ask_until(&self, tool: &Path, arguments: &[&OsStr], until: Instant, stop: &dyn Fn() -> bool) -> Result<String, String> {
        if stop() {
            return Err("cancelled".into());
        }
        let name = tool.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let limits = RunLimits { time: TOOL_WAIT.min(until.saturating_duration_since(Instant::now())), grace: Duration::from_millis(100), output: TOOL_SAYS_MOST };
        let mut command = Command::new(tool);
        command.args(arguments).env_clear().envs(self.environment());
        let Output { bytes, code, errors } = run(command, &[], limits, stop).map_err(|why| format!("{name}: {why}"))?;
        let said = String::from_utf8_lossy(&bytes);
        if code == 0 { Ok(said.into_owned()) } else { Err(format!("{name} failed ({code}): {}", format!("{} {}", errors.trim(), said.trim()).trim())) }
    }
}

/// Where a program of the system's is. The environment isn't asked: under launchd and systemd it says little.
fn tool(name: &str) -> PathBuf {
    let places = ["/usr/bin", "/bin", "/run/current-system/sw/bin"].map(|folder| Path::new(folder).join(name));
    places.iter().find(|path| path.is_file()).unwrap_or(&places[0]).clone()
}

#[test]
fn another_data_folder_never_probes_the_account_home() {
    let folder = tempfile::tempdir().unwrap();
    let home = folder.path().join("home");
    // A lookup under this home would fail with a symlink loop.
    std::os::unix::fs::symlink(&home, &home).unwrap();
    let mut system = System::here();
    system.account = Some(Account { home: home.clone(), name: "test".into(), shell: "/bin/sh".into() });
    let data = folder.path().join("data");
    assert!(system.own(&data).unwrap_err().contains("isn't this account's own data folder"));
    assert!(system.own(&places::data_folders(&home)[0]).unwrap_err().contains("nobody can tell"));
}

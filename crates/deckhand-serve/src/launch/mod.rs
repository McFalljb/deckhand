//! `launch`: afterwards a session holder and a core run for a runtime folder, or it is said why not. The window, the command
//! line and the holder, whose core has crashed, all start them this way.
//!
//! **Never two of one kind,** and that isn't the launcher's doing: a holder or a core that finds another one ends by itself
//! ([`deckhand_os::lock`]). So a launcher starts what doesn't answer, needs no proof that nothing of an earlier start still comes,
//! and says at the end who answers. Which process that is and what it runs is the system's word, never a file's.
//!
//! It always comes to its end within a limit. Whoever is started belongs to the system and not to the launcher: a job of
//! launchd's ([`launchd`]), or the user's own unit or a scope ([`systemd`]). If the system refuses, it is started directly.

mod answers;
pub mod launchd;
pub mod login;
pub mod system;
pub mod systemd;

use std::ffi::OsStr;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::fd::{AsFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_os::places::{Cores, own_file};
use deckhand_os::process::Exit;
use deckhand_os::start::Start;
use deckhand_os::{lock, machine, places, process};
use deckhand_trust::secframework::NotForked;
use rustix::process::Pid;

use crate::versions;
use answers::Found;
use system::{Manager, System};

/// The longest launch. A holder waits a bit longer than that for the core that it had started, and tries again then.
pub const LIMIT: Duration = Duration::from_secs(15);
/// How long `systemd-run` may take to become the program that it is to start.
const SCOPE_WAIT: Duration = Duration::from_secs(3);
/// A launch waits so long for a holder that it has started. The core can do without: it goes on looking, and says so.
const HOLDER_WAIT: Duration = Duration::from_secs(5);
// (what is left is more than a core waits for its holder before it serves, with some time to start both)
const _: () = assert!(HOLDER_WAIT.as_secs() + crate::holder::FIRST.as_secs() + 2 <= LIMIT.as_secs());

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Holder,
    Core,
}

impl Part {
    fn pick<T>(self, holder: T, core: T) -> T {
        match self {
            Self::Holder => holder,
            Self::Core => core,
        }
    }
    fn name(self) -> &'static str {
        self.pick("the session holder", "the core")
    }
}

/// Who has a program that was started.
enum Started {
    Child(Pid),
    Job(String),
    Unit,
}

/// What became of it, as whoever has it says.
enum Now {
    Runs(i32),
    Ended { code: Option<i32>, how: String },
    Unknown,
}

struct Launch<'a> {
    system: &'a System,
    run: &'a Path,
    data: &'a Path,
    /// v2's part of the runtime folder.
    place: PathBuf,
    proof: NotForked,
    until: Instant,
    /// How many files whoever is started may have open: what this process could before it had that raised for itself.
    files: Option<u64>,
    say: &'a mut dyn FnMut(String),
}

/// The session holder, and a link to it on which nothing was said yet.
#[derive(Debug)]
pub struct Reached {
    pub link: OwnedFd,
    pub pid: Pid,
    pub born: u64,
}
/// For a core: the holder of this folder, if there is one. An error: one is there, or may be, and can't be used now.
pub fn reach_holder(run: &Path, say: &mut dyn FnMut(String)) -> Result<Option<Reached>, String> {
    let mut strangers = vec![];
    let found = answers::holder(&proof()?, run, &mut strangers);
    strangers.into_iter().for_each(say);
    Ok(found?.map(|Found { pid, born, socket, .. }| Reached { link: socket, pid, born }))
}
/// For a core that found none: starts one as a launch does, and waits until it answers. Whoever launches this core just now waits
/// for it, so their lock isn't asked for: of two holders one ends by itself. Its number if it is this process's child, which has
/// to reap it then. `files`: how many it may have open at first, if this process may have more than it was given.
pub fn start_holder(system: &System, run: &Path, data: &Path, files: Option<u64>, until: Instant, say: &mut dyn FnMut(String)) -> Result<Option<Pid>, String> {
    let place = places::prepare_run(run)?;
    Launch { system, run, data, place, proof: proof()?, until, files, say }.start(Part::Holder)
}
fn proof() -> Result<NotForked, String> {
    NotForked::proof().ok_or_else(|| "this process is a copy of another one, and can't tell who is Deckhand's".into())
}

/// Has a holder and a core run for these folders until then. `say` hears what was done, line by line. An error: what is wrong
/// and what to do.
pub fn launch(system: &System, run: &Path, data: &Path, until: Instant, say: &mut dyn FnMut(String)) -> Result<(), String> {
    let place = places::prepare_run(run)?;
    let proof = proof()?;
    // (whoever gets by this starts something that then finds the other one)
    let path = place.join("launch.lock");
    let lock = own_file(&path).and_then(|file| Ok(lock::wait_for(&file, until)?.then_some(file)));
    let _one = lock.map_err(|e| format!("{} can't be locked: {e}. Remove it, and try again", path.display()))?.ok_or("Deckhand is being started already, and that takes long. Try again")?;
    Launch { system, run, data, place, proof, until, files: None, say }.everything()
}

impl Launch<'_> {
    fn everything(&mut self) -> Result<(), String> {
        if let Manager::Launchd { launchctl } = &self.system.manager {
            launchd::clean_up(self.system, launchctl, self.run, &self.place, self.until);
        }
        // The core first: it says goodbye to its holder
        let core = self.of_this_login(Part::Core)?;
        if let Err(why) = self.has_a_holder() {
            (self.say)(format!("{why}. The core goes on without it, and looks for it again"));
        }
        if let Some(core) = core {
            (self.say)(format!("the core runs already (process {})", core.pid));
            return Ok(());
        }
        self.start(Part::Core).map(drop)
    }

    /// An error doesn't keep a core from being started: that one can serve without a holder.
    fn has_a_holder(&mut self) -> Result<(), String> {
        if self.of_this_login(Part::Holder)?.is_none() {
            let until = self.until;
            self.until = until.min(Instant::now() + HOLDER_WAIT);
            let started = self.start(Part::Holder);
            self.until = until;
            started?;
        }
        Ok(())
    }

    /// The one that listens. `strangers`: whoever else listens there.
    fn look(&self, part: Part, strangers: &mut Vec<String>) -> Result<Option<Found>, String> {
        match part {
            Part::Core => answers::core(&self.proof, &self.place),
            Part::Holder => answers::holder(&self.proof, self.run, strangers),
        }
    }

    /// The one that runs, unless it is from a login that has ended: that one is ended itself.
    fn of_this_login(&mut self, part: Part) -> Result<Option<Found>, String> {
        let mut strangers = vec![];
        let found = self.look(part, &mut strangers)?;
        strangers.into_iter().for_each(&mut self.say);
        let Some(left_over) = found.as_ref().filter(|found| (self.system.is_left_over)(self.system, &found.token)) else { return Ok(found) };
        (self.say)(format!("{} (process {}) is from a login that has ended, so it is ended and another one is started", part.name(), left_over.pid));
        answers::end(left_over, self.until)?;
        Ok(None)
    }

    /// Starts one and waits until one answers, which can be another one that was there already. What is still to be reaped: the
    /// one that was started, if it is our child.
    fn start(&mut self, part: Part) -> Result<Option<Pid>, String> {
        let (name, mut log) = (part.name(), self.place.join(part.pick("holder.log", "core.log")));
        if let Err(e) = own_file(&log) {
            (self.say)(format!("{} can't be written, so what {name} says is lost: {e}", log.display()));
            log = "/dev/null".into();
        }
        let begins = log.metadata().map_or(0, |about| about.len());
        let locked = part.pick(self.place.clone(), places::data_v2(self.data));
        let mut started = self.begin(part, &log)?;
        let (mut there_is_one, mut is_reaped) = (false, false);
        let mut ask_at = Instant::now() + Duration::from_millis(300);
        loop {
            let found = self.look(part, &mut vec![])?;
            let now = Instant::now();
            let is_over = now >= self.until;
            // (a child is asked about for nothing, and the system's programs take their time)
            if matches!(started, Started::Child(_)) || found.is_some() || is_over || now >= ask_at {
                ask_at = now + Duration::from_millis(500);
                let stands = self.now(&started);
                is_reaped |= matches!(stands, Now::Ended { .. });
                match (stands, &found) {
                    (Now::Runs(pid), Some(found)) => there_is_one = found.pid.as_raw_nonzero().get() != pid,
                    (Now::Ended { .. }, Some(_)) => there_is_one = true,
                    (Now::Ended { code, .. }, None) if code == Some(lock::THERE_IS_ONE.into()) => there_is_one = true,
                    // To systemd the core before this one still ran when it was asked to start it: then it did nothing, and says so
                    // to nobody
                    (Now::Ended { code: Some(0), .. }, None) if matches!(started, Started::Unit) && !is_over => there_is_one = true,
                    (Now::Ended { how, .. }, None) => return Err(format!("{name} was started ({}), but it ended at once ({how}). {}", self.by(&started), self.said(&started, &log, begins))),
                    _ => {}
                }
            }
            if let Some(Found { pid, .. }) = found {
                let version = versions::that_runs(&Cores::of(self.data), pid).map(|version| format!(" of version {version}")).unwrap_or_default();
                let by = if matches!(started, Started::Child(_)) { String::new() } else { format!(", {}", self.by(&started)) };
                (self.say)(if there_is_one { format!("{name} runs already (process {pid})") } else { format!("started {name}{version} (process {pid}{by})") });
                return Ok(if let Started::Child(child) = started { (!is_reaped).then_some(child) } else { None });
            }
            if there_is_one {
                // the other one may have ended since
                there_is_one = lock::take(&locked, now)?.is_none();
                if !there_is_one && !is_over {
                    (started, is_reaped) = (self.begin(part, &log)?, false);
                }
            }
            if is_over && there_is_one {
                let help = "nobody can say which process it is. Try again; if it stays so, log out and in again, or restart";
                return Err(format!("{name} is there already, by its lock on {}, but it doesn't answer, and {help}", locked.display()));
            }
            if is_over {
                return Err(format!("{name} was started ({}), but doesn't answer yet. It goes on, and may only need more time. {}", self.by(&started), self.said(&started, &log, begins)));
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn by(&self, started: &Started) -> String {
        match started {
            Started::Child(pid) => format!("process {pid}"),
            Started::Job(label) => format!("launchd's job {label}"),
            Started::Unit => format!("systemd's unit {}", self.system.names.unit),
        }
    }

    /// What it said since it was started, or where to look for it.
    fn said(&self, started: &Started, log: &Path, begins: u64) -> String {
        match started {
            Started::Unit => format!("More: journalctl --user -u {}", self.system.names.unit),
            _ => last_words(log, begins).map_or_else(|| format!("It said nothing in {}", log.display()), |words| format!("Its last words in {}: {words}", log.display())),
        }
    }

    fn now(&self, started: &Started) -> Now {
        match (started, &self.system.manager) {
            (Started::Child(pid), _) => match process::reap(*pid) {
                Ok(None) => Now::Runs(pid.as_raw_nonzero().get()),
                Ok(Some(Exit { signal: Some(signal), .. })) => Now::Ended { code: None, how: format!("signal {signal}") },
                Ok(Some(Exit { code, .. })) => Now::Ended { code, how: format!("exit code {}", code.unwrap_or(-1)) },
                Err(_) => Now::Unknown,
            },
            (Started::Job(label), Manager::Launchd { launchctl }) => launchd::now(self.system, launchctl, label, self.soon()),
            (Started::Unit, Manager::Systemd { systemctl, .. }) => systemd::now(self.system, systemctl, self.soon()),
            _ => unreachable!("only who started it is asked"),
        }
    }

    /// A question to the system at the very end still gets its time.
    fn soon(&self) -> Instant {
        self.until.max(Instant::now() + Duration::from_secs(1))
    }

    /// Starts it in the best way that there is. What the system refused is told, since it matters to whoever looks for the
    /// reason of something later.
    fn begin(&mut self, part: Part, log: &Path) -> Result<Started, String> {
        let program = &versions::to_start(self.data, part.pick(places::HOLDER, places::CORE))?;
        let arguments: [&OsStr; 5] = [part.pick("hold", "serve").as_ref(), "--run".as_ref(), self.run.as_ref(), "--data".as_ref(), self.data.as_ref()];
        let names = self.system.names;
        let refused = match &self.system.manager {
            Manager::Launchd { launchctl } => {
                let label = format!("{}{}", launchd::family(part.pick(names.holder_jobs, names.core_jobs), self.run), random());
                let started = launchd::property_list(&label, program, &arguments, log)
                    .map_err(launchd::Refused::Other)
                    .and_then(|list| launchd::start(self.system, launchctl, &label, &list, &self.place, self.until));
                match started {
                    Ok(()) => return Ok(Started::Job(label)),
                    Err(launchd::Refused::LoginEnded(why)) => {
                        return Err(format!("this program is from a login that has ended, so {} isn't started from here. Open Deckhand again ({why})", part.name()));
                    }
                    Err(launchd::Refused::Other(why)) => why,
                }
            }
            Manager::Systemd { systemctl, systemd_run, .. } => {
                if part == Part::Core && systemd::has_unit(self.system, self.run, self.data) {
                    match systemd::start_unit(self.system, systemctl, self.until) {
                        Ok(()) => return Ok(Started::Unit),
                        Err(why) => (self.say)(format!("systemd doesn't start {}: {why}", names.unit)),
                    }
                }
                let name = format!("{}{}", part.pick(names.holder_scopes, names.core_scopes), random());
                match self.in_scope(systemd_run, &name, program, &arguments, log) {
                    Ok(pid) => return Ok(Started::Child(pid)),
                    Err(why) => why + part.pick(". It and its sessions can end when you log out", ""),
                }
            }
        };
        (self.say)(format!("{} is started directly, since the system refused: {refused}", part.name()));
        self.directly(program, &arguments, log).map(Started::Child).map_err(|e| format!("{} can't be started: {}: {e}", part.name(), program.display()))
    }

    fn directly(&self, program: &Path, arguments: &[&OsStr], log: &Path) -> std::io::Result<Pid> {
        let nothing = File::options().read(true).write(true).open("/dev/null")?;
        let log = own_file(log);
        let output = log.as_ref().unwrap_or(&nothing);
        let environment = self.system.environment();
        let environment: Vec<_> = environment.iter().map(|(name, value)| (*name, value.as_os_str())).collect();
        // (nothing else can give a program another limit before it begins. The shell becomes the program)
        let files = self.files.map(|files| files.to_string());
        let lowered: Vec<&OsStr> =
            files.iter().flat_map(|files| ["-c", "ulimit -S -n \"$0\"; exec \"$@\"", files]).map(OsStr::new).chain([program.as_os_str()]).chain(arguments.iter().copied()).collect();
        let (program, arguments) = if files.is_some() { (Path::new("/bin/sh"), &lowered[..]) } else { (program, arguments) };
        Start { program, arguments, environment: &environment, input: nothing.as_fd(), output: output.as_fd() }.alone()
    }

    /// An error: no such program runs.
    fn in_scope(&self, systemd_run: &Path, name: &str, program: &Path, arguments: &[&OsStr], log: &Path) -> Result<Pid, String> {
        let command: Vec<&OsStr> = std::iter::once(program.as_os_str()).chain(arguments.iter().copied()).collect();
        let wanted = versions::file_number(program).ok_or_else(|| format!("{} isn't there", program.display()))?;
        let begins = log.metadata().map_or(0, |about| about.len());
        let pid = self.directly(systemd_run, &systemd::scope(name, &command)?, log).map_err(|e| format!("{}: {e}", systemd_run.display()))?;
        let until = self.until.min(Instant::now() + SCOPE_WAIT);
        while process::program(pid) != Some(wanted) {
            if let Now::Ended { how, .. } = self.now(&Started::Child(pid)) {
                return Err(format!("systemd-run ended ({how}){}", last_words(log, begins).map(|words| format!(": {words}")).unwrap_or_default()));
            }
            if Instant::now() >= until {
                let _ = process::signal(pid, libc::SIGKILL); // our own child, which isn't reaped
                let _ = rustix::process::waitpid(Some(pid), rustix::process::WaitOptions::empty());
                return Err("systemd-run took too long".into());
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(pid)
    }
}

/// The last line that was written to a log since it was so long, but for what every panic says at its end.
fn last_words(log: &Path, since: u64) -> Option<String> {
    const MOST: u64 = 4096;
    let mut file = own_file(log).ok()?;
    let length = file.metadata().ok()?.len();
    // (a log that is shorter by now was begun anew)
    let from = if length < since { 0 } else { since }.max(length.saturating_sub(MOST));
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = vec![];
    file.take(MOST).read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes);
    let line = text.lines().rfind(|line| !line.trim().is_empty() && !line.starts_with("note: run with `RUST_BACKTRACE"))?.trim();
    Some(line.chars().filter(|c| !c.is_control()).take(300).collect())
}

/// Eight hex digits for the name of something that is new.
fn random() -> String {
    let mut bytes = [0; 4];
    machine::random(&mut bytes);
    format!("{:08x}", u32::from_ne_bytes(bytes))
}

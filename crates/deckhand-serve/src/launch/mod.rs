//! `launch`: afterwards a core runs for a runtime folder, or it is said why not. The window, the command line and the holder,
//! whose core has crashed, all start one this way. **Only the core is waited for:** it finds its holder itself, starts one if there
//! is none ([`start_holder`]), and says what is wrong with it.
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
use std::os::fd::AsFd;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_os::places::{CHANCES, Cores, own_file};
use deckhand_os::process::Exit;
use deckhand_os::start::Start;
use deckhand_os::{lock, machine, places, process};
use deckhand_trust::secframework::NotForked;
use rustix::process::Pid;

use crate::{
    handover::{HAS_ENDED, NOT_YET},
    versions::{self, trial},
};
pub use answers::{ForeignHolder, Found, HolderReach};
use system::{Manager, System};

/// So often the current core may end by itself while another version is on trial. Then that one is started without it.
const OWN_ENDS: u8 = 3;
/// The longest launch. A holder waits a bit longer than that for the core that it had started, and tries again then.
pub const LIMIT: Duration = Duration::from_secs(15);
/// How long the system's programs may take to start something, all of them together. Then it is started directly.
pub const SYSTEM_WAIT: Duration = Duration::from_secs(4);
// (what is left is more than a core waits for its holder before it serves)
const _: () = assert!(SYSTEM_WAIT.as_secs() + crate::holder::FIRST.as_secs() + 2 <= LIMIT.as_secs());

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
    /// Nobody asked for it: the last one crashed.
    again: bool,
    /// The version that is started. `None`: the current one.
    version: Option<String>,
    /// How many files whoever is started may have open: what this process could before it had that raised for itself.
    files: Option<u64>,
    say: &'a mut dyn FnMut(String),
}

/// For a core: the holder of this folder, if there is one. An error: one is there, or may be, and can't be used now.
pub fn reach_holder(system: &System, run: &Path, say: &mut dyn FnMut(String)) -> Result<HolderReach, String> {
    let mut strangers = vec![];
    let found = answers::holder(&proof()?, run, &mut strangers, system.waits.knocks);
    strangers.into_iter().for_each(say);
    found
}
/// For a core that found none: starts one of the core's own version, as a launch starts a core, and waits until it answers.
/// Whoever launches this core just now waits for it, so their lock isn't asked for: of two holders one ends by itself. The number:
/// it is this process's child, which has to reap it. `version`: the core's. `files`: how many it may have open at first, if this process
/// may have more than it was given.
pub fn start_holder(system: &System, run: &Path, data: &Path, version: Option<String>, files: Option<u64>, until: Instant, say: &mut dyn FnMut(String)) -> Result<(Found, Option<Pid>), String> {
    let place = places::prepare_run(run)?;
    Launch { system, run, data, place, proof: proof()?, until, again: false, version, files, say }.start(Part::Holder)
}
fn proof() -> Result<NotForked, String> {
    NotForked::proof().ok_or_else(|| "this process is a copy of another one, and can't tell who is Deckhand's".into())
}

/// Has a core run for these folders until then. `again`: nobody asked for it, but the last one crashed. `say` hears what was done,
/// line by line. An error: what is wrong and what to do.
pub fn launch(system: &System, run: &Path, data: &Path, again: bool, until: Instant, say: &mut dyn FnMut(String)) -> Result<(), String> {
    let place = places::prepare_run(run)?;
    let proof = proof()?;
    // (whoever gets by this starts something that then finds the other one)
    let path = place.join("launch.lock");
    let lock = own_file(&path).and_then(|file| Ok(lock::wait_for(&file, until)?.then_some(file)));
    let one = lock.map_err(|e| format!("{} can't be locked: {e}. Remove it, and try again", path.display()))?.ok_or("Deckhand is being started already, and that takes long. Try again")?;
    Launch { system, run, data, place, proof, until, again, version: None, files: None, say }.everything(one)
}

impl Launch<'_> {
    /// `one`: the lock of a launch.
    fn everything(&mut self, one: File) -> Result<(), String> {
        if let Manager::Launchd { launchctl } = &self.system.manager {
            launchd::clean_up(self.system, launchctl, self.run, &self.place, self.until);
        }
        // The core first: it says goodbye to its holder. (What else is wrong with a holder, the core says that looks for one)
        let core = answers::core(&self.proof, &self.place, self.system.waits.knocks)?;
        self.ends_what_is_left(Part::Core, core)?;
        let holder = answers::holder(&self.proof, self.run, &mut vec![], self.system.waits.knocks).ok().and_then(HolderReach::into_found);
        if let Err(why) = self.ends_what_is_left(Part::Holder, holder) {
            (self.say)(why);
        }
        match answers::core(&self.proof, &self.place, self.system.waits.knocks)? {
            Some(core) => self.has_it_look(&core, one),
            None => self.start(Part::Core).map(drop),
        }
    }

    /// Tells the core that answers to look at what is chosen, and says what comes of it. It knows best which version it is and what is in
    /// the way ([`NOT_YET`]), and if it stays, that is no error, and nobody ends it. **From here on nobody is started, either:** the holder
    /// does that for one that crashed, and a stop stays a stop.
    fn has_it_look(&mut self, core: &Found, one: File) -> Result<(), String> {
        let (path, cores) = (self.place.join(NOT_YET), Cores::of(self.data));
        let runs = |it: &Found| versions::that_runs(&cores, it.pid);
        let (before, mut since) = (runs(core), None);
        // (it can't always be told which version a process runs, and that is no change)
        let is_another = |it: &Found| (it.pid, it.born) != (core.pid, core.born) || runs(it).is_some_and(|runs| before.as_ref() != Some(&runs));
        let new = path.with_extension("new");
        let made = own_file(&new).and_then(|_| std::fs::rename(&new, &path));
        let cant = made.err().map(|e| format!("It doesn't say yet whether another version is to run, since {} can't be made: {e}\n", path.display()));
        drop(one); // (this one starts nobody any more, and whoever does isn't kept waiting: the holder, if this core crashes)
        let until = if answers::tell(core, libc::SIGHUP) { self.until } else { Instant::now() };
        loop {
            let now = Instant::now();
            // (a line, so one without an end is still being written. What is in the way is gone in no time mostly, and the word of one that
            // has just gone can be there still: so whoever answers counts more)
            let said =
                cant.clone().or_else(|| std::fs::read_to_string(&path).ok()).filter(|said| said == "\n" || said.ends_with('\n') && now >= *since.get_or_insert(now) + self.system.waits.in_the_way);
            // (nobody knocks as long as nothing has changed: one that stands still would soon let nobody in any more, and that isn't said here)
            let is_as_before = said.is_none() && now < until && process::life(core.pid, core.born) == process::Life::Runs && !is_another(core);
            match if is_as_before { None } else { answers::core(&self.proof, &self.place, self.system.waits.knocks)? } {
                Some(now) if is_another(&now) => {
                    let (pid, runs) = (now.pid, runs(&now));
                    let new = runs.as_ref().filter(|_| runs != before).map(|runs| format!("the core gave its place to version {runs}"));
                    (self.say)(format!("{} (process {pid})", new.unwrap_or("another core runs by now".into())));
                    runs.iter().for_each(|runs| self.says_what_is_on_trial(runs, &Started::Child(pid), &self.place.join("core.log")));
                    return Ok(());
                }
                Some(_) if said.is_some() || now >= until => {
                    let said = said.unwrap_or_else(|| "It doesn't say yet whether another version is to run, and may only need more time".into());
                    (self.say)(format!("the core runs already (process {})\n{said}", core.pid).trim_end().replace('\n', ". "));
                    return Ok(());
                }
                None if said.as_deref() == Some(HAS_ENDED) || now >= until => {
                    let how = if process::life(core.pid, core.born) == process::Life::Ended { "has ended" } else { "is about to become another one" };
                    return Err(format!("the core (process {}) {how}, and nobody answers. Launch again", core.pid));
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    /// If it is from a login that has ended.
    fn ends_what_is_left(&mut self, part: Part, found: Option<Found>) -> Result<(), String> {
        let Some(found) = found.filter(|found| (self.system.is_left_over)(self.system, &found.token)) else { return Ok(()) };
        (self.say)(format!("{} (process {}) is from a login that has ended, so it is ended and another one is started", part.name(), found.pid));
        answers::end(&found, self.until, self.system.waits.ends)
    }

    /// Starts one and waits until one answers, which can be another one that was there already. What is still to be reaped: the
    /// one that was started, if it is our child.
    fn start(&mut self, part: Part) -> Result<(Found, Option<Pid>), String> {
        let (name, mut log) = (part.name(), self.place.join(part.pick("holder.log", "core.log")));
        if let Err(e) = own_file(&log) {
            (self.say)(format!("{} can't be written, so what {name} says is lost: {e}", log.display()));
            log = "/dev/null".into();
        }
        let begins = log.metadata().map_or(0, |about| about.len());
        let locked = part.pick(self.place.clone(), places::data_v2(self.data));
        let (mut trial, mut own_ends) = (self.trial(), 0);
        let mut started = self.begin(part, &log).or_else(|why| self.begin_the_one_on_trial(part, &log, why))?;
        let (mut there_is_one, mut is_reaped) = (false, false);
        let mut ask_at = Instant::now() + self.system.waits.asks * 3 / 5;
        loop {
            let now = Instant::now();
            let is_over = now >= self.until;
            // (a child is asked about for nothing. The system's programs take their time, so they are asked before the look)
            let stands = (matches!(started, Started::Child(_)) || is_over || now >= ask_at).then(|| self.now(&started));
            let found = match part {
                Part::Core => answers::core(&self.proof, &self.place, self.system.waits.knocks)?,
                Part::Holder => answers::holder(&self.proof, self.run, &mut vec![], self.system.waits.knocks)?.into_found(),
            };
            if stands.is_none() && found.is_some() {
                ask_at = now;
                continue;
            }
            if let Some(stands) = stands {
                ask_at = Instant::now() + self.system.waits.asks;
                is_reaped |= matches!(stands, Now::Ended { .. });
                match (stands, &found) {
                    (Now::Runs(pid), Some(found)) => there_is_one = found.pid.as_raw_nonzero().get() != pid,
                    (Now::Ended { .. }, Some(_)) => there_is_one = true,
                    (Now::Ended { code, .. }, None) if code == Some(lock::THERE_IS_ONE.into()) => there_is_one = true,
                    // To systemd the core before this one still ran when it was asked to start it: then it did nothing, and says so
                    // to nobody
                    (Now::Ended { code: Some(0), .. }, None) if matches!(started, Started::Unit) && !is_over => there_is_one = true,
                    (Now::Ended { code, how }, None) => {
                        let ended = format!("{name} was started ({}), but it ended at once ({how}). {}", self.by(&started), self.said(&started, &log, begins));
                        let now = self.trial();
                        // If it was counted meanwhile, that was the one on trial, and the current one is as good as before
                        let was_on_trial = now != trial;
                        let so_often = if let Started::Unit = started { OWN_ENDS } else { 1 }; // (systemd has tried again and again by then)
                        own_ends += if was_on_trial { 0 } else { so_often };
                        let is_last = part == Part::Holder || is_over || code == Some(0) || self.version.is_some();
                        if is_last || !was_on_trial && now.as_ref().is_none_or(|(_, tries)| *tries == CHANCES) {
                            return Err(ended);
                        }
                        (trial, is_reaped) = (now, false); // (as it was before this start, which may count at once)
                        started = if own_ends < OWN_ENDS {
                            (self.say)(format!("{ended}. It is started again, since another version is on trial here"));
                            self.begin(part, &log)?
                        } else {
                            self.begin_the_one_on_trial(part, &log, ended)?
                        };
                    }
                    _ => {}
                }
            }
            if let Some(found) = found {
                let pid = found.pid;
                let runs = versions::that_runs(&Cores::of(self.data), pid);
                let version = runs.as_ref().map(|version| format!(" of version {version}")).unwrap_or_default();
                let by = if matches!(started, Started::Child(_)) { String::new() } else { format!(", {}", self.by(&started)) };
                (self.say)(if there_is_one { format!("{name} runs already (process {pid})") } else { format!("started {name}{version} (process {pid}{by})") });
                if let Some(runs) = runs.filter(|_| part == Part::Core) {
                    self.says_what_is_on_trial(&runs, &started, &log);
                }
                let child = if let Started::Child(child) = started { (!is_reaped).then_some(child) } else { None };
                return Ok((found, child));
            }
            if there_is_one {
                // the other one may have ended since
                there_is_one = lock::take(&locked, now)?.is_none();
                if !there_is_one && !is_over {
                    (trial, started, is_reaped) = (self.trial(), self.begin(part, &log)?, false);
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

    /// The version that was chosen last, and how often it was tried.
    fn trial(&self) -> Option<(String, u8)> {
        Cores::of(self.data).choice().ok().flatten()?.trial.map(|trial| (trial.version, trial.tries))
    }

    /// The current core can't be started, and why. If another version is on trial, there is nothing to go back to, so that one is
    /// started without it. But not if that would take the store further than the current version can read it: that may only have
    /// been in need of some room on the disk.
    fn begin_the_one_on_trial(&mut self, part: Part, log: &Path, why: String) -> Result<Started, String> {
        let cores = Cores::of(self.data);
        let choice = cores.choice().ok().flatten().filter(|_| part == Part::Core && self.version.is_none());
        let Some((version, current)) = choice.and_then(|choice| Some((choice.on_trial()?.to_owned(), choice.current))) else { return Err(why) };
        let ask = |version: &str| trial::ask(&cores, version, self.until.saturating_duration_since(Instant::now()));
        let is_fine = match (ask(&version), ask(&current)) {
            (Err(not), _) => Err(not.why),
            (Ok(_), Err(not)) if not.costs.is_none() => Err(format!("whether {current} could go on after it isn't known: {}", not.why)),
            (Ok(its), Ok(that)) if its.store != that.store => Err(format!("{current} couldn't read what it stores")),
            _ => trial::counts(self.data, &version),
        };
        if let Err(not) = is_fine {
            return Err(format!("{why}. Version {version} is on trial, and isn't started without it: {not}"));
        }
        (self.say)(format!("{why}. So version {version}, which is on trial, is started without it"));
        self.version = Some(version);
        self.begin(part, log)
    }

    /// `runs`: the version of the core that answers.
    fn says_what_is_on_trial(&mut self, runs: &str, started: &Started, log: &Path) {
        let Some(choice) = Cores::of(self.data).choice().ok().flatten() else { return };
        if let Some(trial) = choice.trial.as_ref().filter(|trial| trial.version == runs) {
            (self.say)(format!("version {} is on trial: it becomes the current one once it has answered for a minute", trial.version));
        } else if let Some(version) = choice.has_failed() {
            (self.say)(format!("version {version} didn't work here, so {runs} serves"));
        } else if let Some(version) = choice.on_trial() {
            let more = if let Started::Unit = started { self.said(started, log, 0) } else { format!("More: {}", log.display()) };
            (self.say)(format!("version {version} is on trial, but {runs} serves this time. {more}"));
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
        let program = &versions::to_start(self.data, self.version.as_deref(), part.pick(places::HOLDER, places::CORE))?;
        let arguments: [&OsStr; 5] = [part.pick("hold", "serve").as_ref(), "--run".as_ref(), self.run.as_ref(), "--data".as_ref(), self.data.as_ref()];
        let (names, until) = (self.system.names, self.until.min(Instant::now() + self.system.waits.system));
        let refused = match &self.system.manager {
            Manager::Launchd { launchctl } => {
                let label = format!("{}{}", launchd::family(part.pick(names.holder_jobs, names.core_jobs), self.run), random());
                let started = launchd::property_list(&label, program, &arguments, log)
                    .map_err(launchd::Refused::Other)
                    .and_then(|list| launchd::start(self.system, launchctl, &label, &list, &self.place, until));
                match started {
                    Ok(()) => return Ok(Started::Job(label)),
                    Err(launchd::Refused::LoginEnded(why)) => {
                        return Err(format!("this program is from a login that has ended, so {} isn't started from here. Open Deckhand again ({why})", part.name()));
                    }
                    Err(launchd::Refused::Other(why)) => why,
                }
            }
            Manager::Systemd { systemctl, systemd_run, .. } => {
                // (the unit starts the current one)
                if part == Part::Core && self.version.is_none() && systemd::has_unit(self.system, self.run, self.data) {
                    match systemd::start_unit(self.system, systemctl, self.again, until) {
                        Ok(()) => return Ok(Started::Unit),
                        Err(why) => (self.say)(format!("systemd doesn't start {}: {why}", names.unit)),
                    }
                }
                let name = format!("{}{}", part.pick(names.holder_scopes, names.core_scopes), random());
                match self.in_scope(systemd_run, &name, program, &arguments, log, until) {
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
        Start { program, arguments, environment: &environment, folder: Path::new("/"), input: nothing.as_fd(), output: output.as_fd(), errors: output.as_fd() }.alone()
    }

    /// An error: no such program runs.
    fn in_scope(&self, systemd_run: &Path, name: &str, program: &Path, arguments: &[&OsStr], log: &Path, until: Instant) -> Result<Pid, String> {
        let command: Vec<&OsStr> = std::iter::once(program.as_os_str()).chain(arguments.iter().copied()).collect();
        let begins = log.metadata().map_or(0, |about| about.len());
        let pid = self.directly(systemd_run, &systemd::scope(name, &command)?, log).map_err(|e| format!("{}: {e}", systemd_run.display()))?;
        // (what this very program, the shell and systemd-run are told is something else. Any version is right: it can be on trial by now)
        let words = || std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
        while words().split(|byte| *byte == 0).nth(1) != Some(arguments[0].as_bytes()) {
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

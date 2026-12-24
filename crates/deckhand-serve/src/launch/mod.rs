//! `launch`: afterwards a session holder and a core run for a runtime folder, or it is said why not. The window, the command
//! line and the holder, whose core has crashed, all start them this way.
//!
//! **Never two of one kind.** One launcher at a time is in a runtime folder. What runs there and answers is left as it is. And
//! a program is only started in a second way if nothing runs of the first.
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
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_os::places::{self, Which};
use deckhand_os::process::{self, Exit};
use deckhand_os::start::Start;
use deckhand_trust::secframework::NotForked;
use rustix::fs::{FlockOperation, flock};
use rustix::process::Pid;

use crate::versions::{self, Chosen};
use answers::Found;
use system::{Manager, System};

/// The longest launch. A holder waits a bit longer than that for the core that it had started, and tries again then.
pub const LIMIT: Duration = Duration::from_secs(15);
/// How long `systemd-run` may take to become the program that it is to start.
const SCOPE_WAIT: Duration = Duration::from_secs(3);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    Holder,
    Core,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Holder => "the session holder",
            Self::Core => "the core",
        }
    }
    fn word(self) -> &'static str {
        match self {
            Self::Holder => "hold",
            Self::Core => "serve",
        }
    }
    fn log(self) -> &'static str {
        match self {
            Self::Holder => "holder.log",
            Self::Core => "core.log",
        }
    }
}

/// Who has a program that was started.
enum Started {
    Child(Pid),
    Job(String),
    Unit,
}

struct Launch<'a> {
    system: &'a System,
    run: &'a Path,
    data: &'a Path,
    /// v2's part of the runtime folder.
    place: PathBuf,
    proof: NotForked,
    until: Instant,
    say: &'a mut dyn FnMut(String),
}

/// Has a holder and a core run for these folders until then. `say` hears what was done, line by line. An error: what is wrong
/// and what to do.
pub fn launch(system: &System, run: &Path, data: &Path, until: Instant, say: &mut dyn FnMut(String)) -> Result<(), String> {
    let place = places::prepare_run(run)?;
    let proof = NotForked::proof().ok_or("this process is a copy of another one, and can't tell who is Deckhand's")?;
    let _one = only_one(&place.join("launch.lock"), until).map_err(|why| format!("Deckhand is being started already, and that takes long: {why}"))?;
    Launch { system, run, data, place, proof, until, say }.everything()
}

impl Launch<'_> {
    fn everything(&mut self) -> Result<(), String> {
        if let Manager::Launchd { launchctl } = &self.system.manager {
            launchd::clean_up(self.system, launchctl, self.run, &self.place, self.until);
        }
        // The core first: it says goodbye to its holder
        let core = self.of_this_login(Part::Core)?;
        let holder = self.of_this_login(Part::Holder)?;
        if let (Some(_), Some(core)) = (&holder, &core) {
            (self.say)(format!("the core runs already (process {})", core.pid));
            return Ok(());
        }
        let chosen = versions::chosen(self.data)?;
        if holder.is_none() {
            self.start(Part::Holder, &chosen)?;
        }
        if core.is_none() {
            self.start(Part::Core, &chosen)?;
        }
        Ok(())
    }

    /// The one that runs, unless it is from a login that has ended: that one is ended itself.
    fn of_this_login(&mut self, part: Part) -> Result<Option<Found>, String> {
        let mut strangers = vec![];
        let found = match part {
            Part::Core => answers::core_at_last(&self.proof, &self.place)?,
            Part::Holder => answers::holder_at_last(&self.proof, self.run, self.until, &mut strangers)?,
        };
        strangers.into_iter().for_each(&mut self.say);
        let Some(left_over) = found.as_ref().filter(|found| (self.system.is_left_over)(self.system, &found.token)) else { return Ok(found) };
        (self.say)(format!("{} (process {}) is from a login that has ended, so it is ended and another one is started", part.name(), left_over.pid));
        answers::end(left_over, self.until)?;
        Ok(None)
    }

    fn start(&mut self, part: Part, chosen: &Chosen) -> Result<(), String> {
        let log = self.place.join(part.log());
        let begins = log.metadata().map_or(0, |about| about.len());
        let started = self.begin(part, chosen, &log)?;
        let by = match &started {
            Started::Child(pid) => format!("process {pid}"),
            Started::Job(label) => format!("launchd's job {label}"),
            Started::Unit => format!("systemd's unit {}", self.system.names.unit),
        };
        match self.answer(part, &started) {
            Ok(found) => {
                (self.say)(format!("started {} of {} (process {}, {by})", part.name(), chosen.name, found.pid));
                Ok(())
            }
            Err(why) => {
                let says = match started {
                    Started::Unit => format!("More: journalctl --user -u {}", self.system.names.unit),
                    _ => last_words(&log, begins).map_or_else(|| format!("It said nothing in {}", log.display()), |words| format!("Its last words in {}: {words}", log.display())),
                };
                self.clear_away(part, started);
                Err(format!("{} of {} was started ({by}), but {why}. {says}", part.name(), chosen.name))
            }
        }
    }

    /// Waits until it answers. An error: it has ended, or the time has.
    fn answer(&mut self, part: Part, started: &Started) -> Result<Found, String> {
        let mut ask_at = Instant::now() + Duration::from_millis(300);
        loop {
            let found = match part {
                Part::Core => answers::core(&self.proof, &self.place)?,
                Part::Holder => answers::holder(&self.proof, self.run, self.until, &mut vec![])?,
            };
            if let Some(found) = found {
                return Ok(found);
            }
            let now = Instant::now();
            // (a child is asked about for nothing, and the system's programs take their time)
            if matches!(started, Started::Child(_)) || now >= ask_at || now >= self.until {
                ask_at = now + Duration::from_millis(500);
                if let Some(how) = self.end_of(started) {
                    return Err(format!("it ended at once ({how})"));
                }
            }
            if now >= self.until {
                return Err(match part {
                    Part::Holder => "it never answered".into(),
                    Part::Core => "it doesn't answer yet. It goes on, and may only need more time".into(),
                });
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn end_of(&self, started: &Started) -> Option<String> {
        match (started, &self.system.manager) {
            (Started::Child(pid), _) => Some(match process::reap(*pid).ok()?? {
                Exit { signal: Some(signal), .. } => format!("signal {signal}"),
                Exit { code, .. } => format!("exit code {}", code.unwrap_or(-1)),
            }),
            (Started::Job(label), Manager::Launchd { launchctl }) => launchd::end_of(self.system, launchctl, label, self.soon()),
            (Started::Unit, Manager::Systemd { systemctl, .. }) => {
                systemd::state(self.system, systemctl, self.soon()).filter(|state| matches!(state.as_str(), "failed" | "inactive")).map(|state| format!("the unit is {state}"))
            }
            _ => unreachable!("only who started it is asked"),
        }
    }

    /// What was started and never answered. A holder like that has nothing yet, so it is ended: another one would be started
    /// beside it. A core may be busy with the user's data. It is left, and its lock keeps a second one away.
    fn clear_away(&self, part: Part, started: Started) {
        match (&started, &self.system.manager) {
            (Started::Child(pid), _) if part == Part::Holder && matches!(process::reap(*pid), Ok(None)) => {
                let _ = process::signal(*pid, libc::SIGKILL); // our own child, which isn't reaped: it can't be another one
                let _ = rustix::process::waitpid(Some(*pid), rustix::process::WaitOptions::empty());
            }
            (Started::Job(label), Manager::Launchd { launchctl }) if part == Part::Holder || self.end_of(&started).is_some() => {
                let _ = launchd::take_out(self.system, launchctl, label); // (else the next launch does)
            }
            _ => {}
        }
    }

    /// A question to the system at the very end still gets its time.
    fn soon(&self) -> Instant {
        self.until.max(Instant::now() + Duration::from_secs(1))
    }

    /// Starts it in the best way that there is. What the system refused is told, since it matters to whoever looks for the
    /// reason of something later.
    fn begin(&mut self, part: Part, chosen: &Chosen, log: &Path) -> Result<Started, String> {
        let program = match part {
            Part::Holder => &chosen.holder,
            Part::Core => &chosen.core,
        };
        let arguments: [&OsStr; 5] = [part.word().as_ref(), "--run".as_ref(), self.run.as_ref(), "--data".as_ref(), self.data.as_ref()];
        let names = self.system.names;
        let refused = match &self.system.manager {
            Manager::Launchd { launchctl } => {
                let prefix = if part == Part::Holder { names.holder_jobs } else { names.core_jobs };
                let label = format!("{}{}", launchd::family(prefix, self.run), random()?);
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
                    if chosen.which == Some(Which::Current) {
                        match systemd::start_unit(self.system, systemctl, self.until) {
                            Ok(()) => return Ok(Started::Unit),
                            Err(why) => (self.say)(format!("systemd doesn't start {}: {why}", names.unit)),
                        }
                    } else if let Err(why) = systemd::stop_unit(self.system, systemctl, self.until) {
                        (self.say)(format!("systemd doesn't stop {}, which is for another version: {why}", names.unit));
                    }
                }
                let name = format!("{}{}", if part == Part::Holder { names.holder_scopes } else { names.core_scopes }, random()?);
                match self.in_scope(systemd_run, &name, program, &arguments, log) {
                    Ok(pid) => return Ok(Started::Child(pid)),
                    Err(why) => why,
                }
            }
        };
        (self.say)(format!("{} is started directly, since the system refused: {refused}", part.name()));
        self.directly(program, &arguments, log).map(Started::Child).map_err(|e| format!("{} can't be started: {}: {e}", part.name(), program.display()))
    }

    fn directly(&self, program: &Path, arguments: &[&OsStr], log: &Path) -> std::io::Result<Pid> {
        let input = File::open("/dev/null")?;
        let output = File::options().create(true).append(true).mode(0o600).custom_flags(libc::O_NOFOLLOW).open(log)?;
        let environment = self.system.environment();
        let environment: Vec<_> = environment.iter().map(|(name, value)| (*name, value.as_os_str())).collect();
        Start { program, arguments, environment: &environment, input: input.as_fd(), output: output.as_fd() }.alone()
    }

    /// An error: no such program runs.
    fn in_scope(&self, systemd_run: &Path, name: &str, program: &Path, arguments: &[&OsStr], log: &Path) -> Result<Pid, String> {
        let command: Vec<&OsStr> = std::iter::once(program.as_os_str()).chain(arguments.iter().copied()).collect();
        let wanted = versions::file_number(program).ok_or_else(|| format!("{} isn't there", program.display()))?;
        let begins = log.metadata().map_or(0, |about| about.len());
        let pid = self.directly(systemd_run, &systemd::scope(name, &command)?, log).map_err(|e| format!("{}: {e}", systemd_run.display()))?;
        let until = self.until.min(Instant::now() + SCOPE_WAIT);
        while process::program(pid) != Some(wanted) {
            if let Some(how) = self.end_of(&Started::Child(pid)) {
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

/// Waits until then to be the only one who has this lock. It is let go when the file is closed, also by a process that is
/// killed.
pub(crate) fn only_one(path: &Path, until: Instant) -> Result<File, String> {
    let said = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = File::options().read(true).write(true).create(true).truncate(false).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path).map_err(said)?;
    loop {
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => return Ok(file),
            Err(rustix::io::Errno::WOULDBLOCK) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
            Err(rustix::io::Errno::WOULDBLOCK) => return Err(format!("another process has {}", path.display())),
            Err(rustix::io::Errno::INTR) => {}
            Err(e) => return Err(said(e.into())),
        }
    }
}

/// The last line that was written to a log since it was so long, but for what every panic says at its end.
fn last_words(log: &Path, since: u64) -> Option<String> {
    const MOST: u64 = 4096;
    let mut file = File::open(log).ok()?;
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
fn random() -> Result<String, String> {
    let mut bytes = [0; 4];
    // SAFETY: it is writable for its length.
    let error = unsafe { libc::getentropy(bytes.as_mut_ptr().cast(), bytes.len()) };
    if error == 0 { Ok(format!("{:08x}", u32::from_ne_bytes(bytes))) } else { Err(format!("no random numbers: {}", std::io::Error::last_os_error())) }
}

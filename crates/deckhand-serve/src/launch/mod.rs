//! `launch`: afterwards a session holder and a core run for a runtime folder, or it is said why not. The window, the command
//! line and the holder, whose core has crashed, all start them this way.
//!
//! **Never two of one kind,** and that isn't the launcher's doing: a holder or a core that finds another one ends by itself
//! ([`deckhand_os::lock`]). So a launcher starts what doesn't answer, needs no proof that nothing of an earlier start still comes,
//! and says at the end who answers.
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

use deckhand_os::process::{self, Exit};
use deckhand_os::start::Start;
use deckhand_os::{lock, places};
use deckhand_trust::secframework::NotForked;
use rustix::process::Pid;

use crate::versions::{self, Chosen};
use answers::Found;
use system::{Manager, System};

/// The longest launch. A holder waits a bit longer than that for the core that it had started, and tries again then.
pub const LIMIT: Duration = Duration::from_secs(15);
/// How a holder or a core ends that finds another one.
const THERE_IS_ONE: i32 = lock::THERE_IS_ONE as i32;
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
    fn lock(self, place: &Path, data: &Path) -> PathBuf {
        match self {
            Self::Holder => place.join(places::HOLDER_LOCK),
            Self::Core => places::core_lock(data),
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

    /// The one that answers. `strangers`: whoever else listens there.
    fn look(&self, part: Part, strangers: &mut Vec<String>) -> Result<Option<Found>, String> {
        match part {
            Part::Core => answers::core(&self.proof, &self.place),
            Part::Holder => answers::holder(&self.proof, self.run, self.until, strangers),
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

    /// Starts one and waits until one answers, which can be another one that was there already.
    fn start(&mut self, part: Part, chosen: &Chosen) -> Result<(), String> {
        let (name, mut log) = (part.name(), self.place.join(part.log()));
        if let Err(e) = open_log(&log) {
            (self.say)(format!("{} can't be written, so what {name} says is lost: {e}", log.display()));
            log = "/dev/null".into();
        }
        let begins = log.metadata().map_or(0, |about| about.len());
        let started = self.begin(part, chosen, &log)?;
        let by = match &started {
            Started::Child(pid) => format!("process {pid}"),
            Started::Job(label) => format!("launchd's job {label}"),
            Started::Unit => format!("systemd's unit {}", self.system.names.unit),
        };
        let mut there_is_one = false;
        let mut ask_at = Instant::now() + Duration::from_millis(300);
        loop {
            let found = self.look(part, &mut vec![])?;
            let now = Instant::now();
            let is_over = now >= self.until;
            // (a child is asked about for nothing, and the system's programs take their time)
            if matches!(started, Started::Child(_)) || found.is_some() || is_over || now >= ask_at {
                ask_at = now + Duration::from_millis(500);
                match (self.now(&started), &found) {
                    (Now::Runs(pid), Some(found)) => there_is_one = found.pid.as_raw_nonzero().get() != pid,
                    (Now::Ended { .. }, Some(_)) | (Now::Ended { code: Some(THERE_IS_ONE), .. }, _) => there_is_one = true,
                    (Now::Ended { how, .. }, None) => return Err(format!("{name} of {} was started ({by}), but it ended at once ({how}). {}", chosen.name, self.said(&started, &log, begins))),
                    _ => {}
                }
            }
            if let Some(found) = found {
                let who = if matches!(started, Started::Child(_)) { by } else { format!("process {}, {by}", found.pid) };
                (self.say)(if there_is_one { format!("{name} runs already (process {})", found.pid) } else { format!("started {name} of {} ({who})", chosen.name) });
                return Ok(());
            }
            if is_over && there_is_one {
                let who = lock::signed_by(&part.lock(&self.place, self.data)).map(|pid| format!(" (process {pid})")).unwrap_or_default();
                let sessions = if part == Part::Holder { ", and its sessions with it" } else { "" };
                return Err(format!("{name} runs already{who}, but doesn't answer. Try again; if it stays so, end that process{sessions}"));
            }
            if is_over {
                return Err(format!("{name} of {} was started ({by}), but doesn't answer yet. It goes on, and may only need more time. {}", chosen.name, self.said(&started, &log, begins)));
            }
            std::thread::sleep(Duration::from_millis(10));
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
    fn begin(&mut self, part: Part, chosen: &Chosen, log: &Path) -> Result<Started, String> {
        let program = match part {
            Part::Holder => &chosen.holder,
            Part::Core => &chosen.core,
        };
        let arguments: [&OsStr; 5] = [part.word().as_ref(), "--run".as_ref(), self.run.as_ref(), "--data".as_ref(), self.data.as_ref()];
        let names = self.system.names;
        let mut lost = "";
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
                    match systemd::start_unit(self.system, systemctl, self.until) {
                        Ok(()) => return Ok(Started::Unit),
                        Err(why) => (self.say)(format!("systemd doesn't start {}: {why}", names.unit)),
                    }
                }
                if part == Part::Holder {
                    lost = ". It and its sessions can end when you log out";
                }
                let name = format!("{}{}", if part == Part::Holder { names.holder_scopes } else { names.core_scopes }, random()?);
                match self.in_scope(systemd_run, &name, program, &arguments, log) {
                    Ok(pid) => return Ok(Started::Child(pid)),
                    Err(why) => why,
                }
            }
        };
        (self.say)(format!("{} is started directly, since the system refused: {refused}{lost}", part.name()));
        self.directly(program, &arguments, log).map(Started::Child).map_err(|e| format!("{} can't be started: {}: {e}", part.name(), program.display()))
    }

    fn directly(&self, program: &Path, arguments: &[&OsStr], log: &Path) -> std::io::Result<Pid> {
        let nothing = File::options().read(true).write(true).open("/dev/null")?;
        let log = open_log(log);
        let output = log.as_ref().unwrap_or(&nothing);
        let environment = self.system.environment();
        let environment: Vec<_> = environment.iter().map(|(name, value)| (*name, value.as_os_str())).collect();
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

/// Waits until then to be the only one who has this lock.
pub(crate) fn only_one(path: &Path, until: Instant) -> Result<File, String> {
    match lock::take(path, until) {
        Ok(Some(file)) => Ok(file),
        Ok(None) => Err(format!("another process has {}", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Opens a log, to write at its end or to read. Through no link, and nothing but a file, which can't hold anybody up.
fn open_log(path: &Path) -> std::io::Result<File> {
    let file = File::options().read(true).append(true).create(true).mode(0o600).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(std::io::Error::other("it isn't a file")) }
}

/// The last line that was written to a log since it was so long, but for what every panic says at its end.
fn last_words(log: &Path, since: u64) -> Option<String> {
    const MOST: u64 = 4096;
    let mut file = open_log(log).ok()?;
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

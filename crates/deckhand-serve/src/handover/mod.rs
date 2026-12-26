//! A version that was just chosen gets its trial, and whatever becomes of it, a core that works is there afterwards.
//!
//! **Only the current version is ever started,** by a launch, by the session holder and by systemd. While another one is on trial
//! ([`Choice::trial`]), a core of the current one gives it its place before it has done anything else: it looks whether that one
//! can work here, has the holder watch, counts, and becomes it (`execve`), with its lock and its link to the holder open. So there
//! are never two, and nobody has given up anything yet. However the new one ends then, whoever starts a core starts the current
//! one, and that sees how often it was tried.
//!
//! The new one is watched by a thread of its own ([`judge()`]). It becomes the current one by having answered for a minute. If
//! it hangs, that ends it, and nothing else.

mod judge;

use std::{
    convert::Infallible,
    ffi::CString,
    fs::File,
    io::{self, ErrorKind},
    mem::{self, ManuallyDrop},
    os::{
        fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

use deckhand_holder_wire::{
    Moment, Versions,
    attach::Attaching,
    frame::{Broken, Frame, measure},
    limits::{DATA_MAX, HEADER_BYTES, WIRE},
    message::{Supervise, ToCore, ToHolder},
};
use deckhand_os::{
    framed::{Framed, Unreadable},
    lock, machine,
    places::{self, CORE_SOCKET, Cores, run_v2},
    poll, process,
};

use crate::{
    holder::{FIRST, Not, looks},
    io::logs,
    launch::system::System,
    versions::{
        self,
        trial::{self, Step, ask},
    },
};
pub use judge::{LIMITS, Limits};
use judge::{Verdict, judge};

/// Where the new core finds what it is handed. **This never changes:** each is another version than the one before it.
const LOCK_AT: RawFd = 3;
const LINK_AT: RawFd = 4;
/// By these the system, or somebody who runs `kill`, wants a core to end.
pub const TO_END: [i32; 2] = [libc::SIGTERM, libc::SIGINT];
/// So long a version may take to say what it is. Somebody waits for a core, so one that is slower is tried another time.
const SAYS_WITHIN: Duration = Duration::from_secs(10);
/// How long until it is tried again to write down that a version works. It works all the same.
const FIRST_PAUSE: Duration = Duration::from_secs(1);
const PAUSE_MOST: Duration = Duration::from_secs(60);

/// What a core that was this process until now has handed on: its lock, and its link to the holder, on which that watches until
/// this one has a link of its own. `None`: nobody has.
pub fn handed_on(data: &Path) -> Option<(File, Option<OwnedFd>)> {
    let take = |at: RawFd| {
        // SAFETY: it only asks whether something is open there. Nothing here has opened anything yet, so whatever it is has no other
        // owner.
        unsafe { (libc::fcntl(at, libc::F_GETFD) != -1).then(|| OwnedFd::from_raw_fd(at)) }
    };
    let lock = take(LOCK_AT).filter(|lock| lock::is_at(lock, &places::data_v2(data)) && lock::is_ours(lock))?;
    Some((lock.into(), take(LINK_AT)))
}

/// Why the current version serves though another one is on trial.
enum Stays {
    Not(trial::Not),
    /// It was counted, and then this process couldn't become it. That is a death like any other.
    Dies(String),
}
impl From<String> for Stays {
    fn from(why: String) -> Self {
        Self::Not(trial::Not::Now(why))
    }
}

/// For a core that has its lock and has begun nothing else. If another version is on trial, this process becomes
/// that, and this never comes back. If it does, this core serves. An error: it can't, and ends.
pub fn gives_its_place(system: &System, run: &Path, data: &Path, lock: &File) -> Result<(), String> {
    let cores = Cores::of(data);
    let choice = cores.choice().ok().flatten();
    let Some(choice) = choice.filter(|choice| versions::that_is_this(data).as_ref() == Some(&choice.current)) else { return Ok(()) };
    let Some(version) = choice.on_trial() else { return Ok(()) };
    let Err(why) = becomes(system, run, data, version, lock);
    let (step, why) = match why {
        Stays::Dies(why) => return Err(why),
        Stays::Not(trial::Not::Now(why)) => (None, why),
        Stays::Not(trial::Not::Runs(why)) => (Some(Step::Starts), why),
        Stays::Not(trial::Not::Ever(why)) => (Some(Step::CantWork), why),
    };
    logs::say(&format!("version {version} is on trial, but {} serves: {why}", choice.current));
    if let Some(Err(why)) = step.map(|step| trial::does(data, version, step)) {
        logs::say(&format!("that can't be written down, so it is tried again: {why}"));
    }
    Ok(())
}

fn becomes(system: &System, run: &Path, data: &Path, version: &str, lock: &File) -> Result<Infallible, Stays> {
    let cores = Cores::of(data);
    let about = ask(&cores, version, SAYS_WITHIN).map_err(Stays::Not)?;
    let never = |why: String| Err(Stays::Not(trial::Not::Ever(why)));
    if about.store != deckhand_files::sqlite::rows::STEPS {
        return never("it stores things in another way, and this version couldn't read them after it".into());
    }
    let program = cores.program(version, places::CORE);
    // (it stays open for as long as this process lives, also if this core serves then: the holder would take its end for a crash)
    let link = ManuallyDrop::new(is_watched(system, run, data, &program)?);
    if let Some((_, wire)) = &*link
        && about.holder_wire.shared(Versions { oldest: *wire, newest: *wire }).is_none()
    {
        return never(format!("it can't speak with the session holder that is there (version {wire} of its language)"));
    }
    let text = |text: &Path| CString::new(text.as_os_str().as_bytes()).map_err(|e| e.to_string());
    let words = ["serve", "--run", "", "--data", "", "--goes-on"].map(Path::new);
    let words = [&program, words[0], words[1], run, words[3], data, words[5]].map(text).into_iter().collect::<Result<Vec<_>, _>>()?;
    let pointers: Vec<_> = words.iter().map(|word| word.as_ptr()).chain([std::ptr::null()]).collect();

    // From here on a word to end waits for the one that comes, which gives its chance back
    TO_END.into_iter().for_each(process::hold_back);
    match trial::does(data, version, Step::Starts) {
        Ok(true) => {}
        not => {
            TO_END.into_iter().for_each(process::let_through);
            return Err(not.err().unwrap_or_else(|| "something else was chosen just now".into()).into());
        }
    }
    // SAFETY: system calls without conditions, but for `execv`: its list ends with a null, and all that it points to lives here.
    // Everything that this process has open closes then, but for the two that get a number here: whatever had that is closed by it,
    // and isn't used any more, since this process ends if it comes back.
    let error = unsafe {
        // (it ends the new one if that hangs before it can judge itself)
        libc::alarm(system.trial.answers_within.as_secs().max(1) as libc::c_uint);
        let above = |fd: RawFd| libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, LINK_AT + 1);
        let [lock, link] = [Some(lock.as_raw_fd()), link.as_ref().map(|(link, _)| link.as_fd().as_raw_fd())].map(|fd| fd.map(above));
        if libc::dup2(lock.unwrap_or(-1), LOCK_AT) != -1 && link.is_none_or(|link| libc::dup2(link, LINK_AT) != -1) {
            libc::execv(pointers[0], pointers.as_ptr());
        }
        io::Error::last_os_error()
    };
    Err(Stays::Dies(format!("version {version} is on trial, but {} can't be started: {error}", program.display())))
}

/// Has a holder watch: if whoever has this link goes without a word, it starts the current core. It is told the name of the program
/// that comes, so what another one did doesn't count against it. With the version that both speak. `None`: there is no holder, and
/// none can be started. (That may be what the new version mends.) An error: one is there, or may be, and can't be used.
fn is_watched(system: &System, run: &Path, data: &Path, program: &Path) -> Result<Option<(Framed, u32)>, String> {
    let until = Instant::now() + FIRST;
    let system = System { limit: FIRST.min(system.limit), ..system.clone() };
    let there = match looks(system, run.into(), data.into(), None)(true, &mut |line| logs::say(&line)) {
        Ok(there) => there.ok_or("there is no session holder")?,
        Err(Not::IsNone(why)) => {
            logs::say(&format!("there is no session holder that could watch over the next core: {why}"));
            return Ok(None);
        }
        Err(Not::IsAway(why)) => return Err(why),
    };
    let odd = |what: &str| format!("the session holder {what}");
    let clock = || Moment(machine::awake());
    let mut link = Framed::new(there.link, HEADER_BYTES, HEADER_BYTES + DATA_MAX, HEADER_BYTES + DATA_MAX).map_err(|e| e.to_string())?;
    let say = |link: &mut Framed, words: ToHolder<'_>| {
        let mut frame = vec![];
        words.put(&mut frame).map_err(|why| why.1.to_string())?;
        // (so little always goes at once)
        if link.outgoing.add(&frame) && link.flush().is_ok_and(|all| all) { Ok(()) } else { Err(odd("doesn't read what it is told")) }
    };
    say(&mut link, ToHolder::Hello { wire: WIRE, secret: None })?;
    let (mut attaching, mut wire) = (Attaching::new(WIRE, clock()), None);
    loop {
        match link.fill() {
            Ok(0) => return Err(odd("has closed the link")),
            Ok(_) => {}
            Err(e) if [ErrorKind::WouldBlock, ErrorKind::Interrupted].contains(&e.kind()) => {
                let left = until.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(odd("doesn't answer"));
                }
                poll::wait(&[poll::Want { name: (), fd: link.as_fd(), read: true, write: false }], Some(left)).map_err(|e| e.to_string())?;
                continue;
            }
            Err(e) => return Err(odd(&format!("can't be heard: {e}"))),
        }
        let Some(message) = link.next(|header| measure(header).map_err(|Broken| Unreadable::TooLong)).map_err(|_| odd("says what is no message"))? else { continue };
        let frame = Frame::parse(message.bytes, message.descriptor.is_some());
        let said = frame.as_ref().ok().and_then(|frame| ToCore::read(frame).ok()).ok_or_else(|| odd("says what is no message"))?;
        match (wire, said) {
            (Some(wire), ToCore::Supervision(_)) => return Ok(Some((link, wire))),
            (Some(_), _) => {}
            (None, said) => {
                if let Some(attached) = attaching.take(said, clock()).map_err(|why| odd(&format!("doesn't let this core in: {why:?}")))? {
                    wire = Some(attached.wire);
                    say(&mut link, ToHolder::Supervise(Supervise::Watch { program: program.to_str().ok_or("its path isn't text")? }))?;
                }
            }
        }
    }
}

/// The trial that this core is on.
#[derive(Clone)]
pub struct Trial(Arc<Its>);
struct Its {
    data: PathBuf,
    version: String,
    /// It is written down how it went, or nobody has to. Whoever writes that has this, so an end of the core waits for it, or comes
    /// first.
    is_over: Mutex<bool>,
}

impl Trial {
    /// If this core's version is on trial, this watches over it from now on. `goes_on`: the current one gave it its place, and an
    /// alarm goes with that, which ends as soon as somebody is there to judge.
    pub fn begins(system: &System, run: &Path, data: &Path, goes_on: bool) -> Result<Option<Self>, String> {
        let on_trial = || Cores::of(data).choice().ok()??.trial.map(|trial| trial.version);
        let Some(version) = versions::that_is_this(data).filter(|version| goes_on || on_trial().as_ref() == Some(version)) else { return Ok(None) };
        let trial = Self(Arc::new(Its { data: data.into(), version, is_over: Mutex::default() }));
        let (watches, limits, socket) = (trial.clone(), system.trial, run_v2(run).join(CORE_SOCKET));
        thread::Builder::new().name("trial".into()).spawn(move || watches.watches(&socket, limits)).map_err(|e| format!("there can be no more threads: {e}"))?;
        Ok(Some(trial))
    }

    /// The thread's whole life.
    fn watches(&self, socket: &Path, limits: Limits) {
        let Its { data, version, is_over } = &*self.0;
        // SAFETY: a system call without conditions.
        unsafe { libc::alarm(0) };
        if judge(socket, limits) == Verdict::Hangs {
            logs::say(&format!("version {version} is on trial, and hasn't answered for {:?}, so it is ended", limits.answers_within));
            // SAFETY: it ends this process at once, also while its first thread hangs in the system, where no signal does that on a
            // Mac. Nothing of the core's is done any more, as if it was killed.
            unsafe { libc::_exit(1) }
        }
        let mut pause = FIRST_PAUSE;
        loop {
            let mut is_over = is_over.lock().expect("nobody breaks off with it");
            if *is_over {
                return;
            }
            match trial::does(data, version, Step::Works) {
                Ok(_) => return *is_over = true, // (or something else was chosen by now)
                Err(why) => logs::say(&format!("version {version} works, but that can't be written down yet: {why}")),
            }
            drop(is_over);
            thread::sleep(pause);
            pause = (pause * 2).min(PAUSE_MOST);
        }
    }

    /// It has ended as it was told to, and still has its lock. If nobody knows by now whether it works, this was no try.
    pub fn ends_well(&self) {
        let Its { data, version, is_over } = &*self.0;
        let mut is_over = is_over.lock().expect("nobody breaks off with it");
        if !mem::replace(&mut *is_over, true)
            && let Err(why) = trial::does(data, version, Step::StartedForNothing)
        {
            logs::say(&format!("that version {version} was only told to end can't be written down, so it has a chance less: {why}"));
        }
    }
}

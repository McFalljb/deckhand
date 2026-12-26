//! A version that was just chosen gets its trial, and whatever becomes of it, a core that works is there afterwards.
//!
//! **Only the current version is ever started,** by a launch, by the session holder and by systemd. While another one is on trial
//! ([`Choice::trial`]), a core of the current one gives it its place before it has done anything else: it looks whether that one
//! can work here, has the holder watch, counts, and becomes it (`execve`), with its lock and its link to the holder open. So there
//! are never two, and nobody has given up anything yet. However the new one ends then, whoever starts a core starts the current
//! one, and that sees how often it was tried.
//!
//! A core that serves already does the same, once nothing is in the way ([`way`]).
//!
//! The new one is watched by a thread of its own ([`judge()`]). It becomes the current one by having answered for a minute. If
//! it hangs, that ends it, and nothing else.

mod judge;
mod way;

use std::{
    ffi::{CString, OsStr},
    fs::File,
    io, mem,
    os::{
        fd::{AsRawFd, FromRawFd, OwnedFd, RawFd},
        unix::ffi::OsStrExt,
    },
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc::channel},
    thread,
    time::{Duration, Instant},
};

use deckhand_files::sqlite::rows;
use deckhand_os::{
    fd, lock,
    places::{self, CORE_SOCKET, Cores, run_v2},
    process,
};

use crate::{
    holder::{self, FIRST, looks},
    io::logs,
    launch::system::System,
    link::Links,
    serve::look_again,
    versions::{
        self,
        trial::{self, About, Not, Step, ask},
    },
};
pub use judge::{LIMITS, Limits};
use judge::{Verdict, judge};
pub(crate) use way::At;
pub use way::{GivesWay, HAS_ENDED, NOT_YET};

/// Where the new core finds what it is handed. **This never changes:** each is another version than the one before it.
const LOCK_AT: RawFd = 3;
const LINK_AT: RawFd = 4;
/// What a core hears: by the first two the system, or somebody who runs `kill`, wants it to end. By the last one a launch says that
/// another version may have been chosen.
pub const HEARS: [i32; 3] = [libc::SIGTERM, libc::SIGINT, libc::SIGHUP];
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

/// For a core that has its lock and has begun nothing else. If another version is on trial, this process becomes that, and this
/// never comes back. If it does, this core serves. An error: it was counted, and this process couldn't become it. That is a death
/// like any other, so this one ends. What is left of the time to wait for a holder ([`FIRST`]), and what it knows of the next one.
pub(crate) fn gives_its_place(system: &System, run: &Path, data: &Path, lock: &File) -> Result<(Duration, At), String> {
    let mut left = FIRST;
    let choice = Cores::of(data).choice().ok().flatten().filter(|choice| versions::that_is_this(data).as_ref() == Some(&choice.current));
    let Some((choice, version)) = choice.as_ref().and_then(|choice| Some((choice, choice.on_trial()?))) else { return Ok((left, At::Rests(String::new()))) };
    let not = match comes(system, run, data, version, &mut left) {
        Ok((words, link)) => {
            let error = becomes(&words, lock, link, system.trial.answers_within, None);
            return Err(format!("version {version} is on trial, but can't be started: {error}"));
        }
        Err(not) => not,
    };
    HEARS.into_iter().for_each(process::let_through);
    logs::say(&format!("version {version} is on trial, but {} serves: {}", choice.current, turns_down(data, version, not)));
    // (as if it was asked just now, so that isn't done again if it is still the one that was chosen)
    let (tell, answer) = channel();
    let _ = tell.send(Err("it couldn't when this core began".to_string().into()));
    Ok((left, At::Asks(version.into(), answer)))
}

/// Writes down what it costs that version that it can't come. Why, for the log.
fn turns_down(data: &Path, version: &str, Not { why, costs }: Not) -> String {
    match costs.map(|step| trial::does(data, version, step)) {
        Some(Err(e)) => format!("{why} (that can't be written down, so it is tried again: {e})"),
        _ => why,
    }
}

/// Whether that version can take the place of a core of this one at all, as far as it can say so itself within this time.
fn can_come(cores: &Cores, version: &str, within: Duration) -> Result<About, Not> {
    let about = ask(cores, version, within)?;
    if about.store == rows::STEPS { Ok(about) } else { Err(Not::ever("it stores things in another way, and this version couldn't read them after it".into())) }
}
/// The program of that version, and what it is told.
fn words(run: &Path, data: &Path, version: &str) -> Result<Vec<CString>, String> {
    let program = Cores::of(data).program(version, places::CORE);
    let words: [&OsStr; 7] = [program.as_ref(), "serve".as_ref(), "--run".as_ref(), run.as_ref(), "--data".as_ref(), data.as_ref(), "--goes-on".as_ref()];
    words.into_iter().map(|word| CString::new(word.as_bytes()).map_err(|e| e.to_string())).collect()
}

/// Whether that version can take this one's place. If so, the holder watches and it is counted, and there is no way back from
/// that: its program and what that is told, and the link to the holder.
fn comes(system: &System, run: &Path, data: &Path, version: &str, left: &mut Duration) -> Result<(Vec<CString>, Option<RawFd>), Not> {
    let cores = Cores::of(data);
    let about = can_come(&cores, version, SAYS_WITHIN)?;
    let words = words(run, data, version)?;

    // From here on a word to end waits: for the one that comes, which gives its chance back, or until it is clear that none does
    HEARS.into_iter().for_each(process::hold_back);
    // The holder is told the name of the program that comes, so what another one did doesn't count against it
    let links = Links::new().map_err(|e| e.to_string())?;
    let link = holder::Link::new(looks(system.clone(), run.into(), data.into(), None), &links, cores.program(version, places::CORE).to_str().map(str::to_owned));
    let begins = Instant::now();
    let there = link.watches_the_next(*left);
    *left = left.saturating_sub(begins.elapsed());
    link.notes().iter().for_each(|line| logs::say(line));
    let there = there?;
    match there {
        Some(wire) => about.speaks(wire)?,
        // (that may be what the new version mends)
        None => logs::say("there is no session holder that could watch over the next core"),
    }
    trial::counts(data, version)?;
    Ok((words, link.link()))
}

/// If this comes back, that went wrong, and nothing that this process has open is what it was.
/// `files`: how many it may have open at first, if this one may have more than it was given.
fn becomes(words: &[CString], lock: &File, link: Option<RawFd>, within: Duration, files: Option<u64>) -> io::Error {
    let pointers: Vec<_> = words.iter().map(|word| word.as_ptr()).chain([std::ptr::null()]).collect();
    // SAFETY: system calls without conditions, but for `execv`: its list ends with a null, and all that it points to lives here.
    // Everything that this process has open closes then, but for the two that get a number here: whatever had that is closed by it,
    // and isn't used any more, since this process ends if it comes back.
    unsafe {
        // (it ends the new one if that hangs before it can judge itself)
        libc::alarm(within.as_secs().max(1) as libc::c_uint);
        let above = |fd: RawFd| libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, LINK_AT + 1);
        let (lock, link) = (above(lock.as_raw_fd()), link.map(above));
        if link.is_none() {
            libc::close(LINK_AT); // (whatever has that number would be taken for a link)
        }
        if libc::dup2(lock, LOCK_AT) != -1 && link.is_none_or(|link| libc::dup2(link, LINK_AT) != -1) {
            let _ = files.map(fd::may_open_only); // (last of all: these numbers can be above that)
            libc::execv(pointers[0], pointers.as_ptr());
        }
        io::Error::last_os_error()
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
        let Some(version) = versions::that_is_this(data).filter(|version| goes_on || on_trial().as_ref() == Some(version)) else {
            return if goes_on { Err("nobody can say whether this version works: it isn't installed".into()) } else { Ok(None) };
        };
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
                Ok(_) => {
                    *is_over = true; // (or something else was chosen by now)
                    return look_again();
                }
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

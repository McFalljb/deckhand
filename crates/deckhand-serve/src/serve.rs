//! `serve`: a core made of the real world ([`crate::io`]), of real links ([`crate::link`]) and of the one to the session holder
//! ([`crate::holder`]).

use std::{
    path::{Path, PathBuf},
    ptr,
    sync::atomic::{AtomicBool, AtomicPtr, Ordering},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        Setup,
        io::{Found, Storage},
    },
    model::place::Place,
};
use deckhand_files::credentials::Places;
use deckhand_holder_wire::{Moment, message::Leave};
use deckhand_os::{
    fd, machine,
    places::{CORE, CORE_SOCKET, Choice, Cores, run_v2},
    process,
    wake::Waker,
};
use deckhand_protocol::{
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
};
use deckhand_release::Target;

use crate::{
    handover::{self, At, GivesWay, HEARS, Trial},
    holder::{self, First},
    io::{World, files::users_trash, logs, logs::Logs, store::Store, workers::Workers},
    launch::{
        system::{Manager, System},
        systemd::{self, Linger},
    },
    link::{self, Around, End, Instead, Parts},
    versions::{VERSION, that_is_this},
};

/// So long the beginning of a core waits for systemd's word on what a logout ends.
const LINGER_WAIT: Duration = Duration::from_secs(1);

/// So many files a core may have open, if the system lets it: launchd begins with 256. As in v1.
const FILES: u64 = 10_240;

/// One life of a core, in this process.
///
/// **It begins in this order:** the lock · if another version is on trial, this process becomes that one
/// ([`handover::gives_its_place`]) · the store is read, and nothing is written · the holder is looked for, and says what it has ·
/// whether the store is the one that the holder was told of last · the core, whose first commit is the first thing that it changes ·
/// `core.sock` · the holder's watch. Killed anywhere on the way, it leaves everything as the next one needs it.
///
/// `goes_on`: this process was the core before this one until now, and handed on its lock ([`handover::handed_on`]).
pub fn serve(system: &System, run: &Path, data: &Path, goes_on: bool) -> Result<End, String> {
    // (whoever was told to end while it became this one has left that to this one)
    process::reset_signals_but(if goes_on { &HEARS } else { &[] });
    process::ignore_broken_pipes();
    // (its link to the holder stays open for as long as this process lives: only a newer link ends it without a crash)
    let (lock, _link) = if goes_on {
        handover::handed_on(data).ok_or("nobody has handed on a core's lock to this one")?
    } else {
        let Some(lock) = link::the_lock(data)? else { return Ok(End::ThereIsOne) };
        (lock, None)
    };
    let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
    logs::mistakes_say_where();
    let (waits, at) = if goes_on { (holder::FIRST, At::Rests(String::new())) } else { handover::gives_its_place(system, run, data, &lock)? };
    let trial = Trial::begins(system, run, data, goes_on)?;
    let files = fd::may_open(FILES).unwrap_or_default(); // (with fewer it can still do its work)
    link::serve(run, lock, |links| {
        tell_the_loop_of_signals(links.waker());
        let ends_well = || trial.iter().for_each(Trial::ends_well);
        let about = about(system, run, data)?;
        let mut store = Store::of(data);
        let found = store.load()?;
        let holder = holder::Link::new(holder::looks(system.clone(), run.into(), data.into(), files), links, to_watch(data));
        let marked = match holder.first(waits, was_told_to_end, |most, want| links.wait(most, want)).map_err(|e| format!("nothing can be waited for: {e}"))? {
            First::Goes(marked) => marked,
            First::Reserved => {
                ends_well();
                return Err(Instead::Leaves(holder));
            }
            First::ToldToEnd => {
                ends_well();
                holder.leave(Some(Leave::Stay), None);
                return Err(Instead::Leaves(holder));
            }
        };
        let home = system.account.as_ref().map(|account| account.home.clone());
        // (where else a harness keeps its sign-in, only the user's shell knows, which nobody has asked yet)
        let trash = users_trash(home.as_deref());
        let workers = Workers::new(Places { home, data: data.into(), ..Places::default() }, trash, links.waker());
        let found = Some(Found { marked, ..found });
        let world = World { store, found, workers: workers.clone(), logs: Logs::new(data, run), bus: links.clone(), holder: holder.clone() };
        let ends = workers.clone();
        let (limits, waker, this) = (system.trial, links.waker(), that_is_this(data));
        let gives_way = Some(GivesWay { limits, run: run.into(), data: data.into(), this, holder: holder.clone(), workers: workers.clone(), waker, files, trial, at });
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup { window, ..about }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(move || workers.take()), is_told_to_end: Box::new(was_told_to_end), gives_way, holder: Some(holder) },
            last: Box::new(move |within| ends.end(within)),
        })
    })
}

/// The program that the holder is told to watch. If this core serves though another version has a chance left, it goes on being that
/// one: with two names in turn the holder would begin to count anew each time, and never give up.
fn to_watch(data: &Path) -> Option<String> {
    let cores = Cores::of(data);
    let on_trial = cores.choice().ok().flatten().and_then(|choice| choice.on_trial().map(|version| cores.program(version, CORE)));
    on_trial.or(std::env::current_exe().ok()).and_then(|program| program.into_os_string().into_string().ok())
}

static IS_TOLD_TO_END: AtomicBool = AtomicBool::new(false);
/// Another version may have been chosen. A core that begins looks once by itself, so nothing is lost that was said before.
static IS_TO_LOOK: AtomicBool = AtomicBool::new(true);
static WAKER: AtomicPtr<Waker> = AtomicPtr::new(ptr::null_mut());

/// The system wants this process to end, or somebody who runs `kill`; or a launch wants it to look at what is chosen. Before this is called
/// it ends right there, and nobody has heard of it yet; or, if it took the place of another core, that waits until now.
fn tell_the_loop_of_signals(waker: Waker) {
    extern "C" fn told(signal: libc::c_int) {
        if signal == libc::SIGHUP {
            return look_again();
        }
        IS_TOLD_TO_END.store(true, Ordering::SeqCst);
        wake();
    }
    WAKER.store(Box::into_raw(Box::new(waker)), Ordering::SeqCst);
    let told: extern "C" fn(libc::c_int) = told;
    for signal in HEARS {
        // SAFETY: the handler only does what a handler may.
        unsafe { libc::signal(signal, told as libc::sighandler_t) };
        process::let_through(signal);
    }
}
/// (A signal's handler may do this.)
fn wake() {
    // SAFETY: it points to a waker that is never freed, or to nothing. `Waker::wake` may be called in a handler.
    if let Some(waker) = unsafe { WAKER.load(Ordering::SeqCst).as_ref() } {
        waker.wake();
    }
}
pub(crate) fn was_told_to_end() -> bool {
    IS_TOLD_TO_END.load(Ordering::SeqCst)
}
/// Has the loop look at what is chosen in its next round.
pub(crate) fn look_again() {
    IS_TO_LOOK.store(true, Ordering::SeqCst);
    wake();
}
pub(crate) fn is_to_look() -> bool {
    IS_TO_LOOK.swap(false, Ordering::SeqCst)
}

/// The version that didn't work here, as a person knows it: without the hash that its folder has. `this`: the one that serves.
/// (From its last start on it looks like one that didn't work.)
pub(crate) fn failed_version(choice: &Choice, this: Option<&str>) -> Option<Line> {
    let (version, _) = choice.has_failed().filter(|version| Some(*version) != this)?.rsplit_once('-')?;
    Some(Line::cleaned(version))
}
/// `TMPDIR`, as it is said and as it is.
fn temporary(said: PathBuf) -> Vec<Place> {
    let real = said.canonicalize().ok();
    [Some(said), real].into_iter().flatten().filter_map(|path| Place::new(path.to_str()?).ok()).collect()
}
/// The home folder as it is, since so are the folders of all projects, and as it is said if that is a link.
fn home(said: &Path) -> Option<(Place, Option<Place>)> {
    let place = |path: &Path| Place::new(path.to_str()?).ok();
    let real = place(&said.canonicalize().unwrap_or_else(|_| said.into()))?;
    let said = place(said).filter(|said| *said != real);
    Some((real, said))
}
/// What a core says of itself. (Its window's token isn't made yet.)
fn about(system: &System, run: &Path, data: &Path) -> Result<Setup, String> {
    let account = system.account.as_ref().ok_or("the system has no account for this user, so nobody knows where their files are")?;
    let (home, home_said) = home(&account.home).ok_or_else(|| format!("{} can't be a home", account.home.display()))?;
    let own = data.to_str().and_then(|data| Place::new(data).ok()).ok_or_else(|| format!("{} can't hold Deckhand's data", data.display()))?;
    let target = Target::HERE.map(|target| target.to_string()).unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    let (os, arch) = target.split_once('-').expect("each has both");
    let (version, choice) = (that_is_this(data), Cores::of(data).choice().ok().flatten());
    let socket = run_v2(run).join(CORE_SOCKET);
    let socket = socket.to_str().ok_or_else(|| format!("{} isn't text", socket.display()))?;
    let lingers = |loginctl: &Path| matches!(systemd::linger(system, loginctl, Instant::now() + LINGER_WAIT), Linger::On);
    Ok(Setup {
        home,
        data: own,
        home_said,
        name: Line::cleaned(machine::name().as_deref().unwrap_or("this machine")),
        os: Line::cleaned(os),
        arch: Line::cleaned(arch),
        version: Some(Line::cleaned(VERSION)),
        managed: version.is_some(),
        // (and whenever that may have changed it hears so: `GivesWay::looks`)
        failed_version: choice.as_ref().and_then(|choice| failed_version(choice, version.as_deref())),
        is_tried: choice.zip(version.as_ref()).is_some_and(|(choice, version)| choice.is_tried(version)),
        installed: version.map(|version| Line::cleaned(&version)),
        temporary: temporary(std::env::temp_dir()),
        socket: Place::new(socket).map_err(|_| format!("{socket} can't be a socket"))?,
        boot: machine::this_start().map_err(|e| e.to_string())?,
        runs_without_login: matches!(&system.manager, Manager::Systemd { loginctl, .. } if lingers(loginctl)),
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
    })
}

#[cfg(test)]
mod tests {
    use deckhand_files::programs;
    use deckhand_os::places::{CHANCES, CHOICE, CHOSEN, Trial as Tried};

    use super::*;

    #[test]
    fn a_version_that_failed_is_named_as_a_person_knows_it() {
        let [one, two] = ["1.0.0-0123456789ab", "2.0.0-beta.1-ba9876543210"].map(String::from);
        let failed = Choice { current: one.clone(), previous: None, turned_away: None, trial: Some(Tried { version: two.clone(), tries: CHANCES }) };
        assert_eq!(failed_version(&failed, Some(&one)), Some(Line::cleaned("2.0.0-beta.1")));
        assert_eq!(failed_version(&failed, Some(&two)), None, "it runs just now, and nobody knows yet");
        assert_eq!(failed_version(&Choice { turned_away: Some(two.clone()), ..failed.clone() }, Some(&one)), None, "the user turned away from it");
        assert_eq!(failed_version(&Choice { trial: Some(Tried { version: two, tries: 1 }), ..failed }, Some(&one)), None, "it has a chance left");
    }
    /// Also if it was turned down just before, when this core began: nobody asks it again.
    #[test]
    fn a_core_knows_from_its_beginning_which_version_failed() {
        let folder = tempfile::tempdir().unwrap();
        let cores = Cores::of(folder.path());
        cores.make().unwrap();
        let trial = Some(Tried { version: "2.0.0-ba9876543210".into(), tries: CHANCES });
        let choice = Choice { current: "1.0.0-0123456789ab".into(), previous: None, turned_away: None, trial };
        let links: Vec<_> = choice.links().into_iter().filter_map(|(name, version)| Some((name, format!("../{}", version?)))).collect();
        let next = programs::links(cores.folder(), CHOICE, &links).unwrap();
        programs::switch(&cores.folder().join(CHOSEN), next.as_ref()).unwrap();
        // (no program of the system's is asked anything)
        let system = System { manager: Manager::Launchd { launchctl: "/nowhere".into() }, ..System::here() };
        assert_eq!(about(&system, folder.path(), folder.path()).unwrap().failed_version, Some(Line::cleaned("2.0.0")));
    }
    /// v1's `wt_homes`: what is above either of them is above the home folder.
    #[test]
    fn a_home_folder_that_is_a_link_is_known_by_both_its_names() {
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().canonicalize().unwrap().join("data/ada"), folder.path().join("home"));
        std::fs::create_dir_all(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let place = |path: &Path| Place::new(path.to_str().unwrap()).unwrap();
        assert_eq!(home(&link), Some((place(&real), Some(place(&link)))));
        assert_eq!(home(&real), Some((place(&real), None)));
        let away = folder.path().join("away");
        assert_eq!(home(&away), Some((place(&away), None)), "it can come later");
    }
    /// v1's `tidy_paths`: a project there can have been written down by either name.
    #[test]
    fn the_temporary_folder_is_known_by_both_its_names() {
        let folder = tempfile::tempdir().unwrap();
        let (real, link) = (folder.path().canonicalize().unwrap().join("real"), folder.path().join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let known = temporary(link.clone());
        assert_eq!(known, [link, real].map(|path| Place::new(path.to_str().unwrap()).unwrap()));
    }
}

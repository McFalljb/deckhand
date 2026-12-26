//! The installed cores: `<data>/v2/core/<version>-<hash>/`, one folder for each, with everything that belongs to it, and the
//! link to the choice of the one that is started ([`Choice`]).
//!
//! The hash is of every file in the folder. So a folder's name tells whether it is still what was installed, and the same core
//! is never installed twice.

pub mod trial;
mod unused;

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::File;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_files::package::FileList;
use deckhand_files::programs::{self, Part};
use deckhand_files::read::Of;
use deckhand_files::tree::{TreeLimits, is_unfinished, remove_within};
use deckhand_os::places::{self, Choice, Cores};
use deckhand_os::{lock, process};
use deckhand_trust::secframework::{NotForked, check_file};
use deckhand_trust::{CORE_IDS, Decision};
use rustix::process::Pid;

use crate::launch::system::{Manager, System};
use crate::launch::systemd;

pub use unused::{Users, remove_unused};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Without one of these a core can't do what it is there for.
const PROGRAMS: [&str; 4] = [places::CORE, places::HOLDER, "deckhand", "deckhand-plugin-host"];
const INTEGRATIONS: [&str; 3] = ["pi", "claude-code", "copilot"];

/// Several times what a core has.
const LIMITS: TreeLimits = TreeLimits { entries: 20_000, depth: 32, file_bytes: 1 << 30, bytes: 2 << 30 };

/// How long an install waits for another one.
const LOCK_WAIT: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: String,
    /// The core's program there.
    pub core: PathBuf,
    /// What a person should know: the core runs all the same.
    pub notes: Vec<String>,
}

/// Installs the core that `program` belongs to, and makes it the current one ([`after_install`]). Nothing is started, stopped or
/// removed.
///
/// **Ended at any point, or run twice at once, it leaves everything as it was or as it is to be:** a folder has no name until it
/// is whole, and what is chosen changes in one step ([`choose`]). What it leaves half done has a name of its own, and the next
/// one who changes something here removes it ([`alone`]).
///
/// **A power cut** can take back the last change also after the next install said that it is done, if this one was killed: only
/// the last step waits until the disk has all of it, and an install that changes nothing doesn't. What was there before is whole
/// then. Deckhand installs its core again when it is opened.
pub fn install(system: &System, data: &Path, program: &Path) -> Result<Installed, String> {
    let parts = parts_of(program)?;
    let cores = Cores::of(data);
    let folder = cores.folder();
    let in_folder = |e: std::io::Error| format!("{}: {e}", folder.display());
    cores.make()?;
    let _alone = alone(&cores, Instant::now() + LOCK_WAIT)?.ok_or(STILL_AT_IT)?;

    let from = program.parent().unwrap_or(program).display();
    let files = programs::list(&parts, LIMITS, Of::Deckhand).map_err(|why| format!("{from} can't be installed: {why}"))?;
    if let Some(what) = what_is_missing(&files) {
        return Err(format!("{from} isn't whole: {what}. Get Deckhand again"));
    }
    let version = name_of(&files);
    let is_there = check(&cores, &version).is_ok();
    if !is_there {
        let copy = programs::copy(&parts, folder, LIMITS, Of::Deckhand).map_err(|why| format!("{from} can't be copied to {}: {why}", folder.display()))?;
        // (read back: what counts is what the disk has. The name is of all files, and of which of them can be run, so the copy is as
        // whole as what was looked at)
        check_folder(&copy.path(), &version).map_err(|why| format!("the copy of {from} is no good, so nothing was installed: {why}"))?;
        copy.put(version.as_ref()).map_err(in_folder)?;
    }
    let mut notes = vec![];
    cores.is_there()?; // (all that took its time)
    let before = cores.choice().unwrap_or(None); // one that nobody can read is made anew
    let after = after_install(&|version| check(&cores, version).is_ok(), before.as_ref(), &version, &mut notes);
    if before.as_ref() != Some(&after) {
        choose(&cores, &after).map_err(in_folder)?;
    } else if !is_there {
        programs::keep(folder).map_err(in_folder)?;
    }

    let own_home = system.home_of(data);
    if let Some(home) = own_home.filter(|home| places::has_two_data_folders(home)) {
        let [new, old] = places::data_folders(home);
        let (other, why) = if data == old { (new, "something of Deckhand's still runs in it") } else { (old, "nothing of Deckhand's runs in the other one") };
        notes.push(format!("{} and {} are there. The first one is used, since {why}", data.display(), other.display()));
    }
    if let Manager::Systemd { systemctl, loginctl, .. } = &system.manager {
        let until = Instant::now() + Duration::from_secs(20);
        notes.extend(systemd::install_unit(system, systemctl, data, until).err());
        if own_home.is_some() && systemd::linger(system, loginctl, until) == systemd::Linger::Off {
            notes.push(format!("Deckhand's sessions and jobs on this machine end when you log out of it. To keep them: {}", systemd::LINGER_COMMAND));
        }
    }
    Ok(Installed { core: cores.program(&version, places::CORE), version, notes })
}

/// What belongs to the core with this program. On macOS that is the bundle that it is in, elsewhere what lies beside it.
fn parts_of(program: &Path) -> Result<Vec<Part>, String> {
    let beside = program.parent().unwrap_or(program);
    if cfg!(target_os = "macos") {
        let bundle = beside.ancestors().nth(2).filter(|bundle| bundle.join("Contents/MacOS") == beside && bundle.file_name() == Some(places::BUNDLE.as_ref()));
        let bundle = bundle.ok_or_else(|| format!("{} isn't in a {}", program.display(), places::BUNDLE))?;
        return Ok(vec![Part { from: bundle.into(), to: places::BUNDLE.into() }]);
    }
    let all = PROGRAMS.iter().chain(&INTEGRATIONS).map(|name| Part { from: beside.join(name), to: (*name).into() });
    Ok(all.filter(|part| part.from.symlink_metadata().is_ok()).collect())
}

fn what_is_missing(files: &FileList) -> Option<String> {
    let is_program = |name: &&str| files.iter().any(|(path, file)| file.is_executable && file.size > 0 && Path::new(places::PROGRAMS).join(name) == Path::new(path));
    let is_integration = |name: &&str| files.iter().any(|(path, _)| Path::new(path).parent().is_some_and(|above| above.starts_with(Path::new(places::INTEGRATIONS).join(name))));
    let program = PROGRAMS.iter().find(|name| !is_program(name)).map(|name| format!("{name} is missing or can't be run"));
    program.or_else(|| INTEGRATIONS.iter().find(|name| !is_integration(name)).map(|name| format!("{name} is missing or empty")))
}

fn name_of(files: &FileList) -> String {
    format!("{VERSION}-{}", &files.hash().to_string()[..12])
}

const STILL_AT_IT: &str = "another install is still at it. Try again when it is done";

/// For whoever changes something in the folder: its lock. What others left half done is removed first, with the choices that
/// nobody follows any more. `None`: somebody else is at it.
fn alone(cores: &Cores, until: Instant) -> Result<Option<File>, String> {
    let folder = cores.folder();
    let Some(alone) = lock::take(folder, until)? else { return Ok(None) };
    let followed = cores.followed(); // (if nobody can tell which one it is, they all stay)
    let is_over = |name: &OsStr| followed.as_ref().is_ok_and(|followed| followed.as_deref().is_none_or(|followed| name != followed));
    let is_left = |name: &OsStr| is_unfinished(name) || places::is_choice(name) && is_over(name);
    // (the disk may not have the last change yet, and until then it needs what that one left)
    programs::settle(folder).and_then(|()| remove_within(folder, is_left)).map_err(|e| format!("{}: {e}", folder.display()))?;
    Ok(Some(alone))
}

/// Makes this the choice, in one step: before it, and after a crash or a power cut, all of the old one counts. When this comes
/// back, the disk has the new one.
fn choose(cores: &Cores, choice: &Choice) -> std::io::Result<()> {
    if cfg!(debug_assertions) {
        choice.check(); // (what somebody else has written there by hand is no reason to end)
    }
    let links: Vec<_> = choice.links().into_iter().filter_map(|(name, version)| Some((name, format!("../{}", version?)))).collect();
    let new = programs::links(cores.folder(), places::CHOICE, &links)?;
    programs::switch(&cores.folder().join(places::CHOSEN), new.as_ref())?;
    programs::keep(cores.folder())
}

/// What is chosen once this version was installed: it is the current one, and what was current is the one before, if that is
/// still whole. But the user's own choice stays: a version that they turned away from isn't made current, for as long as the one
/// that they chose can be started. Nor is one that didn't work here.
///
/// A new one is on trial, and then the one before it is the last that worked: not one that was on trial itself until now.
fn after_install(is_whole: &dyn Fn(&str) -> bool, before: Option<&Choice>, version: &str, notes: &mut Vec<String>) -> Choice {
    let new = |previous, trial| Choice { current: version.into(), previous, turned_away: None, trial };
    let Some(before) = before else { return new(None, None) };
    let (current, previous) = (&before.current, &before.previous);
    if current == version {
        // (Deckhand installs its core at every start, and that says nothing of how it went)
        return new(previous.clone(), before.trial.clone().filter(|_| before.is_on_trial()));
    }
    let is_whole = is_whole(current);
    if before.turned_away.as_deref() == Some(version) {
        if is_whole {
            let why = if before.has_failed() == Some(version) { format!("{version} didn't work here") } else { format!("you turned away from {version}") };
            notes.push(format!("version {current} stays the current one, since {why}: `use-previous` changes back"));
            return before.clone();
        }
        notes.push(format!("version {version} is the current one again, since {current} was damaged"));
    }
    let (last, one_before) = (is_whole.then(|| current.clone()), previous.clone().filter(|previous| previous != version));
    let previous = if before.is_on_trial() { one_before.or(last) } else { last.or(one_before) };
    let trial = trial::of_a_new_one(before, version, previous.as_deref());
    new(previous, trial)
}

/// Changes the current core and the one before it around: from the next start on the other one runs, and an install of the one
/// that was current leaves it so. Done again, it changes back. Nothing is started or stopped.
pub fn use_previous(data: &Path) -> Result<Installed, String> {
    let cores = Cores::of(data);
    if !cores.is_there()? {
        return Err("no core is installed".into());
    }
    let _alone = alone(&cores, Instant::now() + LOCK_WAIT)?.ok_or(STILL_AT_IT)?;
    let choice = cores.choice()?.ok_or("no core is installed")?;
    let before = &choice.current;
    let current = choice.previous.clone().ok_or_else(|| format!("there is no other core than {before} to go back to"))?;
    check(&cores, &current).map_err(|why| format!("version {current} can't be used: {why}. Version {before} stays the current one"))?;
    choose(&cores, &after_use_previous(&choice, &current)).map_err(|e| format!("{}: {e}", cores.folder().display()))?;
    let notes = vec![format!("version {current} is the current one now, and runs from the next start on. Version {before} is kept")];
    Ok(Installed { core: cores.program(&current, places::CORE), version: current, notes })
}

/// `previous`: the one before the current one. It is on trial as any other new choice, unless it is the last that worked.
fn after_use_previous(before: &Choice, previous: &str) -> Choice {
    let current = Some(before.current.clone());
    let trial = trial::of_a_new_one(before, previous, current.as_deref());
    Choice { current: previous.into(), previous: current.clone(), turned_away: current, trial }
}

/// Whether an installed version is there as it was installed. An error: what is wrong with it.
pub fn check(cores: &Cores, version: &str) -> Result<(), String> {
    check_folder(&cores.folder().join(version), version)
}

fn check_folder(folder: &Path, version: &str) -> Result<(), String> {
    let all = [Part { from: folder.into(), to: String::new() }];
    let files = programs::list(&all, LIMITS, Of::Deckhand).map_err(|why| format!("{}: {why}", folder.display()))?;
    // (the version in the name may be another one than ours)
    let hash = files.hash().to_string();
    if version.rsplit_once('-').is_none_or(|(_, short)| short.len() != 12 || !hash.starts_with(short)) {
        return Err(format!("{} was changed", folder.display()));
    }
    if cfg!(target_os = "macos") {
        let bundle = folder.join(places::BUNDLE);
        let decision = NotForked::proof().map_or(Decision::NoCode, |proof| check_file(&proof, &bundle, CORE_IDS));
        if decision != Decision::Allow {
            return Err(format!("{} isn't signed as this Deckhand is ({})", bundle.display(), decision.odin_name()));
        }
    }
    Ok(())
}

/// Where the program with this name is that is to be started now: the current version's, as it was installed. It is in the
/// version's own folder, since another one can be chosen while it starts. If nothing is installed, this program's own neighbour is
/// taken, as while Deckhand is being developed.
pub(crate) fn to_start(data: &Path, name: &str) -> Result<PathBuf, String> {
    let cores = Cores::of(data);
    let Some(Choice { current, .. }) = cores.choice()? else {
        let beside = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?.with_file_name(name);
        // (the system isn't asked to start something that isn't there)
        return if beside.is_file() { Ok(beside) } else { Err(format!("nothing is installed, and {} isn't there. Install Deckhand", beside.display())) };
    };
    check(&cores, &current).map_err(|why| format!("version {current} can't be started: {why}. Install Deckhand again"))?;
    Ok(cores.program(&current, name))
}

/// The folder of the installed version that this program is in. (A core is started through the links of the choice, and macOS
/// says that path.)
pub(crate) fn that_has(program: &Path, data: &Path) -> Option<String> {
    let (cores, program) = (Cores::of(data).folder().canonicalize().ok()?, program.canonicalize().ok()?);
    let version = program.strip_prefix(cores).ok()?.components().next()?.as_os_str().to_str()?;
    places::is_version(version).then(|| version.to_owned())
}

/// The versions that are installed. What isn't named as one isn't ours.
fn installed(cores: &Cores) -> std::io::Result<BTreeSet<String>> {
    let folders = std::fs::read_dir(cores.folder())?.flatten().filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()));
    Ok(folders.filter_map(|entry| entry.file_name().into_string().ok().filter(|name| places::is_version(name))).collect())
}

/// The version that a process runs, by the kernel's word. `None`: it is from elsewhere, or its file was replaced since.
pub(crate) fn that_runs(cores: &Cores, process: Pid) -> Option<String> {
    let runs = process::program(process)?;
    let has_it = |version: &String| [places::CORE, places::HOLDER].iter().any(|name| file_number(&cores.program(version, name)) == Some(runs));
    installed(cores).ok()?.into_iter().find(has_it)
}

/// The device and the number of a file, as `deckhand_os::process::program` says them of a process.
pub(crate) fn file_number(path: &Path) -> Option<(u64, u64)> {
    path.metadata().ok().map(|about| (about.dev(), about.ino()))
}

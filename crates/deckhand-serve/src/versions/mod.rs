//! The installed cores: `<data>/v2/core/<version>-<hash>/`, one folder for each, with everything that belongs to it, and the
//! links that say which one is started ([`Which`]).
//!
//! The hash is of every file in the folder. So a folder's name tells whether it is still what was installed, and the same core
//! is never installed twice.

mod unused;

use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_files::package::FileList;
use deckhand_files::programs::{self, Part};
use deckhand_files::read::Of;
use deckhand_files::tree::{TreeLimits, is_unfinished, remove_within};
use deckhand_os::places::{self, Cores, Which};
use deckhand_trust::secframework::{NotForked, check_file};
use deckhand_trust::{CORE_IDS, Decision};

use crate::launch::system::{Manager, System};
use crate::launch::{only_one, systemd};

pub use unused::{Users, remove_unused};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Without one of these a core can't do what it is there for.
const PROGRAMS: [&str; 4] = [places::CORE, places::HOLDER, "deckhand", "deckhand-plugin-host"];
const INTEGRATIONS: [&str; 3] = ["pi", "claude-code", "copilot"];

/// Several times what a core has.
const LIMITS: TreeLimits = TreeLimits { entries: 20_000, depth: 32, file_bytes: 1 << 30, bytes: 2 << 30 };

const LOCK: &str = ".install.lock";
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

/// Installs the core that `program` belongs to, and makes it the current one ([`make_current`]). Nothing is started, stopped or
/// removed.
///
/// **Ended at any point, or run twice at once, it leaves the old core current or the new one, and whole:** a folder has no name
/// until it is whole, and each link is exchanged in one step. What it leaves half done has a name of its own, and the next
/// install removes it.
///
/// **A power cut** can leave the old one current even after the next install said that it is done, if this one was killed: the
/// disk has the files before the folder's name, and that name before a link that leads to it, but only the last step waits until
/// the disk has all of it, and an install that changes nothing asks nothing of the disk. Deckhand installs its core again when
/// it is opened.
pub fn install(system: &System, data: &Path, program: &Path) -> Result<Installed, String> {
    let parts = parts_of(program)?;
    let cores = Cores::of(data);
    let folder = cores.folder();
    let in_folder = |e: std::io::Error| format!("{}: {e}", folder.display());
    cores.make()?;
    let _one = only_one(&folder.join(LOCK), Instant::now() + LOCK_WAIT).map_err(|why| format!("another install is still at it: {why}"))?;
    remove_within(folder, is_unfinished).map_err(in_folder)?;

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
    let has_moved = make_current(&cores, &version, &mut notes).map_err(in_folder)?;
    if !is_there || has_moved {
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

/// Has `current` lead to this version, and `previous` to what was current before, if that is still whole. Says whether a link was
/// moved. The user's own choice stays: a version that they turned away from isn't made current, for as long as the one that they
/// chose can be started.
///
/// `previous` comes first. An install that is ended between the two is done over by the next one, and nothing is lost that another
/// order would keep. A link that is none of ours leads nowhere, and is made anew.
fn make_current(cores: &Cores, version: &str, notes: &mut Vec<String>) -> std::io::Result<bool> {
    let link = |which: Which| cores.folder().join(which.name());
    let [before, _, turned_away] = Which::ALL.map(|which| cores.version(which).ok().flatten());
    let moves = before.as_deref() != Some(version);
    let whole = before.as_ref().filter(|before| moves && check(cores, before).is_ok());
    if moves && turned_away.as_deref() == Some(version) {
        let chosen = before.as_deref().unwrap_or("the one that you chose");
        if whole.is_some() {
            notes.push(format!("version {chosen} stays the current one, since you turned away from {version}: `use-previous` changes back"));
            return Ok(false);
        }
        notes.push(format!("version {version} is the current one again, since {chosen} was damaged"));
    }
    if moves {
        programs::settle(cores.folder())?;
        if let Some(before) = whole {
            programs::switch(&link(Which::Previous), before.as_ref())?;
        }
        programs::switch(&link(Which::Current), version.as_ref())?;
    }
    let forgets = link(Which::TurnedAway).symlink_metadata().is_ok();
    if forgets {
        std::fs::remove_file(link(Which::TurnedAway))?;
    }
    Ok(moves || forgets)
}

/// Changes the current core and the one before it around: from the next start on the other one runs, and an install of the one
/// that was current leaves it so. Done again, it changes back. Nothing is started or stopped.
///
/// Ended at any point it leaves one of the two current. If `current` was changed already, `previous` leads to the same one until
/// this is asked for again, which then ends that change.
pub fn use_previous(data: &Path) -> Result<Installed, String> {
    let cores = Cores::of(data);
    if !cores.is_there()? {
        return Err("no core is installed".into());
    }
    let _one = only_one(&cores.folder().join(LOCK), Instant::now() + LOCK_WAIT).map_err(|why| format!("an install is still at work: {why}"))?;
    let current = cores.version(Which::Current)?.ok_or("no core is installed")?;
    let other = cores.version(Which::Previous)?.filter(|previous| *previous != current);
    let turned_away = cores.version(Which::TurnedAway).ok().flatten().filter(|away| *away != current);
    let switch = |which: Which, to: &str| programs::switch(&cores.folder().join(which.name()), to.as_ref()).map_err(|e| format!("{}: {e}", which.name()));
    let (current, before) = match (other, turned_away) {
        (Some(other), _) => {
            check(&cores, &other).map_err(|why| format!("version {other} can't be used: {why}. Version {current} stays the current one"))?;
            switch(Which::TurnedAway, &current)?;
            switch(Which::Current, &other)?;
            (other, current)
        }
        (None, Some(turned_away)) => (current, turned_away),
        (None, None) => return Err(format!("there is no other core than {current} to go back to")),
    };
    switch(Which::Previous, &before)?;
    programs::keep(cores.folder()).map_err(|e| format!("{}: {e}", cores.folder().display()))?;
    let notes = vec![format!("version {current} is the current one now, and runs from the next start on. Version {before} is kept")];
    Ok(Installed { core: cores.program(&current, places::CORE), version: current, notes })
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

/// The programs that are to be started.
#[derive(Clone, Debug)]
pub(crate) struct Chosen {
    /// For a person.
    pub name: String,
    pub holder: PathBuf,
    pub core: PathBuf,
}

/// The current version, as it was installed. The programs are in the version's own folder: what `current` leads to can change
/// while one starts. If nothing is installed, this program's own neighbours are taken, as while Deckhand is being developed.
pub(crate) fn chosen(data: &Path) -> Result<Chosen, String> {
    let cores = Cores::of(data);
    let Some(version) = cores.version(Which::Current)? else {
        let core = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
        return Ok(Chosen { name: format!("{VERSION}, which isn't installed"), holder: core.with_file_name(places::HOLDER), core });
    };
    check(&cores, &version).map_err(|why| format!("version {version} can't be started: {why}. Install Deckhand again"))?;
    let program = |name| cores.program(&version, name);
    Ok(Chosen { holder: program(places::HOLDER), core: program(places::CORE), name: format!("version {version}") })
}

/// The device and the number of a file, as `deckhand_os::process::program` says them of a process.
pub(crate) fn file_number(path: &Path) -> Option<(u64, u64)> {
    path.metadata().ok().map(|about| (about.dev(), about.ino()))
}

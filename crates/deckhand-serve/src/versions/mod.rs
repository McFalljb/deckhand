//! The installed cores: `<data>/v2/core/<version>-<hash>/`, one folder for each, with everything that belongs to it, and the
//! links `current` and `previous`. Which of them is started, `deckhand_os::places` and the holder's `cores.rs` say.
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
/// Beside the programs, where there is no bundle that holds them: what the agents load.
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

/// Installs the core that `program` belongs to, and makes it the current one. Nothing is started, stopped or removed.
///
/// **Ended at any point, or run twice at once, it leaves the old state or the new one:** a folder has no name until it is whole,
/// and each link is exchanged in one step. What it leaves half done has a name of its own, and the next install removes it.
///
/// **A power cut too:** the disk has the files before the folder's name, and that name before a link that leads to it. Only the
/// last step waits until the disk has all of it, and an install that changes nothing asks nothing of the disk.
pub fn install(system: &System, data: &Path, program: &Path) -> Result<Installed, String> {
    let parts = parts_of(program)?;
    let cores = Cores::of(data);
    let folder = cores.folder();
    let in_folder = |e: std::io::Error| format!("{}: {e}", folder.display());
    programs::make_place(folder).map_err(in_folder)?;
    let _one = only_one(&folder.join(LOCK), Instant::now() + LOCK_WAIT).map_err(|why| format!("another install is still at it: {why}"))?;
    remove_within(folder, is_unfinished).map_err(in_folder)?;

    let from = program.parent().unwrap_or(program).display();
    let files = programs::list(&parts, LIMITS, Of::Deckhand).map_err(|why| format!("{from} can't be installed: {why}"))?;
    let version = name_of(&files);
    let is_there = check(&cores, &version).is_ok();
    if !is_there {
        let copy = programs::copy(&parts, folder, LIMITS, Of::Deckhand).map_err(|why| format!("{from} can't be copied to {}: {why}", folder.display()))?;
        // (read back: what counts is what the disk has)
        check_folder(&copy.path(), &version).map_err(|why| format!("the copy of {from} is no good, so nothing was installed: {why}"))?;
        copy.put(version.as_ref()).map_err(in_folder)?;
    }
    let has_moved = make_current(&cores, &version).map_err(in_folder)?;
    if !is_there || has_moved {
        programs::keep(folder).map_err(in_folder)?;
    }

    let mut notes = vec![];
    if let Manager::Systemd { systemctl, loginctl, .. } = &system.manager
        && data == places::data_folder(&system.account.home)
    {
        let until = Instant::now() + Duration::from_secs(20);
        notes.extend(systemd::install_unit(system, systemctl, data, until).err());
        if systemd::linger(system, loginctl, until) == systemd::Linger::Off {
            notes.push(format!("Deckhand's sessions and jobs on this machine end when you log out of it. To keep them: {}", systemd::LINGER_COMMAND));
        }
    }
    Ok(Installed { core: cores.program(&version, places::CORE), version, notes })
}

/// What belongs to the core with this program. On macOS that is the bundle that it is in, elsewhere what lies beside it.
fn parts_of(program: &Path) -> Result<Vec<Part>, String> {
    let beside = program.parent().unwrap_or(program);
    let missing = |name: &str| format!("{} isn't whole: {name} is missing. Get Deckhand again", beside.display());
    if let Some(name) = PROGRAMS.iter().find(|name| !beside.join(name).is_file()) {
        return Err(missing(name));
    }
    if cfg!(target_os = "macos") {
        let bundle = beside.ancestors().nth(2).filter(|bundle| bundle.join("Contents/MacOS") == beside && bundle.file_name() == Some(places::BUNDLE.as_ref()));
        let bundle = bundle.ok_or_else(|| format!("{} isn't in a {}", program.display(), places::BUNDLE))?;
        return Ok(vec![Part { from: bundle.into(), to: places::BUNDLE.into() }]);
    }
    if let Some(name) = INTEGRATIONS.iter().find(|name| !beside.join(name).is_dir()) {
        return Err(missing(name));
    }
    Ok(PROGRAMS.iter().chain(&INTEGRATIONS).map(|name| Part { from: beside.join(name), to: (*name).into() }).collect())
}

fn name_of(files: &FileList) -> String {
    format!("{VERSION}-{}", &files.hash().to_string()[..12])
}

/// `current` is this version, and `previous` what was current before. `previous` comes first: an install that is ended between
/// the two is done over by the next one, and nothing is lost that another order would keep. Says whether a link was moved.
fn make_current(cores: &Cores, version: &str) -> std::io::Result<bool> {
    let link = |which: Which| cores.folder().join(which.name());
    let before = cores.version(Which::Current);
    let moves = before.as_deref() != Some(version.as_ref());
    if moves {
        programs::settle(cores.folder())?;
        if let Some(before) = before.filter(|before| cores.program(before, places::CORE).is_file()) {
            programs::switch(&link(Which::Previous), &before)?;
        }
        programs::switch(&link(Which::Current), version.as_ref())?;
    }
    // The user turned away from the version that was current. If it ever is again, that is a new decision
    if cores.turned_away_from().is_some_and(|name| name != version) {
        std::fs::remove_file(cores.use_previous_mark())?;
    }
    Ok(moves)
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
    /// `None`: nothing is installed, and this program's own neighbours are taken, as while Deckhand is being developed.
    pub which: Option<Which>,
    /// For a person.
    pub name: String,
    pub holder: PathBuf,
    pub core: PathBuf,
}

/// The version that is to be started, as it was installed. The programs are in the version's own folder: what `current` leads to
/// can change while one starts.
pub(crate) fn chosen(data: &Path) -> Result<Chosen, String> {
    let cores = Cores::of(data);
    let Some((which, version)) = cores.chosen().and_then(|which| Some((which, cores.version(which)?.into_string().ok()?))) else {
        let core = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
        return Ok(Chosen { which: None, name: format!("{VERSION}, which isn't installed"), holder: core.with_file_name(places::HOLDER), core });
    };
    check(&cores, &version).map_err(|why| format!("version {version} can't be started: {why}. Install Deckhand again"))?;
    let program = |name| cores.program(&version, name);
    Ok(Chosen { which: Some(which), holder: program(places::HOLDER), core: program(places::CORE), name: format!("version {version}") })
}

/// The device and the number of a file, as `deckhand_os::process::program` says them of a process.
pub(crate) fn file_number(path: &Path) -> Option<(u64, u64)> {
    path.metadata().ok().map(|about| (about.dev(), about.ino()))
}

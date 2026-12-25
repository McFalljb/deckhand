//! `serve`: a core made of the real world ([`crate::io`]) and of real links ([`crate::link`]).

use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        Setup,
        io::{Holder, Mark},
    },
    model::place::Place,
};
use deckhand_files::credentials::Places;
use deckhand_holder_wire::Moment;
use deckhand_os::{
    fd, machine,
    places::{CORE_SOCKET, Cores, is_version, run_v2},
    process,
};
use deckhand_protocol::{
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
};
use deckhand_release::Target;

use crate::{
    io::{HolderLink, World, files::users_trash, logs, logs::Logs, store::Store, workers::Workers},
    launch::{
        system::{Manager, System},
        systemd::{self, Linger},
    },
    link::{Around, End, Parts},
    versions::VERSION,
};

/// So long the beginning of a core waits for systemd's word on what a logout ends.
const LINGER_WAIT: Duration = Duration::from_secs(1);

/// One life of a core, in this process. It ends with `End::Over` once something tells it to: as yet, nothing does but a signal,
/// which ends the process.
pub fn serve(system: &System, run: &Path, data: &Path) -> Result<End, String> {
    process::reset_signals();
    let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
    logs::mistakes_say_where();
    crate::link::serve(run, data, |links| {
        let about = about(system, run, data)?;
        let home = system.account.as_ref().map(|account| account.home.clone());
        // (where else a harness keeps its sign-in, only the user's shell knows, which nobody has asked yet)
        let trash = users_trash(home.as_deref());
        let workers = Workers::new(Places { home, data: data.into(), ..Places::default() }, trash, links.waker());
        let world = World { store: Store::of(data), workers: workers.clone(), logs: Logs::new(data, run), bus: links.clone(), holder: NoHolder };
        let ends = workers.clone();
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup { window, ..about }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(move || workers.take()), is_over: Box::new(|| false) },
            last: Box::new(move |within| ends.end(within)),
        })
    })
}

/// There is no link to the session holder yet, so nothing can be started: `launch` tells whoever wants that.
struct NoHolder;
impl Holder for NoHolder {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        false
    }
}
impl HolderLink for NoHolder {
    fn stored(&mut self, _: Mark) {}
}

/// The folder of the installed version that this program is in. (A core is started through the links of the choice, and macOS
/// says that path.)
fn installed(program: &Path, data: &Path) -> Option<Line> {
    let (cores, program) = (Cores::of(data).folder().canonicalize().ok()?, program.canonicalize().ok()?);
    let version = program.strip_prefix(cores).ok()?.components().next()?.as_os_str().to_str()?;
    is_version(version).then(|| Line::cleaned(version))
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
    let target = Target::HERE.map(|target| target.to_string()).unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    let (os, arch) = target.split_once('-').expect("each has both");
    let program = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
    let installed = installed(&program, data);
    let socket = run_v2(run).join(CORE_SOCKET);
    let socket = socket.to_str().ok_or_else(|| format!("{} isn't text", socket.display()))?;
    let lingers = |loginctl: &Path| matches!(systemd::linger(system, loginctl, Instant::now() + LINGER_WAIT), Linger::On);
    Ok(Setup {
        home,
        home_said,
        name: Line::cleaned(machine::name().as_deref().unwrap_or("this machine")),
        os: Line::cleaned(os),
        arch: Line::cleaned(arch),
        version: Some(Line::cleaned(VERSION)),
        managed: installed.is_some(),
        installed,
        temporary: temporary(std::env::temp_dir()),
        socket: Place::new(socket).map_err(|_| format!("{socket} can't be a socket"))?,
        runs_without_login: matches!(&system.manager, Manager::Systemd { loginctl, .. } if lingers(loginctl)),
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

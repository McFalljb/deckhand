//! `serve`: a core made of the real world ([`crate::io`]) and of real links ([`crate::link`]).

use std::{
    path::Path,
    time::{Duration, Instant},
};

use deckhand_core::{engine::Setup, model::place::Place};
use deckhand_files::credentials::Places;
use deckhand_holder_wire::Moment;
use deckhand_os::{fd, machine, places::Cores, process};
use deckhand_protocol::{
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
};
use deckhand_release::Target;

use crate::{
    io::{World, logs, logs::Logs, store::Store, workers::Workers},
    launch::{
        system::{Manager, System},
        systemd::{self, Linger},
    },
    link::{Around, End, Parts},
    versions::VERSION,
};

/// So long the end of this core waits for a job that is writing a file of the user's.
const WRITES_ENDS: Duration = Duration::from_secs(2);
/// And so long its beginning waits for systemd's word on what a logout ends.
const LINGER_WAIT: Duration = Duration::from_secs(1);

/// One life of a core, in this process. It ends with `End::Over` once something tells it to: as yet, nothing does but a signal,
/// which ends the process.
pub fn serve(system: &System, run: &Path, data: &Path) -> Result<End, String> {
    process::reset_signals();
    let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
    logs::mistakes_say_where();
    crate::link::serve(run, data, |links| {
        let about = about(system, data)?;
        let home = system.account.as_ref().map(|account| account.home.clone());
        // (where else a harness keeps its sign-in, only the user's shell knows, which nobody has asked yet)
        let workers = Workers::new(Places { home, data: data.into(), ..Places::default() }, links.waker());
        let world = World { store: Store::of(data), workers: workers.clone(), logs: Logs::new(data, run), bus: links.clone(), mark: Box::new(|_| {}) };
        let ends = workers.clone();
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup { window, ..about }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(move || workers.take()), is_over: Box::new(|| false) },
            last: Box::new(move || ends.end(WRITES_ENDS)),
        })
    })
}

/// What a core says of itself. (Its window's token isn't made yet.)
fn about(system: &System, data: &Path) -> Result<Setup, String> {
    let account = system.account.as_ref().ok_or("the system has no account for this user, so nobody knows where their files are")?;
    let home = account.home.to_str().and_then(|home| Place::new(home).ok()).ok_or_else(|| format!("{} can't be a home", account.home.display()))?;
    let target = Target::HERE.map(|target| target.to_string()).unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    let (os, arch) = target.split_once('-').expect("each has both");
    let program = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
    let lingers = |loginctl: &Path| matches!(systemd::linger(system, loginctl, Instant::now() + LINGER_WAIT), Linger::On);
    Ok(Setup {
        home,
        name: Line::cleaned(machine::name().as_deref().unwrap_or("this machine")),
        os: Line::cleaned(os),
        arch: Line::cleaned(arch),
        version: Some(Line::cleaned(VERSION)),
        managed: program.starts_with(Cores::of(data).folder()),
        runs_without_login: matches!(&system.manager, Manager::Systemd { loginctl, .. } if lingers(loginctl)),
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
    })
}

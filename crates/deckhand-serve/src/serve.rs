//! `serve`: a core made of the real world ([`crate::io`]), of real links ([`crate::link`]) and of the one to the session holder
//! ([`crate::holder`]).

use std::{
    path::Path,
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
    places::{CORE_SOCKET, Cores, is_version, run_v2},
    process,
    wake::Waker,
};
use deckhand_protocol::{
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
};
use deckhand_release::Target;

use crate::{
    holder::{self, First},
    io::{World, logs, logs::Logs, store::Store, workers::Workers},
    launch::{
        system::{Manager, System},
        systemd::{self, Linger},
    },
    link::{Around, End, Instead, Parts, part},
    versions::VERSION,
};

/// So long the beginning of a core waits for systemd's word on what a logout ends.
const LINGER_WAIT: Duration = Duration::from_secs(1);

/// So many files a core may have open, if the system lets it: launchd begins with 256. As in v1.
const FILES: u64 = 10_240;
/// So long a core that was told to end before it began waits for the holder to hear that.
const GOODBYE_WAIT: Duration = Duration::from_secs(2);

/// One life of a core, in this process.
///
/// **It begins in this order:** the lock · the store is read, and nothing is written · the holder is looked for, and says what it
/// has · whether the store is the one that the holder was told of last · the core, whose first commit is the first thing that it
/// changes · `core.sock` · the holder's watch. Killed anywhere on the way, it leaves everything as the next one needs it.
pub fn serve(system: &System, run: &Path, data: &Path) -> Result<End, String> {
    process::reset_signals();
    let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
    let files = fd::may_open(FILES).unwrap_or_default(); // (with fewer it can still do its work)
    logs::mistakes_say_where();
    crate::link::serve(run, data, |links| {
        tell_the_loop_of_signals(links.waker());
        let about = about(system, run, data)?;
        let mut store = Store::of(data);
        let found = store.load()?;
        let program = std::env::current_exe().ok().and_then(|program| program.into_os_string().into_string().ok());
        let holder = holder::Link::new(holder::looks(system.clone(), run.into(), data.into(), files), links, program);
        let marked = match holder.first(links, was_told_to_end).map_err(|e| format!("nothing can be waited for: {e}"))? {
            First::Goes(marked) => marked,
            First::Reserved => return instead(&holder, End::ThereIsOne),
            First::ToldToEnd => {
                holder.leave(Leave::Stay, None);
                part(links, Some(&holder), Instant::now() + GOODBYE_WAIT)?;
                return instead(&holder, End::Over);
            }
        };
        let home = system.account.as_ref().map(|account| account.home.clone());
        // (where else a harness keeps its sign-in, only the user's shell knows, which nobody has asked yet)
        let workers = Workers::new(Places { home, data: data.into(), ..Places::default() }, links.waker());
        let found = Some(Found { marked, ..found });
        let world = World { store, found, workers: workers.clone(), logs: Logs::new(data, run), bus: links.clone(), holder: holder.clone() };
        let ends = workers.clone();
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup { window, ..about }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(move || workers.take()), is_told_to_end: Box::new(was_told_to_end), holder: Some(holder) },
            last: Box::new(move |within| ends.end(within)),
        })
    })
}
/// There is no core that could write down what happened on the way.
fn instead(holder: &holder::Link, end: End) -> Result<Parts, Instead> {
    holder.notes().iter().for_each(|line| logs::say(line));
    Err(Instead::Ends(end))
}

static IS_TOLD_TO_END: AtomicBool = AtomicBool::new(false);
static WAKER: AtomicPtr<Waker> = AtomicPtr::new(ptr::null_mut());

/// The system wants this process to end, or somebody who runs `kill`. Before this is called it ends right there, and nobody has
/// heard of it yet.
fn tell_the_loop_of_signals(waker: Waker) {
    extern "C" fn told(_: libc::c_int) {
        IS_TOLD_TO_END.store(true, Ordering::SeqCst);
        // SAFETY: it points to a waker that is never freed, or to nothing. `wake` is one system call, which may be made here.
        if let Some(waker) = unsafe { WAKER.load(Ordering::SeqCst).as_ref() } {
            waker.wake();
        }
    }
    WAKER.store(Box::into_raw(Box::new(waker)), Ordering::SeqCst);
    let told: extern "C" fn(libc::c_int) = told;
    for signal in [libc::SIGTERM, libc::SIGINT] {
        // SAFETY: the handler only does what a handler may.
        unsafe { libc::signal(signal, told as libc::sighandler_t) };
    }
}
fn was_told_to_end() -> bool {
    IS_TOLD_TO_END.load(Ordering::SeqCst)
}

/// The folder of the installed version that this program is in. (A core is started through the links of the choice, and macOS
/// says that path.)
fn installed(program: &Path, data: &Path) -> Option<Line> {
    let (cores, program) = (Cores::of(data).folder().canonicalize().ok()?, program.canonicalize().ok()?);
    let version = program.strip_prefix(cores).ok()?.components().next()?.as_os_str().to_str()?;
    is_version(version).then(|| Line::cleaned(version))
}
/// What a core says of itself. (Its window's token isn't made yet.)
fn about(system: &System, run: &Path, data: &Path) -> Result<Setup, String> {
    let account = system.account.as_ref().ok_or("the system has no account for this user, so nobody knows where their files are")?;
    let home = account.home.to_str().and_then(|home| Place::new(home).ok()).ok_or_else(|| format!("{} can't be a home", account.home.display()))?;
    let target = Target::HERE.map(|target| target.to_string()).unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    let (os, arch) = target.split_once('-').expect("each has both");
    let program = std::env::current_exe().map_err(|e| format!("this program can't be found: {e}"))?;
    let installed = installed(&program, data);
    let socket = run_v2(run).join(CORE_SOCKET);
    let socket = socket.to_str().ok_or_else(|| format!("{} isn't text", socket.display()))?;
    let lingers = |loginctl: &Path| matches!(systemd::linger(system, loginctl, Instant::now() + LINGER_WAIT), Linger::On);
    Ok(Setup {
        home,
        name: Line::cleaned(machine::name().as_deref().unwrap_or("this machine")),
        os: Line::cleaned(os),
        arch: Line::cleaned(arch),
        version: Some(Line::cleaned(VERSION)),
        managed: installed.is_some(),
        installed,
        socket: Place::new(socket).map_err(|_| format!("{socket} can't be a socket"))?,
        runs_without_login: matches!(&system.manager, Manager::Systemd { loginctl, .. } if lingers(loginctl)),
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
    })
}

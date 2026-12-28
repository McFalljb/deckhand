//! `serve`: a core made of the real world ([`crate::io`]), of real links ([`crate::link`]) and of the one to the session holder
//! ([`crate::holder`]).

use std::{
    ffi::OsString,
    net::SocketAddr,
    path::{Path, PathBuf},
    ptr,
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicPtr, Ordering},
    },
    time::Instant,
};

use deckhand_core::{
    engine::{
        Setup,
        io::{BeganWith, Found, Storage},
    },
    model::place::Place,
};
use deckhand_files::credentials::Places;
use deckhand_holder_wire::{Moment, message::Leave};
use deckhand_os::{
    fd, machine,
    places::{Account, CORE, CORE_SOCKET, Choice, Cores, data_v2, run_v2},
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
    io::{World, files::users_trash, logs, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    launch::system::{Manager, System},
    link::{self, Around, End, Instead, Parts},
    versions::{VERSION, that_is_this},
};

/// So many files a core may have open, if the system lets it: launchd begins with 256. As in v1.
const FILES: u64 = 10_240;

enum EdgeMode {
    Production(SocketAddr),
    Custom(Option<Arc<dyn crate::machines::Edge>>),
}

/// One life of a core, in this process.
///
/// **It begins in this order:** the lock · if another version is on trial, this process becomes that one
/// ([`handover::gives_its_place`]) · the store is read, and nothing is written · the holder is looked for, and says what it has ·
/// whether the store is the one that the holder was told of last · the core, whose first commit is the first thing that it changes ·
/// `core.sock` · the holder's watch. Killed anywhere on the way, it leaves everything as the next one needs it.
///
/// `goes_on`: this process was the core before this one until now, and handed on its lock ([`handover::handed_on`]).
pub fn serve(system: &System, run: &Path, data: &Path, goes_on: bool) -> Result<End, String> {
    serve_with_listen(system, run, data, goes_on, crate::edge::machine::DEFAULT_LISTEN)
}

/// Serve with the production machine edge bound lazily on `listen` (fixtures pass a loopback or ephemeral port).
pub fn serve_with_listen(system: &System, run: &Path, data: &Path, goes_on: bool, listen: SocketAddr) -> Result<End, String> {
    serve_core(system, run, data, goes_on, EdgeMode::Production(listen))
}

/// The edge supplies the public identity and the pinned QUIC/TCP probe. No private material crosses this boundary.
pub fn serve_with_edge(system: &System, run: &Path, data: &Path, goes_on: bool, edge: Option<Arc<dyn crate::machines::Edge>>) -> Result<End, String> {
    serve_core(system, run, data, goes_on, EdgeMode::Custom(edge))
}

fn serve_core(system: &System, run: &Path, data: &Path, goes_on: bool, mode: EdgeMode) -> Result<End, String> {
    // (whoever was told to end while it became this one has left that to this one)
    process::reset_signals_but(if goes_on { &HEARS } else { &[] });
    process::ignore_broken_pipes();
    // (once, and first of all: its folder can be replaced from now on, and then nobody can tell any more)
    let this = that_is_this(data);
    // (its link to the holder stays open for as long as this process lives: only a newer link ends it without a crash)
    let (lock, _link) = if goes_on {
        handover::handed_on(data).ok_or("nobody has handed on a core's lock to this one")?
    } else {
        let Some(lock) = link::the_lock(data, system.waits.other)? else { return Ok(End::ThereIsOne) };
        (lock, None)
    };
    let _ = fd::keep_inherited(); // without the list of what is open, whoever is started lets go of it by itself
    logs::mistakes_say_where();
    let (waits, at) = if goes_on { (system.waits.holder, At::Rests(String::new())) } else { handover::gives_its_place(system, run, data, this.as_ref(), &lock)? };
    let trial = Trial::begins(system, run, data, this.clone(), goes_on)?;
    let files = fd::may_open(FILES).unwrap_or_default(); // (with fewer it can still do its work)
    let (edge, runner) = match mode {
        EdgeMode::Production(listen) => {
            let machine = crate::edge::machine::MachineEdge::open_with_lock(&data_v2(data), &lock, listen, goes_on).map_err(|why| format!("Deckhand could not load its machine identity: {why}"))?;
            #[cfg(test)]
            if let Some(tx) = TEST_EDGE.lock().unwrap().take() {
                let _ = tx.send(machine.clone());
            }
            (Some(machine.clone() as Arc<dyn crate::machines::Edge>), Some(crate::edge::machine::Runner::new(machine)))
        }
        EdgeMode::Custom(edge) => (edge, None),
    };
    link::serve(run, lock, |links| {
        tell_the_loop_of_signals(links.waker());
        let ends_well = || trial.iter().for_each(Trial::ends_well);
        let about = about(system, run, data, this.as_deref())?;
        let mut store = Store::of(data);
        let fresh = !goes_on && edge.as_ref().is_some_and(|edge| edge.created_identity()) && crate::machines::new_install(system, data, run, this.as_deref());
        let found = store.load()?;
        let holder = holder::Link::new(holder::looks(system.clone(), run.into(), data.into(), this.clone(), files), links, to_watch(data, this.as_deref()), system.waits);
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
        let workers = Workers::new(Places { home, data: data.into(), run: Some(run.into()), ..Places::default() }, trash, links.waker());
        let eyes = Eyes::new(links.waker(), logs::say);
        let mut service = crate::machines::Service::new(system.clone(), data, run, links.waker(), edge);
        let found = Found { marked, ..found };
        if fresh {
            service.first_store(&found);
        }
        let found = Some(found);
        let world = World { store, found, workers: workers.clone(), logs: Logs::new(data, run), eyes: eyes.clone(), bus: links.clone(), holder: holder.clone() };
        let (ends, closes) = (workers.clone(), eyes.clone());
        let (limits, waker) = (system.trial, links.waker());
        let gives_way = Some(GivesWay { limits, run: run.into(), data: data.into(), this, holder: holder.clone(), workers: workers.clone(), waker, files, trial, at, answers: None });
        let machines = Some(service);
        if let Some(runner) = &runner {
            runner.set_waker(links.waker());
        }
        let ended = move || workers.take().or_else(|| eyes.take());
        #[cfg(test)]
        let on_live = TEST_ON_LIVE.lock().unwrap().take();
        #[cfg(test)]
        let is_told_to_end: Box<dyn Fn() -> bool> = {
            let tx = std::sync::Mutex::new(on_live);
            Box::new(move || {
                if let Some(tx) = tx.lock().unwrap().take() {
                    let _ = tx.send(());
                }
                was_told_to_end()
            })
        };
        #[cfg(not(test))]
        let is_told_to_end: Box<dyn Fn() -> bool> = Box::new(was_told_to_end);
        Ok(Parts {
            io: Box::new(world),
            setup: Box::new(move |window| Setup { window, ..about }),
            around: Around { now: || Moment(machine::awake()), ended: Box::new(ended), is_told_to_end, gives_way, holder: Some(holder), machines, edge: runner },
            last: Box::new(move |within| {
                let (until, is_through) = (Instant::now() + within, ends.end(within));
                closes.end(until.saturating_duration_since(Instant::now())) && is_through
            }),
        })
    })
}

/// The program that the holder is told to watch. If this core serves though another version has a chance left, it goes on being that
/// one: with two names in turn the holder would begin to count anew each time, and never give up.
fn to_watch(data: &Path, this: Option<&str>) -> Option<String> {
    let (cores, choice) = (Cores::of(data), Cores::of(data).choice().ok().flatten());
    let version = choice.as_ref().and_then(Choice::on_trial).or(this);
    version.map(|version| cores.program(version, CORE)).or(std::env::current_exe().ok()).and_then(|program| program.into_os_string().into_string().ok())
}

static IS_TOLD_TO_END: AtomicBool = AtomicBool::new(false);
/// Another version may have been chosen. A core that begins looks once by itself, so nothing is lost that was said before.
pub(crate) static IS_TO_LOOK: AtomicBool = AtomicBool::new(true);
static WAKER: AtomicPtr<Waker> = AtomicPtr::new(ptr::null_mut());

/// The system wants this process to end, or somebody who runs `kill`; or a launch wants it to look at what is chosen. Before this is called
/// it ends right there, and nobody has heard of it yet; or, if it took the place of another core, that waits until now.
fn tell_the_loop_of_signals(waker: Waker) {
    extern "C" fn told(signal: libc::c_int) {
        tells(if signal == libc::SIGHUP { &IS_TO_LOOK } else { &IS_TOLD_TO_END });
    }
    WAKER.store(Box::into_raw(Box::new(waker)), Ordering::SeqCst);
    let told: extern "C" fn(libc::c_int) = told;
    for signal in HEARS {
        // SAFETY: the handler only does what a handler may.
        unsafe { libc::signal(signal, told as libc::sighandler_t) };
        process::let_through(signal);
    }
}
/// The loop sees this in its next round. (A signal's handler may do that.)
pub(crate) fn tells(what: &AtomicBool) {
    what.store(true, Ordering::SeqCst);
    // SAFETY: it points to a waker that is never freed, or to nothing. `Waker::wake` may be called in a handler.
    if let Some(waker) = unsafe { WAKER.load(Ordering::SeqCst).as_ref() } {
        waker.wake();
    }
}
pub(crate) fn was_told_to_end() -> bool {
    IS_TOLD_TO_END.load(Ordering::SeqCst)
}

#[cfg(test)]
static TEST_EDGE: std::sync::Mutex<Option<std::sync::mpsc::SyncSender<Arc<crate::edge::machine::MachineEdge>>>> = std::sync::Mutex::new(None);
#[cfg(test)]
static TEST_ON_LIVE: std::sync::Mutex<Option<std::sync::mpsc::SyncSender<()>>> = std::sync::Mutex::new(None);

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
/// What this process was given, and who the account says that the user is. (A name or a value that isn't text can't be passed on.)
fn began_with(account: &Account, given: impl Iterator<Item = (OsString, OsString)>) -> BeganWith {
    // (an account that names no shell has this one: passwd(5))
    let shell = if account.shell.as_os_str().is_empty() { "/bin/sh".into() } else { account.shell.clone() };
    let own = [("HOME", account.home.clone().into()), ("USER", account.name.clone()), ("LOGNAME", account.name.clone()), ("SHELL", shell.into_os_string())];
    let all = given.chain(own.map(|(name, is)| (name.into(), is)));
    BeganWith(all.filter_map(|(name, is)| Some((name.into_string().ok()?, is.into_string().ok()?))).collect())
}
/// Bundled integrations root beside the running executable (for bare/dev builds or app bundles).
fn bundled_integrations() -> Option<Place> {
    let exe = std::env::current_exe().ok()?.canonicalize().ok()?;
    let dir = exe.parent()?;
    // macOS bundle: .../Contents/MacOS/deckhand-core-serve -> .../Contents/Resources/integrations
    if let Some(contents) = dir.parent().filter(|p| dir.file_name().is_some_and(|n| n == "MacOS") && p.file_name().is_some_and(|n| n == "Contents")) {
        let res = contents.join("Resources/integrations");
        if res.is_dir() {
            return res.to_str().and_then(|s| Place::new(s).ok());
        }
    }
    // Bare/Linux layout: pi/ right beside the executable, or integrations/ beside it.
    if dir.join("pi/extensions.json").is_file() {
        return dir.to_str().and_then(|s| Place::new(s).ok());
    }
    let beside = dir.join("integrations");
    if beside.is_dir() {
        return beside.to_str().and_then(|s| Place::new(s).ok());
    }
    None
}

/// What a core says of itself. (Its window's token isn't made yet.)
fn about(system: &System, run: &Path, data: &Path, this: Option<&str>) -> Result<Setup, String> {
    let account = system.account.as_ref().ok_or("the system has no account for this user, so nobody knows where their files are")?;
    let (home, home_said) = home(&account.home).ok_or_else(|| format!("{} can't be a home", account.home.display()))?;
    let own = data.to_str().and_then(|data| Place::new(data).ok()).ok_or_else(|| format!("{} can't hold Deckhand's data", data.display()))?;
    let target = Target::HERE.map(|target| target.to_string()).unwrap_or_else(|| format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH));
    let (os, arch) = target.split_once('-').expect("each has both");
    let choice = Cores::of(data).choice().ok().flatten();
    let socket = run_v2(run).join(CORE_SOCKET);
    let socket = socket.to_str().ok_or_else(|| format!("{} isn't text", socket.display()))?;
    Ok(Setup {
        home,
        data: own,
        home_said,
        name: Line::cleaned(machine::name().as_deref().unwrap_or("this machine")),
        os: Line::cleaned(os),
        arch: Line::cleaned(arch),
        version: Some(Line::cleaned(VERSION)),
        managed: this.is_some(),
        // (and whenever that may have changed it hears so: `GivesWay::looks`)
        failed_version: choice.as_ref().and_then(|choice| failed_version(choice, this)),
        is_tried: choice.zip(this).is_some_and(|(choice, this)| choice.is_tried(this)),
        gives_way: false,
        installed: this.map(Line::cleaned),
        integrations: bundled_integrations(),
        temporary: temporary(std::env::temp_dir()),
        socket: Place::new(socket).map_err(|_| format!("{socket} can't be a socket"))?,
        boot: machine::this_start().map_err(|e| e.to_string())?,
        runs_without_login: match &system.manager {
            // Linger alone cannot boot this core. The startup worker reports both the unit and linger.
            Manager::Systemd { .. } => false,
            Manager::Launchd { .. } => crate::machines::reach::starts_at_login(system, data),
        },
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: system.waits.lets_go,
        began_with: began_with(account, std::env::vars_os()),
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::ffi::OsStringExt;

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
        assert_eq!(failed_version(&Choice { trial: Some(Tried { version: two, tries: 1 }), ..failed.clone() }, Some(&one)), None, "it has a chance left");
        // A core knows it from its beginning. (No program of the system's is asked anything)
        let (folder, system) = (tempfile::tempdir().unwrap(), System { manager: Manager::Launchd { launchctl: "/nowhere".into() }, ..System::here() });
        let cores = Cores::of(folder.path());
        cores.make().unwrap();
        let links: Vec<_> = failed.links().into_iter().filter_map(|(name, version)| Some((name, format!("../{}", version?)))).collect();
        let next = programs::links(cores.folder(), CHOICE, &links).unwrap();
        programs::switch(&cores.folder().join(CHOSEN), next.as_ref()).unwrap();
        assert_eq!(about(&system, folder.path(), folder.path(), Some(&one)).unwrap().failed_version, Some(Line::cleaned("2.0.0-beta.1")));
    }
    #[test]
    fn the_account_says_who_the_user_is_whatever_this_was_started_with() {
        let account = |shell: &str| Account { home: "/home/ada".into(), name: "ada".into(), shell: shell.into() };
        let given = || [("SHELL", "/x"), ("HOME", "/tmp"), ("KEY", "k")].map(|(name, is)| (name.into(), is.into())).into_iter().chain([(OsString::from("BAD"), OsString::from_vec(vec![0xff]))]);
        for (shell, is) in [("/bin/zsh", "/bin/zsh"), ("", "/bin/sh")] {
            let all = began_with(&account(shell), given());
            let should = [("HOME", "/home/ada"), ("KEY", "k"), ("LOGNAME", "ada"), ("SHELL", is), ("USER", "ada")].map(|(name, is)| (name.into(), is.into()));
            assert_eq!(all.0, should.into());
            assert_eq!(format!("{all:?}"), "BeganWith(5 variables)", "no value ends in a log");
        }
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

    #[test]
    fn production_serve_registers_edge_after_lock_serves_r2_and_reuses_identity() {
        use crate::{
            edge::quic::{Dialer, Identity as QuicIdentity, Transport},
            io::tests::core as make_test_core,
            launch::system::{Names, WAITS, Waits},
            machines::{Edge, Identity},
        };
        use deckhand_core::{
            engine::Handle,
            machines::{self as records, PairOffer, PublicKey},
        };
        use deckhand_os::places;
        use deckhand_protocol::{command::desk::MachineSetReachable, id::MachineId};
        use std::{
            fs,
            net::{TcpListener, TcpStream},
            os::unix::fs::PermissionsExt,
            sync::mpsc,
            thread,
            time::Duration,
        };

        struct ServeGuard(Option<thread::JoinHandle<Result<End, String>>>);
        impl ServeGuard {
            fn start(system: System, run: PathBuf, data: PathBuf, listen: SocketAddr) -> (Self, Arc<crate::edge::machine::MachineEdge>, mpsc::Receiver<()>) {
                IS_TOLD_TO_END.store(false, Ordering::SeqCst);
                let (edge_tx, edge_rx) = mpsc::sync_channel(1);
                let (live_tx, live_rx) = mpsc::sync_channel(1);
                *TEST_EDGE.lock().unwrap() = Some(edge_tx);
                *TEST_ON_LIVE.lock().unwrap() = Some(live_tx);
                let handle = thread::spawn(move || serve_with_listen(&system, &run, &data, false, listen));
                let edge = edge_rx.recv_timeout(Duration::from_secs(2)).expect("serve_with_listen must register MachineEdge");
                (Self(Some(handle)), edge, live_rx)
            }
            fn stop(mut self) -> Result<End, String> {
                tells(&IS_TOLD_TO_END);
                let res = self.0.take().unwrap().join().unwrap();
                IS_TOLD_TO_END.store(false, Ordering::SeqCst);
                res
            }
        }
        impl Drop for ServeGuard {
            fn drop(&mut self) {
                *TEST_EDGE.lock().unwrap() = None;
                *TEST_ON_LIVE.lock().unwrap() = None;
                if let Some(handle) = self.0.take() {
                    tells(&IS_TOLD_TO_END);
                    let _ = handle.join();
                    IS_TOLD_TO_END.store(false, Ordering::SeqCst);
                }
            }
        }

        let loopback_zero = || SocketAddr::from(([127, 0, 0, 1], 0));
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let data = tmp.path().join("data");
        let run = tmp.path().join("run");
        for dir in [&home, &data, &run] {
            fs::create_dir_all(dir).unwrap();
            fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).unwrap();
        }
        // Fully synthetic System: never read ambient System::here(), user home, login shell, or live service names.
        let system = System {
            names: Names {
                holder_jobs: "dev.deckhand.test.hold.",
                core_jobs: "dev.deckhand.test.core.",
                holder_scopes: "deckhand-test-holder-",
                core_scopes: "deckhand-test-core-",
                unit: "deckhand-core-test.service",
            },
            account: Some(Account { home: home.clone(), name: "test".into(), shell: "/bin/sh".into() }),
            manager: Manager::Launchd { launchctl: tmp.path().join("no-launchctl") },
            is_left_over: |_, _| false,
            limit: Duration::from_secs(2),
            trial: handover::LIMITS,
            waits: Waits { other: Duration::from_millis(50), holder: Duration::from_millis(50), goodbye: Duration::from_millis(200), ..WAITS },
        };
        // Fixture-injected loopback listen address only (never 0.0.0.0:7434 in tests).
        let listen = SocketAddr::from(([127, 0, 0, 1], TcpListener::bind(loopback_zero()).unwrap().local_addr().unwrap().port()));

        // 1. When the core lock is already held, serve_with_listen returns ThereIsOne without creating machine.pk8.
        let held = link::the_lock(&data, Duration::from_secs(1)).unwrap().unwrap();
        assert_eq!(serve_with_listen(&system, &run, &data, false, listen).unwrap(), End::ThereIsOne);
        assert!(!places::data_v2(&data).join("machine.pk8").exists(), "identity must never be created before core lock");
        drop(held);

        // 2. First real `serve_with_listen` creates machine.pk8 (0600), machine.public, pair.sock, and keeps listen closed.
        let (guard, edge, live_rx) = ServeGuard::start(system.clone(), run.clone(), data.clone(), listen);
        live_rx.recv_timeout(Duration::from_secs(2)).expect("serve_with_listen must reach live()");
        let pk8 = places::data_v2(&data).join("machine.pk8");
        let pub_file = places::data_v2(&data).join("machine.public");
        let pair_sock = places::run_v2(&run).join("pair.sock");
        assert_eq!(pk8.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let first_id: Identity = serde_json::from_slice(&fs::read(&pub_file).unwrap()).expect("production serve must write machine.public");
        assert_eq!(first_id.key.0, edge.public());
        assert!(pair_sock.exists(), "production serve must register MachineEdge and open pair.sock");
        assert!(!edge.is_listening() && TcpStream::connect(listen).is_err(), "listener must stay closed with zero paired peers");
        assert_eq!(guard.stop().unwrap(), End::Over);
        assert!(!pair_sock.exists());

        // 3. Seed a committed peer (reachable=false) -> production serve reuses identity and still keeps listen closed.
        let peer_a = QuicIdentity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let peer_c = QuicIdentity::load_or_create(tempfile::tempdir().unwrap().path()).unwrap();
        let id_a = MachineId([41; 8]);
        {
            let mut setup = make_test_core(&data);
            setup
                .try_unit(|cx| {
                    records::set_local_public_key(cx, first_id.key);
                    let offer = PairOffer {
                        initiator_machine: id_a,
                        initiator_key: PublicKey(peer_a.public()),
                        initiator_attempt: 1,
                        initiator_name: Line::cleaned("peer-a"),
                        initiator_addresses: vec![],
                        initiator_os: Line::cleaned("linux"),
                        initiator_arch: Line::cleaned("x86_64"),
                        initiator_version: None,
                        initiator_managed: true,
                        initiator_runs_without_login: Some(true),
                    };
                    let (handle, commit) = records::accept_pair_offer(cx, offer, first_id.key, &[])?;
                    records::commit_pair_remote(cx, &handle, commit.responder_removal_rev)?;
                    Ok(())
                })
                .unwrap()
                .unwrap();
        }
        let (guard, edge, live_rx) = ServeGuard::start(system.clone(), run.clone(), data.clone(), listen);
        live_rx.recv_timeout(Duration::from_secs(2)).expect("serve_with_listen must reach live()");
        let second_id: Identity = serde_json::from_slice(&fs::read(&pub_file).unwrap()).unwrap();
        assert_eq!(second_id, first_id, "identity must be reused across restart");
        assert!(!edge.is_listening() && TcpStream::connect(listen).is_err(), "listener must stay closed while reachable=false");
        assert_eq!(guard.stop().unwrap(), End::Over);

        // 4. Persist reachable=true -> real `serve_with_listen` binds loopback listen automatically and serves R2 QUIC+TCP.
        {
            let mut setup = make_test_core(&data);
            setup.try_unit(|cx| MachineSetReachable { on: true }.run(cx).map(drop)).unwrap().unwrap();
        }
        let (guard, edge, live_rx) = ServeGuard::start(system, run, data, listen);
        live_rx.recv_timeout(Duration::from_secs(2)).expect("serve_with_listen must reach live()");
        assert_eq!(edge.wait_listening(Duration::from_secs(2)), Some(listen), "listener must bind via startup sync without polling");
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        rt.block_on(async {
            let dial_a = Dialer::new(loopback_zero(), &peer_a, first_id.key.0, listen, listen).unwrap();
            let t = dial_a.connect(Transport::Tcp).await.expect("authorized peer must connect over TCP");
            drop(t);
            let q = dial_a.connect(Transport::Quic).await.expect("authorized peer must connect over QUIC");
            drop(q);
            let dial_c = Dialer::new(loopback_zero(), &peer_c, first_id.key.0, listen, listen).unwrap();
            assert!(dial_c.connect(Transport::Tcp).await.is_err(), "unknown peer must be rejected");
            assert!(dial_c.connect(Transport::Quic).await.is_err(), "unknown peer must be rejected");
        });
        assert_eq!(guard.stop().unwrap(), End::Over);
        assert!(!pair_sock.exists());
        assert!(TcpStream::connect(listen).is_err(), "listener must close on clean shutdown");
    }
}

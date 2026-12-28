//! This program as what a test installs and starts. What it does is in `<data>/stand-in.json`, so nothing in Deckhand has to
//! know of tests.

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::path::{Path, PathBuf};
use std::process::{ExitCode, exit};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deckhand_holder_wire::attach::{Attached, Attaching};
use deckhand_holder_wire::frame::{Broken, Frame, measure};
use deckhand_holder_wire::limits::{DATA_MAX, HEADER_BYTES, WIRE};
use deckhand_holder_wire::message::{Leave, Supervise, ToCore, ToHolder};
use deckhand_holder_wire::{Instance, Moment};
use deckhand_os::framed::{Framed, Unreadable};
use deckhand_os::places::{self, Account, Cores};
use deckhand_os::{lock, poll, sock};
use deckhand_serve::command::{Wish, obey};
use deckhand_serve::handover::{LIMITS, Limits, NOT_YET, Trial};
use deckhand_serve::launch;
use deckhand_serve::launch::system::{Manager, Names, System, WAITS, Waits};
#[cfg(target_os = "linux")]
use deckhand_serve::versions::trial::Step;
use deckhand_serve::versions::{Users, that_is_this};
use deckhand_trust::AuditToken;
use rustix::process::{Resource, getrlimit, setrlimit};
use serde_json::{Value, json};

/// Longer than any test takes. Before that, all of this ends with the test (`rig.rs`).
const ALARM: u32 = 600;
const GOES_ON: &str = "--goes-on";

pub fn play(words: &[&str]) -> ! {
    // (a core that gives its place away sets one for the next, which has to be there)
    if !words.contains(&GOES_ON) {
        // SAFETY: a system call without conditions. It goes along when this becomes another program.
        unsafe { libc::alarm(ALARM) };
    }
    let after = |name: &str| words.iter().position(|word| *word == name).and_then(|at| words.get(at + 1)).map(PathBuf::from);
    let end = match words {
        ["serve", ..] => match (after("--run"), after("--data")) {
            (Some(run), Some(data)) => {
                let end = serve(&run, &data, words.contains(&GOES_ON));
                ended(&data, code(end))
            }
            _ => exit(2), // as for every wrong use
        },
        ["hold", ..] => hold(&after("--run").unwrap(), &after("--data").unwrap()),
        ["tool", tool, data, rest @ ..] => crate::stand_in::tool(tool, Path::new(data), rest),
        // `remove --data DIR`: the versions that aren't chosen, as if nothing ran
        ["remove", ..] => {
            deckhand_serve::versions::remove_unused(&after("--data").unwrap(), &Users { processes: &[], children: &[] }).unwrap();
            ExitCode::SUCCESS
        }
        ["guard"] => {
            crate::rig::guard();
            ExitCode::SUCCESS
        }
        ["is-killed"] => crate::core::is_killed(),
        // `log --data DIR --run DIR`
        ["log", ..] => {
            crate::logs::play(&after("--data").unwrap(), &after("--run").unwrap());
            ExitCode::SUCCESS
        }
        // `store --data DIR`: stores a few things, and writes down each that is done
        #[cfg(target_os = "linux")]
        ["store", ..] => {
            crate::steps::store(&after("--data").unwrap());
            ExitCode::SUCCESS
        }
        // `trial starts|works --data DIR`
        #[cfg(target_os = "linux")]
        ["trial", how, ..] => {
            crate::steps::trial(&after("--data").unwrap(), if *how == "works" { Step::Works } else { Step::Starts });
            ExitCode::SUCCESS
        }
        // `copy --data DIR --from PROGRAM`: an install of somebody else's folder
        ["copy", ..] => {
            let (data, from) = (after("--data").unwrap(), after("--from").unwrap());
            match deckhand_serve::versions::install(&system(&data), &data, &from) {
                Ok(installed) => {
                    installed.notes.iter().for_each(|note| eprintln!("{note}"));
                    println!("{}", installed.version);
                }
                Err(why) => {
                    eprintln!("{why}");
                    exit(1)
                }
            }
            ExitCode::SUCCESS
        }
        ["check"] => check(),
        _ => command(words, after("--data")),
    };
    exit(code(end))
}
fn code(end: ExitCode) -> i32 {
    [0, 1, lock::THERE_IS_ONE].into_iter().find(|code| end == ExitCode::from(*code)).expect("it ends with one of these").into()
}
/// The end of a core, written down for whoever plays systemd: only a parent hears it from the system.
fn ended(data: &Path, code: i32) -> ! {
    #[cfg(target_os = "linux")]
    crate::units::has_ended(data, code);
    #[cfg(not(target_os = "linux"))]
    let _ = data;
    exit(code)
}

/// The real commands, on a system that the test has made.
fn command(words: &[&str], data: Option<PathBuf>) -> ExitCode {
    // (some take no folder. The test gives one all the same, to say whose it is)
    let asked = if ["linger", "check"].contains(&words[0]) { words.split(|word| *word == "--data").next().unwrap() } else { words };
    let wish = Wish::read(&asked.iter().map(OsString::from).collect::<Vec<_>>()).expect("a command that there is");
    let data = data.expect("without a test's orders this would ask the user's own system");
    obey(&wish, &system(&data))
}

pub fn orders(data: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(data.join("stand-in.json")).unwrap()).unwrap()
}

pub fn system(data: &Path) -> System {
    let orders = orders(data);
    let text = |name: &str| orders[name].as_str().unwrap().to_owned();
    let family = text("family");
    // (this process is at its end soon)
    let name = |end: &str| -> &'static str { format!("{family}.{end}").leak() };
    let names = Names { holder_jobs: name("hold."), core_jobs: name("core."), holder_scopes: name("holder-"), core_scopes: name("core-"), unit: name("unit.service") };
    let tool = |name: &str| data.join("tools").join(name);
    let manager = match orders["manager"].as_str().unwrap() {
        #[cfg(target_os = "macos")]
        "launchd" => Manager::Launchd { launchctl: "/bin/launchctl".into() },
        // these aren't there, or are played
        _ if cfg!(target_os = "macos") => Manager::Launchd { launchctl: tool("launchctl") },
        _ => Manager::Systemd { systemctl: tool("systemctl"), systemd_run: tool("systemd-run"), loginctl: tool("loginctl") },
    };
    let account = orders["home"].as_str().map(|home| Account { home: home.into(), name: "somebody".into(), shell: tool("shell") });
    let [answers_within, goes_on, asks_every] =
        serde_json::from_value(orders["trial"].clone()).map_or([LIMITS.answers_within, LIMITS.goes_on, LIMITS.asks_every], |all: [u64; 3]| all.map(Duration::from_millis));
    let works_most = orders["works_most"].as_u64().map_or(LIMITS.works_most, Duration::from_millis);
    let wait = |name: &str, real: Duration| orders["waits"][name].as_u64().map_or(real, Duration::from_millis);
    let waits = Waits {
        holder: wait("holder", WAITS.holder),
        link: wait("link", WAITS.link),
        ping: wait("ping", WAITS.ping),
        goodbye: wait("goodbye", WAITS.goodbye),
        in_the_way: wait("in_the_way", WAITS.in_the_way),
        written_down: wait("written_down", WAITS.written_down),
        other: wait("other", WAITS.other),
        asks: wait("asks", WAITS.asks),
        system: wait("system", WAITS.system),
        knocks: wait("knocks", WAITS.knocks),
        ends: wait("ends", WAITS.ends),
        lets_go: wait("lets_go", WAITS.lets_go),
    };
    System { names, account, manager, is_left_over, limit: Duration::from_millis(orders["limit"].as_u64().unwrap()), trial: Limits { answers_within, goes_on, asks_every, works_most }, waits }
}

/// The test says whose login has ended.
fn is_left_over(system: &System, peer: &AuditToken) -> bool {
    let home = &system.account.as_ref().unwrap().home;
    let data = [places::folders(home).unwrap().data, home.with_file_name("data")];
    let orders = orders(data.iter().find(|data| data.join("stand-in.json").is_file()).unwrap());
    let pid = deckhand_trust::Peer::of_token(peer).pid;
    orders["left_over"].as_array().unwrap().iter().any(|left| left.as_i64() == Some(pid.into()))
}

// ---- the core

static TOLD_TO_END: AtomicBool = AtomicBool::new(false);
extern "C" fn told_to_end(_: libc::c_int) {
    TOLD_TO_END.store(true, Ordering::Relaxed);
}

/// What the orders say of this version, or else of all. `all`: a word there. For one version it is that with an `s`.
fn its(orders: &Value, all: &str) -> Value {
    let program = std::env::current_exe().unwrap().canonicalize().unwrap();
    let its = orders[format!("{all}s")].as_object().and_then(|versions| versions.iter().find(|(version, _)| program.iter().any(|part| part == version.as_str())));
    its.map_or(&orders[all], |(_, how)| how).clone()
}
fn how(data: &Path) -> String {
    its(&orders(data), "core").as_str().unwrap().to_owned()
}

/// What the real one says of itself, but for what the orders say (`checks`): something else in it, or a sentence for how it fails.
/// (Another version asks this, and doesn't say whose orders count.)
fn check() -> ExitCode {
    let program = std::env::current_exe().unwrap().canonicalize().unwrap();
    let data = program.ancestors().find(|folder| folder.ends_with("v2/core")).and_then(|cores| cores.ancestors().nth(2));
    let its = data.filter(|data| data.join("stand-in.json").exists()).map_or(Value::Null, |data| its(&orders(data), "check"));
    match its {
        Value::Object(other) => {
            let mut about = json!({ "holder_wire": WIRE, "store": deckhand_files::sqlite::rows::STEPS, "goes_on": true });
            about.as_object_mut().unwrap().extend(other);
            println!("{about}");
            ExitCode::SUCCESS
        }
        Value::String(how) if how == "waits" => {
            crate::rig::wait_for(&data.unwrap().join("go-on"));
            obey(&Wish::Check, &System::here())
        }
        Value::String(why) => {
            eprintln!("{why}");
            ExitCode::FAILURE
        }
        _ => obey(&Wish::Check, &System::here()),
    }
}

/// Notes down how it was started, has a holder as the real one does, listens, and has that watch over this program.
fn serve(run: &Path, data: &Path, goes_on: bool) -> ExitCode {
    note_down(run, data);
    let how = how(data);
    // (as often as the orders say)
    let ends = how == "ends" || how.strip_prefix("ends until start ").is_some_and(|n| std::fs::read_to_string(data.join("started")).unwrap().lines().count() < n.parse().unwrap());
    if ends {
        eprintln!("the core's store is broken\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace");
        ended(data, 7)
    }
    if how.starts_with("serves") || how.starts_with("ends until") {
        return serve_really(run, data, goes_on);
    }
    // as every core does, before anything that takes long
    Cores::of(data).make().unwrap();
    let _lock = if goes_on { None } else { Some(lock::take(&places::data_v2(data), Instant::now() + system(data).waits.other).unwrap().unwrap_or_else(|| ended(data, lock::THERE_IS_ONE.into()))) };
    match how.as_str() {
        "runs" => {}
        // (nobody can start it before the test has done what it wants to do meanwhile)
        "waits" => crate::rig::wait_for(&data.join("go-on")),
        "hangs" => loop {
            std::thread::sleep(crate::rig::SOON);
        },
        // before it listens, and somebody judges it
        "is judged, and hangs" | "is judged when told, and hangs" => {
            if how == "is judged when told, and hangs" {
                is_told_to_go_on(data);
            }
            let _trial = Trial::begins(&system(data), run, data, that_is_this(data), goes_on).unwrap();
            loop {
                std::thread::sleep(crate::rig::SOON);
            }
        }
        _ => panic!("no core does {how:?}"),
    }
    let told: extern "C" fn(libc::c_int) = told_to_end;
    // SAFETY: the handler only sets a flag.
    unsafe { libc::signal(libc::SIGTERM, told as libc::sighandler_t) };
    let say_it = &mut |line: String| println!("{line}");
    if matches!(launch::reach_holder(&system(data), run, say_it), Ok(launch::HolderReach::None)) {
        launch::start_holder(&system(data), run, data, that_is_this(data), None, Instant::now() + crate::rig::SOON, say_it).unwrap();
    }
    let place = places::run_v2(run);
    let _ = std::fs::remove_file(place.join(places::CORE_SOCKET));
    // SAFETY: a system call without conditions. (By that a launch says that it asks)
    unsafe { libc::signal(libc::SIGHUP, libc::SIG_IGN) };
    let listener = sock::listen(&place.join(places::CORE_SOCKET)).unwrap();
    let mut holder = attach(run, None).0;
    let program = std::env::current_exe().unwrap();
    say(&mut holder, &ToHolder::Supervise(Supervise::Watch { program: program.to_str().unwrap() }));
    let mut leaves = false;
    loop {
        let wants = [poll::Want { name: 0, fd: listener.as_fd(), read: true, write: false }, poll::Want { name: 1, fd: holder.as_fd(), read: true, write: false }];
        let ready = poll::wait(&wants, Some(Duration::from_millis(50))).unwrap();
        if ready.iter().any(|it| it.name == 0) {
            drop(sock::accept(&listener));
        }
        if std::fs::read(place.join(NOT_YET)).unwrap_or_default().is_empty() {
            std::fs::write(place.join(NOT_YET), "\n").unwrap(); // (somebody launches, and it is always the one that is to run)
        }
        if ready.iter().any(|it| it.name == 1) && next(&mut holder).is_none() {
            ended(data, 0) // the holder has said its last word, or was killed
        }
        if TOLD_TO_END.load(Ordering::Relaxed) && !leaves {
            leaves = true;
            say(&mut holder, &ToHolder::Goodbye(Leave::Stay));
        }
    }
}

/// It has been counted, and nothing else happens before the test has done what it wants to do meanwhile: no clock runs until then.
fn is_told_to_go_on(data: &Path) {
    // SAFETY: a system call without conditions. (The version before this one has set an alarm for as long as this one may be silent)
    unsafe { libc::alarm(ALARM) };
    crate::rig::wait_for(&data.join("go-on"));
}

/// The real core, and what goes wrong with it (`crate::trials`):
/// - `serves when told`: only then it begins.
/// - `serves once`: it is told to end as soon as it answers.
/// - `serves without an account`: it says itself why it can't go on.
/// - `serves, and hangs`, once somebody can come in: to it, and not to another one.
/// - `serves, and stands still`: the same, but its whole process is stopped, and has written that down (`stands-still`).
fn serve_really(run: &Path, data: &Path, goes_on: bool) -> ExitCode {
    let how = how(data);
    if how == "serves when told" {
        is_told_to_go_on(data);
    }
    // so many it may open at its beginning, and the core has that raised
    if let Some(files) = orders(data)["files"].as_u64().filter(|_| !goes_on) {
        setrlimit(Resource::Nofile, rustix::process::Rlimit { current: Some(files), ..getrlimit(Resource::Nofile) }).unwrap();
    }
    let system = system(data);
    let system = if how == "serves without an account" { System { account: None, ..system } } else { system };
    let socket = places::run_v2(run).join(places::CORE_SOCKET);
    // SAFETY: a system call without conditions.
    let first = unsafe { libc::pthread_self() } as usize;
    if ["serves once", "serves, and hangs", "serves, and stands still"].contains(&&*how) {
        let stands_still = data.join("stands-still");
        std::thread::spawn(move || {
            // (one that is started beside another core never serves, and nothing goes wrong with it)
            let is_this_one = |link: OwnedFd| deckhand_trust::peer_read_token(link.as_raw_fd()).0.pid == rustix::process::getpid().as_raw_nonzero().get();
            while !sock::connect(&socket).is_ok_and(is_this_one) {
                std::thread::sleep(Duration::from_millis(2));
            }
            if how == "serves, and stands still" {
                std::fs::write(stands_still, "").unwrap();
            }
            // SAFETY: system calls without conditions; the first thread is there for as long as the process is.
            unsafe {
                if how == "serves once" {
                    libc::kill(libc::getpid(), libc::SIGTERM)
                } else if how == "serves, and stands still" {
                    libc::kill(libc::getpid(), libc::SIGSTOP)
                } else {
                    let hangs: extern "C" fn(libc::c_int) = hangs;
                    libc::signal(libc::SIGUSR1, hangs as libc::sighandler_t);
                    libc::pthread_kill(first as libc::pthread_t, libc::SIGUSR1)
                }
            };
        });
    }
    obey(&Wish::Serve { goes_on, run: run.into(), data: data.into() }, &system)
}
/// The core's loop stands still in here, for longer than any test.
extern "C" fn hangs(_: libc::c_int) {
    loop {
        // SAFETY: a signal's handler may say this.
        unsafe { libc::sleep(1) };
    }
}

/// A session holder that does no more than a test says. (Without the real one, only so can a core be left in the middle of
/// everything that it waits for.)
fn hold(run: &Path, data: &Path) -> ! {
    let how = orders(data)["holder"].as_str().unwrap().to_owned();
    if how == "ends" {
        exit(7)
    }
    let place = places::run_v2(run);
    let Some(_lock) = lock::take(&place, Instant::now() + system(data).waits.other).unwrap() else { exit(lock::THERE_IS_ONE.into()) };
    let listener = (how != "never listens").then(|| sock::listen(&place.join(format!("holder-{:08x}.sock", std::process::id()))).unwrap());
    // each link, when it said its hello, and whether it was let in
    let mut links: Vec<(Framed, Option<Instant>, bool)> = vec![];
    let mut has_hung_up = false;
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let Some(listener) = listener.as_ref().filter(|_| how != "reads nothing") else { continue };
        while let Ok(socket) = sock::accept(listener) {
            if how == "takes a link and ends" {
                exit(0)
            }
            links.push((Framed::new(socket, HEADER_BYTES, HEADER_BYTES + DATA_MAX, 1 << 20).unwrap(), None, false));
        }
        links.retain_mut(|(link, hello, is_in)| {
            let Some(frames) = next(link) else { return false };
            if !frames.is_empty() {
                hello.get_or_insert_with(Instant::now);
            }
            let after = |seconds| hello.is_some_and(|at| at.elapsed() >= Duration::from_secs(seconds));
            if !*is_in && (how == "welcomes and lists nothing" && after(0) || how == "welcomes after 6 s" && after(6)) {
                *is_in = true;
                let mut frame = vec![];
                ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" }.put(&mut frame).unwrap();
                assert!(link.outgoing.add(&frame));
                let _ = link.flush();
            }
            let hangs_up = how == "hangs up after 5 s" && !has_hung_up && after(5);
            has_hung_up |= hangs_up;
            !hangs_up
        });
    }
}

fn note_down(run: &Path, data: &Path) {
    let mut open: Vec<i32> = std::fs::read_dir("/dev/fd").unwrap().filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok()).collect();
    // SAFETY: it only asks for the flags.
    open.retain(|n| unsafe { libc::fcntl(*n, libc::F_GETFD) } != -1);
    open.sort_unstable();
    // (Rust itself has every program ignore SIGPIPE)
    let ignored: Vec<i32> = (1..32)
        .filter(|signal| *signal != libc::SIGPIPE)
        .filter(|signal| {
            // SAFETY: a sigaction of zeros is valid, and it is only asked what is there.
            unsafe {
                let mut now: libc::sigaction = std::mem::zeroed();
                libc::sigaction(*signal, std::ptr::null(), &mut now) == 0 && now.sa_sigaction == libc::SIG_IGN
            }
        })
        .collect();
    let about = json!({
        "pid": std::process::id(),
        "goes_on": std::env::args().any(|word| word == GOES_ON),
        "program": std::env::current_exe().unwrap().canonicalize().unwrap(),
        "environment": std::env::vars_os().map(|(name, value)| (name.into_string().unwrap(), value.into_string().unwrap().into())).collect::<serde_json::Map<_, _>>(),
        "folder": std::env::current_dir().unwrap(),
        "leads": rustix::process::getsid(None) == Ok(rustix::process::getpid()),
        "parent": rustix::process::getppid().unwrap().as_raw_nonzero().get(),
        "open": open,
        "files": getrlimit(Resource::Nofile).current,
        "ignored": ignored,
        "run": run,
    });
    let mut notes = std::fs::File::options().create(true).append(true).open(data.join("started")).unwrap();
    notes.write_all(format!("{about}\n").as_bytes()).unwrap();
    println!("a core's own words");
}

pub fn attach(run: &Path, secret: Option<&[u8; 32]>) -> (Framed, Attached) {
    let start = Instant::now();
    loop {
        for path in places::holder_sockets(run).unwrap() {
            let Ok(socket) = sock::connect(&path) else { continue };
            let mut link = Framed::new(socket, HEADER_BYTES, HEADER_BYTES + DATA_MAX, 1 << 20).unwrap();
            say(&mut link, &ToHolder::Hello { wire: WIRE, secret });
            let mut attaching = Attaching::new(WIRE, Moment(0));
            loop {
                poll::wait(&[poll::Want { name: (), fd: link.as_fd(), read: true, write: false }], Some(crate::rig::SOON)).unwrap();
                let Some(frames) = next(&mut link) else { break };
                if let Some(attached) = frames.iter().find_map(|bytes| attaching.take(ToCore::read(&Frame::parse(bytes, false).unwrap()).unwrap(), Moment(0)).unwrap()) {
                    return (link, attached);
                }
            }
        }
        assert!(start.elapsed() < crate::rig::SOON, "there is no holder");
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn say(link: &mut Framed, words: &ToHolder) {
    let mut frame = vec![];
    words.put(&mut frame).unwrap();
    assert!(link.outgoing.add(&frame));
    let _ = link.flush(); // so little always goes at once, or the other end is gone
}

/// The frames that are there. `None`: the link has ended.
pub fn next(link: &mut Framed) -> Option<Vec<Vec<u8>>> {
    let mut frames = vec![];
    loop {
        match link.fill() {
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return Some(frames),
            Ok(count) if count > 0 => {}
            _ => return if frames.is_empty() { None } else { Some(frames) },
        }
        match link.next(|header| measure(header).map_err(|Broken| Unreadable::TooLong)) {
            Ok(message) => frames.extend(message.map(|message| message.bytes.to_vec())),
            Err(_) => return None, // it is no holder
        }
    }
}

// ---- the system's programs

#[cfg(target_os = "macos")]
fn tool(tool: &str, _: &Path, _: &[&str]) -> ExitCode {
    panic!("nobody plays {tool}")
}
#[cfg(target_os = "linux")]
use crate::units::tool;

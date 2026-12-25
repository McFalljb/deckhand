//! This program as what a test installs and starts. What it does is in `<data>/stand-in.json`, so nothing in Deckhand has to
//! know of tests.

use std::ffi::OsString;
use std::io::Write;
use std::os::fd::{AsFd, AsRawFd};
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
use deckhand_os::process::{self, Life};
use deckhand_os::{lock, poll, sock};
use deckhand_serve::command::{Wish, obey};
use deckhand_serve::launch;
use deckhand_serve::launch::system::{Manager, Names, System};
use deckhand_serve::versions::Users;
use deckhand_trust::AuditToken;
use rustix::process::Pid;
use serde_json::{Value, json};

/// Longer than any test takes. Before that, all of this ends when the test does.
const ALARM: u32 = 600;

pub fn play(words: &[&str]) -> ! {
    // SAFETY: a system call without conditions. It goes along when this becomes another program.
    unsafe { libc::alarm(ALARM) };
    let after = |name: &str| words.iter().position(|word| *word == name).and_then(|at| words.get(at + 1)).map(PathBuf::from);
    let end = match words {
        ["serve", ..] => match (after("--run"), after("--data")) {
            (Some(run), Some(data)) => {
                let end = serve(&run, &data);
                ends(&data, code(end))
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
        _ => command(words, after("--data")),
    };
    exit(code(end))
}
fn code(end: ExitCode) -> i32 {
    [0, 1, lock::THERE_IS_ONE].into_iter().find(|code| end == ExitCode::from(*code)).expect("it ends with one of these").into()
}
/// The end of a core, written down for whoever plays systemd: only a parent hears it from the system.
fn ends(data: &Path, code: i32) -> ! {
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
    // (also when the test is gone: the holder asks for a core then, and that one ends everything)
    obey(&wish, &system(&data))
}

fn orders(data: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(data.join("stand-in.json")).unwrap()).unwrap()
}

/// Whether the test is still there.
fn is_wanted(orders: &Value) -> bool {
    let test = orders["test"].as_i64().and_then(|pid| Pid::from_raw(pid as i32));
    test.is_some_and(|test| process::life(test, orders["born"].as_u64().unwrap()) == Life::Runs)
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
    let account = orders["home"].as_str().map(|home| Account { home: home.into(), name: "somebody".into(), shell: "/bin/sh".into() });
    System { names, account, manager, is_left_over, limit: Duration::from_millis(orders["limit"].as_u64().unwrap()) }
}

/// The test says whose login has ended.
fn is_left_over(system: &System, peer: &AuditToken) -> bool {
    let home = &system.account.as_ref().unwrap().home;
    let data = [places::data_folder(home), home.with_file_name("data")];
    let orders = orders(data.iter().find(|data| data.join("stand-in.json").is_file()).unwrap());
    let pid = deckhand_trust::Peer::of_token(peer).pid;
    orders["left_over"].as_array().unwrap().iter().any(|left| left.as_i64() == Some(pid.into()))
}

// ---- the core

static TOLD_TO_END: AtomicBool = AtomicBool::new(false);
extern "C" fn told_to_end(_: libc::c_int) {
    TOLD_TO_END.store(true, Ordering::Relaxed);
}

/// Notes down how it was started, has a holder as the real one does, listens, and has that watch over this program. Once the test
/// is gone it has the holder end, and itself: so a core that is started then ends what is left.
fn serve(run: &Path, data: &Path) -> ExitCode {
    let is_alone = || !is_wanted(&orders(data));
    note_down(run, data);
    let how = if is_alone() { "runs".into() } else { orders(data)["core"].as_str().unwrap().to_owned() };
    if how.starts_with("serves") {
        return serve_really(run, data);
    }
    // as every core does, before anything that takes long
    Cores::of(data).make().unwrap();
    let Some(_lock) = lock::be_the_one(&places::data_v2(data)).unwrap() else { ends(data, lock::THERE_IS_ONE.into()) };
    match how.as_str() {
        "runs" => {}
        "ends" => {
            eprintln!("the core's store is broken\nnote: run with `RUST_BACKTRACE=1` environment variable to display a backtrace");
            ends(data, 7)
        }
        "hangs" => {
            while !is_alone() {
                std::thread::sleep(Duration::from_millis(50));
            }
            exit(1)
        }
        _ => panic!("no core does {how:?}"),
    }
    let told: extern "C" fn(libc::c_int) = told_to_end;
    // SAFETY: the handler only sets a flag.
    unsafe { libc::signal(libc::SIGTERM, told as libc::sighandler_t) };
    let say_it = &mut |line: String| println!("{line}");
    if matches!(launch::reach_holder(run, say_it), Ok(None)) {
        if is_alone() {
            exit(0)
        }
        launch::start_holder(&system(data), run, data, None, Instant::now() + crate::rig::SOON, say_it).unwrap();
    }
    let place = places::run_v2(run);
    let _ = std::fs::remove_file(place.join(places::CORE_SOCKET));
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
        let is_alone = is_alone();
        if is_alone {
            // a test may have stopped it
            let holder = Pid::from_raw(deckhand_trust::peer_read_token(holder.as_fd().as_raw_fd()).0.pid);
            let _ = holder.map(|holder| process::signal(holder, libc::SIGCONT));
        }
        if ready.iter().any(|it| it.name == 1) && next(&mut holder).is_none() {
            #[cfg(target_os = "macos")]
            if is_alone {
                crate::jobs::take_out_all(orders(data)["family"].as_str().unwrap());
            }
            ends(data, 0) // the holder has said its last word, or was killed
        }
        if (is_alone || TOLD_TO_END.load(Ordering::Relaxed)) && !leaves {
            leaves = true;
            say(&mut holder, &ToHolder::Goodbye(if is_alone { Leave::EndAll } else { Leave::Stay }));
        }
    }
}

/// The real core. With `serves once` it is told to end as soon as it answers, and `serves, and may open N files` says how many it
/// has at first.
fn serve_really(run: &Path, data: &Path) -> ExitCode {
    let how = orders(data)["core"].as_str().unwrap().to_owned();
    if let Some(files) = how.strip_prefix("serves, and may open ").and_then(|how| how.strip_suffix(" files")) {
        use rustix::process::{Resource, getrlimit, setrlimit};
        setrlimit(Resource::Nofile, rustix::process::Rlimit { current: Some(files.parse().unwrap()), ..getrlimit(Resource::Nofile) }).unwrap();
    }
    let (its_run, its_data, mut once) = (run.to_owned(), data.to_owned(), how == "serves once");
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(if once { 5 } else { 50 }));
            if !is_wanted(&orders(&its_data)) {
                // (nobody starts anything for a holder that is told to end, and a test may have stopped it)
                let holders = places::holder_sockets(&its_run).unwrap_or_default().into_iter().filter_map(|path| sock::connect(&path).ok());
                for holder in holders.filter_map(|link| Pid::from_raw(deckhand_trust::peer_read_token(link.as_fd().as_raw_fd()).0.pid)) {
                    let _ = process::signal(holder, libc::SIGTERM);
                    let _ = process::signal(holder, libc::SIGCONT);
                }
                exit(0)
            }
            if once && sock::connect(&places::run_v2(&its_run).join(places::CORE_SOCKET)).is_ok() {
                once = false;
                // SAFETY: a system call without conditions.
                unsafe { libc::raise(libc::SIGTERM) };
            }
        }
    });
    obey(&Wish::Serve { run: run.into(), data: data.into() }, &system(data))
}

/// A session holder that does no more than a test says. (Without the real one, only so can a core be left in the middle of
/// everything that it waits for.)
fn hold(run: &Path, data: &Path) -> ! {
    let how = orders(data)["holder"].as_str().unwrap().to_owned();
    if how == "ends" {
        exit(7)
    }
    let place = places::run_v2(run);
    let Some(_lock) = lock::be_the_one(&place).unwrap() else { exit(lock::THERE_IS_ONE.into()) };
    let listener = (how != "never listens").then(|| sock::listen(&place.join(format!("holder-{:08x}.sock", std::process::id()))).unwrap());
    // each link, when it said its hello, and whether it was let in
    let mut links: Vec<(Framed, Option<Instant>, bool)> = vec![];
    let mut has_hung_up = false;
    while is_wanted(&orders(data)) {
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
    exit(0)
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
        "program": std::env::current_exe().unwrap().canonicalize().unwrap(),
        "environment": std::env::vars_os().map(|(name, value)| (name.into_string().unwrap(), value.into_string().unwrap().into())).collect::<serde_json::Map<_, _>>(),
        "folder": std::env::current_dir().unwrap(),
        "leads": rustix::process::getsid(None) == Ok(rustix::process::getpid()),
        "parent": rustix::process::getppid().unwrap().as_raw_nonzero().get(),
        "open": open,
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

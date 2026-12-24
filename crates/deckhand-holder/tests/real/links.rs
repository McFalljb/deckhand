//! Who may talk to the holder, whose words count, and the lock that it keeps for the cores.

use std::io::{Read, Write};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::os::unix::net::UnixStream;
use std::process::Command;
use std::time::Duration;

use deckhand_holder_wire::launch::Role;
use deckhand_holder_wire::limits::WIRE;
use deckhand_holder_wire::message::{Code, Leave, ToHolder};
use deckhand_holder_wire::record::{Process, Step};
use deckhand_os::{process, sock};
use rustix::fs::{FlockOperation, flock};
use rustix::process::{Resource, Rlimit};

use crate::core::{Core, key};
use crate::rig::{Rig, SOON, agent, before, copy_signed, readable, shell};

pub const TESTS: &[(&str, fn())] = &[
    ("only_this_user_can_reach_it", only_this_user_can_reach_it),
    ("another_process_on_the_link_is_not_heard", another_process_on_the_link_is_not_heard),
    ("the_last_words_of_a_dead_core_count_where_the_system_names_it", the_last_words_of_a_dead_core_count_where_the_system_names_it),
    ("nonsense_costs_only_its_own_link", nonsense_costs_only_its_own_link),
    ("with_no_descriptor_left_nobody_is_harmed", with_no_descriptor_left_nobody_is_harmed),
    ("the_lock_is_held_from_core_to_core", the_lock_is_held_from_core_to_core),
    ("only_a_window_asks_for_the_core_before", only_a_window_asks_for_the_core_before),
];

fn only_this_user_can_reach_it() {
    let rig = Rig::new();
    let mode = |path: &std::path::Path| path.symlink_metadata().unwrap().mode() & 0o777;
    assert_eq!((mode(&rig.path("run/v2")), mode(&rig.socket().unwrap()), mode(&rig.path("run/v2/holder.log"))), (0o700, 0o600, 0o600));
    let begin = |run: &str| {
        let mut command = Command::new(&rig.programs.holder);
        let started = command
            .args(["hold", "--run", &rig.text(run), "--data", &rig.text("data")])
            .stdin(std::process::Stdio::null())
            .stderr(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn();
        let mut started = crate::rig::Ends(started.unwrap());
        rig_waits(&mut started.0)
    };
    let folder = |name: &str, mode: u32| {
        std::fs::create_dir_all(rig.path(name)).unwrap();
        std::fs::set_permissions(rig.path(name), PermissionsExt::from_mode(mode)).unwrap();
    };
    folder("open", 0o777);
    folder("inner/v2", 0o755);
    folder("inner", 0o700);
    folder("elsewhere", 0o700);
    folder("linked", 0o700);
    std::os::unix::fs::symlink(rig.path("elsewhere"), rig.path("linked/v2")).unwrap();
    std::fs::write(rig.path("file"), "").unwrap();
    for (run, why) in [("open", "change"), ("inner", "enter"), ("linked", "enter"), ("file/run", "can't be made")] {
        let (code, said) = begin(run);
        assert_eq!(code, Some(1), "{run}: {said}");
        assert!(said.contains(why), "{run}: {said}");
    }
}
fn rig_waits(child: &mut std::process::Child) -> (Option<i32>, String) {
    let start = std::time::Instant::now();
    while child.try_wait().unwrap().is_none() {
        assert!(start.elapsed() < SOON, "it was let begin there");
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut said = String::new();
    child.stderr.take().unwrap().read_to_string(&mut said).unwrap();
    (child.wait().unwrap().code(), said)
}

/// Runs `what` in a copy of this process, and waits for its end. `false`: it failed.
fn in_another_process(core: &mut Core, what: fn(&mut Core)) -> bool {
    struct Shared(*mut Core, fn(&mut Core));
    // SAFETY: the pointer is only used in the copy, whose memory is its own and as it was.
    unsafe impl Send for Shared {}
    let child = process::fork(Shared(core, what), |it| {
        // SAFETY: it points to what the parent borrowed when it made this copy, and nobody else runs here.
        unsafe {
            libc::alarm(20);
            (it.1)(&mut *it.0);
            libc::_exit(0)
        }
    });
    let ended = rustix::process::waitpid(Some(child.unwrap()), rustix::process::WaitOptions::empty()).unwrap().unwrap().1;
    ended.exit_status() == Some(0)
}

fn another_process_on_the_link_is_not_heard() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 1, agent(Role::Stdio, &["echo"]));
    core.ping();
    let holder = rustix::process::Pid::from_raw(rig.pid()).unwrap();
    process::signal(holder, libc::SIGSTOP).unwrap();
    assert!(in_another_process(&mut core, |core| core.say(&ToHolder::Release { key: key(1) })));
    // macOS only knows who used the other end last, so there the core has to leave it alone until the holder has read this
    if cfg!(target_os = "linux") {
        core.turn(Duration::from_millis(20)).unwrap();
    }
    process::signal(holder, libc::SIGCONT).unwrap();
    rig.wait_until("it says why", |rig| rig.log().contains("another process wrote to it"));
    let start = std::time::Instant::now();
    while core.turn(Duration::from_millis(20)).is_ok() {
        assert!(start.elapsed() < SOON, "the link goes on");
    }
    core.attach(&mut rig);
    assert_eq!(core.kids[&1].process(), Process::Running, "nobody did what it said");
}

/// It says something, and is gone before the holder has read it.
fn the_last_words_of_a_dead_core_count_where_the_system_names_it() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    core.goodbye(Leave::Stay);
    let holder = rustix::process::Pid::from_raw(rig.pid()).unwrap();
    // the whole life of a core, in a process of its own
    let mut other = Core::unattached(rig.socket().unwrap(), rig.pid());
    assert!(in_another_process(&mut other, |core| {
        core.attach_there().unwrap();
        core.ping();
        process::signal(rustix::process::Pid::from_raw(core.holder).unwrap(), libc::SIGSTOP).unwrap();
        core.say(&ToHolder::Spawn { key: key(5), launch: shell(Role::Stdio, "exec sleep 60") });
    }));
    process::signal(holder, libc::SIGCONT).unwrap();
    core.attach(&mut rig);
    core.ping();
    assert_eq!(core.kids.contains_key(&5), cfg!(target_os = "linux"));
    rig.guard_children();
}

fn nonsense_costs_only_its_own_link() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let place = rig.socket().unwrap();
    let mut frame = vec![];
    ToHolder::Ping { ask: 1 }.put(&mut frame).unwrap();
    for words in [&b"GET / HTTP/1.1\r\n\r\n                "[..], &[0xff; 64], &frame] {
        let mut link = UnixStream::connect(&place).unwrap();
        link.write_all(words).unwrap();
        link.set_read_timeout(Some(SOON)).unwrap();
        let mut heard = vec![];
        let _ = link.read(&mut [0; 1024]).map(|n| heard.resize(n, 0)); // refused in words, or closed
        drop(link);
        core.ping();
    }
    // a descriptor where none belongs
    let link = sock::connect(&place).unwrap();
    let mut hello = vec![];
    ToHolder::Hello { wire: WIRE, secret: None }.put(&mut hello).unwrap();
    let files = rig.open_files();
    sock::send(&link, &hello, &[link.as_fd()]).unwrap();
    assert!(readable(&link, SOON));
    assert_eq!(sock::receive(&link, &mut [0; 64]).map(|got| got.bytes).unwrap_or(0), 0, "it is closed without a word");
    core.ping();
    rig.wait_until("what came is closed", |rig| rig.open_files() <= files);
    // and as many as like may knock and say nothing
    let silent: Vec<_> = (0..20).map(|_| sock::connect(&place)).collect();
    core.ping();
    drop(silent);
    core.leave();
    core.attach(&mut rig);
}

/// The holder may have so few files open, and is asked for more children than fit.
const FEW: u64 = 64; // with 48, macOS gives out only 25
fn with_no_descriptor_left_nobody_is_harmed() {
    let mut rig = Rig::with(|command| {
        let few = Rlimit { current: Some(FEW), maximum: Some(FEW) };
        before(command, move || Ok(rustix::process::setrlimit(Resource::Nofile, few)?));
    });
    let mut core = Core::new(&mut rig);
    core.start(&mut rig, 100, agent(Role::Stdio, &["echo"]));
    let mut n = 0;
    let step = loop {
        n += 1;
        core.spawn(n, shell(Role::Stdio, "exec sleep 60"));
        core.until("it runs or not", |core| core.kids[&n].process() != Process::Starting);
        if let Process::Failed { step, errno } = core.kids[&n].process() {
            break (step, errno);
        }
        assert!(n < FEW);
        rig.guard(core.kids[&n].pid());
    };
    assert_eq!(step, (Step::Prepare, libc::EMFILE));
    let full = rig.open_files();
    // up to the last one
    let mut room = vec![];
    while rig.open_files() < FEW as usize {
        room.push(UnixStream::connect(rig.path("run/v2").join(rig.socket_name())).unwrap());
        std::thread::sleep(Duration::from_millis(5));
        assert!(room.len() < 10);
    }
    let waits = UnixStream::connect(rig.path("run/v2").join(rig.socket_name())).unwrap();
    let before = process::group_cpu(rustix::process::Pid::from_raw(rig.pid()).unwrap());
    std::thread::sleep(Duration::from_millis(500));
    core.input(100, b"x\n");
    core.until_text(100, "0 x\n");
    if let (Some(before), Some(after)) = (before, process::group_cpu(rustix::process::Pid::from_raw(rig.pid()).unwrap())) {
        assert!(after.saturating_sub(before) < Duration::from_millis(100), "it tries it all the time");
    }
    drop((room, waits));
    core.release(1);
    core.release(2);
    rig.wait_until("the pipes of two are closed", |rig| rig.open_files() + 6 <= full);
    core.start(&mut rig, 50, shell(Role::Stdio, "echo there is room; exec sleep 60"));
    core.leave();
    core.attach(&mut rig);
    core.until_text(50, "there is room");
}

fn the_lock_is_held_from_core_to_core() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let open = || std::fs::File::options().create(true).append(true).open(rig.path("data/lock")).unwrap();
    let (ours, probe) = (open(), open());
    let is_free = || flock(&probe, FlockOperation::NonBlockingLockExclusive).map(|()| flock(&probe, FlockOperation::Unlock).unwrap()).is_ok();
    flock(&ours, FlockOperation::NonBlockingLockExclusive).unwrap();
    let (about, ours) = (ours.metadata().unwrap(), OwnedFd::from(ours));
    core.keep_lock(&ours);
    core.ping();
    drop(ours);
    assert!(!is_free(), "the holder has it");
    // only a file can be locked, so this one is a mistake, and costs nobody the right one
    for wrong in [std::fs::File::open(rig.path("data")).unwrap().into(), rustix::pipe::pipe().unwrap().0] {
        core.keep_lock(&wrong);
        assert_eq!(core.refusal().0, Code::Lock);
    }
    assert!(!is_free());
    core.leave();
    core.attach(&mut rig);
    let given = |core: &mut Core| std::fs::File::from(core.lock.take().expect("the lock comes along")).metadata().unwrap();
    assert_eq!(given(&mut core).ino(), about.ino());
    assert_eq!(core.upgrade(&rig.programs.holder), None);
    core.attach(&mut rig);
    assert_eq!(given(&mut core).ino(), about.ino());
    assert!(!is_free());
    // no child has it, though it goes on when the holder is gone
    let role = crate::rig::service(&rig, "a");
    core.start(&mut rig, 1, shell(role, "exec sleep 60"));
    rig.holder.kill().unwrap();
    rig.wait_until("the holder is gone, and the lock with it", |rig| rig.has_ended() && is_free());
}

/// Asked by this program as somebody else, and on macOS by one that is signed as Deckhand's window is.
fn only_a_window_asks_for_the_core_before() {
    let mut rig = Rig::new();
    let mut core = Core::new(&mut rig);
    let window = copy_signed(&std::env::current_exe().unwrap(), &rig.path("window"), "dev.deckhand.app");
    let other = copy_signed(&std::env::current_exe().unwrap(), &rig.path("other"), "dev.deckhand.other");
    let place = rig.socket().unwrap();
    let ask = |program: &std::path::Path, wish: &str| {
        let output = Command::new(program).args(["window", place.to_str().unwrap(), wish]).output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    };
    for wish in ["status", "previous"] {
        assert_eq!(ask(&other, wish), "", "it is closed without a word");
        let said = ask(&window, wish);
        if cfg!(target_os = "macos") {
            assert!(said.starts_with("Supervision(Supervision { attached: true, failures: 0, gave_up: false"), "{said}");
        } else {
            assert_eq!(said, "", "no window runs there");
        }
    }
    let starts = |rig: &Rig| rig.log().contains("a window asks for the core before this one");
    assert!(!starts(&rig), "a core is there, and none is started beside it");
    core.leave();
    rig.wait_until("the core is gone", |rig| rig.log().contains("the core is gone"));
    assert_eq!(ask(&other, "previous"), "");
    assert!(!starts(&rig));
    let said = ask(&window, "previous");
    assert_eq!((said.contains("attached: false"), starts(&rig)), (cfg!(target_os = "macos"), cfg!(target_os = "macos")), "{said}");
}

//! This program as others whom the holder starts or meets, and as they would be at their worst. It goes by its own name, and
//! by what a test wrote into a file in the data folder: so nothing in the holder has to know of tests.

use std::io::Write;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};
use std::time::Duration;

use deckhand_holder_wire::Versions;
use deckhand_holder_wire::frame::{Frame, measure};
use deckhand_holder_wire::handoff::{GO, Give, TAKE, Took};
use deckhand_holder_wire::message::{Supervise, ToCore, ToHolder};
use deckhand_os::sock;

/// `deckhand-core-serve launch ...`: notes down how it was started.
pub fn core(words: &[&str]) -> ! {
    let ["launch", "--run", run, "--data", data, "--again"] = words else { panic!("a core isn't started so: {words:?}") };
    // it was only just started, and by a process that may still be ending
    std::thread::sleep(Duration::from_millis(50));
    let mut open: Vec<i32> = std::fs::read_dir("/dev/fd").unwrap().filter_map(|e| e.ok()?.file_name().to_str()?.parse().ok()).collect();
    // SAFETY: it only asks for the flags.
    open.retain(|n| unsafe { libc::fcntl(*n, libc::F_GETFD) } != -1);
    open.sort_unstable();
    let leads = rustix::process::getsid(None) == Ok(rustix::process::getpid());
    let about = format!("{} parent={} leads={leads} open={open:?} run={run}\n", std::env::args().next().unwrap(), rustix::process::getppid().unwrap());
    println!("a core's own words");
    std::fs::File::options().create(true).append(true).open(Path::new(data).join("launched")).unwrap().write_all(about.as_bytes()).unwrap();
    exit(0)
}

/// `real window SOCKET WISH`: what a window asks on a link of its own. Prints the answer, or nothing if there is none.
pub fn window(socket: &str, wish: &str) -> ! {
    let socket = sock::connect(Path::new(socket)).unwrap();
    let mut frame = vec![];
    ToHolder::Supervise(if wish == "status" { Supervise::Status } else { Supervise::UsePrevious }).put(&mut frame).unwrap();
    sock::send(&socket, &frame, &[]).unwrap();
    let (mut heard, mut some) = (vec![], [0; 4096]);
    while crate::rig::readable(&socket, crate::rig::SOON) {
        match sock::receive(&socket, &mut some) {
            Ok(got) if got.bytes > 0 => heard.extend(&some[..got.bytes]),
            _ => break,
        }
        if heard.len() > 4 && measure(&heard).is_ok_and(|whole| whole == heard.len()) {
            let said = Frame::parse(&heard, false).unwrap();
            println!("{:?}", ToCore::read(&said).unwrap());
            break;
        }
    }
    exit(0)
}

/// `hold ...`, as an older holder starts a newer one. What it does is in `<data>/stand-in`: `WHEN WHAT`. When: `dry` or
/// `real`. Whatever isn't in there, it leaves to the true program beside it.
pub fn holder(words: &[&str]) -> ! {
    let after = |name: &str| words.iter().position(|w| *w == name).map(|at| words[at + 1]);
    let data = PathBuf::from(after("--data").unwrap());
    let (when, socket) = after("--dry-run-resume").map_or_else(|| ("real", after("--resume").unwrap()), |socket| ("dry", socket));
    let orders = std::fs::read_to_string(data.join("stand-in")).unwrap_or_default();
    let order = orders.lines().filter_map(|line| line.split_once(' ')).find(|(w, _)| *w == when).map_or("", |(_, what)| what);
    // SAFETY: the holder left it open for this program, and nobody else here knows it.
    let socket = unsafe { OwnedFd::from_raw_fd(socket.parse().unwrap()) };
    // SAFETY: a system call without conditions.
    unsafe { libc::alarm(crate::rig::ALARM) };
    let say = |bytes: &[u8]| assert_eq!(rustix::io::write(&socket, bytes).unwrap(), bytes.len());
    let hang = || loop {
        std::thread::sleep(Duration::from_secs(1));
    };
    let hear = |mut into: &mut [u8]| {
        while !into.is_empty() {
            crate::rig::readable(&socket, crate::rig::SOON);
            let got = sock::receive(&socket, into).unwrap();
            assert!(got.bytes > 0, "the giver has gone");
            std::mem::forget(got.fds); // as a holder has them
            into = &mut into[got.bytes..];
        }
    };
    // says that it is there, and goes on when the test wants it to
    let meet = |place: &str| {
        std::fs::write(data.join(format!("at-{place}")), format!("{} {}\n", std::process::id(), after("--keeper").unwrap_or("0"))).unwrap();
        while !data.join(format!("go-{place}")).exists() {
            if !data.exists() {
                exit(1); // the test is over
            }
            std::thread::sleep(Duration::from_micros(200));
        }
    };
    let take = || {
        say(&TAKE);
        let mut head = [0; 16];
        hear(&mut head);
        let Give { descriptors, state } = Give::read(&head).unwrap();
        hear(&mut vec![0; descriptors.div_ceil(64)]);
        hear(&mut vec![0; state]);
        std::fs::write(data.join("took"), "").unwrap(); // a test sees by that who was given anything
    };
    match order {
        "" => {}
        "ends" => exit(1),
        "hangs" => hang(),
        "ends after it took" => {
            take();
            exit(1)
        }
        "hangs after it took" => {
            take();
            // the giver's end is open for as long as this process lives, or it would have to take that for its death
            crate::rig::readable(&socket, Duration::from_secs(crate::rig::ALARM.into()));
            std::fs::write(data.join("let-go"), "").unwrap();
            hang()
        }
        // what was checked is this program; what then asks for everything is another
        "becomes another" => {
            let other = data.join("other");
            if std::env::current_exe().unwrap().canonicalize().unwrap() != other.canonicalize().unwrap() {
                rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::empty()).unwrap();
                let _keep = std::mem::ManuallyDrop::new(socket);
                panic!("{}", Command::new(other).args(words).exec())
            }
            take();
            say(&Took::Dry { revision: 99, wire: deckhand_holder_wire::limits::WIRE }.to_bytes());
            exit(0)
        }
        "is older" => {
            take();
            say(&Took::Dry { revision: 0, wire: Versions { oldest: 1, newest: 1 } }.to_bytes());
            exit(0)
        }
        "speaks another language" => {
            take();
            say(&Took::Dry { revision: 99, wire: Versions { oldest: 7, newest: 9 } }.to_bytes());
            exit(0)
        }
        "says nonsense" => {
            say(b"what is this about?");
            hang()
        }
        // the keeper ends when it has said so, and only then may anybody serve
        "ends when it may go" => {
            take();
            say(&Took::Done.to_bytes());
            let mut go = [0; 4];
            hear(&mut go);
            assert_eq!(go, GO);
            exit(1)
        }
        "waits before it takes" => meet("begin"),
        "waits when it took" => {
            take();
            meet("took");
            say(&Took::Done.to_bytes());
            meet("done");
            exit(1)
        }
        // from here on the path holds another program, that was never checked
        "swaps the file" => {
            let this = std::env::current_exe().unwrap();
            std::fs::rename(data.join("other"), this).unwrap();
        }
        _ => panic!("no stand-in does {order:?}"),
    }
    rustix::io::fcntl_setfd(&socket, rustix::io::FdFlags::empty()).unwrap();
    let program = std::fs::read_to_string(data.join("true-holder")).unwrap();
    let _keep = socket.as_raw_fd();
    std::mem::forget(socket);
    panic!("{}", Command::new(program).args(words).exec())
}

//! The new program by itself, with this test as the older holder that gives it everything. It may serve only after the
//! giver's last word, or when the giver is surely dead: else there could be two owners of one terminal.

use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_holder_wire::Instance;
use deckhand_holder_wire::handoff::{GO, Give, TAKE, Taker, Took};
use deckhand_holder_wire::limits::STATE_MAX;
use deckhand_holder_wire::state::{Owner, State, Watch};
use deckhand_os::{fd, lock, sock};
use rustix::process::{Resource, Rlimit, setrlimit};

use crate::core::Core;
use crate::rig::{Ends, SOON, folder, programs, readable};

pub const TESTS: &[(&str, fn())] = &[
    ("the_new_one_serves_only_after_the_last_word", the_new_one_serves_only_after_the_last_word),
    ("what_isnt_a_holders_state_is_refused", what_isnt_a_holders_state_is_refused),
    ("a_state_that_there_is_no_room_for_is_an_error", a_state_that_there_is_no_room_for_is_an_error),
];

/// What is in every state.
const OWN: [Owner; 2] = [Owner::Listener, Owner::HolderLock];

struct Giver {
    folder: tempfile::TempDir,
    link: Option<OwnedFd>,
    listener: OwnedFd,
    lock: std::fs::File,
    state: State,
    taker: Ends,
}

impl Giver {
    /// The other one has begun, and said that it takes.
    fn new() -> Self {
        Self::waiting(10_000, None)
    }
    fn with_memory(most: u64) -> Self {
        Self::waiting(10_000, Some(most))
    }
    /// `handoff`: so many milliseconds the other one waits for each step (`deckhand_holder::Waits`). `most`: so many bytes, on Linux: macOS refuses a limit that is less than what its libraries take.
    fn waiting(handoff: u64, most: Option<u64>) -> Self {
        let folder = folder();
        std::fs::write(folder.path().join("data/holder-waits.json"), format!(r#"{{"handoff": {handoff}}}"#)).unwrap();
        let text = |name: &str| folder.path().join(name).to_str().unwrap().to_owned();
        std::fs::create_dir(folder.path().join("run/v2")).unwrap();
        std::fs::set_permissions(folder.path().join("run/v2"), std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
        let socket = text("run/v2/holder-00000001.sock");
        let listener = sock::listen(Path::new(&socket)).unwrap();
        let lock = lock::be_the_one(&folder.path().join("run/v2")).unwrap().unwrap();
        let (link, its) = sock::pair().unwrap();
        fd::pass_on(&its).unwrap();
        // nobody's number that it could let go
        let taker = Taker::Real { socket: std::os::fd::AsRawFd::as_raw_fd(&its), keeper: std::process::id() as i32 };
        let mut command = Command::new(programs(folder.path()).holder);
        command.args(taker.arguments(&text("run"), &text("data"))).stdin(Stdio::null());
        crate::rig::before(&mut command, move || {
            if cfg!(target_os = "linux") && most.is_some() {
                setrlimit(Resource::As, Rlimit { current: most, maximum: most })?;
            }
            // SAFETY: a system call without conditions.
            unsafe { libc::alarm(crate::rig::ALARM) };
            Ok(())
        });
        let taker = Ends(command.spawn().unwrap());
        let state =
            State { instance: Instance([7; 16]), mark: vec![], keeps_sessions: true, run_dir: text("run"), data_dir: text("data"), socket, successor: None, watch: Watch::default(), children: vec![] };
        let it = Self { folder, link: Some(link), listener, lock, state, taker };
        assert_eq!(it.hear::<8>(), Some(TAKE));
        it
    }
    /// `None`: it closed its end.
    fn hear<const N: usize>(&self) -> Option<[u8; N]> {
        let (mut words, mut had) = ([0; N], 0);
        while had < N {
            assert!(readable(self.link.as_ref().unwrap(), SOON), "it says nothing");
            match sock::receive(self.link.as_ref().unwrap(), &mut words[had..]) {
                Ok(got) if got.bytes > 0 => had += got.bytes,
                _ => return None,
            }
        }
        Some(words)
    }
    fn say(&self, bytes: &[u8], along: &[BorrowedFd<'_>]) {
        assert_eq!(sock::send(self.link.as_ref().unwrap(), bytes, along).unwrap(), bytes.len());
    }
    fn give(&self, state: &[u8], along: &[BorrowedFd<'_>]) {
        self.say(&Give { descriptors: along.len(), state: state.len() }.to_bytes(), &[]);
        self.say(b"F", along);
        self.say(state, &[]);
    }
    fn give_all(&self) {
        self.give(&self.state.write(&OWN).unwrap(), &[self.listener.as_fd(), self.lock.as_fd()]);
        assert_eq!(self.hear::<16>().and_then(|words| Took::read(&words)), Some(Took::Done));
    }
    /// It ends as one that failed, and has never served.
    fn ends(&mut self) -> Duration {
        let start = Instant::now();
        while self.taker.0.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < SOON, "it goes on");
            assert!(!self.has_served());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(!self.taker.0.wait().unwrap().success());
        assert!(!self.has_served());
        start.elapsed()
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("run/v2/holder.log")).unwrap_or_default()
    }
    fn has_served(&self) -> bool {
        self.log().contains("goes on from an older holder")
    }
    fn serves(&self) {
        let mut core = Core::unattached(self.state.socket.clone().into(), self.taker.0.id() as i32);
        core.attach_there().unwrap();
        core.ping();
        assert!(self.has_served());
    }
}

fn the_new_one_serves_only_after_the_last_word() {
    let it = Giver::new();
    it.give_all();
    it.say(&GO, &[]);
    it.serves();

    // the giver is dead: nobody else can have anything
    let mut it = Giver::new();
    it.give_all();
    it.link = None;
    it.serves();

    let mut it = Giver::new();
    it.give_all();
    it.say(b"NO! ", &[]);
    it.ends();

    // it lives and says nothing: it may have taken everything back
    let mut it = Giver::waiting(300, None);
    it.give_all();
    let waited = it.ends();
    assert!((200..3000).contains(&waited.as_millis()), "{waited:?}");
}

fn what_isnt_a_holders_state_is_refused() {
    let no = |give: &dyn Fn(&Giver)| {
        let mut it = Giver::new();
        give(&it);
        assert_eq!(it.hear::<16>(), None, "it doesn't say that it has everything");
        it.ends();
        assert!(it.log().contains("it can't go on for the older holder"), "{}", it.log());
    };
    let good = |it: &Giver| it.state.write(&OWN).unwrap();
    let elsewhere = |it: &Giver| State { data_dir: "/elsewhere".into(), ..it.state.clone() }.write(&OWN).unwrap();
    let some_file = std::fs::File::open("/dev/null").unwrap();
    no(&|it| it.give(&good(it), &[some_file.as_fd(), it.lock.as_fd()]));
    no(&|it| it.give(&good(it), &[it.listener.as_fd(), it.lock.as_fd(), it.lock.as_fd()]));
    no(&|it| it.give(&good(it), &[it.listener.as_fd(), some_file.as_fd()]));
    // the right folder, and yet the lock is another's; and one that has a lock, and is another folder or a file
    no(&|it| it.give(&good(it), &[it.listener.as_fd(), std::fs::File::open(it.folder.path().join("run/v2")).unwrap().as_fd()]));
    no(&|it| it.give(&good(it), &[it.listener.as_fd(), lock::be_the_one(&it.folder.path().join("run")).unwrap().unwrap().as_fd()]));
    no(&|it| it.give(&good(it), &[it.listener.as_fd(), std::fs::File::create(it.folder.path().join("run/v2/holder.lock")).unwrap().as_fd()]));
    let with_lock = |it: &Giver, lock: &std::fs::File| it.give(&it.state.write(&[OWN[0], OWN[1], Owner::Lock]).unwrap(), &[it.listener.as_fd(), it.lock.as_fd(), lock.as_fd()]);
    no(&|it| with_lock(it, &some_file));
    no(&|it| with_lock(it, &std::fs::File::open(it.folder.path()).unwrap()));
    no(&|it| it.give(b"nothing of the kind", &[it.listener.as_fd()]));
    no(&|it| it.give(&elsewhere(it), &[it.listener.as_fd(), it.lock.as_fd()]));
    no(&|it| it.say(b"DHG1 of the older", &[]));
    // a stream that ends in the middle
    let mut it = Giver::new();
    it.say(&Give { descriptors: 1, state: 1_000_000 }.to_bytes(), &[]);
    it.link = None;
    it.ends();
}

/// A length that isn't true, or no memory for one that is.
fn a_state_that_there_is_no_room_for_is_an_error() {
    let mut it = Giver::with_memory(512 << 20);
    it.say(&Give { descriptors: 0, state: STATE_MAX }.to_bytes(), &[]);
    it.link = None;
    it.ends();
    assert_eq!(it.taker.0.wait().unwrap().signal(), None);
    let why = if cfg!(target_os = "linux") { "memory" } else { "" };
    assert!(it.log().contains("it can't go on for the older holder") && it.log().contains(why), "{}", it.log());
}

//! A holder's life as a process: how it begins, by itself or in the place of an older one, its turns, and its end.

use std::io;
use std::os::fd::RawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use deckhand_holder::{Bounds, Holder, Origin, Over, Place, REVISION};
use deckhand_holder_wire::handoff::Took;
use deckhand_holder_wire::io::{Children as _, Clock as _, Links as _, Machine as _, Read};
use deckhand_holder_wire::limits::{HANDOFF_WAIT, WIRE};
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::state::State;
use deckhand_os::wake::{self, Waker, Wakes};
use deckhand_os::{fd, lock, places, process, sock};

use super::given::Given;
use super::kids::Kids;
use super::log::Log;
use super::{World, folder, upgrade};

/// At the system's word everything ends within this time: launchd gives a job 20 seconds.
const END_WAIT: Duration = Duration::from_secs(2);

/// `hold --run DIR --data DIR`. It listens only once it is sure that no other holder is there.
pub(crate) fn begin(run_dir: &str, data_dir: &str) -> ExitCode {
    // What was left open for it by mistake: whoever waits for the end of that would wait for as long as this process lives.
    // SAFETY: it has opened nothing yet.
    unsafe { fd::close_all_but(&[]) };
    let given = settle();
    let place = match prepare(run_dir) {
        Ok(place) => place,
        Err(why) => return failed(&why),
    };
    let mut log = Log::new(&place);
    let path = place.join(places::HOLDER_LOCK);
    let own_lock = match lock::be_the_one(&path) {
        Ok(Some(own_lock)) => own_lock,
        Ok(None) => {
            let who = lock::signed_by(&path).map(|pid| format!(" (process {pid})")).unwrap_or_default();
            log.say(format_args!("a session holder runs here already{who}, so this one ends"));
            return ExitCode::from(lock::THERE_IS_ONE);
        }
        Err(e) => return failed(&format!("it can't have {}: {e}", path.display())),
    };
    // It is the only one, so what the others left is in nobody's use. (One that answers all the same stays)
    for left in places::holder_sockets(Path::new(run_dir)).unwrap_or_default() {
        if sock::connect(&left).is_err() {
            let _ = std::fs::remove_file(left);
        }
    }
    let mut name = [0; 4];
    // SAFETY: it is writable for its length.
    unsafe { libc::getentropy(name.as_mut_ptr().cast(), name.len()) };
    let socket = place.join(format!("holder-{:08x}.sock", u32::from_ne_bytes(name)));
    let world = sock::listen(&socket).and_then(|listener| World::new(run_dir, data_dir, &socket, [listener, own_lock.into()], log, given));
    let mut world = match world {
        Ok(world) => world,
        Err(e) => return failed(&format!("it can't listen on {}: {e}", socket.display())),
    };
    #[cfg(target_os = "macos")]
    world.log(format_args!("process {} is responsible for what its children ask of macOS", super::responsible::for_this_process()));
    world.log(format_args!("listens on {} (revision {})", socket.display(), REVISION));
    let place = Place { run_dir: run_dir.into(), data_dir: data_dir.into(), socket: socket.to_string_lossy().into_owned() };
    serve(world, Origin::Nothing(place))
}

/// `--resume SOCKET --keeper PID`: this program is in an older holder's place.
pub(crate) fn resume(socket: RawFd, keeper: i32, run_dir: &str, data_dir: &str) -> ExitCode {
    let given = settle();
    let taken = upgrade::inherit(socket, run_dir, data_dir, true, given).and_then(|(world, state, talk)| {
        upgrade::own_it(&talk, keeper)?;
        Ok((world, state))
    });
    match taken {
        Ok((world, state)) => serve(world, Origin::Upgraded(state)),
        Err(e) => {
            Log::new(&folder(run_dir)).say(format_args!("it can't go on for the older holder: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// `--dry-run-resume SOCKET`: whether it could.
pub(crate) fn try_to_resume(socket: RawFd, run_dir: &str, data_dir: &str) -> ExitCode {
    let given = settle();
    let could = upgrade::inherit(socket, run_dir, data_dir, false, given).and_then(|(_, _, talk)| talk.say_took(Took::Dry { revision: REVISION, wire: WIRE }, Instant::now() + HANDOFF_WAIT));
    match could {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            Log::new(&folder(run_dir)).say(format_args!("it couldn't go on for the older holder: {e}"));
            ExitCode::FAILURE
        }
    }
}

/// The keeper's way: there is nowhere to return to.
pub(super) fn serve_adopted(world: World, state: State, why: String) -> ! {
    serve(world, Origin::Adopted { state, why });
    // SAFETY: it ends this process, whose stack is a copy of the holder's that forked it: nothing there is to be done.
    unsafe { libc::_exit(0) }
}

fn failed(why: &str) -> ExitCode {
    eprintln!("deckhand-core: {why}");
    ExitCode::FAILURE
}

/// Whatever it was started by: nothing of that is left in how this process works. The system's word to end waits until
/// [`told_to_stop`] can hear it: it may have been said to the older holder, whose place this program took.
pub(crate) fn settle() -> Given {
    process::reset_signals_but(Some(libc::SIGTERM)); // a child would inherit what is ignored
    // SAFETY: it needs no code of ours. A write to something closed is an error then, and no end.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let _ = fd::keep_inherited(); // without a list of what is open, a child still lets go of everything
    let _ = rustix::process::setsid(); // an error: it leads its session already
    let _ = rustix::process::chdir("/"); // no folder is kept from being unmounted
    Given::take()
}

/// `<run>/v2`, where only this user can go. That is what keeps others out.
pub(crate) fn prepare(run_dir: &str) -> Result<std::path::PathBuf, String> {
    let place = folder(run_dir);
    let made = std::fs::DirBuilder::new().mode(0o700).create(&place);
    if let Err(e) = made.or_else(|e| if e.kind() == io::ErrorKind::AlreadyExists { Ok(()) } else { Err(e) }) {
        return Err(format!("{} can't be made: {e}", place.display()));
    }
    for (path, others) in [(Path::new(run_dir), 0o022), (&place, 0o077)] {
        // not through a link: somebody else could have put it there
        let about = path.symlink_metadata().map_err(|e| format!("{}: {e}", path.display()))?;
        if !about.is_dir() || about.uid() != rustix::process::geteuid().as_raw() || about.mode() & others != 0 {
            return Err(format!("{} isn't a folder of this user's that nobody else can {}", path.display(), if others == 0o022 { "change" } else { "enter" }));
        }
    }
    Ok(place)
}

fn serve(mut world: World, origin: Origin) -> ExitCode {
    let pid = i32::try_from(std::process::id()).expect("a process's number is one");
    let mut holder = Holder::new(&mut world, origin, pid, Bounds::default());
    let mut wants = vec![];
    while holder.over().is_none() {
        holder.interest(&mut wants);
        let Some(ready) = world.wait(&wants, holder.next_deadline()) else {
            world.end_everything();
            return ExitCode::SUCCESS;
        };
        // Nothing that goes wrong in a turn is worth everybody's sessions
        if let Err(panic) = catch_unwind(AssertUnwindSafe(|| holder.turn(&mut world, &ready))) {
            if cfg!(debug_assertions) {
                resume_unwind(panic);
            }
            world.log(format_args!("a turn failed: this is a mistake in the holder. It goes on"));
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    debug_assert_ne!(holder.over(), Some(Over::Replaced), "then this program would be gone");
    ExitCode::SUCCESS
}

/// Is woken when the system wants this process to end: at a logout, or by `launchctl`. A keeper asks for one of its own.
pub(super) fn told_to_stop() -> io::Result<Wakes> {
    static STOP: AtomicPtr<Waker> = AtomicPtr::new(std::ptr::null_mut());
    extern "C" fn told(_: libc::c_int) {
        // SAFETY: it points to a waker that is never freed, or to nothing. `wake` is one system call, which may be made here.
        if let Some(waker) = unsafe { STOP.load(Ordering::Relaxed).as_ref() } {
            waker.wake();
        }
    }
    let (waker, wakes) = wake::pair()?;
    STOP.store(Box::into_raw(Box::new(waker)), Ordering::Relaxed);
    let told: extern "C" fn(libc::c_int) = told;
    // SAFETY: the handler only does what a handler may.
    unsafe { libc::signal(libc::SIGTERM, told as libc::sighandler_t) };
    process::let_through(libc::SIGTERM);
    Ok(wakes)
}

impl World {
    /// The system wants this process to end, so its children have to end too. A terminal's programs are hung up; the others,
    /// a service for one, would never hear of it, and are told. Their pipes stay open, or one that says something while it
    /// cleans up would end right there.
    fn end_everything(&mut self) {
        let all = self.kids.running();
        self.log(format_args!("the system tells it to end: so do its {} children", all.len()));
        self.stop_listening();
        for (key, on_a_terminal) in all {
            if on_a_terminal {
                self.close(key);
                self.signal(key, libc::SIGHUP as u8, Whom::Process);
            } else {
                self.signal(key, libc::SIGTERM as u8, Whom::Group);
            }
        }
        self.wait_for_the_end();
        for (key, _) in self.kids.running() {
            self.signal(key, libc::SIGKILL as u8, Whom::Group);
        }
        self.wait_for_the_end();
    }

    /// Of all children, but not longer than half of the time there is. What they say meanwhile is read and thrown away: one
    /// that finds its pipe full never comes to the end of its cleaning up.
    fn wait_for_the_end(&mut self) {
        let until = self.now().after(END_WAIT / 2);
        let mut words = vec![0; 64 << 10];
        while self.now() < until && !self.kids.running().is_empty() {
            let mut heard = false;
            for (key, _) in self.kids.running() {
                self.kids.started(key); // one that never ran is let go by this, and by nothing else
                for read in [Kids::read_output, Kids::read_errors] {
                    heard |= matches!(read(&self.kids, key, &mut words), Read::Bytes(_));
                }
            }
            let _ = self.kids.look();
            while self.ended().is_some() {}
            if !heard {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

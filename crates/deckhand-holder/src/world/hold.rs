//! A holder's life as a process: how it begins, by itself or in the place of an older one, its turns, and its end.

use std::io;
use std::os::fd::RawFd;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use deckhand_holder::{Bounds, Holder, Origin, Over, Place, REVISION};
use deckhand_holder_wire::handoff::Took;
use deckhand_holder_wire::io::{Children as _, Clock as _, Links as _, Machine as _, Read};
use deckhand_holder_wire::launch::Kind;
use deckhand_holder_wire::limits::WIRE;
use deckhand_holder_wire::message::Whom;
use deckhand_holder_wire::state::State;
use deckhand_os::wake::{self, Waker, Wakes};
use deckhand_os::{fd, lock, machine, places, process, sock};

use super::given::Given;
use super::kids::Kids;
use super::log::Log;
use super::{World, folder, upgrade, waits};

/// `hold --run DIR --data DIR`. It listens only once it is sure that no other holder is there.
pub(crate) fn begin(run_dir: &str, data_dir: &str) -> ExitCode {
    // What was left open for it by mistake: whoever waits for the end of that would wait for as long as this process lives.
    // SAFETY: it has opened nothing yet.
    unsafe { fd::close_all_but(&[]) };
    let given = settle();
    let place = match places::prepare_run(Path::new(run_dir)) {
        Ok(place) => place,
        Err(why) => return failed(&why),
    };
    let mut log = Log::new(&place);
    let own_lock = match lock::take(&place, Instant::now() + waits(data_dir).other) {
        Ok(Some(own_lock)) => own_lock,
        Ok(None) => {
            log.say(format_args!("a session holder runs here already, so this one ends"));
            return ExitCode::from(lock::THERE_IS_ONE);
        }
        Err(why) => return failed(&why),
    };
    // It is the only one, so what the others left is in nobody's use. (One that answers all the same stays)
    for left in places::holder_sockets(Path::new(run_dir)).unwrap_or_default() {
        if sock::connect(&left).is_err() {
            let _ = std::fs::remove_file(left);
        }
    }
    let mut name = [0; 4];
    machine::random(&mut name);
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
        upgrade::own_it(&talk, keeper, waits(data_dir).handoff)?;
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
    let could =
        upgrade::inherit(socket, run_dir, data_dir, false, given).and_then(|(_, _, talk)| talk.say_took(Took::Dry { revision: REVISION, wire: WIRE }, Instant::now() + waits(data_dir).handoff));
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
/// [`signals`] can hear it: it may have been said to the older holder, whose place this program took.
pub(crate) fn settle() -> Given {
    process::reset_signals_but(&[libc::SIGTERM]); // a child would inherit what is ignored
    process::ignore_broken_pipes();
    let _ = fd::keep_inherited(); // without a list of what is open, a child still lets go of everything
    let _ = rustix::process::setsid(); // an error: it leads its session already
    let _ = rustix::process::chdir("/"); // no folder is kept from being unmounted
    Given::take()
}

fn serve(mut world: World, origin: Origin) -> ExitCode {
    let pid = i32::try_from(std::process::id()).expect("a process's number is one");
    let bounds = Bounds { waits: waits(&world.data_dir), ..Bounds::default() };
    let mut holder = Holder::new(&mut world, origin, pid, bounds);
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

/// A service writer can end with no other traffic to wake the holder. Its end must not
/// wait for a core to reconnect. Keep that wake separate from the request to shut down.
pub(super) fn signals() -> io::Result<(Wakes, Wakes)> {
    static STOP: AtomicPtr<Waker> = AtomicPtr::new(std::ptr::null_mut());
    static CHILD: AtomicPtr<Waker> = AtomicPtr::new(std::ptr::null_mut());
    extern "C" fn told(signal: libc::c_int) {
        let target = if signal == libc::SIGTERM { &STOP } else { &CHILD };
        // SAFETY: it points to a waker that is never freed, or to nothing. `wake` is one system call, which may be made here.
        if let Some(waker) = unsafe { target.load(Ordering::Relaxed).as_ref() } {
            waker.wake();
        }
    }
    let listen = |signal, target: &AtomicPtr<Waker>| -> io::Result<Wakes> {
        let (waker, wakes) = wake::pair()?;
        target.store(Box::into_raw(Box::new(waker)), Ordering::Relaxed);
        let told: extern "C" fn(libc::c_int) = told;
        // SAFETY: the handler only does what a handler may.
        unsafe { libc::signal(signal, told as libc::sighandler_t) };
        process::let_through(signal);
        Ok(wakes)
    };
    Ok((listen(libc::SIGTERM, &STOP)?, listen(libc::SIGCHLD, &CHILD)?))
}

impl World {
    /// The system wants this process to end, so its children have to end too. A terminal's programs are hung up; the others,
    /// a service for one, would never hear of it, and are told. Their pipes stay open, or one that says something while it
    /// cleans up would end right there.
    fn end_everything(&mut self) {
        let all = self.kids.running();
        self.log(format_args!("the system tells it to end: so do its {} children", all.len()));
        self.stop_listening();
        for (key, kind) in all {
            if kind == Kind::Terminal {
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

    /// Of all children, but not for long: launchd gives a job 20 seconds for all of its end. What they say meanwhile is read and thrown away: one
    /// that finds its pipe full never comes to the end of its cleaning up.
    fn wait_for_the_end(&mut self) {
        let until = self.now().after(waits(&self.data_dir).end);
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
            while let Some(key) = self.ended() {
                if self.kids.kind(key) == Some(Kind::Stdio) {
                    self.signal(key, libc::SIGKILL as u8, Whom::Group); // as ever: `Holder::some_ended`
                }
                self.reap(key);
            }
            if !heard {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }
}

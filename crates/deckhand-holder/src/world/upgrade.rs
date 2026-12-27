//! Another program takes this holder's place, in the same process: so its children stay its children. In this order, and
//! after each step but the last this holder can still go on as if nothing had been asked:
//!
//! 1. The file is one of ours ([`super::check`]). That only finds mistakes early, since it can be another one a moment later.
//! 2. A try: the new program is started beside this one, gets a copy of everything, and says what it is and that it could go
//!    on with it. It touches nothing.
//! 3. A copy of this holder is forked, the keeper ([`super::keeper`]). It has everything too, so no terminal is hung up when
//!    this program ends.
//! 4. `execve`. All that this process has open is closed by it, but for a socket to the keeper.
//! 5. The keeper looks at who came, by the kernel's word and not by the file's, and hands everything over.
//!
//! A limit for 1 and 2 together, and one for each step of 5.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use deckhand_holder::REVISION;
use deckhand_holder_wire::Versions;
use deckhand_holder_wire::handoff::{Taker, Took, may_take_over};
use deckhand_holder_wire::io::Upgraded;
use deckhand_holder_wire::message::{Code, Fault};
use deckhand_holder_wire::state::{Owner, State};
use deckhand_os::{fd, process};
use deckhand_trust::kernel::{CodeIdentity, code_of_peer, code_of_self, image_allowed, peer_is, self_peer};
use deckhand_trust::{Decision, own_uid};
use rustix::process::{Pid, WaitOptions};

use super::given::Given;
use super::handoff::{Taken, Talk, pair};
use super::keeper::{Keeper, keep};
use super::log::Log;
use super::{World, check, everything, waits};

const fn refused(why: &'static str) -> Fault {
    Fault(Code::Upgrade, why)
}

impl World {
    pub(super) fn do_upgrade(&mut self, program: &str, core: Versions, state: &State) -> Upgraded {
        let (now, until) = (Instant::now(), Instant::now() + waits(&self.data_dir).dry_run);
        let Err(why) = self.replace(program, core, state, now, until);
        Upgraded::Refused(why)
    }

    fn replace(&mut self, program: &str, core: Versions, state: &State, since: Instant, until: Instant) -> Result<std::convert::Infallible, Fault> {
        if let Err(why) = check::ask(&check::Question::Core(Path::new(program)), until) {
            self.log.say(format_args!("{program}: {why}"));
            return Err(refused("the file isn't a session holder of Deckhand's, signed as this one is"));
        }
        let checked = since.elapsed();
        let has: Vec<_> = everything(&self.links, &self.kids).collect();
        let owners: Vec<_> = has.iter().map(|(owner, _)| *owner).collect();
        let bytes = Taken(state.write(&owners).map_err(|e| refused(e.0))?);
        let own = code_of_self();
        let (revision, wire) = dry_run(program, state, &bytes, &has, own.as_ref(), until).map_err(|why| {
            self.log.say(format_args!("the try of {program}: {why}"));
            refused("the new program couldn't go on with what this one has")
        })?;
        may_take_over(revision, wire, REVISION, core)?;
        self.log.say(format_args!(
            "the new program can go on with it (its file took {} ms to check, the try {} ms, for {} bytes)",
            checked.as_millis(),
            (since.elapsed() - checked).as_millis(),
            bytes.0.len()
        ));

        let Err((what, error)) = self.exec(program, state, bytes, own);
        self.log.say(format_args!("{what}: {error}"));
        Err(refused(what))
    }

    /// Comes back only if it didn't work, with everything as it was. If the system wants this process to end, that is said once,
    /// and maybe just now: then this program hears it, or the next one. Only if that one was started and then fails, the word
    /// is gone with it, and the keeper goes on.
    fn exec(&mut self, program: &str, state: &State, bytes: Taken, own: Option<CodeIdentity>) -> Result<std::convert::Infallible, (&'static str, io::Error)> {
        process::hold_back(libc::SIGTERM);
        let Err(why) = if self.is_told_to_stop() { Err(("the system has told this holder to end", io::ErrorKind::Interrupted.into())) } else { self.exec_now(program, state, bytes, own) };
        process::let_through(libc::SIGTERM);
        Err(why)
    }

    fn exec_now(&mut self, program: &str, state: &State, bytes: Taken, own: Option<CodeIdentity>) -> Result<std::convert::Infallible, (&'static str, io::Error)> {
        let at = |what: &'static str| move |e: io::Error| (what, e);
        let program = CString::new(program).map_err(|e| ("the new program's path", e.into()))?;
        let (talk, its) = pair().map_err(at("no socket for the keeper"))?;
        // Everything closes when the program starts, also what a mistake would have left open
        fd::keep_inherited().map_err(at("what is open couldn't be listed"))?;
        let me = self_peer();
        let numbers: Vec<(Owner, RawFd)> = everything(&self.links, &self.kids).map(|(owner, fd)| (owner, fd.as_raw_fd())).collect();
        let keeper = Keeper { talk: talk.number(), holder: me, own, state: bytes, has: numbers, run_dir: state.run_dir.clone(), given: self.given, within: waits(&state.data_dir).handoff };
        let keeper = process::fork(keeper, keep).map_err(at("the keeper couldn't be forked"))?;
        drop(talk);
        let started = self.become_it(&program, state, &its, keeper);
        // SIGKILL can't be refused, and it is our child
        let _ = process::signal(keeper, libc::SIGKILL);
        while rustix::process::waitpid(Some(keeper), WaitOptions::empty()).is_err_and(|e| e == rustix::io::Errno::INTR) {}
        self.given.take_again();
        Err(("the new program couldn't be started", started))
    }

    fn become_it(&self, program: &CString, state: &State, its: &OwnedFd, keeper: Pid) -> io::Error {
        let taker = Taker::Real { socket: its.as_raw_fd(), keeper: keeper.as_raw_nonzero().get() };
        let arguments = taker.arguments(&state.run_dir, &state.data_dir).into_iter().map(CString::new).collect::<Result<Vec<_>, _>>();
        let arguments = match arguments {
            Ok(arguments) => arguments,
            Err(e) => return e.into(),
        };
        let pointers: Vec<_> = [program.as_ptr()].into_iter().chain(arguments.iter().map(|a| a.as_ptr())).chain([std::ptr::null()]).collect();
        if let Err(e) = fd::pass_on(its) {
            return e;
        }
        self.given.give_back(); // the new program takes note of it as this one did
        // SAFETY: the list ends with a null, and all that it points to lives here. If it comes back, nothing has happened.
        unsafe { libc::execv(program.as_ptr(), pointers.as_ptr()) };
        io::Error::last_os_error()
    }
}

/// Starts it beside this program, which goes on whatever it does. What it is: its revision, and the wire that it speaks.
fn dry_run(program: &str, state: &State, bytes: &Taken, has: &[(Owner, BorrowedFd<'_>)], own: Option<&CodeIdentity>, until: Instant) -> io::Result<(u32, Versions)> {
    // It gets no lock, only something that looks like one: if it hangs, it would keep them longer than this holder lives
    let (folder, file) = (File::open(super::folder(&state.run_dir))?, File::open(program)?);
    let shown = has.iter().map(|(owner, fd)| match owner {
        Owner::HolderLock => folder.as_fd(),
        Owner::Lock => file.as_fd(),
        _ => *fd,
    });
    let shown: Vec<_> = shown.collect();
    let (talk, its) = pair()?;
    fd::pass_on(&its)?; // it is closed here before anything else is started
    let arguments = Taker::Dry { socket: its.as_raw_fd() }.arguments(&state.run_dir, &state.data_dir);
    let mut child = Command::new(program).args(arguments).stdin(Stdio::null()).spawn()?;
    drop(its);
    let answer = (|| {
        let (peer, token) = talk.who_takes(until)?;
        let who = peer_is(own_uid(), i64::from(child.id()), peer);
        let its = code_of_peer(&token);
        let what = image_allowed(own, its.as_ref());
        if (who, what) != (Decision::Allow, Decision::Allow) {
            return Err(io::Error::other(format!("it isn't one of ours ({}, {}: {its:?}, and this is {own:?})", who.odin_name(), what.odin_name())));
        }
        talk.give(&bytes.0, &shown, until)?;
        talk.took(until)
    })();
    // If it said nothing of use, there is nothing to wait for
    let ended = check::wait(&mut child, if answer.is_ok() { until } else { Instant::now() });
    match answer? {
        Took::Dry { revision, wire } if ended.is_some_and(|status| status.success()) => Ok((revision, wire)),
        took => Err(io::Error::other(format!("it said {took:?}, and its end was {ended:?}"))),
    }
}

// ---- the new program

/// Goes on with what an older holder left, as far as anybody can without owning it: everything that can fail is done here.
/// `socket`: the number of the one descriptor that this program was started with. `ours`: this process is the children's
/// parent, as it always was.
pub(super) fn inherit(socket: RawFd, run_dir: &str, data_dir: &str, ours: bool, given: Given) -> io::Result<(World, State, Talk)> {
    // SAFETY: it asks for a number's flags, and says so if nothing is open there.
    if socket < 3 || unsafe { libc::fcntl(socket, libc::F_GETFD) } == -1 {
        return Err(io::Error::other("no such socket was left open"));
    }
    // SAFETY: it is open, and this program, which has just begun, knows nobody else who has it.
    let talk = Talk::inherited(unsafe { OwnedFd::from_raw_fd(socket) })?;
    let (bytes, descriptors) = talk.take(Instant::now() + waits(data_dir).handoff)?;
    let (state, owners) = State::read(&bytes.0, descriptors.len()).map_err(|e| io::Error::other(e.0))?;
    if (state.run_dir.as_str(), state.data_dir.as_str()) != (run_dir, data_dir) {
        return Err(io::Error::other("it is the state of a holder that lives elsewhere"));
    }
    let has: Vec<_> = owners.into_iter().zip(descriptors).collect();
    for (owner, fd) in &has {
        super::is_what_it_is_said_to_be(*owner, fd, &state, ours).map_err(io::Error::other)?;
    }
    let world = World::with(&state, has, ours, Log::new(&super::folder(run_dir)), given)?;
    Ok((world, state, talk))
}

/// Everything is this process's when this comes back, and nobody else's. An error: it is the keeper's, and this program has
/// to end. `keeper`: this process's child, which has nothing more to do then.
pub(super) fn own_it(talk: &Talk, keeper: i32, within: Duration) -> io::Result<()> {
    let until = Instant::now() + within;
    // If the keeper is dead, that is seen when it is asked whether to go
    let _ = talk.say_took(Took::Done, until);
    if !talk.may_go(until) {
        return Err(io::Error::other("the keeper didn't let this program go on: it keeps everything itself"));
    }
    if let Some(keeper) = Pid::from_raw(keeper).filter(|k| *k != Pid::INIT) {
        // It ends right after its last word. If that takes longer, it is a stray, which is looked for anyway
        for _ in 0..100 {
            if !matches!(process::reap(keeper), Ok(None)) {
                break;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
    Ok(())
}

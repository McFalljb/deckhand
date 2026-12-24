//! The keeper: a copy of a holder, forked just before another program takes its place. For that moment nobody else has the
//! terminals. It hands them over to the program that came, if that is one of ours. If none comes, or it fails, the keeper
//! **adopts**: it goes on as the holder itself, for as long as there are children. They aren't its own, but nobody hung
//! them up.
//!
//! It never became another program after its fork, so it may ask only the kernel who somebody is (`deckhand_trust::kernel`):
//! that is why a holder that adopted does no upgrade and starts no core.
//!
//! **Never two owners:** the program that came serves only after the keeper's `GO`. Before the keeper adopts, it ends that
//! program's process, which has no right to be the holder any more, and it keeps its end of the socket open, so that nobody
//! takes it for dead.

use std::os::fd::{AsFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::time::{Duration, Instant};

use deckhand_holder_wire::handoff::Took;
use deckhand_holder_wire::limits::HANDOFF_WAIT;
use deckhand_holder_wire::state::{Owner, State};
use deckhand_os::{fd, lock, process, sock};
use deckhand_trust::kernel::{CodeIdentity, code_of_peer, image_allowed, successor_allowed};
use deckhand_trust::{Decision, Peer, own_uid};
use rustix::process::{Pid, getppid};

use super::given::Given;
use super::handoff::{Taken, Talk};
use super::log::Log;
use super::{World, hold};

/// What goes through the fork: numbers and bytes, since the descriptors themselves stay the holder's.
pub(super) struct Keeper {
    pub talk: RawFd,
    /// The holder's process, as the program that it was.
    pub holder: Peer,
    pub own: Option<CodeIdentity>,
    pub state: Taken,
    pub has: Vec<(Owner, RawFd)>,
    pub run_dir: String,
    pub given: Given,
}

pub(super) fn keep(it: Keeper) -> ! {
    process::reset_signals();
    // SAFETY: it needs no code of ours. As in every Rust program: a write to something closed is an error, and no end.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    let numbers: Vec<_> = it.has.iter().map(|(_, n)| *n).chain([it.talk]).collect();
    // SAFETY: what owns the others is in the holder's stack frames, to which this copy never returns.
    unsafe { fd::close_all_but(&numbers) };
    // SAFETY: the same: here nobody else has these, and each number is there once.
    let own = |n: RawFd| unsafe { OwnedFd::from_raw_fd(n) };
    let has: Vec<_> = it.has.iter().map(|(owner, n)| (*owner, own(*n))).collect();
    let mut log = Log::new(&super::folder(&it.run_dir));
    let talk = Talk::inherited(own(it.talk));

    let handed_over = match &talk {
        Ok(talk) => hand_over(&it, talk, &has.iter().map(|(_, fd)| fd.as_fd()).collect::<Vec<_>>()),
        Err(e) => Err(format!("its socket: {e}")),
    };
    let Err(why) = handed_over else {
        // SAFETY: it ends this copy, and nothing of the holder's is done at its end.
        unsafe { libc::_exit(0) }
    };
    log.say(format_args!("the keeper goes on as the holder, because of the new program: {why}"));
    end_the_other(&it.holder, &mut log);
    // Never closed while this process lives: that would say it is dead. No test can show it, since whoever could hear that was
    // ended just above, but for one that is stuck in the system
    std::mem::forget(talk);
    let (state, _) = State::read(&it.state.0, has.len()).expect("this very program wrote it");
    let listener = has.iter().find(|(owner, _)| *owner == Owner::Listener);
    if let Some((_, listener)) = listener {
        // On Linux whoever connects is told now that it is this process that listens
        let _ = sock::listen_again(listener);
    }
    let world = World::with(&state, has, false, log, it.given).expect("this very process had all of it");
    lock::sign(world.links.own_lock());
    hold::serve_adopted(world, state, format!("the new session holder didn't take over: {why}"))
}

fn hand_over(it: &Keeper, talk: &Talk, has: &[BorrowedFd<'_>]) -> Result<(), String> {
    let limit = || Instant::now() + HANDOFF_WAIT;
    let (peer, token) = talk.who_takes(limit()).map_err(|e| format!("it never came ({e})"))?;
    let who = successor_allowed(own_uid(), it.holder.pid, it.holder.pidversion, peer);
    let what = image_allowed(it.own.as_ref(), code_of_peer(&token).as_ref());
    if (who, what) != (Decision::Allow, Decision::Allow) {
        return Err(format!("it isn't one of ours ({}, {})", who.odin_name(), what.odin_name()));
    }
    talk.give(&it.state.0, has, limit()).map_err(|e| format!("it stopped while it took over ({e})"))?;
    match talk.took(limit()) {
        Ok(Took::Done) => talk.go(limit()).map_err(|e| format!("it ended just before it could serve ({e})")),
        Ok(Took::Dry { .. }) => Err("it took this for a try".into()),
        Err(e) => Err(format!("it didn't say that it took over ({e})")),
    }
}

/// The process that was the holder, whatever it runs now: it is this one's parent for as long as it lives, so its number
/// can't be anybody else's. Then its children are nobody's, and can end for good.
fn end_the_other(holder: &Peer, log: &mut Log) {
    let is_there = || getppid().map(|p| p.as_raw_nonzero().get()) == Some(holder.pid);
    if !is_there() {
        return;
    }
    log.say(format_args!("it still runs (process {}), and is ended", holder.pid));
    if let Some(pid) = Pid::from_raw(holder.pid) {
        let _ = process::signal(pid, libc::SIGKILL);
    }
    let since = Instant::now();
    while is_there() && since.elapsed() < Duration::from_secs(1) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

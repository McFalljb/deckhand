//! Whoever looks for the session holder, and starts one if nobody is there: by the launcher's own code, and on a thread, since
//! the system is asked who somebody is. The link ([`super::Link`]) has one look at a time under way, and is told by its end. One
//! that hangs is waited for all the same: another one would only hang beside it.

use std::{
    io,
    os::fd::OwnedFd,
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, TryRecvError},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_core::engine::io::ProcessId;
use deckhand_holder_wire::attach::{HolderStart, holder_start};
use deckhand_os::{
    lock, places,
    process::{self, Life},
    wake::Waker,
};
use rustix::process::{Pid, Signal};

use crate::launch::{self, Found, HolderReach, system::System};

/// Somebody who listens as a holder and is Deckhand's.
#[derive(Debug)]
pub struct There {
    /// Nothing was said on it yet.
    pub link: OwnedFd,
    pub who: ProcessId,
    /// It was started just now, and is this process's child: whoever starts it reaps it.
    pub child: Option<Pid>,
}
/// Why there is no holder for this core just now.
#[derive(Debug)]
pub enum Not {
    /// One is there, or may be, and can't be used.
    IsAway(String),
    /// Nobody is there, and none can be started.
    IsNone(String),
    /// A holder from another build is running and awaits `holder.replace`.
    Foreign { who: ProcessId, sessions: u32, why: String },
}
/// Looks for the holder, and says on the way what a log should have. With `true` one is started if nobody is there.
pub type Looks = Arc<dyn Fn(bool, &mut dyn FnMut(String)) -> Result<Option<There>, Not> + Send + Sync>;

/// The real one. `this`, `files`: see [`launch::start_holder`].
pub fn looks(system: System, run: PathBuf, data: PathBuf, this: Option<String>, files: Option<u64>) -> Looks {
    Arc::new(move |starts, say| {
        let there = |it: Found, child| There { link: it.socket, who: ProcessId { pid: it.pid.as_raw_nonzero().get().unsigned_abs(), started: it.born }, child };
        let found = launch::reach_holder(&system, &run, say);
        let reach = match found {
            Ok(HolderReach::Foreign(f)) => {
                let who = ProcessId { pid: f.pid.as_raw_nonzero().get().unsigned_abs(), started: f.born };
                return Err(Not::Foreign { who, sessions: 0, why: f.why });
            }
            Ok(HolderReach::Found(it)) => Ok(Some(it)),
            Ok(HolderReach::None) => Ok(None),
            Err(why) => Err(why),
        };
        if holder_start(!matches!(reach, Ok(None))) == HolderStart::Away || !starts {
            return reach.map(|found| found.map(|it| there(it, None))).map_err(Not::IsAway);
        }
        let started = launch::start_holder(&system, &run, &data, this.clone(), files, Instant::now() + system.limit, say);
        started.map(|(found, child)| Some(there(found, child))).map_err(|why| {
            // (a holder has this lock for as long as it lives)
            let is_none = matches!(lock::take(&places::run_v2(&run), Instant::now()), Ok(Some(_)));
            if is_none { Not::IsNone(why) } else { Not::IsAway(why) }
        })
    })
}

/// What came of a look, and what is for the log.
pub(super) struct Looked {
    pub found: Result<Option<There>, Not>,
    pub notes: Vec<String>,
}
/// Has a thread of its own do this. `waker`: told at the end, also if it breaks off, or never begins.
pub(crate) fn beside<T: Send + 'static>(name: &str, waker: Waker, does: impl FnOnce() -> T + Send + 'static) -> io::Result<Receiver<T>> {
    struct WakesAtTheEnd(Waker);
    impl Drop for WakesAtTheEnd {
        fn drop(&mut self) {
            self.0.wake();
        }
    }
    let (wakes, (to, from)) = (WakesAtTheEnd(waker), mpsc::channel());
    thread::Builder::new().name(name.into()).spawn(move || {
        let (_wakes, to) = (wakes, to);
        let _ = to.send(does()); // (an error: this core has ended)
    })?;
    Ok(from)
}
/// Stop a previously identified holder process using verified `(pid, born)` identity (`SIGTERM`, then `SIGKILL`).
/// Never signals a recycled PID (`born` mismatch).
pub(super) fn stop_holder_process(who: ProcessId, say: &mut dyn FnMut(String)) -> Result<(), String> {
    let pid = i32::try_from(who.pid).ok().and_then(Pid::from_raw).filter(|_| who.started != 0).ok_or_else(|| format!("cannot verify holder process {}", who.pid))?;
    if process::life(pid, who.started) == Life::Ended {
        return Ok(());
    }
    if let Err(e) = process::signal_verified(pid, who.started, Signal::TERM.as_raw(), false) {
        if process::life(pid, who.started) == Life::Ended {
            return Ok(());
        }
        return Err(format!("could not stop session holder (pid {}): {e}", who.pid));
    }
    say(format!("sent SIGTERM to session holder (pid {})", who.pid));
    let term_until = Instant::now() + Duration::from_secs(2);
    while Instant::now() < term_until {
        if process::life(pid, who.started) == Life::Ended {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    if let Err(e) = process::signal_verified(pid, who.started, Signal::KILL.as_raw(), false) {
        if process::life(pid, who.started) == Life::Ended {
            return Ok(());
        }
        return Err(format!("could not force-stop session holder (pid {}): {e}", who.pid));
    }
    say(format!("sent SIGKILL to unresponsive session holder (pid {})", who.pid));
    let kill_until = Instant::now() + Duration::from_secs(1);
    while Instant::now() < kill_until {
        if process::life(pid, who.started) == Life::Ended {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(25));
    }
    Err(format!("session holder (pid {}) did not exit after SIGKILL", who.pid))
}

/// A look that is under way.
pub(super) struct Looking(Receiver<Looked>);
impl Looking {
    pub fn begin(looks: Looks, starts: bool, waker: Waker) -> io::Result<Self> {
        let looks = move || {
            let mut notes = vec![];
            let found = looks(starts, &mut |line| notes.push(line));
            Looked { found, notes }
        };
        beside("the session holder", waker, looks).map(Self)
    }
    pub fn begin_after(before: impl FnOnce(&mut dyn FnMut(String)) -> Result<(), String> + Send + 'static, looks: Looks, starts: bool, waker: Waker) -> io::Result<Self> {
        let task = move || {
            let mut notes = vec![];
            let found = match before(&mut |line| notes.push(line)) {
                Ok(()) => looks(starts, &mut |line| notes.push(line)),
                Err(why) => Err(Not::IsAway(why)),
            };
            Looked { found, notes }
        };
        beside("the session holder", waker, task).map(Self)
    }
    pub fn end(&self) -> Option<Looked> {
        match self.0.try_recv() {
            Ok(looked) => Some(looked),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Looked { found: Err(Not::IsAway("whoever looked for it broke off".into())), notes: vec![] }),
        }
    }
}

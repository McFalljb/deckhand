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
    time::Instant,
};

use deckhand_core::engine::io::ProcessId;
use deckhand_holder_wire::attach::{HolderStart, holder_start};
use deckhand_os::{lock, places, wake::Waker};
use rustix::process::Pid;

use crate::launch::{self, Reached, system::System};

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
}
/// Looks for the holder, and says on the way what a log should have. With `true` one is started if nobody is there.
pub type Looks = Arc<dyn Fn(bool, &mut dyn FnMut(String)) -> Result<Option<There>, Not> + Send + Sync>;

/// As a launch does it. `files`: see [`launch::start_holder`].
pub fn looks(system: System, run: PathBuf, data: PathBuf, files: Option<u64>) -> Looks {
    Arc::new(move |starts, say| {
        let there = |it: Reached, child| There { link: it.link, who: ProcessId { pid: it.pid.as_raw_nonzero().get().unsigned_abs(), started: it.born }, child };
        let found = launch::reach_holder(&run, say);
        if holder_start(!matches!(found, Ok(None))) == HolderStart::Away || !starts {
            return found.map(|found| found.map(|it| there(it, None))).map_err(Not::IsAway);
        }
        let child = launch::start_holder(&system, &run, &data, files, Instant::now() + system.limit, say).map_err(|why| {
            // (a holder has this lock for as long as it lives)
            let is_none = matches!(lock::take(&places::run_v2(&run), Instant::now()), Ok(Some(_)));
            if is_none { Not::IsNone(why) } else { Not::IsAway(why) }
        })?;
        let found = launch::reach_holder(&run, say).and_then(|found| found.ok_or_else(|| "the session holder was started, and is gone again".into()));
        found.map(|found| Some(there(found, child))).map_err(Not::IsAway)
    })
}

/// What came of a look, and what is for the log.
pub(super) struct Looked {
    pub found: Result<Option<There>, Not>,
    pub notes: Vec<String>,
}
/// A look that is under way.
pub(super) struct Looking(Receiver<Looked>);
impl Looking {
    /// `waker`: told at the end, also if whoever looks breaks off.
    pub fn begin(looks: Looks, starts: bool, waker: Waker) -> io::Result<Self> {
        struct WakesAtTheEnd(Waker);
        impl Drop for WakesAtTheEnd {
            fn drop(&mut self) {
                self.0.wake();
            }
        }
        let (wakes, (to, from)) = (WakesAtTheEnd(waker), mpsc::channel());
        thread::Builder::new().name("the session holder".into()).spawn(move || {
            let (_wakes, to) = (wakes, to);
            let mut notes = vec![];
            let found = looks(starts, &mut |line| notes.push(line));
            let _ = to.send(Looked { found, notes }); // (an error: this core has ended)
        })?;
        Ok(Self(from))
    }
    pub fn end(&self) -> Option<Looked> {
        match self.0.try_recv() {
            Ok(looked) => Some(looked),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Looked { found: Err(Not::IsAway("whoever looked for it broke off".into())), notes: vec![] }),
        }
    }
}

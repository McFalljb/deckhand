//! One core gives its place to the next, and comes back if that one doesn't work.
//!
//! A version that was just chosen is on trial ([`crate::versions::trial`]). Its core does three things about it, and every other
//! core none of them:
//!
//! - At its start it counts itself, or finds that its version has used up its chances. Then the one before it is the current one
//!   again, and serves in its place.
//! - Meanwhile a thread asks whether it works ([`judge()`]). If it goes on answering for a minute, or ends as it is told to after an
//!   answer, the trial is over.
//! - If it hangs, or can't go on, it doesn't wait for somebody to start a core: on a Mac nobody may. It becomes the next one itself
//!   ([`Next::becomes`]). (One that is killed can't. Then the holder starts one, or systemd, or the launch that waits for it.)

mod judge;

use std::{
    os::unix::process::CommandExt,
    path::PathBuf,
    process::Command,
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread,
    time::Duration,
};

use deckhand_os::{
    fd,
    places::{self, CORE_SOCKET, Cores, run_v2},
};
use rustix::process::{Resource, getrlimit, setrlimit};

use crate::{
    io::logs,
    launch::system::System,
    serve::was_told_to_end,
    versions::{
        self,
        trial::{self, Begins, Went},
    },
};
pub use judge::{LIMITS, Limits};
use judge::{Verdict, judge};

/// So long a core that can't go on waits before the next one begins: whatever was in its way may be gone by then. As the session
/// holder waits before it starts one.
const PAUSE: Duration = Duration::from_secs(1);

/// The core that comes in the place of this one.
#[derive(Clone)]
pub struct Next {
    pub system: System,
    pub run: PathBuf,
    pub data: PathBuf,
    /// How many files this process could have open before it had that raised.
    pub files: Option<u64>,
}

impl Next {
    /// This process becomes the version that is current now, as a launch would start it: with the same arguments, the
    /// environment that a launch gives and not what this core has by now, in the folder `/`, and with its first three descriptors.
    /// All others are closed by that, the core's lock too, which the next one takes as every core does. If it comes back: why.
    ///
    /// Any thread may do this, also while another one hangs in the system. So it waits for nobody, and looks at nothing that
    /// takes long. The installed version isn't checked anew: it is the one that ran here, or was checked when it was chosen again.
    fn becomes(&self) -> String {
        let cores = Cores::of(&self.data);
        let current = match cores.choice() {
            Ok(Some(choice)) => choice.current,
            Ok(None) => return "nothing is installed".into(),
            Err(why) => return why,
        };
        let program = cores.program(&current, places::CORE);
        // (each was made to be closed. On a Mac that takes a second step, in which another thread may be just now)
        let _ = fd::keep_inherited();
        if self.files.is_some() {
            let _ = setrlimit(Resource::Nofile, rustix::process::Rlimit { current: self.files, ..getrlimit(Resource::Nofile) });
        }
        let mut command = Command::new(&program);
        command.arg("serve").arg("--run").arg(&self.run).arg("--data").arg(&self.data);
        let error = command.env_clear().envs(self.system.environment()).current_dir("/").exec();
        format!("{} can't be started: {error}", program.display())
    }
}

/// The trial that this core's version is on.
#[derive(Clone)]
pub struct Trial(Arc<Its>);
struct Its {
    next: Next,
    version: String,
    stands: Mutex<Stands>,
}
#[derive(Default)]
struct Stands {
    /// This start stands in the choice as one that hasn't gone well.
    is_counted: bool,
    has_answered: bool,
    /// The core is at its end, so whether it answers says nothing any more.
    is_ending: bool,
    /// It is written down how it went, or nobody has to.
    is_written: bool,
}

impl Trial {
    /// For a core that has its lock, before anything that could go wrong. `None`: its version isn't on trial. An error: its version
    /// didn't work here, and the one that is to serve can't be started.
    pub fn begins(next: Next) -> Result<Option<Self>, String> {
        let program = std::env::current_exe().ok();
        let Some(version) = program.and_then(|program| versions::that_has(&program, &next.data)) else { return Ok(None) };
        if !trial::concerns(&next.data, &version) {
            return Ok(None); // (nearly always)
        }
        // The thread that watches counts this start, too. So none is ever counted that nobody watches
        let trial = Self(Arc::new(Its { next, version, stands: Mutex::default() }));
        let (watches, (says, hears)) = (trial.clone(), mpsc::channel());
        let watches = move || {
            let begins = trial::begins(&watches.0.next.data, &watches.0.version);
            watches.stands().is_counted = begins == Ok(Begins::OnTrial { is_counted: true });
            let is_on_trial = matches!(begins, Ok(Begins::OnTrial { .. }));
            let _ = says.send(begins);
            if is_on_trial {
                watches.watches();
            }
        };
        thread::Builder::new().name("trial".into()).spawn(watches).map_err(|e| format!("there can be no more threads: {e}"))?;
        let version = &trial.0.version;
        match hears.recv().map_err(|_| "a part of Deckhand broke off")? {
            Ok(Begins::OnTrial { .. }) => Ok(Some(trial)),
            Ok(Begins::Plainly) => Ok(None),
            Ok(Begins::GivesWay) => {
                logs::say(&format!("version {version} didn't work here, so the one before it serves again"));
                Err(trial.0.next.becomes())
            }
            Err(why) => {
                logs::say(&format!("whether version {version} works here can't be written down, so nobody looks: {why}"));
                Ok(None)
            }
        }
    }

    fn stands(&self) -> MutexGuard<'_, Stands> {
        self.0.stands.lock().expect("nobody breaks off with it")
    }

    /// The thread's whole life. What it does in the end it does with `stands`, so an end of the core waits for it, or comes first.
    fn watches(&self) {
        let Its { next, version, .. } = &*self.0;
        let limits = next.system.trial;
        match judge(&run_v2(&next.run).join(CORE_SOCKET), limits, || self.stands().has_answered = true, || self.stands().is_ending) {
            Verdict::Undecided => {}
            // (while an install is at work nobody can write it down)
            Verdict::Works => loop {
                let is_ending = self.stands().is_ending;
                if is_ending || self.writes_down(Went::Well) {
                    return;
                }
                thread::sleep(limits.asks_every);
            },
            Verdict::Hangs => {
                let stands = self.stands();
                if stands.is_ending {
                    return;
                }
                logs::say(&format!("version {version} is new here, and hasn't answered for {:?}, so it is ended", limits.answers_within));
                if stands.is_counted && !was_told_to_end() {
                    logs::say(&next.becomes());
                }
                // SAFETY: it ends this process at once, also while its first thread hangs in the system, where no signal does
                // that on a Mac. Nothing of the core's is done any more, as if it was killed.
                unsafe { libc::_exit(1) }
            }
        }
    }

    /// Whether that is done.
    fn writes_down(&self, how: Went) -> bool {
        let mut stands = self.stands();
        if !stands.is_written {
            stands.is_written = trial::went(&self.0.next.data, &self.0.version, how).unwrap_or_else(|why| {
                logs::say(&format!("how version {} went can't be written down: {why}", self.0.version));
                true
            });
        }
        stands.is_written
    }

    /// This core is about to end, in whatever way.
    pub fn is_ending(&self) {
        self.stands().is_ending = true;
    }
    /// Whether it has answered, and whether its start is still counted as one that hasn't gone well.
    fn went_so_far(&self) -> (bool, bool) {
        let stands = self.stands();
        (stands.has_answered, stands.is_counted && !stands.is_written)
    }
    /// It has ended as it should, and still has its lock.
    pub fn ends_well(&self) {
        self.is_ending();
        let (has_answered, is_counted) = self.went_so_far();
        if has_answered || is_counted {
            self.writes_down(if has_answered { Went::Well } else { Went::Nowhere });
        }
    }
    /// It can't go on, and why. If its version is still on trial, the next one begins here.
    pub fn fails(&self, why: &str) {
        self.is_ending();
        if !self.went_so_far().1 || was_told_to_end() {
            return;
        }
        logs::say(&format!("version {} is new here, and can't go on, so it is ended: {why}", self.0.version));
        thread::sleep(PAUSE);
        logs::say(&self.0.next.becomes());
    }
}

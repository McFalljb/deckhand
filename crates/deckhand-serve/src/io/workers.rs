//! Slow work, on threads of its own. Each job has one, and the engine never has more of them than there are places
//! (`limits::workers`). What comes of a job is told once, always: also of one that was cancelled, that panicked, or that no
//! thread could be made for.

use std::{
    any::Any,
    collections::{BTreeMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    thread,
    time::{Duration, SystemTime},
};

use deckhand_core::{
    engine::io::{
        Event, Guarded, Job, Lives, Outside, PluginHost, Pool, PortBusy, ProcessId, ServiceControl, ServiceProcess, ServiceReceipt, Slot,
        files::Files,
        git::{Git, Ran},
    },
    launch::{Look, Looked, Run, UsersGit},
    limits,
    model::place::Place,
};
use deckhand_files::{
    accounts::{self, AccountsError},
    acts::{Acts, Gate},
    credentials::{Account, Agent, Places},
    lock::LockError,
    sqlite::memory::Index,
    system::{self, System, Trash},
};
use deckhand_holder_wire::launch::Launch;
use deckhand_os::wake::Waker;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Wall,
};
use jiff::{Timestamp, tz::TimeZone};
use serde_json::{Map, Value};

use super::{memory::Memory, programs};

type Made = Result<Box<dyn Any + Send>, Refusal>;

/// The core has one to start jobs, and its loop a copy to hear of their ends.
#[derive(Clone)]
pub struct Workers(Arc<Shared>);

struct Shared {
    state: Mutex<State>,
    /// Somebody isn't [`Busy`] any more.
    through: Condvar,
    /// Ends the loop's sleep.
    waker: Waker,
    /// Where the sign-ins are, which no job may read. Those of accounts are as [`Workers::guards`] was told last.
    places: Mutex<Arc<Places>>,
    trash: Trash,
    memory: Memory,
}

#[derive(Default)]
struct State {
    /// Those that run, and whether they should end.
    running: BTreeMap<Slot, Arc<AtomicBool>>,
    ended: VecDeque<Event>,
    /// How many are in the middle of something that may not outlive this core: see [`Busy`].
    busy: usize,
    /// Nothing is begun any more, and nothing written.
    is_over: bool,
}

impl State {
    fn check(&self) {
        let runs = |pool: Pool| self.running.keys().filter(|slot| slot.pool == pool).count();
        assert!(Pool::ALL.iter().all(|pool| runs(*pool) <= limits::workers(*pool).0), "more threads than places");
        assert!(self.busy <= self.running.len(), "only a job does anything");
    }
}

impl Shared {
    fn places(&self) -> MutexGuard<'_, Arc<Places>> {
        self.places.lock().unwrap_or_else(PoisonError::into_inner)
    }
    fn state(&self) -> MutexGuard<'_, State> {
        // (what is done with it can't be left half done)
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Workers {
    pub fn new(places: Places, trash: Trash, waker: Waker) -> Self {
        let memory = Memory::of(&places.data);
        Self(Arc::new(Shared { state: Mutex::default(), through: Condvar::new(), waker, places: Mutex::new(Arc::new(places)), trash, memory }))
    }

    /// For [`Process::start`](deckhand_core::engine::io::Process::start).
    pub fn start(&self, slot: Slot, job: Box<dyn Job>) {
        self.start_on(thread::Builder::new().name(format!("{:?} {}", slot.pool, slot.at)), slot, job);
    }
    fn start_on(&self, thread: thread::Builder, slot: Slot, job: Box<dyn Job>) {
        let cancelled = Arc::new(AtomicBool::new(false));
        let is_over = {
            let mut state = self.0.state();
            assert!(state.running.keys().all(|other| (other.pool, other.at) != (slot.pool, slot.at)), "two jobs in one place");
            state.running.insert(slot, cancelled.clone());
            state.check();
            state.is_over
        };
        let mut owed = Owed { shared: self.0.clone(), slot, made: Some(Err(is_ending())) };
        if is_over {
            return;
        }
        owed.says(Err(Refusal::new(ErrorCode::Busy, "The system gives Deckhand no more threads just now, so nothing was begun.")));
        // (without a thread this closure is dropped, and what it owes is told)
        let _ = thread.spawn(move || {
            owed.says(Err(Refusal::new(ErrorCode::Interrupted, "It broke off, which is a mistake in Deckhand.")));
            let mut worker = Worker::new(slot.pool, owed.shared.clone(), cancelled);
            if let Ok(made) = catch_unwind(AssertUnwindSafe(|| job.run(&mut worker))) {
                owed.says(made);
            }
        });
    }

    /// For [`Process::cancel`](deckhand_core::engine::io::Process::cancel). Whoever has ended already isn't there any more.
    pub fn cancel(&self, slot: Slot) {
        if let Some(cancelled) = self.0.state().running.get(&slot) {
            cancelled.store(true, Relaxed);
        }
    }

    /// For [`Process::guards`](deckhand_core::engine::io::Process::guards). (What a harness that nobody here knows keeps in its folder, nobody
    /// can tell.)
    pub fn guards(&self, all: Vec<Guarded>) {
        let of = |harness: &str| {
            Some(match harness {
                "pi" => Agent::Pi,
                "claude" => Agent::Claude,
                "codex" => Agent::Codex,
                "antigravity" => Agent::Antigravity,
                "copilot" => Agent::Copilot,
                _ => return None,
            })
        };
        let all = all.into_iter().filter_map(|it| Some(Account { agent: of(it.harness.as_str())?, dir: it.folder.path().into(), removed: it.removed }));
        Arc::make_mut(&mut self.0.places()).accounts = all.collect();
    }

    /// Somebody is in the middle of something, or was told to end and hasn't: it may be stuck in the system, and then nobody knows whether
    /// this process could become another one.
    pub fn are_in_the_way(&self) -> bool {
        let state = self.0.state();
        state.busy > 0 || state.running.values().any(|cancelled| cancelled.load(Relaxed))
    }

    /// The next end of a job, for the core. After a wake: until there is none.
    pub fn take(&self) -> Option<Event> {
        self.0.state().ended.pop_front()
    }

    /// For the end of this core: every job is cancelled, and **from here on none of them begins to change something of the user's,
    /// or runs a program that only looks.** It waits for those that are in the middle of that, but no longer than this. Whether all
    /// are through: if not, only the end of this process makes sure that nothing is written, and before that no other core may be told
    /// to go on.
    #[must_use]
    pub fn end(&self, within: Duration) -> bool {
        let mut state = self.0.state();
        state.is_over = true;
        state.running.values().for_each(|cancelled| cancelled.store(true, Relaxed));
        let (state, _) = self.0.through.wait_timeout_while(state, within, |state| state.busy > 0).unwrap_or_else(PoisonError::into_inner);
        state.busy == 0
    }
}

fn is_ending() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "This core of Deckhand is ending.")
}

/// The end of a job, which is told when this is dropped, however that comes.
struct Owed {
    shared: Arc<Shared>,
    slot: Slot,
    made: Option<Made>,
}
impl Owed {
    fn says(&mut self, made: Made) {
        self.made = Some(made);
    }
}
impl Drop for Owed {
    fn drop(&mut self) {
        let made = self.made.take().expect("it always says how it stands");
        let mut state = self.shared.state();
        assert!(state.running.remove(&self.slot).is_some(), "it ends once");
        state.ended.push_back(Event::Done { slot: self.slot, made });
        state.check();
        drop(state);
        self.shared.waker.wake();
    }
}

/// What a job has of the world.
struct Worker {
    pool: Pool,
    going: Going,
    /// Once it asks for them.
    files: Option<Acts<System, Going>>,
    /// The same. It goes back when the job ends.
    index: Option<Index>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.index.take().into_iter().for_each(|index| self.going.shared.memory.put_back(index));
    }
}
/// Whether a job may go on.
#[derive(Clone)]
struct Going {
    shared: Arc<Shared>,
    cancelled: Arc<AtomicBool>,
}
impl Gate for Going {
    fn through(&self, act: &mut dyn FnMut()) -> bool {
        let busy = Busy::begin(&self.shared);
        let may = busy.is_some();
        if may {
            act();
        }
        may
    }
    fn goes_on(&self) -> bool {
        !self.is_stopped()
    }
    /// (the end of the core cancels every job)
    fn is_stopped(&self) -> bool {
        self.cancelled.load(Relaxed)
    }
}
impl Worker {
    fn new(pool: Pool, shared: Arc<Shared>, cancelled: Arc<AtomicBool>) -> Self {
        Self { pool, going: Going { shared, cancelled }, files: None, index: None }
    }
    fn look_by(&self, launch: &Launch) -> Result<Looked, Refusal> {
        let _busy = Busy::begin(&self.going.shared).ok_or_else(is_ending)?;
        programs::look(launch, &self.going.cancelled)
    }
}
impl Outside for Worker {
    fn files(&mut self) -> &mut dyn Files {
        let Going { shared, .. } = &self.going;
        // (made anew for each job: accounts come and go)
        self.files.get_or_insert_with(|| {
            // (in a line of its own: the core's own thread waits for whoever has them, and this looks at the disk)
            let places = shared.places().clone();
            Acts { drive: System::new(&places, shared.trash.clone()), gate: self.going.clone() }
        })
    }
    fn accounts(&mut self, file: &Place, change: &mut dyn FnMut(&mut Map<String, Value>) -> bool) -> Result<(), Refusal> {
        let _busy = Busy::begin(&self.going.shared).ok_or_else(is_ending)?;
        accounts::update(file.path(), limits::ACCOUNTS_BYTES_MAX, SystemTime::now(), change).map_err(|why| {
            let code = match why {
                AccountsError::Lock(LockError::Held(_)) => ErrorCode::Busy,
                AccountsError::Read(_) | AccountsError::NotAnObject => ErrorCode::NotReadable,
                AccountsError::Lock(LockError::Io(_)) | AccountsError::Write(_) => ErrorCode::NoAccess,
            };
            Refusal::new(code, format!("The list of Antigravity accounts wasn't changed: {why}."))
        })
    }
    fn puts_own(&mut self, at: &Place, bytes: &[u8]) -> Result<(), Refusal> {
        let _busy = Busy::begin(&self.going.shared).ok_or_else(is_ending)?;
        deckhand_files::write::own(at.path(), bytes).map_err(|why| Refusal::new(ErrorCode::DiskFull, format!("It can't be written: {why}.")))?;
        #[cfg(target_os = "macos")]
        at.folder().iter().for_each(|folder| crate::macos::is_left_out_of_backups(folder.path()));
        Ok(())
    }
    fn index(&mut self) -> Result<&mut Index, Refusal> {
        assert_eq!(self.pool, Pool::Index, "only one job at a time has the memory's databases");
        if self.index.is_none() {
            self.index = Some(self.going.shared.memory.take()?);
        }
        Ok(self.index.as_mut().expect("just now"))
    }
    fn look(&mut self, look: &Look) -> Result<Looked, Refusal> {
        self.look_by(look.launch())
    }
    fn run(&mut self, run: &Run) -> Result<Ran, Refusal> {
        run.by(|run| system::run(run, &self.going))
    }
    fn capture(&mut self, run: &Run, input: &[u8], most: usize) -> Result<deckhand_files::program::Captured, Refusal> {
        run.by(|run| system::capture(run, input, most, &self.going))
    }
    fn plugin_host(&mut self) -> Result<PluginHost, Refusal> {
        let _busy = Busy::begin(&self.going.shared).ok_or_else(is_ending)?;
        let core = std::env::current_exe().map_err(|_| Refusal::new(ErrorCode::ProgramFailed, "Cannot locate this core."))?;
        start_plugin_host(&core)
    }
    /// (`launch::start` puts nothing into a sandbox yet, so there is no guest that can write to a repository. Whoever builds that has
    /// `UsersGit` say which folders they can write to.)
    fn git(&mut self, git: &UsersGit, within: Duration) -> Box<dyn Git> {
        Box::new(system::git(git.env().clone(), vec![], within, self.going.clone()))
    }
    /// (It isn't cancelled: it takes a few seconds, and half of it is worth nothing.)
    fn end(&mut self, program: ProcessId) -> Result<(), Refusal> {
        programs::end(program)
    }
    fn processes(&mut self) -> Result<Vec<Lives>, Refusal> {
        programs::all()
    }
    fn tcp_probe(&mut self, port: u16, timeout: Duration) -> bool {
        super::service::tcp_probe(port, timeout)
    }
    fn port_owner(&mut self, port: u16) -> PortBusy {
        super::service::port_owner(port)
    }
    fn service_port_held(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, ports: &[u16]) -> bool {
        super::service::service_port_held(lock.path(), leader, receipt, ports)
    }
    fn service_inspect(&mut self, lock: &Place, leader: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
        super::service::inspect(lock.path(), leader)
    }
    fn service_attempt(&mut self, directory: &Place, attempt: u64) -> Result<deckhand_holder_wire::launch::Attempt, Refusal> {
        super::service::create_attempt(directory.path(), attempt)
    }
    fn discard_service_attempt(&mut self, attempt: &deckhand_holder_wire::launch::Attempt) -> Result<(), Refusal> {
        super::service::discard_attempt(self.files(), attempt)
    }
    fn service_control(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, action: ServiceControl) -> Result<ServiceProcess, Refusal> {
        super::service::control(self.files(), lock.path(), leader, receipt, action)
    }
    fn midnight(&self, at: Wall) -> Wall {
        midnight(TimeZone::system(), at)
    }
    fn cancelled(&self) -> bool {
        self.going.cancelled.load(Relaxed)
    }
}

/// Start the host shipped beside this core. It gets nothing from the environment or the holder.
pub fn start_plugin_host(core: &std::path::Path) -> Result<PluginHost, Refusal> {
    use std::process::{Command, Stdio};
    let failed = || Refusal::new(ErrorCode::ProgramFailed, "Deckhand could not start its plugin host.");
    let mut child = Command::new(core.with_file_name("deckhand-plugin-host")).env_clear().stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|_| failed())?;
    let input = child.stdin.take().expect("piped");
    let pid = child.id();
    let started = deckhand_os::process::born(rustix::process::Pid::from_child(&child));
    thread::Builder::new()
        .spawn(move || {
            let _ = child.wait();
        })
        .map_err(|_| failed())?;
    Ok(PluginHost::new(ProcessId { pid, started: started.ok_or_else(failed)? }, Arc::new(Mutex::new(input))))
}

/// When the day began there. (Of a moment that no calendar has: the day in UTC.)
fn midnight(zone: TimeZone, at: Wall) -> Wall {
    const DAY: i64 = 24 * 60 * 60 * 1000;
    let began = Timestamp::from_millisecond(at.ms()).ok().and_then(|at| at.to_zoned_datetime(zone).start_of_day().ok());
    Wall::at(began.map_or(at.ms().div_euclid(DAY) * DAY, |began| began.timestamp().as_millisecond()))
}

/// Somebody writes something of the user's, or a program runs for them that nobody else would end, until this is dropped.
struct Busy<'a>(&'a Shared);
impl<'a> Busy<'a> {
    /// `None`: it is too late for that.
    fn begin(shared: &'a Shared) -> Option<Self> {
        let mut state = shared.state();
        if state.is_over {
            return None;
        }
        state.busy += 1;
        state.check();
        Some(Self(shared))
    }
}
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.state().busy -= 1;
        self.0.through.notify_all();
    }
}

#[cfg(test)]
mod tests;

//! A core in memory, with everything around it made up: a store, files, workers, a clock and clients. Nothing happens in
//! it by itself: a test says when a job ends, a commit fails, a link is slow or the power goes.

pub mod answers;
pub mod commands;
pub mod disk;
pub mod holder;
pub mod inside;
pub mod orders;
pub mod probe;

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use deckhand_files::{acts::Gate, system};
use deckhand_holder_wire::{
    ChildKey,
    launch::{Attempt, Role},
};
use deckhand_protocol::{
    caller::AgentRole,
    command::{
        Command,
        files::{DiskHas, DiskHasNothing, OnDisk},
    },
    frame::Channel,
    hello::{BrowserHello, Client as Kind, ClientRun, Hello, MachineHello, PluginHello, ProgramHello, Welcome, WindowHello, write_hello},
    id::{AgentId, ClientId, ProjectId},
    message::{Answer, CallWhat, FromCore, Received, ViewSubscribe, read_core},
    plugin::PluginCapability,
    policy::{Level, PolicyChange, Reach},
    stream::{Incoming, Streamed},
    text::{Secret, Sha256, Wall},
    version::{PROTOCOL, Release},
    view::{OneView, Replica, Selector, ViewName},
};

use deckhand_files::sqlite::{memory::Index, rows::FAR};
use serde_json::{Map, Value};
use sha2::Digest as _;

use super::{
    inbox::{Inbox, Said as Came},
    io::*,
    outbox::{Next, Outbox, Sending},
    tokens::*,
    *,
};
use crate::model::{place::Place, rows::Change};
use probe::{Probe, Say, a_script};

/// Folders that nobody elsewhere may be told of: the user's own, and others.
pub const HOME: &str = "/home/ada";
const FOLDERS: [&str; 4] = [HOME, "/srv/work", "/tmp/", "/Volumes/"];
pub const WINDOW: &str = "the window's token";

pub type Table = BTreeMap<(String, String), String>;

/// What the world saw of the core, in the order in which it happened. Whoever judges the core goes by this, and by nothing
/// that the core says of itself.
#[derive(Debug)]
pub enum Saw {
    Left(Box<Left>),
    /// A commit: when it was tried, in milliseconds, and whether it was stored.
    Commit {
        when: u64,
        changes: Vec<Change>,
        stored: bool,
    },
    /// What is said to a client. (Not its views: whoever reads them sees whether they are right.)
    Said(LinkId, Box<CoreMessage>),
}
/// A job, a call or a start, as it left.
#[derive(Debug, Clone)]
pub struct Left {
    pub what: What,
    pub at: At,
    /// When, in milliseconds.
    pub when: u64,
    /// What the core takes it for.
    pub effect: Effect,
    /// The drive had all that the store had.
    pub is_on_drive: bool,
    /// Whose the core says it is, if it does more than look. That is only good for two requests that want the very same.
    pub of: Option<RequestId>,
}
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "one at a time")]
pub enum What {
    /// This file is saved.
    Save(String),
    Call(CallWhat),
    /// The session holder starts a program with these arguments.
    Start(Vec<String>),
    /// Any other job: its type and what is in it, as they print.
    Job(String),
}
impl What {
    pub fn of(job: &dyn Job) -> Self {
        job.as_any().downcast_ref::<Save>().map_or_else(|| Self::Job(format!("{job:?}")), |save| Self::Save(save.to.path().display().to_string()))
    }
}
/// Who has it until it is over.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum At {
    Worker(Slot),
    /// By the call's number.
    Client(u64),
    Holder(ChildKey),
}
/// All that the core does, for whoever judges it.
#[derive(Default)]
pub struct Seen {
    pub saw: Vec<Saw>,
    /// The same and everything else that leaves it, byte for byte: two runs with the same steps have the same.
    pub all: Vec<u8>,
}
impl Seen {
    fn add(&mut self, what: std::fmt::Arguments<'_>, bytes: &[u8]) {
        self.all.extend(what.to_string().into_bytes());
        self.all.push(b' ');
        self.all.extend(bytes);
        self.all.push(b'\n');
    }
}

pub type Looks = Rc<dyn Fn(&Look) -> Result<Looked, Refusal>>;

/// Synthetic OS state for managed services in `Desk` tests and simulations.
#[derive(Debug, Default)]
pub struct ServiceWorld {
    /// Local TCP ports that answer health probes.
    pub tcp_up: BTreeSet<u16>,
    /// External processes occupying declared TCP ports (reported, never reclaimed).
    pub port_owners: BTreeMap<u16, PortBusy>,
    /// Per-`run.lock` path synthetic process and lock state.
    pub locks: BTreeMap<String, SyntheticServiceLock>,
    /// Lock paths where OS inspection fails closed (uncertain).
    pub uncertain: BTreeSet<String>,
    /// Every verified signal delivered: `(lock_path, target_pid, signal)`.
    pub signals: Vec<(String, u32, ServiceSignal)>,
    /// Leaders that ignore `SIGTERM` (must be force-killed with `SIGKILL`).
    pub ignores_term: BTreeSet<ProcessId>,
    /// Holder service children that explicitly closed fd 100 (`run.lock`) while still running.
    pub closed_lock_fd: BTreeSet<ChildKey>,
    pub closed_witness_fd: BTreeSet<ChildKey>,
    /// Published before taking run.lock, including a start that will fail at Step::Lock.
    pub before_lock: BTreeMap<ChildKey, ProcessId>,
    /// Independently of the stranger oracle: the generation whose fd 101 this process inherited.
    pub witnesses: BTreeMap<ProcessId, ChildKey>,
    pub attempts: BTreeMap<String, Attempt>,
    pub cancelled: BTreeSet<ChildKey>,
}

/// Synthetic process group and `run.lock` state for one service.
#[derive(Debug, Clone, Default)]
pub struct SyntheticServiceLock {
    /// Live processes associated with this service or reusing its group id.
    pub processes: Vec<SyntheticProcess>,
    /// An inaccessible / low-fd external lock holder (holds `flock`, never signalled, named on refusal).
    pub external_lock_holder: Option<String>,
}

/// One synthetic process for ownership verification tests.
#[derive(Debug, Clone)]
pub struct SyntheticProcess {
    pub id: ProcessId,
    pub group: u32,
    /// True iff this process holds `run.lock` at `RUN_LOCK_FD` (100).
    pub holds_lock_fd: bool,
    /// True iff this process ignores `SIGTERM`.
    pub ignores_term: bool,
    /// True iff this process belongs to another session (stranger: must NEVER be signalled).
    pub stranger: bool,
    pub name: String,
}

#[derive(Default)]
pub struct World {
    /// In milliseconds.
    pub now: u64,
    /// So much time goes by whenever the core looks at the clock: what it does takes that long.
    pub ticks: u64,
    /// How far the clock on the wall is ahead of that, or behind. Somebody can set it.
    pub wall: i64,
    /// How far the user's days are ahead of those in UTC, in milliseconds.
    pub zone: i64,
    pub store: Table,
    /// What of it survives a power cut.
    pub on_drive: Table,
    /// Since the last power cut nothing was stored.
    pub may_lack: bool,
    /// What the holder says of the store when a core begins.
    pub marked_before: Marked,
    pub unreadable: bool,
    /// A row that is asked for alone and whose key begins with this can't be read: a page of the file is broken.
    pub broken: Option<&'static str>,
    pub revision: u64,
    /// The last commit that the holder was told of.
    marked: u64,
    /// The store after each commit, for whoever wants to be killed just then.
    pub snapshots: Option<Vec<Table>>,
    pub files: disk::Disk,
    /// The memory's databases, once a job has asked for them.
    pub index: Option<Index>,
    /// Why they can't be opened. (No more fits into them as long as there is `trouble`.)
    pub index_refuses: Option<Refusal>,
    /// The workers have this machine's files instead, in this folder, and its git and programs: `Desk::on_this_machine`.
    pub machine: Option<(PathBuf, disk::Steps)>,
    /// What git says, and every program that a worker runs because it changes something.
    pub answers: answers::Answers,
    /// What a program says that only looks. `None`: what it was started with.
    pub looks: Option<Looks>,
    /// Why nothing can be stored or written.
    pub trouble: Option<Refusal>,
    /// Whoever doesn't read lets it fill.
    pub links: BTreeMap<LinkId, Outbox>,
    /// How much a link takes, of views and of all else, if not as much as the real one: so that little fills it.
    pub small: Option<(usize, usize)>,
    pub dropped: BTreeSet<LinkId>,
    elsewhere: BTreeSet<LinkId>,
    pub jobs: BTreeMap<Slot, Box<dyn Job>>,
    pub cancelled: BTreeSet<Slot>,
    /// What `Watch::watches` was told last.
    pub watched: BTreeSet<Place>,
    /// What `Process::guards` was told last.
    pub guarded: Vec<Guarded>,
    /// The programs that are there, beside those that the holder ran.
    pub runs: BTreeSet<ProcessId>,
    /// A made-up lifetime pipe. A weak reference never keeps a worker alive.
    hosts: BTreeMap<ProcessId, std::sync::Weak<std::sync::Mutex<Vec<u8>>>>,
    pub captures: VecDeque<Result<deckhand_files::program::Captured, Refusal>>,
    /// What a worker finds that looks at all of them.
    pub processes: Vec<Lives>,
    /// The system doesn't say which programs are there.
    pub cant_tell: bool,
    pub notes: Vec<String>,
    /// The lines of `commands.log`.
    pub happened: Vec<String>,
    /// Everything that left the core, in its order.
    pub trail: Vec<String>,
    /// The same whole, if somebody wants it.
    pub seen: Option<Seen>,
    /// Of what leaves next.
    effect: Option<(Effect, Option<RequestId>)>,
    /// The core is killed once so many more things have left it, in the middle of a turn or between two. What it does after
    /// that nobody sees, and `is_dead` says so.
    pub lives: Option<u64>,
    pub is_dead: bool,
    /// If a core is killed in the middle of a job, the power goes with it.
    pub loses_power: bool,
    /// A test does itself what the terminals have at the drive. Else it is done in the turn that began it, and what follows from that.
    pub screens_wait: bool,
    /// What the last one that was killed was just about to do.
    pub died_at: Option<&'static str>,
    /// An older store that somebody can put back.
    pub copy: Option<Table>,
    /// A core has ended and another one has begun.
    pub was_killed: bool,
    /// The bytes of all messages and streams.
    pub said: Vec<u8>,
    /// The requests for which something left that does more than look.
    pub did: BTreeSet<RequestId>,
    pub holder: holder::Scripted,
    /// When true, `Holder::has_control` returns false (simulating an edge with no holder lifecycle controller).
    pub no_holder_control: bool,
    /// Holder lifecycle control actions dispatched by `terminal` (`holder.recover`, `holder.replace`).
    pub holder_controls: Vec<super::io::HolderControl>,
    pub services: ServiceWorld,
    random: u32,
}
impl World {
    /// Whether the store has something of this request, or says that it was let go.
    fn knows(&self, id: RequestId) -> bool {
        let row = |table: &str, key: String| self.store.get(&(table.into(), key));
        let up_to = |row: &String| serde_json::from_str::<serde_json::Value>(row).unwrap()["up_to"].as_u64().unwrap();
        row("requests", format!("\"{id}\"")).is_some() || row("let_go", id.client.to_string()).is_some_and(|row| up_to(row) >= id.seq.get())
    }
    /// Whether what the core does just now is still done.
    fn is_done(&mut self, what: &'static str) -> bool {
        if self.lives == Some(0) && !self.is_dead {
            (self.is_dead, self.died_at) = (true, Some(what));
        }
        self.lives = self.lives.map(|more| more.saturating_sub(1));
        !self.is_dead
    }
    /// For `seen`.
    fn adds(&mut self, what: std::fmt::Arguments<'_>, bytes: &[u8]) {
        self.seen.iter_mut().for_each(|seen| seen.add(what, bytes));
    }
    fn leaves(&mut self, what: impl FnOnce() -> What, at: At) {
        let (effect, of) = self.effect.take().unwrap_or((Effect::Looks, None));
        if let Some(seen) = &mut self.seen {
            let is_on_drive = self.store == self.on_drive;
            seen.saw.push(Saw::Left(Box::new(Left { what: what(), at, when: self.now, effect, is_on_drive, of })));
        }
    }
    fn link(&mut self, link: LinkId) -> &mut Outbox {
        let small = self.small;
        self.links.entry(link).or_insert_with(|| small.map_or_else(Outbox::default, |(views, others)| Outbox::of(views, others)))
    }
}
#[derive(Clone, Default)]
pub struct There(pub Rc<RefCell<World>>);

impl Clock for There {
    fn now(&self) -> Now {
        let mut world = self.0.borrow_mut();
        world.now += world.ticks;
        Now { mono: Moment(world.now * 1_000_000), wall: Wall::at(world.now as i64 + world.wall) }
    }
}
impl Chance for There {
    fn random(&mut self) -> [u8; 32] {
        let mut world = self.0.borrow_mut();
        world.random += 1;
        sha2::Sha256::digest(world.random.to_be_bytes()).into()
    }
}
impl Storage for There {
    fn load(&mut self) -> Result<Found, String> {
        let world = self.0.borrow();
        if world.unreadable {
            return Err("it isn't a store".into());
        }
        let row = |((table, key), row): (&(String, String), &String)| Stored { table: table.clone(), key: key.clone(), row: row.clone() };
        let is_near = |it: &(&(String, String), &String)| !it.0.0.starts_with(FAR);
        Ok(Found { rows: world.store.iter().filter(is_near).map(row).collect(), revision: world.revision, may_lack: world.may_lack, marked: world.marked_before })
    }
    fn row(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        let world = self.0.borrow();
        if world.broken.is_some_and(|broken| key.trim_start_matches('"').starts_with(broken)) {
            return Err(Refusal::new(ErrorCode::NoAccess, "Deckhand's store can't be read."));
        }
        Ok(world.store.get(&(table.into(), key.into())).cloned())
    }
    fn commit(&mut self, changes: &[Change], lasts: Lasts) -> Result<u64, Refusal> {
        let mut world = self.0.borrow_mut();
        if !world.is_done("commit") {
            return Ok(world.revision);
        }
        let (trouble, when) = (world.trouble.clone(), world.now);
        if let Some(seen) = &mut world.seen {
            seen.add(format_args!("commit {lasts:?} {} {changes:?}", trouble.is_none()), &[]);
            seen.saw.push(Saw::Commit { when, changes: changes.into(), stored: trouble.is_none() });
        }
        if let Some(why) = trouble {
            return Err(why);
        }
        for change in changes {
            let at = (change.table.into(), change.key.clone());
            match &change.row {
                Some(row) => drop(world.store.insert(at, row.clone())),
                None => drop(world.store.remove(&at)),
            }
        }
        if lasts == Lasts::PowerCut {
            world.on_drive = world.store.clone();
        }
        world.may_lack = false;
        world.trail.push(format!("commit {lasts:?}"));
        let now = world.snapshots.is_some().then(|| world.store.clone());
        world.snapshots.iter_mut().for_each(|all| all.extend(now.clone()));
        world.revision += 1;
        Ok(world.revision)
    }
}
impl There {
    /// Whether it leaves.
    fn sends(&mut self, to: LinkId, message: &[u8]) -> bool {
        let mut world = self.0.borrow_mut();
        if !world.is_done("message") {
            return false;
        }
        assert_eq!(world.marked, world.revision, "the holder hears of a commit before anything leaves");
        let text = String::from_utf8(message.to_vec()).expect("JSON");
        assert!(!world.elsewhere.contains(&to) || !FOLDERS.iter().any(|folder| text.contains(folder)), "somebody elsewhere is told a folder: {text}");
        world.said.extend(message);
        world.adds(format_args!("to {}", to.0), message);
        let bytes = message;
        // A program's own numbers need not fit in a Value. Only the envelope is ours.
        #[derive(serde::Deserialize)]
        struct Envelope {
            r#type: String,
        }
        let what = serde_json::from_str::<Envelope>(&text).unwrap().r#type;
        world.trail.push(format!("{what} {}", to.0));
        if world.seen.is_some() && !what.starts_with("view.") {
            let Ok(FromCore::Message(message)) = read_core(bytes) else { panic!("not a message: {text}") };
            if let CoreMessage::Call(call) = &message {
                world.leaves(|| What::Call(call.what.clone()), At::Client(call.call.get()));
            }
            world.seen.as_mut().expect("just looked").saw.push(Saw::Said(to, Box::new(message)));
        }
        true
    }
}
impl MessageBus for There {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        if !self.sends(to, &message) {
            return Sent::Yes;
        }
        self.0.borrow_mut().link(to).send(Sending::Message(message))
    }
    fn call(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        if !self.sends(to, &message) {
            return Sent::Yes;
        }
        self.0.borrow_mut().link(to).call(message)
    }
    fn view(&mut self, to: LinkId, message: Vec<u8>, beside: Option<(Channel, Arc<[u8]>)>) -> Sent {
        if !self.sends(to, &message) {
            return Sent::Yes;
        }
        let mut world = self.0.borrow_mut();
        beside.iter().for_each(|(channel, bytes)| world.adds(format_args!("beside {}", channel.get()), bytes));
        world.link(to).view(message, beside.map(|(channel, bytes)| Sending::Stream(channel, bytes)))
    }
    fn stream(&mut self, to: LinkId, channel: Channel, bytes: Arc<[u8]>) -> Sent {
        let mut world = self.0.borrow_mut();
        if !world.is_done("stream") {
            return Sent::Yes;
        }
        world.said.extend(&*bytes);
        world.adds(format_args!("stream {} {}", to.0, channel.get()), &bytes);
        world.link(to).send(Sending::Stream(channel, bytes))
    }
    fn frame(&mut self, to: LinkId, frame: Vec<u8>) -> Sent {
        let mut world = self.0.borrow_mut();
        if !world.is_done("frame") {
            return Sent::Yes;
        }
        world.adds(format_args!("frame {}", to.0), &frame);
        world.link(to).frame(frame)
    }
    fn flows(&self, to: LinkId, beside: usize) -> bool {
        self.0.borrow().links.get(&to).is_none_or(|outbox| outbox.flows(beside))
    }
    fn no_views(&mut self, to: LinkId) {
        let mut world = self.0.borrow_mut();
        world.adds(format_args!("no views {}", to.0), &[]);
        world.link(to).no_views();
    }
    fn end_link(&mut self, link: LinkId, last: Vec<u8>) {
        let to_an_app = || bridge::Message::read(&last).is_ok_and(|it| it.field::<serde_json::Value>("result").is_some_and(|result| result["ok"] == false));
        assert!(matches!(read_core(&last), Ok(FromCore::Message(CoreMessage::Refused(_)))) || to_an_app(), "a link ends without a reason");
        let mut world = self.0.borrow_mut();
        if !world.is_done("end of a link") {
            return;
        }
        world.dropped.insert(link);
        world.adds(format_args!("end of {}", link.0), &last);
        world.link(link).ends(last);
    }
}
impl Process for There {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        let mut world = self.0.borrow_mut();
        if !world.is_done("start") {
            return;
        }
        assert_eq!(world.marked, world.revision, "the holder hears of a commit before anything leaves");
        world.trail.push(format!("start {job:?}"));
        world.adds(format_args!("start {slot:?} {job:?}"), &[]);
        world.leaves(|| What::of(&*job), At::Worker(slot));
        assert!(world.jobs.insert(slot, job).is_none(), "two jobs in one place");
    }
    fn cancel(&mut self, slot: Slot) {
        let mut world = self.0.borrow_mut();
        world.adds(format_args!("cancel {slot:?}"), &[]);
        world.cancelled.insert(slot);
    }
    fn guards(&mut self, all: Vec<Guarded>) {
        let mut world = self.0.borrow_mut();
        world.trail.push("guards".into());
        world.guarded = all;
    }
    fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        let disk = self.0.borrow().files.clone();
        match files::Files::read(&mut disk.files(), file, most, files::Over::Refuse) {
            Err(why) if why.code() == ErrorCode::NotFound => Ok(None),
            came => came.map(|read| Some(read.bytes)),
        }
    }
    fn runs(&self, process: ProcessId) -> bool {
        let world = self.0.borrow();
        process == program(1) || !world.cant_tell && (world.runs.contains(&process) || world.holder.is_there(process))
    }
    fn stored(&mut self, mark: Mark) {
        let mut world = self.0.borrow_mut();
        if world.is_done("mark") {
            world.marked = mark.revision;
            world.adds(format_args!("mark {mark:?}"), &[]);
        }
    }
}
impl Holder for There {
    fn tell_holder(&mut self, frame: Vec<u8>) {
        let mut world = self.0.borrow_mut();
        if !world.is_done("frame for the holder") {
            return;
        }
        assert_eq!(world.marked, world.revision, "the holder hears of a commit before anything that follows from it");
        world.trail.push("holder".into());
        world.adds(format_args!("holder"), &frame);
        match holder::starts(&frame) {
            Some((child, launch)) => world.leaves(|| What::Start(launch.argv), At::Holder(child)),
            None => world.effect = None,
        }
        world.holder.told(frame);
    }
    fn has_room(&self) -> bool {
        self.0.borrow().holder.has_room()
    }
    fn has_control(&self) -> bool {
        !self.0.borrow().no_holder_control
    }
    fn control_holder(&mut self, action: super::io::HolderControl) -> bool {
        let mut world = self.0.borrow_mut();
        if world.no_holder_control {
            return false;
        }
        world.holder_controls.push(action);
        true
    }
}
impl Watch for There {
    fn watches(&mut self, folders: &BTreeSet<Place>) {
        self.0.borrow_mut().watched.clone_from(folders);
    }
}
impl Log for There {
    fn note(&mut self, line: &str) {
        assert!(!FOLDERS.iter().any(|folder| line.contains(folder)), "the log has a folder in it: {line}");
        let mut world = self.0.borrow_mut();
        world.adds(format_args!("note"), line.as_bytes());
        world.notes.push(line.into());
    }
    fn happened(&mut self, line: &[u8]) {
        let mut world = self.0.borrow_mut();
        world.adds(format_args!("happened"), line);
        world.happened.push(String::from_utf8(line.into()).expect("JSON"));
    }
    fn leaves(&mut self, effect: Effect, of: Option<RequestId>) {
        let mut world = self.0.borrow_mut();
        if world.is_dead {
            return;
        }
        assert!(effect < Effect::Acts || world.on_drive == world.store, "something acts, and the drive doesn't have what it came from");
        if let Some(id) = of {
            assert!(world.knows(id), "{id} does something, and the store doesn't know of it");
            world.did.insert(id);
        }
        world.effect = Some((effect, of));
    }
}
/// A simulated producer knows which single worker the test installed. As with a real
/// completion, bind the event at emission, never when somebody asks to replay it.
pub fn happened(cx: &mut Cx<'_>, what: Happened) {
    let plugin = match &what {
        Happened::PluginAction(it) => &it.plugin,
        Happened::PluginExecDone(it) => &it.plugin,
        _ => return cx.happened(what),
    };
    let caller = Caller::Plugin { plugin: plugin.clone() };
    let keys: Vec<_> = cx.model.engine.tokens.iter().filter(|(_, token)| token.caller == caller).map(|(key, _)| *key).collect();
    if let [key] = keys[..] {
        cx.private_event(key, what);
    }
}

/// In milliseconds.
const DAY: i64 = 24 * 60 * 60 * 1000;
struct Worker {
    pool: Pool,
    there: There,
    /// What happens in the middle of whatever it does, and whether its job is cancelled: one for its files, git and its programs.
    steps: disk::Steps,
    disk: disk::Disk,
    /// Once it asks for them, as in `deckhand-serve`.
    files: Option<Box<dyn files::Files>>,
    index: Option<Index>,
    /// It has this machine's git and programs.
    is_real: bool,
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(index) = self.index.take().filter(|index| !index.is_lost()) {
            self.there.0.borrow_mut().index = Some(index);
        }
    }
}
impl Outside for Worker {
    fn files(&mut self) -> &mut dyn files::Files {
        &mut **self.files.get_or_insert_with(|| Box::new(self.disk.files()))
    }
    fn puts_own(&mut self, at: &Place, bytes: &[u8]) -> Result<(), Refusal> {
        let put = if self.is_real { deckhand_files::write::own(at.path(), bytes).is_ok() } else { self.disk.puts_own(at.path(), bytes).is_ok() };
        put.then_some(()).ok_or_else(|| Refusal::new(ErrorCode::DiskFull, "There is no room."))
    }
    /// (Somebody has the lock as long as a file has its name.)
    fn accounts(&mut self, file: &Place, change: &mut dyn FnMut(&mut Map<String, Value>) -> bool) -> Result<(), Refusal> {
        let lock = file.folder().and_then(|folder| folder.inside(&format!("{}.lock", file.name()))).expect("it is in a folder");
        if self.files().at(&lock, files::Last::Itself)?.is.is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "Somebody else is changing the list of accounts."));
        }
        let is_there = self.files().at(file, files::Last::Followed)?.is.is_some();
        let text = if is_there { self.files().read(file, crate::limits::ACCOUNTS_BYTES_MAX, files::Over::Refuse)?.bytes } else { b"{}".into() };
        let mut all = serde_json::from_slice(&text).map_err(|_| Refusal::new(ErrorCode::NotReadable, "The list of accounts is no list."))?;
        if change(&mut all) {
            self.disk.put(file.path(), serde_json::to_vec_pretty(&all).expect("JSON"));
        }
        Ok(())
    }
    /// The real one, in memory. The world keeps it, also when a core is killed.
    fn index(&mut self) -> Result<&mut Index, Refusal> {
        assert_eq!(self.pool, Pool::Index, "only one job at a time has the memory's databases");
        if self.index.is_none() {
            let mut world = self.there.0.borrow_mut();
            if let Some(why) = &world.index_refuses {
                return Err(why.clone());
            }
            let index = world.index.take().unwrap_or_else(Index::in_memory);
            index.is_full(world.trouble.is_some());
            self.index = Some(index);
        }
        Ok(self.index.as_mut().expect("just now"))
    }
    fn look(&mut self, look: &Look) -> Result<Looked, Refusal> {
        let looks = self.there.0.borrow().looks.clone();
        if let Some(looks) = looks {
            return looks(look);
        }
        let said = look.launch().argv.join(" ");
        Ok(Looked { exit: deckhand_protocol::activity::Exit::Code(0), out: said.into(), err: vec![], cut: false })
    }
    fn run(&mut self, run: &Run) -> Result<git::Ran, Refusal> {
        if self.is_real { run.by(|run| system::run(run, &self.steps)) } else { self.answers().runs(&self.steps, run) }
    }
    fn plugin_host(&mut self) -> Result<PluginHost, Refusal> {
        let mut world = self.there.0.borrow_mut();
        let process = program(30000 + world.hosts.len() as u32);
        let input = Arc::new(std::sync::Mutex::new(Vec::new()));
        world.hosts.insert(process, Arc::downgrade(&input));
        world.runs.insert(process);
        Ok(PluginHost::new(process, input))
    }
    fn capture(&mut self, run: &Run, input: &[u8], most: usize) -> Result<deckhand_files::program::Captured, Refusal> {
        if self.is_real { run.by(|run| system::capture(run, input, most, &self.steps)) } else { self.there.0.borrow_mut().captures.pop_front().expect("no scripted output") }
    }
    fn git(&mut self, git: &UsersGit, within: Duration) -> Box<dyn git::Git> {
        if self.is_real { Box::new(system::git(git.env().clone(), vec![], within, self.steps.clone())) } else { Box::new(self.answers().git(&self.steps)) }
    }
    fn end(&mut self, program: ProcessId) -> Result<(), Refusal> {
        let mut world = self.there.0.borrow_mut();
        if world.cant_tell {
            return Err(Refusal::new(ErrorCode::Busy, "Nobody can tell whether it is there."));
        }
        world.holder.is_killed(program);
        world.processes.retain(|it| it.id != program);
        Ok(())
    }
    fn processes(&mut self) -> Result<Vec<Lives>, Refusal> {
        let world = self.there.0.borrow();
        if world.cant_tell { Err(Refusal::new(ErrorCode::Busy, "Nobody can tell which are there.")) } else { Ok(world.processes.clone()) }
    }
    fn tcp_probe(&mut self, port: u16, _timeout: Duration) -> bool {
        self.there.0.borrow().services.tcp_up.contains(&port)
    }
    fn port_owner(&mut self, port: u16) -> PortBusy {
        self.there.0.borrow().services.port_owners.get(&port).cloned().unwrap_or(PortBusy::Free)
    }
    fn service_port_held(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, ports: &[u16]) -> bool {
        let world = self.there.0.borrow();
        synthetic_service_port_held(&world, lock.told().as_str(), leader, receipt, ports)
    }
    fn service_inspect(&mut self, lock: &Place, leader: Option<ProcessId>) -> Result<ServiceProcess, Refusal> {
        let world = self.there.0.borrow();
        Ok(synthetic_service_inspect(&world, lock.told().as_str(), leader))
    }
    fn service_attempt(&mut self, directory: &Place, attempt: u64) -> Result<Attempt, Refusal> {
        let mut world = self.there.0.borrow_mut();
        let directory = directory.told().as_str().to_owned();
        let record = Attempt { directory: directory.clone(), device: 1, inode: attempt, attempt };
        assert!(world.services.attempts.insert(directory, record.clone()).is_none());
        Ok(record)
    }
    fn discard_service_attempt(&mut self, attempt: &Attempt) -> Result<(), Refusal> {
        let mut world = self.there.0.borrow_mut();
        if world.services.attempts.get(&attempt.directory) == Some(attempt) {
            world.services.attempts.remove(&attempt.directory);
        }
        Ok(())
    }
    fn service_control(&mut self, lock: &Place, leader: Option<ProcessId>, receipt: &ServiceReceipt, action: ServiceControl) -> Result<ServiceProcess, Refusal> {
        let mut world = self.there.0.borrow_mut();
        let lock = lock.told();
        let path = lock.as_str();
        let key = receipt.child;
        let unknown = ServiceProcess { uncertain: true, ..ServiceProcess::default() };
        if world.services.attempts.get(&receipt.attempt.directory) != Some(&receipt.attempt) {
            return Ok(unknown);
        }
        let prepared = world
            .holder
            .ran
            .iter()
            .find(|r| r.key == key && matches!(&r.launch.role, Role::ReceiptedService(s,a) if s.run_lock == path && a == &receipt.attempt))
            .map(holder::Ran::id)
            .or_else(|| world.services.before_lock.get(&key).copied());
        if prepared.is_none() && action == ServiceControl::Recover {
            world.services.cancelled.insert(key);
        }
        if leader.is_some() && prepared != leader || prepared.is_none() && !world.services.cancelled.contains(&key) {
            return Ok(unknown);
        }
        let mut result = match action {
            ServiceControl::Inspect | ServiceControl::Retire => synthetic_service_inspect(&world, path, prepared),
            ServiceControl::Recover if prepared.is_none() => synthetic_service_inspect(&world, path, None),
            ServiceControl::Recover => synthetic_service_signal(&mut world, path, prepared, key, ServiceSignal::Kill),
            ServiceControl::Signal(signal) => synthetic_service_signal(&mut world, path, prepared, key, signal),
        };
        if result.leader_alive && !world.services.closed_witness_fd.contains(&key) {
            result.lock_held = true;
        }
        if let Some(entry) = world.services.locks.get(path) {
            for p in &entry.processes {
                if world.services.witnesses.get(&p.id) == Some(&key) {
                    result.lock_held = true;
                    result.inherited |= p.holds_lock_fd && prepared.is_some();
                }
            }
        }
        if action == ServiceControl::Retire && !result.may_run() {
            world.services.attempts.remove(&receipt.attempt.directory);
        }
        Ok(result)
    }
    fn midnight(&self, at: Wall) -> Wall {
        let zone = self.there.0.borrow().zone;
        Wall::at((at.ms() + zone).div_euclid(DAY) * DAY - zone)
    }
    fn cancelled(&self) -> bool {
        self.steps.is_stopped()
    }
}
impl Worker {
    fn answers(&self) -> answers::Answers {
        self.there.0.borrow().answers.clone()
    }
}

fn synthetic_lock_occupancy(world: &World, lock_path: &str) -> crate::engine::io::LockOccupancy {
    use crate::engine::io::LockOccupancy;
    if world.cant_tell || world.services.uncertain.contains(lock_path) {
        return LockOccupancy::Uncertain;
    }
    let entry = world.services.locks.get(lock_path);
    let holder_holds_lock =
        world.holder.ran.iter().any(|r| r.runs && !world.services.closed_lock_fd.contains(&r.key) && matches!(&r.launch.role, Role::ReceiptedService(s, _) if s.run_lock == lock_path));
    let fd_holder = entry.is_some_and(|e| e.processes.iter().any(|p| p.holds_lock_fd));
    let external = entry.is_some_and(|e| e.external_lock_holder.is_some());
    if holder_holds_lock || fd_holder || external { LockOccupancy::Exclusive { dev: 1, ino: 1 } } else { LockOccupancy::Free }
}

fn synthetic_service_port_held(world: &World, lock_path: &str, leader: Option<ProcessId>, receipt: &ServiceReceipt, ports: &[u16]) -> bool {
    use crate::engine::io::{ObservedProc, owns_service_port};
    let entry = world.services.locks.get(lock_path);
    let leader_reused = leader.is_some_and(|l| entry.is_some_and(|e| e.processes.iter().any(|p| p.id.pid == l.pid && (l.started == 0 || p.id.started != l.started))));
    for &port in ports {
        let Some(PortBusy::Held { pid: Some(owner_pid), .. }) = world.services.port_owners.get(&port) else {
            continue;
        };
        let owned_in_entry = entry.is_some_and(|e| {
            e.processes.iter().any(|p| {
                p.id.pid == *owner_pid
                    && owns_service_port(
                        ObservedProc { pid: p.id.pid, born: p.id.started, group: p.group, holds_exclusive_lock_100: p.holds_lock_fd },
                        0,
                        leader,
                        leader_reused,
                        world.services.witnesses.get(&p.id) == Some(&receipt.child),
                    )
            })
        });
        let owned_in_holder = world.holder.ran.iter().any(|r| {
            let pid = r.id();
            let holds_lock = !world.services.closed_lock_fd.contains(&r.key) && matches!(&r.launch.role, Role::ReceiptedService(s, _) if s.run_lock == lock_path);
            r.runs
                && pid.pid == *owner_pid
                && owns_service_port(
                    ObservedProc { pid: pid.pid, born: pid.started, group: pid.pid, holds_exclusive_lock_100: holds_lock },
                    0,
                    leader,
                    leader_reused,
                    r.key == receipt.child && !world.services.closed_witness_fd.contains(&r.key),
                )
        });
        if owned_in_entry || owned_in_holder {
            return true;
        }
    }
    false
}

fn synthetic_service_inspect(world: &World, lock_path: &str, leader: Option<ProcessId>) -> ServiceProcess {
    let lock_state = synthetic_lock_occupancy(world, lock_path);
    if lock_state.is_uncertain() {
        return ServiceProcess { leader_alive: false, lock_held: false, inherited: false, uncertain: true, signaled: 0, held_by: Some("process state could not be verified".into()) };
    }
    let entry = world.services.locks.get(lock_path);
    let leader_in_holder = leader.is_some_and(|l| l.pid > 1 && l.started != 0 && world.holder.is_there(l));
    let leader_in_entry = leader.is_some_and(|l| l.pid > 1 && l.started != 0 && entry.is_some_and(|e| e.processes.iter().any(|p| p.id == l)));
    let leader_alive = leader_in_holder || leader_in_entry;
    let holder_holds_lock =
        world.holder.ran.iter().any(|r| r.runs && !world.services.closed_lock_fd.contains(&r.key) && matches!(&r.launch.role, Role::ReceiptedService(s, _) if s.run_lock == lock_path));
    let fd_holder = entry.and_then(|e| e.processes.iter().find(|p| p.holds_lock_fd));
    let external = entry.and_then(|e| e.external_lock_holder.as_ref());
    let lock_held = lock_state.is_held();
    let held_by = if leader_alive {
        let pid = leader.map_or(0, |l| l.pid);
        let name = entry.and_then(|e| e.processes.iter().find(|p| Some(p.id) == leader).map(|p| p.name.as_str())).unwrap_or("service");
        Some(format!("it can't be stopped: held by {name} (pid {pid})"))
    } else if let Some(p) = fd_holder {
        Some(format!("its run lock can't be freed: held by {} (pid {})", p.name, p.id.pid))
    } else if let Some(ext) = external {
        Some(format!("its run lock can't be freed: held by {ext}"))
    } else if holder_holds_lock {
        Some("its run lock is held by a running service instance".into())
    } else {
        None
    };
    ServiceProcess { leader_alive, lock_held, inherited: false, uncertain: false, signaled: 0, held_by }
}

fn synthetic_service_signal(world: &mut World, lock_path: &str, leader: Option<ProcessId>, key: ChildKey, signal: ServiceSignal) -> ServiceProcess {
    use crate::engine::io::{ObservedProc, eligible_for_signal};
    let lock_state = synthetic_lock_occupancy(world, lock_path);
    if lock_state.is_uncertain() {
        return ServiceProcess { leader_alive: false, lock_held: false, inherited: false, uncertain: true, signaled: 0, held_by: Some("process state could not be verified".into()) };
    }
    let before = synthetic_service_inspect(world, lock_path, leader);
    let mut signaled = 0;
    if before.leader_alive
        && let Some(l) = leader
        && world.holder.is_there(l)
        && eligible_for_signal(ObservedProc { pid: l.pid, born: l.started, group: l.pid, holds_exclusive_lock_100: false }, 0, leader, true, lock_state)
    {
        world.services.signals.push((lock_path.to_owned(), l.pid, signal));
        signaled += 1;
        let ignores = signal == ServiceSignal::Term && world.services.ignores_term.contains(&l);
        if !ignores {
            world.holder.is_killed(l);
        }
    }
    if let Some(entry) = world.services.locks.get_mut(lock_path) {
        let mut to_signal = Vec::new();
        entry.processes.retain(|p| {
            let obs = ObservedProc { pid: p.id.pid, born: p.id.started, group: p.group, holds_exclusive_lock_100: p.holds_lock_fd };
            let inherited = p.id.pid > 1 && p.id.started != 0 && p.holds_lock_fd && world.services.witnesses.get(&p.id) == Some(&key);
            if !inherited && !eligible_for_signal(obs, 0, leader, before.leader_alive, lock_state) {
                return true;
            }
            assert!(!p.stranger, "stranger process {:?} was signalled", p.id);
            to_signal.push(p.id.pid);
            signal == ServiceSignal::Term && p.ignores_term
        });
        for pid in to_signal {
            world.services.signals.push((lock_path.to_owned(), pid, signal));
            signaled += 1;
        }
    }
    let mut after = synthetic_service_inspect(world, lock_path, leader);
    after.signaled = signaled;
    after
}
/// What a worker has, for a domain's `Work` without a `Desk`: these files (`Disk::files`, or `disk::real` in a temporary folder),
/// and programs as in a `Desk`.
pub fn a_worker(files: impl disk::Stepped + 'static) -> impl Outside {
    a_worker_with(files, &answers::Answers::default())
}
/// The same of another pool.
pub fn a_worker_in<F: disk::Stepped + 'static>(pool: Pool, files: F) -> impl Outside + use<F> {
    Worker { pool, there: There::default(), steps: files.steps(), disk: disk::Disk::default(), files: Some(Box::new(files)), index: None, is_real: false }
}
/// The same, and git and the programs that change something say this.
pub fn a_worker_with<F: disk::Stepped + 'static>(files: F, answers: &answers::Answers) -> impl Outside + use<F> {
    let there = There::default();
    there.0.borrow_mut().answers = answers.clone();
    Worker { pool: Pool::Files, there, steps: files.steps(), disk: disk::Disk::default(), files: Some(Box::new(files)), index: None, is_real: false }
}
/// The same with this machine's disk ([`disk::real`]), its git and its programs, for a `Work` in a temporary folder: what the program
/// gives its workers. The git is [`users_git`].
pub fn a_real_worker(home: &Path, steps: &disk::Steps) -> impl Outside + use<> {
    Worker { pool: Pool::Files, there: There::default(), steps: steps.clone(), disk: disk::Disk::default(), files: Some(Box::new(disk::real(home, steps))), index: None, is_real: true }
}
pub fn on_disk(file: Option<&[u8]>) -> OnDisk {
    file.map_or(OnDisk::Nothing(DiskHasNothing {}), |file| OnDisk::File(DiskHas { hash: Sha256(sha2::Sha256::digest(file).into()) }))
}

impl Someone {
    /// Who is at the other end, and what they say of themselves.
    pub fn end(&self) -> (Peer, Kind) {
        (self.peer.clone(), self.kind.clone())
    }
    /// Its next request.
    pub fn request(&mut self, command: impl Into<Command>) -> Request {
        Request { id: self.next_id(), command: command.into() }
    }
}

/// How a core ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ends {
    Killed,
    /// What wasn't on the drive is gone.
    PowerCut,
    /// Somebody puts `World::copy` back in its place, and says so.
    PutBack,
}

pub struct Desk {
    pub core: Core,
    pub there: There,
    pub inbox: Inbox,
    /// Who is still heard in this round, one message of each.
    round: VecDeque<LinkId>,
    pub turns: u64,
    /// How often a slow reader had room again, and was shown everything anew.
    pub shown_anew: u64,
    /// How many cores there were.
    cores: u64,
    links: u64,
    pub setup: Setup,
    pub cast: &'static Cast,
}

/// Whoever is at one end of a link, and what they were told.
#[derive(Clone)]
pub struct Someone {
    pub link: LinkId,
    pub run: u64,
    pub welcome: Welcome,
    /// What its request ids begin with.
    pub epoch: StoreEpoch,
    peer: Peer,
    kind: Kind,
    seq: u64,
    /// The last answer that it has.
    pub serial: Count,
    pub views: Replica,
    pub watches: Vec<ViewName>,
    /// Whether this link has brought them once.
    pub has_views: bool,
    /// The last view that came, and the last that an answer spoke of, each with the core that it was of.
    at: Option<(u64, ViewRev)>,
    needs: Option<(u64, ViewRev)>,
    /// Answers that it has and doesn't show yet: the view that they speak of is still to come.
    held: Vec<(ViewRev, CoreMessage)>,
}

impl Someone {
    fn next_id(&mut self) -> RequestId {
        self.seq += 1;
        RequestId { epoch: self.epoch, client: self.run, seq: self.seq.into() }
    }
}

pub fn setup() -> Setup {
    let text = |text: &str| Line::new(text).unwrap();
    Setup {
        home: Place::new(HOME).unwrap(),
        data: Place::new(HOME).unwrap().inside(".local/share/deckhand").unwrap(),
        home_said: None,
        name: text("desk"),
        os: text("linux"),
        arch: text("x86_64"),
        version: None,
        installed: Some(text("1.0-0123456789ab")),
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![Place::new("/w/tmp").unwrap()],
        socket: Place::new("/run/deckhand/core.sock").unwrap(),
        boot: "the first".into(),
        managed: false,
        runs_without_login: true,
        window: tokens::hash(&Secret::new(WINDOW)),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: HOLDER_NEEDS,
        began_with: BeganWith::default(),
    }
}
/// What a core in a test is put together of: a domain's own has only that one and those that it uses.
pub struct Cast {
    pub domains: &'static Domains,
    /// This agent of a tab is in this project, for which the user chose this level and then the rest.
    pub is_on: fn(&mut Cx<'_>, AgentId, ProjectId, Level, Vec<PolicyChange>),
    /// What of a script its domains do.
    pub says: Say,
    /// All that `check` passes over while it doesn't change, looked at whatever a test did.
    pub at_the_end: fn(&Model),
    /// What each new core of these does by itself first of all, so that no test has to wait for it.
    pub at_first: fn(&mut Desk),
}
pub fn start(there: &There, setup: Setup, cast: &'static Cast) -> Result<Core, String> {
    let mut core = Core::start(Box::new(there.clone()), setup, cast.domains)?;
    core.check(); // (first: what comes now would hide a change that the start left behind)
    core.model[Probe].speaks(&cast.says);
    core.model.settle();
    Ok(core)
}
/// Good as long as the machine runs: for whoever's program doesn't matter to a test.
pub fn always() -> Good {
    Good::While(vec![program(1)])
}
pub fn for_agent(n: u64) -> Token {
    let caller = Caller::Agent { agent: AgentId::here(n), role: AgentRole::TabAgent };
    Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() }
}
pub fn for_script() -> Token {
    Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: always() }
}
/// Signed as Deckhand's window. What isn't a release is a development build.
pub fn signed(version: &str) -> Option<Signed> {
    Some(Signed { version: Release::parse(version) })
}
pub fn program(pid: u32) -> ProcessId {
    ProcessId { pid, started: 1 }
}

impl Drop for Desk {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            (self.cast.at_the_end)(self.model());
        }
    }
}
/// A core of the engine, whoever does what a script says (`probe`), and these domains, each after those that it uses. What they do says
/// each of them once, in its `impl Domain`. Behind a `;` stands what one of them asks for by its type (`Above::others`). What a test has otherwise stands before it: `Cast { at_the_end, ..cast!(Settings, Policy) }`.
#[macro_export]
macro_rules! cast {
    ($($state:ty),* $(; $($others:expr),+)?) => {{
        use $crate::{engine::{above::Above, testing::probe}, model::{Domains, Part}};
        const PARTS: &[Part] = &[Part::of::<probe::Probe>(), $( Part::of::<$state>() ),*];
        static DOMAINS: Domains = Domains {
            parts: PARTS,
            commands: |command| PARTS.iter().find_map(|part| (part.command)(command)).unwrap_or(Box::new(probe::Nobodys)),
            views: |view, see, into| PARTS.iter().for_each(|part| (part.view)(view, see, into)),
            names_agents: |view| PARTS.iter().any(|part| (part.names_agents)(view)),
            above: Above { others: &[$($(&$others),+)?], ..probe::ABOVE.with(PARTS) },
        };
        $crate::engine::testing::Cast { domains: &DOMAINS, is_on: probe::is_on, says: probe::says, at_the_end: |_| {}, at_first: |_| {} }
    }};
}
pub use cast;
/// `Desk` for the tests of one package, with its `Cast`: all else is this one's.
#[macro_export]
macro_rules! desk {
    ($cast:path) => {
        pub struct Desk($crate::engine::testing::Desk);
        impl std::ops::Deref for Desk {
            type Target = $crate::engine::testing::Desk;
            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }
        impl std::ops::DerefMut for Desk {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.0
            }
        }
        impl Default for Desk {
            fn default() -> Self {
                Self::new()
            }
        }
        impl Desk {
            pub fn new() -> Self {
                Self::of($crate::engine::testing::setup(), &$cast)
            }
            pub fn of(setup: $crate::engine::Setup, cast: &'static $crate::engine::testing::Cast) -> Self {
                Self($crate::engine::testing::Desk::of(setup, cast))
            }
            /// Its files are real ones, in this folder. The store and all else is made up as ever.
            #[allow(dead_code, reason = "not every package has a test with real files")]
            pub fn on_this_machine(root: &std::path::Path) -> Self {
                Self($crate::engine::testing::Desk::of_this_machine(root, &$cast))
            }
        }
    };
}
pub use desk;

impl Desk {
    /// Its files are real ones, in this folder. The store and all else is made up as ever.
    pub fn of_this_machine(root: &Path, cast: &'static Cast) -> Self {
        let home = Place::new(root.join(&HOME[1..]).to_str().expect("a folder for tests")).unwrap();
        let desk = Self::of(Setup { data: home.inside(".local/share/deckhand").unwrap(), socket: home.inside("run/v2/core.sock").unwrap(), home, ..setup() }, cast);
        desk.there.0.borrow_mut().machine = Some((root.into(), disk::Steps::default()));
        desk
    }
    pub fn of(setup: Setup, cast: &'static Cast) -> Self {
        let there = There::default();
        let mut desk = Self { core: start(&there, setup.clone(), cast).unwrap(), there, inbox: Inbox::default(), round: VecDeque::new(), turns: 0, shown_anew: 0, cores: 1, links: 0, setup, cast };
        (cast.at_first)(&mut desk);
        desk
    }
    /// A core that ended, and the next one.
    pub fn restart(&mut self, how: Ends) {
        {
            let mut world = self.there.0.borrow_mut();
            match how {
                Ends::Killed => {}
                Ends::PowerCut => world.store = world.on_drive.clone(),
                Ends::PutBack => {
                    world.store = world.copy.clone().expect("somebody made one");
                    world.on_drive = world.store.clone();
                }
            }
            // (until something is stored)
            world.may_lack |= how != Ends::Killed;
            world.effect = None;
            let all: Vec<_> = (1..=self.links).map(LinkId).collect();
            world.dropped.extend(all);
            (world.jobs, world.cancelled, world.watched, world.guarded, world.links) = Default::default();
            world.was_killed = true;
            (world.lives, world.is_dead) = (None, false);
            world.marked = world.revision;
            // (what it hasn't read is lost. A test that wants it to arrive cuts the link itself.)
            world.holder.cut(0);
            if how == Ends::PowerCut {
                world.holder.loses_power();
            }
        }
        (self.inbox, self.round) = Default::default();
        self.cores += 1;
        if how == Ends::PowerCut {
            self.setup.boot = format!("that of core {}", self.cores);
        }
        self.core = start(&self.there, self.setup.clone(), self.cast).unwrap();
        self.check();
        (self.cast.at_first)(self);
    }
    /// What the core holds of itself, and what the world saw it do: nobody is ever told that such a request never ran.
    fn check(&self) {
        self.core.check();
        let own = &self.core.model.engine;
        if self.there.0.borrow().is_dead {
            return;
        }
        for id in &self.there.0.borrow().did {
            assert!(own.requests.get(id).is_some() || !own.never_ran(*id), "{id} did something, and is said to have never run");
        }
    }

    /// How many there were, with this one.
    pub fn cores(&self) -> u64 {
        self.cores
    }
    /// All that was done is stored, and the holder was told all.
    pub fn owes_nothing(&self) -> bool {
        !self.core.model.owes() && self.core.held.is_empty()
    }
    pub fn model(&self) -> &Model {
        &self.core.model
    }
    pub fn turn(&mut self, event: Event) {
        self.turns += 1;
        self.core.turn(event).unwrap();
        self.check();
        self.brings_screens();
    }
    fn brings_screens(&mut self) {
        const JOB: &str = "AtDrive(";
        if self.there.0.borrow().screens_wait || !self.is_at_work(JOB) {
            return;
        }
        let brings = self.is_at_work("AtDrive(ReadBack");
        self.works(JOB);
        if brings {
            // (only news puts a screen in its place)
            self.happens(self.model().above().terminals.goes_on);
            self.brings_screens();
        }
    }
    /// Something that the world does to the model, in a turn of its own.
    pub fn does(&mut self, what: impl FnOnce(&mut Cx<'_>)) {
        // (the engine catches every panic: one in here is the test's own)
        let mut is_through = false;
        self.core
            .unit(None, |cx| {
                what(cx);
                is_through = true;
                Ok(Told::Later)
            })
            .unwrap();
        assert!(is_through, "what the test does or claims in here is wrong");
        self.core.go_on_with_all().unwrap();
        self.core.look_whether_it_rests();
        self.check();
    }
    /// The same for what can be refused. Then nothing of it was done.
    pub fn tries<T>(&mut self, what: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let mut came = None;
        let run = |cx: &mut Cx<'_>| {
            let it = what(cx);
            let told = it.as_ref().map(|_| Told::Later).map_err(Refusal::clone);
            came = Some(it);
            told
        };
        self.core.unit(None, run).unwrap();
        self.core.go_on_with_all().unwrap();
        self.core.look_whether_it_rests();
        self.check();
        came.expect("what the test does or claims in here is wrong")
    }
    /// Whether the engine still retains watched-client state for `client`.
    pub fn has_client(&self, client: u64) -> bool {
        self.core.clients.0.contains_key(&client)
    }
    /// Runs `what` through [`Core::try_unit`], returning `Err(not_stored)` if the durable commit fails.
    pub fn commits<T>(&mut self, what: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let mut is_through = false;
        let came = self
            .core
            .try_unit(|cx| {
                let it = what(cx);
                is_through = true;
                it
            })
            .unwrap();
        assert!(is_through, "what the test does or claims in here is wrong");
        self.core.look_whether_it_rests();
        self.check();
        came
    }
    /// The same for a program that is at this link, as in a command of its own. (Which page of a browser it is only a command says: `asks`.)
    pub fn does_as(&mut self, who: &Someone, what: impl FnOnce(&mut Cx<'_>)) {
        let link = self.model().engine.links.get(&who.link).expect("they are there").clone();
        let caller: &'static Caller = Box::leak(link.caller.expect("they were let in").into());
        self.does(|cx| {
            (cx.caller, cx.token) = (caller, link.token);
            what(cx);
        });
    }
    /// Something that the world did, whatever the disk says: it can't be undone.
    pub fn happens(&mut self, what: impl FnOnce(&mut Cx<'_>)) {
        self.core.news(None, what).unwrap();
        self.core.go_on_with_all().unwrap();
        self.core.look_whether_it_rests();
        self.check();
    }
    /// The time goes on, and whatever is due then is done.
    pub fn later(&mut self, by: Duration) {
        let end = self.there.0.borrow().now + by.as_millis() as u64;
        // (with a full disk it tries again every 5 s)
        for _ in 0..100 + by.as_secs() / 4 {
            let next = self.core.next_deadline().map(|at| at.0.div_ceil(1_000_000)).filter(|at| *at <= end);
            let Some(next) = next else {
                let mut world = self.there.0.borrow_mut();
                world.now = world.now.max(end);
                return;
            };
            {
                let mut world = self.there.0.borrow_mut();
                world.now = world.now.max(next);
            }
            self.turn(Event::Deadline);
        }
        panic!("something is due again and again: {:?}", self.core.next_deadline());
    }

    /// Something needs this core from now on, also with nobody there. Else it ends after `REST`, and hears nobody any more.
    pub fn is_needed(&mut self) {
        self.does(|cx| cx.model[Probe].set("awake", "a schedule"));
    }

    // ---- workers
    /// Ends the job whose text has this in it.
    pub fn works(&mut self, job: &str) {
        let slot = {
            let world = self.there.0.borrow();
            let found = world.jobs.iter().find(|(_, it)| format!("{it:?}").contains(job)).map(|(slot, _)| *slot);
            found.unwrap_or_else(|| panic!("{job} doesn't run: {:?}", world.jobs))
        };
        self.works_in(slot, false);
    }
    /// Ends the job in this place. `through`: it had done all of it before it heard that it should end. Whether it has done it.
    pub fn works_in(&mut self, slot: Slot, through: bool) -> bool {
        let (job, cancelled, disk, machine, is_full) = {
            let mut world = self.there.0.borrow_mut();
            let (job, cancelled) = (world.jobs.remove(&slot).expect("it runs"), world.cancelled.remove(&slot));
            (job, cancelled && !through, world.files.clone(), world.machine.clone(), world.trouble.is_some())
        };
        let at = Clock::now(&self.there).wall;
        disk.works(cancelled, is_full, at);
        let (is_real, steps) = (machine.is_some(), machine.as_ref().map_or_else(|| disk.steps().clone(), |it| it.1.clone()));
        let files = machine.map(|(root, steps)| Box::new(disk::real(&root.join(&HOME[1..]), &steps)) as Box<dyn files::Files>);
        let made = disk::until_killed(|| job.run(&mut Worker { pool: slot.pool, there: self.there.clone(), steps, disk: disk.clone(), files, index: None, is_real }));
        disk.works(false, false, at);
        let Some(made) = made else {
            let loses_power = self.there.0.borrow().loses_power;
            self.restart(if loses_power { Ends::PowerCut } else { Ends::Killed });
            return false;
        };
        let is_done = made.is_ok();
        self.turn(Event::Done { slot, made });
        is_done
    }

    pub fn is_at_work(&self, job: &str) -> bool {
        self.there.0.borrow().jobs.values().any(|it| format!("{it:?}").contains(job))
    }

    // ---- the session holder
    /// The core gets a link to it, and hears what it has.
    pub fn attaches(&mut self) {
        let attached = {
            let world = &mut *self.there.0.borrow_mut();
            world.holder.now = world.now;
            world.holder.attaches()
        };
        self.turn(Event::Holder(FromHolder::Attached(attached)));
    }
    /// The link goes, and so many of the frames on it still arrive.
    pub fn cuts(&mut self, arrive: usize) {
        self.there.0.borrow_mut().holder.cut(arrive);
        self.turn(Event::Holder(FromHolder::Gone));
    }
    /// It ends without a word: `Scripted::dies`.
    pub fn holder_dies(&mut self) {
        self.there.0.borrow_mut().holder.dies();
        self.turn(Event::Holder(FromHolder::Gone));
    }
    /// The holder does something, and the core hears each of its frames if there is a link. (Else the next list says it.)
    pub fn holder(&mut self, does: impl FnOnce(&mut holder::Scripted) -> Vec<Vec<u8>>) {
        let (said, linked) = {
            let World { holder, now, .. } = &mut *self.there.0.borrow_mut();
            holder.now = *now;
            (does(holder), holder.linked)
        };
        said.into_iter().filter(|_| linked).for_each(|frame| self.turn(Event::Holder(FromHolder::Said(frame))));
    }

    // ---- clients
    pub fn window(&mut self) -> Someone {
        self.window_of(program(100)).unwrap()
    }
    /// The window that this program is.
    pub fn window_of(&mut self, program: ProcessId) -> Result<Someone, Refusal> {
        let kind = Kind::Window(WindowHello { token: Secret::new(WINDOW) });
        let mut window = self.opens(Peer::Program { line: vec![program], ours: signed("1.0.0") }, kind)?;
        self.watch(&mut window, &[ViewName::Notifications, ViewName::Confirmations, ViewName::Client]);
        Ok(window)
    }
    /// Somebody else who sees the bell.
    pub fn another_user(&mut self) -> Someone {
        let mut other = self.browser();
        self.watch(&mut other, &[ViewName::Notifications]);
        other
    }
    /// An agent with a tab of its own, and with the rights that it has on this level.
    pub fn agent(&mut self, n: u64, level: Level) -> Someone {
        self.may(n, level, None);
        self.program(for_agent(n))
    }
    /// The agent of a tab, on this level, and maybe further than its session. It is in a project of its own, for which the user
    /// chose that.
    pub fn may(&mut self, agent: u64, level: Level, reach: Option<Reach>) {
        let is_on = self.cast.is_on;
        self.does(|cx| is_on(cx, AgentId::here(agent), ProjectId::here(agent), level, probe::bounds(reach)));
    }
    pub fn plugin_hosts(&self) -> Vec<ProcessId> {
        self.there.0.borrow().hosts.iter().filter_map(|(id, pipe)| pipe.upgrade().map(|_| *id)).collect()
    }
    fn settings_of(&self, process: ProcessId) -> deckhand_protocol::plugin::WorkerSettings {
        let input = self.there.0.borrow().hosts[&process].upgrade().expect("live host");
        let bytes = input.lock().unwrap();
        deckhand_protocol::plugin::HostSettings::read(&bytes[4..]).unwrap().workers.remove(0)
    }
    pub fn worker_budget(&self, process: ProcessId) -> deckhand_protocol::plugin::WorkerBudget {
        self.settings_of(process).budget
    }
    /// Connect as the worker that took these settings, through the real hello and token checks.
    pub fn worker(&mut self, process: ProcessId) -> Result<Someone, Refusal> {
        let worker = self.settings_of(process);
        self.opens(Peer::Program { line: vec![process], ours: None }, Kind::Plugin(PluginHello { package: worker.package, token: worker.token }))
    }
    pub fn plugin(&mut self, name: &str, may: &[PluginCapability]) -> Someone {
        let (mut given, package) = (None, Sha256([5; 32]));
        let caller = Caller::Plugin { plugin: name.parse().unwrap() };
        self.does(|cx| given = Some(give(cx, Token { caller, gets: Gets::Plugin { package, may: may.into() }, tab: None, session: None, good: always() })));
        self.opens(Peer::Program { line: vec![program(9)], ours: None }, Kind::Plugin(PluginHello { package, token: given.unwrap() })).unwrap()
    }
    /// Whoever has such a token.
    pub fn program(&mut self, token: Token) -> Someone {
        self.tries_program(token).unwrap()
    }
    /// With a full disk nobody gets one.
    pub fn tries_program(&mut self, token: Token) -> Result<Someone, Refusal> {
        let mut secret = None;
        self.does(|cx| secret = Some(tokens::give(cx, token.clone())));
        self.opens(Peer::Program { line: vec![program(200)], ours: None }, Kind::Program(ProgramHello { token: secret.unwrap() }))
    }
    /// The user in a paired browser.
    pub fn browser(&mut self) -> Someone {
        self.pairs(a_browser()).unwrap()
    }
    /// A browser or a machine that is let in from now on. (Pairing isn't the engine's.)
    pub fn pairs(&mut self, (peer, kind): (Peer, Kind)) -> Result<Someone, Refusal> {
        match &peer {
            Peer::Browser { device } => self.does(|cx| cx.model[Probe].pair(device, Some("k"))),
            Peer::Machine { machine } => self.does(|cx| cx.model[Probe].pair(machine, Some(""))),
            Peer::Program { .. } => {}
        }
        self.opens(peer, kind)
    }
    /// A link, and nothing is said on it yet.
    pub fn connects(&mut self, peer: &Peer) -> LinkId {
        self.links += 1;
        let link = LinkId(self.links);
        self.turn(Event::Opened { link, peer: peer.clone() });
        if !matches!(peer, Peer::Program { .. }) {
            self.there.0.borrow_mut().elsewhere.insert(link);
        }
        link
    }
    pub fn says_hello(&mut self, link: LinkId, kind: &Kind, run: Option<ClientRun>) {
        let hello = Hello { protocol: PROTOCOL, client: kind.clone(), version: None, run };
        self.turn(Event::Said { link, bytes: write_hello(&hello) });
    }
    fn is_let_in(&mut self, link: LinkId, kind: &Kind, run: ClientRun) -> Result<Welcome, Refusal> {
        self.says_hello(link, kind, Some(run));
        let said = self.next(link);
        if said.is_none() && self.there.0.borrow().is_dead {
            return Err(Refusal::new(ErrorCode::NotNow, "The core was killed before it could answer."));
        }
        match said.expect("a hello is answered") {
            CoreMessage::Welcome(welcome) => Ok(welcome),
            CoreMessage::Refused(refused) => Err(refused.refusal),
            other => panic!("{other:?} before the hello was answered"),
        }
    }
    /// A new run of a client.
    pub fn opens(&mut self, peer: Peer, kind: Kind) -> Result<Someone, Refusal> {
        let link = self.connects(&peer);
        let run = 0x1000 + link.0;
        let welcome = self.is_let_in(link, &kind, ClientRun { id: ClientId(run), received: Count::default() })?;
        Ok(Someone {
            link,
            run,
            epoch: welcome.store_epoch,
            welcome,
            peer,
            kind,
            seq: 0,
            serial: Count::default(),
            views: Replica::default(),
            watches: vec![],
            has_views: false,
            at: None,
            needs: None,
            held: vec![],
        })
    }
    /// The same client on a new link, with the answers that it has.
    pub fn comes_back(&mut self, client: &mut Someone) {
        self.tries_to_come_back(client).unwrap();
    }
    pub fn tries_to_come_back(&mut self, client: &mut Someone) -> Result<(), Refusal> {
        let link = self.connects(&client.peer.clone());
        client.welcome = self.is_let_in(link, &client.kind.clone(), ClientRun { id: ClientId(client.run), received: client.serial })?;
        client.link = link;
        client.epoch = client.welcome.store_epoch;
        // (whatever it had, it counts on from there. Without one the core has nothing of it, and counts from 1.)
        client.serial = client.welcome.again.map_or(Count::default(), |again| again.after);
        client.has_views = false;
        self.watches(client);
        Ok(())
    }
    /// All that came on a link, for whoever looks at each message.
    pub fn reads(&mut self, link: LinkId) -> Vec<CoreMessage> {
        std::iter::from_fn(|| self.next(link)).collect()
    }
    /// The core hears it now. (Also behind the end of its link: the engine does what it is told, and `serves` tells it nothing
    /// of that kind.)
    pub fn says(&mut self, client: &Someone, message: &ClientMessage) {
        if !self.is_open(client.link) {
            return self.turn(Event::Said { link: client.link, bytes: write(message) });
        }
        self.puts(client, message);
        while self.serves().is_some() {}
    }
    fn is_open(&self, link: LinkId) -> bool {
        !self.there.0.borrow().dropped.contains(&link)
    }
    /// It is on its way, and the core hasn't looked at it.
    pub fn puts(&mut self, client: &Someone, message: &ClientMessage) {
        self.inbox.put(client.link, Came::Message(write(message)));
    }
    /// The core does the next message, and whose that was. (Nothing that came behind the last word of a link counts.)
    pub fn serves(&mut self) -> Option<LinkId> {
        loop {
            if self.round.is_empty() {
                self.round = self.inbox.links().filter(|link| self.is_open(*link)).collect();
            }
            let link = self.round.pop_front()?;
            if self.is_open(link)
                && let Some(came) = self.inbox.take(link)
            {
                self.turn(came.of(link));
                return Some(link);
            }
        }
    }
    pub fn watch(&mut self, client: &mut Someone, views: &[ViewName]) {
        client.watches = views.into();
        self.watches(client);
        assert_eq!(self.hears(client), []);
    }
    /// It asks for its views again, and gets all of them as they are now.
    pub fn watches(&mut self, client: &Someone) {
        if !client.watches.is_empty() {
            self.subscribes(client, &client.watches);
        }
    }
    pub fn subscribes(&mut self, client: &Someone, views: &[ViewName]) {
        let views = views.iter().map(|view| Selector::View(OneView { view: *view })).collect();
        self.says(client, &ClientMessage::ViewSubscribe(ViewSubscribe { views }));
    }
    pub fn asks(&mut self, client: &mut Someone, command: impl Into<Command>) -> RequestId {
        let request = client.request(command);
        let id = request.id;
        self.says(client, &ClientMessage::Command(request));
        id
    }
    /// The same, and the core hasn't looked at it.
    pub fn puts_request(&mut self, client: &mut Someone, command: Command) -> RequestId {
        let id = client.next_id();
        self.puts(client, &ClientMessage::Command(Request { id, command }));
        id
    }
    /// Whose request this question of the engine's is about.
    pub fn asked_by(&self, ask: AskId) -> Option<RequestId> {
        self.core.model.engine.asks.get(&ask).map(|question| question.asked.id)
    }
    /// Has a script run: see `probe`.
    pub fn runs(&mut self, client: &mut Someone, script: &str) -> RequestId {
        self.asks(client, a_script(script))
    }
    pub fn answers(&mut self, client: &Someone, call: Count, answer: impl Into<Final>) {
        self.says(client, &ClientMessage::Answer(Answer { call, answer: answer.into() }));
    }
    pub fn has(&mut self, client: &Someone) {
        self.says(client, &ClientMessage::Received(Received { serial: client.serial }));
    }
    /// Its link is lost, with what is still on its way there, and it may come back.
    pub fn leaves(&mut self, client: &Someone) {
        self.closes(client.link, false);
    }
    pub fn hangs_up(&mut self, client: &Someone) {
        self.closes(client.link, true);
    }
    fn closes(&mut self, link: LinkId, by_them: bool) {
        self.inbox.forget(link);
        self.turn(Event::Closed { link, by_them });
    }
    /// Who that is for the core.
    pub fn caller(&self, client: &Someone) -> Option<Caller> {
        self.model().engine.links.get(&client.link)?.caller.clone()
    }
    /// The next message on its link. There is room again once it is read.
    fn next(&mut self, link: LinkId) -> Option<CoreMessage> {
        match self.takes(link)? {
            Sending::Message(message) => match read_core(&message) {
                Ok(FromCore::Message(message)) => Some(message),
                other => panic!("not a message: {other:?}"),
            },
            Sending::Stream(..) => panic!("bytes that nothing told of"),
            Sending::Frame(_) => panic!("a terminal that nobody looks at here"),
        }
    }
    /// Whatever comes next on a link, and the core hears that there is room again.
    pub fn takes(&mut self, link: LinkId) -> Option<Sending> {
        loop {
            let (next, flows) = {
                let mut world = self.there.0.borrow_mut();
                let outbox = world.link(link);
                (outbox.take(), outbox.flows_again())
            };
            if flows {
                self.turn(Event::Flows { link });
            }
            match next {
                Next::Send(what) => return Some(what),
                Next::AskForView => {
                    self.shown_anew += 1;
                    self.turn(Event::Room { link });
                }
                Next::Nothing => return None,
            }
        }
    }
    /// A token for the app in tab 1.
    pub fn app_token(&mut self, good: Good) -> Secret {
        self.there.0.borrow_mut().runs.extend([program(200), program(201)]);
        let mut secret = None;
        let caller = Caller::App { tab: "tab_1".parse().unwrap() };
        self.does(|cx| secret = Some(tokens::give(cx, Token { caller, gets: Gets::Nothing, tab: None, session: None, good })));
        secret.unwrap()
    }
    /// Its program connects, which was started by the one that the window started.
    pub fn app_says_hello(&mut self, link: LinkId, token: &Secret) {
        self.turn(Event::Opened { link, peer: Peer::Program { line: vec![program(203), program(200)], ours: None } });
        self.turn(Event::Said { link, bytes: serde_json::to_vec(&serde_json::json!({ "id": "h", "v": 1, "type": "hello", "token": token, "app": "an engine" })).unwrap() });
    }
    /// What `tabhost` heard of apps.
    pub fn app_said(&self) -> Option<&str> {
        self.model()[Probe].live("app said")
    }
    /// The lines that an app was sent: its link has them instead of messages.
    pub fn lines(&mut self, link: LinkId) -> Vec<serde_json::Value> {
        let mut world = self.there.0.borrow_mut();
        let links = world.links.entry(link).or_default();
        let next = || if let Next::Send(Sending::Message(line)) = links.take() { Some(serde_json::from_slice(&line).unwrap()) } else { None };
        std::iter::from_fn(next).collect()
    }
    /// What was too large for a message, which comes right after it.
    pub fn bytes(&mut self, link: LinkId, of: &Streamed) -> Vec<u8> {
        let next = self.there.0.borrow_mut().link(link).take();
        let Next::Send(Sending::Stream(channel, bytes)) = next else { panic!("they come beside it: {next:?}") };
        let mut incoming = Incoming::new(of.clone(), u64::MAX >> 11).unwrap();
        assert_eq!(channel, of.channel);
        incoming.piece(0, &bytes).unwrap();
        incoming.done().unwrap()
    }
    /// What a client was sent, but for its views, which it takes in. It holds an answer until it has the view that this
    /// speaks of, as every client does. Only on a new link can one come before its view, or on one that is over, where nothing is
    /// shown any more. None is lost.
    pub fn hears(&mut self, client: &mut Someone) -> Vec<CoreMessage> {
        self.hears_until(client, |_| false)
    }
    /// The same, and it reads no further than this message.
    pub fn hears_until(&mut self, client: &mut Someone, last: impl Fn(&CoreMessage) -> bool) -> Vec<CoreMessage> {
        self.takes_in(client, |new| new.iter().any(&last))
    }
    /// The same, and it reads a single message, whatever that is.
    pub fn hears_one(&mut self, client: &mut Someone) -> Vec<CoreMessage> {
        self.takes_in(client, |_| true)
    }
    /// Until `enough` says so, of each message that came: what it gave the client to hear.
    ///
    /// Each view is newer than the one before, and no answer speaks of an older one than the last: for every client, over all
    /// its links, for as long as it is the same core.
    fn takes_in(&mut self, client: &mut Someone, enough: impl Fn(&[CoreMessage]) -> bool) -> Vec<CoreMessage> {
        let mut others = vec![];
        let link = client.link;
        let is_over = |world: &World| world.is_dead || world.dropped.contains(&link);
        while let Some(message) = self.next(link) {
            let (new, views) = (others.len(), client.has_views);
            match message {
                CoreMessage::ViewDelta(delta) => {
                    self.is_newer(client, delta.at);
                    client.views.delta(delta).expect("each change follows the one before");
                }
                CoreMessage::ViewFull(full) => {
                    self.is_newer(client, full.at);
                    client.views.full(full);
                    client.has_views = true;
                }
                CoreMessage::ViewLarge(large) => {
                    self.is_newer(client, large.at);
                    let bytes = self.bytes(client.link, &large.views);
                    client.views.large(large.at, &bytes).unwrap();
                    client.has_views = true;
                }
                CoreMessage::Result(ResultMessage { needs, serial, .. }) | CoreMessage::Finished(Finished { needs, serial, .. }) => {
                    assert_eq!(serial.get(), client.serial.get() + 1, "an answer is missing, or came twice: {message:?}");
                    client.serial = serial;
                    let before = client.needs.replace((self.cores, needs));
                    assert!(before.is_none_or(|(core, before)| core != self.cores || before <= needs), "an answer speaks of an older view than the last: {before:?}, and then {message:?}");
                    let has_it = client.watches.is_empty() || client.views.covers(needs);
                    assert!(has_it || !client.has_views || is_over(&self.there.0.borrow()), "it came before its view: {message:?}");
                    if has_it { others.push(message) } else { client.held.push((needs, message)) }
                }
                other => others.push(other),
            }
            // (the first whole view of a link shows all that there is, whatever its number)
            let is_first = client.has_views && !views;
            let views = &client.views;
            others.extend(client.held.extract_if(.., |(needs, _)| is_first || views.covers(*needs)).map(|(_, message)| message));
            if enough(&others[new..]) {
                return others;
            }
        }
        // (if the link is over, they come with the next one)
        assert!(client.held.is_empty() || is_over(&self.there.0.borrow()), "the views of an answer never came: {:?}", client.held);
        others
    }
    fn is_newer(&self, client: &mut Someone, at: ViewRev) {
        let before = client.at.replace((self.cores, at));
        assert!(before.is_none_or(|(core, before)| core != self.cores || before < at), "a view goes back: {before:?}, and then {at:?}");
    }
    /// All that is still on its way over a link that the core has done with. It is shown nothing any more, so an answer among it
    /// may speak of a view that never comes.
    pub fn last_words(&mut self, link: LinkId) -> Vec<CoreMessage> {
        let mut words = vec![];
        loop {
            let next = self.there.0.borrow_mut().link(link).take();
            match next {
                Next::Send(Sending::Message(message)) => words.extend(match read_core(&message) {
                    Ok(FromCore::Message(message)) => Some(message),
                    _ => None,
                }),
                Next::Send(Sending::Stream(..) | Sending::Frame(_)) => {}
                Next::AskForView => self.turn(Event::Room { link }),
                Next::Nothing => return words,
            }
        }
    }
    /// Its answers and calls, in short.
    pub fn heard(&mut self, client: &mut Someone) -> Vec<Heard> {
        self.hears(client).into_iter().map(Heard::of).collect()
    }
    /// What the user is asked now, by the engine, and what a yes needs.
    pub fn question(&mut self, window: &mut Someone) -> Option<(AskId, String, deckhand_protocol::authority::AcceptToken)> {
        self.hears(window);
        window.views.views().confirmations.as_ref()?.0.values().find_map(|row| {
            let deckhand_protocol::view::Asked::Confirm(it) = &row.asked else { return None };
            Some((row.ask, it.summary.to_string(), it.token.clone()?))
        })
    }
    /// The answer to a `C`, which is all that it was sent.
    pub fn reply<C: deckhand_protocol::command::CommandArgs>(&mut self, client: &mut Someone) -> C::Reply {
        match &mut self.hears(client)[..] {
            [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. })] => answer.clone().read::<C>().unwrap(),
            other => panic!("{other:?}"),
        }
    }
    /// The only thing it was sent, which is an answer.
    pub fn answer(&mut self, client: &mut Someone) -> Heard {
        let mut said = self.hears(client);
        assert_eq!(said.len(), 1, "{said:?}");
        Heard::of(said.pop().unwrap())
    }
}

/// An answer, in short.
#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Done,
    Refused(ErrorCode),
    Pending,
    Asks(AskId, String, Option<deckhand_protocol::authority::AcceptToken>),
    Finished(Box<Heard>),
    Called(Count),
    /// The link has ended, and this is why.
    Ended(ErrorCode),
}
impl Heard {
    pub fn of(message: CoreMessage) -> Self {
        let of = |answer: Final| match answer {
            Final::Ok(_) => Self::Done,
            Final::Refused(refused) => Self::Refused(refused.refusal.code()),
        };
        match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => of(answer),
            CoreMessage::Result(ResultMessage { result: Said::Pending(_), .. }) => Self::Pending,
            CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(it), .. }) => Self::Asks(it.ask, it.summary.as_str().into(), it.token),
            CoreMessage::Finished(Finished { answer, .. }) => Self::Finished(Box::new(of(answer))),
            CoreMessage::Call(call) => Self::Called(call.call),
            CoreMessage::Refused(refused) => Self::Ended(refused.refusal.code()),
            other => panic!("not an answer: {other:?}"),
        }
    }
}
pub fn finished(how: Heard) -> Heard {
    Heard::Finished(Box::new(how))
}

pub fn done() -> Final {
    Final::ok::<deckhand_protocol::command::desk::ConfirmCancel>(&deckhand_protocol::command::desk::Done {})
}
pub fn a_browser() -> (Peer, Kind) {
    (Peer::Browser { device: "dev_a1".parse().unwrap() }, Kind::Browser(BrowserHello { key: Secret::new("k") }))
}
pub fn a_machine() -> (Peer, Kind) {
    the_machine(MachineId([7; 8]))
}
pub fn the_machine(machine: MachineId) -> (Peer, Kind) {
    (Peer::Machine { machine }, Kind::Machine(MachineHello { machine, name: Line::new("attic").unwrap() }))
}

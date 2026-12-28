//! One turn at a time: who asks, whether they may, what the user has to agree to, the change, the store, the views, the
//! answer. Nothing here waits.

pub mod above;
pub mod command;
pub mod cx;
pub mod ends;
mod events;
mod gate;
pub mod inbox;
pub mod io;
mod life;
pub mod links;
pub mod on;
pub mod outbox;
mod requests;
pub mod tokens;

#[cfg(test)]
mod proofs;
#[cfg(any(test, feature = "testing"))]
pub mod testing;

use std::{
    any::Any,
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
    time::Duration,
};

use deckhand_holder_wire::{
    Moment,
    frame::{Broken as Unframed, Frame},
    message::{Code, Fault, ToCore},
};
use deckhand_protocol::{
    bridge,
    caller::Caller,
    error::{ErrorCode, Refusal},
    frame::Channel,
    hello::Refused,
    id::{AskId, ClientId, Id, Kind, MachineId, RequestId, Seq, StoreEpoch},
    limits::FRAME_BYTES_MAX,
    message::{
        Answer as ClientsAnswer, Call, ClientMessage, CoreMessage, EventsSubscribe, Final, Finally, Finished, Happened, NeedsConfirmation, Pending, Pong, Request, ResultMessage, Said, Tick, Waits,
        read_client, read_passed_on, write,
    },
    number::{Count, Serial},
    text::{Line, Sha256},
    version::{PROTOCOL, WindowFloor},
    view::{AskedToConfirm, ViewName, ViewRev},
};
use serde::{Deserialize, Serialize};

pub use command::{Handle, Outcome, Warning};
pub use cx::{Cx, GivenUp, Step, Unasked, UnitNo};
pub use io::{Event, Io, LinkId, Now};
pub use on::On;
pub use requests::{in_status, is_secret as reply_is_secret, questions, tokens_match};

/// An ordinary call that a worker completed. No arguments or answers enter usage accounting.
pub struct PluginCommand(pub deckhand_protocol::command::CommandName);
impl crate::model::IsNews for PluginCommand {}

use crate::{
    limits::{self, CLIENT_WAIT, REST, UNITS_PER_TURN_MAX, WRITE_AGAIN},
    model::{
        Domain, Domains, Model, Part,
        place::{Place, Words},
        rows::{Change, state},
    },
    views::{self, See, Shown, To},
};
use command::Told;
use cx::{AnyStep, Begun, Came, Decided, ForClient, ForHolder, Turn};
use ends::Ending;
use events::{About, Events};
use gate::{May, Whose};
use io::{Effect, Found, FromHolder, Lasts, Mark, OnChannel, Peer, Pool, Sent};
use life::{At, Goes, Leaves, Life, Living};
use links::{Client, Clients, Link, News};
use requests::{Asked, End, Known, LetGo, Question, Record, begin_run, half_done};
use tokens::Token;

state! {
    /// What the engine itself knows.
    pub struct Own {
        store: Kept<(), Store> = "store",
        /// The last id of each kind. One is never given to two things.
        ids: Kept<String, u64> = "ids",
        /// Every request that did something, until its client has the answer.
        requests: Kept<RequestId, Record> = "requests",
        /// By the run of a client.
        let_go: Kept<u64, LetGo> = "let_go",
        /// By their hash.
        tokens: Kept<Sha256, Token> = "tokens",
        /// Those that the user copied, for no program: by their hash, and only here.
        copied: Live<Sha256, ()>,
        /// The folders that somebody elsewhere can name, each by what stands for it: 32 digits of 0-9 a-f.
        folders: Kept<String, Place> = "folders",
        asks: Live<AskId, Question>,
        links: Live<LinkId, Link>,
        /// The newest window that these sessions were used in.
        window_floor: Kept<(), WindowFloor> = "window_floor",
        /// The program that was the window last.
        window_is: Live<(), io::ProcessId>,
        setup: Live<(), Setup>,
        /// Why the last change didn't reach the disk.
        not_saved: Live<(), Words>,
        ticked: Live<(), Moment>,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Store {
    epoch: StoreEpoch,
    /// Counts the starts of the core.
    run: Serial,
    machine: MachineId,
}

/// The time that a session holder gets to end a program that it was told to let go of, before anybody else does. It hangs a terminal up,
/// and kills what is there 5 s later.
pub const HOLDER_NEEDS: Duration = Duration::from_secs(10);

/// What the core is told of itself and its machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    /// The home folder as it is, and as the system says it if that is a link to it.
    pub home: Place,
    /// Deckhand's own folder. What this version writes there is in `v2/`.
    pub data: Place,
    pub home_said: Option<Place>,
    pub name: Line,
    pub os: Line,
    pub arch: Line,
    pub version: Option<Line>,
    /// The folder that it was installed in, `<version>-<hash>`. Each program that it starts says so (`Launch::label`): that
    /// version isn't removed as long as one of them runs.
    pub installed: Option<Line>,
    /// Bundled integrations root for bare/dev builds (beside the binary or app Resources).
    pub integrations: Option<Place>,
    /// The version that was chosen last and didn't work here, for which this one serves again.
    pub failed_version: Option<Line>,
    /// This one is on trial. What runs is kept until it has worked, whatever the user has set: it can crash.
    pub is_tried: bool,
    /// Another one is about to take over, and the same counts until then: nobody knows what the holder still hears of this one.
    pub gives_way: bool,
    /// Where this user's programs put what is thrown away (`TMPDIR`), as it is said and as it is.
    pub temporary: Vec<Place>,
    /// Where its programs reach it: `core.sock`.
    pub socket: Place,
    /// A name for this start of the machine: no program outlives that.
    pub boot: String,
    pub managed: bool,
    pub runs_without_login: bool,
    /// The hash of the token that this run's window was given.
    pub window: Sha256,
    /// Views of more bytes come beside their message. `FRAME_BYTES_MAX`: only a test has less, to get there with little.
    pub large_view: usize,
    /// [`HOLDER_NEEDS`]. Only a test has less.
    pub holder_needs: Duration,
    pub began_with: io::BeganWith,
}

/// The core can't go on: something that did a part of what it should broke off. The next one starts from the last commit.
#[derive(Debug)]
pub struct Broken;

/// Somebody at a link, who tells something, and whose run of a client it is.
#[derive(Debug, Clone, PartialEq)]
struct By {
    caller: Caller,
    token: Option<Sha256>,
}

/// What was done in one go, and what is to leave now that it is stored.
struct Unit {
    turn: Turn,
    told: Result<Told, Refusal>,
    /// See `Model::has_lasting_change`.
    lasting: bool,
    /// Why nothing of it was done, if it could have been.
    not_stored: Option<Refusal>,
}
/// What becomes of a unit that can't be stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum IfNotStored {
    /// It wasn't done: somebody wanted it, and is told.
    Undone,
    /// It has happened, whatever the disk says. The next commit has it.
    Owed,
}

/// Everything that Deckhand knows, and what it does with whatever happens.
pub struct Core {
    model: Model,
    io: Box<dyn Io>,
    life: Life,
    clients: Clients,
    shown: BTreeMap<LinkId, Shown>,
    /// The highest view revision of all links that have none any more. Every other counts on from it, so nobody is given one a
    /// second time in this run of the core, whether anything is still known of them or not.
    last_rev: Count,
    events: Events,
    last_channel: Cell<u32>,
    /// The last one that was done.
    unit: UnitNo,
    /// Said to the holder, and the store doesn't have what led to it. It goes with the commit that has.
    held: Vec<ForHolder>,
    /// Tokens whose programs have ended, though nobody has said so. They are taken back at the end of the turn.
    ended: Vec<Sha256>,
    /// Callers whose client runs are permanently revoked and must be forgotten immediately.
    forgotten: Vec<Caller>,
    /// Observational news of job-agent commands to deliver once the command's unit has settled.
    job_commands: Vec<links::News>,
    /// The drive doesn't have all commits yet.
    unsynced: bool,
    /// Until then nothing is begun that nobody asked for, nor written again.
    not_before: Moment,
    /// Since when nobody has needed it.
    rests: Option<Moment>,
    ending: Option<Ending>,
    /// Each part has started, so jobs can: by now the world knows what to guard from them.
    has_started: bool,
}

type Ran = Result<(), Broken>;

impl Core {
    /// Reads the store. An error: it can't be read, and nothing was changed. It never counts as empty.
    pub fn start(io: Box<dyn Io>, setup: Setup, domains: &'static Domains) -> Result<Self, String> {
        let (mut core, may_lack) = Self::open(io, setup, domains)?;
        core.first_units(may_lack).map_err(|Broken| "a part of Deckhand can't start from what is in its store")?;
        core.restore_clients();
        core.look_whether_it_rests();
        Ok(core)
    }

    fn restore_clients(&mut self) {
        // Whoever asked before can come back to hear what became of it. If that is too much, the first go: those of which nobody
        // can tell anyway, and then as they were sent. (In which order they were answered, the store doesn't know.)
        let until = self.io.now().mono.after(CLIENT_WAIT);
        let mut before: Vec<_> = self.model.engine.requests.iter().collect();
        before.sort_by_key(|(_, record)| !record.nobody_can_tell());
        for (id, record) in before {
            self.clients.0.entry(id.client).or_insert_with(|| Client::from_before(record.by.clone(), id.epoch, until)).keep_from_before(*id);
        }
        self.forget_too_many().and_then(|()| self.let_go_of_too_many()).expect("its rows are its own");
    }

    /// Opens a store without starting domains, watchers or workers: for an offline import that drives domain entry points through [`Core::try_unit`].
    pub fn offline(io: Box<dyn Io>, setup: Setup, domains: &'static Domains) -> Result<Self, String> {
        let (mut core, may_lack) = Self::open(io, setup, domains)?;
        core.news(None, |cx| begin_run(cx, may_lack)).map_err(|Broken| "the store could not be opened")?;
        (core.life, core.events) = (Life::of(core.io.random()), Events::of(core.run()));
        core.restore_clients();
        Ok(core)
    }

    /// Read-only view of the store's committed state.
    pub fn model(&self) -> &Model {
        &self.model
    }

    fn open(mut io: Box<dyn Io>, setup: Setup, domains: &'static Domains) -> Result<(Self, bool), String> {
        let Found { rows, revision, may_lack, marked } = io.load()?;
        let mut model = Model::new(domains);
        for row in rows {
            let mut is_read = true;
            model.each_table_mut(&mut |table| {
                if table.kept() == Some(&row.table) {
                    is_read = table.load(&row.key, &row.row);
                }
            });
            if !is_read {
                io.note(&format!("the store has a row of {} that this Deckhand can't read, and leaves it: {}", row.table, row.key));
            }
        }
        if model.engine.store.unread().next().is_some() {
            return Err("a newer Deckhand has used this store".into());
        }
        if model.engine.ids.has_unread() {
            let which: Vec<_> = model.engine.ids.unread().collect();
            return Err(format!("this Deckhand can't read how far a newer one has counted {}, and would give a number twice", which.join(" and ")));
        }
        let may_lack = may_lack || marked.knows_of_more(model.engine.store.get(&()).map(|store| Mark { epoch: store.epoch, revision }));
        assert!(setup.large_view <= FRAME_BYTES_MAX as usize, "a message is one frame");
        model.engine.setup.insert((), setup);
        model.settle();
        let core = Self {
            model,
            io,
            life: Life::default(),
            clients: Clients::default(),
            shown: BTreeMap::new(),
            last_rev: Count::default(),
            events: Events::of(0.into()),
            last_channel: Cell::new(0),
            unit: UnitNo::default(),
            held: vec![],
            ended: vec![],
            forgotten: vec![],
            job_commands: vec![],
            // (what the core before this one stored, the drive may lack)
            unsynced: true,
            not_before: Moment(0),
            rests: None,
            ending: None,
            has_started: false,
        };
        Ok((core, may_lack))
    }

    fn first_units(&mut self, may_lack: bool) -> Ran {
        self.news(None, |cx| begin_run(cx, may_lack))?;
        (self.life, self.events) = (Life::of(self.io.random()), Events::of(self.run()));
        for part in self.model.domains().parts {
            self.news(None, part.start)?;
        }
        self.has_started = true;
        Pool::ALL.into_iter().for_each(|pool| self.start_jobs(pool));
        self.go_on_with_all()
    }

    /// Everything that follows from one event, and nothing else.
    pub fn turn(&mut self, event: Event) -> Ran {
        // (what breaks after a commit can't be taken back)
        catch_unwind(AssertUnwindSafe(|| {
            self.take(event)?;
            self.go_on_with_all()?;
            self.look_whether_it_rests();
            Ok(())
        }))
        .unwrap_or(Err(Broken))
    }
    /// What follows from what was done. If that is too much for one turn, the next one goes on with it.
    fn go_on_with_all(&mut self) -> Ran {
        let mut units = 0;
        loop {
            while units < UNITS_PER_TURN_MAX
                && let Some(goes) = self.life.next()
            {
                units += 1;
                match goes {
                    Goes::Command(id) => self.does(id)?,
                    Goes::Step { of, step, came, did, never_left } => self.go_on(of, &*step, came, did, never_left)?,
                }
            }
            if self.life.is_over() {
                return Ok(());
            }
            if !self.end_questions()? && !self.end_tokens()? && !self.forget_callers()? && !self.tell_job_commands()? && !self.let_apps_in()? {
                return self.let_go_of_too_many();
            }
        }
    }
    fn take(&mut self, event: Event) -> Ran {
        // Once it is stored that this core ends, it begins nothing any more. Whoever asks for something hears nothing, and asks the
        // next one. What has happened counts still, and is told to whoever waits for it: until its last turn is over (`Core::end`). From then
        // on it only hears of its jobs, and `Life` has none go on but those for the end.
        let is_too_late = matches!(event, Event::Opened { .. } | Event::Said { .. } | Event::OnDisk(_) | Event::Deadline);
        if self.ending.is_some() && is_too_late || self.life.is_over() && !matches!(event, Event::Done { .. }) {
            return Ok(());
        }
        match event {
            Event::Opened { link, peer } => self.opened(link, peer),
            Event::Said { link, bytes } => self.said(link, &bytes),
            Event::OnChannel { link, channel, said } => self.said_on(link, channel, said),
            Event::Flows { link } => self.news(None, |cx| (cx.model.above().terminals.flows)(cx, link)),
            Event::Closed { link, by_them } => self.closed(link, by_them),
            Event::Room { link } => {
                // (a call can have taken its view with it meanwhile)
                if self.shown.get(&link).is_some_and(Shown::waits) {
                    self.show_all(link);
                }
                Ok(())
            }
            Event::Done { slot, made } => {
                self.life.ended(slot, made.map(|made| made as Box<dyn Any>));
                self.start_jobs(slot.pool);
                Ok(())
            }
            Event::Holder(said) => self.holder_said(said),
            Event::OnDisk(place) => self.news(None, |cx| (cx.model.above().folders.on_disk)(cx, &place)),
            Event::Deadline => self.deadline(),
        }
    }
    /// What the holder says has happened, whatever the disk says.
    fn holder_said(&mut self, said: FromHolder) -> Ran {
        if matches!(said, FromHolder::Attached(_) | FromHolder::Gone) {
            // (it was for the link before)
            self.held.clear();
        }
        let terminals = &self.model.above().terminals;
        let frame = match said {
            FromHolder::Attached(it) => return self.news(None, |cx| (terminals.attached)(cx, it)),
            FromHolder::Room => return self.news(None, terminals.holder_has_room),
            FromHolder::Gone => return self.news(None, terminals.holder_gone),
            FromHolder::FromAnotherBuild { pid, sessions } => return self.news(None, |cx| (terminals.holder_from_another_build)(cx, pid, sessions)),
            FromHolder::RecoverFailed => return self.news(None, terminals.holder_recover_failed),
            FromHolder::Said(frame) => frame,
        };
        let read = Frame::parse(&frame, false).map_err(|Unframed| Fault(Code::Message, "not a frame")).and_then(|frame| ToCore::read(&frame));
        match read {
            Ok(said) => self.news(None, |cx| (terminals.holder_said)(cx, said)),
            // (it costs that frame, and nothing else)
            Err(Fault(_, why)) => {
                self.io.note(&format!("the session holder said something that can't be read: {why}"));
                Ok(())
            }
        }
    }

    /// A line for the core's log, from whoever has it live.
    pub fn note(&mut self, line: &str) {
        self.io.note(line);
    }

    // ---- time
    /// When something is due. `Event::Deadline` comes then. Nothing is any more once this core ends.
    pub fn next_deadline(&self) -> Option<Moment> {
        if self.ending.is_some() {
            return None;
        }
        let now = self.io.now();
        if self.life.has_line() {
            return Some(now.mono);
        }
        let by_itself = self.model.next(now).map(|at| at.max(self.not_before));
        let owed = self.is_owed_something().then_some(self.not_before);
        let rested = self.rests.map(|since| since.after(REST));
        let clients = self.clients.0.values().filter_map(|client| client.until);
        self.life.deadline().into_iter().chain(by_itself).chain(owed).chain(rested).chain(clients).chain((self.model.above().terminals.work_at)(&self.model)).min()
    }
    fn deadline(&mut self) -> Ran {
        let now = self.io.now();
        for wait in self.life.late(now.mono) {
            self.stop(wait, Refusal::new(ErrorCode::Timeout, "Nobody answered in time."));
        }
        let gone = self.clients.0.iter().filter(|(_, client)| client.until.is_some_and(|until| until <= now.mono)).map(|(client, _)| *client);
        // (all in one unit: one commit. If they are too many, the next turn goes on at once.)
        self.forget(gone.take(UNITS_PER_TURN_MAX).collect())?;
        if self.has_rested() {
            self.ending = Some(Ending::Rest);
            return Ok(());
        }
        // A part of it, and then whatever else has happened. (It changes nothing that is stored, so a full disk is no reason to
        // wait.)
        if (self.model.above().terminals.work_at)(&self.model).is_some_and(|at| at <= now.mono) {
            self.news(None, self.model.above().terminals.goes_on)?;
        }
        if now.mono < self.not_before {
            return Ok(());
        }
        let lasts = if self.held.iter().any(|word| word.effect == Effect::Acts) { Lasts::PowerCut } else { Lasts::Crash };
        if self.is_owed_something() && self.pay(lasts).is_err() {
            return Ok(());
        }
        // Each in a unit of its own: what goes wrong in one costs the others nothing.
        static OWN: Part = Part::of::<Own>();
        for Part { next, due, .. } in std::iter::once(&OWN).chain(self.model.domains().parts) {
            if next(&self.model, now).is_some_and(|at| at <= now.mono) {
                self.unit(None, |cx| {
                    due(cx);
                    Ok(Told::Later)
                })?;
                if next(&self.model, now).is_some_and(|at| at <= now.mono) {
                    self.not_before = now.mono.after(WRITE_AGAIN);
                }
            }
        }
        Ok(())
    }
    fn stop(&mut self, wait: u64, why: Refusal) {
        let now = self.io.now().mono;
        self.life.stop(wait, why, now, &mut *self.io);
    }

    // ---- messages
    fn said(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let Some(it) = self.model.engine.links.get(&link).filter(|link| !link.has_ended()) else { return Ok(()) };
        let Some(caller) = it.caller.clone() else { return if it.waits() { self.app_goes_on(link, bytes) } else { self.hello(link, bytes) } };
        let of = By { caller: caller.clone(), token: it.token };
        if let Caller::App { tab } = caller {
            return self.news(Some(&of), |cx| (cx.model.above().apps.app_said)(cx, link, tab, bytes));
        }
        let read = if matches!(it.peer, Peer::Machine { .. }) { read_passed_on(bytes) } else { read_client(bytes) };
        match read {
            Ok(message) => self.heard(link, of, message),
            Err(bad) => {
                self.io.note(&format!("a message of {caller:?} can't be read: {}", bad.refusal.code()));
                match bad.waits {
                    Waits::Request(id) if self.client_of(link) == Some(id.client) => {
                        self.ends_at_once(id, &caller, bad.refusal.into());
                        Ok(())
                    }
                    Waits::Request(_) | Waits::Somebody => self.end_link(link, Refusal::new(ErrorCode::BadMessage, bad.refusal.message())),
                    Waits::Nobody => Ok(()),
                }
            }
        }
    }

    /// Only a client of the user's can have a terminal, and only that is about one.
    fn said_on(&mut self, link: LinkId, channel: Channel, said: OnChannel) -> Ran {
        let Some(it) = self.model.engine.links.get(&link) else { return Ok(()) };
        let Some(caller) = it.caller.clone().filter(Caller::is_user) else { return Ok(()) };
        let of = By { caller, token: it.token };
        self.news(Some(&of), |cx| (cx.model.above().terminals.said_on)(cx, link, channel, said))
    }

    fn heard(&mut self, link: LinkId, of: By, message: ClientMessage) -> Ran {
        use ClientMessage as M;
        let caller = of.caller.clone();
        match message {
            M::Command(Request { id, command }) => {
                if self.client_of(link) != Some(id.client) {
                    return self.end_link(link, not_this_run());
                }
                self.command(Asked::new(&self.model, id, caller, of.token, command, self.unit))
            }
            M::Visitor(it) => {
                let mut result = Ok(());
                self.news(None, |cx| result = (cx.model.above().machines.visitor)(cx, &caller, it))?;
                match result {
                    Ok(()) => Ok(()),
                    Err(why) => self.end_link(link, why),
                }
            }
            M::PluginCommand(it) => {
                if self.client_of(link) != Some(it.id.client) {
                    return self.end_link(link, not_this_run());
                }
                match (self.model.above().machines.plugin_command)(&self.model, &caller, &it) {
                    Ok(plugin) => self.command(Asked::new(&self.model, it.id, plugin, None, it.call.into(), self.unit)),
                    Err(refusal) => {
                        self.ends_at_once(it.id, &caller, refusal.into());
                        Ok(())
                    }
                }
            }
            M::AgentCommand(it) => {
                if self.client_of(link) != Some(it.id.client) {
                    return self.end_link(link, not_this_run());
                }
                let mut agent = Err(Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing."));
                self.news(None, |cx| agent = (cx.model.above().machines.agent_command)(cx, &caller, &it))?;
                match agent {
                    Ok(agent) => self.command(Asked::new(&self.model, it.id, agent, None, it.command, self.unit)),
                    Err(refusal) => {
                        self.ends_at_once(it.id, &caller, refusal.into());
                        Ok(())
                    }
                }
            }
            M::Answer(ClientsAnswer { call, answer }) => {
                self.life.answered(link, call, answer);
                Ok(())
            }
            M::Received(it) => {
                let client = self.client_of(link);
                let gone = client.and_then(|client| self.clients.0.get_mut(&client)).map_or(vec![], |client| client.drop_until(it.serial));
                self.let_go(&gone)
            }
            M::Ping(ping) => {
                self.send(link, CoreMessage::Pong(Pong { n: ping.n }));
                Ok(())
            }
            M::ViewSubscribe(it) => {
                let (views, chat_agents) = views::select(&it.views);
                self.watch(link, views, chat_agents)
            }
            M::ViewUnsubscribe(_) => self.watch(link, vec![], None),
            M::EventsSubscribe(it) => self.listen(link, Some(it)),
            M::EventsUnsubscribe(_) => self.listen(link, None),
            // What a client tells and gets no answer to. It is a hint, never a permission.
            M::Panes(it) if caller.is_user() => self.news(Some(&of), |cx| (cx.model.above().terminals.panes)(cx, link, it)),
            M::Facts(it) if caller.is_user() => self.news(Some(&of), |cx| (cx.model.above().keeping.facts)(cx, link, it)),
            M::TerminalAttach(it) if caller.is_user() => self.news(Some(&of), |cx| (cx.model.above().terminals.attach)(cx, link, it)),
            M::TerminalDetach(it) if caller.is_user() => self.news(Some(&of), |cx| (cx.model.above().terminals.detach)(cx, link, it)),
            M::NewsSeen(it) if let Caller::Agent { agent, .. } = caller => self.news(Some(&of), |cx| (cx.model.above().agents.news_seen)(cx, agent, link, it)),
            M::TabReport(it) if caller == (Caller::UserHere {}) => self.news(None, |cx| (cx.model.above().apps.report)(cx, it.what)),
            M::AppStarts(it) if caller == (Caller::UserHere {}) => self.news(None, |cx| (cx.model.above().apps.starts)(cx, it)),
            M::AppLine(it) if caller == (Caller::UserHere {}) => self.news(None, |cx| (cx.model.above().apps.to_app)(cx, it)),
            M::AppStarts(_) => self.end_link(link, Refusal::new(ErrorCode::BadMessage, "Only the window of this machine starts an app.")),
            // (whoever attaches waits for a terminal, and gets none)
            M::TerminalAttach(_) => self.end_link(link, Refusal::new(ErrorCode::BadMessage, "Only a client of the user's can show a terminal.")),
            M::Panes(_) | M::Facts(_) | M::TerminalDetach(_) | M::NewsSeen(_) | M::TabReport(_) | M::AppLine(_) => {
                self.io.note(&format!("{caller:?} said something that isn't for them to say"));
                Ok(())
            }
        }
    }
    fn listen(&mut self, link: LinkId, to: Option<EventsSubscribe>) -> Ran {
        let since = to.as_ref().and_then(|to| to.since);
        self.news(None, |cx| cx.model.engine.links.change(&link).expect("it said this").events = to)?;
        if let (Some(since), Some(it)) = (since, self.model.engine.links.get(&link)) {
            let (missed, events) = self.events.since(since);
            let hears = events::hears(&self.model, it);
            let events = events.filter(move |kept| hears(kept)).map(|kept| CoreMessage::Event(kept.event.clone()));
            let messages: Vec<_> = missed.map(CoreMessage::Missed).into_iter().chain(events).collect();
            messages.into_iter().for_each(|message| self.send(link, message));
        }
        Ok(())
    }

    // ---- commands
    fn command(&mut self, asked: Asked) -> Ran {
        let id = asked.id;
        match self.known(&asked) {
            Known::Not => {
                self.life.let_in(asked);
                self.does(id)
            }
            Known::Waits => Ok(()),
            Known::Over(answer) => {
                self.ends_at_once(id, &asked.caller, answer);
                Ok(())
            }
        }
    }
    /// The answer to a message of which nothing is done. If it names a request that still runs, there is none: whoever waits
    /// for that would take it for its own.
    fn ends_at_once(&mut self, id: RequestId, caller: &Caller, answer: Final) {
        if self.life.get(id).is_some() {
            return self.io.note(&format!("{caller:?} sent something else as {id}, which still runs"));
        }
        self.say(id, caller, |_| Said::Final(Finally { answer }));
    }
    /// The command of a request, or of its part, from its beginning.
    fn does(&mut self, id: RequestId) -> Ran {
        self.unit(Some(id), |cx| match cx.wanted().and_then(|()| cx.may(true)).map_err(|why| cx.because(why))? {
            May::Run => Whose::of(&cx.asked.expect("a request").command, cx.model.domains().commands)?.it().run(cx),
            May::Propose => {
                cx.turn.proposed = true;
                Whose::of(&cx.asked.expect("a request").command, cx.model.domains().commands)?.it().propose(cx)
            }
            May::Ask(seen, words) => cx.ask(seen, words).map_err(|why| cx.because(why)),
        })
    }
    /// The step after a wait. Who may what, and what it is about, is looked at again. `did`: what it waited for did something. `never_left`:
    /// it is sure that it didn't.
    fn go_on(&mut self, of: Option<RequestId>, step: &dyn AnyStep, came: Came, did: bool, never_left: bool) -> Ran {
        // (else its step would take it that nothing was done)
        let said = |why: Refusal| if did { half_done(&why) } else { why };
        let go_on = |core: &mut Self, came: Came, never_left: bool| {
            core.attempt(of, None, IfNotStored::Undone, |cx| {
                cx.never_left = never_left;
                // (if it didn't come, that is the better reason)
                if cx.asked.is_some()
                    && let Err(refusal) = cx.still(!did)
                {
                    return Err(came.err().unwrap_or_else(|| cx.because(said(refusal))));
                }
                step.go_on(cx, came)
            })
        };
        // A lookup may have lost its last authorized waiter while the worker ran. Never discard
        // the result of a write or action: its step must reconcile what happened.
        let came = if !did && !never_left && of.is_none() { came.and_then(|value| self.waiter(step.is_for(), true).map(|()| value)) } else { came };
        let mut unit = go_on(self, came, never_left)?;
        if let Some(why) = unit.not_stored.take() {
            unit = go_on(self, Err(said(why)), false)?;
        }
        if let Some(why) = unit.not_stored.take() {
            unit = self.attempt(of, None, IfNotStored::Undone, |_| Err(said(why)))?;
        }
        let refused = unit.told.as_ref().err().cloned();
        let why = of.and_then(|id| self.life.request(id).cancelled).unwrap_or(GivenUp::Refused);
        self.leave(unit, of);
        refused.map_or(Ok(()), |said| self.news(None, |cx| step.given_up(cx, why, &said)))
    }
    /// Shared work needs at least one waiter that still wants and may have it.
    fn waiter(&mut self, for_end: Option<on::EndOf>, may_look: bool) -> Result<(), Refusal> {
        if let Some(what) = for_end {
            // (one of them is enough. A request is asked as if it left by itself)
            let mut may = Err(not_wanted());
            for (wait, of) in self.life.waits_for_end(&what) {
                may = may.or_else(|_| {
                    self.look(of, |cx| {
                        if cx.asked.is_some() {
                            cx.wanted().and_then(|()| cx.still(may_look))
                        } else if cx.life.wait(wait).step.still(cx) {
                            Ok(())
                        } else {
                            Err(not_wanted())
                        }
                    })
                });
            }
            may?;
        }
        Ok(())
    }
    /// The one door. No job starts and nobody is called but through here, and all is asked just then: so much can have changed
    /// while something waited for its place. May whoever wants it still have it? Is there time? And if it does more than look:
    /// does the store have all that led to it, and the drive, if it must not be done twice?
    fn may_leave(&mut self, id: u64) -> Result<(), Refusal> {
        let wait = self.life.wait(id);
        let (of, effect) = (wait.of, wait.effect);
        assert!(of.is_none_or(|id| self.life.request(id).cancelled.is_none()), "what nobody wants any more has left its line");
        if wait.is_late(self.io.now().mono) {
            return Err(Refusal::new(ErrorCode::Timeout, "It got no place in time."));
        }
        self.look(of, |cx| match cx.asked {
            Some(_) => cx.still(effect == Effect::Looks),
            None if cx.life.wait(id).step.still(cx) => Ok(()),
            None => Err(not_wanted()),
        })?;
        self.waiter(self.life.wait(id).step.is_for(), effect == Effect::Looks)?;
        match effect {
            Effect::Looks => return Ok(()),
            Effect::Acts if self.unsynced || self.model.owes() => self.pay(Lasts::PowerCut)?,
            // (nothing is stored after the end: that was tried in the last turn)
            Effect::Writes if self.model.owes() && !self.life.is_over() => self.pay(Lasts::Crash)?,
            Effect::Writes | Effect::Acts => {}
        }
        self.life.acts(id);
        self.io.leaves(effect, of);
        Ok(())
    }
    /// Gives free places to the jobs that wait for one.
    fn start_jobs(&mut self, pool: Pool) {
        while self.has_started
            && let Some(wait) = self.life.next_job(pool)
        {
            match self.may_leave(wait) {
                Ok(()) => self.life.start(pool, wait, self.io.now().mono, &mut *self.io),
                Err(why) => self.life.refused(wait, why),
            }
        }
    }
    /// Ends the questions about what is gone, and of whoever lost their rights. Whether there were any.
    fn end_questions(&mut self) -> Result<bool, Broken> {
        let all: Vec<_> = self.model.engine.asks.iter().map(|(ask, question)| (*ask, question.asked.id)).collect();
        let gone: Vec<_> = all.into_iter().filter_map(|(ask, id)| Some((ask, self.look(Some(id), |cx| cx.may(false)).err()?))).collect();
        if gone.is_empty() {
            return Ok(false);
        }
        for (ask, why) in &gone {
            self.life.because(self.model.engine.asks.get(ask).map(|question| question.asked.id), why);
        }
        self.news(None, |cx| gone.into_iter().for_each(|(ask, why)| cx.turn_down(ask, why)))?;
        Ok(true)
    }

    /// Whether there were any.
    fn end_tokens(&mut self) -> Result<bool, Broken> {
        let ended = std::mem::take(&mut self.ended);
        let is_there = |token: &Sha256| self.model.engine.tokens.get(token).is_some();
        if !ended.iter().any(is_there) {
            return Ok(false);
        }
        self.news(None, |cx| ended.iter().for_each(|token| tokens::take_back(cx, token)))?;
        Ok(true)
    }
    /// Delivers observational news of job-agent commands. Whether there were any.
    fn tell_job_commands(&mut self) -> Result<bool, Broken> {
        let notes = std::mem::take(&mut self.job_commands);
        if notes.is_empty() {
            return Ok(false);
        }
        self.news(None, |cx| notes.into_iter().for_each(|news| cx.tell(news)))?;
        Ok(true)
    }

    // ---- a unit
    /// Runs one unit for an edge or host action (not a wire request). If the store commit fails, all changes are undone
    /// and `Ok(Err(why))` is returned so the caller never observes an uncommitted result (such as newly issued credentials).
    pub fn try_unit<T>(&mut self, run: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal>) -> Result<Result<T, Refusal>, Broken> {
        let mut came = None;
        let unit = self.attempt(None, None, IfNotStored::Undone, |cx| {
            let it = run(cx);
            let told = it.as_ref().map(|_| Told::Later).map_err(Refusal::clone);
            came = Some(it);
            told
        })?;
        let result = match &unit.not_stored {
            Some(why) => Err(why.clone()),
            None => came.unwrap_or_else(|| Err(unit.told.as_ref().err().cloned().expect("mistake refused"))),
        };
        self.leave(unit, None);
        self.go_on_with_all()?;
        self.look_whether_it_rests();
        Ok(result)
    }
    /// What somebody wants, or what is due. All of it is done, stored and shown, or none of it.
    fn unit(&mut self, of: Option<RequestId>, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Ran {
        let unit = self.attempt(of, None, IfNotStored::Undone, run)?;
        self.leave(unit, of);
        Ok(())
    }
    /// What has happened, and what somebody tells: `by`, if it isn't the core. A full disk doesn't make it undone.
    fn news(&mut self, by: Option<&By>, run: impl FnOnce(&mut Cx<'_>)) -> Ran {
        let unit = self.attempt(None, by, IfNotStored::Owed, |cx| {
            run(cx);
            Ok(Told::Later)
        })?;
        self.leave(unit, None);
        Ok(())
    }
    /// Runs something with all that a handler has. An error: a mistake in it.
    fn with<T>(&mut self, of: Option<RequestId>, by: Option<&By>, turn: &mut Turn, run: impl FnOnce(&mut Cx<'_>) -> T) -> std::thread::Result<T> {
        let asked = of.map(|id| &self.life.request(id).task().asked);
        let caller = asked.map(|asked| &asked.caller).or(by.map(|by| &by.caller)).unwrap_or(&Caller::Core {});
        let token = asked.map_or(by.and_then(|by| by.token), |asked| asked.token);
        let now = self.io.now();
        let mut cx =
            Cx { model: &mut self.model, caller, token, asked, granted: false, never_left: false, now, unit: self.unit, turn, io: &mut *self.io, life: &self.life, last_channel: &self.last_channel };
        let ran = catch_unwind(AssertUnwindSafe(|| run(&mut cx)));
        self.ended.append(&mut turn.dead);
        ran
    }
    fn mistake(&mut self, of: Option<RequestId>) -> Refusal {
        let what = of.map_or("work that nobody asked for".into(), |id| self.life.request(id).task().asked.command.name().to_string());
        self.io.note(&format!("a mistake in {what}: nothing was done"));
        Refusal::new(ErrorCode::Internal, "Deckhand made a mistake there, and left it undone.")
    }
    /// Looks at something, and changes nothing.
    fn look<T>(&mut self, of: Option<RequestId>, look: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let mut turn = Turn::default();
        let looked = self.with(of, None, &mut turn, look);
        assert!(!self.model.is_touched() && !turn.did(), "whoever only looks changes nothing");
        looked.unwrap_or_else(|_| Err(self.mistake(of)))
    }
    /// Runs it and stores what it did. Nothing of it has left yet.
    fn attempt(&mut self, of: Option<RequestId>, by: Option<&By>, if_not: IfNotStored, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Result<Unit, Broken> {
        let mut turn = Turn { has_happened: if_not == IfNotStored::Owed, ..Turn::default() };
        self.unit.0 += 1;
        let ran = self.with(of, by, &mut turn, |cx| {
            let told = run(cx);
            // Deferring a policy question permits only a read-only job, never an answer or any other effect.
            if cx.turn.preflight
                && told.is_ok()
                && (cx.model.is_touched()
                    || !cx.turn.news.is_empty()
                    || cx.turn.did_besides_waiting()
                    || !matches!(cx.turn.waiting.as_ref().map(|wait| &wait.what), Some(on::What::Job { effect: Effect::Looks, .. })))
            {
                return Err(Refusal::new(ErrorCode::Interrupted, "This needs confirmation before work can begin."));
            }
            if matches!(told, Ok(Told::Reply(Final::Ok(_))))
                && matches!(cx.caller, Caller::Plugin { .. })
                && let Some(asked) = cx.asked
            {
                cx.tell(PluginCommand(asked.command.name()));
            }
            while let Some(news) = cx.turn.news.pop_front() {
                cx.model.domains().parts.iter().for_each(|part| (part.hear)(cx, &news));
            }
            assert!(!matches!(told, Ok(Told::Reply(_))) || cx.turn.waiting.is_none(), "it answers, and waits for something: `return cx.wait(…)`");
            told
        });
        let did = self.model.is_touched() || turn.did();
        let mut told = match ran {
            Ok(told) => told,
            Err(_) if did => return Err(Broken),
            Err(_) => Err(turn.why.insert(self.mistake(of)).clone()),
        };
        assert!(if_not == IfNotStored::Owed || self.model.can_undo(), "only what has happened changes a `Loose` table: this can still be refused, or not be stored");
        if let Err(refusal) = told {
            let why = std::mem::take(&mut turn).why;
            self.model.undo();
            told = Err(self.life.as_told(of, refusal, why));
        }
        let mut lasting = self.model.has_lasting_change();
        self.write_down(of, &told, &turn, did, lasting);
        // What ends counts whatever the disk says: it was refused, somebody said no, or nobody wants it any more.
        let ends = told.is_err() || turn.decided.iter().any(|it| matches!(it, Decided::Over(..) | Decided::Cancelled(..)));
        // An emergency stop takes effect even with a full disk. Never extend this to a resume, a wait or a single approval.
        use deckhand_protocol::command::{Command, automation::PluginRunEnd};
        let emergency = matches!(told, Ok(Told::Reply(_)))
            && of.is_some_and(|id| match &*self.life.request(id).task().asked.command {
                Command::PluginPauseAll(stop) => stop.paused,
                Command::PluginDisable(_) => true,
                Command::PluginReport(report) => matches!(report.ended, PluginRunEnd::Failed(_)),
                _ => false,
            });
        let not_stored = self.store(turn.effect(), if ends || emergency { IfNotStored::Owed } else { if_not }).err();
        if let Some(why) = &not_stored {
            (turn, lasting) = (Turn::default(), false);
            self.life.because(of, why);
            told = Err(why.clone());
        }
        Ok(Unit { turn, told, lasting, not_stored })
    }

    /// Stores what was changed, before anything that does as much leaves. An error: it is undone.
    fn store(&mut self, effect: Effect, if_not: IfNotStored) -> Result<(), Refusal> {
        let (mut changes, mut can) = (vec![], Ok(()));
        self.model.each_open(&mut |table| {
            if can.is_ok() {
                can = table.changes(&mut changes);
            }
        });
        if let Err(refusal) = can {
            // (nothing ever stores this, so it can't be owed)
            self.model.undo();
            self.model.settle();
            return Err(refusal);
        }
        let lasts = if effect == Effect::Acts { Lasts::PowerCut } else { Lasts::Crash };
        if changes.is_empty() && !(lasts == Lasts::PowerCut && (self.unsynced || self.model.owes())) {
            self.model.settle();
            return Ok(());
        }
        self.commit(changes, lasts, if_not).or_else(|why| if if_not == IfNotStored::Owed { Ok(()) } else { Err(why) })
    }
    /// All that is owed, and a sync if it has to last.
    fn pay(&mut self, lasts: Lasts) -> Result<(), Refusal> {
        let paid = self.commit(vec![], lasts, IfNotStored::Owed);
        self.show();
        paid
    }
    /// These changes, and all that is owed.
    fn commit(&mut self, changes: Vec<Change>, lasts: Lasts, if_not: IfNotStored) -> Result<(), Refusal> {
        let mut all = self.model.owed();
        all.extend(changes);
        let stored = self.io.commit(&all, lasts);
        match &stored {
            Ok(revision) => {
                self.unsynced = lasts == Lasts::Crash;
                self.model.paid();
                self.model.engine.not_saved.remove_each(|_, _| true);
                self.io.stored(Mark { epoch: self.model.engine.epoch(), revision: *revision });
                std::mem::take(&mut self.held).into_iter().for_each(|word| self.tell_holder(word, None));
            }
            Err(why) => {
                self.not_before = self.io.now().mono.after(WRITE_AGAIN);
                match if_not {
                    IfNotStored::Undone => self.model.undo(),
                    IfNotStored::Owed => self.model.owe(),
                }
                self.model.engine.not_saved.insert((), Words::new(why.message()));
            }
        }
        self.model.settle();
        stored.map(drop)
    }
    /// The unit is stored. Now everybody is told: the views first, then what was asked of others, then the answer.
    fn leave(&mut self, unit: Unit, of: Option<RequestId>) {
        let Unit { turn, told, lasting, .. } = unit;
        // (what it waits for counts when it leaves: `may_leave`. What is begun beside it is nobody's by then, so it counts now: `Cx::begin`)
        if let Some(all) = turn.guards {
            self.io.guards(all);
        }
        let acts = turn.to_holder.iter().any(|word| word.effect > Effect::Looks) || turn.begun.iter().any(|begun| begun.what.effect() > Effect::Looks);
        if let Some(id) = of.filter(|_| lasting || acts || turn.is_noticed) {
            self.life.did(id);
        }
        self.show();
        for (link, what) in turn.to_clients {
            match what {
                ForClient::Message(message) => self.send(link, *message),
                ForClient::App(line) => {
                    if self.model.engine.links.get(&link).is_some_and(|it| matches!(it.caller, Some(Caller::App { .. }))) {
                        self.send_bytes(link, line.as_str().as_bytes().to_vec());
                    }
                }
                // (whoever may nothing any more is shown nothing. A link that is over doesn't take it, and is told why already)
                ForClient::Frame(frame) => _ = self.model.engine.links.get(&link).is_some_and(|it| it.caller.is_some()).then(|| self.io.frame(link, frame)),
            }
        }
        self.publish(turn.events, of);
        if let Some(id) = of.filter(|_| turn.proposed) {
            self.life.proposed(id);
        }
        self.begin(turn.waiting, turn.begun, of);
        for (link, why) in turn.ended {
            self.cut(link, why);
        }
        self.forgotten.extend(turn.forgotten);
        if let Some(id) = of {
            match told {
                Ok(Told::Reply(answer)) => self.over(id, answer),
                Err(refusal) => self.over(id, refusal.into()),
                Ok(Told::Asks(ask)) => {
                    self.life.asks(id, ask);
                    self.not_yet(id);
                }
                Ok(Told::Later) => {
                    if let Caller::Agent { agent, role: deckhand_protocol::caller::AgentRole::Job } = self.life.request(id).task().asked.caller {
                        let command = self.life.request(id).task().asked.command.name();
                        self.job_commands.push(links::News::JobCommand { agent, command, refusal: None, reply: None });
                    }
                    self.not_yet(id);
                }
            }
        }
        self.ending = self.ending.or(turn.ends);
        turn.to_holder.into_iter().for_each(|word| self.tell_holder(word, of));
        for action in turn.holder_controls {
            if !self.io.control_holder(action) {
                let _ = self.news(None, self.model.above().terminals.holder_recover_failed);
            }
        }
        if let Some(folders) = turn.watches {
            self.io.watches(&folders);
        }
        turn.streams.into_iter().for_each(|stream| self.stream(stream));
        turn.decided.into_iter().for_each(|it| self.decided(it));
    }
    /// What does more than look waits until the store has all that led to it. What comes later for the same child waits behind it.
    fn tell_holder(&mut self, word: ForHolder, of: Option<RequestId>) {
        let is_stored = match word.effect {
            Effect::Looks => true,
            Effect::Writes => !self.model.owes(),
            Effect::Acts => !self.model.owes() && !self.unsynced,
        };
        if !is_stored || self.held.iter().any(|before| before.child == word.child) {
            return self.held.push(word);
        }
        if word.effect > Effect::Looks {
            self.io.leaves(word.effect, of);
        }
        self.io.tell_holder(word.frame);
    }
    /// What a unit decided about others counts now.
    fn decided(&mut self, it: Decided) {
        match it {
            Decided::Agreed(id, seen) => self.life.agreed(id, seen),
            Decided::Cancelled(id, why) => self.life.cancel(id, why, self.io.now().mono, &mut *self.io),
            Decided::Over(id, answer) | Decided::Answered(id, answer) => self.over(id, answer),
            Decided::Came(wait, came) => self.life.came(wait, came),
            Decided::Ended(wait, why) => self.life.end_with(wait, why, self.io.now().mono, &mut *self.io),
        }
    }
    /// A request has its end, or its part has: that is stored, or owed. Now it is said.
    fn over(&mut self, id: RequestId, answer: Final) {
        let asked = self.life.request(id).task().asked.clone();
        if let Caller::Agent { agent, role: deckhand_protocol::caller::AgentRole::Job } = asked.caller {
            let (refusal, reply) = match &answer {
                Final::Ok(with) => (None, Some(with.reply.clone())),
                Final::Refused(err) => (Some((err.refusal.code(), err.refusal.message().to_owned())), None),
            };
            self.job_commands.push(links::News::JobCommand { agent, command: asked.command.name(), refusal, reply });
        }
        if events::is_told(asked.command.name()) {
            self.publish(vec![events::of_command(&asked, &answer)], Some(id));
        }
        if let Some(request) = self.life.over(id, &answer) {
            self.answer(&request, answer);
        }
    }
    /// It gets one `result`, and `finished` when it is over. (A question that comes later is among those that the user sees.)
    fn not_yet(&mut self, id: RequestId) {
        if !self.life.has_result_now(id) {
            return;
        }
        let request = self.life.request(id);
        let (at, caller) = (request.at, request.whole.asked.caller.clone());
        self.say(id, &caller, |see| match at {
            At::Asks(ask) => {
                let AskedToConfirm { summary, may_cancel, token, detail, .. } = see.model.engine.asks.get(&ask).expect("it is asked").told(see);
                Said::NeedsConfirmation(NeedsConfirmation { ask, summary, may_cancel, token, detail })
            }
            At::Next | At::Waits(_) => Said::Pending(Pending {}),
        });
    }
    /// Registers everything before anything leaves, so that no answer finds nobody waiting. `begun` is nobody's.
    fn begin(&mut self, waiting: Option<Begun>, begun: Vec<Begun>, of: Option<RequestId>) {
        let now = self.io.now().mono;
        let all = waiting.into_iter().map(|it| (it, of)).chain(begun.into_iter().map(|it| (it, None)));
        let all: Vec<_> = all.map(|(it, of)| self.life.register(&self.model, it, of, now)).collect();
        for (wait, leaves) in all {
            match leaves {
                Leaves::Call(link, what) => match self.may_leave(wait) {
                    Ok(()) => self.call(link, Call { call: Count::new(wait).expect("counted"), what: *what }),
                    Err(why) => self.life.refused(wait, why),
                },
                Leaves::Job(pool) => self.start_jobs(pool),
                Leaves::Nothing => {}
            }
        }
    }

    // ---- telling
    fn stream(&mut self, (to, channel, bytes): (Option<LinkId>, Channel, Arc<[u8]>)) {
        if let Some(link) = to
            && self.io.stream(link, channel, bytes) == Sent::No
        {
            self.cut(link, reads_nothing());
        }
    }
    fn see(&self, link: LinkId) -> Option<See<'_>> {
        See::over(&self.model, self.model.engine.links.get(&link)?)
    }
    /// To whoever is there. If they may nothing any more, they aren't told anything either.
    fn send(&mut self, link: LinkId, message: CoreMessage) {
        let Some(see) = self.see(link) else { return };
        let message = see.message(message);
        self.send_bytes(link, write(&message));
    }
    /// The core asks somebody for something: about what is so now, whatever they were shown last.
    fn call(&mut self, link: LinkId, call: Call) {
        let message = write(&CoreMessage::Call(call));
        // (whoever may nothing any more is shown nothing either: this is the last word to them)
        let ends = self.model.engine.links.get(&link).is_none_or(|link| link.caller.is_none());
        if !ends && self.shown.get(&link).is_some_and(Shown::waits) {
            self.show_all(link);
        }
        let sent = if ends { self.io.send(link, message) } else { self.io.call(link, message) };
        if sent == Sent::No {
            self.cut(link, reads_nothing());
        }
    }
    /// A link that has no room for this doesn't read what it is sent. Its client can come back.
    fn send_bytes(&mut self, link: LinkId, message: Vec<u8>) {
        if self.io.send(link, message) == Sent::No {
            self.cut(link, reads_nothing());
        }
    }
    /// The one place where a link ends from this side: it never does without a word.
    fn cut(&mut self, link: LinkId, why: Refusal) {
        self.hide(link);
        let app = self.model.engine.links.get(&link).and_then(|it| it.app.as_ref());
        let last = app.map_or_else(|| write(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal: why.clone() })), |app| bridge::refused(&app.id, &why));
        self.io.end_link(link, last);
    }
    fn answer(&mut self, request: &Living, answer: Final) {
        let Asked { id, caller, command, .. } = &request.whole.asked;
        let (id, instead) = (*id, requests::instead_of(command.name(), &answer));
        let message = |serial, needs, answer| {
            if request.told { CoreMessage::Finished(Finished { id, serial, needs, answer }) } else { CoreMessage::Result(ResultMessage { id, serial, needs, result: Said::Final(Finally { answer }) }) }
        };
        self.numbered(id, caller, |serial, needs| (message(serial, needs, answer), instead.map(|instead| message(serial, needs, instead))));
    }
    fn say(&mut self, id: RequestId, caller: &Caller, result: impl FnOnce(&See<'_>) -> Said) {
        let result = result(&See { model: &self.model, who: caller, client: Some(ClientId(id.client)) });
        self.numbered(id, caller, |serial, needs| (CoreMessage::Result(ResultMessage { id, serial, needs, result }), None));
    }
    /// Sends an answer, and keeps it, or what is said instead of it, until the client says that it has it. `needs`: the view that shows
    /// what it speaks of. While a client has no views, that is the next one it gets.
    fn numbered(&mut self, id: RequestId, caller: &Caller, message: impl FnOnce(Count, ViewRev) -> (CoreMessage, Option<CoreMessage>)) {
        let link = self.model.engine.link_of(id.client);
        let shown = link.and_then(|link| self.shown.get(&link)).map(Shown::rev);
        let run = self.run();
        let Some(client) = self.clients.0.get_mut(&id.client) else { return };
        let needs = ViewRev { epoch: run, rev: shown.unwrap_or_else(|| crate::views::next(self.last_rev)) };
        let (message, instead) = message(client.next(), needs);
        let see = See { model: &self.model, who: caller, client: Some(ClientId(id.client)) };
        let (message, instead) = (write(&see.message(message)), instead.map(|instead| write(&see.message(instead))));
        client.keep(id, instead.as_ref().unwrap_or(&message));
        if let Some(link) = link {
            self.send_bytes(link, message);
        }
    }
    /// `of`: whose request they are of.
    fn publish(&mut self, happened: Vec<(About, Happened)>, of: Option<RequestId>) {
        for (about, what) in happened {
            let (kept, line) = self.events.add(about, of.map(|id| id.client), self.io.now().wall, what);
            self.io.happened(&line);
            let to: Vec<_> = self.model.engine.links().filter(|(_, link)| events::hears(&self.model, link)(&kept)).map(|(id, _)| *id).collect();
            to.into_iter().for_each(|link| self.send(link, CoreMessage::Event(kept.event.clone())));
        }
    }

    // ---- views
    fn watch(&mut self, link: LinkId, views: Vec<ViewName>, chat_agents: Option<BTreeSet<deckhand_protocol::id::AgentId>>) -> Ran {
        let waits = self.hide(link);
        let wants = !views.is_empty();
        if self.model.engine.links.get(&link).is_some_and(|it| it.views != views || it.chat_agents != chat_agents) {
            self.news(None, |cx| {
                let it = cx.model.engine.links.change(&link).expect("it is there");
                (it.views, it.chat_agents) = (views, chat_agents);
                cx.tell(links::News::Shows(link));
            })?;
        }
        if !wants {
            self.io.no_views(link);
            return Ok(());
        }
        self.shown.insert(link, Shown::of(self.last_rev, waits));
        // (while its link has no room, there is a place for the views to come)
        if !waits {
            self.show_all(link);
        }
        Ok(())
    }
    /// A link has no views any more. Whether one was to come once there is room.
    fn hide(&mut self, link: LinkId) -> bool {
        let Some(shown) = self.shown.remove(&link) else { return false };
        self.last_rev = self.last_rev.max(shown.rev());
        shown.waits()
    }
    fn large_view(&self) -> usize {
        self.model.engine.setup.get(&()).expect("a core was set up").large_view
    }
    fn run(&self) -> Serial {
        self.model.engine.store.get(&()).expect("a core has a store").run
    }
    fn show(&mut self) {
        let (run, large) = (self.run(), self.large_view());
        for (link, shown) in &mut self.shown {
            let Some((see, it)) = self.model.engine.links.get(link).and_then(|link| Some((See::over(&self.model, link)?, link))) else { continue };
            shown.moved(&it.views, it.chat_agents.as_ref(), &see, &mut To { link: *link, run, large, io: &mut *self.io, channel: &|| next_channel(&self.last_channel) });
        }
    }
    fn show_all(&mut self, link: LinkId) {
        let (run, large) = (self.run(), self.large_view());
        let Some((see, it)) = self.model.engine.links.get(&link).and_then(|link| Some((See::over(&self.model, link)?, link))) else { return };
        if let Some(shown) = self.shown.get_mut(&link) {
            shown.all(&it.views, it.chat_agents.as_ref(), &see, &mut To { link, run, large, io: &mut *self.io, channel: &|| next_channel(&self.last_channel) });
        }
    }

    /// Every invariant. After every turn of every test and of the simulator.
    pub fn check(&self) {
        assert!(!self.model.is_touched(), "a turn left something behind");
        self.model.check();
        let own = &self.model.engine;
        assert!(own.store.get(&()).is_some() && own.setup.get(&()).is_some(), "a core has its store and its setup");
        self.check_limits();
        self.life.check(own);
        for (id, request) in self.life.requests() {
            assert!(request.cancelled.is_some() || self.clients.0.contains_key(&id.client), "{id} is of a client that nobody knows");
        }
        for (id, _) in own.requests.iter().filter(|(_, record)| record.end != End::Running) {
            assert!(self.clients.0.contains_key(&id.client), "nobody comes for the answer of {id}");
        }
        for (id, shown) in &self.shown {
            let link = own.links.get(id).expect("a view is of a link");
            shown.check(&link.views, link.chat_agents.as_ref(), &self.see(*id).expect("a view is of a link"));
        }
        for (id, link) in own.links.iter() {
            assert!(!link.waits() || link.caller.is_none() && link.until.is_some(), "{} waits for an answer to its hello, and has it", id.0);
            // (one that was cut off, since it reads nothing, says it until its `Closed`)
            assert!(self.shown.contains_key(id) <= !link.views.is_empty(), "{} is shown what its link doesn't say", id.0);
            assert!(link.app.is_some() || !matches!(link.caller, Some(Caller::App { .. })), "{} is an app's, and isn't answered as one", id.0);
        }
        let mut clients = vec![];
        for (_, link) in own.links() {
            assert!(link.client.is_none_or(|client| !clients.contains(&client) && self.clients.0.contains_key(&client)), "a client has two links, or isn't known");
            clients.extend(link.client);
        }
    }
    fn check_limits(&self) {
        let own = &self.model.engine;
        let clients = &self.clients.0;
        assert!(own.links.len() <= limits::LINKS_MAX, "too many links");
        assert!(clients.values().filter(|client| client.until.is_some()).count() <= limits::CLIENTS_AWAY_MAX, "too many clients are away");
        assert!(own.let_go.len() <= limits::CLIENTS_KEPT_MAX + clients.len(), "too many clients are remembered");
        for (client, it) in clients {
            assert!(!it.has_too_many(), "too many answers are kept for a client");
            assert!(self.life.of_client(*client).count() <= limits::PENDING_PER_CLIENT_MAX, "too many requests of a client wait");
            let mut stored = own.requests.iter().filter(|(id, _)| id.client == *client && self.life.get(**id).is_none());
            assert!(stored.all(|(id, _)| it.keeps(*id)), "the store has something that is kept for nobody");
        }
        for (_, question) in own.asks.iter().filter(|(_, question)| !question.asked.caller.is_user()) {
            assert!(own.asks.iter().filter(|(_, other)| other.asked.caller == question.asked.caller).count() <= limits::ASKS_PER_CALLER_MAX, "too many questions of a caller");
        }
        self.events.check();
    }
}

impl Own {
    fn count(&mut self, kind: &str) -> u64 {
        let next = self.last(kind) + 1;
        self.ids.insert(kind.into(), next);
        next
    }
    fn last(&self, kind: &str) -> u64 {
        self.ids.find(&kind.into()).map_or(0, |last| *last.expect("a core that can't read a count doesn't start"))
    }
    /// Whether `Cx::new_id` has given it, or may have.
    pub fn has_given<K: Kind<Local = Seq>>(&self, id: Id<K>) -> bool {
        id.machine.is_none() && (1..=self.last(K::PREFIX)).contains(&id.local.get())
    }
    pub fn setup(&self) -> &Setup {
        self.setup.get(&()).expect("a core was set up")
    }
    pub fn home(&self) -> Option<&Place> {
        self.setup.get(&()).map(|setup| &setup.home)
    }
    pub fn data(&self) -> &Place {
        &self.setup().data
    }
    pub fn boot(&self) -> &str {
        &self.setup().boot
    }
    pub fn holder_needs(&self) -> Duration {
        self.setup().holder_needs
    }
    /// By both its names.
    pub fn homes(&self) -> [Option<&Place>; 2] {
        let setup = self.setup.get(&());
        [setup.map(|setup| &setup.home), setup.and_then(|setup| setup.home_said.as_ref())]
    }
    pub fn temporary(&self) -> &[Place] {
        self.setup.get(&()).map_or(&[], |setup| &setup.temporary)
    }
    /// Why the last change didn't reach the disk, for the view `status`.
    pub fn not_saved(&self) -> Option<&Words> {
        self.not_saved.get(&())
    }
    /// The folder that a handle stands for.
    pub fn root(&self, handle: [u8; 16]) -> Option<&Place> {
        self.folders.get(&hex(&handle))
    }
    /// What somebody elsewhere is given for a place, if it is in a folder that they may be shown.
    pub fn handle(&self, place: &Place) -> Option<String> {
        let ways = self.folders.iter().filter_map(|(handle, folder)| Some((handle, folder.way_to(place)?)));
        let (handle, inside) = ways.min_by_key(|(_, inside)| inside.len())?;
        Some(if inside.is_empty() { format!("@{handle}") } else { format!("@{handle}/{inside}") })
    }
}
/// Each channel is one stream. (After four thousand million of them, the first ones are long closed.)
fn next_channel(last: &Cell<u32>) -> Channel {
    let next = Channel::new(last.get().wrapping_add(1)).unwrap_or(Channel::MIN);
    last.set(next.get());
    next
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

impl Domain for Own {
    /// (A client that only can come back isn't there.)
    fn keeps_awake(model: &Model, _: Now) -> bool {
        model.engine.links().next().is_some()
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        let its = &model.engine;
        let hellos = its.links.iter().filter_map(|(_, link)| link.until);
        let tick = its.has_listeners().then(|| its.ticked.get(&()).map_or(Moment(0), |last| last.after(TICK)));
        hellos.chain(tick).min()
    }
    fn due(cx: &mut Cx<'_>) {
        let now = cx.now().mono;
        let silent: Vec<_> = cx.model.engine.links.iter().filter(|(_, link)| link.until.is_some_and(|until| until <= now)).map(|(id, _)| *id).collect();
        for link in silent {
            let app = cx.model.engine.links.get(&link).is_some_and(Link::waits);
            let why = if app { "Deckhand's window didn't say in time where this app draws." } else { "Nobody said hello in time." };
            cx.end_link(link, Refusal::new(ErrorCode::Timeout, why));
        }
        let ticked = cx.model.engine.ticked.get(&()).copied();
        if cx.model.engine.has_listeners() && ticked.is_none_or(|last| last.after(TICK) <= now) {
            cx.model.engine.ticked.insert((), now);
            if ticked.is_some() {
                cx.happened(Happened::Tick(Tick {}));
            }
        }
    }
}
fn not_wanted() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "It isn't wanted any more.")
}
fn not_this_run() -> Refusal {
    Refusal::new(ErrorCode::BadMessage, "The hello of this link named no run of a client, or another one than the id of this request does.")
}
fn reads_nothing() -> Refusal {
    Refusal::new(ErrorCode::QueueFull, "This client didn't read what it was sent.")
}
/// As in v1: plugins count on it.
const TICK: std::time::Duration = std::time::Duration::from_secs(30);

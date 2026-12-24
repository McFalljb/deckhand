//! One turn at a time: who asks, whether they may, what the user has to agree to, the change, the store, the views, the
//! answer. Nothing here waits.

pub mod command;
pub mod cx;
mod events;
mod gate;
pub mod inbox;
pub mod io;
pub mod links;
pub mod on;
pub mod outbox;
mod requests;
pub mod tokens;
mod waits;

#[cfg(test)]
mod proofs;
#[cfg(test)]
pub(crate) mod testing;

use std::{
    any::Any,
    cell::Cell,
    collections::{BTreeMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
    sync::Arc,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::Command,
    error::{ErrorCode, Refusal},
    frame::Channel,
    id::{AskId, MachineId, RequestId, StoreEpoch},
    message::{
        Answer as ClientsAnswer, Call, ClientMessage, CoreMessage, EventsSubscribe, Final, Finally, Finished, Happened, NeedsConfirmation, Pending, Pong, Request, ResultMessage, Said, Tick,
        read_client, read_passed_on, write,
    },
    number::{Count, Serial},
    text::{Line, Sha256},
    view::{Selector, ViewRev},
};
use serde::{Deserialize, Serialize};

pub use command::{Handle, Outcome, Warning};
pub use cx::{Cx, Step, Unasked, UnitNo};
pub use io::{Event, Io, LinkId, Now};
pub use on::On;
pub(crate) use requests::{in_status, questions};

use crate::{
    activity,
    limits::{self, CLIENT_WAIT, UNITS_PER_TURN_MAX, WRITE_AGAIN},
    machines,
    model::{
        Domain, Model,
        place::{Place, Words},
        rows::{Change, state},
    },
    tabhost,
    tables::{self, handlers},
    terminal,
    views::{See, Shown, To},
};
use command::{AnyCommand, Told};
use cx::{Begun, Came, Ready, Turn};
use events::{About, Events};
use gate::Whose;
use io::{Effect, Found, Lasts, Mark, Peer, Pool, Sent};
use links::{Client, Clients, Link};
use requests::{Asked, End, Known, LetGo, Question, Record, TheUser, begin_run};
use tokens::Token;
use waits::{Leaves, Waits};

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
        /// The folders that somebody elsewhere can name, each by what stands for it: 32 digits of 0-9 a-f.
        folders: Kept<String, Place> = "folders",
        asks: Live<AskId, Question>,
        links: Live<LinkId, Link>,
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

/// What the core is told of itself and its machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    pub home: Place,
    pub name: Line,
    pub os: Line,
    pub arch: Line,
    pub version: Option<Line>,
    pub managed: bool,
    pub runs_without_login: bool,
    /// The hash of the token that this run's window was given.
    pub window: Sha256,
}

/// The core can't go on: something that did a part of what it should broke off. The next one starts from the last commit.
#[derive(Debug)]
pub struct Broken;

/// Somebody at a link, who tells something.
struct By {
    caller: Caller,
    token: Option<Sha256>,
}

/// What was done in one go, and what is to leave now that it is stored.
struct Unit {
    turn: Turn,
    told: Result<Told, Refusal>,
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
    handlers: Handlers,
    waits: Waits,
    /// What goes on next, each in a unit of its own.
    ready: VecDeque<Ready>,
    clients: Clients,
    shown: BTreeMap<LinkId, Shown>,
    events: Events,
    last_channel: Cell<u32>,
    /// The last one that was done.
    unit: UnitNo,
    /// The drive doesn't have all commits yet.
    unsynced: bool,
    /// Until then nothing is begun that nobody asked for, nor written again.
    not_before: Moment,
}

type Ran = Result<(), Broken>;
type Handlers = fn(&Command) -> &dyn AnyCommand;

impl Core {
    /// Reads the store. An error: it can't be read, and nothing was changed. It never counts as empty.
    pub fn start(mut io: Box<dyn Io>, setup: Setup) -> Result<Self, String> {
        let Found { rows, may_lack } = io.load()?;
        let mut model = Model::default();
        for row in rows {
            let table = model.tables_mut().into_iter().find(|table| table.kept() == Some(&row.table));
            let read = table.is_none_or(|table| table.load(&row.key, &row.row));
            if !read {
                io.note(&format!("the store has a row of {} that this Deckhand can't read, and leaves it: {}", row.table, row.key));
            }
        }
        if model.engine.store.unread().next().is_some() {
            return Err("a newer Deckhand has used this store".into());
        }
        model.engine.setup.insert((), setup);
        model.settle();
        let mut core = Self {
            model,
            io,
            handlers,
            waits: Waits::default(),
            ready: VecDeque::new(),
            clients: Clients::default(),
            shown: BTreeMap::new(),
            events: Events::of(0.into()),
            last_channel: Cell::new(0),
            unit: UnitNo::default(),
            // (what the core before this one stored, the drive may lack)
            unsynced: true,
            not_before: Moment(0),
        };
        core.first_units(may_lack).map_err(|Broken| "a part of Deckhand can't start from what is in its store")?;
        // Whoever asked before can come back to hear what became of it.
        let until = core.io.now().mono.after(CLIENT_WAIT);
        for (id, record) in core.model.engine.requests.iter() {
            core.clients.0.entry(id.client).or_insert_with(|| Client::from_before(record.by.clone(), id.epoch, until));
        }
        core.forget_too_many().expect("its rows are its own");
        Ok(core)
    }

    fn first_units(&mut self, may_lack: bool) -> Ran {
        self.news(None, |cx| begin_run(cx, may_lack))?;
        self.events = Events::of(self.run());
        for start in tables::STARTS {
            self.news(None, start)?;
        }
        self.go_on_with_all()
    }

    /// Everything that follows from one event, and nothing else.
    pub fn turn(&mut self, event: Event) -> Ran {
        // (what breaks after a commit can't be taken back)
        catch_unwind(AssertUnwindSafe(|| {
            self.take(event)?;
            self.go_on_with_all()
        }))
        .unwrap_or(Err(Broken))
    }
    /// What follows from what was done. If that is too much for one turn, the next one goes on with it.
    fn go_on_with_all(&mut self) -> Ran {
        let mut units = 0;
        loop {
            while units < UNITS_PER_TURN_MAX
                && let Some(ready) = self.ready.pop_front()
            {
                units += 1;
                self.go_on_with(ready)?;
            }
            if !self.end_questions()? {
                return self.let_go_of_too_many();
            }
        }
    }
    fn go_on_with(&mut self, ready: Ready) -> Ran {
        match ready {
            Ready::Step(wait, came) => self.go_on(wait, came),
            Ready::Command(asked) => self.command(asked),
            Ready::Refuse(asked, why) => {
                if let Some(whole) = asked.part_of {
                    self.waits.turned_down(whole);
                }
                self.unit(Some(Asked { user: Some(TheUser::Refused), ..asked }), |_| Err(why))
            }
            Ready::Cancel(wait) => {
                self.waits.cancel(wait);
                self.stop(wait, Refusal::new(ErrorCode::Cancelled, "It was cancelled."));
                Ok(())
            }
        }
    }

    fn take(&mut self, event: Event) -> Ran {
        match event {
            Event::Opened { link, peer } => self.opened(link, peer),
            Event::Said { link, bytes } => self.said(link, &bytes),
            Event::Closed { link, by_them } => self.closed(link, by_them),
            Event::Room { link } => {
                // (a call can have taken its view with it meanwhile)
                if self.shown.get(&link).is_some_and(Shown::waits) {
                    self.show_all(link);
                }
                Ok(())
            }
            Event::Done { slot, made } => {
                self.ready.extend(self.waits.ended(slot, made.map(|made| made as Box<dyn Any>)));
                self.start_jobs(slot.pool);
                Ok(())
            }
            Event::Deadline => self.deadline(),
        }
    }

    // ---- time
    /// When something is due. `Event::Deadline` comes then.
    pub fn next_deadline(&self) -> Option<Moment> {
        let now = self.io.now();
        if !self.ready.is_empty() {
            return Some(now.mono);
        }
        let by_itself = self.model.next(now).map(|at| at.max(self.not_before));
        let owed = self.model.owes().then_some(self.not_before);
        let clients = self.clients.0.values().filter_map(|client| client.until);
        self.waits.next().into_iter().chain(by_itself).chain(owed).chain(clients).min()
    }
    fn deadline(&mut self) -> Ran {
        let now = self.io.now();
        for wait in self.waits.late(now.mono) {
            self.stop(wait, Refusal::new(ErrorCode::Timeout, "Nobody answered in time."));
        }
        let gone: Vec<_> = self.clients.0.iter().filter(|(_, client)| client.until.is_some_and(|until| until <= now.mono)).map(|(client, _)| *client).collect();
        for client in gone {
            self.forget(client)?;
        }
        if now.mono < self.not_before {
            return Ok(());
        }
        if self.model.owes() && !self.pay() {
            return Ok(());
        }
        // Each in a unit of its own: what goes wrong in one costs the others nothing.
        for (next, due) in tables::DUES {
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
        self.ready.extend(self.waits.stop(wait, why, now, &mut *self.io));
    }

    // ---- messages
    fn said(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let Some(it) = self.model.engine.links.get(&link) else { return Ok(()) };
        let Some(caller) = it.caller.clone() else { return self.hello(link, bytes) };
        let of = By { caller: caller.clone(), token: it.token };
        if let Caller::App { tab } = caller {
            return self.news(Some(&of), |cx| tabhost::app_said(cx, tab, bytes));
        }
        let read = if matches!(it.peer, Peer::Machine { .. }) { read_passed_on(bytes) } else { read_client(bytes) };
        match read {
            Ok(message) => self.heard(link, of, message),
            Err(bad) => {
                self.io.note(&format!("a message of {caller:?} can't be read: {}", bad.refusal.code()));
                if let Some(id) = bad.request.filter(|id| self.knows_client(link, &caller, *id)) {
                    self.say(id, &caller, |_| Said::Final(Finally { answer: bad.refusal.into() }));
                }
                Ok(())
            }
        }
    }

    fn heard(&mut self, link: LinkId, of: By, message: ClientMessage) -> Ran {
        use ClientMessage as M;
        let caller = of.caller.clone();
        match message {
            M::Command(Request { id, command }) => {
                if !self.knows_client(link, &caller, id) {
                    self.io.note(&format!("a request of {caller:?} has the id of another client"));
                    return Ok(());
                }
                self.command(Asked::new(&self.model, id, caller, of.token, command, self.unit))
            }
            M::AgentCommand(it) => {
                if !self.knows_client(link, &caller, it.id) {
                    return Ok(());
                }
                let mut agent = Err(Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing."));
                self.news(None, |cx| agent = machines::agent_command(cx, &caller, &it))?;
                match agent {
                    Ok(agent) => self.command(Asked::new(&self.model, it.id, agent, None, it.command, self.unit)),
                    Err(refusal) => {
                        self.say(it.id, &caller, |_| Said::Final(Finally { answer: refusal.into() }));
                        Ok(())
                    }
                }
            }
            M::Answer(ClientsAnswer { call, answer }) => {
                self.ready.extend(self.waits.answered(link, call, answer));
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
                self.watch(link, &it.views);
                Ok(())
            }
            M::ViewUnsubscribe(_) => {
                self.watch(link, &[]);
                Ok(())
            }
            M::EventsSubscribe(it) => self.listen(link, Some(it)),
            M::EventsUnsubscribe(_) => self.listen(link, None),
            // What a client tells and gets no answer to. It is a hint, never a permission.
            M::Panes(it) if caller.is_user() => self.news(Some(&of), |cx| terminal::panes(cx, link, it)),
            M::Facts(it) if caller.is_user() => self.news(Some(&of), |cx| terminal::facts(cx, link, it)),
            M::TerminalAttach(it) if caller.is_user() => self.news(Some(&of), |cx| terminal::attach(cx, link, it)),
            M::TerminalDetach(it) if caller.is_user() => self.news(Some(&of), |cx| terminal::detach(cx, link, it)),
            M::NewsSeen(it) if matches!(caller, Caller::Agent { .. }) => self.news(Some(&of), |cx| activity::news_seen(cx, it)),
            M::TabReport(it) if caller == (Caller::UserHere {}) => self.news(None, |cx| tabhost::report(cx, it.what)),
            M::Panes(_) | M::Facts(_) | M::TerminalAttach(_) | M::TerminalDetach(_) | M::NewsSeen(_) | M::TabReport(_) => {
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
            let events = events.filter(|kept| kept.is_for(&self.model, it)).map(|kept| CoreMessage::Event(kept.event.clone()));
            let messages: Vec<_> = missed.map(CoreMessage::Missed).into_iter().chain(events).collect();
            messages.into_iter().for_each(|message| self.send(link, message));
        }
        Ok(())
    }

    // ---- commands
    fn command(&mut self, asked: Asked) -> Ran {
        // (one that waited for the user's yes is on nobody's list for the moment)
        if asked.user.is_none() && asked.part_of.is_none() {
            match self.known(&asked) {
                Known::Not => {}
                Known::Waits => return Ok(()),
                Known::Over(answer) => {
                    self.say(asked.id, &asked.caller, |_| Said::Final(Finally { answer }));
                    return Ok(());
                }
            }
        }
        self.unit(Some(asked), |cx| match cx.may()? {
            None => Whose::of(&cx.asked.expect("a request").command, cx.handlers)?.it().run(cx),
            Some((seen, words)) => cx.ask(seen, words),
        })
    }
    /// The step after a wait. Who may what, and what it is about, is looked at again.
    fn go_on(&mut self, wait: u64, came: Came) -> Ran {
        let Some(waiting) = self.waits.take(wait) else { return Ok(()) };
        let (asked, step) = (waiting.asked, waiting.step);
        let go_on = |core: &mut Self, came: Came| {
            core.attempt(asked.as_ref(), None, IfNotStored::Undone, |cx| {
                // (if it didn't come, that is the better reason)
                if cx.asked.is_some()
                    && let Err(refusal) = cx.still()
                {
                    return Err(came.err().unwrap_or(refusal));
                }
                step.go_on(cx, came)
            })
        };
        let mut unit = go_on(self, came)?;
        if let Some(why) = unit.not_stored.take() {
            unit = go_on(self, Err(why))?;
        }
        self.leave(unit, asked);
        Ok(())
    }
    /// Gives free places to the jobs that have waited for one. So much can have changed meanwhile that each is looked at
    /// again: if it may not be done any more, or nobody wants it, it isn't started.
    fn start_jobs(&mut self, pool: Pool) {
        while let Some(wait) = self.waits.next_job(pool) {
            let asked = self.waits.asked(wait).cloned();
            let wanted = self.look(asked.as_ref(), |cx| match cx.asked {
                Some(_) => cx.still(),
                None if cx.waits.step(wait).still(cx) => Ok(()),
                None => Err(Refusal::new(ErrorCode::Cancelled, "It isn't wanted any more.")),
            });
            match wanted {
                Ok(()) => self.waits.start(pool, self.io.now().mono, &mut *self.io),
                Err(why) => self.ready.push_back(self.waits.never(wait, why)),
            }
        }
    }
    /// Ends the questions about what is gone, and of whoever lost their rights. Whether there were any.
    fn end_questions(&mut self) -> Result<bool, Broken> {
        let all: Vec<_> = self.model.engine.asks.iter().map(|(ask, question)| (*ask, question.asked.clone())).collect();
        let gone: Vec<_> = all.into_iter().filter_map(|(ask, asked)| Some((ask, self.look(Some(&asked), |cx| cx.may()).err()?, asked))).collect();
        if gone.is_empty() {
            return Ok(false);
        }
        self.news(None, |cx| {
            for (ask, why, asked) in gone {
                cx.model.engine.asks.remove(&ask);
                cx.turn.ready.push(Ready::Refuse(asked, why));
            }
        })?;
        Ok(true)
    }

    // ---- a unit
    /// What somebody wants, or what is due. All of it is done, stored and shown, or none of it.
    fn unit(&mut self, asked: Option<Asked>, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Ran {
        let unit = self.attempt(asked.as_ref(), None, IfNotStored::Undone, run)?;
        self.leave(unit, asked);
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
    fn with<T>(&mut self, asked: Option<&Asked>, by: Option<&By>, turn: &mut Turn, run: impl FnOnce(&mut Cx<'_>) -> T) -> std::thread::Result<T> {
        let caller = asked.map(|asked| &asked.caller).or(by.map(|by| &by.caller)).unwrap_or(&Caller::Core {});
        let token = asked.map_or(by.and_then(|by| by.token), |asked| asked.token);
        let now = self.io.now();
        let mut cx = Cx {
            model: &mut self.model,
            caller,
            token,
            asked,
            granted: false,
            now,
            unit: self.unit,
            turn,
            io: &mut *self.io,
            waits: &self.waits,
            handlers: self.handlers,
            last_channel: &self.last_channel,
        };
        catch_unwind(AssertUnwindSafe(|| run(&mut cx)))
    }
    fn mistake(&mut self, asked: Option<&Asked>) -> Refusal {
        let what = asked.map_or("work that nobody asked for".into(), |asked| asked.command.name().to_string());
        self.io.note(&format!("a mistake in {what}: nothing was done"));
        Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing.")
    }
    /// Looks at something, and changes nothing.
    fn look<T>(&mut self, asked: Option<&Asked>, look: impl FnOnce(&mut Cx<'_>) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let mut turn = Turn::default();
        let looked = self.with(asked, None, &mut turn, look);
        assert!(!self.model.is_touched() && !turn.did(), "whoever only looks changes nothing");
        looked.unwrap_or_else(|_| Err(self.mistake(asked)))
    }
    /// Runs it and stores what it did. Nothing of it has left yet.
    fn attempt(&mut self, asked: Option<&Asked>, by: Option<&By>, if_not: IfNotStored, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Result<Unit, Broken> {
        let mut turn = Turn::default();
        self.unit.0 += 1;
        let ran = self.with(asked, by, &mut turn, |cx| {
            let told = run(cx);
            while let Some(news) = cx.turn.news.pop_front() {
                tables::hear(cx, &news);
            }
            assert!(!matches!(told, Ok(Told::Reply(_))) || cx.turn.waiting.is_none(), "it answers, and waits for something: `return cx.wait(…)`");
            told
        });
        let did = self.model.is_touched() || turn.did();
        let mut told = match ran {
            Ok(told) => told,
            Err(_) if did => return Err(Broken),
            Err(_) => Err(self.mistake(asked)),
        };
        assert!(if_not == IfNotStored::Owed || self.model.can_undo(), "only what has happened changes a `Loose` table: this can still be refused, or not be stored");
        if told.is_err() {
            turn = Turn::default();
            self.model.undo();
        }
        let record = asked.and_then(|asked| self.record(asked, &told, &turn, did));
        let not_stored = self.store(record, turn.effect(), if_not).err();
        if let Some(why) = &not_stored
            && if_not == IfNotStored::Undone
        {
            turn = Turn::default();
            told = Err(why.clone());
        }
        Ok(Unit { turn, told, not_stored })
    }

    /// Stores what was changed, before anything that does as much leaves.
    fn store(&mut self, record: Option<(RequestId, Record)>, effect: Effect, if_not: IfNotStored) -> Result<(), Refusal> {
        if let Some((id, record)) = record {
            let own = &mut self.model.engine;
            own.requests.insert(id, record);
            if !self.clients.0.contains_key(&id.client) {
                // (nobody comes for the answer any more)
                own.let_go(&[id]);
            }
        }
        let mut changes = vec![];
        if let Err(refusal) = self.model.tables().iter().try_for_each(|table| table.changes(&mut changes)) {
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
        let stored = self.commit(changes, lasts);
        if let Err(why) = &stored {
            match if_not {
                IfNotStored::Undone => self.model.undo(),
                IfNotStored::Owed => self.model.owe(),
            }
            self.model.engine.not_saved.insert((), Words::new(why.message()));
        }
        self.model.settle();
        stored
    }
    /// Whether what was owed is stored now.
    fn pay(&mut self) -> bool {
        let paid = self.commit(vec![], Lasts::Crash).is_ok();
        self.model.settle();
        self.show();
        paid
    }
    /// These changes, and all that is owed.
    fn commit(&mut self, changes: Vec<Change>, lasts: Lasts) -> Result<(), Refusal> {
        let mut all = self.model.owed();
        all.extend(changes);
        match self.io.commit(&all, lasts) {
            Ok(revision) => {
                self.unsynced = lasts == Lasts::Crash;
                self.model.paid();
                self.model.engine.not_saved.remove_each(|_, _| true);
                self.io.stored(Mark { epoch: self.model.engine.epoch(), revision });
                Ok(())
            }
            Err(why) => {
                self.not_before = self.io.now().mono.after(WRITE_AGAIN);
                Err(why)
            }
        }
    }
    /// The unit is stored. Now everybody is told: the views first, then what was asked of others, then the answer.
    fn leave(&mut self, unit: Unit, asked: Option<Asked>) {
        let Unit { turn, told, not_stored } = unit;
        if let (Some(asked), Some(why)) = (&asked, &not_stored)
            && asked.part_of.is_none()
            && self.model.engine.requests.get(&asked.id).is_some()
        {
            self.owe(asked, why);
        }
        self.show();
        self.ready.extend(turn.ready);
        for (link, message) in turn.messages {
            self.send(link, message);
        }
        let answer = match told {
            Ok(Told::Reply(reply)) => Some(reply),
            Err(refusal) => Some(refusal.into()),
            Ok(Told::Later | Told::Asks) => None,
        };
        let mut happened = turn.events;
        if let (Some(asked), Some(answer)) = (&asked, &answer)
            && events::is_told(asked.command.name())
        {
            happened.push(events::of_command(asked, answer));
        }
        self.publish(happened, asked.as_ref().map(|asked| asked.id.client));
        let waiting = turn.waiting.map(|begun| (begun, asked.clone()));
        self.begin(waiting.into_iter().chain(turn.begun.into_iter().map(|begun| (begun, None))).collect(), asked.as_ref(), not_stored);
        for link in turn.dropped {
            self.keep_rev(link);
            self.shown.remove(&link);
            self.io.drop_link(link);
        }

        if let Some(asked) = asked {
            match answer {
                Some(answer) if let Some(whole) = asked.part_of => {
                    let came = match answer {
                        Final::Ok(it) => Ok(Box::new(it.reply) as Box<dyn Any>),
                        Final::Refused(it) => Err(it.refusal),
                    };
                    self.ready.push_back(Ready::Step(whole, came));
                }
                None if asked.part_of.is_some() => {}
                Some(answer) => self.answer(&asked, answer),
                None => self.not_yet(&asked),
            }
        }
        turn.streams.into_iter().for_each(|stream| self.stream(stream));
    }
    /// It gets one `result`, and `finished` when it is over. (A question that comes later is among those that the user sees.)
    fn not_yet(&mut self, asked: &Asked) {
        let first = self.clients.0.get_mut(&asked.id.client).is_some_and(|client| client.has_result_now(asked.id));
        if !first {
            return;
        }
        let ask = self.model.engine.asked_about(asked.id);
        self.say(asked.id, &asked.caller, |see| match ask.and_then(|ask| Some((ask, see.model.engine.asks.get(&ask)?))) {
            Some((ask, question)) => {
                let (summary, token) = question.told(see);
                Said::NeedsConfirmation(NeedsConfirmation { ask, summary, token, detail: None })
            }
            None => Said::Pending(Pending {}),
        });
    }
    /// Registers everything before anything is sent, so that no answer finds nobody waiting. `of`: whose unit it was. What
    /// does more than look doesn't leave if the store doesn't know of it.
    fn begin(&mut self, all: Vec<(Begun, Option<Asked>)>, of: Option<&Asked>, not_stored: Option<Refusal>) {
        let now = self.io.now().mono;
        let all: Vec<_> = all.into_iter().map(|(begun, asked)| (begun.what.effect(), asked.clone(), self.waits.register(begun, asked, now))).collect();
        for (effect, asked, (wait, leaves)) in all {
            if effect > Effect::Looks {
                if let Some(why) = &not_stored {
                    self.ready.push_back(self.waits.never(wait, why.clone()));
                    continue;
                }
                self.io.leaves(effect, of.map(|asked| asked.id));
            }
            match leaves {
                Leaves::Call { link, call, what } => self.call(link, Call { call, what }),
                // (if there is a free place: then none that came before it waits)
                Leaves::Job(pool) if self.waits.next_job(pool).is_some() => self.waits.start(pool, now, &mut *self.io),
                Leaves::Job(_) => {}
                Leaves::Command(command) => {
                    let asked = asked.expect("only a request does another command");
                    self.ready.push_back(Ready::Command(Asked { part_of: Some(wait), ..Asked::new(&self.model, asked.id, asked.caller, asked.token, command, asked.after) }));
                }
                Leaves::Nothing => {}
            }
        }
    }

    // ---- telling
    fn stream(&mut self, (link, channel, bytes): (LinkId, Channel, Arc<[u8]>)) {
        if self.io.stream(link, channel, bytes) == Sent::No {
            self.io.drop_link(link);
        }
    }
    /// To whoever is there. If they may nothing any more, they aren't told anything either.
    fn send(&mut self, link: LinkId, message: CoreMessage) {
        let Some(who) = self.model.engine.links.get(&link).and_then(|link| link.caller.as_ref()) else { return };
        let message = See { model: &self.model, who }.message(message);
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
            self.io.drop_link(link);
        }
    }
    /// A link that has no room for this doesn't read what it is sent. Its client can come back.
    fn send_bytes(&mut self, link: LinkId, message: Vec<u8>) {
        if self.io.send(link, message) == Sent::No {
            self.io.drop_link(link);
        }
    }
    fn answer(&mut self, asked: &Asked, answer: Final) {
        let told = self.clients.0.get_mut(&asked.id.client).is_some_and(|client| client.is_over(asked.id));
        if told {
            self.numbered(asked.id, &asked.caller, |serial, needs| CoreMessage::Finished(Finished { id: asked.id, serial, needs, answer }));
        } else {
            self.say(asked.id, &asked.caller, |_| Said::Final(Finally { answer }));
        }
    }
    fn say(&mut self, id: RequestId, caller: &Caller, result: impl FnOnce(&See<'_>) -> Said) {
        let result = result(&See { model: &self.model, who: caller });
        self.numbered(id, caller, |serial, needs| CoreMessage::Result(ResultMessage { id, serial, needs, result }));
    }
    /// Sends an answer, and keeps it until the client says that it has it. `needs`: the view that shows what it speaks of.
    /// While a client has no views, that is the next one it gets, after those that it had.
    fn numbered(&mut self, id: RequestId, caller: &Caller, message: impl FnOnce(Count, ViewRev) -> CoreMessage) {
        let link = self.model.engine.link_of(id.client);
        let shown = link.and_then(|link| self.shown.get(&link)).map(Shown::rev);
        let run = self.run();
        let Some(client) = self.clients.0.get_mut(&id.client) else { return };
        let needs = ViewRev { epoch: run, rev: shown.unwrap_or_else(|| if client.rev > Count::default() { crate::views::next(client.rev) } else { client.rev }) };
        let message = message(client.next(), needs);
        let message = write(&See { model: &self.model, who: caller }.message(message));
        client.keep(id, &message);
        if let Some(link) = link {
            self.send_bytes(link, message);
        }
    }
    /// `client`: whose command one of them is of.
    fn publish(&mut self, happened: Vec<(About, Happened)>, client: Option<u64>) {
        for (about, what) in happened {
            let (kept, line) = self.events.add(about, client, self.io.now().wall, what);
            self.io.happened(&line);
            let event = kept.event.clone();
            let to: Vec<_> = self.model.engine.links().filter(|(_, link)| kept.is_for(&self.model, link)).map(|(id, _)| *id).collect();
            to.into_iter().for_each(|link| self.send(link, CoreMessage::Event(event.clone())));
        }
    }

    // ---- views
    fn watch(&mut self, link: LinkId, views: &[Selector]) {
        self.keep_rev(link);
        let (rev, waits) = self.shown.remove(&link).map_or_else(|| (self.kept_rev(link), false), |shown| (shown.rev(), shown.waits()));
        // (while its link has no room, there is a place for the views to come: they must)
        if waits || !views.is_empty() {
            self.shown.insert(link, Shown::of(views, rev, waits));
        }
        if !waits {
            self.show_all(link);
        }
    }
    fn kept_rev(&self, link: LinkId) -> Count {
        self.client_of(link).and_then(|client| self.clients.0.get(&client)).map(|client| client.rev).unwrap_or_default()
    }
    fn run(&self) -> Serial {
        self.model.engine.store.get(&()).expect("a core has a store").run
    }
    fn show(&mut self) {
        let run = self.run();
        for (link, shown) in &mut self.shown {
            let Some(who) = self.model.engine.links.get(link).and_then(|link| link.caller.as_ref()) else { continue };
            shown.moved(&See { model: &self.model, who }, &mut To { link: *link, run, io: &mut *self.io, channel: &|| next_channel(&self.last_channel) });
        }
    }
    fn show_all(&mut self, link: LinkId) {
        let run = self.run();
        let Some(who) = self.model.engine.links.get(&link).and_then(|link| link.caller.as_ref()) else { return };
        if let Some(shown) = self.shown.get_mut(&link) {
            shown.all(&See { model: &self.model, who }, &mut To { link, run, io: &mut *self.io, channel: &|| next_channel(&self.last_channel) });
        }
    }

    /// Every invariant. After every turn of every test and of the simulator.
    pub fn check(&self) {
        assert!(!self.model.is_touched(), "a turn left something behind");
        self.model.check();
        self.waits.check();
        let own = &self.model.engine;
        assert!(own.store.get(&()).is_some() && own.setup.get(&()).is_some(), "a core has its store and its setup");
        // Each request that isn't over is in one place, its parts beside it. It has a record if it did something, and a
        // client, or is about to end.
        let next = self.ready.iter().filter_map(|ready| if let Ready::Command(asked) | Ready::Refuse(asked, _) = ready { Some(asked) } else { None });
        let waiting: Vec<_> = self.waits.at_work().map(|(asked, _)| asked).chain(own.asks.iter().map(|(_, question)| &question.asked)).chain(next).collect();
        for (i, asked) in waiting.iter().enumerate() {
            let id = asked.id;
            assert!(waiting[..i].iter().all(|other| other.id != id), "{id} waits for two things");
            assert!(asked.cancelled || self.clients.0.contains_key(&id.client), "{id} is of a client that nobody knows");
            assert_eq!(asked.part_of.is_some(), self.waits.whole_of(asked).is_some_and(|whole| whole.id == id), "{id} is a part of nothing");
        }
        for (asked, effect) in self.waits.at_work() {
            assert!(effect == Effect::Looks || own.requests.get(&asked.id).is_some(), "{} does something, and has no record", asked.id);
        }
        for (_, whole) in self.waits.of_requests() {
            assert!(waiting.iter().any(|asked| asked.id == whole.id), "{} waits for a part that isn't there", whole.id);
        }
        for (id, record) in own.requests.iter() {
            assert_eq!(record.end == End::Running, waiting.iter().any(|asked| asked.id == *id), "{id} is said to run, and nothing will end it, or the other way round");
            assert!(record.end == End::Running || self.clients.0.contains_key(&id.client), "nobody comes for the answer of {id}");
        }
        self.check_limits(&waiting);
        for (id, shown) in &self.shown {
            let who = own.links.get(id).and_then(|link| link.caller.as_ref()).expect("a view is of a link");
            shown.check(&See { model: &self.model, who });
        }
        let mut clients = vec![];
        for (_, link) in own.links() {
            assert!(link.client.is_none_or(|client| !clients.contains(&client) && self.clients.0.contains_key(&client)), "a client has two links, or isn't known");
            clients.extend(link.client);
        }
    }
    fn check_limits(&self, waiting: &[&Asked]) {
        let own = &self.model.engine;
        let clients = &self.clients.0;
        assert!(own.links.len() <= limits::LINKS_MAX, "too many links");
        assert!(clients.values().filter(|client| client.until.is_some()).count() <= limits::CLIENTS_AWAY_MAX, "too many clients are away");
        assert!(own.let_go.len() <= limits::CLIENTS_KEPT_MAX + clients.len(), "too many clients are remembered");
        for (client, it) in clients {
            assert!(!it.has_too_many(), "too many answers are kept for a client");
            assert!(waiting.iter().filter(|asked| asked.id.client == *client).count() <= limits::PENDING_PER_CLIENT_MAX, "too many requests of a client wait");
        }
        for (_, question) in own.asks.iter().filter(|(_, question)| !question.asked.caller.is_user()) {
            assert!(own.asks.iter().filter(|(_, other)| other.asked.caller == question.asked.caller).count() <= limits::ASKS_PER_CALLER_MAX, "too many questions of a caller");
        }
        self.events.check();
    }
}

impl Own {
    fn count(&mut self, kind: &str) -> u64 {
        let next = self.ids.get(&kind.to_string()).copied().unwrap_or_default() + 1;
        self.ids.insert(kind.into(), next);
        next
    }
    pub(crate) fn home(&self) -> Option<&Place> {
        self.setup.get(&()).map(|setup| &setup.home)
    }
    /// Why the last change didn't reach the disk, for the view `status`.
    pub fn not_saved(&self) -> Option<&Words> {
        self.not_saved.get(&())
    }
    /// The folder that a handle stands for.
    pub(crate) fn root(&self, handle: [u8; 16]) -> Option<&Place> {
        self.folders.get(&hex(&handle))
    }
    /// What somebody elsewhere is given for a place, if it is in a folder that they may be shown.
    pub(crate) fn handle(&self, place: &Place) -> Option<String> {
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
    fn next(&self, _: Now) -> Option<Moment> {
        let hellos = self.links.iter().filter_map(|(_, link)| link.until);
        let tick = self.has_listeners().then(|| self.ticked.get(&()).map_or(Moment(0), |last| last.after(TICK)));
        hellos.chain(tick).min()
    }
    fn due(cx: &mut Cx<'_>) {
        let now = cx.now().mono;
        let silent: Vec<_> = cx.model.engine.links.iter().filter(|(_, link)| link.until.is_some_and(|until| until <= now)).map(|(id, _)| *id).collect();
        for link in silent {
            cx.model.engine.links.change(&link).expect("just seen").until = None;
            cx.drop_link(link);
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
/// As in v1: plugins count on it.
const TICK: std::time::Duration = std::time::Duration::from_secs(30);

//! One turn at a time: who asks, whether they may, what the user has to agree to, the change, the store, the views, the
//! answer. Nothing here waits.

pub mod command;
pub mod cx;
mod events;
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
    rc::Rc,
    sync::Arc,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Verdict, decide},
    caller::Caller,
    command::{Command, CommandName},
    error::{ErrorCode, Refusal},
    frame::Channel,
    hello::{Client as Kind, CoreInfo, FirstMessage, Hello, Refused, Welcome, read_hello},
    id::{AskId, MachineId, RequestId, StoreEpoch, machine_of},
    message::{
        Answer as ClientsAnswer, Call, ClientMessage, CoreMessage, EventsSubscribe, Final, Finally, Finished, Happened, NeedsConfirmation, Pending, Pong, Request, ResultMessage, Said, Tick,
        read_client, read_passed_on, write,
    },
    number::{Count, Serial},
    text::{Line, Sha256},
    version::{OrNew, PROTOCOL},
    view::{Selector, ViewRev},
};
use serde::{Deserialize, Serialize};

pub use command::{Handle, Outcome, Warning};
pub use cx::{Cx, Step};
pub use io::{Event, Io, LinkId, Now};
pub use on::On;
pub(crate) use requests::questions;

use crate::{
    activity,
    limits::{CLIENT_WAIT, CLIENTS_KEPT_MAX, HELLO_WAIT, LINKS_MAX, WRITE_AGAIN},
    machines,
    model::{Domain, Model, place::Place, rows::state},
    tabhost,
    tables::{self, handlers},
    terminal,
    views::{See, Shown, To},
};
use command::{AnyCommand, Elsewhere, Told};
use cx::{Begun, Came, Ready, Turn};
use events::Events;
use io::{Found, Lasts, Mark, Peer, Sent};
use links::{Client, Clients, Link};
use requests::{Asked, End, LetGo, Question, Record, nobody_knows};
use tokens::{Given, Token};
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
        setup: Live<(), Setup>,
        /// Why the last change didn't reach the disk.
        not_saved: Live<(), Line>,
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

/// What was done in one go, and what is to leave now that it is stored.
struct Unit {
    turn: Turn,
    did: bool,
    told: Result<Told, Refusal>,
    /// Then it is as if nothing had been done.
    not_stored: Option<Refusal>,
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
    /// Answers that are said and that the store had no room for. They go with the next commit.
    owed: Vec<crate::model::rows::Change>,
    /// Until then nothing is begun that nobody asked for.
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
        model.engine.setup.insert((), setup);
        let mut core = Self {
            model,
            io,
            handlers,
            waits: Waits::default(),
            ready: VecDeque::new(),
            clients: Clients::default(),
            shown: BTreeMap::new(),
            events: Events::default(),
            last_channel: Cell::new(0),
            owed: vec![],
            not_before: Moment(0),
        };
        core.first_units(may_lack).map_err(|Broken| "a part of Deckhand can't start from what is in its store")?;
        // Whoever asked before can come back to hear what became of it.
        let until = core.io.now().mono.after(CLIENT_WAIT);
        for (id, record) in core.model.engine.requests.iter() {
            core.clients.0.entry(id.client).or_insert_with(|| Client::from_before(record.by.clone(), id.epoch, until));
        }
        Ok(core)
    }

    fn first_units(&mut self, may_lack: bool) -> Ran {
        self.unit(None, None, |cx| begin_run(cx, may_lack))?;
        for start in tables::STARTS {
            self.unit(None, None, |cx| {
                start(cx);
                Ok(Told::Later)
            })?;
        }
        self.run_ready()
    }

    /// Everything that follows from one event, and nothing else.
    pub fn turn(&mut self, event: Event) -> Ran {
        // (what breaks after a commit can't be taken back)
        catch_unwind(AssertUnwindSafe(|| {
            self.take(event)?;
            self.run_ready()?;
            self.let_go_of_too_many()
        }))
        .unwrap_or(Err(Broken))
    }
    fn run_ready(&mut self) -> Ran {
        while let Some(ready) = self.ready.pop_front() {
            match ready {
                Ready::Step(wait, came) => self.go_on(wait, came)?,
                Ready::Command(asked) => self.command(asked)?,
                Ready::Refuse(asked, why) => self.unit(Some(asked), None, |_| Err(why))?,
                Ready::Cancel(wait) => {
                    self.waits.cancel(wait);
                    self.stop(wait, Refusal::new(ErrorCode::Cancelled, "It was cancelled."));
                }
            }
        }
        Ok(())
    }

    fn take(&mut self, event: Event) -> Ran {
        match event {
            Event::Opened { link, peer } => self.opened(link, peer),
            Event::Said { link, bytes } => self.said(link, &bytes),
            Event::Closed { link } => self.closed(link),
            Event::Room { link } => {
                self.show_all(link);
                Ok(())
            }
            Event::Done { slot, made } => {
                self.ready.extend(self.waits.ended(slot, made.map(|made| made as Box<dyn Any>)));
                self.waits.start(slot.pool, self.io.now().mono, &mut *self.io);
                Ok(())
            }
            Event::Deadline => self.deadline(),
        }
    }

    // ---- time
    /// When something is due. `Event::Deadline` comes then.
    pub fn next_deadline(&self) -> Option<Moment> {
        let now = self.io.now();
        let by_itself = self.model.next(now).map(|at| at.max(self.not_before));
        let clients = self.clients.0.values().filter_map(|client| client.until);
        self.waits.next().into_iter().chain(by_itself).chain(clients).min()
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
        // Each in a unit of its own: what goes wrong in one costs the others nothing.
        for (next, due) in tables::DUES {
            if next(&self.model, now).is_some_and(|at| at <= now.mono) {
                self.unit(None, None, |cx| {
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

    // ---- links
    fn opened(&mut self, link: LinkId, peer: Peer) -> Ran {
        if self.model.engine.links.len() >= LINKS_MAX {
            self.refuse_link(link, Refusal::new(ErrorCode::TooManyLinks, "Too many clients are connected to Deckhand."));
            return Ok(());
        }
        self.unit(None, None, |cx| {
            let until = cx.now().mono.after(HELLO_WAIT);
            let epoch = cx.model.engine.epoch();
            cx.model.engine.links.insert(link, Link::new(peer, epoch, until));
            Ok(Told::Later)
        })
    }
    fn refuse_link(&mut self, link: LinkId, refusal: Refusal) {
        let _ = self.io.send(link, write(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal })));
        self.io.drop_link(link);
    }

    fn said(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let Some(it) = self.model.engine.links.get(&link) else { return Ok(()) };
        let Some(caller) = it.caller.clone() else { return self.hello(link, bytes) };
        if let Caller::App { tab } = caller {
            return self.hint(caller, |cx| tabhost::app_said(cx, tab, bytes));
        }
        let read = if matches!(it.peer, Peer::Machine { .. }) { read_passed_on(bytes) } else { read_client(bytes) };
        match read {
            Ok(message) => self.heard(link, caller, message),
            Err(bad) => {
                self.io.note(&format!("a message of {caller:?} can't be read: {}", bad.refusal.code()));
                if let Some(id) = bad.request.filter(|id| self.knows_client(link, &caller, *id)) {
                    self.say(id, &caller, |_| Said::Final(Finally { answer: bad.refusal.into() }));
                }
                Ok(())
            }
        }
    }

    fn heard(&mut self, link: LinkId, caller: Caller, message: ClientMessage) -> Ran {
        use ClientMessage as M;
        match message {
            M::Command(Request { id, command }) => {
                if !self.knows_client(link, &caller, id) {
                    self.io.note(&format!("a request of {caller:?} has the id of another client"));
                    return Ok(());
                }
                self.command(Asked::new(id, caller, command))
            }
            M::AgentCommand(it) => {
                if !self.knows_client(link, &caller, it.id) {
                    return Ok(());
                }
                let mut agent = Err(Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing."));
                self.unit(None, None, |cx| {
                    agent = machines::agent_command(cx, &caller, &it);
                    Ok(Told::Later)
                })?;
                match agent {
                    Ok(agent) => self.command(Asked::new(it.id, agent, it.command)),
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
                self.send(link, &CoreMessage::Pong(Pong { n: ping.n }));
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
            M::Panes(it) if caller.is_user() => self.hint(caller, |cx| terminal::panes(cx, link, it)),
            M::Facts(it) if caller.is_user() => self.hint(caller, |cx| terminal::facts(cx, link, it)),
            M::TerminalAttach(it) if caller.is_user() => self.hint(caller, |cx| terminal::attach(cx, link, it)),
            M::TerminalDetach(it) if caller.is_user() => self.hint(caller, |cx| terminal::detach(cx, link, it)),
            M::NewsSeen(it) if matches!(caller, Caller::Agent { .. }) => self.hint(caller, |cx| activity::news_seen(cx, it)),
            M::TabReport(it) if caller == (Caller::UserHere {}) => self.hint(Caller::Core {}, |cx| tabhost::report(cx, it.what)),
            M::Panes(_) | M::Facts(_) | M::TerminalAttach(_) | M::TerminalDetach(_) | M::NewsSeen(_) | M::TabReport(_) => {
                self.io.note(&format!("{caller:?} said something that isn't for them to say"));
                Ok(())
            }
        }
    }
    /// What a client tells and gets no answer to. It is a hint, never a permission.
    fn hint(&mut self, caller: Caller, run: impl FnOnce(&mut Cx<'_>)) -> Ran {
        self.unit(None, Some(&caller), |cx| {
            run(cx);
            Ok(Told::Later)
        })
    }
    fn listen(&mut self, link: LinkId, to: Option<EventsSubscribe>) -> Ran {
        let since = to.as_ref().and_then(|to| to.since);
        self.unit(None, None, |cx| {
            cx.model.engine.links.change(&link).expect("it said this").events = to.clone();
            Ok(Told::Later)
        })?;
        let Some(caller) = self.model.engine.links.get(&link).and_then(|link| link.caller.clone()) else { return Ok(()) };
        if let Some(since) = since {
            let see = See { model: &self.model, who: &caller };
            let (missed, events) = self.events.since(since);
            let messages: Vec<_> = missed.map(CoreMessage::Missed).into_iter().chain(events::messages(see, to.as_ref(), events)).collect();
            messages.iter().for_each(|message| self.send(link, message));
        }
        Ok(())
    }

    fn hello(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let (protocol, hello) = match read_hello(bytes) {
            FirstMessage::Hello { protocol, hello } => (protocol, hello),
            FirstMessage::Refuse(refused) => {
                self.refuse_link(link, refused.refusal);
                return Ok(());
            }
        };
        let mut refused = None;
        let back = self.back(&hello);
        self.unit(None, None, |cx| {
            match accept(cx, link, &hello, back.as_ref()) {
                Ok(()) => cx.tell(links::News::Came(link)),
                Err(refusal) => refused = Some(refusal),
            }
            Ok(Told::Later)
        })?;
        if let Some(refusal) = refused {
            self.refuse_link(link, refusal);
            return Ok(());
        }
        let caller = self.model.engine.links.get(&link).and_then(|link| link.caller.clone()).expect("just accepted");
        let resumed = back.filter(|back| back.caller == caller).map(|back| back.client);
        let received = hello.resume.as_ref().map(|resume| resume.received).unwrap_or_default();
        let mut again = vec![];
        let answers_from = resumed.map(|client| {
            let client = self.clients.0.get_mut(&client).expect("just seen");
            client.until = None;
            let (from, messages) = client.again(received);
            again = messages.cloned().collect();
            from
        });
        let welcome = self.welcome(protocol, caller, answers_from);
        self.send(link, &CoreMessage::Welcome(welcome));
        again.iter().for_each(|message| self.send_bytes(link, message.to_vec()));
        if let Some(client) = resumed {
            let gone = self.clients.0.get_mut(&client).expect("just seen").drop_until(received);
            self.let_go(&gone)?;
        }
        Ok(())
    }
    /// The run of a client that this hello wants to go on with.
    fn back(&self, hello: &Hello) -> Option<Back> {
        let run = &hello.resume.as_ref()?.run;
        let client = u64::from_str_radix(run, 16).ok().filter(|_| run.len() == 16)?;
        self.clients.0.get(&client).filter(|it| !it.is_from_before).map(|it| Back { client, caller: it.caller.clone(), epoch: it.epoch })
    }
    fn welcome(&self, protocol: u16, caller: Caller, answers_from: Option<Count>) -> Welcome {
        let own = &self.model.engine;
        let (store, setup) = (own.store.get(&()).expect("a core has a store"), own.setup.get(&()).expect("a core was set up"));
        let core = CoreInfo {
            machine: store.machine,
            name: setup.name.clone(),
            epoch: store.run,
            os: setup.os.clone(),
            arch: setup.arch.clone(),
            managed: setup.managed,
            version: setup.version.clone(),
            runs_without_login: Some(setup.runs_without_login),
        };
        let door = if let Caller::App { tab } = caller { tabhost::door(&self.model, tab) } else { None };
        Welcome { protocol, core, store_epoch: store.epoch, caller, commands: CommandName::ALL.iter().map(|name| OrNew::Known(*name)).collect(), answers_from, door }
    }

    fn client_of(&self, link: LinkId) -> Option<u64> {
        self.model.engine.links.get(&link)?.client
    }
    fn keep_rev(&mut self, link: LinkId) {
        let rev = self.shown.get(&link).map(Shown::rev);
        if let Some(client) = self.client_of(link).and_then(|client| self.clients.0.get_mut(&client)) {
            client.rev = rev.unwrap_or(client.rev);
        }
    }
    /// Whether this request can be this client's. One link is of one run of a client, and nobody takes another's.
    fn knows_client(&mut self, link: LinkId, caller: &Caller, id: RequestId) -> bool {
        let rev = self.shown.get(&link).map(Shown::rev).unwrap_or_default();
        let Some(it) = self.model.engine.links.get(&link) else { return false };
        if let Some(client) = it.client {
            return client == id.client;
        }
        let epoch = it.epoch;
        if self.clients.0.get(&id.client).is_some_and(|it| !it.is_from_before || it.caller != *caller) {
            return false;
        }
        self.clients.0.insert(id.client, Client::new(caller.clone(), epoch, rev));
        // (no unit: nothing of it is stored, and no view shows it)
        self.model.engine.links.change(&link).expect("just seen").client = Some(id.client);
        self.model.settle();
        true
    }

    fn closed(&mut self, link: LinkId) -> Ran {
        self.keep_rev(link);
        self.shown.remove(&link);
        let Some(it) = self.model.engine.links.get(&link).cloned() else { return Ok(()) };
        for wait in self.waits.on_link(link) {
            self.stop(wait, Refusal::new(ErrorCode::Gone, "Whoever was to do this isn't connected any more."));
        }
        let went = it.client.filter(|client| self.model.engine.link_of(*client).is_none_or(|other| other == link));
        if let Some(client) = went.and_then(|client| self.clients.0.get_mut(&client)) {
            client.until = Some(self.io.now().mono.after(CLIENT_WAIT));
        }
        self.unit(None, None, |cx| {
            cx.model.engine.links.remove(&link);
            if it.caller.is_some() {
                cx.tell(links::News::Went(link));
            }
            Ok(Told::Later)
        })
    }
    /// This run of a client doesn't come back. Its questions go, what it waits for is ended, and its answers aren't kept.
    fn forget(&mut self, client: u64) -> Ran {
        self.clients.0.remove(&client);
        let waits: Vec<_> = self.waits.of_requests().filter(|(_, asked)| asked.id.client == client).map(|(wait, _)| wait).collect();
        for wait in waits {
            self.waits.cancel(wait);
            self.stop(wait, Refusal::new(ErrorCode::Cancelled, "Whoever asked for it is gone."));
        }
        self.unit(None, None, |cx| {
            let own = &mut cx.model.engine;
            let asks: Vec<_> = own.asks.iter().filter(|(_, question)| question.asked.id.client == client).map(|(ask, question)| (*ask, question.asked.clone())).collect();
            for (ask, asked) in asks {
                own.asks.remove(&ask);
                cx.turn.ready.push(Ready::Refuse(asked, Refusal::new(ErrorCode::Cancelled, "Whoever asked for it is gone.")));
            }
            let over: Vec<_> = own.requests.iter().filter(|(id, _)| id.client == client).map(|(id, _)| *id).collect();
            own.let_go(&over);
            if own.let_go.len() > CLIENTS_KEPT_MAX {
                let here: Vec<_> = own.links.iter().filter_map(|(_, link)| link.client).collect();
                new_epoch(cx, |client| here.contains(&client));
            }
            Ok(Told::Later)
        })
    }
    fn let_go(&mut self, ids: &[RequestId]) -> Ran {
        if !ids.iter().any(|id| self.model.engine.requests.get(id).is_some()) {
            return Ok(());
        }
        self.unit(None, None, |cx| {
            cx.model.engine.let_go(ids);
            Ok(Told::Later)
        })
    }
    fn let_go_of_too_many(&mut self) -> Ran {
        let gone: Vec<_> = self.clients.0.values_mut().filter(|client| client.has_too_many()).flat_map(|client| client.drop_until(Count::default())).collect();
        self.let_go(&gone)
    }

    // ---- commands
    /// Whether it may be done, and what the user has to agree to first.
    fn may(cx: &mut Cx<'_>, asked: &Asked, command: &dyn AnyCommand) -> Result<Option<Question>, Refusal> {
        let about = command.about(cx)?;
        let asks = match decide(asked.caller.asker(&Given(cx.model)), asked.command.name(), &about) {
            Verdict::Refuse(refusal) => return Err(refusal),
            Verdict::Ask => true,
            Verdict::Allow | Verdict::Granted => false,
        };
        let warning = command.warns(cx);
        let what = warning.as_ref().map(|warning| warning.what.clone());
        if warning.is_none() && !asks || asked.agreed.as_ref() == Some(&what) {
            return Ok(None);
        }
        let words = warning.map_or(String::new(), |warning| format!(" {}", warning.words));
        let words = command.asks(cx) + &words;
        Ok(Some(Question::new(asked.clone(), about, what, words, cx)))
    }

    fn command(&mut self, asked: Asked) -> Ran {
        // (one that waited for the user's yes is on nobody's list for the moment)
        if asked.agreed.is_none()
            && asked.part_of.is_none()
            && let Some(known) = self.known(&asked)
        {
            self.say(asked.id, &asked.caller, |_| known);
            return Ok(());
        }
        let handlers = self.handlers;
        self.unit(Some(asked.clone()), None, |cx| {
            let whose = Whose::of(&asked.command, handlers)?;
            let Some(question) = Self::may(cx, &asked, whose.it())? else { return whose.it().run(cx) };
            cx.model.engine.may_ask(&asked)?;
            cx.model.engine.has_room(&asked, cx.waits)?;
            let ask: AskId = cx.new_id();
            cx.model.engine.asks.insert(ask, question);
            Ok(Told::Asks)
        })
    }
    /// What is said to a request that was here before, or that may have been.
    fn known(&self, asked: &Asked) -> Option<Said> {
        let own = &self.model.engine;
        let end = |refusal: Refusal| Some(Said::Final(Finally { answer: refusal.into() }));
        if let Some(record) = own.requests.get(&asked.id) {
            if record.by != asked.caller || record.command != asked.command.name() {
                return end(Refusal::new(ErrorCode::RequestReused, "Another request had this id."));
            }
            return Some(record.again().map_or(Said::Pending(Pending {}), |answer| Said::Final(Finally { answer })));
        }
        if own.asked_about(asked.id).is_some() || self.waits.of_requests().any(|(_, other)| other.id == asked.id) {
            return Some(Said::Pending(Pending {}));
        }
        if own.never_ran(asked.id) { None } else { end(nobody_knows("It was sent before, and nobody can tell whether it was done.")) }
    }

    /// The step after a wait. Who may what, and what it is about, is looked at again.
    fn go_on(&mut self, wait: u64, came: Came) -> Ran {
        let Some(waiting) = self.waits.take(wait) else { return Ok(()) };
        let (asked, step, handlers) = (waiting.asked, waiting.step, self.handlers);
        let go_on = |core: &mut Self, came: Came| {
            core.attempt(asked.as_ref(), None, |cx| {
                if let Some(asked) = &asked {
                    // (if it didn't come, that is the better reason)
                    match Whose::of(&asked.command, handlers).and_then(|whose| Self::may(cx, asked, whose.it())) {
                        Ok(None) => {}
                        Ok(Some(question)) => return Err(came.err().unwrap_or_else(|| Refusal::new(ErrorCode::Stale, format!("Meanwhile it isn't what was agreed to any more. {}", question.words)))),
                        Err(refusal) => return Err(came.err().unwrap_or(refusal)),
                    }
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

    // ---- a unit
    /// All of it is done, stored and shown, or none of it. `by`: whose it is, if it isn't a request's and not the core's.
    fn unit(&mut self, asked: Option<Asked>, by: Option<&Caller>, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Ran {
        let unit = self.attempt(asked.as_ref(), by, run)?;
        self.leave(unit, asked);
        Ok(())
    }
    /// Runs it and stores what it did. Nothing of it has left yet.
    fn attempt(&mut self, asked: Option<&Asked>, by: Option<&Caller>, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Result<Unit, Broken> {
        let caller = asked.map(|asked| &asked.caller).or(by).unwrap_or(&Caller::Core {});
        let mut turn = Turn::default();
        let now = self.io.now();
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let mut cx = Cx { model: &mut self.model, caller, asked, now, turn: &mut turn, io: &mut *self.io, waits: &self.waits, last_channel: &self.last_channel };
            let told = run(&mut cx);
            while let Some(news) = cx.turn.news.pop_front() {
                tables::hear(&mut cx, &news);
            }
            told
        }));
        let did = self.model.is_touched() || turn.did();
        let mut told = match ran {
            Ok(told) => told,
            Err(_) if did => return Err(Broken),
            Err(_) => Err(Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing.")),
        };
        if told.is_err() {
            assert!(asked.is_none() || self.model.can_undo(), "a command changed what nothing takes back, and was refused");
            turn = Turn::default();
            self.model.undo();
        }
        let record = asked.and_then(|asked| self.record(asked, &told, &turn, did));
        let not_stored = self.store(record, turn.acts()).err();
        if let Some(why) = &not_stored {
            turn = Turn::default();
            told = Err(why.clone());
        }
        Ok(Unit { turn, did, told, not_stored })
    }

    /// What is to be known of the request after a crash: nothing, if it has done nothing.
    fn record(&self, asked: &Asked, told: &Result<Told, Refusal>, turn: &Turn, did: bool) -> Option<(RequestId, Record)> {
        if asked.part_of.is_some() {
            return None;
        }
        let had = self.model.engine.requests.get(&asked.id);
        let record = match told {
            Ok(Told::Asks) => return None,
            Ok(Told::Later) => {
                let begins = had.is_none() && (self.model.is_touched() || turn.acts() || turn.saves());
                return begins.then(|| (asked.id, Record { by: asked.caller.clone(), command: asked.command.name(), end: End::Running }));
            }
            Ok(Told::Reply(answer)) => Record::over(asked, answer, turn.streams.is_empty()),
            Err(refusal) => Record::over(asked, &refusal.clone().into(), true),
        };
        // (one that the user turned down, too: whoever asks again hears the same)
        (had.is_some() || did || asked.agreed.is_some()).then_some((asked.id, record))
    }

    /// The commit. If it fails, everything is as it was before.
    fn store(&mut self, record: Option<(RequestId, Record)>, acts: bool) -> Result<(), Refusal> {
        if let Some((id, record)) = record {
            let own = &mut self.model.engine;
            own.requests.insert(id, record);
            if !self.clients.0.contains_key(&id.client) {
                // (nobody comes for the answer any more)
                own.let_go(&[id]);
            }
        }
        let mut changes = vec![];
        let mut stored = self.model.tables().iter().try_for_each(|table| table.changes(&mut changes));
        if stored.is_ok() && !changes.is_empty() {
            let all: Vec<_> = self.owed.iter().chain(&changes).cloned().collect();
            stored = self.io.commit(&all, if acts { Lasts::PowerCut } else { Lasts::Crash }).map(|revision| {
                self.owed.clear();
                let epoch = self.model.engine.epoch();
                self.io.stored(Mark { epoch, revision });
            });
            let trouble = stored.as_ref().err().map(|why| Line::cleaned(why.message()));
            if trouble.is_some() {
                self.model.undo();
                self.not_before = self.io.now().mono.after(WRITE_AGAIN);
            }
            match trouble {
                Some(why) => drop(self.model.engine.not_saved.insert((), why)),
                None if !self.model.engine.not_saved.is_empty() => drop(self.model.engine.not_saved.remove(&())),
                None => {}
            }
        } else if stored.is_err() {
            self.model.undo();
        }
        self.model.settle();
        stored
    }
    /// Its end can't be stored, and is said all the same: the request began, and its client waits.
    fn owe(&mut self, asked: &Asked, refusal: &Refusal) {
        self.model.engine.requests.insert(asked.id, Record::over(asked, &refusal.clone().into(), true));
        let mut changes = vec![];
        self.model.tables().iter().try_for_each(|table| table.changes(&mut changes)).expect("this row was there before");
        self.owed.extend(changes);
        self.model.settle();
    }

    /// The unit is stored. Now everybody is told: the views first, then what was asked of others, then the answer.
    fn leave(&mut self, unit: Unit, asked: Option<Asked>) {
        let Unit { turn, did, told, not_stored } = unit;
        if let (Some(asked), Some(why)) = (&asked, &not_stored)
            && asked.part_of.is_none()
            && self.model.engine.requests.get(&asked.id).is_some()
        {
            self.owe(asked, why);
        }
        self.show();
        self.ready.extend(turn.ready);
        for (link, message) in turn.messages {
            self.send(link, &message);
        }
        let answer = match told {
            Ok(Told::Reply(reply)) => Some(reply),
            Err(refusal) => Some(refusal.into()),
            Ok(Told::Later | Told::Asks) => None,
        };
        let mut happened = turn.events;
        if let (Some(asked), Some(answer)) = (&asked, &answer)
            && (did || self.model.engine.requests.get(&asked.id).is_some())
        {
            happened.push(events::of_command(asked, answer));
        }
        self.publish(happened, asked.as_ref());
        let waiting = turn.waiting.map(|begun| (begun, asked.clone()));
        self.begin(waiting.into_iter().chain(turn.begun.into_iter().map(|begun| (begun, None))).collect());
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
    /// Registers everything before anything is sent, so that no answer finds nobody waiting.
    fn begin(&mut self, all: Vec<(Begun, Option<Asked>)>) {
        let now = self.io.now().mono;
        let all: Vec<_> = all.into_iter().map(|(begun, asked)| (asked.clone(), self.waits.register(begun, asked, now))).collect();
        for (asked, (wait, leaves)) in all {
            match leaves {
                Leaves::Call { link, call, what } => self.send(link, &CoreMessage::Call(Call { call, what })),
                Leaves::Job(pool) => self.waits.start(pool, now, &mut *self.io),
                Leaves::Save { to, text } => {
                    let saved = self.io.save(&to, (*text).as_ref());
                    self.ready.push_back(Ready::Step(wait, saved.map(|()| Box::new(()) as Box<dyn Any>)));
                }
                Leaves::Command(command) => {
                    let asked = asked.expect("only a request does another command");
                    self.ready.push_back(Ready::Command(Asked { part_of: Some(wait), ..Asked::new(asked.id, asked.caller, command) }));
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
    fn send(&mut self, link: LinkId, message: &CoreMessage) {
        self.send_bytes(link, write(message));
    }
    /// A link that has no room for this doesn't read what it is sent. Its client can come back.
    fn send_bytes(&mut self, link: LinkId, message: Vec<u8>) {
        if self.io.send(link, message) == Sent::No {
            self.io.drop_link(link);
        }
    }
    fn answer(&mut self, asked: &Asked, answer: Final) {
        let told = self.clients.0.get_mut(&asked.id.client).is_some_and(|client| client.is_over(asked.id));
        let answer = match answer {
            Final::Refused(it) => Final::from(See { model: &self.model, who: &asked.caller }.refusal(it.refusal)),
            ok => ok,
        };
        if told {
            self.numbered(asked.id, |serial, needs| CoreMessage::Finished(Finished { id: asked.id, serial, needs, answer }));
        } else {
            self.say(asked.id, &asked.caller, |_| Said::Final(Finally { answer }));
        }
    }
    fn say(&mut self, id: RequestId, caller: &Caller, result: impl FnOnce(&See<'_>) -> Said) {
        let result = result(&See { model: &self.model, who: caller });
        self.numbered(id, |serial, needs| CoreMessage::Result(ResultMessage { id, serial, needs, result }));
    }
    /// Sends an answer, and keeps it until the client says that it has it. `needs`: the view that shows what it speaks of.
    fn numbered(&mut self, id: RequestId, message: impl FnOnce(Count, ViewRev) -> CoreMessage) {
        let link = self.model.engine.link_of(id.client);
        let shown = link.and_then(|link| self.shown.get(&link)).map(Shown::rev);
        let Some(client) = self.clients.0.get_mut(&id.client) else { return };
        let needs = ViewRev { epoch: self.model.engine.store.get(&()).expect("a core has a store").run, rev: shown.unwrap_or(client.rev) };
        let message = write(&message(client.next(), needs));
        client.keep(id, &message);
        if let Some(link) = link {
            self.send_bytes(link, message);
        }
    }
    fn publish(&mut self, happened: Vec<Happened>, asked: Option<&Asked>) {
        for what in happened {
            let event = self.events.add(self.io.now().wall, what);
            let mut messages = vec![];
            for (id, link) in self.model.engine.links() {
                let see = See { model: &self.model, who: link.caller.as_ref().expect("said hello") };
                if !events::is_of(asked, link.client, &event) {
                    messages.extend(events::heard(&see, link.events.as_ref(), &event).map(|event| (*id, CoreMessage::Event(event))));
                }
            }
            messages.iter().for_each(|(link, message)| self.send(*link, message));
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
        assert!(self.ready.is_empty() && !self.model.is_touched(), "a turn left something behind");
        self.model.check();
        self.waits.check();
        let own = &self.model.engine;
        let waiting: Vec<_> = self.waits.at_work().map(|asked| asked.id).chain(own.asks.iter().map(|(_, question)| question.asked.id)).collect();
        for (i, id) in waiting.iter().enumerate() {
            assert!(!waiting[..i].contains(id), "{id} waits for two things");
        }
        for (id, record) in own.requests.iter() {
            assert_eq!(record.end == End::Running, waiting.contains(id), "{id} is said to run, and nothing will end it, or the other way round");
        }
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
}

/// Who does a command: the domain that has it, or the other machine whose things it names.
enum Whose<'a> {
    Ours(&'a dyn AnyCommand),
    Elsewhere(Elsewhere),
}
impl<'a> Whose<'a> {
    fn of(command: &'a Rc<Command>, handlers: Handlers) -> Result<Self, Refusal> {
        match machine_of(&mut (**command).clone()) {
            Ok(None) => Ok(Self::Ours(handlers(command))),
            Ok(Some(machine)) => Ok(Self::Elsewhere(Elsewhere { machine, command: command.clone() })),
            Err(_) => Err(Refusal::new(ErrorCode::MixedMachines, "This names things on two machines.")),
        }
    }
    fn it(&self) -> &dyn AnyCommand {
        match self {
            Self::Ours(it) => *it,
            Self::Elsewhere(it) => it,
        }
    }
}

/// The core has read its store. What was running then, nobody can tell the end of.
fn begin_run(cx: &mut Cx<'_>, may_lack: bool) -> Result<Told, Refusal> {
    let run = cx.model.engine.store.get(&()).map_or(Serial::from(0), |store| store.run);
    let next = Serial::new(run.get() + 1).expect("nobody starts it that often");
    match cx.model.engine.store.change(&()) {
        Some(store) => store.run = next,
        None => {
            let bytes = cx.io.random();
            let machine = MachineId(bytes[..8].try_into().expect("eight bytes"));
            cx.model.engine.store.insert((), Store { epoch: StoreEpoch(0), run: next, machine });
        }
    }
    if may_lack || cx.model.engine.epoch() == StoreEpoch(0) || cx.model.engine.let_go.len() > CLIENTS_KEPT_MAX {
        new_epoch(cx, |_| false);
    }
    cx.model.engine.requests.change_each(|_, record| {
        if record.end == End::Running {
            record.end = End::Over(nobody_knows("Deckhand stopped before it was over, and nobody can tell how far it was.").into());
        }
    });
    tokens::sort_out(cx);
    Ok(Told::Later)
}
/// The store may lack something that was in it. So from now on it says of nothing older that it never ran.
fn new_epoch(cx: &mut Cx<'_>, stays: impl Fn(u64) -> bool) {
    let bytes = cx.io.random();
    let epoch = StoreEpoch(u64::from_be_bytes(bytes[..8].try_into().expect("eight bytes")).max(1));
    let own = &mut cx.model.engine;
    own.store.change(&()).expect("a core has a store").epoch = epoch;
    own.let_go.remove_each(|client, _| !stays(*client));
}

/// A run of a client that somebody says to be, and whose it is.
struct Back {
    client: u64,
    caller: Caller,
    epoch: StoreEpoch,
}
/// Lets somebody in, if they are who they say.
fn accept(cx: &mut Cx<'_>, link: LinkId, hello: &Hello, back: Option<&Back>) -> Result<(), Refusal> {
    let peer = cx.model.engine.links.get(&link).expect("it said this").peer.clone();
    let (caller, token) = links::who(cx, &peer, hello)?;
    let own = &mut cx.model.engine;
    let back = back.filter(|back| back.caller == caller);
    // One window, and one link for each run of a client: whoever comes later is the one that still lives.
    let is_older = |it: &Link| it.caller.as_ref() == Some(&caller) && (caller == (Caller::UserHere {}) || back.is_some_and(|back| it.client == Some(back.client)));
    let older: Vec<_> = own.links.iter().filter(|(_, it)| is_older(it)).map(|(id, _)| *id).collect();
    let it = own.links.change(&link).expect("just seen");
    (it.caller, it.token, it.until) = (Some(caller), token, None);
    if let Kind::Integration(of) = &hello.client {
        it.integration = Some(of.integration.clone());
    }
    if let Some(back) = back {
        (it.client, it.epoch) = (Some(back.client), back.epoch);
    }
    older.into_iter().for_each(|link| cx.drop_link(link));
    Ok(())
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
    pub fn not_saved(&self) -> Option<&Line> {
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
const TICK: std::time::Duration = std::time::Duration::from_secs(60);

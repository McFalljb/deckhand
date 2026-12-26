//! A core for the tests of its clients (`deckhand-sim stand-in`): all of the engine, and domains that do what a test says. A
//! command is asked about when it is done, and the views are what the test shows.
//!
//! What it makes up is of the protocol's own types. So no test can be about something that a core never says.

use std::{cell::RefCell, collections::BTreeMap, fmt, sync::Arc, time::Duration};

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Reporter,
    agent::NewsItem,
    authority::Target,
    caller::{AgentRole, Caller, Placement},
    command::{Command, CommandName, Replied, desk},
    error::{ErrorCode, Refusal},
    frame::Channel,
    id::{AgentId, AskId, DeviceId, PluginId, ProjectId, RequestId, TabId},
    json::Typed,
    limits::FRAME_BYTES_MAX,
    message::{CallWhat, CoreMessage, FromCore, Happened, read_core, write},
    plugin::PluginCapability,
    policy::Level,
    stream::Streamed,
    text::{Line, Secret, Sha256},
    view::{ViewName, Views},
};
use serde_json::{Map, Value};

use super::{
    Cx, Event, LinkId, Outcome, Setup, Step, Unasked, Warning,
    command::{AnyCommand, Told, told},
    cx::Decided,
    io::Peer,
    on,
    outbox::{Next, Sending},
    testing::{Desk, Ends, HOME, always, is_on, program, setup, signed},
    tokens::{self, Gets, Token},
};
use crate::{
    activity::{self, Known, New, Voice},
    docs,
    model::{Domains, Model, place::Place},
    probe::Probe,
    tables,
    views::See,
    workspace::{self, Seen},
};

/// Why something that a test made up can't be.
#[derive(Debug, Clone, PartialEq)]
pub struct Wrong(pub String);
type Made<T> = Result<T, Wrong>;
fn wrong<T>(why: impl fmt::Display) -> Made<T> {
    Err(Wrong(why.to_string()))
}

/// Views by their name, each whole. `None`: it isn't there any more.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Shows(BTreeMap<ViewName, Option<Views>>);
/// What a command does, or the rest of one.
#[derive(Debug, Clone, PartialEq)]
pub struct Does {
    pub shows: Shows,
    pub then: Then,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Then {
    Done(Done),
    Refused(Refusal),
    /// `did`: the store knows from now on that something of it was done.
    Later {
        did: bool,
    },
}
/// A reply to this command, with what comes beside it by its place in it.
#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    of: CommandName,
    reply: Value,
    large: BTreeMap<String, Arc<[u8]>>,
}

impl Shows {
    pub fn read(views: &Map<String, Value>) -> Made<Self> {
        let each = |(name, view): (&String, &Value)| {
            let Some(which) = ViewName::from_name(name) else { return wrong(format_args!("there is no view {name:?}")) };
            if which == ViewName::Client {
                return wrong("the view `client` is the engine's own");
            }
            let view = if view.is_null() { None } else { Some(read::<Views>(&Value::Object(Map::from_iter([(name.clone(), view.clone())])))?) };
            Ok((which, view))
        };
        views.iter().map(each).collect::<Made<_>>().map(Self)
    }
    /// What is there now, for the next core.
    pub fn of(model: &Model) -> Self {
        Self(model[Probe].shows().iter().map(|(view, it)| (*view, Some(it.clone()))).collect())
    }
    fn show(self, model: &mut Model) {
        self.0.into_iter().for_each(|(view, it)| model[Probe].show(view, it));
    }
}
impl Done {
    pub fn read(of: CommandName, reply: Value, large: BTreeMap<String, Arc<[u8]>>) -> Made<Self> {
        let it = Self { of, reply, large };
        it.is_one().or_else(|Wrong(why)| wrong(format_args!("a reply to {of}: {why}")))?;
        Ok(it)
    }
    fn is_one(&self) -> Made<()> {
        if let Some(place) = stream_in(&self.reply, "") {
            return wrong(format_args!("no stream comes for {place}: its bytes belong in `large`"));
        }
        // (with streams that nobody gets)
        let whole = self.whole(|bytes| Streamed::new(Channel::MIN, bytes))?;
        let read = |text: &str| Replied::new(self.of, &serde_json::from_str(text).or_else(|error| wrong(why(&error)))?).map(|it| json(&it)["reply"].take()).or_else(|why| wrong(why.0));
        reads(&whole, read).map(drop)
    }
    /// With what is said of its streams.
    fn whole(&self, mut stream: impl FnMut(&Arc<[u8]>) -> Streamed) -> Made<Value> {
        let mut reply = self.reply.clone();
        for (place, bytes) in &self.large {
            let Some((parent, field)) = place.rsplit_once('/') else { return wrong(format_args!("{place:?} is no place in a reply: it begins with a /")) };
            let streamed = json(&stream(bytes));
            match reply.pointer_mut(parent) {
                Some(Value::Object(fields)) => drop(fields.insert(field.into(), streamed)),
                Some(Value::Array(items)) if field.parse() == Ok(items.len()) => items.push(streamed),
                _ => return wrong(format_args!("the reply has no place {place}")),
            }
        }
        Ok(reply)
    }
}
/// The place of the first thing in it that says of a stream.
fn stream_in(value: &Value, at: &str) -> Option<String> {
    if serde_json::from_value::<Streamed>(value.clone()).is_ok() {
        return Some(at.into());
    }
    match value {
        Value::Object(fields) => fields.iter().find_map(|(name, it)| stream_in(it, &field(at, name))),
        Value::Array(items) => items.iter().enumerate().find_map(|(n, it)| stream_in(it, &format!("{at}/{n}"))),
        _ => None,
    }
}

/// What is wrong, without a line and a column: they are of no text that anybody sees.
pub fn why(error: &serde_json::Error) -> String {
    let why = error.to_string();
    why.rsplit_once(" at line ").map_or(why.clone(), |(why, _)| why.into())
}
fn json(value: &impl serde::Serialize) -> Value {
    serde_json::to_value(value).expect("it is JSON")
}
/// Something of the protocol's that a test made up.
pub fn read<T: serde::Serialize + serde::de::DeserializeOwned>(given: &Value) -> Made<T> {
    let it = reads(given, |text| serde_json::from_str::<T>(text).map(|it| json(&it)).or_else(|error| wrong(why(&error))))?;
    Ok(serde_json::from_value(it).expect("it was read"))
}
/// What a test made up, as the protocol reads it. `read` gives that as it is written. The protocol passes over a field that it
/// doesn't know, for a later build can have it. In a test that is a mistake.
fn reads(given: &Value, read: impl Fn(&str) -> Made<Value>) -> Made<Value> {
    let is = read(&given.to_string())?;
    let mut nulls = vec![];
    nothing_else(given, &is, "", &mut nulls)?;
    // (a `null` says of a field that there is none, and it isn't written. So it is said twice. A field that is known can't be:
    // nothing is read then, or without what the field is in. Of one that isn't known nobody sees a thing.)
    for (at, name) in nulls {
        const NULL: &str = "\u{e000}";
        let mut twice = given.clone();
        *twice.pointer_mut(&at).expect("it is there") = NULL.into();
        let twice = twice.to_string().replace(&json(&NULL).to_string(), &format!("null,{}:null", json(&name)));
        if read(&twice).is_ok_and(|twice| twice == is) {
            return wrong(format_args!("there is no field {at}"));
        }
    }
    Ok(is)
}
fn nothing_else(given: &Value, read: &Value, at: &str, nulls: &mut Vec<(String, String)>) -> Made<()> {
    match (given, read) {
        (Value::Object(given), Value::Object(read)) => given.iter().try_for_each(|(name, it)| match read.get(name) {
            Some(read) => nothing_else(it, read, &field(at, name), nulls),
            None if it.is_null() => {
                nulls.push((field(at, name), name.clone()));
                Ok(())
            }
            None => wrong(format_args!("there is no field {}", field(at, name))),
        }),
        (Value::Array(given), Value::Array(read)) => given.iter().zip(read).enumerate().try_for_each(|(n, (given, read))| nothing_else(given, read, &format!("{at}/{n}"), nulls)),
        _ => Ok(()),
    }
}
/// The place of a field (RFC 6901).
fn field(at: &str, name: &str) -> String {
    format!("{at}/{}", name.replace('~', "~0").replace('/', "~1"))
}

// ---- commands
/// Who says what a command does: the test. It is asked in the middle of a turn, and nothing else happens until it has said it.
pub type Asks = Box<dyn FnMut(RequestId, &Caller, &Command) -> Does>;
thread_local! {
    // (a handler has nothing but the core)
    static ASKS: RefCell<Option<Asks>> = const { RefCell::new(None) };
    static TELLS: RefCell<Vec<Out>> = const { RefCell::new(vec![]) };
}

/// The engine's own stay as they are.
static STAND_IN: Domains = Domains { commands: handlers, ..tables::OF_ALL };
fn handlers(command: &Command) -> &dyn AnyCommand {
    match command.name() {
        CommandName::ConfirmAccept | CommandName::ConfirmCancel | CommandName::RequestCancel | CommandName::RequestOutcome => tables::handlers(command),
        _ => &MadeUp,
    }
}
struct MadeUp;
/// What `StandIn::has_files` makes the core's own (the rest of the documents' commands isn't built yet), and what an agent says that is
/// really there.
fn own<'a>(cx: &Cx<'a>) -> Option<&'a dyn AnyCommand> {
    let command = &cx.asked.expect("a request").command;
    let is_own = match command.name() {
        CommandName::DocOpen | CommandName::DocEdit | CommandName::DocUndo | CommandName::DocRedo | CommandName::DocClose => cx.model[Probe].live(HAS_FILES).is_some(),
        _ => is_an_agents(cx),
    };
    is_own.then(|| tables::handlers(command))
}
fn is_an_agents(cx: &Cx<'_>) -> bool {
    matches!(asked(cx), CommandName::AgentReport | CommandName::Wait) && matches!(cx.caller, Caller::Agent { agent, .. } if activity::is_there(cx.model, *agent))
}
const HAS_FILES: &str = "files";
fn asked(cx: &Cx<'_>) -> CommandName {
    cx.asked.expect("a request").command.name()
}
fn asks_first(command: CommandName) -> String {
    format!("asks first {command}")
}
impl AnyCommand for MadeUp {
    /// Something that they may do it with. So all that the welcome offers can be done.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        own(cx).map_or_else(|| Ok(Target::easiest(asked(cx))), |it| it.about(cx))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let words = cx.model[Probe].row(&asks_first(asked(cx)))?;
        Some(Warning::new(&words, words))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        asked(cx).about().into()
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        let Some(it) = own(cx) else { return does(cx, None).map(told) };
        let did = it.run(cx)?;
        if is_an_agents(cx) {
            let request = cx.asked.expect("a request");
            TELLS.with_borrow_mut(|all| all.push(Out::Did(request.id, Box::new((*request.command).clone()))));
        }
        Ok(did)
    }
}
/// `known`: what the test has said already.
pub(crate) fn does(cx: &mut Cx<'_>, known: Option<Does>) -> Outcome<Typed> {
    let request = cx.asked.expect("a request");
    let ask = || ASKS.with_borrow_mut(|asks| asks.as_mut().expect("somebody says what a command does")(request.id, &request.caller, &request.command));
    let Does { shows, then } = known.unwrap_or_else(ask);
    shows.show(cx.model);
    match then {
        Then::Done(done) => {
            let link = cx.link();
            let reply = done.whole(|bytes| cx.stream(link, bytes.clone()));
            Ok(Typed::of(&reply.expect("it was read")).into())
        }
        Then::Refused(refusal) => Err(refusal),
        Then::Later { did } => {
            if did {
                cx.model[Probe].set(&format!("did {}", request.id), "");
            }
            cx.wait(on::word(FOR_EVER), Rest(request.id))
        }
    }
}
const FOR_EVER: Duration = Duration::from_secs(1 << 32);
/// The rest of a command, once the test has said it.
#[derive(Debug, Clone, PartialEq)]
struct Rest(RequestId);
impl Step for Rest {
    type Came = Does;
    type Reply = Typed;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Does, Refusal>) -> Outcome<Typed> {
        came.and_then(|it| does(cx, Some(it)))
    }
}

/// What an integration was asked for a test.
#[derive(Debug, Clone, PartialEq)]
struct Answered(u32);
impl Step for Answered {
    type Came = desk::Done;
    type Reply = desk::Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<desk::Done, Refusal>) -> Outcome<desk::Done> {
        TELLS.with_borrow_mut(|all| all.push(Out::Answered(self.0, came.err())));
        Ok(desk::Done {}.into())
    }
}
impl Unasked for Answered {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

// ---- views
pub(crate) fn is_one(model: &Model) -> bool {
    model[Probe].live(IS_ONE).is_some()
}
const IS_ONE: &str = "stand-in";
/// What the test shows, in place of what the domains would. The questions before a command are the engine's, and so is
/// `client`, and `docs` once there are files.
pub(crate) fn shows(view: ViewName, see: &See<'_>, into: &mut Views) {
    if !is_one(see.model) || view == ViewName::Client || view == ViewName::Docs && see.model[Probe].live(HAS_FILES).is_some() {
        return;
    }
    let mut its = see.model[Probe].shows().get(&view).cloned().unwrap_or_default();
    if let (Some(all), Some(its)) = (&mut into.confirmations, its.confirmations.take()) {
        all.0.extend(its.0);
        return;
    }
    if view != ViewName::Confirmations {
        into.take(view, &mut Views::default());
        its.take(view, into);
    }
}

// ---- the program
/// What leaves the core.
#[derive(Debug, Clone, PartialEq)]
pub enum Out {
    Message(LinkId, Vec<u8>),
    Stream(LinkId, Channel, Arc<[u8]>),
    Ended(LinkId),
    /// An agent that `runs` did this, and wasn't refused.
    Did(RequestId, Box<Command>),
    /// What `asks` asked under this number was done, or why not.
    Answered(u32, Option<Refusal>),
}
/// Who is at the other end of a link. What their hello has to say is the test's: a browser's key, everybody else's token.
#[derive(Debug, Clone, PartialEq)]
pub enum Who {
    /// `None`: it isn't paired.
    Browser(DeviceId, Option<Secret>),
    Window,
    /// The agent of a tab, with the rights that this level gives one. They count on all its links.
    Agent(AgentId, Level, Secret),
    Script(Secret),
    Plugin(PluginId, Sha256, Vec<PluginCapability>, Secret),
}
impl Who {
    fn is(&self, caller: &Caller) -> bool {
        match (self, caller) {
            (Self::Agent(agent, ..), Caller::Agent { agent: of, .. }) => agent == of,
            (Self::Plugin(plugin, ..), Caller::Plugin { plugin: of }) => plugin == of,
            (Self::Script(_), Caller::Script {}) => true,
            _ => false,
        }
    }
    /// Lets them in from now on, and says what the edge would of them.
    fn comes(self, cx: &mut Cx<'_>) -> Peer {
        let mut has = |caller, gets, token: &Secret| {
            cx.model.engine.tokens.insert(tokens::hash(token), Token { caller, gets, tab: None, session: None, good: always() });
        };
        match self {
            Self::Browser(device, key) => {
                cx.model[Probe].pair(&device, key.as_ref().map(Secret::reveal));
                return Peer::Browser { device };
            }
            Self::Window => return Peer::Program { line: vec![program(100)], ours: signed("a build") },
            Self::Agent(agent, level, token) => {
                has(Caller::Agent { agent, role: AgentRole::TabAgent }, Gets::Nothing, &token);
                // (in a project of its own, so that no other has what the user chose for it)
                is_on(cx, agent, ProjectId::here(agent.local), level, []);
            }
            Self::Script(token) => has(Caller::Script {}, Gets::Nothing, &token),
            Self::Plugin(plugin, package, may, token) => has(Caller::Plugin { plugin }, Gets::Plugin { package, may }, &token),
        }
        Peer::Program { line: vec![program(200)], ours: None }
    }
}
fn home() -> Place {
    Place::new(HOME).expect("it is one")
}
/// Somebody talked where a test's files are. So it is a project, once a worker has seen it, and everybody gets at them: a browser by the
/// folder's handle.
fn lets_everybody_in(cx: &mut Cx<'_>) {
    workspace::seen(cx, vec![Seen { folder: home(), newest: None, oldest: None }]).expect("there is room");
}
pub struct StandIn {
    desk: Desk,
    /// Those that haven't ended, and whether each reads.
    links: BTreeMap<LinkId, bool>,
    last: LinkId,
    out: Vec<Out>,
    /// Which tabs show a file.
    shown: BTreeMap<TabId, Place>,
}
impl StandIn {
    /// `large_view`: views of more bytes come as a stream.
    pub fn new(version: Option<Line>, large_view: Option<u64>, asks: Asks) -> Made<Self> {
        ASKS.set(Some(asks));
        let large_view = match large_view.map(usize::try_from) {
            None => FRAME_BYTES_MAX as usize,
            Some(Ok(bytes)) if bytes <= FRAME_BYTES_MAX as usize => bytes,
            Some(_) => return wrong(format_args!("a message has at most {FRAME_BYTES_MAX} bytes, so `large_view` isn't more")),
        };
        let desk = Desk::of(Setup { version, large_view, window: tokens::hash(&Secret::new("window")), ..setup() }, &STAND_IN);
        let mut it = Self { desk, links: BTreeMap::new(), last: LinkId(0), out: vec![], shown: BTreeMap::new() };
        it.begins(Shows::default());
        Ok(it)
    }
    /// Something needs it all the time: a test's page can stay away for an hour, and then there is a core that has forgotten it.
    fn begins(&mut self, shows: Shows) {
        self.desk.is_needed();
        self.desk.does(|cx| {
            cx.model[Probe].set_live(IS_ONE, "");
            shows.show(cx.model);
            if !self.shown.is_empty() {
                cx.model[Probe].set_live(HAS_FILES, "");
                lets_everybody_in(cx);
            }
        });
        self.works();
        self.desk.does(|cx| self.shown.iter().for_each(|(tab, file)| docs::shows(cx, *tab, file.clone())));
    }
    /// (Looking at a file or a folder takes no time here.)
    fn works(&mut self) {
        while let Some(slot) = { self.desk.there.0.borrow().jobs.keys().next().copied() } {
            self.desk.works_in(slot, false);
        }
    }
    /// All that has left since the last time, in its order for each link.
    pub fn out(&mut self) -> Vec<Out> {
        self.works();
        let now = self.desk.there.0.borrow().now;
        self.time(now).expect("it is now");
        self.flush();
        self.out.append(&mut TELLS.take());
        std::mem::take(&mut self.out)
    }
    fn flush(&mut self) {
        let mut reading: Vec<_> = self.links.iter().filter(|(_, reads)| **reads).map(|(link, _)| *link).collect();
        while let Some(link) = reading.last().copied() {
            let mut world = self.desk.there.0.borrow_mut();
            let (next, ends) = (world.links.entry(link).or_default().take(), world.dropped.contains(&link));
            drop(world);
            match next {
                Next::Send(Sending::Message(message)) => self.out.push(Out::Message(link, message)),
                Next::Send(Sending::Stream(channel, bytes)) => self.out.push(Out::Stream(link, channel, bytes)),
                Next::Send(Sending::Frame(_)) => unreachable!("it has no terminal"),
                Next::AskForView => self.desk.turn(Event::Room { link }),
                Next::Nothing => {
                    reading.pop();
                    if ends {
                        self.out.push(Out::Ended(link));
                        self.closes(link, false);
                    }
                }
            }
        }
    }
    fn closes(&mut self, link: LinkId, by_them: bool) {
        self.links.remove(&link);
        self.desk.there.0.borrow_mut().links.remove(&link);
        self.desk.turn(Event::Closed { link, by_them });
    }

    /// When the next thing is due, in milliseconds.
    pub fn due(&self) -> Option<u64> {
        self.desk.core.next_deadline().map(|at| at.0.div_ceil(1_000_000)).filter(|at| *at < FOR_EVER.as_millis() as u64 / 2)
    }
    pub fn time(&mut self, now: u64) -> Made<()> {
        if now < self.desk.there.0.borrow().now {
            return wrong("the time doesn't go back");
        }
        while let Some(due) = self.due().filter(|due| *due <= now) {
            {
                let mut world = self.desk.there.0.borrow_mut();
                world.now = world.now.max(due);
            }
            self.desk.turn(Event::Deadline);
            self.flush();
        }
        self.desk.there.0.borrow_mut().now = now;
        Ok(())
    }
    /// Its links are lost without a word, and the views stay. `keeps_store`: otherwise the next core finds none.
    pub fn restart(&mut self, keeps_store: bool, version: Option<Line>) {
        let shows = Shows::of(self.desk.model());
        if !keeps_store {
            self.desk.there.0.borrow_mut().store.clear();
        }
        self.desk.setup.version = version.or(self.desk.setup.version.take());
        self.desk.restart(Ends::Killed);
        self.out.extend(std::mem::take(&mut self.links).into_keys().map(Out::Ended));
        self.begins(shows);
    }

    // ---- links
    pub fn open(&mut self, link: LinkId, who: Who) -> Made<()> {
        if link <= self.last {
            return wrong(format_args!("link {} comes after link {}", link.0, self.last.0));
        }
        if let Who::Agent(.., token) | Who::Script(token) | Who::Plugin(.., token) = &who
            && self.desk.model().engine.tokens.get(&tokens::hash(token)).is_some_and(|it| !who.is(&it.caller))
        {
            return wrong("somebody else has this token");
        }
        self.links.insert(link, true);
        self.last = link;
        let mut peer = None;
        self.desk.does(|cx| peer = Some(who.comes(cx)));
        self.desk.turn(Event::Opened { link, peer: peer.expect("just said") });
        Ok(())
    }
    /// Whether it is still open. (What is said on one that has just ended is lost, as it is in life.)
    fn is_open(&self, link: LinkId) -> Made<bool> {
        if link > self.last { wrong(format_args!("there was no link {}", link.0)) } else { Ok(self.links.contains_key(&link)) }
    }
    pub fn say(&mut self, link: LinkId, bytes: Vec<u8>) -> Made<()> {
        if self.is_open(link)? {
            self.desk.turn(Event::Said { link, bytes });
        }
        Ok(())
    }
    pub fn close(&mut self, link: LinkId, by_them: bool) -> Made<()> {
        if self.is_open(link)? {
            self.closes(link, by_them);
        }
        Ok(())
    }
    pub fn read(&mut self, link: LinkId, on: bool) -> Made<()> {
        if self.is_open(link)? {
            self.links.insert(link, on);
        }
        Ok(())
    }

    // ---- domains
    pub fn show(&mut self, shows: Shows) {
        self.desk.does(|cx| shows.show(cx.model));
    }
    /// These files are there, each shown by a tab, and everybody may read and write them. From now on the documents are the core's own.
    pub fn has_files(&mut self, files: Vec<(TabId, String, String)>) -> Made<()> {
        let read = |(tab, path, text): (TabId, String, String)| match Place::new(&path) {
            Ok(place) if home().way_to(&place).is_some() => Ok((tab, place, path, text)),
            _ => wrong(format_args!("{path} isn't in {HOME}")),
        };
        for (tab, place, path, text) in files.into_iter().map(read).collect::<Made<Vec<_>>>()? {
            self.desk.there.0.borrow().files.put(path, text);
            self.shown.insert(tab, place);
        }
        self.begins(Shows::default());
        Ok(())
    }
    /// `words`: what would be lost. `None`: the user isn't asked any more.
    pub fn ask_first(&mut self, command: CommandName, words: Option<&str>) {
        self.desk.does(|cx| match words {
            Some(words) => cx.model[Probe].set(&asks_first(command), words),
            None => cx.model[Probe].unset(&asks_first(command)),
        });
    }
    /// The command of a request that was told `Later`, and isn't over.
    pub fn waits(&self, request: RequestId) -> Made<CommandName> {
        let life = &self.desk.core.life;
        let waits = life.with::<Rest>().any(|(_, step)| step.0 == request);
        life.get(request).filter(|_| waits).map(|it| it.whole.asked.command.name()).ok_or_else(|| Wrong(format!("nobody waits for {request}")))
    }
    pub fn finish(&mut self, request: RequestId, does: &Does) -> Made<()> {
        self.waits(request)?;
        self.desk.does(|cx| cx.end(does, |step: &Rest| step.0 == request));
        Ok(())
    }
    /// The user answers a question of the engine's.
    pub fn decide(&mut self, ask: AskId, yes: bool) -> Made<()> {
        let asks = &self.desk.model().engine.asks;
        let Some(question) = asks.get(&ask).cloned() else { return wrong(format_args!("the engine doesn't ask {ask}")) };
        self.desk.does(|cx| {
            if yes {
                cx.model.engine.asks.remove(&ask);
                cx.turn.decided.push(Decided::Agreed(question.asked.id, question.seen));
            } else {
                cx.turn_down(ask, Refusal::new(ErrorCode::Declined, "The user doesn't want this."));
            }
        });
        Ok(())
    }
    /// Something that a domain says by itself.
    pub fn send(&mut self, link: LinkId, message: &Value) -> Made<()> {
        use CoreMessage as M;
        match read_core(&write(message)) {
            Ok(FromCore::Message(_)) => {}
            Ok(_) => return wrong("the core has no such message"),
            Err(why) => return wrong(why.0),
        }
        let made: CoreMessage = read(message)?;
        if !matches!(made, M::DocPatch(_) | M::DocAnew(_) | M::DocSyntax(_) | M::TerminalAttached(_) | M::TerminalGone(_) | M::News(_) | M::PluginBundles(_) | M::Toast(_)) {
            return wrong(format_args!("only the engine says {}", message["type"]));
        }
        self.let_in(link)?;
        self.desk.does(|cx| cx.send(link, made));
        Ok(())
    }
    /// This agent's program runs: what it reports and waits for is the core's own from now on.
    pub fn runs(&mut self, agent: AgentId) {
        let known = Known { tab: Some(TabId::here(agent.local)), session: None, placement: Placement::Host, account: None, folder: None, title: None };
        let new = New { role: AgentRole::TabAgent, harness: "pi".parse().expect("it is one"), parent: None, reporter: Reporter::Link, answers: false, known };
        self.desk.does(|cx| activity::comes(cx, agent, new));
        self.desk.does(|cx| activity::began(cx, agent, ChildKey::new(agent.local.get()).expect("from 1 on")));
    }
    /// Something happened that this agent is to be told, by whichever way is open for it.
    pub fn tell(&mut self, agent: AgentId, news: &Value, quiet: bool) -> Made<()> {
        let news: NewsItem = read(news)?;
        self.desk.does(|cx| activity::tell(cx, agent, news, if quiet { Voice::Quiet } else { Voice::Wakes }));
        Ok(())
    }
    /// An integration is asked something. `n`: for its answer (`Tells`).
    pub fn asks(&mut self, link: LinkId, n: u32, what: &Value) -> Made<()> {
        let what: CallWhat = read(what)?;
        self.let_in(link)?;
        self.desk.tries(|cx| cx.begin(on::call(Some(link), what), Answered(n))).or_else(|why| wrong(why.message()))
    }
    /// Something that a domain tells whoever listens.
    pub fn happens(&mut self, what: &Value) -> Made<()> {
        match read(what)? {
            Happened::Command(_) => wrong("the engine itself says that a command was done"),
            what => {
                self.desk.does(|cx| cx.happened(what));
                Ok(())
            }
        }
    }
    pub fn end_link(&mut self, link: LinkId, why: Refusal) -> Made<()> {
        self.let_in(link)?;
        self.desk.does(|cx| cx.end_link(link, why));
        Ok(())
    }
    fn let_in(&self, link: LinkId) -> Made<()> {
        let is_in = self.desk.model().engine.links().any(|(id, _)| *id == link);
        if is_in { Ok(()) } else { wrong(format_args!("nobody was let in on link {}", link.0)) }
    }
}

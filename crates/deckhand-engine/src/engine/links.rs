//! Who is connected, and what each run of a client was told. A link that is lost costs nothing: the client comes back with
//! a new one, says which answers it has, and is sent the others.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::Integration,
    bridge::{self, AppHello},
    caller::Caller,
    command::{CommandName, desk::Done},
    error::{ErrorCode, Refusal},
    hello::{Again, Client as Kind, ClientRun, CoreInfo, FirstMessage, Hello, Welcome, read_hello},
    id::{AgentId, ClientId, RequestId, StoreEpoch, TabId},
    json::Typed,
    message::{AppDoor, CallWhat, CloseWindow, CoreMessage, EventsSubscribe},
    number::Count,
    text::{Line, Secret, Sha256},
    view::ViewName,
};

use super::{
    Broken, By, Core, Cx, GivenUp, IfNotStored, Outcome, Own, Ran, Step, Unasked,
    command::Told,
    io::{LinkId, Peer, ProcessId, Signed},
    on,
    requests::new_epoch,
    tokens::{self, Gets, Token},
};
use crate::{
    limits::{ANSWERS_KEPT_BYTES_MAX, ANSWERS_KEPT_MAX, APP_EARLY_BYTES_MAX, CLIENT_WAIT, CLIENTS_AWAY_MAX, CLIENTS_KEPT_MAX, HELLO_WAIT, INBOX_MESSAGES_MAX, LINKS_MAX},
    views,
};

/// Somebody who is connected.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub peer: Peer,
    /// `None` until their hello was accepted. Until then they may ask nothing.
    pub caller: Option<Caller>,
    /// What an agent's integration said of itself.
    pub integration: Option<Integration>,
    /// Which run of a client it is, as its hello said: its own part of its request ids. Without one it can send no commands.
    pub(super) client: Option<u64>,
    /// Of the store when that run came: what its request ids begin with.
    pub(super) epoch: StoreEpoch,
    pub(super) token: Option<Sha256>,
    pub(super) events: Option<EventsSubscribe>,
    /// What it is shown (`Core::shown`), and nothing of that is kept beyond it.
    pub views: Vec<ViewName>,
    /// If `Some`, only these agents' entries are included in `ViewName::Chat`. `None` means all chats.
    pub chat_agents: Option<BTreeSet<AgentId>>,
    /// When it has to have said hello.
    pub(super) until: Option<Moment>,
    /// It is the program of an app tab, and is answered in its own protocol.
    pub app: Option<App>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    /// What it calls itself.
    pub name: Option<Line>,
    /// Of its hello, until that is answered. It asks nothing else, so then it is empty, as v1's was.
    pub(super) id: String,
    /// Its hello can't be answered yet.
    waits: Option<Early>,
}
#[derive(Debug, Clone, PartialEq)]
struct Early {
    token: Secret,
    /// What it has said since.
    lines: Vec<Vec<u8>>,
}
impl Link {
    pub(super) fn new(peer: Peer, epoch: StoreEpoch, until: Moment) -> Self {
        Self { peer, caller: None, integration: None, client: None, epoch, token: None, events: None, views: vec![], chat_agents: None, until: Some(until), app: None }
    }
    /// Which run of a client it is.
    pub fn client(&self) -> Option<ClientId> {
        self.client.map(ClientId)
    }
    /// It said hello as an app, and can't be answered yet.
    pub(super) fn waits(&self) -> bool {
        self.app.as_ref().is_some_and(|app| app.waits.is_some())
    }
    fn early(&mut self) -> Option<&mut Early> {
        self.app.as_mut()?.waits.as_mut()
    }
    pub(super) fn waits_no_more(&mut self) {
        self.app.iter_mut().for_each(|app| app.waits = None);
    }
    /// It was told why, and nothing that it says counts any more. Its `Closed` is still to come.
    pub(super) fn has_ended(&self) -> bool {
        self.caller.is_none() && self.until.is_none()
    }
    /// A command line, or an agent's tools: it has one link, and no other when that is gone.
    fn is_a_program(&self) -> bool {
        self.integration.is_none() && matches!(self.caller, Some(Caller::Agent { .. } | Caller::Script {} | Caller::Sandboxed { .. }))
    }
}

/// For the domains above.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// Their hello was accepted.
    Came(LinkId),
    /// It is shown other views than before (`Link::views`).
    Shows(LinkId),
    /// It is gone. What somebody saw or was told over it ends with it.
    Went(LinkId),
    /// This run of a client doesn't come back any more, over whichever link: what a domain keeps for it goes (`Domain::keeps_for`).
    Left(ClientId),
    /// Purely observational news of a command sent by a job agent (`AgentRole::Job`), whether it ran or was refused.
    JobCommand { agent: AgentId, command: CommandName, refusal: Option<(ErrorCode, String)>, reply: Option<Typed> },
}

impl Own {
    /// Everybody whose hello was accepted.
    pub fn links(&self) -> impl Iterator<Item = (&LinkId, &Link)> {
        self.links.iter().filter(|(_, link)| link.caller.is_some())
    }
    pub fn link_of(&self, client: u64) -> Option<LinkId> {
        self.links().find(|(_, link)| link.client == Some(client)).map(|(id, _)| *id)
    }
    /// This machine's own window: the only one that has tabs in it.
    pub fn window(&self) -> Option<LinkId> {
        self.links().find(|(_, link)| link.caller == Some(Caller::UserHere {})).map(|(id, _)| *id)
    }
}

/// Who somebody is. What they say decides which proof is looked at, and nothing else.
fn who(cx: &mut Cx<'_>, peer: &Peer, hello: &Hello) -> Result<(Caller, Option<Sha256>), Refusal> {
    let refuse = |code, why: &str| Err(Refusal::new(code, why));
    let (token, fits): (_, fn(&Caller) -> bool) = match (&hello.client, peer) {
        (Kind::Window(window), Peer::Program { ours, .. }) => {
            let known = cx.model.engine.setup.get(&()).is_some_and(|setup| setup.window == tokens::hash(&window.token));
            return match (known, ours) {
                (true, Some(_)) => Ok((Caller::UserHere {}, None)),
                (true, None) => refuse(ErrorCode::NotDeckhand, "Only Deckhand's own window can be its window."),
                _ => refuse(ErrorCode::UnknownToken, "This isn't the token of this Deckhand's window."),
            };
        }
        (Kind::Browser(browser), Peer::Browser { device }) => {
            return (cx.model.above().browsers.lets_in)(cx.model, device, &browser.key).map(|()| (Caller::UserInBrowser { device: device.clone() }, None));
        }
        (Kind::Machine(it), Peer::Machine { machine }) if it.machine == *machine => {
            return (cx.model.above().machines.lets_in)(cx.model, *machine).map(|()| (Caller::UserElsewhere { machine: *machine }, None));
        }
        (Kind::Program(it), _) => (&it.token, |caller| matches!(caller, Caller::Agent { .. } | Caller::Script {} | Caller::Sandboxed { .. })),
        (Kind::Integration(it), _) => (&it.token, |caller| matches!(caller, Caller::Agent { .. })),
        (Kind::Plugin(it), _) => (&it.token, |caller| matches!(caller, Caller::Plugin { .. })),
        _ => return refuse(ErrorCode::NotDeckhand, "A client of this kind can't connect this way."),
    };
    by_token(cx, peer, token, |caller, gets| {
        let same_package = match (&hello.client, gets) {
            (Kind::Plugin(it), Gets::Plugin { package, .. }) => it.package == *package,
            (Kind::Plugin(_), _) => false,
            _ => true,
        };
        fits(caller) && same_package
    })
    .map(|(caller, hash)| (caller, Some(hash)))
}
/// Whom a token is for, if whoever comes with it may use it now, and for this.
fn by_token(cx: &mut Cx<'_>, peer: &Peer, token: &Secret, fits: impl Fn(&Caller, &Gets) -> bool) -> Result<(Caller, Sha256), Refusal> {
    let hash = tokens::hash(token);
    tokens::look_after(cx, &hash);
    let whose = if let Peer::Program { line, .. } = peer { cx.model.engine.whose(&*cx.io, &hash, Some(line)) } else { None };
    let refusal = |why: &str| Refusal::new(ErrorCode::UnknownToken, why);
    let (caller, gets) = whose.ok_or_else(|| refusal("Deckhand doesn't know this token, or the program it was for has ended."))?;
    if fits(caller, gets) { Ok((caller.clone(), hash)) } else { Err(refusal("This token is for something else.")) }
}

/// What is known of the run that a hello names.
struct Back {
    of: By,
    epoch: StoreEpoch,
    newest: Option<LinkId>,
}
impl Back {
    /// Or only an earlier core knew it. Then its request ids begin anew, and none of its answers are here.
    fn is_of_this_core(&self) -> bool {
        self.newest.is_some()
    }
}
/// Lets somebody in, if they are who they say, and if this run of a client is theirs.
fn accept(cx: &mut Cx<'_>, link: LinkId, hello: &Hello, back: Option<&Back>) -> Result<(), Refusal> {
    let exists = |why: &str| Err(Refusal::new(ErrorCode::AlreadyExists, why));
    let peer = cx.model.engine.links.get(&link).expect("it said this").peer.clone();
    let (caller, token) = who(cx, &peer, hello)?;
    let client = hello.run.map(|run| run.id.0);
    let of = By { caller: caller.clone(), token };
    if let Some(back) = back {
        // (A run is one start of a program, and that has one token. After a start of the core it can have a new one.)
        let same = if back.is_of_this_core() { back.of == of } else { is_theirs(&caller, &back.of.caller) };
        if !same {
            return exists("Another client has this run.");
        }
        if back.newest > Some(link) {
            return exists("This client has opened another link since.");
        }
    }
    if let (Caller::UserHere {}, Peer::Program { line, ours: Some(signed) }) = (&caller, &peer) {
        let this = line.first().ok_or_else(|| Refusal::new(ErrorCode::NotDeckhand, "Nobody can tell which program this is."))?;
        is_new_enough(cx, *signed)?;
        let is_its = |it: &Link| it.caller.as_ref() == Some(&caller) && matches!(&it.peer, Peer::Program { line, .. } if line.first() == Some(this));
        if cx.model.engine.links().any(|(id, it)| *id > link && is_its(it)) {
            return exists("This client has opened another link since.");
        }
        is_the_window(cx, *this)?;
        raise_floor(cx, *signed);
    }
    let own = &mut cx.model.engine;
    // One window, and one link for each run of a client.
    let is_older = |it: &Link| client.is_some() && it.client == client || caller == (Caller::UserHere {}) && it.caller.as_ref() == Some(&caller);
    let older: Vec<_> = own.links().filter(|(_, it)| is_older(it)).map(|(id, _)| *id).collect();
    let epoch = back.filter(|back| back.is_of_this_core()).map_or_else(|| own.epoch(), |back| back.epoch);
    let it = own.links.change(&link).expect("just seen");
    (it.caller, it.token, it.until, it.client, it.epoch) = (Some(caller), token, None, client, epoch);
    if let Kind::Integration(of) = &hello.client {
        it.integration = Some(of.integration.clone());
    }
    let why = Refusal::new(ErrorCode::AlreadyExists, "This client has opened another link since.");
    older.into_iter().for_each(|link| cx.end_link(link, why.clone()));
    Ok(())
}

/// An older window may not understand what a newer one has stored.
fn is_new_enough(cx: &Cx<'_>, signed: Signed) -> Result<(), Refusal> {
    let own = &cx.model.engine;
    let floor = own.window_floor.get(&()).copied().unwrap_or_default();
    // (one that only a later Deckhand can read is above every window that this one knows)
    let is_unread = own.window_floor.unread().next().is_some();
    if floor.allows(signed.version) && !is_unread { Ok(()) } else { Err(Refusal::new(ErrorCode::WindowTooOld, "This Deckhand is older than the one last used with these sessions.")) }
}
fn raise_floor(cx: &mut Cx<'_>, signed: Signed) {
    let own = &mut cx.model.engine;
    let floor = own.window_floor.get(&()).copied().unwrap_or_default();
    if floor.raised(signed.version) != floor {
        own.window_floor.insert((), floor.raised(signed.version));
    }
}

/// There is one window, and it is the newer one. The older is told to close, and can't come back to push the newer one out
/// again. One that only lost its link is the same program, and none of this is said to it.
fn is_the_window(cx: &mut Cx<'_>, this: ProcessId) -> Result<(), Refusal> {
    let age = |of: ProcessId| (of.started, of.pid);
    let Some(last) = cx.model.engine.window_is.insert((), this).filter(|last| *last != this) else { return Ok(()) };
    if age(last) > age(this) && cx.runs(last) {
        cx.model.engine.window_is.insert((), last);
        return Err(Refusal::new(ErrorCode::AlreadyExists, "Another window of Deckhand has been opened since."));
    }
    let why = Line::new("Another window of Deckhand was opened.").expect("a line");
    // (without a link it hears of it when it comes back)
    let _ = cx.begin(on::call(None, CallWhat::CloseWindow(CloseWindow { why })), Closes);
    Ok(())
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Closes;
impl Step for Closes {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Closes {}

pub(super) fn no_window() -> Refusal {
    Refusal::new(ErrorCode::NoWindow, "Deckhand's window isn't open.")
}

/// Whether what an earlier run of the core did for `by` is this caller's: a machine speaks for its agents and plugin calls.
fn is_theirs(caller: &Caller, by: &Caller) -> bool {
    match (caller, by) {
        (Caller::UserElsewhere { machine }, Caller::Agent { agent, .. }) => agent.machine == Some(*machine),
        (Caller::UserElsewhere { machine }, Caller::Plugin { plugin }) => plugin.machine == Some(*machine),
        _ => caller == by,
    }
}

impl Core {
    /// The plugin executes here, but its request belongs to the authenticated machine's run.
    pub(super) fn scope_plugin(&self, client: u64, by: &mut Caller) {
        if let Caller::Plugin { plugin } = by
            && let Some(Caller::UserElsewhere { machine }) = self.clients.0.get(&client).map(|it| &it.of.caller)
        {
            plugin.machine = Some(*machine);
        }
    }

    pub(super) fn opened(&mut self, link: LinkId, peer: Peer) -> Ran {
        if self.model.engine.links.len() >= LINKS_MAX {
            self.cut(link, Refusal::new(ErrorCode::TooManyLinks, "Too many clients are connected to Deckhand."));
            return Ok(());
        }
        self.news(None, |cx| {
            let (until, own) = (cx.now().mono.after(HELLO_WAIT), &mut cx.model.engine);
            let epoch = own.epoch();
            assert!(own.links.insert(link, Link::new(peer, epoch, until)).is_none(), "no number is used again");
        })
    }
    pub(super) fn end_link(&mut self, link: LinkId, why: Refusal) -> Ran {
        self.news(None, |cx| cx.end_link(link, why))
    }

    pub(super) fn hello(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let (protocol, hello) = match read_hello(bytes) {
            FirstMessage::Hello { protocol, hello } => (protocol, hello),
            FirstMessage::App { id, hello } => return self.app_came(link, id, hello),
            FirstMessage::Refuse(refused) => return self.end_link(link, refused.refusal),
        };
        let back = hello.run.and_then(|run| self.clients.0.get(&run.id.0)).map(|it| Back { of: it.of.clone(), epoch: it.epoch, newest: it.newest });
        let unit = self.attempt(None, None, IfNotStored::Owed, |cx| {
            match accept(cx, link, &hello, back.as_ref()) {
                Ok(()) => cx.tell(News::Came(link)),
                Err(why) => cx.end_link(link, why),
            }
            Ok(Told::Later)
        })?;
        // (first of all it is welcomed, whatever a domain has for it)
        let gone = self.welcomes(link, protocol, hello.run, back.as_ref());
        self.leave(unit, None);
        self.let_go(&gone)
    }
    /// The welcome, and the answers that come again. Which of them needn't be kept any longer.
    fn welcomes(&mut self, link: LinkId, protocol: u16, run: Option<ClientRun>, back: Option<&Back>) -> Vec<RequestId> {
        let Some((of, epoch)) = self.model.engine.links.get(&link).and_then(|link| Some((By { caller: link.caller.clone()?, token: link.token }, link.epoch))) else { return vec![] };
        let (mut again, mut messages, mut gone) = (None, vec![], vec![]);
        if let Some(ClientRun { id, received }) = run {
            let client = self.clients.0.entry(id.0).or_insert_with(|| Client::new(of.clone(), epoch));
            // (they stay as they were, unless only an earlier core knew it)
            (client.of, client.epoch) = (of.clone(), epoch);
            (client.newest, client.until) = (Some(link), None);
            if back.is_some_and(Back::is_of_this_core) {
                let (from, kept) = client.again(received);
                (again, messages) = (Some(from), kept.cloned().collect());
                gone = client.drop_until(received);
            }
        }
        let welcome = self.welcome(protocol, of.caller, epoch, again);
        self.send(link, CoreMessage::Welcome(welcome));
        messages.iter().for_each(|message: &Arc<[u8]>| self.send_bytes(link, message.to_vec()));
        gone
    }
    fn welcome(&self, protocol: u16, caller: Caller, epoch: StoreEpoch, again: Option<Again>) -> Welcome {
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
        let commands = views::offered(&self.model, &caller);
        Welcome { protocol, core, store_epoch: epoch, caller, commands, again }
    }

    /// The program of an app tab says hello. `let_apps_in` answers it, at the end of this turn or of a later one.
    fn app_came(&mut self, link: LinkId, id: String, hello: Result<AppHello, Refusal>) -> Ran {
        self.news(None, |cx| {
            let it = cx.model.engine.links.change(&link).expect("it said this");
            let app = it.app.insert(App { name: None, id, waits: None });
            match hello {
                Ok(AppHello { token, app: name }) => (app.name, app.waits) = (name, Some(Early { token, lines: vec![] })),
                Err(why) => cx.end_link(link, why),
            }
        })
    }
    /// It needn't wait for the answer before it goes on. What it says meanwhile is heard after that.
    pub(super) fn app_goes_on(&mut self, link: LinkId, line: &[u8]) -> Ran {
        self.news(None, |cx| {
            let lines = &mut cx.model.engine.links.change(&link).and_then(Link::early).expect("it waits").lines;
            if lines.len() < INBOX_MESSAGES_MAX && lines.iter().map(Vec::len).sum::<usize>() + line.len() <= APP_EARLY_BYTES_MAX {
                lines.push(line.to_vec());
            } else {
                cx.end_link(link, Refusal::new(ErrorCode::QueueFull, "This app said too much before its hello was answered."));
            }
        })
    }
    /// Answers the hello of every app that has waited long enough: its window has said by now which program it is and where it
    /// draws, or nobody knows its token. Whether there were any.
    pub(super) fn let_apps_in(&mut self) -> Result<bool, Broken> {
        let waiting = self.model.engine.links.iter().filter_map(|(link, it)| Some((*link, it.app.as_ref()?.waits.as_ref()?)));
        let now: Vec<_> = waiting.filter_map(|(link, early)| Some((link, early.clone(), self.door(&early.token)?))).collect();
        for (link, Early { token, lines }, door) in &now {
            let mut welcome = None;
            let unit = self.attempt(None, None, IfNotStored::Owed, |cx| {
                let peer = cx.model.engine.links.get(link).expect("it waits").peer.clone();
                match by_token(cx, &peer, token, |caller, _| matches!(caller, Caller::App { .. })) {
                    Ok((caller, hash)) => {
                        let it = cx.model.engine.links.change(link).expect("it waits");
                        let app = it.app.as_mut().expect("it is one");
                        app.waits = None;
                        let (tab, door) = door.as_ref().expect("an app's token has a tab");
                        welcome = Some(bridge::welcome(&std::mem::take(&mut app.id), tab.local.get(), token, door));
                        (it.caller, it.token, it.until) = (Some(caller), Some(hash), None);
                        cx.tell(News::Came(*link));
                    }
                    Err(why) => cx.end_link(*link, why),
                }
                Ok(Told::Later)
            })?;
            // (first of all, whatever a domain has for it)
            welcome.into_iter().for_each(|welcome| self.send_bytes(*link, welcome));
            self.leave(unit, None);
            for line in lines {
                self.said(*link, line)?;
            }
        }
        Ok(!now.is_empty())
    }
    /// Where whoever has this token draws. `None`: that, or which program it is for, isn't known yet. `Some(None)`: it is no
    /// app's, and waits for nothing.
    fn door(&self, token: &Secret) -> Option<Option<(TabId, AppDoor)>> {
        let token = tokens::get(&self.model, &tokens::hash(token));
        let Some(Token { caller: Caller::App { tab }, good, .. }) = token else { return Some(None) };
        (self.model.above().apps.door)(&self.model, *tab).filter(|_| !good.is_for_nobody_yet()).map(|door| Some((*tab, door)))
    }

    pub(super) fn client_of(&self, link: LinkId) -> Option<u64> {
        self.model.engine.links.get(&link)?.client
    }

    pub(super) fn closed(&mut self, link: LinkId, by_them: bool) -> Ran {
        self.hide(link);
        let Some(it) = self.model.engine.links.get(&link).cloned() else { return Ok(()) };
        let gone = if it.caller == Some(Caller::UserHere {}) { no_window() } else { Refusal::new(ErrorCode::Gone, "Whoever was to do this isn't connected any more.") };
        for wait in self.life.on_link(link) {
            self.stop(wait, gone.clone());
        }
        self.news(None, |cx| {
            cx.model.engine.links.remove(&link);
            if it.caller.is_some() {
                cx.tell(News::Went(link));
            }
        })?;
        // (its client can have another link by now)
        let Some(client) = it.client.filter(|client| self.model.engine.link_of(*client).is_none()) else { return Ok(()) };
        // A program that hung up has ended, and nobody is there for its answer: what it only waited for ends with it. Not if the
        // link was closed on this side, for then it can come back. And not a job, nor a question to the user: a tool gives a
        // command line up long before they are back at the desk, and their yes still does it.
        if by_them && it.is_a_program() {
            let now = self.io.now().mono;
            for (id, wait) in self.life.only_waited_for_by(client) {
                self.life.cancel(id, GivenUp::Unheard, now, &mut *self.io);
                self.life.stop(wait, GivenUp::Unheard.into(), now, &mut *self.io);
            }
        }
        if !self.has_something_for(client) {
            return self.forget([client].into());
        }
        if let Some(client) = self.clients.0.get_mut(&client) {
            client.until = Some(self.io.now().mono.after(CLIENT_WAIT));
        }
        self.forget_too_many()
    }
    /// Whether a client would find anything if it came back, or could ask what became of anything. Most don't: a CLI has its
    /// answer, and ends. (What whoever has views gets anew is newer than all that it had: `Core::last_rev`.)
    fn has_something_for(&self, client: u64) -> bool {
        self.clients.0.get(&client).is_some_and(|it| !it.kept.is_empty()) || self.model.keeps_for(ClientId(client)) || self.life.of_client(client).next().is_some()
    }
    /// The oldest of those that are away go as if their hour were over.
    pub(super) fn forget_too_many(&mut self) -> Ran {
        let mut away: Vec<_> = self.clients.0.iter().filter_map(|(client, it)| Some((it.until?, *client))).collect();
        away.sort_unstable();
        let too_many = away.len().saturating_sub(CLIENTS_AWAY_MAX);
        self.forget(away[..too_many].iter().map(|(_, client)| *client).collect())
    }
    /// Disposes of client runs whose callers were permanently revoked, immediately sending `links::News::Left`.
    pub(super) fn forget_callers(&mut self) -> Result<bool, Broken> {
        let callers = std::mem::take(&mut self.forgotten);
        if callers.is_empty() {
            return Ok(false);
        }
        let gone: BTreeSet<u64> = self.clients.0.iter().filter(|(id, client)| callers.contains(&client.of.caller) && self.model.engine.link_of(**id).is_none()).map(|(id, _)| *id).collect();
        if gone.is_empty() {
            return Ok(false);
        }
        self.forget(gone)?;
        Ok(true)
    }
    /// These runs of clients don't come back. Their questions go, what they wait for ends, and their answers aren't kept.
    pub(super) fn forget(&mut self, gone: BTreeSet<u64>) -> Ran {
        if gone.is_empty() {
            return Ok(());
        }
        self.clients.0.retain(|client, _| !gone.contains(client));
        let back: BTreeSet<_> = self.clients.0.keys().copied().collect();
        self.news(None, |cx| {
            let theirs: Vec<_> = cx.life.requests().map(|(id, _)| *id).filter(|id| gone.contains(&id.client)).collect();
            theirs.into_iter().for_each(|id| cx.cancel(id, GivenUp::Unheard));
            gone.iter().for_each(|client| cx.tell(News::Left(ClientId(*client))));
            let own = &mut cx.model.engine;
            let over: Vec<_> = own.requests.iter().filter(|(id, _)| gone.contains(&id.client)).map(|(id, _)| *id).collect();
            own.let_go(&over);
            if own.let_go.len() > CLIENTS_KEPT_MAX {
                new_epoch(cx, |client| back.contains(&client));
            }
        })
    }
}

/// What is kept of a request that is over, or was answered before that.
struct Kept {
    of: RequestId,
    /// It was sent, and is kept until the client says that it has it. `None`: an earlier run of the core gave it, and what the
    /// store has of the request is all that is left.
    answer: Option<(Count, Arc<[u8]>)>,
}
impl Kept {
    fn serial(&self) -> Option<Count> {
        self.answer.as_ref().map(|(serial, _)| *serial)
    }
    fn bytes(&self) -> usize {
        self.answer.as_ref().map_or(0, |(_, message)| message.len())
    }
}
/// One run of a client. It is there from its first hello until `CLIENT_WAIT` after its last link, if it has anything to come
/// back for.
pub(super) struct Client {
    of: By,
    /// Of the store when it came: its ids have it, also if the store began a new one meanwhile.
    pub epoch: StoreEpoch,
    /// The one of its links that was opened last, also when that is gone: no older one is let in any more. `None`: it asked
    /// something of an earlier run of the core, and hasn't come back. All that is known of it is in the store.
    newest: Option<LinkId>,
    /// Without a link: how long it can still come back.
    pub until: Option<Moment>,
    serial: Count,
    /// The oldest first, so those of an earlier run of the core come before all others. What the store has of a request that
    /// is over stands in here, and goes with it.
    kept: VecDeque<Kept>,
    bytes: usize,
}
#[derive(Default)]
pub(super) struct Clients(pub BTreeMap<u64, Client>);

fn after(count: Count) -> Count {
    Count::new(count.get() + 1).expect("nobody counts that far")
}

impl Client {
    fn new(of: By, epoch: StoreEpoch) -> Self {
        Self { of, epoch, newest: None, until: None, serial: Count::default(), kept: VecDeque::new(), bytes: 0 }
    }
    pub fn from_before(caller: Caller, epoch: StoreEpoch, until: Moment) -> Self {
        Self { until: Some(until), ..Self::new(By { caller, token: None }, epoch) }
    }
    /// The next answer's number.
    pub fn next(&mut self) -> Count {
        self.serial = after(self.serial);
        self.serial
    }
    pub fn keep(&mut self, of: RequestId, message: &[u8]) {
        // (from now on this stands for what was there from before)
        self.kept.retain(|kept| kept.of != of || kept.answer.is_some());
        self.bytes += message.len();
        self.kept.push_back(Kept { of, answer: Some((self.serial, message.into())) });
    }
    pub fn keep_from_before(&mut self, of: RequestId) {
        assert!(self.serial == Count::default(), "an earlier run of the core has answered before this one");
        self.kept.push_back(Kept { of, answer: None });
    }
    pub fn keeps(&self, of: RequestId) -> bool {
        self.kept.iter().any(|kept| kept.of == of)
    }
    /// The requests of which nothing needs to be kept any longer: those whose answers arrived, up to this serial, and the
    /// oldest of too many.
    pub fn drop_until(&mut self, serial: Count) -> Vec<RequestId> {
        // (one from before isn't among those that arrived: only the store has it)
        let [before, arrived] = [None, Some(serial)].map(|last| self.kept.partition_point(|kept| kept.serial() <= last));
        let mut gone: Vec<_> = self.kept.drain(before..arrived).collect();
        self.bytes -= gone.iter().map(Kept::bytes).sum::<usize>();
        while self.has_too_many() {
            let first = self.kept.pop_front().expect("they are too many");
            self.bytes -= first.bytes();
            gone.push(first);
        }
        gone.into_iter().map(|kept| kept.of).filter(|of| !self.keeps(*of)).collect()
    }
    pub fn has_too_many(&self) -> bool {
        self.kept.len() > ANSWERS_KEPT_MAX || self.bytes > ANSWERS_KEPT_BYTES_MAX
    }
    /// What comes again on a new link, of a client that has the answers up to `received`.
    pub fn again(&self, received: Count) -> (Again, impl Iterator<Item = &Arc<[u8]>>) {
        let first = self.kept.iter().find_map(Kept::serial).map_or(self.serial, |first| Count::new(first.get() - 1).expect("one less"));
        let after = first.max(received).min(self.serial);
        let messages = self.kept.iter().filter_map(|kept| kept.answer.as_ref()).filter(move |(serial, _)| *serial > after);
        (Again { after, up_to: self.serial }, messages.map(|(_, message)| message))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    pub fn the_oldest_answers_go_when_all_are_too_large() {
        let mut client = Client::new(By { caller: Caller::Script {}, token: None }, StoreEpoch(1));
        let id = |seq: u64| RequestId { epoch: StoreEpoch(1), client: 1, seq: seq.into() };
        for seq in 1..=3 {
            client.next();
            client.keep(id(seq), &vec![0; ANSWERS_KEPT_BYTES_MAX / 2]);
        }
        assert!(client.has_too_many());
        assert_eq!(client.drop_until(Count::default()), [id(1)]);
        assert!(!client.has_too_many());
        let (again, rest) = client.again(Count::default());
        assert_eq!((again, rest.count()), (Again { after: 1.into(), up_to: 3.into() }, 2));
    }

    /// `pending` and the end of a request are two answers. Whoever has only the first needs the record still.
    #[test]
    fn a_request_is_let_go_with_its_last_answer() {
        let mut client = Client::new(By { caller: Caller::Script {}, token: None }, StoreEpoch(1));
        let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
        for _ in 0..2 {
            client.next();
            client.keep(id, b"x");
        }
        assert_eq!((client.drop_until(1.into()), client.drop_until(2.into())), (vec![], vec![id]));
    }

    /// Whoever says which answers it has speaks of this core's. Of too many those from before go first.
    #[test]
    fn what_an_earlier_core_answered_stays_until_there_is_too_much() {
        let mut client = Client::from_before(Caller::Script {}, StoreEpoch(1), Moment(0));
        let id = |seq: u64| RequestId { epoch: StoreEpoch(1), client: 1, seq: seq.into() };
        [1, 2].iter().for_each(|seq| client.keep_from_before(id(*seq)));
        client.next();
        client.keep(id(3), b"x");
        assert_eq!((client.drop_until(1.into()), client.keeps(id(1)), client.again(Count::default()).0), (vec![id(3)], true, Again { after: 1.into(), up_to: 1.into() }));
        for seq in 4..=ANSWERS_KEPT_MAX as u64 + 2 {
            client.next();
            client.keep(id(seq), b"x");
        }
        assert_eq!((client.drop_until(1.into()), client.keeps(id(2))), (vec![id(1)], true));
        // Once it is said again, it goes like every other answer.
        let said = client.next();
        client.keep(id(2), b"x");
        assert_eq!(client.drop_until(said).last(), Some(&id(2)));
    }
}

//! Who is connected, and what each run of a client was told. A link that is lost costs nothing: the client comes back with
//! a new one, says which answers it has, and is sent the others.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::Arc,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::Integration,
    caller::Caller,
    command::{CommandName, desk::Done},
    error::{ErrorCode, Refusal},
    hello::{Client as Kind, CoreInfo, FirstMessage, Hello, Refused, Welcome, read_hello},
    id::{RequestId, StoreEpoch},
    message::{CallWhat, CloseWindow, CoreMessage, EventsSubscribe, write},
    number::Count,
    text::{Line, Sha256},
    version::{OrNew, PROTOCOL},
};

use super::{
    Core, Cx, Outcome, Own, Ran, Step, Unasked,
    io::{LinkId, Peer, ProcessId, Signed},
    on,
    requests::new_epoch,
    tokens::{self, Gets},
};
use crate::{
    limits::{ANSWERS_KEPT_BYTES_MAX, ANSWERS_KEPT_MAX, CLIENT_WAIT, CLIENTS_AWAY_MAX, CLIENTS_KEPT_MAX, HELLO_WAIT, LINKS_MAX},
    machines, tabhost,
    views::Shown,
    web,
};

/// Somebody who is connected.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub peer: Peer,
    /// `None` until their hello was accepted. Until then they may ask nothing.
    pub caller: Option<Caller>,
    /// What an agent's integration said of itself.
    pub integration: Option<Integration>,
    /// Which run of a client it is, once it is known: its own part of its request ids.
    pub(super) client: Option<u64>,
    /// Of the store when that client came.
    pub(super) epoch: StoreEpoch,
    pub(super) token: Option<Sha256>,
    pub(super) events: Option<EventsSubscribe>,
    /// When it has to have said hello.
    pub(super) until: Option<Moment>,
}
impl Link {
    pub(super) fn new(peer: Peer, epoch: StoreEpoch, until: Moment) -> Self {
        Self { peer, caller: None, integration: None, client: None, epoch, token: None, events: None, until: Some(until) }
    }
    /// A command line, or an agent's tools: it has one link, and no other when that is gone.
    fn is_a_program(&self) -> bool {
        self.integration.is_none() && matches!(self.caller, Some(Caller::Agent { .. } | Caller::Script {} | Caller::Sandboxed { .. }))
    }
}

/// For the domains above.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Their hello was accepted.
    Came(LinkId),
    /// It is gone. What somebody saw or was told over it ends with it.
    Went(LinkId),
}

impl Own {
    /// Everybody whose hello was accepted.
    pub fn links(&self) -> impl Iterator<Item = (&LinkId, &Link)> {
        self.links.iter().filter(|(_, link)| link.caller.is_some())
    }
    pub(super) fn link_of(&self, client: u64) -> Option<LinkId> {
        self.links().find(|(_, link)| link.client == Some(client)).map(|(id, _)| *id)
    }
    /// This machine's own window: the only one that has tabs in it.
    pub fn window(&self) -> Option<LinkId> {
        self.links().find(|(_, link)| link.caller == Some(Caller::UserHere {})).map(|(id, _)| *id)
    }
}

/// Who somebody is. What they say decides which proof is looked at, and nothing else.
pub(super) fn who(cx: &Cx<'_>, peer: &Peer, hello: &Hello) -> Result<(Caller, Option<Sha256>), Refusal> {
    let own = &cx.model.engine;
    let refuse = |code, why: &str| Err(Refusal::new(code, why));
    let (token, fits): (_, fn(&Caller) -> bool) = match (&hello.client, peer) {
        (Kind::Window(window), Peer::Program { ours, .. }) => {
            let known = own.setup.get(&()).is_some_and(|setup| setup.window == tokens::hash(&window.token));
            return match (known, ours) {
                (true, Some(_)) => Ok((Caller::UserHere {}, None)),
                (true, None) => refuse(ErrorCode::NotDeckhand, "Only Deckhand's own window can be its window."),
                _ => refuse(ErrorCode::UnknownToken, "This isn't the token of this Deckhand's window."),
            };
        }
        (Kind::Browser(browser), Peer::Browser { device }) => return web::lets_in(cx.model, device, &browser.key).map(|()| (Caller::UserInBrowser { device: device.clone() }, None)),
        (Kind::Machine(it), Peer::Machine { machine }) if it.machine == *machine => return machines::lets_in(cx.model, *machine).map(|()| (Caller::UserElsewhere { machine: *machine }, None)),
        (Kind::Program(it), _) => (&it.token, |caller| matches!(caller, Caller::Agent { .. } | Caller::Script {} | Caller::Sandboxed { .. })),
        (Kind::Integration(it), _) => (&it.token, |caller| matches!(caller, Caller::Agent { .. })),
        (Kind::Plugin(it), _) => (&it.token, |caller| matches!(caller, Caller::Plugin { .. })),
        (Kind::App(it), _) => (&it.token, |caller| matches!(caller, Caller::App { .. })),
        _ => return refuse(ErrorCode::NotDeckhand, "A client of this kind can't connect this way."),
    };
    let (hash, token) = own.token(cx, token, peer)?;
    let same_package = match (&hello.client, &token.gets) {
        (Kind::Plugin(it), Gets::Plugin { package, .. }) => it.package == *package,
        (Kind::Plugin(_), _) => false,
        _ => true,
    };
    if fits(&token.caller) && same_package { Ok((token.caller.clone(), Some(hash))) } else { refuse(ErrorCode::UnknownToken, "This token is for something else.") }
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
    let (caller, token) = who(cx, &peer, hello)?;
    if let (Caller::UserHere {}, Peer::Program { line, ours: Some(signed) }) = (&caller, &peer) {
        let this = line.first().ok_or_else(|| Refusal::new(ErrorCode::NotDeckhand, "Nobody can tell which program this is."))?;
        is_new_enough(cx, *signed)?;
        is_the_window(cx, *this)?;
        raise_floor(cx, *signed);
    }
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
struct Closes;
impl Step for Closes {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Closes {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

pub(super) fn no_window() -> Refusal {
    Refusal::new(ErrorCode::NoWindow, "Deckhand's window isn't open.")
}

/// Whether what an earlier run of the core did for `by` is this caller's: a machine speaks for its agents.
fn is_theirs(caller: &Caller, by: &Caller) -> bool {
    caller == by || matches!((caller, by), (Caller::UserElsewhere { machine }, Caller::Agent { agent, .. }) if agent.machine == Some(*machine))
}

impl Core {
    pub(super) fn opened(&mut self, link: LinkId, peer: Peer) -> Ran {
        if self.model.engine.links.len() >= LINKS_MAX {
            self.refuse_link(link, Refusal::new(ErrorCode::TooManyLinks, "Too many clients are connected to Deckhand."));
            return Ok(());
        }
        self.news(None, |cx| {
            let until = cx.now().mono.after(HELLO_WAIT);
            let epoch = cx.model.engine.epoch();
            cx.model.engine.links.insert(link, Link::new(peer, epoch, until));
        })
    }
    fn refuse_link(&mut self, link: LinkId, refusal: Refusal) {
        let _ = self.io.send(link, write(&CoreMessage::Refused(Refused { protocol: PROTOCOL, refusal })));
        self.io.drop_link(link);
    }

    pub(super) fn hello(&mut self, link: LinkId, bytes: &[u8]) -> Ran {
        let (protocol, hello) = match read_hello(bytes) {
            FirstMessage::Hello { protocol, hello } => (protocol, hello),
            FirstMessage::Refuse(refused) => {
                self.refuse_link(link, refused.refusal);
                return Ok(());
            }
        };
        let mut refused = None;
        let back = self.back(&hello);
        self.news(None, |cx| match accept(cx, link, &hello, back.as_ref()) {
            Ok(()) => cx.tell(News::Came(link)),
            Err(refusal) => refused = Some(refusal),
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
        self.send(link, CoreMessage::Welcome(welcome));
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

    pub(super) fn client_of(&self, link: LinkId) -> Option<u64> {
        self.model.engine.links.get(&link)?.client
    }
    pub(super) fn keep_rev(&mut self, link: LinkId) {
        let rev = self.shown.get(&link).map(Shown::rev);
        if let Some(client) = self.client_of(link).and_then(|client| self.clients.0.get_mut(&client)) {
            client.rev = rev.unwrap_or(client.rev);
        }
    }
    /// Whether this request can be this client's. One link is of one run of a client, and nobody takes another's.
    pub(super) fn knows_client(&mut self, link: LinkId, caller: &Caller, id: RequestId) -> bool {
        let rev = self.shown.get(&link).map(Shown::rev).unwrap_or_default();
        let Some(it) = self.model.engine.links.get(&link) else { return false };
        if let Some(client) = it.client {
            return client == id.client;
        }
        let epoch = it.epoch;
        let before = match self.clients.0.get_mut(&id.client) {
            Some(it) if !it.is_from_before || !is_theirs(caller, &it.caller) => return false,
            Some(it) => std::mem::take(&mut it.before),
            None => VecDeque::new(),
        };
        self.clients.0.insert(id.client, Client { before, ..Client::new(caller.clone(), epoch, rev) });
        // (no unit: nothing of it is stored, and no view shows it)
        self.model.engine.links.change(&link).expect("just seen").client = Some(id.client);
        self.model.settle();
        true
    }

    pub(super) fn closed(&mut self, link: LinkId, by_them: bool) -> Ran {
        self.keep_rev(link);
        self.shown.remove(&link);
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
            let (gone, now) = (Refusal::new(ErrorCode::Cancelled, "Whoever asked for it is gone."), self.io.now().mono);
            for (id, wait) in self.life.only_waited_for_by(client) {
                self.life.cancel(id, gone.clone(), now, &mut *self.io);
                self.life.stop(wait, gone.clone(), now, &mut *self.io);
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
    /// Whether a client would find anything if it came back. Most don't: a CLI has its answer, and ends.
    fn has_something_for(&self, client: u64) -> bool {
        self.clients.0.get(&client).is_some_and(|it| !it.kept.is_empty() || it.rev > Count::default()) || self.life.of_client(client).next().is_some()
    }
    /// The oldest of those that are away go as if their hour were over.
    pub(super) fn forget_too_many(&mut self) -> Ran {
        let mut away: Vec<_> = self.clients.0.iter().filter_map(|(client, it)| Some((it.until?, *client))).collect();
        away.sort_unstable();
        let too_many = away.len().saturating_sub(CLIENTS_AWAY_MAX);
        self.forget(away[..too_many].iter().map(|(_, client)| *client).collect())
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
            theirs.into_iter().for_each(|id| cx.cancel(id, Refusal::new(ErrorCode::Cancelled, "Whoever asked for it is gone.")));
            let own = &mut cx.model.engine;
            let over: Vec<_> = own.requests.iter().filter(|(id, _)| gone.contains(&id.client)).map(|(id, _)| *id).collect();
            own.let_go(&over);
            if own.let_go.len() > CLIENTS_KEPT_MAX {
                // Whoever is connected and hasn't said which client it is can be one of the forgotten: it has to come anew.
                let nobody: Vec<_> = own.links().filter(|(_, link)| link.client.is_none()).map(|(id, _)| *id).collect();
                nobody.into_iter().for_each(|link| cx.drop_link(link));
                new_epoch(cx, |client| back.contains(&client));
            }
        })
    }
}

/// An answer that was sent, until the client says that it has it.
struct Kept {
    serial: Count,
    of: RequestId,
    message: Arc<[u8]>,
}
/// One run of a client. It is there from its first request until `CLIENT_WAIT` after its last link, if it has anything to
/// come back for.
pub(super) struct Client {
    pub caller: Caller,
    /// Of the store when it came: its ids have it, also if the store began a new one meanwhile.
    pub epoch: StoreEpoch,
    /// It asked something of an earlier run of the core, and hasn't come back. All that is known of it is in the store.
    pub is_from_before: bool,
    /// Without a link: how long it can still come back.
    pub until: Option<Moment>,
    /// The last view revision that one of its links was sent.
    pub rev: Count,
    serial: Count,
    /// What the store still has of its requests to an earlier run of the core. They are the oldest.
    pub before: VecDeque<RequestId>,
    kept: VecDeque<Kept>,
    bytes: usize,
}
#[derive(Default)]
pub(super) struct Clients(pub BTreeMap<u64, Client>);

fn after(count: Count) -> Count {
    Count::new(count.get() + 1).expect("nobody counts that far")
}

impl Client {
    pub fn new(caller: Caller, epoch: StoreEpoch, rev: Count) -> Self {
        Self { caller, epoch, is_from_before: false, until: None, rev, serial: Count::default(), before: VecDeque::new(), kept: VecDeque::new(), bytes: 0 }
    }
    pub fn from_before(caller: Caller, epoch: StoreEpoch, until: Moment) -> Self {
        Self { is_from_before: true, until: Some(until), ..Self::new(caller, epoch, Count::default()) }
    }
    /// The next answer's number.
    pub fn next(&mut self) -> Count {
        self.serial = after(self.serial);
        self.serial
    }
    pub fn keep(&mut self, of: RequestId, message: &[u8]) {
        self.bytes += message.len();
        self.kept.push_back(Kept { serial: self.serial, of, message: message.into() });
    }
    /// The requests whose answers needn't be kept: up to this serial, and the oldest of too many.
    pub fn drop_until(&mut self, serial: Count) -> Vec<RequestId> {
        let too_many = (self.before.len() + self.kept.len()).saturating_sub(ANSWERS_KEPT_MAX).min(self.before.len());
        let mut gone: Vec<_> = self.before.drain(..too_many).collect();
        while let Some(first) = self.kept.front()
            && (first.serial <= serial || self.kept.len() > ANSWERS_KEPT_MAX || self.bytes > ANSWERS_KEPT_BYTES_MAX)
        {
            let first = self.kept.pop_front().expect("just seen");
            self.bytes -= first.message.len();
            gone.push(first.of);
        }
        gone.retain(|of| !self.kept.iter().any(|kept| kept.of == *of));
        gone
    }
    pub fn has_too_many(&self) -> bool {
        self.before.len() + self.kept.len() > ANSWERS_KEPT_MAX || self.bytes > ANSWERS_KEPT_BYTES_MAX
    }
    /// What comes again on a new link, and after which serial. If that is later than the client asked for, some are gone,
    /// and it asks what became of those requests.
    pub fn again(&self, received: Count) -> (Count, impl Iterator<Item = &Arc<[u8]>>) {
        let first = self.kept.front().map_or(self.serial, |first| Count::new(first.serial.get() - 1).expect("one less"));
        let from = first.max(received).min(self.serial);
        (from, self.kept.iter().filter(move |kept| kept.serial > from).map(|kept| &kept.message))
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    pub fn the_oldest_answers_go_when_all_are_too_large() {
        let mut client = Client::new(Caller::Script {}, StoreEpoch(1), Count::default());
        let id = |seq: u64| RequestId { epoch: StoreEpoch(1), client: 1, seq: seq.into() };
        for seq in 1..=3 {
            client.next();
            client.keep(id(seq), &vec![0; ANSWERS_KEPT_BYTES_MAX / 2]);
        }
        assert!(client.has_too_many());
        assert_eq!(client.drop_until(Count::default()), [id(1)]);
        assert!(!client.has_too_many());
        let (from, rest) = client.again(Count::default());
        assert_eq!((from, rest.count()), (1.into(), 2));
    }

    /// `pending` and the end of a request are two answers. Whoever has only the first needs the record still.
    #[test]
    fn a_request_is_let_go_with_its_last_answer() {
        let mut client = Client::new(Caller::Script {}, StoreEpoch(1), Count::default());
        let id = RequestId { epoch: StoreEpoch(1), client: 1, seq: 1.into() };
        for _ in 0..2 {
            client.next();
            client.keep(id, b"x");
        }
        assert_eq!((client.drop_until(1.into()), client.drop_until(2.into())), (vec![], vec![id]));
    }
}

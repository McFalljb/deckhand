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
    error::{ErrorCode, Refusal},
    hello::{Client as Kind, Hello},
    id::{RequestId, StoreEpoch},
    message::EventsSubscribe,
    number::Count,
    text::Sha256,
};

use super::{
    Cx, Own,
    io::{LinkId, Peer},
    tokens::{self, Gets},
};
use crate::{
    limits::{ANSWERS_KEPT_BYTES_MAX, ANSWERS_KEPT_MAX},
    machines, web,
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
                (true, true) => Ok((Caller::UserHere {}, None)),
                (true, false) => refuse(ErrorCode::NotDeckhand, "Only Deckhand's own window can be its window."),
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

/// An answer that was sent, until the client says that it has it.
struct Kept {
    serial: Count,
    of: RequestId,
    message: Arc<[u8]>,
}
/// One run of a client. It is there from its first request or its first view until `CLIENT_WAIT` after its last link.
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
    kept: VecDeque<Kept>,
    bytes: usize,
    /// These have had their `result`. What comes next of them is `finished`.
    told: BTreeSet<RequestId>,
}
#[derive(Default)]
pub(super) struct Clients(pub BTreeMap<u64, Client>);

fn after(count: Count) -> Count {
    Count::new(count.get() + 1).expect("nobody counts that far")
}

impl Client {
    pub fn new(caller: Caller, epoch: StoreEpoch, rev: Count) -> Self {
        Self { caller, epoch, is_from_before: false, until: None, rev, serial: Count::default(), kept: VecDeque::new(), bytes: 0, told: BTreeSet::new() }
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
    /// Whether it had none before.
    pub fn has_result_now(&mut self, id: RequestId) -> bool {
        self.told.insert(id)
    }
    /// It is over. Whether it had a `result` before.
    pub fn is_over(&mut self, id: RequestId) -> bool {
        self.told.remove(&id)
    }
    /// The requests whose answers needn't be kept: up to this serial, and the oldest of too many.
    pub fn drop_until(&mut self, serial: Count) -> Vec<RequestId> {
        let mut gone = vec![];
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
        self.kept.len() > ANSWERS_KEPT_MAX || self.bytes > ANSWERS_KEPT_BYTES_MAX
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
mod tests {
    use super::*;

    #[test]
    fn the_oldest_answers_go_when_all_are_too_large() {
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

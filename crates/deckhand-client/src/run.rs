//! One run of a client: what it asked, and what became of each. It says what to send, and takes in what came; the link itself
//! is `client`'s.

use std::{
    collections::{BTreeMap, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    mem,
};

use deckhand_protocol::{
    command::{
        Command, CommandName,
        desk::{RequestOutcome, RequestOutcomeReply},
        files::{DocCompareReply, DocOpenReply},
    },
    error::{ErrorCode, Refusal},
    frame::Channel,
    hello::{ClientRun, Welcome},
    id::{ClientId, RequestId, Seq, StoreEpoch},
    json::{BadJson, Typed},
    limits::DOC_BYTES_MAX,
    message::{Final, Finished, NeedsConfirmation, Request, ResultMessage, Said, WithRefusal, WithReply},
    number::Count,
    stream::{Incoming, Streamed},
    version::OrNew,
};
use serde::Deserialize;

use crate::{Answer, Done, Fate, LongText, Unanswered, Why};

/// So many requests are remembered: those with an open question, and those that nobody waits for any more. The core has no
/// more of one client waiting either.
const ASKED_MAX: usize = 64;

/// How a request ended.
#[derive(Debug, Clone, PartialEq)]
enum End {
    Done(Typed, LongText),
    Refused(Refusal),
    Nobody(Fate),
}
enum State {
    Open,
    /// The user was asked. Its token goes no further than this.
    Asks(NeedsConfirmation),
    Over(End),
}
struct Asked {
    command: CommandName,
    state: State,
    /// The link on which the core said that it has it, or on which it was sent. On a later one nobody knows, until the core
    /// was asked.
    on: u64,
    /// Nobody waits for it.
    is_left: bool,
}

pub(crate) struct Run {
    id: ClientId,
    /// What request ids begin with now.
    epoch: StoreEpoch,
    /// How many requests it has sent.
    last: u64,
    asked: BTreeMap<RequestId, Asked>,
    /// Up to this serial every answer is here, and up to that one the core was told so.
    has: Count,
    told: Count,
    // ---- of the link that there is now
    link: u64,
    /// Up to this serial the answers come again, and their texts don't.
    again: Count,
    /// The request by which the core is asked what became of another.
    doubt: Option<(RequestId, RequestId)>,
    /// Texts that are on their way, and which request each belongs to.
    texts: BTreeMap<Channel, (RequestId, Incoming)>,
}

/// What came isn't of the protocol.
type Nonsense = String;

impl Run {
    pub fn new() -> Self {
        // (the keys of a hasher are random, and those of the next one are others)
        let id = ClientId(RandomState::new().build_hasher().finish());
        let none = Count::default();
        Self { id, epoch: StoreEpoch(0), last: 0, asked: BTreeMap::new(), has: none, told: none, link: 0, again: none, doubt: None, texts: BTreeMap::new() }
    }
    fn check(&self) {
        assert!(self.told <= self.has && self.asked.len() <= ASKED_MAX, "the core is told only of answers that are here, and only so much is remembered");
    }

    // ---- links

    /// Another run takes its place. The ends that are here stay for whoever asks for them. Of what is still open only the core
    /// can say more.
    pub fn begins_anew(&mut self) {
        let mut asked = mem::take(&mut self.asked);
        asked.retain(|_, it| matches!(it.state, State::Over(_)));
        *self = Self { asked, ..Self::new() };
    }
    /// Not always the last answer that is here: see `to_tell`.
    pub fn in_hello(&self) -> ClientRun {
        ClientRun { id: self.id, received: self.told }
    }
    pub fn came(&mut self, welcome: &Welcome) {
        self.epoch = welcome.store_epoch;
        self.link += 1;
        // Without `again` the core has nothing of this run, and counts from 1. So it does if it has given fewer answers than are
        // here: it was started anew, and the welcome that said so was lost. (The hello may have said less than is here, so
        // `after` alone doesn't tell. What is between ours and a later `after` is gone: it is asked about.)
        let (after, up_to) = welcome.again.map_or_else(Default::default, |again| (again.after, again.up_to));
        self.has = self.has.max(after).min(up_to);
        (self.told, self.again) = (self.told.min(self.has), up_to);
        self.check();
    }
    /// A text that wasn't all here is lost with it.
    pub fn lost(&mut self) {
        self.texts.clear();
        self.doubt = None;
    }

    // ---- what is sent

    pub fn next(&mut self, command: Command) -> Request {
        self.last += 1;
        Request { id: RequestId { epoch: self.epoch, client: self.id.0, seq: Seq::new(self.last) }, command }
    }
    /// All of it was sent, and somebody waits for its end.
    pub fn sent(&mut self, id: RequestId, command: CommandName) {
        while self.asked.len() >= ASKED_MAX {
            self.asked.pop_first();
        }
        self.asked.insert(id, Asked { command, state: State::Open, on: self.link, is_left: false });
        self.check();
    }
    /// Up to which serial the core needn't keep the answers. With them it forgets which earlier requests it never saw, and says
    /// `unknown` of those. So it isn't told while one is open.
    pub fn to_tell(&self) -> Option<Count> {
        let is_open = |it: &Asked| !it.is_left && !matches!(it.state, State::Over(_));
        (self.told < self.has && !self.asked.values().any(is_open)).then_some(self.has)
    }
    pub fn told(&mut self, serial: Count) {
        self.told = serial;
        self.check();
    }
    /// If nobody knows on this link what became of it: what to ask the core.
    pub fn doubts(&mut self, id: RequestId) -> Option<Request> {
        let is_known = self.asked.get(&id).is_some_and(|it| it.on == self.link || matches!(it.state, State::Over(_)));
        // (it may be over by what comes again first)
        if is_known || self.has < self.again || self.doubt.is_some_and(|(_, about)| about == id) {
            return None;
        }
        let request = self.next(RequestOutcome { request: id }.into());
        self.doubt = Some((request.id, id));
        Some(request)
    }

    // ---- what became of a request

    /// It is taken up again. (It may have been one too many, and forgotten.)
    pub fn take_up(&mut self, id: RequestId, command: CommandName) {
        if !self.asked.contains_key(&id) {
            self.sent(id, command);
            self.asked.get_mut(&id).expect("just put there").on = 0;
        }
    }
    pub fn question(&self, id: RequestId) -> Option<(&NeedsConfirmation, CommandName)> {
        let it = self.asked.get(&id)?;
        if let State::Asks(question) = &it.state { Some((question, it.command)) } else { None }
    }
    pub fn has_end(&self, id: RequestId) -> bool {
        self.asked.get(&id).is_some_and(|it| matches!(it.state, State::Over(_)))
    }
    /// Its end is here, and the text beside it is still on its way.
    pub fn owes_text(&self, id: RequestId) -> bool {
        self.texts.values().any(|(of, _)| *of == id)
    }
    /// All of its end is here.
    pub fn is_over(&self, id: RequestId) -> bool {
        self.has_end(id) && !self.owes_text(id)
    }
    /// What whoever waited is told, and nobody waits any more. **An end that is here is told, whatever became of the link.** Only
    /// without one nobody knows, and then `why` says what kept it from coming.
    pub fn end(&mut self, id: RequestId, why: Why) -> Result<Answer<Typed>, Unanswered> {
        let (fate, why) = match self.asked.remove(&id) {
            Some(Asked { state: State::Over(end), .. }) => match end {
                End::Done(reply, text) => return Ok(Answer::Done(Done { reply, text })),
                End::Refused(refusal) if refusal.code() == ErrorCode::Cancelled && why.is_time() => (Fate::Stopped, why),
                // (this is how the core says that it can't tell)
                End::Refused(refusal) if refusal.code() == ErrorCode::Interrupted => (Fate::Unknown, Why::Refused(refusal)),
                End::Refused(refusal) => return Ok(Answer::Refused(refusal)),
                End::Nobody(fate) => (fate, why),
            },
            open => {
                // (its end may still come)
                self.asked.extend(open.map(|it| (id, Asked { is_left: true, ..it })));
                (Fate::Unknown, why)
            }
        };
        Err(Unanswered { fate, why })
    }

    // ---- what came

    pub fn result(&mut self, message: ResultMessage) -> Result<(), Nonsense> {
        if self.is_new(message.id, message.serial)? {
            match message.result {
                Said::Final(it) => return self.ends(message.id, message.serial, it.answer),
                Said::Pending(_) => {}
                Said::NeedsConfirmation(question) => {
                    if let Some(it) = self.asked.get_mut(&message.id).filter(|it| matches!(it.state, State::Open)) {
                        it.state = State::Asks(question);
                    }
                }
            }
        }
        Ok(())
    }
    pub fn finished(&mut self, message: Finished) -> Result<(), Nonsense> {
        if self.is_new(message.id, message.serial)? { self.ends(message.id, message.serial, message.answer) } else { Ok(()) }
    }
    /// `false`: it came again, and was here already.
    fn is_new(&mut self, id: RequestId, serial: Count) -> Result<bool, Nonsense> {
        if (id.epoch, id.client) != (self.epoch, self.id.0) || id.seq.get() > self.last {
            return Err("an answer to something that this program never asked".into());
        }
        if serial <= self.has {
            return Ok(false);
        }
        if serial.get() != self.has.get() + 1 {
            return Err("an answer, and the one before it is missing".into());
        }
        self.has = serial;
        Ok(true)
    }
    fn ends(&mut self, id: RequestId, serial: Count, answer: Final) -> Result<(), Nonsense> {
        if let Some((_, about)) = self.doubt.filter(|(question, _)| *question == id) {
            self.doubt = None;
            return self.became(about, answer);
        }
        // (nobody waits for the end of a cancel. And the first end counts, if there should be two)
        let Some(it) = self.asked.get_mut(&id).filter(|it| !matches!(it.state, State::Over(_))) else { return Ok(()) };
        let (end, text) = match answer {
            Final::Refused(WithRefusal { refusal }) => (End::Refused(refusal), Ok(None)),
            Final::Ok(WithReply { reply }) => match text_of(it.command, &reply) {
                Ok(None) => (End::Done(reply, LongText::None), Ok(None)),
                // It is lost until all of it is here.
                Ok(text) => (End::Done(reply, LongText::Lost), Ok(text)),
                Err(bad) => (End::Nobody(Fate::Done), Err(bad)),
            },
        };
        // (first of all: whatever is wrong with its text, it was done)
        it.state = State::Over(end);
        if it.is_left {
            self.asked.remove(&id);
        }
        if let Some(text) = text.map_err(|_| "a reply that isn't one to this command")?.filter(|_| serial > self.again) {
            let channel = text.channel;
            let incoming = Incoming::new(text, DOC_BYTES_MAX).map_err(|_| "a text that is larger than any may be")?;
            if self.texts.insert(channel, (id, incoming)).is_some() {
                return Err("two texts on one channel".into());
            }
        }
        Ok(())
    }
    /// What the core said of a request whose link was lost.
    fn became(&mut self, id: RequestId, said: Final) -> Result<(), Nonsense> {
        let link = self.link;
        // (it can have come again by itself meanwhile)
        let Some(it) = self.asked.get_mut(&id).filter(|it| !matches!(it.state, State::Over(_))) else { return Ok(()) };
        // (whoever can't be told what became of it knows no more than before)
        let Final::Ok(WithReply { reply }) = said else {
            it.state = State::Over(End::Nobody(Fate::Unknown));
            return Ok(());
        };
        let bad = |_: BadJson| "a reply that isn't one to this command";
        let is_its = |command| if command == OrNew::Known(it.command) { Ok(()) } else { Err("what became of another command than the one that was asked about") };
        it.state = State::Over(match reply.read().map_err(bad)? {
            RequestOutcomeReply::Running(_) => {
                it.on = link;
                return Ok(());
            }
            RequestOutcomeReply::NotRun(_) => End::Nobody(Fate::NotRun),
            RequestOutcomeReply::Unknown(_) => End::Nobody(Fate::Unknown),
            RequestOutcomeReply::Refused(its) => {
                is_its(its.command)?;
                End::Refused(its.refusal)
            }
            RequestOutcomeReply::Done(_) => {
                let AsWritten { answer: its } = reply.read().map_err(bad)?;
                is_its(its.command)?;
                match its.reply {
                    None => End::Nobody(Fate::Done),
                    Some(reply) => {
                        let text = if text_of(it.command, &reply).map_err(bad)?.is_some() { LongText::Lost } else { LongText::None };
                        End::Done(reply, text)
                    }
                }
            }
        });
        Ok(())
    }

    pub fn piece(&mut self, channel: Channel, offset: u64, bytes: &[u8]) -> Result<(), Nonsense> {
        let (_, text) = self.texts.get_mut(&channel).ok_or("a text that nobody asked for")?;
        text.piece(offset, bytes).map_err(|_| "a text with a piece too many, or one too few".into())
    }
    pub fn closed(&mut self, channel: Channel) -> Result<(), Nonsense> {
        let (id, text) = self.texts.remove(&channel).ok_or("a text that nobody asked for")?;
        let text = text.done().ok().and_then(|text| String::from_utf8(text).ok()).ok_or("a text that isn't the one that was announced")?;
        if let Some(State::Over(End::Done(_, its))) = self.asked.get_mut(&id).map(|it| &mut it.state) {
            *its = LongText::Here(text);
        }
        Ok(())
    }
}

/// The text that comes beside a reply. All others that have one are only for the user's own clients.
fn text_of(command: CommandName, reply: &Typed) -> Result<Option<Streamed>, BadJson> {
    Ok(match command {
        CommandName::DocOpen => Some(reply.read::<DocOpenReply>()?.text),
        CommandName::DocCompare => Some(reply.read::<DocCompareReply>()?.text),
        _ => None,
    })
}
/// `desk::AnsweredRequest`, with the reply as it was written.
#[derive(Deserialize)]
struct AsWritten {
    answer: Its,
}
#[derive(Deserialize)]
struct Its {
    command: OrNew<CommandName>,
    reply: Option<Typed>,
}

#[cfg(test)]
mod tests {
    use deckhand_protocol::{
        authority::{Asker, offers},
        command::{CommandArgs, EachCommand, each_command},
        plugin::PluginCapability,
        policy::{Level, Policy},
    };

    use super::*;

    /// A command that is new, and whose reply names something beside it, has to be known here if one of our programs may send
    /// it. Else what comes would be taken for a mistake.
    #[test]
    fn every_reply_with_something_beside_it_is_known() {
        struct Find(Vec<CommandName>);
        impl EachCommand for Find {
            fn visit<C: CommandArgs>(&mut self) {
                let schema = serde_json::to_string(&schemars::schema_for!(C::Reply)).unwrap();
                // (`request.outcome` names the replies of all others)
                if schema.contains("Streamed") && C::NAME != CommandName::RequestOutcome {
                    self.0.push(C::NAME);
                }
            }
        }
        let mut found = Find(vec![]);
        each_command(&mut found);
        let policy = Policy::preset(Level::Free);
        let askers = [Asker::Script(&policy), Asker::Plugin(PluginCapability::ALL)];
        let (ours, users): (Vec<_>, Vec<_>) = found.0.into_iter().partition(|command| askers.iter().any(|asker| offers(*asker, *command)));
        assert_eq!((ours, users), (vec![CommandName::DocOpen, CommandName::DocCompare], vec![CommandName::DocRecover, CommandName::DocImage]));
    }

    #[test]
    fn no_two_runs_have_one_id() {
        let ids: std::collections::BTreeSet<_> = (0..1000).map(|_| Run::new().id).collect();
        assert_eq!(ids.len(), 1000);
    }

    /// Whoever drops its questions doesn't fill this program's memory.
    #[test]
    fn only_so_many_are_remembered() {
        let mut run = Run { link: 1, ..Run::new() };
        let first = run.next(RequestOutcome { request: RequestId { epoch: StoreEpoch(1), client: 1, seq: Seq::new(1) } }.into());
        run.sent(first.id, CommandName::TabClose);
        for _ in 0..ASKED_MAX {
            let id = run.next(first.command.clone()).id;
            run.sent(id, CommandName::TabClose);
        }
        assert_eq!((run.asked.len(), run.asked.contains_key(&first.id)), (ASKED_MAX, false));
        // One that was forgotten can still be asked about.
        run.take_up(first.id, CommandName::TabClose);
        assert!(run.doubts(first.id).is_some());
    }
}

//! What became of a request, and the questions that stand before one. An outcome is stored before it is said, and is said
//! the same way each time. If it can't be stored, it is said all the same and stored later: should the core be killed
//! before that, the next one says `unknown`, which is true. `not_run` is a promise: whoever hears it sends the command
//! again.
//!
//! **One request has one record,** whoever does its parts. It is there from the first thing that any of them did, and only
//! the request itself ends it.

use deckhand_protocol::{
    authority::{AcceptToken, may_answer},
    caller::Caller,
    command::{
        Command, CommandName, Replied,
        desk::{AnsweredRequest, ConfirmAccept, ConfirmCancel, Done, NoAnswer, RefusedRequest, RequestCancel, RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    id::{AskId, MachineId, RequestId, StoreEpoch},
    message::{Final, WithRefusal, WithReply},
    number::{Count, Serial},
    table::Table,
    text::{Secret, Sha256, Text, Wall},
    version::OrNew,
    view::{AskRow, Asked as AskedOf, AskedToConfirm, StatusView},
};
use serde::{Deserialize, Serialize};
use std::rc::Rc;

use super::{
    Core, Cx, Handle, Outcome, Own, Ran, Store,
    command::{Told, stubs},
    cx::{Ready, Turn, UnitNo},
    events::Named,
    gate::Seen,
    io::Effect,
    tokens::{self, Given},
    waits::Waits,
};
use crate::{
    limits::{ANSWER_STORED_BYTES_MAX, ASKS_PER_CALLER_MAX, CLIENTS_KEPT_MAX, PENDING_PER_CLIENT_MAX},
    model::{Model, place::Words},
    views::See,
};

/// A command and who sent it. Cheap to copy, whatever is in it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Asked {
    pub id: RequestId,
    pub caller: Caller,
    /// What they came with, if they had to have one.
    pub token: Option<Sha256>,
    pub command: Rc<Command>,
    pub named: Rc<Named>,
    /// `Cx::came_after`.
    pub after: UnitNo,
    /// What the user said, once they were asked.
    pub user: Option<TheUser>,
    /// Its sender doesn't want it any more. What was begun goes to its end, and nothing new is waited for.
    pub cancelled: bool,
    /// It is a part of another request of the same id, which waits for its end: `on::command`.
    pub part_of: Option<u64>,
}
impl Asked {
    pub fn has_agreed_to(&self, seen: &Seen) -> bool {
        matches!(&self.user, Some(TheUser::Agreed(agreed)) if agreed.covers(seen))
    }
    pub fn new(model: &Model, id: RequestId, caller: Caller, token: Option<Sha256>, command: Command, after: UnitNo) -> Self {
        Self { id, caller, token, named: Rc::new(Named::by(model, &command)), command: Rc::new(command), after, user: None, cancelled: false, part_of: None }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum TheUser {
    Agreed(Seen),
    /// No, or nobody waits for their answer any more.
    Refused,
}

/// Something the user is asked before a command is done.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Question {
    pub asked: Asked,
    /// Who may answer hangs on it, too.
    pub seen: Seen,
    pub words: Words,
    pub at: Wall,
    /// Whoever has it may say yes.
    token: Secret,
}

/// A request that did something, or is about to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub by: Caller,
    pub command: CommandName,
    pub end: End,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) enum End {
    /// A core that finds this at its start doesn't know how far it was.
    Running,
    Over(Final),
    /// It was done, and its answer was too large to keep, or a secret.
    Untold,
}

/// Its answer goes to whoever asked, and is written down nowhere.
fn is_secret(command: CommandName) -> bool {
    command == CommandName::WebPair
}
/// What nobody can tell any more. Not a timeout, which says that nothing came of it.
pub(super) fn nobody_knows(why: &str) -> Refusal {
    Refusal::new(ErrorCode::Interrupted, why)
}

impl Record {
    /// `whole`: nothing of the answer comes beside it.
    pub fn over(asked: &Asked, answer: &Final, whole: bool) -> Self {
        let command = asked.command.name();
        let kept = match answer {
            Final::Ok(WithReply { reply }) => whole && !is_secret(command) && reply.text().len() <= ANSWER_STORED_BYTES_MAX,
            Final::Refused(_) => true,
        };
        Self { by: asked.caller.clone(), command, end: if kept { End::Over(answer.clone()) } else { End::Untold } }
    }
    fn began(asked: &Asked) -> Self {
        Self { by: asked.caller.clone(), command: asked.command.name(), end: End::Running }
    }
    fn outcome(&self, see: &See<'_>) -> RequestOutcomeReply {
        let untold = || Replied::Untold(self.command.as_str().into());
        match &self.end {
            End::Running => RequestOutcomeReply::Running(NoAnswer {}),
            End::Over(Final::Refused(WithRefusal { refusal })) if refusal.code() == ErrorCode::Interrupted => RequestOutcomeReply::Unknown(NoAnswer {}),
            End::Over(Final::Refused(WithRefusal { refusal })) => RequestOutcomeReply::Refused(RefusedRequest { command: OrNew::Known(self.command), refusal: see.refusal(refusal.clone()) }),
            End::Over(Final::Ok(WithReply { reply })) => done(Replied::new(self.command, reply).unwrap_or_else(|_| untold())),
            End::Untold => done(untold()),
        }
    }
    /// The answer again, for a request that comes a second time.
    pub fn again(&self) -> Option<Final> {
        match &self.end {
            End::Running => None,
            End::Over(answer) => Some(answer.clone()),
            End::Untold => Some(Refusal::new(ErrorCode::AlreadyDone, "It was done, and its answer isn't kept.").into()),
        }
    }
}
fn done(answer: Replied) -> RequestOutcomeReply {
    RequestOutcomeReply::Done(AnsweredRequest { answer: Box::new(answer) })
}

/// Everything of a client's requests up to this one that isn't in `requests` was let go: nobody can say what it did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct LetGo {
    pub up_to: u64,
}

impl Own {
    /// Whether nothing of this request means that it never did anything. Else nobody knows.
    pub(super) fn never_ran(&self, id: RequestId) -> bool {
        let let_go = self.let_go.get(&id.client).is_some_and(|gone| id.seq.get() <= gone.up_to) || self.let_go.unread().any(|client| client == id.client);
        // (the store began a new epoch, but this client's requests are all known)
        let since = || self.links.iter().any(|(_, link)| link.client == Some(id.client) && link.epoch == id.epoch);
        !let_go && (id.epoch == self.epoch() || since()) && !self.requests.unread().any(|unread| unread == id)
    }
    pub(super) fn epoch(&self) -> StoreEpoch {
        self.store.get(&()).expect("a core has a store").epoch
    }
    /// A request that is over needn't be kept any longer.
    pub(super) fn let_go(&mut self, ids: &[RequestId]) {
        for id in ids {
            // (one that is said to be running again isn't over: it came twice)
            if self.requests.get(id).is_some_and(|record| record.end != End::Running) {
                self.requests.remove(id);
                let up_to = self.let_go.get(&id.client).map_or(0, |gone| gone.up_to).max(id.seq.get());
                self.let_go.insert(id.client, LetGo { up_to });
            }
        }
    }
    pub(super) fn asked_about(&self, id: RequestId) -> Option<AskId> {
        self.asks.iter().find(|(_, question)| question.asked.id == id).map(|(ask, _)| *ask)
    }
    /// Whether one more request of this client may wait.
    pub(super) fn has_room(&self, asked: &Asked, waits: &Waits) -> Result<(), Refusal> {
        let client = asked.id.client;
        let waiting = waits.of_requests().filter(|(_, other)| other.id.client == client && other.id != asked.id).count();
        let questions = self.asks.iter().filter(|(_, question)| question.asked.id.client == client && question.asked.id != asked.id).count();
        if waiting + questions < PENDING_PER_CLIENT_MAX { Ok(()) } else { Err(Refusal::new(ErrorCode::QueueFull, "Too many of your requests are waiting already.")) }
    }
    /// Whether this caller may put one more question to the user.
    pub(super) fn may_ask(&self, asked: &Asked) -> Result<(), Refusal> {
        let theirs = self.asks.iter().filter(|(_, question)| question.asked.caller == asked.caller).count();
        if asked.caller.is_user() || theirs < ASKS_PER_CALLER_MAX { Ok(()) } else { Err(Refusal::new(ErrorCode::QueueFull, "The user has too many of your questions to answer already.")) }
    }
}

/// What is known of a request that comes in.
pub(super) enum Known {
    /// It was never here.
    Not,
    /// It isn't over. Its first `result` is on its way, or comes again by itself with the client's next link.
    Waits,
    Over(Final),
}

impl Core {
    pub(super) fn known(&self, asked: &Asked) -> Known {
        let own = &self.model.engine;
        let record = own.requests.get(&asked.id);
        let waits = || own.asks.iter().map(|(_, question)| &question.asked).chain(self.waits.of_requests().map(|(_, asked)| asked)).find(|it| it.id == asked.id && it.part_of.is_none());
        let first = record.map(|record| (&record.by, record.command)).or_else(|| waits().map(|it| (&it.caller, it.command.name())));
        match first {
            Some(first) if first != (&asked.caller, asked.command.name()) => Known::Over(Refusal::new(ErrorCode::RequestReused, "Another request had this id.").into()),
            Some(_) => record.and_then(Record::again).map_or(Known::Waits, Known::Over),
            None if own.never_ran(asked.id) => Known::Not,
            None => Known::Over(nobody_knows("It was sent before, and nobody can tell whether it was done.").into()),
        }
    }

    /// What is to be known of the request after a crash: nothing, if none of its parts has done anything.
    pub(super) fn record(&self, asked: &Asked, told: &Result<Told, Refusal>, turn: &Turn, did: bool) -> Option<(RequestId, Record)> {
        let had = self.model.engine.requests.get(&asked.id).is_some();
        let whole = self.waits.whole_of(asked);
        let over = match told {
            Ok(Told::Asks) => return None,
            Ok(Told::Reply(answer)) if whole.is_none() => Record::over(asked, answer, turn.streams.is_empty()),
            Err(refusal) if whole.is_none() => Record::over(asked, &refusal.clone().into(), true),
            _ => {
                let begins = !had && told.is_ok() && (self.model.is_touched() || turn.effect() > Effect::Looks);
                return begins.then(|| (asked.id, Record::began(whole.unwrap_or(asked))));
            }
        };
        // (one that the user turned down, too: whoever asks again hears the same)
        (had || did || asked.user.is_some()).then_some((asked.id, over))
    }

    /// Its end can't be stored, and is said all the same: the request began, and its client waits.
    pub(super) fn owe(&mut self, asked: &Asked, refusal: &Refusal) {
        self.model.engine.requests.insert(asked.id, Record::over(asked, &refusal.clone().into(), true));
        self.model.owe();
    }

    pub(super) fn let_go(&mut self, ids: &[RequestId]) -> Ran {
        if !ids.iter().any(|id| self.model.engine.requests.get(id).is_some()) {
            return Ok(());
        }
        self.news(None, |cx| cx.model.engine.let_go(ids))
    }
    pub(super) fn let_go_of_too_many(&mut self) -> Ran {
        let gone: Vec<_> = self.clients.0.values_mut().filter(|client| client.has_too_many()).flat_map(|client| client.drop_until(Count::default())).collect();
        self.let_go(&gone)
    }
}

/// The core has read its store. What was running then, nobody can tell the end of.
pub(super) fn begin_run(cx: &mut Cx<'_>, may_lack: bool) {
    // (with the time in it: it has to be a new one even if the disk is full, and nothing of this can ever be stored)
    let run = cx.model.engine.store.get(&()).map_or(0, |store| store.run.get());
    let next = Serial::new((run + 1).max(cx.now().wall.ms().unsigned_abs())).expect("milliseconds");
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
}
/// The store may lack something that was in it. So from now on it says of nothing older that it never ran.
pub(super) fn new_epoch(cx: &mut Cx<'_>, stays: impl Fn(u64) -> bool) {
    let bytes = cx.io.random();
    let epoch = StoreEpoch(u64::from_be_bytes(bytes[..8].try_into().expect("eight bytes")).max(1));
    let own = &mut cx.model.engine;
    own.store.change(&()).expect("a core has a store").epoch = epoch;
    own.let_go.remove_each(|client, _| !stays(*client));
}

impl Cx<'_> {
    /// Puts it to the user, before anything of it is done.
    pub(super) fn ask(&mut self, seen: Seen, words: String) -> Result<Told, Refusal> {
        let asked = self.asked.expect("a request");
        self.model.engine.has_room(asked, self.waits)?;
        // The same again is one question, whose yes is for the later request. So it isn't done twice.
        let same = self.model.engine.asks.iter().find(|(_, it)| it.asked.caller == asked.caller && it.asked.command == asked.command && it.seen == seen).map(|(ask, _)| *ask);
        if let Some(question) = same.and_then(|ask| self.model.engine.asks.change(&ask)) {
            question.words = Words::new(&words);
            let before = std::mem::replace(&mut question.asked, asked.clone());
            self.turn.ready.push(Ready::Refuse(before, Refusal::new(ErrorCode::Cancelled, "The same was asked again, and the user answers that.")));
            return Ok(Told::Asks);
        }
        self.model.engine.may_ask(asked)?;
        let (ask, at, token) = (self.new_id(), self.now().wall, self.random_secret());
        self.model.engine.asks.insert(ask, Question { asked: asked.clone(), seen, words: Words::new(&words), at, token });
        Ok(Told::Asks)
    }
}
impl Question {
    /// For this reader. The token is there only if they may say yes.
    pub fn told(&self, see: &See<'_>) -> (Text, Option<AcceptToken>) {
        let words = see.words(&self.words);
        let shown = words.floor_char_boundary(words.len().min(4 << 10));
        let token = AcceptToken::told_to(see.who.asker(&Given(see.model)), self.asked.command.name(), &self.seen.about, self.token.clone());
        (Text::new(&words[..shown]).expect("a short text"), token)
    }
}

/// What the user is asked before a command is done, for `views::confirmations`.
pub(crate) fn questions(see: &See<'_>) -> Table<AskId, AskRow> {
    let row = |ask: AskId, it: &Question| {
        let (summary, token) = it.told(see);
        let (tab, session) = see.model.engine.at(it.asked.token);
        let asked = AskedOf::Confirm(AskedToConfirm { command: OrNew::Known(it.asked.command.name()), summary, token, detail: None });
        AskRow { ask, by: it.asked.caller.clone(), at: it.at, asked, until: None, project: None, session, tab }
    };
    Table(see.model.engine.asks.iter().map(|(ask, question)| (*ask, row(*ask, question))).collect())
}

/// Why the last change isn't on the disk.
pub(crate) fn in_status(see: &See<'_>, status: &mut StatusView) {
    status.not_saved = see.model.engine.not_saved().map(|why| see.line(why));
}

fn answered() -> Refusal {
    Refusal::new(ErrorCode::AlreadyAnswered, "This was answered, or isn't asked any more.")
}

impl Handle for ConfirmAccept {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Question { asked, seen, token, .. } = cx.model.engine.asks.remove(&self.ask).ok_or_else(answered)?;
        let right = tokens_match(self.token.reveal(), token.reveal());
        if !right || !may_answer(cx.caller.asker(&Given(cx.model)), asked.command.name(), &seen.about) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only somebody who was asked can agree to it."));
        }
        cx.turn.ready.push(Ready::Command(Asked { user: Some(TheUser::Agreed(seen)), ..asked }));
        Ok(Done {}.into())
    }
}
/// (In the same time wherever they differ.)
fn tokens_match(one: &str, other: &str) -> bool {
    one.len() == other.len() && one.bytes().zip(other.bytes()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

impl Handle for ConfirmCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let question = cx.model.engine.asks.get(&self.ask).ok_or_else(answered)?;
        let theirs = question.asked.caller == *cx.caller;
        // The user at the machine may drop any. Elsewhere they were asked only what they could have agreed to.
        if !theirs && !matches!(cx.caller, Caller::UserHere {}) && !may_answer(cx.caller.asker(&Given(cx.model)), question.asked.command.name(), &question.seen.about) {
            return Err(Refusal::new(ErrorCode::UserOnly, "This question isn't yours."));
        }
        let asked = cx.model.engine.asks.remove(&self.ask).expect("just seen").asked;
        let why = if theirs && !cx.caller.is_user() { Refusal::new(ErrorCode::Cancelled, "It was cancelled.") } else { Refusal::new(ErrorCode::Declined, "The user doesn't want this.") };
        cx.turn.ready.push(Ready::Refuse(asked, why));
        Ok(Done {}.into())
    }
}

impl Handle for RequestCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let none = || Refusal::new(ErrorCode::NotFound, "None of your requests that still run has this id.");
        if let Some(ask) = cx.model.engine.asked_about(self.request) {
            let asked = cx.model.engine.asks.get(&ask).filter(|question| question.asked.caller == *cx.caller).ok_or_else(none)?.asked.clone();
            cx.model.engine.asks.remove(&ask);
            cx.turn.ready.push(Ready::Refuse(asked, Refusal::new(ErrorCode::Cancelled, "It was cancelled.")));
            return Ok(Done {}.into());
        }
        let waits: Vec<_> = cx.waits.of_requests().filter(|(_, asked)| asked.id == self.request && asked.caller == *cx.caller).map(|(wait, _)| Ready::Cancel(wait)).collect();
        if waits.is_empty() {
            return Err(none());
        }
        cx.turn.ready.extend(waits);
        Ok(Done {}.into())
    }
}

impl Handle for RequestOutcome {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<RequestOutcomeReply> {
        let own = &cx.model.engine;
        let unknown = RequestOutcomeReply::Unknown(NoAnswer {});
        let mine = |by: &Caller, outcome| if by == cx.caller { outcome } else { unknown.clone() };
        if let Some(record) = own.requests.get(&self.request) {
            return Ok(mine(&record.by, record.outcome(&cx.see())).into());
        }
        let waits = cx.waits.of_requests().map(|(_, asked)| asked).chain(own.asks.iter().map(|(_, question)| &question.asked));
        if let Some(asked) = waits.into_iter().find(|asked| asked.id == self.request) {
            return Ok(mine(&asked.caller, RequestOutcomeReply::Running(NoAnswer {})).into());
        }
        Ok(if own.never_ran(self.request) { RequestOutcomeReply::NotRun(NoAnswer {}) } else { unknown }.into())
    }
}

stubs! {
    desk: StateGet;
}

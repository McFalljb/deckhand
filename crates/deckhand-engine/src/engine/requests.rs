//! What became of a request, and the questions that stand before one. An outcome is stored before it is said, and is said
//! the same way each time. If it can't be stored, it is said all the same and stored later: should the core be killed
//! before that, the next one says `unknown`, which is true. `not_run` is a promise: whoever hears it sends the command
//! again.
//!
//! **One request has one record,** whoever does its parts. It is there from the first thing that any of them did, and only
//! the request itself ends it.

use deckhand_protocol::{
    activity::NeedsUser,
    agent::WaitsFor,
    authority::{AcceptToken, may_answer, offers},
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
    command::Told,
    cx::{Decided, GivenUp, Turn, UnitNo},
    events::Named,
    gate::Seen,
    io::Effect,
    life::At,
    tokens::{self, Given},
};
use crate::{
    limits::{ANSWER_STORED_BYTES_MAX, ASKS_PER_CALLER_MAX, CLIENTS_KEPT_MAX, PENDING_PER_CLIENT_MAX},
    model::{Model, place::Words, rows::Unread},
    views::See,
};

/// A command and who sent it. It never changes, and is cheap to copy, whatever is in it.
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
}
impl Asked {
    pub fn new(model: &Model, id: RequestId, caller: Caller, token: Option<Sha256>, command: Command, after: UnitNo) -> Self {
        Self { id, caller, token, named: Rc::new(Named::by(model, &command)), command: Rc::new(command), after }
    }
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

/// Its answer goes to whoever asked, and is written down nowhere: a code that pairs a browser, and what a page says, logs or loads.
pub fn is_secret(command: CommandName) -> bool {
    matches!(command, CommandName::WebPair | CommandName::BrowserRead | CommandName::BrowserConsole | CommandName::BrowserNetwork) || tells_texts(command)
}
/// Its answer has texts of others. They can be forgotten, or not be for whoever asked any more, before somebody comes back for it.
fn tells_texts(command: CommandName) -> bool {
    use CommandName::*;
    matches!(command, ServiceLogs | PluginStore | PluginExecStatus | PluginPrompt | MemorySearch | MemoryOpen | MemorySql | ConversationSearch | MemoryTimeline | MemoryLog | MemoryNap | MemoryForget)
}
/// A refusal can quote a note or a value from the SQL snapshot (for instance, a bad JSON path).
fn quotes(command: CommandName, why: &Refusal) -> bool {
    use CommandName::*;
    command == MemorySql
        || matches!(command, MemoryNote | MemoryForget | MemoryPin | MemoryLock | MemoryMove | MemoryUndo)
            && matches!(why.code(), ErrorCode::Stale | ErrorCode::SimilarExists | ErrorCode::AlreadyExists)
}
/// What whoever comes back for this answer is told instead, if they don't get the same again.
pub(super) fn instead_of(command: CommandName, answer: &Final) -> Option<Final> {
    match answer {
        Final::Ok(_) => tells_texts(command).then(untold),
        Final::Refused(WithRefusal { refusal }) => quotes(command, refusal).then(|| refusal.only_code().into()),
    }
}
fn untold() -> Final {
    Refusal::new(ErrorCode::AlreadyDone, "It was done, and its answer isn't kept.").into()
}
/// What nobody can tell any more. Not a timeout, which says that nothing came of it.
pub(super) fn nobody_knows(why: &str) -> Refusal {
    Refusal::new(ErrorCode::Interrupted, why)
}
/// `why`: the rest of it wasn't.
pub(super) fn half_done(why: &Refusal) -> Refusal {
    nobody_knows(&format!("Something of it was done, and the rest wasn't: {}", why.message()))
}

impl Record {
    /// `whole`: nothing of the answer comes beside it.
    pub fn over(asked: &Asked, answer: &Final, whole: bool) -> Self {
        let command = asked.command.name();
        let end = match answer {
            Final::Ok(WithReply { reply }) if !whole || is_secret(command) || reply.text().len() > ANSWER_STORED_BYTES_MAX => End::Untold,
            Final::Ok(_) => End::Over(answer.clone()),
            Final::Refused(_) => End::Over(instead_of(command, answer).unwrap_or_else(|| answer.clone())),
        };
        Self { by: asked.caller.clone(), command, end }
    }
    fn began(asked: &Asked) -> Self {
        Self { by: asked.caller.clone(), command: asked.command.name(), end: End::Running }
    }
    /// Without what was said, for whoever couldn't ask for that now: they were given less since. That it was done they may
    /// know, or refused and with which code.
    fn told_to(&self, model: &Model, who: &Caller) -> Self {
        let end = match &self.end {
            End::Over(answer) if !offers(who.asker(&Given(model)), self.command) => match answer {
                Final::Ok(_) => End::Untold,
                Final::Refused(WithRefusal { refusal }) => End::Over(refusal.only_code().into()),
            },
            end => end.clone(),
        };
        Self { end, ..self.clone() }
    }
    /// What became of it: whoever asks hears no more than that.
    pub fn nobody_can_tell(&self) -> bool {
        matches!(&self.end, End::Over(Final::Refused(WithRefusal { refusal })) if refusal.code() == ErrorCode::Interrupted)
    }
    fn outcome(&self, see: &See<'_>) -> RequestOutcomeReply {
        let untold = || Replied::Untold(self.command.as_str().into());
        match &self.end {
            End::Running => RequestOutcomeReply::Running(NoAnswer {}),
            _ if self.nobody_can_tell() => RequestOutcomeReply::Unknown(NoAnswer {}),
            End::Over(Final::Refused(WithRefusal { refusal })) => RequestOutcomeReply::Refused(RefusedRequest { command: OrNew::Known(self.command), refusal: see.refusal(refusal.clone()) }),
            End::Over(Final::Ok(WithReply { reply })) => done(Replied::new(self.command, reply).unwrap_or_else(|_| untold())),
            End::Untold => done(untold()),
        }
    }
    /// The answer again, for a request that comes a second time.
    pub fn again(&self) -> Final {
        match &self.end {
            End::Running => nobody_knows("It was begun, and nobody can tell how far it was.").into(),
            End::Over(answer) => answer.clone(),
            End::Untold => untold(),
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
        let let_go = self.let_go.find(&id.client).is_some_and(|gone| gone.is_ok_and(|gone| id.seq.get() <= gone.up_to) || gone.is_err());
        // (the store began a new epoch, but this client's requests are all known)
        let since = || self.links.iter().any(|(_, link)| link.client == Some(id.client) && link.epoch == id.epoch);
        !let_go && (id.epoch == self.epoch() || since()) && self.requests.find(&id) != Some(Err(Unread))
    }
    pub fn epoch(&self) -> StoreEpoch {
        self.store.get(&()).expect("a core has a store").epoch
    }
    /// This machine's own identity, chosen once when its store began.
    pub fn machine(&self) -> MachineId {
        self.store.get(&()).expect("a core has a store").machine
    }
    /// This run of the core, counted up at each start.
    pub fn run(&self) -> Serial {
        self.store.get(&()).expect("a core has a store").run
    }
    /// A request that is over needn't be kept any longer.
    pub(super) fn let_go(&mut self, ids: &[RequestId]) {
        for id in ids {
            // (one that is said to be running again isn't over: it came twice)
            if self.requests.get(id).is_some_and(|record| record.end != End::Running) {
                self.requests.remove(id);
                // (what a newer core wrote of this client says enough: `never_ran`)
                if let Ok(gone) = self.let_go.find(&id.client).transpose() {
                    let up_to = gone.map_or(0, |gone| gone.up_to).max(id.seq.get());
                    self.let_go.insert(id.client, LetGo { up_to });
                }
            }
        }
    }
    /// What the next core is to know of a request. If nobody comes for its answer any more, only that nobody can tell.
    fn write_down(&mut self, id: RequestId, record: Record, somebody_comes: bool) {
        self.requests.insert(id, record);
        if !somebody_comes {
            self.let_go(&[id]);
        }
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
        let (live, record) = (self.life.get(asked.id).map(|it| &it.whole.asked), own.requests.get(&asked.id));
        let mut by = asked.caller.clone();
        if live.is_none() && record.is_some() {
            self.scope_plugin(asked.id.client, &mut by);
        }
        let first = live.map(|it| (&it.caller, it.command.name())).or_else(|| record.map(|record| (&record.by, record.command)));
        match first {
            Some(first) if first != (&by, asked.command.name()) => Known::Over(Refusal::new(ErrorCode::RequestReused, "Another request had this id.").into()),
            Some(_) => record.filter(|_| live.is_none()).map_or(Known::Waits, |record| Known::Over(record.told_to(&self.model, &asked.caller).again())),
            None if own.never_ran(asked.id) => Known::Not,
            None => Known::Over(nobody_knows("It was sent before, and nobody can tell whether it was done.").into()),
        }
    }

    /// Writes down what the next core is to know of the requests that a unit moves, in that unit: its own, and those that it
    /// ends. `did`: it left more than a refusal. `lasting`: it changed something that is stored. **That it never ran is said only of what
    /// nobody could have noticed:** what else it changed ends with the core, unless somebody was shown something (`Cx::is_noticed`).
    pub(super) fn write_down(&mut self, of: Option<RequestId>, told: &Result<Told, Refusal>, turn: &Turn, did: bool, lasting: bool) {
        let own = of.and_then(|id| Some((id, self.record(id, told, turn, did, lasting)?)));
        let others = turn.decided.iter().filter_map(|it| if let Decided::Over(id, answer) | Decided::Answered(id, answer) = it { Some((*id, answer)) } else { None });
        let others = others.filter_map(|(id, answer)| {
            let request = self.life.request(id);
            // (A part: the whole has yet to say what follows from it. Until then a no is what is known, if it did nothing else.)
            let is_known = request.part.is_some() && (matches!(answer, Final::Ok(_)) || self.model.engine.requests.get(&id).is_some());
            (!is_known).then(|| (id, Record::over(&request.whole.asked, answer, true)))
        });
        for (id, mut record) in own.into_iter().chain(others).collect::<Vec<_>>() {
            self.scope_plugin(id.client, &mut record.by);
            self.model.engine.write_down(id, record, self.clients.0.contains_key(&id.client));
        }
    }
    /// Nothing, if none of its parts has done anything, or if what is written down holds.
    fn record(&self, id: RequestId, told: &Result<Told, Refusal>, turn: &Turn, did: bool, lasting: bool) -> Option<Record> {
        let request = self.life.request(id);
        let had = self.model.engine.requests.get(&id);
        let over = match told {
            Ok(Told::Asks(_)) => return None,
            Ok(Told::Reply(answer)) if request.part.is_none() => Record::over(&request.whole.asked, answer, turn.streams.is_empty()),
            Err(refusal) if request.part.is_none() => Record::over(&request.whole.asked, &refusal.clone().into(), true),
            _ => return ((lasting || turn.is_noticed || turn.effect() > Effect::Looks) && had.is_none_or(|had| had.end != End::Running)).then(|| Record::began(&request.whole.asked)),
        };
        // (one that the user agreed to, too: whoever asks again hears the same)
        (had.is_some() || did || request.whole.agreed.is_some()).then_some(over)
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
    /// Whether this request may wait beside the others of its client.
    pub(super) fn has_room(&self, asked: &Asked) -> Result<(), Refusal> {
        // (it is one of them)
        let all = self.life.of_client(asked.id.client).count();
        if all <= PENDING_PER_CLIENT_MAX { Ok(()) } else { Err(Refusal::new(ErrorCode::QueueFull, "Too many of your requests are waiting already.")) }
    }
    /// Nobody wants it any more, wherever it is.
    pub(super) fn cancel(&mut self, id: RequestId, why: GivenUp) {
        self.turn.decided.push(Decided::Cancelled(id, why));
        if let At::Asks(ask) = self.life.request(id).at {
            self.turn_down(ask, why.into());
        }
    }
    /// The question goes, and what it was about isn't done.
    pub(super) fn turn_down(&mut self, ask: AskId, why: Refusal) {
        let question = self.model.engine.asks.remove(&ask).expect("just seen");
        self.waits_no_more(&question.asked.caller, ask);
        self.turn.decided.push(Decided::Over(question.asked.id, why.into()));
    }
    /// Puts it to the user, before anything of it is done.
    pub(super) fn ask(&mut self, seen: Seen, words: String) -> Result<Told, Refusal> {
        let asked = self.asked.expect("a request");
        self.has_room(asked)?;
        // The same again is one question, whose yes is for the later request. So it isn't done twice.
        let same = self.model.engine.asks.iter().find(|(_, it)| it.asked.caller == asked.caller && it.asked.command == asked.command && it.seen == seen).map(|(ask, _)| *ask);
        if let Some(ask) = same {
            let question = self.model.engine.asks.change(&ask).expect("just seen");
            question.words = Words::new(&words);
            let before = std::mem::replace(&mut question.asked, asked.clone());
            self.turn.decided.push(Decided::Over(before.id, Refusal::new(ErrorCode::Cancelled, "The same was asked again, and the user answers that.").into()));
            return Ok(Told::Asks(ask));
        }
        self.model.engine.may_ask(asked)?;
        let (ask, at, token) = (self.new_id(), self.now().wall, self.random_secret());
        self.model.engine.asks.insert(ask, Question { asked: asked.clone(), seen, words: Words::new(&words), at, token });
        if let Caller::Agent { agent, .. } = &asked.caller {
            (self.model.above().agents.asked)(self, *agent, NeedsUser { ask, waits_for: Some(WaitsFor::Permission) });
        }
        Ok(Told::Asks(ask))
    }
    /// Whoever asked for this isn't held up by the question any more.
    fn waits_no_more(&mut self, who: &Caller, ask: AskId) {
        if let Caller::Agent { agent, .. } = who {
            (self.model.above().agents.answered)(self, *agent, ask);
        }
    }
}
impl Question {
    /// Another machine can answer only questions about its own requests.
    fn for_reader(&self, who: &Caller) -> bool {
        !matches!(who, Caller::UserElsewhere { .. }) || self.asked.caller == *who
    }
    /// For this reader. The token is there only if they may say yes.
    pub fn told(&self, see: &See<'_>) -> AskedToConfirm {
        let words = see.words(&self.words);
        let shown = words.floor_char_boundary(words.len().min(4 << 10));
        let token = if self.for_reader(see.who) { AcceptToken::told_to(see.who.asker(&Given(see.model)), self.asked.command.name(), &self.seen.about, self.token.clone()) } else { None };
        AskedToConfirm {
            command: OrNew::Known(self.asked.command.name()),
            summary: Text::new(&words[..shown]).expect("a short text"),
            may_cancel: self.may_cancel(see.model, see.who),
            token,
            detail: None,
        }
    }
    /// Whoever asked, and whoever could have agreed to it. The user at this machine may drop any. Nobody whom the table of
    /// authority doesn't let say no at all: the gate would refuse them.
    fn may_cancel(&self, model: &Model, who: &Caller) -> bool {
        let given = Given(model);
        let asker = who.asker(&given);
        if !self.for_reader(who) {
            return false;
        }
        let its = self.asked.caller == *who || matches!(who, Caller::UserHere {}) || may_answer(asker, self.asked.command.name(), &self.seen.about);
        its && offers(asker, CommandName::ConfirmCancel)
    }
}

/// What the user is asked before a command is done, for `views::confirmations`. That an agent asks, only those hear who may see it.
pub fn questions(see: &See<'_>) -> Table<AskId, AskRow> {
    let row = |ask: AskId, it: &Question| {
        let (tab, session) = see.model.engine.at(it.asked.token);
        let tab = tab.filter(|tab| (see.model.above().agents.is_tab_shown)(see, *tab));
        AskRow { ask, by: it.asked.caller.clone(), at: it.at, asked: AskedOf::Confirm(it.told(see)), until: None, project: None, session, tab }
    };
    let shown = see.model.engine.asks.iter().filter(|(_, question)| see.knows(&question.asked.caller));
    Table(shown.map(|(ask, question)| (*ask, row(*ask, question))).collect())
}

/// Why the last change isn't on the disk, and which version of Deckhand didn't work here.
pub fn in_status(see: &See<'_>, status: &mut StatusView) {
    status.not_saved = see.model.engine.not_saved().map(|why| see.line(why));
    status.failed_version = see.model.engine.setup().failed_version.clone();
}

fn answered() -> Refusal {
    Refusal::new(ErrorCode::AlreadyAnswered, "This was answered, or isn't asked any more.")
}

impl Handle<Own> for ConfirmAccept {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Some(question) = cx.model.engine.asks.remove(&self.ask) else {
            return (cx.model.above().machines.answer)(cx, self.ask, Some(self.token)).unwrap_or_else(|| Err(answered()));
        };
        let eligible = question.for_reader(cx.caller);
        let Question { asked, seen, token, .. } = question;
        let right = tokens_match(self.token.reveal(), token.reveal());
        if !eligible || !right || !may_answer(cx.caller.asker(&Given(cx.model)), asked.command.name(), &seen.about) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only somebody who was asked can agree to it."));
        }
        cx.waits_no_more(&asked.caller, self.ask);
        cx.turn.decided.push(Decided::Agreed(asked.id, seen));
        Ok(Done {}.into())
    }
}
/// (In the same time wherever they differ.)
pub fn tokens_match(one: &str, other: &str) -> bool {
    one.len() == other.len() && one.bytes().zip(other.bytes()).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

impl Handle<Own> for ConfirmCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Some(question) = cx.model.engine.asks.get(&self.ask) else {
            return (cx.model.above().machines.answer)(cx, self.ask, None).unwrap_or_else(|| Err(answered()));
        };
        if !question.may_cancel(cx.model, cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "This question isn't yours."));
        }
        let why = if question.asked.caller == *cx.caller && !cx.caller.is_user() {
            Refusal::new(ErrorCode::Cancelled, "It was cancelled.")
        } else {
            Refusal::new(ErrorCode::Declined, "The user doesn't want this.")
        };
        cx.turn_down(self.ask, why);
        Ok(Done {}.into())
    }
}

impl Handle<Own> for RequestCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if cx.life.get(self.request).is_none_or(|request| request.whole.asked.caller != *cx.caller) {
            return Err(Refusal::new(ErrorCode::NotFound, "None of your requests that still run has this id."));
        }
        cx.cancel(self.request, GivenUp::Refused);
        Ok(Done {}.into())
    }
}

impl Handle<Own> for RequestOutcome {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<RequestOutcomeReply> {
        let own = &cx.model.engine;
        let unknown = RequestOutcomeReply::Unknown(NoAnswer {});
        let mine = |by: &Caller, outcome| if by == cx.caller { outcome } else { unknown.clone() };
        if let Some(request) = cx.life.get(self.request) {
            return Ok(mine(&request.whole.asked.caller, RequestOutcomeReply::Running(NoAnswer {})).into());
        }
        if let Some(record) = own.requests.get(&self.request) {
            return Ok(mine(&record.by, record.told_to(cx.model, cx.caller).outcome(&cx.see())).into());
        }
        Ok(if own.never_ran(self.request) { RequestOutcomeReply::NotRun(NoAnswer {}) } else { unknown }.into())
    }
}

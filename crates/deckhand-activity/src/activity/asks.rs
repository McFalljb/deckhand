//! `ask_user`: a question to the user, for which its agent stops. It `NeedsUser` as long as the question is there.
//!
//! | What happens | The question | Its agent hears |
//! |---|---|---|
//! | the user answers, or doesn't want to | goes | the answer to its request. If nobody waits for that any more: news (`AnswerNews`) |
//! | its time is over, or its request is taken back, over whichever link | goes | `expired`, or `cancelled` |
//! | only whoever waited for it went, like a tool that its harness gave up | stays, with the time that it has | nothing yet |
//! | its agent's program ends, or another conversation begins there | goes | why, if its request still waits |
//!
//! No question outlives the core. But the user has seen it, so it was done (`Cx::is_noticed`): of a request that was open when the core ended
//! nobody can tell what came of it (`unknown`). And what the user answers is the end of that request in the same unit (`Cx::answers`), so
//! whoever comes back later hears it.
//!
//! **What the user writes gets to the agent as they typed it,** whichever way it goes: one that asks for a key needs it. Once it is there no
//! store has it like that any more. It is in no event and no view.

use std::{collections::BTreeSet, convert::Infallible, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::NeedsUser,
    agent::{AnswerNews, NewsItem, WaitsFor},
    caller::Caller,
    command::{
        agents::{AskOption, AskUser, AskUserReply, OPTIONS_MAX, may_write},
        desk::{AskAnswer, Done},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, RequestId},
    table::Table,
    text::{Line, Text, Wall},
    view::{AskRow, Asked, AskedByAgent, AskedInTerminal},
};

use super::{
    Activity, above, answered, asked,
    news::{Voice, tell},
    report, shown,
};
use crate::{
    engine::{Cx, GivenUp, Handle, Now, Outcome, Step, on},
    limits::{ASKS_PER_CALLER_MAX, FOR_USER_MAX},
    model::Model,
    views::See,
};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Question {
    pub agent: AgentId,
    by: Caller,
    /// What the agent waits for. `None`: whoever waited went.
    pub request: Option<RequestId>,
    question: Text,
    options: Vec<AskOption>,
    several: bool,
    only_options: bool,
    at: Wall,
    /// So long it can be answered, if whoever asked has said it.
    until: Option<(Moment, Wall)>,
}
impl Question {
    fn may_write(&self) -> bool {
        may_write(Some(&self.options), Some(self.only_options))
    }
    /// What the user says to it, if it can be said to this. Nothing at all: they don't want to answer.
    fn takes(&self, chosen: Vec<u32>, text: Option<Text>) -> Result<(Vec<Line>, Option<Text>), Refusal> {
        let refuse = |why: &str| Err(Refusal::new(ErrorCode::BadArguments, why));
        let places: BTreeSet<_> = chosen.into_iter().map(|place| place as usize).collect();
        // (in the words of whoever asked, and in their order)
        let Some(each) = places.into_iter().map(|place| Some(self.options.get(place)?.label.clone())).collect::<Option<Vec<_>>>() else {
            return refuse("That isn't the place of one of the options.");
        };
        let text = text.filter(|text| !text.as_str().trim().is_empty());
        match (each.len(), &text) {
            (2.., _) if !self.several => refuse("Only one of the options can be chosen."),
            (_, Some(_)) if !self.may_write() => refuse("The agent wants one of its options."),
            _ => Ok((each, text)),
        }
    }
}

impl Handle<Activity> for AskUser {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AskUserReply> {
        let Self { mut question, options, several, only_options, timeout_ms } = self;
        let agent = shown::itself(cx.caller).filter(|agent| cx.model[Activity].doing.get(agent).is_some_and(|doing| doing.runs()));
        let agent = agent.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand doesn't know this agent any more."))?;
        if cx.model[Activity].asks.iter().filter(|(_, ask)| ask.agent == agent).count() >= ASKS_PER_CALLER_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "The user has too many of your questions to answer already."));
        }
        let mut options = options.unwrap_or_default();
        if options.len() > OPTIONS_MAX {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("A question has at most {OPTIONS_MAX} options.")));
        }
        report::text(&mut question);
        options.iter_mut().flat_map(|option| [Some(&mut option.label), option.about.as_mut()]).flatten().for_each(report::line);
        let now = cx.now();
        let at_most = timeout_ms.map(|ms| Duration::from_millis(ms.get().into()).min(FOR_USER_MAX));
        let until = at_most.map(|at_most| (now.mono.after(at_most), Wall::at(now.wall.ms() + at_most.as_millis() as i64)));
        let is = |it: Option<bool>| it == Some(true);
        let ask = cx.new_id();
        cx.is_noticed();
        let it = Question { agent, by: cx.caller.clone(), request: cx.request(), question, options, several: is(several), only_options: is(only_options), at: now.wall, until };
        cx.model[Activity].asks.insert(ask, it);
        asked(cx, agent, NeedsUser { ask, waits_for: Some(WaitsFor::Question) });
        cx.wait(on::word(at_most.unwrap_or(FOR_USER_MAX)), Asks { ask })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Asks {
    ask: AskId,
}
impl Step for Asks {
    /// What the user says ends the request (`Cx::answers`), and no step goes on.
    type Came = Infallible;
    type Reply = AskUserReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Infallible, Refusal>) -> Outcome<AskUserReply> {
        let Err(why) = came;
        Err(if why.code() == ErrorCode::Timeout { Refusal::new(ErrorCode::Expired, "The user hasn't answered in that time.") } else { why })
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, _: &Refusal) {
        match why {
            GivenUp::Refused => _ = ends(cx, self.ask),
            GivenUp::Unheard => cx.model[Activity].asks.change(&self.ask).into_iter().for_each(|it| it.request = None),
        }
    }
}
/// The user isn't asked it any more.
fn ends(cx: &mut Cx<'_>, ask: AskId) -> Option<Question> {
    let it = cx.model[Activity].asks.remove(&ask)?;
    answered(cx, it.agent, ask);
    Some(it)
}
/// All that this agent asks: nobody is there any more who wants to know.
pub(super) fn end(cx: &mut Cx<'_>, agent: AgentId, why: &str) {
    let all: Vec<_> = cx.model[Activity].asks.iter().filter(|(_, it)| it.agent == agent).map(|(ask, _)| *ask).collect();
    for ask in all {
        ends(cx, ask);
        cx.answers(&Err(Refusal::new(ErrorCode::Cancelled, why)), |waits: &Asks| waits.ask == ask);
    }
}

/// Someone above `activity` who also publishes questions in `confirmations` and accepts `ask.answer` for them.
pub trait AskHandler: Sync {
    /// Returns `Some(...)` if this domain owns `ask`; `None` if it is not theirs.
    fn answer(&self, cx: &mut Cx<'_>, ask: AskId, chosen: Vec<u32>, text: Option<Text>) -> Option<Result<(), Refusal>>;
}

impl Handle<Activity> for AskAnswer {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Self { ask, chosen, text } = self;
        let Some(it) = cx.model[Activity].asks.get(&ask) else {
            for handler in above(cx.model).asks {
                if let Some(outcome) = handler.answer(cx, ask, chosen.clone().unwrap_or_default(), text.clone()) {
                    return outcome.map(|()| Done {}.into());
                }
            }
            return Err(Refusal::new(ErrorCode::AlreadyAnswered, "This was answered, or isn't asked any more."));
        };
        let (chosen, text) = it.takes(chosen.unwrap_or_default(), text)?;
        let Question { agent, request, question, .. } = ends(cx, ask).expect("just seen");
        let is_heard = request.is_some_and(|request| cx.is_there(request));
        let reply = if !is_heard {
            Err(Refusal::new(ErrorCode::Cancelled, "Nobody was there for the answer. It comes as news."))
        } else if chosen.is_empty() && text.is_none() {
            Err(Refusal::new(ErrorCode::Declined, "The user doesn't want to answer this."))
        } else {
            Ok(AskUserReply { ask, chosen: chosen.clone(), text: text.clone() })
        };
        cx.answers(&reply, |waits: &Asks| waits.ask == ask);
        if !is_heard {
            tell(cx, agent, NewsItem::Answer(AnswerNews { ask, question, chosen, text, part: None, parts: None, text_gone: None }), Voice::Wakes);
        }
        Ok(Done {}.into())
    }
}

/// What agents ask: with `ask_user`, and in their own terminals. Whoever isn't told what is said in a conversation isn't told this
/// either, and sees only that the agent needs the user.
pub fn in_confirmations(see: &See<'_>, all: &mut Table<AskId, AskRow>) {
    if !shown::is_told_all(see) {
        return;
    }
    let its = &see.model[Activity];
    let row = |agent: AgentId, ask: AskId, by: Caller, at: Wall, asked: Asked, until: Option<Wall>| {
        let known = its.agents.get(&agent).filter(|_| shown::is_shown(see, agent)).map(|row| &row.known)?;
        let row = AskRow { ask, by, at, asked, until, project: shown::project_of(see.model, agent), session: known.session, tab: known.tab };
        Some((ask, see.all(row)))
    };
    let by_agents = its.asks.iter().filter_map(|(ask, it)| {
        let asked = AskedByAgent { question: it.question.clone(), options: it.options.clone(), several: it.several, free_text: it.may_write() };
        row(it.agent, *ask, it.by.clone(), it.at, Asked::Question(asked), it.until.map(|(_, wall)| wall))
    });
    let in_terminals = its.doing.iter().filter(|(_, doing)| doing.runs()).flat_map(|(agent, doing)| {
        let by = Caller::Agent { agent: *agent, role: doing.activity.role() };
        let asked = |question: &Line| Asked::Terminal(AskedInTerminal { question: question.clone() });
        doing.activity.dialogs().filter_map(move |(ask, question, since)| row(*agent, ask, by.clone(), since, asked(question), None))
    });
    all.0.extend(by_agents.chain(in_terminals));
}

// ---- its time, once nobody waits for it. Until then the engine says that it is over

pub(super) fn next(its: &Activity) -> Option<Moment> {
    its.asks.iter().filter(|(_, it)| it.request.is_none()).filter_map(|(_, it)| it.until).map(|(until, _)| until).min()
}
pub(super) fn due(cx: &mut Cx<'_>, now: Now) {
    let is_late = |it: &Question| it.request.is_none() && it.until.is_some_and(|(until, _)| until <= now.mono);
    let late: Vec<_> = cx.model[Activity].asks.iter().filter(|(_, it)| is_late(it)).map(|(ask, _)| *ask).collect();
    late.into_iter().for_each(|ask| _ = ends(cx, ask));
}
pub(super) fn check(model: &Model) {
    let its = &model[Activity];
    for (ask, it) in its.asks.iter() {
        assert!(its.doing.get(&it.agent).is_some_and(|doing| doing.runs()), "{ask} is asked by nobody");
    }
}

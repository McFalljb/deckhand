//! `wait`: a request that is open until something is there that it is for, or until nothing can come any more.
//!
//! **An agent has one `wait`,** and what it is told stands in its queue (`news`), which outlasts it. Whoever else waits, like a script, has as
//! many as it wants, and what was said to one stands with that `wait` and ends with it.
//!
//! **What it is for is looked up when it begins,** and its rights with it: the tab that is meant then, and the line of a child among the
//! caller's tasks. An agent that isn't the caller's own is watched for as long as the `wait` lasts (`watch`).
//!
//! **Whether it is over is one question, asked anew each time that anything has changed** ([`is_over`]): is something held that it is for,
//! and else, can anything still come ([`can_come`])? So a question that ends, a watch that is taken back and an agent that goes end it, too.
//!
//! **Its end is one step,** whichever way it comes: `due` calls it when it is over, another `wait` or a hook closes it, its time is over, or
//! nobody wants it any more. Only the first and the third are answered with news.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::{AgentRef, News, NewsItem, ReplyNews, TaskKind, TaskRow, TimeNews, WaitAgent, WaitFor, WaitMail, WaitTask, WaitTime, Watched, WatchedFor},
    authority::{Is, Target, Verdict, decide},
    caller::Caller,
    command::{
        CommandName,
        agents::{Wait, WaitReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId, RequestId},
    news::{Closed, NeverGiven, Says},
    number::Count,
    policy::Reach,
};

use super::{
    Activity, agents, fits,
    news::{By, Voice, changes, is_shown, is_word, room, tell, with_the_answer},
    shown, watch,
};
use crate::{
    engine::{Cx, GivenUp, Handle, Now, Outcome, Step, on, tokens::Given},
    limits::FOR_USER_MAX,
    model::Model,
    tables::ANSWERED_ABOVE,
    views::See,
};

/// Whoever stands above `activity` and keeps what an agent asked, like `mail`. `tables::ANSWERED_ABOVE` names them.
pub trait Answered: Sync {
    /// What became of that question of this agent's.
    fn answer(&self, model: &Model, agent: AgentId, to: &MailId) -> Answer;
    /// Whether any answer is still to come for it.
    fn is_owed(&self, model: &Model, agent: AgentId) -> bool;
}
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// **Once it does, or it is certain that none will, that is told** (`tell`), whatever became of it.
    ToCome,
    /// That was told. This is what came of it.
    Over(ReplyNews),
    /// This agent never asked it, or nobody knows of it any more.
    NotYours,
}

/// Who waits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reader {
    Agent(AgentId),
    /// Somebody else, like a script: for as long as that lasts.
    Request(RequestId),
}
/// A `wait` that is open.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Open {
    pub request: RequestId,
    /// Whose rights count when they are told something.
    pub who: Caller,
    /// Empty: all that the caller has to do with.
    any: Vec<Wish>,
    /// (Of one for everything.) Somebody above owes it an answer. That one ends it: `Answer::ToCome`.
    is_owed: bool,
    /// When the time is over that it is for.
    at: Option<Moment>,
    /// Its step comes next.
    was_called: bool,
    /// What was said to somebody who isn't an agent.
    said: Vec<News>,
}
#[derive(Debug, Clone, PartialEq)]
struct Wish {
    what: WaitFor,
    /// The agent that it means, if it means one.
    agent: Option<AgentId>,
    /// Something was said of it. That uses it up, so whoever goes is told once.
    was_said: bool,
}
impl Wish {
    fn is_ended_by(&self, news: &NewsItem) -> bool {
        self.what.is_ended_by(news, |_| self.agent)
    }
}
impl Open {
    fn is_for(&self, news: &News) -> bool {
        if self.any.is_empty() { news.quiet != Some(true) } else { self.any.iter().any(|wish| wish.is_ended_by(&news.news)) }
    }
    /// Whether it still wants to hear of that agent, or of a tab without one.
    pub fn is_about(&self, of: Watched) -> bool {
        self.any.iter().filter(|wish| !wish.was_said).any(|Wish { what, agent, .. }| match of {
            Watched::Agent(of) => *agent == Some(of),
            Watched::Tab(tab) => matches!(what, WaitFor::Agent(WaitAgent { agent: AgentRef::Tab(it) }) if *it == tab && agent.is_none()),
        })
    }
}

// ---- the command

/// What is the caller's own.
const OWN: Target = Target::new(Reach::OwnSession, Is::Agent { started: true, taken_over: false, muted: false, other_account: false, atlas: false });

impl Handle<Activity> for Wait {
    /// Of several agents the one that asks for the most.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let see = cx.see();
        if cx.model[Activity].waits.iter().any(|(_, open)| Some(open.request) == cx.request()) {
            // (it was asked then, and what they are told is asked with that: the agent can be gone by now)
            return Ok(OWN);
        }
        let mut about = OWN;
        for what in self.any.iter().flatten() {
            let target = match what {
                WaitFor::Agent(WaitAgent { agent }) => watch::target_of(&see, *agent)?,
                _ => continue,
            };
            match decide(cx.caller.asker(&Given(cx.model)), CommandName::Wait, &target) {
                Verdict::Allow | Verdict::Granted if about != OWN => {}
                Verdict::Allow | Verdict::Granted | Verdict::Ask => about = target,
                Verdict::Refuse(_) => return Ok(target),
            }
        }
        Ok(about)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WaitReply> {
        let Self { any, timeout_ms, seen } = self;
        let request = cx.request().expect("a command is a request");
        let own = shown::itself(cx.caller).filter(|own| cx.model[Activity].queues.get(own).is_some());
        let reader = own.map_or(Reader::Request(request), Reader::Agent);
        if let Some(seen) = seen {
            let by = cx.link().map_or(By::Above, By::Link);
            let never = |NeverGiven| Refusal::new(ErrorCode::BadArguments, format!("You were never given news of the number {}.", seen.get()));
            own.map_or(Err(NeverGiven), |own| is_shown(cx, own, by, seen)).map_err(never)?;
        }
        let see = cx.see();
        let any = any.into_iter().flatten().map(|what| Ok(Wish { agent: whom(&see, own, &what)?, what, was_said: false })).collect::<Result<Vec<_>, Refusal>>()?;
        if any.is_empty() && own.is_none() {
            return Err(Refusal::new(ErrorCode::BadArguments, "Say what to wait for: `agent`, or `time_ms`. Only an agent has something that it started itself."));
        }
        let times = any.iter().filter_map(|wish| if let WaitFor::Time(WaitTime { ms }) = wish.what { Some(ms.get()) } else { None });
        let at = times.min().map(|ms| cx.now().mono.after(Duration::from_millis(ms.into())));
        let is_owed = own.is_some_and(|own| ANSWERED_ABOVE.iter().any(|above| above.is_owed(cx.model, own)));
        opens(cx, reader, Open { request, who: cx.caller.clone(), any, is_owed, at, was_called: false, said: vec![] });
        if is_over(cx.model, reader) {
            return Ok(answer(cx, reader, request)?.into());
        }
        let at_most = timeout_ms.map_or(FOR_USER_MAX, |ms| Duration::from_millis(ms.get().into()).min(FOR_USER_MAX));
        cx.wait(on::word(at_most), Waits { reader, request })
    }
}
/// Which agent it means, if it means one. An error: nobody could ever say that this happened.
fn whom(see: &See<'_>, own: Option<AgentId>, what: &WaitFor) -> Result<Option<AgentId>, Refusal> {
    let refuse = |code, why: &str| Err(Refusal::new(code, why));
    let (own, task) = match (what, own) {
        (WaitFor::Time(_), _) => return Ok(None),
        (WaitFor::Agent(WaitAgent { agent }), _) => {
            return match watch::find(see, *agent)? {
                Watched::Agent(agent) if Some(agent) == own => refuse(ErrorCode::WrongKind, "This is you. Wait for what you have started, or for another agent."),
                Watched::Agent(agent) => Ok(Some(agent)),
                Watched::Tab(_) => Ok(None),
            };
        }
        (WaitFor::Reply(_) | WaitFor::Task(_), None) => return refuse(ErrorCode::BadArguments, "Only an agent has tasks, and questions to other agents. Wait for an `agent`."),
        (WaitFor::Reply(WaitMail { mail }), Some(own)) => {
            let is_its = ask_above(see.model, own, mail) != Answer::NotYours;
            return if is_its { Ok(None) } else { refuse(ErrorCode::NotFound, &format!("You have asked nobody anything with {mail}.")) };
        }
        (WaitFor::Task(WaitTask { task }), Some(own)) => (own, *task),
    };
    let its = &see.model[Activity];
    let child = its.children(own).find(|child| its.as_task(*child).is_some_and(|line| line.task == task));
    let is_its = its.doing.get(&own).is_some_and(|doing| doing.activity.tasks().any(|line| line.task == task));
    // (one that ended a while ago is only among what it was told)
    let is_told = || its.news_of(own).any(|piece| matches!(&piece.news.news, NewsItem::Task(it) if it.task.task == task));
    if child.is_some() || is_its || is_told() { Ok(child) } else { refuse(ErrorCode::NotFound, &format!("You have no task {task}.")) }
}
fn ask_above(model: &Model, own: AgentId, mail: &MailId) -> Answer {
    ANSWERED_ABOVE.iter().map(|above| above.answer(model, own, mail)).find(|answer| *answer != Answer::NotYours).unwrap_or(Answer::NotYours)
}
/// What is so already of what it is for is said now, unless something is held for it anyway.
fn opens(cx: &mut Cx<'_>, reader: Reader, open: Open) {
    if let Reader::Agent(agent) = reader {
        let before = changes(cx, agent, |queue, _| queue.open_wait(open.request));
        closed(cx, agent, before.flatten());
        agents::stirs(cx, agent);
    }
    let any = open.any.clone();
    cx.model[Activity].waits.insert(reader, open);
    for Wish { what, agent, .. } in any {
        if is_over(cx.model, reader) {
            return;
        }
        let news = match (&what, reader) {
            (WaitFor::Agent(WaitAgent { agent: AgentRef::Tab(tab) }), _) if agent.is_none() => watch::already(cx.model, reader, Watched::Tab(*tab)),
            (WaitFor::Agent(_), _) => watch::already(cx.model, reader, Watched::Agent(agent.expect("it was found"))),
            (WaitFor::Reply(WaitMail { mail }), Reader::Agent(own)) => {
                if let Answer::Over(it) = ask_above(cx.model, own, mail) {
                    Some(NewsItem::Reply(it))
                } else {
                    None
                }
            }
            _ => None,
        };
        news.into_iter().for_each(|news| says(cx, reader, news));
    }
}

// ---- whether it is over

/// Something is held that it is for, or nothing can come any more.
pub(super) fn is_over(model: &Model, reader: Reader) -> bool {
    let its = &model[Activity];
    let Some(open) = its.waits.get(&reader) else { return false };
    match reader {
        Reader::Request(_) => !open.said.is_empty(),
        Reader::Agent(agent) => {
            its.queues.get(&agent).is_some_and(|queue| queue.ends_wait(its.news_of(agent), |news| open.is_for(news) || is_word(its, agent, &news.news))) || !can_come(model, agent, open)
        }
    }
}
/// Whether anything of what it is for can still happen, as far as this agent may know. One that is to give it a result it is told of
/// whoever that is, and has it among its tasks. Of any other that it started it knows what it is shown.
fn can_come(model: &Model, own: AgentId, open: &Open) -> bool {
    let its = &model[Activity];
    let tasks = || its.doing.get(&own).into_iter().flat_map(|doing| doing.activity.tasks()).filter(|task| task.ended.is_none());
    let runs = |child: AgentId| its.as_task(child).is_some_and(|line| line.ended.is_none());
    if open.any.is_empty() {
        let works = |child| shown::is_shown_to(model, own, child) && !watch::so_now(model, Watched::Agent(child)).contains(&WatchedFor::Finished);
        // (a server is there to run)
        return tasks().any(|task| task.kind != TaskKind::Detached)
            || its.children(own).any(|child| runs(child) || works(child))
            || its.watches.get(&own).is_some()
            || its.asks.iter().any(|(_, asked)| asked.agent == own && asked.request.is_none())
            || open.is_owed;
    }
    open.any.iter().any(|wish| match (&wish.what, wish.agent) {
        (WaitFor::Time(_) | WaitFor::Agent(_) | WaitFor::Reply(_), _) => true,
        (WaitFor::Task(WaitTask { task }), Some(child)) => runs(child) && its.as_task(child).is_some_and(|line| line.task == *task),
        (WaitFor::Task(WaitTask { task }), None) => tasks().any(|line| line.task == *task),
    })
}

// ---- what is said to it

/// To an agent it is news, and to anybody else it is said with the end of their `wait`.
pub(super) fn says(cx: &mut Cx<'_>, reader: Reader, news: NewsItem) {
    if let Reader::Agent(agent) = reader {
        return tell(cx, agent, news, Voice::Wakes);
    }
    let at = cx.now().wall;
    is_said(cx, reader, &news);
    if let Some(open) = cx.model[Activity].waits.change(&reader) {
        for news in fits::pieces_of(news) {
            let seq = Count::from(open.said.len() as u32 + 1);
            open.said.push(News { seq, at, news, quiet: None });
        }
    }
}
/// This reader was told that, or will be.
pub(super) fn is_said(cx: &mut Cx<'_>, reader: Reader, news: &NewsItem) {
    let its = &mut cx.model[Activity];
    let is_used = |wish: &Wish| !wish.was_said && wish.is_ended_by(news);
    if its.waits.get(&reader).is_some_and(|open| open.any.iter().any(is_used)) {
        let open = its.waits.change(&reader).expect("just seen");
        open.any.iter_mut().filter(|wish| is_used(wish)).for_each(|wish| wish.was_said = true);
    }
}
/// What this reader wants to hear of an agent, or a tab, that it waits for. Whoever started it hears each time that it needs the user, and
/// would else be told the same again and again.
pub(super) fn wants(its: &Activity, reader: Reader, of: Watched) -> &'static [WatchedFor] {
    let is_its = if let Watched::Agent(agent) = of { its.parent(agent).map(Reader::Agent) == Some(reader) } else { false };
    if is_its { &[WatchedFor::Finished, WatchedFor::Exited] } else { WatchedFor::ALL }
}

// ---- its end

#[derive(Debug, Clone, PartialEq)]
struct Waits {
    reader: Reader,
    request: RequestId,
}
impl Step for Waits {
    /// It is over, or another one closed it.
    type Came = Result<(), Refusal>;
    type Reply = WaitReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<WaitReply> {
        match came {
            Ok(called) => called?,
            // (it lasted as long as it was allowed to)
            Err(why) if why.code() == ErrorCode::Timeout => {}
            Err(why) => return Err(why),
        }
        Ok(answer(cx, self.reader, self.request)?.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if cx.model[Activity].waits.get(&self.reader).is_some_and(|open| open.request == self.request) {
            shuts(cx, self.reader);
            if let Reader::Agent(agent) = self.reader {
                changes(cx, agent, |queue, _| queue.wait_dropped(self.request));
            }
        }
    }
}
fn answer(cx: &mut Cx<'_>, reader: Reader, request: RequestId) -> Result<WaitReply, Refusal> {
    let its = &cx.model[Activity];
    let is_over = is_over(cx.model, reader);
    let open = its.waits.get(&reader).filter(|open| open.request == request);
    let open = open.ok_or_else(|| Refusal::new(ErrorCode::Cancelled, "This `wait` isn't open any more."))?.clone();
    let reply = match reader {
        Reader::Request(_) => Says { is_over, ..Says::default() }.with(open.said, None, false, room()),
        Reader::Agent(agent) => {
            let running: Vec<TaskRow> = shown::works(&cx.see(), agent, false).into_iter().filter(|task| task.ended.is_none()).collect();
            let says = Says { running, comes: can_come(cx.model, agent, &open), is_over };
            with_the_answer(cx, agent, |queue, its, by| queue.answer(its, by, request, says, room())).flatten().expect("it is open")
        }
    };
    shuts(cx, reader);
    Ok(cx.see().all(reply))
}
/// (Until now it was quiet because it waited.)
fn shuts(cx: &mut Cx<'_>, reader: Reader) {
    cx.model[Activity].waits.remove(&reader);
    if let Reader::Agent(agent) = reader {
        agents::stirs(cx, agent);
    }
}
/// Its queue has closed it, for a reason that its request is told.
pub(super) fn closed(cx: &mut Cx<'_>, agent: AgentId, closed: Option<Closed>) {
    if let Some(closed) = closed {
        shuts(cx, Reader::Agent(agent));
        cx.end(&Err(closed.into()), |waits: &Waits| waits.request == closed.0);
    }
}

// ---- its time

pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let at = |(reader, open): (&Reader, &Open)| if !open.was_called && is_over(model, *reader) { Some(now.mono) } else { open.at };
    model[Activity].waits.iter().filter_map(at).min()
}
pub(super) fn due(cx: &mut Cx<'_>, now: Now) {
    let late: Vec<_> = cx.model[Activity].waits.iter().filter(|(_, open)| open.at.is_some_and(|at| at <= now.mono)).map(|(reader, _)| *reader).collect();
    for reader in late {
        cx.model[Activity].waits.change(&reader).expect("just seen").at = None;
        says(cx, reader, NewsItem::Time(TimeNews {}));
    }
    let its = &cx.model[Activity];
    let over: Vec<_> = its.waits.iter().filter(|(reader, open)| !open.was_called && is_over(cx.model, **reader)).map(|(reader, open)| (*reader, open.request)).collect();
    for (reader, request) in over {
        cx.model[Activity].waits.change(&reader).expect("just seen").was_called = true;
        cx.end(&Ok(()), |waits: &Waits| waits.request == request);
    }
}

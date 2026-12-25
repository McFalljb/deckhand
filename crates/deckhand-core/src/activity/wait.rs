//! `wait`: a request that is open until something is there that it is for. What that is, the queue of whoever waits says (`news`).
//!
//! **An agent has one `wait`,** and a queue that outlasts it. Whoever else waits, like a script, has as many as it wants, and with each a
//! queue of its own that ends with it.
//!
//! **What it is for is looked up when it begins,** and its rights with it: the tab that is meant then, and the line of a child among the
//! caller's tasks. An agent that isn't the caller's own is watched for as long as the `wait` lasts (`watch`).
//!
//! **Its end is one step,** whichever way it comes: `due` calls it when the queue has something for it, another `wait` or a hook closes it,
//! its time is over, or nobody wants it any more. Only the first and the third are answered with news.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::{AgentRef, NewsItem, TaskKind, TaskRow, TimeNews, WaitAgent, WaitFor, WaitMail, WaitTask, WaitTime, Watched, WatchedFor},
    authority::{Is, Target, Verdict, decide},
    caller::Caller,
    catalogue::ANSWER_BYTES,
    command::{
        CommandName,
        agents::{Wait, WaitReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId, RequestId},
    news::{Closed, NeverGiven, Queue},
    policy::Reach,
};

use super::{
    Activity,
    news::{Reader, Voice, changes, goes_over, puts, was_shown},
    shown, watch,
};
use crate::{
    engine::{Cx, Handle, Now, Outcome, Step, on, tokens::Given},
    limits::FOR_USER_MAX,
    model::Model,
    tables::ANSWERED_ABOVE,
    views::See,
};

/// Whoever stands above `activity` and keeps what an agent asked, like `mail`. `tables::ANSWERED_ABOVE` names them.
pub trait Answered: Sync {
    /// Whether an answer is still to come for this agent: to that question to another agent, or, without one, to anything at all. **Once it
    /// isn't, that was told** (`tell`), whatever became of it.
    fn is_to_come(&self, model: &Model, agent: AgentId, to: Option<&MailId>) -> bool;
}

/// A `wait` that is open.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Open {
    pub request: RequestId,
    /// Whose rights count when they are told something.
    pub who: Caller,
    /// Each with the agent that it means, if it means one. Empty: all that the caller has to do with.
    any: Vec<(WaitFor, Option<AgentId>)>,
    /// When the time is over that it is for.
    at: Option<Moment>,
    /// Its step comes next.
    pub was_called: bool,
}
impl Open {
    fn is_for(&self, news: &NewsItem) -> bool {
        self.any.iter().any(|(what, agent)| what.is_ended_by(news, |_| *agent))
    }
    /// Whether it is for that agent, or for a tab without one.
    pub fn is_about(&self, of: Watched) -> bool {
        self.any.iter().any(|(what, agent)| match of {
            Watched::Agent(of) => *agent == Some(of),
            Watched::Tab(tab) => matches!(what, WaitFor::Agent(WaitAgent { agent: AgentRef::Tab(it) }) if *it == tab && agent.is_none()),
        })
    }
    fn agents(&self) -> impl Iterator<Item = AgentId> {
        self.any.iter().filter_map(|(_, agent)| *agent)
    }
}
/// Whether this ends the `wait` that a reader has open.
pub(super) fn is_for(its: &Activity, reader: Reader, news: &NewsItem, quiet: bool) -> bool {
    its.waits.get(&reader).is_some_and(|open| if open.any.is_empty() { !quiet } else { open.is_for(news) })
}

// ---- the command

/// What is the caller's own.
const OWN: Target = Target::new(Reach::OwnSession, Is::Agent { started: true, taken_over: false, muted: false, other_account: false, atlas: false });

impl Handle for Wait {
    /// Of several agents the one that asks for the most.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let see = cx.see();
        if cx.model.activity.waits.iter().any(|(_, open)| Some(open.request) == cx.request()) {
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
        let own = shown::itself(cx.caller).filter(|own| cx.model.activity.queues.get(&Reader::Agent(*own)).is_some());
        let reader = own.map_or(Reader::Request(request), Reader::Agent);
        if let Some(seen) = seen {
            let never = |NeverGiven| Refusal::new(ErrorCode::BadArguments, format!("You were never given news of the number {}.", seen.get()));
            own.map_or(Err(NeverGiven), |own| was_shown(cx, own, seen)).map_err(never)?;
        }
        let see = cx.see();
        let any = any.into_iter().flatten().map(|what| is_known(&see, own, &what).map(|agent| (what, agent))).collect::<Result<Vec<_>, _>>()?;
        if any.is_empty() && own.is_none() {
            return Err(Refusal::new(ErrorCode::BadArguments, "Say what to wait for: `agent`, or `time_ms`. Only an agent has something that it started itself."));
        }
        let times = any.iter().filter_map(|(what, _)| if let WaitFor::Time(WaitTime { ms }) = what { Some(ms.get()) } else { None });
        let at = times.min().map(|ms| cx.now().mono.after(Duration::from_millis(ms.into())));
        opens(cx, reader, Open { request, who: cx.caller.clone(), any, at, was_called: false });
        if cx.model.activity.queues.get(&reader).is_some_and(|queue| queue.over().is_some()) {
            return Ok(answer(cx, reader, request)?.into());
        }
        let at_most = timeout_ms.map_or(FOR_USER_MAX, |ms| Duration::from_millis(ms.get().into()).min(FOR_USER_MAX));
        cx.wait(on::word(at_most), Waits { reader, request })
    }
}
/// Which agent it means, if it means one. An error: nobody could ever say that this happened.
fn is_known(see: &See<'_>, own: Option<AgentId>, what: &WaitFor) -> Result<Option<AgentId>, Refusal> {
    let refuse = |code, why: &str| Err(Refusal::new(code, why));
    let task = match (what, own) {
        (WaitFor::Time(_), _) | (WaitFor::Reply(_), Some(_)) => return Ok(None),
        (WaitFor::Agent(WaitAgent { agent }), _) => {
            return match watch::find(see, *agent)? {
                Watched::Agent(agent) if Some(agent) == own => refuse(ErrorCode::WrongKind, "This is you. Wait for what you have started, or for another agent."),
                Watched::Agent(agent) => Ok(Some(agent)),
                Watched::Tab(_) => Ok(None),
            };
        }
        (WaitFor::Reply(_) | WaitFor::Task(_), None) => return refuse(ErrorCode::BadArguments, "Only an agent has tasks, and questions to other agents. Wait for an `agent`."),
        (WaitFor::Task(WaitTask { task }), Some(_)) => *task,
    };
    let (its, own) = (&see.model.activity, own.expect("just seen"));
    let child = its.children(own).find(|child| its.as_task(*child).is_some_and(|line| line.task == task));
    let is_its = its.doing.get(&own).is_some_and(|doing| doing.activity.tasks().any(|line| line.task == task));
    // (one that ended a while ago is only among what it was told)
    let is_told = |queue: &Queue| queue.shown().chain(queue.waiting()).any(|news| matches!(&news.news, NewsItem::Task(it) if it.task.task == task));
    if child.is_some() || is_its || its.queues.get(&Reader::Agent(own)).is_some_and(is_told) {
        return Ok(child);
    }
    refuse(ErrorCode::NotFound, &format!("You have no task {task}."))
}
fn opens(cx: &mut Cx<'_>, reader: Reader, open: Open) {
    let may_come = may_come(cx.model, reader, &open);
    if let Reader::Request(_) = reader {
        cx.model.activity.queues.insert(reader, Queue::default());
    }
    let before = changes(cx, reader, |queue| queue.open_wait(open.request, |news| open.is_for(news), may_come));
    closed(cx, reader, before.flatten());
    let agents: Vec<_> = open.agents().collect();
    cx.model.activity.waits.insert(reader, open);
    for agent in agents {
        // What it is for is so already: that is told now, and once.
        let its = &cx.model.activity;
        let is_open = its.queues.get(&reader).is_some_and(|queue| queue.over().is_none());
        // (whoever started it hears each time that it needs the user, and would else be told the same again and again)
        let is_told = |so: &WatchedFor| *so == WatchedFor::NeedsUser && its.parent(agent).map(Reader::Agent) == Some(reader);
        if let Some(so) = watch::is_now(its, agent).filter(|so| is_open && !is_told(so)) {
            let news = watch::news_of(cx.model, reader, Watched::Agent(agent), Some(so));
            puts(cx, reader, news, Voice::Wakes);
        }
    }
}
/// Whether anything of what it is for can still happen. If not, it ends at once.
fn may_come(model: &Model, reader: Reader, open: &Open) -> bool {
    let its = &model.activity;
    let Reader::Agent(own) = reader else { return true };
    let is_to_come = |to: Option<&MailId>| ANSWERED_ABOVE.iter().any(|above| above.is_to_come(model, own, to));
    let runs = |task: &TaskRow| task.ended.is_none();
    if open.any.is_empty() {
        let mut tasks = its.doing.get(&own).into_iter().flat_map(|doing| doing.activity.tasks());
        // (a server is there to run, and an agent in a tab that has nothing to do gets nothing done)
        return tasks.any(|task| runs(task) && task.kind != TaskKind::Detached)
            || its.children(own).any(|child| its.is_at_work(child) || its.is_woken(child))
            || its.watches.get(&own).is_some()
            || its.asks.iter().any(|(_, asked)| asked.agent == own && asked.request.is_none())
            || is_to_come(None);
    }
    open.any.iter().any(|(what, agent)| match (what, agent) {
        (WaitFor::Time(_) | WaitFor::Agent(_), _) => true,
        (WaitFor::Reply(WaitMail { mail }), _) => is_to_come(Some(mail)),
        (WaitFor::Task(WaitTask { task }), Some(child)) => its.as_task(*child).is_some_and(|line| line.task == *task && runs(&line)),
        (WaitFor::Task(WaitTask { task }), None) => its.doing.get(&own).is_some_and(|doing| doing.activity.tasks().any(|line| line.task == *task && runs(line))),
    })
}

// ---- its end

#[derive(Debug, Clone, PartialEq)]
struct Waits {
    reader: Reader,
    request: RequestId,
}
impl Step for Waits {
    /// There is something for it, or another one closed it.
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
    fn given_up(self, cx: &mut Cx<'_>) {
        if cx.model.activity.waits.get(&self.reader).is_some_and(|open| open.request == self.request) {
            changes(cx, self.reader, |queue| queue.wait_dropped(self.request));
            is_over(cx, self.reader);
        }
    }
}
fn answer(cx: &mut Cx<'_>, reader: Reader, request: RequestId) -> Result<WaitReply, Refusal> {
    if cx.model.activity.waits.get(&reader).is_none_or(|open| open.request != request) {
        return Err(Refusal::new(ErrorCode::Cancelled, "This `wait` isn't open any more."));
    }
    let see = cx.see();
    let running: Vec<_> = if let Reader::Agent(agent) = reader { shown::works(&see, agent, false).into_iter().filter(|task| task.ended.is_none()).collect() } else { vec![] };
    let room = ANSWER_BYTES as usize;
    // (what runs for one agent can fill an answer by itself: then the news has the half of it all the same)
    let taken = serde_json::to_vec(&running).expect("it is JSON").len().min(room / 2);
    let reply = changes(cx, reader, |queue| queue.answer(request, running, room - taken)).flatten().expect("it is open");
    is_over(cx, reader);
    let link = cx.link();
    goes_over(cx, reader, link);
    // (somebody else has no last results)
    let last = reply.last.filter(|_| matches!(reader, Reader::Agent(_)));
    Ok(cx.see().all(WaitReply { last, ..reply }))
}
/// Whoever waited for that isn't answered any more, or was just now.
fn is_over(cx: &mut Cx<'_>, reader: Reader) {
    let its = &mut cx.model.activity;
    its.waits.remove(&reader);
    if let Reader::Request(_) = reader {
        its.queues.remove(&reader);
    }
}
/// Its queue has closed it, for a reason that its request is told.
pub(super) fn closed(cx: &mut Cx<'_>, reader: Reader, closed: Option<Closed>) {
    if let Some(closed) = closed {
        is_over(cx, reader);
        cx.end(&Err(closed.into()), |waits: &Waits| waits.request == closed.0);
    }
}
/// Its queue has something for it.
pub(super) fn calls(cx: &mut Cx<'_>, reader: Reader, request: RequestId) {
    cx.model.activity.waits.change(&reader).expect("it is open").was_called = true;
    cx.end(&Ok(()), |waits: &Waits| waits.request == request);
}

// ---- its time

pub(super) fn next(its: &Activity) -> Option<Moment> {
    its.waits.iter().filter_map(|(_, open)| open.at).min()
}
pub(super) fn due(cx: &mut Cx<'_>, now: Now) {
    let late: Vec<_> = cx.model.activity.waits.iter().filter(|(_, open)| open.at.is_some_and(|at| at <= now.mono)).map(|(reader, _)| *reader).collect();
    for reader in late {
        cx.model.activity.waits.change(&reader).expect("just seen").at = None;
        puts(cx, reader, NewsItem::Time(TimeNews {}), Voice::Wakes);
    }
}

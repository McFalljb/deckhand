//! The agents that agents start for a result. **Each belongs to whoever started it:** it can never do more than that one may (`policy`), that
//! one hears once how it ended (`activity`), and it runs for nobody else.
//!
//! | It is | says |
//! |---|---|
//! | starting | `start::is_starting` |
//! | at work, waiting for somebody, parked, or nobody knows | `activity::does` |
//! | done, and still ending | `activity` has its result, and `launch::may_run` isn't `No` yet |
//! | ended, and can go on with `agent.resume` | `activity` says how, and there is no program of it any more |
//! | there for nobody | `activity::starter`: there is none. Then it is ended, and its record goes with it |
//!
//! So here stands only what nobody else has: what it was started for, how long it may be at work, and whether it may start agents.
//!
//! **There for nobody** is one whose starter is gone for good: its tab was closed, it was forgotten, or it began another conversation. That is
//! asked as a fact and not as something that happens, so the next core ends it, too. Whoever is *stopped* takes those along that it started, in the
//! same unit (`agents::ends`). That a starter's program has only ended, crashed or starts again is neither, nor is that nobody knows yet
//! how it is: its row says whose they are all the while.

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    caller::{AgentRole, Caller},
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId},
    policy::Reach,
    text::{Line, Text},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

use super::{
    agents::{self, Its, Where, ends, tab_of},
    membership::not_now,
    start::{Start, asks_for, drops, is_starting, is_wanted},
};
use crate::{
    activity,
    engine::{Cx, Warning},
    harness::{self, Wish},
    launch::{self, MayRun, Owner},
    limits::CHILDREN_MAX,
    model::{self, Model},
    policy,
    workspace::OpenIn,
};

const GOES_ON: &str = "Go on where you stopped.";
const FOR_NOBODY: &str = "Whoever started it isn't there any more.";
pub(super) const STARTER_STOPPED: &str = "Whoever started it was stopped.";

/// (No `Debug`: that ends in logs, and here is a prompt.)
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Child {
    pub(super) its: Its,
    /// What it was started for, for whoever wants it done once more.
    prompt: Text,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model: Option<Line>,
    /// As its profile had it when it started last.
    #[serde(default)]
    may_start_agents: bool,
    /// So long it may be at work, in milliseconds. `None`: as the setting says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at_most: Option<u64>,
    /// So long it has been at work in this run, but for what is counted since `since`: this moment of that start of the machine.
    #[serde(default)]
    spent: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<(String, Moment)>,
}

/// What is known of it. `None`: it is no such agent, or this core can't read it. **That one is an agent's all the same** (`has_child`): whoever
/// only wants to know which there are asks `all`, and whatever its row would allow it hasn't.
fn row(model: &Model, agent: AgentId) -> Option<&Child> {
    model.sessions.children.get(&agent)
}
pub(super) fn all(model: &Model) -> impl Iterator<Item = AgentId> {
    model.sessions.children.iter().map(|(agent, _)| *agent).chain(model.sessions.children.unread())
}
/// Whoever started it. (`activity` knows of it only once it was started.)
pub(super) fn starter(model: &Model, agent: AgentId) -> Option<AgentId> {
    if activity::does(model, agent).is_none() {
        return row(model, agent)?.its.whose;
    }
    activity::starter(model, agent).filter(|_| model.sessions.has_child(agent))
}
/// The agent at the top, which is nobody's child. (Whoever starts one was there before it, so this ends.)
fn first_starter(model: &Model, agent: AgentId) -> AgentId {
    starter(model, agent).map_or(agent, |starter| first_starter(model, starter))
}
/// There can be a program of it, now or in a moment.
pub(super) fn runs(model: &Model, agent: AgentId) -> bool {
    is_starting(model, agent) || programs(model, agent).next().is_some()
}
pub(super) fn programs(model: &Model, agent: AgentId) -> impl Iterator<Item = ChildKey> {
    let its = [harness::started(model, agent).map(|its| its.child), harness::begins(model, agent)];
    its.into_iter().flatten().filter(|child| launch::may_run(model, *child) != MayRun::No)
}
/// Those of this agent that run, or are about to, and all that those have started: also if one in between has ended.
pub(super) fn of(model: &Model, agent: AgentId) -> Vec<AgentId> {
    let is_below = |child: AgentId| std::iter::successors(starter(model, child), |it| starter(model, *it)).any(|it| it == agent);
    all(model).filter(|child| is_below(*child) && runs(model, *child)).collect()
}
/// What ends with an agent, for whoever is about to end it for good.
pub(super) fn end_with(model: &Model, agent: AgentId) -> Option<Warning> {
    let all = of(model, agent);
    let words = match all.len() {
        0 => return None,
        1 => "An agent that it started is at work, and ends with it.".into(),
        many => format!("{many} agents that it started are at work, and end with it."),
    };
    Some(Warning::new(&all, words))
}
/// The session of whoever started it, or of whoever started that one.
pub(super) fn session_of(model: &Model, agent: AgentId) -> Option<SessionId> {
    let tab = tab_of(model, first_starter(model, agent))?;
    model.sessions.tab(tab).ok().map(|tab| tab.session)
}

// ---- one that is to start

/// Where it is to be: with whoever starts it, in their folder if they name none.
pub(super) fn beside(cx: &Cx<'_>, starter: Option<AgentId>) -> Result<Where, Refusal> {
    let model = &*cx.model;
    let starter = starter.ok_or_else(|| Refusal::new(ErrorCode::WrongKind, "Only an agent has agents that work for it. Give this one a place of its own."))?;
    let session = tab_of(model, starter).map_or_else(|| session_of(model, starter), |tab| Some(model.sessions.tab(tab).ok()?.session)).or_else(|| super::panes::own_session(cx));
    let theirs = || model.sessions.session(session?).ok()?.works_in().map(|it| it.folder.clone());
    let folder = harness::started(model, starter).map(|its| its.folder.clone()).or_else(theirs);
    let folder = folder.ok_or_else(|| not_now("Deckhand doesn't know in which folder you work. Say in which `folder` it is to work."))?;
    let project = policy::origin(model, &starter).and_then(|origin| origin.project);
    Ok(Where { session, open: OpenIn { folder, project, alone: false }, at: Reach::OwnSession, named: None, beside: false })
}
/// Whether whoever asks may have agents start at all.
pub(super) fn may_start(cx: &Cx<'_>, who: Option<AgentId>) -> Result<(), Refusal> {
    match who.filter(|who| cx.model.sessions.has_child(*who)) {
        Some(who) if row(cx.model, who).is_none_or(|its| !its.may_start_agents) => Err(Refusal::new(
            ErrorCode::GivenLess,
            "An agent that another one started for a result starts none itself, unless its profile says so. Do it yourself, or say in your result what is left.",
        )),
        _ => Ok(()),
    }
}
/// Its row, **before anybody else knows of it.**
pub(super) fn comes(cx: &mut Cx<'_>, its: Its, prompt: Text, model: Option<Line>) {
    let (agent, may_start_agents, at_most, spent, since) = (its.agent, false, None, 0, None);
    cx.model.sessions.children.insert(agent, Child { its, prompt, model, may_start_agents, at_most, spent, since });
}
/// **Whoever started it handles it, and the user:** no other agent, none that works beside it, and not itself. What Atlas may, and a program
/// of the user's, `authority` says. (Of one in a tab this says nothing.)
pub(super) fn is_theirs(cx: &Cx<'_>, agent: AgentId) -> Result<(), Refusal> {
    match cx.caller {
        Caller::Agent { agent: own, role } if *role != AgentRole::Atlas && cx.model.sessions.has_child(agent) => {
            if *own == agent {
                return Err(not_now("This is you yourself."));
            }
            let is_its = starter(cx.model, agent) == Some(*own);
            if is_its { Ok(()) } else { Err(Refusal::new(ErrorCode::UserOnly, "It works for another agent. Only that one handles it, and the user.")) }
        }
        _ => Ok(()),
    }
}
/// Whether it is there for somebody, and there is room for it beside those that work for the same first starter. It has its place itself, if it is there already.
pub(super) fn has_room(cx: &Cx<'_>, agent: AgentId) -> Result<(), Refusal> {
    let model = &*cx.model;
    if !model.sessions.has_child(agent) {
        return Ok(());
    }
    if row(model, agent).is_none() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this agent is for, and this one can't read it."));
    }
    if activity::does(model, agent).is_some() && starter(model, agent).is_none() {
        return Err(Refusal::new(ErrorCode::Gone, "Whoever started it isn't there any more, so it doesn't go on. Start another one."));
    }
    let first = first_starter(model, agent);
    let others: Vec<_> = at_work(model, first).filter(|it| *it != agent).collect();
    if others.len() < CHILDREN_MAX {
        return Ok(());
    }
    let shown: Vec<_> = others.iter().filter(|it| activity::is_shown(&cx.see(), **it)).map(|it| it.to_string()).collect();
    let named = if shown.is_empty() { String::new() } else { format!(": {}", shown.join(", ")) };
    Err(Refusal::new(ErrorCode::QueueFull, format!("{} agents work here already, and more can't at once{named}. Wait until one has ended, or end one of yours with `agent.stop`.", others.len())))
}
fn at_work(model: &Model, first: AgentId) -> impl Iterator<Item = AgentId> {
    all(model).filter(move |child| first_starter(model, *child) == first && runs(model, *child))
}
/// What it is told, and with which model, now that it goes on: it does nothing without a prompt, and ends with the turn. `anew`: it has nothing yet that it
/// could go on with, or isn't to.
pub(super) fn is_told(model: &Model, start: &Start, anew: bool) -> Option<(Text, Option<Line>)> {
    let its = row(model, start.agent)?;
    let first = || if anew { its.prompt.clone() } else { Text::new(GOES_ON).expect("it is one") };
    Some((start.prompt.clone().unwrap_or_else(first), its.model.clone().filter(|_| start.anew)))
}
/// The holder is told to start it. This is a new run, and its time begins anew.
pub(super) fn began(cx: &mut Cx<'_>, wish: &Wish) {
    let picked = wish.picked.as_ref();
    let Some(its) = cx.model.sessions.children.change(&wish.agent) else { return };
    its.may_start_agents = picked.is_some_and(|it| it.may_start_agents);
    its.at_most = picked.and_then(|it| it.at_most).map(in_ms);
    (its.spent, its.since) = (0, None);
    // (`anew` is as it was at first, whatever whoever started it runs on by then)
    its.model = its.model.take().or_else(|| picked.and_then(|it| it.model.clone()));
    counts(cx, wish.agent);
    if wish.anew {
        end_nobodys(cx);
    }
}
fn in_ms(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

// ---- what becomes of it

/// A start came to nothing. One that never ran is nobody's any more, and its key is free again.
pub(super) fn came_to_nothing(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model.sessions.has_child(agent) && harness::started(cx.model, agent).is_none() {
        if activity::is_there(cx.model, agent) {
            activity::forgotten(cx, agent);
        }
        goes(cx, agent);
    }
}
fn goes(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model.sessions.has_child(agent) {
        let sessions = &mut cx.model.sessions;
        sessions.children.remove(&agent);
        sessions.children.let_go_of(|it| it == Some(&agent));
        sessions.first.remove(&agent);
        sessions.tries.remove(&agent);
        // (somebody may just be having it go on)
        drops(cx, agent, &Refusal::new(ErrorCode::Gone, FOR_NOBODY));
    }
}
/// **What comes of a run of it, by its launch.** Its starter hears each once.
///
/// | What is known | Its starter hears | Its row, its name, its place among the sixteen and its checkout |
/// |---|---|---|
/// | it surely never ran, and its starter waits for that | the refusal, and nothing else | if nothing else of it ever ran, they are free |
/// | the same, and nobody waits, or somebody else does | that it failed | it is there, and its name and its place are free |
/// | it is over | how it ended, once `activity` has all that it gave | it is there and can go on, and its place is free |
/// | nobody can tell | that nobody can tell | all of that stays, until somebody can (`launch::may_run`) |
///
/// The last two are the same here: whoever waits for the start has it, and hears of the end as of any other. What it printed goes with the end that
/// was said (`lets_go`).
fn never_ran(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, why: &Refusal) {
    let starter = starter(cx.model, agent);
    let is_answer = starter.is_some() && asks_for(cx, child).is_some_and(|by| matches!(by, Caller::Agent { agent, .. } if Some(agent) == starter));
    activity::never_ran(cx, agent, child, why, !is_answer);
    drops(cx, agent, why);
    if is_answer {
        came_to_nothing(cx, agent);
    }
}
/// Nobody needs any more what these printed: they are over, and that was said, or nobody is there to whom it would be.
fn lets_go(cx: &mut Cx<'_>) {
    let all: Vec<_> = launch::agents_over(cx.model).filter(|(child, agent)| !activity::is_at(cx.model, *agent, *child)).map(|(child, _)| child).collect();
    all.into_iter().for_each(|child| launch::let_go(cx, child));
}

/// It is about to run, or runs and nobody has ended it.
fn goes_on(model: &Model, agent: AgentId) -> bool {
    is_wanted(model, agent) || programs(model, agent).any(|child| !launch::is_ending(model, child))
}
/// Those that go on, and whoever started them is gone for good.
fn nobodys(model: &Model) -> impl Iterator<Item = AgentId> {
    all(model).filter(|child| activity::does(model, *child).is_some() && starter(model, *child).is_none() && goes_on(model, *child))
}
/// Since when it is counted that it is at work. (While it waits for somebody, or for its quota, it isn't.)
fn is_at_work(model: &Model, agent: AgentId) -> bool {
    let is = activity::does(model, agent).map(|(is, _)| is);
    is.is_some_and(|is| !matches!(is, ActivityState::NotStarted(_) | ActivityState::NeedsUser(_) | ActivityState::Parked(_) | ActivityState::Exited(_)))
}
/// **By the clock of the machine, which nobody sets and which stands still while it sleeps.** So the next core goes on with it. Of one that was
/// at work when the machine itself ended nobody knows for how long.
fn counts(cx: &mut Cx<'_>, agent: AgentId) {
    let (now, is_at_work) = (cx.now().mono, is_at_work(cx.model, agent));
    let boot = cx.model.engine.boot();
    let Some(since) = row(cx.model, agent).map(|its| its.since.clone()) else { return };
    let is_counted = since.as_ref().is_some_and(|since| since.0 == boot);
    if is_counted != is_at_work || since.is_some() != is_at_work {
        let new = is_at_work.then(|| (boot.to_string(), now));
        let its = cx.model.sessions.children.change(&agent).expect("just seen");
        its.spent = its.spent.saturating_add(since.filter(|_| is_counted).map_or(0, |(_, since)| in_ms(now.since(since))));
        its.since = new;
    }
}
fn at_most(model: &Model, its: &Child) -> Duration {
    its.at_most.map_or_else(|| model.settings.subagents_work(), Duration::from_millis)
}
/// When its time is over, of each that is at work and that nobody has ended.
fn times(model: &Model) -> impl Iterator<Item = (AgentId, Moment)> {
    let all = model.sessions.children.iter().filter(|(agent, _)| goes_on(model, **agent));
    all.filter_map(|(agent, its)| Some((*agent, its.since.as_ref()?.1.after(at_most(model, its).saturating_sub(Duration::from_millis(its.spent))))))
}
pub(super) fn next(model: &Model) -> Option<Moment> {
    times(model).map(|(_, at)| at).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let late: Vec<_> = times(cx.model).filter(|(_, at)| *at <= now).map(|(agent, _)| agent).collect();
    for agent in late {
        let minutes = row(cx.model, agent).map_or(0, |its| at_most(cx.model, its).as_secs().div_ceil(60));
        ends(cx, agent, &Caller::Core {}, Some(&format!("Its time was over: {minutes} min at work. It goes on with `agent.resume`.")));
    }
}
fn end_nobodys(cx: &mut Cx<'_>) {
    let all: Vec<_> = nobodys(cx.model).collect();
    all.into_iter().for_each(|agent| _ = ends(cx, agent, &Caller::Core {}, Some(FOR_NOBODY)));
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Launches(launch::News::Failed { child, owner: Owner::Agent(agent), why }) => never_ran(cx, *agent, *child, why),
        model::News::Launches(launch::News::Over { owner: Owner::Agent(_), .. }) => lets_go(cx),
        model::News::Activity(activity::News::Changed { agent, .. }) => {
            counts(cx, *agent);
            lets_go(cx);
        }
        model::News::Activity(activity::News::Apart(agent)) => {
            // (one that is still being looked for was for the conversation before, too)
            let waits: Vec<_> = cx.model.sessions.children.iter().filter(|(child, its)| its.its.whose == Some(*agent) && !activity::is_there(cx.model, **child)).map(|(child, _)| *child).collect();
            waits.into_iter().for_each(|child| _ = ends(cx, child, &Caller::Core {}, Some(FOR_NOBODY)));
            agents::looks_no_more(cx, *agent);
            end_nobodys(cx);
        }
        model::News::Activity(activity::News::Gone(agent)) => {
            goes(cx, *agent);
            end_nobodys(cx);
            lets_go(cx);
        }
        _ => {}
    }
}
/// What the core before had. One that it never got to start goes: whoever asked for it has heard that.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model.sessions.children.iter().map(|(agent, _)| *agent).collect();
    for agent in all {
        if activity::is_there(cx.model, agent) { counts(cx, agent) } else { goes(cx, agent) }
    }
    lets_go(cx);
}
pub(super) fn check(model: &Model) {
    let mut firsts = std::collections::BTreeMap::<AgentId, usize>::new();
    for (agent, its) in model.sessions.children.iter() {
        assert!(tab_of(model, *agent).is_none() && its.its.agent == *agent, "{agent} is in a tab, and works for another one, too");
        assert!(activity::is_there(model, *agent) || is_starting(model, *agent), "nobody knows {agent}, and nobody starts it");
        assert_eq!(its.since.is_some(), is_at_work(model, *agent), "the time of {agent} is counted wrongly");
    }
    all(model).filter(|agent| runs(model, *agent)).for_each(|agent| *firsts.entry(first_starter(model, agent)).or_default() += 1);
    assert!(firsts.values().all(|many| *many <= CHILDREN_MAX), "too many work at once: {firsts:?}");
    assert_eq!(nobodys(model).collect::<Vec<_>>(), [], "these run on for nobody");
}

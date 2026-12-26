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
    agent::NewsItem,
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId},
    policy::Reach,
    text::{Line, Text, Wall},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

use super::{
    agents::{Its, Where, ends, tab_of},
    membership::not_now,
    results,
    start::{Start, asks_for, drops, fell, is_starting},
};
use crate::{
    activity,
    engine::{Cx, Warning},
    harness::{self, Wish},
    launch::{self, How, MayRun, Owner},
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
    /// So long it has been at work in this run, but for what is counted since `since`.
    #[serde(default)]
    spent: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    since: Option<Wall>,
    /// This run was ended, whether its program has heard that yet or not.
    #[serde(default)]
    pub(super) stops: bool,
}

fn row(model: &Model, agent: AgentId) -> Option<&Child> {
    model.sessions.children.get(&agent)
}
/// Whoever started it. (`activity` knows of it only once it was started.)
fn starter(model: &Model, agent: AgentId) -> Option<AgentId> {
    let its = &row(model, agent)?.its;
    if activity::does(model, agent).is_some() { activity::starter(model, agent) } else { its.whose }
}
/// The agent at the top, which is nobody's child. (Whoever starts one was there before it, so this ends.)
fn first_starter(model: &Model, agent: AgentId) -> AgentId {
    starter(model, agent).map_or(agent, |starter| first_starter(model, starter))
}
/// There can be a program of it, now or in a moment.
fn runs(model: &Model, agent: AgentId) -> bool {
    is_starting(model, agent) || programs(model, agent).next().is_some()
}
pub(super) fn programs(model: &Model, agent: AgentId) -> impl Iterator<Item = ChildKey> {
    let its = [harness::started(model, agent).map(|its| its.child), harness::begins(model, agent)];
    its.into_iter().flatten().filter(|child| launch::may_run(model, *child) != MayRun::No)
}
/// Those of this agent that run, or are about to.
pub(super) fn of(model: &Model, agent: AgentId) -> Vec<AgentId> {
    let all = model.sessions.children.iter().map(|(child, _)| *child);
    all.filter(|child| starter(model, *child) == Some(agent) && runs(model, *child)).collect()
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
    match who.and_then(|who| row(cx.model, who)) {
        Some(its) if !its.may_start_agents => Err(Refusal::new(
            ErrorCode::GivenLess,
            "An agent that another one started for a result starts none itself, unless its profile says so. Do it yourself, or say in your result what is left.",
        )),
        _ => Ok(()),
    }
}
/// Its row, **before anybody else knows of it.**
pub(super) fn comes(cx: &mut Cx<'_>, its: Its, prompt: Text, model: Option<Line>) {
    let (agent, may_start_agents, at_most, spent, since, stops) = (its.agent, false, None, 0, None, false);
    cx.model.sessions.children.insert(agent, Child { its, prompt, model, may_start_agents, at_most, spent, since, stops });
}
/// Whether it is there for somebody, and there is room for it beside those that work for the same first starter. It has its place itself, if it is there already.
pub(super) fn has_room(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if row(model, agent).is_none() {
        return Ok(());
    }
    if activity::does(model, agent).is_some() && starter(model, agent).is_none() {
        return Err(Refusal::new(ErrorCode::Gone, "Whoever started it isn't there any more, so it doesn't go on. Start another one."));
    }
    let first = first_starter(model, agent);
    let others: Vec<_> = at_work(model, first).filter(|it| *it != agent).map(|it| it.to_string()).collect();
    if others.len() < CHILDREN_MAX {
        return Ok(());
    }
    Err(Refusal::new(
        ErrorCode::QueueFull,
        format!("{} agents work here already, and more can't at once: {}. Wait until one has ended, or end one with `agent.stop`.", others.len(), others.join(", ")),
    ))
}
fn at_work(model: &Model, first: AgentId) -> impl Iterator<Item = AgentId> {
    let all = model.sessions.children.iter().map(|(child, _)| *child);
    all.filter(move |child| first_starter(model, *child) == first && runs(model, *child))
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
    if row(cx.model, wish.agent).is_none() {
        return;
    }
    results::sweeps(cx);
    let picked = wish.picked.as_ref();
    let sessions = &mut cx.model.sessions;
    sessions.works.remove(&wish.agent);
    if let Some(its) = sessions.children.change(&wish.agent) {
        its.may_start_agents = picked.is_some_and(|it| it.may_start_agents);
        its.at_most = picked.and_then(|it| it.at_most).map(in_ms);
        (its.spent, its.since, its.stops) = (0, None, false);
    }
}
fn in_ms(time: Duration) -> u64 {
    u64::try_from(time.as_millis()).unwrap_or(u64::MAX)
}

// ---- what becomes of it

/// A start came to nothing. One that never ran is nobody's any more, and its key is free again.
pub(super) fn came_to_nothing(cx: &mut Cx<'_>, agent: AgentId) {
    if row(cx.model, agent).is_some() && harness::started(cx.model, agent).is_none() {
        if activity::is_there(cx.model, agent) {
            activity::forgotten(cx, agent);
        }
        goes(cx, agent);
    }
}
fn goes(cx: &mut Cx<'_>, agent: AgentId) {
    let sessions = &mut cx.model.sessions;
    if sessions.children.remove(&agent).is_some() {
        sessions.works.remove(&agent);
        sessions.first.remove(&agent);
        sessions.tries.remove(&agent);
        // (somebody may just be having it go on)
        drops(cx, agent, &Refusal::new(ErrorCode::Gone, FOR_NOBODY));
    }
}
/// What was to be its program never ran. **Its starter hears that once:** as the answer to its own request, if that still waits, and else as
/// `activity` has just said it.
fn never_ran(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, why: &Refusal) {
    let starter = starter(cx.model, agent);
    let is_answer = asks_for(cx, child).is_some_and(|by| matches!(by, Caller::Agent { agent, .. } if Some(agent) == starter));
    if cx.model.launch.get(child).is_some() {
        launch::let_go(cx, child);
    }
    drops(cx, agent, why);
    if let Some(starter) = starter.filter(|_| is_answer) {
        activity::withdraw(cx, starter, |news| matches!(news, NewsItem::Agent(it) if it.agent == agent));
        fell(cx, agent, why);
    }
}
/// Its program is over, and it was said how it ended: nobody needs any more what it printed. (One that is there for nobody `activity`
/// has forgotten by then.)
fn lets_go(cx: &mut Cx<'_>, agent: AgentId) {
    let is_over = activity::does(cx.model, agent).is_none_or(|(is, _)| matches!(is, ActivityState::Exited(_)));
    // (while that is being written down it still counts as one that may run)
    let has_ended = |child: &ChildKey| cx.model.launch.get(*child).is_some_and(|start| matches!(start.how, How::Over(_)));
    let child = harness::started(cx.model, agent).map(|its| its.child).filter(|child| is_over && has_ended(child));
    child.into_iter().for_each(|child| launch::let_go(cx, child));
}

/// `lets_go` as soon as its program is over, if it had given its result: one that is there for nobody is forgotten in the same unit, and
/// then only this news still says which program it had.
fn is_over(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    let is_told = activity::does(cx.model, agent).is_none_or(|(is, _)| matches!(is, ActivityState::Exited(_)));
    if is_told && cx.model.launch.get(child).is_some() {
        launch::let_go(cx, child);
    }
}

/// It runs and hasn't been told to end, and whoever started it is gone for good.
fn nobodys(model: &Model) -> impl Iterator<Item = AgentId> {
    let all = model.sessions.children.iter().filter(|(_, its)| !its.stops).map(|(child, _)| *child);
    all.filter(|child| activity::does(model, *child).is_some() && starter(model, *child).is_none() && runs(model, *child))
}
/// Since when it is counted that it is at work. (While it waits for somebody, or for its quota, it isn't.)
fn is_at_work(model: &Model, agent: AgentId) -> bool {
    let is = activity::does(model, agent).map(|(is, _)| is);
    is.is_some_and(|is| !matches!(is, ActivityState::NotStarted(_) | ActivityState::NeedsUser(_) | ActivityState::Parked(_) | ActivityState::Exited(_)))
}
fn counts(cx: &mut Cx<'_>, agent: AgentId) {
    let (now, is_at_work) = (cx.now(), is_at_work(cx.model, agent));
    let sessions = &mut cx.model.sessions;
    let since = sessions.works.get(&agent).copied();
    if since.is_some() == is_at_work {
        return;
    }
    let Some(its) = sessions.children.change(&agent) else { return };
    if let Some(since) = since {
        (its.spent, its.since) = (its.spent.saturating_add(in_ms(now.mono.since(since))), None);
        sessions.works.remove(&agent);
    } else {
        its.since = Some(now.wall);
        sessions.works.insert(agent, now.mono);
    }
}
/// When its time is over, of each that is at work and that nobody has ended.
fn times(model: &Model) -> impl Iterator<Item = (AgentId, Moment)> {
    let usual = in_ms(model.settings.subagents_work());
    let left = move |its: &Child| Duration::from_millis(its.at_most.unwrap_or(usual).saturating_sub(its.spent));
    let all = model.sessions.works.iter().filter_map(|(agent, since)| Some((*agent, *since, row(model, *agent)?)));
    all.filter(|(_, _, its)| !its.stops).map(move |(agent, since, its)| (agent, since.after(left(its))))
}
pub(super) fn next(model: &Model) -> Option<Moment> {
    times(model).map(|(_, at)| at).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let late: Vec<_> = times(cx.model).filter(|(_, at)| *at <= now).map(|(agent, _)| agent).collect();
    for agent in late {
        let most = Duration::from_millis(row(cx.model, agent).and_then(|its| its.at_most).unwrap_or_else(|| in_ms(cx.model.settings.subagents_work())));
        let minutes = most.as_secs().div_ceil(60);
        let most = if minutes.is_multiple_of(60) { format!("{} h", minutes / 60) } else { format!("{minutes} min") };
        ends(cx, agent, &Caller::Core {}, Some(&format!("Its time was over: {most} at work. It goes on with `agent.resume`.")));
    }
}
fn end_nobodys(cx: &mut Cx<'_>) {
    let all: Vec<_> = nobodys(cx.model).collect();
    all.into_iter().for_each(|agent| _ = ends(cx, agent, &Caller::Core {}, Some(FOR_NOBODY)));
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Launches(launch::News::Failed { child, owner: Owner::Agent(agent), why }) => never_ran(cx, *agent, *child, why),
        model::News::Launches(launch::News::Over { child, owner: Owner::Agent(agent), .. }) if row(cx.model, *agent).is_some() && !harness::has_run(cx.model, *agent, *child) => {
            never_ran(cx, *agent, *child, &Refusal::new(ErrorCode::ProgramFailed, "It ended before it ran."));
        }
        model::News::Launches(launch::News::Over { child, owner: Owner::Agent(agent), .. }) if row(cx.model, *agent).is_some() => is_over(cx, *agent, *child),
        model::News::Activity(activity::News::Changed { agent, .. }) if row(cx.model, *agent).is_some() => {
            counts(cx, *agent);
            // (all that have ended: once the first of several is forgotten, `harness` knows none of their programs any more)
            let all: Vec<_> = cx.model.sessions.children.iter().map(|(agent, _)| *agent).collect();
            all.into_iter().for_each(|agent| lets_go(cx, agent));
        }
        model::News::Activity(activity::News::Saw { agent, .. }) => results::comes(cx, *agent),
        model::News::Activity(activity::News::Apart(agent)) => {
            // (one that is still being looked for was for the conversation before, too)
            let waits: Vec<_> = cx.model.sessions.children.iter().filter(|(child, its)| its.its.whose == Some(*agent) && !activity::is_there(cx.model, **child)).map(|(child, _)| *child).collect();
            waits.into_iter().for_each(|child| _ = ends(cx, child, &Caller::Core {}, Some(FOR_NOBODY)));
            end_nobodys(cx);
        }
        model::News::Activity(activity::News::Gone(agent)) => {
            if row(cx.model, *agent).is_some() {
                results::goes(cx, *agent);
            }
            goes(cx, *agent);
            end_nobodys(cx);
        }
        _ => {}
    }
}
/// What the core before had. One that it never got to start goes: whoever asked for it has heard that.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let now = cx.now().wall;
    let all: Vec<_> = cx.model.sessions.children.iter().map(|(agent, its)| (*agent, its.since)).collect();
    for (agent, since) in all {
        if !activity::is_there(cx.model, agent) {
            goes(cx, agent);
            continue;
        }
        if let Some(since) = since {
            let its = cx.model.sessions.children.change(&agent).expect("just seen");
            let gone_by = u64::try_from(now.ms().saturating_sub(since.ms())).unwrap_or_default();
            (its.spent, its.since) = (its.spent.saturating_add(gone_by), None);
        }
        counts(cx, agent);
        lets_go(cx, agent);
        results::comes(cx, agent);
    }
}
pub(super) fn check(model: &Model) {
    let mut firsts = std::collections::BTreeMap::<AgentId, usize>::new();
    for (agent, its) in model.sessions.children.iter() {
        assert!(tab_of(model, *agent).is_none() && its.its.agent == *agent, "{agent} is in a tab, and works for another one, too");
        assert!(activity::is_there(model, *agent) || is_starting(model, *agent), "nobody knows {agent}, and nobody starts it");
        assert_eq!(model.sessions.works.get(agent).is_some(), is_at_work(model, *agent), "the time of {agent} is counted wrongly");
        assert_eq!(its.since.is_some(), is_at_work(model, *agent), "the next core would count the time of {agent} wrongly");
        if runs(model, *agent) {
            *firsts.entry(first_starter(model, *agent)).or_default() += 1;
        }
    }
    assert!(firsts.values().all(|many| *many <= CHILDREN_MAX), "too many work at once: {firsts:?}");
    assert_eq!(nobodys(model).collect::<Vec<_>>(), [], "these run on for nobody");
    assert!(model.sessions.works.iter().all(|(agent, _)| row(model, *agent).is_some()), "the time of nobody is counted");
}

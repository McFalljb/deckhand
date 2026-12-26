//! An agent starts again, or reads its settings once more: at once if it is idle, and else once it is.
//!
//! **That it is idle is a fact with a time.** What waits for it is a row, one for each agent, and another wish takes the place of the one
//! before. When the agent is idle its program is looked for, and it is asked once more in the unit that ends the old one
//! (`Go::may_start`). A turn that has begun by then wins, and the row waits for the next time.
//!
//! A row goes when it is done, with the user's no (`agent.reload_later`, `agent.stop`), when its agent ends or its tab closes, and when it
//! is refused for something that won't pass by itself.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target},
    command::{
        agents::{AgentReload, AgentRestart, AgentSet, AgentSetReply, OfferKind},
        desk::{Done, NoticeKind},
    },
    error::{ErrorCode, Refusal},
    id::AgentId,
    policy::Reach,
    text::HarnessId,
};
use serde::{Deserialize, Serialize};

use super::agents::{self, Go, is_theirs_to_end, its, named, tab_of};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Handle, Now, Outcome, Step, Unasked, Warning},
    harness::{self, Can, Do},
    launch::{self, Owner},
    model::{self, Model, place::Words},
};

/// How long it waits after it was refused for something that passes.
const TRIES_AGAIN: Duration = Duration::from_secs(5);
const RELOAD: &str = "An agent didn't read its settings again";
const PROMPT: &str = "Nobody can tell whether an agent got its first prompt";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Later {
    /// It starts again. Else it only reads its settings.
    pub(super) restarts: bool,
    /// What it needs this for, if somebody chose that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) offer: Option<OfferKind>,
    /// The user or their script wanted it: `Go::flags`.
    #[serde(default)]
    flags: bool,
}

/// It does nothing, and nothing of it runs in the background. (A text that somebody has begun to type in its terminal counts here once
/// that can be known: W4-A T.)
pub(super) fn is_idle(model: &Model, agent: AgentId) -> bool {
    activity::does(model, agent).is_some_and(|(does, _)| matches!(does, ActivityState::Idle(_) | ActivityState::Parked(_)))
}
fn is_ready(model: &Model, agent: AgentId) -> bool {
    is_idle(model, agent) && model.sessions.going.get(&agent).is_none()
}
pub(super) fn not_now(cx: &mut Cx<'_>, agent: AgentId) {
    let at = cx.now().mono.after(TRIES_AGAIN);
    cx.model.sessions.tries.insert(agent, at);
}
/// Those for whom something waits that can be done now, or tried again then.
fn waiting(model: &Model) -> impl Iterator<Item = (AgentId, Option<Moment>)> {
    let sessions = &model.sessions;
    let can_be_told = |agent: AgentId, prompt| harness::can(model, agent, &Do::Prompt(prompt)) == Can::Yes;
    let told = sessions.first.iter().filter(move |(agent, prompt)| can_be_told(**agent, (*prompt).clone())).map(|(agent, _)| *agent);
    let all = sessions.later.iter().map(|(agent, _)| *agent).chain(told);
    all.filter(|agent| is_ready(model, *agent)).map(|agent| (agent, sessions.tries.get(&agent).copied()))
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    waiting(model).map(|(_, at)| at.unwrap_or(now.mono)).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let mut all: Vec<_> = waiting(cx.model).filter(|(_, at)| at.is_none_or(|at| at <= now)).map(|(agent, _)| agent).collect();
    all.dedup();
    all.into_iter().for_each(|agent| comes(cx, agent));
}
/// It is idle, and gets what waited for that. One thing at a time.
fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    let sessions = &mut cx.model.sessions;
    sessions.tries.remove(&agent);
    if let Some(prompt) = sessions.first.get(&agent).cloned() {
        match tells(cx, agent, Do::Prompt(prompt), None) {
            Ok(()) => {
                cx.model.sessions.first.remove(&agent);
                activity::prompted(cx, agent);
            }
            Err(_) => not_now(cx, agent),
        }
        return;
    }
    let Some(later) = sessions.later.get(&agent).cloned() else { return };
    if later.restarts {
        let Some(tab) = tab_of(cx.model, agent) else { return };
        return Go { by_hand: false, flags: later.flags, if_idle: true, ..Go::on(cx, tab, agent) }.by_itself(cx);
    }
    match tells(cx, agent, Do::Reload, Some(later)) {
        Ok(()) => _ = cx.model.sessions.later.remove(&agent),
        Err(why) if why.code() == ErrorCode::NotNow || why.code() == ErrorCode::Busy => not_now(cx, agent),
        Err(why) => {
            cx.model.sessions.later.remove(&agent);
            didnt(cx, agent, RELOAD, &why);
        }
    }
}
fn tells(cx: &mut Cx<'_>, agent: AgentId, what: Do, reloads: Option<Later>) -> Result<(), Refusal> {
    let on = harness::tell(cx, agent, what)?;
    cx.begin(on, Told { agent, reloads })
}
/// It has done it, or couldn't.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    agent: AgentId,
    /// Else it was given a prompt. Whether that arrived nobody can tell then, so it isn't given twice.
    reloads: Option<Later>,
}
impl Step for Told {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        was_told(cx, self.agent, self.reloads, came);
        Ok(Done {}.into())
    }
}
impl Unasked for Told {
    fn still(&self, cx: &Cx<'_>) -> bool {
        activity::is_there(cx.model, self.agent)
    }
}
/// How that went.
pub(super) fn was_told(cx: &mut Cx<'_>, agent: AgentId, reloads: Option<Later>, came: Result<(), Refusal>) {
    match (came, reloads) {
        (Err(why), Some(later)) if matches!(why.code(), ErrorCode::Busy | ErrorCode::NotNow) => {
            // (it had begun a turn. A newer wish stays)
            if cx.model.sessions.later.get(&agent).is_none() && runs(cx.model, agent).is_ok() {
                cx.model.sessions.later.insert(agent, later);
                not_now(cx, agent);
            }
        }
        (Err(why), reloads) => didnt(cx, agent, if reloads.is_some() { RELOAD } else { PROMPT }, &why),
        (Ok(()), _) => {}
    }
}
/// The user hears of it, since nobody waits for the answer.
fn didnt(cx: &mut Cx<'_>, agent: AgentId, what: &str, why: &Refusal) {
    let mut notice = Notice { summary: Some(Words::new(why.message())), ..Notice::new(NoticeKind::Agent, what) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let sessions = &mut cx.model.sessions;
    match news {
        model::News::Harnesses(harness::News::PutOff { harness, offer }) => {
            let waits = |agent: &AgentId, later: &Later| later.offer == Some(*offer) && harness::started(cx.model, *agent).is_some_and(|its| its.harness == *harness);
            let all: Vec<_> = cx.model.sessions.later.iter().filter(|(agent, later)| waits(agent, later)).map(|(agent, _)| *agent).collect();
            for agent in all {
                cx.model.sessions.later.remove(&agent);
                // (nothing has been ended yet)
                if cx.model.sessions.going.get(&agent).is_some_and(|going| going.ends.is_none()) {
                    cx.model.sessions.going.remove(&agent);
                }
            }
        }
        model::News::Activity(activity::News::Changed { agent, .. }) => _ = sessions.tries.remove(agent),
        // (what it was to do was for the conversation before)
        model::News::Activity(activity::News::Apart(agent)) => _ = sessions.first.remove(agent),
        model::News::Launches(launch::News::Over { child, owner: Owner::Tab(tab), .. }) => {
            let Some(agent) = its(cx.model, *tab).map(|its| its.agent) else { return };
            if cx.model.sessions.going.get(&agent).is_none_or(|going| going.ends != Some(*child)) {
                cx.model.sessions.later.remove(&agent);
            }
        }
        _ => {}
    }
}

// ---- the commands

/// Those that somebody means. Of several, only those that run, in a tab, and that they may see. An agent isn't among its own: what is to
/// start all of them again would end with it.
fn meant(cx: &Cx<'_>, which: &AgentSet) -> Result<Vec<AgentId>, Refusal> {
    let (harness, offer) = match which {
        AgentSet::One(it) => return activity::find(&cx.see(), it.agent).map(|agent| vec![agent]),
        AgentSet::Changed(it) => (&it.harness, Some(it.offer)),
        AgentSet::All(it) => (&it.harness, None),
    };
    let is_meant = |agent: AgentId| {
        let is_its = harness::started(cx.model, agent).is_some_and(|its| its.harness == *harness);
        let needs = offer.is_none_or(|offer| harness::needs(cx.model, agent, offer).is_some());
        is_its && needs && runs(cx.model, agent).is_ok() && activity::is_shown(&cx.see(), agent)
    };
    let agents = cx.model.sessions.tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?.agent)));
    Ok(agents.filter(|(tab, agent)| cx.not_itself(Some(*tab), None).is_ok() && is_meant(*agent)).map(|(_, agent)| agent).collect())
}
fn runs(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if model.sessions.going.get(&agent).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "It is starting already."));
    }
    let runs = harness::started(model, agent).is_some_and(|its| launch::runs_now(model, its.child));
    if runs { Ok(()) } else { Err(Refusal::new(ErrorCode::NotNow, "It doesn't run. Have it go on with `agent.resume`.")) }
}
/// How far they are from whoever asks: the farthest counts.
fn reach(cx: &Cx<'_>, all: &[AgentId]) -> Reach {
    all.iter().map(|agent| activity::target(&cx.see(), *agent).at).max().unwrap_or(Reach::OwnSession)
}
fn is_of_another_account(cx: &Cx<'_>, all: &[AgentId]) -> bool {
    all.iter().any(|agent| matches!(activity::target(&cx.see(), *agent).is, Is::Agent { other_account: true, .. }))
}
fn words(cx: &Cx<'_>, which: &AgentSet, does: &str) -> String {
    match which {
        AgentSet::One(it) => activity::find(&cx.see(), it.agent).map_or_else(|_| does.into(), |agent| format!("{does}: {agent}.")),
        AgentSet::Changed(it) => format!("{does}: all of {} that need what changed ({:?}).", it.harness, it.offer),
        AgentSet::All(it) => format!("{does}: all of {}.", it.harness),
    }
}
fn none(which: &AgentSet) -> Refusal {
    let harness = |harness: &HarnessId, what| Refusal::new(ErrorCode::NotFound, format!("No agent of {harness} {what}."));
    match which {
        AgentSet::All(it) => harness(&it.harness, "runs"),
        AgentSet::Changed(it) => harness(&it.harness, "needs that"),
        AgentSet::One(_) => Refusal::new(ErrorCode::NotFound, "There is no such agent."),
    }
}
/// It was at work, and its harness hasn't said in which conversation: started again it would lose that one.
fn would_forget(model: &Model, agent: AgentId) -> bool {
    let talked = tab_of(model, agent).and_then(|tab| its(model, tab)).is_some_and(|its| its.talked);
    talked && harness::started(model, agent).is_none_or(|its| its.conversation.is_none())
}
fn later(cx: &Cx<'_>, which: &AgentSet, restarts: bool) -> Later {
    let offer = if let AgentSet::Changed(it) = which { Some(it.offer) } else { None };
    let flags = cx.caller.is_user() || *cx.caller == (deckhand_protocol::caller::Caller::Script {});
    Later { restarts, offer, flags }
}
/// Its row, and what waits for nothing begins.
fn puts(cx: &mut Cx<'_>, agent: AgentId, later: Later, reply: &mut AgentSetReply) {
    cx.model.sessions.later.insert(agent, later);
    let is_ready = is_ready(cx.model, agent);
    if is_ready {
        comes(cx, agent);
    }
    let sessions = &cx.model.sessions;
    let waits = sessions.later.get(&agent).is_some() && sessions.going.get(&agent).is_none();
    let has_failed = is_ready && tab_of(cx.model, agent).is_some_and(|tab| sessions.why.get(&tab).is_some()) && sessions.going.get(&agent).is_none();
    let list = if waits {
        &mut reply.once_idle
    } else if has_failed {
        &mut reply.cant
    } else {
        &mut reply.now
    };
    list.push(agent);
}

/// The start of a certain one, which the user has in front of them.
fn one(cx: &Cx<'_>, agent: AgentId) -> Result<Go, Refusal> {
    Ok(Go { if_idle: is_idle(cx.model, agent), ..Go::on(cx, named(cx, agent)?, agent) })
}
/// Whether one that is at work isn't waited for.
fn at_once(it: &AgentRestart, cx: &Cx<'_>) -> bool {
    matches!(it.which, AgentSet::One(_)) || it.losing_work == Some(true) && cx.caller.is_user()
}
impl Handle for AgentRestart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let (all, several) = (meant(cx, &self.which)?, !matches!(self.which, AgentSet::One(_)));
        if !several {
            is_theirs_to_end(cx, tab_of(cx.model, all[0]), false)?;
            runs(cx.model, all[0])?;
        }
        Ok(Target::new(reach(cx, &all), Is::Restart { several, other_account: is_of_another_account(cx, &all) }))
    }
    /// What each loses that isn't waited for. The user has said of `losing_work` that they know.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        if !at_once(self, cx) {
            return None;
        }
        let knows = self.losing_work == Some(true) && cx.caller.is_user();
        let each = |agent: AgentId| {
            let forgets = would_forget(cx.model, agent).then(|| Warning::new(&(agent, "conversation"), "It hasn't said which conversation it is in, so it begins a new one."));
            let others = one(cx, agent).ok().and_then(|go| harness::warns(cx.model, &go.wish(cx).ok()?));
            [agents::loses(cx.model, agent).filter(|_| !knows), forgets, others]
        };
        Warning::all(meant(cx, &self.which).ok()?.into_iter().flat_map(each).flatten())
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Start again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let all = meant(cx, &self.which)?;
        let is_one = matches!(self.which, AgentSet::One(_));
        let (row, at_once) = (later(cx, &self.which, true), at_once(&self, cx));
        let mut reply = AgentSetReply { now: vec![], once_idle: vec![], cant: vec![] };
        for agent in all {
            if !is_one && would_forget(cx.model, agent) {
                reply.cant.push(agent);
                continue;
            }
            if !at_once {
                puts(cx, agent, row.clone(), &mut reply);
                continue;
            }
            let go = one(cx, agent)?;
            let warned = harness::agreed(cx.model, &go.wish(cx)?);
            let go = Go { warned, ..go };
            // (one that is idle and begins a turn before it ends is waited for, too)
            if go.if_idle {
                cx.model.sessions.later.insert(agent, row.clone())
            } else {
                cx.model.sessions.later.remove(&agent)
            };
            match go.sets_off(cx) {
                Ok(()) => reply.now.push(agent),
                Err(why) if is_one => return Err(why),
                Err(_) => {
                    cx.model.sessions.later.remove(&agent);
                    reply.cant.push(agent);
                }
            }
        }
        if reply.now.is_empty() && reply.once_idle.is_empty() && reply.cant.is_empty() { Err(none(&self.which)) } else { Ok(reply.into()) }
    }
}
impl Handle for AgentReload {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let (all, several) = (meant(cx, &self.which)?, !matches!(self.which, AgentSet::One(_)));
        if !several {
            cx.not_itself(tab_of(cx.model, all[0]), None)?;
            runs(cx.model, all[0])?;
        }
        Ok(Target::new(reach(cx, &all), Is::Reload { several, other_account: is_of_another_account(cx, &all) }))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Read the settings again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let all = meant(cx, &self.which)?;
        if all.is_empty() {
            return Err(none(&self.which));
        }
        if let AgentSet::One(_) = self.which {
            named(cx, all[0])?;
        }
        let row = later(cx, &self.which, false);
        let (mut reply, mut why) = (AgentSetReply { now: vec![], once_idle: vec![], cant: vec![] }, None);
        for agent in all {
            let only_restarts = row.offer.and_then(|offer| harness::needs(cx.model, agent, offer)) == Some(true);
            if let Can::No(words) = harness::can(cx.model, agent, &Do::Reload) {
                why = Some(Refusal::new(ErrorCode::Unsupported, words));
                reply.cant.push(agent);
            } else if only_restarts {
                why = why.or(Some(Refusal::new(ErrorCode::WrongKind, "That isn't enough for them: start them again with `agent.restart`.")));
                reply.cant.push(agent);
            } else {
                puts(cx, agent, row.clone(), &mut reply);
            }
        }
        if let Some(why) = why.filter(|_| reply.now.is_empty() && reply.once_idle.is_empty()) { Err(why) } else { Ok(reply.into()) }
    }
}

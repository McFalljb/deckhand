//! An agent starts again, or reads its settings once more: at once if it is idle, and else once it is.
//!
//! **That it is idle is a fact with a time.** What waits for it is a row, one for each agent, and nothing else is one:
//!
//! - Another wish takes the place of the one before. Each has the number of the unit that made it, so two that read the same are two.
//! - It stays until it is known what came of it, and is only acted on by its number. So nothing ever puts one back.
//! - Only one thing leaves it waiting: that the agent does something, asked once more in the unit that ends its program
//!   (`Go::goes_on`), or that its harness says *not now*. Whatever else refuses it takes it away, and is said once.
//! - It goes with the user's no (`agent.reload_later`, `agent.stop`), and when its agent ends or its tab closes.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target},
    caller::Caller,
    command::{
        agents::{AgentReload, AgentRestart, AgentSet, AgentSetReply, OfferKind},
        desk::{Done, NoticeKind},
    },
    error::{ErrorCode, Refusal},
    id::AgentId,
    policy::Reach,
    text::Wall,
};
use serde::{Deserialize, Serialize};

use super::{
    agents::{self, is_theirs_to_end, its, named, tab_of},
    start::{Go, drops},
};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Handle, Now, Outcome, Step, Unasked, UnitNo, Warning},
    harness::{self, Can, Do},
    launch::{self, Owner},
    model::{self, Model, place::Words},
};

/// How long it waits after a harness said *not now*.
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
    /// The user wanted it: `Go::flags`.
    #[serde(default)]
    flags: bool,
    /// (What the core before left is older than all.)
    #[serde(skip)]
    pub(super) made: UnitNo,
}

/// It does nothing, and nothing of it runs in the background. (A text that somebody has begun to type in its terminal counts here once
/// that can be known: W4-A T.)
pub(super) fn is_idle(model: &Model, agent: AgentId, now: Wall) -> bool {
    matches!(activity::does_behind(model, agent, now), Some(ActivityState::Idle(_)))
}
fn is_ready(model: &Model, agent: AgentId, now: Wall) -> bool {
    is_idle(model, agent, now) && model.sessions.going.get(&agent).is_none() && model.sessions.told.get(&agent).is_none()
}
fn not_now(cx: &mut Cx<'_>, agent: AgentId) -> Came {
    let at = cx.now().mono.after(TRIES_AGAIN);
    cx.model.sessions.tries.insert(agent, at);
    Came::Waits
}
/// Those for whom something waits that can be done now, or tried again then.
fn waiting(model: &Model, now: Wall) -> impl Iterator<Item = (AgentId, Option<Moment>)> {
    let sessions = &model.sessions;
    let can_be_told = |agent: AgentId, prompt| harness::can(model, agent, &Do::Prompt(prompt)) == Can::Yes;
    let told = sessions.first.iter().filter(move |(agent, prompt)| can_be_told(**agent, (*prompt).clone())).map(|(agent, _)| *agent);
    let all = sessions.later.iter().map(|(agent, _)| *agent).chain(told);
    all.filter(move |agent| is_ready(model, *agent, now)).map(|agent| (agent, sessions.tries.get(&agent).copied()))
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    waiting(model, now.wall).map(|(_, at)| at.unwrap_or(now.mono)).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let mut all: Vec<_> = waiting(cx.model, now.wall).filter(|(_, at)| at.is_none_or(|at| at <= now.mono)).map(|(agent, _)| agent).collect();
    all.dedup();
    all.into_iter().for_each(|agent| _ = comes(cx, agent));
}
/// What came of a wish.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Came {
    Now,
    Waits,
    Cant,
}
/// It is idle, and gets what waited for that. One thing at a time.
fn comes(cx: &mut Cx<'_>, agent: AgentId) -> Came {
    let sessions = &mut cx.model.sessions;
    sessions.tries.remove(&agent);
    if let Some(prompt) = sessions.first.get(&agent).cloned() {
        if tells(cx, agent, Do::Prompt(prompt), None).is_err() {
            return not_now(cx, agent);
        }
        cx.model.sessions.first.remove(&agent);
        activity::prompted(cx, agent);
        return Came::Waits;
    }
    let later = sessions.later.get(&agent).cloned().expect("something waits for it");
    let made = later.made;
    if later.restarts {
        let tab = tab_of(cx.model, agent).expect("what waits goes with its tab");
        let is_on = Go { by: Caller::Core {}, flags: later.flags, idle: Some(later), ..Go::on(cx, tab, agent) }.by_itself(cx);
        return if is_on { Came::Now } else { Came::Cant };
    }
    if let Err(why) = tells(cx, agent, Do::Reload, Some(made)) {
        return reloaded(cx, agent, made, Err(why));
    }
    cx.model.sessions.told.insert(agent, made);
    Came::Now
}
fn tells(cx: &mut Cx<'_>, agent: AgentId, what: Do, reloads: Option<UnitNo>) -> Result<(), Refusal> {
    let on = harness::tell(cx, agent, what)?;
    cx.begin(on, Told { agent, reloads })
}
/// It has done it, or couldn't.
#[derive(Debug, Clone, PartialEq)]
struct Told {
    agent: AgentId,
    /// The row that it was for. Else it was given a prompt: whether that arrived nobody can tell then, so it isn't given twice.
    reloads: Option<UnitNo>,
}
impl Step for Told {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        if let Some(made) = self.reloads {
            cx.model.sessions.told.remove(&self.agent);
            reloaded(cx, self.agent, made, came);
        } else if let Err(why) = came {
            didnt(cx, self.agent, PROMPT, &why);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Told {
    fn still(&self, cx: &Cx<'_>) -> bool {
        activity::is_there(cx.model, self.agent)
    }
}
/// How that went, for this very row. If it is gone, or another one is there, nobody wants to know.
fn reloaded(cx: &mut Cx<'_>, agent: AgentId, made: UnitNo, came: Result<(), Refusal>) -> Came {
    let is_it = cx.model.sessions.later.get(&agent).is_some_and(|later| later.made == made);
    match came {
        _ if !is_it => return Came::Cant,
        Err(why) if why.code() == ErrorCode::NotNow => return not_now(cx, agent),
        _ => _ = cx.model.sessions.later.remove(&agent),
    }
    came.map_or_else(|why| didnt(cx, agent, RELOAD, &why), |()| Came::Now)
}
/// The user hears of it, since nobody waits for the answer.
fn didnt(cx: &mut Cx<'_>, agent: AgentId, what: &str, why: &Refusal) -> Came {
    // (with its harness: whoever isn't shown the agent isn't told of this, also once its tab is gone)
    let harness = harness::started(cx.model, agent).map(|its| its.harness.clone());
    let mut notice = Notice { harness, summary: Some(Words::new(why.message())), ..Notice::new(NoticeKind::Agent, what) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
    Came::Cant
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let sessions = &cx.model.sessions;
    match news {
        model::News::Harnesses(harness::News::PutOff { harness, offer }) => {
            let is_its = |agent: &AgentId| harness::started(cx.model, *agent).is_some_and(|its| its.harness == *harness);
            let waits = sessions.later.iter().filter(|(agent, later)| later.offer.is_none_or(|it| it == *offer) && is_its(agent));
            let all: Vec<_> = waits.map(|(agent, later)| (*agent, later.made)).collect();
            for (agent, made) in all {
                cx.model.sessions.later.remove(&agent);
                // (nothing has been ended yet)
                if cx.model.sessions.going.get(&agent).is_some_and(|it| it.ends.is_none() && it.go.idle.as_ref().is_some_and(|later| later.made == made)) {
                    drops(cx, agent, &Refusal::new(ErrorCode::Cancelled, "The user doesn't want it now."));
                }
            }
        }
        model::News::Activity(activity::News::Changed { agent, .. }) => _ = cx.model.sessions.tries.remove(agent),
        // (what it was to do was for the conversation before)
        model::News::Activity(activity::News::Apart(agent)) => _ = cx.model.sessions.first.remove(agent),
        model::News::Launches(launch::News::Over { owner: Owner::Tab(tab), .. }) => {
            let Some(agent) = its(cx.model, *tab).map(|its| its.agent) else { return };
            // (one that is starting again does so all the same)
            if sessions.going.get(&agent).is_none() {
                cx.model.sessions.later.remove(&agent);
            }
        }
        _ => {}
    }
}

// ---- the commands

/// Those that somebody means. Of several, only those that run, in a tab, and that they may see. **Never what stands beside whoever asks in
/// their session, nor Atlas,** but for the user. Nobody is left: refused.
fn meant(cx: &Cx<'_>, which: &AgentSet) -> Result<Vec<AgentId>, Refusal> {
    let (harness, offer, does) = match which {
        AgentSet::One(it) => {
            let agent = agents::find(cx, it.agent)?;
            is_theirs_to_end(cx, Some(named(cx, agent)?), false)?;
            runs(cx.model, agent)?;
            return Ok(vec![agent]);
        }
        AgentSet::Changed(it) => (&it.harness, Some(it.offer), "needs that"),
        AgentSet::All(it) => (&it.harness, None, "runs"),
    };
    let is_meant = |agent: AgentId| {
        let is_its = harness::started(cx.model, agent).is_some_and(|its| its.harness == *harness);
        let needs = offer.is_none_or(|offer| harness::needs(cx.model, agent, offer).is_some());
        is_its && needs && runs(cx.model, agent).is_ok() && activity::is_shown(&cx.see(), agent)
    };
    let agents = cx.model.sessions.tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?.agent)));
    let all: Vec<_> = agents.filter(|(tab, agent)| is_theirs_to_end(cx, Some(*tab), false).is_ok() && is_meant(*agent)).map(|(_, agent)| agent).collect();
    if all.is_empty() { Err(Refusal::new(ErrorCode::NotFound, format!("No agent of {harness} {does}."))) } else { Ok(all) }
}
fn runs(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if model.sessions.going.get(&agent).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "It is starting already."));
    }
    let runs = harness::started(model, agent).is_some_and(|its| launch::runs_now(model, its.child));
    if runs { Ok(()) } else { Err(Refusal::new(ErrorCode::NotNow, "It doesn't run. Have it go on with `agent.resume`.")) }
}
/// How far they are from whoever asks, of whom the farthest counts, whether they are several, and one of them of another account.
fn about(cx: &Cx<'_>, which: &AgentSet) -> Result<(Reach, bool, bool), Refusal> {
    let all: Vec<_> = meant(cx, which)?.into_iter().map(|agent| activity::target(&cx.see(), agent)).collect();
    let other_account = all.iter().any(|it| matches!(it.is, Is::Agent { other_account: true, .. }));
    Ok((all.iter().map(|it| it.at).max().expect("there is one"), !matches!(which, AgentSet::One(_)), other_account))
}
fn words(cx: &Cx<'_>, which: &AgentSet, does: &str) -> String {
    match which {
        AgentSet::One(it) => agents::find(cx, it.agent).map_or_else(|_| does.into(), |agent| format!("{does}: {agent}.")),
        AgentSet::Changed(it) => format!("{does}: all of {} that need what changed ({:?}).", it.harness, it.offer),
        AgentSet::All(it) => format!("{does}: all of {}.", it.harness),
    }
}
/// It was at work, and its harness hasn't said in which conversation: started again it would lose that one.
fn would_forget(model: &Model, agent: AgentId) -> bool {
    let talked = tab_of(model, agent).and_then(|tab| its(model, tab)).is_some_and(|its| its.talked);
    talked && harness::started(model, agent).is_none_or(|its| its.conversation.is_none())
}
fn later(cx: &Cx<'_>, which: &AgentSet, restarts: bool) -> Later {
    let offer = if let AgentSet::Changed(it) = which { Some(it.offer) } else { None };
    Later { restarts, offer, flags: cx.caller.is_user(), made: cx.unit() }
}
/// Its row, and what waits for nothing begins.
fn puts(cx: &mut Cx<'_>, agent: AgentId, later: Later) -> Came {
    cx.model.sessions.later.insert(agent, later);
    if is_ready(cx.model, agent, cx.now().wall) { comes(cx, agent) } else { Came::Waits }
}
/// Which are done now, which wait, and which can't be.
fn sorted(all: Vec<(AgentId, Came)>) -> AgentSetReply {
    let of = |what: Came| all.iter().filter(|(_, came)| *came == what).map(|(agent, _)| *agent).collect();
    AgentSetReply { now: of(Came::Now), once_idle: of(Came::Waits), cant: of(Came::Cant) }
}
fn go(cx: &Cx<'_>, agent: AgentId) -> Result<Go, Refusal> {
    Ok(Go::on(cx, named(cx, agent)?, agent))
}
/// Whether one that is at work isn't waited for.
fn at_once(it: &AgentRestart, cx: &Cx<'_>) -> bool {
    matches!(it.which, AgentSet::One(_)) || it.losing_work == Some(true) && cx.caller.is_user()
}
impl Handle for AgentRestart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.which).map(|(at, several, other_account)| Target::new(at, Is::Restart { several, other_account }))
    }
    /// What each loses that isn't waited for. The user has said of `losing_work` that they know.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        if !at_once(self, cx) {
            return None;
        }
        let knows = self.losing_work == Some(true) && cx.caller.is_user();
        let each = |agent: AgentId| {
            let forgets = would_forget(cx.model, agent).then(|| Warning::new(&(agent, "conversation"), "It hasn't said which conversation it is in, so it begins a new one."));
            let others = go(cx, agent).ok().and_then(|go| harness::warns(cx.model, &go.wish(cx).ok()?));
            [agents::loses(cx, agent).filter(|_| !knows), forgets, others]
        };
        Warning::all(meant(cx, &self.which).ok()?.into_iter().flat_map(each).flatten())
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Start again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let is_one = matches!(self.which, AgentSet::One(_));
        let (row, at_once) = (later(cx, &self.which, true), at_once(&self, cx));
        let mut all = vec![];
        for agent in meant(cx, &self.which)? {
            let came = if !is_one && would_forget(cx.model, agent) {
                Came::Cant
            } else if !at_once {
                puts(cx, agent, row.clone())
            } else {
                let go = go(cx, agent)?;
                let warned = harness::agreed(cx.model, &go.wish(cx)?);
                // (one that is idle and begins a turn before it ends is waited for, too, and has a row from then on)
                let idle = is_idle(cx.model, agent, cx.now().wall).then(|| row.clone());
                cx.model.sessions.later.remove(&agent);
                match (Go { warned, idle, ..go }).sets_off(cx) {
                    Err(why) if is_one => return Err(why),
                    came => came.map_or(Came::Cant, |()| Came::Now),
                }
            };
            all.push((agent, came));
        }
        Ok(sorted(all).into())
    }
}
impl Handle for AgentReload {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.which).map(|(at, several, other_account)| Target::new(at, Is::Reload { several, other_account }))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Read the settings again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let row = later(cx, &self.which, false);
        let (mut all, mut why) = (vec![], None);
        for agent in meant(cx, &self.which)? {
            let only_restarts = row.offer.and_then(|offer| harness::needs(cx.model, agent, offer)) == Some(true);
            if let Can::No(words) = harness::can(cx.model, agent, &Do::Reload) {
                why = Some(Refusal::new(ErrorCode::Unsupported, words));
            } else if only_restarts {
                why = why.or(Some(Refusal::new(ErrorCode::WrongKind, "That isn't enough for them: start them again with `agent.restart`.")));
            } else {
                all.push((agent, puts(cx, agent, row.clone())));
                continue;
            }
            all.push((agent, Came::Cant));
        }
        if let Some(why) = why.filter(|_| all.iter().all(|(_, came)| *came == Came::Cant)) { Err(why) } else { Ok(sorted(all).into()) }
    }
}

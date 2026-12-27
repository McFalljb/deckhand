//! An agent starts again, or reads its settings once more: at once if it is idle, and else once it is.
//!
//! **That it is idle is a fact with a time.** What waits for it is a row, one for each agent, and nothing else is one:
//!
//! - Another wish takes the place of the one before. Each has the number of the unit that made it, so two that read the same are two.
//! - **It knows who wanted it, and is judged by that whenever it does something** (`may`): by what they may just then, not by what they might
//!   when they asked. What the user would be asked by now counts as a no, unless they have said yes to this very wish.
//! - It stays until it is known what came of it. What is half done stands in it, too (`begun`), so the next core knows as much.
//! - Only one thing leaves it waiting: that the agent does something, asked once more in the unit that ends its program (`start`), or that
//!   its harness says *not now*. Whatever else refuses it takes it away, and is said once.
//! - It goes with the user's no (`agent.reload_later`, `agent.stop`), and when its agent ends or its tab closes.

use std::{collections::BTreeSet, time::Duration};

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target, Verdict, decide},
    caller::Caller,
    command::{
        CommandArgs, CommandName,
        agents::{AgentReload, AgentRestart, AgentSet, AgentSetReply, OfferKind},
        desk::{Done, NoticeKind},
    },
    error::{ErrorCode, Refusal},
    id::AgentId,
    text::Wall,
};
use serde::{Deserialize, Serialize};

use super::{
    Sessions,
    agents::{self, is_ours, is_theirs_to_end, its_of},
    start::{Start, can_start, cancelled, drops, is_starting},
};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Handle, Now, Outcome, Step, Unasked, UnitNo, Warning, tokens::Given},
    harness::{self, Can, Do, Wish},
    launch::{self, MayRun},
    model::{self, Model, place::Words},
    views::See,
};

/// How long it waits after a harness said *not now*.
const TRIES_AGAIN: Duration = Duration::from_secs(5);
const RELOAD: &str = "An agent didn't read its settings again";
const PROMPT: &str = "Nobody can tell whether an agent got its first prompt";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Later {
    /// It starts again. Else it only reads its settings.
    pub(super) restarts: bool,
    /// What was asked for, of which this agent is one: who may do that to several isn't who may to one.
    which: AgentSet,
    pub(super) by: Caller,
    /// The user was asked, and said yes.
    #[serde(default)]
    yes: bool,
    /// It isn't waited for, whatever ends with it.
    #[serde(default)]
    pub(super) loses: bool,
    /// `Wish::warned`.
    #[serde(default)]
    pub(super) warned: Vec<ChildKey>,
    /// Its last program was told to end, and only the next one is still to come. Or its harness was told to read the settings, and hasn't
    /// answered.
    #[serde(default)]
    pub(super) begun: bool,
    /// (What the core before left is older than all.)
    #[serde(skip)]
    pub(super) made: UnitNo,
}
impl Later {
    pub(super) fn offer(&self) -> Option<OfferKind> {
        if let AgentSet::Changed(it) = &self.which { Some(it.offer) } else { None }
    }
    /// Its program has ended for this, or is about to: nobody's no brings that one back.
    pub(super) fn is_between(&self) -> bool {
        self.restarts && self.begun
    }
}
/// Whether whoever wanted it may have it now.
pub(super) fn may(model: &Model, agent: AgentId, row: &Later) -> Result<(), Refusal> {
    let see = See { model, who: &row.by, client: None };
    let name = if row.restarts { CommandName::AgentRestart } else { CommandName::AgentReload };
    let judged = match decide(row.by.asker(&Given(model)), name, &target(&see, &row.which, &[agent], row.restarts)) {
        _ if !activity::is_shown(&see, agent) => Err(activity::no_such_agent()),
        Verdict::Refuse(why) => Err(why),
        Verdict::Ask if !row.yes => Err(Refusal::new(ErrorCode::NoAccess, "Whoever wanted this would have to ask you by now.")),
        _ => Ok(()),
    };
    judged.map_err(|why| Refusal::new(why.code(), format!("{} You can still do it yourself.", why.message())))
}
/// How far they are from whoever asks, of whom the farthest counts, whether they are several, and one of them of another account.
fn target(see: &See<'_>, which: &AgentSet, agents: &[AgentId], restarts: bool) -> Target {
    let all: Vec<_> = agents.iter().map(|agent| activity::target(see, *agent)).collect();
    let other_account = all.iter().any(|it| matches!(it.is, Is::Agent { other_account: true, .. }));
    let several = !matches!(which, AgentSet::One(_));
    let is = if restarts { Is::Restart { several, other_account } } else { Is::Reload { several, other_account } };
    Target::new(all.iter().map(|it| it.at).max().expect("there is one"), is)
}

/// It does nothing, nothing of it runs in the background, and nobody has begun to type something there.
pub(super) fn is_idle(model: &Model, agent: AgentId, now: Wall) -> bool {
    matches!(activity::does_behind(model, agent, now), Some(ActivityState::Idle(_))) && harness::line_is_free(model, agent)
}
pub(super) fn still_runs(model: &Model, agent: AgentId) -> bool {
    harness::started(model, agent).is_some_and(|its| launch::may_run(model, its.child) == MayRun::Yes)
}
fn is_ready(model: &Model, agent: AgentId, now: Wall) -> bool {
    let (sessions, row) = (&model[Sessions], model[Sessions].later.get(&agent));
    let is_free = match row {
        Some(row) if row.begun => row.restarts && !still_runs(model, agent) && !activity::is_ending(model, agent),
        Some(row) if row.loses => true,
        _ => is_idle(model, agent, now),
    };
    is_free && sessions.going.get(&agent).is_none() && row.is_none_or(|row| !row.restarts || can_start(model))
}
/// It waits on, and for how long at least.
fn not_now(cx: &mut Cx<'_>, agent: AgentId) -> bool {
    let at = cx.now().mono.after(TRIES_AGAIN);
    cx.model[Sessions].tries.insert(agent, at);
    false
}
/// Those for whom something waits that can be done now, or tried again then.
fn waiting(model: &Model, now: Wall) -> impl Iterator<Item = (AgentId, Option<Moment>)> {
    let sessions = &model[Sessions];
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
    let all: BTreeSet<_> = waiting(cx.model, now.wall).filter(|(_, at)| at.is_none_or(|at| at <= now.mono)).map(|(agent, _)| agent).collect();
    // (what can't be is said already)
    all.into_iter().for_each(|agent| _ = comes(cx, agent));
}
/// Whether it is at it now, or has to wait. An error: it can't be, and whoever doesn't hear this is told.
type Came = Result<bool, Refusal>;
/// Its turn has come, and it gets what waited for that. One thing at a time.
fn comes(cx: &mut Cx<'_>, agent: AgentId) -> Came {
    let sessions = &mut cx.model[Sessions];
    sessions.tries.remove(&agent);
    let row = sessions.later.get(&agent).cloned();
    if let Some(prompt) = sessions.first.get(&agent).filter(|_| !row.as_ref().is_some_and(|row| row.begun || row.loses)).cloned() {
        let sent = harness::tell_first(cx, agent, prompt).and_then(|on| cx.begin(on, Told { agent, reloads: None }));
        if sent.is_err() {
            return Ok(not_now(cx, agent));
        }
        cx.model[Sessions].first.remove(&agent);
        harness::set_first_pending(cx, agent, false);
        return Ok(false);
    }
    let row = row.expect("something waits for it");
    if row.restarts {
        return Start { no: row.made, by: row.by, ..Start::on(cx, agent) }.by_itself(cx).map(|()| true);
    }
    if let Err(why) = may(cx.model, agent, &row).and_then(|()| tells(cx, agent, Do::Reload, Some(row.made))) {
        return reloaded(cx, agent, row.made, Err(why));
    }
    cx.model[Sessions].later.change(&agent).expect("just read").begun = true;
    Ok(true)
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
            // (what can't be is said already)
            _ = reloaded(cx, self.agent, made, came);
        } else if let Err(why) = came {
            didnt(cx, self.agent, PROMPT, &why);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Told {
    fn still(&self, cx: &Cx<'_>) -> bool {
        let is_wanted = |made| cx.model[Sessions].later.get(&self.agent).is_some_and(|row| row.made == made);
        activity::is_there(cx.model, self.agent) && self.reloads.is_none_or(is_wanted)
    }
}
/// How that went, for this very row. If it is gone, nobody wants to know; and another one that is there has its turn now.
fn reloaded(cx: &mut Cx<'_>, agent: AgentId, made: UnitNo, came: Result<(), Refusal>) -> Came {
    let Some(row) = cx.model[Sessions].later.change(&agent) else { return Err(cancelled()) };
    if row.made != made {
        row.begun &= row.restarts;
        return Err(cancelled());
    }
    if came.as_ref().is_err_and(|why| why.code() == ErrorCode::NotNow) {
        row.begun = false;
        return Ok(not_now(cx, agent));
    }
    cx.model[Sessions].later.remove(&agent);
    came.map(|()| true).inspect_err(|why| didnt(cx, agent, RELOAD, why))
}
/// The user hears of it, since nobody waits for the answer.
fn didnt(cx: &mut Cx<'_>, agent: AgentId, what: &str, why: &Refusal) {
    // (with its harness: whoever isn't shown the agent isn't told of this, also once its tab is gone)
    let harness = harness::started(cx.model, agent).map(|its| its.harness.clone());
    let mut notice = Notice { harness, summary: Some(Words::new(why.message())), ..Notice::new(NoticeKind::Agent, what) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
}

/// What the core before left. Nobody can tell whether a reload was done that was under way, so it isn't done twice.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let all: Vec<_> = cx.model[Sessions].later.iter().filter(|(_, row)| row.begun && !row.restarts).map(|(agent, _)| *agent).collect();
    for agent in all {
        cx.model[Sessions].later.remove(&agent);
        didnt(cx, agent, RELOAD, &Refusal::new(ErrorCode::Interrupted, "Deckhand ended in between, so nobody can tell whether it did."));
    }
    let firsts: Vec<_> = cx.model[Sessions].first.iter().map(|(agent, _)| *agent).collect();
    for agent in firsts {
        harness::set_first_pending(cx, agent, true);
    }
    sweeps(cx);
}
/// Nothing waits for an agent that has ended, but its next program. (One that was just being looked for comes all the same.)
fn sweeps(cx: &mut Cx<'_>) {
    let over = |(agent, row): (&AgentId, &Later)| (is_ours(cx.model, *agent).is_err() || !row.is_between() && !still_runs(cx.model, *agent)).then_some(*agent);
    let all: Vec<_> = cx.model[Sessions].later.iter().filter_map(over).collect();
    for agent in all {
        let sessions = &mut cx.model[Sessions];
        if sessions.going.get(&agent).is_some() {
            sessions.later.change(&agent).expect("just seen").begun = true;
        } else {
            sessions.later.remove(&agent);
        }
    }
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    if let Some(harness::News::PutOff { harness, offer }) = news.of() {
        let is_its = |agent: &AgentId| harness::started(cx.model, *agent).is_some_and(|its| its.harness == *harness);
        let waits = cx.model[Sessions].later.iter().filter(|(agent, row)| !row.is_between() && row.offer().is_none_or(|it| it == *offer) && is_its(agent));
        let all: Vec<_> = waits.map(|(agent, _)| *agent).collect();
        all.into_iter().for_each(|agent| drops(cx, agent, &Refusal::new(ErrorCode::Cancelled, "The user doesn't want it now.")));
    }
    if let Some(launch::News::Over { .. } | launch::News::Gone(_)) = news.of() {
        sweeps(cx);
    }
    match news.of() {
        Some(activity::News::Changed { agent, .. }) => _ = cx.model[Sessions].tries.remove(agent),
        // (what it was to do was for the conversation before)
        Some(activity::News::Apart(agent)) => {
            cx.model[Sessions].first.remove(agent);
            harness::set_first_pending(cx, *agent, false);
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
            is_ours(cx.model, agent)?;
            is_theirs_to_end(cx, agent, false)?;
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
    let agents = cx.model[Sessions].tabs.iter().filter_map(|(_, row)| Some(row.agent.as_ref()?.agent));
    let all: Vec<_> = agents.filter(|agent| is_theirs_to_end(cx, *agent, false).is_ok() && is_meant(*agent)).collect();
    if all.is_empty() { Err(Refusal::new(ErrorCode::NotFound, format!("No agent of {harness} {does}."))) } else { Ok(all) }
}
fn runs(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if is_starting(model, agent) {
        return Err(Refusal::new(ErrorCode::Busy, "It is starting already."));
    }
    let runs = harness::started(model, agent).is_some_and(|its| launch::runs_now(model, its.child));
    if runs { Ok(()) } else { Err(Refusal::new(ErrorCode::NotNow, "It doesn't run. Have it go on with `agent.resume`.")) }
}
fn about(cx: &Cx<'_>, which: &AgentSet, restarts: bool) -> Result<Target, Refusal> {
    Ok(target(&cx.see(), which, &meant(cx, which)?, restarts))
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
    let talked = its_of(model, agent).is_some_and(|its| its.talked);
    talked && harness::started(model, agent).is_none_or(|its| its.conversation.is_none())
}
/// The wish of the command that runs. (It runs, so where the user has to be asked they have said yes.)
fn later(cx: &Cx<'_>, which: &AgentSet, restarts: bool) -> Result<Later, Refusal> {
    let name = if restarts { AgentRestart::NAME } else { AgentReload::NAME };
    let yes = decide(cx.caller.asker(&Given(cx.model)), name, &about(cx, which, restarts)?) == Verdict::Ask;
    Ok(Later { restarts, which: which.clone(), by: cx.caller.clone(), yes, loses: false, warned: vec![], begun: false, made: cx.unit() })
}
/// Its row, and what waits for nothing begins.
fn puts(cx: &mut Cx<'_>, agent: AgentId, mut row: Later) -> Came {
    // (a harness answers one at a time, and doesn't say which)
    row.begun = !row.restarts && cx.waiting::<Told>().any(|it| it.agent == agent && it.reloads.is_some());
    let is_now = !row.begun && (row.loses || is_idle(cx.model, agent, cx.now().wall));
    cx.model[Sessions].later.insert(agent, row);
    if is_now { comes(cx, agent) } else { Ok(false) }
}
/// Which are done now, which wait, and which can't be. If none can, whoever asked hears why.
fn sorted(all: Vec<(AgentId, Came)>) -> Outcome<AgentSetReply> {
    if all.iter().all(|(_, came)| came.is_err()) {
        return Err(all.into_iter().find_map(|(_, came)| came.err()).expect("somebody was meant"));
    }
    let of = |what: Option<bool>| all.iter().filter(|(_, came)| came.as_ref().ok().copied() == what).map(|(agent, _)| *agent).collect();
    Ok(AgentSetReply { now: of(Some(true)), once_idle: of(Some(false)), cant: of(None) }.into())
}
/// As its row will have it start: nobody sits at it by then, so every doubt is one that the user has to agree to now.
fn wish(cx: &Cx<'_>, agent: AgentId) -> Result<Wish, Refusal> {
    Ok(Wish { by_hand: false, ..Start::on(cx, agent).wish(cx)? })
}
/// Whether one that is at work isn't waited for.
fn at_once(it: &AgentRestart, cx: &Cx<'_>) -> bool {
    matches!(it.which, AgentSet::One(_)) || it.losing_work == Some(true) && cx.caller.is_user()
}
impl Handle<Sessions> for AgentRestart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.which, true)
    }
    /// What each loses that isn't waited for, and what may write into the conversation of one that is started beside it. The user has said
    /// of `losing_work` that they know.
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let (at_once, knows) = (at_once(self, cx), self.losing_work == Some(true) && cx.caller.is_user());
        let each = |agent: AgentId| {
            let forgets = (at_once && would_forget(cx.model, agent)).then(|| Warning::new(&(agent, "conversation"), "It hasn't said which conversation it is in, so it begins a new one."));
            let others = wish(cx, agent).ok().and_then(|wish| harness::warns(cx.model, &wish));
            [agents::loses(cx, agent).filter(|_| at_once && !knows), forgets, others]
        };
        Warning::all(meant(cx, &self.which).ok()?.into_iter().flat_map(each).flatten())
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Start again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let is_one = matches!(self.which, AgentSet::One(_));
        let (row, at_once) = (later(cx, &self.which, true)?, at_once(&self, cx));
        let mut all = vec![];
        for agent in meant(cx, &self.which)? {
            let came = if !is_one && would_forget(cx.model, agent) {
                Err(Refusal::new(ErrorCode::NotNow, "It hasn't said which conversation it is in, so it would begin a new one."))
            } else {
                // (one that is idle and begins a turn before it ends is waited for, too)
                let loses = at_once && !is_idle(cx.model, agent, cx.now().wall);
                let warned = wish(cx, agent).map(|wish| harness::agreed(cx.model, &wish)).unwrap_or_default();
                puts(cx, agent, Later { loses, warned, ..row.clone() })
            };
            all.push((agent, came));
        }
        sorted(all)
    }
}
impl Handle<Sessions> for AgentReload {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.which, false)
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        words(cx, &self.which, "Read the settings again")
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSetReply> {
        let row = later(cx, &self.which, false)?;
        let mut all = vec![];
        for agent in meant(cx, &self.which)? {
            let only_restarts = row.offer().and_then(|offer| harness::needs(cx.model, agent, offer)) == Some(true);
            let can = match harness::can(cx.model, agent, &Do::Reload) {
                Can::No(words) => Err(Refusal::new(ErrorCode::Unsupported, words)),
                _ if only_restarts => Err(Refusal::new(ErrorCode::WrongKind, "That isn't enough for them: start them again with `agent.restart`.")),
                _ => Ok(()),
            };
            all.push((agent, can.and_then(|()| puts(cx, agent, row.clone()))));
        }
        sorted(all)
    }
}

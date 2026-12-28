//! What each agent was started with, and who may write into which conversation.
//!
//! **What somebody wants and what runs are two things.** A setting says the first; the second stands here, one row for each agent. Nobody
//! works out from today's settings what runs. And what is about to run is a third thing: it takes the place of what ran only when it runs.
//!
//! **A conversation has one writer.** Nobody keeps that: it follows from the programs that may still run (`launch::agents`), and from what
//! is known of each here. A row can be missing, old or unreadable, and then nobody knows it: that is never taken for *no*.
//!
//! | A program of another agent | Whoever wants to go on with the conversation |
//! |---|---|
//! | has it, and runs. This goes before all else | `still_running`, with its tab |
//! | has it, and its tab has closed, but it hasn't ended yet | `busy` |
//! | has it, and nobody can tell whether it runs | agrees to that very program, or hears `busy` |
//! | runs, and hasn't said which one it has. It may be this one: the same harness, account and folder, it began since, and nobody else has said that it is theirs | the same. Somebody who sits at it is only told |
//! | is one of which that isn't known: no row says what it was started with, or one that can't be read, or that is from before a store was put back | agrees to that very program, or hears `busy` |
//!
//! **Whoever agrees to go on beside a program agrees to nothing else.** It stays as it is, and so does all that is written down of it:
//! whoever comes next is asked, too. Two are given up: an earlier one of the agent's own, which is ended if it still runs, and one that
//! nobody can ever say anything of (`launch::is_lost`), whose record goes.
//!
//! **A harness can lead an agent into the conversation of another one by itself,** with its `/resume`. Then both are warned, and none is
//! ended. What is for an agent goes to that agent as before. But nobody else goes on with that conversation, and neither of the two starts
//! again while the other runs.
//!
//! **A row goes** once its agent is forgotten and none of its programs can run any more: in the unit in which the later of the two is so.

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    command::desk::NoticeKind,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, StoreEpoch},
    number::{Count, Positive},
    text::{HarnessId, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Applied, Can, Chosen, Do, Harnesses, Program, Wish, adapter, composer, start};
use crate::{
    activity::{self, Account, Notice},
    engine::{Cx, On},
    launch::{self, Launches, MayRun, Speaker},
    model::{
        Model,
        place::{Place, Words},
    },
    workspace::WorksIn,
};

/// Of one agent. Each that is there reserves its conversation. **If a newer core knows of one more, this one can't read the row,** and
/// doesn't take it for one that reserves less.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Row {
    /// What runs, or ran last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs: Option<Started>,
    /// The holder was told to start it, and hasn't said yet that it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub begins: Option<Started>,
}
impl Row {
    fn all(&self) -> impl Iterator<Item = &Started> {
        self.runs.iter().chain(&self.begins)
    }
    /// What it was started with last, whether that runs already or not.
    pub fn last(&self) -> Option<&Started> {
        self.begins.as_ref().or(self.runs.as_ref())
    }
}
/// (There is never its environment here, nor its token.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub child: ChildKey,
    pub harness: HarnessId,
    pub began: Wall,
    pub terminal: bool,
    pub program: Program,
    /// By its folder: a name can become another's. Its home, too, is one. `None`: its harness has no others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    pub folder: Place,
    /// The checkout that this was in when it started. `None`: nobody looked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub works_in: Option<WorksIn>,
    /// As its integration said it last (`reported`), or as it was started. `None`: nobody knows it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
    #[serde(default)]
    pub(super) reported: bool,
    /// The epoch of the store in which that was so. If it is another one now, an older store may have been put back, and it can have
    /// gone into any conversation since.
    pub(super) epoch: StoreEpoch,
    pub confinement: Confinement,
    #[serde(default)]
    pub chosen: Chosen,
    /// What came of that, and of what the user had chosen before.
    #[serde(default)]
    pub applied: Applied,
}

/// What an agent runs with, or ran with last. (Not what is about to run.)
pub fn started(model: &Model, agent: AgentId) -> Option<&Started> {
    model[Harnesses].started.get(&agent)?.runs.as_ref()
}

/// **Every program of an agent's that may run and write,** with what it was started with: also one of which nobody can tell whether it
/// still runs. (Of one without a record nobody knows where it is.)
pub fn writers(model: &Model) -> impl Iterator<Item = (AgentId, &Started, MayRun)> {
    let its = |(child, _, may_run)| {
        let found = model[Harnesses].started.iter().find_map(|(agent, row)| Some((*agent, row.all().find(|its| its.child == child)?)));
        found.filter(|(_, its)| writes(its.confinement)).map(|(agent, its)| (agent, its, may_run))
    };
    launch::agents(model).into_iter().filter_map(its)
}
/// Whether a program that is confined like that can change a file.
pub fn writes(is: Confinement) -> bool {
    !start::keeps(is, Confinement::ReadOnly)
}
/// The program that it is about to run with: from its start until that runs.
pub fn begins(model: &Model, agent: AgentId) -> Option<ChildKey> {
    model[Harnesses].started.get(&agent)?.begins.as_ref().map(|its| its.child)
}
/// Whether this one is known to have run, or nobody can tell.
pub fn has_run(model: &Model, agent: AgentId, child: ChildKey) -> bool {
    match model[Harnesses].started.find(&agent) {
        Some(Ok(row)) => row.runs.as_ref().is_some_and(|its| its.child == child),
        Some(Err(_)) => true,
        None => false,
    }
}

/// Who can be at the conversation that a wish goes on with, and what can still run of the wish's own agent.
#[derive(Debug, Default)]
pub(super) struct Others {
    /// It has it for certain, and runs or is still ending.
    pub has_it: Option<(AgentId, ChildKey)>,
    /// (If somebody has it for certain, these don't matter.)
    pub doubts: Vec<(ChildKey, Doubt)>,
    /// The agent's own that runs: it ends before the next one begins.
    pub own: Option<ChildKey>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Doubt {
    /// An earlier one of the agent's own, as its start says, and nobody will ever know whether it runs.
    Own,
    /// It has it, and nobody can tell whether it runs.
    MayRun,
    /// It runs, and all is known of it but its conversation.
    Silent,
    Unknown,
}
impl Doubt {
    /// What isn't known, and what becomes of it if somebody goes on.
    pub fn words(self) -> &'static str {
        match self {
            Self::Own => "Nobody can tell whether this agent's last program still runs. If it still runs, Deckhand ends it. Where it can't, both go on.",
            Self::MayRun => "Nobody can tell whether a program from before still runs in this conversation. If one does, it goes on, and both write into it.",
            Self::Silent => "An agent that runs there hasn't said yet which conversation it has. If it is this one, it goes on, and both write into it.",
            Self::Unknown => "Nobody can tell which conversation a program from before has. If it is this one, it goes on, and both write into it.",
        }
    }
}
/// `began`: when the conversation did, if the wish doesn't know it.
pub(super) fn others(model: &Model, wish: &Wish, account: Option<&Account>, began: Option<Wall>) -> Others {
    writers_of(model, Some(wish.agent), &wish.harness, &wish.folder, account, wish.goes_on().map(|(id, says)| (id, began.or(says))))
}
/// For a new tab there is no earlier program of its own.
pub(super) fn writers_of(model: &Model, own: Option<AgentId>, harness: &HarnessId, work: &Place, account: Option<&Account>, talk: Option<(&ConversationId, Option<Wall>)>) -> Others {
    let (rows, now, mut found) = (&model[Harnesses].started, model.engine.epoch(), Others::default());
    let all = || rows.iter().flat_map(|(agent, row)| row.all().map(|its| (*agent, its)));
    // (of one that has none nobody knows it)
    let is_another = |its: Option<&Account>| its.zip(account).is_some_and(|(its, one)| its.folder != one.folder);
    // (a file's time can be in whole seconds)
    let second = |at: Wall| at.ms().div_euclid(1_000);
    for (child, agent, may_run) in launch::agents(model) {
        let row = all().find(|(_, its)| its.child == child);
        let runs = may_run == MayRun::Yes;
        if let Some(own) = own.filter(|own| row.map(|it| it.0).or(agent) == Some(*own)) {
            let is_its = model[Launches].get(child).is_some_and(|start| start.speaker == Some(Speaker::Agent(own)));
            if runs {
                found.own = Some(child)
            } else {
                found.doubts.push((child, if is_its { Doubt::Own } else { Doubt::MayRun }))
            }
            continue;
        }
        let Some((conversation, began)) = talk else { continue };
        let doubt = match row {
            None => Doubt::Unknown,
            Some((_, its)) if &its.harness != harness => continue,
            Some((agent, its)) if its.epoch == now && its.conversation.is_some() => {
                if its.conversation.as_ref() != Some(conversation) {
                    continue;
                }
                if runs {
                    found.has_it = Some((agent, child));
                }
                Doubt::MayRun
            }
            Some((_, its)) if is_another(its.account.as_ref()) => continue,
            // (it can have gone since into a conversation of another folder)
            Some((_, its)) if its.epoch != now => Doubt::Unknown,
            Some((_, its)) if &its.folder != work => continue,
            Some((agent, its)) => {
                let is_anothers = |(other, it): (AgentId, &Started)| other != agent && it.reported && it.epoch == now && it.harness == its.harness && it.conversation.as_ref() == Some(conversation);
                if all().any(is_anothers) || began.is_some_and(|began| second(began) < second(its.began)) {
                    continue;
                }
                if runs { Doubt::Silent } else { Doubt::Unknown }
            }
        };
        found.doubts.push((child, doubt));
    }
    found
}

// ---- what whoever speaks with one calls

/// Whether this can be had of an agent now.
pub fn can(model: &Model, agent: AgentId, what: &Do) -> Can {
    let its = started(model, agent).filter(|its| launch::runs_now(model, its.child) && activity::is_there(model, agent));
    let Some(its) = its else { return Can::NotYet("It doesn't run now.") };
    let way = adapter::of(model, &its.harness).ok().and_then(|it| Some((it, start::way(it.facts(), its.terminal, its.program.version)?)));
    let Some((adapter, way)) = way else { return Can::No("This Deckhand doesn't know how to speak with it.") };
    let can = match what {
        Do::Prompt(_) => way.can.prompt,
        Do::Interrupt => way.can.interrupt,
        Do::Reload => way.can.reload,
        Do::Rename(_) => way.can.rename,
        Do::Model(_) => way.can.switch,
    };
    let is_there = way.reporter != Reporter::Link || activity::is_linked(model, agent);
    if can != Can::Yes {
        return can;
    }
    if !is_there { Can::NotYet("It hasn't connected to Deckhand yet.") } else { adapter.ready(model, agent, what) }
}
/// Has an agent do this: `cx.wait(harness::tell(cx, agent, what)?, …)`. What it can't is refused, and then nothing has left.
pub fn tell(cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
    can(cx.model, agent, &what).or_refused()?;
    let its = started(cx.model, agent).expect("it can do something");
    let (harness, terminal, version) = (its.harness.clone(), its.terminal, its.program.version);
    let is_prompt = matches!(what, Do::Prompt(_));
    let adapter = adapter::of(cx.model, &harness)?;
    let is_link = start::way(adapter.facts(), terminal, version).is_some_and(|way| way.reporter == Reporter::Link);
    let on = adapter.act(cx, agent, what)?;
    // (one that is typed counts once the holder has its Enter: `composer`;
    //  one over a link reports its own turn start and prompt outcome)
    if is_prompt && !is_link && composer::types_for(cx.model, agent).is_none() {
        activity::prompted(cx, agent);
    }
    Ok(on)
}
/// The last GivePrompt number issued here. A retry keeps the original number.
pub fn last_delivery(model: &Model, agent: AgentId) -> Count {
    model[Harnesses].deliveries.get(&agent).copied().unwrap_or_default()
}

/// Reserve a number in the unit that commits the prompt, before it can leave.
pub fn next_delivery(cx: &mut Cx<'_>, agent: AgentId) -> Result<Positive, Refusal> {
    if !activity::is_there(cx.model, agent) {
        return Err(activity::no_such_agent());
    }
    if matches!(cx.model[Harnesses].deliveries.find(&agent), Some(Err(_))) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "This Deckhand cannot read the last prompt number."));
    }
    let next = u32::try_from(last_delivery(cx.model, agent).get())
        .ok()
        .and_then(|n| n.checked_add(1))
        .and_then(Positive::new)
        .ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No more prompt numbers are available."))?;
    cx.model[Harnesses].deliveries.insert(agent, next.get().into());
    cx.lasts();
    Ok(next)
}

/// Delivers an agent's held startup prompt (`sessions.first`) ahead of any later parked prompt.
pub fn tell_first(cx: &mut Cx<'_>, agent: AgentId, text: deckhand_protocol::text::Text) -> Result<On<()>, Refusal> {
    let what = Do::Prompt(text.clone());
    can(cx.model, agent, &what).or_refused()?;
    let its = started(cx.model, agent).expect("it can do something");
    let (harness, terminal, version) = (its.harness.clone(), its.terminal, its.program.version);
    let adapter = adapter::of(cx.model, &harness)?;
    let is_link = start::way(adapter.facts(), terminal, version).is_some_and(|way| way.reporter == Reporter::Link);
    let on = adapter.first_prompt(cx, agent, text)?;
    if !is_link && composer::types_for(cx.model, agent).is_none() {
        activity::prompted(cx, agent);
    }
    Ok(on)
}
/// Whether `agent` still has an undelivered startup prompt waiting in `sessions.first`.
pub fn first_pending(model: &Model, agent: AgentId) -> bool {
    model[Harnesses].first_pending.get(&agent).is_some()
}
/// Marks whether `agent` currently has an undelivered startup prompt in `sessions.first`.
pub fn set_first_pending(cx: &mut Cx<'_>, agent: AgentId, pending: bool) {
    if pending {
        cx.model[Harnesses].first_pending.insert(agent, ());
    } else {
        cx.model[Harnesses].first_pending.remove(&agent);
    }
}

// ---- what becomes of a row

/// Its integration names the conversation that it is in. (Only a program that runs has a token, so it is what runs that says it.)
pub(super) fn is_in(cx: &mut Cx<'_>, agent: AgentId, conversation: &ConversationId) {
    let epoch = cx.model.engine.epoch();
    let Some(its) = started(cx.model, agent) else { return };
    let was_there = (its.conversation.as_ref(), its.epoch) == (Some(conversation), epoch);
    if was_there && its.reported {
        return;
    }
    let harness = its.harness.clone();
    let its = cx.model[Harnesses].started.change(&agent).and_then(|row| row.runs.as_mut()).expect("just seen");
    (its.conversation, its.reported, its.epoch) = (Some(conversation.clone()), true, epoch);
    if was_there {
        return;
    }
    let model = &*cx.model;
    let has_it = |its: &Started| its.harness == harness && its.epoch == epoch && its.conversation.as_ref() == Some(conversation) && launch::may_run(model, its.child) == MayRun::Yes;
    let both: Vec<_> = model[Harnesses].started.iter().filter(|(_, row)| row.all().any(has_it)).map(|(agent, _)| *agent).collect();
    for agent in both.iter().filter(|_| both.len() > 1) {
        // (without the conversation's name: whoever looks at one of the two hears of the other)
        let summary = Some(Words::new("What one of them does there, the other doesn't see. End one of the two."));
        let mut notice = Notice { harness: Some(harness.clone()), summary, ..Notice::new(NoticeKind::Agent, "Two agents are in one conversation") };
        activity::known(cx, *agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
        activity::ring(cx, notice);
    }
}
/// It runs, so it is what this agent runs with.
pub(super) fn runs(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model[Harnesses].started.change_each(|_, row| {
        if row.begins.as_ref().is_some_and(|its| its.child == child) {
            row.runs = row.begins.take();
        }
    });
}
fn is_needed(model: &Model, agent: AgentId, row: &Row) -> bool {
    row.all().any(|its| activity::is_there(model, agent) || launch::may_run(model, its.child) != MayRun::No)
}
/// An agent was forgotten, or there are no programs of these any more. One that never ran leaves what ran before it as it was. (Of
/// another one that is over by now it may still have to be heard that it ran.)
pub(super) fn sweeps(cx: &mut Cx<'_>, gone: &[ChildKey]) {
    cx.model[Harnesses].started.change_each(|_, row| row.begins = row.begins.take().filter(|its| !gone.contains(&its.child)));
    let model = &*cx.model;
    let gone: Vec<_> = model[Harnesses].started.iter().filter(|(agent, row)| !is_needed(model, **agent, row)).map(|(agent, _)| *agent).collect();
    gone.iter().for_each(|agent| {
        let _ = cx.model[Harnesses].started.remove(agent);
        let _ = cx.model[Harnesses].first_pending.remove(agent);
    });
}
pub(super) fn check(model: &Model) {
    for (agent, count) in model[Harnesses].deliveries.iter() {
        assert!(activity::is_there(model, *agent) && count.get() > 0, "invalid delivery counter for {agent}");
    }
    for (agent, row) in model[Harnesses].started.iter() {
        assert!(is_needed(model, *agent, row), "{agent} is forgotten and has ended, and what it was started with is still there");
        let is_over = |its: &Started| launch::may_run(model, its.child) == MayRun::No;
        assert!(!row.begins.as_ref().is_some_and(is_over), "what {agent} was to run with never ran, and it is still there");
    }
}

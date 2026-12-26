//! What each agent was started with, and who may write into which conversation.
//!
//! **What somebody wants and what runs are two things.** A setting says the first; the second stands here, one row for each agent, from
//! the unit in which its program is started. Nobody works out from today's settings what runs.
//!
//! **A conversation has one writer.** Nobody keeps that: it follows from the rows, and from `launch::may_run` of the programs that they
//! name. So it begins with the unit of the start, and ends when that program is surely gone, whatever became of the core, the session
//! holder or the tab.
//!
//! | Another agent | Whoever wants to go on with the conversation |
//! |---|---|
//! | has it, and runs | `still_running`, with its tab |
//! | has it, and its tab has closed, but its program hasn't ended yet | `busy` |
//! | has it, and nobody will ever know whether its program runs | the user is asked. For a job: `busy` |
//! | runs, and hasn't said which one it has. This one may be it: the same harness, account and folder, it began since, and no other agent has it | the user is told, and an agent's wish asks them. For a job: `busy` |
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
    error::Refusal,
    id::{AgentId, ConversationId},
    text::{HarnessId, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Can, Chosen, Do, Harnesses, Program, Wish, adapter, start};
use crate::{
    activity::{self, Account, Notice},
    engine::{Cx, On},
    launch::{self, MayRun, Owner},
    model::{
        Model,
        place::{Place, Words},
    },
};

/// (There is never its environment here, nor its token.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Started {
    pub harness: HarnessId,
    /// Its own, and one beside it if it needs two: `beside`.
    pub programs: Vec<ChildKey>,
    pub began: Wall,
    pub terminal: bool,
    pub program: Program,
    /// By its folder: a name can become another's. `None`: the harness's own home.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<Account>,
    pub folder: Place,
    /// As its integration said it last, or as it was started. `None`: nobody knows it yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
    pub confinement: Confinement,
    #[serde(default)]
    pub chosen: Chosen,
}
impl Started {
    fn may_run(&self, model: &Model) -> MayRun {
        let each = |says: MayRun| self.programs.iter().any(|child| launch::may_run(model, *child) == says);
        if each(MayRun::Yes) {
            MayRun::Yes
        } else if each(MayRun::NobodyKnows) {
            MayRun::NobodyKnows
        } else {
            MayRun::No
        }
    }
}

/// What an agent was started with last.
pub fn started(model: &Model, agent: AgentId) -> Option<&Started> {
    model.harness.started.get(&agent)
}
pub(super) fn may_run(model: &Model, agent: AgentId) -> MayRun {
    started(model, agent).map_or(MayRun::No, |row| row.may_run(model))
}
/// Whoever still wants one of its programs.
pub(super) fn owner(model: &Model, agent: AgentId) -> Option<&Owner> {
    started(model, agent)?.programs.iter().find_map(|child| Some(&model.launch.get(*child)?.owner))
}

/// How an agent stands to a conversation that somebody wants to go on with.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Held {
    /// It has it, and runs, or is still ending.
    HasIt,
    /// It had it, and nobody will ever know whether these programs of it run.
    NobodyKnows(Vec<ChildKey>),
    /// Nobody knows yet whether it is this one that it has.
    MayHaveIt,
}
impl Held {
    /// `None`: it is certain.
    pub fn doubt(&self) -> Option<&'static str> {
        match self {
            Self::HasIt => None,
            Self::NobodyKnows(_) => Some("Nobody can tell whether a program from before still runs in this conversation. If one does, both write into it."),
            Self::MayHaveIt => Some("An agent that runs there hasn't said yet which conversation it has. If it is this one, both write into it."),
        }
    }
}
/// Who else can be at the conversation that a wish goes on with, and what nobody knows of the agent's own last program. `None`: an
/// agent whose row this core can't read, so it can have any. `began`: when the conversation did, if the wish doesn't know it.
pub(super) fn others(model: &Model, wish: &Wish, account: Option<&Account>, began: Option<Wall>) -> Vec<(Option<AgentId>, Held)> {
    let rows = &model.harness.started;
    let unknown = |row: &Started| Held::NobodyKnows(row.programs.iter().copied().filter(|child| launch::may_run(model, *child) == MayRun::NobodyKnows).collect());
    let own = rows.get(&wish.agent).filter(|row| row.may_run(model) == MayRun::NobodyKnows);
    let mut all: Vec<_> = own.map(|row| (Some(wish.agent), unknown(row))).into_iter().collect();
    let Some((conversation, says)) = wish.goes_on() else { return all };
    let began = began.or(says);
    let has_it = |row: &Started| row.harness == wish.harness && row.conversation.as_ref() == Some(conversation);
    let is_somebodys = rows.iter().any(|(_, row)| has_it(row));
    let folder = |account: Option<&Account>| account.map(|it| it.folder.clone());
    for (agent, row) in rows.iter().filter(|(agent, _)| **agent != wish.agent) {
        let may_have_it = || {
            let is_there = row.harness == wish.harness && row.folder == wish.folder && folder(row.account.as_ref()) == folder(account);
            row.conversation.is_none() && !is_somebodys && is_there && began.is_none_or(|began| began >= row.began)
        };
        let held = match row.may_run(model) {
            MayRun::No => continue,
            MayRun::Yes if has_it(row) => Held::HasIt,
            MayRun::NobodyKnows if has_it(row) => unknown(row),
            _ if may_have_it() => Held::MayHaveIt,
            _ => continue,
        };
        all.push((Some(*agent), held));
    }
    if rows.has_unread() {
        all.push((None, Held::MayHaveIt));
    }
    all
}

/// This agent has a second program from now on, like a server beside its terminal: in the unit of its `launch::start`. As long as one of
/// them can run, the conversation is its own.
pub fn beside(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    let Some(mut row) = started(cx.model, agent).cloned() else { return };
    row.programs.retain(|child| launch::may_run(cx.model, *child) != MayRun::No);
    row.programs.push(child);
    cx.model.harness.started.insert(agent, row);
}

// ---- what whoever speaks with one calls

/// Whether this can be had of an agent now.
pub fn can(model: &Model, agent: AgentId, what: &Do) -> Can {
    let Some(row) = started(model, agent).filter(|row| row.may_run(model) == MayRun::Yes) else { return Can::NotYet("It doesn't run now.") };
    let way = adapter::of(&row.harness).ok().and_then(|its| start::way(its.facts(), row.terminal, row.program.version));
    let Some(way) = way else { return Can::No("This Deckhand doesn't know how to speak with it.") };
    let can = match what {
        Do::Prompt(_) => way.can.prompt,
        Do::Interrupt => way.can.interrupt,
        Do::Reload => way.can.reload,
        Do::Rename(_) => way.can.rename,
        Do::Model(_) => way.can.switch,
    };
    let is_there = way.reporter != Reporter::Link || activity::is_linked(model, agent);
    if can == Can::Yes && !is_there { Can::NotYet("It hasn't connected to Deckhand yet.") } else { can }
}
/// Has an agent do this: `cx.wait(harness::tell(cx, agent, what)?, …)`. What it can't is refused, and then nothing has left.
pub fn tell(cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
    can(cx.model, agent, &what).or_refused()?;
    let harness = started(cx.model, agent).expect("it can do something").harness.clone();
    adapter::of(&harness)?.act(cx, agent, what)
}

// ---- what becomes of a row

/// Its integration names the conversation that it is in.
pub(super) fn is_in(cx: &mut Cx<'_>, agent: AgentId, conversation: &ConversationId) {
    let rows = &mut cx.model.harness.started;
    let Some(row) = rows.get(&agent).filter(|row| row.conversation.as_ref() != Some(conversation)) else { return };
    let row = Started { conversation: Some(conversation.clone()), ..row.clone() };
    let harness = row.harness.clone();
    rows.insert(agent, row);
    let model = &*cx.model;
    let has_it = |row: &Started| row.harness == harness && row.conversation.as_ref() == Some(conversation) && row.may_run(model) == MayRun::Yes;
    let both: Vec<_> = model.harness.started.iter().filter(|(_, row)| has_it(row)).map(|(agent, _)| *agent).collect();
    for agent in both.iter().filter(|_| both.len() > 1) {
        // (without the conversation's name: whoever looks at one of the two hears of the other)
        let summary = Some(Words::new("What one of them does there, the other doesn't see. End one of the two."));
        let mut notice = Notice { harness: Some(harness.clone()), summary, ..Notice::new(NoticeKind::Agent, "Two agents are in one conversation") };
        activity::known(cx, *agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
        activity::ring(cx, notice);
    }
}
fn is_needed(model: &Model, agent: AgentId, row: &Started) -> bool {
    activity::is_there(model, agent) || row.may_run(model) != MayRun::No
}
/// An agent was forgotten, or a program is gone.
pub(super) fn sweeps(cx: &mut Cx<'_>) {
    let model = &*cx.model;
    let gone: Vec<_> = model.harness.started.iter().filter(|(agent, row)| !is_needed(model, **agent, row)).map(|(agent, _)| *agent).collect();
    gone.iter().for_each(|agent| drop(cx.model.harness.started.remove(agent)));
}
pub(super) fn check(model: &Model) {
    let Harnesses { started } = &model.harness;
    for (agent, row) in started.iter() {
        assert!(is_needed(model, *agent, row), "{agent} is forgotten and has ended, and what it was started with is still there");
    }
}

//! Who sees which agent, and what of it. **Every way out asks here:** the view, `agent.status` and `agent.list`, the events, when
//! they happen and when somebody asks for them again, and every place that names another agent.
//!
//! | Who looks | Which agents | What of them |
//! |---|---|---|
//! | the user, a script | all | all |
//! | an agent | those that it may ask about: `authority` decides, by `target` | all. But of what one of them started and it may not see, only that something runs. Also of what it started itself: beside that it hears once that this ended |
//! | a plugin | all | what it does and what it is called, and nothing of what is said in a conversation: no message, no result, no output |
//!
//! Its harness and its model can have named a folder in every text. So what somebody gets is put together first, and goes through
//! `See::all` whole: no field can be forgotten.

use deckhand_protocol::{
    activity::{ActivityState, Outcome as Ending},
    agent::{AgentRef, AgentRow, Confinement, NewsItem, TaskRow},
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller},
    command::{
        CommandName,
        agents::{AgentList, AgentListReply, AgentStatus, AgentStatusReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId, SessionId, TabId, is_on_another_machine},
    message::Happened,
    news::Is as HowFar,
    policy::Reach,
    table::Table,
    text::{HarnessId, Line},
};

use super::{
    Account, Activity, Known,
    fits::{begins_in, shortened},
    results, watch,
};
use crate::{
    engine::{Cx, Handle, Outcome, tokens::Given},
    limits::RESULT_BYTES_MAX,
    model::{Model, place::Place},
    policy,
    views::{See, may_look},
};

/// So much of what a task gave is in the view and in a list. `agent.status` has the rest.
const SHOWN_CHARS_MAX: usize = 2_000;

// ---- which

pub fn no_such_agent() -> Refusal {
    // (as `authority` says it of one that is hidden: nobody can tell the two apart)
    Refusal::new(ErrorCode::NotFound, "There is no such agent.")
}
pub(super) fn itself(who: &Caller) -> Option<AgentId> {
    if let Caller::Agent { agent, .. } = who { Some(*agent) } else { None }
}
/// The agent that is in this tab.
pub fn in_tab(model: &Model, tab: TabId) -> Option<AgentId> {
    model[Activity].agents.iter().find(|(_, row)| row.known.tab == Some(tab)).map(|(agent, _)| *agent)
}
/// Which agent somebody means.
pub fn find(see: &See<'_>, which: AgentRef) -> Result<AgentId, Refusal> {
    let its = &see.model[Activity];
    let found = match which {
        AgentRef::Agent(agent) => Some(agent),
        AgentRef::Tab(tab) => in_tab(see.model, tab),
        AgentRef::Parent => itself(see.who).and_then(|own| its.parent(own)),
        AgentRef::Atlas => its.agents.iter().map(|(agent, _)| *agent).find(|agent| is_atlas(its, *agent)),
    };
    found.filter(|agent| its.agents.get(agent).is_some()).ok_or_else(no_such_agent)
}
fn is_atlas(its: &Activity, agent: AgentId) -> bool {
    its.doing.get(&agent).is_some_and(|doing| doing.activity.role() == AgentRole::Atlas)
}
/// Whoever started it, as long as they have to do with each other. `None`: the user did, or whoever it was is gone for good, or has begun
/// another conversation. (That only their program is over changes nothing here, nor that this core can't read what is written of them.)
pub fn starter(model: &Model, agent: AgentId) -> Option<AgentId> {
    model[Activity].children.iter().find(|(_, all)| all.contains(&agent)).map(|(starter, _)| *starter)
}
/// The user has typed in its tab: it is theirs since then.
pub fn is_taken_over(model: &Model, agent: AgentId) -> bool {
    model[Activity].agents.get(&agent).is_some_and(|row| row.taken_over)
}
/// The model that it runs on, as its harness said it last: `provider/name`, if it said a provider.
pub fn runs_on(model: &Model, agent: AgentId) -> Option<Line> {
    model[Activity].doing.get(&agent)?.activity.model().cloned()
}
/// Its harness, and the account that it runs on, if somebody has said which.
pub fn harness_of(model: &Model, agent: AgentId) -> Option<(HarnessId, Option<Account>)> {
    let its = &model[Activity];
    Some((its.doing.get(&agent)?.activity.harness().clone(), its.agents.get(&agent)?.known.account.clone()))
}
/// Its harness, and the account that it runs with. `None` in there: the harness's own home.
pub fn signed_in(model: &Model, agent: AgentId) -> Option<(&HarnessId, Option<&Account>)> {
    let its = &model[Activity];
    Some((its.doing.get(&agent)?.activity.harness(), its.agents.get(&agent)?.known.account.as_ref()))
}
/// What a command is about that is about this agent, for whoever asks. **Every command that names one asks here.**
pub fn target(see: &See<'_>, agent: AgentId) -> Target {
    let its = &see.model[Activity];
    let Some((row, doing)) = its.agents.get(&agent).zip(its.doing.get(&agent)) else {
        return Target::new(Reach::AllLocal, Is::Agent { started: false, taken_over: true, muted: true, other_account: true, atlas: false });
    };
    let (started, other_account, atlas) = (is_started_by(see, agent), is_of_another_account(see, agent), is_atlas(its, agent));
    let is = Is::Agent { started, taken_over: row.taken_over, muted: row.muted, other_account, atlas };
    // Nothing gets lost with it: it does nothing, and nothing runs in it.
    let is_quiet = matches!(doing.is, ActivityState::Idle(_) | ActivityState::NotStarted(_) | ActivityState::Exited(_));
    let harmless = is_quiet && doing.activity.tasks().all(|task| task.ended.is_some());
    Target { harmless, ..Target::new(how_far(see, itself(see.who), agent), is) }
}
/// What `agent.resume` is about, for one that ended.
pub fn goes_on(see: &See<'_>, agent: AgentId, beside: bool) -> Target {
    let is = Is::NewAgent { beside, started: is_started_by(see, agent), other_account: is_of_another_account(see, agent) };
    Target::new(how_far(see, itself(see.who), agent), is)
}
fn is_started_by(see: &See<'_>, agent: AgentId) -> bool {
    itself(see.who).is_some_and(|own| see.model[Activity].parent(agent) == Some(own))
}
fn how_far(see: &See<'_>, own: Option<AgentId>, agent: AgentId) -> Reach {
    let Some(own) = own else { return Reach::AllLocal };
    let session = |agent| see.model[Activity].agents.get(&agent).and_then(|row| row.known.session);
    let is_with = |one: Option<SessionId>, other| one.is_some() && one == other;
    if own == agent || is_with(session(own), session(agent)) {
        return Reach::OwnSession;
    }
    policy::between(see.model, project_of(see.model, own), project_of(see.model, agent))
}
pub(super) fn project_of(model: &Model, agent: AgentId) -> Option<ProjectId> {
    policy::origin(model, &agent).and_then(|origin| origin.project)
}
/// Its harness, and the folder of its account unless it has the one that everybody has. By these two it is told whose it is.
pub fn account_of(model: &Model, agent: AgentId) -> Option<(&HarnessId, Option<&Place>)> {
    let its = &model[Activity];
    Some((its.doing.get(&agent)?.activity.harness(), its.agents.get(&agent)?.known.account.as_ref().map(|account| &account.folder)))
}
/// Of the caller's harness, on another account. Somebody of whom nobody knows the account sees none.
fn is_of_another_account(see: &See<'_>, agent: AgentId) -> bool {
    let Some(own) = itself(see.who) else { return false };
    match (account_of(see.model, own), account_of(see.model, agent)) {
        (Some((harness, account)), Some((other, its))) => harness == other && account != its,
        _ => true,
    }
}
/// Whether whoever looks is told that it is there. Atlas is shown only to those who may write to it. One that is gone nobody can
/// judge any more, so agents hear nothing of it. Of one that is on another machine, and of which nothing is known here, those hear who
/// may look there. (W4-G brings what that machine says of it.)
pub fn is_shown(see: &See<'_>, agent: AgentId) -> bool {
    if itself(see.who).is_none_or(|own| own == agent) {
        return true;
    }
    if is_on_another_machine(agent) && see.model[Activity].agents.get(&agent).is_none() {
        return may_look(see, Reach::PairedMachines);
    }
    let target = target(see, agent);
    let may = |command| !matches!(decide(see.who.asker(&Given(see.model)), command, &target), Verdict::Refuse(_));
    may(CommandName::AgentStatus) && (!is_atlas(&see.model[Activity], agent) || may(CommandName::AgentSend))
}

/// Atlas, and whoever looks isn't told that it is there.
pub(super) fn is_hidden_atlas(see: &See<'_>, agent: AgentId) -> bool {
    is_atlas(&see.model[Activity], agent) && !is_shown(see, agent)
}

/// This agent, as one who looks.
pub(super) fn as_reader(model: &Model, agent: AgentId) -> Option<Caller> {
    model[Activity].doing.get(&agent).map(|doing| Caller::Agent { agent, role: doing.activity.role() })
}
/// Whether an agent is shown this one that it started, or another. (It is asked each time: one that is on another account now can be
/// on the same one again.)
pub(super) fn is_shown_to(model: &Model, to: AgentId, agent: AgentId) -> bool {
    as_reader(model, to).is_some_and(|who| is_shown(&See { model, who: &who, client: None }, agent))
}
/// What another one does, as this agent may be told it.
pub(super) fn state_to(model: &Model, to: AgentId, mut state: ActivityState) -> ActivityState {
    as_reader(model, to).iter().for_each(|who| state_for(&See { model, who, client: None }, &mut state));
    state
}
/// Whether they may be told of a tab: an agent that is in it is known by it, too.
pub fn is_tab_shown(see: &See<'_>, tab: TabId) -> bool {
    in_tab(see.model, tab).is_none_or(|agent| is_shown(see, agent))
}

// ---- what of it

/// Whether they are told what is said in a conversation.
pub(super) fn is_told_all(see: &See<'_>) -> bool {
    !matches!(see.who, Caller::Plugin { .. })
}
pub fn agents(see: &See<'_>) -> Option<Table<AgentId, AgentRow>> {
    let shown = see.model[Activity].agents.iter().map(|(agent, _)| *agent).filter(|agent| is_shown(see, *agent));
    Some(Table(shown.filter_map(|agent| Some((agent, row(see, agent, false)?))).collect()))
}
/// `whole`: with all that its tasks gave.
fn row(see: &See<'_>, agent: AgentId, whole: bool) -> Option<AgentRow> {
    let its = &see.model[Activity];
    let (row, doing) = its.agents.get(&agent).zip(its.doing.get(&agent))?;
    let Known { tab, session, placement, account, folder, title, .. } = &row.known;
    let activity = &doing.activity;
    let folder = activity.folder().and_then(|folder| Place::new(folder.as_str()).ok()).or_else(|| folder.clone());
    let mut state = doing.is.clone();
    state_for(see, &mut state);
    Some(see.all(AgentRow {
        agent,
        run: row.run,
        harness: activity.harness().clone(),
        role: activity.role(),
        activity: state,
        placement: *placement,
        confinement: policy::origin(see.model, &agent).map_or(Confinement::NotKnown, |origin| origin.confinement),
        tab: *tab,
        session: *session,
        conversation: activity.conversation().cloned(),
        parent: its.parent(agent).filter(|parent| is_shown(see, *parent)),
        title: title.as_ref().map(|title| see.line(&title.text)),
        folder: folder.and_then(|folder| see.host(&folder)),
        model: activity.model().cloned(),
        thinking: activity.thinking().cloned(),
        account: account.as_ref().map(|account| account.name.clone()),
        muted: Some(row.muted),
        context: activity.context().cloned(),
        tasks: Some(works(see, agent, whole)),
        last_message: activity.last_words().filter(|_| is_told_all(see)).cloned(),
        stalled: row.stalled,
    }))
}
/// All that runs for it, and what ended last: what its harness started, and the agents that are to give it a result. `whole`: with all
/// that each gave, and with those, too, that ended so long ago that only a piece of news names them which it was given.
pub(super) fn works(see: &See<'_>, agent: AgentId, whole: bool) -> Vec<TaskRow> {
    let its = &see.model[Activity];
    let gave = |task: &TaskRow| {
        let all = its.gave(agent, task.task).filter(|_| is_told_all(see))?;
        Some(if whole { all.text() } else { shortened(all.as_str(), SHOWN_CHARS_MAX, "agent.status has all of it") })
    };
    let own = || its.doing.get(&agent).into_iter().flat_map(|doing| doing.activity.tasks());
    let named = its.news_of(agent).filter(|piece| whole && piece.is != HowFar::Waits).filter_map(|piece| if let NewsItem::Task(it) = &piece.news.news { Some(&it.task) } else { None });
    let older = named.filter(|named| own().all(|task| task.task != named.task));
    let own = older.chain(own()).map(|task| TaskRow { last_output: gave(task), ..task.clone() });
    let children = its.children(agent).filter_map(|child| its.as_task(child));
    own.chain(children).map(|task| task_for(see, task)).collect()
}
/// Of an agent that they may not see they are told that something runs.
fn task_for(see: &See<'_>, mut task: TaskRow) -> TaskRow {
    let is_hidden = task.agent.is_some_and(|agent| !is_shown(see, agent));
    if is_hidden {
        (task.title, task.agent) = (Line::cleaned("An agent"), None);
    }
    task.outcome.iter_mut().for_each(|outcome| outcome_for(see, outcome, is_hidden));
    task
}
fn state_for(see: &See<'_>, state: &mut ActivityState) {
    if let ActivityState::Exited(it) = state {
        outcome_for(see, &mut it.outcome, false);
    }
}
fn outcome_for(see: &See<'_>, outcome: &mut Ending, is_hidden: bool) {
    let is_told = !is_hidden && is_told_all(see);
    match outcome {
        Ending::Done(it) if !is_told => it.warnings.clear(),
        Ending::Failed(it) if !is_told => it.message = None,
        Ending::Stopped(it) => (it.by, it.why) = (it.by.take().filter(|by| see.knows(by)), it.why.take().filter(|_| is_told)),
        _ => {}
    }
}
/// An event, for one of those who hear of it.
pub fn event_for(see: &See<'_>, what: &mut Happened) {
    match what {
        Happened::AgentChanged(it) => [&mut it.from, &mut it.to].into_iter().for_each(|state| state_for(see, state)),
        Happened::TurnFinished(it) if !is_told_all(see) => it.message = None,
        Happened::PromptSubmitted(it) if !is_told_all(see) => it.title = None,
        Happened::NoticePosted(it) if !is_told_all(see) => it.summary = None,
        _ => {}
    }
}

impl Handle<Activity> for AgentStatus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        find(&cx.see(), self.agent).map(|agent| target(&cx.see(), agent))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStatusReply> {
        let see = cx.see();
        let agent = find(&see, self.agent)?;
        if self.tail.is_some_and(|tail| tail > 0) {
            return Err(Refusal::new(ErrorCode::Unsupported, "This Deckhand can't read the conversation of an agent yet. Ask without `tail`."));
        }
        let result_file = results::file_of(&see, agent);
        let more = if result_file.is_some() { "the file in `result_file` has all of it" } else { "there is no file with the rest" };
        let result = cx.model[Activity].results.get(&agent).filter(|_| is_told_all(&see)).map(|all| begins_in(all.as_str(), RESULT_BYTES_MAX, more));
        Ok(AgentStatusReply { agent: row(&see, agent, true).ok_or_else(no_such_agent)?, result: see.all(result), tail: None, result_file }.into())
    }
}
impl Handle<Activity> for AgentList {
    /// Of each agent it is asked besides whether the caller may see it. So without a project this is about nothing far.
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let own = itself(cx.caller).and_then(|own| project_of(cx.model, own));
        let is_near = self.project.is_none() || self.project == own;
        Ok(Target::new(if is_near { Reach::OwnSession } else { Reach::AllLocal }, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentListReply> {
        let see = cx.see();
        // (somebody who asks for the others isn't one of them)
        let is_asked_for = |agent: &AgentId| itself(see.who) != Some(*agent) && self.project.is_none_or(|project| project_of(see.model, *agent) == Some(project));
        let agents = see.model[Activity].agents.iter().map(|(agent, _)| *agent).filter(|agent| is_asked_for(agent) && is_shown(&see, *agent));
        let agents = agents.filter_map(|agent| row(&see, agent, false)).collect();
        let level = itself(see.who).and_then(|own| policy::rights_of(see.model, &own)).map(|rights| rights.level());
        Ok(AgentListReply { agents, watching: itself(see.who).map(|own| watch::watched_by(&see, own)), level }.into())
    }
}

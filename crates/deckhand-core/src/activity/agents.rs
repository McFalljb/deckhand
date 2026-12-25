//! One record for each agent: who it is, what it does, and for whom.
//!
//! **Stored is who it is, and what nobody would say again** (`Agent`): never what it does. That is `Doing`, and it begins anew
//! with each core, as `Unknown` until its integration has said how everything is, or its first hook came. The row is written
//! when a turn or a task begins or ends, and not for what happens in one.
//!
//! **Everything that is said of an agent goes through `hears`,** and all that follows from it follows there, once, after the whole
//! of it, in the same unit: its row, its tasks that ended, the events, what whoever started it is told.
//!
//! | What it started | For its starter it is | Its starter is told |
//! |---|---|---|
//! | one for a result (`New::answers`) | a task that runs, and keeps it from being idle | that it needs the user, at once; and how it ended |
//! | one in a tab, which goes on | nothing that holds it up | that it needs the user, at once; that it is done, once nothing runs in it any more; and that it ended |
//!
//! **A tab is not a conversation.** With another one in it, an agent has nothing to do any more with those that it started, nor with
//! whoever started it: neither hears of the other, and what it hadn't been told yet is dropped. A `/clear` does that too, also if
//! the harness keeps the conversation's id.

use std::time::Duration;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::{self, ActivityState, Failed, Kept, Lost, NeedsUser, NewIds, Outcome as Ending, Report, Reporter},
    agent::{AgentNews, AgentRef, AgentRow, Confinement, ContextUse, ConversationFact, Fact, NewsItem, TaskRow, WatchNews, Watched},
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller, Placement},
    command::{
        CommandName,
        agents::{AgentList, AgentListReply, AgentStatus, AgentStatusReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, ConversationId, ProjectId, SessionId, TabId, TaskId},
    message::{AgentChanged, Happened, PromptSubmitted, TurnFinished},
    number::Serial,
    policy::Reach,
    table::Table,
    text::{HarnessId, Line, Text, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Activity, News, news, tell};
use crate::{
    engine::{Cx, Handle, LinkId, Now, Outcome, links, tokens::Given},
    launch::{self, How, Owner},
    limits::{ENDED_AGENTS_KEPT_MAX, RESULT_WAIT},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy,
    views::See,
};

/// What whoever makes an agent knows of it.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub role: AgentRole,
    pub harness: HarnessId,
    /// The agent that started it.
    pub parent: Option<AgentId>,
    pub reporter: Reporter,
    /// It is started for a result, and ends with that: a subagent, a job's. One in a tab goes on.
    pub answers: bool,
    pub known: Known,
}
/// What can change of it while it is there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Known {
    pub tab: Option<TabId>,
    /// Of an agent without a tab: that of whoever started it.
    pub session: Option<SessionId>,
    pub placement: Placement,
    pub account: Option<Account>,
    pub folder: Option<Place>,
    pub title: Option<Title>,
}
/// Two accounts are the same if their folders are, whatever they are called.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: Line,
    pub folder: Place,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub text: Words,
    /// The user gave it. Then its harness is to call the conversation so, too.
    pub by_user: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Agent {
    kept: Kept,
    known: Known,
    /// Its program, from its start until it is over.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    child: Option<ChildKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    conversation: Option<ConversationId>,
    /// This program has said which conversation it is in. The first that it says is its own, and no change.
    #[serde(default)]
    talks: bool,
    #[serde(default)]
    muted: bool,
    /// The user has typed in its tab, though an agent opened that.
    #[serde(default)]
    taken_over: bool,
    /// It has nothing to do any more with whoever started it.
    #[serde(default)]
    apart: bool,
    /// It has been given something to do, and whoever started it hasn't heard yet that it is done.
    #[serde(default)]
    owes: bool,
    /// Its program is over, and its result can still be on its way.
    #[serde(default)]
    ending: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Doing {
    activity: activity::Activity,
    /// What it does is told as of then: only time changes some of it.
    at: Wall,
    /// Since when it does that.
    since: Wall,
    /// Over this one its integration has said how everything is.
    link: Option<LinkId>,
    pub(super) thinking: Option<Line>,
    pub(super) context: Option<ContextUse>,
    /// When its conversation was last spoken of, by the clock of the hooks.
    talked: u64,
    /// The last question of which whoever started it was told.
    asked: Option<AskId>,
    /// So long its result may still come.
    until: Option<Moment>,
}
/// What an agent was started for. It is large, and stands beside the row, which is written often.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub(super) struct Said(std::sync::Arc<str>);
impl From<String> for Said {
    fn from(text: String) -> Self {
        Self(text.into())
    }
}
impl From<Said> for String {
    fn from(result: Said) -> Self {
        (*result.0).into()
    }
}

/// So much of what a task gave is in the view and in a list. `agent.status` has the rest.
const SHOWN_CHARS_MAX: usize = 2_000;

impl Agent {
    /// The name that the user gave the conversation. One that came from the harness needn't go back there.
    pub(super) fn title_for_its_harness(&self) -> Option<Line> {
        self.known.title.as_ref().filter(|title| title.by_user).map(|title| line(&title.text))
    }
    fn new(kept: Kept, known: Known) -> Self {
        Self { kept, known, child: None, conversation: None, talks: false, muted: false, taken_over: false, apart: false, owes: false, ending: false }
    }
}
impl Doing {
    fn new(activity: activity::Activity, now: Now) -> Self {
        Self { activity, at: now.wall, since: now.wall, link: None, thinking: None, context: None, talked: 0, asked: None, until: None }
    }
    fn state(&self) -> ActivityState {
        self.activity.state(self.at)
    }
    /// Its program runs, or starts.
    fn runs(&self) -> bool {
        !matches!(self.state(), ActivityState::NotStarted(_) | ActivityState::Exited(_))
    }
    /// (A program that ended in the middle of one is in none.)
    fn is_in_turn(&self) -> bool {
        self.activity.in_turn() && self.runs()
    }
    #[cfg(test)]
    pub(super) fn holds_any(&self) -> bool {
        self.activity.held().next().is_some()
    }
    /// When only time changes what it does.
    fn changes_at(&self) -> Option<Wall> {
        self.activity.changes_at().filter(|at| *at > self.at)
    }
}
struct Ids<'a, 'b>(&'a mut Cx<'b>);
impl NewIds for Ids<'_, '_> {
    fn task(&mut self, _: &Line) -> TaskId {
        self.0.new_id()
    }
    fn ask(&mut self, _: &Line) -> AskId {
        self.0.new_id()
    }
}
fn both_clocks(now: Now) -> activity::Now {
    activity::Now { wall: now.wall, clock: Serial::new(now.mono.0).unwrap_or(Serial::MAX) }
}

impl Activity {
    fn change(&mut self, agent: AgentId, change: impl FnOnce(&mut Agent)) {
        let Some(mut row) = self.agents.get(&agent).cloned() else { return };
        change(&mut row);
        if self.agents.get(&agent) != Some(&row) {
            self.agents.insert(agent, row);
        }
    }
    pub(super) fn change_doing(&mut self, agent: AgentId, change: impl FnOnce(&mut Doing)) {
        if let Some(doing) = self.doing.change(&agent) {
            change(doing);
        }
    }
    /// Whoever started it, as long as they have to do with it.
    fn parent(&self, agent: AgentId) -> Option<AgentId> {
        let parent = self.doing.get(&agent)?.activity.parent()?;
        (!self.agents.get(&agent)?.apart && self.agents.get(&parent).is_some()).then_some(parent)
    }
    /// Those that it started and that have to do with it still.
    fn children(&self, agent: AgentId) -> Vec<AgentId> {
        self.agents.iter().map(|(child, _)| *child).filter(|child| self.parent(*child) == Some(agent)).collect()
    }
    fn answers(&self, agent: AgentId) -> bool {
        self.doing.get(&agent).is_some_and(|doing| doing.activity.answers())
    }
    /// While this one runs, its starter isn't idle.
    fn holds(&self, agent: AgentId) -> bool {
        self.answers(agent) && self.agents.get(&agent).is_some_and(|row| row.child.is_some() || row.ending)
    }
    fn title(&self, agent: AgentId) -> Words {
        let title = self.agents.get(&agent).and_then(|row| row.known.title.as_ref());
        title.map_or_else(|| Words::new(&agent.to_string()), |title| title.text.clone())
    }
}

// ---- the door, for the domains above

/// **Whoever makes an agent says so here,** in the unit that does: after `policy::begins` and before `launch::start`. It is
/// `NotStarted` until `began`. One that is there already keeps its conversation, and whose it is: its tab is there again after a
/// restart, or it is to go on.
pub fn comes(cx: &mut Cx<'_>, agent: AgentId, new: New) {
    let New { role, harness, parent, reporter, answers, known } = new;
    if cx.model.activity.doing.get(&agent).is_some_and(Doing::runs) {
        return cx.model.activity.change(agent, |row| row.known = known);
    }
    let doing = Doing::new(activity::Activity::new(agent, role, harness, parent, reporter, answers), cx.now());
    let anew = Agent::new(doing.activity.kept(), known);
    let row = match cx.model.activity.agents.get(&agent) {
        Some(before) => Agent { conversation: before.conversation.clone(), muted: before.muted, taken_over: before.taken_over, apart: before.apart, ..anew },
        None => anew,
    };
    cx.model.activity.agents.insert(agent, row);
    cx.model.activity.doing.insert(agent, doing);
}
/// This child is its program from now on: in the unit of `launch::start`. If it takes the place of one that runs, in the unit in
/// which `launch` says that the new one does.
pub fn began(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    let now = cx.now();
    let its = &mut cx.model.activity;
    let Some(before) = its.doing.get(&agent).map(|doing| doing.activity.clone()) else { return };
    if its.agents.get(&agent).is_some_and(|row| row.child == Some(child)) {
        return;
    }
    let activity = activity::Activity::new(agent, before.role(), before.harness().clone(), before.parent(), before.reporter(), before.answers());
    its.doing.insert(agent, Doing::new(activity, now));
    its.results.remove(&agent);
    its.change(agent, |row| (row.child, row.talks, row.owes, row.ending) = (Some(child), false, false, false));
    news::turn(cx, agent, false);
    // (what it started before, and what still runs for it, holds it up as before)
    let its = &cx.model.activity;
    let runs = its.children(agent).into_iter().filter(|child| its.holds(*child));
    let runs: Vec<_> = runs.map(|child| Report::ChildRuns { agent: child, title: line(&its.title(child)) }).collect();
    hears(cx, agent, [Report::Started].into_iter().chain(runs));
    let its = &cx.model.activity;
    if let Some(parent) = its.parent(agent).filter(|_| its.answers(agent)) {
        let title = line(&its.title(agent));
        hears(cx, parent, [Report::ChildRuns { agent, title }]);
    }
}
/// Somebody ends it. How that went, `launch` says.
pub fn stops(cx: &mut Cx<'_>, agent: AgentId, by: Caller) {
    hears(cx, agent, [Report::Stopping { by }]);
}
/// Its program was let go of (`launch::let_go`), so nobody will hear how it ended.
pub fn ended(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model.activity.agents.get(&agent).is_some_and(|row| row.child.is_some()) {
        is_over(cx, agent, Report::Ended { exit: None }, false);
    }
    // (nor will a result come that was on its way)
    settles(cx, agent);
}
/// It can never go on: its tab went. **Its record is kept here,** so nobody else calls `policy::forgotten` for it.
pub fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    ended(cx, agent);
    for child in cx.model.activity.children(agent) {
        let its = &cx.model.activity;
        if its.agents.get(&child).is_some_and(|row| row.known.tab.is_none() && row.child.is_none()) {
            forgotten(cx, child);
        } else {
            cx.model.activity.change(child, |row| row.apart = true);
        }
    }
    let its = &mut cx.model.activity;
    if its.agents.remove(&agent).is_some() {
        its.doing.remove(&agent);
        its.results.remove(&agent);
        news::forgotten(cx, agent);
        policy::forgotten(cx, &agent);
        cx.tell(News::Gone(agent));
    }
}
/// The user is asked something for it: its `ask_user`, or whether one of its commands may be done.
pub fn asked(cx: &mut Cx<'_>, agent: AgentId, what: NeedsUser) {
    hears(cx, agent, [Report::Asked(what)]);
}
/// They aren't any more: they answered, or it was taken back.
pub fn answered(cx: &mut Cx<'_>, agent: AgentId, ask: AskId) {
    hears(cx, agent, [Report::AskEnded(ask)]);
}
/// Deckhand gave it a prompt that begins a turn.
pub fn prompted(cx: &mut Cx<'_>, agent: AgentId) {
    hears(cx, agent, [Report::Prompted]);
}
/// It has to do without something, like a tool that isn't there.
pub fn warned(cx: &mut Cx<'_>, agent: AgentId, of: Line) {
    hears(cx, agent, [Report::Warned(of)]);
}
/// It is somewhere else now, or is called otherwise.
pub fn known(cx: &mut Cx<'_>, agent: AgentId, change: impl FnOnce(&mut Known)) {
    cx.model.activity.change(agent, |row| change(&mut row.known));
}
pub fn mute(cx: &mut Cx<'_>, agent: AgentId, muted: bool) {
    cx.model.activity.change(agent, |row| row.muted = muted);
}
/// The user has typed in its tab. Whoever started it still hears of it, and can't close it any more.
pub fn taken_over(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.change(agent, |row| row.taken_over = true);
}
/// What it does, and since when. **That is a fact with a time:** whoever goes by it asks again right before they act.
pub fn does(model: &Model, agent: AgentId) -> Option<(ActivityState, Wall)> {
    model.activity.doing.get(&agent).map(|doing| (doing.state(), doing.since))
}

// ---- what is said of it

/// All of `reports`, and then what follows from them.
pub(super) fn hears(cx: &mut Cx<'_>, agent: AgentId, reports: impl IntoIterator<Item = Report>) {
    let its = &cx.model.activity;
    let Some(mut doing) = its.doing.get(&agent).cloned() else { return };
    let (from, ran) = (doing.state(), doing.is_in_turn());
    // (of those it hears as agents, and not as tasks)
    let children: Vec<_> = its.children(agent).into_iter().filter_map(|child| doing.activity.child(child)).collect();
    let (mut ended, mut happened, mut was_given, mut is_repeat) = (vec![], vec![], false, false);
    let now = cx.now();
    for report in reports {
        let (in_turn, turn_at) = (doing.activity.in_turn(), doing.activity.turn_at());
        was_given |= matches!(report, Report::Prompted);
        let turn = if let Report::Saw { fact: fact @ (Fact::TurnBegan(_) | Fact::TurnEnded(_)), .. } = &report { Some(fact.clone()) } else { None };
        // (what contradicts what is known changes nothing, and says nothing to anybody)
        ended.extend(doing.activity.report(both_clocks(now), report, &mut Ids(cx)).unwrap_or_default());
        // A turn can begin and end in one message. And if that comes twice, it is of the same moment, and no other turn.
        let (begins, is_new) = (!in_turn && doing.activity.in_turn(), doing.activity.turn_at() > turn_at);
        was_given |= begins && is_new;
        is_repeat |= begins && !is_new;
        match turn {
            Some(Fact::TurnBegan(began)) if began.prompt.is_some() && is_new => happened.push(None),
            Some(Fact::TurnEnded(end)) => {
                let is_last = is_new || in_turn && !doing.activity.in_turn();
                let its = &mut cx.model.activity;
                if let Some(result) = end.result.filter(|_| doing.activity.has_result() && (is_last || its.results.get(&agent).is_none())) {
                    its.results.insert(agent, result.into_string().into());
                }
                if in_turn && !doing.activity.in_turn() && !is_repeat {
                    happened.push(Some((end.how, end.message)));
                }
            }
            _ => {}
        }
    }
    doing.at = now.wall;
    let (to, runs, kept) = (doing.state(), doing.is_in_turn(), doing.activity.kept());
    if from != to {
        doing.since = now.wall;
    }
    let harness = doing.activity.harness().clone();
    let its = &mut cx.model.activity;
    its.doing.insert(agent, doing);
    let for_somebody = its.parent(agent).is_some();
    its.change(agent, |row| {
        row.kept = kept;
        row.owes |= for_somebody && was_given;
    });
    if runs != ran {
        news::turn(cx, agent, runs);
    }
    for task in ended.into_iter().filter(|task| !children.contains(&task.task)) {
        tell(cx, agent, NewsItem::Task(deckhand_protocol::agent::TaskNews { task }));
    }
    let Known { tab, session, title, .. } = &cx.model.activity.agents.get(&agent).expect("it has both").known;
    let (tab, session, title) = (*tab, *session, title.as_ref().map(|title| line(&title.text)));
    for what in happened {
        cx.happened(match what {
            None => Happened::PromptSubmitted(PromptSubmitted { agent, harness: harness.clone(), tab, session, title: title.clone() }),
            Some((how, message)) => Happened::TurnFinished(TurnFinished { agent, harness: harness.clone(), how, tab, session, message }),
        });
    }
    if from != to {
        cx.happened(Happened::AgentChanged(AgentChanged { agent, harness, from: from.clone(), to: to.clone(), tab, session }));
    }
    if from != to || was_given {
        tells_home(cx, agent, &from, &to);
    }
    if from != to {
        cx.tell(News::Changed { agent, from, to });
    }
    let its = &cx.model.activity;
    if its.agents.get(&agent).is_some_and(|row| row.ending) && its.doing.get(&agent).is_some_and(|doing| doing.activity.has_result()) {
        settles(cx, agent);
    }
}
/// Whoever started it hears what they have to know, while it runs.
fn tells_home(cx: &mut Cx<'_>, agent: AgentId, from: &ActivityState, to: &ActivityState) {
    let its = &mut cx.model.activity;
    let Some(parent) = its.parent(agent) else { return };
    let owes = its.agents.get(&agent).is_some_and(|row| row.owes);
    let is_news = match to {
        ActivityState::NeedsUser(it) => {
            let told = its.doing.change(&agent).expect("it was just there").asked.replace(it.ask);
            told != Some(it.ask)
        }
        ActivityState::Parked(_) => owes && !matches!(from, ActivityState::Parked(_)),
        // (one that is to give a result hasn't given it yet)
        ActivityState::Idle(_) if owes && !its.answers(agent) => {
            its.change(agent, |row| row.owes = false);
            true
        }
        // The end is told by `settles`. The others come to one of these in the end.
        _ => false,
    };
    if is_news {
        tells_of(cx, parent, agent);
    }
}
fn tells_of(cx: &mut Cx<'_>, parent: AgentId, agent: AgentId) {
    let its = &cx.model.activity;
    let Some(doing) = its.doing.get(&agent) else { return };
    let (title, result) = (line(&its.title(agent)), its.result(agent));
    let news = AgentNews { agent, title, activity: doing.state(), result };
    tell(cx, parent, NewsItem::Agent(news));
}
/// Its program is over. `may_give`: whether a result can still be on its way.
fn is_over(cx: &mut Cx<'_>, agent: AgentId, report: Report, may_give: bool) {
    let until = cx.now().mono.after(RESULT_WAIT);
    let its = &mut cx.model.activity;
    let Some(doing) = its.doing.get(&agent) else { return };
    let waits = may_give && doing.activity.answers() && !doing.activity.has_result();
    its.change(agent, |row| (row.child, row.ending) = (None, true));
    if waits {
        its.change_doing(agent, |doing| doing.until = Some(until));
    }
    hears(cx, agent, [report]);
    if !waits {
        settles(cx, agent);
    }
}
/// Nothing more comes of it. Now whoever started it hears how it ended.
fn settles(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &mut cx.model.activity;
    if !its.agents.get(&agent).is_some_and(|row| row.ending) {
        return;
    }
    its.change(agent, |row| (row.ending, row.owes) = (false, false));
    its.change_doing(agent, |doing| (doing.link, doing.until) = (None, None));
    let Some(parent) = its.parent(agent) else { return };
    let Some(ActivityState::Exited(it)) = its.doing.get(&agent).map(Doing::state) else { return };
    if its.answers(agent) {
        hears(cx, parent, [Report::ChildEnded { agent, outcome: it.outcome }]);
    }
    tells_of(cx, parent, agent);
    let its = &cx.model.activity;
    let is_old = |child: &AgentId| its.agents.get(child).is_some_and(|row| row.known.tab.is_none() && row.child.is_none() && !row.ending);
    let old: Vec<_> = its.children(parent).into_iter().filter(is_old).collect();
    let too_many = old.len().saturating_sub(ENDED_AGENTS_KEPT_MAX);
    old.into_iter().take(too_many).for_each(|child| forgotten(cx, child));
}

/// Its integration has said over this link how everything is. What comes over another one meanwhile doesn't change that.
pub(super) fn is_linked(cx: &mut Cx<'_>, agent: AgentId) {
    let link = cx.link();
    cx.model.activity.change_doing(agent, |doing| {
        if doing.activity.reporter() == Reporter::Link {
            doing.link = link;
        }
    });
}
/// Which conversation runs in it now. `at`: when that was seen, by the clock of the hooks.
pub(super) fn talks(cx: &mut Cx<'_>, agent: AgentId, it: &ConversationFact, at: u64) {
    let its = &mut cx.model.activity;
    let is_late = its.doing.get(&agent).is_none_or(|doing| at < doing.talked);
    let Some(row) = its.agents.get(&agent).filter(|_| !is_late) else { return };
    let is_same = row.conversation.as_ref() == Some(&it.conversation);
    // (said with `resumed` by a program that has spoken of one before, it is another stretch, whatever its id)
    let is_another = row.conversation.is_some() && !is_same || row.talks && it.resumed.is_some();
    let folder = it.folder.as_ref().and_then(|folder| Place::new(folder.as_str()).ok());
    its.change_doing(agent, |doing| doing.talked = at);
    its.change(agent, |row| {
        (row.conversation, row.talks) = (Some(it.conversation.clone()), true);
        row.known.folder = folder.or(row.known.folder.take());
    });
    if is_another {
        goes_apart(cx, agent);
    }
}
fn goes_apart(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model.activity;
    if let Some(parent) = its.parent(agent) {
        // (it can't be followed any more)
        let title = line(&its.title(agent));
        is_apart(cx, parent, agent);
        tell(cx, parent, NewsItem::Watch(WatchNews { what: Watched::Agent(agent), title, happened: None, result: None }));
    }
    for child in cx.model.activity.children(agent) {
        is_apart(cx, agent, child);
    }
    news::dropped(cx, agent);
    cx.tell(News::Apart(agent));
}
fn is_apart(cx: &mut Cx<'_>, parent: AgentId, child: AgentId) {
    if cx.model.activity.holds(child) {
        hears(cx, parent, [Report::ChildEnded { agent: child, outcome: Ending::Lost(Lost {}) }]);
    }
    cx.model.activity.change(child, |row| (row.apart, row.owes) = (true, false));
}
pub(super) fn start(cx: &mut Cx<'_>) {
    let now = cx.now();
    let its = &mut cx.model.activity;
    for (agent, row) in its.agents.iter().map(|(agent, row)| (*agent, row.clone())).collect::<Vec<_>>() {
        let doing = Doing::new(activity::Activity::again(row.kept, both_clocks(now)), now);
        // (the clock can have begun anew with the machine)
        its.change(agent, |row| row.kept = doing.activity.kept());
        its.doing.insert(agent, doing);
    }
    for (agent, child, ending) in cx.model.activity.agents.iter().map(|(agent, row)| (*agent, row.child, row.ending)).collect::<Vec<_>>() {
        if ending {
            cx.model.activity.change_doing(agent, |doing| doing.until = Some(now.mono.after(RESULT_WAIT)));
        }
        // (without a record of it nobody can say anything, and nothing is claimed)
        let start = child.and_then(|child| cx.model.launch.get(child)).map(|start| (start.how, start.owner.clone()));
        if let Some((How::Over(exit), owner)) = start {
            is_over(cx, agent, Report::Ended { exit }, is_read_above(&owner));
        }
    }
}
/// It has no terminal. So a domain above reads what it prints, and can still be at it when its program ends. From one in a
/// terminal nothing comes any more: its token ends with it, and its links with that. (So an integration waits for the answer to
/// a report with a result before it lets its program end.)
fn is_read_above(owner: &Owner) -> bool {
    !matches!(owner, Owner::Tab(_))
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let its = &cx.model.activity;
    let whose = |child: &ChildKey| its.agents.iter().find(|(_, row)| row.child == Some(*child)).map(|(agent, _)| *agent);
    match news {
        model::News::Links(links::News::Went(link)) => {
            let gone: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.link == Some(*link)).map(|(agent, _)| *agent).collect();
            for agent in gone {
                cx.model.activity.change_doing(agent, |doing| doing.link = None);
                hears(cx, agent, [Report::LinkLost]);
            }
        }
        model::News::Launches(launch::News::Over { child, owner, exit }) => {
            if let Some(agent) = whose(child) {
                is_over(cx, agent, Report::Ended { exit: *exit }, is_read_above(owner));
            }
        }
        model::News::Launches(launch::News::Failed { child, why, .. }) => {
            if let Some(agent) = whose(child) {
                is_over(cx, agent, Report::NeverRan(Failed { code: why.code(), message: Some(Line::cleaned(why.message())) }), false);
            }
        }
        _ => {}
    }
}
pub(super) fn next(its: &Activity, now: Now) -> Option<Moment> {
    let from_now = |at: Wall| now.mono.after(Duration::from_millis(at.ms().saturating_sub(now.wall.ms()).max(0).unsigned_abs()));
    its.doing.iter().flat_map(|(_, doing)| [doing.changes_at().map(from_now), doing.until]).flatten().min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let its = &cx.model.activity;
    let changed: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.changes_at().is_some_and(|at| at <= now.wall)).map(|(agent, _)| *agent).collect();
    let late: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.until.is_some_and(|until| until <= now.mono)).map(|(agent, _)| *agent).collect();
    changed.into_iter().for_each(|agent| hears(cx, agent, []));
    late.into_iter().for_each(|agent| settles(cx, agent));
}
pub(super) fn check(model: &Model) {
    let its = &model.activity;
    assert!(its.agents.iter().map(|(agent, _)| agent).eq(its.doing.iter().map(|(agent, _)| agent)), "an agent has only one half of its record");
    assert!(its.results.iter().all(|(agent, _)| its.agents.get(agent).is_some()), "there is a result of nobody");
    let mut tabs = std::collections::BTreeSet::new();
    for (agent, row) in its.agents.iter() {
        let doing = its.doing.get(agent).expect("just seen");
        assert_eq!(doing.activity.check(), Ok(()), "{agent}");
        assert_eq!(row.kept, doing.activity.kept(), "the row of {agent} is old");
        let is_quiet = matches!(doing.state(), ActivityState::Idle(_) | ActivityState::Exited(_));
        assert!(!is_quiet || doing.activity.held().next().is_none(), "{agent} is {:?}, and has work that will wake it", doing.state());
        assert_eq!(row.child.is_some(), doing.runs(), "{agent} is {:?}, and its program is {:?}", doing.state(), row.child);
        assert!(row.known.tab.is_none_or(|tab| tabs.insert(tab)), "two agents are in one tab");
        if let Some(parent) = its.parent(*agent).and_then(|parent| its.doing.get(&parent)).filter(|parent| parent.runs()) {
            assert_eq!(parent.activity.child(*agent).is_some(), its.holds(*agent), "{agent} and whoever started it say different things");
        }
    }
    for (agent, doing) in its.doing.iter() {
        let theirs = |child: &AgentId| its.parent(*child) != Some(*agent) && doing.activity.child(*child).is_some();
        assert!(!its.agents.iter().any(|(child, _)| theirs(child)), "{agent} is held up by one that isn't its own");
    }
}

// ---- who may see it, and how

fn line(words: &Words) -> Line {
    Line::cleaned(words.told())
}
fn no_such_agent() -> Refusal {
    // (as `authority` says it of one that is hidden: nobody can tell the two apart)
    Refusal::new(ErrorCode::NotFound, "There is no such agent.")
}
fn itself(who: &Caller) -> Option<AgentId> {
    if let Caller::Agent { agent, .. } = who { Some(*agent) } else { None }
}
/// Which agent somebody means.
pub fn find(see: &See<'_>, which: AgentRef) -> Result<AgentId, Refusal> {
    let its = &see.model.activity;
    let one = |found: &dyn Fn(&AgentId, &Agent) -> bool| its.agents.iter().find(|(agent, row)| found(agent, row)).map(|(agent, _)| *agent);
    let found = match which {
        AgentRef::Agent(agent) => one(&|other, _| *other == agent),
        AgentRef::Tab(tab) => one(&|_, row| row.known.tab == Some(tab)),
        AgentRef::Parent => itself(see.who).and_then(|own| its.parent(own)),
        AgentRef::Atlas => one(&|agent, _| is_atlas(its, *agent)),
    };
    found.ok_or_else(no_such_agent)
}
fn is_atlas(its: &Activity, agent: AgentId) -> bool {
    its.doing.get(&agent).is_some_and(|doing| doing.activity.role() == AgentRole::Atlas)
}
/// What a command is about that is about this agent, for whoever asks. **Every command that names one asks here.**
pub fn target(see: &See<'_>, agent: AgentId) -> Target {
    let its = &see.model.activity;
    let Some((row, doing)) = its.agents.get(&agent).zip(its.doing.get(&agent)) else {
        return Target::new(Reach::AllLocal, Is::Agent { started: false, taken_over: true, muted: true, other_account: true, atlas: false });
    };
    let (started, other_account, atlas) = (is_started_by(see, agent), is_of_another_account(see, agent), is_atlas(its, agent));
    let is = Is::Agent { started, taken_over: row.taken_over, muted: row.muted, other_account, atlas };
    // Nothing gets lost with it: it does nothing, and nothing runs in it.
    let is_quiet = matches!(doing.state(), ActivityState::Idle(_) | ActivityState::NotStarted(_) | ActivityState::Exited(_));
    let harmless = is_quiet && doing.activity.tasks().all(|task| task.ended.is_some());
    Target { harmless, ..Target::new(how_far(see, itself(see.who), agent), is) }
}
/// What `agent.resume` is about, for one that ended.
pub fn goes_on(see: &See<'_>, agent: AgentId, beside: bool) -> Target {
    let is = Is::NewAgent { beside, started: is_started_by(see, agent), other_account: is_of_another_account(see, agent) };
    Target::new(how_far(see, itself(see.who), agent), is)
}
fn is_started_by(see: &See<'_>, agent: AgentId) -> bool {
    itself(see.who).is_some_and(|own| see.model.activity.parent(agent) == Some(own))
}
fn how_far(see: &See<'_>, own: Option<AgentId>, agent: AgentId) -> Reach {
    let Some(own) = own else { return Reach::AllLocal };
    let session = |agent| see.model.activity.agents.get(&agent).and_then(|row| row.known.session);
    let is_with = |one: Option<SessionId>, other| one.is_some() && one == other;
    let (here, there) = (project_of(see.model, own), project_of(see.model, agent));
    if own == agent || is_with(session(own), session(agent)) {
        Reach::OwnSession
    } else if here.is_some() && here == there {
        Reach::SameProject
    } else {
        // (which projects are linked, `memory` will say: until then they count as strangers)
        Reach::AllLocal
    }
}
pub(super) fn project_of(model: &Model, agent: AgentId) -> Option<ProjectId> {
    policy::origin(model, &agent).and_then(|origin| origin.project)
}
/// Of the caller's harness, on another account. Somebody of whom nobody knows the account sees none.
fn is_of_another_account(see: &See<'_>, agent: AgentId) -> bool {
    let its = &see.model.activity;
    let of = |agent| Some((its.doing.get(&agent)?.activity.harness(), its.agents.get(&agent)?.known.account.as_ref().map(|account| &account.folder)));
    let Some(own) = itself(see.who) else { return false };
    match (of(own), of(agent)) {
        (Some((harness, account)), Some((other, its))) => harness == other && account != its,
        _ => true,
    }
}
/// Whether whoever looks is told that it is there. Atlas is shown only to those who may write to it.
fn is_shown(see: &See<'_>, agent: AgentId) -> bool {
    if itself(see.who).is_none() {
        return true;
    }
    let target = target(see, agent);
    let may = |command| !matches!(decide(see.who.asker(&Given(see.model)), command, &target), Verdict::Refuse(_));
    may(CommandName::AgentStatus) && (!is_atlas(&see.model.activity, agent) || itself(see.who) == Some(agent) || may(CommandName::AgentSend))
}

pub fn agents(see: &See<'_>) -> Option<Table<AgentId, AgentRow>> {
    let shown = see.model.activity.agents.iter().map(|(agent, _)| *agent).filter(|agent| is_shown(see, *agent));
    Some(Table(shown.filter_map(|agent| Some((agent, row(see, agent, false)?))).collect()))
}
/// `whole`: with all that its tasks gave.
fn row(see: &See<'_>, agent: AgentId, whole: bool) -> Option<AgentRow> {
    let its = &see.model.activity;
    let (row, doing) = its.agents.get(&agent).zip(its.doing.get(&agent))?;
    let Known { tab, session, placement, account, folder, title } = &row.known;
    let activity = &doing.activity;
    let tasks: Vec<_> = activity.tasks().map(|task| for_reader(see, task, whole)).collect();
    Some(AgentRow {
        agent,
        harness: activity.harness().clone(),
        role: activity.role(),
        activity: match doing.state() {
            ActivityState::Exited(mut it) => {
                clean(see, &mut it.outcome);
                ActivityState::Exited(it)
            }
            state => state,
        },
        placement: *placement,
        confinement: policy::origin(see.model, &agent).map_or(Confinement::NotKnown, |origin| origin.confinement),
        tab: *tab,
        session: *session,
        conversation: row.conversation.clone(),
        parent: its.parent(agent),
        title: title.as_ref().map(|title| see.line(&title.text)),
        folder: folder.as_ref().and_then(|folder| see.host(folder)),
        model: activity.model().cloned(),
        thinking: doing.thinking.clone(),
        account: account.as_ref().map(|account| account.name.clone()),
        muted: Some(row.muted),
        context: doing.context.clone(),
        tasks: Some(tasks),
        last_message: activity.last_words().map(|words| see.line(&Words::new(words.as_str()))),
    })
}
/// What its agent and its harness said of it can name a folder.
fn for_reader(see: &See<'_>, task: &TaskRow, whole: bool) -> TaskRow {
    let mut task = task.clone();
    if !whole && let Some(output) = &task.last_output {
        task.last_output = Some(shortened(output, SHOWN_CHARS_MAX, "agent.status has all of it"));
    }
    if see.is_elsewhere() {
        task.title = see.line(&Words::new(task.title.as_str()));
        task.last_output = task.last_output.map(|output| text(see.words(&Words::new(output.as_str()))));
        task.outcome.iter_mut().for_each(|outcome| clean(see, outcome));
    }
    task
}
fn clean(see: &See<'_>, outcome: &mut Ending) {
    let clean = |line: &mut Line| *line = see.line(&Words::new(line.as_str()));
    match outcome {
        _ if !see.is_elsewhere() => {}
        Ending::Done(it) => it.warnings.iter_mut().for_each(clean),
        Ending::Failed(it) => it.message.iter_mut().for_each(clean),
        Ending::Stopped(_) | Ending::Lost(_) => {}
    }
}
fn text(text: String) -> Text {
    Text::new(text).expect("it isn't longer than what it was made of")
}
/// Its beginning, and that there is more.
pub(super) fn shortened(all: &Text, most: usize, more: &str) -> Text {
    match all.as_str().char_indices().nth(most) {
        None => all.clone(),
        Some((at, _)) => text(format!("{}…\n(This is only the beginning: {more}.)", &all.as_str()[..at])),
    }
}

impl Activity {
    fn result(&self, agent: AgentId) -> Option<Text> {
        self.results.get(&agent).map(|result| text(result.clone().into()))
    }
}

impl Handle for AgentStatus {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        find(&cx.see(), self.agent).map(|agent| target(&cx.see(), agent))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentStatusReply> {
        let see = cx.see();
        let agent = find(&see, self.agent)?;
        if self.tail.is_some_and(|tail| tail > 0) {
            return Err(Refusal::new(ErrorCode::Unsupported, "This Deckhand can't read the conversation of an agent yet. Ask without `tail`."));
        }
        let result = cx.model.activity.result(agent).map(|result| if see.is_elsewhere() { text(see.words(&Words::new(result.as_str()))) } else { result });
        Ok(AgentStatusReply { agent: row(&see, agent, true).ok_or_else(no_such_agent)?, result, tail: None }.into())
    }
}
impl Handle for AgentList {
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
        let agents = see.model.activity.agents.iter().map(|(agent, _)| *agent).filter(|agent| is_asked_for(agent) && is_shown(&see, *agent));
        Ok(AgentListReply { agents: agents.filter_map(|agent| row(&see, agent, false)).collect(), watching: None }.into())
    }
}

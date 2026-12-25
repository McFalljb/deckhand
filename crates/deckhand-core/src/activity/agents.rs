//! One record for each agent: who it is, what it does, and for whom.
//!
//! **Stored is who it is, and what nobody would say again** (`Agent`): never what it does. That is `Doing`, and it begins anew
//! with each core, as `Unknown` until its integration has said how everything is, or its first hook came. The row is written
//! when a turn or a task begins or ends, and not for what happens in one.
//!
//! **What comes before what, `Activity` in the protocol crate decides, and nobody here:** which turn is new, what is late, which
//! conversation runs. Everything that is said of an agent goes through `hears`, and what came of it (`Came`) follows there, once,
//! after the whole of it, in the same unit: its row, its tasks that ended, the events, what whoever started it is told.
//!
//! **A word is of one run of its program,** and names that (`saw`). When a program is over, what it printed last can still be
//! read. Until that is done nobody is told that it is over, neither here nor in an event, and what somebody else's program says
//! counts for nothing.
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
    activity::{self, ActivityState, Came, Exit, Failed, Kept, Lost, NeedsUser, NewIds, Odd, Outcome as Ending, Report, Reporter},
    agent::{AgentNews, NewsItem, TaskNews, WatchNews, Watched, WatchedFor},
    caller::{AgentRole, Caller, Placement},
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, SessionId, TabId, TaskId},
    message::{AgentChanged, Happened, PromptSubmitted, TurnFinished},
    number::Serial,
    text::{HarnessId, Line, Text, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Activity, News, news, shown, tell};
use crate::{
    engine::{Cx, LinkId, Now, links},
    launch::{self, Owner},
    limits::{ENDED_AGENTS_KEPT_MAX, RESULT_WAIT},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy,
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
    pub(super) known: Known,
    /// From its start until nothing more comes of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<Program>,
    #[serde(default)]
    pub(super) muted: bool,
    /// The user has typed in its tab, though an agent opened that.
    #[serde(default)]
    pub(super) taken_over: bool,
    /// It has nothing to do any more with whoever started it.
    #[serde(default)]
    apart: bool,
    /// It has been given something to do, and whoever started it hasn't heard yet that it is done.
    #[serde(default)]
    owes: bool,
    /// Of those that its starter has started it was so many to end.
    #[serde(default)]
    ended: u64,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Program {
    Runs(ChildKey),
    /// It is over, and somebody still reads what it printed last. So nobody has been told yet, nor how it ended.
    Over(ChildKey, Option<Exit>),
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Doing {
    /// In what it says are texts of its harness and its model: whoever gives them to somebody does it with `shown`.
    pub(super) activity: activity::Activity,
    /// What it does is told as of then: only time changes some of it.
    at: Wall,
    /// Since when it does that.
    since: Wall,
    /// Over this one its integration has said last how everything is.
    link: Option<LinkId>,
    /// The last question of which whoever started it was told.
    asked: Option<AskId>,
    /// All that its program printed was read, though it isn't over yet.
    was_read: bool,
    /// So long somebody may still read what it printed.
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

impl Agent {
    /// The name that the user gave the conversation. One that came from the harness needn't go back there.
    pub(super) fn title_for_its_harness(&self) -> Option<Line> {
        self.known.title.as_ref().filter(|title| title.by_user).map(|title| line(&title.text))
    }
    /// The program whose words are its own now.
    pub(super) fn child(&self) -> Option<ChildKey> {
        self.program.map(|(Program::Runs(child) | Program::Over(child, _))| child)
    }
}
impl Doing {
    fn new(activity: activity::Activity, now: Now) -> Self {
        Self { activity, at: now.wall, since: now.wall, link: None, asked: None, was_read: false, until: None }
    }
    pub(super) fn state(&self) -> ActivityState {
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
    /// The agents that run for it, as its tasks.
    fn children(&self) -> impl Iterator<Item = AgentId> {
        self.activity.tasks_and_agents().filter(|(task, _)| task.ended.is_none()).filter_map(|(_, agent)| agent)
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
    fn change_doing(&mut self, agent: AgentId, change: impl FnOnce(&mut Doing)) {
        if let Some(doing) = self.doing.change(&agent) {
            change(doing);
        }
    }
    fn runs(&self, agent: AgentId) -> bool {
        self.doing.get(&agent).is_some_and(Doing::runs)
    }
    fn program(&self, agent: AgentId) -> Option<Program> {
        self.agents.get(&agent)?.program
    }
    /// Whoever started it, as long as they have to do with it.
    pub(super) fn parent(&self, agent: AgentId) -> Option<AgentId> {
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
    /// As long as this one runs, its starter isn't idle.
    fn holds(&self, agent: AgentId) -> bool {
        self.answers(agent) && self.program(agent).is_some()
    }
    /// It ended, and has no tab in which it could go on by itself.
    fn is_only_kept(&self, agent: AgentId) -> bool {
        let row = self.agents.get(&agent).zip(self.doing.get(&agent));
        row.is_some_and(|(row, doing)| row.known.tab.is_none() && matches!(doing.state(), ActivityState::Exited(_)))
    }
    fn title(&self, agent: AgentId) -> Line {
        let title = self.agents.get(&agent).and_then(|row| row.known.title.as_ref());
        title.map_or_else(|| Line::cleaned(&agent.to_string()), |title| line(&title.text))
    }
    pub(super) fn result(&self, agent: AgentId) -> Option<Text> {
        self.results.get(&agent).map(|result| Text::new(String::from(result.clone())).expect("it was one"))
    }
}
fn line(words: &Words) -> Line {
    Line::cleaned(words.told())
}

// ---- the door, for the domains above

/// **Whoever makes an agent says so here,** in the unit that does: after `policy::begins` and before `launch::start`. It is
/// `NotStarted` until `began`. This is for a new one: `again` is for one that goes on.
pub fn comes(cx: &mut Cx<'_>, agent: AgentId, new: New) {
    let New { role, harness, parent, reporter, answers, known } = new;
    let doing = Doing::new(activity::Activity::new(agent, role, harness, parent, reporter, answers), cx.now());
    let its = &mut cx.model.activity;
    assert!(its.agents.get(&agent).is_none(), "{agent} is there already, and stays who it is");
    let row = Agent { kept: doing.activity.kept(), known, program: None, muted: false, taken_over: false, apart: false, owes: false, ended: 0 };
    its.agents.insert(agent, row);
    its.doing.insert(agent, doing);
}
/// It is to go on: somebody resumes it, or its tab is there again with a new core. **It stays who it is,** with its conversation and
/// whoever started it. If it had ended, it is `NotStarted` until `began`, and nothing of its last run counts any more.
pub fn again(cx: &mut Cx<'_>, agent: AgentId, known: Known) {
    reads_no_more(cx, agent);
    self::known(cx, agent, |its| *its = known);
    if !cx.model.activity.runs(agent) {
        hears(cx, agent, [Report::GoesOn]);
    }
}
/// This child is its program from now on: in the unit of `launch::start`. If it takes the place of one that runs, in the unit in
/// which `launch` says that the new one does, and that lets go of the other one, too.
pub fn began(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    if cx.model.activity.agents.get(&agent).is_none_or(|row| row.child() == Some(child)) {
        return;
    }
    reads_no_more(cx, agent);
    let its = &mut cx.model.activity;
    its.change(agent, |row| (row.program, row.owes) = (Some(Program::Runs(child)), false));
    its.change_doing(agent, |doing| (doing.link, doing.asked, doing.was_read) = (None, None, false));
    hears(cx, agent, [Report::Started]);
    // (what it started before, and what still runs for it, holds it up as before)
    has_its_own(cx, agent);
    if let Some(parent) = cx.model.activity.parent(agent) {
        has_its_own(cx, parent);
    }
}
/// Somebody ends it. How that went, `launch` says.
pub fn stops(cx: &mut Cx<'_>, agent: AgentId, by: Caller) {
    if let Some(Program::Runs(_)) = cx.model.activity.program(agent) {
        hears(cx, agent, [Report::Stopping { by }]);
    }
}
/// Its program was let go of (`launch::let_go`), so nobody will hear how it ended, nor will a result come that was on its way.
pub fn ended(cx: &mut Cx<'_>, agent: AgentId) {
    match cx.model.activity.program(agent) {
        Some(Program::Runs(_)) => settles(cx, agent, Report::Ended { exit: None }),
        _ => reads_no_more(cx, agent),
    }
}
/// It can never go on: its tab went. **Its record is kept here,** so nobody else calls `policy::forgotten` for it.
pub fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    ended(cx, agent);
    cx.model.activity.children(agent).into_iter().for_each(|child| is_apart(cx, child));
    let its = &mut cx.model.activity;
    if its.agents.remove(&agent).is_some() {
        its.doing.remove(&agent);
        its.results.remove(&agent);
        news::forgotten(cx, agent);
        policy::forgotten(cx, &agent);
        cx.tell(News::Gone(agent));
    }
}
/// The user is asked something for it: its `ask_user`, or whether one of its commands may be done. Whoever keeps a question for
/// longer than a core lives says so again when the next one starts.
pub fn asked(cx: &mut Cx<'_>, agent: AgentId, what: NeedsUser) {
    hears(cx, agent, [Report::Asked(what)]);
}
/// They aren't any more: they answered, or it was taken back.
pub fn answered(cx: &mut Cx<'_>, agent: AgentId, ask: AskId) {
    hears(cx, agent, [Report::AskEnded(ask)]);
}
/// Deckhand gave it a prompt that begins a turn. (One whose program is over has none any more.)
pub fn prompted(cx: &mut Cx<'_>, agent: AgentId) {
    if let Some(Program::Runs(_)) = cx.model.activity.program(agent) {
        hears(cx, agent, [Report::Prompted]);
    }
}
/// It has to do without something, like a tool that isn't there. That can be known before it starts.
pub fn warned(cx: &mut Cx<'_>, agent: AgentId, of: Line) {
    let is_over = |doing: &Doing| matches!(doing.state(), ActivityState::Exited(_));
    if !cx.model.activity.doing.get(&agent).is_some_and(is_over) {
        hears(cx, agent, [Report::Warned(of)]);
    }
}
/// Whoever reads what this child prints is at its end: nothing more comes.
pub fn was_read(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    match cx.model.activity.program(agent) {
        Some(Program::Over(its, _)) if its == child => reads_no_more(cx, agent),
        Some(Program::Runs(its)) if its == child => cx.model.activity.change_doing(agent, |doing| doing.was_read = true),
        _ => {}
    }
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
/// What it does, and since when. **That is a fact with a time:** whoever goes by it asks again right before they act. (Nobody is told
/// its texts from here: `agents` and `agent.status` are for that.)
pub fn does(model: &Model, agent: AgentId) -> Option<(ActivityState, Wall)> {
    model.activity.doing.get(&agent).map(|doing| (doing.state(), doing.since))
}

// ---- what is said of it

/// **Over a link only one speaks for an agent: the one that said last how everything is.** Another one can be of an integration that was
/// loaded before, or hasn't said yet what happened meanwhile. `begins`: this report does say it, before all else.
pub(super) fn may_speak(cx: &mut Cx<'_>, agent: AgentId, begins: bool) -> Result<(), Refusal> {
    let link = cx.link();
    let its = &mut cx.model.activity;
    let Some(doing) = its.doing.get(&agent) else { return Ok(()) };
    if doing.activity.reporter() == Reporter::Hooks || link.is_some() && doing.link == link {
        return Ok(());
    }
    if !begins {
        return Err(Refusal::new(ErrorCode::NotNow, "Nobody has said over this link yet how everything is, or another one has since. Begin a report with `now`."));
    }
    if doing.runs() {
        its.change_doing(agent, |doing| doing.link = link);
    }
    Ok(())
}
/// All of `reports`, and then what follows from them. What came of each: only what an integration says can contradict what is
/// known, and then it changes nothing and says nothing to anybody.
pub(super) fn hears(cx: &mut Cx<'_>, agent: AgentId, reports: impl IntoIterator<Item = Report>) -> Vec<Result<(), Odd>> {
    let Some(mut doing) = cx.model.activity.doing.get(&agent).cloned() else { return vec![] };
    let (now, from, ran) = (cx.now(), doing.state(), doing.is_in_turn());
    let (mut said, mut turns, mut tasks) = (vec![], vec![], vec![]);
    let (mut is_another, mut was_given, mut gives) = (false, false, None);
    for report in reports {
        let is_own = !matches!(report, Report::Saw { .. });
        was_given |= matches!(report, Report::Prompted);
        let came = doing.activity.report(both_clocks(now), report, &mut Ids(cx));
        assert!(!is_own || came.is_ok(), "Deckhand itself says of {agent} what can't be: {came:?}");
        said.push(came.as_ref().map(|_| ()).map_err(|odd| *odd));
        for came in came.unwrap_or_default() {
            match came {
                // (what the one before wasn't told isn't for this one)
                Came::Anew => (is_another, was_given, gives, tasks) = (true, false, None, vec![]),
                // (of those that it started as agents it hears as agents)
                Came::Task(task) if doing.activity.tasks_and_agents().any(|(it, agent)| it.task == task.task && agent.is_some()) => {}
                Came::Task(task) => tasks.push(task),
                Came::Began { prompt } => {
                    // (one that has ended by now was told as that)
                    was_given |= doing.activity.in_turn();
                    turns.extend(prompt.map(|_| None));
                }
                Came::Ended { how, message, result } => {
                    was_given = true;
                    gives = result.or(gives);
                    turns.push(Some((how, message)));
                }
            }
        }
    }
    doing.at = now.wall;
    let (to, runs, kept, has_result) = (doing.state(), doing.is_in_turn(), doing.activity.kept(), doing.activity.has_result());
    if from != to {
        doing.since = now.wall;
    }
    let harness = doing.activity.harness().clone();
    let its = &mut cx.model.activity;
    its.doing.insert(agent, doing);
    its.change(agent, |row| row.kept = kept);
    if let Some(result) = gives {
        its.results.insert(agent, result.into_string().into());
    } else if !has_result && its.results.get(&agent).is_some() {
        its.results.remove(&agent);
    }
    if is_another {
        begins_anew(cx, agent);
    }
    if is_another || runs != ran {
        news::turn(cx, agent, runs);
    }
    for task in tasks {
        tell(cx, agent, NewsItem::Task(TaskNews { task }));
    }
    let its = &mut cx.model.activity;
    let is_for_somebody = its.parent(agent).is_some();
    its.change(agent, |row| row.owes |= was_given && is_for_somebody);
    let Known { tab, session, title, .. } = its.agents.get(&agent).expect("it has both").known.clone();
    for turn in turns {
        cx.happened(match turn {
            None => Happened::PromptSubmitted(PromptSubmitted { agent, harness: harness.clone(), tab, session, title: title.as_ref().map(|title| line(&title.text)) }),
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
    if has_result {
        // (whatever else it printed)
        reads_no_more(cx, agent);
    }
    said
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
/// If it may not see that one any more, it hears that it ended, and nothing else.
fn tells_of(cx: &mut Cx<'_>, parent: AgentId, agent: AgentId) {
    let its = &cx.model.activity;
    let Some(activity) = its.doing.get(&agent).map(Doing::state) else { return };
    if shown::is_shown_to(cx.model, parent, agent) {
        let news = AgentNews { agent, title: its.title(agent), activity, result: its.result(agent) };
        tell(cx, parent, NewsItem::Agent(news));
    } else if let ActivityState::Exited(_) = activity {
        tell(cx, parent, NewsItem::Watch(WatchNews { what: Watched::Agent(agent), title: None, happened: Some(WatchedFor::Exited), result: None }));
    }
}

// ---- how it ends

/// What it printed last isn't read any longer, if it is still being read.
fn reads_no_more(cx: &mut Cx<'_>, agent: AgentId) {
    if let Some(Program::Over(_, exit)) = cx.model.activity.program(agent) {
        settles(cx, agent, Report::Ended { exit });
    }
}
/// Nothing more comes of its program. **Only now it is over for everybody,** and whoever started it hears how it ended.
fn settles(cx: &mut Cx<'_>, agent: AgentId, over: Report) {
    let its = &mut cx.model.activity;
    let parent = its.parent(agent);
    let siblings = parent.map(|parent| its.children(parent)).unwrap_or_default();
    let last = siblings.iter().filter_map(|child| its.agents.get(child)).map(|row| row.ended).max();
    its.change(agent, |row| (row.program, row.ended) = (None, last.unwrap_or_default() + 1));
    its.change_doing(agent, |doing| (doing.link, doing.until) = (None, None));
    hears(cx, agent, [over]);
    cx.model.activity.change(agent, |row| row.owes = false);
    let Some(parent) = parent else { return is_left(cx, agent) };
    let its = &cx.model.activity;
    let Some(ActivityState::Exited(it)) = its.doing.get(&agent).map(Doing::state) else { return };
    if its.doing.get(&parent).is_some_and(|doing| doing.children().any(|child| child == agent)) {
        hears(cx, parent, [Report::ChildEnded { agent, outcome: it.outcome }]);
    }
    tells_of(cx, parent, agent);
    let its = &cx.model.activity;
    let mut old: Vec<_> = siblings.into_iter().filter(|child| its.is_only_kept(*child)).collect();
    old.sort_by_key(|child| its.agents.get(child).map(|row| row.ended));
    let too_many = old.len().saturating_sub(ENDED_AGENTS_KEPT_MAX);
    old.into_iter().take(too_many).for_each(|child| forgotten(cx, child));
}
/// Whoever started it can't have it go on any more, and it is in no tab: then nobody can.
fn is_left(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model.activity;
    if its.agents.get(&agent).is_some_and(|row| row.apart) && its.is_only_kept(agent) {
        forgotten(cx, agent);
    }
}

// ---- whoever started it, and those that it started

/// As tasks it has those that hold it up, and no others.
fn has_its_own(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model.activity;
    let Some(doing) = its.doing.get(&agent).filter(|doing| doing.runs()) else { return };
    let holds: Vec<_> = its.children(agent).into_iter().filter(|child| its.holds(*child)).collect();
    let has: Vec<_> = doing.children().collect();
    let gone = has.iter().filter(|child| !holds.contains(child)).map(|child| Report::ChildEnded { agent: *child, outcome: Ending::Lost(Lost {}) });
    let new = holds.iter().filter(|child| !has.contains(child)).map(|child| Report::ChildRuns { agent: *child, title: its.title(*child) });
    let reports: Vec<_> = gone.chain(new).collect();
    hears(cx, agent, reports);
}
/// Another conversation runs in it now.
fn begins_anew(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model.activity;
    if let Some(parent) = its.parent(agent) {
        // (it can't be followed any more)
        let title = shown::is_shown_to(cx.model, parent, agent).then(|| its.title(agent));
        is_apart(cx, agent);
        has_its_own(cx, parent);
        tell(cx, parent, NewsItem::Watch(WatchNews { what: Watched::Agent(agent), title, happened: None, result: None }));
    }
    let its = &cx.model.activity;
    // (one that began since then is its own: the hook that says it came late)
    let has: Vec<_> = its.doing.get(&agent).into_iter().flat_map(Doing::children).collect();
    its.children(agent).into_iter().filter(|child| !has.contains(child)).for_each(|child| is_apart(cx, child));
    news::dropped(cx, agent);
    cx.tell(News::Apart(agent));
}
/// It has nothing to do any more with whoever started it.
fn is_apart(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.change(agent, |row| (row.apart, row.owes) = (true, false));
    is_left(cx, agent);
}

// ---- the world and the clock

/// Whose program ended meanwhile, `launch` says once there is a link to the holder.
pub(super) fn start(cx: &mut Cx<'_>) {
    let now = cx.now();
    let its = &mut cx.model.activity;
    let all: Vec<_> = its.agents.iter().map(|(agent, row)| (*agent, row.clone())).collect();
    for (agent, row) in &all {
        let mut doing = Doing::new(activity::Activity::again(row.kept.clone(), both_clocks(now)), now);
        doing.until = matches!(row.program, Some(Program::Over(..))).then(|| now.mono.after(RESULT_WAIT));
        // (the clock can have begun anew with the machine)
        its.change(*agent, |row| row.kept = doing.activity.kept());
        its.doing.insert(*agent, doing);
    }
    // (of one of them this core can perhaps not read the row: then it isn't waited for)
    all.into_iter().filter(|(_, row)| row.program.is_some()).for_each(|(agent, _)| has_its_own(cx, agent));
}
/// It has no terminal. So a domain above reads what it prints, and can still be at it when its program ends. From one in a
/// terminal nothing comes any more: its token ends with it, and its links with that. (So an integration waits for the answer to
/// a report with a result before it lets its program end.)
fn is_read_above(owner: &Owner) -> bool {
    !matches!(owner, Owner::Tab(_))
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let its = &cx.model.activity;
    let whose = |child: &ChildKey| its.agents.iter().find(|(_, row)| row.program == Some(Program::Runs(*child))).map(|(agent, _)| *agent);
    match news {
        model::News::Links(links::News::Went(link)) => {
            let gone: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.link == Some(*link)).map(|(agent, _)| *agent).collect();
            for agent in gone {
                cx.model.activity.change_doing(agent, |doing| doing.link = None);
                hears(cx, agent, [Report::LinkLost]);
            }
        }
        model::News::Launches(launch::News::Over { child, owner, exit }) => {
            let Some(agent) = whose(child) else { return };
            let until = cx.now().mono.after(RESULT_WAIT);
            let its = &mut cx.model.activity;
            let doing = its.doing.get(&agent).expect("it has both");
            if is_read_above(owner) && doing.activity.answers() && !doing.activity.has_result() && !doing.was_read {
                its.change(agent, |row| row.program = Some(Program::Over(*child, *exit)));
                its.change_doing(agent, |doing| doing.until = Some(until));
            } else {
                settles(cx, agent, Report::Ended { exit: *exit });
            }
        }
        model::News::Launches(launch::News::Failed { child, why, .. }) => {
            if let Some(agent) = whose(child) {
                settles(cx, agent, Report::NeverRan(Failed { code: why.code(), message: Some(Line::cleaned(why.message())) }));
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
    changed.into_iter().for_each(|agent| drop(hears(cx, agent, [])));
    late.into_iter().for_each(|agent| reads_no_more(cx, agent));
}
pub(super) fn check(model: &Model) {
    let its = &model.activity;
    assert!(its.agents.iter().map(|(agent, _)| agent).eq(its.doing.iter().map(|(agent, _)| agent)), "an agent has only one half of its record");
    // (that of a row which this core can't read stays, for one that can)
    assert!(its.results.iter().all(|(agent, _)| its.agents.get(agent).is_some() || its.agents.has_unread()), "there is a result of nobody");
    let mut tabs = std::collections::BTreeSet::new();
    for (agent, row) in its.agents.iter() {
        let doing = its.doing.get(agent).expect("just seen");
        assert_eq!(doing.activity.check(), Ok(()), "{agent}");
        assert_eq!(row.kept, doing.activity.kept(), "the row of {agent} is old");
        let is_quiet = matches!(doing.state(), ActivityState::Idle(_) | ActivityState::Exited(_));
        assert!(!is_quiet || doing.activity.held().next().is_none(), "{agent} is {:?}, and has work that will wake it", doing.state());
        assert_eq!(row.program.is_some(), doing.runs(), "{agent} is {:?}, and its program is {:?}", doing.state(), row.program);
        assert_eq!(matches!(row.program, Some(Program::Over(..))), doing.until.is_some(), "{agent} is waited for, or isn't: {:?}", row.program);
        assert!(doing.link.is_none() || row.program.is_some(), "somebody speaks for {agent}, and it is over");
        assert!(doing.activity.has_result() || its.results.get(agent).is_none(), "the result of {agent} is an old one");
        assert!(row.known.tab.is_none_or(|tab| tabs.insert(tab)), "two agents are in one tab");
        assert!(!(row.apart && its.is_only_kept(*agent)), "{agent} is kept for nobody");
        if let Some(parent) = its.parent(*agent).and_then(|parent| its.doing.get(&parent)).filter(|parent| parent.runs()) {
            assert_eq!(parent.children().any(|child| child == *agent), its.holds(*agent), "{agent} and whoever started it say different things");
        }
        assert!(doing.children().all(|child| its.parent(child) == Some(*agent) && its.holds(child)), "{agent} is held up by one that isn't its own");
    }
}

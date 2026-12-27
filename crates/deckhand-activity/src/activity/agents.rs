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
//! **Who started whom stands in one place, at the one that was started** (`Whose`). What its starter has of it among its tasks, and
//! whether that is held up by it, is worked out from that each time.
//!
//! | What it started | For its starter it is | Its starter is told |
//! |---|---|---|
//! | one for a result (`New::answers`) | a task that runs, and keeps it from being idle | that it needs the user, at once; and how it ended |
//! | one in a tab, which goes on | nothing that holds it up | that it needs the user, at once; that it is done, once nothing runs in it any more; and that it ended |
//!
//! **A tab is not a conversation.** With another one in it, an agent has nothing to do any more with those that it started before that,
//! nor with whoever started it: neither hears of the other, and what it hadn't been told yet is dropped. A `/clear` does that too, also
//! if the harness keeps the conversation's id.

use std::{borrow::Cow, time::Duration};

use deckhand_files::secrets;
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::{self, ActivityState, Came, Exit, Failed, Kept, NeedsUser, NewIds, Odd, Outcome, Report, Reporter},
    agent::{AgentNews, Fact, IntegrationAbility, MatchedNews, NewsItem, Sender, TaskKind, TaskNews, TaskRow, TurnEnd, WatchNews, Watched, WatchedFor},
    caller::{AgentRole, Caller, Placement},
    command::agents::TaskNamed,
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, SessionId, TabId, TaskId},
    message::{AgentChanged, Happened, PromptSubmitted, TurnFinished},
    number::{Positive, Serial},
    text::{HarnessId, Line, Text, Wall},
};
use serde::{Deserialize, Serialize};

use super::{
    Activity, News, asks,
    news::{self, By, Voice, tell},
    report, results, shown, stall, watch,
};
use crate::{
    engine::{Cx, LinkId, Now, links},
    launch::{self, Owner},
    limits::{ENDED_AGENTS_KEPT_MAX, RESULT_WAIT},
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy, settings,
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
    /// All that its last run gave, if that is long and there is a file of it (`results`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_file: Option<Place>,
}
impl Known {
    /// A conversation is often called what its first prompt began with.
    fn loses_secrets(&mut self) {
        if let Some(title) = &mut self.title {
            let hides = if title.by_user { secrets::hidden } else { secrets::hidden_in_a_prompt };
            if let Cow::Owned(hidden) = hides(title.text.told()) {
                title.text = Words::new(&hidden);
            }
        }
    }
}
/// An account's identity is its `folder`, whatever it is called (`same`). `PartialEq` compares both fields so cached display names still update.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Account {
    pub name: Line,
    pub folder: Place,
}
impl Account {
    /// Whether two optional accounts name the same folder, regardless of display name.
    pub fn same(one: Option<&Self>, other: Option<&Self>) -> bool {
        one.map(|it| &it.folder) == other.map(|it| &it.folder)
    }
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
    #[serde(default = "first_run")]
    pub(super) run: Positive,
    pub(super) known: Known,
    /// From its start until nothing more comes of it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<Program>,
    #[serde(default)]
    pub(super) muted: bool,
    /// The user has typed in its tab, though an agent opened that.
    #[serde(default)]
    pub(super) taken_over: bool,
    whose: Whose,
    /// It has been given something to do, and whoever started it hasn't heard yet that it is done.
    #[serde(default)]
    owes: bool,
    /// When its last run ended, and of those that its starter has started it was so many to end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<(Wall, u64)>,
    /// It stands still since then, and whoever started it was told so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) stalled: Option<Wall>,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Whose {
    TheUsers,
    Of(Starter),
    /// It has nothing to do any more with whoever started it.
    Apart,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Starter {
    agent: AgentId,
    /// By the starter's own count (`activity::Activity::moment`): if another conversation began in it after that, this one isn't its own.
    since: u64,
    /// The line among the starter's tasks that this run is, and when that began.
    task: TaskId,
    began: Wall,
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
    /// What it does, as everybody was told it last (`looks`), and since when.
    pub(super) is: ActivityState,
    since: Wall,
    /// When it was heard of last: that it only says again how everything is doesn't count.
    pub(super) heard: Wall,
    /// Over this one its integration has said last how everything is.
    pub(super) link: Option<LinkId>,
    /// And it can show its agent a notice.
    pub(super) shows_notices: bool,
    /// And put something into a turn that runs.
    pub(super) steers: bool,
    /// And interrupt a running turn (`IntegrationAbility::Interrupt`).
    pub(super) interrupts: bool,
    /// The last question of which whoever started it was told.
    asked: Option<AskId>,
    /// All that its program printed was read, though it isn't over yet.
    was_read: bool,
    /// Its result is being written to this file.
    pub(super) writes: Option<Place>,
    /// So long somebody may still read what it printed.
    until: Option<Moment>,
}
/// What an agent was started for, or what a task of its harness gave. It is large, and stands beside the row, which is written often.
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
impl Said {
    pub(super) fn as_str(&self) -> &str {
        &self.0
    }
    pub(super) fn text(&self) -> Text {
        Text::new(self.as_str()).expect("it was one")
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
        let is = activity.state(now.wall, &[]);
        Self { activity, is, since: now.wall, heard: now.wall, link: None, shows_notices: false, steers: false, interrupts: false, asked: None, was_read: false, writes: None, until: None }
    }
    /// Its result is still to come, or is being written.
    fn waits(&self) -> bool {
        self.activity.answers() && !self.activity.has_result() && !self.was_read || self.writes.is_some()
    }
    /// Its program runs, or starts.
    pub(super) fn runs(&self) -> bool {
        !matches!(self.is, ActivityState::NotStarted(_) | ActivityState::Exited(_))
    }
}
/// What a report did, by what came of it: a word that counts for nothing looks the same as one that does.
#[derive(Default)]
pub(super) struct Did {
    /// A turn began or is over, or another conversation runs.
    pub is_edge: bool,
    /// The tasks that got an id by it, also those that have ended since.
    pub tasks: Vec<TaskNamed>,
}
struct Ids<'a, 'b> {
    cx: &'a mut Cx<'b>,
    tasks: Vec<TaskNamed>,
}
impl NewIds for Ids<'_, '_> {
    fn task(&mut self, name: &Line) -> TaskId {
        let task = self.cx.new_id();
        self.tasks.push(TaskNamed { name: name.clone(), task });
        task
    }
    fn ask(&mut self, _: &Line) -> AskId {
        self.cx.new_id()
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
    pub(super) fn in_turn(&self, agent: AgentId) -> bool {
        self.doing.get(&agent).is_some_and(|doing| doing.runs() && doing.activity.in_turn())
    }
    fn program(&self, agent: AgentId) -> Option<Program> {
        self.agents.get(&agent)?.program
    }
    /// What it does at that moment, with those that it started.
    fn state(&self, agent: AgentId, at: Wall) -> Option<ActivityState> {
        Some(self.doing.get(&agent)?.activity.state(at, &self.held(agent)))
    }
    fn held(&self, agent: AgentId) -> Vec<TaskId> {
        self.children(agent).filter(|child| self.holds(*child)).filter_map(|child| Some(self.starter(child)?.task)).collect()
    }
    /// When only time makes it do something else than what everybody was told.
    fn changes_at(&self, agent: AgentId) -> Option<Wall> {
        let doing = self.doing.get(&agent)?;
        doing.activity.changes_at().filter(|at| self.state(agent, *at).as_ref() != Some(&doing.is))
    }
    fn starter(&self, agent: AgentId) -> Option<Starter> {
        if let Whose::Of(starter) = self.agents.get(&agent)?.whose { Some(starter) } else { None }
    }
    /// Whoever started it, as long as they have to do with it.
    pub(super) fn parent(&self, agent: AgentId) -> Option<AgentId> {
        self.starter(agent).map(|starter| starter.agent).filter(|parent| self.agents.get(parent).is_some())
    }
    /// Those that it started and that have to do with it still.
    pub(super) fn children(&self, agent: AgentId) -> impl Iterator<Item = AgentId> {
        self.children.get(&agent).into_iter().flatten().copied()
    }
    /// The only place where that changes.
    fn is_whose(&mut self, agent: AgentId, whose: Whose) {
        if let Some(before) = self.starter(agent)
            && let Some(children) = self.children.change(&before.agent)
        {
            children.remove(&agent);
            if children.is_empty() {
                self.children.remove(&before.agent);
            }
        }
        if let Whose::Of(starter) = whose {
            let mut children = self.children.get(&starter.agent).cloned().unwrap_or_default();
            children.insert(agent);
            self.children.insert(starter.agent, children);
        }
        self.change(agent, |row| row.whose = whose);
    }
    /// The line that it is among the tasks of whoever started it: one that is to give a result, once it runs.
    pub(super) fn as_task(&self, agent: AgentId) -> Option<TaskRow> {
        let (row, doing, starter) = (self.agents.get(&agent)?, self.doing.get(&agent)?, self.starter(agent)?);
        let outcome = if let ActivityState::Exited(it) = &doing.is { Some(it.outcome.clone()) } else { None };
        let is_there = doing.activity.answers() && (row.program.is_some() || outcome.is_some());
        let ended = row.ended.filter(|_| outcome.is_some()).map(|(at, _)| at);
        let (task, started, stalled) = (starter.task, starter.began, row.stalled);
        is_there.then(|| TaskRow { task, kind: TaskKind::Subagent, title: self.title(agent), started, ended, exit: None, outcome, last_output: None, agent: Some(agent), stalled })
    }
    pub(super) fn answers(&self, agent: AgentId) -> bool {
        self.doing.get(&agent).is_some_and(|doing| doing.activity.answers())
    }
    /// As long as this one runs, its starter isn't idle.
    fn holds(&self, agent: AgentId) -> bool {
        self.answers(agent) && self.program(agent).is_some()
    }
    /// It ended, and has no tab in which it could go on by itself.
    fn is_only_kept(&self, agent: AgentId) -> bool {
        let row = self.agents.get(&agent).zip(self.doing.get(&agent));
        row.is_some_and(|(row, doing)| row.known.tab.is_none() && matches!(doing.is, ActivityState::Exited(_)))
    }
    pub(super) fn title(&self, agent: AgentId) -> Line {
        let title = self.agents.get(&agent).and_then(|row| row.known.title.as_ref());
        title.map_or_else(|| Line::cleaned(&agent.to_string()), |title| line(&title.text))
    }
    pub(super) fn result(&self, agent: AgentId) -> Option<Text> {
        self.results.get(&agent).map(Said::text)
    }
}
fn line(words: &Words) -> Line {
    Line::cleaned(words.told())
}

// ---- the door, for the domains above

fn first_run() -> Positive {
    Positive::new(1).unwrap()
}

/// **Whoever makes an agent says so here,** in the unit that does: after `policy::begins` and before `launch::start`. It is
/// `NotStarted` until `began`. This is for a new one: `again` is for one that goes on.
pub fn comes(cx: &mut Cx<'_>, agent: AgentId, new: New) {
    let New { role, harness, parent, reporter, answers, mut known } = new;
    known.loses_secrets();
    let (now, task) = (cx.now(), cx.new_id());
    let doing = Doing::new(activity::Activity::new(agent, role, harness, reporter, answers), now);
    let its = &mut cx.model[Activity];
    assert!(its.agents.get(&agent).is_none(), "{agent} is there already, and stays who it is");
    let row = Agent { run: first_run(), kept: doing.activity.kept().clone(), known, program: None, muted: false, taken_over: false, whose: Whose::TheUsers, owes: false, ended: None, stalled: None };
    its.agents.insert(agent, row);
    its.doing.insert(agent, doing);
    news::comes(cx, agent);
    let its = &mut cx.model[Activity];
    if let Some(parent) = parent {
        let since = its.doing.get(&parent).map_or(0, |doing| doing.activity.moment(both_clocks(now)));
        its.is_whose(agent, Whose::Of(Starter { agent: parent, since, task, began: now.wall }));
    }
}
/// It is to go on: somebody resumes it, or its tab is there again with a new core. **It stays who it is,** with its conversation and
/// whoever started it. If it had ended, it is `NotStarted` until `began`, and nothing of its last run counts any more. `anew`: it is to do
/// it all once more, in another conversation. That is wanted, so it stays its starter's, and what was for the one before goes.
pub fn again(cx: &mut Cx<'_>, agent: AgentId, known: Known, anew: bool) {
    if anew {
        ended(cx, agent)
    } else {
        reads_no_more(cx, agent)
    }
    self::known(cx, agent, |its| *its = known);
    if !cx.model[Activity].runs(agent) {
        happens(cx, agent, Report::GoesOn { anew });
    }
    if anew {
        leaves(cx, agent, u64::MAX);
    }
}
/// This child is its program from now on: in the unit of `launch::start`. If it takes the place of one that runs, in the unit in
/// which `launch` says that the new one does, and that lets go of the other one, too.
pub fn began(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    if cx.model[Activity].agents.get(&agent).is_none_or(|row| row.child() == Some(child)) {
        return;
    }
    reads_no_more(cx, agent);
    let (began, task) = (cx.now().wall, cx.new_id());
    let its = &mut cx.model[Activity];
    its.change(agent, |row| {
        let is_next = row.ended.take().is_some();
        if is_next || row.program.is_some() {
            row.run = Positive::new(row.run.get() + 1).expect("another run");
        }
        if let Whose::Of(starter) = &mut row.whose
            && is_next
        {
            // (its last run was told as ended, and that line stays so: this is another one)
            (starter.task, starter.began) = (task, began);
        }
        (row.program, row.owes) = (Some(Program::Runs(child)), false);
    });
    its.change_doing(agent, |doing| (doing.link, doing.interrupts, doing.asked, doing.was_read) = (None, false, None, false));
    happens(cx, agent, Report::Started);
    waits_no_more(cx, agent);
    if let Some(parent) = cx.model[Activity].parent(agent) {
        looks(cx, parent);
    }
}
/// Somebody ends it, and `why`, if whoever started it is to know. How that went, `launch` says.
pub fn stops(cx: &mut Cx<'_>, agent: AgentId, by: Caller, why: Option<Line>) {
    if let Some(Program::Runs(_)) = cx.model[Activity].program(agent) {
        happens(cx, agent, Report::Stopping { by, why });
    }
}
/// This start of one without a tab came to nothing, for certain. (Of one in a tab that is heard here.) `tells`: whoever started it doesn't
/// hear that already as the answer to what they asked for.
pub fn never_ran(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, why: &Refusal, tells: bool) {
    if cx.model[Activity].program(agent) == Some(Program::Runs(child)) {
        settles(cx, agent, Report::NeverRan(Failed { code: why.code(), message: Some(Line::cleaned(why.message())) }), tells);
    }
}
/// Its program was let go of (`launch::let_go`), so nobody will hear how it ended, nor will a result come that was on its way.
pub fn ended(cx: &mut Cx<'_>, agent: AgentId) {
    match cx.model[Activity].program(agent) {
        Some(Program::Runs(_)) => settles(cx, agent, Report::Ended { exit: None }, true),
        _ => reads_no_more(cx, agent),
    }
}
/// It can never go on: its tab went. **Its record is kept here,** so nobody else calls `policy::forgotten` for it.
pub fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    ended(cx, agent);
    let children: Vec<_> = cx.model[Activity].children(agent).collect();
    children.into_iter().for_each(|child| is_apart(cx, child));
    let its = &mut cx.model[Activity];
    its.is_whose(agent, Whose::Apart);
    watch::went(cx, agent);
    let its = &mut cx.model[Activity];
    if its.agents.remove(&agent).is_some() {
        its.doing.remove(&agent);
        its.results.remove(&agent);
        news::forgotten(cx, agent);
        results::goes(cx, agent);
        policy::forgotten(cx, &agent);
        cx.tell(News::Gone(agent));
    }
}
/// The user is asked something for it: its `ask_user`, or whether one of its commands may be done. Whoever keeps a question for
/// longer than a core lives says so again when the next one starts.
pub fn asked(cx: &mut Cx<'_>, agent: AgentId, what: NeedsUser) {
    happens(cx, agent, Report::Asked(what));
}
/// They aren't any more: they answered, or it was taken back.
pub fn answered(cx: &mut Cx<'_>, agent: AgentId, ask: AskId) {
    happens(cx, agent, Report::AskEnded(ask));
}
/// Deckhand gave it a prompt that begins a turn. (One whose program is over has none any more.)
pub fn prompted(cx: &mut Cx<'_>, agent: AgentId) {
    if let Some(Program::Runs(_)) = cx.model[Activity].program(agent) {
        happens(cx, agent, Report::Prompted);
    }
}
/// It has to do without something, like a tool that isn't there. That can be known before it starts.
pub fn warned(cx: &mut Cx<'_>, agent: AgentId, of: Line) {
    let is_over = |doing: &Doing| matches!(doing.is, ActivityState::Exited(_));
    if !cx.model[Activity].doing.get(&agent).is_some_and(is_over) {
        happens(cx, agent, Report::Warned(of));
    }
}
/// Whoever reads what this child prints is at its end: nothing more comes.
pub fn was_read(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) {
    if cx.model[Activity].agents.get(&agent).and_then(Agent::child) == Some(child) {
        cx.model[Activity].change_doing(agent, |doing| doing.was_read = true);
        rests(cx, agent);
    }
}
/// It is somewhere else now, or is called otherwise.
pub fn known(cx: &mut Cx<'_>, agent: AgentId, change: impl FnOnce(&mut Known)) {
    cx.model[Activity].change(agent, |row| {
        change(&mut row.known);
        row.known.loses_secrets();
    });
}
pub fn mute(cx: &mut Cx<'_>, agent: AgentId, muted: bool) {
    cx.model[Activity].change(agent, |row| row.muted = muted);
}
/// The user has typed in its tab. Whoever started it still hears of it, and can't close it any more.
pub fn taken_over(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model[Activity].change(agent, |row| row.taken_over = true);
}
/// What it does, and since when. **That is a fact with a time:** whoever goes by it asks again right before they act. (Nobody is told
/// its texts from here: `agents` and `agent.status` are for that.)
pub fn does(model: &Model, agent: AgentId) -> Option<(ActivityState, Wall)> {
    model[Activity].doing.get(&agent).map(|doing| (doing.is.clone(), doing.since))
}

/// Whether its own screen asks the user something, as its hooks say. (It can do something else beside that, and `does` says the louder.)
pub fn asks_there(model: &Model, agent: AgentId) -> bool {
    model[Activity].doing.get(&agent).is_some_and(|doing| doing.activity.dialogs().next().is_some())
}
/// What it does now, also behind a quota that it waits for: then a turn, or something in the background, can still run. **Whoever would
/// end it goes by this.**
pub fn does_behind(model: &Model, agent: AgentId, now: Wall) -> Option<ActivityState> {
    let its = &model[Activity];
    Some(its.doing.get(&agent)?.activity.state_behind(now, &its.held(agent)))
}

/// Whether the end of this run is still to be told: it runs, or what it gave is still being read or written. Of one that this core can't read
/// nobody knows, so it is.
pub fn is_at(model: &Model, agent: AgentId, child: ChildKey) -> bool {
    model[Activity].agents.find(&agent).is_some_and(|row| row.map_or(true, |row| row.child() == Some(child)))
}
/// Its program is over, and that isn't told yet: what it gave is still being read or written. Whoever has it go on now would lose that.
pub fn is_ending(model: &Model, agent: AgentId) -> bool {
    matches!(model[Activity].program(agent), Some(Program::Over(..)))
}
/// Whether there is a record of it, also one that this core can't read.
pub fn is_there(model: &Model, agent: AgentId) -> bool {
    model[Activity].agents.get(&agent).is_some() || model[Activity].agents.unread().any(|it| it == agent)
}
/// Both ends of a message are named as they were at admission, not by looking up a tab when it arrives.
pub fn address(model: &Model, agent: AgentId) -> Option<(Sender, Option<Place>)> {
    let its = &model[Activity];
    let row = its.agents.get(&agent)?;
    let a = &its.doing.get(&agent)?.activity;
    if !matches!(row.program, Some(Program::Runs(_))) || a.answers() && a.has_result() && !a.in_turn() {
        return None;
    }
    let folder = a.folder().and_then(|it| Place::new(it.as_str()).ok()).or_else(|| row.known.folder.clone());
    Some((Sender { agent, harness: a.harness().clone(), title: its.title(agent), tab: row.known.tab, conversation: a.conversation().cloned() }, folder))
}
/// Whether its integration has a link now, and has said over it how everything is.
pub fn is_linked(model: &Model, agent: AgentId) -> bool {
    link(model, agent).is_some()
}
/// The one integration that currently speaks for this agent. A previous link may still be open.
pub fn link(model: &Model, agent: AgentId) -> Option<LinkId> {
    model[Activity].doing.get(&agent)?.link
}
/// The integration link for this agent if it is live and advertises `IntegrationAbility::Interrupt`.
pub fn interrupt_link(model: &Model, agent: AgentId) -> Option<LinkId> {
    model[Activity].doing.get(&agent).and_then(|doing| doing.link.filter(|_| doing.interrupts))
}

// ---- what is said of it

/// **Over a link only one speaks for an agent: the one that said last how everything is.** Another one can be of an integration that was
/// loaded before, or hasn't said yet what happened meanwhile. `begins`: this report does say it, before all else.
pub(super) fn may_speak(cx: &mut Cx<'_>, agent: AgentId, begins: bool) -> Result<(), Refusal> {
    let (link, shows_notices, steers, interrupts) = (cx.link(), cx.can(IntegrationAbility::Notices), cx.can(IntegrationAbility::Steer), cx.can(IntegrationAbility::Interrupt));
    let Some(doing) = cx.model[Activity].doing.get(&agent) else { return Ok(()) };
    if doing.activity.reporter() == Reporter::Hooks || link.is_some() && doing.link == link {
        return Ok(());
    }
    if !begins {
        return Err(Refusal::new(ErrorCode::NotNow, "Nobody has said over this link yet how everything is, or another one has since. Begin a report with `now`."));
    }
    if doing.runs() {
        let before = doing.link;
        cx.model[Activity].change_doing(agent, |doing| (doing.link, doing.shows_notices, doing.steers, doing.interrupts) = (link, shows_notices, steers, interrupts));
        // (the one before may still be connected, and shows it nothing any more)
        before.into_iter().for_each(|before| news::broke(cx, agent, By::Link(before)));
    }
    Ok(())
}
/// What others hear of a turn.
enum Turn {
    /// With this prompt.
    Began(Line),
    Ended(Option<TurnEnd>, Option<Line>),
}
/// So much of a prompt they hear, in bytes. (As v1.)
const PROMPT_TOLD_MAX: usize = 64;
/// All of one report, and then what follows from it. Whether what an integration says counts.
pub(super) fn hears(cx: &mut Cx<'_>, agent: AgentId, mut report: Report) -> Result<Did, Odd> {
    let Some(mut doing) = cx.model[Activity].doing.get(&agent).cloned() else { return Ok(Did::default()) };
    let ran = doing.activity.in_turn();
    let (mut turns, mut told, mut another, mut gives) = (vec![], vec![], None, None);
    let mut was_given = matches!(report, Report::Prompted);
    let position = if let Report::Saw(seen) = &report { seen.conversation.as_ref().and_then(|it| it.position.clone()) } else { None };
    let is_heard = match &report {
        Report::Saw(seen) => seen.conversation.is_some() || seen.facts.iter().any(|fact| !matches!(fact, Fact::Now(_))),
        Report::LinkLost => {
            stall::not_heard(cx, agent);
            false
        }
        report => !matches!(report, Report::Warned(_)),
    };
    let now = both_clocks(cx.now());
    let mut ids = Ids { cx, tasks: vec![] };
    let mut all = vec![];
    let seen = if let Report::Saw(seen) = &mut report {
        let child = ids.cx.model[Activity].agents.get(&agent).and_then(Agent::child).ok_or(Odd::Over)?;
        if let Some(screen) = super::above(ids.cx.model).hooks.iter().find_map(|it| it.prepare(ids.cx.model, child, &mut doing.activity, seen)) {
            all = doing.activity.report(now, Report::Screen(screen), &mut ids)?;
        }
        Some(seen.clone())
    } else {
        None
    };
    all.extend(doing.activity.report(now, report, &mut ids)?);
    let tasks = ids.tasks;
    for came in all {
        match came {
            Came::Anew { since } => another = Some(since),
            Came::Task(task) => {
                // (those that went with its program can run still)
                if !matches!(task.outcome, Some(Outcome::Lost(_))) {
                    stall::task_ended(ids.cx, agent, task.task);
                }
                told.push(NewsItem::Task(TaskNews { task }));
            }
            Came::Matched { task, lines, more } => told.push(NewsItem::Matched(MatchedNews { task, lines, more })),
            Came::Began { prompt } => {
                // (one that has ended by now was told as that)
                was_given |= doing.activity.in_turn();
                turns.extend(prompt.map(Turn::Began));
            }
            Came::Ended { how, message, result } => {
                was_given = true;
                gives = result.or(gives);
                turns.push(Turn::Ended(how, message));
            }
        }
    }
    let (runs, kept, has_result) = (doing.activity.in_turn(), doing.activity.kept().clone(), doing.activity.has_result());
    let harness = doing.activity.harness().clone();
    // (an end that comes while a turn runs is that of an earlier one)
    let is_edge = another.is_some() || runs != ran || turns.iter().any(|turn| matches!(turn, Turn::Began(_)) || !runs);
    let its = &mut cx.model[Activity];
    its.doing.insert(agent, doing);
    its.change(agent, |row| row.kept = kept);
    if is_heard || !runs {
        stirs(cx, agent);
    }
    let its = &mut cx.model[Activity];
    if let Some(result) = gives {
        its.results.insert(agent, result.into_string().into());
        its.change(agent, |row| row.known.result_file = None);
        // (one that it gave before in this run counts for nothing now, and neither does the file of that)
        its.change_doing(agent, |doing| doing.writes = None);
        results::comes(cx, agent);
    } else if !has_result && its.results.get(&agent).is_some() {
        its.results.remove(&agent);
    }
    if let Some(since) = another {
        begins_anew(cx, agent, since);
    }
    if is_edge {
        news::stirs(cx, agent);
    }
    told.into_iter().for_each(|what| tell(cx, agent, what, Voice::Wakes));
    // (before anybody looks whether it is done: what waits for it where it is now it goes on with)
    if let Some(position) = position {
        report::is_at(cx, agent, Some(&position));
    }
    let its = &mut cx.model[Activity];
    let is_for_somebody = its.parent(agent).is_some();
    its.change(agent, |row| row.owes |= was_given && is_for_somebody);
    let Known { tab, session, .. } = its.agents.get(&agent).expect("it has both").known.clone();
    if !runs && turns.iter().any(|turn| matches!(turn, Turn::Ended(Some(TurnEnd::Failed), _))) {
        let from = its.doing.get(&agent).expect("it has both").is.clone();
        cx.tell(News::FailedTurn { agent, from });
    }
    for turn in turns {
        cx.happened(match turn {
            Turn::Began(prompt) => {
                Happened::PromptSubmitted(PromptSubmitted { agent, harness: harness.clone(), tab, session, title: Some(prompt.cut(PROMPT_TOLD_MAX)).filter(|it| !it.as_str().is_empty()) })
            }
            Turn::Ended(how, message) => Happened::TurnFinished(TurnFinished { agent, harness: harness.clone(), how, tab, session, message }),
        });
    }
    if another.is_some() {
        asks::end(cx, agent, "Another conversation runs here now.");
    }
    looks(cx, agent);
    if has_result {
        // (whatever else it printed)
        rests(cx, agent);
    }
    if let Some(seen) = seen {
        cx.tell(News::Saw { agent, seen });
    }
    Ok(Did { is_edge, tasks })
}
/// Something happens in it.
pub(super) fn stirs(cx: &mut Cx<'_>, agent: AgentId) {
    let now = cx.now().wall;
    cx.model[Activity].change_doing(agent, |doing| doing.heard = now);
    cx.model[Activity].change(agent, |row| row.stalled = None);
}
/// It stands still `since` then, or, with `None`, it was seen to compute. Whether whoever started it hears that now.
pub(super) fn stands_still(cx: &mut Cx<'_>, agent: AgentId, since: Option<Wall>) -> bool {
    let its = &mut cx.model[Activity];
    let was_told = its.agents.get(&agent).is_some_and(|row| row.stalled.is_some());
    if since.is_some() != was_told {
        its.change(agent, |row| row.stalled = since);
    }
    since.is_some() && !was_told && its.parent(agent).is_some_and(|parent| tells_of(cx, parent, agent))
}
/// The same of a task, which computed last at that time as far as anybody knows: it, if its agent is to hear that now.
pub(super) fn task_stands_still(cx: &mut Cx<'_>, agent: AgentId, task: TaskId, computed: Wall, is_same: bool) -> Option<TaskRow> {
    let (now, after) = (cx.now().wall, settings::stands_still_after(cx.model).as_millis() as u32);
    let doing = cx.model[Activity].doing.change(&agent)?;
    // (that nobody could tell for a while is nothing that happened)
    if is_same && doing.activity.tasks().any(|it| it.task == task && it.stalled.is_some()) {
        return None;
    }
    let stalled = doing.activity.stalled(task, computed, now, after);
    let (kept, row) = (doing.activity.kept().clone(), doing.activity.tasks().find(|it| it.task == task).cloned());
    cx.model[Activity].change(agent, |row| row.kept = kept);
    stalled.and(row)
}
/// The same for what Deckhand itself says: that never contradicts what is known.
fn happens(cx: &mut Cx<'_>, agent: AgentId, report: Report) {
    let said = format!("{report:?}");
    let did = hears(cx, agent, report);
    assert!(did.is_ok(), "Deckhand itself says of {agent} what can't be: {said} is {:?}", did.err());
}
/// Who waits for the user, or for its account, doesn't stand still. Of one of which nobody knows what it does it stays as it was.
fn may_stand_still(is: &ActivityState) -> bool {
    matches!(is, ActivityState::Working(_) | ActivityState::Unknown(_))
}
/// Whether it does something else than everybody was told, and then they are: after each report, when time alone changes it, and when
/// one that it started begins, ends, or isn't its own any more.
fn looks(cx: &mut Cx<'_>, agent: AgentId) {
    let now = cx.now().wall;
    let its = &mut cx.model[Activity];
    let Some(to) = its.state(agent, now) else { return };
    if !may_stand_still(&to) {
        its.change(agent, |row| row.stalled = None);
    }
    let doing = its.doing.get(&agent).expect("it does something");
    let from = doing.is.clone();
    if from != to {
        let harness = doing.activity.harness().clone();
        its.change_doing(agent, |doing| (doing.is, doing.since) = (to.clone(), now));
        let Known { tab, session, .. } = its.agents.get(&agent).expect("it has both").known;
        cx.happened(Happened::AgentChanged(AgentChanged { agent, harness, from: from.clone(), to: to.clone(), tab, session }));
    }
    let told = tells_home(cx, agent, &from, &to);
    watch::looks(cx, agent, told);
    if from != to {
        cx.tell(News::Changed { agent, from, to });
    }
}
/// Whoever started it hears what they have to know, while it runs. Who that is, if they are told of this.
fn tells_home(cx: &mut Cx<'_>, agent: AgentId, from: &ActivityState, to: &ActivityState) -> Option<AgentId> {
    let its = &mut cx.model[Activity];
    let parent = its.parent(agent)?;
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
        // (`settles` tells it)
        ActivityState::Exited(_) => return Some(parent),
        // The others come to one of these in the end.
        _ => false,
    };
    (is_news && tells_of(cx, parent, agent)).then_some(parent)
}
fn visible_news(model: &Model, parent: AgentId, agent: AgentId) -> Option<AgentNews> {
    if !shown::is_shown_to(model, parent, agent) {
        return None;
    }
    let its = &model[Activity];
    let activity = shown::state_to(model, parent, its.doing.get(&agent)?.is.clone());
    let mut title = its.title(agent);
    report::line(&mut title);
    Some(AgentNews { agent, run: its.agents.get(&agent)?.run, title, activity, result: None, result_file: None, unheard: None, stalled: None })
}

/// A prompt failure is not a turn result. Never forward the bridge's diagnostic or a previous result file.
pub fn prompt_failed(cx: &mut Cx<'_>, agent: AgentId, reason: &'static str) {
    let Some(parent) = cx.model[Activity].parent(agent) else { return };
    if let Some(mut news) = visible_news(cx.model, parent, agent) {
        let mut result = Text::new(reason).expect("fixed prompt summary");
        report::text(&mut result);
        news.result = Some(result);
        tell(cx, parent, NewsItem::Agent(news), Voice::Wakes);
    }
}

/// If it may not see that one any more, it hears that it ended, and nothing else. Whether it hears anything.
fn tells_of(cx: &mut Cx<'_>, parent: AgentId, agent: AgentId) -> bool {
    let its = &cx.model[Activity];
    let Some(activity) = its.doing.get(&agent).map(|doing| &doing.is) else { return false };
    if let Some(mut item) = visible_news(cx.model, parent, agent) {
        item.unheard = news::unheard(its, agent, parent).filter(|_| matches!(activity, ActivityState::Exited(_)));
        item.stalled = its.agents.get(&agent).and_then(|row| row.stalled);
        item.result_file = results::file_for(cx.model, parent, agent);
        item.result = its.result(agent);
        tell(cx, parent, NewsItem::Agent(item), Voice::Wakes);
    } else if let ActivityState::Exited(_) = activity {
        tell(cx, parent, NewsItem::Watch(WatchNews { what: Watched::Agent(agent), title: None, happened: Some(WatchedFor::Exited), result: None }), Voice::Wakes);
    } else {
        return false;
    }
    true
}

// ---- how it ends

/// What it printed last isn't read any longer, if it is still being read, nor is its result written.
fn reads_no_more(cx: &mut Cx<'_>, agent: AgentId) {
    if let Some(Program::Over(_, exit)) = cx.model[Activity].program(agent) {
        settles(cx, agent, Report::Ended { exit }, true);
    }
}
/// Its program is over, if it is, and so is all that is waited for besides: its result, and the file of that.
fn rests(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model[Activity].doing.get(&agent).is_some_and(|doing| !doing.waits()) {
        reads_no_more(cx, agent);
    }
}
/// Its result is written there, or can't be. (Nobody hears of a file that isn't waited for any more, and it goes with the agent's record.)
pub(super) fn is_written(cx: &mut Cx<'_>, agent: AgentId, to: Place, well: bool) {
    if cx.model[Activity].doing.get(&agent).is_some_and(|doing| doing.writes.as_ref() == Some(&to)) {
        cx.model[Activity].change_doing(agent, |doing| doing.writes = None);
        cx.model[Activity].change(agent, |row| row.known.result_file = well.then_some(to));
        rests(cx, agent);
    }
}
/// Its program is over, or another one took its place: nobody is there any more for what that waited for.
fn waits_no_more(cx: &mut Cx<'_>, agent: AgentId) {
    news::program_ended(cx, agent);
    stall::program_ended(cx, agent);
    asks::end(cx, agent, "The agent that asked has ended.");
}
/// Nothing more comes of its program. **Only now it is over for everybody,** and whoever started it hears how it ended.
fn settles(cx: &mut Cx<'_>, agent: AgentId, over: Report, tells: bool) {
    let now = cx.now().wall;
    let its = &mut cx.model[Activity];
    let parent = its.parent(agent);
    let siblings: Vec<_> = parent.into_iter().flat_map(|parent| its.children(parent)).collect();
    let nth = |its: &Activity, child: AgentId| its.agents.get(&child).and_then(|row| row.ended).map(|(_, nth)| nth);
    let last = siblings.iter().filter_map(|child| nth(its, *child)).max();
    its.change(agent, |row| (row.program, row.ended) = (None, Some((now, last.unwrap_or_default() + 1))));
    its.change_doing(agent, |doing| (doing.link, doing.interrupts, doing.writes, doing.until) = (None, false, None, None));
    if its.children(agent).any(|child| its.holds(child)) {
        // (it isn't named: not everybody who reads this may know of it. And it is said now, since an end that was told stays)
        happens(cx, agent, Report::Warned(Line::cleaned("An agent that it started is still running.")));
    }
    happens(cx, agent, over);
    waits_no_more(cx, agent);
    cx.model[Activity].change(agent, |row| row.owes = false);
    let Some(parent) = parent else { return is_left(cx, agent) };
    looks(cx, parent);
    if tells {
        tells_of(cx, parent, agent);
    }
    let its = &cx.model[Activity];
    let mut old: Vec<_> = siblings.into_iter().filter(|child| its.is_only_kept(*child)).collect();
    old.sort_by_key(|child| nth(its, *child));
    let too_many = old.len().saturating_sub(ENDED_AGENTS_KEPT_MAX);
    old.into_iter().take(too_many).for_each(|child| forgotten(cx, child));
}
/// Whoever started it can't have it go on any more, and it is in no tab: then nobody can.
fn is_left(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &cx.model[Activity];
    if its.agents.get(&agent).is_some_and(|row| row.whose == Whose::Apart) && its.is_only_kept(agent) {
        forgotten(cx, agent);
    }
}

// ---- whoever started it, and those that it started

/// Another conversation runs in it since then.
fn begins_anew(cx: &mut Cx<'_>, agent: AgentId, since: u64) {
    if let Some(parent) = cx.model[Activity].parent(agent) {
        // (it can't be followed any more)
        let title = shown::is_shown_to(cx.model, parent, agent).then(|| cx.model[Activity].title(agent));
        is_apart(cx, agent);
        looks(cx, parent);
        tell(cx, parent, NewsItem::Watch(WatchNews { what: Watched::Agent(agent), title, happened: None, result: None }), Voice::Wakes);
    }
    leaves(cx, agent, since);
    cx.tell(News::Apart(agent));
}
/// Whoever worked for its conversation before that moment doesn't any more, and what it was still to be told then goes.
fn leaves(cx: &mut Cx<'_>, agent: AgentId, since: u64) {
    let its = &cx.model[Activity];
    // (one that it started since then is its own: the hook that says it came late)
    let before: Vec<_> = its.children(agent).filter(|child| its.starter(*child).is_some_and(|starter| starter.since < since)).collect();
    before.into_iter().for_each(|child| is_apart(cx, child));
    news::dropped(cx, agent);
    report::is_at(cx, agent, None);
}
/// It has nothing to do any more with whoever started it.
fn is_apart(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &mut cx.model[Activity];
    its.is_whose(agent, Whose::Apart);
    its.change(agent, |row| row.owes = false);
    is_left(cx, agent);
}

// ---- the world and the clock

/// Whose program ended meanwhile, `launch` says once there is a link to the holder.
pub(super) fn start(cx: &mut Cx<'_>) {
    let now = cx.now();
    let its = &mut cx.model[Activity];
    let all: Vec<_> = its.agents.iter().map(|(agent, row)| (*agent, row.clone())).collect();
    for (agent, row) in &all {
        let mut doing = Doing::new(activity::Activity::again(row.kept.clone(), both_clocks(now)), now);
        doing.until = matches!(row.program, Some(Program::Over(..))).then(|| now.mono.after(RESULT_WAIT));
        // (the clock can have begun anew with the machine)
        its.change(*agent, |row| row.kept = doing.activity.kept().clone());
        its.doing.insert(*agent, doing);
        let whose = if let Whose::Of(starter) = row.whose { Whose::Of(Starter { since: starter.since.min(now.mono.0), ..starter }) } else { row.whose };
        its.is_whose(*agent, whose);
    }
    // (now all are there. Of one of them this core can perhaps not read the row: then it isn't waited for)
    for (agent, _) in all {
        let is = its.state(agent, now.wall).expect("just made");
        its.change_doing(agent, |doing| doing.is = is);
    }
}
/// It has no terminal. So a domain above reads what it prints, and can still be at it when its program ends. From one in a
/// terminal nothing comes any more: its token ends with it, and its links with that. (So an integration waits for the answer to
/// a report with a result before it lets its program end.)
fn is_read_above(owner: &Owner) -> bool {
    !matches!(owner, Owner::Tab(_))
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let its = &cx.model[Activity];
    let whose = |child: &ChildKey| its.agents.iter().find(|(_, row)| row.program == Some(Program::Runs(*child))).map(|(agent, _)| *agent);
    if let Some(links::News::Went(link)) = news.of() {
        let gone: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.link == Some(*link)).map(|(agent, _)| *agent).collect();
        for agent in gone {
            cx.model[Activity].change_doing(agent, |doing| (doing.link, doing.interrupts) = (None, false));
            happens(cx, agent, Report::LinkLost);
        }
        return;
    }
    match news.of() {
        Some(launch::News::Over { child, owner, exit }) => {
            let Some(agent) = whose(child) else { return };
            let until = cx.now().mono.after(RESULT_WAIT);
            let its = &mut cx.model[Activity];
            let doing = its.doing.get(&agent).expect("it has both");
            if is_read_above(owner) && doing.waits() {
                its.change(agent, |row| row.program = Some(Program::Over(*child, *exit)));
                its.change_doing(agent, |doing| doing.until = Some(until));
            } else {
                settles(cx, agent, Report::Ended { exit: *exit }, true);
            }
        }
        Some(launch::News::Failed { child, owner, why }) if !is_read_above(owner) => {
            if let Some(agent) = whose(child) {
                never_ran(cx, agent, *child, why, true);
            }
        }
        _ => {}
    }
}
pub(super) fn next(its: &Activity, now: Now) -> Option<Moment> {
    let from_now = |at: Wall| now.mono.after(Duration::from_millis(at.ms().saturating_sub(now.wall.ms()).max(0).unsigned_abs()));
    its.doing.iter().flat_map(|(agent, doing)| [its.changes_at(*agent).map(from_now), doing.until]).flatten().min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let its = &cx.model[Activity];
    let changed: Vec<_> = its.doing.iter().map(|(agent, _)| *agent).filter(|agent| its.changes_at(*agent).is_some_and(|at| at <= now.wall)).collect();
    let late: Vec<_> = its.doing.iter().filter(|(_, doing)| doing.until.is_some_and(|until| until <= now.mono)).map(|(agent, _)| *agent).collect();
    changed.into_iter().for_each(|agent| looks(cx, agent));
    late.into_iter().for_each(|agent| reads_no_more(cx, agent));
}
pub(super) fn check(model: &Model) {
    let its = &model[Activity];
    assert!(its.agents.iter().map(|(agent, _)| agent).eq(its.doing.iter().map(|(agent, _)| agent)), "an agent has only one half of its record");
    // (that of a row which this core can't read stays, for one that can)
    assert!(its.results.iter().all(|(agent, _)| its.agents.get(agent).is_some() || its.agents.has_unread()), "there is a result of nobody");
    let mut tabs = std::collections::BTreeSet::new();
    for (agent, row) in its.agents.iter() {
        let doing = its.doing.get(agent).expect("just seen");
        assert_eq!(doing.activity.check(), Ok(()), "{agent}");
        assert_eq!(&row.kept, doing.activity.kept(), "the row of {agent} is old");
        // (time can run out for a prompt or for the two reports of a turn ending)
        let times = doing.activity.changes_at().map_or([doing.since; 2], |at| [Wall::at(at.ms() - 1), at]);
        assert!(times.into_iter().any(|at| its.state(*agent, at).as_ref() == Some(&doing.is)), "{agent} does something else than {:?}, and nobody was told", doing.is);
        assert_eq!(row.program.is_some(), doing.runs(), "{agent} is {:?}, and its program is {:?}", doing.is, row.program);
        assert_eq!(matches!(row.program, Some(Program::Over(..))), doing.until.is_some(), "{agent} is waited for, or isn't: {:?}", row.program);
        assert!(doing.link.is_none() || row.program.is_some(), "somebody speaks for {agent}, and it is over");
        assert!(doing.activity.has_result() || its.results.get(agent).is_none(), "the result of {agent} is an old one");
        assert!(row.known.tab.is_none_or(|tab| tabs.insert(tab)), "two agents are in one tab");
        assert!(!(row.whose == Whose::Apart && its.is_only_kept(*agent)), "{agent} is kept for nobody");
        assert!(row.program.is_none() || row.ended.is_none(), "{agent} has ended, and runs");
        assert!(row.stalled.is_none() || may_stand_still(&doing.is), "{agent} stands still, and is {:?}", doing.is);
        assert!(row.program.is_some() || doing.writes.is_none(), "whoever started {agent} was told that it ended, and its result is still being written");
    }
    let mut children = std::collections::BTreeMap::<AgentId, std::collections::BTreeSet<AgentId>>::new();
    for (agent, _) in its.agents.iter() {
        its.starter(*agent).into_iter().for_each(|starter| _ = children.entry(starter.agent).or_default().insert(*agent));
    }
    assert!(children.iter().eq(its.children.iter()), "whoever started them has others: {children:?}");
}

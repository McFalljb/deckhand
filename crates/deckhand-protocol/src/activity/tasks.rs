//! What an agent started, each with a beginning and an end. Hooks can bring either first, and twice.

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{At, HOOK_MAX, Lost, Odd, Outcome, WAITING_MAX, may_still_come};
use crate::{
    activity::{Exit, NewIds},
    agent::{SubagentAskedFact, TaskBeganFact, TaskKind, TaskRow},
    id::{AgentId, TaskId},
    text::{Line, Text, Wall},
};

/// So many ended tasks are remembered. One that runs is never forgotten.
pub const ENDED_MAX: usize = 32;
/// No agent runs more of its harness's own at once. What an integration says beyond that isn't believed.
pub const RUNNING_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Tasks {
    /// As they became known. Of two with one name the later one began later.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    all: Vec<Task>,
    /// Said by hooks that overtook the one that began it.
    #[serde(skip_serializing_if = "VecDeque::is_empty")]
    early: VecDeque<End>,
    /// When the newest list of all that runs was made, and the newest of what runs in the background.
    #[serde(skip_serializing_if = "Option::is_none")]
    listed: Option<At>,
    #[serde(skip_serializing_if = "Option::is_none")]
    in_background: Option<At>,
    #[serde(skip_serializing_if = "VecDeque::is_empty")]
    asked_for: VecDeque<Asked>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Task {
    name: Name,
    row: TaskRow,
    /// Without it, only a list has had it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    began: Option<u64>,
    /// It began once more, and nobody has said yet that it ended before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    again: Option<At>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<u64>,
    /// When the newest list was made that has it. A subagent that no list ever had can run in front of the turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listed: Option<At>,
    /// A subagent's, by which what was asked for finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_type: Option<Line>,
    /// Its own limit, and whether it may be quiet: another program does its work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<Wall>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    elsewhere: bool,
    /// When it last showed that something happens in it, and since when it was said to be quiet. (The first is asked anew.)
    #[serde(skip, default = "nobody_saw")]
    active: Wall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    told: Option<Wall>,
}
fn nobody_saw() -> Wall {
    Wall::at(0)
}
/// The harness's own names and the core's agents can't be taken for each other.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Name {
    Own(Line),
    Agent(AgentId),
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct End {
    pub name: Name,
    pub at: At,
    pub exit: Option<Exit>,
    pub outcome: Outcome,
    pub output: Option<Text>,
}
/// `used`: a subagent has the title.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Asked {
    fact: SubagentAskedFact,
    at: u64,
    used: bool,
}

impl At {
    pub fn no_later_than(self, clock: u64) -> Self {
        Self { clock: self.clock.min(clock), ..self }
    }
    /// Whether whoever spoke then can be one that didn't know yet of this end. **A clear end counts against a list that was
    /// made a little later and still has the task:** the hook that says a subagent stopped sends such a list right after
    /// it, and v1 didn't believe that one either. A list from 20 seconds later is believed again.
    fn may_miss(self, end: u64) -> bool {
        self.clock < end + if self.hook { HOOK_MAX } else { 0 }
    }
}

impl Tasks {
    pub fn rows(&self) -> impl Iterator<Item = (&TaskRow, Option<AgentId>)> {
        self.all.iter().map(|task| (&task.row, if let Name::Agent(agent) = task.name { Some(agent) } else { None }))
    }
    pub fn child(&self, agent: AgentId) -> Option<TaskId> {
        self.all.iter().find(|task| task.name == Name::Agent(agent) && task.is_open()).map(|task| task.row.task)
    }

    /// What nobody would say again, and what a hook that is on its way can still speak of. (What a task printed can be long, and
    /// whoever had to be told it has been.) `over`: when the program ended. What was lost with it is still a warning.
    pub fn kept(&self, now: u64, over: Option<u64>) -> Self {
        let kept = self.all.iter().filter(|task| task.ended.is_none_or(|ended| may_still_come(ended, now) || Some(ended) == over));
        // (over a link nothing comes late, so there the time of a list makes no difference)
        let recent = |list: Option<At>| list.filter(|list| list.hook && may_still_come(list.clock, now));
        let small = |task: &Task| {
            let TaskRow { task: id, kind, title, started, ended, exit, outcome, last_output: _ } = &task.row;
            let row = TaskRow { task: *id, kind: *kind, title: title.clone(), started: *started, ended: *ended, exit: *exit, outcome: outcome.clone(), last_output: None };
            // (that a list had it once is all that matters later, and only of a subagent)
            let listed = recent(task.listed).or(task.listed.filter(|_| task.row.kind == TaskKind::Subagent).map(|_| At { clock: 0, wall: nobody_saw(), hook: false }));
            Task { row, name: task.name.clone(), agent_type: task.agent_type.clone(), active: nobody_saw(), listed, ..*task }
        };
        Self { all: kept.map(small).collect(), early: self.early.clone(), listed: recent(self.listed), in_background: recent(self.in_background), asked_for: self.asked_for.clone() }
    }
    /// The same tasks go on, as of `now`: nobody saw whether something happened in them meanwhile.
    pub fn again(self, now: At) -> Self {
        let no_later = |clock: u64| clock.min(now.clock);
        let mut again = Self {
            all: vec![],
            early: self.early.into_iter().map(|end| End { at: end.at.no_later_than(now.clock), ..end }).take(WAITING_MAX).collect(),
            listed: self.listed.map(|at| at.no_later_than(now.clock)),
            in_background: self.in_background.map(|at| at.no_later_than(now.clock)),
            asked_for: self.asked_for.into_iter().map(|asked| Asked { at: no_later(asked.at), ..asked }).take(WAITING_MAX).collect(),
        };
        for task in self.all {
            // (what can't be is left out, whoever wrote it)
            let is_there = |there: &Task| there.row.task == task.row.task || there.name == task.name && there.ended.is_none() && task.ended.is_none();
            if again.all.len() < RUNNING_MAX + ENDED_MAX && !again.all.iter().any(is_there) && task.ended.is_some() == task.row.ended.is_some() && (task.ended.is_some() || task.row.outcome.is_none())
            {
                // (a stall that was told isn't told again for the core's sake)
                let active = task.told.unwrap_or(now.wall);
                let [begins, listed] = [task.again, task.listed].map(|at| at.map(|at| at.no_later_than(now.clock)));
                again.all.push(Task { began: task.began.map(no_later), again: begins, ended: task.ended.map(no_later), listed, active, ..task });
            }
        }
        again
    }

    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> Option<Wall> {
        let task = self.all.iter_mut().find(|there| there.row.task == task && there.ended.is_none())?;
        let since = task.active.max(computed);
        let quiet = now.ms().saturating_sub(since.ms()) >= quiet_ms.into() && task.until.is_none_or(|until| now >= until);
        let stalled = quiet && task.row.kind.holds() && !task.elsewhere && task.told.is_none_or(|told| told < since);
        stalled.then(|| *task.told.insert(since))
    }

    /// A subagent is asked for and has no name yet. Which one it becomes nobody says: the first of its type that has no
    /// title, whichever of the two hooks comes first.
    pub fn asked(&mut self, at: At, fact: SubagentAskedFact) {
        if self.asked_for.iter().any(|there| there.at == at.clock && there.fact == fact) {
            return;
        }
        let unnamed = |task: &&mut Task| task.row.kind == TaskKind::Subagent && task.ended.is_none() && task.agent_type.as_ref() == Some(&fact.agent_type);
        let task = self.all.iter_mut().rfind(unnamed);
        let used = task.is_some();
        if let Some(task) = task {
            (task.row.title, task.agent_type) = (fact.title.clone(), None);
        }
        keep(&mut self.asked_for, Asked { fact, at: at.clock, used });
    }

    /// Something happens in it.
    pub fn output(&mut self, at: At, name: &Name) -> Result<(), Odd> {
        let task = self.all.iter_mut().rfind(|task| task.name == *name).ok_or(Odd::Unknown)?;
        if task.ended.is_some() {
            return Err(Odd::Ended);
        }
        task.active = task.active.max(at.wall);
        Ok(())
    }

    /// Everything of the harness's own that runs, or that runs in the `background`. What isn't there has ended, and nobody said
    /// how.
    pub fn list(&mut self, at: At, running: &[TaskBeganFact], background: bool, ids: &mut impl NewIds) -> Vec<TaskRow> {
        let last = if background { &mut self.in_background } else { &mut self.listed };
        *last = last.filter(|last| at.clock < last.clock).or(Some(at));
        for task in running {
            let named = Name::Own(task.task.clone());
            let there = self.all.iter_mut().find(|task| task.name == named && task.is_meant(at, true));
            there.into_iter().for_each(|there| there.is_listed(at));
        }
        // (first what ended: it makes room)
        let mut done = self.end_missing();
        for task in running {
            done.extend(self.runs(at, Name::Own(task.task.clone()), &task.title, Some((task, true)), ids).unwrap_or_default());
        }
        done
    }
    /// What the newest list of either kind should have had, and hasn't.
    fn end_missing(&mut self) -> Vec<TaskRow> {
        let mut lists = [(self.listed, false), (self.in_background, true)];
        lists.sort_by_key(|(at, _)| at.map(|at| at.clock));
        let missing = lists.into_iter().filter_map(|(at, background)| Some((at?, background)));
        missing.flat_map(|(at, background)| self.end_all(at, None, |task| task.is_missing(at, background))).collect()
    }

    /// Something runs. `own`: as the harness said it, and whether only a list of what runs has it.
    pub fn runs(&mut self, at: At, name: Name, title: &Line, own: Option<(&TaskBeganFact, bool)>, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        let listed = own.is_some_and(|(_, listed)| listed);
        if let Some(there) = self.all.iter_mut().find(|task| task.name == name && task.is_meant(at, listed)) {
            if there.ended.is_some() || listed && there.began.is_some() {
                // (what was told of one that ended stays)
            } else if there.began.is_none() {
                (there.began, there.row.started) = ((!listed).then_some(at.clock), there.row.started.min(at.wall));
            } else if !at.hook {
                return Err(Odd::Started);
            } else if there.last_began() < Some(at.clock) {
                there.again = Some(at);
            }
            return Ok(vec![]);
        }
        if own.is_some() && self.all.iter().filter(|task| task.runs_in_it()).count() >= RUNNING_MAX {
            return Err(Odd::TooMany);
        }
        let own = own.map(|(task, _)| task);
        let (kind, mut agent_type) = own.map_or((TaskKind::Subagent, None), |task| (task.kind, task.agent_type.clone()));
        let asked = self.asked_for.iter_mut().find(|asked| !asked.used && kind == TaskKind::Subagent && agent_type.as_ref() == Some(&asked.fact.agent_type));
        let title = asked.map_or(title, |asked| {
            (asked.used, agent_type) = (true, None);
            &asked.fact.title
        });
        let row = TaskRow { task: name.new_id(ids), kind, title: title.clone(), started: at.wall, ended: None, exit: None, outcome: None, last_output: None };
        let until = own.and_then(|task| task.timeout_ms).map(|ms| Wall::at(at.wall.ms().saturating_add_unsigned(ms.get())));
        let elsewhere = own.is_some_and(|task| task.elsewhere == Some(true));
        let began = (!listed).then_some(at.clock);
        self.all.push(Task { name: name.clone(), row, began, again: None, ended: None, listed: listed.then_some(at), agent_type, until, elsewhere, active: at.wall, told: None });
        // Its end was faster, or that of one before it, whose beginning is still on its way.
        let early = self.early.iter().enumerate().filter(|(_, end)| end.name == name && at.clock < end.at.clock + HOOK_MAX);
        let early = early.min_by_key(|(_, end)| (end.at.clock < at.clock, end.at.clock)).map(|(i, _)| i);
        let mut done = early.and_then(|i| self.early.remove(i)).and_then(|end| self.end(end, ids).ok()).unwrap_or_default();
        // Or it isn't in a list that was made since.
        done.extend(self.end_missing());
        Ok(done)
    }

    /// Something ended, and it is known how.
    pub fn end(&mut self, end: End, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        let clock = end.at.clock;
        let named = |task: &Task| task.name == end.name;
        let there = match self.all.iter().rposition(|task| named(task) && task.began <= Some(clock)) {
            Some(there) => there,
            // It is one before those that are known.
            None if let Some(later) = self.all.iter().position(named) => {
                let before = self.all[later].another(None, end.at, ids);
                self.all.insert(later, before);
                later
            }
            None => return self.keep_early(end, Odd::Unknown),
        };
        let task = &mut self.all[there];
        if !task.is_open() || task.ended.is_some() && matches!(end.outcome, Outcome::Lost(_)) {
            // (perhaps it began once more, and this is the end of that)
            return if task.ended < Some(clock) { self.keep_early(end, Odd::Ended) } else { Err(Odd::Ended) };
        }
        if task.ended.is_none_or(|ended| clock < ended) {
            (task.ended, task.row.ended, task.row.started) = (Some(clock), Some(end.at.wall), task.row.started.min(end.at.wall));
        }
        (task.row.exit, task.row.outcome, task.row.last_output) = (end.exit, Some(end.outcome), end.output);
        let done = vec![task.row.clone()];
        // It began again since. Whoever waits for its id waits for the one that ended.
        if let Some(again) = task.again.take().filter(|again| again.clock > clock) {
            let next = self.all[there].another(Some(again.clock), again, ids);
            self.all.push(next);
        }
        Ok(done)
    }
    /// What it ends may still come, if a hook said it.
    fn keep_early(&mut self, end: End, why: Odd) -> Result<Vec<TaskRow>, Odd> {
        if end.at.hook && !self.early.iter().any(|there| there.name == end.name && there.at.clock == end.at.clock) {
            keep(&mut self.early, end);
        }
        Err(why)
    }

    /// The program that all of it ran in is gone.
    pub fn lose(&mut self, at: At) -> Vec<TaskRow> {
        self.end_all(at, Some(&Outcome::Lost(Lost {})), |task| task.ended.is_none())
    }
    /// What was lost then, and whether that is an agent of its own.
    pub fn lost(&self, at: u64) -> impl Iterator<Item = (&TaskRow, bool)> {
        let lost = self.all.iter().filter(move |task| task.ended == Some(at) && matches!(task.row.outcome, Some(Outcome::Lost(_))));
        lost.map(|task| (&task.row, matches!(task.name, Name::Agent(_))))
    }
    fn end_all(&mut self, at: At, outcome: Option<&Outcome>, which: impl Fn(&Task) -> bool) -> Vec<TaskRow> {
        let these = self.all.iter_mut().filter(|task| which(task));
        these
            .map(|task| {
                (task.again, task.ended, task.row.ended, task.row.outcome) = (None, Some(at.clock), Some(at.wall), outcome.cloned());
                task.row.clone()
            })
            .collect()
    }

    /// Lets go of what ended long ago. Not while a hook can still speak of it: it would begin again.
    pub fn forget(&mut self, now: u64) {
        let mut over = self.all.iter().filter(|task| task.ended.is_some()).count().saturating_sub(ENDED_MAX);
        self.all.retain(|task| {
            let goes = over > 0 && task.ended.is_some_and(|ended| over > RUNNING_MAX || !may_still_come(ended, now));
            over -= usize::from(goes);
            !goes
        });
        self.early.retain(|end| may_still_come(end.at.clock, now));
        self.asked_for.retain(|asked| may_still_come(asked.at, now));
    }
    /// The program that ran these is gone, and another takes its place, which uses the same names anew. The agents go on. What was
    /// lost.
    pub fn another_run(&mut self, at: At) -> Vec<TaskRow> {
        let lost = self.end_all(at, Some(&Outcome::Lost(Lost {})), Task::runs_in_it);
        *self = Self { all: std::mem::take(&mut self.all).into_iter().filter(|task| task.ended.is_none()).collect(), ..Self::default() };
        lost
    }
    /// Another conversation began then. Of the one before is left what it still runs by a list that was made since.
    pub fn anew(&mut self, since: u64) {
        let is_since = |at: &At| at.clock >= since;
        self.all.retain(|task| task.last_began() >= Some(since) || task.runs_in_it() && task.listed.as_ref().is_some_and(is_since));
        self.early.retain(|end| end.at.clock >= since);
        self.asked_for.retain(|asked| asked.at >= since);
        (self.listed, self.in_background) = (self.listed.filter(is_since), self.in_background.filter(is_since));
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let (all, running) = (&self.all, |task: &Task| task.ended.is_none());
        let runs: Vec<_> = all.iter().filter(|task| running(task)).map(|task| &task.name).collect();
        let rules = [
            (all.iter().map(|task| task.row.task).collect::<BTreeSet<_>>().len() < all.len(), "two tasks have the same id"),
            ((0..runs.len()).any(|i| runs[..i].contains(&runs[i])), "one task runs twice"),
            (all.iter().any(|task| task.row.outcome.is_some() && running(task)), "a task has an outcome and runs"),
            (all.iter().any(|task| task.row.ended.is_some() == running(task)), "a task ended by one clock only"),
            (all.iter().filter(|task| task.runs_in_it()).count() > RUNNING_MAX, "it runs more than there can be"),
            (all.iter().filter(|task| !running(task)).count() > RUNNING_MAX + ENDED_MAX || self.early.len().max(self.asked_for.len()) > WAITING_MAX, "it grew too large"),
        ];
        rules.iter().find(|(broken, _)| *broken).map_or(Ok(()), |(_, rule)| Err(*rule))
    }
}

/// The oldest makes room.
fn keep<T>(these: &mut VecDeque<T>, one: T) {
    if these.len() >= WAITING_MAX {
        these.pop_front();
    }
    these.push_back(one);
}

impl Task {
    /// Whether somebody who says at that moment that one of its name runs means this one: the first that hadn't ended by then.
    fn is_meant(&self, at: At, by_list: bool) -> bool {
        self.ended.is_none_or(|ended| at.clock <= ended || by_list && self.row.outcome.is_some() && at.may_miss(ended))
    }
    fn is_listed(&mut self, at: At) {
        self.listed = self.listed.filter(|listed| at.clock < listed.clock).or(Some(at));
    }
    /// A list that was made then should have had it. (A subagent that no list had can run in front of the turn, so one of the
    /// background says nothing of it.) That it ended before its program did, a list from before that can still say.
    fn is_missing(&self, at: At, background: bool) -> bool {
        let own = matches!(self.name, Name::Own(_)) && !(background && self.row.kind == TaskKind::Subagent && self.listed.is_none());
        let ran = self.last_began() <= Some(at.clock) && self.listed.is_none_or(|listed| listed.clock < at.clock);
        own && ran && self.is_open() && self.ended.is_none_or(|ended| at.clock < ended && self.row.outcome.is_some())
    }
    /// It runs in the agent's own program.
    fn runs_in_it(&self) -> bool {
        self.ended.is_none() && matches!(self.name, Name::Own(_))
    }
    /// What was only lost, or only missing from a list, can still say how it ended.
    fn is_open(&self) -> bool {
        matches!(self.row.outcome, None | Some(Outcome::Lost(_)))
    }
    fn last_began(&self) -> Option<u64> {
        self.again.map(|again| again.clock).or(self.began)
    }
    /// Another run of the same name.
    fn another(&self, began: Option<u64>, at: At, ids: &mut impl NewIds) -> Self {
        let row = TaskRow { task: self.name.new_id(ids), started: at.wall, ended: None, exit: None, outcome: None, last_output: None, ..self.row.clone() };
        let listed = self.listed.filter(|listed| Some(listed.clock) >= began);
        Self { row, began, again: None, ended: None, listed, active: at.wall, told: None, ..self.clone() }
    }
}
impl Name {
    fn new_id(&self, ids: &mut impl NewIds) -> TaskId {
        match self {
            Self::Own(name) => ids.task(name),
            Self::Agent(agent) => ids.task(&Line::cleaned(&agent.to_string())),
        }
    }
}

//! What an agent started, each with a beginning and an end. Hooks can bring either first, and twice.

use std::collections::{BTreeSet, VecDeque};

use super::{At, HOOK_MAX, Lost, Odd, Outcome, WAITING_MAX};
use crate::{
    activity::{Exit, NewIds},
    agent::{SubagentAskedFact, TaskBeganFact, TaskKind, TaskRow},
    id::{AgentId, TaskId},
    text::{Line, Text, Wall},
};

/// So many ended tasks are remembered. One that runs is never forgotten.
pub const ENDED_MAX: usize = 32;
/// No agent runs more at once. What an integration says beyond that isn't believed.
pub const RUNNING_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Tasks {
    /// As they became known. Of two with one name the later one began later.
    all: Vec<Task>,
    /// Said by hooks that overtook the one that began it.
    early: VecDeque<End>,
    /// When the newest list of all that runs was made.
    listed: Option<At>,
    asked_for: VecDeque<Asked>,
}

/// A task that runs, as it is stored: what nobody would say again.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(super) struct KeptTask {
    task: TaskId,
    name: Name,
    kind: TaskKind,
    title: Line,
    started: Wall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    began: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_type: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<Wall>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    elsewhere: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    told: Option<Wall>,
}

#[derive(Debug, Clone, PartialEq)]
struct Task {
    name: Name,
    row: TaskRow,
    /// Without it, only a list has had it.
    began: Option<u64>,
    /// It began once more, and nobody has said yet that it ended before.
    again: Option<At>,
    ended: Option<u64>,
    /// A subagent's, by which what was asked for finds it.
    agent_type: Option<Line>,
    /// Its own limit, and whether it may be quiet: another program does its work.
    until: Option<Wall>,
    elsewhere: bool,
    /// When it last showed that something happens in it, and since when it was said to be quiet.
    active: Wall,
    told: Option<Wall>,
}
/// The harness's own names and the core's agents can't be taken for each other.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Name {
    Own(Line),
    Agent(AgentId),
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct End {
    pub name: Name,
    pub at: At,
    pub exit: Option<Exit>,
    pub outcome: Outcome,
    pub output: Option<Text>,
}
/// `used`: a subagent has the title.
#[derive(Debug, Clone, PartialEq)]
struct Asked {
    fact: SubagentAskedFact,
    at: u64,
    used: bool,
}

impl At {
    /// Whether whoever spoke then can be one that didn't know yet of this end. **A clear end counts against a list that was
    /// made a little later and still has the task:** the hook that says a subagent stopped sends such a list right after
    /// it, and v1 didn't believe that one either. A list from 20 seconds later is believed again.
    fn may_miss(self, end: u64) -> bool {
        self.clock < end + if self.hook { HOOK_MAX } else { 0 }
    }
}

impl Tasks {
    pub fn rows(&self) -> impl Iterator<Item = &TaskRow> {
        self.all.iter().map(|task| &task.row)
    }
    pub fn child(&self, agent: AgentId) -> Option<TaskId> {
        self.all.iter().find(|task| task.name == Name::Agent(agent) && task.ended.is_none()).map(|task| task.row.task)
    }

    /// All that runs. How it stands is asked anew.
    pub fn kept(&self) -> Vec<KeptTask> {
        let running = self.all.iter().filter(|task| task.ended.is_none());
        running
            .map(|Task { name, row, began, agent_type, until, elsewhere, told, .. }| {
                let (name, agent_type) = (name.clone(), agent_type.clone());
                KeptTask { task: row.task, name, kind: row.kind, title: row.title.clone(), started: row.started, began: *began, agent_type, until: *until, elsewhere: *elsewhere, told: *told }
            })
            .collect()
    }
    /// The same tasks go on, as of `now`: nobody saw whether something happened in them meanwhile.
    pub fn again(kept: Vec<KeptTask>, now: At) -> Self {
        let mut again = Self::default();
        for KeptTask { task, name, kind, title, started, began, agent_type, until, elsewhere, told } in kept {
            // (what can't be is left out, whoever wrote it)
            if again.all.len() < RUNNING_MAX && !again.all.iter().any(|there| there.name == name || there.row.task == task) {
                let row = TaskRow { task, kind, title, started, ended: None, exit: None, outcome: None, last_output: None };
                // (a stall that was told isn't told again for the core's sake)
                let active = told.unwrap_or(now.wall);
                again.all.push(Task { name, row, began: began.map(|began| began.min(now.clock)), again: None, ended: None, agent_type, until, elsewhere, active, told });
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

    /// Everything of the harness's own that runs. What isn't there has ended, and nobody said how.
    pub fn list(&mut self, at: At, running: &[TaskBeganFact], ids: &mut impl NewIds) -> Vec<TaskRow> {
        let mut done = vec![];
        if self.listed.is_none_or(|listed| at.clock >= listed.clock) {
            self.listed = Some(at);
            let gone = |name: &Name| matches!(name, Name::Own(name) if !running.iter().any(|there| there.task == *name));
            done = self.end_all(at, None, |task| task.is_open() && task.ended.is_none_or(|ended| ended > at.clock) && task.last_began() <= Some(at.clock) && gone(&task.name));
        }
        // (too many are no reason to keep back what ended)
        for task in running {
            done.extend(self.runs(at, Name::Own(task.task.clone()), &task.title, Some((task, true)), ids).unwrap_or_default());
        }
        done
    }

    /// Something runs. `own`: as the harness said it, and whether only a list of what runs has it.
    pub fn runs(&mut self, at: At, name: Name, title: &Line, own: Option<(&TaskBeganFact, bool)>, ids: &mut impl NewIds) -> Result<Vec<TaskRow>, Odd> {
        let listed = own.is_some_and(|(_, listed)| listed);
        // The first that hadn't ended by then is the one this speaks of.
        let speaks_of = |task: &Task| task.ended.is_none_or(|ended| at.clock <= ended || listed && task.row.outcome.is_some() && at.may_miss(ended));
        if let Some(there) = self.all.iter_mut().find(|task| task.name == name && speaks_of(task)) {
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
        if self.all.iter().filter(|task| task.ended.is_none()).count() >= RUNNING_MAX {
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
        self.all.push(Task { name: name.clone(), row, began, again: None, ended: None, agent_type, until, elsewhere, active: at.wall, told: None });
        // Its end was faster, or that of one before it, whose beginning is still on its way.
        let early = self.early.iter().enumerate().filter(|(_, end)| end.name == name && at.clock < end.at.clock + HOOK_MAX);
        let early = early.min_by_key(|(_, end)| (end.at.clock < at.clock, end.at.clock)).map(|(i, _)| i);
        let mut done = early.and_then(|i| self.early.remove(i)).and_then(|end| self.end(end, ids).ok()).unwrap_or_default();
        // Or it isn't in a list that was made since.
        if let Some(listed) = self.listed.filter(|listed| at.clock < listed.clock) {
            done.extend(self.end_all(listed, None, |task| task.ended.is_none() && task.name == name));
        }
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
            let goes = over > 0 && task.ended.is_some_and(|ended| over > RUNNING_MAX || ended + HOOK_MAX < now);
            over -= usize::from(goes);
            !goes
        });
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let (all, running) = (&self.all, |task: &Task| task.ended.is_none());
        let runs: Vec<_> = all.iter().filter(|task| running(task)).map(|task| &task.name).collect();
        let rules = [
            (all.iter().map(|task| task.row.task).collect::<BTreeSet<_>>().len() < all.len(), "two tasks have the same id"),
            ((0..runs.len()).any(|i| runs[..i].contains(&runs[i])), "one task runs twice"),
            (all.iter().any(|task| task.row.outcome.is_some() && running(task)), "a task has an outcome and runs"),
            (all.iter().any(|task| task.row.ended.is_some() == running(task)), "a task ended by one clock only"),
            (all.len() > 2 * RUNNING_MAX + ENDED_MAX || self.early.len().max(self.asked_for.len()) > WAITING_MAX, "it grew too large"),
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
        Self { row, began, again: None, ended: None, active: at.wall, told: None, ..self.clone() }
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

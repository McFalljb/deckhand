//! What an agent's harness runs, by the names that it uses. Hooks bring what is said of a task in any order, and twice.
//!
//! **Whether a task runs is worked out from the newest word of each kind** (`Tasks::runs`), never from what was known before: so it is
//! the same in whichever order the words came. Only what everybody was told of it, its row, has a history.
//!
//! If two words are of the same moment, it is as if they had come in this order: a list without it, a list with it, its beginning,
//! its end. So with an end it has ended, else with a beginning or a list that has it it runs, and a subagent that began then is in
//! front of the turn.

use std::collections::{BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};

use super::{At, HOOK_MAX, HOOK_MAX_MS, Lost, Outcome, WAITING_MAX, may_still_come};
use crate::{
    activity::{Exit, NewIds},
    agent::{SubagentAskedFact, TaskBeganFact, TaskKind, TaskRow},
    id::TaskId,
    text::{Line, Text, Wall},
};

/// So many ended tasks are remembered. One that runs is never forgotten.
pub const ENDED_MAX: usize = 32;
/// No agent runs more of its harness's own at once. What an integration says beyond that isn't believed.
pub const RUNNING_MAX: usize = 512;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Tasks {
    /// As they became known. Of several with one name the last is the one that is spoken of: the others are over, and only shown.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    all: Vec<Task>,
    /// The newest list of all that runs, and the newest of any kind. (Of a link's nothing stays: there nothing comes late.)
    #[serde(skip_serializing_if = "Option::is_none")]
    full: Option<At>,
    #[serde(skip_serializing_if = "Option::is_none")]
    any: Option<At>,
    #[serde(skip_serializing_if = "VecDeque::is_empty")]
    asked_for: VecDeque<Asked>,
    /// An end of a turn without a list: only unconfirmed launches from that turn go.
    #[serde(skip_serializing_if = "Option::is_none")]
    unconfirmed: Option<At>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Task {
    /// By which its harness knows it.
    name: Line,
    /// A launch whose name in lists differs. Bound once by its adapter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listed_as: Option<Line>,
    /// The newest moment at which it began, and of a hook's list that has it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    began: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    listed: Option<u64>,
    /// The newest end that says how.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<At>,
    /// As everybody was told it, but for what it gave: that is large, and whoever is told that it ended has it. None, if it had ended
    /// before anybody heard that it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    row: Option<TaskRow>,
    /// A subagent's, by which what was asked for finds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_type: Option<Line>,
    /// Its own limit, and whether it may be quiet: another program does its work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    until: Option<Wall>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    elsewhere: bool,
    #[serde(skip)]
    active: Active,
}
/// When it last showed that something happens in it. Every line that it prints does, so this isn't stored, and makes no other row of it.
/// `matched`: when it printed what its agent watches for, by each hook that can still come a second time.
#[derive(Debug, Clone)]
struct Active {
    at: Wall,
    matched: Vec<u64>,
}
impl Active {
    fn since(at: Wall) -> Self {
        Self { at, matched: vec![] }
    }
}
impl Default for Active {
    fn default() -> Self {
        Self::since(Wall::at(0))
    }
}
impl PartialEq for Active {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct End {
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

impl Tasks {
    /// **The only place that says whether one runs.** A clear end is its last word until it begins again. (A list counts against that
    /// from 20 s later on: the hook that says a subagent stopped sends one right after it that still has it, and v1 didn't believe that
    /// one, either. Over a link nothing comes late, so there it counts at once.) And the newest lists have it, or are older.
    fn runs(&self, task: &Task, kind: TaskKind) -> bool {
        let is_last = |end: At| task.began <= Some(end.clock) && task.listed < Some(end.clock + if end.hook { HOOK_MAX } else { 0 });
        !task.ended.is_some_and(is_last) && self.gone(task, kind).is_none()
    }
    /// The list that should have it, and hasn't. One of the background says nothing of a subagent that no list had since it began: that
    /// can run in front of the turn.
    fn gone(&self, task: &Task, kind: TaskKind) -> Option<At> {
        let in_front = kind == TaskKind::Subagent && task.listed <= task.began;
        let unconfirmed = self.unconfirmed.filter(|_| kind == TaskKind::Command && task.listed < task.began);
        let lists = [self.full, self.any.filter(|_| !in_front), unconfirmed].into_iter().flatten();
        lists.into_iter().find(|list| task.began.max(task.listed) < Some(list.clock))
    }

    pub fn rows(&self) -> impl Iterator<Item = &TaskRow> {
        self.all.iter().filter_map(|task| task.row.as_ref())
    }
    pub fn named_rows(&self) -> impl Iterator<Item = (&Line, Option<&Line>, &TaskRow)> {
        self.all.iter().filter_map(|task| Some((&task.name, task.listed_as.as_ref().or(task.listed.map(|_| &task.name)), task.row.as_ref()?)))
    }
    pub fn bind(&mut self, launch: &Line, alias: &Line) {
        if let Some(task) = self.all.iter_mut().find(|it| it.name == *launch && it.is_open() && it.listed_as.is_none()) {
            task.listed_as = Some(alias.clone());
        }
    }
    pub fn unconfirmed(&mut self, at: At) -> Vec<TaskRow> {
        if self.unconfirmed.is_none_or(|last| at.clock > last.clock) {
            self.unconfirmed = Some(at);
        }
        self.close()
    }
    /// The one that is spoken of by that name.
    fn named(&mut self, name: &Line) -> &mut Task {
        let there = self.all.iter().rposition(|task| task.name == *name).unwrap_or_else(|| {
            self.all.push(Task { name: name.clone(), listed_as: None, began: None, listed: None, ended: None, row: None, agent_type: None, until: None, elsewhere: false, active: Active::default() });
            self.all.len() - 1
        });
        &mut self.all[there]
    }

    /// It began then. If it is over by now, by its end or by a list that was made since, it is never shown.
    pub fn begins(&mut self, at: At, says: &TaskBeganFact, native_subagents: bool, ids: &mut impl NewIds) {
        let before_full = self.full.is_some_and(|list| list.clock > at.clock);
        let task = self.named(&says.task);
        if task.began < Some(at.clock) {
            task.began = Some(at.clock);
            // A background snapshot can overtake a native start. Once known, the native
            // agent is in front of the turn and only its own end can finish it.
            if native_subagents
                && says.kind == TaskKind::Subagent
                && task.row.as_ref().is_some_and(|row| row.ended.is_none() && row.kind == TaskKind::Subagent)
                && !before_full
                && task.ended.is_none_or(|end| end.clock < at.clock)
            {
                task.listed = None;
            }
            task.row.iter_mut().filter(|row| row.ended.is_none()).for_each(|row| row.started = at.wall);
        }
        self.shows(at, says, ids);
    }
    /// All that runs, or all that runs in the `background`. What isn't there has ended, and nobody said how.
    pub fn list(&mut self, at: At, running: &[TaskBeganFact], background: bool, cut: bool, ids: &mut impl NewIds) -> Vec<TaskRow> {
        let lists = [(!cut).then_some(&mut self.any), (!cut && !background).then_some(&mut self.full)];
        lists.into_iter().flatten().for_each(|last| *last = last.filter(|last| at.clock <= last.clock).or(Some(at)));
        for says in running {
            let task = self.named(&says.task);
            task.listed = task.listed.max(Some(at.clock));
        }
        // (first what ended: it makes room)
        let ended = self.close();
        running.iter().for_each(|says| self.shows(at, says, ids));
        if !at.hook && !cut {
            self.no_hook_comes();
        }
        ended
    }
    /// What is said from now on is newer than all of this. So what is open runs, and no list has to be remembered, but that it had a
    /// subagent: that one isn't in front of the turn.
    pub fn no_hook_comes(&mut self) {
        (self.full, self.any, self.unconfirmed) = (None, None, None);
        self.all.retain(|task| task.row.is_some());
        for task in &mut self.all {
            let is_open = task.is_open();
            task.ended = task.ended.filter(|_| !is_open);
            let is_behind = task.listed > task.began && task.row.as_ref().is_some_and(|row| row.kind == TaskKind::Subagent);
            (task.began, task.listed) = if is_behind { (None, Some(0)) } else { (task.began, None) };
        }
    }
    /// It gets a row if it runs and has none that is open. What was told of one before it stays.
    fn shows(&mut self, at: At, says: &TaskBeganFact, ids: &mut impl NewIds) {
        let there = self.all.iter().rposition(|task| task.name == says.task).expect("a word on it was just heard");
        if self.all[there].is_open() || !self.runs(&self.all[there], says.kind) || self.all.iter().filter(|task| task.is_open()).count() >= RUNNING_MAX {
            return;
        }
        let mut agent_type = says.agent_type.clone().filter(|_| says.kind == TaskKind::Subagent);
        let asked = self.asked_for.iter_mut().find(|asked| !asked.used && agent_type.as_ref() == Some(&asked.fact.agent_type));
        let title = asked.map_or(&says.title, |asked| {
            (asked.used, agent_type) = (true, None);
            &asked.fact.title
        });
        let row =
            TaskRow { task: ids.task(&says.task), kind: says.kind, title: title.clone(), started: at.wall, ended: None, exit: None, outcome: None, last_output: None, agent: None, stalled: None };
        let until = says.timeout_ms.map(|ms| Wall::at(at.wall.ms().saturating_add_unsigned(ms.get())));
        let mut before = self.all[there].clone();
        let is_first = before.row.is_none();
        if !is_first && before.listed_as.is_some() && before.began > before.listed {
            // A reused launch name is no confirmation of this task.
            before.listed_as = None;
            before.listed = None;
        }
        let task = Task { row: Some(row), agent_type, until, elsewhere: says.elsewhere == Some(true), active: Active::since(at.wall), ..before };
        if is_first { self.all[there] = task } else { self.all.push(task) }
    }
    /// What a list says is gone.
    fn close(&mut self) -> Vec<TaskRow> {
        let open = self.all.iter().enumerate().filter_map(|(i, task)| Some((i, task.row.as_ref().filter(|row| row.ended.is_none())?.kind)));
        let gone: Vec<_> = open.filter_map(|(i, kind)| Some((i, self.gone(&self.all[i], kind)?))).collect();
        gone.into_iter().filter_map(|(i, list)| self.all[i].ends(list.wall, None)).collect()
    }
    /// It ended, and it is known how. What is to be told of that: the first end that says how, and nothing of one that never showed.
    pub fn end(&mut self, name: &Line, end: End) -> Option<TaskRow> {
        let at = end.at;
        let task = self.named(name);
        task.ended = task.ended.filter(|last| at.clock <= last.clock).or(Some(at));
        let (kind, was_told) = task.row.as_ref().map(|row| (row.kind, row.outcome.is_some()))?;
        let is_its = !was_told && task.began <= Some(at.clock);
        let task = task.clone();
        let is_over = is_its && (!task.is_open() || !self.runs(&task, kind));
        is_over.then(|| self.named(name).ends(at.wall, Some(end)))?
    }

    /// Something happens in it. Its row, if everybody was told of it: a line that was printed at the end can come after that. Not if it is
    /// what its agent watches for (`matched`) and this very hook has said so before.
    pub fn output(&mut self, at: At, name: &Line, matched: bool) -> Option<&TaskRow> {
        let Task { active, row, .. } = self.all.iter_mut().rfind(|task| task.name == *name)?;
        active.at = active.at.max(at.wall);
        row.iter_mut().for_each(|row| row.stalled = None);
        let again = matched && active.matched.contains(&at.clock);
        if at.hook && matched && !again {
            active.matched.retain(|before| may_still_come(*before, at.clock));
            active.matched.push(at.clock);
        }
        row.as_ref().filter(|_| !again)
    }
    /// That of the one that runs by this name.
    pub fn id(&self, name: &Line) -> Option<TaskId> {
        self.all.iter().rfind(|task| task.name == *name && task.is_open())?.row.as_ref().map(|row| row.task)
    }
    pub fn stalled(&mut self, task: TaskId, computed: Wall, now: Wall, quiet_ms: u32) -> Option<Wall> {
        let task = self.all.iter_mut().find(|there| there.is_open() && there.row.as_ref().is_some_and(|row| row.task == task))?;
        let since = task.active.at.max(computed);
        let quiet = now.ms().saturating_sub(since.ms()) >= quiet_ms.into() && task.until.is_none_or(|until| now >= until);
        let row = task.row.as_mut()?;
        // (what it did since is kept by this: whoever has seen it can be gone by the next time)
        row.stalled = row.stalled.filter(|told| *told >= since);
        let stalled = quiet && row.kind.holds() && !task.elsewhere && row.stalled.is_none();
        stalled.then(|| *row.stalled.insert(since))
    }
    /// Since when nothing happened in it, or its own limit is over: `None` if it may be quiet for as long as it likes, or doesn't run.
    pub fn quiet_since(&self, task: TaskId) -> Option<Wall> {
        let task = self.all.iter().find(|there| there.is_open() && there.row.as_ref().is_some_and(|row| row.task == task))?;
        (task.row.as_ref()?.kind.holds() && !task.elsewhere).then(|| task.until.map_or(task.active.at, |until| until.max(task.active.at)))
    }
    /// Whoever waits for one of them may be quiet until then, or, with `None`, for as long as that takes.
    pub fn held_up_until(&self) -> Option<Wall> {
        let open = || self.all.iter().filter(|task| task.is_open() && task.row.as_ref().is_some_and(|row| row.kind.holds()));
        (!open().any(|task| task.elsewhere)).then(|| open().filter_map(|task| task.until).max().unwrap_or(Wall::at(0)))
    }

    /// A subagent is asked for and has no name yet. Which one it becomes nobody says: the first of its type that has no
    /// title, whichever of the two hooks comes first.
    pub fn asked(&mut self, at: At, fact: SubagentAskedFact) {
        if self.asked_for.iter().any(|there| there.at == at.clock && there.fact == fact) {
            return;
        }
        let task = self.all.iter_mut().rfind(|task| task.is_open() && task.agent_type.as_ref() == Some(&fact.agent_type));
        let used = task.is_some();
        if let Some(task) = task {
            task.agent_type = None;
            task.row.iter_mut().for_each(|row| row.title = fact.title.clone());
        }
        if self.asked_for.len() >= WAITING_MAX {
            self.asked_for.pop_front();
        }
        self.asked_for.push_back(Asked { fact, at: at.clock, used });
    }

    /// The program that all of it ran in is gone.
    pub fn lose(&mut self, at: At) -> Vec<TaskRow> {
        let lost = |task: &mut Task| task.is_open().then(|| task.ends(at.wall, Some(End { at, exit: None, outcome: Outcome::Lost(Lost {}), output: None })))?;
        self.all.iter_mut().filter_map(lost).collect()
    }
    /// Another conversation began then. What was said before is of the one before.
    pub fn anew(&mut self, since: u64) {
        let is_since = |at: &u64| *at >= since;
        for task in &mut self.all {
            (task.began, task.listed, task.ended) = (task.began.filter(is_since), task.listed.filter(is_since), task.ended.filter(|end| end.clock >= since));
            task.row = task.row.take().filter(|_| task.began.max(task.listed).is_some());
        }
        // (a word on one without a row counts, too: what says that it began can come after this)
        self.all.retain(|task| task.row.is_some() || task.ended.is_some() || task.began.max(task.listed).is_some());
        (self.full, self.any) = (self.full.filter(|list| list.clock >= since), self.any.filter(|list| list.clock >= since));
        self.unconfirmed = self.unconfirmed.filter(|end| end.clock >= since);
        self.asked_for.retain(|asked| asked.at >= since);
    }
    /// Lets go of what ended long ago. Not while a hook can still speak of it: it would run again. (A list that was made just within
    /// the 20 s after an end can take 20 s to come.)
    pub fn fits(&mut self, now: At) {
        let may_be_named = |task: &Task| {
            let last = task.began.max(task.listed).max(task.ended.map(|end| end.clock));
            last.is_some_and(|last| now.clock <= last + 2 * HOOK_MAX)
                || task.row.as_ref().and_then(|row| row.ended).is_some_and(|ended| now.wall.ms() <= ended.ms().saturating_add_unsigned(HOOK_MAX_MS))
        };
        // (first those that only a list ended: that list is known still. Then what ended first)
        let mut over: Vec<_> = self.all.iter().enumerate().filter(|(_, task)| !task.is_open()).map(|(i, task)| (task.ended.map(|end| end.clock), i)).collect();
        over.sort_unstable();
        let too_many: BTreeSet<_> = over.iter().take(over.len().saturating_sub(RUNNING_MAX)).map(|(_, i)| *i).collect();
        let mut rows = self.all.iter().filter(|task| !task.is_open() && task.row.is_some()).count();
        let mut i = 0..;
        self.all.retain(|task| {
            let is_old = !task.is_open() && !may_be_named(task) && (rows > ENDED_MAX || task.row.is_none());
            let goes = too_many.contains(&i.next().expect("without end")) || is_old;
            rows -= usize::from(goes && task.row.is_some());
            !goes
        });
        self.asked_for.retain(|asked| may_still_come(asked.at, now.clock));
    }

    pub fn moments(&mut self) -> impl Iterator<Item = &mut u64> {
        let lists = [&mut self.full, &mut self.any, &mut self.unconfirmed].into_iter().flatten().map(|at| &mut at.clock);
        let of_each = self.all.iter_mut().flat_map(|task| task.began.iter_mut().chain(&mut task.listed).chain(task.ended.iter_mut().map(|at| &mut at.clock)));
        lists.chain(of_each).chain(self.asked_for.iter_mut().map(|asked| &mut asked.at))
    }
    /// The next core has them, whoever wrote that: what can't be is left out. Nobody saw whether something happened in them meanwhile,
    /// and a stall that was told isn't told again for the core's sake.
    pub fn go_on(&mut self, now: At) {
        self.all.iter_mut().for_each(|task| task.active = Active::since(task.row.as_ref().and_then(|row| row.stalled).unwrap_or(now.wall)));
        if self.check().is_err() {
            self.asked_for.clear();
            for task in std::mem::take(&mut self.all).into_iter().take(2 * RUNNING_MAX) {
                self.all.push(task);
                if self.check().is_err() {
                    self.all.pop();
                }
            }
        }
    }

    pub fn check(&self) -> Result<(), &'static str> {
        let rows: Vec<_> = self.rows().collect();
        let open = || self.all.iter().filter(|task| task.is_open());
        let mut later = BTreeSet::new();
        let runs = |task: &Task| task.row.as_ref().is_some_and(|row| self.runs(task, row.kind));
        let rules = [
            (rows.iter().map(|row| row.task).collect::<BTreeSet<_>>().len() < rows.len(), "two tasks have the same id"),
            (rows.iter().any(|row| row.outcome.is_some() && row.ended.is_none()), "a task has an outcome and runs"),
            (self.all.iter().rev().any(|task| !later.insert(&task.name) && task.is_open()), "one is open that nobody speaks of any more"),
            (open().any(|task| !runs(task)), "one is open, and by what was said of it it doesn't run"),
            (open().count() > RUNNING_MAX, "it runs more than there can be"),
            (self.all.len() > 2 * RUNNING_MAX || self.asked_for.len() > WAITING_MAX, "it grew too large"),
        ];
        rules.iter().find(|(broken, _)| *broken).map_or(Ok(()), |(_, rule)| Err(*rule))
    }
}

impl Task {
    /// Everybody was told that it runs, and not yet that it ended.
    fn is_open(&self) -> bool {
        self.row.as_ref().is_some_and(|row| row.ended.is_none())
    }
    fn ends(&mut self, at: Wall, how: Option<End>) -> Option<TaskRow> {
        let row = self.row.as_mut()?;
        (row.ended, row.started, row.stalled) = (Some(at), row.started.min(at), None);
        let mut last_output = None;
        if let Some(End { exit, outcome, output, .. }) = how {
            (row.exit, row.outcome, last_output) = (exit, Some(outcome), output);
        }
        Some(TaskRow { last_output, ..row.clone() })
    }
}

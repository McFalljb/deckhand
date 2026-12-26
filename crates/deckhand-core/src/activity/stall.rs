//! Who stands still, and what a program that is over has left running.
//!
//! **Nothing is claimed without evidence.** Something stands still if for the whole time that the user has set (`settings::stands_still_after`)
//! nothing was heard of it, *and* none of its processes used any computing time between two looks that are so far apart. A build uses
//! some, so it is work.
//!
//! | What | Its processes | When it can't be |
//! |---|---|---|
//! | a task of a harness's | the one that its harness named (`TaskBeganFact::pid`), and all below it | another program does the work, it is a timer or a server, or its own limit isn't over |
//! | an agent that another one started, in a turn | its program, and all below it | it is parked, it waits (for the user, an answer, or with `wait`), nobody says what it does, or a task as above holds it up |
//!
//! One look is for everything that is due, and there is none as long as nothing is. The first comes once something was quiet for a minute.
//! What a look can't tell, one process that is there and wasn't before, or a time that is less than before: all of that is no evidence.
//!
//! Its owner is told once, and so is the bell. Only once something happened in it is it told again.
//!
//! **Which process a task is, its harness only says.** It is believed if that is below the agent's own program, and kept with when it began.
//! A command has a process group of its own, so it outlives a program that was killed. Whatever wasn't said to be over by then is ended
//! as `launch` ends its own, but for what was started to stay. **What a command left in its group after it ended itself stays,
//! too:** with its first process gone nobody can know for sure whose group that is.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{Fact, NewsItem, StalledNews, TaskKind},
    command::desk::{Done, NoticeKind},
    error::Refusal,
    id::{AgentId, TaskId},
    text::Wall,
};
use serde::{Deserialize, Serialize};

use super::{
    Notice, agents,
    news::{Voice, tell},
    notices::ring,
    wait::Reader,
};
use crate::{
    engine::{
        Cx, Now, Outcome, Step, Unasked,
        io::{Effect, Lives, Outside, Pool, ProcessId, Work},
        on,
    },
    launch::{self, How},
    model::Model,
    settings,
};

/// So long something is quiet before anybody looks.
const SETTLES: Duration = Duration::from_secs(60);
/// There was no place for a look, or it failed.
const AGAIN: Duration = Duration::from_secs(30);

/// The process that a task is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Runs {
    program: Which,
    /// In which start of the machine.
    boot: String,
    /// It was started to go on without its agent.
    stays: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Which {
    /// Its harness says so, and nobody has looked yet. Nothing goes by it.
    Named(u32),
    Is(ProcessId),
}
impl Which {
    fn is(self) -> Option<ProcessId> {
        if let Self::Is(program) = self { Some(program) } else { None }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Who {
    Child(AgentId),
    Task(AgentId, TaskId),
}
impl Who {
    fn agent(self) -> AgentId {
        let (Self::Child(agent) | Self::Task(agent, _)) = self;
        agent
    }
}
/// The last look at it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Evidence {
    /// Since when nothing was heard of it: if that is another time now, this is of no use any more.
    quiet: Wall,
    /// Since when it hasn't computed, as far as anybody knows.
    since: Wall,
    at: Moment,
    used: Option<Used>,
}
/// How much computing time each of its processes has used.
type Used = BTreeMap<ProcessId, Duration>;
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Looks {
    Now,
    Again(Moment),
}

/// What its integration saw. (Its tasks have their ids by now.)
pub(super) fn saw(cx: &mut Cx<'_>, agent: AgentId, facts: &[Fact]) {
    let boot = cx.model.engine.boot().to_string();
    let its = &mut cx.model.activity;
    let Some(doing) = its.doing.get(&agent) else { return };
    let named = facts.iter().flat_map(|fact| match fact {
        Fact::TaskBegan(it) => std::slice::from_ref(it),
        Fact::Tasks(it) => &it.running,
        Fact::Now(it) => &it.running,
        _ => &[],
    });
    // (one that ended in this very report can have had the same name: what was said last is of the one that runs)
    let named: BTreeMap<_, _> = named.map(|it| (&it.task, it)).collect();
    for it in named.into_values() {
        if let Some((pid, task)) = it.pid.and_then(|pid| u32::try_from(pid.get()).ok()).zip(doing.activity.task(&it.task))
            && its.programs.get(&(agent, task)).is_none()
        {
            its.programs.insert((agent, task), Runs { program: Which::Named(pid), boot: boot.clone(), stays: it.kind == TaskKind::Detached });
        }
    }
}
/// Its harness said that it ended.
pub(super) fn task_ended(cx: &mut Cx<'_>, agent: AgentId, task: TaskId) {
    cx.model.activity.programs.remove(&(agent, task));
}
/// Nobody knows what happens there until its link is back.
pub(super) fn not_heard(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.evidence.remove_each(|who, _| who.agent() == agent);
}
/// Its program is over, or another one took its place. Nobody has said of what is left that it ended, so it can run still.
pub(super) fn program_ended(cx: &mut Cx<'_>, agent: AgentId) {
    not_heard(cx, agent);
    let left: Vec<_> = cx.model.activity.programs.iter().filter(|((of, _), _)| *of == agent).map(|(key, it)| (*key, it.clone())).collect();
    for (key, it) in left {
        cx.model.activity.programs.remove(&key);
        if let Some(program) = it.program.is().filter(|_| !it.stays && it.boot == cx.model.engine.boot()) {
            launch::ends_what_is_left(cx, program);
        }
    }
}

/// Everything that could stand still: since when nothing was heard of it, and the program that would compute.
fn quiet(model: &Model) -> Vec<(Who, Wall, ProcessId)> {
    let its = &model.activity;
    let mut all = vec![];
    for (agent, doing) in its.doing.iter() {
        let Some(program) = program(model, *agent).filter(|_| !matches!(doing.is, ActivityState::Unknown(_))) else { continue };
        let is_at_work = its.parent(*agent).is_some() && doing.activity.in_turn() && matches!(doing.is, ActivityState::Working(_));
        if is_at_work
            && its.waits.get(&Reader::Agent(*agent)).is_none()
            && let Some(held_up) = doing.activity.held_up_until()
        {
            all.push((Who::Child(*agent), doing.heard.max(held_up), program));
        }
        let tasks = its.programs.iter().filter(|((of, _), _)| of == agent);
        all.extend(tasks.filter_map(|((_, task), it)| Some((Who::Task(*agent, *task), doing.activity.quiet_since(*task)?, it.program.is()?))));
    }
    all
}
fn program(model: &Model, agent: AgentId) -> Option<ProcessId> {
    let child = model.activity.agents.get(&agent)?.child()?;
    if let How::Runs(program) = model.launch.get(child)?.how { Some(program) } else { None }
}
/// When to look at it next. (By the core's own clock: while the machine sleeps nobody can compute.)
fn look_at(model: &Model, who: Who, quiet: Wall, now: Now) -> Moment {
    match model.activity.evidence.get(&who).filter(|it| it.quiet == quiet) {
        Some(last) => last.at.after(settings::stands_still_after(model)),
        None => now.mono.after(SETTLES.saturating_sub(Duration::from_millis(now.wall.ms().saturating_sub(quiet.ms()).max(0).unsigned_abs()))),
    }
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let is_named = model.activity.programs.iter().any(|(_, it)| it.program.is().is_none());
    let first = quiet(model).into_iter().map(|(who, quiet, _)| look_at(model, who, quiet, now)).chain(is_named.then_some(now.mono)).min()?;
    match model.activity.looks.get(&()) {
        Some(Looks::Now) => None,
        Some(Looks::Again(at)) => Some(first.max(*at)),
        None => Some(first),
    }
}
pub(super) fn due(cx: &mut Cx<'_>, now: Now) {
    if next(cx.model, now).is_some_and(|at| at <= now.mono) {
        let named = cx.model.activity.programs.iter().filter(|(_, it)| it.program.is().is_none()).map(|(key, _)| *key).collect();
        let begun = cx.begin(on::work(Look), Looked { named });
        cx.model.activity.looks.insert((), if begun.is_ok() { Looks::Now } else { Looks::Again(now.mono.after(AGAIN)) });
    }
}

/// `Outside::processes`, for a worker.
#[derive(Debug, PartialEq)]
struct Look;
impl Work for Look {
    type Made = Vec<Lives>;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Lives>, Refusal> {
        outside.processes()
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    /// Those that were named before it began: of any later one it can know nothing.
    named: Vec<(AgentId, TaskId)>,
}
impl Step for Looked {
    type Came = Vec<Lives>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Lives>, Refusal>) -> Outcome<Done> {
        let now = cx.now();
        cx.model.activity.looks.remove(&());
        if let Ok(all) = &came {
            believes(cx, all, self.named);
        } else {
            cx.model.activity.looks.insert((), Looks::Again(now.mono.after(AGAIN)));
        }
        let quiet = quiet(cx.model);
        cx.model.activity.evidence.remove_each(|who, _| quiet.iter().all(|(there, ..)| there != who));
        for (who, quiet, program) in quiet {
            if look_at(cx.model, who, quiet, now) <= now.mono {
                looked(cx, who, quiet, came.as_ref().ok().and_then(|all| used(all, program)));
            }
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Looked {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
/// Of each that was named: whether it is what it was said to be.
fn believes(cx: &mut Cx<'_>, all: &[Lives], named: Vec<(AgentId, TaskId)>) {
    for key in named {
        let Some((Which::Named(pid), it)) = cx.model.activity.programs.get(&key).map(|it| (it.program, it.clone())) else { continue };
        match program(cx.model, key.0).and_then(|above| below(all, pid, above)) {
            Some(program) => _ = cx.model.activity.programs.insert(key, Runs { program: Which::Is(program), ..it }),
            None => _ = cx.model.activity.programs.remove(&key),
        }
    }
}
fn below(all: &[Lives], pid: u32, program: ProcessId) -> Option<ProcessId> {
    let find = |pid| all.iter().find(|it| it.id.pid == pid);
    // (one whose beginning isn't known could be any later one)
    let it = find(pid).filter(|it| it.id.started != 0)?;
    let mut above = std::iter::successors(find(it.parent), |it| find(it.parent)).take(all.len());
    above.any(|it| it.id == program).then_some(it.id)
}
/// Of this program and all that belongs to it: what is below it, and in a group that one of those leads. `None`: that can't be told.
fn used(all: &[Lives], program: ProcessId) -> Option<Used> {
    all.iter().find(|it| it.id == program)?;
    let mut its = std::collections::BTreeSet::from([program.pid]);
    while let Some(more) = all.iter().find(|it| !its.contains(&it.id.pid) && (its.contains(&it.parent) || its.contains(&it.group))) {
        its.insert(more.id.pid);
    }
    all.iter().filter(|it| its.contains(&it.id.pid)).map(|it| Some((it.id, it.cpu?))).collect()
}

/// It was due, and this is what its processes have used by now.
fn looked(cx: &mut Cx<'_>, who: Who, quiet: Wall, used: Option<Used>) {
    let (now, is_known) = (cx.now(), used.is_some());
    let last = cx.model.activity.evidence.get(&who).filter(|it| it.quiet == quiet).cloned();
    let is_same = is_known && last.as_ref().is_some_and(|last| last.used == used);
    // (nobody has looked before the first time, and until something else is seen it is quiet since it was heard last)
    let since = last.as_ref().map_or(quiet, |last| if is_same { last.since } else { now.wall });
    let is_seen_to_compute = is_known && !is_same && last.is_some_and(|last| last.used.is_some());
    cx.model.activity.evidence.insert(who, Evidence { quiet, since, at: now.mono, used });
    if is_same || is_seen_to_compute {
        let agent = who.agent();
        let title = match who {
            Who::Child(_) => agents::stands_still(cx, agent, is_same.then_some(since)).then(|| cx.model.activity.title(agent)),
            Who::Task(_, task) => agents::task_stands_still(cx, agent, task, since, is_same).map(|task| {
                let title = task.title.clone();
                tell(cx, agent, NewsItem::Stalled(StalledNews { task, since }), Voice::Wakes);
                title
            }),
        };
        if let Some(title) = title {
            let its = &cx.model.activity;
            let (known, doing) = its.agents.get(&agent).zip(its.doing.get(&agent)).map(|(row, doing)| (row.known.clone(), &doing.activity)).expect("it was just looked at");
            // (somebody can have put the clock back)
            let minutes = now.wall.ms().saturating_sub(since.ms()).max(settings::stands_still_after(cx.model).as_millis() as i64) / 60_000;
            let notice = Notice::new(NoticeKind::Agent, &format!("{} stands still: nothing for {minutes} minutes", title.as_str()));
            // (its harness is there for one without a tab: no other agent hears of that)
            ring(cx, Notice { session: known.session, tab: known.tab, harness: Some(doing.harness().clone()), conversation: doing.conversation().cloned(), ..notice });
        }
    }
}

pub(super) fn check(model: &Model) {
    let its = &model.activity;
    let runs = |agent: &AgentId| its.agents.get(agent).is_some_and(|row| row.child().is_some());
    // (of an agent whose row this core can't read nobody knows)
    assert!(its.programs.iter().all(|((agent, _), _)| runs(agent) || its.agents.has_unread()), "a task's process is known, and its agent's program is over");
}

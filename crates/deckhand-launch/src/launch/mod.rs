//! The one way a program is started: a launch plan, the record of its start, and what became of it.
//!
//! **Each start has one record, for as long as its owner wants it.** The drive has the record before the session holder hears of
//! the start. So whatever happens to the core, to the link or to a tab in between, the holder's next list settles it:
//!
//! | The record says | It is on the list | It isn't | It is another holder's list |
//! |---|---|---|---|
//! | it was sent | it is so | it never arrived and never will: it didn't run | over, and nobody knows how, or whether it ever ran |
//! | it was sent, in an earlier epoch of the store | it is so | the same | the same |
//! | it starts, or runs | it is so | over, and nobody knows how | the same |
//! | it is over | nothing new | nothing new | nothing new |
//! | there is none | nobody wants it: the holder lets it go | | |
//!
//! So a start is never sent twice, and no program is left without an owner: `to_end` has those that a holder left running, and
//! those of which nobody can tell. `may_run` says of any start whether there can still be a program of it.

mod env;
mod plan;
#[cfg(test)]
mod proofs;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod to_end;
mod why;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    launch::{Kind, Launch, Role},
    message::{Code, Fault, ToHolder},
    record::ChildRecord,
};
use deckhand_protocol::{
    activity::Exit,
    caller::{Caller, Placement},
    environment,
    error::{ErrorCode, Refusal},
    id::{AgentId, ExecId, RunId, ServiceId, StoreEpoch, TabId},
    text::Sha256,
};
use serde::{Deserialize, Serialize};

pub use env::{Env, For, SYSTEMS_PATH, UsersOwn};
pub use plan::{LaunchPlan, Program, Speaker, Speaks, Spec, ToRun};

pub use crate::engine::io::{Look, Looked, Run, UsersGit};
pub use why::not_now;

use crate::{
    engine::{
        Cx, Now,
        above::{self, ForEngine},
        io::ProcessId,
        tokens::{self, Gets, Good, Token},
    },
    model::{
        self, Domain, Model,
        rows::{Unread, state},
    },
    policy,
    terminal::{self, Terminals},
};

state! {
    pub struct Launches {
        /// Every start that somebody wants.
        starts: Kept<ChildKey, Start> = "starts",
        /// Only for checking what was submitted during a handoff. Rolls back with the unit.
        submitted: Live<(), (u64, ChildKey)>,
        /// What ran, or can have run, when nobody wanted it any more, or when its holder was gone: `to_end`.
        to_end: Kept<ChildKey, to_end::ToEnd> = "to_end",
        /// How it stands with each of those.
        endings: Live<ChildKey, to_end::Ending>,
        /// Those whose start can't be read, and that the holder has: by its last list.
        held: Live<(), BTreeSet<ChildKey>>,
        /// Those with a row that can't be read, and of which the holder has said that they are over, or never ran.
        over: Live<ChildKey, ()>,
        /// The user's environment: `users_environment`.
        users: Live<(), Arc<UsersOwn>>,
    }
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Start {
    pub owner: Owner,
    pub how: How,
    /// The holder that it was sent to.
    holder: Instance,
    /// The epoch of the store that it was sent in. In a later one the store may lack what became of it. `None`: an older core
    /// didn't say.
    #[serde(default)]
    epoch: Option<StoreEpoch>,
    /// In which start of the machine. `None`: an older core didn't say.
    #[serde(default)]
    boot: Option<String>,
    /// Who it is: an agent writes into a conversation. `None`: an older core didn't say.
    #[serde(default)]
    pub speaker: Option<Speaker>,
    /// Its token, by what names that. An agent's rights aren't here: `policy` is asked for them each time.
    token: Option<Sha256>,
}
impl Start {
    /// The machine was started anew since: no program outlives that.
    fn is_from_before(&self, model: &Model) -> bool {
        self.boot.as_ref().is_some_and(|boot| boot != model.engine.boot())
    }
}
/// Whose program it is. Closing that lets go of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Owner {
    /// A shell or an agent.
    Tab(TabId),
    /// One without a terminal.
    Agent(AgentId),
    Service(ServiceId),
    /// An agent or a script of a job's run.
    Run(RunId),
    /// What a plugin has run.
    Exec(ExecId),
}
/// How a start stands. It only ever goes on in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum How {
    /// Nobody knows whether the holder has it.
    Sent,
    /// The holder has it, or can have had it.
    Starts,
    Runs(ProcessId),
    /// Without an `Exit` nobody knows how, nor, if its holder went first, whether it ever ran.
    Over(Option<Exit>),
}

/// For the owner. After a new link to the holder, `Runs` and `Over` are said once more of each. Then there can be news of several at
/// once, also of one that its owner lets go of because of the one before.
#[derive(Debug, Clone)]
pub enum News {
    Runs {
        child: ChildKey,
        owner: Owner,
        program: ProcessId,
    },
    /// It is certain that it never ran. Nothing is left of it.
    Failed {
        child: ChildKey,
        owner: Owner,
        why: Refusal,
    },
    /// It is over: see `How::Over`. The holder keeps what it printed last until the owner calls `let_go`: when it has written
    /// down how it ended, in the same unit.
    Over {
        child: ChildKey,
        owner: Owner,
        exit: Option<Exit>,
    },
    /// There is surely no program of it any more, however that came: `may_run` says no from now on. It is said once, with whatever
    /// else is said of it. (What was so before this core, `may_run` says.)
    Gone(ChildKey),
}

/// Whether there can be a program of a start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MayRun {
    /// It runs, starts, or is being ended. That goes on by itself.
    Yes,
    /// There is none, and there never will be.
    No,
    /// Nor will anybody ever, before the machine is started anew: `given_up`.
    NobodyKnows,
}

/// Whoever waits to hear how a start went waits so long: the holder needs 10 s at most to be certain.
pub const WAIT: Duration = Duration::from_secs(15);

/// What it does for the engine.
pub const FOR_ENGINE: above::Programs = above::Programs { whose };
/// Says that it is `launch` that speaks to the holder: nobody else can make one.
pub struct Sole(());
impl above::StartsPrograms for Sole {}

/// A row of a child: there is none, or one that this core can or can't read.
type Row<'a, T> = Option<Result<&'a T, Unread>>;
/// **What is written down of a child,** in `starts` and in `to_end`. Whoever has to know what there is asks here: of one that can't be
/// read nobody knows anything, not even that there is no program.
fn written(model: &Model, child: ChildKey) -> (Row<'_, Start>, Row<'_, to_end::ToEnd>) {
    (model[Launches].starts.find(&child), model[Launches].to_end.find(&child))
}

impl Launches {
    pub fn get(&self, child: ChildKey) -> Option<&Start> {
        self.starts.get(&child)
    }
}

/// Which program got this token.
pub fn whose(model: &Model, token: &Sha256) -> Option<ChildKey> {
    model[Launches].starts.iter().find(|(_, start)| start.token.as_ref() == Some(token)).map(|(child, _)| *child)
}
/// The user's own environment, from now on: what this core was started with, and later what the login shell says.
pub fn users_environment(cx: &mut Cx<'_>, users: UsersOwn) {
    cx.model[Launches].users.insert((), Arc::new(users));
}
/// What the user has in their environment under this name, like the `PATH` on which their programs are.
pub fn users_have<'a>(model: &'a Model, name: &str) -> Option<&'a str> {
    model[Launches].users.get(&())?.get(name).map(|is| &**is)
}
fn users(cx: &Cx<'_>) -> Result<Arc<UsersOwn>, Refusal> {
    cx.model[Launches].users.get(&()).cloned().ok_or_else(|| why::not_now("Deckhand doesn't know the environment of your shell yet."))
}

/// Bind a handoff to the one start it submitted, never to an earlier Sent row or a different owner.
/// A preflight must submit nothing. Propagate refusals so the engine rolls back any new launches.
pub fn submission<T>(cx: &mut Cx<'_>, owner: &Owner, submit: impl FnOnce(&mut Cx<'_>) -> Result<(Option<ChildKey>, T), Refusal>) -> Result<(Option<(ChildKey, Speaker)>, T), Refusal> {
    let before = cx.model[Launches].submitted.get(&()).copied();
    let submitted = submit(cx);
    let after = cx.model[Launches].submitted.get(&()).copied();
    // A retry in this unit would commit the first spawn as well. Only preflight can be stale.
    let (claimed, result) =
        submitted.map_err(|why| if before != after && why.code() == ErrorCode::Stale { Refusal::new(ErrorCode::Internal, "The launch changed after its child was submitted.") } else { why })?;
    if claimed.is_none() && before == after {
        return Ok((None, result));
    }
    if let Some((sequence, child)) = after
        && Some(child) == claimed
        && before.map_or(0, |(n, _)| n).checked_add(1) == Some(sequence)
        && let Some(Start { how: How::Sent, owner: actual, speaker: Some(speaker), .. }) = cx.model[Launches].get(child)
        && actual == owner
    {
        return Ok((Some((child, *speaker)), result));
    }
    Err(Refusal::new(ErrorCode::Internal, "The handoff did not name exactly its own new start."))
}

/// Has a program started. Write its key down in the same unit; `News` says what became of it.
///
/// Refused, and nothing was begun: also if the holder can't be told now. So nothing ever waits here, with yesterday's rights: a
/// request passes the refusal on, and whoever wants something by itself is called again in `due`. For the same reason a `hear`
/// can't start anything, if it is the world that did something: that can't be undone, and the drive may lack the record.
pub fn start(cx: &mut Cx<'_>, owner: Owner, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    start_as(cx, owner, plan, None)
}

/// Still an agent's writer, even on a terminal too old to report or to use Deckhand's tools.
pub fn plain_terminal(cx: &mut Cx<'_>, owner: Owner, plan: LaunchPlan, agent: AgentId) -> Result<ChildKey, Refusal> {
    assert!(plan.speaks.is_none() && matches!(plan.role, deckhand_holder_wire::launch::Role::Terminal(_)));
    start_as(cx, owner, plan, Some(agent))
}

fn start_as(cx: &mut Cx<'_>, owner: Owner, plan: LaunchPlan, plain: Option<AgentId>) -> Result<ChildKey, Refusal> {
    let sequence = cx.model[Launches].submitted.get(&()).map_or(0, |(n, _)| *n).checked_add(1).ok_or_else(|| why::not_now("The launch sequence is exhausted."))?;
    let (child, speaks) = (cx.new_child(), plan.speaks);
    let secret = match speaks {
        None => None,
        Some(Speaks { speaker, tab, session }) => {
            let caller = speaks_as(cx.model, speaker)?;
            Some(tokens::give(cx, Token { caller, gets: Gets::Nothing, tab, session, good: Good::Inside(vec![]) }))
        }
    };
    let token = secret.as_ref().map(tokens::hash);
    let ready = prepares(cx, plan, secret.as_ref().map(|secret| secret.reveal().to_string()));
    let begun = ready.and_then(|(holder, launch)| cx.start_child(Sole(()), child, launch).map(|()| holder).map_err(too_large));
    let holder = match begun {
        Ok(holder) => holder,
        Err(why) => {
            token.iter().for_each(|token| tokens::take_back(cx, token));
            return Err(why);
        }
    };
    let epoch = Some(cx.model.engine.epoch());
    let boot = Some(cx.model.engine.boot().into());
    let speaker = Some(speaks.map_or_else(|| plain.map_or(Speaker::Script, Speaker::Agent), |it| it.speaker));
    cx.model[Launches].starts.insert(child, Start { owner, how: How::Sent, holder, epoch, boot, speaker, token });
    cx.model[Launches].submitted.insert((), (sequence, child));
    Ok(child)
}
/// Whether `start` would do it just now, for whoever ends another program first. Nothing has begun. (What an agent may by then,
/// `policy::would` says.)
pub fn could(cx: &Cx<'_>, plan: LaunchPlan) -> Result<(), Refusal> {
    // (no token, and as long as one)
    let token = plan.speaks.map(|_| Sha256([0; 32]).to_string());
    let (_, launch) = prepares(cx, plan, token)?;
    ToHolder::Spawn { key: ChildKey::new(1).expect("not 0"), launch }.put(&mut vec![]).map_err(too_large)
}
fn too_large(Fault(_, why): Fault) -> Refusal {
    Refusal::new(ErrorCode::TooLarge, format!("It can't be started like that: {why}."))
}
/// All that is asked of a start before it is one: the holder that would do it, and what that would be told.
fn prepares(cx: &Cx<'_>, plan: LaunchPlan, token: Option<String>) -> Result<(Instance, Launch), Refusal> {
    if let Placement::Sandbox(_) = plan.placement {
        return Err(Refusal::new(ErrorCode::NoSandbox, "Deckhand can't start anything in a sandbox yet."));
    }
    if cx.has_happened() {
        return Err(why::not_now("Something has just happened. What follows from it is started afterwards."));
    }
    let holder = cx.model[Terminals].holder().filter(|_| cx.holder_has_room());
    let holder = holder.ok_or_else(|| why::not_now("The part of Deckhand that holds the programs can't start one just now."))?;
    let own = token.map_or(BTreeMap::new(), |token| [(environment::SOCKET, cx.socket()), (environment::TOKEN, token)].into());
    Ok((holder, plan.spec.launch(&*users(cx)?, own, plan.role, cx.installed())?))
}
/// Whether there can still be a program of this start, whoever wants it: what it wrote to can be somebody else's only at `No`.
/// (Not of a service: its lock says that.)
pub fn may_run(model: &Model, child: ChildKey) -> MayRun {
    match written(model, child) {
        _ if model[Launches].over.get(&child).is_some() => MayRun::No,
        (Some(Err(Unread)), _) | (_, Some(Err(Unread))) => MayRun::NobodyKnows,
        (_, Some(Ok(_))) if model[Launches].endings.get(&child) == Some(&to_end::Ending::NobodyKnows) => MayRun::NobodyKnows,
        (_, Some(Ok(_))) => MayRun::Yes,
        (Some(Ok(start)), None) if !start.is_from_before(model) && !matches!(start.how, How::Over(_)) => MayRun::Yes,
        (_, None) => MayRun::No,
    }
}
/// Its owner has it, it runs, and nobody ends it: so it can be told something.
pub fn runs_now(model: &Model, child: ChildKey) -> bool {
    matches!(written(model, child), (Some(Ok(Start { how: How::Runs(_), boot: Some(boot), .. })), None) if boot == model.engine.boot())
}
/// It was told to end, or nothing here could do that: no start of it can be read.
pub fn is_ending(model: &Model, child: ChildKey) -> bool {
    model[Launches].get(child).is_none() || model[Launches].to_end.find(&child).is_some()
}
/// The programs of agents without a tab that are over, or may be, and whose start is still here for what they printed.
pub fn agents_over(model: &Model) -> impl Iterator<Item = (ChildKey, AgentId)> {
    let is_over = |start: &Start| matches!(start.how, How::Over(_));
    model[Launches].starts.iter().filter_map(move |(child, start)| if let Owner::Agent(agent) = start.owner { is_over(start).then_some((*child, agent)) } else { None })
}
/// **Nobody can ever say what becomes of it:** no start of it can be read, the holder that is attached doesn't have it, and no worker is
/// to end it.
pub fn is_lost(model: &Model, child: ChildKey) -> bool {
    let is_held = model[Launches].held.get(&()).is_some_and(|held| held.contains(&child));
    let is_to_end = matches!(model[Launches].endings.get(&child), Some(to_end::Ending::Waits(_) | to_end::Ending::AtIt));
    model[Launches].get(child).is_none() && model[Terminals].holder().is_some() && !is_held && !is_to_end
}
/// **Every program that may still run, but for those that are certainly no agent's.** With its agent, if that is known: of one that no
/// start names, or whose row can't be read, it isn't.
pub fn agents(model: &Model) -> Vec<(ChildKey, Option<AgentId>, MayRun)> {
    let Launches { starts, to_end, .. } = &model[Launches];
    let all: BTreeSet<_> = starts.iter().map(|it| *it.0).chain(to_end.iter().map(|it| *it.0)).chain(starts.unread()).chain(to_end.unread()).collect();
    let who = |child| {
        let (start, to_end) = written(model, child);
        start.and_then(|it| it.ok()?.speaker).or(to_end.and_then(|it| it.ok()?.speaker))
    };
    let may_run = all.into_iter().map(|child| (child, may_run(model, child))).filter(|(_, may_run)| *may_run != MayRun::No);
    may_run
        .filter_map(|(child, may_run)| match who(child) {
            Some(Speaker::Script) => None,
            Some(Speaker::Agent(agent)) => Some((child, Some(agent), may_run)),
            None => Some((child, None, may_run)),
        })
        .collect()
}
/// **`Gone` is said here and nowhere else:** when what is done leaves no program of this child, and there could be one before.
fn settles(cx: &mut Cx<'_>, child: ChildKey, does: impl FnOnce(&mut Cx<'_>)) {
    let could = may_run(cx.model, child) != MayRun::No;
    does(cx);
    if could && may_run(cx.model, child) == MayRun::No {
        cx.tell(News::Gone(child));
    }
}
/// It is to end, and its owner keeps its record and what it printed. `Over` follows, or `Failed` if it never ran, and `Gone`.
pub fn end(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(start) = cx.model[Launches].get(child).cloned() {
        to_end::ends(cx, child, &start, Duration::ZERO);
    }
}
/// A program that is over had this one running, and it has a group of its own. It is ended like one of ours, also by the next core.
pub fn ends_what_is_left(cx: &mut Cx<'_>, program: ProcessId) {
    let child = cx.new_child();
    to_end::left(cx, child, program);
}
/// The user goes on without knowing whether it still runs, and nobody is asked again: what can't be read of it goes, and if its start
/// says which process it is, that is ended. **Only for an earlier program of whoever goes on, and for one that `is_lost`:** whoever goes
/// on beside somebody else's program agrees to nothing else.
pub fn given_up(cx: &mut Cx<'_>, child: ChildKey) {
    if may_run(cx.model, child) == MayRun::NobodyKnows {
        settles(cx, child, |cx| {
            let is_it = |key: Option<&ChildKey>| key == Some(&child);
            cx.model[Launches].to_end.let_go_of(is_it);
            cx.model[Launches].starts.let_go_of(is_it);
            if cx.model[Launches].get(child).is_none() {
                terminal::is_let_go(cx, child);
            }
            to_end::forget(cx, child);
        });
        end(cx, child);
    }
}
/// Whoever it was for doesn't want it any more: in the unit in which that goes. If it runs, it is ended, also if no holder is
/// there that could do it.
pub fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(start) = forget(cx, child) else { return };
    let is_there = cx.model[Terminals].holder() == Some(start.holder);
    if is_there {
        cx.release_child(Sole(()), child);
    }
    to_end::add(cx, child, &start, is_there);
    if is_there {
        to_end::is_asked(cx, child);
    }
}
/// For `cx.wait(on::work(launch::look(cx, spec)?), …)`: a worker runs a program that only looks.
pub fn look(cx: &Cx<'_>, spec: Spec) -> Result<Look, Refusal> {
    look_with(&*users(cx)?, spec)
}
/// The same in this environment instead of the user's: whoever asks the login shell for that.
pub fn look_with(users: &UsersOwn, spec: Spec) -> Result<Look, Refusal> {
    spec.launch(users, BTreeMap::new(), Role::Stdio, String::new()).map(|it| Look::new(Sole(()), it))
}

/// For a job that runs a program which changes something: `Outside::run`.
pub fn run(cx: &Cx<'_>, it: ToRun) -> Result<Run, Refusal> {
    it.run(&*users(cx)?)
}
/// For a job that asks git: `Outside::git`.
pub fn git(cx: &Cx<'_>) -> Result<UsersGit, Refusal> {
    Ok(UsersGit::new(Sole(()), Arc::new(env::of(&*users(cx)?, Env { is_for: For::User, sets: BTreeMap::new() }, BTreeMap::new()))))
}

/// Who it is when it asks for something. An agent that may nothing now is nobody.
fn speaks_as(model: &Model, speaker: Speaker) -> Result<Caller, Refusal> {
    match speaker {
        Speaker::Script => Ok(Caller::Script {}),
        Speaker::Agent(agent) => {
            let none = || Refusal::new(ErrorCode::GivenLess, "Whoever starts this agent may not start one there any more.");
            let rights = policy::rights_of(model, &agent).ok_or_else(none)?;
            Ok(Caller::Agent { agent, role: rights.role })
        }
    }
}
/// Its record and its token are gone, and so is its terminal.
fn forget(cx: &mut Cx<'_>, child: ChildKey) -> Option<Start> {
    cx.model[Launches].starts.get(&child)?;
    let start = cx.model[Launches].starts.remove(&child)?;
    terminal::is_let_go(cx, child);
    start.token.iter().for_each(|token| tokens::take_back(cx, token));
    Some(start)
}

impl Domain for Launches {
    const FOR_ENGINE: ForEngine = ForEngine::Programs(FOR_ENGINE);
    fn start(cx: &mut Cx<'_>) {
        to_end::start(cx);
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        to_end::next(&model[Launches])
    }
    fn due(cx: &mut Cx<'_>) {
        to_end::due(cx);
    }
    /// A program that somebody wants runs, or may. Whose it is doesn't matter, nor whether the holder can be asked just now.
    fn keeps_awake(model: &Model, _: Now) -> bool {
        model[Launches].starts.iter().any(|(_, start)| !matches!(start.how, How::Over(_)))
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        use terminal::News as T;
        let Some(news) = news.of() else { return };
        match news {
            T::Attached { holder, children } => settle(cx, *holder, children),
            T::Started { child, fate } => {
                answered(cx, *child, *fate);
                to_end::said(cx, *child, *fate);
                if let terminal::Fate::Failed { .. } = fate {
                    is_over(cx, *child);
                }
            }
            // (what it refuses of a child that it has is about that, and can come before it says that it has it)
            T::Refused { child, code } if why::is_of_a_start(*code) && cx.model[Launches].get(*child).is_some_and(|start| start.how == How::Sent) => {
                failed(cx, *child, why::refused(*code));
            }
            T::Refused { child, code: Code::NoChild } => to_end::has_none(cx, *child),
            T::Exited { child, exit } => ended(cx, *child, *exit),
            T::HolderGone => to_end::holder_gone(cx),
            T::Refused { .. }
            | T::HolderHasRoom
            | T::Typed { .. }
            | T::Accepted(_)
            | T::Status(_)
            | T::Printed(_)
            | T::Panes(_)
            | T::Front { .. }
            | T::InputResult { .. }
            | T::StdioOutput { .. }
            | T::StdioErrors { .. }
            | T::StdioRecord { .. } => {}
        }
    }
    fn check(model: &Model) {
        to_end::check(model);
        for (child, start) in model[Launches].starts.iter() {
            let program = if let How::Runs(program) = start.how { Some(program) } else { None };
            let good = start.token.as_ref().and_then(|token| tokens::get(model, token)).map(|token| &token.good);
            let is_its_own = |good: &Good| matches!(good, Good::Inside(programs) if programs.iter().copied().eq(program));
            assert!(good.is_none_or(is_its_own), "{child:?} is {:?}, and its token is good {good:?}", start.how);
        }
    }
}

/// The holder's list, whole: it has done by now whatever it will ever do of what it was sent before.
///
/// **Only here is decided what becomes of each.** Then `terminal` goes on with those that somebody wants, and with no other.
fn settle(cx: &mut Cx<'_>, holder: Instance, all: &[(ChildKey, Kind, ChildRecord)]) {
    let children: BTreeMap<_, _> = all.iter().map(|(child, _, record)| (*child, terminal::fate(record))).collect();
    // (the holder before this one, or this one, had said how these ended, and has them no more: so they aren't lost)
    let known: BTreeMap<_, _> = cx.model[Terminals].ended().filter(|(child, _)| !children.contains_key(child)).collect();
    known.iter().for_each(|(child, exit)| ended(cx, *child, *exit));
    let starts: Vec<_> = cx.model[Launches].starts.iter().filter(|it| !known.contains_key(it.0)).map(|(child, start)| (*child, start.clone())).collect();
    let epoch = Some(cx.model.engine.epoch());
    let held = children.keys().copied().filter(|child| matches!(written(cx.model, *child).0, Some(Err(Unread)))).collect();
    cx.model[Launches].held.insert((), held);
    for (child, kind, _) in all {
        let fate = children[child];
        // (nobody here knows of it: its tab has closed, or an older store was put back)
        if written(cx.model, *child).0.is_none() {
            cx.release_child(Sole(()), *child);
            if *kind != Kind::Service && matches!(fate, terminal::Fate::Starting | terminal::Fate::Ran(_)) {
                to_end::nobodys(cx, *child, holder);
            }
        }
        if let terminal::Fate::Failed { .. } = fate {
            is_over(cx, *child);
        }
    }
    for (child, start) in starts {
        let is_its = start.holder == holder;
        match (start.how, children.get(&child).filter(|_| is_its)) {
            // (that it has ended follows by itself: `Exited`)
            (How::Over(_), Some(_)) => {}
            (How::Over(exit), None) => over(cx, child, exit),
            (How::Runs(program), Some(_)) => {
                if start.boot.is_none() {
                    // (an older core didn't say it, and this holder was started since)
                    let boot = Some(cx.model.engine.boot().into());
                    cx.model[Launches].starts.insert(child, Start { boot, ..start.clone() });
                }
                cx.tell(News::Runs { child, owner: start.owner, program });
            }
            (_, Some(fate)) => answered(cx, child, *fate),
            (How::Sent, None) if is_its && start.epoch == epoch => failed(cx, child, why::never_arrived()),
            (_, None) => {
                to_end::add(cx, child, &start, false);
                over(cx, child, None);
            }
        }
    }
    to_end::listed(cx, holder, &children);
    terminal::settled(cx, all, |model, child| written(model, child).0.is_some());
}
fn answered(cx: &mut Cx<'_>, child: ChildKey, fate: terminal::Fate) {
    use terminal::Fate;
    let Some(start) = cx.model[Launches].get(child) else { return };
    match (start.how, fate) {
        (How::Sent, Fate::Starting) => drop(goes_on(cx, child, How::Starts)),
        (How::Sent | How::Starts, Fate::Ran(program) | Fate::Ended(program)) => runs(cx, child, program),
        (How::Sent | How::Starts, Fate::Failed { step, errno }) => {
            failed(cx, child, why::failed(step, errno));
            cx.release_child(Sole(()), child);
        }
        // (how it stands is said again with everything that it does)
        (How::Starts | How::Runs(_) | How::Over(_), _) => {}
    }
}
/// (`child` has a record.)
fn goes_on(cx: &mut Cx<'_>, child: ChildKey, how: How) -> Start {
    let start = cx.model[Launches].starts.change(&child).expect("it was just there");
    start.how = how;
    start.clone()
}
/// Its token is good from now on, for this program, whatever its agent may just then.
fn runs(cx: &mut Cx<'_>, child: ChildKey, program: ProcessId) {
    let Start { owner, token, .. } = goes_on(cx, child, How::Runs(program));
    token.iter().for_each(|token| tokens::bind(cx, token, program));
    cx.tell(News::Runs { child, owner, program });
}
fn failed(cx: &mut Cx<'_>, child: ChildKey, why: Refusal) {
    settles(cx, child, |cx| {
        let Some(Start { owner, .. }) = forget(cx, child) else { return };
        to_end::forget(cx, child);
        cx.tell(News::Failed { child, owner, why });
    });
}
fn over(cx: &mut Cx<'_>, child: ChildKey, exit: Option<Exit>) {
    if cx.model[Launches].get(child).is_none() {
        return;
    }
    settles(cx, child, |cx| {
        let Start { owner, token, .. } = goes_on(cx, child, How::Over(exit));
        token.iter().for_each(|token| tokens::take_back(cx, token));
        cx.tell(News::Over { child, owner, exit });
    });
}
/// Its holder has said how it ended.
fn ended(cx: &mut Cx<'_>, child: ChildKey, exit: Option<Exit>) {
    over(cx, child, exit);
    to_end::gone(cx, child);
    is_over(cx, child);
}
/// Its holder says that there is no program of it any more. That holds whatever can't be read.
fn is_over(cx: &mut Cx<'_>, child: ChildKey) {
    if let (Some(Err(Unread)), _) | (_, Some(Err(Unread))) = written(cx.model, child) {
        settles(cx, child, |cx| _ = cx.model[Launches].over.insert(child, ()));
    }
}

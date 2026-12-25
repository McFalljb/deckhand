//! Notes and chats: files, search, start-up text and forgetting.
//!
//! **What others use** is in this file.
//! - **Who may see and change what** is `Sees`, for every route: `sees` works it out for whoever asks, a query takes its sets, and
//!   `Sees::may` answers for a single row. It holds for one step. After a wait it is asked again, and `Sees::covers` says whether what
//!   was found may still be shown.
//! - **What `harness` knows is told beforehand:** which accounts the user has chosen (`signs_in`), and with which one each agent runs,
//!   in which chat (`works_as`).

mod access;
mod joins;
mod links;
#[cfg(test)]
mod proofs;

use std::collections::BTreeSet;

use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::Done,
        library::{MemorySetEnabled, MemorySetRetention},
    },
    error::Refusal,
    id::{AgentId, ConversationId, ProjectId},
    table::Table,
    view::{ProjectRow, SettingsView},
};
use serde::{Deserialize, Serialize};

use crate::{
    engine::{Cx, Handle, Outcome, command::stubs, tokens::Given},
    model::{Domain, Model, place::Place, rows::state},
    views::See,
};
pub use access::{Act, Chat, Owner, Route, Row, Sees, SignIn, Those, What};
use access::{At, Who};
use links::Link;

state! {
    pub struct Memory {
        /// What the user set, in one row.
        set: Kept<(), Set> = "memory",
        /// Two folders that stand for projects, in order.
        links: Kept<(Place, Place), Link> = "memory_links",
        /// Which folder stands for the one that an agent has worked in: itself, or for a worktree the same one in the main checkout. So
        /// it is known at once after a restart, and when the worktree is gone.
        homes: Kept<Place, Place> = "memory_homes",

        /// Told: the sign-in that the user has chosen for each harness.
        chosen: Live<SignIn, ()>,
        /// Told: how each agent runs.
        runs: Live<AgentId, RunsAs>,
        /// See `joins`.
        world: Live<(), joins::World>,
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Set {
    #[serde(default)]
    on: bool,
    /// How long chats stay in the index, in days, and 0 is for ever. `None`: the user hasn't said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    days: Option<u32>,
}
/// How an agent runs. `conversation`: once it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct RunsAs {
    pub sign_in: SignIn,
    pub conversation: Option<ConversationId>,
}
/// (v1: `MEMORY_TRANSCRIPT_FTS_RETENTION_DAYS`, and `…_MAX_DAYS`)
const DAYS: u32 = 365;
const DAYS_MAX: u32 = 36_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Agents have a memory from now on, or none any more.
    On(bool),
    /// The index keeps chats for so many days now, and 0 is for ever. `wider`: longer than before, so chats that were too old for it are
    /// read anew. It is said once for each time that the user makes it so.
    Keeps { days: u32, wider: bool },
    /// Two projects find each other's from now on, or don't any more.
    Links,
}
impl Domain for Memory {
    fn check(model: &Model) {
        model.memory.check_links();
    }
}

impl Memory {
    /// Whether *Agent memory* is on. It is off until the user says so, and where nobody can read what they said.
    pub fn is_on(&self) -> bool {
        self.set.get(&()).is_some_and(|set| set.on)
    }
    /// For how many days a chat stays in the index. 0: for ever.
    pub fn days(&self) -> u32 {
        self.set.get(&()).and_then(|set| set.days).unwrap_or(DAYS)
    }
    /// (Of a row that nobody can read here nothing is left: the user has just decided anew.)
    fn sets(&mut self, change: impl FnOnce(&mut Set)) {
        let mut set = self.set.get(&()).cloned().unwrap_or_default();
        change(&mut set);
        self.set.let_go_of(|_| true);
        self.set.insert((), set);
    }
}

// ---- what others tell

/// The sign-in that the user has chosen for each harness, in place of those before. Of one that isn't among them nobody but the user
/// here and Atlas sees chats. So Pi and Copilot are, too, each with its own.
pub fn signs_in(cx: &mut Cx<'_>, chosen: impl IntoIterator<Item = SignIn>) {
    let chosen: BTreeSet<_> = chosen.into_iter().collect();
    let told = &mut cx.model.memory.chosen;
    told.remove_each(|it, ()| !chosen.contains(it));
    for it in chosen {
        told.insert(it, ());
    }
}
/// How this agent runs, in the unit in which it starts, gets its chat or another account, and again when a core starts. `None`: it can
/// never go on. Until it is told, the agent sees no chats.
pub fn works_as(cx: &mut Cx<'_>, agent: AgentId, runs: Option<RunsAs>) {
    let Some(runs) = runs else {
        cx.model.memory.runs.remove(&agent);
        return;
    };
    cx.model.memory.runs.insert(agent, runs);
    let folder = joins::project_of(cx.model, &agent).and_then(|project| joins::folder_of(cx.model, project).ok().cloned());
    if let Some((folder, home)) = folder.and_then(|folder| Some((folder.clone(), joins::main_of(cx.model, &folder)?)))
        && cx.model.memory.homes.get(&folder) != Some(&home)
    {
        cx.model.memory.homes.let_go_of(|key| key == Some(&folder));
        cx.model.memory.homes.insert(folder, home);
    }
}

// ---- what others ask

/// What `who` may see and change now, by this route.
pub fn sees(model: &Model, who: &Caller, route: Route) -> Sees {
    let memory = &model.memory;
    let mut place = At::default();
    if let Caller::Agent { agent, .. } = who {
        // (where nobody can say which project it is, it is none: a note would go astray)
        let folder = joins::project_of(model, agent).and_then(|project| joins::folder_of(model, project).ok());
        place.project = folder.and_then(|folder| main_of(model, folder));
        place.linked = place.project.as_ref().map(|project| memory.linked_to(project)).unwrap_or_default();
        if let Some(runs) = memory.runs.get(agent) {
            (place.sign_in, place.conversation) = (Some(runs.sign_in.clone()), runs.conversation.clone());
        }
    }
    let chosen = memory.chosen.iter().map(|(it, ())| it.clone()).collect();
    Sees::of(&Who { caller: who, asker: who.asker(&Given(model)), route, is_on: memory.is_on(), chosen, place })
}
/// Whose the chats and notes are of somebody who works in this real folder. It is the same whoever asks, and says nothing of whether they
/// get in there.
pub fn owner_of(model: &Model, folder: &Place) -> Owner {
    main_of(model, folder).map_or(Owner::Unknown, Owner::Project)
}
/// As somebody has looked, or else as it was the last time that an agent worked there.
fn main_of(model: &Model, folder: &Place) -> Option<Place> {
    joins::main_of(model, folder).or_else(|| model.memory.homes.get(folder).cloned())
}
/// The folder that stands for this project. If nobody can say, it is its own.
fn home_of(model: &Model, project: ProjectId) -> Result<Place, Refusal> {
    let folder = joins::folder_of(model, project)?;
    Ok(main_of(model, folder).unwrap_or_else(|| folder.clone()))
}

// ---- commands

impl Handle for MemorySetEnabled {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let before = cx.model.memory.is_on();
        cx.model.memory.sets(|set| set.on = self.on);
        if self.on != before {
            cx.tell(News::On(self.on));
        }
        Ok(Done {}.into())
    }
}
impl Handle for MemorySetRetention {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (before, days) = (cx.model.memory.days(), self.days.min(DAYS_MAX));
        cx.model.memory.sets(|set| set.days = Some(days));
        if days != before {
            cx.tell(News::Keeps { days, wider: before != 0 && (days == 0 || days > before) });
        }
        Ok(Done {}.into())
    }
}

// ---- views

/// Those that it shares its notes and chats with.
pub fn in_projects(see: &See<'_>, rows: &mut Table<ProjectId, ProjectRow>) {
    links::in_projects(see, rows);
}
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    (view.memory_on, view.memory_days) = (see.model.memory.is_on(), see.model.memory.days());
    links::in_settings(see, view);
}

stubs! {
    library: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemorySql MemoryRebuild;
    desk: ConversationSearch;
}

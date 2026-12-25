//! **Stand-ins.** What this domain asks of projects and agents until W3-A's `workspace` is joined, with what a test says instead. Each
//! says by what the join replaces it, and then this file goes.

use std::collections::BTreeMap;

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId},
};

use crate::model::{Model, place::Place};

/// What a test says there is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct World {
    pub projects: BTreeMap<ProjectId, Place>,
    pub agents: BTreeMap<AgentId, ProjectId>,
    /// What a worker found at a folder.
    pub looked: BTreeMap<Place, Looked>,
}
/// (`workspace::Looked`, and the `checkouts::Known` of its repository.)
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looked {
    /// The top of the checkout that it is in, and the folder that all checkouts of that repository share, **if both sides say so**.
    pub checkout: Option<(Place, Place)>,
    /// All of them as the repository has them on record, and which is the main one.
    pub on_record: Vec<(Place, bool)>,
}

fn world(model: &Model) -> Option<&World> {
    model.memory.world.get(&())
}
/// `policy::project_of`
pub fn project_of(model: &Model, agent: &AgentId) -> Option<ProjectId> {
    world(model)?.agents.get(agent).copied()
}
/// `workspace::folder_of`
pub fn folder_of(model: &Model, project: ProjectId) -> Result<&Place, Refusal> {
    world(model).and_then(|it| it.projects.get(&project)).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {project}.")))
}
/// The folder in the main checkout that stands for this real one. `None`: it isn't there, or nobody has looked yet.
/// (`workspace` has all that this takes in `looked` and `repositories`, and offers it to nobody yet. **Not by way of `roots` or
/// `others_of`:** those say who gets into another checkout, and whose a folder is doesn't depend on who asks.)
pub fn main_of(model: &Model, folder: &Place) -> Option<Place> {
    world(model)?.looked.get(folder).map(|it| in_main(folder, it))
}
/// `repo-worktree/service-a` is `repo/service-a`, and not all of `repo`. A checkout that its repository doesn't know is a folder like
/// any other.
fn in_main(folder: &Place, looked: &Looked) -> Place {
    let main = || {
        let (top, shared) = looked.checkout.as_ref()?;
        looked.on_record.iter().find(|(it, _)| it == top)?;
        // (a repository without a main checkout is itself where its worktrees come together, as in v1)
        let main = looked.on_record.iter().find(|(_, is_main)| *is_main).map_or(shared, |(main, _)| main);
        main.inside(top.way_to(folder)?)
    };
    main().unwrap_or_else(|| folder.clone())
}
/// All of this machine's. (`workspace.projects`, which it doesn't offer yet.)
pub fn projects(model: &Model) -> impl Iterator<Item = ProjectId> {
    world(model).into_iter().flat_map(|it| it.projects.keys().copied())
}

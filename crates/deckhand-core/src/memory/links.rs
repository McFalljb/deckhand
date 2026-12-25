//! Which projects find each other's notes and chats. A link is between two folders and not between two ids: a project that is taken off
//! the list and comes back has another id, and is still the same one. It goes both ways, and nobody gets any further by it than to
//! the other one.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    command::{desk::Done, library::MemoryLinkProjects},
    error::{ErrorCode, Refusal},
    id::ProjectId,
    table::Table,
    view::{MemoryLink, ProjectRow, SettingsView},
};
use serde::{Deserialize, Serialize};

use super::{Memory, News, home_of, joins};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::{Model, place::Place},
    views::See,
};

/// (That it is there is all that is known of one.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {}

/// Both in one order, so that each link is there once.
fn pair(one: Place, other: Place) -> (Place, Place) {
    if one < other { (one, other) } else { (other, one) }
}

impl Memory {
    pub(super) fn linked_to(&self, project: &Place) -> BTreeSet<Place> {
        let other = |(one, other): &(Place, Place)| if one == project { Some(other.clone()) } else { (other == project).then(|| one.clone()) };
        self.links.iter().filter_map(|(pair, _)| other(pair)).collect()
    }
    pub(super) fn check_links(&self) {
        assert!(self.links.iter().all(|((one, other), _)| one < other), "a link is there twice, or leads to itself");
    }
}

/// The folder that stands for a project, as somebody has just looked: it is on this machine, and there.
fn present(cx: &Cx<'_>, project: ProjectId) -> Result<Place, Refusal> {
    let folder = joins::folder_of(cx.model, project)?;
    joins::main_of(cx.model, folder).ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("The folder of {project} isn't there, or nobody could look at it yet.")))
}

impl Handle for MemoryLinkProjects {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        // (a link to a folder that is gone can still be taken away)
        let folder = |project| if self.linked { present(cx, project) } else { home_of(cx.model, project) };
        let (one, other) = (folder(self.project)?, folder(self.other)?);
        if one == other {
            return Err(Refusal::new(ErrorCode::BadArguments, "These are one project already: a worktree has the notes and chats of its main one."));
        }
        let pair = pair(one, other);
        let links = &mut cx.model.memory.links;
        // (whether one of a newer Deckhand that nobody can read here is there or not, the user has just decided anew)
        links.let_go_of(|key| key == Some(&pair));
        if self.linked != links.get(&pair).is_some() {
            if self.linked {
                links.insert(pair, Link {});
            } else {
                links.remove(&pair);
            }
            cx.tell(News::Links);
        }
        Ok(Done {}.into())
    }
}

/// Each project by the folder that stands for it. Several can have the same: a repository and its worktrees.
fn by_home(model: &Model, projects: impl Iterator<Item = ProjectId>) -> BTreeMap<Place, Vec<ProjectId>> {
    let mut all: BTreeMap<Place, Vec<ProjectId>> = BTreeMap::new();
    for (home, project) in projects.filter_map(|project| Some((home_of(model, project).ok()?, project))) {
        all.entry(home).or_default().push(project);
    }
    all
}
pub fn in_projects(see: &See<'_>, rows: &mut Table<ProjectId, ProjectRow>) {
    let memory = &see.model.memory;
    if memory.links.is_empty() {
        return;
    }
    let homes = by_home(see.model, rows.0.keys().copied());
    for (home, projects) in &homes {
        let linked: Vec<_> = memory.linked_to(home).iter().filter_map(|other| homes.get(other)).flatten().copied().collect();
        for project in projects.iter().filter(|_| !linked.is_empty()) {
            rows.0.get_mut(project).expect("it is from there").linked = Some(linked.clone());
        }
    }
}
/// Each link once, by the project at that very folder, or else the first of its worktrees. One to a folder that is no project any more
/// counts again as soon as it is one.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let memory = &see.model.memory;
    if memory.links.is_empty() {
        return;
    }
    let homes = by_home(see.model, joins::projects(see.model));
    let named = |home: &Place| {
        let all = homes.get(home)?;
        all.iter().find(|project| joins::folder_of(see.model, **project).is_ok_and(|it| it == home)).or(all.first()).copied()
    };
    view.memory_links = memory.links.iter().filter_map(|((one, other), _)| Some(MemoryLink { project: named(one)?, other: named(other)? })).collect();
}

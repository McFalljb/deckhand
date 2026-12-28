//! Which projects find each other's notes and chats. A link is between two folders, each of which stands for a project
//! (`workspace::main_of`), and not between two ids: a repository and its worktrees are one project, and one that is taken off the list and
//! comes back is still the same. When such a folder goes elsewhere, the link goes along. It goes both ways, and nobody gets any further
//! by it than to the other one.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Target, offers},
    command::{CommandArgs, desk::Done, library::MemoryLinkProjects},
    error::{ErrorCode, Refusal},
    id::{ChangeId, ProjectId},
    policy::Reach,
    table::Table,
    view::{MemoryLink, ProjectRow, SettingsView},
};
use serde::{Deserialize, Serialize};

use super::{Memory, News, note};
use crate::{
    engine::{Cx, Handle, Outcome, tokens::Given},
    model::{Model, place::Place},
    policy,
    views::See,
    workspace,
};

/// Two folders in order, so that each link is there once. A row that has them otherwise can't be read, and links nothing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "(Place, Place)")]
pub struct Pair(Place, Place);
impl TryFrom<(Place, Place)> for Pair {
    type Error = &'static str;
    fn try_from((one, other): (Place, Place)) -> Result<Self, Self::Error> {
        if one < other { Ok(Self(one, other)) } else { Err("a link is between two folders, in order") }
    }
}
impl Pair {
    /// `None`: they are one.
    fn of(one: Place, other: Place) -> Option<Self> {
        Self::try_from(if one < other { (one, other) } else { (other, one) }).ok()
    }
}
/// (That it is there is all that is known of one.)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Link {}

impl Memory {
    pub(super) fn linked_to(&self, project: &Place) -> BTreeSet<Place> {
        let other = |Pair(one, other): &Pair| if one == project { Some(other.clone()) } else { (other == project).then(|| one.clone()) };
        self.links.iter().filter_map(|(pair, _)| other(pair)).collect()
    }
    /// Projects went from one place to another, all at once.
    pub(super) fn go_along(&mut self, went: &[(Place, Place)], now: ChangeId) {
        let to = |at: Place| went.iter().find(|(from, _)| *from == at).map_or(at.clone(), |(_, to)| to.clone());
        for Pair(one, other) in self.links.remove_each(|Pair(one, other), _| went.iter().any(|(from, _)| [one, other].contains(&from))) {
            // (one of them can have gone to where the other was)
            if let Some(pair) = Pair::of(to(one), to(other)) {
                self.links.insert(pair, Link {});
            }
        }
        // (what they had forgotten goes along before their notes: those are looked at by what is forgotten where they are then)
        self.forgotten.change_each(|_, it| it.owner.iter_mut().for_each(|owner| owner.went(went)));
        note::go_along(self, went, now);
    }
}

/// The folders that this is about. Refused if it can't be done, whoever asks. **Two are linked only if both are here,** as somebody has just
/// looked. To take a link away it is enough to know which one is meant: a disk can be away.
fn ends(cx: &Cx<'_>, MemoryLinkProjects { project, other, linked }: &MemoryLinkProjects) -> Result<Pair, Refusal> {
    let end = |project: ProjectId| {
        workspace::is_listed(cx.model, project)?;
        let main = workspace::main_of(cx.model, project).filter(|_| !linked || workspace::is_here(cx.model, project));
        main.cloned().ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("The folder of {project} isn't there, or nobody could look at it yet.")))
    };
    let one_project = || Refusal::new(ErrorCode::BadArguments, "These are one project already: a worktree has the notes and chats of its main one.");
    let pair = Pair::of(end(*project)?, end(*other)?).ok_or_else(one_project)?;
    // (one that a newer Deckhand wrote can be there: `find`)
    if !linked && cx.model[Memory].links.find(&pair).is_none() {
        return Err(Refusal::new(ErrorCode::NotFound, format!("{project} and {other} aren't linked.")));
    }
    Ok(pair)
}
impl Handle<Memory> for MemoryLinkProjects {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (nobody is asked about what can't be done, and whoever may not do it isn't told what is linked)
        if offers(cx.caller.asker(&Given(cx.model)), Self::NAME) {
            ends(cx, self)?;
        }
        Ok(Target::new(Reach::OwnSession, Is::Deckhand))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let Ok(Pair(one, other)) = ends(cx, self) else { return Self::NAME.about().into() };
        let both = format!("{} and {}", cx.see().named(&one), cx.see().named(&other));
        if self.linked { format!("Let {both} find each other's chats and notes.") } else { format!("Let {both} no longer find each other's chats and notes.") }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let pair = ends(cx, &self)?;
        let links = &mut cx.model[Memory].links;
        links.let_go_of(|key| key == Some(&pair));
        if self.linked != links.get(&pair).is_some() {
            match self.linked {
                true => _ = links.insert(pair, Link {}),
                false => _ = links.remove(&pair),
            }
            tells(cx);
            cx.tell(News::Links);
        }
        Ok(Done {}.into())
    }
}

/// Which projects are nearer to each other than others: those that are one, like a repository and its worktrees, and those that are linked.
fn near(model: &Model) -> BTreeMap<(ProjectId, ProjectId), Reach> {
    let mut homes: BTreeMap<&Place, Vec<ProjectId>> = BTreeMap::new();
    workspace::mains(model).for_each(|(project, main)| homes.entry(main).or_default().push(project));
    let linked = model[Memory].links.iter().filter_map(|(Pair(one, other), _)| Some((homes.get(one)?, homes.get(other)?, Reach::LinkedProjects)));
    let all = homes.values().map(|all| (all, all, Reach::SameProject)).chain(linked);
    let pairs = all.flat_map(|(ones, others, at)| ones.iter().flat_map(move |one| others.iter().map(move |other| ((*one.min(other), *one.max(other)), at))));
    pairs.filter(|((one, other), _)| one != other).collect()
}
/// Stages bidirectional project memory links offline without requiring live folder scans.
/// Fails closed if any link is invalid, self-referential, or points at Chats or a harness account.
pub fn brings_links(cx: &mut Cx<'_>, pairs: Vec<(Place, Place)>) -> Result<usize, Refusal> {
    if cx.model[Memory].links.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Stored project links cannot be read."));
    }
    let chats = workspace::chats(cx.model).cloned();
    let accounts: Vec<_> = workspace::account_roots(cx.model).cloned().collect();
    let mut validated = BTreeSet::new();
    for (one, other) in pairs {
        for place in [&one, &other] {
            if chats.as_ref() == Some(place) {
                return Err(Refusal::new(ErrorCode::WrongKind, "Chats cannot be linked as a project."));
            }
            if accounts.iter().any(|account| account.way_to(place).is_some() || place.way_to(account).is_some()) {
                return Err(Refusal::new(ErrorCode::NoAccess, "A harness account folder cannot be linked as a project."));
            }
        }
        let pair = Pair::of(one, other).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "A project cannot be linked to itself."))?;
        validated.insert(pair);
    }
    let mut added = 0;
    for pair in validated {
        if cx.model[Memory].links.get(&pair).is_none() {
            cx.model[Memory].links.insert(pair, Link {});
            added += 1;
        }
    }
    if added > 0 {
        tells(cx);
    }
    Ok(added)
}

/// All stored project link pairs in canonical order.
pub fn linked_pairs(model: &Model) -> Vec<(Place, Place)> {
    model[Memory].links.iter().map(|(Pair(one, other), _)| (one.clone(), other.clone())).collect()
}

/// An agent has less at once when a link is taken away that whoever started it needs to get to it.
pub fn tells(cx: &mut Cx<'_>) {
    policy::near(cx, near(cx.model));
}
pub fn check(model: &Model) {
    let is_here = |project| workspace::folder_of(model, project).is_ok();
    let told = policy::all_near(model).filter(|((one, other), _)| is_here(*one) && is_here(*other));
    assert!(told.eq(near(model).iter()), "agents get to other projects than those that are linked");
}

// ---- views

/// Those that a project is linked to, worktrees and all.
pub fn in_projects(see: &See<'_>, rows: &mut Table<ProjectId, ProjectRow>) {
    let linked = policy::all_near(see.model).filter(|(_, at)| **at == Reach::LinkedProjects);
    for (project, other) in linked.flat_map(|((one, other), _)| [(one, other), (other, one)]) {
        if rows.0.contains_key(other)
            && let Some(row) = rows.0.get_mut(project)
        {
            row.linked.get_or_insert_default().push(*other);
        }
    }
}
/// Each link once, by the project at that very folder, or else the first of its worktrees. One to a project that isn't in the list is
/// shown again as soon as that is.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let named = |home: &Place| {
        let there = workspace::mains(see.model).filter(|(project, main)| *main == home && workspace::is_listed(see.model, *project).is_ok());
        there.map(|(project, _)| project).min_by_key(|project| (workspace::folder_of(see.model, *project) != Ok(home), *project))
    };
    let links = see.model[Memory].links.iter();
    view.memory_links = links.filter_map(|(Pair(one, other), _)| Some(MemoryLink { project: named(one)?, other: named(other)? })).collect();
}

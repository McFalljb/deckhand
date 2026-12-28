//! One choice of folders. Check every path before making directories, then publish all the choices in one unit.

use std::{collections::BTreeMap, time::Duration};

use deckhand_protocol::{
    command::desk::{
        Done, FolderChoice,
        FolderKind::{self, *},
        FolderSet,
    },
    error::{ErrorCode, Refusal},
    view::FolderRow,
};
use serde::{Deserialize, Serialize};

use super::{Harnesses, setup};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last, folders_above, not_made},
        },
        on,
    },
    model::{Model, place::Place},
    views::See,
    workspace::{self, Held},
};

const SUBFOLDERS: [(FolderKind, &str); 4] = [(Jobs, "jobs"), (Memory, "memory"), (Atlas, "atlas"), (Chats, "chats")];

#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Choices {
    pub seen: bool,
    chosen: BTreeMap<FolderKind, Place>,
}
impl Choices {
    fn effective(&self, home: &Place) -> BTreeMap<FolderKind, Place> {
        let mut all = self.chosen.clone();
        if let Some(main) = self.chosen.get(&Main) {
            for (kind, name) in SUBFOLDERS {
                if let Some(at) = main.inside(name) {
                    all.entry(kind).or_insert(at);
                }
            }
        } else if let Some(at) = home.inside("Chats") {
            all.entry(Chats).or_insert(at);
        }
        all
    }
}
fn choices(model: &Model) -> Choices {
    model[Harnesses].folders.get(&()).cloned().unwrap_or_default()
}
/// The effective location, including the user's overrides and the default Chats without a main folder.
pub fn folder(model: &Model, kind: FolderKind) -> Option<Place> {
    choices(model).effective(&model.engine.setup().home).remove(&kind)
}
/// Whether the first-run setup sheet has already been completed or dismissed.
pub fn setup_seen(model: &Model) -> bool {
    model[Harnesses].folders.get(&()).is_some_and(|it| it.seen)
}
/// Stages folder choices and setup completion offline without touching the filesystem or starting workers.
pub fn brings_folders(cx: &mut Cx<'_>, mut chosen: BTreeMap<FolderKind, Place>, seen: bool) -> Result<(), Refusal> {
    if cx.model[Harnesses].folders.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "Deckhand can't read the folder choices."));
    }
    if let Some(main) = chosen.get(&Main).cloned() {
        for (kind, name) in SUBFOLDERS {
            let default = main.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "The main folder's path is too long."))?;
            if chosen.get(&kind) == Some(&default) {
                chosen.remove(&kind);
            }
        }
    }
    let next = Choices { seen, chosen };
    let effective = next.effective(&cx.model.engine.setup().home);
    let accounts: Vec<_> = workspace::account_roots(cx.model).cloned().collect();
    for path in effective.values() {
        if accounts.iter().any(|account| account.way_to(path).is_some() || path.way_to(account).is_some()) {
            return Err(Refusal::new(ErrorCode::NoAccess, "Choose a folder outside the agent's account."));
        }
    }
    cx.model[Harnesses].folders.insert((), next);
    if seen {
        cx.model[Harnesses].sheet.remove(&());
    }
    publish(cx);
    Ok(())
}
pub(super) fn rows(see: &See<'_>) -> Vec<FolderRow> {
    let choices = choices(see.model);
    choices.effective(&see.model.engine.setup().home).into_iter().filter_map(|(folder, at)| Some(FolderRow { folder, path: see.file_of(&at)?, chosen: choices.chosen.contains_key(&folder) })).collect()
}
pub(super) fn publish(cx: &mut Cx<'_>) {
    let rows = choices(cx.model).effective(&cx.model.engine.setup().home);
    let held = rows.into_iter().filter_map(|(kind, at)| {
        Some((
            match kind {
                Main => Held::Main,
                Chats => Held::Chats,
                Jobs => Held::Jobs,
                Atlas => Held::Atlas,
                Memory => return None,
            },
            at,
        ))
    });
    workspace::holds_folders(cx, held);
    super::AllAbove::publish_roots(cx);
}

#[derive(Debug, PartialEq)]
struct Prepare {
    next: Choices,
    changed: BTreeMap<FolderKind, bool>,
    home: Place,
    accounts: Vec<Place>,
}
impl Handle<Harnesses> for FolderSet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        setup::may_change(cx)?;
        let finish = self.finish.unwrap_or(false);
        let mut next = choices(cx.model);
        let mut changed = BTreeMap::new();
        let first = FolderChoice { folder: self.folder, path: self.path, create: self.create };
        for choice in std::iter::once(first).chain(self.also.into_iter().flatten()) {
            if changed.insert(choice.folder, choice.create.unwrap_or(false)).is_some() {
                return Err(Refusal::new(ErrorCode::BadArguments, "Choose each folder once."));
            }
            match choice.path {
                None => {
                    next.chosen.remove(&choice.folder);
                }
                Some(path) => {
                    next.chosen.insert(choice.folder, Place::new(path.as_str()).expect("a host path"));
                }
            }
        }
        if finish && !(changed.contains_key(&Main) && changed.contains_key(&Chats) && next.chosen.contains_key(&Main)) {
            return Err(Refusal::new(ErrorCode::BadArguments, "Finish needs both Main and Chats."));
        }
        next.seen |= finish;
        let home = cx.model.engine.setup().home.clone();
        let accounts: Vec<_> = workspace::account_roots(cx.model).cloned().collect();
        cx.wait(on::work(Prepare { next, changed, home, accounts: accounts.clone() }), Set { finish, accounts })
    }
}
impl Work for Prepare {
    type Made = Choices;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(mut self, outside: &mut dyn Outside) -> Result<Choices, Refusal> {
        let files = outside.files();
        if let Some(main) = self.next.chosen.get(&Main).cloned() {
            for (kind, name) in SUBFOLDERS {
                let default = main.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "The main folder's path is too long."))?;
                if self.next.chosen.get(&kind) == Some(&default) {
                    self.next.chosen.remove(&kind);
                }
            }
        }
        let mut make = Vec::new();
        for (kind, path) in self.next.effective(&self.home) {
            let default = !self.next.chosen.contains_key(&kind) && self.next.chosen.contains_key(&Main);
            if !self.changed.contains_key(&kind) && !(default && self.changed.contains_key(&Main)) {
                continue;
            }
            // The last name must be a folder itself, not even a dangling link mistaken for a missing folder.
            let found = files.at(&path, Last::Itself)?;
            if self.accounts.iter().any(|account| [&path, &found.real].into_iter().any(|at| account.way_to(at).is_some() || at.way_to(account).is_some())) {
                return Err(Refusal::new(ErrorCode::NoAccess, "Choose a folder outside the agent's account."));
            }
            if files.is_secret(&path) || files.is_secret(&found.real) {
                return Err(Refusal::new(ErrorCode::CredentialsFile, "Choose a folder outside sign-ins."));
            }
            match found.is {
                Some(it) if it.kind != Kind::Folder => return Err(Refusal::new(ErrorCode::WrongKind, "Choose a folder, not a file.")),
                None if default || self.changed.get(&kind) == Some(&true) => make.push(found.real.clone()),
                None if kind != Chats => return Err(Refusal::new(ErrorCode::NotFound, "There is no such folder.")),
                _ => {}
            }
            if kind == Chats && !default && self.next.chosen.contains_key(&Chats) {
                self.next.chosen.insert(Chats, found.real);
            }
        }
        // Never replace a file or move what was in a previous folder. A failed create can leave empty directories only.
        for path in make {
            let below = path.inside("_").ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "That path is too long."))?;
            folders_above(files, &below).1.map_err(|not| not_made(path.name(), &not))?;
            if !files.at(&path, Last::Itself)?.is.is_some_and(|it| it.kind == Kind::Folder) {
                return Err(Refusal::new(ErrorCode::Stale, "The folder changed during setup."));
            }
        }
        Ok(self.next)
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Set {
    finish: bool,
    accounts: Vec<Place>,
}
impl Step for Set {
    type Came = Choices;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Choices, Refusal>) -> Outcome<Done> {
        let choices = came?;
        if !workspace::account_roots(cx.model).eq(&self.accounts) {
            return Err(Refusal::new(ErrorCode::Stale, "Account folders changed. Check the choices again."));
        }
        cx.model[Harnesses].folders.insert((), choices);
        if self.finish {
            cx.model[Harnesses].sheet.remove(&());
        }
        publish(cx);
        Ok(Done {}.into())
    }
}

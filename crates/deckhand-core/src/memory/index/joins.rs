//! **Stand-ins.** What this takes from M1's `memory` and from W3-A's `workspace` until they are joined. Each says by what the join
//! replaces it, and then this file goes.

use std::{collections::BTreeMap, sync::Arc};

use deckhand_files::acts::Over;
use deckhand_protocol::text::HarnessId;

use crate::{
    engine::io::files::{Files, Last},
    model::{Model, place::Place},
};

/// (`memory::SignIn`)
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SignIn {
    pub harness: HarnessId,
    pub folder: Option<Place>,
}

/// What M1 has in its tables: a test sets it.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    /// (`Memory::days`)
    pub days: u32,
    /// (`Memory::homes`: which folder in a main checkout stands for the one that an agent has worked in)
    pub homes: Arc<BTreeMap<Place, Place>>,
}
impl Default for Told {
    fn default() -> Self {
        Self { days: 365, homes: Arc::default() }
    }
}
pub fn told(model: &Model) -> Told {
    model.memory.index.get(&()).map(|it| it.told.clone()).unwrap_or_default()
}

/// The folder in the main checkout that stands for this real one: `repo-worktree/service-a` is `repo/service-a`. Only if the repository
/// says so, too. (`workspace::git::{belongs, read}` and M1's `in_main`, which know submodules, bare repositories and relative paths.)
pub fn main_of(files: &mut dyn Files, folder: &Place) -> Place {
    in_main(files, folder).unwrap_or_else(|| folder.clone())
}
fn in_main(files: &mut dyn Files, folder: &Place) -> Option<Place> {
    let mut top = folder.clone();
    while files.at(&top.inside(".git")?, Last::Itself).ok()?.is.is_none() {
        top = top.folder()?;
    }
    let git = top.inside(".git")?;
    let mut text = |at: &Place| Some(String::from_utf8(files.read(at, 4096, Over::Refuse).ok()?.bytes).ok()?.trim().to_owned());
    let own = Place::new(text(&git)?.strip_prefix("gitdir: ")?).ok()?;
    let is_known = Place::new(&text(&own.inside("gitdir")?)?).ok()? == git && own.folder()?.name() == "worktrees";
    let main = own.folder()?.folder()?.folder().filter(|_| is_known)?;
    main.inside(top.way_to(folder)?)
}

//! Which repository a folder belongs to, by git's own files. Git itself doesn't run here, and what is shown of a checkout is what git
//! says (`super::says`).
//!
//! **A folder can say anything of itself.** Whoever can write a `.git` file can name another repository in it. So a checkout
//! is one only if its repository says so, too ([`checkout_of`]): it has the `.git` folder itself, or the repository has a record of
//! this very `.git` file. A link counts as neither.
//!
//! **Each answers as `Ok(Some)`, `Ok(None)` or an error:** it is so, it surely isn't, or nobody could tell.

use std::collections::BTreeSet;

use deckhand_files::{acts::Over, credentials::SIGN_INS};
use deckhand_protocol::{
    command::desk::{WorktreeGit, WorktreeWork},
    error::{ErrorCode, Refusal},
};

use crate::{
    engine::io::files::{Files, Id, Inside, Kind, Last, Reach, SignIn, Thing},
    limits::CHECKOUTS_MAX,
    model::place::Place,
};

/// Git's own small files are never larger.
const SMALL: usize = 64 * 1024;

/// What a repository has on record. Its folder with the objects, which all of its checkouts share, tells it from another.
#[derive(Debug, Clone, PartialEq)]
pub struct Repository {
    pub is: Id,
    /// The first is the main one, if there is any.
    pub checkouts: Vec<Checkout>,
    /// Those that are on record, and nobody could tell what they are.
    unread: BTreeSet<Record>,
    /// Whether it has other records, too.
    more: Option<Lacks>,
}
/// Why a list may lack something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lacks {
    /// There are more than Deckhand shows.
    More,
    /// Not all could be read.
    Unread,
}
/// The name that git gave a checkout's record. The main one has none.
type Record = Option<String>;
#[derive(Debug, Clone, PartialEq)]
pub struct Checkout {
    /// The real one, where its `.git` is.
    pub folder: Place,
    record: Record,
    /// This very folder. `None`: it isn't there, or something else is. Git still has its record.
    pub is: Option<Id>,
    /// It is in an agent's folder, or holds a sign-in: only whoever sits here sees it.
    pub guarded: bool,
    /// The last look saw it. Nobody gets at one that the last look couldn't tell of.
    pub sure: bool,
    /// What git said of this very checkout. `None`: nothing yet.
    pub git: Option<WorktreeGit>,
    pub work: Option<WorktreeWork>,
}
impl Checkout {
    pub fn is_main(&self) -> bool {
        self.record.is_none()
    }
    /// A bare repository itself, for a list: it is no checkout, and nobody works there.
    pub fn bare(folder: Place, git: WorktreeGit) -> Self {
        Self { folder, record: None, is: None, guarded: false, sure: true, git: Some(git), work: None }
    }
}
impl Repository {
    pub fn lacks(&self) -> Option<Lacks> {
        self.more.or((!self.unread.is_empty()).then_some(Lacks::Unread))
    }
    /// Takes over from what was known of the same repository: what git said of a checkout that is still the same, and those that nobody
    /// could tell of now.
    pub fn after(mut self, known: Vec<Checkout>) -> Self {
        for was in known {
            match self.checkouts.iter_mut().find(|it| it.record == was.record) {
                Some(it) if it.is == was.is => (it.git, it.work) = (was.git, was.work),
                Some(_) => {}
                None if self.more.is_some() || self.unread.contains(&was.record) => self.checkouts.push(Checkout { sure: false, ..was }),
                None => {}
            }
        }
        self.checkouts.sort_by_key(|it| it.record.is_some());
        self.checkouts.truncate(CHECKOUTS_MAX);
        self
    }
}

fn text(files: &mut dyn Files, at: &Place) -> Result<Option<String>, Refusal> {
    match files.read(at, SMALL, Over::Refuse) {
        Ok(read) => Ok(String::from_utf8(read.bytes).ok().map(|text| text.trim().into())),
        Err(why) if why.code() == ErrorCode::NotFound => Ok(None),
        Err(why) => Err(why),
    }
}
fn there(files: &mut dyn Files, at: &Place, last: Last) -> Result<Option<(Place, Thing)>, Refusal> {
    files.at(at, last).map(|found| found.is.map(|is| (found.real, is)))
}
/// Where `path` leads from this folder: git writes whole paths, and with `worktree.useRelativePaths` others.
pub fn from(folder: &Place, path: &str) -> Option<Place> {
    if path.starts_with('/') { Place::new(path).ok() } else { Place::new(&format!("{}/{path}", folder.path().to_str()?)).ok() }
}
fn within(folder: &Place, name: &str) -> Place {
    folder.inside(name).expect("a name of git's own")
}
/// Where this leads that git wrote down, seen from there.
fn leads(files: &mut dyn Files, folder: &Place, path: &str) -> Result<Option<Place>, Refusal> {
    let Some(to) = from(folder, path) else { return Ok(None) };
    Ok(there(files, &to, Last::Followed)?.map(|(real, _)| real))
}

/// What the `.git` of this folder names: the folder with a checkout's own things, and the one that all of them share.
fn named(files: &mut dyn Files, top: &Place) -> Result<Option<(Place, Place)>, Refusal> {
    let git = within(top, ".git");
    let Some((real, is)) = there(files, &git, Last::Followed)? else { return Ok(None) };
    if is.kind == Kind::Folder {
        return Ok(Some((real.clone(), real)));
    }
    let said = text(files, &git)?;
    let Some(to) = said.as_deref().and_then(|text| text.strip_prefix("gitdir:")) else { return Ok(None) };
    let Some(own) = leads(files, top, to.trim())? else { return Ok(None) };
    // (a submodule's has none, and is a repository of its own)
    let shared = match text(files, &within(&own, "commondir"))? {
        Some(to) => leads(files, &own, &to)?,
        None => Some(own.clone()),
    };
    Ok(shared.map(|shared| (own, shared)))
}

/// The nearest folder at or above this real one that has a `.git`, and the repository of that, if both sides say so.
pub fn belongs(files: &mut dyn Files, folder: &Place) -> Result<Option<(Place, Place)>, Refusal> {
    let mut top = Some(folder.clone());
    while let Some(at) = top {
        if there(files, &within(&at, ".git"), Last::Itself)?.is_some() {
            return Ok(checkout_of(files, &at)?.map(|common| (at, common)));
        }
        top = at.folder();
    }
    Ok(None)
}

/// The folder of a repository's main checkout: where its `.git` is, or as its settings have it, which a submodule's do. A bare one has
/// none.
fn main_of(files: &mut dyn Files, common: &Place) -> Result<Option<Place>, Refusal> {
    if common.name() == ".git" {
        return Ok(common.folder());
    }
    let settings = text(files, &within(common, "config"))?.unwrap_or_default();
    match settings.lines().find_map(|line| line.trim().strip_prefix("worktree")?.trim_start().strip_prefix('=')) {
        Some(folder) => leads(files, common, folder.trim()),
        None => Ok(None),
    }
}

/// What stands for this real folder in the main checkout of its repository, or itself: as `Workspace::main_of` has it once somebody looked.
pub fn stands_for(files: &mut dyn Files, folder: &Place) -> Result<Option<Place>, Refusal> {
    let Some((top, common)) = belongs(files, folder)? else { return Ok(Some(folder.clone())) };
    if within(&top, ".git") == common {
        return Ok(Some(folder.clone()));
    }
    let main = match main_of(files, &common)? {
        Some(main) => checkout(files, main, &common, None)?.folder,
        // (those of a repository without a main one come together where that is itself)
        None => common,
    };
    Ok(top.way_to(folder).and_then(|way| main.inside(way)))
}

/// The repository that this real folder is a checkout of, if both sides say so.
pub fn checkout_of(files: &mut dyn Files, top: &Place) -> Result<Option<Place>, Refusal> {
    let git = within(top, ".git");
    let Some((real, is)) = there(files, &git, Last::Itself)? else { return Ok(None) };
    match is.kind {
        Kind::Folder => Ok((real == git).then_some(git)),
        Kind::File => {
            let Some((own, common)) = named(files, top)? else { return Ok(None) };
            if own == common {
                return Ok((main_of(files, &common)?.as_ref() == Some(top)).then_some(common));
            }
            if own.folder() != Some(within(&common, "worktrees")) {
                return Ok(None);
            }
            let Some(back) = text(files, &within(&own, "gitdir"))?.and_then(|back| from(&own, &back)) else { return Ok(None) };
            let back = there(files, &back, Last::Itself)?;
            Ok(back.is_some_and(|(at, it)| at == git && it.id == is.id).then_some(common))
        }
        Kind::Link | Kind::Other => Ok(None),
    }
}

/// All of its checkouts, as the repository itself has them on record. `common`: as `belongs` says it.
pub fn read(files: &mut dyn Files, common: &Place) -> Result<Option<Repository>, Refusal> {
    let Some((_, is)) = there(files, common, Last::Itself)?.filter(|(_, is)| is.kind == Kind::Folder) else { return Ok(None) };
    let mut found = Repository { is: is.id, checkouts: vec![], unread: BTreeSet::new(), more: None };
    let mut add = |record: Record, one: Result<Option<Checkout>, Refusal>| match one {
        Ok(one) => found.checkouts.extend(one),
        Err(_) => drop(found.unread.insert(record)),
    };
    let main = main_of(files, common).and_then(|folder| folder.map(|folder| checkout(files, folder, common, None)).transpose());
    add(None, main);
    let nowhere = Reach { entries: CHECKOUTS_MAX, depth: 0, enters: &|_| false };
    let more = match files.list(&within(common, "worktrees"), &nowhere) {
        Ok(list) => {
            for record in list.entries.iter().filter(|record| record.is.kind == Kind::Folder) {
                let Some((own, name)) = record.way.from(&list.item.at).zip(record.way.text()) else { continue };
                add(Some(name.into()), on_record(files, &own, common, name));
            }
            (list.inside != Inside::All).then_some(Lacks::More)
        }
        // (a repository that never had another one has no such folder)
        Err(why) if why.code() == ErrorCode::NotFound => None,
        Err(_) => Some(Lacks::Unread),
    };
    found.more = more.or((found.checkouts.len() > CHECKOUTS_MAX).then_some(Lacks::More));
    Ok(Some(found))
}
/// `own`: the folder with this checkout's own things.
fn on_record(files: &mut dyn Files, own: &Place, common: &Place, name: &str) -> Result<Option<Checkout>, Refusal> {
    let git = text(files, &within(own, "gitdir"))?.and_then(|git| from(own, &git));
    git.and_then(|git| git.folder()).map(|folder| checkout(files, folder, common, Some(name.into()))).transpose()
}
fn checkout(files: &mut dyn Files, folder: Place, common: &Place, record: Record) -> Result<Checkout, Refusal> {
    let found = there(files, &folder, Last::Followed)?.filter(|(_, is)| is.kind == Kind::Folder);
    let mut it = Checkout { folder, record, is: None, guarded: false, sure: true, git: None, work: None };
    let Some((real, is)) = found else { return Ok(it) };
    it.folder = real;
    // (another folder can have been put in its place)
    it.is = (checkout_of(files, &it.folder)?.as_ref() == Some(common)).then_some(is.id);
    it.guarded = matches!(is.sign_in, SignIn::Is | SignIn::Holds | SignIn::Agents);
    // (an account that nobody listed: v1's `fs_credential_holder`)
    for name in SIGN_INS {
        it.guarded |= there(files, &within(&it.folder, name), Last::Itself)?.is_some();
    }
    Ok(it)
}

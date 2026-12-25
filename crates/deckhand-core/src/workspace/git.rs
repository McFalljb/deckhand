//! Which repository a folder belongs to, by git's own files. Git itself doesn't run here.
//!
//! **A folder can say anything of itself.** Whoever can write a `.git` file can name another repository in it. So a checkout
//! is one only if its repository says so, too ([`checkout_of`]): it has the `.git` folder itself, or the repository has a record of
//! this very `.git` file. A link counts as neither.

use deckhand_files::{acts::Over, credentials::SIGN_INS};
use deckhand_protocol::text::Line;

use crate::{
    engine::io::files::{Files, Found, Inside, Kind, Last, Reach, SignIn, Thing},
    limits::CHECKOUTS_MAX,
    model::place::Place,
};

/// Git's own small files are never larger.
const SMALL: usize = 64 * 1024;

/// A repository, as its files have it. What only git can say is `super::Worked`.
#[derive(Debug, Clone, PartialEq)]
pub struct Repository {
    /// Its folder with the objects, which all of its checkouts share. It is what tells one repository from another.
    pub common: Place,
    /// The first is the main one, if there is any.
    pub checkouts: Vec<Checkout>,
    /// It has no more than those.
    pub whole: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Checkout {
    /// The real one, where its `.git` is.
    pub folder: Place,
    pub main: bool,
    pub head: Head,
    pub locked: bool,
    /// Its folder isn't there. Git still has its record.
    pub missing: bool,
    /// It is in an agent's folder, or where a key is: only whoever sits here sees it.
    pub guarded: bool,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Head {
    Branch(Line),
    /// At this commit.
    Detached(Line),
    Unknown,
}

fn text(files: &mut dyn Files, at: &Place) -> Option<String> {
    let read = files.read(at, SMALL, Over::Refuse).ok()?;
    String::from_utf8(read.bytes).ok().map(|text| text.trim().into())
}
fn there(files: &mut dyn Files, at: &Place, last: Last) -> Option<(Place, Thing)> {
    let Found { real, is } = files.at(at, last).ok()?;
    is.map(|is| (real, is))
}
/// Where `path` leads from this folder: git writes whole paths, and with `worktree.useRelativePaths` others.
fn from(folder: &Place, path: &str) -> Option<Place> {
    if path.starts_with('/') { Place::new(path).ok() } else { Place::new(&format!("{}/{path}", folder.path().to_str()?)).ok() }
}

/// What the `.git` of this folder names: the folder with a checkout's own things, and the one that all of them share.
fn named(files: &mut dyn Files, top: &Place) -> Option<(Place, Place)> {
    let git = top.inside(".git")?;
    let (real, is) = there(files, &git, Last::Followed)?;
    if is.kind == Kind::Folder {
        return Some((real.clone(), real));
    }
    let own = from(top, text(files, &git)?.strip_prefix("gitdir:")?.trim())?;
    let own = there(files, &own, Last::Followed)?.0;
    // (a submodule's has none, and is a repository of its own)
    let shared = match own.inside("commondir").and_then(|file| text(files, &file)) {
        Some(to) => there(files, &from(&own, &to)?, Last::Followed)?.0,
        None => own.clone(),
    };
    Some((own, shared))
}

/// The nearest folder at or above this real one that has a `.git`, and the repository of that, if both sides say so.
pub fn belongs(files: &mut dyn Files, folder: &Place) -> Option<(Place, Place)> {
    let mut top = Some(folder.clone());
    while let Some(at) = top {
        if there(files, &at.inside(".git")?, Last::Itself).is_some() {
            return checkout_of(files, &at).map(|common| (at, common));
        }
        top = at.folder();
    }
    None
}

/// The folder of a repository's main checkout: where its `.git` is, or as its settings have it, which a submodule's do. A bare one has
/// none.
fn main_of(files: &mut dyn Files, common: &Place) -> Option<Place> {
    if common.name() == ".git" {
        return common.folder();
    }
    let settings = text(files, &common.inside("config")?)?;
    let folder = settings.lines().find_map(|line| line.trim().strip_prefix("worktree")?.trim_start().strip_prefix('='))?;
    there(files, &from(common, folder.trim())?, Last::Followed).map(|(real, _)| real)
}

/// The repository that this real folder is a checkout of, if both sides say so.
pub fn checkout_of(files: &mut dyn Files, top: &Place) -> Option<Place> {
    let git = top.inside(".git")?;
    let (real, is) = there(files, &git, Last::Itself)?;
    match is.kind {
        Kind::Folder => (real == git).then_some(git),
        Kind::File => {
            let (own, common) = named(files, top)?;
            if own == common {
                return (main_of(files, &common)? == *top).then_some(common);
            }
            let is_record = common.inside("worktrees").is_some_and(|all| own.folder() == Some(all));
            let back = is_record.then(|| text(files, &own.inside("gitdir")?)).flatten()?;
            let back = there(files, &from(&own, &back)?, Last::Itself)?;
            (back.0 == git && back.1.id == is.id).then_some(common)
        }
        Kind::Link | Kind::Other => None,
    }
}

/// All of its checkouts, as the repository itself has them on record. `common`: as `belongs` says it.
pub fn read(files: &mut dyn Files, common: &Place) -> Repository {
    let mut checkouts = vec![];
    if let Some(folder) = main_of(files, common) {
        checkouts.push(checkout(files, folder, common, common, true));
    }
    let nowhere = Reach { entries: CHECKOUTS_MAX, depth: 0, enters: &|_| false };
    let records = common.inside("worktrees").and_then(|all| files.list(&all, &nowhere).ok());
    for record in records.iter().flat_map(|list| &list.entries) {
        let own = records.as_ref().and_then(|list| record.way.from(&list.item.at)).filter(|_| record.is.kind == Kind::Folder);
        let folder = own.as_ref().and_then(|own| from(own, &text(files, &own.inside("gitdir")?)?)?.folder());
        if let (Some(own), Some(folder)) = (own, folder) {
            checkouts.push(checkout(files, folder, &own, common, false));
        }
    }
    let is_cut = checkouts.len() > CHECKOUTS_MAX || records.as_ref().is_some_and(|list| list.inside != Inside::All);
    checkouts.truncate(CHECKOUTS_MAX);
    // (a repository that never had another one has no such folder)
    let mut has_records = || common.inside("worktrees").is_some_and(|all| there(files, &all, Last::Itself).is_some());
    let whole = !is_cut && (records.is_some() || !has_records());
    Repository { common: common.clone(), checkouts, whole }
}
fn checkout(files: &mut dyn Files, folder: Place, own: &Place, common: &Place, main: bool) -> Checkout {
    let found = there(files, &folder, Last::Followed).filter(|(_, is)| is.kind == Kind::Folder);
    let (folder, sign_in) = found.map_or((folder, None), |(real, is)| (real, Some(is.sign_in)));
    // (another folder can have been put in its place)
    // (an account that nobody listed: v1's `fs_credential_holder`)
    let holds_one = SIGN_INS.iter().any(|name| folder.inside(name).is_some_and(|file| there(files, &file, Last::Itself).is_some()));
    let missing = sign_in.is_none() || checkout_of(files, &folder).as_ref() != Some(common);
    let is_locked = own.inside("locked").is_some_and(|file| there(files, &file, Last::Itself).is_some());
    Checkout { main, head: head(files, own), locked: !main && is_locked, missing, guarded: holds_one || sign_in.is_some_and(|it| it != SignIn::No), folder }
}
/// `own`: the folder with a checkout's own things.
fn head(files: &mut dyn Files, own: &Place) -> Head {
    let Some(text) = own.inside("HEAD").and_then(|file| text(files, &file)) else { return Head::Unknown };
    match text.strip_prefix("ref:").map(|to| to.trim().strip_prefix("refs/heads/")) {
        Some(Some(branch)) => Head::Branch(Line::cleaned(branch)),
        None if text.len() >= 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit()) => Head::Detached(Line::cleaned(&text)),
        _ => Head::Unknown,
    }
}

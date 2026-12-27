//! Copy only listed items. Links stay links. What was skipped, what failed, and where the copy stopped are distinct.

use super::{
    Bounds, For, Workspace, changed,
    place::{self, Spot},
    reach,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Inside, Item, Kind, Last, Listed, Reach, SignIn},
        },
        on,
    },
    model::place::{Place, Way},
};
use deckhand_protocol::{
    authority::Target,
    command::files::{FileCopy, FileCopyReply, PathProblem},
    error::{ErrorCode, Refusal},
    text::{FileArg, Line},
};
use std::{sync::Arc, time::Duration};

/// Large trees are compared by a digest of the exact list, including names, identities and file stamps. Only workers build it.
pub fn digest(list: &Listed) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    Sha256::digest(serde_json::to_vec(list).expect("a file list")).into()
}

const ENTRIES: usize = 20_000;
fn large() -> Refusal {
    Refusal::new(ErrorCode::TooLarge, "One copy may have 20,000 items, 24 levels of folders and 2 GiB of files.")
}
fn problem(way: &Way, why: &str) -> PathProblem {
    let path = way.text().and_then(|name| FileArg::new(name).ok()).unwrap_or_else(|| FileArg::new("(unprintable name)").unwrap());
    PathProblem { path, why: Line::cleaned(why) }
}
/// A dock's snapshot always leaves out secrets, as does a drop from outside the project.
pub fn list(files: &mut dyn Files, item: Item, here: bool, outside: bool) -> Result<(Listed, Vec<PathProblem>), Refusal> {
    if item.is.kind == Kind::Other {
        return Err(Refusal::new(ErrorCode::WrongKind, "Copy a file, folder or link."));
    }
    if item.is.sign_in == SignIn::Is || (!here || outside) && files.is_secret(&item.at) {
        return Err(place::secret());
    }
    if item.is.size > 2 << 30 {
        return Err(large());
    }
    if item.is.kind != Kind::Folder {
        return Ok((Listed::only(item), vec![]));
    }
    let git = |way: &Way| way.path().file_name().is_some_and(|it| it.eq_ignore_ascii_case(".git"));
    let mut list = files.list(&item.at, &Reach { entries: ENTRIES, depth: 24, enters: &|way| !git(way) })?;
    if list.item != item {
        return Err(place::stale());
    }
    if list.inside != Inside::All || list.entries.len() >= ENTRIES {
        return Err(large());
    }
    let mut skipped = vec![];
    let mut bytes = 0_u64;
    let mut skip: Option<Way> = None;
    let mut entries = vec![];
    for entry in list.entries {
        let way = &entry.way;
        if skip.as_ref().is_some_and(|parent| way.path().starts_with(parent.path())) {
            continue;
        }
        let private = entry.is.sign_in != SignIn::No || way.from(&item.at).is_some_and(|at| files.is_secret(&at));
        let why = if git(way) {
            "Git's own folder"
        } else if !here && private {
            return Err(place::secret());
        } else if entry.is.sign_in == SignIn::Is || outside && private {
            "A credential or private file"
        } else if entry.is.kind == Kind::Other {
            "Not a file, folder or link"
        } else {
            bytes = bytes.saturating_add(entry.is.size);
            if bytes > 2 << 30 || matches!(entry.inside, Some(Inside::More | Inside::Passed)) {
                return Err(large());
            }
            entries.push(entry);
            continue;
        };
        skipped.push(problem(way, why));
        skip = Some(entry.way);
    }
    list.entries = entries;
    Ok((list, skipped))
}
fn unique(files: &mut dyn Files, to: &mut Spot, folder: bool) -> Result<(), Refusal> {
    let name = to.at.name();
    let (stem, ext) = name.rfind('.').filter(|n| *n > 0 && !folder).map_or((name, ""), |n| name.split_at(n));
    for n in 1..=1000 {
        let name = if n == 1 { format!("{stem} copy{ext}") } else { format!("{stem} copy {n}{ext}") };
        let candidate = to.parent.inside(&name).ok_or_else(large)?;
        if files.at(&candidate, Last::Itself)?.is.is_none() {
            to.at = candidate;
            to.is = None;
            return Ok(());
        }
    }
    Err(place::taken())
}
#[derive(Debug, Clone, PartialEq)]
struct InspectCopy {
    from: Bounds,
    to: Bounds,
    unique: bool,
    outside: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct Copy {
    from: Spot,
    to: Spot,
    list: Arc<Listed>,
}
impl Handle<Workspace> for FileCopy {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        place::about(cx, &[(&self.from, For::TakeIn), (&self.to, For::Change)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<FileCopyReply> {
        let from = place::bound(cx, &self.from, For::TakeIn)?;
        let to = place::bound(cx, &self.to, For::Change)?;
        let outside = reach(cx.model, cx.caller, &place::path(cx, &self.from)?, For::TakeIn)?.root.is_none();
        cx.wait(on::work(InspectCopy { from, to, unique: self.unique == Some(true), outside }), Planned)
    }
}
impl Work for InspectCopy {
    type Made = (Copy, [u8; 32], Vec<PathProblem>);
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let from = Spot::look(files, &self.from, true)?;
        let mut to = Spot::look(files, &self.to, false)?;
        if to.at.folder().as_ref() != Some(&to.parent) {
            return Err(place::missing());
        }
        if to.is.is_some() {
            if !self.unique {
                return Err(place::taken());
            }
            unique(files, &mut to, from.item().is.kind == Kind::Folder)?;
        }
        if from.at.way_to(&to.at).is_some() {
            return Err(Refusal::new(ErrorCode::BadArguments, "A folder cannot be copied into itself."));
        }
        let (list, skipped) = list(files, from.item(), self.from.is_here(), self.outside)?;
        let tree = digest(&list);
        Ok((Copy { from, to, list: list.into() }, tree, skipped))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Planned;
impl Step for Planned {
    type Came = <InspectCopy as Work>::Made;
    type Reply = FileCopyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<FileCopyReply> {
        let (plan, tree, skipped) = came?;
        place::check(cx, &plan.from.at, For::TakeIn)?;
        place::check(cx, &plan.to.at, For::Change)?;
        if cx.needs_confirmation()
            && let Some(ask) = cx.confirm(Warning::new(&(&plan.from, tree, &plan.to), format!("Copy {} to {}?", cx.see().named(&plan.from.at), cx.see().named(&plan.to.at))))?
        {
            return Ok(ask);
        }
        cx.wait(on::work(plan), Copied(skipped))
    }
}
impl Work for Copy {
    type Made = (Place, u32, Vec<PathProblem>, Option<Line>);
    const POOL: Pool = Pool::Copies;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(120);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        self.from.verify(files)?;
        self.to.verify(files)?;
        let at = self.to.at;
        let done = files.copy(&self.list, &at).map_err(|not| files::not_made(at.name(), &not))?;
        let copied = 1 + done.reached - done.missing.len();
        let mut failed: Vec<_> = done.missing.into_iter().map(|(way, why)| problem(&way, &format!("{why:?}"))).collect();
        failed.extend(self.list.entries[done.reached..].iter().map(|entry| problem(&entry.way, "The copy stopped here or earlier.")));
        Ok((at, copied as u32, failed, done.stopped.map(|why| Line::cleaned(&format!("{why:?}")))))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Copied(Vec<PathProblem>);
impl Step for Copied {
    type Came = <Copy as Work>::Made;
    type Reply = FileCopyReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<FileCopyReply> {
        let (at, copied, failed, stopped) = came?;
        changed(cx, &at);
        Ok(FileCopyReply { path: cx.see().file(&at), copied: copied.into(), skipped: self.0, failed, stopped }.into())
    }
}

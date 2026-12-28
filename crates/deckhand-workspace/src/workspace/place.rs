//! Look first, in the caller's reach. An act names the actual item and the folder that held it at that look.

use super::{Bounds, For, News, Workspace, above, bounds, changed, checkouts::usual_base, reach, tree, unsaved_in};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Found, Id, Inside, Item, Kind, Last, New, NewFile, NewFolder, SignIn, Thing},
        },
        on,
    },
    model::place::Place,
};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        desk::{Done, PathReply, TextReply},
        files::{FileCopyPath, FileCreate, FileCreateFolder, FileMove, FileRevealOutside},
    },
    error::{ErrorCode, Refusal},
    message::{CallWhat, CopyText, RevealPath},
    policy::Reach,
    text::{FileArg, Text},
};
use serde::Serialize;
use std::time::Duration;

pub fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The file or its folder changed. Look again.")
}
pub fn taken() -> Refusal {
    Refusal::new(ErrorCode::AlreadyExists, "That name is already taken.")
}
pub fn missing() -> Refusal {
    Refusal::new(ErrorCode::NotFound, "There is no such file or folder.")
}
pub fn secret() -> Refusal {
    Refusal::new(ErrorCode::CredentialsFile, "This may hold a sign-in or key.")
}
pub fn target(at: Reach) -> Target {
    Target::new(at, Is::Thing { started: false, taken_over: false })
}
pub fn free(cx: &Cx<'_>, at: &Place) -> Result<(), Refusal> {
    if above(cx.model).any(|who| who.running_in(cx.model, at)) {
        return Err(Refusal::new(ErrorCode::Busy, "A program is running here. Close its tab first."));
    }
    if unsaved_in(cx, at).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, format!("{} has unsaved text. Save it first.", cx.see().named(at))));
    }
    Ok(())
}
pub fn check(cx: &Cx<'_>, at: &Place, what: For) -> Result<Reach, Refusal> {
    let reached = reach(cx.model, cx.caller, at, what)?;
    if what == For::Change && reached.readonly {
        return Err(Refusal::new(ErrorCode::NoAccess, "This file is read-only."));
    }
    Ok(reached.at)
}
pub fn path(cx: &Cx<'_>, name: &FileArg) -> Result<Place, Refusal> {
    cx.place(name, usual_base(cx).as_ref())
}
pub fn about(cx: &Cx<'_>, names: &[(&FileArg, For)]) -> Result<Target, Refusal> {
    let mut far = Reach::OwnSession;
    for (name, what) in names {
        far = far.max(check(cx, &path(cx, name)?, *what)?);
    }
    Ok(target(far))
}
pub fn bound(cx: &Cx<'_>, name: &FileArg, what: For) -> Result<Bounds, Refusal> {
    bounds(cx.model, cx.caller, &path(cx, name)?, what)
}

/// The nearest existing parent, including when a new file needs folders of its own.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spot {
    pub at: Place,
    pub is: Option<Thing>,
    pub parent: Place,
    id: Id,
}
impl Spot {
    pub fn look(files: &mut dyn Files, bound: &Bounds, source: bool) -> Result<Self, Refusal> {
        let Found { mut real, is } = bound.look(files)?;
        if !bound.is_here() && [files.class(&real), is.as_ref().map_or(SignIn::No, |it| it.sign_in)].iter().any(|s| matches!(s, SignIn::Is | SignIn::Holds | SignIn::Agents)) {
            return Err(secret());
        }
        if source {
            let item = Item { at: real, is: is.clone().ok_or_else(missing)? };
            real = files.spelled(&item)?;
        }
        Self::above(files, real, is)
    }
    pub fn above(files: &mut dyn Files, real: Place, is: Option<Thing>) -> Result<Self, Refusal> {
        let mut parent = real.folder().ok_or_else(missing)?;
        loop {
            let found = files.at(&parent, Last::Itself)?;
            if found.real != parent {
                return Err(stale());
            }
            if let Some(folder) = found.is {
                if folder.kind != Kind::Folder {
                    return Err(Refusal::new(ErrorCode::WrongKind, "The parent is not a folder."));
                }
                return Ok(Self { at: real, is, parent, id: folder.id });
            }
            parent = parent.folder().ok_or_else(missing)?;
        }
    }
    /// Never follow a link installed where a missing folder was. Each `make` walks the original, real name.
    pub fn parents(&self, files: &mut dyn Files) -> Result<usize, Refusal> {
        let mut missing = vec![];
        let mut above = self.at.folder().ok_or_else(stale)?;
        while above != self.parent {
            missing.push(above.clone());
            above = above.folder().ok_or_else(stale)?;
        }
        for (count, at) in missing.iter().rev().enumerate() {
            if let Err(not) = files.make(at, &New::Folder(NewFolder { mode: 0o777, files: vec![] })) {
                return Err(why(at, count, &not));
            }
        }
        Ok(missing.len())
    }
    pub fn item(&self) -> Item {
        Item { at: self.at.clone(), is: self.is.clone().expect("a source") }
    }
    pub fn verify(&self, files: &mut dyn Files) -> Result<(), Refusal> {
        let parent = files.at(&self.parent, Last::Itself)?;
        let found = files.at(&self.at, Last::Itself)?;
        if parent.real != self.parent || parent.is.is_none_or(|it| it.id != self.id) || found.real != self.at || found.is != self.is {
            return Err(stale());
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Inspect {
    from: Option<Bounds>,
    to: Bounds,
    folder: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct Put {
    from: Option<Spot>,
    to: Spot,
    folder: bool,
    here: bool,
}
/// A project-local sign-in may be protected only by where it is. A folder's own stamp doesn't
/// tell us if a descendant changed during confirmation, so check again before moving it.
fn check_contents(files: &mut dyn Files, from: &Spot) -> Result<(), Refusal> {
    if !from.is.as_ref().is_some_and(|it| it.kind == Kind::Folder) {
        return Ok(());
    }
    let list = files.list(&from.at, &files::Reach { entries: 100_000, depth: files::DEPTH_MAX, enters: &|_| true })?;
    if list.item != from.item() {
        return Err(stale());
    }
    if list.inside != Inside::All || list.entries.iter().any(|entry| entry.inside.is_some_and(|inside| inside != Inside::All)) {
        return Err(Refusal::new(ErrorCode::NoAccess, "Could not check the whole folder before moving it."));
    }
    if list.entries.iter().any(|entry| match entry.is.sign_in {
        SignIn::Is | SignIn::Holds | SignIn::Agents => true,
        SignIn::Private => entry.way.from(&from.at).is_none_or(|at| files.is_secret(&at)),
        SignIn::No => false,
    }) {
        return Err(secret());
    }
    Ok(())
}
impl Work for Inspect {
    type Made = Put;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Put, Refusal> {
        let files = outside.files();
        let from = self.from.as_ref().map(|it| Spot::look(files, it, true)).transpose()?;
        let to = Spot::look(files, &self.to, false)?;
        if let Some(is) = &to.is {
            let named = files.spelled(&Item { at: to.at.clone(), is: is.clone() })?;
            if !from.as_ref().is_some_and(|old| old.at == named && old.at != to.at) {
                return Err(taken());
            }
        }
        if let Some(old) = &from {
            if old.at.way_to(&to.at).is_some() {
                return Err(Refusal::new(ErrorCode::BadArguments, "A folder cannot be moved into itself."));
            }
            if !self.to.is_here() {
                if files.is_secret(&old.at) && !files.is_secret(&to.at) {
                    return Err(secret());
                }
                check_contents(files, old)?;
            }
        }
        Ok(Put { from, to, folder: self.folder, here: self.to.is_here() })
    }
}
impl Step for Inspect {
    type Came = Put;
    type Reply = PathReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Put, Refusal>) -> Outcome<PathReply> {
        let put = came?;
        check(cx, &put.to.at, For::Change)?;
        if let Some(old) = &put.from {
            check(cx, &old.at, For::Change)?;
            free(cx, &old.at)?;
        }
        if cx.needs_confirmation()
            && let Some(ask) = cx.confirm(Warning::new(&(&put.from, &put.to), format!("Use {}?", cx.see().named(&put.to.at))))?
        {
            return Ok(ask);
        }
        cx.wait(on::work(put.clone()), put)
    }
}
impl Work for Put {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let files = outside.files();
        if let Some(from) = &self.from {
            from.verify(files)?;
            if !self.here {
                check_contents(files, from)?;
            }
        }
        self.to.verify(files)?;
        let at = &self.to.at;
        let made = self.to.parents(files)?;
        let result = match self.from {
            Some(from) => files.move_to(&from.item(), at),
            None if self.folder => files.make(at, &New::Folder(NewFolder { mode: 0o777, files: vec![] })),
            None => files.make(at, &New::File(NewFile { mode: 0o666, text: Default::default() })),
        };
        result.map(drop).map_err(|not| why(at, made, &not))
    }
}
fn why(at: &Place, made: usize, not: &files::NotDone) -> Refusal {
    let failed = files::not_made(at.name(), not);
    if made == 0 && not.left.is_none() {
        return failed;
    }
    Refusal::new(ErrorCode::Interrupted, format!("Made {made} parent folders. {}", failed.message()))
}
impl Step for Put {
    type Came = ();
    type Reply = PathReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<PathReply> {
        came?;
        let to = self.to.at;
        if let Some(old) = self.from {
            tree::moved(cx, &old.at, &to);
            cx.tell(News::Moved { from: old.at.clone(), to: to.clone() });
            changed(cx, &old.at);
        }
        changed(cx, &to);
        Ok(PathReply { path: cx.see().file(&to) }.into())
    }
}
fn put(cx: &mut Cx<'_>, from: Option<&FileArg>, to: &FileArg, folder: bool) -> Outcome<PathReply> {
    let inspect = Inspect { from: from.map(|it| bound(cx, it, For::Change)).transpose()?, to: bound(cx, to, For::Change)?, folder };
    cx.wait(on::work(inspect.clone()), inspect)
}
impl Handle<Workspace> for FileCreate {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &[(&self.path, For::Change)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PathReply> {
        put(cx, None, &self.path, false)
    }
}
impl Handle<Workspace> for FileCreateFolder {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &[(&self.path, For::Change)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PathReply> {
        put(cx, None, &self.path, true)
    }
}
impl Handle<Workspace> for FileMove {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        free(cx, &path(cx, &self.from)?)?;
        about(cx, &[(&self.from, For::Change), (&self.to, For::Change)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PathReply> {
        put(cx, Some(&self.from), &self.to, false)
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Reveal(Bounds);
impl Work for Reveal {
    type Made = Place;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        let found = self.0.look(outside.files())?;
        found.is.map(|_| found.real).ok_or_else(missing)
    }
}
impl Step for Reveal {
    type Came = Place;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<Done> {
        let place = came?;
        check(cx, &place, For::Reveal)?;
        cx.wait(on::call(None, CallWhat::Reveal(RevealPath { path: place.told() })), Shown)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Shown;
impl Step for Shown {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map(Into::into)
    }
}
impl Handle<Workspace> for FileRevealOutside {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &[(&self.path, For::Reveal)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let look = Reveal(bound(cx, &self.path, For::Reveal)?);
        cx.wait(on::work(look.clone()), look)
    }
}
impl Handle<Workspace> for FileCopyPath {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &[(&self.path, For::List)])
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TextReply> {
        let place = path(cx, &self.path)?;
        let name = if matches!(cx.caller, Caller::UserInBrowser { .. }) { place.told().into_string() } else { cx.see().named(&place) };
        let text = Text::new(name).map_err(|_| missing())?;
        if !matches!(cx.caller, Caller::UserHere {}) {
            return Ok(TextReply { text }.into());
        }
        cx.wait(on::call(None, CallWhat::CopyText(CopyText { text: text.clone() })), Copied(text))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Copied(Text);
impl Step for Copied {
    type Came = Done;
    type Reply = TextReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<TextReply> {
        came?;
        Ok(TextReply { text: self.0 }.into())
    }
}

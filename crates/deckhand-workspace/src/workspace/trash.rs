//! One look at the whole batch, one consent, then independent results. Only this core knows how to put an item back.

use super::{
    Bounds, For, Workspace, changed,
    place::{self, Spot},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Files, Kind, Last, Over, Trashed},
        },
        on,
    },
    limits::RESTORE_MAX,
    model::place::Place,
};
use deckhand_protocol::{
    authority::Target,
    caller::{AgentRole, Caller},
    command::{
        desk::PathReply,
        files::{FileRestore, FileTrash, FileTrashReply, PathProblem, TrashedFile},
    },
    error::{ErrorCode, Refusal},
    id::TrashId,
    text::Line,
};
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub struct Back {
    item: Trashed,
    note: Option<Vec<u8>>,
}
fn note(files: &mut dyn Files, item: &Trashed) -> Result<Option<Vec<u8>>, Refusal> {
    let Some(note) = item.now.as_ref().and_then(|now| now.note.as_ref()) else { return Ok(None) };
    let read = files.read(&note.at, 64 * 1024, Over::Refuse)?;
    if read.is != *note {
        return Err(place::stale());
    }
    Ok(Some(read.bytes))
}
#[derive(Debug, Clone, PartialEq)]
struct InspectTrash {
    names: Vec<Bounds>,
    undoable: bool,
    home: Option<Place>,
}
impl Handle<Workspace> for FileTrash {
    const PREFLIGHT: bool = true;
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if !(1..=500).contains(&self.paths.len()) {
            return Err(Refusal::new(ErrorCode::BadArguments, "Choose between 1 and 500 items for the Trash."));
        }
        for name in &self.paths {
            place::free(cx, &place::path(cx, name)?)?;
        }
        place::about(cx, &self.paths.iter().map(|name| (name, For::Change)).collect::<Vec<_>>())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<FileTrashReply> {
        let names = self.paths.iter().map(|name| place::bound(cx, name, For::Change)).collect::<Result<_, _>>()?;
        let undoable = self.undoable == Some(true) && matches!(cx.caller, Caller::UserHere {});
        cx.wait(on::work(InspectTrash { names, undoable, home: cx.model.engine.home().cloned() }), Checked)
    }
}
impl Work for InspectTrash {
    type Made = (Vec<Spot>, bool);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let mut all: Vec<Spot> = vec![];
        for name in self.names {
            let spot = Spot::look(files, &name, true)?;
            if all.iter().any(|old| old.at.way_to(&spot.at).is_some()) {
                continue;
            }
            all.retain(|old| spot.at.way_to(&old.at).is_none());
            all.push(spot);
        }
        let home = self.home.and_then(|at| files.at(&at, Last::Followed).ok()?.is);
        let can_undo = self.undoable && all.len() <= RESTORE_MAX && files.promises_restore() && home.is_some_and(|home| all.iter().all(|it| it.item().is.id.dev == home.id.dev));
        Ok((all, can_undo))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Checked;
impl Step for Checked {
    type Came = (Vec<Spot>, bool);
    type Reply = FileTrashReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<FileTrashReply> {
        let (all, can_undo) = came?;
        for it in &all {
            place::check(cx, &it.at, For::Change)?;
            place::free(cx, &it.at)?;
        }
        if !can_undo || cx.needs_confirmation() {
            let mut names = all.iter().collect::<Vec<_>>();
            names.sort_by_key(|it| it.item().is.kind != Kind::Folder);
            let label = |it: &&Spot| {
                let name = if names.len() == 1 { cx.see().named(&it.at) } else { it.at.name().to_owned() };
                let shown = Line::cleaned(&name).into_string();
                let cut = shown.floor_char_boundary(shown.len().min(24));
                let more = if cut < shown.len() { "…" } else { "" };
                let folder = if it.item().is.kind == Kind::Folder { "/" } else { "" };
                format!("{:?}{more}{folder}", &shown[..cut])
            };
            let few = names.iter().take(5).map(label).collect::<Vec<_>>().join(", ");
            let more = if names.len() > 5 { format!(" and {} more", names.len() - 5) } else { String::new() };
            let words = format!("Move {} to the Trash: {few}{more}? Undo may be unavailable.", names.len());
            if let Some(ask) = cx.confirm(Warning::new(&all, words))? {
                return Ok(ask);
            }
        }
        cx.wait(on::work(MoveAll(all)), Moved)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct MoveAll(Vec<Spot>);
impl Work for MoveAll {
    type Made = Vec<(Place, Result<Option<Back>, Refusal>)>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(120);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let one = |spot: Spot| {
            let done = spot.verify(files).and_then(|()| files.trash(&spot.item()).map_err(|not| files::not_made(spot.at.name(), &not)));
            let back = done.map(|item| {
                item.now.as_ref()?;
                let note = note(files, &item).ok()?;
                Some(Back { item, note })
            });
            (spot.at, back)
        };
        Ok(self.0.into_iter().map(one).collect())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Moved;
impl Step for Moved {
    type Came = <MoveAll as Work>::Made;
    type Reply = FileTrashReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<FileTrashReply> {
        let mut reply = FileTrashReply { trashed: vec![], failed: vec![] };
        for (at, result) in came? {
            let path = cx.see().file(&at);
            match result {
                Ok(back) => {
                    let trash = back.map(|it| {
                        let id = cx.new_id();
                        let items = &mut cx.model[Workspace].trashed;
                        if items.len() == RESTORE_MAX {
                            let first = *items.iter().next().expect("full").0;
                            items.remove(&first);
                        }
                        items.insert(id, it);
                        id
                    });
                    reply.trashed.push(TrashedFile { path, trash });
                }
                Err(why) => reply.failed.push(PathProblem { path, why: Line::cleaned(why.message()) }),
            }
            changed(cx, &at);
        }
        Ok(reply.into())
    }
}
fn back<'a>(cx: &'a Cx<'_>, id: TrashId) -> Result<&'a Back, Refusal> {
    if !matches!(cx.caller, Caller::UserHere {} | Caller::UserInBrowser { .. }) && !matches!(cx.caller,Caller::Agent {role:AgentRole::Atlas,agent} if agent.machine.is_none()) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only you or Atlas may restore this."));
    }
    cx.model[Workspace].trashed.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Only the last 200 items moved to the Trash in this run can come back."))
}
impl Handle<Workspace> for FileRestore {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        place::check(cx, &back(cx, self.trash)?.item.was, For::Change).map(place::target)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PathReply> {
        let back = back(cx, self.trash)?.clone();
        let bounds = super::bounds(cx.model, cx.caller, &back.item.was, For::Change)?;
        cx.wait(on::work(Restore { back, bounds }), Restored(self.trash))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Restore {
    back: Back,
    bounds: Bounds,
}
impl Work for Restore {
    type Made = Place;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        let files = outside.files();
        let to = Spot::look(files, &self.bounds, false)?;
        if to.at != self.back.item.was || note(files, &self.back.item)? != self.back.note {
            return Err(place::stale());
        }
        if to.is.is_some() {
            return Err(place::taken());
        }
        files.bring_back(&self.back.item).map(|it| it.at).map_err(|not| files::not_made(to.at.name(), &not))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Restored(TrashId);
impl Step for Restored {
    type Came = Place;
    type Reply = PathReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<PathReply> {
        let at = came?;
        cx.model[Workspace].trashed.remove(&self.0);
        changed(cx, &at);
        Ok(PathReply { path: cx.see().file(&at) }.into())
    }
}

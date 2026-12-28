//! Changes to profiles. A fresh look supplies the real destinations and exact before images; the ledger compares them again when it acts.

mod text;

use super::{
    Library, Root,
    head::{self, Field, ProfileSays, Value},
    list,
    scan::{self, Contents, File},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, UnitNo, Warning,
        io::files::{New, NewFile},
        on,
    },
    ledger::{self, Change, Image, Part, Proposed},
    model::{
        Model,
        place::{Place, Words},
    },
    workspace,
};
use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    command::{
        Command, CommandArgs,
        desk::Done,
        library::{AgentProfileArchive, AgentProfileClone, AgentProfileCreate, AgentProfilePurge, AgentProfileRemove, AgentProfileSet, GrantAction, LedgerKind, ProfileReply, ProfileScope, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::ChangeId,
    policy::Reach,
    text::{Line, Sha256},
    which::OrAll,
};
pub(super) use text::{ROLES, Role, fields, role, templates};

fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The profile or its folder changed. Read the profiles again.")
}
fn unknown() -> Refusal {
    Refusal::new(ErrorCode::NotFound, "There is no such profile here.")
}
fn unread() -> Refusal {
    Refusal::new(ErrorCode::NotNow, "The profiles could not be read. Check the folder and try again.")
}
fn occupied() -> Refusal {
    Refusal::new(ErrorCode::AlreadyExists, "That name is already in use. Choose another.")
}

/// A command never supplies a path. Remember which folder its project meant when it began.
#[derive(Clone, Debug, PartialEq)]
struct Where {
    root: Root,
    folder: Place,
}
impl Where {
    fn of(cx: &Cx<'_>, name: &Line, scope: &ProfileScope) -> Result<Self, Refusal> {
        if !head::is_name(name.as_str()) {
            return Err(bad("Use 1 to 64 lower-case letters, digits, underscores or hyphens. Begin with a letter or digit."));
        }
        match scope {
            ProfileScope::Everywhere(_) => {
                let folder = cx.model[Library].folders.get(&()).and_then(|it| it.instructions.clone()).ok_or_else(|| bad("Choose a main folder first."))?;
                Ok(Self { root: Root::Instructions, folder })
            }
            ProfileScope::Project(it) => {
                if role(name.as_str()).is_some() {
                    return Err(bad("A project cannot replace a built-in profile."));
                }
                list::can_see_project(cx, it.project)?;
                workspace::is_listed(cx.model, it.project)?;
                let folder = workspace::folder_of(cx.model, it.project)?.clone();
                let main = workspace::main_of(cx.model, it.project).ok_or_else(unread)?.clone();
                Ok(Self { root: Root::Project(main), folder })
            }
        }
    }
    fn get<'a>(&self, model: &'a Model, name: &Line) -> Result<At<'a>, Refusal> {
        let stands = model[Library].roots.get(&self.root).filter(|it| it.is_fresh() && !it.missed).ok_or_else(unread)?;
        let holds = &stands.holds;
        let (active, archive) = paths(holds, name.as_str()).ok_or_else(unread)?;
        if ledger::is_open(model, &active) || ledger::is_open(model, &archive) {
            return Err(unread());
        }
        Ok(At { holds, active, archive })
    }
}
pub(super) fn item(name: &Line, scope: &ProfileScope) -> Result<ledger::Item, Refusal> {
    let name = match scope {
        ProfileScope::Everywhere(_) => name.to_string(),
        ProfileScope::Project(it) => format!("{}:{name}", it.project),
    };
    ledger::Item::new(GrantAction::AgentProfile, &name)
}
fn about(cx: &Cx<'_>, name: &Line, scope: &ProfileScope) -> Result<Target, Refusal> {
    Where::of(cx, name, scope)?;
    let granted = ledger::covers(cx, &item(name, scope)?);
    Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted }))
}

pub(super) fn paths(holds: &Contents, name: &str) -> Option<(Place, Place)> {
    let dir = holds.agents.as_ref()?;
    Some((dir.inside(&format!("{name}.md"))?, dir.inside(&format!(".archived/{name}.md"))?))
}
struct At<'a> {
    holds: &'a Contents,
    active: Place,
    archive: Place,
}
impl<'a> At<'a> {
    fn file(&self, cx: &Cx<'_>, name: &Line, archived: bool) -> Result<Option<&'a File<ProfileSays>>, Refusal> {
        let (all, at) = if archived { (&self.holds.archived, &self.archive) } else { (&self.holds.profiles, &self.active) };
        let Some(known) = all.get(name.as_str()) else { return Ok(None) };
        let file = known.file.as_deref().filter(|file| known.unread.is_none() && file.at == *at).ok_or_else(unread)?;
        if !list::can_change(cx, &file.says) {
            return Err(unknown());
        }
        Ok(Some(file))
    }
}

/// An absent built-in has its shipped text. A seeded file has that, too, even after an update.
fn current<'a>(name: &Line, file: Option<&'a File<ProfileSays>>) -> Result<&'a str, Refusal> {
    let shipped = role(name.as_str());
    match file {
        Some(file) if shipped.is_none_or(|it| it.edited(&file.text)) => Ok(&file.text),
        _ => shipped.map(|it| it.text).ok_or_else(unknown),
    }
}
fn image(file: Option<&File<ProfileSays>>) -> Image {
    file.map_or(Image::Nothing, |it| Image::File(it.hash))
}
fn new(text: &str) -> New {
    New::File(NewFile { text: text.as_bytes().into(), mode: 0o600 })
}
fn checked(file: Option<&File<ProfileSays>>, hash: Option<Sha256>) -> Result<(), Refusal> {
    if hash.is_some_and(|hash| image(file).hash() != hash) { Err(stale()) } else { Ok(()) }
}
fn change(action: &str, parts: Vec<Part>, is_kept: bool) -> Change {
    Change { kind: LedgerKind::Prompt, action: Line::cleaned(action), summary: None, why: None, parts, is_kept }
}

#[derive(Debug, Clone, PartialEq)]
enum Edit {
    Create(AgentProfileCreate),
    Clone(AgentProfileClone),
    Set(AgentProfileSet),
    Remove(AgentProfileRemove),
    Archive(AgentProfileArchive),
}
macro_rules! handles {
    ($($cmd:ident $kind:ident),*) => {$(
        impl Handle<Library> for $cmd {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                about(cx, &self.role, &self.scope)
            }
            fn asks(&self, _: &Cx<'_>) -> String {
                format!("{} {}", Self::NAME.about(), self.role)
            }
            fn propose(self, cx: &mut Cx<'_>) -> Outcome<ProfileReply> {
                let where_at = Where::of(cx, &self.role, &self.scope)?;
                let scope = match &self.scope {
                    ProfileScope::Everywhere(_) => OrAll::ALL,
                    ProfileScope::Project(it) => OrAll::This(ToolScope { projects: NonEmpty::new(vec![it.project]), folders: None, harnesses: None, models: None }),
                };
                let role = self.role.clone();
                let cmd: Command = self.into();
                ledger::propose(
                    cx,
                    Proposed {
                        kind: Line::new("agent_profile").unwrap(),
                        summary: Words::new(&format!("{} {role}", Self::NAME.about())),
                        why: None,
                        preview: None,
                        target: Some(Words::new(role.as_str())),
                        scope,
                        command: cmd,
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                )?;
                Ok(ProfileReply { role, path: where_at.folder.told(), hash: None, change: None }.into())
            }
            fn run(self, cx: &mut Cx<'_>) -> Outcome<ProfileReply> {
                prepare(cx, self.role.clone(), self.scope.clone(), Edit::$kind(self))
            }
        }
    )*};
}
handles!(AgentProfileCreate Create, AgentProfileClone Clone, AgentProfileSet Set, AgentProfileRemove Remove, AgentProfileArchive Archive);

#[derive(Debug, Clone, PartialEq)]
struct Preparing {
    edit: Edit,
    name: Line,
    scope: ProfileScope,
    destination: Where,
    source: Option<Where>,
    roots: Vec<Root>,
    since: UnitNo,
}
fn prepare(cx: &mut Cx<'_>, name: Line, scope: ProfileScope, edit: Edit) -> Outcome<ProfileReply> {
    let destination = Where::of(cx, &name, &scope)?;
    let source = match &edit {
        Edit::Clone(copy) => Some(Where::of(cx, &copy.from, &copy.from_scope)?),
        _ => None,
    };
    let mut roots = vec![destination.root.clone()];
    roots.extend(source.iter().filter(|it| it.root != destination.root).map(|it| it.root.clone()));
    scan::want(cx, &roots);
    let since = cx.unit();
    cx.wait(on::word(scan::ANSWERS_IN), Preparing { edit, name, scope, destination, source, roots, since })
}
pub(super) fn answers(cx: &mut Cx<'_>) {
    let ready: Vec<_> = cx.waiting::<Preparing>().filter(|it| scan::are_read_since(cx.model, &it.roots, it.since)).map(|it| it.since).collect();
    cx.end::<Preparing>(&(), |it| ready.contains(&it.since));
    let cold: Vec<_> = cx.waiting::<ColdPurge>().filter(|it| scan::are_read_since(cx.model, std::slice::from_ref(&it.root), it.since)).map(|it| it.since).collect();
    cx.end::<ColdPurge>(&(), |it| cold.contains(&it.since));
}
impl Step for Preparing {
    type Came = ();
    type Reply = ProfileReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<ProfileReply> {
        came?;
        let at = Where::of(cx, &self.name, &self.scope)?;
        if at != self.destination {
            return Err(stale());
        }
        let there = at.get(cx.model, &self.name)?;
        let file = there.file(cx, &self.name, false)?;
        let archived = there.file(cx, &self.name, true)?;
        let (name, scope) = (&self.name, &self.scope);
        let builtin = role(name.as_str());
        let mut changes = vec![];
        let mut to = there.active.clone();
        let mut from = file;
        let (action, text) = match self.edit {
            Edit::Create(request) => {
                if file.is_some() || builtin.is_some() || archived.is_some() {
                    return Err(occupied());
                }
                ("created", Some(text::create(cx, &request)?))
            }
            Edit::Clone(copy) => {
                if file.is_some() || builtin.is_some() || archived.is_some() {
                    return Err(occupied());
                }
                let from = Where::of(cx, &copy.from, &copy.from_scope)?;
                if Some(&from) != self.source.as_ref() {
                    return Err(stale());
                }
                let source = from.get(cx.model, &copy.from)?;
                let old = source.file(cx, &copy.from, false)?;
                if old.is_none() && source.holds.archived.contains_key(copy.from.as_str()) {
                    return Err(unknown());
                }
                let raw = current(&copy.from, old)?;
                let raw = text::changed(raw, text::BASE, None)?;
                let mut raw = text::changed(&raw, Field::NAME, Some(Value::Text(name.to_string())))?;
                if old.is_some_and(|file| file.says.fields.mode.is_none())
                    && let Some(default) = role(copy.from.as_str())
                {
                    raw = text::patch(cx, &raw, &super::ProfileFields { mode: default.fields.mode.clone(), ..Default::default() }, None)?;
                }
                ("cloned", Some(raw))
            }
            Edit::Set(request) => {
                checked(file.or(archived), request.hash)?;
                if request.reset == Some(true) {
                    if request.text.is_some() || request.fields.is_some() || builtin.is_none() {
                        return Err(bad("Reset takes a built-in profile alone."));
                    }
                    if file.is_none() {
                        to = there.archive.clone();
                    }
                    ("reset", None)
                } else {
                    if file.is_none() && archived.is_some() {
                        return Err(bad("Restore the archived profile first."));
                    }
                    let old = current(name, file)?;
                    let mut raw = match (request.text, request.fields) {
                        (Some(text), None) => {
                            text::size(text.as_str())?;
                            text.as_str().replace('\0', "")
                        }
                        (None, Some(fields)) => text::patch(cx, old, &fields, file.and_then(|file| file.says.scope.as_ref().ok()))?,
                        _ => return Err(bad("Give a whole text, fields, or reset.")),
                    };
                    if let Some(role) = builtin {
                        raw = role.marked(Some(old), &raw)?;
                    }
                    ("saved", Some(raw))
                }
            }
            Edit::Remove(request) => {
                if file.is_none() && builtin.is_none() {
                    return Err(unknown());
                }
                checked(file, request.hash)?;
                ("removed", None)
            }
            Edit::Archive(request) => {
                let (source, destination) = if request.archived { (file, archived) } else { (archived, file) };
                from = source;
                if destination.is_some() {
                    return Err(occupied());
                }
                if source.is_none() && builtin.is_none_or(|it| it.is_on != request.archived) {
                    return Err(unknown());
                }
                checked(source, request.hash)?;
                let mut raw = current(name, source)?.to_owned();
                if let Some(it) = builtin
                    && !it.edited(&raw)
                {
                    raw = it.marked(None, &raw)?;
                }
                if request.archived {
                    to = there.archive.clone();
                }
                if let Some(source) = source {
                    changes.push(Part::Direct { at: source.at.clone(), was: Image::File(source.hash), to: None });
                }
                (if request.archived { "archived" } else { "restored" }, Some(raw))
            }
        };
        let target = if to == there.archive { archived } else { file };
        let was = image(target);
        let mut reply = ProfileReply { role: name.clone(), path: to.told(), hash: None, change: None };
        if let Some(text) = &text {
            text::check(cx, name.as_str(), text, from.map(|it| &it.says))?;
            reply.hash = Some(Image::of_text(text.as_bytes()).hash());
        } else if was == Image::Nothing {
            return Ok(reply.into());
        }
        let part = if to == there.archive
            && builtin.is_none()
            && let Some(raw) = &text
        {
            Part::Archive { at: to, copy: new(raw) }
        } else {
            Part::Direct { at: to, was, to: text.as_deref().map(new) }
        };
        changes.insert(0, part);
        let on = ledger::change_item(cx, &item(name, scope)?, change(action, changes, true))?;
        cx.wait(on, Saved(reply))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Saved(ProfileReply);
impl Step for Saved {
    type Came = ChangeId;
    type Reply = ProfileReply;
    fn go_on(mut self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<ProfileReply> {
        self.0.change = Some(came?);
        Ok(self.0.into())
    }
}

/// A purge has no hash in the command. Approval is for the exact archived copy the list showed, never a subsequent read.
fn purge(cx: &Cx<'_>, request: &AgentProfilePurge) -> Result<(Place, Sha256), Refusal> {
    if role(request.role.as_str()).is_some() {
        return Err(bad("Reset a built-in profile instead."));
    }
    let at = Where::of(cx, &request.role, &request.scope)?;
    let holds = &cx.model[Library].roots.get(&at.root).ok_or_else(unread)?.holds;
    let known = holds.archived.get(request.role.as_str()).ok_or_else(unknown)?;
    let file = known.file.as_ref().filter(|_| known.unread.is_none()).ok_or_else(unread)?;
    if !list::can_change(cx, &file.says) {
        return Err(unknown());
    }
    Ok((file.at.clone(), file.hash))
}
impl Handle<Library> for AgentProfilePurge {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.role, &self.scope)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let copy = purge(cx, self).ok()?;
        Some(Warning::new(&copy, format!("Delete archived {} permanently. You cannot undo this.", self.role)))
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        Where::of(cx, &self.role, &self.scope)?;
        let scope = match &self.scope {
            ProfileScope::Everywhere(_) => OrAll::ALL,
            ProfileScope::Project(it) => OrAll::This(ToolScope { projects: NonEmpty::new(vec![it.project]), folders: None, harnesses: None, models: None }),
        };
        let role = self.role.clone();
        let cmd: Command = self.into();
        ledger::propose(
            cx,
            Proposed {
                kind: Line::new("agent_profile").unwrap(),
                summary: Words::new(&format!("{} {role}", Self::NAME.about())),
                why: None,
                preview: None,
                target: Some(Words::new(role.as_str())),
                scope,
                command: cmd,
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(Done {}.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (at, hash) = match purge(cx, &self) {
            Ok(found) => found,
            Err(why) => {
                if let Ok(where_at) = Where::of(cx, &self.role, &self.scope)
                    && cx.model[Library].roots.get(&where_at.root).is_none()
                {
                    scan::want(cx, std::slice::from_ref(&where_at.root));
                    let since = cx.unit();
                    return cx.wait(on::word(scan::ANSWERS_IN), ColdPurge { root: where_at.root, since });
                }
                return Err(why);
            }
        };
        let part = Part::Direct { at, was: Image::File(hash), to: None };
        let on = ledger::change_item(cx, &item(&self.role, &self.scope)?, change("purged", vec![part], false))?;
        cx.wait(on, Purged)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct ColdPurge {
    root: Root,
    since: UnitNo,
}
impl Step for ColdPurge {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        Err(unread())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Purged;
impl Step for Purged {
    type Came = ChangeId;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
}

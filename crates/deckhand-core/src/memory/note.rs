//! To save a note, to forget one, to pin, lock and move it. Each is the same: a worker reads the files, and **in one unit** all is decided
//! and the change of the files begins (`ledger::change`). While it is done nobody else decides anything about notes: they wait, and look
//! anew. So two at once can't both take the last place for a pin, or the last note of a day, and neither misses that the other has just
//! saved the same.

use std::{collections::BTreeSet, sync::Arc};

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::{
        Wire,
        library::{ForgetReply, LedgerKind, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, NoteOwner, NoteReply, OwnedByEveryone, OwnedByFolder, OwnedByProject, OwnerUnknown},
    },
    error::{ErrorCode, Refusal},
    id::{ChangeId, NoteId},
    policy::{Level, Reach},
    text::{Line as OneLine, Text, Wall},
};

use super::{
    Act, Owner, Row, Sees, What, asked,
    book::{Book, Note, Reads, Shelf},
    close::are_close,
    forget::folded,
    line::{Line, Word},
    own_project,
    scan::{a_text, an_error},
};
use crate::{
    engine::{Cx, Handle, On, Outcome, Step, UnitNo, on},
    ledger::{self, Change, Part, UndoneBy},
    limits::{CHANGE_WAIT, NOTE_FILE_BYTES_MAX, NOTES_A_DAY_BALANCED, NOTES_A_DAY_STRICT, PINNED_CHARS_MAX},
    model::place::{Place, Words},
    policy,
    views::See,
    workspace,
};

/// A command about notes: what it does once all of them were read.
trait Does: Handle<Reply: Clone + PartialEq> + PartialEq + 'static {
    /// Whose the note is to be, if it says so.
    fn owner(&self) -> Option<&NoteOwner> {
        None
    }
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<Self::Reply>;
}
fn begins<C: Does>(cx: &mut Cx<'_>, command: C) -> Outcome<C::Reply> {
    if !cx.model.memory.is_on() && !cx.caller.is_user() {
        return Err(Refusal::new(ErrorCode::SwitchedOff, "The user has switched the agents' memory off."));
    }
    let named = if let Some(NoteOwner::Folder(OwnedByFolder { folder })) = command.owner() { Some(cx.place(folder, None)?) } else { None };
    let (reads, since) = (Reads { shelf: Shelf::of(cx.model)?, named }, cx.unit());
    cx.wait(on::work(reads), Decides { command, since })
}
/// All was read. `since`: in which unit that began.
#[derive(Debug, Clone, PartialEq)]
struct Decides<C> {
    command: C,
    since: UnitNo,
}
/// Somebody else's change is done first.
#[derive(Debug, Clone, PartialEq)]
struct Waits<C>(C);
/// The change is being done, and then this is the answer.
#[derive(Debug, Clone, PartialEq)]
struct Ends<R>(R);
impl<C: Does> Step for Decides<C> {
    type Came = Book;
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Book, Refusal>) -> Outcome<C::Reply> {
        let (book, memory) = (came?, &cx.model.memory);
        if let Some(change) = memory.writes.get(&()).copied().filter(|change| ledger::is_at_work(cx.model, *change)) {
            return cx.wait(on::end_of::<ChangeId>(&change, CHANGE_WAIT), Waits(self.command));
        }
        let is_old = memory.changed.get(&()).is_some_and(|changed| *changed > self.since) || book.shelf != Shelf::of(cx.model)?;
        if is_old { begins(cx, self.command) } else { self.command.does(cx, &book) }
    }
}
impl<C: Does> Step for Waits<C> {
    type Came = ChangeId;
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<C::Reply> {
        // (how that one ended is its own business)
        came.err().filter(|why| matches!(why.code(), ErrorCode::Cancelled | ErrorCode::Timeout)).map_or_else(|| begins(cx, self.0), Err)
    }
}
impl<R: Wire + std::fmt::Debug + Clone + PartialEq + 'static> Step for Ends<R> {
    type Came = ChangeId;
    type Reply = R;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<R> {
        came.map(|_| self.0.into())
    }
}

// ---- the commands

impl Handle for MemoryNote {
    /// (How far away the owner is, `Sees` says in the end. Here it is as near as it can be.)
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let pinned = self.pin == Some(true);
        // (nobody is asked about what can't be saved)
        checked(self)?;
        may_pin(cx.caller, pinned, None)?;
        Ok(Target::new(Reach::OwnSession, Is::NewNote { pinned }))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let whose = self.owner.as_ref().map_or("its project".into(), |owner| named(cx, owner));
        format!("Tell this to every agent of {whose} at its start: {}", quoted(self.text.as_str()))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        begins(cx, self)
    }
}
/// The text as it will stand there, once all checks have let it in.
fn checked(new: &MemoryNote) -> Result<String, Refusal> {
    new.error.as_ref().map_or(Ok(()), |error| an_error(error.as_str()))?;
    a_text(new.text.as_str())
}
impl Does for MemoryNote {
    fn owner(&self) -> Option<&NoteOwner> {
        self.owner.as_ref()
    }
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<NoteReply> {
        let (text, sees) = (checked(self)?, asked(cx));
        let old = self.replace.as_ref().map(|seen| book.find(cx.model, &sees, seen)).transpose()?;
        may_pin(cx.caller, self.pin == Some(true), old.as_ref())?;
        let owner = match (&self.owner, &old) {
            (Some(_), Some(_)) => return Err(Refusal::new(ErrorCode::BadArguments, "A note is replaced where it is. Leave out for whom it is, or move it.")),
            (Some(owner), None) => meant(cx, owner, book.named.as_ref())?,
            (None, Some(old)) => old.owner.clone(),
            (None, None) => whose_agent(cx)?,
        };
        if !cx.caller.is_user() && self.pin.is_none() && old.as_ref().is_some_and(|old| old.line.is("pinned")) {
            return Err(Refusal::new(ErrorCode::NotNow, "This note is pinned, so each agent there would get the new text at its start. Say whether it stays pinned: with a pin the user is asked."));
        }
        let others: Vec<_> = book.notes(cx.model).filter(|note| old.as_ref().is_none_or(|old| !std::ptr::eq(note.line, old.line))).collect();
        fits_there(cx, &sees, book, &others, &owner, [Some(&text), self.error.as_ref().map(Text::as_str)])?;
        if self.keep_both != Some(true)
            && let Some(note) = others.iter().find(|note| note.may(&sees, Act::Change) && are_close(note.line.text(), &text))
        {
            return Err(Refusal::new(ErrorCode::SimilarExists, format!("Nothing was saved, for nearly the same is there already: {}.", note.told())));
        }

        let mut words = by_whom(cx, old.as_ref().map(|old| old.line));
        words.extend(self.error.as_ref().map(|error| ("error", Some(error.as_str().into()))));
        words.extend(self.pin.map(|pinned| ("pinned", pinned.then(String::new))));
        let id = NoteId::named(&cx.nonce()[..12]).expect("letters and digits");
        let (action, edit) = match old {
            Some(old) => ("replaced", Edit::of(&old, |line| line.with(&words, Some(&text)))),
            None => ("saved", Edit { owner, was: None, to: Some(Line::new(&id, &words, &text)) }),
        };
        answers(cx, book, action, edit)
    }
}

impl Handle for MemoryForget {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::Shared))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ForgetReply> {
        begins(cx, self)
    }
}
impl Does for MemoryForget {
    /// With all others of the same owner that say the very same: else it would still be there.
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<ForgetReply> {
        let sees = asked(cx);
        let note = book.find(cx.model, &sees, &self.note)?;
        let text = folded(note.line.text());
        let all: Vec<_> = book.notes(cx.model).filter(|it| it.owner == note.owner && folded(it.line.text()) == text).collect();
        if all.iter().any(|it| !it.may(&sees, Act::Change)) {
            return Err(Refusal::new(ErrorCode::Locked, "The user locked another note that says the same."));
        }
        let (change, on) = commits(cx, book, "forgotten", all.iter().map(|it| Edit { to: None, ..Edit::of(it, Line::clone) }).collect())?;
        cx.model.memory.begins_to_forget(change, &note.owner, &text, all.iter().map(|it| it.line.id.clone()).collect());
        let chats: BTreeSet<_> = all.iter().flat_map(|it| it.line.chats()).collect();
        cx.wait(on, Ends(ForgetReply { note: note.line.id.clone(), change, still_in: (!chats.is_empty()).then(|| chats.into_iter().collect()) }))
    }
}

impl Handle for MemoryPin {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::Shared))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        format!("Tell {} to {} at its start.", self.note, if self.pinned { "every agent that finds it" } else { "no agent any more" })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        begins(cx, self)
    }
}
impl Does for MemoryPin {
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<NoteReply> {
        let note = book.find(cx.model, &asked(cx), &self.note)?;
        may_pin(cx.caller, self.pinned, Some(&note))?;
        // (it can have been written by hand)
        if self.pinned && !cx.caller.is_user() {
            a_text(note.line.text())?;
        }
        sets(cx, book, &note, self.pinned, ["pinned", "unpinned"])
    }
}
impl Handle for MemoryLock {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        begins(cx, self)
    }
}
impl Does for MemoryLock {
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<NoteReply> {
        let note = book.find(cx.model, &asked(cx), &self.note)?;
        sets(cx, book, &note, self.locked, ["locked", "unlocked"])
    }
}
fn sets(cx: &mut Cx<'_>, book: &Book, note: &Note<'_>, on: bool, [word, off]: [&'static str; 2]) -> Outcome<NoteReply> {
    if note.line.is(word) == on {
        return Ok(NoteReply { note: note.line.name(), owner: told(&cx.see(), &note.owner), change: None }.into());
    }
    answers(cx, book, if on { word } else { off }, Edit::of(note, |line| line.with(&[(word, on.then(String::new))], None)))
}

impl Handle for MemoryMove {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::Shared))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        format!("Give {} to {}.", self.note, named(cx, &self.owner))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        begins(cx, self)
    }
}
impl Does for MemoryMove {
    fn owner(&self) -> Option<&NoteOwner> {
        Some(&self.owner)
    }
    fn does(&self, cx: &mut Cx<'_>, book: &Book) -> Outcome<NoteReply> {
        let sees = asked(cx);
        let note = book.find(cx.model, &sees, &self.note)?;
        let owner = meant(cx, &self.owner, book.named.as_ref())?;
        if owner == note.owner {
            return Err(Refusal::new(ErrorCode::AlreadyDone, format!("This note is already for {}.", called(&cx.see(), &owner))));
        }
        // (others would get it at their start, and the user has only agreed for those before)
        if note.line.is("pinned") && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::NotNow, "This note is pinned. Take the pin off first, and pin it again where it is then."));
        }
        // (it can have been written by hand, and now others find it)
        a_text(note.line.text())?;
        fits_there(cx, &sees, book, &book.notes(cx.model).collect::<Vec<_>>(), &owner, [Some(note.line.text()), note.line.word("error").as_deref()])?;
        answers(cx, book, "moved", Edit { owner, ..Edit::of(&note, Line::clone) })
    }
}

// ---- what they share

/// One note that changes: from where it stood to whose it is then. Without `was` it is new, and without `to` it goes.
struct Edit<'a> {
    owner: Owner,
    was: Option<Note<'a>>,
    to: Option<Line>,
}
impl<'a> Edit<'a> {
    /// (Each time it counts one up. So its name is never again what it was, also if it is changed and changed back.)
    fn of(note: &Note<'a>, to: impl Fn(&Line) -> Line) -> Self {
        let version = note.line.word("v").and_then(|version| version.parse().ok()).unwrap_or(1_u32).saturating_add(1);
        let to = to(note.line).with(&[("v", Some(version.to_string()))], None);
        Self { owner: note.owner.clone(), was: Some(note.clone()), to: Some(to) }
    }
}
fn answers(cx: &mut Cx<'_>, book: &Book, action: &'static str, edit: Edit<'_>) -> Outcome<NoteReply> {
    let (note, owner) = (edit.to.as_ref().expect("it stays").name(), told(&cx.see(), &edit.owner));
    let (change, on) = commits(cx, book, action, vec![edit])?;
    cx.wait(on, Ends(NoteReply { note, owner, change: Some(change) }))
}
/// **The one way to change a note.** All of them at once: none is ever in two files, or in none.
fn commits(cx: &mut Cx<'_>, book: &Book, action: &'static str, edits: Vec<Edit<'_>>) -> Result<(ChangeId, On<ChangeId>), Refusal> {
    is_within_the_day(cx)?;
    has_room_for_pins(cx, book, &edits)?;
    let marks = |word| edits.iter().any(|edit| edit.was.iter().map(|note| note.line).chain(&edit.to).any(|line| line.is(word)));
    // (what the user did, or was asked about, no agent undoes; and a lock is only opened at this machine)
    let undone_by = match cx.caller.is_user() || marks("pinned") || action == "forgotten" {
        _ if marks("locked") => UndoneBy::UserHere,
        true => UndoneBy::User,
        false => UndoneBy::Anybody,
    };
    let (mut parts, whose) = (vec![], called(&cx.see(), &edits[0].owner));
    for Edit { owner, was, to } in &edits {
        let bytes = |line: &Line| Some(Arc::from(line.raw()));
        let stays = was.as_ref().filter(|was| was.owner == *owner);
        if let Some(to) = to {
            let (at, all) = stays.map_or_else(|| book.place_for(&mut cx.model.memory, owner), |was| (was.file.at.clone(), was.file.bytes));
            if all + to.raw().len() + 1 > NOTE_FILE_BYTES_MAX {
                return Err(Refusal::new(ErrorCode::NoRoom, format!("{} is full. Have notes forgotten that aren't needed any more.", at.name())));
            }
            parts.push(Part::Line { at, was: stays.and_then(|was| bytes(was.line)), to: bytes(to) });
        }
        // (it comes before it goes: whoever reads in between finds it twice, and not nowhere)
        if let Some(was) = was.as_ref().filter(|_| to.is_none() || stays.is_none()) {
            parts.push(Part::Line { at: was.file.at.clone(), was: bytes(was.line), to: None });
        }
    }
    // (never what the note says: it would still be told there once it is forgotten)
    let summary = Some(Words::new(&format!("A note for {whose}")));
    let (change, on) = ledger::change(cx, Change { kind: LedgerKind::Memory, action: OneLine::cleaned(action), summary, why: None, parts, undone_by, is_kept: true })?;
    cx.model.memory.writes.insert((), change);
    Ok((change, on))
}
/// Over all agents together: so none fills the memory of the others.
fn is_within_the_day(cx: &Cx<'_>) -> Result<(), Refusal> {
    let Caller::Agent { agent, .. } = cx.caller else { return Ok(()) };
    let level = policy::rights_of(cx.model, agent).map_or(Level::Strict, |rights| rights.level());
    let most = match level {
        Level::Strict => NOTES_A_DAY_STRICT,
        Level::Balanced => NOTES_A_DAY_BALANCED,
        Level::Free => return Ok(()),
    };
    if ledger::made_since(cx.model, LedgerKind::Memory, Wall::at(cx.now().wall.ms() - 86_400_000)) < most {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::RateLimited, format!("Agents have changed notes {most} times within a day, which is the most that they may. Say it in your answer, or let the user save it.")))
}

/// What a pinned note takes of the text that each agent gets at its start: with what stands around it there.
pub fn takes_at_start(text: &str) -> usize {
    text.chars().count() + 30
}
/// All pinned notes that one agent gets have to fit, whole. Nobody is refused what makes them fewer.
fn has_room_for_pins(cx: &Cx<'_>, book: &Book, edits: &[Edit<'_>]) -> Result<(), Refusal> {
    let Some(for_whom) = edits.iter().find(|edit| edit.to.as_ref().is_some_and(|to| to.is("pinned"))).map(|edit| &edit.owner) else { return Ok(()) };
    let goes = |note: &Note<'_>| edits.iter().filter_map(|edit| edit.was.as_ref()).any(|was| std::ptr::eq(was.line, note.line));
    let notes: Vec<_> = book.notes(cx.model).filter(|note| !note.file.is_history()).collect();
    let before: Vec<_> = notes.iter().map(|note| (&note.owner, note.line)).collect();
    let after: Vec<_> = notes.iter().filter(|note| !goes(note)).map(|note| (&note.owner, note.line)).chain(edits.iter().filter_map(|edit| Some((&edit.owner, edit.to.as_ref()?)))).collect();
    let get = |all: &[(&Owner, &Line)], who: &Owner| all.iter().filter(|(owner, line)| owner.is_for(who) && line.is("pinned")).map(|(_, line)| takes_at_start(line.text())).sum::<usize>();
    for who in after.iter().map(|(owner, _)| *owner).filter(|who| for_whom.is_for(who)) {
        book.all_read(cx.model, |owner| owner.is_for(who))?;
        let all = get(&after, who);
        if all > PINNED_CHARS_MAX && all > get(&before, who) {
            let whose = called(&cx.see(), who);
            return Err(Refusal::new(ErrorCode::NoRoom, format!("The pinned notes for {whose} would take {all} of {PINNED_CHARS_MAX} characters. Shorten one, or take a pin off.")));
        }
    }
    Ok(())
}
/// Whether this may be a note of theirs now. `says`: its text, and its error. (The very same twice is refused also for whoever wants both:
/// it helps nobody, and one of them couldn't be forgotten without the other.)
fn fits_there(cx: &Cx<'_>, sees: &Sees, book: &Book, others: &[Note<'_>], owner: &Owner, says: [Option<&str>; 2]) -> Result<(), Refusal> {
    if !sees.may(Act::Change, &Row { owner, what: What::Note { locked: false } }) {
        return Err(Refusal::new(ErrorCode::UserOnly, "You can only save notes for your own project. For everyone, a folder or another project the user or Atlas does it."));
    }
    book.all_read(cx.model, |its| its == owner)?;
    if let Some(note) = others.iter().find(|note| note.owner == *owner && says[0].is_some_and(|text| folded(note.line.text()) == folded(text))) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, format!("This very note is there already: {}.", note.told())));
    }
    says.into_iter().flatten().try_for_each(|text| cx.model.memory.may_be_saved(owner, text))
}

// ---- who writes it

fn may_pin(who: &Caller, pinned: bool, note: Option<&Note<'_>>) -> Result<(), Refusal> {
    let is_a_jobs = matches!(who, Caller::Agent { role: AgentRole::Job, .. }) || note.is_some_and(|note| note.line.is_a_jobs());
    if pinned && is_a_jobs && !who.is_user() {
        return Err(Refusal::new(ErrorCode::UserOnly, "What a job wrote only the user can pin."));
    }
    if pinned && note.is_some_and(|note| note.file.is_history()) {
        return Err(Refusal::new(ErrorCode::WrongKind, "This is from an old diary, which is only searched. Save what still counts as a note of its own."));
    }
    Ok(())
}
/// All that is said of a text's author. They don't say it themselves.
fn by_whom(cx: &Cx<'_>, old: Option<&Line>) -> Vec<Word<'static>> {
    let at = jiff::Timestamp::from_millisecond(cx.now().wall.ms()).unwrap_or_default().strftime("%Y-%m-%dT%H:%M:%SZ").to_string();
    let Caller::Agent { agent, role } = cx.caller else {
        return vec![("src", Some("user".into())), ("at", Some(at)), ("by", None), ("in", None)];
    };
    // (an agent that writes a job's note anew doesn't make it somebody else's)
    let was_a_jobs = old.is_some_and(Line::is_a_jobs);
    let src = match role {
        AgentRole::Atlas if !was_a_jobs => "atlas",
        AgentRole::TabAgent if !was_a_jobs => "agent",
        _ => "job",
    };
    let runs = cx.model.memory.runs.get(agent);
    let mut words = vec![("src", Some(src.into())), ("at", Some(at)), ("by", Some(agent.to_string())), ("in", runs.map(|runs| runs.sign_in.harness.as_str().into()))];
    if let Some(chat) = runs.and_then(|runs| runs.conversation.as_ref()).map(ToString::to_string) {
        let before = old.and_then(|old| old.word("refs")).unwrap_or_default();
        let mut refs: Vec<_> = before.split(',').filter(|it| !it.is_empty() && *it != chat).collect();
        refs.truncate(REFS_MAX - 1);
        refs.push(&chat);
        words.push(("refs", Some(refs.join(","))));
    }
    words
}
/// Chats that one note names, the newest last.
const REFS_MAX: usize = 4;

// ---- whose it is

/// Without a word of whose it is to be: an agent's is its project's.
fn whose_agent(cx: &Cx<'_>) -> Result<Owner, Refusal> {
    let project = if let Caller::Agent { agent, .. } = cx.caller { own_project(cx.model, agent) } else { None };
    project.map(Owner::Project).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "You aren't in a project. Say for whom this is: for everyone, a folder or a project."))
}
/// `real`: where the folder really is that they named. Without it nobody has looked yet.
fn meant(cx: &Cx<'_>, owner: &NoteOwner, real: Option<&Place>) -> Result<Owner, Refusal> {
    match owner {
        NoteOwner::Everyone(_) => Ok(Owner::Everyone),
        NoteOwner::Project(OwnedByProject { project }) => {
            workspace::is_listed(cx.model, *project)?;
            workspace::main_of(cx.model, *project).cloned().map(Owner::Project).ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("Nobody could look at the folder of {project} yet.")))
        }
        NoteOwner::Folder(OwnedByFolder { folder }) => Ok(Owner::Folder(real.cloned().map_or_else(|| cx.place(folder, None), Ok)?)),
        NoteOwner::Unknown(_) => Err(Refusal::new(ErrorCode::BadArguments, "Say whose it is to be. Nobody can give a note to nobody.")),
    }
}
/// Before anybody has looked, for a question.
fn named(cx: &Cx<'_>, owner: &NoteOwner) -> String {
    meant(cx, owner, None).map_or("somebody".into(), |owner| called(&cx.see(), &owner))
}
/// For whoever may see the note.
pub fn told(see: &See<'_>, owner: &Owner) -> NoteOwner {
    let folder = |at: &Place| NoteOwner::Folder(OwnedByFolder { folder: see.file(at) });
    match owner {
        Owner::Everyone => NoteOwner::Everyone(OwnedByEveryone {}),
        Owner::Folder(at) => folder(at),
        // (one that isn't in the list any more is still that folder's)
        Owner::Project(at) => workspace::project_at(see.model, at).map_or_else(|| folder(at), |project| NoteOwner::Project(OwnedByProject { project })),
        Owner::Unknown => NoteOwner::Unknown(OwnerUnknown {}),
    }
}
fn called(see: &See<'_>, owner: &Owner) -> String {
    match owner {
        Owner::Everyone => "everyone".into(),
        Owner::Folder(at) => format!("all projects in {}", see.named(at)),
        Owner::Project(at) => see.named(at),
        Owner::Unknown => "nobody that is known".into(),
    }
}
/// A text of somebody's in a sentence: as data, and without secrets.
pub fn quoted(text: &str) -> String {
    format!("“{}”", hidden(text).replace(['“', '”'], "\""))
}

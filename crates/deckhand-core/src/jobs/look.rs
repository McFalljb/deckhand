//! The folder of the notes: reading it, and each change of a file in it. **Whatever is decided about a job, is decided right after a
//! look**, so by what its note says now; and a change is written only over the very text that somebody decided about.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use deckhand_files::save::Why;
use deckhand_protocol::{
    command::{
        automation::JobReply,
        desk::Done,
        files::{DiskHas, OnDisk},
    },
    error::{ErrorCode, Refusal},
    id::JobId,
    text::Sha256,
};
use jiff::tz::TimeZone;

use super::{
    Jobs, admit,
    edit::NOTE_BYTES_MAX,
    hash_of_bytes,
    note::Note,
    owner,
    state::{Folder, Seen},
};
use crate::{
    docs::ExpectedFolders,
    engine::{
        Cx, GivenUp, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Save, Work,
            files::{self, Files, Item, Kind, Last, New, NewFile, NotDone, Over, Saved},
        },
        on,
    },
    model::{Model, place::Place},
};

/// Somebody can change a note at any time, with any program.
const EVERY: Duration = Duration::from_secs(10);
/// After one that didn't settle all that was due.
const SOON: Duration = Duration::from_secs(1);
const NOTES_MAX: usize = 200;
const ENTRIES_MAX: usize = 4096;
/// Where every system says what time it is here.
const LOCAL_TIME: &str = "/etc/localtime";
const LOCAL_TIME_BYTES_MAX: usize = 256 * 1024;

/// Where the notes are. `None`: nowhere, and there are no jobs. (Who sets the user's folders says it, at the start and whenever it changes.)
pub fn notes_are_in(cx: &mut Cx<'_>, place: Option<Place>) {
    let now = cx.now();
    let jobs = &mut cx.model[Jobs];
    if jobs.folder.get(&()).map(|folder| &folder.named) == place.as_ref() {
        return;
    }
    jobs.notes.remove_each(|_, _| true);
    jobs.folder.remove(&());
    if let Some(named) = place {
        let folder = Folder { named, real: None, zone: None, since: (now.mono, now.wall), is_looking: false, settled: false, next: now.mono, not_before: now.mono, written: cx.unit(), limit: None };
        cx.model[Jobs].folder.insert((), folder);
    }
}
/// Something is another way than before, so all is looked at now, and decided anew.
pub(super) fn soon(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    if let Some(folder) = cx.model[Jobs].folder.change(&()) {
        (folder.next, folder.not_before) = (now, now);
    }
}
/// Something outside our own writers changed a note, so any look already in flight is stale.
pub(super) fn changed_outside(cx: &mut Cx<'_>) {
    let unit = cx.unit();
    if let Some(folder) = cx.model[Jobs].folder.change(&()) {
        folder.written = unit;
    }
    soon(cx);
}
pub(super) fn begins(cx: &mut Cx<'_>) {
    let Some(work) = look(cx.model) else { return };
    let (unit, now) = (cx.unit(), cx.now().mono);
    let begun = cx.begin(on::work(work), Looked(unit)).is_ok();
    let folder = cx.model[Jobs].folder.change(&()).expect("just seen");
    (folder.is_looking, folder.next) = (begun, now.after(if begun { EVERY } else { SOON }));
    folder.not_before = folder.not_before.max(now.after(SOON));
}
pub(super) fn look(model: &Model) -> Option<Look> {
    let folder = model[Jobs].folder.get(&())?.named.clone();
    Some(Look { folder, home: model.engine.setup().home.clone() })
}
/// Whether somebody is changing a note right now: what a look says of that one is of before or of after.
pub(super) fn is_writing(cx: &Cx<'_>) -> bool {
    cx.is_queued::<Changed>(|_| true) || cx.is_queued::<Written>(|_| true) || cx.is_at_work::<Changed>(|_| true) || cx.is_at_work::<Written>(|_| true)
}
/// What a look saw is what is known from now on. `false`: a note was written since it began, so it says nothing.
pub(super) fn takes_in(cx: &mut Cx<'_>, began: UnitNo, saw: Saw) -> bool {
    let is_writing = is_writing(cx);
    let jobs = &mut cx.model[Jobs];
    let Some(folder) = jobs.folder.get(&()).filter(|folder| folder.named == saw.folder && began >= folder.written && !is_writing) else { return false };
    if folder.real != saw.real || folder.zone != saw.zone {
        let folder = jobs.folder.change(&()).expect("just seen");
        (folder.real, folder.zone) = (saw.real, saw.zone);
    }
    jobs.notes.remove_each(|file, _| !saw.notes.contains_key(file));
    for (file, seen) in saw.notes {
        if seen.id().is_some_and(|id| jobs.rules.get(&()).and_then(|r| r.retired.get(id)) == Some(&seen.hash())) {
            jobs.notes.remove(&file);
            continue;
        }
        if jobs.notes.get(&file) != Some(&seen) {
            jobs.notes.insert(file, seen);
        }
    }
    true
}

#[derive(Debug, Clone, PartialEq)]
struct Looked(UnitNo);
impl Unasked for Looked {}
impl Step for Looked {
    type Came = Saw;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<Done> {
        let now = cx.now().mono;
        let Some(folder) = cx.model[Jobs].folder.change(&()) else { return Ok(Done {}.into()) };
        folder.is_looking = false;
        let is_other = came.as_ref().is_ok_and(|saw| saw.folder != folder.named);
        folder.not_before = if is_other { now } else { folder.not_before.max(now.after(SOON)) };
        // (what can't be looked at stays as it was, and nothing begins by it)
        if let Ok(saw) = came {
            if takes_in(cx, self.0, saw) {
                admit::settle(cx);
            } else {
                cx.model[Jobs].folder.change(&()).expect("just seen").next = now;
            }
        }
        Ok(Done {}.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Look {
    folder: Place,
    home: Place,
}
#[derive(Debug)]
pub(super) struct Saw {
    pub folder: Place,
    pub real: Option<Place>,
    pub zone: Option<TimeZone>,
    pub notes: BTreeMap<Place, Seen>,
}
impl Work for Look {
    type Made = Saw;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Saw, Refusal> {
        let files = outside.files();
        let time = files.read(&Place::new(LOCAL_TIME).expect("a path"), LOCAL_TIME_BYTES_MAX, Over::Refuse);
        let zone = time.ok().and_then(|time| TimeZone::tzif("Local", &time.bytes).ok());
        let at = files.at(&self.folder, Last::Followed)?;
        let real = at.is.map(|_| at.real);
        let notes = real.as_ref().map_or(Ok(BTreeMap::new()), |real| self.notes(files, real, zone.as_ref()))?;
        Ok(Saw { folder: self.folder, real, zone, notes })
    }
}
impl Look {
    fn notes(&self, files: &mut dyn Files, folder: &Place, zone: Option<&TimeZone>) -> Result<BTreeMap<Place, Seen>, Refusal> {
        let mut notes: BTreeMap<Place, Seen> = BTreeMap::new();
        let mut names: BTreeMap<JobId, String> = BTreeMap::new();
        let page = files.page(folder, None, ENTRIES_MAX)?;
        let named = page.entries.iter().filter(|(_, is)| is.kind == Kind::File).filter_map(|(way, _)| Some((way.text()?, way.from(folder)?)));
        for (name, file) in named.filter(|(name, _)| is_note(name)).take(NOTES_MAX) {
            let text = files.read(&file, NOTE_BYTES_MAX, Over::Refuse).and_then(|read| String::from_utf8(read.bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, "It isn't text.")));
            let (text, mut nameless) = text.map_or_else(|why| (String::new(), Some(why.message().to_owned())), |text| (text, None));
            let note = Note::read(&text, name.strip_suffix(".md").expect("`is_note`")).here(zone);
            if let Some(id) = note.id.clone().filter(|_| nameless.is_none()) {
                match names.get(&id) {
                    Some(first) => nameless = Some(format!("its id, {id}, is also that of {first}: give this note its own")),
                    None => drop(names.insert(id, name.to_owned())),
                }
            } else if nameless.is_none() {
                nameless = Some(note.why_broken().unwrap_or("it has no `id`").to_owned());
            }
            let place = owner::place(&self.home, &note.folder);
            let at = place.and_then(|place| files.at(&place, Last::Followed).ok());
            let execution = at.filter(|at| at.is.as_ref().is_some_and(|is| is.kind == Kind::Folder)).map(|at| at.real);
            notes.insert(file, Seen { text: text.into(), note: Arc::new(note), nameless, execution });
        }
        Ok(notes)
    }
}
impl Folder {
    pub(super) fn contains_note(&self, file: &Place) -> bool {
        let contains = |folder: &Place| folder.way_to(file).is_some_and(|name| !name.contains('/') && is_note(name));
        contains(&self.named) || self.real.as_ref().is_some_and(contains)
    }
}
/// The name of a file right in the folder.
fn is_note(name: &str) -> bool {
    name.ends_with(".md") && !name.starts_with('.')
}

// ---- changing one

/// What is done to a note. `is`: the text that somebody decided about, and nothing is done to another one.
#[derive(Clone, PartialEq)]
pub(super) enum Change {
    Text {
        file: Place,
        is: Sha256,
        text: Arc<str>,
        folders: ExpectedFolders,
    },
    /// In the folder, under this name or the next that is free.
    New {
        folder: Place,
        name: String,
        text: Arc<str>,
        folders: ExpectedFolders,
    },
    Trash {
        folders: ExpectedFolders,
        file: Place,
        is: Sha256,
    },
}
/// (Without the texts: this ends in logs.)
impl std::fmt::Debug for Change {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text { file, .. } => write!(f, "note {file:?} changes"),
            Self::New { folder, name, .. } => write!(f, "note {name} is new in {folder:?}"),
            Self::Trash { file, .. } => write!(f, "note {file:?} goes"),
        }
    }
}
impl Work for Change {
    /// The file.
    type Made = Place;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        let files = outside.files();
        let (Self::Text { folders, .. } | Self::New { folders, .. } | Self::Trash { folders, .. }) = &self;
        folders.check(files)?;
        match self {
            Self::Text { file, is, text, .. } => saves(files, file, is, &text),
            Self::New { folder, name, text, .. } => makes(files, &folder, &name, &text),
            Self::Trash { file, is, .. } => {
                let found = files.at(&file, Last::Itself)?;
                let Some(thing) = found.is.filter(|thing| found.real == file && thing.kind == Kind::File) else {
                    return Err(is_another());
                };
                let read = files.read(&file, NOTE_BYTES_MAX, Over::Refuse)?;
                if read.is.at != file || read.is.is.id != thing.id || hash_of_bytes(&read.bytes) != is {
                    return Err(is_another());
                }
                files.trash(&read.is).map_err(|not| {
                    if not.why == files::Hitch::Changed { is_another() } else { Refusal::new(ErrorCode::NoAccess, format!("The note couldn't be moved to the Trash: {:?}.", not.why)) }
                })?;
                Ok(file)
            }
        }
    }
}
fn is_another() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The note was changed or deleted meanwhile. Nothing was done.")
}
fn saves(files: &mut dyn Files, file: Place, is: Sha256, text: &str) -> Result<Place, Refusal> {
    let not = |code, why: &str| Err(Refusal::new(code, format!("The note wasn't saved: {why}.")));
    match files.save(&Save { to: file.clone(), text: text.as_bytes().into(), instead_of: OnDisk::File(DiskHas { hash: is }), within: None }) {
        Saved::Saved(_) => Ok(file),
        Saved::NotKept(_, why) => Err(Refusal::new(ErrorCode::NoAccess, format!("The note was written, but the drive couldn't promise to keep it: {why}."))),
        Saved::Untouched(Why::Changed) => Err(is_another()),
        Saved::Untouched(Why::ReadOnly) => not(ErrorCode::NoAccess, "it can't be written to"),
        Saved::Untouched(Why::TooLarge) => not(ErrorCode::TooLarge, "it is too large"),
        Saved::Untouched(Why::Failed(why)) => not(ErrorCode::NoAccess, &why.to_string()),
        Saved::KeptBeside(..) => not(ErrorCode::Conflict, "another program wrote it in the same moment, and both versions are in the folder"),
    }
}
fn makes(files: &mut dyn Files, folder: &Place, name: &str, text: &str) -> Result<Place, Refusal> {
    let not = |why: &NotDone| files::not_made(&format!("{name}.md"), why);
    let nth = |n: u32| folder.inside(&if n == 1 { format!("{name}.md") } else { format!("{name}-{n}.md") }).expect("a short name");
    files::folders_above(files, &nth(1)).1.map_err(|why| not(&why))?;
    let new = New::File(NewFile { text: text.as_bytes().into(), mode: 0o644 });
    for n in 1..100 {
        match files.make_kept(&nth(n), &new) {
            Ok((Item { at, .. }, Ok(()))) => return Ok(at),
            Ok((_, Err(why))) => return Err(Refusal::new(ErrorCode::NoAccess, format!("The note was written, but the drive couldn't promise to keep it: {why:?}."))),
            Err(why) if why.why == files::Hitch::Taken => {}
            Err(why) => return Err(not(&why)),
        }
    }
    Err(Refusal::new(ErrorCode::AlreadyExists, "There are too many notes with that name."))
}

/// For a command that answers with the job.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Written(pub JobId);
impl Step for Written {
    type Came = Place;
    type Reply = JobReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<JobReply> {
        was_written(cx, came.is_ok());
        let path = cx.see().host(&came?);
        Ok(JobReply { job: self.0, path, run: None }.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        was_written(cx, false);
    }
}
/// For one that doesn't, and for the core itself.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Changed(pub Option<deckhand_protocol::id::RunId>);
impl Unasked for Changed {}
impl Step for Changed {
    type Came = Place;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<Done> {
        was_written(cx, came.is_ok());
        if came.is_ok()
            && let Some(id) = self.0
            && let Some(run) = cx.model[Jobs].runs.change(&id)
        {
            run.note_updated = true;
        }
        came.map(|_| Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        was_written(cx, false);
    }
}
/// After one that failed the next look is at its usual time: the core's own changes would else be tried again and again at once.
fn was_written(cx: &mut Cx<'_>, is_done: bool) {
    let unit = cx.unit();
    if let Some(folder) = cx.model[Jobs].folder.change(&()) {
        folder.written = unit;
    }
    super::command::write_ended(cx);
    if is_done {
        soon(cx);
    }
}

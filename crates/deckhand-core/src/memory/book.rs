//! The files of the notes: one for each owner, in a folder of their own. **They are the truth:** a worker reads them anew each time, so
//! what somebody wrote there with another program counts. What couldn't be read is said to be so, and never taken for nothing.

use std::time::Duration;

use deckhand_files::credentials::is_secret_name;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    memory::NoteRef,
};

use super::{Act, Memory, Owner, Row, Sees, What, line::Line, note::quoted};
use crate::{
    engine::io::{
        Effect, Outside, Pool, Work,
        files::{Files, Found, Inside, Kind, Last, Over, Reach},
    },
    limits::{NOTE_FILE_BYTES_MAX, NOTE_FILES_MAX},
    model::{Model, place::Place},
    workspace::{self, Held},
};

/// Where the notes are: in the main folder. If there is none, or another program reads what is in there for every project, they are in
/// Deckhand's own.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    folder: Place,
    /// This has to be there. If it isn't, its disk may be away, and nobody can say what is in it.
    main: Option<Place>,
}
impl Shelf {
    pub fn of(model: &Model) -> Result<Self, Refusal> {
        let main = workspace::held(model, Held::Main)?.filter(|_| !model.memory.are_apart()).cloned();
        let folder = main.as_ref().map_or_else(|| model.engine.data().inside("v2/notes"), |main| main.inside("agent-notes")).expect("a short name");
        Ok(Self { folder, main })
    }
}

/// Reads all notes there are.
#[derive(Debug, PartialEq)]
pub struct Reads {
    pub shelf: Shelf,
    /// A folder that somebody named, to be an owner: where it really is.
    pub named: Option<Place>,
}
impl Work for Reads {
    type Made = Book;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Book, Refusal> {
        let files = outside.files();
        let named = self.named.map(|place| real_folder(files, &place)).transpose()?;
        let (folder, files) = read(files, &self.shelf)?;
        Ok(Book { shelf: self.shelf, folder, files, named })
    }
}
fn real_folder(files: &mut dyn Files, place: &Place) -> Result<Place, Refusal> {
    let Found { real, is } = files.at(place, Last::Followed)?;
    if is.is_some_and(|is| is.kind == Kind::Folder) { Ok(real) } else { Err(Refusal::new(ErrorCode::NotFound, format!("{} isn't a folder that is there.", place.name()))) }
}
fn read(files: &mut dyn Files, shelf: &Shelf) -> Result<(Place, Vec<File>), Refusal> {
    if let Some(main) = &shelf.main {
        real_folder(files, main).map_err(|why| why.in_words("The main folder isn't there now, so nobody can tell which notes there are."))?;
    }
    let Found { real: folder, is } = files.at(&shelf.folder, Last::Itself)?;
    match is.map(|is| is.kind) {
        None => return Ok((folder, vec![])),
        Some(Kind::Folder) => {}
        Some(_) => return Err(Refusal::new(ErrorCode::NotReadable, format!("{} isn't a folder, or it is a link to one. Deckhand keeps notes only in a folder of its own.", folder.name()))),
    }
    let list = files.list(&folder, &Reach { entries: NOTE_FILES_MAX, depth: 0, enters: &|_| false })?;
    match list.inside {
        Inside::All => {}
        Inside::More | Inside::Passed => return Err(Refusal::new(ErrorCode::TooLarge, format!("There are more than {NOTE_FILES_MAX} files in {}.", folder.name()))),
        Inside::Unreadable => return Err(Refusal::new(ErrorCode::NoAccess, format!("Not all of {} can be read.", folder.name()))),
    }
    let mut all = vec![];
    for entry in list.entries {
        // (a name that isn't text is none of ours)
        let Some((at, stem)) = entry.way.text().and_then(|way| Some((folder.inside(way)?, way.strip_suffix(".md")?.to_string()))) else { continue };
        if !stem.starts_with('.') {
            all.push(File::read(files, at, stem, entry.is.kind));
        }
    }
    Ok((folder, all))
}

/// What a worker found.
#[derive(Debug)]
pub struct Book {
    pub shelf: Shelf,
    folder: Place,
    files: Vec<File>,
    pub named: Option<Place>,
}
#[derive(Debug)]
pub struct File {
    pub at: Place,
    stem: String,
    pub bytes: usize,
    lines: Result<Vec<Line>, Refusal>,
}
impl File {
    fn read(files: &mut dyn Files, at: Place, stem: String, kind: Kind) -> Self {
        let text = match kind {
            Kind::File => files.read(&at, NOTE_FILE_BYTES_MAX, Over::Refuse).map(|read| read.bytes),
            _ => Err(Refusal::new(ErrorCode::NotReadable, format!("{} is no file, or a link to one.", at.name()))),
        };
        let bytes = text.as_ref().map_or(0, Vec::len);
        Self { at, stem, bytes, lines: text.map(|text| text.split(|byte| *byte == b'\n').filter_map(Line::read).collect()) }
    }
    /// Entries of an old diary, that were brought in. They are found, and aren't told at a start.
    pub fn is_history(&self) -> bool {
        self.stem.ends_with(HISTORY)
    }
}
const HISTORY: &str = ".history";
const EVERYONES: &str = "everyone";
const NOBODYS: &str = "unknown";

/// One note as it stands there.
#[derive(Debug, Clone)]
pub struct Note<'a> {
    pub owner: Owner,
    pub line: &'a Line,
    pub file: &'a File,
}
impl Note<'_> {
    pub fn may(&self, sees: &Sees, act: Act) -> bool {
        sees.may(act, &Row { owner: &self.owner, what: What::Note { locked: self.line.is("locked") } })
    }
    /// What it says, in a sentence for somebody who may see it. (Another program can have written a secret there.)
    pub fn told(&self) -> String {
        format!("{} ({}{})", quoted(self.line.text()), self.line.name(), if self.line.is("pinned") { ", pinned" } else { "" })
    }
}
impl Book {
    /// All notes but those that were forgotten. **Whose each is, the store says now,** and whether the asker may see it, `Note::may`.
    pub fn notes<'a>(&'a self, model: &Model) -> impl Iterator<Item = Note<'a>> {
        let all = self.files.iter().flat_map(|file| file.lines.iter().flatten().map(move |line| (file, line)));
        let whose = move |(file, line): (&'a File, &'a Line)| Note { owner: model.memory.owner_of_file(&file.stem), line, file };
        all.map(whose).filter(move |note| !model.memory.is_hidden(&note.owner, note.line.text()))
    }
    /// Whether all files of these owners could be read. If not, nobody knows what isn't there.
    pub fn all_read(&self, model: &Model, whose: impl Fn(&Owner) -> bool) -> Result<(), Refusal> {
        self.files.iter().filter(|file| whose(&model.memory.owner_of_file(&file.stem))).try_for_each(|file| file.lines.as_ref().map(drop).map_err(Clone::clone))
    }
    /// The note that somebody has seen. **If it isn't there as they have seen it, nothing may be done to it.**
    pub fn find<'a>(&'a self, model: &Model, sees: &Sees, seen: &NoteRef) -> Result<Note<'a>, Refusal> {
        let its: Vec<_> = self.notes(model).filter(|note| note.line.id == seen.note && note.may(sees, Act::See)).collect();
        let same: Vec<_> = its.iter().filter(|note| note.line.name() == *seen).collect();
        let (code, why) = match (&same[..], its.first()) {
            ([note], _) if note.may(sees, Act::Change) => return Ok((*note).clone()),
            ([note], _) if note.line.is("locked") => (ErrorCode::Locked, "The user locked this note.".into()),
            ([_], _) => (ErrorCode::UserOnly, "This note isn't your project's, so you can only read it.".into()),
            ([one, other, ..], _) => (ErrorCode::NotNow, format!("Somebody has copied this note: it is in {} and in {}. Take one of them out by hand.", one.file.at.name(), other.file.at.name())),
            ([], Some(now)) => (ErrorCode::Stale, format!("This note was changed since. Now it says: {}.", now.told())),
            ([], None) => {
                self.all_read(model, |owner| sees.may(Act::See, &Row { owner, what: What::Note { locked: false } }))?;
                (ErrorCode::NotFound, format!("There is no {}, or not any more.", seen.note))
            }
        };
        Err(Refusal::new(code, why))
    }

    /// Where a new note of theirs goes, and how many bytes are there. If they have no file yet, it gets its name now, and keeps it.
    pub fn place_for(&self, memory: &mut Memory, owner: &Owner) -> (Place, usize) {
        let at = |stem: &str| self.folder.inside(&format!("{stem}.md")).expect("a short name");
        let stem = memory.file_of(owner).unwrap_or_else(|| {
            // (a file that nobody knows can be anybody's)
            let is_free = |stem: &String| !self.files.iter().any(|file| whose(&file.stem) == *stem) && memory.note_files.find(stem).is_none();
            let stem = names_for(owner).find(is_free).expect("there are numbers enough");
            memory.note_files.insert(stem.clone(), owner.clone());
            stem
        });
        let file = self.files.iter().find(|file| file.stem.to_lowercase() == stem);
        (file.map_or_else(|| at(&stem), |file| file.at.clone()), file.map_or(0, |file| file.bytes))
    }
}
/// The name of an owner's file without what says which of theirs it is. (A disk may take a large letter for a small one.)
fn whose(stem: &str) -> String {
    stem.strip_suffix(HISTORY).unwrap_or(stem).to_lowercase()
}
/// After the folder, so that somebody who looks there finds theirs: `site`, `site-2`, …
fn names_for(owner: &Owner) -> impl Iterator<Item = String> + use<> {
    let name = if let Owner::Folder(at) | Owner::Project(at) = owner { at.name() } else { "" };
    let plain: String = name.to_lowercase().chars().map(|letter| if letter.is_ascii_alphanumeric() { letter } else { '-' }).take(40).collect();
    let plain = plain.trim_matches('-');
    // (Deckhand leaves a file alone whose name says that there are secrets in it)
    let is_good = !plain.is_empty() && ![EVERYONES, NOBODYS].contains(&plain) && !is_secret_name(&format!("{plain}.md"));
    let name = if is_good { plain.to_string() } else { "project".into() };
    (1..).map(move |n| if n == 1 { name.clone() } else { format!("{name}-{n}") })
}

impl Memory {
    fn owner_of_file(&self, stem: &str) -> Owner {
        match &*whose(stem) {
            EVERYONES => Owner::Everyone,
            stem => self.note_files.get(&stem.to_string()).cloned().unwrap_or(Owner::Unknown),
        }
    }
    fn file_of(&self, owner: &Owner) -> Option<String> {
        match owner {
            Owner::Everyone => Some(EVERYONES.into()),
            Owner::Unknown => Some(NOBODYS.into()),
            _ => self.note_files.iter().find(|(_, its)| *its == owner).map(|(stem, _)| stem.clone()),
        }
    }
}

//! Short library files. Absence is a checked image, never a fallback for an unreadable file.
use super::Library;
use crate::{
    engine::{
        Cx,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Kind, Last, New, NewFile},
        },
    },
    ledger::{self, Change, Image, Part},
    model::place::Place,
};
use deckhand_protocol::{
    command::library::LedgerKind,
    error::{ErrorCode, Refusal},
    number::Count,
    text::{Line, Sha256, Wall},
};
use std::{collections::BTreeMap, time::Duration};

pub(super) fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
pub(super) fn stale() -> Refusal {
    Refusal::new(ErrorCode::Stale, "A library file or its folder changed. Preview it again.")
}
pub(super) fn count(n: usize) -> Count {
    Count::new(n as u64).unwrap_or(Count::MAX)
}
pub(super) fn folder(cx: &Cx<'_>) -> Result<Place, Refusal> {
    cx.model[Library].folders.get(&()).and_then(|f| f.instructions.clone()).ok_or_else(|| bad("Choose a main folder first."))
}
pub(super) fn inside(folder: &Place, name: &str) -> Result<Place, Refusal> {
    folder.inside(name).ok_or_else(|| bad("This path is too long."))
}
pub(super) fn change(kind: LedgerKind, action: &str, parts: Vec<Part>) -> Change {
    Change { kind, action: Line::cleaned(action), parts, summary: None, why: None, is_kept: true }
}

#[derive(Clone, PartialEq)]
pub(super) struct Document {
    pub at: Place,
    pub text: String,
    pub hash: Option<Sha256>,
    pub written: Option<Wall>,
    pub is_link: bool,
    pub under_link: bool,
}
impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Document").field(&self.at).field(&self.hash).finish()
    }
}
impl Document {
    fn read(files: &mut dyn Files, at: Place, native: bool, project: Option<&Place>) -> Result<Self, Refusal> {
        let found = files.at(&at, Last::Itself)?;
        let is_link = found.is.as_ref().is_some_and(|it| it.kind == Kind::Link);
        let under_link = found.real != at;
        if !native && (is_link || under_link) || files.is_secret(&at) {
            return Err(Refusal::new(ErrorCode::NotReadable, "Expected a regular library file without links."));
        }
        // Only native discovery may resolve links. Open the checked target without following a second redirect.
        let found = if is_link { files.at(&at, Last::Followed)? } else { found };
        if project.is_some_and(|root| root.way_to(&at).is_some() && root.way_to(&found.real).is_none()) {
            return Err(Refusal::new(ErrorCode::NotReadable, "A project instruction link leads outside the project."));
        }
        let Some(item) = found.is else {
            return Ok(Self { at, text: String::new(), hash: None, written: None, is_link, under_link });
        };
        let real = found.real;
        if item.kind != Kind::File || item.names != 1 || files.is_secret(&real) {
            return Err(Refusal::new(ErrorCode::NotReadable, "Expected a regular library file."));
        }
        let read = files.read_to_remember(&real, real.folder().as_ref(), 1024 * 1024)?;
        if read.is.at != real || read.is.is.names != 1 || read.cut {
            return Err(stale());
        }
        let hash = Some(Image::of_text(&read.bytes).hash());
        let text = String::from_utf8(read.bytes).map_err(|_| bad("Expected UTF-8 text."))?;
        Ok(Self { at, text, hash, written: Some(Wall::at(read.is.is.written / 1_000_000)), is_link, under_link })
    }
    pub fn linked(&self) -> bool {
        self.is_link || self.under_link
    }
    pub fn part(&self, text: Option<&str>) -> Part {
        assert!(!self.linked(), "a linked source is read-only");
        Part::Direct { at: self.at.clone(), was: self.hash.map_or(Image::Nothing, Image::File), to: text.map(|t| New::File(NewFile { text: t.as_bytes().into(), mode: 0o600 })) }
    }
    pub fn json<T: serde::de::DeserializeOwned + Default>(&self) -> Result<T, Refusal> {
        if self.hash.is_none() {
            return Ok(T::default());
        }
        serde_json::from_str(&self.text).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("Cannot read {}. It was left alone.", self.at.name())))
    }
}
/// Managed files first (never follow a link), then native sources. Project links must stay in the checkout.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Read(pub Vec<Place>, pub Vec<Place>, pub Option<Place>);
impl Read {
    pub fn managed(files: Vec<Place>) -> Self {
        Self(files, vec![], None)
    }
}
pub(super) type Documents = BTreeMap<Place, Document>;
impl Work for Read {
    type Made = Documents;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Documents, Refusal> {
        let mut bytes = 0;
        let mut docs = Documents::new();
        for (paths, native) in [(self.0, false), (self.1, true)] {
            for at in paths {
                let std::collections::btree_map::Entry::Vacant(entry) = docs.entry(at) else { continue };
                let doc = Document::read(outside.files(), entry.key().clone(), native, self.2.as_ref())?;
                bytes += doc.text.len();
                if bytes > 4 * 1024 * 1024 {
                    return Err(Refusal::new(ErrorCode::TooLarge, "Too much library text to read at once."));
                }
                entry.insert(doc);
            }
        }
        Ok(docs)
    }
}
pub(super) fn unheld(cx: &Cx<'_>, docs: &Documents) -> Result<(), Refusal> {
    if docs.keys().any(|at| ledger::is_open(cx.model, at)) {
        return Err(Refusal::new(ErrorCode::NotNow, "A library file is still being changed."));
    }
    Ok(())
}

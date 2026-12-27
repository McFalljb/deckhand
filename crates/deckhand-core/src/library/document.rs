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
}
impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Document").field(&self.at).field(&self.hash).finish()
    }
}
impl Document {
    pub fn read(files: &mut dyn Files, at: Place) -> Result<Self, Refusal> {
        let found = files.at(&at, Last::Itself)?;
        if found.real != at || files.is_secret(&at) || found.is.as_ref().is_some_and(|it| it.kind != Kind::File || it.names != 1) {
            return Err(Refusal::new(ErrorCode::NotReadable, "Expected a regular library file without links."));
        }
        if found.is.is_none() {
            return Ok(Self { at, text: String::new(), hash: None, written: None });
        }
        let read = files.read_to_remember(&at, at.folder().as_ref(), 1024 * 1024)?;
        if read.is.at != at || read.is.is.names != 1 || read.cut {
            return Err(stale());
        }
        let hash = Some(Image::of_text(&read.bytes).hash());
        let text = String::from_utf8(read.bytes).map_err(|_| bad("Expected UTF-8 text."))?;
        Ok(Self { at, text, hash, written: Some(Wall::at(read.is.is.written / 1_000_000)) })
    }
    pub fn part(&self, text: Option<&str>) -> Part {
        Part::Direct { at: self.at.clone(), was: self.hash.map_or(Image::Nothing, Image::File), to: text.map(|t| New::File(NewFile { text: t.as_bytes().into(), mode: 0o600 })) }
    }
    pub fn json<T: serde::de::DeserializeOwned + Default>(&self) -> Result<T, Refusal> {
        if self.hash.is_none() {
            return Ok(T::default());
        }
        serde_json::from_str(&self.text).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("Cannot read {}. It was left alone.", self.at.name())))
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Read(pub Vec<Place>);
pub(super) type Documents = BTreeMap<Place, Document>;
impl Work for Read {
    type Made = Documents;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Documents, Refusal> {
        let mut bytes = 0;
        self.0
            .into_iter()
            .map(|at| {
                let doc = Document::read(outside.files(), at.clone())?;
                bytes += doc.text.len();
                if bytes > 4 * 1024 * 1024 {
                    return Err(Refusal::new(ErrorCode::TooLarge, "Too much library text to read at once."));
                }
                Ok((at, doc))
            })
            .collect()
    }
}
pub(super) fn unheld(cx: &Cx<'_>, docs: &Documents) -> Result<(), Refusal> {
    if docs.keys().any(|at| ledger::is_open(cx.model, at)) {
        return Err(Refusal::new(ErrorCode::NotNow, "A library file is still being changed."));
    }
    Ok(())
}

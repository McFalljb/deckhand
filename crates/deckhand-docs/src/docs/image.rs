//! Both `doc.image` and a browser's image URL name an image of a current document, never an arbitrary file.

use std::{sync::LazyLock, time::Duration};

use deckhand_protocol::{
    caller::Caller,
    command::files::{DocImage, DocImageReply},
    error::{ErrorCode, Refusal},
    image::ImageKind,
    limits::IMAGE_BYTES_MAX,
    number::Count,
};
use deckhand_syntax::Language;
use regex::Regex;

use super::{Docs, Text};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Found, SignIn},
        },
        on,
    },
    model::{Model, place::Place},
    workspace::{Bounds, For, bounds},
};

/// Capture the cheap shared text here. Scan it on the file worker, not on the writer thread.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageRead {
    asked: DocImage,
    rev: Count,
    text: Text,
    file: Place,
    bounds: Bounds,
}

fn missing() -> Refusal {
    Refusal::new(ErrorCode::NotInDocument, "This isn't a local image in the open document.")
}

impl ImageRead {
    pub fn checked(model: &Model, caller: &Caller, asked: DocImage) -> Result<Self, Refusal> {
        let doc = model[Docs].doc(asked.doc)?;
        if doc.left.is_some() || doc.reach(model, caller, For::Read).is_err() {
            return Err(Refusal::new(ErrorCode::NotFound, "This document isn't open."));
        }
        asked.check().map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
        let source = &asked.source;
        if Language::for_path(doc.place.name()).map(Language::name) != Some("markdown") || source.starts_with('/') || source.split('/').any(|part| part == "..") {
            return Err(missing());
        }
        let file = doc.opened.real.folder().and_then(|folder| folder.inside(source)).ok_or_else(missing)?;
        let bounds = bounds(model, caller, &file, For::Read)?;
        Ok(Self { asked, rev: doc.rev, text: doc.text.clone(), file, bounds })
    }

    /// A move, a new revision, or a loss of access while the worker was reading invalidates the answer.
    pub fn current(&self, model: &Model, caller: &Caller) -> Result<(), Refusal> {
        let now = Self::checked(model, caller, self.asked.clone())?;
        if now.rev == self.rev && now.file == self.file && now.bounds == self.bounds { Ok(()) } else { Err(missing()) }
    }
}

// Inline images as in web/src/ui/markdown.ts, including angle brackets and an optional title.
// Match a whole destination (not a prefix), skipping escaped punctuation, inline code and fenced code.
fn names(text: &[u8], source: &str) -> bool {
    static INLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\\.|`[^`]*`|!\[[^\]]*\]\([ \t]*(?:<([^>]+)>|((?:[^() \t]|\([^() \t]*\))+))(?:[ \t]+"[^"]*")?[ \t]*\)"#).unwrap());
    let mut fence = None;
    for line in std::str::from_utf8(text).expect("a document is text").lines().map(str::trim_start) {
        if let Some(end) = fence {
            if line.starts_with(end) {
                fence = None;
            }
        } else if line.starts_with("```") || line.starts_with("~~~") {
            fence = Some(&line[..3]);
        } else if INLINE.captures_iter(line).any(|m| m.get(1).or_else(|| m.get(2)).is_some_and(|matched| matched.as_str() == source)) {
            return true;
        }
    }
    false
}

impl Work for ImageRead {
    type Made = (ImageKind, Vec<u8>);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        if !names(&self.text.bytes(), &self.asked.source) {
            return Err(missing());
        }
        let files = outside.files();
        if files.class(&self.file) != SignIn::No {
            return Err(missing());
        }
        let parent = self.file.folder().ok_or_else(missing)?;
        let read = files.read_to_remember(&self.file, Some(&parent), IMAGE_BYTES_MAX as usize)?;
        if read.is.is.sign_in != SignIn::No {
            return Err(missing());
        }
        self.bounds.judge(files, &Found { real: read.is.at, is: Some(read.is.is) })?;
        let kind = ImageKind::of(&read.bytes).ok_or_else(|| Refusal::new(ErrorCode::NotAnImage, "This isn't a supported image."))?;
        Ok((kind, read.bytes))
    }
}

impl Handle<Docs> for DocImage {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<DocImageReply> {
        let read = ImageRead::checked(cx.model, cx.caller, self)?;
        cx.wait(on::work(read.clone()), read)
    }
}
impl Step for ImageRead {
    type Came = <Self as Work>::Made;
    type Reply = DocImageReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        self.current(cx.model, cx.caller)?;
        let (kind, bytes) = came?;
        Ok(DocImageReply { kind, image: cx.stream(cx.link(), bytes.into()) }.into())
    }
}

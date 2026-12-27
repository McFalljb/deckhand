//! The text of one document. It is a list of shared pieces, so that a copy of it costs nothing, and an edit copies only the
//! pieces that it touches.
//!
//! Measured for a key press on the Linux desktop: in 20 MB one shared text takes 4 ms, this list 25 µs, and in 100 KB less
//! than 1 µs. A tree of pieces would take 3 µs, which nobody would notice.

use std::{fmt, sync::Arc};

use super::edit::{self, Edit};

/// What a piece has at least, but for the last one, and at most.
const LEAST: usize = 4 << 10;
const MOST: usize = 16 << 10;

#[derive(Clone, PartialEq, Eq, Default)]
pub struct Text {
    pieces: Arc<[Arc<str>]>,
    len: usize,
}

impl Text {
    pub fn new(text: &str) -> Self {
        let mut made = Maker::default();
        made.add(text);
        made.done()
    }
    pub fn len(&self) -> usize {
        self.len
    }
    /// All of it in one, for a client or a file.
    pub fn bytes(&self) -> Arc<[u8]> {
        self.pieces.concat().into_bytes().into()
    }
    /// Whether a batch can begin and end its edits there: within the text, not inside a character, and not between the `\r` and
    /// the `\n` of one line end.
    pub fn takes(&self, edits: &[Edit]) -> bool {
        let mut on = self.go();
        edits.iter().flat_map(|edit| [edit.at, edit.end()]).all(|at| {
            let before = at.checked_sub(1).and_then(|at| on.byte(at));
            match on.byte(at) {
                None => at == self.len,
                Some(b'\n') => before != Some(b'\r'),
                Some(byte) => !(0x80..0xc0).contains(&byte),
            }
        })
    }
    /// With a batch that it `takes`.
    pub fn after(&self, edits: &[Edit]) -> Self {
        let (mut on, mut made, mut at) = (self.go(), Maker::default(), 0);
        for edit in edits {
            on.parts(at, edit.at, |piece, part| made.share(piece, part));
            made.add(&edit.insert);
            at = edit.end();
        }
        on.parts(at, self.len, |piece, part| made.share(piece, part));
        made.done()
    }
    /// The batch that takes this one back, for the text after it.
    pub fn inverse(&self, edits: &[Edit]) -> Vec<Edit> {
        let mut on = self.go();
        let deleted = edits.iter().map(|edit| {
            let mut deleted = String::with_capacity(edit.delete);
            on.parts(edit.at, edit.end(), |_, part| deleted.push_str(part));
            deleted
        });
        edit::inverse(edits, deleted)
    }
    /// The batch that makes another text of this one: one edit, of what is between the part that both begin with and the one that both end
    /// with. None if they are the same.
    pub fn to(&self, other: &Self) -> Vec<Edit> {
        let (old, new) = (self.pieces.concat(), other.pieces.concat());
        if old == new {
            return vec![];
        }
        let is_place = |text: &str, at: usize| text.is_char_boundary(at) && !(text[..at].ends_with('\r') && text[at..].starts_with('\n'));
        let mut from = old.bytes().zip(new.bytes()).take_while(|(a, b)| a == b).count();
        while !(is_place(&old, from) && is_place(&new, from)) {
            from -= 1;
        }
        let rest = old.as_bytes()[from..].iter().rev().zip(new.as_bytes()[from..].iter().rev());
        let mut rest = rest.take_while(|(a, b)| a == b).count();
        while !(is_place(&old, old.len() - rest) && is_place(&new, new.len() - rest)) {
            rest -= 1;
        }
        vec![Edit { at: from, delete: old.len() - rest - from, insert: new[from..new.len() - rest].into() }]
    }
    fn go(&self) -> Going<'_> {
        Going { pieces: &self.pieces, n: 0, before: 0 }
    }

    pub fn check(&self) {
        assert_eq!(self.pieces.iter().map(|piece| piece.len()).sum::<usize>(), self.len, "a text knows its length");
        assert!(self.pieces.iter().all(|piece| !piece.is_empty() && piece.len() <= MOST), "a piece is empty, or too large to copy for one key");
        let all_but_last = self.pieces.split_last().map_or(&[][..], |(_, others)| others);
        assert!(all_but_last.iter().all(|piece| piece.len() >= LEAST), "a text falls into crumbs");
    }
}
/// (Never the user's words: this ends in logs.)
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Text({} bytes)", self.len)
    }
}

/// Goes through the pieces. Going on from where it is costs little, and so a whole batch is one way through the text.
struct Going<'a> {
    pieces: &'a [Arc<str>],
    n: usize,
    /// How many bytes there are before piece `n`.
    before: usize,
}
impl<'a> Going<'a> {
    /// The piece that has this byte. `None` at the end of the text, and after it.
    fn to(&mut self, at: usize) -> Option<&'a Arc<str>> {
        while at < self.before {
            self.n -= 1;
            self.before -= self.pieces[self.n].len();
        }
        while let Some(piece) = self.pieces.get(self.n) {
            if at < self.before + piece.len() {
                return Some(piece);
            }
            self.before += piece.len();
            self.n += 1;
        }
        None
    }
    fn byte(&mut self, at: usize) -> Option<u8> {
        self.to(at).map(|piece| piece.as_bytes()[at - self.before])
    }
    /// The text between two places, piece by piece, and what of each.
    fn parts(&mut self, from: usize, to: usize, mut each: impl FnMut(&'a Arc<str>, &'a str)) {
        let mut at = from;
        while at < to {
            let piece = self.to(at).expect("within the text");
            let part = &piece[at - self.before..piece.len().min(to - self.before)];
            each(piece, part);
            at += part.len();
        }
    }
}

/// Makes a text from its beginning to its end.
#[derive(Default)]
struct Maker {
    pieces: Vec<Arc<str>>,
    len: usize,
    /// The piece that is being made.
    open: String,
}
impl Maker {
    fn add(&mut self, mut text: &str) {
        while !text.is_empty() {
            let (now, rest) = text.split_at(text.floor_char_boundary(MOST / 2));
            self.open.push_str(now);
            text = rest;
            if self.open.len() > MOST {
                let half = self.open.split_off(self.open.floor_char_boundary(self.open.len() / 2));
                self.close();
                self.open = half;
            }
        }
    }
    /// A part of an old piece. A whole one is shared, unless it or the one before it is too small.
    fn share(&mut self, piece: &Arc<str>, part: &str) {
        let is_large = |len| len >= LEAST;
        if part.len() == piece.len() && is_large(piece.len()) && (self.open.is_empty() || is_large(self.open.len())) {
            self.close();
            self.len += piece.len();
            self.pieces.push(piece.clone());
        } else {
            self.add(part);
        }
    }
    fn close(&mut self) {
        if !self.open.is_empty() {
            self.len += self.open.len();
            self.pieces.push(std::mem::take(&mut self.open).into());
        }
    }
    fn done(mut self) -> Text {
        self.close();
        Text { pieces: self.pieces.into(), len: self.len }
    }
}

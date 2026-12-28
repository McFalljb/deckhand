//! What a terminal printed last, and what else happened to it, each in its place among the bytes. Everybody who looks reads
//! from here, each from their own place, and whoever comes back goes on from here if it is still there.

use std::collections::VecDeque;

use deckhand_protocol::{frame::Grid, limits::CHUNK_BYTES_MAX};

use crate::limits::{OUTPUT_KEPT_MAX, VIEWER_BEHIND_MAX};

/// What a mark counts for whoever is behind, beside the bytes: a program can be resized again and again, and print nothing.
pub(super) const MARK_COUNTS: usize = 4 << 10;

/// How far somebody is: all bytes before `offset`, and the first so many of all marks that there ever were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub offset: u64,
    marks: u64,
}
impl Place {
    /// Where somebody is who has had this next.
    pub fn after(self, next: Next) -> Self {
        match next {
            Next::Bytes(count) => Self { offset: self.offset + count as u64, ..self },
            Next::Mark(_) => Self { marks: self.marks + 1, ..self },
        }
    }
}
/// What isn't a byte, before the byte at its offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mark {
    Size(Grid),
    /// Whoever has scrolled back goes down.
    Scroll,
}
#[derive(Debug)]
pub struct Tail {
    bytes: VecDeque<u8>,
    /// Where they begin.
    base: u64,
    marks: VecDeque<(u64, Mark)>,
    /// How many there were before these, and where the last of them was.
    marks_gone: u64,
    gone_at: Option<u64>,
}
/// What comes next for somebody: so many bytes, or a mark.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    Bytes(usize),
    Mark(Mark),
}
impl Tail {
    pub fn new(offset: u64) -> Self {
        Self { bytes: VecDeque::new(), base: offset, marks: VecDeque::new(), marks_gone: 0, gone_at: None }
    }
    pub fn printed(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }
    pub fn marked(&mut self, mark: Mark) {
        self.marks.push_back((self.end().offset, mark));
    }
    pub fn end(&self) -> Place {
        Place { offset: self.base + self.bytes.len() as u64, marks: self.marks_gone + self.marks.len() as u64 }
    }
    /// Where somebody goes on who has read all bytes before `offset`. `None`: with a picture. Which of the marks just there it
    /// had read, nobody knows. To get them once more is harmless, but not to get one of two sizes once more: what a smaller one
    /// cut off is gone.
    pub fn at(&self, offset: u64) -> Option<Place> {
        let is_here = (self.base..=self.end().offset).contains(&offset) && self.gone_at.is_none_or(|gone| gone < offset);
        let before = self.marks.partition_point(|(at, _)| *at < offset);
        let just_there = self.marks.range(before..).take_while(|(at, _)| *at == offset).filter(|(_, mark)| matches!(mark, Mark::Size(_))).count();
        (is_here && just_there <= 1).then_some(Place { offset, marks: self.marks_gone + before as u64 })
    }
    /// Whether whoever is there can go on.
    pub fn has(&self, place: Place) -> bool {
        let end = self.end();
        (self.base..=end.offset).contains(&place.offset) && (self.marks_gone..=end.marks).contains(&place.marks)
    }
    /// What somebody lacks, in bytes, and in marks for as many as each of them counts.
    pub fn lacks(&self, place: Place) -> usize {
        let end = self.end();
        (end.offset - place.offset) as usize + (end.marks - place.marks) as usize * MARK_COUNTS
    }
    /// What comes next for somebody there who can take so many bytes. A mark counts none.
    pub fn next(&self, place: Place, most: usize) -> Option<Next> {
        let mark = self.marks.get((place.marks - self.marks_gone) as usize);
        if let Some((_, mark)) = mark.filter(|(at, _)| *at == place.offset) {
            return Some(Next::Mark(*mark));
        }
        let until = mark.map_or(self.end().offset, |(at, _)| *at);
        let count = ((until - place.offset) as usize).min(most).min(CHUNK_BYTES_MAX as usize);
        (count > 0).then_some(Next::Bytes(count))
    }
    /// So many bytes from there on.
    pub fn bytes(&self, place: Place, count: usize) -> Vec<u8> {
        let from = (place.offset - self.base) as usize;
        self.bytes.range(from..from + count).copied().collect()
    }
    /// Up to the last `max_bytes` printed bytes still kept in the tail.
    pub fn recent(&self, max_bytes: usize) -> Vec<u8> {
        let take = self.bytes.len().min(max_bytes);
        let from = self.bytes.len() - take;
        self.bytes.range(from..).copied().collect()
    }
    /// Lets go of what nobody needs: those who go on from here need everything from `first` on, and whoever comes back most
    /// often no more than the last of it.
    pub fn let_go(&mut self, first: Option<Place>) {
        let end = self.end();
        let first = first.unwrap_or(end);
        let from = first.offset.min(end.offset - (OUTPUT_KEPT_MAX as u64).min(end.offset)).max(self.base);
        self.bytes.drain(..(from - self.base) as usize);
        self.base = from;
        let too_many = |it: &Self| it.marks.len() * MARK_COUNTS > VIEWER_BEHIND_MAX;
        while self.marks_gone < first.marks
            && let Some((at, _)) = self.marks.front().copied()
            && (at < from || too_many(self))
        {
            self.marks.pop_front();
            (self.marks_gone, self.gone_at) = (self.marks_gone + 1, Some(at));
        }
        if self.bytes.capacity() > 4 * self.bytes.len().max(OUTPUT_KEPT_MAX) {
            self.bytes.shrink_to(OUTPUT_KEPT_MAX);
        }
    }
    pub fn check(&self) {
        assert!(self.marks.iter().map(|(at, _)| *at).is_sorted() && self.marks.iter().all(|(at, _)| (self.base..=self.end().offset).contains(at)));
        assert!(self.gone_at.is_none_or(|gone| gone <= self.end().offset && self.marks_gone > 0));
        assert!(self.bytes.len() <= VIEWER_BEHIND_MAX + 2 * CHUNK_BYTES_MAX as usize, "{} bytes are kept", self.bytes.len());
    }
    #[cfg(test)]
    pub fn marks(&self) -> usize {
        self.marks.len()
    }
}

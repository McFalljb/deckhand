//! Batches of text edits, with the core's own rules (src/core/doc_service.odin: doc_ops_shape,
//! doc_ops_apply, doc_pos_map, doc_ops_transform). An op replaces the bytes [at, at+del) of a text
//! with `ins`; a batch's ops are sorted, do not overlap, and are all offsets into the one text the
//! batch applies to.

use std::ops::Range;
use std::time::{Duration, Instant};

use deckhand_wire::doc::DocOp;
use gpui_kit::component::input::Rope;
use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};

/// [`changes`] gives up looking for smaller changes after this long.
const DIFF_TIME: Duration = Duration::from_millis(100);

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Op {
    pub at: usize,
    pub del: usize,
    pub ins: String,
}

impl Op {
    pub fn new(at: usize, del: usize, ins: impl Into<String>) -> Self {
        Self { at, del, ins: ins.into() }
    }

    pub fn end(&self) -> usize {
        self.at + self.del
    }

    pub(crate) fn to_wire(&self) -> DocOp {
        DocOp { at: self.at as i64, del: self.del as i64, ins: self.ins.clone() }
    }
}

/// A doc.patch's ops (None: a negative offset).
pub(crate) fn from_wire(ops: &[DocOp]) -> Option<Vec<Op>> {
    ops.iter().map(|o| Some(Op::new(usize::try_from(o.at).ok()?, usize::try_from(o.del).ok()?, o.ins.clone()))).collect()
}

/// `at` is between a "\r" and its "\n".
fn in_crlf(text: &Rope, at: usize) -> bool {
    at > 0 && at < text.len() && text.byte(at) == b'\n' && text.byte(at - 1) == b'\r'
}

/// A place an edit may start or end (tb_boundary): never inside a character or a "\r\n".
pub fn boundary(text: &Rope, at: usize) -> bool {
    at <= text.len() && text.is_char_boundary(at) && !in_crlf(text, at)
}

/// The batch is sorted and inside a text of `len` bytes.
pub fn shape(ops: &[Op], len: usize) -> bool {
    let mut from = 0;
    ops.iter().all(|o| {
        let ok = o.at >= from && o.del <= len && o.at <= len - o.del;
        from = o.at.saturating_add(o.del);
        ok
    })
}

/// doc_ops_validate: the shape, and every offset on a boundary.
pub fn valid(text: &Rope, ops: &[Op]) -> bool {
    shape(ops, text.len()) && ops.iter().all(|o| boundary(text, o.at) && boundary(text, o.end()))
}

/// Applies a batch, last op first so the earlier offsets hold.
pub fn apply(text: &mut Rope, ops: &[Op]) {
    for o in ops.iter().rev() {
        text.remove(o.at..o.end());
        text.insert(o.at, &o.ins);
    }
}

/// What a batch does to the length.
pub fn delta(ops: &[Op]) -> isize {
    ops.iter().map(|o| o.ins.len() as isize - o.del as isize).sum()
}

/// The batch that undoes `ops` (not applied yet), on the text after them.
pub fn invert(text: &Rope, ops: &[Op]) -> Vec<Op> {
    let mut shift = 0isize;
    ops.iter()
        .map(|o| {
            let at = o.at.saturating_add_signed(shift);
            shift += o.ins.len() as isize - o.del as isize;
            Op::new(at, o.ins.len(), text.slice(o.at..o.end()).to_string())
        })
        .collect()
}

/// Where position `p` goes once `ops` are applied. `tie_after`: at an insert exactly at `p`, after
/// the inserted text; `inside_after`: from inside a replaced range, after its new text.
pub fn map_pos(p: usize, ops: &[Op], tie_after: bool, inside_after: bool) -> usize {
    let mut shift = 0isize;
    for o in ops {
        let e = o.end();
        if e < p || (o.del > 0 && e == p) {
            shift += o.ins.len() as isize - o.del as isize;
            continue;
        }
        if o.at > p {
            break;
        }
        if o.at == p {
            if !tie_after {
                break;
            }
            shift += o.ins.len() as isize;
            if o.del > 0 {
                break;
            }
            continue;
        }
        return o.at.saturating_add_signed(shift) + if inside_after { o.ins.len() } else { 0 };
    }
    p.saturating_add_signed(shift)
}

/// `a` as a batch on the text after `b` (both are on the same text). What either deletes goes,
/// every insert stays; at one place `a`'s insert goes after `b`'s when `a_after`.
pub fn transform(a: &[Op], b: &[Op], a_after: bool) -> Vec<Op> {
    let mut out: Vec<Op> = Vec::with_capacity(a.len());
    let mut cuts = Vec::new();
    for o in a {
        let first = out.len();
        if !o.ins.is_empty() {
            out.push(Op::new(map_pos(o.at, b, a_after, true), 0, o.ins.clone()));
        }
        if o.del == 0 {
            continue;
        }
        // cut at every edge of b's ops: each piece is deleted by b whole or not at all, and b's
        // inserts fall between pieces
        cuts.clear();
        cuts.push(o.at);
        for x in b {
            cuts.extend([x.at, x.end()].into_iter().filter(|c| *c > o.at && *c < o.end()));
        }
        cuts.push(o.end());
        for w in cuts.windows(2) {
            let (lo, hi) = (w[0], w[1]);
            if hi <= lo || b.iter().any(|x| x.del > 0 && x.at <= lo && hi <= x.end()) {
                continue;
            }
            let (s, t) = (map_pos(lo, b, true, true), map_pos(hi, b, false, false));
            if t <= s {
                continue;
            }
            match out[first..].last_mut() {
                Some(last) if last.end() == s => last.del += t - s,
                _ => out.push(Op::new(s, t - s, "")),
            }
        }
    }
    out
}

/// Both sides of [`transform`]: (`a` after `b`, `b` after `a`). Applying `a` then the second gives
/// the same text as `b` then the first.
pub fn cross(a: &[Op], b: &[Op], a_after: bool) -> (Vec<Op>, Vec<Op>) {
    (transform(a, b, a_after), transform(b, a, !a_after))
}

enum Seg<'a> {
    Keep(usize),
    Del(usize),
    Ins(&'a str),
}

/// One batch doing `a`, then `b` (which is on the text after `a`).
pub fn compose(a: &[Op], b: &[Op]) -> Vec<Op> {
    // each batch as a walk over its text, ending in an endless Keep
    fn walk(ops: &[Op], del_first: bool) -> std::vec::IntoIter<Seg<'_>> {
        let (mut segs, mut at) = (Vec::with_capacity(ops.len() * 3 + 1), 0);
        for o in ops {
            segs.push(Seg::Keep(o.at - at));
            let edit = [Seg::Del(o.del), Seg::Ins(&o.ins)];
            if del_first {
                segs.extend(edit)
            } else {
                segs.extend(edit.into_iter().rev())
            }
            at = o.end();
        }
        segs.push(Seg::Keep(usize::MAX));
        segs.into_iter()
    }
    fn last(out: &mut Vec<Op>, at: usize) -> &mut Op {
        if out.last().is_none_or(|o| o.end() != at) {
            out.push(Op::new(at, 0, ""));
        }
        out.last_mut().expect("just pushed")
    }
    let mut out: Vec<Op> = Vec::with_capacity(a.len() + b.len());
    let mut at = 0; // in a's text
    let (mut wa, mut wb) = (walk(a, true), walk(b, false));
    let (mut sa, mut sb) = (wa.next(), wb.next());
    loop {
        match (&mut sa, &mut sb) {
            (Some(Seg::Keep(0) | Seg::Ins("")), _) => sa = wa.next(),
            (_, Some(Seg::Keep(0) | Seg::Del(0))) => sb = wb.next(),
            (Some(Seg::Del(n)), _) => {
                if *n > 0 {
                    last(&mut out, at).del += *n;
                }
                at += *n;
                sa = wa.next();
            }
            (_, Some(Seg::Ins(s))) => {
                if !s.is_empty() {
                    last(&mut out, at).ins.push_str(s);
                }
                sb = wb.next();
            }
            (Some(Seg::Keep(n)), Some(Seg::Keep(m))) => {
                let k = (*n).min(*m);
                if wa.len() == 0 && wb.len() == 0 {
                    break; // both in their endless tail
                }
                at += k;
                *n -= k;
                *m -= k;
            }
            (Some(Seg::Keep(n)), Some(Seg::Del(m))) => {
                let k = (*n).min(*m);
                last(&mut out, at).del += k;
                at += k;
                *n -= k;
                *m -= k;
            }
            (Some(Seg::Ins(s)), Some(Seg::Keep(m))) => {
                let k = s.len().min(*m);
                last(&mut out, at).ins.push_str(&s[..k]);
                *s = &s[k..];
                *m -= k;
            }
            (Some(Seg::Ins(s)), Some(Seg::Del(m))) => {
                let k = s.len().min(*m);
                *s = &s[k..];
                *m -= k;
            }
            (None, _) | (_, None) => break,
        }
    }
    out.retain(|o| o.del > 0 || !o.ins.is_empty());
    out
}

/// One op turning `a` into `b` (their common ends kept, whole characters and line ends), or none.
pub fn diff(a: &Rope, b: &Rope) -> Vec<Op> {
    if a == b {
        return Vec::new();
    }
    let same = |p: &(u8, u8)| p.0 == p.1;
    let mut pre = a.bytes().zip(b.bytes()).take_while(same).count();
    while !boundary(a, pre) || !boundary(b, pre) {
        pre -= 1;
    }
    let most = a.len().min(b.len()) - pre;
    let mut suf = a.bytes_at(a.len()).reversed().zip(b.bytes_at(b.len()).reversed()).take(most).take_while(same).count();
    while !boundary(a, a.len() - suf) || !boundary(b, b.len() - suf) {
        suf -= 1;
    }
    vec![Op::new(pre, a.len() - pre - suf, b.slice(pre..b.len() - suf).to_string())]
}

/// What turns `a` into `b`, each change an op of its own (lines, then the bytes of those that
/// changed), so that an edit between two of them keeps its place when it is moved over them.
pub fn changes(a: &Rope, b: &Rope) -> Vec<Op> {
    let until = Instant::now() + DIFF_TIME;
    let mut out = Vec::new();
    for whole in diff(a, b) {
        let (old, new) = (a.slice(whole.at..whole.end()).to_string(), whole.ins);
        let (was, now): (Vec<&str>, Vec<&str>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
        let (mut i, mut j) = (0, 0);
        for part in capture_diff_slices_deadline(Algorithm::Myers, &was, &now, Some(until)) {
            let (tag, was, now) = (part.tag(), &was[part.old_range()], &now[part.new_range()]);
            let (i2, j2) = (i + was.iter().map(|l| l.len()).sum::<usize>(), j + now.iter().map(|l| l.len()).sum::<usize>());
            if tag != DiffTag::Equal {
                byte_changes(&old[i..i2], &new[j..j2], whole.at + i, until, &mut out);
            }
            (i, j) = (i2, j2);
        }
    }
    out
}

/// What turns `old`, which starts at byte `at`, into `new`: all but the bytes they share, of which
/// only whole characters and line ends count.
fn byte_changes(old: &str, new: &str, at: usize, until: Instant, out: &mut Vec<Op>) {
    let edge = |s: &str, i: usize| s.is_char_boundary(i) && !(s.as_bytes()[..i].ends_with(b"\r") && s.as_bytes()[i..].starts_with(b"\n"));
    let (mut i, mut j) = (0, 0); // told up to here
    let mut tell = |old: Range<usize>, new: &str| {
        if !old.is_empty() || !new.is_empty() {
            out.push(Op::new(at + old.start, old.len(), new));
        }
    };
    for part in capture_diff_slices_deadline(Algorithm::Myers, old.as_bytes(), new.as_bytes(), Some(until)) {
        if part.tag() != DiffTag::Equal {
            continue;
        }
        let (mut same, shift) = (part.old_range(), part.new_range().start as isize - part.old_range().start as isize);
        let both = |k: usize| edge(old, k) && edge(new, k.saturating_add_signed(shift));
        while !same.is_empty() && !both(same.start) {
            same.start += 1;
        }
        while !same.is_empty() && !both(same.end) {
            same.end -= 1;
        }
        if !same.is_empty() {
            tell(i..same.start, &new[j..same.start.saturating_add_signed(shift)]);
            (i, j) = (same.end, same.end.saturating_add_signed(shift));
        }
    }
    tell(i..old.len(), &new[j..]);
}

/// The same edit of `text`, no op writing again what it has at either end (an input method commits
/// a word as a replacement of the whole text).
pub fn narrow(text: &Rope, ops: Vec<Op>) -> Vec<Op> {
    let mut out = Vec::with_capacity(ops.len());
    for o in ops {
        if o.del == 0 || o.ins.is_empty() {
            out.push(o);
            continue;
        }
        let was = Rope::from_str(&text.slice(o.at..o.end()).to_string());
        out.extend(diff(&was, &Rope::from_str(&o.ins)).into_iter().map(|d| Op { at: o.at + d.at, ..d }));
    }
    out
}

/// The same edit with no op's edge inside a "\r\n" of `text` (the core refuses one there).
pub fn snap(text: &Rope, ops: Vec<Op>) -> Vec<Op> {
    let mut out: Vec<Op> = Vec::with_capacity(ops.len());
    for o in ops {
        match out.last_mut() {
            Some(l) if l.end() == o.at && in_crlf(text, o.at) => {
                l.del += o.del;
                l.ins.push_str(&o.ins);
            }
            _ => out.push(o),
        }
    }
    for o in &mut out {
        if in_crlf(text, o.at) {
            o.at -= 1;
            o.del += 1;
            o.ins.insert(0, '\r');
        }
        if in_crlf(text, o.end()) {
            o.del += 1;
            o.ins.push('\n');
        }
    }
    out
}

/// The first part of a batch that fits one doc_edit (`max_ops`, `max_bytes` of text), and the rest
/// as a batch on the text after it. A part never ends inside a character or on a "\r" (the next
/// part would start inside a line end).
pub fn split(mut ops: Vec<Op>, max_ops: usize, max_bytes: usize) -> (Vec<Op>, Vec<Op>) {
    let (mut n, mut bytes) = (0, 0);
    while n < ops.len() && n < max_ops && bytes + ops[n].ins.len() <= max_bytes {
        bytes += ops[n].ins.len();
        n += 1;
    }
    let mut rest = ops.split_off(n);
    if n == 0 && !rest.is_empty() {
        let whole = &rest[0].ins;
        let mut k = max_bytes;
        while !whole.is_char_boundary(k) || whole.as_bytes()[k - 1] == b'\r' {
            k -= 1;
            if k == 0 {
                k = whole.floor_char_boundary(max_bytes);
                break;
            }
        }
        let tail = rest[0].ins.split_off(k);
        let end = rest[0].end();
        ops.push(std::mem::replace(&mut rest[0], Op::new(end, 0, tail)));
    }
    let shift = delta(&ops);
    for o in &mut rest {
        o.at = o.at.saturating_add_signed(shift);
    }
    (ops, rest)
}

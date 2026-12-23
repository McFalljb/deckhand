//! Batches of text edits, with the core's own rules (src/core/doc_service.odin: doc_ops_shape,
//! doc_ops_apply, doc_pos_map, doc_ops_transform). An op replaces the bytes [at, at+del) of a text
//! with `ins`; a batch's ops are sorted, do not overlap, and are all offsets into the one text the
//! batch applies to.

use std::collections::HashMap;
use std::convert::Infallible;
use std::ops::Range;

use deckhand_wire::doc::DocOp;
use gpui_kit::component::input::Rope;
use similar::algorithms::{Capture, Compact, DiffHook, Replace};
use similar::{DiffOp, DiffTag};

/// [`changes`] gives up looking for smaller changes after this many steps: some 100 ms of them. Steps and
/// not time, so that two texts have one answer, however busy the machine is.
pub const DIFF_STEPS: usize = 16 << 20;
/// Texts longer than this together are matched by their words before their bytes.
const WORDS_FROM: usize = 4 << 10;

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

/// Whether both take out some of the same text (both are on the same text); `put`: and each has text
/// to put there.
pub fn overlap(a: &[Op], b: &[Op], put: bool) -> bool {
    let takes = |o: &&Op| o.del > 0 && !(put && o.ins.is_empty());
    a.iter().filter(takes).any(|o| b.iter().filter(takes).any(|x| x.at < o.end() && o.at < x.end()))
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
    changes_within(a, b, DIFF_STEPS).0
}

/// [`changes`] in no more than `steps`, and whether they are all there is to find. False: it gave up, and
/// an op may replace text that did not change. What an edit moved over it puts in is kept all the same;
/// what it takes out of such text comes back ([`overlap`]).
pub fn changes_within(a: &Rope, b: &Rope, steps: usize) -> (Vec<Op>, bool) {
    let (mut out, mut exact) = (Vec::new(), true);
    for whole in diff(a, b) {
        // whole lines: where one was changed at both ends, what it was is still in one piece
        let start = whole.at - a.bytes_at(whole.at).reversed().take_while(|c| *c != b'\n').count();
        let rest = a.len() - whole.end();
        let after = rest.min(a.bytes_at(whole.end()).take_while(|c| *c != b'\n').count() + 1);
        let (old, new) = (a.slice(start..whole.end() + after).to_string(), b.slice(start..b.len() - rest + after).to_string());
        let (was, now): (Vec<&str>, Vec<&str>) = (old.split_inclusive('\n').collect(), new.split_inclusive('\n').collect());
        let mut look = Look { left: steps, exact: true };
        let (mut i, mut j) = (0, 0);
        for part in look.lines(&was, &now) {
            let (tag, was, now) = (part.tag(), &was[part.old_range()], &now[part.new_range()]);
            let (i2, j2) = (i + was.iter().map(|l| l.len()).sum::<usize>(), j + now.iter().map(|l| l.len()).sum::<usize>());
            if tag != DiffTag::Equal {
                byte_changes(&old[i..i2], &new[j..j2], start + i, &mut look, &mut out);
            }
            (i, j) = (i2, j2);
        }
        exact = look.exact;
    }
    (out, exact)
}

/// A search for what two texts share.
pub(crate) struct Look {
    /// The steps there are for searches (what else is done is linear).
    pub left: usize,
    /// No search ran out of them.
    pub exact: bool,
}

/// A run both texts have: where in the old one, where in the new one, how long.
type Run = (usize, usize, usize);

impl Look {
    /// The smallest difference of two texts' lines (or words), or one with whole blocks where it gave up.
    /// Each line is read once, for its number: a step costs the same however long they are.
    pub fn lines(&mut self, old: &[&str], new: &[&str]) -> Vec<DiffOp> {
        let mut numbers = HashMap::new();
        let [old, new] = [old, new].map(|lines| {
            let number = |line| {
                let next = numbers.len();
                *numbers.entry(line).or_insert(next)
            };
            lines.iter().copied().map(number).collect::<Vec<usize>>()
        });
        self.diff(&old, &new)
    }

    fn diff<T: Copy + Eq>(&mut self, old: &[T], new: &[T]) -> Vec<DiffOp> {
        let mut found = Compact::new(Replace::new(Capture::new()), old, new);
        self.search(&mut found, (old, 0), (new, 0));
        let Ok(()) = found.finish();
        found.into_inner().into_inner().into_ops()
    }

    /// Myers' algorithm, the one in linear space ("An O(ND) Difference Algorithm and Its Variations", 4b).
    /// `similar` has it too, but stops only by the clock. Each text comes with where it starts in the whole.
    fn search<T: Eq>(&mut self, out: &mut impl DiffHook<Error = Infallible>, (mut old, mut i): (&[T], usize), (mut new, mut j): (&[T], usize)) {
        let same = |p: &(&T, &T)| p.0 == p.1;
        let pre = old.iter().zip(new).take_while(same).count();
        if pre > 0 {
            let Ok(()) = out.equal(i, j, pre);
        }
        ((old, i), (new, j)) = ((&old[pre..], i + pre), (&new[pre..], j + pre));
        let suf = old.iter().rev().zip(new.iter().rev()).take_while(same).count();
        (old, new) = (&old[..old.len() - suf], &new[..new.len() - suf]);
        let middle = if old.is_empty() || new.is_empty() { None } else { self.middle(old, new) };
        if let Some((x, y)) = middle {
            self.search(out, (&old[..x], i), (&new[..y], j));
            self.search(out, (&old[x..], i + x), (&new[y..], j + y));
        } else {
            if !old.is_empty() {
                let Ok(()) = out.delete(i, old.len(), j);
            }
            if !new.is_empty() {
                let Ok(()) = out.insert(i, j, new.len());
            }
        }
        if suf > 0 {
            let Ok(()) = out.equal(i + old.len(), j + new.len(), suf);
        }
    }

    /// Where the shortest way from one text to the other, which start and end with different things, can be
    /// cut in two: where the ways from its start meet those from its end. None: no steps are left.
    fn middle<T: Eq>(&mut self, old: &[T], new: &[T]) -> Option<(usize, usize)> {
        let (n, m) = (old.len(), new.len());
        let delta = n as isize - m as isize;
        let odd = delta & 1 == 1;
        // of each diagonal k = x - y, the farthest x: from the start, and from the end backwards
        // (d rounds are d * (d + 1) steps, so there are no more than this)
        let most = (n + m).div_ceil(2).min(self.left.isqrt()) + 1;
        let at = |k: isize| (k + most as isize) as usize;
        let mut far = [vec![0; 2 * most + 1], vec![0; 2 * most + 1]];
        for d in 0..most as isize {
            let round = 2 * (d as usize + 1);
            if self.left < round {
                break;
            }
            self.left -= round;
            for back in [false, true] {
                for k in (-d..=d).rev().step_by(2) {
                    let [ahead, behind] = &mut far;
                    let (mine, other) = if back { (behind, ahead) } else { (ahead, behind) };
                    let from = if k == -d || (k != d && mine[at(k - 1)] < mine[at(k + 1)]) { mine[at(k + 1)] } else { mine[at(k - 1)] + 1 };
                    let y = (from as isize - k) as usize;
                    let run = match (from < n && y < m, back) {
                        (false, _) => 0,
                        // (most of the time: asked first, as a build that is not optimized is slow to begin the rest)
                        (_, false) if old[from] != new[y] => 0,
                        (_, true) if old[n - from - 1] != new[m - y - 1] => 0,
                        (_, false) => old[from..].iter().zip(&new[y..]).take_while(|p| p.0 == p.1).count(),
                        (_, true) => old[..n - from].iter().rev().zip(new[..m - y].iter().rev()).take_while(|p| p.0 == p.1).count(),
                    };
                    self.left = self.left.saturating_sub(run);
                    let x = from + run;
                    mine[at(k)] = x;
                    // they meet on a way forward when it is an odd number of changes long, else backward
                    if odd != back && (k - delta).abs() <= d - isize::from(odd) && x + other[at(delta - k)] >= n {
                        return Some(if back { (n - x, m - (y + run)) } else { (from, y) });
                    }
                }
            }
        }
        self.left = 0;
        self.exact = false;
        None
    }

    fn bytes(&mut self, old: &str, new: &str, i: usize, j: usize, out: &mut Vec<Run>) {
        if old.is_empty() || new.is_empty() {
            return;
        }
        for part in self.diff(old.as_bytes(), new.as_bytes()) {
            if part.tag() == DiffTag::Equal {
                push_run(out, (i + part.old_range().start, j + part.new_range().start, part.old_range().len()));
            }
        }
    }

    /// What `old` and `new` share, in order.
    fn shared(&mut self, old: &str, new: &str) -> Vec<Run> {
        // one is in the other, whole but for its line end: no search can do better, and none is
        // as fast when what is around it is large
        let line = |s: &str| s.trim_end_matches(['\r', '\n']).len();
        let (o, n) = (line(old), line(new));
        if old[o..] == new[n..] {
            let inside = if o <= n { new[..n].find(&old[..o]).map(|at| (0, at, o)) } else { old[..o].find(&new[..n]).map(|at| (at, 0, n)) };
            if let Some(run) = inside {
                return vec![run, (o, n, old.len() - o)];
            }
        }
        let mut out = Vec::new();
        let (mut i, mut j) = (0, 0);
        if old.len() + new.len() > WORDS_FROM {
            // the words each has once keep their places, and the bytes between two of them are few
            let (was, now) = words_once(old, new);
            for part in self.lines(&was.iter().map(|w| w.1).collect::<Vec<_>>(), &now.iter().map(|w| w.1).collect::<Vec<_>>()) {
                if part.tag() != DiffTag::Equal {
                    continue;
                }
                for ((i2, word), (j2, _)) in was[part.old_range()].iter().zip(&now[part.new_range()]) {
                    self.bytes(&old[i..*i2], &new[j..*j2], i, j, &mut out);
                    push_run(&mut out, (*i2, *j2, word.len()));
                    (i, j) = (i2 + word.len(), j2 + word.len());
                }
            }
        }
        self.bytes(&old[i..], &new[j..], i, j, &mut out);
        out
    }
}

/// Runs that touch are one: no edge between them has to be a character's or a line end's.
fn push_run(out: &mut Vec<Run>, (i, j, len): Run) {
    match out.last_mut() {
        Some(last) if (last.0 + last.2, last.1 + last.2) == (i, j) => last.2 += len,
        _ => out.push((i, j, len)),
    }
}

/// A word and where it is.
type Word<'a> = (usize, &'a str);

/// The words that are in both texts, and once in each: where, in the order of each.
fn words_once<'a>(old: &'a str, new: &'a str) -> (Vec<Word<'a>>, Vec<Word<'a>>) {
    fn words(s: &str) -> impl Iterator<Item = Word<'_>> {
        s.split_inclusive(|c: char| !c.is_alphanumeric()).map(|w| (w.as_ptr() as usize - s.as_ptr() as usize, w))
    }
    let mut times: HashMap<&str, (u32, u32)> = HashMap::new();
    words(old).for_each(|(_, w)| times.entry(w).or_default().0 += 1);
    words(new).for_each(|(_, w)| times.entry(w).or_default().1 += 1);
    let once = |s: &'a str| words(s).filter(|(_, w)| times[w] == (1, 1)).collect();
    (once(old), once(new))
}

/// What turns `old`, which starts at byte `at`, into `new`: all but the bytes they share, of which
/// only whole characters and line ends count.
fn byte_changes(old: &str, new: &str, at: usize, look: &mut Look, out: &mut Vec<Op>) {
    let edge = |s: &str, i: usize| s.is_char_boundary(i) && !(s.as_bytes()[..i].ends_with(b"\r") && s.as_bytes()[i..].starts_with(b"\n"));
    let (mut i, mut j) = (0, 0); // told up to here
    let mut tell = |old: Range<usize>, new: &str| {
        if !old.is_empty() || !new.is_empty() {
            out.push(Op::new(at + old.start, old.len(), new));
        }
    };
    for (was, now, len) in look.shared(old, new) {
        let (mut same, shift) = (was..was + len, now as isize - was as isize);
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time_budget;

    #[test]
    fn a_search_that_gives_up_says_so() {
        let find = |a: &str, b: &str, steps| {
            let (from, to) = (Rope::from_str(a), Rope::from_str(b));
            let (ops, exact) = changes_within(&from, &to, steps);
            let mut text = from.clone();
            apply(&mut text, &ops);
            assert!(valid(&from, &ops) && text == to, "right in any case: {ops:?}");
            (ops, exact)
        };
        let changes = vec![Op::new(1, 1, "1"), Op::new(4, 0, "2")];
        assert_eq!(find("abcde", "a1cd2e", DIFF_STEPS), (changes, true));
        assert_eq!(find("abcde", "a1cd2e", 0), (vec![Op::new(1, 3, "1cd2")], false));
        assert!(find("abc", "abc", 0).1, "nothing to look for");
    }

    /// The smallest there is, for every two short texts, and right with any number of steps.
    #[test]
    fn a_search_finds_the_smallest_difference() {
        let texts: Vec<Vec<u8>> = (0..=6).flat_map(|n| (0..3u32.pow(n)).map(move |i| (0..n).map(|k| (i / 3u32.pow(k) % 3) as u8).collect())).collect();
        let mut gave_up = 0;
        for (ix, old) in texts.iter().enumerate() {
            for new in texts.iter().skip(ix % 7).step_by(7) {
                let mut most = vec![0; new.len() + 1]; // the longest text that is in both
                for a in old {
                    let mut diagonal = 0;
                    for (j, b) in new.iter().enumerate() {
                        let above = most[j + 1];
                        most[j + 1] = if a == b { diagonal + 1 } else { above.max(most[j]) };
                        diagonal = above;
                    }
                }
                for left in [usize::MAX, ix % 40] {
                    let mut look = Look { left, exact: true };
                    let (mut i, mut j, mut shared) = (0, 0, 0);
                    for part in look.diff(old, new) {
                        (i, j) = (i + part.old_range().len(), j + part.new_range().len());
                        if part.tag() == DiffTag::Equal {
                            assert_eq!(old[part.old_range()], new[part.new_range()]);
                            shared += part.old_range().len();
                        }
                    }
                    assert_eq!((i, j), (old.len(), new.len()));
                    assert!(shared == most[new.len()] || !look.exact, "{old:?} {new:?}: {shared}");
                    assert!(look.exact || left < usize::MAX);
                    gave_up += usize::from(!look.exact);
                }
            }
        }
        assert!(gave_up > 10_000, "{gave_up}");
    }

    /// Lines that differ only at their ends: were each step to read them, it would be 270 GB.
    #[test]
    fn a_step_costs_the_same_however_long_the_lines_are() {
        let [a, b] = ["a", "b"].map(|end| "a".repeat(64 << 10) + end);
        let mut look = Look { left: 4 << 20, exact: true };
        let start = time_budget::ran();
        let found = look.lines(&[a.as_str(); 2048], &[b.as_str(); 2048]);
        let took = time_budget::ran() - start;
        assert_eq!(found.len(), 1);
        assert!(!look.exact);
        time_budget::expect("2,048 long lines that differ at their ends", took, std::time::Duration::from_millis(500), time_budget::REST);
    }
}

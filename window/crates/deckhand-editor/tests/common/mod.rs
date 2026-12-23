//! A reference core: one document as src/core/doc_service.odin keeps it, on plain strings, with a
//! rebase written another way (byte by byte) so it does not share a mistake with the crate's.
#![allow(dead_code)]

#[cfg(target_os = "macos")]
pub mod desk;

use deckhand_editor::doc_sync::{DocCommand, DocRow};
use deckhand_editor::ops::Op;
use deckhand_wire::doc::{DocOp, DocPatch};
use deckhand_wire::result::CommandResult;

pub const WINDOW: u64 = 2 << 56;

/// Small deterministic numbers (splitmix64).
pub struct Rng(pub u64);

impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    /// 0..n
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
}

pub fn str_apply(s: &str, ops: &[Op]) -> String {
    let mut out = String::new();
    let mut at = 0;
    for o in ops {
        out.push_str(&s[at..o.at]);
        out.push_str(&o.ins);
        at = o.at + o.del;
    }
    out + &s[at..]
}

pub fn str_boundary(s: &str, at: usize) -> bool {
    s.is_char_boundary(at) && !(at > 0 && s.as_bytes().get(at) == Some(&b'\n') && s.as_bytes()[at - 1] == b'\r')
}

/// `a` over `b`, both on a text of `len` bytes: walk its places; at each, both batches' inserts in
/// client order, then the byte there unless `b` deleted it.
pub fn slow_transform(len: usize, a: &[Op], b: &[Op], a_after: bool) -> Vec<Op> {
    let gone = |ops: &[Op], k: usize| ops.iter().any(|o| o.at <= k && k < o.at + o.del);
    let mut out: Vec<(usize, Op)> = Vec::new();
    let mut touch = |ix: usize, at: usize, del: usize, ins: &str| match out.last_mut() {
        Some((last, o)) if *last == ix && o.at + o.del == at => {
            o.del += del;
            o.ins.push_str(ins);
        }
        _ => out.push((ix, Op::new(at, del, ins))),
    };
    let mut at = 0; // in the text after b
    for g in 0..=len {
        let theirs: usize = b.iter().filter(|o| o.at == g).map(|o| o.ins.len()).sum();
        if a_after {
            at += theirs;
        }
        for (ix, o) in a.iter().enumerate().filter(|(_, o)| o.at == g && !o.ins.is_empty()) {
            touch(ix, at, 0, &o.ins);
        }
        if !a_after {
            at += theirs;
        }
        if g < len && !gone(b, g) {
            if let Some(ix) = a.iter().position(|o| o.at <= g && g < o.at + o.del) {
                touch(ix, at, 1, "");
            }
            at += 1;
        }
    }
    out.into_iter().map(|(_, o)| o).collect()
}

/// The document a command is for (None: an open names a file).
pub fn doc_id(cmd: &DocCommand) -> Option<u64> {
    use DocCommand::*;
    match cmd {
        DocOpen { .. } => None,
        DocEdit { doc_id, .. } | DocSave { doc_id, .. } | DocReload { doc_id } | DocKeep { doc_id } => Some(*doc_id),
        DocUndo { doc_id } | DocRedo { doc_id } | DocCompare { doc_id, .. } | DocClose { doc_id, .. } => Some(*doc_id),
    }
}

struct Batch {
    rev: u64,
    origin: u64,
    ops: Vec<Op>,
    len_before: usize,
}

struct Group {
    id: u64,
    origin: u64,
    entries: Vec<(u64, Vec<Op>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Edit,
    Undo,
    Redo,
    Core,
}

pub struct Core {
    pub id: u64,
    pub text: String,
    pub disk: Option<String>,
    base: Option<String>,
    pub rev: u64,
    pub saved_rev: u64,
    saved_is_base: bool,
    pub conflict: bool,
    pub readonly: bool,
    /// Doc_Recovery, as State has it.
    pub recovery: &'static str,
    pub attached: Vec<u64>,
    pub live: bool,
    history: Vec<Batch>,
    pub history_max: usize,
    undo: Vec<Group>,
    redo: Vec<Group>,
    /// The next patch is too large for a frame.
    pub resnap_next: bool,
    /// doc.patch messages for the window.
    pub patches: Vec<DocPatch>,
    pub edits: usize,
    pub refusals: usize,
    /// It saves nothing, and says this.
    pub refuse_save: Option<&'static str>,
}

fn fail(why: &str) -> CommandResult {
    CommandResult::fail(why)
}

fn done(data: serde_json::Value) -> CommandResult {
    CommandResult { data: Some(serde_json::value::to_raw_value(&data).unwrap()), ..CommandResult::ok() }
}

impl Core {
    pub fn new(text: &str) -> Self {
        Self {
            id: 7,
            text: text.into(),
            disk: Some(text.into()),
            base: Some(text.into()),
            rev: 0,
            saved_rev: 0,
            saved_is_base: true,
            conflict: false,
            readonly: false,
            recovery: "eligible",
            attached: Vec::new(),
            live: true,
            history: Vec::new(),
            history_max: 4096,
            undo: Vec::new(),
            redo: Vec::new(),
            resnap_next: false,
            patches: Vec::new(),
            edits: 0,
            refusals: 0,
            refuse_save: None,
        }
    }

    /// Its row in State.docs.
    pub fn row(&self) -> DocRow {
        DocRow {
            id: self.id,
            rev: self.rev,
            saved_rev: self.saved_rev,
            dirty: self.dirty(),
            conflict: self.conflict,
            missing: self.disk.is_none(),
            recovery: self.recovery.into(),
            ..Default::default()
        }
    }

    pub fn dirty(&self) -> bool {
        self.rev != self.saved_rev || !self.saved_is_base
    }

    /// The core restarts: new ids, no history; the text as its journal or its file has it.
    pub fn restart(&mut self, journal: bool) {
        let was = std::mem::replace(self, Core::new(""));
        let dirty = was.dirty() && journal;
        self.text = if dirty { was.text } else { was.disk.clone().unwrap_or_default() };
        (self.disk, self.base) = (was.disk.clone(), was.disk);
        (self.id, self.history_max, self.saved_is_base) = (was.id + 1, was.history_max, !dirty);
    }

    fn from(&self, base: u64) -> Option<usize> {
        match self.history.first() {
            _ if base == self.rev => Some(self.history.len()),
            Some(first) if base < self.rev && base + 1 >= first.rev => Some((base + 1 - first.rev) as usize),
            _ => None,
        }
    }

    fn rebase(&self, origin: u64, from: usize, ops: &[Op]) -> Vec<Op> {
        self.history[from..].iter().fold(ops.to_vec(), |o, h| slow_transform(h.len_before, &o, &h.ops, origin >= h.origin))
    }

    fn shape(ops: &[Op], len: usize) -> bool {
        let mut at = 0;
        ops.iter().all(|o| {
            let ok = o.at >= at && o.at + o.del <= len;
            at = o.at + o.del;
            ok
        })
    }

    fn valid(text: &str, ops: &[Op]) -> bool {
        Self::shape(ops, text.len()) && ops.iter().all(|o| str_boundary(text, o.at) && str_boundary(text, o.at + o.del))
    }

    pub fn edit(&mut self, origin: u64, base: u64, ops: &[Op], group: u64) -> Result<u64, String> {
        assert!(!ops.is_empty() && ops.len() <= 1000 && ops.iter().map(|o| o.ins.len()).sum::<usize>() <= 1 << 20, "a batch over the core's limits");
        assert!(base <= self.rev, "base_rev is ahead of the document");
        self.batch(origin, base, ops, group, Kind::Edit)
    }

    fn batch(&mut self, origin: u64, base: u64, ops: &[Op], group: u64, kind: Kind) -> Result<u64, String> {
        if self.readonly && kind != Kind::Core {
            return Err("read-only: not editable".into());
        }
        let from = self.from(base).ok_or("stale_base")?;
        let at_base = self.history.get(from).map_or(self.text.len(), |h| h.len_before);
        assert!(Self::shape(ops, at_base), "ops that do not fit rev {base}: {ops:?}");
        let ops = self.rebase(origin, from, ops);
        if !Self::valid(&self.text, &ops) {
            self.refusals += 1;
            return Err("op 0: not on a character boundary (UTF-8, or inside \\r\\n)".into());
        }
        let mut shift = 0isize;
        let inv: Vec<Op> = ops
            .iter()
            .map(|o| {
                let at = (o.at as isize + shift) as usize;
                shift += o.ins.len() as isize - o.del as isize;
                Op::new(at, o.ins.len(), &self.text[o.at..o.at + o.del])
            })
            .collect();
        let len_before = self.text.len();
        self.text = str_apply(&self.text, &ops);
        self.rev += 1;
        self.edits += 1;
        self.history.push(Batch { rev: self.rev, origin, ops: ops.clone(), len_before });
        if self.history.len() > self.history_max {
            self.history.remove(0);
        }
        let entry = (self.rev, inv);
        let (stack, id) = match kind {
            Kind::Undo => (&mut self.redo, group),
            Kind::Redo => (&mut self.undo, group),
            Kind::Edit | Kind::Core => {
                self.redo.retain(|g| g.origin != origin);
                (&mut self.undo, group)
            }
        };
        match stack.last_mut() {
            Some(g) if id != 0 && g.id == id && g.origin == origin => g.entries.push(entry),
            _ => stack.push(Group { id, origin, entries: vec![entry] }),
        }
        if !self.attached.is_empty() && !(kind == Kind::Edit && origin == WINDOW) {
            let resnap = std::mem::take(&mut self.resnap_next);
            let wire = if resnap { vec![] } else { ops.iter().map(|o| DocOp { at: o.at as i64, del: o.del as i64, ins: o.ins.clone() }).collect() };
            self.patches.push(DocPatch { doc_id: self.id, rev: self.rev, saved_rev: self.saved_rev, dirty: self.dirty(), origin_serial: origin, resnap, ops: wire });
        }
        Ok(self.rev)
    }

    pub fn undo(&mut self, origin: u64, redo: bool) -> Result<u64, String> {
        if self.readonly {
            return Err("read-only: not editable".into());
        }
        let stack = if redo { &self.redo } else { &self.undo };
        let ix = stack.iter().rposition(|g| g.origin == origin).ok_or(if redo { "nothing to redo" } else { "nothing to undo" })?;
        let mut plan: Vec<(Vec<Op>, usize)> = Vec::new();
        let mut text = self.text.clone();
        for (rev, inv) in stack[ix].entries.iter().rev() {
            let from = self.from(*rev).ok_or("too old to undo (edited too much since)")?;
            let mut ops = self.rebase(origin, from, inv);
            for (p, len) in &plan {
                ops = slow_transform(*len, &ops, p, true);
            }
            if ops.is_empty() {
                continue;
            }
            if !Self::valid(&text, &ops) {
                return Err("cannot undo: not on a character boundary".into());
            }
            let len = text.len();
            text = str_apply(&text, &ops);
            plan.push((ops, len));
        }
        if redo {
            self.redo.remove(ix)
        } else {
            self.undo.remove(ix)
        };
        let id = self.rev | 1 << 63;
        for (ops, _) in plan {
            self.batch(origin, self.rev, &ops, id, if redo { Kind::Redo } else { Kind::Undo })?;
        }
        Ok(self.rev)
    }

    /// How many steps the window can undo.
    pub fn undo_steps(&self) -> usize {
        self.undo.iter().filter(|g| g.origin == WINDOW).count()
    }

    fn take_disk(&mut self) {
        let disk = self.disk.clone().unwrap();
        if disk != self.text {
            let ops = [Op::new(0, self.text.len(), disk.clone())];
            (self.saved_rev, self.saved_is_base) = (self.rev + 1, true);
            self.batch(0, self.rev, &ops, 0, Kind::Core).unwrap();
        }
        (self.saved_rev, self.saved_is_base, self.conflict, self.base) = (self.rev, true, false, Some(disk));
    }

    /// The file changed under the document (doc_poll_disk).
    pub fn write_disk(&mut self, text: &str) {
        self.disk = Some(text.into());
        if self.dirty() { self.conflict = true } else { self.take_disk() }
    }

    /// One of the window's commands.
    pub fn run(&mut self, cmd: &DocCommand) -> CommandResult {
        use DocCommand::*;
        if let DocOpen { tab_id, .. } = cmd {
            if !self.live {
                // it closed clean: opened again from its file, under a new id
                let (history_max, id) = (self.history_max, self.id);
                *self = Core { history_max, id: id + 1, disk: self.disk.clone(), base: self.disk.clone(), ..Core::new(self.disk.as_deref().unwrap_or("")) };
            }
            if !self.attached.contains(tab_id) {
                self.attached.push(*tab_id);
            }
            let mine = self.history.iter().rev().find(|b| b.origin == WINDOW).map_or(0, |b| b.rev);
            let oldest = self.history.first().map_or(self.rev, |b| b.rev - 1);
            return done(serde_json::json!({
                "doc_id": self.id, "rev": self.rev, "saved_rev": self.saved_rev, "eol": if self.text.contains("\r\n") { "\r\n" } else { "\n" },
                "readonly": self.readonly, "dirty": self.dirty(), "link_serial": WINDOW.to_string(), "mine_rev": mine, "history_rev": oldest, "text": self.text,
            }));
        }
        if doc_id(cmd) != Some(self.id) || !self.live {
            return fail("no such document");
        }
        let rev = |r: Result<u64, String>| r.map_or_else(|e| fail(&e), |rev| done(serde_json::json!({ "rev": rev })));
        match cmd {
            DocEdit { base_rev, ops, group, .. } => {
                let ops: Vec<Op> = ops.iter().map(|o| Op::new(o.at as usize, o.del as usize, o.ins.clone())).collect();
                rev(self.edit(WINDOW, *base_rev, &ops, *group))
            }
            DocUndo { .. } => rev(self.undo(WINDOW, false)),
            DocRedo { .. } => rev(self.undo(WINDOW, true)),
            DocSave { rev, overwrite_disk, .. } => {
                if let Some(why) = self.refuse_save {
                    return fail(why);
                }
                if *rev != self.rev {
                    return fail(&format!("rev {rev} is not the document's ({})", self.rev));
                }
                if self.disk.is_none() && overwrite_disk != "missing" {
                    return fail("the file is gone from disk (doc_save with overwrite_disk \"missing\" recreates it)");
                }
                if self.disk.is_some() && self.disk != self.base {
                    self.conflict = true;
                    return fail("conflict: the file changed on disk (doc_compare, then doc_reload, doc_keep or doc_save with overwrite_disk)");
                }
                (self.disk, self.base) = (Some(self.text.clone()), Some(self.text.clone()));
                (self.saved_rev, self.saved_is_base, self.conflict) = (self.rev, true, false);
                done(serde_json::json!({ "saved_rev": self.saved_rev, "disk": "" }))
            }
            DocReload { .. } => {
                if self.disk.is_none() {
                    return fail("Cannot open: no such file");
                }
                self.take_disk();
                done(serde_json::json!({ "rev": self.rev }))
            }
            DocKeep { .. } => {
                if !std::mem::take(&mut self.conflict) {
                    return fail("no conflict");
                }
                (self.base, self.saved_is_base) = (self.disk.clone(), false);
                CommandResult::ok()
            }
            DocCompare { against, .. } => done(serde_json::json!({ "against": against, "text": self.disk.clone().unwrap_or_default() })),
            DocClose { tab_id, discard, .. } => {
                self.attached.retain(|t| *tab_id != 0 && t != tab_id); // doc_detach: no tab is every one
                let closed = self.attached.is_empty() && (!self.dirty() || *discard);
                self.live = !closed;
                done(serde_json::json!({ "closed": closed }))
            }
            DocOpen { .. } => unreachable!(),
        }
    }
}

/// `run`s the cases on four threads: one after another they are what all the other tests end before.
pub fn side_by_side<C: Send, T: Send>(cases: impl IntoIterator<Item = C>, run: impl Fn(C) -> T + Sync) -> Vec<T> {
    let mut hands = [const { Vec::new() }; 4];
    cases.into_iter().enumerate().for_each(|(i, case)| hands[i % 4].push(case));
    let run = &run;
    std::thread::scope(|s| hands.map(|hand| s.spawn(move || hand.into_iter().map(run).collect::<Vec<_>>())).into_iter().flat_map(|hand| hand.join().unwrap()).collect())
}

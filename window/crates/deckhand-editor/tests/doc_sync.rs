//! The document's side in the window against a reference core (common/mod.rs): the same bytes on
//! both sides after any interleaving of typing, other clients' batches, undo, saves, lost links
//! and restarted cores, and nothing typed lost or taken twice.

mod common;

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use common::{Core, Rng, slow_transform, str_apply, str_boundary};
use deckhand_editor::doc_sync::{Counts, DocCommand, DocRow, DocSync, SyncEvent, ViewId};
use deckhand_editor::ops::{self, Op};
use deckhand_wire::doc::DocPatch;
use deckhand_wire::result::CommandResult;
use gpui_kit::component::input::Rope;

// ---- the op algebra, every small case ----

/// Every batch of one or two ops on a text of `n` bytes (doc_service_test.odin's all_batches).
fn all_batches(n: usize, tag: &str) -> Vec<Vec<Op>> {
    let mut singles: Vec<Op> = (0..=n).map(|g| Op::new(g, 0, tag)).collect();
    for s in 0..n {
        for e in s + 1..=n {
            singles.push(Op::new(s, e - s, ""));
            singles.push(Op::new(s, e - s, tag));
        }
    }
    let mut out: Vec<Vec<Op>> = singles.iter().map(|o| vec![o.clone()]).collect();
    for x in &singles {
        for y in &singles {
            if y.at >= x.end() && !(y.at == x.at && x.del == 0 && y.del == 0) {
                out.push(vec![x.clone(), Op::new(y.at, y.del, y.ins.to_lowercase())]);
            }
        }
    }
    out
}

#[test]
fn transform_is_the_merge_by_place_and_converges() {
    let base = "abcd";
    let (a, b) = (all_batches(4, "X"), all_batches(4, "Y"));
    let (mut cases, mut split) = (0, 0);
    for x in &a {
        for y in &b {
            for x_after in [false, true] {
                let (x2, y2) = ops::cross(x, y, x_after);
                assert_eq!(x2, slow_transform(4, x, y, x_after), "{x:?} over {y:?}, after {x_after}");
                assert_eq!(str_apply(&str_apply(base, y), &x2), str_apply(&str_apply(base, x), &y2), "{x:?} and {y:?}, after {x_after}");
                cases += 1;
                split += usize::from(x2.len() > x.len());
            }
        }
    }
    assert!(cases > 40_000 && split > 0, "{cases} {split}");
}

#[test]
fn compose_invert_and_diff_agree_with_applying() {
    let base = "abc";
    let rope = Rope::from_str(base);
    for x in all_batches(3, "XX") {
        let mid = str_apply(base, &x);
        let mut undone = Rope::from_str(&mid);
        ops::apply(&mut undone, &ops::invert(&rope, &x));
        assert_eq!(undone, base, "{x:?} undone");
        for y in all_batches(mid.len().min(4), "Y") {
            let end = str_apply(&mid, &y);
            let one = ops::compose(&x, &y);
            assert!(ops::shape(&one, base.len()), "{x:?} then {y:?}: {one:?}");
            assert_eq!(str_apply(base, &one), end, "{x:?} then {y:?}: {one:?}");
            assert_eq!(str_apply(base, &ops::diff(&rope, &Rope::from_str(&end))), end);
        }
    }
}

const PIECES: [&str; 10] = ["a", "b", "\n", "\r\n", "\r", "é", "😀", "xyz", "", "日本"];

fn random_text(rng: &mut Rng, most: usize) -> String {
    (0..rng.below(most + 1)).map(|_| PIECES[rng.below(PIECES.len())]).collect()
}

/// A batch on `s`: sorted ops on character boundaries. `crlf`: never inside a "\r\n" either.
fn random_ops(rng: &mut Rng, s: &str, crlf: bool, insert_only: Option<&str>) -> Vec<Op> {
    let places: Vec<usize> = (0..=s.len()).filter(|&i| if crlf { str_boundary(s, i) } else { s.is_char_boundary(i) }).collect();
    let n = 1 + rng.below(3);
    let mut ends: Vec<usize> = (0..n * 2).map(|_| places[rng.below(places.len())]).collect();
    ends.sort_unstable();
    let mut out: Vec<Op> = Vec::new();
    for w in ends.chunks(2) {
        let op = match insert_only {
            Some(token) if out.is_empty() => Op::new(w[0], 0, token),
            Some(_) => break,
            None => Op::new(w[0], if rng.chance(50) { (w[1] - w[0]).min(8) } else { 0 }, random_text(rng, 2)),
        };
        if (op.del > 0 || !op.ins.is_empty()) && places.contains(&op.end()) {
            out.push(op);
        }
    }
    out
}

#[test]
fn snap_diff_and_split_keep_the_text_on_random_unicode_and_crlf() {
    let mut rng = Rng(11);
    let mut snapped = 0;
    for _ in 0..20_000 {
        let s = random_text(&mut rng, 8);
        let rope = Rope::from_str(&s);
        let ops = random_ops(&mut rng, &s, false, None);
        let want = str_apply(&s, &ops);
        let snap = ops::snap(&rope, ops.clone());
        assert!(ops::valid(&rope, &snap), "{s:?} {ops:?} {snap:?}");
        assert_eq!(str_apply(&s, &snap), want, "{s:?} {ops:?} {snap:?}");
        snapped += usize::from(snap != ops);
        let diff = ops::diff(&rope, &Rope::from_str(&want));
        assert!(ops::valid(&rope, &diff) && diff.len() <= 1, "{s:?} {want:?} {diff:?}");
        assert_eq!(str_apply(&s, &diff), want);
        // in parts, as a paste or a replace-all larger than one doc_edit goes
        let (mut rest, mut text) = (snap, s.clone());
        while !rest.is_empty() {
            let part;
            (part, rest) = ops::split(rest, 2, 6);
            assert!(part.len() <= 2 && !part.is_empty());
            text = str_apply(&text, &part);
        }
        assert_eq!(text, want, "{s:?} in parts");
    }
    assert!(snapped > 100, "{snapped}");
}

// ---- the simulation ----

enum Down {
    Patch(DocPatch),
    Reply(u64, CommandResult),
}

struct Sim {
    core: Core,
    sync: DocSync,
    views: Vec<(ViewId, String)>,
    up: VecDeque<(u64, DocCommand)>,
    down: VecDeque<Down>,
    now: Instant,
    linked: bool,
    lost_replies: usize,
    lost_patches: usize,
}

const AGENT_LOW: u64 = 5; // orders before the window's inserts
const AGENT_HIGH: u64 = 3 << 56; // after

impl Sim {
    fn new(text: &str, views: usize) -> Self {
        let mut sync = DocSync::new("/p/a.txt", 1);
        let views = (0..views).map(|_| (sync.add_view(), String::new())).collect();
        Self { core: Core::new(text), sync, views, up: VecDeque::new(), down: VecDeque::new(), now: Instant::now(), linked: true, lost_replies: 0, lost_patches: 0 }
    }

    fn poll(&mut self) {
        while let Some(m) = self.sync.poll(self.now) {
            assert!(self.linked);
            // what is sent is what the core decodes
            serde_json::from_str::<serde_json::Value>(&m.1.frame("x")).unwrap();
            self.up.push_back(m);
        }
    }

    fn core_step(&mut self) {
        if let Some((id, cmd)) = self.up.pop_front() {
            let r = self.core.run(&cmd);
            self.flush_patches(); // the core sends a batch before the command's own reply
            self.down.push_back(Down::Reply(id, r));
        }
    }

    fn flush_patches(&mut self) {
        let patches = std::mem::take(&mut self.core.patches);
        if self.linked {
            self.down.extend(patches.into_iter().map(Down::Patch));
        }
    }

    fn window_step(&mut self) {
        match self.down.pop_front() {
            Some(Down::Patch(p)) => {
                let (rev, before) = (self.sync.rev(), self.sync.counts.patches);
                self.sync.on_patch(&p);
                // a stale, repeated or gapped patch changes nothing; the right one moves one on
                assert_eq!(self.sync.rev() - rev, (self.sync.counts.patches - before) as u64);
                let again = (self.sync.rev(), self.sync.text().clone());
                self.sync.on_patch(&p);
                assert_eq!(again, (self.sync.rev(), self.sync.text().clone()), "a patch taken twice");
            }
            Some(Down::Reply(id, r)) => assert!(self.sync.on_reply(id, Some(&r), self.now), "a reply nobody asked for"),
            None => {}
        }
    }

    fn edit(&mut self, view: usize, ops: Vec<Op>) {
        let (id, text) = &mut self.views[view];
        if !ops.is_empty() && self.sync.local_edit(*id, ops.clone(), self.now) {
            *text = str_apply(text, &ops);
        }
    }

    fn take(&mut self, view: usize) {
        let (id, text) = &mut self.views[view];
        for batch in self.sync.take_remote(*id) {
            assert!(batch.ops.iter().all(|o| text.is_char_boundary(o.at) && text.is_char_boundary(o.end())), "a batch that does not fit the view");
            *text = str_apply(text, &batch.ops);
        }
    }

    fn agent(&mut self, serial: u64, ops: Vec<Op>) {
        if !ops.is_empty() {
            let _ = self.core.edit(serial, self.core.rev, &ops, 0);
            self.flush_patches();
        }
    }

    /// A patch that never comes, on a link that stays.
    fn lose_patch(&mut self) {
        if let Some(i) = self.down.iter().position(|d| matches!(d, Down::Patch(_))) {
            self.down.remove(i);
            self.lost_patches += 1;
        }
    }

    fn drop_link(&mut self) {
        self.lost_replies += self.down.iter().filter(|d| matches!(d, Down::Reply(..))).count();
        self.up.clear();
        self.down.clear();
        self.linked = false;
        self.sync.link_lost();
    }

    fn link(&mut self, same_core: bool) {
        self.linked = true;
        self.sync.link_up(same_core);
    }

    fn check(&self) {
        self.sync.check().unwrap();
    }

    /// Everything delivered: one text, byte for byte.
    fn settle(&mut self) {
        if !self.linked {
            self.link(true);
        }
        if self.lost_patches > 0 {
            self.agent(AGENT_LOW, vec![Op::new(0, 0, "!")]); // the next one shows the gap
        }
        for _ in 0..10_000 {
            self.now += Duration::from_secs(6);
            self.poll();
            if self.up.is_empty() && self.down.is_empty() {
                break;
            }
            self.core_step();
            self.window_step();
            self.check();
        }
        for v in 0..self.views.len() {
            self.take(v);
        }
        assert!(self.sync.settled(), "still waiting");
        assert_eq!(self.sync.text().to_string(), self.core.text);
        assert_eq!((self.sync.rev(), self.sync.dirty()), (self.core.rev, self.core.dirty()));
        for (_, text) in &self.views {
            assert_eq!(*text, self.core.text, "a view");
        }
    }
}

fn add(total: &mut Counts, c: Counts) {
    total.sent += c.sent;
    total.acks += c.acks;
    total.patches += c.patches;
    total.snapshots += c.snapshots;
    total.retries += c.retries;
}

#[test]
fn any_interleaving_ends_with_the_cores_bytes() {
    let (mut total, mut stale, mut refusals, mut lost, mut lost_patches, mut conflicts) = (Counts::default(), 0, 0, 0, 0, 0);
    for seed in 0..3000u64 {
        let mut rng = Rng(seed);
        let text = random_text(&mut rng, 6);
        let mut s = Sim::new(&text, 1 + rng.below(2));
        if rng.chance(20) {
            s.core.history_max = 2; // stale bases
        }
        for _ in 0..60 {
            match rng.below(100) {
                0..25 => {
                    let v = rng.below(s.views.len());
                    let ops = random_ops(&mut rng, &s.views[v].1, false, None);
                    s.edit(v, ops);
                }
                25..38 => {
                    let v = rng.below(s.views.len());
                    s.take(v);
                }
                38..48 => {
                    let serial = if rng.chance(50) { AGENT_LOW } else { AGENT_HIGH };
                    let ops = random_ops(&mut rng, &s.core.text.clone(), true, None);
                    s.agent(serial, ops);
                }
                48..50 => {
                    let _ = s.core.undo(AGENT_HIGH, false);
                    s.flush_patches();
                }
                50..65 => s.core_step(),
                65..82 => s.window_step(),
                82..86 => s.sync.undo(),
                86..88 => s.sync.redo(),
                88..90 => s.sync.save(),
                90 => s.sync.reload(),
                91 => s.sync.keep_mine(),
                92 => s.core.resnap_next = true,
                93 => {
                    s.core.write_disk(&random_text(&mut rng, 4));
                    s.flush_patches();
                }
                94 if s.linked => s.lose_patch(),
                95 if s.linked => s.drop_link(),
                94..98 if !s.linked => {
                    let restarted = rng.chance(30);
                    if restarted {
                        s.core.restart(rng.chance(50));
                    }
                    s.link(!restarted);
                }
                _ => s.now += Duration::from_millis(700),
            }
            s.poll();
            s.check();
            conflicts += s.sync.take_events().iter().filter(|e| matches!(e, SyncEvent::Conflict)).count();
        }
        stale += usize::from(s.core.history_max == 2 && s.sync.counts.snapshots > 1);
        s.settle();
        lost_patches += s.lost_patches;
        add(&mut total, s.sync.counts);
        refusals += s.core.refusals;
        lost += s.lost_replies;
    }
    // sometimes: every path ran
    assert!(total.acks > 5000 && total.patches > 5000 && total.snapshots > 3500 && total.retries > 0, "{total:?}");
    assert!(stale > 0 && refusals > 0 && lost > 0 && lost_patches > 0 && conflicts > 0, "{stale} {refusals} {lost} {lost_patches} {conflicts}");
}

/// Exactly once: with inserts only, each one typed (here or by an agent) is in the text once, over
/// links lost at any moment, with replies the window never got.
#[test]
fn every_insert_lands_exactly_once_over_lost_links() {
    let mut lost = 0;
    for seed in 0..1500u64 {
        let mut rng = Rng(seed ^ 0xABCD);
        let mut s = Sim::new("start\r\né", 2);
        let mut tokens = Vec::new();
        for i in 0..50 {
            let token = char::from_u32(0xE000 + i).unwrap().to_string(); // one character: no later insert splits it
            match rng.below(100) {
                0..25 if s.sync.is_open() => {
                    let v = rng.below(2);
                    let ops = random_ops(&mut rng, &s.views[v].1, true, Some(&token));
                    s.edit(v, ops);
                    tokens.push(token);
                }
                25..40 => {
                    let ops = random_ops(&mut rng, &s.core.text.clone(), true, Some(&token));
                    s.agent(if rng.chance(50) { AGENT_LOW } else { AGENT_HIGH }, ops);
                    tokens.push(token);
                }
                40..45 => {
                    let v = rng.below(2);
                    s.take(v);
                }
                45..65 => s.core_step(),
                65..85 => s.window_step(),
                85..90 if s.linked => s.drop_link(),
                90..97 if !s.linked => s.link(true),
                _ => s.sync.save(),
            }
            s.poll();
            s.check();
        }
        s.settle();
        for t in &tokens {
            assert_eq!(s.core.text.matches(t.as_str()).count(), 1, "seed {seed}: {t:?} in {:?}", s.core.text);
        }
        lost += s.lost_replies;
    }
    assert!(lost > 100, "{lost}");
}

// ---- what each command does, one at a time ----

/// A settled document on `text`.
fn opened(text: &str) -> Sim {
    let mut s = Sim::new(text, 1);
    s.settle();
    s
}

fn type_at(s: &mut Sim, at: usize, text: &str) {
    s.edit(0, vec![Op::new(at, 0, text)]);
}

#[test]
fn unsaved_text_outlives_the_window() {
    let mut s = opened("fn main() {}\r\n// é\r\n");
    type_at(&mut s, 11, "\r\n    let x = \"😀\";\r\n");
    s.settle();
    let typed = s.core.text.clone();
    assert!(typed.contains("😀") && s.sync.dirty());
    // the window dies: its side of the document goes, the core's stays. Another one opens the file.
    let core = std::mem::replace(&mut s.core, Core::new(""));
    drop(s);
    let mut s = Sim::new("", 2);
    s.core = core;
    s.settle();
    assert_eq!(s.sync.text().to_string(), typed);
    assert!(s.sync.dirty() && s.core.dirty());
    assert_eq!(s.sync.eol(), "\r\n");
    // and it is still an ordinary document: undone by the same user, typed in, saved
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, "fn main() {}\r\n// é\r\n");
    type_at(&mut s, 0, "// ");
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.sync.dirty()), (Some("// fn main() {}\r\n// é\r\n"), false));
}

#[test]
fn typing_with_no_link_survives_a_core_that_lost_everything() {
    let mut s = opened("one\n");
    type_at(&mut s, 3, " two");
    s.settle();
    s.drop_link();
    type_at(&mut s, 7, " three");
    assert!(s.sync.dirty());
    s.core.restart(false); // no journal: the core has only the file
    s.link(false);
    s.settle();
    assert_eq!(s.core.text, "one two three\n");
    // with nothing unsaved, the new core's text is taken, whatever the window showed
    s.sync.save();
    s.settle();
    s.drop_link();
    s.core.restart(false);
    s.core.write_disk("from another program\n");
    s.link(false);
    s.settle();
    assert_eq!((s.sync.text().to_string().as_str(), s.sync.dirty()), ("from another program\n", false));
}

#[test]
fn an_undo_whose_reply_is_lost_runs_once() {
    let mut s = opened("");
    for (at, word) in [(0, "a\n"), (2, "b\n"), (4, "c\n")] {
        type_at(&mut s, at, word); // three steps
    }
    s.settle();
    s.sync.undo();
    s.poll();
    s.core_step();
    s.drop_link();
    s.settle();
    assert_eq!(s.core.text, "a\nb\n");
}

#[test]
fn typing_is_undone_by_the_burst_and_never_another_clients() {
    let mut s = opened("");
    for (i, c) in ["h", "e", "y"].iter().enumerate() {
        type_at(&mut s, i, c);
        // even sent one by one, within the burst's second
        for _ in 0..3 {
            s.poll();
            s.core_step();
            s.window_step();
        }
    }
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "> ")]);
    s.settle();
    s.take(0);
    assert_eq!(s.core.text, "> hey");
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, "> ");
    s.sync.redo();
    s.settle();
    assert_eq!(s.core.text, "> hey");
    // an undo asked for right after typing takes that typing, and what is typed next stays
    type_at(&mut s, 5, "!");
    s.sync.undo();
    type_at(&mut s, 6, "?");
    s.settle();
    assert_eq!(s.core.text, "> hey?");
}

#[test]
fn saves_conflicts_and_rows() {
    let mut s = opened("a\n");
    type_at(&mut s, 1, "b");
    assert!(s.sync.dirty(), "before the core has it");
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.sync.dirty()), (Some("ab\n"), false));
    assert!(s.sync.take_events().contains(&SyncEvent::Saved));
    // the file changes under unsaved text: the save is refused, the text stays, the user decides
    type_at(&mut s, 2, "c");
    s.settle();
    s.core.write_disk("theirs\n");
    s.sync.save();
    s.settle();
    assert!(s.sync.take_events().contains(&SyncEvent::Conflict));
    assert!(s.sync.conflict() && s.sync.dirty() && s.sync.text() == "abc\n");
    s.sync.compare("disk");
    s.settle();
    assert!(s.sync.take_events().contains(&SyncEvent::Compared { against: "disk".into(), text: "theirs\n".into() }));
    s.sync.keep_mine();
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.sync.dirty(), s.sync.conflict()), (Some("abc\n"), false, false));
    // and the other way: the file's text
    type_at(&mut s, 0, "x");
    s.settle();
    s.core.write_disk("theirs\n");
    s.sync.reload();
    s.settle();
    assert_eq!((s.sync.text().to_string().as_str(), s.sync.dirty()), ("theirs\n", false));
    // a file gone from disk is made again
    s.core.disk = None;
    type_at(&mut s, 0, "y");
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.sync.dirty()), (Some("ytheirs\n"), false));
    // a browser saved: no patch says so, State's row does; one of another revision says nothing
    type_at(&mut s, 0, "z");
    s.settle();
    let row = DocRow { id: s.sync.doc_id(), rev: s.sync.rev(), saved_rev: s.sync.rev(), ..Default::default() };
    s.sync.on_row(&DocRow { rev: row.rev - 1, ..row.clone() });
    assert!(s.sync.dirty());
    s.sync.on_row(&row);
    assert!(!s.sync.dirty());
}

#[test]
fn closing_sends_the_typing_first_and_discards_only_when_told() {
    for discard in [false, true] {
        let mut s = opened("a");
        s.sync.open_tab(2);
        s.settle();
        assert_eq!(s.core.attached, [1, 2]);
        type_at(&mut s, 1, "b");
        s.sync.close_tab(1, true);
        assert!(!s.sync.discarding(), "tab 2 still shows it");
        s.settle();
        assert_eq!((s.core.live, s.core.text.as_str()), (true, "ab"));
        type_at(&mut s, 2, "c");
        s.sync.close_tab(2, discard);
        assert_eq!(s.sync.discarding(), discard);
        while !s.sync.take_events().contains(&SyncEvent::Closed) {
            s.poll();
            s.core_step();
            s.window_step();
        }
        assert_eq!((s.core.live, s.core.text.as_str()), (!discard, "abc"), "unsaved text the user did not give up stays");
    }
}

#[test]
fn a_refused_open_or_edit_says_why_and_does_not_spin() {
    let mut sync = DocSync::new("/p/a.png", 3);
    let now = Instant::now();
    let (id, cmd) = sync.poll(now).unwrap();
    assert_eq!(cmd, DocCommand::DocOpen { path: "/p/a.png".into(), tab_id: 3, attach: true, interactive: true });
    assert!(!sync.on_reply(id + 1, Some(&CommandResult::ok()), now), "another's reply");
    assert!(sync.on_reply(id, Some(&CommandResult::fail("Binary file: not shown")), now));
    assert_eq!(sync.poll(now), None);
    assert_eq!(sync.refused(), Some("Binary file: not shown"));
    sync.close_tab(3, false);
    assert_eq!(sync.poll(now), None);
    assert!(sync.take_events().contains(&SyncEvent::Closed));

    let mut s = opened("a");
    s.core.readonly = true;
    type_at(&mut s, 0, "x");
    for _ in 0..5 {
        s.poll();
        s.core_step();
        s.window_step();
    }
    assert_eq!(s.sync.counts.sent, 1, "sent once, not again and again");
    assert!(s.sync.dirty() && s.sync.text() == "xa", "what was typed is still shown");
    assert!(s.sync.take_events().iter().any(|e| matches!(e, SyncEvent::Failed(why) if why.contains("read-only"))));

    // an open that fails later waits before it is tried again
    let mut s = opened("a");
    s.drop_link();
    s.link(true);
    let (id, _) = s.sync.poll(s.now).unwrap();
    s.sync.on_reply(id, Some(&CommandResult::fail("busy")), s.now);
    assert_eq!(s.sync.poll(s.now), None);
    let at = s.sync.retry_at().unwrap();
    assert!(at > s.now && s.sync.poll(at).is_some());
}

#[test]
fn a_huge_paste_or_replace_all_goes_in_parts_and_is_one_step() {
    let mut s = opened("[]");
    let big = "é\r\n".repeat(300_000); // 1.2 MB: over one batch's 1 MiB
    type_at(&mut s, 1, &big);
    s.settle();
    assert_eq!(s.core.text.len(), big.len() + 2);
    assert!(s.sync.counts.sent >= 3);
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, "[]");

    let text = "é\r\n".repeat(2500);
    let mut s = opened(&text);
    s.edit(0, (0..2500).map(|i| Op::new(i * 4, 2, "ee")).collect()); // over 1000 ops
    s.settle();
    assert_eq!((s.core.text.as_str(), s.sync.counts.sent), ("ee\r\n".repeat(2500).as_str(), 3));
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, text);
}

#[test]
fn commands_as_the_core_reads_them() {
    let edit = DocCommand::DocEdit { doc_id: 5, base_rev: 2, ops: vec![deckhand_wire::doc::DocOp { at: 1, del: 0, ins: "é\n".into() }], group: 9 };
    assert_eq!(edit.frame("e1"), r#"{"v":1,"type":"command","id":"e1","now":true,"command":{"type":"doc_edit","doc_id":5,"base_rev":2,"ops":[{"at":1,"del":0,"ins":"é\n"}],"group":9}}"#);
    let open = DocCommand::DocOpen { path: "/p/a".into(), tab_id: 0, attach: true, interactive: true };
    assert_eq!(open.frame("e2"), r#"{"v":1,"type":"command","id":"e2","now":true,"command":{"type":"doc_open","path":"/p/a","attach":true,"interactive":true}}"#);
    let save = DocCommand::DocSave { doc_id: 5, rev: 3, overwrite_disk: String::new() };
    assert_eq!(save.frame("e3"), r#"{"v":1,"type":"command","id":"e3","now":true,"command":{"type":"doc_save","doc_id":5,"rev":3}}"#);
    // the user chose the reload: the window's own command, which the core does not ask about again
    assert_eq!(DocCommand::DocReload { doc_id: 5 }.frame("e4"), r#"{"v":1,"type":"window.command","id":"e4","now":true,"command":{"doc_reload":{"doc_id":5,"confirm":""}}}"#);
}

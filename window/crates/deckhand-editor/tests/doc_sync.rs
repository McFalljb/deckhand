//! The document's side in the window against a reference core (common/mod.rs): the same bytes on
//! both sides after any interleaving of typing, other clients' batches, undo, saves, lost links
//! and restarted cores, and nothing typed lost or taken twice.

mod common;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash as _, Hasher as _};
use std::time::{Duration, Instant};

use common::{Core, Rng, slow_transform, str_apply, str_boundary};
use deckhand_editor::doc_sync::{Counts, DocCommand, DocRow, DocSync, OpEnd, SyncEvent, ViewId};
use deckhand_editor::ops::{self, Op};
use deckhand_editor::settings::Tidy;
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

#[test]
fn changes_are_each_their_own() {
    let find = |a: &str, b: &str| ops::changes(&Rope::from_str(a), &Rope::from_str(b));
    assert_eq!(find("abc", "XabcY"), [Op::new(0, 0, "X"), Op::new(3, 0, "Y")]);
    assert_eq!(find("one\r\ntwo\r\nthree", "One\r\ntwo\r\nThree"), [Op::new(0, 1, "O"), Op::new(10, 1, "T")]);
    assert_eq!(find("a", "a"), []);
    // characters that share a byte are still whole ones: first, last and middle bytes
    for (was, now) in [("é", "è"), ("é", "©"), ("日", "本"), ("😀", "😁"), ("é", "é\u{301}é")] {
        let ops = find(&format!("<{was}-{was}>"), &format!("<{now}-{now}>"));
        assert!(ops::valid(&Rope::from_str(&format!("<{was}-{was}>")), &ops) && ops.len() == 2, "{was} {now} {ops:?}");
    }
    let mut rng = Rng(12);
    for _ in 0..20_000 {
        let (a, b) = (random_text(&mut rng, 8), random_text(&mut rng, 8));
        let ops = find(&a, &b);
        assert!(ops::valid(&Rope::from_str(&a), &ops), "{a:?} {b:?} {ops:?}");
        assert_eq!(str_apply(&a, &ops), b, "{a:?} {ops:?}");
    }
    // a large text with a change at each end is still two changes
    let large = "a line of some length\n".repeat(20_000);
    assert_eq!(find(&large, &format!("X{large}Y")).len(), 2);
    // a huge one takes too long, and is told as one: right all the same
    let huge = large.repeat(10);
    let to = format!("X{huge}Y");
    let (ops, exact) = ops::changes_within(&Rope::from_str(&huge), &Rope::from_str(&to), 1000);
    assert!(!exact && ops.len() == 1 && str_apply(&huge, &ops) == to);
}

#[test]
fn narrow_leaves_only_what_is_new() {
    let text = Rope::from_str("abcd\r\n");
    assert_eq!(ops::narrow(&text, vec![Op::new(0, 6, "a日本bcd\r\n")]), [Op::new(1, 0, "日本")]);
    assert_eq!(ops::narrow(&text, vec![Op::new(0, 1, "a"), Op::new(1, 2, "bX"), Op::new(3, 0, "d")]), [Op::new(2, 1, "X"), Op::new(3, 0, "d")]);
    let mut rng = Rng(13);
    for _ in 0..5_000 {
        let s = random_text(&mut rng, 8);
        let ops = random_ops(&mut rng, &s, false, None);
        let less = ops::narrow(&Rope::from_str(&s), ops.clone());
        assert!(ops::shape(&less, s.len()));
        assert_eq!(str_apply(&s, &less), str_apply(&s, &ops), "{s:?} {ops:?} {less:?}");
    }
}

// ---- the simulation ----

enum Down {
    Patch(DocPatch),
    Reply(u64, CommandResult),
}

/// How far each search for a difference of two texts gets.
enum Search {
    Whole,
    GivesUp,
    /// After so many steps.
    After(usize),
    /// It gives up anywhere.
    AtRandom(Rng),
}

/// `run`s each seed with every way its searches can go, and hears how many of them gave up. After a run in
/// which none did, one with more steps for them would be the same again, step by step.
fn each_search(seeds: std::ops::Range<u64>, mut run: impl FnMut(u64, Search) -> usize) {
    for seed in seeds {
        for search in [Search::GivesUp, Search::AtRandom(Rng(!seed)), Search::Whole] {
            if run(seed, search) == 0 {
                break;
            }
        }
    }
}

impl Search {
    fn steps(&mut self) -> usize {
        match self {
            Self::Whole => ops::DIFF_STEPS,
            Self::GivesUp => 0,
            Self::After(steps) => *steps,
            Self::AtRandom(rng) => rng.below(200),
        }
    }
}

struct Sim {
    core: Core,
    search: Search,
    sync: DocSync,
    views: Vec<(ViewId, String)>,
    up: VecDeque<(u64, DocCommand)>,
    down: VecDeque<Down>,
    now: Instant,
    linked: bool,
    lost_replies: usize,
    lost_patches: usize,
    held: usize,
    /// The core says what its document is once it is open.
    tells: bool,
    /// Only words are typed: a batch of the window's with none in it is what a save tidies.
    words: bool,
    tidied: Tidied,
}

/// What became of the saves' own batches, by the core's real answers.
#[derive(Default)]
struct Tidied {
    all: usize,
    moved: usize,
    back: usize,
    refused: usize,
    /// The core has one that it moved over another's edit, and the user was not told: that is never written.
    wrong: bool,
}

const AGENT_LOW: u64 = 5; // orders before the window's inserts
const AGENT_HIGH: u64 = 3 << 56; // after

impl Sim {
    fn new(text: &str, views: usize) -> Self {
        let mut sync = DocSync::new("/p/a.txt", 1);
        let views = (0..views).map(|_| (sync.add_view(), String::new())).collect();
        Self {
            core: Core::new(text),
            search: Search::Whole,
            sync,
            views,
            up: VecDeque::new(),
            down: VecDeque::new(),
            now: Instant::now(),
            linked: true,
            lost_replies: 0,
            lost_patches: 0,
            held: 0,
            tells: true,
            words: false,
            tidied: Tidied::default(),
        }
    }

    fn poll(&mut self) {
        self.sync.diff_steps = self.search.steps();
        while let Some(m) = self.sync.poll(self.now) {
            assert!(self.linked);
            // what is sent is what the core decodes
            serde_json::from_str::<serde_json::Value>(&m.1.frame("x")).unwrap();
            self.up.push_back(m);
        }
    }

    fn core_step(&mut self) {
        if let Some((id, cmd)) = self.up.pop_front() {
            let was = self.core.rev;
            let r = self.core.run(&cmd);
            match (&cmd, &mut self.tidied) {
                (DocCommand::DocEdit { ops, base_rev, .. }, t) if self.words && r.ok && ops.iter().all(|o| o.ins.trim().is_empty()) => {
                    let moved = *base_rev != was;
                    (t.all, t.moved, t.wrong) = (t.all + 1, t.moved + usize::from(moved), t.wrong || moved);
                }
                (DocCommand::DocUndo { .. }, t) if r.ok => (t.back, t.wrong) = (t.back + 1, false),
                (DocCommand::DocUndo { .. }, t) => t.refused += 1,
                (DocCommand::DocSave { .. }, t) if r.ok => assert!(!t.wrong, "{:?} is written", self.core.text),
                _ => {}
            }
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
        self.sync.diff_steps = self.search.steps();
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
            Some(Down::Reply(id, r)) => {
                assert!(self.sync.on_reply(id, Some(&r), self.now), "a reply nobody asked for");
                if self.tells && self.sync.is_open() && self.sync.secret().is_none() {
                    self.sync.on_row(&self.core.row());
                }
            }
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
        // one number is of one text, whatever was done between
        thread_local!(static TEXTS: RefCell<HashMap<u64, u64>> = RefCell::default());
        let mut hash = DefaultHasher::new();
        self.sync.text().to_string().hash(&mut hash);
        let hash = hash.finish();
        assert_eq!(TEXTS.with_borrow_mut(|texts| *texts.entry(self.sync.text_id()).or_insert(hash)), hash, "another text has its number");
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
                if self.sync.settled() || !self.sync.conflict() {
                    break;
                }
                self.sync.keep_mine(); // held until the user decides
                self.held += 1;
                continue;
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

fn ends(events: &[SyncEvent]) -> Vec<(u64, OpEnd)> {
    events.iter().filter_map(|e| if let SyncEvent::OpOver { op, end } = e { Some((*op, end.clone())) } else { None }).collect()
}

#[test]
fn any_interleaving_ends_with_the_cores_bytes() {
    let mut ended = [0; 3];
    let (mut total, mut stale, mut refusals, mut lost, mut lost_patches, mut conflicts, mut held) = (Counts::default(), 0, 0, 0, 0, 0, 0);
    each_search(0..3000, |seed, search| {
        let mut rng = Rng(seed);
        let text = random_text(&mut rng, 6);
        let mut s = Sim { search, ..Sim::new(&text, 1 + rng.below(2)) };
        if rng.chance(20) {
            s.core.history_max = 2; // stale bases
        }
        let (mut asked, mut over) = (HashSet::new(), Vec::new());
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
                88..90 => asked.extend(s.sync.save_op(Some(Tidy { trim: rng.chance(50), newline: rng.chance(50) }))),
                90 => asked.extend([s.sync.reload_op()]),
                91 => asked.extend(s.sync.keep_op()),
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
            let events = s.sync.take_events();
            conflicts += events.iter().filter(|e| matches!(e, SyncEvent::Conflict)).count();
            over.extend(ends(&events));
        }
        stale += usize::from(s.core.history_max == 2 && s.sync.counts.snapshots > 1);
        s.settle();
        // each save, reload and keep ends once: whoever waits for one hears of that one
        over.extend(ends(&s.sync.take_events()));
        assert_eq!(over.len(), over.iter().map(|(op, _)| op).collect::<HashSet<_>>().len(), "seed {seed}: one ended twice");
        assert!(asked.iter().all(|op| over.iter().any(|(ended, _)| ended == op)), "seed {seed}: one never ended");
        for (_, end) in over {
            ended[match end {
                OpEnd::Done(_) => 0,
                OpEnd::Conflict => 1,
                OpEnd::Failed(_) => 2,
            }] += 1;
        }
        lost_patches += s.lost_patches;
        held += s.held;
        add(&mut total, s.sync.counts);
        refusals += s.core.refusals;
        lost += s.lost_replies;
        s.sync.gave_up_searches.get()
    });
    // sometimes: every path ran
    assert!(ended.iter().all(|n| *n > 0), "{ended:?}");
    assert!(total.acks > 5000 && total.patches > 5000 && total.snapshots > 3500 && total.retries > 0, "{total:?}");
    assert!(stale > 0 && refusals > 0 && lost > 0 && lost_patches > 0 && conflicts > 0 && held > 0, "{stale} {refusals} {lost} {lost_patches} {conflicts} {held}");
}

/// Exactly once: with inserts only, each one typed (here or by an agent) is in the text once, over
/// links lost at any moment, with replies the window never got. However little is found of what a
/// snapshot changed: nobody is asked, as nothing can be lost.
#[test]
fn every_insert_lands_exactly_once_over_lost_links() {
    let mut lost = 0;
    each_search(0..1500, |seed, search| {
        let mut rng = Rng(seed ^ 0xABCD);
        let mut s = Sim { search, ..Sim::new("start\r\né", 2) };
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
        assert_eq!(s.held, 0, "seed {seed}");
        lost += s.lost_replies;
        s.sync.gave_up_searches.get()
    });
    assert!(lost > 300, "{lost}");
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

/// What the user's save does first here: all there is.
const TIDY: Tidy = Tidy { trim: true, newline: true };

/// [`TIDY`] done to a text of a file whose lines end with `eol`, written another way.
fn tidy_text(text: &str, eol: &str) -> String {
    let lines: Vec<String> =
        text.split('\n').map(|line| line.strip_suffix('\r').map_or_else(|| line.trim_end_matches([' ', '\t']).to_owned(), |line| format!("{}\r", line.trim_end_matches([' ', '\t'])))).collect();
    let text = lines.join("\n");
    if text.is_empty() || text.ends_with('\n') { text } else { text + eol }
}

/// Whether the save's own batch is on its way to the core.
fn tidy_is_out(s: &mut Sim) -> bool {
    s.poll();
    matches!(s.up.front(), Some((_, DocCommand::DocEdit { ops, .. })) if ops.iter().all(|o| o.ins.is_empty() || o.ins == "\n"))
}

#[test]
fn a_save_takes_no_space_that_somebody_put_a_word_behind() {
    // another client's word comes before the save's own batch, or after it
    for (serial, late) in [(AGENT_LOW, false), (AGENT_HIGH, false), (AGENT_HIGH, true)] {
        let mut s = opened("hello  \nother\n");
        type_at(&mut s, 8, "an");
        s.sync.save_op(Some(TIDY));
        while !tidy_is_out(&mut s) {
            s.core_step();
            s.window_step();
        }
        let agents = |s: &mut Sim, at| s.agent(serial, vec![Op::new(at, 0, "world")]);
        if late {
            s.core_step();
            agents(&mut s, 5); // it has seen the text without them
        } else {
            agents(&mut s, 7);
        }
        s.settle();
        let want = if late { "helloworld\nanother\n" } else { "hello  world\nanother\n" };
        assert_eq!((s.core.disk.as_deref(), s.core.text.as_str(), s.sync.dirty()), (Some(want), want, false));
    }
    // what the user types or takes away meanwhile
    for (op, text) in [(Op::new(5, 0, "x"), "foo  x"), (Op::new(4, 1, ""), "foo ")] {
        let mut s = opened("foo  ");
        s.sync.save_op(Some(TIDY));
        assert!(tidy_is_out(&mut s));
        s.edit(0, vec![op]);
        s.settle();
        assert_eq!((s.core.disk.as_deref(), s.core.text.as_str()), (Some("foo  "), text));
    }
    // and what was typed since, when the save's turn comes
    let mut s = opened("foo  ");
    type_at(&mut s, 0, "a");
    s.sync.save_op(Some(TIDY));
    type_at(&mut s, 6, "x");
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.core.text.as_str()), (Some("afoo  "), "afoo  x"));
}

/// Words go in anywhere, often behind spaces, while saves tidy, links are lost and answers too: no file is ever
/// written while the core has a tidying that it moved over another's edit, and no word is lost.
#[test]
fn a_save_never_writes_what_was_tidied_on_another_text() {
    let (mut total, mut lost, mut told) = (Tidied::default(), 0, 0);
    each_search(0..3000, |seed, search| {
        let mut rng = Rng(seed ^ 0x71D7);
        let mut s = Sim { search, ..Sim::new("one  \ntwo \n  \nthree", 1) };
        s.words = true;
        // what is older cannot be taken back (and over a lost link the core could not say what it has of the window's)
        let short = seed % 5 == 0;
        if short {
            s.core.history_max = 2;
        }
        let mut words = Vec::new();
        for i in 0..60 {
            let word = char::from_u32(0xE000 + i).unwrap().to_string();
            match rng.below(100) {
                0..15 if s.sync.is_open() => {
                    let ops = random_ops(&mut rng, &s.views[0].1, true, Some(&word));
                    s.edit(0, ops);
                    words.push(word);
                }
                15..30 => {
                    let ops = random_ops(&mut rng, &s.core.text.clone(), true, Some(&word));
                    s.agent(if rng.chance(50) { AGENT_LOW } else { AGENT_HIGH }, ops);
                    words.push(word);
                }
                30..35 => s.agent(AGENT_LOW, vec![Op::new(0, 0, " \n")]),
                35..45 => drop(s.sync.save_op(Some(TIDY))),
                45..50 => s.take(0),
                50..72 => s.core_step(),
                72..94 => s.window_step(),
                94..96 if s.linked && !short => s.drop_link(),
                _ if !s.linked => s.link(true),
                _ => {}
            }
            s.poll();
            s.check();
            // the user hears that it was not saved, sees the text, and may save that
            if s.tidied.wrong && ends(&s.sync.take_events()).iter().any(|(_, end)| matches!(end, OpEnd::Failed(_))) {
                (s.tidied.wrong, told) = (false, told + 1);
            }
        }
        lost += s.lost_replies;
        s.settle();
        for word in &words {
            assert_eq!(s.core.text.matches(word.as_str()).count(), 1, "seed {seed}: {:?}", s.core.text);
        }
        let t = s.tidied;
        total = Tidied { all: total.all + t.all, moved: total.moved + t.moved, back: total.back + t.back, refused: total.refused + t.refused, wrong: false };
        s.sync.gave_up_searches.get()
    });
    let Tidied { all, moved, back, refused, .. } = total;
    assert!(all > 1000 && moved > 100 && back > 100 && refused > 5 && told > 20 && lost > 100, "{all} {moved} {back} {refused} {told} {lost}");
}

/// The core may have the save's own batch where another's word is behind the spaces by now, and it is not known
/// or not to be mended: nothing is written, that is said once, and the user saves what they see, or not.
#[test]
fn a_save_that_is_not_sure_of_the_text_writes_nothing() {
    for (lost, history) in [("the batch's answer", 4096), ("the undo's answer", 4096), ("no answer: it is refused", 1)] {
        let mut s = opened("hello  \nother\n");
        s.core.history_max = history;
        let asked: Vec<u64> = (0..2).filter_map(|_| s.sync.save_op(Some(TIDY))).collect();
        assert!(tidy_is_out(&mut s));
        s.agent(AGENT_HIGH, vec![Op::new(7, 0, "world")]);
        s.window_step();
        s.core_step();
        if lost != "the batch's answer" {
            s.window_step();
            s.poll();
            assert!(matches!(s.up.front(), Some((_, DocCommand::DocUndo { .. }))), "{lost}");
            (0..2).for_each(|_| s.agent(AGENT_HIGH, vec![Op::new(0, 0, "A")]));
            s.core_step();
        }
        if history > 1 {
            s.drop_link();
            type_at(&mut s, 0, "b"); // (not of the text as it is: nobody here has seen that)
        }
        s.settle();
        assert_eq!((s.core.disk.as_deref(), s.sync.dirty(), s.sync.may_autosave()), (Some("hello  \nother\n"), true, false), "{lost}");
        let events = s.sync.take_events();
        assert_eq!(events.iter().filter(|e| matches!(e, SyncEvent::Failed(_))).count(), 1, "{lost}: {events:?}");
        assert!(ends(&events).iter().map(|(op, end)| (*op, matches!(end, OpEnd::Failed(_)))).eq(asked.iter().map(|op| (*op, true))), "{lost}: {events:?}");
        // a replace across files is not the user's look at it
        let view = s.sync.add_view();
        assert!(s.sync.replace_edit(view, vec![Op::new(0, 0, "r")], s.now));
        s.sync.remove_view(view);
        s.settle();
        assert_eq!((s.core.disk.as_deref(), s.sync.may_autosave()), (Some("hello  \nother\n"), false), "{lost}");
        // what is typed now is typed in the text as it is, and the next save is as any
        type_at(&mut s, 0, "c");
        assert!(s.sync.may_autosave(), "{lost}");
        s.sync.save_op(Some(TIDY));
        s.settle();
        assert_eq!((s.core.disk.as_ref(), s.sync.dirty()), (Some(&s.core.text), false), "{lost}");
    }
}

/// What the user's save changes is always a step of its own: one undo after it gives the text back as it was.
///
/// Going on to the end gives the text the file had, but only when the save took nothing that was typed or
/// pasted since. That is a fault of the core's: `doc_undo_apply` (src/core/doc_service.odin) moves the undo of
/// the older step over the deletion and then over the undo of that, and takes the text it brought back for
/// somebody's new one. (Type "abc", delete "c", undo twice: "c" stays, with no save at all.) Once it is mended
/// the second check holds for every text.
#[test]
fn one_undo_after_a_save_is_the_text_before_it() {
    const PIECES: [&str; 9] = ["a", " ", "  ", "\t", "\n", " \n", "é", "日本", "b\n"];
    let (mut tidied, mut to_the_end) = (0, 0);
    for seed in 0..4000u64 {
        let mut rng = Rng(seed ^ 0xDEED);
        let crlf = rng.chance(25);
        let mut random = |most: usize| {
            let text: String = (0..rng.below(most + 1)).map(|_| PIECES[rng.below(PIECES.len())]).collect();
            if crlf { text.replace('\n', "\r\n") } else { text }
        };
        let first = random(8);
        let mut s = opened(&first);
        // in its place in the text: a paste, and typing one by one, sent as it goes
        let pieces: Vec<String> = [random(5)].into_iter().chain(random(3).split_inclusive(|_| true).map(Into::into)).filter(|piece| !piece.is_empty()).collect();
        let mut rng = Rng(seed);
        let places: Vec<usize> = (0..=first.len()).filter(|at| str_boundary(&first, *at)).collect();
        let mut at = places[rng.below(places.len())];
        let mut own = vec![false; first.len()]; // the bytes that are the user's
        for piece in pieces {
            if !str_boundary(&s.core.text, at) || piece == "\r" {
                break;
            }
            type_at(&mut s, at, &piece);
            own.splice(at..at, vec![true; piece.len()]);
            at += piece.len();
            if rng.chance(50) {
                s.settle();
            }
            if rng.chance(30) {
                s.now += Duration::from_secs(2); // the next is another step
            }
        }
        s.sync.save_op(Some(TIDY));
        let before = s.sync.text().to_string();
        assert_eq!(before.len(), own.len());
        s.settle();
        assert_eq!(s.core.disk.as_deref(), Some(tidy_text(&before, s.sync.eol()).as_str()), "{before:?}");
        assert_eq!((s.sync.dirty(), &s.core.text), (false, s.core.disk.as_ref().unwrap()));
        if s.core.text == before {
            continue;
        }
        tidied += 1;
        s.sync.undo();
        s.settle();
        assert_eq!(s.core.text, before, "seed {seed}");
        s.sync.redo();
        s.settle();
        assert_eq!(Some(&s.core.text), s.core.disk.as_ref(), "seed {seed}: and again");
        // of what the user put there only spaces at a line's end can have gone
        let spaces = |i: usize| before[i..].trim_start_matches([' ', '\t']);
        let took_own = own.iter().enumerate().any(|(i, own)| *own && matches!(before.as_bytes()[i], b' ' | b'\t') && (spaces(i).is_empty() || spaces(i).starts_with(['\r', '\n'])));
        if !took_own {
            to_the_end += 1;
            while !matches!(s.core.undo_steps(), 0) {
                s.sync.undo();
                s.settle();
            }
            assert_eq!(s.core.text, first, "seed {seed}");
        }
    }
    assert!(tidied > 1000 && to_the_end > 200, "{tidied} {to_the_end}");
}

#[test]
fn a_text_that_cannot_be_tidied_in_one_step_is_saved_as_it_is_and_that_is_said_once() {
    let text = "a \n".repeat(ops_max() + 1);
    let mut s = opened(&text);
    for _ in 0..2 {
        type_at(&mut s, 0, "x");
        s.sync.save_op(Some(TIDY));
        s.settle();
    }
    assert_eq!(s.core.disk, Some(format!("xx{text}")));
    assert_eq!(s.sync.take_events().iter().filter(|e| matches!(e, SyncEvent::Untidied)).count(), 1);
}

fn ops_max() -> usize {
    deckhand_editor::doc_sync::BATCH_OPS_MAX
}

/// Whoever asks for the save: only the core's word that the file holds no secret lets it be tidied.
#[test]
fn nothing_is_tidied_before_the_core_said_whether_the_file_is_sensitive() {
    for (word, tidied) in [(None, false), (Some("sensitive"), false), (Some("eligible"), true)] {
        let mut s = Sim::new("a \n", 1);
        s.sync.save_op(Some(TIDY)); // (before the core has said anything)
        s.core.recovery = word.unwrap_or_default();
        s.tells = word.is_some();
        s.settle();
        assert_eq!(s.core.text, if tidied { "a\n" } else { "a \n" }, "{word:?}");
        assert_eq!((s.core.disk.as_ref(), s.sync.dirty()), (Some(&s.core.text), false), "{word:?}");
    }
}

#[test]
fn a_save_waits_until_it_is_told_what_to_tidy() {
    let mut s = opened("a \n");
    type_at(&mut s, 0, "x");
    let op = s.sync.save_op(None).unwrap();
    for _ in 0..5 {
        s.poll();
        s.core_step();
        s.window_step();
    }
    assert_eq!((s.core.text.as_str(), s.core.disk.as_deref(), s.sync.waits_for_tidy()), ("xa \n", Some("a \n"), true));
    s.sync.tidy_saves(TIDY);
    s.settle();
    assert_eq!(s.core.disk.as_deref(), Some("xa\n"));
    assert_eq!(ends(&s.sync.take_events()), [(op, OpEnd::Done(s.core.rev))]);
}

#[test]
fn only_an_undo_that_did_something_is_the_users_change() {
    let mut s = opened("a\n");
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "theirs ")]);
    s.settle();
    let was = s.sync.changes();
    s.sync.undo(); // there is nothing of the user's to undo
    s.sync.redo();
    s.settle();
    assert_eq!((s.sync.changes(), s.sync.dirty()), (was, true));
    type_at(&mut s, 7, "x");
    s.sync.undo();
    s.settle();
    assert_eq!((s.sync.changes(), s.core.text.as_str()), (was + 2, "theirs a\n"));
}

/// A save nobody asked for is of the text it was asked for, or is not done; whoever asks decides again.
#[test]
fn an_autosave_goes_at_once_or_not_at_all() {
    let auto = |act: &dyn Fn(&mut Sim)| {
        let mut s = opened("a\n");
        type_at(&mut s, 0, "x");
        s.poll();
        assert_eq!(s.sync.autosave(), None, "the edit is not answered");
        s.settle();
        assert!(s.sync.autosave().is_some());
        s.poll();
        assert_eq!((s.up.len(), s.sync.autosave()), (1, None), "one at a time");
        act(&mut s);
        s.settle();
        s.core.disk.clone().unwrap()
    };
    assert_eq!(auto(&|_| {}), "xa\n");
    assert_eq!(auto(&|s| s.agent(AGENT_HIGH, vec![Op::new(0, 0, "y")])), "a\n", "another revision");
    assert_eq!(auto(&|s| s.drop_link()), "a\n");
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

// ---- a snapshot over what is not sent ----

#[test]
fn a_snapshot_with_changes_at_both_ends_keeps_a_pending_deletion() {
    let mut s = opened("abc");
    s.drop_link();
    s.edit(0, vec![Op::new(1, 1, "")]);
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "X"), Op::new(3, 0, "Y")]);
    s.settle();
    assert_eq!(s.core.text, "XacY");

    // the same when a patch was too large to send
    let mut s = opened("abc");
    s.edit(0, vec![Op::new(1, 1, "")]);
    s.core.resnap_next = true;
    s.agent(AGENT_LOW, vec![Op::new(0, 0, "X"), Op::new(3, 0, "Y")]);
    s.settle();
    assert_eq!(s.core.text, "XacY");
}

#[test]
fn a_snapshot_keeps_a_pending_deletion_in_a_long_line() {
    let (a, c) = ("a".repeat(5000), "c".repeat(5000));
    let mut s = opened(&format!("{a}b{c}"));
    s.drop_link();
    s.edit(0, vec![Op::new(5000, 1, "")]);
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "X"), Op::new(10_001, 0, "Y")]);
    s.settle();
    assert!(s.core.text == format!("X{a}{c}Y"), "{} bytes, b {:?}", s.core.text.len(), s.core.text.find('b'));
}

/// Far too much around the line to find it byte by byte.
#[test]
fn a_snapshot_keeps_a_pending_deletion_in_a_line_that_became_huge() {
    let words = |tag: &str| (0..200 << 10).step_by(8).map(|i| format!("{tag}{i:06} ")).collect::<String>();
    // (the line, what is deleted here, what the other client has made of it, and both)
    let (x, (front, back)) = ("x".repeat(200 << 10), (words("f"), words("b")));
    let cases = [
        ("abc".to_string(), 1, format!("{x}abc{x}"), format!("{x}ac{x}")),
        ("abc".to_string(), 1, format!("{front}abc{back}"), format!("{front}ac{back}")),
        // a line among others, that starts and ends as what is put around it does
        ("one\r\nxabcx\r\ntwo".to_string(), 7, format!("one\r\n{x}xabcx{x}\r\ntwo"), format!("one\r\n{x}xacx{x}\r\ntwo")),
        // the other client changed the line as well
        ("the quick brown fox jumps".to_string(), 5, format!("{front}the quick red fox jumps{back}"), format!("{front}the qick red fox jumps{back}")),
    ];
    for (line, at, theirs, want) in cases {
        let mut s = opened(&line);
        s.search = Search::After(100_000);
        s.drop_link();
        s.edit(0, vec![Op::new(at, 1, "")]);
        s.agent(AGENT_HIGH, vec![Op::new(0, line.len(), theirs)]);
        s.link(true);
        s.poll();
        s.core_step();
        s.window_step();
        s.check();
        s.settle();
        assert!(s.core.text == want && s.held == 0, "{line:?}: {} bytes for {}, held {}", s.core.text.len(), want.len(), s.held);
    }
}

/// When it cannot be told whether what was taken out here is there still, it does not come back: the user
/// decides.
#[test]
fn a_snapshot_too_different_to_merge_leaves_unsent_text_to_the_user() {
    let mut rng = Rng(14);
    let mut noise = || (0..200_000).map(|_| ["a", "b", "c", "d"][rng.below(4)]).collect::<String>();
    let (ours, theirs) = (noise(), noise());
    let (from, to) = (Rope::from_str(&ours), Rope::from_str(&theirs));
    let (ops, exact) = ops::changes_within(&from, &to, ops::DIFF_STEPS);
    assert!(!exact && str_apply(&ours, &ops) == theirs);
    // (one that gives up after so many steps does after fewer: the longest once is enough)
    for (typed, steps) in [(false, ops::DIFF_STEPS / 10), (true, ops::DIFF_STEPS)] {
        let mut s = opened(&ours);
        s.search = Search::After(steps);
        s.sync.take_events();
        s.drop_link();
        let mine = format!("{}{}", &ours[..100_000], &ours[100_001..]);
        if typed {
            s.edit(0, vec![Op::new(100_000, 1, "")]);
        }
        s.agent(AGENT_HIGH, vec![Op::new(0, ours.len(), theirs.clone())]);
        s.link(true);
        s.steps();
        assert!(s.sync.gave_up_searches.get() > 0);
        // with nothing unsent there is nothing to ask
        assert_eq!((s.sync.conflict(), s.sync.take_events().contains(&SyncEvent::Conflict)), (typed, typed));
        assert!(s.sync.text() == if typed { mine.as_str() } else { theirs.as_str() });
        assert!(s.core.text == theirs && s.sync.text() == s.views[0].1.as_str());
        if typed {
            s.sync.keep_mine();
            s.settle();
            assert!(s.core.text == mine && s.held == 0);
        }
    }
}

/// With every character in the text once: what either side deletes is gone, whatever is inserted
/// is there, and in the other side's order.
#[test]
fn a_snapshot_merges_with_pending_deletions_as_patches_do() {
    let base = "abcdefghijklmnop";
    let (mut both, mut asked, mut coarse) = (0, 0, 0);
    each_search(0..2000, |seed, search| {
        let mut rng = Rng(seed);
        let mut batch = |tags: &[&str]| {
            let mut at = 0;
            let mut ops = Vec::new();
            for tag in tags {
                at += rng.below(5);
                let del = rng.below(4).min(base.len().saturating_sub(at));
                if at <= base.len() && (del > 0 || !tag.is_empty()) {
                    ops.push(Op::new(at, del, *tag));
                }
                at += del + 1;
            }
            ops
        };
        let (mine, theirs) = (batch(&["", "", ""]), batch(&["X", "", "YZ", "W"]));
        let gone: Vec<char> = mine.iter().flat_map(|o| base[o.at..o.end()].chars()).collect();
        let want: String = str_apply(base, &theirs).chars().filter(|c| !gone.contains(c)).collect();
        let ours = str_apply(base, &mine);
        let mut s = opened(base);
        s.search = search;
        s.drop_link();
        s.edit(0, mine);
        s.agent(AGENT_HIGH, theirs);
        s.settle();
        if s.held > 0 {
            // not told where each change is: the user was asked, and kept the text here
            assert!(s.core.text == ours && !matches!(s.search, Search::Whole), "seed {seed}");
            asked += 1;
            return s.sync.gave_up_searches.get();
        }
        assert_eq!(s.core.text, want, "seed {seed}");
        coarse += usize::from(!matches!(s.search, Search::Whole));
        both += usize::from(!gone.is_empty() && want.contains(['X', 'Y', 'W']));
        s.sync.gave_up_searches.get()
    });
    assert!(both > 1000 && asked > 1000 && coarse > 500, "{both} {asked} {coarse}");
}

// ---- a core that restarted, and a file that changed meanwhile ----

/// Unsaved "mine", a save asked for with no core, and a file another program wrote before the new
/// core opened it.
fn moved_on() -> Sim {
    let mut s = opened("base\n");
    type_at(&mut s, 0, "mine ");
    s.settle();
    s.drop_link();
    s.sync.save();
    s.core.restart(false);
    s.core.write_disk("theirs\n");
    s.sync.take_events();
    s.link(false);
    s.steps();
    s
}

impl Sim {
    /// All there is to send and to take, with no decision made for the user.
    fn steps(&mut self) {
        for _ in 0..100 {
            self.now += Duration::from_secs(6);
            self.poll();
            self.core_step();
            self.window_step();
            self.check();
        }
        for v in 0..self.views.len() {
            self.take(v);
        }
    }
}

#[test]
fn a_restarted_core_never_saves_over_a_file_that_changed() {
    let mut s = moved_on();
    let as_it_was = |s: &mut Sim| {
        assert_eq!((s.core.disk.as_deref(), s.core.text.as_str()), (Some("theirs\n"), "theirs\n"));
        assert_eq!(s.sync.text(), "mine base\n", "the unsaved text stays");
        assert!(s.sync.conflict() && s.sync.dirty());
        assert!(s.sync.take_events().contains(&SyncEvent::Conflict));
    };
    as_it_was(&mut s);
    // asked again, or over another lost link: still the user's to decide
    s.sync.save();
    s.steps();
    as_it_was(&mut s);
    s.drop_link();
    s.core.restart(false);
    s.link(false);
    s.steps();
    s.sync.save();
    as_it_was(&mut s);
    s.sync.compare("disk");
    s.steps();
    assert!(s.sync.take_events().contains(&SyncEvent::Compared { against: "disk".into(), text: "theirs\n".into() }));
    // mine
    s.sync.keep_mine();
    assert!(!s.sync.conflict());
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.sync.dirty(), s.held), (Some("mine base\n"), false, 0));
}

#[test]
fn a_file_that_changed_is_reloaded_or_the_text_kept_by_a_close() {
    let mut s = moved_on();
    s.sync.reload();
    s.settle();
    assert_eq!((s.sync.text().to_string().as_str(), s.sync.dirty(), s.sync.conflict(), s.held), ("theirs\n", false, false, 0));
    assert_eq!(s.views[0].1, "theirs\n");
    // closed undecided: the core keeps the text, unsaved, and the file is as it is
    let mut s = moved_on();
    s.sync.close_tab(1, false);
    s.steps();
    assert_eq!((s.core.text.as_str(), s.core.disk.as_deref(), s.core.live), ("mine base\n", Some("theirs\n"), true));
    assert!(s.sync.take_events().contains(&SyncEvent::Closed));
    // closed with no link, and kept before the close could go: the text goes first
    let mut s = moved_on();
    s.drop_link();
    s.sync.close_tab(1, false);
    s.sync.keep_mine();
    s.link(true);
    s.steps();
    assert_eq!((s.core.text.as_str(), s.core.live), ("mine base\n", true));
    // given up: gone
    let mut s = moved_on();
    s.sync.close_tab(1, true);
    s.steps();
    assert_eq!((s.core.text.as_str(), s.core.live), ("theirs\n", false));
}

#[test]
fn a_held_reload_too_different_to_merge_preserves_post_reload_deletions() {
    let mut rng = Rng(29);
    let mut noise = || (0..100_000).map(|_| ["a", "b", "c", "d"][rng.below(4)]).collect::<String>();
    let held = format!("{}X{}", noise(), noise());
    let disk = format!("{}X{}", noise(), noise());
    assert!(!ops::changes_within(&Rope::from_str(&held), &Rope::from_str(&disk), ops::DIFF_STEPS).1);
    // Put held unsaved edits into the restarted-core conflict state
    let mut s = opened("base");
    s.search = Search::After(ops::DIFF_STEPS / 10); // (it gives up then too)
    s.edit(0, vec![Op::new(0, 4, held.clone())]);
    s.settle();
    s.drop_link();
    s.core.restart(false);
    s.core.write_disk(&disk);
    s.link(false);
    s.steps();
    assert!(s.sync.conflict() && s.sync.text() == held.as_str());
    s.sync.take_events();
    // Request Reload, then delete the unique middle character X before the reply arrives
    s.sync.reload();
    s.edit(0, vec![Op::new(100_000, 1, "")]);
    let without_x = format!("{}{}", &held[..100_000], &held[100_001..]);
    assert!(s.sync.text() == without_x.as_str());
    s.steps();
    s.check();
    assert!(s.sync.gave_up_searches.get() > 0);
    // Must stay held (Conflict) rather than silently absorbing the deletion and restoring X
    assert!(s.sync.conflict(), "should stay held when the search gives up");
    assert!(s.sync.take_events().contains(&SyncEvent::Conflict));
    assert!(!s.sync.text().to_string().contains('X'), "deleted middle character must not return");
    assert!(s.sync.text() == without_x.as_str());
}

/// `text` unsaved, and a new core that opened the file when another program had made it `disk`.
fn held(text: &str, disk: &str) -> Sim {
    let mut s = opened("base");
    s.edit(0, vec![Op::new(0, 4, text)]);
    s.settle();
    s.drop_link();
    s.core.restart(false);
    s.core.write_disk(disk);
    s.link(false);
    s.steps();
    assert!(s.sync.conflict() && s.sync.text() == text);
    s
}

/// What is typed between a reload of held text and its reply, or with no link until a new core opened the
/// same file, goes to the core as just that, and an undo takes just that away again: no character of the file, each of which is there once, is there twice or
/// gone, whatever another client moves meanwhile and however little a comparison finds.
#[test]
fn what_is_typed_before_the_core_has_the_text_is_undone_as_just_that() {
    const FILE: &str = "abcdefghijklmnop";
    let sorted = |text: &str| {
        let mut chars: Vec<char> = text.chars().collect();
        chars.sort_unstable();
        chars.into_iter().collect::<String>()
    };
    let (mut undone, mut stayed, mut asked) = (0, 0, 0);
    let mut run = |restarted: bool, seed: u64, search: Search| {
        let mut rng = Rng(seed);
        let some = |rng: &mut Rng| FILE.chars().filter(|_| rng.chance(80)).collect::<String>();
        let (text, disk) = (format!("M{}", some(&mut rng)), some(&mut rng) + "D");
        let mut s = if restarted { opened(&disk) } else { held(&text, &disk) };
        s.search = search;
        if restarted {
            s.drop_link();
        } else {
            s.sync.reload();
        }
        let (mut typed, edits) = (String::new(), 1 + rng.below(4));
        for i in 0..edits {
            s.poll();
            let at = rng.below(s.views[0].1.chars().count());
            let at = s.views[0].1.char_indices().nth(at).unwrap().0;
            if rng.chance(80) {
                let token = char::from_u32(0xE000 + i as u32).unwrap();
                typed.push(token);
                type_at(&mut s, at, &token.to_string());
            } else if s.views[0].1.as_bytes()[at].is_ascii() {
                s.edit(0, vec![Op::new(at, 1, "")]);
            }
        }
        if restarted {
            s.core.restart(false);
            s.link(false);
            s.poll();
            s.core_step();
            s.window_step();
        }
        // each of the agent's edits puts one character somewhere else
        for _ in 0..12 {
            match rng.below(4) {
                0 if s.core.text.len() > 1 => {
                    let places: Vec<(usize, char)> = s.core.text.char_indices().filter(|(_, c)| c.is_ascii()).collect();
                    let ((from, c), (to, _)) = (places[rng.below(places.len())], places[rng.below(places.len())]);
                    let (del, ins) = (Op::new(from, 1, ""), Op::new(to, 0, c));
                    if from != to {
                        s.agent(if rng.chance(50) { AGENT_LOW } else { AGENT_HIGH }, if from < to { vec![del, ins] } else { vec![ins, del] });
                    }
                }
                1 => s.core_step(),
                _ => s.window_step(),
            }
            s.poll();
            s.check();
        }
        s.steps();
        if s.sync.conflict() {
            assert!(!restarted && !matches!(s.search, Search::Whole), "seed {seed}");
            asked += 1;
            return s.sync.gave_up_searches.get();
        }
        if rng.chance(30) {
            assert!(typed.chars().all(|c| s.core.text.matches(c).count() == 1), "seed {seed}: {:?}", s.core.text);
            stayed += 1;
            return s.sync.gave_up_searches.get();
        }
        // (each step is still its own, but for what a reload moved)
        (0..if restarted { edits } else { 1 }).for_each(|_| s.sync.undo());
        s.settle();
        assert_eq!(sorted(&s.core.text), sorted(&disk), "seed {seed}: {:?}", s.core.text);
        undone += 1;
        s.sync.gave_up_searches.get()
    };
    for restarted in [true, false] {
        each_search(0..1500, |seed, search| run(restarted, seed, search));
    }
    assert!(undone > 3000 && stayed > 1000 && asked > 20, "{undone} {stayed} {asked}");
    // more was pasted than can be compared: before the reply, or with no core until another one had the file
    for restarted in [false, true] {
        let mut s = if restarted { opened("hLQR") } else { held("dLQR", "hLQR") };
        if restarted {
            s.drop_link();
        }
        s.sync.reload();
        let x = "x".repeat(100_000);
        s.edit(0, vec![Op::new(2, 0, x.clone()), Op::new(3, 0, x)]);
        if restarted {
            s.core.restart(false);
            s.link(false);
        }
        s.settle();
        let q = s.core.text.find('Q').unwrap();
        s.agent(AGENT_HIGH, vec![Op::new(q, 1, ""), Op::new(s.core.text.len(), 0, "Q")]);
        s.settle();
        s.sync.undo();
        s.settle();
        assert_eq!((s.core.text.as_str(), s.held), ("hLRQ", 0), "{restarted}");
    }
}

/// A new core, that has the text as it was.
fn anew(s: &mut Sim) {
    s.core.restart(false);
    s.link(false);
    s.settle();
}

/// … so another client's move of it is not undone into a second one.
#[test]
fn what_was_taken_out_and_typed_again_is_not_one_edit_of_a_new_core() {
    let mut s = opened("ab");
    s.drop_link();
    s.edit(0, vec![Op::new(1, 1, "")]);
    type_at(&mut s, 1, "b");
    anew(&mut s);
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "b"), Op::new(1, 1, "")]);
    s.settle();
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, "ba");
}

/// The same, typed while the text that is held waits for its reload.
#[test]
fn what_was_taken_out_and_typed_again_during_a_reload_is_no_edit() {
    let mut s = moved_on();
    s.sync.reload();
    let end = s.views[0].1.len();
    s.edit(0, vec![Op::new(end - 1, 1, "")]);
    type_at(&mut s, end - 1, "\n");
    s.settle();
    assert_eq!((s.core.text.as_str(), s.sync.dirty()), ("theirs\n", false));
    // … but one that puts back what the reload takes away is
    let mut s = moved_on();
    s.sync.reload();
    s.edit(0, vec![Op::new(0, 1, "")]);
    type_at(&mut s, 0, "m");
    s.settle();
    assert_eq!((s.core.text.matches('m').count(), s.core.text.replace('m', "").as_str(), s.sync.dirty()), (1, "theirs\n", true));
}

/// What others did in a core nobody had seen is not what the user gave up.
#[test]
fn a_reload_or_a_keep_is_not_asked_of_a_new_core() {
    for keep in [false, true] {
        let mut s = opened("ab");
        s.drop_link();
        type_at(&mut s, 0, "x");
        s.sync.take_events();
        let op = if keep { s.sync.keep_op().unwrap() } else { s.sync.reload_op() };
        anew(&mut s);
        s.agent(AGENT_HIGH, vec![Op::new(s.core.text.len(), 0, "!")]);
        s.settle();
        assert_eq!(s.core.text, "xab!", "{keep}");
        assert!(ends(&s.sync.take_events()).iter().any(|(ended, how)| *ended == op && matches!(how, OpEnd::Failed(_))), "{keep}");
    }
}

/// None is made anew of all before it, however many there are.
#[test]
fn unsent_edits_go_to_a_new_core_as_they_are() {
    let mut s = opened("ab");
    s.drop_link();
    (0..50).for_each(|_| type_at(&mut s, 0, "\n"));
    let sent = s.sync.counts.sent;
    anew(&mut s);
    assert_eq!(s.sync.counts.sent - sent, 50);
    s.sync.undo();
    s.settle();
    assert_eq!(s.core.text, "\n".repeat(49) + "ab");
}

/// The core cannot say whether it took an edit once it has forgotten it: the others' edits since are not
/// written over.
#[test]
fn an_edit_nobody_can_say_was_taken_leaves_the_rest_to_the_user() {
    for (taken, others) in [(false, 0), (true, 0), (false, 5), (true, 5)] {
        let mut s = opened("abc\n");
        s.core.history_max = 2;
        type_at(&mut s, 0, "x");
        s.poll();
        if taken {
            s.core_step();
        }
        s.drop_link();
        for _ in 0..others {
            s.agent(AGENT_HIGH, vec![Op::new(s.core.text.len(), 0, "+")]);
        }
        s.link(true);
        s.steps();
        assert_eq!(s.sync.text(), "xabc\n", "{taken} {others}");
        assert_eq!((s.sync.conflict(), s.core.text.matches('+').count()), (others > 0, others), "{taken}: {:?}", s.core.text);
    }
}

#[test]
fn what_is_typed_after_a_reload_stays() {
    let mut s = moved_on();
    s.sync.reload();
    s.take(0);
    let end = s.views[0].1.len();
    type_at(&mut s, end, "after"); // no reply yet
    s.steps();
    assert_eq!((s.sync.text().to_string().as_str(), s.core.text.as_str(), s.views[0].1.as_str()), ("theirs\nafter", "theirs\nafter", "theirs\nafter"));
    assert!(s.sync.dirty() && s.sync.settled() && !s.sync.conflict());
}

/// Until the core has reloaded the file, the text that was held is there, with what is typed into it.
#[test]
fn a_reload_that_does_not_happen_loses_nothing() {
    let waits = |s: &mut Sim, text: &str| {
        s.take(0);
        assert_eq!((s.sync.text().to_string().as_str(), s.views[0].1.as_str()), (text, text));
        assert!(s.sync.conflict() && s.sync.dirty() && !s.sync.settled());
        s.check();
    };
    // refused: the file is gone
    let mut s = moved_on();
    s.sync.take_events();
    s.core.disk = None;
    s.sync.reload();
    waits(&mut s, "mine base\n");
    type_at(&mut s, 0, "all ");
    s.steps();
    waits(&mut s, "all mine base\n");
    assert!(s.sync.take_events().iter().any(|e| matches!(e, SyncEvent::Failed(why) if why.contains("no such file"))));
    assert_eq!(s.core.text, "theirs\n", "nothing is sent before the user decides");
    // … and can still be saved, which makes the file again
    s.sync.keep_mine();
    s.sync.save();
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.held), (Some("all mine base\n"), 0));

    // the link goes before the reply, whether the core had the command or not; the core may be another
    for (had, same_core) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut s = moved_on();
        s.sync.reload();
        s.poll();
        if had {
            s.core_step();
        }
        s.drop_link();
        waits(&mut s, "mine base\n");
        if !same_core {
            s.core.restart(false);
        }
        s.link(same_core);
        s.steps();
        waits(&mut s, "mine base\n");
        s.sync.reload();
        s.settle();
        assert_eq!((s.sync.text().to_string().as_str(), s.sync.dirty(), s.held), ("theirs\n", false, 0));
    }
}

#[test]
fn a_reload_gives_up_what_was_held_and_nothing_typed_since() {
    // the core still has the text it had, or takes the file's as a patch, or as one too large to send
    for (disk, resnap) in [("theirs\n", false), ("newer\n", false), ("newer\n", true)] {
        for typed in 0..3 {
            let mut s = moved_on();
            if disk != "theirs\n" {
                s.agent(AGENT_HIGH, vec![Op::new(0, 0, "agent ")]); // unsaved, so the core leaves the file alone
                s.core.write_disk(disk);
                s.steps();
                s.core.resnap_next = resnap;
            }
            let snapshots = s.sync.counts.snapshots;
            s.sync.reload();
            if typed == 1 {
                type_at(&mut s, 10, "+"); // before the core has it
            }
            s.poll();
            s.core_step();
            while !s.down.is_empty() {
                s.window_step();
                s.check();
            }
            assert!(!s.sync.conflict());
            s.take(0);
            if typed == 2 {
                let end = s.views[0].1.len();
                type_at(&mut s, end, "+"); // the reply is here, the snapshot may not be
            }
            s.settle();
            let want = format!("{disk}{}", if typed > 0 { "+" } else { "" });
            assert_eq!((s.core.text.as_str(), s.sync.dirty(), s.held), (want.as_str(), typed > 0, 0), "resnap {resnap}, typed {typed}");
            assert_eq!(s.sync.counts.snapshots > snapshots, resnap);
        }
    }
    // asked for twice: what was typed in between goes, what is typed after stays, and so with a close
    let mut s = moved_on();
    s.sync.reload();
    s.poll();
    type_at(&mut s, 0, "between ");
    s.sync.reload();
    type_at(&mut s, 0, "after ");
    s.sync.close_tab(1, false);
    s.steps();
    assert_eq!((s.core.text.as_str(), s.core.live), ("after theirs\n", true));
}

#[test]
fn the_text_kept_after_a_reload_was_asked_for_is_kept() {
    for sent in [false, true] {
        let mut s = moved_on();
        s.sync.reload();
        if sent {
            s.poll();
        }
        s.sync.keep_mine();
        s.check();
        s.settle();
        assert_eq!((s.core.text.as_str(), s.sync.dirty(), s.held), ("mine base\n", true, 0), "sent {sent}");
    }
}

#[test]
fn what_is_typed_after_a_reload_of_text_the_core_has_stays() {
    for refused in [false, true] {
        let mut s = opened("abc\n");
        type_at(&mut s, 0, "x");
        s.settle();
        s.core.write_disk("theirs\n");
        if refused {
            s.core.disk = None;
        }
        s.sync.reload();
        type_at(&mut s, 5, "after");
        s.settle();
        assert_eq!(s.core.text, if refused { "xabc\nafter" } else { "theirs\nafter" });
    }
}

#[test]
fn each_reload_and_keep_has_its_own_end() {
    let mut s = opened("abc\n");
    let (first, second) = (s.sync.reload_op(), s.sync.reload_op());
    assert_ne!(first, second, "each reads the file again");
    s.poll();
    s.core_step();
    s.window_step();
    assert_eq!(ends(&s.sync.take_events()).iter().map(|(op, _)| *op).collect::<Vec<_>>(), [first], "the second is still to go");
    s.settle();
    assert!(matches!(ends(&s.sync.take_events())[..], [(op, OpEnd::Done(_))] if op == second));

    // text that is held: a second reload joins the first, and a keep ends what is not out yet
    let mut s = moved_on();
    s.sync.take_events(); // the save's
    let (first, second) = (s.sync.reload_op(), s.sync.reload_op());
    assert_eq!(first, second);
    assert_eq!(s.sync.keep_op(), None, "the core has nothing to do for it");
    assert!(matches!(&ends(&s.sync.take_events())[..], [(op, OpEnd::Failed(_))] if *op == first));
}

/// A reload asked for with no core there was of the text as it was then, on the file as it was then.
#[test]
fn a_reload_asked_for_before_the_conflict_does_not_decide_it() {
    let mut s = opened("base\n");
    type_at(&mut s, 0, "mine ");
    s.settle();
    s.drop_link();
    s.sync.reload();
    type_at(&mut s, 0, "all ");
    s.core.restart(false);
    s.core.write_disk("theirs\n");
    s.link(false);
    s.steps();
    assert!(s.sync.conflict() && s.sync.text() == "all mine base\n");
}

#[test]
fn a_file_that_changes_again_leaves_the_text_that_waits() {
    let mut s = opened("abc");
    s.drop_link();
    s.edit(0, vec![Op::new(1, 1, "")]);
    s.core.restart(false);
    s.core.write_disk("abcd");
    s.link(false);
    s.steps();
    assert!(s.sync.conflict() && s.sync.text() == "ac");
    s.core.write_disk("XabcdY"); // the core has nothing unsaved: it takes the file, whole
    s.flush_patches();
    s.steps();
    assert_eq!((s.core.text.as_str(), s.sync.text().to_string().as_str(), s.views[0].1.as_str()), ("XabcdY", "ac", "ac"));
    assert!(s.sync.conflict() && s.sync.dirty(), "still the user's to decide");
    s.sync.keep_mine();
    s.sync.save();
    s.settle();
    assert_eq!(s.core.disk.as_deref(), Some("ac"));
}

/// From the conflict to the user's decision nothing but the user changes the text, whatever the
/// core, the file and the link do; then each decision does what it says, and typing after it stays.
#[test]
fn text_that_waits_for_the_user_is_the_users_alone() {
    let mut ends = [0; 4];
    let mut moved = 0;
    each_search(0..1000, |seed, search| {
        let mut rng = Rng(seed);
        let mut s = moved_on();
        s.search = search;
        let mut mine = s.views[0].1.clone();
        for _ in 0..25 {
            match rng.below(100) {
                0..25 => {
                    let ops = random_ops(&mut rng, &mine, false, None);
                    s.edit(0, ops);
                    mine = s.views[0].1.clone();
                }
                25..35 => {
                    let ops = random_ops(&mut rng, &s.core.text.clone(), true, None);
                    s.agent(if rng.chance(50) { AGENT_LOW } else { AGENT_HIGH }, ops);
                }
                35..45 => {
                    s.core.write_disk(&random_text(&mut rng, 4));
                    s.flush_patches();
                }
                45..50 => s.sync.save(),
                50..55 => s.sync.undo(),
                55..60 => s.sync.redo(),
                60..65 => s.sync.compare("disk"),
                65..70 if s.linked => s.drop_link(),
                65..75 if !s.linked => {
                    let restarted = rng.chance(50);
                    if restarted {
                        s.core.restart(rng.chance(50));
                    }
                    s.link(!restarted);
                }
                70..85 => s.core_step(),
                _ => s.window_step(),
            }
            s.now += Duration::from_secs(6);
            s.poll();
            s.check();
            s.take(0);
            assert_eq!((s.sync.text().to_string(), &s.views[0].1), (mine.clone(), &mine), "seed {seed}");
            assert!(s.sync.conflict() && s.sync.dirty() && !s.sync.settled(), "seed {seed}");
        }
        moved += usize::from(s.core.text != "theirs\n");
        let end = rng.below(4);
        ends[end] += 1;
        if !s.linked {
            s.link(true);
        }
        if end != 1 || rng.chance(50) {
            s.steps(); // else a batch on its way comes after the decision, and is merged as any other
        }
        match end {
            0 => {
                s.sync.keep_mine();
                s.settle();
                assert_eq!((&s.core.text, s.held), (&mine, 0), "seed {seed}");
            }
            1 => {
                s.sync.reload();
                s.take(0);
                type_at(&mut s, 0, "\u{E000}");
                s.settle();
                // even of a core that restarted once more and had not said so yet
                assert_eq!((s.core.text.replace('\u{E000}', ""), s.held), (s.core.disk.clone().unwrap(), 0), "seed {seed}");
                assert_eq!(s.core.text.matches('\u{E000}').count(), 1, "seed {seed}");
            }
            _ => {
                let discard = end == 3;
                s.sync.close_tab(1, discard);
                s.steps();
                assert!(s.sync.take_events().contains(&SyncEvent::Closed), "seed {seed}");
                if !discard {
                    assert_eq!(s.core.text, mine, "seed {seed}");
                }
            }
        }
        s.sync.gave_up_searches.get()
    });
    assert!(moved > 1500 && ends.iter().all(|n| *n > 100), "{moved} {ends:?}");
}

#[test]
fn a_file_that_did_not_change_is_saved_by_the_restarted_core() {
    let mut s = opened("base\n");
    type_at(&mut s, 0, "mine ");
    s.settle();
    s.drop_link();
    s.sync.save();
    s.core.restart(false);
    s.link(false);
    s.settle();
    assert_eq!((s.core.disk.as_deref(), s.held), (Some("mine base\n"), 0));
}

// ---- State's rows, and tabs ----

#[test]
fn a_row_that_comes_before_the_snapshot_is_not_lost() {
    for gone in [false, true] {
        let mut s = opened("a\n");
        type_at(&mut s, 0, "x");
        s.settle();
        s.drop_link();
        if gone {
            s.core.disk = None
        } else {
            s.core.write_disk("theirs\n")
        }
        let row = s.core.row();
        // the link back, and another window that attaches for the first time
        let core = std::mem::replace(&mut s.core, Core::new(""));
        let mut again = Sim::new("", 1);
        s.core = core;
        s.link(true);
        s.sync.on_row(&row);
        s.steps();
        assert_eq!((s.sync.conflict(), s.sync.missing()), (!gone, gone), "the link back");
        assert_eq!(s.sync.take_events().contains(&SyncEvent::Conflict), !gone);
        again.core = s.core;
        again.sync.on_row(&row);
        again.steps();
        assert_eq!((again.sync.conflict(), again.sync.missing(), again.sync.dirty()), (!gone, gone, true), "a first attach");
    }
}

#[test]
fn a_row_ahead_of_its_patch_waits_for_it() {
    let mut s = opened("a\n");
    s.agent(AGENT_HIGH, vec![Op::new(0, 0, "x")]);
    s.core.write_disk("theirs\n");
    s.sync.on_row(&s.core.row());
    assert!(!s.sync.conflict());
    s.steps();
    assert!(s.sync.conflict());
}

#[test]
fn closing_the_view_of_no_tab_leaves_the_tabs_attached() {
    let mut s = opened("a");
    s.sync.open_tab(0);
    s.settle();
    assert_eq!(s.core.attached, [1, 0]);
    s.sync.close_tab(0, false);
    let id = s.core.id;
    for _ in 0..10 {
        s.poll();
        s.core_step();
        // not for a moment: the core lets go of a saved document, and its undo, with its last view
        assert!(s.core.live && s.core.attached.contains(&1), "tab 1's view is still the core's: {:?}", s.core.attached);
        s.window_step();
    }
    assert_eq!((s.core.id, s.sync.doc_id()), (id, id));
    assert_eq!(s.sync.tabs().collect::<Vec<_>>(), [1]);
    let taken = s.sync.counts.patches;
    s.agent(AGENT_HIGH, vec![Op::new(1, 0, "!")]);
    s.settle();
    assert_eq!((s.sync.text().to_string().as_str(), s.sync.counts.patches), ("a!", taken + 1));
    // the last one takes what is left of ours
    s.sync.save();
    s.sync.close_tab(1, false);
    s.steps();
    assert!(s.core.attached.is_empty() && !s.core.live);
    assert!(s.sync.take_events().contains(&SyncEvent::Closed));
}

#[test]
fn a_tab_opened_while_the_last_view_closes_is_attached() {
    let mut s = Sim::new("a", 1);
    s.sync = DocSync::new("/p/a.txt", 0);
    s.views[0] = (s.sync.add_view(), String::new());
    s.settle();
    s.sync.close_tab(0, false);
    s.poll(); // a close of every view of ours
    s.sync.open_tab(2);
    s.steps();
    assert_eq!((s.core.attached.as_slice(), s.core.live), (&[2][..], true));
    s.agent(AGENT_HIGH, vec![Op::new(1, 0, "!")]);
    s.settle();
    assert_eq!(s.sync.text(), "a!");
}

//! In whatever order notes are saved, replaced, forgotten, pinned, locked, moved and undone, with somebody else's edits, a full disk and a
//! core that is killed: what is there is what a plain list says that was only told what each command said of itself.

use deckhand_protocol::{
    command::library::{LedgerUndo, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, NoteOwner, OwnedByEveryone, OwnedByProject},
    id::NoteId,
};

use super::{notes::*, *};
use crate::ledger::proofs::{is_at_rest, one, rests};

/// The site's, everyone's, and one that has nothing to do with the site.
const FILES: [&str; 3] = ["/m/agent-notes/site.md", "/m/agent-notes/everyone.md", "/m/agent-notes/other.md"];
/// One of them is within another one, and one is too short to be found within others.
const TEXTS: [&str; 6] = ["Use tabs.", "Ada is on leave until May.", "Ada is on leave until May. Ben stands in.", "use TABS.", "Go.", "Go. Deploys are on Monday."];

#[derive(Debug, Clone, PartialEq)]
struct It {
    owner: usize,
    text: String,
    pinned: bool,
    locked: bool,
}
type All = BTreeMap<NoteId, It>;
/// Of each note that it was about, what was there before.
type Before = Vec<(NoteId, Option<It>)>;
#[derive(Debug, Clone, Default, PartialEq)]
struct Judge {
    /// What stands in the files.
    all: All,
    /// Whose, what, and whether that still holds.
    forgotten: Vec<(usize, String, bool)>,
    did: Vec<(ChangeId, Before, Option<usize>)>,
}
impl Judge {
    fn is_hidden(&self, it: &It) -> bool {
        self.forgotten.iter().any(|(owner, text, holds)| *holds && *owner == it.owner && *text == it.text.to_lowercase())
    }
    fn visible(&self) -> Vec<(NoteId, It)> {
        self.all.iter().filter(|(_, it)| !self.is_hidden(it)).map(|(id, it)| (id.clone(), it.clone())).collect()
    }
    /// Everyone's counts for each, and each one's for everyone.
    fn is_kept_out(&self, owner: usize, text: &str) -> bool {
        let text = text.to_lowercase();
        let is_in = |old: &str| text == *old || old.len() >= 8 && text.contains(old);
        self.forgotten.iter().any(|(whose, old, holds)| *holds && (*whose == owner || *whose == 1 || owner == 1) && is_in(old))
    }
    fn cant_be(&self, owner: usize, text: &str, but: Option<&NoteId>) -> Option<ErrorCode> {
        let is_there = self.visible().iter().any(|(id, it)| Some(id) != but && it.owner == owner && it.text.to_lowercase() == text.to_lowercase());
        if is_there { Some(ErrorCode::AlreadyExists) } else { self.is_kept_out(owner, text).then_some(ErrorCode::Forgotten) }
    }
}

fn owner(n: usize) -> NoteOwner {
    [SITE, 0, OTHER].map(|project| if project == 0 { NoteOwner::Everyone(OwnedByEveryone {}) } else { NoteOwner::Project(OwnedByProject { project: super::project(project) }) })[n].clone()
}
/// What stands in the files, whoever may find it.
fn stands(desk: &Desk) -> All {
    let mut all = All::new();
    for (owner, file) in FILES.iter().enumerate() {
        for line in files(desk).get(file).unwrap_or_default().split(|byte| *byte == b'\n').filter_map(Line::read) {
            let it = It { owner, text: line.text().into(), pinned: line.is("pinned"), locked: line.is("locked") };
            assert!(all.insert(line.id.clone(), it).is_none(), "{} stands there twice", line.id);
        }
    }
    all
}

/// How often each thing came: so that nobody takes a test for one that it isn't.
type Seen = BTreeMap<String, usize>;

fn in_some_order(seed: u64, seen: &mut Seen) {
    let mut dice = Dice(seed);
    let (mut desk, mut window) = shelves();
    // (so that a line that somebody writes there is theirs, also before the first note)
    for (stem, at) in [("site", "/w/mono/site"), ("other", "/srv/other")] {
        desk.does(|cx| drop(cx.model.memory.note_files.insert(stem.into(), Owner::Project(place(at)))));
    }
    let mut judge = Judge::default();
    for n in 0..30 {
        let at = format!("seed {seed}, step {n}");
        let visible = judge.visible();
        let (id, old) = if visible.is_empty() { (None, None) } else { Some(dice.of(&visible)).unzip() };
        let (to, text) = (dice.below(3), TEXTS[dice.below(TEXTS.len())]);
        let on = dice.is(2);
        let mut after = judge.clone();
        // What it is told to do, and what becomes of the list. `cant`: why it has to be refused, if it does.
        let (what, command, cant, mut before): (_, Command, Option<ErrorCode>, Before) = match (dice.below(9), id, old) {
            (kind @ 0..=6, Some(id), Some(old)) => {
                let note = named_of(&desk, &old.text, &id);
                let before = vec![(id.clone(), Some(old.clone()))];
                let its = after.all.get_mut(&id).unwrap();
                match kind {
                    0 | 1 => {
                        let same = |it: &It| it.owner == old.owner && it.text.to_lowercase() == old.text.to_lowercase();
                        let all: Before = visible.iter().filter(|(_, it)| same(it)).map(|(id, it)| (id.clone(), Some(it.clone()))).collect();
                        all.iter().for_each(|(id, _)| drop(after.all.remove(id)));
                        after.forgotten.push((old.owner, old.text.to_lowercase(), true));
                        ("forget", MemoryForget { note }.into(), None, all)
                    }
                    2 | 3 => {
                        its.text = text.into();
                        let command = MemoryNote { replace: Some(note), keep_both: Some(true), ..new(text) };
                        ("replace", command.into(), judge.cant_be(old.owner, text, Some(&id)), before)
                    }
                    4 => {
                        its.pinned = on;
                        ("pin", MemoryPin { note, pinned: on }.into(), None, before)
                    }
                    5 => {
                        its.locked = on;
                        ("lock", MemoryLock { note, locked: on }.into(), None, before)
                    }
                    _ => {
                        its.owner = to;
                        let cant = if to == old.owner { Some(ErrorCode::AlreadyDone) } else { judge.cant_be(to, &old.text, None) };
                        ("move", MemoryMove { note, owner: owner(to) }.into(), cant, before)
                    }
                }
            }
            (7, ..) if !judge.did.is_empty() => {
                let (change, was, forgot) = dice.of(&judge.did);
                for (id, was) in &was {
                    if let Some(was) = was { drop(after.all.insert(id.clone(), was.clone())) } else { drop(after.all.remove(id)) }
                }
                forgot.into_iter().for_each(|n| after.forgotten[n].2 ^= true);
                let before = was.iter().map(|(id, _)| (id.clone(), judge.all.get(id).cloned())).collect();
                ("undo", LedgerUndo { what: one(change) }.into(), None, before)
            }
            _ => ("save", MemoryNote { keep_both: Some(true), owner: Some(owner(to)), ..new(text) }.into(), judge.cant_be(to, text, None), vec![]),
        };
        let forgot = match what {
            "forget" => Some(judge.forgotten.len()),
            "undo" => (0..judge.forgotten.len()).find(|n| after.forgotten[*n] != judge.forgotten[*n]),
            _ => None,
        };

        // What goes wrong meanwhile.
        let trouble = ["none", "killed", "power cut", "full", "another line"][dice.below(9).min(4) * usize::from(dice.is(2))];
        match trouble {
            "killed" | "power cut" => {
                desk.there.0.borrow_mut().loses_power = trouble == "power cut";
                files(&desk).dies(dice.below(10));
            }
            "full" => files(&desk).has_room(Some(0)),
            _ => {}
        }
        let cores = desk.cores();
        desk.asks(&mut window, command);
        if trouble == "another line" {
            for _ in 0..dice.below(4) {
                let next = desk.there.0.borrow().jobs.keys().next().copied();
                next.map(|slot| desk.works_in(slot, false));
            }
            let (id, own) = (NoteId::named(&format!("by_hand{n}")).unwrap(), dice.below(3));
            let text = files(&desk).get(FILES[own]).unwrap_or_default();
            files(&desk).put_anew(FILES[own], [&*text, format!("- [v:1] By hand, {n} <!-- ^{id} -->\n").as_bytes()].concat());
            let it = It { owner: own, text: format!("By hand, {n}"), pinned: false, locked: false };
            [&mut judge, &mut after].into_iter().for_each(|list| drop(list.all.insert(id.clone(), it.clone())));
        }
        rests(&mut desk);
        files(&desk).is_well();
        files(&desk).has_room(None);
        let is_dead = desk.cores() > cores;
        if is_dead {
            is_told(&mut desk);
            rests(&mut desk);
            window = desk.window();
        }
        is_at_rest(&desk);

        // What was said of it, and what is there.
        let now = stands(&desk);
        if what == "save"
            && let Some((id, it)) = now.iter().find(|(id, _)| !judge.all.contains_key(*id))
        {
            assert_eq!(*it, It { owner: to, text: text.into(), pinned: false, locked: false }, "{at}");
            after.all.insert(id.clone(), it.clone());
            before.push((id.clone(), None));
        }
        let answer = if is_dead { None } else { Some(told_any(&mut desk, &mut window)) };
        let is_done = match &answer {
            Some(Ok(())) => {
                assert_eq!(cant, None, "{at}: {what} was done");
                true
            }
            Some(Err(why)) => {
                let is_expected = cant == Some(*why) || trouble == "full" || trouble == "another line" || what == "undo";
                assert!(is_expected, "{at}: {what} is refused with {why:?}, and not {cant:?}");
                false
            }
            None => now == after.all && now != judge.all,
        };
        *seen.entry(format!("{what}, {trouble}: {}", if is_dead { "killed, and " } else { "" }.to_string() + if is_done { "done" } else { "not done" })).or_default() += 1;
        if let Some(why) = cant.filter(|_| !is_done) {
            *seen.entry(format!("{why:?}")).or_default() += 1;
        }
        if is_done {
            if what == "undo" && forgot.is_some() {
                *seen.entry("undo of a forget".into()).or_default() += 1;
            }
            judge = after;
            if !is_dead && before.iter().any(|(id, was)| judge.all.get(id) != was.as_ref()) {
                judge.did.push((last_change(&mut desk, &mut window), before, forgot));
            }
        }
        assert_eq!(now, judge.all, "{at}: {what}, {trouble}, {answer:?}");
        let mut found: Vec<_> = found(&desk).into_iter().map(|(_, text)| text).collect();
        let mut should: Vec<_> = judge.visible().into_iter().map(|(_, it)| it.text).collect();
        found.sort();
        should.sort();
        assert_eq!(found, should, "{at}: {what}, {trouble}");
        for (whose, by) in [Owner::Project(place("/w/mono/site")), Owner::Everyone, Owner::Project(place("/srv/other"))].iter().enumerate() {
            for text in TEXTS {
                assert_eq!(desk.model().memory.may_be_saved(by, text).is_err(), judge.is_kept_out(whose, text), "{at}: {text} for {by:?}");
            }
        }
    }
}

#[test]
fn whatever_the_order_what_is_there_is_what_was_said() {
    let mut seen = Seen::new();
    (0..40).for_each(|seed| in_some_order(seed, &mut seen));
    for it in [
        ": killed, and done",
        "forget, killed: killed, and not done",
        "undo of a forget",
        "undo, none: done",
        "move, none: done",
        "Forgotten",
        "AlreadyExists",
        "forget, full: not done",
        "save, another line: done",
    ] {
        assert!(seen.keys().any(|key| key.ends_with(it)), "{it} never came: {seen:#?}");
    }
}
/// Minutes: for whoever changes how notes are written.
#[test]
#[ignore = "long"]
fn whatever_the_order_for_long() {
    let mut seen = Seen::new();
    (1_000..1_000 + 4 * 160).for_each(|seed| in_some_order(seed, &mut seen));
    println!("{seen:#?}");
}

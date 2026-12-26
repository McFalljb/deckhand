//! In whatever order notes are saved, replaced, forgotten, pinned, locked, moved and undone, by whomever, with a full disk and a core that is
//! killed: what is there is what a plain list says that was only told what each command said of itself.

use deckhand_protocol::command::library::{LedgerUndo, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, MemoryUndo, NoteOwner};

use super::{notes::*, *};
use crate::ledger::proofs::{one, rests};

/// One of them is within another one, and one is too short to be found within others.
const TEXTS: [&str; 6] = ["Use tabs.", "Ada is on leave until May.", "Ada is on leave until May. Ben stands in.", "use TABS.", "Go.", "Go. Deploys are on Monday."];
/// The site's, everyone's, and one that has nothing to do with the site.
const EVERYONE: usize = 1;
fn owners() -> [Owner; 3] {
    [Owner::Project(place("/w/mono/site")), Owner::Everyone, Owner::Project(place("/srv/other"))]
}
fn owner(n: usize) -> NoteOwner {
    [of_project(SITE), for_all(), of_project(OTHER)][n].clone()
}
/// The agent and the job are in the site.
const WHO: [&str; 5] = ["user", "browser", "agent", "atlas", "job"];
fn begin(desk: &mut Desk) -> [Someone; 5] {
    let agent = |desk: &mut Desk, n, role, at| agent_on(desk, n, role, at, Level::Free);
    [desk.window(), desk.browser(), agent(desk, 1, AgentRole::TabAgent, Some(SITE)), agent(desk, 9, AgentRole::Atlas, None), agent(desk, 3, AgentRole::Job, Some(SITE))]
}

#[derive(Debug, Clone, PartialEq)]
struct It {
    owner: usize,
    text: String,
    pinned: bool,
    locked: bool,
    from_job: bool,
}
/// What a change that was told left, and what was there before.
#[derive(Debug, Clone, PartialEq)]
struct Did {
    change: ChangeId,
    note: NoteId,
    was: Option<It>,
    is: Option<It>,
    by: usize,
    /// Which of the forgotten texts it has put there, or taken away.
    forgot: Option<usize>,
    is_undone: bool,
    /// It undid this one, so that all is as before that: it lies over nothing older. (Whoever undoes an undo lies over all.)
    as_before: Option<usize>,
}
#[derive(Debug, Clone, Default, PartialEq)]
struct Judge {
    all: BTreeMap<NoteId, It>,
    /// Whose, what, and whether that still holds.
    forgotten: Vec<(usize, String, bool)>,
    did: Vec<Did>,
}
impl Judge {
    /// Everyone's counts for each, and each one's for everyone.
    fn is_kept_out(&self, owner: usize, text: &str) -> bool {
        let text = text.to_lowercase();
        let is_in = |old: &str| text == *old || old.len() >= 8 && text.contains(old);
        self.forgotten.iter().any(|(whose, old, holds)| *holds && (*whose == owner || *whose == EVERYONE || owner == EVERYONE) && is_in(old))
    }
    fn cant_be(&self, id: Option<&NoteId>, it: &It) -> Option<ErrorCode> {
        let is_there = self.all.iter().any(|(its, other)| Some(its) != id && other.owner == it.owner && other.text.to_lowercase() == it.text.to_lowercase());
        if self.is_kept_out(it.owner, &it.text) { Some(ErrorCode::Forgotten) } else { is_there.then_some(ErrorCode::AlreadyExists) }
    }
    /// The number of the last thing that is the user's alone to undo.
    fn decided(&self) -> Option<ChangeId> {
        let is_theirs = |did: &&Did| did.by < 2 || did.is.is_none() && did.forgot.is_some() || did.was.iter().chain(&did.is).any(|it| it.pinned);
        self.did.iter().filter(is_theirs).map(|did| did.change).max()
    }
}
/// Whether somebody may change this at all.
fn may_change(who: usize, it: &It) -> bool {
    match WHO[who] {
        "user" => true,
        "browser" | "atlas" => !it.locked,
        _ => !it.locked && it.owner == 0,
    }
}

/// How often each thing came: so that nobody takes a test for one that it isn't.
type Seen = BTreeMap<String, usize>;

fn in_some_order(seed: u64, seen: &mut Seen) {
    let mut dice = Dice(seed);
    let (mut desk, _window) = a_desk();
    let mut all = begin(&mut desk);
    let mut judge = Judge::default();
    // (what an index has that only ever looks at each note's version)
    let mut index: BTreeMap<NoteId, Note> = BTreeMap::new();
    for n in 0..30 {
        let who = [0, 0, 0, 1, 2, 2, 3, 3, 4][dice.below(9)];
        let is_user = who < 2;
        let is_here = who == 0;
        let there: Vec<_> = judge.all.iter().map(|(id, it)| (id.clone(), it.clone())).collect();
        let (to, text, on) = (dice.below(3), TEXTS[dice.below(TEXTS.len())], dice.is(2));
        let kind = dice.below(10);
        let at = format!("seed {seed}, step {n}, {} does {kind}", WHO[who]);
        let (mut after, mut undoes) = (judge.clone(), None);
        // What it is told to do, and what becomes of the list. `cant`: why it has to be refused, if it does. `None` in it: for some reason.
        let (what, command, cant): (_, Command, Option<Option<ErrorCode>>) = if kind <= 6 && !there.is_empty() {
            let (id, old) = dice.of(&there);
            let (note, its) = (row(&desk, &id).name(&id), after.all.get_mut(&id).unwrap());
            let not_theirs = (!may_change(who, &old)).then_some(None);
            match kind {
                0 | 1 => {
                    after.all.remove(&id);
                    after.forgotten.push((old.owner, old.text.to_lowercase(), true));
                    ("forget", MemoryForget { note }.into(), if who == 1 { Some(None) } else { not_theirs })
                }
                2 | 3 => {
                    its.text = text.into();
                    // (a job's stays a job's until the user writes it anew)
                    its.from_job = !is_user && (old.from_job || who == 4);
                    let not_so = (!is_user && old.pinned).then_some(Some(ErrorCode::NotNow));
                    let command = MemoryNote { replace: Some(note), keep_both: Some(true), ..new(text) };
                    ("replace", command.into(), not_theirs.or(not_so).or(judge.cant_be(Some(&id), its).map(Some)))
                }
                4 => {
                    its.pinned = on;
                    let not_so = (who == 1 || on && !is_user && (who == 4 || old.from_job)).then_some(None);
                    ("pin", MemoryPin { note, pinned: on }.into(), not_theirs.or(not_so))
                }
                5 => {
                    its.locked = on;
                    ("lock", MemoryLock { note, locked: on }.into(), (!is_here).then_some(None))
                }
                _ => {
                    its.owner = to;
                    let not_so = (!is_here && who != 3 || to == old.owner || old.pinned && !is_user).then_some(None);
                    ("move", MemoryMove { note, owner: owner(to) }.into(), not_theirs.or(not_so).or(judge.cant_be(Some(&id), its).map(Some)))
                }
            }
        } else if (7..=8).contains(&kind) && !judge.did.is_empty() {
            let of = (0..judge.did.len()).rev().nth(dice.below(6).min(judge.did.len() - 1)).unwrap();
            let did = &judge.did[of];
            if let Some(forgot) = did.forgot {
                after.forgotten[forgot].2 ^= true
            }
            // (an undo of the ledger's, or the command itself: that is a change like any other. No agent of a project may do the first)
            let by_ledger = who == 3 || is_user && on;
            after.did[of].is_undone = by_ledger;
            let is_newest = judge.did[of + 1..].iter().all(|later| later.note != did.note || later.is_undone || later.as_before.is_some_and(|before| before > of));
            assert!(!is_newest || did.is_undone || judge.all.get(&did.note) == did.is.as_ref(), "{at}: what the newest change left is what stands");
            undoes = (by_ledger && did.as_before.is_none()).then_some(of);
            let may = is_user || judge.decided().is_none_or(|last| did.change > last);
            let is_theirs = did.was.iter().chain(&did.is).all(|it| may_change(who, it));
            let stays = |it: &It| did.is.as_ref().is_some_and(|is| (is.owner, &is.text) == (it.owner, &it.text));
            let cant =
                if !may || !is_theirs || did.is_undone || !is_newest { Some(None) } else { did.was.as_ref().filter(|it| !stays(it)).and_then(|it| after.cant_be(Some(&did.note), it)).map(Some) };
            if let Some(was) = &did.was {
                drop(after.all.insert(did.note.clone(), was.clone()))
            } else {
                drop(after.all.remove(&did.note))
            }
            ("undo", if by_ledger { LedgerUndo { what: one(did.change) }.into() } else { MemoryUndo { change: did.change }.into() }, cant)
        } else {
            let it = It { owner: to, text: text.into(), pinned: false, locked: false, from_job: who == 4 };
            let not_so = (!may_change(who, &it)).then_some(None);
            ("save", MemoryNote { keep_both: Some(true), owner: Some(owner(to)), ..new(text) }.into(), not_so.or(judge.cant_be(None, &it).map(Some)))
        };

        // What goes wrong meanwhile.
        let trouble = ["none", "killed", "power cut", "full"][dice.below(8).min(3) * usize::from(dice.is(1))];
        match trouble {
            "killed" | "power cut" => desk.there.0.borrow_mut().lives = Some(dice.below(8) as u64),
            "full" => desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full.")),
            _ => {}
        }
        desk.asks(&mut all[who], command);
        if !desk.there.0.borrow().is_dead {
            rests(&mut desk);
        }
        let answer = desk.heard(&mut all[who]).into_iter().filter_map(|heard| if let Finished(it) = heard { Some(*it) } else { Some(heard).filter(|it| *it != Pending) }).next_back();
        let is_dead = trouble == "killed" || trouble == "power cut";
        desk.there.0.borrow_mut().trouble = None;
        if is_dead {
            desk.restart(if trouble == "killed" { Ends::Killed } else { Ends::PowerCut });
            desk.does(tells);
            all = begin(&mut desk);
        }

        // What was said of it, and what is there.
        let whose = |it: &Owner| owners().iter().position(|owner| owner == it).unwrap();
        let of = |it: &Note| It { owner: whose(&it.owner), text: it.text.clone(), pinned: it.pinned, locked: it.locked, from_job: it.by.source == Source::Job };
        let now: BTreeMap<_, _> = rows(&desk).map(|(id, note)| (id.clone(), of(note))).collect();
        if what == "save"
            && let Some((id, it)) = now.iter().find(|(id, _)| !judge.all.contains_key(*id))
        {
            assert_eq!(*it, It { owner: to, text: text.into(), pinned: false, locked: false, from_job: who == 4 }, "{at}");
            after.all.insert(id.clone(), it.clone());
        }
        let is_done = match &answer {
            Some(Done) => {
                assert_eq!(cant, None, "{at}: {what} was done");
                true
            }
            Some(Refused(why)) => {
                let is_expected = cant.is_some_and(|cant| cant.is_none_or(|cant| cant == *why)) || trouble == "full" && *why == ErrorCode::DiskFull;
                assert!(is_expected || is_dead, "{at}: {what} is refused with {why:?}, and not {cant:?}");
                false
            }
            // (the store has it, or not: the next core says which)
            _ => {
                assert!(is_dead, "{at}: {what} isn't answered: {answer:?}");
                now == after.all && now != judge.all
            }
        };
        let label = format!("{what}, {trouble}: {}", if is_done { "done" } else { "not done" });
        for label in [label, format!("{} {what}: {is_done}", WHO[who])] {
            *seen.entry(label).or_default() += 1;
        }
        if let Some(Some(why)) = cant.filter(|_| !is_done) {
            *seen.entry(format!("{what}: {why:?}")).or_default() += 1;
        }
        if is_done && now != judge.all {
            let changed: Vec<_> = judge.all.keys().chain(after.all.keys()).filter(|id| judge.all.get(*id) != after.all.get(*id)).cloned().collect::<BTreeSet<_>>().into_iter().collect();
            let [note] = &changed[..] else { panic!("{at}: {what} changed {changed:?}") };
            let forgot = (0..after.forgotten.len()).find(|n| after.forgotten.get(*n) != judge.forgotten.get(*n));
            let change = desk.model().memory.replaced.iter().map(|(id, _)| *id).max().unwrap();
            if what == "undo" && forgot.is_some() {
                *seen.entry(if after.all.contains_key(note) { "a forgotten one is back" } else { "and forgotten again" }.into()).or_default() += 1;
            }
            after.did.push(Did { change, note: note.clone(), was: judge.all.get(note).cloned(), is: after.all.get(note).cloned(), by: who, forgot, is_undone: false, as_before: undoes });
            judge = after;
        } else if is_done {
            // (the same text again is a change, too: it has a new version, and who wrote it)
            if let Some((note, _)) = rows(&desk).find(|(id, note)| index.get(id).is_some_and(|it| it.version != note.version)) {
                let change = desk.model().memory.replaced.iter().map(|(id, _)| *id).max().unwrap();
                let it = judge.all.get(note).cloned();
                after.did.push(Did { change, note: note.clone(), was: it.clone(), is: it, by: who, forgot: None, is_undone: false, as_before: undoes });
            }
            judge = after;
        }
        assert_eq!(now, judge.all, "{at}: {what}, {trouble}, {answer:?}");
        for (n, whose) in owners().iter().enumerate() {
            for text in TEXTS {
                assert_eq!(may_be_saved(desk.model(), whose, text).is_err(), judge.is_kept_out(n, text), "{at}: {text} for {whose:?}");
            }
        }
        // (the ledger's newest change of a note is what stands)
        for (id, note) in rows(&desk) {
            let newest = desk.model().memory.replaced.iter().filter(|(_, it)| it.note == *id).map(|(change, _)| *change).max();
            assert_eq!(newest, Some(note.version), "{at}: {id}");
        }
        index.retain(|id, _| now.contains_key(id));
        for (id, note) in rows(&desk) {
            if index.get(id).is_none_or(|it| it.version != note.version) {
                index.insert(id.clone(), note.clone());
            }
            assert_eq!(index[id], *note, "{at}: an index wouldn't see that");
        }
    }
}

#[test]
fn whatever_the_order_what_is_there_is_what_was_said() {
    let mut seen = Seen::new();
    (0..60).for_each(|seed| in_some_order(seed, &mut seen));
    for it in [
        "a forgotten one is back",
        "and forgotten again",
        "undo, none: done",
        "move, none: done",
        "undo: AlreadyExists",
        "move: Forgotten",
        "save: AlreadyExists",
        "forget, full: not done",
        "forget, killed: done",
        "forget, killed: not done",
        "undo, power cut: done",
        "undo, power cut: not done",
        "agent undo: true",
        "atlas undo: true",
        "browser undo: true",
        "job save: true",
        "browser forget: false",
    ] {
        assert!(seen.contains_key(it), "{it} never came: {seen:#?}");
    }
}
/// Minutes: for whoever changes how notes are written.
#[test]
#[ignore = "long"]
fn whatever_the_order_for_long() {
    let mut seen = Seen::new();
    (1_000..1_000 + 4 * 240).for_each(|seed| in_some_order(seed, &mut seen));
    println!("{seen:#?}");
    assert!(["undo: Forgotten", "undo: AlreadyExists", "move: AlreadyExists", "job undo: true"].iter().all(|it| seen.contains_key(*it)), "{seen:#?}");
}

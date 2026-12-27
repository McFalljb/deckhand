//! In whatever order notes are saved, replaced, forgotten, pinned, locked, moved and undone, by whomever, with a full disk and a core that is
//! killed: what is there is what a plain list says that was only told what each command said of itself.

use deckhand_protocol::command::{
    CommandName,
    library::{LedgerKind, LedgerList, LedgerRow, LedgerState, LedgerUndo, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, MemoryUndo, NoteOwner},
};

use super::{
    notes::{told, *},
    *,
};
use crate::ledger::testing::{one, rests};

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
    what: &'static str,
    change: ChangeId,
    note: NoteId,
    was: Option<It>,
    is: Option<It>,
    by: usize,
    /// Which of the forgotten texts it has put there, or taken away.
    forgot: Option<usize>,
    is_undone: bool,
    /// It undid this one.
    undoes: Option<usize>,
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
    /// How many undos follow on each other up to this one, and what the first of them undid.
    fn chain(&self, n: usize) -> (usize, usize) {
        self.did[n].undoes.map_or((0, n), |of| (self.chain(of).0 + 1, self.chain(of).1))
    }
    /// Whether nothing later lies over it. An undo leaves what was there before what it undid, and lies over nothing older; one of an undo
    /// leaves what that had taken away, and lies over all, as that did.
    fn is_on_top(&self, n: usize) -> bool {
        let is_beside = |later: usize| matches!(self.chain(later), (length, first) if length % 2 == 1 && first > n);
        (n + 1..self.did.len()).all(|later| self.did[later].note != self.did[n].note || self.did[later].is_undone || is_beside(later))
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

/// Of which note, and by which change, as far as an answer says so.
type Says = (Option<NoteId>, Option<ChangeId>);
/// What it was told in the end. `None`: nothing.
fn hears(desk: &mut Desk, who: &mut Someone, command: CommandName) -> Option<Result<Says, ErrorCode>> {
    let answer = match command {
        CommandName::MemoryForget => told::<MemoryForget>(desk, who)?.map(|it| (it.note, Some(it.change))),
        CommandName::MemoryUndo => told::<MemoryUndo>(desk, who)?.map(|_| (None, None)),
        CommandName::LedgerUndo => told::<LedgerUndo>(desk, who)?.map(|_| (None, None)),
        // (the others all say the same)
        _ => told::<MemoryNote>(desk, who)?.map(|it| (Some(it.note.note), it.change)),
    };
    Some(answer.map_err(|why| why.code()))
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
        // (an undo is undone more often than by chance, so that there are chains of them)
        let goes_on = judge.did.last().is_some_and(|it| it.undoes.is_some()) && dice.is(1);
        let kind = if goes_on { 7 } else { dice.below(10) };
        let undone = (matches!(kind, 7 | 8) && !judge.did.is_empty()).then(|| {
            let (last, can) = (judge.did.len() - 1, (0..judge.did.len()).filter(|n| !judge.did[*n].is_undone && judge.is_on_top(*n)).collect::<Vec<_>>());
            if goes_on {
                last
            } else if dice.is(2) && !can.is_empty() {
                dice.of(&can)
            } else {
                last - dice.below(6).min(last)
            }
        });
        // (and what somebody did they undo themselves more often: of another's an agent of a project hears nothing)
        let who = undone.filter(|_| dice.is(2)).map_or_else(|| [0, 0, 0, 1, 2, 2, 3, 3, 4][dice.below(9)], |of| judge.did[of].by);
        let is_user = who < 2;
        let is_here = who == 0;
        let there: Vec<_> = judge.all.iter().map(|(id, it)| (id.clone(), it.clone())).collect();
        let (to, text, on) = (dice.below(3), TEXTS[dice.below(TEXTS.len())], dice.is(2));
        let at = format!("seed {seed}, step {n}, {} does {kind}", WHO[who]);
        let mut after = judge.clone();
        // What it is told to do, and what becomes of the list. `cant`: why it has to be refused, if it does. `None` in it: for some reason.
        let (what, command, cant): (_, Command, Option<Option<ErrorCode>>) = if kind <= 6 && !there.is_empty() {
            let (id, old) = dice.of(&there);
            let (note, its) = (row(&desk, &id).name(&id), after.all.get_mut(&id).unwrap());
            let not_theirs = (!may_change(who, &old)).then_some(None);
            match kind {
                0 | 1 => {
                    after.all.remove(&id);
                    after.forgotten.push((old.owner, old.text.to_lowercase(), true));
                    ("forget", forget(note).into(), if who == 1 { Some(None) } else { not_theirs })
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
        } else if let Some(of) = undone {
            let did = &judge.did[of];
            if let Some(forgot) = did.forgot {
                after.forgotten[forgot].2 ^= true
            }
            // (by the ledger, or by the command itself: that is the same. No agent of a project may do the first, and no browser either)
            let by_ledger = who == 3 || is_user && on;
            after.did[of].is_undone = true;
            let is_on_top = judge.is_on_top(of);
            assert!(!is_on_top || did.is_undone || judge.all.get(&did.note) == did.is.as_ref(), "{at}: what the newest change left is what stands");
            let hears_of = is_here || who == 3 || did.by == who;
            let may = is_here || !is_user && judge.decided().is_none_or(|last| did.change > last);
            let is_theirs = did.was.iter().chain(&did.is).all(|it| may_change(who, it));
            let stays = |it: &It| did.is.as_ref().is_some_and(|is| (is.owner, &is.text) == (it.owner, &it.text));
            let cant = if !hears_of || !may || !is_theirs || did.is_undone || !is_on_top {
                Some(None)
            } else {
                did.was.as_ref().filter(|it| !stays(it)).and_then(|it| after.cant_be(Some(&did.note), it)).map(Some)
            };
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
        let name = command.name();
        desk.asks(&mut all[who], command);
        if !desk.there.0.borrow().is_dead {
            rests(&mut desk);
        }
        let answer = hears(&mut desk, &mut all[who], name);
        let is_dead = trouble == "killed" || trouble == "power cut";
        desk.there.0.borrow_mut().trouble = None;
        if is_dead {
            desk.restart(if trouble == "killed" { Ends::Killed } else { Ends::PowerCut });
            desk.does(tells);
            all = begin(&mut desk);
        }

        // What was said of it, what the ledger tells the user, and what is there.
        let whose = |it: &Owner| owners().iter().position(|owner| owner == it).unwrap();
        let of = |it: &Note| It { owner: whose(&it.owner), text: it.text.clone(), pinned: it.pinned, locked: it.locked, from_job: it.by.source == Source::Job };
        let now: BTreeMap<_, _> = rows(&desk).map(|(id, note)| (id.clone(), of(note))).collect();
        let mut listed = does(&mut desk, &mut all[0], LedgerList { kind: Some(LedgerKind::Memory), limit: None, after: None }).unwrap().changes;
        listed.reverse();
        let (_, made) = listed.split_at(judge.did.len());
        let is_done = match &answer {
            Some(Ok((note, change))) => {
                assert_eq!(cant, None, "{at}: {what} was done");
                let is_what_it_says = |row: &LedgerRow| change.is_none_or(|it| it == row.change) && note.as_ref().is_none_or(|it| it.to_string() == row.path.as_str());
                assert!(made.iter().all(is_what_it_says) && change.is_none_or(|_| made.len() == 1), "{at}: {what}, {answer:?}: {made:?}");
                true
            }
            Some(Err(why)) => {
                let is_expected = cant.is_some_and(|cant| cant.is_none_or(|cant| cant == *why)) || trouble == "full" && *why == ErrorCode::DiskFull;
                assert!(is_expected || is_dead, "{at}: {what} is refused with {why:?}, and not {cant:?}");
                *seen.entry(format!("{what}: {why:?}")).or_default() += 1;
                false
            }
            // (the store has it, or not: the ledger of the next core says which)
            None => {
                assert!(is_dead && (made.is_empty() || cant.is_none()), "{at}: {what} isn't answered, or was done all the same: {made:?}");
                !made.is_empty()
            }
        };
        for label in [format!("{what}, {trouble}: {}", if is_done { "done" } else { "not done" }), format!("{} {what}: {is_done}", WHO[who])] {
            *seen.entry(label).or_default() += 1;
        }
        match made {
            [] => assert!(!is_done || what != "save" && after.all == judge.all, "{at}: {what} was done, and the ledger has nothing of it"),
            [row] if is_done => {
                let note: NoteId = row.path.as_str().parse().unwrap();
                if what == "save" {
                    after.all.insert(note.clone(), It { owner: to, text: text.into(), pinned: false, locked: false, from_job: who == 4 });
                }
                let forgot = (0..after.forgotten.len()).find(|n| after.forgotten.get(*n) != judge.forgotten.get(*n));
                if let Some(of) = undone {
                    let long = if judge.chain(of).0 >= 2 { "a chain of three undos" } else { "a shorter one" };
                    let forgotten = forgot.map(|_| if after.all.contains_key(&note) { "a forgotten one is back" } else { "and forgotten again" });
                    for label in [Some(long), forgotten, Some(&*format!("undo of {}", judge.did[of].what))].into_iter().flatten() {
                        *seen.entry(label.into()).or_default() += 1;
                    }
                }
                let (was, is) = (judge.all.get(&note).cloned(), after.all.get(&note).cloned());
                after.did.push(Did { what, change: row.change, note, was, is, by: who, forgot, is_undone: false, undoes: undone });
                judge = after;
            }
            _ => panic!("{at}: {what}, {trouble}, {answer:?}: {made:?}"),
        }
        let says: Vec<_> = listed.iter().map(|row| (row.change, row.state, row.undoable)).collect();
        let is = |(n, did): (usize, &Did)| if did.is_undone { (did.change, LedgerState::Reverted, false) } else { (did.change, LedgerState::Active, judge.is_on_top(n)) };
        assert_eq!(says, judge.did.iter().enumerate().map(is).collect::<Vec<_>>(), "{at}: {what}, {trouble}");
        assert_eq!(now, judge.all, "{at}: {what}, {trouble}, {answer:?}");
        for (n, whose) in owners().iter().enumerate() {
            for text in TEXTS {
                assert_eq!(may_be_saved(desk.model(), &Whose::Of(whose.clone()), text).is_err(), judge.is_kept_out(n, text), "{at}: {text} for {whose:?}");
            }
        }
        // (a note's version is the newest change of it)
        for (id, note) in rows(&desk) {
            assert_eq!(judge.did.iter().rfind(|did| did.note == *id).map(|did| did.change), Some(note.version), "{at}: {id}");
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
    // (in these all of the below comes. Some of it comes in one of a hundred)
    (30..60).for_each(|seed| in_some_order(seed, &mut seen));
    for it in [
        "a forgotten one is back",
        "and forgotten again",
        "undo, none: done",
        "undo of move",
        "undo of undo",
        "a chain of three undos",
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
        "browser undo: false",
        "job save: true",
        "browser forget: false",
    ] {
        assert!(seen.contains_key(it), "{it} never came: {seen:#?}");
    }
}
/// Minutes: for whoever changes how notes are written.
#[test]
#[ignore = "the same for long: some minutes"]
fn whatever_the_order_for_long() {
    let mut seen = Seen::new();
    (5_000..5_000 + 4 * 240).for_each(|seed| in_some_order(seed, &mut seen));
    println!("{seen:#?}");
    assert!(["undo: Forgotten", "undo: AlreadyExists", "move: AlreadyExists", "job undo: true"].iter().all(|it| seen.contains_key(*it)), "{seen:#?}");
}

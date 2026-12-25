//! Every short run, and everything that can break in the middle of it: complete, and small enough for that.
//!
//! Two changes share a file: [`A`](Does::A) and [`B`](Does::B). Between them are all kinds of parts. A run is up to three of them, of undos and of
//! somebody else's edits. In each of its steps the core can be killed after anything that left it, or between any two changes of the disk.
//! The disk can fail for one call or from there on, and the store can't be written for a while.
//!
//! The judge knows only what whole changes do ([`State`]). It never asks the ledger what happened, but for what is still open, and for the
//! number under which somebody else's edit is in it.

use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use super::*;

const THREADS: usize = 6;

/// What is on the disk, for the judge.
#[derive(Debug, Clone, PartialEq, Eq)]
struct State {
    /// The file that both change.
    a: Option<&'static str>,
    /// The line that a change has put into a file with others in it.
    line: Option<&'static str>,
    has_folder: bool,
    /// Whether the folder is where it was at first.
    is_moved: bool,
}
impl State {
    const FIRST: Self = Self { a: Some("a"), line: None, has_folder: false, is_moved: false };
    fn tree(&self) -> Vec<String> {
        let line = self.line.map_or(String::new(), |line| format!("{line}\n"));
        let mut all = vec![format!("n 644: one\ntwo\n{line}")];
        all.extend(self.a.map(|text| format!("a 644: {text}")));
        if self.has_folder {
            all.extend(["f/new/ 755", "f/new/s/ 755", "f/new/s/y 644: y", "f/new/x 644: x"].map(String::from));
        }
        let folders: &[_] = if self.is_moved { &["to/m/ 755", "to/m/z 644: z"] } else { &["m/ 755", "m/z 644: z"] };
        all.extend(folders.iter().map(|line| line.to_string()));
        all.sort();
        all
    }
    fn is_on(desk: &Desk) -> Vec<String> {
        let mut all = tree(desk);
        // (whoever takes something out of a folder leaves that, also if it is empty. That an undo doesn't is shown in `single`)
        all.retain(|line| !["f/ 755", "to/ 755"].contains(&&**line));
        // (a core that is killed within one act leaves what that was making, or an empty folder that was going: `engine::io::files`)
        all.retain(|line| !line.contains(".tmp-") && !(line.contains(".removing-") && line.ends_with("/ 755")));
        all.sort();
        all
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Does {
    A,
    B,
    /// Of the change that was made last and is in effect.
    UndoLast,
    /// Of the one before that.
    UndoBefore,
    /// Somebody else writes the file that both change.
    Edit,
}
impl Does {
    const ALL: [Self; 5] = [Self::A, Self::B, Self::UndoLast, Self::UndoBefore, Self::Edit];

    /// What it asks for, and what comes of it if that is done.
    fn on(self, now: &State) -> Option<(String, State)> {
        let was = now.a.unwrap_or("-");
        match self {
            // (a text, a line and something new, or that away again)
            Self::A => {
                let line = if now.line == Some("l1") { "l2" } else { "l1" };
                let (old, text) = (now.line.unwrap_or("-"), if now.a == Some("A") { "A2" } else { "A" });
                let folder = "{x=x,s/y=y}";
                let folders = if now.has_folder { format!("{folder}>-") } else { format!("->{folder}") };
                let then = State { a: Some(text), line: Some(line), has_folder: !now.has_folder, ..now.clone() };
                Some((format!("change /w/a:{was}>{text} & /w/n~{old}>{line} & /w/f/new:{folders}"), then))
            }
            // (the file goes, or comes, and something moves)
            Self::B => {
                let (from, to) = if now.is_moved { ("/w/to/m", "/w/m") } else { ("/w/m", "/w/to/m") };
                let a = if now.a.is_some() { None } else { Some("B") };
                Some((format!("change /w/a:{was}>{} & {from}=>{to}", a.unwrap_or("-")), State { a, is_moved: !now.is_moved, ..now.clone() }))
            }
            _ => None,
        }
    }
}
/// Where something goes wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Breaks {
    Nothing,
    /// The core is killed once so many things have left it, and the power may go with it.
    Core(u64, Ends),
    /// The core is killed after so many changes of the disk.
    Disk(usize),
    /// The same on this machine's disk.
    Here(usize),
    /// After so many calls of the disk so many fail.
    Fails(usize, usize),
    /// Nothing can be stored or written once so many jobs have ended, until all is quiet.
    Full(usize),
    /// Whoever asked doesn't want it any more once so many jobs have ended.
    Cancelled(usize),
}

/// A change that the judge knows of: what it left, and what was there before.
#[derive(Debug, Clone)]
struct Made {
    id: ChangeId,
    before: State,
    after: State,
    is_undone: bool,
}
impl Made {
    /// What comes of its undo: each place that it changed is as it was before.
    fn undone(&self, now: &State) -> State {
        fn of<T: Clone + PartialEq>(now: &T, before: &T, after: &T) -> T {
            if before == after { now.clone() } else { before.clone() }
        }
        let (Self { before, after, .. }, now) = (self, now);
        State {
            a: of(&now.a, &before.a, &after.a),
            line: of(&now.line, &before.line, &after.line),
            has_folder: of(&now.has_folder, &before.has_folder, &after.has_folder),
            is_moved: of(&now.is_moved, &before.is_moved, &after.is_moved),
        }
    }
}

struct Run {
    desk: Desk,
    user: Someone,
    now: State,
    made: Vec<Made>,
}
impl Run {
    fn new() -> Self {
        Self::on(Desk::new())
    }
    fn on(mut desk: Desk) -> Self {
        let user = desk.window();
        for (path, text) in [("/w/a", "a"), ("/w/n", "one\ntwo\n"), ("/w/m/z", "z")] {
            puts(&desk, path, text);
        }
        Self { desk, user, now: State::FIRST, made: vec![] }
    }
    /// Whether the fault came at all: with less there is nothing more to try.
    fn step(&mut self, does: Does, breaks: Breaks) -> bool {
        let before = self.now.clone();
        let target = match does {
            Does::UndoLast | Does::UndoBefore => {
                let back = usize::from(does == Does::UndoBefore);
                let Some(made) = self.made.iter().rev().filter(|made| !made.is_undone).nth(back) else { return false };
                Some(made.clone())
            }
            Does::Edit => {
                if self.now.a.is_some() {
                    puts(&self.desk, "/w/a", "theirs");
                    self.now.a = Some("theirs");
                }
                return false;
            }
            Does::A | Does::B => None,
        };
        let there = self.desk.there.clone();
        let files = there.0.borrow().files.clone();
        match breaks {
            Breaks::Core(after, _) => there.0.borrow_mut().lives = Some(after),
            Breaks::Disk(after) => files.dies(after),
            Breaks::Here(after) => there.0.borrow().machine.as_ref().expect("its files are real").1.dies_in_all(after),
            Breaks::Fails(after, times) => files.fails(after, times),
            Breaks::Nothing | Breaks::Full(_) | Breaks::Cancelled(_) => {}
        }
        let (cores, then) = (
            self.desk.cores(),
            match &target {
                Some(made) => made.undone(&before),
                None => does.on(&before).unwrap().1,
            },
        );
        let request = match &target {
            Some(made) => self.desk.asks(&mut self.user, LedgerUndo { what: one(made.id) }),
            None => {
                let (script, root) = (does.on(&before).unwrap().0, machine(&self.desk).unwrap_or_default());
                self.desk.runs(&mut self.user, &script.replace("/w/", &format!("{}/w/", root.display())))
            }
        };
        let mut came = true;
        if let Breaks::Full(jobs) | Breaks::Cancelled(jobs) = breaks {
            for _ in 0..jobs {
                let Some(slot) = there.0.borrow().jobs.keys().next().copied() else {
                    came = false;
                    break;
                };
                self.desk.works_in(slot, false);
                self.desk.later(std::time::Duration::ZERO);
            }
            if matches!(breaks, Breaks::Full(_)) {
                there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
            } else {
                self.desk.asks(&mut self.user, deckhand_protocol::command::desk::RequestCancel { request });
            }
        }
        rests(&mut self.desk);
        let is_dead = there.0.borrow().is_dead;
        if let Breaks::Core(_, how) = breaks {
            came = is_dead;
            if is_dead {
                self.desk.restart(how);
            }
            there.0.borrow_mut().lives = None;
        }
        let was_killed = self.desk.cores() > cores;
        came &= match breaks {
            Breaks::Disk(_) | Breaks::Here(_) => was_killed,
            Breaks::Fails(..) => !files.is_well(),
            _ => true,
        };
        is_well(&self.desk);
        there.0.borrow_mut().trouble = None;
        // (a killed core's client comes back. What it was told before that it may have missed)
        let told = if was_killed {
            self.user = self.desk.window();
            None
        } else {
            let mut told = answered(&mut self.desk, &mut self.user);
            if matches!(breaks, Breaks::Cancelled(_)) {
                told = None;
            }
            told
        };
        // All that can heal does.
        for _ in 0..3 {
            rests(&mut self.desk);
            self.desk.later(crate::limits::BACK_AGAIN);
        }
        rests(&mut self.desk);
        let told = told.or_else(|| answered(&mut self.desk, &mut self.user).filter(|_| !was_killed && !matches!(breaks, Breaks::Cancelled(_))));
        self.judge(does, breaks, target, told, &before, then);
        came
    }
    /// `target`: what is undone.
    fn judge(&mut self, does: Does, breaks: Breaks, target: Option<Made>, told: Option<Result<Final, ErrorCode>>, before: &State, then: State) {
        let there = State::is_on(&self.desk);
        let is = |state: &State| state.tree() == there;
        let rows = changes(&self.desk).iter().map(|(id, row)| format!("{id} {:?} {:?}", row.stands, row.parts)).collect::<Vec<_>>();
        let context = || format!("{does:?}, {breaks:?}, told {told:?}\nbefore {before:?}\nthen {then:?}\nthere {there:?}\n{rows:?}");
        assert!(is(before) || is(&then), "neither done nor not done: {}", context());
        // (an undo that finds something else says so in its answer)
        let is_told = told.as_ref().map(|told| told.as_ref().is_ok_and(|told| target.is_none() || told.clone().read::<LedgerUndo>().unwrap().conflict.is_none()));
        if let Some(is_told) = is_told {
            assert!(is(if is_told { &then } else { before }), "whoever asked was told something else: {}", context());
        }
        // Nothing is open, since nobody else did anything in the middle.
        assert!(!changes(&self.desk).iter().any(|(_, row)| row.is_under_way()), "{}", context());
        if !ledger(&self.desk).unneeded.is_empty() {
            // (what couldn't be cleared is the next core's)
            assert!(matches!(breaks, Breaks::Fails(..) | Breaks::Full(_)), "{}", context());
            self.desk.restart(Ends::Killed);
            rests(&mut self.desk);
            self.user = self.desk.window();
        }
        is_at_rest(&self.desk);
        let is_quiet = breaks == Breaks::Nothing;
        let is_last = target.as_ref().is_some_and(|it| self.made.iter().rfind(|made| !made.is_undone).is_some_and(|made| made.id == it.id));
        if is_quiet && (target.is_none() || is_last && it_is_as_it_left_it(&target, before)) {
            assert_eq!(is_told, Some(true), "nothing is in the way: {}", context());
        }
        // (an undo has found somebody else's edit: that is a change like any other from now on)
        let theirs: Vec<_> = changes(&self.desk).into_iter().filter(|(id, row)| row.is_theirs() && !self.made.iter().any(|made| made.id == *id)).map(|(id, _)| id).collect();
        for id in theirs {
            assert!(there.contains(&"a 644: theirs".into()), "{}", context());
            let ours = target.as_ref().expect("only an undo looks").after.a;
            self.made.push(Made { id, before: State { a: ours, ..before.clone() }, after: before.clone(), is_undone: false });
        }
        if *before == then || !is(&then) {
            return;
        }
        if let Some(target) = target {
            self.made.iter_mut().find(|made| made.id == target.id).unwrap().is_undone = true;
        }
        self.made.push(Made { id: last(&self.desk), before: before.clone(), after: then.clone(), is_undone: false });
        self.now = then;
    }
}
/// Whether each place that it changed is still like that.
fn it_is_as_it_left_it(made: &Option<Made>, now: &State) -> bool {
    let Some(Made { before, after, .. }) = made else { return true };
    (before.a == after.a || now.a == after.a)
        && (before.line == after.line || now.line == after.line)
        && (before.has_folder == after.has_folder || now.has_folder == after.has_folder)
        && (before.is_moved == after.is_moved || now.is_moved == after.is_moved)
}

/// Every run of up to so many steps.
fn all_runs(steps: usize) -> Vec<Vec<Does>> {
    let mut all: Vec<Vec<Does>> = vec![vec![]];
    let mut from = 0;
    for _ in 0..steps {
        let to = all.len();
        for n in from..to {
            all.extend(Does::ALL.map(|does| [&*all[n], &[does]].concat()));
        }
        from = to;
    }
    all.retain(|run| !run.is_empty());
    all
}
/// Does each on some threads. How many there were.
pub(super) fn each<T: Sync>(all: &[T], does: impl Fn(&T) -> usize + Sync) -> usize {
    let (next, count) = (AtomicUsize::new(0), AtomicUsize::new(0));
    std::thread::scope(|scope| {
        for _ in 0..THREADS {
            scope.spawn(|| {
                while let Some(one) = all.get(next.fetch_add(1, Relaxed)) {
                    count.fetch_add(does(one), Relaxed);
                }
            });
        }
    });
    count.into_inner()
}

/// Without anything that breaks: all runs of up to four steps.
#[test]
fn every_short_run_is_a_run_of_whole_changes() {
    let all = all_runs(4);
    let count = each(&all, |run| {
        let mut it = Run::new();
        run.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
        1
    });
    assert_eq!(count, 5 + 25 + 125 + 625);
}

/// The same with one thing that breaks, at every point of the last step.
#[test]
fn whatever_breaks_a_change_is_whole_or_not_there() {
    assert!(breaks_everywhere(2, 4) > 1000);
}
#[test]
#[ignore = "about a minute: before a report"]
fn whatever_breaks_a_change_is_whole_or_not_there_for_long() {
    println!("{} runs with something that breaks", breaks_everywhere(3, 1));
}
/// How many runs of up to so many steps there were. `every`: of all calls of the disk every so many one fails.
fn breaks_everywhere(steps: usize, every: usize) -> usize {
    // (what comes before the last step has its own runs. An edit has nothing that could break)
    let mut all: Vec<_> = all_runs(steps).into_iter().filter(|run| *run.last().unwrap() != Does::Edit).collect();
    // (the first of the undos only finds that somebody else was there)
    all.push(vec![Does::A, Does::Edit, Does::UndoLast, Does::UndoLast]);
    let all: Vec<_> = (0..).zip(all).collect();
    each(&all, |(of, run)| {
        let (last, before) = run.split_last().unwrap();
        let mut count = 0;
        type Kind = fn(usize) -> Breaks;
        let kinds: [(Kind, usize); 7] = [
            (|n| Breaks::Core(n as u64, Ends::Killed), 1),
            (|n| Breaks::Core(n as u64, Ends::PowerCut), 1),
            (Breaks::Disk, 1),
            (|n| Breaks::Fails(n, 1), every),
            (|n| Breaks::Fails(n, usize::MAX / 2), every),
            (Breaks::Full, 1),
            (Breaks::Cancelled, 1),
        ];
        for (kind, every) in kinds {
            // (each run begins at another one)
            for n in (of % every..).step_by(every) {
                let mut it = Run::new();
                before.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
                count += 1;
                if !it.step(*last, kind(n)) {
                    break;
                }
                assert!(n < 2000, "it never ends");
            }
        }
        count
    })
}

/// The same on this machine's disk: the core is killed before each change of it that an act makes. (A file that takes another's place is
/// one such change. What a kill in the middle of that does, `deckhand_files::save` shows.)
#[test]
#[cfg_attr(target_os = "macos", ignore = "on a RAM disk: before a report")]
fn a_killed_core_leaves_whole_changes_on_this_machines_disk() {
    let all: Vec<_> = all_runs(2).into_iter().filter(|run| *run.last().unwrap() != Does::Edit).collect();
    let count = each(&all, |run| {
        let (last, before) = run.split_last().unwrap();
        let mut count = 0;
        loop {
            let folder = tempfile::tempdir().unwrap();
            let mut it = Run::on(Desk::on_this_machine(&folder.path().canonicalize().unwrap()));
            before.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
            if !it.step(*last, Breaks::Here(count)) {
                return count;
            }
            count += 1;
        }
    });
    println!("killed {count} times");
    assert!(count > 200, "{count}");
}

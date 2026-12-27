//! Every short run, and everything that can break in the middle of it: complete, and small enough for that.
//!
//! Two changes share a file: [`A`](Does::A) and [`B`](Does::B). Between them are all kinds of parts. A run is a few of them, of undos and of
//! somebody else's edits. In each of its steps the core can be killed after anything that left it, or between any two changes of the disk.
//! The disk can fail for one call or from there on, and the store can't be written for a while.
//!
//! The judge knows only what whole changes do ([`State`]). It never asks the ledger what happened, but for what is still open, and for the
//! number under which somebody else's edit is in it.

use std::{
    cell::Cell,
    rc::Rc,
    sync::atomic::{AtomicUsize, Ordering::Relaxed},
};

use super::*;
use crate::{
    engine::testing::{There, disk::Disk},
    ledger::{Came, Stands},
};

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
    /// Enough for every chain of undos.
    const UNDOS: [Self; 3] = [Self::A, Self::UndoLast, Self::UndoBefore];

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
    /// The power goes after so many.
    Power(usize),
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
            Breaks::Power(after) => {
                files.dies(after);
                there.0.borrow_mut().loses_power = true;
            }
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
            Breaks::Disk(_) | Breaks::Power(_) | Breaks::Here(_) => was_killed,
            Breaks::Fails(..) => !files.is_well(),
            _ => true,
        };
        is_well(&self.desk);
        (there.0.borrow_mut().trouble, there.0.borrow_mut().loses_power) = (None, false);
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

/// Every run of up to so many of these steps. (An undo with nothing before it does nothing, so whatever begins with one is a shorter run.)
fn all_runs(of: &[Does], steps: usize) -> Vec<Vec<Does>> {
    let mut all: Vec<Vec<Does>> = vec![vec![]];
    let mut from = 0;
    for _ in 0..steps {
        let to = all.len();
        for n in from..to {
            all.extend(of.iter().map(|does| [&*all[n], &[*does]].concat()).collect::<Vec<_>>());
        }
        from = to;
    }
    all.retain(|run| run.first().is_some_and(|does| ![Does::UndoLast, Does::UndoBefore].contains(does)));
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

/// Without anything that breaks: all runs of up to four steps. Those of one kind of change and its undos are longer: how far back a chain
/// of undos reaches shows only in what was undone before it began, and so not in less than six. (Each step is judged, so the shorter
/// runs are the beginnings of these.)
#[test]
fn every_short_run_is_a_run_of_whole_changes() {
    let whole = |of: &[Does], steps| all_runs(of, steps).into_iter().filter(move |run| run.len() == steps).collect::<Vec<_>>();
    let all = [whole(&Does::ALL, 4), whole(&Does::UNDOS, 6)].concat();
    let count = each(&all, |run| {
        let mut it = Run::new();
        run.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
        1
    });
    assert_eq!(count, 3 * 5 * 5 * 5 + 3 * 3 * 3 * 3 * 3);
}

/// The same with one thing that breaks, at every point of the last step, or at every fourth by day.
#[test]
fn whatever_breaks_a_change_is_whole_or_not_there() {
    assert!(breaks_everywhere(2, 4) > 500);
}
#[test]
#[ignore = "the same for long: about a minute, before a report"]
fn whatever_breaks_a_change_is_whole_or_not_there_for_long() {
    println!("{} runs with something that breaks", breaks_everywhere(3, 1));
}
/// How many runs of up to so many steps there were. `every`: something breaks at every so many points of the last one, each run beginning
/// at another one, and of the calls of the disk every so many times as many fail.
fn breaks_everywhere(steps: usize, every: usize) -> usize {
    // (what comes before the last step has its own runs. An edit has nothing that could break)
    let mut all: Vec<_> = all_runs(&Does::ALL, steps).into_iter().filter(|run| *run.last().unwrap() != Does::Edit).collect();
    // (the first of the undos only finds that somebody else was there)
    all.push(vec![Does::A, Does::Edit, Does::UndoLast, Does::UndoLast]);
    let all: Vec<_> = (0..).zip(all).collect();
    each(&all, |(of, run)| {
        let (last, before) = run.split_last().unwrap();
        let mut count = 0;
        type Kind = fn(usize) -> Breaks;
        let kinds: [(Kind, usize); 8] = [
            (|n| Breaks::Core(n as u64, Ends::Killed), every),
            (|n| Breaks::Core(n as u64, Ends::PowerCut), every),
            (Breaks::Disk, every),
            (Breaks::Power, every),
            (|n| Breaks::Fails(n, 1), every * every),
            (|n| Breaks::Fails(n, usize::MAX / 2), every * every),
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

/// **No place is touched before the drive knows of it.** Whenever the power goes, between any two calls of the disk, there is a row on the
/// drive for each place that isn't as it was, and it says that the part has begun. Of at most one it says no more than that.
#[test]
fn nothing_is_touched_that_the_drive_doesnt_know_of() {
    let all: Vec<_> = all_runs(&Does::ALL, 3).into_iter().filter(|run| *run.last().unwrap() != Does::Edit).collect();
    let count = each(&all, |run| {
        let (last, before) = run.split_last().unwrap();
        let mut count = 0;
        // (with a call that fails the way back is among them)
        for breaks in [Breaks::Nothing].into_iter().chain((run.len()..).step_by(23).map(|n| Breaks::Fails(n, 1))) {
            let mut it = Run::new();
            before.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
            let (there, seen) = (it.desk.there.clone(), Rc::new(Cell::new(0)));
            let files = there.0.borrow().files.clone();
            watches(&files, &there, &Rc::new(Texts::on(&files)), &seen);
            if !it.step(*last, breaks) && breaks != Breaks::Nothing {
                break;
            }
            count += seen.get();
        }
        count
    });
    assert!(count > 10_000, "{count}");
}
/// All that is in `/w`, by its place.
#[derive(PartialEq)]
struct Texts(BTreeMap<String, String>);
impl Texts {
    fn on(files: &Disk) -> Self {
        let its = files.all().into_iter().filter(|(at, ..)| at.starts_with("/w"));
        Self(its.map(|(at, is, text)| (at.to_string_lossy().into_owned(), format!("{:?} {text:?}", is.kind))).collect())
    }
    /// `None`: nothing was there.
    fn is_folder(&self, at: &str) -> Option<bool> {
        self.0.get(at).map(|is| is.starts_with("Folder"))
    }
    fn differ(&self, other: &Self) -> BTreeSet<String> {
        let differs = |at: &&String| self.0.get(*at) != other.0.get(*at);
        self.0.keys().chain(other.0.keys()).filter(differs).cloned().collect()
    }
}
/// Looks before each call of the disk. `seen`: how often anything was touched.
fn watches(files: &Disk, there: &There, before: &Rc<Texts>, seen: &Rc<Cell<usize>>) {
    let (there, before, seen) = (there.clone(), before.clone(), seen.clone());
    files.at_call(0, move |files| {
        let touched = before.differ(&Texts::on(files));
        if !touched.is_empty() {
            seen.set(seen.get() + 1);
            let rows: Vec<Row> = there.0.borrow().on_drive.iter().filter(|((table, _), _)| table == "changes").map(|(_, row)| serde_json::from_str(row).unwrap()).collect();
            // (once it is done all of it is touched, and only the ledger's own goes)
            let begun = |row: &Row, n: u32| row.stands == Stands::Done || row.came().any(|(its, _)| its == n);
            let its = rows.iter().flat_map(|row| (0..).zip(&row.parts).filter(|(n, _)| begun(row, *n)).map(|(_, part)| part));
            let places: Vec<_> = its.flat_map(|part| part.places().chain(part.folders())).map(|at| at.path().to_str().unwrap().to_string()).collect();
            // (an empty folder above one comes with it, or goes)
            let is_above = |at: &str| Texts::is_folder(&before, at) != Some(false) && places.iter().any(|place| place.strip_prefix(at).is_some_and(|rest| rest.starts_with('/')));
            for at in touched {
                // (in it, or beside it, by a name that only an act knows)
                let is_its = |place: &String| {
                    at.strip_prefix(place.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with(['/', '.'])) || at.split_once("/.tmp-").is_some_and(|(folder, _)| place.starts_with(folder))
                };
                assert!(places.iter().any(is_its) || is_above(&at), "{at} was touched, and the drive knows only of {places:?}");
            }
            let unsure = rows.iter().flat_map(Row::came).filter(|(_, came)| **came == Came::Begun).count();
            assert!(unsure <= 1, "nobody knows of {unsure} parts how far they are");
        }
        watches(files, &there, &before, &seen);
    });
}

/// The same on this machine's disk: the core is killed before each change of it that an act makes. (A file that takes another's place is
/// one such change. What a kill in the middle of that does, `deckhand_files::save` shows.) By day before every other one.
#[test]
#[cfg_attr(target_os = "macos", ignore = "needs: a RAM disk, before a report")]
fn a_killed_core_leaves_whole_changes_on_this_machines_disk() {
    assert!(is_killed_here(2) > 75);
}
#[test]
#[cfg(not(target_os = "macos"))]
#[ignore = "the same for long: before every change of the disk"]
fn a_killed_core_leaves_whole_changes_on_this_machines_disk_for_long() {
    assert!(is_killed_here(1) > 150);
}
/// How often it was killed. `every`: before every so many changes of the disk, each run beginning at another one.
fn is_killed_here(every: usize) -> usize {
    let all: Vec<_> = (0..).zip(all_runs(&Does::ALL, 2).into_iter().filter(|run| *run.last().unwrap() != Does::Edit)).collect();
    each(&all, |(of, run)| {
        let (last, before) = run.split_last().unwrap();
        for (count, after) in (of % every..).step_by(every).enumerate() {
            let folder = tempfile::tempdir().unwrap();
            let mut it = Run::on(Desk::on_this_machine(&folder.path().canonicalize().unwrap()));
            before.iter().for_each(|does| _ = it.step(*does, Breaks::Nothing));
            if !it.step(*last, Breaks::Here(after)) {
                return count;
            }
        }
        unreachable!("it ends")
    })
}

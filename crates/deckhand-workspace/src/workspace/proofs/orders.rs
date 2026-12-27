//! Every short history of a project, held against a few lines that say what should be; and how long a list of many takes.

use std::time::Instant;

use deckhand_protocol::message::{ClientMessage, write};

use super::*;
use crate::engine::io::Event;

const FOLDER: &str = "/w/site";

#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    /// The folder goes, or comes back. Nobody is told.
    Folder,
    /// The first conversation there, or its last is deleted. Then all are read.
    Talk,
    Scan,
    Add,
    Rename,
    Hide,
    Forget,
    Restart,
}
const ALL: [Does; 8] = [Does::Folder, Does::Talk, Does::Scan, Does::Add, Does::Rename, Does::Hide, Does::Forget, Does::Restart];

/// What should be. It knows of one folder, and nothing of how the core does it.
#[derive(Debug, Clone, Default)]
struct Should {
    there: bool,
    talks: bool,
    /// Whether it was there when somebody last looked.
    seen_there: bool,
    row: Option<Row>,
}
#[derive(Debug, Clone, Copy)]
struct Row {
    id: ProjectId,
    by_hand: bool,
    named: bool,
    hidden: bool,
    forgotten: bool,
}
impl Row {
    fn is_wanted(self) -> bool {
        self.by_hand || self.named || self.hidden
    }
}
impl Should {
    fn looks(&mut self) {
        self.seen_there = self.there;
        if let Some(row) = &mut self.row {
            row.forgotten &= !self.there;
        }
    }
    fn is_listed(&self) -> bool {
        self.row.is_some_and(|row| !row.forgotten && (self.seen_there || row.is_wanted()))
    }
}

/// Does it to both, and looks whether they are the same.
fn step(desk: &mut Desk, window: &mut Someone, should: &mut Should, last_id: &mut u64, does_it: Does) {
    let id = |desk: &Desk| super::super::project_at(desk.model(), &place(FOLDER));
    match does_it {
        Does::Folder => {
            should.there = !should.there;
            if should.there { files(desk).folder(FOLDER) } else { files(desk).delete(FOLDER) }
        }
        Does::Talk | Does::Scan => {
            should.talks ^= does_it == Does::Talk;
            talked(desk, if should.talks { &[FOLDER] } else { &[] });
            should.looks();
            if should.row.is_some_and(|row| !should.talks && !row.is_wanted()) {
                should.row = None;
            } else if should.row.is_none() && should.talks && should.there {
                should.row = id(desk).map(|id| Row { id, by_hand: false, named: false, hidden: false, forgotten: false });
                assert!(should.row.is_some(), "it is found");
            }
        }
        Does::Add => {
            let added = adds(desk, window, FOLDER);
            // (one that is forgotten, too)
            if !should.there && !should.is_listed() {
                assert_eq!(added, Err(ErrorCode::NotFound));
                return;
            }
            let before = should.row.unwrap_or(Row { id: added.unwrap(), by_hand: true, named: false, hidden: false, forgotten: false });
            should.looks();
            should.row = Some(Row { by_hand: true, hidden: false, forgotten: false, ..before });
        }
        Does::Rename => {
            // (nobody names one that isn't in the list)
            let is_listed = should.is_listed();
            if let Some(row) = &mut should.row {
                let named = does(desk, window, ProjectRename { project: row.id, name: Line::new("Shop").unwrap() });
                assert_eq!(named.is_ok(), is_listed);
                row.named |= is_listed;
            }
        }
        Does::Hide => {
            let is_listed = should.is_listed();
            if let Some(row) = &mut should.row {
                desk.does(|cx| assert_eq!(super::super::hide(cx, row.id, !row.hidden).is_ok(), is_listed));
                row.hidden ^= is_listed;
            }
        }
        Does::Forget => {
            desk.does(|cx| drop(super::super::forget_missing(cx, None)));
            if let Some(row) = &mut should.row {
                row.forgotten |= !should.seen_there;
            }
        }
        Does::Restart => {
            desk.restart(Ends::Killed);
            looks(desk);
            *window = desk.window();
            looks(desk);
            should.looks();
        }
    }
    let row = should.row;
    assert_eq!(id(desk), row.map(|row| row.id), "the same id, or none");
    if let Some(row) = row {
        assert!(row.id.local.get() >= *last_id, "an id is never given again");
        *last_id = row.id.local.get();
    }
    let listed = rows(desk);
    assert_eq!(listed.len(), usize::from(should.is_listed()));
    if let ([it], Some(row)) = (&listed[..], row) {
        assert_eq!((it.name.as_str(), it.hidden, it.missing), (if row.named { "Shop" } else { "site" }, row.hidden, !should.seen_there));
    }
}

/// Every history of so many steps that begins with this one, after these.
fn every_history(before: &[Does], first: Does, steps: u32) -> [usize; 3] {
    // how many, how many with a row at the end, and with one that is listed again after it was forgotten
    let mut seen = [0; 3];
    for n in 0..ALL.len().pow(steps - 1) {
        let history: Vec<_> = before.iter().copied().chain([first]).chain((0..steps - 1).map(|k| ALL[n / ALL.len().pow(k) % ALL.len()])).collect();
        let mut desk = Desk::new();
        files(&desk).folder(FOLDER);
        let mut window = desk.window();
        let (mut should, mut last_id) = (Should { there: true, ..Should::default() }, 0);
        // (whatever goes wrong says after which steps)
        let mut done = Told(vec![]);
        let mut was_forgotten = false;
        for does_it in history {
            done.0.push(does_it);
            step(&mut desk, &mut window, &mut should, &mut last_id, does_it);
            was_forgotten |= should.row.is_some_and(|row| row.forgotten);
        }
        seen[0] += 1;
        seen[1] += usize::from(should.row.is_some());
        seen[2] += usize::from(was_forgotten && should.is_listed());
    }
    seen
}
struct Told(Vec<Does>);
impl Drop for Told {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("after {:?}", self.0);
        }
    }
}
fn every_history_of(before: &[Does], steps: u32) {
    let seen = std::thread::scope(|scope| {
        let threads = ALL.map(|first| scope.spawn(move || every_history(before, first, steps)));
        threads.map(|thread| thread.join().unwrap()).into_iter().fold([0; 3], |all, some| std::array::from_fn(|n| all[n] + some[n]))
    });
    println!("after {before:?}, {} histories: {} with a project at the end, {} listed again after it was forgotten", seen[0], seen[1], seen[2]);
    assert!(seen[0] == ALL.len().pow(steps) && seen[1] > 0 && (seen[2] > 0 || before.is_empty()));
}
/// It has to be there again before anything brings it back: from nothing that takes six steps.
const FORGOTTEN: [Does; 4] = [Does::Add, Does::Folder, Does::Scan, Does::Forget];
#[test]
fn in_every_short_history_a_project_stays_the_one_that_it_is() {
    every_history_of(&[], 3);
    every_history_of(&FORGOTTEN, 3);
}
#[test]
#[ignore = "the same for long: with two steps more, half a minute"]
fn in_every_history_of_five_steps_too() {
    every_history_of(&[], 5);
    every_history_of(&FORGOTTEN, 4);
}

/// `cargo nextest run --release --run-ignored only --no-capture -p deckhand-workspace how_long_a_list_of_many_takes`: with 1,000
/// projects, a third of them repositories and the rest in groups, from a command that names one of them anew until the window has
/// its changed row.
#[test]
#[ignore = "measures: says something only for an optimized build on a quiet machine"]
fn how_long_a_list_of_many_takes() {
    let mut desk = Desk::new();
    let folder = |n: usize| if n.is_multiple_of(3) { format!("/w/g{:02}/p{n:04}", n / 30) } else { format!("/w/g{:02}/s/p{n:04}", n / 30) };
    let folders: Vec<_> = (0..1_000).map(folder).collect();
    for (n, folder) in folders.iter().enumerate() {
        if n.is_multiple_of(3) { repository(&files(&desk), folder, &[]) } else { files(&desk).folder(folder) }
    }
    let began = Instant::now();
    talked(&mut desk, &folders.iter().map(String::as_str).collect::<Vec<_>>());
    println!("found in {} ms, with this test's own disk", began.elapsed().as_millis());
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Projects]);
    let ids: Vec<_> = rows(&desk).into_iter().map(|row| row.project).collect();
    assert_eq!(ids.len(), 1_000);
    let mut times = vec![];
    for (n, project) in ids.iter().enumerate().take(500) {
        let command = ProjectRename { project: *project, name: Line::new(format!("n{n}")).unwrap() };
        let (link, bytes) = (window.link, write(&ClientMessage::Command(window.request(command))));
        let began = Instant::now();
        desk.core.turn(Event::Said { link, bytes }).unwrap();
        times.push(began.elapsed().as_nanos() as u64 / 1_000);
        assert_eq!(desk.answer(&mut window), Heard::Done);
        let seen = &window.views.views().projects.as_ref().unwrap().0[project];
        assert_eq!(seen.name.as_str(), format!("n{n}"), "it came with the change");
    }
    times.sort_unstable();
    let (fastest, half, most) = (times[0], times[times.len() / 2], times[times.len() * 99 / 100]);
    let view = || {
        let began = Instant::now();
        assert_eq!(rows(&desk).len(), 1_000);
        began.elapsed().as_micros()
    };
    let view = (0..200).map(|_| view()).min().unwrap();
    println!("1,000 projects: a change and the view after it {half} \u{b5}s (the fastest {fastest}, 99 of 100 within {most}), the view alone at best {view} \u{b5}s");
    assert!(half < 2_000);
}

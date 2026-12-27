//! Workers look while somebody changes the disk, what they saw comes in any order, and some of it can't be read for a while. Beside the
//! core stands what really was there, which knows nothing of how the core finds out.

use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
};

use proptest::{
    collection::vec,
    prelude::*,
    test_runner::{RngAlgorithm, TestRng, TestRunner},
};

use deckhand_protocol::id::RequestId;

use super::{super::Reading, *};
use crate::engine::{
    io::{Event, Slot, files::Id},
    testing::a_worker,
};
use crate::workspace::Workspace;

/// Those that have looked and haven't said it yet.
pub(super) type Looked = Vec<(Slot, Result<Box<dyn Any + Send>, Refusal>)>;

/// One of the jobs that run looks at the disk as it is now.
pub(super) fn runs(desk: &Desk, disk: &Disk, looked: &mut Looked, which: usize) {
    let mut world = desk.there.0.borrow_mut();
    let slots: Vec<_> = world.jobs.keys().copied().collect();
    if slots.is_empty() {
        return;
    }
    let slot = slots[which % slots.len()];
    let job = world.jobs.remove(&slot).expect("it runs");
    world.cancelled.remove(&slot);
    drop(world);
    looked.push((slot, job.run(&mut a_worker(disk.files()))));
}
pub(super) fn comes(desk: &mut Desk, looked: &mut Looked, which: usize) {
    if !looked.is_empty() {
        let (slot, made) = looked.remove(which % looked.len());
        desk.turn(Event::Done { slot, made });
    }
}
/// How each request ended that has an end by now.
fn ends(desk: &mut Desk, who: &mut Someone) -> Vec<(RequestId, Final)> {
    let end = |message| match message {
        CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { id, answer, .. }) => Some((id, answer)),
        _ => None,
    };
    desk.hears(who).into_iter().filter_map(end).collect()
}

// ---- the list of projects

const N: usize = 3;
fn site(n: usize) -> String {
    format!("/w/{n}/site")
}
/// A folder of a conversation as it is named there: by its own path, or by a link.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Named {
    Site(usize),
    Link(usize),
}
impl Named {
    fn path(self) -> String {
        match self {
            Self::Site(n) => site(n),
            Self::Link(n) => format!("/links/{n}"),
        }
    }
    /// Which site it leads to, if the links do so.
    fn leads(self, links: &[usize; N]) -> usize {
        match self {
            Self::Site(n) => n,
            Self::Link(n) => links[n],
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Does {
    /// A new folder, or none any more.
    Makes(usize),
    Deletes(usize),
    /// If both are there, each has the other's place.
    Moves(usize, usize),
    /// This link leads there from now on.
    Links(usize, usize),
    /// What is in this one's folder can't be read any more, or again. The last is the one with the links.
    Locks(usize),
    /// Somebody talks there. Deckhand hears of it.
    Talks(Named),
    /// All conversations by one of the names that there are now are deleted. Nobody says so.
    Ends(usize),
    /// Somebody begins to read all conversations.
    Reads,
    /// One of those is through with it, or gives up (`false`).
    Tells(usize, bool),
    Names(usize),
    Rescans,
    Runs(usize),
    Comes(usize),
    Later,
    /// Nobody waits any longer for any that runs.
    TooLate,
    Restarts,
}
fn a_step() -> impl Strategy<Value = Does> {
    let n = || 0..N;
    let named = || prop_oneof![(0..N).prop_map(Named::Site), (0..N).prop_map(Named::Link)];
    prop_oneof![
        3 => n().prop_map(Does::Makes),
        2 => n().prop_map(Does::Deletes),
        3 => (n(), n()).prop_map(|(from, to)| Does::Moves(from, to)),
        3 => (n(), n()).prop_map(|(link, to)| Does::Links(link, to)),
        3 => (0..=N).prop_map(Does::Locks),
        5 => named().prop_map(Does::Talks),
        3 => (0..2 * N).prop_map(Does::Ends),
        3 => Just(Does::Reads),
        4 => (0..2_usize, prop::bool::weighted(0.8)).prop_map(|(which, whole)| Does::Tells(which, whole)),
        1 => n().prop_map(Does::Names),
        2 => Just(Does::Rescans),
        8 => (0..8_usize).prop_map(Does::Runs),
        8 => (0..8_usize).prop_map(Does::Comes),
        1 => Just(Does::Later),
        1 => Just(Does::TooLate),
        1 => Just(Does::Restarts),
    ]
}

/// What Deckhand was told of a conversation: when, and in which very folder its name has led all the time since.
type Told = BTreeMap<Named, (usize, Option<Id>)>;
/// The core, and beside it what really is on the disk: it knows nothing of how the core finds out.
struct World {
    desk: Desk,
    disk: Disk,
    window: Someone,
    looked: Looked,
    asked: Vec<RequestId>,
    now: usize,
    /// Which very folder is in each place.
    folders: [Option<Id>; N],
    links: [usize; N],
    locked: [bool; N + 1],
    talks: BTreeSet<Named>,
    told: Told,
    /// When the last reading of all began that counts, and those that go on, with what they have read.
    whole: Option<usize>,
    reads: Vec<(usize, Reading, Told)>,
    /// What the user named, and how.
    names: BTreeMap<ProjectId, String>,
    /// Where each project was, and which very folder that is.
    projects: BTreeMap<ProjectId, (Place, Option<Id>)>,
    /// When nobody could last see anything in each place.
    unseen: [usize; N],
    /// How often a worker came too late, a reading was overtaken, somebody came after another who had looked later, and a project went.
    seen_that: [usize; 4],
}
impl World {
    /// Each folder is there, but for the last, and so is a link to each.
    fn new() -> Self {
        let mut desk = Desk::new();
        let disk = files(&desk);
        for n in 0..N {
            disk.folder(format!("/w/{n}"));
            disk.link(Named::Link(n).path(), site(n));
        }
        let mut window = desk.window();
        looks(&mut desk);
        ends(&mut desk, &mut window);
        let (folders, links, locked) = ([None; N], std::array::from_fn(|n| n), [false; N + 1]);
        let (talks, told, reads, looked, asked) = (BTreeSet::new(), Told::new(), vec![], vec![], vec![]);
        let (names, projects) = (BTreeMap::new(), BTreeMap::new());
        let mut it = Self { desk, disk, window, looked, asked, now: 0, folders, links, locked, talks, told, whole: None, reads, names, projects, unseen: [0; N], seen_that: [0; 4] };
        (0..N - 1).for_each(|n| it.does(Does::Makes(n)));
        it
    }
    fn is(&self, name: Named) -> Option<Id> {
        self.folders[name.leads(&self.links)]
    }
    fn seen(names: &Told) -> Vec<Seen> {
        names.keys().map(|name| seen_at(&name.path(), 5)).collect()
    }
    fn does(&mut self, step: Does) {
        self.now += 1;
        match step {
            Does::Makes(n) if self.folders[n].is_none() => {
                self.disk.folder(site(n));
                self.folders[n] = Some(self.disk.about(site(n)).expect("just made").id);
            }
            Does::Deletes(n) if self.folders[n].is_some() => {
                self.disk.delete(site(n));
                self.folders[n] = None;
            }
            Does::Moves(from, to) if self.folders[from].is_some() && from != to => {
                if self.folders[to].is_some() {
                    self.disk.rename(site(to), "/w/between");
                }
                self.disk.rename(site(from), site(to));
                if self.folders[to].is_some() {
                    self.disk.rename("/w/between", site(from));
                }
                self.folders.swap(from, to);
            }
            Does::Makes(_) | Does::Deletes(_) | Does::Moves(..) => {}
            Does::Links(link, to) => {
                let name = Named::Link(link);
                self.disk.delete(name.path());
                self.disk.link(name.path(), site(to));
                self.links[link] = to;
            }
            Does::Locks(n) => self.locks(n, !self.locked[n]),
            Does::Talks(name) => {
                self.talks.insert(name);
                self.told.insert(name, (self.now, self.is(name)));
                // (there is room for only so many looks)
                self.desk.does(|cx| drop(seen(cx, vec![seen_at(&name.path(), 5)], false)));
            }
            Does::Ends(which) => {
                if let Some(name) = self.talks.iter().nth(which % self.talks.len().max(1)).copied() {
                    self.talks.remove(&name);
                }
            }
            Does::Reads => {
                let read = self.talks.iter().map(|name| (*name, (self.now, self.is(*name)))).collect();
                let mut reading = None;
                self.desk.does(|cx| reading = Some(super::super::reads(cx)));
                self.reads.push((self.now, reading.expect("it was done"), read));
            }
            Does::Tells(which, whole) => self.tells(which, whole),
            Does::Names(n) => {
                // (nobody names one that isn't in the list)
                let workspace = &self.desk.model()[Workspace];
                if let Some(id) = workspace.project_at(&place(&site(n))).filter(|id| workspace.listed(*id).is_ok()) {
                    let name = format!("named {n}");
                    self.desk.does(|cx| super::super::projects::change(cx, id, |it| it.name = Line::new(&*name).ok()).unwrap());
                    self.names.insert(id, name);
                }
            }
            Does::Rescans => {
                let asked = self.desk.asks(&mut self.window, ProjectRescan {});
                self.asked.push(asked);
            }
            Does::Runs(which) => runs(&self.desk, &self.disk, &mut self.looked, which),
            Does::Comes(which) => {
                self.seen_that[2] += usize::from(!self.looked.is_empty() && which % self.looked.len() > 0);
                comes(&mut self.desk, &mut self.looked, which);
            }
            Does::Later => self.desk.later(Duration::from_secs(3)),
            Does::TooLate => {
                self.seen_that[0] += usize::from(!self.looked.is_empty() || !self.desk.there.0.borrow().jobs.is_empty());
                self.desk.later(Duration::from_secs(66));
            }
            Does::Restarts => {
                self.desk.restart(Ends::Killed);
                (self.looked, self.reads, self.asked, self.told, self.whole) = (vec![], vec![], vec![], Told::new(), None);
                self.window = self.desk.window();
            }
        }
        (0..N).filter(|n| self.folders[*n].is_none() || self.locked[*n]).for_each(|n| self.unseen[n] = self.now);
        for told in self.reads.iter_mut().map(|(.., told)| told).chain([&mut self.told]) {
            told.iter_mut().for_each(|(name, (_, leads))| *leads = leads.filter(|is| self.folders[name.leads(&self.links)] == Some(*is)));
        }
        self.checks();
    }
    fn locks(&mut self, n: usize, locked: bool) {
        self.locked[n] = locked;
        let folder = if n == N { "/links".into() } else { format!("/w/{n}") };
        self.disk.mode(folder, if locked { 0 } else { 0o755 });
    }
    fn tells(&mut self, which: usize, whole: bool) {
        if self.reads.is_empty() {
            return;
        }
        let (began, reading, read) = self.reads.remove(which % self.reads.len());
        let (all, end) = (Self::seen(&read), if whole { Ok(()) } else { Err(Refusal::new(ErrorCode::NotReadable, "Not all could be read.")) });
        self.desk.does(|cx| drop(super::super::seen_all(cx, reading, all, end)));
        if self.whole.is_some_and(|last| began < last) {
            self.seen_that[1] += 1;
            return;
        }
        if whole {
            self.whole = Some(began);
            self.told.retain(|_, (told, _)| *told > began);
        }
        for (name, it) in read {
            let last = self.told.entry(name).or_insert(it);
            *last = if last.0 > it.0 { *last } else { it };
        }
    }
    /// Whatever has happened: nobody loses a name, whoever asks hears one answer, and no project's number goes while a conversation leads
    /// to its very folder that did so all the time since it was told.
    fn checks(&mut self) {
        for (id, _) in ends(&mut self.desk, &mut self.window) {
            let at = self.asked.iter().position(|it| *it == id).expect("each is answered once");
            self.asked.remove(at);
        }
        let projects = &self.desk.model()[Workspace].projects;
        for (id, name) in &self.names {
            assert_eq!(projects.get(id).and_then(|it| it.name.as_ref()).map(Line::as_str), Some(&**name), "{id} is lost");
        }
        for (id, (at, was)) in self.projects.iter().filter(|(id, _)| projects.get(id).is_none()) {
            self.seen_that[3] += 1;
            // (it came to the place of another project, which has it now: one of the two goes)
            if projects.iter().any(|(other, it)| self.projects.contains_key(other) && it.is == *was) {
                continue;
            }
            let n = (0..N).find(|n| *at == place(&site(*n))).expect("one of these");
            // (it goes along with its folder only if another one was seen in its place)
            let is_its = |told: usize| self.folders[n] == *was || self.unseen[n] < told;
            let leads: Vec<_> = self.told.iter().filter(|(_, (told, leads))| leads.is_some() && leads == was && is_its(*told)).map(|(name, _)| name).collect();
            assert!(leads.is_empty(), "{id} is gone, and {leads:?} led to its folder all the time");
        }
        self.projects = projects.iter().map(|(id, it)| (*id, (it.folder.clone(), it.is))).collect();
    }
    /// Until nobody has anything left to do.
    fn rests(&mut self, which: usize) {
        for _ in 0..3 {
            while !(self.looked.is_empty() && self.desk.there.0.borrow().jobs.is_empty()) {
                while !self.desk.there.0.borrow().jobs.is_empty() {
                    self.does(Does::Runs(0));
                }
                self.does(Does::Comes(which));
            }
            self.desk.later(Duration::from_secs(2));
        }
    }
    /// The list is what the disk says of all that was told.
    fn is_right(&self) {
        let rows = rows(&self.desk);
        let (named, found): (Vec<_>, Vec<_>) = rows.iter().partition(|row| self.names.contains_key(&row.project));
        assert_eq!(named.len(), self.names.len());
        let leads: BTreeSet<_> = self.told.keys().map(|name| name.leads(&self.links)).filter(|n| self.folders[*n].is_some()).map(site).collect();
        let is_named = |folder: &str| named.iter().any(|row| row.folder.as_str() == folder);
        let found: Vec<_> = found.iter().map(|row| row.folder.to_string()).collect();
        assert_eq!(found.iter().cloned().collect::<BTreeSet<_>>(), leads.into_iter().filter(|folder| !is_named(folder)).collect(), "each folder in which somebody talks, and no other");
        assert_eq!(found.len(), found.iter().collect::<BTreeSet<_>>().len(), "each once");
        for row in named {
            let n = (0..N).find(|n| site(*n) == row.folder.as_str()).unwrap();
            assert_eq!(row.missing, self.folders[n].is_none(), "{row:?}");
        }
    }
    fn ends(mut self, last_first: bool) -> [usize; 4] {
        let which = if last_first { usize::MAX } else { 0 };
        self.rests(which);
        (0..=N).for_each(|n| self.locks(n, false));
        if self.whole.is_none() {
            self.does(Does::Reads);
            self.tells(self.reads.len() - 1, true);
        }
        // Nobody tells anything new. All folders are looked at once more.
        self.desk.does(|cx| folders::looks(cx, None).unwrap());
        self.rests(which);
        self.is_right();
        // Now somebody does, and those come late who began before.
        let is_before = self.reads.len();
        self.does(Does::Reads);
        self.tells(is_before, true);
        while !self.reads.is_empty() {
            self.tells(0, true);
        }
        self.rests(which);
        self.is_right();
        assert!(self.told.keys().eq(self.talks.iter()));
        let now = rows(&self.desk);
        self.desk.does(|cx| folders::looks(cx, None).unwrap());
        self.rests(which);
        assert_eq!(rows(&self.desk), now, "whoever looks once more finds nothing else");
        assert!(self.asked.is_empty(), "whoever asked hears of it");
        self.seen_that
    }
}
#[test]
fn whatever_happens_while_workers_look_the_list_is_right_in_the_end() {
    whatever_happens(50, 3, true);
}
#[test]
#[ignore = "the same for long: many more of them"]
fn whatever_happens_while_workers_look_the_list_is_right_for_long() {
    whatever_happens(3_000, 200, false);
}
/// `least`: how often each thing has to come up.
fn whatever_happens(cases: u32, least: usize, fixed: bool) {
    let seen_that = std::cell::Cell::new([0; 4]);
    let config = ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases) };
    let mut runner = if fixed { TestRunner::new_with_rng(config, TestRng::deterministic_rng(RngAlgorithm::ChaCha)) } else { TestRunner::new(config) };
    let ran = runner.run(&vec(a_step(), 1..60), |steps| {
        let mut world = World::new();
        steps.iter().for_each(|step| world.does(*step));
        let (now, more) = (seen_that.get(), world.ends(steps.len().is_multiple_of(2)));
        seen_that.set(std::array::from_fn(|n| now[n] + more[n]));
        Ok(())
    });
    ran.unwrap_or_else(|why| panic!("{why}"));
    let seen_that = seen_that.get();
    assert!(seen_that.iter().all(|times| *times > least), "it has to come to that: {seen_that:?}");
}

/// Every history of so many steps of two folders and a link, which leads to the first. Somebody talks by that and in the second.
fn every_history_of(steps: u32) {
    use Named::{Link, Site};
    const ALL: [Does; 13] = [
        Does::Links(0, 0),
        Does::Links(0, 1),
        Does::Locks(N),
        Does::Deletes(0),
        Does::Moves(0, 1),
        Does::Talks(Link(0)),
        Does::Talks(Site(0)),
        Does::Ends(0),
        Does::Ends(1),
        Does::Reads,
        Does::Tells(0, true),
        Does::Runs(0),
        Does::Comes(usize::MAX),
    ];
    let every = |first: usize| {
        let mut went = 0;
        for n in 0..ALL.len().pow(steps - 1) {
            let history: Vec<_> = std::iter::once(first).chain((0..steps - 1).map(|k| n / ALL.len().pow(k) % ALL.len())).map(|n| ALL[n]).collect();
            let mut world = World::new();
            [Does::Talks(Link(0)), Does::Talks(Site(1))].into_iter().for_each(|step| world.does(step));
            world.rests(0);
            // (whatever goes wrong says after which steps)
            let _said = After(history.clone());
            history.into_iter().for_each(|step| world.does(step));
            went += world.ends(n.is_multiple_of(2))[3];
        }
        went
    };
    let went: usize = std::thread::scope(|scope| {
        let threads: Vec<_> = (0..ALL.len()).map(|first| scope.spawn(move || every(first))).collect();
        threads.into_iter().map(|thread| thread.join().unwrap()).sum()
    });
    assert!(went > 0, "no project ever goes");
}
struct After(Vec<Does>);
impl Drop for After {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("after {:?}", self.0);
        }
    }
}
#[test]
fn in_every_short_history_no_project_goes_that_somebody_talks_in() {
    every_history_of(3);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn in_every_history_of_four_looks_and_readings_too() {
    every_history_of(4);
}

// ---- one by one

/// Somebody looks now, and says it later.
fn sees(desk: &mut Desk, looked: &mut Looked, begins: impl FnOnce(&mut Cx<'_>)) {
    assert!(desk.there.0.borrow().jobs.is_empty());
    desk.does(begins);
    let disk = files(desk);
    runs(desk, &disk, looked, 0);
}
/// The last says it first.
fn come_backwards(desk: &mut Desk, looked: &mut Looked) {
    while !looked.is_empty() {
        comes(desk, looked, looked.len() - 1);
    }
}
#[test]
fn a_name_leads_where_the_later_look_saw_it_lead() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let (mut looked, name) = (vec![], place("/aliases/it"));
    for to in ["/w/old", "/w/new"] {
        disk.folder(to);
        disk.link("/aliases/it", to);
        sees(&mut desk, &mut looked, |cx| seen(cx, vec![seen_at("/aliases/it", 5)], false).unwrap());
        disk.delete("/aliases/it");
    }
    come_backwards(&mut desk, &mut looked);
    assert_eq!(desk.model()[Workspace].real_name(&name), place("/w/new"));
    assert_eq!(rows(&desk).iter().map(|row| row.folder.as_str()).collect::<Vec<_>>(), ["/w/new"]);
}
#[test]
fn a_project_stays_where_the_later_look_saw_its_folder() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let [site] = projects(&mut desk, ["/w/site"]);
    // (a session is in the other folder: so all look there, and it is no project)
    works(&mut desk, 1, "/w/moved", Some(site));
    let mut looked = vec![];
    disk.rename("/w/site", "/w/moved");
    disk.folder("/w/site");
    sees(&mut desk, &mut looked, |cx| seen(cx, vec![], false).unwrap());
    disk.delete("/w/site");
    disk.rename("/w/moved", "/w/site");
    sees(&mut desk, &mut looked, |cx| seen(cx, vec![], false).unwrap());
    come_backwards(&mut desk, &mut looked);
    assert_eq!(super::super::folder_of(desk.model(), site).unwrap(), &place("/w/site"));
}
/// All conversations there were deleted, and somebody has read that. Before it counts, there is a new one, by a name that nobody has
/// looked at yet: it can be any project's.
#[test]
fn a_conversation_by_an_unknown_name_keeps_whatever_it_could_be_of() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.folder("/w/site");
    disk.link("/aliases/it", "/w/site");
    talked(&mut desk, &["/w/site"]);
    let site = super::super::project_at(desk.model(), &place("/w/site"));
    let mut looked = vec![];
    sees(&mut desk, &mut looked, |cx| seen(cx, vec![], true).unwrap());
    sees(&mut desk, &mut looked, |cx| seen(cx, vec![seen_at("/aliases/it", 6)], false).unwrap());
    while !looked.is_empty() {
        comes(&mut desk, &mut looked, 0);
        assert_eq!(super::super::project_at(desk.model(), &place("/w/site")), site);
    }
    // The next reading of all takes it, if nobody talks there any more.
    talked(&mut desk, &[]);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/site")), None);
}
/// Whoever reads all conversations unasked ends no scan that somebody else waits for.
#[test]
fn a_scan_is_ended_by_nobody_else() {
    let mut desk = Desk::new();
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);
    let (disk, mut looked, mut unasked) = (files(&desk), vec![], None);
    desk.does(|cx| unasked = Some(super::super::reads(cx)));
    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    runs(&desk, &disk, &mut looked, 0);
    sees(&mut desk, &mut looked, |cx| super::super::seen_all(cx, unasked.unwrap(), vec![seen_at("/w/site", 5)], Ok(())).unwrap());
    comes(&mut desk, &mut looked, 1);
    assert_eq!(desk.heard(&mut window), []);
    comes(&mut desk, &mut looked, 0);
    assert_eq!(desk.heard(&mut window), [finished(Heard::Done)]);
}
#[test]
fn of_two_choices_that_wait_only_the_last_counts() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix", "/w/new"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    desk.hears(&mut window);
    for path in ["/w/fix", "/w/new"] {
        desk.asks(&mut window, FileTreeSetRoot { base: Some(arg("/w/site")), path: Some(arg(path)) });
        assert_eq!(desk.answer(&mut window), Heard::Pending);
    }
    looks(&mut desk);
    assert_eq!(desk.heard(&mut window), [finished(Heard::Refused(ErrorCode::Stale)), finished(Heard::Done)]);
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &place("/w/site")), &place("/w/new"));
}
#[test]
fn a_look_that_found_no_room_begins_later() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    desk.hears(&mut window);
    // (as many as run and wait at once; the same one twice would be one)
    let (run, wait) = crate::limits::workers(crate::engine::io::Pool::Files);
    desk.does(|cx| (0..run + wait).for_each(|n| folders::look_at(cx, &place(&format!("/w/else/{n}"))).unwrap()));
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    assert_eq!(desk.answer(&mut window), Heard::Pending);
    looks(&mut desk);
    desk.later(Duration::from_secs(2));
    looks(&mut desk);
    assert_eq!(desk.heard(&mut window), [finished(Heard::Done)]);
}
/// Reach is the other way round than the lists: what nobody can tell now stays there, and nobody gets anywhere by it.
#[test]
fn what_nobody_can_tell_now_gives_nothing_and_is_not_forgotten() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix", "/p/far"]);
    projects(&mut desk, ["/w/site", "/p/far"]);
    let mut window = desk.window();
    // From which project, to which checkout of its repository, and what can't be read for a while.
    for (base, to, closed) in [("/w/site", "/w/fix", "/w/site/.git/worktrees/fix"), ("/p/far", "/w/site", "/p")] {
        let now = |desk: &mut Desk, window: &mut Someone, is_closed: bool| {
            desk.later(Duration::from_secs(3));
            let rescan = does(desk, window, ProjectRescan {});
            assert_eq!(rescan.is_err(), is_closed && base.starts_with(closed), "what couldn't be looked at is said");
            desk.later(Duration::from_secs(3));
            let list = lists(desk, window, Some(base)).unwrap();
            let it = &desk.model()[Workspace];
            let gets = it.others_of(desk.model().engine.homes(), &place(base)).any(|it| it.folder == place(to));
            (list.worktrees.iter().any(|it| it.path.as_str() == to), list.problem.is_some(), gets)
        };
        assert_eq!(now(&mut desk, &mut window, false), (true, false, true), "{closed}");
        disk.mode(closed, 0);
        assert_eq!(now(&mut desk, &mut window, true), (true, true, false), "{closed} can't be read");
        disk.mode(closed, 0o755);
        assert_eq!(now(&mut desk, &mut window, false), (true, false, true), "{closed} again");
    }
}

/// (Found by the histories of five steps: whoever added it looked there, and that look took it away.)
#[test]
fn whoever_adds_a_project_that_nobody_else_wants_gets_the_one_that_is_listed() {
    let mut desk = Desk::new();
    files(&desk).folder("/w/site");
    talked(&mut desk, &["/w/site"]);
    let site = super::super::project_at(desk.model(), &place("/w/site")).unwrap();
    desk.does(|cx| super::super::hide(cx, site, true).unwrap());
    talked(&mut desk, &[]);
    desk.does(|cx| super::super::hide(cx, site, false).unwrap());
    let mut window = desk.window();
    assert_eq!(adds(&mut desk, &mut window, "/w/site"), Ok(site));
}

// ---- the second review, R1 to R9

/// An unreadable cached alias is not evidence against another project.
#[test]
fn an_unknown_alias_does_not_prove_whose_conversation_went_away() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.folder("/w/a");
    disk.folder("/w/b");
    disk.link("/aliases/current", "/w/a");
    talked(&mut desk, &["/aliases/current", "/w/b"]);
    let b = super::super::project_at(desk.model(), &place("/w/b")).unwrap();

    disk.delete("/aliases/current");
    disk.link("/aliases/current", "/w/b");
    disk.mode("/aliases", 0);
    talked(&mut desk, &["/aliases/current"]);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/b")), Some(b), "nobody could tell which folder the conversation names");

    disk.mode("/aliases", 0o755);
    talked(&mut desk, &["/aliases/current"]);
    assert_eq!(super::super::project_at(desk.model(), &place("/w/b")), Some(b));
    assert_eq!(super::super::project_at(desk.model(), &place("/w/a")), None);
}

/// Deferred reconciliation must finish.
#[test]
fn a_later_unrelated_conversation_only_defers_a_removal() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.folder("/w/a");
    disk.folder("/w/b");
    talked(&mut desk, &["/w/a"]);
    let mut looked = vec![];

    sees(&mut desk, &mut looked, |cx| seen(cx, vec![], true).unwrap());
    sees(&mut desk, &mut looked, |cx| seen(cx, vec![seen_at("/w/b", 7)], false).unwrap());

    comes(&mut desk, &mut looked, 0);
    assert!(super::super::project_at(desk.model(), &place("/w/a")).is_some());
    comes(&mut desk, &mut looked, 0);

    assert!(super::super::project_at(desk.model(), &place("/w/b")).is_some());
    assert_eq!(super::super::project_at(desk.model(), &place("/w/a")), None, "the later conversation belonged to B, not A");
}

/// Unreadable is not a successful refresh.
#[test]
fn an_unreadable_project_makes_a_manual_rescan_incomplete() {
    let mut desk = Desk::new();
    let [site] = projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    files(&desk).mode("/w", 0);

    let result = does(&mut desk, &mut window, ProjectRescan {});
    assert!(result.is_err(), "the scan could not look at its only project");
    assert_eq!(super::super::project_at(desk.model(), &place("/w/site")), Some(site));
    assert!(!row(&desk, site).missing);

    files(&desk).mode("/w", 0o755);
    does(&mut desk, &mut window, ProjectRescan {}).unwrap();
}

/// An older folder observation must not settle a new list.
#[test]
fn an_older_folder_look_does_not_answer_a_new_worktree_list() {
    let mut desk = Desk::new();
    let [site] = projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.hears(&mut window);

    let mut looked = vec![];
    sees(&mut desk, &mut looked, |cx| {
        let open = OpenIn { folder: place("/w/site"), project: Some(site), alone: false };
        super::super::works_in(cx, SessionId::here(1), Some(open));
    });

    repository(&files(&desk), "/w/site", &["/w/fix"]);
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    assert_eq!(desk.answer(&mut window), Heard::Pending);

    comes(&mut desk, &mut looked, 0);
    assert!(desk.heard(&mut window).is_empty(), "the earlier worker looked before the repository existed");

    looks(&mut desk);
    assert_eq!(desk.answer(&mut window), finished(Heard::Done));
    assert_eq!(lists(&mut desk, &mut window, Some("/w/site")).unwrap().worktrees.len(), 2);
}

/// A failed dispatch must not make an old list fresh.
#[test]
fn failing_to_start_a_read_does_not_make_the_old_list_new() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &[]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.later(Duration::from_secs(3));
    desk.hears(&mut window);
    checkout(&disk, "/w/site", "/w/fix", "fix");

    let (run, wait) = crate::limits::workers(crate::engine::io::Pool::Files);
    desk.does(|cx| {
        for n in 0..run + wait {
            folders::look_at(cx, &place(&format!("/w/else/{n}"))).unwrap();
        }
    });

    for _ in 0..2 {
        desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
        assert_eq!(desk.answer(&mut window), Heard::Pending, "no worker has read the repository since the checkout was added");
    }

    looks(&mut desk);
    desk.later(Duration::from_secs(2));
    looks(&mut desk);
    assert_eq!(desk.heard(&mut window), [finished(Heard::Done), finished(Heard::Done)]);
    let reply = lists(&mut desk, &mut window, Some("/w/site")).unwrap();
    assert!(reply.worktrees.iter().any(|it| it.path.as_str() == "/w/fix"));
}

/// A complete discovery needs only one repository read.
#[test]
fn discovering_a_repository_does_not_ask_for_a_second_read() {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/site", &["/w/fix"]);
    talked(&mut desk, &["/w/site"]);

    assert!(super::super::one_checkout(desk.model(), &place("/w/fix")).is_some());
    assert!(!desk.is_at_work("Looks {"));
    desk.later(Duration::from_secs(3));
    assert!(!desk.is_at_work("Looks {"), "nothing changed and nobody asked again");
}

/// An obsolete registration must not receive another repository's Git facts.
#[test]
fn a_missing_registration_is_not_the_checkout_now_at_its_path() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/a", &["/w/z"]);
    disk.delete("/w/z");
    repository(&disk, "/w/z", &[]);
    projects(&mut desk, ["/w/a", "/w/z"]);
    let mut window = desk.window();
    looks(&mut desk);

    desk.does(|cx| git_says(cx, "/w/z", 3));

    let current = lists(&mut desk, &mut window, Some("/w/z")).unwrap();
    assert_eq!(current.worktrees[0].work, Some(changed(3)));
    let old = lists(&mut desk, &mut window, Some("/w/a")).unwrap();
    let registration = old.worktrees.iter().find(|it| it.path.as_str() == "/w/z").unwrap();
    assert_eq!(registration.work, None);
}

/// The one repository has it on record still, as it was. The other was seen there since.
#[test]
fn what_git_says_is_of_the_repository_that_was_seen_there_last() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/a", &["/w/z"]);
    projects(&mut desk, ["/w/a"]);
    looks(&mut desk);
    disk.rename("/w/z", "/w/was");
    repository(&disk, "/w/z", &[]);
    projects(&mut desk, ["/w/z"]);
    let mut window = desk.window();
    looks(&mut desk);

    desk.does(|cx| git_says(cx, "/w/z", 3));

    assert_eq!(lists(&mut desk, &mut window, Some("/w/z")).unwrap().worktrees[0].work, Some(changed(3)));
}

/// Nobody looked between the two: the record has the same name and place, and the folder is another one.
#[test]
fn a_checkout_that_took_anothers_place_has_nothing_of_what_git_said() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.does(|cx| git_says(cx, "/w/fix", 2));

    disk.delete("/w/fix");
    disk.delete("/w/site/.git/worktrees/fix");
    checkout(&disk, "/w/site", "/w/fix", "fix");
    desk.later(Duration::from_secs(3));
    let list = lists(&mut desk, &mut window, Some("/w/site")).unwrap();

    assert_eq!(list.worktrees.iter().find(|it| it.path.as_str() == "/w/fix").unwrap().work, None);
}

/// Git facts follow a verified checkout move.
#[test]
fn git_facts_go_with_a_checkout_moved_in_its_repository() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/site", &["/w/fix"]);
    projects(&mut desk, ["/w/site"]);
    let mut window = desk.window();
    looks(&mut desk);
    desk.does(|cx| git_says(cx, "/w/fix", 2));

    disk.rename("/w/fix", "/w/moved");
    disk.put("/w/site/.git/worktrees/fix/gitdir", "/w/moved/.git\n");
    desk.later(Duration::from_secs(3));
    let list = lists(&mut desk, &mut window, Some("/w/site")).unwrap();

    let moved = list.worktrees.iter().find(|it| it.path.as_str() == "/w/moved").unwrap();
    assert_eq!(moved.work, Some(changed(2)), "the checkout and its repository are the same ones");
}

/// A returning project cannot still be forgotten as a recent folder.
#[test]
fn a_project_that_returns_takes_its_recent_folder_back() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    let [site] = projects(&mut desk, ["/w/site"]);
    disk.delete("/w/site");
    talked(&mut desk, &[]);
    desk.does(|cx| {
        assert_eq!(super::super::forget_missing(cx, None), [site]);
    });

    repository(&disk, "/w/site", &["/w/fix"]);
    desk.does(|cx| super::super::opened_alone(cx, &place("/w/site")));
    looks(&mut desk);
    talked(&mut desk, &[]);
    assert!(!row(&desk, site).missing);

    let mut window = desk.window();
    shows(&mut desk, &mut window, "/w/site", Some("/w/fix")).unwrap();
    let result = does(&mut desk, &mut window, WorkspaceForget { path: arg("/w/site") });

    assert!(desk.model()[Workspace].recent.get(&place("/w/site")).is_none());
    assert_eq!(super::super::tree_root(desk.model(), &Caller::UserHere {}, &place("/w/site")), &place("/w/fix"));
    assert!(result.is_err(), "the folder belongs to its project again");
}

#[test]
fn even_a_lost_hint_after_the_first_read_is_settled() {
    use crate::engine::io::Where;
    let mut desk = Desk::new();
    let disk = files(&desk);
    disk.put("/w/site/before", "");
    projects(&mut desk, ["/w/site"]);
    looks(&mut desk);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::FileTree]);
    let mut held = vec![];
    runs(&desk, &disk, &mut held, 0);
    assert_eq!(held.len(), 1);
    disk.rename("/w/site/before", "/w/site/after");
    desk.turn(Event::OnDisk(Where::Anywhere));
    comes(&mut desk, &mut held, 0);
    super::trees::lists(&mut desk);
    let seen = super::trees::view(&mut desk, &mut window);
    assert_eq!(seen.tree.rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(), ["after"]);
}

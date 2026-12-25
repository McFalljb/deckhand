//! Workers look while somebody changes the disk, what they saw comes in any order, and some of it can't be read for a while. Beside the
//! core stands what really was there, which knows nothing of how the core finds out.

use std::any::Any;

use proptest::{collection::vec, prelude::*, test_runner::TestRunner};

use deckhand_protocol::id::RequestId;

use super::*;
use crate::engine::{
    io::{Event, Slot},
    testing::a_worker,
};

/// Those that have looked and haven't said it yet.
type Looked = Vec<(Slot, Result<Box<dyn Any + Send>, Refusal>)>;

/// One of the jobs that run looks at the disk as it is now.
fn runs(desk: &Desk, disk: &Disk, looked: &mut Looked, which: usize) {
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
fn comes(desk: &mut Desk, looked: &mut Looked, which: usize) {
    if !looked.is_empty() {
        let (slot, made) = looked.remove(which % looked.len());
        desk.turn(Event::Done { slot, made });
    }
}
/// Until nobody has anything left to do. Whoever came last says it first.
fn rests(desk: &mut Desk, disk: &Disk, looked: &mut Looked) {
    for _ in 0..3 {
        while !(looked.is_empty() && desk.there.0.borrow().jobs.is_empty()) {
            while !desk.there.0.borrow().jobs.is_empty() {
                runs(desk, disk, looked, 0);
            }
            comes(desk, looked, usize::MAX);
        }
        desk.later(Duration::from_secs(2));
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
/// The same folder, as somebody else writes it.
fn alias(n: usize) -> String {
    format!("/aliases/{n}")
}

#[derive(Debug, Clone, Copy)]
enum Does {
    /// A new folder.
    Makes(usize),
    Deletes(usize),
    Moves(usize, usize),
    /// What is in this one's folder can't be read any more, or again. The last is the one with the aliases.
    Locks(usize),
    /// Somebody talks there, by this name or the other. Deckhand hears of it.
    Talks(usize, bool),
    /// All conversations there are deleted. Nobody says so.
    Ends(usize),
    /// Somebody begins to read all conversations, or is through with it.
    Reads,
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
    prop_oneof![
        3 => n().prop_map(Does::Makes),
        2 => n().prop_map(Does::Deletes),
        2 => (n(), n()).prop_map(|(from, to)| Does::Moves(from, to)),
        2 => (0..=N).prop_map(Does::Locks),
        5 => (n(), any::<bool>()).prop_map(|(at, by_alias)| Does::Talks(at, by_alias)),
        2 => n().prop_map(Does::Ends),
        5 => Just(Does::Reads),
        1 => n().prop_map(Does::Names),
        2 => Just(Does::Rescans),
        8 => (0..8_usize).prop_map(Does::Runs),
        8 => (0..8_usize).prop_map(Does::Comes),
        1 => Just(Does::Later),
        1 => Just(Does::TooLate),
        1 => Just(Does::Restarts),
    ]
}

/// What there is.
#[derive(Default)]
struct Truth {
    folders: [bool; N],
    locked: [bool; N + 1],
    talks: std::collections::BTreeSet<(usize, bool)>,
    /// What the user named, and how.
    names: std::collections::BTreeMap<ProjectId, String>,
    /// The project of a folder in which somebody has talked ever since it was found.
    stays: [Option<ProjectId>; N],
    /// Then a project may go with its folder.
    has_moved: bool,
}
impl Truth {
    fn talks_in(&self, n: usize) -> bool {
        self.talks.contains(&(n, false)) || self.talks.contains(&(n, true))
    }
    fn conversations(&self) -> Vec<Seen> {
        self.talks.iter().map(|(n, by_alias)| seen_at(&if *by_alias { alias(*n) } else { site(*n) }, 5)).collect()
    }
}
fn project_of(desk: &Desk, n: usize) -> Option<ProjectId> {
    super::super::project_at(desk.model(), &place(&site(n)))
}

/// How often a worker came too late, one came last, and a reading was overtaken.
fn a_history(steps: &[Does]) -> [usize; 3] {
    let mut desk = Desk::new();
    let disk = files(&desk);
    for n in 0..N {
        disk.folder(format!("/w/{n}"));
        disk.link(alias(n), site(n));
    }
    let mut window = desk.window();
    looks(&mut desk);
    ends(&mut desk, &mut window);
    let (mut truth, mut looked, mut reading, mut asked) = (Truth::default(), Looked::new(), None, vec![]);
    let mut seen_that = [0; 3];
    for step in steps {
        match *step {
            Does::Makes(n) if !truth.folders[n] => {
                disk.folder(site(n));
                truth.folders[n] = true;
            }
            Does::Deletes(n) if truth.folders[n] => {
                disk.delete(site(n));
                truth.folders[n] = false;
            }
            Does::Moves(from, to) if truth.folders[from] && !truth.folders[to] => {
                disk.rename(site(from), site(to));
                (truth.folders[from], truth.folders[to], truth.has_moved) = (false, true, true);
            }
            Does::Makes(_) | Does::Deletes(_) | Does::Moves(..) => {}
            Does::Locks(n) => {
                truth.locked[n] = !truth.locked[n];
                let folder = if n == N { "/aliases".into() } else { format!("/w/{n}") };
                disk.mode(folder, if truth.locked[n] { 0 } else { 0o755 });
            }
            Does::Talks(n, by_alias) => {
                truth.talks.insert((n, by_alias));
                let it = seen_at(&if by_alias { alias(n) } else { site(n) }, 5);
                // (there is room for only so many looks)
                desk.does(|cx| drop(seen(cx, vec![it], false)));
            }
            Does::Ends(n) => {
                truth.talks.retain(|(at, _)| *at != n);
                truth.stays[n] = None;
            }
            Does::Reads => match reading.take() {
                None => desk.does(|cx| reading = Some((super::super::reads(cx), truth.conversations()))),
                Some((since, all)) => desk.does(|cx| drop(super::super::seen_all(cx, since, all, Ok(())))),
            },
            Does::Names(n) => {
                // (nobody names one that isn't in the list)
                if let Some(id) = project_of(&desk, n).filter(|id| desk.model().workspace.listed(*id).is_ok()) {
                    let name = format!("named {n}");
                    desk.does(|cx| super::super::projects::change(cx, id, |it| it.name = Line::new(&*name).ok()).unwrap());
                    truth.names.insert(id, name);
                }
            }
            Does::Rescans => asked.push(desk.asks(&mut window, ProjectRescan {})),
            Does::Runs(which) => runs(&desk, &disk, &mut looked, which),
            Does::Comes(which) => comes(&mut desk, &mut looked, which),
            Does::Later => desk.later(Duration::from_secs(3)),
            Does::TooLate => {
                seen_that[0] += usize::from(!looked.is_empty() || !desk.there.0.borrow().jobs.is_empty());
                desk.later(Duration::from_secs(66));
            }
            Does::Restarts => {
                desk.restart(Ends::Killed);
                (looked, reading, asked) = (vec![], None, vec![]);
                window = desk.window();
            }
        }
        for (id, _) in ends(&mut desk, &mut window) {
            let at = asked.iter().position(|it| *it == id).expect("each is answered once");
            asked.remove(at);
        }
        let projects = &desk.model().workspace.projects;
        for (id, name) in &truth.names {
            assert_eq!(projects.get(id).and_then(|it| it.name.as_ref()).map(Line::as_str), Some(&**name), "{id} is lost");
        }
        for n in 0..N {
            let id = project_of(&desk, n);
            if let Some(stays) = truth.stays[n].filter(|_| !truth.has_moved) {
                assert_eq!(id, Some(stays), "somebody talks in {n} all the time");
            }
            truth.stays[n] = id.filter(|_| truth.talks_in(n));
        }
    }

    // All can be read again. Somebody reads all conversations, and what others saw or read before comes after that, or before it.
    for n in 0..=N {
        disk.mode(if n == N { "/aliases".into() } else { format!("/w/{n}") }, 0o755);
    }
    seen_that[1] += usize::from(!looked.is_empty());
    let is_last_first = steps.len().is_multiple_of(2);
    if is_last_first {
        rests(&mut desk, &disk, &mut vec![]);
    }
    desk.does(|cx| seen(cx, truth.conversations(), true).unwrap());
    if is_last_first {
        runs(&desk, &disk, &mut looked, 0);
        comes(&mut desk, &mut looked, usize::MAX);
    }
    if let Some((since, all)) = reading {
        seen_that[2] += 1;
        desk.does(|cx| super::super::seen_all(cx, since, all, Ok(())).unwrap());
    }
    rests(&mut desk, &disk, &mut looked);
    let answered: Vec<_> = ends(&mut desk, &mut window).into_iter().map(|(id, _)| id).collect();
    assert_eq!(answered.len(), asked.len());
    assert!(asked.iter().all(|id| answered.contains(id)), "whoever asked hears of it once");

    let list = |desk: &Desk| rows(desk).into_iter().map(|row| (row.project, row.folder.to_string(), row.missing)).collect::<Vec<_>>();
    let now = list(&desk);
    let (named, found): (Vec<_>, Vec<_>) = now.iter().partition(|(id, ..)| truth.names.contains_key(id));
    assert_eq!(named.len(), truth.names.len());
    let is_named = |folder: &str| named.iter().any(|(_, at, _)| at == folder);
    let mut found: Vec<_> = found.into_iter().map(|(_, folder, _)| folder.clone()).collect();
    found.sort();
    let expected: Vec<_> = (0..N).filter(|n| truth.folders[*n] && truth.talks_in(*n)).map(site).filter(|folder| !is_named(folder)).collect();
    assert_eq!(found, expected, "each folder in which somebody talks, and no other");
    for (_, folder, missing) in &named {
        let n = (0..N).find(|n| site(*n) == *folder).unwrap();
        assert_eq!(*missing, !truth.folders[n], "{folder}");
    }
    // Whoever looks once more finds nothing else.
    desk.does(|cx| seen(cx, truth.conversations(), true).unwrap());
    rests(&mut desk, &disk, &mut looked);
    assert_eq!(list(&desk), now);
    seen_that
}
/// (`PROPTEST_CASES=20000` tries more than the usual 256.)
#[test]
fn whatever_happens_while_workers_look_the_list_is_right_in_the_end() {
    let seen_that = std::cell::Cell::new([0; 3]);
    let ran = TestRunner::default().run(&vec(a_step(), 1..60), |steps| {
        let (now, more) = (seen_that.get(), a_history(&steps));
        seen_that.set(std::array::from_fn(|n| now[n] + more[n]));
        Ok(())
    });
    ran.unwrap_or_else(|why| panic!("{why}"));
    let [too_late, last, overtaken] = seen_that.get();
    assert!(too_late > 5 && last > 20 && overtaken > 20, "it has to come to that: {too_late} that came too late, {last} that came last, {overtaken} readings that were overtaken");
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
    assert_eq!(desk.model().workspace.real_name(&name), place("/w/new"));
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
        let now = |desk: &mut Desk, window: &mut Someone| {
            desk.later(Duration::from_secs(3));
            does(desk, window, ProjectRescan {}).unwrap();
            desk.later(Duration::from_secs(3));
            let list = lists(desk, window, Some(base)).unwrap();
            let it = &desk.model().workspace;
            let gets = it.others_of(desk.model().engine.homes(), &place(base)).any(|it| it.folder == place(to));
            (list.worktrees.iter().any(|it| it.path.as_str() == to), list.problem.is_some(), gets)
        };
        assert_eq!(now(&mut desk, &mut window), (true, false, true), "{closed}");
        disk.mode(closed, 0);
        assert_eq!(now(&mut desk, &mut window), (true, true, false), "{closed} can't be read");
        disk.mode(closed, 0o755);
        assert_eq!(now(&mut desk, &mut window), (true, false, true), "{closed} again");
    }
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
    assert_eq!(
        super::super::project_at(desk.model(), &place("/w/b")),
        Some(b),
        "nobody could tell which folder the conversation names"
    );

    disk.mode("/aliases", 0o755);
    talked(&mut desk, &["/aliases/current"]);
    assert_eq!(
        super::super::project_at(desk.model(), &place("/w/b")),
        Some(b)
    );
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

    sees(&mut desk, &mut looked, |cx| {
        seen(cx, vec![], true).unwrap()
    });
    sees(&mut desk, &mut looked, |cx| {
        seen(cx, vec![seen_at("/w/b", 7)], false).unwrap()
    });

    comes(&mut desk, &mut looked, 0);
    assert!(super::super::project_at(desk.model(), &place("/w/a")).is_some());
    comes(&mut desk, &mut looked, 0);

    assert!(super::super::project_at(desk.model(), &place("/w/b")).is_some());
    assert_eq!(
        super::super::project_at(desk.model(), &place("/w/a")),
        None,
        "the later conversation belonged to B, not A"
    );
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
    assert_eq!(
        super::super::project_at(desk.model(), &place("/w/site")),
        Some(site)
    );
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
        let open = OpenIn {
            folder: place("/w/site"),
            project: Some(site),
            alone: false,
        };
        super::super::works_in(cx, SessionId::here(1), Some(open));
    });

    repository(&files(&desk), "/w/site", &["/w/fix"]);
    desk.asks(&mut window, WorktreeList { path: Some(arg("/w/site")) });
    assert_eq!(desk.answer(&mut window), Heard::Pending);

    comes(&mut desk, &mut looked, 0);
    assert!(
        desk.heard(&mut window).is_empty(),
        "the earlier worker looked before the repository existed"
    );

    looks(&mut desk);
    assert_eq!(desk.answer(&mut window), finished(Heard::Done));
    assert_eq!(
        lists(&mut desk, &mut window, Some("/w/site")).unwrap().worktrees.len(),
        2
    );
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
        assert_eq!(
            desk.answer(&mut window),
            Heard::Pending,
            "no worker has read the repository since the checkout was added"
        );
    }

    looks(&mut desk);
    desk.later(Duration::from_secs(2));
    looks(&mut desk);
    assert_eq!(
        desk.heard(&mut window),
        [finished(Heard::Done), finished(Heard::Done)]
    );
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
    assert!(
        !desk.is_at_work("Looks {"),
        "nothing changed and nobody asked again"
    );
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
    let registration = old.worktrees.iter()
        .find(|it| it.path.as_str() == "/w/z")
        .unwrap();
    assert_eq!(registration.work, None);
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

    let moved = list.worktrees.iter()
        .find(|it| it.path.as_str() == "/w/moved")
        .unwrap();
    assert_eq!(
        moved.work,
        Some(changed(2)),
        "the checkout and its repository are the same ones"
    );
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
    let result = does(
        &mut desk,
        &mut window,
        WorkspaceForget { path: arg("/w/site") },
    );

    assert!(
        desk.model().workspace.recent.get(&place("/w/site")).is_none()
    );
    assert_eq!(
        super::super::tree_root(
            desk.model(),
            &Caller::UserHere {},
            &place("/w/site")
        ),
        &place("/w/fix")
    );
    assert!(result.is_err(), "the folder belongs to its project again");
}

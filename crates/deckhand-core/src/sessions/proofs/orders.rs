//! The two orders, on purpose not one: that in which things need the user, and that of the left column. Each is a function of what is given to
//! it, so other machines and sessions that nobody reaches are made up here. The cases are v1's (`needing_you_test`, `sidebar_test`).

use std::collections::BTreeSet;

use deckhand_protocol::{command::desk::SortBy, view::SidebarFilter};

use super::{
    super::{
        attention::{Need, One, OneTab, list, next, order},
        sidebar::{Is, Open, Project, fits, open_order, project_order},
    },
    *,
};
use Need::{Answer, Asks, Failed, Unseen, Works};

const UNKNOWN: Option<i64> = None;
/// Each tab with what it needs, and since when.
fn one<const N: usize>(session: u64, tabs: [(u64, Option<Need>, Option<i64>); N]) -> One {
    let tabs = tabs.map(|(id, need, since)| OneTab { tab: tab(id), need, since: since.map(Wall::at) }).into();
    One { session: SessionId::here(session), tabs, keyboard: None, offline: false, atlas: false, visited: Some(session as usize) }
}
fn ids<'a, T>(all: impl IntoIterator<Item = (&'a One, T)>) -> Vec<u64> {
    all.into_iter().map(|(it, _)| it.session.local.get()).collect()
}
fn step(all: &[One], here: Option<u64>, back: bool) -> Option<(u64, u64)> {
    next(all, here.map(SessionId::here), back).map(|(session, tab)| (session.local.get(), tab.local.get()))
}

#[test]
fn what_needs_the_user_comes_by_how_much_and_then_the_longest_first() {
    let all = [
        one(1, [(1, Some(Works), Some(1))]),
        one(2, [(2, Some(Asks), Some(1))]),
        one(3, [(3, Some(Unseen), Some(1))]),
        one(4, [(4, Some(Failed), Some(9))]),
        one(5, [(5, Some(Failed), Some(8))]),
        one(6, [(6, Some(Answer), UNKNOWN)]),
        one(7, [(7, Some(Answer), Some(20)), (70, Some(Failed), Some(1))]),
        one(8, [(8, None, Some(1))]),
        // (since when goes by the tab that needs them most, and of several such by the one that does for longest)
        one(9, [(9, Some(Answer), Some(30)), (90, Some(Answer), Some(10)), (91, Some(Unseen), Some(1))]),
        One { offline: true, ..one(10, [(10, Some(Answer), Some(1))]) },
    ];
    assert_eq!(ids(order(&all)), [9, 7, 6, 5, 4, 3, 2]);
    // Of two alike the one that comes first here does there: this machine's, and as they were opened.
    let alike = |since| [3, 1, 2].map(|id| one(id, [(id, Some(Answer), since)]));
    assert_eq!((ids(order(&alike(Some(5)))), ids(order(&alike(UNKNOWN)))), (vec![3, 1, 2], vec![3, 1, 2]));
}

/// Whatever needs them, in whichever sessions: step by step each comes once and then the first again, and back is the same way back. No
/// visit changes the order, so nobody is led to and fro between two.
#[test]
fn step_by_step_each_comes_once_in_both_directions() {
    let needs = [None, Some(Answer), Some(Failed), Some(Unseen), Some(Asks), Some(Works)];
    let (mut walked, mut nowhere) = (0, 0);
    for n in 0..needs.len().pow(3) {
        let need = |at: u32| needs[n / needs.len().pow(at) % needs.len()];
        let all = [0, 1, 2].map(|at| one(1 + u64::from(at), [(1 + u64::from(at), need(at), Some(i64::from(at)))]));
        let should = ids(order(&all));
        for back in [false, true] {
            let mut here = None;
            let mut walk: Vec<_> = (0..should.len())
                .map_while(|_| {
                    let (session, _) = step(&all, here, back)?;
                    here = Some(session);
                    here
                })
                .collect();
            assert_eq!(step(&all, here, back).map(|it| it.0), walk.first().copied(), "it begins anew");
            if back {
                walk.reverse();
            }
            assert_eq!(walk, should);
            // (from a session that needs nothing it is the first, or back the last)
            assert_eq!(step(&all, Some(99), back).map(|it| it.0), if back { should.last() } else { should.first() }.copied());
        }
        *if should.is_empty() { &mut nowhere } else { &mut walked } += 1;
    }
    assert!(nowhere == 8 && walked == 208, "{nowhere}, {walked}");
}

#[test]
fn in_the_only_session_its_tabs_come_in_turn() {
    let tabs = [(1, None, None), (2, Some(Unseen), Some(1)), (3, Some(Answer), Some(9)), (4, Some(Asks), Some(1)), (5, Some(Answer), Some(2)), (6, Some(Works), Some(1))];
    let with = |keyboard: u64| [One { keyboard: Some(tab(keyboard)), ..one(1, tabs) }];
    // By how much each needs them, and else in their order. From one that needs nothing it is the first, or the last.
    for (from, on, back) in [(1, 3, 4), (3, 5, 4), (5, 2, 3), (2, 4, 5), (4, 3, 2), (6, 3, 4)] {
        assert_eq!([false, true].map(|back| step(&with(from), Some(1), back)), [Some((1, on)), Some((1, back))], "from {from}");
    }
    // Another session is come to at the tab that has the keyboard there, if none needs them more, and else at the first of those.
    for (keyboard, to) in [(5, 5), (3, 3), (2, 3), (1, 3)] {
        assert_eq!(step(&with(keyboard), None, false), Some((1, to)));
    }
    // (of several that only ask something beside their work, at the one that has for longest)
    let asks = [One { keyboard: Some(tab(1)), ..one(1, [(1, Some(Asks), Some(5)), (2, Some(Asks), Some(3)), (3, Some(Works), Some(1))]) }];
    assert_eq!(step(&asks, None, false), Some((1, 2)));
    assert_eq!(step(&[one(1, [(1, Some(Works), Some(1))])], None, false), None);
}

#[test]
fn the_deck_leaves_out_who_isnt_reached_and_attention_has_them_idle() {
    let atlas = |need| One { atlas: true, ..one(9, [(9, need, Some(3))]) };
    let all = |need| {
        [
            one(1, [(1, None, Some(1))]),
            one(2, [(2, Some(Works), Some(7))]),
            // (what works is one group there, whether it asks something or not)
            one(3, [(3, Some(Asks), Some(5))]),
            One { offline: true, ..one(4, [(4, Some(Answer), Some(1))]) },
            one(5, [(5, Some(Failed), Some(1))]),
            one(6, [(6, None, Some(1))]),
            atlas(need),
        ]
    };
    assert_eq!(ids(list(&all(None), true)), [5, 3, 2, 6, 1]);
    assert_eq!(ids(list(&all(None), false)), [5, 3, 2, 6, 4, 1], "and then the last visited first");
    assert_eq!(ids(list(&all(Some(Unseen)), true)), [5, 9, 3, 2, 6, 1], "Atlas only while it needs them, or works");
    let all = all(None);
    let row = list(&all, false).into_iter().find(|(it, _)| it.session == SessionId::here(4)).unwrap();
    assert_eq!(row.1, None, "what it showed last is nothing that needs anybody");
    assert_eq!(ids(order(&all)), ids(list(&all, true).into_iter().filter(|(_, need)| need.is_some_and(|need| need != Works))).into_iter().chain([3]).collect::<Vec<_>>());
}

// ---- the left column

fn filter(text: &str) -> SidebarFilter {
    SidebarFilter { text: Line::cleaned(text), running: false, waiting: false, pinned: false, show_hidden: false }
}
fn open(session: u64, title: &str) -> Open {
    Open { session: SessionId::here(session), title: title.into(), project: "site".into(), is: Is::default(), is_here: false, visited: Some(session as usize) }
}
fn opened(all: &[Open], filter: &SidebarFilter) -> Vec<u64> {
    open_order(all.to_vec(), filter).into_iter().map(|it| it.local.get()).collect()
}
const WAITS: Is = Is { waits: true, runs: true, pinned: false };
const RUNS: Is = Is { waits: false, runs: true, pinned: false };

#[test]
fn where_they_are_comes_first_and_then_what_waits_whatever_the_filter_says() {
    let all = [
        Open { visited: None, ..open(1, "never") },
        Open { is: WAITS, ..open(2, "asks") },
        Open { is_here: true, ..open(3, "here") },
        Open { is: RUNS, ..open(4, "builds") },
        Open { is: Is { pinned: true, ..Is::default() }, ..open(5, "kept") },
        Open { is: WAITS, ..open(6, "asks, too") },
    ];
    assert_eq!(opened(&all, &filter("")), [3, 6, 2, 5, 4, 1]);
    // An answer there doesn't move the list under their pointer.
    let mut waits = all.clone();
    waits[2].is = WAITS;
    assert_eq!(opened(&waits, &filter("")), [3, 6, 2, 5, 4, 1]);
    // What waits is never left out, by whichever filter.
    let short = [("running", vec![6, 2, 4]), ("waiting", vec![6, 2]), ("pinned", vec![6, 2, 5])];
    for (which, should) in short {
        let filter = SidebarFilter { running: which == "running", waiting: which == "waiting", pinned: which == "pinned", ..filter("") };
        assert_eq!(opened(&all, &filter), should, "{which}");
    }
    assert_eq!(opened(&all, &filter("zzz")), [6, 2]);
    assert_eq!(opened(&all, &filter("BUI")), [6, 2, 4]);
    assert_eq!(opened(&all, &filter("site")), [3, 6, 2, 5, 4, 1], "by its project's name, too");
}

#[test]
fn a_better_fit_scores_higher_and_every_word_has_to_fit() {
    let fits = |words, text| fits(words, text, "/w/site");
    assert_eq!(fits("", "anything"), Some(0));
    assert!(fits("fix", "fix it") > fits("fix", "a fix"), "at the beginning");
    assert!(fits("fix", "a fix") > fits("fix", "prefix"), "at a word's beginning");
    assert!(fits("fix", "prefix") > fits("fix", "f of i of x"), "in one piece");
    assert!(fits("fix", "f of i of x").is_some() && fits("fix", "x of i of f").is_none());
    assert!(fits("fix site", "a fix").is_some() && fits("fix sote", "a fix").is_none());
    assert!(fits("STRASSE", "Straße").is_none() && fits("ÄRGER", "ärger").is_some(), "by letters, and not by bytes");
}

fn project(id: u64, name: &str) -> Project {
    let used = Some(Wall::at(id as i64));
    Project {
        project: ProjectId::here(id),
        parent: None,
        group: None,
        name: name.into(),
        path: format!("/w/{name}"),
        is: Is::default(),
        mark: Mark::Quiet,
        pinned: None,
        hidden: false,
        tidied: false,
        has_match: false,
        used,
        created: Some(Wall::at(100 - id as i64)),
    }
}
fn projects(all: &[Project], filter: &SidebarFilter, by: SortBy) -> Vec<u64> {
    project_order(all, filter, by).into_iter().map(|it| it.local.get()).collect()
}

#[test]
fn projects_come_pinned_first_and_then_as_they_are_sorted() {
    let mut all = [project(1, "bravo"), project(2, "Alpha"), project(3, "delta"), project(4, "charlie")];
    let plain = filter("");
    assert_eq!(projects(&all, &plain, SortBy::Recent), [4, 3, 2, 1]);
    assert_eq!(projects(&all, &plain, SortBy::Created), [1, 2, 3, 4]);
    assert_eq!(projects(&all, &plain, SortBy::Name), [2, 1, 4, 3]);
    (all[1].mark, all[2].mark, all[3].mark) = (Mark::Working, Mark::Error, Mark::Unseen);
    assert_eq!(projects(&all, &plain, SortBy::Attention), [3, 4, 2, 1]);
    // Pinned ones stand on top in their own order, whichever way the others are sorted.
    (all[0].pinned, all[2].pinned) = (Some(1), Some(0));
    for by in [SortBy::Recent, SortBy::Name, SortBy::Created, SortBy::Attention] {
        assert_eq!(projects(&all, &plain, by)[..2], [3, 1], "{by:?}");
    }
    // With words the better fit comes first, and a pin still counts more.
    let named = [project(1, "a web"), project(2, "web"), Project { pinned: Some(0), ..project(3, "cobweb") }, project(4, "other")];
    assert_eq!(projects(&named, &filter("web"), SortBy::Recent), [3, 2, 1]);
}

#[test]
fn a_hidden_project_with_waiting_work_stands_there_all_the_same() {
    let hidden = |id, is| Project { hidden: true, is, ..project(id, "hidden") };
    let all = [project(1, "plain"), hidden(2, Is::default()), hidden(3, WAITS), hidden(4, RUNS), Project { tidied: true, ..project(5, "gone") }];
    assert_eq!(projects(&all, &filter(""), SortBy::Recent), [3, 1]);
    assert_eq!(projects(&all, &SidebarFilter { show_hidden: true, ..filter("") }, SortBy::Recent), [5, 4, 3, 2, 1]);
    assert_eq!(projects(&all, &filter("zzz"), SortBy::Recent), [3]);
    assert_eq!(projects(&all, &filter("gone"), SortBy::Recent), [5, 3], "what is only tidied away a search finds");
    let matches = [Project { has_match: true, ..project(1, "plain") }, project(2, "other")];
    assert_eq!(projects(&matches, &filter("zzz"), SortBy::Recent), [1], "one of its sessions is what they look for");
}

#[test]
fn what_is_below_a_project_or_in_a_group_stays_together() {
    let below = |id, parent, name: &str| Project { parent: Some(ProjectId::here(parent)), ..project(id, name) };
    let in_group = |id, name: &str| Project { group: Some(Line::cleaned("/w/many")), ..project(id, name) };
    let all = [project(1, "repo"), below(2, 1, "repo fix"), below(6, 1, "repo new"), project(5, "single"), in_group(3, "one"), in_group(7, "two")];
    // (the group stands where the best of its own does)
    assert_eq!(projects(&all, &filter(""), SortBy::Recent), [7, 3, 5, 1, 6, 2]);
    // One that isn't what they look for is there for one below it.
    assert_eq!(projects(&all, &filter("fix"), SortBy::Recent), [1, 2]);
    // One whose parent isn't there stands by itself, and each is there once.
    let lost = [below(2, 9, "lost"), project(1, "repo")];
    assert_eq!(projects(&lost, &filter(""), SortBy::Recent), [2, 1]);
    let once: BTreeSet<_> = projects(&all, &filter(""), SortBy::Name).into_iter().collect();
    assert_eq!(once.len(), all.len());
}

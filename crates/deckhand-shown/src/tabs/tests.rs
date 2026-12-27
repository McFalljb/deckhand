//! Histories of a core's tabs, of the link and of the panes, and a window that does only what it is told. **After each step it has
//! what the core shows, sees what is placed, and has lost no page and no program that is still there.**

use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

use proptest::{prelude::*, test_runner::TestRunner};
use serde_json::{Value, json};

use super::*;
use crate::{
    CoreIs, Shown,
    tests::{core, views},
};

const OTHER: &str = "@00000000000000aa";

fn id(n: u8, is_mirrored: bool) -> TabId {
    format!("tab_{n}{}", if is_mirrored { OTHER } else { "" }).parse().unwrap()
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum What {
    Shell { runs: bool },
    Agent(u8),
    Page { blank: bool },
    App { runs: bool },
    Doc,
}
impl What {
    fn json(self) -> Value {
        match self {
            Self::Shell { runs } => json!({ "kind": "shell", "state": if runs { "running" } else { "exited" } }),
            Self::Agent(n) => json!({ "kind": "agent", "agent": format!("agt_{}", n + 1) }),
            Self::Page { blank } => json!({ "kind": "browser", "url": if blank { "" } else { "https://a.test" }, "loading": false, "page": "open", "private_page": false, "per_cent_zoom": 100 }),
            Self::App { runs } => json!({ "kind": "app", "state": if runs { "running" } else { "starting" }, "argv": ["/bin/game"], "inspected": false }),
            Self::Doc => json!({ "kind": "doc", "view": "editor", "path": "/a" }),
        }
    }
    fn kind(self, is_mirrored: bool) -> Option<Kind> {
        match self {
            Self::Shell { .. } | Self::Agent(_) => Some(Kind::Terminal),
            Self::Page { .. } if !is_mirrored => Some(Kind::Page),
            Self::App { .. } if !is_mirrored => Some(Kind::App),
            _ => None,
        }
    }
}
type Rows = BTreeMap<(u8, bool), What>;
fn shows(rows: &Rows) -> Views {
    let row = |(&(n, is_mirrored), what): (&(u8, bool), &What)| {
        let tab = id(n, is_mirrored).to_string();
        let row = json!({ "tab": tab, "session": "ses_1", "title": "", "mark": "quiet", "unseen": false, "placement": "host", "preview": false, "pinned": false, "shows": what.json() });
        (tab, row)
    };
    views(json!({ "tabs": rows.iter().map(row).collect::<serde_json::Map<_, _>>() }))
}

/// One line of what happens.
#[derive(Debug, Clone)]
enum Line {
    Row(u8, bool, Option<What>),
    /// The core has this app started, if the window has one there.
    Starts(u8),
    /// The link is cut here, and the next one's core is the same, was started anew, or is another one.
    /// `early`: its views come before it is live, so that nothing said by then gets there.
    Cut {
        epoch: u64,
        store: u64,
        early: bool,
    },
    Place(u64, Option<(u8, bool)>),
    /// A pane moves: its place goes before the new one comes, or after.
    Moves {
        from: u64,
        to: u64,
        gap: bool,
    },
    Hidden(bool),
    Looks,
}
fn what() -> impl Strategy<Value = What> {
    prop_oneof![
        1 => any::<bool>().prop_map(|runs| What::Shell { runs }),
        1 => (0..2u8).prop_map(What::Agent),
        1 => any::<bool>().prop_map(|blank| What::Page { blank }),
        3 => any::<bool>().prop_map(|runs| What::App { runs }),
        1 => Just(What::Doc),
    ]
}
fn line() -> impl Strategy<Value = Line> {
    let mirrored = || proptest::bool::weighted(0.2);
    prop_oneof![
        6 => (1..5u8, mirrored(), proptest::option::weighted(0.8, what())).prop_map(|(n, is_mirrored, what)| Line::Row(n, is_mirrored, what)),
        4 => (1..5u8).prop_map(Line::Starts),
        2 => (0..2u64, proptest::bool::weighted(0.1), any::<bool>()).prop_map(|(epoch, store, early)| Line::Cut { epoch, store: store.into(), early }),
        3 => (1..4u64, proptest::option::weighted(0.7, (1..5u8, mirrored()))).prop_map(|(place, tab)| Line::Place(place, tab)),
        2 => (1..4u64, 1..4u64, any::<bool>()).prop_map(|(from, to, gap)| Line::Moves { from, to, gap }),
        1 => any::<bool>().prop_map(Line::Hidden),
        4 => Just(Line::Looks),
    ]
}

/// What a window has that only does as it is told.
#[derive(Default)]
struct Window {
    has: BTreeMap<Key, (Comes, bool)>,
    /// The apps that the core had started.
    runs: BTreeSet<Key>,
    /// The pages and apps that this link's core has heard of.
    told: BTreeSet<Key>,
    /// Those whose work the core waits for.
    works: BTreeSet<Key>,
    is_live: bool,
}
impl Window {
    fn does(&mut self, all: Vec<Does>) -> Result<(), TestCaseError> {
        for does in all {
            match does {
                Does::Goes(key, kind) => {
                    prop_assert_eq!(self.has.remove(&key).map(|(comes, _)| comes.kind()), Some(kind));
                    for of in [&mut self.runs, &mut self.told, &mut self.works] {
                        of.remove(&key);
                    }
                }
                Does::Comes(key, comes) => {
                    prop_assert!(self.has.keys().all(|has| has.tab != key.tab), "two of one id");
                    prop_assert!(!matches!(&comes, Comes::Page { url } if url.is_empty()), "an address that is none");
                    if self.is_live || comes == Comes::Terminal {
                        self.told.insert(key);
                    }
                    prop_assert_eq!(self.has.insert(key, (comes, false)), None);
                }
                Does::Seen(key, seen) => {
                    let is = &mut self.has.get_mut(&key).expect("it is there").1;
                    prop_assert_ne!(std::mem::replace(is, seen), seen, "nothing is said twice");
                }
                Does::AttachAgain(key) => prop_assert_eq!(&self.has[&key].0, &Comes::Terminal),
                Does::WorkEnds(key) => {
                    prop_assert_ne!(&self.has[&key].0, &Comes::Terminal);
                    self.works.remove(&key);
                    self.told.remove(&key);
                }
                Does::TellAgain(key) => prop_assert!(self.told.insert(key), "it is said twice"),
            }
        }
        Ok(())
    }
}

#[test]
fn whoever_does_as_it_is_told_has_every_tab_once_and_loses_nothing() {
    plays(32);
}
#[test]
#[ignore = "the same for long: many more histories"]
fn whoever_does_as_it_is_told_for_longer_does_too() {
    plays(8192);
}
fn plays(cases: u32) {
    // cut with a program running, moved without being hidden, late for a tab whose id another one has, mirrored and not drawn
    let sometimes = [const { Cell::new(0) }; 4];
    let once = |n: usize, is: bool| sometimes[n].set(sometimes[n].get() + u32::from(is));
    TestRunner::new(ProptestConfig { failure_persistence: None, ..ProptestConfig::with_cases(cases) })
        .run(&proptest::collection::vec(line(), 1..50), |history| {
            let (mut shown, mut tabs, mut window) = (Shown::default(), Tabs::default(), Window::default());
            let (mut rows, mut now, mut is) = (Rows::new(), shows(&Rows::new()), (1, 1));
            let (mut places, mut hidden, mut ever) = (BTreeMap::<u64, TabId>::new(), false, BTreeSet::<Key>::new());
            let steps = |shown: &mut Shown, tabs: &mut Tabs, window: &mut Window, core: CoreIs, now: &Views| -> Result<(), TestCaseError> {
                if let Some(step) = shown.step(core, now) {
                    window.does(tabs.shows(core, &step, now, window.is_live))?;
                }
                Ok(())
            };
            shown.came(core(1, 1), None);
            steps(&mut shown, &mut tabs, &mut window, core(1, 1), &now)?;
            window.is_live = true;
            window.does(tabs.link_is(true))?;
            for line in history.into_iter().chain([Line::Looks]) {
                let runs = window.runs.clone();
                match line {
                    Line::Row(n, is_mirrored, what) => {
                        match what {
                            Some(what) => _ = rows.insert((n, is_mirrored), what),
                            None => _ = rows.remove(&(n, is_mirrored)),
                        }
                        let next = shows(&rows);
                        if let Some(moved) = now.diff(&next) {
                            shown.came(core(is.0, is.1), Some(moved.into()));
                        }
                        now = next;
                        continue;
                    }
                    Line::Starts(n) => {
                        // (whoever is asked for something has made the step before)
                        steps(&mut shown, &mut tabs, &mut window, core(is.0, is.1), &now)?;
                        if let Some(key) = tabs.key(id(n, false)).filter(|key| tabs.kind(key.tab) == Some(Kind::App)) {
                            window.runs.insert(key);
                            window.works.insert(key);
                        }
                        continue;
                    }
                    Line::Cut { epoch, store, early } => {
                        window.is_live = false;
                        window.does(tabs.link_is(false))?;
                        prop_assert_eq!(&window.runs, &runs, "a lost link ends no program");
                        prop_assert!(window.works.is_empty() && window.told.iter().all(|key| tabs.kind(key.tab) == Some(Kind::Terminal)));
                        is = (is.0 + epoch, is.1 + store);
                        shown.came(core(is.0, is.1), None);
                        window.is_live = !early;
                        steps(&mut shown, &mut tabs, &mut window, core(is.0, is.1), &now)?;
                        window.is_live = true;
                        window.does(tabs.link_is(true))?;
                        prop_assert_eq!(&window.told, &window.has.keys().copied().collect(), "the next core hears of each");
                        prop_assert!(store == 0 || window.runs.is_empty(), "another store's program");
                        let stay = runs.iter().filter(|key| store == 0 && rows.get(&(key.tab.local.get() as u8, false)).is_some_and(|what| matches!(what, What::App { .. })));
                        for key in stay {
                            // (it can have gone and come again before anybody looked: then nobody knows)
                            prop_assert!(window.runs.contains(key), "it runs through a cut, also when the core was started anew");
                            once(0, epoch > 0);
                        }
                    }
                    Line::Place(place, tab) => {
                        let tab = tab.map(|(n, is_mirrored)| id(n, is_mirrored));
                        match tab {
                            Some(tab) => _ = places.insert(place, tab),
                            None => _ = places.remove(&place),
                        }
                        window.does(tabs.placed(place, tab))?;
                    }
                    Line::Moves { from, to, gap } if from != to => {
                        let Some(tab) = places.remove(&from) else { continue };
                        places.insert(to, tab);
                        if gap {
                            window.does(tabs.placed(from, None))?;
                            window.does(tabs.placed(to, Some(tab)))?;
                        } else {
                            let does = [tabs.placed(to, Some(tab)), tabs.placed(from, None)].concat();
                            let stays = tabs.key(tab);
                            prop_assert!(!does.iter().any(|does| matches!(does, Does::Seen(key, false) if Some(*key) == stays)), "it was somewhere all the time");
                            once(1, stays.is_some() && !hidden);
                            window.does(does)?;
                        }
                    }
                    Line::Hidden(is) => {
                        hidden = is;
                        window.does(tabs.window_is(is))?;
                    }
                    Line::Moves { .. } => {}
                    Line::Looks => steps(&mut shown, &mut tabs, &mut window, core(is.0, is.1), &now)?,
                }
                if shown.check(&now).is_err() {
                    continue; // (it moved, and nobody looked yet)
                }
                prop_assert_eq!(tabs.check(&now), Ok(()));
                let there: BTreeMap<TabId, Kind> = rows.iter().filter_map(|(&(n, is_mirrored), what)| Some((id(n, is_mirrored), what.kind(is_mirrored)?))).collect();
                prop_assert_eq!(window.has.iter().map(|(key, (comes, _))| (key.tab, comes.kind())).collect::<BTreeMap<_, _>>(), there);
                for (key, (_, seen)) in &window.has {
                    prop_assert_eq!(*seen, !hidden && places.values().any(|tab| *tab == key.tab));
                }
                ever.extend(window.has.keys());
                for key in &ever {
                    prop_assert_eq!(tabs.is_there(*key), window.has.contains_key(key), "late, and for one that has its id");
                    once(2, !tabs.is_there(*key) && tabs.key(key.tab).is_some());
                }
                once(3, rows.iter().any(|((_, is_mirrored), what)| *is_mirrored && what.kind(false) != what.kind(true)));
            }
            Ok(())
        })
        .unwrap();
    if cases >= 1000 {
        assert!(sometimes.iter().all(|times| times.get() > 0), "each happened: {sometimes:?}");
    }
}

#[test]
fn a_visible_tab_moved_without_a_gap_is_never_hidden() {
    let (mut shown, mut tabs) = (Shown::default(), Tabs::default());
    let now = shows(&Rows::from([((1, false), What::Shell { runs: true })]));
    shown.came(core(1, 1), None);
    let _ = tabs.shows(core(1, 1), &shown.step(core(1, 1), &now).unwrap(), &now, true);
    let key = tabs.key(id(1, false)).unwrap();
    assert_eq!(tabs.placed(1, Some(id(1, false))), [Does::Seen(key, true)]);
    let moved = [tabs.placed(2, Some(id(1, false))), tabs.placed(1, None)].concat();
    assert!(moved.is_empty(), "moving without a gap hides nothing: {moved:?}");
}

#[test]
fn an_app_that_comes_is_never_one_to_start_and_only_a_new_one_may_be_about_to() {
    let (mut shown, mut tabs) = (Shown::default(), Tabs::default());
    for (store, runs) in [(1, true), (2, false)] {
        let now = shows(&Rows::from([((1, false), What::App { runs })]));
        shown.came(core(1, store), None);
        let does = tabs.shows(core(1, store), &shown.step(core(1, store), &now).unwrap(), &now, true);
        let key = tabs.key(id(1, false)).unwrap();
        assert_eq!(does.last(), Some(&Does::Comes(key, Comes::App { starts: false })), "whatever its row says: only the core's own word starts it");
        assert_eq!(does.len() as u64, store, "the one of the store before goes first: {does:?}");
    }
    let now = shows(&Rows::from([1, 2, 3].map(|n| ((n, false), What::App { runs: n == 2 }))));
    shown.came(core(1, 2), None);
    let does = tabs.shows(core(1, 2), &shown.step(core(1, 2), &now).unwrap(), &now, true);
    let comes = |n, starts| Does::Comes(tabs.key(id(n, false)).unwrap(), Comes::App { starts });
    assert_eq!(does, [comes(2, false), comes(3, true)]);
}

#[test]
fn a_terminal_is_attached_again_only_when_something_new_runs_in_it() {
    let (mut shown, mut tabs) = (Shown::default(), Tabs::default());
    let mut again = |what| {
        let now = shows(&Rows::from([((1, false), what)]));
        shown.came(core(1, 1), None);
        shown.step(core(1, 1), &now).map_or(0, |step| tabs.shows(core(1, 1), &step, &now, true).iter().filter(|does| matches!(does, Does::AttachAgain(_))).count())
    };
    let shell = |runs| What::Shell { runs };
    let history = [shell(false), shell(true), shell(true), shell(false), shell(true), What::Agent(0), What::Agent(0), What::Agent(1)];
    assert_eq!(history.map(&mut again), [0, 1, 0, 0, 1, 1, 0, 1]);
}

// The core shows an agent's tab before anything runs in it: whoever attaches then hears that there is no terminal. From then on only the
// agent's row moves.
#[test]
fn an_agents_terminal_is_attached_again_once_its_program_runs() {
    let (mut shown, mut tabs) = (Shown::default(), Tabs::default());
    let mut now = shows(&Rows::from([((1, false), What::Agent(0))]));
    now.agents = Some(Default::default());
    shown.came(core(1, 1), None);
    tabs.shows(core(1, 1), &shown.step(core(1, 1), &now).unwrap(), &now, true);
    let key = tabs.key(id(1, false)).unwrap();
    let mut again = |state: Option<&str>| {
        let row = |state| json!({ "agent": "agt_1", "run": 1, "harness": "pi", "role": "tab_agent", "activity": { "state": state, "since": 1, "outcome": { "result": "done", "warnings": [] } }, "placement": "host", "confinement": "none", "tab": "tab_1" });
        let next = Views { agents: views(json!({ "agents": state.map(|state| ("agt_1".to_owned(), row(state))).into_iter().collect::<serde_json::Map<_, _>>() })).agents, ..now.clone() };
        let moved = now.diff(&next)?;
        assert!(moved.tabs.is_none(), "nothing of its tab moves");
        shown.came(core(1, 1), Some(moved.into()));
        now = next;
        let does = tabs.shows(core(1, 1), &shown.step(core(1, 1), &now).unwrap(), &now, true);
        assert!(does.iter().all(|does| *does == Does::AttachAgain(key)), "{does:?}");
        Some(does.len())
    };
    let history = [Some("not_started"), Some("idle"), Some("unknown"), Some("exited"), Some("not_started"), Some("idle"), Some("exited"), Some("idle"), None, Some("idle")];
    assert_eq!(history.map(&mut again), [0, 1, 0, 0, 0, 1, 0, 1, 0, 1].map(Some));
}

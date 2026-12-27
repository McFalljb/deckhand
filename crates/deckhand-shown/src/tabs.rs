//! The tabs that live in the window: which it has something for, and what has to be done when that is another. A terminal is the core's
//! and only shown here. The page of a browser tab and the program of an app tab are the window's, and their rows the core's.
//!
//! 1. **A [`Key`] is one tab for as long as it is there.** With another store its id can be used again, and that is another tab.
//!    Whatever comes late names the key that it was for, and [`Tabs::is_there`] says whether it still counts. A core that was only
//!    started anew has the same tabs (it never uses a number twice), so a page and a program stay through that, too.
//! 2. **No row starts a program.** An app that comes is one that was there before this window, or that the core is about to have
//!    started, which it says itself. So nothing here says *start*.
//! 3. **Seen is what is placed somewhere** in a window that isn't hidden. The places are counted, not how often one was drawn: a tab
//!    that moves from one pane to another is in two for a moment, or in none.
//! 4. A lost link takes no page and no app away. What it ends is the work that the core waited for, and the next one is told anew what
//!    each of them is like.

use std::collections::BTreeMap;

use deckhand_protocol::{
    activity::ActivityState,
    agent::AgentRow,
    id::{AgentId, MachineId, StoreEpoch, TabId},
    view::{AppState, ShellState, TabRow, TabShows, Views},
};

use crate::{CoreIs, Moved, Step};

/// What a page without an address shows.
pub const BLANK: &str = "about:blank";

/// One tab. `born`: which one of all that ever had this id.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub tab: TabId,
    pub born: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Terminal,
    Page,
    App,
}
impl Kind {
    /// `None`: a document, or a page of the panels'. Of another machine's tabs only the terminals are here.
    pub fn of(row: &TabRow) -> Option<Self> {
        Some(match row.shows {
            TabShows::Shell(_) | TabShows::Agent(_) => Self::Terminal,
            TabShows::Browser(_) if row.tab.machine.is_none() => Self::Page,
            TabShows::App(_) if row.tab.machine.is_none() => Self::App,
            TabShows::Browser(_) | TabShows::App(_) | TabShows::Doc(_) | TabShows::Changes(_) | TabShows::Atlas(_) => return None,
        })
    }
}

/// What runs in a terminal: with another one there is something to attach to again.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Program {
    Shell,
    Agent(AgentId),
}

/// What has to be done, one after the other.
#[derive(Debug, Clone, PartialEq)]
pub enum Does {
    /// It is gone, with all that the window had for it.
    Goes(Key, Kind),
    /// `Page`: at this address, once somebody looks at it. `App`: as one that doesn't run.
    Comes(Key, Comes),
    /// It is on the screen from now on, or not any more.
    Seen(Key, bool),
    /// Another program is in it: a terminal that had ended is attached again.
    AttachAgain(Key),
    /// Nobody waits any more for what the core had this page or app do.
    WorkEnds(Key),
    /// This link's core has heard nothing of this page or app. (Of one that `Comes` while the link is live it hears by that.)
    TellAgain(Key),
}
#[derive(Debug, Clone, PartialEq)]
pub enum Comes {
    Terminal,
    Page {
        url: String,
    },
    /// `starts`: the core may be about to have it started. (One that starts as this core shows its tabs for the first time was started
    /// by a window that is gone.)
    App {
        starts: bool,
    },
}
impl Comes {
    fn kind(&self) -> Kind {
        match self {
            Self::Terminal => Kind::Terminal,
            Self::Page { .. } => Kind::Page,
            Self::App { .. } => Kind::App,
        }
    }
}

#[derive(Debug)]
struct Tab {
    born: u64,
    kind: Kind,
    program: Option<Program>,
    /// As it was said last.
    seen: bool,
    /// This link's core hears of it.
    is_heard: bool,
}

/// What the window holds.
#[derive(Debug, Default)]
pub struct Tabs {
    /// Whose numbers these are.
    of: Option<(MachineId, StoreEpoch)>,
    born: u64,
    all: BTreeMap<TabId, Tab>,
    /// Each place that shows a tab, by a number of the window's.
    places: BTreeMap<u64, TabId>,
    hidden: bool,
}

impl Tabs {
    /// The tab that has this id now.
    pub fn key(&self, tab: TabId) -> Option<Key> {
        self.all.get(&tab).map(|it| Key { tab, born: it.born })
    }
    /// Whether what was meant for this tab still has somewhere to go.
    pub fn is_there(&self, key: Key) -> bool {
        self.key(key.tab) == Some(key)
    }
    pub fn kind(&self, tab: TabId) -> Option<Kind> {
        self.all.get(&tab).map(|it| it.kind)
    }
    /// Whether the user can see it. Of any tab, also one that isn't kept here.
    pub fn is_seen(&self, tab: TabId) -> bool {
        !self.hidden && self.is_placed(tab)
    }
    /// Every tab that the user can see.
    pub fn seen(&self) -> impl Iterator<Item = TabId> {
        self.places.values().copied().filter(|_| !self.hidden)
    }
    pub fn is_placed(&self, tab: TabId) -> bool {
        self.places.values().any(|it| *it == tab)
    }

    /// The window shows `views` of `core` now, which are other by `step`. `is_live`: and that core hears by now what is said to it.
    pub fn shows(&mut self, core: CoreIs, step: &Step, views: &Views, is_live: bool) -> Vec<Does> {
        // (whether something runs in an agent's tab, only the agent's row says)
        if matches!(&step.moved, Moved::Part(moved) if moved.tabs.is_none() && moved.agents.is_none()) {
            return vec![];
        }
        let of = Some((core.machine, core.store));
        let anew = std::mem::replace(&mut self.of, of) != of;
        let rows = views.tabs.iter().flat_map(|tabs| tabs.0.values());
        let now: BTreeMap<TabId, (Comes, Option<Program>)> = rows.filter_map(|row| Some((row.tab, (comes(row, step.anew)?, program(row, views))))).collect();
        let mut does = vec![];
        self.all.retain(|tab, it| {
            let stays = !anew && now.get(tab).is_some_and(|(comes, _)| comes.kind() == it.kind);
            if !stays {
                does.push(Does::Goes(Key { tab: *tab, born: it.born }, it.kind));
            }
            stays
        });
        for (tab, (comes, program)) in now {
            if let Some(it) = self.all.get_mut(&tab) {
                if std::mem::replace(&mut it.program, program) != program && program.is_some() {
                    does.push(Does::AttachAgain(Key { tab, born: it.born }));
                }
                continue;
            }
            self.born += 1;
            self.all.insert(tab, Tab { born: self.born, kind: comes.kind(), program, seen: false, is_heard: is_live });
            does.push(Does::Comes(Key { tab, born: self.born }, comes));
        }
        self.sees(&mut does);
        does
    }

    /// The window's `place` shows this tab from now on, or none.
    pub fn placed(&mut self, place: u64, tab: Option<TabId>) -> Vec<Does> {
        match tab {
            Some(tab) => _ = self.places.insert(place, tab),
            None => _ = self.places.remove(&place),
        }
        self.sees_only()
    }
    pub fn window_is(&mut self, hidden: bool) -> Vec<Does> {
        self.hidden = hidden;
        self.sees_only()
    }
    fn sees_only(&mut self) -> Vec<Does> {
        let mut does = vec![];
        self.sees(&mut does);
        does
    }
    /// First what isn't seen any more.
    fn sees(&mut self, does: &mut Vec<Does>) {
        let (places, hidden) = (&self.places, self.hidden);
        let mut came = vec![];
        for (tab, it) in &mut self.all {
            let seen = !hidden && places.values().any(|at| at == tab);
            if std::mem::replace(&mut it.seen, seen) != seen {
                let into = if seen { &mut came } else { &mut *does };
                into.push(Does::Seen(Key { tab: *tab, born: it.born }, seen));
            }
        }
        does.append(&mut came);
    }

    /// A link is live, after the step for its views, or it is lost.
    pub fn link_is(&mut self, live: bool) -> Vec<Does> {
        let hosted = self.all.iter_mut().filter(|(_, it)| it.kind != Kind::Terminal);
        let moved = hosted.filter_map(|(tab, it)| (std::mem::replace(&mut it.is_heard, live) != live).then_some(Key { tab: *tab, born: it.born }));
        moved.map(|key| if live { Does::TellAgain(key) } else { Does::WorkEnds(key) }).collect()
    }

    /// Whether this is what there is in `views`. For tests.
    pub fn check(&self, views: &Views) -> Result<(), &'static str> {
        let rows = views.tabs.iter().flat_map(|tabs| tabs.0.values()).filter_map(|row| Some((row.tab, Kind::of(row)?)));
        let rules = [
            (rows.collect::<BTreeMap<_, _>>() == self.all.iter().map(|(tab, it)| (*tab, it.kind)).collect(), "it holds something else than there is"),
            (self.all.iter().all(|(tab, it)| it.seen == self.is_seen(*tab)), "what is said to be seen isn't what is placed"),
            (self.all.values().all(|it| (1..=self.born).contains(&it.born)), "a tab was born later than the last"),
        ];
        rules.iter().find(|(holds, _)| !holds).map_or(Ok(()), |(_, why)| Err(why))
    }
}

fn comes(row: &TabRow, anew: bool) -> Option<Comes> {
    Kind::of(row)?;
    Some(match &row.shows {
        TabShows::Browser(page) => Comes::Page { url: if page.url.is_empty() { BLANK.into() } else { page.url.clone() } },
        TabShows::App(app) => Comes::App { starts: app.state == AppState::Starting && !anew },
        _ => Comes::Terminal,
    })
}
/// What runs in this terminal. `None`: nothing does.
fn program(row: &TabRow, views: &Views) -> Option<Program> {
    match &row.shows {
        TabShows::Shell(shell) => (!matches!(shell.state, ShellState::NotStarted | ShellState::Exited)).then_some(Program::Shell),
        TabShows::Agent(shown) => {
            // (its tab is there before its row is, and before anything runs in it)
            let runs = |agent: &AgentRow| !matches!(agent.activity, ActivityState::NotStarted(_) | ActivityState::Exited(_));
            views.agents.as_ref().is_none_or(|agents| agents.0.get(&shown.agent).is_some_and(runs)).then_some(Program::Agent(shown.agent))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests;

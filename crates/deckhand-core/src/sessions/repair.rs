//! What is stored and wrong is put right when a core starts, and no tab is lost by it. **Nothing is believed that wasn't compared with
//! the rest:** a pane or a split has a number that is nobody else's and that was given out, and a tab is where its kind can be. What is
//! right stays as it is, and nothing is written.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::id::{PaneId, SessionId, SplitId, TabId};

use super::{
    Session, Sessions, Side,
    membership::{Layout, Member, Numbers, Tabs},
    sight::{Shown, Sight},
    tree::Tree,
};
use crate::engine::Cx;

pub(super) fn repair(cx: &mut Cx<'_>) {
    let sessions = &cx.model[Sessions];
    let mut tabs: BTreeMap<SessionId, Tabs> =
        sessions.sessions.iter().map(|(id, row)| (*id, Tabs { atlas: row.atlas, files_only: row.files_only && !row.atlas && row.works_in.is_some(), ..Tabs::default() })).collect();
    sessions.tabs.iter().for_each(|(id, tab)| _ = tabs.entry(tab.session).or_default().known.insert(*id, tab.what()));
    let mut all = All { unread: sessions.tabs.unread().collect(), ..All::default() };
    for (id, mut tabs) in tabs {
        // A program needs a Main pane: repair the flag, never discard the program.
        if tabs.files_only && tabs.known.keys().any(|tab| !tabs.can_be_on(*tab, Side::Files)) {
            tabs.files_only = false;
        }
        // (what a newer core wrote keeps its tabs, and this one shows none of it)
        let Ok(stored) = cx.model[Sessions].sessions.find(&id).transpose() else { continue };
        let stored = stored.cloned();
        let session = stored.clone().unwrap_or_else(|| Session::empty(false, cx.pane()));
        let right = all.mended(&session, &tabs, cx);
        if stored.as_ref() != Some(&right) {
            cx.model[Sessions].sessions.insert(id, right);
        }
    }
}

/// What was found in the sessions so far.
#[derive(Default)]
pub(super) struct All {
    panes: BTreeSet<PaneId>,
    splits: BTreeSet<SplitId>,
    /// The tabs that this core can't read, and that no session has had yet: it can't say whose they are.
    unread: BTreeSet<TabId>,
}
impl All {
    /// `tabs`: all that the session has, and that this core can read. Where each goes is settled before any empty pane goes.
    pub fn mended(&mut self, was: &Session, tabs: &Tabs, new: &mut impl Numbers) -> Session {
        // (what each pane is called from now on)
        let mut names = BTreeMap::new();
        let main = self.tree(&was.layout.main, &mut names, new);
        let files = was.layout.files.as_ref().filter(|_| !was.atlas).map(|files| self.tree(files, &mut names, new));
        let mut now = Layout { tabs: vec![], main, files };
        // (once it is known where each tab is: a pane that is gone is where the tab is now that it showed)
        let seen = |now: &Layout| {
            let mut panes: Vec<Shown> = vec![];
            for it in &was.shown {
                if let Some(pane) = names.get(&it.pane).copied().or_else(|| now.pane_of(it.tab?)) {
                    panes.retain(|other| other.pane != pane);
                    panes.push(Shown { pane, tab: it.tab });
                }
            }
            Sight { panes, ..Sight::default() }
        };

        let sight = seen(&now);
        let mut left = tabs.known.clone();
        let mut stored: Vec<_> = was.layout.tabs.iter().map(|it| (it.tab, names.get(&it.pane).copied(), it.preview)).collect();
        stored.retain(|(tab, ..)| left.remove(tab).is_some() || self.unread.remove(tab));
        stored.extend(left.into_keys().map(|tab| (tab, None, false)));
        for (tab, place, preview) in stored {
            let can_be = |pane: &PaneId| now.side_of(*pane).is_some_and(|side| tabs.can_be_on(tab, side));
            let shows_it = || sight.panes.iter().find(|it| it.tab == Some(tab)).map(|it| it.pane);
            let side = tabs.home(tab);
            let known = place.filter(can_be).or_else(|| shows_it().filter(can_be)).or_else(|| sight.last_used(&now, side));
            let pane = known.unwrap_or_else(|| now.any_pane(side, new));
            self.panes.insert(pane);
            now.tabs.push(Member { tab, pane, preview });
        }
        if !now.tabs.iter().filter(|member| tabs.knows(member.tab)).is_sorted_by_key(|member| !tabs.stays(member.tab)) {
            now.tabs.sort_by_key(|member| !tabs.stays(member.tab));
        }
        let (right, mut sight) = (now.clone().without_empty_panes(), seen(&now));
        sight.settle(&now, &right);
        Session { layout: right, shown: sight.panes, files_only: tabs.files_only, unkept: tabs.files_only || was.unkept, ..was.clone() }
    }
    /// The panes of a side as they are stored, but for a number that another one has, or that wasn't given out yet. If they are no
    /// tree, they are one pane from now on.
    fn tree(&mut self, stored: &Tree, names: &mut BTreeMap<PaneId, PaneId>, new: &mut impl Numbers) -> Tree {
        if !stored.is_whole() {
            let one = new.pane();
            self.panes.insert(one);
            stored.panes().for_each(|id| _ = names.entry(id).or_insert(one));
            return Tree::one(one);
        }
        let mut tree = stored.clone().with_shares();
        for id in tree.panes_mut() {
            let own = if new.has_given(*id) && !self.panes.contains(id) { *id } else { new.pane() };
            self.panes.insert(own);
            names.entry(*id).or_insert(own);
            *id = own;
        }
        for id in tree.split_ids_mut() {
            *id = if new.has_given_split(*id) && !self.splits.contains(id) { *id } else { new.split() };
            self.splits.insert(*id);
        }
        tree
    }
}

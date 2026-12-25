//! What is stored and wrong is put right when a core starts, and no tab is lost by it. What is right stays as it is, and nothing
//! is written.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::id::{PaneId, SessionId, TabId};

use super::{
    Session,
    membership::{Layout, Member, Numbers, Side},
    tree::Tree,
};
use crate::engine::Cx;

pub(super) fn repair(cx: &mut Cx<'_>) {
    let sessions = &cx.model.sessions;
    let mut tabs: BTreeMap<SessionId, Vec<TabId>> = sessions.sessions.iter().map(|(id, _)| (*id, vec![])).collect();
    sessions.tabs.iter().for_each(|(id, tab)| tabs.entry(tab.session).or_default().push(*id));
    // (a newer core wrote those: they keep their tabs, and this one shows none of it)
    let unread: BTreeSet<_> = sessions.sessions.unread().collect();
    for (id, tabs) in tabs.into_iter().filter(|(id, _)| !unread.contains(id)) {
        let stored = cx.model.sessions.sessions.get(&id).cloned();
        let session = stored.clone().unwrap_or_else(|| Session { atlas: false, layout: Layout::empty(cx.pane()) });
        let right = Session { layout: mended(&session.layout, session.atlas, &tabs, cx), ..session };
        if stored.as_ref() != Some(&right) {
            cx.model.sessions.sessions.insert(id, right);
        }
    }
}

/// `tabs`: all that the session has. A tab without a place goes where the keyboard was last, and that is settled before any empty
/// pane goes.
pub(super) fn mended(was: &Layout, atlas: bool, tabs: &[TabId], new: &mut impl Numbers) -> Layout {
    let main = tree(was, Side::Main, None, new);
    let files = was.files.as_ref().filter(|_| !atlas).map(|_| tree(was, Side::Files, Some(&main), new));
    let mut now = Layout { tabs: vec![], main, files, used: vec![] };

    let place = |pane: PaneId| {
        let is_there = now.side_of(pane).is_some();
        // (the panes of a tree that was given up are one now)
        let instead = || now.panes_of(was.side_of(pane)?).next().map(|leaf| leaf.id);
        if is_there { Some(pane) } else { instead() }
    };
    let mut used = vec![];
    for pane in was.used.iter().filter_map(|pane| place(*pane)) {
        used.retain(|other| *other != pane);
        used.push(pane);
    }
    let focus = used.last().copied().or_else(|| now.panes().next().map(|leaf| leaf.id)).expect("there is a pane on the main side");

    let mut members: Vec<Member> = vec![];
    for member in &was.tabs {
        if tabs.contains(&member.tab) && !members.iter().any(|other| other.tab == member.tab) {
            members.push(Member { pane: place(member.pane).unwrap_or(focus), ..member.clone() });
        }
    }
    for tab in tabs {
        if !members.iter().any(|member| member.tab == *tab) {
            members.push(Member { tab: *tab, pane: focus, stays: false, preview: false });
        }
    }
    members.sort_by_key(|member| !member.stays);
    (now.tabs, now.used) = (members, used);
    now.settle(was);
    now
}

/// This side's panes as they are stored, or one for all of its tabs, if they are no tree. `other`: the side that is right already.
fn tree(was: &Layout, side: Side, other: Option<&Tree>, new: &mut impl Numbers) -> Tree {
    let tree = was.tree(side).expect("whoever asks has looked").clone().with_shares();
    if tree.check().is_ok() && !other.is_some_and(|other| other.overlaps(&tree)) {
        return tree;
    }
    Tree::one(new.pane(), was.last_used(side).and_then(|pane| was.shows(pane)))
}

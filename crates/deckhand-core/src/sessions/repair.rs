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

/// `tabs`: all that the session has. One whose place nobody knows goes to the main side, where every kind of tab can be, and there
/// to the pane that was used last. That is settled before any empty pane goes.
pub(super) fn mended(was: &Layout, atlas: bool, tabs: &[TabId], new: &mut impl Numbers) -> Layout {
    let main = tree(was, Side::Main, None, new);
    let files = was.files.as_ref().filter(|_| !atlas).map(|_| tree(was, Side::Files, Some(&main), new));
    let mut now = Layout { tabs: vec![], main, files, used: vec![] };

    let first = |side| now.panes_of(side).next().map(|leaf| leaf.id);
    let last_used = was.used.iter().rev().copied().find(|pane| now.side_of(*pane) == Some(Side::Main));
    let on_main = last_used.or_else(|| first(Side::Main)).expect("a tree has a pane");
    let place = |pane: PaneId| match (now.side_of(pane), was.side_of(pane)) {
        (Some(_), _) => pane,
        // (the panes of a tree that was given up are one now)
        (None, Some(side)) => first(side).unwrap_or(on_main),
        (None, None) => on_main,
    };
    let mut used = vec![];
    for pane in was.used.iter().map(|pane| place(*pane)) {
        used.retain(|other| *other != pane);
        used.push(pane);
    }

    let mut members: Vec<Member> = vec![];
    for member in &was.tabs {
        if tabs.contains(&member.tab) && !members.iter().any(|other| other.tab == member.tab) {
            members.push(Member { pane: place(member.pane), ..member.clone() });
        }
    }
    for tab in tabs {
        if !members.iter().any(|member| member.tab == *tab) {
            members.push(Member { tab: *tab, pane: on_main, stays: false, preview: false });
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

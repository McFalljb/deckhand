//! What sessions, tabs and panes promise, judged by what a client is shown and what is stored.

pub(crate) mod agents;
mod every;
mod hands;
mod history;
mod notice;
mod orders;
mod places;
mod rooms;
mod stored;

use std::collections::BTreeSet;

use deckhand_protocol::{
    command::desk::Direction,
    id::SplitId,
    text::Line,
    view::{PaneNode, SessionPanes, ViewName},
};

use super::{tree::Tree, *};
use crate::engine::testing::{Desk, Ends, Heard, Saw, Seen, Someone};

fn a_tab(session: SessionId, kind: Kind, stays: bool) -> Tab {
    Tab { session, title: Words::new("a tab"), child: None, kind, stays, agent: None }
}
fn tab(id: u64) -> TabId {
    TabId::here(id)
}

/// A session with these tabs in one pane, all of them shells. The first one stays, and the last one has the keyboard.
fn opens(cx: &mut Cx<'_>, tabs: impl IntoIterator<Item = u64>) -> SessionId {
    let session = begin(cx, false);
    for (at, id) in tabs.into_iter().enumerate() {
        opens_one(cx, session, id, a_tab(session, Kind::Shell, at == 0), Front::Keys);
    }
    session
}
/// Where one of its kind belongs.
fn opens_one(cx: &mut Cx<'_>, session: SessionId, id: u64, row: Tab, front: Front) {
    let side = if [Kind::Doc, Kind::Changes].contains(&row.kind) { Side::Files } else { Side::Main };
    change(cx, session, Change::New { tab: tab(id), row, to: To::Side(side), front, preview: false }).unwrap();
}

/// The user's window, and it is shown tabs and panes.
fn looks(desk: &mut Desk) -> Someone {
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Panes, ViewName::Tabs, ViewName::Confirmations]);
    window
}
/// The panes of a session as this client is shown them: `across(500 [1 2*] @[3*])`, a split with the first one's share, and the
/// numbers of the tabs in each pane. `*` is the one that it shows, `@` the pane that has the keyboard of its side, and `!` one that
/// covers the others. Behind ` / ` come the panes with files.
fn drawn(desk: &mut Desk, window: &mut Someone, session: SessionId) -> String {
    assert_eq!(desk.hears(window), []);
    let views = window.views.views();
    let panes = &views.panes.as_ref().expect("it watches them").0[&session];
    // (which this copy checks as every client does)
    assert_eq!(panes.check(), Ok(()));
    text(panes)
}
fn text(panes: &SessionPanes) -> String {
    let side = |layout: &deckhand_protocol::view::PaneLayout| {
        fn next(nodes: &mut impl Iterator<Item = PaneNode>, focused: PaneId, zoomed: Option<PaneId>) -> String {
            match nodes.next().expect("a split has two") {
                PaneNode::Pane(it) => {
                    let tabs = it.tabs.iter().map(|tab| format!("{}{}", tab.local.get(), if Some(*tab) == it.active { "*" } else { "" })).collect::<Vec<_>>();
                    let marks = [("@", it.pane == focused), ("!", Some(it.pane) == zoomed)].into_iter().filter(|(_, is)| *is).map(|(mark, _)| mark);
                    format!("{}[{}]", marks.collect::<String>(), tabs.join(" "))
                }
                PaneNode::Split(it) => {
                    let (one, other) = (next(nodes, focused, zoomed), next(nodes, focused, zoomed));
                    format!("{}({} {one} {other})", if it.side_by_side { "across" } else { "down" }, it.per_mille)
                }
            }
        }
        next(&mut layout.nodes.clone().into_iter(), layout.focused, layout.zoomed)
    };
    [Some(&panes.main), panes.files.as_ref()].into_iter().flatten().map(side).collect::<Vec<_>>().join(" / ")
}
fn pane_of(desk: &Desk, id: u64) -> PaneId {
    let sessions = &desk.model()[Sessions];
    sessions.layout(sessions.tab(tab(id)).unwrap().session).unwrap().pane_of(tab(id)).unwrap()
}
/// What of sessions and tabs is stored by this: the tables, one for each row.
fn writes<T>(desk: &mut Desk, what: impl FnOnce(&mut Desk) -> T) -> (T, Vec<&'static str>) {
    desk.there.0.borrow_mut().seen = Some(Seen::default());
    let done = what(desk);
    let seen = desk.there.0.borrow_mut().seen.take().unwrap();
    let all = seen.saw.iter().filter_map(|saw| if let Saw::Commit { changes, .. } = saw { Some(changes) } else { None }).flatten();
    (done, all.map(|change| change.table).filter(|table| ["sessions", "tabs"].contains(table)).collect())
}
fn writes_nothing<T>(desk: &mut Desk, what: impl FnOnce(&mut Desk) -> T) -> T {
    let (done, written) = writes(desk, what);
    assert!(written.is_empty(), "{written:?}");
    done
}

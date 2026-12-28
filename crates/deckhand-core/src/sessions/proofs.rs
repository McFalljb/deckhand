//! What sessions, tabs and panes promise, judged by what a client is shown and what is stored.

pub(crate) mod agents;
mod every;
mod hands;
mod history;
mod notice;
mod open;
mod orders;
mod places;
mod rooms;
mod shell;
mod stored;

use std::collections::BTreeSet;

use deckhand_protocol::{
    command::{
        agents::{AgentInstall, InstallAction},
        desk::Direction,
    },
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

/// The harness supplies a child, not a shell command for a second launcher. Its tab can be the first on the desk.
pub(crate) fn running_install() -> (Desk, Someone, AgentInstall, TabId, SessionId, ChildKey) {
    let mut desk = Desk::new();
    desk.attaches();
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Start, ViewName::Tabs, ViewName::Desk]);
    let disk = desk.there.0.borrow().files.clone();
    disk.put("/home/ada/bin/npm", "a stand-in");
    disk.mode("/home/ada/bin/npm", 0o755);
    desk.does(|cx| {
        launch::users_environment(cx, [("PATH".into(), "/home/ada/bin".into())].into());
        harness::looks_anew(cx);
    });
    while desk.is_at_work("OnDisk") {
        desk.works("OnDisk");
    }
    desk.hears(&mut user);
    let row = &user.views.views().start.as_ref().unwrap().everywhere[0];
    let offer = row.install.clone().unwrap();
    let click = AgentInstall { harness: row.harness.clone(), action: InstallAction::Install, command: Some(offer.command), item: Some(offer.item), target: Some(offer.target), tab: None };
    desk.asks(&mut user, click.clone());
    desk.works("Check { adapter");
    assert_eq!(desk.heard(&mut user).pop(), Some(crate::engine::testing::finished(Heard::Done)));
    let views = user.views.views();
    let tab = views.start.as_ref().unwrap().installer.as_ref().unwrap().get().tab;
    let session = views.tabs.as_ref().unwrap().0[&tab].session;
    assert_eq!(views.desk.as_ref().unwrap().session, Some(session));
    let child = desk.model()[Sessions].tab(tab).unwrap().child().unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    (desk, user, click, tab, session, child)
}

#[test]
fn only_the_local_window_can_see_or_close_the_installer() {
    use crate::engine::testing::{a_machine, for_agent, may};
    use deckhand_protocol::{
        command::desk::{SessionClose, TabClose},
        message::{ClientMessage, CoreMessage, PictureFormat, TerminalAttach},
        policy::{Level, Reach},
    };
    let (mut desk, _, _, tab, session, child) = running_install();
    let public = TabId::here(777);
    desk.does(|cx| {
        opens(cx, [777]);
        may(cx, 99, Level::Free, Some(Reach::AllLocal));
    });
    for (mut other, agent) in [(desk.browser(), false), (desk.pairs(a_machine()).unwrap(), false), (desk.program(for_agent(99)), true)] {
        desk.watch(&mut other, &[ViewName::Tabs, ViewName::Sessions]);
        let views = other.views.views();
        let tabs = &views.tabs.as_ref().unwrap().0;
        let sessions = &views.sessions.as_ref().unwrap().0;
        assert!(tabs.contains_key(&public) && sessions.contains_key(&tabs[&public].session));
        assert!(!tabs.contains_key(&tab) && !sessions.contains_key(&session));
        desk.asks(&mut other, TabClose { tab, comments: None, unsaved: None });
        assert_eq!(desk.answer(&mut other), Heard::Refused(ErrorCode::NotFound));
        desk.asks(&mut other, SessionClose { session, comments: None, unsaved: None });
        assert!(matches!(desk.answer(&mut other), Heard::Refused(_)));
        desk.says(&other, &ClientMessage::TerminalAttach(TerminalAttach { tab, attach: Default::default(), formats: vec![PictureFormat::Vt], have: None }));
        let reply = desk.hears(&mut other);
        if agent {
            assert!(matches!(&reply[..], [CoreMessage::Refused(_)]));
        } else {
            assert!(matches!(&reply[..], [CoreMessage::TerminalGone(it)] if it.refusal.code() == ErrorCode::NotFound));
        }
        assert_eq!(desk.there.0.borrow().holder.running(), [child]);
        assert_eq!(harness::installer(desk.model()).unwrap().tab, tab);
    }
}

#[test]
fn a_new_holder_releases_setup_after_an_interrupted_install() {
    let (mut desk, _, click, tab, _, _) = running_install();
    desk.restart(Ends::Killed);
    desk.there.0.borrow_mut().holder.dies();
    desk.attaches();
    let mut user = desk.window();
    desk.watch(&mut user, &[ViewName::Tabs]);
    desk.hears(&mut user);
    let shows = &user.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(shell) if shell.state == ShellState::Exited && shell.exit.is_none()), "{shows:?}");
    // Launch checks the old program is gone before it lets another install start.
    desk.later(std::time::Duration::from_secs(10));
    desk.works("End(");
    desk.asks(&mut user, AgentInstall { action: InstallAction::Dismiss, tab: Some(tab), item: None, command: None, target: None, ..click });
    assert_eq!(desk.answer(&mut user), Heard::Done);
    assert!(harness::installer(desk.model()).is_none());
}

#[test]
fn the_first_install_has_a_tab_until_its_output_is_dismissed() {
    let (mut desk, mut user, click, tab, session, child) = running_install();
    desk.holder(|holder| vec![holder.ends(child, Some(0))]);
    desk.hears(&mut user);
    let shows = &user.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(shell) if shell.state == ShellState::Exited && shell.exit == Some(Exit::Code(0))));
    desk.asks(&mut user, AgentInstall { action: InstallAction::Dismiss, tab: Some(tab), item: None, command: None, target: None, ..click });
    assert_eq!(desk.answer(&mut user), Heard::Done);
    assert!(desk.model()[Sessions].tab(tab).is_err() && desk.model()[Sessions].session(session).is_err());
}

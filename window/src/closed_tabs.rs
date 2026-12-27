//! The tabs the user closed by hand, for Reopen closed tab (⇧⌘T): in this window's memory only, never
//! saved or sent. A close counts once the tab is gone: one that wasn't done after all is forgotten.

use deckhand_protocol::command::Command;
use deckhand_protocol::command::desk::SessionFocus;
use deckhand_protocol::command::pages::BrowserOpen;
use deckhand_protocol::id::{SessionId, TabId};
use deckhand_protocol::text::WebAddress;

const CLOSED_MAX: usize = 10;

/// A tab as it was when its close was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    pub tab: TabId,
    pub session: SessionId,
    /// Opens it again, in `session`.
    pub opens: Command,
    /// The same once that session is gone. `None`: nothing does.
    pub alone: Option<Command>,
}

#[derive(Default)]
pub struct ClosedTabs {
    /// asked to close, and still there
    closing: Vec<Closed>,
    /// the last closed last
    closed: Vec<Closed>,
}

impl ClosedTabs {
    /// The user closes a tab. Asking again is still one.
    pub fn closing(&mut self, closed: Closed) {
        self.cancelled(closed.tab);
        self.closing.push(closed);
    }

    /// Its close was not to be: the tab stays.
    pub fn cancelled(&mut self, tab: TabId) {
        self.closing.retain(|it| it.tab != tab);
    }

    /// The tabs that the core still has.
    pub fn keep(&mut self, is_there: impl Fn(TabId) -> bool) {
        self.closed.extend(self.closing.extract_if(.., |it| !is_there(it.tab)));
        let old = self.closed.len().saturating_sub(CLOSED_MAX);
        self.closed.drain(..old);
    }

    /// Whether one of them can open again, `there` being which sessions are.
    pub fn any(&self, there: impl Fn(SessionId) -> bool) -> bool {
        self.closed.iter().any(|it| it.alone.is_some() || there(it.session))
    }

    /// The last one that can, and what opens it: its session comes to the front first, unless it is
    /// `current`. Those closed after it cannot, and are forgotten.
    pub fn reopen(&mut self, current: Option<SessionId>, there: impl Fn(SessionId) -> bool) -> Option<Vec<Command>> {
        while let Some(Closed { session, opens, alone, .. }) = self.closed.pop() {
            if there(session) {
                let front = (Some(session) != current).then(|| SessionFocus { session }.into());
                return Some(front.into_iter().chain([opens]).collect());
            }
            if let Some(alone) = alone {
                return Some(vec![alone]);
            }
        }
        None
    }
}

/// What opens a browser tab at this address again. None: a blank page, or one of this Mac's loopback,
/// which may be another machine's page whose connection ended with its tab.
pub fn page(url: &str, session: SessionId) -> Option<Command> {
    let host = url.split_once("://").map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    let host = host.map(|host| host.rsplit('@').next().unwrap_or_default()).map(|host| host.split(':').next().unwrap_or_default());
    let url = WebAddress::new(url).ok().filter(|_| !matches!(url, "" | "about:blank") && host != Some("127.0.0.1"))?;
    Some(BrowserOpen { url, session: Some(session) }.into())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn opens(tab: u64, session: Option<u64>) -> Command {
        crate::commands::command(json!({ "type": "file.open", "path": format!("/{tab}"), "session": session.map(session_id) }))
    }
    fn session_id(n: u64) -> SessionId {
        SessionId::here(n)
    }
    fn tab(tab: u64, session: u64) -> Closed {
        Closed { tab: TabId::here(tab), session: session_id(session), opens: opens(tab, Some(session)), alone: None }
    }
    fn front(session: u64) -> Command {
        SessionFocus { session: session_id(session) }.into()
    }

    #[test]
    fn the_last_closed_opens_first_and_a_cancelled_close_is_none() {
        let mut tabs = ClosedTabs::default();
        for id in [1, 2, 2, 3, 4] {
            tabs.closing(tab(id, 7));
        }
        tabs.keep(|_| true);
        assert!(!tabs.any(|_| true), "none is gone yet");
        tabs.cancelled(TabId::here(3u64));
        tabs.keep(|_| false);
        let seven = Some(session_id(7));
        assert!(tabs.any(|s| s == session_id(7)) && !tabs.any(|_| false));
        assert_eq!(tabs.reopen(seven, |_| true), Some(vec![opens(4, Some(7))]));
        assert_eq!(tabs.reopen(None, |_| true), Some(vec![front(7), opens(2, Some(7))]), "its session comes to the front");
        assert_eq!(tabs.reopen(seven, |_| true), Some(vec![opens(1, Some(7))]), "once, however often it was asked");
        assert_eq!(tabs.reopen(seven, |_| true), None);
    }

    #[test]
    fn a_tab_whose_session_closed_is_passed_over() {
        let mut tabs = ClosedTabs::default();
        for one in [tab(1, 7), tab(2, 8), Closed { alone: Some(opens(3, None)), ..tab(3, 9) }] {
            tabs.closing(one);
            tabs.keep(|_| false);
        }
        let (seven, there) = (Some(session_id(7)), |session| session == session_id(7));
        assert_eq!(tabs.reopen(seven, there), Some(vec![opens(3, None)]), "a Files session's file opens by its project");
        assert_eq!(tabs.reopen(seven, there), Some(vec![opens(1, Some(7))]));
        assert_eq!(tabs.reopen(seven, there), None);
    }

    #[test]
    fn only_the_last_ones_are_kept() {
        let mut tabs = ClosedTabs::default();
        for id in 1..=CLOSED_MAX as u64 + 3 {
            tabs.closing(tab(id, 7));
            tabs.keep(|_| false);
        }
        let opened = std::iter::from_fn(|| tabs.reopen(Some(session_id(7)), |_| true)).count();
        assert_eq!(opened, CLOSED_MAX);
    }

    #[test]
    fn a_page_that_may_be_another_machines_does_not_open_again() {
        for url in ["", "about:blank", "http://127.0.0.1:8080/x", "https://127.0.0.1/", "http://me@127.0.0.1", "http://127.0.0.1?x"] {
            assert_eq!(page(url, session_id(7)), None, "{url}");
        }
        for url in ["https://a.test/127.0.0.1", "http://localhost:3000", "https://127.0.0.1.test/"] {
            assert!(matches!(page(url, session_id(7)), Some(Command::BrowserOpen(it)) if it.url.as_str() == url && it.session == Some(session_id(7))), "{url}");
        }
    }
}

//! The tabs the user closed by hand, for Reopen closed tab (⇧⌘T): in this window's memory only, never
//! saved or sent. A close counts once the tab is gone: one that asked first and was cancelled is
//! forgotten. (src/closed_tabs.odin was the Odin window's.)

use serde_json::{Value, json};

const CLOSED_MAX: usize = 10;

/// A tab as it was when its close was asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Closed {
    pub tab_id: u64,
    pub session: u64,
    /// The command that opens it again, in `session`.
    pub open: Value,
    /// Its session closes with its last tab (a Files session): it opens without one then.
    pub outlives: bool,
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
    pub fn closing(&mut self, tab: Closed) {
        self.cancelled(tab.tab_id);
        self.closing.push(tab);
    }

    /// Its close was not to be: the tab stays.
    pub fn cancelled(&mut self, tab_id: u64) {
        self.closing.retain(|t| t.tab_id != tab_id);
    }

    /// Any pending close was called off (e.g. unsent-comments modal cancelled).
    pub fn cancelled_all(&mut self) {
        self.closing.clear();
    }

    /// The core has the tab no more.
    pub fn gone(&mut self, tab_id: u64) {
        if let Some(at) = self.closing.iter().position(|t| t.tab_id == tab_id) {
            self.closed.push(self.closing.remove(at));
            let old = self.closed.len().saturating_sub(CLOSED_MAX);
            self.closed.drain(..old);
        }
    }

    /// Whether one of them can open again, `there` being which sessions are.
    pub fn any(&self, there: impl Fn(u64) -> bool) -> bool {
        self.closed.iter().any(|t| t.outlives || there(t.session))
    }

    /// The last one that can, and what opens it: its session comes to the front first, unless it is
    /// `current`. Those closed after it cannot, and are forgotten.
    pub fn reopen(&mut self, current: u64, there: impl Fn(u64) -> bool) -> Option<Vec<Value>> {
        while let Some(Closed { session, mut open, outlives, .. }) = self.closed.pop() {
            if there(session) {
                open["session"] = session.into();
                let front = (session != current).then(|| json!({ "type": "focus_session", "session": session }));
                return Some(front.into_iter().chain([open]).collect());
            }
            if outlives {
                return Some(vec![open]);
            }
        }
        None
    }
}

/// What opens a browser tab at this address again. None: a blank page, or one of this Mac's loopback,
/// which may be another machine's page whose connection ended with its tab.
pub fn page(url: &str) -> Option<Value> {
    let host = url.split_once("://").map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    let host = host.map(|host| host.rsplit('@').next().unwrap_or_default()).map(|host| host.split(':').next().unwrap_or_default());
    (!matches!(url, "" | "about:blank") && host != Some("127.0.0.1")).then(|| json!({ "type": "browser_open", "url": url }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(tab_id: u64, session: u64) -> Closed {
        Closed { tab_id, session, open: json!({ "type": "open_file", "path": format!("/{tab_id}") }), outlives: false }
    }

    fn opens(tab_id: u64, session: u64) -> Value {
        json!({ "type": "open_file", "path": format!("/{tab_id}"), "session": session })
    }

    #[test]
    fn the_last_closed_opens_first_and_a_cancelled_close_is_none() {
        let mut tabs = ClosedTabs::default();
        for id in [1, 2, 2, 3, 4] {
            tabs.closing(tab(id, 7));
        }
        assert!(!tabs.any(|_| true), "none is gone yet");
        tabs.cancelled(3);
        for id in [1, 2, 3, 4, 5] {
            tabs.gone(id); // (5: not the user's own close)
        }
        assert!(tabs.any(|s| s == 7) && !tabs.any(|_| false));
        assert_eq!(tabs.reopen(7, |_| true), Some(vec![opens(4, 7)]));
        assert_eq!(tabs.reopen(1, |_| true), Some(vec![json!({ "type": "focus_session", "session": 7 }), opens(2, 7)]), "its session comes to the front");
        assert_eq!(tabs.reopen(7, |_| true), Some(vec![opens(1, 7)]), "once, however often it was asked");
        assert_eq!(tabs.reopen(7, |_| true), None);
    }

    #[test]
    fn a_tab_whose_session_closed_is_passed_over() {
        let mut tabs = ClosedTabs::default();
        for one in [tab(1, 7), tab(2, 8), Closed { outlives: true, ..tab(3, 9) }] {
            let id = one.tab_id;
            tabs.closing(one);
            tabs.gone(id);
        }
        let there = |session| session == 7;
        assert_eq!(tabs.reopen(7, there), Some(vec![json!({ "type": "open_file", "path": "/3" })]), "a Files session's file opens by its project");
        assert_eq!(tabs.reopen(7, there), Some(vec![opens(1, 7)]));
        assert_eq!(tabs.reopen(7, there), None);
    }

    #[test]
    fn only_the_last_ones_are_kept() {
        let mut tabs = ClosedTabs::default();
        for id in 1..=CLOSED_MAX as u64 + 3 {
            tabs.closing(tab(id, 7));
            tabs.gone(id);
        }
        let mut opened = 0;
        while tabs.reopen(7, |_| true).is_some() {
            opened += 1;
        }
        assert_eq!(opened, CLOSED_MAX);
    }

    #[test]
    fn a_page_that_may_be_another_machines_does_not_open_again() {
        for url in ["", "about:blank", "http://127.0.0.1:8080/x", "https://127.0.0.1/", "http://me@127.0.0.1", "http://127.0.0.1?x"] {
            assert_eq!(page(url), None, "{url}");
        }
        for url in ["https://a.test/127.0.0.1", "http://localhost:3000", "https://127.0.0.1.test/"] {
            assert_eq!(page(url).unwrap()["url"], url);
        }
    }
}

//! What the core's State says of the sessions, as far as the browser needs it.

use std::collections::BTreeMap;

/// A session the core has open: its browser tabs, and all its pending comments in their order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionRecord {
    pub id: u64,
    pub title: String,
    pub tabs: Vec<TabRecord>,
    /// every tab of the session, of any kind, and the pane it is in: callers are found by their tab
    pub panes: BTreeMap<u64, u64>,
    pub comments: Vec<CommentRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TabRecord {
    pub tab_id: u64,
    pub title: String,
    pub url: String,
    /// a mod's card opened it: its name ("" = no)
    pub opened_by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommentRecord {
    pub id: u64,
    pub tab_id: u64,
    /// its CommentSource's wire name
    pub source: String,
    pub what: String,
    pub text: String,
    pub has_crop: bool,
}

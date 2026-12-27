//! window.request (core → window, src/core/window_hooks.odin): what the core asks the window to do
//! with its files. Nothing is modal: the core never waits on the user.
//!
//!   {"v":1,"type":"window.request","id":"","request":{"op":"view_goto",...}}

use serde::{Deserialize, Serialize};

crate::wire_enum! {
    /// Window_Op, by name: what isn't for a file reads as None, and is ignored.
    pub enum WindowOp {
        None = "none",
        ViewOpen = "view_open",
        ViewGoto = "view_goto",
        ViewDrop = "view_drop",
        ViewMoved = "view_moved",
        WatchFolder = "watch_folder",
    }
}

crate::wire_enum! {
    /// theme_core.odin's Appearance.
    pub enum Appearance { System = "system", Light = "light", Dark = "dark" }
}

/// Optional rich notification metadata (platform.odin's Notify_Meta; grow-only).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct NotifyMeta {
    pub front: bool,
    pub session_id: u64,
    pub tab_id: u64,
    /// "waiting", "finished", "error", "exited", "job", "atlas", "info"
    pub kind: String,
    pub action_item_id: String,
    pub action_item_rev: u64,
    pub job_id: String,
}

/// Window_Request, as much of it as the files need.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowRequest {
    pub op: WindowOp,
    pub tab_id: u64,
    pub path: String,
    pub line: i64,
    pub anchor: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_op_that_is_not_for_a_file_is_ignored() {
        let q: WindowRequest = serde_json::from_str(r#"{"op":"teleport","tab_id":1}"#).unwrap();
        assert_eq!(q.op, WindowOp::None);
    }
}

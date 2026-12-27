//! window.request (core → window) and window.reply (src/core/window_hooks.odin, the window's side
//! in src/window_requests.odin): what the core asks the window to do. Nothing is modal: the core
//! never waits on the user, and over core.sock it waits for a reply at most WINDOW_REPLY_WAIT
//! (250 ms; a late reply is dropped).
//!
//!   {"v":1,"type":"window.request","id":"q3","request":{"op":"open_url",...}}   id "": no reply wanted
//!   {"v":1,"type":"window.reply","id":"q3","reply":{...}}

use serde::{Deserialize, Serialize};

use crate::result::WireResult;

crate::wire_enum! {
    /// Window_Op, in its numbering (frozen: a newer core's op reads as None and is ignored).
    pub enum WindowOp {
        None = "none",
        ClipboardSet = "clipboard_set",
        ClipboardSecret = "clipboard_secret",
        ClipboardClearIf = "clipboard_clear_if",
        OpenUrl = "open_url",
        Reveal = "reveal",
        Appearance = "appearance",
        CopySelection = "copy_selection",
        TermFit = "term_fit",
        ViewOpen = "view_open",
        ViewGoto = "view_goto",
        ViewDrop = "view_drop",
        ViewMoved = "view_moved",
        FilesDeleted = "files_deleted",
        ChangesDiff = "changes_diff",
        ChangesRewind = "changes_rewind",
        CommitMessageClear = "commit_message_clear",
        WatchFolder = "watch_folder",
        WatchSync = "watch_sync",
        SetupSheet = "setup_sheet",
        JobSheet = "job_sheet",
        JobSheetSaved = "job_sheet_saved",
        JobSheetHoldsQuit = "job_sheet_holds_quit",
        Notify = "notify",
        Quit = "quit",
        ViewedFrom = "viewed_from",
        AppBoxes = "app_boxes",
        Sound = "sound",
        PathChanged = "path_changed",
    }
}

crate::wire_enum! {
    /// theme_core.odin's Appearance.
    pub enum Appearance { System = "system", Light = "light", Dark = "dark" }
}

crate::wire_enum! {
    /// What the core tells the first-run sheet (Setup_Sheet_Op).
    pub enum SetupSheetOp { Begin = "begin", ClearError = "clear_error", DetectAgain = "detect_again", Failed = "failed" }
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

/// Window_Request. `kind` (a Tab_Kind union), `job_sheet` and `caller` are the core's own
/// records: passed through as JSON for the lanes that show them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowRequest {
    pub op: WindowOp,
    pub tab_id: u64,
    pub text: String,
    pub path: String,
    pub message: String,
    pub count: i64,
    pub line: i64,
    pub anchor: String,
    pub kind: serde_json::Value,
    pub mode: Appearance,
    pub setup: SetupSheetOp,
    pub job_sheet: serde_json::Value,
    pub caller: serde_json::Value,
    pub notify_meta: NotifyMeta,
}

/// Window_Reply (every field; the core reads a missing one as zero).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowReply {
    pub ok: bool,
    pub count: i64,
    pub cols: u16,
    pub rows: u16,
    pub cell: [f32; 2],
    pub changed: bool,
    pub result: WireResult,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_cores_op_is_ignored() {
        let q: WindowRequest = serde_json::from_str(r#"{"op":"teleport","tab_id":1}"#).unwrap();
        assert_eq!(q.op, WindowOp::None);
        let q: WindowRequest = serde_json::from_str(r#"{"op":4,"text":"https://x"}"#).unwrap();
        assert_eq!(q.op, WindowOp::OpenUrl); // by number too
    }
}

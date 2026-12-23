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

/// What the window does for each request (src/window_requests.odin's window_request_run). Every
/// method has a default that does nothing and answers as no window would, so a host implements
/// only what it shows. Called on the UI thread as requests arrive; nothing may block.
#[allow(unused_variables)]
pub trait WindowHost {
    fn clipboard_set(&mut self, text: &str) {}
    /// Onto the clipboard marked concealed and transient: the change count after it (None: put
    /// there plainly, nothing to clear).
    fn clipboard_secret(&mut self, text: &str) -> Option<i64> {
        self.clipboard_set(text);
        None
    }
    fn clipboard_clear_if(&mut self, count: i64) {}
    fn open_url(&mut self, url: &str) -> bool {
        false
    }
    fn reveal(&mut self, path: &str) {}
    fn set_appearance(&mut self, mode: Appearance) {}
    /// The terminal's selection onto the clipboard; false: none.
    fn copy_selection(&mut self, tab_id: u64) -> bool {
        false
    }
    /// The grid tab_id's pane fits, and its cell size (px); None: no pane yet.
    fn term_fit(&mut self, tab_id: u64) -> Option<(u16, u16, [f32; 2])> {
        None
    }
    fn view_open(&mut self, tab_id: u64, kind: &serde_json::Value, line: i64, anchor: &str) {}
    fn view_goto(&mut self, tab_id: u64, kind: &serde_json::Value, line: i64, anchor: &str) {}
    fn view_drop(&mut self, tab_id: u64) {}
    fn view_moved(&mut self, tab_id: u64, path: &str) {}
    fn files_deleted(&mut self, under: &str) {}
    /// A separate core's own file command changed path; changes_refresh: a Changes action ran in
    /// the checkout at path (its list is read again at once).
    fn path_changed(&mut self, path: &str, changes_refresh: bool) {}
    fn changes_diff(&mut self, tab_id: u64, path: &str, text: &str, message: &str) {}
    fn changes_rewind(&mut self, tab_id: u64) {}
    fn watch_folder(&mut self, path: &str) {}
    fn watch_sync(&mut self) {}
    /// The first-run sheet (Begin: path is the main folder it offers, text how that was found; Failed:
    /// text says why Finish failed).
    fn setup_sheet(&mut self, op: SetupSheetOp, path: &str, text: &str) {}
    /// The job_sheet command: its result and whether anything changed.
    fn job_sheet(&mut self, job_sheet: &serde_json::Value, caller: &serde_json::Value) -> (WireResult, bool) {
        (WireResult { error: "no window".into(), ..Default::default() }, false)
    }
    /// A quit: true when the sheet has changes (it asks to discard them; the quit stops).
    fn job_sheet_holds_quit(&mut self) -> bool {
        false
    }
    /// A separate core's OS notification (title, body), shown by the window.
    fn notify(&mut self, title: &str, body: &str, meta: &NotifyMeta) {}
    /// The core ends on purpose, or let this window go: quit too, never reconnect.
    fn quit(&mut self, why: &str) {}
    /// Another machine's Deckhand (or a paired browser) took the core: Take back, or quit.
    fn viewed_from(&mut self, machine: &str, browser: bool) {}
    fn app_boxes(&mut self, tab_id: u64, boxes_json: &str) {}
    fn sound(&mut self, name: &str) {}
}

/// What a request asks, done; its reply (window_request_run, op for op).
pub fn run_request(host: &mut (impl WindowHost + ?Sized), q: &WindowRequest) -> WindowReply {
    let mut r = WindowReply::default();
    match q.op {
        WindowOp::None => {}
        WindowOp::ClipboardSet => host.clipboard_set(&q.text),
        WindowOp::ClipboardSecret => {
            if let Some(n) = host.clipboard_secret(&q.text) {
                r.count = n;
                r.ok = true;
            }
        }
        WindowOp::ClipboardClearIf => host.clipboard_clear_if(q.count),
        WindowOp::OpenUrl => r.ok = host.open_url(&q.text),
        WindowOp::Reveal => host.reveal(&q.path),
        WindowOp::Appearance => host.set_appearance(q.mode),
        WindowOp::CopySelection => r.ok = host.copy_selection(q.tab_id),
        WindowOp::TermFit => {
            if let Some((cols, rows, cell)) = host.term_fit(q.tab_id) {
                (r.cols, r.rows, r.cell, r.ok) = (cols, rows, cell, true);
            }
        }
        WindowOp::ViewOpen => host.view_open(q.tab_id, &q.kind, q.line, &q.anchor),
        WindowOp::ViewGoto => host.view_goto(q.tab_id, &q.kind, q.line, &q.anchor),
        WindowOp::ViewDrop => host.view_drop(q.tab_id),
        WindowOp::ViewMoved => host.view_moved(q.tab_id, &q.path),
        WindowOp::FilesDeleted => host.files_deleted(&q.path),
        WindowOp::PathChanged => host.path_changed(&q.path, q.count == 1),
        WindowOp::ChangesDiff => host.changes_diff(q.tab_id, &q.path, &q.text, &q.message),
        WindowOp::ChangesRewind => host.changes_rewind(q.tab_id),
        WindowOp::CommitMessageClear => {} // the Changes list's commit field went with the Odin screens
        WindowOp::WatchFolder => host.watch_folder(&q.path),
        WindowOp::WatchSync => host.watch_sync(),
        WindowOp::SetupSheet => host.setup_sheet(q.setup, &q.path, &q.text),
        WindowOp::JobSheet => (r.result, r.changed) = host.job_sheet(&q.job_sheet, &q.caller),
        WindowOp::JobSheetSaved => r.ok = false,
        WindowOp::JobSheetHoldsQuit => r.ok = host.job_sheet_holds_quit(),
        WindowOp::Notify => {
            // count 1: an "always" one, shown also in front
            let mut meta = q.notify_meta.clone();
            if q.count == 1 {
                meta.front = true;
            }
            host.notify(&q.text, &q.message, &meta);
        }
        WindowOp::Quit => host.quit(&q.text),
        WindowOp::ViewedFrom => host.viewed_from(&q.text, q.count == 1),
        WindowOp::AppBoxes => host.app_boxes(q.tab_id, &q.text),
        WindowOp::Sound => host.sound(&q.text),
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Records each call, and answers yes to everything that can be answered.
    #[derive(Default)]
    struct Rec(Vec<String>);

    impl WindowHost for Rec {
        fn clipboard_set(&mut self, t: &str) {
            self.0.push(format!("clipboard_set {t}"))
        }
        fn clipboard_secret(&mut self, t: &str) -> Option<i64> {
            self.0.push(format!("clipboard_secret {t}"));
            Some(42)
        }
        fn clipboard_clear_if(&mut self, n: i64) {
            self.0.push(format!("clipboard_clear_if {n}"))
        }
        fn open_url(&mut self, u: &str) -> bool {
            self.0.push(format!("open_url {u}"));
            true
        }
        fn reveal(&mut self, p: &str) {
            self.0.push(format!("reveal {p}"))
        }
        fn set_appearance(&mut self, m: Appearance) {
            self.0.push(format!("appearance {}", m.wire_name()))
        }
        fn copy_selection(&mut self, t: u64) -> bool {
            self.0.push(format!("copy_selection {t}"));
            true
        }
        fn term_fit(&mut self, t: u64) -> Option<(u16, u16, [f32; 2])> {
            self.0.push(format!("term_fit {t}"));
            Some((80, 24, [8.0, 16.0]))
        }
        fn view_open(&mut self, t: u64, _k: &serde_json::Value, l: i64, a: &str) {
            self.0.push(format!("view_open {t} {l} {a}"))
        }
        fn view_goto(&mut self, t: u64, _k: &serde_json::Value, l: i64, a: &str) {
            self.0.push(format!("view_goto {t} {l} {a}"))
        }
        fn view_drop(&mut self, t: u64) {
            self.0.push(format!("view_drop {t}"))
        }
        fn view_moved(&mut self, t: u64, p: &str) {
            self.0.push(format!("view_moved {t} {p}"))
        }
        fn files_deleted(&mut self, p: &str) {
            self.0.push(format!("files_deleted {p}"))
        }
        fn path_changed(&mut self, p: &str, c: bool) {
            self.0.push(format!("path_changed {p} {c}"))
        }
        fn changes_diff(&mut self, t: u64, p: &str, x: &str, m: &str) {
            self.0.push(format!("changes_diff {t} {p} {x} {m}"))
        }
        fn changes_rewind(&mut self, t: u64) {
            self.0.push(format!("changes_rewind {t}"))
        }
        fn watch_folder(&mut self, p: &str) {
            self.0.push(format!("watch_folder {p}"))
        }
        fn watch_sync(&mut self) {
            self.0.push("watch_sync".into())
        }
        fn setup_sheet(&mut self, op: SetupSheetOp, p: &str, t: &str) {
            self.0.push(format!("setup_sheet {} {p} {t}", op.wire_name()))
        }
        fn job_sheet(&mut self, _j: &serde_json::Value, _c: &serde_json::Value) -> (WireResult, bool) {
            self.0.push("job_sheet".into());
            (WireResult { ok: true, ..Default::default() }, true)
        }
        fn job_sheet_holds_quit(&mut self) -> bool {
            self.0.push("job_sheet_holds_quit".into());
            true
        }
        fn notify(&mut self, t: &str, b: &str, m: &NotifyMeta) {
            self.0.push(format!("notify {t} {b} front={}", m.front))
        }
        fn quit(&mut self, w: &str) {
            self.0.push(format!("quit {w}"))
        }
        fn viewed_from(&mut self, m: &str, b: bool) {
            self.0.push(format!("viewed_from {m} {b}"))
        }
        fn app_boxes(&mut self, t: u64, x: &str) {
            self.0.push(format!("app_boxes {t} {x}"))
        }
        fn sound(&mut self, n: &str) {
            self.0.push(format!("sound {n}"))
        }
    }

    fn req(op: WindowOp) -> WindowRequest {
        WindowRequest { op, tab_id: 7, text: "T".into(), path: "/P".into(), message: "M".into(), count: 1, line: 3, anchor: "a".into(), ..Default::default() }
    }

    // Every op reaches its own method, and the ones with an answer put it in the reply's fields.
    #[test]
    fn every_op_dispatches_and_answers() {
        let want: &[(WindowOp, &str, WindowReply)] = &[
            (WindowOp::None, "", WindowReply::default()),
            (WindowOp::ClipboardSet, "clipboard_set T", WindowReply::default()),
            (WindowOp::ClipboardSecret, "clipboard_secret T", WindowReply { ok: true, count: 42, ..Default::default() }),
            (WindowOp::ClipboardClearIf, "clipboard_clear_if 1", WindowReply::default()),
            (WindowOp::OpenUrl, "open_url T", WindowReply { ok: true, ..Default::default() }),
            (WindowOp::Reveal, "reveal /P", WindowReply::default()),
            (WindowOp::Appearance, "appearance system", WindowReply::default()),
            (WindowOp::CopySelection, "copy_selection 7", WindowReply { ok: true, ..Default::default() }),
            (WindowOp::TermFit, "term_fit 7", WindowReply { ok: true, cols: 80, rows: 24, cell: [8.0, 16.0], ..Default::default() }),
            (WindowOp::ViewOpen, "view_open 7 3 a", WindowReply::default()),
            (WindowOp::ViewGoto, "view_goto 7 3 a", WindowReply::default()),
            (WindowOp::ViewDrop, "view_drop 7", WindowReply::default()),
            (WindowOp::ViewMoved, "view_moved 7 /P", WindowReply::default()),
            (WindowOp::FilesDeleted, "files_deleted /P", WindowReply::default()),
            (WindowOp::ChangesDiff, "changes_diff 7 /P T M", WindowReply::default()),
            (WindowOp::ChangesRewind, "changes_rewind 7", WindowReply::default()),
            (WindowOp::CommitMessageClear, "", WindowReply::default()),
            (WindowOp::WatchFolder, "watch_folder /P", WindowReply::default()),
            (WindowOp::WatchSync, "watch_sync", WindowReply::default()),
            (WindowOp::SetupSheet, "setup_sheet begin /P T", WindowReply::default()),
            (WindowOp::JobSheet, "job_sheet", WindowReply { changed: true, result: WireResult { ok: true, ..Default::default() }, ..Default::default() }),
            (WindowOp::JobSheetSaved, "", WindowReply::default()),
            (WindowOp::JobSheetHoldsQuit, "job_sheet_holds_quit", WindowReply { ok: true, ..Default::default() }),
            (WindowOp::Notify, "notify T M front=true", WindowReply::default()),
            (WindowOp::Quit, "quit T", WindowReply::default()),
            (WindowOp::ViewedFrom, "viewed_from T true", WindowReply::default()),
            (WindowOp::AppBoxes, "app_boxes 7 T", WindowReply::default()),
            (WindowOp::Sound, "sound T", WindowReply::default()),
            (WindowOp::PathChanged, "path_changed /P true", WindowReply::default()),
        ];
        assert_eq!(want.len(), WindowOp::ALL.len(), "every op has a row");
        for (op, call, reply) in want {
            let mut h = Rec::default();
            // the request as the core sends it, read back
            let text = serde_json::to_string(&req(*op)).unwrap();
            let q: WindowRequest = serde_json::from_str(&text).unwrap();
            assert_eq!(q.op, *op);
            let got = run_request(&mut h, &q);
            assert_eq!(h.0, if call.is_empty() { vec![] } else { vec![call.to_string()] }, "{}", op.wire_name());
            assert_eq!(&got, reply, "{}", op.wire_name());
        }
    }

    // A host that implements nothing answers as no window would: never ok.
    #[test]
    fn default_host_answers_nothing() {
        struct Bare;
        impl WindowHost for Bare {}
        for op in WindowOp::ALL {
            let r = run_request(&mut Bare, &req(*op));
            assert!(!r.ok, "{}", op.wire_name());
        }
    }

    #[test]
    fn a_newer_cores_op_is_ignored() {
        let q: WindowRequest = serde_json::from_str(r#"{"op":"teleport","tab_id":1}"#).unwrap();
        assert_eq!(q.op, WindowOp::None);
        let q: WindowRequest = serde_json::from_str(r#"{"op":4,"text":"https://x"}"#).unwrap();
        assert_eq!(q.op, WindowOp::OpenUrl); // by number too
    }
}

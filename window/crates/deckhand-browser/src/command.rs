//! The browser commands the core hands the window (tab_host.call: `{"browser_click":{…}}`), with
//! the core's field names (src/core/browser_{nav,polish,agent,act}_core.odin). A field left out
//! reads as zero.

use deckhand_wire::result::CommandResult;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::text;

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Target {
    pub selector: String,
    pub x: f32,
    pub y: f32,
    pub has_xy: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

macro_rules! commands {
    ($($(#[$doc:meta])* $name:ident { $($field:ident: $ty:ty),* $(,)? }),+ $(,)?) => {
        /// `tab_id` is the tab a command is about; `browser_open`'s and `browser_popup`'s new one comes
        /// beside the command.
        #[derive(Clone, PartialEq, Deserialize)]
        #[serde(rename_all = "snake_case")]
        pub enum Command {
            $($(#[$doc])* $name { $(#[serde(default)] $field: $ty),* }),+
        }
    };
}

commands! {
    BrowserOpen { session: u64, url: String },
    BrowserNavigate { tab_id: u64, url: String },
    BrowserBack { tab_id: u64 },
    BrowserForward { tab_id: u64 },
    BrowserReload { tab_id: u64 },
    BrowserStop { tab_id: u64 },
    BrowserPopup { tab_id: u64, open: bool },
    BrowserZoom { tab_id: u64, step: String },
    BrowserFind { tab_id: u64, text: String, back: bool },
    BrowserFindClose { tab_id: u64 },
    BrowserDialog { tab_id: u64, ok: bool, text: String },
    BrowserPermission { tab_id: u64, allow: bool },
    BrowserEdit { tab_id: u64, op: String },
    BrowserDevtools { tab_id: u64, x: i32, y: i32, close: bool },
    BrowserExternal { tab_id: u64 },
    BrowserDownload { download_id: u64, op: String },
    BrowserTabs { session: u64 },
    BrowserComments { tab_id: u64, session: u64 },
    BrowserRead { tab_id: u64, mode: String, selector: String, max: i64 },
    BrowserScreenshot { tab_id: u64, rect: Rect, has_rect: bool },
    BrowserPageWait { tab_id: u64, what: String, value: String, timeout_ms: i64 },
    BrowserConsole { tab_id: u64, since: u64, limit: i64 },
    BrowserNetwork { tab_id: u64, since: u64, limit: i64 },
    BrowserAgentStop { tab_id: u64 },
    BrowserAgentTakeOver { tab_id: u64, on: bool },
    BrowserClick { tab_id: u64, target: Target, button: String, double: bool, modifiers: u32 },
    BrowserHover { tab_id: u64, target: Target },
    BrowserScroll { tab_id: u64, target: Target, dx: f32, dy: f32 },
    BrowserType { tab_id: u64, selector: String, text: String, clear: bool, submit: bool },
    BrowserPress { tab_id: u64, selector: String, keys: String },
    BrowserSelect { tab_id: u64, selector: String, label: String, value: String, has_label: bool, has_value: bool },
    BrowserUpload { tab_id: u64, selector: String, paths: Vec<String> },
    BrowserUploadAnswer { tab_id: u64, allow: bool },
    /// the requester of a pending action or read is gone (closed: its connection), or cancelled it
    RequestCancel { request_id: u64, closed: bool },
}

impl Command {
    /// None: not a browser command (another surface's). Err: one, but not one this window can read.
    pub fn parse(command: &Value) -> Option<Result<Self, String>> {
        let (name, _) = command.as_object().filter(|c| c.len() == 1)?.iter().next()?;
        if !name.starts_with("browser_") && name != "request_cancel" {
            return None;
        }
        Some(Self::deserialize(command).map_err(|e| {
            // (serde may quote the value: only its kind of complaint is passed on)
            let why = if e.to_string().starts_with("unknown variant") { "unknown command" } else { "a field has the wrong type" };
            format!("the window cannot read the call: {why} ({name})")
        }))
    }
}

/// For the log: what a user or an agent typed, answered or uploads is only counted.
impl std::fmt::Debug for Command {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BrowserOpen { session, url } => write!(f, "browser_open session={session} url={}", text::redacted(url)),
            Self::BrowserNavigate { tab_id, url } => write!(f, "browser_navigate tab={tab_id} url={}", text::redacted(url)),
            Self::BrowserType { tab_id, selector, text, .. } => write!(f, "browser_type tab={tab_id} selector={selector:?} text_bytes={}", text.len()),
            Self::BrowserUpload { tab_id, selector, paths } => write!(f, "browser_upload tab={tab_id} selector={selector:?} files={}", paths.len()),
            Self::BrowserDialog { tab_id, ok, text } => write!(f, "browser_dialog tab={tab_id} ok={ok} text_bytes={}", text.len()),
            other => write!(f, "{} tab={}", other.name(), other.tab_id()),
        }
    }
}

impl Command {
    pub fn name(&self) -> &'static str {
        match self {
            Self::BrowserOpen { .. } => "browser_open",
            Self::BrowserNavigate { .. } => "browser_navigate",
            Self::BrowserBack { .. } => "browser_back",
            Self::BrowserForward { .. } => "browser_forward",
            Self::BrowserReload { .. } => "browser_reload",
            Self::BrowserStop { .. } => "browser_stop",
            Self::BrowserPopup { .. } => "browser_popup",
            Self::BrowserZoom { .. } => "browser_zoom",
            Self::BrowserFind { .. } => "browser_find",
            Self::BrowserFindClose { .. } => "browser_find_close",
            Self::BrowserDialog { .. } => "browser_dialog",
            Self::BrowserPermission { .. } => "browser_permission",
            Self::BrowserEdit { .. } => "browser_edit",
            Self::BrowserDevtools { .. } => "browser_devtools",
            Self::BrowserExternal { .. } => "browser_external",
            Self::BrowserDownload { .. } => "browser_download",
            Self::BrowserTabs { .. } => "browser_tabs",
            Self::BrowserComments { .. } => "browser_comments",
            Self::BrowserRead { .. } => "browser_read",
            Self::BrowserScreenshot { .. } => "browser_screenshot",
            Self::BrowserPageWait { .. } => "browser_page_wait",
            Self::BrowserConsole { .. } => "browser_console",
            Self::BrowserNetwork { .. } => "browser_network",
            Self::BrowserAgentStop { .. } => "browser_agent_stop",
            Self::BrowserAgentTakeOver { .. } => "browser_agent_take_over",
            Self::BrowserClick { .. } => "browser_click",
            Self::BrowserHover { .. } => "browser_hover",
            Self::BrowserScroll { .. } => "browser_scroll",
            Self::BrowserType { .. } => "browser_type",
            Self::BrowserPress { .. } => "browser_press",
            Self::BrowserSelect { .. } => "browser_select",
            Self::BrowserUpload { .. } => "browser_upload",
            Self::BrowserUploadAnswer { .. } => "browser_upload_answer",
            Self::RequestCancel { .. } => "request_cancel",
        }
    }

    /// 0: none.
    pub fn tab_id(&self) -> u64 {
        match self {
            Self::BrowserOpen { .. } | Self::BrowserDownload { .. } | Self::BrowserTabs { .. } | Self::RequestCancel { .. } => 0,
            Self::BrowserNavigate { tab_id, .. }
            | Self::BrowserBack { tab_id }
            | Self::BrowserForward { tab_id }
            | Self::BrowserReload { tab_id }
            | Self::BrowserStop { tab_id }
            | Self::BrowserPopup { tab_id, .. }
            | Self::BrowserZoom { tab_id, .. }
            | Self::BrowserFind { tab_id, .. }
            | Self::BrowserFindClose { tab_id }
            | Self::BrowserDialog { tab_id, .. }
            | Self::BrowserPermission { tab_id, .. }
            | Self::BrowserEdit { tab_id, .. }
            | Self::BrowserDevtools { tab_id, .. }
            | Self::BrowserExternal { tab_id }
            | Self::BrowserComments { tab_id, .. }
            | Self::BrowserRead { tab_id, .. }
            | Self::BrowserScreenshot { tab_id, .. }
            | Self::BrowserPageWait { tab_id, .. }
            | Self::BrowserConsole { tab_id, .. }
            | Self::BrowserNetwork { tab_id, .. }
            | Self::BrowserAgentStop { tab_id }
            | Self::BrowserAgentTakeOver { tab_id, .. }
            | Self::BrowserClick { tab_id, .. }
            | Self::BrowserHover { tab_id, .. }
            | Self::BrowserScroll { tab_id, .. }
            | Self::BrowserType { tab_id, .. }
            | Self::BrowserPress { tab_id, .. }
            | Self::BrowserSelect { tab_id, .. }
            | Self::BrowserUpload { tab_id, .. }
            | Self::BrowserUploadAnswer { tab_id, .. } => *tab_id,
        }
    }
}

// ---- answers ----

pub fn done(value: Value) -> CommandResult {
    CommandResult { data: serde_json::value::to_raw_value(&value).ok(), ..CommandResult::ok() }
}

/// A refusal a program can tell apart: `{"code":…}` is its data.
pub fn refused(code: &str, why: impl Into<String>) -> CommandResult {
    CommandResult { data: serde_json::value::to_raw_value(&json!({ "code": code })).ok(), ..CommandResult::fail(why) }
}

pub fn pending() -> CommandResult {
    CommandResult { pending: true, ..CommandResult::ok() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_are_read_as_the_core_writes_them() {
        let read = |v: Value| Command::parse(&v).unwrap().unwrap();
        assert_eq!(
            read(json!({"browser_click": {"tab_id": 4, "target": {"selector": "a#x", "x": 0, "y": 0, "has_xy": false}, "button": "right", "double": true, "modifiers": 8}})),
            Command::BrowserClick { tab_id: 4, target: Target { selector: "a#x".into(), ..Default::default() }, button: "right".into(), double: true, modifiers: 8 }
        );
        assert_eq!(read(json!({"browser_page_wait": {"tab_id": 1, "what": "text", "value": "x"}})), Command::BrowserPageWait { tab_id: 1, what: "text".into(), value: "x".into(), timeout_ms: 0 });
        assert_eq!(read(json!({"browser_back": {"tab_id": 3}})).tab_id(), 3);
        assert_eq!(read(json!({"request_cancel": {"request_id": 9, "closed": true}})), Command::RequestCancel { request_id: 9, closed: true });
    }

    #[test]
    fn what_cannot_be_read_is_answered_without_its_values() {
        for other in [json!({"app_call": {}}), json!({}), json!([]), json!({"browser_back": {}, "x": {}})] {
            assert!(Command::parse(&other).is_none());
        }
        let bad = Command::parse(&json!({"browser_type": {"tab_id": "hunter2"}})).unwrap().unwrap_err();
        assert!(bad.starts_with("the window cannot read the call: ") && !bad.contains("hunter2"), "{bad}");
        assert!(Command::parse(&json!({"browser_fly": {}})).unwrap().unwrap_err().contains("unknown command (browser_fly)"));
    }

    #[test]
    fn the_log_never_has_what_was_typed() {
        let log = |v: Value| format!("{:?}", Command::parse(&v).unwrap().unwrap());
        assert_eq!(log(json!({"browser_type": {"tab_id": 1, "text": "hunter2"}})), "browser_type tab=1 selector=\"\" text_bytes=7");
        for v in [
            json!({"browser_navigate": {"tab_id": 1, "url": "https://me:hunter2@a.b/?code=hunter2#hunter2"}}),
            json!({"browser_open": {"url": "https://a.b/?hunter2"}}),
            json!({"browser_dialog": {"ok": true, "text": "hunter2"}}),
            json!({"browser_upload": {"paths": ["/hunter2"]}}),
            json!({"browser_select": {"value": "hunter2", "has_value": true}}),
            json!({"browser_find": {"text": "hunter2"}}),
            json!({"browser_press": {"keys": "hunter2"}}),
        ] {
            assert!(!log(v.clone()).contains("hunter2"), "{v}");
        }
    }
}

//! WINDOW_COMMANDS (src/core/window_link.odin): the internal commands the window may send as
//! `window.command`, run by the core with the internal caller. Nothing else is decoded from
//! window.command. On the wire each is `{"<type, lowercased>": {every field}}`.

use serde::{Deserialize, Serialize};

crate::wire_enum! {
    /// comments.odin's Comment_Source.
    pub enum CommentSource { Browser = "browser", App = "app", Code = "code", Ui = "ui" }
}

crate::wire_enum! {
    /// harness_adapters.odin's Harness.
    pub enum Harness { Pi = "pi", Claude = "claude", Codex = "codex", Agy = "agy", Copilot = "copilot" }
}

crate::wire_enum! {
    /// app_tab_core.odin's App_Socket_Op.
    pub enum AppSocketOp { Mint = "mint", Send = "send", Forget = "forget" }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCommand {
    /// a comment the user made on a page, an app or code
    CommentAdd {
        #[serde(default)]
        source: CommentSource,
        #[serde(default)]
        tab_id: u64,
        #[serde(default)]
        what: String,
        #[serde(default)]
        text: String,
        #[serde(default)]
        crop: String,
        #[serde(default)]
        file: String,
        #[serde(default)]
        line: i64,
        #[serde(default)]
        end_line: i64,
        #[serde(default)]
        hunk: String,
    },
    /// a window widget took the keyboard (sheets, browser fields)
    FocusTake {
        #[serde(default)]
        widget: String,
    },
    /// ...and let it go (widget "": changes nothing, the barrier's no-op)
    FocusRelease {
        #[serde(default)]
        widget: String,
    },
    /// a New session picker row was chosen
    SetLastHarness {
        #[serde(default)]
        harness: Harness,
    },
    /// an editor's git HEAD read
    GitHeadDone {
        #[serde(default)]
        tab_id: u64,
        #[serde(default)]
        r#gen: u64,
        #[serde(default)]
        path: String,
        #[serde(default)]
        in_repo: bool,
        #[serde(default)]
        tracked: bool,
        #[serde(default)]
        head: String,
    },
    /// the OS switched light or dark
    SystemAppearance {
        #[serde(default)]
        light: bool,
    },
    /// the window came to the front: the session on screen is seen
    NotificationsMarkRead {
        #[serde(default)]
        id: u64,
        #[serde(default)]
        session: u64,
        #[serde(default)]
        all: bool,
    },
    /// ...and its tabs' finished marks
    SetUnread {
        #[serde(default)]
        tab_id: u64,
        #[serde(default)]
        pi_session_id: String,
        #[serde(default)]
        unread: bool,
    },
    /// the user typed in a Claude tab's prompt
    ClaudeTyped {
        #[serde(default)]
        tab_id: u64,
    },
    /// and closed a Claude tab's status banner
    ClaudeStatusDismiss {
        #[serde(default)]
        tab_id: u64,
    },
    /// an app tab's token, a line to its program, its connection forgotten
    AppSocket {
        #[serde(default)]
        tab_id: u64,
        #[serde(default)]
        op: AppSocketOp,
        #[serde(default)]
        line: String,
    },
    /// the setup sheet's Install, Update or Close
    HarnessInstall {
        #[serde(default)]
        item: String,
        #[serde(default)]
        command: String,
        #[serde(default)]
        dismiss: bool,
    },
    /// what the window's file watcher saw: each path with its FSEvents flags (watcher.rs)
    FsChanged {
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        flags: Vec<u32>,
    },
    /// the palette's Restart session holder
    HolderRestart {},
    /// an editor's Reload the user chose
    DocReload {
        #[serde(default)]
        doc_id: u64,
        #[serde(default)]
        confirm: String,
    },
}

impl WindowCommand {
    /// Every command's wire name, in WINDOW_COMMANDS order.
    pub const NAMES: [&'static str; 15] = [
        "comment_add",
        "focus_take",
        "focus_release",
        "set_last_harness",
        "git_head_done",
        "system_appearance",
        "notifications_mark_read",
        "set_unread",
        "claude_typed",
        "claude_status_dismiss",
        "app_socket",
        "harness_install",
        "fs_changed",
        "holder_restart",
        "doc_reload",
    ];

    pub fn name(&self) -> &'static str {
        use WindowCommand::*;
        let i = match self {
            CommentAdd { .. } => 0,
            FocusTake { .. } => 1,
            FocusRelease { .. } => 2,
            SetLastHarness { .. } => 3,
            GitHeadDone { .. } => 4,
            SystemAppearance { .. } => 5,
            NotificationsMarkRead { .. } => 6,
            SetUnread { .. } => 7,
            ClaudeTyped { .. } => 8,
            ClaudeStatusDismiss { .. } => 9,
            AppSocket { .. } => 10,
            HarnessInstall { .. } => 11,
            FsChanged { .. } => 12,
            HolderRestart {} => 13,
            DocReload { .. } => 14,
        };
        Self::NAMES[i]
    }

    /// The `{"<name>": {...}}` object window.command carries.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a window command always encodes")
    }
}

#[cfg(test)]
pub(crate) fn one_of_each() -> Vec<WindowCommand> {
    use WindowCommand::*;
    vec![
        CommentAdd { source: CommentSource::Code, tab_id: 7, what: "line".into(), text: "fix".into(), crop: String::new(), file: "/p/a.rs".into(), line: 3, end_line: 4, hunk: "@@".into() },
        FocusTake { widget: "sheet".into() },
        FocusRelease { widget: String::new() },
        SetLastHarness { harness: Harness::Codex },
        GitHeadDone { tab_id: 2, r#gen: 9, path: "/p".into(), in_repo: true, tracked: true, head: "main".into() },
        SystemAppearance { light: true },
        NotificationsMarkRead { id: 0, session: 5, all: false },
        SetUnread { tab_id: 5, pi_session_id: String::new(), unread: false },
        ClaudeTyped { tab_id: 8 },
        ClaudeStatusDismiss { tab_id: 8 },
        AppSocket { tab_id: 3, op: AppSocketOp::Send, line: "{}".into() },
        HarnessInstall { item: "pi".into(), command: "npm i -g pi".into(), dismiss: false },
        FsChanged { paths: vec!["/p/a".into()], flags: vec![0x100] },
        HolderRestart {},
        DocReload { doc_id: 11, confirm: String::new() },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_fifteen_encode_as_one_lowercased_key_and_round_trip() {
        let all = one_of_each();
        assert_eq!(all.len(), 15);
        let mut seen = Vec::new();
        for c in &all {
            let v: serde_json::Value = serde_json::from_str(&c.to_json()).unwrap();
            let obj = v.as_object().unwrap();
            assert_eq!(obj.len(), 1);
            let (k, fields) = obj.iter().next().unwrap();
            assert_eq!(k, c.name());
            assert!(fields.is_object(), "{k}: fields are an object");
            assert_eq!(serde_json::from_value::<WindowCommand>(v.clone()).unwrap(), *c);
            seen.push(k.clone());
        }
        assert_eq!(seen, WindowCommand::NAMES);
    }

    #[test]
    fn exact_shapes_the_core_decodes() {
        assert_eq!(WindowCommand::HolderRestart {}.to_json(), r#"{"holder_restart":{}}"#);
        assert_eq!(WindowCommand::FocusRelease { widget: String::new() }.to_json(), r#"{"focus_release":{"widget":""}}"#);
        assert_eq!(WindowCommand::FsChanged { paths: vec!["/a".into()], flags: vec![256] }.to_json(), r#"{"fs_changed":{"paths":["/a"],"flags":[256]}}"#);
        assert_eq!(
            WindowCommand::GitHeadDone { tab_id: 1, r#gen: 2, path: "p".into(), in_repo: true, tracked: false, head: "h".into() }.to_json(),
            r#"{"git_head_done":{"tab_id":1,"gen":2,"path":"p","in_repo":true,"tracked":false,"head":"h"}}"#
        );
        // missing fields read as zero, as wire_read does
        let c: WindowCommand = serde_json::from_str(r#"{"set_unread":{"tab_id":4}}"#).unwrap();
        assert_eq!(c, WindowCommand::SetUnread { tab_id: 4, pi_session_id: String::new(), unread: false });
    }
}

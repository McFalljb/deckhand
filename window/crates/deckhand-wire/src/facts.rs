//! window.facts and window.tab_facts: what only the window knows (src/core/window_hooks.odin's
//! Window_Facts, Tab_Facts). The window sends them whenever they changed, so the core reads its
//! own copy and never asks. Field names and order are the Odin structs' (the core's reflected
//! codec reads them; a field left out reads as zero).

use serde::{Deserialize, Serialize};

crate::wire_enum! {
    /// The first-run sheet's step (ui_setup_core.odin's Setup_Step).
    pub enum SetupStep {
        Agents = "agents",
        Main = "main",
        Chats = "chats",
        Accounts = "accounts",
        AgyAccounts = "agy_accounts",
        Folders = "folders",
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupAccount {
    pub dir: String,
    pub label: String,
    pub orig_label: String,
    pub keep: bool,
    pub was_kept: bool,
    pub fixed: bool,
    pub hand: bool,
    pub marked: bool,
    pub name: String,
}

/// The first-run sheet as get_state shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    pub step: SetupStep,
    pub steps: i64,
    pub err: String,
    pub acct_show: bool,
    pub accounts: Vec<SetupAccount>,
    pub acct_default: i64,
    pub acct_msg: String,
    pub agy_show: bool,
    pub agy_accounts: Vec<SetupAccount>,
    pub agy_default: i64,
}

/// A pane's rects in framebuffer px (Pane.rect and Pane.frame; not on the state wire).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PaneFact {
    pub session: u64,
    pub pane: u64,
    pub rect: [f32; 4],
    pub frame: [f32; 4],
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowFacts {
    /// local effective-default observation; never an account identifier
    pub case_reject_ns: i64,
    /// the window has the keyboard
    pub active: bool,
    /// framebuffer px per logical px (0 = not known)
    pub dpi: f32,
    /// the screen's maximum frames per second (0 = not known)
    pub fps: i64,
    pub scale: f32,
    /// app tabs' frame channels: the service ("" = none) and the GPU's registry id
    pub frames_service: String,
    pub frames_device: u64,
    pub job_sheet_open: bool,
    pub setup: Option<SetupState>,
    /// each buffer with unsaved changes: its file's path ("" = none yet)
    pub unsaved: Vec<String>,
    /// the panes' area: w, h (px) and scale
    pub centre: [f32; 3],
    pub panes: Vec<PaneFact>,
    /// this window's own executable (the app bundle Deckhand's updates replace)
    pub exe: String,
    /// hidden (⌘H) or minimised
    pub hidden: bool,
    /// the USAGE section is drawn unfolded
    pub usage_visible: bool,
}

/// An app tab's window side (App_View).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppView {
    pub frames: u64,
    pub inspect: bool,
    pub has_ring: bool,
    pub ring_gen: u32,
    pub ring_w: i64,
    pub ring_h: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct MdFacts {
    pub line: i64,
    pub links: i64,
    pub headings: i64,
    /// -1: no find bar on the preview
    pub matches: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TabFacts {
    /// a browser tab's page facts (browser_facts.odin: W1-D's to fill), passed through as JSON
    pub browser: Option<serde_json::Value>,
    /// open | waiting | unloaded | closed | opening ("" = none)
    pub page: String,
    pub app: Option<AppView>,
    /// an app tab's frame channel key, hex ("" = none)
    pub frames_key: String,
    pub md: Option<MdFacts>,
    /// an editor tab's buffer has unsaved changes
    pub dirty: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_facts_keys_are_the_odin_fields_in_order() {
        let f = WindowFacts { exe: "/Applications/Deckhand.app".into(), unsaved: vec!["/p/a.rs".into()], ..Default::default() };
        let v = serde_json::to_value(&f).unwrap();
        let keys: Vec<&str> = v.as_object().unwrap().keys().map(String::as_str).collect();
        let want = ["active", "case_reject_ns", "centre", "dpi", "exe", "fps", "frames_device", "frames_service", "hidden", "job_sheet_open", "panes", "scale", "setup", "unsaved", "usage_visible"];
        let mut sorted = keys.clone();
        sorted.sort();
        assert_eq!(sorted, want);
        // the order serde writes is the struct's (Odin's)
        let text = serde_json::to_string(&f).unwrap();
        assert!(text.starts_with(r#"{"case_reject_ns":0,"active":false,"dpi":0.0"#), "{text}");
        assert!(text.contains(r#""setup":null"#)); // Maybe(T) nil
        // missing fields read as zero; unknown ones are ignored
        let back: WindowFacts = serde_json::from_str(r#"{"exe":"x","newer_field":1}"#).unwrap();
        assert_eq!(back.exe, "x");
        assert_eq!(serde_json::from_str::<WindowFacts>(&text).unwrap(), f);
    }

    #[test]
    fn tab_facts_round_trip() {
        let t = TabFacts {
            frames_key: "ab12".into(),
            dirty: true,
            md: Some(MdFacts { matches: -1, ..Default::default() }),
            app: Some(AppView { has_ring: true, ring_gen: 3, ring_w: 640, ring_h: 480, ..Default::default() }),
            browser: Some(serde_json::json!({"zoom": 1.25})),
            ..Default::default()
        };
        let text = serde_json::to_string(&t).unwrap();
        assert_eq!(serde_json::from_str::<TabFacts>(&text).unwrap(), t);
    }
}

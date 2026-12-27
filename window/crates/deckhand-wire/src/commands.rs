//! WINDOW_COMMANDS (src/core/window_link.odin): the internal commands the window may send as
//! `window.command`, run by the core with the internal caller. These are the files': on the wire
//! each is `{"<type, lowercased>": {every field}}`.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowCommand {
    /// what the window's file watcher saw: each path with its FSEvents flags (watcher.rs)
    FsChanged {
        #[serde(default)]
        paths: Vec<String>,
        #[serde(default)]
        flags: Vec<u32>,
    },
    /// an editor's Reload the user chose
    DocReload {
        #[serde(default)]
        doc_id: u64,
        #[serde(default)]
        confirm: String,
    },
}

impl WindowCommand {
    /// The `{"<name>": {...}}` object window.command carries.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a window command always encodes")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_shapes_the_core_decodes() {
        assert_eq!(WindowCommand::FsChanged { paths: vec!["/a".into()], flags: vec![256] }.to_json(), r#"{"fs_changed":{"paths":["/a"],"flags":[256]}}"#);
        assert_eq!(WindowCommand::DocReload { doc_id: 11, confirm: String::new() }.to_json(), r#"{"doc_reload":{"doc_id":11,"confirm":""}}"#);
        // missing fields read as zero, as wire_read does
        assert_eq!(serde_json::from_str::<WindowCommand>(r#"{"doc_reload":{"doc_id":4}}"#).unwrap(), WindowCommand::DocReload { doc_id: 4, confirm: String::new() });
    }
}

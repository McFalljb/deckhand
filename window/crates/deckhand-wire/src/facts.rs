//! window.facts and window.tab_facts: what only the window knows of the files (src/core/window_hooks.odin's
//! Window_Facts, Tab_Facts). The window sends them whenever they changed, so the core reads its own copy
//! and never asks. A field left out reads as zero there.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowFacts {
    /// each buffer with unsaved changes: its file's path ("" = none yet)
    pub unsaved: Vec<String>,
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
    pub md: Option<MdFacts>,
    /// an editor tab's buffer has unsaved changes
    pub dirty: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facts_round_trip() {
        let facts = TabFacts { dirty: true, md: Some(MdFacts { matches: -1, ..Default::default() }) };
        assert_eq!(serde_json::from_str::<TabFacts>(&serde_json::to_string(&facts).unwrap()).unwrap(), facts);
        assert_eq!(serde_json::from_str::<WindowFacts>(r#"{"unsaved":["/p/a.rs"],"newer_field":1}"#).unwrap().unsaved, ["/p/a.rs"]);
    }
}

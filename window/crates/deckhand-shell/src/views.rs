//! What of the core's views each context gets, as the JSON its store takes (`applyViews`).

use deckhand_protocol::{
    plugin::{PaneKind, PluginBundle},
    view::{Views, ViewsDelta},
};
use deckhand_shown::Moved;
use serde_json::{Value, json};

use crate::trust::Trust;

/// `moved`, or all of `now`, for `trust`. `None`: nothing of it is for them, and they aren't told that something moved.
pub(crate) fn message(now: &Views, moved: &Moved, trust: &Trust) -> Option<String> {
    match (moved, trust) {
        // A pane has its own worker's store, never the window's copy of the desk, even if
        // that worker can read state. Send only keys that changed (including deletions).
        (Moved::Whole, Trust::Mod(id)) => {
            let row = now.plugins.as_ref()?.0.get(&id.parse().ok()?)?;
            Some(json!({"plugins": { (id): { "data": row.data } }}).to_string())
        }
        (Moved::Part(moved), Trust::Mod(id)) => {
            let row = moved.plugins.as_ref()?.0.get(&id.parse().ok()?)?.as_ref()?;
            Some(json!({"plugins": { (id): { "data": row.data.as_ref()? } }}).to_string())
        }
        // (what the user is asked, and the token of it, is for the window's own prompts alone)
        (Moved::Whole, _) => {
            let less = Views { confirmations: None, ..now.clone() };
            Some(json_of(&less))
        }
        (Moved::Part(moved), _) if moved.confirmations.is_none() => Some(json_of(moved)),
        (Moved::Part(moved), _) => {
            let less = ViewsDelta { confirmations: None, ..(**moved).clone() };
            (less != ViewsDelta::default()).then(|| json_of(&less))
        }
    }
}
fn json_of(views: &impl serde::Serialize) -> String {
    serde_json::to_string(views).expect("views are JSON")
}

/// The running mods, as the store's `mods` slice has them: everything but their files.
pub(crate) fn mods_slice<'a>(mods: impl Iterator<Item = &'a PluginBundle>) -> Value {
    let pane =
        |pane: &deckhand_protocol::plugin::ManifestPane| json!({ "id": pane.id, "title": pane.title, "kind": if pane.kind == PaneKind::Panel { "panel" } else { "terminal" }, "entry": pane.entry });
    let items = mods.map(|one| {
        let panes: Vec<Value> = one.manifest.panes.iter().flatten().filter(|p| !one.manifest.panel_overrides.iter().flatten().any(|s| s.pane == p.id)).map(pane).collect();
        json!({ "id": one.plugin, "hash": one.package, "caps": one.capabilities, "contributes": { "panes": panes } })
    });
    json!({ "items": items.collect::<Vec<_>>() })
}

//! What of the core's views each context gets, as the JSON its store takes (`applyViews`).

use deckhand_protocol::{
    plugin::{PaneKind, PluginBundle},
    view::{Views, ViewsDelta},
};
use deckhand_shown::Moved;
use serde_json::{Map, Value, json};

use crate::trust::Trust;

/// What a mod's pane is shown. Of each view here [`less`] takes what isn't a mod's. The core has a stream of its own for what
/// a plugin may see; this one is the user's, so a view that isn't named here is left out: a missing one *may not be*.
const FOR_A_MOD: [&str; 8] = ["projects", "sessions", "tabs", "panes", "docs", "jobs", "desk", "navigation"];

#[cfg(test)]
thread_local! {
    /// How many messages were made for mods.
    pub(crate) static REDACTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `moved`, or all of `now`, for `trust`. `None`: nothing of it is for them, and they aren't told that something moved.
pub(crate) fn message(now: &Views, moved: &Moved, trust: &Trust) -> Option<String> {
    match (moved, trust) {
        (Moved::Whole, Trust::Mod(_)) => Some(for_a_mod(serde_json::to_value(now)).to_string()),
        (Moved::Part(moved), Trust::Mod(_)) => {
            let its = for_a_mod(serde_json::to_value(moved));
            its.as_object().is_some_and(|its| !its.is_empty()).then(|| its.to_string())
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

fn for_a_mod(views: serde_json::Result<Value>) -> Value {
    #[cfg(test)]
    REDACTED.set(REDACTED.get() + 1);
    let Value::Object(views) = views.expect("views are JSON") else { return json!({}) };
    let its = views.into_iter().filter(|(name, _)| FOR_A_MOD.contains(&name.as_str()));
    let its = its.map(|(name, mut view)| {
        less(&name, &mut view);
        (name, view)
    });
    Value::Object(its.collect())
}

/// Takes from `view` what the user typed or looks for, what is said to an agent and by one, and what a page or an app is at. It
/// stays what the protocol calls such a view.
fn less(name: &str, view: &mut Value) {
    let empty = |of: &mut Map<String, Value>, lists: &[&str]| lists.iter().for_each(|list| _ = of.contains_key(*list).then(|| of.insert((*list).into(), json!([]))));
    let without = |of: &mut Map<String, Value>, fields: &[&str]| fields.iter().for_each(|field| _ = of.remove(*field));
    let Some(view) = view.as_object_mut() else { return };
    match name {
        "tabs" => {
            for row in view.values_mut().filter_map(Value::as_object_mut) {
                without(row, &["report"]);
                let Some(shows) = row.get_mut("shows").and_then(Value::as_object_mut) else { continue };
                empty(shows, &["held", "action_items", "waiting_mail", "panels", "todos", "argv"]);
                without(shows, &["banner", "message", "asks", "popup", "downloads", "find", "doing", "error"]);
                if shows.contains_key("url") {
                    shows.insert("url".into(), "".into());
                    if shows["private_page"] == true {
                        row.insert("title".into(), "".into());
                    }
                }
            }
        }
        "jobs" => empty(view, &["jobs", "broken"]),
        "navigation" => without(view, &["filter", "focus"]),
        _ => {}
    }
}

/// The running mods, as the store's `mods` slice has them: everything but their files.
pub(crate) fn mods_slice<'a>(mods: impl Iterator<Item = &'a PluginBundle>) -> Value {
    let pane =
        |pane: &deckhand_protocol::plugin::ManifestPane| json!({ "id": pane.id, "title": pane.title, "kind": if pane.kind == PaneKind::Panel { "panel" } else { "terminal" }, "entry": pane.entry });
    let items = mods.map(|one| {
        let panes: Vec<Value> = one.manifest.panes.iter().flatten().map(pane).collect();
        json!({ "id": one.plugin, "hash": one.package, "caps": one.capabilities, "contributes": { "panes": panes } })
    });
    json!({ "items": items.collect::<Vec<_>>() })
}

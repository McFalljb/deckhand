//! What of the core's views each context gets, as the JSON its store takes.

use std::collections::BTreeSet;

use deckhand_wire::ViewStore;
use serde_json::{Map, Value, value::RawValue};

use crate::trust::Trust;

/// Never a mod's, whatever the core's `view.full` lists.
const ALWAYS_BUNDLED_ONLY: [&str; 2] = ["library", "queued_answers"];
/// Of one change in `files`: which one the user looks at, and its diff (`src/core/view_stream.odin`).
const LOOKED_AT: [&str; 6] = ["selected", "diff_loading", "showing_staged", "diff_gen", "diff", "diff_notice"];

/// The selectors the core's `view.full` names as never for a mod, with ours.
#[derive(Clone, Debug)]
pub(crate) struct BundledOnly(BTreeSet<String>);

impl Default for BundledOnly {
    fn default() -> Self {
        Self::new([])
    }
}

impl BundledOnly {
    pub fn new(named: impl IntoIterator<Item = String>) -> Self {
        Self(ALWAYS_BUNDLED_ONLY.into_iter().map(String::from).chain(named).collect())
    }
}

#[cfg(test)]
thread_local! {
    /// How many messages were made for mods.
    pub(crate) static REDACTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// `{"rev":…,"views":{…}}` for `trust`: every view for a full (`changed` is `None`), else the ones
/// that changed, `{}` for one that is gone. `None`: nothing of it is for `trust`.
pub(crate) fn message(store: &ViewStore, changed: Option<&BTreeSet<String>>, trust: &Trust, bundled_only: &BundledOnly) -> Option<String> {
    #[cfg(test)]
    REDACTED.set(REDACTED.get() + usize::from(trust.is_mod()));
    let full = changed.is_none();
    let selectors: Vec<&str> = match changed {
        Some(changed) => changed.iter().map(String::as_str).collect(),
        None => store.selectors().collect(),
    };
    let mut out = format!(r#"{{"rev":{},"views":{{"#, store.rev());
    let mut any = false;
    for selector in selectors {
        if trust.is_mod() && bundled_only.0.contains(selector) {
            continue;
        }
        if any {
            out.push(',');
        }
        any = true;
        out.push_str(&serde_json::to_string(selector).expect("a string encodes"));
        out.push(':');
        match store.get(selector) {
            None => out.push_str("{}"),
            Some(view) if trust.is_mod() && selector == "files" => out.push_str(&files_for_a_mod(view.value.clone()).to_string()),
            Some(view) => out.push_str(&view.text),
        }
    }
    out.push_str("}}");
    (any || full).then_some(out)
}

fn files_for_a_mod(mut files: Value) -> Value {
    if let Some(files) = files.as_object_mut() {
        if files.contains_key("search_results") {
            files.insert("search_results".into(), Value::Array(Vec::new()));
        }
        let changes = files.get_mut("changes").and_then(|changes| changes.get_mut("files")).and_then(Value::as_array_mut);
        for change in changes.into_iter().flatten().filter_map(Value::as_object_mut) {
            for key in LOOKED_AT {
                change.remove(key);
            }
        }
    }
    files
}

/// The parts of `view.full` and `view.delta` this reads.
#[derive(serde::Deserialize)]
pub(crate) struct ViewMessage {
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub bundled_only: Vec<String>,
    pub views: std::collections::BTreeMap<String, Box<RawValue>>,
}

/// The running mods, as the store's `mods` slice has them: everything but their files.
pub(crate) fn mods_slice(bundle: &Value) -> Value {
    let items = bundle["mods"].as_array().into_iter().flatten().filter_map(Value::as_object).map(|one| {
        let shown: Map<String, Value> = one.iter().filter(|(key, _)| *key != "files").map(|(key, value)| (key.clone(), value.clone())).collect();
        Value::Object(shown)
    });
    serde_json::json!({ "items": items.collect::<Vec<_>>() })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn store(views: Value) -> ViewStore {
        let mut store = ViewStore::new();
        let views = views.as_object().unwrap().iter().map(|(k, v)| (k.clone(), RawValue::from_string(v.to_string()).unwrap())).collect();
        store.apply(true, 4, &views);
        store
    }

    fn sent(store: &ViewStore, changed: Option<&[&str]>, trust: &Trust, only: &BundledOnly) -> Option<Value> {
        let changed = changed.map(|c| c.iter().map(|s| s.to_string()).collect());
        message(store, changed.as_ref(), trust, only).map(|text| serde_json::from_str(&text).unwrap())
    }

    #[test]
    fn a_mod_gets_no_bundled_only_view_no_diff_and_no_search() {
        let change = json!({"path": "a.rs", "selected": true, "diff_loading": false, "showing_staged": false, "diff_gen": 3, "diff": "+secret", "diff_notice": "", "additions": 1});
        let files = json!({"tree": [1], "search_results": [{"path": "b.rs", "text": "secret", "line": 1}], "changes": {"selected": 9, "files": [change]}});
        let store = store(json!({"library": {"secret": 1}, "queued_answers": {"secret": 1}, "service_log": {"secret": 1}, "files": files, "jobs": {"unread": 2}}));
        let only = BundledOnly::new(["service_log".to_string()]);
        let own = Trust::Mod("tidy".into());

        let full = sent(&store, None, &own, &only).unwrap();
        assert!(!full.to_string().contains("secret"), "{full}");
        let want = json!({"tree": [1], "search_results": [], "changes": {"selected": 9, "files": [{"path": "a.rs", "additions": 1}]}});
        assert_eq!(full, json!({"rev": 4, "views": {"files": want, "jobs": {"unread": 2}}}));
        assert_eq!(sent(&store, Some(&["files", "library"]), &own, &only).unwrap()["views"], json!({"files": want}));
        assert_eq!(sent(&store, Some(&["library", "queued_answers"]), &own, &only), None, "nothing to say, not even that it moved");
        // the two are withheld also from a core that names none
        assert!(!sent(&store, None, &own, &BundledOnly::default()).unwrap()["views"].as_object().unwrap().contains_key("library"));

        for trust in [Trust::Bundled, Trust::User] {
            assert_eq!(sent(&store, None, &trust, &only).unwrap()["views"].as_object().unwrap().len(), 5);
            assert_eq!(sent(&store, Some(&["files", "gone"]), &trust, &only).unwrap()["views"], json!({"files": files, "gone": {}}));
        }
    }

    #[test]
    fn the_mods_slice_has_no_sources() {
        let bundle = json!({"mods": [{"id": "tidy", "hash": "h", "caps": ["display"], "files": [{"path": "main.js", "source": "secret"}], "contributes": {"panes": []}}]});
        assert_eq!(mods_slice(&bundle), json!({"items": [{"id": "tidy", "hash": "h", "caps": ["display"], "contributes": {"panes": []}}]}));
    }
}

//! Data and the saved predecessor are kept in the same transaction as the activation pointer.
use super::{Plugins, Run, bad, stale, worker};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::{PLUGIN_KEYS_MAX, PLUGIN_STORE_MAX, PLUGIN_VALUE_MAX},
    model::Model,
};
use deckhand_protocol::{
    command::automation::{PluginStore, StoreReply},
    error::{ErrorCode, Refusal},
    id::PluginId,
    plugin::StoredValue,
    text::Sha256,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) type Values = BTreeMap<String, StoredValue>;
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Data {
    pub revision: u64,
    pub values: Values,
    pub saved: Option<(Sha256, Values)>,
}
fn fits(values: &Values) -> bool {
    values.len() <= PLUGIN_KEYS_MAX && values.values().all(|v| v.get().text().len() <= PLUGIN_VALUE_MAX) && deckhand_protocol::message::write(values).len() <= PLUGIN_STORE_MAX
}
pub(super) fn check(model: &Model) {
    for (id, data) in model[Plugins].data.iter() {
        assert!(fits(&data.values));
        if let Some((version, saved)) = &data.saved {
            assert!(fits(saved));
            if let Some(Ok(row)) = model[Plugins].records.find(id) {
                assert_eq!(Some(*version), row.previous.as_ref().map(|p| p.version.hash));
            }
        }
    }
}
pub(super) fn snapshot(cx: &mut Cx<'_>, id: &PluginId, from: Sha256) -> Result<(), Refusal> {
    let state = &mut cx.model[Plugins];
    let mut data = state.data.find(id).transpose().map_err(|_| stale())?.cloned().unwrap_or_default();
    data.saved = Some((from, data.values.clone()));
    state.data.insert(id.clone(), data);
    Ok(())
}
pub(super) fn access(cx: &mut Cx<'_>, run: &Run, query: PluginStore) -> Result<StoreReply, Refusal> {
    if super::current(cx.model, &run.plugin).as_ref() != Some(run) {
        return Err(stale());
    }
    let state = &mut cx.model[Plugins];
    let mut data = state.data.find(&run.plugin).transpose().map_err(|_| stale())?.cloned().unwrap_or_default();
    let mut keys = query.get;
    if let Some(set) = query.set {
        let mut values = data.values.clone();
        for (key, value) in set {
            if key.is_empty() {
                return Err(bad("A store key cannot be empty."));
            }
            keys.get_or_insert_default().push(key.clone());
            if let Some(value) = value {
                values.insert(key, value);
            } else {
                values.remove(&key);
            }
        }
        if !fits(&values) {
            return Err(Refusal::new(ErrorCode::TooLarge, "The plugin store would exceed its key, value or byte limit."));
        }
        if data.values != values {
            data.values = values;
            data.revision += 1;
            state.data.insert(run.plugin.clone(), data.clone());
        }
        keys.get_or_insert_default();
    }
    let mut values = data.values;
    if let Some(keys) = keys {
        let keys: std::collections::BTreeSet<_> = keys.into_iter().collect();
        values.retain(|key, _| keys.contains(key));
    }
    Ok(StoreReply { values })
}
impl Handle<Plugins> for PluginStore {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<StoreReply> {
        let run = worker::caller(cx)?;
        Ok(access(cx, &run, self)?.into())
    }
}

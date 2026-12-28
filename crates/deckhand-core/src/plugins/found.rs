//! Inspect source folders and approved copies off the turn. Only a complete listing can remove a plugin.
use super::{
    Hold, Plugins, Record, brakes, holds, list, manifest,
    package::{self, Version},
    stale,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Inside, Reach},
        },
        on,
    },
    model::place::Place,
};
use deckhand_protocol::{
    command::{
        automation::{PluginCheck, PluginListReply, PluginReload},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::PluginId,
    text::{Line, Sha256},
    which::OrAll,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

#[derive(Debug, PartialEq)]
struct Scan {
    data: Place,
    which: Option<PluginId>,
    approved: BTreeMap<PluginId, Sha256>,
}
struct Found {
    source: Result<Option<Version>, Refusal>,
    verified: Option<Version>,
}
type Results = BTreeMap<PluginId, Found>;
impl Work for Scan {
    type Made = Results;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Results, Refusal> {
        let files = outside.files();
        let mut ids: BTreeSet<_> = self.approved.keys().cloned().collect();
        if let Some(id) = self.which {
            ids.insert(id);
        } else {
            let root = self.data.inside("plugins").ok_or_else(stale)?;
            if package::exists(files, &root)? {
                let folders = files.list(&root, &Reach { entries: 2048, depth: 0, enters: &|_| false })?;
                if folders.inside != Inside::All {
                    return Err(Refusal::new(ErrorCode::TooLarge, "The plugin directory could not be listed completely."));
                }
                ids.extend(folders.entries.iter().filter_map(|entry| entry.way.text()).filter(|s| manifest::name(s)).filter_map(|s| PluginId::named(s).ok()));
            }
        }
        let mut found = BTreeMap::new();
        for id in ids {
            let path = package::source(&self.data, &id)?;
            let source = package::exists(files, &path).and_then(|yes| yes.then(|| package::read(files, &path, &id).map(|p| p.version)).transpose());
            let verified = self.approved.get(&id).and_then(|hash| package::copy(&self.data, &id, *hash).and_then(|at| package::read(files, &at, &id)).ok().map(|p| p.version));
            found.insert(id, Found { source, verified });
        }
        Ok(found)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Scanned {
    check: bool,
    before: BTreeMap<PluginId, super::versions::Stamp>,
}
fn scan(cx: &Cx<'_>, which: Option<PluginId>, check: bool) -> (Scan, Scanned) {
    let rows = cx.model[Plugins].records.iter().filter(|(id, _)| which.as_ref().is_none_or(|one| one == *id));
    let mut approved = BTreeMap::new();
    let mut before = BTreeMap::new();
    for (id, row) in rows {
        if let Some(hash) = row.approved_hash() {
            approved.insert(id.clone(), hash);
        }
        before.insert(id.clone(), row.stamp());
    }
    (Scan { data: cx.model.engine.data().clone(), which, approved }, Scanned { check, before })
}
impl Handle<Plugins> for PluginCheck {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginListReply> {
        let (job, step) = scan(cx, None, true);
        cx.wait(on::work(job), step)
    }
}
impl Handle<Plugins> for PluginReload {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginListReply> {
        let which = match self.which {
            OrAll::All(_) => None,
            OrAll::This(one) => Some(one.plugin),
        };
        let (job, step) = scan(cx, which, false);
        cx.wait(on::work(job), step)
    }
}
impl Step for Scanned {
    type Came = Results;
    type Reply = PluginListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Results, Refusal>) -> Outcome<PluginListReply> {
        let mut results = came?;
        for id in self.before.keys() {
            results.entry(id.clone()).or_insert(Found { source: Ok(None), verified: None });
        }
        let only = results.len() == 1;
        let mut checked = vec![];
        for (id, found) in results {
            let old = cx.model[Plugins].records.get(&id);
            if old.map(Record::stamp) != self.before.get(&id).copied() || cx.model[Plugins].records.find(&id).is_some_and(|r| r.is_err()) {
                continue;
            }
            let mut row = match old {
                Some(row) => row.clone(),
                None => match &found.source {
                    Ok(Some(v)) => Record::new(cx.now().wall, v.manifest.agent),
                    Ok(None) => continue,
                    Err(why) if only => return Err(why.clone()),
                    Err(_) => continue,
                },
            };
            match found.source {
                Ok(Some(v)) => {
                    row.archived = false;
                    // A different local package can replace an agent's folder, but never the other way round.
                    if !v.manifest.agent && !row.written(v.hash) {
                        row.agent = false;
                    }
                    row.problem = None;
                    row.waiting = (Some(v.hash) != row.approved_hash()).then_some(v);
                }
                Ok(None) => row.archived = true,
                Err(_) => row.problem = Some(Line::cleaned("Could not read the plugin; keeping the last known version.")),
            }
            let sound = row.approved.as_ref().map(|a| &a.version) == found.verified.as_ref();
            if !sound {
                row.hold = Some(Hold::Damaged);
                row.problem = Some(Line::cleaned("The approved copy is missing or changed."));
            }
            row.verified = sound && row.approved.is_some();
            if self.check {
                checked.extend(row.row(&id, cx.model[Plugins].settings()));
            } else {
                let retired = old.is_some_and(|r| r.eligible() && !row.eligible());
                if retired {
                    holds::retire(cx, &id);
                    row.generation += 1;
                }
                if row.archived {
                    super::look::uninstalled(cx, &id);
                    if !retired {
                        crate::harness::deactivate_plugin(cx, &id);
                    }
                }
                cx.model[Plugins].records.insert(id, row);
            }
        }
        if self.check {
            let switches = cx.model[Plugins].settings();
            return Ok(PluginListReply { plugins: checked, enabled: switches.on, paused: switches.paused }.into());
        }
        brakes::apply(cx);
        Ok(list(&cx.see()).into())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Restart(Scanned);
impl Unasked for Restart {}
impl Step for Restart {
    type Came = Results;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Results, Refusal>) -> Outcome<Done> {
        let _ = self.0.go_on(cx, came)?;
        Ok(Done {}.into())
    }
}
pub(super) fn start(cx: &mut Cx<'_>) {
    if !cx.model[Plugins].records.is_empty() || cx.model[Plugins].settings().on {
        let (job, step) = scan(cx, None, false);
        if cx.begin(on::work(job), Restart(step)).is_err() {
            cx.note("Could not check plugin packages.");
        }
    }
}

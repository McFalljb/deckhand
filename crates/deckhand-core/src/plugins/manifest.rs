//! One manifest reader. Import renames the file without rewriting the author's TOML.
use std::collections::BTreeSet;

use deckhand_protocol::{
    command::automation::PluginPromise,
    error::Refusal,
    id::PluginId,
    plugin::{ELIGIBLE_REPLACEMENT_SLOTS, PaneKind, PluginCapability as Cap, PluginManifest},
    text::Line,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::bad;
use crate::limits::{PLUGIN_ACTIONS_MAX, PLUGIN_EVENTS_MAX, PLUGIN_LAYOUTS_MAX, PLUGIN_LINKS_MAX, PLUGIN_PANEL_OVERRIDES_MAX, PLUGIN_PANES_MAX, PLUGIN_THEMES_MAX};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Manifest {
    pub spec: PluginManifest,
    pub enabled: bool,
    pub agent: bool,
    pub promise: Option<PluginPromise>,
}

pub(super) fn name(s: &str) -> bool {
    (1..=48).contains(&s.len()) && s.bytes().enumerate().all(|(i, b)| b.is_ascii_lowercase() || b.is_ascii_digit() || (i != 0 && matches!(b, b'-' | b'_')))
}

pub(super) fn open(s: &str) -> bool {
    if s.len() > 512 || !s.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') {
        return false;
    }
    if s == "details" || s.strip_prefix("action:").or_else(|| s.strip_prefix("service:")).is_some_and(name) {
        return true;
    }
    let Some(url) = s.strip_prefix("url:http://").or_else(|| s.strip_prefix("url:https://")) else {
        return false;
    };
    let host = url.split(['/', '?', '#']).next().unwrap_or_default();
    ["127.0.0.1:", "localhost:", "[::1]:"].iter().filter_map(|prefix| host.strip_prefix(prefix)).any(|port| !port.starts_with(['+', '0']) && port.parse::<u16>().is_ok_and(|n| n >= 1024))
}

type Fields = Map<String, Value>;
fn alias(fields: &mut Fields, from: &str, to: &str) -> Result<(), Refusal> {
    if let Some(value) = fields.remove(from)
        && fields.insert(to.into(), value).is_some()
    {
        return Err(bad("A manifest key occurs twice."));
    }
    Ok(())
}

/// Translate the file spellings once, then let the protocol reject unknown fields and wrong types.
fn normalize(fields: &mut Fields) -> Result<(), Refusal> {
    alias(fields, "mod", "plugin")?;
    if let Some(header) = fields.remove("plugin") {
        let Value::Object(header) = header else {
            return Err(bad("Expected a plugin table."));
        };
        for (key, value) in header {
            if fields.insert(key, value).is_some() {
                return Err(bad("A manifest key occurs twice."));
            }
        }
    }
    alias(fields, "links", "link_handlers")?;
    if fields.get("api").and_then(Value::as_str) == Some("1") {
        fields.insert("api".into(), 1.into());
    }
    let id = fields.get("id").cloned().ok_or_else(|| bad("A plugin needs an id."))?;
    fields.entry("name").or_insert(id);
    let caps = fields.entry("capabilities").or_insert_with(|| Value::Array(vec![]));
    for cap in caps.as_array_mut().into_iter().flatten() {
        if *cap == "harness_overlay" {
            *cap = "harness_rules".into();
        }
    }
    for section in ["actions", "panes", "events"] {
        for row in fields.get_mut(section).and_then(Value::as_array_mut).into_iter().flatten() {
            let row = row.as_object_mut().ok_or_else(|| bad("Expected a table in plugin.toml."))?;
            match section {
                "actions" => {
                    alias(row, "label", "title")?;
                    alias(row, "description", "subtitle")?;
                }
                "events" => alias(row, "match", "event")?,
                _ => {
                    alias(row, "cwd", "folder")?;
                    let kind = row.entry("kind").or_insert_with(|| "panel".into());
                    if *kind == "gpui" {
                        *kind = "panel".into();
                    }
                    if *kind == "command" {
                        *kind = "terminal".into();
                    }
                    if let Some(command) = row.remove("command") {
                        let mut argv = vec![command];
                        if let Some(args) = row.remove("args") {
                            let Value::Array(args) = args else {
                                return Err(bad("Expected pane arguments."));
                            };
                            argv.extend(args);
                        }
                        if row.insert("argv".into(), argv.into()).is_some() {
                            return Err(bad("A pane has two commands."));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

fn resources<'a>(display: bool, entries: impl Iterator<Item = (&'a Line, &'a Line, &'a Line)>, limit: usize) -> Result<(), Refusal> {
    let mut ids = BTreeSet::new();
    for (id, title, file) in entries {
        let path = file.as_str();
        if !display
            || !name(id.as_str())
            || !ids.insert(id)
            || ids.len() > limit
            || !(1..=128).contains(&title.as_str().len())
            || title.as_str().trim().is_empty()
            || !path.starts_with("ui/")
            || !path.ends_with(".json")
            || path.len() > 512
            || path.contains(['\\', ':', '\0'])
            || path.split('/').any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(bad("Themes and layouts need display, distinct ids, titles and JSON files under ui/."));
        }
    }
    Ok(())
}

pub(super) fn parse(id: &PluginId, text: &str) -> Result<Manifest, Refusal> {
    let invalid = || bad("Invalid plugin.toml.");
    let mut fields: Fields = toml_edit::de::from_str(text).map_err(|_| invalid())?;
    normalize(&mut fields)?;
    let agent = match fields.remove("created_by").as_ref().map(Value::as_str) {
        None | Some(Some("user")) => false,
        Some(Some("agent")) => true,
        _ => return Err(invalid()),
    };
    let enabled = fields.remove("enabled").unwrap_or(true.into()).as_bool().ok_or_else(invalid)?;
    let mut line = |key: &str, max: usize| fields.remove(key).unwrap_or("".into()).as_str().filter(|s| s.len() <= max).map(Line::cleaned).ok_or_else(invalid);
    let claim = line("claim", 240)?;
    let metric = line("metric", 96)?;
    let before = fields.remove("baseline_metric").map(|v| v.as_f64().filter(|n| n.is_finite() && *n >= 0.).ok_or_else(invalid)).transpose()?;
    let promise = (!claim.as_str().is_empty() || !metric.as_str().is_empty() || before.is_some()).then_some(PluginPromise { claim, metric, before, now: None });
    let mut spec: PluginManifest = serde_json::from_slice(&serde_json::to_vec(&fields).expect("JSON")).map_err(|_| invalid())?;
    let fits = |s: &Line, max| (1..=max).contains(&s.as_str().len());
    if spec.id != *id
        || spec.api != 1
        || !fits(&spec.version, 64)
        || !fits(&spec.name, 128)
        || spec.description.as_ref().is_some_and(|s| s.as_str().len() > 512)
        || spec.open.as_ref().is_some_and(|s| !open(s.as_str()))
        || spec.icon.as_ref().is_some_and(|s| !name(s.as_str()))
    {
        return Err(invalid());
    }
    let mut actions = BTreeSet::new();
    for action in spec.actions.iter_mut().flatten() {
        let handler = action.handler.get_or_insert_with(|| action.id.clone());
        if !name(action.id.as_str())
            || !name(handler.as_str())
            || !actions.insert(action.id.as_str())
            || actions.len() > PLUGIN_ACTIONS_MAX
            || !fits(&action.title, 80)
            || action.subtitle.as_ref().is_some_and(|s| s.as_str().len() > 120)
            || action.shortcut.as_ref().is_some_and(|s| !fits(s, 64))
        {
            return Err(bad("Invalid or duplicate action."));
        }
    }
    let has = |cap| spec.capabilities.contains(&cap);
    for (i, event) in spec.events.iter().flatten().enumerate() {
        let s = event.event.as_str();
        if i >= PLUGIN_EVENTS_MAX
            || !has(Cap::ReadState)
            || !fits(&event.event, 128)
            || !s.strip_suffix('*').unwrap_or(s).bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'.'))
        {
            return Err(bad("Events need read_state and a name or prefix*."));
        }
    }
    let mut panes = BTreeSet::new();
    for pane in spec.panes.iter().flatten() {
        let valid = match pane.kind {
            PaneKind::Panel => {
                has(Cap::Display) && pane.argv.is_none() && pane.folder.is_none() && pane.entry.as_ref().is_some_and(|e| fits(e, 512) && e.as_str().starts_with("ui/") && e.as_str().ends_with(".js"))
            }
            PaneKind::Terminal => {
                has(Cap::Exec)
                    && pane.entry.is_none()
                    && pane.folder.as_ref().is_none_or(|s| fits(s, 4096))
                    && pane.argv.as_ref().is_some_and(|args| (1..=65).contains(&args.len()) && !args[0].is_empty() && args.iter().all(|s| s.len() <= 4096 && !s.contains(char::is_control)))
            }
        };
        if !valid
            || !name(pane.id.as_str())
            || !fits(&pane.title, 80)
            || !panes.insert(pane.id.as_str())
            || panes.len() > PLUGIN_PANES_MAX
            || pane.placement.as_ref().is_some_and(|s| !matches!(s.as_str(), "split" | "tab" | "modal"))
        {
            return Err(bad("Invalid pane or missing display or exec capability."));
        }
    }
    resources(has(Cap::Display), spec.themes.iter().flatten().map(|t| (&t.id, &t.title, &t.file)), PLUGIN_THEMES_MAX)?;
    resources(has(Cap::Display), spec.layouts.iter().flatten().map(|l| (&l.id, &l.title, &l.file)), PLUGIN_LAYOUTS_MAX)?;
    let mut targets = BTreeSet::new();
    for slot in spec.panel_overrides.iter().flatten() {
        if !has(Cap::UiOverride)
            || !ELIGIBLE_REPLACEMENT_SLOTS.contains(&slot.panel.as_str())
            || !targets.insert(&slot.panel)
            || targets.len() > PLUGIN_PANEL_OVERRIDES_MAX
            || !fits(&slot.title, 128)
            || slot.title.as_str().trim().is_empty()
            || slot.description.as_ref().is_some_and(|s| !fits(s, 512))
            || !spec.panes.iter().flatten().any(|p| p.id == slot.pane && p.kind == PaneKind::Panel)
        {
            return Err(bad("A panel override needs ui_override, an eligible slot and a declared panel pane."));
        }
        // The pane has no independent destination, not even through a link.
        panes.remove(slot.pane.as_str());
    }
    let mut links = BTreeSet::new();
    for link in spec.link_handlers.iter().flatten() {
        let own = match (&link.action, &link.pane) {
            (Some(a), None) => actions.contains(a.as_str()),
            (None, Some(p)) => panes.contains(p.as_str()),
            _ => false,
        };
        if !own || !name(link.id.as_str()) || !links.insert(link.id.as_str()) || links.len() > PLUGIN_LINKS_MAX || !fits(&link.pattern, 512) || regex::Regex::new(link.pattern.as_str()).is_err() {
            return Err(bad("Each link needs a regular expression and one local action or pane."));
        }
    }
    let mut services = BTreeSet::new();
    for service in spec.services.iter().flatten() {
        if !has(Cap::Service) || !services.insert(&service.name) {
            return Err(bad("Services need distinct names and the service capability."));
        }
        service.check().map_err(bad)?;
    }
    Ok(Manifest { spec, agent, enabled, promise })
}

#[test]
fn example_manifests_match_their_folders_and_declare_their_panels() {
    use std::{fs, path::Path};

    let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/plugins");
    for entry in fs::read_dir(examples).unwrap() {
        let path = entry.unwrap().path();
        if !path.is_dir() {
            continue;
        }
        let id = path.file_name().unwrap().to_str().unwrap().parse().unwrap();
        let text = fs::read_to_string(path.join("plugin.toml")).unwrap();
        let manifest = parse(&id, &text).unwrap_or_else(|why| panic!("{id}: {why:?}"));
        for pane in manifest.spec.panes.iter().flatten() {
            if let Some(entry) = &pane.entry {
                assert!(path.join(entry.as_str()).is_file(), "{id}: missing {}", entry.as_str());
            }
        }
    }
}

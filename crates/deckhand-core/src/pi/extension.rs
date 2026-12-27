//! Pi's bundled Deckhand integration: manifest loading, optional extension choices,
//! content-hash stamping, `core/chosen/current` link resolution, minimum-version gate, and
//! reload-vs-restart needs.
//!
//! Nothing is ever written to Pi's own settings: Deckhand passes `-e <dir>/extensions/<name>`
//! per loaded extension in manifest order.

use std::collections::BTreeMap;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    command::agents::OfferKind,
    error::{ErrorCode, Refusal},
    id::AgentId,
    json, limits,
    text::{HarnessId, Line},
    version::Release,
    view::ExtensionRow,
};
use serde::{Deserialize, Serialize};

use crate::{
    activity,
    engine::{
        Cx, LinkId,
        io::files::{Files, Kind, Last, Over, Reach},
    },
    harness,
    model::{Model, place::Place},
};

use super::{News, Pi};

/// Minimum Pi version required for `-e` and the extension API.
pub const PI_MIN_VERSION: Release = Release { major: 1, minor: 4, patch: 0 };
/// Maximum number of saved optional extension choices (matches 64-bit `extras` mask).
pub const EXTENSIONS_MAX: usize = 64;
/// The skill Atlas receives from the bundled integration.
pub const ATLAS_SKILL: &str = "deckhand-desk";
/// Folder name holding installed core versions (`<data>/v2/core/<version>-<sha12>`).
const CORE_VERSIONS_DIR: &str = "core";
const CORE_CHOSEN: &str = "chosen";
const CORE_CURRENT: &str = "chosen/current";
const MANIFEST_BYTES_MAX: usize = 1 << 20;
const STAMP_FILE_BYTES_MAX: usize = 4 << 20;
const STAMP_DEPTH_MAX: usize = 8;
const STAMP_ENTRIES_MAX: usize = 1024;
const FNV_OFFSET: u64 = 14_695_981_039_346_656_037;
const FNV_PRIME: u64 = 1_099_511_628_211;

/// Where a Pi tab loaded Deckhand's integration from.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    /// No record (adopted from an older core).
    #[default]
    Unknown,
    /// Development, bare build, or test folder.
    Other,
    /// `<data>/v2/core/<version>-<sha12>/...` directly (trial core, previous core, or non-current).
    Version,
    /// `<data>/v2/core/chosen/current/...`: `/reload` picks up the new version after update.
    Link,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedExtension {
    pub name: Line,
    pub required: bool,
    pub default_on: bool,
    pub does: Line,
}

/// Bundled Pi integration loaded from disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Integration {
    /// Real folder of this core's bundled integration.
    pub dir: Place,
    /// Path passed to Pi (`<data>/v2/core/chosen/current/...` when on `Link`, else `dir`).
    pub given: Place,
    pub origin: Origin,
    pub build: u64,
    /// Non-zero FNV-1a content digest of the integration files.
    pub stamp: u64,
    /// Manifest entries whose real (non-symlink) extension directory exists on disk, in manifest order.
    pub extensions: Vec<LoadedExtension>,
    /// Whether `<dir>/skills/deckhand-desk/SKILL.md` exists as a regular non-symlink file.
    pub has_atlas_skill: bool,
}

/// What a running Pi agent started with, stored in `Kept` so reload/restart needs survive restarts.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Started {
    /// Bit `i` = optional manifest entry `i` was loaded.
    #[serde(default)]
    pub extras: u64,
    /// Non-zero FNV-1a digest of `-e` extension names in order.
    #[serde(default)]
    pub names: u64,
    /// Content stamp of the integration folder at start or last reload.
    #[serde(default)]
    pub stamp: u64,
    #[serde(default)]
    pub origin: Origin,
    #[serde(default)]
    pub build: u64,
    /// Child process key that this baseline belongs to, so a restart always refreshes the baseline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<u64>,
}

/// The resolved extension load list for one Pi start.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadList {
    pub args: Vec<String>,
    pub extras: u64,
    pub names: u64,
}

#[derive(Deserialize)]
struct RawManifest {
    #[serde(default)]
    extensions: Vec<RawExtension>,
}

#[derive(Deserialize)]
struct RawExtension {
    #[serde(default)]
    name: String,
    #[serde(default)]
    required: bool,
    #[serde(default, rename = "default")]
    default_on: bool,
    #[serde(default)]
    does: String,
}

/// Whether `name` is a safe plain folder name (no slashes, traversal, leading dot, or control characters).
pub fn is_plain_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\']) && !name.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Whether a known Pi version is older than `PI_MIN_VERSION`. Unknown version returns `false`.
pub fn is_version_too_old(version: Option<Release>) -> bool {
    version.is_some_and(|v| v < PI_MIN_VERSION)
}

/// Parses the 12-hex-digit build suffix from `<version>-<sha12>`.
pub fn core_key_build(key: &str) -> Option<u64> {
    if key.len() < 14 {
        return None;
    }
    let sep = key.len() - 13;
    if key.as_bytes()[sep] != b'-' {
        return None;
    }
    let hex = &key[sep + 1..];
    if !hex.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
        return None;
    }
    u64::from_str_radix(hex, 16).ok().filter(|&b| b != 0)
}

/// Resolves whether `dir` lives inside an installed `<data>/v2/core/<version>-<sha12>/...` folder
/// and rewrites it through `core/chosen/current/...` when `current_target` points at this version
/// and this core is NOT a trial core (`!is_tried`).
pub fn resolve_link(dir: &Place, current_target: Option<&str>, is_tried: bool) -> (Place, Origin, u64) {
    let dir_str = dir.path().to_str().unwrap_or("");
    let mut cur = dir.clone();
    for _ in 0..12 {
        let Some(parent) = cur.folder() else {
            break;
        };
        if parent == cur {
            break;
        }
        let cur_str = cur.path().to_str().unwrap_or("");
        // Already under `<...>/core/chosen/current/...`
        if cur.name() == "current"
            && parent.name() == CORE_CHOSEN
            && let Some(core_dir) = parent.folder()
            && core_dir.name() == CORE_VERSIONS_DIR
        {
            if !is_tried && let Some(build) = current_target.and_then(core_key_build) {
                return (dir.clone(), Origin::Link, build);
            }
            if let Some(target) = current_target
                && let Some(build) = core_key_build(target)
                && let Some(rest) = dir_str.strip_prefix(cur_str)
            {
                let rel = rest.trim_start_matches('/');
                let pinned = core_dir.inside(target).and_then(|base| if rel.is_empty() { Some(base) } else { base.inside(rel) });
                if let Some(pinned) = pinned {
                    return (pinned, Origin::Version, build);
                }
            }
            return (dir.clone(), Origin::Other, 0);
        }
        if parent.name() == CORE_VERSIONS_DIR
            && let Some(build) = core_key_build(cur.name())
        {
            let name = cur.name();
            if !is_tried
                && current_target == Some(name)
                && let Some(rest) = dir_str.strip_prefix(cur_str)
            {
                let rel = rest.trim_start_matches('/');
                let linked = parent.inside(CORE_CURRENT).and_then(|base| if rel.is_empty() { Some(base) } else { base.inside(rel) });
                if let Some(linked) = linked {
                    return (linked, Origin::Link, build);
                }
            }
            return (dir.clone(), Origin::Version, build);
        }
        cur = parent;
    }
    (dir.clone(), Origin::Other, 0)
}

fn is_real_folder(files: &mut dyn Files, path: &Place) -> bool {
    files.at(path, Last::Itself).ok().and_then(|f| f.is).is_some_and(|it| it.kind == Kind::Folder)
}

fn is_real_file(files: &mut dyn Files, path: &Place) -> bool {
    files.at(path, Last::Itself).ok().and_then(|f| f.is).is_some_and(|it| it.kind == Kind::File)
}

/// Reads and validates a bundled Pi integration folder using `Outside::files()`.
/// Rejects symlinked integration roots, manifests, extension roots, extension directories, and skills.
pub fn load_integration(files: &mut dyn Files, dir: &Place, current_target: Option<&str>, is_tried: bool) -> Option<Integration> {
    if !is_real_folder(files, dir) {
        return None;
    }
    let manifest_path = dir.inside("extensions.json")?;
    if !is_real_file(files, &manifest_path) {
        return None;
    }
    let read = files.read(&manifest_path, MANIFEST_BYTES_MAX, Over::Refuse).ok()?;
    let raw: RawManifest = json::read(&read.bytes, limits::JSON).ok()?;

    let exts_root = dir.inside("extensions")?;
    if !is_real_folder(files, &exts_root) {
        return None;
    }

    let mut extensions = Vec::new();
    for entry in raw.extensions {
        if !is_plain_name(&entry.name) {
            continue;
        }
        let Some(ext_dir) = exts_root.inside(&entry.name) else {
            continue;
        };
        if !is_real_folder(files, &ext_dir) {
            continue;
        }
        let Ok(name) = Line::new(&entry.name) else {
            continue;
        };
        extensions.push(LoadedExtension { name, required: entry.required, default_on: entry.default_on, does: Line::cleaned(&entry.does) });
    }

    let has_atlas_skill = dir.inside("skills").is_some_and(|s| is_real_folder(files, &s))
        && dir.inside(&format!("skills/{ATLAS_SKILL}")).is_some_and(|s| is_real_folder(files, &s))
        && dir.inside(&format!("skills/{ATLAS_SKILL}/SKILL.md")).is_some_and(|p| is_real_file(files, &p));

    let stamp = content_stamp(files, dir);
    let (given, origin, build) = resolve_link(dir, current_target, is_tried);
    Some(Integration { dir: dir.clone(), given, origin, build, stamp, extensions, has_atlas_skill })
}

/// Discovers and loads the bundled Pi integration from the installed core layout
/// (`<data>/v2/core/<version>-<sha12>/...` with `chosen/current` resolution) or bare/dev folders.
pub fn discover_integration(files: &mut dyn Files, data: &Place, os: &str, installed: Option<&str>, bundled: Option<&Place>, is_tried: bool) -> Option<Integration> {
    let mut candidates: Vec<(Place, Option<String>)> = Vec::new();

    if let Some(ver) = installed {
        let cores_dir = data.inside("v2/core");
        let current_target = cores_dir.as_ref().and_then(|c| c.inside(CORE_CURRENT)).and_then(|link| {
            let found = files.at(&link, Last::Followed).ok()?;
            found.is.is_some_and(|it| it.kind == Kind::Folder).then(|| found.real.name().to_owned()).filter(|name| core_key_build(name).is_some())
        });
        let rels: [&str; 3] = if os == "macos" {
            ["Deckhand Core.app/Contents/Resources/integrations/pi", "integrations/pi", "pi"]
        } else {
            ["pi", "integrations/pi", "Deckhand Core.app/Contents/Resources/integrations/pi"]
        };
        if let Some(ver_dir) = cores_dir.and_then(|c| c.inside(ver)) {
            for rel in rels {
                if let Some(dir) = ver_dir.inside(rel) {
                    candidates.push((dir, current_target.clone()));
                }
            }
        }
    }

    if let Some(root) = bundled {
        if let Some(dir) = root.inside("pi") {
            candidates.push((dir, None));
        }
        candidates.push((root.clone(), None));
    }

    for rel in ["v2/integrations/pi", "integrations/pi"] {
        if let Some(dir) = data.inside(rel) {
            candidates.push((dir, None));
        }
    }

    for (dir, current_target) in candidates {
        if let Some(integ) = load_integration(files, &dir, current_target.as_deref(), is_tried) {
            return Some(integ);
        }
    }
    None
}

/// Computes the `-e` arguments, optional-extension bitmask, and ordered extension-name digest
/// for one Pi start.
pub fn load_list(integration: &Integration, choices: &BTreeMap<Line, bool>, version: Option<Release>) -> LoadList {
    let mut h = FNV_OFFSET;
    let mut args = Vec::new();
    let mut extras: u64 = 0;

    if is_version_too_old(version) {
        return LoadList { args, extras, names: non_zero(h) };
    }

    for (i, ext) in integration.extensions.iter().enumerate() {
        let enabled = ext.required || choices.get(&ext.name).copied().unwrap_or(ext.default_on);
        if !enabled {
            continue;
        }
        if let Some(path) = integration.given.inside(&format!("extensions/{}", ext.name.as_str())) {
            args.push("-e".to_owned());
            args.push(path.path().to_string_lossy().into_owned());
        }
        if !ext.required && i < 64 {
            extras |= 1_u64 << i;
        }
        fnv1a_bytes(&mut h, ext.name.as_str().as_bytes());
        fnv1a_bytes(&mut h, &[0]);
    }
    LoadList { args, extras, names: non_zero(h) }
}

/// Decides whether an adopted or running Pi agent needs a `/reload` or a full restart.
///
/// Returns `(needs_reload, needs_restart)`.
pub fn adopt_needs(saved: &Started, now_origin: Origin, now_build: u64, now_stamp: u64, now_names: u64) -> (bool, bool) {
    let changed = now_stamp != 0 && saved.stamp != now_stamp;
    if saved.names != 0 && now_names != 0 && saved.names != now_names {
        return (false, true);
    }
    match saved.origin {
        Origin::Link => {
            if now_origin == Origin::Link {
                (changed, false)
            } else {
                (false, true)
            }
        }
        Origin::Version => (false, changed || now_origin == Origin::Link || (now_origin == Origin::Version && now_build != saved.build)),
        Origin::Unknown => (false, changed || matches!(now_origin, Origin::Link | Origin::Version)),
        Origin::Other => (false, changed),
    }
}

/// Folders watched inside the integration directory so edits to `extensions.json`, `extensions/`,
/// or `lib/` trigger live reload offers via `workspace::watch_for`.
pub fn watch_folders(integration: &Integration) -> Vec<Place> {
    let mut out = vec![integration.dir.clone()];
    for rel in ["extensions", "lib"] {
        if let Some(sub) = integration.dir.inside(rel) {
            out.push(sub);
        }
    }
    out.extend(integration.extensions.iter().filter_map(|ext| integration.dir.inside(&format!("extensions/{}", ext.name))));
    out
}

/// Stores the loaded integration in `Pi`'s live state and updates watcher registrations.
pub fn set_integration(cx: &mut Cx<'_>, integration: Option<Integration>) {
    cx.model[Pi].integration_loaded.insert((), Ok(()));
    match integration {
        Some(it) => {
            cx.model[Pi].integration.insert((), it);
        }
        None => {
            cx.model[Pi].integration.remove(&());
        }
    }
    super::sync_watches(cx);
}

/// Current saved optional extension overrides as a plain map.
pub(super) fn choices_map(model: &Model) -> BTreeMap<Line, bool> {
    model[Pi].extensions.iter().map(|(k, v)| (k.clone(), *v)).collect()
}

/// Records what a Pi agent started with so `needs` works across restarts.
pub fn record_start(cx: &mut Cx<'_>, agent: AgentId, version: Option<Release>) {
    let child = harness::started(cx.model, agent).map(|s| s.child);
    let row = snapshot(cx.model, version, child);
    cx.model[Pi].started.insert(agent, row);
}

pub(super) fn snapshot(model: &Model, version: Option<Release>, child: Option<ChildKey>) -> Started {
    let child = child.map(ChildKey::get);
    let Some(integration) = model[Pi].integration.get(&()) else {
        return Started { child, ..Started::default() };
    };
    let list = load_list(integration, &choices_map(model), version);
    Started { extras: list.extras, names: list.names, stamp: integration.stamp, origin: integration.origin, build: integration.build, child }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reload {
    child: ChildKey,
    link: LinkId,
    stamp: u64,
    origin: Origin,
    build: u64,
}
impl Reload {
    pub fn sent(model: &Model, agent: AgentId, link: LinkId) -> Option<Self> {
        let child = harness::started(model, agent)?.child;
        let integration = model[Pi].integration.get(&())?;
        Some(Self { child, link, stamp: integration.stamp, origin: integration.origin, build: integration.build })
    }
    pub fn applied(self, cx: &mut Cx<'_>, agent: AgentId) {
        if activity::link(cx.model, agent) == Some(self.link)
            && activity::is_at(cx.model, agent, self.child)
            && let Some(saved) = cx.model[Pi].started.change(&agent)
            && saved.child == Some(self.child.get())
        {
            saved.stamp = self.stamp;
            if saved.origin == Origin::Link && self.origin == Origin::Link {
                saved.build = self.build;
            }
        }
    }
}

pub(super) fn on_gone(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model[Pi].starting.remove_each(|_, (owner, _)| *owner == agent);
    cx.model[Pi].started.remove(&agent);
    cx.model[Pi].reloading.remove(&agent);
}

/// Optional extensions shown in `SettingsView`.
pub(super) fn extensions(model: &Model) -> Vec<ExtensionRow> {
    let Some(integration) = model[Pi].integration.get(&()) else {
        return vec![];
    };
    let harness: HarnessId = "pi".parse().expect("valid harness id");
    let choices = choices_map(model);
    integration
        .extensions
        .iter()
        .filter(|ext| !ext.required)
        .map(|ext| ExtensionRow { harness: harness.clone(), extension: ext.name.clone(), on: choices.get(&ext.name).copied().unwrap_or(ext.default_on) })
        .collect()
}

/// Handles `agent.extension` for Pi: validates plain name and manifest membership, persists choice.
pub(super) fn set_extension(cx: &mut Cx<'_>, extension: &Line, on: bool) -> Result<(), Refusal> {
    if !is_plain_name(extension.as_str()) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Not an optional Pi extension."));
    }
    let Some(integration) = cx.model[Pi].integration.get(&()) else {
        if cx.model[Pi].integration_loaded.get(&()).is_some() {
            return Err(Refusal::new(ErrorCode::Unsupported, "Pi's bundled integration isn't available."));
        }
        return Err(Refusal::new(ErrorCode::NotNow, "Pi's bundled integration hasn't loaded yet."));
    };
    let known = integration.extensions.iter().any(|ext| !ext.required && ext.name == *extension);
    if !known {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("{extension} is not an optional Pi extension of this Deckhand.")));
    }
    if let Some(&was) = cx.model[Pi].extensions.get(extension) {
        if was == on {
            return Ok(());
        }
    } else if cx.model[Pi].extensions.len() >= EXTENSIONS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many Pi extension choices."));
    }
    cx.model[Pi].extensions.insert(extension.clone(), on);
    cx.lasts();
    cx.tell(News::ExtensionChanged { extension: extension.clone(), on });
    Ok(())
}

/// Whether `agent` needs `offer`, and whether only a restart helps (`Some(true)`) vs `/reload` (`Some(false)`).
pub(super) fn needs(model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
    let started_harness = harness::started(model, agent);
    if let Some(s) = started_harness
        && s.harness.as_str() != "pi"
    {
        return None;
    }
    let version = started_harness.and_then(|s| s.program.version);
    match offer {
        OfferKind::Extensions => {
            let saved = model[Pi].started.get(&agent)?;
            let integration = model[Pi].integration.get(&())?;
            let choices = choices_map(model);
            let now = load_list(integration, &choices, version);
            (saved.extras != now.extras).then_some(true)
        }
        OfferKind::Integration => {
            let saved = model[Pi].started.get(&agent)?;
            let integration = model[Pi].integration.get(&())?;
            let choices = choices_map(model);
            let now = load_list(integration, &choices, version);
            let (reload, restart) = adopt_needs(saved, integration.origin, integration.build, integration.stamp, now.names);
            if restart {
                Some(true)
            } else if reload {
                Some(false)
            } else {
                None
            }
        }
        OfferKind::Version => {
            let pi_id: HarnessId = "pi".parse().expect("valid harness id");
            let installed = harness::installed(model, &pi_id)?.program?.version?;
            let running = version?;
            (installed > running).then_some(true)
        }
        OfferKind::Files => {
            let saved = model[Pi].started.get(&agent)?;
            let integration = model[Pi].integration.get(&())?;
            (integration.stamp != 0 && saved.stamp != integration.stamp).then_some(false)
        }
        OfferKind::Tools => None,
    }
}

pub(super) fn check(model: &Model) {
    assert!(model[Pi].extensions.len() <= EXTENSIONS_MAX, "pi extension choices exceed limit");
    for (name, _) in model[Pi].extensions.iter() {
        assert!(is_plain_name(name.as_str()), "stored pi extension name is not plain: {name}");
    }
    for (child, (agent, snapshot)) in model[Pi].starting.iter() {
        assert_eq!(snapshot.child, Some(child.get()));
        assert_eq!(harness::begins(model, *agent), Some(*child));
    }
    for (agent, _) in model[Pi].started.iter() {
        assert!(activity::is_there(model, *agent), "pi started record kept for unknown agent {agent}");
    }
}

// ---- deterministic FNV-1a content stamp

fn fnv1a_bytes(h: &mut u64, data: &[u8]) {
    let mut v = *h;
    for &b in data {
        v ^= u64::from(b);
        v = v.wrapping_mul(FNV_PRIME);
    }
    *h = v;
}

fn non_zero(h: u64) -> u64 {
    if h == 0 { 1 } else { h }
}

fn hash_file(files: &mut dyn Files, h: &mut u64, rel: &str, path: &Place) {
    if !is_real_file(files, path) {
        return;
    }
    let Ok(read) = files.read(path, STAMP_FILE_BYTES_MAX, Over::Refuse) else {
        return;
    };
    fnv1a_bytes(h, rel.as_bytes());
    fnv1a_bytes(h, &[0]);
    fnv1a_bytes(h, &read.bytes);
    fnv1a_bytes(h, &[0]);
}

fn hash_tree(files: &mut dyn Files, h: &mut u64, root: &Place, sub: &str) {
    let Some(dir) = root.inside(sub) else {
        return;
    };
    if !is_real_folder(files, &dir) {
        return;
    }
    let reach = Reach {
        entries: STAMP_ENTRIES_MAX,
        depth: STAMP_DEPTH_MAX,
        enters: &|way| way.text().is_some_and(|w| !w.split('/').any(|part| part.is_empty() || part.starts_with('.') || part == "node_modules" || part == "test")),
    };
    let Ok(listed) = files.list(&dir, &reach) else {
        return;
    };
    let mut paths: Vec<(String, Place)> = listed
        .entries
        .into_iter()
        .filter(|entry| entry.is.kind == Kind::File)
        .filter_map(|entry| {
            let rel_in_sub = entry.way.text()?;
            if rel_in_sub.split('/').any(|part| part.is_empty() || part.starts_with('.') || part == "node_modules" || part == "test") {
                return None;
            }
            let full = dir.inside(rel_in_sub)?;
            Some((format!("{sub}/{rel_in_sub}"), full))
        })
        .collect();
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    for (rel, full) in paths {
        hash_file(files, h, &rel, &full);
    }
}

fn content_stamp(files: &mut dyn Files, dir: &Place) -> u64 {
    let mut h = FNV_OFFSET;
    if let Some(manifest) = dir.inside("extensions.json") {
        hash_file(files, &mut h, "extensions.json", &manifest);
    }
    for sub in ["extensions", "lib", "skills"] {
        hash_tree(files, &mut h, dir, sub);
    }
    non_zero(h)
}

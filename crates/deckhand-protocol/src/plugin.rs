//! What a plugin is made of: its `plugin.toml`, what it may do, what was approved, and how it is called.
//! A service's spec is here too, since a plugin can bring one.

use crate::{
    id::{PluginId, SessionId},
    macros::{args, choice, wire},
    text::{Line, Sha256, Wall},
};

choice! {
    /// What a plugin may do, once the user approved it.
    pub enum PluginCapability {
        /// Bars, styles and palette actions that Deckhand draws.
        Display,
        /// Read what the desk shows.
        ReadState,
        Focus,
        SendText,
        /// Open and close sessions, tabs and panes, and run jobs.
        RunProcess,
        FileWrite,
        /// Pages: open, read and act.
        Network,
        HarnessRules,
        /// Run any command. Always asks, for each version.
        Exec,
        /// Keep a program running. Always asks, for each version.
        Service,
    }
    pub enum PaneKind { Panel, Terminal }
    pub enum RestartPolicy { Always, OnFailure, Never }
    pub enum StartPolicy {
        /// With the login agent, before Deckhand is opened.
        Login,
        Deckhand,
        Manual,
    }
    pub enum LogStream { Current, Previous }
}

args! {
    /// `plugin.toml`. A key that isn't here is refused.
    pub struct PluginManifest {
        id: PluginId, version: Line, api: u32, name: Line, capabilities: Vec<PluginCapability>
        ; description: Line, icon: Line, open: Line, background: bool, actions: Vec<ManifestAction>, events: Vec<ManifestEvent>, panes: Vec<ManifestPane>,
          link_handlers: Vec<ManifestLinkHandler>, services: Vec<ServiceSpec>
    }
    pub struct ManifestAction { id: Line, title: Line ; subtitle: Line, shortcut: Line }
    /// Which events its worker hears. Without any: every one it may read.
    pub struct ManifestEvent { event: Line }
    pub struct ManifestPane { id: Line, title: Line, kind: PaneKind ; entry: Line, argv: Vec<String>, folder: Line, placement: Line }
    pub struct ManifestLinkHandler { id: Line, pattern: Line ; action: Line, pane: Line }

    /// `service.toml`, and a plugin's `[[services]]`. A key that isn't here is refused.
    pub struct ServiceSpec {
        name: Line, argv: Vec<String>
        ; description: Line, folder: Line, pass_env: Vec<String>, ports: Vec<u16>, open: Line, health: Line, restart: RestartPolicy, start: StartPolicy
    }

    /// A plugin's action, with who asks: the machine it is on is in `plugin`, and the package that asks is
    /// named by its hash. A window fills in both; the plugin's own code has no say in them. The core runs
    /// it as that plugin, never as the user.
    pub struct PluginCall { plugin: PluginId, package: Sha256, action: Line ; args: serde_json::Value, session: SessionId }
}

wire! {
    /// The user reviewed a plugin installed here: it may run here, with these capabilities.
    pub struct LocalApproved { plugin: PluginId, package: Sha256, capabilities: Vec<PluginCapability>, at: Wall }
    /// The user reviewed a plugin of another machine: its panel may be drawn here, for that machine's
    /// plugin. Nothing of it runs here, and the same package installed here still needs its own approval.
    pub struct RemoteUiApproved { package: Sha256, at: Wall }

    /// What a plugin shows outside its own panel. Deckhand draws it.
    pub struct PluginShown { bars: Vec<PluginBar>, styles: Vec<PluginStyle>, actions: Vec<ManifestAction> }
    pub struct PluginBar { id: Line, text: Line ; tone: crate::command::agents::Tone, action: Line, session: SessionId }
    pub struct PluginStyle { on: StyledRow ; color: Line, icon: Line, order: i32, hidden: bool }
    /// A plugin's window code, as the core approved it.
    pub struct PluginBundle { plugin: PluginId, package: Sha256, local: bool, capabilities: Vec<PluginCapability>, files: Vec<BundleFile>, manifest: PluginManifest }
    pub struct BundleFile { path: String, sha256: Sha256, text: String }
}

args! {
    pub struct StyledSession { session: SessionId }
    pub struct StyledFile { path: String }
}
crate::macros::union! {
    "kind"
    pub enum StyledRow {
        Session(StyledSession) = "session",
        File(StyledFile) = "file",
    }
}

/// A value in a plugin's store: any JSON but `null`, which is how one is taken out.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), ts(type = "unknown"))]
#[serde(try_from = "serde_json::Value", into = "serde_json::Value")]
pub struct StoredValue(serde_json::Value);

impl StoredValue {
    pub fn new(value: serde_json::Value) -> Option<Self> {
        (!value.is_null()).then_some(Self(value))
    }
    pub fn get(&self) -> &serde_json::Value {
        &self.0
    }
}
impl TryFrom<serde_json::Value> for StoredValue {
    type Error = &'static str;
    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("a stored value can't be null")
    }
}
impl From<StoredValue> for serde_json::Value {
    fn from(value: StoredValue) -> Self {
        value.0
    }
}
crate::id::no_ids!(StoredValue);
#[cfg(test)]
impl crate::sample::Sample for StoredValue {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(crate::sample::Sample::sample(from))
    }
}

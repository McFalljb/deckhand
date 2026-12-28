//! What a plugin is made of: its `plugin.toml`, what it may do, what was approved, and how it is called.
//! A service's spec is here too, since a plugin can bring one.

use crate::{
    id::{ConversationId, MachineId, PluginId, SessionId},
    json::{self, BadJson, Json},
    limits::{CLIENT_JSON, HOST_SETTINGS_BYTES_MAX},
    macros::{args, checked, choice, names, wire},
    message::write,
    number::Count,
    stream::Streamed,
    text::{HostPath, Line, Secret, Sha256, Wall},
    which::{OneSession, OrAll},
};

/// Only presentation owned by the host, never its settings or recovery controls.
pub const ELIGIBLE_REPLACEMENT_SLOTS: &[&str] = &["status_bar"];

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
        /// Place panes in approved built-in UI slots locally. Always asks for each version at every safety level, naming every slot.
        UiOverride,
    }
    pub enum PaneKind { Panel, Terminal }
    pub enum StartPolicy {
        /// With the login agent, before Deckhand is opened.
        Login,
        Deckhand,
        Manual,
    }
    pub enum LogStream { Current, Previous }
}

names! {
    pub enum RestartPolicy { Always = "always", OnFailure = "on-failure", Never = "never" }
}

checked! {
    /// `service.toml`, and a plugin's `[[services]]`. A key that isn't here is refused. `argv`, or `cmd` for the
    /// login shell. Left out, `cwd` is the home folder, `restart` is `on-failure` and `start` is
    /// `deckhand`. `health` is `tcp:` and one of `ports`. All of it as the file has it: `label` is what is shown of
    /// a name or a description.
    pub struct ServiceSpec {
        name: String
        ; argv: Vec<String>, cmd: String, description: String, cwd: String, pass_env: Vec<String>, ports: Vec<u16>, open: String, health: String, restart: RestartPolicy, start: StartPolicy
    }
}

/// The port of a page of this machine: `http://127.0.0.1:8000/x`.
fn port_here(open: &str) -> Option<&str> {
    let rest = open.strip_prefix("http://").or_else(|| open.strip_prefix("https://"))?;
    let host = rest.split(['/', '?', '#']).next()?;
    let port = ["127.0.0.1:", "localhost:", "[::1]:"].iter().find_map(|here| host.strip_prefix(here))?;
    let plain = open.len() <= 512 && open.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') && !port.starts_with(['0', '+']);
    plain.then_some(port)
}

impl ServiceSpec {
    /// A name or a description of it as it is shown: on one line, without what nobody would see.
    pub fn label(text: &str) -> Line {
        Line::cleaned(text)
    }
    /// v1's rules: its files are used in place. (Not that `pass_env` can't name what only v1 set.)
    pub fn check(&self) -> Result<(), &'static str> {
        let ports = self.ports.as_deref().unwrap_or_default();
        let listed = |port: &str| port.parse().is_ok_and(|port: u16| ports.contains(&port));
        let argv = self.argv.iter().flatten();
        let bytes = argv.clone().chain(&self.cmd).map(String::len).sum::<usize>();
        let mut texts = argv.clone().chain([&self.name]).chain(self.description.iter().chain(&self.cmd).chain(&self.cwd));
        let env_name = |name: &String| !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        let rules = [
            (self.name.len() <= 80 && !self.name.contains(['\r', '\n']) && !Self::label(&self.name).as_str().is_empty(), "`name` is one line of 1 to 80 bytes"),
            (self.description.as_ref().is_none_or(|text| text.len() <= 512), "`description` is over 512 bytes"),
            (self.argv.is_some() != self.cmd.is_some(), "give `argv` or `cmd`, one of them"),
            (self.argv.as_ref().is_none_or(|argv| argv.first().is_some_and(|program| !program.is_empty())), "`argv` is empty"),
            (argv.clone().next().is_none_or(|program| program.starts_with('/') || !program.contains('/')), "`argv` starts with a program's name or its whole path"),
            (self.cmd.as_ref().is_none_or(|cmd| !cmd.trim().is_empty()), "`cmd` is empty"),
            (argv.clone().count() <= 64 && bytes <= 16 << 10, "a command has at most 64 words and 16 KiB"),
            (texts.all(|text| !text.contains('\0')), "a text has a zero byte in it"),
            (self.cwd.as_ref().is_none_or(|cwd| (1..=4096).contains(&cwd.len()) && !cwd.contains(['\r', '\n'])), "`cwd` isn't a path"),
            (self.cwd.iter().all(|cwd| cwd.split('/').all(|part| part != "..")), "`cwd` can't have `..` in it"),
            (self.pass_env.as_ref().is_none_or(|names| names.len() <= 32 && names.iter().all(env_name)), "`pass_env` is at most 32 names of environment variables"),
            (self.pass_env.iter().flatten().all(|name| !name.starts_with("DECKHAND_")), "`pass_env` names a variable that is Deckhand's own"),
            (ports.len() <= 8 && ports.iter().enumerate().all(|(i, port)| *port >= 1024 && !ports[..i].contains(port)), "`ports` are at most 8 different ones from 1024 up"),
            (self.health.as_ref().is_none_or(|health| health.strip_prefix("tcp:").is_some_and(listed)), "`health` is `tcp:` and one of `ports`"),
            (self.open.as_ref().is_none_or(|url| url.is_empty() || port_here(url).is_some_and(listed)), "`open` is a page of this machine on one of `ports`"),
        ];
        rules.iter().find(|(fits, _)| !fits).map_or(Ok(()), |(_, why)| Err(*why))
    }
}

args! {
    /// `plugin.toml`. A key that isn't here is refused.
    pub struct PluginManifest {
        id: PluginId, version: Line, api: u32, name: Line, capabilities: Vec<PluginCapability>
        ; description: Line, icon: Line, open: Line, background: bool, actions: Vec<ManifestAction>, events: Vec<ManifestEvent>, panes: Vec<ManifestPane>,
          link_handlers: Vec<ManifestLinkHandler>, services: Vec<ServiceSpec>, themes: Vec<ManifestTheme>, layouts: Vec<ManifestLayout>, panel_overrides: Vec<ManifestPanelOverride>
    }
    /// `handler`: the name under which its worker has what this one does, so that several can share it. Without it, that is
    /// its `id`.
    pub struct ManifestAction { id: Line, title: Line ; subtitle: Line, shortcut: Line, handler: Line }
    /// Which events its worker hears: one by its name, or each that begins like it if it ends with `*`. Without a list: every one
    /// that it may read. What is the plugin's own (its actions, and the ends of what it ran) it hears in any case.
    pub struct ManifestEvent { event: Line }
    pub struct ManifestPane { id: Line, title: Line, kind: PaneKind ; entry: Line, argv: Vec<String>, folder: Line, placement: Line }
    #[derive(Eq)]
    pub struct ManifestTheme { id: Line, title: Line, file: Line }
    #[derive(Eq)]
    pub struct ManifestLayout { id: Line, title: Line, file: Line }
    #[derive(Eq)]
    pub struct ManifestPanelOverride { panel: Line, pane: Line, title: Line ; description: Line }
    pub struct ManifestLinkHandler { id: Line, pattern: Line ; action: Line, pane: Line }

    /// A plugin's action, with who asks: the machine it is on is in `plugin`, and the package that asks is
    /// named by its hash. A window fills in both; the plugin's own code has no say in them. The core runs
    /// it as that plugin, never as the user.
    /// `generation` is mandatory from a local window. Other clients are ordinary callers, never a pane.
    pub struct PluginCall { plugin: PluginId, package: Sha256, action: Line ; args: Json, session: SessionId, generation: Count }
}

args! {
    /// What the core gives `deckhand-plugin-host` on its standard input: the length of this JSON (a little-endian `u32`, at
    /// most `HOST_SETTINGS_BYTES_MAX`), this, and then nothing more. The pipe stays open for as long as the core lives, and its
    /// end is the host's end. So nobody else may have the end that the core writes to.
    pub struct HostSettings { socket: HostPath, workers: Vec<WorkerSettings> }
    /// One worker, as the user approved it. `events` and `actions` are its manifest's; without `events` it hears each that it
    /// listens for, and with an empty list none.
    pub struct WorkerSettings { plugin: PluginId, package: Sha256, token: Secret, source: String, actions: Vec<ManifestAction>, budget: WorkerBudget ; events: Vec<ManifestEvent> }
    /// What its engine may take. `steps` and `time_ms` are for its load and for each event anew.
    #[derive(Copy)]
    pub struct WorkerBudget { memory_bytes: Count, steps: Count, time_ms: u32 }
}
impl HostSettings {
    /// As they go to the host. `None`: that is more than it takes.
    pub fn write(&self) -> Option<Vec<u8>> {
        let json = write(self);
        let length = u32::try_from(json.len()).ok().filter(|length| *length <= HOST_SETTINGS_BYTES_MAX)?;
        Some([&length.to_le_bytes(), &json[..]].concat())
    }
    /// What came after the length. What is wrong with it is said without anything that was in it, for that could be a token.
    pub fn read(json: &[u8]) -> Result<Self, BadJson> {
        json::check_quietly(json, CLIENT_JSON)?;
        json::parse(json).map_err(|_| BadJson("these aren't the settings of a plugin host".into()))
    }
}

wire! {
    /// The user reviewed a plugin installed here: it may run here, with these capabilities.
    pub struct LocalApproved { plugin: PluginId, package: Sha256, capabilities: Vec<PluginCapability>, at: Wall }
    /// The user reviewed a plugin of another machine: its panel may be drawn here, for that machine's
    /// plugin. Nothing of it runs here, and the same package installed here still needs its own approval.
    pub struct RemoteUiApproved { package: Sha256, machine: MachineId, plugin: PluginId, at: Wall }

    /// What a plugin shows outside its own panel. Deckhand draws it.
    pub struct PluginShown { bars: Vec<PluginBar>, styles: Vec<PluginStyle>, actions: Vec<ManifestAction> }
    pub struct BundleFile { path: String, code: Streamed }
}
checked! {
    /// A plugin's window code and declared resources, as the core approved them.
    pub struct PluginBundle { plugin: PluginId, package: Sha256, generation: Count, local: bool, capabilities: Vec<PluginCapability>, files: Vec<BundleFile>, manifest: PluginManifest }
}
impl PluginBundle {
    pub fn check(&self) -> Result<(), &'static str> {
        if !self.local || self.plugin.machine.is_some() {
            let spec = &self.manifest;
            if self.capabilities.contains(&PluginCapability::UiOverride)
                || spec.capabilities.contains(&PluginCapability::UiOverride)
                || spec.themes.iter().flatten().next().is_some()
                || spec.layouts.iter().flatten().next().is_some()
                || spec.panel_overrides.iter().flatten().next().is_some()
                || self.files.iter().any(|f| !f.path.ends_with(".js"))
            {
                return Err("Only local approved packages can offer themes, layouts or panel overrides.");
            }
        }
        Ok(())
    }
}

args! {
    /// `on`: the sessions it is shown in. The same `id` in one session and in all of them is two bars. `action`: the plugin's own
    /// that a click runs; the bar of anybody else has none.
    pub struct PluginBar { id: Line, text: Line, on: OrAll<OneSession> ; tone: crate::command::agents::Tone, action: Line }
    pub struct PluginStyle { on: StyledRow ; color: Line, icon: Line, order: i32, hidden: bool }
    pub struct StyledSession { session: SessionId }
    pub struct StyledConversation { conversation: ConversationId }
    pub struct StyledFile { path: String }
}
crate::macros::choice! {
    pub enum StyledKind { Session, Conversation, File }
}
crate::macros::union! {
    "kind"
    pub enum StyledRow {
        Session(StyledSession) = "session",
        Conversation(StyledConversation) = "conversation",
        File(StyledFile) = "file",
    }
}

/// A value in a plugin's store: any JSON but `null`, which is how one is taken out.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), ts(type = "unknown"))]
#[serde(try_from = "Json", into = "Json")]
pub struct StoredValue(Json);

impl StoredValue {
    pub fn new(value: Json) -> Option<Self> {
        (value.text() != "null").then_some(Self(value))
    }
    pub fn get(&self) -> &Json {
        &self.0
    }
}
impl TryFrom<Json> for StoredValue {
    type Error = &'static str;
    fn try_from(value: Json) -> Result<Self, Self::Error> {
        Self::new(value).ok_or("a stored value can't be null")
    }
}
impl From<StoredValue> for Json {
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

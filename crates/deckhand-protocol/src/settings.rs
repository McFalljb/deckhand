//! What `setting.set` changes: one setting at a time, each with a value of its own type. Settings with an
//! effect of their own (web access, accounts, the agent policy) have commands of their own.

use serde::de::Error as _;

use crate::{
    id::{HasIds, PluginId, SeeId},
    json::{self, Fields, Object, Typed},
    macros::{args, by_fields, checked, choice, names, union},
    number::Count,
    text::{HarnessId, Line, Sha256},
};

// A look is not a Setting: no general settings writer can select package resources.
args! {
    pub struct UiLook { theme: ThemeSource, layout: LayoutSource, panels: std::collections::BTreeMap<Line, PanelSource>, reset_epoch: Count }
    pub struct ShippedLook {}
    pub struct AutoLayout {}
    pub struct UserPanel {}
    pub struct UserLook { name: Line }
    pub struct PluginLook { plugin: PluginId, package: Sha256, id: Line }
    pub struct PluginPanel { plugin: PluginId, package: Sha256, pane: Line }
}
union! {
    "kind" pub enum ThemeSource { Shipped(ShippedLook) = "shipped", User(UserLook) = "user", Plugin(PluginLook) = "plugin" }
    "kind" pub enum LayoutSource { Auto(AutoLayout) = "auto", Shipped(ShippedLook) = "shipped", User(UserLook) = "user", Plugin(PluginLook) = "plugin" }
    "kind" pub enum PanelSource { Shipped(ShippedLook) = "shipped", User(UserPanel) = "user", Plugin(PluginPanel) = "plugin" }
}
impl Default for UiLook {
    fn default() -> Self {
        Self { theme: ThemeSource::Shipped(ShippedLook {}), layout: LayoutSource::Auto(AutoLayout {}), panels: Default::default(), reset_epoch: Count::default() }
    }
}

macro_rules! settings {
    ($( $(#[$m:meta])* $v:ident($t:ty) = $name:tt; )*) => {
        names! {
            /// The settings that `setting.set` changes.
            pub enum SettingName { $( $(#[$m])* $v = $name ),* }
        }
        /// A setting and its new value.
        #[derive(Debug, Clone, PartialEq)]
        #[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), serde(tag = "name", content = "value", deny_unknown_fields))]
        pub enum Setting { $( $(#[$m])* #[cfg_attr(feature = "export", serde(rename = $name))] $v($t) ),* }
        impl Setting {
            pub fn name(&self) -> SettingName {
                match self { $( Self::$v(_) => SettingName::$v ),* }
            }
        }
        impl Object for Setting {
            fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
                let read = match fields.needed("name")? { $( SettingName::$v => Self::$v(fields.needed("value")?) ),* };
                fields.no_others(&["name", "value"])?;
                Ok(read)
            }
            fn put_fields<M: serde::ser::SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
                to.serialize_entry("name", &self.name())?;
                match self { $( Self::$v(value) => to.serialize_entry("value", value) ),* }
            }
        }
        by_fields!(Setting);
        #[cfg(test)]
        impl $crate::sample::Sample for Setting {
            fn sample(from: &mut $crate::sample::Source) -> Self {
                match SettingName::sample(from) { $( SettingName::$v => Self::$v($crate::sample::Sample::sample(from)) ),* }
            }
        }
    };
}

settings! {
    /// The look, by its name.
    Theme(Line) = "theme";
    Appearance(Appearance) = "appearance";
    /// The size of everything but terminals and editors.
    TextSize(TextSize) = "text_size";
    /// In points, 9 to 28; 0 is the look's own.
    TerminalTextSize(u16) = "terminal_text_size";
    ReduceMotion(bool) = "reduce_motion";
    /// Panes without the keyboard are a little darker.
    DimPanes(bool) = "dim_panes";
    /// Sessions run on when Deckhand quits or updates.
    KeepSessions(bool) = "keep_sessions";
    /// Temporary and missing folders are left out of the Projects list.
    TidyProjects(bool) = "tidy_projects";
    /// Atlas may send notifications while Deckhand is in the background.
    AtlasNotifications(bool) = "atlas_notifications";
    Notifications(NotificationSettings) = "notifications";
    CloseConfirm(CloseConfirm) = "close_confirm";
    /// So many minutes nothing happens in an agent, or in what it runs, before somebody is told that it stands still. 1 to 1440.
    StallMinutes(u16) = "stall_minutes";
    /// So many hours an agent that another one started may be at work, unless its profile says otherwise. 1 to 168.
    SubagentHours(u16) = "subagent_hours";
}

impl HasIds for Setting {
    fn each_id(&mut self, _: SeeId<'_>) {}
}

/// All of them, as they are. One of a later build is left out.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(transparent)]
pub struct Settings(pub Vec<Setting>);

impl<'de> serde::Deserialize<'de> for Settings {
    fn deserialize<D: serde::Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let mut all = vec![];
        for one in Vec::<Typed>::deserialize(from)? {
            let [name] = json::words(one.text().as_bytes(), [&["name"]]);
            if name.as_str().is_none_or(|name| SettingName::from_name(name).is_some()) {
                all.push(one.read().map_err(D::Error::custom)?);
            }
        }
        Ok(Self(all))
    }
}
crate::id::no_ids!(Settings);
#[cfg(test)]
impl crate::sample::Sample for Settings {
    fn sample(from: &mut crate::sample::Source) -> Self {
        Self(crate::sample::Sample::sample(from))
    }
}

choice! {
    pub enum Appearance { System, Light, Dark }
    pub enum TextSize { Small, Medium, Default, Large }
    /// When closing a running tab asks.
    pub enum CloseRule {
        /// While a program runs in it, or an agent works.
        Auto,
        Always,
        Never,
    }
    pub enum TabKind { Agent, Shell, Editor, Diff, Markdown, Image, Browser, App, Changes }
    /// When a notice is one of the system's, too.
    pub enum NotifyWhen {
        Never,
        /// While Deckhand isn't in front.
        Background,
        Always,
    }
    /// One of macOS's own, by its name.
    pub enum NoticeSound { None, Tink, Glass, Pop, Ping, Purr, Hero, Bottle, Basso }
}

args! {
    /// What is left out stays as it is.
    pub struct NotificationSettings { ; finished: NotifyBy, waiting: NotifyBy, errors: NotifyBy, jobs: NotifyBy, dock_badge: bool }
    /// How one kind of notice reaches the user. `sound`: while Deckhand isn't in front, and with `system` as `always`
    /// also when it is. (Of a job that finished only the bell tells: the rest is up to the job's own `notify`.)
    pub struct NotifyBy { bell: bool, system: NotifyWhen, sound: NoticeSound }
}
checked! {
    /// `harness`: only for its agents, and then this goes before the rule for all of them. (v1 had two for agents. Its
    /// `claude` was the one for every harness but pi, so it is the one for all here, and its `pi` the one for `pi`.)
    pub struct CloseConfirm { kind: TabKind, rule: CloseRule ; harness: HarnessId }
}
impl CloseConfirm {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.harness.is_some() && self.kind != TabKind::Agent { Err("only the tab of an agent has a `harness`") } else { Ok(()) }
    }
}

impl NotificationSettings {
    /// As they are until the user changes them.
    pub fn at_first() -> Self {
        let by = |system, sound| Some(NotifyBy { bell: true, system, sound });
        Self {
            finished: by(NotifyWhen::Never, NoticeSound::None),
            waiting: by(NotifyWhen::Background, NoticeSound::Tink),
            errors: by(NotifyWhen::Background, NoticeSound::None),
            jobs: by(NotifyWhen::Background, NoticeSound::None),
            dock_badge: Some(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whoever comes from v1 with nothing changed hears and sees the same.
    #[test]
    fn notices_begin_as_in_v1() {
        let silent = |system| serde_json::json!({ "bell": true, "system": system, "sound": "none" });
        let at_first = serde_json::json!({
            "finished": silent("never"),
            "waiting": { "bell": true, "system": "background", "sound": "tink" },
            "errors": silent("background"),
            "jobs": silent("background"),
            "dock_badge": true,
        });
        assert_eq!(serde_json::to_value(NotificationSettings::at_first()).unwrap(), at_first);
    }
}

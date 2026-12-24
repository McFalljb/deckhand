//! What `setting.set` changes: one setting at a time, each with a value of its own type. Settings with an
//! effect of their own (web access, accounts, the agent policy) have commands of their own.

use serde::de::Error as _;

use crate::{
    id::{HasIds, SeeId},
    json::{self, Fields, Object, Typed},
    macros::{args, by_fields, choice, names},
    text::Line,
};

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
}

args! {
    pub struct NotificationSettings { ; finished: NotifyBy, waiting: NotifyBy, errors: NotifyBy, jobs: NotifyBy, dock_badge: bool }
    /// How one kind of notice reaches the user besides the bell.
    pub struct NotifyBy { bell: bool, system: bool, sound: bool }
    pub struct CloseConfirm { kind: TabKind, rule: CloseRule }
}

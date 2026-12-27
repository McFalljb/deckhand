//! Which ones a command is about, and where it counts. **Leaving something out never makes a command do more**, so one
//! that can be about all of something names them: `{"which": {"job": "job_3"}}` or `{"which": {"all": true}}`, and
//! neither is refused. One that can count everywhere says so in the same way: `{"place": {"default": true}}`. Nor does
//! an empty list ever stand for everything.

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::{
    activity::NonEmpty,
    caller::AgentRole,
    id::{HasIds, JobId, NoticeId, PluginId, ProjectId, SeeId, SessionId, SkillId, TabId, no_ids},
    json::{Fields, Object},
    macros::{args, by_fields, checked, one_of},
    text::{FileArg, HarnessId, Line},
};

/// This one, or all there are.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema), serde(untagged))]
pub enum OrAll<T> {
    This(T),
    All(Everything),
}
args! {
    pub struct Everything { all: Yes }

    pub struct OneJob { job: JobId }
    pub struct OnePlugin { plugin: PluginId }
    pub struct OneSkill { skill: SkillId }
    pub struct OneTab { tab: TabId }
    pub struct OneRole { role: AgentRole }
    pub struct OneSession { session: SessionId }
    pub struct ForOneHarness { harness: HarnessId }
    pub struct FromSource { source: FileArg }
    pub struct TheseProjects { projects: NonEmpty<ProjectId> }
    pub struct TheseHarnesses { harnesses: NonEmpty<HarnessId> }
    pub struct TheseTools { tools: NonEmpty<Line> }
}
checked! {
    /// `folders`: those that are no project here. Being in any of the two lists is enough.
    pub struct ThesePlaces { ; projects: NonEmpty<ProjectId>, folders: NonEmpty<FileArg> }
}
impl ThesePlaces {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.projects.is_some() || self.folders.is_some() { Ok(()) } else { Err("name `projects` or `folders`, or say `all`: true") }
    }
}
one_of! {
    /// Where a choice counts.
    pub enum Place {
        /// In every project that didn't choose for itself, and where there is no project.
        Default(Yes) = "default",
        Project(ProjectId) = "project",
    }
    /// Where a tool is on or off. Chats have tools of their own, and are in no project.
    pub enum ToolPlace {
        /// Wherever nothing else was chosen.
        Default(Yes) = "default",
        Chats(Yes) = "chats",
        Project(ProjectId) = "project",
    }
    /// What can follow a template: everything but the default, which no template sets.
    pub enum TemplatePlace {
        Chats(Yes) = "chats",
        Project(ProjectId) = "project",
    }
    pub enum NoticesOf {
        Notice(NoticeId) = "notice",
        Session(SessionId) = "session",
    }
}

impl<T> OrAll<T> {
    pub const ALL: Self = Self::All(Everything { all: Yes });
}
impl<T: Object> Object for OrAll<T> {
    fn from_fields(mut fields: Fields) -> Result<Self, serde_json::Error> {
        if fields.is_empty() {
            return Err(serde::de::Error::custom("say which, or `all`: true"));
        }
        match fields.optional::<Yes>("all")? {
            Some(all) => fields.no_others(&["all"]).map(|()| Self::All(Everything { all })),
            None => T::from_fields(fields).map(Self::This),
        }
    }
    fn put_fields<M: serde::ser::SerializeMap>(&self, to: &mut M) -> Result<(), M::Error> {
        match self {
            Self::This(it) => it.put_fields(to),
            Self::All(all) => all.put_fields(to),
        }
    }
}
by_fields!(OrAll<T>, T: Object);
impl<T: HasIds> HasIds for OrAll<T> {
    fn each_id(&mut self, see: SeeId<'_>) {
        if let Self::This(it) = self {
            it.each_id(see);
        }
    }
}
#[cfg(test)]
impl<T: crate::sample::Sample> crate::sample::Sample for OrAll<T> {
    fn sample(from: &mut crate::sample::Source) -> Self {
        if from.byte().is_multiple_of(4) { Self::ALL } else { Self::This(T::sample(from)) }
    }
}

/// `true`, for what is said by saying it. There is no `false` of it: that would be to say nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "export", derive(ts_rs::TS), ts(type = "true"))]
pub struct Yes;
no_ids!(Yes);

impl Serialize for Yes {
    fn serialize<S: Serializer>(&self, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_bool(true)
    }
}
impl<'de> Deserialize<'de> for Yes {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        if bool::deserialize(from)? { Ok(Self) } else { Err(serde::de::Error::custom("only `true` can be said here")) }
    }
}
#[cfg(feature = "export")]
impl schemars::JsonSchema for Yes {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Yes".into()
    }
    fn inline_schema() -> bool {
        true
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({ "type": "boolean", "const": true })
    }
}
#[cfg(test)]
impl crate::sample::Sample for Yes {
    fn sample(_: &mut crate::sample::Source) -> Self {
        Self
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::{
        command::{Command, CommandArgs, CommandName, EachCommand, each_command},
        sample::Source,
    };

    /// One of each command, as it is sent.
    struct Sent(Vec<(CommandName, Value)>);
    impl EachCommand for Sent {
        fn visit<C: CommandArgs>(&mut self) {
            let command: Command = C::sample(&mut Source::new(vec![7; 200])).into();
            self.0.push((C::NAME, serde_json::to_value(command).unwrap()));
        }
    }

    /// Nothing named, or something empty, is never read as everything there is.
    #[test]
    fn what_a_command_is_about_is_said() {
        use CommandName::*;
        let mut sent = Sent(vec![]);
        each_command(&mut sent);
        let taken = |command: &Value| serde_json::from_value::<Command>(command.clone()).is_ok();
        let mut found = vec![];
        for (name, mut command) in sent.0 {
            assert!(taken(&command), "{command}");
            // (`agent.restart` and `agent.reload` have a kind of their own for all agents of a harness)
            let Some(field) = ["which", "content"].into_iter().find(|field| command[*field].is_object() && command[*field].get("kind").is_none()) else { continue };
            // (without one: those of the caller's own session, never all)
            let has_own = name == BrowserTabs;
            let one = command[field].clone();
            let mut with = |which: Value| {
                command[field] = which;
                taken(&command)
            };
            for none in [json!({}), json!(null), json!([]), json!(""), json!("all"), json!({ "all": false }), json!({ "all": null }), json!({ "every": true })] {
                assert_eq!(with(none.clone()), has_own && none.is_null(), "{name} with {none}");
            }
            for (key, value) in one.as_object().unwrap() {
                for empty in [json!({ key: null }), json!({ key: "" }), json!({ key: [] }), json!({ key: value, "all": true })] {
                    assert!(!with(empty.clone()), "{name} with {empty}");
                }
            }
            assert_eq!(with(json!({ "all": true })), field == "which", "{name}");
            command.as_object_mut().unwrap().remove(field);
            assert_eq!(taken(&command), has_own, "{command}");
            found.push(name);
        }
        let named = [
            ProjectForgetMissing,
            PaneSplit,
            NoticeMarkRead,
            StandingApprovalAdd,
            AgentUnwatch,
            CommentSend,
            DocClose,
            BrowserTabs,
            SkillTrust,
            SkillAdopt,
            AgentProfileAdopt,
            LibraryInstructionApply,
            JobStop,
            JobPause,
            JobResume,
            JobMarkRead,
            PluginReload,
            PluginDisable,
            PluginStyleClear,
        ];
        assert_eq!(found, named);
    }

    #[test]
    fn one_of_several_is_one() {
        let taken = |command: Value| serde_json::from_value::<Command>(command).map(drop).map_err(|why| why.to_string());
        let split = |content: Value| taken(json!({ "type": "pane.split", "direction": "right", "content": content }));
        let listen = |at: Value| taken(json!({ "type": "web.set_listen", "at": at }));
        let clear = |styles: Value| taken(json!({ "type": "plugin.style_clear", "which": { "match": styles } }));
        for good in [
            split(json!({ "move": "tab_1" })),
            split(json!({ "shell": {} })),
            split(json!({ "shell": { "size": "not_laid_out" } })),
            listen(json!({ "all_interfaces": true })),
            listen(json!({ "address": "0.0.0.0:80" })),
            listen(json!({ "address": "[::]:7433" })),
            clear(json!({ "kind": "file" })),
            clear(json!({ "id": "ses_1" })),
            clear(json!({ "kind": "session", "id": "ses_1" })),
        ] {
            assert_eq!(good, Ok(()));
        }
        assert!(split(json!({ "move": "tab_1", "shell": {} })).unwrap_err().contains("say one of move, shell, and only one"));
        assert!(split(json!({ "tab": "tab_1" })).unwrap_err().contains("unknown field `tab`"));
        assert!(taken(json!({ "type": "web.set_listen" })).is_err() && listen(json!({})).is_err());
        for bad in [json!({ "all_interfaces": false }), json!({ "address": "" }), json!({ "address": "localhost" }), json!({ "address": "127.0.0.1:0" }), json!({ "address": "::1:7433" })] {
            assert!(listen(bad.clone()).is_err(), "{bad}");
        }
        assert!(clear(json!({ "id": "" })).is_err());
    }
}

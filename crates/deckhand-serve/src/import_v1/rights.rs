//! What v1's settings for agents become (`docs/plans/rust-core-rewrite.md` §3.13). No caller may do more afterwards than v1 let
//! it, whatever was set.

use std::collections::BTreeMap;

use deckhand_protocol::{
    caller::AgentRole,
    policy::{Act, Capability, Control, Decision, Level, Policy, PolicyChange, Reach, RolePolicy, ScriptPolicy},
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

/// What the user has chosen everywhere, for the `settings` of v1's workspace file.
pub fn choices(saved: &Value) -> Vec<PolicyChange> {
    Settings::read(saved).policy().choices()
}

/// The callers that had a confirmation table.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Who {
    Script,
    /// Atlas and the agents of jobs.
    Control,
    /// The agent of a tab.
    Panel,
}
impl Who {
    pub const ALL: [Self; 3] = [Self::Script, Self::Control, Self::Panel];
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    TabClose,
    SessionRestart,
    SettingsWrite,
    AppQuit,
    Delete,
    FsWrite,
    OpenLink,
    PanelAction,
    LibraryWrite,
}
impl Class {
    pub const ALL: [Self; 9] = [Self::TabClose, Self::SessionRestart, Self::SettingsWrite, Self::AppQuit, Self::Delete, Self::FsWrite, Self::OpenLink, Self::PanelAction, Self::LibraryWrite];
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// The user confirms.
    Ask,
    Auto,
    /// The caller confirms by itself, with a token it got in the answer. The user is never asked.
    Trusted,
}
impl Mode {
    pub const ALL: [Self; 3] = [Self::Ask, Self::Auto, Self::Trusted];
}

/// v1's settings, by its own names. Its safety dials have the same three steps as its level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    pub level: Level,
    /// The dials.
    pub mods: Level,
    pub atlas_memory: Level,
    pub atlas_skills: Level,
    /// By the numbers of `Who` and `Class`.
    pub confirm: [[Mode; Class::ALL.len()]; Who::ALL.len()],
}

impl Settings {
    /// What v1 has when the user chose this level and nothing else. `Balanced` is what it starts with.
    pub fn level(level: Level) -> Self {
        let mut confirm = [[Mode::Ask; Class::ALL.len()]; Who::ALL.len()];
        let by_itself: &[Class] = match level {
            Level::Strict => &[],
            Level::Balanced => &[Class::LibraryWrite],
            Level::Free => &[Class::LibraryWrite, Class::SettingsWrite, Class::FsWrite, Class::SessionRestart, Class::Delete],
        };
        by_itself.iter().for_each(|class| confirm[Who::Control as usize][*class as usize] = Mode::Auto);
        Self { level, mods: level, atlas_memory: level, atlas_skills: level, confirm }
    }

    /// `saved`: the `settings` of v1's workspace file. That has only what differs, so the order counts: the level first, then
    /// the dials, which are older and decide the level, and at last what was set by hand. What v1 couldn't read there, or
    /// what isn't there, is as the level has it, as in v1.
    pub fn read(saved: &Value) -> Self {
        fn word<T: DeserializeOwned>(word: Option<&str>) -> Option<T> {
            serde_json::from_value(word?.into()).ok()
        }
        let set = |name: &str| word::<Level>(saved[name].as_str());
        let level = set("permission_level").unwrap_or(Level::Balanced);
        let [mods, atlas_memory, atlas_skills] = ["dial_mods", "dial_atlas_memory", "dial_atlas_skills"].map(|dial| set(dial).unwrap_or(level));
        let mut all = Self { mods, atlas_memory, atlas_skills, ..Self::level(mods.min(atlas_memory).min(atlas_skills)) };
        for (who, own) in saved["confirm"].as_object().into_iter().flatten() {
            for (class, mode) in own.as_object().into_iter().flatten() {
                if let (Some(who), Some(class), Some(mode)) = (word::<Who>(Some(who)), word::<Class>(Some(class)), word(mode.as_str())) {
                    all.confirm[who as usize][class as usize] = mode;
                }
            }
        }
        all
    }

    fn confirms(&self, who: Who, class: Class) -> Decision {
        match self.confirm[who as usize][class as usize] {
            Mode::Ask => Decision::Ask,
            Mode::Auto | Mode::Trusted => Decision::Allow,
        }
    }

    fn act(&self, who: Who, act: Act) -> Decision {
        let unless_strict = |dial: Level| if dial == Level::Strict { Decision::Deny } else { Decision::Allow };
        match act {
            Act::CloseTab => self.confirms(who, Class::TabClose),
            Act::RestartAgent => self.confirms(who, Class::SessionRestart),
            Act::ChangeSettings => self.confirms(who, Class::SettingsWrite),
            Act::Quit => self.confirms(who, Class::AppQuit),
            Act::Delete => self.confirms(who, Class::Delete),
            // Of what a script could send, v1 asked only Atlas and jobs about this. So what stood there for scripts decided nothing.
            Act::WriteFiles if who == Who::Script => Decision::Allow,
            Act::WriteFiles => self.confirms(who, Class::FsWrite),
            Act::OpenLink => self.confirms(who, Class::OpenLink),
            Act::WriteLibrary => self.confirms(who, Class::LibraryWrite),
            Act::WriteNote => unless_strict(self.atlas_memory),
            // Only Atlas could, and it was a change of the library. Other agents may now, for their own project's
            // notes (§3.16 C), and then as they may write them.
            Act::CurateNotes if who == Who::Control => self.confirms(who, Class::LibraryWrite),
            Act::CurateNotes => unless_strict(self.atlas_memory),
            Act::WriteSkill => unless_strict(self.atlas_skills),
            // Below Free these waited as proposals.
            Act::Customise => {
                if self.atlas_skills == Level::Free {
                    Decision::Allow
                } else {
                    Decision::Ask
                }
            }
            // On Strict the mail of a tab's agent waited for the user. The others could prompt any agent without a question.
            Act::MessageAgent if who == Who::Panel && self.level_now() == Level::Strict => Decision::Ask,
            Act::MessageAgent => Decision::Allow,
        }
    }

    /// The strictest of the four. v1 kept its level in step with its dials, and a file may not have.
    fn level_now(&self) -> Level {
        self.level.min(self.mods).min(self.atlas_memory).min(self.atlas_skills)
    }

    pub fn policy(&self) -> Policy {
        let acts = |who| -> BTreeMap<Act, Decision> { Act::ALL.iter().map(|act| (*act, self.act(who, *act))).collect() };
        let everything = || -> BTreeMap<Capability, Decision> { Capability::ALL.iter().map(|it| (*it, Decision::Allow)).collect() };
        // v1 had no setting for control and reach: these are what its command table let each caller do.
        let role = |role| match role {
            AgentRole::Atlas => RolePolicy { control: Control::Deckhand, reach: Reach::PairedMachines, capabilities: everything(), acts: acts(Who::Control) },
            AgentRole::TabAgent => RolePolicy { control: Control::OwnWork, reach: Reach::LinkedProjects, capabilities: everything(), acts: acts(Who::Panel) },
            AgentRole::Job => {
                let mut capabilities = everything();
                capabilities.insert(Capability::Services, Decision::Deny);
                let mut acts = acts(Who::Control);
                acts.insert(Act::CurateNotes, acts[&Act::CurateNotes].min(acts[&Act::WriteNote]));
                RolePolicy { control: Control::Workspace, reach: Reach::AllLocal, capabilities, acts }
            }
        };
        let roles = AgentRole::ALL.iter().map(|it| (*it, role(*it))).collect();
        Policy { level: self.level_now(), roles, scripts: ScriptPolicy { acts: acts(Who::Script) } }
    }
}

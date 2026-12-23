//! What v1's settings for agents become (`docs/plans/rust-core-rewrite.md` §3.13). The importer reads them from v1's
//! workspace file into `Settings`. No caller may do more afterwards than v1 let it, whatever was set.

use std::collections::BTreeMap;

use crate::{
    caller::AgentRole,
    macros::choice,
    policy::{Act, Capability, Control, Decision, Level, Policy, Reach, RolePolicy, ScriptPolicy},
};

choice! {
    /// The callers that had a confirmation table.
    pub enum Who {
        Script,
        /// Atlas and the agents of jobs.
        Control,
        /// The agent of a tab.
        Panel,
    }
    pub enum Class { TabClose, SessionRestart, SettingsWrite, AppQuit, Delete, FsWrite, OpenLink, PanelAction, LibraryWrite }
    pub enum Mode {
        /// The user confirms.
        Ask,
        Auto,
        /// The caller confirms by itself, with a token it got in the answer. The user is never asked.
        Trusted,
    }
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
            Act::WriteFiles => self.confirms(who, Class::FsWrite),
            Act::OpenLink => self.confirms(who, Class::OpenLink),
            Act::WriteLibrary => self.confirms(who, Class::LibraryWrite),
            Act::WriteNote => unless_strict(self.atlas_memory),
            // Only Atlas could, and it was a change of the library. A tab's agent may now, for its own project's
            // notes (§3.16 C), and then as it may write them.
            Act::CurateNotes if who == Who::Control => self.confirms(who, Class::LibraryWrite).min(unless_strict(self.atlas_memory)),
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
            // On Strict a message to another agent waited for the user.
            Act::MessageAgent => {
                if self.level_now() == Level::Strict {
                    Decision::Ask
                } else {
                    Decision::Allow
                }
            }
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
                RolePolicy { control: Control::Workspace, reach: Reach::PairedMachines, capabilities, acts: acts(Who::Control) }
            }
        };
        let roles = AgentRole::ALL.iter().map(|it| (*it, role(*it))).collect();
        Policy { level: self.level_now(), roles, scripts: ScriptPolicy { acts: acts(Who::Script) } }
    }
}

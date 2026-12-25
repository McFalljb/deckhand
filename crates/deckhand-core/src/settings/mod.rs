//! What the user set: one row per setting, and the folders that Deckhand uses.

use std::collections::BTreeMap;

use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        CommandArgs,
        desk::{Done, SettingSet},
    },
    error::Refusal,
    policy::{Level, Reach},
    settings::{Setting, SettingName, Settings as Values},
    view::{PolicyView, SettingsView, WebView},
};

use crate::{
    engine::{
        Cx, Outcome,
        command::{Handle, not_built, stubs},
    },
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Settings {
        /// What the user has set.
        set: Kept<SettingName, Setting> = "settings",
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Whether programs go on without a core, from now on.
    KeepSessions(bool),
}
impl Domain for Settings {}

impl Settings {
    /// Whether what runs goes on when Deckhand quits. It does until the user says otherwise.
    pub fn keeps_sessions(&self) -> bool {
        !matches!(self.set.get(&SettingName::KeepSessions), Some(Setting::KeepSessions(false)))
    }
}

/// (As yet only `keep_sessions`: each of the others comes with whoever goes by it.)
impl Handle for SettingSet {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::setting(self.setting.name())))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Setting::KeepSessions(keeps) = self.setting else { return Err(not_built(Self::NAME)) };
        if keeps != cx.model.settings.keeps_sessions() {
            cx.model.settings.set.insert(self.setting.name(), self.setting);
            cx.tell(News::KeepSessions(keeps));
        }
        Ok(Done {}.into())
    }
}

/// Each part is whose it is: they fill it in (`tables::views!`), and until then it is empty.
pub fn settings(see: &See<'_>) -> SettingsView {
    SettingsView {
        settings: Values(vec![Setting::KeepSessions(see.model.settings.keeps_sessions())]),
        policy: PolicyView { level: Level::Strict, names: BTreeMap::new(), within: vec![], unread: vec![], set: None },
        accounts: vec![],
        choices: vec![],
        folders: vec![],
        extensions: vec![],
        usage_sources: vec![],
        web: WebView { on: false, listening: false, browsers: vec![], listen: None, address: None, pairing: None, problem: None },
        reachable: false,
        machines_on: false,
        memory_on: false,
        memory_days: 0,
        memory_links: vec![],
        plugins_on: false,
        plugins_paused: false,
        plugins_hide_rows: false,
        remote_panels: vec![],
        setup_done: false,
        job_pi: None,
        choices_problem: None,
    }
}

/// Whether temporary and missing folders are left out of the list of projects, and the others nested. (Nobody can change it yet: it
/// is as a new Deckhand has it.)
pub fn tidies_projects(_: &Model) -> bool {
    true
}

stubs! {
    desk: TokenCopyControl;
}

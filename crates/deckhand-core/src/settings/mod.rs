//! What the user set: one row per setting, and the folders that Deckhand uses.

use std::collections::BTreeMap;

use deckhand_protocol::{
    policy::Level,
    settings::Settings as Values,
    view::{PolicyView, SettingsView, WebView},
};

use crate::{
    engine::command::stubs,
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Settings {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Settings {}

/// Each part is whose it is: they fill it in (`tables::views!`), and until then it is empty.
pub fn settings(_: &See<'_>) -> SettingsView {
    SettingsView {
        settings: Values(vec![]),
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
    desk: SettingSet TokenCopyControl;
}

//! Plugins: approval by hash, capabilities, their store, what they show, and quarantine.

use deckhand_protocol::{
    id::{AskId, PluginId},
    table::Table,
    view::{AskRow, PluginView, SettingsView},
};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Plugins {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Plugins {}

pub fn plugins(_: &See<'_>) -> Option<Table<PluginId, PluginView>> {
    None
}

pub fn in_confirmations(_: &See<'_>, _: &mut Table<AskId, AskRow>) {}
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    Plugins;
    automation: PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert
        PluginOpen PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReport PluginPrompt PluginPromptReply
        PluginExec PluginExecStatus PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore;
    library: GrantUndoGroup;
}

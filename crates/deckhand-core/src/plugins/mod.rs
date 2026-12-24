//! Plugins: approval by hash, capabilities, their store, what they show, and quarantine.

use deckhand_protocol::{id::PluginId, table::Table, view::PluginView};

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

stubs! {
    automation: PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert PluginOpen
        PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReportError PluginPrompt PluginPromptReply PluginExec PluginExecStatus
        PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore;
}

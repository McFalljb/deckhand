//! Plugins: approval by hash, capabilities, their store, what they show, and quarantine.

use deckhand_protocol::{
    command::library::{GrantUndoGroup, UndoReply},
    id::{AskId, PluginId},
    table::Table,
    view::{AskRow, PluginView, SettingsView},
};

use crate::{
    engine::{Cx, Handle, Outcome, command::stubs},
    ledger,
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

/// What an agent changed under a grant goes back as one. (Also what is in a plugin: so it stands here. All else is the ledger's.)
impl Handle<Plugins> for GrantUndoGroup {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<UndoReply> {
        ledger::undo_group(cx, self.group)
    }
}

stubs! {
    Plugins;
    automation: PluginList PluginCheck PluginReload PluginPropose PluginApprove PluginApproveRemotePanel PluginRevokeRemotePanel PluginDisable PluginRevert
        PluginOpen PluginSetEnabled PluginPauseAll PluginAllowHideRows PluginAction PluginRegisterAction PluginReport PluginPrompt PluginPromptReply
        PluginExec PluginExecStatus PluginExecCancel PluginBarSet PluginBarRemove PluginStyleSet PluginStyleClear PluginStore;
}

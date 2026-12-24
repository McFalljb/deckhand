//! What every coding agent has in common: the adapter trait, detection, install, launch flags, accounts and fallbacks.

pub mod manifest;

use deckhand_protocol::view::{StartView, ToolsView};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Harness {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Harness {}

pub fn start(_: &See<'_>) -> Option<StartView> {
    None
}
pub fn tools(_: &See<'_>) -> Option<ToolsView> {
    None
}

stubs! {
    agents: AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject AgentRuleRemove
        AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault PanelSet PanelRemove PanelAction AgentReloadLater AgentDismissBanner;
}

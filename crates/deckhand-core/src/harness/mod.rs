//! What every coding agent has in common: the adapter trait, detection, install, launch flags, accounts and fallbacks.
//!
//! | Who | Calls |
//! |---|---|
//! | whoever wants an agent: a command, a job, Atlas | `looks`, then `start` in its step (`start.rs`). A command: `warns` in its `Handle::warns`, and `agreed` in its `run` |
//! | whoever starts one again | the same with `restarts`, and once that program is gone `looks` and `start` |
//! | whoever wants something of one that runs | `can`, `tell` |
//! | whoever has to know what one runs with | `started` |
//! | an adapter, in a domain above | implements `Harness`, and has a line in `tables::ADAPTERS` |
//! | whoever has a text for one in a terminal | `composer`: nobody else types there for somebody |

mod adapter;
pub mod composer;
mod manifest;
#[cfg(test)]
pub(crate) mod proofs;
#[cfg(test)]
pub(crate) mod scripted;
mod start;
mod started;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    id::AgentId,
    view::{SettingsView, StartView, StatusView, ToolsView},
};

pub use adapter::{Can, Cans, Conversation, Do, Facts, Flag, Found, Harness, Means, Own, Ready, Types, Way, Which};
pub use start::{Begun, Chosen, Looks, Program, Saw, Sought, Talk, Wish, agreed, looks, restarts, start, warns};
pub use started::{Started, can, started, tell};

use crate::{
    activity,
    engine::{Cx, Now, command::stubs},
    launch,
    model::{self, Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Harnesses {
        /// What each agent runs with, and what it is about to run with.
        started: Kept<AgentId, started::Row> = "started",
        /// The texts that wait for each, in the order in which they came.
        held: Kept<composer::HeldId, composer::Held> = "held_texts",
        /// What is so of the line in which its user writes.
        lines: Kept<AgentId, composer::Line> = "agent_lines",
        hands: Live<AgentId, composer::Hand>,
        rests: Live<(AgentId, Option<composer::HeldId>), composer::Rest>,
    }
}
#[derive(Debug)]
pub enum News {
    /// What became of a text that `composer::give` took.
    Composed { held: composer::HeldId, how: composer::How },
}
impl Domain for Harnesses {
    /// (Of a program from before the machine was started anew it is certain only now.)
    fn start(cx: &mut Cx<'_>) {
        let begins = cx.model.harness.started.iter().filter_map(|(_, row)| Some(row.begins.as_ref()?.child));
        let gone: Vec<_> = begins.filter(|child| launch::may_run(cx.model, *child) == launch::MayRun::No).collect();
        started::sweeps(cx, &gone);
        composer::start(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        composer::next(model, now)
    }
    fn due(cx: &mut Cx<'_>) {
        composer::due(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        match news {
            model::News::Activity(activity::News::Saw { agent, seen }) => {
                if let Some(it) = &seen.conversation {
                    started::is_in(cx, *agent, &it.conversation);
                }
            }
            model::News::Launches(launch::News::Runs { child, .. }) => started::runs(cx, *child),
            model::News::Launches(launch::News::Gone(gone)) => started::sweeps(cx, &[*gone]),
            model::News::Activity(activity::News::Gone(_)) => started::sweeps(cx, &[]),
            _ => {}
        }
        composer::hear(cx, news);
    }
    fn check(model: &Model) {
        started::check(model);
        composer::check(model);
    }
}

pub fn in_start(_: &See<'_>) -> Option<StartView> {
    None
}
pub fn tools(_: &See<'_>) -> Option<ToolsView> {
    None
}

/// Its accounts and extensions.
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}
/// Why the login shell gave no environment.
pub fn in_status(_: &See<'_>, _: &mut StatusView) {}

stubs! {
    agents: AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject
        AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentReloadLater AgentDismissBanner;
    desk: SetupOpen SetupRefreshShellEnv FolderSet;
}

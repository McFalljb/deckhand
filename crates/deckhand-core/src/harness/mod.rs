//! What every coding agent has in common: the adapter trait, detection, install, launch flags, accounts and fallbacks.
//!
//! | Who | Calls |
//! |---|---|
//! | whoever wants an agent: a command, a job, Atlas | `looks`, then `start` in its step (`start.rs`). A command: `warns` in its `Handle::warns`, and `agreed` in its `run` |
//! | whoever starts one with a profile | `pick` first: model, tools and bounds for its `Wish` (`pick.rs`) |
//! | whoever starts one again | the same with `restarts`, and once that program is gone `looks` and `start` |
//! | whoever wants something of one that runs | `can`, `tell` |
//! | whoever has to know what one runs with | `started` |
//! | an adapter, in a domain above | implements `Harness`, and has a line in `tables::ADAPTERS` |

mod adapter;
mod manifest;
mod pick;
#[cfg(test)]
mod proofs;
#[cfg(test)]
pub(crate) mod scripted;
mod start;
mod started;

use deckhand_protocol::{
    command::{
        agents::{AgentReloadLater, OfferKind},
        desk::Done,
    },
    id::AgentId,
    text::HarnessId,
    view::{SettingsView, StartView, StatusView, ToolsView},
};

pub use adapter::{Can, Cans, Conversation, Do, Facts, Flag, Found, Harness, Means, Own, Ready, Way, Which};
pub use pick::{Has, Models, Picked, Profile, Tools, Wants, on as with_its_profile, pick};
pub use start::{Begun, Chosen, Looks, Program, Saw, Sought, Talk, Wish, agreed, looks, restarts, start, warns};
pub use started::{Started, begins, can, has_run, started, tell, writers, writes};

use crate::{
    activity,
    engine::{Cx, Handle, Outcome, command::stubs},
    launch,
    model::{self, Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Harnesses {
        /// What each agent runs with, and what it is about to run with.
        started: Kept<AgentId, started::Row> = "started",
    }
}
#[derive(Debug)]
pub enum News {
    /// The user doesn't want this just now: `AgentReloadLater`.
    PutOff { harness: HarnessId, offer: OfferKind },
}
impl Domain for Harnesses {
    /// (Of a program from before the machine was started anew it is certain only now.)
    fn start(cx: &mut Cx<'_>) {
        let begins = cx.model.harness.started.iter().filter_map(|(_, row)| Some(row.begins.as_ref()?.child));
        let gone: Vec<_> = begins.filter(|child| launch::may_run(cx.model, *child) == launch::MayRun::No).collect();
        started::sweeps(cx, &gone);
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
    }
    fn check(model: &Model) {
        started::check(model);
    }
}

/// Whether an agent needs what is offered of its harness, and whether only a new start helps it (`AgentNeed.restart`). **A stand-in:**
/// whoever sees that files or versions change says it.
pub fn needs(model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
    #[cfg(test)]
    return model.probe.row(&format!("needs {offer:?} {agent}")).map(|how| how == "restart");
    #[cfg(not(test))]
    {
        let _ = (model, agent, offer);
        None
    }
}
/// (The offer itself is still to come, with `needs`.)
impl Handle for AgentReloadLater {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.tell(News::PutOff { harness: self.harness, offer: self.offer });
        Ok(Done {}.into())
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
        AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentDismissBanner;
    desk: SetupOpen SetupRefreshShellEnv FolderSet;
}

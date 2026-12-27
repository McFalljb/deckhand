//! What every coding agent has in common: the adapter trait, detection, install, launch flags, accounts and fallbacks.
//!
//! | Who | Calls |
//! |---|---|
//! | whoever wants an agent: a command, a job, Atlas | `looks`, then `start` in its step (`start.rs`). A command: `warns` in its `Handle::warns`, and `agreed` in its `run` |
//! | whoever starts one with a profile | `pick` first: model, tools and bounds for its `Wish` (`pick.rs`) |
//! | whoever starts one again | the same with `restarts`, and once that program is gone `looks` and `start` |
//! | whoever wants something of one that runs | `can`, `tell` |
//! | whoever has to know what one runs with | `started` |
//! | whoever has to know whether a harness is there, and which release | `installed`; and `looks_anew` once somebody has installed one |
//! | sessions | `InstallTabs` opens or dismisses the terminal; `installer` names it, `installer_closed` releases it |
//! | whoever uses a setup folder | `folder(model, kind)` gives its chosen location or its default |
//! | whoever's start came to nothing | `looks_again`, in its `given_up`: its program may be somewhere else by now |
//! | an adapter, in a domain above | implements `Harness`, and is in the `AllAbove` that the core is given |
//! | whoever has a text for one in a terminal | `give`, then `until_taken` or `News::Composed`. `may_give` says whether it could go at once, and `words_for` why not. Nobody else types there for somebody |
//! | whoever shows them, or acts for the user | `in_tab`, `send_first`, `drop_all`; `take_back` for whoever gave one |

mod adapter;
mod composer;
mod find;
mod folders;
mod install;
mod login;
mod manifest;
mod node;
mod pick;
#[cfg(test)]
mod proofs;
#[cfg(any(test, feature = "testing"))]
pub mod scripted;
mod setup;
mod start;
mod started;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{
        agents::{AgentReloadLater, OfferKind},
        desk::Done,
    },
    id::AgentId,
    text::HarnessId,
    view::{SettingsView, StartView, StatusView, ToolsView, ViewName, Views},
};

pub use adapter::{AllAbove, Can, Cans, Conversation, Do, Facts, Flag, Found, Harness, Means, Own, Ready, Types, Way, Which};
pub use composer::{Give, HeldId, How, What, drop_all, give, in_tab, line_is_free, may as may_give, send_first, take_back, until_taken, words as words_for};
pub use find::{Installed, again as looks_again, anew as looks_anew, installed};
pub use folders::folder;
pub use install::{InstallTabs, installer, installer_closed};
pub use manifest::Installs;
pub use node::{Folder, Keeps};
pub use pick::{Has, Models, Picked, Profile, Tools, Wants, on as with_its_profile, pick};
pub use start::{Begun, Chosen, Looks, Program, Saw, Sought, Talk, Wish, agreed, looks, restarts, start, warns};
pub use started::{Started, begins, can, has_run, started, tell, writers, writes};

use crate::{
    activity,
    engine::{
        Cx, Handle, Now, Outcome,
        command::{commands, stubs},
    },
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
        /// Something of its first text was sent, or tried. With a moment: when the next step is due. It is so on this link only.
        hands: Live<AgentId, Option<Moment>>,
        /// Nothing is typed by itself before that: over a new link comes first what its program has printed meanwhile.
        quiet: Live<(), Moment>,
        /// The user has pressed Enter there: up to where the holder has it (`terminal::News::Typed`), and when that was.
        enters: Live<AgentId, (u64, Moment)>,
        /// How it stands with the login shell, and which environment programs get.
        login: Live<(), login::Login>,
        /// What was found of each harness's program.
        found: Live<HarnessId, find::Known>,
        /// The installer and its output, including while the core is away.
        installer: Kept<(), install::Run> = "installer",
        folders: Kept<(), folders::Choices> = "folder_choices",
        sheet: Live<(), ()>,
    }
}
#[derive(Debug)]
pub enum News {
    /// What became of a text that `give` took.
    Composed { held: HeldId, how: How },
    /// The user doesn't want this just now: `AgentReloadLater`.
    PutOff { harness: HarnessId, offer: OfferKind },
}
impl Domain for Harnesses {
    commands! {
        AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove
        AgentRuleReject AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentReloadLater
        AgentDismissBanner SetupOpen SetupRefreshShellEnv FolderSet
    }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Start => into.start = in_start(see),
            ViewName::Tools => into.tools = tools(see),
            ViewName::Settings => into.settings.iter_mut().for_each(|view| in_settings(see, view)),
            ViewName::Status => into.status.iter_mut().for_each(|view| in_status(see, view)),
            _ => {}
        }
    }
    /// (Of a program from before the machine was started anew it is certain only now.)
    fn start(cx: &mut Cx<'_>) {
        let begins = cx.model[Harnesses].started.iter().filter_map(|(_, row)| Some(row.begins.as_ref()?.child));
        let gone: Vec<_> = begins.filter(|child| launch::may_run(cx.model, *child) == launch::MayRun::No).collect();
        // (a loss is told with the name of its harness)
        composer::start(cx);
        started::sweeps(cx, &gone);
        setup::start(cx);
        install::start(cx);
        login::start(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        [composer::next(model, now), find::next(model)].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        composer::due(cx);
        find::due(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        composer::hear(cx, news);
        if let Some(news) = news.of() {
            install::hear(cx, news);
        }
        match news.of() {
            Some(activity::News::Saw { agent, seen }) => {
                if let Some(it) = &seen.conversation {
                    started::is_in(cx, *agent, &it.conversation);
                }
            }
            Some(activity::News::Gone(_)) => started::sweeps(cx, &[]),
            _ => {}
        }
        match news.of() {
            Some(launch::News::Runs { child, .. }) => started::runs(cx, *child),
            Some(launch::News::Gone(gone)) => started::sweeps(cx, &[*gone]),
            _ => {}
        }
    }
    fn check(model: &Model) {
        started::check(model);
        composer::check(model);
        login::check(model);
        find::check(model);
        install::check(model);
    }
}

/// Whether an agent needs what is offered of its harness, and whether only a new start helps it (`AgentNeed.restart`):
/// its adapter says it.
pub fn needs(model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
    adapter::of(model, &started(model, agent)?.harness).ok()?.needs(model, agent, offer)
}
/// (The offer itself is still to come, with `needs`.)
impl Handle<Harnesses> for AgentReloadLater {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.tell(News::PutOff { harness: self.harness, offer: self.offer });
        Ok(Done {}.into())
    }
}

/// Which harnesses are there. (Accounts and what a project chose come with H3.)
pub fn in_start(see: &See<'_>) -> Option<StartView> {
    let everywhere: Vec<_> = adapter::all(see.model)
        .iter()
        .map(|it| {
            let mut row = find::row(see.model, it.facts());
            if see.only_here(()).is_some() {
                row.install = find::offer(see.model, &row.harness).map(|offer| offer.shown(see, &row.harness));
            }
            row
        })
        .collect();
    (!everywhere.is_empty()).then_some(StartView { everywhere, projects: vec![], machines: None, last: None, installer: installer(see.model).and_then(|it| see.only_here(it)) })
}
pub fn tools(_: &See<'_>) -> Option<ToolsView> {
    None
}

/// The first setup and where the user's things are.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    setup::show(see, view);
}
/// Why the login shell gave no environment.
pub fn in_status(see: &See<'_>, status: &mut StatusView) {
    status.shell_env_problem = login::why(see.model);
}

stubs! {
    Harnesses;
    agents: AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove AgentRuleReject
        AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentDismissBanner;
}

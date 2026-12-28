//! What every coding agent has in common: the adapter trait, detection, install, launch flags, accounts and fallbacks.
//!
//! | Who | Calls |
//! |---|---|
//! | whoever wants an agent: a command, a job, Atlas | `looks`, `effective_launch`, then `start_prepared` in the final step (`start.rs`). A command: `warns` in its `Handle::warns`, and `agreed` in its `run` |
//! | whoever starts one with a profile | `pick` first: model, tools and bounds for its `Wish` (`pick.rs`) |
//! | whoever starts one again | `restarts_prepared` first, and once that program is gone, prepare afresh |
//! | whoever wants something of one that runs | `can`, `tell` |
//! | whoever has a command that starts one | `asks_for` in its `Handle::asks`: a yes is for the account whose folder it was. `is_another_account` in its `about`. If it starts it only later: `account_for`, and `another_account` if that is another one by then |
//! | whoever has to know what one runs with | `started` |
//! | whoever has to know whether a harness is there, and which release | `installed`; and `looks_anew` once somebody has installed one |
//! | sessions | `InstallTabs` opens or dismisses the terminal; `installer` names it, `installer_closed` releases it |
//! | whoever uses a setup folder | `folder(model, kind)` gives its chosen location or its default |
//! | whoever's start came to nothing | `looks_again`, in its `given_up`: what is known of its program and its accounts may not be so any more |
//! | an adapter, in a domain above | implements `Harness`, and is in the `AllAbove` that the core is given |
//! | whoever has a text for one in a terminal | `give`, then `until_taken` or `News::Composed`. `may_give` says whether it could go at once, and `words_for` why not. Nobody else types there for somebody |
//! | whoever shows them, or acts for the user | `in_tab`, `send_first`, `drop_all`; `take_back` for whoever gave one |

mod accounts;
mod adapter;
mod capabilities;
mod choices;
mod composer;
mod find;
mod flags;
mod folders;
mod install;
mod login;
mod manifest;
mod node;
mod pick;
#[cfg(test)]
mod proofs;
mod rules;
#[cfg(any(test, feature = "testing"))]
pub mod scripted;
mod setup;
mod start;
mod started;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    command::{
        agents::{AgentExtension, AgentReloadLater, OfferKind},
        desk::Done,
    },
    id::{AgentId, ChangeId, ConversationId, ProjectId, RuleId},
    number::Count,
    text::HarnessId,
    version::Release,
    view::{SettingsView, StartView, StatusView, ToolsView, ViewName, Views},
};

pub use accounts::{ANTIGRAVITY as ANTIGRAVITYS_ACCOUNTS, Accounts, CLAUDE as CLAUDES_ACCOUNTS, CODEX as CODEXS_ACCOUNTS, From, SharedAccount, shared_account};
pub use adapter::{AllAbove, Can, Cans, Capabilities, Conversation, Do, Facts, Found, Harness, LibraryCap, Lists, Opening, Own, Preparation, Prepared, Ready, Retained, Types, Way, Which, of};
pub use choices::{Applied, Choice, account_for, asks_for, brings_choice, default_harness, is_another_account, stored_choices};
pub use composer::{Give, HeldId, How, What, drop_all, give, held_count, held_revision, in_tab, line_is_free, may as may_give, send_first, take_back, until_taken, words as words_for};
pub use find::{Installed, installed};
pub use flags::{ANTIGRAVITY as ANTIGRAVITYS_FLAGS, CLAUDE as CLAUDES_FLAGS, CODEX as CODEXS_FLAGS, COPILOT as COPILOTS_FLAGS, Flag, Flags, Means, PI as PIS_FLAGS, Value};
pub use folders::{brings_folders, folder, setup_seen};
pub use install::{InstallTabs, installer, installer_closed};
pub use manifest::Installs;
pub use node::{Folder, Keeps};
pub use pick::{Has, Models, Picked, Profile, Tools, Wants, on as with_its_profile, pick};
pub use rules::{deactivate_all_plugins, deactivate_plugin, effective_install, effective_min_version, effective_update, eval_status};
pub use start::{
    AtlasLaunch, Begun, Chosen, EffectiveLaunch, LaunchInputs, Looks, McpFacts, Program, Saw, Sought, Talk, Wish, agreed, another_account, effective_launch, hold_resume, looks, may_resume, restarts,
    restarts_prepared, resume_holds, start, start_prepared, warns, warns_of,
};
pub use started::{Started, begins, can, first_pending, has_run, last_delivery, next_delivery, set_first_pending, started, tell, tell_first, writers, writes};

use crate::{
    activity,
    engine::{Cx, Handle, Now, Outcome, command::commands},
    launch, ledger,
    model::{self, Domain, Model, place::Place, rows::state},
    views::See,
    workspace,
};

state! {
    pub struct Harnesses {
        /// A potential external writer. None means its conversation is unknown.
        resume_holds: Kept<Option<ConversationId>, ()> = "resume_holds",
        /// Last GivePrompt number issued to each agent, across all producers.
        deliveries: Kept<AgentId, Count> = "pi_deliveries",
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
        /// What the user chose for a harness: in a project, and everywhere under `None`.
        choices: Kept<(Option<ProjectId>, HarnessId), choices::Choice> = "harness_choices",
        /// What each change of those took the place of.
        replaced: Kept<ChangeId, choices::Replaced> = "harness_choices_replaced",
        /// What they said of the folder of an account.
        accounts: Kept<(HarnessId, Place), accounts::Listed> = "harness_accounts",
        /// While a shared profile is being removed, no project can choose it. A late worker keeps its fence.
        removing: Live<(HarnessId, Place), (crate::engine::UnitNo, Option<Moment>)>,
        /// What they started last: in a project, and anywhere under `None`.
        last: Kept<(Option<ProjectId>, HarnessId), accounts::Used> = "harness_last",
        /// The accounts' folders as a worker saw them.
        seen: Live<HarnessId, accounts::Known>,
        /// Of a harness whose accounts are in a file: the last list that could be read, from a core's first moment on.
        lists: Live<HarnessId, accounts::List>,
        /// The installer and its output, including while the core is away.
        installer: Kept<(), install::Run> = "installer",
        folders: Kept<(), folders::Choices> = "folder_choices",
        /// User and plugin rules for harnesses: version floors, install/update overrides, status rules.
        rules: Kept<RuleId, rules::Rule> = "agent_rules",
        /// Agents that still have an undelivered initial prompt waiting in `sessions.first`.
        first_pending: Live<AgentId, ()>,
        sheet: Live<(), ()>,
    }
}
#[derive(Debug)]
pub enum News {
    /// The holder was asked to start this program, with this unit's settings.
    Starting { agent: AgentId, child: ChildKey, version: Option<Release> },
    /// The folders of this harness were looked at, or its list changed.
    Accounts(HarnessId),
    /// What became of a text that `give` took.
    Composed { held: HeldId, how: How },
    /// The user doesn't want this just now: `AgentReloadLater`.
    PutOff { harness: HarnessId, offer: OfferKind },
}
impl Domain for Harnesses {
    commands! {
        AgentInstall AgentConfigure AgentConfigureReset AgentExtension AgentCapabilities AgentRuleList AgentRuleSet AgentRuleApprove
        AgentRuleReject AgentRuleRemove AgentAccountAdd AgentAccountRemove AgentAccountRename AgentAccountSetDefault AgentReloadLater
        SetupOpen SetupRefreshShellEnv FolderSet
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
        accounts::start(cx);
        let forgotten: Vec<_> = cx.model[Harnesses].deliveries.iter().filter_map(|(agent, _)| (!activity::is_there(cx.model, *agent)).then_some(*agent)).collect();
        for agent in forgotten {
            cx.model[Harnesses].deliveries.remove(&agent);
        }
        started::sweeps(cx, &gone);
        setup::start(cx);
        install::start(cx);
        login::start(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        [composer::next(model, now), find::next(model), model[Harnesses].removing.iter().filter_map(|(_, (_, at))| *at).min()].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        composer::due(cx);
        find::due(cx);
        accounts::reconcile(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        composer::hear(cx, news);
        if news.of::<ledger::News>().is_some() {
            choices::sweeps(cx);
        }
        if let Some(workspace::News::Gone(project)) = news.of() {
            choices::forgets(cx, *project);
        }
        if let Some(news) = news.of() {
            install::hear(cx, news);
        }
        if let Some(crate::terminal::News::Printed(child) | crate::terminal::News::Status(child)) = news.of() {
            rules::on_terminal_output(cx, *child);
        }
        match news.of() {
            Some(activity::News::Saw { agent, seen }) => {
                if let Some(it) = &seen.conversation {
                    started::is_in(cx, *agent, &it.conversation);
                }
            }
            Some(activity::News::Gone(agent)) => {
                cx.model[Harnesses].deliveries.remove(agent);
                started::sweeps(cx, &[]);
            }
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
        choices::check(model);
        accounts::check(model);
        install::check(model);
        rules::check(model);
    }
}

/// The harnesses' own homes, whether their programs are installed here or not.
pub fn homes(model: &Model) -> impl Iterator<Item = (&'static str, crate::model::place::Place)> + '_ {
    adapter::all(model).iter().filter_map(|it| Some((it.facts().harness, effective_home(model, it.facts(), true).ok()?)))
}

/// Resolve what the child will see. A nonempty override never means the ordinary folder, even if invalid.
fn effective_home(model: &Model, facts: &Facts, inherits: bool) -> Result<Place, deckhand_protocol::error::Refusal> {
    use deckhand_protocol::error::{ErrorCode, Refusal};
    let home = model.engine.home().ok_or_else(|| launch::not_now("Deckhand doesn't know your home folder."))?;
    if let Some(var) = facts.home_var.filter(|_| inherits)
        && let Some(raw) = launch::users_have(model, var).filter(|raw| !raw.is_empty())
    {
        let at = match raw {
            "~" => Some(home.clone()),
            _ if raw.starts_with("~/") => home.inside(&raw[2..]),
            _ => Place::new(raw).ok(),
        };
        return at.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, format!("Set {var} to an absolute folder or one below ~/ before starting {}.", facts.name)));
    }
    home.inside(facts.home).ok_or_else(|| launch::not_now("The path to the agent's home folder is too long."))
}

/// Current account roots, with their names. A removed account never becomes the default here.
pub fn accounts(model: &Model, id: &HarnessId) -> Result<Vec<activity::Account>, deckhand_protocol::error::Refusal> {
    Ok(accounts_with_default(model, id)?.map(|(account, _)| account).collect())
}
fn accounts_with_default(model: &Model, id: &HarnessId) -> Result<impl Iterator<Item = (activity::Account, bool)> + use<>, deckhand_protocol::error::Refusal> {
    let all = accounts::all(model, adapter::of(model, id)?)?;
    Ok(all.into_iter().filter(|it| !it.is_gone).map(|it| (activity::Account { folder: it.folder, name: deckhand_protocol::text::Line::cleaned(it.name.as_str()) }, it.is_own)))
}

/// Every root in the same order for history, usage and the memory index. A name never substitutes for an account folder.
pub fn account_homes(model: &Model) -> Vec<(HarnessId, Option<activity::Account>, Place)> {
    account_roots(model).into_iter().filter_map(|(id, account, home, _)| Some((id, account, home?))).collect()
}

/// The last field marks the harness's own account, even when it has a label or its home was overridden.
/// Never infer this from the first *remaining* account after removing unavailable ones.
/// An invalid override leaves no home, but discovery of shared skills is still possible.
pub fn account_roots(model: &Model) -> Vec<(HarnessId, Option<activity::Account>, Option<Place>, bool)> {
    let mut roots = Vec::new();
    for &adapter in adapter::all(model) {
        let id = adapter::id(adapter);
        if adapter.facts().accounts.is_some() {
            if let Ok(accounts) = accounts_with_default(model, &id) {
                for (account, is_default) in accounts {
                    roots.push((id.clone(), Some(account.clone()), Some(account.folder), is_default));
                }
            }
        } else {
            roots.push((id, None, effective_home(model, adapter.facts(), true).ok(), true));
        }
    }
    roots
}

/// An offline description cannot carry a prior grant or a profile. Interpret the words with the
/// same adapter as a resume; if the list is malformed, none of its words may be replayed.
pub fn for_history(model: &Model, id: &HarnessId, chosen: &Chosen) -> Option<Chosen> {
    let facts = of(model, id).ok()?.facts();
    let mut said = flags::said(facts, chosen.model.as_ref(), chosen.thinking.as_ref(), &chosen.flags).ok()?;
    said.others.retain(|it| !it.weakens());
    Some(Chosen { flags: flags::words(&said.others), model: said.model, thinking: said.thinking, ..Chosen::default() })
}

/// A new tab of a known conversation keeps the explicit model and harmless flags, never its old permissions.
pub fn remembered(model: &Model, its: &Started) -> Option<Chosen> {
    let adapter = of(model, &its.harness).ok().filter(|it| it.fresh_permissions())?;
    let mut flags = flags::read(adapter.facts(), &its.chosen.flags).ok()?;
    flags.retain(|it| !it.weakens());
    let flags = flags::words(&flags);
    Some(Chosen { flags, model: its.chosen.model.clone(), thinking: its.chosen.thinking.clone(), ..Chosen::default() })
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
impl Handle<Harnesses> for AgentExtension {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        adapter::of(cx.model, &self.harness)?.set_extension(cx, &self.extension, self.on)?;
        Ok(Done {}.into())
    }
}

/// **Everything is looked for once more:** each harness's program, and its accounts.
pub fn looks_anew(cx: &mut Cx<'_>) {
    find::anew(cx);
    accounts::anew(cx);
}
/// **A start came to nothing.** Then its program may be somewhere else by now, or its account another one.
pub fn looks_again(cx: &mut Cx<'_>, harness: &HarnessId) {
    find::again(cx, harness);
    accounts::again(cx, harness);
}
/// Which harnesses are there, what one would be started with, and what can be installed.
pub fn in_start(see: &See<'_>) -> Option<StartView> {
    choices::in_start(see)
}
pub fn tools(_: &See<'_>) -> Option<ToolsView> {
    None
}

/// Its accounts, what was chosen for it, the first setup, and where the user's things are.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    choices::in_settings(see, view);
    setup::show(see, view);
}
/// Why the login shell gave no environment.
pub fn in_status(see: &See<'_>, status: &mut StatusView) {
    status.shell_env_problem = login::why(see.model);
}

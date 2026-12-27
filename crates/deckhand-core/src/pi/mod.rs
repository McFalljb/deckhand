//! Pi's adapter, bundled integration, model catalog, prompt runtime, rename, and handoff identity.
//!
//! Front door:
//! - [`PI`] / [`PiAdapter`]: the [`harness::Harness`] adapter registered in `ADAPTERS`.
//! - [`Pi`]: domain state (`pi_extensions`, `pi_started`, `pi_deliveries` kept across restarts;
//!   loaded integration, prompt pipeline, and model catalog live).
//! - [`extension`]: manifest loading, content-hash stamping, `core/current` link resolution,
//!   minimum-version gate (`>= 1.4.0`), optional extension toggle, and reload-vs-restart needs.
//! - [`models`]: thinking-level splitting (preserving colon tags like `ollama/llama3:8b`),
//!   JSON5 `settings.json` reading, `pi --list-models` parsing, and priority merge.
//! - [`prompts`]: bridge readiness (`Fact::Now` required), serialized prompt delivery,
//!   single-outcome settlement (`Ran` / `Refused` / `NeverBegan`), slash-command parking, and
//!   `Interrupt` / `Reload` bridge calls.
//! - [`report`]: transcript discovery (`Harness::find`), live conversation rename (`SetTitle`),
//!   and deterministic UUIDv8 handoff copy identity.

mod extension;
mod models;
mod prompts;
#[cfg(test)]
mod proofs;
mod report;

use std::collections::BTreeMap;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    caller::AgentRole,
    command::agents::OfferKind,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    number::{Count, Positive},
    text::Line,
    view::ExtensionRow,
    which::OrAll,
};

use crate::{
    activity,
    engine::{Cx, Now, On, io::Outside},
    harness::{self, Can, Cans, Do, Facts, Folder, Found, Harness, Has, Installs, Keeps, Models, Own, Ready, Talk, Way, Which},
    model::{self, Domain, Model, rows::state},
    policy::StartedBy,
};

pub use extension::{
    ATLAS_SKILL, EXTENSIONS_MAX, Integration, LoadList, LoadedExtension, Origin, PI_MIN_VERSION, Started, adopt_needs, core_key_build, is_plain_name, is_version_too_old, load_integration, load_list,
    record_start, resolve_link, set_integration, watch_folders,
};
pub use models::{
    Catalog, MODEL_ID_MAX, MODELS_PARSE_MAX, MODELS_WIRE_MAX, ModelEntry, SettingsModels, THINKING_LEVELS, is_valid_model_id, is_valid_thinking, join_model, merge_models, parse_list_models,
    parse_settings_models, read_settings_models, split_model,
};
pub use prompts::{BOOT_WAIT, PromptOutcome, PromptState, START_WAIT, park_prompt, prompt_state};
pub use report::{PI_NAME_MAX, handoff_copy_id, handoff_copy_uuid, is_rename_offered, validate_rename};

state! {
    pub struct Pi {
        /// Saved on/off choices for optional Deckhand Pi extensions (`agent.extension`).
        extensions: Kept<Line, bool> = "pi_extensions",
        /// What each running Pi agent started with, so reload/restart offers survive core restarts.
        started: Kept<AgentId, extension::Started> = "pi_started",
        /// Monotonic per-agent prompt delivery counter (persisted across restarts).
        deliveries: Kept<AgentId, Count> = "pi_deliveries",
        /// Currently loaded bundled Pi integration metadata (folder, manifest, content stamp).
        integration: Live<(), extension::Integration>,
        /// Per-agent bridge prompt delivery pipeline.
        prompts: Live<AgentId, prompts::AgentPrompts>,
        /// Cached local and CLI model lists.
        models: Live<(), models::Catalog>,
    }
}

#[derive(Debug)]
pub enum News {
    /// A Pi prompt settled in its single terminal way: `Ran`, `Refused`, or `NeverBegan`.
    PromptSettled { agent: AgentId, delivery: Positive, outcome: PromptOutcome },
    /// An optional Deckhand Pi extension was toggled by the user.
    ExtensionChanged { extension: Line, on: bool },
}

impl Domain for Pi {
    fn start(cx: &mut Cx<'_>) {
        let stale_started: Vec<AgentId> = cx.model[Pi].started.iter().map(|(a, _)| *a).filter(|a| !activity::is_there(cx.model, *a)).collect();
        for agent in stale_started {
            cx.model[Pi].started.remove(&agent);
        }
        let stale_deliveries: Vec<AgentId> = cx.model[Pi].deliveries.iter().map(|(a, _)| *a).filter(|a| !activity::is_there(cx.model, *a)).collect();
        for agent in stale_deliveries {
            cx.model[Pi].deliveries.remove(&agent);
        }
    }

    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        let Some(it) = news.of::<activity::News>() else {
            return;
        };
        match it {
            activity::News::Saw { agent, seen } => {
                ensure_started_recorded(cx, *agent);
                prompts::on_saw(cx, *agent, seen);
            }
            activity::News::Changed { agent, to, .. } => {
                ensure_started_recorded(cx, *agent);
                prompts::on_activity_changed(cx, *agent, to);
            }
            activity::News::Apart(agent) => {
                prompts::on_apart(cx, *agent);
            }
            activity::News::Gone(agent) => {
                prompts::on_gone(cx, *agent);
                extension::on_gone(cx, *agent);
            }
            activity::News::Untold(_) | activity::News::Shown(..) | activity::News::TakenBack(_) | activity::News::Rang { .. } => {}
        }
    }

    fn next(model: &Model, now: Now) -> Option<Moment> {
        prompts::next(model, now)
    }

    fn due(cx: &mut Cx<'_>) {
        prompts::due(cx);
    }

    fn check(model: &Model) {
        extension::check(model);
        prompts::check(model);
        models::check(model);
    }
}

fn ensure_started_recorded(cx: &mut Cx<'_>, agent: AgentId) {
    if cx.model[Pi].started.get(&agent).is_some() {
        return;
    }
    let Some(started) = harness::started(cx.model, agent) else {
        return;
    };
    if started.harness.as_str() == "pi" {
        extension::record_start(cx, agent, started.program.version);
    }
}

// ---- Harness adapter

pub struct PiAdapter;

/// The Pi harness adapter, registered in `tables::ADAPTERS`.
pub static PI: PiAdapter = PiAdapter;

const PI_INSTALLS: Installs = Installs {
    folders: &[
        Folder { var: Some("PI_CODING_AGENT_DIR"), at: &[], inside: "bin", keeps: Keeps::Programs },
        Folder { var: None, at: &[".local/bin", ".npm-global/bin"], inside: "", keeps: Keeps::Programs },
    ],
    npm: Some("@earendil-works/pi-coding-agent"),
    called: &["pi", "pi-coding-agent", "earendil-works-pi-coding-agent"],
    versions: None,
};

const PI_CANS: Cans = Cans {
    goes_on: Can::Yes,
    copies: Can::Yes,
    first_prompt: Can::NotYet("Pi takes its first prompt once its integration has connected."),
    model: Can::Yes,
    thinking: Can::Yes,
    prompt: Can::Yes,
    interrupt: Can::Yes,
    reload: Can::Yes,
    rename: Can::Yes,
    switch: Can::No("Pi can't change its model while it runs."),
};

const PI_WAYS: &[Way] = &[Way { terminal: true, from: PI_MIN_VERSION, reporter: Reporter::Link, can: PI_CANS }, Way { terminal: false, from: PI_MIN_VERSION, reporter: Reporter::Link, can: PI_CANS }];

const PI_FACTS: Facts = Facts { harness: "pi", name: "Pi", program: "pi", installs: &PI_INSTALLS, home: ".pi/agent", ways: PI_WAYS, flags: &harness::PIS_FLAGS, accounts: None, types: None };

const PI_WORDS: &[(&str, &[&str])] =
    &[("read", &["read", "ls"]), ("search", &["grep", "find"]), ("edit", &["edit", "write"]), ("execute", &["bash"]), ("web", &["web_search", "source_check", "fetch_content", "get_search_content"])];

const READ_ONLY_TOOLS: &[&str] = &["read", "grep", "find", "ls"];
const NO_SHELL_TOOLS: &[&str] = &["read", "grep", "find", "ls", "edit", "write"];

impl Harness for PiAdapter {
    fn facts(&self) -> &'static Facts {
        &PI_FACTS
    }

    fn has(&self) -> Has<'static> {
        Has { words: PI_WORDS, tools: None, models: Models::Any }
    }

    fn plan(&self, ready: &Ready<'_>) -> Result<Own, Refusal> {
        let mut args: Vec<String> = Vec::new();

        // 1. Bundled Deckhand integration (`-e <dir>/extensions/<name>` in manifest order).
        //    Pi < 1.4.0 receives no `-e` args.
        if let Some(integ) = ready.model[Pi].integration.get(&()) {
            let choices = extension::choices_map(ready.model);
            let loaded = extension::load_list(integ, &choices, ready.program.version);
            args.extend(loaded.args);
        }

        // 2. Conversation selection (`--session-id`, and `--fork` for copies).
        let conversation = match &ready.wish.talk {
            Talk::New => {
                let conv = ConversationId::named(ready.fresh).expect("a fresh UUID is a valid conversation id");
                args.extend(["--session-id".into(), conv.local.as_str().into()]);
                Some(conv)
            }
            Talk::GoesOn { conversation, .. } => {
                args.extend(["--session-id".into(), conversation.local.as_str().into()]);
                Some(conversation.clone())
            }
            Talk::CopyOf(source) => {
                let conv = ConversationId::named(ready.fresh).expect("a fresh UUID is a valid conversation id");
                args.extend(["--fork".into(), source.local.as_str().into(), "--session-id".into(), conv.local.as_str().into()]);
                Some(conv)
            }
        };

        // 3. Model and thinking level. Preserve colon tags (e.g. `ollama/llama3:8b`).
        //    When resuming (`GoesOn`), let Pi keep whatever model it switched to unless explicitly overridden.
        let is_goes_on = matches!(ready.wish.talk, Talk::GoesOn { .. });
        let model_choice = ready.applied.model.as_ref().filter(|(_, from)| !is_goes_on || *from != harness::From::Before);
        let thinking_choice = ready.applied.thinking.as_ref().filter(|(_, from)| !is_goes_on || *from != harness::From::Before);

        let mut extracted_thinking: Option<String> = None;
        if let Some((m, _)) = model_choice {
            let (base, suffix) = models::split_model(m.as_str());
            if !base.is_empty() {
                args.extend(["--model".into(), base]);
            }
            extracted_thinking = suffix;
        }
        if let Some((t, _)) = thinking_choice {
            args.extend(["--thinking".into(), t.as_str().to_ascii_lowercase()]);
        } else if let Some(t) = extracted_thinking {
            args.extend(["--thinking".into(), t]);
        }

        // 4. Confinement, shell restriction, and profile tool narrowing.
        let (confinement, shell) = apply_confinement(&mut args, ready);

        // 5. Validated user flags.
        args.extend(ready.wish.chosen.flags.iter().cloned());

        // 6. Atlas desk skill (if bundled integration provides it).
        if matches!(ready.wish.by, StartedBy::User { role: AgentRole::Atlas, .. })
            && let Some(integ) = ready.model[Pi].integration.get(&())
            && integ.has_atlas_skill
            && let Some(skill_dir) = integ.given.inside(&format!("skills/{ATLAS_SKILL}"))
        {
            args.extend(["--skill".into(), String::from(skill_dir)]);
        }

        Ok(Own { args, sets: BTreeMap::new(), conversation, confinement, shell })
    }

    fn find(&self, outside: &mut dyn Outside, home: &crate::model::place::Place, which: Which<'_>) -> Found {
        report::find_conversations(outside, home, which)
    }

    fn act(&self, cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
        match what {
            Do::Prompt(text) => prompts::act_prompt(cx, agent, text),
            Do::Interrupt => prompts::act_interrupt(cx, agent),
            Do::Reload => prompts::act_reload(cx, agent),
            Do::Rename(name) => report::act_rename(cx, agent, name),
            Do::Model(_) => Err(Refusal::new(ErrorCode::Unsupported, "Pi can't change its model while it runs.")),
        }
    }

    fn needs(&self, model: &Model, agent: AgentId, offer: OfferKind) -> Option<bool> {
        extension::needs(model, agent, offer)
    }

    fn extensions(&self, model: &Model) -> Vec<ExtensionRow> {
        extension::extensions(model)
    }

    fn set_extension(&self, cx: &mut Cx<'_>, extension: &Line, on: bool) -> Result<(), Refusal> {
        extension::set_extension(cx, extension, on)
    }
}

fn apply_confinement(args: &mut Vec<String>, ready: &Ready<'_>) -> (Confinement, bool) {
    if matches!(ready.confine, Confinement::ReadOnly | Confinement::NotKnown) {
        let mut allowed: Vec<&str> = READ_ONLY_TOOLS.to_vec();
        if let Some(tools) = ready.tools {
            if let Some(only) = &tools.only {
                allowed.retain(|t| only.contains(*t));
            }
            allowed.retain(|t| !tools.without.contains(*t));
        }
        if !allowed.is_empty() {
            args.extend(["--tools".into(), allowed.join(",")]);
        }
        args.extend(["--exclude-tools".into(), "mcp__*".into(), "--no-mcp".into()]);
        return (Confinement::ReadOnly, false);
    }

    if let Some(tools) = ready.tools {
        let shell = if let Some(only) = &tools.only {
            let allowed: Vec<&str> = only.iter().map(String::as_str).filter(|t| !tools.without.contains(*t) && (ready.shell || *t != "bash")).collect();
            if !allowed.is_empty() {
                args.extend(["--tools".into(), allowed.join(",")]);
            }
            ready.shell && allowed.contains(&"bash")
        } else if !ready.shell {
            let allowed: Vec<&str> = NO_SHELL_TOOLS.iter().copied().filter(|t| !tools.without.contains(*t)).collect();
            if !allowed.is_empty() {
                args.extend(["--tools".into(), allowed.join(",")]);
            }
            false
        } else if !tools.without.is_empty() {
            let excluded: Vec<&str> = tools.without.iter().map(String::as_str).collect();
            args.extend(["--exclude-tools".into(), excluded.join(",")]);
            !tools.without.contains("bash")
        } else {
            true
        };
        if matches!(tools.servers, Some(OrAll::This(ref servers)) if servers.is_empty()) {
            args.push("--no-mcp".into());
        }
        return (Confinement::None, shell);
    }

    if !ready.shell {
        args.extend(["--tools".into(), NO_SHELL_TOOLS.join(",")]);
        return (Confinement::None, false);
    }

    (Confinement::None, true)
}

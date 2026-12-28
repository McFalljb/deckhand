//! Pi's adapter, bundled integration, model catalog, prompt runtime, rename, and handoff identity.
//!
//! Front door:
//! - [`PI`] / [`PiAdapter`]: the [`harness::Harness`] adapter registered in `ADAPTERS`.
//! - [`Pi`]: domain state (`pi_extensions`, `pi_started`, `pi_starting`, `pi_prompts` kept across
//!   restarts; loaded integration, prompt pipeline, and model catalog live).
//! - [`extension`]: manifest loading, content-hash stamping, `core/chosen/current` link resolution,
//!   trial-core pinning, minimum-version gate (`>= 1.4.0`), optional extension toggle, and
//!   reload-vs-restart needs.
//! - [`models`]: thinking-level splitting (preserving colon tags like `ollama/llama3:8b`),
//!   JSON5 `settings.json` reading, `pi --list-models` parsing, and priority merge.
//! - [`prompts`]: bridge readiness (`Fact::Now` required), serialized prompt delivery, durable
//!   crash recovery (`GivePrompt` same-delivery retry), single-outcome settlement
//!   (`Ran` / `Refused` / `NeverBegan`), slash-command parking, and `Interrupt` / `Reload` calls.
//! - [`report`]: no-symlink transcript discovery (`Harness::find` via `Files::chat`), live
//!   conversation-bound rename (`SetTitle`), and deterministic UUIDv8 handoff copy identity.

mod extension;
mod models;
mod prompts;
#[cfg(test)]
pub(crate) mod proofs;
mod report;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Reporter,
    agent::Confinement,
    caller::AgentRole,
    command::{agents::OfferKind, desk::Done},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    number::Positive,
    text::{Line, Text},
    view::ExtensionRow,
    which::OrAll,
};

use crate::{
    activity,
    engine::{
        Cx, Now, On, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        links, on,
    },
    harness::{self, Can, Cans, Do, Facts, Folder, Found, Harness, Has, Installs, Keeps, Models, Own, Ready, Talk, Way, Which},
    launch,
    model::{self, Domain, Model, place::Place, rows::state},
    policy::StartedBy,
    workspace,
};

pub use extension::{
    ATLAS_SKILL, EXTENSIONS_MAX, Integration, LoadList, LoadedExtension, Origin, PI_MIN_VERSION, Started, adopt_needs, core_key_build, discover_integration, is_plain_name, is_version_too_old,
    load_integration, load_list, record_start, resolve_link, set_integration, watch_folders,
};
pub use models::{
    Catalog, MODEL_ID_MAX, MODELS_PARSE_MAX, MODELS_WIRE_MAX, ModelEntry, SettingsModels, THINKING_LEVELS, catalog, is_valid_model_id, is_valid_thinking, join_model, merge_models, parse_list_models,
    parse_settings_models, read_settings_models, split_model,
};
pub use prompts::{BOOT_WAIT, PromptOutcome, PromptState, START_WAIT, park_prompt, prompt_state};
pub use report::{PI_NAME_MAX, handoff_copy_id, handoff_copy_uuid, is_rename_offered, validate_rename};

const INITIAL_LOAD: &str = "pi:initial load";
const LOAD_PI_WAIT: Duration = Duration::from_secs(10);

state! {
    pub struct Pi {
        /// Saved on/off choices for optional Deckhand Pi extensions (`agent.extension`).
        extensions: Kept<Line, bool> = "pi_extensions",
        /// What each running Pi agent started with, so reload/restart offers survive core restarts.
        started: Kept<AgentId, extension::Started> = "pi_started",
        /// The baseline dispatched to the holder, not yet confirmed running.
        starting: Kept<ChildKey, (AgentId, extension::Started)> = "pi_starting",
        /// Only the most recently dispatched reload can update an agent's baseline.
        reloading: Live<AgentId, String>,
        /// Durable active/parked prompt delivery obligations across core crash/restart.
        kept_prompts: Kept<AgentId, prompts::KeptPrompts> = "pi_prompts",
        /// Currently loaded bundled Pi integration metadata (folder, manifest, content stamp).
        integration: Live<(), extension::Integration>,
        /// Missing while the first load is pending; success includes a confirmed absent integration.
        integration_loaded: Live<(), Result<(), Refusal>>,
        /// Per-agent bridge prompt delivery pipeline.
        prompts: Live<AgentId, prompts::AgentPrompts>,
        /// Cached local and CLI model lists.
        models: Live<(), models::Catalog>,
        /// Tracked conversation identity and `Apart` generation per agent (for conversation-bound rename).
        conversations: Live<AgentId, (Option<ConversationId>, u64)>,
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
        let stale: Vec<_> =
            cx.model[Pi].starting.iter().filter_map(|(child, (agent, _))| (!activity::is_there(cx.model, *agent) || harness::begins(cx.model, *agent) != Some(*child)).then_some(*child)).collect();
        for child in stale {
            cx.model[Pi].starting.remove(&child);
        }
        prompts::start(cx);
        begin_load_pi(cx);
    }

    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(links::News::Went(link)) = news.of() {
            prompts::on_disconnect(cx, *link);
            return;
        }
        if let Some(harness::News::Starting { agent, child, version }) = news.of() {
            if activity::harness_of(cx.model, *agent).is_some_and(|(id, _)| id.as_str() == "pi") {
                let snapshot = extension::snapshot(cx.model, *version, Some(*child));
                cx.model[Pi].starting.insert(*child, (*agent, snapshot));
            }
            return;
        }
        match news.of() {
            Some(launch::News::Runs { child, .. }) => {
                if let Some((agent, snapshot)) = cx.model[Pi].starting.remove(child)
                    && harness::started(cx.model, agent).is_some_and(|s| s.child == *child && s.harness.as_str() == "pi")
                {
                    cx.model[Pi].started.insert(agent, snapshot);
                    cx.model[Pi].reloading.remove(&agent);
                }
                return;
            }
            Some(launch::News::Failed { child, .. } | launch::News::Gone(child)) => {
                cx.model[Pi].starting.remove(child);
                return;
            }
            _ => {}
        }
        if let Some(workspace::News::OnDisk(folders)) = news.of() {
            let watched = pi_watch_set(cx.model);
            if folders.iter().any(|f| watched.contains(f) || watched.iter().any(|w| w.way_to(f).is_some())) {
                begin_load_pi(cx);
            }
            return;
        }
        let Some(it) = news.of::<activity::News>() else {
            return;
        };
        match it {
            activity::News::Saw { agent, seen } => {
                if let Some(conv) = &seen.conversation {
                    let conv_gen = cx.model[Pi].conversations.get(agent).map_or(0, |(_, g)| *g);
                    cx.model[Pi].conversations.insert(*agent, (Some(conv.conversation.clone()), conv_gen));
                }
                prompts::on_saw(cx, *agent, seen);
            }
            activity::News::Changed { agent, to, .. } => {
                prompts::on_activity_changed(cx, *agent, to);
            }
            activity::News::Apart(agent) => {
                let next_gen = cx.model[Pi].conversations.get(agent).map_or(1, |(_, g)| g.saturating_add(1));
                cx.model[Pi].conversations.insert(*agent, (None, next_gen));
                prompts::on_apart(cx, *agent);
            }
            activity::News::Gone(agent) => {
                cx.model[Pi].conversations.remove(agent);
                prompts::on_gone(cx, *agent);
                extension::on_gone(cx, *agent);
            }
            activity::News::Untold(_) | activity::News::Shown(..) | activity::News::TakenBack(_) | activity::News::Rang { .. } | activity::News::MailShown(..) | activity::News::FailedTurn { .. } => {}
        }
    }

    fn next(model: &Model, now: Now) -> Option<Moment> {
        [prompts::next(model, now), models::next(model, now)].into_iter().flatten().min()
    }

    fn due(cx: &mut Cx<'_>) {
        prompts::due(cx);
        models::maybe_refresh_cli_models(cx);
    }

    fn check(model: &Model) {
        extension::check(model);
        prompts::check(model);
        models::check(model);
    }
}

/// Returns the agent's current tracked `(Option<ConversationId>, conv_gen)`.
pub(super) fn current_conversation(model: &Model, agent: AgentId) -> (Option<ConversationId>, u64) {
    if let Some((conv, conv_gen)) = model[Pi].conversations.get(&agent) {
        let resolved = conv.clone().or_else(|| harness::started(model, agent).and_then(|s| s.conversation.clone()));
        return (resolved, *conv_gen);
    }
    let resolved = harness::started(model, agent).and_then(|s| s.conversation.clone());
    (resolved, 0)
}

fn pi_home_dir(model: &Model) -> Option<Place> {
    model.engine.home()?.inside(PI_FACTS.home)
}

fn pi_watch_set(model: &Model) -> BTreeSet<Place> {
    let mut set = BTreeSet::new();
    if let Some(integ) = model[Pi].integration.get(&()) {
        for folder in extension::watch_folders(integ) {
            set.insert(folder);
        }
    }
    if let Some(home) = pi_home_dir(model) {
        set.insert(home);
    }
    set
}

pub(super) fn sync_watches(cx: &mut Cx<'_>) {
    workspace::watch_for(cx, "pi", pi_watch_set(cx.model));
}

fn begin_load_pi(cx: &mut Cx<'_>) {
    if cx.waiting::<PiLoaded>().next().is_some() || harness::of(cx.model, &"pi".parse().expect("Pi harness id")).is_err() {
        return;
    }
    let setup = cx.model.engine.setup();
    let work = LoadPi {
        data: setup.data.clone(),
        os: setup.os.as_str().to_owned(),
        installed: setup.installed.as_ref().map(|v| v.as_str().to_owned()),
        bundled: setup.integrations.clone(),
        is_tried: setup.is_tried,
        pi_home: pi_home_dir(cx.model),
    };
    if let Err(why) = cx.begin(on::work(work), PiLoaded)
        && cx.model[Pi].integration_loaded.get(&()).is_none()
    {
        cx.model[Pi].integration_loaded.insert((), Err(why));
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LoadPi {
    data: Place,
    os: String,
    installed: Option<String>,
    bundled: Option<Place>,
    is_tried: bool,
    pi_home: Option<Place>,
}

#[derive(Debug, Clone, PartialEq)]
struct PiDiskData {
    integration: Option<extension::Integration>,
    local_models: Option<models::SettingsModels>,
}

impl Work for LoadPi {
    type Made = PiDiskData;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = LOAD_PI_WAIT;
    fn work(self, outside: &mut dyn Outside) -> Result<PiDiskData, Refusal> {
        let files = outside.files();
        let integration = extension::discover_integration(files, &self.data, &self.os, self.installed.as_deref(), self.bundled.as_ref(), self.is_tried);
        let local_models = self.pi_home.as_ref().and_then(|home| models::read_settings_models(files, home));
        Ok(PiDiskData { integration, local_models })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PiLoaded;
impl Step for PiLoaded {
    type Came = PiDiskData;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<PiDiskData, Refusal>) -> Outcome<Done> {
        let result = came.map(|data| {
            extension::set_integration(cx, data.integration);
            if let Some(local) = data.local_models {
                models::set_local_models(cx, local);
            }
            models::maybe_refresh_cli_models(cx);
        });
        if result.is_err() && cx.model[Pi].integration_loaded.get(&()).is_none() {
            cx.model[Pi].integration_loaded.insert((), result.clone());
        }
        cx.end_of(&INITIAL_LOAD, &result);
        Ok(Done {}.into())
    }
}
impl Unasked for PiLoaded {
    fn still(&self, _cx: &Cx<'_>) -> bool {
        true
    }
}

// ---- Harness adapter

pub struct PiAdapter;

/// The Pi harness adapter, registered in `tables::ADAPTERS`.
pub static PI: PiAdapter = PiAdapter;

const PI_INSTALLS: Installs = Installs {
    folders: &[
        Folder { var: Some("PI_CODING_AGENT_DIR"), at: &[".pi/agent"], inside: "bin", keeps: Keeps::Programs },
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

const PI_FACTS: Facts = Facts {
    harness: "pi",
    name: "Pi",
    program: "pi",
    installs: &PI_INSTALLS,
    home: ".pi/agent",
    home_var: Some("PI_CODING_AGENT_DIR"),
    ways: PI_WAYS,
    flags: &harness::PIS_FLAGS,
    accounts: None,
    types: None,
};

const PI_WORDS: &[(&str, &[&str])] =
    &[("read", &["read", "ls"]), ("search", &["grep", "find"]), ("edit", &["edit", "write"]), ("execute", &["bash"]), ("web", &["web_search", "source_check", "fetch_content", "get_search_content"])];

const READ_ONLY_TOOLS: &[&str] = &["read", "grep", "find", "ls"];
const NO_SHELL_TOOLS: &[&str] = &["read", "grep", "find", "ls", "edit", "write"];

impl Harness for PiAdapter {
    fn facts(&self) -> &'static Facts {
        &PI_FACTS
    }

    fn capabilities(&self) -> harness::Capabilities {
        use deckhand_protocol::command::agents::{Applies, Support};
        use harness::LibraryCap;
        const DELIVER: &[&str] = &["read", "deliver"];
        const LIB: &[LibraryCap] = &[
            LibraryCap { kind: "instructions", can: DELIVER, applies: Applies::OnReload, managed_elsewhere: false, note: None },
            LibraryCap { kind: "skills", can: DELIVER, applies: Applies::OnReload, managed_elsewhere: false, note: None },
            LibraryCap { kind: "prompts", can: DELIVER, applies: Applies::OnReload, managed_elsewhere: false, note: None },
            LibraryCap { kind: "agents", can: DELIVER, applies: Applies::OnReload, managed_elsewhere: false, note: None },
        ];
        harness::Capabilities {
            isolation: Support::Yes,
            isolation_note: Some("Hides user skills, prompts, and built-in MCP per run (--no-skills --no-prompt-templates --no-mcp) while keeping sign-in, sessions, and installed extensions intact."),
            instructions: &["AGENTS.md", "pi.md"],
            library: LIB,
        }
    }

    fn has(&self) -> Has<'static> {
        Has { words: PI_WORDS, tools: None, models: Models::Any }
    }

    fn before_start(&self, cx: &Cx<'_>) -> Result<Option<On<()>>, Refusal> {
        match cx.model[Pi].integration_loaded.get(&()) {
            None => Ok(Some(on::end_of(&INITIAL_LOAD, LOAD_PI_WAIT))),
            Some(result) => result.clone().map(|()| None),
        }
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

        // 2. Conversation selection (`--session <file>` when resuming a discovered transcript,
        //    `--session-id` for new chats, and `--fork` + `--session-id` for copies).
        if let Some(atlas) = &ready.wish.atlas {
            args.extend(["--session-dir".into(), atlas.session_dir.told().into_string()]);
        }
        let conversation = match &ready.wish.talk {
            Talk::New => {
                let conv = ConversationId::named(ready.fresh).expect("a fresh UUID is a valid conversation id");
                args.extend(["--session-id".into(), conv.local.as_str().into()]);
                Some(conv)
            }
            Talk::GoesOn { conversation, .. } => {
                if let Some(file) = ready.conversation_file {
                    args.extend(["--session".into(), String::from(file.clone())]);
                } else {
                    args.extend(["--session-id".into(), conversation.local.as_str().into()]);
                }
                Some(conversation.clone())
            }
            Talk::CopyOf(source) => {
                let conv = ConversationId::named(ready.fresh).expect("a fresh UUID is a valid conversation id");
                let from = ready.conversation_file.map_or_else(|| source.local.as_str().to_owned(), |path| path.told().into_string());
                args.extend(["--fork".into(), from, "--session-id".into(), conv.local.as_str().into()]);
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
        if let Some(atlas) = &ready.wish.atlas {
            args.extend(atlas.extra_args.iter().cloned());
        }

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

    fn plan_with_library(&self, ready: &Ready<'_>, inputs: &harness::LaunchInputs<'_>) -> Result<Own, Refusal> {
        let mut own = self.plan(ready)?;
        let at = own.args.len();
        give(&mut own.args, at, &mut own.sets, inputs)?;
        Ok(own)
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

    fn first_prompt(&self, cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<On<()>, Refusal> {
        prompts::act_first_prompt(cx, agent, text)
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

fn push_allowed_tools(args: &mut Vec<String>, allowed: &[&str]) {
    if allowed.is_empty() {
        // Never omit tool restrictions when a profile/confinement intersection is empty:
        // omitting `--tools` would silently restore Pi's default write and shell tools.
        args.push("--no-tools".into());
    } else {
        args.extend(["--tools".into(), allowed.join(",")]);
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
        push_allowed_tools(args, &allowed);
        args.extend(["--exclude-tools".into(), "mcp__*".into(), "--no-mcp".into()]);
        return (Confinement::ReadOnly, false);
    }

    if let Some(tools) = ready.tools {
        let shell = if let Some(only) = &tools.only {
            let allowed: Vec<&str> = only.iter().map(String::as_str).filter(|t| !tools.without.contains(*t) && (ready.shell || *t != "bash")).collect();
            push_allowed_tools(args, &allowed);
            ready.shell && allowed.contains(&"bash")
        } else if !ready.shell {
            let allowed: Vec<&str> = NO_SHELL_TOOLS.iter().copied().filter(|t| !tools.without.contains(*t)).collect();
            push_allowed_tools(args, &allowed);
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

/// A job owns its session, restrictions, environment and literal prompt. Insert only before its final delimiter.
pub fn give_job(spec: &mut launch::Spec, inputs: &harness::LaunchInputs<'_>) -> Result<(), Refusal> {
    let [options @ .., delimiter, _] = spec.args.as_slice() else { return Err(bad_delivery()) };
    if delimiter != "--" || !matches!(&spec.env.is_for, launch::For::Nobody { .. }) {
        return Err(bad_delivery());
    }
    let at = options.len();
    give(&mut spec.args, at, &mut spec.env.sets, inputs)
}

fn bad_delivery() -> Refusal {
    Refusal::new(ErrorCode::BadArguments, "Invalid staged Pi library options.")
}

fn give(args: &mut Vec<String>, at: usize, sets: &mut BTreeMap<String, Option<String>>, inputs: &harness::LaunchInputs<'_>) -> Result<(), Refusal> {
    let env = inputs.environment(PI_FACTS.harness)?;
    if env.keys().any(|key| sets.contains_key(key)) {
        return Err(bad_delivery());
    }
    let mut words = inputs.args.iter();
    while let Some(flag) = words.next() {
        let allowed = match flag.as_str() {
            "--no-mcp" | "--no-skills" | "--no-prompt-templates" => true,
            "--skill" => inputs.stage_dir.inside("skills").is_some_and(|dir| words.next().is_some_and(|path| path == dir.told().as_str())),
            "--prompt-template" => {
                let path = words.next().ok_or_else(bad_delivery)?;
                let name = path.rsplit('/').next().unwrap_or_default();
                name.ends_with(".md") && inputs.stage_dir.inside(&format!("prompts/{name}")).is_some_and(|file| file.told().as_str() == path)
            }
            _ => false,
        };
        if !allowed {
            return Err(bad_delivery());
        }
    }
    args.splice(at..at, inputs.args.iter().cloned());
    sets.extend(env);
    Ok(())
}

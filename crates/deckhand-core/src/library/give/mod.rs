//! Per-session library delivery: one resolved [`Given`] per launch, five pure harness exporters,
//! boot-qualified staging verified by read-back hash, conservative expiry, and agent-reported `Loaded`.
//!
//! **The one place where library rights are handed out:**
//! - Every launch resolves one [`Given`] scoped to `(project, folder, account, harness, model)` from
//!   verified single-read bytes (scan/disk, catalog rules, skill asset trust, ledger holds, and instructions).
//! - The exact same resolution rules (`list::resolve_tool`, `instructions::resolve_session`,
//!   `skill::load_trusted_assets`) drive both `library.tools` explanations and session delivery.
//! - Five pure exporters (`pi`, `claude`, `codex`, `antigravity`, `copilot`) render files, argv and env
//!   solely from `Given` without touching the disk.
//! - Staging writes strictly under `<data>/v2/library-give/<harness>/<stage_key>/` (ZERO writes to
//!   `~/.pi`, `~/.claude`, `~/.codex`, `~/.gemini`, `~/.copilot`, or any account folder), reads every
//!   published file back by SHA-256 and executable bit, never shares a directory across distinct scopes,
//!   and collects only unfinished writes or verified publications from a previous machine boot.
//! - `ToolState::Loaded` is NEVER inferred from toggles or staging: only an actual agent report matching
//!   its live mount's exact digest establishes `Loaded`.

mod antigravity;
mod claude;
mod codex;
mod copilot;
mod pi;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_files::{
    parsers::frontmatter,
    save::{Saved, Why},
    secrets,
    tree::is_unfinished,
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    caller::Caller,
    command::{
        files::{DiskHas, DiskHasNothing, OnDisk},
        library::{LedgerKind, ManagedOnly, SkillStatus, ToolRow, ToolState},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId, SkillId},
    text::{HarnessId, Line, Sha256, Wall},
    version::Release,
    which::{OrAll, ToolPlace, Yes},
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::{
    DECKHANDS_OWN, Folders, Library, ROLES,
    document::{Document, Documents},
    head::{self, Head, Of, ProfileSays, SkillSays},
    instructions::{self, SessionInstructions, SessionSources},
    list::{BUNDLED_PROMPTS, Catalog, DEFAULT_PLACE, ToolDef, catalog_paths, resolve_tool, selection_digest, supported_harness},
    profile, role,
    scope::For,
    skill::{Trusted, VerifiedAssets, load_trusted_assets},
};
use crate::{
    activity,
    engine::{
        Cx, GivenUp, On, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Save, Work,
            files::{Entry, Files, Hitch, Id, Inside, Item, Kind, Last, Listed, New, NewFile, NewFolder, Reach},
        },
        on::EndOf,
    },
    launch, ledger,
    model::{
        Model,
        place::{Place, Way},
    },
    workspace::{self, Mains, WorksIn},
};

const SKILL_BYTES_MAX: usize = 256 * 1024;
const PROFILE_BYTES_MAX: usize = 64 * 1024;
const PROFILE_READ_MAX: usize = 256 * 1024;
const PROMPT_BYTES_MAX: usize = 256 * 1024;
const LIST_ENTRIES_MAX: usize = 4_096;
const PROFILES_MAX: usize = 64;
const SKILLS_MAX: usize = 1_000;
const PROMPTS_MAX: usize = 512;
const STAGE_FILES_MAX: usize = 2_048;
const STAGE_GRACE_SECS: u64 = 7 * 24 * 3600;
const GC_TREES_MAX: usize = 16;
const GC_BYTES_MAX: usize = 16 * 1024 * 1024;

/// Grace window before cleaning leftover `.tmp-*` staging directories after a crash (1 hour).
pub const TMP_GRACE_SECS: u64 = 3600;

const SCOPE_DOMAIN: &[u8] = b"deckhand-give-scope-v2\0";
const REVISION_DOMAIN: &[u8] = b"deckhand-give-rev-v2\0";
const GIVEN_DOMAIN: &[u8] = b"deckhand-give-digest-v2\0";
const DELIVERY_DOMAIN: &[u8] = b"deckhand-give-delivery-v2\0";
const TREE_DOMAIN: &[u8] = b"deckhand-give-tree-v2\0";
const STAGE_DOMAIN: &[u8] = b"deckhand-give-stage-v2\0";

/// Documented per-harness export differences that confer rights (v1 reference table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HarnessDiffRow {
    pub harness: &'static str,
    pub aspect: &'static str,
    pub rule: &'static str,
    pub v1_ref: &'static str,
}

/// Complete table of per-harness export differences, each with its v1 reference.
pub const HARNESS_DIFFERENCES: &[HarnessDiffRow] = &[
    HarnessDiffRow {
        harness: "pi",
        aspect: "draft_skills",
        rule: "Draft skills export only to explicit/ (DECKHAND_PI_SKILL_DIRS), never to discovery --skill",
        v1_ref: "skills.odin:1545-1557, harness_pi.odin:50-52,74-80",
    },
    HarnessDiffRow {
        harness: "pi",
        aspect: "bundled_prompts",
        rule: "Global managed prompts suppress bundled prompt:pi:<name> in DECKHAND_TOOLS_OFF",
        v1_ref: "catalog_sources.odin:203-207, harness_pi.odin:81-92",
    },
    HarnessDiffRow {
        harness: "pi",
        aspect: "managed_only",
        rule: "Non-Atlas tabs pass --no-skills --no-prompt-templates --no-mcp (never --no-extensions)",
        v1_ref: "harness_pi.odin:66,94,112,119-133",
    },
    HarnessDiffRow {
        harness: "claude",
        aspect: "agents_json_rights",
        rule: "--agents JSON is global user-owned only, no wildcards/built-ins, suppressed by user --agents, <=128 KiB",
        v1_ref: "subagent_export.odin:33,884-989, subagent_export_test.odin:229",
    },
    HarnessDiffRow {
        harness: "claude",
        aspect: "readonly_disallowed_tools",
        rule: "Read-only profile with zero allowed tools explicitly disallows Edit, Write, NotebookEdit",
        v1_ref: "subagent_export.odin:794-800",
    },
    HarnessDiffRow {
        harness: "claude",
        aspect: "managed_only",
        rule: "--setting-sources project,local, --strict-mcp-config (unless enterprise managed-mcp), ENABLE_CLAUDEAI_MCP_SERVERS=false",
        v1_ref: "harness_claude.odin:82,106-120",
    },
    HarnessDiffRow {
        harness: "codex",
        aspect: "strict_toml_keys",
        rule: "Strict TOML emits only name, description, OpenAI model, effort, developer_instructions, [features].shell_tool=false; never sandbox_mode/approval_policy/mcp_servers",
        v1_ref: "subagent_export.odin:1352-1460",
    },
    HarnessDiffRow {
        harness: "codex",
        aspect: "agents_flag_and_version_gate",
        rule: "-c agent overrides require Codex >= 0.163.0 and respect user -c agents.enabled=false",
        v1_ref: "subagent_export.odin:1463-1514",
    },
    HarnessDiffRow {
        harness: "codex",
        aspect: "skills_catalog_and_managed_only",
        rule: "UTF-16-bounded <deckhand_skills> catalog prioritizes project/pinned/uses; managed-only keeps CODEX_HOME intact",
        v1_ref: "skill_assets.odin:1106-1140, harness_codex.odin:159-181",
    },
    HarnessDiffRow {
        harness: "antigravity",
        aspect: "readonly_tools_and_allowlist",
        rule: "Strict 12-tool allowlist (search->read_file, never run_command); read-only always emits tools: [...] even when empty []",
        v1_ref: "subagent_frontmatter.odin:454-471, subagent_export.odin:1040-1086",
    },
    HarnessDiffRow {
        harness: "antigravity",
        aspect: "shared_profile_global_only",
        rule: "Shared Antigravity profiles never receive project-scoped skills or project/projects:-restricted agents; hooks.json+plugin.json always emitted; zero writes to ~/.gemini/",
        v1_ref: "skills.odin:1505,1656-1679, subagent_export.odin:1122-1126",
    },
    HarnessDiffRow {
        harness: "copilot",
        aspect: "body_cap_and_tools_format",
        rule: "Body capped at <=30,000 Unicode chars at line boundary; MCP allowlist becomes <server>/* inside tools without bare *; never emits mcp-servers or modelPolicy",
        v1_ref: "subagent_export.odin:32,1146-1324",
    },
    HarnessDiffRow {
        harness: "copilot",
        aspect: "managed_only",
        rule: "Keeps COPILOT_HOME intact; passes --disable-builtin-mcps and --disable-mcp-server=<name> excluding deckhand",
        v1_ref: "harness_copilot.odin:102-150",
    },
];

// ---- Request & Scope ----

/// Launch parameters for resolving and staging one session's library delivery.
#[derive(Debug, Clone, PartialEq)]
pub struct GiveRequest {
    pub project: Option<ProjectId>,
    /// Actual execution folder of the session (may be project root, subdirectory, worktree, or standalone).
    pub folder: Place,
    /// Actual account folder for this session (`None` = harness default account).
    pub account: Option<Place>,
    /// The directory inherited by this Pi child, which need not be the interactive home.
    pub pi_home: Option<Place>,
    pub harness: HarnessId,
    /// Effective model string (e.g. `"antigravity/gemini-2.5-pro"`), if known at launch.
    pub model: Option<Line>,
    /// Atlas tabs omit Pi's `--no-skills`/`--no-prompt-templates`/`--no-mcp` isolation.
    pub is_atlas: bool,
    /// True for a global chat session (resolves catalog overrides under `ToolPlace::Chats`).
    pub is_chat: bool,
    /// True for a shared Antigravity profile: strictly global-only (no project skills or project agents).
    pub shared_profile: bool,
    /// User-supplied launch arguments (checked for `--agents`, `-c agents.enabled=false`, `--no-skills`, etc.).
    pub user_args: Vec<String>,
    /// Detected Codex CLI version for agent `-c` gating (`>= 0.163.0`).
    pub codex_version: Option<Release>,
    /// A required isolation fact could not be obtained. Only managed-only launches need it.
    pub mcp_problem: Option<ErrorCode>,
    /// Whether enterprise managed-mcp.json exists (suppresses Claude `--strict-mcp-config`).
    pub claude_has_managed_mcp: bool,
    /// User Codex MCP server ids from `<codex_home>/config.toml` (excluding `"deckhand"`).
    pub codex_mcp_server_ids: Vec<String>,
    /// User Copilot MCP server ids from `<copilot_home>/mcp-config.json` (excluding `"deckhand"`).
    pub copilot_mcp_server_ids: Vec<String>,
}

/// Canonical resolved scope of one [`Given`] snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GiveScope {
    pub project: Option<ProjectId>,
    /// Canonical main checkout + verified relative subfolder (`None` if standalone / untrusted / nested repo).
    pub place: Option<Place>,
    pub folder: Place,
    pub account: Option<Place>,
    /// The directory inherited by this Pi child, which need not be the interactive home.
    pub pi_home: Option<Place>,
    pub harness: HarnessId,
    pub model: Option<Line>,
    pub is_atlas: bool,
    pub is_chat: bool,
    pub shared_profile: bool,
}
impl GiveScope {
    fn key(&self) -> Sha256 {
        let mut h = sha2::Sha256::new();
        h.update(SCOPE_DOMAIN);
        let feed_opt = |h: &mut sha2::Sha256, opt: Option<&[u8]>| match opt {
            Some(bytes) => {
                h.update([1u8]);
                h.update((bytes.len() as u64).to_be_bytes());
                h.update(bytes);
            }
            None => h.update([0u8]),
        };
        feed_opt(&mut h, self.project.map(|p| p.to_string()).as_deref().map(str::as_bytes));
        feed_opt(&mut h, self.place.as_ref().map(|p| p.path().as_os_str().as_encoded_bytes()));
        feed_opt(&mut h, Some(self.folder.path().as_os_str().as_encoded_bytes()));
        feed_opt(&mut h, self.account.as_ref().map(|p| p.path().as_os_str().as_encoded_bytes()));
        feed_opt(&mut h, Some(self.harness.as_str().as_bytes()));
        feed_opt(&mut h, self.model.as_ref().map(|m| m.as_str().as_bytes()));
        h.update([u8::from(self.is_atlas), u8::from(self.is_chat), u8::from(self.shared_profile)]);
        if let Some(home) = &self.pi_home {
            feed_opt(&mut h, Some(home.path().as_os_str().as_encoded_bytes()));
        }
        Sha256(h.finalize().into())
    }
    fn tool_place(&self) -> ToolPlace {
        if let Some(p) = self.project
            && self.place.is_some()
            && !self.shared_profile
        {
            ToolPlace::Project(p)
        } else if self.is_chat {
            ToolPlace::Chats(Yes)
        } else {
            DEFAULT_PLACE
        }
    }
}

// ---- Given (the single resolved delivery value) ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileOrigin {
    Global,
    Project,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GivenSkill {
    pub id: SkillId,
    pub name: String,
    pub description: String,
    pub by_agent: bool,
    pub pinned: bool,
    pub uses: u64,
    pub is_project_scoped: bool,
    /// True ONLY for Pi draft skills (exported to `explicit/`, never discovery `--skill`).
    pub explicit_only: bool,
    pub source_at: Place,
    pub source_dir: Place,
    pub source_hash: Sha256,
    /// Clean harness-facing `SKILL.md` bytes (Deckhand-internal fields stripped; agent skills have no extra frontmatter).
    pub export_markdown: String,
    /// Single-read verified companion assets matching stored `Trusted`, or `None` (exports `SKILL.md` alone).
    pub assets: Option<VerifiedAssets>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GivenProfile {
    pub role: String,
    pub is_builtin: bool,
    pub origin: ProfileOrigin,
    pub is_project_scoped: bool,
    /// Whether this profile passes the staged export lint/body gate (Claude, Codex, Antigravity, Copilot).
    pub staged_eligible: bool,
    pub description: String,
    pub mode: String,
    pub read_only: bool,
    pub model: Option<String>,
    pub thinking: Option<String>,
    pub fallback_models: Vec<String>,
    pub tools: Vec<String>,
    pub without_tools: Vec<String>,
    /// Enabled skill slugs (already filtered against this `Given`'s active skills).
    pub skills: Vec<String>,
    /// `None`: unspecified (read-only gets none so harnesses never grant all servers). `Some(vec![])`: explicit none.
    pub mcp_servers: Option<Vec<Line>>,
    pub isolation: Option<String>,
    pub permission_mode: Option<String>,
    pub body: String,
    pub raw_text: String,
    pub source_at: Option<Place>,
    pub source_hash: Sha256,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GivenPrompt {
    pub name: String,
    pub is_bundled: bool,
    pub project: Option<ProjectId>,
    pub source_at: Option<Place>,
    pub text: String,
    pub hash: Sha256,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GivenInstructions {
    pub text: String,
    pub digest: Sha256,
    pub cut: bool,
    pub managed_paths: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    pub item: String,
    pub why: String,
}

/// One resolved library delivery snapshot for a single session launch.
/// Both the explanation list (`tools`) and all five harness exporters derive from this single value.
#[derive(Debug, Clone, PartialEq)]
pub struct Given {
    pub scope: GiveScope,
    pub scope_key: Sha256,
    pub input_revision: Sha256,
    pub selection_digest: Sha256,
    pub digest: Sha256,
    pub managed_only: ManagedOnly,
    pub tools: Vec<ToolRow>,
    pub skills: Vec<GivenSkill>,
    pub profiles: Vec<GivenProfile>,
    pub prompts: Vec<GivenPrompt>,
    pub suppressed_bundled_prompts: Vec<String>,
    pub instructions: GivenInstructions,
    pub off_tool_ids: Vec<Line>,
    pub omitted: Vec<Omission>,
    // A location constraint only, not part of the selection or delivery digest.
    boot: String,
    /// Exact launch request bound to this snapshot.
    request: GiveRequest,
    /// Model revision observed when inputs were gathered.
    model_revision: u64,
    folders_snapshot: Option<Folders>,
    project_snapshot: Option<(Place, Option<Place>)>,
    /// Exact stored trust rows observed at gather/resolve for all candidate skills.
    expected_trust: BTreeMap<SkillId, Option<Trusted>>,
}
impl Given {
    /// The plain adapter may supply all shipped defaults. A missing role is a
    /// choice too: even an empty selection can require a prepared launch.
    pub(crate) fn has_default_profiles(&self) -> bool {
        let mut defaults = ROLES.iter().filter(|role| role.is_on);
        self.profiles.len() == defaults.clone().count() && defaults.all(|role| self.profiles.iter().any(|p| p.role == role.name && p.is_builtin && p.source_at.is_none()))
    }
    /// Explanation rows for this launch (the exact same `ToolRow`s that drove delivery).
    pub fn explain(&self) -> &[ToolRow] {
        &self.tools
    }
}

// ---- Pure Export Plan ----

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportFile {
    pub rel: String,
    pub bytes: Arc<[u8]>,
    pub executable: bool,
    pub hash: Sha256,
}
impl ExportFile {
    pub(super) fn try_new(rel: String, bytes: Arc<[u8]>, executable: bool) -> Result<Self, Refusal> {
        if !is_safe_rel_path(&rel) {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("Unsupported or unsafe export relative path: {rel}")));
        }
        let hash = Sha256(sha2::Sha256::digest(&bytes).into());
        Ok(Self { rel, bytes, executable, hash })
    }
}

pub(super) struct ExportOutput {
    pub files: Vec<ExportFile>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub codex_skills_catalog: Option<String>,
    /// Managed tool IDs actually emitted by this exporter (recorded at emission time).
    pub emitted_tools: BTreeSet<Line>,
}

/// Complete, pure per-harness export plan derived from a [`Given`] without any disk I/O.
#[derive(Debug, Clone, PartialEq)]
pub struct ExportPlan {
    pub harness: HarnessId,
    pub data_dir: Place,
    pub stage_key: String,
    pub stage_dir: Place,
    pub tree_hash: Sha256,
    pub files: Vec<ExportFile>,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub codex_skills_catalog: Option<String>,
    /// Managed tool IDs actually emitted by the harness exporter.
    pub emitted_tools: BTreeSet<Line>,
    /// Delivery digest binding `(given.digest, tree_hash, emitted_tools)` for agent `Loaded` reports.
    pub delivery_digest: Sha256,
    request: GiveRequest,
    scope_key: Sha256,
    given_digest: Sha256,
    input_revision: Sha256,
}

/// Final verified delivery handed to `harness::start` / `LaunchPlan`.
#[derive(Debug, Clone, PartialEq)]
pub struct LaunchDelivery {
    pub given: Given,
    pub stage_dir: Place,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub codex_skills_catalog: Option<String>,
    /// Managed tool IDs actually emitted by the harness exporter.
    pub emitted_tools: BTreeSet<Line>,
    /// Bound delivery digest expected from the running agent's `Loaded` acknowledgement.
    pub delivery_digest: Sha256,
}

// ---- Live session tracking & agent-reported Loaded state ----

/// Opaque, writer-minted monotonic identifier for a single in-flight staging reservation.
/// Never supplied by callers and never reused within a core lifetime (checked overflow refuses).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StageReservationId(u64);

/// Use these in place of `cx.wait` / `cx.begin` from staging through verification. A successful
/// continuation either consumes the pin or passes it to the next wait, never to a retry.
impl StageReservationId {
    pub fn wait<S: Step>(self, cx: &mut Cx<'_>, on: On<S::Came>, step: S) -> Outcome<S::Reply> {
        self.queue(cx)?;
        cx.wait(on, Reserved(self, step)).inspect_err(|_| release_stage(cx, self))
    }
    pub fn begin<S: Unasked>(self, cx: &mut Cx<'_>, on: On<S::Came>, step: S) -> Result<(), Refusal> {
        self.queue(cx)?;
        cx.begin(on, Reserved(self, step)).inspect_err(|_| release_stage(cx, self))
    }
    fn queue(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        let pending = cx.model[Library].pending_mounts.change(&self).ok_or_else(|| Refusal::new(ErrorCode::Stale, "The staging reservation is gone."))?;
        if pending.queued {
            return Err(Refusal::new(ErrorCode::Busy, "A worker already holds this staging reservation."));
        }
        pending.queued = true;
        Ok(())
    }
}
/// The step visible to `Cx::waiting`, `is_at_work`, `is_queued` and `end_with` after a reservation's
/// `begin` or `wait`. Match `Reserved<S>` and inspect `step()` to cancel just the intended start.
#[derive(Debug, Clone, PartialEq)]
pub struct Reserved<S>(StageReservationId, S);
impl<S> Reserved<S> {
    pub fn step(&self) -> &S {
        &self.1
    }
}
impl<S: Step<Came = StagedGive>> Reserved<S> {
    /// A running write must settle before its reservation can be released. The
    /// engine returns the writer's result then, so remember why this start ended.
    pub(crate) fn end_stage_with(cx: &mut Cx<'_>, why: &Refusal, which: impl Fn(&S) -> bool) {
        let matches = |step: &Self| which(step.step());
        let ids: Vec<_> = cx.waiting().filter(|step| matches(step)).map(|step| step.0).collect();
        for id in ids {
            if let Some(pending) = cx.model[Library].pending_mounts.change(&id) {
                pending.dropped.get_or_insert_with(|| why.clone());
            }
        }
        cx.end_with(why, matches);
    }
}
impl<S: Step> Step for Reserved<S> {
    type Came = S::Came;
    type Reply = S::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let Some(pending) = cx.model[Library].pending_mounts.change(&self.0) else {
            return Err(Refusal::new(ErrorCode::Cancelled, "This launch was cancelled."));
        };
        if let Some(why) = pending.dropped.take() {
            return Err(why);
        }
        pending.queued = false;
        let result = self.1.go_on(cx, came);
        if cx.model[Library].pending_mounts.get(&self.0).is_some_and(|p| !p.queued) {
            release_stage(cx, self.0);
        }
        result
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        // A refused unit rolls back its own cleanup. The engine calls this in a separate unit.
        release_stage(cx, self.0);
        self.1.given_up(cx, why, said);
    }
}
impl<S: Unasked> Unasked for Reserved<S> {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Library].pending_mounts.get(&self.0).is_some() && self.1.still(cx)
    }
    fn is_for(&self) -> Option<EndOf> {
        self.1.is_for()
    }
    fn is_for_the_end(&self) -> bool {
        self.1.is_for_the_end()
    }
}

/// In-flight reservation held between [`stage_for_launch`] and [`pin_delivery`] / [`release_stage`].
#[derive(Debug, Clone, PartialEq)]
pub struct PendingMount {
    pub harness: HarnessId,
    pub stage_name: String,
    pub fallback_name: String,
    pub scope_key: Sha256,
    pub tree_hash: Sha256,
    pub given_digest: Sha256,
    pub delivery_digest: Sha256,
    pub reserved_at: Wall,
    queued: bool,
    dropped: Option<Refusal>,
}

/// Pinned staged directory held alive for a running session (`Library::live_mounts`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveMount {
    /// A restricted job has no speaking agent and can never acknowledge this delivery.
    pub agent: Option<AgentId>,
    pub harness: HarnessId,
    pub project: Option<ProjectId>,
    pub tool_place: ToolPlace,
    pub account: Option<Place>,
    pub scope_key: Sha256,
    pub stage_dir: Place,
    pub stage_name: String,
    pub delivery_digest: Sha256,
    pub selection_digest: Sha256,
    pub delivered_tools: BTreeSet<Line>,
    pub pinned_at: Wall,
}

/// Agent-reported confirmation that a session loaded a specific [`LaunchDelivery`] digest (`Library::loaded_reports`).
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedReport {
    pub child: ChildKey,
    pub harness: HarnessId,
    pub project: Option<ProjectId>,
    pub tool_place: ToolPlace,
    pub account: Option<Place>,
    pub scope_key: Sha256,
    pub delivery_digest: Sha256,
    pub selection_digest: Sha256,
    pub delivered_tools: BTreeSet<Line>,
    pub reported_at: Wall,
}

/// Bump the monotonic library delivery revision whenever folders, workspace, or ledger state changes.
pub(super) fn bump_revision(cx: &mut Cx<'_>) {
    let next = current_revision(cx.model).wrapping_add(1);
    cx.model[Library].give_revision.insert((), next);
}

fn current_revision(model: &Model) -> u64 {
    model[Library].give_revision.get(&()).copied().unwrap_or(0)
}

fn next_reservation_id(cx: &mut Cx<'_>) -> Result<StageReservationId, Refusal> {
    let cur = cx.model[Library].give_reservation_seq.get(&()).copied().unwrap_or(0);
    let next = cur.checked_add(1).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Staging reservation sequence exhausted."))?;
    cx.model[Library].give_reservation_seq.insert((), next);
    Ok(StageReservationId(next))
}

fn profile_dir_held(model: &Model, dir: Option<&Place>, raw: Option<&RawProfile>, slug: &str) -> bool {
    let active = dir.and_then(|d| d.inside(&format!("{slug}.md")));
    let archive = dir.and_then(|d| d.inside(&format!(".archived/{slug}.md")));
    raw.is_some_and(|r| ledger::is_open(model, &r.at)) || active.as_ref().is_some_and(|p| ledger::is_open(model, p)) || archive.as_ref().is_some_and(|p| ledger::is_open(model, p))
}

fn project_snapshot(model: &Model, project: Option<ProjectId>) -> Result<Option<(Place, Option<Place>)>, Refusal> {
    let Some(p) = project else { return Ok(None) };
    workspace::is_listed(model, p)?;
    let owner = workspace::folder_of(model, p)?.clone();
    let main = workspace::main_of(model, p).cloned();
    Ok(Some((owner, main)))
}

// ---- Step 1: Single-read GatherGive worker ----

#[derive(Debug, Clone, PartialEq)]
pub struct GatherGive {
    req: GiveRequest,
    harness: HarnessId,
    model_revision: u64,
    folders_snapshot: Option<Folders>,
    project_snapshot: Option<(Place, Option<Place>)>,
    data_dir: Place,
    home: Place,
    skills_dir: Option<Place>,
    instructions_dir: Option<Place>,
    project_owner: Option<(Place, Place)>,
    own_skill_dirs: Vec<Place>,
    own_prompt_dirs: Vec<Place>,
    mains: Mains,
    trust: BTreeMap<SkillId, Trusted>,
    uses: BTreeMap<SkillId, u64>,
    removed_skill_dirs: BTreeSet<Place>,
    catalog_paths: [Place; 2],
    /// Precomputed native instruction files strictly for this `(harness, account)`.
    own_instruction_dirs: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq)]
struct RawSkill {
    id: SkillId,
    name: String,
    at: Place,
    dir: Place,
    text: Arc<str>,
    hash: Sha256,
    says: SkillSays,
    assets: Option<VerifiedAssets>,
    untrusted_assets: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct RawProfile {
    name: String,
    origin: ProfileOrigin,
    at: Place,
    text: Arc<str>,
    /// Effective text SHA-256 (shipped v2 text for unchanged versioned built-in copies).
    hash: Sha256,
    says: ProfileSays,
}

#[derive(Debug, Clone, PartialEq)]
struct RawPrompt {
    name: String,
    at: Place,
    project: Option<ProjectId>,
    native: Option<HarnessId>,
    text: String,
    hash: Sha256,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GatheredGive {
    request: GiveRequest,
    harness: HarnessId,
    model_revision: u64,
    folders_snapshot: Option<Folders>,
    project_snapshot: Option<(Place, Option<Place>)>,
    real_folder: Place,
    verified_place: Option<Place>,
    project_trusted: bool,
    catalog: Catalog,
    catalog_hashes: [Option<Sha256>; 2],
    native_skills: BTreeSet<String>,
    skills: Vec<RawSkill>,
    skill_errors: Vec<Omission>,
    global_agents_dir: Option<Place>,
    project_agents_dir: Option<Place>,
    global_profiles: BTreeMap<String, RawProfile>,
    global_archived: BTreeSet<String>,
    global_profiles_unreadable: bool,
    unreadable_global_profiles: BTreeSet<String>,
    project_profiles: BTreeMap<String, RawProfile>,
    project_profiles_unreadable: bool,
    unreadable_project_profiles: BTreeSet<String>,
    profile_errors: Vec<Omission>,
    prompts: Vec<RawPrompt>,
    instruction_sources: Option<SessionSources>,
    instruction_docs: Documents,
}

/// Prepare the single-read worker job for a session launch.
pub fn gather_for_launch(model: &Model, req: &GiveRequest) -> Result<GatherGive, Refusal> {
    let harness = supported_harness(&req.harness)?;
    if (harness.as_str() == "pi") != req.pi_home.is_some() {
        return Err(Refusal::new(ErrorCode::BadArguments, "Supply the effective Pi home for Pi launches only."));
    }
    let folders_snapshot = model[Library].folders.get(&()).cloned();
    let folders = folders_snapshot.clone().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "The library roots have not been published yet."))?;
    let proj_snap = project_snapshot(model, req.project)?;
    let project_owner = if let Some(project) = req.project {
        workspace::is_listed(model, project)?;
        let owner = workspace::folder_of(model, project)?.clone();
        let main = workspace::main_of(model, project).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Nobody can tell yet which folder stands for this project. Try again."))?.clone();
        Some((owner, main))
    } else {
        None
    };

    // Account isolation: ONLY collect native roots belonging to THIS `(harness, account)`!
    let mut own_skill_dirs = Vec::new();
    let mut own_prompt_dirs = Vec::new();
    let mut own_instruction_dirs = Vec::new();
    for own in &folders.own {
        if !own.is_of(&harness, req.account.as_ref()) {
            continue;
        }
        // Jobs inherit no Pi override. Use the actual launch home, not the accountless UI's home.
        let dir = if let Some(home) = &req.pi_home {
            own_skill_dirs.extend(home.inside("skills"));
            own_skill_dirs.extend(own.shared_skills.clone().filter(|shared| !own_skill_dirs.contains(shared)));
            Some(home.clone())
        } else {
            own_skill_dirs.extend(own.discovered_skills().cloned());
            own.home_dir()
        };
        if let Some(dir) = dir {
            match harness.as_str() {
                "pi" => own_prompt_dirs.extend(dir.inside("prompts")),
                "claude" => own_prompt_dirs.extend(dir.inside("commands")),
                _ => {}
            }
            own_instruction_dirs.push(dir);
        }
    }

    let trust = model[Library].skill_trust.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let uses = model[Library].skill_uses.iter().map(|(k, v)| (k.clone(), v.count)).collect();
    let removed_skill_dirs = ledger::removed_folders(model, LedgerKind::Skill).cloned().collect();
    let home = model.engine.home().cloned().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "The home folder is not known yet."))?;
    let catalog_paths = catalog_paths(model)?;

    Ok(GatherGive {
        req: req.clone(),
        harness,
        model_revision: current_revision(model),
        folders_snapshot,
        project_snapshot: proj_snap,
        data_dir: model.engine.data().clone(),
        home,
        skills_dir: folders.skills,
        instructions_dir: folders.instructions,
        project_owner,
        own_skill_dirs,
        own_prompt_dirs,
        mains: workspace::mains_for_a_worker(model),
        trust,
        uses,
        removed_skill_dirs,
        catalog_paths,
        own_instruction_dirs,
    })
}

impl Work for GatherGive {
    type Made = GatheredGive;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<GatheredGive, Refusal> {
        let files = outside.files();

        // 1. Verify execution folder & project ownership (worktree backlink, reject nested independent git repo / forged commondir).
        let found_folder = files.at(&self.req.folder, Last::Followed)?;
        if found_folder.is.as_ref().is_none_or(|is| is.kind != Kind::Folder) {
            return Err(Refusal::new(ErrorCode::NotFound, "The session folder does not exist."));
        }
        let real_folder = found_folder.real;
        let (verified_place, project_trusted) = verify_project_folder(files, &self.mains, self.project_owner.as_ref(), &real_folder, self.req.is_chat)?;

        // 2. Read catalog & templates (fail closed on unreadable/invalid/linked files).
        let cat_doc = read_checked_doc(files, &self.catalog_paths[0], false, None)?;
        let tmpl_doc = read_checked_doc(files, &self.catalog_paths[1], false, None)?;
        let catalog: Catalog = cat_doc.json()?;
        catalog.check()?;

        // 3. Build effective `For` (Pi on an Antigravity model matches BOTH `pi` and `antigravity`).
        let who = build_for(&self.harness, verified_place.clone(), self.req.model.as_ref());

        // 4. Native skills for THIS `(harness, account)` ONLY (for Pi shadowing).
        let native_skills = scan_native_skill_names(files, &self.own_skill_dirs);

        // 5. Managed skills: single-read SKILL.md + single-read `load_trusted_assets`.
        let mut skills = Vec::new();
        let mut skill_errors = Vec::new();
        if let Some(skills_dir) = &self.skills_dir {
            gather_managed_skills(files, skills_dir, &self.home, &self.mains, &self.harness, &who, &self.trust, &self.removed_skill_dirs, &mut skills, &mut skill_errors)?;
        }

        // 6. Managed profiles: global + verified project (never nested vendor or forged worktree).
        let mut global_agents_dir = None;
        let mut project_agents_dir = None;
        let mut global_profiles = BTreeMap::new();
        let mut global_archived = BTreeSet::new();
        let mut global_profiles_unreadable = false;
        let mut unreadable_global_profiles = BTreeSet::new();
        let mut project_profiles = BTreeMap::new();
        let mut project_profiles_unreadable = false;
        let mut unreadable_project_profiles = BTreeSet::new();
        let mut profile_errors = Vec::new();
        if let Some(inst_dir) = &self.instructions_dir {
            global_agents_dir = gather_profiles_dir(
                files,
                inst_dir,
                "agents",
                ProfileOrigin::Global,
                &self.home,
                &self.mains,
                &mut global_profiles,
                Some(&mut global_archived),
                &mut global_profiles_unreadable,
                &mut unreadable_global_profiles,
                &mut profile_errors,
            )?;
        }
        if project_trusted
            && !self.req.shared_profile
            && let Some((_, main)) = &self.project_owner
        {
            project_agents_dir = gather_profiles_dir(
                files,
                main,
                ".deckhand/agents",
                ProfileOrigin::Project,
                &self.home,
                &self.mains,
                &mut project_profiles,
                None,
                &mut project_profiles_unreadable,
                &mut unreadable_project_profiles,
                &mut profile_errors,
            )?;
        }

        // 7. Managed + native prompts (global, verified project, and this account's native prompts).
        let mut prompts = Vec::new();
        if let Some(inst_dir) = &self.instructions_dir
            && let Some(dir) = inst_dir.inside("prompts")
        {
            gather_prompts_dir(files, &dir, None, None, &mut prompts)?;
        }
        if project_trusted
            && let Some((owner, _)) = &self.project_owner
            && let Some(dir) = owner.inside(".deckhand/prompts")
        {
            gather_prompts_dir(files, &dir, self.req.project, None, &mut prompts)?;
        }
        for dir in &self.own_prompt_dirs {
            gather_prompts_dir(files, dir, None, Some(&self.harness), &mut prompts)?;
        }

        // 8. Instructions (read all layers once from disk).
        let (instruction_sources, instruction_docs) = gather_instructions(
            files,
            self.instructions_dir.as_ref(),
            &self.harness,
            if project_trusted { self.project_owner.as_ref().map(|(owner, _)| owner) } else { None },
            &self.own_instruction_dirs,
        )?;

        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Session library preparation was cancelled."));
        }

        Ok(GatheredGive {
            request: self.req,
            harness: self.harness,
            model_revision: self.model_revision,
            folders_snapshot: self.folders_snapshot,
            project_snapshot: self.project_snapshot,
            real_folder,
            verified_place,
            project_trusted,
            catalog,
            catalog_hashes: [cat_doc.hash, tmpl_doc.hash],
            native_skills,
            skills,
            skill_errors,
            global_agents_dir,
            project_agents_dir,
            global_profiles,
            global_archived,
            global_profiles_unreadable,
            unreadable_global_profiles,
            project_profiles,
            project_profiles_unreadable,
            unreadable_project_profiles,
            profile_errors,
            prompts,
            instruction_sources,
            instruction_docs,
        })
    }
}

/// Verify whether `real_folder` belongs to `project_owner` (either verified linked git worktree,
/// exact checkout, or normal subdirectory), or resolve a standalone folder's canonical place.
/// Rejects nested independent git repos and forged `commondir`.
fn verify_project_folder(files: &mut dyn Files, mains: &Mains, project_owner: Option<&(Place, Place)>, real_folder: &Place, is_chat: bool) -> Result<(Option<Place>, bool), Refusal> {
    let Some((owner, main)) = project_owner else {
        // Standalone folder (unregistered project, not a global chat): allow folder-scoped skills
        // without enabling project-owned `.deckhand/agents` / `.deckhand/prompts` (`skills_test.odin:949-960`).
        if is_chat {
            return Ok((None, false));
        }
        let stand = mains.at(files, real_folder).or_else(|| Some(real_folder.clone()));
        return Ok((stand, false));
    };
    let owner_real = files.at(owner, Last::Followed)?.real;

    // Step 1: Verified linked git worktree (works both outside AND nested inside `owner_real`).
    // `git::stands_for` maps a verified linked worktree to a different canonical folder under `main`.
    if let Some(stand) = mains.at(files, real_folder)
        && stand != *real_folder
        && main.way_to(&stand).is_some()
    {
        return Ok((Some(stand), true));
    }

    // Step 2: Reject any nested independent git repository strictly inside `owner_real`
    // (a valid linked worktree of `main` already matched in Step 1).
    let mut cur = Some(real_folder.clone());
    while let Some(dir) = cur {
        if dir == owner_real || owner_real.way_to(&dir).is_none() {
            break;
        }
        if dir.inside(".git").and_then(|g| files.at(&g, Last::Itself).ok()).is_some_and(|f| f.is.is_some()) {
            return Ok((None, false));
        }
        cur = dir.folder();
    }

    // Step 3: Inside the project's own checkout (exact root or normal subdirectory).
    let owner_work = WorksIn::look(files, &owner_real);
    let folder_work = WorksIn::look(files, real_folder);
    if owner_work.is_same(&folder_work)
        && let Some(rel) = owner_real.way_to(real_folder)
    {
        let place = if rel.is_empty() { main.clone() } else { main.inside(rel).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Session folder path is too long."))? };
        return Ok((Some(place), true));
    }

    // Untrusted / nested independent git repo / forged worktree / wrong project -> fail closed (no project access).
    Ok((None, false))
}

fn read_checked_doc(files: &mut dyn Files, at: &Place, native: bool, project_root: Option<&Place>) -> Result<Document, Refusal> {
    let found = files.at(at, Last::Itself)?;
    let is_link = found.is.as_ref().is_some_and(|it| it.kind == Kind::Link);
    let under_link = found.real != *at;
    if !native && (is_link || under_link) || files.is_secret(at) {
        return Err(Refusal::new(ErrorCode::NotReadable, "Expected a regular library file without links."));
    }
    let found = if is_link { files.at(at, Last::Followed)? } else { found };
    if project_root.is_some_and(|root| root.way_to(at).is_some() && root.way_to(&found.real).is_none()) {
        return Err(Refusal::new(ErrorCode::NotReadable, "A project instruction link leads outside the project."));
    }
    let Some(item) = found.is else {
        return Ok(Document { at: at.clone(), text: String::new(), hash: None, written: None, is_link, under_link });
    };
    let real = found.real;
    if item.kind != Kind::File || item.names != 1 || files.is_secret(&real) {
        return Err(Refusal::new(ErrorCode::NotReadable, "Expected a regular library file."));
    }
    let read = files.read_to_remember(&real, real.folder().as_ref(), 1024 * 1024)?;
    if read.is.at != real || read.is.is.names != 1 || read.cut {
        return Err(Refusal::new(ErrorCode::Stale, "A library file changed while reading it."));
    }
    let hash = Some(ledger::Image::of_text(&read.bytes).hash());
    let text = String::from_utf8(read.bytes).map_err(|_| Refusal::new(ErrorCode::BadArguments, "Expected UTF-8 text."))?;
    Ok(Document { at: at.clone(), text, hash, written: Some(Wall::at(read.is.is.written / 1_000_000)), is_link, under_link })
}

fn scan_native_skill_names(files: &mut dyn Files, dirs: &[Place]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for dir in dirs {
        let Ok(found) = files.at(dir, Last::Followed) else { continue };
        if found.is.as_ref().is_none_or(|is| is.kind != Kind::Folder) {
            continue;
        }
        let Ok(listed) = files.list(&found.real, &Reach { entries: LIST_ENTRIES_MAX, depth: 0, enters: &|_| false }) else { continue };
        for entry in listed.entries {
            let Some(name) = entry.way.text() else { continue };
            if name.is_empty() || name.starts_with('.') || entry.is.kind == Kind::File {
                continue;
            }
            if let Some(skill_dir) = entry.way.from(&listed.item.at)
                && let Ok(df) = files.at(&skill_dir, Last::Followed)
                && let Some(md) = df.real.inside("SKILL.md")
                && files.at(&md, Last::Itself).ok().and_then(|f| f.is).is_some()
            {
                names.insert(name.to_owned());
            }
        }
    }
    names
}

#[allow(clippy::too_many_arguments)]
fn gather_managed_skills(
    files: &mut dyn Files,
    skills_dir: &Place,
    home: &Place,
    mains: &Mains,
    harness: &HarnessId,
    who: &For,
    trust: &BTreeMap<SkillId, Trusted>,
    removed_skill_dirs: &BTreeSet<Place>,
    out: &mut Vec<RawSkill>,
    errors: &mut Vec<Omission>,
) -> Result<(), Refusal> {
    let found = files.at(skills_dir, Last::Followed)?;
    if found.is.is_none() {
        return Ok(());
    }
    let listed = files.list(&found.real, &Reach { entries: LIST_ENTRIES_MAX, depth: 0, enters: &|_| false })?;
    let mut entries: Vec<_> = listed.entries.into_iter().filter(|e| e.is.kind == Kind::Folder && e.way.text().is_some_and(head::is_name)).collect();
    entries.sort_by(|a, b| a.way.text().cmp(&b.way.text()));

    for entry in entries.into_iter().take(SKILLS_MAX) {
        let name = entry.way.text().expect("checked").to_owned();
        if DECKHANDS_OWN.contains(&name.as_str()) {
            continue;
        }
        let Ok(id) = name.parse::<SkillId>() else { continue };
        let Some(dir) = entry.way.from(&listed.item.at) else { continue };
        if removed_skill_dirs.contains(&dir) {
            errors.push(Omission { item: format!("skill:{name}"), why: "Removed in ledger".into() });
            continue;
        }
        let Ok(dir_found) = files.at(&dir, Last::Itself) else {
            errors.push(Omission { item: format!("skill:{name}"), why: "Unreadable skill folder".into() });
            continue;
        };
        if dir_found.is.as_ref().is_none_or(|is| is.kind != Kind::Folder) || dir_found.real != dir {
            errors.push(Omission { item: format!("skill:{name}"), why: "Skill folder is a link".into() });
            continue;
        }
        let Some(md_at) = dir.inside("SKILL.md") else { continue };
        let Ok(md_found) = files.at(&md_at, Last::Itself) else { continue };
        if md_found.is.is_none() {
            continue;
        }
        let read = match files.read_to_remember(&md_at, Some(&dir), SKILL_BYTES_MAX) {
            Ok(read) if !read.cut && read.is.is.names == 1 => read,
            _ => {
                errors.push(Omission { item: format!("skill:{name}"), why: "SKILL.md unreadable or link".into() });
                continue;
            }
        };
        let hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
        let Ok(text) = String::from_utf8(read.bytes) else {
            errors.push(Omission { item: format!("skill:{name}"), why: "SKILL.md is not UTF-8".into() });
            continue;
        };
        let mut says = SkillSays::read(&text, home);
        if let Ok(scope) = &mut says.scope {
            scope.look(files, mains);
        }
        // Only read companion assets when the skill is a candidate for this launch (active, or Pi draft) and scope holds!
        let status_candidate = says.status == SkillStatus::Active || (says.status == SkillStatus::Draft && harness.as_str() == "pi");
        let scope_ok = says.scope.as_ref().is_ok_and(|s| s.holds(who));
        let (assets, untrusted_assets) = if status_candidate && scope_ok {
            let verified = load_trusted_assets(files, &dir, &dir, trust.get(&id));
            let has_other = verified.is_none() && dir_has_companion_files(files, &dir);
            (verified, has_other)
        } else {
            (None, false)
        };
        out.push(RawSkill { id, name, at: read.is.at, dir, text: text.into(), hash, says, assets, untrusted_assets });
    }
    Ok(())
}

fn dir_has_companion_files(files: &mut dyn Files, dir: &Place) -> bool {
    let Ok(listed) = files.list(dir, &Reach { entries: 64, depth: 1, enters: &|_| true }) else { return false };
    listed.entries.iter().any(|e| {
        let Some(way) = e.way.text() else { return true };
        let base = way.rsplit('/').next().unwrap_or(way);
        if e.is.kind == Kind::File && !way.contains('/') && way.eq_ignore_ascii_case("SKILL.md") {
            return false;
        }
        !(e.is.kind == Kind::File && (base == ".DS_Store" || base == ".localized" || base.starts_with("._")))
    })
}

#[allow(clippy::too_many_arguments)]
fn gather_profiles_dir(
    files: &mut dyn Files,
    base: &Place,
    sub: &str,
    origin: ProfileOrigin,
    home: &Place,
    mains: &Mains,
    out: &mut BTreeMap<String, RawProfile>,
    archived: Option<&mut BTreeSet<String>>,
    dir_unreadable: &mut bool,
    unreadable_slugs: &mut BTreeSet<String>,
    errors: &mut Vec<Omission>,
) -> Result<Option<Place>, Refusal> {
    let base_found = files.at(base, Last::Followed)?;
    if base_found.is.as_ref().is_none_or(|is| is.kind != Kind::Folder) {
        return Ok(None);
    }
    let Some(agents_dir) = base_found.real.inside(sub) else { return Ok(None) };
    let agents_found = match files.at(&agents_dir, Last::Itself) {
        Ok(f) => f,
        Err(_) => {
            *dir_unreadable = true;
            errors.push(Omission { item: format!("profiles:{sub}"), why: "Agents directory is unreadable".into() });
            return Ok(Some(agents_dir));
        }
    };
    let Some(agents_is) = agents_found.is else { return Ok(Some(agents_dir)) };
    if agents_is.kind != Kind::Folder || agents_found.real != agents_dir {
        *dir_unreadable = true;
        errors.push(Omission { item: format!("profiles:{sub}"), why: "Agents directory is a link".into() });
        return Ok(Some(agents_dir));
    }

    if let Some(archived_set) = archived
        && let Some(arch_dir) = agents_dir.inside(".archived")
    {
        match files.at(&arch_dir, Last::Itself) {
            Ok(af) if af.is.is_none() => {}
            Ok(af) if af.is.as_ref().is_some_and(|is| is.kind == Kind::Folder) && af.real == arch_dir => {
                match files.list(&arch_dir, &Reach { entries: LIST_ENTRIES_MAX, depth: 0, enters: &|_| false }) {
                    Ok(listed) if listed.inside == Inside::All => {
                        for entry in listed.entries {
                            if let Some(stem) = entry.way.text().and_then(|n| n.strip_suffix(".md")).filter(|n| head::is_name(n)) {
                                if entry.is.kind == Kind::File && entry.is.names == 1 {
                                    archived_set.insert(stem.to_owned());
                                } else {
                                    unreadable_slugs.insert(stem.to_owned());
                                }
                            }
                        }
                    }
                    _ => {
                        *dir_unreadable = true;
                        errors.push(Omission { item: format!("profiles:{sub}/.archived"), why: "Archived profiles directory is unreadable".into() });
                    }
                }
            }
            _ => {
                *dir_unreadable = true;
                errors.push(Omission { item: format!("profiles:{sub}/.archived"), why: "Archived profiles directory is unsafe".into() });
            }
        }
    }

    let listed = match files.list(&agents_dir, &Reach { entries: LIST_ENTRIES_MAX, depth: 0, enters: &|_| false }) {
        Ok(listed) if listed.inside == Inside::All => listed,
        _ => {
            *dir_unreadable = true;
            errors.push(Omission { item: format!("profiles:{sub}"), why: "Agents directory cannot be listed completely".into() });
            return Ok(Some(agents_dir));
        }
    };
    let mut entries: Vec<_> = listed
        .entries
        .into_iter()
        .filter_map(|e| {
            let stem = e.way.text()?.strip_suffix(".md")?.to_owned();
            head::is_name(&stem).then_some((stem, e))
        })
        .collect();
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut custom_count = 0usize;
    for (stem, entry) in entries {
        let is_builtin = origin == ProfileOrigin::Global && role(&stem).is_some();
        if origin == ProfileOrigin::Project && role(&stem).is_some() {
            // Project profiles NEVER override built-in roles.
            continue;
        }
        if !is_builtin {
            if custom_count >= PROFILES_MAX {
                *dir_unreadable = true;
                break;
            }
            custom_count += 1;
        }
        if entry.is.kind != Kind::File || entry.is.names != 1 {
            unreadable_slugs.insert(stem.clone());
            errors.push(Omission { item: format!("profile:{stem}"), why: "Profile unreadable or link".into() });
            continue;
        }
        let Some(at) = entry.way.from(&agents_dir) else {
            unreadable_slugs.insert(stem.clone());
            continue;
        };
        let read = match files.read_to_remember(&at, Some(&agents_dir), PROFILE_READ_MAX) {
            Ok(read) if !read.cut && read.is.is.names == 1 => read,
            _ => {
                unreadable_slugs.insert(stem.clone());
                errors.push(Omission { item: format!("profile:{stem}"), why: "Profile unreadable or link".into() });
                continue;
            }
        };
        let Ok(text) = String::from_utf8(read.bytes) else {
            unreadable_slugs.insert(stem.clone());
            errors.push(Omission { item: format!("profile:{stem}"), why: "Profile is not UTF-8".into() });
            continue;
        };
        let effective: &str = role(&stem).filter(|r| origin == ProfileOrigin::Global && !r.edited(&text)).map_or(&*text, |r| r.text);
        let eff_hash = Sha256(sha2::Sha256::digest(effective.as_bytes()).into());
        let mut says = ProfileSays::read(effective, &stem, home);
        if let Ok(scope) = &mut says.scope {
            scope.look(files, mains);
        }
        out.insert(stem.clone(), RawProfile { name: stem, origin, at: read.is.at, text: effective.into(), hash: eff_hash, says });
    }
    Ok(Some(agents_dir))
}

fn gather_prompts_dir(files: &mut dyn Files, dir: &Place, project: Option<ProjectId>, native: Option<&HarnessId>, out: &mut Vec<RawPrompt>) -> Result<(), Refusal> {
    let found = files.at(dir, Last::Itself)?;
    let Some(item) = found.is else { return Ok(()) };
    if native.is_some() && (found.real != *dir || item.kind == Kind::Link) {
        return Ok(());
    }
    if found.real != *dir || item.kind != Kind::Folder {
        return Err(Refusal::new(ErrorCode::NotReadable, "Unsafe prompt folder."));
    }
    let listed = files.list(dir, &Reach { entries: 1024, depth: 0, enters: &|_| false })?;
    if listed.item.at != *dir || listed.inside != Inside::All {
        return Err(Refusal::new(ErrorCode::NotReadable, "Cannot list this prompt folder completely."));
    }
    let mut entries = listed.entries;
    entries.sort_by(|a, b| a.way.text().cmp(&b.way.text()));
    for e in entries {
        if out.len() >= PROMPTS_MAX {
            break;
        }
        let Some(name) = e.way.text().and_then(|n| n.strip_suffix(".md")).filter(|n| head::is_name(n)) else { continue };
        let Some(at) = dir.inside(&format!("{name}.md")) else { continue };
        if e.is.kind != Kind::File || e.is.names != 1 || e.is.size > PROMPT_BYTES_MAX as u64 || files.is_secret(&at) {
            continue;
        }
        let Ok(read) = files.read_to_remember(&at, Some(dir), PROMPT_BYTES_MAX) else { continue };
        if read.cut || read.is.is.names != 1 {
            continue;
        }
        let hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
        let Ok(text) = String::from_utf8(read.bytes) else { continue };
        out.push(RawPrompt { name: name.to_owned(), at: read.is.at, project, native: native.cloned(), text, hash });
    }
    Ok(())
}

fn gather_instructions(
    files: &mut dyn Files,
    instructions_dir: Option<&Place>,
    harness: &HarnessId,
    project_folder: Option<&Place>,
    own_instruction_dirs: &[Place],
) -> Result<(Option<SessionSources>, Documents), Refusal> {
    let Some(inst_dir) = instructions_dir else {
        return Ok((None, Documents::new()));
    };
    let sources = instructions::session_sources_for(inst_dir, harness, project_folder, own_instruction_dirs)?;
    let mut docs = Documents::new();
    for at in &sources.managed_paths {
        if !docs.contains_key(at) {
            docs.insert(at.clone(), read_checked_doc(files, at, false, project_folder)?);
        }
    }
    for at in &sources.native_paths {
        if !docs.contains_key(at) {
            docs.insert(at.clone(), read_checked_doc(files, at, true, project_folder)?);
        }
    }
    Ok((Some(sources), docs))
}

/// Build `For` directly from verified `(harness, place, model)`, matching `scope::For::new` (including Pi + Antigravity model).
fn build_for(harness: &HarnessId, place: Option<Place>, runs_on: Option<&Line>) -> For {
    let provider = runs_on.and_then(|it| it.as_str().trim().split_once('/')).map(|(p, _)| p.to_ascii_lowercase());
    let is_agy = provider.is_some_and(|p| p == "antigravity" || p.starts_with("antigravity-"));
    let also = (harness.as_str() == "pi" && is_agy).then(|| head::harness("antigravity")).flatten();
    For { harnesses: std::iter::once(harness.clone()).chain(also).collect(), place, model: runs_on.cloned() }
}

// ---- Step 2: Resolve ONE Given snapshot ----

/// Resolve one [`Given`] delivery snapshot from `gathered` under live core trust and ledger invariants.
pub fn resolve_given(model: &Model, req: &GiveRequest, gathered: &GatheredGive) -> Result<Given, Refusal> {
    let harness = supported_harness(&req.harness)?;
    if harness != gathered.harness || gathered.request != *req {
        return Err(Refusal::new(ErrorCode::Stale, "Launch request changed during library preparation."));
    }
    if gathered.model_revision != current_revision(model) || gathered.folders_snapshot != model[Library].folders.get(&()).cloned() || project_snapshot(model, req.project)? != gathered.project_snapshot
    {
        return Err(Refusal::new(ErrorCode::Stale, "Library or workspace state changed during launch preparation."));
    }

    // Config files under an open ledger change MUST block delivery (fail closed).
    let cat_paths = catalog_paths(model)?;
    let mut config_paths = vec![cat_paths[0].clone(), cat_paths[1].clone()];
    if let Some(src) = &gathered.instruction_sources {
        config_paths.extend(src.managed_paths.iter().cloned());
    }
    for path in &config_paths {
        if ledger::is_open(model, path) {
            return Err(Refusal::new(ErrorCode::NotNow, "A library configuration file is being changed. Try again."));
        }
    }

    let scope = GiveScope {
        project: if gathered.project_trusted { req.project } else { None },
        place: gathered.verified_place.clone(),
        folder: gathered.real_folder.clone(),
        account: req.account.clone(),
        pi_home: req.pi_home.clone(),
        harness: harness.clone(),
        model: req.model.clone(),
        is_atlas: req.is_atlas,
        is_chat: req.is_chat,
        shared_profile: req.shared_profile,
    };
    let scope_key = scope.key();
    let tool_place = scope.tool_place();
    let who = build_for(&harness, scope.place.clone(), req.model.as_ref());
    let managed_only = gathered.catalog.policy(&tool_place, Some(&harness));
    if managed_only.on
        && let Some(code) = req.mcp_problem
    {
        return Err(Refusal::new(code, "Cannot isolate the MCP servers of this account for a managed-only launch."));
    }
    let removed_skills: BTreeSet<&Place> = ledger::removed_folders(model, LedgerKind::Skill).collect();

    let mut rows_map: BTreeMap<Line, ToolRow> = BTreeMap::new();
    let mut active_hashes: BTreeMap<Line, (Option<Sha256>, Option<Sha256>)> = BTreeMap::new();
    let mut expected_trust: BTreeMap<SkillId, Option<Trusted>> = BTreeMap::new();
    let mut skills = Vec::new();
    let mut off_tool_ids = Vec::new();
    let mut omitted = gathered.skill_errors.clone();
    omitted.extend(gathered.profile_errors.clone());

    // 1. Resolve skills through the ONE shared `resolve_tool`.
    for raw in &gathered.skills {
        if raw.says.status == SkillStatus::Archived {
            continue;
        }
        let is_held = ledger::is_open(model, &raw.at) || ledger::is_open(model, &raw.dir) || removed_skills.contains(&raw.dir);
        let scope_res = raw.says.scope.as_ref();
        let is_project_scoped = scope_res.is_ok_and(|s| !s.folders.is_empty());
        expected_trust.insert(raw.id.clone(), model[Library].skill_trust.get(&raw.id).cloned());

        // Pi explicit drafts bypass discovery mounts and catalog `active` restriction, still respecting scope + ledger holds!
        if raw.says.status == SkillStatus::Draft {
            let mut def = ToolDef::new("skill", &raw.name, "skills", if raw.says.by_agent { "agent" } else { "user" });
            def.locked = raw.says.locked;
            def.version = Some(Line::cleaned(&raw.says.version.to_string()));
            if let Ok(sc) = scope_res {
                def.harnesses.clone_from(&sc.harnesses);
            }
            def.restricted = Some("Not an available active skill");
            let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
            rows_map.insert(row.tool.clone(), row);

            if harness.as_str() == "pi"
                && !is_held
                && scope_res.is_ok_and(|s| s.holds(&who))
                && let Some(g) = build_given_skill(model, raw, is_project_scoped, true, &mut omitted)
            {
                skills.push(g);
            }
            continue;
        }

        let mut def = ToolDef::new("skill", &raw.name, "skills", if raw.says.by_agent { "agent" } else { "user" });
        def.locked = raw.says.locked;
        def.version = Some(Line::cleaned(&raw.says.version.to_string()));
        if let Ok(sc) = scope_res {
            def.harnesses.clone_from(&sc.harnesses);
            if !sc.holds(&who) {
                def.restricted = Some("Outside the project or model scope");
            }
        } else {
            def.restricted = Some("Invalid scope");
        }
        if raw.says.status != SkillStatus::Active || is_held {
            def.restricted = Some("Not an available active skill");
        }
        if req.shared_profile && is_project_scoped {
            def.restricted = Some("Shared profile delivers global skills only");
        }
        if super::pi_native_skills_active(&harness, &managed_only, req.is_atlas) && gathered.native_skills.contains(&raw.name) {
            def.restricted = Some("The harness has its own skill");
        }

        let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
        let on = row.on;
        let configured = row.state == ToolState::Configured;
        let tool_id = row.tool.clone();
        rows_map.insert(tool_id.clone(), row);

        if is_held {
            omitted.push(Omission { item: format!("skill:{}", raw.name), why: "Held by an in-progress ledger change".into() });
        } else if !on {
            // Only explicitly disabled in-scope tools enter `off_tool_ids` (never leak foreign-project skill IDs!).
            if configured {
                off_tool_ids.push(tool_id);
            }
        } else if let Some(g) = build_given_skill(model, raw, is_project_scoped, false, &mut omitted) {
            let asset_hash = g.assets.as_ref().map(|a| a.hash);
            active_hashes.insert(tool_id, (Some(raw.hash), asset_hash));
            skills.push(g);
        }
    }

    let enabled_skill_names: BTreeSet<String> = skills.iter().filter(|s| !s.explicit_only).map(|s| s.name.clone()).collect();

    // 2. Resolve profiles: built-in roles first, then sorted custom slugs (project overrides global custom, never built-in).
    //    Authoritative withholding: an unreadable, symlinked, or ledger-held global built-in override or project
    //    custom override NEVER falls back to the shipped/global writer!
    let mut profiles = Vec::new();
    for builtin in ROLES.iter() {
        let raw = gathered.global_profiles.get(builtin.name);
        let is_held = profile_dir_held(model, gathered.global_agents_dir.as_ref(), raw, builtin.name);
        let is_unreadable = gathered.global_profiles_unreadable || gathered.unreadable_global_profiles.contains(builtin.name);

        if raw.is_none() && !is_held && !is_unreadable && (!builtin.is_on || gathered.global_archived.contains(builtin.name)) {
            continue;
        }
        let scope_res = raw.map(|r| r.says.scope.as_ref());
        let is_project_scoped = scope_res.is_some_and(|res| res.as_ref().is_ok_and(|s| !s.folders.is_empty()));

        let mut def = ToolDef::new("subagent", builtin.name, "subagents", "deckhand");
        match scope_res {
            Some(Ok(sc)) => {
                def.harnesses.clone_from(&sc.harnesses);
                if !sc.holds(&who) {
                    def.restricted = Some("Outside project scope");
                }
            }
            Some(Err(_)) => {
                def.restricted = Some("Invalid scope");
            }
            None => {}
        }
        if is_held || is_unreadable {
            def.restricted = Some("Profile unavailable");
        }
        if req.shared_profile && is_project_scoped {
            def.restricted = Some("Shared profile delivers global profiles only");
        }
        let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
        let on = row.on;
        let configured = row.state == ToolState::Configured;
        let tool_id = row.tool.clone();
        rows_map.insert(tool_id.clone(), row);
        if is_held || is_unreadable {
            omitted.push(Omission { item: format!("subagent:{}", builtin.name), why: "Profile is held or unreadable; withheld rather than falling back".into() });
        } else if !on {
            if configured {
                off_tool_ids.push(tool_id);
            }
        } else {
            let built = build_builtin_profile(builtin, raw, is_project_scoped, &enabled_skill_names);
            active_hashes.insert(tool_id, (Some(built.source_hash), None));
            profiles.push(built);
        }
    }

    // Custom profiles: match `list::for_owner` and `list/catalog/resolve.rs`:
    // - A held, unreadable, or invalid-scope project override (or unreadable project agents dir) blocks global fallback.
    // - A valid, readable, unheld project override whose `Scope::holds(&who)` is true takes precedence over global.
    // - A valid, readable, unheld project override whose `Scope::holds(&who)` is false falls through to global.
    let mut custom_slugs: BTreeSet<&str> = gathered.global_profiles.keys().filter(|k| role(k).is_none()).map(String::as_str).collect();
    custom_slugs.extend(gathered.project_profiles.keys().filter(|k| role(k).is_none()).map(String::as_str));
    custom_slugs.extend(gathered.unreadable_global_profiles.iter().filter(|k| role(k).is_none()).map(String::as_str));
    custom_slugs.extend(gathered.unreadable_project_profiles.iter().filter(|k| role(k).is_none()).map(String::as_str));

    for slug in custom_slugs {
        let proj_raw = gathered.project_profiles.get(slug);
        let glob_raw = gathered.global_profiles.get(slug);
        let proj_held = profile_dir_held(model, gathered.project_agents_dir.as_ref(), proj_raw, slug);
        let proj_unreadable = gathered.project_profiles_unreadable || gathered.unreadable_project_profiles.contains(slug);
        let proj_invalid_or_unavailable = proj_unreadable || proj_held || proj_raw.is_some_and(|r| r.says.scope.is_err());
        let proj_matches = proj_raw.is_some_and(|r| !proj_unreadable && !proj_held && r.says.scope.as_ref().is_ok_and(|s| s.holds(&who)));
        let proj_blocks_global = proj_invalid_or_unavailable || proj_matches;

        let glob_held = profile_dir_held(model, gathered.global_agents_dir.as_ref(), glob_raw, slug);
        let glob_unreadable = gathered.global_profiles_unreadable || gathered.unreadable_global_profiles.contains(slug);

        // Record global definition row if present.
        if let Some(raw) = glob_raw {
            let is_project_scoped = raw.says.scope.as_ref().is_ok_and(|s| !s.folders.is_empty());
            let mut def = ToolDef::new("subagent", slug, "subagents", "user");
            match &raw.says.scope {
                Ok(sc) => {
                    def.harnesses.clone_from(&sc.harnesses);
                    if !sc.holds(&who) {
                        def.restricted = Some("Outside project scope");
                    }
                }
                Err(_) => def.restricted = Some("Invalid scope"),
            }
            if glob_held || glob_unreadable {
                def.restricted = Some("Profile unavailable");
            }
            if req.shared_profile && is_project_scoped {
                def.restricted = Some("Shared profile delivers global profiles only");
            }
            if proj_blocks_global {
                def.restricted = Some(if proj_invalid_or_unavailable { "Profile unavailable" } else { "Project profile takes precedence" });
            }
            let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
            let on = row.on;
            let configured = row.state == ToolState::Configured;
            let tool_id = row.tool.clone();
            rows_map.insert(tool_id.clone(), row);
            if glob_held || glob_unreadable {
                omitted.push(Omission { item: format!("subagent:{slug}"), why: "Profile is held or unreadable".into() });
            } else if !on {
                if configured && !proj_blocks_global {
                    off_tool_ids.push(tool_id);
                }
            } else if let Some(p) = build_custom_profile(raw, is_project_scoped, &enabled_skill_names) {
                active_hashes.insert(tool_id, (Some(p.source_hash), None));
                profiles.push(p);
            }
        }

        // Record project definition row if present.
        if let Some(raw) = proj_raw {
            let mut def = ToolDef::new("profile:project", slug, "subagents", "user");
            def.project = scope.project;
            match &raw.says.scope {
                Ok(sc) => {
                    def.harnesses.clone_from(&sc.harnesses);
                    if !sc.holds(&who) {
                        def.restricted = Some("Outside project scope");
                    }
                }
                Err(_) => def.restricted = Some("Invalid scope"),
            }
            if proj_held || proj_unreadable {
                def.restricted = Some("Profile unavailable");
            }
            let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
            let on = row.on;
            let configured = row.state == ToolState::Configured;
            let tool_id = row.tool.clone();
            rows_map.insert(tool_id.clone(), row);
            if proj_held || proj_unreadable {
                omitted.push(Omission { item: format!("profile:project:{slug}"), why: "Project profile is held or unreadable".into() });
            } else if !on {
                if configured {
                    off_tool_ids.push(tool_id);
                }
            } else if let Some(p) = build_custom_profile(raw, true, &enabled_skill_names) {
                active_hashes.insert(tool_id, (Some(p.source_hash), None));
                profiles.push(p);
            }
        }
    }

    // 3. Resolve prompts (managed global/project + bundled Pi prompts with global/project replacement rules).
    let mut prompts = Vec::new();
    let mut suppressed_bundled_prompts = Vec::new();
    // Order: global managed first, then project managed (project overrides global name if active).
    let mut managed_by_name: BTreeMap<String, (&RawPrompt, bool)> = BTreeMap::new();
    for raw in &gathered.prompts {
        let is_held = ledger::is_open(model, &raw.at);
        let mut def = if let Some(h) = &raw.native {
            let mut d = ToolDef::new(&format!("prompt:{h}"), &raw.name, "prompts", h.as_str());
            d.harnesses.push(h.clone());
            d.external = true;
            d
        } else {
            let mut d = ToolDef::new("prompt", &raw.name, "prompts", "user");
            d.harnesses = ["pi", "claude"].into_iter().filter_map(head::harness).collect();
            d
        };
        def.project = raw.project;
        if is_held {
            def.restricted = Some("The prompt is being changed");
        }
        let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
        let on = row.on;
        let configured = row.state == ToolState::Configured;
        let tool_id = row.tool.clone();
        rows_map.insert(tool_id.clone(), row);
        if is_held {
            omitted.push(Omission { item: format!("prompt:{}", raw.name), why: "Held by an in-progress ledger change".into() });
        } else if raw.native.is_none() {
            if on {
                active_hashes.insert(tool_id, (Some(raw.hash), None));
                managed_by_name.insert(raw.name.clone(), (raw, raw.project.is_none()));
            } else if configured {
                off_tool_ids.push(tool_id);
            }
        }
    }
    for (name, (raw, _)) in &managed_by_name {
        prompts.push(GivenPrompt { name: name.clone(), is_bundled: false, project: raw.project, source_at: Some(raw.at.clone()), text: raw.text.clone(), hash: raw.hash });
    }
    for (name, body) in BUNDLED_PROMPTS {
        let has_global_replacement = gathered.prompts.iter().any(|p| p.name == name && p.project.is_none() && p.native.is_none());
        if has_global_replacement {
            if harness.as_str() == "pi" {
                suppressed_bundled_prompts.push((*name).to_owned());
            }
            continue;
        }
        let mut def = ToolDef::new("prompt:pi", name, "prompts", "deckhand");
        def.harnesses.push(head::harness("pi").expect("pi"));
        if rows_map.get(&Line::cleaned(&format!("prompt:{name}"))).is_some_and(|r| r.on) {
            def.restricted = Some("An active project prompt replaces this one");
        }
        let row = resolve_tool(&gathered.catalog, def, &who, &tool_place);
        let on = row.on;
        let tool_id = row.tool.clone();
        rows_map.entry(tool_id.clone()).or_insert(row);
        if !on {
            if harness.as_str() == "pi" {
                off_tool_ids.push(tool_id);
            }
        } else if harness.as_str() == "pi" {
            let hash = Sha256(sha2::Sha256::digest(body.as_bytes()).into());
            active_hashes.insert(tool_id, (Some(hash), None));
            prompts.push(GivenPrompt { name: (*name).to_owned(), is_bundled: true, project: None, source_at: None, text: (*body).to_owned(), hash });
        }
    }

    // 4. Resolve instructions from the exact same `instructions::resolve_session` (redacted, deduplicated, 16 KiB fair-share).
    let instructions = match &gathered.instruction_sources {
        Some(src) => {
            let resolved: SessionInstructions = instructions::resolve_session(src, &gathered.instruction_docs, &harness)?;
            GivenInstructions { text: resolved.text, digest: resolved.digest, cut: resolved.cut, managed_paths: src.managed_paths.clone() }
        }
        None => GivenInstructions { text: String::new(), digest: ledger::Image::of_text(&[]).hash(), cut: false, managed_paths: vec![] },
    };

    let mut tools: Vec<ToolRow> = rows_map.into_values().collect();
    let sel_digest = selection_digest(&tools, &managed_only, Some(&harness), &active_hashes);
    apply_runtime_state(model, &Caller::Core {}, &tool_place, Some(&harness), scope.account.as_ref(), sel_digest, &mut tools);

    let input_revision = compute_input_revision(gathered, &instructions);
    let digest = compute_given_digest(scope_key, sel_digest, input_revision, &skills, &profiles, &prompts, &instructions);

    Ok(Given {
        boot: boot_tag(model)?,
        scope,
        scope_key,
        input_revision,
        selection_digest: sel_digest,
        digest,
        managed_only,
        tools,
        skills,
        profiles,
        prompts,
        suppressed_bundled_prompts,
        instructions,
        off_tool_ids,
        omitted,
        request: gathered.request.clone(),
        model_revision: gathered.model_revision,
        folders_snapshot: gathered.folders_snapshot.clone(),
        project_snapshot: gathered.project_snapshot.clone(),
        expected_trust,
    })
}

fn build_given_skill(model: &Model, raw: &RawSkill, is_project_scoped: bool, explicit_only: bool, omitted: &mut Vec<Omission>) -> Option<GivenSkill> {
    let head = Head::read(&raw.text, Of::Skill).ok()?;
    let keep_extra = !raw.says.by_agent;
    let export_markdown = head.export_skill_markdown(&raw.name, &raw.says.description, keep_extra);

    // Recheck stored trust in current model state so a revoked/updated trust while worker ran NEVER exports stale assets!
    let live_trusted = model[Library].skill_trust.get(&raw.id);
    let assets = raw.assets.as_ref().filter(|verified| live_trusted.is_some_and(|t| t.hash == verified.hash && t.count == verified.count)).cloned();
    if assets.is_none() && (raw.untrusted_assets || raw.assets.is_some()) {
        omitted.push(Omission { item: format!("skill:{}:assets", raw.name), why: "Companion files untrusted or changed; exporting SKILL.md alone".into() });
    }
    let uses = model[Library].skill_uses.get(&raw.id).map_or(0, |u| u.count);
    Some(GivenSkill {
        id: raw.id.clone(),
        name: raw.name.clone(),
        description: raw.says.description.clone(),
        by_agent: raw.says.by_agent,
        pinned: raw.says.pinned,
        uses,
        is_project_scoped,
        explicit_only,
        source_at: raw.at.clone(),
        source_dir: raw.dir.clone(),
        source_hash: raw.hash,
        export_markdown,
        assets,
    })
}

fn build_builtin_profile(builtin: &'static profile::Role, raw: Option<&RawProfile>, is_project_scoped: bool, enabled_skills: &BTreeSet<String>) -> GivenProfile {
    let fallback_desc = builtin.fields.description.as_ref().map_or("", Line::as_str);
    let default_head = Head::read(builtin.text, Of::Profile).expect("shipped profile");
    let default_body = sanitize_body(default_head.body(), PROFILE_BYTES_MAX);
    let default_hash = Sha256(sha2::Sha256::digest(builtin.text.as_bytes()).into());

    // If user file exists and has NO lint problems, use it; if it has non-scope problems, keep shipped default for staged exports
    // (`subagent_export.odin:560-568,593-604`) while preserving `read-only` if mode was invalid.
    let use_override = raw.filter(|r| r.says.problems.is_empty());
    let (fields, raw_text, body, isolation, permission_mode, source_at, source_hash) = if let Some(r) = use_override {
        let fields = profile::fields(builtin.name, Some(&r.says));
        let head = Head::read(&r.text, Of::Profile).ok();
        let parsed_body = head.as_ref().map_or("", Head::body);
        let clean_body = sanitize_body(parsed_body, PROFILE_BYTES_MAX);
        let eff_body = if clean_body.is_empty() { default_body } else { clean_body };
        let (iso, perm) = head.as_ref().map_or((None, None), Head::profile_extra_fields);
        (fields, r.text.to_string(), eff_body, iso, perm, Some(r.at.clone()), r.hash)
    } else {
        // When user file had a bad mode or lint error, `raw.says` already clamped mode to `read-only`
        // (never widen to writer or inherit broader shipped tools/MCPs!).
        let mut fields = builtin.fields.clone();
        if raw.is_some_and(|r| r.says.only_reads()) {
            fields.mode = Some(Line::cleaned(head::READS));
            fields.tools = None;
            fields.mcp_servers = None;
        }
        (fields, builtin.text.to_owned(), default_body, None, None, raw.map(|r| r.at.clone()), raw.map_or(default_hash, |r| r.hash))
    };

    profile_from_fields(builtin.name, true, ProfileOrigin::Global, is_project_scoped, true, &fields, fallback_desc, body, raw_text, isolation, permission_mode, source_at, source_hash, enabled_skills)
}

fn build_custom_profile(raw: &RawProfile, is_project_scoped: bool, enabled_skills: &BTreeSet<String>) -> Option<GivenProfile> {
    let head = Head::read(&raw.text, Of::Profile).ok();
    let body = sanitize_body(head.as_ref().map_or(&raw.text, Head::body), PROFILE_BYTES_MAX);
    // Custom profile with lint errors or empty body is gated out of staged exports (`subagent_export.odin:548-551`).
    let staged_eligible = raw.says.problems.is_empty() && !body.is_empty();
    let (iso, perm) = head.as_ref().map_or((None, None), Head::profile_extra_fields);
    let fallback_desc = format!("Custom subagent: {}", raw.name);
    Some(profile_from_fields(
        &raw.name,
        false,
        raw.origin,
        is_project_scoped,
        staged_eligible,
        &raw.says.fields,
        &fallback_desc,
        body,
        raw.text.to_string(),
        iso,
        perm,
        Some(raw.at.clone()),
        raw.hash,
        enabled_skills,
    ))
}

#[allow(clippy::too_many_arguments)]
fn profile_from_fields(
    slug: &str,
    is_builtin: bool,
    origin: ProfileOrigin,
    is_project_scoped: bool,
    staged_eligible: bool,
    fields: &deckhand_protocol::command::library::ProfileFields,
    fallback_desc: &str,
    body: String,
    raw_text: String,
    isolation: Option<String>,
    permission_mode: Option<String>,
    source_at: Option<Place>,
    source_hash: Sha256,
    enabled_skills: &BTreeSet<String>,
) -> GivenProfile {
    let mode = fields.mode.as_ref().map_or(head::WRITES, Line::as_str).to_owned();
    let read_only = mode == head::READS;
    let tools = match &fields.tools {
        Some(OrAll::This(list)) => list.tools.as_slice().iter().map(|t| t.as_str().to_owned()).collect(),
        _ => vec![],
    };
    let without_tools = fields.without_tools.as_deref().unwrap_or(&[]).iter().map(|t| t.as_str().to_owned()).collect();
    let fallback_models = fields.fallback_models.as_deref().unwrap_or(&[]).iter().map(|m| sanitize_scalar(m.as_str())).filter(|m| !m.is_empty()).collect();
    let skills: Vec<String> = fields.skills.as_deref().unwrap_or(&[]).iter().map(|s| s.local.as_str()).filter(|s| head::is_name(s) && enabled_skills.contains(*s)).map(str::to_owned).collect();
    GivenProfile {
        role: slug.to_owned(),
        is_builtin,
        origin,
        is_project_scoped,
        staged_eligible,
        description: sanitize_description(fields.description.as_ref().map_or("", Line::as_str), fallback_desc),
        mode,
        read_only,
        model: fields.model.as_ref().map(|m| sanitize_scalar(m.as_str())).filter(|m| !m.is_empty()),
        thinking: fields.thinking.as_ref().map(|t| t.as_str().to_owned()),
        fallback_models,
        tools,
        without_tools,
        skills,
        mcp_servers: fields.mcp_servers.clone(),
        isolation,
        permission_mode,
        body,
        raw_text,
        source_at,
        source_hash,
    }
}

fn compute_input_revision(gathered: &GatheredGive, instructions: &GivenInstructions) -> Sha256 {
    let mut h = sha2::Sha256::new();
    h.update(REVISION_DOMAIN);
    for cat_hash in gathered.catalog_hashes {
        match cat_hash {
            Some(d) => {
                h.update([1u8]);
                h.update(d.0);
            }
            None => h.update([0u8]),
        }
    }
    for s in &gathered.skills {
        h.update(s.name.as_bytes());
        h.update([0]);
        h.update(s.hash.0);
        if let Some(a) = &s.assets {
            h.update([1u8]);
            h.update(a.hash.0);
        } else {
            h.update([0u8]);
        }
    }
    for (name, p) in gathered.global_profiles.iter().chain(&gathered.project_profiles) {
        h.update([match p.origin {
            ProfileOrigin::Global => 0u8,
            ProfileOrigin::Project => 1u8,
        }]);
        h.update(name.as_bytes());
        h.update([0]);
        h.update(p.hash.0);
    }
    h.update([u8::from(gathered.global_profiles_unreadable), u8::from(gathered.project_profiles_unreadable)]);
    for slug in gathered.unreadable_global_profiles.iter().chain(&gathered.unreadable_project_profiles) {
        h.update(slug.as_bytes());
        h.update([0]);
    }
    for p in &gathered.prompts {
        h.update(p.name.as_bytes());
        h.update([0]);
        h.update(p.hash.0);
    }
    h.update(instructions.digest.0);
    Sha256(h.finalize().into())
}

fn compute_given_digest(
    scope_key: Sha256,
    selection_digest: Sha256,
    input_revision: Sha256,
    skills: &[GivenSkill],
    profiles: &[GivenProfile],
    prompts: &[GivenPrompt],
    instructions: &GivenInstructions,
) -> Sha256 {
    let mut h = sha2::Sha256::new();
    h.update(GIVEN_DOMAIN);
    h.update(scope_key.0);
    h.update(selection_digest.0);
    h.update(input_revision.0);
    h.update((skills.len() as u64).to_be_bytes());
    for s in skills {
        h.update(s.name.as_bytes());
        h.update([u8::from(s.explicit_only)]);
        h.update(sha2::Sha256::digest(s.export_markdown.as_bytes()));
        if let Some(a) = &s.assets {
            h.update([1u8]);
            h.update(a.hash.0);
        } else {
            h.update([0u8]);
        }
    }
    h.update((profiles.len() as u64).to_be_bytes());
    for p in profiles {
        h.update(p.role.as_bytes());
        h.update([
            match p.origin {
                ProfileOrigin::Global => 0u8,
                ProfileOrigin::Project => 1u8,
            },
            u8::from(p.staged_eligible),
            u8::from(p.read_only),
        ]);
        h.update(p.source_hash.0);
    }
    h.update((prompts.len() as u64).to_be_bytes());
    for p in prompts {
        h.update(p.name.as_bytes());
        h.update([u8::from(p.is_bundled)]);
        h.update(p.hash.0);
    }
    h.update(instructions.digest.0);
    Sha256(h.finalize().into())
}

pub(super) fn compute_delivery_digest(given_digest: Sha256, tree_hash: Sha256, emitted_tools: &BTreeSet<Line>) -> Sha256 {
    let mut h = sha2::Sha256::new();
    h.update(DELIVERY_DOMAIN);
    h.update(given_digest.0);
    h.update(tree_hash.0);
    h.update((emitted_tools.len() as u64).to_be_bytes());
    for tool in emitted_tools {
        h.update((tool.as_str().len() as u64).to_be_bytes());
        h.update(tool.as_str().as_bytes());
    }
    Sha256(h.finalize().into())
}

// ---- Step 3: Pure per-harness exporter dispatch ----

/// Pure exporter: turns one [`Given`] into harness-specific files, argv and env with ZERO disk I/O.
pub fn export_given(given: &Given, data_dir: &Place, req: &GiveRequest) -> Result<ExportPlan, Refusal> {
    if given.request != *req {
        return Err(Refusal::new(ErrorCode::Stale, "Launch request does not match resolved Given snapshot."));
    }
    let harness = &given.scope.harness;
    let base_root = stage_harness_root(data_dir, harness)?;

    // Pass 1: compute files (file contents never embed stage_dir) to derive the content+scope-addressed `stage_key`.
    let draft = dispatch_export(given, &base_root, req)?;
    let mut files = draft.files;
    files.sort_by(|a, b| a.rel.cmp(&b.rel));
    if files.len() > STAGE_FILES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "Too many library files to stage for one session."));
    }
    for pair in files.windows(2) {
        if pair[0].rel == pair[1].rel {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("Duplicate staged export path: {}", pair[0].rel)));
        }
    }
    let tree_hash = hash_export_files(&files);
    let stage_key = compute_stage_key(&given.boot, given.scope_key, tree_hash);
    let stage_dir = base_root.inside(&stage_key).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Staged directory path is too long."))?;

    // Pass 2: render final argv, env and Codex catalog referencing the exact content+scope-addressed `stage_dir`.
    let final_out = dispatch_export(given, &stage_dir, req)?;
    let delivery_digest = compute_delivery_digest(given.digest, tree_hash, &final_out.emitted_tools);
    Ok(ExportPlan {
        harness: harness.clone(),
        data_dir: data_dir.clone(),
        stage_key,
        stage_dir,
        tree_hash,
        files,
        args: final_out.args,
        env: final_out.env,
        codex_skills_catalog: final_out.codex_skills_catalog,
        emitted_tools: final_out.emitted_tools,
        delivery_digest,
        request: given.request.clone(),
        scope_key: given.scope_key,
        given_digest: given.digest,
        input_revision: given.input_revision,
    })
}

/// Pure single-profile preview renderer for any of the five harnesses (`subagent_export.odin:1551-1591`).
pub fn preview_profile_export(harness: &HarnessId, profile: &GivenProfile) -> String {
    let h = head::harness(harness.as_str()).unwrap_or_else(|| harness.clone());
    if h.as_str() == "pi" {
        return pi::render_profile(profile);
    }
    if !profile.staged_eligible {
        return format!("# Not exported for {} (invalid frontmatter or empty prompt body)", h);
    }
    match h.as_str() {
        "claude" => claude::render_profile(profile),
        "codex" => codex::render_profile(profile),
        "antigravity" => antigravity::render_profile(profile),
        "copilot" => copilot::render_profile(profile),
        _ => pi::render_profile(profile),
    }
}

fn dispatch_export(given: &Given, stage_dir: &Place, req: &GiveRequest) -> Result<ExportOutput, Refusal> {
    match given.scope.harness.as_str() {
        "pi" => pi::export(given, stage_dir, req),
        "claude" => claude::export(given, stage_dir, req),
        "codex" => codex::export(given, stage_dir, req),
        "antigravity" => antigravity::export(given, stage_dir, req),
        "copilot" => copilot::export(given, stage_dir, req),
        other => Err(Refusal::new(ErrorCode::Unsupported, format!("Unknown harness: {other}"))),
    }
}

fn stage_harness_root(data_dir: &Place, harness: &HarnessId) -> Result<Place, Refusal> {
    data_dir.inside(&format!("v2/library-give/{}", harness.as_str())).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Staged export root path is too long."))
}

fn hash_export_files(files: &[ExportFile]) -> Sha256 {
    let mut h = sha2::Sha256::new();
    h.update(TREE_DOMAIN);
    for f in files {
        h.update((f.rel.len() as u64).to_be_bytes());
        h.update(f.rel.as_bytes());
        h.update([u8::from(f.executable)]);
        h.update(f.hash.0);
    }
    Sha256(h.finalize().into())
}

/// A killed or restored core may have lost all records of a reader, even across holder restarts.
/// The kernel's opaque boot identity, unlike a mutable lease, changes only when no such reader survives.
fn boot_tag(model: &Model) -> Result<String, Refusal> {
    let boot = model.engine.boot();
    if boot.trim().is_empty() {
        return Err(Refusal::new(ErrorCode::NotNow, "The machine boot is unknown. Cannot safely stage a library."));
    }
    let digest = sha2::Sha256::new().chain_update(b"deckhand-give-boot-v2\0").chain_update(boot.as_bytes()).finalize();
    Ok(digest[..16].iter().map(|b| format!("{b:02x}")).collect())
}

fn compute_stage_key(boot: &str, scope_key: Sha256, tree_hash: Sha256) -> String {
    let mut h = sha2::Sha256::new();
    h.update(STAGE_DOMAIN);
    h.update(scope_key.0);
    h.update(tree_hash.0);
    let digest = h.finalize();
    let key: String = digest[..16].iter().map(|b| format!("{b:02x}")).collect();
    format!("{boot}-{key}")
}

// ---- Step 4: Write, read back by hash, and reclaim expired publications (`StageGive`) ----

/// Worker job that stages `plan` under `<data>/v2/library-give/<harness>/`, verifies every published
/// file by reading it back by hash and executable bit, and reclaims verified, expired trees from earlier boots.
#[derive(Debug, Clone, PartialEq)]
pub struct StageGive {
    reservation_id: StageReservationId,
    data_dir: Place,
    harness: HarnessId,
    boot: String,
    scope_key: Sha256,
    stage_key: String,
    fallback_name: String,
    tree_hash: Sha256,
    given_digest: Sha256,
    input_revision: Sha256,
    files: Vec<ExportFile>,
    now: Wall,
}
impl StageGive {
    pub fn reservation_id(&self) -> StageReservationId {
        self.reservation_id
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StagedGive {
    reservation_id: StageReservationId,
    pub stage_dir: Place,
    pub stage_name: String,
    pub tree_hash: Sha256,
    pub given_digest: Sha256,
    pub input_revision: Sha256,
    pub verified_files: usize,
    /// Unfinished writes and checked, expired publications from previous boots.
    pub gc_removed: usize,
}
impl StagedGive {
    pub fn reservation_id(&self) -> StageReservationId {
        self.reservation_id
    }
}

/// Reserve the target stage directory in `pending_mounts` under a fresh writer-minted
/// [`StageReservationId`] and prepare the worker job that writes and verifies a staged session
/// delivery. Queue this and [`verify_for_handoff`] through [`StageReservationId::wait`] or
/// [`StageReservationId::begin`]. The final step calls [`pin_delivery`]; release an unqueued job with [`release_stage`].
pub fn stage_for_launch(cx: &mut Cx<'_>, plan: &ExportPlan, now: Wall) -> Result<StageGive, Refusal> {
    let boot = boot_tag(cx.model)?;
    if plan.stage_key != compute_stage_key(&boot, plan.scope_key, plan.tree_hash)
        || plan.data_dir != *cx.model.engine.data()
        || supported_harness(&plan.request.harness).ok().as_ref() != Some(&plan.harness)
        || stage_harness_root(&plan.data_dir, &plan.harness)?.inside(&plan.stage_key).as_ref() != Some(&plan.stage_dir)
    {
        return Err(Refusal::new(ErrorCode::Stale, "Library staging location changed. Prepare a new launch."));
    }
    let reservation_id = next_reservation_id(cx)?;
    // Use `cx.nonce()` (16 lowercase hex chars from the core's RNG) strictly for the collision-fallback
    // directory name so fallback publishes remain unique across core restarts while `StageReservationId`
    // stays the sole reservation identity.
    let fallback_name = format!("{}-{}", plan.stage_key, cx.nonce());
    cx.model[Library].pending_mounts.insert(
        reservation_id,
        PendingMount {
            harness: plan.harness.clone(),
            stage_name: plan.stage_key.clone(),
            fallback_name: fallback_name.clone(),
            scope_key: plan.scope_key,
            tree_hash: plan.tree_hash,
            given_digest: plan.given_digest,
            delivery_digest: plan.delivery_digest,
            reserved_at: now,
            queued: false,
            dropped: None,
        },
    );
    Ok(StageGive {
        boot,
        scope_key: plan.scope_key,
        reservation_id,
        data_dir: plan.data_dir.clone(),
        harness: plan.harness.clone(),
        stage_key: plan.stage_key.clone(),
        fallback_name,
        tree_hash: plan.tree_hash,
        given_digest: plan.given_digest,
        input_revision: plan.input_revision,
        files: plan.files.clone(),
        now,
    })
}

/// Release an in-flight staging reservation when a launch fails or is cancelled before [`pin_delivery`].
pub fn release_stage(cx: &mut Cx<'_>, reservation_id: StageReservationId) {
    cx.model[Library].pending_mounts.remove(&reservation_id);
}

impl Work for StageGive {
    type Made = StagedGive;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<StagedGive, Refusal> {
        let files = outside.files();
        let harness_dir = ensure_real_stage_root(files, &self.data_dir, &self.harness)?;
        let requested_dir = harness_dir.inside(&self.stage_key).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Staged directory path is too long."))?;
        let now_secs = self.now.ms().max(0) as u64 / 1_000;

        let publish = if files.at(&requested_dir, Last::Itself)?.is.is_none() { publish_new_tree(files, &requested_dir, &self.files) } else { Err(PublishError::AlreadyThere) };
        let (published_dir, published_name, made) = match publish {
            Ok(id) => (requested_dir, self.stage_key, Some(id)),
            Err(PublishError::AlreadyThere) if verify_staged_tree(files, &requested_dir, &self.files).is_ok() => (requested_dir, self.stage_key, None),
            Err(PublishError::AlreadyThere) => {
                // Never repair a competing, damaged or linked tree in place.
                let dir = harness_dir.inside(&self.fallback_name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Fallback stage path is too long."))?;
                let id = publish_new_tree(files, &dir, &self.files)?;
                (dir, self.fallback_name, Some(id))
            }
            Err(PublishError::Refusal(err)) => return Err(err),
        };

        // On every later reuse of an existing directory, require a durable monotonic lease refresh
        // (fails closed on write/read errors so an unprotected reused directory is never handed out).
        if made.is_none() {
            refresh_stage_lease(files, &harness_dir, &published_name, now_secs)?;
        }

        // Mandatory post-publish read-back verification by hash & executable bit before handing off!
        let tree = verify_staged_tree(files, &published_dir, &self.files)?;
        if let Some(id) = made {
            if tree.item.is.id != id {
                return Err(Refusal::new(ErrorCode::Stale, "The staged directory was replaced during publication."));
            }
            // A hint only: no extra durability barrier. A missing marker disables reclamation, not staging.
            // Never confer ownership on a directory found on disk, even if safe to reuse.
            if let Some(marker) = receipt(&tree, now_secs, self.scope_key, self.tree_hash).and_then(|name| harness_dir.inside(&name)) {
                let _ = files.make(&marker, &New::Folder(NewFolder { mode: 0o700, files: vec![] }));
            }
        }
        let gc_removed = collect_expired(files, &harness_dir, &self.boot, now_secs);

        Ok(StagedGive {
            reservation_id: self.reservation_id,
            stage_dir: published_dir,
            stage_name: published_name,
            tree_hash: self.tree_hash,
            given_digest: self.given_digest,
            input_revision: self.input_revision,
            verified_files: self.files.len(),
            gc_removed,
        })
    }
}

/// Final post-publish `Pool::Files` check: reruns [`GatherGive`] through the exact same checked
/// readers and trust manifest, and verifies the published directory on disk via [`verify_staged_tree`].
/// Consume the resulting opaque [`VerifiedDelivery`] once in [`pin_delivery`].
#[derive(Debug, PartialEq)]
pub struct VerifyDelivery {
    reservation_id: StageReservationId,
    gather: GatherGive,
    harness: HarnessId,
    scope_key: Sha256,
    given_digest: Sha256,
    delivery_digest: Sha256,
    stage_dir: Place,
    stage_name: String,
    tree_hash: Sha256,
    expected_files: Vec<ExportFile>,
}

/// Opaque, single-use, unforgeable post-publish verification proof consumed by [`pin_delivery`].
/// Intentionally not `Clone` and with all fields private so it can only be produced by [`VerifyDelivery`]
/// and redeemed once against its matching live reservation in `pending_mounts`.
#[derive(Debug, PartialEq)]
pub struct VerifiedDelivery {
    reservation_id: StageReservationId,
    gathered: GatheredGive,
    harness: HarnessId,
    scope_key: Sha256,
    given_digest: Sha256,
    delivery_digest: Sha256,
    stage_dir: Place,
    stage_name: String,
    tree_hash: Sha256,
}
impl VerifiedDelivery {
    pub fn stage_dir(&self) -> &Place {
        &self.stage_dir
    }
    pub fn reservation_id(&self) -> StageReservationId {
        self.reservation_id
    }
}

/// Prepare the single post-publish `Pool::Files` verification pass before [`pin_delivery`].
pub fn verify_for_handoff(model: &Model, req: &GiveRequest, staged: &StagedGive, plan: &ExportPlan) -> Result<VerifyDelivery, Refusal> {
    if plan.request != *req
        || staged.tree_hash != plan.tree_hash
        || hash_export_files(&plan.files) != plan.tree_hash
        || staged.given_digest != plan.given_digest
        || staged.input_revision != plan.input_revision
    {
        return Err(Refusal::new(ErrorCode::Stale, "Staged delivery does not match the launch request or export plan."));
    }
    let Some(pending) = model[Library].pending_mounts.get(&staged.reservation_id) else {
        return Err(Refusal::new(ErrorCode::Stale, "Staging reservation is missing or was cancelled."));
    };
    let matches_pending = pending.harness == plan.harness
        && pending.scope_key == plan.scope_key
        && pending.tree_hash == plan.tree_hash
        && pending.given_digest == plan.given_digest
        && pending.delivery_digest == plan.delivery_digest
        && (staged.stage_name == pending.stage_name || staged.stage_name == pending.fallback_name);
    let root = stage_harness_root(model.engine.data(), &plan.harness)?;
    if !matches_pending || root.inside(&staged.stage_name).as_ref() != Some(&staged.stage_dir) {
        return Err(Refusal::new(ErrorCode::Stale, "Staged delivery does not match the active staging reservation."));
    }
    let gather = gather_for_launch(model, req)?;
    Ok(VerifyDelivery {
        reservation_id: staged.reservation_id,
        gather,
        harness: plan.harness.clone(),
        scope_key: plan.scope_key,
        given_digest: plan.given_digest,
        delivery_digest: plan.delivery_digest,
        stage_dir: staged.stage_dir.clone(),
        stage_name: staged.stage_name.clone(),
        tree_hash: staged.tree_hash,
        expected_files: plan.files.clone(),
    })
}

impl Work for VerifyDelivery {
    type Made = VerifiedDelivery;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<VerifiedDelivery, Refusal> {
        let gathered = self.gather.work(outside)?;
        verify_staged_tree(outside.files(), &self.stage_dir, &self.expected_files)?;
        Ok(VerifiedDelivery {
            reservation_id: self.reservation_id,
            gathered,
            harness: self.harness,
            scope_key: self.scope_key,
            given_digest: self.given_digest,
            delivery_digest: self.delivery_digest,
            stage_dir: self.stage_dir,
            stage_name: self.stage_name,
            tree_hash: self.tree_hash,
        })
    }
}

fn inspect_stage_lease(files: &mut dyn Files, harness_dir: &Place, lease_at: &Place) -> Result<Option<(deckhand_files::acts::Thing, u64, Sha256)>, Refusal> {
    let found = files.at(lease_at, Last::Itself)?;
    let Some(is) = found.is else { return Ok(None) };
    if found.real != *lease_at || is.kind != Kind::File || is.names != 1 || is.is_mount {
        return Err(Refusal::new(ErrorCode::NotReadable, "Stage lease file is unsafe or a link."));
    }
    let read = files.read_to_remember(lease_at, Some(harness_dir), 64)?;
    if read.cut || read.is.at != *lease_at || read.is.is != is {
        return Err(Refusal::new(ErrorCode::NotReadable, "Stage lease file is truncated or unsafe."));
    }
    let ts = std::str::from_utf8(&read.bytes).ok().and_then(|s| s.trim().parse::<u64>().ok()).ok_or_else(|| Refusal::new(ErrorCode::NotReadable, "Stage lease file is corrupt."))?;
    if read.bytes.as_slice() != format!("{ts}\n").as_bytes() {
        return Err(Refusal::new(ErrorCode::NotReadable, "Stage lease file is corrupt."));
    }
    let hash = ledger::Image::of_text(&read.bytes).hash();
    Ok(Some((read.is.is, ts, hash)))
}

fn refresh_stage_lease(files: &mut dyn Files, harness_dir: &Place, stage_name: &str, now_secs: u64) -> Result<(), Refusal> {
    let lease_at = harness_dir.inside(&format!(".lease-{stage_name}")).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Stage lease path is too long."))?;
    let within =
        files.at(harness_dir, Last::Itself)?.is.filter(|is| is.kind == Kind::Folder).map(|is| is.id).ok_or_else(|| Refusal::new(ErrorCode::NotReadable, "Staged harness root is unavailable."))?;

    for attempt in 0..3 {
        // Derive both the previous timestamp and the CAS expected disk hash from ONE checked read
        // so an older worker can never hash a newer concurrent write and regress the lease.
        let inspected = inspect_stage_lease(files, harness_dir, &lease_at)?;
        let (existing, instead_of) = match &inspected {
            Some((_, prev, _)) if *prev >= now_secs => return Ok(()),
            Some((is, _, hash)) => (Some(is), OnDisk::File(DiskHas { hash: *hash })),
            None => (None, OnDisk::Nothing(DiskHasNothing {})),
        };
        let save = Save { to: lease_at.clone(), text: Arc::from(format!("{now_secs}\n").into_bytes()), instead_of, within: Some(within) };
        match files.save_private(existing, &save) {
            Saved::Saved(_) => return Ok(()),
            Saved::Untouched(Why::Changed) if attempt < 2 => continue,
            Saved::NotKept(_, err) => {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("Failed to persist stage lease durably: {err}")));
            }
            Saved::Untouched(why) => {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("Failed to refresh stage lease: {why:?}")));
            }
            Saved::KeptBeside(_, _) => {
                return Err(Refusal::new(ErrorCode::NotReadable, "Stage lease conflicted during refresh."));
            }
        }
    }
    Err(Refusal::new(ErrorCode::NotReadable, "Stage lease refresh failed after retry."))
}

enum PublishError {
    AlreadyThere,
    Refusal(Refusal),
}
impl From<Refusal> for PublishError {
    fn from(r: Refusal) -> Self {
        Self::Refusal(r)
    }
}
impl From<PublishError> for Refusal {
    fn from(err: PublishError) -> Self {
        match err {
            PublishError::AlreadyThere => Refusal::new(ErrorCode::Stale, "Staged folder already exists."),
            PublishError::Refusal(r) => r,
        }
    }
}

fn ensure_real_stage_root(files: &mut dyn Files, data_dir: &Place, harness: &HarnessId) -> Result<Place, Refusal> {
    let data_found = files.at(data_dir, Last::Followed)?;
    if data_found.is.is_none() {
        ensure_dir_nofollow(files, data_dir)?;
    }
    let data_real = files.at(data_dir, Last::Followed)?.real;
    let v2 = ensure_child_dir_nofollow(files, &data_real, "v2")?;
    let give = ensure_child_dir_nofollow(files, &v2, "library-give")?;
    ensure_child_dir_nofollow(files, &give, harness.as_str())
}

fn ensure_dir_nofollow(files: &mut dyn Files, dir: &Place) -> Result<(), Refusal> {
    if let Some(parent) = dir.folder()
        && files.at(&parent, Last::Followed)?.is.is_none()
    {
        ensure_dir_nofollow(files, &parent)?;
    }
    if files.at(dir, Last::Itself)?.is.is_none() {
        let _ = files.make(dir, &New::Folder(NewFolder { mode: 0o700, files: vec![] }));
    }
    Ok(())
}

fn ensure_child_dir_nofollow(files: &mut dyn Files, parent: &Place, name: &str) -> Result<Place, Refusal> {
    let child = parent.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Stage path too long."))?;
    let found = files.at(&child, Last::Itself)?;
    match found.is {
        Some(is) if is.kind == Kind::Folder && found.real == child => Ok(child),
        Some(_) => Err(Refusal::new(ErrorCode::NotReadable, format!("Refused unsafe staging directory {name} (symlink or non-folder)."))),
        None => match files.make(&child, &New::Folder(NewFolder { mode: 0o700, files: vec![] })) {
            Ok(item) if item.at == child => Ok(child),
            Ok(_) => Err(Refusal::new(ErrorCode::Stale, "Staging directory moved while creating it.")),
            Err(not) if not.why == Hitch::Taken => {
                let again = files.at(&child, Last::Itself)?;
                if again.is.is_some_and(|is| is.kind == Kind::Folder) && again.real == child {
                    Ok(child)
                } else {
                    Err(Refusal::new(ErrorCode::NotReadable, format!("Refused unsafe staging directory {name}.")))
                }
            }
            Err(not) => Err(Refusal::new(ErrorCode::NotReadable, format!("Cannot create staging directory {name}: {:?}.", not.why))),
        },
    }
}

/// Publish an entire staged tree in a single batched `NewFolder` act (at most 1 `Sync::Kept` per publish).
fn publish_new_tree(files: &mut dyn Files, target: &Place, expected: &[ExportFile]) -> Result<Id, PublishError> {
    let mut new_files = Vec::with_capacity(expected.len());
    for f in expected {
        let way = Way::new(&f.rel).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, format!("Invalid staged relative path: {}", f.rel)))?;
        let mode = if f.executable { 0o700 } else { 0o600 };
        new_files.push((way, NewFile { text: f.bytes.clone(), mode }));
    }
    match files.make(target, &New::Folder(NewFolder { mode: 0o700, files: new_files })) {
        Ok(item) if item.at == *target => Ok(item.is.id),
        Ok(_) => Err(PublishError::Refusal(Refusal::new(ErrorCode::Stale, "Staged library directory moved while publishing."))),
        Err(not) if not.why == Hitch::Taken => Err(PublishError::AlreadyThere),
        Err(not) => Err(PublishError::Refusal(Refusal::new(ErrorCode::NotReadable, format!("Cannot publish staged library: {:?}.", not.why)))),
    }
}

/// Read back EVERY file in `stage_dir` and verify exact file set, SHA-256 bytes, executable bit, and no links!
pub(super) fn verify_staged_tree(files: &mut dyn Files, stage_dir: &Place, expected: &[ExportFile]) -> Result<Listed, Refusal> {
    let found = files.at(stage_dir, Last::Itself)?;
    if found.is.as_ref().is_none_or(|is| is.kind != Kind::Folder || is.is_mount) || found.real != *stage_dir {
        return Err(Refusal::new(ErrorCode::Stale, "Staged library directory is missing or became a link."));
    }
    let listed = files.list(stage_dir, &Reach { entries: STAGE_FILES_MAX * 2 + 64, depth: 12, enters: &|_| true })?;
    if listed.item.at != *stage_dir || Some(&listed.item.is) != found.is.as_ref() || listed.inside != Inside::All {
        return Err(Refusal::new(ErrorCode::Stale, "Staged library directory could not be listed completely."));
    }

    let mut actual_files = BTreeMap::new();
    for entry in &listed.entries {
        if entry.is.is_mount {
            return Err(Refusal::new(ErrorCode::Stale, "Staged library contains a mount."));
        }
        let Some(way) = entry.way.text() else {
            return Err(Refusal::new(ErrorCode::Stale, "Staged library contains a non-UTF-8 entry."));
        };
        match entry.is.kind {
            Kind::Folder => {
                if entry.inside.is_some_and(|i| i != Inside::All) {
                    return Err(Refusal::new(ErrorCode::Stale, "Staged library subfolder was truncated."));
                }
            }
            Kind::File => {
                if entry.is.names != 1 {
                    return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {way} is a hard link.")));
                }
                actual_files.insert(way.to_owned(), entry.is.clone());
            }
            Kind::Link | Kind::Other => {
                return Err(Refusal::new(ErrorCode::Stale, format!("Staged library contains unexpected link or special file {way}.")));
            }
        }
    }

    if actual_files.len() != expected.len() {
        return Err(Refusal::new(ErrorCode::Stale, "Staged library file count does not match the delivery plan."));
    }
    for exp in expected {
        if !actual_files.contains_key(&exp.rel) {
            return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {} is missing.", exp.rel)));
        }
        let file_at = stage_dir.inside(&exp.rel).ok_or_else(|| Refusal::new(ErrorCode::Stale, "Staged path invalid."))?;
        let parent = file_at.folder();
        let read = match files.read_to_remember(&file_at, parent.as_ref(), exp.bytes.len().saturating_add(1)) {
            Ok(read) => read,
            Err(err) if err.code() == ErrorCode::TooLarge => {
                return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {} grew past verified length.", exp.rel)));
            }
            Err(err) => return Err(err),
        };
        if read.cut || read.is.at != file_at || read.is.is != actual_files[&exp.rel] {
            return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {} changed.", exp.rel)));
        }
        let actual_hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
        if actual_hash != exp.hash {
            return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {} bytes do not match verified hash.", exp.rel)));
        }
        let actual_exec = (read.is.is.mode & 0o100) != 0;
        if actual_exec != exp.executable {
            return Err(Refusal::new(ErrorCode::Stale, format!("Staged file {} executable bit does not match.", exp.rel)));
        }
    }
    Ok(listed)
}

/// A private empty sibling, never a file in the harness's search path. Bind the full qualified
/// path (including any fallback nonce), file identities, times, modes and verified contents.
fn receipt(tree: &Listed, issued: u64, scope: Sha256, content: Sha256) -> Option<String> {
    let mut hash = sha2::Sha256::new().chain_update(b"deckhand-give-receipt-v2\0");
    hash.update(issued.to_be_bytes());
    hash.update(scope.0);
    hash.update(content.0);
    hash.update(serde_json::to_vec(tree).ok()?);
    let seal = Sha256(hash.finalize().into());
    let name = format!(".receipt-{}.{issued}.{scope}.{seal}", tree.item.at.name());
    // 9 + (32 + 1 + 32 + 1 + 16) + 3 + 20 + 64 + 64, including the longest fallback.
    (name.len() <= 242).then_some(name)
}

fn collect_expired(files: &mut dyn Files, root: &Place, boot: &str, now: u64) -> usize {
    let Ok(listed) = files.list(root, &Reach { entries: LIST_ENTRIES_MAX, depth: 0, enters: &|_| false }) else { return 0 };
    if listed.item.at != *root || listed.inside != Inside::All || listed.item.is.is_mount {
        return 0;
    }
    // Seeing the entire namespace matters: an ambiguous marker is not evidence of ownership.
    let mut markers = BTreeMap::new();
    for entry in &listed.entries {
        if let Some(rest) = entry.way.text().and_then(|name| name.strip_prefix(".receipt-")) {
            let stage = rest.split('.').next().unwrap_or_default();
            markers.entry(stage).and_modify(|it| *it = None).or_insert(Some(entry));
        }
    }
    let mut removed = 0;
    let mut budget = GC_BYTES_MAX;
    let mut checked = 0;
    for entry in &listed.entries {
        if checked >= GC_TREES_MAX {
            break;
        }
        if entry.is.kind != Kind::Folder || entry.is.is_mount || entry.is.written < 0 {
            continue;
        }
        let Some(name) = entry.way.text() else { continue };
        let Some(dir) = root.inside(name) else { continue };
        let age = now.saturating_sub(entry.is.written as u64 / 1_000_000_000);
        if is_unfinished(std::ffi::OsStr::new(name)) && age >= TMP_GRACE_SECS {
            checked += 1;
            removed += usize::from(remove_unfinished(files, &dir, entry));
        } else if age >= STAGE_GRACE_SECS
            && stage_boot(name).is_some_and(|tag| tag != boot)
            && let Some(Some(marker)) = markers.get(name)
        {
            checked += 1;
            removed += usize::from(collect_publication(files, &dir, entry, marker, now, &mut budget).is_some());
        }
    }
    removed
}

/// No current worker can reuse yesterday's boot-qualified path. An expired lease alone never
/// authorizes deletion: the receipt and a fresh, complete, no-link read must still agree.
fn collect_publication(files: &mut dyn Files, dir: &Place, entry: &Entry, marker: &Entry, now: u64, budget: &mut usize) -> Option<()> {
    let root = dir.folder()?;
    let name = dir.name();
    let raw = marker.way.text()?;
    let prefix = format!(".receipt-{name}.");
    let mut fields = raw.strip_prefix(&prefix)?.split('.');
    let issued = fields.next()?.parse::<u64>().ok()?;
    let scope = fields.next()?.parse::<Sha256>().ok()?;
    fields.next()?.parse::<Sha256>().ok()?;
    if fields.next().is_some() {
        return None;
    }
    if marker.is.kind != Kind::Folder
        || marker.is.is_mount
        || marker.is.mode != 0o700
        || marker.is.written < 0
        || now.saturating_sub(issued.max(marker.is.written as u64 / 1_000_000_000)) < STAGE_GRACE_SECS
    {
        return None;
    }
    let marker_at = root.inside(raw)?;
    let lease_at = root.inside(&format!(".lease-{name}"))?;
    let lease = inspect_stage_lease(files, &root, &lease_at).ok()?;
    if let Some((is, stamp, _)) = &lease
        && (is.written < 0 || now.saturating_sub((*stamp).max(is.written as u64 / 1_000_000_000)) < STAGE_GRACE_SECS)
    {
        return None;
    }
    let found = files.at(dir, Last::Itself).ok()?;
    if found.real != *dir || found.is.as_ref() != Some(&entry.is) {
        return None;
    }
    let tree = files.list(dir, &Reach { entries: STAGE_FILES_MAX * 2 + 64, depth: 12, enters: &|_| true }).ok()?;
    if tree.item.at != *dir || tree.item.is != entry.is || tree.inside != Inside::All {
        return None;
    }
    let mut contents = Vec::new();
    for child in &tree.entries {
        if child.is.is_mount || child.inside.is_some_and(|i| i != Inside::All) {
            return None;
        }
        if child.is.kind == Kind::Folder {
            continue;
        }
        if child.is.kind != Kind::File || child.is.names != 1 || contents.len() == STAGE_FILES_MAX {
            return None;
        }
        let rel = child.way.text()?;
        let at = dir.inside(rel)?;
        let size = usize::try_from(child.is.size).ok()?;
        *budget = budget.checked_sub(size)?;
        let read = files.read_to_remember(&at, Some(&at.folder()?), size).ok()?;
        if read.cut || read.is.at != at || read.is.is != child.is || read.bytes.len() != size {
            return None;
        }
        contents.push(ExportFile::try_new(rel.into(), read.bytes.into(), child.is.mode & 0o100 != 0).ok()?);
    }
    contents.sort_by(|a, b| a.rel.cmp(&b.rel));
    let hash = hash_export_files(&contents);
    let primary = compute_stage_key(stage_boot(name)?, scope, hash);
    if !name.starts_with(&primary) || receipt(&tree, issued, scope, hash)? != raw {
        return None;
    }
    // A second receipt may have arrived during read-back. Names sharing this prefix are adjacent.
    // `page` refuses links, and the removal acts must still see the very objects checked above.
    let hints = files.page(&root, Some(&Way::new(&prefix)?), 2).ok()?;
    if hints.entries.first()? != &(marker.way.clone(), marker.is.clone())
        || hints.entries.get(1).is_some_and(|(way, _)| way.path().as_os_str().as_encoded_bytes().starts_with(prefix.as_bytes()))
        || !files.page(&marker_at, None, 1).ok()?.entries.is_empty()
        || inspect_stage_lease(files, &root, &lease_at).ok()? != lease
    {
        return None;
    }
    files.remove(&tree).ok()?;
    if let Some((is, ..)) = lease {
        let _ = files.remove(&Listed::only(Item { at: lease_at, is }));
    }
    let _ = files.remove(&Listed::only(Item { at: marker_at, is: marker.is.clone() }));
    Some(())
}

fn remove_unfinished(files: &mut dyn Files, dir: &Place, entry: &Entry) -> bool {
    let Ok(listed) = files.list(dir, &Reach { entries: STAGE_FILES_MAX * 2 + 64, depth: 12, enters: &|_| true }) else { return false };
    if listed.item.at != *dir
        || listed.item.is != entry.is
        || listed.inside != Inside::All
        || listed.entries.iter().any(|e| e.is.is_mount || e.is.names != 1 || !matches!(e.is.kind, Kind::Folder | Kind::File))
    {
        return false;
    }
    files.remove(&listed).is_ok()
}

fn stage_boot(name: &str) -> Option<&str> {
    let (tag, key) = name.split_once('-')?;
    (tag.len() == 32 && tag.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) && is_stage_suffix(key)).then_some(tag)
}

fn is_stage_suffix(name: &str) -> bool {
    let is_hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    if name.len() == 32 && is_hex(name) {
        return true;
    }
    if let Some((a, b)) = name.split_once('-') {
        return a.len() == 32 && b.len() == 16 && is_hex(a) && is_hex(b);
    }
    false
}

// ---- Step 5: Pin at handoff & Agent-reported Loaded ----

/// Consume the opaque post-publish [`VerifiedDelivery`] once against its matching live reservation,
/// re-resolve against the live model/ledger/trust, verify exact delivery agreement, and pin the staged
/// directory in the same unit as the actual launch. Return `None` for restart preflight without a launch.
/// The caller must propagate any error to roll back the unit. NEVER sets `Loaded`.
pub fn pin_delivery<T>(
    cx: &mut Cx<'_>,
    owner: &launch::Owner,
    req: &GiveRequest,
    given: Given,
    plan: ExportPlan,
    verified: VerifiedDelivery,
    launch: impl FnOnce(&mut Cx<'_>, &LaunchDelivery) -> Result<(Option<ChildKey>, T), Refusal>,
) -> Result<T, Refusal> {
    // Validate the live reservation BEFORE removing anything so a stale/cancelled verification
    // can never disturb another launch's reservation.
    let Some(pending) = cx.model[Library].pending_mounts.get(&verified.reservation_id) else {
        return Err(Refusal::new(ErrorCode::Stale, "Staging reservation is missing, already consumed, or was cancelled."));
    };
    let matches_pending = pending.harness == verified.harness
        && pending.scope_key == verified.scope_key
        && pending.tree_hash == verified.tree_hash
        && pending.given_digest == verified.given_digest
        && pending.delivery_digest == verified.delivery_digest
        && (verified.stage_name == pending.stage_name || verified.stage_name == pending.fallback_name);
    if !matches_pending {
        return Err(Refusal::new(ErrorCode::Stale, "Verified delivery does not match the active staging reservation."));
    }
    // Consume the proven matching reservation at most once.
    cx.model[Library].pending_mounts.remove(&verified.reservation_id);

    if given.request != *req || plan.request != *req {
        return Err(Refusal::new(ErrorCode::Stale, "Launch request does not match prepared delivery."));
    }
    if plan.given_digest != given.digest || verified.given_digest != given.digest || verified.delivery_digest != plan.delivery_digest || verified.tree_hash != plan.tree_hash {
        return Err(Refusal::new(ErrorCode::Stale, "Staged delivery digest does not match the resolved Given snapshot."));
    }
    if given.model_revision != current_revision(cx.model) || given.folders_snapshot != cx.model[Library].folders.get(&()).cloned() || project_snapshot(cx.model, req.project)? != given.project_snapshot
    {
        return Err(Refusal::new(ErrorCode::Stale, "Library or workspace state changed before launch handoff."));
    }
    for (id, expected) in &given.expected_trust {
        if cx.model[Library].skill_trust.get(id) != expected.as_ref() {
            return Err(Refusal::new(ErrorCode::Stale, format!("Skill {} companion file trust changed before launch.", id)));
        }
    }

    // Re-resolve the post-publish gather against the live model/ledger/trust so any newly created
    // restrictive override, edited source, ledger hold, or trust drift is caught identically to initial resolution.
    let fresh = resolve_given(cx.model, req, &verified.gathered)?;
    if fresh.digest != given.digest || fresh.scope_key != given.scope_key || fresh.selection_digest != given.selection_digest || fresh.input_revision != given.input_revision {
        return Err(Refusal::new(ErrorCode::Stale, "Library inputs or authority changed during launch preparation."));
    }

    let expected_root = stage_harness_root(cx.model.engine.data(), &given.scope.harness)?;
    if expected_root.inside(&verified.stage_name).as_ref() != Some(&verified.stage_dir) {
        return Err(Refusal::new(ErrorCode::NotReadable, "Staged directory is outside Deckhand's library-give root."));
    }

    // Never share a staged directory across distinct scopes!
    if cx.model[Library].live_mounts.iter().any(|(_, m)| m.stage_dir == verified.stage_dir && m.scope_key != given.scope_key) {
        return Err(Refusal::new(ErrorCode::Stale, "Staged directory collision across distinct scopes."));
    }

    // Render from the freshly resolved selection, not caller-mutable argv, and only for the actual (possibly fallback) path.
    let mut output = dispatch_export(&fresh, &verified.stage_dir, req)?;
    output.files.sort_by(|a, b| a.rel.cmp(&b.rel));
    if hash_export_files(&output.files) != verified.tree_hash || compute_delivery_digest(fresh.digest, verified.tree_hash, &output.emitted_tools) != verified.delivery_digest {
        return Err(Refusal::new(ErrorCode::Stale, "The verified export changed before launch."));
    }
    let delivery = LaunchDelivery {
        given: fresh,
        stage_dir: verified.stage_dir,
        args: output.args,
        env: output.env,
        codex_skills_catalog: output.codex_skills_catalog,
        emitted_tools: output.emitted_tools,
        delivery_digest: verified.delivery_digest,
    };
    let (submitted, result) = launch::submission(cx, owner, |cx| launch(cx, &delivery))?;
    let Some((child, speaker)) = submitted else { return Ok(result) };
    let agent = match speaker {
        launch::Speaker::Agent(agent) => Some(agent),
        launch::Speaker::Script if matches!(owner, launch::Owner::Run(_)) => None,
        launch::Speaker::Script => return Err(Refusal::new(ErrorCode::Unsupported, "Only a job may receive a library without an agent.")),
    };
    if cx.model[Library].live_mounts.find(&child).is_some() {
        return Err(Refusal::new(ErrorCode::Internal, "This child already has a library delivery."));
    }
    let given = delivery.given;
    let now = cx.now().wall;
    if let Some(agent) = agent {
        cx.model[Library].loaded_reports.remove(&agent);
    }
    cx.model[Library].live_mounts.insert(
        child,
        LiveMount {
            agent,
            harness: given.scope.harness.clone(),
            project: given.scope.project,
            tool_place: given.scope.tool_place(),
            account: given.scope.account.clone(),
            scope_key: given.scope_key,
            stage_dir: delivery.stage_dir,
            stage_name: verified.stage_name,
            delivery_digest: delivery.delivery_digest,
            selection_digest: given.selection_digest,
            delivered_tools: delivery.emitted_tools,
            pinned_at: now,
        },
    );
    Ok(result)
}

/// Record that a running agent actually reported loading `reported_digest`.
/// Refuses any spurious report for an unknown agent or mismatched digest (NEVER marks `Loaded` falsely!).
pub fn note_loaded(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, reported_digest: Sha256) -> Result<(), Refusal> {
    let mount = cx.model[Library].live_mounts.get(&child).cloned().ok_or_else(|| Refusal::new(ErrorCode::NotFound, "No active library delivery is pinned for this agent."))?;
    if mount.agent != Some(agent)
        || !activity::is_at(cx.model, agent, child)
        || activity::does(cx.model, agent).is_none()
        || !launch::runs_now(cx.model, child)
        || mount.delivery_digest != reported_digest
    {
        return Err(Refusal::new(ErrorCode::Stale, "Reported library digest does not match what this session was given."));
    }
    let now = cx.now().wall;
    cx.model[Library].loaded_reports.insert(
        agent,
        LoadedReport {
            child,
            harness: mount.harness,
            project: mount.project,
            tool_place: mount.tool_place,
            account: mount.account,
            scope_key: mount.scope_key,
            delivery_digest: mount.delivery_digest,
            selection_digest: mount.selection_digest,
            delivered_tools: mount.delivered_tools,
            reported_at: now,
        },
    );
    Ok(())
}

/// Activity can disappear or be replaced while the holder still has a writer.
pub fn forget_session(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model[Library].loaded_reports.remove(&agent);
}

/// Only `launch` knows when the last possible writer of this child is gone.
pub(super) fn gone(cx: &mut Cx<'_>, child: ChildKey) {
    assert_eq!(launch::may_run(cx.model, child), launch::MayRun::No);
    cx.model[Library].live_mounts.let_go_of(|key| key == Some(&child));
    if let Some(mount) = cx.model[Library].live_mounts.remove(&child)
        && let Some(agent) = mount.agent
        && cx.model[Library].loaded_reports.get(&agent).is_some_and(|report| report.child == child)
    {
        cx.model[Library].loaded_reports.remove(&agent);
    }
}

/// Apply runtime `Loaded` / `RestartRequired` state to configured `ToolRow`s.
/// `ToolState::Loaded` is ONLY emitted for managed enabled tools that were actually delivered and confirmed by an agent report!
pub(super) fn apply_runtime_state(model: &Model, caller: &Caller, place: &ToolPlace, harness: Option<&HarnessId>, account: Option<&Place>, current_selection_digest: Sha256, rows: &mut [ToolRow]) {
    let Some((state, delivered)) = observed_tool_state(model, caller, place, harness, account, current_selection_digest) else {
        return;
    };
    for row in rows {
        if row.state != ToolState::Configured || !row.managed {
            continue;
        }
        match state {
            ToolState::Loaded => {
                // Disabled or undelivered items NEVER claim `Loaded` (`tool_catalog.odin:699-704`).
                if row.on && delivered.as_ref().is_some_and(|set| set.contains(&row.tool)) {
                    row.state = ToolState::Loaded;
                }
            }
            ToolState::RestartRequired => {
                row.state = ToolState::RestartRequired;
            }
            _ => {}
        }
    }
}

fn observed_tool_state(
    model: &Model,
    caller: &Caller,
    place: &ToolPlace,
    harness: Option<&HarnessId>,
    account: Option<&Place>,
    current_selection_digest: Sha256,
) -> Option<(ToolState, Option<BTreeSet<Line>>)> {
    let lib = &model[Library];

    let current = |agent, child| activity::is_at(model, agent, child) && activity::does(model, agent).is_some() && launch::runs_now(model, child);
    if let Caller::Agent { agent, .. } = caller {
        let report = lib.loaded_reports.get(agent).filter(|report| current(*agent, report.child))?;
        if harness.is_some_and(|h| h != &report.harness) || report.tool_place != *place || account.is_some_and(|a| report.account.as_ref() != Some(a)) {
            return None;
        }
        return if report.selection_digest == current_selection_digest { Some((ToolState::Loaded, Some(report.delivered_tools.clone()))) } else { Some((ToolState::RestartRequired, None)) };
    }

    let harness = harness?;
    let matching_mounts: Vec<_> = lib
        .live_mounts
        .iter()
        .filter_map(|(child, m)| {
            let agent = m.agent?;
            (m.harness == *harness && m.tool_place == *place && (account.is_none() || m.account.as_ref() == account) && activity::is_at(model, agent, *child)).then_some((*child, agent))
        })
        .collect();
    if matching_mounts.is_empty() {
        return None;
    }
    let mut all_loaded_current = true;
    let mut any_stale = false;
    let mut common_delivered: Option<BTreeSet<Line>> = None;
    for (child, agent) in matching_mounts {
        match lib.loaded_reports.get(&agent).filter(|it| it.child == child && current(agent, child)) {
            Some(report) if report.selection_digest == current_selection_digest => {
                common_delivered = Some(match common_delivered {
                    None => report.delivered_tools.clone(),
                    Some(prev) => prev.intersection(&report.delivered_tools).cloned().collect(),
                });
            }
            Some(_) => {
                all_loaded_current = false;
                any_stale = true;
            }
            None => {
                all_loaded_current = false;
            }
        }
    }
    if any_stale {
        Some((ToolState::RestartRequired, None))
    } else if all_loaded_current {
        Some((ToolState::Loaded, common_delivered))
    } else {
        None
    }
}

/// Domain invariants checked automatically after every turn in tests and simulations.
pub(super) fn check(model: &Model) {
    let lib = &model[Library];
    let data = model.engine.data();
    // 1. Every LoadedReport must correspond to an active LiveMount with the exact same digest and scope_key.
    for (agent, report) in lib.loaded_reports.iter() {
        let mount = lib.live_mounts.get(&report.child).expect("loaded report without live mount");
        assert_eq!(mount.agent, Some(*agent));
        assert_eq!(mount.delivery_digest, report.delivery_digest, "loaded report digest must match live mount");
        assert_eq!(mount.scope_key, report.scope_key, "loaded report scope must match live mount");
        assert_eq!(mount.selection_digest, report.selection_digest, "loaded report selection must match live mount");
        assert_eq!(mount.tool_place, report.tool_place, "loaded report tool_place must match live mount");
        assert_eq!(mount.delivered_tools, report.delivered_tools, "loaded report emitted tools must match live mount");
    }
    // 2. Every LiveMount stays strictly under `<data>/v2/library-give/<harness>` (never user harness folders).
    // 3. No two LiveMounts with different scopes share a staged directory.
    let mounts: Vec<(&ChildKey, &LiveMount)> = lib.live_mounts.iter().collect();
    for (i, (_, m)) in mounts.iter().enumerate() {
        let root = stage_harness_root(data, &m.harness).expect("valid stage root");
        // A restored pin may predate boot qualification. Never collect by an unqualified name.
        assert!(stage_boot(&m.stage_name).is_some() || is_stage_suffix(&m.stage_name));
        assert_eq!(root.inside(&m.stage_name).as_ref(), Some(&m.stage_dir));
        for (_, other) in &mounts[i + 1..] {
            if m.scope_key != other.scope_key {
                assert_ne!(m.stage_dir, other.stage_dir, "distinct scopes must never share a staged directory");
            }
        }
    }
    // 4. Every PendingMount has a valid stage directory name and monotonic StageReservationId key.
    let max_seq = lib.give_reservation_seq.get(&()).copied().unwrap_or(0);
    for (id, p) in lib.pending_mounts.iter() {
        assert!(id.0 > 0 && id.0 <= max_seq, "invalid pending reservation_id: {} (max {})", id.0, max_seq);
        assert_eq!(p.stage_name, compute_stage_key(&boot_tag(model).expect("only stage on a known boot"), p.scope_key, p.tree_hash));
        assert!(p.fallback_name.starts_with(&p.stage_name) && stage_boot(&p.fallback_name).is_some());
    }
}

// ---- Shared pure sanitization & formatting helpers for the five exporters ----

pub(super) fn profile_tool_id(profile: &GivenProfile) -> Line {
    match profile.origin {
        ProfileOrigin::Project => Line::cleaned(&format!("profile:project:{}", profile.role)),
        ProfileOrigin::Global => Line::cleaned(&format!("subagent:{}", profile.role)),
    }
}

pub(super) fn skill_files_under(prefix: &str, skill: &GivenSkill) -> Result<Vec<ExportFile>, Refusal> {
    let mut out = vec![ExportFile::try_new(format!("{prefix}/{}/SKILL.md", skill.name), Arc::from(skill.export_markdown.as_bytes()), false)?];
    if let Some(assets) = &skill.assets {
        for asset in &assets.files {
            out.push(ExportFile::try_new(format!("{prefix}/{}/{}", skill.name, asset.way), asset.bytes.clone(), asset.executable)?);
        }
    }
    Ok(out)
}

pub(super) fn sanitize_scalar(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if matches!(ch, '\n' | '\r' | '\t') {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else if (ch as u32) < 0x20 || ch as u32 == 0x7f {
            continue;
        } else {
            out.push(ch);
            prev_space = ch == ' ';
        }
    }
    out.trim().to_owned()
}

pub(super) fn sanitize_description(raw: &str, fallback: &str) -> String {
    if !raw.is_empty() {
        let red = secrets::hidden(raw);
        let clean = sanitize_scalar(&red);
        if !clean.is_empty() {
            return clean;
        }
    }
    sanitize_scalar(fallback)
}

pub(super) fn sanitize_body(raw: &str, max_bytes: usize) -> String {
    if raw.is_empty() {
        return String::new();
    }
    let no_nul = raw.replace('\0', "");
    let no_bom = no_nul.strip_prefix('\u{feff}').unwrap_or(&no_nul);
    let lf = no_bom.replace("\r\n", "\n").replace('\r', "\n");
    let red = secrets::hidden(&lf);
    let trimmed = red.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.len() <= max_bytes {
        return trimmed.to_owned();
    }
    let cut = trimmed.floor_char_boundary(max_bytes);
    let prefix = &trimmed[..cut];
    let final_slice = prefix.rfind('\n').filter(|&nl| nl >= prefix.len() / 2).map_or(prefix, |nl| &prefix[..nl]);
    final_slice.trim_end().to_owned()
}

pub(super) fn truncate_chars_line_boundary(text: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let Some((cut_byte, _)) = text.char_indices().nth(max_chars) else {
        return text.to_owned();
    };
    let prefix = &text[..cut_byte];
    let final_slice = prefix.rfind('\n').filter(|&nl| nl >= prefix.len() / 2).map_or(prefix, |nl| &prefix[..nl]);
    final_slice.trim_end().to_owned()
}

pub(super) fn yaml_double_quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(super) fn yaml_list(key: &str, items: &[String], quote_all: bool) -> String {
    let mut out = format!("{key}: [");
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        if quote_all {
            out.push_str(&yaml_double_quote(item));
        } else {
            out.push_str(&frontmatter::scalar(item));
        }
    }
    out.push(']');
    out
}

pub(super) fn clean_mcp_servers(raw: &[Line], allow_wildcard: bool) -> (Vec<String>, bool) {
    let mut out = Vec::new();
    let mut has_wildcard = false;
    for entry in raw {
        let mut s = sanitize_scalar(entry.as_str());
        if s.is_empty() {
            continue;
        }
        if s == "*" {
            has_wildcard = true;
            if allow_wildcard && !out.iter().any(|x| x == "*") {
                out.push("*".into());
            }
            continue;
        }
        if let Some(rest) = s.strip_prefix("mcp:") {
            s = rest.trim().to_owned();
        }
        let valid = !s.is_empty() && s.len() <= 128 && s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'/' | b':'));
        if valid && !out.contains(&s) {
            out.push(s);
        }
    }
    (out, has_wildcard)
}

/// Effective MCP servers for a profile: a read-only profile with unspecified
/// `mcp_servers` gets an explicit empty list (`emit = true, servers = []`) so harnesses never grant all servers.
pub(super) fn profile_mcp_servers_effective(profile: &GivenProfile) -> (Vec<String>, bool, bool) {
    match &profile.mcp_servers {
        Some(list) => {
            let (clean, wild) = clean_mcp_servers(list, true);
            (clean, wild, true)
        }
        None if profile.read_only => (vec![], false, true),
        None => (vec![], false, false),
    }
}

fn is_safe_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.starts_with('/') || rel.ends_with('/') || rel.contains('\\') || rel.contains('\0') {
        return false;
    }
    rel.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
}

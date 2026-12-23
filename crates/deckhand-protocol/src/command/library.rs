//! Memory, skills, subagents, instructions, tools and templates, and the record of what changed in them.

use std::collections::BTreeMap;

use crate::{
    caller::Caller,
    id::{AdoptionId, AgentId, ChangeId, ConversationId, GrantId, NoteId, PluginId, ProjectId, ProposalId, RejectionId, SkillId, TemplateId},
    macros::{args, choice, union, wire},
    memory::{MemoryRef, NoteRef},
    text::{FileArg, HarnessId, HostPath, Line, Sha256, Text, Wall},
};

// ---- memory
args! {
    /// Without words: chats, newest first.
    pub struct MemorySearch { ; words: Line, only: MemoryKind, project: ProjectId, since: Wall, until: Wall, harness: HarnessId, model: Line, errors: bool, after: Line, limit: u32 }
    pub struct MemoryOpen { what: MemoryRef ; tools: bool, after: Line }
    /// `error`: the exact error this answers. `pin`: at every start. `keep_both`: a similar one stays.
    pub struct MemoryNote { text: Text ; replace: NoteRef, keep_both: bool, error: Text, pin: bool, owner: NoteOwner }
    pub struct MemoryForget { note: NoteRef }
    pub struct MemoryPin { note: NoteRef, pinned: bool }
    pub struct MemoryLock { note: NoteRef, locked: bool }
    pub struct MemoryMove { note: NoteRef, owner: NoteOwner }
    /// Without a query: the tables there are.
    pub struct MemorySql { ; query: Text, limit: u32 }
    pub struct MemoryRebuild { ; from_scratch: bool }
    pub struct MemorySetEnabled { on: bool }
    /// How long chats stay in the index; 0 for no limit.
    pub struct MemorySetRetention { days: u32 }
    /// Each project's agents see the other's chats and notes.
    pub struct MemoryLinkProjects { project: ProjectId, other: ProjectId, linked: bool }

    pub struct OwnedByEveryone {}
    pub struct OwnedByProject { project: ProjectId }
    pub struct OwnedByFolder { folder: HostPath }
    pub struct OwnerUnknown {}
}
choice! {
    pub enum MemoryKind { Notes, Chats, Skills }
    pub enum Speaker { User, Agent, Tool }
}
union! {
    "kind"
    /// Whose a note is, and so who finds it.
    pub enum NoteOwner {
        Everyone(OwnedByEveryone) = "everyone",
        Project(OwnedByProject) = "project",
        Folder(OwnedByFolder) = "folder",
        /// From v1, and it can't be told. Only the user and Atlas see it.
        Unknown(OwnerUnknown) = "unknown",
    }
}
wire! {
    /// `nowhere`: words that matched nothing at all. `indexed`: how much of everything was searched, in
    /// thousandths, while the index is being built.
    pub struct MemorySearchReply { hits: Vec<MemoryHit> ; nowhere: Vec<Line>, after: Line, indexed: u16 }
    /// `open`: what `memory.open` takes.
    pub struct MemoryHit { open: MemoryRef, kind: MemoryKind, title: Line, snippet: String, date: Wall ; owner: NoteOwner, owner_name: Line, harness: HarnessId, project: ProjectId, turns: u32, failed_calls: u32 }
    pub struct MemoryOpenReply { what: MemoryRef, title: Line, text: String, date: Wall ; note: NoteRow, after: Line, turns: Vec<TurnRow> }
    pub struct TurnRow { turn: u32, speaker: Speaker, first_line: String }
    pub struct NoteRow { note: NoteRef, text: Text, date: Wall, owner: NoteOwner, author: Caller, pinned: bool, locked: bool ; owner_name: Line, chats: Vec<ConversationId>, error: Text }
    pub struct NoteReply { note: NoteRef, owner: NoteOwner ; change: ChangeId }
    /// The chat where it was said stays, and this says which.
    pub struct ForgetReply { note: NoteId, change: ChangeId ; still_in: Vec<ConversationId> }
    pub struct SqlReply { columns: Vec<String>, rows: Vec<Vec<serde_json::Value>>, truncated: bool ; tables: BTreeMap<String, Vec<String>> }
    pub struct ChangeReply { change: ChangeId }
}

// ---- skills
args! {
    pub struct SkillList { ; status: SkillStatus, project: ProjectId, native: bool, edit: SkillId }
    pub struct SkillWrite { skill: SkillId, op: SkillOp ; description: Line, body: Text, version: u32, scope: ToolScope, locked: bool, why: Line }
    pub struct SkillLint { text: Text }
    pub struct SkillGraduate { skill: SkillId ; version: u32, pinned: bool }
    pub struct SkillScope { skill: SkillId, scope: ToolScope ; version: u32, atlas_may_change: bool }
    /// `files`: the hash of its other files, as the user saw them. Without `skill`: all of them.
    pub struct SkillTrust { ; skill: SkillId, files: Sha256 }
    pub struct SkillVerify { skill: SkillId ; project: ProjectId, run: bool, checks: Sha256 }
    pub struct SkillRemove { skill: SkillId ; native: FileArg, version: u32, links_too: bool }
    pub struct SkillPurge { skill: SkillId ; version: u32 }
    pub struct SkillRecordUse { skill: SkillId ; version: u32, asked_by_user: bool }
    /// Without `digest`: what it would do. Without `source`: every one that isn't in Deckhand yet.
    pub struct SkillAdopt { ; source: FileArg, digest: Sha256, name: SkillId, scope: ToolScope, archive_source: bool, links_too: bool, except: Vec<SkillId> }
    /// Everywhere, if nothing is named.
    pub struct ToolScope { ; projects: Vec<ProjectId>, harnesses: Vec<HarnessId>, models: Vec<Line> }
}
choice! {
    pub enum SkillStatus { Draft, Active, Stale, Archived }
    pub enum SkillOp { Add, Update, Archive, Unarchive }
    pub enum CheckState { NotRun, Running, Passed, Failed }
}
wire! {
    pub struct SkillListReply { skills: Vec<SkillRow>, native: Vec<NativeRow> }
    pub struct SkillRow {
        skill: SkillId, description: Line, version: u32, status: SkillStatus, by_agent: bool, locked: bool, pinned: bool, uses: u64, scope: ToolScope, files_trusted: bool
        ; last_used: Wall, path: HostPath, hash: Sha256, text: Text, shadowed_by: Vec<Line>
    }
    /// A skill, subagent or instruction file that a harness keeps itself.
    pub struct NativeRow { name: Line, harness: HarnessId, path: HostPath, in_deckhand: bool, can_archive: bool ; description: Line, account: Line, is_link: bool }
    pub struct SkillReply { skill: SkillId, version: u32, status: SkillStatus ; change: ChangeId, proposal: ProposalId }
    pub struct LintReply { problems: Vec<Line> }
    pub struct SkillVerifyReply { problems: Vec<Line>, checks: Vec<Vec<String>>, digest: Sha256, state: CheckState ; output: Text }
    pub struct AdoptReply { items: Vec<AdoptRow>, digest: Sha256, done: bool ; change: ChangeId, proposal: ProposalId }
    pub struct AdoptRow { name: Line, source: HostPath, to: HostPath ; skipped: Line, backup: AdoptionId, links_removed: Vec<HostPath> }
}

// ---- subagents
args! {
    pub struct SubagentList { ; edit: Line }
    /// Without a field, it stays as it is. `text` replaces the whole file.
    pub struct SubagentSet { role: Line, scope: ProfileScope ; text: Text, fields: ProfileFields, reset: bool, hash: Sha256 }
    pub struct SubagentCreate { role: Line, scope: ProfileScope ; template: Line, fields: ProfileFields, body: Text }
    pub struct SubagentClone { from: Line, from_scope: ProfileScope, role: Line, scope: ProfileScope }
    pub struct SubagentDelete { role: Line, scope: ProfileScope ; hash: Sha256 }
    pub struct SubagentArchive { role: Line, scope: ProfileScope, archived: bool ; hash: Sha256 }
    pub struct SubagentPurge { role: Line, scope: ProfileScope }
    /// Without `source`: every one that isn't in Deckhand yet.
    pub struct SubagentAdopt { scope: ProfileScope ; source: FileArg, role: Line, archive_source: bool }
    pub struct ProfileFields {
        ; description: Line, mode: Line, model: Line, thinking: Line, fallback_models: Vec<Line>, other_provider: bool, tools: Vec<Line>, without_tools: Vec<Line>,
          skills: Vec<SkillId>, mcp_servers: Vec<Line>, harnesses: Vec<HarnessId>, projects: Vec<ProjectId>, background: bool, timeout_ms: u64
    }
    pub struct ProfileEverywhere {}
    pub struct ProfileInProject { project: ProjectId }
}
union! {
    "kind"
    pub enum ProfileScope {
        Everywhere(ProfileEverywhere) = "everywhere",
        Project(ProfileInProject) = "project",
    }
}
wire! {
    pub struct SubagentListReply { profiles: Vec<ProfileRow>, native: Vec<NativeRow>, templates: Vec<Line> }
    pub struct ProfileRow { role: Line, scope: ProfileScope, builtin: bool, customized: bool, archived: bool, read_only: bool, fields: ProfileFields, path: HostPath ; hash: Sha256, text: Text, default_text: Text, shadowed_by: Vec<Line> }
    pub struct ProfileReply { role: Line, path: HostPath ; hash: Sha256, change: ChangeId }
}

// ---- instructions, tools and templates
args! {
    pub struct LibraryInstructions {}
    pub struct LibraryInstructionsSet { harness: InstructionTarget ; text: Text, mode: InstructionMode, hash: Sha256 }
    pub struct LibraryInstructionsAdopt { source: FileArg, harness: InstructionTarget ; mode: InstructionMode, archive_source: bool, digest: Sha256, links_too: bool }
    /// What each harness is told, and with `apply` writes it where they read it.
    pub struct LibraryInstructionPlan { ; project: ProjectId, harness: HarnessId, apply: bool }
    pub struct LibraryTools { ; project: ProjectId, harness: HarnessId, model: Line, kind: Line, trace: Line, compare: bool }
    pub struct LibraryToolActivate { choices: Vec<ToolChoice> ; project: ProjectId }
    pub struct LibraryToolPolicy { managed_only: Inherited ; project: ProjectId }
    pub struct LibraryPromptCreate { harness: HarnessId, name: Line, scope: ProfileScope ; from: Line }
    pub struct LibraryTemplateSave { name: Line, harness: HarnessId ; template: TemplateId, model: Line, choices: Vec<ToolChoice>, created_from: ProjectId, sync: bool }
    pub struct LibraryTemplateApply { template: TemplateId, project: ProjectId ; pinned: bool, preview: bool }
    pub struct LibraryTemplateSync { template: TemplateId ; preview: bool }
    pub struct LibraryTemplateUnlink { project: ProjectId }
    pub struct LibraryAdoptions {}
    pub struct LibraryAdoptionRestore { backup: AdoptionId ; remove_copy: bool, overwrite: bool }
    pub struct LibraryAdoptionPurge { backup: AdoptionId }

    pub struct ToolChoice { tool: Line, set: Inherited }
    pub struct ForEveryHarness {}
    pub struct ForOneHarness { harness: HarnessId }
}
choice! {
    pub enum InstructionMode { Inherit, Append, Replace }
    pub enum Inherited { Inherit, On, Off }
}
union! {
    "kind"
    pub enum InstructionTarget {
        Everyone(ForEveryHarness) = "everyone",
        Harness(ForOneHarness) = "harness",
    }
}
wire! {
    pub struct InstructionsReply { files: Vec<InstructionRow>, native: Vec<NativeRow> }
    pub struct InstructionRow { target: InstructionTarget, mode: InstructionMode, path: HostPath, text: Text, hash: Sha256, tokens: u64 }
    pub struct InstructionReply { path: HostPath, hash: Sha256 ; change: ChangeId, proposal: ProposalId, backup: AdoptionId }
    pub struct InstructionPlanReply { plans: Vec<InstructionPlanRow> }
    pub struct InstructionPlanRow { harness: HarnessId, layers: Vec<Line>, text: Text, digest: Sha256, up_to_date: bool ; to: HostPath, failed: Line }
    pub struct ToolsReply { tools: Vec<ToolRow> }
    pub struct ToolRow { tool: Line, name: Line, kind: Line, on: bool, managed: bool, locked: bool, state: ToolState ; harnesses: Vec<HarnessId>, reason: Line, next_step: Line, project: ProjectId }
    pub struct TemplateReply { template: TemplateId ; change: ChangeId, projects: Vec<TemplateProjectRow> }
    pub struct TemplateProjectRow { project: ProjectId, applied: Vec<Line>, blocked: Vec<Line>, overridden: Vec<Line> }
    pub struct AdoptionsReply { backups: Vec<AdoptionRow> }
    pub struct AdoptionRow { backup: AdoptionId, kind: Line, source: HostPath, to: HostPath, at: Wall, restored: bool, archived: bool ; harness: HarnessId }
}
choice! {
    pub enum ToolState { Configured, Loaded, PendingReload, RestartRequired, ManagedElsewhere, Unavailable, NotKnown }
}

// ---- the ledger, proposals and grants
args! {
    pub struct LedgerList { ; kind: LedgerKind, limit: u32, after: ChangeId }
    pub struct LedgerCheck { ; kind: LedgerKind }
    pub struct LedgerRecord { kind: LedgerKind, path: FileArg ; why: Line, summary: Line }
    pub struct LedgerUndo { what: UndoWhat }
    pub struct ProposalList { ; limit: u32 }
    pub struct ProposalApprove { proposal: ProposalId ; scope: ToolScope }
    pub struct ProposalDismiss { proposal: ProposalId ; remember: bool, reason: Line }
    pub struct ProposalRejected {}
    pub struct ProposalRestore { rejection: RejectionId }
    pub struct GrantCreate { harness: HarnessId, profile: Line, actions: Vec<GrantAction>, targets: Vec<Line>, lasts: GrantLasts }
    pub struct GrantList { ; ended_too: bool }
    pub struct GrantPause { grant: GrantId }
    pub struct GrantResume { grant: GrantId }
    pub struct GrantRevoke { grant: GrantId }
    pub struct GrantNarrow { grant: GrantId ; actions: Vec<GrantAction>, targets: Vec<Line> }
    pub struct GrantUndoGroup { group: ChangeId }

    pub struct UndoChange { change: ChangeId }
    pub struct UndoSince { since: Wall }
}
choice! {
    pub enum LedgerKind { Plugin, Skill, Memory, Prompt, Tools, Grant, Settings }
    pub enum LedgerState { Active, Pending, Reverted, ChangedOutside }
    pub enum GrantAction { Layout, Theme, Keybinding, PluginSource, Skill, Subagent, Instructions, Memory }
    pub enum GrantLasts { Once, Session, UntilRevoked }
    pub enum GrantState { Active, Paused, Suspended, Ended }
}
union! {
    "kind"
    pub enum UndoWhat {
        Change(UndoChange) = "change",
        Since(UndoSince) = "since",
    }
}
wire! {
    pub struct LedgerReply { changes: Vec<LedgerRow> ; recovered: Line }
    pub struct LedgerRow { change: ChangeId, kind: LedgerKind, state: LedgerState, path: Line, by: Caller, at: Wall, undoable: bool ; why: Line, summary: Line }
    pub struct LedgerCheckReply { checked: u64, changed_outside: Vec<Line> }
    pub struct UndoReply { undone: Vec<ChangeId>, skipped: Vec<Line> }
    pub struct ProposalsReply { proposals: Vec<ProposalRow> }
    pub struct ProposalRow { proposal: ProposalId, kind: Line, summary: Line, at: Wall, scope: ToolScope ; why: Line, preview: Text, target: Line, sessions: u32, similar_to: ProposalId, conflict: Line, agent: AgentId, plugin: PluginId }
    pub struct ProposalReply { proposal: ProposalId ; change: ChangeId, rejection: RejectionId, warning: Line }
    pub struct RejectedReply { rejected: Vec<RejectedRow> }
    pub struct RejectedRow { rejection: RejectionId, summary: Line, at: Wall ; reason: Line }
    pub struct GrantReply { grant: GrantId }
    pub struct GrantsReply { grants: Vec<GrantRow>, groups: Vec<GrantGroupRow> }
    pub struct GrantRow { grant: GrantId, harness: HarnessId, profile: Line, actions: Vec<GrantAction>, targets: Vec<Line>, lasts: GrantLasts, state: GrantState, created: Wall ; last_used: Wall, ended: Wall }
    pub struct GrantGroupRow { group: ChangeId, grant: GrantId, target: Line, opened: Wall, changes: u32, undone: bool }
}

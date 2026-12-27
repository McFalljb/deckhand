//! Memory, skills, agent profiles, instructions, tools and templates, and the record of what changed in them.

use std::collections::BTreeMap;

use super::{CommandName, agents::Applies};
use crate::{
    activity::NonEmpty,
    caller::Caller,
    id::{AdoptionId, AgentId, ChangeId, ConversationId, GrantId, NoteId, PluginId, ProjectId, ProposalId, RejectionId, SkillId, TemplateId, TimelineId},
    macros::{args, checked, choice, union, wire},
    memory::{BlockRef, EntryRef, MemoryRef, NoteOrEntry, NoteRef},
    number::{Count, Positive},
    text::{FileArg, HarnessId, HostPath, Line, Sha256, SomeLine, SomeText, Text, Wall},
    version::OrNew,
    which::{ForOneHarness, FromSource, OneSkill, OrAll, Place, TemplatePlace, TheseHarnesses, ThesePlaces, TheseTools, ToolPlace},
};

// ---- memory
args! {
    /// Without words: what is newest first, and only chats unless `only` says otherwise. `errors`: only chats in which a call failed.
    pub struct MemorySearch { ; words: SomeLine, only: MemoryKind, project: ProjectId, since: Wall, harness: HarnessId, model: Line, errors: bool, after: Line, limit: Positive }
    pub struct MemoryOpen { what: MemoryRef ; tools: bool, after: Line }
    /// `error`: the exact error this answers. `pin`: at every start. `keep_both`: a similar one stays. Without `owner` it
    /// is the caller's own project's, and never everyone's.
    pub struct MemoryNote { text: SomeText ; replace: NoteRef, keep_both: bool, error: Text, pin: bool, owner: NoteOwner }
    pub struct MemoryForget { what: NoteOrEntry }
    /// One line of at most 280 bytes. Without `project`: the caller's own, and of the user and Atlas it is Atlas's.
    pub struct MemoryLog { text: SomeText ; project: ProjectId }
    /// `summary`: one line of at most 280 bytes, made from the two halves that the block was told with.
    pub struct MemoryNap { block: BlockRef, summary: SomeText }
    /// That block and all above it are summed up anew. No entry changes.
    pub struct MemoryForgetBlock { block: BlockRef }
    pub struct MemoryPin { note: NoteRef, pinned: bool }
    pub struct MemoryLock { note: NoteRef, locked: bool }
    pub struct MemoryMove { note: NoteRef, owner: NoteOwner }
    /// What `ledger.undo` does with a change of a note: it is as it was before that. What was forgotten comes back only so.
    pub struct MemoryUndo { change: ChangeId }
    /// Without a query: the tables there are. `conversation`: only that one is looked at, however many newer ones there are.
    pub struct MemorySql { ; query: SomeText, conversation: ConversationId, limit: Positive }
    /// Writes all notes and timelines down as Markdown, for a person to read: a file for each owner, in a folder where none of them is yet.
    /// Nothing ever reads them again.
    pub struct MemoryExport { folder: HostPath }
    pub struct MemoryRebuild { ; from_scratch: bool }
    pub struct MemorySetEnabled { on: bool }
    /// How long chats stay in the index; 0 for no limit.
    pub struct MemorySetRetention { days: u32 }
    /// Each project's agents see the other's chats and notes.
    pub struct MemoryLinkProjects { project: ProjectId, other: ProjectId, linked: bool }

    pub struct OwnedByEveryone {}
    pub struct OwnedByProject { project: ProjectId }
    pub struct OwnedByFolder { folder: FileArg }
    pub struct OwnerUnknown {}
}
checked! {
    /// At most one of these. `block`: its two halves, as they are now. `timeline`: that very one, like an older one of a project. `pending`:
    /// which ones wait for a summary, of all that the caller may write to. Without any: as with `memory.log`.
    pub struct MemoryTimeline { ; block: BlockRef, timeline: TimelineId, project: ProjectId, pending: bool }
}
impl MemoryTimeline {
    pub fn check(&self) -> Result<(), &'static str> {
        let said = [self.block.is_some(), self.timeline.is_some(), self.project.is_some(), self.pending == Some(true)];
        if said.into_iter().filter(|it| *it).count() > 1 { Err("say only one of `block`, `timeline`, `project` and `pending`") } else { Ok(()) }
    }
}
choice! {
    /// `Timelines`: their entries. A summary is never found, since the entries under it are.
    pub enum MemoryKind { Notes, Chats, Skills, Timelines }
    pub enum Speaker { User, Agent, Tool }
    pub enum LineKind {
        Entry,
        /// Of a block.
        Summary,
        /// Its block has no summary yet, so this is its first and its last entry.
        Preview,
        /// An entry whose text was forgotten.
        Forgotten,
    }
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
    /// `nowhere`: words that are in nothing that whoever asks may see. `indexed`: how much of everything was searched, in
    /// thousandths, while the index is being built. `so_far`: the same in words. It has numbers only for who sees everything.
    pub struct MemorySearchReply { hits: Vec<MemoryHit> ; nowhere: Vec<Line>, after: Line, indexed: u16, so_far: Line }
    /// `open`: what `memory.open` takes.
    pub struct MemoryHit { open: MemoryRef, kind: MemoryKind, title: Line, snippet: String, date: Wall ; owner: NoteOwner, owner_name: Line, harness: HarnessId, project: ProjectId, turns: u32, failed_calls: u32, pinned: bool, locked: bool }
    /// `what`: what this is. Of a chat, the turns that were really read, which can be fewer than were asked for: it says
    /// them also when there was nothing in them.
    pub struct MemoryOpenReply { what: MemoryRef, title: Line, text: String, date: Wall ; note: NoteRow, after: Line, turns: Vec<TurnRow> }
    pub struct TurnRow { turn: u32, speaker: Speaker, first_line: String }
    pub struct NoteRow { note: NoteRef, text: Text, date: Wall, owner: NoteOwner, author: Caller, pinned: bool, locked: bool ; owner_name: Line, chats: Vec<ConversationId>, error: Text }
    pub struct NoteReply { note: NoteRef, owner: NoteOwner ; change: ChangeId }
    /// The chat where it was said stays, and this says which. `also`: other notes that say the same to some of the same agents. They stay.
    /// `note`: that it was, if it wasn't an entry of a timeline. `entries`: what becomes of entries that say the same.
    pub struct ForgetReply { change: ChangeId ; note: NoteId, still_in: Vec<ConversationId>, also: Vec<NoteRef>, entries: Line }
    /// `nap`: the block that is summed up next, if one waits and the caller may do that.
    pub struct LogReply { entry: EntryRef ; nap: NapTask }
    pub struct NapReply { ; nap: NapTask }
    pub struct NapTask { block: BlockRef, halves: Vec<TimelineLine> }
    /// An `entry`, or a `block`. `at`: of an entry.
    pub struct TimelineLine { kind: LineKind, text: String ; entry: EntryRef, block: BlockRef, at: Wall }
    /// `lines`: the oldest first. Without `timeline` there is none yet. Without `owner` it is Atlas's. `older`: others of the same project, from before
    /// two folders became one. They can be read, and nobody adds to them. `waiting`: for `pending`.
    pub struct TimelineReply { lines: Vec<TimelineLine> ; timeline: TimelineId, owner: NoteOwner, nap: NapTask, older: Vec<TimelineId>, waiting: Vec<TimelineWaiting> }
    /// `blocks`: so many wait. Of the first twenty timelines with their `nap`.
    pub struct TimelineWaiting { timeline: TimelineId, blocks: u32 ; owner: NoteOwner, nap: NapTask }
    /// `block`: as it is named from now on. `waiting`: so many were taken back, with those above it.
    pub struct ForgetBlockReply { block: BlockRef, waiting: u32, change: ChangeId }
    /// `truncated`: there are more rows than these. `chats_left_out`: there are more chats, or entries of timelines, than one query looks
    /// at, so a count can be too low.
    pub struct SqlReply { columns: Vec<String>, rows: Vec<Vec<Cell>>, truncated: bool, chats_left_out: bool ; tables: BTreeMap<String, Vec<String>> }
    pub struct ChangeReply { ; change: ChangeId, proposal: ProposalId }
    /// `files`: so many were written.
    pub struct MemoryExportReply { files: Count }
}

/// A value of `memory.sql`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(untagged)]
pub enum Cell {
    Number(f64),
    Text(String),
    Nothing(()),
}
crate::id::no_ids!(Cell);

impl Cell {
    /// A whole number, as its digits if JavaScript would round it.
    pub fn whole(n: i64) -> Self {
        let exact = Count::new(n.unsigned_abs()).is_some();
        if exact { Self::Number(n as f64) } else { Self::Text(n.to_string()) }
    }
}
#[cfg(test)]
impl crate::sample::Sample for Cell {
    fn sample(from: &mut crate::sample::Source) -> Self {
        match from.byte() % 3 {
            0 => Self::whole(from.number() as i64),
            1 => Self::Text(String::sample(from)),
            _ => Self::Nothing(()),
        }
    }
}

// ---- skills
args! {
    pub struct SkillList { ; status: SkillStatus, project: ProjectId, native: bool, edit: SkillId }
    pub struct SkillLint { text: SomeText }
    /// `files`: the hash of the other files as the user saw them, of that skill or of all of them.
    pub struct SkillTrust { which: OrAll<OneSkill> ; files: Sha256 }
    pub struct SkillVerify { skill: SkillId ; project: ProjectId, run: bool, checks: Sha256 }
    pub struct SkillRemove { skill: SkillId ; native: FileArg, version: Positive, links_too: bool }
    pub struct SkillPurge { skill: SkillId ; version: Positive }
    pub struct SkillRecordUse { skill: SkillId ; version: Positive, asked_by_user: bool }
    /// Without `digest`: what it would do. `all`: every one that isn't in Deckhand yet, but for those in `except`.
    /// `scope`: where it is offered from then on.
    pub struct SkillAdopt { which: OrAll<FromSource>, scope: OrAll<ToolScope> ; digest: Sha256, name: SkillId, archive_source: bool, links_too: bool, except: Vec<SkillId> }
}
checked! {
    /// `version`, `hash`: of the text it was made from. One of them has to be there for what changes one that there is, so
    /// that nobody's edit is lost. `evidence`: what showed that it is needed. `scope`: where it is
    /// offered. A new one has to say it. Otherwise it stays as it is without one, and is all of it with one.
    pub struct SkillWrite { skill: SkillId, op: SkillOp ; description: Line, body: Text, version: Positive, hash: Sha256, scope: OrAll<ToolScope>, locked: bool, evidence: Text, why: Line }
    /// `version`, `hash`: of the draft that was read, and one of them is there.
    pub struct SkillGraduate { skill: SkillId ; version: Positive, hash: Sha256, pinned: bool, why: Line }
    /// What isn't said stays as it is, and one of the two is. `scope`: all of it, instead of the one there is.
    pub struct SkillScope { skill: SkillId ; scope: OrAll<ToolScope>, atlas_may_change: bool, version: Positive, hash: Sha256 }
    /// Only in these projects and folders, with these harnesses, for these models. `folders`: those that are no project here.
    /// Together they are one list: being in any of the two is enough. What isn't named doesn't matter, so at least one of all
    /// these is. Everywhere is `{"all": true}`.
    pub struct ToolScope { ; projects: NonEmpty<ProjectId>, folders: NonEmpty<FileArg>, harnesses: NonEmpty<HarnessId>, models: NonEmpty<Line> }
}
impl SkillWrite {
    pub fn check(&self) -> Result<(), &'static str> {
        match self.op {
            SkillOp::Add if self.scope.is_none() => Err("say where a new skill is offered: a `scope`"),
            SkillOp::Update | SkillOp::Archive | SkillOp::Unarchive if self.version.is_none() && self.hash.is_none() => Err(WHICH_TEXT),
            _ => Ok(()),
        }
    }
}
impl SkillGraduate {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.version.is_none() && self.hash.is_none() { Err(WHICH_TEXT) } else { Ok(()) }
    }
}
const WHICH_TEXT: &str = "say which text of the skill you read, by its `version` or `hash`, so that nobody's edit is lost";
impl SkillScope {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.scope.is_some() || self.atlas_may_change.is_some() { Ok(()) } else { Err("say a `scope`, or `atlas_may_change`") }
    }
}
impl ToolScope {
    pub fn check(&self) -> Result<(), &'static str> {
        let named = self.projects.is_some() || self.folders.is_some() || self.harnesses.is_some() || self.models.is_some();
        if named { Ok(()) } else { Err("name `projects`, `folders`, `harnesses` or `models`, or say `all`: true") }
    }
}
choice! {
    pub enum SkillStatus { Draft, Active, Stale, Archived }
    /// Whose a skill is.
    pub enum SkillOrigin {
        /// Deckhand's own: it comes with each version, and nobody edits it.
        Deckhand,
        /// It came with Deckhand to begin with. The user edits it, switches it off, and sets it back.
        StartingPoint,
        User,
    }
    pub enum SkillOp { Add, Update, Archive, Unarchive }
    pub enum CheckState { NotRun, Running, Passed, Failed }
}
choice! {
    pub enum NativeKind { Skill, AgentProfile, Instructions, McpServer, Plugin }
}
wire! {
    /// `as_of`: when the files were last read. `problem`: why not all of them could be: something can be missing here, or be as it was before.
    pub struct SkillListReply { skills: Vec<SkillRow>, native: Vec<NativeRow> ; as_of: Wall, problem: Line }
    /// Without `scope`: what its file says of that can't be read, so it is offered to nobody. `other_projects`: how many
    /// more projects and folders there are in it.
    pub struct SkillRow {
        skill: SkillId, origin: SkillOrigin, description: Line, version: u32, status: SkillStatus, by_agent: bool, locked: bool, pinned: bool, uses: Count, files: SkillFiles, atlas_may_change: bool
        ; scope: OrAll<ToolScope>, last_used: Wall, path: HostPath, hash: Sha256, text: Text, evidence: Text, other_projects: u32, for_this_project: bool, shadowed_by: Vec<Shadow>
    }
    /// The files beside a skill. `changed`: since they were trusted.
    pub struct SkillFiles { count: u32, bytes: Count, trusted: bool, changed: bool ; hash: Sha256 }
    /// A harness's own of the same name. `wins`: it is the one an agent gets. `path`: only at this machine.
    pub struct Shadow { harness: HarnessId, wins: bool ; path: HostPath, account: Line }
    /// What a harness keeps itself. `also`: harnesses that read the same one. `path`, and `links`, the other paths that lead
    /// to it: only at this machine. `under_link`: so it can't be archived. `on`: of a plugin. `transport`: of an MCP server.
    pub struct NativeRow {
        kind: NativeKind, name: Line, harness: HarnessId, in_deckhand: bool, can_archive: bool
        ; path: HostPath, description: Line, account: Line, is_link: bool, under_link: bool, can_remove: bool, also: Vec<HarnessId>, files: Vec<String>, links: Vec<HostPath>, format: Line, project: ProjectId, shadows: bool, tokens: Count, on: bool, transport: Line
    }
    pub struct SkillReply { skill: SkillId, version: u32, status: SkillStatus ; change: ChangeId, proposal: ProposalId }
    pub struct SkillsTrusted { trusted: Vec<SkillId>, failed: Vec<SkillProblem> ; proposal: ProposalId }
    pub struct SkillProblem { skill: SkillId, why: Line }
    pub struct LintReply { problems: Vec<Line> }
    pub struct SkillVerifyReply { problems: Vec<Line>, checks: Vec<Vec<String>>, digest: Sha256, state: CheckState ; found: Vec<Line>, missing: Vec<Line>, last: CheckRun }
    /// `head`: the commit it ran on.
    pub struct CheckRun { state: CheckState, at: Wall, results: Vec<CheckResult> ; head: Line, summary: Line }
    pub struct CheckResult { command: Line, state: CheckState, output: Text, truncated: bool }
    pub struct AdoptReply { items: Vec<AdoptRow>, digest: Sha256, done: bool ; change: ChangeId, proposal: ProposalId }
    /// `skipped`, `failed`: why. `links_kept`: they lead there and weren't ours to remove.
    pub struct AdoptRow {
        name: Line, source: HostPath, to: HostPath, can_archive: bool, archived: bool
        ; harness: HarnessId, account: Line, description: Line, bytes: Count, files: Vec<String>, files_trusted: bool, under_link: bool,
          skipped: Line, failed: Line, backup: AdoptionId, links_removed: Vec<HostPath>, links_kept: Vec<HostPath>
    }
}

// ---- agent profiles: what a subagent is started as
args! {
    pub struct AgentProfileList { ; edit: Line }
    /// Without a field, it stays as it is. `text` replaces the whole file.
    pub struct AgentProfileSet { role: Line, scope: ProfileScope ; text: Text, fields: ProfileFields, reset: bool, hash: Sha256 }
    pub struct AgentProfileClone { from: Line, from_scope: ProfileScope, role: Line, scope: ProfileScope }
    pub struct AgentProfileRemove { role: Line, scope: ProfileScope ; hash: Sha256 }
    pub struct AgentProfileArchive { role: Line, scope: ProfileScope, archived: bool ; hash: Sha256 }
    pub struct AgentProfilePurge { role: Line, scope: ProfileScope }
    /// `all`: every one that isn't in Deckhand yet.
    pub struct AgentProfileAdopt { which: OrAll<FromSource>, scope: ProfileScope ; role: Line, archive_source: bool, digest: Sha256 }
    /// `harnesses`, `projects`: whose agents can start it, and where. `tools`: `all` is whatever its harness gives it. In
    /// what the core sends, one of these three that isn't there is `all`. An empty list of the others is none. `may_start_agents`: one that
    /// an agent starts may start others itself. Without it, it can't.
    #[derive(Default)]
    pub struct ProfileFields {
        ; description: Line, mode: Line, model: Line, thinking: Line, fallback_models: Vec<Line>, other_provider: bool, tools: OrAll<TheseTools>, without_tools: Vec<Line>,
          skills: Vec<SkillId>, mcp_servers: Vec<Line>, harnesses: OrAll<TheseHarnesses>, projects: OrAll<ThesePlaces>, background: bool, timeout_ms: Count, may_start_agents: bool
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
checked! {
    /// `fields` has to say the `harnesses`. What else it doesn't say is as in `template`. Without `projects` there either,
    /// it is wherever `scope` says, and without `tools` it has what its harness gives it.
    pub struct AgentProfileCreate { role: Line, scope: ProfileScope ; template: Line, fields: ProfileFields, body: Text }
}
impl AgentProfileCreate {
    pub fn check(&self) -> Result<(), &'static str> {
        let said = self.fields.as_ref().is_some_and(|fields| fields.harnesses.is_some());
        if said { Ok(()) } else { Err("say who can start it: the `harnesses` in `fields`") }
    }
}
wire! {
    /// `as_of`, `problem`: as in `SkillListReply`.
    pub struct AgentProfileListReply { profiles: Vec<ProfileRow>, native: Vec<NativeRow>, templates: Vec<ProfileTemplate> ; as_of: Wall, problem: Line }
    pub struct ProfileTemplate { template: Line, title: Line, fields: ProfileFields }
    /// `text`: of the whole file, so with the lines of its head that aren't among `fields`. `path`: only at this machine.
    /// `problems`: what in it can't be read. If that is where it is offered, it is offered to nobody; if it is its mode, it only reads.
    pub struct ProfileRow {
        role: Line, scope: ProfileScope, builtin: bool, customized: bool, read_only: bool, fields: ProfileFields, tokens: Count, problems: Vec<Line>
        ; path: HostPath, title: Line, archived: Wall, hash: Sha256, text: Text, default_text: Text, shadowed_by: Vec<Shadow>
    }
    pub struct ProfileReply { role: Line, path: HostPath ; hash: Sha256, change: ChangeId }
}

// ---- instructions, tools and templates
args! {
    pub struct LibraryInstructions {}
    pub struct LibraryInstructionsSet { harness: InstructionTarget ; text: Text, mode: InstructionMode, hash: Sha256 }
    pub struct LibraryInstructionsAdopt { source: FileArg, harness: InstructionTarget ; mode: InstructionMode, archive_source: bool, digest: Sha256, links_too: bool }
    /// Without `harness`: each one's. Without `project`: what is told where there is none.
    pub struct LibraryInstructionPlan { ; project: ProjectId, harness: HarnessId }
    pub struct LibraryInstructionApply { which: OrAll<ForOneHarness>, place: Place }
    /// Without `place`: the default.
    pub struct LibraryTools { ; place: ToolPlace, harness: HarnessId, model: Line, kind: Line, trace: Line, compare: bool }
    /// One change with one undo: if one of the choices can't be made, none is. The defaults are made first, whatever
    /// their place in the list, so that another place's choice is measured by the new one.
    pub struct LibraryToolActivate { choices: NonEmpty<PlacedChoice> }
    pub struct LibraryToolPolicy { managed_only: Inherited, place: Place }
    pub struct LibraryPromptCreate { harness: HarnessId, name: Line, scope: ProfileScope ; from: Line }
    /// Whatever follows it keeps what it has, until `library.template_sync`: that writes into projects, and takes another
    /// permission.
    pub struct LibraryTemplateSave { name: Line, harness: HarnessId ; template: TemplateId, model: Line, choices: Vec<ToolChoice>, created_from: ProjectId }
    /// `pinned`: the place keeps what the template is now. If not, it follows every later edit of it.
    pub struct LibraryTemplateApply { template: TemplateId, place: TemplatePlace, pinned: bool ; preview: bool }
    pub struct LibraryTemplateSync { template: TemplateId ; preview: bool }
    pub struct LibraryTemplateUnlink { place: TemplatePlace }
    pub struct LibraryAdoptions {}
    pub struct LibraryAdoptionRestore { backup: AdoptionId ; remove_copy: bool, overwrite: bool }
    pub struct LibraryAdoptionPurge { backup: AdoptionId }

    /// Of a template or a recipe, which says elsewhere what it is used in.
    pub struct ToolChoice { tool: Line, set: Inherited }
    pub struct PlacedChoice { tool: Line, set: Inherited, place: ToolPlace }
    pub struct ForEveryHarness {}
}
choice! {
    pub enum InstructionMode { Inherit, Append, Replace }
    pub enum Inherited { Inherit, On, Off }
    pub enum InstructionWarning {
        /// It is too long, so its end never reaches the harness.
        CutOff,
        /// Longer than what this harness is known to take.
        TooLong,
        /// The harness's own file isn't empty, and may say the same again.
        SaidTwice,
    }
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
    /// `path`: where the file is, or would be. Only at this machine. There is no `hash` if it isn't there. An empty one has one.
    /// `warnings`: about what a harness gets in the end, the shared text included.
    pub struct InstructionRow { target: InstructionTarget, mode: InstructionMode, text: Text, tokens: Count, read_only: bool, warnings: Vec<InstructionWarning> ; path: HostPath, hash: Sha256, note: Line }
    /// What is in force now: `bytes` and `hash` of the file, which has none of the two if there is no such file, and
    /// `mode` of a harness's own, also when only the other one was changed.
    pub struct InstructionReply { path: HostPath, bytes: Count ; hash: Sha256, mode: InstructionMode, change: ChangeId, proposal: ProposalId, backup: AdoptionId }
    pub struct InstructionPlanReply { plans: Vec<InstructionPlanRow> }
    /// `to`: where it was written, and `written`, `change`: when and by which change. `stale`: why that isn't what it
    /// would be now.
    pub struct InstructionPlanRow { harness: HarnessId, layers: Vec<InstructionLayer>, conflicts: Vec<Line>, applies: Applies, text: Text, digest: Sha256, up_to_date: bool ; to: HostPath, written: Wall, change: ChangeId, stale: Line, failed: Line }
    /// There is no `hash` if the file isn't there. `path`: only at this machine.
    pub struct InstructionLayer { kind: LayerKind, delivery: Delivery, bytes: Count ; path: HostPath, hash: Sha256, reason: Line }
    pub struct ToolsReply { tools: Vec<ToolRow>, managed_only: ManagedOnly ; trace: Vec<ToolElsewhere>, compare: Vec<ToolElsewhere> }
    pub struct ManagedOnly { everywhere: bool, here: Inherited, on: bool }
    /// `why`: the first rule that decided it, and `steps`: every one that was asked.
    pub struct ToolRow {
        tool: Line, name: Line, kind: Line, on: bool, managed: bool, locked: bool, state: ToolState, everywhere: Inherited, here: Inherited, applies: Applies
        ; owner: Line, origin: Line, version: Line, harnesses: Vec<HarnessId>, why: ToolRule, reason: Line, next_step: Line, project: ProjectId, steps: Vec<ToolStep>
    }
    pub struct ToolStep { step: Line, outcome: Line }
    /// How a tool is in one place.
    pub struct ToolElsewhere { tool: Line, place: ToolPlace, on: bool, why: ToolRule ; reason: Line }
    pub struct PromptReply { path: HostPath ; change: ChangeId, proposal: ProposalId }
    /// `links`: the places that follow it, or the one it is used in.
    pub struct TemplateReply { template: TemplateId, rev: u32 ; change: ChangeId, proposal: ProposalId, links: Vec<TemplateLink> }
    /// `rev` counts up with every edit. `model`: the harness's own without one.
    pub struct TemplateRow { template: TemplateId, rev: u32, name: Line, harness: HarnessId, choices: Vec<ToolChoice> ; model: Line }
    /// A place that follows a template. `pinned_rev`: it keeps that revision. Without it, later edits reach it.
    /// `applied_rev`: the one its tools were set to last. `overridden`: tools that were set otherwise there.
    /// `changes`: what isn't there as the template has it, or wasn't before this was done.
    pub struct TemplateLink { place: TemplatePlace, template: TemplateId, applied_rev: u32, applied: Vec<Line>, blocked: Vec<Line>, overridden: Vec<Line>, changes: Vec<TemplateChange> ; pinned_rev: u32 }
    /// `set`: to what, and `inherit` for a tool that the template doesn't set any more. `why_not`: it isn't changed.
    pub struct TemplateChange { tool: Line, set: Inherited ; why_not: Line }
    pub struct AdoptionsReply { backups: Vec<AdoptionRow> }
    /// `name`: the last part of `source`. `source`, `to`, `links`: only at this machine.
    pub struct AdoptionRow { backup: AdoptionId, name: Line, kind: Line, at: Wall, archived: bool ; source: HostPath, to: HostPath, harness: HarnessId, account: Line, restored: Wall, links: Vec<LinkRow> }
    pub struct LinkRow { link: HostPath, to: HostPath }
}
choice! {
    pub enum LayerKind { Shared, Project, Harness, Native }
    /// How a harness gets it: from Deckhand, by itself, or not at all.
    pub enum Delivery { Managed, Native, Excluded }
    pub enum ToolRule { Missing, Unsupported, External, Restricted, Lock, Project, Template, Global }
    pub enum ToolState { Configured, Loaded, PendingReload, RestartRequired, ManagedElsewhere, Unavailable, NotKnown }
}

// ---- the ledger, proposals and grants
args! {
    pub struct LedgerList { ; kind: LedgerKind, limit: Positive, after: ChangeId }
    pub struct LedgerCheck { ; kind: LedgerKind, path: FileArg }
    pub struct LedgerRecord { kind: LedgerKind, path: FileArg ; why: Line, summary: Line }
    pub struct LedgerUndo { what: UndoWhat }
    pub struct ProposalList { ; limit: Positive }
    /// `scope`: all of it, instead of the one it was proposed with. Without it, that one.
    pub struct ProposalApprove { proposal: ProposalId ; scope: OrAll<ToolScope> }
    pub struct ProposalDismiss { proposal: ProposalId ; remember: bool, reason: Line }
    pub struct ProposalRejected {}
    pub struct ProposalRestore { rejection: RejectionId }
    pub struct GrantCreate { harness: HarnessId, profile: Line, actions: NonEmpty<GrantAction>, targets: NonEmpty<Line>, lasts: GrantLasts }
    pub struct GrantList { ; ended_too: bool }
    pub struct GrantPause { grant: GrantId }
    pub struct GrantResume { grant: GrantId }
    pub struct GrantRevoke { grant: GrantId }
    /// What is kept, out of what there is. Of what is left out, everything.
    pub struct GrantNarrow { grant: GrantId ; actions: NonEmpty<GrantAction>, targets: NonEmpty<Line> }
    pub struct GrantUndoGroup { group: ChangeId }

    pub struct UndoChange { change: ChangeId }
    pub struct UndoSince { since: Wall }
}
choice! {
    pub enum LedgerKind { Plugin, Skill, Memory, Prompt, Tools, Grant, Settings }
    pub enum LedgerState { Active, Pending, Reverted, ChangedOutside }
    pub enum GrantAction { Layout, Theme, Keybinding, PluginSource, Skill, AgentProfile, Instructions, Memory }
    pub enum GrantLasts { Once, Session, UntilRevoked }
    pub enum GrantGroupState { Open, Closed, Undone, Conflict }
    /// `suspended`: too many of its changes were undone. The last three say why it ended: it was for one time, for as long
    /// as Deckhand ran, or the user took it back.
    pub enum GrantState { Active, Paused, Suspended, Used, Expired, Revoked }
}
union! {
    "kind"
    pub enum UndoWhat {
        Change(UndoChange) = "change",
        Since(UndoSince) = "since",
    }
}
wire! {
    /// `unreadable`: why the record on the disk wasn't taken, and `recovered`: what was taken instead.
    /// `after`: the last of these, if there are more.
    pub struct LedgerReply { changes: Vec<LedgerRow> ; after: ChangeId, unreadable: Line, recovered: Line }
    /// `group`: with others that were made under the same grant, for `grant.undo_group`. `undone_with`: the others that
    /// `ledger.undo` takes back with it. `paths`: all of its places, if there are several. `path` says how many, also if there is no
    /// room for all. Without `by` somebody changed it past Deckhand, and `at` is when that was seen.
    pub struct LedgerRow { change: ChangeId, kind: LedgerKind, action: Line, state: LedgerState, path: Line, at: Wall, undoable: bool ; by: Caller, paths: Vec<Line>, hash: Sha256, before: Sha256, why: Line, summary: Line, group: ChangeId, undone_with: Vec<ChangeId> }
    /// `unreadable`: what nobody can say anything of, and why. It isn't among those that were checked.
    pub struct LedgerCheckReply { checked: Count, changed_outside: Vec<ChangedOutside> ; unreadable: Vec<Line> }
    /// Without `now` it is gone: the file, or the line in it that a change had written. `change`: undoing that puts back what was expected.
    pub struct ChangedOutside { path: Line, kind: LedgerKind, expected: Sha256 ; now: Sha256, change: ChangeId }
    /// `conflict`: somebody changed it since, so nothing was undone. `suspended`: the grant it was made under.
    pub struct UndoReply { undone: Vec<ChangeId>, skipped: Vec<Line> ; conflict: UndoConflict, suspended: GrantId }
    pub struct UndoConflict { target: Line, why: Line, before: Sha256, by_agent: Sha256, now: Sha256 }
    pub struct ProposalsReply { proposals: Vec<ProposalRow> }
    /// `target`: what it changes, a file by its name. `command`: what approving it runs, if that is a command.
    pub struct ProposalRow { proposal: ProposalId, kind: Line, summary: Line, at: Wall, scope: OrAll<ToolScope> ; why: Line, preview: Text, target: Line, command: OrNew<CommandName>, sessions: u32, similar_to: ProposalId, conflict: Line, room: Line, locked: bool, conversation: ConversationId, agent: AgentId, plugin: PluginId }
    pub struct ProposalReply { proposal: ProposalId ; change: ChangeId, rejection: RejectionId, warning: Line }
    pub struct RejectedReply { rejected: Vec<RejectedRow> }
    pub struct RejectedRow { rejection: RejectionId, target: Line, summary: Line, at: Wall ; reason: Line }
    pub struct GrantReply { grant: GrantId }
    /// `propose_only`: agents can't change anything by themselves now, and why.
    pub struct GrantsReply { grants: Vec<GrantRow>, groups: Vec<GrantGroupRow> ; propose_only: Line, problem: Line }
    pub struct GrantRow { grant: GrantId, harness: HarnessId, profile: Line, actions: Vec<GrantAction>, targets: Vec<Line>, lasts: GrantLasts, state: GrantState, created: Wall ; last_used: Wall, ended: Wall }
    pub struct GrantGroupRow { group: ChangeId, grant: GrantId, target: Line, opened: Wall, last: Wall, changes: u32, state: GrantGroupState }
}

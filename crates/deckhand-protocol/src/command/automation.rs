//! Jobs, services and plugins: what runs without somebody at the keyboard.

use std::collections::BTreeMap;

use crate::{
    activity::{Exit, Outcome},
    caller::Placement,
    error::Refusal,
    id::{AgentId, ChangeId, ConversationId, ExecId, GrantId, JobId, MachineId, PluginId, ProjectId, RunId, ServiceId, SessionId, TabId},
    limits::SERVICE_TOML_BYTES_MAX,
    macros::{args, checked, choice, one_of, union, wire},
    message::StreamPlace,
    number::{Count, Positive},
    plugin::{
        LogStream, ManifestAction, ManifestEvent, ManifestLayout, ManifestLinkHandler, ManifestPane, ManifestPanelOverride, ManifestTheme, PluginCall, PluginCapability, PluginStyle, RestartPolicy,
        ServiceSpec, StartPolicy, StoredValue, StyledKind,
    },
    text::{FileArg, HostPath, Line, PromptLine, Sha256, Text, Wall},
    which::{OneJob, OnePlugin, OneSession, OrAll},
};

// ---- jobs
args! {
    /// With `job`: only that one, with the text of its note.
    pub struct JobList { ; unread_only: bool, job: JobId }
    pub struct JobRuns { job: JobId ; limit: Positive }
    /// Without `run`: the last one.
    pub struct JobReport { job: JobId ; run: RunId }
    pub struct JobFollowUp { job: JobId ; run: RunId }
    pub struct JobRun { job: JobId }
    pub struct JobStop { which: OrAll<OneJob> }
    pub struct JobPause { which: OrAll<OneJob> }
    pub struct JobResume { which: OrAll<OneJob> }
    /// `hash`: of the text it was made from.
    pub struct JobSave { text: Text ; job: JobId, hash: Sha256 }
    /// Without `owner`: its folder decides whose it is.
    pub struct JobCreate { ; name: Line, schedule: Line, prompt: Text, folder: FileArg, owner: JobOwner }
    /// `run`: only that one. `handled`: the open points, too.
    pub struct JobMarkRead { which: OrAll<OneJob> ; run: RunId, handled: bool }
    pub struct JobSetEnabled { job: JobId, on: bool }
    pub struct JobTrash { job: JobId }
    /// Without `owner`: from then on its folder decides.
    pub struct JobSetOwner { job: JobId ; owner: JobOwner }
    pub struct JobOpen { job: JobId, what: JobPart }
    pub struct JobSetPiPath { ; path: HostPath }
    /// 0 switches one off, and what is left out stays as it is. The last three stop a job that went wrong, and can't be
    /// switched off.
    pub struct JobSetLimits { ; run_usd: f64, run_seconds: u32, run_turns: u32, day_usd: f64, week_usd: f64, month_usd: f64, at_once: u32, same_call: u32, silent_seconds: u32, failures: u32 }

    pub struct OwnedByAtlas {}
    pub struct OwnedByChats {}
    pub struct OwnedByNobody {}
    pub struct JobOfProject { project: ProjectId }
}
choice! {
    pub enum JobPart { Note, Report, RunFolder }
    pub enum RunStatus {
        Running, Ok, NeedsYou, Failed, Stopped, OverLimit, Timeout, Looping, Stalled, FolderMissing, Unknown,
        /// It had nothing to say.
        Quiet,
        /// What it looks at is as it was the last time.
        Unchanged,
        /// Its script found something wrong.
        CheckFailed,
        StoppedByPause, StoppedByQuit, StoppedByUpdate,
    }
    pub enum JobAccess {
        /// It changes nothing.
        Read,
        /// Only in its folder. Not possible yet: `broken` says so.
        Workspace,
        Full,
    }
    /// When a run is told of outside the list of jobs.
    pub enum JobNotify {
        Always,
        /// When it needs the user, or failed.
        Attention,
        Never,
    }
    pub enum StepKind { Script, Prompt, FollowUp, Handoff }
    pub enum HandoffStatus {
        Opened,
        /// The session of an earlier run for the same thing is still open.
        StillOpen,
        OverLimit,
        Failed,
    }
}
union! {
    "kind"
    pub enum JobOwner {
        Project(JobOfProject) = "project",
        Atlas(OwnedByAtlas) = "atlas",
        Chats(OwnedByChats) = "chats",
        /// Whatever its folder is.
        Nobody(OwnedByNobody) = "nobody",
    }
}
wire! {
    pub struct JobReply { job: JobId ; path: HostPath, run: RunId }
    /// `note`: of the one that was asked for. Only for the user at this machine's window.
    pub struct JobListReply { jobs: Vec<JobRow>, broken: Vec<BrokenNote>, paused: bool, unread: Count ; folder: HostPath, note: JobText }
    /// A job's note, byte for byte, with the line ends that it has. `hash`: of those bytes, as `JobSave` wants it.
    pub struct JobText { text: Text, hash: Sha256 }
    /// A note whose job no command can name, since it has no id, none that is one, or that of another note. So it doesn't
    /// run either, until the note is mended. `name`: that of the job, or of the file. `why`: what is wrong with it.
    pub struct BrokenNote { note: FileArg, name: Line, why: Line }
    /// Without `owner`: neither its note nor its folder says whose it is. `owner_unknown`: its note names a project that
    /// isn't listed. `folder`: where it runs, as its note says it.
    /// `schedule_words`: `schedule` as one reads it, *Weekdays at 9:00*. `last`: the last run that ended, and `current`: the
    /// one that goes on. `recent`: its last runs, a line each. `broken`: what is wrong with its note, though it has an id.
    pub struct JobRow {
        job: JobId, name: Line, schedule: Line, schedule_words: Line, enabled: bool, paused: bool, queued: bool, unread: Count, placement: Placement
        ; owner: JobOwner, owner_name: Line, owner_folder: HostPath, owner_unknown: bool, next: Wall, last: RunRow, current: CurrentRun, recent: Vec<Line>, paused_why: Line, broken: Line, warnings: Vec<Line>,
          path: HostPath, folder: Line, project: ProjectId, note: JobNote
    }
    /// What its note says of a run, if it can be read. `run_seconds` and `run_turns`: the most it may take, if that isn't
    /// what `job.set_limits` says. `prompt`: of its first step that has one, on one line, at most 240 bytes and without
    /// secrets. The steps themselves are in the note.
    pub struct JobNote { access: JobAccess, notify: JobNotify, steps: u32 ; model: Line, run_seconds: u32, run_turns: u32, prompt: Line }
    /// `progress`: the step it is at. `output`: the end of what it said, or of its error; at most 600 bytes, without
    /// secrets. `agent`: as in `RunRow`.
    pub struct CurrentRun { run: RunId, started: Wall, turns: u32 ; scheduled: Wall, progress: Line, output: Text, agent: AgentId }
    /// `scheduled`: when it was due. `agent`: its agent, by which a question or an event names who is behind it.
    pub struct RunRow {
        run: RunId, status: RunStatus, started: Wall, read: bool
        ; scheduled: Wall, ended: Wall, headline: Line, needs_you: Vec<Line>, handled: bool, cost_usd: f64, turns: u32, tokens: Count, exit: Exit,
          blocked: Vec<BlockedAction>, opened: Vec<OpenedByRun>, handoff: Vec<HandedOff>, steps: Vec<RunStep>, agent: AgentId
    }
    /// What it wanted to do and wasn't allowed. `sha256`: of the command, by which its note can allow it. `folder`, here and
    /// below: only at this machine.
    pub struct BlockedAction { tool: Line, command: Text, sha256: Sha256 ; folder: HostPath }
    /// A project or a session that a run opened.
    pub struct OpenedByRun { ; folder: HostPath, project: ProjectId, session: SessionId, conversation: ConversationId }
    /// One item handed to a session of its own. `key`: the job's own name for it.
    pub struct HandedOff { key: Line, status: HandoffStatus, folder: Line ; reason: Line, detail: Text, session: SessionId, conversation: ConversationId }
    /// Without `status` the run ended before it.
    pub struct RunStep { kind: StepKind, name: Line, seconds: u32 ; status: RunStatus }
    pub struct JobRunsReply { runs: Vec<RunRow> }
    pub struct JobReportReply { run: RunRow, text: Text, truncated: bool }
}

// ---- services
args! {
    /// With `service`: only that one, looked at anew, and with its text.
    pub struct ServiceList { ; service: ServiceId }
    /// Whole lines, from where the last answer ended (`after`: its `next`), or the newest of `log`. A log that got
    /// too long is put aside and another begun, so a place names its log, and the rest of the old one comes first.
    pub struct ServiceLogs { service: ServiceId ; after: StreamPlace, max_bytes: u32, log: LogStream }
    pub struct ServiceStart { service: ServiceId }
    pub struct ServiceStop { service: ServiceId }
    pub struct ServiceRestart { service: ServiceId }
    pub struct ServiceDelete { service: ServiceId }
}
checked! {
    /// Saving is approving. Without `service`: a new one.
    pub struct ServiceSave { toml: Text ; service: ServiceId, hash: Sha256 }
}
impl ServiceSave {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.toml.as_str().len() > SERVICE_TOML_BYTES_MAX { Err("a service.toml has at most 64 KiB") } else { Ok(()) }
    }
}
choice! {
    pub enum ServiceStatus {
        Stopped, Waiting, Starting, Running, Unhealthy, Stopping, Backoff,
        /// Whoever holds it doesn't answer. It is neither started nor stopped meanwhile.
        Away,
        Failed, WaitingForReview,
    }
}
choice! {
    pub enum ServiceHealth {
        /// Its spec names no port to look at.
        None,
        Unknown, Ok, Failing,
    }
}
wire! {
    /// `text`: of the one that was asked for. Not for a browser, which can't save one either.
    pub struct ServiceListReply { services: Vec<ServiceRow> ; text: ServiceText }
    /// Its `service.toml` as it was approved, and as the file is now if that is another text. Both as they are
    /// written, comments included, and the file's also when no spec can be read from it. `program`: what its first word was
    /// found to be, only at this machine.
    pub struct ServiceText { approved: Text ; program: HostPath, file: Text }
    /// For everybody who sees services, so it doesn't say what one runs, where, and with what of the environment:
    /// `ServiceText` does. `changed`: the file isn't what was approved. What runs is what was.
    pub struct ServiceRow {
        service: ServiceId, name: Line, status: ServiceStatus, health: ServiceHealth, restarts: u32, stopped_by_user: bool, changed: bool, start: StartPolicy, restart: RestartPolicy, hash: Sha256, placement: Placement
        ; description: Line, ports: Vec<u16>, since: Wall, pid: u32, last_exit: Outcome, exit: Exit, note: Line, open: Line, plugin: PluginId, every_interface: bool
    }
    pub struct ServiceStateReply { service: ServiceId, status: ServiceStatus }
    /// `from`: where `text` begins. `gap`: what came between the place that was asked for and there is gone.
    /// `path` and `bytes`: of the log's file, and the path only at this machine.
    /// `after`: only if there is more now. `next`: from where to ask again later.
    pub struct ServiceLogsReply { text: String, from: StreamPlace, next: StreamPlace, gap: bool, bytes: Count ; after: StreamPlace, path: HostPath }
    /// `program`: what its first word was found to be, and what was approved with it. Only at this machine.
    pub struct ServiceReply { service: ServiceId, hash: Sha256 ; program: HostPath, note: Line }
}

// ---- plugins
checked! {
    /// Files by their path in the package. It waits for the user's review.
    pub struct PluginPropose { plugin: PluginId, files: BTreeMap<String, String> ; why: Line, instead_of: Sha256 }
}
impl PluginPropose {
    pub fn check(&self) -> Result<(), &'static str> {
        let blank = |name: &str| self.files.get(name).map(|text| text.trim().is_empty());
        if blank("plugin.toml") != Some(false) {
            return Err("`files`: a package has a plugin.toml that says what it is");
        }
        if blank("worker/main.js") == Some(true) { Err("`files`: the worker/main.js is empty. Leave it out if the plugin needs none") } else { Ok(()) }
    }
}
args! {
    pub struct PluginList {}
    /// Compares every plugin with what was approved.
    pub struct PluginCheck {}
    pub struct PluginReload { which: OrAll<OnePlugin> }
    pub struct PluginApprove { plugin: PluginId, package: Sha256 }
    /// As the user saw it: the plugin by its id on that machine, and the hash of its package. Another version needs
    /// another yes.
    pub struct PluginApproveRemotePanel { machine: MachineId, plugin: PluginId, package: Sha256 }
    pub struct PluginRevokeRemotePanel { package: Sha256 }
    pub struct PluginDisable { which: OrAll<OnePlugin> }
    pub struct PluginRevert { plugin: PluginId ; restore_data: bool }
    pub struct PluginOpen { plugin: PluginId }
    pub struct PluginSetEnabled { on: bool }
    /// Every plugin stops, and keeps its data.
    pub struct PluginPauseAll { paused: bool }
    pub struct PluginAllowHideRows { on: bool }
    /// An action that its manifest doesn't have. It is there for as long as its worker runs.
    pub struct PluginRegisterAction { action: Line, title: Line ; subtitle: Line }
    /// How a run of a plugin's own code ended. Whoever fails too often in a row is switched off: its token is gone then, and
    /// its links end. The core counts, and nobody else. A run that went well begins that count anew. So a worker's host says it
    /// of the first one after a load or a failure, and not of each.
    /// Only the window supplies `panel`; a worker reports under its credential.
    pub struct PluginReport { ended: PluginRunEnd ; panel: PanelRun }
    pub struct PanelRun { plugin: PluginId, package: Sha256, generation: Count, pane: Line }
    pub struct WentWell {}
    /// `error`: what it threw, with the lines of its own file, or which limit it passed.
    pub struct RunFailed { during: PluginRun, error: Text }
    /// Without `timeout_ms`: half a minute. The longest is a minute.
    pub struct PluginPrompt { question: Line, kind: PromptKind ; placeholder: Line, items: Vec<Line>, timeout_ms: u32 }
    pub struct PluginPromptReply { prompt: crate::id::AskId, accepted: bool ; value: PromptLine }
    /// Without `timeout_ms`: ten minutes. The longest is a day.
    pub struct PluginExec { command: ExecCommand ; folder: HostPath, stdin: Text, env: BTreeMap<String, String>, timeout_ms: Count }
    pub struct PluginExecStatus { exec: ExecId }
    pub struct PluginExecCancel { exec: ExecId }
    /// **Whose a bar or a style is: the caller's.** Each plugin has its own, each agent has its own, and all scripts together have
    /// theirs. Nobody changes or removes another's, whatever its `id`. An agent's go when the agent does.
    pub struct PluginBarSet { bar: crate::plugin::PluginBar }
    /// `on`: as it was set.
    pub struct PluginBarRemove { bar: Line, on: OrAll<OneSession> }
    pub struct PluginStyleSet { style: PluginStyle }
    pub struct PluginStyleClear { which: OrAll<TheseStyles> }
    /// The caller's own store. What `set` maps to `null` is removed. The answer has the values as they are after that: of the
    /// keys in `get` and `set`, or of all if neither is there. A key without a value isn't in it.
    pub struct PluginStore { ; set: BTreeMap<String, Option<StoredValue>>, get: Vec<String> }

    pub struct ExecArgv { argv: Vec<String> }
    pub struct ExecShell { line: Text }
}
union! {
    "kind"
    pub enum ExecCommand {
        Argv(ExecArgv) = "argv",
        Shell(ExecShell) = "shell",
    }
}
union! {
    "how"
    pub enum PluginRunEnd {
        Well(WentWell) = "well",
        Failed(RunFailed) = "failed",
    }
}
one_of! {
    pub enum TheseStyles {
        Match(StyleMatch) = "match",
    }
}
checked! {
    /// Of these rows, of the row with this id (a session's id, or a file's path), or both.
    pub struct StyleMatch { ; kind: StyledKind, id: String }
}
impl StyleMatch {
    pub fn check(&self) -> Result<(), &'static str> {
        if self.kind.is_some() || self.id.as_ref().is_some_and(|id| !id.is_empty()) { Ok(()) } else { Err("say the `kind`, the `id` or both") }
    }
}
/// `plugin.action`: a click in a plugin's panel, bar or menu, or another client's call of its action.
pub type PluginAction = PluginCall;

choice! {
    pub enum PromptKind { Text, Confirm, Choice }
    pub enum PluginRun {
        /// Of its worker, which isn't there then.
        Load,
        /// What its worker does at an event.
        Handler,
        Panel,
    }
    /// What a click on a plugin did.
    pub enum PluginOpened { Details, Action, Page }
    pub enum PluginState {
        /// The approved version.
        Running,
        /// It may run and doesn't: its manifest says that it is off.
        Approved,
        /// The user hasn't approved this version. The one they did, if there is one, runs on.
        WaitingForReview,
        /// Its files aren't those that were approved. What runs is what was.
        Changed,
        /// It can't be loaded; `last_error` says why.
        Broken,
        /// By the user.
        Disabled,
        /// It failed too often.
        Quarantined,
        /// All of them are.
        Paused,
    }
    pub enum ExecState { Queued, Running, Done }
}
wire! {
    pub struct PluginListReply { plugins: Vec<PluginRow>, enabled: bool, paused: bool }
    /// `capabilities` and `adds`: of the approved version. `asks_for` and `would_add`: of the one that waits for the
    /// user's review. `actions`: those that were registered while it ran.
    pub struct PluginRow {
        plugin: PluginId, name: Line, version: Line, state: PluginState, package: Sha256, capabilities: Vec<PluginCapability>, errors: u32
        ; generation: Count, description: Line, icon: Line, open: Line, approved: Sha256, asks_for: Vec<PluginCapability>, adds: PluginAdds, would_add: PluginAdds, last_error: Line, actions: Vec<ManifestAction>, can_revert: bool, by_agent: bool, archived: bool, promise: PluginPromise, used: PluginUse
    }
    /// What of Deckhand's a version adds to, as its manifest has it.
    pub struct PluginAdds { actions: Vec<ManifestAction>, events: Vec<ManifestEvent>, panes: Vec<ManifestPane>, link_handlers: Vec<ManifestLinkHandler>, services: Vec<ServiceSpec>
        ; themes: Vec<ManifestTheme>, layouts: Vec<ManifestLayout>, panel_overrides: Vec<ManifestPanelOverride> }
    /// What it is meant to make better, by which number, and that number before it and now.
    pub struct PluginPromise { claim: Line, metric: Line ; before: f64, now: f64 }
    pub struct PluginUse { runs: Count, errors: Count, ms: Count, first: Wall ; last: Wall }
    /// `why`: it waits for the user. `current`: the version there is, for `instead_of`. `group`: with others
    /// changed under the same grant.
    pub struct PluginReply { plugin: PluginId, package: Sha256, state: PluginState ; why: Line, current: Sha256, grant: GrantId, group: ChangeId }
    /// `went_back`: the version before is there again, and waits to be approved. Without one the plugin was only
    /// switched off.
    pub struct PluginRevertReply { plugin: PluginId, package: Sha256, state: PluginState, went_back: bool }
    /// `warnings`: what of it couldn't be put away or written down. It is off either way.
    pub struct PluginDisableReply { warnings: Vec<Line> }
    pub struct PluginOpenReply { opened: PluginOpened ; tab: TabId, note: Line }
    /// `accepted`: otherwise the user closed it. Whoever couldn't be asked is a refusal: `no_window`, `busy`, `timeout`.
    pub struct PluginPromptAnswer { accepted: bool ; value: PromptLine }
    pub struct ExecReply { exec: ExecId, state: ExecState }
    /// `refusal`: why the program couldn't be started.
    pub struct ExecStatusReply {
        exec: ExecId, state: ExecState
        ; refusal: Refusal, exit: Exit, timed_out: bool, cancelled: bool, truncated: bool, duration_ms: Count, stdout: String, stderr: String
    }
    pub struct StoreReply { values: BTreeMap<String, StoredValue> }
}

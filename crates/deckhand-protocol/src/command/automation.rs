//! Jobs, services and plugins: what runs without somebody at the keyboard.

use std::collections::BTreeMap;

use crate::{
    activity::Outcome,
    id::{ExecId, JobId, PluginId, ProjectId, RunId, ServiceId, SessionId, TabId},
    macros::{args, choice, union, wire},
    plugin::{LogStream, PluginCall, PluginCapability, PluginStyle, StoredValue, StyledRow},
    text::{FileArg, HostPath, Line, Sha256, Text, Wall},
};

// ---- jobs
args! {
    pub struct JobList { ; unread_only: bool }
    pub struct JobRuns { job: JobId ; limit: u32 }
    /// Without `run`: the last one.
    pub struct JobReport { job: JobId ; run: RunId }
    pub struct JobFollowUp { job: JobId ; run: RunId }
    pub struct JobRun { job: JobId }
    /// Without `job`: every job that runs.
    pub struct JobStop { ; job: JobId }
    pub struct JobPause { ; job: JobId }
    pub struct JobResume { ; job: JobId }
    /// The form, for this job or a new one.
    pub struct JobEdit { open: bool ; job: JobId, owner: JobOwner }
    /// `hash`: of the text it was made from.
    pub struct JobSave { text: Text ; job: JobId, hash: Sha256 }
    pub struct JobCreate { ; name: Line, schedule: Line, prompt: Text, folder: FileArg, owner: JobOwner }
    pub struct JobMarkRead { ; job: JobId, run: RunId, handled: bool }
    pub struct JobEnable { job: JobId, on: bool }
    pub struct JobDelete { job: JobId }
    pub struct JobSetOwner { job: JobId ; owner: JobOwner }
    pub struct JobOpen { job: JobId, what: JobPart }
    pub struct JobSetPiPath { ; path: HostPath }
    /// 0 switches one off. The last three stop a job that went wrong, and can't be switched off.
    pub struct JobSetLimits { ; run_usd: f64, run_seconds: u32, run_turns: u32, day_usd: f64, week_usd: f64, month_usd: f64, at_once: u32, same_call: u32, silent_seconds: u32, failures: u32 }

    pub struct OwnedByAtlas {}
    pub struct OwnedByChats {}
    pub struct JobOfProject { project: ProjectId }
}
choice! {
    pub enum JobPart { Note, Report, RunFolder }
    pub enum RunStatus { Running, Ok, NeedsYou, Failed, Stopped, OverLimit, Timeout, Looping, Stalled, FolderMissing, Unknown }
}
union! {
    "kind"
    pub enum JobOwner {
        Project(JobOfProject) = "project",
        Atlas(OwnedByAtlas) = "atlas",
        Chats(OwnedByChats) = "chats",
    }
}
wire! {
    pub struct JobReply { job: JobId ; path: HostPath, run: RunId }
    pub struct JobListReply { jobs: Vec<JobRow>, paused: bool, unread: u64 ; folder: HostPath }
    pub struct JobRow {
        job: JobId, name: Line, schedule: Line, enabled: bool, paused: bool, running: bool, queued: bool, unread: bool
        ; owner: JobOwner, owner_name: Line, next: Wall, last: RunRow, paused_why: Line, broken: Line, warnings: Vec<Line>, path: HostPath, project: ProjectId
    }
    pub struct RunRow { run: RunId, status: RunStatus, started: Wall ; ended: Wall, headline: Line, needs_you: Vec<Line>, handled: bool, cost_usd: f64, turns: u32, exit_code: i32 }
    pub struct JobRunsReply { runs: Vec<RunRow> }
    pub struct JobReportReply { run: RunRow, text: Text }
}

// ---- services
args! {
    pub struct ServiceList { ; service: ServiceId }
    /// From this byte of the log on, whole lines.
    pub struct ServiceLogs { service: ServiceId ; from: u64, max_bytes: u32, log: LogStream }
    pub struct ServiceStart { service: ServiceId }
    pub struct ServiceStop { service: ServiceId }
    pub struct ServiceRestart { service: ServiceId }
    /// Saving is approving. Without `service`: a new one.
    pub struct ServiceSave { toml: Text ; service: ServiceId, hash: Sha256 }
    pub struct ServiceDelete { service: ServiceId }
}
choice! {
    pub enum ServiceStatus {
        Stopped, Waiting, Starting, Running, Unhealthy, Stopping, Backoff,
        /// Whoever holds it doesn't answer. It is neither started nor stopped meanwhile.
        Away,
        Failed, WaitingForReview,
    }
}
wire! {
    pub struct ServiceListReply { services: Vec<ServiceRow> }
    pub struct ServiceRow {
        service: ServiceId, name: Line, status: ServiceStatus, restarts: u32, stopped_by_user: bool, spec: crate::plugin::ServiceSpec
        ; since: Wall, pid: u32, last_exit: Outcome, note: Line, open: Line, plugin: PluginId, changed: crate::plugin::ServiceSpec, every_interface: bool
    }
    pub struct ServiceLogsReply { text: String, next: u64, from_start: bool }
    pub struct ServiceReply { service: ServiceId, hash: Sha256 ; note: Line }
}

// ---- plugins
args! {
    pub struct PluginList {}
    /// Compares every plugin with what was approved.
    pub struct PluginCheck {}
    pub struct PluginReload { ; plugin: PluginId }
    /// Files by their path in the package. It waits for the user's review.
    pub struct PluginPropose { plugin: PluginId, files: BTreeMap<String, String> ; why: Line, instead_of: Sha256 }
    pub struct PluginApprove { plugin: PluginId, package: Sha256 }
    pub struct PluginDisable { ; plugin: PluginId }
    pub struct PluginRevert { plugin: PluginId ; restore_data: bool }
    pub struct PluginOpen { plugin: PluginId }
    pub struct PluginSetEnabled { on: bool }
    /// Every plugin stops, and keeps its data.
    pub struct PluginPauseAll { paused: bool }
    pub struct PluginAllowHideRows { on: bool }
    pub struct PluginRegisterAction { action: Line, title: Line ; subtitle: Line }
    pub struct PluginReportError { error: Text ; kind: Line, plugin: PluginId }
    pub struct PluginPrompt { question: Line ; placeholder: Line, items: Vec<Line>, timeout_ms: u32 }
    pub struct PluginPromptReply { prompt: crate::id::AskId, accepted: bool ; value: Line }
    pub struct PluginExec { command: ExecCommand ; folder: HostPath, stdin: Text, env: BTreeMap<String, String>, timeout_ms: u64 }
    pub struct PluginExecStatus { exec: ExecId }
    pub struct PluginExecCancel { exec: ExecId }
    pub struct PluginBarSet { bar: crate::plugin::PluginBar }
    pub struct PluginBarRemove { bar: Line ; session: SessionId }
    pub struct PluginStyleSet { style: PluginStyle }
    /// Without `on`: all of the plugin's.
    pub struct PluginStyleClear { ; on: StyledRow }
    /// The caller's own store. What `set` maps to `null` is removed.
    pub struct PluginStore { ; set: BTreeMap<String, serde_json::Value>, get: Vec<String> }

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
/// `plugin.action`: a click in a plugin's panel, bar or menu, or another client's call of its action.
pub type PluginAction = PluginCall;

choice! {
    pub enum PluginState { Running, Approved, WaitingForReview, Changed, Disabled, Quarantined, Paused }
    pub enum ExecState { Queued, Running, Done }
}
wire! {
    pub struct PluginListReply { plugins: Vec<PluginRow>, enabled: bool, paused: bool }
    pub struct PluginRow {
        plugin: PluginId, name: Line, version: Line, state: PluginState, package: Sha256, capabilities: Vec<PluginCapability>, errors: u32
        ; description: Line, icon: Line, open: Line, approved: Sha256, asks_for: Vec<PluginCapability>, last_error: Line, actions: Vec<Line>, can_revert: bool, by_agent: bool
    }
    pub struct PluginReply { plugin: PluginId, package: Sha256, state: PluginState }
    pub struct PluginOpenReply { ; tab: TabId, note: Line }
    pub struct PluginPromptAnswer { accepted: bool ; value: Line }
    pub struct ExecReply { exec: ExecId, state: ExecState }
    pub struct ExecStatusReply {
        exec: ExecId, state: ExecState
        ; code: i32, signal: i32, timed_out: bool, cancelled: bool, truncated: bool, duration_ms: u64, stdout: String, stderr: String
    }
    pub struct StoreReply { values: BTreeMap<String, StoredValue> }
}

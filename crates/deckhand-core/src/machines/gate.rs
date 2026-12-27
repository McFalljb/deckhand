//! Untrusted view ingestion (`told_by` + boundary validation), delta/full view budgets, frozen picture, and `view_rev` result barrier.

use std::{sync::Arc, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::RequestOutcomeReply,
    error::{ErrorCode, Refusal},
    id::{HasIds, MachineId, RequestId, told_by},
    json,
    limits::{CORE_JSON, VIEWS_BYTES_MAX},
    message::{Final, NeedsConfirmation},
    table::TableDelta,
    text::{FileArg, FileKind},
    view::{
        ConversationRow, DocRow, FileTreeView, JobsView, NavigationView, PageAsks, ProjectRow, RecoverableRow, Replica, SessionRow, SettingsView, StartView, StatusView, TabRow, TabShows, ToolsView,
        ViewDelta, ViewFull, ViewRev, Views, ViewsDelta, WorkspacesView,
    },
};
use serde::{Deserialize, Serialize};

use super::link::ConnGen;

/// Cumulative decoded delta bytes allowed between full views before asking for a fresh whole view (v1: 4 MiB).
/// A full view has its own bound (`VIEWS_BYTES_MAX`) and never counts toward this budget.
pub const MIRROR_DELTA_BUDGET_MAX: usize = 4 << 20;
/// Wait before requesting another full view after a full view failed to decode or validate (v1: 30 s).
pub const FULL_RETRY_WAIT: Duration = Duration::from_secs(30);
/// Maximum number of results held waiting for their `view_rev` on one machine link.
pub const HELD_RESULTS_MAX: usize = 256;

/// Any command-related outcome that must wait behind its `view_rev` barrier before delivery.
/// Uses externally-tagged serde (NOT `#[serde(tag = ...)]`) because `Final` and `RequestOutcomeReply`
/// contain `Typed` (`Box<serde_json::value::RawValue>`), which cannot deserialize through serde's `Content` buffer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BarrierPayload {
    Final { id: RequestId, answer: Final },
    Pending { id: RequestId },
    NeedsConfirmation { id: RequestId, ask: NeedsConfirmation },
    Reconciled { target: RequestId, outcome: RequestOutcomeReply },
}

/// An event released from the `view_rev` barrier once its required view has been applied.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleasedEvent {
    pub payload: BarrierPayload,
    pub needs: ViewRev,
    pub from_gen: ConnGen,
}

/// A final result released from the `view_rev` barrier once its required view has been applied.
#[derive(Debug, Clone, PartialEq)]
pub struct ReleasedResult {
    pub id: RequestId,
    pub answer: Final,
    pub needs: ViewRev,
    pub from_gen: ConnGen,
}

/// Durable representation of a held barrier item persisted across hub restarts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedHeld {
    pub payload: BarrierPayload,
    pub needs: ViewRev,
}

/// What the caller should send or do after feeding a view message into [`ViewGate`].
#[derive(Debug, Clone, PartialEq)]
pub enum GateAction {
    /// View was applied; these held events are now covered and ready to deliver (in arrival order).
    Applied(Vec<ReleasedEvent>),
    /// Delta ignored (waiting for a full view) or bad full view waiting for its 30 s retry timer.
    Skip,
    /// Ask the peer once for a fresh whole view (`view.subscribe` with `Selector::Mirror`).
    RequestFull,
}

/// Event held back until the mirror view covers `needs` (or the new link's first whole view arrives).
#[derive(Debug, Clone, PartialEq)]
struct HeldItem {
    payload: BarrierPayload,
    needs: ViewRev,
    from_gen: ConnGen,
}

/// Per-machine view replica, stream budget, and `view_rev` barrier.
///
/// Large immutable mirror snapshots are held behind `Arc` so cloning `LiveLink` for engine undo
/// during heartbeats, timers, or stale messages is O(1).
#[derive(Debug, Clone, PartialEq)]
pub struct ViewGate {
    machine: MachineId,
    /// Active connection generation (`None` while offline/disconnected).
    active_gen: Option<ConnGen>,
    /// Highest connection generation ever adopted by this gate.
    last_gen: u64,
    /// Current `ViewRev` applied on `active_gen` (used to reject same-link backwards `ViewFull`).
    current_at: Option<ViewRev>,
    /// Whether a complete valid whole view (`ViewFull`/`ViewLarge`) has been applied on `active_gen`.
    has_full_on_current: bool,
    /// Active protocol replica used for delta continuity and `covers(needs)` on `active_gen`.
    active: Arc<Replica>,
    /// Last complete valid views shown to the user; stays frozen across disconnects and bad deltas until replaced.
    frozen: Option<Arc<Views>>,
    /// Cumulative delta bytes applied since the last valid whole view.
    delta_bytes: usize,
    /// Waiting for a whole view; further deltas are ignored until one arrives.
    want_full: bool,
    /// When a refused full view may be requested again (`now + 30 s`).
    full_retry_at: Option<Moment>,
    /// Events held back waiting for their `view_rev` (or for the new link's first whole view).
    held: Vec<HeldItem>,
}

impl ViewGate {
    /// Creates a `ViewGate` already active on `conn_gen` (convenient for direct unit tests).
    pub fn new(machine: MachineId, conn_gen: ConnGen) -> Self {
        Self {
            machine,
            active_gen: Some(conn_gen),
            last_gen: conn_gen.0,
            current_at: None,
            has_full_on_current: false,
            active: Arc::new(Replica::default()),
            frozen: None,
            delta_bytes: 0,
            want_full: false,
            full_retry_at: None,
            held: Vec::new(),
        }
    }

    /// Creates an offline `ViewGate` whose monotonic generation counter starts at `last_gen`.
    pub fn new_offline(machine: MachineId, last_gen: u64) -> Self {
        Self {
            machine,
            active_gen: None,
            last_gen,
            current_at: None,
            has_full_on_current: false,
            active: Arc::new(Replica::default()),
            frozen: None,
            delta_bytes: 0,
            want_full: true,
            full_retry_at: None,
            held: Vec::new(),
        }
    }

    pub fn current_gen(&self) -> Option<ConnGen> {
        self.active_gen
    }

    pub fn last_gen(&self) -> u64 {
        self.last_gen
    }

    /// Last complete valid mirrored views (frozen across disconnects; cleared only on machine removal).
    pub fn views(&self) -> Option<&Views> {
        self.frozen.as_deref()
    }

    pub fn has_full_on_current(&self) -> bool {
        self.has_full_on_current
    }

    pub fn wants_full(&self) -> bool {
        self.want_full
    }

    pub fn held_count(&self) -> usize {
        self.held.len()
    }

    pub fn full_retry_at(&self) -> Option<Moment> {
        self.full_retry_at
    }

    /// Exports held barrier items for durable persistence across hub restarts.
    pub fn to_saved_held(&self) -> Vec<SavedHeld> {
        self.held.iter().map(|h| SavedHeld { payload: h.payload.clone(), needs: h.needs }).collect()
    }

    /// Restores persisted held barrier items after a hub restart (anchored to pre-restart `ConnGen(0)`
    /// so the new link's first whole view releases them regardless of `ViewRev`).
    pub fn restore_held(&mut self, saved: Vec<SavedHeld>) {
        self.held = saved.into_iter().take(HELD_RESULTS_MAX).map(|s| HeldItem { payload: s.payload, needs: s.needs, from_gen: ConnGen(0) }).collect();
    }

    /// Whether `gate_event(conn_gen, ..., needs)` would succeed without overflowing `HELD_RESULTS_MAX`.
    pub fn can_accept(&self, conn_gen: ConnGen, needs: ViewRev) -> bool {
        if self.active_gen != Some(conn_gen) {
            return true;
        }
        if self.has_full_on_current && self.active.covers(needs) {
            return true;
        }
        self.held.len() < HELD_RESULTS_MAX
    }

    /// Switches ownership to a newly adopted connection generation.
    ///
    /// Keeps the frozen picture and any previously held events (whose `from_gen < new_gen` will wait
    /// for the new link's first whole view regardless of revision number).
    pub fn adopt_connection(&mut self, new_gen: ConnGen) {
        assert!(new_gen.0 > self.last_gen, "connection generation must strictly increase");
        self.last_gen = new_gen.0;
        self.active_gen = Some(new_gen);
        self.current_at = None;
        self.has_full_on_current = false;
        self.active = Arc::new(Replica::default());
        self.delta_bytes = 0;
        self.want_full = false;
        self.full_retry_at = None;
    }

    /// Link dropped: invalidates `active_gen`, freezes the last valid views, and stops accepting deltas
    /// until a new connection is adopted and sends a whole view.
    pub fn on_disconnect(&mut self) {
        self.active_gen = None;
        self.current_at = None;
        self.has_full_on_current = false;
        self.active = Arc::new(Replica::default());
        self.delta_bytes = 0;
        self.want_full = true;
        self.full_retry_at = None;
    }

    /// Applies an untrusted `ViewFull` received on `conn_gen`.
    ///
    /// Tags every id with `self.machine` via `told_by` and rejects third-machine `MachineId`,
    /// `HostPath`, local-path `FileArg`, oversized payloads, or same-link backwards `ViewRev`.
    pub fn take_full(&mut self, conn_gen: ConnGen, mut full: ViewFull, encoded_bytes: usize, now: Moment) -> GateAction {
        if self.active_gen != Some(conn_gen) {
            return GateAction::Skip;
        }
        if encoded_bytes as u64 > VIEWS_BYTES_MAX || sanitize_untrusted_views(self.machine, &mut full.views).is_err() {
            self.fail_full(now);
            return GateAction::Skip;
        }
        self.commit_full(full, now)
    }

    /// Applies raw JSON bytes of a `ViewLarge` stream received on `conn_gen`.
    ///
    /// Bounded independently by `VIEWS_BYTES_MAX` and `CORE_JSON`; a bad whole view waits 30 s before retrying.
    pub fn take_large(&mut self, conn_gen: ConnGen, at: ViewRev, bytes: &[u8], now: Moment) -> GateAction {
        if self.active_gen != Some(conn_gen) {
            return GateAction::Skip;
        }
        if bytes.len() as u64 > VIEWS_BYTES_MAX {
            self.fail_full(now);
            return GateAction::Skip;
        }
        let Ok(mut views) = json::read::<Views>(bytes, CORE_JSON) else {
            self.fail_full(now);
            return GateAction::Skip;
        };
        if sanitize_untrusted_views(self.machine, &mut views).is_err() {
            self.fail_full(now);
            return GateAction::Skip;
        }
        self.commit_full(ViewFull { at, views }, now)
    }

    /// Applies an untrusted `ViewDelta` received on `conn_gen`.
    ///
    /// A bad or over-budget delta asks ONCE for a whole view and ignores all further deltas until it arrives,
    /// leaving the frozen picture intact (never publishing half a replacement).
    pub fn take_delta(&mut self, conn_gen: ConnGen, mut delta: ViewDelta, encoded_bytes: usize) -> GateAction {
        if self.active_gen != Some(conn_gen) || self.want_full {
            return GateAction::Skip;
        }
        if !self.has_full_on_current {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        if self.delta_bytes.saturating_add(encoded_bytes) > MIRROR_DELTA_BUDGET_MAX {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        if sanitize_untrusted_delta(self.machine, &mut delta.moved).is_err() {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        let next_at = delta.at;
        let mut next = (*self.active).clone();
        if next.delta(delta).is_err() {
            self.want_full = true;
            return GateAction::RequestFull;
        }
        self.frozen = Some(Arc::new(next.views().clone()));
        self.active = Arc::new(next);
        self.current_at = Some(next_at);
        self.delta_bytes = self.delta_bytes.saturating_add(encoded_bytes);
        GateAction::Applied(self.drain_ready())
    }

    /// Checks whether a 30 s retry timer after a bad full view has expired.
    pub fn due(&mut self, now: Moment) -> Option<GateAction> {
        let retry_at = self.full_retry_at?;
        if now >= retry_at {
            self.full_retry_at = None;
            return Some(GateAction::RequestFull);
        }
        None
    }

    /// Submits any command event (`Final`, `Pending`, `NeedsConfirmation`, or `Reconciled`) to the `view_rev` barrier.
    pub fn gate_event(&mut self, conn_gen: ConnGen, payload: BarrierPayload, needs: ViewRev) -> Result<Option<ReleasedEvent>, Refusal> {
        if self.active_gen != Some(conn_gen) {
            return Ok(None);
        }
        let item = HeldItem { payload, needs, from_gen: conn_gen };
        if self.is_satisfied(&item) {
            return Ok(Some(ReleasedEvent { payload: item.payload, needs: item.needs, from_gen: item.from_gen }));
        }
        if self.held.len() >= HELD_RESULTS_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Too many results are waiting for that machine's views."));
        }
        self.held.push(item);
        Ok(None)
    }

    /// Convenience wrapper for submitting a final command result to the `view_rev` barrier.
    pub fn gate_result(&mut self, conn_gen: ConnGen, id: RequestId, answer: Final, needs: ViewRev) -> Result<Option<ReleasedResult>, Refusal> {
        let Some(released) = self.gate_event(conn_gen, BarrierPayload::Final { id, answer }, needs)? else {
            return Ok(None);
        };
        let BarrierPayload::Final { id, answer } = released.payload else { unreachable!("just wrapped Final") };
        Ok(Some(ReleasedResult { id, answer, needs: released.needs, from_gen: released.from_gen }))
    }

    /// Checks invariants on the gate and its held results / frozen replica.
    pub fn check(&self) {
        assert!(self.held.len() <= HELD_RESULTS_MAX, "held results exceed limit");
        if let Some(active) = self.active_gen {
            assert_eq!(active.0, self.last_gen, "active ConnGen must equal last_gen");
        }
        if self.has_full_on_current {
            assert!(self.active_gen.is_some(), "cannot have full view on current link while offline");
            assert!(self.current_at.is_some(), "current_at must be set once full view applied");
            assert!(!self.want_full || self.full_retry_at.is_some() || self.delta_bytes <= MIRROR_DELTA_BUDGET_MAX);
        }
        if let Some(views) = &self.frozen {
            let mut copy = (**views).clone();
            let mut all_owned = true;
            copy.each_id(&mut |machine| all_owned &= *machine == Some(self.machine));
            assert!(all_owned, "mirrored view contains untagged or foreign-machine id");
            assert!(validate_views_boundary(self.machine, views).is_ok(), "mirrored view violated machine/path boundary");
        }
    }

    fn commit_full(&mut self, full: ViewFull, now: Moment) -> GateAction {
        // Only the FIRST whole view of a new link may reset or decrease `ViewRev` (Promise 9).
        // A same-link `ViewFull` must never roll the replica backwards!
        if self.has_full_on_current && self.current_at.is_some_and(|prev| full.at < prev) {
            self.fail_full(now);
            return GateAction::Skip;
        }
        let at = full.at;
        let frozen = Arc::new(full.views.clone());
        let mut replica = Replica::default();
        replica.full(full);
        self.active = Arc::new(replica);
        self.frozen = Some(frozen);
        self.current_at = Some(at);
        self.has_full_on_current = true;
        self.delta_bytes = 0;
        self.want_full = false;
        self.full_retry_at = None;
        GateAction::Applied(self.drain_ready())
    }

    fn fail_full(&mut self, now: Moment) {
        self.want_full = true;
        self.full_retry_at = Some(now.after(FULL_RETRY_WAIT));
    }

    fn is_satisfied(&self, item: &HeldItem) -> bool {
        let Some(cur_gen) = self.active_gen else {
            return false;
        };
        if !self.has_full_on_current {
            return false;
        }
        if item.from_gen < cur_gen {
            // Promise 9: the first whole view of a new link satisfies every held event from an older link,
            // whatever its ViewRev number is (even after store rollback + clock set back).
            return true;
        }
        self.active.covers(item.needs)
    }

    fn drain_ready(&mut self) -> Vec<ReleasedEvent> {
        let mut ready = Vec::new();
        let mut remaining = Vec::with_capacity(self.held.len());
        for item in std::mem::take(&mut self.held) {
            if self.is_satisfied(&item) {
                ready.push(ReleasedEvent { payload: item.payload, needs: item.needs, from_gen: item.from_gen });
            } else {
                remaining.push(item);
            }
        }
        self.held = remaining;
        ready
    }
}

/// Validates that an untrusted value from `machine` contains ONLY local ids of `machine` (never a third
/// machine or pre-tagged id), tagging every id with `Some(machine)`.
pub fn sanitize_untrusted<T: HasIds>(machine: MachineId, value: &mut T) -> Result<(), Refusal> {
    told_by(machine, value).map_err(|_| Refusal::new(ErrorCode::MixedMachines, "That machine sent an id belonging to another machine."))
}

/// Whether `arg` is a safe remote `FileArg`: either an opaque `@<32hex>` handle (with no `..` or `\` escape)
/// or a single bare basename fallback (never a whole `/…` path, `~/…` path, or traversal segment).
pub fn is_safe_remote_file_arg(arg: &FileArg) -> bool {
    match arg.kind() {
        FileKind::Handle { inside, .. } => !inside.starts_with('/') && !inside.contains('\\') && !inside.split('/').any(|seg| seg == ".."),
        FileKind::Relative(rel) => !rel.is_empty() && rel != "." && rel != ".." && !rel.contains(['/', '\\']),
        FileKind::Whole(_) | FileKind::Home(_) => false,
    }
}

/// Tags every structured id in `views` with `machine` and enforces the incoming machine/path boundary
/// (no third-machine `MachineId`, no `HostPath`, no local-path `FileArg`).
pub fn sanitize_untrusted_views(machine: MachineId, views: &mut Views) -> Result<(), Refusal> {
    sanitize_untrusted(machine, views)?;
    validate_views_boundary(machine, views)
}

/// Tags every structured id in `delta` with `machine` and enforces the incoming machine/path boundary.
pub fn sanitize_untrusted_delta(machine: MachineId, delta: &mut ViewsDelta) -> Result<(), Refusal> {
    sanitize_untrusted(machine, delta)?;
    validate_delta_boundary(machine, delta)
}

fn bad_machine() -> Refusal {
    Refusal::new(ErrorCode::MixedMachines, "That machine sent a reference to another machine.")
}

fn bad_path() -> Refusal {
    Refusal::new(ErrorCode::BadMessage, "That machine sent a raw local path instead of a handle.")
}

fn check_file_arg(arg: &FileArg) -> Result<(), Refusal> {
    if is_safe_remote_file_arg(arg) { Ok(()) } else { Err(bad_path()) }
}

fn check_opt_file_arg(arg: Option<&FileArg>) -> Result<(), Refusal> {
    if let Some(a) = arg {
        check_file_arg(a)?;
    }
    Ok(())
}

fn check_project_row(row: &ProjectRow) -> Result<(), Refusal> {
    check_file_arg(&row.folder)
}

fn check_session_row(row: &SessionRow) -> Result<(), Refusal> {
    check_opt_file_arg(row.folder.as_ref())
}

fn check_conversation_row(row: &ConversationRow) -> Result<(), Refusal> {
    check_opt_file_arg(row.folder.as_ref())
}

fn check_tab_row(row: &TabRow) -> Result<(), Refusal> {
    match &row.shows {
        TabShows::Shell(t) => check_opt_file_arg(t.folder.as_ref()),
        TabShows::Doc(t) => check_file_arg(&t.path),
        TabShows::Changes(t) => check_file_arg(&t.root),
        TabShows::App(t) => check_opt_file_arg(t.folder.as_ref()),
        TabShows::Browser(t) => {
            if let Some(downloads) = &t.downloads {
                for d in downloads {
                    if d.path.is_some() {
                        return Err(bad_path());
                    }
                }
            }
            if let Some(PageAsks::Upload(upload)) = &t.asks {
                for f in &upload.files {
                    check_file_arg(f)?;
                }
            }
            Ok(())
        }
        TabShows::Agent(_) | TabShows::Atlas(_) => Ok(()),
    }
}

fn check_doc_row(row: &DocRow) -> Result<(), Refusal> {
    check_file_arg(&row.path)?;
    check_opt_file_arg(row.checkout.as_ref())
}

fn check_recoverable_row(row: &RecoverableRow) -> Result<(), Refusal> {
    check_file_arg(&row.path)
}

fn check_start_view(machine: MachineId, start: &StartView) -> Result<(), Refusal> {
    if let Some(machines) = &start.machines {
        for m in machines {
            if m.machine != machine {
                return Err(bad_machine());
            }
        }
    }
    Ok(())
}

fn check_workspaces_view(machine: MachineId, ws: &WorkspacesView) -> Result<(), Refusal> {
    if ws.here.machine != machine {
        return Err(bad_machine());
    }
    for m in &ws.machines {
        if m.machine != machine {
            return Err(bad_machine());
        }
    }
    for r in &ws.recent {
        check_file_arg(&r.folder)?;
    }
    for d in &ws.docks {
        if d.folder.is_some() {
            return Err(bad_path());
        }
        for res in &d.resources {
            if res.at.is_some() {
                return Err(bad_path());
            }
            check_file_arg(&res.resource.source)?;
        }
    }
    Ok(())
}

fn check_file_tree_view(ft: &FileTreeView) -> Result<(), Refusal> {
    check_file_arg(&ft.root)?;
    for p in &ft.expanded {
        check_file_arg(p)?;
    }
    for wt in &ft.checkouts {
        check_file_arg(&wt.path)?;
    }
    for row in &ft.tree.rows {
        check_opt_file_arg(row.path.as_ref())?;
    }
    Ok(())
}

fn check_jobs_view(jobs: &JobsView) -> Result<(), Refusal> {
    for broken in &jobs.broken {
        check_file_arg(&broken.note)?;
    }
    for job in &jobs.jobs {
        if job.path.is_some() || job.owner_folder.is_some() {
            return Err(bad_path());
        }
    }
    Ok(())
}

fn check_tools_view(tools: &ToolsView) -> Result<(), Refusal> {
    for f in &tools.instruction_files {
        check_opt_file_arg(f.path.as_ref())?;
    }
    Ok(())
}

fn check_settings_view(settings: &SettingsView) -> Result<(), Refusal> {
    check_opt_file_arg(settings.job_pi.as_ref())?;
    for f in &settings.folders {
        check_file_arg(&f.path)?;
    }
    for acc in &settings.accounts {
        if acc.folder.is_some() {
            return Err(bad_path());
        }
    }
    Ok(())
}

fn check_status_view(status: &StatusView) -> Result<(), Refusal> {
    if status.watch.is_some() {
        return Err(bad_path());
    }
    Ok(())
}

fn check_navigation_view(nav: &NavigationView) -> Result<(), Refusal> {
    if let Some(expanded) = &nav.expanded {
        for p in expanded {
            check_file_arg(p)?;
        }
    }
    Ok(())
}

fn check_table_delta<K: Ord, V>(delta: &TableDelta<K, V>, mut check: impl FnMut(&V) -> Result<(), Refusal>) -> Result<(), Refusal> {
    for row in delta.0.values().flatten() {
        check(row)?;
    }
    Ok(())
}

fn validate_views_boundary(machine: MachineId, views: &Views) -> Result<(), Refusal> {
    if let Some(projects) = &views.projects {
        for row in projects.0.values() {
            check_project_row(row)?;
        }
    }
    if let Some(sessions) = &views.sessions {
        for row in sessions.0.values() {
            check_session_row(row)?;
        }
    }
    if let Some(history) = &views.history {
        for row in history.0.values() {
            check_conversation_row(row)?;
        }
    }
    if let Some(tabs) = &views.tabs {
        for row in tabs.0.values() {
            check_tab_row(row)?;
        }
    }
    if let Some(docs) = &views.docs {
        for row in docs.0.values() {
            check_doc_row(row)?;
        }
    }
    if let Some(recoverable) = &views.recoverable {
        for row in recoverable.0.values() {
            check_recoverable_row(row)?;
        }
    }
    if let Some(start) = &views.start {
        check_start_view(machine, start)?;
    }
    if let Some(ws) = &views.workspaces {
        check_workspaces_view(machine, ws)?;
    }
    if let Some(ft) = &views.file_tree {
        check_file_tree_view(ft)?;
    }
    if let Some(jobs) = &views.jobs {
        check_jobs_view(jobs)?;
    }
    if let Some(tools) = &views.tools {
        check_tools_view(tools)?;
    }
    if let Some(settings) = &views.settings {
        check_settings_view(settings)?;
    }
    if let Some(status) = &views.status {
        check_status_view(status)?;
    }
    if let Some(nav) = &views.navigation {
        check_navigation_view(nav)?;
    }
    Ok(())
}

fn validate_delta_boundary(machine: MachineId, delta: &ViewsDelta) -> Result<(), Refusal> {
    if let Some(projects) = &delta.projects {
        check_table_delta(projects, check_project_row)?;
    }
    if let Some(sessions) = &delta.sessions {
        check_table_delta(sessions, check_session_row)?;
    }
    if let Some(history) = &delta.history {
        check_table_delta(history, check_conversation_row)?;
    }
    if let Some(tabs) = &delta.tabs {
        check_table_delta(tabs, check_tab_row)?;
    }
    if let Some(docs) = &delta.docs {
        check_table_delta(docs, check_doc_row)?;
    }
    if let Some(recoverable) = &delta.recoverable {
        check_table_delta(recoverable, check_recoverable_row)?;
    }
    if let Some(start) = &delta.start {
        check_start_view(machine, start)?;
    }
    if let Some(ws) = &delta.workspaces {
        check_workspaces_view(machine, ws)?;
    }
    if let Some(ft) = &delta.file_tree {
        check_file_tree_view(ft)?;
    }
    if let Some(jobs) = &delta.jobs {
        check_jobs_view(jobs)?;
    }
    if let Some(tools) = &delta.tools {
        check_tools_view(tools)?;
    }
    if let Some(settings) = &delta.settings {
        check_settings_view(settings)?;
    }
    if let Some(status) = &delta.status {
        check_status_view(status)?;
    }
    if let Some(nav) = &delta.navigation {
        check_navigation_view(nav)?;
    }
    Ok(())
}

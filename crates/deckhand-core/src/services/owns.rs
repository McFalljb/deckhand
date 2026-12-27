//! Process ownership rules and workers for managed services: run-lock inspection,
//! verified signaling, pre-spawn verification, and lock-safe deletion.
//!
//! Neither the recorded leader PID nor `run.lock` is sufficient alone:
//! - A program may close `run.lock` and keep running (caught by `leader_alive`).
//! - A daemonized child may outlive the leader while holding inherited `run.lock` at `RUN_LOCK_FD` (100).
//! - A low-fd reader (`tail -f run.lock`) or a stranger reusing a dead group id is NEVER ours.
//! - In doubt (`uncertain`), nothing is signalled and no second copy is started.

use std::time::Duration;

use deckhand_files::acts::{Hitch, Kind};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Sha256,
};

use crate::{
    engine::io::{
        Effect, Outside, Pool, PortBusy, ProcessId, ServiceProcess, ServiceSignal, Work,
        files::{Found, Item, Last, New, NewFolder, NotDone, Reach, folders_above},
    },
    model::place::{Place, Words},
};

use super::{
    approve::Owner,
    spec::{self, ExternalPortOwner, SpecRead},
};

/// Pure ownership decision rule (plan §3.11): a process belongs to this service iff
/// either the verified leader still lives OR the process holds `run.lock` at `RUN_LOCK_FD` (100).
pub const fn member_ours(leader_alive: bool, holds_lock_at_100: bool) -> bool {
    leader_alive || holds_lock_at_100
}

/// Pure production signal-target rule: returns `true` iff a live process `(proc_pid, proc_born, proc_group)`
/// may be signalled for a service whose recorded leader is `leader` (alive iff `leader_alive`) and whose
/// `run.lock` exclusive `flock` is held by this process at `RUN_LOCK_FD` iff `holds_flock_100`.
/// Never selects PID 1, a process with unknown birth time, a stranger reusing a dead leader's group,
/// a low-fd reader, or an unrelated process that opened `run.lock` at fd 100 without holding its flock.
pub const fn signal_target_ours(proc_pid: u32, proc_born: u64, proc_group: u32, leader: Option<(u32, u64)>, leader_alive: bool, holds_flock_100: bool) -> bool {
    if proc_pid <= 1 || proc_born == 0 {
        return false;
    }
    if holds_flock_100 {
        return true;
    }
    if !leader_alive {
        return false;
    }
    match leader {
        Some((lpid, lborn)) if lpid > 1 && lborn != 0 => (proc_pid == lpid && proc_born == lborn) || (proc_group == lpid && proc_pid != lpid),
        _ => false,
    }
}

/// Fail-closed check for whether a previous instance may still be running (no second start, no `GroupGone`).
pub const fn may_run(leader_alive: bool, lock_held: bool, uncertain: bool) -> bool {
    leader_alive || lock_held || uncertain
}

/// Inspects `run.lock` and the recorded leader without sending any signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct InspectWork {
    pub lock: Place,
    pub leader: Option<ProcessId>,
}

impl Work for InspectWork {
    type Made = ServiceProcess;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<ServiceProcess, Refusal> {
        outside.service_inspect(&self.lock, self.leader)
    }
}

/// Rechecks ownership immediately before each signal and signals only verified owned processes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SignalWork {
    pub lock: Place,
    pub leader: Option<ProcessId>,
    pub signal: ServiceSignal,
}

impl Work for SignalWork {
    type Made = ServiceProcess;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(15);

    fn work(self, outside: &mut dyn Outside) -> Result<ServiceProcess, Refusal> {
        outside.service_signal(&self.lock, self.leader, self.signal)
    }
}

/// Result of pre-spawn verification before calling `launch::start`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PreSpawn {
    /// Approved bytes, executable, cwd, lock, ports, and private log folder are all ready.
    Ready,
    /// `service.toml` on disk no longer matches the approved hash (user services only).
    Changed(SpecRead),
    /// An external program occupies one of the declared ports (reported, never reclaimed).
    PortBusy { port: u16, owner: Option<ExternalPortOwner> },
    /// An earlier instance or external holder still holds `run.lock`.
    LockHeld(Option<String>),
    /// Non-spec launch error (missing cwd, missing binary, symlink in log dir, etc.).
    Error(Words),
}

/// Verifies lock, exact approved `service.toml` bytes, cwd, executable, declared ports, and private log dir.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PreSpawnWork {
    pub data: Place,
    pub slug: String,
    pub owner: Owner,
    pub approved_program: Place,
    pub approved_hash: Sha256,
    pub cwd: Place,
    pub ports: Vec<u16>,
    pub lock: Place,
}

impl Work for PreSpawnWork {
    type Made = PreSpawn;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(15);

    fn work(self, outside: &mut dyn Outside) -> Result<PreSpawn, Refusal> {
        // 1. Never start beside a held run lock or uncertain process state.
        let proc_state = outside.service_inspect(&self.lock, None)?;
        if proc_state.may_run() {
            return Ok(PreSpawn::LockHeld(proc_state.held_by));
        }

        // 2. For user services, re-read `service.toml` from disk and verify exact approved bytes + resolved program.
        if matches!(self.owner, Owner::User) {
            let read = spec::read_spec_file(outside.files(), &self.data, &self.slug);
            match &read {
                SpecRead::Ok(text) if super::approve::spec_hash(text, &self.approved_program) == self.approved_hash => {}
                _ => return Ok(PreSpawn::Changed(read)),
            }
        }

        // 3. Verify cwd exists and is a folder.
        match outside.files().at(&self.cwd, Last::Followed) {
            Ok(Found { is: Some(thing), .. }) if thing.kind == Kind::Folder => {}
            Ok(_) | Err(_) => return Ok(PreSpawn::Error(Words::new("Its working folder is not there."))),
        }

        // 4. Verify the approved executable still exists and is executable.
        match spec::resolve_on_disk(outside.files(), std::slice::from_ref(&self.approved_program)) {
            Ok(Some(_)) => {}
            Ok(None) => return Ok(PreSpawn::Error(Words::new("Its approved program is not there any more."))),
            Err(why) => return Ok(PreSpawn::Error(Words::new(why.message()))),
        }

        // 5. Check every declared port (external owners are reported, never reclaimed).
        for &port in &self.ports {
            if let PortBusy::Held { pid, name, .. } = outside.port_owner(port) {
                let owner = pid.map(|pid| ExternalPortOwner { pid, name });
                return Ok(PreSpawn::PortBusy { port, owner });
            }
        }

        // 6. Ensure private 0o700 directories exist for the service and its `logs/` folder without following symlinks.
        let root = spec::services_dir(&self.data);
        let Some(svc_dir) = spec::service_dir(&self.data, &self.slug) else {
            return Ok(PreSpawn::Error(Words::new("Invalid service folder.")));
        };
        let Some(logs_dir) = svc_dir.inside("logs") else {
            return Ok(PreSpawn::Error(Words::new("Invalid service log folder.")));
        };
        if let (_, Err(not)) = folders_above(outside.files(), &root) {
            return Ok(PreSpawn::Error(Words::new(&format!("Its log folder cannot be made: {:?}.", not.why))));
        }
        for dir in [&root, &svc_dir, &logs_dir] {
            if let Err(why) = ensure_private_dir(outside.files(), dir) {
                return Ok(PreSpawn::Error(Words::new(why.message())));
            }
        }

        Ok(PreSpawn::Ready)
    }
}

/// Removes a user service's `<data>/services/<slug>` folder only after proving its `run.lock` is NOT held.
/// Never unlinks a held lock or signals an external/low-fd lock holder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeleteFilesWork {
    pub data: Place,
    pub slug: String,
    pub lock: Place,
    pub leader: Option<ProcessId>,
}

/// Outcome of lock-checked folder removal for `service.delete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DeleteOutcome {
    Removed,
    /// `run.lock` is still held (or uncertain): nothing was unlinked or removed.
    Held(String),
}

impl Work for DeleteFilesWork {
    type Made = DeleteOutcome;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(15);

    fn work(self, outside: &mut dyn Outside) -> Result<DeleteOutcome, Refusal> {
        let proc_state = outside.service_inspect(&self.lock, self.leader)?;
        if proc_state.may_run() {
            let note = proc_state.held_by.unwrap_or_else(|| "its run lock is still held".into());
            return Ok(DeleteOutcome::Held(note));
        }
        if !spec::slug_ok(&self.slug) {
            return Err(Refusal::new(ErrorCode::BadArguments, "Invalid service slug."));
        }
        // Verify the managed `<data>/services` parent itself is a real folder (never follow a symlink!).
        let root = spec::services_dir(&self.data);
        let root_real = match outside.files().at(&root, Last::Itself)? {
            Found { is: None, .. } => return Ok(DeleteOutcome::Removed),
            Found { real, is: Some(thing) } if thing.kind == Kind::Folder => real,
            Found { is: Some(thing), .. } if thing.kind == Kind::Link => {
                return Err(Refusal::new(ErrorCode::WrongKind, "The services folder is a symbolic link and cannot be removed."));
            }
            Found { is: Some(_), .. } => {
                return Err(Refusal::new(ErrorCode::WrongKind, "The services path is not a folder."));
            }
        };
        let Some(dir) = root_real.inside(&self.slug) else {
            return Err(Refusal::new(ErrorCode::BadArguments, "Invalid service slug."));
        };
        let (dir_real, dir_thing) = match outside.files().at(&dir, Last::Itself)? {
            Found { is: None, .. } => return Ok(DeleteOutcome::Removed),
            Found { real, is: Some(thing) } if thing.kind == Kind::Folder => (real, thing),
            Found { is: Some(thing), .. } if thing.kind == Kind::Link => {
                return Err(Refusal::new(ErrorCode::WrongKind, "The service folder is a symbolic link and cannot be removed."));
            }
            Found { is: Some(_), .. } => {
                return Err(Refusal::new(ErrorCode::WrongKind, "The service path is not a folder."));
            }
        };
        if dir_real.folder().as_ref() != Some(&root_real) {
            return Err(Refusal::new(ErrorCode::WrongKind, "The service folder resolved outside the managed services folder."));
        }
        let listed = outside.files().list(&dir_real, &Reach { entries: 128, depth: 8, enters: &|_| true })?;
        if listed.item.at != dir_real || listed.item.is.id != dir_thing.id || listed.item.is.kind != Kind::Folder {
            return Err(Refusal::new(ErrorCode::Stale, "The service folder changed while deleting. Try again."));
        }
        match outside.files().remove(&listed) {
            Ok(()) => Ok(DeleteOutcome::Removed),
            Err(NotDone { why: Hitch::Missing, .. }) => Ok(DeleteOutcome::Removed),
            Err(NotDone { why, .. }) => Err(Refusal::new(ErrorCode::NoAccess, format!("The service folder could not be removed: {why:?}."))),
        }
    }
}

fn ensure_private_dir(files: &mut dyn crate::engine::io::files::Files, dir: &Place) -> Result<(), Refusal> {
    match files.at(dir, Last::Itself)? {
        Found { real, is: Some(thing) } if thing.kind == Kind::Folder => {
            if thing.mode & 0o777 != 0o700 {
                files.set_mode(&Item { at: real, is: thing }, 0o700).map_err(|n| Refusal::new(ErrorCode::NoAccess, format!("Could not secure {}: {:?}.", dir.name(), n.why)))?;
            }
            Ok(())
        }
        Found { is: Some(thing), .. } if thing.kind == Kind::Link => Err(Refusal::new(ErrorCode::WrongKind, format!("{} is a symbolic link, not a folder.", dir.name()))),
        Found { is: Some(_), .. } => Err(Refusal::new(ErrorCode::WrongKind, format!("{} is not a folder.", dir.name()))),
        Found { is: None, .. } => {
            let made =
                files.make(dir, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(|n| Refusal::new(ErrorCode::NoAccess, format!("Could not make {}: {:?}.", dir.name(), n.why)))?;
            if made.is.mode & 0o777 != 0o700 {
                files.set_mode(&made, 0o700).map_err(|n| Refusal::new(ErrorCode::NoAccess, format!("Could not secure {}: {:?}.", dir.name(), n.why)))?;
            }
            Ok(())
        }
    }
}

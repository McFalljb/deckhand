//! Long-running programs that Deckhand keeps running: spec parsing, approval, port reservation,
//! supervisor state machine, health probes, ownership verification, and views.
//!
//! One durable `Record` in `Kept<ServiceId, Record>` holds each service's approved spec bytes, pinned executable path,
//! owner, and placement. One durable `Life` in `Kept<ServiceId, Life>` records each service's active/latest life
//! (written before the holder spawns anything) so restarts, crashes, and deletes always know what ran.

mod approve;
mod health;
mod owns;
#[cfg(test)]
mod proofs;
mod run;
mod spec;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{command::automation::ServiceRow, id::ServiceId, table::Table, text::Sha256, view::AttentionView};

pub use self::{
    approve::{Approved, Observed, Owner, Record, approve_plugin_service, hash_short, lookup, port_conflict, record_disk_look, reserved_ports, row_for, spec_hash, total_count},
    health::{STOP_ALL_WAIT, backoff_ms},
    owns::{LockOccupancy, ObservedProc, eligible_for_signal, may_run, member_ours, owns_service_port},
    run::{
        Claim, DesiredAction, Effects, Event, Facts, GenerationSlot, HolderState, Life, LifePhase, Machine, StartReason, Status, StepRefusal, StopIntent, Why, is_stopping, stop_all,
        stop_plugin_services,
    },
    spec::{
        CommandLine, ExternalPortOwner, Image, ParsedSpec, PortConflict, SERVICES_MAX, Secrets, SpecRead, capture_spec_image, from_spec, launch_argv, launch_env, lock_path, log_path, parse, parse_id,
        plugin_id, port_busy_note, program_candidates, read_spec_file, resolve_cwd, resolve_on_disk, service_dir, services_dir, shell_is_posix, slug_of, slug_ok, spec_path, user_id, write_spec_file,
    },
};

use crate::{
    engine::{Cx, Now, command::stubs},
    model::{self, Domain, Model, rows::state},
    views::See,
};

use self::{
    approve::{LookEpoch, Saving},
    run::Runtime,
};

state! {
    pub struct Services {
        /// Every approved service, persisted across restarts. Unreadable or tampered rows stay in `unread` and fail closed.
        services: Kept<ServiceId, Record> = "services",
        /// One durable runtime life record per service, written before launch so crashes and restarts never lose a child.
        lives: Kept<ServiceId, Life> = "service_lives",
        /// Latest disk observation for user services whose `service.toml` differs from the approved hash or cannot be read.
        observed: Live<ServiceId, Observed>,
        /// In-flight `service.save` writes currently touching disk: serializes per-service writes and reserves ports/slots.
        saving: Live<ServiceId, Saving>,
        /// Abandoned `service.save` reservations waiting for their worker to finish before release.
        draining: Live<ServiceId, Moment>,
        /// Per-service approval/observation epochs so delayed `service.list` reads cannot overwrite newer state.
        looks: Live<ServiceId, LookEpoch>,
        /// Monotonic sequence counter for `looks` epochs and read ordering within this run of the core.
        next_seq: Live<(), u64>,
        /// Per-service in-memory supervisor state machine, timers, and in-flight worker guards.
        runtime: Live<ServiceId, Runtime>,
        /// True after the initial holder attach has reconciled persisted lives on this boot.
        booted: Live<(), bool>,
        /// Shared hard deadline for `stop_all` during graceful core shutdown (12 s budget).
        stop_all_deadline: Live<(), Moment>,
        /// True while `stop_all` is enrolling the batch; prevents an idle service from clearing the batch early.
        stop_all_enrolling: Live<(), bool>,
        /// In-flight `service.delete` reservations blocking concurrent starts, saves, and duplicate deletes.
        deleting: Live<ServiceId, ()>,
        /// Abandoned `service.delete` reservations waiting for `DeleteFilesWork` to finish before release.
        deleting_drain: Live<ServiceId, Moment>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// A service spec was saved and approved (starts fresh `deckhand` services or replaces a running one).
    Saved { service: ServiceId, hash: Sha256, fresh: bool },
    /// A user service's `service.toml` on disk flipped between matching and differing from its approved hash.
    Changed { service: ServiceId, changed: bool },
    /// Every managed service finished stopping (or hit the hard 12-second `StopAll` budget).
    AllStopped,
}

impl Domain for Services {
    fn start(cx: &mut Cx<'_>) {
        approve::start(cx);
        run::start(cx);
    }

    fn next(model: &Model, now: Now) -> Option<Moment> {
        match (approve::next(model), run::next(model, now)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn due(cx: &mut Cx<'_>) {
        approve::due(cx);
        run::due(cx);
    }

    fn keeps_awake(model: &Model, _: Now) -> bool {
        run::keeps_awake(model)
    }

    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        run::hear(cx, news);
    }

    fn check(model: &Model) {
        approve::check(model);
        run::check(model);
    }
}

pub fn services(see: &See<'_>) -> Option<Table<ServiceId, ServiceRow>> {
    approve::view(see)
}

pub fn in_attention(see: &See<'_>, into: &mut AttentionView) {
    approve::in_attention(see, into);
}

stubs! {
    Services;
    automation: ServiceLogs;
}

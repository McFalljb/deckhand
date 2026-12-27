//! Long-running programs that Deckhand keeps running: spec parsing, approval, port reservation, and views.
//!
//! One durable `Record` in `Kept<ServiceId, Record>` holds each service's approved spec bytes, pinned executable path,
//! owner, and placement. Live disk edits live in `observed`, keeping the approved bytes intact until the user reviews
//! and saves again (`service.save`). S2 (`run`, `health`, `owns`) and S3 (`logs`, `login_agent`) build on these records,
//! spec helpers, and `News` without changing the approval boundary.

mod approve;
#[cfg(test)]
mod proofs;
mod spec;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{command::automation::ServiceRow, id::ServiceId, table::Table, text::Sha256, view::AttentionView};

pub use self::{
    approve::{Approved, Observed, Owner, Record, approve_plugin_service, hash_short, lookup, port_conflict, record_disk_look, reserved_ports, row_for, spec_hash, total_count},
    spec::{
        CommandLine, ExternalPortOwner, Image, ParsedSpec, PortConflict, SERVICES_MAX, Secrets, SpecRead, capture_spec_image, from_spec, launch_argv, launch_env, lock_path, log_path, parse, parse_id,
        plugin_id, port_busy_note, program_candidates, read_spec_file, resolve_cwd, resolve_on_disk, service_dir, services_dir, shell_is_posix, slug_of, slug_ok, spec_path, user_id, write_spec_file,
    },
};

use crate::{
    engine::{Cx, Now, command::stubs},
    model::{Domain, Model, rows::state},
    views::See,
};

use self::approve::{LookEpoch, Saving};

state! {
    pub struct Services {
        /// Every approved service, persisted across restarts. Unreadable or tampered rows stay in `unread` and fail closed.
        services: Kept<ServiceId, Record> = "services",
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
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// A service spec was saved and approved (S2 starts fresh `deckhand` services or replaces a running one).
    Saved { service: ServiceId, hash: Sha256, fresh: bool },
    /// A user service's `service.toml` on disk flipped between matching and differing from its approved hash.
    Changed { service: ServiceId, changed: bool },
}

impl Domain for Services {
    fn start(cx: &mut Cx<'_>) {
        approve::start(cx);
    }

    fn next(model: &Model, _: Now) -> Option<Moment> {
        approve::next(model)
    }

    fn due(cx: &mut Cx<'_>) {
        approve::due(cx);
    }

    fn check(model: &Model) {
        approve::check(model);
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
    automation: ServiceLogs ServiceStart ServiceStop ServiceRestart ServiceDelete;
}

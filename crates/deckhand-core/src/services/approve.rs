//! Service approval, persisted `Kept` records, `service.save` and `service.list` handlers, and the `services` view.
//!
//! Approval binds the exact bytes of `service.toml` together with the resolved executable path (`program`).
//! Unreadable or tampered rows stay in `Kept`'s `unread` set and fail closed without crashing `check()`.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target, Verdict, decide},
    caller::{Caller, Placement},
    command::{
        CommandName,
        automation::{ServiceList, ServiceListReply, ServiceReply, ServiceRow, ServiceSave, ServiceText},
        library::LedgerKind,
    },
    error::{ErrorCode, Refusal},
    id::{PluginId, ServiceId},
    policy::Reach,
    table::Table,
    text::{Line, Sha256, Text, Wall},
    view::{AttentionRow, AttentionView, Mark},
};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use sha2::Digest as _;

use crate::{
    engine::{
        Cx, GivenUp, Outcome, Step,
        command::Handle,
        io::{Effect, Outside, Pool, Work, files::Last},
        on,
        tokens::Given,
    },
    launch, ledger,
    model::{
        Model,
        place::{Place, Words},
        rows::Unread,
    },
    views::See,
};

use super::{
    News, Services,
    spec::{self, CommandLine, Image, ParsedSpec, PortConflict, SERVICES_MAX, Secrets, SpecRead},
};

const DRAIN_AGAIN: Duration = Duration::from_secs(1);
const UNREAD_SERVICE_LABEL: &str = "an unread service";

/// Who owns a service. Leaves room for future project-owned services without breaking stored rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Owner {
    User,
    Plugin { plugin: PluginId },
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum StoredOwner {
    User {
        #[serde(default, flatten)]
        extra: BTreeMap<String, Json>,
    },
    Plugin {
        plugin: PluginId,
        #[serde(default, flatten)]
        extra: BTreeMap<String, Json>,
    },
}

/// The approved spec text pinned together with its resolved executable path and SHA-256 digest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredApproved", into = "StoredApproved")]
pub struct Approved {
    toml: Arc<str>,
    program: Place,
    hash: Sha256,
    approved_at: Wall,
    extra: BTreeMap<String, Json>,
}

#[derive(Serialize, Deserialize)]
struct StoredApproved {
    toml: String,
    program: Place,
    hash: Sha256,
    approved_at: Wall,
    #[serde(default, flatten)]
    extra: BTreeMap<String, Json>,
}

impl From<Approved> for StoredApproved {
    fn from(it: Approved) -> Self {
        Self { toml: it.toml.to_string(), program: it.program, hash: it.hash, approved_at: it.approved_at, extra: it.extra }
    }
}

impl TryFrom<StoredApproved> for Approved {
    type Error = &'static str;
    fn try_from(stored: StoredApproved) -> Result<Self, Self::Error> {
        // Reject tampered hashes or specs written by a newer core so `Kept` keeps them unread and fails closed.
        if spec_hash(&stored.toml, &stored.program) != stored.hash {
            return Err("service approval hash does not match its spec and resolved program");
        }
        spec::parse(&stored.toml).map_err(|_| "service spec cannot be parsed by this version of Deckhand")?;
        Ok(Self { toml: Arc::from(stored.toml), program: stored.program, hash: stored.hash, approved_at: stored.approved_at, extra: stored.extra })
    }
}

impl Approved {
    pub fn new(toml: Arc<str>, program: Place, approved_at: Wall) -> Result<Self, Refusal> {
        spec::parse(&toml)?;
        let hash = spec_hash(&toml, &program);
        Ok(Self { toml, program, hash, approved_at, extra: BTreeMap::new() })
    }

    fn update(&mut self, toml: Arc<str>, program: Place, approved_at: Wall) -> Result<(), Refusal> {
        spec::parse(&toml)?;
        self.hash = spec_hash(&toml, &program);
        self.toml = toml;
        self.program = program;
        self.approved_at = approved_at;
        Ok(())
    }

    pub fn toml(&self) -> &str {
        &self.toml
    }

    pub fn program(&self) -> &Place {
        &self.program
    }

    pub fn hash(&self) -> Sha256 {
        self.hash
    }

    pub fn approved_at(&self) -> Wall {
        self.approved_at
    }

    /// True iff `disk_toml` hashed with this approval's pinned program equals the approved digest.
    pub fn matches_disk(&self, disk_toml: &str) -> bool {
        spec_hash(disk_toml, &self.program) == self.hash
    }
}

/// One durable service record in `Kept<ServiceId, Record>`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "StoredRecord", into = "StoredRecord")]
pub struct Record {
    pub owner: Owner,
    pub slug: String,
    pub approved: Approved,
    pub placement: Placement,
    pub stopped_by_user: bool,
    pub restarts: u32,
    owner_extra: BTreeMap<String, Json>,
    extra: BTreeMap<String, Json>,
}

#[derive(Serialize, Deserialize)]
struct StoredRecord {
    owner: StoredOwner,
    slug: String,
    approved: Approved,
    placement: Placement,
    #[serde(default)]
    stopped_by_user: bool,
    #[serde(default)]
    restarts: u32,
    #[serde(default, flatten)]
    extra: BTreeMap<String, Json>,
}

impl From<Record> for StoredRecord {
    fn from(it: Record) -> Self {
        let owner = match it.owner {
            Owner::User => StoredOwner::User { extra: it.owner_extra },
            Owner::Plugin { plugin } => StoredOwner::Plugin { plugin, extra: it.owner_extra },
        };
        Self { owner, slug: it.slug, approved: it.approved, placement: it.placement, stopped_by_user: it.stopped_by_user, restarts: it.restarts, extra: it.extra }
    }
}

impl TryFrom<StoredRecord> for Record {
    type Error = &'static str;
    fn try_from(stored: StoredRecord) -> Result<Self, Self::Error> {
        let (owner, owner_extra) = match stored.owner {
            StoredOwner::User { extra } => (Owner::User, extra),
            StoredOwner::Plugin { plugin, extra } => (Owner::Plugin { plugin }, extra),
        };
        let record = Self {
            owner,
            slug: stored.slug,
            approved: stored.approved,
            placement: stored.placement,
            stopped_by_user: stored.stopped_by_user,
            restarts: stored.restarts,
            owner_extra,
            extra: stored.extra,
        };
        if record.service_id().is_none() {
            return Err("invalid service identity");
        }
        Ok(record)
    }
}

impl Record {
    /// Parses the approved spec. Guaranteed valid by `Approved`'s constructor and deserialize check.
    pub fn spec(&self) -> ParsedSpec {
        spec::parse(self.approved.toml()).expect("approved spec is always valid")
    }

    /// Canonical `ServiceId` derived from `owner` and `slug`, or `None` if invalid or overlong.
    pub fn service_id(&self) -> Option<ServiceId> {
        match &self.owner {
            Owner::User => spec::user_id(&self.slug),
            Owner::Plugin { plugin } => spec::plugin_id(plugin, &self.slug),
        }
    }
}

/// Live disk observation for a user service's `service.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Observed {
    pub changed: bool,
    pub file: Option<Arc<str>>,
    pub note: Option<Words>,
}

/// In-flight `service.save` write reservation held while `WriteSpecWork` is running.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Saving {
    pub fresh: bool,
    pub ports: Vec<u16>,
    pub name: Line,
}

/// Per-service monotonic generation so delayed `service.list` reads never clobber newer saves or reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct LookEpoch {
    pub state_seq: u64,
    pub last_look: u64,
}

/// Domain-separated, length-prefixed SHA-256 over the exact spec text and resolved executable path.
///
/// Format: `"deckhand-service-v1\0" || len(toml) || ":" || toml || "\0argv0\0" || program`.
pub fn spec_hash(toml: &str, program: &Place) -> Sha256 {
    let mut hasher = sha2::Sha256::new();
    hasher.update(b"deckhand-service-v1\0");
    hasher.update(toml.len().to_string().as_bytes());
    hasher.update(b":");
    hasher.update(toml.as_bytes());
    hasher.update(b"\0argv0\0");
    hasher.update(program.told().as_str().as_bytes());
    Sha256(hasher.finalize().into())
}

/// First 8 bytes of a `Sha256` as a big-endian `u64` (for S2's compact supervisor state machine).
pub fn hash_short(hash: &Sha256) -> u64 {
    u64::from_be_bytes(hash.0[..8].try_into().expect("32 bytes"))
}

// ---- startup validation, invariants and queries

/// Validates loaded `Kept` rows on startup and quarantines identity mismatches, duplicate-port conflicts,
/// or overflow rows beyond `SERVICES_MAX` into `unread` without deleting them from the store.
pub(crate) fn start(cx: &mut Cx<'_>) {
    let mut bad: BTreeSet<ServiceId> = BTreeSet::new();
    let mut port_owners: BTreeMap<u16, Vec<ServiceId>> = BTreeMap::new();
    for (id, rec) in cx.model[Services].services.iter() {
        if rec.service_id().as_ref() != Some(id) {
            bad.insert(id.clone());
            continue;
        }
        for port in rec.spec().ports {
            port_owners.entry(port).or_default().push(id.clone());
        }
    }
    for owners in port_owners.into_values() {
        if owners.len() > 1 {
            bad.extend(owners);
        }
    }
    let remaining: Vec<ServiceId> = cx.model[Services].services.iter().map(|(id, _)| id.clone()).filter(|id| !bad.contains(id)).collect();
    if remaining.len() > SERVICES_MAX {
        bad.extend(remaining.into_iter().skip(SERVICES_MAX));
    }
    for id in bad {
        cx.model[Services].services.quarantine_unread(&id);
    }
}

pub(crate) fn next(model: &Model) -> Option<Moment> {
    model[Services].draining.iter().map(|(_, at)| *at).min()
}

/// Releases deferred reservations once their abandoned `WriteSpecWork` worker has actually exited.
pub(crate) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    for id in cx.model[Services].draining.remove_each(|_, at| *at <= now) {
        if cx.is_at_work(|step: &AfterWrite| step.id == id) {
            cx.model[Services].draining.insert(id, now.after(DRAIN_AGAIN));
        } else {
            cx.model[Services].saving.remove(&id);
            advance_state_epoch(cx, &id);
        }
    }
}

/// Checks every readable service's invariants without crashing when `Kept` holds unread rows from a newer core.
pub fn check(model: &Model) {
    let services = &model[Services].services;
    let saving = &model[Services].saving;
    assert!(services.len() + in_flight_creates(model) <= SERVICES_MAX, "more readable + in-flight services than SERVICES_MAX");
    let mut seen_ports: BTreeMap<u16, ServiceId> = BTreeMap::new();
    for (id, rec) in services.iter() {
        assert_eq!(rec.service_id().as_ref(), Some(id), "service key {id} does not match owner/slug");
        assert!(spec::slug_ok(&rec.slug), "service {id} has an invalid slug");
        assert_eq!(spec_hash(rec.approved.toml(), rec.approved.program()), rec.approved.hash(), "service {id} approved hash mismatch");
        let parsed = spec::parse(rec.approved.toml()).expect("approved spec must parse");
        for port in parsed.ports {
            if let Some(other) = seen_ports.insert(port, id.clone()) {
                panic!("port {port} is declared by both {other} and {id}");
            }
        }
    }
    let mut saving_ports: BTreeMap<u16, ServiceId> = BTreeMap::new();
    for (id, in_flight) in saving.iter() {
        if in_flight.fresh {
            assert!(services.find(id).is_none(), "fresh in-flight save {id} already exists in store");
        } else {
            assert!(services.get(id).is_some(), "update in-flight save {id} missing from store");
        }
        for &port in &in_flight.ports {
            if let Some(other) = seen_ports.get(&port)
                && other != id
            {
                panic!("in-flight save {id} conflicts with saved service {other} on port {port}");
            }
            if let Some(other) = saving_ports.insert(port, id.clone()) {
                panic!("in-flight saves {other} and {id} both reserve port {port}");
            }
        }
    }
    for (id, _) in model[Services].draining.iter() {
        assert!(saving.get(id).is_some(), "draining reservation {id} missing from saving");
    }
    for (id, _) in model[Services].deleting_drain.iter() {
        assert!(model[Services].deleting.get(id).is_some(), "deleting_drain reservation {id} missing from deleting");
    }
    for (id, _) in model[Services].observed.iter() {
        assert!(services.get(id).is_some(), "observed state for unknown service {id}");
    }
}

pub(super) fn is_deleting(model: &Model, id: &ServiceId) -> bool {
    model[Services].deleting.get(id).is_some()
        || model[Services]
            .runtime
            .get(id)
            .is_some_and(|rt| rt.machine.pending_delete || rt.machine.deleted || (rt.machine.status == super::run::Status::Stopping && rt.machine.intent == super::run::StopIntent::Delete))
}

fn in_flight_creates(model: &Model) -> usize {
    model[Services].saving.iter().filter(|(_, s)| s.fresh).count()
}

/// Total services known in the store, including unread rows from a newer core.
pub fn total_count(model: &Model) -> usize {
    let services = &model[Services].services;
    services.len() + services.unread().count() + usize::from(services.has_unread_key())
}

/// Looks up a service by id, distinguishing missing (`Ok(None)`) from unreadable (`Err(CoreOutdated)`).
pub fn lookup<'a>(model: &'a Model, id: &ServiceId) -> Result<Option<&'a Record>, Refusal> {
    match model[Services].services.find(id) {
        None => Ok(None),
        Some(Ok(rec)) => Ok(Some(rec)),
        Some(Err(Unread)) => Err(core_outdated(id)),
    }
}

enum PortClaim {
    /// A readable saved service or in-flight save carrying a redacted display label.
    Known { id: ServiceId, label: Line, ports: Vec<u16> },
    /// An unread row whose declared ports could be recovered; never exposes a spec name.
    Unread { id: Option<ServiceId>, ports: Vec<u16> },
    /// An unread row whose ports cannot be read by this version of Deckhand (fails closed).
    Opaque,
}

fn port_claims(model: &Model, exclude: Option<&ServiceId>) -> Vec<PortClaim> {
    let mut claims = Vec::new();
    for (id, rec) in model[Services].services.iter() {
        if exclude == Some(id) {
            continue;
        }
        let parsed = rec.spec();
        if !parsed.ports.is_empty() {
            let secrets = Secrets::from_pass_env(model, &parsed.pass_env);
            claims.push(PortClaim::Known { id: id.clone(), label: secrets.line(parsed.name.as_str()), ports: parsed.ports });
        }
    }
    for (id, in_flight) in model[Services].saving.iter() {
        if exclude == Some(id) || in_flight.ports.is_empty() {
            continue;
        }
        claims.push(PortClaim::Known { id: id.clone(), label: in_flight.name.clone(), ports: in_flight.ports.clone() });
    }
    let exclude_key = exclude.and_then(|id| serde_json::to_string(id).ok());
    for (raw_key, raw_row) in model[Services].services.unread_rows() {
        if exclude_key.as_deref() == Some(raw_key) {
            continue;
        }
        claims.push(inspect_unread_row(raw_key, raw_row));
    }
    claims
}

fn inspect_unread_row(raw_key: &str, raw_row: &str) -> PortClaim {
    let id: Option<ServiceId> = serde_json::from_str(raw_key).ok();
    let Ok(Json::Object(obj)) = serde_json::from_str::<Json>(raw_row) else {
        return PortClaim::Opaque;
    };
    let Some(toml) = obj.get("approved").and_then(|a| a.get("toml")).and_then(Json::as_str) else {
        return PortClaim::Opaque;
    };
    let Ok(mut ports) = spec::extract_ports_from_toml(toml) else {
        return PortClaim::Opaque;
    };
    if let Some(json_ports) = obj.get("ports") {
        let Some(arr) = json_ports.as_array() else {
            return PortClaim::Opaque;
        };
        for item in arr {
            let Some(port) = item.as_u64().and_then(|n| u16::try_from(n).ok()).filter(|&p| p != 0) else {
                return PortClaim::Opaque;
            };
            if !ports.contains(&port) {
                ports.push(port);
            }
        }
    }
    PortClaim::Unread { id, ports }
}

/// Checks whether any other saved, in-flight, or unread service (stopped included) already declares any port in `ports`.
pub fn port_conflict(model: &Model, exclude: Option<&ServiceId>, ports: &[u16]) -> Option<PortConflict> {
    if ports.is_empty() {
        return None;
    }
    let claims = port_claims(model, exclude);
    let named = claims.iter().filter_map(|claim| match claim {
        PortClaim::Known { id, label, ports } => Some((id.clone(), label.clone(), ports.as_slice())),
        PortClaim::Unread { id: Some(id), ports } if !ports.is_empty() => Some((id.clone(), Line::cleaned(UNREAD_SERVICE_LABEL), ports.as_slice())),
        PortClaim::Unread { .. } | PortClaim::Opaque => None,
    });
    spec::port_conflict(ports, named)
}

/// Validates that `ports` do not collide with any readable, in-flight, or unread service (failing closed on opaque unread rows).
fn check_ports(model: &Model, exclude: Option<&ServiceId>, ports: &[u16]) -> Result<(), Refusal> {
    if ports.is_empty() {
        return Ok(());
    }
    let mut opaque = false;
    for claim in port_claims(model, exclude) {
        match claim {
            PortClaim::Known { id, label, ports: their_ports } => {
                if let Some(&port) = ports.iter().find(|p| their_ports.contains(p)) {
                    return Err(port_conflict_refusal(&PortConflict { port, owner: id, owner_name: label }));
                }
            }
            PortClaim::Unread { id, ports: their_ports } => {
                if let Some(&port) = ports.iter().find(|p| their_ports.contains(p)) {
                    return Err(unread_port_conflict_refusal(port, id.as_ref()));
                }
            }
            PortClaim::Opaque => opaque = true,
        }
    }
    if opaque {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote a service whose ports this version cannot read, so declaring ports is refused."));
    }
    Ok(())
}

/// All ports currently reserved across all readable, in-flight, and parseable unread services (stopped included).
pub fn reserved_ports(model: &Model) -> BTreeMap<u16, ServiceId> {
    let mut out = BTreeMap::new();
    for claim in port_claims(model, None) {
        match claim {
            PortClaim::Known { id, ports, .. } | PortClaim::Unread { id: Some(id), ports } => {
                for port in ports {
                    out.entry(port).or_insert_with(|| id.clone());
                }
            }
            PortClaim::Unread { id: None, .. } | PortClaim::Opaque => {}
        }
    }
    out
}

fn bump_seq(cx: &mut Cx<'_>) -> u64 {
    let next = cx.model[Services].next_seq.get(&()).copied().unwrap_or(0) + 1;
    cx.model[Services].next_seq.insert((), next);
    next
}

fn advance_state_epoch(cx: &mut Cx<'_>, id: &ServiceId) {
    let seq = bump_seq(cx);
    let prev = cx.model[Services].looks.get(id).copied().unwrap_or_default();
    cx.model[Services].looks.insert(id.clone(), LookEpoch { state_seq: seq, last_look: prev.last_look.max(seq) });
}

/// Updates live disk observation for a user service after a worker reads its `service.toml`.
pub fn record_disk_look(cx: &mut Cx<'_>, id: &ServiceId, read: SpecRead) {
    if cx.model[Services].services.get(id).is_none() {
        return;
    }
    let seq = bump_seq(cx);
    let prev = cx.model[Services].looks.get(id).copied().unwrap_or_default();
    cx.model[Services].looks.insert(id.clone(), LookEpoch { state_seq: prev.state_seq, last_look: prev.last_look.max(seq) });
    apply_disk_look(cx, id, read);
}

fn apply_disk_look(cx: &mut Cx<'_>, id: &ServiceId, read: SpecRead) {
    let Some(rec) = cx.model[Services].services.get(id) else {
        return;
    };
    let was_changed = cx.model[Services].observed.get(id).is_some_and(|obs| obs.changed);
    let next = match read {
        SpecRead::Ok(text) if rec.approved.matches_disk(&text) => None,
        SpecRead::Ok(text) => Some(Observed { changed: true, file: Some(text), note: None }),
        SpecRead::Missing => Some(Observed { changed: true, file: None, note: Some(Words::new("service.toml is missing.")) }),
        SpecRead::Refused(why) => Some(Observed { changed: true, file: None, note: Some(why) }),
    };
    let is_changed = next.is_some();
    match next {
        Some(obs) => {
            cx.model[Services].observed.insert(id.clone(), obs);
        }
        None => {
            cx.model[Services].observed.remove(id);
        }
    }
    if was_changed != is_changed {
        cx.tell(News::Changed { service: id.clone(), changed: is_changed });
    }
}

/// Creates or updates a durable service `Record` in place so placement, owner, counters, and unknown JSON fields are preserved.
fn commit_approval(cx: &mut Cx<'_>, id: &ServiceId, owner: Owner, slug: String, toml: Arc<str>, program: Place) -> Result<(Sha256, bool), Refusal> {
    let now = cx.now().wall;
    let (record, fresh) = match cx.model[Services].services.get(id).cloned() {
        Some(mut existing) => {
            existing.approved.update(toml, program, now)?;
            (existing, false)
        }
        None => {
            let approved = Approved::new(toml, program, now)?;
            let record = Record { owner, slug, approved, placement: Placement::Host, stopped_by_user: false, restarts: 0, owner_extra: BTreeMap::new(), extra: BTreeMap::new() };
            (record, true)
        }
    };
    let hash = record.approved.hash();
    cx.model[Services].services.insert(id.clone(), record);
    cx.model[Services].observed.remove(id);
    advance_state_epoch(cx, id);
    Ok((hash, fresh))
}

/// Seam for W4-I (`plugins`) to approve/update a plugin-owned service with exact bytes and resolved program.
pub fn approve_plugin_service(cx: &mut Cx<'_>, plugin: PluginId, slug: &str, toml: Arc<str>, program: Place) -> Result<ServiceId, Refusal> {
    let id = spec::plugin_id(&plugin, slug).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid plugin service slug."))?;
    let parsed = spec::parse(&toml)?;
    if cx.model[Services].saving.get(&id).is_some() {
        return Err(Refusal::new(ErrorCode::Busy, format!("Service {id} is already being saved. Try again.")));
    }
    if is_deleting(cx.model, &id) {
        return Err(Refusal::new(ErrorCode::Busy, format!("Service {id} is being deleted.")));
    }
    let existing = lookup(cx.model, &id)?;
    if existing.is_none() && total_count(cx.model) + in_flight_creates(cx.model) >= SERVICES_MAX {
        return Err(Refusal::new(ErrorCode::NoRoom, format!("At most {SERVICES_MAX} services.")));
    }
    check_ports(cx.model, Some(&id), &parsed.ports)?;
    let (hash, fresh) = commit_approval(cx, &id, Owner::Plugin { plugin }, slug.to_owned(), toml, program)?;
    cx.tell(News::Saved { service: id.clone(), hash, fresh });
    Ok(id)
}

// ---- view and rows

/// Builds the `services` view table for callers permitted to list services.
pub fn view(see: &See<'_>) -> Option<Table<ServiceId, ServiceRow>> {
    if !can_see_services(see) {
        return None;
    }
    let rows = see.model[Services].services.iter().map(|(id, rec)| (id.clone(), row_for(see, id, rec))).collect();
    Some(Table(rows))
}

/// Adds changed services needing user review to the attention view.
pub fn in_attention(see: &See<'_>, into: &mut AttentionView) {
    if !can_see_services(see) {
        return;
    }
    for (id, rec) in see.model[Services].services.iter() {
        let Some(obs) = see.model[Services].observed.get(id).filter(|obs| obs.changed) else {
            continue;
        };
        let parsed = rec.spec();
        let secrets = Secrets::from_pass_env(see.model, &parsed.pass_env);
        let name = secrets.line(parsed.name.as_str());
        let title = match &obs.note {
            Some(note) => see.line(&Words::new(&secrets.hide(&format!("{}: {}", name.as_str(), note.told())))),
            None => Line::cleaned(&format!("{}: changed, review before starting", name.as_str())),
        };
        into.rows.push(AttentionRow { mark: Mark::Question, unseen: true, title, at: rec.approved.approved_at(), ask: None, session: None, tab: None, job: None, service: Some(id.clone()) });
    }
}

fn can_see_services(see: &See<'_>) -> bool {
    decide(see.who.asker(&Given(see.model)), CommandName::ServiceList, &Target::new(Reach::AllLocal, Is::Deckhand)) == Verdict::Allow
}

pub fn row_for(see: &See<'_>, id: &ServiceId, rec: &Record) -> ServiceRow {
    let parsed = rec.spec();
    let secrets = Secrets::from_pass_env(see.model, &parsed.pass_env);
    let obs = see.model[Services].observed.get(id);
    let changed = obs.is_some_and(|it| it.changed);
    let overlay = super::run::row_overlay(see.model, id, rec, changed);
    let name = secrets.line(parsed.name.as_str());
    let description = parsed.description.as_ref().map(|d| see.line(&Words::new(&secrets.hide(d.as_str()))));
    let note =
        overlay.note.or_else(|| obs.and_then(|it| it.note.as_ref())).map(|words| see.line(&Words::new(&secrets.hide(words.told())))).or_else(|| changed.then(|| Line::cleaned("changed: review")));
    let ports = (!parsed.ports.is_empty()).then_some(parsed.ports);
    let plugin = match &rec.owner {
        Owner::Plugin { plugin } => Some(plugin.clone()),
        Owner::User => None,
    };
    ServiceRow {
        service: id.clone(),
        name,
        status: overlay.status,
        health: overlay.health,
        restarts: rec.restarts,
        stopped_by_user: rec.stopped_by_user,
        changed,
        start: parsed.start,
        restart: parsed.restart,
        hash: rec.approved.hash(),
        placement: rec.placement,
        description,
        ports,
        since: overlay.since,
        pid: overlay.pid,
        last_exit: overlay.last_exit,
        exit: overlay.exit,
        note,
        open: parsed.open,
        plugin,
        every_interface: overlay.every_interface,
    }
}

fn text_for(see: &See<'_>, rec: &Record, obs: Option<&Observed>) -> Option<ServiceText> {
    // Browsers can never save a service spec, so they do not receive `ServiceText`.
    if matches!(see.who, Caller::UserInBrowser { .. }) {
        return None;
    }
    let approved = Text::new(rec.approved.toml()).ok()?;
    let file = obs.filter(|it| it.changed).and_then(|it| it.file.as_deref()).and_then(|s| Text::new(s).ok());
    Some(ServiceText { approved, program: see.host(rec.approved.program()), file })
}

// ---- service.list

impl Handle<Services> for ServiceList {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceListReply> {
        let Some(id) = self.service else {
            let see = cx.see();
            let services = cx.model[Services].services.iter().map(|(id, rec)| row_for(&see, id, rec)).collect();
            return Ok(ServiceListReply { services, text: None }.into());
        };
        let rec = lookup(cx.model, &id)?.ok_or_else(|| not_found(&id))?;
        match &rec.owner {
            Owner::User => {
                let slug = rec.slug.clone();
                let data = cx.model.engine.data().clone();
                let state_seq = cx.model[Services].looks.get(&id).map_or(0, |e| e.state_seq);
                let look_seq = bump_seq(cx);
                let work = ReadSpecWork { data, slug };
                cx.wait(on::work(work), AfterListRead { service: id, state_seq, look_seq })
            }
            Owner::Plugin { .. } => {
                let see = cx.see();
                let obs = cx.model[Services].observed.get(&id);
                let row = row_for(&see, &id, rec);
                let text = text_for(&see, rec, obs);
                Ok(ServiceListReply { services: vec![row], text }.into())
            }
        }
    }
}

#[derive(Debug, PartialEq)]
struct ReadSpecWork {
    data: Place,
    slug: String,
}

impl Work for ReadSpecWork {
    type Made = SpecRead;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<SpecRead, Refusal> {
        Ok(spec::read_spec_file(outside.files(), &self.data, &self.slug))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct AfterListRead {
    service: ServiceId,
    state_seq: u64,
    look_seq: u64,
}

impl Step for AfterListRead {
    type Came = SpecRead;
    type Reply = ServiceListReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<SpecRead, Refusal>) -> Outcome<ServiceListReply> {
        let read = came?;
        if lookup(cx.model, &self.service)?.is_none() {
            return Err(not_found(&self.service));
        }
        let epoch = cx.model[Services].looks.get(&self.service).copied().unwrap_or_default();
        let in_flight_save = cx.model[Services].saving.get(&self.service).is_some();
        if !in_flight_save && epoch.state_seq == self.state_seq && self.look_seq > epoch.last_look {
            cx.model[Services].looks.insert(self.service.clone(), LookEpoch { state_seq: epoch.state_seq, last_look: self.look_seq });
            apply_disk_look(cx, &self.service, read);
        }
        let rec = lookup(cx.model, &self.service)?.ok_or_else(|| not_found(&self.service))?;
        let see = cx.see();
        let obs = cx.model[Services].observed.get(&self.service);
        let row = row_for(&see, &self.service, rec);
        let text = text_for(&see, rec, obs);
        Ok(ServiceListReply { services: vec![row], text }.into())
    }
}

// ---- service.save

impl Handle<Services> for ServiceSave {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::AllLocal, Is::Deckhand))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<ServiceReply> {
        let parsed = spec::parse(self.toml.as_str())?;
        let target_slug = validate_save_target(cx.model, self.service.as_ref(), self.hash, &parsed)?;
        let home = cx.model.engine.home().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Deckhand doesn't know your home folder yet."))?;
        spec::resolve_cwd(home, home, parsed.cwd.as_deref())?;
        let candidates = spec::program_candidates(&parsed.command, launch::users_have(cx.model, "PATH"), launch::users_have(cx.model, "SHELL"))?;
        let taken_slugs = if target_slug.is_none() { known_user_slugs(cx.model) } else { BTreeSet::new() };
        let base_slug = spec::slug_of(parsed.name.as_str());
        let missing_msg = missing_program_message(&parsed.command);
        let work = ResolveForSave { data: cx.model.engine.data().clone(), candidates, existing_slug: target_slug, base_slug, taken_slugs, missing_msg };
        cx.wait(on::work(work), AfterResolve { toml: Arc::from(self.toml.as_str()), service: self.service, expected_hash: self.hash })
    }
}

fn validate_save_target(model: &Model, service: Option<&ServiceId>, expected_hash: Option<Sha256>, parsed: &ParsedSpec) -> Result<Option<String>, Refusal> {
    if service.is_none() && expected_hash.is_some() {
        return Err(Refusal::new(ErrorCode::BadArguments, "A new service cannot specify `hash`."));
    }
    let slug = match service {
        Some(id) => {
            if model[Services].saving.get(id).is_some() {
                return Err(Refusal::new(ErrorCode::Busy, format!("Service {id} is already being saved. Try again.")));
            }
            if is_deleting(model, id) {
                return Err(Refusal::new(ErrorCode::Busy, format!("Service {id} is being deleted.")));
            }
            let rec = lookup(model, id)?.ok_or_else(|| not_found(id))?;
            if !matches!(rec.owner, Owner::User) {
                return Err(Refusal::new(ErrorCode::WrongKind, format!("Service {id} belongs to a plugin and is approved with its plugin.")));
            }
            if let Some(hash) = expected_hash
                && rec.approved.hash() != hash
            {
                return Err(Refusal::new(ErrorCode::Stale, format!("Service {id} changed since you opened it.")));
            }
            Some(rec.slug.clone())
        }
        None => {
            if total_count(model) + in_flight_creates(model) >= SERVICES_MAX {
                return Err(Refusal::new(ErrorCode::NoRoom, format!("At most {SERVICES_MAX} services.")));
            }
            None
        }
    };
    check_ports(model, service, &parsed.ports)?;
    Ok(slug)
}

fn known_user_slugs(model: &Model) -> BTreeSet<String> {
    let services = &model[Services].services;
    let readable = services.iter().filter(|&(_, rec)| matches!(rec.owner, Owner::User)).map(|(_, rec)| rec.slug.clone());
    let unread = services.unread().filter_map(|id| id.local.as_str().strip_prefix("u/").map(str::to_owned));
    let saving = model[Services].saving.iter().filter_map(|(id, _)| id.local.as_str().strip_prefix("u/").map(str::to_owned));
    let deleting = model[Services].deleting.iter().filter_map(|(id, _)| id.local.as_str().strip_prefix("u/").map(str::to_owned));
    readable.chain(unread).chain(saving).chain(deleting).collect()
}

fn missing_program_message(command: &CommandLine) -> String {
    match command {
        CommandLine::Cmd(_) => "The login shell was not found.".into(),
        CommandLine::Argv(argv) => {
            // Only the program name (or path basename) is mentioned, never arguments that could hold secrets.
            let prog = argv.first().map(String::as_str).unwrap_or_default();
            format!("{} was not found on PATH.", Line::cleaned(prog).as_str())
        }
    }
}

#[derive(Debug, PartialEq)]
struct ResolveForSave {
    data: Place,
    candidates: Vec<Place>,
    existing_slug: Option<String>,
    base_slug: String,
    taken_slugs: BTreeSet<String>,
    missing_msg: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ResolvedForSave {
    program: Place,
    slug: String,
    expected: Image,
}

impl Work for ResolveForSave {
    type Made = ResolvedForSave;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);

    fn work(self, outside: &mut dyn Outside) -> Result<ResolvedForSave, Refusal> {
        let files = outside.files();
        let Some(program) = spec::resolve_on_disk(files, &self.candidates)? else {
            return Err(Refusal::new(ErrorCode::NotFound, self.missing_msg));
        };
        let (slug, expected) = match self.existing_slug {
            Some(slug) => {
                let expected = spec::capture_spec_image(files, &self.data, &slug)?;
                (slug, expected)
            }
            None => (pick_free_slug(files, &self.data, &self.base_slug, &self.taken_slugs)?, Image::Nothing),
        };
        Ok(ResolvedForSave { program, slug, expected })
    }
}

fn pick_free_slug(files: &mut dyn crate::engine::io::files::Files, data: &Place, base: &str, taken: &BTreeSet<String>) -> Result<String, Refusal> {
    let mut candidate = base.to_owned();
    for suffix in 1_u32..=1000 {
        if suffix > 1 {
            candidate = format!("{base}-{suffix}");
        }
        if !spec::slug_ok(&candidate) || taken.contains(&candidate) {
            continue;
        }
        let Some(dir) = spec::service_dir(data, &candidate) else {
            continue;
        };
        match files.at(&dir, Last::Itself) {
            Ok(found) if found.is.is_none() => return Ok(candidate),
            Ok(_) => continue,
            Err(why) if why.code() == ErrorCode::NotFound => return Ok(candidate),
            Err(why) => return Err(why),
        }
    }
    Err(Refusal::new(ErrorCode::NoRoom, "Could not pick a free folder name for this service."))
}

#[derive(Clone, PartialEq)]
struct AfterResolve {
    toml: Arc<str>,
    service: Option<ServiceId>,
    expected_hash: Option<Sha256>,
}

impl std::fmt::Debug for AfterResolve {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AfterResolve({:?})", self.service)
    }
}

impl Step for AfterResolve {
    type Came = ResolvedForSave;
    type Reply = ServiceReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ResolvedForSave, Refusal>) -> Outcome<ServiceReply> {
        let ResolvedForSave { program, slug, expected } = came?;
        let parsed = spec::parse(&self.toml)?;
        validate_save_target(cx.model, self.service.as_ref(), self.expected_hash, &parsed)?;
        let id = match &self.service {
            Some(id) => id.clone(),
            None => {
                let id = spec::user_id(&slug).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid service slug."))?;
                if cx.model[Services].services.find(&id).is_some() || cx.model[Services].saving.get(&id).is_some() {
                    return Err(Refusal::new(ErrorCode::Stale, "Another service took that name while saving. Try again."));
                }
                id
            }
        };
        let secrets = Secrets::from_pass_env(cx.model, &parsed.pass_env);
        let reservation = Saving { fresh: self.service.is_none(), ports: parsed.ports, name: secrets.line(parsed.name.as_str()) };
        cx.model[Services].saving.insert(id.clone(), reservation);
        advance_state_epoch(cx, &id);
        let work = WriteSpecWork { data: cx.model.engine.data().clone(), slug: slug.clone(), toml: self.toml.clone(), expected };
        cx.wait(on::work(work), AfterWrite { id, slug, toml: self.toml, program, fresh: self.service.is_none(), expected_hash: self.expected_hash })
    }
}

#[derive(PartialEq)]
struct WriteSpecWork {
    data: Place,
    slug: String,
    toml: Arc<str>,
    expected: Image,
}

impl std::fmt::Debug for WriteSpecWork {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "WriteSpecWork({})", self.slug)
    }
}

impl Work for WriteSpecWork {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        spec::write_spec_file(outside.files(), &self.data, &self.slug, self.toml.as_bytes(), &self.expected)
    }
}

#[derive(Clone, PartialEq)]
struct AfterWrite {
    id: ServiceId,
    slug: String,
    toml: Arc<str>,
    program: Place,
    fresh: bool,
    expected_hash: Option<Sha256>,
}

impl std::fmt::Debug for AfterWrite {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "AfterWrite({})", self.id)
    }
}

impl Step for AfterWrite {
    type Came = ();
    type Reply = ServiceReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<ServiceReply> {
        came?;
        let parsed = spec::parse(&self.toml)?;
        // Release our own reservation before re-validating; if any check below fails, the unit undoes and `given_up` releases it.
        cx.model[Services].saving.remove(&self.id);
        cx.model[Services].draining.remove(&self.id);
        let service_arg = (!self.fresh).then_some(&self.id);
        validate_save_target(cx.model, service_arg, self.expected_hash, &parsed)?;
        if self.fresh && cx.model[Services].services.find(&self.id).is_some() {
            return Err(Refusal::new(ErrorCode::Stale, "Another service took that name while saving. Try again."));
        }
        let program = cx.see().host(&self.program);
        let (hash, fresh) = commit_approval(cx, &self.id, Owner::User, self.slug, self.toml, self.program)?;
        let action = if fresh { "created" } else { "saved" };
        ledger::chosen_for_good(cx, LedgerKind::Settings, Line::cleaned(action), Line::cleaned(&format!("service {}", self.id)));
        cx.tell(News::Saved { service: self.id.clone(), hash, fresh });
        Ok(ServiceReply { service: self.id, hash, program, note: None }.into())
    }

    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        // Keep the reservation held while an abandoned worker is still running; `Services::due` releases it once it exits.
        if cx.is_at_work(|step: &AfterWrite| step.id == self.id) {
            let at = cx.now().mono.after(DRAIN_AGAIN);
            cx.model[Services].draining.insert(self.id.clone(), at);
        } else {
            cx.model[Services].saving.remove(&self.id);
            cx.model[Services].draining.remove(&self.id);
        }
        advance_state_epoch(cx, &self.id);
    }
}

// ---- refusals

fn not_found(id: &ServiceId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no service {id}."))
}

fn core_outdated(id: &ServiceId) -> Refusal {
    Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote service {id}, and this one can't read it."))
}

fn port_conflict_refusal(conflict: &PortConflict) -> Refusal {
    Refusal::new(ErrorCode::AlreadyExists, format!("Port {} is already declared by {} ({}). Two services never declare the same port.", conflict.port, conflict.owner_name.as_str(), conflict.owner))
}

fn unread_port_conflict_refusal(port: u16, id: Option<&ServiceId>) -> Refusal {
    let who = match id {
        Some(id) => format!("{UNREAD_SERVICE_LABEL} ({id})"),
        None => UNREAD_SERVICE_LABEL.to_owned(),
    };
    Refusal::new(ErrorCode::AlreadyExists, format!("Port {port} is already declared by {who}. Two services never declare the same port."))
}

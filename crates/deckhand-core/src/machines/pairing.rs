//! Two-sided pairing exchange with a commit on each side, self-pairing refusal, and removal tombstones.
//!
//! Pairing writes down a pending exchange *by both identities* before either side trusts the other.
//! A cancel, a local save failure, or a late login never leaves an unaccounted-for trusted peer and
//! never undoes a later removal.

use std::{collections::BTreeSet, fmt};

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::MachineId,
    text::{Line, Wall},
};
use serde::{Deserialize, Serialize};

use super::record::{MACHINES_MAX, PairedHow, PublicKey, Record, clean_addresses, name_key};
use crate::model::{Model, rows::Kept};

/// Maximum number of concurrent pending pairing exchanges kept in the store.
pub const PENDING_PAIRS_MAX: usize = 32;

/// Unique key for a pending pairing exchange.
///
/// Keyed by `(local_machine, peer_machine)` once both identities are known, or by `(local_machine, pair_nonce)`
/// while the initiator waits for SSH to learn the remote identity.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PairKey {
    pub local: MachineId,
    pub peer: MachineId,
}

impl fmt::Display for PairKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.local, self.peer)
    }
}

/// Unique handle identifying one specific pairing attempt (table key + monotonic attempt token).
///
/// A stale commit or delayed cancel from an earlier attempt carries its old `attempt` token and can
/// never consume or delete a newer pairing attempt for the same `(local, peer)` pair.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct PairHandle {
    pub key: PairKey,
    pub attempt: u64,
}

/// Which side of the pairing exchange this record belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairSide {
    Initiator,
    Responder,
}

/// Where a two-sided pairing exchange stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PairStage {
    /// Waiting for the user to pair this machine over SSH; holds no public key or trust.
    NeedsPairing,
    /// Initiator started pairing over SSH; peer identity not committed yet.
    Started,
    /// Responder wrote down the pending exchange by both identities and returned its commit.
    PeerCommitted,
    /// Initiator committed locally; responder can now finalize trust or reconcile on retry.
    LocalCommitted,
}

/// Durable pending pairing exchange, written down by both identities before either side trusts the other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingPair {
    pub key: PairKey,
    /// Monotonic attempt token uniquely identifying this exchange on this core.
    #[serde(default)]
    pub attempt: u64,
    /// Initiator's attempt token (echoed in `PairOffer` and `PairCommit` to bind replies to this attempt).
    #[serde(default)]
    pub initiator_attempt: u64,
    pub side: PairSide,
    pub stage: PairStage,
    pub name: Line,
    pub how: PairedHow,
    /// Present iff this exchange is bound to the real peer identity (`key.peer`); `None` for an unbound SSH placeholder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub peer_key: Option<PublicKey>,
    #[serde(default)]
    pub addresses: Vec<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub os: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub arch: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Line>,
    #[serde(default)]
    pub managed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_without_login: Option<bool>,
    /// Removal counter of `key.peer` captured when this attempt started; a later removal invalidates this attempt.
    pub removal_rev: u64,
    /// Global removal clock captured when this attempt started (used so placeholder `MachinePair` re-pair works after prior removal, while refusing any removal after start).
    #[serde(default)]
    pub started_removal_clock: u64,
    pub created: Wall,
}

impl PendingPair {
    /// Returns `(peer_machine, peer_key)` when this pending exchange is bound to a real peer identity.
    pub fn bound_peer(&self) -> Option<(MachineId, PublicKey)> {
        self.peer_key.map(|key| (self.key.peer, key))
    }
}

/// First message of the two-sided pairing exchange (from initiator to responder).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairOffer {
    pub initiator_attempt: u64,
    pub initiator_machine: MachineId,
    pub initiator_key: PublicKey,
    pub initiator_name: Line,
    pub initiator_addresses: Vec<Line>,
    pub initiator_os: Line,
    pub initiator_arch: Line,
    pub initiator_version: Option<Line>,
    pub initiator_managed: bool,
    pub initiator_runs_without_login: Option<bool>,
}

/// Responder's signed-in-SSH reply after recording the pending exchange by both identities.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PairCommit {
    pub initiator_attempt: u64,
    pub responder_attempt: u64,
    pub responder_machine: MachineId,
    pub responder_key: PublicKey,
    pub responder_name: Line,
    pub responder_addresses: Vec<Line>,
    pub responder_os: Line,
    pub responder_arch: Line,
    pub responder_version: Option<Line>,
    pub responder_managed: bool,
    pub responder_runs_without_login: Option<bool>,
    /// Removal revision captured by the responder when recording the pending exchange.
    pub responder_removal_rev: u64,
}

/// Refuses pairing with oneself by machine identity or public key BEFORE anything is installed or allowed.
pub fn check_not_self(local_machine: MachineId, local_key: Option<PublicKey>, peer_machine: MachineId, peer_key: PublicKey) -> Result<(), Refusal> {
    if peer_machine == local_machine || local_key.is_some_and(|mine| mine == peer_key) {
        return Err(Refusal::new(ErrorCode::BadArguments, "This machine can't pair with itself."));
    }
    Ok(())
}

/// Current removal revision for `machine` (0 if never removed).
pub fn removal_rev(removed: &Kept<MachineId, u64>, machine: MachineId) -> u64 {
    removed.get(&machine).copied().unwrap_or(0)
}

/// Bumps the durable removal revision so any in-flight pairing, commit, or late login can never undo this removal.
pub fn bump_removal(removed: &mut Kept<MachineId, u64>, machine: MachineId) -> u64 {
    let next = removal_rev(removed, machine).saturating_add(1);
    removed.insert(machine, next);
    next
}

/// Ensures `attempt_rev` still matches the durable removal revision for `machine`.
/// A cancel or late login / late commit from before a later removal is always refused,
/// and an unread removal tombstone refuses conservatively (allows less, never more).
pub fn check_not_removed_since(removed: &Kept<MachineId, u64>, machine: MachineId, attempt_rev: u64) -> Result<(), Refusal> {
    match removed.find(&machine) {
        Some(Err(_)) => Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand recorded a removal for this machine that this version can't read.")),
        Some(Ok(&rev)) if rev != attempt_rev => Err(Refusal::new(ErrorCode::Gone, "This machine was removed while pairing or logging in was under way.")),
        None if attempt_rev != 0 => Err(Refusal::new(ErrorCode::Gone, "This machine was removed while pairing or logging in was under way.")),
        _ => Ok(()),
    }
}

/// Checks whether a display name is already taken (case-insensitively) by any other paired or pending machine.
pub fn name_taken(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, name: &str, except: Option<MachineId>) -> bool {
    let wanted = name_key(name);
    let in_records = records.iter().any(|(id, rec)| Some(*id) != except && name_key(rec.name.as_str()) == wanted);
    let in_pending = pending.iter().any(|(key, pen)| Some(key.peer) != except && name_key(pen.name.as_str()) == wanted);
    in_records || in_pending
}

/// Checks whether an SSH target is already paired or currently pairing.
pub fn target_taken(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, target: &str) -> Option<Line> {
    for (_, rec) in records.iter() {
        if rec.how.target().is_some_and(|t| t.as_str() == target) {
            return Some(rec.name.clone());
        }
    }
    for (_, pen) in pending.iter() {
        if pen.how.target().is_some_and(|t| t.as_str() == target) {
            return Some(pen.name.clone());
        }
    }
    None
}

/// Validates combined capacity (`paired + awaiting`) before admitting or committing a new paired machine record.
pub fn check_capacity(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, machine: MachineId) -> Result<(), Refusal> {
    let awaiting = pending.iter().filter(|(_, p)| p.stage == PairStage::NeedsPairing).count();
    if records.get(&machine).is_none() && records.len() + awaiting >= MACHINES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("There are {MACHINES_MAX} machines already, and no more.")));
    }
    Ok(())
}

/// Validates capacity before adding or starting an active pending pairing exchange.
pub fn check_pending_capacity(pending: &Kept<PairKey, PendingPair>, key: &PairKey) -> Result<(), Refusal> {
    let already_active = pending.get(key).is_some_and(|p| p.stage != PairStage::NeedsPairing);
    let active = pending.iter().filter(|(_, p)| p.stage != PairStage::NeedsPairing).count();
    if !already_active && active >= PENDING_PAIRS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many machine pairings are under way already."));
    }
    Ok(())
}

/// Single exclusivity reservation check over BOTH established records AND identity-bound pending exchanges.
///
/// Enforces:
/// - No other established record or bound pending exchange already owns `public_key`.
/// - No existing record for `machine` carries a different key (must remove first to re-pair).
/// - No other identity-bound pending exchange (other than `except_key`) is already in progress for `machine`.
pub fn check_peer_reservation(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, machine: MachineId, public_key: PublicKey, except_key: Option<&PairKey>) -> Result<(), Refusal> {
    if records.iter().any(|(id, rec)| *id != machine && rec.public_key == public_key) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "A machine with this key is already paired under another identity."));
    }
    if let Some(existing) = records.get(&machine)
        && existing.public_key != public_key
    {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "This machine is already paired with a different key. Remove it first to re-pair."));
    }
    for (key, pair) in pending.iter() {
        if except_key == Some(key) {
            continue;
        }
        let Some((bound_machine, bound_key)) = pair.bound_peer() else {
            continue;
        };
        if bound_machine != machine && bound_key == public_key {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "A machine with this key is already pairing under another identity."));
        }
        if bound_machine == machine {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "A pairing exchange for this machine is already in progress."));
        }
    }
    Ok(())
}

/// Disambiguates `base` safely (`base (2)`, `base (3)`, …) within `NAME_BYTES_MAX`, never falling back to a raw SSH target or username.
pub fn disambiguate_name(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, base: &str, except: Option<MachineId>) -> Line {
    let cleaned = super::record::clean_name(base);
    let root = if cleaned.is_empty() { "machine".to_owned() } else { cleaned };
    if !name_taken(records, pending, &root, except) {
        return Line::new(root).expect("cleaned name");
    }
    for n in 2usize.. {
        let suffix = format!(" ({n})");
        let room = super::record::NAME_BYTES_MAX.saturating_sub(suffix.len());
        let trimmed = super::record::cut_utf8(&root, room).trim_end();
        let candidate = format!("{trimmed}{suffix}");
        if !name_taken(records, pending, &candidate, except) {
            return Line::new(candidate).expect("disambiguated name");
        }
    }
    unreachable!("finite number of paired and pending machines")
}

/// Picks a guaranteed-unique display name for a responder receiving a pairing offer.
pub fn pick_responder_name(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, preferred: &Line, peer: MachineId) -> Line {
    let cleaned = super::record::clean_name(preferred.as_str());
    let peer_str = peer.to_string();
    let base = if cleaned.is_empty() { peer_str.clone() } else { cleaned };
    if !name_taken(records, pending, &base, Some(peer)) {
        return Line::new(base).expect("cleaned name");
    }
    // Disambiguate with a short suffix of the peer's identity, always staying within NAME_BYTES_MAX.
    let suffix = format!("-{}", &peer_str[..6]);
    let room = super::record::NAME_BYTES_MAX.saturating_sub(suffix.len());
    let trimmed = super::record::cut_utf8(&base, room).trim_end();
    let candidate = format!("{trimmed}{suffix}");
    if !name_taken(records, pending, &candidate, Some(peer)) {
        return Line::new(candidate).expect("disambiguated name");
    }
    if !name_taken(records, pending, &peer_str, Some(peer)) {
        return Line::new(peer_str).expect("machine id fits in Line");
    }
    disambiguate_name(records, pending, &peer_str, Some(peer))
}

/// Normalizes addresses and validates an incoming `PendingPair` invariant.
pub fn clean_pair_addresses(addresses: &[Line]) -> Vec<Line> {
    clean_addresses(addresses)
}

/// Checks all pairing invariants on the model.
pub fn check(model: &Model, pending: &Kept<PairKey, PendingPair>, records: &Kept<MachineId, Record>) {
    let self_id = model.engine.machine();
    let active_count = pending.iter().filter(|(_, p)| p.stage != PairStage::NeedsPairing).count();
    let awaiting_count = pending.len() - active_count;
    assert!(active_count <= PENDING_PAIRS_MAX, "too many pending pairings");
    assert!(records.len() + awaiting_count <= MACHINES_MAX, "too many paired and awaiting-pairing machines");
    let mut seen_pending_keys = BTreeSet::new();
    let mut seen_awaiting_names: BTreeSet<String> = records.iter().map(|(_, r)| name_key(r.name.as_str())).collect();
    let mut seen_awaiting_targets: BTreeSet<&str> = records.iter().filter_map(|(_, r)| r.how.target().map(Line::as_str)).collect();
    for (key, pair) in pending.iter() {
        assert_eq!(&pair.key, key, "pending pair key mismatch");
        assert_eq!(pair.key.local, self_id, "pending pair local identity must match this core");
        assert_ne!(pair.key.peer, self_id, "self-pairing must never be recorded");
        assert!(!pair.name.as_str().trim().is_empty(), "pending pair must have a name");
        assert!(pair.name.as_str().len() <= super::record::NAME_BYTES_MAX, "pending pair name too long");
        if pair.stage == PairStage::NeedsPairing {
            assert_eq!(pair.side, PairSide::Initiator, "awaiting-pairing entry must be initiator");
            assert!(pair.peer_key.is_none(), "awaiting-pairing entry must never hold a public key");
            assert!(pair.addresses.is_empty(), "awaiting-pairing entry must not hold direct addresses");
            let target = pair.how.target().expect("awaiting-pairing entry must have an SSH target");
            assert!(records.get(&key.peer).is_none(), "awaiting-pairing entry must not also be paired");
            assert!(seen_awaiting_names.insert(name_key(pair.name.as_str())), "duplicate awaiting-pairing machine name: {}", pair.name);
            assert!(seen_awaiting_targets.insert(target.as_str()), "duplicate awaiting-pairing SSH target: {target}");
            if let Some(os) = &pair.os {
                assert!(super::record::is_known_os(os.as_str()), "unvalidated os on awaiting-pairing entry: {os}");
            }
            if let Some(arch) = &pair.arch {
                assert!(super::record::is_known_arch(arch.as_str()), "unvalidated arch on awaiting-pairing entry: {arch}");
            }
        }
        if let Some((bound_peer, peer_key)) = pair.bound_peer() {
            assert!(seen_pending_keys.insert(peer_key), "duplicate public key across identity-bound pending pairings");
            for (rec_id, rec) in records.iter() {
                if *rec_id == bound_peer {
                    assert_eq!(rec.public_key, peer_key, "pending pair key conflicts with stored record");
                } else {
                    assert_ne!(rec.public_key, peer_key, "pending pair reuses another paired machine's public key");
                }
            }
        }
    }
}

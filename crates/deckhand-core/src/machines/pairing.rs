//! Two-sided pairing exchange with a commit on each side, self-pairing refusal, and removal tombstones.
//!
//! Pairing writes down a pending exchange *by both identities* before either side trusts the other.
//! A cancel, a local save failure, or a late login never leaves an unaccounted-for trusted peer and
//! never undoes a later removal.

use std::fmt;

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
    pub side: PairSide,
    pub stage: PairStage,
    pub name: Line,
    pub how: PairedHow,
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
    pub created: Wall,
}

/// First message of the two-sided pairing exchange (from initiator to responder).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairOffer {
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairCommit {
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
/// A cancel or late login / late commit from before a later removal is always refused.
pub fn check_not_removed_since(removed: &Kept<MachineId, u64>, machine: MachineId, attempt_rev: u64) -> Result<(), Refusal> {
    if removal_rev(removed, machine) != attempt_rev {
        return Err(Refusal::new(ErrorCode::Gone, "This machine was removed while pairing or logging in was under way."));
    }
    Ok(())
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

/// Validates capacity before adding a new paired machine record.
pub fn check_capacity(records: &Kept<MachineId, Record>, machine: MachineId) -> Result<(), Refusal> {
    if records.get(&machine).is_none() && records.len() >= MACHINES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("There are {MACHINES_MAX} paired machines already, and no more.")));
    }
    Ok(())
}

/// Validates capacity before adding a pending pairing exchange.
pub fn check_pending_capacity(pending: &Kept<PairKey, PendingPair>, key: &PairKey) -> Result<(), Refusal> {
    if pending.get(key).is_none() && pending.len() >= PENDING_PAIRS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many machine pairings are under way already."));
    }
    Ok(())
}

/// Ensures no *other* paired machine already owns `public_key` (one record per paired identity/key).
pub fn check_unique_key(records: &Kept<MachineId, Record>, machine: MachineId, public_key: PublicKey) -> Result<(), Refusal> {
    if records.iter().any(|(id, rec)| *id != machine && rec.public_key == public_key) {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "A machine with this key is already paired under another identity."));
    }
    Ok(())
}

/// Picks a unique display name for a responder receiving a pairing offer.
pub fn pick_responder_name(records: &Kept<MachineId, Record>, pending: &Kept<PairKey, PendingPair>, preferred: &Line, peer: MachineId) -> Line {
    let cleaned = super::record::clean_name(preferred.as_str());
    let base = if cleaned.is_empty() { peer.to_string() } else { cleaned };
    if !name_taken(records, pending, &base, Some(peer)) {
        return Line::new(base).expect("cleaned name");
    }
    // Disambiguate with a short suffix of the peer's identity, always staying within NAME_BYTES_MAX.
    let suffix = format!("-{}", &peer.to_string()[..6]);
    let room = super::record::NAME_BYTES_MAX.saturating_sub(suffix.len());
    let trimmed = super::record::cut_utf8(&base, room);
    let candidate = format!("{trimmed}{suffix}");
    if !name_taken(records, pending, &candidate, Some(peer)) {
        return Line::new(candidate).expect("disambiguated name");
    }
    Line::new(peer.to_string()).expect("machine id fits in Line")
}

/// Normalizes addresses and validates an incoming `PendingPair` invariant.
pub fn clean_pair_addresses(addresses: &[Line]) -> Vec<Line> {
    clean_addresses(addresses)
}

/// Checks all pairing invariants on the model.
pub fn check(model: &Model, pending: &Kept<PairKey, PendingPair>, records: &Kept<MachineId, Record>) {
    let self_id = model.engine.machine();
    assert!(pending.len() <= PENDING_PAIRS_MAX, "too many pending pairings");
    for (key, pair) in pending.iter() {
        assert_eq!(&pair.key, key, "pending pair key mismatch");
        assert_eq!(pair.key.local, self_id, "pending pair local identity must match this core");
        assert_ne!(pair.key.peer, self_id, "self-pairing must never be recorded");
        assert!(!pair.name.as_str().trim().is_empty(), "pending pair must have a name");
        assert!(pair.name.as_str().len() <= super::record::NAME_BYTES_MAX, "pending pair name too long");
        // An uncommitted pending pair must never simultaneously have a conflicting key in records.
        if let Some(peer_key) = pair.peer_key
            && let Some(rec) = records.get(&pair.key.peer)
        {
            assert_eq!(rec.public_key, peer_key, "pending pair key conflicts with stored record");
        }
    }
}

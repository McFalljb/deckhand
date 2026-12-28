//! Converts v1's `machines.json` into native v2 awaiting-pairing entries (`PairStage::NeedsPairing`)
//! inside a pathless in-memory `DraftStore`.
//!
//! Hard invariants:
//! - Never invents a fake public key or paired `Record`: every imported machine refuses outbound
//!   connect, inbound auth, and sync until genuinely paired over SSH (**Pair again**).
//! - Strips query strings (`?...`), fragments (`#...`), and embedded secrets from every report/log string.
//! - Names unreadable `machines.json` (and lost fields) without ever claiming it was empty.

use std::io;
use std::sync::{Arc, Mutex};

use deckhand_core::engine::Cx;
use deckhand_core::machines::{self, AwaitingPairing, AwaitingPairingRow};
use deckhand_core::model::Model;
use deckhand_protocol::{error::Refusal, id::MachineId, text::Line};

use super::notes;
use super::settings::{ownership_digest, verify_staged_endpoints};
use super::workspace::push_unique;
use crate::import_v1::read::{Lost, Not, V1};
use crate::import_v1::switch::VerifiedStage;
use crate::io::store::DraftStore;

pub const FILE: &str = "machines.json";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedMachine {
    pub v1_no: i64,
    pub machine: MachineId,
    pub name: Line,
    pub target: String,
    pub os: Option<Line>,
    pub arch: Option<Line>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedMachine {
    pub v1_no: i64,
    pub name: String,
    pub target: String,
    pub why: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MachinesImportReport {
    pub missing: bool,
    pub unreadable_store: bool,
    pub imported: Vec<ImportedMachine>,
    pub skipped: Vec<SkippedMachine>,
    /// Files the user-facing report must name (`machines.json` when unreadable or partially lost).
    pub names: Vec<String>,
    pub unreadable: Vec<Lost>,
    pub unknown_keys: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachinesSnapshot {
    pub awaiting: Vec<AwaitingPairingRow>,
    pub paired_count: usize,
    pub authorized_peers_count: usize,
}

/// Strips URL query/fragment substrings (`?...`, `#...`) and redacts secret-like patterns
/// before any value enters a report, log, or user-facing message.
pub(crate) fn sanitize_for_report(raw: &str) -> String {
    let without_query = raw.split(['?', '#']).next().unwrap_or_default();
    deckhand_files::secrets::hidden(without_query).into_owned()
}

fn map_v1_os(raw: &str, warnings: &mut Vec<String>) -> Option<Line> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "darwin" | "macos" => Line::new("macos").ok(),
        "linux" => Line::new("linux").ok(),
        _ => {
            warnings.push(format!("ignored unrecognized machine os: {}", sanitize_for_report(trimmed)));
            None
        }
    }
}

fn map_v1_arch(raw: &str, warnings: &mut Vec<String>) -> Option<Line> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "arm64" | "aarch64" => Line::new("arm64").ok(),
        "x86_64" | "amd64" => Line::new("x86_64").ok(),
        _ => {
            warnings.push(format!("ignored unrecognized machine arch: {}", sanitize_for_report(trimmed)));
            None
        }
    }
}

/// Stages `machines.json` entries into `cx` as native v2 awaiting-pairing entries (`PairStage::NeedsPairing`).
pub fn stage_in_unit(cx: &mut Cx<'_>, v1: &V1, report: &mut MachinesImportReport) -> Result<(), Refusal> {
    let here = match &v1.stores.machines {
        Err(Not::Missing) => {
            report.missing = true;
            return Ok(());
        }
        Err(Not::Readable(why)) => {
            report.unreadable_store = true;
            report.unreadable.push(Lost { what: FILE.into(), why: sanitize_for_report(why) });
            push_unique(&mut report.names, FILE.into());
            return Ok(());
        }
        Err(Not::Unchanged) => {
            report.unreadable_store = true;
            report.unreadable.push(Lost { what: FILE.into(), why: "it changed while it was read".into() });
            push_unique(&mut report.names, FILE.into());
            return Ok(());
        }
        Ok(here) => here,
    };

    if !here.lost.is_empty() {
        push_unique(&mut report.names, FILE.into());
        for lost in &here.lost {
            report.unreadable.push(Lost { what: format!("{FILE}: {}", sanitize_for_report(&lost.what)), why: sanitize_for_report(&lost.why) });
        }
    }
    for key in &here.left {
        report.unknown_keys.push(format!("{FILE}: {}", sanitize_for_report(key)));
    }

    for entry in &here.it.machines {
        let safe_name = sanitize_for_report(&entry.name);
        let safe_target = sanitize_for_report(&entry.target);
        if entry.target.contains(['?', '#']) {
            report.skipped.push(SkippedMachine {
                v1_no: entry.no,
                name: safe_name,
                target: safe_target,
                why: "machine target contained query or fragment data and was refused".into(),
            });
            continue;
        }
        let os = map_v1_os(&entry.os, &mut report.warnings);
        let arch = map_v1_arch(&entry.arch, &mut report.warnings);
        match machines::add_awaiting_pairing(cx, AwaitingPairing { name: entry.name.clone(), target: entry.target.clone(), os, arch }) {
            Ok(row) => {
                report.imported.push(ImportedMachine {
                    v1_no: entry.no,
                    machine: row.machine,
                    name: row.name,
                    target: sanitize_for_report(row.target.as_str()),
                    os: row.os,
                    arch: row.arch,
                });
            }
            Err(why) => {
                report.skipped.push(SkippedMachine { v1_no: entry.no, name: safe_name, target: safe_target, why: sanitize_for_report(why.message()) });
            }
        }
    }

    Ok(())
}

/// Captures a deterministic snapshot of machines state for reload verification.
pub fn capture_snapshot(model: &Model) -> MachinesSnapshot {
    let awaiting = machines::awaiting_pairings(model);
    let authorized_peers_count = machines::allowed_peers(model).len();
    let paired_count = machines::paired_count(model);
    MachinesSnapshot { awaiting, paired_count, authorized_peers_count }
}

/// Verifies that the reloaded staging store matches the committed snapshot and has zero paired/trusted keys.
pub fn verify_snapshot(expected: &MachinesSnapshot, actual: &MachinesSnapshot, report: &MachinesImportReport) -> io::Result<()> {
    if expected != actual {
        return Err(io::Error::other("reopened staging store diverged from committed machines state"));
    }
    if actual.paired_count != 0 || actual.authorized_peers_count != 0 {
        return Err(io::Error::other("imported machines must never carry paired keys or trusted peers"));
    }
    if actual.awaiting.len() != report.imported.len() {
        return Err(io::Error::other(format!("awaiting-pairing machine count mismatch: stored {}, report {}", actual.awaiting.len(), report.imported.len())));
    }
    for item in &report.imported {
        let Some(row) = actual.awaiting.iter().find(|r| r.machine == item.machine) else {
            return Err(io::Error::other(format!("missing awaiting-pairing machine {}", item.name)));
        };
        if row.name != item.name || row.target.as_str() != item.target || row.os != item.os || row.arch != item.arch {
            return Err(io::Error::other(format!("awaiting-pairing machine {} drifted after reload", item.name)));
        }
    }
    Ok(())
}

/// Stages `machines.json` into `<stage>/core.db` via the pathless in-memory `DraftStore` pipeline
/// (compose in memory -> seal into exclusive nonce file -> reload & verify snapshot -> strict `NOREPLACE` install).
pub fn import_machines(stage: &VerifiedStage<'_>) -> io::Result<MachinesImportReport> {
    stage.revalidate_pristine(None)?;
    stage.verify_private()?;

    let places = stage.places();
    let v1 = stage.source();
    let budget = stage.draft_budget();
    let max_image_bytes = budget / 2;
    if max_image_bytes < 4096 {
        return Err(io::Error::other("import budget too small for staged store and verification copy"));
    }

    let draft = Arc::new(Mutex::new(DraftStore::empty(max_image_bytes)));
    let mut core = notes::open_offline_draft(places, Arc::clone(&draft))?;
    let mut report = MachinesImportReport::default();

    let unit = core
        .try_unit(|cx| {
            cx.lasts();
            stage_in_unit(cx, v1, &mut report)
        })
        .map_err(|_| io::Error::other("offline core broke during machines import"))?;
    unit.map_err(|why| io::Error::other(format!("machines import unit refused: {why}")))?;

    core.check();
    let expected = capture_snapshot(core.model());
    drop(core);

    let mut draft = Arc::try_unwrap(draft).map_err(|_| io::Error::other("draft store still referenced"))?.into_inner().map_err(|_| io::Error::other("draft store lock poisoned"))?;
    let temp = stage.open_temp_db()?;
    let (image, expected_file) = draft.seal_into(temp.meta(), max_image_bytes).map_err(io::Error::other)?;
    if image.len().saturating_mul(2) > budget {
        return Err(io::Error::other("serialized store and verification copy exceed admitted import budget"));
    }
    drop(draft);

    let reload_budget = budget.saturating_sub(image.len());
    let reload_store = Arc::new(Mutex::new(DraftStore::from_image(&image, &expected_file, reload_budget).map_err(io::Error::other)?));
    let reopened = notes::open_offline_draft(places, Arc::clone(&reload_store))?;
    if reload_store.lock().map_err(|_| io::Error::other("reload store lock poisoned"))?.may_lack() {
        return Err(io::Error::other("serialized staging store failed file-identity verification"));
    }
    reopened.check();
    let actual = capture_snapshot(reopened.model());
    verify_snapshot(&expected, &actual, &report)?;
    verify_staged_endpoints(places, v1, &[])?;
    let final_ownership = ownership_digest(places, v1, &[])?;
    drop(reopened);
    drop(reload_store);

    temp.install(&image, vec![], final_ownership)?;
    Ok(report)
}

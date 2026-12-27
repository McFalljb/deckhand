//! Proposals the user turned down with *remember*: kept so the same one isn't proposed again,
//! until the user lifts that with `proposal.restore`.

use std::{cell::Cell, cmp::Reverse};

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    command::{
        desk::Done,
        library::{ProposalRejected, ProposalRestore, RejectedReply, RejectedRow},
    },
    error::{ErrorCode, Refusal},
    id::RejectionId,
    text::{Line, Sha256, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Ledger, propose::Proposal};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::{REJECTIONS_BYTES_MAX, REJECTIONS_MAX},
    model::{Model, place::Words},
    views::See,
};

/// Cached serialized JSON byte length of a stored row (recomputed lazily after load or edit).
#[derive(Debug, Clone, Default)]
pub(super) struct CachedBytes(Cell<usize>);
impl PartialEq for CachedBytes {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl CachedBytes {
    pub fn get_or(&self, compute: impl FnOnce() -> usize) -> usize {
        let cached = self.0.get();
        if cached != 0 {
            return cached;
        }
        let exact = compute();
        self.0.set(exact);
        exact
    }
    pub fn clear(&self) {
        self.0.set(0);
    }
}

/// A remembered dismissal of a proposal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Rejection {
    pub signature: Sha256,
    pub kind: Line,
    pub scope_key: String,
    pub target: Words,
    pub summary: Words,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<Words>,
    pub at: Wall,
    #[serde(skip)]
    bytes: CachedBytes,
}
impl Rejection {
    pub(super) fn byte_len(&self) -> usize {
        self.bytes.get_or(|| json_bytes(self))
    }
}

/// Exact serialized JSON byte length, without allocating a buffer.
pub(super) fn json_bytes(value: &impl Serialize) -> usize {
    struct Count(usize);
    impl std::io::Write for Count {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0 += buf.len();
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count(0);
    serde_json::to_writer(&mut count, value).expect("stored rows serialize");
    count.0
}

pub(super) fn total_bytes(model: &Model) -> usize {
    model[Ledger].rejections.iter().map(|(_, row)| row.byte_len()).sum()
}

/// Refuses if the user turned this down, or if unreadable dismissals from a newer core prevent checking safely.
pub(super) fn check_allowed(cx: &Cx<'_>, signature: &Sha256, kind: &Line, scope_key: &str) -> Result<(), Refusal> {
    let ledger = &cx.model[Ledger];
    if ledger.rejections.iter().any(|(_, row)| row.signature == *signature && row.kind == *kind && matches_scope_key(cx, &row.scope_key, scope_key)) {
        return Err(Refusal::new(ErrorCode::Declined, "The user turned this down."));
    }
    if ledger.rejections.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote some remembered dismissals that this one can't read, so new proposals can't be admitted here."));
    }
    Ok(())
}

fn matches_scope_key(cx: &Cx<'_>, stored: &str, current: &str) -> bool {
    stored == "all" || stored == current || super::propose::legacy_scope_key_matches(cx, stored, current)
}

/// Records a dismissal in the same unit as removing the proposal card, evicting the oldest entries if over bounds.
pub(super) fn record(cx: &mut Cx<'_>, proposal: &Proposal, reason: Option<&Line>) -> RejectionId {
    let target = proposal.target.clone().unwrap_or_else(|| proposal.summary.clone());
    let reason = reason.map(|line| Words::new(Line::cleaned(&hidden(line.as_str())).as_str()));
    let at = cx.now().wall;
    // Deduplicate on `(signature, kind, scope_key)` (including legacy home-relative keys).
    let existing = cx.model[Ledger]
        .rejections
        .iter()
        .find(|(_, row)| {
            row.signature == proposal.signature
                && row.kind == proposal.kind
                && (row.scope_key == proposal.scope_key || super::propose::legacy_scope_key_matches(cx, &row.scope_key, &proposal.scope_key))
        })
        .map(|(id, _)| id.clone());
    if let Some(existing) = existing {
        let row = cx.model[Ledger].rejections.change(&existing).expect("just found");
        row.scope_key = proposal.scope_key.clone();
        row.target = target;
        row.summary = proposal.summary.clone();
        row.reason = reason;
        row.at = at;
        row.bytes.clear();
        trim(cx, &existing);
        return existing;
    }
    let id = loop {
        let candidate = RejectionId::named(&cx.nonce()).expect("a short name");
        if cx.model[Ledger].rejections.find(&candidate).is_none() {
            break candidate;
        }
    };
    let row = Rejection {
        signature: proposal.signature,
        kind: proposal.kind.clone(),
        scope_key: proposal.scope_key.clone(),
        target,
        summary: proposal.summary.clone(),
        reason,
        at,
        bytes: CachedBytes::default(),
    };
    cx.model[Ledger].rejections.insert(id.clone(), row);
    trim(cx, &id);
    id
}

/// Evicts the oldest rejections (never the one just recorded) until both count and byte bounds hold.
fn trim(cx: &mut Cx<'_>, keep: &RejectionId) {
    let count = cx.model[Ledger].rejections.len();
    let mut bytes = total_bytes(cx.model);
    if count <= REJECTIONS_MAX && bytes <= REJECTIONS_BYTES_MAX {
        return;
    }
    let mut entries: Vec<(RejectionId, Wall, usize)> = cx.model[Ledger].rejections.iter().map(|(id, row)| (id.clone(), row.at, row.byte_len())).collect();
    let mut count = entries.len();
    entries.sort_by(|(id_a, at_a, _), (id_b, at_b, _)| at_a.cmp(at_b).then_with(|| id_a.cmp(id_b)));
    for (id, _, size) in entries {
        if count <= REJECTIONS_MAX && bytes <= REJECTIONS_BYTES_MAX {
            break;
        }
        if &id == keep {
            continue;
        }
        cx.model[Ledger].rejections.remove(&id);
        count -= 1;
        bytes = bytes.saturating_sub(size);
    }
}

fn listed(see: &See<'_>, rejection: &RejectionId, row: &Rejection) -> RejectedRow {
    RejectedRow { rejection: rejection.clone(), target: see.line(&row.target), summary: see.line(&row.summary), at: row.at, reason: row.reason.as_ref().map(|words| see.line(words)) }
}

impl Handle<Ledger> for ProposalRejected {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<RejectedReply> {
        let see = cx.see();
        let mut rows: Vec<_> = cx.model[Ledger].rejections.iter().collect();
        rows.sort_by(|(id_a, a), (id_b, b)| Reverse(a.at).cmp(&Reverse(b.at)).then_with(|| id_a.cmp(id_b)));
        let rejected = rows.into_iter().map(|(id, row)| listed(&see, id, row)).collect();
        Ok(RejectedReply { rejected }.into())
    }
}

impl Handle<Ledger> for ProposalRestore {
    /// Lifts the remembered dismissal and does nothing else.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        match cx.model[Ledger].rejections.find(&self.rejection) {
            None => return Err(Refusal::new(ErrorCode::NotFound, format!("There is no rejection {}.", self.rejection))),
            Some(Err(_)) => return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote this rejection, so this one can't change it.")),
            Some(Ok(_)) => {}
        }
        cx.model[Ledger].rejections.remove(&self.rejection);
        cx.lasts();
        Ok(Done {}.into())
    }
}

/// What always holds for remembered rejections.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    assert!(ledger.rejections.len() <= REJECTIONS_MAX, "more rejections than are kept");
    assert!(total_bytes(model) <= REJECTIONS_BYTES_MAX, "rejections exceed byte limit");
}

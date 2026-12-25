//! What somebody is told of the changes.

use deckhand_protocol::{
    command::library::{LedgerList, LedgerReply, LedgerRow, LedgerState},
    error::Refusal,
    id::ChangeId,
    text::Line,
};

use super::{Piece, Row, Stands, change::is_at_work, undo};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::CHANGES_LISTED_MAX,
    model::place::{Place, Words},
    views::See,
};

/// So many without a wish, as in v1.
const LISTED: usize = 50;

impl Handle for LedgerList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LedgerReply> {
        let changes = &cx.model.ledger.changes;
        let most = self.limit.map_or(LISTED, |limit| limit.get() as usize).min(CHANGES_LISTED_MAX);
        let is_wanted = |(id, row): &(&ChangeId, &Row)| self.after.is_none_or(|after| **id < after) && self.kind.is_none_or(|kind| kind == row.kind);
        let (see, in_effect) = (cx.see(), undo::in_effect(cx.model));
        let line = |(id, row): (&ChangeId, &Row)| {
            let why_not: Option<Refusal> = undo::why_not(cx.model, *id, &in_effect);
            let is_over = !row.is_under_way() || !is_at_work(cx.model, *id);
            listed(&see, *id, row, why_not.is_none() && (row.outside.is_empty() || !undo::others(row).is_empty()) && is_over)
        };
        let listed = changes.iter().rev().filter(is_wanted).take(most).map(line).collect();
        let unreadable = changes.has_unread().then(|| Line::cleaned("A newer Deckhand wrote some changes that this one can't read. They are kept, and can't be undone here."));
        Ok(LedgerReply { changes: listed, after: None, unreadable, recovered: None }.into())
    }
}
fn listed(see: &See<'_>, change: ChangeId, row: &Row, undoable: bool) -> LedgerRow {
    let state = match &row.stands {
        Stands::UnderWay { .. } => LedgerState::Pending,
        Stands::Done if row.outside.is_empty() => LedgerState::Active,
        Stands::Done => LedgerState::ChangedOutside,
        Stands::Undone { .. } => LedgerState::Reverted,
    };
    let (before, hash) = row.parts[0].hashes();
    let line = |words: &Option<Words>| words.as_ref().map(|words| see.line(words));
    LedgerRow {
        change,
        kind: row.kind,
        action: row.action.clone(),
        state,
        path: subject(row, |at| see.named(at)),
        by: row.by.clone(),
        at: row.at,
        undoable,
        hash: Some(hash),
        // (it says what somebody had there, and nobody elsewhere needs it)
        before: before.and_then(|before| see.here(before)),
        why: line(&row.why),
        summary: line(&open(row)).or_else(|| line(&row.summary)),
        group: None,
        undone_with: None,
    }
}
/// Of one that broke off and isn't back: what is left, and what can be done.
fn open(row: &Row) -> Option<Words> {
    let Stands::UnderWay { left } = &row.stands else { return None };
    let first = left.first()?;
    let more = if left.len() > 1 { format!(" So are {} more.", left.len() - 1) } else { String::new() };
    let then =
        if left.iter().all(|it| it.theirs) { "Undo it once it is as this change left it, or record what is there as right." } else { "Deckhand tries again by itself, and undoing it tries at once." };
    Some(Words::new(&format!("It broke off, and one part isn't back: {}{more} {then}", first.why.told())))
}
/// What was changed, in a few words.
fn subject(row: &Row, named: impl Fn(&Place) -> String) -> Line {
    let one = match &row.parts[0] {
        Piece::Whole { at, .. } | Piece::Line { at, .. } | Piece::Moved { to: at, .. } => named(at),
        Piece::Choice { what, .. } => what.as_str().into(),
    };
    let more = row.parts.len() - 1;
    Line::cleaned(&if more == 0 { one } else { format!("{one} and {more} more") })
}

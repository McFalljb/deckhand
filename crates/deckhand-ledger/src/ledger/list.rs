//! What somebody is told of the changes.

use std::cmp::Reverse;

use deckhand_protocol::{
    caller::Caller,
    command::{
        CommandArgs,
        library::{LedgerList, LedgerReply, LedgerRow, LedgerState},
    },
    error::Refusal,
    id::ChangeId,
    text::Line,
};

use super::{Ledger, Piece, ProposedBy, Row, Stands, change::is_at_work, hears_of, undo};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::place::{Place, Words},
    views::{
        See,
        pages::{self, Page},
    },
};

/// So many without a wish, as in v1.
const LISTED: usize = 50;

impl pages::Row<Ledger> for LedgerRow {
    /// `path` still says how many there are.
    fn shorten(&mut self) -> bool {
        self.paths.take().is_some()
    }
}
impl Handle<Ledger> for LedgerList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LedgerReply> {
        let changes = &cx.model[Ledger].changes;
        let is_wanted = |(_, row): &(&ChangeId, &Row)| self.kind.is_none_or(|kind| kind == row.kind) && hears_of(cx.model, cx.caller, row);
        let see = cx.see();
        let line = |(id, row): (&ChangeId, &Row)| {
            let why_not: Option<Refusal> = undo::why_not(cx.model, *id);
            let is_over = !row.is_under_way() || !is_at_work(cx.model, *id);
            (Reverse(*id), listed(&see, *id, row, why_not.is_none() && is_over))
        };
        let unreadable = changes.has_unread().then(|| Line::cleaned("A newer Deckhand wrote some changes that this one can't read. They are kept, and can't be undone here."));
        let mut reply = LedgerReply { changes: vec![], after: None, unreadable, recovered: None };
        let limit = self.limit.map_or(LISTED, |limit| limit.get() as usize);
        let mut page = Page::new(Self::NAME, &reply, self.after.map(Reverse), limit, false);
        reply.changes = page.rows(changes.iter().rev().filter(is_wanted).map(line))?;
        reply.after = page.after().map(|Reverse(id)| id);
        Ok(reply.into())
    }
}
fn listed(see: &See<'_>, change: ChangeId, row: &Row, undoable: bool) -> LedgerRow {
    let state = match &row.stands {
        Stands::UnderWay { .. } => LedgerState::Pending,
        Stands::Undone { .. } => LedgerState::Reverted,
        Stands::Done if row.is_theirs() => LedgerState::ChangedOutside,
        Stands::Done => LedgerState::Active,
    };
    let (before, hash) = row.parts[0].hashes();
    let line = |words: &Option<Words>| words.as_ref().map(|words| see.line(words));
    // (what the user chose for agents, and what that was before, only this machine's own window is told: as in the settings)
    let is_choice = matches!(row.parts[..], [Piece::Choice { .. }]);
    let its: Vec<_> = row.parts.iter().flat_map(Piece::places).collect();
    // (and where something of it is that nobody meant to be there)
    let astray = row.came().filter_map(|(_, came)| came.at()).filter(|at| !its.contains(at));
    let places: Vec<_> = its.iter().copied().chain(astray).map(|at| Line::cleaned(&see.named(at))).collect();
    LedgerRow {
        change,
        kind: row.kind,
        action: row.action.clone(),
        state,
        path: subject(row, |at| see.named(at)),
        paths: (row.parts.len() > 1 || places.len() > 1).then_some(places),
        by: row.by.clone(),
        at: row.at,
        undoable,
        hash: Some(hash),
        // (it says what somebody had there, and nobody elsewhere needs it)
        before: before.and_then(|before| see.here(before)),
        why: line(&row.why),
        summary: summary_with_proposer(line(&open(row).or_else(|| theirs(row))).or_else(|| line(&row.summary)), row.proposed.as_ref(), !is_choice || matches!(see.who, Caller::UserHere {})),
        group: row.group.filter(|group| see.model[Ledger].groups.get(group).is_some()),
        undone_with: None,
    }
}
/// Of one that broke off and isn't back: what is left, and what can be done.
fn open(row: &Row) -> Option<Words> {
    let Stands::UnderWay { left, .. } = &row.stands else { return None };
    let first = left.first()?;
    let more = if left.len() > 1 { format!(" So are {} more.", left.len() - 1) } else { String::new() };
    let then =
        if left.iter().all(|it| it.theirs) { "Undo it once it is as this change left it, or record what is there as right." } else { "Deckhand tries again by itself, and undoing it tries at once." };
    Some(Words::new(&format!("It broke off, and one part isn't back: {}{more} {then}", first.why.told())))
}
fn theirs(row: &Row) -> Option<Words> {
    let more = if row.kept.is_some() || row.stands != Stands::Done { "" } else { " What was there before isn't kept, so it can't be put back." };
    row.is_theirs().then(|| Words::new(&format!("Somebody changed this, and not here.{more}")))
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
fn summary_with_proposer(summary: Option<Line>, proposed: Option<&ProposedBy>, shown: bool) -> Option<Line> {
    if !shown {
        return None;
    }
    let Some(proposed) = proposed else { return summary };
    let who = match &proposed.caller {
        Caller::Agent { agent, .. } => agent.to_string(),
        _ => "an agent".into(),
    };
    Some(match summary {
        Some(text) => Line::cleaned(&format!("{text} (proposed by {who})")),
        None => Line::cleaned(&format!("Proposed by {who}")),
    })
}

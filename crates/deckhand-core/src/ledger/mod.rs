//! What agents changed: undo, grants and standing approvals.

use deckhand_protocol::view::AttentionView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Ledger {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Ledger {}

/// How many proposals wait.
pub fn in_attention(_: &See<'_>, _: &mut AttentionView) {}

stubs! {
    library: LedgerList LedgerCheck LedgerRecord LedgerUndo ProposalList ProposalApprove ProposalDismiss ProposalRejected ProposalRestore GrantCreate
        GrantList GrantPause GrantResume GrantRevoke GrantNarrow;
}

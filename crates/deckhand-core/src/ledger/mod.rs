//! What agents changed: undo, grants and standing approvals.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Ledger {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Ledger {}

stubs! {
    library: LedgerList LedgerCheck LedgerRecord LedgerUndo ProposalList ProposalApprove ProposalDismiss ProposalRejected ProposalRestore GrantCreate GrantList GrantPause
        GrantResume GrantRevoke GrantNarrow GrantUndoGroup;
}

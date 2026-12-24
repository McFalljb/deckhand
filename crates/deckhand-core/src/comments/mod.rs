//! Comments on pages, apps, documents and changes. Each belongs to a session, and goes to its agent.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Comments {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Comments {}

stubs! {
    agents: CommentAdd CommentEdit CommentDelete CommentResolve CommentClear CommentSend CommentKeep CommentList CommentTake;
}

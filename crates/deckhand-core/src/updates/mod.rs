//! Updates: finding, checking, swapping, going back.

use deckhand_protocol::view::StatusView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Updates {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Updates {}

pub fn status(_: &See<'_>) -> Option<StatusView> {
    None
}

stubs! {
    desk: UpdateCheck UpdateSkip UpdateLater UpdateDownload UpdateInstall UpdateSetCheck Quit TokenCopyControl;
}

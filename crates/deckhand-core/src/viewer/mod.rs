//! What a file, a change or a link opens: it finds the document and the tab for it.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Viewer {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Viewer {}

stubs! {
    files: FileOpen FileShow ChangesOpen DocOpenMarkdown DocFollowLink;
}

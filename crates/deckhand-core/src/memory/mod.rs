//! Notes and chats: files, search, start-up text and forgetting.

use deckhand_protocol::{
    id::ProjectId,
    table::Table,
    view::{ProjectRow, SettingsView},
};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Memory {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Memory {}

/// Those that it shares its notes with.
pub fn in_projects(_: &See<'_>, _: &mut Table<ProjectId, ProjectRow>) {}
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    library: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemorySql MemoryRebuild MemorySetEnabled MemorySetRetention
        MemoryLinkProjects;
    desk: ConversationSearch;
}

//! Notes and chats: files, search, start-up text and forgetting.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Memory {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Memory {}

stubs! {
    library: MemorySearch MemoryOpen MemoryNote MemoryForget MemoryPin MemoryLock MemoryMove MemorySql MemoryRebuild MemorySetEnabled MemorySetRetention
        MemoryLinkProjects;
    desk: ConversationSearch;
}

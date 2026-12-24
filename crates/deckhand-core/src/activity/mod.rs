//! What each agent is doing, and whom to tell: one record per agent, `wait`, notices.

mod notices;

use deckhand_protocol::id::NoticeId;

pub use notices::{Notice, bell, post};

use crate::model::{Domain, rows::state};

state! {
    pub struct Activity {
        notices: Kept<NoticeId, Notice> = "notices",
    }
}
pub enum News {}
impl Domain for Activity {}

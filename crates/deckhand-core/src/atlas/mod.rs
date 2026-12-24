//! Atlas: its own session, its model and its overview.

use deckhand_protocol::view::AtlasView;

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Atlas {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Atlas {}

pub fn atlas(_: &See<'_>) -> Option<AtlasView> {
    None
}

stubs! {
    desk: AtlasShow AtlasStart AtlasPickModel AtlasSetModel AtlasSetName AtlasOverview AtlasDraft;
}

//! Pi's adapter, and the bridge.

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};

state! {
    pub struct Pi {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Pi {}

stubs! {
Pi;}

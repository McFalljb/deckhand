//! Pi's adapter, and the bridge.

use crate::model::{Domain, rows::state};

state! {
    pub struct Pi {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Pi {}

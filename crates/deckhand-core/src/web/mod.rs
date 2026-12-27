//! Web access: pairing, cookies and keys, push.

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::DeviceId,
    text::Secret,
    view::SettingsView,
};

use crate::{
    engine::{above, command::stubs},
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Web {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Web {}

/// What it does for the engine.
pub const FOR_ENGINE: above::Browsers = above::Browsers { lets_in };
/// Whether this browser is paired, and this is its key.
pub fn lets_in(_model: &Model, _device: &DeviceId, _key: &Secret) -> Result<(), Refusal> {
    #[cfg(any(test, feature = "sim"))]
    if _model[crate::probe::Probe].key_of(_device) == Some(_key.reveal()) {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::NotAccepting, "This browser isn't paired with this Deckhand."))
}

pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

stubs! {
    Web;
    desk: WebSetAccess WebSetListen WebPair WebDevices WebRevoke;
}

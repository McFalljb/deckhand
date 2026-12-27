//! Proofs for `web`: pairing, devices, two-secret auth, revoke/unpair, settings redaction,
//! SSRF-hardened push validation, RFC 8292/8291 crypto, revision-matched delivery & 410 pruning,
//! partial device-store recovery, and notification preference filtering.

mod pairing;
mod push;

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::{
        Command,
        desk::{ConfirmAccept, WebPair, WebPairReply, WebSetAccess},
    },
    error::Refusal,
    hello::{BrowserHello, Client as HelloClient},
    id::DeviceId,
    message::{ClientMessage, CoreMessage, Facts, Final, ResultMessage, Said},
    text::{Secret, Wall},
    view::{SettingsView, ViewName},
};

use super::*;
use crate::engine::{
    io::{Now, Peer},
    testing::{Desk, Ends, Someone},
};

pub(super) struct WebDesk {
    pub desk: Desk,
    pub window: Someone,
}

impl WebDesk {
    pub fn new() -> Self {
        let mut desk = Desk::new();
        let mut window = desk.window();
        desk.watch(&mut window, &[ViewName::Settings, ViewName::Confirmations]);
        Self { desk, window }
    }

    /// Sends a command from `client` and returns its final answer (panicking if it asked/waited).
    pub fn run_cmd<R: deckhand_protocol::command::Wire>(&mut self, client: &mut Someone, cmd: impl Into<Command>) -> Result<R, Refusal> {
        let _ = self.desk.asks(client, cmd);
        let msgs = self.desk.hears(client);
        for msg in msgs {
            if let CoreMessage::Result(ResultMessage { result: Said::Final(fin), .. }) = msg {
                return match fin.answer {
                    Final::Ok(ok) => Ok(ok.reply.read().expect("typed reply")),
                    Final::Refused(r) => Err(r.refusal),
                };
            }
        }
        panic!("command did not produce a final Result");
    }

    /// Sends a command from the local window and expects a confirmation question; returns `(ask_id, token)`.
    pub fn run_asks(&mut self, cmd: impl Into<Command>) -> (deckhand_protocol::id::AskId, deckhand_protocol::authority::AcceptToken) {
        let _ = self.desk.asks(&mut self.window, cmd);
        let msgs = self.desk.hears(&mut self.window);
        let ask_id = msgs
            .iter()
            .find_map(|m| match m {
                CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(it), .. }) => Some(it.ask),
                _ => None,
            })
            .expect("expected NeedsConfirmation");
        let (q_ask, _, token) = self.desk.question(&mut self.window).expect("window receives AcceptToken");
        assert_eq!(q_ask, ask_id);
        (ask_id, token)
    }

    /// Enables Web access via `WebSetAccess { on: true }` and confirms the security prompt.
    pub fn enable_web(&mut self) {
        let (ask, token) = self.run_asks(WebSetAccess { on: true });
        let _ = self.desk.asks(&mut self.window, ConfirmAccept { ask, token });
        let msgs = self.desk.hears(&mut self.window);
        let accepted = msgs.iter().any(|m| matches!(m, CoreMessage::Result(ResultMessage { result: Said::Final(fin), .. }) if matches!(fin.answer, Final::Ok(_))));
        let finished = msgs.iter().any(|m| matches!(m, CoreMessage::Finished(_)));
        assert!(accepted, "ConfirmAccept succeeded: {msgs:?}");
        assert!(finished, "original WebSetAccess finished: {msgs:?}");
    }

    /// Pairs a new browser end-to-end via `WebPair` + `pair_redeem` (through `Desk::commits` / `Core::try_unit`).
    pub fn pair_browser(&mut self, name: &str) -> PairedCredentials {
        let reply: WebPairReply = self.run_cmd_window(WebPair {}).expect("web.pair");
        let code = reply.code.reveal().to_string();
        let outcome = self.desk.commits(|cx| pair_redeem(cx, &code, name)).expect("durable pair_redeem");
        match outcome {
            PairOutcome::Paired(creds) => creds,
            other => panic!("expected Paired, got {other:?}"),
        }
    }

    pub fn run_cmd_window<R: deckhand_protocol::command::Wire>(&mut self, cmd: impl Into<Command>) -> Result<R, Refusal> {
        let _ = self.desk.asks(&mut self.window, cmd);
        let msgs = self.desk.hears(&mut self.window);
        for msg in msgs {
            if let CoreMessage::Result(ResultMessage { result: Said::Final(fin), .. }) = msg {
                return match fin.answer {
                    Final::Ok(ok) => Ok(ok.reply.read().expect("typed reply")),
                    Final::Refused(r) => Err(r.refusal),
                };
            }
        }
        panic!("window command did not produce a final Result");
    }

    /// Connects a real browser link using `Peer::Browser { device }` and `BrowserHello { key }` (NO `Probe`).
    pub fn connect_browser(&mut self, device: &DeviceId, key: &Secret) -> Result<Someone, Refusal> {
        self.desk.opens(Peer::Browser { device: device.clone() }, HelloClient::Browser(BrowserHello { key: key.clone() }))
    }

    pub fn set_window_front(&mut self, focused: bool, hidden: bool) {
        self.desk.says(&self.window, &ClientMessage::Facts(Facts { focused, hidden, usage_visible: None, light: None, scale: None, fps: None }));
    }

    pub fn now(&self) -> Now {
        let world = self.desk.there.0.borrow();
        Now { mono: Moment(world.now * 1_000_000), wall: Wall::at(world.now as i64 + world.wall) }
    }

    pub fn window_settings(&mut self) -> SettingsView {
        let _ = self.desk.hears(&mut self.window);
        self.window.views.views().settings.clone().expect("settings view")
    }

    pub fn restart(&mut self, how: Ends) {
        self.desk.restart(how);
        self.window = self.desk.window();
        self.desk.watch(&mut self.window, &[ViewName::Settings, ViewName::Confirmations]);
    }

    pub fn later(&mut self, by: Duration) {
        self.desk.later(by);
    }
}

/// Generates a deterministic valid P-256 UA keypair + 16-byte auth secret for push tests.
pub(super) fn make_ua_keys(seed: u8) -> ([u8; 32], [u8; 65], [u8; 16], String, String) {
    use p256::{SecretKey, elliptic_curve::sec1::ToSec1Point as _};
    let mut priv_bytes = [0u8; 32];
    priv_bytes[0] = seed.max(1);
    priv_bytes[31] = seed.wrapping_add(7).max(1);
    let secret = SecretKey::from_slice(&priv_bytes).expect("valid scalar");
    let pub_point = secret.public_key().to_sec1_point(false);
    let mut pub_bytes = [0u8; 65];
    pub_bytes.copy_from_slice(pub_point.as_bytes());
    let auth = [seed.wrapping_add(0x11); 16];
    let p256_b64 = b64url_encode(&pub_bytes);
    let auth_b64 = b64url_encode(&auth);
    (priv_bytes, pub_bytes, auth, p256_b64, auth_b64)
}

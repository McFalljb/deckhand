//! Web access: pairing, devices, two-secret cookies/keys, access/listen settings, revoke/unpair,
//! and Web Push storage, validation, revision-matched subscriptions, crypto, and notification filtering.

mod devices;
mod pair;
#[cfg(test)]
mod proofs;
mod push;

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        CommandName,
        desk::{Done, ListenAt, WebDevices, WebDevicesReply, WebPair, WebPairReply, WebRevoke, WebSetAccess, WebSetListen},
    },
    error::{ErrorCode, Liftable, Refusal},
    id::DeviceId,
    policy::{Lift, SettingRef, SwitchSetting},
    text::{Line, Secret, Wall},
    view::{SettingsView, WebView},
};
use serde::{Deserialize, Serialize};

pub use self::{
    devices::{
        AuthError, AuthenticatedDevice, DEVICE_IDLE_SECS, DEVICES_MAX, LAST_SEEN_MIN_MS, NAME_BYTES_MAX, PairedDevice, SWEEP_EVERY, UnpairOutcome, WhoamiInfo, authenticate_both, authenticate_cookie,
        lets_in_at, touch_last_seen, unpair, verify_key, whoami,
    },
    pair::{CODE_ALPHABET, CODE_LEN, CODE_LIFE, CODE_TRIES_MAX, PairOutcome, PairedCredentials, format_code, normalize_code, pair_redeem},
    push::{
        PUSH_BODY_MAX, PUSH_ENDPOINT_MAX, PUSH_JWT_TTL_SECS, PUSH_PER_DEVICE_MAX, PUSH_PLAINTEXT_MAX, PUSH_QUEUE_MAX, PUSH_RECORD_SIZE, PUSH_SUBS_MAX, PUSH_VAPID_SUBJECT, PushConfig, PushDispatch,
        PushJobRef, PushPayload, PushSeq, PushSubscription, SubscribeOutcome, TestPushOutcome, UnsubscribeOutcome, VapidKey, b64url_decode, b64url_encode, encrypt_aes128gcm, notify_push,
        push_config_for, push_delivery_result, push_queue_len, push_subscribe, push_take_dispatch, push_target, push_test, push_unsubscribe, validate_endpoint_origin, validate_subscriber_keys,
        vapid_auth_header,
    },
};

use crate::{
    activity,
    engine::{Cx, Handle, Outcome, Warning, above, links},
    model::{Domain, Model, News as AnyNews, place::Words, rows::state},
    settings,
    views::See,
};

/// Default listen address when Web access is on and the user hasn't chosen a specific address.
pub const WEB_LISTEN_DEFAULT: &str = "0.0.0.0:7433";

/// Confirmation warning shown when enabling Web access at this machine's window.
pub const WEB_ACCESS_QUESTION: &str = "Allow browsers to connect to this machine? A browser you pair acts as you here: it can see and drive every session, type into its shells and reach the machines this one is linked to. Deckhand serves it over plain HTTP: anyone who can see the traffic on the network can read it and take over the session, so use it only on a network you trust (Tailscale, a VPN) or behind an HTTPS proxy.";

/// Persistent Web access settings: enabled switch and chosen listen binding.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct WebConfig {
    #[serde(default)]
    pub on: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen: Option<ListenAt>,
}

/// Live runtime state of the HTTP/WS listener reported by `deckhand-serve`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct ListenerState {
    listening: bool,
    address: Option<Line>,
    problem: Option<Words>,
}

state! {
    pub struct Web {
        /// Persistent Web access on/off switch and listen choice.
        config: Kept<(), WebConfig> = "web_config",
        /// Paired browsers keyed by `DeviceId`. Holds ONLY SHA-256 hashes of cookie and page key.
        devices: Kept<DeviceId, PairedDevice> = "web_devices",
        /// Persistent P-256 VAPID keypair generated lazily on first push setup.
        push_vapid: Kept<(), VapidKey> = "web_push_vapid",
        /// Persistent Web Push subscriptions keyed by monotonic subscription id.
        push_subs: Kept<u64, PushSubscription> = "web_push_subs",
        /// Monotonic counters for push subscription ids and revisions.
        push_seq: Kept<(), PushSeq> = "web_push_seq",

        /// Active one-time pairing code (never stored on disk; dies with the core).
        code: Live<(), pair::ActiveCode>,
        /// Live listener status reported by `deckhand-serve`.
        listener: Live<(), ListenerState>,
        /// Last monotonic instant when the hourly expiry sweep ran.
        last_sweep: Live<(), Moment>,
        /// Last observed wall clock timestamp (used by `lets_in` when `&Model` has no `Now`).
        last_wall: Live<(), Wall>,
        /// Whether this machine's native window is currently focused and visible.
        window_front: Live<(), bool>,
        /// Bounded in-memory queue of pending push deliveries (identities + revisions only).
        push_queue: Live<(), push::PushQueue>,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum News {
    /// Web access was switched on or off.
    AccessChanged(bool),
    /// The listen address setting changed.
    ListenChanged,
    /// A new browser was paired.
    Paired(DeviceId),
    /// A browser was revoked, unpaired, or expired.
    Revoked(DeviceId),
    /// At least one push notification was queued for delivery.
    PushQueued,
}

impl Domain for Web {
    fn start(cx: &mut Cx<'_>) {
        let now = cx.now();
        cx.model[Web].last_wall.insert((), now.wall);
        let expired = devices::expire_devices(cx);
        for dev in expired {
            push::push_revoke_device(cx, &dev);
        }
        push::push_prune_orphans_if_clean(cx);
        if !cx.model[Web].devices.is_empty() {
            cx.model[Web].last_sweep.insert((), now.mono);
        }
    }

    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(settings::News::Front { link, front }) = news.of()
            && cx.model.engine.window() == Some(*link)
        {
            cx.model[Web].window_front.insert((), *front);
        }
        if let Some(links::News::Went(_)) = news.of()
            && cx.model.engine.window().is_none()
        {
            cx.model[Web].window_front.insert((), false);
        }
        if let Some(activity::News::Rang { notice, again, .. }) = news.of() {
            push::on_notice(cx, notice, *again);
        }
    }

    fn next(model: &Model, now: crate::engine::Now) -> Option<Moment> {
        let web = &model[Web];
        let sweep = (!web.devices.is_empty()).then(|| {
            let base = web.last_sweep.get(&()).copied().unwrap_or(now.mono);
            base.after(SWEEP_EVERY)
        });
        let code = web.code.get(&()).map(|active| active.mono_until.after(Duration::from_millis(1)));
        match (sweep, code) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    fn due(cx: &mut Cx<'_>) {
        let now = cx.now();
        cx.model[Web].last_wall.insert((), now.wall);
        pair::expire_active_code(cx);
        let should_sweep = !cx.model[Web].devices.is_empty() && cx.model[Web].last_sweep.get(&()).is_none_or(|last| now.mono.since(*last) >= SWEEP_EVERY);
        if should_sweep {
            let expired = devices::expire_devices(cx);
            for dev in expired {
                push::push_revoke_device(cx, &dev);
                devices::close_device_links(cx, &dev, "This browser's pairing expired.");
                cx.tell(News::Revoked(dev));
            }
            if cx.model[Web].devices.is_empty() {
                cx.model[Web].last_sweep.remove(&());
            } else {
                cx.model[Web].last_sweep.insert((), now.mono);
            }
        }
    }

    fn keeps_awake(model: &Model, _now: crate::engine::Now) -> bool {
        is_on(model)
    }

    fn check(model: &Model) {
        devices::check_devices(model);
        pair::check_code(model);
        push::check_push(model);
    }
}

/// What it does for the engine.
pub const FOR_ENGINE: above::Browsers = above::Browsers { lets_in };

/// Whether this browser is paired, web access is on, and `key` matches its stored page-key hash.
pub fn lets_in(model: &Model, device: &DeviceId, key: &Secret) -> Result<(), Refusal> {
    #[cfg(any(test, feature = "sim"))]
    if model[crate::probe::Probe].key_of(device) == Some(key.reveal()) {
        return Ok(());
    }
    devices::lets_in(model, device, key)
}

/// Whether Web access is currently enabled.
pub fn is_on(model: &Model) -> bool {
    model[Web].config.get(&()).is_some_and(|cfg| cfg.on)
}

/// Effective listen address (`host:port`) for Web access.
pub fn effective_listen_address(model: &Model) -> String {
    match model[Web].config.get(&()).and_then(|cfg| cfg.listen.as_ref()) {
        Some(ListenAt::Address(addr)) => addr.as_str().to_string(),
        Some(ListenAt::AllInterfaces(_)) | None => WEB_LISTEN_DEFAULT.to_string(),
    }
}

/// When `device` was paired, for `ledger::Above::paired`.
pub fn paired_at(model: &Model, device: &DeviceId) -> Option<Wall> {
    model[Web].devices.get(device).map(|dev| dev.paired)
}

/// Updates live listener state reported by `deckhand-serve`'s HTTP/WS edge.
pub fn report_listener(cx: &mut Cx<'_>, listening: bool, address: Option<Line>, problem: Option<Words>) {
    let next = ListenerState { listening, address, problem };
    if cx.model[Web].listener.get(&()) != Some(&next) {
        cx.model[Web].listener.insert((), next);
    }
}

/// Projects `SettingsView.web`, redacting listen/address/pairing/browsers from non-local and non-user callers.
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    let web = &see.model[Web];
    let config = web.config.get(&()).cloned().unwrap_or_default();
    let listener = web.listener.get(&()).cloned().unwrap_or_default();
    let is_local_user = matches!(see.who, Caller::UserHere {});
    let pairing = is_local_user.then(|| pair::active_until(see.model)).flatten();
    let browsers = if is_local_user { devices::browser_rows(see.model, see.who) } else { vec![] };
    view.web = WebView {
        on: config.on,
        listening: listener.listening,
        browsers,
        listen: is_local_user.then_some(config.listen).flatten(),
        address: is_local_user.then_some(listener.address).flatten(),
        pairing,
        problem: listener.problem.as_ref().map(|p| see.line(p)),
    };
}

pub(crate) fn is_window_active(model: &Model) -> bool {
    model.engine.window().is_some() && model[Web].window_front.get(&()).copied().unwrap_or(false)
}

// ---- commands ----

impl Handle<Web> for WebSetAccess {
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        (self.on && !is_on(cx.model)).then(|| Warning::new(&"web_access_on", WEB_ACCESS_QUESTION))
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let now = cx.now();
        cx.model[Web].last_wall.insert((), now.wall);
        let mut cfg = cx.model[Web].config.get(&()).cloned().unwrap_or_default();
        if cfg.on == self.on {
            return Ok(Done {}.into());
        }
        cfg.on = self.on;
        cx.model[Web].config.insert((), cfg);
        cx.lasts();
        if !self.on {
            // Turning off invalidates any active pairing code and drops live browser links,
            // while preserving all paired devices.
            cx.model[Web].code.remove(&());
            cx.model[Web].listener.insert((), ListenerState::default());
            devices::close_all_browser_links(cx, "Web access was turned off.");
        }
        cx.tell(News::AccessChanged(self.on));
        Ok(Done {}.into())
    }
}

impl Handle<Web> for WebSetListen {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let mut cfg = cx.model[Web].config.get(&()).cloned().unwrap_or_default();
        if cfg.listen.as_ref() == Some(&self.at) {
            return Ok(Done {}.into());
        }
        cfg.listen = Some(self.at);
        cx.model[Web].config.insert((), cfg);
        // Clear any previously-reported listener address until the listener rebinds to the new setting.
        cx.model[Web].listener.insert((), ListenerState::default());
        cx.lasts();
        cx.tell(News::ListenChanged);
        Ok(Done {}.into())
    }
}

/// Builds a `SwitchedOff` refusal naming the `web.set_access` switch that lifts it.
pub(super) fn switched_off(message: &str) -> Refusal {
    Refusal::liftable(Liftable::SwitchedOff, message, Lift { setting: SettingRef::Switch(SwitchSetting { command: CommandName::WebSetAccess }), also: vec![], capability: None })
}

impl Handle<Web> for WebPair {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WebPairReply> {
        let now = cx.now();
        cx.model[Web].last_wall.insert((), now.wall);
        if !is_on(cx.model) {
            return Err(switched_off("Turn on Web access first."));
        }
        let (code, until) = pair::open_code(cx);
        let address = cx.model[Web].listener.get(&()).and_then(|l| l.listening.then(|| l.address.clone()).flatten()).unwrap_or_else(|| Line::cleaned(&effective_listen_address(cx.model)));
        Ok(WebPairReply { code: Secret::new(format_code(&code)), until, address }.into())
    }
}

impl Handle<Web> for WebDevices {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<WebDevicesReply> {
        Ok(WebDevicesReply { devices: devices::browser_rows(cx.model, cx.caller) }.into())
    }
}

impl Handle<Web> for WebRevoke {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let now = cx.now();
        cx.model[Web].last_wall.insert((), now.wall);
        if !devices::revoke_device(cx, &self.device) {
            return Err(Refusal::new(ErrorCode::NotFound, "No paired browser has that id."));
        }
        Ok(Done {}.into())
    }
}

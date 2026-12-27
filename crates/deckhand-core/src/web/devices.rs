//! Paired browsers: two-secret SHA-256 storage, constant-time auth, whoami/unpair,
//! rate-limited last-seen, hourly expiry sweep, and atomic link termination on revoke.

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::DeviceId,
    text::{Line, Secret, Sha256, Wall},
    view::BrowserRow,
};
use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use super::{News, Web, is_on, push, switched_off};
use crate::{
    engine::{Cx, LinkId, links::Link},
    model::Model,
};

/// Maximum number of paired browsers.
pub const DEVICES_MAX: usize = 32;
/// Maximum UTF-8 byte length of a paired browser's cleaned name.
pub const NAME_BYTES_MAX: usize = 64;
/// Idle expiry window (60 days in seconds); also the cookie `Max-Age`.
pub const DEVICE_IDLE_SECS: i64 = 60 * 24 * 3600;
const DEVICE_IDLE_MS: i64 = DEVICE_IDLE_SECS * 1000;
/// Minimum interval between durable `last_seen` writes (1 minute).
pub const LAST_SEEN_MIN_MS: i64 = 60 * 1000;
/// Hourly expiry sweep cadence.
pub const SWEEP_EVERY: Duration = Duration::from_secs(3600);

/// Stored paired browser record. Holds ONLY SHA-256 hashes of the two independent secrets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedDevice {
    pub name: Line,
    /// SHA-256 of the 256-bit cookie secret.
    pub cookie_hash: Sha256,
    /// SHA-256 of the 256-bit page-storage key.
    pub key_hash: Sha256,
    pub paired: Wall,
    pub last_seen: Wall,
}

/// Verified browser identity returned by `authenticate_cookie` / `authenticate_both`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthenticatedDevice {
    pub device: DeviceId,
    pub name: Line,
    pub paired: Wall,
    pub last_seen: Wall,
}

/// Distinct authentication refusal for HTTP routes requiring cookie + page key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthError {
    /// Web access is off, or cookie is absent, malformed, unknown, or expired (HTTP 401).
    NotPaired,
    /// Cookie matched a live paired device, but the page key is missing, malformed, or wrong (HTTP 403).
    WrongKey,
}

/// Result of `GET /api/whoami` (authenticated by cookie alone).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhoamiInfo {
    pub device: DeviceId,
    pub name: Line,
    pub core: Line,
    pub version: Option<Line>,
    /// Cookie `Max-Age` in seconds to renew on the response.
    pub max_age_secs: i64,
}

/// Result of `POST /api/unpair`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnpairOutcome {
    /// Cookie should be cleared (HTTP 200). `revoked` is `Some(id)` when a paired device was removed,
    /// or `None` when the cookie was absent, unknown, or already expired.
    Cleared { revoked: Option<DeviceId> },
    /// Cookie matched a live paired device, but the supplied `X-Deckhand-Key` was wrong (HTTP 403).
    WrongKey,
}

/// Constant-time byte slice equality (no early exit on mismatch).
pub(super) fn ct_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    std::hint::black_box(diff) == 0
}

/// Whether `s` is exactly 64 lowercase hexadecimal ASCII digits (256-bit secret format).
pub(super) fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// SHA-256 of a secret's revealed bytes.
pub(super) fn sha256_secret(secret: &Secret) -> Sha256 {
    Sha256(sha2::Sha256::digest(secret.reveal().as_bytes()).into())
}

/// Extracts 32 uniform random bytes from `cx.random_secret()`.
pub(super) fn random_bytes_32(cx: &mut Cx<'_>) -> [u8; 32] {
    let secret = cx.random_secret();
    let hex_str = secret.reveal();
    let parsed: Sha256 = hex_str.parse().expect("random_secret is 64 lowercase hex digits");
    parsed.0
}

/// Cleans and truncates a browser name to `NAME_BYTES_MAX` UTF-8 bytes, defaulting to `"Browser"`.
pub(super) fn clean_device_name(raw: &str) -> Line {
    let cleaned = Line::cleaned(raw);
    let mut s = cleaned.as_str().trim();
    if s.len() > NAME_BYTES_MAX {
        s = s[..s.floor_char_boundary(NAME_BYTES_MAX)].trim_end();
    }
    if s.is_empty() { Line::new("Browser").expect("default browser name is a valid line") } else { Line::new(s).expect("cleaned slice is a valid line") }
}

/// Whether `dev` has been idle longer than `DEVICE_IDLE_SECS` relative to `now`.
pub(super) fn is_expired(dev: &PairedDevice, now: Wall) -> bool {
    let seen = dev.last_seen.ms().max(dev.paired.ms());
    now.ms().saturating_sub(seen) > DEVICE_IDLE_MS
}

/// Whether `device` is currently paired and unexpired at `now`.
pub(super) fn is_device_live(model: &Model, device: &DeviceId, now: Wall) -> bool {
    model[Web].devices.get(device).is_some_and(|dev| !is_expired(dev, now))
}

/// Constant-time check that Web access is on, `device` is paired and unexpired, and `key` matches.
pub(super) fn lets_in(model: &Model, device: &DeviceId, key: &Secret) -> Result<(), Refusal> {
    let now = model[Web].last_wall.get(&()).copied();
    lets_in_opt_now(model, device, key, now)
}

/// Explicit-clock version of `lets_in` for `deckhand-serve` edge checks.
pub fn lets_in_at(model: &Model, device: &DeviceId, key: &Secret, now: Wall) -> Result<(), Refusal> {
    lets_in_opt_now(model, device, key, Some(now))
}

fn lets_in_opt_now(model: &Model, device: &DeviceId, key: &Secret, now: Option<Wall>) -> Result<(), Refusal> {
    let refuse = || Err(Refusal::new(ErrorCode::NotAccepting, "This browser isn't paired with this Deckhand."));
    if !is_hex64(key.reveal()) {
        return refuse();
    }
    let Some(dev) = model[Web].devices.get(device) else {
        return refuse();
    };
    if let Some(now) = now
        && is_expired(dev, now)
    {
        return refuse();
    }
    let key_hash = sha256_secret(key);
    if !ct_eq(&key_hash.0, &dev.key_hash.0) {
        return refuse();
    }
    if !is_on(model) {
        return Err(switched_off("Web access is turned off."));
    }
    Ok(())
}

/// Constant-time verification of a device's page key (without checking `is_on` or expiry).
pub fn verify_key(model: &Model, device: &DeviceId, key: &Secret) -> bool {
    if !is_hex64(key.reveal()) {
        return false;
    }
    let Some(dev) = model[Web].devices.get(device) else {
        return false;
    };
    let key_hash = sha256_secret(key);
    ct_eq(&key_hash.0, &dev.key_hash.0)
}

/// Constant-time lookup of a live paired device by its cookie secret.
/// Compares against EVERY stored device (no early break on match).
pub fn authenticate_cookie(model: &Model, cookie: &Secret, now: Wall) -> Option<AuthenticatedDevice> {
    if !is_on(model) || !is_hex64(cookie.reveal()) {
        return None;
    }
    let hash = sha256_secret(cookie);
    let mut matched: Option<(&DeviceId, &PairedDevice)> = None;
    for (id, dev) in model[Web].devices.iter() {
        if ct_eq(&hash.0, &dev.cookie_hash.0) {
            matched = Some((id, dev));
        }
    }
    let (id, dev) = matched?;
    if is_expired(dev, now) {
        return None;
    }
    Some(AuthenticatedDevice { device: id.clone(), name: dev.name.clone(), paired: dev.paired, last_seen: dev.last_seen })
}

/// Authenticates BOTH cookie and page key (required for `/api/push/*` GET & POST and `/api/unpair`).
pub fn authenticate_both(model: &Model, cookie: &Secret, key: &Secret, now: Wall) -> Result<AuthenticatedDevice, AuthError> {
    let auth = authenticate_cookie(model, cookie, now).ok_or(AuthError::NotPaired)?;
    if verify_key(model, &auth.device, key) { Ok(auth) } else { Err(AuthError::WrongKey) }
}

/// Updates `last_seen` for `device` at most once per minute (`LAST_SEEN_MIN_MS`).
/// Returns `true` if a write occurred, `false` if throttled or missing/expired.
pub fn touch_last_seen(cx: &mut Cx<'_>, device: &DeviceId) -> bool {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    let Some(dev) = cx.model[Web].devices.get(device) else {
        return false;
    };
    if is_expired(dev, now) {
        return false;
    }
    if now.ms().saturating_sub(dev.last_seen.ms()) < LAST_SEEN_MIN_MS {
        return false;
    }
    if let Some(dev) = cx.model[Web].devices.change(device) {
        dev.last_seen = now;
        return true;
    }
    false
}

/// `GET /api/whoami`: authenticates by cookie alone, renews `last_seen` (rate-limited),
/// and returns device identity, core name, version, and cookie `Max-Age`.
pub fn whoami(cx: &mut Cx<'_>, cookie: &Secret) -> Option<WhoamiInfo> {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    let auth = authenticate_cookie(cx.model, cookie, now)?;
    touch_last_seen(cx, &auth.device);
    let setup = cx.model.engine.setup();
    Some(WhoamiInfo { device: auth.device, name: auth.name, core: setup.name.clone(), version: setup.version.clone(), max_age_secs: DEVICE_IDLE_SECS })
}

/// `POST /api/unpair`:
/// - Absent, unknown, or expired cookie succeeds cleanly (`Cleared { revoked: None }`) so the client clears it.
/// - Valid cookie with missing or wrong page key is refused (`WrongKey` -> HTTP 403), leaving the device paired.
/// - Valid cookie + matching page key durably revokes the device, ends every live link of that device
///   (never another's), clears its push subscriptions, and returns `Cleared { revoked: Some(id) }`.
pub fn unpair(cx: &mut Cx<'_>, cookie: Option<&Secret>, key: Option<&Secret>) -> Result<UnpairOutcome, Refusal> {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    let Some(cookie) = cookie else {
        return Ok(UnpairOutcome::Cleared { revoked: None });
    };
    let Some(auth) = authenticate_cookie(cx.model, cookie, now) else {
        return Ok(UnpairOutcome::Cleared { revoked: None });
    };
    let Some(key) = key.filter(|k| verify_key(cx.model, &auth.device, k)) else {
        return Ok(UnpairOutcome::WrongKey);
    };
    let _ = key;
    revoke_device(cx, &auth.device);
    Ok(UnpairOutcome::Cleared { revoked: Some(auth.device) })
}

/// Removes `device`, clears its push subscriptions, ends all of its live links, and forces durable commit.
/// Returns `false` if `device` was not paired.
pub(super) fn revoke_device(cx: &mut Cx<'_>, device: &DeviceId) -> bool {
    if cx.model[Web].devices.remove(device).is_none() {
        return false;
    }
    push::push_revoke_device(cx, device);
    close_device_links(cx, device, "This browser's pairing was revoked.");
    if cx.model[Web].devices.is_empty() {
        cx.model[Web].last_sweep.remove(&());
    }
    cx.lasts();
    cx.tell(News::Revoked(device.clone()));
    true
}

/// Removes all paired devices idle past `DEVICE_IDLE_SECS`. Returns the expired device ids.
pub(super) fn expire_devices(cx: &mut Cx<'_>) -> Vec<DeviceId> {
    let now = cx.now().wall;
    cx.model[Web].devices.remove_each(|_, dev| is_expired(dev, now))
}

fn is_device_link(link: &Link, device: &DeviceId) -> bool {
    matches!(&link.caller, Some(Caller::UserInBrowser { device: d }) if d == device)
}

/// Ends every live link belonging to `device` (and NEVER another device's link)
/// and immediately disposes of its retained client/viewer state (`links::News::Left`).
pub(super) fn close_device_links(cx: &mut Cx<'_>, device: &DeviceId, reason: &str) {
    let links: Vec<LinkId> = cx.model.engine.links().filter(|(_, link)| is_device_link(link, device)).map(|(id, _)| *id).collect();
    let why = Refusal::new(ErrorCode::NotAccepting, reason);
    for link in links {
        cx.end_link(link, why.clone());
    }
    cx.forget_caller(Caller::UserInBrowser { device: device.clone() });
}

/// Ends every live browser link (used when Web access is switched off).
/// Sends `SwitchedOff` so paired browsers stop without deleting their stored pairing key.
pub(super) fn close_all_browser_links(cx: &mut Cx<'_>, reason: &str) {
    let links: Vec<LinkId> = cx.model.engine.links().filter(|(_, link)| matches!(link.caller, Some(Caller::UserInBrowser { .. }))).map(|(id, _)| *id).collect();
    let why = switched_off(reason);
    for link in links {
        cx.end_link(link, why.clone());
    }
}

/// Builds `BrowserRow` rows for `WebDevices` and `SettingsView.web.browsers`.
pub(super) fn browser_rows(model: &Model, caller: &Caller) -> Vec<BrowserRow> {
    let caller_device = match caller {
        Caller::UserInBrowser { device } => Some(device),
        _ => None,
    };
    let mut rows: Vec<BrowserRow> = model[Web]
        .devices
        .iter()
        .map(|(id, dev)| {
            let connected = model.engine.links().any(|(_, link)| is_device_link(link, id));
            BrowserRow { device: id.clone(), name: dev.name.clone(), paired: dev.paired, seen: Some(dev.last_seen), connected: Some(connected), this_one: Some(caller_device == Some(id)) }
        })
        .collect();
    rows.sort_by(|a, b| a.paired.cmp(&b.paired).then_with(|| a.device.cmp(&b.device)));
    rows
}

pub(super) fn check_devices(model: &Model) {
    let devices = &model[Web].devices;
    let total = devices.len() + devices.unread().count();
    assert!(total <= DEVICES_MAX, "paired browsers ({total}) exceed DEVICES_MAX ({DEVICES_MAX})");
    let zero = Sha256([0u8; 32]);
    for (id, dev) in devices.iter() {
        assert!(!dev.name.as_str().is_empty(), "device {id} has empty name");
        assert!(dev.name.as_str().len() <= NAME_BYTES_MAX, "device {id} name exceeds {NAME_BYTES_MAX} bytes");
        assert_ne!(dev.cookie_hash, zero, "device {id} has zero cookie hash");
        assert_ne!(dev.key_hash, zero, "device {id} has zero key hash");
        assert_ne!(dev.cookie_hash, dev.key_hash, "device {id} cookie and page key must be independent");
        assert!(dev.last_seen >= dev.paired, "device {id} last_seen predates paired");
    }
}

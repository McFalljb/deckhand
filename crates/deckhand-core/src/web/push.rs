//! Web Push core: strict SSRF endpoint validation, subscriber key validation,
//! RFC 8292 VAPID ES256 auth, RFC 8291 / RFC 8188 aes128gcm encryption,
//! revision-matched subscriptions & 410 pruning, partial device-store recovery,
//! and notification preference filtering & target routing.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt,
    net::IpAddr,
};

use aes_gcm::{Aes128Gcm, KeyInit as _, aead::AeadInOut as _};
use deckhand_protocol::{
    command::desk::NoticeKind,
    error::{ErrorCode, Refusal},
    id::DeviceId,
    settings::NotifyWhen,
    text::{Line, Secret, Wall},
    view::JobEnd,
};
use hkdf::Hkdf;
use p256::{
    ProjectivePoint, PublicKey, SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer as _},
    elliptic_curve::sec1::ToSec1Point as _,
};
use serde::{Deserialize, Serialize};
use sha2::Sha256 as Hasher;

use super::{
    News, Web,
    devices::{ct_eq, is_device_live, random_bytes_32},
    is_on, is_window_active,
};
use crate::{activity::Notice, engine::Cx, model::Model, settings::Settings};

/// VAPID subject claim (RFC 8292).
pub const PUSH_VAPID_SUBJECT: &str = "https://github.com/McFalljb/deckhand";
/// VAPID JWT lifetime in seconds (12 hours).
pub const PUSH_JWT_TTL_SECS: i64 = 12 * 3600;
/// Maximum total push subscriptions across all paired devices.
pub const PUSH_SUBS_MAX: usize = 16;
/// Maximum push subscriptions per paired device.
pub const PUSH_PER_DEVICE_MAX: usize = 4;
/// Maximum pending push jobs in the bounded delivery queue.
pub const PUSH_QUEUE_MAX: usize = 64;
/// Maximum byte length of a push endpoint URL.
pub const PUSH_ENDPOINT_MAX: usize = 2048;
/// Maximum plaintext byte length encrypted in one RFC 8291 record.
pub const PUSH_PLAINTEXT_MAX: usize = 3000;
/// RFC 8188 record size header value.
pub const PUSH_RECORD_SIZE: u32 = 4096;
/// Maximum UTF-8 byte length of a push notification body.
pub const PUSH_BODY_MAX: usize = 160;
const PUSH_TITLE_MAX: usize = 200;

/// Private/local DNS suffixes refused for push endpoints (SSRF guard).
const LOCAL_SUFFIXES: &[&str] = &[".localhost", ".local", ".internal", ".localdomain", ".arpa", ".lan", ".home", ".corp", ".intranet"];

/// Persistent P-256 VAPID keypair stored in `Kept`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VapidKey {
    /// Base64url-encoded 32-byte P-256 private scalar (never printed).
    private_key: Secret,
    /// Base64url-encoded 65-byte uncompressed P-256 public point (`0x04 || X || Y`).
    pub public_key: String,
}

impl fmt::Debug for VapidKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VapidKey").field("private_key", &"<secret>").field("public_key", &self.public_key).finish()
    }
}

/// Monotonic counters for push subscription ids and revisions.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSeq {
    pub next_id: u64,
    pub next_rev: u64,
}

/// Persistent Web Push subscription bound to a paired browser and monotonic revision.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushSubscription {
    pub device: DeviceId,
    pub endpoint: String,
    /// Base64url-encoded 65-byte uncompressed P-256 public key.
    pub p256dh: String,
    /// Base64url-encoded 16-byte authentication secret.
    pub auth: Secret,
    pub created: Wall,
    /// Monotonically increasing revision across creation, key renewal, and device transfer.
    pub rev: u64,
}

impl fmt::Debug for PushSubscription {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushSubscription")
            .field("device", &self.device)
            .field("endpoint", &self.endpoint)
            .field("p256dh", &self.p256dh)
            .field("auth", &"<secret>")
            .field("created", &self.created)
            .field("rev", &self.rev)
            .finish()
    }
}

/// Plaintext notification payload encoded as UTF-8 JSON for Web Push encryption.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PushPayload {
    pub title: String,
    pub body: String,
    pub tag: String,
    pub url: String,
}

impl PushPayload {
    pub fn new(title: &str, body: &str, tag: &str, url: &str) -> Self {
        let cleaned_title = Line::cleaned(if title.trim().is_empty() { "Deckhand" } else { title });
        let title_str = cut_utf8(cleaned_title.as_str(), PUSH_TITLE_MAX);
        let cleaned_body = Line::cleaned(body);
        let body_str = cut_utf8(cleaned_body.as_str(), PUSH_BODY_MAX);
        let tag_str = if tag.is_empty() { "deckhand".to_string() } else { tag.to_string() };
        let url_str = if url.starts_with('/') { url.to_string() } else { "/#deck".to_string() };
        Self { title: title_str, body: body_str, tag: tag_str, url: url_str }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("PushPayload is always valid JSON")
    }
}

/// Queued push job carrying ONLY subscription identity + revision (never a copy of secret keys).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushJobRef {
    pub device: DeviceId,
    pub sub_id: u64,
    pub rev: u64,
    pub payload: PushPayload,
}

/// Bounded FIFO delivery queue in `Live` state (drops oldest when exceeding `PUSH_QUEUE_MAX`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct PushQueue {
    pub(super) items: VecDeque<PushJobRef>,
}

/// Response for `GET /api/push/config`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushConfig {
    pub vapid_public_key: String,
    pub subscribed: bool,
    pub count: usize,
}

/// Outcome of `POST /api/push/subscribe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubscribeOutcome {
    Subscribed { id: u64, rev: u64, count: usize },
    NotPaired,
    Invalid(&'static str),
    TooManyForDevice,
    TooManyTotal,
}

/// Outcome of `POST /api/push/unsubscribe`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsubscribeOutcome {
    pub removed: usize,
    pub remaining: usize,
}

/// Outcome of `POST /api/push/test`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TestPushOutcome {
    Queued(usize),
    NotPaired,
    NoSubscription,
}

/// Ready-to-send encrypted Web Push request built after re-verifying `(device, sub_id, rev)`.
#[derive(Clone, PartialEq, Eq)]
pub struct PushDispatch {
    pub device: DeviceId,
    pub sub_id: u64,
    pub rev: u64,
    pub endpoint: String,
    /// RFC 8292 `Authorization` header value (`vapid t=..., k=...`). Never log or put in argv.
    pub authorization: Secret,
    /// RFC 8291 + RFC 8188 `aes128gcm` encrypted payload bytes.
    pub encrypted_body: Vec<u8>,
}

impl fmt::Debug for PushDispatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PushDispatch")
            .field("device", &self.device)
            .field("sub_id", &self.sub_id)
            .field("rev", &self.rev)
            .field("endpoint", &"<redacted>")
            .field("authorization", &"<secret>")
            .field("encrypted_body_len", &self.encrypted_body.len())
            .finish()
    }
}

// ---- RFC 4648 §5 base64url (unpadded on encode; strict on decode) ----

const B64URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn b64url_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity((data.len() * 4).div_ceil(3));
    for chunk in data.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64URL_ALPHABET[((triple >> 18) & 0x3f) as usize] as char);
        out.push(B64URL_ALPHABET[((triple >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(B64URL_ALPHABET[((triple >> 6) & 0x3f) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(B64URL_ALPHABET[(triple & 0x3f) as usize] as char);
        }
    }
    out
}

pub fn b64url_decode(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() {
        return None;
    }
    let bytes = s.as_bytes();
    let pad = bytes.iter().rev().take_while(|&&b| b == b'=').count();
    if pad > 2 || (pad > 0 && !bytes.len().is_multiple_of(4)) {
        return None;
    }
    let core = &bytes[..bytes.len() - pad];
    if core.is_empty() || core.len() % 4 == 1 {
        return None;
    }
    let val = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some(u32::from(b - b'A')),
            b'a'..=b'z' => Some(u32::from(b - b'a' + 26)),
            b'0'..=b'9' => Some(u32::from(b - b'0' + 52)),
            b'-' => Some(62),
            b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity((core.len() * 3) / 4);
    for chunk in core.chunks(4) {
        let v0 = val(chunk[0])?;
        let v1 = val(chunk[1])?;
        out.push(((v0 << 2) | (v1 >> 4)) as u8);
        if chunk.len() > 2 {
            let v2 = val(chunk[2])?;
            out.push((((v1 & 0x0f) << 4) | (v2 >> 2)) as u8);
            if chunk.len() > 3 {
                let v3 = val(chunk[3])?;
                out.push((((v2 & 0x03) << 6) | v3) as u8);
            } else if (v2 & 0x03) != 0 {
                return None;
            }
        } else if (v1 & 0x0f) != 0 {
            return None;
        }
    }
    Some(out)
}

// ---- Strict SSRF endpoint validation ----

/// Validates a Web Push endpoint URL and returns its normalized origin (`https://host` or
/// `https://host:port` for non-443 ports).
///
/// Refuses non-HTTPS, > 2,048 bytes, control/whitespace/quote/glob chars, userinfo (`@`),
/// single-label hosts (`localhost`, `metadata`), raw IPv4/IPv6 literals (dotted, hex, integer,
/// bracketed), invalid ports, and local/private DNS suffixes.
pub fn validate_endpoint_origin(endpoint: &str) -> Result<String, &'static str> {
    if endpoint.len() <= "https://".len() || endpoint.len() > PUSH_ENDPOINT_MAX {
        return Err("push endpoint must be a public HTTPS URL");
    }
    if !endpoint.starts_with("https://") {
        return Err("push endpoint must use lowercase https://");
    }
    for &b in endpoint.as_bytes() {
        if b <= 0x20 || b >= 0x7f {
            return Err("push endpoint contains invalid characters");
        }
        if matches!(b, b'"' | b'\\' | b'\'' | b'#' | b'`' | b'{' | b'}' | b'[' | b']') {
            return Err("push endpoint contains forbidden characters");
        }
    }
    let rest = &endpoint["https://".len()..];
    let auth_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..auth_end];
    if authority.is_empty() {
        return Err("push endpoint has empty host");
    }
    if authority.contains(['@', '[', ']']) {
        return Err("push endpoint must not include credentials or bracketed IP literals");
    }

    let (host_raw, port_num) = match authority.split_once(':') {
        Some((h, p)) => {
            if p.contains(':') || p.is_empty() || p.len() > 5 || !p.bytes().all(|b| b.is_ascii_digit()) {
                return Err("push endpoint has invalid port");
            }
            let parsed: u16 = p.parse().ok().filter(|&port| port != 0).ok_or("push endpoint has invalid port")?;
            (h, Some(parsed))
        }
        None => (authority, None),
    };

    if host_raw.is_empty() || host_raw.len() > 253 {
        return Err("push endpoint host is invalid");
    }
    let host = host_raw.to_ascii_lowercase();
    if host.starts_with('.') || host.ends_with('.') || host.contains("..") || !host.contains('.') {
        return Err("push endpoint must name a public domain");
    }

    let mut last_label = "";
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 || label.starts_with('-') || label.ends_with('-') {
            return Err("push endpoint domain label is invalid");
        }
        if !label.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-')) {
            return Err("push endpoint domain label has invalid characters");
        }
        last_label = label;
    }
    // Final TLD label must contain at least one ASCII letter (rejects dotted-quad, integer, octal, and hex IPv4).
    if !last_label.bytes().any(|b| b.is_ascii_lowercase()) {
        return Err("push endpoint must not be a raw IP literal");
    }
    // Defense-in-depth against any raw IPv4 or IPv6 literal.
    if host.parse::<IpAddr>().is_ok() {
        return Err("push endpoint must not be a raw IP literal");
    }
    if host == "localhost" || LOCAL_SUFFIXES.iter().any(|suffix| host.ends_with(suffix)) {
        return Err("push endpoint must not target local or private hostnames");
    }

    match port_num {
        None | Some(443) => Ok(format!("https://{host}")),
        Some(port) => Ok(format!("https://{host}:{port}")),
    }
}

/// Validates subscriber `p256dh` (65-byte uncompressed valid P-256 point) and `auth` (16 bytes).
pub fn validate_subscriber_keys(p256dh_b64: &str, auth_b64: &str) -> Result<([u8; 65], [u8; 16]), &'static str> {
    let p256_raw = b64url_decode(p256dh_b64).ok_or("invalid p256dh base64url")?;
    let auth_raw = b64url_decode(auth_b64).ok_or("invalid auth base64url")?;
    if p256_raw.len() != 65 || p256_raw[0] != 0x04 {
        return Err("p256dh must be a 65-byte uncompressed P-256 point");
    }
    if auth_raw.len() != 16 {
        return Err("auth secret must be 16 bytes");
    }
    PublicKey::from_sec1_bytes(&p256_raw).map_err(|_| "p256dh is not a valid P-256 point")?;
    let mut p256 = [0u8; 65];
    let mut auth = [0u8; 16];
    p256.copy_from_slice(&p256_raw);
    auth.copy_from_slice(&auth_raw);
    Ok((p256, auth))
}

// ---- VAPID (RFC 8292) & aes128gcm (RFC 8291 / RFC 8188) ----

fn validate_vapid_key(key: &VapidKey) -> Option<(SecretKey, [u8; 65])> {
    let priv_raw = b64url_decode(key.private_key.reveal())?;
    let pub_raw = b64url_decode(&key.public_key)?;
    if priv_raw.len() != 32 || pub_raw.len() != 65 || pub_raw[0] != 0x04 {
        return None;
    }
    let secret = SecretKey::from_slice(&priv_raw).ok()?;
    let derived = secret.public_key().to_sec1_point(false);
    let derived_bytes = derived.as_bytes();
    if derived_bytes.len() != 65 || !ct_eq(derived_bytes, &pub_raw) {
        return None;
    }
    let mut pub_arr = [0u8; 65];
    pub_arr.copy_from_slice(&pub_raw);
    Some((secret, pub_arr))
}

fn generate_p256_secret(cx: &mut Cx<'_>) -> SecretKey {
    loop {
        let raw = random_bytes_32(cx);
        if let Ok(secret) = SecretKey::from_slice(&raw) {
            return secret;
        }
    }
}

fn ensure_vapid(cx: &mut Cx<'_>) -> Option<VapidKey> {
    if let Some(existing) = cx.model[Web].push_vapid.get(&()).cloned()
        && validate_vapid_key(&existing).is_some()
    {
        return Some(existing);
    }
    if cx.model[Web].push_vapid.has_unread() {
        return None;
    }
    let secret = generate_p256_secret(cx);
    let priv_bytes = secret.to_bytes();
    let pub_point = secret.public_key().to_sec1_point(false);
    let key = VapidKey { private_key: Secret::new(b64url_encode(priv_bytes.as_slice())), public_key: b64url_encode(pub_point.as_bytes()) };
    cx.model[Web].push_vapid.insert((), key.clone());
    cx.lasts();
    Some(key)
}

fn vapid_unreadable() -> Refusal {
    Refusal::new(ErrorCode::CoreOutdated, "Web Push settings were written by a newer Deckhand.")
}

/// Builds RFC 8292 `Authorization` header value: `vapid t=<es256_jwt>, k=<pub_b64url>`.
pub fn vapid_auth_header(endpoint: &str, now: Wall, vapid: &VapidKey) -> Result<Secret, &'static str> {
    let origin = validate_endpoint_origin(endpoint)?;
    let (secret, pub_bytes) = validate_vapid_key(vapid).ok_or("invalid VAPID keypair")?;
    let now_secs = now.ms().div_euclid(1000);
    let exp = now_secs.saturating_add(PUSH_JWT_TTL_SECS);
    let header_json = r#"{"typ":"JWT","alg":"ES256"}"#;
    let payload_json = serde_json::json!({
        "aud": origin,
        "exp": exp,
        "sub": PUSH_VAPID_SUBJECT,
    })
    .to_string();
    let signing_input = format!("{}.{}", b64url_encode(header_json.as_bytes()), b64url_encode(payload_json.as_bytes()));
    let signing_key = SigningKey::from(&secret);
    let sig: Signature = signing_key.sign(signing_input.as_bytes());
    let sig_b64 = b64url_encode(sig.to_bytes().as_slice());
    let pub_b64 = b64url_encode(&pub_bytes);
    Ok(Secret::new(format!("vapid t={signing_input}.{sig_b64}, k={pub_b64}")))
}

fn p256_ecdh_x(secret: &SecretKey, peer: &PublicKey) -> Result<[u8; 32], &'static str> {
    let shared_proj = ProjectivePoint::from(*peer.as_affine()) * secret.to_nonzero_scalar().as_ref();
    let shared_pub = PublicKey::from_affine(shared_proj.to_affine()).map_err(|_| "invalid ecdh shared point")?;
    let sec1 = shared_pub.to_sec1_point(true);
    let bytes = sec1.as_bytes();
    if bytes.len() != 33 {
        return Err("unexpected ecdh point length");
    }
    let mut x = [0u8; 32];
    x.copy_from_slice(&bytes[1..33]);
    Ok(x)
}

/// Encrypts `plaintext` with RFC 8291 + RFC 8188 `aes128gcm` content coding using deterministic
/// or fresh ephemeral P-256 private scalar and 16-byte salt.
pub fn encrypt_aes128gcm(ua_pub_bytes: &[u8; 65], auth_secret: &[u8; 16], plaintext: &[u8], as_priv_bytes: &[u8; 32], salt: &[u8; 16]) -> Result<Vec<u8>, &'static str> {
    if ua_pub_bytes[0] != 0x04 || plaintext.len() > PUSH_PLAINTEXT_MAX {
        return Err("invalid push encryption input");
    }
    let ua_pub = PublicKey::from_sec1_bytes(ua_pub_bytes).map_err(|_| "invalid subscriber public key")?;
    let as_secret = SecretKey::from_slice(as_priv_bytes).map_err(|_| "invalid ephemeral secret key")?;
    let as_pub_point = as_secret.public_key().to_sec1_point(false);
    let as_pub_bytes = as_pub_point.as_bytes();
    if as_pub_bytes.len() != 65 {
        return Err("unexpected ephemeral public key length");
    }

    let shared_x = p256_ecdh_x(&as_secret, &ua_pub)?;

    // RFC 8291 §3.3: IKM = HKDF-SHA-256(salt=auth_secret, ikm=ecdh_secret,
    // info="WebPush: info\x00" || ua_pub || as_pub, L=32)
    let mut key_info = [0u8; 14 + 65 + 65];
    key_info[0..14].copy_from_slice(b"WebPush: info\x00");
    key_info[14..79].copy_from_slice(ua_pub_bytes);
    key_info[79..144].copy_from_slice(as_pub_bytes);
    let hk_ikm = Hkdf::<Hasher>::new(Some(auth_secret), &shared_x);
    let mut ikm = [0u8; 32];
    hk_ikm.expand(&key_info, &mut ikm).map_err(|_| "hkdf ikm expand failed")?;

    // RFC 8291 §3.4 / RFC 8188 §2.2-2.3: PRK = HKDF-Extract(salt, IKM), then CEK (16) and NONCE (12).
    let hk_prk = Hkdf::<Hasher>::new(Some(salt), &ikm);
    let mut cek = [0u8; 16];
    let mut nonce = [0u8; 12];
    hk_prk.expand(b"Content-Encoding: aes128gcm\x00", &mut cek).map_err(|_| "hkdf cek expand failed")?;
    hk_prk.expand(b"Content-Encoding: nonce\x00", &mut nonce).map_err(|_| "hkdf nonce expand failed")?;

    // RFC 8188 §2: plaintext || 0x02 (final record delimiter).
    let mut buf = Vec::with_capacity(plaintext.len() + 1 + 16);
    buf.extend_from_slice(plaintext);
    buf.push(0x02);
    let cipher = Aes128Gcm::new_from_slice(&cek).map_err(|_| "aes128gcm init failed")?;
    let tag = cipher.encrypt_inout_detached((&nonce).into(), b"", buf.as_mut_slice().into()).map_err(|_| "aes128gcm encrypt failed")?;
    buf.extend_from_slice(tag.as_slice());

    // Header (86 bytes): salt(16) || rs(4 BE = 4096) || idlen(1 = 65) || as_pub(65)
    let mut out = Vec::with_capacity(86 + buf.len());
    out.extend_from_slice(salt);
    out.extend_from_slice(&PUSH_RECORD_SIZE.to_be_bytes());
    out.push(65u8);
    out.extend_from_slice(as_pub_bytes);
    out.extend_from_slice(&buf);
    Ok(out)
}

// ---- Front-door HTTP/serve helpers ----

/// `GET /api/push/config` (caller must have already verified BOTH cookie + page key).
pub fn push_config_for(cx: &mut Cx<'_>, device: &DeviceId) -> Result<PushConfig, Refusal> {
    let vapid = ensure_vapid(cx).ok_or_else(vapid_unreadable)?;
    let count = cx.model[Web].push_subs.iter().filter(|(_, sub)| sub.device == *device).count();
    Ok(PushConfig { vapid_public_key: vapid.public_key, subscribed: count > 0, count })
}

/// `POST /api/push/subscribe` (caller must have verified BOTH cookie + page key + Origin).
///
/// Validates endpoint (SSRF guard) and subscriber keys, lazily creates the VAPID keypair in the
/// same durable commit, deduplicates/transfers by endpoint while bumping the subscription's
/// monotonic `rev`, and enforces per-device (4) and global (16) caps.
pub fn push_subscribe(cx: &mut Cx<'_>, device: &DeviceId, endpoint: &str, p256dh_b64: &str, auth_b64: &str) -> Result<SubscribeOutcome, Refusal> {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    if !is_device_live(cx.model, device, now) {
        return Ok(SubscribeOutcome::NotPaired);
    }
    if let Err(why) = validate_endpoint_origin(endpoint) {
        return Ok(SubscribeOutcome::Invalid(why));
    }
    if let Err(why) = validate_subscriber_keys(p256dh_b64, auth_b64) {
        return Ok(SubscribeOutcome::Invalid(why));
    }

    let existing = cx.model[Web].push_subs.iter().find(|(_, sub)| sub.endpoint == endpoint).map(|(id, sub)| (*id, sub.clone()));
    let dev_count = cx.model[Web].push_subs.iter().filter(|(_, sub)| sub.device == *device).count();
    let total_count = cx.model[Web].push_subs.len() + cx.model[Web].push_subs.unread().count();

    let (id, rev) = if let Some((existing_id, existing_sub)) = existing {
        if existing_sub.device != *device && dev_count >= PUSH_PER_DEVICE_MAX {
            return Ok(SubscribeOutcome::TooManyForDevice);
        }
        ensure_vapid(cx).ok_or_else(vapid_unreadable)?;
        let new_rev = next_rev(cx);
        cx.model[Web]
            .push_subs
            .insert(existing_id, PushSubscription { device: device.clone(), endpoint: endpoint.to_string(), p256dh: p256dh_b64.to_string(), auth: Secret::new(auth_b64), created: now, rev: new_rev });
        (existing_id, new_rev)
    } else {
        if dev_count >= PUSH_PER_DEVICE_MAX {
            return Ok(SubscribeOutcome::TooManyForDevice);
        }
        if total_count >= PUSH_SUBS_MAX {
            return Ok(SubscribeOutcome::TooManyTotal);
        }
        ensure_vapid(cx).ok_or_else(vapid_unreadable)?;
        let (new_id, new_rev) = next_id_and_rev(cx);
        cx.model[Web]
            .push_subs
            .insert(new_id, PushSubscription { device: device.clone(), endpoint: endpoint.to_string(), p256dh: p256dh_b64.to_string(), auth: Secret::new(auth_b64), created: now, rev: new_rev });
        (new_id, new_rev)
    };

    cx.lasts();
    let count = cx.model[Web].push_subs.iter().filter(|(_, sub)| sub.device == *device).count();
    Ok(SubscribeOutcome::Subscribed { id, rev, count })
}

/// `POST /api/push/unsubscribe`: removes matching endpoint (or ALL subscriptions owned by `device`
/// when `endpoint` is `None` or `Some("")`). Never removes another device's subscriptions.
pub fn push_unsubscribe(cx: &mut Cx<'_>, device: &DeviceId, endpoint: Option<&str>) -> Result<UnsubscribeOutcome, Refusal> {
    let target = endpoint.filter(|ep| !ep.is_empty());
    let removed_ids = cx.model[Web].push_subs.remove_each(|_, sub| sub.device == *device && target.is_none_or(|ep| sub.endpoint == ep));
    let removed = removed_ids.len();
    if removed > 0 {
        drop_queued(cx, |job| removed_ids.contains(&job.sub_id));
        cx.lasts();
    }
    let remaining = cx.model[Web].push_subs.iter().filter(|(_, sub)| sub.device == *device).count();
    Ok(UnsubscribeOutcome { removed, remaining })
}

/// `POST /api/push/test`: enqueues a test push targeting ONLY `device`'s subscriptions.
pub fn push_test(cx: &mut Cx<'_>, device: &DeviceId) -> Result<TestPushOutcome, Refusal> {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    if !is_device_live(cx.model, device, now) {
        return Ok(TestPushOutcome::NotPaired);
    }
    let payload = PushPayload::new("Deckhand", "Push notifications are active", "deckhand-test", "/#deck");
    let queued = enqueue_payload(cx, payload, Some(device));
    if queued == 0 { Ok(TestPushOutcome::NoSubscription) } else { Ok(TestPushOutcome::Queued(queued)) }
}

/// Removes all subscriptions and queued jobs owned by `device` (called on revoke/unpair/expiry).
pub(super) fn push_revoke_device(cx: &mut Cx<'_>, device: &DeviceId) -> usize {
    let removed_ids = cx.model[Web].push_subs.remove_each(|_, sub| sub.device == *device);
    drop_queued(cx, |job| job.device == *device || removed_ids.contains(&job.sub_id));
    removed_ids.len()
}

/// On startup (when the device table loaded cleanly with no unreadable rows), prunes orphaned
/// subscriptions whose device is no longer paired. On partial device-store recovery
/// (`devices.has_unread()`), retains uncertain subscriptions without sending!
pub(super) fn push_prune_orphans_if_clean(cx: &mut Cx<'_>) -> usize {
    if cx.model[Web].devices.has_unread() {
        return 0;
    }
    let paired: BTreeSet<DeviceId> = cx.model[Web].devices.iter().map(|(id, _)| id.clone()).collect();
    let removed_ids = cx.model[Web].push_subs.remove_each(|_, sub| !paired.contains(&sub.device));
    if !removed_ids.is_empty() {
        drop_queued(cx, |job| removed_ids.contains(&job.sub_id));
    }
    removed_ids.len()
}

// ---- Notification preference filtering & target routing ----

/// Computes `(tag, url)` for a tapped push notification:
/// session target first (`/#s/<session>`), jobs home second (`/#`), otherwise Deck (`/#deck`).
pub fn push_target(notice: &Notice) -> (String, String) {
    if let Some(session) = notice.session {
        return (format!("deckhand-s-{session}"), format!("/#s/{session}"));
    }
    if notice.job.is_some() || notice.kind == NoticeKind::Job {
        return ("deckhand-jobs".to_string(), "/#".to_string());
    }
    ("deckhand-deck".to_string(), "/#deck".to_string())
}

/// Evaluates notification preferences and enqueues Web Push deliveries for `notice`.
/// Follows `Settings::notifies(kind).system` (NOT `bell` contents): suppresses repeats,
/// successful job notices (`JobEnd::Finished`), `NotifyWhen::Never`, and `NotifyWhen::Background`
/// while the local native window is attached and active; still sends eligible notices even when
/// `bell == false` or the notice was not collected in the bell.
pub fn notify_push(cx: &mut Cx<'_>, notice: &Notice, again: bool) -> usize {
    on_notice(cx, notice, again)
}

pub(super) fn on_notice(cx: &mut Cx<'_>, notice: &Notice, again: bool) -> usize {
    if !is_on(cx.model) || cx.model[Web].push_subs.is_empty() {
        return 0;
    }
    if again {
        return 0;
    }
    if notice.kind == NoticeKind::Job && notice.ended == Some(JobEnd::Finished) {
        return 0;
    }
    let pref = cx.model[Settings].notifies(notice.kind);
    match pref.system {
        NotifyWhen::Never => return 0,
        NotifyWhen::Background if is_window_active(cx.model) => return 0,
        NotifyWhen::Background | NotifyWhen::Always => {}
    }

    let title_text = notice.title.told();
    let title = if title_text.trim().is_empty() { "Deckhand" } else { title_text };
    let label = notice_label(notice);
    let body = match notice.summary.as_ref().map(|w| w.told().trim()).filter(|s| !s.is_empty()) {
        Some(summary) if notice.job.is_some() || notice.kind == NoticeKind::Job => format!("{label} — {summary}"),
        Some(summary) => summary.to_string(),
        None => label.to_string(),
    };
    let (tag, url) = push_target(notice);
    let payload = PushPayload::new(title, &body, &tag, &url);
    enqueue_payload(cx, payload, None)
}

fn notice_label(notice: &Notice) -> &'static str {
    match notice.kind {
        NoticeKind::Finished => "Finished",
        NoticeKind::Waiting => "Waiting for you",
        NoticeKind::Error => "Error",
        NoticeKind::Exited => "Exited",
        NoticeKind::Job => match notice.ended {
            Some(JobEnd::NeedsUser) => "Job needs you",
            Some(JobEnd::Failed) => "Job failed",
            Some(JobEnd::Finished) | None => "Job",
        },
        NoticeKind::Service => "Service",
        NoticeKind::Plugin => "Plugin",
        NoticeKind::Agent => "Agent",
    }
}

fn enqueue_payload(cx: &mut Cx<'_>, payload: PushPayload, only_device: Option<&DeviceId>) -> usize {
    let now = cx.now().wall;
    if cx.model[Web].push_subs.is_empty() {
        return 0;
    }
    let targets: Vec<(DeviceId, u64, u64)> = cx.model[Web]
        .push_subs
        .iter()
        .filter(|(_, sub)| only_device.is_none_or(|d| sub.device == *d))
        // Retain uncertain subscriptions on partial device-store recovery, but NEVER send to them.
        .filter(|(_, sub)| is_device_live(cx.model, &sub.device, now))
        .map(|(id, sub)| (sub.device.clone(), *id, sub.rev))
        .collect();
    if targets.is_empty() {
        return 0;
    }
    // If the persisted VAPID row is unreadable (`Kept::unread`), skip push delivery cleanly
    // without touching `push_vapid` so the originating notice unit never rolls back.
    if ensure_vapid(cx).is_none() {
        return 0;
    }
    let mut queue = cx.model[Web].push_queue.get(&()).cloned().unwrap_or_default();
    let mut queued = 0usize;
    for (device, sub_id, rev) in targets {
        while queue.items.len() >= PUSH_QUEUE_MAX {
            queue.items.pop_front();
        }
        queue.items.push_back(PushJobRef { device, sub_id, rev, payload: payload.clone() });
        queued += 1;
    }
    cx.model[Web].push_queue.insert((), queue);
    if queued > 0 {
        cx.tell(News::PushQueued);
    }
    queued
}

/// Number of push jobs currently queued.
pub fn push_queue_len(model: &Model) -> usize {
    model[Web].push_queue.get(&()).map_or(0, |q| q.items.len())
}

/// Pops the next valid queued push job, re-verifying `(device, sub_id, rev)` and device liveness
/// right before dispatch, and builds the RFC 8292 Authorization header + RFC 8291 `aes128gcm` body.
/// Stale jobs (revoked, expired, unsubscribed, renewed, or transferred) are skipped cleanly.
pub fn push_take_dispatch(cx: &mut Cx<'_>) -> Option<PushDispatch> {
    let now = cx.now().wall;
    cx.model[Web].last_wall.insert((), now);
    if !is_on(cx.model) {
        return None;
    }
    let mut queue = cx.model[Web].push_queue.get(&()).cloned().unwrap_or_default();
    let mut chosen = None;
    while let Some(job) = queue.items.pop_front() {
        if !is_device_live(cx.model, &job.device, now) {
            continue;
        }
        let Some(sub) = cx.model[Web].push_subs.get(&job.sub_id) else {
            continue;
        };
        if sub.device != job.device || sub.rev != job.rev {
            continue;
        }
        chosen = Some((job, sub.clone()));
        break;
    }
    cx.model[Web].push_queue.insert((), queue);

    let (job, sub) = chosen?;
    let vapid = cx.model[Web].push_vapid.get(&()).cloned()?;
    let (ua_pub, auth_secret) = validate_subscriber_keys(&sub.p256dh, sub.auth.reveal()).ok()?;
    let authorization = vapid_auth_header(&sub.endpoint, now, &vapid).ok()?;
    let as_secret = generate_p256_secret(cx);
    let as_priv: [u8; 32] = as_secret.to_bytes().into();
    let salt_raw = random_bytes_32(cx);
    let mut salt = [0u8; 16];
    salt.copy_from_slice(&salt_raw[..16]);
    let plaintext = job.payload.to_json();
    let encrypted_body = encrypt_aes128gcm(&ua_pub, &auth_secret, plaintext.as_bytes(), &as_priv, &salt).ok()?;

    Some(PushDispatch { device: job.device, sub_id: job.sub_id, rev: job.rev, endpoint: sub.endpoint, authorization, encrypted_body })
}

/// Records the HTTP status from a push service delivery attempt.
/// HTTP 404 or 410 prunes the subscription ONLY if its current revision still matches `rev`
/// (preventing a stale 410 from deleting a renewed or transferred subscription).
/// Returns `true` if a subscription was pruned.
pub fn push_delivery_result(cx: &mut Cx<'_>, sub_id: u64, rev: u64, status: u16) -> bool {
    if status != 404 && status != 410 {
        return false;
    }
    let matches_rev = cx.model[Web].push_subs.get(&sub_id).is_some_and(|sub| sub.rev == rev);
    if !matches_rev {
        return false;
    }
    cx.model[Web].push_subs.remove(&sub_id);
    drop_queued(cx, |job| job.sub_id == sub_id && job.rev == rev);
    cx.lasts();
    true
}

fn drop_queued(cx: &mut Cx<'_>, remove_if: impl Fn(&PushJobRef) -> bool) {
    if let Some(mut queue) = cx.model[Web].push_queue.get(&()).cloned() {
        let before = queue.items.len();
        queue.items.retain(|job| !remove_if(job));
        if queue.items.len() != before {
            cx.model[Web].push_queue.insert((), queue);
        }
    }
}

fn current_seq(model: &Model) -> PushSeq {
    let stored = model[Web].push_seq.get(&()).cloned().unwrap_or_default();
    let max_id = model[Web].push_subs.iter().map(|(id, _)| *id).max().unwrap_or(0);
    let max_rev = model[Web].push_subs.iter().map(|(_, sub)| sub.rev).max().unwrap_or(0);
    PushSeq { next_id: stored.next_id.max(max_id), next_rev: stored.next_rev.max(max_rev) }
}

fn next_rev(cx: &mut Cx<'_>) -> u64 {
    let mut seq = current_seq(cx.model);
    seq.next_rev += 1;
    let rev = seq.next_rev;
    cx.model[Web].push_seq.insert((), seq);
    rev
}

fn next_id_and_rev(cx: &mut Cx<'_>) -> (u64, u64) {
    let mut seq = current_seq(cx.model);
    seq.next_id += 1;
    seq.next_rev += 1;
    let out = (seq.next_id, seq.next_rev);
    cx.model[Web].push_seq.insert((), seq);
    out
}

fn cut_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let keep = max_bytes.saturating_sub('…'.len_utf8());
    format!("{}…", text[..text.floor_char_boundary(keep)].trim_end())
}

pub(super) fn check_push(model: &Model) {
    let web = &model[Web];
    if let Some(vapid) = web.push_vapid.get(&()) {
        assert!(validate_vapid_key(vapid).is_some(), "stored VAPID keypair is invalid");
    }
    let total = web.push_subs.len() + web.push_subs.unread().count();
    assert!(total <= PUSH_SUBS_MAX, "push subscriptions ({total}) exceed PUSH_SUBS_MAX ({PUSH_SUBS_MAX})");
    let seq = web.push_seq.get(&()).cloned().unwrap_or_default();
    let mut per_device: BTreeMap<&DeviceId, usize> = BTreeMap::new();
    let mut endpoints: BTreeSet<&str> = BTreeSet::new();
    for (id, sub) in web.push_subs.iter() {
        assert!(validate_endpoint_origin(&sub.endpoint).is_ok(), "stored push subscription {id} has invalid endpoint");
        assert!(validate_subscriber_keys(&sub.p256dh, sub.auth.reveal()).is_ok(), "stored push subscription {id} has invalid keys");
        assert!(sub.rev >= 1, "push subscription {id} must have rev >= 1");
        assert!(*id <= seq.next_id && sub.rev <= seq.next_rev, "push subscription {id} exceeds push_seq counters");
        assert!(endpoints.insert(&sub.endpoint), "duplicate push endpoint stored");
        let n = per_device.entry(&sub.device).or_insert(0);
        *n += 1;
        assert!(*n <= PUSH_PER_DEVICE_MAX, "device {} has {n} push subscriptions (limit {PUSH_PER_DEVICE_MAX})", sub.device);
    }
    if let Some(queue) = web.push_queue.get(&()) {
        assert!(queue.items.len() <= PUSH_QUEUE_MAX, "push queue ({}) exceeds PUSH_QUEUE_MAX ({PUSH_QUEUE_MAX})", queue.items.len());
    }
}

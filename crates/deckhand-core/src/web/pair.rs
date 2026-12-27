//! One-time pairing codes: unbiased generation, normalization, constant-time redemption,
//! 5-strike voiding, replacement, and 32-device full consumption.

use std::{fmt, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    error::Refusal,
    id::DeviceId,
    text::{Line, Secret, Wall},
};

use super::{
    News, Web,
    devices::{DEVICES_MAX, PairedDevice, clean_device_name, ct_eq, random_bytes_32, sha256_secret},
    is_on,
};
use crate::{engine::Cx, model::Model};

/// Unambiguous pairing code alphabet (31 characters: omits `I`, `L`, `O`, `0`, `1`).
pub const CODE_ALPHABET: &[u8] = b"ABCDEFGHJKMNPQRSTUVWXYZ23456789";
/// Length of a normalized pairing code.
pub const CODE_LEN: usize = 8;
/// Pairing code validity window (2 minutes).
pub const CODE_LIFE: Duration = Duration::from_secs(120);
const CODE_LIFE_MS: i64 = 120 * 1000;
/// Number of wrong tries before the active pairing code is voided.
pub const CODE_TRIES_MAX: u8 = 5;

/// In-memory active one-time pairing code. Never stored on disk; never printed in `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub(super) struct ActiveCode {
    pub(super) code: [u8; CODE_LEN],
    pub(super) until: Wall,
    pub(super) mono_until: Moment,
    pub(super) tries: u8,
}

impl fmt::Debug for ActiveCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ActiveCode").field("code", &"<secret>").field("until", &self.until).field("tries", &self.tries).finish()
    }
}

/// Credentials returned to the browser ONLY after the pairing unit commits durably.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedCredentials {
    pub device: DeviceId,
    pub name: Line,
    /// Independent 256-bit cookie secret (64 lowercase hex digits).
    pub cookie: Secret,
    /// Independent 256-bit page-storage key (64 lowercase hex digits).
    pub key: Secret,
}

/// Outcome of attempting to redeem a pairing code via `POST /api/pair`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairOutcome {
    /// Pairing succeeded and durable storage committed.
    Paired(PairedCredentials),
    /// Code did not match the active code (a strike was counted; 5th strike voids the code).
    Wrong,
    /// No active code is open (none issued, already used, expired, voided, or Web access is off).
    NoCode,
    /// Valid code matched and was consumed, but the 32-device table is full.
    Full,
}

/// Normalizes a user-typed pairing code: drops ASCII spaces and dashes, uppercases ASCII letters,
/// and verifies exact length (`CODE_LEN`) and membership in `CODE_ALPHABET`.
pub fn normalize_code(typed: &str) -> Option<[u8; CODE_LEN]> {
    let mut out = [0u8; CODE_LEN];
    let mut len = 0usize;
    for &b in typed.as_bytes() {
        let ch = match b {
            b'-' | b' ' => continue,
            b'a'..=b'z' => b - 32,
            _ => b,
        };
        if len >= CODE_LEN || !CODE_ALPHABET.contains(&ch) {
            return None;
        }
        out[len] = ch;
        len += 1;
    }
    (len == CODE_LEN).then_some(out)
}

/// Formats an 8-character code as `ABCD-EFGH`.
pub fn format_code(code: &[u8; CODE_LEN]) -> String {
    let s = std::str::from_utf8(code).expect("CODE_ALPHABET is ASCII");
    format!("{}-{}", &s[..4], &s[4..])
}

/// Opens a fresh pairing code (replacing any existing code and resetting tries to 0).
pub(super) fn open_code(cx: &mut Cx<'_>) -> ([u8; CODE_LEN], Wall) {
    let n = CODE_ALPHABET.len();
    let limit = 256 - (256 % n); // rejection sampling: every character equally likely
    let mut code = [0u8; CODE_LEN];
    let mut idx = 0usize;
    while idx < CODE_LEN {
        let raw = random_bytes_32(cx);
        for b in raw {
            if (b as usize) < limit && idx < CODE_LEN {
                code[idx] = CODE_ALPHABET[(b as usize) % n];
                idx += 1;
            }
        }
    }
    let now = cx.now();
    let until = Wall::at(now.wall.ms().saturating_add(CODE_LIFE_MS));
    let mono_until = now.mono.after(CODE_LIFE);
    cx.model[Web].code.insert((), ActiveCode { code, until, mono_until, tries: 0 });
    (code, until)
}

/// Expiry deadline of the currently active code (if open and not voided).
pub(super) fn active_until(model: &Model) -> Option<Wall> {
    let active = model[Web].code.get(&())?;
    (active.tries < CODE_TRIES_MAX).then_some(active.until)
}

/// Clears the active code if it has expired by monotonic or wall clock.
pub(super) fn expire_active_code(cx: &mut Cx<'_>) {
    let now = cx.now();
    let expired = cx.model[Web].code.get(&()).is_some_and(|active| now.mono > active.mono_until || now.wall > active.until || active.tries >= CODE_TRIES_MAX);
    if expired {
        cx.model[Web].code.remove(&());
    }
}

/// Attempts to redeem a pairing code for a browser calling itself `name`.
///
/// Must be run inside `Core::try_unit` (or `Desk::tries`) so that `PairOutcome::Paired` is ONLY
/// returned to the caller after durable commit succeeds; a failed store commit rolls back the
/// device and returns `Err(DiskFull)`.
pub fn pair_redeem(cx: &mut Cx<'_>, typed_code: &str, name: &str) -> Result<PairOutcome, Refusal> {
    let now = cx.now();
    cx.model[Web].last_wall.insert((), now.wall);
    if !is_on(cx.model) {
        cx.model[Web].code.remove(&());
        return Ok(PairOutcome::NoCode);
    }

    let Some(active) = cx.model[Web].code.get(&()).cloned() else {
        return Ok(PairOutcome::NoCode);
    };
    if now.mono > active.mono_until || now.wall > active.until || active.tries >= CODE_TRIES_MAX {
        cx.model[Web].code.remove(&());
        return Ok(PairOutcome::NoCode);
    }

    let got = normalize_code(typed_code);
    let right = got.is_some_and(|candidate| ct_eq(&candidate, &active.code));
    if !right {
        let tries = active.tries + 1;
        if tries >= CODE_TRIES_MAX {
            cx.model[Web].code.remove(&());
        } else {
            cx.model[Web].code.insert((), ActiveCode { tries, ..active });
        }
        return Ok(PairOutcome::Wrong);
    }

    // Single-use: consume the valid code even if the device table is full!
    cx.model[Web].code.remove(&());

    let total_devices = cx.model[Web].devices.len() + cx.model[Web].devices.unread().count();
    if total_devices >= DEVICES_MAX {
        return Ok(PairOutcome::Full);
    }

    let cookie = cx.random_secret();
    let mut key = cx.random_secret();
    while ct_eq(cookie.reveal().as_bytes(), key.reveal().as_bytes()) {
        key = cx.random_secret();
    }

    let device = allocate_device_id(cx);
    let cleaned_name = clean_device_name(name);
    let record = PairedDevice { name: cleaned_name.clone(), cookie_hash: sha256_secret(&cookie), key_hash: sha256_secret(&key), paired: now.wall, last_seen: now.wall };
    cx.model[Web].devices.insert(device.clone(), record);
    if cx.model[Web].last_sweep.get(&()).is_none() {
        cx.model[Web].last_sweep.insert((), now.mono);
    }
    cx.lasts();
    cx.tell(News::Paired(device.clone()));
    Ok(PairOutcome::Paired(PairedCredentials { device, name: cleaned_name, cookie, key }))
}

fn allocate_device_id(cx: &mut Cx<'_>) -> DeviceId {
    loop {
        let nonce = cx.nonce();
        let id = DeviceId::named(&nonce[..12]).expect("12 lowercase hex digits are a valid DeviceId");
        if cx.model[Web].devices.find(&id).is_none() {
            return id;
        }
    }
}

pub(super) fn check_code(model: &Model) {
    if let Some(active) = model[Web].code.get(&()) {
        assert!(is_on(model), "an active pairing code cannot exist while Web access is off");
        assert!(active.tries < CODE_TRIES_MAX, "pairing code with {} tries must be voided", active.tries);
        assert!(active.code.iter().all(|b| CODE_ALPHABET.contains(b)), "pairing code contains character outside CODE_ALPHABET");
    }
}

//! Stored machine records, identities, target/name validation, and reconnect backoff.

use std::{fmt, str::FromStr, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::MachineId,
    text::{Line, unseen},
    view::MachineState,
};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

/// Maximum UTF-8 byte length of a machine's display name (v1 parity).
pub const NAME_BYTES_MAX: usize = 64;
/// Maximum byte length of an SSH target address (v1 parity).
pub const TARGET_BYTES_MAX: usize = 255;
/// Maximum number of paired machines stored in one core.
pub const MACHINES_MAX: usize = 64;
/// Maximum number of candidate network addresses stored per paired machine.
pub const ADDRESSES_MAX: usize = 16;
/// Backoff bounds for offline retries: 1 s doubling up to 60 s, resetting after 60 s up.
pub const BACKOFF_MIN: Duration = Duration::from_secs(1);
pub const BACKOFF_MAX: Duration = Duration::from_secs(60);
pub const UP_RESET: Duration = Duration::from_secs(60);

const PART_ERROR: &str = "Type both sides of user@host, like me@nuc.local";
const PORT_ERROR: &str = "To use another port, add a Host entry to ~/.ssh/config and type its name here.";

/// An Ed25519 public key (32 bytes), serialized as 64 lowercase hex digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PublicKey(pub [u8; 32]);

impl PublicKey {
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}
impl fmt::Display for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for byte in self.0 {
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}
impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl FromStr for PublicKey {
    type Err = &'static str;
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let digits = text.as_bytes();
        if digits.len() != 64 || !digits.iter().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err("a public key is 64 lower-case hex digits");
        }
        let mut out = [0u8; 32];
        for (byte, pair) in out.iter_mut().zip(digits.as_chunks::<2>().0) {
            let d = |b: u8| if b <= b'9' { b - b'0' } else { b - b'a' + 10 };
            *byte = (d(pair[0]) << 4) | d(pair[1]);
        }
        Ok(Self(out))
    }
}
impl Serialize for PublicKey {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}
impl<'de> Deserialize<'de> for PublicKey {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        String::deserialize(deserializer)?.parse().map_err(D::Error::custom)
    }
}

/// An Ed25519 private key in memory. Never serialized, never shown in any view, log, error, or `Debug`.
#[derive(Clone, PartialEq, Eq)]
pub struct PrivateKey([u8; 32]);

impl PrivateKey {
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }
    /// Raw bytes for signing or TLS handshake setup only. Never log or display.
    pub fn reveal(&self) -> &[u8; 32] {
        &self.0
    }
}
impl fmt::Debug for PrivateKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PrivateKey(<redacted>)")
    }
}
impl Drop for PrivateKey {
    fn drop(&mut self) {
        self.0.fill(0);
        std::hint::black_box(&self.0);
    }
}

/// Global stored settings for the machines domain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineSettings {
    /// On by default: whether this machine connects to paired machines.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Off by default: whether this machine accepts connections from paired machines.
    #[serde(default)]
    pub reachable: bool,
}
impl Default for MachineSettings {
    fn default() -> Self {
        Self { enabled: true, reachable: false }
    }
}

/// Durable monotonic counters for pairing attempt tokens and removal ordering across restarts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MachineCounters {
    #[serde(default)]
    pub pair_attempt: u64,
    #[serde(default)]
    pub removal_clock: u64,
}
/// Truncates `s` to at most `max` UTF-8 bytes without splitting a scalar value.
pub fn cut_utf8(s: &str, max: usize) -> &str {
    &s[..s.floor_char_boundary(max.min(s.len()))]
}

fn default_true() -> bool {
    true
}

/// How this machine was paired.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PairedHow {
    /// Paired over SSH using the user's target (`user@host` or `~/.ssh/config` alias).
    Ssh { target: Line },
    /// Paired directly by key exchange (tests or responder side).
    Direct,
}
impl PairedHow {
    pub fn target(&self) -> Option<&Line> {
        match self {
            Self::Ssh { target } => Some(target),
            Self::Direct => None,
        }
    }
}

/// Durable update state slot for R8 (stored inside `Record` so an update survives restarts).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateProgress {
    pub version: Line,
    #[serde(default = "empty_line")]
    pub stage: Line,
}

/// One stored record per paired machine identity (keyed by `MachineId`, never by name or address).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub machine: MachineId,
    pub public_key: PublicKey,
    pub name: Line,
    pub how: PairedHow,
    #[serde(default)]
    pub addresses: Vec<Line>,
    #[serde(default = "empty_line")]
    pub os: Line,
    #[serde(default = "empty_line")]
    pub arch: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Line>,
    #[serde(default)]
    pub managed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runs_without_login: Option<bool>,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateProgress>,
}
fn empty_line() -> Line {
    Line::new("").expect("empty is a valid line")
}

impl Record {
    /// Checks all record-level invariants.
    pub fn check(&self, key: MachineId, self_id: MachineId) {
        assert_eq!(self.machine, key, "record key must match its identity");
        assert_ne!(self.machine, self_id, "a machine must never store itself as paired");
        assert!(!self.name.as_str().trim().is_empty(), "a paired machine must have a non-empty name");
        assert!(self.name.as_str().len() <= NAME_BYTES_MAX, "machine name exceeds {NAME_BYTES_MAX} bytes");
        assert!(self.addresses.len() <= ADDRESSES_MAX, "too many candidate addresses");
        if !self.os.as_str().is_empty() {
            assert!(is_known_os(self.os.as_str()), "unvalidated os stored: {}", self.os);
        }
        if !self.arch.as_str().is_empty() {
            assert!(is_known_arch(self.arch.as_str()), "unvalidated arch stored: {}", self.arch);
        }
    }
}

/// Exponential backoff for offline retries (1 s -> 2 -> 4 -> 8 -> 16 -> 32 -> 60 s), resetting after 60 s up.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Backoff {
    next_delay: Option<Duration>,
    up_since: Option<Moment>,
}
impl Backoff {
    /// Records that the link came up at `now`.
    pub fn up(&mut self, now: Moment) {
        self.up_since = Some(now);
    }
    /// Records that the link dropped or an attempt failed at `now`, returning how long to wait before retrying.
    pub fn down(&mut self, now: Moment) -> Duration {
        if self.up_since.is_some_and(|since| now.since(since) >= UP_RESET) {
            self.next_delay = None;
        }
        self.up_since = None;
        let wait = self.next_delay.unwrap_or(BACKOFF_MIN);
        self.next_delay = Some((wait * 2).min(BACKOFF_MAX));
        wait
    }
    /// Resets the backoff immediately (e.g. user clicked Connect or edited the machine).
    pub fn reset(&mut self) {
        self.next_delay = None;
        self.up_since = None;
    }
}

/// Whether this status waits for user intervention and must NEVER auto-retry on a timer.
pub const fn waits_for_user(state: MachineState) -> bool {
    matches!(state, MachineState::NeedsLogin | MachineState::Refused | MachineState::Unsupported)
}

/// Whether `os` is a known supported platform from `deckhand_release::Target::HERE` (`macos` | `linux`).
pub fn is_known_os(os: &str) -> bool {
    matches!(os, "macos" | "linux")
}
/// Whether `arch` is a known supported architecture from `deckhand_release::Target::HERE` (`arm64` | `x86_64`).
pub fn is_known_arch(arch: &str) -> bool {
    matches!(arch, "arm64" | "x86_64")
}
/// Accepts `(os, arch)` from an untrusted peer only when both are known allowlisted values; else keeps the old values.
pub fn clean_os_arch(os: &str, arch: &str, old_os: &Line, old_arch: &Line) -> (Line, Line) {
    if is_known_os(os) && is_known_arch(arch) { (Line::new(os).expect("known os"), Line::new(arch).expect("known arch")) } else { (old_os.clone(), old_arch.clone()) }
}

/// Cleans what a user pasted as an SSH target: trims whitespace, drops a leading `ssh ` or `ssh://` (and trailing `/`).
pub fn clean_target(raw: &str) -> String {
    let mut s = raw.trim();
    if s.len() > 4 && s.as_bytes()[..4].eq_ignore_ascii_case(b"ssh ") {
        s = s[4..].trim();
    }
    if s.len() > 6 && s.as_bytes()[..6].eq_ignore_ascii_case(b"ssh://") {
        s = s[6..].trim_end_matches('/');
    }
    s.to_owned()
}

/// Validates a cleaned target as in v1 (`machines_ux_test.odin`): accepts `user@host`, `~/.ssh/config` alias,
/// and IPv6 (including trailing `::`); refuses options (`-…`, whitespace), explicit ports (`host:2222`),
/// shell metacharacters, or missing halves of `@`/trailing single `:`.
pub fn validate_target(target: &str) -> Result<Line, Refusal> {
    let bad = |msg: String| Err(Refusal::new(ErrorCode::BadArguments, msg));
    if target.is_empty() {
        return bad("Type a machine: user@host or a name from ~/.ssh/config, like me@nuc.local".into());
    }
    if target.len() > TARGET_BYTES_MAX {
        return bad("That is too long for a machine's address.".into());
    }
    let (user, host) = target.split_once('@').unwrap_or(("", target));
    if target.starts_with('-') || host.starts_with('-') || target.contains([' ', '\t']) {
        return bad("Type only the machine, like me@nuc.local: ssh's options go in ~/.ssh/config.".into());
    }
    if has_explicit_port(target) {
        return bad(PORT_ERROR.into());
    }
    let allowed = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b'@' | b':');
    if !target.bytes().all(allowed) {
        return bad("Type user@host or a name from ~/.ssh/config (letters, digits and . _ - @), like me@nuc.local.".into());
    }
    if target_part_missing(target) || host.contains('@') || user.contains(':') || (host.contains(':') && host.parse::<std::net::Ipv6Addr>().is_err()) {
        return bad(PART_ERROR.into());
    }
    Line::new(target).map_err(|why| Refusal::new(ErrorCode::BadArguments, why.to_string()))
}

fn has_explicit_port(target: &str) -> bool {
    let colons = target.bytes().filter(|&b| b == b':').count();
    if colons != 1 {
        return false;
    }
    let Some((_, after)) = target.rsplit_once(':') else { return false };
    !after.is_empty() && after.bytes().all(|b| b.is_ascii_digit())
}

fn target_part_missing(target: &str) -> bool {
    if target.starts_with('@') || target.ends_with('@') || target.contains("@@") {
        return true;
    }
    target.ends_with(':') && !target.ends_with("::")
}

/// Default display name derived solely from the host part of a cleaned target:
/// host label (never upper-cased), IPv4 whole, alias as-is, or `"machine"` for IPv6 / empty host.
/// Never falls back to raw `target` (so an SSH username is never exposed as a display name).
pub fn default_name(target: &str) -> String {
    let host = target.rsplit_once('@').map_or(target, |(_, h)| h);
    if host.bytes().filter(|&b| b == b':').count() >= 2 {
        return "machine".to_owned();
    }
    let host = host.split_once(':').map_or(host, |(h, _)| h);
    let is_ipv4 = !host.is_empty() && host.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    let short = if is_ipv4 {
        host
    } else {
        match host.split_once('.') {
            Some((first, _)) if !first.is_empty() => first,
            _ => host,
        }
    };
    let cleaned = clean_name(short);
    if cleaned.is_empty() { "machine".to_owned() } else { cleaned }
}

/// Cleans a user-supplied machine name: single line, no control/invisible chars, trimmed, at most 64 UTF-8 bytes.
pub fn clean_name(raw: &str) -> String {
    let mut one_line = String::with_capacity(raw.len());
    let mut prev_space = false;
    for c in raw.chars() {
        if c == '\r' || c == '\n' || c == '\t' || c == ' ' {
            if !prev_space && !one_line.is_empty() {
                one_line.push(' ');
                prev_space = true;
            }
        } else if !unseen(c) {
            one_line.push(c);
            prev_space = false;
        }
    }
    let trimmed = one_line.trim();
    cut_utf8(trimmed, NAME_BYTES_MAX).trim().to_owned()
}

/// Validates a cleaned machine name (`1..=64` UTF-8 bytes, no control/invisible chars).
pub fn validate_name(raw: &str) -> Result<Line, Refusal> {
    let cleaned = clean_name(raw);
    if cleaned.is_empty() {
        return Err(Refusal::new(ErrorCode::BadArguments, "A machine needs a name."));
    }
    if cleaned.len() > NAME_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::BadArguments, format!("A machine's name has at most {NAME_BYTES_MAX} bytes.")));
    }
    Line::new(cleaned).map_err(|why| Refusal::new(ErrorCode::BadArguments, why.to_string()))
}

/// Full default non-Turkic Unicode case-folded key (`CaseFolding.txt` C+F) for machine name uniqueness
/// ("two names differing only in case are one", with `ı != i`, `I == i`, `Σ == ς == σ`, `ß == ss`, `İ == i\u{0307}`, `K == k`).
pub fn name_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        let cp = ch as u32;
        match cp {
            // Cherokee: uppercase A..=MV fold to themselves; lowercase fold to uppercase.
            0x13A0..=0x13F5 => out.push(ch),
            0x13F8..=0x13FD => out.push(char::from_u32(cp - 8).expect("valid Cherokee scalar")),
            0xAB70..=0xABBF => out.push(char::from_u32(cp - 0x97D0).expect("valid Cherokee scalar")),
            // Greek extended iota-subscript / adscript blocks (U+1F80..=U+1FAF).
            0x1F80..=0x1F8F => {
                out.push(char::from_u32(0x1F00 + (cp & 7)).expect("valid Greek scalar"));
                out.push('\u{03b9}');
            }
            0x1F90..=0x1F9F => {
                out.push(char::from_u32(0x1F20 + (cp & 7)).expect("valid Greek scalar"));
                out.push('\u{03b9}');
            }
            0x1FA0..=0x1FAF => {
                out.push(char::from_u32(0x1F60 + (cp & 7)).expect("valid Greek scalar"));
                out.push('\u{03b9}');
            }
            _ => {
                if let Some(folded) = casefold_exception(ch) {
                    out.push_str(folded);
                } else {
                    for lower in ch.to_lowercase() {
                        out.push(lower);
                    }
                }
            }
        }
    }
    out
}

/// Exact Unicode 16.0.0 `CaseFolding.txt` (C+F, non-Turkic) exceptions where full case folding differs from `char::to_lowercase()`.
fn casefold_exception(ch: char) -> Option<&'static str> {
    Some(match ch {
        '\u{00b5}' => "\u{03bc}",
        '\u{00df}' | '\u{1e9e}' => "ss",
        '\u{0149}' => "\u{02bc}n",
        '\u{017f}' => "s",
        '\u{01f0}' => "j\u{030c}",
        '\u{0345}' | '\u{1fbe}' => "\u{03b9}",
        '\u{0390}' | '\u{1fd3}' => "\u{03b9}\u{0308}\u{0301}",
        '\u{03b0}' | '\u{1fe3}' => "\u{03c5}\u{0308}\u{0301}",
        '\u{03c2}' => "\u{03c3}",
        '\u{03d0}' => "\u{03b2}",
        '\u{03d1}' => "\u{03b8}",
        '\u{03d5}' => "\u{03c6}",
        '\u{03d6}' => "\u{03c0}",
        '\u{03f0}' => "\u{03ba}",
        '\u{03f1}' => "\u{03c1}",
        '\u{03f5}' => "\u{03b5}",
        '\u{0587}' => "\u{0565}\u{0582}",
        '\u{1c80}' => "\u{0432}",
        '\u{1c81}' => "\u{0434}",
        '\u{1c82}' => "\u{043e}",
        '\u{1c83}' => "\u{0441}",
        '\u{1c84}' | '\u{1c85}' => "\u{0442}",
        '\u{1c86}' => "\u{044a}",
        '\u{1c87}' => "\u{0463}",
        '\u{1c88}' => "\u{a64b}",
        '\u{1e96}' => "h\u{0331}",
        '\u{1e97}' => "t\u{0308}",
        '\u{1e98}' => "w\u{030a}",
        '\u{1e99}' => "y\u{030a}",
        '\u{1e9a}' => "a\u{02be}",
        '\u{1e9b}' => "\u{1e61}",
        '\u{1f50}' => "\u{03c5}\u{0313}",
        '\u{1f52}' => "\u{03c5}\u{0313}\u{0300}",
        '\u{1f54}' => "\u{03c5}\u{0313}\u{0301}",
        '\u{1f56}' => "\u{03c5}\u{0313}\u{0342}",
        '\u{1fb2}' => "\u{1f70}\u{03b9}",
        '\u{1fb3}' | '\u{1fbc}' => "\u{03b1}\u{03b9}",
        '\u{1fb4}' => "\u{03ac}\u{03b9}",
        '\u{1fb6}' => "\u{03b1}\u{0342}",
        '\u{1fb7}' => "\u{03b1}\u{0342}\u{03b9}",
        '\u{1fc2}' => "\u{1f74}\u{03b9}",
        '\u{1fc3}' | '\u{1fcc}' => "\u{03b7}\u{03b9}",
        '\u{1fc4}' => "\u{03ae}\u{03b9}",
        '\u{1fc6}' => "\u{03b7}\u{0342}",
        '\u{1fc7}' => "\u{03b7}\u{0342}\u{03b9}",
        '\u{1fd2}' => "\u{03b9}\u{0308}\u{0300}",
        '\u{1fd6}' => "\u{03b9}\u{0342}",
        '\u{1fd7}' => "\u{03b9}\u{0308}\u{0342}",
        '\u{1fe2}' => "\u{03c5}\u{0308}\u{0300}",
        '\u{1fe4}' => "\u{03c1}\u{0313}",
        '\u{1fe6}' => "\u{03c5}\u{0342}",
        '\u{1fe7}' => "\u{03c5}\u{0308}\u{0342}",
        '\u{1ff2}' => "\u{1f7c}\u{03b9}",
        '\u{1ff3}' | '\u{1ffc}' => "\u{03c9}\u{03b9}",
        '\u{1ff4}' => "\u{03ce}\u{03b9}",
        '\u{1ff6}' => "\u{03c9}\u{0342}",
        '\u{1ff7}' => "\u{03c9}\u{0342}\u{03b9}",
        '\u{fb00}' => "ff",
        '\u{fb01}' => "fi",
        '\u{fb02}' => "fl",
        '\u{fb03}' => "ffi",
        '\u{fb04}' => "ffl",
        '\u{fb05}' | '\u{fb06}' => "st",
        '\u{fb13}' => "\u{0574}\u{0576}",
        '\u{fb14}' => "\u{0574}\u{0565}",
        '\u{fb15}' => "\u{0574}\u{056b}",
        '\u{fb16}' => "\u{057e}\u{0576}",
        '\u{fb17}' => "\u{0574}\u{056d}",
        _ => return None,
    })
}

/// Cleans and bounds a list of candidate addresses received during pairing.
pub fn clean_addresses(addresses: &[Line]) -> Vec<Line> {
    let mut out = Vec::new();
    for addr in addresses {
        if out.len() >= ADDRESSES_MAX {
            break;
        }
        let cleaned = Line::cleaned(addr.as_str().trim()).cut(TARGET_BYTES_MAX);
        if !cleaned.as_str().is_empty() && !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

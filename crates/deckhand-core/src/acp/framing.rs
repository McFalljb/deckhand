//! Raw-byte newline framing with strict per-line byte bounds (including the final chunk with `\n`) and JSON-RPC 2.0 classification.

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use serde_json::Value;

use super::wire::{ChannelError, RpcError, RpcId, WireMode, sign_in_link};

/// Arbitrary raw bytes stored compactly as lowercase hex in JSON so non-UTF-8 partial lines survive core restarts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawBytes(pub Vec<u8>);

impl RawBytes {
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn extend_from_slice(&mut self, bytes: &[u8]) {
        self.0.extend_from_slice(bytes);
    }
}

impl Serialize for RawBytes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(self.0.len() * 2);
        for &b in &self.0 {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        serializer.serialize_str(&out)
    }
}

impl<'de> Deserialize<'de> for RawBytes {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let s = String::deserialize(deserializer)?;
        if !s.len().is_multiple_of(2) {
            return Err(D::Error::custom("raw bytes hex length must be even"));
        }
        let nibble = |b: u8| match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err(D::Error::custom("invalid hex digit in raw bytes")),
        };
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.as_chunks::<2>().0 {
            out.push((nibble(pair[0])? << 4) | nibble(pair[1])?);
        }
        Ok(Self(out))
    }
}

/// One classified message decoded from a complete stdout line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum IncomingMessage {
    /// Plain-text sign-in link (named exception `antigravity_sign_in_line`).
    SignInLine(String),
    /// Server -> client JSON-RPC request (carries a server-chosen `id`).
    ServerRequest { id: RpcId, method: String, params: Value },
    /// Server -> client JSON-RPC notification (no `id`).
    Notification { method: String, params: Value },
    /// Response to a client -> server JSON-RPC request (`id` matched ONLY in `client_requests`).
    Response { id: RpcId, outcome: Result<Value, RpcError> },
}

/// Events yielded while scanning a raw stdout chunk with bounded partial-line spilling.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum StdoutEvent {
    /// Complete line bytes (without trailing `\r?\n`), plus total wire bytes consumed (including `\n`).
    /// When `needs_spilled_prefix` is true, the caller must prepend any spilled `Far` chunks first.
    CompleteLine { tail_bytes: Vec<u8>, total_wire_len: usize, needs_spilled_prefix: bool },
    /// The unspilled tail reached `spill_threshold`; caller must persist this chunk durably in `Far`
    /// and advance `spilled_bytes` so the holder can be confirmed past `OUTPUT_HELD_MAX`.
    SpillChunk(Vec<u8>),
}

/// Scans a raw stdout chunk at `chunk_offset` relative to `confirmed_offset` (`complete_offset + spilled_bytes`)
/// and `tail` (the unspilled bytes following `confirmed_offset`).
///
/// Enforces `line_limit` strictly in raw bytes **including spilled chunks and the final chunk with `\n`**.
/// Idempotently skips bytes already at or before `cursor = confirmed_offset + tail.len()`; forward jumps return `StreamGap`.
pub(super) fn scan_stdout(
    line_limit: usize,
    spill_threshold: usize,
    confirmed_offset: u64,
    spilled_bytes: &mut u64,
    tail: &mut RawBytes,
    chunk_offset: u64,
    chunk: &[u8],
) -> Result<Vec<StdoutEvent>, ChannelError> {
    let cursor = confirmed_offset.saturating_add(tail.len() as u64);
    if chunk_offset > cursor {
        return Err(ChannelError::StreamGap { expected: cursor, got: chunk_offset });
    }
    let skip = (cursor - chunk_offset) as usize;
    let Some(mut rest) = chunk.get(skip..) else {
        return Ok(vec![]);
    };
    let mut events = vec![];
    while !rest.is_empty() {
        if let Some(nl) = rest.iter().position(|&b| b == b'\n') {
            let piece_with_nl = &rest[..=nl];
            let total_len = (*spilled_bytes as usize).saturating_add(tail.len()).saturating_add(piece_with_nl.len());
            if total_len > line_limit {
                tail.clear();
                return Err(ChannelError::LineTooLong { limit: line_limit, got: total_len });
            }
            let mut tail_bytes = std::mem::take(&mut tail.0);
            tail_bytes.extend_from_slice(&rest[..nl]);
            let needs_spilled_prefix = *spilled_bytes > 0;
            *spilled_bytes = 0;
            rest = &rest[nl + 1..];
            events.push(StdoutEvent::CompleteLine { tail_bytes, total_wire_len: total_len, needs_spilled_prefix });
        } else {
            let total_len = (*spilled_bytes as usize).saturating_add(tail.len()).saturating_add(rest.len());
            if total_len > line_limit {
                tail.clear();
                return Err(ChannelError::LineTooLong { limit: line_limit, got: total_len });
            }
            tail.extend_from_slice(rest);
            if tail.len() >= spill_threshold {
                let spilled = std::mem::take(&mut tail.0);
                *spilled_bytes = spilled_bytes.saturating_add(spilled.len() as u64);
                events.push(StdoutEvent::SpillChunk(spilled));
            }
            break;
        }
    }
    Ok(events)
}

/// Scans stderr bytes for plain-text sign-in lines, bounding the partial buffer to `stderr_limit`.
pub(super) fn feed_stderr(stderr_limit: usize, cursor: &mut u64, partial: &mut RawBytes, chunk_offset: u64, chunk: &[u8]) -> Vec<String> {
    if chunk_offset > *cursor {
        // Stderr is best-effort (holder may drop old stderr); reset partial line on gap.
        partial.clear();
        *cursor = chunk_offset;
    }
    let skip = (*cursor - chunk_offset) as usize;
    let Some(mut rest) = chunk.get(skip..) else {
        return vec![];
    };
    let mut links = vec![];
    while !rest.is_empty() {
        if let Some(nl) = rest.iter().position(|&b| b == b'\n') {
            let mut line_bytes = std::mem::take(&mut partial.0);
            line_bytes.extend_from_slice(&rest[..nl]);
            if line_bytes.last() == Some(&b'\r') {
                line_bytes.pop();
            }
            *cursor = cursor.saturating_add((nl + 1) as u64);
            rest = &rest[nl + 1..];
            let text = String::from_utf8_lossy(&line_bytes);
            if let Some(url) = sign_in_link(&text) {
                links.push(url);
            }
        } else {
            partial.extend_from_slice(rest);
            if partial.len() > stderr_limit {
                let drop_n = partial.len() - stderr_limit;
                partial.0.drain(..drop_n);
            }
            *cursor = cursor.saturating_add(rest.len() as u64);
            break;
        }
    }
    links
}

pub(super) fn decode_line(wire: WireMode, raw: &[u8]) -> Result<Option<IncomingMessage>, ChannelError> {
    let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
    let text = std::str::from_utf8(raw).map_err(|_| ChannelError::InvalidUtf8)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Some(url) = sign_in_link(trimmed) {
        return Ok(Some(IncomingMessage::SignInLine(url)));
    }
    let value: Value = serde_json::from_str(trimmed).map_err(|err| ChannelError::MalformedJson { detail: err.to_string() })?;
    let Some(obj) = value.as_object() else {
        return Err(ChannelError::ProtocolViolation { detail: "message must be a JSON object".into() });
    };
    if wire == WireMode::BareJsonl && obj.contains_key("jsonrpc") {
        return Err(ChannelError::ProtocolViolation { detail: "unexpected jsonrpc field in bare JSON line".into() });
    }
    if wire == WireMode::JsonRpc2 && obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0") {
        return Err(ChannelError::ProtocolViolation { detail: "missing or invalid jsonrpc version (expected \"2.0\")".into() });
    }
    let has_method = obj.contains_key("method");
    let has_id = obj.get("id").is_some_and(|v| !v.is_null());
    let has_result = obj.contains_key("result");
    let has_error = obj.contains_key("error");

    if has_method {
        let Some(method) = obj.get("method").and_then(Value::as_str).filter(|m| !m.is_empty()) else {
            return Err(ChannelError::ProtocolViolation { detail: "method must be a non-empty string".into() });
        };
        if has_result || has_error {
            return Err(ChannelError::ProtocolViolation { detail: "request or notification cannot carry result or error".into() });
        }
        let params = obj.get("params").cloned().unwrap_or(Value::Null);
        if has_id {
            let id = RpcId::from_json(obj.get("id").expect("checked")).ok_or_else(|| ChannelError::ProtocolViolation { detail: "request id must be an integer or string".into() })?;
            return Ok(Some(IncomingMessage::ServerRequest { id, method: method.to_owned(), params }));
        }
        return Ok(Some(IncomingMessage::Notification { method: method.to_owned(), params }));
    }

    if !has_id {
        return Err(ChannelError::ProtocolViolation { detail: "response missing id".into() });
    }
    let id = RpcId::from_json(obj.get("id").expect("checked")).ok_or_else(|| ChannelError::ProtocolViolation { detail: "response id must be an integer or string".into() })?;
    match (has_result, has_error) {
        (true, false) => Ok(Some(IncomingMessage::Response { id, outcome: Ok(obj.get("result").cloned().unwrap_or(Value::Null)) })),
        (false, true) => {
            let Some(err_obj) = obj.get("error").and_then(Value::as_object) else {
                return Err(ChannelError::ProtocolViolation { detail: "error field must be a JSON object".into() });
            };
            let Some(code) = err_obj.get("code").and_then(Value::as_i64) else {
                return Err(ChannelError::ProtocolViolation { detail: "error.code must be an integer".into() });
            };
            let message = err_obj.get("message").and_then(Value::as_str).unwrap_or("request failed").to_owned();
            let data = err_obj.get("data").cloned();
            Ok(Some(IncomingMessage::Response { id, outcome: Err(RpcError { code, message, data }) }))
        }
        _ => Err(ChannelError::ProtocolViolation { detail: "response must carry exactly one of result or error".into() }),
    }
}

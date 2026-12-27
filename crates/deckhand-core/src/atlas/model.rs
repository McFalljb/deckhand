//! Atlas's display name, model/thinking validation, apply-until-first-report rule, and session JSONL model reader.

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Line,
};

pub const DEFAULT_NAME: &str = "Atlas";
pub const NAME_MAX_BYTES: usize = 32;
pub const MODEL_MAX_BYTES: usize = 256;

/// Files larger than 16 MiB are scanned from their last 4 MiB tail (matching v1 `agent_model_from_session`).
pub const SESSION_MODEL_TAIL_THRESHOLD: usize = 16 * 1024 * 1024;
pub const SESSION_MODEL_TAIL_WINDOW: usize = 4 * 1024 * 1024;

const THINKING_LEVELS: [&str; 6] = ["off", "minimal", "low", "medium", "high", "xhigh"];

fn bad(msg: impl Into<String>) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, msg.into())
}

pub fn validate_name(raw: &str) -> Result<Line, Refusal> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(Line::cleaned(DEFAULT_NAME));
    }
    if trimmed.len() > NAME_MAX_BYTES {
        return Err(bad(format!("Atlas's name can be at most {NAME_MAX_BYTES} bytes.")));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(bad("Atlas's name cannot contain control characters."));
    }
    Ok(Line::cleaned(trimmed))
}

/// Validates and normalizes `AtlasSetModel { model, thinking }`.
/// Accepts either `provider/id` + separate `thinking`, or `provider/id:thinking` in `model`.
/// Empty `model` (and empty `thinking`) clears Atlas's model to Pi's default.
pub fn validate_model(model: Option<&Line>, thinking: Option<&Line>) -> Result<(Option<Line>, Option<Line>), Refusal> {
    let raw_model = model.map(|m| m.as_str().trim()).filter(|s| !s.is_empty());
    let raw_thinking = thinking.map(|t| t.as_str().trim()).filter(|s| !s.is_empty());

    let Some(raw_model) = raw_model else {
        if raw_thinking.is_some() {
            return Err(bad("Name a model before setting its thinking level."));
        }
        return Ok((None, None));
    };

    if raw_model.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad("Atlas's model cannot contain spaces or control characters."));
    }

    let (base, embedded_thinking) = match raw_model.rsplit_once(':') {
        Some((prefix, suffix)) if THINKING_LEVELS.contains(&suffix) => (prefix, Some(suffix)),
        _ => (raw_model, None),
    };

    if base.is_empty() || !base.contains('/') || base.starts_with('/') || base.ends_with('/') {
        return Err(bad("Atlas's model must be `provider/id` (optionally with `:thinking`)."));
    }

    let final_thinking = match (embedded_thinking, raw_thinking) {
        (Some(a), Some(b)) if a != b => {
            return Err(bad("Thinking level in `model` and `thinking` do not match."));
        }
        (Some(t), _) | (None, Some(t)) => {
            if !THINKING_LEVELS.contains(&t) {
                return Err(bad(format!("Unknown thinking level `{t}`. Expected one of: {}.", THINKING_LEVELS.join(", "))));
            }
            Some(t)
        }
        (None, None) => None,
    };

    let combined_len = base.len() + final_thinking.map_or(0, |t| 1 + t.len());
    if combined_len > MODEL_MAX_BYTES {
        return Err(bad(format!("Atlas's model can be at most {MODEL_MAX_BYTES} bytes.")));
    }

    Ok((Some(Line::cleaned(base)), final_thinking.map(Line::cleaned)))
}

/// Formats the combined `--model` argument (`provider/id` or `provider/id:thinking`).
pub fn model_arg(model: Option<&Line>, thinking: Option<&Line>) -> Option<String> {
    let model = model.map(Line::as_str).filter(|s| !s.is_empty())?;
    match thinking.map(Line::as_str).filter(|s| !s.is_empty()) {
        Some(t) => Some(format!("{model}:{t}")),
        None => Some(model.to_owned()),
    }
}

/// Decides whether `--model <m>` should be passed on this Atlas start.
/// Passes `configured` only when starting a new session OR when `configured` differs from
/// `applied` (which is only recorded once Pi first reports status for a launch), so subsequent
/// in-Pi `/model` picks survive across restarts.
pub fn should_pass_model(configured: Option<&str>, applied: Option<&str>, is_new_session: bool) -> Option<String> {
    let m = configured.filter(|s| !s.is_empty())?;
    if is_new_session || applied != Some(m) { Some(m.to_owned()) } else { None }
}

/// Scans a Pi JSONL session file (using only the last 4 MiB if larger than 16 MiB) for the
/// most recent `model_change` (and any subsequent `thinking_level_change`) entry.
pub fn last_model_change(bytes: &[u8]) -> Option<(String, Option<String>)> {
    let slice = if bytes.len() > SESSION_MODEL_TAIL_THRESHOLD {
        let start = bytes.len() - SESSION_MODEL_TAIL_WINDOW;
        // Skip the potentially partial line at the start of the tail slice.
        let nl = bytes[start..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |p| start + p + 1);
        &bytes[nl..]
    } else {
        bytes
    };

    let mut latest_model: Option<String> = None;
    let mut latest_thinking: Option<String> = None;

    for raw_line in slice.split(|b| *b == b'\n') {
        let Ok(line) = std::str::from_utf8(raw_line) else { continue };
        let line = line.trim();
        if line.is_empty() || !line.starts_with('{') {
            continue;
        }
        let Ok(val) = serde_json::from_str::<serde_json::Value>(line) else { continue };
        match val.get("type").and_then(|v| v.as_str()) {
            Some("model_change") => {
                let provider = val.get("provider").and_then(|v| v.as_str()).unwrap_or("").trim();
                let model_id = val.get("modelId").and_then(|v| v.as_str()).unwrap_or("").trim();
                if !model_id.is_empty() {
                    latest_model = Some(if provider.is_empty() { model_id.to_owned() } else { format!("{provider}/{model_id}") });
                    latest_thinking = val.get("thinkingLevel").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned);
                }
            }
            Some("thinking_level_change") => {
                if let Some(level) = val.get("thinkingLevel").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
                    latest_thinking = Some(level.to_owned());
                }
            }
            _ => {}
        }
    }

    latest_model.map(|m| (m, latest_thinking))
}

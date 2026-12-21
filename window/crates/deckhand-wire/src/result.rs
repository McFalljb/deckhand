//! A command's result in its two wire forms.
//!
//! - [`CommandResult`]: write_result's form (src/core/json_write.odin), in `result` and `finished`
//!   messages: `{"ok":…,"error":…,"created_id":…,"pending":true,"needs_confirmation":{…},"data":<JSON>}`,
//!   empty fields left out, `data` raw JSON as the core wrote it.
//! - [`WireResult`]: the reflected Result struct (state_wire.odin's wire_write), inside a
//!   window.reply's `reply.result`: every field, `data` a string holding JSON.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NeedsConfirmation {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub token: String,
    #[serde(default)]
    pub summary: String,
    /// "user" (only the user can confirm it, in the UI) or "caller"
    #[serde(default)]
    pub by: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub id: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct CommandResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub created_id: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs_confirmation: Option<NeedsConfirmation>,
    /// query results, as the core wrote them (never re-marshalled)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Box<RawValue>>,
    /// another machine answered (route_result)
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine: String,
}

impl PartialEq for CommandResult {
    fn eq(&self, o: &Self) -> bool {
        self.ok == o.ok
            && self.error == o.error
            && self.created_id == o.created_id
            && self.pending == o.pending
            && self.needs_confirmation == o.needs_confirmation
            && self.data.as_ref().map(|d| d.get()) == o.data.as_ref().map(|d| d.get())
            && self.machine == o.machine
    }
}

impl CommandResult {
    pub fn ok() -> Self {
        Self { ok: true, ..Self::default() }
    }

    pub fn fail(why: impl Into<String>) -> Self {
        Self { ok: false, error: why.into(), ..Self::default() }
    }

    /// The data as raw JSON text ("" = none).
    pub fn data_text(&self) -> &str {
        self.data.as_ref().map_or("", |d| d.get())
    }

    pub fn by_user(&self) -> bool {
        self.needs_confirmation.as_ref().is_some_and(|n| n.by == "user")
    }
}

/// The Result struct as the reflected codec writes it (all fields).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct WireResult {
    pub ok: bool,
    pub error: String,
    pub created_id: u64,
    pub pending: bool,
    pub confirm_token: String,
    pub confirm_summary: String,
    pub confirm_by_user: bool,
    pub confirm_id: u64,
    /// query results (JSON text)
    pub data: String,
    pub remote: u64,
}

impl From<&CommandResult> for WireResult {
    fn from(r: &CommandResult) -> Self {
        let nc = r.needs_confirmation.clone().unwrap_or_default();
        WireResult {
            ok: r.ok,
            error: r.error.clone(),
            created_id: r.created_id,
            pending: r.pending,
            confirm_token: nc.token,
            confirm_summary: nc.summary,
            confirm_by_user: nc.by == "user",
            confirm_id: nc.id,
            data: r.data_text().to_string(),
            remote: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_result_keeps_raw_data_and_omits_empty_fields() {
        let text = r#"{"ok":false,"error":"needs_confirmation","needs_confirmation":{"token":"t","summary":"Close it?","by":"user","id":4},"data":{"b":1,"a":[2]}}"#;
        let r: CommandResult = serde_json::from_str(text).unwrap();
        assert!(r.by_user());
        assert_eq!(r.data_text(), r#"{"b":1,"a":[2]}"#); // as the core wrote it: key order kept
        assert_eq!(serde_json::to_string(&r).unwrap(), text);
        assert_eq!(serde_json::to_string(&CommandResult::ok()).unwrap(), r#"{"ok":true}"#);
        let w = WireResult::from(&r);
        assert!(w.confirm_by_user && w.confirm_id == 4 && w.data == r#"{"b":1,"a":[2]}"#);
    }
}

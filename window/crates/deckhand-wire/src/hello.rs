//! The framed hello (client_core.odin's client_core_hello, socket.odin's framed_fields): one NDJSON
//! line each way before the frames start. The window sends [`crate::msg::out::hello_line`]; the
//! core answers with a reply line whose `result.data` carries `framed`, `generation`, `version`,
//! `features`, `build`. Its generation and version go through the skew table.

use serde::Deserialize;

use crate::skew::{CORE_MIN, GENERATION, Skew, skew_check};

/// What a core from before the bundle id flip says to a dev.deckhand.app window (window_sock.odin).
pub const CORE_REFUSED_IDENTITY: &str = "the window's code is not Deckhand's (Wrong_Identity)";

/// The core's control-plane section feature (ui_supervisor.odin's FEATURE_CONTROL_PLANE).
pub const FEATURE_CONTROL_PLANE: &str = "control_plane_v4";

/// A hello reply is at most this long (the window gives up past it).
pub const HELLO_REPLY_MAX: usize = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HelloReply {
    pub generation: i64,
    /// "" for a development core
    pub version: String,
    pub build: String,
    pub features: Vec<String>,
    /// this run's core id (hex)
    pub core: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelloError {
    /// not a reply this window can read
    Invalid(String),
    /// the core refused this window (result.error); identity: a pre-flip core's wording
    Refused { error: String, identity: bool },
    /// it answered, but not in framed mode
    NotFramed,
}

impl std::fmt::Display for HelloError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HelloError::Invalid(why) => write!(f, "the background core's hello reply is not readable: {why}"),
            HelloError::Refused { error, .. } => write!(f, "the background core refused this window: {error}"),
            HelloError::NotFramed => f.write_str("the background core did not take a framed connection"),
        }
    }
}

#[derive(Deserialize)]
struct Line {
    result: Option<Res>,
}

#[derive(Deserialize)]
struct Res {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    error: String,
    #[serde(default)]
    data: Option<Data>,
}

#[derive(Deserialize)]
struct Data {
    #[serde(default)]
    framed: bool,
    #[serde(default)]
    generation: i64,
    #[serde(default)]
    version: String,
    #[serde(default)]
    build: String,
    #[serde(default)]
    features: Vec<String>,
    #[serde(default)]
    core: String,
}

impl HelloReply {
    /// The reply line (without its newline).
    pub fn parse(line: &str) -> Result<HelloReply, HelloError> {
        let l: Line = serde_json::from_str(line).map_err(|e| HelloError::Invalid(e.to_string()))?;
        let r = l.result.ok_or_else(|| HelloError::Invalid("no result".into()))?;
        if !r.ok {
            let identity = r.error.contains(CORE_REFUSED_IDENTITY);
            return Err(HelloError::Refused { error: r.error, identity });
        }
        let d = r.data.ok_or(HelloError::NotFramed)?;
        if !d.framed {
            return Err(HelloError::NotFramed);
        }
        Ok(HelloReply { generation: d.generation, version: d.version, build: d.build, features: d.features, core: d.core })
    }

    /// Whether `result.data.features` lists name (only the first 32 are looked at, as the core's).
    pub fn has_feature(&self, name: &str) -> bool {
        self.features.iter().take(32).any(|f| f == name)
    }

    /// This window (app_version: its own release version, "" for a development build) against it.
    pub fn skew(&self, app_version: &str) -> Skew {
        skew_check(GENERATION, self.generation, app_version, &self.version, CORE_MIN)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies() {
        let ok = HelloReply::parse(
            r#"{"id":"w","v":1,"result":{"ok":true,"data":{"framed":true,"generation":1,"version":"0.4.0","features":["challenge_hello","control_plane_v4"],"build":"abc","core":"ff"}}}"#,
        )
        .unwrap();
        assert!(ok.has_feature(FEATURE_CONTROL_PLANE) && !ok.has_feature("nope"));
        assert_eq!(ok.skew("0.4.0"), Skew::Ok);
        assert_eq!(ok.skew("0.5.0"), Skew::CoreOlder);
        assert_eq!(ok.skew(""), Skew::Ok);
        let refused = HelloReply::parse(&format!(r#"{{"result":{{"ok":false,"error":"{CORE_REFUSED_IDENTITY}"}}}}"#)).unwrap_err();
        assert!(matches!(refused, HelloError::Refused { identity: true, .. }));
        assert!(matches!(HelloReply::parse(r#"{"result":{"ok":false,"error":"no token"}}"#).unwrap_err(), HelloError::Refused { identity: false, .. }));
        assert_eq!(HelloReply::parse(r#"{"result":{"ok":true,"data":{"framed":false}}}"#).unwrap_err(), HelloError::NotFramed);
        assert_eq!(HelloReply::parse(r#"{"result":{"ok":true}}"#).unwrap_err(), HelloError::NotFramed);
        assert!(matches!(HelloReply::parse("{").unwrap_err(), HelloError::Invalid(_)));
        let newer = HelloReply::parse(r#"{"result":{"ok":true,"data":{"framed":true,"generation":2}}}"#).unwrap();
        assert_eq!(newer.skew("0.4.0"), Skew::CoreNewerGeneration);
    }
}

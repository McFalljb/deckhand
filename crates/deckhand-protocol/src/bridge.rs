//! What Deckhand and the program of an app tab say to each other: that program's own protocol, `"v": 1`, from the first
//! line to the last (`docs/ENGINE-BRIDGE.md`, `docs/TAB-PROTOCOL.md`). Such programs are other people's and have their
//! own releases, so nothing in here follows the version of the rest, and a field that nobody here knows is no mistake.
//!
//! Here is what the protocol says of every line, and the hello. What else is in a line is between the app and whoever
//! asks it something.

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{
    error::{ErrorCode, Refusal},
    json::{self, BadJson, Fields, Typed},
    limits::CLIENT_JSON,
    message::AppDoor,
    text::{Line, Secret},
};

/// The only version there is. What is added to it are types and fields that may be missing.
pub const VERSION: u64 = 1;

/// One line: a request, the answer to one (`result`), or something that nobody answers.
pub struct Message {
    /// Of a request, and of its answer.
    pub id: Option<String>,
    /// Its `type`.
    pub kind: String,
    /// Everything else, as it is written.
    fields: Fields,
}

impl Message {
    /// Strict in what every line has: it is one object without a key twice, `v` is 1, `type` is a text, and so is an `id`.
    /// Nothing else is looked at, so a number that only the app can read is no mistake here.
    pub fn read(line: &[u8]) -> Result<Self, BadJson> {
        json::check(line, CLIENT_JSON)?;
        let fields = json::parse(line).map_err(told)?;
        Self::of(fields).map_err(|(_, why)| why)
    }
    /// With the id that a refusal can name.
    fn of(mut fields: Fields) -> Result<Self, (Option<String>, BadJson)> {
        let id = fields.needed_if_there("id").map_err(|why| (None, told(why)))?;
        let broken = |why| (id.clone(), why);
        // (`1.0` is the same number)
        let version: f64 = fields.needed("v").map_err(|why| broken(told(why)))?;
        if version != VERSION as f64 {
            return Err(broken(BadJson(format!("unsupported protocol version {version} (Deckhand speaks {VERSION})"))));
        }
        let kind = fields.needed("type").map_err(|why| broken(told(why)))?;
        Ok(Self { id, kind, fields })
    }
    /// One of the other fields. `None`: it isn't there, or isn't a `T`.
    pub fn field<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        self.fields.get(name)
    }
}
fn told(error: serde_json::Error) -> BadJson {
    BadJson(json::why(&error))
}

/// The program of an app tab says hello. What it says of itself is only shown.
#[derive(Debug, Clone, PartialEq)]
pub struct AppHello {
    pub token: Secret,
    /// What it calls itself.
    pub app: Option<Line>,
}

/// An app's first line, with its id, or what to refuse it with. `None`: it isn't one, for only an app's has a `v`.
pub(crate) fn hello(line: &[u8]) -> Option<(String, Result<AppHello, Refusal>)> {
    let fields: Fields = json::parse(line).ok()?;
    let version = fields.get::<Typed>("v")?;
    let refuse = |id: Option<String>, code, why: String| Some((id.unwrap_or_default(), Err(Refusal::new(code, why))));
    let hello = match Message::of(fields) {
        Ok(hello) => hello,
        Err((id, BadJson(why))) => {
            let code = match version.read::<f64>() {
                Ok(version) if version > VERSION as f64 => ErrorCode::CoreOutdated,
                Ok(version) if version < VERSION as f64 => ErrorCode::ClientOutdated,
                _ => ErrorCode::BadMessage,
            };
            return refuse(id, code, why);
        }
    };
    let Some(id) = hello.id.clone() else { return refuse(None, ErrorCode::BadMessage, "missing field id".into()) };
    let Some(token) = hello.field("token") else { return refuse(Some(id), ErrorCode::BadMessage, "missing field token".into()) };
    // (v1 looked at nothing else, so what is wrong with its name can't keep it out)
    let app = hello.field::<String>("app").map(|name| Line::cleaned(&name));
    Some((id, Ok(AppHello { token, app })))
}

/// The answer that lets an app in: where it draws, and how. It comes back with the token that it has.
pub fn welcome(id: &str, tab: u64, token: &Secret, door: &AppDoor) -> Vec<u8> {
    let AppDoor { service, key, device, fps, scale } = door;
    let data = json!({
        "v": VERSION, "app": "deckhand", "caller": "app", "tab_id": tab,
        "capabilities": ["app", "frames", "input"],
        "reconnect_token": token,
        "frames": { "service": service, "key": key, "device": device },
        "display": { "fps": fps, "scale": scale },
    });
    answer(id, &json!({ "ok": true, "data": data }))
}
/// Why it isn't let in, or can't stay. `id`: of its hello, or empty if it asked nothing.
pub fn refused(id: &str, why: &Refusal) -> Vec<u8> {
    answer(id, &json!({ "ok": false, "error": why.message(), "code": why.code() }))
}
fn answer(id: &str, result: &Value) -> Vec<u8> {
    serde_json::to_vec(&json!({ "id": id, "v": VERSION, "type": "result", "result": result })).expect("it is JSON")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hello::{FirstMessage, read_hello},
        limits::HELLO_BYTES_MAX,
        number::Count,
    };

    fn hears(line: &str) -> (String, Result<AppHello, Refusal>) {
        match read_hello(line.as_bytes()) {
            FirstMessage::App { id, hello } => (id, hello),
            other => panic!("{line}: {other:?}"),
        }
    }
    fn refusal(line: &str) -> (String, ErrorCode, String) {
        let (id, hello) = hears(line);
        let why = hello.expect_err(line);
        (id, why.code(), why.message().into())
    }

    /// As its document shows it, as v1's fake app sent it, and as v1's tests did: without a name.
    #[test]
    fn an_app_that_v1_knew_says_hello_as_it_did() {
        let named = |app: &str| Some(Line::new(app).unwrap());
        for (line, id, app) in [
            (r#"{"id":"1","v":1,"type":"hello","token":"t0k","app":"my-engine","pid":4321}"#, "1", named("my-engine")),
            (r#"{"id":"1","v":1,"type":"hello","token":"t0k","app":"fake","pid":77}"#, "1", named("fake")),
            (r#"{"id":"h","v":1,"type":"hello","token":"t0k"}"#, "h", None),
            // (whatever an engine puts in besides)
            (r#" { "type":"hello", "v":1.0, "token":"t0k", "id":"", "app":7, "pid":"x", "sdk":{"n":1e400} } "#, "", None),
            ("{\"id\":\"h\",\"v\":1,\"type\":\"hello\",\"token\":\"t0k\",\"app\":\"two\\nlines\"}\r", "h", named("two lines")),
        ] {
            assert_eq!(hears(line), (id.into(), Ok(AppHello { token: Secret::new("t0k"), app })), "{line}");
        }
    }

    #[test]
    fn a_hello_that_isnt_one_is_refused_by_its_id() {
        let line = |fields: &str| format!(r#"{{"id":"h","type":"hello","token":"hunter2"{fields}}}"#);
        let newer = refusal(&line(r#","v":2"#));
        assert_eq!(newer, ("h".into(), ErrorCode::CoreOutdated, "unsupported protocol version 2 (Deckhand speaks 1)".into()), "v1's words");
        assert_eq!(refusal(&line(r#","v":0"#)).1, ErrorCode::ClientOutdated);
        for broken in [r#","v":"1""#, r#","v":null"#, r#","v":[1]"#, r#","v":1e400"#] {
            let (id, code, why) = refusal(&line(broken));
            assert_eq!((&*id, code), ("h", ErrorCode::BadMessage), "{broken}");
            assert!(!why.contains("hunter2"));
        }
        assert_eq!(refusal(r#"{"id":"h","v":1,"type":"hello"}"#), ("h".into(), ErrorCode::BadMessage, "missing field token".into()));
        for (without, id) in [
            (r#"{"v":1,"type":"hello","token":"hunter2"}"#, ""),
            (r#"{"id":7,"v":1,"type":"hello","token":"hunter2"}"#, ""),
            (concat!(r#"{"id":"h","v":1,"type":"hello","tok"#, r#"en":["hunter2"]}"#), "h"),
        ] {
            let (said, code, why) = refusal(without);
            assert_eq!((&*said, code, why.contains("hunter2")), (id, ErrorCode::BadMessage, false), "{without}");
        }
        // What isn't a hello at all is nobody's, and a client's own hello has no `v`.
        let long = format!(r#"{{"id":"h","v":1,"type":"hello","token":"{}"}}"#, "x".repeat(HELLO_BYTES_MAX as usize));
        let twice = line(r#","v":1,"v":1"#);
        let command = r#"{"id":"h","v":1,"type":"command","command":{"type":"get_state"}}"#;
        for (nobody, code) in [("garbage", ErrorCode::HelloFirst), (command, ErrorCode::HelloFirst), (&twice, ErrorCode::HelloFirst), (&long, ErrorCode::TooLarge)] {
            assert!(matches!(read_hello(nobody.as_bytes()), FirstMessage::Refuse(refused) if refused.refusal.code() == code), "{nobody:.60}");
        }
        let another_way = br#"{"type":"hello","protocol":{"speaks":2,"accepts":2},"client":{"kind":"app","token":"t"}}"#;
        assert!(matches!(read_hello(another_way), FirstMessage::Refuse(refused) if refused.refusal.code() == ErrorCode::BadMessage), "there is one way to say it");
    }

    #[test]
    fn the_answer_is_what_its_document_shows() {
        let service = Line::new("dev.deckhand.frames.812").unwrap();
        let door = AppDoor { service, key: Secret::new("0f"), device: Count::new(4_294_969_123).unwrap(), fps: 240, scale: 1.0 };
        let let_in: Value = serde_json::from_slice(&welcome("1", 9, &Secret::new("t0k"), &door)).unwrap();
        let shown = json!({ "id": "1", "v": 1, "type": "result", "result": { "ok": true, "data": {
            "v": 1, "app": "deckhand", "caller": "app", "tab_id": 9, "capabilities": ["app", "frames", "input"], "reconnect_token": "t0k",
            "frames": { "service": "dev.deckhand.frames.812", "key": "0f", "device": 4_294_969_123_u64 },
            "display": { "fps": 240, "scale": 1.0 },
        } } });
        assert_eq!(let_in, shown);
        let why = Refusal::new(ErrorCode::UnknownToken, "Nobody knows this token.");
        let not: Value = serde_json::from_slice(&refused("1", &why)).unwrap();
        assert_eq!(not, json!({ "id": "1", "v": 1, "type": "result", "result": { "ok": false, "error": "Nobody knows this token.", "code": "unknown_token" } }));
        assert!([let_in, not].iter().all(|it| Message::read(it.to_string().as_bytes()).is_ok()));
    }

    /// The lines that v1's core and window sent to an app, and got from one.
    #[test]
    fn every_line_of_v1s_is_read() {
        for (line, id, kind) in [
            (r#"{"id":"a0","v":1,"type":"tab.visible","visible":true}"#, Some("a0"), "tab.visible"),
            (r#"{"id":"a5","v":1,"type":"game.get","path":"square","n":1e-20}"#, Some("a5"), "game.get"),
            (r#"{"id":"a6","v":1,"type":"not.here","n":1e400,"big":123456789012345678901234567890}"#, Some("a6"), "not.here"),
            (r#"{"v":1,"type":"input","source":"agent","event":"key", "key":"w"}"#, None, "input"),
            (r#"{"v":1,"type":"input","event":"char","text":"é"}"#, None, "input"),
            (r#"{"id":"a5","v":1,"type":"result","result":{"ok":false,"error":"gone","code":"gone","id":"e:12:3"}}"#, Some("a5"), "result"),
            (r#"{"v":1,"type":"event","event":"tab.log","level":"info","text":"tick 1, 1 frames","tick":1}"#, None, "event"),
        ] {
            let message = Message::read(line.as_bytes()).unwrap_or_else(|why| panic!("{line}: {why}"));
            assert_eq!((message.id.as_deref(), &*message.kind), (id, kind), "{line}");
        }
        let message = Message::read(br#"{"id":"a","v":1,"type":"x","n":1e400,"m":7}"#).unwrap();
        assert_eq!((message.field::<f64>("n"), message.field::<u64>("m"), message.field::<String>("m"), message.field::<u64>("o")), (None, Some(7), None, None));
    }

    #[test]
    fn what_every_line_has_is_never_guessed() {
        for broken in [
            r#"{"id":"a","type":"tab.ping"}"#,
            r#"{"id":"a","v":3,"type":"tab.ping"}"#,
            r#"{"id":"a","v":"1","type":"tab.ping"}"#,
            r#"{"id":7,"v":1,"type":"tab.ping"}"#,
            r#"{"id":null,"v":1,"type":"tab.ping"}"#,
            r#"{"id":"a","v":1}"#,
            r#"{"id":"a","v":1,"type":["tab.ping"]}"#,
            r#"{"id":"a","v":1,"type":"tab.ping","type":"tab.quit"}"#,
            r#"{"id":"a","id":"b","v":1,"type":"tab.ping"}"#,
            r#"{"id":"a","v":1,"type":"x","deep":{"b":1,"b":2}}"#,
            r#"["a",1,"tab.ping"]"#,
            r#""tab.ping""#,
            "{",
            "",
        ] {
            assert!(Message::read(broken.as_bytes()).is_err(), "{broken}");
        }
    }
}

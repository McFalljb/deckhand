//! What a harness and this server say to each other: JSON-RPC 2.0, a message on each line, and of MCP what tools need.

use std::{collections::BTreeMap, fmt};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_protocol::{
    catalogue::mcp::McpTool,
    json::{self, Typed},
    limits::CLIENT_JSON,
};
use serde::Serialize;
use serde_json::{Value, json, value::RawValue};

use crate::edge;

/// So many bytes a line has at most.
pub const LINE_MAX: usize = 16 << 20;
/// And an answer says so many bytes of it again at most: of its `id`, and of the version.
const AGAIN_MAX: usize = 4 << 10;
/// The MCP that is spoken with whoever doesn't say theirs. What is used of it here is the same in every version.
const VERSION: &str = "2025-06-18";

const NO_JSON: i32 = -32700;
const NO_REQUEST: i32 = -32600;
const NO_METHOD: i32 = -32601;
const NO_PARAMS: i32 = -32602;
const NO_ANSWER: i32 = -32603;

/// What a request is known by, as JSON: `7` and `"7"` are two. A text is the same however its letters were written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Id(String);
impl Id {
    /// Of a line that has none, or none that can be said again. No request has it, so nobody takes its answer for another's.
    pub fn none() -> Self {
        Self("null".into())
    }
    fn of(json: &Typed) -> Option<Self> {
        match json.read::<Value>() {
            Ok(Value::String(text)) => Some(Self(Value::String(text).to_string())),
            _ if json.text().starts_with(|c: char| c == '-' || c.is_ascii_digit()) => Some(Self(json.text().into())),
            _ => None,
        }
    }
}
impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// What a line says.
#[derive(Debug, PartialEq)]
pub enum Said {
    Asks(Id, Asks),
    /// Nobody waits any longer for the answer to this one.
    Cancels(Id),
    /// It wants no answer.
    Nothing,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Asks {
    /// The first thing of all, with the version of MCP that the harness speaks.
    Begin(String),
    List,
    Ping,
    Call(Call),
    /// A call that is refused before anything of it is looked at, and why.
    Unsaid(String),
    /// Nothing that can be done.
    Wrong(Mistake),
}
/// JSON-RPC's own kind of a refusal: its code, and why.
#[derive(Debug, Clone, PartialEq)]
pub struct Mistake(i32, String);
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// As they were written.
    pub arguments: Typed,
}

/// `line`: one that isn't empty.
pub fn read(line: &[u8]) -> Said {
    type Fields = BTreeMap<String, Typed>;
    let nameless = |code, why: &str| Said::Asks(Id::none(), Asks::Wrong(Mistake(code, why.into())));
    let Ok(message) = json::read::<Typed>(line, CLIENT_JSON) else { return nameless(NO_JSON, "This isn't one line of JSON, or it has too much in it.") };
    let Ok(fields) = message.read::<Fields>() else { return nameless(NO_REQUEST, "A message is an object.") };
    let text = |field: Option<&Typed>| field.and_then(|field| field.read::<String>().ok());
    let method = text(fields.get("method"));
    let params = fields.get("params").and_then(|params| params.read::<Fields>().ok()).unwrap_or_default();
    let (id, method) = match (fields.get("id"), method) {
        // (also if its reason has the token in it: nothing of this line is sent on or said again, and without it a call would go
        // on that nobody wants)
        (None, Some(method)) if method == "notifications/cancelled" => return params.get("requestId").and_then(Id::of).map_or(Said::Nothing, Said::Cancels),
        (None, Some(_)) => return Said::Nothing,
        // (the answer to what nobody asked)
        (_, None) if fields.contains_key("result") || fields.contains_key("error") => return Said::Nothing,
        (id, method) => (id.and_then(Id::of).filter(|id| id.0.len() <= AGAIN_MAX && edge::may_say(&id.0).is_ok()), method),
    };
    let (Some(id), Some(method)) = (id, method) else { return nameless(NO_REQUEST, "A request has a `method`, and an `id` that is a short text or a number.") };
    let asks = match (method.as_str(), edge::may_say(&String::from_utf8_lossy(line)).err()) {
        ("tools/call", Some(why)) => Asks::Unsaid(why),
        (_, Some(why)) => Asks::Wrong(Mistake(NO_PARAMS, why)),
        ("initialize", None) => Asks::Begin(text(params.get("protocolVersion")).filter(|it| it.len() <= AGAIN_MAX).unwrap_or_else(|| VERSION.into())),
        ("tools/list", None) => Asks::List,
        ("ping", None) => Asks::Ping,
        ("tools/call", None) => match text(params.get("name")) {
            Some(tool) => {
                let arguments = params.get("arguments").filter(|arguments| arguments.text() != "null").cloned();
                Asks::Call(Call { tool, arguments: arguments.unwrap_or_else(|| Typed::of(&json!({}))) })
            }
            None => Asks::Wrong(Mistake(NO_PARAMS, "A call has the `name` of a tool.".into())),
        },
        (method, None) => Asks::Wrong(Mistake(NO_METHOD, format!("There is no method `{}` here.", beginning(method)))),
    };
    Said::Asks(id, asks)
}
/// Of a name that somebody sent, for a sentence about it.
fn beginning(name: &str) -> String {
    name.chars().take(80).collect()
}

pub fn error(id: &Id, Mistake(code, why): &Mistake) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"error\":{}}}\n", json!({ "code": code, "message": why }))
}
fn result(id: &Id, result: &impl Serialize) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{}}}\n", serde_json::to_string(result).expect("it is JSON"))
}

pub fn too_long() -> String {
    error(&Id::none(), &Mistake(NO_REQUEST, format!("A line has at most {LINE_MAX} bytes.")))
}
/// Another request with this id has no answer yet, so an answer with it would be taken for that one's.
pub fn twice() -> Mistake {
    Mistake(NO_REQUEST, "The `id` of this request is that of another one that still waits for its answer.".into())
}
pub fn no_tool(name: &str) -> Mistake {
    Mistake(NO_PARAMS, format!("There is no tool `{}` here.", beginning(name)))
}
/// It is a good request, and nobody can say it now.
pub fn no_answer(why: &str) -> Mistake {
    Mistake(NO_ANSWER, why.into())
}
pub fn pong(id: &Id) -> String {
    result(id, &json!({}))
}
pub fn begins(id: &Id, version: &str, instructions: &str) -> String {
    let server = json!({ "name": "deckhand", "version": env!("CARGO_PKG_VERSION") });
    result(id, &json!({ "protocolVersion": version, "capabilities": { "tools": { "listChanged": true } }, "serverInfo": server, "instructions": instructions }))
}
/// All the tools that there are, as JSON.
pub fn tools(tools: &[McpTool<&RawValue>]) -> String {
    serde_json::to_string(tools).expect("they are JSON")
}
pub fn lists(id: &Id, tools: &str) -> String {
    format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{\"tools\":{tools}}}}}\n")
}
pub fn list_changed() -> String {
    "{\"jsonrpc\":\"2.0\",\"method\":\"notifications/tools/list_changed\"}\n".into()
}

/// What a call gives back.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Done {
    pub text: String,
    /// A PNG.
    pub picture: Option<Vec<u8>>,
    pub is_error: bool,
}
pub fn did(id: &Id, done: &Done) -> String {
    let picture = done.picture.as_ref().map(|bytes| json!({ "type": "image", "data": BASE64_STANDARD.encode(bytes), "mimeType": "image/png" }));
    let content: Vec<_> = [json!({ "type": "text", "text": done.text })].into_iter().chain(picture).collect();
    result(id, &json!({ "content": content, "isError": done.is_error }))
}

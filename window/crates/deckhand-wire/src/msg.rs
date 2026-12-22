//! The JSON messages on channel 0 (src/core/window_link.odin's list, tabhost_route.odin,
//! doc_wire.odin), each one DATA frame, `"v":1`.
//!
//! Window → core: [`out`] builds them. Core → window: [`CoreMsg::parse`] reads them; a type this
//! window does not know (a newer core's) is [`CoreMsg::Unknown`] and ignored.
//!
//! Order (design Q9): a command's view/state delta is sent before its result, so the window has
//! the new state when it reads its own result.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::value::RawValue;

use crate::doc::DocPatch;
use crate::request::WindowRequest;
use crate::result::CommandResult;

pub const PROTOCOL_VERSION: i64 = 1;

/// Selector → that view's JSON, as the core wrote it.
pub type RawViews = BTreeMap<String, Box<RawValue>>;

/// The tab host caller a tab_host.call names.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct TabHostCaller {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub tab_id: u64,
    #[serde(default)]
    pub claude: bool,
}

/// A message from the core.
#[derive(Debug)]
pub enum CoreMsg {
    /// view.full: every subscribed selector (the store starts over)
    ViewFull {
        rev: u64,
        views: RawViews,
    },
    /// view.delta: the selectors whose JSON changed (a selector's `null`: it has none now)
    ViewDelta {
        rev: u64,
        views: RawViews,
    },
    /// state.full / state.delta: the whole-State replica stream (the text, for a replica decoder)
    State {
        full: bool,
        text: String,
    },
    /// a command's reply; request_id: the core's id for a pending one
    Result {
        id: String,
        request_id: u64,
        result: Box<CommandResult>,
    },
    /// a pending command (or a tab_host request) ended
    Finished {
        id: String,
        request_id: u64,
        result: Box<CommandResult>,
    },
    Toast {
        text: String,
        err: bool,
    },
    /// id "": no reply wanted
    WindowRequest {
        id: String,
        request: Box<WindowRequest>,
    },
    /// one waits in the confirmation bar; by_user: only the user can confirm it
    ConfirmationParked {
        summary: String,
        by_user: bool,
    },
    DocPatch(DocPatch),
    /// a browser, app, Markdown or editor command for the window's part; command: {"<type>":{…}}
    TabHostCall {
        id: String,
        request_id: u64,
        tab_id: u64,
        caller: TabHostCaller,
        command: serde_json::Value,
    },
    /// term.attached, term.scroll: the terminal streams take the text
    Term {
        kind: String,
        text: String,
    },
    /// the approved mod UI bytes (W0-A's mods.ui_bundle), passed through
    ModsUiBundle {
        body: serde_json::Value,
    },
    /// a newer core's message, or one only a hub or a browser gets
    Unknown {
        kind: String,
    },
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(default, rename = "type")]
    kind: String,
}

#[derive(Deserialize)]
struct ViewsMsg {
    #[serde(default)]
    rev: u64,
    #[serde(default)]
    views: RawViews,
}

#[derive(Deserialize)]
struct ResultMsg {
    #[serde(default)]
    id: String,
    #[serde(default)]
    request_id: i64,
    result: Option<CommandResult>,
}

#[derive(Deserialize)]
struct ToastMsg {
    #[serde(default)]
    text: String,
    #[serde(default)]
    err: bool,
}

#[derive(Deserialize)]
struct RequestMsg {
    #[serde(default)]
    id: String,
    #[serde(default)]
    request: WindowRequest,
}

#[derive(Deserialize)]
struct ParkedMsg {
    #[serde(default)]
    summary: String,
    #[serde(default)]
    by_user: bool,
}

#[derive(Deserialize)]
struct CallMsg {
    #[serde(default)]
    id: String,
    #[serde(default)]
    request_id: i64,
    #[serde(default)]
    tab_id: i64,
    caller: Option<TabHostCaller>,
    #[serde(default)]
    command: serde_json::Value,
}

fn bad(what: &str, e: impl std::fmt::Display) -> String {
    format!("{what}: {e}")
}

impl CoreMsg {
    /// One channel-0 payload. Err: not a message this window can read (it logs and goes on).
    pub fn parse(text: &str) -> Result<CoreMsg, String> {
        let env: Envelope = serde_json::from_str(text).map_err(|e| bad("not a JSON object", e))?;
        Ok(match env.kind.as_str() {
            "view.full" | "view.delta" => {
                let m: ViewsMsg = serde_json::from_str(text).map_err(|e| bad(&env.kind, e))?;
                if env.kind == "view.full" { CoreMsg::ViewFull { rev: m.rev, views: m.views } } else { CoreMsg::ViewDelta { rev: m.rev, views: m.views } }
            }
            "state.full" | "state.delta" => CoreMsg::State { full: env.kind == "state.full", text: text.to_string() },
            "result" | "finished" => {
                let m: ResultMsg = serde_json::from_str(text).map_err(|e| bad(&env.kind, e))?;
                let result = Box::new(m.result.ok_or_else(|| "result: missing result".to_string())?);
                let request_id = u64::try_from(m.request_id).unwrap_or(0);
                if env.kind == "result" { CoreMsg::Result { id: m.id, request_id, result } } else { CoreMsg::Finished { id: m.id, request_id, result } }
            }
            "toast" => {
                let m: ToastMsg = serde_json::from_str(text).map_err(|e| bad("toast", e))?;
                CoreMsg::Toast { text: m.text, err: m.err }
            }
            "window.request" => {
                let m: RequestMsg = serde_json::from_str(text).map_err(|e| bad("window.request", e))?;
                CoreMsg::WindowRequest { id: m.id, request: Box::new(m.request) }
            }
            "confirmation.parked" => {
                let m: ParkedMsg = serde_json::from_str(text).map_err(|e| bad("confirmation.parked", e))?;
                CoreMsg::ConfirmationParked { summary: m.summary, by_user: m.by_user }
            }
            "doc.patch" => CoreMsg::DocPatch(DocPatch::parse(text).ok_or_else(|| "doc.patch: not one this window can read".to_string())?),
            "tab_host.call" => {
                let m: CallMsg = serde_json::from_str(text).map_err(|e| bad("tab_host.call", e))?;
                let caller = m.caller.ok_or_else(|| "tab_host.call: no caller".to_string())?;
                CoreMsg::TabHostCall { id: m.id, request_id: u64::try_from(m.request_id).unwrap_or(0), tab_id: u64::try_from(m.tab_id).unwrap_or(0), caller, command: m.command }
            }
            "term.attached" | "term.scroll" => CoreMsg::Term { kind: env.kind, text: text.to_string() },
            "mods.ui_bundle" => CoreMsg::ModsUiBundle { body: serde_json::from_str(text).map_err(|e| bad("mods.ui_bundle", e))? },
            _ => CoreMsg::Unknown { kind: env.kind },
        })
    }
}

/// The window's messages, as the core reads them (window_link.odin's window_msg_* procs).
pub mod out {
    use super::PROTOCOL_VERSION as V;
    use crate::commands::WindowCommand;
    use crate::facts::{TabFacts, WindowFacts};
    use crate::request::WindowReply;
    use crate::result::CommandResult;

    fn q(s: &str) -> String {
        serde_json::to_string(s).expect("a string always encodes")
    }

    /// The framed hello, one NDJSON line before the frames start (client_core.odin's
    /// client_core_hello). The token is run/window.token's.
    pub fn hello_line(token: &str) -> String {
        format!("{{\"id\":\"w\",\"v\":{V},\"type\":\"hello\",\"framed\":true,\"token\":{}}}\n", q(token))
    }

    /// The whole-State stream (state.full, then state.delta).
    pub fn state_subscribe() -> String {
        format!(r#"{{"v":{V},"type":"state.subscribe"}}"#)
    }

    /// The view stream (view.full, then view.delta) of these selectors; none: every selector the
    /// core offers this link.
    pub fn view_subscribe(selectors: &[&str]) -> String {
        if selectors.is_empty() {
            return format!(r#"{{"v":{V},"type":"view.subscribe"}}"#);
        }
        let list: Vec<String> = selectors.iter().map(|s| q(s)).collect();
        format!(r#"{{"v":{V},"type":"view.subscribe","views":[{}]}}"#, list.join(","))
    }

    /// A ui command (its JSON, `{"type":"…",…}`). id "": no reply. now: run at once, else queued.
    /// menu: a menu row's label ("" = none).
    pub fn command(id: &str, command_json: &str, now: bool, menu: &str) -> String {
        let mut s = format!(r#"{{"v":{V},"type":"command","id":{}"#, q(id));
        if now {
            s.push_str(r#","now":true"#);
        }
        if !menu.is_empty() {
            s.push_str(r#","menu":"#);
            s.push_str(&q(menu));
        }
        s.push_str(r#","command":"#);
        s.push_str(command_json);
        s.push('}');
        s
    }

    /// One of WINDOW_COMMANDS.
    pub fn window_command(id: &str, cmd: &WindowCommand, now: bool) -> String {
        format!(r#"{{"v":{V},"type":"window.command","id":{}{},"command":{}}}"#, q(id), if now { r#","now":true"# } else { "" }, cmd.to_json())
    }

    pub fn facts(f: &WindowFacts) -> String {
        format!(r#"{{"v":{V},"type":"window.facts","facts":{}}}"#, serde_json::to_string(f).expect("facts encode"))
    }

    /// ...of one tab (None: it has none any more).
    pub fn tab_facts(tab_id: u64, f: Option<&TabFacts>) -> String {
        let body = f.map_or_else(|| "null".to_string(), |f| serde_json::to_string(f).expect("tab facts encode"));
        format!(r#"{{"v":{V},"type":"window.tab_facts","tab_id":{tab_id},"facts":{body}}}"#)
    }

    /// The answer to a window.request that asked for one.
    pub fn reply(id: &str, r: &WindowReply) -> String {
        format!(r#"{{"v":{V},"type":"window.reply","id":{},"reply":{}}}"#, q(id), serde_json::to_string(r).expect("reply encodes"))
    }

    /// The window's answer to a tab_host.call. private: its data is a web page's content;
    /// wait_ms, with a pending result: how long the window itself may take to end it.
    pub fn tab_host_finished(id: &str, r: &CommandResult, changed: bool, private: bool, wait_ms: u64) -> String {
        format!(r#"{{"v":{V},"type":"finished","id":{},"changed":{changed},"private":{private},"wait_ms":{wait_ms},"result":{}}}"#, q(id), serde_json::to_string(r).expect("result encodes"))
    }

    /// The end of a request the window answered pending.
    pub fn tab_host_done(request_id: u64, r: &CommandResult, private: bool) -> String {
        format!(r#"{{"v":{V},"type":"finished","request_id":{request_id},"private":{private},"result":{}}}"#, serde_json::to_string(r).expect("result encodes"))
    }

    /// A report from a page, an app or a window worker (one of TAB_HOST_COMMANDS: `{"<type>":{…}}`).
    pub fn tab_host_event(id: &str, command_json: &str, now: bool) -> String {
        format!(r#"{{"v":{V},"type":"tab_host.event","id":{}{},"command":{command_json}}}"#, q(id), if now { r#","now":true"# } else { "" })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::WindowCommand;
    use crate::facts::{TabFacts, WindowFacts};
    use crate::request::{WindowOp, WindowReply};

    fn val(s: &str) -> serde_json::Value {
        serde_json::from_str(s).unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn outgoing_shapes() {
        assert_eq!(out::hello_line("ab\"c"), "{\"id\":\"w\",\"v\":1,\"type\":\"hello\",\"framed\":true,\"token\":\"ab\\\"c\"}\n");
        assert_eq!(out::state_subscribe(), r#"{"v":1,"type":"state.subscribe"}"#);
        assert_eq!(val(&out::view_subscribe(&["sidebar", "work"]))["views"], serde_json::json!(["sidebar", "work"]));
        assert!(val(&out::view_subscribe(&[])).get("views").is_none());
        let c = val(&out::command("7", r#"{"type":"get_state"}"#, true, "File › Open"));
        assert_eq!((c["id"].as_str(), c["now"].as_bool(), c["menu"].as_str()), (Some("7"), Some(true), Some("File › Open")));
        assert_eq!(c["command"]["type"], "get_state");
        assert!(val(&out::command("", "{}", false, "")).get("now").is_none());
        let w = val(&out::window_command("8", &WindowCommand::FocusTake { widget: "w".into() }, true));
        assert_eq!(w["type"], "window.command");
        assert_eq!(w["command"]["focus_take"]["widget"], "w");
        let f = val(&out::facts(&WindowFacts { exe: "/x".into(), ..Default::default() }));
        assert_eq!(f["facts"]["exe"], "/x");
        assert_eq!(val(&out::tab_facts(4, None))["facts"], serde_json::Value::Null);
        assert_eq!(val(&out::tab_facts(4, Some(&TabFacts { dirty: true, ..Default::default() })))["facts"]["dirty"], true);
        let r = val(&out::reply("q3", &WindowReply { ok: true, cols: 80, ..Default::default() }));
        assert_eq!((r["id"].as_str(), r["reply"]["cols"].as_u64()), (Some("q3"), Some(80)));
        let fin = val(&out::tab_host_finished("h7", &CommandResult::ok(), true, false, 0));
        assert_eq!((fin["type"].as_str(), fin["changed"].as_bool(), fin["result"]["ok"].as_bool()), (Some("finished"), Some(true), Some(true)));
        assert_eq!(val(&out::tab_host_done(9, &CommandResult::fail("x"), true))["request_id"], 9);
        assert_eq!(val(&out::tab_host_event("e1", r#"{"browser_title":{"tab_id":1}}"#, false))["command"]["browser_title"]["tab_id"], 1);
    }

    #[test]
    fn incoming_messages() {
        match CoreMsg::parse(r#"{"v":1,"type":"view.full","rev":3,"views":{"b":{"x":1},"a":[1, 2]}}"#).unwrap() {
            CoreMsg::ViewFull { rev, views } => {
                assert_eq!(rev, 3);
                assert_eq!(views["a"].get(), "[1, 2]"); // raw, as the core wrote it
            }
            m => panic!("{m:?}"),
        }
        assert!(matches!(CoreMsg::parse(r#"{"type":"view.delta","rev":4,"views":{"a":null}}"#).unwrap(), CoreMsg::ViewDelta { rev: 4, .. }));
        assert!(matches!(CoreMsg::parse(r#"{"type":"state.delta","version":2}"#).unwrap(), CoreMsg::State { full: false, .. }));
        match CoreMsg::parse(r#"{"v":1,"type":"result","id":"7","request_id":12,"result":{"ok":true,"pending":true,"data":{"k":"v"}}}"#).unwrap() {
            CoreMsg::Result { id, request_id, result } => {
                assert_eq!((id.as_str(), request_id, result.pending, result.data_text()), ("7", 12, true, r#"{"k":"v"}"#));
            }
            m => panic!("{m:?}"),
        }
        assert_eq!(CoreMsg::parse(r#"{"type":"result","id":"7"}"#).unwrap_err(), "result: missing result");
        assert!(matches!(CoreMsg::parse(r#"{"type":"finished","request_id":12,"result":{"ok":false}}"#).unwrap(), CoreMsg::Finished { request_id: 12, .. }));
        assert!(matches!(CoreMsg::parse(r#"{"type":"toast","text":"hi","err":true}"#).unwrap(), CoreMsg::Toast { err: true, .. }));
        match CoreMsg::parse(r#"{"type":"window.request","id":"q1","request":{"op":"term_fit","tab_id":5}}"#).unwrap() {
            CoreMsg::WindowRequest { id, request } => assert_eq!((id.as_str(), request.op, request.tab_id), ("q1", WindowOp::TermFit, 5)),
            m => panic!("{m:?}"),
        }
        assert!(matches!(CoreMsg::parse(r#"{"type":"confirmation.parked","summary":"s","by_user":true}"#).unwrap(), CoreMsg::ConfirmationParked { by_user: true, .. }));
        assert!(matches!(CoreMsg::parse(r#"{"type":"doc.patch","doc_id":1,"rev":2,"ops":[]}"#).unwrap(), CoreMsg::DocPatch(_)));
        match CoreMsg::parse(r#"{"v":1,"type":"tab_host.call","id":"h7","request_id":3,"tab_id":9,"caller":{"kind":"panel","tab_id":2,"claude":true},"command":{"browser_read":{}}}"#).unwrap() {
            CoreMsg::TabHostCall { id, request_id, tab_id, caller, command } => {
                assert_eq!((id.as_str(), request_id, tab_id), ("h7", 3, 9));
                assert_eq!(caller, TabHostCaller { kind: "panel".into(), tab_id: 2, claude: true });
                assert!(command.get("browser_read").is_some());
            }
            m => panic!("{m:?}"),
        }
        assert!(CoreMsg::parse(r#"{"type":"tab_host.call","id":"h"}"#).is_err());
        assert!(matches!(CoreMsg::parse(r#"{"type":"term.attached","channel":3}"#).unwrap(), CoreMsg::Term { .. }));
        assert!(matches!(CoreMsg::parse(r#"{"type":"mods.ui_bundle","mods":[]}"#).unwrap(), CoreMsg::ModsUiBundle { .. }));
        assert!(matches!(CoreMsg::parse(r#"{"type":"hub.taken","by":"x"}"#).unwrap(), CoreMsg::Unknown { .. }));
        assert!(CoreMsg::parse("[1]").is_err());
        assert!(CoreMsg::parse("{nope").is_err());
    }
}

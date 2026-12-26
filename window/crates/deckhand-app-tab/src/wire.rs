//! What goes to and comes from an app (docs/ENGINE-BRIDGE.md §3–4), as text: the request line, its
//! checks, an agent's input, the boxes it lists, and a screenshot's crop. All pure.

use deckhand_wire::result::CommandResult;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};

/// app_call's method: `[A-Za-z][A-Za-z0-9_.:/-]*`, at most this long.
const METHOD_MAX: usize = 64;
/// app_call's params, as JSON text.
const PARAMS_MAX: usize = 256 * 1024;
/// tab.boxes kept per tab, and bytes of a label.
const BOXES_MAX: usize = 256;
const LABEL_MAX: usize = 200;
/// Deckhand's own requests and the envelope's message types: never from app_call.
const RESERVED: [&str; 7] = ["tab.quit", "tab.visible", "tab.display", "hello", "result", "event", "input"];

pub fn data(value: &Value) -> Option<Box<RawValue>> {
    serde_json::value::to_raw_value(value).ok()
}

pub fn done(value: Value) -> CommandResult {
    CommandResult { data: data(&value), ..CommandResult::ok() }
}

pub fn refused(error: impl Into<String>, code: &str) -> CommandResult {
    CommandResult { data: data(&json!({ "code": code })), ..CommandResult::fail(error) }
}

/// Whether app_call may pass this on: only the envelope is checked, the methods are the app's own.
/// Err: the text and its code.
pub fn call_check(method: &str, params: &str) -> Result<(), (String, &'static str)> {
    let bad = |why: String| Err((why, "bad_args"));
    if method.is_empty() || method.len() > METHOD_MAX {
        return bad(format!("method must be 1 to {METHOD_MAX} characters"));
    }
    if !method.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return bad("method must start with a letter".into());
    }
    if !method.chars().all(|c| c.is_ascii_alphanumeric() || "_.:/-".contains(c)) {
        return bad("method may have letters, digits and _ . : / - only".into());
    }
    if RESERVED.iter().any(|r| r.eq_ignore_ascii_case(method)) {
        return Err((format!("{method} is Deckhand's own, not passed to the app"), "reserved"));
    }
    if params.len() > PARAMS_MAX {
        return bad(format!("params are over {} KB", PARAMS_MAX / 1024));
    }
    // sent as it is: a raw line break would end the app's line early
    if params.contains(['\r', '\n']) {
        return bad("params cannot contain a raw line break (CR or LF)".into());
    }
    if params.trim().is_empty() {
        return Ok(());
    }
    let Ok(members) = serde_json::from_str::<Map<String, Value>>(params) else {
        return bad("params must be a JSON object".into());
    };
    if let Some(key) = ["id", "v", "type"].iter().find(|k| members.contains_key(**k)) {
        return bad(format!("params cannot set {key:?} (the envelope's)"));
    }
    if members.keys().any(|k| k.contains('\0')) {
        return bad("params keys cannot contain NUL".into());
    }
    Ok(())
}

/// The members of a checked JSON object's text, with a comma before them; "" for none.
fn members(object: &str) -> String {
    let body = object.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or("").trim();
    if body.is_empty() { String::new() } else { format!(",{body}") }
}

/// The request line: our id, the envelope's version, the method as `type`, then the params' fields
/// as given.
pub fn call_line(wire: &str, method: &str, params: &str) -> String {
    format!(r#"{{"id":"{wire}","v":1,"type":"{method}"{}}}"#, members(params))
}

/// One of app_input's events as the line for the app, or why it cannot go.
pub fn agent_input_line(event: &str) -> Result<String, String> {
    let Ok(object) = serde_json::from_str::<Map<String, Value>>(event) else {
        return Err("each event must be a JSON object".into());
    };
    if !object.get("event").is_some_and(Value::is_string) {
        return Err(r#"each event needs "event""#.into());
    }
    if let Some(key) = ["type", "v", "id", "source"].iter().find(|k| object.contains_key(**k)) {
        return Err(format!("an event cannot set {key:?} (Deckhand's envelope)"));
    }
    if object.keys().any(|k| k.contains('\0')) {
        return Err("an event's keys cannot contain NUL".into());
    }
    // JSON's own line breaks, between tokens, mean nothing: a line has none
    Ok(format!(r#"{{"v":1,"type":"input","source":"agent"{}}}"#, members(event)).replace(['\r', '\n'], " "))
}

/// The app's reply as sent: what app_call_done carries of it.
pub fn reply_result(done: &Value) -> CommandResult {
    let text = |k: &str| done[k].as_str().unwrap_or_default();
    let (ok, code, mut data) = (done["ok"] == true, text("code"), text("data").to_string());
    if !ok && !code.is_empty() && (data.is_empty() || data == "{}") {
        data = json!({ "code": code }).to_string();
    }
    CommandResult { ok, error: text("error").into(), data: RawValue::from_string(data).ok(), ..Default::default() }
}

/// `[x, y, w, h]` in the tab's logical px.
pub type Rect = [f32; 4];

fn rect_of(v: &Value) -> Option<Rect> {
    let n = |k: &str| v[k].as_f64().map(|n| n as f32).filter(|n| n.is_finite());
    Some([n("x")?, n("y")?, n("w")?, n("h")?])
}

/// app_screenshot's rect; None: none was given, the whole frame. One that is given and no rect is
/// an error, never the whole frame. (What lies outside the frame is [`crop`]'s to cut off.)
pub fn shot_rect(command: &Value) -> Result<Option<Rect>, &'static str> {
    if command["has_rect"] != true {
        return Ok(None);
    }
    let rect = rect_of(&command["rect"]).filter(|[_, _, w, h]| *w > 0.0 && *h > 0.0);
    rect.map(Some).ok_or("rect must be {x, y, w, h}: numbers, w and h above 0")
}

/// The crop in frame px: rect times the ring's scale, clamped to the frame. None: nothing is left.
pub fn crop(rect: Option<Rect>, scale: f32, width: u32, height: u32) -> Option<[u32; 4]> {
    let Some([x, y, w, h]) = rect else { return (width > 0 && height > 0).then_some([0, 0, width, height]) };
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    // (as: saturates, so the clamp is all a huge number needs)
    let edge = |v: f32, max: u32| (v as i64).clamp(0, i64::from(max)) as u32;
    let (x0, y0) = (edge((x * scale).floor(), width), edge((y * scale).floor(), height));
    let (x1, y1) = (edge(((x + w) * scale).ceil(), width), edge(((y + h) * scale).ceil(), height));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// One thing the app shows (tab.boxes): drawn over the tab while it is inspected.
#[derive(Clone, Debug, PartialEq)]
pub struct AppBox {
    pub id: String,
    pub label: String,
    pub rect: Rect,
}

/// At most `max` bytes, cut at a character, with "…" when cut.
fn capped(s: &str, max: usize) -> String {
    if s.len() <= max { s.into() } else { format!("{}…", &s[..s.floor_char_boundary(max)]) }
}

impl AppBox {
    /// What a comment on it names (app_comment_what, src/core/comments.odin).
    pub fn what(&self) -> String {
        let [x, y, w, h] = self.rect.map(|v| v as i64);
        format!("box {:?} ({:?}) at {x},{y} {w}×{h}", self.label, self.id)
    }
}

/// `{"boxes":[{id, label?, rect}]}`; entries without an id or a rect are left out. None: no list.
pub fn boxes(text: &str) -> Option<Vec<AppBox>> {
    let message: Value = serde_json::from_str(text).ok()?;
    let one = |v: &Value| {
        let id = v["id"].as_str().filter(|id| !id.is_empty())?;
        let label = v["label"].as_str().filter(|l| !l.is_empty()).unwrap_or(id);
        let rect = rect_of(&v["rect"]).filter(|[_, _, w, h]| *w > 0.0 && *h > 0.0)?;
        Some(AppBox { id: capped(id, METHOD_MAX), label: capped(label, LABEL_MAX), rect })
    };
    Some(message["boxes"].as_array()?.iter().filter_map(one).take(BOXES_MAX).collect())
}

/// The box at (x, y): the last listed, drawn on top.
pub fn box_at(boxes: &[AppBox], (x, y): (f32, f32)) -> Option<usize> {
    boxes.iter().rposition(|b| {
        let [bx, by, w, h] = b.rect;
        x >= bx && y >= by && x < bx + w && y < by + h
    })
}

/// The app's environment: Deckhand's without its own names and PI_KIT_*, then its socket and token
/// (`minted`: "K=V") and DECKHAND_APP=1, each also under its old PI_DESK_ name (env_names.odin).
pub fn child_env(base: &[(String, String)], minted: &[String]) -> Vec<(String, String)> {
    let own = minted.iter().filter_map(|e| e.split_once('=')).chain([("DECKHAND_APP", "1")]);
    let twins = own.flat_map(|(k, v)| [k.to_string(), k.replacen("DECKHAND_", "PI_DESK_", 1)].map(|k| (k, v.to_string())));
    let kept = base.iter().filter(|(k, _)| !deckhand_core_client::env::env_desk_owned(k) && !k.starts_with("PI_KIT_"));
    kept.cloned().chain(twins).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    // src/app_call_test.odin's cases
    #[test]
    fn a_call_checks_only_the_envelope() {
        for (method, params) in [("tab.describe", ""), ("game.get", r#"{"path":"square"}"#), ("tab.ping", ""), ("editor:spawn_entity", "{}"), ("a", " ")] {
            assert_eq!(call_check(method, params), Ok(()), "{method} {params}");
        }
        let long = "m".repeat(METHOD_MAX + 1);
        for method in ["", &long, "game get", "game.get\n", "game\"get", "ünïcode", ".get"] {
            assert_eq!(call_check(method, "").unwrap_err().1, "bad_args", "{method}");
        }
        for method in RESERVED.iter().map(|r| r.to_string()).chain(["TAB.Quit".into()]) {
            assert_eq!(call_check(&method, "").unwrap_err().1, "reserved", "{method}");
        }
        let big = format!(r#"{{"s":"{}"}}"#, "x".repeat(PARAMS_MAX));
        for params in [r#"{"id":1}"#, r#"{"v":1}"#, r#"{"type":1}"#, r#"{"\u0074ype":1}"#, "[1]", "{", r#"{"a":1}{"b":2}"#, "{\"a\":\n1}", "{\"a\":1,\r\"b\":2}", r#"{"a\u0000":1}"#, &big] {
            assert_eq!(call_check("game.set", params).unwrap_err().1, "bad_args", "{}", &params[..params.len().min(40)]);
        }
    }

    #[test]
    fn a_call_line_keeps_the_params_as_given() {
        assert_eq!(call_line("a5", "game.get", r#"{"path":"square","n":1e-20}"#), r#"{"id":"a5","v":1,"type":"game.get","path":"square","n":1e-20}"#);
        for empty in ["", "{}", " { } "] {
            assert_eq!(call_line("a6", "tab.describe", empty), r#"{"id":"a6","v":1,"type":"tab.describe"}"#);
        }
    }

    #[test]
    fn agent_input_is_one_marked_line() {
        assert_eq!(agent_input_line("{\"event\":\"key\",\n\"key\":\"w\"}").unwrap(), r#"{"v":1,"type":"input","source":"agent","event":"key", "key":"w"}"#);
        for bad in ["", "[]", "{}", r#"{"event":1}"#, r#"{"event":"key","source":"user"}"#, r#"{"event":"key","type":"x"}"#, r#"{"event":"key"} {}"#, r#"{"event":"key","a\u0000":1}"#] {
            assert!(agent_input_line(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn replies_are_passed_on_as_sent() {
        let ok = reply_result(&json!({"ok": true, "data": r#"{"f":1e-20,"n":12345678901234567890}"#}));
        assert!(ok.ok);
        assert_eq!(ok.data_text(), r#"{"f":1e-20,"n":12345678901234567890}"#);
        let err = reply_result(&json!({"ok": false, "error": "gone", "code": "gone", "data": "{}"}));
        assert_eq!((err.error.as_str(), err.data_text()), ("gone", r#"{"code":"gone"}"#));
        let more = reply_result(&json!({"ok": false, "error": "x", "code": "no_path", "data": r#"{"code":"no_path","at":"hpp"}"#}));
        assert_eq!(more.data_text(), r#"{"code":"no_path","at":"hpp"}"#);
    }

    #[test]
    fn a_bad_rect_is_not_the_whole_frame() {
        let ask = |rect: Value| shot_rect(&json!({"tab_id": 1, "rect": rect, "has_rect": true}));
        assert_eq!(ask(json!({"x": -5, "y": 0.5, "w": 10, "h": 20})), Ok(Some([-5.0, 0.5, 10.0, 20.0])), "cut off at the frame's edge");
        for (k, bad) in ["x", "y", "w", "h"].into_iter().flat_map(|k| [json!(null), json!("1"), json!(1e300), json!([])].map(|bad| (k, bad))) {
            let mut rect = json!({"x": 1, "y": 1, "w": 1, "h": 1});
            rect[k] = bad.clone();
            assert!(ask(rect).is_err(), "{k}: {bad}");
        }
        for bad in [json!(null), json!({}), json!([1, 1, 1, 1]), json!({"x": 0, "y": 0, "w": -1, "h": 1}), json!({"x": 0, "y": 0, "w": 1, "h": 0})] {
            assert!(ask(bad.clone()).is_err(), "{bad}");
        }
        assert_eq!(shot_rect(&json!({"rect": null, "has_rect": false})), Ok(None));
        assert_eq!(shot_rect(&json!({})), Ok(None));
    }

    // Whatever is asked, a crop is inside the frame and not empty.
    #[test]
    fn a_crop_stays_inside_the_frame() {
        assert_eq!(crop(None, 2.0, 640, 480), Some([0, 0, 640, 480]));
        assert_eq!(crop(None, 2.0, 0, 480), None);
        assert_eq!(crop(Some([10.0, 20.0, 30.0, 40.0]), 2.0, 640, 480), Some([20, 40, 60, 80]));
        assert_eq!(crop(Some([0.25, 0.25, 1.0, 1.0]), 2.0, 640, 480), Some([0, 0, 3, 3]), "whole pixels around it");
        let edges = [-1e30, -5.0, 0.0, 0.4, 3.0, 7.9, 8.0, 9.0, 1e30, f32::NAN];
        for x in edges {
            for w in edges {
                for scale in [0.5, 1.0, 2.0] {
                    if let Some([cx, cy, cw, ch]) = crop(Some([x, 0.0, w, 1.0]), scale, 8, 8) {
                        assert!(cw > 0 && ch > 0 && cx + cw <= 8 && cy + ch <= 8, "{x} {w} {scale}");
                    }
                }
            }
        }
    }

    #[test]
    fn boxes_are_read_capped_and_hit_from_the_top() {
        let text = r#"{"boxes":[{"id":"a","label":"wall","rect":{"x":0,"y":0,"w":10,"h":10}},{"id":"b","rect":{"x":5,"y":5,"w":10,"h":10}},
            {"label":"no id","rect":{"x":0,"y":0,"w":1,"h":1}},{"id":"c","rect":{"x":0,"y":0,"w":0,"h":1}},{"id":"d"},7]}"#;
        let list = boxes(text).unwrap();
        assert_eq!(list.iter().map(|b| b.label.as_str()).collect::<Vec<_>>(), ["wall", "b"]);
        assert_eq!([(2.0, 2.0), (6.0, 6.0), (15.0, 15.0), (-1.0, 0.0)].map(|p| box_at(&list, p)), [Some(0), Some(1), None, None]);
        assert_eq!(boxes(r#"{"boxes":[]}"#).unwrap(), []);
        assert!(boxes(r#"{"boxes":1}"#).is_none() && boxes("nope").is_none());
        let many = json!({"boxes": vec![json!({"id": "é".repeat(200), "rect": {"x":0,"y":0,"w":1,"h":1}}); 300]}).to_string();
        let many = boxes(&many).unwrap();
        assert!(many.len() == BOXES_MAX && many[0].id.len() <= METHOD_MAX + 3 && many[0].id.ends_with('…'));
    }

    #[test]
    fn the_app_gets_its_own_token_and_none_of_deckhands_names() {
        let base = [("PATH", "/bin"), ("DECKHAND_TOKEN", "old"), ("PI_DESK_X", "1"), ("PI_KIT_Y", "1"), ("DECKHAND_SIGN_IDENTITY", "me")].map(|(k, v)| (k.to_string(), v.to_string()));
        let env = child_env(&base, &["DECKHAND_SOCKET=/s=1".into(), "DECKHAND_TOKEN=new".into()]);
        let env: Vec<_> = env.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(
            env,
            [
                ("PATH", "/bin"),
                ("DECKHAND_SIGN_IDENTITY", "me"),
                ("DECKHAND_SOCKET", "/s=1"),
                ("PI_DESK_SOCKET", "/s=1"),
                ("DECKHAND_TOKEN", "new"),
                ("PI_DESK_TOKEN", "new"),
                ("DECKHAND_APP", "1"),
                ("PI_DESK_APP", "1")
            ]
        );
    }

    #[test]
    fn an_app_never_inherits_another_programs_deckhand_credentials() {
        let base = [
            ("DECKHAND_CONTROL_TOKEN", "old"),
            ("DECKHAND_CLAUDE_TOKEN", "old"),
            ("DECKHAND_SOCKET", "/old"),
            ("DECKHAND_SIGN_IDENTITY", "mine"),
        ].map(|(k, v)| (k.to_owned(), v.to_owned()));
        let minted = [
            "DECKHAND_SOCKET=/new".to_owned(),
            ["DECKHAND_TOKEN", "=new"].concat(),
        ];
        let env = child_env(&base, &minted);
        let has = |name: &str| env.iter().any(|(key, _)| key == name);
        assert!(!has("DECKHAND_CONTROL_TOKEN"));
        assert!(!has("DECKHAND_CLAUDE_TOKEN"));
        assert!(has("DECKHAND_SIGN_IDENTITY"));
        assert!(env.contains(&("DECKHAND_TOKEN".into(), "new".into())));
        assert!(env.contains(&("DECKHAND_SOCKET".into(), "/new".into())));
    }
}

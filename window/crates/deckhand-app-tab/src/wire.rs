//! What goes to and comes from an app (docs/ENGINE-BRIDGE.md §3–4), as text: the request line, its
//! checks, an agent's input, the boxes it lists, and a screenshot's crop. All pure.

use std::collections::BTreeMap;

use deckhand_protocol::error::{AppErrorDetail, Detail, ErrorCode, Refusal};
use deckhand_protocol::json::Json;
use deckhand_protocol::text::Secret;
use serde::Deserialize;
use serde_json::Value;

/// tab.boxes kept per tab, and bytes of a label.
const BOXES_MAX: usize = 256;
const LABEL_MAX: usize = 200;
/// ... and of its id.
const ID_MAX: usize = 64;

/// It isn't there to be asked.
pub fn gone(why: &str) -> Refusal {
    Refusal::new(ErrorCode::AppNotResponding, why)
}

/// The members of a checked JSON object's text, with a comma before them; "" for none.
fn members(object: &str) -> String {
    let body = object.trim().strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or("").trim();
    if body.is_empty() { String::new() } else { format!(",{body}") }
}

/// The request line: our id, the envelope's version, the method as `type`, then the params' fields
/// as given (JSON's own line breaks, between tokens, mean nothing: a line has none).
pub fn call_line(wire: &str, method: &str, params: &str) -> String {
    format!(r#"{{"id":"{wire}","v":1,"type":"{method}"{}}}"#, members(params)).replace(['\r', '\n'], " ")
}

/// One of an agent's events as the line for the app. The core has checked it: it is an object, and has none of the envelope's fields.
pub fn agent_input_line(event: &str) -> String {
    format!(r#"{{"v":1,"type":"input","source":"agent"{}}}"#, members(event)).replace(['\r', '\n'], " ")
}

/// What the app answered, as it wrote it, or its error with all that it said of it.
pub fn reply(result: Option<Json>) -> Result<Json, Refusal> {
    #[derive(Deserialize)]
    struct Said {
        ok: bool,
        error: Option<Value>,
        data: Option<Json>,
    }
    let broken = || Refusal::new(ErrorCode::AppError, "The app's answer isn't one.");
    let result = result.ok_or_else(broken)?;
    let said: Said = result.read().map_err(|_| broken())?;
    if said.ok {
        return Ok(said.data.unwrap_or_else(|| Json::of(&Value::Null).expect("it is JSON")));
    }
    let why = said.error.as_ref().and_then(Value::as_str).filter(|why| !why.trim().is_empty()).unwrap_or("The app refused it, and said no more.");
    Err(Refusal::new(ErrorCode::AppError, why).with(Detail::App(AppErrorDetail { data: result })))
}

/// `[x, y, w, h]` in the tab's logical px.
pub type Rect = [f32; 4];

fn rect_of(v: &Value) -> Option<Rect> {
    let n = |k: &str| v[k].as_f64().map(|n| n as f32).filter(|n| n.is_finite());
    Some([n("x")?, n("y")?, n("w")?, n("h")?])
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
    /// What a comment on it names.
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
        Some(AppBox { id: capped(id, ID_MAX), label: capped(label, LABEL_MAX), rect })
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

/// The app's environment: Deckhand's without its own names and `PI_KIT_*`, then what the core has for this start, its token among it, and `DECKHAND_APP=1`.
pub fn child_env(base: &[(String, String)], own: &BTreeMap<String, Secret>) -> Vec<(String, String)> {
    let kept = base.iter().filter(|(k, _)| !deckhand_core_client::env::env_desk_owned(k) && !k.starts_with("PI_KIT_") && !own.contains_key(k));
    let app = [("DECKHAND_APP", "1")].into_iter().filter(|(k, _)| !own.contains_key(*k)).map(|(k, v)| (k.into(), v.into()));
    kept.cloned().chain(own.iter().map(|(k, v)| (k.clone(), v.reveal().to_string()))).chain(app).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_call_line_keeps_the_params_as_given() {
        assert_eq!(call_line("a5", "game.get", r#"{"path":"square","n":1e-20}"#), r#"{"id":"a5","v":1,"type":"game.get","path":"square","n":1e-20}"#);
        for empty in ["", "{}", " { } "] {
            assert_eq!(call_line("a6", "tab.describe", empty), r#"{"id":"a6","v":1,"type":"tab.describe"}"#);
        }
    }

    #[test]
    fn agent_input_is_one_marked_line() {
        assert_eq!(agent_input_line("{\"event\":\"key\",\n\"key\":\"w\"}"), r#"{"v":1,"type":"input","source":"agent","event":"key", "key":"w"}"#);
    }

    #[test]
    fn replies_are_passed_on_as_sent() {
        let said = |text: &str| reply(Some(serde_json::from_str(text).unwrap()));
        assert_eq!(said(r#"{"ok":true,"data":{"f":1e-20,"n":12345678901234567890}}"#).unwrap().text(), r#"{"f":1e-20,"n":12345678901234567890}"#);
        assert_eq!(said(r#"{"ok":true}"#).unwrap().text(), "null");
        // an error with all that the app said of it, whatever it calls that
        let text = r#"{"ok":false,"error":"gone","code":"no_path","at":"hpp","n":1e400}"#;
        let why = said(text).unwrap_err();
        assert_eq!((why.code(), why.message()), (ErrorCode::AppError, "gone"));
        assert!(matches!(why.detail(), Some(Detail::App(it)) if it.data.text() == text), "{why:?}");
        for broken in [None, Some("7"), Some("{}"), Some(r#"{"ok":1}"#)] {
            assert_eq!(reply(broken.map(|it| serde_json::from_str(it).unwrap())).unwrap_err().code(), ErrorCode::AppError, "{broken:?}");
        }
        assert!(!said(r#"{"ok":false,"error":" "}"#).unwrap_err().message().trim().is_empty());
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
        assert!(many.len() == BOXES_MAX && many[0].id.len() <= ID_MAX + 3 && many[0].id.ends_with('…'));
    }

    #[test]
    fn an_app_gets_its_own_token_and_none_of_deckhands_names() {
        let pairs = |all: &[(&str, &str)]| all.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        let base = pairs(&[
            ("PATH", "/bin"),
            ("DECKHAND_TOKEN", "old"),
            ("DECKHAND_CONTROL_TOKEN", "old"),
            ("DECKHAND_CLAUDE_TOKEN", "old"),
            ("DECKHAND_SOCKET", "/old"),
            ("PI_KIT_Y", "1"),
            ("DECKHAND_SIGN_IDENTITY", "me"),
            ("LANG", "x"),
        ]);
        let own = [("DECKHAND_SOCKET", "/s=1"), ("DECKHAND_TOKEN", "new"), ("LANG", "y")].map(|(k, v)| (k.to_string(), Secret::new(v)));
        assert_eq!(child_env(&base, &own.into()), pairs(&[("PATH", "/bin"), ("DECKHAND_SIGN_IDENTITY", "me"), ("DECKHAND_SOCKET", "/s=1"), ("DECKHAND_TOKEN", "new"), ("LANG", "y"), ("DECKHAND_APP", "1")]));
    }
}

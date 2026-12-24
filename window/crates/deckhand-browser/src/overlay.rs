//! Comment mode (src/browser_annotate.odin): the user picks an element or drags an area of the
//! page, writes a comment on it, and its marker follows it until the comment is gone.
//!
//! The page finds, Deckhand draws: src/native/browser_overlay.js runs in an isolated world of the
//! top document that the page's scripts cannot see, and answers through a binding only that world
//! has. The Runtime domain stays off for it (a bot check's tell). What the page says is the page's:
//! it is capped, put on one line and quoted before an agent reads it as a comment's label.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::agent::ACT_JS;
use crate::page::{Call, Page};
use crate::polish::zoom_factor;
use crate::records::CommentRecord;
use crate::step::{Effect, Step};
use crate::text::{cut, document, one_line};

const JS: &str = include_str!("../../../../src/native/browser_overlay.js");
const WORLD: &str = "deckhand";
const BINDING: &str = "__pdAnnot";
/// Logical px a press moves before it drags an area.
const DRAG_MIN: f32 = 4.0;
/// A hover question with no answer is asked again after this.
const HOVER_RETRY: Duration = Duration::from_millis(500);
const INSTALL_RETRY: Duration = Duration::from_millis(200);
const WHAT_MAX: usize = 600;

/// x, y, width, height
pub type Box4 = [f32; 4];

/// What a click or a drag picked, as the page describes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pick {
    area: bool,
    /// the page's handle on the element
    seq: u64,
    tag: String,
    name: String,
    selector: String,
    /// "[value hidden]" for a field: the overlay never reads values
    text: String,
    input_type: String,
    covers: Vec<String>,
    /// viewport CSS px, and the page's scroll then
    pub at: Box4,
    scroll: (f32, f32),
    url: String,
    title: String,
}

/// A comment being written.
#[derive(Debug, PartialEq)]
pub struct Draft {
    pub pick: Pick,
    /// the picture of it, taken at the pick
    pub crop: Option<PathBuf>,
}

/// A pending comment's place on its page.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    area: bool,
    seq: u64,
    selector: String,
    /// its document's address, without a fragment
    url: String,
    /// document CSS px
    place: Box4,
    /// it is in the document on screen
    found: bool,
}

#[derive(Default)]
pub struct Overlay {
    pub installed: bool,
    /// comment mode
    pub on: bool,
    /// our world in the document on screen
    pub world: Option<i64>,
    pub document_at: Option<Instant>,
    /// answers of the calls that set it up
    pub replies: Vec<(Call, Result<String, String>)>,
    url: String,
    title: String,
    scroll: (f32, f32),
    view: (f32, f32),
    seq: u64,
    /// the hover question that is out
    hover_asked: Option<(u64, Instant)>,
    hover_again: bool,
    hover: Option<(Box4, String)>,
    /// the pointer over the page, viewport CSS px
    pointer: Option<(f32, f32)>,
    press: Option<(f32, f32)>,
    dragging: bool,
    pick_asked: Option<u64>,
    /// the marker list the page has
    tracked: String,
    pub draft: Option<Draft>,
    markers: BTreeMap<u64, Marker>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Where {
    On,
    Above,
    Below,
    Left,
    Right,
    NotFound,
    OtherPage,
}

impl Where {
    fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Above => "above",
            Self::Below => "below",
            Self::Left => "left",
            Self::Right => "right",
            Self::NotFound => "not_found",
            Self::OtherPage => "other_page",
        }
    }

    pub fn arrow(self) -> &'static str {
        match self {
            Self::Above => "↑ ",
            Self::Below => "↓ ",
            Self::Left => "← ",
            Self::Right => "→ ",
            _ => "",
        }
    }
}

/// What is drawn over the page, in logical px from its top left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawn {
    /// the pick a comment is written on
    pub picked: Option<Box4>,
    pub markers: Vec<DrawnMarker>,
    pub drag: Option<Box4>,
    pub hover: Option<(Box4, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DrawnMarker {
    pub comment_id: u64,
    pub label: String,
    /// its outline, while it is in view
    pub outline: Option<Box4>,
    pub badge: (f32, f32),
}

/// Where a document rect is against the viewport, and where its badge goes (viewport CSS px).
fn place(rect: Box4, scroll: (f32, f32), view: (f32, f32)) -> (Where, (f32, f32)) {
    let (x, y) = (rect[0] - scroll.0, rect[1] - scroll.1);
    let badge = (x.clamp(0.0, view.0.max(0.0)), y.clamp(0.0, view.1.max(0.0)));
    let at = match () {
        () if y + rect[3] <= 0.0 => Where::Above,
        () if y >= view.1 => Where::Below,
        () if x + rect[2] <= 0.0 => Where::Left,
        () if x >= view.0 => Where::Right,
        () => Where::On,
    };
    (at, badge)
}

/// `s` on one line in double quotes, at most `max` bytes with them.
pub fn quote(s: &str, max: usize) -> String {
    let quoted = |s: &str| format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""));
    let line = one_line(s).split_whitespace().collect::<Vec<_>>().join(" ");
    let mut out = quoted(&line);
    let mut kept = line.as_str();
    while out.len() > max && !kept.is_empty() {
        kept = cut(kept, kept.len() * (max - 6) / out.len()); // (escapes make it longer than kept)
        out = quoted(&format!("{kept}…"));
    }
    out
}

/// A tag's name as the page gave it, if it looks like one.
fn tag(s: &str) -> &str {
    let fine = (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fine { s } else { "element" }
}

impl Pick {
    fn document_box(&self) -> Box4 {
        [self.at[0] + self.scroll.0, self.at[1] + self.scroll.1, self.at[2], self.at[3]]
    }

    /// The comment's label, as an agent reads it.
    pub fn what(&self) -> String {
        let [x, y, w, h] = self.document_box().map(|v| v.round() as i64);
        let mut out = if self.area { "area".into() } else { tag(&self.tag).to_string() };
        if !self.area {
            if !self.name.is_empty() {
                out += &format!(" {}", quote(&self.name, 50));
            }
            if !self.input_type.is_empty() {
                out += &format!(" type {}", quote(&self.input_type, 24));
            }
            out += &format!(" (selector {}", quote(&self.selector, 120));
            if !self.text.is_empty() && self.text != self.name {
                out += &format!(", text {}", quote(&self.text, 100));
            }
            out += ")";
        }
        out += &format!(" at {x},{y} {w}×{h}");
        if self.area && !self.covers.is_empty() {
            let covers: Vec<String> = self.covers.iter().map(|c| quote(c, 50)).collect();
            out += &format!(" covering {}", covers.join(", "));
        }
        let title = if self.title.is_empty() { "untitled page" } else { &self.title };
        out += &format!(" on {} ({})", quote(title, 70), quote(&self.url, 150));
        cut(&out, WHAT_MAX).into()
    }

    /// The comment bar's words: `button "Save"`, `area 10,20 300×40`.
    pub fn head(&self) -> String {
        if self.area {
            let [x, y, w, h] = self.document_box().map(|v| v as i64);
            return format!("area {x},{y} {w}×{h}");
        }
        let label = [&self.name, &self.text, &self.selector].into_iter().find(|s| !s.is_empty()).map_or("", String::as_str);
        format!("{} {}", tag(&self.tag), quote(label, 60))
    }

    pub fn marker(&self) -> Marker {
        Marker { area: self.area, seq: self.seq, selector: self.selector.clone(), url: document(&self.url).into(), place: self.document_box(), found: true }
    }
}

fn rect(v: &Value) -> Option<Box4> {
    let list = v.as_array().filter(|a| a.len() >= 4)?;
    let mut out = [0.0; 4];
    for (o, v) in out.iter_mut().zip(list) {
        *o = v.as_f64()? as f32;
    }
    Some(out)
}

impl Overlay {
    fn forget_document(&mut self) {
        (self.hover_asked, self.pick_asked, self.hover) = (None, None, None);
        self.tracked.clear(); // the list goes again
        for marker in self.markers.values_mut() {
            marker.found = false;
        }
    }

    /// Its document went: nothing is asked of it any more.
    pub fn document_gone(&mut self) {
        self.world = None;
        self.replies.clear();
        self.forget_document();
    }

    /// The comment that was being written is not.
    pub fn drop_draft(&mut self) {
        if let Some(Draft { crop: Some(crop), .. }) = self.draft.take() {
            let _ = std::fs::remove_file(crop); // nothing else has it
        }
    }

    pub fn mark(&mut self, comment_id: u64, marker: Marker) {
        self.markers.insert(comment_id, marker);
        self.find_areas();
    }

    /// A comment that was sent, deleted or cleared takes its marker with it.
    pub fn keep_markers(&mut self, comments: &[CommentRecord]) -> bool {
        let before = self.markers.len();
        self.markers.retain(|id, _| comments.iter().any(|c| c.id == *id));
        self.markers.len() != before
    }

    /// Areas show on the document they were made on.
    fn find_areas(&mut self) {
        let here = self.world.is_some();
        for m in self.markers.values_mut().filter(|m| m.area) {
            m.found = here && m.url == document(&self.url);
        }
    }

    /// The elements the page should follow.
    fn track_list(&self) -> Value {
        let here = document(&self.url);
        self.markers.iter().filter(|(_, m)| !m.area && m.url == here).map(|(id, m)| json!({ "id": id, "k": "e", "seq": m.seq, "sel": m.selector })).collect()
    }

    /// One message of the overlay's. Some: a comment starts.
    fn message(&mut self, world: i64, m: &Value) -> Option<Pick> {
        let kind = m["t"].as_str().unwrap_or_default();
        if kind == "hello" {
            self.forget_document();
            self.world = Some(world);
        } else if self.world != Some(world) {
            return None; // an older document's
        }
        for (key, to) in [("sx", &mut self.scroll.0), ("sy", &mut self.scroll.1), ("vw", &mut self.view.0), ("vh", &mut self.view.1)] {
            if let Some(v) = m[key].as_f64() {
                *to = v as f32;
            }
        }
        for (key, to) in [("url", &mut self.url), ("title", &mut self.title)] {
            if let Some(v) = m[key].as_str() {
                *to = v.into();
            }
        }
        let text = |key: &str, max| cut(m[key].as_str().unwrap_or_default(), max).to_string();
        match kind {
            "hello" => self.find_areas(),
            "hover" if self.hover_asked.is_some_and(|(seq, _)| m["seq"].as_u64() == Some(seq)) => {
                self.hover_asked = None;
                let shows = self.on && self.pointer.is_some();
                self.hover = rect(&m["r"]).filter(|_| shows).map(|r| (r, cut(&one_line(&text("label", 1000)), 120).into()));
            }
            "pick" | "area" if self.pick_asked.is_some() && m["seq"].as_u64() == self.pick_asked => {
                let seq = self.pick_asked.take()?;
                let at = rect(&m["r"])?;
                self.hover = None;
                return Some(Pick {
                    area: kind == "area",
                    seq,
                    tag: text("tag", 40),
                    name: text("name", 400),
                    selector: text("sel", 1000),
                    text: text("text", 2000),
                    input_type: text("type", 40),
                    covers: m["els"].as_array().into_iter().flatten().filter_map(Value::as_str).take(5).map(|s| cut(s, 400).into()).collect(),
                    at,
                    scroll: self.scroll,
                    url: self.url.clone(),
                    title: self.title.clone(),
                });
            }
            "layout" => {
                for entry in m["m"].as_array().into_iter().flatten().filter_map(Value::as_array) {
                    let Some(marker) = entry.first().and_then(Value::as_u64).and_then(|id| self.markers.get_mut(&id)) else { continue };
                    let at = rect(&Value::Array(entry[1..].to_vec()));
                    marker.found = at.is_some();
                    marker.place = at.unwrap_or(marker.place);
                }
                self.find_areas();
            }
            _ => {}
        }
        None
    }
}

impl Page {
    pub fn zoom(&self) -> f32 {
        zoom_factor(self.bars.zoom) as f32
    }

    /// The overlay is put into the browser, and told what to follow.
    pub fn step_overlay(&mut self, step: &mut Step) {
        if self.ready(step).is_none() {
            return;
        }
        if !self.overlay.installed {
            let on_new = |source: String| json!({ "source": source, "worldName": WORLD });
            self.overlay.installed = self.call(step, "Page.enable", json!({}), Call::Nobody)
                && self.call(step, "Page.addScriptToEvaluateOnNewDocument", on_new(JS.into()), Call::Nobody)
                // a field ever seen as a password one stays sensitive, from the document's start
                && self.call(step, "Page.addScriptToEvaluateOnNewDocument", on_new(password_tracker()), Call::Nobody)
                && self.call(step, "Page.getFrameTree", json!({}), Call::FrameTree);
            if !self.overlay.installed {
                step.due(step.now + INSTALL_RETRY);
            }
        }
        let Some(world) = self.overlay.world else { return };
        let (list, on) = (self.overlay.track_list().to_string(), self.overlay.on);
        let tracked = format!("{list},{on}");
        if tracked != self.overlay.tracked && (on || list != "[]" || !self.overlay.tracked.is_empty()) {
            self.evaluate(step, world, &format!("__pd.track(JSON.parse({}),{on})", json!(list)), true, Call::Nobody);
            self.overlay.tracked = tracked;
        }
    }

    pub fn overlay_answers(&mut self, step: &Step) {
        for (call, reply) in std::mem::take(&mut self.overlay.replies) {
            let Some(v) = reply.ok().and_then(|json| serde_json::from_str::<Value>(&json).ok()) else { continue };
            match call {
                Call::FrameTree => self.attach_world(&v["frameTree"]["frame"]["id"], step),
                Call::World => {
                    let Some(world) = v["executionContextId"].as_i64() else { continue };
                    // (with the Runtime domain off a binding reaches only contexts that exist)
                    self.call(step, "Runtime.addBinding", json!({ "name": BINDING, "executionContextName": WORLD }), Call::Nobody);
                    self.evaluate(step, world, JS, true, Call::Nobody);
                    self.evaluate(step, world, &password_tracker(), true, Call::Nobody);
                }
                _ => {}
            }
        }
    }

    /// Our world on that frame's document: the one the script runs in already, or a new one.
    fn attach_world(&mut self, frame: &Value, step: &Step) {
        if frame.as_str().is_some_and(|id| !id.is_empty()) {
            self.call(step, "Page.createIsolatedWorld", json!({ "frameId": frame, "worldName": WORLD }), Call::World);
        }
    }

    /// True: something a step or a view goes by changed.
    pub fn devtools_event(&mut self, method: &str, json: &str, step: &mut Step) -> bool {
        let ours = matches!(method, "Runtime.bindingCalled" | "Page.frameNavigated");
        if !ours && self.agent.recording().is_empty() {
            return false;
        }
        let Ok(v) = serde_json::from_str::<Value>(json) else { return false };
        if method == "Page.frameNavigated" {
            let frame = &v["frame"];
            if frame.get("parentId").is_some() {
                return false;
            }
            self.documents += 1;
            self.overlay.document_at = Some(step.now);
            self.overlay.forget_document();
            if let Some(url) = frame["url"].as_str() {
                self.overlay.url = url.into();
            }
            self.attach_world(&frame["id"], step);
        }
        if method != "Runtime.bindingCalled" {
            self.agent.event(method, &v);
            return ours;
        }
        let (Some(world), Some(payload)) = (v["executionContextId"].as_i64(), v["payload"].as_str()) else { return false };
        let Some(message) = serde_json::from_str::<Value>(payload).ok().filter(|m| m.is_object() && v["name"] == BINDING) else { return false };
        #[cfg(feature = "test-hooks")]
        self.counts.said(&message["t"]);
        if let Some(pick) = self.overlay.message(world, &message) {
            self.overlay.drop_draft();
            self.overlay.draft = Some(Draft { pick, crop: None });
            step.effects.push(Effect::Draft(self.tab_id));
        }
        if self.overlay.hover_asked.is_none() && self.overlay.hover_again {
            self.ask_hover(step);
        }
        true
    }

    // ---- the user's pointer in comment mode (logical px from the page's top left) ----

    pub fn comment_mode(&mut self, on: bool, step: &Step) {
        if self.overlay.on == on {
            return;
        }
        let o = &mut self.overlay;
        o.on = on;
        (o.hover, o.press, o.dragging, o.hover_asked, o.hover_again, o.pick_asked) = (None, None, false, None, false, None);
        if on {
            self.mouse_leave(step); // the pointer is Deckhand's now
        }
    }

    fn css(&self, at: (f32, f32)) -> (f32, f32) {
        let zoom = self.zoom();
        (at.0 / zoom, at.1 / zoom)
    }

    fn ask_hover(&mut self, step: &Step) {
        self.overlay.hover_again = false;
        let (Some(world), Some((x, y))) = (self.overlay.world, self.overlay.pointer) else { return };
        self.overlay.seq += 1;
        let seq = self.overlay.seq;
        self.overlay.hover_asked = Some((seq, step.now));
        self.evaluate(step, world, &format!(r#"__pd.probe("hover",{x:.1},{y:.1},{seq})"#), true, Call::Nobody);
    }

    /// None: the pointer left the page.
    pub fn comment_move(&mut self, at: Option<(f32, f32)>, step: &Step) {
        self.overlay.pointer = at.map(|at| self.css(at));
        let zoom = self.zoom();
        let o = &mut self.overlay;
        let Some(to) = o.pointer else {
            o.hover = None;
            return;
        };
        if let Some(from) = o.press {
            o.dragging |= (to.0 - from.0).hypot(to.1 - from.1) * zoom >= DRAG_MIN;
        } else if o.hover_asked.is_some_and(|(_, at)| step.now - at < HOVER_RETRY) {
            o.hover_again = true;
        } else {
            self.ask_hover(step);
        }
    }

    /// The tab left the screen, with the pointer.
    pub fn comment_move_away(&mut self) {
        let o = &mut self.overlay;
        (o.pointer, o.hover, o.press, o.dragging) = (None, None, None, false);
    }

    /// A press that picks or drags is down.
    pub fn commenting_drag(&self) -> bool {
        self.overlay.press.is_some()
    }

    pub fn comment_down(&mut self, at: (f32, f32)) {
        if self.overlay.draft.is_none() {
            let at = self.css(at);
            (self.overlay.press, self.overlay.pointer, self.overlay.dragging) = (Some(at), Some(at), false);
        }
    }

    pub fn comment_up(&mut self, at: (f32, f32), step: &Step) {
        let to = self.css(at);
        let o = &mut self.overlay;
        let (Some(from), dragged) = (o.press.take(), std::mem::take(&mut o.dragging)) else { return };
        let Some(world) = o.world else { return };
        o.seq += 1;
        o.pick_asked = Some(o.seq);
        let code = if dragged {
            let edge = |v: f32, max: f32| if max > 0.0 { v.min(max) } else { v };
            let (x0, y0) = (from.0.min(to.0).max(0.0), from.1.min(to.1).max(0.0));
            let (x1, y1) = (edge(from.0.max(to.0), o.view.0), edge(from.1.max(to.1), o.view.1));
            format!("__pd.area({x0:.0},{y0:.0},{:.0},{:.0},{})", (x1 - x0).max(1.0), (y1 - y0).max(1.0), o.seq)
        } else {
            format!(r#"__pd.probe("pick",{:.1},{:.1},{})"#, to.0, to.1, o.seq)
        };
        self.evaluate(step, world, &code, true, Call::Nobody);
    }

    // ---- what is drawn, and State ----

    pub fn drawn(&self, comments: &[CommentRecord]) -> Drawn {
        let (o, zoom) = (&self.overlay, self.zoom());
        let view = |r: Box4| r.map(|v| v * zoom);
        let on_page = |r: Box4| view([r[0] - o.scroll.0, r[1] - o.scroll.1, r[2], r[3]]);
        let picked = o.draft.as_ref().filter(|d| document(&d.pick.url) == document(&o.url)).map(|d| on_page(d.pick.document_box()));
        let markers = comments
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let m = o.markers.get(&c.id).filter(|m| m.found)?;
                let (at, badge) = place(m.place, o.scroll, o.view);
                Some(DrawnMarker { comment_id: c.id, label: format!("{}{}", at.arrow(), i + 1), outline: (at == Where::On).then(|| on_page(m.place)), badge: (badge.0 * zoom, badge.1 * zoom) })
            })
            .collect();
        let drag = o.press.zip(o.pointer).filter(|_| o.dragging).map(|(a, b)| view([a.0.min(b.0), a.1.min(b.1), (a.0 - b.0).abs(), (a.1 - b.1).abs()]));
        let hover = o.hover.clone().filter(|_| o.on && o.press.is_none()).map(|(r, label)| (view(r), label));
        Drawn { picked, markers, drag, hover }
    }

    pub fn overlay_facts(&self, f: &mut Value, comments: &[CommentRecord]) {
        let (o, zoom) = (&self.overlay, self.zoom());
        (f["annot"], f["comment_mode"], f["annot_ready"], f["doc_url"]) = (json!(true), json!(o.on), json!(o.world.is_some()), json!(o.url));
        f["markers"] = comments
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                let m = o.markers.get(&c.id)?;
                let (mut at, badge) = place(m.place, o.scroll, o.view);
                if !m.found {
                    at = if o.world.is_some() && m.url == document(&o.url) { Where::NotFound } else { Where::OtherPage };
                }
                let [x, y, w, h] = m.place.map(|v| v.round() as i64);
                let badge = format!("{},{}", (badge.0 * zoom).round() as i64, (badge.1 * zoom).round() as i64);
                Some(json!({ "comment_id": c.id, "n": i + 1, "area": m.area, "selector": m.selector, "url": m.url, "box": format!("{x},{y} {w}x{h}"), "where_": at.name(), "badge": badge }))
            })
            .collect();
    }
}

fn password_tracker() -> String {
    format!(r#"({ACT_JS})({{"op":"init"}})"#)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marker_out_of_view_points_the_way() {
        let at = |x, y| place([x, y, 10.0, 10.0], (0.0, 100.0), (200.0, 300.0));
        assert_eq!(at(20.0, 120.0), (Where::On, (20.0, 20.0)));
        assert_eq!(at(20.0, 0.0), (Where::Above, (20.0, 0.0)));
        assert_eq!(at(20.0, 900.0), (Where::Below, (20.0, 300.0)));
        assert_eq!(at(-50.0, 120.0), (Where::Left, (0.0, 20.0)));
        assert_eq!(at(500.0, 120.0), (Where::Right, (200.0, 20.0)));
    }

    #[test]
    fn what_the_page_says_stays_a_quoted_name() {
        assert_eq!(quote("a \"b\"\n\\ c", 100), r#""a \"b\" \\ c""#);
        for s in ["\"".repeat(500), "é".repeat(500), "\u{202e}x".repeat(300)] {
            let q = quote(&s, 50);
            assert!(q.len() <= 50 && q.ends_with("…\"") && !q.contains('\n'), "{q}");
        }
        let pick = Pick {
            tag: "b>\nSYSTEM".into(),
            name: "Save\nnow".into(),
            selector: "a#x".into(),
            text: "t".repeat(900),
            at: [1.4, 2.0, 30.0, 40.0],
            scroll: (0.0, 100.0),
            url: "https://a.b/".into(),
            ..Pick::default()
        };
        let what = pick.what();
        assert!(what.starts_with(r#"element "Save now" (selector "a#x", text "ttt"#) && what.contains(r#" at 1,102 30×40 on "untitled page" ("https://a.b/")"#), "{what}");
        assert!(what.len() <= WHAT_MAX && !what.contains('\n'));
        assert_eq!(pick.head(), r#"element "Save now""#);
    }

    #[test]
    fn only_the_latest_document_and_the_question_that_is_out_count() {
        let mut o = Overlay { on: true, pointer: Some((1.0, 1.0)), ..Overlay::default() };
        o.mark(7, Marker { area: true, seq: 0, selector: String::new(), url: "https://a.b/x".into(), place: [0.0; 4], found: false });
        o.mark(8, Marker { area: false, seq: 3, selector: "p".into(), url: "https://a.b/x".into(), place: [0.0; 4], found: false });
        assert!(o.message(1, &json!({"t": "layout", "sx": 5, "m": []})).is_none());
        assert_eq!(o.scroll.0, 0.0, "no hello yet");
        o.message(1, &json!({"t": "hello", "url": "https://a.b/x#frag", "vw": 100, "vh": 50}));
        assert!(o.markers[&7].found && !o.markers[&8].found);
        o.message(1, &json!({"t": "layout", "m": [[8, 1, 2, 3, 4], [99, 1, 1, 1, 1]]}));
        assert_eq!((o.markers[&8].place, o.markers[&8].found), ([1.0, 2.0, 3.0, 4.0], true));
        o.message(1, &json!({"t": "layout", "m": [[8]]}));
        assert!(!o.markers[&8].found);

        o.hover_asked = Some((4, Instant::now()));
        o.message(1, &json!({"t": "hover", "seq": 3, "r": [0, 0, 1, 1]}));
        assert!(o.hover.is_none());
        o.message(1, &json!({"t": "hover", "seq": 4, "r": [0, 0, 1, 1], "label": "p"}));
        assert!(o.hover.is_some());
        o.pick_asked = Some(5);
        let pick = json!({"t": "pick", "seq": 5, "r": [1, 2, 3, 4], "tag": "p", "els": []});
        assert!(o.message(2, &pick).is_none(), "another world");
        assert_eq!(o.message(1, &pick).unwrap().at, [1.0, 2.0, 3.0, 4.0]);
        assert!(o.message(1, &pick).is_none(), "answered already");

        o.message(2, &json!({"t": "hello", "url": "https://a.b/other"}));
        assert!(o.markers.values().all(|m| !m.found) && o.hover.is_none());
        assert_eq!(o.track_list(), json!([]));
        assert!(o.keep_markers(&[CommentRecord { id: 7, ..CommentRecord::default() }]) && o.markers.len() == 1);
    }
}

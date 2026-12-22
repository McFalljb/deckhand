//! Agents act on pages (src/browser_act.odin, which has the whole story): click, type, press,
//! scroll, select, hover, upload.
//!
//! The input is the DevTools protocol's Input domain, never the engine's host input: that is the
//! user's. Targets are found and fields checked by src/native/browser_act.js in the overlay's
//! isolated world, one check right before each input. Keys that type go to plain text fields only,
//! nothing goes to a password, card or one-time-code field, and nothing more goes once the page is
//! another. An upload asks the user on the tab's bar first. A tab's actions run one at a time.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use deckhand_wire::msg::TabHostCaller;
use deckhand_wire::result::CommandResult;
use serde_json::{Value, json};

use crate::agent::{ACT_JS, Doing, is_agent, unsupported_selector};
use crate::command::{Command, Target, done, pending, refused};
use crate::keys::{Chord, ChordKind, chords};
use crate::page::{Answer, Call, Page, evaluated, string_value};
use crate::step::{Effect, Step};
use crate::text::{act_allowed, cut, masked, origin, selector_ok};

/// From when it was accepted: its time in the queue counts.
const TIMEOUT: Duration = Duration::from_secs(30);
const UPLOAD_WAIT: Duration = Duration::from_secs(120);
/// After the input: a navigation, a download or a dialog starts.
const SETTLE: Duration = Duration::from_millis(300);
/// A navigation the action started: its load.
const NAV_WAIT: Duration = Duration::from_secs(5);
const KEY_GAP: Duration = Duration::from_millis(50);
/// After an Enter: a form it submitted starts navigating.
const ENTER_GAP: Duration = Duration::from_millis(300);
/// The tab still counts as used by an agent.
const LINGER: Duration = Duration::from_secs(5);
const TEXT_MAX: usize = 5000;
const FAR: f32 = 100_000.0;
const MARK_FOR: Duration = Duration::from_millis(800);

const SENSITIVE: &str =
    "this is a password, card or one-time-code field (or inside one): agents never type, press keys or choose there. Ask the user to press Take over on the page and enter it themselves";

#[derive(Debug)]
enum Kind {
    Click { button: usize, double: bool, mods: u32 },
    Hover,
    Scroll { dx: f32, dy: f32 },
    Type { text: String, clear: bool, submit: bool },
    Press(Vec<Chord>),
    Select { by: &'static str, value: String },
    Upload { paths: Vec<PathBuf>, who: String },
}

impl Kind {
    fn name(&self) -> &'static str {
        match self {
            Self::Click { .. } => "click",
            Self::Hover => "hover",
            Self::Scroll { .. } => "scroll",
            Self::Type { .. } => "type",
            Self::Press(_) => "press",
            Self::Select { .. } => "select",
            Self::Upload { .. } => "upload",
        }
    }

    fn noun(&self) -> &'static str {
        match self {
            Self::Type { .. } => "typing",
            Self::Press(_) => "keys",
            Self::Scroll { .. } => "scrolling",
            Self::Select { .. } => "choice",
            other => other.name(),
        }
    }

    fn doing(&self) -> Doing {
        match self {
            Self::Click { .. } => Doing::Clicking,
            Self::Hover => Doing::Hovering,
            Self::Scroll { .. } => Doing::Scrolling,
            Self::Type { .. } => Doing::Typing,
            Self::Press(_) => Doing::Pressing,
            Self::Select { .. } => Doing::Choosing,
            Self::Upload { .. } => Doing::Uploading,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    /// its turn, the page and its isolated world
    Page,
    /// the target is looked for
    Locate,
    /// scroll offsets before a wheel, or before the target comes into view
    ScrollBefore,
    /// the focused element, right before the next input
    Check,
    /// input is on its way
    Send,
    /// between two chords
    Gap(Instant),
    /// what the input started
    Settle(Instant),
    ScrollAfter,
    /// the upload bar asks the user
    Bar,
    /// the file input as an object
    FileInput,
}

/// The page an action started on.
#[derive(Debug, Default)]
struct Origin {
    url: String,
    navigations: u64,
    documents: u64,
    world: i64,
    /// a download that asked already
    ask: Option<u32>,
}

#[derive(Debug)]
pub struct Act {
    pub id: u64,
    pub request_id: u64,
    pub caller: TabHostCaller,
    kind: Kind,
    target: Target,
    stage: Stage,
    active: bool,
    deadline: Instant,
    /// a question is out
    asked: bool,
    reply: Option<Result<String, String>>,
    /// input events not answered yet, and the first one's failure
    outstanding: usize,
    send_error: Option<String>,
    from: Origin,
    /// the target as the page described it
    hit: Value,
    at: (f64, f64),
    chosen: Value,
    scroll: Value,
    inserted: bool,
    submitted: bool,
    pressed: usize,
    /// a file chooser opened under it (and was cancelled)
    pub file_dialog: bool,
    /// a popup its input opened
    pub popup: Option<u64>,
    /// the clipboard's count when its input first went
    clipboard: Option<isize>,
    upload_origin: String,
    /// ...as the page itself says it
    page_origin: Value,
}

impl Act {
    pub fn answered(&mut self, call: Call, reply: Result<String, String>) {
        if matches!(call, Call::Input(_)) {
            self.outstanding = self.outstanding.saturating_sub(1);
            if let Err(why) = reply {
                self.send_error.get_or_insert(cut(&why, 300).into());
            }
        } else {
            self.reply = Some(reply);
        }
    }

    pub fn asks_user(&self) -> bool {
        self.stage == Stage::Bar
    }

    pub fn wakes(&self) -> bool {
        self.active && !self.asks_user()
    }

    /// A scroll that only brings its target into view.
    fn scrolls_into_view(&self) -> bool {
        matches!(self.kind, Kind::Scroll { dx, dy } if dx == 0.0 && dy == 0.0) && !self.target.selector.is_empty()
    }

    fn clipboard_changed(&self, step: &Step) -> bool {
        self.clipboard.is_some() && step.engine.clipboard_count().is_some_and(|now| Some(now) != self.clipboard)
    }

    /// The first question: its target.
    fn locate(&self) -> Value {
        let sel = &self.target.selector;
        let mut ask = match &self.kind {
            Kind::Click { .. } | Kind::Hover => json!({ "op": "target", "need": "any" }),
            Kind::Scroll { .. } if !sel.is_empty() => json!({ "op": "target", "need": "any", "scroll": self.scrolls_into_view() }),
            Kind::Scroll { .. } if !self.target.has_xy => json!({ "op": "target", "need": "any", "center": true }),
            Kind::Scroll { .. } => json!({ "op": "target", "need": "any" }),
            Kind::Type { .. } | Kind::Press(_) if sel.is_empty() => return json!({ "op": "check" }),
            Kind::Type { .. } => json!({ "op": "target", "focus": true, "need": "field" }),
            Kind::Press(_) => json!({ "op": "target", "focus": true, "need": "any" }),
            Kind::Select { by, value } => json!({ "op": "select", *by: value }),
            Kind::Upload { .. } => json!({ "op": "target", "need": "file", "scroll": false }),
        };
        if !sel.is_empty() {
            ask["sel"] = json!(sel);
        } else if self.target.has_xy {
            (ask["x"], ask["y"]) = (json!(self.target.x), json!(self.target.y));
        }
        ask
    }

    fn changed(&self) -> CommandResult {
        let sent = match &self.kind {
            Kind::Type { .. } if self.submitted => " after the text and Enter".into(),
            Kind::Type { .. } if self.inserted => " after the text was inserted".into(),
            Kind::Type { .. } => " before anything was typed".into(),
            Kind::Press(chords) => format!(" after {} of {} chords", self.pressed, chords.len()),
            _ => ": nothing was sent".into(),
        };
        refused("page_changed", format!("the page navigated or changed during the action{sent}; nothing more was sent (read the page again before acting)"))
    }
}

/// Why the focused element (browser_act.js's check) does not take this input.
fn refusal(kind: &str, plain: bool, want: ChordKind) -> Option<(&'static str, &'static str)> {
    match (want, kind) {
        (ChordKind::Navigation, _) | (_, "text") => None,
        (_, "frame") => Some((
            "frame_focused",
            "focus is inside an embedded frame, which Deckhand cannot check for password or card fields: nothing was sent there. Ask the user to press Take over and type there themselves",
        )),
        (_, "sensitive") => Some(("sensitive_field", SENSITIVE)),
        (_, "opaque") => {
            Some(("not_a_field", "focus is on an element Deckhand cannot look inside (a custom element with a closed shadow root, or an unknown one): agents only type into plain text fields"))
        }
        (ChordKind::Text, "none") => Some(("not_a_field", "nothing that takes text has focus (the page itself, a button or a link): pass selector (a text field) or click one first")),
        (ChordKind::Text, _) => Some(("not_a_field", "the focused element is not a plain text field (text, search, email, url, tel or number input, a textarea, or editable content)")),
        // Backspace, a shortcut: a field, the page itself, a button or a link
        (ChordKind::Other, "none") if !plain => Some((
            "not_a_field",
            "focus is on an element Deckhand cannot classify (not a field, the page itself, a button or a link): keys like Backspace or shortcuts are not sent there; click a field or the page first",
        )),
        (ChordKind::Other, _) => None,
    }
}

fn check_target(t: &Target, needed: bool) -> Result<(), CommandResult> {
    if !t.selector.is_empty() && t.has_xy {
        return Err(refused("bad_args", "a target is selector or x,y, not both"));
    }
    if needed && t.selector.is_empty() && !t.has_xy {
        return Err(refused("bad_args", "a target is needed: selector (a ref=eN or a simple selector) or x,y"));
    }
    if !t.selector.is_empty() && !selector_ok(&t.selector) {
        return Err(unsupported_selector());
    }
    if t.has_xy && !((0.0..=FAR).contains(&t.x) && (0.0..=FAR).contains(&t.y)) {
        return Err(refused("bad_args", "x,y are the page's CSS px from the viewport's top-left (not negative)"));
    }
    Ok(())
}

fn by_selector(selector: String, needed: bool) -> Result<Target, CommandResult> {
    if needed && selector.is_empty() {
        return Err(refused("bad_args", "selector is needed (a ref=eN or a simple selector)"));
    }
    let target = Target { selector, ..Target::default() };
    check_target(&target, false).map(|()| target)
}

/// What a command asks for, its arguments checked.
fn read(command: Command, caller: &TabHostCaller, who: &str, step: &Step) -> Result<(Kind, Target), CommandResult> {
    let bad = |why: &str| Err(refused("bad_args", why));
    Ok(match command {
        Command::BrowserClick { target, button, double, modifiers, .. } => {
            check_target(&target, true)?;
            let button = ["left", "right", "middle"].iter().position(|b| *b == button).unwrap_or(0);
            (Kind::Click { button, double, mods: modifiers }, target)
        }
        Command::BrowserHover { target, .. } => {
            check_target(&target, true)?;
            (Kind::Hover, target)
        }
        Command::BrowserScroll { target, dx, dy, .. } => {
            check_target(&target, false)?;
            if target.selector.is_empty() && dx == 0.0 && dy == 0.0 {
                return bad("nothing to scroll: dx or dy (CSS px), or a selector to bring into view");
            }
            if !(dx.abs() <= FAR && dy.abs() <= FAR) {
                return bad("dx and dy are at most 100000 px");
            }
            (Kind::Scroll { dx, dy }, target)
        }
        Command::BrowserType { selector, text, clear, submit, .. } => {
            let target = by_selector(selector, false)?;
            if text.is_empty() && !submit && !clear {
                return bad("text is needed");
            }
            if text.len() > TEXT_MAX {
                return bad(&format!("text is at most {TEXT_MAX} bytes a call"));
            }
            (Kind::Type { text, clear, submit }, target)
        }
        Command::BrowserPress { selector, keys, .. } => {
            let target = by_selector(selector, false)?;
            (Kind::Press(chords(&keys).map_err(|why| refused("bad_keys", why))?), target)
        }
        Command::BrowserSelect { selector, label, value, has_label, has_value, .. } => {
            let target = by_selector(selector, true)?;
            if has_label == has_value {
                return bad("label or value is needed (one of them)");
            }
            (if has_label { Kind::Select { by: "label", value: label } } else { Kind::Select { by: "value", value } }, target)
        }
        Command::BrowserUpload { selector, paths, .. } => {
            let paths = step.places.check(&paths).map_err(|(code, why)| refused(code, why))?;
            let target = by_selector(selector, true)?;
            let session = step.sessions.iter().find(|s| caller.kind == "panel" && s.panes.contains_key(&caller.tab_id));
            let who = session.map_or_else(|| who.into(), |s| format!("{who} in “{}”", s.title));
            (Kind::Upload { paths, who }, target)
        }
        _ => return Err(CommandResult::fail("not a browser action")),
    })
}

fn mouse(kind: &str, at: (f64, f64), button: usize, clicks: u32, mods: u32) -> (&'static str, Value) {
    let round = |v: f64| (v * 100.0).round() / 100.0;
    let down = kind == "mousePressed";
    let name = if kind == "mouseMoved" { "none" } else { ["left", "right", "middle"][button] };
    ("Input.dispatchMouseEvent", json!({ "type": kind, "x": round(at.0), "y": round(at.1), "button": name, "buttons": if down { 1 << button } else { 0 }, "clickCount": clicks, "modifiers": mods }))
}

enum Next {
    Wait,
    /// the stage moved on: look at it now
    Again,
    Done(CommandResult),
}

fn ended(code: &str, why: impl Into<String>) -> Next {
    Next::Done(refused(code, why))
}

impl Page {
    pub fn act_command(&mut self, command: Command, caller: &TabHostCaller, request_id: u64, step: &mut Step) -> Answer {
        if let Some(refusal) = self.agent.refusal(caller) {
            return refusal.into();
        }
        if self.upload_asking().is_some() {
            return refused("busy", "the upload bar on this tab is asking the user: wait for their answer (the upload's own result), then act").into();
        }
        if !act_allowed(&self.url) {
            return refused("page_not_allowed", "agents do not act on this page (file:, chrome:, devtools: and other browser pages are the user's)").into();
        }
        let (kind, target) = match read(command, caller, self.agent.who_is(caller), step) {
            Ok(read) => read,
            Err(refusal) => return refusal.into(),
        };
        // an agent's input is never the user's gesture: one just made is not left for it
        self.input_at = None;
        self.agent.touch(caller, kind.doing(), step.now);
        let wait = TIMEOUT + if matches!(kind, Kind::Upload { .. }) { UPLOAD_WAIT + TIMEOUT } else { Duration::ZERO };
        self.next_act += 1;
        self.acts.push_back(Act {
            id: self.next_act,
            request_id,
            caller: caller.clone(),
            kind,
            target,
            stage: Stage::Page,
            active: false,
            deadline: step.now + TIMEOUT,
            asked: false,
            reply: None,
            outstanding: 0,
            send_error: None,
            from: Origin::default(),
            hit: Value::Null,
            at: (0.0, 0.0),
            chosen: Value::Null,
            scroll: Value::Null,
            inserted: false,
            submitted: false,
            pressed: 0,
            file_dialog: false,
            popup: None,
            clipboard: None,
            upload_origin: String::new(),
            page_origin: Value::Null,
        });
        Answer { wait_ms: wait.as_millis() as u64, ..Answer::from(pending()).changed() }
    }

    pub fn upload_asking(&self) -> Option<&Act> {
        self.acts.front().filter(|a| a.asks_user())
    }

    /// The upload bar's words: who asks, the files as the user knows them, and where they go.
    pub fn upload_words(&self, places: &crate::files::Places) -> Option<(String, String, String)> {
        let act = self.upload_asking()?;
        let Kind::Upload { paths, who } = &act.kind else { return None };
        let files: Vec<String> = paths.iter().map(|p| places.shown(p)).collect();
        Some((who.clone(), files.join(", "), act.upload_origin.clone()))
    }

    /// State has the files' names only.
    pub fn upload_facts(&self) -> Option<Value> {
        let Kind::Upload { paths, who } = &self.upload_asking()?.kind else { return None };
        Some(json!({ "files": names(paths), "who": who }))
    }

    pub fn answer_upload(&mut self, allow: bool, step: &mut Step) -> Answer {
        let Some(mut act) = self.acts.pop_front_if(|a| a.asks_user()) else { return CommandResult::fail("no upload is asking on this tab").into() };
        let Kind::Upload { paths, .. } = &act.kind else { unreachable!("only an upload asks") };
        let paths_now: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let refusal = if !allow {
            eprintln!("[browser] tab {}: upload blocked by the user", self.tab_id);
            Some(refused("upload_blocked", "the user pressed Block on the upload bar: nothing was sent"))
        } else if let Err((code, why)) = step.places.check(&paths_now) {
            Some(refused(code, format!("{why} (checked again at Allow): nothing was sent")))
        } else if origin(&self.url) != act.upload_origin {
            Some(refused("page_changed", "the page moved to another site while the upload bar asked: nothing was sent"))
        } else {
            None
        };
        match refusal {
            Some(refusal) => self.act_ended(act, refusal, step),
            None => {
                eprintln!("[browser] tab {}: upload allowed by the user ({} files)", self.tab_id, paths_now.len());
                act.stage = Stage::FileInput;
                act.deadline = step.now + TIMEOUT;
                self.acts.push_front(act);
            }
        }
        Answer::from(CommandResult::ok()).changed()
    }

    /// Its answer goes (it is off the queue already). A clipboard the page changed meanwhile is told
    /// to the user, and nothing is put back: it may hold what a password manager just cleared.
    pub fn act_ended(&mut self, act: Act, result: CommandResult, step: &mut Step) {
        if act.clipboard_changed(step) {
            let from = Some(&act.upload_origin).filter(|o| !o.is_empty()).cloned().unwrap_or_else(|| origin(&act.from.url));
            let agent = if is_agent(&act.caller) { self.agent.who_is(&act.caller) } else { "an agent" };
            let told = format!("{} changed your clipboard during {agent}'s {}", if from.is_empty() { "The page" } else { &from }, act.kind.noun());
            eprintln!("[browser] tab {}: {told}", self.tab_id);
            step.effects.push(Effect::Toast(told));
        }
        self.acted = Some(step.now);
        self.agent.linger(step.now);
        let private = result.ok;
        step.finish(act.request_id, result, private);
    }

    /// Whether a file chooser the page opens now is an agent's doing.
    pub fn act_owns_choosers(&self, step: &mut Step) -> bool {
        match self.acts.front() {
            Some(act) => act.wakes(),
            // one its click opened late, unless the user clicked or typed since
            None => self.acted.is_some_and(|at| !step.since(at, LINGER) && self.input_at.is_none_or(|input| input < at)),
        }
    }

    /// An agent acts here, or did a moment ago.
    pub fn agent_acts(&self) -> bool {
        !self.acts.is_empty() || self.acted.is_some()
    }

    pub fn step_acts(&mut self, step: &mut Step) {
        self.mark.take_if(|(at, _)| step.since(*at, MARK_FOR));
        while let Some(mut act) = self.acts.pop_front() {
            act.active = true;
            let next = loop {
                match self.act_step(&mut act, step) {
                    Next::Again => {}
                    next => break next,
                }
            };
            match next {
                Next::Done(result) => self.act_ended(act, result, step),
                _ => {
                    self.acts.push_front(act);
                    break;
                }
            }
        }
        // (those that wait have deadlines of their own)
        while let Some(i) = self.acts.iter().skip(1).position(|a| step.due(a.deadline)) {
            if let Some(act) = self.acts.remove(i + 1) {
                self.act_ended(act, refused("timeout", "the action waited too long (queued behind others, or the page not ready): nothing was sent"), step);
            }
        }
        if self.acts.is_empty() {
            self.acted.take_if(|at| step.since(*at, LINGER));
        }
    }

    fn ask(&mut self, act: &mut Act, step: &Step, world: i64, question: &Value, by_value: bool) -> Next {
        act.asked = self.evaluate(step, world, &format!("({ACT_JS})({question})"), by_value, Call::Act(act.id));
        if act.asked { Next::Wait } else { ended("page_error", "the page could not be asked") }
    }

    fn check(&mut self, act: &mut Act, step: &Step, world: i64) -> Next {
        act.stage = Stage::Check;
        let select = matches!(act.kind, Kind::Type { clear: true, .. }) && !act.inserted;
        self.ask(act, step, world, &if select { json!({ "op": "check", "select": true }) } else { json!({ "op": "check" }) }, true)
    }

    /// One step's input, all at once: the page takes it in order.
    fn send(&mut self, act: &mut Act, step: &Step, calls: Vec<(&str, Value)>) -> Next {
        act.clipboard = act.clipboard.or_else(|| step.engine.clipboard_count());
        act.stage = Stage::Send;
        act.outstanding = 0;
        for (method, params) in calls {
            if !self.call(step, method, params, Call::Input(act.id)) {
                return ended("page_error", "the input could not be sent");
            }
            act.outstanding += 1;
        }
        Next::Wait
    }

    /// Another document, or on its way to one. An address changed within the document is the same
    /// page.
    fn page_changed(&self, act: &Act) -> bool {
        let from = &act.from;
        self.documents != from.documents || self.navigations != from.navigations || origin(&self.url) != origin(&from.url) || self.overlay.world != Some(from.world)
    }

    fn act_step(&mut self, act: &mut Act, step: &mut Step) -> Next {
        let late = step.due(act.deadline);
        if act.file_dialog {
            return ended("use_browser_upload", "the click opened the system's file chooser, which agents never get (it was cancelled): use browser_upload with the file input's selector");
        }
        if act.stage == Stage::Bar {
            if self.documents != act.from.documents || self.url != act.from.url {
                return ended("page_changed", "the page navigated while the upload waited for the user: nothing was sent");
            }
            if late {
                return ended("waiting_for_user", format!("the user did not answer the upload bar in {} s: nothing was sent (ask the user, then try again)", UPLOAD_WAIT.as_secs()));
            }
            return Next::Wait;
        }
        if !act_allowed(&self.url) {
            return ended("page_not_allowed", "the page is not one agents act on (file:, chrome:, devtools: and other browser pages are the user's)");
        }
        let Some(browser) = self.browser else {
            self.lazy = false; // it loads into a free slot, never another tab's
            return match () {
                () if !self.message.is_empty() && !self.waiting => ended("no_page", format!("the page is not open: {} (browser_navigate opens it again)", self.message)),
                () if late && self.waiting => ended("no_slot", "no page slot is free: too many open pages (the user's tabs keep theirs); try later"),
                () if late => ended("timeout", "the page did not open in time"),
                () => Next::Wait,
            };
        };
        if act.stage == Stage::Page && late {
            return ended("timeout", "the action waited too long (queued behind others, or the page not ready): nothing was sent");
        }
        // a dialog: the page waits for the user, and its input with it
        if self.bars.dialog.is_some() {
            if matches!(act.stage, Stage::Page | Stage::Locate) {
                return ended("waiting_for_user", "a dialog on the page waits for the user's answer");
            }
            return Next::Done(self.act_result(act, step));
        }
        let mut answer = Value::Null;
        if let Some(reply) = act.reply.take() {
            act.asked = false;
            let object = act.stage == Stage::FileInput;
            let value = reply.and_then(|json| if object { object_id(&json) } else { string_value(&json) });
            answer = match value {
                Err(_) if act.stage == Stage::Check && self.page_changed(act) => return Next::Done(act.changed()),
                Err(why) => return ended("page_error", format!("the page did not answer: {why} (it may be navigating; browser_wait, then try again)")),
                Ok(id) if object && !id.starts_with('{') => Value::String(id),
                Ok(value) => match serde_json::from_str(&value) {
                    Ok(v @ Value::Object(_)) => v,
                    _ => return ended("page_error", "the page's answer was not readable"),
                },
            };
            if let Some(why) = answer["error"].as_str() {
                return ended(answer["code"].as_str().filter(|c| !c.is_empty()).unwrap_or("bad_args"), why);
            }
        }
        if act.outstanding > 0 {
            return if late { ended("timeout", "the page did not take the input in time") } else { Next::Wait };
        }
        if let Some(why) = &act.send_error {
            return ended("page_error", format!("the input was refused: {why}"));
        }
        if act.asked {
            return if late { ended("timeout", "the page did not answer in time") } else { Next::Wait };
        }
        let world = self.overlay.world;
        if late {
            return ended("timeout", if world.is_none() { "the page is not ready (no document yet)" } else { "the action did not finish in time" });
        }
        match act.stage {
            Stage::Page => {
                let Some(world) = world else { return Next::Wait };
                // a hidden page's pointer moves and wheel would wait for a frame that never comes
                step.engine.set_hidden(browser, false);
                step.engine.invalidate(browser);
                act.from = Origin { url: self.url.clone(), navigations: self.navigations, documents: self.documents, world, ask: self.bars.ask.as_ref().map(|(id, _)| *id) };
                if act.scrolls_into_view() {
                    act.stage = Stage::ScrollBefore;
                    return self.ask(act, step, world, &json!({ "op": "scroll", "x": 0, "y": 0 }), true);
                }
                act.stage = Stage::Locate;
                self.ask(act, step, world, &act.locate(), true)
            }
            Stage::Locate => self.located(act, answer, step),
            Stage::ScrollBefore => {
                act.scroll = answer;
                if self.page_changed(act) {
                    return Next::Done(act.changed());
                }
                if act.scrolls_into_view() {
                    act.stage = Stage::Locate;
                    return self.ask(act, step, act.from.world, &act.locate(), true);
                }
                let Kind::Scroll { dx, dy } = act.kind else { unreachable!("only a scroll asks where it is") };
                let mut wheel = mouse("mouseWheel", act.at, 0, 0, 0);
                (wheel.1["deltaX"], wheel.1["deltaY"]) = (json!(dx), json!(dy));
                wheel.1["button"] = json!("none");
                self.send(act, step, vec![mouse("mouseMoved", act.at, 0, 0, 0), wheel])
            }
            Stage::Check => self.checked(act, &answer, step),
            Stage::Send => {
                act.stage = match &act.kind {
                    Kind::Type { submit: true, .. } if !act.submitted => Stage::Gap(step.now),
                    Kind::Press(chords) if act.pressed < chords.len() => Stage::Gap(step.now + if chords[act.pressed - 1].key == "Enter" { ENTER_GAP } else { KEY_GAP }),
                    _ => Stage::Settle(step.now + SETTLE),
                };
                Next::Again
            }
            Stage::Gap(until) => match world {
                _ if !step.due(until) => Next::Wait,
                Some(world) if !self.page_changed(act) => self.check(act, step, world),
                _ => Next::Done(act.changed()),
            },
            Stage::Settle(until) => {
                if !step.due(until) || self.loading && !step.since(until, NAV_WAIT) {
                    return Next::Wait;
                }
                let moved = self.documents != act.from.documents || self.url != act.from.url;
                if let (Kind::Scroll { .. }, false, Some(world)) = (&act.kind, moved, world) {
                    act.stage = Stage::ScrollAfter;
                    return self.ask(act, step, world, &json!({ "op": "scroll", "x": act.at.0, "y": act.at.1 }), true);
                }
                Next::Done(self.act_result(act, step))
            }
            Stage::ScrollAfter => {
                let same = ["x", "y", "inner"].iter().all(|k| whole(&act.scroll[*k]) == whole(&answer[*k]));
                act.scroll = json!({ "scroll_x": whole(&answer["x"]), "scroll_y": whole(&answer["y"]), "moved": !same });
                Next::Done(self.act_result(act, step))
            }
            Stage::FileInput => {
                if origin(&self.url) != act.upload_origin {
                    return ended("page_changed", "the page moved to another site after Allow: nothing was sent");
                }
                let Value::String(object) = answer else {
                    let Some(world) = world else { return Next::Wait };
                    step.engine.set_hidden(browser, false);
                    step.engine.invalidate(browser);
                    return self.ask(act, step, world, &json!({ "op": "file_el", "sel": act.target.selector, "origin": act.page_origin }), false);
                };
                if object.is_empty() {
                    return ended("not_found", "the file input is gone from the page: nothing was sent");
                }
                let Kind::Upload { paths, .. } = &act.kind else { unreachable!("only an upload has files") };
                let files = json!({ "files": paths, "objectId": object });
                self.send(act, step, vec![("DOM.setFileInputFiles", files)])
            }
            Stage::Bar => Next::Wait,
        }
    }

    /// The page found the target.
    fn located(&mut self, act: &mut Act, mut answer: Value, step: &mut Step) -> Next {
        act.hit = answer["hit"].take();
        act.at = (answer["x"].as_f64().unwrap_or(0.0), answer["y"].as_f64().unwrap_or(0.0));
        let named = |k: &str| act.hit[k].as_str().filter(|s| !s.is_empty());
        self.agent.target = named("name").or(named("role")).unwrap_or_default().into();
        // (a select chose in that same call)
        if !matches!(act.kind, Kind::Select { .. }) && self.page_changed(act) {
            return Next::Done(act.changed());
        }
        if answer["disabled"] == true && matches!(act.kind, Kind::Click { .. } | Kind::Type { .. } | Kind::Upload { .. }) {
            return ended("disabled", format!("the target is disabled: {}", act.hit));
        }
        if let (Some(over), Kind::Click { .. } | Kind::Hover) = (answer.get("covered"), &act.kind) {
            return ended("covered", format!("another element is on top of the target at its centre: {over} (close it, scroll, or click it at x,y)"));
        }
        if answer["sensitive"] == true && matches!(act.kind, Kind::Type { .. }) {
            return ended("sensitive_field", SENSITIVE);
        }
        match &act.kind {
            Kind::Select { .. } => {
                act.chosen = answer["chosen"].take();
                act.stage = Stage::Settle(step.now + SETTLE);
                Next::Again
            }
            Kind::Upload { paths, who } => {
                if paths.len() > 1 && answer["multiple"] != true {
                    return ended("bad_args", "this file input takes one file");
                }
                act.page_origin = answer["origin"].take();
                act.upload_origin = origin(&self.url);
                act.stage = Stage::Bar;
                act.deadline = step.now + UPLOAD_WAIT;
                eprintln!("[browser] tab {}: {who} asks to upload {} file(s) to {}", self.tab_id, paths.len(), act.upload_origin);
                Next::Again
            }
            Kind::Scroll { .. } if act.scrolls_into_view() => {
                act.stage = Stage::Settle(step.now);
                Next::Again
            }
            Kind::Scroll { .. } => {
                act.stage = Stage::ScrollBefore;
                self.ask(act, step, act.from.world, &json!({ "op": "scroll", "x": act.at.0, "y": act.at.1 }), true)
            }
            Kind::Type { .. } | Kind::Press(_) => self.check(act, step, act.from.world),
            Kind::Hover => self.send(act, step, vec![mouse("mouseMoved", act.at, 0, 0, 0)]),
            &Kind::Click { button, double, mods } => {
                let mut calls = vec![mouse("mouseMoved", act.at, button, 0, mods)];
                for clicks in 1..=if double { 2 } else { 1 } {
                    calls.extend(["mousePressed", "mouseReleased"].map(|kind| mouse(kind, act.at, button, clicks, mods)));
                }
                self.mark = Some((step.now, act.at));
                step.due(step.now + MARK_FOR);
                self.send(act, step, calls)
            }
        }
    }

    /// Right before each input: the same page, and the focused element takes it.
    fn checked(&mut self, act: &mut Act, answer: &Value, step: &mut Step) -> Next {
        if self.page_changed(act) {
            return Next::Done(act.changed());
        }
        let refuses = |want| refusal(answer["kind"].as_str().unwrap_or_default(), answer["plain"] == true, want);
        let press = |chord: &Chord| chord.events().map(|event| ("Input.dispatchKeyEvent", event)).to_vec();
        let calls = match &act.kind {
            Kind::Type { text, clear, .. } if !act.inserted && (!text.is_empty() || *clear) => {
                if let Some((code, why)) = refuses(ChordKind::Text) {
                    return ended(code, why);
                }
                if answer["multiline"] != true && text.contains(['\r', '\n']) {
                    return ended("bad_args", "the text has a line break, and this field is a single line: leave it out (submit presses Enter)");
                }
                act.inserted = true;
                if text.is_empty() {
                    Chord::named("Backspace", 0).iter().flat_map(press).collect() // the selection goes
                } else {
                    vec![("Input.insertText", json!({ "text": text.replace("\r\n", "\n").replace('\r', "\n") }))]
                }
            }
            Kind::Type { submit: true, .. } if !act.submitted => {
                act.submitted = true;
                Chord::named("Enter", 0).iter().flat_map(press).collect()
            }
            Kind::Press(chords) if act.pressed < chords.len() => {
                let chord = &chords[act.pressed];
                if let Some((code, why)) = refuses(chord.kind()) {
                    let before = if act.pressed > 0 { format!(" ({} of {} chords were pressed before)", act.pressed, chords.len()) } else { String::new() };
                    return ended(code, format!("{why}{before}"));
                }
                act.pressed += 1;
                press(chord)
            }
            _ => {
                act.stage = Stage::Settle(step.now + SETTLE);
                return Next::Again;
            }
        };
        self.send(act, step, calls)
    }

    fn act_result(&self, act: &Act, step: &Step) -> CommandResult {
        let mut out = json!({ "action": act.kind.name() });
        if !act.hit.is_null() {
            out["hit"] = act.hit.clone();
        }
        match &act.kind {
            Kind::Click { .. } | Kind::Hover => (out["x"], out["y"]) = (json!(act.at.0 as i64), json!(act.at.1 as i64)),
            Kind::Type { text, .. } => (out["chars"], out["submitted"]) = (json!(if act.inserted { text.chars().count() } else { 0 }), json!(act.submitted)),
            Kind::Press(_) => out["keys"] = json!(act.pressed),
            Kind::Select { .. } => out["chosen"] = act.chosen.clone(),
            Kind::Upload { paths, .. } => out["files"] = json!(names(paths)),
            Kind::Scroll { .. } => {
                for key in ["scroll_x", "scroll_y", "moved"] {
                    if let Some(v) = act.scroll.get(key) {
                        out[key] = v.clone();
                    }
                }
            }
        }
        out["url"] = json!(masked(&self.url));
        out["navigated"] = json!(self.documents != act.from.documents || self.url != act.from.url);
        out["loading"] = json!(self.loading);
        if self.bars.ask.as_ref().is_some_and(|(id, _)| Some(*id) != act.from.ask) {
            out["download"] = json!("waiting_for_user");
        }
        if self.bars.dialog.is_some() {
            out["dialog"] = json!("waiting_for_user");
        }
        if let Some(popup) = act.popup {
            out["popup"] = json!(popup);
        }
        if act.clipboard_changed(step) {
            out["clipboard_changed"] = json!(true);
        }
        done(out)
    }
}

fn names(paths: &[PathBuf]) -> Vec<String> {
    paths.iter().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned()).collect()
}

fn whole(v: &Value) -> i64 {
    v.as_f64().unwrap_or(0.0) as i64
}

/// Runtime.evaluate's object, or browser_act.js's refusal (a string); "": nothing.
fn object_id(json: &str) -> Result<String, String> {
    let v = evaluated(json)?;
    Ok(v["result"]["objectId"].as_str().or(v["result"]["value"].as_str()).unwrap_or_default().into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_goes_to_plain_fields_and_shortcuts_not_to_secrets() {
        let code = |kind, plain, want| refusal(kind, plain, want).map(|r| r.0);
        for kind in ["text", "field", "none", "opaque", "frame", "sensitive", ""] {
            assert_eq!(code(kind, false, ChordKind::Navigation), None);
            assert_eq!(code(kind, true, ChordKind::Text).is_none(), kind == "text", "{kind}");
        }
        assert_eq!((code("sensitive", true, ChordKind::Other), code("frame", true, ChordKind::Other)), (Some("sensitive_field"), Some("frame_focused")));
        assert_eq!((code("none", true, ChordKind::Other), code("none", false, ChordKind::Other), code("field", false, ChordKind::Other)), (None, Some("not_a_field"), None));
    }
}

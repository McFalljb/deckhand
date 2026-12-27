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

use deckhand_protocol::command::Command;
use deckhand_protocol::command::pages::{
    BrowserClick, BrowserPress, BrowserScroll, BrowserSelect, BrowserType, BrowserUpload, Modifier, MouseButton, PageAfter, PageHit, PageOption, Point, PointerReply, PressReply, ScrollReply,
    ScrolledTo, SelectReply, Target, TypeReply, UploadReply,
};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{AskId, TabId};
use deckhand_protocol::message::Final;
use deckhand_protocol::number::Count;
use deckhand_protocol::text::{FileArg, Line, SomeLine};
use deckhand_protocol::view::AgentUpload;
use serde_json::{Value, json};

use crate::agent::{ACT_JS, Doing, NO_ROOM, selector};
use crate::keys::{Chord, ChordKind, MOD_ALT, MOD_CONTROL, MOD_META, MOD_SHIFT, chords};
use crate::page::{Answer, Call, Page, download_id, evaluated, new_ask, string_value};
use crate::records::By;
use crate::step::{Effect, Step};
use crate::text::{act_allowed, cut, masked, one_line, origin};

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
const FAR: f64 = 100_000.0;
const MARK_FOR: Duration = Duration::from_millis(800);

const SENSITIVE: &str = "This is a field for a password, a card or a one-time code. Agents never type, press keys or choose there.";
const NOT_ALLOWED: &str = "Agents do nothing in this page: files, and the browser's own pages, are the user's.";
const WAITED: &str = "It waited too long for others before it, or for the page. Nothing was sent.";

#[derive(Debug)]
enum Kind {
    Click { button: usize, double: bool, mods: u32 },
    Hover,
    Scroll { dx: f64, dy: f64 },
    Type { text: String, clear: bool, submit: bool },
    Press(Vec<Chord>),
    Select { by: &'static str, value: String },
    Upload { ask: AskId, paths: Vec<PathBuf>, who: String },
}

impl Kind {
    fn noun(&self) -> &'static str {
        match self {
            Self::Type { .. } => "typing",
            Self::Press(_) => "keys",
            Self::Scroll { .. } => "scrolling",
            Self::Select { .. } => "choice",
            Self::Click { .. } => "click",
            Self::Hover => "pointing",
            Self::Upload { .. } => "upload",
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

/// Where in the page. Neither: the page itself.
#[derive(Debug, Default)]
struct At {
    selector: String,
    point: Option<(f64, f64)>,
}

#[derive(Debug)]
pub struct Act {
    pub id: u64,
    pub call: u64,
    pub by: By,
    kind: Kind,
    target: At,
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
    chosen: String,
    scroll: Value,
    scrolled: Option<(ScrolledTo, bool)>,
    inserted: bool,
    submitted: bool,
    pressed: usize,
    /// a file chooser opened under it (and was cancelled)
    pub file_dialog: bool,
    /// a popup its input opened
    pub popup: Option<TabId>,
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
            Kind::Scroll { .. } if self.target.point.is_none() => json!({ "op": "target", "need": "any", "center": true }),
            Kind::Scroll { .. } => json!({ "op": "target", "need": "any" }),
            Kind::Type { .. } | Kind::Press(_) if sel.is_empty() => return json!({ "op": "check" }),
            Kind::Type { .. } => json!({ "op": "target", "focus": true, "need": "field" }),
            Kind::Press(_) => json!({ "op": "target", "focus": true, "need": "any" }),
            Kind::Select { by, value } => json!({ "op": "select", *by: value }),
            Kind::Upload { .. } => json!({ "op": "target", "need": "file", "scroll": false }),
        };
        if !sel.is_empty() {
            ask["sel"] = json!(sel);
        } else if let Some((x, y)) = self.target.point {
            (ask["x"], ask["y"]) = (json!(x), json!(y));
        }
        ask
    }

    fn changed(&self) -> Refusal {
        let sent = match &self.kind {
            Kind::Type { .. } if self.submitted => " after the text and Enter".into(),
            Kind::Type { .. } if self.inserted => " after the text was inserted".into(),
            Kind::Type { .. } => " before anything was typed".into(),
            Kind::Press(chords) => format!(" after {} of {} chords", self.pressed, chords.len()),
            _ => ", and nothing was sent".into(),
        };
        Refusal::new(ErrorCode::PageChanged, format!("The page changed or went elsewhere{sent}."))
    }
}

/// What browser_act.js calls what is wrong.
fn code(name: &str) -> ErrorCode {
    match name {
        "not_found" | "no_option" => ErrorCode::NotOnPage,
        "not_a_select" | "not_a_file_input" | "not_a_field" => ErrorCode::NotAField,
        "frame_focused" | "sensitive_field" => ErrorCode::SensitiveField,
        "disabled" => ErrorCode::Disabled,
        "page_changed" => ErrorCode::PageChanged,
        _ => ErrorCode::BadArguments,
    }
}

/// Why the focused element (browser_act.js's check) does not take this input.
fn refusal(kind: &str, plain: bool, want: ChordKind) -> Option<(ErrorCode, &'static str)> {
    match (want, kind) {
        (ChordKind::Navigation, _) | (_, "text") => None,
        // (whether it is one, nobody can tell: the user types there, as with one that is)
        (_, "frame") => Some((ErrorCode::SensitiveField, "The keyboard is in an embedded frame, where Deckhand can't tell a password or card field from others. Nothing was sent there.")),
        (_, "sensitive") => Some((ErrorCode::SensitiveField, SENSITIVE)),
        (_, "opaque") => Some((ErrorCode::NotAField, "The keyboard is in an element that Deckhand can't look inside. Agents only type into plain text fields.")),
        (ChordKind::Text, "none") => Some((ErrorCode::NotAField, "Nothing that takes text has the keyboard. Name a text field, or click one first.")),
        (ChordKind::Text, _) => Some((ErrorCode::NotAField, "What has the keyboard is no plain text field.")),
        // Backspace, a shortcut: a field, the page itself, a button or a link
        (ChordKind::Other, "none") if !plain => {
            Some((ErrorCode::NotAField, "Deckhand can't tell what has the keyboard. Keys like Backspace and shortcuts aren't sent there: click a field or the page first."))
        }
        (ChordKind::Other, _) => None,
    }
}

fn target(at: &Target) -> Result<At, Refusal> {
    match at {
        Target::Selector(at) => by_selector(Some(&at.selector)),
        Target::Point(Point { x, y }) if (0.0..=FAR).contains(x) && (0.0..=FAR).contains(y) => Ok(At { point: Some((*x, *y)), ..At::default() }),
        Target::Point(_) => Err(Refusal::new(ErrorCode::BadArguments, "This point is outside any page.")),
    }
}

fn by_selector(named: Option<&SomeLine>) -> Result<At, Refusal> {
    Ok(At { selector: named.map(selector).transpose()?.unwrap_or_default(), point: None })
}

/// What a command asks for, its arguments checked.
fn read(command: &Command, by: &By, step: &Step) -> Result<(Kind, At), Refusal> {
    let bad = |why: &str| Err(Refusal::new(ErrorCode::BadArguments, why));
    Ok(match command {
        Command::BrowserClick(it) => {
            let button = match it.button {
                None | Some(MouseButton::Left) => 0,
                Some(MouseButton::Right) => 1,
                Some(MouseButton::Middle) => 2,
            };
            let bit = |held: &Modifier| match held {
                Modifier::Alt => MOD_ALT,
                Modifier::Control => MOD_CONTROL,
                Modifier::Meta => MOD_META,
                Modifier::Shift => MOD_SHIFT,
            };
            let mods = it.modifiers.iter().flatten().fold(0, |mods, held| mods | bit(held));
            (Kind::Click { button, double: it.double == Some(true), mods }, target(&it.at)?)
        }
        Command::BrowserHover(it) => (Kind::Hover, target(&it.at)?),
        Command::BrowserScroll(it) => {
            let at = it.at.as_ref().map(target).transpose()?.unwrap_or_default();
            let (dx, dy) = (it.dx.unwrap_or(0.0), it.dy.unwrap_or(0.0));
            if at.selector.is_empty() && dx == 0.0 && dy == 0.0 {
                return bad("Say how far to scroll, `dx` or `dy`, or what is to come into view.");
            }
            if !(dx.abs() <= FAR && dy.abs() <= FAR) {
                return bad("`dx` and `dy` are at most 100000 pixels.");
            }
            (Kind::Scroll { dx, dy }, at)
        }
        Command::BrowserType(it) => {
            let text = it.text.as_str().to_string();
            if text.len() > TEXT_MAX {
                return Err(Refusal::new(ErrorCode::TooLarge, format!("At most {TEXT_MAX} bytes of text go in at once.")));
            }
            (Kind::Type { text, clear: it.clear == Some(true), submit: it.submit == Some(true) }, by_selector(it.selector.as_ref())?)
        }
        Command::BrowserPress(it) => {
            let chords = chords(it.keys.as_str()).map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
            (Kind::Press(chords), by_selector(it.selector.as_ref())?)
        }
        Command::BrowserSelect(it) => {
            let kind = match &it.option {
                PageOption::Label(by) => Kind::Select { by: "label", value: by.label.as_str().into() },
                PageOption::Value(by) => Kind::Select { by: "value", value: by.value.clone() },
            };
            (kind, by_selector(Some(&it.selector))?)
        }
        Command::BrowserUpload(it) => {
            let paths: Vec<String> = it.paths.as_slice().iter().map(|path| path.as_str().into()).collect();
            let paths = step.places.check(&paths).map_err(|(code, why)| Refusal::new(code, why))?;
            let who = by.who.session.as_ref().map_or_else(|| by.name().into(), |session| format!("{} in “{session}”", by.name()));
            (Kind::Upload { ask: new_ask(), paths, who }, by_selector(Some(&it.selector))?)
        }
        other => return Err(Refusal::new(ErrorCode::WrongKind, format!("{} does nothing in a page.", other.name().as_str()))),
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
    Done(Result<Final, Refusal>),
}

fn ended(code: ErrorCode, why: impl Into<String>) -> Next {
    Next::Done(Err(Refusal::new(code, why)))
}

impl Page {
    pub fn act_command(&mut self, command: &Command, by: &By, call: u64, step: &mut Step) -> Answer {
        self.agent.may(by)?;
        if self.upload_asking().is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "The user is being asked about an upload on this tab."));
        }
        if !act_allowed(&self.url) {
            return Err(Refusal::new(ErrorCode::PageNotAllowed, NOT_ALLOWED));
        }
        let (kind, target) = read(command, by, step)?;
        // an agent's input is never the user's gesture: one just made is not left for it
        self.input_at = None;
        self.agent.touch(by, kind.doing(), step.now);
        self.next_act += 1;
        self.acts.push_back(Act {
            id: self.next_act,
            call,
            by: by.clone(),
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
            chosen: String::new(),
            scroll: Value::Null,
            scrolled: None,
            inserted: false,
            submitted: false,
            pressed: 0,
            file_dialog: false,
            popup: None,
            clipboard: None,
            upload_origin: String::new(),
            page_origin: Value::Null,
        });
        Ok(None)
    }

    pub fn upload_asking(&self) -> Option<&Act> {
        self.acts.front().filter(|a| a.asks_user())
    }

    /// The upload bar's words: who asks, every file's real path, and where they go.
    pub fn upload_words(&self) -> Option<(String, Vec<String>, String)> {
        let act = self.upload_asking()?;
        let Kind::Upload { paths, who, .. } = &act.kind else { return None };
        let files = paths.iter().map(|p| crate::text::spelled_out(&p.to_string_lossy())).collect();
        Some((who.clone(), files, act.upload_origin.clone()))
    }

    /// The same, for whoever else may answer.
    pub fn upload_asks(&self) -> Option<AgentUpload> {
        let act = self.upload_asking()?;
        let Kind::Upload { ask, paths, who } = &act.kind else { return None };
        let files = paths.iter().filter_map(|path| FileArg::new(path.to_str()?).ok()).collect();
        Some(AgentUpload { ask: *ask, files, by: Line::cleaned(who), origin: Line::cleaned(&act.upload_origin) })
    }

    /// False: that isn't asked any more.
    pub fn answer_upload(&mut self, answered: AskId, allow: bool, step: &mut Step) -> bool {
        let Some(mut act) = self.acts.pop_front_if(|a| a.asks_user() && matches!(a.kind, Kind::Upload { ask, .. } if ask == answered)) else { return false };
        let Kind::Upload { paths, .. } = &act.kind else { unreachable!("only an upload asks") };
        let paths_now: Vec<String> = paths.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        let refusal = if !allow {
            eprintln!("[browser] {}: upload blocked by the user", self.key.tab);
            Some((ErrorCode::Declined, "The user pressed Block. Nothing was sent.".into()))
        } else if let Err((code, why)) = step.places.check(&paths_now) {
            Some((code, format!("{why} Nothing was sent.")))
        } else if origin(&self.url) != act.upload_origin {
            Some((ErrorCode::PageChanged, "The page moved to another site while the user was asked. Nothing was sent.".into()))
        } else {
            None
        };
        match refusal {
            Some((code, why)) => self.act_ended(act, Err(Refusal::new(code, why)), step),
            None => {
                eprintln!("[browser] {}: upload allowed by the user ({} files)", self.key.tab, paths_now.len());
                act.stage = Stage::FileInput;
                act.deadline = step.now + TIMEOUT;
                self.acts.push_front(act);
            }
        }
        true
    }

    /// Its answer goes (it is off the queue already). A clipboard the page changed meanwhile is told
    /// to the user, and nothing is put back: it may hold what a password manager just cleared.
    pub fn act_ended(&mut self, act: Act, answer: Result<Final, Refusal>, step: &mut Step) {
        if act.clipboard_changed(step) {
            let from = Some(&act.upload_origin).filter(|o| !o.is_empty()).cloned().unwrap_or_else(|| origin(&act.from.url));
            let agent = if act.by.is_agent() { act.by.name() } else { "an agent" };
            let told = format!("{} changed your clipboard during {agent}'s {}", if from.is_empty() { "The page" } else { &from }, act.kind.noun());
            eprintln!("[browser] {}: {told}", self.key.tab);
            step.effects.push(Effect::Toast(told));
        }
        self.acted = Some(step.now);
        self.agent.linger(step.now);
        step.finish(act.call, answer.unwrap_or_else(Final::from));
    }

    /// Whether a file chooser the page opens now is an agent's doing.
    pub fn act_owns_choosers(&self, step: &mut Step) -> bool {
        match self.acts.front() {
            Some(act) => act.wakes(),
            // one its click opened late, unless the user clicked or typed since
            None => self.acted.is_some_and(|at| !step.since(at, LINGER) && self.input_at.is_none_or(|input| input < at)),
        }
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
                self.act_ended(act, Err(Refusal::new(ErrorCode::Timeout, WAITED)), step);
            }
        }
        if self.acts.is_empty() {
            self.acted.take_if(|at| step.since(*at, LINGER));
        }
    }

    fn ask(&mut self, act: &mut Act, step: &Step, world: i64, question: &Value, by_value: bool) -> Next {
        act.asked = self.evaluate(step, world, &format!("({ACT_JS})({question})"), by_value, Call::Act(act.id));
        if act.asked { Next::Wait } else { ended(ErrorCode::PageError, "The page could not be asked.") }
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
                return ended(ErrorCode::PageError, "The input could not be sent.");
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
            return ended(ErrorCode::UseUpload, "The click opened the system's file chooser, which was closed again: agents never get it.");
        }
        if act.stage == Stage::Bar {
            if self.documents != act.from.documents || self.url != act.from.url {
                return ended(ErrorCode::PageChanged, "The page went elsewhere while the user was asked. Nothing was sent.");
            }
            if late {
                return ended(ErrorCode::Timeout, format!("The user didn't answer within {} seconds. Nothing was sent.", UPLOAD_WAIT.as_secs()));
            }
            return Next::Wait;
        }
        if !act_allowed(&self.url) {
            return ended(ErrorCode::PageNotAllowed, NOT_ALLOWED);
        }
        let Some(browser) = self.browser else {
            self.lazy = false; // it loads into a free slot, never another tab's
            return match () {
                () if !self.message.is_empty() && !self.waiting => ended(ErrorCode::NoPage, format!("The page isn't open: {}.", self.message)),
                () if late && self.waiting => ended(ErrorCode::Busy, NO_ROOM),
                () if late => ended(ErrorCode::Timeout, "The page didn't open in time."),
                () => Next::Wait,
            };
        };
        if act.stage == Stage::Page && late {
            return ended(ErrorCode::Timeout, WAITED);
        }
        // a dialog: the page waits for the user, and its input with it
        if self.bars.dialog.is_some() {
            if matches!(act.stage, Stage::Page | Stage::Locate) {
                return ended(ErrorCode::Busy, "The page has a dialog open, and waits for the user's answer.");
            }
            return Next::Done(Ok(self.act_result(act, step)));
        }
        let mut answer = Value::Null;
        if let Some(reply) = act.reply.take() {
            act.asked = false;
            let object = act.stage == Stage::FileInput;
            let value = reply.and_then(|json| if object { object_id(&json) } else { string_value(&json) });
            answer = match value {
                Err(_) if act.stage == Stage::Check && self.page_changed(act) => return Next::Done(Err(act.changed())),
                Err(why) => return ended(ErrorCode::PageError, format!("The page didn't answer: {why}. It may be on its way elsewhere.")),
                Ok(id) if object && !id.starts_with('{') => Value::String(id),
                Ok(value) => match serde_json::from_str(&value) {
                    Ok(v @ Value::Object(_)) => v,
                    _ => return ended(ErrorCode::PageError, "The page's answer can't be read."),
                },
            };
            if let Some(why) = answer["error"].as_str() {
                return ended(code(answer["code"].as_str().unwrap_or_default()), why);
            }
        }
        if act.outstanding > 0 {
            return if late { ended(ErrorCode::Timeout, "The page didn't take the input in time.") } else { Next::Wait };
        }
        if let Some(why) = &act.send_error {
            return ended(ErrorCode::PageError, format!("The page refused the input: {why}."));
        }
        if act.asked {
            return if late { ended(ErrorCode::Timeout, "The page didn't answer in time.") } else { Next::Wait };
        }
        let world = self.overlay.world;
        if late {
            return ended(ErrorCode::Timeout, if world.is_none() { "The page isn't ready: it has no document yet." } else { "It didn't finish in time." });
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
                    return Next::Done(Err(act.changed()));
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
                _ => Next::Done(Err(act.changed())),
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
                Next::Done(Ok(self.act_result(act, step)))
            }
            Stage::ScrollAfter => {
                let same = ["x", "y", "inner"].iter().all(|k| whole(&act.scroll[*k]) == whole(&answer[*k]));
                let at = |k: &str| answer[k].as_f64().unwrap_or(0.0).trunc();
                act.scrolled = Some((ScrolledTo { x: at("x"), y: at("y") }, !same));
                Next::Done(Ok(self.act_result(act, step)))
            }
            Stage::FileInput => {
                if origin(&self.url) != act.upload_origin {
                    return ended(ErrorCode::PageChanged, "The page moved to another site after the user agreed. Nothing was sent.");
                }
                let Value::String(object) = answer else {
                    let Some(world) = world else { return Next::Wait };
                    step.engine.set_hidden(browser, false);
                    step.engine.invalidate(browser);
                    return self.ask(act, step, world, &json!({ "op": "file_el", "sel": act.target.selector, "origin": act.page_origin }), false);
                };
                if object.is_empty() {
                    return ended(ErrorCode::NotOnPage, "The file field is gone from the page. Nothing was sent.");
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
            return Next::Done(Err(act.changed()));
        }
        if answer["disabled"] == true && matches!(act.kind, Kind::Click { .. } | Kind::Type { .. } | Kind::Upload { .. }) {
            return ended(ErrorCode::Disabled, format!("The {} is disabled.", said(&act.hit)));
        }
        if let (Some(over), Kind::Click { .. } | Kind::Hover) = (answer.get("covered"), &act.kind) {
            return ended(ErrorCode::Covered, format!("The {} is over it, at its centre.", said(over)));
        }
        if answer["sensitive"] == true && matches!(act.kind, Kind::Type { .. }) {
            return ended(ErrorCode::SensitiveField, SENSITIVE);
        }
        match &act.kind {
            Kind::Select { .. } => {
                act.chosen = answer["chosen"]["label"].as_str().unwrap_or_default().into();
                act.stage = Stage::Settle(step.now + SETTLE);
                Next::Again
            }
            Kind::Upload { paths, who, .. } => {
                if paths.len() > 1 && answer["multiple"] != true {
                    return ended(ErrorCode::BadArguments, "This file field takes one file.");
                }
                act.page_origin = answer["origin"].take();
                act.upload_origin = origin(&self.url);
                act.stage = Stage::Bar;
                act.deadline = step.now + UPLOAD_WAIT;
                eprintln!("[browser] {}: {who} asks to upload {} file(s) to {}", self.key.tab, paths.len(), act.upload_origin);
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
            return Next::Done(Err(act.changed()));
        }
        let refuses = |want| refusal(answer["kind"].as_str().unwrap_or_default(), answer["plain"] == true, want);
        let press = |chord: &Chord| chord.events().map(|event| ("Input.dispatchKeyEvent", event)).to_vec();
        let calls = match &act.kind {
            Kind::Type { text, clear, .. } if !act.inserted && (!text.is_empty() || *clear) => {
                if let Some((code, why)) = refuses(ChordKind::Text) {
                    return ended(code, why);
                }
                if answer["multiline"] != true && text.contains(['\r', '\n']) {
                    return ended(ErrorCode::BadArguments, "The text has a line break, and this field is a single line. `submit` presses Enter.");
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
                    let before = if act.pressed > 0 { format!(" {} of {} chords were pressed before.", act.pressed, chords.len()) } else { String::new() };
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

    fn act_result(&self, act: &Act, step: &Step) -> Final {
        let waits = self.bars.ask.as_ref().map(|(id, _)| *id).filter(|id| Some(*id) != act.from.ask);
        let page = PageAfter {
            url: masked(&self.url),
            navigated: self.documents != act.from.documents || self.url != act.from.url,
            loading: self.loading,
            hit: hit(&act.hit),
            download: waits.map(download_id),
            popup: act.popup,
            dialog: self.bars.dialog.as_ref().map(|dialog| cut(&one_line(&dialog.message), 500).into()),
            clipboard_changed: act.clipboard_changed(step).then_some(true),
        };
        match &act.kind {
            // (both have the one answer)
            Kind::Click { .. } | Kind::Hover => Final::ok::<BrowserClick>(&PointerReply { page, at: Point { x: act.at.0.max(0.0), y: act.at.1.max(0.0) } }),
            Kind::Type { text, .. } => {
                let chars = if act.inserted { text.chars().count() as u32 } else { 0 };
                Final::ok::<BrowserType>(&TypeReply { page, chars: Count::from(chars), submitted: act.submitted })
            }
            Kind::Press(_) => Final::ok::<BrowserPress>(&PressReply { page, pressed: act.pressed as u32 }),
            Kind::Select { .. } => Final::ok::<BrowserSelect>(&SelectReply { page, chosen: act.chosen.clone() }),
            Kind::Upload { paths, .. } => Final::ok::<BrowserUpload>(&UploadReply { page, files: names(paths) }),
            Kind::Scroll { .. } => {
                let (scrolled_to, moved) = act.scrolled.clone().unwrap_or((ScrolledTo { x: 0.0, y: 0.0 }, false));
                Final::ok::<BrowserScroll>(&ScrollReply { page, scrolled_to, moved })
            }
        }
    }
}

/// An element, as browser_act.js describes it.
fn hit(of: &Value) -> Option<PageHit> {
    let text = |k: &str| of[k].as_str().unwrap_or_default().to_string();
    of.is_object().then(|| PageHit { role: text("role"), name: text("name"), tag: text("tag"), reference: of["ref"].as_str().map(String::from) })
}

/// The same in a sentence: `button "Save"`.
fn said(of: &Value) -> String {
    hit(of).map(|hit| format!("{} {:?}", hit.role, hit.name)).unwrap_or_default()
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
        assert_eq!((code("sensitive", true, ChordKind::Other), code("frame", true, ChordKind::Other)), (Some(ErrorCode::SensitiveField), Some(ErrorCode::SensitiveField)));
        assert_eq!((code("none", true, ChordKind::Other), code("none", false, ChordKind::Other), code("field", false, ChordKind::Other)), (None, Some(ErrorCode::NotAField), None));
    }
}

//! What agents read of a page (src/browser_agent.odin): its text, screenshots, waits, the console
//! and network recordings, and the strip that tells the user about it.
//!
//! Reads run src/native/browser_read.js in the overlay's isolated world, which the page's scripts
//! cannot see; form values are never read. Recording is off until it is asked for (its DevTools
//! domains are a bot check's tell) and ends by itself, on Stop, and when the page goes to another
//! origin.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use deckhand_protocol::command::Command;
use deckhand_protocol::command::pages::{
    BrowserConsole, BrowserNetwork, BrowserRead, BrowserReadReply, BrowserWait, BrowserWaitReply, LogLevel, PageEvent, PageLog, PageLogReply, PageLogRow, PageNetworkReply, PageRecording,
    PageRequestRow, ReadMode,
};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::message::Final;
use deckhand_protocol::number::{Count, Positive};
use deckhand_protocol::text::SomeLine;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::page::{Answer, Call, Page, string_value};
use crate::records::By;
use crate::shot::{Rect, frame_rect};
use crate::step::{Effect, Step};
use crate::text::{self, SELECTOR_UNSUPPORTED, cut, masked, selector_ok, text_masked};

pub const READ_JS: &str = include_str!("../../../../src/native/browser_read.js");
pub const ACT_JS: &str = include_str!("../../../../src/native/browser_act.js");

const READ_DEFAULT: u32 = 20_000;
const READ_MAX: u32 = 200_000;
const READ_TIMEOUT: Duration = Duration::from_secs(15);
const WAIT_DEFAULT: Duration = Duration::from_secs(10);
const WAIT_MAX: Duration = Duration::from_secs(120);
const SHOT_TIMEOUT: Duration = Duration::from_secs(5);
/// How often a page that is waited for is asked, and what could not be sent is sent again.
const POLL: Duration = Duration::from_millis(200);
/// A frame made just after a resize holds the old page scaled: a shot takes one from later.
const SHOT_SETTLE: Duration = Duration::from_millis(200);
/// A page without our world (an error page) has no fields to look at.
const SHOT_NO_WORLD: Duration = Duration::from_secs(1);
/// Chromium may go on painting the old page this long after the new document came (it holds the
/// paint until that has something to show): a frame from then says nothing of the new one.
const SHOT_NEW_DOCUMENT: Duration = Duration::from_millis(600);
/// Kept of [`SHOT_TIMEOUT`] to look at the page again once its frame is there.
const SHOT_VERIFY: Duration = Duration::from_millis(500);
/// A wait for a load right after a navigation: its document, or this long.
const NAVIGATION_SETTLE: Duration = Duration::from_secs(3);
const RECORD_FOR: Duration = Duration::from_secs(5 * 60);
const ENTRIES_MAX: usize = 300;
const TEXT_MAX: usize = 2000;
const URL_MAX: usize = 500;
/// The strip stays this long after the last command.
const STRIP_LINGER: Duration = Duration::from_secs(4);

pub const NO_ROOM: &str = "Too many pages are open, and the user's tabs keep theirs.";
pub const USER_HAS_CONTROL: &str = "The user has taken over this tab, with Take over or by a click or key of their own while an agent acted in it. Hand back gives it back.";
const STOPPED: &str = "The user pressed Stop on this page.";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Doing {
    #[default]
    Reading,
    Waiting,
    Driving,
    Clicking,
    Typing,
    Pressing,
    Scrolling,
    Choosing,
    Hovering,
    Uploading,
}

impl Doing {
    pub fn words(self) -> &'static str {
        match self {
            Self::Reading => "reading",
            Self::Waiting => "waiting on",
            Self::Driving => "driving",
            Self::Clicking => "clicking",
            Self::Typing => "typing into",
            Self::Pressing => "pressing keys in",
            Self::Scrolling => "scrolling",
            Self::Choosing => "choosing in",
            Self::Hovering => "pointing at",
            Self::Uploading => "uploading to",
        }
    }

    /// Whether it has a target worth naming.
    fn acts(self) -> bool {
        !matches!(self, Self::Reading | Self::Waiting | Self::Driving)
    }
}

#[derive(Clone, Debug)]
enum Entry {
    Console { level: LogLevel, text: String, source: String },
    Network(Request),
}

#[derive(Clone, Debug, Default)]
struct Request {
    id: String,
    method: String,
    url: String,
    kind: String,
    status: u16,
    mime: String,
    failed: String,
    done: bool,
}

/// One recording. An entry's `seq` moves when its response arrives, so it shows again after
/// `since`.
#[derive(Default)]
struct Recording {
    wanted: bool,
    /// its domains are on, in this browser
    on: bool,
    entries: VecDeque<(u64, Entry)>,
}

impl Recording {
    fn end(&mut self) {
        self.wanted = false;
        self.entries.clear();
    }

    fn add(&mut self, seq: u64, entry: Entry) {
        if self.entries.len() >= ENTRIES_MAX {
            self.entries.pop_front();
        }
        self.entries.push_back((seq, entry));
    }
}

#[derive(Default)]
pub struct Agent {
    /// the last agent that used the tab
    pub by: By,
    doing: Doing,
    last: Option<Instant>,
    /// what the action is about: the page wrote it
    pub target: String,
    console: Recording,
    network: Recording,
    seq: u64,
    record_until: Option<Instant>,
    /// the origin the recording belongs to ("": the next page's)
    record_origin: String,
    record_retry: Option<Instant>,
    /// the user took over
    pub user_control: bool,
    pub control_changed: Option<Instant>,
    reads: Vec<Read>,
    next_id: u64,
}

struct Read {
    id: u64,
    call: u64,
    what: What,
    started: Instant,
    deadline: Instant,
    next_try: Instant,
    /// the overlay context it was asked in
    asked: Option<i64>,
    reply: Option<Result<String, String>>,
}

enum What {
    Read {
        mode: ReadMode,
        selector: String,
        max: u32,
    },
    /// an address with this in it
    Address(String),
    /// a load, a selector or a text
    Wait {
        mode: &'static str,
        value: String,
    },
    Shot(Shot),
}

/// A screenshot on its way: no password shows on the page, then a frame painted after that is
/// copied, then the page says that none showed at any moment between (one hidden again may be in the
/// frame). Only then is the copy a picture anyone gets. All of it is about one document: another one
/// starts it again.
#[derive(Default)]
struct Shot {
    rect: Option<Rect>,
    of: DocumentId,
    /// since when it is about this document
    since: Option<Instant>,
    /// no password showed: the newest frame there was then
    passed: Option<u64>,
    /// the page was asked to paint: the newest frame there was then
    newer_than: Option<u64>,
    picture: Option<Picture>,
}

/// Navigations begun, documents come, and our world in the last one.
type DocumentId = (u64, u64, Option<i64>);

/// A frame's pixels, or a part's.
#[derive(Debug)]
pub struct Picture {
    pub pixels: Vec<u8>,
    /// x, y, w, h (frame px)
    pub area: [u32; 4],
    pub scale: f32,
    pub on_screen: bool,
}

fn read_max(max: Option<Positive>) -> u32 {
    max.map_or(READ_DEFAULT, |max| max.get().clamp(100, READ_MAX))
}

fn wait_timeout(ms: Option<Positive>) -> Duration {
    ms.map_or(WAIT_DEFAULT, |ms| Duration::from_millis(ms.get().into()).min(WAIT_MAX))
}

/// The words that browser_read.js has for them.
fn mode_name(mode: ReadMode) -> &'static str {
    match mode {
        ReadMode::Text => "text",
        ReadMode::Outline => "outline",
        ReadMode::Html => "html",
    }
}

pub fn shots_busy() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Screenshots are still being written.")
}

/// A selector as agents may use it.
pub fn selector(selector: &SomeLine) -> Result<String, Refusal> {
    let selector = selector.as_str();
    if selector_ok(selector) { Ok(selector.into()) } else { Err(Refusal::new(ErrorCode::BadArguments, SELECTOR_UNSUPPORTED)) }
}

impl Agent {
    /// The strip shows an agent's use of the tab, never the user's own or a script's.
    pub fn touch(&mut self, by: &By, doing: Doing, now: Instant) {
        if by.is_agent() {
            (self.by, self.doing, self.last) = (by.clone(), doing, Some(now));
        }
    }

    pub fn linger(&mut self, now: Instant) {
        self.last = self.last.map(|_| now);
    }

    /// Agents may do nothing in a tab the user has taken over.
    pub fn may(&self, by: &By) -> Result<(), Refusal> {
        if self.user_control && by.is_agent() { Err(Refusal::new(ErrorCode::UserHasControl, USER_HAS_CONTROL)) } else { Ok(()) }
    }

    /// Which of the page's logs are kept now.
    pub fn recording(&self) -> Vec<PageLog> {
        [(self.console.wanted, PageLog::Console), (self.network.wanted, PageLog::Network)].into_iter().filter(|(wanted, _)| *wanted).map(|(_, log)| log).collect()
    }

    /// The browser is gone, and its domains with it.
    pub fn recording_off(&mut self) {
        (self.console.on, self.network.on) = (false, false);
    }

    fn end_recording(&mut self) {
        self.console.end();
        self.network.end();
    }

    pub fn shot_wakes(&self) -> bool {
        self.reads.iter().any(|r| matches!(&r.what, What::Shot(Shot { passed: Some(_), picture: None, .. })))
    }

    /// Frames copied for screenshots that are not written yet.
    pub fn pictures(&self) -> usize {
        self.reads.iter().filter(|r| matches!(&r.what, What::Shot(Shot { picture: Some(_), .. }))).count()
    }

    /// A frame ends or furthers something here.
    pub fn awaits_frame(&self) -> bool {
        self.shot_wakes()
    }

    pub fn read_answered(&mut self, id: u64, reply: Result<String, String>) {
        if let Some(read) = self.reads.iter_mut().find(|r| r.id == id) {
            read.reply = Some(reply);
        }
    }

    fn log(&mut self, level: LogLevel, text: &str, source: String) {
        self.seq += 1;
        self.console.add(self.seq, Entry::Console { level, text: cut(&text_masked(text), TEXT_MAX).into(), source: cut(&source, URL_MAX).into() });
    }

    /// A recorded event, or a new top document.
    pub fn event(&mut self, method: &str, v: &Value) {
        let str = |v: &Value| v.as_str().unwrap_or_default().to_string();
        match method {
            "Page.frameNavigated" => {
                let origin = text::real_origin(v["frame"]["url"].as_str().unwrap_or_default());
                if self.recording().is_empty() {
                } else if self.record_origin.is_empty() {
                    self.record_origin = origin;
                } else if origin != self.record_origin {
                    self.end_recording(); // what led here goes too: a redirect may carry a login's code
                }
            }
            "Runtime.consoleAPICalled" if self.console.wanted => {
                let args: Vec<String> = v["args"].as_array().into_iter().flatten().map(remote_text).collect();
                let frame = &v["stackTrace"]["callFrames"][0];
                self.log(level(v["type"].as_str().unwrap_or_default()), &args.join(" "), source(frame));
            }
            "Runtime.exceptionThrown" if self.console.wanted => {
                let d = &v["exceptionDetails"];
                let text = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or_default();
                self.log(LogLevel::Error, text, source(d));
            }
            "Log.entryAdded" if self.console.wanted => {
                let e = &v["entry"];
                // (what the browser itself has to say has no line of the page's, only what it is about)
                let from = e["url"].as_str().filter(|url| !url.is_empty()).map_or_else(|| str(&e["source"]), masked);
                self.log(level(e["level"].as_str().unwrap_or_default()), e["text"].as_str().unwrap_or_default(), from);
            }
            "Network.requestWillBeSent" if self.network.wanted => {
                let field = |v: &Value, max| cut(v.as_str().unwrap_or_default(), max).to_string();
                let request = Request {
                    id: str(&v["requestId"]),
                    method: field(&v["request"]["method"], 20),
                    url: cut(&masked(v["request"]["url"].as_str().unwrap_or_default()), URL_MAX).into(),
                    kind: field(&v["type"], 40),
                    ..Request::default()
                };
                self.seq += 1;
                self.network.add(self.seq, Entry::Network(request));
            }
            "Network.responseReceived" | "Network.loadingFailed" | "Network.loadingFinished" if self.network.wanted => {
                let id = v["requestId"].as_str().unwrap_or_default();
                for (seq, entry) in &mut self.network.entries {
                    let Entry::Network(request) = entry else { continue };
                    if request.id != id {
                        continue;
                    }
                    match method {
                        "Network.responseReceived" => {
                            request.status = v["response"]["status"].as_f64().map_or(request.status, |s| s as u16);
                            request.mime = cut(v["response"]["mimeType"].as_str().unwrap_or_default(), 100).into();
                        }
                        "Network.loadingFailed" => {
                            request.failed = cut(v["errorText"].as_str().filter(|e| !e.is_empty()).unwrap_or("failed"), 200).into();
                            request.done = true;
                        }
                        _ => request.done = true,
                    }
                    self.seq += 1;
                    *seq = self.seq;
                }
            }
            _ => {}
        }
    }

    /// The entries after `after`, by their seq, at most `limit`. And from where to ask again: `more`, if there is more by now.
    fn entries(&self, log: PageLog, after: Option<Count>, limit: Option<Positive>) -> Entries<'_> {
        let after = after.map_or(0, Count::get);
        let mut newer: Vec<_> = if log == PageLog::Console { &self.console } else { &self.network }.entries.iter().filter(|(seq, _)| *seq > after).collect();
        newer.sort_by_key(|(seq, _)| *seq);
        let all = newer.len();
        newer.truncate(limit.map_or(100, |limit| (limit.get() as usize).min(ENTRIES_MAX)));
        let next = count(newer.last().map_or(after, |(seq, _)| *seq));
        Entries { more: (newer.len() < all).then_some(next), next, rows: newer }
    }

    fn console(&self, it: &BrowserConsole, recording: PageRecording) -> PageLogReply {
        let Entries { rows, next, more } = self.entries(PageLog::Console, it.after, it.limit);
        let row = |(seq, entry): &(u64, Entry)| match entry {
            Entry::Console { level, text, source } => Some(PageLogRow { seq: count(*seq), level: *level, text: text.clone(), source: some(source) }),
            Entry::Network(_) => None,
        };
        PageLogReply { entries: rows.into_iter().filter_map(row).collect(), next, recording, after: more }
    }

    fn network(&self, it: &BrowserNetwork, recording: PageRecording) -> PageNetworkReply {
        let Entries { rows, next, more } = self.entries(PageLog::Network, it.after, it.limit);
        let row = |(seq, entry): &(u64, Entry)| match entry {
            Entry::Network(r) => Some(PageRequestRow {
                seq: count(*seq),
                method: r.method.clone(),
                url: r.url.clone(),
                kind: r.kind.clone(),
                done: r.done,
                failed: some(&r.failed),
                status: (r.status != 0).then_some(r.status),
                mime: some(&r.mime),
            }),
            Entry::Console { .. } => None,
        };
        PageNetworkReply { entries: rows.into_iter().filter_map(row).collect(), next, recording, after: more }
    }
}

struct Entries<'a> {
    rows: Vec<&'a (u64, Entry)>,
    next: Count,
    more: Option<Count>,
}

fn count(n: u64) -> Count {
    Count::default().plus(n)
}

fn some(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.into())
}

/// Of the console's kinds, and of the browser's own levels.
fn level(name: &str) -> LogLevel {
    match name {
        "error" | "assert" => LogLevel::Error,
        "warning" => LogLevel::Warning,
        "debug" | "verbose" => LogLevel::Debug,
        _ => LogLevel::Info,
    }
}

/// A console argument as text: a primitive's value, else the object's description.
fn remote_text(v: &Value) -> String {
    match &v["value"] {
        Value::String(s) => s.clone(),
        Value::Null if v.get("value").is_none() => ["unserializableValue", "description", "type"].iter().find_map(|k| v[*k].as_str()).unwrap_or_default().into(),
        value => value.to_string(),
    }
}

fn source(frame: &Value) -> String {
    match frame["url"].as_str().filter(|u| !u.is_empty()) {
        Some(url) => format!("{}:{}", masked(url), frame["lineNumber"].as_i64().unwrap_or(0) + 1),
        None => String::new(),
    }
}

enum Next {
    Wait,
    Done(Final),
    /// ...by a picture that is written now
    Picture(Picture),
}

fn ended(code: ErrorCode, why: impl Into<String>) -> Next {
    Next::Done(Refusal::new(code, why).into())
}

/// What browser_read.js answers.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Text {
    url: String,
    title: String,
    text: String,
    chars: u32,
    truncated: bool,
    frames: u32,
}

impl Page {
    pub fn agent_command(&mut self, command: &Command, by: &By, call: u64, step: &mut Step) -> Answer {
        self.agent.may(by)?;
        let (what, timeout, doing) = match command {
            Command::BrowserRead(it) => {
                let selector = it.selector.as_ref().map(selector).transpose()?.unwrap_or_default();
                (What::Read { mode: it.mode.unwrap_or(ReadMode::Text), selector, max: read_max(it.max_chars) }, READ_TIMEOUT, Doing::Reading)
            }
            Command::BrowserWait(it) => {
                let what = match &it.until {
                    PageEvent::Loaded(_) => What::Wait { mode: "ready", value: String::new() },
                    PageEvent::Selector(on) => What::Wait { mode: "has_selector", value: selector(&on.selector)? },
                    PageEvent::Text(on) => What::Wait { mode: "has_text", value: on.text.as_str().into() },
                    PageEvent::Url(on) => What::Address(on.url.as_str().into()),
                };
                (what, wait_timeout(it.timeout_ms), Doing::Waiting)
            }
            Command::BrowserScreenshot(it) => {
                let rect = it.rect.as_ref().map(|it| [it.x, it.y, it.w, it.h].map(|v| v as f32));
                (What::Shot(Shot { rect, of: self.document_id(), since: Some(step.now), ..Shot::default() }), SHOT_TIMEOUT, Doing::Reading)
            }
            Command::BrowserConsole(it) => {
                let recording = self.record(PageLog::Console, by, step.now);
                return Ok(Some(Final::ok::<BrowserConsole>(&self.agent.console(it, recording))));
            }
            Command::BrowserNetwork(it) => {
                let recording = self.record(PageLog::Network, by, step.now);
                return Ok(Some(Final::ok::<BrowserNetwork>(&self.agent.network(it, recording))));
            }
            other => return Err(Refusal::new(ErrorCode::WrongKind, format!("{} reads no page.", other.name().as_str()))),
        };
        self.agent.next_id += 1;
        let read = Read { id: self.agent.next_id, call, what, started: step.now, deadline: step.now + timeout, next_try: step.now, asked: None, reply: None };
        self.agent.reads.push(read);
        self.agent.touch(by, doing, step.now);
        Ok(None)
    }

    /// It is kept from now on, and for a while after the last call for it.
    fn record(&mut self, log: PageLog, by: &By, now: Instant) -> PageRecording {
        let recording = if log == PageLog::Console { &mut self.agent.console } else { &mut self.agent.network };
        let began_now = !std::mem::replace(&mut recording.wanted, true);
        self.agent.record_until = Some(now + RECORD_FOR);
        if began_now {
            self.agent.record_origin = text::real_origin(&self.url);
        }
        self.agent.touch(by, Doing::Reading, now);
        PageRecording { on: true, began_now, seconds: RECORD_FOR.as_secs() as u32 }
    }

    /// Everything agents have running or queued on the tab ends with this.
    pub fn end_agents(&mut self, step: &mut Step, code: ErrorCode, why: &str) {
        let why = Refusal::new(code, why);
        step.effects.push(Effect::CallOffShots { tab: self.key.tab, why: why.clone() });
        for read in std::mem::take(&mut self.agent.reads) {
            step.finish(read.call, why.clone());
        }
        while let Some(act) = self.acts.pop_front() {
            self.act_ended(act, Err(why.clone()), step);
        }
    }

    pub fn stop_agents(&mut self, step: &mut Step) {
        self.agent.end_recording();
        self.end_agents(step, ErrorCode::Stopped, STOPPED);
        self.agent.last = None;
    }

    pub fn take_over(&mut self, on: bool, step: &mut Step) {
        if std::mem::replace(&mut self.agent.user_control, on) != on {
            self.agent.control_changed = Some(step.now);
        }
        self.agent.last = Some(step.now);
        if on {
            self.end_agents(step, ErrorCode::UserHasControl, USER_HAS_CONTROL);
        }
    }

    pub fn agent_busy(&self) -> bool {
        !self.agent.reads.is_empty() || !self.acts.is_empty()
    }

    pub fn step_agent(&mut self, step: &mut Step) {
        if !self.agent.recording().is_empty() && self.agent.record_until.is_some_and(|at| step.due(at)) {
            self.agent.end_recording();
        }
        self.sync_recording(step);
        for mut read in std::mem::take(&mut self.agent.reads) {
            match self.read_step(&mut read, step) {
                Next::Wait => {
                    self.agent.reads.push(read);
                    continue;
                }
                Next::Done(answer) => step.finish(read.call, answer),
                Next::Picture(picture) => step.effects.push(Effect::Shot { call: read.call, tab: self.key.tab, picture }),
            }
            self.agent.linger(step.now); // from the end
        }
        if !self.agent_busy() && self.agent.last.is_some_and(|at| step.since(at, STRIP_LINGER)) {
            self.agent.last = None;
        }
    }

    /// The DevTools domains follow what is wanted.
    fn sync_recording(&mut self, step: &mut Step) {
        if self.ready(step).is_none() || self.agent.record_retry.is_some_and(|at| !step.due(at)) {
            return;
        }
        self.agent.record_retry = None;
        for (console, domains) in [(true, &["Runtime", "Log"][..]), (false, &["Network"][..])] {
            let recording = if console { &self.agent.console } else { &self.agent.network };
            let wanted = recording.wanted;
            if wanted == recording.on {
                continue;
            }
            let verb = if wanted { "enable" } else { "disable" };
            let sent = domains.iter().all(|domain| self.call(step, &format!("{domain}.{verb}"), json!({}), Call::Nobody));
            if sent {
                let recording = if console { &mut self.agent.console } else { &mut self.agent.network };
                recording.on = wanted;
            } else {
                self.agent.record_retry = Some(step.now + POLL);
                step.due(step.now + POLL);
            }
        }
    }

    fn read_step(&mut self, read: &mut Read, step: &mut Step) -> Next {
        let late = step.due(read.deadline);
        // the page: an unloaded tab loads into a free slot, never another tab's
        if self.browser.is_none() {
            self.lazy = false;
            if !self.message.is_empty() && !self.waiting {
                return ended(ErrorCode::NoPage, format!("The page isn't open: {}.", self.message));
            }
            return match (late, self.waiting) {
                (false, _) => Next::Wait,
                (true, true) => ended(ErrorCode::Busy, NO_ROOM),
                (true, false) => ended(ErrorCode::Timeout, "The page didn't open in time."),
            };
        }
        if let What::Address(part) = &read.what {
            return match late {
                _ if masked(&self.url).contains(part) => waited(step.now - read.started),
                false => Next::Wait,
                true => ended(ErrorCode::Timeout, format!("The page's address still didn't have {part:?} in it after {} ms.", (step.now - read.started).as_millis())),
            };
        }
        let world = self.overlay.world;
        let document = self.document_id();
        let another = match &mut read.what {
            What::Shot(shot) if shot.of != document => {
                *shot = Shot { rect: shot.rect, of: document, since: Some(step.now), ..Shot::default() };
                true
            }
            _ => read.asked.is_some() && read.asked != world,
        };
        if another {
            // the old document's answer may never come, and is not about this one if it does
            (read.asked, read.reply) = (None, None);
            self.agent.next_id += 1;
            read.id = self.agent.next_id;
        }
        if let Some(reply) = read.reply.take() {
            read.asked = None;
            let value = match reply.and_then(|json| string_value(&json)) {
                Ok(value) => value,
                Err(why) if late => return ended(ErrorCode::PageError, format!("The page didn't answer: {why}.")),
                Err(_) => {
                    // its document went while it ran: the new one is asked
                    read.next_try = step.now + POLL;
                    step.due(read.next_try);
                    return Next::Wait;
                }
            };
            let unreadable = || ended(ErrorCode::PageError, "The page's answer can't be read.");
            let Ok(answer @ Value::Object(_)) = serde_json::from_str::<Value>(&value) else { return unreadable() };
            if let Some(why) = answer["error"].as_str() {
                return ended(ErrorCode::NotOnPage, why); // (what can be wrong with a selector by itself was looked at before)
            }
            match &mut read.what {
                What::Read { mode, .. } => {
                    let Ok(Text { url, title, text, chars, truncated, frames }) = serde_json::from_value(answer) else { return unreadable() };
                    return Next::Done(Final::ok::<BrowserRead>(&BrowserReadReply { mode: *mode, url: masked(&url), title, text, chars: chars.into(), truncated, frames }));
                }
                What::Wait { .. } => {
                    if answer["found"] == true || answer["ready"] == true {
                        return waited(step.now - read.started);
                    }
                    read.next_try = step.now + POLL;
                }
                What::Address(_) => {}
                What::Shot(shot) => {
                    if answer["revealed"].as_i64().unwrap_or(0) > 0 {
                        return ended(ErrorCode::SensitiveVisible, "A password field on the page shows its text. There is no screenshot while it does.");
                    }
                    if answer["tainted"] == true {
                        return ended(ErrorCode::SensitiveVisible, "A password field on the page showed its text while the screenshot was taken, which was thrown away.");
                    }
                    if let Some(picture) = shot.picture.take() {
                        return Next::Picture(picture);
                    }
                    shot.passed = Some(self.newest_frame());
                }
            }
        }
        if let What::Shot(shot) = &mut read.what {
            if self.overlay.document_at.is_some_and(|at| !step.since(at, SHOT_NEW_DOCUMENT)) && !late {
                return Next::Wait;
            }
            let no_world = world.is_none() && shot.since.is_none_or(|at| step.since(at, SHOT_NO_WORLD));
            if no_world && shot.passed.is_none() {
                shot.passed = Some(self.newest_frame());
            }
            if shot.passed.is_some() && shot.picture.is_none() {
                let last = step.due(read.deadline - SHOT_VERIFY);
                if let Err(refusal) = self.take_picture(shot, last, step) {
                    return Next::Done(refusal.into());
                }
                if shot.picture.is_none() {
                    return Next::Wait;
                }
            }
            if no_world && let Some(picture) = shot.picture.take() {
                return Next::Picture(picture);
            }
        }
        if late {
            return match &read.what {
                What::Wait { mode, .. } => {
                    let what = match *mode {
                        "ready" => "The page hadn't loaded",
                        "has_selector" => "Nothing visible matched the selector",
                        _ => "The text wasn't on the page",
                    };
                    ended(ErrorCode::Timeout, format!("{what} after {} ms.", (step.now - read.started).as_millis()))
                }
                _ if world.is_none() => ended(ErrorCode::Timeout, "The page can't be read yet: it has no document."),
                _ => ended(ErrorCode::Timeout, "The page didn't answer in time."),
            };
        }
        let Some(context) = world.filter(|_| read.asked.is_none()) else { return Next::Wait };
        if !step.due(read.next_try) {
            return Next::Wait;
        }
        let expression = match &read.what {
            What::Read { mode, selector, max } => format!("({READ_JS})({},{},{max},\"\")", json!(mode_name(*mode)), json!(selector)),
            What::Address(_) => return Next::Wait,
            What::Wait { mode, value } => {
                if *mode == "ready" && self.load_awaited(step) {
                    return Next::Wait;
                }
                let (selector, text) = if *mode == "has_selector" { (value.as_str(), "") } else { ("", value.as_str()) };
                format!("({READ_JS})({},{},0,{})", json!(mode), json!(selector), json!(text))
            }
            What::Shot(shot) => {
                // watched from the first look until the one that has the picture
                let look = if shot.picture.is_some() { "verify" } else { "arm" };
                format!("({ACT_JS})({})", json!({ "op": "revealed", look: read.id }))
            }
        };
        if self.evaluate(step, context, &expression, true, Call::Read(read.id)) {
            read.asked = Some(context);
        } else {
            read.next_try = step.now + POLL;
            step.due(read.next_try);
        }
        Next::Wait
    }

    /// A navigation was just asked for, or its page loads.
    fn load_awaited(&self, step: &mut Step) -> bool {
        self.loading || self.navigate_asked.is_some_and(|at| self.overlay.document_at.is_none_or(|document| document < at) && !step.since(at, NAVIGATION_SETTLE))
    }

    /// Runs code in our world on the page.
    pub fn evaluate(&mut self, step: &Step, context: i64, expression: &str, by_value: bool, call: Call) -> bool {
        let mut params = json!({ "expression": expression, "contextId": context, "silent": true });
        if call != Call::Nobody {
            params["returnByValue"] = by_value.into();
        }
        self.call(step, "Runtime.evaluate", params, call)
    }

    fn document_id(&self) -> DocumentId {
        (self.navigations, self.documents, self.overlay.world)
    }

    /// 0: none.
    fn newest_frame(&self) -> u64 {
        self.slot.as_ref().and_then(|s| s.ring().newest()).map_or(0, |f| f.seq)
    }

    /// Copies the frame a screenshot waits for, once it is there. A tab on screen gives one from
    /// after its size settled; one that is not is painted for this, unseen. `last`: a tab whose size
    /// never settles gives what it has, if that was painted after the page was looked at.
    fn take_picture(&mut self, shot: &mut Shot, last: bool, step: &mut Step) -> Result<(), Refusal> {
        let (Some(id), Some(passed)) = (self.browser, shot.passed) else { return Ok(()) };
        let newest = self.newest_frame();
        if shot.newer_than.is_none() && (!self.visible || step.since(self.resized, SHOT_SETTLE) && step.since(self.paint_since, SHOT_SETTLE)) {
            shot.newer_than = Some(newest);
            step.engine.set_hidden(id, false);
            step.engine.invalidate(id);
        }
        let no_frame = |why: &str| Refusal::new(ErrorCode::NoFrame, why);
        if !shot.newer_than.is_some_and(|before| newest > before) && !(last && newest > passed) {
            return if last { Err(no_frame("The page has drawn nothing yet.")) } else { Ok(()) };
        }
        if step.pictures == 0 {
            return Err(shots_busy());
        }
        let slot = self.slot.clone();
        let Some((slot, frame)) = slot.and_then(|s| s.ring().newest().map(|f| (s.clone(), f))) else { return Err(no_frame("The page has drawn nothing yet.")) };
        let scale = self.view.1;
        let Some(area) = frame_rect(shot.rect, scale, (frame.width, frame.height)) else { return Err(Refusal::new(ErrorCode::BadArguments, "`rect`: nothing of the page is in it.")) };
        let Some(pixels) = slot.ring().read(area) else { return Err(no_frame("What it has drawn could not be read.")) };
        step.pictures -= 1;
        shot.picture = Some(Picture { pixels, area, scale, on_screen: self.visible });
        Ok(())
    }

    // ---- the strip ----

    pub fn strip_shows(&self) -> bool {
        self.agent.last.is_some() || self.agent_busy() || !self.agent.recording().is_empty() || self.agent.user_control
    }

    /// The strip's words.
    pub fn strip_text(&self) -> Option<String> {
        if !self.strip_shows() {
            return None;
        }
        let a = &self.agent;
        let who = a.by.name();
        let doing = self.agent_doing().is_some();
        let recording: Vec<&str> = a.recording().into_iter().map(|log| if log == PageLog::Console { "console" } else { "network" }).collect();
        let recording = if recording.is_empty() { String::new() } else { format!("recording {}", recording.join(", ")) };
        Some(match () {
            () if a.user_control => format!("You have control · {who} waits"),
            () if doing && !recording.is_empty() => format!("{who} is {} · {recording}", a.doing.words()),
            () if doing => {
                let target = if a.doing.acts() && !a.target.is_empty() { format!("“{}”", text::one_line(cut(&a.target, 60))) } else { "this page".into() };
                format!("{who} is {} {target}", a.doing.words())
            }
            () => format!("{who} is {recording}"),
        })
    }

    /// What the agent does here, while it does it.
    pub fn agent_doing(&self) -> Option<&'static str> {
        (self.agent.last.is_some() || self.agent_busy()).then(|| self.agent.doing.words())
    }
}

fn waited(time: Duration) -> Next {
    Next::Done(Final::ok::<BrowserWait>(&BrowserWaitReply { waited_ms: count(time.as_millis() as u64) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_clamped() {
        assert_eq!([0, 5, 500, u32::MAX].map(|max| read_max(Positive::new(max))), [READ_DEFAULT, 100, 500, READ_MAX]);
        assert_eq!([0, 50, u32::MAX].map(|ms| wait_timeout(Positive::new(ms))), [WAIT_DEFAULT, Duration::from_millis(50), WAIT_MAX]);
    }

    fn recorded(a: &Agent, after: u32, limit: u32) -> (Value, Value) {
        let (after, limit) = (Some(Count::from(after)), Positive::new(limit));
        let recording = || PageRecording { on: true, began_now: true, seconds: 300 };
        let tab = deckhand_protocol::id::TabId::here(1);
        let console = a.console(&BrowserConsole { tab, after, limit }, recording());
        let network = a.network(&BrowserNetwork { tab, after, limit }, recording());
        (json!(console), json!(network))
    }

    fn recording(origin: &str) -> Agent {
        let mut a = Agent { record_origin: origin.into(), ..Agent::default() };
        (a.console.wanted, a.network.wanted) = (true, true);
        a
    }

    #[test]
    fn the_console_is_recorded_without_secrets() {
        let mut a = recording("https://a.b");
        a.event(
            "Runtime.consoleAPICalled",
            &json!({"type": "log", "args": [{"value": "see https://a.b/?token=hunter2"}, {"value": 3}, {"value": null}, {"description": "Object"}, {"unserializableValue": "NaN"}], "stackTrace": {"callFrames": [{"url": "https://a.b/x.js?key=hunter2", "lineNumber": 4}]}}),
        );
        a.event("Runtime.exceptionThrown", &json!({"exceptionDetails": {"text": "Uncaught", "exception": {"description": "Error: no"}, "url": "", "lineNumber": 1}}));
        a.event("Log.entryAdded", &json!({"entry": {"level": "error", "source": "network", "text": "404"}}));
        let (got, _) = recorded(&a, 0, 0);
        assert_eq!(got["entries"][0], json!({"seq": 1, "level": "info", "text": "see https://a.b/?token=*** 3 null Object NaN", "source": "https://a.b/x.js?key=***:5"}));
        assert_eq!(got["entries"][1], json!({"seq": 2, "level": "error", "text": "Error: no"}));
        assert_eq!(got["entries"][2], json!({"seq": 3, "level": "error", "text": "404", "source": "network"}));
        assert_eq!((&got["next"], got.get("after"), &got["recording"]), (&json!(3), None, &json!({"on": true, "began_now": true, "seconds": 300})));
        let (part, _) = recorded(&a, 1, 1);
        assert_eq!((part["entries"].as_array().unwrap().len(), &part["next"], &part["after"]), (1, &json!(2), &json!(2)), "there is more");
        assert_eq!(recorded(&a, 3, 0).0["next"], 3);
    }

    #[test]
    fn a_request_shows_again_when_it_is_answered() {
        let mut a = recording("https://a.b");
        for id in ["1", "2"] {
            a.event("Network.requestWillBeSent", &json!({"requestId": id, "type": "XHR", "request": {"method": "GET", "url": "https://u:[REDACTED]@a.b/?sig=hunter2"}}));
        }
        a.event("Network.responseReceived", &json!({"requestId": "1", "response": {"status": 200, "mimeType": "text/html"}}));
        let (_, got) = recorded(&a, 2, 0);
        assert_eq!(got["entries"], json!([{"seq": 3, "method": "GET", "url": "https://a.b/?sig=***", "kind": "XHR", "status": 200, "mime": "text/html", "done": false}]));
        a.event("Network.loadingFailed", &json!({"requestId": "2"}));
        assert_eq!(recorded(&a, 3, 0).1["entries"][0]["failed"], "failed");
        for id in 0..ENTRIES_MAX * 2 {
            a.event("Network.requestWillBeSent", &json!({"requestId": id.to_string()}));
        }
        assert_eq!(a.network.entries.len(), ENTRIES_MAX);
    }

    #[test]
    fn another_origin_ends_the_recording_and_what_led_there() {
        let mut a = recording("");
        a.log(LogLevel::Info, "x", String::new());
        let to = |url: &str| json!({"frame": {"url": url}});
        a.event("Page.frameNavigated", &to("https://a.b/1"));
        a.event("Page.frameNavigated", &to("https://a.b/2"));
        assert_eq!((a.recording(), a.console.entries.len()), (vec![PageLog::Console, PageLog::Network], 1));
        a.event("Page.frameNavigated", &to("https://c.d"));
        assert_eq!((a.recording(), a.console.entries.len()), (vec![], 0));
        a.event("Runtime.consoleAPICalled", &json!({"type": "log", "args": []}));
        assert_eq!(a.console.entries.len(), 0, "its domains are still on");
    }
}

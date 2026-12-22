//! What agents read of a page (src/browser_agent.odin): its text, screenshots, waits, the console
//! and network recordings, and the strip that tells the user about it.
//!
//! Reads run src/native/browser_read.js in the overlay's isolated world, which the page's scripts
//! cannot see; form values are never read. Recording is off until it is asked for (its DevTools
//! domains are a bot check's tell) and ends by itself, on Stop, and when the page goes to another
//! origin.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use deckhand_wire::msg::TabHostCaller;
use deckhand_wire::result::CommandResult;
use serde_json::{Value, json};

use crate::command::{Command, Rect, done, pending, refused};
use crate::page::{Answer, Call, Page, string_value};
use crate::step::{Effect, Step};
use crate::text::{self, SELECTOR_UNSUPPORTED, cut, masked, selector_ok, text_masked};

pub const READ_JS: &str = include_str!("../../../../src/native/browser_read.js");
pub const ACT_JS: &str = include_str!("../../../../src/native/browser_act.js");

const READ_DEFAULT: i64 = 20_000;
const READ_MAX: i64 = 200_000;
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
/// A wait for a load right after a navigation: its document, or this long.
const NAVIGATION_SETTLE: Duration = Duration::from_secs(3);
const RECORD_FOR: Duration = Duration::from_secs(5 * 60);
const ENTRIES_MAX: usize = 300;
const TEXT_MAX: usize = 2000;
const URL_MAX: usize = 500;
/// The strip stays this long after the last command.
const STRIP_LINGER: Duration = Duration::from_secs(4);

pub const USER_HAS_CONTROL: &str =
    "the user has taken over this tab (Take over, or their own click or key in it while you acted): stop using it and wait for the user, who hands it back with Hand back";
const STOPPED: &str = "stopped by the user (Stop on the page's agent strip)";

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

pub fn is_agent(caller: &TabHostCaller) -> bool {
    matches!(caller.kind.as_str(), "panel" | "control" | "mod")
}

#[derive(Clone, Debug)]
enum Entry {
    Console { level: String, text: String, source: String },
    Network(Request),
}

#[derive(Clone, Debug, Default)]
struct Request {
    id: String,
    method: String,
    url: String,
    kind: String,
    status: i64,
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
    /// what the user calls Deckhand's own agent
    pub name: std::rc::Rc<str>,
    /// the last agent that used the tab
    caller: TabHostCaller,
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
    request_id: u64,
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
        mode: String,
        selector: String,
        max: i64,
    },
    /// a load, a selector or a text
    Wait {
        mode: &'static str,
        value: String,
    },
    Shot {
        rect: Option<Rect>,
        checked: bool,
        newer_than: Option<u64>,
    },
}

fn read_max(max: i64) -> i64 {
    if max <= 0 { READ_DEFAULT } else { max.clamp(100, READ_MAX) }
}

fn wait_timeout(ms: i64) -> Duration {
    u64::try_from(ms).ok().filter(|ms| *ms > 0).map_or(WAIT_DEFAULT, |ms| Duration::from_millis(ms).min(WAIT_MAX))
}

pub fn unsupported_selector() -> CommandResult {
    refused("selector_unsupported", SELECTOR_UNSUPPORTED)
}

impl Agent {
    /// The strip shows an agent's use of the tab, never the user's own or a script's.
    pub fn touch(&mut self, caller: &TabHostCaller, doing: Doing, now: Instant) {
        if is_agent(caller) {
            (self.caller, self.doing, self.last) = (caller.clone(), doing, Some(now));
        }
    }

    /// Who the strip names.
    pub fn who(&self) -> &str {
        self.who_is(&self.caller)
    }

    pub fn who_is(&self, caller: &TabHostCaller) -> &str {
        match caller.kind.as_str() {
            "panel" if caller.claude => "Claude",
            "panel" => "pi",
            "control" => &self.name,
            "mod" => "mod",
            _ => "An agent",
        }
    }

    pub fn linger(&mut self, now: Instant) {
        self.last = self.last.map(|_| now);
    }

    /// An agent's call on a tab the user has taken over.
    pub fn refusal(&self, caller: &TabHostCaller) -> Option<CommandResult> {
        (self.user_control && is_agent(caller)).then(|| refused("user_has_control", USER_HAS_CONTROL))
    }

    pub fn recording(&self) -> &'static str {
        match (self.console.wanted, self.network.wanted) {
            (true, true) => "console,network",
            (true, false) => "console",
            (false, true) => "network",
            _ => "",
        }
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
        self.reads.iter().any(|r| matches!(r.what, What::Shot { checked: true, .. }))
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

    fn log(&mut self, level: &str, text: &str, source: String) {
        self.seq += 1;
        self.console.add(self.seq, Entry::Console { level: cut(level, 40).into(), text: cut(&text_masked(text), TEXT_MAX).into(), source: cut(&source, URL_MAX).into() });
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
                self.log(v["type"].as_str().unwrap_or_default(), &args.join(" "), source(frame));
            }
            "Runtime.exceptionThrown" if self.console.wanted => {
                let d = &v["exceptionDetails"];
                let text = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or_default();
                self.log("exception", text, source(d));
            }
            "Log.entryAdded" if self.console.wanted => {
                let e = &v["entry"];
                let level = format!("{} ({})", str(&e["level"]), str(&e["source"]));
                self.log(&level, e["text"].as_str().unwrap_or_default(), masked(e["url"].as_str().unwrap_or_default()));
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
                            request.status = v["response"]["status"].as_f64().map_or(request.status, |s| s as i64);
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

    /// The entries after `since`, by their seq.
    fn entries(&self, console: bool, since: u64, limit: i64, started: bool) -> Value {
        let limit = usize::try_from(limit).ok().filter(|l| *l > 0).map_or(100, |l| l.min(ENTRIES_MAX));
        let mut newer: Vec<_> = if console { &self.console } else { &self.network }.entries.iter().filter(|(seq, _)| *seq > since).collect();
        newer.sort_by_key(|(seq, _)| *seq);
        newer.truncate(limit);
        let next = newer.last().map_or(since, |(seq, _)| *seq);
        let entries: Vec<Value> = newer.into_iter().map(|(seq, entry)| entry_json(*seq, entry)).collect();
        json!({ "recording": { "on": true, "started_now": started, "for_s": RECORD_FOR.as_secs() }, "entries": entries, "next": next })
    }
}

fn entry_json(seq: u64, entry: &Entry) -> Value {
    let mut out = match entry {
        Entry::Console { level, text, source } => json!({ "seq": seq, "level": level, "text": text, "source": source }),
        Entry::Network(r) => json!({ "seq": seq, "method": r.method, "url": r.url, "type": r.kind, "status": r.status, "mime": r.mime, "failed": r.failed, "done": r.done }),
    };
    if let Some(o) = out.as_object_mut() {
        o.retain(|k, v| !(matches!(k.as_str(), "source" | "mime" | "failed") && v == "" || k == "status" && *v == 0));
    }
    out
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
    Done(CommandResult, bool),
}

fn ended(code: &str, why: impl Into<String>) -> Next {
    Next::Done(refused(code, why), false)
}

impl Page {
    pub fn agent_command(&mut self, command: Command, caller: &TabHostCaller, request_id: u64, step: &mut Step) -> Answer {
        if let Some(refusal) = self.agent.refusal(caller) {
            return refusal.into();
        }
        let (what, timeout, doing) = match command {
            Command::BrowserRead { mode, selector, max, .. } => {
                if !["", "text", "outline", "html"].contains(&mode.as_str()) {
                    return CommandResult::fail("mode is text, outline or html").into();
                }
                if !selector.is_empty() && !selector_ok(&selector) {
                    return unsupported_selector().into();
                }
                let mode = if mode.is_empty() { "text".into() } else { mode };
                (What::Read { mode, selector, max: read_max(max) }, READ_TIMEOUT, Doing::Reading)
            }
            Command::BrowserPageWait { what, value, timeout_ms, .. } => {
                let mode = match what.as_str() {
                    "" | "load" => "ready",
                    "selector" => "has_selector",
                    "text" => "has_text",
                    _ => return CommandResult::fail("for is load, selector or text").into(),
                };
                if mode != "ready" && value.is_empty() {
                    return CommandResult::fail("value is needed (the selector or the text)").into();
                }
                if mode == "has_selector" && !selector_ok(&value) {
                    return unsupported_selector().into();
                }
                (What::Wait { mode, value }, wait_timeout(timeout_ms), Doing::Waiting)
            }
            Command::BrowserScreenshot { rect, has_rect, .. } => {
                if has_rect && !(rect.w > 0.0 && rect.h > 0.0) {
                    return refused("bad_args", "rect needs a width and a height").into();
                }
                (What::Shot { rect: has_rect.then_some(rect), checked: false, newer_than: None }, SHOT_TIMEOUT, Doing::Reading)
            }
            Command::BrowserConsole { since, limit, .. } => return self.record(true, since, limit, caller, step.now),
            Command::BrowserNetwork { since, limit, .. } => return self.record(false, since, limit, caller, step.now),
            _ => return CommandResult::fail("not a browser agent command").into(),
        };
        self.agent.next_id += 1;
        let read = Read { id: self.agent.next_id, request_id, what, started: step.now, deadline: step.now + timeout, next_try: step.now, asked: None, reply: None };
        self.agent.reads.push(read);
        self.agent.touch(caller, doing, step.now);
        Answer { wait_ms: timeout.as_millis() as u64, ..Answer::from(pending()).changed() }
    }

    /// browser_console, browser_network: what was recorded; the first call starts it.
    fn record(&mut self, console: bool, since: u64, limit: i64, caller: &TabHostCaller, now: Instant) -> Answer {
        let recording = if console { &mut self.agent.console } else { &mut self.agent.network };
        let started = !std::mem::replace(&mut recording.wanted, true);
        self.agent.record_until = Some(now + RECORD_FOR);
        if started {
            self.agent.record_origin = text::real_origin(&self.url);
        }
        self.agent.touch(caller, Doing::Reading, now);
        Answer { private: true, ..Answer::from(done(self.agent.entries(console, since, limit, started))).changed() }
    }

    /// Everything agents have running or queued on the tab ends with this.
    pub fn end_agents(&mut self, step: &mut Step, code: &str, why: &str) {
        for read in std::mem::take(&mut self.agent.reads) {
            step.finish(read.request_id, refused(code, why), false);
        }
        while let Some(act) = self.acts.pop_front() {
            self.act_ended(act, refused(code, why), step);
        }
    }

    pub fn stop_agents(&mut self, step: &mut Step) {
        self.agent.end_recording();
        self.end_agents(step, "stopped", STOPPED);
        self.agent.last = None;
    }

    pub fn take_over(&mut self, on: bool, step: &mut Step) {
        if std::mem::replace(&mut self.agent.user_control, on) != on {
            self.agent.control_changed = Some(step.now);
        }
        self.agent.last = Some(step.now);
        if on {
            self.end_agents(step, "user_has_control", USER_HAS_CONTROL);
        }
    }

    /// The requester is gone, or no longer wants it. False: nothing of it runs here.
    pub fn cancel(&mut self, request_id: u64, why: &str, step: &mut Step) -> bool {
        let result = || refused("cancelled", why);
        if let Some(i) = self.agent.reads.iter().position(|r| r.request_id == request_id) {
            self.agent.reads.swap_remove(i);
            step.finish(request_id, result(), false);
            return true;
        }
        let Some(i) = self.acts.iter().position(|a| a.request_id == request_id) else { return false };
        if let Some(act) = self.acts.remove(i) {
            self.act_ended(act, result(), step);
        }
        true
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
                Next::Wait => self.agent.reads.push(read),
                Next::Done(result, private) => {
                    if !result.pending {
                        step.finish(read.request_id, result, private);
                    }
                    self.agent.linger(step.now); // from the end
                }
            }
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
                return ended("no_page", format!("the page is not open: {} (browser_reload opens it again)", self.message));
            }
            return match (late, self.waiting) {
                (false, _) => Next::Wait,
                (true, true) => ended("no_slot", "no page slot is free: too many open pages (the user's tabs keep theirs); close a browser tab or try later"),
                (true, false) => ended("timeout", "the page did not open in time"),
            };
        }
        let world = self.overlay.world;
        if !matches!(read.what, What::Shot { .. }) && read.asked.is_some() && read.asked != world {
            (read.asked, read.reply) = (None, None); // the old document's answer may never come
        }
        if let Some(reply) = read.reply.take() {
            read.asked = None;
            let value = match reply.and_then(|json| string_value(&json)) {
                Ok(value) => value,
                Err(why) if late => return ended("page_error", format!("the page did not answer: {why}")),
                Err(_) => {
                    // its document went while it ran: the new one is asked
                    read.next_try = step.now + POLL;
                    step.due(read.next_try);
                    return Next::Wait;
                }
            };
            let Ok(mut answer @ Value::Object(_)) = serde_json::from_str::<Value>(&value) else { return ended("page_error", "the page's answer was not readable") };
            if let Some(why) = answer["error"].as_str() {
                return ended("bad_args", why);
            }
            match &mut read.what {
                What::Read { .. } => {
                    if let Some(url) = answer["url"].as_str().map(masked) {
                        answer["url"] = url.into();
                    }
                    return Next::Done(done(answer), true);
                }
                What::Wait { .. } => {
                    if answer["found"] == true || answer["ready"] == true {
                        return Next::Done(done(json!({ "waited_ms": (step.now - read.started).as_millis() as u64 })), false);
                    }
                    read.next_try = step.now + POLL;
                }
                What::Shot { checked, .. } => {
                    if answer["revealed"].as_i64().unwrap_or(0) > 0 {
                        return ended(
                            "sensitive_visible",
                            "a password field on the page shows its text (a \"show password\" button was used): no screenshot while it shows. Ask the user to hide it, or to press Take over",
                        );
                    }
                    *checked = true;
                }
            }
        }
        if let What::Shot { checked, .. } = &mut read.what {
            if !*checked && world.is_none() && step.since(read.started, SHOT_NO_WORLD) {
                *checked = true;
            }
            if *checked {
                return self.shot_step(read, late, step);
            }
        }
        if late {
            return match &read.what {
                What::Wait { mode, .. } => {
                    let what = match *mode {
                        "ready" => "the page to load",
                        "has_selector" => "a visible element matching the selector",
                        _ => "the text",
                    };
                    ended("timeout", format!("timed out after {} ms waiting for {what}", (step.now - read.started).as_millis()))
                }
                _ if world.is_none() => ended("timeout", "the page is not ready to be read (no document yet)"),
                _ => ended("timeout", "the page did not answer in time"),
            };
        }
        let Some(context) = world.filter(|_| read.asked.is_none()) else { return Next::Wait };
        if !step.due(read.next_try) {
            return Next::Wait;
        }
        let expression = match &read.what {
            What::Read { mode, selector, max } => format!("({READ_JS})({},{},{max},\"\")", json!(mode), json!(selector)),
            What::Wait { mode, value } => {
                if *mode == "ready" && self.load_awaited(step) {
                    return Next::Wait;
                }
                let (selector, text) = if *mode == "has_selector" { (value.as_str(), "") } else { ("", value.as_str()) };
                format!("({READ_JS})({},{},0,{})", json!(mode), json!(selector), json!(text))
            }
            What::Shot { .. } => format!(r#"({ACT_JS})({{"op":"revealed"}})"#),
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

    /// A tab on screen gives a frame from after its size settled; one that is not is painted for
    /// this, unseen.
    fn shot_step(&mut self, read: &mut Read, late: bool, step: &mut Step) -> Next {
        let (Some(id), What::Shot { rect, newer_than, .. }) = (self.browser, &mut read.what) else { return Next::Wait };
        let newest = self.slot.as_ref().and_then(|s| s.ring().newest()).map(|f| f.seq);
        if !late {
            if newer_than.is_none() {
                let settled = !self.visible || step.since(self.resized, SHOT_SETTLE) && step.since(self.paint_since, SHOT_SETTLE);
                if settled {
                    *newer_than = Some(newest.unwrap_or(0));
                    step.engine.set_hidden(id, false);
                    step.engine.invalidate(id);
                }
                return Next::Wait;
            }
            if newest <= *newer_than {
                return Next::Wait;
            }
        } else if newest.is_none() || !self.visible && newest <= newer_than.or(Some(0)) {
            return ended("no_frame", "the page has painted no frame yet");
        }
        step.effects.push(Effect::Shot { request_id: read.request_id, tab_id: self.tab_id, rect: *rect, scale: self.view.1, on_screen: self.visible });
        Next::Done(pending(), false)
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
        let who = a.who();
        let doing = a.last.is_some() || self.agent_busy();
        let recording = match a.recording() {
            "" => String::new(),
            what => format!("recording {}", what.replace(',', ", ")),
        };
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

    pub fn agent_facts(&self) -> Option<Value> {
        let a = &self.agent;
        self.strip_shows().then(
            || json!({ "who": a.who(), "doing": a.doing.words(), "busy": self.agent_busy(), "recording": a.recording(), "target": a.target, "acting": !self.acts.is_empty(), "user": a.user_control }),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_are_clamped() {
        assert_eq!((read_max(0), read_max(-1), read_max(5), read_max(500), read_max(i64::MAX)), (READ_DEFAULT, READ_DEFAULT, 100, 500, READ_MAX));
        assert_eq!((wait_timeout(0), wait_timeout(-5), wait_timeout(50), wait_timeout(i64::MAX)), (WAIT_DEFAULT, WAIT_DEFAULT, Duration::from_millis(50), WAIT_MAX));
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
        let got = a.entries(true, 0, 0, true);
        assert_eq!(got["entries"][0], json!({"seq": 1, "level": "log", "text": "see https://a.b/?token=*** 3 null Object NaN", "source": "https://a.b/x.js?key=***:5"}));
        assert_eq!(got["entries"][1], json!({"seq": 2, "level": "exception", "text": "Error: no"}));
        assert_eq!(got["entries"][2]["level"], "error (network)");
        assert_eq!((&got["next"], &got["recording"]), (&json!(3), &json!({"on": true, "started_now": true, "for_s": 300})));
        assert_eq!(a.entries(true, 1, 1, false)["entries"].as_array().unwrap().len(), 1);
        assert_eq!(a.entries(true, 3, 0, false)["next"], 3);
    }

    #[test]
    fn a_request_shows_again_when_it_is_answered() {
        let mut a = recording("https://a.b");
        for id in ["1", "2"] {
            a.event("Network.requestWillBeSent", &json!({"requestId": id, "type": "XHR", "request": {"method": "GET", "url": "https://u:[REDACTED]@a.b/?sig=hunter2"}}));
        }
        a.event("Network.responseReceived", &json!({"requestId": "1", "response": {"status": 200, "mimeType": "text/html"}}));
        let got = a.entries(false, 2, 0, false);
        assert_eq!(got["entries"], json!([{"seq": 3, "method": "GET", "url": "https://a.b/?sig=***", "type": "XHR", "status": 200, "mime": "text/html", "done": false}]));
        a.event("Network.loadingFailed", &json!({"requestId": "2"}));
        assert_eq!(a.entries(false, 3, 0, false)["entries"][0]["failed"], "failed");
        for id in 0..ENTRIES_MAX * 2 {
            a.event("Network.requestWillBeSent", &json!({"requestId": id.to_string()}));
        }
        assert_eq!(a.network.entries.len(), ENTRIES_MAX);
    }

    #[test]
    fn another_origin_ends_the_recording_and_what_led_there() {
        let mut a = recording("");
        a.log("log", "x", String::new());
        let to = |url: &str| json!({"frame": {"url": url}});
        a.event("Page.frameNavigated", &to("https://a.b/1"));
        a.event("Page.frameNavigated", &to("https://a.b/2"));
        assert_eq!((a.recording(), a.console.entries.len()), ("console,network", 1));
        a.event("Page.frameNavigated", &to("https://c.d"));
        assert_eq!((a.recording(), a.console.entries.len()), ("", 0));
        a.event("Runtime.consoleAPICalled", &json!({"type": "log", "args": []}));
        assert_eq!(a.console.entries.len(), 0, "its domains are still on");
    }
}

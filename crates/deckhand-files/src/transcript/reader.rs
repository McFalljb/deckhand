//! A chat, line by line, whoever wrote it: what was said, what was called and what came of it, and what the chat is.
//!
//! Everybody who counts turns counts them here, so turn 5 is the same one everywhere. **A turn is something that was said,** as in
//! v1, whose notes cite them: a call belongs to the one before it, and what a program put into the user's mouth is none.

use super::{Call, Clean, Harness, Helper, Object, Outcome, Usage, calls, claude, codex, copilot, filled, full_model, hash, key, object, parse, pi, text};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;

/// What a chat is, as far as it was read. Times are seconds since 1970.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct About {
    /// The harness's own name for it, if the file says one.
    pub conversation: Option<String>,
    /// Where it was begun. `None` also if that has a secret in its name.
    pub folder: Option<String>,
    /// The last one that it says.
    pub model: Option<Clean>,
    /// A helper's: the first that the chat says, else its folder's.
    pub role: Option<Clean>,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub turns: u32,
    /// As v1 counted them, whose notes cite them. It passed over what stood on a long line. **The turn that v1 called `n` is the one that
    /// `turns` says after the line with which this becomes `n`.** If both are the same at the end, they always were. It isn't stored: who asks
    /// for it reads the chat from its start.
    #[serde(skip)]
    pub v1_turns: u32,
    pub work: Work,
}
/// What was done in a chat, and what that took. What its harness doesn't write down is `None`, and never 0.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Work {
    pub calls: Option<u64>,
    /// Without a search that found nothing: most of them say that as if they had failed.
    pub failed_calls: Option<u64>,
    /// So many of them one after the other, at most.
    pub failed_in_a_row: Option<u64>,
    /// Turns that the user broke off.
    pub interrupted: Option<u64>,
    /// As the harness counts them: in Codex's are those from the cache.
    pub tokens_in: Option<u64>,
    pub tokens_out: Option<u64>,
    pub tokens_from_cache: Option<u64>,
    /// In millionths of a US dollar.
    pub cost: Option<u64>,
}

/// A thing in a chat, as it stands there: **with its secrets.** Who keeps or shows any of it makes it [`Clean`].
#[derive(Clone, PartialEq, Debug)]
pub struct Part<'a> {
    /// The turn that it is, or that it belongs to. 0: before the first.
    pub turn: u32,
    pub at: i64,
    pub what: What<'a>,
}
#[derive(Clone, PartialEq, Debug)]
pub enum What<'a> {
    Said {
        by_user: bool,
        text: String,
    },
    Call(Call<'a>),
    Outcome {
        /// The name of what was called, if it says it again.
        tool: Option<&'a str>,
        outcome: Outcome<'a>,
        /// Whether it says so, or its text does.
        failed: bool,
    },
}
type Each<'e> = &'e mut dyn FnMut(Part<'_>);

/// Reads one chat from its start. It can be stored after any line and go on with the next one. No text and no name of anything is in it as
/// the chat has it, but the chat's own id and folder: these are [`key`]s.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Reader {
    harness: Harness,
    is_helper: bool,
    /// The role is one that the chat says, and not only its folder's.
    has_role: bool,
    about: About,
    titles: Titles,
    origin: claude::Origin,
    /// Of Codex: whether a person has it. `None`: it hasn't begun as one of Codex's does.
    codex: Option<bool>,
    /// Its id has a secret in it, so nobody can ask for it.
    is_nameless: bool,
    /// Whether it has said where it was begun, also if that isn't told.
    has_folder: bool,
    twins: codex::Turns,
    #[serde(skip)]
    v1_twins: codex::Turns,
    /// Calls that failed since the last one that didn't.
    failed: u64,
    /// Those of a search that wait for what comes of them, by a hash of their id.
    searches: BTreeSet<u64>,
    /// The user has broken off this turn. It can be written down twice.
    is_interrupted: bool,
    /// The last answer with a usage, by a hash of its id, and what it took: Claude Code writes both once for each part of it.
    last: Option<(u64, [Option<u64>; 4])>,
    /// The time of the last line that said one.
    now: i64,
}
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
struct Titles {
    given: Option<Clean>,
    asked: Option<Clean>,
    made: Option<Clean>,
    summary: Option<Clean>,
}

impl Reader {
    /// `written`: when the file was, for a chat that says no times. `helper`: another chat started it, as its place says
    /// ([`Harness::chat_at`]).
    pub fn new(harness: Harness, written: i64, helper: Option<&Helper>) -> Self {
        let work = match harness {
            Harness::Antigravity => Work::default(),
            _ => Work { calls: Some(0), failed_calls: Some(0), failed_in_a_row: Some(0), interrupted: Some(0), ..Work::default() },
        };
        Self {
            harness,
            is_helper: helper.is_some(),
            has_role: false,
            about: About { work, role: helper.and_then(|helper| helper.role.clone()), ..About::default() },
            titles: Titles::default(),
            origin: claude::Origin::default(),
            codex: None,
            is_nameless: false,
            has_folder: false,
            twins: codex::Turns::default(),
            v1_twins: codex::Turns::default(),
            failed: 0,
            searches: BTreeSet::new(),
            is_interrupted: false,
            last: None,
            now: written,
        }
    }
    pub fn about(&self) -> &About {
        &self.about
    }
    /// The name that the user gave it, else the first thing they asked, else one that a program made. `None`: it has none.
    pub fn title(&self) -> Option<&Clean> {
        let Titles { given, asked, made, summary } = &self.titles;
        [given, asked, made, summary].into_iter().flatten().next()
    }
    /// Whether it is a chat that a person has with their agent, or of a helper in one. Not what a program had over the SDK, or a file that is no
    /// chat. `None`: nobody can tell yet, or it looks like a program's so far, and a line that comes can change that.
    pub fn is_a_persons(&self) -> Option<bool> {
        let is = match self.harness {
            _ if self.is_nameless => Some(false),
            _ if self.is_helper => Some(true),
            Harness::Claude => self.origin.is_a_persons(),
            Harness::Codex => self.codex,
            _ => Some(true),
        };
        is.filter(|is| !is || self.about.turns > 0 || self.title().is_some())
    }

    /// Takes in the next line, without its end.
    pub fn line(&mut self, line: &[u8], each: Each<'_>) {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        let Some(object) = parse(line) else {
            // (one of Codex's begins with an object)
            if self.harness == Harness::Codex && !line.trim_ascii().is_empty() {
                self.codex.get_or_insert(false);
            }
            return;
        };
        let (before, has_v1) = (self.about.turns, v1_read(line, &object));
        match self.harness {
            Harness::Claude => self.claude(&object, each),
            Harness::Codex => return self.codex(&object, has_v1, each),
            Harness::Copilot => self.copilot(&object, each),
            Harness::Pi => self.pi(&object, each),
            Harness::Antigravity => {}
        }
        self.about.v1_turns += if has_v1 { self.about.turns - before } else { 0 };
    }

    fn claude(&mut self, line: &Object, each: Each<'_>) {
        // (all lines of a helper are a helper's)
        if !self.is_helper && !self.origin.see(line) {
            return;
        }
        self.begun_in(filled(line, "cwd"));
        self.goes_on(text(line, "timestamp"));
        self.with_model(text(line, "model"));
        match claude::line(line) {
            claude::Line::OwnTitle(title) => self.titles.given = as_title(title),
            claude::Line::Title(title) => self.titles.made = as_title(title),
            claude::Line::Summary(title) => self.titles.summary = as_title(title),
            claude::Line::Message(message) => {
                self.with_model(message.model);
                self.took(message.id, message.usage);
                let said = message.text();
                let is_error = message.is_api_error || message.error.is_some();
                if !message.is_user && (says_interrupted(&said) || is_error && calls::was_denied(&format!("{said} {}", message.error.unwrap_or_default()))) {
                    self.is_broken_off();
                }
                self.said(message.is_user, &said, each);
                message.calls().for_each(|call| self.calls(call, each));
                message.outcomes().for_each(|outcome| self.came(None, outcome, each));
            }
            claude::Line::Compacted | claude::Line::Other => {}
        }
    }

    fn codex(&mut self, line: &Object, has_v1: bool, each: Each<'_>) {
        self.goes_on(text(line, "timestamp"));
        match codex::line(line) {
            // (one that goes on from another has that one's first line, too, after its own)
            codex::Line::Start(start) if self.codex.is_none() => {
                self.codex = Some(!start.is_helper);
                self.is_called(start.id);
                self.begun_in(start.folder);
                self.with_model(start.model);
                self.goes_on(start.time.filter(|_| self.about.started.is_none()));
            }
            codex::Line::Model(model) => self.with_model(Some(model)),
            codex::Line::Message(message) => {
                self.with_model(message.model);
                if message.text.is_empty() || message.is_user && self.is_notice(&message.text) {
                    return;
                }
                if self.twins.is_new(&message) {
                    self.said(message.is_user, &message.text, each);
                }
                // (it can have read only the second of two)
                self.about.v1_turns += u32::from(has_v1 && self.v1_twins.is_new(&message));
            }
            codex::Line::Call(call) => self.calls(call, each),
            codex::Line::Outcome(outcome) => self.came(None, outcome, each),
            codex::Line::Tokens(Some(all)) => {
                let work = &mut self.about.work;
                for (sum, now) in [(&mut work.tokens_in, all.input), (&mut work.tokens_out, all.output), (&mut work.tokens_from_cache, all.cache_read)] {
                    *sum = (*sum).max(now);
                }
            }
            codex::Line::Aborted => self.is_broken_off(),
            // (one without anything in it)
            codex::Line::Other if text(line, "type") == Some("session_meta") => drop(self.codex.get_or_insert(false)),
            codex::Line::Start(_) | codex::Line::Tokens(None) | codex::Line::Other => {}
        }
    }

    fn copilot(&mut self, line: &Object, each: Each<'_>) {
        self.goes_on(text(line, "timestamp"));
        match copilot::line(line) {
            copilot::Line::Start(start) => {
                self.is_called(start.id.filter(|_| !start.is_resumed));
                self.begun_in(start.folder);
                self.with_model(start.model);
                self.goes_on(start.time.filter(|_| self.about.started.is_none()));
            }
            copilot::Line::Model(model) => self.with_model(Some(model)),
            copilot::Line::User(text) => self.said(true, text, each),
            copilot::Line::Answer { text, model } => {
                self.with_model(model);
                self.said(false, text, each);
            }
            copilot::Line::Call(call) => self.calls(call, each),
            copilot::Line::Outcome(outcome) => self.came(None, outcome, each),
            copilot::Line::Aborted => self.is_broken_off(),
            copilot::Line::Other => {}
        }
    }

    fn pi(&mut self, line: &Object, each: Each<'_>) {
        self.goes_on(text(line, "timestamp"));
        match pi::line(line) {
            pi::Line::Start(header) => {
                self.is_called(header.id);
                self.begun_in(header.folder);
                self.with_model(header.full_model().as_deref());
                self.with_role(|| pi::role_of(line));
            }
            // (an empty one takes the name away again)
            pi::Line::Name(name) => self.titles.given = as_title(name),
            pi::Line::Model { provider, model: Some(model) } => {
                self.with_model(Some(&full_model(provider, model)));
            }
            pi::Line::Custom { kind, data: Some(data) } => {
                self.with_role(|| pi::role_of(data));
                if kind == "pi-goal" && self.titles.made.is_none() {
                    self.titles.made = object(data, "goal").and_then(|goal| text(goal, "objective")).and_then(as_title);
                }
            }
            pi::Line::Instructions { role } => self.with_role(|| role),
            pi::Line::Message(message) => {
                self.with_model(message.model.map(|model| full_model(message.provider, model)).as_deref());
                self.took(None, message.usage);
                if message.stop_reason == Some("aborted") {
                    self.is_broken_off();
                }
                self.is_from(message.time, line);
                let said = message.text();
                self.with_role(|| pi::active_agent(&said).filter(|_| message.is_user));
                self.said(message.is_user, &said, each);
                message.calls().for_each(|call| self.calls(call, each));
            }
            pi::Line::Outcome { tool, outcome, time, .. } => {
                self.is_from(time, line);
                self.came(Some(tool).filter(|tool| !tool.is_empty()), outcome, each);
            }
            pi::Line::Compacted { usage, .. } | pi::Line::BranchSummary { usage } => self.took(None, usage),
            pi::Line::Model { .. } | pi::Line::Custom { .. } | pi::Line::Other => {}
        }
    }

    // ---- what they have in common

    fn part(&self, what: What<'_>, each: Each<'_>) {
        each(Part { turn: self.about.turns, at: self.now, what });
    }
    fn said(&mut self, by_user: bool, text: &str, each: Each<'_>) {
        let text = text.trim();
        if text.is_empty() || by_user && self.is_notice(text) {
            return;
        }
        if by_user {
            self.is_interrupted = false;
            if self.titles.asked.is_none() {
                self.titles.asked = as_title(text);
            }
        }
        self.about.turns += 1;
        self.part(What::Said { by_user, text: text.into() }, each);
    }
    /// Whether a program wrote a text of the user's. It can say that the user broke off a turn.
    fn is_notice(&mut self, text: &str) -> bool {
        if says_interrupted(text) {
            self.is_broken_off();
        }
        is_notice(text)
    }
    fn is_broken_off(&mut self) {
        if !std::mem::replace(&mut self.is_interrupted, true) {
            add(&mut self.about.work.interrupted, 1);
        }
    }
    fn calls(&mut self, call: Call<'_>, each: Each<'_>) {
        add(&mut self.about.work.calls, 1);
        if calls::only_searches(&call) {
            if self.searches.len() >= calls::WAITING {
                self.searches.clear();
            }
            self.searches.insert(hash(call.id));
        }
        self.part(What::Call(call), each);
    }
    fn came(&mut self, tool: Option<&str>, outcome: Outcome<'_>, each: Each<'_>) {
        let failed = calls::failed(&outcome);
        let counts = failed && !(self.searches.remove(&hash(outcome.id)) && calls::found_nothing(&outcome.text));
        self.failed = if counts { self.failed + 1 } else { 0 };
        let work = &mut self.about.work;
        add(&mut work.failed_calls, u64::from(counts));
        work.failed_in_a_row = work.failed_in_a_row.max(Some(self.failed));
        if failed && calls::was_denied(&outcome.text) {
            self.is_broken_off();
        }
        self.part(What::Outcome { tool, outcome, failed }, each);
    }
    /// What an answer took. `id`: the same one can be told again, with more.
    fn took(&mut self, id: Option<&str>, usage: Option<Usage>) {
        let Some(usage) = usage else { return };
        // (a cost of 0 is none that was said)
        let now = [usage.input, usage.output, usage.cache_read, Some((usage.cost * 1e6).round() as u64).filter(|cost| *cost > 0)];
        let id = id.filter(|id| !id.is_empty()).map(hash);
        let before = self.last.filter(|(last, _)| Some(*last) == id).map_or([None; 4], |it| it.1);
        let all: [Option<u64>; 4] = std::array::from_fn(|n| now[n].max(before[n]));
        let Work { tokens_in, tokens_out, tokens_from_cache, cost, .. } = &mut self.about.work;
        for (n, sum) in [tokens_in, tokens_out, tokens_from_cache, cost].into_iter().enumerate() {
            if let Some(all) = all[n] {
                add(sum, all - before[n].unwrap_or(0));
            }
        }
        self.last = id.map(|id| (id, all));
    }
    fn is_called(&mut self, id: Option<&str>) {
        if let Some(id) = id.map(str::trim).filter(|id| !id.is_empty() && !self.is_nameless && self.about.conversation.is_none()) {
            self.about.conversation = key(id);
            self.is_nameless = self.about.conversation.is_none();
        }
    }
    fn begun_in(&mut self, folder: Option<&str>) {
        let Some(folder) = folder.filter(|folder| !self.has_folder && folder.starts_with('/')) else { return };
        self.has_folder = true;
        self.about.folder = key(folder);
    }
    fn with_model(&mut self, model: Option<&str>) {
        // (what Claude Code writes itself is by the model `<synthetic>`)
        let model = model.map(str::trim).filter(|model| !model.is_empty() && !model.starts_with('<'));
        if let Some(model) = model.filter(|model| self.about.model.as_deref() != Some(model)) {
            self.about.model = Some(model.into());
        }
    }
    /// (An agent of the user's own can be asked about a role, too.)
    fn with_role(&mut self, role: impl FnOnce() -> Option<String>) {
        if self.is_helper
            && !self.has_role
            && let Some(role) = role()
        {
            (self.about.role, self.has_role) = (Some(role.into()), true);
        }
    }
    fn goes_on(&mut self, time: Option<&str>) {
        self.is_at(time.and_then(|time| time.trim().parse::<jiff::Timestamp>().ok()).map(jiff::Timestamp::as_second), true);
    }
    /// A message has a time of its own, in milliseconds. It happened then if its line says none.
    fn is_from(&mut self, time: Option<u64>, line: &Object) {
        self.is_at(time.map(|time| (time / 1000) as i64), text(line, "timestamp").is_none());
    }
    fn is_at(&mut self, time: Option<i64>, is_now: bool) {
        let Some(at) = time.filter(|at| *at > 0) else { return };
        self.now = if is_now { at } else { self.now };
        self.about.started = Some(self.about.started.map_or(at, |started| started.min(at)));
        self.about.ended = self.about.ended.max(Some(at));
    }
}
fn add(sum: &mut Option<u64>, more: u64) {
    *sum = Some(sum.unwrap_or(0).saturating_add(more));
}

/// Whether v1 read a line. It passed over a long one, one with much in one another, and one that doesn't begin at once.
fn v1_read(line: &[u8], object: &Object) -> bool {
    const LONGEST: usize = 64 * 1024;
    const DEEPEST: usize = 64;
    fn fits(value: &Value, left: usize) -> bool {
        match value {
            Value::Object(all) => left > 0 && all.values().all(|it| fits(it, left - 1)),
            Value::Array(all) => left > 0 && all.iter().all(|it| fits(it, left - 1)),
            _ => true,
        }
    }
    line.starts_with(b"{") && line.len() <= LONGEST && object.values().all(|it| fits(it, DEEPEST - 1))
}

/// The first line of a text. v1 cut it as long.
fn as_title(text: &str) -> Option<Clean> {
    const LONGEST: usize = 80;
    // (all of the text is looked at: a secret can begin on its first line and end on another)
    let clean = Clean::of(text.trim());
    let line: String = clean.lines().next()?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    Some(Clean::of(line.trim_start()).cut(LONGEST)).filter(|title| !title.is_empty())
}

/// How a text begins that says that the user broke off a turn.
const INTERRUPTED: [&str; 2] = ["[Request interrupted", "<turn_aborted>"];
fn says_interrupted(text: &str) -> bool {
    INTERRUPTED.iter().any(|begin| text.starts_with(begin))
}

/// Whether a text of the user's is one that a program wrote: a command's output, a reminder, the end of a helper, a stop.
pub fn is_notice(text: &str) -> bool {
    const BEGIN: [&str; 24] = [
        "<command-name>",
        "<command-message>",
        "<command-args>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "<local-command-caveat>",
        "<bash-input>",
        "<bash-stdout>",
        "<bash-stderr>",
        "<system-reminder>",
        "<user-memory-input>",
        "Caveat:",
        "<pi_subagents_notice",
        "Background shell ",
        "**From subagent-control**",
        "<SYSTEM_MESSAGE>",
        "<CONTEXT_SUMMARY>",
        "<task-notification>",
        "The conversation history before this point was compacted",
        "<environment_context>",
        "<INSTRUCTIONS>",
        "# AGENTS.md instructions for ",
        "<permissions instructions>",
        "<collaboration_mode>",
    ];
    let text = text.trim_start();
    says_interrupted(text) || BEGIN.iter().any(|begin| text.starts_with(begin))
}

//! A chat, line by line, whoever wrote it: what was said, what was called and what came of it, and what the chat is.
//!
//! Everybody who counts turns counts them here, so turn 5 is the same one everywhere. **A turn is something that was said:** a
//! call belongs to the one before it, and what a program put into the user's mouth is none.

use super::{Call, Clean, Harness, Helper, Object, Outcome, Usage, calls, claude, codex, copilot, ends, filled, full_model, hash, key, object, parse, pi, text};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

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
    pub work: Work,
}
/// What was done in a chat, and what that took. What its harness doesn't write down is `None`, and never 0.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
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
    /// So many times the same call came one after the other, at most.
    pub same_in_a_row: Option<u64>,
    /// Calls that failed first, and then the very same one didn't.
    pub worked_later: Option<u64>,
    /// So many times the user said just what they had said before.
    pub asked_again: Option<u64>,
    /// The chat so far was replaced by a summary.
    pub compacted: Option<u64>,
    /// So many times an answer waited for the user between half a minute and two hours, and how long that was in all, in seconds. Not of a
    /// helper, which waits for no user.
    pub waits: Option<u64>,
    pub waited: Option<u64>,
    /// What its last answer says it came to, or `error` if it ended with one.
    pub outcome: Option<Clean>,
    /// What that error says, in a line.
    pub end_error: Option<Clean>,
}

impl Work {
    /// Group equivalent session endings without the provider's reset time, file names or varying numbers.
    pub(crate) fn end_error_sig(&self) -> Option<String> {
        let error = self.end_error.as_ref()?.to_lowercase();
        if error.contains("[redacted") {
            return Some("<secret_redacted>".into());
        }
        let has = |words: &[&str]| words.iter().any(|word| error.contains(word));
        let family = if has(&["rate_limit", "rate limit", "quota exceeded", "usage limit", "hit your limit", "too many requests", "http 429", "status 429"]) {
            "rate_limit"
        } else if error.contains("read-only session") && error.contains("mutating commands") {
            "read_only_blocked"
        } else if error.contains("blocked:") && error.contains("sleep") {
            "blocked_sleep"
        } else if has(&["modulenotfounderror:", "importerror:"]) {
            "python_import_error"
        } else if error.contains("sed:") && error.contains("invalid command code") {
            "sed_invalid_command"
        } else if has(&["text not found", "could not find the exact text", "old_string not found", "could not find edits["]) {
            return Some("edit:text_not_found".into());
        } else if has(&["clang: error:", "undefined symbols for architecture", "ld: symbol(s) not found"]) {
            "compiler_linker_error"
        } else if has(&["enoent", "no such file or directory", "file does not exist"]) {
            "enoent"
        } else if has(&["command timed out", "timed out after"]) {
            "timeout"
        } else if error.contains("working directory") && error.contains("no longer exists") {
            "cwd_missing"
        } else {
            let words = error
                .split_whitespace()
                .map(|word| {
                    if word.contains('/') {
                        "<path>"
                    } else if word.starts_with(|c: char| c.is_ascii_digit()) {
                        "<n>"
                    } else {
                        word
                    }
                })
                .collect::<Vec<_>>();
            return Some(format!("session:{}", words.join(" ").trim_end_matches('.')));
        };
        Some(format!("session:{family}"))
    }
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
    #[serde(default)]
    history: bool,
    origin: claude::Origin,
    /// Of Codex: whether a person has it. `None`: it hasn't begun as one of Codex's does.
    codex: Option<bool>,
    /// Its id has a secret in it, so nobody can ask for it.
    is_nameless: bool,
    /// Whether it has said where it was begun, also if that isn't told.
    has_folder: bool,
    twins: codex::Turns,
    /// Calls that failed since the last one that didn't.
    failed: u64,
    /// Those of a search that wait for what comes of them, by a hash of their id.
    searches: BTreeSet<u64>,
    /// Of calls that wait for what comes of them, what each is, by a hash of its id. And what of that has failed so far.
    calling: BTreeMap<u64, u64>,
    not_yet: BTreeSet<u64>,
    /// What the last call was, and how often it came by now.
    same: (u64, u64),
    /// What the user said last, by a hash.
    asked: u64,
    /// When the last answer was over that called nothing more, as long as nobody has said anything to it.
    answered: Option<i64>,
    /// What the last answer that says something came to.
    came_to: Option<Clean>,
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
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    cleared: bool,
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
            _ => {
                let none = Some(0);
                // (of the others nobody knows how they write it down)
                let compacted = none.filter(|_| matches!(harness, Harness::Claude | Harness::Pi));
                let waits = none.filter(|_| helper.is_none());
                Work {
                    calls: none,
                    failed_calls: none,
                    failed_in_a_row: none,
                    interrupted: none,
                    same_in_a_row: none,
                    worked_later: none,
                    asked_again: none,
                    compacted,
                    waits,
                    waited: waits,
                    ..Work::default()
                }
            }
        };
        Self {
            harness,
            is_helper: helper.is_some(),
            has_role: false,
            about: About { work, role: helper.and_then(|helper| helper.role.clone()), ..About::default() },
            titles: Titles::default(),
            history: false,
            origin: claude::Origin::default(),
            codex: None,
            is_nameless: false,
            has_folder: false,
            twins: codex::Turns::default(),
            failed: 0,
            searches: BTreeSet::new(),
            calling: BTreeMap::new(),
            not_yet: BTreeSet::new(),
            same: (0, 0),
            asked: 0,
            answered: None,
            came_to: None,
            is_interrupted: false,
            last: None,
            now: written,
        }
    }
    /// The history shows up to 200 whole bytes, including the text blocks after the first one. The index keeps only its short first line.
    pub fn for_history(harness: Harness, written: i64) -> Self {
        Self { history: true, ..Self::new(harness, written, None) }
    }
    /// In descending order: the latest name, first words and a goal or generated title. An empty name clears the first one only.
    pub fn title_parts(&self) -> [Option<&Clean>; 3] {
        let Titles { given, asked, made, summary, .. } = &self.titles;
        [given.as_ref(), asked.as_ref(), made.as_ref().or(summary.as_ref())]
    }
    /// An explicit empty name also supersedes the title supplied at launch.
    pub fn has_session_info(&self) -> bool {
        self.titles.given.is_some() || self.titles.cleared
    }
    fn as_title(&self, text: &str) -> Option<Clean> {
        if !self.history {
            return as_title(text);
        }
        let text = crate::secrets::hidden_in_a_prompt(text.trim());
        let one: String = text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        Some(Clean::of(one.trim()).cut(200)).filter(|title| !title.is_empty())
    }
    pub fn about(&self) -> &About {
        &self.about
    }
    /// The name that the user gave it, else the first thing they asked, else one that a program made. `None`: it has none.
    pub fn title(&self) -> Option<&Clean> {
        self.title_parts().into_iter().flatten().next()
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
        match self.harness {
            Harness::Claude => self.claude(&object, each),
            Harness::Codex => self.codex(&object, each),
            Harness::Copilot => self.copilot(&object, each),
            Harness::Pi => self.pi(&object, each),
            Harness::Antigravity => {}
        }
    }

    fn claude(&mut self, line: &Object, each: Each<'_>) {
        // (all lines of a helper are a helper's)
        if !self.is_helper && !self.origin.see(line) {
            return;
        }
        if self.history {
            self.is_called(filled(line, "sessionId"));
        }
        self.begun_in(filled(line, "cwd"));
        self.goes_on(text(line, "timestamp"));
        self.with_model(text(line, "model"));
        match claude::line(line) {
            claude::Line::OwnTitle(title) => self.titles.given = self.as_title(title),
            claude::Line::Title(title) => self.titles.made = self.as_title(title),
            claude::Line::Summary(title) => self.titles.summary = self.as_title(title),
            claude::Line::Message(message) => {
                self.with_model(message.model);
                self.took(message.id, message.usage);
                let said = message.text();
                let is_error = message.is_api_error || message.error.is_some();
                let is_broken_off = !message.is_user && (says_interrupted(&said) || is_error && calls::was_denied(&format!("{said} {}", message.error.unwrap_or_default())));
                self.said(message.is_user, &said, each);
                if !message.is_user && message.is_turn {
                    let why = [&*said, message.error.unwrap_or_default()].into_iter().find(|it| !it.is_empty()).unwrap_or_default();
                    self.answers(&said, message.calls().next().is_some(), (is_error && !is_broken_off).then_some(why));
                }
                if is_broken_off {
                    self.is_broken_off();
                }
                message.calls().for_each(|call| self.calls(call, each));
                message.outcomes().for_each(|outcome| self.came(None, outcome, each));
            }
            claude::Line::Compacted => add(&mut self.about.work.compacted, 1),
            claude::Line::Other => {}
        }
    }

    fn codex(&mut self, line: &Object, each: Each<'_>) {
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
                    if !message.is_user {
                        self.answers(&message.text, false, None);
                    }
                }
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
                self.answers(text, false, None);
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
            pi::Line::Name(name) => {
                self.titles.given = self.as_title(name);
                self.titles.cleared = self.titles.given.is_none();
            }
            pi::Line::Model { provider, model: Some(model) } => {
                self.with_model(Some(&full_model(provider, model)));
            }
            pi::Line::Custom { kind, data: Some(data) } => {
                self.with_role(|| pi::role_of(data));
                if kind == "pi-goal" && self.titles.made.is_none() {
                    self.titles.made = object(data, "goal").and_then(|goal| text(goal, "objective")).and_then(|text| self.as_title(text));
                }
            }
            pi::Line::Instructions { role } => self.with_role(|| role),
            pi::Line::Message(message) => {
                self.with_model(message.model.map(|model| full_model(message.provider, model)).as_deref());
                self.took(None, message.usage);
                self.is_from(message.time, line);
                let said = message.text();
                self.with_role(|| pi::active_agent(&said).filter(|_| message.is_user));
                self.said(message.is_user, &said, each);
                let is_broken_off = message.stop_reason == Some("aborted");
                if !message.is_user {
                    let why = message.error.filter(|why| !why.trim().is_empty()).or((message.stop_reason == Some("error")).then_some(""));
                    self.answers(&said, message.calls().next().is_some(), why.filter(|_| !is_broken_off));
                }
                if is_broken_off {
                    self.is_broken_off();
                }
                message.calls().for_each(|call| self.calls(call, each));
            }
            pi::Line::Outcome { tool, outcome, time, .. } => {
                self.is_from(time, line);
                self.came(Some(tool).filter(|tool| !tool.is_empty()), outcome, each);
            }
            pi::Line::Compacted { usage, summary, tokens_before } => {
                self.took(None, usage);
                // (one that a program made of another's chat, to show it here, is none)
                let is_one = tokens_before <= COMPACTED_MOST && !summary.is_some_and(|it| it.trim().starts_with("This conversation is held by Google Antigravity"));
                add(&mut self.about.work.compacted, u64::from(is_one));
            }
            pi::Line::BranchSummary { usage } => self.took(None, usage),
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
            self.asks(text);
            if self.titles.asked.is_none() {
                self.titles.asked = self.as_title(text);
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
    /// A person said this.
    fn asks(&mut self, text: &str) {
        let asked = hash(&text.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" "));
        let work = &mut self.about.work;
        add(&mut work.asked_again, u64::from(asked == self.asked));
        self.asked = asked;
        if let Some(waited) = self.answered.take().map(|at| self.now - at).filter(|waited| WAITED.contains(waited) && !self.is_helper) {
            add(&mut work.waits, 1);
            add(&mut work.waited, waited as u64);
        }
    }
    /// An answer, or a part of one. `error`: it ended with one, which says this.
    fn answers(&mut self, text: &str, goes_on: bool, error: Option<&str>) {
        if !goes_on {
            self.answered = Some(self.now);
        }
        if !text.trim().is_empty() {
            self.came_to = ends::outcome(text).map(Clean::from);
        }
        self.ends(error);
    }
    fn ends(&mut self, error: Option<&str>) {
        let work = &mut self.about.work;
        work.outcome = if error.is_some() { Some("error".into()) } else { self.came_to.clone() };
        work.end_error = error.map(calls::what_went_wrong).filter(|it| !it.is_empty());
    }
    fn is_broken_off(&mut self) {
        // (that is no error of the chat's)
        self.ends(None);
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
        let is = what_it_is(call.name, call.arguments);
        self.same = if self.same.0 == is { (is, self.same.1 + 1) } else { (is, 1) };
        self.about.work.same_in_a_row = self.about.work.same_in_a_row.max(Some(self.same.1));
        if !call.id.is_empty() {
            if self.calling.len() >= calls::WAITING {
                self.calling.clear();
            }
            self.calling.insert(hash(call.id), is);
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
        if let Some(is) = self.calling.remove(&hash(outcome.id)).or_else(|| Some(what_it_is(tool?, None))) {
            if !counts {
                add(&mut work.worked_later, u64::from(self.not_yet.remove(&is)));
            } else if self.not_yet.len() < calls::WAITING {
                self.not_yet.insert(is);
            }
        }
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
/// How long an answer waits for the user, in seconds, if it does. (v1's bounds: whoever is away longer isn't waited for.)
const WAITED: std::ops::RangeInclusive<i64> = 30..=7200;
/// Tokens that a chat has before it is summed up. More is a number that a program made up.
const COMPACTED_MOST: u64 = 5_000_000;
/// What a call is, whichever its id: the same one is the same number.
fn what_it_is(name: &str, arguments: Option<&serde_json::Value>) -> u64 {
    hash(&format!("{}|{}", name.trim().to_lowercase(), arguments.map(ToString::to_string).unwrap_or_default()))
}
fn add(sum: &mut Option<u64>, more: u64) {
    *sum = Some(sum.unwrap_or(0).saturating_add(more));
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

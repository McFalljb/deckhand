//! A chat, line by line, whoever wrote it: what was said, what was called and what came of it, and what the chat is.
//!
//! Everybody who counts turns counts them here, so turn 5 is the same one everywhere. **A turn is something that was said,** as in
//! v1, whose notes cite them: a call belongs to the one before it, and what a program put into the user's mouth is none.

use super::{Call, Harness, Object, Outcome, claude, codex, copilot, filled, hidden, object, pi, text};
use serde::{Deserialize, Serialize};

/// What a chat is, as far as it was read. Times are seconds since 1970.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct About {
    /// The harness's own name for it, if the file says one.
    pub conversation: Option<String>,
    /// Where it was begun.
    pub folder: Option<String>,
    /// The last one that it says.
    pub model: Option<String>,
    /// A helper's.
    pub role: Option<String>,
    pub started: Option<i64>,
    pub ended: Option<i64>,
    pub turns: u32,
}

/// A thing in a chat.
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
    },
}

/// Reads one chat from its start. It can be stored after any line and go on with the next one, and holds no secret.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Reader {
    harness: Harness,
    about: About,
    titles: Titles,
    origin: claude::Origin,
    turns: codex::Turns,
    /// Of Codex: whether another chat started it. `None`: it hasn't begun as one of Codex's does.
    codex_helper: Option<bool>,
    /// The time of the last line that said one.
    now: i64,
}
#[derive(Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
struct Titles {
    given: Option<String>,
    asked: Option<String>,
    made: Option<String>,
    summary: Option<String>,
}

impl Reader {
    /// `written`: when the file was, for a chat that says no times.
    pub fn new(harness: Harness, written: i64) -> Self {
        Self { harness, about: About::default(), titles: Titles::default(), origin: claude::Origin::default(), turns: codex::Turns::default(), codex_helper: None, now: written }
    }
    pub fn about(&self) -> &About {
        &self.about
    }
    /// The name that the user gave it, else the first thing they asked, else one that a program made. `None`: it has none.
    pub fn title(&self) -> Option<&str> {
        let Titles { given, asked, made, summary } = &self.titles;
        [given, asked, made, summary].into_iter().flatten().next().map(String::as_str)
    }
    /// Whether a person has it with their agent. Not one of a helper that is no more than a tool of another chat, one that a program had
    /// over the SDK, or a file that is no chat. `None`: it looks like that so far, and a line that comes can change it.
    pub fn is_a_persons(&self) -> Option<bool> {
        match self.harness {
            Harness::Claude => self.origin.is_a_persons(),
            Harness::Codex => self.codex_helper.map(|is_helper| !is_helper),
            _ => Some(true),
        }
    }

    pub fn read<'a>(&mut self, line: &'a Object, each: &mut dyn FnMut(Part<'a>)) {
        match self.harness {
            Harness::Claude => self.claude(line, each),
            Harness::Codex => self.codex(line, each),
            Harness::Copilot => self.copilot(line, each),
            Harness::Pi => self.pi(line, each),
            Harness::Antigravity => {}
        }
    }

    fn claude<'a>(&mut self, line: &'a Object, each: &mut dyn FnMut(Part<'a>)) {
        if !self.origin.see(line) {
            return;
        }
        self.begun_in(filled(line, "cwd"));
        self.goes_on(text(line, "timestamp"));
        match claude::line(line) {
            claude::Line::OwnTitle(title) => self.titles.given = as_title(title),
            claude::Line::Title(title) => self.titles.made = as_title(title),
            claude::Line::Summary(title) => self.titles.summary = as_title(title),
            claude::Line::Message(message) => {
                self.with_model(message.model);
                self.said(message.is_user, message.text(), each);
                message.calls().for_each(|call| self.part(What::Call(call), each));
                message.outcomes().for_each(|outcome| self.part(What::Outcome { tool: None, outcome }, each));
            }
            claude::Line::Compacted | claude::Line::Other => {}
        }
    }

    fn codex<'a>(&mut self, line: &'a Object, each: &mut dyn FnMut(Part<'a>)) {
        self.goes_on(text(line, "timestamp"));
        match codex::line(line) {
            // (one that goes on from another has that one's first line, too, after its own)
            codex::Line::Start(start) if self.codex_helper.is_none() => {
                self.codex_helper = Some(start.is_helper);
                self.about.conversation = start.id.map(str::trim).filter(|id| !id.is_empty()).map(str::to_owned);
                self.begun_in(start.folder);
                self.with_model(start.model);
                self.goes_on(start.time.filter(|_| self.about.started.is_none()));
            }
            codex::Line::Model(model) => self.with_model(Some(model)),
            codex::Line::Message(message) => {
                self.with_model(message.model);
                if !(message.is_user && is_notice(&message.text)) && !message.text.is_empty() && self.turns.is_new(&message) {
                    self.said(message.is_user, message.text, each);
                }
            }
            codex::Line::Call(call) => self.part(What::Call(call), each),
            codex::Line::Outcome(outcome) => self.part(What::Outcome { tool: None, outcome }, each),
            codex::Line::Start(_) | codex::Line::Tokens(_) | codex::Line::Aborted | codex::Line::Other => {}
        }
    }

    fn copilot<'a>(&mut self, line: &'a Object, each: &mut dyn FnMut(Part<'a>)) {
        self.goes_on(text(line, "timestamp"));
        match copilot::line(line) {
            copilot::Line::Start(start) => {
                if !start.is_resumed && self.about.conversation.is_none() {
                    self.about.conversation = start.id.filter(|id| !id.is_empty()).map(str::to_owned);
                }
                self.begun_in(start.folder);
                self.with_model(start.model);
                self.goes_on(start.time.filter(|_| self.about.started.is_none()));
            }
            copilot::Line::Model(model) => self.with_model(Some(model)),
            copilot::Line::User(text) => self.said(true, text.into(), each),
            copilot::Line::Answer { text, model } => {
                self.with_model(model);
                self.said(false, text.into(), each);
            }
            copilot::Line::Call(call) => self.part(What::Call(call), each),
            copilot::Line::Outcome(outcome) => self.part(What::Outcome { tool: None, outcome }, each),
            copilot::Line::Skill { .. } | copilot::Line::Aborted | copilot::Line::Other => {}
        }
    }

    fn pi<'a>(&mut self, line: &'a Object, each: &mut dyn FnMut(Part<'a>)) {
        self.goes_on(text(line, "timestamp"));
        match pi::line(line) {
            pi::Line::Start(header) => {
                if self.about.conversation.is_none() {
                    self.about.conversation = header.id.filter(|id| !id.is_empty()).map(str::to_owned);
                }
                self.begun_in(header.folder);
                self.with_model(header.full_model().as_deref());
            }
            // (an empty one takes the name away again)
            pi::Line::Name(name) => self.titles.given = as_title(name),
            pi::Line::Model { provider, model: Some(model) } => {
                let full = provider.map_or_else(|| model.to_owned(), |provider| format!("{provider}/{model}"));
                self.with_model(Some(&full));
            }
            pi::Line::Custom { kind: "pi-goal", data: Some(data) } if self.titles.made.is_none() => {
                self.titles.made = object(data, "goal").and_then(|goal| text(goal, "objective")).and_then(as_title);
            }
            pi::Line::Instructions { role } => self.with_role(role),
            pi::Line::Message(message) => {
                self.with_model(message.model);
                if text(line, "timestamp").is_none() {
                    self.is_at(message.time.map(|ms| (ms / 1000) as i64));
                }
                let said = message.text();
                self.with_role(pi::active_agent(&said).filter(|_| message.is_user));
                self.said(message.is_user, said, each);
                message.calls().for_each(|call| self.part(What::Call(call), each));
            }
            pi::Line::Outcome { tool, outcome, .. } => self.part(What::Outcome { tool: Some(tool).filter(|tool| !tool.is_empty()), outcome }, each),
            pi::Line::Model { .. } | pi::Line::Compacted { .. } | pi::Line::BranchSummary { .. } | pi::Line::Custom { .. } | pi::Line::Other => {}
        }
    }

    // ---- what they have in common

    fn part<'a>(&self, what: What<'a>, each: &mut dyn FnMut(Part<'a>)) {
        each(Part { turn: self.about.turns, at: self.now, what });
    }
    fn said<'a>(&mut self, by_user: bool, text: String, each: &mut dyn FnMut(Part<'a>)) {
        let text = text.trim();
        if text.is_empty() || by_user && is_notice(text) {
            return;
        }
        if by_user && self.titles.asked.is_none() {
            self.titles.asked = as_title(text);
        }
        self.about.turns += 1;
        self.part(What::Said { by_user, text: text.into() }, each);
    }
    fn begun_in(&mut self, folder: Option<&str>) {
        if self.about.folder.is_none() {
            self.about.folder = folder.filter(|folder| folder.starts_with('/')).map(str::to_owned);
        }
    }
    fn with_model(&mut self, model: Option<&str>) {
        // (what Claude Code writes itself is by the model `<synthetic>`)
        if let Some(model) = model.map(str::trim).filter(|model| !model.is_empty() && !model.starts_with('<')) {
            self.about.model = Some(model.into());
        }
    }
    fn with_role(&mut self, role: Option<String>) {
        if self.about.role.is_none() {
            self.about.role = role;
        }
    }
    fn goes_on(&mut self, time: Option<&str>) {
        self.is_at(time.and_then(|time| time.trim().parse::<jiff::Timestamp>().ok()).map(jiff::Timestamp::as_second));
    }
    fn is_at(&mut self, time: Option<i64>) {
        let Some(at) = time.filter(|at| *at > 0) else { return };
        self.now = at;
        self.about.started = Some(self.about.started.map_or(at, |started| started.min(at)));
        self.about.ended = Some(self.about.ended.map_or(at, |ended| ended.max(at)));
    }
}

/// The first line of a text, without secrets. v1 cut it as long.
fn as_title(text: &str) -> Option<String> {
    const LONGEST: usize = 80;
    // (all of the text is looked at: a secret can begin on its first line and end on another)
    let clean = hidden(text.trim());
    let line: String = clean.lines().next()?.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    let title = line[..line.floor_char_boundary(LONGEST)].trim();
    (!title.is_empty()).then(|| title.to_owned())
}

/// Whether a text of the user's is one that a program wrote: a command's output, a reminder, the end of a helper, a stop.
pub fn is_notice(text: &str) -> bool {
    const BEGIN: [&str; 26] = [
        "[Request interrupted",
        "<turn_aborted>",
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
    BEGIN.iter().any(|begin| text.starts_with(begin))
}

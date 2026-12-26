//! What a harness gave its hook. **What isn't there, or is something else than it should be, is `None`:** nobody guesses.

use deckhand_protocol::{
    agent::{Fact, ModelFact, TaskBeganFact, TaskEndedFact, TaskKind, TurnBeganFact, TurnEnd, TurnEndedFact},
    limits::LINE_CHARS_MAX,
    text::{HostPath, Line, Text},
};
use serde_json::Value;

/// All of it, or a part.
#[derive(Clone, Copy)]
pub struct Input<'a>(Option<&'a Value>);

impl<'a> Input<'a> {
    pub fn of(value: &'a Value) -> Self {
        Self(Some(value))
    }
    pub fn at(self, name: &str) -> Self {
        Self(self.0.and_then(|value| value.get(name)))
    }
    /// One that says something.
    pub fn text(self, name: &str) -> Option<&'a str> {
        self.at(name).0?.as_str().map(str::trim).filter(|text| !text.is_empty())
    }
    pub fn has(self, name: &str) -> bool {
        self.at(name).0.is_some_and(|value| !value.is_null())
    }
    pub fn is(self, name: &str) -> bool {
        self.at(name).0 == Some(&Value::Bool(true))
    }
    pub fn number(self, name: &str) -> Option<i64> {
        self.at(name).0?.as_i64()
    }
    pub fn each(self, name: &str) -> Option<impl Iterator<Item = Self> + use<'a>> {
        Some(self.at(name).0?.as_array()?.iter().map(Self::of))
    }
    pub fn itself(self) -> Option<&'a str> {
        self.0?.as_str()
    }

    /// Somebody's words, or a name, as the core gets them.
    pub fn said(self, name: &str) -> Option<Line> {
        line(self.text(name)?)
    }
    /// Only what stands before the first end of a line.
    pub fn first_line(self, name: &str) -> Option<Line> {
        line(self.text(name)?.split(['\r', '\n']).next()?)
    }
    /// The harness's own name for one thing: whole, or not at all.
    pub fn id(self, name: &str) -> Option<Line> {
        Line::new(self.text(name)?).ok()
    }
    pub fn path(self, name: &str) -> Option<HostPath> {
        HostPath::new(self.text(name)?).ok()
    }

    /// A turn began with this prompt. Its first line says which one it is, and no more of it goes anywhere.
    pub fn turn(self) -> Fact {
        Fact::TurnBegan(TurnBeganFact { prompt: self.first_line("prompt") })
    }
    /// It ended. Of the last answer counts only whether it asks something.
    pub fn end(self) -> Fact {
        let asks = self.text("last_assistant_message").is_some_and(|message| message.ends_with('?'));
        over(Some(if asks { TurnEnd::Question } else { TurnEnd::Finished }))
    }
    pub fn model(self, name: &str) -> Option<Fact> {
        Some(Fact::Model(ModelFact { model: self.said(name)?, provider: None, thinking: None }))
    }
}

/// `how`: `None` if all that is known is that no turn runs.
pub fn over(how: Option<TurnEnd>) -> Fact {
    Fact::TurnEnded(TurnEndedFact { how, message: None, result: None })
}
pub fn task(task: Line, kind: TaskKind, title: Line) -> TaskBeganFact {
    TaskBeganFact { task, kind, title, command: None, agent_type: None, model: None, conversation: None, timeout_ms: None, schedule: None, recurring: None, elsewhere: None, pid: None }
}
pub fn ended(task: Line) -> TaskEndedFact {
    TaskEndedFact { task, exit: None, failed: None, stopped: None, message: None, result: None, output: None, warnings: None, file: None }
}

/// One line, and of a long one whole words. (The core hides what is secret, and half a key doesn't look like one.)
pub fn line(text: &str) -> Option<Line> {
    let (mut all, mut room) = (String::new(), LINE_CHARS_MAX + 1);
    for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()) {
        let Some(rest) = room.checked_sub(word.chars().count() + 1) else { break };
        room = rest;
        all += word;
        all.push(' ');
    }
    Line::of(all.trim_end()).ok().filter(|line| !line.as_str().is_empty())
}
pub fn plain(line: &Line) -> Text {
    Text::new(line.as_str()).expect("a line is a short text")
}
pub fn words(text: impl Into<String>) -> Line {
    Line::new(text).expect("a short line of ours")
}

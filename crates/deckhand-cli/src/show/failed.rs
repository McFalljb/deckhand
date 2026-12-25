//! What is said where there is no reply: it was refused, nobody answered, or the user is still asked. Always why, what is known
//! of the command, and what to do next.

use deckhand_client::{Fate, Question, Unanswered, Why};
use deckhand_protocol::{
    catalogue::names::{Names, Reader},
    command::CommandName,
    error::{ErrorCode, Refusal},
};

use super::{
    Form,
    data::Data,
    fields, quoted,
    text::{LINE, Text},
};

/// How whoever reads it names a command. `None` for one that they haven't got: then it is the user's to do.
pub type Says<'a> = &'a dyn Fn(CommandName) -> Option<String>;

/// The names that this reader has for those that they `may` use.
pub fn says<'a>(reader: Reader<'a>, may: &'a dyn Fn(CommandName) -> bool) -> impl Fn(CommandName) -> Option<String> + 'a {
    move |command| may(command).then(|| reader.says(Names::Named(deckhand_protocol::catalogue::given::Named::Command(command)), &[])).flatten()
}

pub struct Failed {
    /// A field for each thing there is to know. `message` is a sentence.
    about: Vec<(&'static str, Data)>,
    /// The message is of the app that was asked, and not Deckhand's.
    by_app: bool,
    next: String,
}

impl Failed {
    pub fn refused(refusal: &Refusal, says: Says<'_>) -> Self {
        let mut about = vec![("code", text(refusal.code().as_str())), ("message", text(refusal.message()))];
        let as_data = |json: serde_json::Result<String>| Data::read(&json.expect("it is JSON")).expect("it was written just now");
        // (which setting it is stands in the protocol as what lifts the refusal)
        if let Some(Data::Record(lift)) = refusal.lift().map(|lift| as_data(serde_json::to_string(lift))) {
            about.extend(lift.into_iter().filter_map(|(name, value)| Some((["setting", "also", "capability"].into_iter().find(|known| *known == name)?, value))));
        }
        about.extend(refusal.detail().map(|detail| ("detail", fields::sorted(as_data(serde_json::to_string(detail))))));
        Self { about, by_app: refusal.code() == ErrorCode::AppError, next: refusal.code().next_step().text(says) }
    }

    /// What was typed into a page can be a secret, and what is printed is kept in more places than what was typed. (Less than
    /// four letters are a part of any sentence.)
    pub fn without(mut self, typed: &str) -> Self {
        for (_, value) in &mut self.about {
            if let Data::Text(text) = value
                && typed.len() >= 4
            {
                *text = text.replace(typed, "[the typed text]");
            }
        }
        self
    }

    /// `reads`: it changes nothing, so whether it was done doesn't matter.
    pub fn unanswered(end: &Unanswered, reads: bool, says: Says<'_>) -> Self {
        if let (Why::Refused(refusal), Fate::NotRun) = (&end.why, end.fate) {
            return Self::refused(refusal, says);
        }
        let step = |code: ErrorCode| code.next_step().text(says);
        let next = match (end.fate, &end.why) {
            (_, Why::Nonsense(_) | Why::Stranger(_)) => step(ErrorCode::BadMessage),
            (Fate::NotRun, Why::NoToken) => step(ErrorCode::UnknownToken),
            (Fate::NotRun, Why::NotThere(_)) => "Ask the user whether Deckhand is running on this machine.".into(),
            (Fate::NotRun, _) => "It can be sent again.".into(),
            (_, _) if reads => "It changes nothing, so it can be sent again.".into(),
            (Fate::Done, _) => "Don't send it again. Look at what is there now.".into(),
            (Fate::Stopped | Fate::Unknown, _) => step(ErrorCode::Interrupted),
        };
        let fate = match end.fate {
            Fate::NotRun => "not_run",
            Fate::Stopped => "stopped",
            Fate::Done => "done",
            Fate::Unknown => "unknown",
        };
        Self { about: vec![("fate", text(fate)), ("message", text(&format!("{end}.")))], by_app: false, next }
    }

    /// The command waits for the user, and longer than whoever sent it.
    pub fn still_asked<R>(question: &Question<R>, outcome: &str, cancel: &str) -> Self {
        let next = format!("It is done once they agree. See what came of it: {outcome}. Take it back: {cancel}.");
        let message = format!("The user was asked, and hasn't answered yet: {}", quoted(question.summary.as_str()));
        Self { about: vec![("fate", text("asked")), ("ask", text(&question.ask.to_string())), ("request", text(&question.request.to_string())), ("message", text(&message))], by_app: false, next }
    }

    pub fn show(&self, form: Form, now: i64) -> String {
        match form {
            Form::Text => self.as_text(now),
            Form::Json => self.as_json(),
        }
    }
    fn as_text(&self, now: i64) -> String {
        let mut out = String::from("deckhand: ");
        let of = |field: &str| self.about.iter().find_map(|(name, value)| if let Data::Text(text) = value { (*name == field).then_some(text.as_str()) } else { None }).unwrap_or_default();
        let message = if self.by_app { format!("The app says: {}", quoted(of("message"))) } else { one_line(of("message")) };
        out += &message;
        if !of("code").is_empty() {
            out += &format!(" ({})", of("code"));
        }
        out.push('\n');
        let mut rest = Text::new(now);
        let shown = |name: &str| !["code", "message", "fate", "ask", "request"].contains(&name);
        rest.reply(&Data::Record(self.about.iter().filter(|(name, _)| shown(name)).map(|(name, value)| ((*name).into(), value.clone())).collect()));
        out + &rest.out + &self.next + "\n"
    }
    fn as_json(&self) -> String {
        let error = Data::Record(self.about.iter().map(|(name, value)| ((*name).into(), value.clone())).collect());
        let by_others: Vec<_> = fields::marked(&error).into_iter().filter(|name| *name != "message" || self.by_app).map(text).collect();
        let mark = (!by_others.is_empty()).then(|| ("_by_others".to_string(), Data::List(by_others)));
        Data::Record(mark.into_iter().chain([("error".into(), error), ("next_step".into(), text(&self.next))]).collect()).json() + "\n"
    }
}

/// What the user is asked, while whoever sent the command waits.
pub fn asked<R>(question: &Question<R>) -> String {
    let mut out = format!("Deckhand asks the user first: {}\n", quoted(question.summary.as_str()));
    for line in question.detail.iter().flat_map(|detail| detail.as_str().lines()) {
        out += &format!("{LINE}{}\n", one_line(line));
    }
    out
}

fn text(text: &str) -> Data {
    Data::Text(text.into())
}
/// A sentence of Deckhand's can have a name in it that somebody else gave. It stays within its line.
fn one_line(text: &str) -> String {
    let quoted = quoted(text);
    let inside = &quoted[1..quoted.len() - 1];
    inside.replace("\\\"", "\"").replace("\\\\", "\\")
}

//! What is said where there is no reply: it was refused, nobody answered, or the user is still asked. Always a word for what it
//! was, why, and what to do next.
//!
//! **The word and the next step are Deckhand's.** The message and the detail can have a file's name or a page's words in them,
//! whichever refusal it is, so they always stand marked.

use deckhand_client::{Fate, Question, Unanswered, Why};
use deckhand_protocol::{
    catalogue::{
        given::Named,
        names::{Names, Reader},
        replies::{self, By},
    },
    command::CommandName,
    error::{ErrorCode, Refusal},
};

use super::{
    Form,
    data::{Data, Field, Hidden},
    field, marks, pages,
    text::{LINE, Text, quoted},
};

/// How whoever reads it names a command. `None` for one that they haven't got: then it is the user's to do.
pub type Says<'a> = &'a dyn Fn(CommandName) -> Option<String>;

/// The names that this reader has for those that they `may` use.
pub fn says<'a>(reader: Reader<'a>, may: &'a dyn Fn(CommandName) -> bool) -> impl Fn(CommandName) -> Option<String> + 'a {
    move |command| may(command).then(|| reader.says(Names::Named(Named::Command(command)), &[])).flatten()
}

pub struct Failed {
    /// `code` or `fate`, and then what there is to know, the longest last.
    about: Vec<Field>,
    next: String,
}

impl Failed {
    pub fn refused(refusal: &Refusal, says: Says<'_>, hidden: &Hidden) -> Self {
        let json = serde_json::to_string(refusal).expect("a refusal is JSON");
        let Data::Record(about) = Data::read(&json, replies::refusal(), hidden) else { unreachable!("it was written just now") };
        Self { about, next: refusal.code().next_step().text(says) }
    }

    /// `reads`: it changes nothing, so whether it was done doesn't matter.
    pub fn unanswered(end: &Unanswered, reads: bool, says: Says<'_>, hidden: &Hidden) -> Self {
        if let (Why::Refused(refusal), Fate::NotRun) = (&end.why, end.fate) {
            return Self::refused(refusal, says, hidden);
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
        // (what the system or the core said of it. All around it are Deckhand's own words)
        let mut end = end.clone();
        match &mut end.why {
            Why::NotThere(said) | Why::Nonsense(said) => *said = hidden.out_of(std::mem::take(said)),
            Why::Refused(refusal) => *refusal = Refusal::new(refusal.code(), hidden.out_of(refusal.message().into())),
            Why::NoToken | Why::Lost | Why::Late | Why::Stopped | Why::Stranger(_) | Why::AnotherCore => {}
        }
        Self { about: vec![word("fate", fate), field("message", Data::Text(By::Others, format!("{end}.")))], next }
    }

    /// The time was up, and the last that was heard is that the user is asked. They may have agreed since: only the end of a
    /// command is told, and not when it begins.
    pub fn still_asked<R>(question: &Question<R>, outcome: &str, cancel: &str, hidden: &Hidden) -> Self {
        let next = format!("See what came of it: {outcome}. If it still waits for them, this takes it back: {cancel}.");
        let said = Data::Text(By::Deckhand, "No answer came. The user was asked first, and may have agreed already.".into());
        let asked = Data::Text(By::Others, hidden.out_of(question.summary.to_string()));
        Self { about: vec![word("fate", "asked"), word("ask", &question.ask.to_string()), word("request", &question.request.to_string()), field("message", said), field("question", asked)], next }
    }

    /// In at most so many bytes: what is too long is cut, and that is said.
    pub fn show(&self, form: Form, now: i64, budget: usize) -> String {
        let data = Data::Record(self.about.clone());
        let shown = |to: Option<&[usize]>| {
            let Data::Record(about) = pages::between(&data, &[], to) else { unreachable!("a part of a record is one") };
            match form {
                Form::Text => self.as_text(&about, to.is_some(), now),
                Form::Json => self.as_json(about, to.is_some()),
            }
        };
        let to = pages::furthest(&data, &[], budget, |to| shown(to).len() <= budget);
        shown(to.as_deref())
    }
    fn as_text(&self, about: &[Field], cut: bool, now: i64) -> String {
        let (what, about) = about.split_first().expect("it has its code");
        let mut text = Text::new(now);
        text.fields(about, 0, false, false);
        let word = if let Data::Word(word, _) = &what.value { word } else { "" };
        format!("deckhand: {word}\n{}{}{}\n", text.out, if cut { "It was longer, and is cut here.\n" } else { "" }, self.next)
    }
    fn as_json(&self, about: Vec<Field>, cut: bool) -> String {
        let error = vec![field("error", Data::Record(about))];
        let mut said = marks(&Data::Record(error.clone()));
        said.extend(cut.then(|| field("_cut", Data::Truth(true))));
        said.extend(error);
        said.push(field("next_step", Data::Text(By::Deckhand, self.next.clone())));
        Data::Record(said).json() + "\n"
    }
}

/// What the user is asked, while whoever sent the command waits.
pub fn asked<R>(question: &Question<R>, hidden: &Hidden) -> String {
    let mut out = format!("Deckhand asks the user first: {}\n", quoted(&hidden.out_of(question.summary.to_string())));
    for line in question.detail.iter().map(|detail| hidden.out_of(detail.to_string())).collect::<String>().lines() {
        let shown = quoted(line);
        out += &format!("{LINE}{}\n", &shown[1..shown.len() - 1]);
    }
    out
}

fn word(name: &str, word: &str) -> Field {
    field(name, Data::Word(word.into(), None))
}

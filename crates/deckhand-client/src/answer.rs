//! What whoever asks gets: how a command ended, or why nobody can say.

use std::{collections::BTreeMap, fmt, marker::PhantomData};

use deckhand_protocol::{
    caller::Caller,
    command::CommandName,
    error::Refusal,
    id::{AskId, RequestId},
    json::Typed,
    text::Text,
};
use serde::de::DeserializeOwned;

/// What the core said to a command.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer<R> {
    Done(Done<R>),
    /// It wasn't done.
    Refused(Refusal),
    /// It isn't done yet: the user has to agree first. That can take a minute or a day.
    Asks(Question<R>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Done<R> {
    pub reply: R,
    /// What the reply only names, in its field `text`: a document's text (`doc.open`, `doc.compare`).
    pub text: LongText,
}
/// A text that is too long to be in a reply.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LongText {
    /// The reply has none. So it is with nearly every command.
    None,
    /// All of it, as it was sent.
    Here(String),
    /// The link was lost or the time was up before all of it was here, or it wasn't the one that was announced. The command is
    /// done all the same, and this text never comes again: ask anew if you still want it.
    Lost,
}
/// The reply's field in which it is named.
pub(crate) const TEXT: &str = "text";

impl Done<Typed> {
    /// The reply as JSON, with its long text where it belongs. `None`: that was lost.
    pub fn whole(self) -> Option<Typed> {
        let text = match self.text {
            LongText::None => return Some(self.reply),
            LongText::Here(text) => text,
            LongText::Lost => return None,
        };
        let mut fields: BTreeMap<String, Typed> = self.reply.read().expect("a reply that names a text has fields");
        fields.insert(TEXT.into(), Typed::of(&text));
        Some(Typed::of(&fields))
    }
}

/// What the user is asked before a command is done.
#[derive(Debug, Clone, PartialEq)]
pub struct Question<R> {
    pub ask: AskId,
    /// In whole sentences, for whoever sent the command.
    pub summary: Text,
    pub detail: Option<Text>,
    /// The command that it stands before: for `request.outcome`, and for `request.cancel`, which takes the question back.
    pub request: RequestId,
    pub command: CommandName,
    pub(crate) of: PhantomData<fn() -> R>,
}
impl<R> Question<R> {
    pub(crate) fn of<T>(self) -> Question<T> {
        let Self { ask, summary, detail, request, command, .. } = self;
        Question { ask, summary, detail, request, command, of: PhantomData }
    }
}

/// There is no answer, and none will come.
#[derive(Debug, Clone, PartialEq)]
pub struct Unanswered {
    pub fate: Fate,
    pub why: Why,
}
/// What is known of a command that has no answer. The later one stands here, the less is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Fate {
    /// It did nothing and never will, so it can be sent again. Nothing else can.
    NotRun,
    /// It was done, and what it answered is lost.
    Done,
    /// It took too long or was stopped, and was cancelled. Something of it may have been done.
    Stopped,
    /// It may have been done, all or in part. Look before you ask again.
    Unknown,
}
/// Why there is no answer, or no link.
#[derive(Debug, Clone, PartialEq)]
pub enum Why {
    /// Deckhand gave this program no token.
    NoToken,
    /// No core can be reached. The text says where it was looked for.
    NotThere(String),
    /// The core's own words, for ending the link or for not knowing an end.
    Refused(Refusal),
    /// The link ended without a word: the core was stopped, or is being updated.
    Lost,
    Late,
    /// Another thread of this program ended the wait ([`crate::Stopper`]).
    Stopped,
    /// Something came that isn't of the protocol: one of the two has a mistake in it.
    Nonsense(String),
    /// The core takes this program for somebody else than who it is.
    Stranger(Box<Caller>),
    /// Another core is there now than the one that this client spoke with: another machine's, or one whose store was lost. What
    /// it says of a request, it can't know. Whoever wants to speak with it makes a new `Client`.
    AnotherCore,
}

impl Why {
    /// The wait is over, and not the link.
    pub(crate) fn is_time(&self) -> bool {
        matches!(self, Self::Late | Self::Stopped)
    }
}
impl fmt::Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoToken => write!(f, "no Deckhand token found ({} is not set: Deckhand gives one to each tab and program that it starts)", crate::TOKEN),
            Self::NotThere(why) => write!(f, "cannot connect to Deckhand (is it still running?): {why}"),
            Self::Refused(refusal) => f.write_str(refusal.message()),
            Self::Lost => f.write_str("Deckhand closed the connection"),
            Self::Late => f.write_str("no answer from Deckhand in time"),
            Self::Stopped => f.write_str("this program waits no longer"),
            Self::Nonsense(why) => write!(f, "Deckhand sent something that this program cannot read ({why})"),
            Self::AnotherCore => f.write_str("another Deckhand is there now than before"),
            Self::Stranger(caller) => write!(f, "Deckhand takes this program for somebody else ({caller:?})"),
        }
    }
}
impl std::error::Error for Why {}
impl fmt::Display for Fate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NotRun => "nothing was done",
            Self::Stopped => "it was stopped, and part of it may have been done",
            Self::Done => "it was done, but its answer is lost",
            Self::Unknown => "nobody can tell whether it was done",
        })
    }
}
impl fmt::Display for Unanswered {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.why.to_string().trim_end_matches('.'), self.fate)
    }
}
impl std::error::Error for Unanswered {}

/// The same answer, with its reply as an `R`.
pub(crate) fn typed<R: DeserializeOwned>(answer: Answer<Typed>) -> Result<Answer<R>, Unanswered> {
    Ok(match answer {
        Answer::Done(Done { reply, text }) => {
            let reply = reply.read().map_err(|_| Unanswered { fate: Fate::Done, why: Why::Nonsense("a reply that isn't one to this command".into()) })?;
            Answer::Done(Done { reply, text })
        }
        Answer::Refused(refusal) => Answer::Refused(refusal),
        Answer::Asks(question) => Answer::Asks(question.of()),
    })
}

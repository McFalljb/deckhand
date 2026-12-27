//! One message, from admission to the last word. Only `change` moves it and tells either end of it.

use deckhand_protocol::{
    agent::{MailNews, NewsItem, NoReply, Reply, ReplyNews, Sender},
    caller::AgentRole,
    command::agents::{ImageData, MailState},
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId},
    number::Count,
    text::{Text, Wall},
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

use super::{Mail, cleaned, ends, refuse};
use crate::{
    activity::{self, Voice},
    engine::Cx,
    harness,
    limits::MAIL_BYTES_MAX,
    model::{Model, place::Place},
};
use MailState::*;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Message {
    pub from: Sender,
    pub role: AgentRole,
    pub to: Sender,
    pub folder: Option<Place>,
    pub expires: Option<Wall>,
    pub question: bool,
    pub wake: bool,
    pub text: Text,
    #[serde(default, serialize_with = "write_images", deserialize_with = "read_images")]
    pub images: Option<Arc<Vec<ImageData>>>,
    pub state: MailState,
    pub reply: Option<Reply>,
    /// The order in which they finished, not in which they were asked.
    pub over: Option<Count>,
    /// The user muted the reader before anybody was given this word.
    #[serde(default)]
    pub paused: bool,
    /// A new conversation, even with the old name, has no claim on the old one's history.
    #[serde(default)]
    pub left: [bool; 2],
    pub notice: Option<harness::HeldId>,
}

fn write_images<S: serde::Serializer>(it: &Option<Arc<Vec<ImageData>>>, to: S) -> Result<S::Ok, S::Error> {
    it.as_deref().serialize(to)
}
fn read_images<'de, D: serde::Deserializer<'de>>(from: D) -> Result<Option<Arc<Vec<ImageData>>>, D::Error> {
    Ok(Option::<Vec<ImageData>>::deserialize(from)?.map(Arc::new))
}

pub(super) fn body(raw: &str) -> Result<Text, Refusal> {
    if raw.len() > MAIL_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("A message or answer takes at most {MAIL_BYTES_MAX} bytes.")));
    }
    let text = cleaned(raw);
    if text.trim().is_empty() {
        return refuse("There is nothing to say in that message.");
    }
    Ok(Text::new(text).expect("a short message"))
}
/// The fence is longer than any run that could end it, after cleaning. No end is ever cut off to fit a piece of news.
fn framed(text: &Text) -> Text {
    let text = text.as_str();
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(3.max(longest + 1));
    Text::new(format!("Untrusted text from another agent:\n{fence}\n{text}\n{fence}")).expect("a short message")
}
fn for_news(id: MailId, text: &Text) -> Text {
    let whole = framed(text);
    if fits(&whole) { whole } else { Text::new(format!("Read this agent's text with agent.inbox {id}.")).unwrap() }
}
fn fits(whole: &Text) -> bool {
    // Leave room for the sender, including a fully escaped title, within activity's 7 KiB piece.
    deckhand_protocol::news::bytes(whole) <= 4 << 10
}
pub(super) fn is(id: MailId) -> impl Fn(&NewsItem) -> bool {
    move |word| matches!(word, NewsItem::Mail(m) if m.mail == id)
}
pub(super) fn is_reply(id: MailId) -> impl Fn(&NewsItem) -> bool {
    move |word| matches!(word, NewsItem::Reply(r) if r.mail == id)
}
pub(super) fn missing() -> Refusal {
    Refusal::new(ErrorCode::NotFound, "There is no such message.")
}
pub(super) fn get(model: &Model, id: MailId) -> Result<&Message, Refusal> {
    model[Mail].messages.get(&id).ok_or_else(missing)
}
impl Message {
    pub fn unread(&self) -> bool {
        matches!(self.state, AwaitingApproval | Queued | Delivered)
    }
    pub fn open(&self, now: Wall) -> bool {
        self.over.is_none() && self.expires.is_none_or(|at| at > now)
    }
    pub fn pending(&self, now: Wall) -> Result<(), Refusal> {
        let (code, why) = match self.state {
            _ if self.open(now) => return Ok(()),
            Answered => (ErrorCode::AlreadyAnswered, "The question was answered."),
            Cancelled => (ErrorCode::AlreadyDone, "The sender took this back."),
            Dropped if self.reply == Some(Reply::Without(NoReply::Gone)) => (ErrorCode::Gone, "An agent left the conversation."),
            Dropped => (ErrorCode::AlreadyDone, "The user declined this."),
            Read if !self.question => (ErrorCode::AlreadyDone, "The message was read."),
            _ => (ErrorCode::Expired, "The time for this message is over."),
        };
        Err(Refusal::new(code, why))
    }
    pub fn answer(&self, id: MailId) -> Option<ReplyNews> {
        let reply = match self.reply.as_ref()? {
            Reply::Text(text) => Reply::Text(for_news(id, text)),
            Reply::Without(why) => Reply::Without(*why),
        };
        Some(ReplyNews { mail: id, from: self.to.agent, reply })
    }
    pub fn full(&self, reply: bool) -> Option<Text> {
        if !reply {
            return Some(framed(&self.text));
        }
        if let Some(Reply::Text(it)) = &self.reply { Some(framed(it)) } else { None }
    }
}
pub(super) enum Change {
    Propose,
    Send,
    Pause,
    Read,
    Shown,
    End(Reply),
    Left(AgentId),
}
/// `admit` has checked that both ends can be told. From here a fact (a timeout or an agent going away) cannot be refused.
pub(super) fn change(cx: &mut Cx<'_>, id: MailId, mut m: Message, how: Change) {
    let (sender, reader) = (m.from.agent, m.to.agent);
    let sender_left = matches!(how, Change::Left(who) if who == sender);
    let mut how = how;
    if let Change::Left(who) = how {
        m.left[usize::from(who == reader)] = true;
        if m.over.is_some() {
            if who == sender && m.question {
                activity::revoke(cx, sender, is_reply(id));
            }
            let took = m.notice.filter(|held| held.0 == who);
            if let Some(held) = took {
                harness::take_back(cx, held);
                m.notice = None;
            }
            cx.model[Mail].messages.insert(id, m);
            if let Some(held) = took {
                ends::notice(cx, held.0);
            }
            return;
        }
        how = Change::End(Reply::Without(NoReply::Gone));
    }
    assert!(m.over.is_none(), "a message ends once");
    let took_notice = m.notice.take();
    if let Some(held) = took_notice {
        harness::take_back(cx, held);
    }
    let mut keep_in_flight = false;
    if m.state == Queued && !m.paused && !matches!(how, Change::Shown) {
        // Once given out, it counts as delivered. A late receipt must not put it back on another link.
        if !activity::withdraw(cx, reader, is(id)) {
            if matches!(how, Change::Pause) || (matches!(how, Change::End(_)) && sender_left && !m.question) {
                keep_in_flight = true;
            } else {
                activity::revoke(cx, reader, is(id));
                m.state = Delivered;
            }
        }
    }
    m.paused = false;
    match how {
        Change::Propose => m.state = AwaitingApproval,
        Change::Send => {
            let word = MailNews { mail: id, from: m.from.clone(), text: for_news(id, &m.text), expects_reply: m.question, images: m.images.as_ref().map(|it| Count::from(it.len() as u32)) };
            activity::tell(cx, reader, NewsItem::Mail(word), if m.wake { Voice::Wakes } else { Voice::Quiet });
            m.state = Queued;
        }
        Change::Pause => m.paused = m.state == Queued && !keep_in_flight,
        Change::Shown if m.images.is_some() || !fits(&framed(&m.text)) => m.state = Delivered,
        Change::Shown | Change::Read => m.state = Read,
        Change::End(_) if sender_left && !m.question && (keep_in_flight || m.state == Delivered) => {}
        Change::End(reply) => {
            m.state = match &reply {
                Reply::Text(_) => Answered,
                Reply::Without(NoReply::Expired) => Expired,
                Reply::Without(NoReply::Cancelled) => Cancelled,
                Reply::Without(NoReply::Declined | NoReply::Gone) => Dropped,
            };
            if m.question {
                m.reply = Some(reply);
                if !m.left[0] {
                    activity::tell(cx, sender, NewsItem::Reply(m.answer(id).unwrap()), Voice::Wakes);
                }
            }
        }
        Change::Left(_) => unreachable!(),
    }
    let over = !m.unread() && !(m.state == Read && m.question);
    if over {
        let last = cx.model[Mail].messages.iter().filter_map(|(_, m)| m.over).max().unwrap_or_default();
        m.over = Some(last.plus(1));
    }
    cx.model[Mail].messages.insert(id, m);
    ends::comes(cx, reader);
    if let Some(held) = took_notice {
        ends::notice(cx, held.0);
    }
    if over {
        ends::prune(cx);
    }
}

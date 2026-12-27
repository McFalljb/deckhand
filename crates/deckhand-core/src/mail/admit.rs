//! Sending and approving use the same admission. Only the first send resolves a name, tab, parent or folder.

use super::{
    Mail, ends,
    message::{self, Change, Message},
    refuse,
};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, tokens::Given},
    limits::{MAIL_LIFE, MAIL_QUESTIONS_MAX, MAIL_RATE, MAIL_UNREAD_MAX},
    model::{Model, place::Place},
    policy,
    views::See,
};
use deckhand_protocol::{
    agent::Sender,
    authority::{Target, Verdict, decide},
    caller::Caller,
    command::{
        CommandName,
        agents::{AgentMailApprove, AgentSend, AgentSendReply, MailState},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId},
    policy::Level,
    text::{Line, Wall},
};
use std::collections::BTreeSet;

impl Handle<Mail> for AgentSend {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let see = cx.see();
        Ok(activity::target(&see, activity::find(&see, self.to)?))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentSendReply> {
        send(self, cx, false)
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<AgentSendReply> {
        propose_send(self, cx)
    }
}
/// The gate's `Ask` path. The message itself is the one question put to the user.
pub fn propose_send(cmd: AgentSend, cx: &mut Cx<'_>) -> Outcome<AgentSendReply> {
    send(cmd, cx, true)
}
fn send(cmd: AgentSend, cx: &mut Cx<'_>, propose: bool) -> Outcome<AgentSendReply> {
    let Caller::Agent { agent, role } = *cx.caller else { return refuse("Only an agent can send a message to another agent.") };
    let reader = activity::find(&cx.see(), cmd.to)?;
    if reader == agent {
        return refuse("You cannot send yourself a message.");
    }
    let (from, base) = activity::address(cx.model, agent).ok_or_else(gone)?;
    let (to, _) = activity::address(cx.model, reader).ok_or_else(gone)?;
    if cmd.conversation.is_some() && cmd.conversation != to.conversation {
        return Err(gone());
    }
    let folder = cmd.folder.map(|arg| cx.place(&arg, base.as_ref())).transpose()?;
    let question = cmd.expects_reply == Some(true);
    let [min, usual, max] = MAIL_LIFE;
    let ms = cmd.expires_ms.map(|it| it.get()).or(question.then_some(usual));
    let expires = ms.map(|ms| Wall::at(cx.now().wall.ms() + i64::from(if question { ms.clamp(min, max) } else { ms })));
    let m = Message {
        from,
        to,
        role,
        folder,
        expires,
        question,
        wake: question || cmd.wake == Some(true),
        text: message::body(cmd.text.as_str())?,
        images: cmd.images.filter(|v| !v.is_empty()).map(Into::into),
        state: MailState::AwaitingApproval,
        reply: None,
        over: None,
        paused: false,
        left: [false; 2],
        notice: None,
    };
    let mail = cx.new_id();
    let ahead = admit(cx, mail, &m, true)?;
    message::change(cx, mail, m, if propose { Change::Propose } else { Change::Send });
    let state = message::get(cx.model, mail)?.state;
    let waits = activity::held_up(cx.model, reader, message::is(mail)).map(Line::cleaned);
    Ok(AgentSendReply { mail, state, expires, ahead: Some(ahead), waits }.into())
}
impl Handle<Mail> for AgentMailApprove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let m = message::get(cx.model, self.mail)?.clone();
        if m.state != MailState::AwaitingApproval {
            m.pending(cx.now().wall)?;
            return Err(Refusal::new(ErrorCode::NotNow, "It isn't waiting for approval."));
        }
        admit(cx, self.mail, &m, false)?;
        message::change(cx, self.mail, m, Change::Send);
        Ok(Done {}.into())
    }
}
fn gone() -> Refusal {
    Refusal::new(ErrorCode::Gone, "That agent or conversation is no longer there.")
}
pub(super) fn still(model: &Model, end: &Sender) -> Result<Option<Place>, Refusal> {
    let (now, folder) = activity::address(model, end.agent).ok_or_else(gone)?;
    if end.harness != now.harness || end.tab != now.tab || end.conversation != now.conversation {
        return Err(gone());
    }
    Ok(folder)
}
fn admit(cx: &mut Cx<'_>, id: MailId, m: &Message, charge_rate: bool) -> Result<u32, Refusal> {
    let (from, to, now) = (m.from.agent, m.to.agent, cx.now().wall);
    m.pending(now)?;
    ends::expire(cx);
    still(cx.model, &m.from)?;
    let folder = still(cx.model, &m.to)?;
    if m.folder.is_some() && m.folder != folder {
        return Err(Refusal::new(ErrorCode::Stale, "That agent is no longer in the expected folder."));
    }
    let who = Caller::Agent { agent: from, role: m.role };
    let see = See { model: cx.model, who: &who, client: None };
    let about = activity::target(&see, to);
    if let Verdict::Refuse(why) = decide(who.asker(&Given(cx.model)), CommandName::AgentSend, &about) {
        return Err(why);
    }
    for agent in [from, to] {
        activity::can_tell(cx.model, agent)?;
    }
    let all = &cx.model[Mail].messages;
    if all.has_unread() || cx.model[Mail].rates.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "This Deckhand cannot read all the messages that wait."));
    }
    let others = || all.iter().filter(|(other, it)| **other != id && it.over.is_none());
    let unread: Vec<_> = others().filter(|(_, it)| it.to.agent == to && it.unread()).map(|(id, _)| *id).collect();
    if unread.len() >= MAIL_UNREAD_MAX {
        let oldest = unread.iter().take(3).map(ToString::to_string).collect::<Vec<_>>().join(", ");
        return Err(Refusal::new(ErrorCode::QueueFull, format!("That agent has {} unread messages. Oldest: {oldest}.", unread.len())));
    }
    if m.question {
        let edges: Vec<_> = others().filter(|(_, it)| it.question).map(|(_, it)| (it.from.agent, it.to.agent)).collect();
        if edges.len() >= MAIL_QUESTIONS_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, format!("{MAIL_QUESTIONS_MAX} questions still wait for an answer.")));
        }
        // A diamond is fine. Only a path back to the sender would close a circle.
        let mut seen = BTreeSet::new();
        let mut next = vec![to];
        while let Some(at) = next.pop() {
            if at == from {
                return Err(Refusal::new(ErrorCode::WaitCycle, "Asking this would leave agents waiting for one another."));
            }
            if seen.insert(at) {
                next.extend(edges.iter().filter_map(|(a, b)| (*a == at).then_some(*b)));
            }
        }
    }
    if charge_rate {
        rate(cx, from, now)?;
    }
    Ok(unread.len() as u32)
}
/// Thousandths of a message, so even frequent sends keep the fraction of a second since the last one.
fn rate(cx: &mut Cx<'_>, agent: AgentId, now: Wall) -> Result<(), Refusal> {
    let level = policy::rights_of(cx.model, &agent).ok_or_else(gone)?.level();
    let (burst, per_second) = MAIL_RATE[match level {
        Level::Strict => 0,
        Level::Balanced => 1,
        Level::Free => 2,
    }];
    let rates = &mut cx.model[Mail].rates;
    let (last, left) = rates.get(&agent).copied().unwrap_or((now, burst * 1000));
    let elapsed = (now.ms() - last.ms()).max(0).unsigned_abs();
    let have = (left + elapsed * per_second).min(burst * 1000);
    if have < 1000 {
        return Err(Refusal::new(ErrorCode::RateLimited, "Too many messages at once. Wait before sending another."));
    }
    rates.insert(agent, (now, have - 1000));
    Ok(())
}

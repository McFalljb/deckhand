//! What the reader sees and what the two agents and the user may do with it.

use super::{
    Mail, admit, ends, find,
    message::{self, Change, Message, change, get, missing},
    refuse,
};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome},
    harness,
    views::See,
};
use MailState::*;
use deckhand_protocol::{
    agent::{NoReply, Reply},
    caller::Caller,
    command::{
        agents::{AgentHeld, AgentInbox, AgentInboxReply, AgentMailCancel, AgentMailDrop, AgentMute, AgentReply, HeldAction, MailRow, MailState},
        desk::Done,
    },
    error::Refusal,
    id::{AgentId, MailId},
    number::Count,
};

fn reader(cx: &Cx<'_>) -> Result<AgentId, Refusal> {
    if let Caller::Agent { agent, .. } = cx.caller { Ok(*agent) } else { Err(missing()) }
}
fn row(id: MailId, m: &Message, whole: bool, answer: bool) -> MailRow {
    let bytes = if let (true, Some(Reply::Text(text))) = (answer, &m.reply) { text.as_str().len() } else { m.text.as_str().len() };
    MailRow {
        mail: id,
        from: if answer { m.to.clone() } else { m.from.clone() },
        bytes: Count::from(bytes as u32),
        state: m.state,
        expects_reply: m.question && m.over.is_none(),
        text: if whole { m.full(answer) } else { None },
        images: if whole && !answer { m.images.as_deref().cloned() } else { None },
        expires: m.expires,
    }
}
/// Headers only. Not even the reader sees a message awaiting approval. Only the user sees it here.
pub(super) fn waiting(see: &See<'_>, agent: AgentId) -> Option<Vec<MailRow>> {
    if !see.who.is_user() {
        return None;
    }
    let rows: Vec<_> = see.model[Mail].messages.iter().filter(|(_, m)| m.to.agent == agent && m.unread()).map(|(id, m)| see.all(row(*id, m, false, false))).collect();
    (!rows.is_empty()).then_some(rows)
}
impl Handle<Mail> for AgentInbox {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AgentInboxReply> {
        let agent = reader(cx)?;
        ends::expire(cx);
        let mail = if let Some(id) = self.mail {
            let mut m = get(cx.model, id)?.clone();
            let answer = m.from.agent == agent && !m.left[0] && m.state == Answered;
            if !answer {
                if m.to.agent != agent || m.left[1] || !matches!(m.state, Queued | Delivered | Read | Answered) {
                    return Err(missing());
                }
                if m.unread() {
                    change(cx, id, m.clone(), Change::Read);
                    m = get(cx.model, id)?.clone();
                }
            }
            vec![row(id, &m, true, answer)]
        } else {
            cx.model[Mail].messages.iter().filter(|(_, m)| m.to.agent == agent && m.state != AwaitingApproval && m.over.is_none()).map(|(id, m)| row(*id, m, false, false)).collect()
        };
        Ok(cx.see().all(AgentInboxReply { mail }).into())
    }
}
impl Handle<Mail> for AgentReply {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let m = get(cx.model, self.mail)?;
        if reader(cx)? != m.to.agent || m.left[1] || m.state == AwaitingApproval {
            return Err(missing());
        }
        m.pending(cx.now().wall)?;
        if !m.question {
            return refuse("This message expects no reply.");
        }
        admit::still(cx.model, &m.to)?;
        admit::still(cx.model, &m.from)?;
        activity::can_tell(cx.model, m.from.agent)?;
        let reply = Reply::Text(message::body(self.text.as_str())?);
        change(cx, self.mail, m.clone(), Change::End(reply));
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for AgentMailCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let m = get(cx.model, self.mail)?;
        if reader(cx)? != m.from.agent || m.left[0] {
            return Err(missing());
        }
        m.pending(cx.now().wall)?;
        change(cx, self.mail, m.clone(), Change::End(Reply::Without(NoReply::Cancelled)));
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for AgentMailDrop {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let m = get(cx.model, self.mail)?;
        m.pending(cx.now().wall)?;
        change(cx, self.mail, m.clone(), Change::End(Reply::Without(NoReply::Declined)));
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for AgentMute {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = find(cx, self.agent)?;
        ends::expire(cx);
        activity::mute(cx, agent, self.muted);
        let all = cx.model[Mail].messages.iter().filter(|(_, m)| m.to.agent == agent && m.state == Queued && m.paused != self.muted);
        let ids: Vec<_> = all.map(|(id, _)| *id).collect();
        for id in ids {
            let m = get(cx.model, id)?.clone();
            if !self.muted {
                activity::can_tell(cx.model, agent)?;
            }
            change(cx, id, m, if self.muted { Change::Pause } else { Change::Send });
        }
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for AgentHeld {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = find(cx, self.agent)?;
        match self.action {
            HeldAction::SendFirst => harness::send_first(cx, agent, self.revision)?,
            HeldAction::DropAll => harness::drop_all(cx, agent, self.revision)?,
        }
        Ok(Done {}.into())
    }
}

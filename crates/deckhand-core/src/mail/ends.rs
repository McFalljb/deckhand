//! Time, the two conversations and what is left to come. No separate timers or list of waiters.

use super::{
    Mail,
    message::{self, Change, change},
};
use crate::{
    activity::{self, Answer, News},
    engine::{Cx, Now},
    harness,
    limits::{MAIL_KEPT_MAX, MAIL_QUESTIONS_MAX, MAIL_UNREAD_MAX},
    model::Model,
};
use MailState::*;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{NoReply, Reply},
    command::agents::MailState,
    id::{AgentId, MailId},
    text::Text,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

/// The same outcome as in the queue, also if a hook already brought it.
pub struct Questions;
impl activity::Answered for Questions {
    fn answer(&self, model: &Model, agent: AgentId, id: &MailId) -> Answer {
        let Some(m) = model[Mail].messages.get(id).filter(|m| m.from.agent == agent && !m.left[0] && m.question) else { return Answer::NotYours };
        m.answer(*id).map_or(Answer::ToCome, Answer::Over)
    }
    fn is_owed(&self, model: &Model, agent: AgentId) -> bool {
        model[Mail].messages.iter().any(|(_, m)| m.from.agent == agent && m.question && m.over.is_none())
    }
}
pub(super) fn comes(cx: &mut Cx<'_>, reader: AgentId) {
    let waits = cx.model[Mail].messages.iter().any(|(_, m)| m.to.agent == reader && m.wake && matches!(m.state, AwaitingApproval | Queued) && !m.paused);
    activity::more_comes(cx, reader, "mail", waits);
}
pub(super) fn start(cx: &mut Cx<'_>) {
    expire(cx);
    let readers: BTreeSet<_> = cx.model[Mail].messages.iter().filter(|(_, m)| m.over.is_none()).map(|(_, m)| m.to.agent).collect();
    for reader in readers {
        comes(cx, reader);
    }
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let at = model[Mail].messages.iter().filter(|(_, m)| m.over.is_none()).filter_map(|(_, m)| m.expires).min()?;
    Some(now.mono.after(Duration::from_millis((at.ms() - now.wall.ms()).max(0).unsigned_abs())))
}
pub(super) fn expire(cx: &mut Cx<'_>) {
    let ids: Vec<_> = cx.model[Mail].messages.iter().filter(|(_, m)| m.over.is_none() && !m.open(cx.now().wall)).map(|(id, _)| *id).collect();
    for id in ids {
        let m = cx.model[Mail].messages.get(&id).unwrap().clone();
        change(cx, id, m, Change::End(Reply::Without(NoReply::Expired)));
    }
}
/// Only finished records can go, and a reply still on its way needs its full text here.
pub(super) fn prune(cx: &mut Cx<'_>) {
    let rows = &cx.model[Mail].messages;
    if rows.len() <= MAIL_KEPT_MAX {
        return;
    }
    let mut done: Vec<_> = rows
        .iter()
        .filter_map(|(id, m)| {
            let over = m.over?;
            let owes = m.question && !m.left[0] && (activity::has_unread_news(cx.model, m.from.agent) || activity::is_held(cx.model, m.from.agent, message::is_reply(*id)));
            (!owes).then_some((over, *id))
        })
        .collect();
    let more = done.len().saturating_sub(MAIL_KEPT_MAX);
    if more > 0 {
        done.sort_unstable();
        for (_, id) in done.into_iter().take(more) {
            cx.model[Mail].messages.remove(&id);
        }
    }
}
/// What was for one conversation is never given to the next, even if it has the same name.
pub(super) fn left(cx: &mut Cx<'_>, agent: AgentId) {
    let ids: Vec<_> = cx.model[Mail].messages.iter().filter(|(_, m)| m.from.agent == agent || m.to.agent == agent).map(|(id, _)| *id).collect();
    for id in ids {
        if let Some(m) = cx.model[Mail].messages.get(&id).cloned() {
            change(cx, id, m, Change::Left(agent));
        }
    }
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &News) {
    match news {
        News::Gone(agent) => {
            cx.model[Mail].rates.remove(agent);
            left(cx, *agent);
        }
        News::Changed { agent, to: ActivityState::Exited(_), .. } => left(cx, *agent),
        News::Saw { agent, seen } if seen.conversation.is_some() => {
            let Some(conversation) = activity::address(cx.model, *agent).and_then(|(end, _)| end.conversation) else {
                return;
            };
            let unbound = |it: &deckhand_protocol::agent::Sender| it.agent == *agent && it.conversation.is_none();
            let rows = &mut cx.model[Mail].messages;
            let ids: Vec<_> = rows.iter().filter(|(_, m)| unbound(&m.from) && !m.left[0] || unbound(&m.to) && !m.left[1]).map(|(id, _)| *id).collect();
            for id in ids {
                let m = cx.model[Mail].messages.change(&id).unwrap();
                if m.from.agent == *agent {
                    m.from.conversation = Some(conversation.clone());
                    let reader = m.to.agent;
                    if m.state == Queued {
                        activity::bind_sender(cx, reader, id, &conversation);
                    }
                } else {
                    m.to.conversation = Some(conversation.clone());
                }
            }
        }
        News::MailShown(agent, ids) => {
            for id in ids {
                if let Some(m) = cx.model[Mail].messages.get(id).filter(|m| m.to.agent == *agent && m.state == Queued).cloned() {
                    change(cx, *id, m, Change::Shown);
                }
            }
        }
        News::Shown(agent, _) => {
            let taken = cx.model[Mail].messages.iter().find_map(|(id, m)| {
                let held = m.notice?;
                (held.0 == *agent && m.reply.is_some() && !activity::is_held(cx.model, *agent, message::is_reply(*id))).then_some(held)
            });
            if let Some(held) = taken {
                harness::take_back(cx, held);
                composed(cx, held);
            }
            prune(cx);
        }
        News::Untold(agent) => notice(cx, *agent),
        _ => {}
    }
}
/// The line is gone. A later word can have a new one, even when the user dropped this one.
pub(super) fn composed(cx: &mut Cx<'_>, held: harness::HeldId) {
    let rows = &mut cx.model[Mail].messages;
    let id = rows.iter().find_map(|(id, m)| (m.notice == Some(held)).then_some(*id));
    if let Some(id) = id {
        rows.change(&id).unwrap().notice = None;
    }
}
/// Only a fixed line goes through the composer, behind any prompts. The hook or `wait` still has to take the news.
pub(super) fn notice(cx: &mut Cx<'_>, agent: AgentId) {
    let all = &cx.model[Mail].messages;
    if all.iter().any(|(_, m)| m.notice.is_some_and(|held| held.0 == agent)) {
        return;
    }
    let Some(id) = all.iter().find_map(|(id, m)| {
        let mail = m.to.agent == agent && m.wake && m.state == Queued && !m.paused;
        let answer = m.from.agent == agent && m.reply.is_some() && activity::is_held(cx.model, agent, message::is_reply(*id));
        (mail || answer).then_some(*id)
    }) else {
        return;
    };
    let text = Text::new(format!("Deckhand has news ({id}). Run deckhand wait to read it.")).unwrap();
    let it = harness::Give { what: harness::What::Prompt(text), within: None };
    if let Ok(held) = harness::give(cx, agent, it) {
        cx.model[Mail].messages.change(&id).unwrap().notice = Some(held);
    }
}
pub(super) fn check(model: &Model) {
    let mut unread = BTreeMap::new();
    let mut asks = 0;
    for (_, m) in model[Mail].messages.iter() {
        assert_ne!(m.from.agent, m.to.agent);
        assert_eq!(m.reply.is_some(), m.question && m.over.is_some());
        assert_eq!(m.over.is_none(), m.unread() || m.question && m.state == Read);
        assert!(!m.paused || m.state == Queued);
        if m.unread() {
            *unread.entry(m.to.agent).or_insert(0usize) += 1;
        }
        if m.question && m.over.is_none() {
            asks += 1;
        }
    }
    assert!(asks <= MAIL_QUESTIONS_MAX && unread.values().all(|n| *n <= MAIL_UNREAD_MAX));
}

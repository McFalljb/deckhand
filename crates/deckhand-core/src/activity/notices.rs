//! The bell: what happened while the user looked elsewhere.

use deckhand_protocol::{
    command::desk::{Done, NoticeKind, NoticeList, NoticeListReply, NoticeMarkRead},
    id::{NoticeId, SessionId},
    number::Count,
    text::Wall,
    view::{NoticeRow, NotificationsView},
    which::{NoticesOf, OrAll},
};
use serde::{Deserialize, Serialize};

use super::Activity;
use crate::{
    engine::{Cx, Handle, Outcome},
    model::place::Words,
    views::See,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: Words,
    pub session: Option<SessionId>,
    pub at: Wall,
    pub read: bool,
}

/// Puts one into the bell.
pub fn post(cx: &mut Cx<'_>, kind: NoticeKind, title: &str, session: Option<SessionId>) {
    let (id, at) = (cx.new_id(), cx.now().wall);
    cx.model.activity.notices.insert(id, Notice { kind, title: Words::new(title), session, at, read: false });
}

impl Activity {
    fn unread(&self) -> Count {
        (self.notices.iter().filter(|(_, notice)| !notice.read).count() as u32).into()
    }
}

fn newest_first(see: See<'_>) -> impl Iterator<Item = NoticeRow> {
    see.model.activity.notices.iter().rev().map(move |(id, notice)| row(&see, *id, notice))
}
fn row(see: &See<'_>, id: NoticeId, it: &Notice) -> NoticeRow {
    let (summary, conversation, tab, job, ended, service, plugin, project, harness) = Default::default();
    NoticeRow { notice: id, kind: it.kind, title: see.line(&it.title), at: it.at, read: it.read, session: it.session, summary, conversation, tab, job, ended, service, plugin, project, harness }
}

pub fn bell(see: &See<'_>) -> NotificationsView {
    NotificationsView { unread: see.model.activity.unread(), rows: newest_first(*see).collect() }
}

impl Handle for NoticeList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoticeListReply> {
        let after = newest_first(cx.see()).skip_while(|row| self.after.is_some_and(|after| row.notice >= after));
        let most = self.limit.map_or(50, |limit| limit.get() as usize);
        let mut notices: Vec<_> = after.take(most + 1).collect();
        let next = (notices.len() > most).then(|| notices.pop()).and(notices.last()).map(|row| row.notice);
        Ok(NoticeListReply { unread: cx.model.activity.unread(), notices, next }.into())
    }
}

impl Handle for NoticeMarkRead {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.model.activity.notices.change_each(|id, notice| {
            notice.read |= match &self.which {
                OrAll::All(_) => true,
                OrAll::This(NoticesOf::Notice(one)) => one == id,
                OrAll::This(NoticesOf::Session(session)) => notice.session == Some(*session),
            }
        });
        Ok(Done {}.into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::testing::{Desk, Heard};
    use deckhand_protocol::number::Positive;

    #[test]
    fn notices_are_marked_as_read() {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let session = |n: u64| Some(SessionId::here(n));
        desk.does(|cx| [None, session(1), session(2), session(1)].into_iter().for_each(|of| post(cx, NoticeKind::Finished, "Done", of)));
        for (which, unread) in [(OrAll::This(NoticesOf::Notice(NoticeId::here(1))), 3), (OrAll::This(NoticesOf::Session(SessionId::here(1))), 1), (OrAll::ALL, 0)] {
            desk.asks(&mut window, NoticeMarkRead { which });
            assert_eq!(desk.answer(&mut window), Heard::Done);
            assert_eq!(window.views.views().notifications.as_ref().unwrap().unread, unread.into());
        }
    }

    #[test]
    fn notices_come_in_pages_newest_first() {
        let mut desk = Desk::new();
        let mut agent = desk.agent(1, deckhand_protocol::policy::Level::Free);
        desk.does(|cx| (0..5).for_each(|_| post(cx, NoticeKind::Finished, "Done", None)));
        let (mut after, mut all) = (None, vec![]);
        loop {
            desk.asks(&mut agent, NoticeList { limit: Positive::new(2), after });
            let reply = desk.reply::<NoticeList>(&mut agent);
            all.extend(reply.notices.iter().map(|row| row.notice.local.get()));
            after = reply.next;
            if after.is_none() {
                break;
            }
        }
        assert_eq!(all, [5, 4, 3, 2, 1]);
    }
}

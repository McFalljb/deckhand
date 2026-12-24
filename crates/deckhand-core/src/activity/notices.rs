//! The bell: what happened while the user looked elsewhere.

use deckhand_protocol::{
    command::desk::{Done, NoticeKind, NoticeList, NoticeListReply, NoticeMarkRead},
    id::{NoticeId, SessionId},
    number::Count,
    text::{Line, Wall},
    view::{NoticeRow, NotificationsView},
    which::{NoticesOf, OrAll},
};
use serde::{Deserialize, Serialize};

use super::Activity;
use crate::{
    engine::{Cx, Handle, Outcome},
    views::See,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: Line,
    pub session: Option<SessionId>,
    pub at: Wall,
    pub read: bool,
}

/// Puts one into the bell.
pub fn post(cx: &mut Cx<'_>, kind: NoticeKind, title: Line, session: Option<SessionId>) {
    let (id, at) = (cx.new_id(), cx.now().wall);
    cx.model.activity.notices.insert(id, Notice { kind, title, session, at, read: false });
}

impl Activity {
    fn unread(&self) -> Count {
        (self.notices.iter().filter(|(_, notice)| !notice.read).count() as u32).into()
    }
    fn newest_first(&self) -> impl Iterator<Item = NoticeRow> {
        self.notices.iter().rev().map(|(id, notice)| row(*id, notice))
    }
}

fn row(id: NoticeId, it: &Notice) -> NoticeRow {
    let (summary, conversation, tab, job, ended, service, plugin) = Default::default();
    NoticeRow { notice: id, kind: it.kind, title: it.title.clone(), at: it.at, read: it.read, session: it.session, summary, conversation, tab, job, ended, service, plugin }
}

pub fn bell(see: &See<'_>) -> NotificationsView {
    let activity = &see.model.activity;
    NotificationsView { unread: activity.unread(), rows: activity.newest_first().collect() }
}

impl Handle for NoticeList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoticeListReply> {
        let activity = &cx.model.activity;
        let after = activity.newest_first().skip_while(|row| self.after.is_some_and(|after| row.notice >= after));
        let mut notices: Vec<_> = after.take(self.limit.unwrap_or(50) as usize + 1).collect();
        let next = (notices.len() > self.limit.unwrap_or(50) as usize).then(|| notices.pop()).and(notices.last()).map(|row| row.notice);
        Ok(NoticeListReply { unread: activity.unread(), notices, next }.into())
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

//! The bell (`deckhand_core::activity`): who posts, who reads, and what each bell shows.

use deckhand_core::activity;
use deckhand_protocol::{
    command::desk::{NoticeKind, NoticeMarkRead},
    error::ErrorCode,
    view::ViewName,
    which::{NoticesOf, OrAll},
};
use serde_json::json;

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

#[derive(Default)]
pub struct Bell;
impl Lane for Bell {
    const STEPS: &[Step<Self>] = &[("rings", 5, Self::rings), ("is_read", 5, Self::is_read)];

    /// Whoever has a bell sees what the disk has: all of it, newest first.
    fn at_rest(&mut self, run: &mut Run) {
        let stored = run.rows("notices");
        let unread = stored.values().filter(|row| row["read"] == false).count();
        for (who, views) in run.who_see(ViewName::Notifications) {
            let bell = views.notifications.as_ref().expect("they asked for it");
            assert_eq!((bell.rows.len(), bell.unread.get()), (stored.len(), unread as u64), "{who} has another bell than the disk");
        }
    }
}
impl Bell {
    /// Once, or so often that a slow reader's link has no room for the next.
    fn rings(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let many = dice.one_of([1, 1, 2, 9])?;
        (0..many).for_each(|_| run.does(|cx| activity::post(cx, NoticeKind::Finished, "Done", None)));
        Some(())
    }
    /// Of the notices that they see, which can be old ones by now.
    fn is_read(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, views) = dice.one_of(run.who_see(ViewName::Notifications))?;
        let one = dice.one_of(&views.notifications.as_ref()?.rows)?.notice;
        let is_read = Does::shared("notices", &one, json!({"read": true}));
        let is_an_agent = run.is_an_agent(who);
        let mut asked = run.asks(who, NoticeMarkRead { which: OrAll::This(NoticesOf::Notice(one)) }, vec![is_read]);
        if is_an_agent {
            asked.because(ErrorCode::NotPermitted);
        }
        Some(())
    }
}

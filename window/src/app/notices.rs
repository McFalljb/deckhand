//! A notification can open a fresh window. Nothing it names is trusted until the link has its own whole views.

use super::*;
use crate::os::About;
#[cfg(unix)]
use deckhand_protocol::{message::Notify, settings::NoticeSound};
use deckhand_protocol::{
    command::desk::{LeftTab, NoticeMarkRead, SessionFocus, ViewLeftTab},
    which::{NoticesOf, OrAll},
};
use deckhand_shown::questions::{conversation, reply};

impl DeckhandApp {
    #[cfg(unix)]
    pub(super) fn notify_user(&mut self, notice: &Notify, cx: &App) {
        if notice.sound != NoticeSound::None {
            self.machine.sound(&format!("{:?}", notice.sound));
        }
        let shell = self.shell.read(cx);
        if notice.shown
            && let Some(core) = shell.shown().core()
        {
            let about = About::new(core, shell.views(), notice);
            self.machine.notify(notice.title.as_str(), notice.body.as_str(), Some(&about), self.seen.active, cx);
        }
    }

    pub(super) fn notice_answered(&mut self, response: &SystemNotificationResponse, cx: &mut Context<Self>) {
        let text = match response.typed() {
            Some((_, text)) if text.trim().is_empty() => return,
            Some((action, text)) if action != "reply" || text.len() > 4096 => return self.reply_failed(text.to_owned(), "Answer in Deckhand (4096 bytes at most).", cx),
            Some((_, text)) => Some(text.to_owned()),
            None => {
                cx.activate(true);
                None
            }
        };
        match About::of_tag(&response.tag) {
            Some(about) if self.notices.len() < 32 => {
                self.notices.push((about, text));
                self.follow_notices(cx);
            }
            _ => {
                if let Some(text) = text {
                    self.reply_failed(text, "Answer in Deckhand.", cx);
                }
            }
        }
    }

    pub(super) fn follow_notices(&mut self, cx: &mut Context<Self>) {
        let over = matches!(self.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_));
        let core = self.shell.read(cx).shown().core().filter(|_| self.is_live());
        if !over && core.is_none() {
            return;
        }
        for (about, text) in std::mem::take(&mut self.notices) {
            let known = Some(about.core()) == core;
            if let Some(text) = text {
                let target = about.conversation.as_ref().filter(|_| known).and_then(|was| reply(self.shell.read(cx).views(), &about.notice, was, &text));
                match target {
                    Some((command, working)) => self.command(command, After::Reply { text, working }, cx),
                    None => self.reply_failed(text, "That question is no longer open here. Answer in Deckhand.", cx),
                }
            } else if known {
                self.go_to_notice(&about, cx);
            }
        }
    }

    fn go_to_notice(&mut self, about: &About, cx: &mut Context<Self>) {
        let shell = self.shell.read(cx);
        let views = shell.views();
        if self.job_form(cx).unsaved || self.inspect.read(cx).is_composing() || shell.overlays().read(cx).stack().layers().iter().any(|l| l.dirty) || self.prompting(cx) {
            return self.toast(Tone::Info, "Save or discard your draft first", cx);
        }
        let n = &about.notice;
        let close_pages = |shell: &Entity<Shell>, cx: &mut Context<Self>| {
            let pages = ["settings_open", "jobs_open", "plugins_open", "atlas_open"].map(|page| (page.to_owned(), false.into()));
            shell.update(cx, |shell, cx| shell.set_ui(pages.into_iter().collect(), cx));
        };
        let Some(session) = n.session else {
            if n.job.is_some() {
                close_pages(&self.shell.clone(), cx);
                self.command(ViewLeftTab { tab: LeftTab::AllJobs, keep_layout: None }, After::Nothing, cx);
            }
            return;
        };
        if !shell.shown().live().sessions.contains(&session) {
            return self.toast(Tone::Danger, "That session is closed", cx);
        }
        if about.conversation.is_some() && conversation(views, n) != about.conversation {
            return;
        }
        let tab = n.tab.filter(|id| views.tabs.as_ref().and_then(|rows| rows.0.get(id)).is_some_and(|row| row.session == session));
        if views.navigation.as_ref().and_then(|nav| nav.focus.as_ref()).is_some_and(|w| !w.as_str().is_empty()) {
            self.command(ViewFocus { widget: Line::cleaned("") }, After::Nothing, cx);
        }
        close_pages(&self.shell.clone(), cx);
        self.command(SessionFocus { session }, After::Nothing, cx);
        if let Some(tab) = tab {
            self.command(TabFocus { tab }, After::Nothing, cx);
        }
        self.command(NoticeMarkRead { which: OrAll::This(NoticesOf::Session(session)) }, After::Nothing, cx);
    }
    /// The reply did not arrive: that is said also to who does not look at the window, and the text is there
    /// to be copied.
    pub(super) fn reply_failed(&mut self, text: String, why: &str, cx: &mut Context<Self>) {
        self.machine.notify("Reply not sent", why, None, self.seen.active, cx);
        let (said, this) = (format!("Reply not sent: {why}"), cx.weak_entity());
        self.in_window(cx, move |_, window, cx| {
            let copy = move |_: &mut Window, cx: &mut App| drop(this.update(cx, |this, cx| this.machine.clipboard_set(&text, cx)));
            Toast::new(Tone::Danger, said).action("Copy Reply", copy).show(window, cx);
        });
    }
}

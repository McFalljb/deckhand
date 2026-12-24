//! The two examples of the design, from the frame to the answer.

use std::{cell::RefCell, collections::BTreeMap, path::Path, rc::Rc};

use super::{io::*, *};
use crate::{sessions, terminal};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    command::desk::{DocDecision, NoticeKind, NoticeMarkRead, TabClose, UnsavedFate},
    id::{DocId, SessionId, TabId},
    message::{Answer, FromCore, read_core},
    text::{HostPath, Line, Wall},
    view::{Replica, ViewName},
    which::OrAll,
};

#[derive(Default)]
struct World {
    now: u64,
    store: BTreeMap<(&'static str, String), String>,
    files: BTreeMap<String, Vec<u8>>,
    sent: Vec<(LinkId, CoreMessage)>,
    jobs: Vec<(Slot, Box<dyn Job>)>,
    full: bool,
}
#[derive(Clone, Default)]
struct There(Rc<RefCell<World>>);

impl Clock for There {
    fn now(&self) -> Now {
        let ms = self.0.borrow().now;
        Now { mono: Moment(ms * 1_000_000), wall: Wall::at(ms as i64) }
    }
}
impl Storage for There {
    fn commit(&mut self, changes: &[crate::model::rows::Change], _: Lasts) -> Result<(), Refusal> {
        let mut world = self.0.borrow_mut();
        if world.full {
            return Err(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        }
        for change in changes {
            let at = (change.table, change.key.clone());
            match &change.row {
                Some(row) => drop(world.store.insert(at, row.clone())),
                None => drop(world.store.remove(&at)),
            }
        }
        Ok(())
    }
    fn save(&mut self, path: &Path, text: &[u8]) -> Result<(), Refusal> {
        self.0.borrow_mut().files.insert(path.display().to_string(), text.into());
        Ok(())
    }
}
impl MessageBus for There {
    fn send(&mut self, to: LinkId, message: Vec<u8>) -> Sent {
        let Ok(FromCore::Message(message)) = read_core(&message) else { panic!("not a message") };
        self.0.borrow_mut().sent.push((to, message));
        Sent::Yes
    }
    fn send_view(&mut self, to: LinkId, delta: Vec<u8>) -> Sent {
        self.send(to, delta)
    }
    fn replace_views(&mut self, to: LinkId, full: Vec<u8>) -> Sent {
        self.send(to, full)
    }
    fn drop_link(&mut self, _: LinkId) {}
}
impl Process for There {
    fn start(&mut self, slot: Slot, job: Box<dyn Job>) {
        self.0.borrow_mut().jobs.push((slot, job));
    }
    fn cancel(&mut self, _: Slot) {}
}

struct Client {
    link: LinkId,
    seq: u64,
    views: Replica,
}
struct Desk {
    core: Core,
    there: There,
    window: Client,
}

const TAB: u64 = 1;

impl Desk {
    fn new() -> Self {
        let there = There::default();
        let mut core = Core::new(Box::new(there.clone()), StoreEpoch(7), 1.into());
        let link = LinkId(1);
        let mut shown = Shown::default();
        let whole = shown.begin(&[ViewName::Tabs, ViewName::Notifications], &core.model, &Caller::UserHere {}).clone();
        let mut views = Replica::default();
        views.full(ViewFull { at: ViewRev { epoch: 1.into(), rev: shown.rev() }, views: whole });
        core.links.insert(link, Link { caller: Caller::UserHere {}, shown, serial: 0 });
        Self { core, there, window: Client { link, seq: 0, views } }
    }
    /// Something the world does.
    fn does(&mut self, what: impl FnOnce(&mut Cx<'_>)) {
        self.core
            .unit(None, false, |cx| {
                what(cx);
                Ok(Told::Later)
            })
            .unwrap();
        while let Some(ready) = self.core.ready.pop_front() {
            match ready {
                Ready::Step(wait, came) => self.core.go_on(wait, came).unwrap(),
                Ready::Command(asked) => self.core.command(asked).unwrap(),
            }
        }
    }
    fn says(&mut self, message: &ClientMessage) {
        self.core.turn(Event::Said { link: self.window.link, bytes: write(message) }).unwrap();
        self.core.check();
    }
    fn asks(&mut self, command: impl Into<Command>) {
        self.window.seq += 1;
        let id = RequestId { epoch: StoreEpoch(7), client: 1, seq: self.window.seq.into() };
        self.says(&ClientMessage::Command(Request { id, command: command.into() }));
    }
    /// What the window was sent, the views taken in. No answer comes before its view.
    fn hears(&mut self) -> Vec<CoreMessage> {
        let sent = std::mem::take(&mut self.there.0.borrow_mut().sent);
        let mut others = vec![];
        for (_, message) in sent {
            match message {
                CoreMessage::ViewDelta(delta) => self.window.views.delta(delta).unwrap(),
                CoreMessage::ViewFull(full) => self.window.views.full(full),
                CoreMessage::Result(ResultMessage { needs, .. }) | CoreMessage::Finished(Finished { needs, .. }) if !self.window.views.covers(needs) => panic!("before its view"),
                other => others.push(other),
            }
        }
        others
    }
}

#[test]
fn notices_are_marked_as_read() {
    let mut desk = Desk::new();
    desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, Line::new("Done").unwrap(), None));
    desk.hears();
    assert_eq!(desk.window.views.views().notifications.as_ref().unwrap().unread, 1.into());
    desk.asks(NoticeMarkRead { which: OrAll::ALL });
    let said = desk.hears();
    assert!(matches!(&said[..], [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Ok(_) }), .. })]), "{said:?}");
    assert_eq!(desk.window.views.views().notifications.as_ref().unwrap().unread, 0.into());
}

fn an_edited_tab_with_a_program() -> Desk {
    let mut desk = Desk::new();
    desk.does(|cx| {
        let child = ChildKey::new(5).unwrap();
        cx.model.terminal.put(child, "npm");
        cx.model.sessions.put(TabId::here(TAB), sessions::Tab { session: SessionId::here(1), title: Line::new("site").unwrap(), child: Some(5) });
        cx.model.docs.put(DocId::here(1), HostPath::new("/w/a.md").unwrap(), "typed", 3, TabId::here(TAB));
    });
    desk.hears();
    desk
}
fn close(rev: u32) -> TabClose {
    TabClose { tab: TabId::here(TAB), comments: None, unsaved: Some(vec![DocDecision { doc: DocId::here(1), rev: rev.into(), then: UnsavedFate::Save }]) }
}
/// Up to the window's answer about the text.
fn agreed(desk: &mut Desk, rev: u32) {
    desk.asks(close(rev));
    let said = desk.hears();
    let [CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(asked), .. })] = &said[..] else { panic!("{said:?}") };
    assert!(asked.summary.as_str().contains("npm still runs in site"), "{}", asked.summary.as_str());
    let token = serde_json::from_str("\"t\"").unwrap();
    desk.asks(ConfirmAccept { ask: asked.ask, token });
    let said = desk.hears();
    let call = said.iter().find_map(|it| if let CoreMessage::Call(call) = it { Some(call.call) } else { None }).unwrap_or_else(|| panic!("{said:?}"));
    let state = r#"{"doc":"doc_1","path":"/w/a.md","rev":3,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":5}"#;
    let reply = serde_json::from_str(state).unwrap();
    desk.says(&ClientMessage::Answer(Answer { call, answer: Final::ok::<deckhand_protocol::command::files::DocState>(&reply) }));
}

#[test]
fn a_tab_closes_when_its_text_is_saved_and_its_program_has_ended() {
    let mut desk = an_edited_tab_with_a_program();
    agreed(&mut desk, 3);
    assert_eq!(desk.there.0.borrow().files["/w/a.md"], b"typed");
    assert!(desk.hears().is_empty() && desk.core.model.terminal.is_stopping(ChildKey::new(5).unwrap()));
    desk.does(|cx| terminal::exited(cx, ChildKey::new(5).unwrap(), Exit::Code(0)));
    let said = desk.hears();
    assert!(matches!(&said[..], [CoreMessage::Finished(Finished { answer: Final::Ok(_), .. })]), "{said:?}");
    assert!(desk.window.views.views().tabs.as_ref().unwrap().0.is_empty());
}

#[test]
fn a_text_that_moved_on_is_asked_about_again() {
    let mut desk = an_edited_tab_with_a_program();
    agreed(&mut desk, 2);
    let said = desk.hears();
    assert!(matches!(&said[..], [CoreMessage::Finished(Finished { answer: Final::Refused(refused), .. })] if refused.refusal.code() == ErrorCode::UnsavedChanges), "{said:?}");
    assert!(desk.there.0.borrow().files.is_empty() && desk.window.views.views().tabs.as_ref().unwrap().0.len() == 1);
}

#[test]
fn what_is_typed_while_the_program_ends_is_not_lost() {
    let mut desk = an_edited_tab_with_a_program();
    agreed(&mut desk, 3);
    desk.does(|cx| cx.model.docs.put(DocId::here(1), HostPath::new("/w/a.md").unwrap(), "typed more", 4, TabId::here(TAB)));
    desk.does(|cx| terminal::exited(cx, ChildKey::new(5).unwrap(), Exit::Code(0)));
    let said = desk.hears();
    assert!(matches!(&said[..], [CoreMessage::Finished(Finished { answer: Final::Refused(refused), .. })] if refused.refusal.code() == ErrorCode::UnsavedChanges), "{said:?}");
    assert_eq!(desk.window.views.views().tabs.as_ref().unwrap().0.len(), 1);
}

/// The disk is full: the command is refused, and nobody is shown what wasn't stored.
#[test]
fn what_cant_be_stored_didnt_happen() {
    let mut desk = Desk::new();
    desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, Line::new("Done").unwrap(), None));
    desk.hears();
    desk.there.0.borrow_mut().full = true;
    desk.asks(NoticeMarkRead { which: OrAll::ALL });
    let said = desk.hears();
    assert!(
        matches!(&said[..], [CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(refused) }), .. })] if refused.refusal.code() == ErrorCode::DiskFull),
        "{said:?}"
    );
    assert_eq!(desk.window.views.views().notifications.as_ref().unwrap().unread, 1.into());
}

//! A listener is a lease, not a URL. Only the local window gets the path; only the edge
//! gets the two port numbers. A closing lease counts until the edge confirms release.
use super::{ConnGen, Machines, online};
use crate::{
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, on},
    model::{Model, place::Words},
    sessions::{self, Change, Closes, Front, Kind, Side, Tab, To},
};
use deckhand_protocol::{
    command::{
        desk::{MachineOpenPage, TabReply},
        pages::BrowserOpen,
    },
    error::{ErrorCode, Refusal},
    id::{MachineId, SessionId, TabId},
    text::WebAddress,
};
use std::{num::NonZeroU16, time::Duration};
const MAX: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageForward {
    pub machine: MachineId,
    pub generation: ConnGen,
    pub tab: TabId,
    pub port: NonZeroU16,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Queued,
    Binding,
    Opening,
    Open,
    Closing,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Lease {
    forward: PageForward,
    window: LinkId,
    state: State,
}
fn ended() -> Refusal {
    Refusal::new(ErrorCode::Interrupted, "The page forward ended.")
}
fn path(path: &str) -> Result<String, Refusal> {
    if path.len() > 1024 || !path.bytes().all(|b| b.is_ascii_graphic() && b != b'\\') || path.starts_with("//") || path.split(['/', '?', '#']).next().unwrap_or_default().contains([':', '@']) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Enter a page path, not a web address."));
    }
    Ok(if path.starts_with('/') { path.to_owned() } else { format!("/{path}") })
}
impl Handle<Machines> for MachineOpenPage {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let window = super::window(cx)?;
        let generation = online(cx.model, self.machine)?;
        let path = path(self.path.as_ref().map_or("", |p| p.as_str()))?;
        if cx.model[Machines].pages.len() >= MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "Close a forwarded page first."));
        }
        let tab = cx.new_id();
        let forward = PageForward { machine: self.machine, generation, tab, port: self.port };
        let session = sessions::desk(&cx.see()).and_then(|d| d.session).filter(|id| cx.model[sessions::Sessions].session(*id).is_ok_and(|s| !s.is_atlas() && !s.files_only));
        cx.model[Machines].pages.insert(tab, Lease { forward, window, state: State::Queued });
        cx.wait(on::word(Duration::from_secs(10)), Binding { tab, session, path })
    }
}
#[derive(Clone, PartialEq)]
struct Binding {
    tab: TabId,
    session: Option<SessionId>,
    path: String,
}
impl std::fmt::Debug for Binding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Binding").field(&self.tab).finish()
    }
}
impl Step for Binding {
    type Came = NonZeroU16;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<TabReply> {
        let port = came?;
        current(cx, self.tab, State::Opening)?;
        let url = WebAddress::new(format!("http://127.0.0.1:{port}{}", self.path)).map_err(|_| ended())?;
        cx.wait(on::window(self.tab, BrowserOpen { session: self.session, url }), Opening(self.tab, self.session))
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        close(cx, self.tab);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Opening(TabId, Option<SessionId>);
impl Step for Opening {
    type Came = TabReply;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<TabReply, Refusal>) -> Outcome<TabReply> {
        came?;
        let tab = self.0;
        current(cx, tab, State::Opening)?;
        let session = self.1.unwrap_or_else(|| sessions::begin(cx, false));
        let row = Tab { session, title: Words::new("Forwarded page"), kind: Kind::Browser, child: None, stays: false, agent: None };
        sessions::change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front: Front::Keys, preview: false })?;
        cx.model[Machines].pages.change(&tab).expect("lease").state = State::Open;
        cx.model[Machines].page_tabs.insert(tab, ());
        Ok(TabReply { tab, session }.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        close(cx, self.0);
    }
}
fn current(cx: &Cx<'_>, tab: TabId, state: State) -> Result<(), Refusal> {
    let lease = cx.model[Machines].pages.get(&tab).ok_or_else(ended)?;
    if lease.state != state || Some(lease.window) != cx.model.engine.window() || online(cx.model, lease.forward.machine)? != lease.forward.generation {
        return Err(ended());
    }
    Ok(())
}
/// Bind only 127.0.0.1:0 here; the forward header names only the remote loopback port.
pub fn take_page(cx: &mut Cx<'_>) -> Option<PageForward> {
    let tab = cx.model[Machines].pages.iter().find_map(|(tab, p)| (p.state == State::Queued).then_some(*tab))?;
    let p = cx.model[Machines].pages.change(&tab)?;
    p.state = State::Binding;
    Some(p.forward)
}
pub fn page_bound(cx: &mut Cx<'_>, job: PageForward, local: NonZeroU16) -> Result<(), Refusal> {
    current(cx, job.tab, State::Binding)?;
    let lease = cx.model[Machines].pages.change(&job.tab).expect("checked");
    if lease.forward != job {
        return Err(ended());
    }
    lease.state = State::Opening;
    cx.end(&local, |step: &Binding| step.tab == job.tab);
    Ok(())
}
pub fn page_current(model: &Model, job: PageForward) -> bool {
    model[Machines].pages.get(&job.tab).is_some_and(|p| p.forward == job && p.state != State::Closing && super::is_current_gen(model, job.machine, job.generation))
}
/// On bind failure, stream failure or release. A late end cannot affect another lease.
pub fn page_ended(cx: &mut Cx<'_>, job: PageForward) {
    if cx.model[Machines].pages.get(&job.tab).is_some_and(|p| p.forward == job) {
        close(cx, job.tab);
        cx.model[Machines].pages.remove(&job.tab);
    }
}
fn close(cx: &mut Cx<'_>, tab: TabId) {
    if let Some(p) = cx.model[Machines].pages.change(&tab) {
        if p.state == State::Queued {
            cx.model[Machines].pages.remove(&tab);
        } else {
            p.state = State::Closing;
        }
        cx.end_with(&ended(), |s: &Binding| s.tab == tab);
        cx.end_with(&ended(), |s: &Opening| s.0 == tab);
    }
    if cx.model[Machines].page_tabs.remove(&tab).is_some()
        && let Ok(row) = cx.model[sessions::Sessions].tab(tab)
        && row.kind == Kind::Browser
    {
        let closes = Closes { tabs: vec![tab], session: None, comments: None, after: cx.unit() };
        let _ = sessions::change(cx, row.session, Change::Close(closes));
    }
}
pub(super) fn start(cx: &mut Cx<'_>) {
    let tabs: Vec<_> = cx.model[Machines].page_tabs.iter().map(|(tab, _)| *tab).collect();
    for tab in tabs {
        close(cx, tab);
    }
}
pub(super) fn cut(cx: &mut Cx<'_>, machine: MachineId) {
    let tabs: Vec<_> = cx.model[Machines].pages.iter().filter_map(|(tab, p)| (p.forward.machine == machine).then_some(*tab)).collect();
    for tab in tabs {
        close(cx, tab);
    }
}
pub(super) fn hear(cx: &mut Cx<'_>, news: &crate::model::News) {
    if let Some(sessions::News::TabClosed(tab)) = news.of() {
        close(cx, *tab);
    }
    if let Some(crate::engine::links::News::Went(window)) = news.of() {
        let tabs: Vec<_> = cx.model[Machines].pages.iter().filter_map(|(tab, p)| (p.window == *window).then_some(*tab)).collect();
        for tab in tabs {
            close(cx, tab);
        }
    }
}
pub(super) fn check(model: &Model) {
    let state = &model[Machines];
    assert!(state.pages.len() <= MAX);
    for (tab, _) in state.page_tabs.iter() {
        assert!(state.pages.get(tab).is_some_and(|lease| lease.state == State::Open));
    }
    for (tab, lease) in state.pages.iter() {
        assert_eq!(*tab, lease.forward.tab);
        assert_eq!(lease.state == State::Open, state.page_tabs.get(tab).is_some());
        if lease.state != State::Closing {
            assert!(page_current(model, lease.forward));
        }
    }
}

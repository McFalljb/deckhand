//! Which tab somebody means, whose it is, and what is asked of the window about its page. **An answer counts only for what was asked about:**
//! the same tab, and for whoever reads it the same page of the same origin. Whoever isn't the user waits while the user has the page.

use std::marker::PhantomData;

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        CommandArgs,
        desk::{Done, TabReply},
        pages::BrowserOpen,
    },
    error::{ErrorCode, Refusal},
    id::{PaneId, SessionId, TabId},
    message::PopupNews,
    number::Count,
    policy::Reach,
    text::WebAddress,
    view::PageAsks,
};

use super::{
    TabHost,
    pages::{self, Open, Page},
};
use crate::{
    engine::{Cx, Outcome, Step, Unasked, on},
    model::place::Words,
    sessions::{self, Change, Front, Kind, Sessions, Side, Tab, To},
};

// ---- whose it is

pub const THING: Is = Is::Thing { started: false, taken_over: false };

pub fn tab<'a>(cx: &'a Cx<'_>, tab: TabId) -> Result<&'a Tab, Refusal> {
    let row = cx.model[Sessions].tab(tab)?;
    if row.kind == Kind::Browser { Ok(row) } else { Err(Refusal::new(ErrorCode::WrongKind, format!("{tab} isn't a browser tab."))) }
}
/// Atlas's pages are for the user, and for whoever is in its session.
pub fn about(cx: &Cx<'_>, session: SessionId) -> Result<Target, Refusal> {
    let (is_atlas, own) = (cx.model[Sessions].session(session)?.is_atlas(), cx.at().1);
    let project = |session| sessions::project_of(cx.model, session);
    let at = match own {
        Some(own) if own == session => Reach::OwnSession,
        _ if is_atlas && !cx.caller.is_user() => return Err(Refusal::new(ErrorCode::UserOnly, "Only the user has anything to do with the pages of Atlas's session.")),
        Some(own) if project(own).is_some() && project(own) == project(session) => Reach::SameProject,
        _ => Reach::AllLocal,
    };
    Ok(Target::new(at, THING))
}
pub fn about_tab(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    about(cx, self::tab(cx, tab)?.session)
}
/// The same for what only the user does.
pub fn its_user(cx: &Cx<'_>, tab: TabId) -> Result<Target, Refusal> {
    self::tab(cx, tab).map(|_| Target::ITSELF)
}
/// The session that somebody names, or else their own. (For the user it is the one that they look at, once S4 knows it.)
pub fn session(cx: &Cx<'_>, named: Option<SessionId>) -> Result<SessionId, Refusal> {
    named.or(cx.at().1).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "You are in no session, so say which one."))
}
/// Files of this machine are only for the user who is at it.
pub fn address(cx: &Cx<'_>, typed: &WebAddress) -> Result<WebAddress, Refusal> {
    let address = pages::typed(typed.as_str())?;
    if pages::is_file(address.as_str()) && *cx.caller != (Caller::UserHere {}) {
        return Err(Refusal::new(ErrorCode::PageNotAllowed, "Only the user opens files as pages, in Deckhand's own window."));
    }
    Ok(address)
}
/// Pages are in this machine's own window. Whoever looks from elsewhere has none of them there.
pub fn has_window(cx: &Cx<'_>) -> Result<(), Refusal> {
    let is_elsewhere = |caller: &Option<Caller>| matches!(caller, Some(Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. }));
    if cx.model.engine.window().is_none() && cx.model.engine.links().any(|(_, link)| is_elsewhere(&link.caller)) {
        return Err(Refusal::new(ErrorCode::BrowserNotHere, "Pages open only in Deckhand's window on its own machine, and that isn't open."));
    }
    Ok(()) // (with nobody there at all the engine says so)
}

// ---- a question about a page

/// What a command does with the page that is there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Does {
    /// Its answer is what the page says or shows.
    Looks,
    Acts,
    /// It waits for something, on this page or on the next.
    Waits,
    /// It brings another page, or is about what is around the page.
    Turns,
}
pub trait OfPage: CommandArgs + 'static {
    const DOES: Does;
    fn tab(&self) -> TabId;
    /// The page that the window says it was, and whether what was done there has brought another one.
    fn at(_: &Self::Reply) -> Option<(&str, bool)> {
        None
    }
    /// What the core notes of the answer, and what of it isn't for whoever asked.
    fn comes(_: &mut Cx<'_>, _: TabId, _: &mut Self::Reply) {}
}
pub fn asks<C: OfPage>(cx: &mut Cx<'_>, command: C) -> Outcome<C::Reply>
where
    C::Reply: 'static,
{
    let asked = Asked::now(cx, command.tab(), C::DOES)?;
    has_window(cx)?;
    cx.wait(on::window(asked.tab, command), Answers::<C>(asked, PhantomData))
}
#[derive(Debug, Clone, PartialEq)]
struct Answers<C>(Asked, PhantomData<fn() -> C>);
impl<C: OfPage<Reply: 'static>> Step for Answers<C> {
    type Came = C::Reply;
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<C::Reply, Refusal>) -> Outcome<C::Reply> {
        let mut reply = came?;
        self.0.counts(cx, C::at(&reply))?;
        C::comes(cx, self.0.tab, &mut reply);
        Ok(reply.into())
    }
}

/// The page that somebody asked about, as it was then.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    tab: TabId,
    does: Does,
    /// The window's last report when asked, and its loaded document if one was there.
    since: Option<(Count, Option<Count>)>,
    origin: String,
}
impl Asked {
    pub fn now(cx: &Cx<'_>, tab: TabId, does: Does) -> Result<Self, Refusal> {
        is_for_them(cx, tab, does)?;
        let its = &cx.model[TabHost];
        // What it does to a page that waits for the user would wait with it, or be taken for their answer. (A question for a permission
        // holds nothing up.)
        let asks = its.open.get(&tab).and_then(|open| open.page.asks.as_ref());
        let waits = match asks {
            Some(PageAsks::Dialog(_)) => true,
            Some(PageAsks::Upload(_)) => does != Does::Looks,
            Some(PageAsks::Permission(_)) | None => false,
        };
        if waits && !cx.caller.is_user() {
            return Err(Refusal::new(ErrorCode::Busy, "The page waits for the user to answer it."));
        }
        Ok(Self { tab, does, since: its.open.get(&tab).map(Open::at), origin: pages::origin(its.page(tab)?.address.told()) })
    }
    pub fn counts(&self, cx: &Cx<'_>, at: Option<(&str, bool)>) -> Result<(), Refusal> {
        is_for_them(cx, self.tab, self.does)?;
        let its = &cx.model[TabHost];
        let origin = pages::origin(its.page(self.tab)?.address.told());
        let expected = u64::from(!self.since.is_some_and(|(_, doc)| doc.is_some()));
        let changes = its.open.get(&self.tab).filter(|open| open.loaded().is_some()).map(|open| open.changes_since(self.since));
        let is_there = changes == Some(expected) && origin == self.origin;
        let is_same = match at {
            None => is_there,
            Some((url, false)) => is_there && pages::origin(url) == self.origin,
            // It has led to the next one. That may be there by now, and none that came after it.
            Some((url, true)) => is_there || changes == Some(expected + 1) && origin == pages::origin(url),
        };
        match self.does {
            Does::Waits | Does::Turns => Ok(()),
            _ if is_same => Ok(()),
            Does::Looks => Err(Refusal::new(ErrorCode::PageChanged, "Another page came while this one was looked at.")),
            Does::Acts => Err(Refusal::new(ErrorCode::PageChanged, "Another page came meanwhile. It may have been done there, or not at all.")),
        }
    }
}
/// The user has the page to themselves once they have taken it over, and always one that is a file of theirs.
fn is_for_them(cx: &Cx<'_>, tab: TabId, does: Does) -> Result<(), Refusal> {
    let its = &cx.model[TabHost];
    if cx.caller.is_user() {
        Ok(())
    } else if its.open.get(&tab).is_some_and(|open| open.page.taken_over == Some(true)) {
        Err(Refusal::new(ErrorCode::UserHasControl, "The user has taken this page over."))
    } else if does != Does::Turns && pages::is_file(its.page(tab)?.address.told()) {
        Err(Refusal::new(ErrorCode::PageNotAllowed, "This page is a file of the user's, and theirs alone."))
    } else {
        Ok(())
    }
}

// ---- a new tab

/// A tab that is yet to come. Where it goes is settled when somebody asks for it, and not when the window answers: the user can be in
/// another session by then.
#[derive(Debug, Clone, PartialEq)]
pub struct New {
    pub tab: TabId,
    pub session: SessionId,
    pub address: String,
    /// The tab whose page opens it.
    pub beside: Option<TabId>,
    /// Where the user let go of a link.
    pub pane: Option<PaneId>,
    pub front: Front,
}
impl New {
    /// What an agent or a plugin opens leaves the user where they are.
    pub fn of(cx: &mut Cx<'_>, session: SessionId, address: &WebAddress) -> Self {
        let front = match cx.caller {
            by if by.is_user() => Front::Keys,
            Caller::Script {} => Front::Shown,
            _ => Front::Behind,
        };
        Self { tab: cx.new_id(), session, address: address.as_str().into(), beside: None, pane: None, front }
    }
    /// How the window is asked for its page. (It drops the page again if no such tab comes.)
    pub fn asks(&self) -> on::On<TabReply> {
        let url = WebAddress::new(&self.address).expect("it was one");
        on::window(self.tab, BrowserOpen { url, session: Some(self.session) })
    }
    /// The tab is there. `page`: what is stored of it.
    pub fn opens(self, cx: &mut Cx<'_>, page: Page) -> Result<(), Refusal> {
        let layout = cx.model[Sessions].layout(self.session)?;
        let is_main = |pane: &PaneId| layout.side_of(*pane) == Some(Side::Main);
        let beside = self.beside.and_then(|opener| {
            let pane = layout.pane_of(opener)?;
            let at = layout.strip(pane).position(|tab| tab == opener)?;
            Some(To::Pane { pane, index: u32::try_from(at + 1).ok() })
        });
        let to = self.pane.filter(is_main).map(|pane| To::Pane { pane, index: None }).or(beside).unwrap_or(To::Side(Side::Main));
        // (what the page calls itself is shown as its title, and in no sentence of Deckhand's)
        let row = Tab { session: self.session, title: Words::new("Web page"), child: None, kind: Kind::Browser, stays: false, agent: None };
        sessions::change(cx, self.session, Change::New { tab: self.tab, row, to, front: self.front, preview: false })?;
        cx.model[TabHost].pages.insert(self.tab, page);
        Ok(())
    }
}

/// Install the tab before telling the window, like a popup. A second click while loading sees the same tab.
pub fn plugin_page(cx: &mut Cx<'_>, plugin: deckhand_protocol::id::PluginId, url: &str, label: &str) -> Result<TabId, Refusal> {
    has_window(cx)?;
    if cx.model.engine.window().is_none() {
        return Err(Refusal::new(ErrorCode::NoWindow, "Open a window first."));
    }
    let session = sessions::desk(&cx.see()).and_then(|desk| desk.session).or(cx.at().1).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Open a session first."))?;
    let url = WebAddress::new(url).map_err(|_| Refusal::new(ErrorCode::BadArguments, "Invalid page."))?;
    let mut page = Page::new(url.as_str(), &Caller::Plugin { plugin });
    page.title = Words::new(label);
    let existing = cx.model[TabHost]
        .pages
        .iter()
        .find_map(|(tab, p)| (p.opened_by_plugin == page.opened_by_plugin && p.same_address(&page) && cx.model[Sessions].tab(*tab).is_ok_and(|t| t.session == session)).then_some(*tab));
    if let Some(tab) = existing {
        sessions::change(cx, session, Change::Show { tab, keys: true })?;
        return Ok(tab);
    }
    let new = New::of(cx, session, &url);
    let (asks, tab) = (new.asks(), new.tab);
    new.opens(cx, page)?;
    cx.begin(asks, Told(tab))?;
    Ok(tab)
}

/// A page has opened another one, which is there already: its tab comes at once, beside the opener and in its session, whoever looks where.
/// Then the window is told which tab that is, by the `browser.open` for each such report in their order.
pub fn popup(cx: &mut Cx<'_>, it: &PopupNews) {
    let Ok(session) = tab(cx, it.opener).map(|opener| opener.session) else { return };
    let Some(address) = popup_address(cx, it.opener, &it.url) else { return };
    let opener = cx.model[TabHost].open.get(&it.opener);
    // (while an agent uses the opener, it is the agent's doing)
    let agent = opener.and_then(|open| open.page.agent);
    let front = if it.background == Some(true) || agent.is_some() { Front::Behind } else { Front::Shown };
    let new = New { tab: cx.new_id(), session, address: address.as_str().into(), beside: Some(it.opener), pane: it.pane, front };
    let page = Page { opened_by: agent, ..Page::new(&new.address, cx.caller) };
    let (asks, tab) = (new.asks(), new.tab);
    // (a session can go between the click and this, and then its pages do, too)
    if new.opens(cx, page).is_ok() {
        // Without the window its page is loaded when somebody looks at the tab, like any other.
        _ = cx.begin(asks, Told(tab));
    }
}
/// Where a page may lead: one on the web never to a file of this machine. What it has made itself is a `blob:`.
pub fn popup_address(cx: &Cx<'_>, opener: TabId, url: &str) -> Option<WebAddress> {
    let is_made = url.starts_with("blob:http");
    let address = if is_made { WebAddress::new(url).ok()? } else { pages::typed(if url.is_empty() { pages::BLANK } else { url }).ok()? };
    let from = cx.model[TabHost].page(opener).ok()?.address.told();
    (!pages::is_file(address.as_str()) || pages::is_file(from)).then_some(address)
}
#[derive(Debug, Clone, PartialEq)]
struct Told(TabId);
impl Step for Told {
    type Came = TabReply;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<TabReply, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Told {
    fn still(&self, cx: &Cx<'_>) -> bool {
        tab(cx, self.0).is_ok()
    }
}

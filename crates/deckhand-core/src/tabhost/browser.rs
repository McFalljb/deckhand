//! The commands of browser tabs. The core says which tab, whose, and whether now; the window does it to the page.

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        Command,
        desk::{Done, TabReply, TerminalOpenLink},
        pages::{
            BrowserAnswerDialog, BrowserAnswerPermission, BrowserAnswerPopup, BrowserAnswerUpload, BrowserBack, BrowserClick, BrowserConsole, BrowserDevtools, BrowserDownload, BrowserEdit,
            BrowserFind, BrowserFindClose, BrowserForward, BrowserHover, BrowserNavigate, BrowserNetwork, BrowserOpen, BrowserOpenOutside, BrowserPress, BrowserRead, BrowserReload, BrowserScreenshot,
            BrowserScroll, BrowserSelect, BrowserStop, BrowserStopAgent, BrowserTabRow, BrowserTabs, BrowserTabsReply, BrowserTakeOver, BrowserType, BrowserUpload, BrowserWait, BrowserZoom,
            PageAfter, PageState, PopupReply,
        },
    },
    error::{ErrorCode, Refusal},
    id::{AskId, TabId},
    message::{CallWhat, OpenOutside},
    number::Count,
    policy::Reach,
    text::WebAddress,
    view::PageAsks,
    which::{OneSession, OrAll},
};

use super::{
    TabHost,
    pages::{self, Page},
    route::{self, Asked, Does, New, OfPage},
};
use crate::{
    engine::{Cx, Handle, Outcome, Step, on},
    model::place::{Place, Words},
    sessions::{Kind, Sessions, Side, Viewer},
    workspace,
};

/// What is asked of the window as it is. `|cx, tab, reply|`: what the core notes of the answer.
macro_rules! of_page {
    ($($what:ident: $about:ident $does:ident $(, at |$from:ident| $at:expr)? $(, |$cx:ident, $tab:ident, $reply:ident| $comes:expr)?;)*) => {$(
        impl OfPage for $what {
            const DOES: Does = Does::$does;
            fn tab(&self) -> TabId {
                self.tab
            }
            $(fn at($from: &Self::Reply) -> Option<(&str, bool)> {
                Some($at)
            })?
            $(fn comes($cx: &mut Cx<'_>, $tab: TabId, $reply: &mut Self::Reply) {
                $comes
            })?
        }
        of_page!(@handle $what $about);
    )*};
    // (these have more to look at first)
    (@handle $what:ident itself) => {};
    (@handle $what:ident $about:ident) => {
        impl Handle<TabHost> for $what {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                route::$about(cx, self.tab)
            }
            fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
                route::asks(cx, self)
            }
        }
    };
}
of_page! {
    BrowserNavigate: itself Turns;
    BrowserBack: itself Turns;
    BrowserForward: itself Turns;
    BrowserReload: about_tab Turns;
    BrowserStop: about_tab Turns;
    BrowserWait: about_tab Waits;

    BrowserRead: about_tab Looks, at |it| (&it.url, false), |cx, _tab, it| it.url = pages::told_to(&cx.see(), &it.url);
    BrowserScreenshot: about_tab Looks, |cx, _tab, it| {
        if let (true, Ok(place)) = (cx.see().is_elsewhere(), Place::new(it.path.as_str())) {
            place.folder().iter().for_each(|folder| cx.show_folder(folder));
            it.path = pages::file_for(&cx.see(), &it.path);
        }
    };
    BrowserConsole: about_tab Looks, |cx, _tab, it| it.entries.iter_mut().filter_map(|row| row.source.as_mut()).for_each(|source| *source = pages::told_to(&cx.see(), source));
    BrowserNetwork: about_tab Looks, |cx, _tab, it| it.entries.iter_mut().for_each(|row| row.url = pages::told_to(&cx.see(), &row.url));

    BrowserClick: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserHover: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserType: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserPress: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserScroll: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserSelect: about_tab Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);
    BrowserUpload: itself Acts, at |it| after(&it.page), |cx, _tab, it| cleans(cx, &mut it.page);

    BrowserZoom: its_user Turns;
    BrowserFind: its_user Turns;
    BrowserFindClose: its_user Turns;
    BrowserEdit: its_user Turns;
    BrowserDevtools: its_user Turns;
    BrowserOpenOutside: its_user Turns;
    BrowserStopAgent: its_user Turns;
}
fn after(page: &PageAfter) -> (&str, bool) {
    (&page.url, page.navigated)
}
fn cleans(cx: &Cx<'_>, page: &mut PageAfter) {
    page.url = pages::told_to(&cx.see(), &page.url);
}

/// The window gets whole paths. One that begins nowhere is in the folder of the caller's session, and for whoever is in none in that of
/// the tab's.
impl Handle<TabHost> for BrowserUpload {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
        let session = cx.at().1.unwrap_or(route::tab(cx, self.tab)?.session);
        let base = workspace::worked_in(cx.model, session);
        let paths = self.paths.as_slice().iter().map(|path| Ok(cx.place(path, base)?.told().into())).collect::<Result<Vec<_>, Refusal>>()?;
        route::asks(cx, Self { paths: paths.try_into().expect("there was one"), ..self })
    }
}

// ---- where a page goes

impl Handle<TabHost> for BrowserNavigate {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let url = route::address(cx, &self.url)?;
        route::asks(cx, Self { url, ..self })
    }
}
/// Only the window knows where a page has been, and it says whether there is a way.
fn has_way(cx: &Cx<'_>, tab: TabId, is_back: bool) -> Result<(), Refusal> {
    let page = cx.model[TabHost].open.get(&tab).map(|open| &open.page);
    let has = page.and_then(|page| if is_back { page.can_go_back } else { page.can_go_forward });
    let why = if is_back { "There is no page to go back to." } else { "There is no page to go forward to." };
    if has == Some(true) { Ok(()) } else { Err(Refusal::new(ErrorCode::NotNow, why)) }
}
impl Handle<TabHost> for BrowserBack {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        has_way(cx, self.tab, true)?;
        route::asks(cx, self)
    }
}
impl Handle<TabHost> for BrowserForward {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::about_tab(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        has_way(cx, self.tab, false)?;
        route::asks(cx, self)
    }
}

// ---- tabs

impl Handle<TabHost> for BrowserOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::about(cx, route::session(cx, self.session)?)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        let (session, url) = (route::session(cx, self.session)?, route::address(cx, &self.url)?);
        route::has_window(cx)?;
        let new = New::of(cx, session, &url);
        cx.wait(new.asks(), Opens(new))
    }
}
/// The window has its page. If the tab can't come any more, nobody has one.
#[derive(Debug, Clone, PartialEq)]
struct Opens(New);
impl Step for Opens {
    type Came = TabReply;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<TabReply, Refusal>) -> Outcome<TabReply> {
        came?;
        let (New { tab, session, .. }, page) = (self.0.clone(), Page::new(&self.0.address, cx.caller));
        self.0.opens(cx, page)?;
        Ok(TabReply { tab, session }.into())
    }
}

impl Handle<TabHost> for BrowserTabs {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        match &self.which {
            Some(OrAll::All(_)) => Ok(Target::new(Reach::AllLocal, route::THING)),
            Some(OrAll::This(OneSession { session })) => route::about(cx, *session),
            None => route::about(cx, route::session(cx, None)?),
        }
    }
    /// Those that are there, with a window or without.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<BrowserTabsReply> {
        let one = match self.which {
            Some(OrAll::All(_)) => None,
            Some(OrAll::This(OneSession { session })) => Some(session),
            None => Some(route::session(cx, None)?),
        };
        let (sessions, its) = (&cx.model[Sessions], &cx.model[TabHost]);
        let row = |tab: TabId, page: &Page| {
            let session = sessions.tab(tab).ok()?.session;
            // (of all, whoever isn't the user has those that they could name one by one)
            if one.is_some_and(|one| one != session) || route::about(cx, session).is_err() {
                return None;
            }
            let open = its.open.get(&tab);
            let layout = sessions.layout(session).ok()?;
            let on_screen = open.is_some() && sessions.sight(session, Viewer::Window).ok()?.visible(&layout, Side::Main).contains(&tab);
            Some(BrowserTabRow {
                tab,
                session,
                title: cx.see().line(&Words::new(page.title())).to_string(),
                url: pages::told_to(&cx.see(), page.address.told()),
                loading: open.is_some_and(|open| open.page.loading),
                page: open.map_or(PageState::Unloaded, |open| open.page.page),
                on_screen,
                comments: 0, // (E5 has them)
                recording: open.and_then(|open| open.page.recording.clone()).unwrap_or_default(),
            })
        };
        Ok(BrowserTabsReply { tabs: its.pages.iter().filter_map(|(tab, page)| row(*tab, page)).collect() }.into())
    }
}

// ---- what only the user does

impl Handle<TabHost> for BrowserTakeOver {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let since = cx.model[TabHost].open.get(&self.tab).map_or(Count::default(), |open| open.number);
        cx.wait(on::window(self.tab, self.clone()), Takes { tab: self.tab, on: self.on, since })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Takes {
    tab: TabId,
    on: bool,
    /// The last report before that.
    since: Count,
}
impl Step for Takes {
    type Came = Done;
    type Reply = Done;
    /// It counts from here on, and not only once the window says how the page is. What it has said since is newer: also that the user still
    /// has it, or again. Only that nobody has it yet can be from before it heard of this.
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came?;
        if let Some(open) = cx.model[TabHost].open.change(&self.tab)
            && self.since >= if self.on { open.handed } else { open.number }
        {
            open.page.taken_over = Some(self.on);
        }
        Ok(Done {}.into())
    }
}
impl Handle<TabHost> for BrowserDownload {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::ITSELF)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let has = |open: &pages::Open| open.page.downloads.iter().flatten().any(|row| row.download == self.download);
        let found = cx.model[TabHost].open.iter().find(|(_, open)| has(open)).map(|(tab, _)| *tab);
        let tab = found.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no {}.", self.download)))?;
        cx.wait(on::window(tab, self), Did)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Did;
impl Step for Did {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map(Into::into)
    }
}

// ---- what a page asks

/// Whether the page still asks this.
fn awaits(cx: &Cx<'_>, tab: TabId, answer: impl Into<Command>) -> Result<(), Refusal> {
    let gone = || Refusal::new(ErrorCode::Gone, "The page doesn't ask that any more.");
    cx.model[TabHost].open.get(&tab).ok_or_else(gone)?.page.awaits(&answer.into())
}
macro_rules! answers {
    ($($what:ident)*) => {$(
        impl Handle<TabHost> for $what {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                route::its_user(cx, self.tab)
            }
            fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
                awaits(cx, self.tab, self.clone())?;
                let answered = Answered { tab: self.tab, ask: self.ask };
                cx.wait(on::window(self.tab, self), answered)
            }
        }
    )*};
}
answers! { BrowserAnswerDialog BrowserAnswerPermission BrowserAnswerUpload }
#[derive(Debug, Clone, PartialEq)]
struct Answered {
    tab: TabId,
    ask: AskId,
}
impl Step for Answered {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came?;
        // (it can have asked something else by now)
        if let Some(open) = cx.model[TabHost].open.change(&self.tab) {
            open.page.asks.take_if(|asks| {
                self.ask
                    == *(match asks {
                        PageAsks::Dialog(it) => &it.ask,
                        PageAsks::Permission(it) => &it.ask,
                        PageAsks::Upload(it) => &it.ask,
                    })
            });
        }
        Ok(Done {}.into())
    }
}
impl Handle<TabHost> for BrowserAnswerPopup {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        route::its_user(cx, self.tab)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PopupReply> {
        awaits(cx, self.tab, self.clone())?;
        if !self.open {
            return cx.wait(on::window(self.tab, self.clone()), Popup { opener: self.tab, ask: self.ask, opens: None });
        }
        let asked = cx.model[TabHost].open.get(&self.tab).and_then(|open| open.page.popup.clone()).expect("it was just looked at");
        let address = route::popup_address(cx, self.tab, &asked.url).ok_or_else(pages::not_opened)?;
        let session = route::tab(cx, self.tab)?.session;
        let new = New { beside: Some(self.tab), ..New::of(cx, session, &address) };
        let from = Asked::now(cx, self.tab, Does::Looks)?;
        cx.wait(on::window(new.tab, self.clone()), Popup { opener: self.tab, ask: self.ask, opens: Some((from, new)) })
    }
}
/// `opens`: the page that asked for it, and the tab that the window has put the new one into.
#[derive(Debug, Clone, PartialEq)]
struct Popup {
    opener: TabId,
    ask: AskId,
    opens: Option<(Asked, New)>,
}
impl Step for Popup {
    type Came = PopupReply;
    type Reply = PopupReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<PopupReply, Refusal>) -> Outcome<PopupReply> {
        came?;
        if let Some(open) = cx.model[TabHost].open.change(&self.opener) {
            open.page.popup.take_if(|popup| popup.ask == self.ask);
        }
        let tab = self.opens.as_ref().map(|(_, new)| new.tab);
        if let Some((from, new)) = self.opens {
            // (what one page may open, the next one may not)
            from.counts(cx, None).map_err(|_| Refusal::new(ErrorCode::Gone, "The page that asked for it isn't there any more."))?;
            let page = Page::new(&new.address, cx.caller);
            new.opens(cx, page)?;
        }
        Ok(PopupReply { tab }.into())
    }
}

// ---- a terminal's links

impl Handle<TabHost> for TerminalOpenLink {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if self.tab.machine.is_none() && !matches!(cx.model[Sessions].tab(self.tab)?.kind, Kind::Shell | Kind::Agent) {
            return Err(Refusal::new(ErrorCode::WrongKind, format!("{} has no terminal.", self.tab)));
        }
        Ok(Target::ITSELF)
    }
    /// What a program on another machine printed never opens in a page of Deckhand's here: that could reach this machine's network. Nor does
    /// what Atlas's prints, which has no use for pages.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let url = self.url.as_str().trim();
        let has = |scheme: &str| url.get(..scheme.len()).is_some_and(|start| start.eq_ignore_ascii_case(scheme));
        let is_mail = has("mailto:");
        if !is_mail && !has("http://") && !has("https://") {
            return Err(Refusal::new(ErrorCode::PageNotAllowed, "A terminal's links open only with http, https and mailto."));
        }
        let url = if is_mail { WebAddress::new(url).expect("a part of one") } else { pages::typed(url)? };
        // (whoever printed it gives nobody's name to another program)
        let outside = if is_mail { url.clone() } else { WebAddress::new(pages::told(url.as_str())).expect("it is no longer") };
        let session = if self.tab.machine.is_none() { Some(cx.model[Sessions].tab(self.tab)?.session) } else { None };
        let session = session.filter(|session| cx.model[Sessions].session(*session).is_ok_and(|it| !it.is_atlas()));
        match session.filter(|_| !is_mail && self.outside != Some(true)) {
            Some(session) => {
                let new = New::of(cx, session, &url);
                cx.wait(new.asks(), Link { new, outside })
            }
            None => goes_outside(cx, outside),
        }
    }
}
fn goes_outside(cx: &mut Cx<'_>, url: WebAddress) -> Outcome<Done> {
    cx.wait(on::call(None, CallWhat::OpenOutside(OpenOutside { url })), Did)
}
#[derive(Debug, Clone, PartialEq)]
struct Link {
    new: New,
    /// For the user's own browser.
    outside: WebAddress,
}
impl Step for Link {
    type Came = TabReply;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<TabReply, Refusal>) -> Outcome<Done> {
        match came {
            // (a window that was built without a browser)
            Err(why) if why.code() == ErrorCode::Unsupported => goes_outside(cx, self.outside),
            Err(why) => Err(why),
            Ok(_) => {
                let page = Page::new(&self.new.address, &Caller::Core {});
                self.new.opens(cx, page)?;
                Ok(Done {}.into())
            }
        }
    }
}

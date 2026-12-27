//! Every browser tab of the window: which there are, what the core asks of them, which tab has a page, and what the engine reports.
//!
//! A page stays when the link to the core is lost, and is told of again on the next one ([`BrowserTabs::tell_again`]).

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deckhand_protocol::command::Command;
use deckhand_protocol::command::agents::{CommentAdd, CommentList, CommentListReply, CommentOn, CommentOnTab, CommentReply, ImageData};
use deckhand_protocol::command::desk::{Done, TabReply};
use deckhand_protocol::command::pages::{BrowserDownload, BrowserOpen, BrowserScreenshot, DownloadAction, Rect as Part, ScreenshotReply};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{CommentId, PaneId, SessionId, TabId};
use deckhand_protocol::json::Typed;
use deckhand_protocol::message::{Final, PageNews, PopupNews, TabCall, TabNews};
use deckhand_protocol::number::Count;
use deckhand_protocol::text::{FileArg, Line, Text, WebAddress};
use deckhand_shown::tabs::{BLANK, Key};
use deckhand_surfaces::{FrameRing, Polled, SurfaceError, SurfaceSlot};
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Task};

use crate::agent::{Doing, Picture, shots_busy};
use crate::engine::{BrowserId, Engine, NO_BROWSER, NoEngine, Report, StartOptions, built_in};
use crate::files::Places;
use crate::overlay::{Marker, Numbers};
use crate::page::{Answer, NO_CHANNEL, NOT_BUILT_IN, NOT_OPENED, NOT_STARTED, Page, WAITS, channel};
use crate::plan::{self, RING_SETTLE};
use crate::records::{By, PageIs, Who};
use crate::shot;
use crate::step::{Downloads, Effect, Step};
use crate::text;
use crate::view::BrowserView;

/// Screenshots being written at once, each with a copy of its frame.
const SHOTS_IN_FLIGHT: usize = 4;
/// So long a popup's browser waits for the tab that the core makes for it.
const POPUP_WAIT: Duration = Duration::from_secs(10);

/// The way to the core. All of it is called while the tabs are being updated: nothing here calls back.
pub trait PageLink {
    /// What a page is like now, or that it opened another one. `false`: there is no core to tell.
    fn reports(&self, news: TabNews) -> bool;
    /// What came of a [`BrowserTabs::call`], once.
    fn answers(&self, call: u64, answer: Final);
    /// The user's own command, in this tab if it was done in one. How it ended comes with the same number ([`BrowserTabs::ended`]).
    fn asks(&self, tab: Option<Key>, ask: u64, command: Command);
    /// The field that has the keyboard, as `view.focus` names it, or none of a page's any more.
    fn types(&self, widget: Option<&'static str>);
}

#[derive(Clone, Debug, Default)]
pub struct BrowserTabsOptions {
    /// Deckhand's data dir: the engine's profile is `browser/` in it.
    pub data_dir: PathBuf,
    pub home: PathBuf,
    /// Where downloads go.
    pub downloads_dir: PathBuf,
    /// Run without the engine, though it is built in: every tab says there is no browser.
    pub off: bool,
    /// Frames come by the CPU instead of shared textures.
    pub cpu_frames: bool,
    pub no_network: bool,
    /// Tests: `deckhand-test://web/NAME` serves this folder.
    pub test_pages: Option<PathBuf>,
}

pub enum BrowserTabsEvent {
    /// Told to the user.
    Toast(String),
    /// A marker was clicked: its comment is edited in the session's list.
    EditComment { tab: TabId, comment: CommentId },
    /// For the user's default browser.
    OpenUrl(String),
    /// A download, for its own app.
    OpenFile(PathBuf),
    /// ...or shown in the Finder.
    Reveal(PathBuf),
}

/// What the core was asked for, until it is over.
enum Asked {
    /// a command of the user's: only its failure is told
    Command,
    Comment {
        tab: Key,
        marker: Marker,
    },
    /// the comments of a session that nobody has sent yet
    Comments(SessionId),
}

/// A page that another one opened: its browser runs already, and the core has yet to make its tab. That is the next one to come in the
/// session with this address.
struct Popup {
    browser: BrowserId,
    channel: u64,
    slot: Option<SurfaceSlot>,
    watch: Option<Task<()>>,
    url: String,
    session: SessionId,
    /// the tab that opened it, and the agent's action that did
    opener: Key,
    act: Option<u64>,
    /// what it reported meanwhile
    reports: Vec<Report>,
    until: Instant,
}

/// The comments of a session, for the markers on its pages.
#[derive(Default)]
struct Comments {
    unsent: u32,
    /// they are others than when they were asked for
    stale: bool,
    numbers: Numbers,
}

/// A screenshot being written. It has its place among [`SHOTS_IN_FLIGHT`] until its worker is done,
/// called off or not.
struct Writing {
    job: u64,
    call: u64,
    tab: TabId,
    /// its call ended some other way: no file stays, and nobody is answered
    called_off: Arc<AtomicBool>,
}

pub struct BrowserTabs {
    link: Box<dyn PageLink>,
    options: BrowserTabsOptions,
    places: Places,
    engine: Rc<dyn Engine>,
    started: Option<bool>,
    pages: BTreeMap<TabId, Page>,
    views: HashMap<TabId, Entity<BrowserView>>,
    watches: HashMap<TabId, Task<()>>,
    popups: Vec<Popup>,
    comments: BTreeMap<SessionId, Comments>,
    downloads: Downloads,
    /// another layer of Deckhand's is over the panes
    covered: bool,
    effects: Vec<Effect>,
    asked: HashMap<u64, Asked>,
    next_ask: u64,
    /// the tab whose field has the keyboard, and what the core calls it
    typing: Option<(Key, &'static str)>,
    /// the one the core was told of: none of a tab the user does not see
    told_typing: Option<&'static str>,
    /// what this link's core has heard of each page
    told: HashMap<TabId, PageNews>,
    /// strictly increasing report number across this window's pages
    next_news: u64,
    writing: Vec<Writing>,
    next_job: u64,
    shots: HashMap<TabId, u64>,
    /// the nearest deadline, and its timer
    next: Option<Instant>,
    armed: Option<(Instant, Task<()>)>,
    _reports: Task<()>,
}

impl EventEmitter<BrowserTabsEvent> for BrowserTabs {}

impl BrowserTabs {
    pub fn new(link: impl PageLink + 'static, options: BrowserTabsOptions, cx: &mut Context<Self>) -> Self {
        let (engine, reports) = if options.off { (Rc::new(NoEngine) as Rc<dyn Engine>, async_channel::unbounded().1) } else { built_in() };
        Self::with_engine(link, options, engine, reports, cx)
    }

    pub(crate) fn with_engine(
        link: impl PageLink + 'static,
        options: BrowserTabsOptions,
        engine: Rc<dyn Engine>,
        reports: async_channel::Receiver<(BrowserId, Report)>,
        cx: &mut Context<Self>,
    ) -> Self {
        crate::view::bind_keys(cx);
        let data = options.data_dir.clone();
        cx.background_spawn(async move { shot::prune(&data, std::time::SystemTime::now()) }).detach();
        cx.on_app_quit(|tabs, _| {
            tabs.shutdown();
            async {}
        })
        .detach();
        let _reports = cx.spawn(async move |tabs, cx| {
            while let Ok(first) = reports.recv().await {
                let mut batch = vec![first];
                batch.extend(std::iter::from_fn(|| reports.try_recv().ok()));
                if tabs.update(cx, |tabs, cx| tabs.reported(batch, cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            link: Box::new(link),
            places: Places { home: options.home.clone(), data_dir: options.data_dir.clone() },
            options,
            engine,
            started: None,
            pages: BTreeMap::new(),
            views: HashMap::new(),
            watches: HashMap::new(),
            popups: Vec::new(),
            comments: BTreeMap::new(),
            downloads: Downloads::default(),
            covered: false,
            effects: Vec::new(),
            asked: HashMap::new(),
            typing: None,
            told_typing: None,
            next_ask: 0,
            told: HashMap::new(),
            next_news: 1,
            writing: Vec::new(),
            next_job: 0,
            shots: HashMap::new(),
            next: None,
            armed: None,
            _reports,
        }
    }

    /// Whether this build has a browser, and it is not switched off.
    pub fn available(&self) -> bool {
        self.engine.available()
    }

    pub fn view(&self, tab: TabId) -> Option<&Entity<BrowserView>> {
        self.views.get(&tab)
    }

    pub fn tab_ids(&self) -> impl Iterator<Item = TabId> + '_ {
        self.pages.keys().copied()
    }

    /// `None` too if another tab has its id now.
    pub(crate) fn page(&self, key: Key) -> Option<&Page> {
        self.pages.get(&key.tab).filter(|page| page.key == key)
    }

    #[cfg(any(test, feature = "test-hooks"))]
    pub(crate) fn page_of(&self, tab: TabId) -> Option<&Page> {
        self.pages.get(&tab)
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn script_pages(&mut self) -> impl Iterator<Item = &mut Page> {
        self.pages.values_mut()
    }

    #[cfg(feature = "test-hooks")]
    pub(crate) fn engine(&self) -> &dyn Engine {
        &*self.engine
    }

    pub(crate) fn places(&self) -> &Places {
        &self.places
    }

    #[cfg(test)]
    pub(crate) fn places_mut(&mut self) -> &mut Places {
        &mut self.places
    }

    /// A deadline is waited for.
    #[cfg(test)]
    pub(crate) fn is_armed(&self) -> bool {
        self.armed.is_some()
    }

    pub(crate) fn downloads(&self) -> &Downloads {
        &self.downloads
    }

    /// The user's number of each comment on the pages of a session.
    pub(crate) fn numbers(&self, session: SessionId) -> &Numbers {
        static NONE: Numbers = Numbers::new();
        self.comments.get(&session).map_or(&NONE, |comments| &comments.numbers)
    }

    // ---- the tabs ----

    /// A tab that the core has. Its page loads at this address when the tab is first shown, or when an agent needs it. If a page of
    /// the session has opened it, it runs already.
    pub fn comes(&mut self, key: Key, url: &str, is: PageIs, cx: &mut Context<Self>) {
        debug_assert!(!self.pages.contains_key(&key.tab), "the one before it was closed");
        let popup = self.popups.iter().position(|p| p.session == is.session && text::public(&p.url) == url);
        let (tabs, now) = (cx.entity(), cx.background_executor().now());
        self.views.insert(key.tab, cx.new(|cx| BrowserView::new(key, tabs, cx)));
        let mut page = Page::new(key, is, url.into(), now);
        page.lazy = true;
        if !self.engine.available() {
            page.message = NOT_BUILT_IN.into();
        }
        self.pages.insert(key.tab, page);
        if let Some(popup) = popup {
            self.adopt(key.tab, popup, cx);
        }
        cx.notify();
        self.turn(cx);
    }

    /// What its row says of it now.
    pub fn is(&mut self, key: Key, is: PageIs, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(&key.tab).filter(|page| page.key == key && page.is != is) else { return };
        if page.title.is_empty() {
            page.title.clone_from(&is.title);
        }
        page.is = is;
        self.turn(cx);
    }

    /// So many comments of the session wait to be sent.
    pub fn unsent(&mut self, session: SessionId, count: u32, cx: &mut Context<Self>) {
        let comments = self.comments.entry(session).or_default();
        if std::mem::replace(&mut comments.unsent, count) != count {
            comments.stale = true;
            self.turn(cx);
        }
    }

    pub fn close(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.page(key).is_none() {
            return;
        }
        let Some(mut page) = self.pages.remove(&key.tab) else { return };
        let (_, mut step) = self.split(cx);
        page.close(&mut step);
        self.watches.remove(&key.tab);
        self.shots.remove(&key.tab);
        self.told.remove(&key.tab);
        self.typing.take_if(|(tab, _)| *tab == key);
        self.tell_typing();
        self.refuse_popups(|popup| popup.opener == key, "the tab that opened it is closed");
        if let Some(view) = self.views.remove(&key.tab) {
            App::notify(cx, view.entity_id());
        }
        cx.notify();
        self.turn(cx);
    }

    /// Every page closes and the engine stops: the window is going. Blocks for 2 s at most.
    pub fn shutdown(&mut self) {
        self.call_off(|_| true);
        for page in self.pages.values_mut() {
            (page.browser, page.slot) = (None, None);
        }
        self.pages.clear();
        self.popups.clear();
        if self.started == Some(true) {
            self.engine.shutdown();
        }
        self.started = Some(false);
    }

    pub fn set_visible(&mut self, key: Key, visible: bool, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(&key.tab).filter(|p| p.key == key && p.visible != visible) else { return };
        page.visible = visible;
        if !visible {
            (page.keys_here, page.menu, page.menu_open) = (false, None, false);
            page.comment_move_away();
            if let Some(view) = self.views.get(&key.tab) {
                view.update(cx, |view, _| view.drop_menu());
            }
        }
        if let Some(view) = self.views.get(&key.tab) {
            App::notify(cx, view.entity_id());
        }
        self.tell_typing();
        self.turn(cx);
    }

    /// A dialog, a menu or another layer of Deckhand's is over the panes: no page gets input.
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.covered, covered) != covered {
            self.tell_typing();
            self.turn(cx);
        }
    }

    /// The link is lost. Nobody waits any more for what the core had this page do.
    pub fn work_ends(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.page(key).is_none() {
            return;
        }
        let before = self.effects.len();
        let (pages, mut step) = self.split(cx);
        if let Some(page) = pages.get_mut(&key.tab) {
            page.heard = false;
            page.end_agents(&mut step, ErrorCode::NoWindow, "The window has lost its core.");
        }
        let ended = self.effects.split_off(before);
        self.effects.extend(ended.into_iter().filter(|e| !matches!(e, Effect::Finish { .. } | Effect::CallOffShots { .. })));
        self.call_off(|w| w.tab == key.tab);
        self.turn(cx);
    }

    /// The core has heard nothing of this page on this link.
    pub fn tell_again(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(&key.tab).filter(|p| p.key == key) else { return };
        page.heard = true;
        self.told.remove(&key.tab);
        if self.typing.is_some_and(|(tab, _)| tab == key) {
            self.told_typing = None;
            self.tell_typing();
        }
        self.turn(cx);
    }

    // ---- what the core asks for ----

    /// It gets one answer, by this number. `who`: whoever asks, as the user knows them.
    pub fn call(&mut self, call: u64, asked: &TabCall, who: Who, cx: &mut Context<Self>) {
        match self.does(call, asked, &By::new(asked.by.clone(), who), cx) {
            Ok(None) => {}
            // (its answer first: what it set off follows)
            Ok(Some(answer)) => self.link.answers(call, answer),
            Err(why) => self.link.answers(call, why.into()),
        }
        self.turn(cx);
    }

    fn does(&mut self, call: u64, asked: &TabCall, by: &By, cx: &mut Context<Self>) -> Answer {
        // (a download outlives its tab)
        if let Command::BrowserDownload(it) = &asked.command {
            return self.download(it, cx);
        }
        let (pages, mut step) = self.split(cx);
        let page = pages.get_mut(&asked.tab).ok_or_else(|| Refusal::new(ErrorCode::Gone, "This browser tab isn't there any more."))?;
        match &asked.command {
            Command::BrowserOpen(it) => Self::open(page, &it.url, by, &step),
            command => page.command(command, by, call, &mut step),
        }
    }

    /// The tab was made for this. It can be on the screen, and load, before it is said.
    fn open(page: &mut Page, url: &WebAddress, by: &By, step: &Step) -> Answer {
        let url = text::normalize(url.as_str()).map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
        page.focus_address = url == BLANK && !by.is_agent();
        if page.browser.is_none() {
            (page.url, page.lazy) = (url, false);
        }
        if by.is_agent() {
            page.navigate_asked = Some(step.now); // its blank first document is no load
            page.agent.touch(by, Doing::Driving, step.now);
        }
        Ok(Some(Final::ok::<BrowserOpen>(&TabReply { tab: page.key.tab, session: page.is.session })))
    }

    fn download(&mut self, it: &BrowserDownload, cx: &mut Context<Self>) -> Answer {
        let no = |code, why: &str| Err(Refusal::new(code, why));
        if matches!(it.action, DownloadAction::Accept | DownloadAction::Refuse) {
            let (pages, mut step) = self.split(cx);
            let answer = pages.values_mut().find_map(|p| p.answer_download(it.download, it.action == DownloadAction::Accept, &mut step));
            return answer.unwrap_or_else(|| no(ErrorCode::Gone, "This download doesn't wait for an answer any more."));
        }
        let engine = self.engine.clone();
        let Some(d) = self.downloads.find(it.download) else { return no(ErrorCode::Gone, "This download isn't there any more.") };
        match it.action {
            DownloadAction::Open => match d.open_refusal() {
                Some(why) => return no(ErrorCode::NotNow, &why),
                None if !d.path.exists() => return no(ErrorCode::Gone, "The file is gone."),
                None => self.effects.push(Effect::OpenFile(d.path.clone())),
            },
            DownloadAction::Reveal if !d.path.exists() => return no(ErrorCode::Gone, "The file is gone."),
            DownloadAction::Reveal => self.effects.push(Effect::Reveal(d.path.clone())),
            DownloadAction::Cancel if d.state != crate::polish::DownloadState::Going => return no(ErrorCode::AlreadyDone, "This download is over."),
            DownloadAction::Cancel => engine.download_cancel(d.id),
            DownloadAction::Clear | DownloadAction::Accept | DownloadAction::Refuse => d.dismissed = true,
        }
        Ok(Some(Final::ok::<BrowserDownload>(&Done {})))
    }

    /// The folder where downloads go.
    pub(crate) fn show_downloads(&mut self, cx: &mut Context<Self>) {
        let _ = std::fs::create_dir_all(&self.options.downloads_dir);
        cx.emit(BrowserTabsEvent::Reveal(self.options.downloads_dir.clone()));
    }

    // ---- what the window asks of the core ----

    fn ask(&mut self, tab: Option<Key>, asked: Asked, command: Command) {
        self.next_ask += 1;
        self.asked.insert(self.next_ask, asked);
        self.link.asks(tab, self.next_ask, command);
    }

    /// A field of the tab's has the keyboard, or no more: that may be said after another one has it.
    pub(crate) fn typing(&mut self, key: Key, widget: &'static str, has: bool) {
        let field = (key, widget);
        if has {
            self.typing = Some(field);
        } else {
            self.typing.take_if(|now| *now == field);
        }
        self.tell_typing();
    }

    /// No field is blurred by a window that goes out of sight (nothing is drawn there), so what is seen counts too.
    fn tell_typing(&mut self) {
        let seen = |tab: &Key| !self.covered && self.page(*tab).is_some_and(|page| page.visible);
        let now = self.typing.filter(|(tab, _)| seen(tab)).map(|(_, widget)| widget);
        if std::mem::replace(&mut self.told_typing, now) != now {
            self.link.types(now);
        }
    }

    /// A command of the user's in this tab, through the core, whose record it may change. One in a tab that went is for nobody: its
    /// view can still be drawn, and its id be another's.
    pub(crate) fn user_command(&mut self, key: Key, command: Command) {
        if self.page(key).is_some() {
            self.ask(Some(key), Asked::Command, command);
        }
    }

    /// The comment bar's Add.
    pub(crate) fn add_comment(&mut self, key: Key, text: &str, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(&key.tab).filter(|page| page.key == key && page.overlay.draft.is_some()) else { return };
        let Some(text) = Some(text.trim()).filter(|text| !text.is_empty()) else { return };
        let text = match Text::new(text) {
            Ok(text) => text,
            Err(why) => return cx.emit(BrowserTabsEvent::Toast(why.to_string())), // (it can still be made shorter)
        };
        let Some(draft) = page.overlay.draft.take() else { return };
        let crop = draft.crop.map(|data| ImageData { mime: Line::cleaned("image/png"), data });
        let on = CommentOn::Tab(CommentOnTab { tab: key.tab, what: Line::cleaned(&draft.pick.what()), crop });
        self.ask(Some(key), Asked::Comment { tab: key, marker: draft.pick.marker() }, CommentAdd { on, text, session: None }.into());
        self.turn(cx);
    }

    /// A session's comments are asked for when they are others, as long as one of its pages has a marker.
    fn ask_comments(&mut self) {
        let marked = |session: &SessionId| self.pages.values().any(|p| p.is.session == *session && p.overlay.has_markers());
        let ask: Vec<SessionId> = self.comments.iter().filter(|(session, it)| it.stale && marked(session)).map(|(session, _)| *session).collect();
        for session in ask {
            if let Some(comments) = self.comments.get_mut(&session) {
                comments.stale = false;
            }
            self.ask(None, Asked::Comments(session), CommentList { session: Some(session), tab: None }.into());
        }
    }

    /// How a command of [`PageLink::asks`] ended: with this reply, if it still has one. `Err`: why it wasn't done.
    pub fn ended(&mut self, ask: u64, end: Result<Option<Typed>, String>, cx: &mut Context<Self>) {
        match (self.asked.remove(&ask), end) {
            (None, _) | (Some(Asked::Command), Ok(_)) | (Some(Asked::Comments(_)), Err(_)) => {}
            (Some(Asked::Command | Asked::Comment { .. }), Err(why)) => self.effects.push(Effect::Toast(why)),
            (Some(Asked::Comment { tab, marker }), Ok(reply)) => {
                let made = reply.and_then(|reply| reply.read::<CommentReply>().ok());
                if let Some((page, made)) = self.pages.get_mut(&tab.tab).filter(|page| page.key == tab).zip(made) {
                    page.overlay.mark(made.comment, marker);
                    self.comments.entry(page.is.session).or_default().stale = true;
                }
            }
            (Some(Asked::Comments(session)), Ok(reply)) => {
                if let Some(list) = reply.and_then(|reply| reply.read::<CommentListReply>().ok()) {
                    let numbers: Numbers = list.comments.iter().filter(|c| !c.resolved).map(|c| (c.comment, c.number)).collect();
                    self.pages.values_mut().filter(|p| p.is.session == session).for_each(|p| p.overlay.keep_markers(&numbers));
                    self.comments.entry(session).or_default().numbers = numbers;
                }
            }
        }
        self.turn(cx);
    }

    // ---- pages that a page opens ----

    /// The core made the popup's tab: it has its browser already.
    fn adopt(&mut self, tab: TabId, popup: usize, cx: &mut Context<Self>) {
        let popup = self.popups.remove(popup);
        let (pages, mut step) = self.split(cx);
        let opener = pages.get_mut(&popup.opener.tab).filter(|p| p.key == popup.opener);
        if let Some(act) = opener.and_then(|p| p.acts.iter_mut().find(|a| Some(a.id) == popup.act)) {
            act.popup = Some(tab);
        }
        let Some(page) = pages.get_mut(&tab) else { return };
        (page.channel, page.slot) = (popup.channel, popup.slot);
        page.url = popup.url;
        page.adopt(popup.browser, step.now);
        for report in popup.reports {
            page.reported(report, &mut step);
        }
        self.watches.extend(popup.watch.map(|watch| (tab, watch)));
    }

    fn popup(&mut self, opener: BrowserId, browser: BrowserId, channel: u64, url: String, background: bool, cx: &mut Context<Self>) {
        let refused = |why: &str| {
            eprintln!("[browser] popup refused: {why} ({})", text::redacted(&url));
            self.engine.close(browser);
        };
        let ring = self.ring(channel, cx);
        let Some(page) = self.pages.values().find(|p| p.browser == Some(opener)) else { return refused("its tab is gone") };
        let Ok((slot, watch)) = ring else { return refused("no frame channel is left") };
        // an agent's opens behind, in the agent's own pane: an agent never changes what the user sees
        let act = page.acts.front();
        let pane: Option<PaneId> = act.and_then(|act| act.by.who.pane);
        let news = PopupNews { opener: page.key.tab, url: text::public(&url), background: Some(background || act.is_some()), pane };
        if !self.link.reports(TabNews::Popup(news)) {
            refused("there is no core to make its tab");
            return self.effects.push(Effect::Toast("A popup could not open: Deckhand is not connected to its core".into()));
        }
        let (session, opener, act) = (page.is.session, page.key, act.map(|act| act.id));
        self.engine.set_ring(channel, slot.clone());
        self.engine.invalidate(browser);
        let until = cx.background_executor().now() + POPUP_WAIT;
        self.popups.push(Popup { browser, channel, slot, watch, url, session, opener, act, reports: Vec::new(), until });
    }

    /// Those for which no tab came.
    fn drop_popups(&mut self, cx: &App) {
        let now = cx.background_executor().now();
        self.refuse_popups(|popup| popup.until <= now, "no tab was made for it");
        if let Some(until) = self.popups.iter().map(|popup| popup.until).min() {
            self.split(cx).1.due(until);
        }
    }

    fn refuse_popups(&mut self, which: impl Fn(&Popup) -> bool, why: &str) {
        for popup in self.popups.extract_if(.., |popup| which(popup)) {
            eprintln!("[browser] popup refused: {why}");
            self.engine.set_ring(popup.channel, None);
            self.engine.close(popup.browser);
        }
    }

    // ---- the engine ----

    fn reported(&mut self, batch: Vec<(BrowserId, Report)>, cx: &mut Context<Self>) {
        let mut turn = false;
        for (id, report) in batch {
            if let Report::Popup { popup, channel, url, background } = report {
                self.popup(id, popup, channel, url, background, cx);
                turn = true;
                continue;
            }
            if let Report::Download { id, state, received, total, path, quarantined } = report {
                turn |= self.downloads.update(id, state, received, total, &path, quarantined);
                continue;
            }
            if let Some(popup) = self.popups.iter_mut().find(|p| p.browser == id) {
                popup.reports.push(report);
                continue;
            }
            let (pages, mut step) = self.split(cx);
            let page = pages.values_mut().find(|p| match &report {
                Report::RingLater { channel, .. } if id == NO_BROWSER => p.browser.is_some() && p.channel == *channel,
                _ => p.browser == Some(id),
            });
            if let Some(page) = page {
                turn |= page.reported(report, &mut step);
            }
        }
        if turn || !self.effects.is_empty() {
            self.turn(cx);
        }
    }

    /// A frame channel, and the task that takes its frames. No slot: this engine paints none.
    #[allow(clippy::type_complexity)]
    fn ring(&self, channel: u64, cx: &mut Context<Self>) -> Result<(Option<SurfaceSlot>, Option<Task<()>>), SurfaceError> {
        if !self.engine.paints() {
            return Ok((None, None));
        }
        let slot = SurfaceSlot::new(FrameRing::local(channel, cx)?);
        let watch = slot.watch(cx, move |tabs: &mut Self, polled, cx| tabs.arrived(channel, polled, cx));
        Ok((Some(slot), Some(watch)))
    }

    fn arrived(&mut self, channel: u64, polled: Polled, cx: &mut Context<Self>) {
        let Some(page) = self.pages.values_mut().find(|p| p.channel == channel && p.slot.is_some()) else { return };
        if !polled.frame {
            return;
        }
        let Some(slot) = &page.slot else { return };
        if page.visible {
            if let Some(view) = self.views.get(&page.key.tab) {
                App::notify(cx, view.entity_id());
            }
        } else if page.agent.awaits_frame() {
            slot.ring_mut().present_hidden();
        } else {
            slot.ring_mut().discard();
        }
        if page.agent.awaits_frame() {
            self.turn(cx);
        }
    }

    /// Which tabs have a page: opened, unloaded, or told to wait. True: one opened.
    fn plan(&mut self, cx: &mut Context<Self>) -> bool {
        let (pages, step) = self.split(cx);
        let (ids, infos): (Vec<TabId>, Vec<_>) = pages.values().filter_map(|p| Some((p.key.tab, p.info(&step)?))).unzip();
        if !infos.iter().any(|i| i.wants) || !self.engine.available() {
            return false;
        }
        // the first page starts the engine, once a window has drawn: it needs its GPU
        if self.started.is_none() {
            if self.engine.paints() && deckhand_surfaces::frame_service(cx) == Err(SurfaceError::NoRenderer) {
                let (_, mut step) = self.split(cx);
                step.due(step.now + RING_SETTLE);
                return false;
            }
            let options = StartOptions {
                root: self.options.data_dir.join("browser"),
                shared_texture: !self.options.cpu_frames,
                no_network: self.options.no_network,
                test_pages: self.options.test_pages.clone(),
            };
            let started = self.engine.start(&options);
            if let Err(why) = &started {
                eprintln!("[browser] {why}");
            }
            self.started = Some(started.is_ok());
        }
        if self.started != Some(true) {
            for (id, _) in ids.iter().zip(&infos).filter(|(_, i)| i.wants) {
                if let Some(page) = self.pages.get_mut(id) {
                    (page.waiting, page.message) = (false, NOT_STARTED.into());
                }
            }
            return false;
        }
        // (a page that is closing gives its place in a moment: no second page goes for it)
        let plan = plan::pages(&infos, self.engine.free(true));
        for i in plan.unload {
            let (pages, mut step) = self.split(cx);
            if let Some(page) = pages.get_mut(&ids[i]) {
                eprintln!("[browser] {} unloaded (its page loads again when shown)", page.key.tab);
                page.unload(&mut step);
            }
            self.watches.remove(&ids[i]);
        }
        for i in plan.wait {
            if let Some(page) = self.pages.get_mut(&ids[i]) {
                (page.waiting, page.message) = (true, WAITS.into());
            }
        }
        let opens = !plan.load.is_empty();
        for i in plan.load {
            self.load(ids[i], cx);
        }
        opens
    }

    fn load(&mut self, tab: TabId, cx: &mut Context<Self>) {
        // its own channel from now on, also if it came as a popup
        let channel = channel(tab);
        let ring = self.ring(channel, cx);
        let (pages, mut step) = self.split(cx);
        let Some(page) = pages.get_mut(&tab) else { return };
        let Ok((slot, watch)) = ring else {
            (page.waiting, page.message) = (false, NO_CHANNEL.into());
            return;
        };
        (page.channel, page.slot) = (channel, slot.clone());
        step.engine.set_ring(channel, slot);
        if page.open(&mut step).is_none() {
            step.engine.set_ring(channel, None);
            page.slot = None;
            // no place yet (one is still closing): it waits, and is looked at again; else it failed
            page.waiting = step.engine.free(false) == 0;
            page.message = if page.waiting { WAITS } else { NOT_OPENED }.into();
            if page.waiting {
                step.due(step.now + RING_SETTLE);
            }
            return;
        }
        match watch {
            Some(watch) => drop(self.watches.insert(tab, watch)),
            None => drop(self.watches.remove(&tab)),
        }
    }

    // ---- a turn ----

    fn split<'a>(&'a mut self, cx: &App) -> (&'a mut BTreeMap<TabId, Page>, Step<'a>) {
        let step = Step {
            engine: &*self.engine,
            now: cx.background_executor().now(),
            effects: &mut self.effects,
            next: &mut self.next,
            downloads: &mut self.downloads,
            places: &self.places,
            downloads_dir: &self.options.downloads_dir,
            covered: self.covered,
            pictures: SHOTS_IN_FLIGHT.saturating_sub(self.writing.len() + self.pages.values().map(|p| p.agent.pictures()).sum::<usize>()),
        };
        (&mut self.pages, step)
    }

    /// Runs `f` on a tab's page. The caller takes a [`Self::turn`] after anything that may need one.
    pub(crate) fn with<R>(&mut self, key: Key, cx: &App, f: impl FnOnce(&mut Page, &mut Step) -> R) -> Option<R> {
        let (pages, mut step) = self.split(cx);
        pages.get_mut(&key.tab).filter(|page| page.key == key).map(|page| f(page, &mut step))
    }

    /// Every deadline that passed, everything that changed. Nothing polls: this runs when
    /// something arrived, and when the nearest deadline is there.
    pub(crate) fn turn(&mut self, cx: &mut Context<Self>) {
        self.next = None;
        let now = cx.background_executor().now();
        for page in self.pages.values_mut().filter(|p| p.visible) {
            page.shown = now;
            page.lazy = false;
        }
        self.step_pages(cx);
        if self.plan(cx) {
            self.step_pages(cx); // the pages that just opened
        }
        self.drop_popups(cx);
        for effect in std::mem::take(&mut self.effects) {
            self.carry_out(effect, cx);
        }
        self.tell_news(cx);
        self.ask_comments();
        for (tab, view) in &self.views {
            if self.pages.get(tab).is_some_and(|p| p.visible) {
                App::notify(cx, view.entity_id());
            }
        }
        self.arm(cx);
    }

    fn step_pages(&mut self, cx: &App) {
        let (pages, mut step) = self.split(cx);
        for page in pages.values_mut() {
            page.step(&mut step);
        }
    }

    fn arm(&mut self, cx: &mut Context<Self>) {
        let Some(at) = self.next else {
            self.armed = None;
            return;
        };
        if self.armed.as_ref().is_some_and(|(armed, _)| *armed == at) {
            return;
        }
        let timer = cx.background_executor().timer(at.saturating_duration_since(cx.background_executor().now()));
        let task = cx.spawn(async move |tabs, cx| {
            timer.await;
            let _ = tabs.update(cx, |tabs, cx| {
                // (this very task is dropped by the next one)
                let done = tabs.armed.take();
                tabs.turn(cx);
                drop(done);
            });
        });
        self.armed = Some((at, task));
    }

    fn carry_out(&mut self, effect: Effect, cx: &mut Context<Self>) {
        match effect {
            Effect::Finish { call, answer } => self.link.answers(call, answer),
            Effect::Shot { call, tab, picture } => self.write_shot(call, tab, picture, cx),
            Effect::CallOffShots { tab, why } => {
                for call in self.call_off(|w| w.tab == tab) {
                    self.link.answers(call, why.clone().into());
                }
            }
            Effect::Toast(text) => cx.emit(BrowserTabsEvent::Toast(text)),
            Effect::OpenUrl(url) => cx.emit(BrowserTabsEvent::OpenUrl(url)),
            Effect::OpenFile(path) => cx.emit(BrowserTabsEvent::OpenFile(path)),
            Effect::Reveal(path) => cx.emit(BrowserTabsEvent::Reveal(path)),
            Effect::Draft(tab) => self.crop(tab),
        }
    }

    /// What is another than the core heard last.
    fn tell_news(&mut self, cx: &App) {
        let (pages, step) = self.split(cx);
        let news: Vec<PageNews> = pages.values().filter(|page| page.heard).map(|page| page.news(&step)).collect();
        for mut news in news {
            let changed = self.told.get(&news.tab).is_none_or(|was| was.document != news.document || was.title != news.title || was.page != news.page);
            if changed {
                news.number = Count::default().plus(self.next_news);
                if self.link.reports(TabNews::Page(news.clone())) {
                    self.next_news += 1;
                    self.told.insert(news.tab, news);
                }
            }
        }
    }

    // ---- pictures ----

    fn write_shot(&mut self, call: u64, tab: TabId, picture: Picture, cx: &mut Context<Self>) {
        if self.writing.len() >= SHOTS_IN_FLIGHT {
            return self.link.answers(call, shots_busy().into());
        }
        let n = self.shots.entry(tab).or_default();
        *n += 1;
        self.next_job += 1;
        let Picture { pixels, area, scale, on_screen } = picture;
        let [.., w, h] = area;
        let (n, job, dir, called_off) = (*n, self.next_job, shot::shots_dir(&self.options.data_dir), Arc::new(AtomicBool::new(false)));
        self.writing.push(Writing { job, call, tab, called_off: called_off.clone() });
        debug_assert!(self.writing.len() <= SHOTS_IN_FLIGHT);
        let written = cx.background_spawn(async move { shot::write_shot(&dir, tab, n, pixels, (w, h), &called_off) });
        cx.spawn(async move |tabs, cx| {
            let written = written.await;
            let answered = tabs.update(cx, |tabs, _| {
                let done_with = tabs.writing.extract_if(.., |w| w.job == job).next()?;
                if done_with.called_off.load(Ordering::SeqCst) {
                    return None;
                }
                let not_written = |e: &std::io::Error| {
                    let code = if e.kind() == std::io::ErrorKind::StorageFull { ErrorCode::DiskFull } else { ErrorCode::NoAccess };
                    Refusal::new(code, format!("The screenshot could not be written: {e}"))
                };
                let answer = match &written {
                    Ok(Some((path, bytes))) => match path.to_str().and_then(|path| FileArg::new(path).ok()) {
                        Some(path) => {
                            let [x, y, width, height] = area.map(|px| f64::from(px) / f64::from(scale));
                            let (rect, bytes) = (Part { x, y, w: width, h: height }, Count::default().plus(*bytes as u64));
                            Final::ok::<BrowserScreenshot>(&ScreenshotReply { path, width: w, height: h, bytes, scale: scale.into(), rect, on_screen })
                        }
                        None => not_written(&std::io::Error::other("its path isn't a text")).into(),
                    },
                    Ok(None) => return None,
                    Err(e) => not_written(e).into(),
                };
                tabs.link.answers(call, answer);
                Some(())
            });
            if !matches!(answered, Ok(Some(())))
                && let Ok(Some((path, _))) = written
            {
                let _ = std::fs::remove_file(path); // nobody reads it
            }
        })
        .detach();
    }

    /// These screenshots are not to be. The calls nobody has answered yet.
    fn call_off(&self, which: impl Fn(&Writing) -> bool) -> Vec<u64> {
        self.writing.iter().filter(|w| which(w) && !w.called_off.swap(true, Ordering::SeqCst)).map(|w| w.call).collect()
    }

    /// Screenshots whose worker is not done.
    #[cfg(test)]
    pub(crate) fn writing(&self) -> usize {
        self.writing.len()
    }

    /// The picture of what was picked, from the frame on screen at the click.
    fn crop(&mut self, tab: TabId) {
        let Some(page) = self.pages.get_mut(&tab) else { return };
        let (scale, zoom) = (page.view.1, page.zoom());
        let (Some(draft), Some(slot)) = (&mut page.overlay.draft, &page.slot) else { return };
        let ring = slot.ring();
        let area = ring.newest().and_then(|f| shot::frame_rect(Some(shot::with_margin(draft.pick.at.map(|v| v * zoom))), scale, (f.width, f.height)));
        let Some((pixels, [.., w, h])) = area.and_then(|area| Some((ring.read(area)?, area))) else { return };
        match shot::crop(pixels, (w, h)) {
            Ok(picture) => draft.crop = Some(picture),
            Err(e) => eprintln!("[browser] a comment's picture could not be made: {e}"),
        }
    }
}

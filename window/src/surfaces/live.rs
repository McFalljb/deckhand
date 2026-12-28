//! The tabs that live in the window, by the core's views: a terminal is only shown here, a browser tab's page and an app tab's program
//! are this window's own. Which there are, and what has to be done for them, [`deckhand_shown::tabs`] works out of each step of the
//! views and of where the panels have them. This does it, and carries what they say to the core and back.

#[cfg(unix)]
use std::cell::{OnceCell, RefCell};
#[cfg(unix)]
use std::collections::BTreeMap;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;

use async_channel::Sender;
use deckhand_app_tab::{AppLink, AppTabEvent, AppTabs, AppTabsOptions, Launch};
#[cfg(unix)]
use deckhand_browser::Who;
use deckhand_browser::{BrowserTabs, BrowserTabsEvent, BrowserTabsOptions, PageIs, PageLink};
use deckhand_kit::KitThemeExt as _;
#[cfg(unix)]
use deckhand_protocol::caller::Caller;
use deckhand_protocol::command::Command;
use deckhand_protocol::command::automation::{PluginAction, PluginState};
#[cfg(unix)]
use deckhand_protocol::command::desk::{Done, TerminalCopySelection};
use deckhand_protocol::command::desk::TerminalOpenLink;
use deckhand_protocol::command::files::{DocGoto, FileRevealOutside, FileShow, FileShowReply};
#[cfg(unix)]
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{PaneId, PluginId, SessionId, TabId};
use deckhand_protocol::json::Typed;
#[cfg(unix)]
use deckhand_protocol::message::{CallWhat, TabCall, TabReportMessage};
use deckhand_protocol::message::{AppNews, AppStarts, CoreMessage, Final, TabNews, ToApp};
use deckhand_protocol::number::Positive;
use deckhand_protocol::settings::Setting;
use deckhand_protocol::text::{FileArg, Heading, Line, WebAddress};
use deckhand_protocol::view::{PaneNode, SessionRow, TabRow, TabShows, Views};
use deckhand_session::InTerminal;
#[cfg(unix)]
use deckhand_session::{Called, Session, Tell};
use deckhand_shown::tabs::{Comes, Does, Key, Kind, Tabs};
use deckhand_shown::{CoreIs, Moved, Step};
#[cfg(unix)]
use deckhand_terminal::grid::Metrics;
use deckhand_terminal::{LinkPattern, LinkTarget, Outgoing, TermFont, TermPalette, TerminalEvent, TerminalOptions, TerminalView, link_label};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, ClipboardItem, Context, DismissEvent, Entity, FocusHandle, Focusable as _, Modifiers, Pixels, Point, Subscription, Window, px};
use serde_json::json;

use super::{NOT_YET, Surfaces, SurfacesEvent};
use crate::closed_tabs::{self, Closed, ClosedTabs};
use crate::commands::command;
use crate::term_find::TermFind;

/// Of a link's address, at the top of its menu.
const LINK_MENU_MAX: usize = 56;

// ---- the way to the core ----

/// Everything here says what it has to say by this, also in the middle of an update of its own.
pub(super) struct ToCore {
    #[cfg(unix)]
    session: OnceCell<Rc<RefCell<Session>>>,
    /// What the core asked for over this link and has no answer to, by a number of this window's.
    #[cfg(unix)]
    calls: RefCell<BTreeMap<u64, Called>>,
    #[cfg(unix)]
    last_call: std::cell::Cell<u64>,
    /// The user's own commands go out as the window's others do, once whatever runs now is done. If the tab that one is for went by then,
    /// it doesn't.
    events: Sender<(Option<Key>, SurfacesEvent)>,
}

/// Who hears how a command of the user's ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Whose {
    /// A click on something here: only that it wasn't done is said.
    Click,
    /// An app tab's own, by its number.
    App(Key, u64),
    /// The browser tabs' own, by theirs.
    Page(u64),
    /// It shows a file, whose tab then goes to this place.
    Place(Key, Positive, Positive),
    Nobody,
}

impl ToCore {
    #[cfg(unix)]
    fn session<T>(&self, says: impl FnOnce(&mut Session) -> T) -> Option<T> {
        self.session.get().map(|session| says(&mut session.borrow_mut()))
    }
    #[cfg(unix)]
    fn tells(&self, what: Tell) -> bool {
        self.session(|session| session.tell(what)).unwrap_or(false)
    }
    fn reports(&self, what: TabNews) -> bool {
        #[cfg(unix)]
        {
            self.tells(Tell::Report(TabReportMessage { what }))
        }
        #[cfg(not(unix))]
        {
            let _ = what;
            false
        }
    }
    fn asks(&self, tab: Option<Key>, whose: Whose, command: impl Into<Command>) {
        _ = self.events.try_send((tab, SurfacesEvent::Asks(whose, Box::new(command.into()))));
    }
    #[cfg(unix)]
    fn is_asked(&self, called: Called) -> u64 {
        let call = self.last_call.get() + 1;
        self.last_call.set(call);
        self.calls.borrow_mut().insert(call, called);
        call
    }
    /// Of a call from the link before nobody hears.
    fn answers(&self, call: u64, answer: Final) {
        #[cfg(unix)]
        if let Some(called) = self.calls.borrow_mut().remove(&call) {
            self.session(|session| session.answer(called, answer));
        }
        #[cfg(not(unix))]
        let _ = (call, answer);
    }
    fn of_terminal(&self, tab: TabId, what: Outgoing) {
        #[cfg(unix)]
        self.session(|session| match what {
            Outgoing::Attach => session.attach(tab),
            Outgoing::Detach => session.detach(tab),
            Outgoing::Types { by_itself, bytes } => {
                if !session.types(&tab, by_itself, &bytes) && !by_itself {
                    _ = self.events.try_send((None, SurfacesEvent::NotTyped));
                }
            }
            Outgoing::Focus(gained) => session.focus(&tab, gained),
            Outgoing::Fits(grid) => session.fits(&tab, grid),
        });
        #[cfg(not(unix))]
        let _ = (tab, what);
    }
}

struct Way(Rc<ToCore>);

impl AppLink for Way {
    fn starts(&self, what: AppStarts) -> bool {
        #[cfg(unix)]
        {
            self.0.tells(Tell::AppStarts(what))
        }
        #[cfg(not(unix))]
        {
            let _ = what;
            false
        }
    }
    fn line(&self, line: ToApp) -> bool {
        #[cfg(unix)]
        {
            self.0.tells(Tell::App(line))
        }
        #[cfg(not(unix))]
        {
            let _ = line;
            false
        }
    }
    fn reports(&self, news: AppNews) -> bool {
        self.0.reports(TabNews::App(news))
    }
    fn answers(&self, call: u64, answer: Final) {
        self.0.answers(call, answer);
    }
    fn asks(&self, tab: Key, ask: u64, command: Command) {
        self.0.asks(Some(tab), Whose::App(tab, ask), command);
    }
}

impl PageLink for Way {
    fn reports(&self, news: TabNews) -> bool {
        self.0.reports(news)
    }
    fn answers(&self, call: u64, answer: Final) {
        self.0.answers(call, answer);
    }
    fn asks(&self, tab: Option<Key>, ask: u64, command: Command) {
        self.0.asks(tab, Whose::Page(ask), command);
    }
    fn types(&self, widget: Option<&'static str>) {
        _ = self.0.events.try_send((None, SurfacesEvent::Types(widget)));
    }
}

// ---- the tabs ----

/// One of a running plugin's `[[link_handlers]]`.
struct LinkHandler {
    plugin: PluginId,
    pattern: LinkPattern,
    opens: Opens,
}
enum Opens {
    Action(Box<PluginAction>),
    /// By its id among the plugin's panes.
    Pane(Line),
}

/// The menu of a link in this terminal, and where it is in the window.
struct LinkMenu {
    tab: TabId,
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
}

pub(super) struct Live {
    tabs: Tabs,
    to_core: Rc<ToCore>,
    /// What the core shows of the sessions, their tabs and panes, and how the user has them.
    views: Views,
    /// Whose link was live last.
    core: Option<CoreIs>,
    pub apps: Entity<AppTabs>,
    app_events: HashMap<TabId, Subscription>,
    pub browsers: Entity<BrowserTabs>,
    pub terminals: HashMap<TabId, Entity<TerminalView>>,
    terminal: TerminalOptions,
    /// The find bars that are open.
    finds: HashMap<TabId, Entity<TermFind>>,
    link_menu: Option<LinkMenu>,
    /// In the order they are tried.
    link_handlers: Vec<LinkHandler>,
    closed: ClosedTabs,
    /// Something is over the panes.
    covered: bool,
    _events: Subscription,
}

impl Live {
    pub fn new(apps: AppTabsOptions, browser: BrowserTabsOptions, terminal: TerminalOptions, cx: &mut Context<Surfaces>) -> Self {
        let (events, heard) = async_channel::unbounded::<(Option<Key>, SurfacesEvent)>();
        cx.spawn(async move |this, cx| {
            while let Ok((tab, event)) = heard.recv().await {
                let said = this.update(cx, |this: &mut Surfaces, cx| match event {
                    // (another tab can have its number, and nobody is left to hear of this)
                    SurfacesEvent::Asks(whose, _) if tab.is_some_and(|tab| !this.live.tabs.is_there(tab)) => this.ended(whose, Ok(None), cx),
                    event => cx.emit(event),
                });
                if said.is_err() {
                    return;
                }
            }
        })
        .detach();
        let to_core = Rc::new(ToCore {
            #[cfg(unix)]
            session: OnceCell::new(),
            #[cfg(unix)]
            calls: RefCell::default(),
            #[cfg(unix)]
            last_call: 0.into(),
            events,
        });
        let apps = cx.new(|cx| AppTabs::new(Way(to_core.clone()), apps, cx));
        let browsers = cx.new(|cx| BrowserTabs::new(Way(to_core.clone()), browser, cx));
        let _events = cx.subscribe(&browsers, |_, _, event, cx| {
            cx.emit(match event {
                BrowserTabsEvent::Toast(text) => SurfacesEvent::Toast(text.clone()),
                BrowserTabsEvent::EditComment { tab, comment } => SurfacesEvent::EditComment { tab: *tab, comment: *comment },
                BrowserTabsEvent::OpenUrl(url) => SurfacesEvent::OpenUrl(url.clone()),
                BrowserTabsEvent::OpenFile(path) => SurfacesEvent::OpenFile(path.clone()),
                BrowserTabsEvent::Reveal(path) => SurfacesEvent::Reveal(path.clone()),
            });
        });
        Self {
            tabs: Tabs::default(),
            to_core,
            views: Views::default(),
            core: None,
            apps,
            app_events: HashMap::new(),
            browsers,
            terminals: HashMap::new(),
            terminal,
            finds: HashMap::new(),
            link_menu: None,
            link_handlers: vec![],
            closed: ClosedTabs::default(),
            covered: false,
            _events,
        }
    }

    fn row(&self, tab: TabId) -> Option<&TabRow> {
        self.views.tabs.as_ref()?.0.get(&tab)
    }
    fn session(&self, session: SessionId) -> Option<&SessionRow> {
        self.views.sessions.as_ref()?.0.get(&session)
    }
    fn pane_of(&self, row: &TabRow) -> Option<PaneId> {
        let panes = self.views.panes.as_ref()?.0.get(&row.session)?;
        let mut nodes = panes.main.nodes.iter().chain(panes.files.iter().flat_map(|files| &files.nodes));
        nodes.find_map(|node| if let PaneNode::Pane(leaf) = node { leaf.tabs.contains(&row.tab).then_some(leaf.pane) } else { None })
    }
    fn is_atlas(&self, session: SessionId) -> bool {
        self.views.atlas.as_ref().is_some_and(|atlas| atlas.session == Some(session))
    }

    fn keep(&mut self, moved: &Moved, now: &Views) {
        macro_rules! keep {
            ($($view:ident)*) => { $( if has_moved(moved, |it| it.$view.is_some()) { self.views.$view.clone_from(&now.$view); } )* };
        }
        keep!(desk sessions tabs panes settings atlas);
    }

    /// The plugin that a link is for: the first handler it matches has it.
    fn plugin_for(&self, link: &str, session: Option<SessionId>) -> Option<Result<PluginAction, (PluginId, Line)>> {
        let handler = self.link_handlers.iter().find(|handler| handler.pattern.is_in(link))?;
        Some(match &handler.opens {
            Opens::Action(call) => Ok(PluginAction { session, ..PluginAction::clone(call) }),
            Opens::Pane(pane) => Err((handler.plugin.clone(), pane.clone())),
        })
    }
}

fn has_moved(moved: &Moved, is: fn(&deckhand_protocol::view::ViewsDelta) -> bool) -> bool {
    match moved {
        Moved::Whole => true,
        Moved::Part(moved) => is(moved),
    }
}

/// What the plugins that run here are for among links, as the user approved it.
fn link_handlers(views: &Views) -> Vec<LinkHandler> {
    let here = views.plugins.iter().flat_map(|plugins| plugins.0.values()).map(|plugin| &plugin.about);
    let running = here.filter(|plugin| plugin.plugin.machine.is_none() && plugin.state == PluginState::Running);
    let mut handlers = vec![];
    for (plugin, adds) in running.filter_map(|plugin| Some((plugin, plugin.adds.as_ref()?))) {
        for handler in &adds.link_handlers {
            let pane = || handler.pane.as_ref().filter(|pane| adds.panes.iter().any(|there| there.id == **pane));
            let opens = match &handler.action {
                Some(action) if !action.as_str().is_empty() => Some(Opens::Action(Box::new(PluginAction {
                    plugin: plugin.plugin.clone(),
                    generation: plugin.generation,
                    package: plugin.package,
                    action: action.clone(),
                    args: None,
                    session: None,
                }))),
                _ => pane().cloned().map(Opens::Pane),
            };
            // (one that this window can't read is for no link)
            if let (Some(pattern), Some(opens)) = (Some(handler.pattern.as_str()).filter(|it| !it.is_empty()).and_then(LinkPattern::new), opens) {
                handlers.push(LinkHandler { plugin: plugin.plugin.clone(), pattern, opens });
            }
        }
    }
    handlers
}

fn launch(row: &TabRow) -> Option<Launch> {
    let TabShows::App(app) = &row.shows else { return None };
    let folder = app.folder.as_ref().map(|folder| PathBuf::from(folder.as_str()));
    Some(Launch { session: row.session, title: row.title.to_string(), argv: app.argv.clone(), folder, by_agent: row.opened_by.is_some() })
}
fn page_is(row: &TabRow, views: &Views) -> PageIs {
    let name = |plugin: &PluginId| views.plugins.as_ref().and_then(|plugins| Some(plugins.0.get(plugin)?.about.name.to_string())).unwrap_or_else(|| plugin.local.to_string());
    PageIs { session: row.session, title: row.title.to_string(), opened_by: row.opened_by_plugin.as_ref().map(name).unwrap_or_default() }
}

/// What opens the tab again, once it is closed; in this session, or in whichever it goes to by itself. `None`: nothing does.
fn reopens(row: &TabRow, session: Option<SessionId>, views: &Views) -> Option<Command> {
    Some(command(match &row.shows {
        TabShows::Shell(it) => json!({ "type": "shell.open", "session": session, "folder": it.folder }),
        TabShows::Browser(it) => return closed_tabs::page(&it.url, row.session),
        TabShows::Doc(it) if it.view == deckhand_protocol::view::DocView::Page => json!({ "type": "doc.open_markdown", "path": it.path, "session": session }),
        TabShows::Doc(it) => json!({ "type": "file.open", "path": it.path, "session": session }),
        TabShows::Changes(it) => json!({ "type": "changes.open", "path": it.root, "session": session }),
        TabShows::Agent(it) => {
            let conversation = views.agents.as_ref()?.0.get(&it.agent)?.conversation.as_ref()?;
            json!({ "type": "agent.resume", "what": { "kind": "conversation", "conversation": conversation, "session": session } })
        }
        TabShows::App(_) | TabShows::Atlas(_) => return None,
    }))
}

// ---- what the core says ----

impl Surfaces {
    #[cfg(unix)]
    pub fn has_core(&mut self, session: Rc<RefCell<Session>>) {
        assert!(self.live.to_core.session.set(session).is_ok(), "a window has one session");
    }

    /// The window shows `views` of `core` from now on, which are other by `step`. `is_live`: as [`Tabs::shows`] has it.
    pub fn shows(&mut self, core: CoreIs, step: &Step, views: &Views, is_live: bool, cx: &mut Context<Self>) {
        let live = &mut self.live;
        let moved = |is| has_moved(&step.moved, is);
        live.keep(&step.moved, views);
        if moved(|it| it.plugins.is_some()) {
            live.link_handlers = link_handlers(views);
        }
        let does = live.tabs.shows(core, step, views, is_live);
        self.do_all(does, cx);
        let live = &mut self.live;
        if moved(|it| it.tabs.is_some() || it.plugins.is_some()) {
            let pages = views.tabs.iter().flat_map(|tabs| tabs.0.values()).filter(|row| live.tabs.kind(row.tab) == Some(Kind::Page));
            let pages: Vec<_> = pages.filter_map(|row| Some((live.tabs.key(row.tab)?, page_is(row, views)))).collect();
            live.browsers.update(cx, |browsers, cx| pages.into_iter().for_each(|(key, is)| browsers.is(key, is, cx)));
        }
        if moved(|it| it.sessions.is_some()) {
            let sessions = views.sessions.iter().flat_map(|all| all.0.values()).filter(|row| row.session.machine.is_none());
            live.browsers.update(cx, |browsers, cx| sessions.for_each(|row| browsers.unsent(row.session, row.unsent_comments, cx)));
        }
        if step.anew {
            live.closed = ClosedTabs::default(); // (its ids can be of others now)
        }
        live.closed.keep(|tab| live.views.tabs.as_ref().is_some_and(|tabs| tabs.0.contains_key(&tab)));
        self.see_files(cx);
        cx.notify();
    }

    /// The link is live, after the step for its views; or there is none any more.
    pub fn link_is(&mut self, core: Option<CoreIs>, cx: &mut Context<Self>) {
        #[cfg(unix)]
        self.live.to_core.calls.borrow_mut().clear(); // nobody waits for them
        let same_core = core.is_none() || self.live.core == core;
        self.live.core = core.or(self.live.core);
        for does in self.live.tabs.link_is(core.is_some()) {
            match does {
                Does::TellAgain(key) if self.live.tabs.kind(key.tab) == Some(Kind::App) => self.live.apps.update(cx, |apps, cx| apps.tell_again(key, same_core, cx)),
                does => self.do_all(vec![does], cx),
            }
        }
        if core.is_none() {
            for terminal in self.live.terminals.values() {
                terminal.update(cx, |terminal, cx| terminal.link_lost(cx));
            }
        }
    }

    pub fn in_terminal(&mut self, tab: TabId, what: InTerminal, cx: &mut Context<Self>) {
        // (else its view just went)
        if let Some(terminal) = self.live.terminals.get(&tab) {
            terminal.update(cx, |terminal, cx| terminal.hears(what, cx));
        }
    }

    pub fn is_told(&mut self, what: CoreMessage, cx: &mut Context<Self>) {
        self.live.apps.update(cx, |apps, cx| match what {
            CoreMessage::AppEnv(env) => apps.env(env, cx),
            CoreMessage::AppSaid(line) => apps.said(&line, cx),
            CoreMessage::AppLink(link) => apps.connected(link.tab, link.up, cx),
            _ => {}
        });
    }

    /// The core asks for something, which is answered now or later. Back comes what isn't a page's, an app's or a terminal's to do.
    #[cfg(unix)]
    pub fn is_asked(&mut self, called: Called, views: &Views, cx: &mut Context<Self>) -> Option<Called> {
        let live = &self.live;
        match &called.what {
            CallWhat::CopySelection(it) => {
                let copied = live.terminals.get(&it.tab).is_some_and(|terminal| terminal.update(cx, |terminal, cx| terminal.copy(cx)));
                let answer = if copied { Final::ok::<TerminalCopySelection>(&Done {}) } else { Refusal::new(ErrorCode::NotFound, "Nothing is selected in this terminal.").into() };
                let call = live.to_core.is_asked(called);
                live.to_core.answers(call, answer);
            }
            CallWhat::Tab(asked) => {
                let asked = TabCall::clone(asked);
                match asked.command.name().as_str().split_once('.') {
                    Some(("browser", _)) => {
                        let who = live.who(&asked.by, views);
                        let call = live.to_core.is_asked(called);
                        live.browsers.update(cx, |browsers, cx| browsers.call(call, &asked, who, cx));
                    }
                    Some(("app", _)) => {
                        let launch = live.row(asked.tab).and_then(launch);
                        let call = live.to_core.is_asked(called);
                        live.apps.update(cx, |apps, cx| apps.call(call, &asked, launch, cx));
                    }
                    _ => return Some(called),
                }
            }
            _ => return Some(called),
        }
        None
    }

    /// How a command of theirs ended: with its reply, if that is still known, or why it wasn't done.
    pub fn ended(&mut self, whose: Whose, end: Result<Option<Typed>, String>, cx: &mut Context<Self>) {
        match (whose, end) {
            (Whose::App(key, ask), end) => self.live.apps.update(cx, |apps, cx| apps.ended(key, ask, end.map(|_| ()), cx)),
            (Whose::Page(ask), end) => self.live.browsers.update(cx, |browsers, cx| browsers.ended(ask, end, cx)),
            (Whose::Place(key, line, column), Ok(reply)) => {
                if let Some(FileShowReply { tab, .. }) = reply.and_then(|reply| reply.read().ok()) {
                    self.live.to_core.asks(Some(key), Whose::Click, DocGoto { tab, line, column: Some(column) });
                }
            }
            (Whose::Click | Whose::Place(..), Err(why)) => cx.emit(SurfacesEvent::Toast(why)),
            (Whose::Click, Ok(_)) | (Whose::Nobody, _) => {}
        }
    }
}

impl Live {
    /// Whoever asks, as the user knows them.
    #[cfg(unix)]
    fn who(&self, by: &Caller, views: &Views) -> Who {
        let named = |name: String| Who { name, ..Who::default() };
        match by {
            Caller::Agent { agent, .. } => {
                let row = views.agents.as_ref().and_then(|agents| agents.0.get(agent));
                let atlas = views.atlas.as_ref().filter(|atlas| atlas.agent == Some(*agent));
                let harness = |id: &str| views.start.iter().flat_map(|start| &start.everywhere).find(|one| one.harness.as_str() == id).map_or_else(|| id.to_owned(), |one| one.name.to_string());
                let name = atlas.map(|atlas| atlas.name.to_string()).or_else(|| Some(harness(row?.harness.as_str())));
                let session = atlas.is_none().then(|| self.session(row?.session?)).flatten().map(|session| session.title.to_string());
                Who { name: name.unwrap_or_default(), session, pane: row.and_then(|row| self.pane_of(self.row(row.tab?)?)) }
            }
            Caller::Plugin { plugin } => named(views.plugins.as_ref().and_then(|plugins| Some(plugins.0.get(plugin)?.about.name.to_string())).unwrap_or_else(|| plugin.local.to_string())),
            _ => Who::default(),
        }
    }
}

// ---- what is done for them ----

impl Surfaces {
    fn do_all(&mut self, all: Vec<Does>, cx: &mut Context<Self>) {
        let live = &mut self.live;
        for does in all {
            match does {
                Does::Goes(key, kind) => match kind {
                    Kind::Terminal => {
                        if let Some(terminal) = live.terminals.remove(&key.tab) {
                            terminal.update(cx, |terminal, _| terminal.close());
                        }
                        live.finds.remove(&key.tab);
                        live.link_menu.take_if(|menu| menu.tab == key.tab);
                    }
                    Kind::Page => live.browsers.update(cx, |browsers, cx| browsers.close(key, cx)),
                    Kind::App => {
                        live.app_events.remove(&key.tab);
                        live.apps.update(cx, |apps, cx| apps.close(key, cx));
                    }
                },
                Does::Comes(_, Comes::Terminal) => {} // (its view is made when it is drawn)
                Does::Comes(key, Comes::Page { url }) => {
                    let Some(is) = live.row(key.tab).map(|row| page_is(row, &live.views)) else { continue };
                    live.browsers.update(cx, |browsers, cx| browsers.comes(key, &url, is, cx));
                }
                Does::Comes(key, Comes::App { starts }) => {
                    let Some(launch) = live.row(key.tab).and_then(launch) else { continue };
                    live.apps.update(cx, |apps, cx| apps.comes(key, launch, starts, cx));
                }
                Does::Seen(key, seen) => {
                    if let Some(terminal) = live.terminals.get(&key.tab) {
                        terminal.update(cx, |terminal, cx| terminal.set_visible(seen, cx));
                    } else if let Some(app) = live.apps.read(cx).view(key.tab).cloned() {
                        app.update(cx, |app, cx| app.set_visible(seen, cx));
                    } else {
                        live.browsers.update(cx, |browsers, cx| browsers.set_visible(key, seen, cx));
                    }
                }
                Does::AttachAgain(key) => {
                    if let Some(terminal) = live.terminals.get(&key.tab) {
                        terminal.update(cx, |terminal, cx| terminal.attach_again(cx));
                    }
                }
                Does::WorkEnds(key) => {
                    live.apps.update(cx, |apps, cx| apps.work_ends(key, cx));
                    live.browsers.update(cx, |browsers, cx| browsers.work_ends(key, cx));
                }
                // (an app's: `link_is`)
                Does::TellAgain(key) => live.browsers.update(cx, |browsers, cx| browsers.tell_again(key, cx)),
            }
        }
    }

    /// This place of a panel's has that tab from now on, or none.
    pub fn placed(&mut self, place: u64, tab: Option<TabId>, cx: &mut Context<Self>) {
        let does = self.live.tabs.placed(place, tab);
        self.do_all(does, cx);
        self.see_files(cx);
        cx.notify(); // it can take the keyboard now
    }
    pub fn window_is(&mut self, hidden: bool, cx: &mut Context<Self>) {
        let does = self.live.tabs.window_is(hidden);
        self.do_all(does, cx);
        self.see_files(cx);
    }
    pub fn is_seen(&self, tab: TabId) -> bool {
        self.live.tabs.is_seen(tab)
    }
    /// The documents that are on the screen, by the numbers of their tabs.
    fn see_files(&mut self, cx: &mut Context<Self>) {
        let tabs = &self.live.tabs;
        let seen = tabs.seen().filter(|tab| tab.machine.is_none() && tabs.kind(*tab).is_none()).map(|tab| tab.local.get()).collect();
        for (tab, on) in self.visible.difference(&seen).map(|tab| (*tab, false)).chain(seen.difference(&self.visible).map(|tab| (*tab, true))).collect::<Vec<_>>() {
            self.set_visible(tab, on, cx);
        }
    }

    // ---- which there are ----

    /// The tab that has the keyboard.
    pub fn active_tab(&self) -> Option<TabId> {
        self.live.views.desk.as_ref()?.tab
    }
    /// The one in front in that session.
    pub fn session_tab(&self, session: SessionId) -> Option<TabId> {
        self.live.session(session)?.active
    }
    /// The session on screen and its tabs, as they stand; without the pages of Atlas's.
    pub fn on_screen(&self) -> Option<(SessionId, Vec<TabId>)> {
        let session = self.live.session(self.live.views.desk.as_ref()?.session?)?;
        let is_page = |tab: &TabId| self.live.row(*tab).is_some_and(|row| matches!(row.shows, TabShows::Atlas(_)));
        Some((session.session, session.tabs.iter().copied().filter(|tab| !is_page(tab)).collect()))
    }
    pub fn has_tab(&self, tab: TabId) -> bool {
        self.live.row(tab).is_some()
    }
    /// It is in a pane without the keyboard, and such a pane is to look it.
    pub fn is_dimmed(&self, tab: TabId) -> bool {
        let settings = self.live.views.settings.iter().flat_map(|settings| &settings.settings.0);
        let pane = |tab: TabId| self.live.pane_of(self.live.row(tab)?);
        settings.into_iter().any(|one| *one == Setting::DimPanes(true)) && self.active_tab().and_then(pane).zip(pane(tab)).is_some_and(|(active, its)| active != its)
    }

    // ---- tabs the user closes ----

    /// The user closes this tab: once it is gone they can have it back.
    pub fn closing(&mut self, tab: TabId, views: &Views) {
        let live = &self.live;
        let Some((row, session)) = live.row(tab).filter(|row| row.tab.machine.is_none()).and_then(|row| Some((row, live.session(row.session)?))) else { return };
        // (a session goes with its main tab, and one of a project's files alone with its last)
        if let Some(opens) = (session.main != Some(tab)).then_some(row).and_then(|row| reopens(row, Some(row.session), views)) {
            let alone = Some(row).filter(|row| session.main.is_none() && matches!(row.shows, TabShows::Doc(_))).and_then(|row| reopens(row, None, views));
            self.live.closed.closing(Closed { tab, session: row.session, opens, alone });
        }
    }
    /// It stays.
    pub fn close_cancelled(&mut self, tab: TabId) {
        self.live.closed.cancelled(tab);
    }
    pub fn can_reopen(&self) -> bool {
        self.live.closed.any(|session| self.live.session(session).is_some())
    }
    /// The commands that open the tab closed last again.
    pub fn reopen(&mut self) -> Vec<Command> {
        let Live { closed, views, .. } = &mut self.live;
        let there = |session| views.sessions.as_ref().is_some_and(|sessions| sessions.0.contains_key(&session));
        closed.reopen(views.desk.as_ref().and_then(|desk| desk.session), there).unwrap_or_default()
    }

    // ---- views ----

    /// The view of a tab that lives here.
    pub(super) fn mount_live(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        Some(match self.live.tabs.kind(tab)? {
            Kind::Terminal => self.mount_terminal(tab, window, cx).into(),
            Kind::Page => self.live.browsers.read(cx).view(tab)?.clone().into(),
            Kind::App => self.mount_app(tab, cx)?.into(),
        })
    }

    /// The tab's terminal: its own copy of the core's, attached while the tab is on the screen.
    pub fn mount_terminal(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        if let Some(terminal) = self.live.terminals.get(&tab) {
            return terminal.clone();
        }
        let key = self.live.tabs.key(tab).expect("whoever asks has looked");
        let folder = self.live.row(tab).and_then(|row| match &row.shows {
            TabShows::Shell(shell) if shell.folder.is_some() => shell.folder.as_ref(),
            _ => self.live.session(row.session)?.folder.as_ref(),
        });
        let options = TerminalOptions { local: tab.machine.is_none(), cwd: folder.map(|folder| folder.as_str().into()), ..self.live.terminal.clone() };
        let to_core = self.live.to_core.clone();
        let terminal = cx.new(|cx| TerminalView::new(tab, options, move |out| to_core.of_terminal(tab, out), window, cx).expect("memory for a terminal"));
        cx.subscribe_in(&terminal, window, move |this, _, event, window, cx| match event {
            TerminalEvent::OpenLink { link, in_tab } => this.open_terminal_link(key, link, *in_tab, cx),
            TerminalEvent::LinkMenu { link, position } => this.show_link_menu(key, link, *position, window, cx),
            TerminalEvent::NotTyped { is_refused, .. } => cx.emit(SurfacesEvent::Toast(
                if *is_refused { "The program in the terminal reads nothing more: what you typed last didn't get to it" } else { "What you typed last may not have got to the terminal" }.into(),
            )),
            TerminalEvent::SearchChanged | TerminalEvent::StateChanged(_) => {}
        })
        .detach();
        if self.is_seen(tab) {
            terminal.update(cx, |terminal, cx| terminal.set_visible(true, cx));
        }
        self.live.terminals.insert(tab, terminal.clone());
        // it can take the keyboard now, also in a place that showed another one of its number (nobody hears of that while it is drawn)
        let this = cx.weak_entity();
        cx.defer(move |cx| drop(this.update(cx, |_, cx| cx.notify())));
        terminal
    }

    fn mount_app(&mut self, tab: TabId, cx: &mut Context<Self>) -> Option<Entity<deckhand_app_tab::AppTabView>> {
        let (key, view) = (self.live.tabs.key(tab)?, self.live.apps.read(cx).view(tab)?.clone());
        self.live.app_events.entry(tab).or_insert_with(|| {
            cx.subscribe(&view, move |this, _, event, cx| match event {
                AppTabEvent::OpenLog(path) => this.show_file(key, path, None, cx),
                AppTabEvent::Failed(why) => cx.emit(SurfacesEvent::Toast(why.clone())),
            })
        });
        Some(view)
    }

    /// Which one of all that ever had this id it is. `None`: a document, or none.
    pub fn key(&self, tab: TabId) -> Option<Key> {
        self.live.tabs.key(tab)
    }
    pub(super) fn live_kind(&self, tab: TabId) -> Option<Kind> {
        self.live.tabs.kind(tab)
    }
    /// Why there is no view for this tab.
    pub fn why_not(&self, tab: TabId) -> &'static str {
        match self.live.row(tab).map(|row| &row.shows) {
            Some(TabShows::Doc(_) | TabShows::Changes(_)) if tab.machine.is_none() => NOT_YET,
            _ => "This tab cannot be shown here",
        }
    }

    /// `None`: there is no such browser tab here.
    pub fn browser(&self, tab: TabId, cx: &App) -> Option<Entity<deckhand_browser::BrowserView>> {
        self.live.browsers.read(cx).view(tab).cloned()
    }
    pub fn terminal(&self, tab: TabId) -> Option<&Entity<TerminalView>> {
        self.live.terminals.get(&tab)
    }

    pub(super) fn live_focus(&self, tab: TabId, cx: &App) -> Option<FocusHandle> {
        let app = || self.live.apps.read(cx).view(tab).map(|view| view.focus_handle(cx));
        let page = || self.live.browsers.read(cx).view(tab).map(|view| view.focus_handle(cx));
        self.terminal(tab).map(|view| view.focus_handle(cx)).or_else(app).or_else(page)
    }

    /// A terminal on the screen shows its links while ⌘ is held, also when the keyboard is elsewhere.
    pub fn modifiers_changed(&self, now: Modifiers, cx: &mut Context<Self>) {
        for (_, terminal) in self.live.terminals.iter().filter(|(tab, _)| self.is_seen(**tab)) {
            terminal.update(cx, |terminal, cx| terminal.modifiers_changed(now, cx));
        }
    }

    /// A dialog, a menu or another layer is over the panes: no page gets input.
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        self.live.covered = covered;
        self.live.browsers.update(cx, |browsers, cx| browsers.set_covered(covered, cx));
    }
    pub fn is_covered(&self) -> bool {
        self.live.covered
    }

    /// The window's screen: its most frames in a second, and its scale.
    pub fn set_display(&mut self, fps: u32, scale: f32, cx: &mut Context<Self>) {
        self.live.apps.update(cx, |apps, cx| apps.set_display(fps, scale, cx));
    }

    /// A terminal's cells on a screen of this scale, and the room around them.
    #[cfg(unix)]
    pub fn cells(&self, scale: f32, cx: &App) -> (Metrics, Pixels) {
        (Metrics::at(&self.live.terminal.font, cx.text_system(), scale), self.live.terminal.padding)
    }

    /// The terminals draw with colours and a font of their own: the look's as it is now, whichever part of
    /// it changed. (Editors and panels read it as they draw.)
    pub(super) fn follow_look(&mut self, cx: &mut Context<Self>) {
        let (kit, live) = (cx.kit(), &mut self.live);
        let palette = TermPalette::of(kit.palette());
        let font = TermFont { family: kit.typography().mono_family.clone(), size: px(kit.typography().mono), ..live.terminal.font.clone() };
        if live.terminal.palette != palette {
            live.terminal.palette = palette;
            for terminal in live.terminals.values() {
                terminal.update(cx, |terminal, cx| terminal.set_palette(live.terminal.palette.clone(), cx));
            }
        }
        if live.terminal.font != font {
            live.terminal.font = font;
            for terminal in live.terminals.values() {
                terminal.update(cx, |terminal, cx| terminal.set_font(live.terminal.font.clone(), cx));
            }
            cx.emit(SurfacesEvent::Placed);
        }
    }

    // ---- find in a terminal ----

    /// The find bar that is open over it.
    pub fn term_find(&self, tab: TabId) -> Option<&Entity<TermFind>> {
        self.live.finds.get(&tab)
    }
    /// Opens it, or goes back to it.
    pub fn find_in_terminal(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let Some((key, terminal)) = self.live.tabs.key(tab).zip(self.terminal(tab).cloned()) else { return };
        let find = self.live.finds.entry(tab).or_insert_with(|| {
            let (find, focus) = (cx.new(|cx| TermFind::new(terminal.clone(), window, cx)), terminal.focus_handle(cx));
            cx.subscribe_in(&find, window, move |this, _, _: &DismissEvent, window, cx| {
                if !this.live.tabs.is_there(key) {
                    return;
                }
                this.live.finds.remove(&tab);
                window.focus(&focus, cx);
                cx.notify();
            })
            .detach();
            find
        });
        find.clone().update(cx, |find, cx| find.show(window, cx));
        cx.notify();
    }

    // ---- links ----

    /// A clicked link of a tab in `session`. Whether a plugin is for it: then that has it.
    pub(super) fn plugin_takes(&mut self, key: Option<Key>, link: &str, session: Option<SessionId>, cx: &mut Context<Self>) -> bool {
        match self.live.plugin_for(link, session) {
            Some(Ok(call)) => self.live.to_core.asks(key, Whose::Click, call),
            Some(Err((plugin, pane))) => cx.emit(SurfacesEvent::OpenPluginPane { plugin, pane, session }),
            None => return false,
        }
        true
    }

    fn session_of(&self, tab: TabId) -> Option<SessionId> {
        self.live.row(tab).map(|row| row.session)
    }

    /// (`key`: a view that is still drawn, or its menu, can ask for a tab that went)
    fn open_terminal_link(&mut self, key: Key, link: &LinkTarget, in_tab: bool, cx: &mut Context<Self>) {
        if !self.live.tabs.is_there(key) {
            return;
        }
        let (tab, session) = (key.tab, self.session_of(key.tab));
        match link {
            LinkTarget::Url(url) if self.plugin_takes(Some(key), url, session, cx) => {}
            LinkTarget::Url(url) => match WebAddress::new(url.as_str()) {
                Ok(url) => self.live.to_core.asks(Some(key), Whose::Click, TerminalOpenLink { tab, url, outside: Some(!in_tab) }),
                Err(why) => cx.emit(SurfacesEvent::Toast(format!("This link can't be opened: {why}"))),
            },
            LinkTarget::File(file) if self.plugin_takes(Some(key), &file.path.to_string_lossy(), session, cx) => {}
            LinkTarget::File(file) => self.show_file(key, &file.path, Some(file), cx),
        }
    }

    /// Shows a file beside the tab, at a link's place in it.
    fn show_file(&self, key: Key, path: &std::path::Path, at: Option<&deckhand_terminal::FileLink>, cx: &mut Context<Self>) {
        let number = |n: Option<u32>| n.and_then(Positive::new);
        let line = number(at.and_then(|at| at.line));
        let anchor = at.and_then(|at| Heading::new(at.anchor.as_deref()?).ok()).filter(|_| line.is_none());
        let path = match FileArg::new(path.to_string_lossy()) {
            Ok(path) => path,
            Err(why) => return cx.emit(SurfacesEvent::Toast(format!("This file can't be shown: {why}"))),
        };
        // (`file.show` has no column)
        let whose = line.zip(number(at.and_then(|at| at.column))).map_or(Whose::Click, |(line, column)| Whose::Place(key, line, column));
        self.live.to_core.asks(Some(key), whose, FileShow { path, line, anchor, session: self.session_of(key.tab), press: None });
    }

    fn show_link_menu(&mut self, key: Key, link: &LinkTarget, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.live.tabs.is_there(key) {
            return;
        }
        let (this, tab) = (cx.weak_entity(), key.tab);
        let does = |label: &str, act: fn(&mut Self, Key, &LinkTarget, &mut Context<Self>)| {
            let (this, link) = (this.clone(), link.clone());
            PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| drop(this.update(cx, |this, cx| act(this, key, &link, cx))))
        };
        let copy: fn(&mut Self, Key, &LinkTarget, &mut Context<Self>) = |_, _, link, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(match link {
                LinkTarget::Url(url) => url.clone(),
                LinkTarget::File(f) => f.path.to_string_lossy().into_owned(),
            }))
        };
        // (Atlas has no browser tabs, and another machine's are in its own window)
        let in_tab = tab.machine.is_none() && self.session_of(tab).is_some_and(|session| !self.live.is_atlas(session));
        let (shown, items) = match link {
            LinkTarget::Url(url) => {
                let mut items = vec![does("Open link", |this, key, link, cx| this.open_terminal_link(key, link, false, cx))];
                if in_tab && !url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:")) {
                    items.push(does("Open in browser tab", |this, key, link, cx| this.open_terminal_link(key, link, true, cx)));
                }
                items.push(does("Copy link", copy));
                (url.clone(), items)
            }
            LinkTarget::File(f) => {
                let place = [f.line, f.column].into_iter().flatten().map(|n| format!(":{n}")).collect::<String>();
                let items = vec![
                    does("Open in Deckhand", |this, key, link, cx| this.open_terminal_link(key, link, false, cx)),
                    does("Reveal in Finder", |this, key, link, _| {
                        if let LinkTarget::File(f) = link
                            && let Ok(path) = FileArg::new(f.path.to_string_lossy())
                        {
                            this.live.to_core.asks(Some(key), Whose::Click, FileRevealOutside { path });
                        }
                    }),
                    does("Copy path", copy),
                ];
                (format!("{}{place}", f.path.display()), items)
            }
        };
        let menu = PopupMenu::build(window, cx, |menu, _, _| items.into_iter().fold(menu.label(link_label(&shown, LINK_MENU_MAX)).separator(), PopupMenu::item));
        window.focus(&menu.focus_handle(cx), cx);
        cx.subscribe_in(&menu, window, move |this, closed, _: &DismissEvent, window, cx| {
            if this.live.link_menu.take_if(|it| it.menu == *closed).is_some()
                && let Some(focus) = this.live_focus(tab, cx)
            {
                window.focus(&focus, cx);
            }
            cx.notify();
        })
        .detach();
        self.live.link_menu = Some(LinkMenu { tab, menu, at });
        cx.notify();
    }

    /// The menu of a link that is open over this terminal, and where, in the window.
    pub fn link_menu(&self, tab: TabId) -> Option<(Entity<PopupMenu>, Point<Pixels>)> {
        self.live.link_menu.as_ref().filter(|it| it.tab == tab).map(|it| (it.menu.clone(), it.at))
    }

    // ---- for a scene's script ----

    /// The tabs whose terminal can be shown.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn terminal_tabs(&self) -> Vec<TabId> {
        let rows = self.live.views.tabs.iter().flat_map(|tabs| tabs.0.keys());
        rows.copied().filter(|tab| self.live.tabs.kind(*tab) == Some(Kind::Terminal)).collect()
    }
    /// The terminal of one of them, and whether it is on the screen. Off it its copy would soon be frozen
    /// ([`TerminalView::set_visible`]): it is attached again for that while.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn watch_terminal(&mut self, tab: TabId, window: &mut Window, cx: &mut Context<Self>) -> (Entity<TerminalView>, bool) {
        let (terminal, on_screen) = (self.mount_terminal(tab, window, cx), self.is_seen(tab));
        if !on_screen && terminal.read(cx).state() == deckhand_terminal::StreamState::Detached {
            terminal.update(cx, |t, cx| {
                t.set_visible(true, cx);
                t.set_visible(false, cx);
            });
        }
        (terminal, on_screen)
    }
    /// The app on the screen, else the last one that came.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn script_app(&self, cx: &App) -> Option<Entity<deckhand_app_tab::AppTabView>> {
        let apps = self.live.apps.read(cx);
        let mut rows = self.live.views.tabs.iter().flat_map(|tabs| tabs.0.keys()).rev();
        self.active_tab().and_then(|tab| apps.view(tab)).or_else(|| rows.find_map(|tab| apps.view(*tab))).cloned()
    }
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn script_browsers(&self) -> &Entity<BrowserTabs> {
        &self.live.browsers
    }
}

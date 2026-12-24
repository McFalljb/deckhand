//! Every browser tab of the window: the core's messages in, the commands' answers out, which tab
//! has a page, and what the engine reports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use deckhand_surfaces::{FrameRing, Polled, SurfaceError, SurfaceSlot};
use deckhand_wire::CoreMsg;
use deckhand_wire::commands::{CommentSource, WindowCommand};
use deckhand_wire::facts::TabFacts;
use deckhand_wire::msg::{TabHostCaller, out};
use deckhand_wire::request::WindowOp;
use deckhand_wire::result::CommandResult;
use gpui_kit::{App, AppContext as _, Context, Entity, EventEmitter, Task};
use serde_json::{Value, json};

use crate::act::Act;
use crate::agent::{Doing, Picture, is_agent, shots_busy};
use crate::command::{Command, done, refused};
use crate::engine::{BrowserId, Engine, NO_BROWSER, NoEngine, Report, StartOptions, built_in};
use crate::files::Places;
use crate::overlay::Marker;
use crate::page::{NO_CHANNEL, NOT_BUILT_IN, NOT_OPENED, NOT_STARTED, Page, WAITS};
use crate::plan::{self, RING_SETTLE};
use crate::records::SessionRecord;
use crate::shot;
use crate::step::{Downloads, Effect, Step};
use crate::text::{self, BLANK};
use crate::view::BrowserView;

const ID: &str = "browser:";
/// Screenshots being written at once, each with a copy of its frame.
const SHOTS_IN_FLIGHT: usize = 4;

/// The way to the core. Called while the tabs are being updated: queue, do not call back.
pub trait BrowserLink {
    /// A channel-0 message (`deckhand_wire::msg::out`), in order.
    fn send(&self, message: String);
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
    EditComment { tab_id: u64, comment_id: u64 },
    /// For the user's default browser.
    OpenUrl(String),
    /// A download, for its own app.
    OpenFile(PathBuf),
    /// ...or shown in the Finder.
    Reveal(PathBuf),
}

/// What a message to the core was for, until its answer.
enum Asked {
    /// a command of the user's: only its failure is told
    Command,
    Popup(Popup),
    Comment {
        tab_id: u64,
        marker: Marker,
        crop: Option<PathBuf>,
    },
}

/// A popup whose tab the core has not made yet: its browser runs already.
struct Popup {
    browser: BrowserId,
    channel: u64,
    slot: Option<SurfaceSlot>,
    watch: Option<Task<()>>,
    url: String,
    /// the tab that opened it, and the agent's action that did
    opener: u64,
    act: Option<u64>,
    /// what it reported meanwhile
    reports: Vec<Report>,
}

/// A screenshot being written. It has its place among [`SHOTS_IN_FLIGHT`] until its worker is done,
/// called off or not.
struct Writing {
    job: u64,
    request_id: u64,
    tab_id: u64,
    /// the link it was asked on ([`BrowserTabs::epoch`])
    epoch: u64,
    /// its request ended some other way: no file stays, and nobody is answered
    called_off: Arc<AtomicBool>,
}

pub struct BrowserTabs {
    link: Box<dyn BrowserLink>,
    options: BrowserTabsOptions,
    places: Places,
    engine: Rc<dyn Engine>,
    started: Option<bool>,
    pages: BTreeMap<u64, Page>,
    views: HashMap<u64, Entity<BrowserView>>,
    watches: HashMap<u64, Task<()>>,
    sessions: Vec<SessionRecord>,
    /// what the user calls Deckhand's own agent
    agent_name: Rc<str>,
    downloads: Downloads,
    /// another layer of Deckhand's is over the panes
    covered: bool,
    effects: Vec<Effect>,
    asked: HashMap<String, Asked>,
    /// the tab whose field has the keyboard, and what the core calls it
    typing: Option<(u64, &'static str)>,
    /// the one the core was told of: none of a tab the user does not see
    told_typing: Option<&'static str>,
    next_id: u64,
    facts: HashMap<u64, TabFacts>,
    /// there is a core to ask
    linked: bool,
    /// counts the links: another core knows nothing of an older one's requests
    epoch: u64,
    /// the session the user is in (0: none)
    current: u64,
    writing: Vec<Writing>,
    next_job: u64,
    shots: HashMap<u64, u64>,
    crops: u64,
    /// the nearest deadline, and its timer
    next: Option<Instant>,
    armed: Option<(Instant, Task<()>)>,
    _reports: Task<()>,
}

impl EventEmitter<BrowserTabsEvent> for BrowserTabs {}

impl BrowserTabs {
    pub fn new(link: impl BrowserLink + 'static, options: BrowserTabsOptions, cx: &mut Context<Self>) -> Self {
        let (engine, reports) = if options.off { (Rc::new(NoEngine) as Rc<dyn Engine>, async_channel::unbounded().1) } else { built_in() };
        Self::with_engine(link, options, engine, reports, cx)
    }

    pub(crate) fn with_engine(
        link: impl BrowserLink + 'static,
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
            sessions: Vec::new(),
            agent_name: "Atlas".into(),
            downloads: Downloads::default(),
            covered: false,
            effects: Vec::new(),
            asked: HashMap::new(),
            typing: None,
            told_typing: None,
            next_id: 0,
            facts: HashMap::new(),
            linked: true,
            epoch: 0,
            current: 0,
            writing: Vec::new(),
            next_job: 0,
            shots: HashMap::new(),
            crops: 0,
            next: None,
            armed: None,
            _reports,
        }
    }

    /// Whether this build has a browser, and it is not switched off.
    pub fn available(&self) -> bool {
        self.engine.available()
    }

    pub fn view(&self, tab_id: u64) -> Option<&Entity<BrowserView>> {
        self.views.get(&tab_id)
    }

    pub fn tab_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.pages.keys().copied()
    }

    pub(crate) fn page(&self, tab_id: u64) -> Option<&Page> {
        self.pages.get(&tab_id)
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

    pub(crate) fn session(&self, id: u64) -> Option<&SessionRecord> {
        self.sessions.iter().find(|s| s.id == id)
    }

    /// Whether an agent uses a tab of the session, or did a moment ago, that is not on screen: its
    /// words for the sidebar ("pi is using a page").
    pub fn background_agent(&self, session: u64) -> Option<String> {
        let used = self.pages.values().filter(|p| p.session == session && !p.visible && p.agent_acts());
        used.max_by_key(|p| p.acted).map(|p| format!("{} is using a page", p.agent.who()))
    }

    // ---- the tabs ----

    /// The core's record of the sessions, whenever it changed. Tabs new to the window are restored:
    /// their pages load when they are first shown. Tabs that left the record close.
    pub fn set_sessions(&mut self, sessions: Vec<SessionRecord>, cx: &mut Context<Self>) {
        if self.sessions == sessions {
            return;
        }
        let listed = |sessions: &[SessionRecord]| sessions.iter().flat_map(|s| s.tabs.iter().map(|t| t.tab_id)).collect::<HashSet<u64>>();
        let (before, now) = (listed(&self.sessions), listed(&sessions));
        self.sessions = sessions;
        for tab_id in before.difference(&now) {
            self.close(*tab_id, cx);
        }
        let records: Vec<_> = self.sessions.iter().flat_map(|s| s.tabs.iter().map(|t| (s.id, t.clone()))).collect();
        for (session, tab) in records {
            self.restore(tab.tab_id, session, &tab.url, cx);
            if let Some(page) = self.pages.get_mut(&tab.tab_id) {
                (page.session, page.opened_by) = (session, tab.opened_by);
                if page.title.is_empty() {
                    page.title = tab.title;
                }
            }
        }
        for page in self.pages.values_mut() {
            let comments = self.sessions.iter().find(|s| s.id == page.session).map_or(&[][..], |s| &s.comments);
            page.overlay.keep_markers(comments);
        }
        self.turn(cx);
    }

    /// The session the user is in (0: none), whatever its tab on screen shows.
    pub fn set_current_session(&mut self, session: u64) {
        self.current = session;
    }

    /// The user's name for Deckhand's own agent (settings.agent_name).
    pub fn set_agent_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if *self.agent_name != *name && !name.is_empty() {
            self.agent_name = name.into();
            self.pages.values_mut().for_each(|p| p.agent.name = self.agent_name.clone());
            self.turn(cx);
        }
    }

    /// A tab the core has: its page opens when it is first shown.
    pub fn restore(&mut self, tab_id: u64, session: u64, url: &str, cx: &mut Context<Self>) {
        if tab_id != 0 && !self.pages.contains_key(&tab_id) {
            let url = if url.is_empty() { BLANK } else { url };
            self.add(tab_id, session, url.into(), cx).lazy = true;
        }
    }

    fn add(&mut self, tab_id: u64, session: u64, url: String, cx: &mut Context<Self>) -> &mut Page {
        let tabs = cx.entity();
        self.views.insert(tab_id, cx.new(|cx| BrowserView::new(tab_id, tabs, cx)));
        let mut page = Page::new(tab_id, session, url, cx.background_executor().now());
        if !self.engine.available() {
            page.message = NOT_BUILT_IN.into();
        }
        page.agent.name = self.agent_name.clone();
        // it may be the tab of a popup whose browser runs already
        page.held_back = self.popups().next().is_some();
        cx.notify();
        self.pages.entry(tab_id).insert_entry(page).into_mut()
    }

    fn popups(&self) -> impl Iterator<Item = &Popup> {
        self.asked.values().filter_map(|a| if let Asked::Popup(p) = a { Some(p) } else { None })
    }

    pub fn close(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(mut page) = self.pages.remove(&tab_id) else { return };
        let (_, mut step) = self.split(cx);
        page.close(&mut step);
        self.watches.remove(&tab_id);
        self.shots.remove(&tab_id);
        self.typing.take_if(|(tab, _)| *tab == tab_id);
        self.tell_typing();
        if self.facts.remove(&tab_id).is_some() {
            self.link.send(out::tab_facts(tab_id, None));
        }
        if let Some(view) = self.views.remove(&tab_id) {
            App::notify(cx, view.entity_id());
        }
        cx.notify();
        self.turn(cx);
    }

    /// Every page closes and the engine stops: the window is going. Blocks for 2 s at most.
    pub fn shutdown(&mut self) {
        self.call_off(|_| true);
        for page in self.pages.values_mut() {
            page.overlay.drop_draft();
            (page.browser, page.slot) = (None, None);
        }
        self.pages.clear();
        if self.started == Some(true) {
            self.engine.shutdown();
        }
        self.started = Some(false);
    }

    pub fn set_visible(&mut self, tab_id: u64, visible: bool, cx: &mut Context<Self>) {
        let Some(page) = self.pages.get_mut(&tab_id).filter(|p| p.visible != visible) else { return };
        page.visible = visible;
        if !visible {
            (page.keys_here, page.menu, page.menu_open) = (false, None, false);
            page.comment_move_away();
            if let Some(view) = self.views.get(&tab_id) {
                view.update(cx, |view, _| view.drop_menu());
            }
        }
        if let Some(view) = self.views.get(&tab_id) {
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

    /// The core is gone. Nobody waits for what agents had running.
    pub fn link_lost(&mut self, cx: &mut Context<Self>) {
        let (pages, mut step) = self.split(cx);
        for page in pages.values_mut() {
            page.end_agents(&mut step, "no_window", "the window lost its core");
        }
        self.new_link(false);
        self.effects.retain(|e| !matches!(e, Effect::Finish { .. } | Effect::Shot { .. } | Effect::CallOffShots { .. }));
        self.turn(cx);
    }

    /// What waits for the last link's core waits for nothing.
    fn new_link(&mut self, linked: bool) {
        self.linked = linked;
        self.epoch += 1;
        self.call_off(|_| true);
        for (_, asked) in std::mem::take(&mut self.asked) {
            self.unanswered(asked);
        }
        self.pages.values_mut().for_each(|p| p.held_back = false);
    }

    /// The window has a core (again): it hears every tab's facts and page.
    pub fn link_up(&mut self, cx: &mut Context<Self>) {
        self.new_link(true);
        self.facts.clear();
        self.told_typing = None;
        self.tell_typing();
        let (pages, mut step) = self.split(cx);
        pages.values().filter(|p| p.browser.is_some()).for_each(|p| p.report_all(&mut step));
        self.turn(cx);
    }

    fn unanswered(&mut self, asked: Asked) {
        match asked {
            Asked::Command => {}
            Asked::Popup(p) => {
                self.engine.set_ring(p.channel, None);
                self.engine.close(p.browser);
            }
            Asked::Comment { crop, .. } => remove(crop),
        }
    }

    // ---- the core's messages ----

    /// A message from the core. False: not the browser's.
    pub fn message(&mut self, message: &CoreMsg, cx: &mut Context<Self>) -> bool {
        match message {
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } if id.starts_with(ID) => {
                if !result.pending
                    && let Some(asked) = self.asked.remove(id)
                {
                    self.answered(asked, result, cx);
                }
                true
            }
            CoreMsg::WindowRequest { request, .. } if request.op == WindowOp::ViewOpen && request.kind.get("browser_tab").is_some() => {
                self.restore(request.tab_id, 0, request.kind["browser_tab"]["url"].as_str().unwrap_or_default(), cx);
                true
            }
            CoreMsg::WindowRequest { request, .. } if request.op == WindowOp::ViewDrop && self.pages.contains_key(&request.tab_id) => {
                self.close(request.tab_id, cx);
                true
            }
            CoreMsg::TabHostCall { id, request_id, tab_id, caller, command } => {
                let answer = match Command::parse(command) {
                    None => return false,
                    Some(Ok(Command::RequestCancel { request_id, closed })) => {
                        if !self.cancel(request_id, closed, cx) {
                            return false; // another surface's
                        }
                        crate::page::Answer::from(CommandResult::ok()).changed()
                    }
                    Some(Ok(command)) => self.command(command, *tab_id, caller, *request_id, cx),
                    Some(Err(why)) => CommandResult::fail(why).into(),
                };
                // (its answer first: what it set off follows)
                self.link.send(out::tab_host_finished(id, &answer.result, answer.changed, answer.private, answer.wait_ms));
                self.turn(cx);
                true
            }
            _ => false,
        }
    }

    fn cancel(&mut self, request_id: u64, closed: bool, cx: &mut Context<Self>) -> bool {
        let why = if closed { "the requester's connection closed" } else { "cancelled by the requester" };
        if !self.call_off(|w| w.request_id == request_id).is_empty() {
            self.effects.push(Effect::Finish { request_id, result: refused("cancelled", why), private: false });
            return true;
        }
        let (pages, mut step) = self.split(cx);
        pages.values_mut().any(|p| p.cancel(request_id, why, &mut step))
    }

    fn command(&mut self, command: Command, new_tab: u64, caller: &TabHostCaller, request_id: u64, cx: &mut Context<Self>) -> crate::page::Answer {
        match command {
            Command::BrowserOpen { session, url } => self.open(new_tab, session, &url, caller, cx).into(),
            Command::BrowserTabs { session } => self.list(caller, session).into(),
            Command::BrowserComments { tab_id, session } => self.comments(caller, tab_id, session).into(),
            Command::BrowserDownload { download_id, op } => self.download(download_id, &op, cx),
            command => {
                let tab_id = command.tab_id();
                let (pages, mut step) = self.split(cx);
                match pages.get_mut(&tab_id) {
                    Some(page) => page.command(command, caller, request_id, &mut step),
                    None => CommandResult::fail("no such tab").into(),
                }
            }
        }
    }

    fn open(&mut self, tab_id: u64, session: u64, url: &str, caller: &TabHostCaller, cx: &mut Context<Self>) -> CommandResult {
        if tab_id == 0 {
            return CommandResult::fail("no tab for the page");
        }
        let blank = url.is_empty();
        let address = match text::normalize(url) {
            _ if blank => BLANK.into(),
            Ok(address) => address,
            Err(why) => return CommandResult::fail(why),
        };
        if self.pages.contains_key(&tab_id) {
            return CommandResult::fail("the tab is open already");
        }
        let now = cx.background_executor().now();
        let page = self.add(tab_id, session, address, cx);
        page.focus_address = blank;
        if is_agent(caller) {
            page.navigate_asked = Some(now); // its blank first document is no load
            page.agent.touch(caller, Doing::Driving, now);
        }
        CommandResult { created_id: tab_id, ..CommandResult::ok() }
    }

    fn list(&self, caller: &TabHostCaller, session: u64) -> CommandResult {
        let own = self.session_of(caller);
        let want = match own {
            Err(refusal) => return refusal,
            Ok(Some(own)) if session != 0 && session != own.id => return CommandResult::fail("a pi tab sees only its own session's browser tabs"),
            Ok(Some(own)) => own.id,
            Ok(None) => session,
        };
        if want != 0 && self.session(want).is_none() {
            return CommandResult::fail("no such session");
        }
        let tabs: Vec<Value> = self
            .sessions
            .iter()
            .filter(|s| want == 0 || s.id == want)
            .flat_map(|s| s.tabs.iter().map(move |t| (s, t)))
            .map(|(s, t)| {
                let page = self.pages.get(&t.tab_id);
                let mut row = json!({
                    "tab_id": t.tab_id, "session": s.id, "title": t.title, "url": t.url,
                    "loading": page.is_some_and(|p| p.loading), "page": page.map_or("closed", Page::state), "on_screen": page.is_some_and(|p| p.visible),
                    "comments": s.comments.iter().filter(|c| c.tab_id == t.tab_id).count(),
                });
                if let Some(recording) = page.map(|p| p.agent.recording()).filter(|r| !r.is_empty()) {
                    row["recording"] = recording.into();
                }
                row
            })
            .collect();
        done(json!({ "tabs": tabs }))
    }

    /// A pi tab's own session; None: a caller that has none.
    fn session_of(&self, caller: &TabHostCaller) -> Result<Option<&SessionRecord>, CommandResult> {
        if caller.kind != "panel" {
            return Ok(None);
        }
        self.sessions.iter().find(|s| s.panes.contains_key(&caller.tab_id)).map(Some).ok_or_else(|| CommandResult::fail("the calling pi tab has no session"))
    }

    fn comments(&self, caller: &TabHostCaller, tab_id: u64, session: u64) -> CommandResult {
        let own = match self.session_of(caller) {
            Err(refusal) => return refusal,
            Ok(own) => own,
        };
        let asked = if tab_id != 0 {
            let of_tab = self.sessions.iter().find(|s| s.panes.contains_key(&tab_id));
            if of_tab.is_none() {
                return CommandResult::fail("no such tab");
            }
            of_tab
        } else if session != 0 {
            self.session(session)
        } else {
            // the user's own call: the session they are in
            own.or_else(|| self.session(self.current).filter(|_| !is_agent(caller)))
        };
        if own.is_some() && asked.map(|s| s.id) != own.map(|s| s.id) {
            return CommandResult::fail("a pi tab sees only its own session's comments");
        }
        let Some(s) = asked else { return CommandResult::fail(if session != 0 { "no such session" } else { "session or tab_id is needed" }) };
        let comments: Vec<Value> = s
            .comments
            .iter()
            .enumerate()
            .filter(|(_, c)| tab_id == 0 || c.tab_id == tab_id)
            .map(|(i, c)| json!({ "comment_id": c.id, "n": i + 1, "source": c.source, "tab_id": c.tab_id, "what": c.what, "text": c.text, "has_crop": c.has_crop }))
            .collect();
        done(json!({ "session": s.id, "comments": comments }))
    }

    fn download(&mut self, id: u64, op: &str, cx: &mut Context<Self>) -> crate::page::Answer {
        let fail = |why: &str| crate::page::Answer::from(CommandResult::fail(why));
        if matches!(op, "allow" | "block") {
            let (pages, mut step) = self.split(cx);
            let answer = pages.values_mut().find_map(|p| p.answer_download(id, op == "allow", &mut step));
            return answer.map_or_else(|| fail("no download is waiting for an answer"), |r| crate::page::Answer::from(r).changed());
        }
        if id == 0 && op == "reveal" {
            let _ = std::fs::create_dir_all(&self.options.downloads_dir);
            self.effects.push(Effect::Reveal(self.options.downloads_dir.clone()));
            return CommandResult::ok().into();
        }
        let engine = self.engine.clone();
        let Some(d) = self.downloads.find(id) else { return fail("no such download") };
        match op {
            "open" => match d.open_refusal() {
                Some(why) => return fail(&why),
                None if !d.path.exists() => return fail("the file could not be opened"),
                None => self.effects.push(Effect::OpenFile(d.path.clone())),
            },
            "reveal" if !d.path.exists() => return fail("the file is gone"),
            "reveal" => self.effects.push(Effect::Reveal(d.path.clone())),
            "cancel" if d.state != crate::polish::DownloadState::Going => return fail("the download is not running"),
            "cancel" => engine.download_cancel(d.id),
            "dismiss" => {
                d.dismissed = true;
                return crate::page::Answer::from(CommandResult::ok()).changed();
            }
            _ => return fail("unknown command"),
        }
        CommandResult::ok().into()
    }

    // ---- what the window asks of the core ----

    fn id(&mut self) -> String {
        self.next_id += 1;
        format!("{ID}{}", self.next_id)
    }

    /// A field of the tab's has the keyboard, or no more: that may be said after another one has it.
    pub(crate) fn typing(&mut self, tab_id: u64, widget: &'static str, has: bool) {
        let field = (tab_id, widget);
        if has {
            self.typing = Some(field);
        } else {
            self.typing.take_if(|now| *now == field);
        }
        self.tell_typing();
    }

    /// No field is blurred by a window that goes out of sight (nothing is drawn there), so what is seen counts too.
    fn tell_typing(&mut self) {
        let seen = |tab: &u64| !self.covered && self.pages.get(tab).is_some_and(|page| page.visible);
        let now = self.typing.filter(|(tab, _)| seen(tab)).map(|(_, widget)| widget);
        let command = match (now, std::mem::replace(&mut self.told_typing, now)) {
            (now, was) if now == was => return,
            (Some(now), _) => WindowCommand::FocusTake { widget: now.into() },
            (None, was) => WindowCommand::FocusRelease { widget: was.unwrap_or_default().into() },
        };
        self.link.send(out::window_command("", &command, true));
    }

    /// A command of the user's, through the core, whose record it may change.
    pub(crate) fn user_command(&mut self, command: Value) {
        let id = self.id();
        self.link.send(out::command(&id, &command.to_string(), false, ""));
        self.asked.insert(id, Asked::Command);
    }

    /// The comment bar's Add.
    pub(crate) fn add_comment(&mut self, tab_id: u64, text: &str, cx: &mut Context<Self>) {
        let text = text.trim();
        let Some(draft) = self.pages.get_mut(&tab_id).filter(|_| !text.is_empty()).and_then(|p| p.overlay.draft.take()) else { return };
        let crop = draft.crop.as_ref().map(|c| c.to_string_lossy().into_owned()).unwrap_or_default();
        let command =
            WindowCommand::CommentAdd { source: CommentSource::Browser, tab_id, what: draft.pick.what(), text: text.into(), crop, file: String::new(), line: 0, end_line: 0, hunk: String::new() };
        let id = self.id();
        self.link.send(out::window_command(&id, &command, true));
        self.asked.insert(id, Asked::Comment { tab_id, marker: draft.pick.marker(), crop: draft.crop });
        self.turn(cx);
    }

    fn answered(&mut self, asked: Asked, result: &CommandResult, cx: &mut Context<Self>) {
        match asked {
            Asked::Command if !result.ok && result.needs_confirmation.is_none() => self.effects.push(Effect::Toast(result.error.clone())),
            Asked::Command => {}
            Asked::Comment { tab_id, marker, .. } if result.ok && result.created_id != 0 => {
                if let Some(page) = self.pages.get_mut(&tab_id) {
                    page.overlay.mark(result.created_id, marker);
                }
            }
            Asked::Comment { crop, .. } => {
                remove(crop);
                if !result.ok {
                    self.effects.push(Effect::Toast(result.error.clone()));
                }
            }
            Asked::Popup(popup) => {
                if result.ok && result.created_id != 0 {
                    self.adopt(result.created_id, popup, cx);
                } else {
                    eprintln!("[browser] popup refused: {}", if result.error.is_empty() { "no tab" } else { &result.error });
                    self.unanswered(Asked::Popup(popup));
                }
                if self.popups().next().is_none() {
                    self.pages.values_mut().for_each(|p| p.held_back = false);
                }
            }
        }
        self.turn(cx);
    }

    /// The core made the popup's tab: it has its browser already.
    fn adopt(&mut self, tab_id: u64, popup: Popup, cx: &mut Context<Self>) {
        let session = self.pages.get(&popup.opener).map_or(0, |p| p.session);
        self.restore(tab_id, session, &popup.url, cx);
        let (pages, mut step) = self.split(cx);
        if let Some(act) = pages.get_mut(&popup.opener).and_then(|p| p.acts.iter_mut().find(|a| Some(a.id) == popup.act)) {
            act.popup = Some(tab_id);
        }
        let Some(page) = pages.get_mut(&tab_id).filter(|p| p.browser.is_none()) else {
            return self.unanswered(Asked::Popup(popup));
        };
        if page.session == 0 {
            page.session = session;
        }
        (page.channel, page.slot) = (popup.channel, popup.slot);
        page.adopt(popup.browser, step.now);
        for report in popup.reports {
            page.reported(report, &mut step);
        }
        self.watches.extend(popup.watch.map(|watch| (tab_id, watch)));
    }

    fn popup(&mut self, opener: BrowserId, browser: BrowserId, channel: u64, url: String, background: bool, cx: &mut Context<Self>) {
        if !self.linked {
            eprintln!("[browser] popup refused: there is no core to make its tab ({})", text::redacted(&url));
            self.effects.push(Effect::Toast("A popup could not open: Deckhand is not connected to its core".into()));
            return self.engine.close(browser);
        }
        let ring = self.ring(channel, cx);
        let page = self.pages.values().find(|p| p.browser == Some(opener));
        let (Some(page), Ok((slot, watch))) = (page, ring) else {
            eprintln!("[browser] popup refused: its tab is gone, or no frame channel is left ({})", text::redacted(&url));
            return self.engine.close(browser);
        };
        self.engine.set_ring(channel, slot.clone());
        self.engine.invalidate(browser);
        // an agent's opens behind, in the agent's own pane: an agent never changes what the user sees
        let act = page.acts.front();
        let pane = act.filter(|a| a.caller.kind == "panel").and_then(|a| self.session(page.session)?.panes.get(&a.caller.tab_id)).copied().unwrap_or(0);
        let (opener, act) = (page.tab_id, act.map(|a: &Act| a.id));
        let event = json!({ "browser_popup_open": { "opener": opener, "url": url, "background": background || act.is_some(), "pane": pane } });
        let id = self.id();
        self.link.send(out::tab_host_event(&id, &event.to_string(), true));
        self.asked.insert(id, Asked::Popup(Popup { browser, channel, slot, watch, url, opener, act, reports: Vec::new() }));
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
                turn |= self.downloads.update(id, state, received, total, &path, quarantined).is_some();
                continue;
            }
            let of_popup = self.asked.values_mut().find_map(|a| match a {
                Asked::Popup(p) if p.browser == id => Some(p),
                _ => None,
            });
            if let Some(popup) = of_popup {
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
            if let Some(view) = self.views.get(&page.tab_id) {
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
        let (ids, infos): (Vec<u64>, Vec<_>) = pages.values().filter_map(|p| Some((p.tab_id, p.info(&step)?))).unzip();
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
                eprintln!("[browser] tab {} unloaded (its page loads again when shown)", page.tab_id);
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

    fn load(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        // its own channel from now on, also if it came as a popup
        let ring = self.ring(tab_id, cx);
        let (pages, mut step) = self.split(cx);
        let Some(page) = pages.get_mut(&tab_id) else { return };
        let Ok((slot, watch)) = ring else {
            (page.waiting, page.message) = (false, NO_CHANNEL.into());
            return;
        };
        (page.channel, page.slot) = (tab_id, slot.clone());
        step.engine.set_ring(tab_id, slot);
        if page.open(&mut step).is_none() {
            step.engine.set_ring(tab_id, None);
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
            Some(watch) => drop(self.watches.insert(tab_id, watch)),
            None => drop(self.watches.remove(&tab_id)),
        }
    }

    // ---- a turn ----

    fn split<'a>(&'a mut self, cx: &App) -> (&'a mut BTreeMap<u64, Page>, Step<'a>) {
        let step = Step {
            engine: &*self.engine,
            now: cx.background_executor().now(),
            effects: &mut self.effects,
            next: &mut self.next,
            downloads: &mut self.downloads,
            places: &self.places,
            downloads_dir: &self.options.downloads_dir,
            sessions: &self.sessions,
            covered: self.covered,
            pictures: SHOTS_IN_FLIGHT.saturating_sub(self.writing.len() + self.pages.values().map(|p| p.agent.pictures()).sum::<usize>()),
        };
        (&mut self.pages, step)
    }

    /// Runs `f` on a tab's page. The caller takes a [`Self::turn`] after anything that may need one.
    pub(crate) fn with<R>(&mut self, tab_id: u64, cx: &App, f: impl FnOnce(&mut Page, &mut Step) -> R) -> Option<R> {
        let (pages, mut step) = self.split(cx);
        pages.get_mut(&tab_id).map(|page| f(page, &mut step))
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
        for effect in std::mem::take(&mut self.effects) {
            self.carry_out(effect, cx);
        }
        self.send_facts(cx);
        for (tab_id, view) in &self.views {
            if self.pages.get(tab_id).is_some_and(|p| p.visible) {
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
            Effect::Report(command) => self.link.send(out::tab_host_event("", &command.to_string(), true)),
            Effect::Finish { request_id, result, private } => self.finish(request_id, &result, private),
            Effect::Shot { request_id, tab_id, picture } => self.write_shot(request_id, tab_id, picture, cx),
            Effect::CallOffShots { tab_id, result } => {
                for request_id in self.call_off(|w| w.tab_id == tab_id) {
                    self.finish(request_id, &result, false);
                }
            }
            Effect::Toast(text) => cx.emit(BrowserTabsEvent::Toast(text)),
            Effect::OpenUrl(url) => cx.emit(BrowserTabsEvent::OpenUrl(url)),
            Effect::OpenFile(path) => cx.emit(BrowserTabsEvent::OpenFile(path)),
            Effect::Reveal(path) => cx.emit(BrowserTabsEvent::Reveal(path)),
            Effect::Draft(tab_id) => self.crop(tab_id),
        }
    }

    fn finish(&self, request_id: u64, result: &CommandResult, private: bool) {
        if request_id != 0 {
            self.link.send(out::tab_host_done(request_id, result, private));
        }
    }

    fn send_facts(&mut self, cx: &App) {
        let (pages, step) = self.split(cx);
        let facts: Vec<(u64, TabFacts)> = pages.values().map(|p| (p.tab_id, TabFacts { browser: Some(p.facts(&step)), page: p.state().into(), ..TabFacts::default() })).collect();
        for (tab_id, facts) in facts {
            if self.facts.get(&tab_id) != Some(&facts) {
                self.link.send(out::tab_facts(tab_id, Some(&facts)));
                self.facts.insert(tab_id, facts);
            }
        }
    }

    // ---- pictures ----

    fn write_shot(&mut self, request_id: u64, tab_id: u64, picture: Picture, cx: &mut Context<Self>) {
        if self.writing.len() >= SHOTS_IN_FLIGHT {
            return self.finish(request_id, &shots_busy(), false);
        }
        let n = self.shots.entry(tab_id).or_default();
        *n += 1;
        self.next_job += 1;
        let Picture { pixels, area: [x, y, w, h], scale, on_screen } = picture;
        let (n, job, dir, called_off) = (*n, self.next_job, shot::shots_dir(&self.options.data_dir), Arc::new(AtomicBool::new(false)));
        self.writing.push(Writing { job, request_id, tab_id, epoch: self.epoch, called_off: called_off.clone() });
        debug_assert!(self.writing.len() <= SHOTS_IN_FLIGHT);
        let written = cx.background_spawn(async move { shot::write_shot(&dir, tab_id, n, pixels, (w, h), &called_off) });
        cx.spawn(async move |tabs, cx| {
            let written = written.await;
            let answered = tabs.update(cx, |tabs, _| {
                let done_with = tabs.writing.extract_if(.., |w| w.job == job).next()?;
                if done_with.called_off.load(Ordering::SeqCst) || done_with.epoch != tabs.epoch {
                    return None;
                }
                let result = match &written {
                    Ok(Some((path, bytes))) => done(json!({
                        "path": path.to_string_lossy(), "w": w, "h": h, "bytes": bytes, "scale": scale, "rect": { "x": x, "y": y, "w": w, "h": h }, "on_screen": on_screen,
                    })),
                    Ok(None) => return None,
                    Err(e) => refused("write_failed", format!("the screenshot could not be written: {e}")),
                };
                tabs.finish(request_id, &result, false);
                Some(())
            });
            if !matches!(answered, Ok(Some(())))
                && let Ok(Some((path, _))) = written
            {
                remove(Some(path)); // nobody reads it
            }
        })
        .detach();
    }

    /// These screenshots are not to be. The requests nobody has ended yet.
    fn call_off(&self, which: impl Fn(&Writing) -> bool) -> Vec<u64> {
        self.writing.iter().filter(|w| which(w) && !w.called_off.swap(true, Ordering::SeqCst)).map(|w| w.request_id).collect()
    }

    /// Screenshots whose worker is not done.
    #[cfg(test)]
    pub(crate) fn writing(&self) -> usize {
        self.writing.len()
    }

    /// The picture of what was picked, from the frame on screen at the click.
    fn crop(&mut self, tab_id: u64) {
        let Some(page) = self.pages.get_mut(&tab_id) else { return };
        let (scale, zoom) = (page.view.1, page.zoom());
        let (Some(draft), Some(slot)) = (&mut page.overlay.draft, &page.slot) else { return };
        let ring = slot.ring();
        let area = ring.newest().and_then(|f| shot::frame_rect(Some(shot::with_margin(draft.pick.at.map(|v| v * zoom))), scale, (f.width, f.height)));
        let Some((pixels, [.., w, h])) = area.and_then(|area| Some((ring.read(area)?, area))) else { return };
        self.crops += 1;
        match shot::write_crop(&shot::crops_dir(&self.options.data_dir), self.crops, pixels, (w, h)) {
            Ok(path) => draft.crop = Some(path),
            Err(e) => eprintln!("[browser] a comment's picture could not be written: {e}"),
        }
    }
}

fn remove(file: Option<PathBuf>) {
    if let Some(file) = file {
        let _ = std::fs::remove_file(file);
    }
}

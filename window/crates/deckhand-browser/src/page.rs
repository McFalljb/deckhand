//! One browser tab's page: its browser, what that reported, the bars it puts up, and the user's
//! input into it (src/browser.odin, browser_nav.odin, browser_polish.odin). Its DevTools side is
//! `overlay.rs` (comment mode), `agent.rs` (reads) and `act.rs` (actions).

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

use deckhand_protocol::command::Command;
use deckhand_protocol::command::desk::Done;
use deckhand_protocol::command::pages::{BrowserAnswerPopup, BrowserNavigate, EditAction, PageState, PopupReply};
use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::id::{AskId, DownloadId, TabId};
use deckhand_protocol::message::{Final, PageNews};
use deckhand_protocol::number::Count;
use deckhand_protocol::text::{HostPath, Line, Text};
use deckhand_protocol::view::{BlockedPopup, BrowserTab, DownloadRow, PageAsks, PageDialog, PageFind, PagePermission};
use deckhand_shown::tabs::{BLANK, Key};
use deckhand_surfaces::{SurfaceLayout, SurfaceSlot};
use gpui_kit::{Keystroke, Modifiers};
use serde_json::{Value, json};

use crate::act::Act;
use crate::agent::Agent;
use crate::engine::{BrowserId, Report};
use crate::overlay::Overlay;
use crate::plan::{PageInfo, RING_SETTLE, ring_due, ring_size};
use crate::polish::{self, DIALOGS, Decision, DownloadState};
use crate::records::{By, PageIs};
use crate::step::{Effect, Step, remove_empty};
use crate::text;
use crate::{agent, keys};

pub const NOT_BUILT_IN: &str = "Browser not built in (a build without CEF)";
pub const WAITS: &str = "Too many open pages: this one opens when another closes";
pub const NOT_STARTED: &str = "The browser could not start (see the log)";
pub const NO_CHANNEL: &str = "The browser has no frame channel left (too many tabs)";
pub const NOT_OPENED: &str = "The browser could not open this page";
pub const CLOSED_ITSELF: &str = "The page closed itself";
const NOT_LOADED: &str = "The page isn't loaded.";

/// Bars that changed, or came on screen, this lately take no click: a page cannot put one under a
/// click meant for something else.
pub const BARS_GUARD: Duration = Duration::from_millis(500);
/// Blocked popups are told of at most this often.
const POPUP_EVERY: Duration = Duration::from_secs(1);
/// While DevTools is open: whether it still is.
const DEVTOOLS_LOOK: Duration = Duration::from_secs(1);

const RELOAD: i32 = 2;
const STOP: i32 = 3;

#[derive(Clone, Debug, PartialEq)]
pub struct Dialog {
    pub ask: AskId,
    pub kind: usize,
    pub message: String,
    pub default_text: String,
    pub origin: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Find {
    pub text: String,
    pub matches: i32,
    pub active: i32,
    /// its matches are being marked, and none is selected yet: whether to go forward then
    pub marking: Option<bool>,
}

/// What a right click hit.
#[derive(Clone, Debug, PartialEq)]
pub struct MenuAsk {
    pub flags: i32,
    pub edit: i32,
    pub link: String,
    /// page px
    pub at: (i32, i32),
}

/// Permission bits, and who asks.
#[derive(Clone, Debug, PartialEq)]
pub struct Permission {
    pub ask: AskId,
    pub bits: u32,
    pub origin: String,
}

/// A question gets an id of its own, that nobody can guess: an answer never goes to one that came later.
pub fn new_ask() -> AskId {
    use std::hash::{BuildHasher as _, Hasher as _};
    let n = std::hash::RandomState::new().build_hasher().finish(); // (made of the system's random bytes)
    AskId::here(n % 999_999_999_999_999_999 + 1)
}

/// The engine counts them, from 1.
pub fn download_id(id: u32) -> DownloadId {
    DownloadId::here(u64::from(id.max(1)))
}

/// What the page shows above itself, and how it is shown.
#[derive(Default)]
pub struct Bars {
    /// frames painted when its renderer died: a newer one is a live page again
    pub crashed: Option<u64>,
    pub dialog: Option<Dialog>,
    pub permission: Option<Permission>,
    pub find: Option<Find>,
    /// a download that waits for the user, and its name
    pub ask: Option<(u32, String)>,
    ask_said: bool,
    /// the refused popup the core has too: its question, and its address
    pub blocked: Option<(AskId, String)>,
    pub popups: usize,
    popup_url: String,
    popup_told: Option<Instant>,
    popup_due: bool,
    pub devtools: bool,
    /// Chromium's level
    pub zoom: f64,
    pub cursor: i32,
    pub tooltip: String,
    signature: String,
    changed: Option<Instant>,
}

/// What the page was told is down.
#[derive(Default)]
struct Held {
    keys: Vec<(i32, u16)>,
    /// CEF's button flags
    buttons: i32,
    modifiers: Modifiers,
}

/// What the core asked for is done, or (`None`) its answer comes later.
pub type Answer = Result<Option<Final>, Refusal>;

fn done() -> Answer {
    Ok(Some(Final::ok::<BrowserNavigate>(&Done {}))) // (the one word of all that have nothing to say)
}

pub struct Page {
    pub key: Key,
    pub is: PageIs,
    pub title: String,
    /// with its credentials: only for the engine
    pub url: String,
    pub loading: bool,
    pub can_back: bool,
    pub can_forward: bool,
    /// shown instead of the page ("" = none)
    pub message: String,
    /// restored or unloaded: its page opens when it is shown
    pub lazy: bool,
    /// no browser was free
    pub waiting: bool,
    /// the current core knows of this page (false between a lost link and `tell_again`, so an old store's page never reports to a new one)
    pub heard: bool,

    pub browser: Option<BrowserId>,
    pub channel: u64,
    pub slot: Option<SurfaceSlot>,
    pub shown: Instant,
    pub visible: bool,
    /// the view has the keyboard, in the active window
    pub keys_here: bool,
    /// ...and the engine was told
    pub focused: bool,
    pub hidden: bool,
    /// where the pane has it (None: never drawn), and logical px and scale as the engine has them
    pub layout: Option<SurfaceLayout>,
    pub view: ((i32, i32), f32),
    pub resized: Instant,
    pub painted: u64,
    paint: (u32, u32),
    pub paint_since: Instant,
    ring_generation: u32,
    last_ring: Instant,

    /// main-frame navigations that started, and new top documents
    pub navigations: u64,
    pub documents: u64,
    pub navigate_asked: Option<Instant>,
    /// the user's last click or activating key, unless a download used it up
    pub input_at: Option<Instant>,
    held: Held,
    /// the pointer's last place (page px)
    pub pointer: (i32, i32),
    pub bars: Bars,
    pub menu: Option<MenuAsk>,
    /// one of the tab's own menus is open over it
    pub menu_open: bool,
    /// the address field takes the keyboard when the tab is drawn
    pub focus_address: bool,

    calls: HashMap<i32, Call>,
    next_call: i32,
    pub next_act: u64,
    pub overlay: Overlay,
    pub agent: Agent,
    pub acts: VecDeque<Act>,
    /// when an agent's last action ended
    pub acted: Option<Instant>,
    /// where an agent's click went (page CSS px): a ring marks it for a moment
    pub mark: Option<(Instant, (f64, f64))>,
    no_file_dialogs: bool,
    #[cfg(feature = "test-hooks")]
    pub counts: crate::script::Counts,
}

/// Whose DevTools call it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    Nobody,
    /// Page.getFrameTree: the main frame, for our world on the page already there
    FrameTree,
    /// Page.createIsolatedWorld
    World,
    /// an agent's read, wait or screenshot
    Read(u64),
    /// an action's question
    Act(u64),
    /// one of an action's input events
    Input(u64),
}

impl Page {
    pub fn new(key: Key, is: PageIs, url: String, now: Instant) -> Self {
        Self {
            key,
            title: is.title.clone(),
            is,
            url,
            loading: false,
            can_back: false,
            can_forward: false,
            message: String::new(),
            lazy: false,
            waiting: false,
            heard: true,
            browser: None,
            channel: channel(key.tab),
            slot: None,
            shown: now,
            visible: false,
            keys_here: false,
            focused: false,
            hidden: false,
            layout: None,
            view: ((1024, 768), 2.0),
            resized: now,
            painted: 0,
            paint: (0, 0),
            paint_since: now,
            ring_generation: 0,
            last_ring: now,
            navigations: 0,
            documents: 0,
            navigate_asked: None,
            input_at: None,
            held: Held::default(),
            pointer: (0, 0),
            bars: Bars::default(),
            menu: None,
            menu_open: false,
            focus_address: false,
            calls: HashMap::new(),
            next_call: 0,
            next_act: 0,
            overlay: Overlay::default(),
            agent: Agent::default(),
            acts: VecDeque::new(),
            acted: None,
            mark: None,
            no_file_dialogs: false,
            #[cfg(feature = "test-hooks")]
            counts: crate::script::Counts::default(),
        }
    }

    pub fn state(&self) -> PageState {
        match () {
            () if self.bars.crashed.is_some() => PageState::Crashed,
            () if self.browser.is_some() => PageState::Open,
            () if self.waiting => PageState::Waiting,
            () if self.lazy => PageState::Unloaded,
            () if !self.message.is_empty() => PageState::Closed,
            () => PageState::Opening,
        }
    }

    /// The browser, once it exists.
    pub fn ready(&self, step: &Step) -> Option<BrowserId> {
        self.browser.filter(|id| step.engine.ready(*id))
    }

    pub fn info(&self, step: &Step) -> Option<PageInfo> {
        let live = self.browser.is_some();
        // (on screen, its page is made as large as its pane)
        let wants = !live && !(self.visible && self.laid_out().is_none()) && !self.lazy && (self.message.is_empty() || self.waiting);
        (live || wants).then(|| PageInfo { session: self.is.session.local.get(), live, wants, visible: self.visible, pinned: live && self.ready(step).is_none(), shown: self.shown })
    }

    fn laid_out(&self) -> Option<((i32, i32), f32)> {
        let l = self.layout.filter(|l| l.width > 0 && l.height > 0)?;
        Some((((l.width as f32 / l.scale) as i32, (l.height as f32 / l.scale) as i32), l.scale))
    }

    // ---- its browser ----

    /// Its page opens in a browser of its own. None: the engine has none to give.
    pub fn open(&mut self, step: &mut Step) -> Option<BrowserId> {
        debug_assert!(self.browser.is_none(), "one browser a tab");
        self.view = self.laid_out().unwrap_or(self.view);
        let id = step.engine.open(&self.url, self.view.0, self.view.1, self.channel)?;
        #[cfg(feature = "test-hooks")]
        self.counts.opened();
        self.adopt(id, step.now);
        Some(id)
    }

    /// The browser is this tab's from now on (a popup's comes with one).
    pub fn adopt(&mut self, id: BrowserId, now: Instant) {
        self.browser = Some(id);
        (self.waiting, self.lazy) = (false, false);
        self.message.clear();
        (self.painted, self.paint) = (0, (0, 0));
        (self.hidden, self.focused) = (false, false);
        self.resized = now;
    }

    /// Everything that was the browser's goes. The caller frees its frames.
    fn browser_gone(&mut self, step: &mut Step) {
        self.held = Held::default();
        (self.focused, self.hidden, self.no_file_dialogs) = (false, false, false);
        (self.loading, self.can_back, self.can_forward) = (false, false, false);
        let blocked = std::mem::take(&mut self.bars.blocked);
        self.bars = Bars { blocked, changed: Some(step.now), ..Bars::default() };
        self.menu = None;
        self.overlay.document_gone();
        self.overlay.installed = false;
        self.agent.recording_off();
        let lost: Vec<Call> = self.calls.drain().map(|(_, call)| call).collect();
        for call in lost {
            self.answered(call, Err("the page went away".into()));
        }
    }

    /// Its page goes; the tab keeps its address, and opens it again when it is shown.
    pub fn unload(&mut self, step: &mut Step) {
        if self.browser.is_some() {
            self.close_browser(step);
            self.lazy = true;
        }
    }

    fn close_browser(&mut self, step: &mut Step) {
        self.release_input(step);
        // forgotten first: what the engine says while it closes is not the page's doing
        if let Some(id) = self.browser.take() {
            step.engine.close(id);
        }
        step.engine.set_ring(self.channel, None);
        self.slot = None;
        self.browser_gone(step);
    }

    /// The tab closed: everyone who waited hears it.
    pub fn close(&mut self, step: &mut Step) {
        self.end_agents(step, ErrorCode::Gone, "The tab was closed.");
        self.overlay.draft = None;
        self.close_browser(step);
    }

    /// A page that closed itself, or could not open, opens again.
    fn reopen(&mut self) -> bool {
        if self.browser.is_some() || self.waiting || self.message.is_empty() || self.message == NOT_BUILT_IN {
            return false;
        }
        self.message.clear();
        true
    }

    fn go(&mut self, url: String, step: &mut Step) {
        self.url = url;
        match self.browser {
            Some(id) => step.engine.navigate(id, &self.url),
            None => drop(self.reopen()),
        }
    }

    // ---- what the engine says ----

    /// True: something changed that a step acts on, or a view shows.
    pub fn reported(&mut self, report: Report, step: &mut Step) -> bool {
        match report {
            Report::Painted(w, h) => {
                self.painted += 1;
                #[cfg(feature = "test-hooks")]
                self.counts.painted(self.slot.as_ref());
                let resized = self.paint != (w, h);
                self.paint_size((w, h), step.now);
                let back = self.bars.crashed.take_if(|at| self.painted > *at).is_some();
                return resized || back || self.painted == 1;
            }
            Report::RingLater { size, .. } => self.paint_size(size, step.now),
            Report::Title(title) => self.title = title,
            Report::Address(url) => self.url = url,
            Report::Nav { loading, can_back, can_forward } => (self.loading, self.can_back, self.can_forward) = (loading, can_back, can_forward),
            Report::Closed => {
                self.browser = None;
                step.engine.set_ring(self.channel, None);
                self.slot = None;
                self.browser_gone(step);
                self.message = CLOSED_ITSELF.into();
            }
            Report::PopupBlocked(url) => {
                self.bars.popups += 1;
                self.bars.popup_url = url;
                self.bars.popup_due = true;
            }
            Report::Devtools { call, ok, method, json } => {
                if call > 0 {
                    let Some(call) = self.calls.remove(&call) else { return false };
                    self.answered(call, if ok { Ok(json) } else { Err(error_text(&json)) });
                    self.overlay_answers(step);
                } else {
                    return self.devtools_event(&method, &json, step);
                }
            }
            Report::Cursor(kind) => self.bars.cursor = kind,
            Report::Tooltip(tip) => self.bars.tooltip = text::cut(&text::one_line(&tip), 300).into(),
            Report::ContextMenu { flags, edit, link } => {
                // the menu takes the input: the release may never reach the page
                self.release_button(2, step);
                // (an agent's right click has its event; the user gets no menu for it)
                if self.acts.is_empty() && !self.overlay.on && self.visible && !self.covered(step) {
                    self.menu = Some(MenuAsk { flags, edit, link, at: self.pointer });
                }
            }
            Report::Dialog { kind, message, default_text, origin } => {
                self.bars.dialog = Some(Dialog { ask: new_ask(), kind: kind.min(DIALOGS.len() - 1), message: text::cut(&message, 2000).into(), default_text, origin });
            }
            Report::DialogGone => self.bars.dialog = None,
            Report::Find { count, active, last } => {
                let Some(find) = &mut self.bars.find else { return false };
                find.matches = count;
                if active > 0 || count == 0 {
                    find.active = active.max(0);
                }
                if last
                    && let Some(forward) = find.marking.take().filter(|_| count > 0 && active == 0)
                    && let Some(id) = self.browser
                {
                    step.engine.find(id, &find.text, forward, true);
                }
            }
            Report::DownloadAsks { id, suggested } => self.download_asks(id, &suggested, step),
            Report::Permission(bits, origin) => self.bars.permission = (bits != 0).then(|| Permission { ask: new_ask(), bits, origin }),
            Report::Crashed(status) => {
                eprintln!("[browser] {}: the page's renderer died (status {status})", self.key.tab);
                self.bars.crashed = Some(self.painted);
                self.bars.tooltip.clear();
                if let Some(find) = &mut self.bars.find {
                    (find.matches, find.active) = (0, 0);
                }
            }
            Report::Navigated => {
                self.navigations += 1;
                if let (Some((ask, name)), Some(id)) = (self.bars.ask.take(), self.browser) {
                    step.engine.download_answer(id, ask, None);
                    eprintln!("[browser] download {ask} dropped: the page navigated ({name})");
                }
                (self.bars.popups, self.bars.popup_due) = (0, false);
            }
            Report::FileDialogCancelled => match self.acts.front_mut() {
                Some(act) => act.file_dialog = true,
                None => step.effects.push(Effect::Toast("A file chooser the agent's click opened was cancelled (agents upload through the upload bar)".into())),
            },
            // the tabs' (a popup makes one; a download outlives its own)
            Report::Popup { .. } | Report::Download { .. } => return false,
        }
        true
    }

    fn answered(&mut self, call: Call, reply: Result<String, String>) {
        match call {
            Call::Nobody => {}
            Call::FrameTree | Call::World => self.overlay.replies.push((call, reply)),
            Call::Read(id) => self.agent.read_answered(id, reply),
            Call::Act(id) | Call::Input(id) => {
                if let Some(act) = self.acts.iter_mut().find(|a| a.id == id) {
                    act.answered(call, reply);
                }
            }
        }
    }

    /// One DevTools call. False: it was not sent.
    pub fn call(&mut self, step: &Step, method: &str, params: Value, call: Call) -> bool {
        let Some(id) = self.browser else { return false };
        #[cfg(feature = "test-hooks")]
        self.counts.sent(method);
        self.next_call = self.next_call.checked_add(1).unwrap_or(1);
        let sent = step.devtools(id, &json!({ "id": self.next_call, "method": method, "params": params }));
        if sent && call != Call::Nobody {
            self.calls.insert(self.next_call, call);
        }
        sent
    }

    // ---- its frames ----

    fn paint_size(&mut self, size: (u32, u32), now: Instant) {
        if self.paint != size {
            (self.paint, self.paint_since) = (size, now);
        }
    }

    /// The ring follows the size the page is painted at.
    fn size_ring(&mut self, step: &mut Step) {
        let (Some(id), Some(slot)) = (self.browser, self.slot.clone()) else { return };
        let (generation, size) = {
            let ring = slot.ring();
            (ring.current(), ring.size().map_or((0, 0), |(w, h, _)| (w, h)))
        };
        if std::mem::replace(&mut self.ring_generation, generation) != generation {
            self.last_ring = step.now; // made for a paint, as it came
        }
        let Some(at) = ring_due(size, self.paint, self.paint_since, self.last_ring) else { return };
        if step.due(at) {
            self.last_ring = step.now;
            let made = slot.ring_mut().resize(ring_size(self.paint.0), ring_size(self.paint.1), self.view.1);
            self.ring_generation = slot.ring().current();
            if made {
                step.engine.invalidate(id);
            } else {
                step.due(step.now + RING_SETTLE);
            }
        }
    }

    /// Whether the engine paints the tab though the user does not see it.
    pub fn wakes(&self) -> bool {
        self.agent.shot_wakes() || self.acts.front().is_some_and(Act::wakes)
    }

    /// Shown, hidden, its size, the keyboard: what the engine must know.
    pub fn sync(&mut self, step: &mut Step) {
        let Some(id) = self.ready(step) else { return };
        self.sync_focus(step);
        let hidden = !self.visible && !self.wakes();
        if std::mem::replace(&mut self.hidden, hidden) != hidden {
            step.engine.set_hidden(id, hidden);
        }
        if let Some(view) = self.laid_out().filter(|_| self.visible)
            && view != self.view
        {
            self.resized = step.now;
            self.view = view;
            step.engine.resize(id, view.0, view.1);
        }
    }

    /// Something of Deckhand's is over the page, a menu of the tab's own too: it gets no input.
    pub fn covered(&self, step: &Step) -> bool {
        step.covered || self.menu_open
    }

    /// Only a page that is seen, focused and not covered has the keyboard.
    pub fn sync_focus(&mut self, step: &mut Step) {
        let focused = self.keys_here && self.visible && !self.covered(step);
        if self.focused != focused
            && let Some(id) = self.ready(step)
        {
            if !focused {
                self.release_input(step);
            }
            self.focused = focused;
            step.engine.focus(id, focused);
        }
    }

    // ---- every turn ----

    pub fn step(&mut self, step: &mut Step) {
        self.step_overlay(step);
        self.step_acts(step);
        self.step_agent(step);
        self.sync(step);
        self.size_ring(step);
        self.step_bars(step);
        // a file chooser an agent's click opens, or opened a moment ago, never shows
        let cancel = self.act_owns_choosers(step);
        if let Some(id) = self.browser
            && std::mem::replace(&mut self.no_file_dialogs, cancel) != cancel
        {
            step.engine.cancel_file_dialogs(id, cancel);
        }
    }

    fn step_bars(&mut self, step: &mut Step) {
        if self.bars.popup_due && self.bars.popup_told.is_none_or(|at| step.since(at, POPUP_EVERY)) {
            (self.bars.popup_due, self.bars.popup_told) = (false, Some(step.now));
            self.bars.blocked = Some((new_ask(), self.bars.popup_url.clone()));
            eprintln!("[browser] popup without a user gesture refused: {} ({} blocked)", text::redacted(&self.bars.popup_url), self.bars.popups);
        }
        if let Some(id) = self.ready(step).filter(|_| self.visible) {
            // Chromium keeps zoom per site: another tab, or a navigation, changes it
            self.bars.zoom = step.engine.zoom(id);
            self.bars.devtools = step.engine.devtools_open(id);
            if self.bars.devtools {
                step.due(step.now + DEVTOOLS_LOOK);
            }
        }
        if !self.visible {
            self.bars.changed = None;
            return;
        }
        let signature = self.bars_signature(step);
        if self.bars.changed.is_none() || signature != self.bars.signature {
            self.bars.signature = signature;
            self.bars.changed = Some(step.now);
        }
    }

    fn bars_signature(&self, step: &Step) -> String {
        let (b, download) = (&self.bars, step.downloads.bar(self.key).map(|d| (d.id, d.state)));
        format!("{:?} {:?} {:?} {:?} {} {:?} {download:?} {:?}", b.crashed, b.dialog, b.permission, b.ask, b.find.is_some(), b.blocked, self.upload_asking().map(|a| a.id))
    }

    /// Whether a click on the tab's bars counts now.
    pub fn bars_take_clicks(&self, now: Instant) -> bool {
        self.bars.changed.is_some_and(|at| now >= at + BARS_GUARD)
    }

    fn download_asks(&mut self, id: u32, suggested: &str, step: &mut Step) {
        let Some(browser) = self.browser else { return };
        let name = polish::safe_name(suggested);
        match polish::download_decision(&mut self.input_at, self.bars.ask.is_some(), step.downloads.going(self.key), step.now) {
            Decision::Refuse => {
                if !std::mem::replace(&mut self.bars.ask_said, true) {
                    eprintln!("[browser] {}: download refused ({name}): another one is waiting for an answer", self.key.tab);
                }
                step.engine.download_answer(browser, id, None);
            }
            Decision::Ask => {
                self.bars.ask = Some((id, name));
                self.bars.ask_said = false;
            }
            Decision::Go => {
                if let Err(why) = self.download_go(id, &name, step) {
                    eprintln!("[browser] download refused: {why}");
                }
            }
        }
    }

    fn download_go(&mut self, id: u32, name: &str, step: &mut Step) -> Result<(), String> {
        let Some(browser) = self.browser else { return Err(NOT_LOADED.into()) };
        let path = match polish::reserve(step.downloads_dir, name) {
            Ok(path) => path,
            Err(e) => {
                step.engine.download_answer(browser, id, None);
                return Err(format!("No place was found for {name:?} in the downloads folder: {e}"));
            }
        };
        step.downloads.add(self.key, id, path.clone());
        if !step.engine.download_answer(browser, id, Some(&path)) {
            remove_empty(&path);
            if let Some(d) = step.downloads.find(download_id(id)) {
                d.state = DownloadState::Failed;
            }
            return Err("The download is gone.".into());
        }
        Ok(())
    }

    /// The answer to a download that asks. `None`: that one doesn't ask here.
    pub fn answer_download(&mut self, id: DownloadId, allow: bool, step: &mut Step) -> Option<Answer> {
        let (ask, name) = self.bars.ask.take_if(|(ask, _)| download_id(*ask) == id)?;
        let Some(browser) = self.browser else { return Some(Err(Refusal::new(ErrorCode::NoPage, NOT_LOADED))) };
        if !allow {
            step.engine.download_answer(browser, ask, None);
            return Some(done());
        }
        Some(self.download_go(ask, &name, step).map_err(|why| Refusal::new(ErrorCode::NoAccess, why)).and_then(|()| done()))
    }

    // ---- commands ----

    /// Something the core wants of the tab. (It has checked who may.)
    pub fn command(&mut self, command: &Command, by: &By, call: u64, step: &mut Step) -> Answer {
        let nav = matches!(command, Command::BrowserNavigate(_) | Command::BrowserBack(_) | Command::BrowserForward(_) | Command::BrowserReload(_));
        if nav || matches!(command, Command::BrowserStop(_)) {
            self.agent.may(by)?;
        }
        let answer = self.run(command, by, call, step)?;
        if nav {
            self.navigate_asked = Some(step.now);
            self.agent.touch(by, agent::Doing::Driving, step.now);
        }
        Ok(answer)
    }

    fn run(&mut self, command: &Command, by: &By, call: u64, step: &mut Step) -> Answer {
        let no = |code, why: &str| Err(Refusal::new(code, why));
        let over = || Err(Refusal::new(ErrorCode::Gone, "The page doesn't ask that any more."));
        match command {
            // ---- what needs no page ----
            Command::BrowserNavigate(it) => {
                let url = text::normalize(it.url.as_str()).map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
                self.bars.blocked = None;
                self.go(url, step);
                done()
            }
            Command::BrowserReload(_) => {
                if let Some(id) = self.browser {
                    step.engine.history(id, RELOAD);
                } else if !self.reopen() {
                    return no(ErrorCode::NoPage, NOT_LOADED);
                }
                done()
            }
            Command::BrowserFindClose(_) => {
                if let Some(id) = self.browser {
                    step.engine.find(id, "", true, false);
                }
                self.bars.find = None;
                done()
            }
            // (a tab for it is the core's to make)
            Command::BrowserAnswerPopup(it) => {
                if self.bars.blocked.take_if(|(ask, _)| *ask == it.ask).is_none() {
                    return over();
                }
                (self.bars.popups, self.bars.popup_due) = (0, false);
                Ok(Some(Final::ok::<BrowserAnswerPopup>(&PopupReply { tab: None })))
            }
            Command::BrowserOpenOutside(_) => {
                let url = text::public(&self.url);
                if !text::external_ok(&url) {
                    return no(ErrorCode::NotNow, "Only web addresses, http and https, open in the default browser.");
                }
                step.effects.push(Effect::OpenUrl(url));
                done()
            }
            Command::BrowserStopAgent(_) => {
                self.stop_agents(step);
                done()
            }
            Command::BrowserTakeOver(it) => {
                self.take_over(it.on, step);
                done()
            }
            Command::BrowserAnswerUpload(it) => {
                if !self.answer_upload(it.ask, it.allow, step) {
                    return over();
                }
                done()
            }
            Command::BrowserRead(_) | Command::BrowserWait(_) | Command::BrowserScreenshot(_) | Command::BrowserConsole(_) | Command::BrowserNetwork(_) => self.agent_command(command, by, call, step),
            Command::BrowserClick(_)
            | Command::BrowserHover(_)
            | Command::BrowserScroll(_)
            | Command::BrowserType(_)
            | Command::BrowserPress(_)
            | Command::BrowserSelect(_)
            | Command::BrowserUpload(_) => self.act_command(command, by, call, step),
            // ---- what is asked of its browser ----
            command => {
                let Some(id) = self.browser else { return no(ErrorCode::NoPage, NOT_LOADED) };
                match command {
                    Command::BrowserBack(_) => step.engine.history(id, 0),
                    Command::BrowserForward(_) => step.engine.history(id, 1),
                    Command::BrowserStop(_) => step.engine.history(id, STOP),
                    Command::BrowserZoom(it) => {
                        self.bars.zoom = polish::zoom_next(step.engine.zoom(id), it.step);
                        step.engine.set_zoom(id, self.bars.zoom);
                    }
                    Command::BrowserFind(it) => {
                        let (text, forward) = (it.text.as_str(), it.back != Some(true));
                        let again = !text.is_empty() && self.bars.find.as_ref().is_some_and(|f| f.text == text);
                        if text.is_empty() {
                            step.engine.find(id, "", true, false);
                        } else {
                            // a new text's first request only marks; once it has, the next selects a match (`Report::Find`)
                            step.engine.find(id, text, forward, again);
                        }
                        let marking = (!again && !text.is_empty()).then_some(forward);
                        let kept = self.bars.find.take().filter(|_| again).unwrap_or_default();
                        self.bars.find = Some(Find { text: text.into(), marking, ..kept });
                    }
                    Command::BrowserAnswerDialog(it) => {
                        let text = it.text.as_ref().map_or("", Text::as_str);
                        if self.bars.dialog.as_ref().is_none_or(|d| d.ask != it.ask) || !step.engine.dialog_answer(id, it.accept, text) {
                            return over();
                        }
                        self.bars.dialog = None;
                    }
                    Command::BrowserAnswerPermission(it) => {
                        if self.bars.permission.as_ref().is_none_or(|p| p.ask != it.ask) || !step.engine.permission_answer(id, it.allow) {
                            return over();
                        }
                        self.bars.permission = None;
                    }
                    Command::BrowserEdit(it) => step.engine.edit(
                        id,
                        match it.action {
                            EditAction::Undo => 0,
                            EditAction::Redo => 1,
                            EditAction::Cut => 2,
                            EditAction::Copy => 3,
                            EditAction::Paste => 4,
                            EditAction::SelectAll => 5,
                        },
                    ),
                    Command::BrowserDevtools(it) if it.close == Some(true) => {
                        step.engine.devtools_close(id);
                        self.bars.devtools = false;
                    }
                    Command::BrowserDevtools(it) => {
                        if !step.engine.devtools_show(id, it.at.as_ref().map(|at| (at.x as i32, at.y as i32))) {
                            return no(ErrorCode::PageError, "The developer tools could not open.");
                        }
                        self.bars.devtools = true;
                    }
                    other => return Err(Refusal::new(ErrorCode::WrongKind, format!("{} is nothing that a browser tab does.", other.name().as_str()))),
                }
                done()
            }
        }
    }

    // ---- the user's input ----

    pub fn holds_button(&self) -> bool {
        self.held.buttons != 0
    }

    /// The user's own click or key: an agent that acts here stops until Hand back.
    fn user_input(&mut self, step: &mut Step) {
        if self.acts.front().is_some_and(|act| !act.asks_user()) {
            eprintln!("[browser] {}: the user's click or key while an agent acted: agents paused until Hand back", self.key.tab);
            self.take_over(true, step);
        }
    }

    pub fn mouse_down(&mut self, button: i32, clicks: usize, mods: Modifiers, step: &mut Step) {
        let Some(id) = self.browser.filter(|_| self.visible && !self.covered(step)) else { return };
        self.user_input(step);
        self.input_at = Some(step.now);
        self.held.buttons |= keys::button_flag(button);
        step.engine.mouse_click(id, self.pointer, keys::flags(mods) | self.held.buttons, button, false, clicks.max(1) as i32);
    }

    /// A press in the page has its release, wherever that is. False: it was not the page's.
    pub fn mouse_up(&mut self, button: i32, clicks: usize, mods: Modifiers, step: &mut Step) -> bool {
        let flag = keys::button_flag(button);
        let Some(id) = self.browser.filter(|_| self.held.buttons & flag != 0) else { return false };
        self.held.buttons &= !flag;
        step.engine.mouse_click(id, self.pointer, keys::flags(mods) | self.held.buttons, button, true, clicks.max(1) as i32);
        true
    }

    fn release_button(&mut self, button: i32, step: &mut Step) {
        self.mouse_up(button, 1, Modifiers::default(), step);
    }

    pub fn mouse_move(&mut self, mods: Modifiers, step: &Step) {
        if let Some(id) = self.browser.filter(|_| self.visible && (!self.covered(step) || self.holds_button())) {
            step.engine.mouse_move(id, self.pointer, keys::flags(mods) | self.held.buttons, false);
        }
    }

    pub fn mouse_leave(&mut self, step: &Step) {
        if let Some(id) = self.browser.filter(|_| !self.covered(step)) {
            step.engine.mouse_move(id, self.pointer, self.held.buttons, true);
        }
    }

    pub fn wheel(&mut self, delta: (i32, i32), mods: Modifiers, step: &Step) {
        if let Some(id) = self.browser.filter(|_| self.visible && !self.covered(step) && delta != (0, 0)) {
            step.engine.wheel(id, self.pointer, keys::flags(mods), delta);
        }
    }

    fn takes_keys(&self, step: &Step) -> Option<BrowserId> {
        self.browser.filter(|_| self.focused && self.visible && !self.covered(step))
    }

    /// True: the page took it. With ⌘ a key is Deckhand's.
    pub fn key_down(&mut self, key: &Keystroke, step: &mut Step) -> bool {
        let Some(id) = self.takes_keys(step).filter(|_| !key.modifiers.platform) else { return false };
        let flags = keys::flags(key.modifiers);
        if let Some((code, ch)) = keys::mac_key(key) {
            self.user_input(step);
            if matches!(key.key.as_str(), "enter" | "space") {
                self.input_at = Some(step.now);
            }
            self.held.keys.retain(|(held, _)| *held != code);
            self.held.keys.push((code, ch));
            step.engine.key(id, keys::RAW_DOWN, code, flags, ch);
        }
        match key.key.as_str() {
            "enter" => step.engine.key(id, keys::CHAR, 0, flags, 13),
            "tab" => step.engine.key(id, keys::CHAR, 0, flags, 9),
            _ => {
                for unit in key.key_char.iter().filter(|_| !key.modifiers.control).flat_map(|t| t.encode_utf16()).filter(|u| *u >= 0x20 && *u != 0x7f && !(0xF700..0xF900).contains(u)) {
                    step.engine.key(id, keys::CHAR, 0, flags, unit);
                }
            }
        }
        true
    }

    pub fn key_up(&mut self, key: &Keystroke, step: &Step) {
        let (Some(id), Some((code, ch))) = (self.browser, keys::mac_key(key)) else { return };
        // (one whose press went elsewhere is not the page's to know)
        if let Some(i) = self.held.keys.iter().position(|(held, _)| *held == code) {
            self.held.keys.swap_remove(i);
            step.engine.key(id, keys::UP, code, keys::flags(key.modifiers), ch);
        }
    }

    pub fn modifiers_changed(&mut self, now: Modifiers, step: &Step) {
        let before = std::mem::replace(&mut self.held.modifiers, now);
        if now.platform && !before.platform {
            self.release_keys(step); // macOS tells nobody of a key that goes up while ⌘ is down
        }
        let Some(id) = self.takes_keys(step) else { return };
        for (code, flag, down) in keys::modifier_keys(before, now) {
            if !down {
                if let Some(i) = self.held.keys.iter().position(|(held, _)| *held == code) {
                    self.held.keys.swap_remove(i);
                    step.engine.key(id, keys::UP, code, keys::flags(now), 0);
                }
            } else if !now.platform {
                self.held.keys.push((code, 0));
                step.engine.key(id, keys::RAW_DOWN, code, keys::flags(now) | flag, 0);
            }
        }
    }

    /// Text an input method made, all at once.
    pub fn insert_text(&mut self, text: &str, step: &mut Step) {
        if self.takes_keys(step).is_some() && !text.is_empty() {
            self.user_input(step);
            self.call(step, "Input.insertText", json!({ "text": text }), Call::Nobody);
        }
    }

    /// What an input method is still composing, `selected` in UTF-16 units ("": nothing any more).
    pub fn compose(&mut self, text: &str, selected: std::ops::Range<usize>, step: &mut Step) {
        if self.takes_keys(step).is_some() {
            self.user_input(step);
            self.call(step, "Input.imeSetComposition", json!({ "text": text, "selectionStart": selected.start, "selectionEnd": selected.end }), Call::Nobody);
        }
    }

    /// The Edit menu's, with the keyboard in the page.
    pub fn edit(&mut self, op: i32, step: &mut Step) -> bool {
        let Some(id) = self.takes_keys(step) else { return false };
        self.user_input(step);
        step.engine.edit(id, op);
        true
    }

    fn release_keys(&mut self, step: &Step) {
        for (code, ch) in std::mem::take(&mut self.held.keys) {
            if let Some(id) = self.browser {
                step.engine.key(id, keys::UP, code, 0, ch);
            }
        }
    }

    /// What was pressed in the page is let go.
    pub fn release_input(&mut self, step: &mut Step) {
        self.release_keys(step);
        for button in 0..3 {
            self.release_button(button, step);
        }
        self.held.modifiers = Modifiers::default();
    }

    // ---- what the core hears of it ----

    /// The one question that is on the page's bars. The next one comes after its answer.
    pub fn asks(&self) -> Option<PageAsks> {
        let b = &self.bars;
        if let Some(d) = &b.dialog {
            return Some(PageAsks::Dialog(PageDialog { ask: d.ask, kind: DIALOGS[d.kind], message: Text::new(&*d.message).expect("it was cut to 2,000 bytes"), origin: Line::cleaned(&d.origin) }));
        }
        if let Some(upload) = self.upload_asks() {
            return Some(PageAsks::Upload(upload));
        }
        let p = b.permission.as_ref()?;
        let what = polish::permission_names(p.bits).into_iter().map(Line::cleaned).collect();
        Some(PageAsks::Permission(PagePermission { ask: p.ask, what, origin: Line::cleaned(&p.origin) }))
    }

    /// All there is to tell of it. No address has the user's name and password in it.
    pub fn news(&self, step: &Step) -> PageNews {
        let b = &self.bars;
        let count = |n: i64| Count::default().plus(n.max(0) as u64);
        let row = |d: &polish::Download| DownloadRow {
            download: download_id(d.id),
            name: Line::cleaned(&d.name()),
            received: count(d.received),
            done: d.state == DownloadState::Done,
            path: d.path.to_str().and_then(|path| HostPath::new(path).ok()),
            total: (d.total > 0).then(|| count(d.total)),
            failed: match d.state {
                DownloadState::Cancelled => Some(Line::cleaned("It was cancelled.")),
                DownloadState::Failed => Some(Line::cleaned("It failed.")),
                DownloadState::Going | DownloadState::Done => None,
            },
            asks_first: None,
        };
        let asks = |(id, name): &(u32, String)| DownloadRow {
            download: download_id(*id),
            name: Line::cleaned(name),
            received: Count::default(),
            done: false,
            path: None,
            total: None,
            failed: None,
            asks_first: Some(true),
        };
        let downloads: Vec<DownloadRow> = step.downloads.of(self.key).filter(|d| !d.dismissed).map(row).chain(b.ask.as_ref().map(asks)).collect();
        let recording = self.agent.recording();
        let page = BrowserTab {
            url: text::public(&self.url),
            loading: self.loading,
            page: self.state(),
            private_page: false,
            per_cent_zoom: (polish::zoom_factor(b.zoom) * 100.0).round() as u16,
            error: (!self.message.is_empty()).then(|| Line::cleaned(&self.message)),
            can_go_back: Some(self.can_back),
            can_go_forward: Some(self.can_forward),
            downloads: (!downloads.is_empty()).then_some(downloads),
            agent: self.strip_shows().then(|| self.agent.by.agent()).flatten(),
            doing: self.agent_doing().map(Line::cleaned),
            taken_over: Some(self.agent.user_control),
            asks: self.asks(),
            popup: b.blocked.as_ref().map(|(ask, url)| BlockedPopup { ask: *ask, url: text::public(url) }),
            popups_blocked: (b.popups > 0).then_some(b.popups as u32),
            find: b.find.as_ref().map(|f| PageFind { text: Line::cleaned(&f.text), matches: f.matches.max(0) as u32, active: f.active.max(0) as u32 }),
            devtools: Some(b.devtools),
            recording: (!recording.is_empty()).then_some(recording),
        };
        PageNews { tab: self.key.tab, number: Count::default(), document: Count::default().plus(self.documents), title: self.title.clone(), page }
    }

    /// The address as people and agents see it: "" for a blank page.
    pub fn shown_address(&self) -> String {
        if self.url == BLANK { String::new() } else { text::public(&self.url) }
    }
}

/// The number of the frame channel that a tab's own browser has.
pub fn channel(tab: TabId) -> u64 {
    tab.local.get()
}

/// A DevTools error's own words.
fn error_text(json: &str) -> String {
    let message = serde_json::from_str::<Value>(json).ok().and_then(|v| v["message"].as_str().map(String::from));
    message.filter(|m| !m.is_empty()).unwrap_or_else(|| "error".into())
}

/// Runtime.evaluate's answer: its string value, or why there is none.
pub fn string_value(json: &str) -> Result<String, String> {
    let v = evaluated(json)?;
    v["result"]["value"].as_str().map(String::from).ok_or_else(|| "no value".into())
}

pub fn evaluated(json: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(json).map_err(|_| "unreadable reply")?;
    match v.get("exceptionDetails") {
        Some(e) => Err(e["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("exception").into()),
        None => Ok(v),
    }
}

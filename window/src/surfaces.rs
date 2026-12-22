//! What a tab shows, whatever its kind: terminals, files (editor, Markdown, diff, image), app tabs
//! and browser tabs, made on demand and fed from the core's link.
//!
//! One [`Surfaces`] a window. Its owner connects the [`CoreLink`] everything goes out through, then
//! says so ([`Surfaces::on_link_up`], [`Surfaces::on_link_lost`]); gives it every message and frame of
//! the link ([`Surfaces::handle_core_msg`], [`Surfaces::on_frame`]); puts [`Surfaces::mount`]'s view
//! in a pane; and says which tabs are on screen ([`Surfaces::set_visible`]). Which tabs there are is
//! the core's to say: its State stream (`state.full`, `state.delta`) restores them and closes them
//! here.

use std::cell::{Ref, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use deckhand_app_tab::{AppLink, AppTabEvent, AppTabView, AppTabs, AppTabsOptions, Launch};
use deckhand_browser::{BrowserLink, BrowserTabs, BrowserTabsEvent, BrowserTabsOptions, BrowserView, CommentRecord, SessionRecord, TabRecord};
use deckhand_core_client::env::Env;
use deckhand_editor::code_editor::CodeEditorView;
use deckhand_editor::diff_view::DiffView;
use deckhand_editor::doc_store::{DocStore, Document, StoreEvent};
use deckhand_editor::doc_sync::{DocCommand, DocRow, DocSink, SyncEvent};
use deckhand_editor::image_view::ImageView;
use deckhand_editor::markdown_view::{MarkdownEvent, MarkdownView};
use deckhand_kit::ThemeAppearance;
use deckhand_surfaces::FrameService;
use deckhand_terminal::{LinkTarget, Look, Outgoing, StreamState, TermPalette, TerminalEvent, TerminalOptions, TerminalView, grid::Metrics};
use deckhand_wire::facts::WindowFacts;
use deckhand_wire::msg::{PROTOCOL_VERSION, out};
use deckhand_wire::request::{WindowOp, WindowReply, WindowRequest};
use deckhand_wire::result::CommandResult;
use deckhand_wire::{CoreMsg, Frame, OwnedFrame, Transport};
use gpui_kit::prelude::*;
use gpui_kit::{AnyView, App, Context, Entity, EventEmitter, FocusHandle, Focusable, Subscription, Window, px};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use similar::TextDiff;

use crate::TEST_HOOKS;

/// The views' looks and keys. Once, after `gpui_kit::init`.
pub fn init(cx: &mut App) {
    deckhand_kit::init(cx);
    deckhand_editor::init(cx);
}

pub fn metal_device_registry_id() -> u64 {
    #[cfg(target_os = "macos")]
    {
        gpui_platform_apple::deckhand_metal::metal_handles().map_or(0, |h| h.device_registry_id)
    }
    #[cfg(not(target_os = "macos"))]
    {
        0
    }
}

// ---- the way out ----

/// The window's side of the core's link, shared by everything that sends. A send only queues for
/// the link's writer: it may come from the middle of any update.
#[derive(Default)]
pub struct CoreLink {
    transport: RefCell<Option<Arc<Transport>>>,
    /// window.facts as they are now, and as this link's core has them
    facts: RefCell<WindowFacts>,
    told: RefCell<Option<WindowFacts>>,
}

impl CoreLink {
    /// Another link, or none. Its core has none of the window's facts.
    pub fn connect(&self, transport: Option<Arc<Transport>>) {
        *self.transport.borrow_mut() = transport;
        *self.told.borrow_mut() = None;
    }

    /// False: there is no link.
    pub fn send(&self, message: &str) -> bool {
        self.transport.borrow().as_ref().is_some_and(|t| t.send_json(message).is_ok())
    }

    fn send_frame(&self, out: &Outgoing) {
        if let Some(t) = &*self.transport.borrow() {
            let _ = t.send(out.channel, out.kind, &out.payload); // a link that ended says so itself
        }
    }

    pub fn facts(&self) -> Ref<'_, WindowFacts> {
        self.facts.borrow()
    }

    /// Changes window.facts, and sends them when they are not what this link's core has.
    pub fn set_facts(&self, change: impl FnOnce(&mut WindowFacts)) {
        change(&mut self.facts.borrow_mut());
        let facts = self.facts.borrow();
        if self.told.borrow().as_ref() != Some(&*facts) && self.send(&out::facts(&facts)) {
            *self.told.borrow_mut() = Some(facts.clone());
        }
    }
}

struct Way(Rc<CoreLink>);

impl AppLink for Way {
    fn send(&self, message: String) {
        self.0.send(&message);
    }
    fn frame_service(&self, service: &FrameService) {
        self.0.set_facts(|f| (f.frames_service, f.frames_device) = (service.name.clone(), service.device));
    }
}

impl BrowserLink for Way {
    fn send(&self, message: String) {
        self.0.send(&message);
    }
}

impl DocSink for Way {
    fn send(&self, id: &str, command: &DocCommand) -> bool {
        self.0.send(&command.frame(id))
    }
}

// ---- State, as far as the surfaces need it ----

#[derive(Default, Deserialize)]
#[serde(default)]
struct StateMsg {
    /// state.full's
    state: BTreeMap<String, Box<RawValue>>,
    /// state.delta's: `null` is a section that went
    sections: BTreeMap<String, Box<RawValue>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct SessionRow {
    id: u64,
    machine: u64,
    title: String,
    active_tab: u64,
    comments: Vec<CommentRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct CommentRow {
    id: u64,
    source: String,
    tab_id: u64,
    what: String,
    text: String,
    crop: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SessionsSection {
    open_sessions: Vec<SessionRow>,
    current_session: u64,
    home: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ViewSection {
    home_open: bool,
    system_light: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SettingsSection {
    settings: SettingsRow,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SettingsRow {
    theme: String,
    appearance: String,
    agent_name: String,
    term_text_pt: f32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DocsSection {
    docs: Vec<DocRow>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct TabRow {
    id: u64,
    machine: u64,
    title: String,
    cwd: String,
    pane: u64,
    has_term: bool,
    /// a union: its one variant's name and fields
    kind: Option<BTreeMap<String, KindRow>>,
    live: LiveRow,
}

/// The fields of every kind that are needed here.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct KindRow {
    path: String,
    view: String,
    url: String,
    opened_by_name: String,
    argv: Vec<String>,
    cwd: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct LiveRow {
    app_connected: bool,
    pid: i64,
    held_term: u64,
}

/// What shows a tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    Terminal,
    Editor,
    Markdown,
    Image,
    /// a comparison, or a Changes tab's file
    Diff,
    App,
    Browser,
    /// drawn by the shell itself, or a newer core's
    Other,
}

impl TabRow {
    fn kind(&self) -> (&str, Option<&KindRow>) {
        self.kind.as_ref().and_then(|k| k.first_key_value()).map_or(("", None), |(name, fields)| (name, Some(fields)))
    }

    fn surface(&self) -> SurfaceKind {
        let (name, fields) = self.kind();
        match name {
            // (an agent's kinds: claude_tab carries Codex too, agy_tab and copilot_tab are their own)
            "pi_tab" | "shell_tab" | "agent_tab" | "claude_tab" | "agy_tab" | "copilot_tab" => SurfaceKind::Terminal,
            "browser_tab" => SurfaceKind::Browser,
            "app_tab" => SurfaceKind::App,
            "markdown_tab" => SurfaceKind::Markdown,
            "changes_tab" => SurfaceKind::Diff,
            "editor_tab" => match fields {
                Some(f) if !matches!(f.view.as_str(), "" | "file") => SurfaceKind::Diff,
                Some(f) if is_image(&f.path) => SurfaceKind::Image,
                _ => SurfaceKind::Editor,
            },
            _ => SurfaceKind::Other,
        }
    }

    /// Changes when the core has another terminal for the tab.
    fn program(&self) -> (bool, i64, u64) {
        (self.has_term, self.live.pid, self.live.held_term)
    }
}

fn is_image(path: &str) -> bool {
    let ext = std::path::Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "svg" | "ico" | "avif" | "tif" | "tiff")
}

/// The window's copy of those sections.
#[derive(Default)]
struct Replica {
    sessions: Vec<SessionRow>,
    /// by session
    tabs: BTreeMap<u64, Vec<TabRow>>,
    current: u64,
    home: u64,
    home_open: bool,
}

impl Replica {
    fn tab(&self, tab_id: u64) -> Option<&TabRow> {
        self.tabs.values().flatten().find(|t| t.id == tab_id)
    }

    /// 0: none.
    fn session_of(&self, tab_id: u64) -> u64 {
        self.all().find(|(_, t)| t.id == tab_id).map_or(0, |(s, _)| s.id)
    }

    /// Every tab of an open session, with it.
    fn all(&self) -> impl Iterator<Item = (&SessionRow, &TabRow)> {
        self.sessions.iter().flat_map(|s| self.tabs.get(&s.id).into_iter().flatten().map(move |t| (s, t)))
    }

    /// This Mac's: another machine's files, pages and apps are not here.
    fn local(&self) -> impl Iterator<Item = (&SessionRow, &TabRow)> {
        self.all().filter(|(s, t)| s.machine == 0 && t.machine == 0)
    }

    fn browser_sessions(&self) -> Vec<SessionRecord> {
        let session = |s: &SessionRow| {
            let tabs = self.tabs.get(&s.id).map_or(&[][..], Vec::as_slice);
            let browser = |t: &TabRow| {
                let (_, fields) = t.kind();
                let fields = fields.filter(|_| t.surface() == SurfaceKind::Browser)?;
                Some(TabRecord { tab_id: t.id, title: t.title.clone(), url: fields.url.clone(), opened_by: fields.opened_by_name.clone() })
            };
            let comment = |c: &CommentRow| CommentRecord { id: c.id, tab_id: c.tab_id, source: c.source.clone(), what: c.what.clone(), text: c.text.clone(), has_crop: !c.crop.is_empty() };
            SessionRecord {
                id: s.id,
                title: s.title.clone(),
                tabs: tabs.iter().filter_map(browser).collect(),
                panes: tabs.iter().map(|t| (t.id, t.pane)).collect(),
                comments: s.comments.iter().map(comment).collect(),
            }
        };
        self.sessions.iter().filter(|s| s.machine == 0).map(session).collect()
    }
}

fn read<T: DeserializeOwned>(name: &str, section: &RawValue) -> Option<T> {
    serde_json::from_str(section.get()).inspect_err(|e| eprintln!("Deckhand: the state's section {name} cannot be read: {e}")).ok()
}

// ---- files ----

#[derive(Clone)]
enum FileView {
    Editor(Entity<CodeEditorView>),
    Markdown(Entity<MarkdownView>),
    Image(Entity<ImageView>),
    /// against "head" or "disk"
    Compare(Entity<DiffView>, String),
}

/// A tab's file on screen.
struct Mounted {
    path: String,
    view: FileView,
    /// an image has none
    doc: Option<(Entity<Document>, Subscription)>,
}

/// Where a file is to be shown, until its text is there.
#[derive(Clone, Debug, Default, PartialEq)]
struct Goto {
    line: usize,
    column: usize,
    anchor: String,
}

/// What the core gave a Changes tab to show.
#[derive(Default)]
struct ChangesDiff {
    path: String,
    text: String,
}

/// The ids of the commands sent here for the user.
const ID_PREFIX: &str = "surface:";

// ---- the surfaces ----

pub struct SurfacesOptions {
    pub apps: AppTabsOptions,
    pub browser: BrowserTabsOptions,
    pub terminal: TerminalOptions,
}

impl SurfacesOptions {
    /// `display`: the screen's maximum frames per second and scale; `pane`: a pane's likely size.
    pub fn of_this_user(display: (u32, f32), pane: (f32, f32)) -> Self {
        let env = Env::process(TEST_HOOKS);
        #[cfg(unix)]
        let (home, data_dir) = (deckhand_core_client::paths::account_home(), deckhand_core_client::paths::data_dir(&env));
        #[cfg(not(unix))]
        let (home, data_dir) = (None::<String>, None);
        let home = PathBuf::from(env.get("HOME").filter(|h| !h.is_empty()).or(home).unwrap_or_default());
        let hook = |name: &str| if TEST_HOOKS { env.get(name).filter(|v| !v.is_empty()) } else { None };
        let test_mode = env.autotest();
        let data_dir = data_dir.unwrap_or_else(std::env::temp_dir);
        let shared = env.get("DECKHAND_CEF_SHARED_TEXTURE").or_else(|| env.get("PI_DESK_CEF_SHARED_TEXTURE"));
        let browser = BrowserTabsOptions {
            downloads_dir: if test_mode { data_dir.join("downloads") } else { home.join("Downloads") },
            off: env.get("DECKHAND_NO_CEF").is_some_and(|v| v == "1"),
            cpu_frames: shared.is_some_and(|v| v == "0"),
            no_network: hook("DECKHAND_CEF_OFFLINE").is_some(),
            test_pages: test_mode.then(|| PathBuf::from("tests/web")),
            data_dir: data_dir.clone(),
            home,
        };
        Self { apps: AppTabsOptions { data_dir, env: env.all(), display, pane_size: pane }, browser, terminal: TerminalOptions::default() }
    }
}

pub enum SurfacesEvent {
    Toast(String),
    /// A comment's marker on a page was clicked: it is edited in its session's list.
    #[allow(dead_code)] // for the shell: this window has no comment list yet
    EditComment {
        tab_id: u64,
        comment_id: u64,
    },
}

pub struct Surfaces {
    link: Rc<CoreLink>,
    docs: Entity<DocStore>,
    apps: Entity<AppTabs>,
    browsers: Entity<BrowserTabs>,
    terminals: HashMap<u64, Entity<TerminalView>>,
    /// a terminal's cells (device px)
    cell: [f32; 2],
    files: HashMap<u64, Mounted>,
    diffs: HashMap<u64, Entity<DiffView>>,
    changes: HashMap<u64, ChangesDiff>,
    /// why a diff's tab has none
    diff_notes: HashMap<u64, String>,
    /// the comparisons that wait for their other text
    comparing: HashSet<u64>,
    app_events: HashMap<u64, Subscription>,
    goto: HashMap<u64, Goto>,
    visible: HashSet<u64>,
    state: Replica,
    /// the tabs State last listed: one that is no longer there closed
    listed: BTreeSet<u64>,
    terminal: TerminalOptions,
    look: (String, String),
    system_light: bool,
    online: bool,
    next_command: u64,
    _events: [Subscription; 2],
}

impl EventEmitter<SurfacesEvent> for Surfaces {}

impl Surfaces {
    /// With no core yet: [`Self::on_link_up`] when there is one.
    pub fn new(link: Rc<CoreLink>, options: SurfacesOptions, cx: &mut Context<Self>) -> Self {
        let docs = cx.new(|_| DocStore::new(Way(link.clone())));
        let apps = cx.new(|cx| AppTabs::new(Way(link.clone()), options.apps, cx));
        let browsers = cx.new(|cx| BrowserTabs::new(Way(link.clone()), options.browser, cx));
        let _events = [
            cx.subscribe(&docs, |this, _, event, _| {
                let StoreEvent::Unsaved(paths) = event;
                this.link.set_facts(|f| f.unsaved.clone_from(paths));
            }),
            cx.subscribe(&browsers, |_, _, event, cx| {
                cx.emit(match event {
                    BrowserTabsEvent::Toast(text) => SurfacesEvent::Toast(text.clone()),
                    BrowserTabsEvent::EditComment { tab_id, comment_id } => SurfacesEvent::EditComment { tab_id: *tab_id, comment_id: *comment_id },
                });
            }),
        ];
        Self {
            link,
            docs,
            apps,
            browsers,
            terminals: HashMap::new(),
            cell: [0.0; 2],
            files: HashMap::new(),
            diffs: HashMap::new(),
            changes: HashMap::new(),
            diff_notes: HashMap::new(),
            comparing: HashSet::new(),
            app_events: HashMap::new(),
            goto: HashMap::new(),
            visible: HashSet::new(),
            state: Replica::default(),
            listed: BTreeSet::new(),
            terminal: options.terminal,
            look: Default::default(),
            system_light: false,
            online: false,
            next_command: 1,
            _events,
        }
    }

    /// What window.facts say of the surfaces; the other fields are the window's own.
    pub fn window_facts(&self, cx: &App) -> WindowFacts {
        let facts = self.link.facts();
        let device = if facts.frames_device == 0 { metal_device_registry_id() } else { facts.frames_device };
        WindowFacts { frames_service: facts.frames_service.clone(), frames_device: device, unsaved: self.docs.read(cx).unsaved().to_vec(), ..Default::default() }
    }

    // ---- the link ----

    /// The [`CoreLink`] has a core: State is asked for, and everything on screen goes on.
    /// `same_core`: the process that ran before the link was lost.
    pub fn on_link_up(&mut self, same_core: bool, cx: &mut Context<Self>) {
        self.on_link_lost(cx); // the old one's end may not have been heard of
        self.online = true;
        self.link.send(&out::state_subscribe());
        self.docs.update(cx, |d, cx| d.link_up(same_core, cx));
        self.browsers.update(cx, |b, cx| b.link_up(cx));
        for terminal in self.terminals.values() {
            terminal.update(cx, |t, cx| t.connected(cx));
        }
    }

    /// Unsaved text, pages and running apps stay; the next core's State says which tabs do.
    pub fn on_link_lost(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.online) {
            return;
        }
        self.docs.update(cx, |d, cx| d.link_lost(cx));
        self.browsers.update(cx, |b, cx| b.link_lost(cx));
        for terminal in self.terminals.values() {
            terminal.update(cx, |t, cx| t.disconnected(cx));
        }
    }

    /// The user's command (a click on a surface). A refusal is a toast.
    fn command(&mut self, command: Value) {
        let id = format!("{ID_PREFIX}{}", self.next_command);
        self.next_command += 1;
        self.link.send(&out::command(&id, &command.to_string(), true, ""));
    }

    /// A frame of a terminal's channel. False: nobody's (its view just went).
    pub fn on_frame(&mut self, frame: &OwnedFrame, cx: &mut Context<Self>) -> bool {
        let frame = Frame { channel: frame.channel, kind: frame.kind, payload: &frame.payload };
        self.terminals.values().any(|t| t.update(cx, |t, cx| t.on_frame(&frame, cx)))
    }

    /// A message of the core's. True: it was a surface's, and is dealt with; the owner still answers
    /// a window.request ([`Self::window_request`]).
    pub fn handle_core_msg(&mut self, msg: &CoreMsg, cx: &mut Context<Self>) -> bool {
        match msg {
            CoreMsg::State { full, text } => {
                self.on_state(*full, text, cx);
                true
            }
            CoreMsg::DocPatch(patch) => {
                self.docs.update(cx, |d, cx| d.on_patch(patch, cx));
                true
            }
            CoreMsg::Term { kind, text } => {
                self.on_term(kind, text, cx);
                true
            }
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } if id.starts_with(ID_PREFIX) => {
                if !result.ok && result.needs_confirmation.is_none() {
                    cx.emit(SurfacesEvent::Toast(result.error.clone()));
                }
                true
            }
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } => {
                self.docs.update(cx, |d, cx| d.on_result(id, result, cx)) || self.apps.update(cx, |a, cx| a.message(msg, cx)) || self.browsers.update(cx, |b, cx| b.message(msg, cx))
            }
            CoreMsg::TabHostCall { id, tab_id, command, .. } => {
                if !self.apps.update(cx, |a, cx| a.message(msg, cx)) && !self.browsers.update(cx, |b, cx| b.message(msg, cx)) {
                    let (result, changed) = self.tab_host(*tab_id, command, cx);
                    self.link.send(&out::tab_host_finished(id, &result, changed, false, 0));
                }
                true
            }
            CoreMsg::WindowRequest { request, .. } => {
                self.on_request(request, msg, cx);
                false
            }
            _ => false,
        }
    }

    /// A message [`CoreMsg::parse`] refused. A tab host call is answered all the same: the core waits
    /// for it.
    pub fn on_unreadable(&self, text: &str, why: &str) {
        eprintln!("Deckhand: a message of the core's cannot be read: {why}");
        let msg: Value = serde_json::from_str(text).unwrap_or_default();
        if msg["type"] == "tab_host.call"
            && let Some(id) = msg["id"].as_str().filter(|id| !id.is_empty())
        {
            self.link.send(&out::tab_host_finished(id, &CommandResult::fail(format!("the window cannot read the call: {why}")), false, false, 0));
        }
    }

    fn on_term(&mut self, kind: &str, text: &str, cx: &mut Context<Self>) {
        #[derive(Default, Deserialize)]
        #[serde(default)]
        struct Attached {
            channel: u64,
            error: Option<String>,
        }
        if self.terminals.values().any(|t| t.update(cx, |t, cx| t.on_json(text, cx))) || kind != "term.attached" {
            return;
        }
        // the answer to a view that went before it came: the core streams to nobody until it is told
        if let Ok(Attached { channel, error: None }) = serde_json::from_str(text)
            && channel != 0
        {
            self.link.send(&json!({ "v": PROTOCOL_VERSION, "type": "term.detach", "channel": channel }).to_string());
        }
    }

    /// The files' part of a tab host call. Every call is answered: the core waits for it.
    fn tab_host(&mut self, new_tab: u64, command: &Value, cx: &mut Context<Self>) -> (CommandResult, bool) {
        let Some((name, args)) = command.as_object().filter(|c| c.len() == 1).and_then(|c| c.iter().next()) else {
            return (CommandResult::fail("the window cannot read the call"), false);
        };
        let number = |k: &str| args[k].as_u64().unwrap_or(0);
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let goto = Goto { line: number("line") as usize, column: number("col") as usize, anchor: text("anchor") };
        let opened = || (CommandResult { created_id: new_tab, ..CommandResult::ok() }, true);
        match name.as_str() {
            "open_file" | "markdown_open" if new_tab == 0 => (CommandResult::fail("no tab for the file"), false),
            // its view is made when the tab is mounted
            "open_file" | "markdown_open" => {
                self.go_to(new_tab, goto, cx);
                opened()
            }
            "diff_file" if new_tab == 0 => (CommandResult::fail("no tab for the diff"), false),
            "diff_file" => {
                self.compare(new_tab, cx); // one that is there: again
                opened()
            }
            "markdown_scroll" if !goto.anchor.is_empty() => {
                self.go_to(number("tab_id"), goto, cx);
                (CommandResult::ok(), false)
            }
            "goto_line" if goto.line == 0 => (CommandResult::fail("line starts at 1"), false),
            "goto_line" => {
                self.go_to(number("tab_id"), goto, cx);
                (CommandResult::ok(), false)
            }
            // ⇧⌘-click on a terminal's link: a browser tab in the terminal's session
            "terminal_link" if new_tab == 0 || !self.browsers.read(cx).available() => {
                let data = serde_json::value::to_raw_value(&json!({ "code": "no_browser" })).ok();
                (CommandResult { data, ..CommandResult::fail("no browser here") }, false)
            }
            "terminal_link" => {
                self.browsers.update(cx, |b, cx| b.restore(new_tab, 0, &text("url"), cx));
                opened()
            }
            "request_cancel" => (CommandResult::fail("no running request with that id"), false),
            _ => (CommandResult::fail(format!("this window cannot do that yet: {name}")), false),
        }
    }

    fn on_request(&mut self, request: &WindowRequest, msg: &CoreMsg, cx: &mut Context<Self>) {
        let tab_id = request.tab_id;
        match request.op {
            WindowOp::AppBoxes => {
                self.apps.update(cx, |a, cx| a.message(msg, cx));
            }
            WindowOp::ViewOpen | WindowOp::ViewGoto => {
                self.browsers.update(cx, |b, cx| b.message(msg, cx));
                self.go_to(tab_id, Goto { line: usize::try_from(request.line).unwrap_or(0), column: 1, anchor: request.anchor.clone() }, cx);
            }
            WindowOp::ViewDrop => self.close_tab(tab_id, cx),
            WindowOp::ViewMoved => self.moved(tab_id, &request.path, cx),
            WindowOp::ChangesDiff => {
                if request.message.is_empty() {
                    self.diff_notes.remove(&tab_id);
                    self.changes.insert(tab_id, ChangesDiff { path: request.path.clone(), text: request.text.clone() });
                } else {
                    self.diff_notes.insert(tab_id, request.message.clone()); // (the last diff stays under it)
                }
                self.fill_diff(tab_id, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// The answer to a window.request that is a surface's to give. None: the owner's.
    pub fn window_request(&self, request: &WindowRequest, cx: &mut App) -> Option<WindowReply> {
        let terminal = self.terminals.get(&request.tab_id)?;
        match request.op {
            WindowOp::CopySelection => Some(WindowReply { ok: terminal.update(cx, |t, cx| t.copy(cx)), ..Default::default() }),
            WindowOp::TermFit => {
                let (cols, rows) = terminal.read(cx).terminal().map(|t| (t.cols(), t.rows()))?;
                Some(WindowReply { ok: true, cols, rows, cell: self.cell, ..Default::default() })
            }
            _ => None,
        }
    }

    // ---- State ----

    fn on_state(&mut self, full: bool, text: &str, cx: &mut Context<Self>) {
        let msg: StateMsg = match serde_json::from_str(text) {
            Ok(msg) => msg,
            Err(e) => return eprintln!("Deckhand: a state message cannot be read: {e}"),
        };
        if full {
            self.state = Replica::default();
        }
        let programs: HashMap<u64, _> = self.state.all().map(|(_, t)| (t.id, t.program())).collect();
        let (mut tabs, mut looks) = (full, false);
        for (name, section) in if full { &msg.state } else { &msg.sections } {
            match name.as_str() {
                "sessions" => {
                    let Some(s) = read::<SessionsSection>(name, section) else { continue };
                    (self.state.sessions, self.state.current, self.state.home) = (s.open_sessions, s.current_session, s.home);
                    tabs = true;
                }
                "view" => {
                    let Some(v) = read::<ViewSection>(name, section) else { continue };
                    self.state.home_open = v.home_open;
                    looks |= std::mem::replace(&mut self.system_light, v.system_light) != v.system_light;
                }
                "settings" => {
                    let Some(SettingsSection { settings }) = read(name, section) else { continue };
                    self.browsers.update(cx, |b, cx| b.set_agent_name(&settings.agent_name, cx));
                    self.set_text_size(settings.term_text_pt, cx);
                    let look = (settings.theme, settings.appearance);
                    looks |= self.look != look;
                    self.look = look;
                }
                "docs" => {
                    let Some(rows) = read::<DocsSection>(name, section) else { continue };
                    self.docs.update(cx, |d, cx| d.on_rows(&rows.docs, cx));
                }
                _ => {
                    let Some(session) = name.strip_prefix("tabs:").and_then(|s| s.parse().ok()) else { continue };
                    match read::<Option<Vec<TabRow>>>(name, section) {
                        Some(Some(rows)) => drop(self.state.tabs.insert(session, rows)),
                        Some(None) => drop(self.state.tabs.remove(&session)),
                        None => continue,
                    }
                    tabs = true;
                }
            }
        }
        if looks {
            let light = match self.look.1.as_str() {
                "light" => true,
                "dark" => false,
                _ => self.system_light,
            };
            let theme = self.look.0.clone();
            self.apply_theme(&theme, if light { ThemeAppearance::Light } else { ThemeAppearance::Dark }, cx);
        }
        if tabs {
            self.sync_tabs(&programs, cx);
        }
        cx.notify();
    }

    /// The tabs are State's: new ones are there to be shown, gone ones close.
    fn sync_tabs(&mut self, programs: &HashMap<u64, (bool, i64, u64)>, cx: &mut Context<Self>) {
        let now: BTreeSet<u64> = self.state.all().map(|(_, t)| t.id).collect();
        for tab_id in std::mem::replace(&mut self.listed, now.clone()).difference(&now) {
            self.drop_tab(*tab_id, false, cx); // nobody was asked: the core keeps unsaved text
        }
        self.browsers.update(cx, |b, cx| b.set_sessions(self.state.browser_sessions(), cx));
        self.apps.update(cx, |apps, cx| {
            for (s, t) in self.state.local().filter(|(_, t)| t.surface() == SurfaceKind::App) {
                let fields = t.kind().1.cloned().unwrap_or_default();
                // (who opened it is not in State: it counts as the user's)
                apps.restore(Launch { tab_id: t.id, session: s.id, title: t.title.clone(), argv: fields.argv, cwd: fields.cwd.into(), by_agent: false }, cx);
                apps.set_connected(t.id, t.live.app_connected, cx);
            }
        });
        for (tab_id, terminal) in &self.terminals {
            // another program in a tab whose terminal had ended
            if let Some(t) = self.state.tab(*tab_id)
                && t.has_term
                && programs.get(tab_id) != Some(&t.program())
                && self.online
                && terminal.read(cx).state() == StreamState::Closed
            {
                terminal.update(cx, |t, cx| t.connected(cx));
            }
        }
    }

    /// What shows the tab. None: State has no such tab.
    #[allow(dead_code)] // for the shell
    pub fn kind(&self, tab_id: u64) -> Option<SurfaceKind> {
        self.state.tab(tab_id).map(TabRow::surface)
    }

    /// The tab that has the user's focus in the session on screen (0: none).
    pub fn active_tab(&self) -> u64 {
        let session = if self.state.home_open { self.state.home } else { self.state.current };
        self.state.sessions.iter().find(|s| s.id == session).map_or(0, |s| s.active_tab)
    }

    // ---- looks ----

    pub fn apply_theme(&mut self, theme: &str, appearance: ThemeAppearance, cx: &mut Context<Self>) {
        deckhand_kit::apply_theme(theme, appearance, cx);
        self.terminal.palette = TermPalette::of(Look::from_name(theme).unwrap_or_default(), appearance == ThemeAppearance::Light);
        for terminal in self.terminals.values() {
            terminal.update(cx, |t, cx| t.set_palette(self.terminal.palette.clone(), cx));
        }
    }

    /// Settings.term_text_pt (0: the look's own).
    fn set_text_size(&mut self, points: f32, cx: &mut Context<Self>) {
        let size = if points > 0.0 { px(points) } else { TerminalOptions::default().font.size };
        if self.terminal.font.size != size {
            self.terminal.font.size = size;
            for terminal in self.terminals.values() {
                terminal.update(cx, |t, cx| t.set_font(self.terminal.font.clone(), cx));
            }
        }
    }

    /// The window's screen: its maximum frames per second, and its scale.
    pub fn set_display(&mut self, fps: u32, scale: f32, cx: &mut Context<Self>) {
        self.apps.update(cx, |a, cx| a.set_display(fps, scale, cx));
    }

    // ---- views ----

    /// The tab's view, by its kind in State. None: not a surface, or one this window can't show.
    pub fn mount(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        let row = self.state.tab(tab_id)?;
        let (path, compared) = row.kind().1.map(|f| (f.path.clone(), f.view.strip_prefix("diff_").map(str::to_owned))).unwrap_or_default();
        let (kind, local) = (row.surface(), self.state.local().any(|(_, t)| t.id == tab_id));
        Some(match kind {
            SurfaceKind::Terminal => self.mount_terminal(tab_id, window, cx).into(),
            _ if !local => return None,
            SurfaceKind::Editor => self.mount_editor(&path, tab_id, window, cx).into(),
            SurfaceKind::Markdown => self.mount_markdown(&path, tab_id, window, cx).into(),
            SurfaceKind::Image => self.mount_image(&path, tab_id, cx).into(),
            SurfaceKind::Diff => match compared {
                Some(against) => self.mount_comparison(&path, &against, tab_id, cx).into(),
                None => self.mount_diff(tab_id, cx).into(),
            },
            SurfaceKind::App => self.mount_app_tab(tab_id, cx)?.into(),
            SurfaceKind::Browser => self.mount_browser_tab(tab_id, cx)?.into(),
            SurfaceKind::Other => return None,
        })
    }

    /// The tab's terminal: its own copy of the core's, attached while the tab is visible.
    pub fn mount_terminal(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> Entity<TerminalView> {
        let metrics = Metrics::of(&self.terminal.font, window);
        self.cell = [metrics.cell_w, metrics.cell_h].map(|v| f32::from(v) * metrics.scale);
        if let Some(terminal) = self.terminals.get(&tab_id) {
            return terminal.clone();
        }
        let row = self.state.tab(tab_id);
        let options = TerminalOptions { local: row.is_none_or(|t| t.machine == 0), cwd: row.map(|t| t.cwd.clone()).filter(|c| !c.is_empty()).map(PathBuf::from), ..self.terminal.clone() };
        let link = self.link.clone();
        let terminal = cx.new(|cx| TerminalView::new(tab_id, options, move |out| link.send_frame(&out), window, cx).expect("memory for a terminal"));
        cx.subscribe(&terminal, move |this, _, event, _| {
            if let TerminalEvent::OpenLink { link, in_tab } = event {
                this.command(match link {
                    LinkTarget::Url(url) => json!({ "type": "terminal_link", "tab_id": tab_id, "url": url, "external": !in_tab }),
                    LinkTarget::File(f) => {
                        json!({ "type": "show_file", "path": f.path, "line": f.line.unwrap_or(0), "anchor": f.anchor.as_deref().unwrap_or_default(), "session": this.state.session_of(tab_id) })
                    }
                });
            }
        })
        .detach();
        if self.visible.contains(&tab_id) {
            terminal.update(cx, |t, cx| t.set_visible(true, cx));
        }
        self.terminals.insert(tab_id, terminal.clone());
        terminal
    }

    fn file(&self, path: &str, tab_id: u64) -> Option<&FileView> {
        self.files.get(&tab_id).filter(|m| m.path == path).map(|m| &m.view)
    }

    fn open_doc(&mut self, path: &str, tab_id: u64, cx: &mut Context<Self>) -> Entity<Document> {
        self.unmount_file(tab_id, false, cx);
        self.docs.update(cx, |d, cx| d.open(path, tab_id, cx))
    }

    fn insert_file(&mut self, path: &str, tab_id: u64, view: FileView, doc: Option<Entity<Document>>, cx: &mut Context<Self>) {
        let doc = doc.map(|doc| {
            let events = cx.subscribe(&doc, move |this, _, event, cx| this.on_doc(tab_id, event, cx));
            (doc, events)
        });
        self.files.insert(tab_id, Mounted { path: path.into(), view, doc });
        self.apply_goto(tab_id, cx);
    }

    fn on_doc(&mut self, tab_id: u64, event: &SyncEvent, cx: &mut Context<Self>) {
        let Some(Mounted { path, view, .. }) = self.files.get(&tab_id) else { return };
        match event {
            SyncEvent::Opened => {
                self.apply_goto(tab_id, cx);
                self.compare(tab_id, cx);
            }
            SyncEvent::Compared { against, text } => {
                if let FileView::Compare(_, mine) = view {
                    if mine == against {
                        self.show_comparison(tab_id, text.clone(), cx);
                    }
                    return;
                }
                // the changed-on-disk bar's Compare: nobody's comparison asked for it
                let asked = |id: &u64| self.files.get(id).is_some_and(|m| m.path == *path && matches!(&m.view, FileView::Compare(_, a) if a == against));
                if self.visible.contains(&tab_id) && !self.comparing.iter().any(asked) {
                    self.command(json!({ "type": "diff_file", "tab_id": tab_id, "against": against }));
                }
            }
            SyncEvent::Failed(why) | SyncEvent::Refused(why) if self.comparing.remove(&tab_id) => {
                self.diff_notes.insert(tab_id, why.clone());
                cx.notify();
            }
            _ => {}
        }
    }

    /// Asks for the other text of a comparison's tab, once its file is there.
    fn compare(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if let Some(Mounted { view: FileView::Compare(_, against), doc: Some((doc, _)), .. }) = self.files.get(&tab_id) {
            self.comparing.insert(tab_id);
            if doc.read(cx).sync().is_open() {
                doc.update(cx, |d, cx| d.act(cx, |s| s.compare(against)));
            }
        }
    }

    fn show_comparison(&mut self, tab_id: u64, base: String, cx: &mut Context<Self>) {
        let Some(Mounted { path, view: FileView::Compare(view, _), doc: Some((doc, _)) }) = self.files.get(&tab_id) else { return };
        // (after this event: the file's other tabs still ask who wanted it)
        let this = cx.weak_entity();
        cx.defer(move |cx| drop(this.update(cx, |this, _| this.comparing.remove(&tab_id))));
        let (view, path, text) = (view.downgrade(), path.clone(), doc.read(cx).sync().text().clone());
        let patch = cx.background_spawn(async move { TextDiff::from_lines(&base, &text.to_string()).unified_diff().to_string() });
        cx.spawn(async move |_, cx| {
            let patch = patch.await;
            let _ = view.update(cx, |v, cx| v.set_patch_for_path(&path, &patch, cx));
        })
        .detach();
        self.diff_notes.remove(&tab_id);
        cx.notify();
    }

    /// The file at `path` in the code editor. Views of one file share its document.
    pub fn mount_editor(&mut self, path: &str, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> Entity<CodeEditorView> {
        if let Some(FileView::Editor(view)) = self.file(path, tab_id) {
            return view.clone();
        }
        let doc = self.open_doc(path, tab_id, cx);
        let view = cx.new(|cx| CodeEditorView::new(doc.clone(), window, cx));
        self.insert_file(path, tab_id, FileView::Editor(view.clone()), Some(doc), cx);
        view
    }

    pub fn mount_markdown(&mut self, path: &str, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> Entity<MarkdownView> {
        if let Some(FileView::Markdown(view)) = self.file(path, tab_id) {
            return view.clone();
        }
        let doc = self.open_doc(path, tab_id, cx);
        let view = cx.new(|cx| MarkdownView::new(doc.clone(), window, cx));
        cx.subscribe(&view, move |this, _, event, _| {
            if let MarkdownEvent::LinkClicked(url) = event {
                this.command(json!({ "type": "markdown_follow", "tab_id": tab_id, "url": url.as_str() }));
            }
        })
        .detach();
        self.insert_file(path, tab_id, FileView::Markdown(view.clone()), Some(doc), cx);
        view
    }

    pub fn mount_image(&mut self, path: &str, tab_id: u64, cx: &mut Context<Self>) -> Entity<ImageView> {
        if let Some(FileView::Image(view)) = self.file(path, tab_id) {
            return view.clone();
        }
        self.unmount_file(tab_id, false, cx);
        let view = cx.new(|cx| ImageView::open(path, cx));
        self.insert_file(path, tab_id, FileView::Image(view.clone()), None, cx);
        view
    }

    /// The file at `path` as it is here, against "head" (git's HEAD) or "disk".
    pub fn mount_comparison(&mut self, path: &str, against: &str, tab_id: u64, cx: &mut Context<Self>) -> Entity<DiffView> {
        if let Some(FileView::Compare(view, shown)) = self.file(path, tab_id)
            && shown == against
        {
            return view.clone();
        }
        let doc = self.open_doc(path, tab_id, cx);
        let view = cx.new(|cx| DiffView::new("", cx));
        self.insert_file(path, tab_id, FileView::Compare(view.clone(), against.into()), Some(doc), cx);
        self.compare(tab_id, cx);
        view
    }

    /// A Changes tab's diff, as the core last gave it ([`Self::diff_note`]: why there is none).
    pub fn mount_diff(&mut self, tab_id: u64, cx: &mut Context<Self>) -> Entity<DiffView> {
        if let Some(view) = self.diffs.get(&tab_id) {
            return view.clone();
        }
        let view = cx.new(|cx| DiffView::new("", cx));
        self.diffs.insert(tab_id, view.clone());
        self.fill_diff(tab_id, cx);
        view
    }

    /// Why a tab that shows a diff has none (or an older one), to show over it.
    pub fn diff_note(&self, tab_id: u64) -> Option<&str> {
        self.diff_notes.get(&tab_id).map(String::as_str)
    }

    fn fill_diff(&self, tab_id: u64, cx: &mut App) {
        if let (Some(view), Some(shown)) = (self.diffs.get(&tab_id), self.changes.get(&tab_id)) {
            view.update(cx, |v, cx| v.set_patch_for_path(&shown.path, &shown.text, cx));
        }
    }

    /// None: the core has no such app tab.
    pub fn mount_app_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) -> Option<Entity<AppTabView>> {
        let view = self.apps.read(cx).view(tab_id)?.clone();
        self.app_events.entry(tab_id).or_insert_with(|| {
            cx.subscribe(&view, move |this, _, event, cx| match event {
                AppTabEvent::OpenLog(path) => this.command(json!({ "type": "show_file", "path": path, "session": this.state.session_of(tab_id) })),
                AppTabEvent::Failed(why) => cx.emit(SurfacesEvent::Toast(why.clone())),
                AppTabEvent::BoxPicked(_) => {} // a comment on it is the shell's to make
            })
        });
        Some(view)
    }

    /// None: the core has no such browser tab.
    pub fn mount_browser_tab(&self, tab_id: u64, cx: &App) -> Option<Entity<BrowserView>> {
        self.browsers.read(cx).view(tab_id).cloned()
    }

    /// Where a mounted tab takes the keyboard.
    pub fn focus_handle(&self, tab_id: u64, cx: &App) -> Option<FocusHandle> {
        if let Some(terminal) = self.terminals.get(&tab_id) {
            return Some(terminal.focus_handle(cx));
        }
        if let Some(Mounted { view, .. }) = self.files.get(&tab_id) {
            return Some(match view {
                FileView::Editor(v) => v.focus_handle(cx),
                FileView::Markdown(v) => v.focus_handle(cx),
                FileView::Image(v) => v.focus_handle(cx),
                FileView::Compare(v, _) => v.focus_handle(cx),
            });
        }
        let app = || self.apps.read(cx).view(tab_id).map(|v| v.focus_handle(cx));
        let browser = || self.browsers.read(cx).view(tab_id).map(|v| v.focus_handle(cx));
        self.diffs.get(&tab_id).map(|v| v.focus_handle(cx)).or_else(app).or_else(browser)
    }

    /// The tab came on screen, or left it: what is not seen streams, paints and is asked nothing.
    pub fn set_visible(&mut self, tab_id: u64, visible: bool, cx: &mut Context<Self>) {
        if visible {
            self.visible.insert(tab_id)
        } else {
            self.visible.remove(&tab_id)
        };
        if let Some(terminal) = self.terminals.get(&tab_id) {
            terminal.update(cx, |t, cx| t.set_visible(visible, cx));
        }
        if let Some(app) = self.apps.read(cx).view(tab_id).cloned() {
            app.update(cx, |a, cx| a.set_visible(visible, cx));
        }
        self.browsers.update(cx, |b, cx| b.set_visible(tab_id, visible, cx));
    }

    /// A dialog, a menu or another layer is over the panes: no page gets input.
    #[allow(dead_code)] // for the shell: this window opens no layer yet
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        self.browsers.update(cx, |b, cx| b.set_covered(covered, cx));
    }

    /// The tab closed, and the user agreed to lose what was not saved in it (the core asked).
    pub fn close_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        self.drop_tab(tab_id, true, cx);
    }

    fn drop_tab(&mut self, tab_id: u64, discard: bool, cx: &mut Context<Self>) {
        self.terminals.remove(&tab_id); // (its view detaches as it goes; see on_term)
        self.unmount_file(tab_id, discard, cx);
        self.diffs.remove(&tab_id);
        self.changes.remove(&tab_id);
        self.app_events.remove(&tab_id);
        self.goto.remove(&tab_id);
        self.visible.remove(&tab_id);
        self.apps.update(cx, |a, cx| a.close(tab_id, cx));
        self.browsers.update(cx, |b, cx| b.close(tab_id, cx));
        cx.notify();
    }

    fn unmount_file(&mut self, tab_id: u64, discard: bool, cx: &mut Context<Self>) {
        self.comparing.remove(&tab_id);
        self.diff_notes.remove(&tab_id);
        if let Some((doc, _)) = self.files.remove(&tab_id).and_then(|m| m.doc) {
            doc.update(cx, |d, cx| d.act(cx, |s| s.close_tab(tab_id, discard)));
        }
    }

    /// The tab's file is at `path` now. Its view is made again there; one with unsaved text stays as
    /// it is, on the old path, so that nothing typed is lost.
    fn moved(&mut self, tab_id: u64, path: &str, cx: &mut Context<Self>) {
        let Some(mounted) = self.files.get(&tab_id).filter(|m| m.path != path) else { return };
        if mounted.doc.as_ref().is_some_and(|(doc, _)| doc.read(cx).sync().dirty()) {
            cx.emit(SurfacesEvent::Toast(format!("{} moved, and has unsaved changes here: save it, or close its tab", mounted.path)));
            return;
        }
        self.unmount_file(tab_id, true, cx);
        cx.notify();
    }

    // ---- places in files ----

    fn go_to(&mut self, tab_id: u64, goto: Goto, cx: &mut Context<Self>) {
        if goto.line > 0 || !goto.anchor.is_empty() {
            self.goto.insert(tab_id, goto);
            self.apply_goto(tab_id, cx);
        }
    }

    /// Goes where the tab was asked to, once its text is there.
    fn apply_goto(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(Mounted { view, doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        if !doc.read(cx).sync().is_open() {
            return;
        }
        let Some(goto) = self.goto.remove(&tab_id) else { return };
        match view {
            FileView::Editor(view) => view.update(cx, |v, cx| v.go_to(goto.line, goto.column, cx)),
            FileView::Markdown(view) if !goto.anchor.is_empty() => {
                view.update(cx, |v, cx| v.scroll_to_heading(&goto.anchor, cx));
            }
            FileView::Markdown(view) => view.read(cx).source().clone().update(cx, |v, cx| v.go_to(goto.line, goto.column, cx)),
            FileView::Image(_) | FileView::Compare(..) => {}
        }
    }
}

#[cfg(all(test, unix))]
pub mod tests {
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    use deckhand_wire::Kind;
    use deckhand_wire::transport::Options;
    use gpui_kit::{AnyWindowHandle, Bounds, HeadlessAppContext, NoopTextSystem, Render, WindowBounds, WindowOptions, div, size};

    use super::*;

    /// The window's end of a link, and the core's.
    pub fn link_pair() -> (Arc<Transport>, Transport) {
        let (window, core) = UnixStream::pair().unwrap();
        let open = |sock| Transport::open(Box::new(sock), Options::default()).unwrap();
        (Arc::new(open(window)), open(core))
    }

    /// Nothing of this user's: no file, no browser, no program.
    pub fn options(dir: &std::path::Path) -> SurfacesOptions {
        SurfacesOptions {
            apps: AppTabsOptions { data_dir: dir.into(), env: Vec::new(), display: (60, 1.0), pane_size: (400.0, 300.0) },
            browser: BrowserTabsOptions { data_dir: dir.into(), home: dir.into(), downloads_dir: dir.into(), off: true, ..Default::default() },
            terminal: TerminalOptions::default(),
        }
    }

    struct Bare;

    impl Render for Bare {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    struct Desk {
        cx: HeadlessAppContext,
        window: AnyWindowHandle,
        surfaces: Entity<Surfaces>,
        link: Rc<CoreLink>,
        ends: (Arc<Transport>, Transport),
        toasts: Rc<RefCell<Vec<String>>>,
        dir: tempfile::TempDir,
    }

    impl Desk {
        /// With a core, whose State has been asked for.
        fn new() -> Self {
            let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
            let dir = tempfile::tempdir().unwrap();
            let link = Rc::new(CoreLink::default());
            let (surfaces, opening) = cx.update(|cx| {
                gpui_kit::init(cx);
                init(cx);
                let bounds = Bounds { origin: Default::default(), size: size(px(400.0), px(300.0)) };
                let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
                (cx.new(|cx| Surfaces::new(link.clone(), options(dir.path()), cx)), gpui_kit::open_window(opts, cx, |_, cx| cx.new(|_| Bare)))
            });
            cx.run_until_parked();
            let (window, _) = crate::app::ready(opening).unwrap();
            let toasts = Rc::new(RefCell::new(Vec::new()));
            let heard = toasts.clone();
            cx.update(|cx| {
                cx.subscribe(&surfaces, move |_, event, _| {
                    if let SurfacesEvent::Toast(text) = event {
                        heard.borrow_mut().push(text.clone());
                    }
                })
                .detach();
            });
            let mut desk = Self { cx, window, surfaces, link, ends: link_pair(), toasts, dir };
            desk.up(false);
            assert_eq!(types(&desk.sent()), ["state.subscribe"]);
            desk
        }

        fn up(&mut self, same_core: bool) {
            self.ends = link_pair();
            self.link.connect(Some(self.ends.0.clone()));
            self.with(|s, _, cx| s.on_link_up(same_core, cx));
        }

        fn lost(&mut self) {
            self.link.connect(None);
            self.with(|s, _, cx| s.on_link_lost(cx));
        }

        fn with<R>(&mut self, act: impl FnOnce(&mut Surfaces, &mut Window, &mut Context<Surfaces>) -> R) -> R {
            let surfaces = self.surfaces.clone();
            let done = self.cx.update_window(self.window, |_, window, cx| surfaces.update(cx, |s, cx| act(s, window, cx))).unwrap();
            self.cx.run_until_parked();
            done
        }

        fn hear(&mut self, message: Value) -> bool {
            let text = message.to_string();
            self.with(|s, _, cx| match CoreMsg::parse(&text) {
                Ok(msg) => s.handle_core_msg(&msg, cx),
                Err(why) => {
                    s.on_unreadable(&text, &why);
                    true
                }
            })
        }

        /// State of one session, 10, on screen, with these tabs.
        fn state(&mut self, tabs: Value) {
            let active = tabs[0]["id"].clone();
            let sessions = json!({"open_sessions": [{"id": 10, "machine": 0, "title": "s", "active_tab": active, "comments": []}], "current_session": 10, "home": 0});
            self.hear(json!({"type": "state.full", "version": 1, "state": {"sessions": sessions, "view": {"home_open": false}, "tabs:10": tabs}}));
        }

        /// The messages of channel 0 sent since the last call.
        fn sent(&mut self) -> Vec<Value> {
            self.cx.run_until_parked();
            self.link.send(r#"{"type":"barrier"}"#);
            let mut sent = Vec::new();
            loop {
                let frame = self.ends.1.recv_timeout(Duration::from_secs(5)).unwrap().expect("the barrier");
                if frame.channel != 0 {
                    continue;
                }
                let v: Value = serde_json::from_slice(&frame.payload).unwrap();
                if v["type"] == "barrier" {
                    return sent;
                }
                sent.push(v);
            }
        }

        fn commands(&mut self) -> Vec<Value> {
            self.sent().into_iter().filter(|m| m["type"] == "command").collect()
        }

        /// The core's answer to a command it was sent.
        fn answer(&mut self, to: &Value, result: Value) {
            assert!(self.hear(json!({"type": "result", "id": to["id"], "result": result})));
        }
    }

    fn types(sent: &[Value]) -> Vec<&str> {
        sent.iter().map(|m| m["type"].as_str().unwrap()).collect()
    }

    fn command_types(sent: &[Value]) -> Vec<&str> {
        sent.iter().map(|m| m["command"]["type"].as_str().unwrap()).collect()
    }

    fn shell(id: u64) -> Value {
        json!({"id": id, "machine": 0, "kind": {"shell_tab": {}}, "title": "zsh", "cwd": "/tmp", "pane": 1, "has_term": true, "live": {"pid": 100, "held_term": 1}})
    }

    fn file(id: u64, path: &str, view: &str) -> Value {
        json!({"id": id, "machine": 0, "kind": {"editor_tab": {"path": path, "view": view, "preview": false}}, "title": "f", "pane": 1})
    }

    fn opened(doc: u64, text: &str) -> Value {
        json!({"ok": true, "data": {"doc_id": doc, "rev": 1, "saved_rev": 1, "eol": "lf", "readonly": false, "dirty": false, "link_serial": "1", "mine_rev": 0, "history_rev": 0, "text": text}})
    }

    // A view that goes while its attach is unanswered can't detach a channel it never heard of.
    #[test]
    fn an_attach_answered_after_its_view_went_is_detached() {
        let mut desk = Desk::new();
        let attach = |desk: &mut Desk| {
            desk.state(json!([shell(7)]));
            desk.with(|s, window, cx| {
                s.set_visible(7, true, cx);
                s.mount(7, window, cx).unwrap();
            });
            let sent = desk.sent();
            assert_eq!(types(&sent), ["term.attach"]);
            sent[0]["id"].clone()
        };
        let attached = |id: &Value, channel: u64| json!({"type": "term.attached", "id": id, "tab_id": 7, "channel": channel, "offset": 0});
        let detached = |sent: Vec<Value>| sent.iter().filter(|m| m["type"] == "term.detach").map(|m| m["channel"].as_u64().unwrap()).collect::<Vec<_>>();

        // the user closes the tab, or State has it no more
        for (channel, by_state) in [(3, false), (4, true)] {
            let id = attach(&mut desk);
            if by_state {
                desk.state(json!([shell(8)]))
            } else {
                desk.with(|s, _, cx| s.close_tab(7, cx))
            }
            assert_eq!(detached(desk.sent()), [0u64; 0], "it has no channel yet");
            desk.hear(attached(&id, channel));
            assert_eq!(detached(desk.sent()), [channel]);
        }
        // no channel was opened: nothing to say
        let id = attach(&mut desk);
        desk.with(|s, _, cx| s.close_tab(7, cx));
        desk.hear(json!({"type": "term.attached", "id": id, "tab_id": 7, "error": "no such terminal"}));
        assert!(desk.sent().is_empty());
        // one that is there keeps its channel, takes its frames, and detaches as it goes
        let id = attach(&mut desk);
        desk.hear(attached(&id, 5));
        assert!(detached(desk.sent()).is_empty());
        let data = |channel| OwnedFrame { channel, kind: Kind::Data as u8, payload: b"hi".to_vec() };
        assert_eq!(desk.with(|s, _, cx| [s.on_frame(&data(5), cx), s.on_frame(&data(6), cx)]), [true, false]);
        desk.with(|s, _, cx| s.close_tab(7, cx));
        assert_eq!(detached(desk.sent()), [5]);
        // a tab mounted again before the first answer came keeps the second only
        let first = attach(&mut desk);
        desk.with(|s, _, cx| s.close_tab(7, cx));
        let second = attach(&mut desk);
        desk.hear(attached(&first, 6));
        desk.hear(attached(&second, 9));
        assert_eq!(detached(desk.sent()), [6]);
    }

    #[test]
    fn terminals_attach_again_on_a_new_link_and_to_a_new_program() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7)]));
        let terminal = desk.with(|s, window, cx| {
            s.set_visible(7, true, cx);
            s.mount_terminal(7, window, cx)
        });
        let id = desk.sent()[0]["id"].clone();
        desk.hear(json!({"type": "term.attached", "id": id, "tab_id": 7, "channel": 5}));
        desk.lost();
        desk.up(true);
        let sent = desk.sent();
        assert_eq!(types(&sent), ["state.subscribe", "term.attach"]);

        desk.hear(json!({"type": "term.attached", "id": sent[1]["id"], "tab_id": 7, "channel": 1}));
        desk.with(|s, _, cx| s.on_frame(&OwnedFrame { channel: 1, kind: Kind::Close as u8, payload: Vec::new() }, cx));
        assert_eq!(desk.cx.read_entity(&terminal, |t, _| t.state()), StreamState::Closed);
        desk.sent();
        desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"tabs:10": [shell(7)]}}));
        assert!(desk.sent().is_empty(), "the same program");
        let mut other = shell(7);
        other["live"]["pid"] = json!(101);
        desk.hear(json!({"type": "state.delta", "version": 3, "sections": {"tabs:10": [other]}}));
        assert_eq!(types(&desk.sent()), ["term.attach"], "restarted");
    }

    #[test]
    fn state_says_which_tabs_there_are_and_what_shows_them() {
        let mut desk = Desk::new();
        let agent = |id, kind: &str| json!({"id": id, "machine": 0, "kind": {kind: {}}, "pane": 1});
        let tabs = json!([
            agent(1, "pi_tab"), shell(2), agent(3, "claude_tab"), agent(4, "agy_tab"), agent(5, "copilot_tab"),
            file(6, "/p/a.rs", "file"), file(7, "/p/a.PNG", "file"), file(8, "/p/a.rs", "diff_head"),
            {"id": 9, "kind": {"changes_tab": {"root": "/p"}}}, {"id": 11, "kind": {"markdown_tab": {"path": "/p/a.md"}}},
            {"id": 12, "kind": {"browser_tab": {"url": "https://a.test"}}, "title": "A", "pane": 2},
            {"id": 13, "kind": {"app_tab": {"argv": ["/bin/false"], "cwd": "/p", "app_status": "exited", "exit_code": 1}}},
            {"id": 14, "kind": {"atlas_view_tab": {"view": "jobs"}}}, {"id": 15, "kind": null}, {"id": 16, "kind": {"tab_of_a_newer_core": {}}}
        ]);
        desk.state(tabs.clone());
        use SurfaceKind::*;
        let want = [
            (1, Terminal),
            (2, Terminal),
            (3, Terminal),
            (4, Terminal),
            (5, Terminal),
            (6, Editor),
            (7, Image),
            (8, Diff),
            (9, Diff),
            (11, Markdown),
            (12, Browser),
            (13, App),
            (14, Other),
            (15, Other),
            (16, Other),
        ];
        for (id, kind) in want {
            let (known, mounted) = desk.with(|s, window, cx| {
                let view = s.mount(id, window, cx);
                assert_eq!(view, s.mount(id, window, cx), "tab {id}: one view");
                assert_eq!(view.is_some(), s.focus_handle(id, cx).is_some(), "tab {id}");
                (s.kind(id), view.is_some())
            });
            assert_eq!((known, mounted), (Some(kind), kind != Other), "tab {id}");
        }
        assert_eq!(desk.with(|s, window, cx| (s.active_tab(), s.kind(99), s.mount(99, window, cx))), (1, None, None));

        // a hub's mirror of another machine: its terminals only
        let mut away = tabs.clone();
        away.as_array_mut().unwrap().iter_mut().for_each(|t| t["machine"] = json!(2));
        desk.state(json!([]));
        desk.state(away);
        for (id, kind) in want {
            assert_eq!(desk.with(|s, window, cx| s.mount(id, window, cx).is_some()), kind == Terminal, "tab {id}");
        }
        // a session that closed: its section is null
        desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"sessions": {"open_sessions": []}, "tabs:10": null}}));
        desk.with(|s, window, cx| {
            assert!(s.terminals.is_empty() && s.files.is_empty() && s.diffs.is_empty() && s.app_events.is_empty());
            assert_eq!((s.active_tab(), s.mount(1, window, cx)), (0, None));
        });
    }

    #[test]
    fn unsaved_text_outlives_the_link_and_the_core() {
        let mut desk = Desk::new();
        desk.state(json!([file(6, "/p/a.rs", "file"), file(7, "/p/a.rs", "file")]));
        let editor = desk.with(|s, window, cx| {
            s.mount(7, window, cx);
            s.mount_editor("/p/a.rs", 6, window, cx)
        });
        let sent = desk.commands();
        assert_eq!(command_types(&sent), ["doc_open"], "one document, however many tabs");
        desk.answer(&sent[0], opened(3, "one\ntwo\n"));
        let doc = desk.with(|s, _, cx| s.docs.read(cx).get("/p/a.rs", cx).unwrap());
        desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [{"id": 3, "rev": 1, "saved_rev": 1}]}}}));
        assert!(!desk.cx.read_entity(&doc, |d, _| d.sync().dirty()));

        desk.with(|_, window, cx| {
            let handle = editor.focus_handle(cx);
            window.focus(&handle, cx);
        });
        let window = desk.window;
        desk.cx
            .update_window(window, |_, _, cx| {
                doc.update(cx, |d, cx| {
                    d.act(cx, |s| {
                        let view = s.add_view();
                        assert!(s.local_edit(view, vec![deckhand_editor::ops::Op { at: 0, del: 0, ins: "zero ".into() }], Instant::now()));
                    })
                })
            })
            .unwrap();
        desk.cx.run_until_parked();
        let facts = |desk: &mut Desk| desk.sent().into_iter().filter(|m| m["type"] == "window.facts").map(|m| m["facts"]["unsaved"].clone()).collect::<Vec<_>>();
        assert_eq!(facts(&mut desk), [json!(["/p/a.rs"])]);

        for same_core in [true, false] {
            desk.lost();
            assert_eq!(desk.with(|s, _, cx| s.window_facts(cx).unsaved), ["/p/a.rs"]);
            desk.up(same_core);
            desk.link.set_facts(|_| {});
            assert_eq!(facts(&mut desk), [json!(["/p/a.rs"])], "a new link's core is told");
            assert!(desk.cx.read_entity(&doc, |d, _| d.sync().text().to_string().starts_with("zero one")));
        }
    }

    #[test]
    fn files_open_at_the_line_asked_for() {
        let mut desk = Desk::new();
        let call = |id: &str, tab_id: u64, command: Value| json!({"type": "tab_host.call", "id": id, "request_id": 0, "tab_id": tab_id, "caller": {"kind": "ui"}, "command": command});
        // the core makes the tab only once the window said it is open
        desk.hear(call("h1", 6, json!({"open_file": {"path": "/p/a.rs", "line": 3, "col": 2, "session": 10}})));
        let sent = desk.sent();
        assert_eq!((types(&sent), &sent[0]["id"], &sent[0]["result"]["created_id"]), (vec!["finished"], &json!("h1"), &json!(6)));
        desk.state(json!([file(6, "/p/a.rs", "file")]));
        let editor = desk.with(|s, window, cx| s.mount_editor("/p/a.rs", 6, window, cx));
        assert!(desk.with(|s, _, _| s.goto.contains_key(&6)), "its text is not there yet");
        let open = desk.commands().remove(0);
        desk.answer(&open, opened(3, "one\ntwo\nthree\n"));
        assert!(desk.with(|s, _, _| s.goto.is_empty()));
        let caret = |desk: &mut Desk| desk.cx.read_entity(&editor, |e, cx| e.editor().read(cx).selected_range().start);
        assert_eq!(caret(&mut desk), 9);
        desk.hear(call("h2", 0, json!({"goto_line": {"tab_id": 6, "line": 2, "col": 0}})));
        assert_eq!(caret(&mut desk), 4);
        desk.hear(json!({"type": "window.request", "id": "", "request": {"op": "view_goto", "tab_id": 6, "line": 1}}));
        assert_eq!(caret(&mut desk), 0);
    }

    // The core waits 10 s for a call's answer: every one gets one, and exactly one.
    #[test]
    fn every_tab_host_call_is_answered_once() {
        let mut desk = Desk::new();
        desk.state(json!([shell(1), file(6, "/p/a.rs", "file")]));
        let calls = [
            "open_file",
            "markdown_open",
            "markdown_scroll",
            "goto_line",
            "diff_file",
            "terminal_link",
            "request_cancel",
            "reload_file",
            "save_file",
            "changes_open",
            "browser_open",
            "browser_navigate",
            "browser_read",
            "browser_click",
            "browser_tabs",
            "new_app_tab",
            "app_restart",
            "app_input",
            "app_call",
            "app_screenshot",
            "a_command_of_a_newer_core",
        ];
        for name in calls {
            for tab_id in [0, 20] {
                desk.hear(json!({"type": "tab_host.call", "id": "h", "request_id": 4, "tab_id": tab_id, "caller": {"kind": "ui"}, "command": {name: {"tab_id": 6}}}));
                let sent = desk.sent();
                assert_eq!(sent.iter().filter(|m| m["type"] == "finished" && m["id"] == "h").count(), 1, "{name} {tab_id}: {sent:?}");
            }
        }
        for unreadable in [json!({"type": "tab_host.call", "id": "h", "command": {"goto_line": {}}}), json!({"type": "tab_host.call", "id": "h", "caller": {"kind": "ui"}, "command": 5})] {
            desk.hear(unreadable);
            let sent = desk.sent();
            assert_eq!((sent.len(), &sent[0]["id"], &sent[0]["result"]["ok"]), (1, &json!("h"), &json!(false)));
        }
    }

    #[test]
    fn a_comparison_asks_for_the_other_text_and_the_bars_compare_opens_one() {
        let mut desk = Desk::new();
        desk.state(json!([file(6, "/p/a.rs", "file"), file(8, "/p/a.rs", "diff_disk")]));
        desk.with(|s, window, cx| {
            s.set_visible(6, true, cx);
            s.mount(6, window, cx);
            s.mount(8, window, cx);
        });
        let open = desk.commands().remove(0);
        desk.answer(&open, opened(3, "one\ntwo\n"));
        let open = desk.commands().remove(0);
        assert_eq!((&open["command"]["type"], &open["command"]["tab_id"]), (&json!("doc_open"), &json!(8)), "the other tab's");
        desk.answer(&open, opened(3, "one\ntwo\n"));
        let sent = desk.commands();
        assert_eq!((command_types(&sent), &sent[0]["command"]["against"]), (vec!["doc_compare"], &json!("disk")));
        desk.answer(&sent[0], json!({"ok": true, "data": {"against": "disk", "text": "one\n2\n"}}));
        assert!(desk.commands().is_empty(), "its own answer opens nothing");
        let view = desk.with(|s, _, cx| s.mount_comparison("/p/a.rs", "disk", 8, cx));
        let changed = |desk: &mut Desk| desk.cx.read_entity(&view, |v, _| v.hunks().iter().map(|h| h.patch.clone()).collect::<String>());
        assert!(changed(&mut desk).contains("-2\n+two\n"), "{}", changed(&mut desk));

        // the bar's button, in the file's own tab
        let doc = desk.with(|s, _, cx| s.docs.read(cx).get("/p/a.rs", cx).unwrap());
        desk.cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.compare("disk"))));
        let asked = desk.commands().remove(0);
        desk.answer(&asked, json!({"ok": true, "data": {"against": "disk", "text": "1\ntwo\n"}}));
        let sent = desk.commands();
        assert_eq!(sent.iter().map(|m| &m["command"]).collect::<Vec<_>>(), [&json!({"type": "diff_file", "tab_id": 6, "against": "disk"})]);
        assert!(changed(&mut desk).contains("-1\n+one\n"), "the comparison has the new text too");
        desk.answer(&sent[0], json!({"ok": false, "error": "no room"}));
        assert_eq!(*desk.toasts.borrow(), ["no room"]);

        // asked again; there is none now
        desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 8, "caller": {"kind": "ui"}, "command": {"diff_file": {"tab_id": 6, "against": "disk"}}}));
        let again = desk.commands().remove(0);
        assert_eq!(again["command"]["type"], "doc_compare");
        desk.answer(&again, json!({"ok": false, "error": "the file is gone"}));
        assert_eq!(desk.with(|s, _, _| s.diff_note(8).map(str::to_owned)).as_deref(), Some("the file is gone"));
    }

    #[test]
    fn window_requests_reach_their_surface() {
        let mut desk = Desk::new();
        let path = desk.dir.path().join("a.md").to_string_lossy().into_owned();
        desk.state(json!([{"id": 9, "kind": {"changes_tab": {"root": "/p"}}}, {"id": 11, "kind": {"markdown_tab": {"path": path}}}, shell(7)]));
        let ask = |desk: &mut Desk, request: Value| {
            assert!(!desk.hear(json!({"type": "window.request", "id": "q", "request": request})), "the owner answers");
        };
        // a diff that comes before its view, a message, then a diff again
        ask(&mut desk, json!({"op": "changes_diff", "tab_id": 9, "path": "a.rs", "text": "@@ -1 +1 @@\n-a\n+b\n"}));
        let view = desk.with(|s, _, cx| s.mount_diff(9, cx));
        assert_eq!(desk.cx.read_entity(&view, |v, _| v.hunks().len()), 1);
        ask(&mut desk, json!({"op": "changes_diff", "tab_id": 9, "path": "a.rs", "text": "", "message": "Binary file"}));
        assert_eq!(desk.with(|s, _, cx| (s.diff_note(9).map(str::to_owned), view.read(cx).hunks().len())), (Some("Binary file".into()), 1));
        ask(&mut desk, json!({"op": "changes_diff", "tab_id": 9, "path": "b.rs", "text": "@@ -1 +1 @@\n-a\n+b\n@@ -9 +9 @@\n-a\n+b\n"}));
        assert_eq!(desk.with(|s, _, cx| (s.diff_note(9).map(str::to_owned), view.read(cx).hunks().len())), (None, 2));

        // a moved file is shown again where it is, unless that would lose what was typed
        desk.with(|s, window, cx| drop(s.mount(11, window, cx)));
        ask(&mut desk, json!({"op": "view_moved", "tab_id": 11, "path": path}));
        assert!(desk.with(|s, _, _| s.files.contains_key(&11)), "it did not move");
        ask(&mut desk, json!({"op": "view_moved", "tab_id": 11, "path": "/p/b.md"}));
        assert!(!desk.with(|s, _, _| s.files.contains_key(&11)));

        // no terminal, no selection; another op is the owner's
        let answer = |desk: &mut Desk, op: &str| {
            let request: WindowRequest = serde_json::from_value(json!({"op": op, "tab_id": 7})).unwrap();
            desk.with(|s, _, cx| s.window_request(&request, cx).map(|r| r.ok))
        };
        assert_eq!(answer(&mut desk, "copy_selection"), None);
        desk.with(|s, window, cx| drop(s.mount(7, window, cx)));
        assert_eq!(["copy_selection", "term_fit", "open_url"].map(|op| answer(&mut desk, op)), [Some(false), None, None]);
        ask(&mut desk, json!({"op": "view_drop", "tab_id": 7}));
        assert!(desk.with(|s, _, _| s.terminals.is_empty()));
    }

    #[test]
    fn the_users_clicks_go_to_the_core() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7), {"id": 11, "kind": {"markdown_tab": {"path": "/p/a.md"}}}]));
        let (terminal, markdown) = desk.with(|s, window, cx| (s.mount_terminal(7, window, cx), s.mount_markdown("/p/a.md", 11, window, cx)));
        desk.sent();
        let url = LinkTarget::Url("https://a.test".into());
        let place = LinkTarget::File(deckhand_terminal::FileLink { path: "/p/x.rs".into(), line: Some(4), anchor: None });
        desk.cx.update(|cx| {
            terminal.update(cx, |_, cx| {
                cx.emit(TerminalEvent::OpenLink { link: url.clone(), in_tab: false });
                cx.emit(TerminalEvent::OpenLink { link: url, in_tab: true });
                cx.emit(TerminalEvent::OpenLink { link: place, in_tab: false });
            });
            markdown.update(cx, |_, cx| cx.emit(MarkdownEvent::LinkClicked("b.md".into())));
        });
        let sent: Vec<Value> = desk.commands().into_iter().map(|m| m["command"].clone()).collect();
        assert_eq!(
            sent,
            [
                json!({"type": "terminal_link", "tab_id": 7, "url": "https://a.test", "external": true}),
                json!({"type": "terminal_link", "tab_id": 7, "url": "https://a.test", "external": false}),
                json!({"type": "show_file", "path": "/p/x.rs", "line": 4, "anchor": "", "session": 10}),
                json!({"type": "markdown_follow", "tab_id": 11, "url": "b.md"}),
            ]
        );
    }

    #[test]
    fn the_look_follows_the_settings_and_the_system() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7)]));
        let terminal = desk.with(|s, window, cx| s.mount_terminal(7, window, cx));
        let mut look = |sections: Value| {
            desk.hear(json!({"type": "state.delta", "version": 2, "sections": sections}));
            desk.cx.read_entity(&terminal, |t, _| (t.options().palette.clone(), f32::from(t.options().font.size)))
        };
        let settings = |appearance: &str, points: f32| json!({"settings": {"settings": {"theme": "graphite", "appearance": appearance, "term_text_pt": points}}});
        let of = |light| TermPalette::of(Look::Graphite, light);
        assert_eq!(look(settings("dark", 0.0)), (of(false), 13.0));
        assert_eq!(look(json!({"view": {"system_light": true}})).0, of(false), "the user chose dark");
        assert_eq!(look(settings("system", 15.0)), (of(true), 15.0));
        assert_eq!(look(json!({"view": {"system_light": false}})).0, of(false));
    }
}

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
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use deckhand_app_tab::{AppLink, AppTabEvent, AppTabView, AppTabs, AppTabsOptions, Launch};
use deckhand_browser::{BrowserLink, BrowserTabs, BrowserTabsEvent, BrowserTabsOptions, BrowserView, CommentRecord, SessionRecord, TabRecord};
use deckhand_core_client::env::Env;
use deckhand_editor::blame::{Blame, BlameCommit, Blames};
use deckhand_editor::code_editor::{CodeEditorView, EditorEvent};
use deckhand_editor::diff_view::{DiffHunk, DiffView, HunkAction, OpenFile};
use deckhand_editor::doc_store::{Comparison, DocStore, Document, OpenDoc, Recover, Recoverable, StoreEvent, is_whole};
use deckhand_editor::doc_sync::{DocCommand, DocRow, DocSink, DocSync, OpEnd, SyncEvent};
use deckhand_editor::git_marks::{self, GitBase, GitMark};
use deckhand_editor::image_view::ImageView;
use deckhand_editor::local_images::LocalImages;
use deckhand_editor::markdown_view::{MarkdownEvent, MarkdownMode, MarkdownView};
use deckhand_find::{Symbol, same_file, symbols};
use deckhand_kit::{ActiveTheme, CodeCommand, KitThemeExt as _};
use deckhand_shell::Finds;
use deckhand_surfaces::FrameService;
use deckhand_terminal::{LinkPattern, LinkTarget, Outgoing, StreamState, TermFont, TermPalette, TerminalEvent, TerminalOptions, TerminalView, grid::Metrics, link_label};
use deckhand_wire::commands::WindowCommand;
use deckhand_wire::facts::{MdFacts, TabFacts, WindowFacts};
use deckhand_wire::msg::{PROTOCOL_VERSION, out};
use deckhand_wire::request::{WindowOp, WindowReply, WindowRequest};
use deckhand_wire::result::CommandResult;
use deckhand_wire::watcher::{CoreFolders, Folders, FsWatcher, Moved};
use deckhand_wire::{CoreMsg, Frame, OwnedFrame, Transport};
use gpui_kit::base::text::editor_host::{BlockNode, LinkMark, Paragraph, parse_markdown};
use gpui_kit::component::input::{Rope, RopeExt as _};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyView, AnyWindowHandle, App, Bounds, ClipboardItem, Context, DismissEvent, Entity, EventEmitter, FocusHandle, Focusable, Modifiers, Pixels, Point, Size, Subscription, Task, WeakEntity, Window,
    px,
};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use similar::TextDiff;

use crate::TEST_HOOKS;
use crate::closed_tabs::{self, Closed, ClosedTabs};
use crate::git::{self, Half, Head};
use crate::host::AtlasFolder;
use crate::look;
use crate::term_find::TermFind;
use crate::travel::{Spot, Travel};
use crate::watch::FileWatch;

// (T4 of the move to v2 puts what `starts_in` gives into its commands; `Surfaces::term_fit` goes then)
#[cfg_attr(not(unix), expect(dead_code, reason = "the link is Unix's"))]
pub mod pane_sizes;

/// The editors' keys. Once, after `gpui_kit::init` and `deckhand_kit::init`.
pub fn init(cx: &mut App) {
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
    /// the document commands this link's core has not answered, by their message's id
    asked: RefCell<HashMap<String, Asked>>,
}

/// A document command that went out.
#[derive(Clone, Debug)]
struct Asked {
    /// 0: a doc_open's
    doc_id: u64,
    what: Doing,
}

/// What a reply can be about. One document's commands go out one at a time, in the order they were
/// asked for.
#[derive(Clone, Debug, PartialEq)]
enum Doing {
    Open,
    Edit,
    Save,
    Reload,
    Keep,
    Compare(String),
    Other,
}

impl Asked {
    fn new(command: &DocCommand) -> Self {
        let (doc_id, what) = match command {
            DocCommand::DocOpen { .. } => (0, Doing::Open),
            DocCommand::DocEdit { doc_id, .. } => (*doc_id, Doing::Edit),
            DocCommand::DocSave { doc_id, .. } => (*doc_id, Doing::Save),
            DocCommand::DocReload { doc_id } => (*doc_id, Doing::Reload),
            DocCommand::DocKeep { doc_id } => (*doc_id, Doing::Keep),
            DocCommand::DocCompare { doc_id, against } => (*doc_id, Doing::Compare(against.clone())),
            DocCommand::DocUndo { doc_id } | DocCommand::DocRedo { doc_id } | DocCommand::DocClose { doc_id, .. } => (*doc_id, Doing::Other),
        };
        Self { doc_id, what }
    }
}

impl CoreLink {
    /// Another link, or none. Its core has none of the window's facts.
    pub fn connect(&self, transport: Option<Arc<Transport>>) {
        *self.transport.borrow_mut() = transport;
        *self.told.borrow_mut() = None;
        self.asked.borrow_mut().clear();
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
        let sent = self.0.send(&command.frame(id));
        if sent {
            self.0.asked.borrow_mut().insert(id.into(), Asked::new(command));
        }
        sent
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
    /// "files": the session of a project's files alone
    agent: String,
    /// Atlas's
    home: bool,
    cwd: PathBuf,
    /// pi's own id of the conversation in its pi tab, which `/resume` changes
    pi_session_id: String,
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
    resolved: bool,
}

/// A comment that waits to be sent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    pub id: u64,
    /// what it is on
    pub what: String,
    pub text: String,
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
    files: FilesRow,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FilesRow {
    checkouts: Vec<CheckoutRow>,
}

/// The checkout whose files are shown for a project.
#[derive(Default, Deserialize)]
#[serde(default)]
struct CheckoutRow {
    path: PathBuf,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ProjectsSection {
    projects: Vec<ProjectRow>,
    selected_project: u64,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ProjectRow {
    id: u64,
    machine: u64,
    cwd: PathBuf,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LiveSection {
    live: CoreLiveRow,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct CoreLiveRow {
    watch: BTreeSet<PathBuf>,
    harness: InstallRun,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SettingsSection {
    settings: SettingsRow,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SettingsRow {
    agent_name: String,
    /// as the core has it: they are dimmed unless the user turned that off
    dim_panes_off: bool,
    /// what the session holder has runs on without the core
    keep_sessions: bool,
    home_dir: String,
    folders: FoldersRow,
    claude_accounts: Vec<AccountRow>,
    codex_accounts: Vec<AccountRow>,
}

impl SettingsRow {
    fn accounts(&mut self) -> look::Accounts {
        [&mut self.claude_accounts, &mut self.codex_accounts].map(|rows| std::mem::take(rows).into_iter().map(|a| (a.dir, a.removed)).collect())
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AccountRow {
    dir: PathBuf,
    removed: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct FoldersRow {
    /// the user's own place for it, "" in the main folder
    atlas: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct DocsSection {
    docs: Vec<DocRow>,
    docs_recoverable: Vec<Recoverable>,
}

/// The install or update of an agent that Setup shows. Its terminal is no tab's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct InstallRun {
    /// 0: there is none
    pub term_id: u64,
    pub item: String,
    pub status: String,
    exit: ExitRow,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
struct ExitRow {
    code: i64,
}

impl InstallRun {
    /// `ui.harness_run`, for the panel.
    pub fn as_ui(&self) -> Value {
        if self.term_id == 0 { Value::Null } else { json!({ "term_id": self.term_id, "item": self.item, "status": self.status, "code": self.exit.code }) }
    }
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
    agent: String,
    question: bool,
    waiting: bool,
    status: String,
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
    /// a Markdown tab shows its source
    source: bool,
    /// an agent's own id of its conversation
    session_id: String,
    /// a claude_tab that runs Codex
    codex: bool,
    /// a Changes tab's checkout
    root: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct LiveRow {
    app_connected: bool,
    pid: i64,
    held_term: u64,
    /// the session holder keeps its program
    held: bool,
    /// the core knows that the prompt holds text of the user's
    claude_typed: bool,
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

    /// An agent's other than pi: one the core types messages for (its `Agent_Tab`).
    fn takes_messages(&self) -> bool {
        matches!(self.kind().0, "agent_tab" | "claude_tab" | "agy_tab" | "copilot_tab")
    }

    /// The command that opens it again after it closed, without its session. None: nothing does.
    fn reopens(&self) -> Option<Value> {
        let (name, fields) = self.kind();
        let fields = fields?;
        let resumes = |harness: &str| (!fields.session_id.is_empty()).then(|| json!({ "type": "new_claude_tab", "cwd": self.cwd, "resume": fields.session_id, "harness": harness }));
        match name {
            "shell_tab" => Some(json!({ "type": "new_shell_tab", "cwd": self.cwd })),
            "editor_tab" if !fields.path.is_empty() => Some(json!({ "type": "open_file", "path": fields.path })),
            "markdown_tab" => Some(json!({ "type": "markdown_open", "path": fields.path })),
            "browser_tab" => closed_tabs::page(&fields.url),
            "changes_tab" => Some(json!({ "type": "changes_open", "path": fields.root })),
            "claude_tab" => resumes(if fields.codex { "codex" } else { "claude" }),
            "agy_tab" => resumes("agy"),
            "copilot_tab" => resumes("copilot"),
            _ => None,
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

/// Who wrote the lines of the text in `code`, of the file at `path`, and that text's number. It ends with the task.
fn blame_of(path: PathBuf, code: &Entity<CodeEditorView>, cx: &App) -> Task<(Result<Blame, String>, u64)> {
    let sync = code.read(cx).document().read(cx).sync();
    let of = sync.text_id();
    if !sync.is_open() {
        return Task::ready((Err("The file is still being read".into()), of));
    }
    let text = sync.text().clone();
    // (what waits for it holds this, so it goes when nobody does)
    let (held, waits) = async_channel::bounded::<()>(1);
    let read = cx.background_spawn(async move {
        let guard = crate::look::guard();
        git::blame::blame(&path, &text.to_string(), &|path| guard.withholds(path), &|| waits.is_closed())
    });
    cx.foreground_executor().spawn(async move {
        let _held = held;
        (read.await, of)
    })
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
    /// the selected project's folder, on this Mac
    project: Option<PathBuf>,
    checkouts: Vec<PathBuf>,
    /// where agents have their settings
    config: BTreeSet<PathBuf>,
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
    doc: Option<(Entity<Document>, Vec<Subscription>)>,
    /// a Markdown tab's view, as the core has it or is being told
    source: bool,
    outline: Outline,
    outlining: Option<Task<()>>,
    symbols: Rc<[Symbol]>,
    /// the text they are of (`DocSync::text_id`); None: none was read yet
    symbols_of: Option<u64>,
    reading: Option<Task<()>>,
    /// the symbol the caret is in, as those who follow them were told
    symbol_at: Option<usize>,
    /// window.tab_facts as this link's core has them
    told: Option<TabFacts>,
    unsaved: Unsaved,
}

/// Whether this link's core has read that an editor tab's text is not saved. It asks the user before
/// it closes such a tab: only then is a close their word to lose the text. (A Markdown tab it never
/// asks about.)
#[derive(Debug, PartialEq)]
enum Unsaved {
    Unknown,
    /// told, and asked something right after: this command's answer says it has read both
    Told(String),
    Known,
}

/// A command about a file's tab that is answered once its text is there, or is what was asked for.
struct Call {
    id: String,
    tab_id: u64,
    name: String,
    args: Value,
    /// As it came, unsaved text could go with a reload: the user's own, one they confirmed, or of a
    /// tab the core knew was not saved, and so asked them about.
    agreed: bool,
    waits: Waits,
}

/// What a [`Call`] waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Waits {
    /// its document opens
    Open,
    /// the preview has the document's text: a long one is parsed in the background
    Preview,
    /// everything done in its document has reached the core
    Settled,
    /// the end of this save, reload or keep, and of no other ([`SyncEvent::OpOver`])
    Op(u64),
    /// it is done, and the text of this revision is on its way here
    Text(u64),
}

/// What the core asks of a Markdown document: its links and headings, and the line each block of
/// the preview starts at.
#[derive(Default)]
struct Outline {
    /// `DocSync::text_id`
    of: Option<u64>,
    links: Vec<String>,
    headings: i64,
    blocks: Vec<i64>,
}

impl Outline {
    fn of(text: Rope) -> Self {
        let mut this = Self::default();
        let blocks = parse_markdown(&text.to_string(), Arc::default()).unwrap_or_default();
        let mut named = HashMap::new();
        definitions(&blocks, &mut named);
        for block in &blocks {
            this.add(block, &named);
            this.blocks.push(block.span().map_or(1, |s| text.offset_to_point(s.start).row as i64 + 1));
        }
        this
    }

    fn add(&mut self, block: &BlockNode, named: &HashMap<String, String>) {
        match block {
            BlockNode::Heading { children, .. } => {
                self.headings += 1;
                self.add_links(children, named);
            }
            BlockNode::Paragraph(p) => self.add_links(p, named),
            BlockNode::Table(t) => t.rows().flatten().for_each(|cell| self.add_links(cell, named)),
            _ => inside(block).iter().for_each(|b| self.add(b, named)),
        }
    }

    fn add_links(&mut self, text: &Paragraph, named: &HashMap<String, String>) {
        let mut last: Option<&LinkMark> = None;
        for node in text.children() {
            for link in node.mark_runs().iter().map(|(_, m)| m.link.as_ref()).chain(node.as_image().map(|i| i.link.as_ref())) {
                // (one link's text in two styles is two runs)
                if let Some(link) = link.filter(|l| Some(*l) != last) {
                    let url = link.identifier.as_ref().and_then(|id| named.get(id.as_ref())).map_or(link.url.as_ref(), String::as_str);
                    self.links.push(url.into());
                }
                last = link;
            }
        }
    }
}

fn inside(block: &BlockNode) -> &[BlockNode] {
    match block {
        BlockNode::Root { children, .. } | BlockNode::Blockquote { children, .. } | BlockNode::Surface { children, .. } | BlockNode::List { children, .. } | BlockNode::ListItem { children, .. } => {
            children
        }
        _ => &[],
    }
}

/// `[name]: url`, wherever it is; the first of a name counts.
fn definitions(blocks: &[BlockNode], named: &mut HashMap<String, String>) {
    for block in blocks {
        if let BlockNode::Definition { identifier, url, .. } = block {
            named.entry(identifier.to_string()).or_insert_with(|| url.to_string());
        }
        definitions(inside(block), named);
    }
}

/// `https` of `https://…`; None: a path (as md_follow reads one).
fn scheme(url: &str) -> Option<String> {
    let (scheme, _) = url.split_once(':')?;
    let is_one = scheme.len() > 1 && scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+-.".contains(&b));
    is_one.then(|| scheme.to_ascii_lowercase())
}

fn percent_decode(s: &str) -> String {
    let hex = |b: Option<&u8>| b.and_then(|b| char::from(*b).to_digit(16));
    let (b, mut out, mut i) = (s.as_bytes(), Vec::with_capacity(s.len()), 0);
    while i < b.len() {
        match (b[i], hex(b.get(i + 1)), hex(b.get(i + 2))) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The file a document's link names, and the `#section` in it.
fn linked_file(document: &str, url: &str) -> (PathBuf, String) {
    let (path, anchor) = url.split_once('#').unwrap_or((url, ""));
    let path = percent_decode(path.split('?').next().unwrap_or_default());
    let mut file = PathBuf::new();
    for part in Path::new(document).parent().unwrap_or(Path::new("/")).join(&path).components() {
        match part {
            Component::ParentDir => drop(file.pop()),
            Component::CurDir => {}
            part => file.push(part),
        }
    }
    (file, percent_decode(anchor))
}

fn ok_with(data: Value) -> CommandResult {
    CommandResult { data: serde_json::value::to_raw_value(&data).ok(), ..CommandResult::ok() }
}

impl FileView {
    fn code(&self, cx: &App) -> Option<Entity<CodeEditorView>> {
        match self {
            FileView::Editor(view) => Some(view.clone()),
            FileView::Markdown(view) => Some(view.read(cx).source().clone()),
            FileView::Image(_) | FileView::Compare(..) => None,
        }
    }
}

/// Whether the preview shows the document's text as it is now. (Behind the source it follows nothing.)
fn preview_current(view: &MarkdownView, doc: &Document, cx: &App) -> bool {
    view.mode() == MarkdownMode::Source || *doc.sync().text() == *view.preview().read(cx).rendered_text().source()
}

/// The preview's line at its top.
fn preview_line(view: &MarkdownView, outline: &Outline, cx: &App) -> i64 {
    let top = view.preview().read(cx).list_state().logical_scroll_top().item_ix;
    outline.blocks.get(top).or(outline.blocks.last()).copied().unwrap_or(1)
}

/// Scrolls the preview to what the source shows from this line (1-based) on.
fn show_line(view: &MarkdownView, line: usize, cx: &mut App) {
    view.preview().clone().update(cx, |p, cx| {
        let text = p.rendered_text();
        let mut at = 0;
        for (row, line_text) in text.source().split_inclusive('\n').enumerate() {
            let range = at..at + line_text.len();
            at = range.end;
            if row + 1 >= line
                && let Some(shown) = text.range_for_source(range)
            {
                let _ = p.reveal_range(shown, cx);
                return;
            }
        }
    });
}

/// The caret of the source goes there, and what is on screen shows it.
fn go_to_line(view: &MarkdownView, line: usize, column: usize, cx: &mut App) {
    view.source().clone().update(cx, |source, cx| source.go_to(line, column, cx));
    if view.mode() == MarkdownMode::Preview {
        show_line(view, line, cx);
    }
}

/// Where a file is to be shown, until its text is there.
#[derive(Clone, Debug, Default, PartialEq)]
struct Goto {
    line: usize,
    column: usize,
    anchor: String,
}

/// What an editor tab's marks are of.
struct Base {
    /// where its checkout's HEAD and index are. None: not known yet, or in no repository
    dir: Option<PathBuf>,
    /// whether HEAD has the file. None: not known, or it cannot be compared
    tracked: Option<bool>,
    /// they changed while the tab was not on screen
    stale: bool,
    _reading: Task<()>,
}

/// Watches the folders of [`Base::dir`].
struct GitWatch {
    watcher: FsWatcher,
    _heard: Task<()>,
}

/// So long after a change of the index or HEAD they are read: git makes several in a row.
const GIT_SETTLES: Duration = Duration::from_millis(120);
const CONFIG: &str = ".editorconfig";
const CONFIG_SETTLES: Duration = Duration::from_millis(100);

/// What a Changes tab shows: the change that is chosen in it.
#[derive(Default, PartialEq)]
struct ChangesDiff {
    /// its path in the checkout ("": none is chosen), its status, and which half of a partly staged file
    of: (String, String, bool),
    /// the top folder of its checkout
    root: String,
    /// what can be done with a hunk of it
    verbs: &'static [HunkVerb],
    text: String,
    /// why there is no text, or not all of it
    note: String,
}

/// What can be done with one hunk in a Changes tab.
#[derive(Clone, Copy, Debug, PartialEq)]
enum HunkVerb {
    Stage,
    Unstage,
    /// takes it out of the file
    Discard,
}

impl HunkVerb {
    /// Of the chosen `file`: the core stages no hunk of a new file or of one in a conflict, and what is
    /// committed is neither staged nor lost.
    fn of(file: &Value) -> &'static [Self] {
        match file["status"].as_str() {
            _ if file["scope"] == "committed" => &[],
            Some("untracked" | "U") => &[],
            _ if file["showing_staged"] == true => &[Self::Unstage],
            Some("D") => &[Self::Stage],
            _ => &[Self::Stage, Self::Discard],
        }
    }
}

/// A hunk the user pressed a button of.
#[derive(Clone, PartialEq)]
struct HunkWish {
    tab_id: u64,
    root: PathBuf,
    path: String,
    status: String,
    verb: HunkVerb,
    hunk: DiffHunk,
}

/// They are done one after the other: git changes one index, and each moves the others along.
#[derive(Default)]
struct HunkWishes {
    waiting: VecDeque<HunkWish>,
    /// the first of them is being done
    busy: bool,
    /// the core's command that does it
    command: Option<String>,
    /// done, and still in the diff that is shown
    done: Vec<HunkWish>,
}

const NO_CHANGE_CHOSEN: &str = "Choose a file to see its changes";

impl ChangesDiff {
    /// Of `files.changes` in the core's views (`src/core/ui_view_files.odin`), which has the diff of the
    /// chosen file alone. An error is the file whose diff is still being read.
    fn read(changes: &Value) -> Result<Self, (String, String, bool)> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let files = changes["files"].as_array().map_or(&[][..], Vec::as_slice);
        let Some(file) = files.iter().find(|f| f["selected"] == true) else {
            let note = match (changes["error"].as_str().unwrap_or_default(), files.is_empty()) {
                ("", false) => NO_CHANGE_CHOSEN,
                ("", true) if changes["loading"] == true => "Reading the changes…",
                ("", true) => "No changes",
                (why, _) => why,
            };
            return Ok(Self { note: note.into(), ..Default::default() });
        };
        let of = (text(&file["path"]), text(&file["status"]), file["showing_staged"] == true);
        let (root, verbs) = (text(&changes["root"]), HunkVerb::of(file));
        let only = |note: &str| Self { of: of.clone(), note: note.into(), ..Default::default() };
        if file["credential"] == true {
            return Ok(only("This file may hold credentials: what is in it is not shown"));
        }
        if file["binary"] == true {
            return Ok(only("This is a binary file: there are no lines to compare"));
        }
        if file["diff_loading"] == true || file["diff"].is_null() {
            return Err(of);
        }
        let (diff, note) = (text(&file["diff"]), text(&file["diff_notice"]));
        Ok(if diff.is_empty() && note.is_empty() { only("There is nothing to compare") } else { Self { of, root, verbs, text: diff, note } })
    }
}

fn hunk_action(surfaces: &WeakEntity<Surfaces>, tab_id: u64, verb: HunkVerb) -> HunkAction {
    let surfaces = surfaces.clone();
    let label = match verb {
        HunkVerb::Stage => "Stage",
        HunkVerb::Unstage => "Unstage",
        HunkVerb::Discard => "Discard",
    };
    let action = HunkAction::new(label, move |hunk, _, cx| drop(surfaces.update(cx, |s, cx| s.wish(tab_id, verb, hunk, cx))));
    if verb == HunkVerb::Discard { action.asks("Discard for good") } else { action }
}

/// The unified diff of two texts. Lines that end otherwise are the same: git may check them out so.
fn changes_between(before: &str, now: &str) -> String {
    let [before, now] = [before, now].map(|text| text.replace("\r\n", "\n"));
    TextDiff::configure().timeout(DIFF_TIME).diff_lines(&before, &now).unified_diff().to_string()
}

/// In a comparison until there is one.
const COMPARING: &str = "Comparing…";
/// Past this the rest of a diff is one change.
const DIFF_TIME: Duration = Duration::from_millis(500);
/// A comparison follows what is typed this long after.
const TYPING: Duration = Duration::from_millis(300);

const CHANGED_ON_DISK: &str = "the file changed on disk: reload_file or keep_buffer first";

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
        let home = deckhand_core_client::paths::account_home();
        #[cfg(not(unix))]
        let home = None::<String>;
        let home = PathBuf::from(env.get("HOME").filter(|h| !h.is_empty()).or(home).unwrap_or_default());
        let hook = |name: &str| if TEST_HOOKS { env.get(name).filter(|v| !v.is_empty()) } else { None };
        let test_mode = env.autotest();
        let data_dir = crate::app::user_data_dir().unwrap_or_else(std::env::temp_dir);
        let shared = env.get("DECKHAND_CEF_SHARED_TEXTURE").or_else(|| env.get("PI_DESK_CEF_SHARED_TEXTURE"));
        let browser = BrowserTabsOptions {
            downloads_dir: if test_mode { data_dir.join("downloads") } else { home.join("Downloads") },
            off: env.get("DECKHAND_NO_CEF").is_some_and(|v| v == "1"),
            cpu_frames: shared.is_some_and(|v| v == "0"),
            no_network: test_mode || hook("DECKHAND_CEF_OFFLINE").is_some(),
            test_pages: test_mode.then(|| PathBuf::from("tests/web")),
            data_dir: data_dir.clone(),
            home,
        };
        Self { apps: AppTabsOptions { data_dir, env: env.all(), display, pane_size: pane }, browser, terminal: TerminalOptions::default() }
    }
}

/// A commit's file whose diff a panel shows, by what the panel names it by.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct CommitFile {
    /// a folder of the checkout
    pub root: PathBuf,
    pub commit: String,
    /// from the top of the checkout
    pub path: String,
    /// what it was called before
    pub from: Option<String>,
}

/// The caret stays this long where it is before that is a place to go back to.
const STAYS: Duration = Duration::from_millis(150);
/// A file's symbols are read this long after a change of it.
const READS: Duration = Duration::from_millis(200);
/// Of a link's address, at the top of its menu.
const LINK_MENU_MAX: usize = 56;

pub enum SurfacesEvent {
    Toast(String),
    /// A tab is somewhere else on screen now, or no longer on it.
    Placed,
    /// Something in a surface was clicked that stands for this action.
    Run(&'static str),
    /// A comment's marker on a page was clicked: it is edited in its session's list.
    EditComment {
        tab_id: u64,
        comment_id: u64,
    },
    /// For the user's default browser, a file's own app and the Finder ([`crate::os::Machine`]).
    OpenUrl(String),
    OpenFile(PathBuf),
    Reveal(PathBuf),
    /// Setup's install started, ended or was closed.
    Install(InstallRun),
    /// Files came or went in the folders of what is open, or git's own did.
    Moved(Moved),
    /// The user wants to see a commit, that wrote a line of the file at `path`.
    Commit {
        path: PathBuf,
        commit: BlameCommit,
    },
    /// A clicked link is for this pane of a mod (its row in `contributes.panes`).
    OpenModPane {
        mod_id: String,
        pane: Value,
        session: u64,
    },
}

/// One of a running mod's `[[link_handlers]]`.
struct LinkHandler {
    mod_id: String,
    pattern: LinkPattern,
    opens: Opens,
}

#[derive(Clone)]
enum Opens {
    Action(String),
    Pane(Value),
}

pub struct Surfaces {
    /// in the order they are tried
    link_handlers: Vec<LinkHandler>,
    /// something is over the panes
    covered: bool,
    link: Rc<CoreLink>,
    docs: Entity<DocStore>,
    apps: Entity<AppTabs>,
    browsers: Entity<BrowserTabs>,
    terminals: HashMap<u64, Entity<TerminalView>>,
    install: InstallRun,
    /// the find bars that are open, by their terminals' tabs
    finds: HashMap<u64, Entity<TermFind>>,
    closed: ClosedTabs,
    files: HashMap<u64, Mounted>,
    diffs: HashMap<u64, Entity<DiffView>>,
    changes: HashMap<u64, ChangesDiff>,
    /// why a diff's tab has none
    diff_notes: HashMap<u64, String>,
    /// the comparisons that wait for their other text
    comparing: HashSet<u64>,
    /// the comparisons with recoverable text that are asked for, by the command's id
    recovering: HashMap<String, WeakEntity<Document>>,
    /// the comparisons with HEAD: the text each is of, and its reading of git, whose place the next one takes
    heads: HashMap<u64, (u64, Task<()>)>,
    /// what git has of the files in the editors
    bases: HashMap<u64, Base>,
    /// The files of which a change is being staged.
    staging: BTreeSet<String>,
    git_watch: Option<GitWatch>,
    /// Of what the projects say of the open files.
    config_watch: Option<FileWatch>,
    /// Of the images in the Markdown previews.
    image_watch: Option<FileWatch>,
    /// where the editors show who wrote the lines, and git's reading of that, by tab, with the number of the text: the next takes its place
    blames: Blames,
    blaming: HashMap<u64, (u64, Task<()>)>,
    /// the search for the commit that wrote a line of a tab, while that is on screen: the last one asked for
    finding_commit: Option<(u64, Task<()>)>,
    /// what a commit did to a file, while a panel shows it over the tabs
    commit: Option<(CommitFile, Entity<DiffView>, Task<()>)>,
    /// what the core is told of
    folders: CoreFolders,
    /// those this core asked for
    asked_folders: BTreeSet<PathBuf>,
    hunks: HunkWishes,
    app_events: HashMap<u64, Subscription>,
    goto: HashMap<u64, Goto>,
    travel: Travel,
    /// the caret is where it is once it stays there
    noting: Option<Task<()>>,
    /// who wants to know a tab's symbols, now and as they change
    symbols_for: Vec<(u64, Finds)>,
    /// the menu of a link in this terminal, and where it is
    link_menu: Option<(u64, Entity<PopupMenu>, Point<Pixels>)>,
    /// by the command that shows a file: the line and the column in it to go to
    columns: HashMap<String, (usize, usize)>,
    /// the core's commands that are not answered yet
    calls: Vec<Call>,
    /// the document command whose reply's events are being heard
    replied: Option<Asked>,
    /// where the tabs are mounted
    window: Option<AnyWindowHandle>,
    visible: HashSet<u64>,
    state: Replica,
    /// the tabs State last listed: one that is no longer there closed
    listed: BTreeSet<u64>,
    terminal: TerminalOptions,
    dim_panes: bool,
    keep_sessions: bool,
    atlas_folder: AtlasFolder,
    online: bool,
    next_command: u64,
    _events: [Subscription; 2],
}

impl EventEmitter<SurfacesEvent> for Surfaces {}

impl Surfaces {
    /// With no core yet: [`Self::on_link_up`] when there is one.
    pub fn new(link: Rc<CoreLink>, options: SurfacesOptions, cx: &mut Context<Self>) -> Self {
        let (tell, heard) = async_channel::unbounded();
        let folders = CoreFolders::new(options.browser.home.clone(), move |moved| _ = tell.try_send(moved));
        cx.spawn(async move |this, cx| {
            while let Ok(moved) = heard.recv().await {
                if this.update(cx, |_, cx| cx.emit(SurfacesEvent::Moved(moved))).is_err() {
                    return;
                }
            }
        })
        .detach();
        let docs = cx.new(|_| DocStore::new(Way(link.clone())));
        let apps = cx.new(|cx| AppTabs::new(Way(link.clone()), options.apps, cx));
        let browsers = cx.new(|cx| BrowserTabs::new(Way(link.clone()), options.browser, cx));
        let _events = [
            cx.subscribe(&docs, |this, _, event, cx| match event {
                StoreEvent::Unsaved(paths) => {
                    this.link.set_facts(|f| f.unsaved.clone_from(paths));
                    cx.notify(); // (Save all is there, or not)
                }
                StoreEvent::Recover(doc, what) => this.recover(doc, *what, cx),
            }),
            cx.subscribe(&browsers, |_, _, event, cx| {
                cx.emit(match event {
                    BrowserTabsEvent::Toast(text) => SurfacesEvent::Toast(text.clone()),
                    BrowserTabsEvent::EditComment { tab_id, comment_id } => SurfacesEvent::EditComment { tab_id: *tab_id, comment_id: *comment_id },
                    BrowserTabsEvent::OpenUrl(url) => SurfacesEvent::OpenUrl(url.clone()),
                    BrowserTabsEvent::OpenFile(path) => SurfacesEvent::OpenFile(path.clone()),
                    BrowserTabsEvent::Reveal(path) => SurfacesEvent::Reveal(path.clone()),
                });
            }),
        ];
        cx.observe_global::<ActiveTheme>(Self::follow_look).detach();
        let mut this = Self {
            link_handlers: Vec::new(),
            covered: false,
            link,
            docs,
            apps,
            browsers,
            terminals: HashMap::new(),
            install: InstallRun::default(),
            finds: HashMap::new(),
            closed: ClosedTabs::default(),
            files: HashMap::new(),
            diffs: HashMap::new(),
            changes: HashMap::new(),
            diff_notes: HashMap::new(),
            comparing: HashSet::new(),
            recovering: HashMap::new(),
            heads: HashMap::new(),
            bases: HashMap::new(),
            staging: BTreeSet::new(),
            git_watch: None,
            config_watch: None,
            image_watch: None,
            blames: Blames::Off,
            blaming: HashMap::new(),
            finding_commit: None,
            commit: None,
            folders,
            asked_folders: BTreeSet::new(),
            hunks: HunkWishes::default(),
            app_events: HashMap::new(),
            goto: HashMap::new(),
            travel: Travel::default(),
            noting: None,
            symbols_for: Vec::new(),
            link_menu: None,
            columns: HashMap::new(),
            calls: Vec::new(),
            replied: None,
            window: None,
            visible: HashSet::new(),
            state: Replica::default(),
            listed: BTreeSet::new(),
            terminal: options.terminal,
            dim_panes: false,
            keep_sessions: false,
            atlas_folder: AtlasFolder::default(),
            online: false,
            next_command: 1,
            _events,
        };
        this.follow_look(cx);
        this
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
        if !same_core {
            self.asked_folders.clear();
        }
        self.link.send(&out::state_subscribe());
        self.folders.connect(self.link.transport.borrow().clone());
        self.docs.update(cx, |d, cx| d.link_up(same_core, cx)); // (every document changes: its tabs' facts go out)
        self.browsers.update(cx, |b, cx| b.link_up(cx));
        self.apps.update(cx, |a, cx| a.link_up(cx));
        for terminal in self.terminals.values() {
            terminal.update(cx, |t, cx| t.connected(cx));
        }
    }

    /// Unsaved text, pages and running apps stay; the next core's State says which tabs do.
    pub fn on_link_lost(&mut self, cx: &mut Context<Self>) {
        if !std::mem::take(&mut self.online) {
            return;
        }
        self.folders.connect(None);
        self.calls.clear(); // nobody waits for them
        self.hunks = HunkWishes::default();
        for tab_id in self.diffs.keys() {
            self.mark_hunks(*tab_id, cx);
        }
        for file in self.files.values_mut() {
            (file.told, file.unsaved) = (None, Unsaved::Unknown);
        }
        // what is chosen in a Changes tab is of this link: the next one's views say it anew
        self.changes.clear();
        self.diff_notes.clear();
        for tab_id in self.diffs.keys() {
            self.fill_diff(*tab_id, cx);
        }
        self.docs.update(cx, |d, cx| d.link_lost(cx));
        self.browsers.update(cx, |b, cx| b.link_lost(cx));
        // (the next core's State has it, if it still runs: Setup does not wait for that)
        self.set_install(InstallRun::default(), cx);
        for terminal in self.terminals.values() {
            terminal.update(cx, |t, cx| t.disconnected(cx));
        }
    }

    /// What the mods that run are for among links: of each `mods.ui_bundle`, which has what the user
    /// approved and nothing of a mod that is off.
    pub fn set_link_handlers(&mut self, bundle: &Value) {
        let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
        self.link_handlers.clear();
        for one in list(&bundle["mods"]) {
            let (Some(mod_id), panes) = (one["id"].as_str(), list(&one["contributes"]["panes"])) else { continue };
            for handler in list(&one["contributes"]["link_handlers"]) {
                let text = |key: &str| handler[key].as_str().filter(|text| !text.is_empty());
                let opens = match (text("action"), text("pane")) {
                    (Some(action), _) => Some(Opens::Action(action.into())),
                    (None, pane) => pane.and_then(|id| panes.iter().find(|pane| pane["id"] == id)).cloned().map(Opens::Pane),
                };
                // (one this window cannot read is for no link)
                if let (Some(pattern), Some(opens)) = (text("pattern").and_then(LinkPattern::new), opens) {
                    self.link_handlers.push(LinkHandler { mod_id: mod_id.into(), pattern, opens });
                }
            }
        }
    }

    /// A clicked link of a tab: the first handler it matches has it, else it is opened by `command`.
    /// That command's id then.
    fn open_link(&mut self, tab_id: u64, link: &str, command: Value, cx: &mut Context<Self>) -> Option<String> {
        let found = self.link_handlers.iter().find(|h| h.pattern.is_in(link)).map(|h| (h.mod_id.clone(), h.opens.clone()));
        match found {
            Some((mod_id, Opens::Action(action))) => drop(self.command(json!({ "type": "mod.action", "mod_id": mod_id, "action_id": action }))),
            Some((mod_id, Opens::Pane(pane))) => cx.emit(SurfacesEvent::OpenModPane { mod_id, pane, session: self.state.session_of(tab_id) }),
            None => return Some(self.command(command)),
        }
        None
    }

    /// The user's command (a click on a surface). A refusal is a toast. Its message's id.
    fn command(&mut self, command: Value) -> String {
        let id = format!("{ID_PREFIX}{}", self.next_command);
        self.next_command += 1;
        self.link.send(&out::command(&id, &command.to_string(), true, ""));
        id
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
            // (its end comes later, with this id: app.rs sees to that)
            CoreMsg::Result { id, result, .. } if result.pending && id.starts_with(ID_PREFIX) => true,
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } if id.starts_with(ID_PREFIX) => {
                if let Some((line, column)) = self.columns.remove(id)
                    && result.ok
                {
                    self.go_to(result.created_id, Goto { line, column, anchor: String::new() }, cx);
                }
                if let Some(file) = self.files.values_mut().find(|f| f.unsaved == Unsaved::Told(id.clone())) {
                    file.unsaved = Unsaved::Known;
                } else if let Some(doc) = self.recovering.remove(id).filter(|_| result.ok) {
                    self.compare_recovered(doc, result, cx);
                } else if !result.ok && result.needs_confirmation.is_none() {
                    cx.emit(SurfacesEvent::Toast(result.error.clone()));
                }
                if self.hunks.command.as_ref() == Some(id) {
                    self.hunk_wish_over(result.ok, cx);
                }
                true
            }
            CoreMsg::Result { id, result, .. } | CoreMsg::Finished { id, result, .. } => {
                self.on_doc_result(id, result, cx) || self.apps.update(cx, |a, cx| a.message(msg, cx)) || self.browsers.update(cx, |b, cx| b.message(msg, cx))
            }
            CoreMsg::TabHostCall { id, tab_id, caller, command, .. } => {
                if !self.apps.update(cx, |a, cx| a.message(msg, cx))
                    && !self.browsers.update(cx, |b, cx| b.message(msg, cx))
                    && let Some((result, changed)) = self.tab_host(id, *tab_id, caller.kind == "ui", command, cx)
                {
                    self.answer(id, &result, changed);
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

    fn answer(&self, id: &str, result: &CommandResult, changed: bool) {
        self.link.send(&out::tab_host_finished(id, result, changed, false, 0));
    }

    /// The files' part of a tab host call. Every call is answered: the core waits for it. None: later
    /// ([`Self::run`]).
    fn tab_host(&mut self, id: &str, new_tab: u64, by_user: bool, command: &Value, cx: &mut Context<Self>) -> Option<(CommandResult, bool)> {
        let Some((name, args)) = command.as_object().filter(|c| c.len() == 1).and_then(|c| c.iter().next()) else {
            return Some((CommandResult::fail("the window cannot read the call"), false));
        };
        if ["save_file", "reload_file", "keep_buffer", "editor_state", "set_wrap", "markdown_set_view", "markdown_scroll", "markdown_follow"].contains(&name.as_str()) {
            let tab_id = args["tab_id"].as_u64().unwrap_or(0);
            // (now: what the core hears later, it did not ask about)
            let known = self.files.get(&tab_id).is_some_and(|m| m.unsaved == Unsaved::Known);
            let agreed = by_user || known || args["confirm"].as_str().is_some_and(|c| !c.is_empty());
            self.run_soon(Call { id: id.into(), tab_id, name: name.clone(), args: args.clone(), agreed, waits: Waits::Open }, cx);
            return None;
        }
        let number = |k: &str| args[k].as_u64().unwrap_or(0);
        let text = |k: &str| args[k].as_str().unwrap_or_default().to_string();
        let goto = Goto { line: number("line") as usize, column: number("col") as usize, anchor: text("anchor") };
        let opened = || (CommandResult { created_id: new_tab, ..CommandResult::ok() }, true);
        Some(match name.as_str() {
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
        })
    }

    // ---- commands about a file's tab ----

    /// The views need the window, and it may be in the middle of an update.
    fn run_soon(&self, call: Call, cx: &mut Context<Self>) {
        let (this, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let id = call.id.clone();
            let ran = window.is_some_and(|w| w.update(cx, |_, window, cx| this.update(cx, |this, cx| this.run(call, window, cx))).is_ok());
            if !ran {
                let _ = this.update(cx, |this, _| this.answer(&id, &CommandResult::fail("the window shows no tabs yet"), false));
            }
        });
    }

    fn run(&mut self, mut call: Call, window: &mut Window, cx: &mut Context<Self>) {
        if !self.online {
            return;
        }
        match self.file_command(&call, window, cx) {
            Ok((result, changed)) => self.answer(&call.id, &result, changed),
            Err(waits) => {
                call.waits = waits;
                self.calls.push(call);
            }
        }
    }

    /// The answer to a command about a file's tab, on screen or not (editor_apply, markdown_apply; the
    /// core checked the caller and the tab). Err: not before that.
    fn file_command(&mut self, call: &Call, window: &mut Window, cx: &mut Context<Self>) -> Result<(CommandResult, bool), Waits> {
        let fail = |why: &str| Ok((CommandResult::fail(why), false));
        let done = |changed: bool| Ok((CommandResult::ok(), changed));
        let (tab_id, args) = (call.tab_id, &call.args);
        let _ = self.mount(tab_id, window, cx);
        let Some(Mounted { path, view, doc, .. }) = self.files.get_mut(&tab_id) else { return fail("no such editor tab") };
        let (path, view) = (path.clone(), view.clone());
        let (Some(code), Some((doc, _))) = (view.code(cx), doc) else {
            return match (call.name.as_str(), &view) {
                ("editor_state", FileView::Compare(diff, against)) => {
                    let text: String = diff.read(cx).hunks().iter().map(|h| h.patch.as_str()).collect();
                    let (view, lines) = (format!("diff_{against}"), text.lines().count());
                    Ok((ok_with(json!({ "tab_id": tab_id, "path": path, "view": view, "dirty": false, "language": "diff", "lines": lines, "bytes": text.len() })), false))
                }
                ("editor_state", _) => Ok((ok_with(json!({ "tab_id": tab_id, "path": path, "view": "file", "dirty": false })), false)),
                ("save_file", FileView::Compare(..)) => fail("a diff view cannot be saved"),
                ("reload_file", _) => fail("nothing to reload"),
                _ => fail("not a text file's tab"),
            };
        };
        let doc = doc.clone();
        if call.name == "set_wrap" {
            let on = args["on"] == true;
            code.update(cx, |e, cx| e.set_soft_wrap(on, window, cx));
            return done(false);
        }
        let (refused, open, conflict) = {
            let sync = doc.read(cx).sync();
            (sync.refused().map(str::to_owned), sync.is_open(), sync.conflict())
        };
        if !open && refused.is_none() {
            return Err(Waits::Open);
        }
        match (call.name.as_str(), view) {
            ("editor_state", _) => Ok((ok_with(self.editor_state(tab_id, &code, cx)), false)),
            ("reload_file", _) if refused.is_some() => fail("nothing to reload"),
            (_, _) if refused.is_some() => fail(&refused.unwrap_or_default()),
            ("save_file", _) if conflict => fail(CHANGED_ON_DISK),
            ("save_file", _) if code.read(cx).editor().read(cx).is_composing() => fail("not saved: an input method is composing in the tab"),
            ("save_file", _) => {
                // (none: the file changed on disk)
                code.update(cx, |e, cx| e.save(window, cx)).map_or_else(|| fail(CHANGED_ON_DISK), |op| Err(Waits::Op(op)))
            }
            ("reload_file", _) if !call.agreed && doc.read(cx).sync().dirty() => {
                fail("not reloaded: the file has unsaved changes here, in another of its tabs or since the core last heard. It knows now: try again, and the user is asked")
            }
            ("reload_file", _) => Err(Waits::Op(doc.update(cx, |d, cx| d.act(cx, |s| s.reload_op())))),
            ("keep_buffer", _) if !conflict => done(false),
            ("keep_buffer", _) => Err(doc.update(cx, |d, cx| d.act(cx, |s| s.keep_op())).map_or(Waits::Settled, Waits::Op)),
            ("markdown_set_view", FileView::Markdown(_)) => {
                self.show_source(tab_id, args["source"] == true, window, cx);
                done(true)
            }
            ("markdown_scroll" | "markdown_follow", FileView::Markdown(view)) if !preview_current(view.read(cx), doc.read(cx), cx) => Err(Waits::Preview),
            ("markdown_scroll", FileView::Markdown(view)) => {
                let anchor = args["anchor"].as_str().unwrap_or_default();
                match (anchor.strip_prefix('#').unwrap_or(anchor), args["line"].as_u64().unwrap_or(0)) {
                    ("", 0) => fail("anchor or line is needed"),
                    ("", line) => {
                        view.update(cx, |v, cx| go_to_line(v, line as usize, 1, cx));
                        done(false)
                    }
                    (anchor, _) if view.update(cx, |v, cx| v.scroll_to_heading(anchor, cx)) => done(false),
                    _ => fail("no such heading"),
                }
            }
            ("markdown_follow", FileView::Markdown(view)) => {
                let text = doc.read(cx).sync().text().clone();
                Ok((follow(&view, &path, text, args["url"].as_str().unwrap_or_default(), cx), false))
            }
            _ => fail("no such Markdown tab"),
        }
    }

    /// editor_state's data (docs/PROTOCOL.md); `git` once HEAD was read.
    fn editor_state(&self, tab_id: u64, code: &Entity<CodeEditorView>, cx: &App) -> Value {
        const TEXT_MAX: usize = 64 * 1024;
        let (view, editor) = (code.read(cx), code.read(cx).editor().read(cx));
        let (sync, text) = (view.document().read(cx).sync(), editor.text());
        let place = |at: usize| {
            let at = text.offset_to_position(at);
            json!({ "line": at.line + 1, "col": at.character + 1 })
        };
        let (line, col) = view.cursor(cx);
        let chosen = editor.selected_range();
        let selection = (!chosen.is_empty()).then(|| {
            let mut shown = text.slice(chosen.clone()).to_string();
            shown.truncate(shown.floor_char_boundary(TEXT_MAX));
            json!({ "from": place(chosen.start), "to": place(chosen.end), "bytes": chosen.len(), "text": shown })
        });
        let (tabs, lines) = (editor.indent_tab_size(), text.lines_len());
        let rows = editor.visible_row_range().unwrap_or(0..0);
        let language = Some(view.language().to_string()).filter(|l| !l.is_empty() && l != "text").unwrap_or_else(|| "plain".into());
        let mut state = json!({
            "tab_id": tab_id,
            "path": sync.path(),
            "view": "file",
            "dirty": sync.dirty(),
            "language": language,
            "lines": lines,
            "bytes": text.len(),
            "eol": if sync.eol() == "\r\n" { "crlf" } else { "lf" },
            "indent": if tabs.hard_tabs { "tabs".into() } else { format!("spaces:{}", tabs.tab_size) },
            "cursor": { "line": line, "col": col },
            "selection": selection,
            "disk": if sync.missing() { "missing" } else if sync.conflict() { "changed" } else { "same" },
            "wrap": view.soft_wrap(cx),
            "visible": { "from": rows.start + 1, "to": rows.end.min(lines) },
        });
        if let Some(why) = sync.refused() {
            state["refused"] = why.into();
        }
        let counts = match self.bases.get(&tab_id).and_then(|of| of.tracked) {
            Some(true) => view.git_counts(),
            Some(false) => Some([lines, 0, 0]), // (all of a new file is)
            None => None,
        };
        if let Some([added, modified, removed]) = counts {
            state["git"] = json!({ "tracked": self.bases[&tab_id].tracked, "added": added, "modified": modified, "removed": removed });
        }
        state
    }

    /// Shows a Markdown tab's source or its preview, at the same place; the keyboard stays where it is.
    fn show_source(&mut self, tab_id: u64, source: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Mounted { view: FileView::Markdown(view), doc: Some((doc, _)), source: known, .. }) = self.files.get_mut(&tab_id) else { return };
        *known = source;
        let (view, text) = (view.clone(), doc.read(cx).sync().text().clone());
        let mode = if source { MarkdownMode::Source } else { MarkdownMode::Preview };
        if view.read(cx).mode() == mode {
            return;
        }
        let (code, focused) = (view.read(cx).source().clone(), window.focused(cx));
        let ours = view.focus_handle(cx).contains_focused(window, cx);
        if source {
            let line = preview_line(view.read(cx), &Outline::of(text), cx);
            code.update(cx, |e, cx| e.go_to(line as usize, 1, cx));
        }
        view.update(cx, |v, cx| v.set_mode(mode, window, cx));
        if !source {
            let line = code.read(cx).editor().read(cx).visible_row_range().map_or(code.read(cx).cursor(cx).0, |rows| rows.start + 1);
            view.update(cx, |v, cx| show_line(v, line, cx));
        }
        match focused {
            _ if ours => {}
            Some(focused) => window.focus(&focused, cx),
            None => window.blur(cx),
        }
    }

    /// The tab's document changed in some way: its facts, and the commands that waited for it.
    fn doc_changed(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        self.tell(tab_id, cx);
        self.outline(tab_id, cx);
        self.read_symbols(tab_id, cx);
        let Some(Mounted { doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        if self.heads.get(&tab_id).is_some_and(|(of, _)| *of != doc.read(cx).sync().text_id()) {
            self.compare_with_head(tab_id, TYPING, cx);
        }
        let Some(Mounted { doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        // (it is asked for again once the typing stops)
        self.blaming.retain(|tab, (of, _)| *tab != tab_id || *of == doc.read(cx).sync().text_id());
        let (open, settled, rev) = {
            let sync = doc.read(cx).sync();
            (sync.is_open() || sync.refused().is_some(), sync.settled(), sync.rev())
        };
        let ready = |c: &mut Call| {
            c.tab_id == tab_id
                && match c.waits {
                    Waits::Open => open,
                    Waits::Preview => false, // (preview_changed)
                    Waits::Op(_) => false,   // (op_over)
                    Waits::Settled => settled,
                    Waits::Text(of) => rev >= of,
                }
        };
        for call in self.calls.extract_if(.., ready).collect::<Vec<_>>() {
            if call.waits == Waits::Open {
                self.run_soon(call, cx);
            } else {
                self.answer(&call.id, &CommandResult::ok(), true);
            }
        }
    }

    /// The Markdown tab's preview changed in some way: its facts, and what waited for its text.
    fn preview_changed(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        self.tell(tab_id, cx);
        self.apply_goto(tab_id, cx);
        let Some(Mounted { view: FileView::Markdown(view), doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        if self.calls.iter().any(|c| c.tab_id == tab_id && c.waits == Waits::Preview) && preview_current(view.read(cx), doc.read(cx), cx) {
            for call in self.calls.extract_if(.., |c| c.tab_id == tab_id && c.waits == Waits::Preview).collect::<Vec<_>>() {
                self.run_soon(call, cx);
            }
        }
    }

    // ---- what becomes of the document commands ----

    /// The core's answer to a document command. What the document makes of it (it may ask again) it
    /// says in events, which are heard once this update is over: between these two.
    fn on_doc_result(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) -> bool {
        let asked = self.link.asked.borrow_mut().remove(id).filter(|_| !result.pending);
        let Some(asked) = asked else { return self.docs.update(cx, |d, cx| d.on_result(id, result, cx)) };
        let this = cx.weak_entity();
        if !result.ok || asked.what == Doing::Open {
            let this = this.clone();
            cx.defer(move |cx| drop(this.update(cx, |this, _| this.replied = Some(asked))));
        }
        let ours = self.docs.update(cx, |d, cx| d.on_result(id, result, cx));
        cx.defer(move |cx| drop(this.update(cx, |this, _| this.replied = None)));
        ours
    }

    /// The tab's document as it is now, if it is this one.
    fn sync_of<'a>(&self, tab_id: u64, doc_id: u64, cx: &'a App) -> Option<Ref<'a, DocSync>> {
        let (doc, _) = self.files.get(&tab_id)?.doc.as_ref()?;
        Some(doc.read(cx).sync()).filter(|s| s.doc_id() == doc_id)
    }

    /// The save, reload or keep is over: who asked for this very one hears how it ended, once the
    /// text here (at `rev` now) has it.
    fn op_over(&mut self, op: u64, end: &OpEnd, rev: u64) {
        let result = match end {
            OpEnd::Done(at) if rev < *at => {
                for call in self.calls.iter_mut().filter(|c| c.waits == Waits::Op(op)) {
                    call.waits = Waits::Text(*at);
                }
                return;
            }
            OpEnd::Done(_) => CommandResult::ok(),
            OpEnd::Conflict => CommandResult::fail(CHANGED_ON_DISK),
            OpEnd::Failed(why) => CommandResult::fail(why),
        };
        for call in self.calls.extract_if(.., |c| c.waits == Waits::Op(op)).collect::<Vec<_>>() {
            self.answer(&call.id, &result, result.ok);
        }
    }

    /// What `asked` was for came to nothing: what waited for the text to go hears of an edit the core
    /// refused, or a snapshot that leaves the text to the user ([`Self::op_over`]: the others).
    fn command_failed(&mut self, doc_id: u64, asked: &Asked, event: &SyncEvent, cx: &mut Context<Self>) {
        let (why, held) = match event {
            SyncEvent::Failed(why) => (why.as_str(), false),
            SyncEvent::Conflict => (CHANGED_ON_DISK, true),
            _ => return,
        };
        let ours: HashSet<u64> = self.files.keys().copied().filter(|id| self.sync_of(*id, doc_id, cx).is_some()).collect();
        // (the file changed, and that is all: what waited goes on, and hears of it from the core)
        let goes_on = || self.link.asked.borrow().values().any(|a| a.doc_id == doc_id && matches!(a.what, Doing::Edit | Doing::Save | Doing::Reload | Doing::Keep));

        let (calls, comparisons): (Vec<Call>, bool) = match &asked.what {
            Doing::Open if !held || goes_on() => return, // (not held: it is opened again, and then they go)
            Doing::Open | Doing::Edit => (self.calls.extract_if(.., |c| ours.contains(&c.tab_id) && c.waits == Waits::Settled).collect(), !held),
            Doing::Compare(_) => (Vec::new(), true),
            _ => return,
        };
        for call in calls {
            self.answer(&call.id, &CommandResult::fail(why), false);
        }
        if comparisons {
            let of = |id: &u64| match (&asked.what, self.files.get(id).map(|m| &m.view)) {
                (Doing::Compare(asked), Some(FileView::Compare(_, against))) => asked == against,
                _ => true,
            };
            for tab_id in self.comparing.extract_if(|id| ours.contains(id) && of(id)).collect::<Vec<_>>() {
                self.no_comparison(tab_id, why, cx);
            }
        }
    }

    // ---- window.tab_facts of the files ----

    /// Tells the core what it does not have of a file's tab. An editor's text that is not saved: the
    /// tab is no preview any more, which another file would replace, and the answer to that says the
    /// core knows ([`Unsaved`]).
    fn tell(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&tab_id).filter(|_| self.online) else { return };
        let Some((doc, _)) = &file.doc else { return };
        let (md, editor) = match &file.view {
            FileView::Editor(_) => (None, true),
            FileView::Markdown(view) => {
                let (view, o) = (view.read(cx), &file.outline);
                // (find in its source is the editor's own: -1 there, as with no find)
                let matches = view.finding().map_or(-1, |bar| bar.read(cx).found().len() as i64);
                (doc.read(cx).sync().is_open().then(|| MdFacts { line: preview_line(view, o, cx), links: o.links.len() as i64, headings: o.headings, matches }), false)
            }
            FileView::Image(_) | FileView::Compare(..) => return,
        };
        let facts = TabFacts { dirty: doc.read(cx).sync().dirty(), md, ..Default::default() };
        if file.told.as_ref() == Some(&facts) || !self.link.send(&out::tab_facts(tab_id, Some(&facts))) {
            return;
        }
        let (dirty, was) = (facts.dirty, file.told.replace(facts).is_some_and(|f| f.dirty));
        if dirty != was && editor {
            let unsaved = if dirty { Unsaved::Told(self.command(json!({ "type": "keep_tab", "tab_id": tab_id }))) } else { Unsaved::Unknown };
            if let Some(file) = self.files.get_mut(&tab_id) {
                file.unsaved = unsaved;
            }
        }
    }

    /// Reads a Markdown tab's text again, off the main thread.
    fn outline(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&tab_id).filter(|f| matches!(f.view, FileView::Markdown(_))) else { return };
        let Some((doc, _)) = &file.doc else { return };
        let (text, id) = (doc.read(cx).sync().text().clone(), doc.read(cx).sync().text_id());
        if file.outline.of == Some(id) {
            file.outlining = None;
            return;
        }
        let read = cx.background_spawn(async move { Outline::of(text) });
        file.outlining = Some(cx.spawn(async move |this, cx| {
            let outline = read.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(file) = this.files.get_mut(&tab_id) {
                    file.outline = Outline { of: Some(id), ..outline };
                    this.tell(tab_id, cx);
                }
            });
        }));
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
            WindowOp::WatchFolder => {
                self.asked_folders.insert(PathBuf::from(&request.path));
                self.watch_folders();
            }
            // (`watch_sync`: `live.watch` has them, which comes with the state)
            WindowOp::ViewDrop => self.close_tab(tab_id, cx),
            WindowOp::ViewMoved => self.moved(tab_id, &request.path, cx),
            // (`changes_diff` is for a window in the core's own process: this one has the diff of the core's views)
            _ => {}
        }
    }

    /// The answer to a window.request that is a surface's to give. None: the owner's.
    pub fn window_request(&self, request: &WindowRequest, cx: &mut App) -> Option<WindowReply> {
        match request.op {
            WindowOp::CopySelection => Some(WindowReply { ok: self.terminals.get(&request.tab_id)?.update(cx, |t, cx| t.copy(cx)), ..Default::default() }),
            _ => None,
        }
    }

    /// A terminal's cells on a screen of this scale, and the room around them.
    #[cfg(unix)]
    pub fn cells(&self, scale: f32, cx: &App) -> (Metrics, Pixels) {
        (Metrics::at(&self.terminal.font, cx.text_system(), scale), self.terminal.padding)
    }

    /// The grid a tab's terminal starts with: the core asks before its program runs, and so mostly before it says
    /// that there is such a tab. That one comes to the pane with the focus. `at`: where a tab is drawn; `one`:
    /// the room for the tab of a session that has no other.
    pub fn term_fit(&self, tab_id: u64, scale: f32, at: impl Fn(u64) -> Option<Bounds<Pixels>>, one: Option<Size<Pixels>>, cx: &App) -> Option<WindowReply> {
        let metrics = Metrics::at(&self.terminal.font, cx.text_system(), scale);
        let pane_of = |tab_id: u64| {
            let (session, tab) = self.state.all().find(|(_, t)| t.id == tab_id)?;
            self.state.all().filter(|(s, t)| (s.id, t.pane) == (session.id, tab.pane)).find_map(|(_, t)| at(t.id)).map(|at| at.size)
        };
        // (one that is not on screen keeps the size it has)
        let has = || self.terminals.get(&tab_id)?.read(cx).terminal().map(|t| (t.cols(), t.rows()));
        let (cols, rows) = match pane_of(tab_id) {
            None if let Some(has) = has() => has,
            room => metrics.fits(room.or_else(|| pane_of(self.active_tab())).or(one)?, self.terminal.padding)?,
        };
        let cell = [metrics.cell_w, metrics.cell_h].map(|v| f32::from(v) * metrics.scale);
        Some(WindowReply { ok: true, cols, rows, cell, ..Default::default() })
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
        let mut tabs = full;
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
                    self.state.checkouts = v.files.checkouts.into_iter().map(|c| c.path).collect();
                }
                "projects" => {
                    let Some(ProjectsSection { projects, selected_project }) = read(name, section) else { continue };
                    self.state.project = projects.into_iter().find(|p| p.id == selected_project && p.machine == 0).map(|p| p.cwd);
                }
                "settings" => {
                    let Some(SettingsSection { mut settings }) = read(name, section) else { continue };
                    self.browsers.update(cx, |b, cx| b.set_agent_name(&settings.agent_name, cx));
                    self.dim_panes = !settings.dim_panes_off;
                    self.keep_sessions = settings.keep_sessions;
                    look::know_accounts(settings.accounts());
                    self.atlas_folder = AtlasFolder { own: settings.folders.atlas, main: settings.home_dir };
                }
                "live" => {
                    let Some(LiveSection { live: CoreLiveRow { watch, harness } }) = read(name, section) else { continue };
                    self.state.config = watch;
                    // (none is said in words of its own)
                    self.set_install(if harness.term_id == 0 { InstallRun::default() } else { harness }, cx);
                }
                "docs" => {
                    let Some(rows) = read::<DocsSection>(name, section) else { continue };
                    self.docs.update(cx, |d, cx| {
                        d.on_rows(&rows.docs, cx);
                        d.on_recoverable(&rows.docs_recoverable, cx);
                    });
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
        let shown = self.active_tab();
        self.finding_commit.take_if(|(tab, _)| *tab != shown); // the user went on
        if tabs {
            self.sync_tabs(&programs, cx);
            self.note_soon(cx);
        }
        self.watch_folders();
        cx.notify();
    }

    fn set_install(&mut self, run: InstallRun, cx: &mut Context<Self>) {
        if run.term_id != self.install.term_id {
            self.terminals.remove(&self.install.term_id);
        }
        if run != self.install {
            self.install = run.clone();
            cx.emit(SurfacesEvent::Install(run));
        }
    }

    /// The core hears of what changes in the folders it asked for, in those of what is open (it asks only when
    /// it first reads one, which may have been for another window) and where agents have their settings.
    fn watch_folders(&mut self) {
        let sessions = self.state.sessions.iter().filter(|s| s.machine == 0 && !s.home).map(|s| &s.cwd);
        let work = sessions.chain(&self.state.project).chain(&self.state.checkouts).chain(&self.asked_folders);
        let work = work.filter(|f| f.is_absolute()).cloned().collect();
        self.folders.set(Folders { work, config: self.state.config.clone() });
    }

    /// The tabs are State's: new ones are there to be shown, gone ones close.
    fn sync_tabs(&mut self, programs: &HashMap<u64, (bool, i64, u64)>, cx: &mut Context<Self>) {
        let now: BTreeSet<u64> = self.state.all().map(|(_, t)| t.id).collect();
        for tab_id in std::mem::replace(&mut self.listed, now.clone()).difference(&now) {
            self.drop_tab(*tab_id, false, cx); // nobody was asked: the core keeps unsaved text
            self.closed.gone(*tab_id);
        }
        // (another core may have another tab by the same id)
        self.diffs.retain(|tab_id, _| self.state.tab(*tab_id).is_some_and(|t| t.kind().0 == "changes_tab"));
        self.browsers.update(cx, |b, cx| {
            b.set_sessions(self.state.browser_sessions(), cx);
            b.set_current_session(self.state.current);
        });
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
    pub fn kind(&self, tab_id: u64) -> Option<SurfaceKind> {
        self.state.tab(tab_id).map(TabRow::surface)
    }

    /// The file of this Mac that a tab shows.
    pub fn file_path(&self, tab_id: u64) -> Option<&str> {
        self.state.tab(tab_id).filter(|tab| tab.machine == 0)?.kind().1.map(|fields| fields.path.as_str()).filter(|path| !path.is_empty())
    }

    /// The session's comments that wait to be sent.
    pub fn comments_of(&self, session: u64) -> Vec<Comment> {
        let rows = self.state.sessions.iter().filter(|s| s.id == session).flat_map(|s| &s.comments).filter(|c| !c.resolved);
        rows.map(|c| Comment { id: c.id, what: c.what.clone(), text: c.text.clone() }).collect()
    }

    /// What the session's agents do, in a word.
    pub fn agents_of(&self, session: u64) -> &'static str {
        let tabs = self.state.tabs.get(&session).map_or(&[][..], Vec::as_slice);
        let any = |agent: &str| tabs.iter().any(|t| t.agent == agent);
        match () {
            () if any("working") => "Working",
            () if tabs.iter().any(|t| t.question || t.waiting) => "Needs you",
            () if any("error") => "Error",
            () if any("idle") => "Idle",
            () => "Linked",
        }
    }

    /// The tab that has the user's focus in the session on screen (0: none).
    /// The agent's own id of the conversation in a tab. "": not known.
    pub fn conversation(&self, tab_id: u64) -> &str {
        let Some((session, tab)) = self.state.all().find(|(_, t)| t.id == tab_id) else { return "" };
        match tab.kind() {
            ("pi_tab", _) => &session.pi_session_id,
            (_, fields) => fields.map_or("", |fields| &fields.session_id),
        }
    }

    /// How many programs of this Mac end with the core (`quit_would_stop`, src/core/state.odin).
    pub fn ends_with_core(&self) -> usize {
        let runs = |t: &TabRow| t.status == "running" && matches!(t.surface(), SurfaceKind::Terminal | SurfaceKind::App);
        self.state.local().filter(|(_, t)| runs(t) && !(self.keep_sessions && t.live.held)).count()
    }

    pub fn active_tab(&self) -> u64 {
        self.session_tab(if self.state.home_open { self.state.home } else { self.state.current })
    }

    /// The session on screen and its tabs, those of its IDE too, as they stand; without the pages of Atlas's.
    pub fn on_screen(&self) -> (u64, Vec<u64>) {
        let session = if self.state.home_open { self.state.home } else { self.state.current };
        let tabs = self.state.tabs.get(&session).into_iter().flatten().filter(|tab| tab.kind().0 != "atlas_view_tab");
        (session, tabs.map(|tab| tab.id).collect())
    }

    pub fn has_tab(&self, tab_id: u64) -> bool {
        self.listed.contains(&tab_id)
    }

    /// The panes of the session on screen, each with those of its tabs that `at` has a place for.
    pub fn pane_places<T>(&self, at: impl Fn(u64) -> Option<T>) -> (u64, BTreeMap<u64, Option<T>>) {
        let session = if self.state.home_open { self.state.home } else { self.state.current };
        let mut panes = BTreeMap::new();
        for (_, tab) in self.state.local().filter(|(s, t)| s.id == session && t.pane != 0) {
            let place = panes.entry(tab.pane).or_insert(None);
            *place = place.take().or_else(|| at(tab.id));
        }
        (session, panes)
    }

    /// Whether the tab is in a pane without the keyboard, and such a pane is to look it.
    pub fn is_dimmed(&self, tab_id: u64) -> bool {
        self.dim_panes && self.state.tab(self.active_tab()).zip(self.state.tab(tab_id)).is_some_and(|(active, tab)| active.pane != tab.pane)
    }

    /// Where Atlas's prompt may be.
    pub fn atlas_folder(&self) -> &AtlasFolder {
        &self.atlas_folder
    }

    /// The same in one session.
    pub fn session_tab(&self, session: u64) -> u64 {
        self.state.sessions.iter().find(|s| s.id == session).map_or(0, |s| s.active_tab)
    }

    // ---- tabs the user closes ----

    /// The user closes this tab: once it is gone they can have it back.
    pub fn closing(&mut self, tab_id: u64) {
        let row = self.state.local().find(|(_, t)| t.id == tab_id);
        if let Some((session, tab, open)) = row.and_then(|(s, t)| Some((s, t, t.reopens()?))) {
            let file = matches!(tab.kind().0, "editor_tab" | "markdown_tab");
            self.closed.closing(Closed { tab_id, session: session.id, open, outlives: session.agent == "files" && file });
        }
    }

    /// They were asked, and it stays.
    pub fn close_cancelled(&mut self, tab_id: u64) {
        self.closed.cancelled(tab_id);
    }

    /// A close modal outside the protected layer (unsent comments) was cancelled.
    pub fn close_cancelled_all(&mut self) {
        self.closed.cancelled_all();
    }

    pub fn can_reopen(&self) -> bool {
        self.closed.any(|id| self.state.sessions.iter().any(|s| s.id == id))
    }

    /// The commands that open the tab closed last again.
    pub fn reopen(&mut self) -> Vec<Value> {
        let state = &self.state;
        let on_screen = if state.home_open { state.home } else { state.current };
        self.closed.reopen(on_screen, |id| state.sessions.iter().any(|s| s.id == id)).unwrap_or_default()
    }

    // ---- what the menus do in a tab ----

    /// Whether a file has unsaved changes, here or in the core.
    pub fn unsaved(&self, cx: &App) -> bool {
        let docs = self.docs.read(cx);
        !docs.unsaved().is_empty() || !docs.dirty_unseen(cx).is_empty()
    }

    /// Those files.
    pub fn unsaved_files(&self, cx: &App) -> Vec<String> {
        self.docs.read(cx).unsaved_anywhere(cx)
    }

    /// What is typed in any editor is in its document.
    pub fn absorb_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let editors: Vec<_> = self.files.values().filter_map(|file| file.view.code(cx)).collect();
        for editor in editors {
            editor.update(cx, |e, cx| e.absorb_typed(window, cx));
        }
    }

    pub fn docs(&self) -> &Entity<DocStore> {
        &self.docs
    }

    /// Where the tabs are, once there was one.
    pub fn window(&self) -> Option<AnyWindowHandle> {
        self.window
    }

    /// The files with unsaved changes here, and their texts.
    pub fn unsaved_texts(&self, cx: &App) -> Vec<(OpenDoc, Rope)> {
        let docs = self.docs.read(cx);
        docs.dirty(cx).iter().map(|doc| (docs.file_of(doc, cx), doc.read(cx).sync().text().clone())).collect()
    }

    /// Saves every file with unsaved changes, but none that is another on disk by now: its tab asks.
    pub fn save_all(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb_typed(window, cx);
        let (dirty, unseen) = (self.docs.read(cx).dirty(cx), self.docs.read(cx).dirty_unseen(cx));
        let (asks, saves): (Vec<_>, Vec<_>) = dirty.into_iter().partition(|doc| doc.read(cx).sync().conflict());
        for doc in saves {
            doc.update(cx, |d, cx| _ = d.save(cx));
        }
        for doc_id in unseen {
            self.command(json!({ "type": "doc_save", "doc_id": doc_id }));
        }
        if let Some(doc) = asks.first() {
            let more = if asks.len() > 1 { format!(" and {} more", asks.len() - 1) } else { String::new() };
            cx.emit(SurfacesEvent::Toast(format!("Not saved: {}{more} changed on disk. Its tab has the choices.", doc.read(cx).sync().path())));
        }
    }

    // ---- unsaved text the core kept ----

    /// The files the core kept unsaved text of, and whether each is gone from disk.
    pub fn recoverable(&self, cx: &App) -> Vec<(String, bool)> {
        self.docs.read(cx).recoverable().iter().map(|row| (row.path.clone(), row.missing)).collect()
    }

    fn recover(&mut self, doc: &Entity<Document>, what: Recover, cx: &mut Context<Self>) {
        let Some(journal_id) = doc.read(cx).recoverable().map(|row| row.journal_id.clone()) else { return };
        let action = match what {
            Recover::Restore => "restore",
            Recover::Compare => "compare",
            Recover::Discard => "discard",
        };
        let id = self.command(json!({ "type": "doc_recover", "journal_id": journal_id, "action": action }));
        if what == Recover::Compare {
            self.recovering.insert(id, doc.downgrade());
        }
    }

    fn compare_recovered(&mut self, doc: WeakEntity<Document>, result: &CommandResult, cx: &mut Context<Self>) {
        #[derive(Deserialize)]
        struct Texts {
            text: String,
            disk: String,
        }
        let Some(Texts { text, disk }) = result.data.as_ref().and_then(|data| serde_json::from_str(data.get()).ok()) else {
            return cx.emit(SurfacesEvent::Toast("The kept text could not be compared with the file".into()));
        };
        let whole = is_whole(&text) && is_whole(&disk);
        let patch = cx.background_spawn(async move { TextDiff::configure().timeout(DIFF_TIME).diff_lines(&disk, &text).unified_diff().to_string() });
        cx.spawn(async move |_, cx| {
            let patch = patch.await.into();
            let _ = doc.update(cx, |d, cx| d.set_comparison(Some(Comparison { patch, whole }), cx));
        })
        .detach();
    }

    /// Runs `command` in the editor of the tab's file, wherever the keyboard is. The user goes on in the
    /// editor, so it comes up (a Markdown tab may show its preview) and takes the keyboard; not for a save.
    /// A preview and a diff have a find of their own.
    pub fn in_editor(&mut self, tab_id: u64, command: CodeCommand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((_, diff, _)) = &self.commit {
            return diff.update(cx, |v, cx| if command == CodeCommand::Find { v.find(window, cx) } else { v.find_step(command == CodeCommand::FindPrevious, window, cx) });
        }
        let _ = self.mount(tab_id, window, cx);
        let view = self.files.get(&tab_id).map(|m| m.view.clone());
        let back = command == CodeCommand::FindPrevious;
        if matches!(command, CodeCommand::Find | CodeCommand::FindNext | CodeCommand::FindPrevious) {
            let diff = match &view {
                Some(FileView::Markdown(view)) if view.read(cx).mode() == MarkdownMode::Preview => {
                    return view.update(cx, |v, cx| if command == CodeCommand::Find { v.find(window, cx) } else { v.find_step(back, window, cx) });
                }
                Some(FileView::Compare(diff, _)) => Some(diff.clone()),
                Some(_) => None,
                None => self.diffs.get(&tab_id).cloned(),
            };
            if let Some(diff) = diff {
                return diff.update(cx, |v, cx| if command == CodeCommand::Find { v.find(window, cx) } else { v.find_step(back, window, cx) });
            }
        }
        let Some((view, code)) = view.and_then(|view| Some((view.clone(), view.code(cx)?))) else { return };
        if command != CodeCommand::Save {
            if let FileView::Markdown(view) = &view {
                view.update(cx, |v, cx| v.set_mode(MarkdownMode::Source, window, cx));
            }
            // (a step from match to match in the bar's field goes on there)
            let shown = code.read(cx);
            let bar = shown.comparison().map_or_else(|| shown.finding(), |diff| diff.read(cx).finding());
            if !(matches!(command, CodeCommand::FindNext | CodeCommand::FindPrevious) && bar.is_some()) {
                window.focus(&code.focus_handle(cx), cx);
            }
        }
        code.update(cx, |e, cx| e.run(command, window, cx));
    }

    /// The diff in the tab.
    pub fn diff(&self, tab_id: u64) -> Option<&Entity<DiffView>> {
        match self.files.get(&tab_id).map(|m| &m.view) {
            Some(FileView::Compare(view, _)) => Some(view),
            _ => self.diffs.get(&tab_id),
        }
    }

    /// What is selected in the tab's editor.
    pub fn selected_text(&self, tab_id: u64, cx: &App) -> String {
        self.files.get(&tab_id).and_then(|m| m.view.code(cx)).map(|code| code.read(cx).selected_text(cx)).unwrap_or_default()
    }

    /// The find bar over a terminal that is open.
    pub fn term_find(&self, tab_id: u64) -> Option<&Entity<TermFind>> {
        self.finds.get(&tab_id)
    }

    /// Opens it, or goes back to it.
    pub fn find_in_terminal(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(terminal) = self.terminals.get(&tab_id).cloned() else { return };
        let find = self.finds.entry(tab_id).or_insert_with(|| {
            let (find, focus) = (cx.new(|cx| TermFind::new(terminal.clone(), window, cx)), terminal.focus_handle(cx));
            cx.subscribe_in(&find, window, move |this, _, _: &DismissEvent, window, cx| {
                this.finds.remove(&tab_id);
                window.focus(&focus, cx);
                cx.notify();
            })
            .detach();
            find
        });
        find.clone().update(cx, |find, cx| find.show(window, cx));
        cx.notify();
    }

    // ---- looks ----

    /// The terminals draw with colours and a font of their own: the look's as it is now, whichever part of
    /// it changed. (Editors and panels read it as they draw.)
    fn follow_look(&mut self, cx: &mut Context<Self>) {
        let kit = cx.kit();
        let palette = TermPalette::of(kit.palette());
        let font = TermFont { family: kit.typography().mono_family.clone(), size: px(kit.typography().mono), ..self.terminal.font.clone() };
        if self.terminal.palette != palette {
            self.terminal.palette = palette;
            for terminal in self.terminals.values() {
                terminal.update(cx, |t, cx| t.set_palette(self.terminal.palette.clone(), cx));
            }
        }
        if self.terminal.font != font {
            self.terminal.font = font;
            for terminal in self.terminals.values() {
                terminal.update(cx, |t, cx| t.set_font(self.terminal.font.clone(), cx));
            }
            cx.emit(SurfacesEvent::Placed);
        }
    }

    /// The window's screen: its maximum frames per second, and its scale.
    pub fn set_display(&mut self, fps: u32, scale: f32, cx: &mut Context<Self>) {
        self.apps.update(cx, |a, cx| a.set_display(fps, scale, cx));
    }

    /// What the core's requests change here.
    #[cfg(test)]
    pub fn traces(&self) -> String {
        // (by their views: a tab that is let go of while it is on screen is made anew)
        let terminals = self.terminals.iter().map(|(tab, view)| (tab, Some(view.entity_id())));
        let files = self.files.iter().map(|(tab, file)| match &file.view {
            FileView::Editor(view) => (tab, Some(view.entity_id())),
            FileView::Markdown(view) => (tab, Some(view.entity_id())),
            FileView::Image(_) | FileView::Compare(..) => (tab, None),
        });
        format!("{:?} {:?} {:?}", terminals.chain(files).collect::<BTreeMap<_, _>>(), self.goto.keys().collect::<BTreeSet<_>>(), self.asked_folders)
    }

    #[cfg(test)]
    pub fn app_display(&self, cx: &App) -> (u32, f32) {
        self.apps.read(cx).display()
    }

    // ---- views ----

    /// The tab's view, by its kind in State. None: not a surface, or one this window can't show.
    pub fn mount(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyView> {
        self.window = Some(window.window_handle());
        if tab_id != 0 && tab_id == self.install.term_id {
            return Some(self.mount_terminal(tab_id, window, cx).into());
        }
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
        if let Some(terminal) = self.terminals.get(&tab_id) {
            return terminal.clone();
        }
        let row = self.state.tab(tab_id);
        let options = TerminalOptions { local: row.is_none_or(|t| t.machine == 0), cwd: row.map(|t| t.cwd.clone()).filter(|c| !c.is_empty()).map(PathBuf::from), ..self.terminal.clone() };
        let link = self.link.clone();
        let terminal = cx.new(|cx| TerminalView::new(tab_id, options, move |out| link.send_frame(&out), window, cx).expect("memory for a terminal"));
        cx.subscribe_in(&terminal, window, move |this, _, event, window, cx| match event {
            TerminalEvent::OpenLink { link, in_tab } => this.open_terminal_link(tab_id, link, *in_tab, cx),
            TerminalEvent::LinkMenu { link, position } => this.show_link_menu(tab_id, link, *position, window, cx),
            TerminalEvent::Typed => this.tell_typed(tab_id),
            _ => {}
        })
        .detach();
        if self.visible.contains(&tab_id) {
            terminal.update(cx, |t, cx| t.set_visible(true, cx));
        }
        self.terminals.insert(tab_id, terminal.clone());
        terminal
    }

    /// The user writes in an agent's prompt: the core puts no message of its own into it, and no Enter
    /// after one, until it is sent. Said until State has it, and so again after each prompt.
    fn tell_typed(&self, tab_id: u64) {
        let row = self.state.tab(tab_id);
        if row.is_some_and(|t| t.machine == 0 && t.takes_messages() && !t.live.claude_typed) {
            self.link.send(&out::window_command("", &WindowCommand::ClaudeTyped { tab_id }, true));
        }
    }

    fn open_terminal_link(&mut self, tab_id: u64, link: &LinkTarget, in_tab: bool, cx: &mut Context<Self>) {
        match link {
            LinkTarget::Url(url) => drop(self.open_link(tab_id, url, json!({ "type": "terminal_link", "tab_id": tab_id, "url": url, "external": !in_tab }), cx)),
            LinkTarget::File(f) => {
                let show = json!({ "type": "show_file", "path": f.path, "line": f.line.unwrap_or(0), "anchor": f.anchor.as_deref().unwrap_or_default(), "session": self.state.session_of(tab_id) });
                let asked = self.open_link(tab_id, &f.path.to_string_lossy(), show, cx);
                // (show_file has no column)
                if let (Some(id), Some(line), Some(column)) = (asked, f.line, f.column) {
                    self.columns.insert(id, (line as usize, column as usize));
                }
            }
        }
    }

    fn show_link_menu(&mut self, tab_id: u64, link: &LinkTarget, position: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        let does = |label: &str, act: fn(&mut Self, u64, &LinkTarget, &mut Context<Self>)| {
            let (this, link) = (this.clone(), link.clone());
            PopupMenuItem::new(label.to_owned()).on_click(move |_, _, cx| drop(this.update(cx, |this, cx| act(this, tab_id, &link, cx))))
        };
        let copy: fn(&mut Self, u64, &LinkTarget, &mut Context<Self>) = |_, _, link, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(match link {
                LinkTarget::Url(url) => url.clone(),
                LinkTarget::File(f) => f.path.to_string_lossy().into_owned(),
            }))
        };
        // (Atlas has no browser tabs, and another machine's are in its own window)
        let in_tab = tab_id != 0 && self.state.local().any(|(s, t)| t.id == tab_id && s.id != self.state.home);
        let (shown, items) = match link {
            LinkTarget::Url(url) => {
                let mut items = vec![does("Open link", |this, tab, link, cx| this.open_terminal_link(tab, link, false, cx))];
                if in_tab && !url.get(..7).is_some_and(|scheme| scheme.eq_ignore_ascii_case("mailto:")) {
                    items.push(does("Open in browser tab", |this, tab, link, cx| this.open_terminal_link(tab, link, true, cx)));
                }
                items.push(does("Copy link", copy));
                (url.clone(), items)
            }
            LinkTarget::File(f) => {
                let place = [f.line, f.column].into_iter().flatten().map(|n| format!(":{n}")).collect::<String>();
                let items = vec![
                    does("Open in Deckhand", |this, tab, link, cx| this.open_terminal_link(tab, link, false, cx)),
                    does("Reveal in Finder", |this, _, link, _| {
                        if let LinkTarget::File(f) = link {
                            this.command(json!({ "type": "reveal_in_finder", "path": f.path }));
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
            if this.link_menu.take_if(|(_, menu, _)| menu == closed).is_some()
                && let Some(focus) = this.focus_handle(tab_id, cx)
            {
                window.focus(&focus, cx);
            }
            cx.notify();
        })
        .detach();
        self.link_menu = Some((tab_id, menu, position));
        cx.notify();
    }

    /// The menu of a link that is open over this terminal, and where, in the window.
    pub fn link_menu(&self, tab_id: u64) -> Option<(Entity<PopupMenu>, Point<Pixels>)> {
        self.link_menu.as_ref().filter(|(tab, ..)| *tab == tab_id).map(|(_, menu, at)| (menu.clone(), *at))
    }

    fn file(&self, path: &str, tab_id: u64) -> Option<&FileView> {
        self.files.get(&tab_id).filter(|m| m.path == path).map(|m| &m.view)
    }

    fn open_doc(&mut self, path: &str, tab_id: u64, cx: &mut Context<Self>) -> Entity<Document> {
        self.unmount_file(tab_id, false, cx);
        self.document(path, tab_id, cx)
    }

    /// The document of a file for a tab, or for none (0): who opens it so closes tab 0 of it again.
    pub fn document(&mut self, path: &str, tab_id: u64, cx: &mut Context<Self>) -> Entity<Document> {
        let known = self.docs.read(cx).get(path, cx).is_some();
        let doc = self.docs.update(cx, |d, cx| d.open(path, tab_id, cx));
        if !known {
            // (once for the document, however many tabs show it)
            cx.subscribe(&doc, |this, doc, event, cx| {
                if let SyncEvent::OpOver { op, end } = event {
                    this.op_over(*op, end, doc.read(cx).sync().rev());
                    if Path::new(doc.read(cx).sync().path()).ends_with(CONFIG) {
                        this.read_rules(cx);
                    }
                }
                if *event == SyncEvent::Untidied {
                    let path = doc.read(cx).sync().path().to_owned();
                    cx.emit(SurfacesEvent::Toast(format!("{path} was saved as it is. Tidying it would change more lines than one undo can put back")));
                }
                if matches!(event, SyncEvent::Failed(_) | SyncEvent::Conflict)
                    && let Some(asked) = this.replied.take()
                {
                    let doc_id = doc.read(cx).sync().doc_id();
                    this.command_failed(doc_id, &asked, event, cx);
                }
            })
            .detach();
        }
        self.read_rules_of(&doc, tab_id, cx);
        doc
    }

    /// What the projects say of the open files may be another by now: also of those that are not on screen,
    /// which Save all saves too.
    pub fn read_rules(&mut self, cx: &mut Context<Self>) {
        // (one read for a document, however many tabs show it)
        let open: HashMap<_, _> = self.files.iter().filter_map(|(id, file)| Some((file.doc.as_ref()?.0.entity_id(), (*id, file.doc.as_ref()?.0.clone())))).collect();
        for (tab_id, doc) in open.into_values() {
            self.read_rules_of(&doc, tab_id, cx);
        }
    }

    fn read_rules_of(&self, doc: &Entity<Document>, tab_id: u64, cx: &mut Context<Self>) {
        let elsewhere = self.state.tab(tab_id).is_some_and(|tab| tab.machine != 0);
        doc.update(cx, |doc, cx| {
            let (asked, path) = (doc.ask_rules(), PathBuf::from(doc.sync().path()));
            if elsewhere {
                return doc.set_rules(asked, look::rules_elsewhere(&path), cx);
            }
            let read = cx.background_spawn(async move { look::rules(&path) });
            cx.spawn(async move |doc, cx| {
                let rules = read.await;
                doc.update(cx, |doc, cx| doc.set_rules(asked, rules, cx)).ok();
            })
            .detach();
        });
    }

    /// Hears of every `.editorconfig` over an open file, by whatever program it is written.
    fn watch_configs(&mut self, cx: &mut Context<Self>) {
        let here = |(id, _): &(&u64, &Mounted)| self.state.tab(**id).is_none_or(|tab| tab.machine == 0);
        let open: BTreeSet<PathBuf> = self.files.iter().filter(here).filter(|(_, file)| file.doc.is_some()).map(|(_, file)| PathBuf::from(&file.path)).collect();
        if self.config_watch.is_none() && !open.is_empty() {
            let folders = |files: &[PathBuf]| {
                let all: BTreeSet<&Path> = files.iter().flat_map(|file| look::config_folders(file)).collect();
                all.into_iter().filter(|dir| dir.is_dir()).map(Into::into).collect()
            };
            self.config_watch = Some(FileWatch::new(CONFIG_SETTLES, folders, |path| path.ends_with(CONFIG), Self::read_rules, cx));
        }
        if let Some(watch) = &mut self.config_watch {
            watch.sync(open.into_iter().collect());
        }
    }

    /// The images of each Markdown preview.
    fn images(&self, cx: &App) -> Vec<Entity<LocalImages>> {
        self.files.values().filter_map(|file| if let FileView::Markdown(view) = &file.view { Some(view.read(cx).images().clone()) } else { None }).collect()
    }

    /// Hears of every image a Markdown preview shows, by whatever program it is written.
    fn watch_images(&mut self, cx: &mut Context<Self>) {
        let shown: BTreeSet<PathBuf> = self.images(cx).iter().flat_map(|images| images.read(cx).paths().cloned()).collect();
        if self.image_watch.is_none() && !shown.is_empty() {
            let folders = |files: &[PathBuf]| files.iter().filter_map(|file| file.parent()).filter(|dir| dir.is_dir()).map(Into::into).collect();
            let changed = |this: &mut Self, cx: &mut Context<Self>| this.images(cx).iter().for_each(|images| images.update(cx, |images, cx| images.files_changed(cx)));
            self.image_watch = Some(FileWatch::new(CONFIG_SETTLES, folders, |_| true, changed, cx));
        }
        if let Some(watch) = &mut self.image_watch {
            watch.sync(shown.into_iter().collect());
        }
    }

    /// The user is asked, or was, whether text may go: [`DocStore::set_deciding`].
    pub fn set_deciding(&mut self, deciding: bool, cx: &mut Context<Self>) {
        self.docs.update(cx, |docs, cx| docs.set_deciding(deciding, cx));
    }

    /// Files are changed on the disk from now on, or no more: [`DocStore::hold_saves`].
    pub fn hold_saves(&mut self, hold: bool, cx: &mut Context<Self>) {
        self.docs.update(cx, |docs, cx| docs.hold_saves(hold, cx));
    }

    fn insert_file(&mut self, path: &str, tab_id: u64, view: FileView, doc: Option<Entity<Document>>, cx: &mut Context<Self>) {
        let doc = doc.map(|doc| {
            let mut events = vec![cx.subscribe(&doc, move |this, _, event, cx| this.on_doc(tab_id, event, cx)), cx.observe(&doc, move |this, _, cx| this.doc_changed(tab_id, cx))];
            if let FileView::Markdown(view) = &view {
                let preview = view.read(cx).preview().clone();
                let changed = move |this: &mut Self, cx: &mut Context<Self>| {
                    this.preview_changed(tab_id, cx);
                    this.tell_place(tab_id, cx); // its source came on or went
                };
                events.extend([cx.observe(view, move |this, _, cx| changed(this, cx)), cx.observe(&preview, move |this, _, cx| changed(this, cx))]); // it scrolled, or has a text
            }
            (doc, events)
        });
        let (outline, unsaved) = (Outline::default(), Unsaved::Unknown);
        if let Some(code) = view.code(cx) {
            cx.subscribe(&code, move |this, _, event, cx| match event {
                EditorEvent::Moved => {
                    this.note_soon(cx);
                    this.tell_place(tab_id, cx);
                }
                EditorEvent::Run(action) => cx.emit(SurfacesEvent::Run(action)),
                EditorEvent::Stage { base, text, mark } => this.stage(tab_id, base.clone(), text.clone(), mark.clone(), cx),
                EditorEvent::Blame => this.read_blame(tab_id, cx),
                EditorEvent::Commit(commit) => {
                    if let Some(path) = this.file_path(tab_id).map(PathBuf::from) {
                        cx.emit(SurfacesEvent::Commit { path, commit: commit.clone() });
                    }
                }
            })
            .detach();
            let folder = Path::new(path).parent().unwrap_or(Path::new(""));
            let cwd = self.state.tab(tab_id).map(|t| t.cwd.clone()).filter(|cwd| !cwd.is_empty());
            let shown = cwd.and_then(|cwd| folder.strip_prefix(cwd).ok()).unwrap_or(folder).to_string_lossy().into_owned();
            code.update(cx, |e, cx| {
                e.set_folder(shown, cx);
                e.set_travels(self.travel.can_go(true), self.travel.can_go(false), cx);
                e.show_blame(self.blames, cx);
            });
        }
        self.files.insert(
            tab_id,
            Mounted { path: path.into(), view, doc, source: false, outline, outlining: None, symbols: Rc::new([]), symbols_of: None, reading: None, symbol_at: None, told: None, unsaved },
        );
        self.read_symbols(tab_id, cx);
        self.apply_goto(tab_id, cx);
        self.tell(tab_id, cx);
        self.outline(tab_id, cx);
        self.read_base(tab_id, cx);
        self.watch_configs(cx);
        self.watch_images(cx);
    }

    fn on_doc(&mut self, tab_id: u64, event: &SyncEvent, cx: &mut Context<Self>) {
        let Some(Mounted { path, view, .. }) = self.files.get(&tab_id) else { return };
        match event {
            SyncEvent::Opened => {
                self.apply_goto(tab_id, cx);
                self.note_soon(cx);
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
            SyncEvent::Refused(why) if self.comparing.remove(&tab_id) => self.no_comparison(tab_id, why, cx),
            _ => {}
        }
    }

    /// Says why there is none, over the one before it if there was one.
    fn no_comparison(&mut self, tab_id: u64, why: &str, cx: &mut Context<Self>) {
        self.diff_notes.insert(tab_id, why.into());
        if let Some(Mounted { path, view: FileView::Compare(view, _), .. }) = self.files.get(&tab_id)
            && view.read(cx).message() == Some(COMPARING)
        {
            view.update(cx, |v, cx| v.set_message(path, "There is nothing to compare", cx));
        }
        cx.notify();
    }

    /// Asks for the other text of a comparison's tab, once its file is there.
    fn compare(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if let Some(Mounted { view: FileView::Compare(_, against), doc: Some((doc, _)), .. }) = self.files.get(&tab_id) {
            if against == "head" && doc.read(cx).sync().is_open() {
                self.comparing.remove(&tab_id);
                return self.compare_with_head(tab_id, Duration::ZERO, cx); // (the core has none of it)
            }
            self.comparing.insert(tab_id);
            if doc.read(cx).sync().is_open() {
                doc.update(cx, |d, cx| d.act(cx, |s| s.compare(against)));
            }
        }
    }

    // ---- git, for the editors ----

    /// Reads what git has of the tab's file, for the marks beside its lines.
    fn read_base(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(Mounted { path, view, .. }) = self.files.get(&tab_id) else { return };
        let Some(code) = view.code(cx) else { return };
        let (code, path, file) = (code.downgrade(), path.clone(), PathBuf::from(path));
        let read = cx.background_spawn(async move {
            let (tracked, base) = match git::head(&file) {
                Head::Text { text, .. } => (Some(true), git::index(&file).ok().map(|index| GitBase { head: text, index })),
                Head::New => (Some(false), None), // (it would be one long mark)
                Head::None(_) => (None, None),
            };
            (tracked, base, git::dir(&file))
        });
        let _reading = cx.spawn(async move |this, cx| {
            let (tracked, base, dir) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.is_of(tab_id, tracked, dir, cx);
                if !this.staging.contains(&path) {
                    let _ = code.update(cx, |code, cx| code.set_git(base, cx)); // (else it is read again after)
                }
            });
        });
        let (dir, tracked) = self.bases.get(&tab_id).map(|of| (of.dir.clone(), of.tracked)).unwrap_or_default();
        self.bases.insert(tab_id, Base { dir, tracked, stale: false, _reading });
    }

    /// The tab's file is of the checkout whose git folder is `dir`, and HEAD there has it or not.
    fn is_of(&mut self, tab_id: u64, tracked: Option<bool>, dir: Option<PathBuf>, cx: &mut Context<Self>) {
        let Some(of) = self.bases.get_mut(&tab_id) else { return };
        of.tracked = tracked;
        if std::mem::replace(&mut of.dir, dir.clone()) != dir {
            self.watch_git(cx);
        }
    }

    /// Hears of every commit, checkout and staging in the checkouts of the files on screen, by whatever program.
    fn watch_git(&mut self, cx: &mut Context<Self>) {
        let dirs: BTreeSet<PathBuf> = self.bases.values().filter_map(|of| of.dir.clone()).collect();
        if self.git_watch.is_none() && !dirs.is_empty() {
            let (tell, heard) = async_channel::unbounded();
            let sink = Box::new(move |seen| {
                if let WindowCommand::FsChanged { paths, .. } = seen {
                    let _ = tell.try_send(paths);
                }
            });
            let Ok(watcher) = FsWatcher::new(GIT_SETTLES, sink).inspect_err(|why| eprintln!("Deckhand: git's folders are not watched: {why}")) else { return };
            let _heard = cx.spawn(async move |this, cx| {
                while let Ok(paths) = heard.recv().await {
                    if this.update(cx, |this, cx| this.git_moved(&paths, cx)).is_err() {
                        return;
                    }
                }
            });
            self.git_watch = Some(GitWatch { watcher, _heard });
        }
        if let Some(watch) = &mut self.git_watch {
            for (dir, why) in watch.watcher.sync(&dirs.into_iter().collect::<Vec<_>>()) {
                eprintln!("Deckhand: {} is not watched: {why}", dir.display());
            }
        }
    }

    /// Something changed in git's folders: what is on screen is read again, the rest once it is.
    fn git_moved(&mut self, paths: &[String], cx: &mut Context<Self>) {
        let moved = |dir: &Path| paths.iter().any(|at| git::moves_head(dir, Path::new(at)));
        let mut now = Vec::new();
        for (tab_id, of) in self.bases.iter_mut().filter(|(_, of)| of.dir.as_deref().is_some_and(moved)) {
            of.stale = true;
            now.extend(self.visible.contains(tab_id).then_some(*tab_id));
        }
        for tab_id in now {
            self.refresh_git(tab_id, cx);
        }
    }

    fn refresh_git(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        if self.heads.contains_key(&tab_id) {
            self.compare(tab_id, cx);
        } else {
            self.read_base(tab_id, cx);
            if let Some(code) = self.files.get(&tab_id).and_then(|m| m.view.code(cx)) {
                code.update(cx, |code, cx| code.blame_moved(cx));
            }
        }
    }

    /// Who wrote the lines of the tab's file, as its text is here.
    fn read_blame(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(Mounted { path, view, .. }) = self.files.get(&tab_id) else { return };
        let Some(code) = view.code(cx) else { return };
        let of = code.read(cx).document().read(cx).sync().text_id();
        let read = blame_of(PathBuf::from(path), &code, cx);
        let code = code.downgrade();
        let reads = cx.spawn(async move |_, cx| {
            let (blame, of) = read.await;
            let _ = code.update(cx, |code, cx| code.set_blame(blame.ok(), of, cx));
        });
        self.blaming.insert(tab_id, (of, reads));
    }

    pub fn blames(&self) -> Blames {
        self.blames
    }

    /// Who wrote the lines shows in every editor, there and nowhere else; asked for again, no more.
    pub fn toggle_blame(&mut self, blames: Blames, cx: &mut Context<Self>) {
        self.blames = if self.blames == blames { Blames::Off } else { blames };
        for code in self.files.values().filter_map(|m| m.view.code(cx)).collect::<Vec<_>>() {
            code.update(cx, |code, cx| code.show_blame(self.blames, cx));
        }
        if self.blames == Blames::Off {
            self.blaming.clear();
        }
    }

    /// Finds the commit that wrote the line the caret is in, whether the editor shows it or not.
    pub fn show_commit(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(Mounted { path, view, .. }) = self.files.get(&tab_id) else { return };
        let Some(code) = view.code(cx) else { return };
        let (path, row) = (PathBuf::from(path), code.read(cx).cursor(cx).0 - 1);
        let read = blame_of(path.clone(), &code, cx);
        let finds = cx.spawn(async move |this, cx| {
            let (blame, _) = read.await;
            let _ = this.update(cx, |_, cx| match blame {
                Ok(blame) => match blame.at(row) {
                    Some(commit) => cx.emit(SurfacesEvent::Commit { path, commit: commit.clone() }),
                    None => cx.emit(SurfacesEvent::Toast("This line is not committed yet".into())),
                },
                Err(why) => cx.emit(SurfacesEvent::Toast(why)),
            });
        });
        self.finding_commit = Some((tab_id, finds));
    }

    /// The history is asked for something else.
    pub fn find_no_commit(&mut self) {
        self.finding_commit = None;
    }

    // ---- a commit's diff ----

    /// What a commit did to a file, for a panel to show in the place of the tabs.
    pub fn mount_commit(&mut self, of: CommitFile, cx: &mut Context<Self>) -> Entity<DiffView> {
        if let Some((_, view, _)) = self.commit.as_ref().filter(|(shown, ..)| *shown == of) {
            return view.clone();
        }
        let view = self.commit.take().map_or_else(|| cx.new(|cx| DiffView::new("", cx)), |(_, view, _)| view);
        view.update(cx, |v, cx| v.set_message(&of.path, "Reading it…", cx));
        let asked = of.clone();
        // (another file, or none: git ends)
        let (held, waits) = async_channel::bounded::<()>(1);
        let read = cx.background_spawn(async move {
            let guard = crate::look::guard();
            git::log::patch(&asked.root, &asked.commit, &asked.path, asked.from.as_deref(), &|path| guard.withholds(path), &|| waits.is_closed())
        });
        let (shows, path) = (view.downgrade(), of.path.clone());
        let reads = cx.spawn(async move |_, cx| {
            let _held = held;
            let read = read.await;
            let _ = shows.update(cx, |v, cx| match read {
                Ok(patch) => v.set_patch(&patch, cx),
                Err(why) => v.set_message(&path, &why, cx),
            });
        });
        self.commit = Some((of, view.clone(), reads));
        view
    }

    /// The panel shows it no more.
    pub fn unmount_commit(&mut self) {
        self.commit = None;
    }

    /// The diff that is on screen: a commit's, over the tabs, or the one in the tab.
    pub fn front_diff(&self, tab_id: u64) -> Option<&Entity<DiffView>> {
        self.commit.as_ref().map(|(_, view, _)| view).or_else(|| self.diff(tab_id))
    }

    pub fn shows_commit(&self) -> bool {
        self.commit.is_some()
    }

    /// The user staged a change in the editor, or took one out: `base` is what they saw it against. One at a
    /// time of a file: the next is of the marks as they are after it.
    fn stage(&mut self, tab_id: u64, base: Arc<GitBase>, text: Rope, mark: GitMark, cx: &mut Context<Self>) {
        let Some(Mounted { path, .. }) = self.files.get(&tab_id) else { return };
        let (path, file) = (path.clone(), PathBuf::from(path));
        if !self.staging.insert(path.clone()) {
            return cx.emit(SurfacesEvent::Toast("Another change of this file is being staged: try again in a moment".into()));
        }
        let done = cx.background_spawn(async move { git::stage(&file, &base.head, |now| git_marks::stage(&base, &text.to_string(), &mark, now).map_err(Into::into)) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                if let Err(why) = done {
                    cx.emit(SurfacesEvent::Toast(why));
                }
                this.staging.remove(&path);
                for tab_id in this.files.iter().filter(|(_, f)| f.path == path).map(|(id, _)| *id).collect::<Vec<_>>() {
                    this.read_base(tab_id, cx);
                }
            });
        })
        .detach();
    }

    /// Shows the file as it is here, saved or not, against its text in HEAD, `after` this long.
    fn compare_with_head(&mut self, tab_id: u64, after: Duration, cx: &mut Context<Self>) {
        let Some(Mounted { path, view: FileView::Compare(view, _), doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        let (view, path, text) = (view.downgrade(), path.clone(), doc.read(cx).sync().text().clone());
        let (of, file) = (doc.read(cx).sync().text_id(), PathBuf::from(&path));
        let wait = cx.background_executor().timer(after);
        let read = cx.background_spawn(async move {
            wait.await;
            let head = git::head(&file);
            let tracked = match &head {
                Head::Text { .. } => Some(true),
                Head::New => Some(false),
                Head::None(_) => None,
            };
            let read = match head {
                Head::Text { text: head, from } => Ok((changes_between(&head, &text.to_string()), from.map(|from| format!("Renamed from {from}")))),
                Head::New => Ok((changes_between("", &text.to_string()), Some("A new file: the last commit does not have it".to_owned()))),
                Head::None(why) => Err(why),
            };
            (read, tracked, git::dir(&file))
        });
        self.bases.entry(tab_id).or_insert_with(|| Base { dir: None, tracked: None, stale: false, _reading: Task::ready(()) }).stale = false;
        let shown = cx.spawn(async move |this, cx| {
            let (read, tracked, dir) = read.await;
            let _ = this.update(cx, |this, cx| {
                this.is_of(tab_id, tracked, dir, cx);
                let (patch, note) = match read {
                    Ok((patch, note)) if !patch.is_empty() => (Ok(patch), note),
                    Ok((_, note)) => (Err("Nothing has changed since the last commit".to_owned()), note),
                    Err(why) => (Err(why), None),
                };
                match note {
                    Some(note) => drop(this.diff_notes.insert(tab_id, note)),
                    None => drop(this.diff_notes.remove(&tab_id)),
                }
                let _ = view.update(cx, |v, cx| match &patch {
                    Ok(patch) => v.set_patch_for_path(&path, patch, cx),
                    Err(why) => v.set_message(&path, why, cx),
                });
                cx.notify();
            });
        });
        self.heads.insert(tab_id, (of, shown));
    }

    fn show_comparison(&mut self, tab_id: u64, base: String, cx: &mut Context<Self>) {
        let Some(Mounted { path, view: FileView::Compare(view, _), doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        // (after this event: the file's other tabs still ask who wanted it)
        let this = cx.weak_entity();
        cx.defer(move |cx| drop(this.update(cx, |this, _| this.comparing.remove(&tab_id))));
        let (view, path, text) = (view.downgrade(), path.clone(), doc.read(cx).sync().text().clone());
        let whole = is_whole(&base);
        let patch = cx.background_spawn(async move {
            let mut text = text.to_string();
            if !whole {
                // (what is behind it here would look new)
                text.truncate(text.floor_char_boundary(base.len()));
            }
            changes_between(&base, &text)
        });
        cx.spawn(async move |_, cx| {
            let patch = patch.await;
            let _ = view.update(cx, |v, cx| match (&*patch, whole) {
                ("", false) => v.set_message(&path, "No difference in the first 4 MB. What comes after them was not compared.", cx),
                (patch, _) => v.set_patch_for_path(&path, patch, cx),
            });
        })
        .detach();
        match whole {
            true => self.diff_notes.remove(&tab_id),
            false => self.diff_notes.insert(tab_id, "Only the first 4 MB are compared: there may be more changes after them".into()),
        };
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
        cx.subscribe(&view, move |this, _, event, cx| match event {
            // the core asks back what it is (markdown_follow)
            MarkdownEvent::LinkClicked(url) => drop(this.open_link(tab_id, url, json!({ "type": "markdown_link", "tab_id": tab_id, "url": url.as_str() }), cx)),
            MarkdownEvent::ModeChanged(mode) => {
                let source = *mode == MarkdownMode::Source;
                if let Some(file) = this.files.get_mut(&tab_id)
                    && std::mem::replace(&mut file.source, source) != source
                {
                    this.command(json!({ "type": "markdown_view", "tab_id": tab_id, "source": source }));
                }
            }
            MarkdownEvent::Edit => drop(this.command(json!({ "type": "markdown_open", "tab": tab_id }))),
            MarkdownEvent::Reveal => {
                if let Some(path) = this.file_path(tab_id).map(str::to_owned) {
                    this.command(json!({ "type": "reveal_in_finder", "path": path }));
                }
            }
        })
        .detach();
        let images = view.read(cx).images().clone();
        cx.observe(&images, |this, _, cx| this.watch_images(cx)).detach();
        self.insert_file(path, tab_id, FileView::Markdown(view.clone()), Some(doc), cx);
        let source = self.state.tab(tab_id).and_then(|t| t.kind().1).is_some_and(|f| f.source);
        self.show_source(tab_id, source, window, cx);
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
        let view = cx.new(|cx| {
            let mut view = DiffView::new("", cx);
            view.set_message(path, COMPARING, cx);
            view.set_opens(true, cx);
            view
        });
        let file = path.to_owned();
        cx.subscribe(&view, move |this, _, OpenFile { line, .. }, _| drop(this.command(json!({ "type": "open_file", "path": file, "line": line })))).detach();
        self.insert_file(path, tab_id, FileView::Compare(view.clone(), against.into()), Some(doc), cx);
        self.compare(tab_id, cx);
        view
    }

    /// `files.changes` of the core's views: the change that is chosen in the Changes tab in front, and its diff.
    pub fn set_changes(&mut self, changes: &Value, cx: &mut Context<Self>) {
        let Some(tab_id) = changes["selected"].as_u64().filter(|id| *id != 0) else { return };
        let shown = match ChangesDiff::read(changes) {
            Ok(shown) => shown,
            // the same one read again: what is seen of it stays until then
            Err(of) if self.changes.get(&tab_id).is_some_and(|c| c.of == of) => return,
            Err(of) => ChangesDiff { of, note: "Reading the changes…".into(), ..Default::default() },
        };
        if self.changes.get(&tab_id) == Some(&shown) {
            return;
        }
        if shown.text.is_empty() || shown.note.is_empty() {
            self.diff_notes.remove(&tab_id);
        } else {
            self.diff_notes.insert(tab_id, shown.note.clone());
        }
        self.changes.insert(tab_id, shown);
        self.hunks.done.retain(|w| w.tab_id != tab_id);
        self.fill_diff(tab_id, cx);
        cx.notify();
    }

    pub fn is_changes(&self, tab_id: u64) -> bool {
        self.state.tab(tab_id).is_some_and(|t| t.kind().0 == "changes_tab")
    }

    /// A Changes tab's diff ([`Self::set_changes`]).
    pub fn mount_diff(&mut self, tab_id: u64, cx: &mut Context<Self>) -> Entity<DiffView> {
        if let Some(view) = self.diffs.get(&tab_id) {
            return view.clone();
        }
        let view = cx.new(|cx| DiffView::new("", cx));
        cx.subscribe(&view, move |this, _, OpenFile { path, line }, _| {
            if let Some(root) = this.changes.get(&tab_id).map(|c| PathBuf::from(&c.root)) {
                this.command(json!({ "type": "open_file", "path": root.join(path), "line": line }));
            }
        })
        .detach();
        self.diffs.insert(tab_id, view.clone());
        self.fill_diff(tab_id, cx);
        view
    }

    /// Why a tab's diff is not all there is, or an older one, to show over it.
    pub fn diff_note(&self, tab_id: u64) -> Option<&str> {
        self.diff_notes.get(&tab_id).map(String::as_str)
    }

    fn fill_diff(&self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(view) = self.diffs.get(&tab_id) else { return };
        let this = cx.weak_entity();
        view.update(cx, |v, cx| match self.changes.get(&tab_id) {
            Some(c) if c.text.is_empty() => v.set_message(&c.of.0, &c.note, cx),
            Some(c) => {
                v.set_patch_for_path(&c.of.0, &c.text, cx);
                v.set_opens(c.of.1 != "D", cx);
                v.set_hunk_actions(c.verbs.iter().map(|verb| hunk_action(&this, tab_id, *verb)).collect(), cx);
            }
            None => v.set_message("", NO_CHANGE_CHOSEN, cx),
        });
        self.mark_hunks(tab_id, cx);
    }

    // ---- hunks of a Changes tab ----

    fn wish(&mut self, tab_id: u64, verb: HunkVerb, hunk: &DiffHunk, cx: &mut Context<Self>) {
        let Some(c) = self.changes.get(&tab_id).filter(|c| c.verbs.contains(&verb) && !c.root.is_empty()) else { return };
        let (path, status, _) = c.of.clone();
        self.hunks.waiting.push_back(HunkWish { tab_id, root: PathBuf::from(&c.root), path, status, verb, hunk: hunk.clone() });
        self.mark_hunks(tab_id, cx);
        self.next_hunk_wish(cx);
    }

    /// The buttons of the hunks something is being done with wait.
    fn mark_hunks(&self, tab_id: u64, cx: &mut App) {
        let Some(view) = self.diffs.get(&tab_id) else { return };
        let of = self.changes.get(&tab_id).map(|c| c.of.0.as_str());
        let working = self.hunks.waiting.iter().chain(&self.hunks.done).filter(|w| w.tab_id == tab_id && of == Some(w.path.as_str())).map(|w| w.hunk.clone()).collect();
        view.update(cx, |v, cx| v.set_working(working, cx));
    }

    /// Looks whether the first hunk that waits is in git as it was shown, and does what was asked with it.
    fn next_hunk_wish(&mut self, cx: &mut Context<Self>) {
        let Some(wish) = self.hunks.waiting.front().filter(|_| !self.hunks.busy).cloned() else { return };
        self.hunks.busy = true;
        let unsaved = self.docs.read(cx).unsaved_anywhere(cx);
        let HunkWish { root, path, verb, hunk, .. } = wish.clone();
        let found = cx.background_spawn(async move {
            if verb == HunkVerb::Discard {
                let file = root.join(&path);
                if unsaved.iter().any(|open| same_file(Path::new(open), &file)) {
                    return Err("This file has unsaved text: save it first".to_owned());
                }
            }
            let (half, start) = if verb == HunkVerb::Unstage { (Half::Staged, hunk.old_start) } else { (Half::Unstaged, hunk.new_start) };
            let header = git::hunk_now(&root, &path, half, start, hunk.body())?;
            if verb == HunkVerb::Discard {
                git::discard(&root, &hunk.patch.replacen(&hunk.header, &header, 1))?;
            }
            Ok(header)
        });
        cx.spawn(async move |this, cx| {
            let found = found.await;
            let _ = this.update(cx, |this, cx| {
                // (the link was lost meanwhile, and what was asked with it)
                if this.hunks.waiting.front() != Some(&wish) {
                    return;
                }
                match found {
                    Ok(_) if wish.verb == HunkVerb::Discard => this.hunk_wish_over(true, cx),
                    Ok(header) => {
                        let HunkWish { tab_id, path, status, verb, .. } = wish;
                        let id = this.command(json!({ "type": "changes_stage_hunk", "tab_id": tab_id, "path": path, "status": status, "hunk": header, "reverse": verb == HunkVerb::Unstage }));
                        this.hunks.command = Some(id);
                    }
                    Err(why) => {
                        cx.emit(SurfacesEvent::Toast(why));
                        this.hunk_wish_over(false, cx);
                    }
                }
            });
        })
        .detach();
    }

    /// The first of them was done, or could not be. What is done waits for the diff without it.
    fn hunk_wish_over(&mut self, done: bool, cx: &mut Context<Self>) {
        (self.hunks.busy, self.hunks.command) = (false, None);
        let Some(wish) = self.hunks.waiting.pop_front() else { return };
        let tab_id = wish.tab_id;
        self.hunks.done.extend(done.then_some(wish));
        self.mark_hunks(tab_id, cx);
        self.next_hunk_wish(cx);
    }

    /// None: the core has no such app tab.
    pub fn mount_app_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) -> Option<Entity<AppTabView>> {
        let view = self.apps.read(cx).view(tab_id)?.clone();
        self.app_events.entry(tab_id).or_insert_with(|| {
            cx.subscribe(&view, move |this, _, event, cx| match event {
                AppTabEvent::OpenLog(path) => {
                    this.command(json!({ "type": "show_file", "path": path, "session": this.state.session_of(tab_id) }));
                }
                AppTabEvent::Failed(why) => cx.emit(SurfacesEvent::Toast(why.clone())),
            })
        });
        Some(view)
    }

    /// None: the core has no such browser tab.
    pub fn mount_browser_tab(&self, tab_id: u64, cx: &App) -> Option<Entity<BrowserView>> {
        self.browsers.read(cx).view(tab_id).cloned()
    }

    #[cfg(all(feature = "test-hooks", unix))]
    pub fn markdown(&self, tab_id: u64) -> Option<&Entity<MarkdownView>> {
        match &self.files.get(&tab_id)?.view {
            FileView::Markdown(view) => Some(view),
            _ => None,
        }
    }

    /// A terminal on screen shows its links while ⌘ is held, also when the keyboard is elsewhere.
    pub fn modifiers_changed(&self, now: Modifiers, cx: &mut Context<Self>) {
        for terminal in self.visible.iter().filter_map(|tab| self.terminals.get(tab)) {
            terminal.update(cx, |t, cx| t.modifiers_changed(now, cx));
        }
    }

    pub fn terminal(&self, tab_id: u64) -> Option<&Entity<TerminalView>> {
        self.terminals.get(&tab_id)
    }

    /// The tabs of open sessions whose terminal the core has.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn terminal_tabs(&self) -> Vec<u64> {
        self.state.all().filter(|(_, t)| t.has_term && t.surface() == SurfaceKind::Terminal).map(|(_, t)| t.id).collect()
    }

    /// The terminal of one of them, for a scene script, and whether it is on screen. Off screen its copy
    /// would soon be frozen ([`TerminalView::set_visible`]): it is attached again for that while.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn watch_terminal(&mut self, tab_id: u64, window: &mut Window, cx: &mut Context<Self>) -> (Entity<TerminalView>, bool) {
        let (terminal, on_screen) = (self.mount_terminal(tab_id, window, cx), self.visible.contains(&tab_id));
        if self.online && !on_screen && terminal.read(cx).state() == StreamState::Detached {
            terminal.update(cx, |t, cx| {
                t.set_visible(true, cx);
                t.set_visible(false, cx);
            });
        }
        (terminal, on_screen)
    }

    /// A scene script's app: the one on screen, else the last one opened.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn script_app(&self, cx: &App) -> Option<Entity<AppTabView>> {
        let apps = self.apps.read(cx);
        let last = || self.state.local().map(|(_, t)| t.id).filter_map(|id| apps.view(id).map(|view| (id, view))).max_by_key(|(id, _)| *id);
        apps.view(self.active_tab()).or_else(|| last().map(|(_, view)| view)).cloned()
    }

    #[cfg(all(feature = "test-hooks", unix))]
    pub fn script_browsers(&self) -> &Entity<BrowserTabs> {
        &self.browsers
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
            if self.bases.get(&tab_id).is_some_and(|of| of.stale) {
                self.refresh_git(tab_id, cx);
            }
            if let Some(doc) = self.files.get(&tab_id).and_then(|file| Some(file.doc.as_ref()?.0.clone())) {
                self.read_rules_of(&doc, tab_id, cx);
            }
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
    pub fn set_covered(&mut self, covered: bool, cx: &mut Context<Self>) {
        self.covered = covered;
        self.browsers.update(cx, |b, cx| b.set_covered(covered, cx));
    }

    pub fn is_covered(&self) -> bool {
        self.covered
    }

    /// The core closed the tab. What was not saved in it goes only if the core knew of it, and so
    /// asked the user; else the core keeps that text, and the user is told.
    pub fn close_tab(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let agreed = self.files.get(&tab_id).is_some_and(|m| m.unsaved == Unsaved::Known);
        self.drop_tab(tab_id, agreed, cx);
    }

    fn drop_tab(&mut self, tab_id: u64, discard: bool, cx: &mut Context<Self>) {
        if !discard
            && let Some(Mounted { path, doc: Some((doc, _)), .. }) = self.files.get(&tab_id)
            && doc.read(cx).sync().dirty()
            && doc.read(cx).sync().tabs().all(|t| t == tab_id)
        {
            cx.emit(SurfacesEvent::Toast(format!("{path} closed with unsaved changes. They are kept: open it again to save or discard them")));
        }
        self.terminals.remove(&tab_id); // (its view detaches as it goes; see on_term)
        self.finds.remove(&tab_id);
        self.unmount_file(tab_id, discard, cx);
        self.diffs.remove(&tab_id);
        self.changes.remove(&tab_id);
        self.app_events.remove(&tab_id);
        self.goto.remove(&tab_id);
        self.symbols_for.retain(|(tab, _)| *tab != tab_id); // (which ends what they wait for)
        self.link_menu.take_if(|(tab, ..)| *tab == tab_id);
        self.visible.remove(&tab_id);
        self.apps.update(cx, |a, cx| a.close(tab_id, cx));
        self.browsers.update(cx, |b, cx| b.close(tab_id, cx));
        cx.notify();
    }

    fn unmount_file(&mut self, tab_id: u64, discard: bool, cx: &mut Context<Self>) {
        self.comparing.remove(&tab_id);
        self.heads.remove(&tab_id);
        self.blaming.remove(&tab_id);
        self.finding_commit.take_if(|(tab, _)| *tab == tab_id);
        if self.bases.remove(&tab_id).is_some_and(|of| of.dir.is_some()) {
            self.watch_git(cx);
        }
        self.diff_notes.remove(&tab_id);
        for call in self.calls.extract_if(.., |c| c.tab_id == tab_id).collect::<Vec<_>>() {
            self.answer(&call.id, &CommandResult::fail("the tab closed"), false);
        }
        let Some(file) = self.files.remove(&tab_id) else { return };
        self.watch_configs(cx);
        self.watch_images(cx);
        if file.told.is_some() {
            self.link.send(&out::tab_facts(tab_id, None));
        }
        if let Some((doc, _)) = file.doc {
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
        self.unmount_file(tab_id, false, cx);
        cx.notify();
    }

    // ---- places in files ----

    fn go_to(&mut self, tab_id: u64, goto: Goto, cx: &mut Context<Self>) {
        if goto.line > 0 || !goto.anchor.is_empty() {
            self.goto.insert(tab_id, goto);
            self.apply_goto(tab_id, cx);
        }
    }

    /// Remembers where the user is, once they are there: a tab comes up before it goes to its line.
    fn note_soon(&mut self, cx: &mut Context<Self>) {
        let wait = cx.background_executor().timer(STAYS);
        self.noting = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let _ = this.update(cx, |this, cx| this.note_spot(cx));
        }));
    }

    fn note_spot(&mut self, cx: &mut Context<Self>) {
        let tab_id = self.active_tab();
        let Some(Mounted { path, view, doc: Some((doc, _)), .. }) = self.files.get(&tab_id).filter(|_| !self.goto.contains_key(&tab_id)) else { return };
        if !doc.read(cx).sync().is_open() {
            return;
        }
        let (markdown, (line, column)) = match view {
            FileView::Editor(view) => (false, view.read(cx).cursor(cx)),
            FileView::Markdown(view) if view.read(cx).mode() == MarkdownMode::Source => (true, view.read(cx).source().read(cx).cursor(cx)),
            FileView::Markdown(_) => (true, (0, 1)),
            _ => return,
        };
        let spot = Spot { tab_id, session: self.state.session_of(tab_id), path: path.clone(), markdown, line, column };
        self.travel.note(spot, Instant::now());
        self.show_travels(cx);
    }

    fn show_travels(&mut self, cx: &mut Context<Self>) {
        let (back, forward) = (self.travel.can_go(true), self.travel.can_go(false));
        for code in self.files.values().filter_map(|m| m.view.code(cx)).collect::<Vec<_>>() {
            code.update(cx, |e, cx| e.set_travels(back, forward, cx));
        }
        cx.notify();
    }

    pub fn can_go(&self, back: bool) -> bool {
        self.travel.can_go(back)
    }

    /// Goes to where the user was before, or after; the command that brings that tab up, when it is another.
    pub fn go(&mut self, back: bool, cx: &mut Context<Self>) -> Option<Value> {
        let Spot { tab_id, session, path, markdown, line, column } = self.travel.go(back, Instant::now())?;
        self.show_travels(cx);
        if self.state.tab(tab_id).is_some() {
            self.go_to(tab_id, Goto { line, column, anchor: String::new() }, cx);
            return (tab_id != self.active_tab()).then(|| json!({ "type": "focus_tab", "tab_id": tab_id }));
        }
        // its tab closed, and maybe its session
        let session = if self.state.sessions.iter().any(|s| s.id == session) { session } else { 0 };
        Some(if markdown {
            json!({ "type": "markdown_open", "path": path, "session": session })
        } else {
            json!({ "type": "open_file", "path": path, "line": line, "col": column, "session": session })
        })
    }

    /// The files the user was in, the last first; the one on screen, which is where they are, at the end.
    pub fn recent_files(&self) -> Vec<String> {
        let mut recent = self.travel.recent().to_vec();
        if self.files.get(&self.active_tab()).is_some_and(|f| recent.first() == Some(&f.path)) {
            recent.rotate_left(1);
        }
        recent
    }

    // ---- symbols ----

    /// Reads the file's symbols again when its text is another: off the window's thread, and once the
    /// user stops for a moment.
    fn read_symbols(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(&tab_id).filter(|f| f.reading.is_none() && matches!(f.view, FileView::Editor(_) | FileView::Markdown(_))) else { return };
        let Some((doc, _)) = &file.doc else { return };
        let (doc, path) = (doc.clone(), file.path.clone());
        let sync = doc.read(cx).sync();
        if sync.refused().is_some() && file.symbols_of.is_none() {
            file.symbols_of = Some(sync.text_id()); // it has none to show
            return self.tell_symbols(tab_id, cx);
        }
        if !sync.is_open() || file.symbols_of == Some(sync.text_id()) {
            return;
        }
        // (the first at once: the user may be looking for one)
        let wait = cx.background_executor().timer(if file.symbols_of.is_none() { Duration::ZERO } else { READS });
        file.reading = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let (text, of) = doc.read_with(cx, |doc, _| (doc.sync().text().clone(), doc.sync().text_id()));
            let (of, read) = (Some(of), cx.background_spawn(async move { symbols(&path, &text.to_string()) }));
            let found: Rc<[Symbol]> = read.await.into();
            let _ = this.update(cx, |this, cx| {
                let Some(file) = this.files.get_mut(&tab_id) else { return };
                (file.symbols, file.symbols_of, file.reading) = (found.clone(), of, None);
                if let Some(code) = file.view.code(cx) {
                    code.update(cx, |e, cx| e.set_symbols(found, cx));
                }
                this.tell_symbols(tab_id, cx);
                this.read_symbols(tab_id, cx); // what was typed meanwhile
            });
        }));
    }

    /// The place in its symbols of the one the caret is in; none in a page that is only read.
    fn symbol_at(&self, tab_id: u64, cx: &App) -> Option<usize> {
        match &self.files.get(&tab_id)?.view {
            FileView::Editor(view) => view.read(cx).symbol_here(),
            FileView::Markdown(view) if view.read(cx).mode() == MarkdownMode::Source => view.read(cx).source().read(cx).symbol_here(),
            _ => None,
        }
    }

    fn tell_symbols(&mut self, tab_id: u64, cx: &App) {
        let at = self.symbol_at(tab_id, cx);
        let Some(file) = self.files.get_mut(&tab_id) else { return };
        file.symbol_at = at;
        let symbols = file.symbols.clone();
        self.say_symbols(tab_id, || json!({ "symbols": &symbols[..], "at": at }));
    }

    /// The caret moved: only which symbol it is in is told, and only when that is another.
    fn tell_place(&mut self, tab_id: u64, cx: &App) {
        if self.symbols_for.is_empty() {
            return;
        }
        let at = self.symbol_at(tab_id, cx);
        // (while they are read again it waits, and goes with them: whoever asked since knows of none yet)
        let Some(file) = self.files.get_mut(&tab_id).filter(|f| f.reading.is_none()) else { return };
        if std::mem::replace(&mut file.symbol_at, at) != at {
            self.say_symbols(tab_id, || json!({ "at": at }));
        }
    }

    fn say_symbols(&mut self, tab_id: u64, said: impl FnOnce() -> Value) {
        self.symbols_for.retain(|(_, to)| !to.is_closed());
        let mut to = self.symbols_for.iter().filter(|(tab, _)| *tab == tab_id).peekable();
        if to.peek().is_some() {
            let said = said().to_string();
            to.for_each(|(_, to)| drop(to.try_send(said.clone())));
        }
    }

    /// Tells `to` what the tab's file has in it, now if that is known and whenever it changes, and which of
    /// them the caret is in. 0: the tab on screen.
    pub fn follow_symbols(&mut self, tab_id: u64, to: Finds, cx: &App) {
        let tab_id = if tab_id == 0 { self.active_tab() } else { tab_id };
        let has_text = match self.files.get(&tab_id) {
            Some(file) => matches!(file.view, FileView::Editor(_) | FileView::Markdown(_)),
            // (it is not on screen yet)
            None => self.state.local().any(|(_, t)| t.id == tab_id && matches!(t.surface(), SurfaceKind::Editor | SurfaceKind::Markdown)),
        };
        if !has_text {
            to.try_send(json!({ "symbols": [], "at": null }).to_string()).ok();
            return; // and nothing more comes
        }
        self.symbols_for.push((tab_id, to));
        // (while a file opens, or is read again, what is known is not of the text there is)
        if self.files.get(&tab_id).is_some_and(|f| f.reading.is_none() && f.symbols_of.is_some()) {
            self.tell_symbols(tab_id, cx);
        }
    }

    /// Goes where the tab was asked to, once its text is there.
    fn apply_goto(&mut self, tab_id: u64, cx: &mut Context<Self>) {
        let Some(Mounted { view, doc: Some((doc, _)), .. }) = self.files.get(&tab_id) else { return };
        if !doc.read(cx).sync().is_open() {
            return;
        }
        let Some(goto) = self.goto.remove(&tab_id) else { return };
        if let FileView::Markdown(view) = view
            && !preview_current(view.read(cx), doc.read(cx), cx)
        {
            self.goto.insert(tab_id, goto); // (preview_changed)
            return;
        }
        match view {
            FileView::Editor(view) => view.update(cx, |v, cx| v.go_to(goto.line, goto.column, cx)),
            FileView::Markdown(view) if !goto.anchor.is_empty() => {
                view.update(cx, |v, cx| v.scroll_to_heading(&goto.anchor, cx));
            }
            FileView::Markdown(view) => view.update(cx, |v, cx| go_to_line(v, goto.line, goto.column, cx)),
            FileView::Image(_) | FileView::Compare(..) => {}
        }
    }
}

/// What a link of the document is, for the core to open; a `#section` is gone to here (md_follow).
fn follow(view: &Entity<MarkdownView>, document: &str, text: Rope, url: &str, cx: &mut App) -> CommandResult {
    let known = Outline::of(text).links.iter().any(|l| l == url);
    if let Some(anchor) = url.strip_prefix('#') {
        return match view.update(cx, |v, cx| v.scroll_to_heading(&percent_decode(anchor), cx)) {
            true => CommandResult::ok(),
            false => CommandResult::fail(if known { "no such heading" } else { "not a link of this document" }),
        };
    }
    if !known {
        return CommandResult::fail("not a link of this document");
    }
    match scheme(url).as_deref() {
        Some("http" | "https" | "mailto") => return ok_with(json!({ "follow": "external" })),
        Some(_) => return CommandResult::fail("only http, https and mailto links open"),
        None => {}
    }
    let (file, anchor) = linked_file(document, url);
    match std::fs::metadata(&file) {
        Err(_) => CommandResult::fail("no such file"),
        Ok(m) if m.is_dir() => {
            cx.reveal_path(&file);
            CommandResult::ok()
        }
        Ok(_) => ok_with(json!({ "follow": "open", "path": file, "anchor": anchor })),
    }
}

#[cfg(all(test, unix))]
pub mod tests {
    use std::cell::Cell;
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    use deckhand_editor::doc_store::COMPARE_MAX;
    use deckhand_editor::ops::Op;
    use deckhand_wire::Kind;
    use deckhand_wire::doc::DocOp;
    use deckhand_wire::transport::Options;
    use gpui_kit::{AnyWindowHandle, HeadlessAppContext, NoopTextSystem, Render, WindowBounds, WindowOptions, div, size};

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

    /// A window, with a tab's view all over it or none.
    struct Bare(Option<AnyView>);

    impl Render for Bare {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().children(self.0.clone())
        }
    }

    pub struct Desk {
        pub cx: HeadlessAppContext,
        window: AnyWindowHandle,
        root: Entity<Bare>,
        pub surfaces: Entity<Surfaces>,
        link: Rc<CoreLink>,
        ends: (Arc<Transport>, Transport),
        toasts: Rc<RefCell<Vec<String>>>,
        dir: tempfile::TempDir,
        /// [`Desk::serve`]'s documents, by id
        pub texts: BTreeMap<u64, Text>,
        /// the rows of them it told last
        told: Vec<Value>,
    }

    /// A document as the core has it.
    pub struct Text {
        path: String,
        pub rev: u64,
        pub saved: u64,
        pub text: Rope,
        disk: Rope,
        pub readonly: bool,
        conflict: bool,
        /// this window's tabs that show it (0: it is open here for no tab), and another's
        tabs: Vec<u64>,
        pub elsewhere: Vec<u64>,
        /// what another writes at its end when a save is refused, once, and whether this window hears of that
        pub typed_when_refused: Option<(&'static str, bool)>,
    }

    impl Text {
        /// One nobody shows. `text`: what is unsaved in it, if anything is.
        pub fn new(path: &str, disk: &str, text: Option<&str>) -> Self {
            Self {
                path: path.into(),
                rev: if text.is_some() { 2 } else { 1 },
                saved: 1,
                text: text.unwrap_or(disk).into(),
                disk: disk.into(),
                readonly: false,
                conflict: false,
                tabs: Vec::new(),
                elsewhere: Vec::new(),
                typed_when_refused: None,
            }
        }
    }

    impl Desk {
        /// With a core, whose State has been asked for.
        pub fn new() -> Self {
            let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
            let dir = tempfile::tempdir().unwrap();
            let link = Rc::new(CoreLink::default());
            let (surfaces, opening) = cx.update(|cx| {
                gpui_kit::init(cx);
                deckhand_kit::init(cx);
                init(cx);
                let bounds = Bounds { origin: Default::default(), size: size(px(400.0), px(300.0)) };
                let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
                (cx.new(|cx| Surfaces::new(link.clone(), options(dir.path()), cx)), gpui_kit::open_window(opts, cx, |_, cx| cx.new(|_| Bare(None))))
            });
            cx.run_until_parked();
            let (window, root) = crate::app::ready(opening).unwrap();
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
            let mut desk = Self { cx, window, root, surfaces, link, ends: link_pair(), toasts, dir, texts: BTreeMap::new(), told: Vec::new() };
            desk.connect(false);
            assert_eq!(types(&desk.sent()), ["state.subscribe"]);
            desk
        }

        /// On another link.
        fn up(&mut self, same_core: bool) {
            self.end();
            self.ends = link_pair();
            self.connect(same_core);
        }

        /// Both ends: a transport's drop waits for its reader, which may hear only of the other's end.
        fn end(&self) {
            self.ends.0.close();
            self.ends.1.close();
        }

        fn connect(&mut self, same_core: bool) {
            self.link.connect(Some(self.ends.0.clone()));
            self.with(|s, _, cx| s.on_link_up(same_core, cx));
        }

        fn lost(&mut self) {
            self.link.connect(None);
            self.with(|s, _, cx| s.on_link_lost(cx));
        }

        pub fn with<R>(&mut self, act: impl FnOnce(&mut Surfaces, &mut Window, &mut Context<Surfaces>) -> R) -> R {
            let surfaces = self.surfaces.clone();
            let done = self.cx.update_window(self.window, |_, window, cx| surfaces.update(cx, |s, cx| act(s, window, cx))).unwrap();
            self.cx.run_until_parked();
            done
        }

        pub fn hear(&mut self, message: Value) -> bool {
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
        pub fn state(&mut self, tabs: Value) {
            let active = tabs[0]["id"].clone();
            let sessions = json!({"open_sessions": [{"id": 10, "machine": 0, "title": "s", "active_tab": active, "comments": []}], "current_session": 10, "home": 0});
            self.hear(json!({"type": "state.full", "version": 1, "state": {"sessions": sessions, "view": {"home_open": false}, "tabs:10": tabs}}));
        }

        /// The messages of channel 0 sent since the last call.
        pub fn sent(&mut self) -> Vec<Value> {
            self.cx.run_until_parked();
            self.link.send(r#"{"type":"barrier"}"#);
            let mut sent = Vec::new();
            loop {
                let frame = self.ends.1.recv_timeout(Duration::from_secs(60)).unwrap().expect("the barrier");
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

        /// Does the document commands as the core would, until there are no more. All that was sent.
        pub fn serve(&mut self) -> Vec<Value> {
            let mut all = Vec::new();
            loop {
                let sent = self.sent();
                if sent.is_empty() {
                    return all;
                }
                for m in sent.iter().filter(|m| m["type"] == "command" || m["type"] == "window.command" && m["command"]["doc_reload"].is_object()) {
                    let mut c = m["command"].clone();
                    if m["type"] == "window.command" {
                        c = json!({"type": "doc_reload", "doc_id": c["doc_reload"]["doc_id"]});
                    }
                    let result = self.does(&c);
                    self.tell_docs(); // (before its answer, as the core does)
                    self.answer(m, result);
                }
                all.extend(sent);
            }
        }

        /// State's rows of the documents, when they changed.
        pub fn tell_docs(&mut self) {
            let tabs = |d: &Text| d.tabs.iter().chain(&d.elsewhere).copied().filter(|tab| *tab != 0).collect::<Vec<_>>();
            let row = |(id, d): (&u64, &Text)| json!({"id": id, "path": d.path, "rev": d.rev, "saved_rev": d.saved, "dirty": d.rev != d.saved, "conflict": d.conflict, "recovery": "eligible", "tabs": tabs(d)});
            let rows: Vec<Value> = self.texts.iter().map(row).collect();
            if rows != self.told {
                self.told = rows.clone();
                self.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": rows}}}));
            }
        }

        fn does(&mut self, c: &Value) -> Value {
            // (a link to a file is that file)
            let real = c["path"].as_str().map(|path| std::fs::canonicalize(path).map_or(path.to_owned(), |real| real.to_str().unwrap().into()));
            let id = real.as_deref().map_or(c["doc_id"].as_u64(), |path| {
                let known = self.texts.iter().find(|(_, d)| d.path == path).map(|(id, _)| *id);
                Some(known.unwrap_or_else(|| {
                    let made = || if path.ends_with(".md") { NOTES } else { "one\ntwo\n" }.to_owned();
                    let id = self.texts.keys().last().map_or(3, |last| last + 1);
                    self.texts.insert(id, Text::new(path, &std::fs::read_to_string(path).unwrap_or_else(|_| made()), None));
                    id
                }))
            });
            let Some((id, d)) = id.and_then(|id| Some((id, self.texts.get_mut(&id)?))) else { return json!({"ok": true}) };
            let data = match c["type"].as_str().unwrap() {
                "doc_open" => {
                    let tab = c["tab_id"].as_u64().unwrap_or(0);
                    d.tabs.retain(|one| *one != tab);
                    d.tabs.push(tab);
                    let mut snapshot = opened(id, &d.text.to_string());
                    let data = &mut snapshot["data"];
                    (data["rev"], data["saved_rev"], data["dirty"], data["mine_rev"]) = (json!(d.rev), json!(d.saved), json!(d.rev != d.saved), json!(d.rev));
                    data["readonly"] = json!(d.readonly);
                    return snapshot;
                }
                "doc_edit" => {
                    let wire: Vec<DocOp> = serde_json::from_value(c["ops"].clone()).unwrap();
                    let ops: Vec<Op> = wire.into_iter().map(|o| Op { at: o.at as usize, del: o.del as usize, ins: o.ins }).collect();
                    deckhand_editor::ops::apply(&mut d.text, &ops);
                    d.rev += 1;
                    json!({"rev": d.rev})
                }
                "doc_save" => {
                    if d.path.ends_with("settings.json") && serde_json::from_str::<Value>(&d.text.to_string()).is_err() {
                        if let Some((ins, heard)) = d.typed_when_refused.take() {
                            let at = d.text.len();
                            deckhand_editor::ops::apply(&mut d.text, &[Op::new(at, 0, ins)]);
                            d.rev += 1;
                            let patch =
                                json!({"v": 1, "type": "doc.patch", "doc_id": id, "rev": d.rev, "saved_rev": d.saved, "dirty": true, "origin_serial": "9", "ops": [{"at": at, "del": 0, "ins": ins}]});
                            assert!(!heard || self.hear(patch));
                        }
                        return json!({"ok": false, "error": "not saved: invalid JSON"});
                    }
                    // (a file that is there is written, as the core does it)
                    if let Ok(there) = std::fs::read_to_string(&d.path) {
                        if d.disk != there {
                            d.conflict = true;
                            return json!({"ok": false, "error": "conflict: the file changed on disk"});
                        }
                        std::fs::write(&d.path, d.text.to_string()).unwrap();
                    }
                    (d.saved, d.disk, d.conflict) = (d.rev, d.text.clone(), false);
                    json!({"saved_rev": d.saved})
                }
                "doc_reload" => {
                    d.rev += u64::from(d.text != d.disk);
                    (d.saved, d.text) = (d.rev, d.disk.clone());
                    json!({"rev": d.rev})
                }
                "doc_close" => {
                    let tab = c["tab_id"].as_u64().unwrap_or(0);
                    d.tabs.retain(|one| tab != 0 && *one != tab && *one != 0);
                    if d.tabs.is_empty() && d.elsewhere.is_empty() && (c["discard"] == true || d.rev == d.saved) {
                        self.texts.remove(&id);
                    }
                    json!({})
                }
                _ => json!({}),
            };
            json!({"ok": true, "data": data})
        }

        fn doc(&mut self, path: &str) -> Entity<Document> {
            self.with(|s, _, cx| s.docs.read(cx).get(path, cx).unwrap())
        }

        pub fn text(&mut self, path: &str) -> String {
            let doc = self.doc(path);
            self.cx.read_entity(&doc, |d, _| d.sync().text().to_string())
        }

        /// Until the window's own thread for it has heard of what is written.
        fn until(&mut self, what: &str, ready: impl Fn(&mut Self) -> bool) {
            let late = Instant::now() + Duration::from_secs(20);
            while !ready(self) {
                assert!(Instant::now() < late, "{what}");
                std::thread::sleep(Duration::from_millis(20));
                self.cx.run_until_parked();
            }
        }

        pub fn dirty(&mut self, path: &str) -> bool {
            let doc = self.doc(path);
            self.cx.read_entity(&doc, |d, _| d.sync().dirty())
        }

        /// The user types at the top of the file.
        pub fn types_in(&mut self, path: &str) {
            let doc = self.doc(path);
            self.cx.update(|cx| {
                doc.update(cx, |d, cx| {
                    d.act(cx, |s| {
                        let view = s.add_view();
                        assert!(s.local_edit(view, vec![Op { at: 0, del: 0, ins: "zero ".into() }], Instant::now()));
                    })
                })
            });
            self.cx.run_until_parked();
        }

        /// The window's answer to a call of the core's, which does what it sends meanwhile.
        fn call(&mut self, command: Value) -> Value {
            self.call_by("ui", command)
        }

        fn call_by(&mut self, caller: &str, command: Value) -> Value {
            self.hear(json!({"type": "tab_host.call", "id": "h", "request_id": 4, "tab_id": 0, "caller": {"kind": caller}, "command": command}));
            let mut answers: Vec<Value> = self.serve().into_iter().filter(|m| m["type"] == "finished" && m["id"] == "h").collect();
            assert_eq!(answers.len(), 1, "one answer to {command}");
            answers.remove(0)
        }

        /// Puts the tab's view on screen, for as many frames as it needs to come to rest.
        fn show(&mut self, tab_id: u64) {
            let root = self.root.clone();
            self.with(|s, window, cx| {
                let view = s.mount(tab_id, window, cx);
                root.update(cx, |r, _| r.0 = view);
            });
            for _ in 0..4 {
                self.cx
                    .update_window(self.window, |_, window, cx| {
                        window.refresh();
                        window.draw(cx).clear(cx);
                    })
                    .unwrap();
                self.cx.run_until_parked();
            }
        }

        /// The core's answer to a command it was sent.
        fn answer(&mut self, to: &Value, result: Value) {
            assert!(self.hear(json!({"type": "result", "id": to["id"], "result": result})));
        }
    }

    impl Drop for Desk {
        fn drop(&mut self) {
            self.end();
        }
    }

    /// A Markdown file for [`Desk::serve`].
    const NOTES: &str = "# Notes\n\nSee [the site](https://a.test/x), [**more** here](b.md#sub%20part) and [ref].\n\n## Later\n\n[top](#notes) [gone](#nowhere) [app](foo:bar) [no](missing.md)\n\n[ref]: mailto:me@a.test\n";

    fn markdown(id: u64, path: &str) -> Value {
        json!({"id": id, "machine": 0, "kind": {"markdown_tab": {"path": path}}, "title": "m", "pane": 1})
    }

    /// The window.tab_facts of a tab among the messages.
    fn tab_facts(sent: &[Value], tab_id: u64) -> Vec<Value> {
        sent.iter().filter(|m| m["type"] == "window.tab_facts" && m["tab_id"] == tab_id).map(|m| m["facts"].clone()).collect()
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

    pub fn file(id: u64, path: &str, view: &str) -> Value {
        json!({"id": id, "machine": 0, "kind": {"editor_tab": {"path": path, "view": view, "preview": false}}, "title": "f", "pane": 1})
    }

    fn opened(doc: u64, text: &str) -> Value {
        json!({"ok": true, "data": {"doc_id": doc, "rev": 1, "saved_rev": 1, "eol": "\n", "readonly": false, "dirty": false, "link_serial": "1", "mine_rev": 0, "history_rev": 0, "text": text}})
    }

    /// Written by another program, and for a file that no pane shows too: Save all saves it.
    #[test]
    fn what_a_project_says_of_a_file_counts_as_soon_as_it_is_written() {
        let mut desk = Desk::new();
        let project = tempfile::tempdir().unwrap();
        std::fs::create_dir(project.path().join("src")).unwrap();
        let path = project.path().join("src/a.rs").to_str().unwrap().to_owned();
        std::fs::write(&path, "one\n").unwrap();
        desk.state(json!([file(7, &path, "file"), shell(8)]));
        desk.show(7);
        desk.serve();
        desk.with(|s, _, cx| s.set_visible(7, false, cx));
        let width = |desk: &mut Desk| {
            let doc = desk.doc(&path);
            desk.cx.read_entity(&doc, |d, _| d.rules().and_then(|rules| rules.tab_size))
        };
        let config = project.path().join(CONFIG);
        for size in [3, 5] {
            std::fs::write(&config, format!("root = true\n[*]\nindent_size = {size}\n")).unwrap();
            desk.until("the config is read", |desk| width(desk) == Some(size));
        }
        std::fs::remove_file(&config).unwrap();
        desk.until("it is gone", |desk| width(desk).is_none());
        // with no file there is nothing to hear of
        desk.state(json!([shell(8)]));
        desk.with(|s, _, _| assert_eq!(s.config_watch.as_ref().map(|watch| watch.paths().len()), Some(0)));
    }

    // A view that goes while its attach is unanswered can't detach a channel it never heard of.
    // Everything the core keeps from being read (`credential_snapshot`, src/core/settings_files.odin), told as
    // the window is told of it: by the environment, by State and by the accounts' file.
    #[test]
    fn the_sign_ins_the_core_guards_are_never_shown() {
        use deckhand_core_client::env::Env;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        // (never `paths::data_dir`: that is this user's own, whatever HOME says)
        let (home, away, data) = (root.join("me"), root.join("away"), root.join("data"));
        let env = Env::fixed(false, &[("HOME", home.to_str().unwrap()), ("PI_CODING_AGENT_DIR", "~"), ("COPILOT_HOME", home.to_str().unwrap())]);
        // (under a name that says nothing, a sign-in is known by the file it is)
        let sign_ins = [
            home.join("oauth.json"),
            home.join("mcp-auth.json"),
            home.join("cursor-sdk-1.json"),
            home.join("intercom/anything"),
            home.join("config.json"),
            home.join("providers.json"),
            data.join("web_push_vapid.json"),
            away.join("agy/antigravity-acp/acp_token.json"),
            away.join("agy-was/antigravity-acp/acp_token.json"),
            away.join("claude-was/.credentials.json"),
            away.join("codex-was/auth.json"),
        ];
        let hidden = [home.join("mcp-secrets/a"), data.join("antigravity/profiles/new/GEMINI.md"), away.join("codex-had/sessions/a.jsonl"), away.join("agy-had/brain/a.md")];
        // (a folder that is no account any more and has nothing of one is the user's again)
        let shown = [home.join("code/config.json"), away.join("agy-back/a.md"), away.join("claude-back/a.md"), away.join("codex-back/a.md")];
        for (n, file) in sign_ins.iter().chain(&hidden).chain(&shown).chain([&away.join("agy-had/antigravity/installation_id")]).enumerate() {
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "made up").unwrap();
            std::fs::hard_link(file, root.join(format!("{n}.txt"))).unwrap();
        }
        let removed = |names: &[&str]| names.iter().map(|name| away.join(name)).collect::<Vec<_>>();
        let list = json!({"accounts": [{"name": "work", "dir": away.join("agy"), "method": "oauth-personal"}], "removedDirs": removed(&["agy-was", "agy-had", "agy-back"])});
        std::fs::write(data.join("antigravity/accounts.json"), list.to_string()).unwrap();
        let rows = |names: &[&str]| removed(names).iter().map(|dir| json!({"dir": dir, "removed": true})).collect::<Vec<_>>();
        let said = json!({"settings": {"claude_accounts": rows(&["claude-was", "claude-back"]), "codex_accounts": rows(&["codex-was", "codex-had", "codex-back"])}});
        let SettingsSection { mut settings } = serde_json::from_value(said).unwrap();
        let guard = look::guard_of(&env, data, settings.accounts());
        let known = |n: usize| guard.withholds(&root.join(format!("{n}.txt")));
        for (n, file) in sign_ins.iter().enumerate() {
            assert!(known(n) && guard.hides(file), "{}", file.display());
        }
        assert!(sign_ins.iter().all(|file| guard.withholds(file)) && (sign_ins.len()..sign_ins.len() + hidden.len()).all(|n| !known(n)));
        for (file, hides) in hidden.iter().map(|file| (file, true)).chain(shown.iter().map(|file| (file, false))) {
            assert_eq!(guard.withholds(file), hides, "{}", file.display());
        }
    }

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
    fn the_install_that_setup_shows_has_a_terminal_until_it_is_closed() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7)]));
        let told = Rc::new(RefCell::new(Vec::new()));
        let log = told.clone();
        let surfaces = desk.surfaces.clone();
        desk.cx.update(|cx| {
            cx.subscribe(&surfaces, move |_, event, _| {
                if let SurfacesEvent::Install(run) = event {
                    log.borrow_mut().push(run.as_ui());
                }
            })
            .detach()
        });
        let hear = |desk: &mut Desk, version: u64, harness: Value| {
            desk.hear(json!({"type": "state.delta", "version": version, "sections": {"live": {"live": {"harness": harness, "machine": "here"}}}}));
            told.take()
        };
        let run = |status: &str, code: i64| json!({"term_id": 88, "item": "claude", "action": "update", "command": "claude update", "status": status, "exit": {"known": code != 0, "code": code, "signal": 0}});
        let none = json!({"term_id": 0, "item": "", "action": "none", "command": "", "status": "none", "exit": {"known": false, "code": 0, "signal": 0}});
        let mounts = |desk: &mut Desk| desk.with(|s, window, cx| s.mount(88, window, cx).is_some());
        assert!(hear(&mut desk, 2, none.clone()).is_empty() && !mounts(&mut desk));
        assert_eq!(hear(&mut desk, 3, run("running", 0)), [json!({"term_id": 88, "item": "claude", "status": "running", "code": 0})]);
        assert!(mounts(&mut desk));
        desk.sent();
        desk.with(|s, _, cx| s.set_visible(88, true, cx));
        let sent = desk.sent();
        assert_eq!((types(&sent), &sent[0]["tab_id"]), (vec!["term.attach"], &json!(88)));
        assert!(hear(&mut desk, 4, run("running", 0)).is_empty(), "nothing else");
        assert_eq!(hear(&mut desk, 5, run("failed", 3))[0]["code"], 3);
        assert!(mounts(&mut desk), "its output stays");
        assert_eq!(hear(&mut desk, 6, none), [Value::Null]);
        assert!(!mounts(&mut desk) && desk.with(|s, _, _| s.terminal(88).is_none()));
        // without a core nobody waits for one, and the next says whether it still runs
        assert_eq!(hear(&mut desk, 7, run("running", 0)).len(), 1);
        desk.lost();
        assert_eq!(told.take(), [Value::Null]);
        assert!(!mounts(&mut desk));
        desk.up(true);
        assert_eq!(hear(&mut desk, 8, run("running", 0))[0]["status"], "running");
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

    #[test]
    fn save_all_saves_what_is_unsaved_anywhere_but_not_over_another_text() {
        let mut desk = Desk::new();
        desk.state(json!([file(6, "/p/a.rs", "file"), file(7, "/p/b.rs", "file"), file(8, "/p/c.rs", "file"), file(9, "/p/d.rs", "file")]));
        for tab_id in [6, 7, 8] {
            desk.with(|s, window, cx| s.mount(tab_id, window, cx));
        }
        desk.serve();
        assert!(!desk.with(|s, _, cx| s.unsaved(cx)));
        for path in ["/p/a.rs", "/p/b.rs"] {
            desk.types_in(path);
        }
        desk.serve();
        // b is another on disk; the core has text of d that no view here has seen, and of e, whose tab is closed
        let row = |id: u64, path: &str, dirty: bool, conflict: bool, tabs: Value| json!({"id": id, "path": path, "rev": if dirty { 2 } else { 1 }, "saved_rev": 1, "dirty": dirty, "conflict": conflict, "tabs": tabs});
        let docs = json!([
            row(3, "/p/a.rs", true, false, json!([6])),
            row(4, "/p/b.rs", true, true, json!([7])),
            row(5, "/p/c.rs", false, false, json!([8])),
            row(20, "/p/d.rs", true, false, json!([9])),
            row(21, "/p/e.rs", true, false, json!([]))
        ]);
        desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": docs}}}));
        assert!(desk.with(|s, _, cx| s.unsaved(cx)));
        desk.with(|s, window, cx| s.save_all(window, cx));
        let saved: Vec<Value> = desk.serve().into_iter().filter(|m| m["command"]["type"] == "doc_save").map(|m| m["command"]["doc_id"].clone()).collect();
        assert_eq!(saved, [json!(3), json!(20)]);
        assert!(!desk.dirty("/p/a.rs") && desk.dirty("/p/b.rs"));
        assert!(desk.toasts.borrow().iter().any(|t| t.contains("/p/b.rs")), "{:?}", desk.toasts.borrow());
    }

    #[test]
    fn text_the_core_kept_is_asked_for_by_its_own_name() {
        let mut desk = Desk::new();
        desk.state(json!([file(6, "/p/a.rs", "file")]));
        desk.with(|s, window, cx| s.mount(6, window, cx));
        desk.serve();
        let kept = json!([{"journal_id": "j1", "path": "/p/a.rs", "created": 5}, {"journal_id": "j2", "path": "/p/gone.rs", "missing": true}]);
        desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [], "docs_recoverable": kept}}}));
        assert_eq!(desk.with(|s, _, cx| s.recoverable(cx)), [("/p/a.rs".to_string(), false), ("/p/gone.rs".to_string(), true)]);
        let doc = desk.doc("/p/a.rs");
        let shown = |desk: &mut Desk| desk.cx.read_entity(&doc, |d, _| d.comparison().map(|c| c.patch.to_string()));
        let ask = |desk: &mut Desk, what: Recover, action: &str, answer: Value| {
            desk.cx.update(|cx| doc.update(cx, |_, cx| cx.emit(what)));
            desk.cx.run_until_parked();
            let sent = desk.commands();
            assert_eq!(sent[0]["command"], json!({"type": "doc_recover", "journal_id": "j1", "action": action}));
            desk.answer(&sent[0], answer);
            desk.cx.run_until_parked();
        };
        ask(&mut desk, Recover::Compare, "compare", json!({"ok": false, "error": "it cannot be read"}));
        assert_eq!((shown(&mut desk), desk.toasts.borrow().len()), (None, 1));
        ask(&mut desk, Recover::Compare, "compare", json!({"ok": true, "data": {"text": "one\nnew\n", "disk": "one\n", "diverged": false, "missing": false}}));
        assert!(shown(&mut desk).unwrap().contains("\n+new"), "what the kept text adds to the file");
        // the core gives the start of a long text: that is not said to be all of it
        let whole = |desk: &mut Desk| desk.cx.read_entity(&doc, |d, _| d.comparison().unwrap().whole);
        assert!(whole(&mut desk));
        for cut in ["a".repeat(COMPARE_MAX), format!("{}\u{fffd}", "a".repeat(COMPARE_MAX - 5))] {
            ask(&mut desk, Recover::Compare, "compare", json!({"ok": true, "data": {"text": cut, "disk": cut}}));
            assert_eq!((shown(&mut desk).as_deref(), whole(&mut desk)), (Some(""), false));
        }
        ask(&mut desk, Recover::Restore, "restore", json!({"ok": true}));
        desk.hear(json!({"type": "state.delta", "version": 3, "sections": {"docs": {"docs": [], "docs_recoverable": []}}}));
        assert_eq!(shown(&mut desk), None);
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
        // a file's commands, on tabs nobody has looked at; they wait for the text, then do it
        desk.state(json!([shell(1), file(6, "/p/a.rs", "file"), markdown(11, "/p/a.md")]));
        desk.with(|s, window, cx| drop(s.mount(1, window, cx)));
        for (name, tab_id) in
            [("editor_state", 6), ("save_file", 6), ("reload_file", 6), ("keep_buffer", 6), ("set_wrap", 6), ("markdown_set_view", 11), ("markdown_scroll", 11), ("markdown_follow", 11)]
        {
            let answer = desk.call(json!({name: {"tab_id": tab_id, "on": true, "source": true, "line": 1, "url": "#later"}}));
            assert_eq!(answer["result"]["ok"], true, "{name}: {answer}");
            let answer = desk.call(json!({name: {"tab_id": 99}}));
            assert_eq!(answer["result"]["ok"], false, "{name}: {answer}");
        }
        for unreadable in [json!({"type": "tab_host.call", "id": "h", "command": {"goto_line": {}}}), json!({"type": "tab_host.call", "id": "h", "caller": {"kind": "ui"}, "command": 5})] {
            desk.hear(unreadable);
            let sent = desk.sent();
            assert_eq!((sent.len(), &sent[0]["id"], &sent[0]["result"]["ok"]), (1, &json!("h"), &json!(false)));
        }
    }

    #[test]
    fn the_core_hears_which_tabs_are_not_saved() {
        let mut desk = Desk::new();
        desk.state(json!([file(6, "/p/a.rs", "file"), markdown(11, "/p/a.md")]));
        desk.with(|s, window, cx| [6, 11].map(|id| s.mount(id, window, cx).unwrap()));
        let sent = desk.serve();
        assert_eq!(tab_facts(&sent, 6).iter().map(|f| f["dirty"].clone()).collect::<Vec<_>>(), [json!(false)], "as it is mounted");
        let last = tab_facts(&sent, 11).pop().unwrap();
        assert_eq!((&last["dirty"], &last["md"]), (&json!(false), &json!({"line": 1, "links": 7, "headings": 2, "matches": -1})));
        desk.with(|s, window, cx| {
            let FileView::Markdown(view) = &s.files[&11].view else { panic!("a preview") };
            view.clone().update(cx, |v, cx| {
                v.find(window, cx);
                v.finding().unwrap().clone().update(cx, |bar, cx| bar.show("a", window, cx));
            });
        });
        let sent = desk.serve();
        assert!(tab_facts(&sent, 11).pop().unwrap()["md"]["matches"].as_i64() > Some(0), "what find found: {sent:?}");

        for (tab_id, path) in [(6, "/p/a.rs"), (11, "/p/a.md")] {
            let last = |sent: Vec<Value>| tab_facts(&sent, tab_id).pop().map(|f| f["dirty"].clone());
            desk.types_in(path);
            let sent = desk.serve();
            assert_eq!(tab_facts(&sent, tab_id)[0]["dirty"], true, "{path}");
            // an edited preview is one no more, once the core knows why
            let at = |what: &dyn Fn(&Value) -> bool| sent.iter().position(what);
            let (told, kept) = (at(&|m| m["type"] == "window.tab_facts" && m["tab_id"] == tab_id), at(&|m| m["command"]["type"] == "keep_tab"));
            assert!(if tab_id == 6 { told < kept } else { kept.is_none() }, "{sent:?}");
            desk.types_in(path);
            assert_eq!(last(desk.serve()), None, "it knows");
            desk.lost();
            desk.types_in(path);
            desk.up(true);
            let sent = desk.serve();
            assert_eq!(tab_facts(&sent, tab_id)[0]["dirty"], true, "{path}: another link's core is told at once");
            let doc = desk.doc(path);
            desk.cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.save())));
            assert_eq!(last(desk.serve()), Some(json!(false)), "{path}: saved");
        }
        desk.with(|s, _, cx| s.close_tab(6, cx));
        assert_eq!(tab_facts(&desk.serve(), 6), [Value::Null]);
    }

    // The core asks before it closes a tab it knows is not saved. One it closes without knowing, or a
    // Markdown tab's source (it never asks), nobody agreed to lose.
    #[test]
    fn unsaved_text_goes_only_where_the_user_agreed() {
        let mut desk = Desk::new();
        let mut closed = |path: &str, act: &dyn Fn(&mut Desk)| {
            desk.state(json!([if path.ends_with(".md") { markdown(6, path) } else { file(6, path, "file") }]));
            desk.with(|s, window, cx| drop(s.mount(6, window, cx)));
            desk.serve();
            desk.toasts.borrow_mut().clear();
            desk.types_in(path);
            act(&mut desk);
            let closes: Vec<Value> = desk.serve().iter().filter(|m| m["command"]["type"] == "doc_close").map(|m| m["command"]["discard"].clone()).collect();
            desk.state(json!([]));
            desk.texts.clear();
            (closes, desk.toasts.borrow().len())
        };
        let drop_it = |desk: &mut Desk| {
            desk.hear(json!({"type": "window.request", "id": "", "request": {"op": "view_drop", "tab_id": 6}}));
        };
        let (kept, lost) = ((vec![json!(false)], 1), (vec![json!(true)], 0));
        assert_eq!(closed("/p/a.rs", &drop_it), kept, "typed as the core closed it, or put another file in its place");
        let known = |desk: &mut Desk| {
            desk.serve();
            drop_it(desk)
        };
        assert_eq!(closed("/p/a.rs", &known), lost, "the user was asked");
        assert_eq!(closed("/p/a.md", &known), kept, "a Markdown tab's source");
        assert_eq!(
            closed("/p/a.rs", &|desk| {
                desk.serve();
                desk.lost();
                desk.up(true);
                drop_it(desk)
            }),
            kept,
            "this core has not read it yet"
        );
        assert_eq!(closed("/p/a.rs", &|desk| desk.state(json!([]))), kept, "gone from State");
        let saved = |desk: &mut Desk| {
            desk.serve();
            assert_eq!(desk.call(json!({"save_file": {"tab_id": 6}}))["result"]["ok"], true);
            desk.types_in("/p/a.rs");
            drop_it(desk)
        };
        assert_eq!(closed("/p/a.rs", &saved), kept, "typed after a save, which the core does not know");
    }

    #[test]
    fn an_editors_commands_are_answered_when_they_are_done() {
        let mut desk = Desk::new();
        desk.state(json!([shell(1), file(6, "/p/a.rs", "file"), file(8, "/p/a.rs", "diff_head")]));
        desk.with(|s, window, cx| drop(s.mount(1, window, cx)));
        let state = |desk: &mut Desk| desk.call(json!({"editor_state": {"tab_id": 6}}))["result"]["data"].clone();
        let was = state(&mut desk);
        assert_eq!((&was["path"], &was["view"], &was["dirty"], &was["disk"]), (&json!("/p/a.rs"), &json!("file"), &json!(false), &json!("same")));
        assert_eq!((&was["lines"], &was["bytes"], &was["eol"], &was["language"]), (&json!(3), &json!(8), &json!("lf"), &json!("rust")));
        assert_eq!((&was["cursor"], &was["selection"], &was["wrap"]), (&json!({"line": 1, "col": 1}), &Value::Null, &json!(false)));
        assert_eq!(desk.call(json!({"set_wrap": {"tab_id": 6, "on": true}}))["result"]["ok"], true);
        let editor = desk.with(|s, window, cx| s.mount_editor("/p/a.rs", 6, window, cx).read(cx).editor().clone());
        desk.cx.update(|cx| editor.update(cx, |e, cx| e.set_selected_range(4..7, cx)));
        let now = state(&mut desk);
        assert_eq!((&now["wrap"], &now["selection"]["text"], &now["selection"]["to"]), (&json!(true), &json!("two"), &json!({"line": 2, "col": 4})));

        // the user's own toggle is what it says too
        let view = desk.with(|s, window, cx| s.mount_editor("/p/a.rs", 6, window, cx));
        desk.with(|_, window, cx| view.update(cx, |v, cx| v.set_soft_wrap(false, window, cx)));
        assert_eq!(state(&mut desk)["wrap"], false);

        // a save: only once the core wrote it, and as the core says
        let ask = |desk: &mut Desk, command: Value| {
            desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 0, "caller": {"kind": "ui"}, "command": command}));
        };
        let answers =
            |sent: &[Value]| sent.iter().filter(|m| m["type"] == "finished").map(|m| (m["result"]["ok"] == true, m["result"]["error"].as_str().unwrap_or_default().to_owned())).collect::<Vec<_>>();
        desk.types_in("/p/a.rs");
        desk.serve();
        ask(&mut desk, json!({"save_file": {"tab_id": 6}}));
        let sent = desk.sent();
        assert_eq!((command_types(&sent), answers(&sent)), (vec!["doc_save"], vec![]), "not before the core did");
        desk.answer(&sent[0], json!({"ok": true, "data": {"saved_rev": sent[0]["command"]["rev"]}}));
        assert_eq!(answers(&desk.sent()), [(true, String::new())]);
        assert!(!desk.dirty("/p/a.rs"));

        desk.types_in("/p/a.rs");
        desk.serve();
        for (error, says) in [("the disk is full", "the disk is full"), ("conflict: the file changed", "the file changed on disk: reload_file or keep_buffer first")] {
            ask(&mut desk, json!({"save_file": {"tab_id": 6}}));
            let save = desk.commands().remove(0);
            desk.answer(&save, json!({"ok": false, "error": error}));
            assert_eq!(answers(&desk.sent()), [(false, says.into())]);
        }
        assert_eq!(state(&mut desk)["disk"], "changed");
        assert_eq!(desk.call(json!({"save_file": {"tab_id": 6}}))["result"]["ok"], false, "not over what nobody has seen");
        let kept = desk.call(json!({"keep_buffer": {"tab_id": 6}}));
        assert_eq!((&kept["result"]["ok"], &kept["changed"]), (&json!(true), &json!(true)));
        assert_eq!((&state(&mut desk)["disk"], desk.dirty("/p/a.rs")), (&json!("same"), true));

        // the file's text again
        assert_eq!(desk.text("/p/a.rs"), "zero zero one\ntwo\n");
        ask(&mut desk, json!({"reload_file": {"tab_id": 6}}));
        let reload = desk.sent();
        assert_eq!((command_types(&reload[1..]).len(), answers(&reload)), (0, vec![]));
        desk.answer(&reload[0], json!({"ok": true, "data": {"rev": 9}}));
        let open = desk.commands().remove(0);
        let mut disk = opened(3, "from disk\n");
        (disk["data"]["rev"], disk["data"]["saved_rev"]) = (json!(9), json!(9));
        desk.answer(&open, disk);
        assert_eq!(answers(&desk.sent()), [(true, String::new())]);
        assert_eq!((desk.text("/p/a.rs"), desk.dirty("/p/a.rs")), ("from disk\n".into(), false));

        // a diff has nothing to save; a tab that closes meanwhile says so
        assert_eq!(desk.call(json!({"editor_state": {"tab_id": 8}}))["result"]["data"]["view"], "diff_head");
        assert_eq!(desk.call(json!({"save_file": {"tab_id": 8}}))["result"]["error"], "a diff view cannot be saved");
        ask(&mut desk, json!({"save_file": {"tab_id": 6}}));
        desk.with(|s, _, cx| s.close_tab(6, cx));
        assert_eq!(answers(&desk.sent()), [(false, "the tab closed".into())]);
    }

    #[test]
    fn an_editors_state_says_how_far_its_text_is_from_head() {
        let repo = crate::git::tests::Repo::new();
        let path = |name: &str| repo.path(name).to_string_lossy().into_owned();
        repo.write("a.rs", "one\ntwo\nthree\nfour\nfive\n");
        repo.commit();
        repo.write("a.rs", "1\ntwo\nfive\nsix\nseven\n");
        repo.stage("a.rs", "1\ntwo\nthree\nfour\nfive\n"); // (what is staged is as far from HEAD)
        repo.write("new.rs", "one\ntwo\n");
        let mut desk = Desk::new();
        let alone = desk.dir.path().canonicalize().unwrap().join("b.rs").to_string_lossy().into_owned();
        std::fs::write(&alone, "one\n").unwrap();
        desk.state(json!([shell(1), file(6, &path("a.rs"), "file"), file(7, &path("new.rs"), "file"), file(8, &alone, "file")]));
        desk.with(|s, window, cx| drop(s.mount(1, window, cx)));
        let mut git = |tab: u64| {
            desk.call(json!({"editor_state": {"tab_id": tab}}));
            desk.cx.advance_clock(Duration::from_millis(300));
            desk.cx.run_until_parked();
            desk.call(json!({"editor_state": {"tab_id": tab}}))["result"]["data"]["git"].clone()
        };
        assert_eq!(git(6), json!({"tracked": true, "added": 2, "modified": 1, "removed": 2}));
        assert_eq!(git(7), json!({"tracked": false, "added": 3, "modified": 0, "removed": 0}), "all of its lines");
        assert_eq!(git(8), Value::Null, "in no repository");
    }

    #[test]
    fn a_preview_shows_an_image_as_another_program_wrote_it_last() {
        let dir = tempfile::tempdir().unwrap();
        let image = dir.path().canonicalize().unwrap().join("a.svg");
        let write = |side: usize| std::fs::write(&image, format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{side}" height="{side}"/>"#)).unwrap();
        write(10);
        let page = image.with_file_name("a.md").to_string_lossy().into_owned();
        std::fs::write(&page, "![](a.svg)\n").unwrap();
        let mut desk = Desk::new();
        desk.state(json!([markdown(11, &page)]));
        desk.show(11);
        desk.serve();
        let images = desk.with(|s, window, cx| s.mount_markdown(&page, 11, window, cx).read(cx).images().clone());
        let held = |desk: &mut Desk| {
            desk.show(11);
            desk.cx.read_entity(&images, |images, _| images.held())
        };
        desk.until("it is read", |desk| held(desk) > 0);
        let small = held(&mut desk);
        write(20);
        desk.until("it is read again", |desk| held(desk) == small * 4);
        desk.state(json!([shell(8)]));
        desk.with(|s, _, _| assert_eq!(s.image_watch.as_ref().map(|watch| watch.paths().len()), Some(0), "no image, nothing to hear of"));
    }

    #[test]
    fn the_buttons_of_a_preview_are_about_its_own_file() {
        let mut desk = Desk::new();
        desk.state(json!([markdown(11, "/p/a.md"), markdown(12, "/p/b.md")]));
        desk.show(11);
        let other = desk.with(|s, window, cx| s.mount_markdown("/p/b.md", 12, window, cx));
        desk.sent();
        desk.cx.update(|cx| {
            other.update(cx, |_, cx| {
                cx.emit(MarkdownEvent::Edit);
                cx.emit(MarkdownEvent::Reveal);
            })
        });
        desk.cx.run_until_parked();
        let asked: Vec<_> = desk.commands().into_iter().map(|m| m["command"].clone()).collect();
        assert_eq!(asked, [json!({ "type": "markdown_open", "tab": 12 }), json!({ "type": "reveal_in_finder", "path": "/p/b.md" })]);
    }

    #[test]
    fn the_core_hears_how_much_find_has_found_in_a_preview() {
        let mut desk = Desk::new();
        desk.state(json!([markdown(11, "/p/a.md")]));
        desk.show(11);
        desk.serve();
        desk.show(11);
        let matches = |desk: &mut Desk| {
            desk.show(11);
            tab_facts(&desk.serve(), 11).iter().map(|f| f["md"]["matches"].as_i64().unwrap()).collect::<Vec<_>>()
        };
        desk.serve();
        desk.with(|s, window, cx| s.in_editor(11, CodeCommand::Find, window, cx));
        assert_eq!(matches(&mut desk), [0]);
        for (typed, found) in [("e", vec![11]), ("zzz", vec![0])] {
            desk.with(|_, window, cx| gpui_kit::test::TestWindowExt::input(window, typed, cx));
            assert_eq!(matches(&mut desk), found, "{typed}");
        }
        desk.with(|s, window, cx| s.show_source(11, true, window, cx));
        assert_eq!(matches(&mut desk).last(), Some(&-1), "find is closed");
    }

    #[test]
    fn a_markdown_tabs_commands_change_its_view_and_say_what_links_are() {
        let mut desk = Desk::new();
        let dir = desk.dir.path().canonicalize().unwrap();
        let path = dir.join("a.md").to_string_lossy().into_owned();
        std::fs::write(dir.join("b.md"), "x").unwrap();
        desk.state(json!([shell(1), markdown(11, &path)]));
        let keyboard = desk.with(|s, window, cx| {
            s.mount(1, window, cx);
            let handle = s.focus_handle(1, cx).unwrap();
            window.focus(&handle, cx);
            handle
        });
        let view = desk.with(|s, window, cx| s.mount_markdown(&path, 11, window, cx));
        desk.serve();
        for source in [true, false] {
            let answer = desk.call(json!({"markdown_set_view": {"tab_id": 11, "source": source}}));
            assert_eq!((&answer["result"]["ok"], &answer["changed"]), (&json!(true), &json!(true)));
            assert_eq!(desk.cx.read_entity(&view, |v, _| v.mode() == MarkdownMode::Source), source);
            assert!(desk.with(|_, window, _| keyboard.is_focused(window)), "the keyboard stays where the user is");
        }
        // the user's own click on Source is the core's to record
        desk.with(|_, window, cx| view.update(cx, |v, cx| v.set_mode(MarkdownMode::Source, window, cx)));
        assert_eq!(desk.commands()[0]["command"], json!({"type": "markdown_view", "tab_id": 11, "source": true}));

        let mut follow = |url: &str| desk.call(json!({"markdown_follow": {"tab_id": 11, "url": url}}))["result"].clone();
        for url in ["https://a.test/x", "mailto:me@a.test"] {
            assert_eq!(follow(url)["data"], json!({"follow": "external"}), "{url}");
        }
        assert_eq!(follow("b.md#sub%20part")["data"], json!({"follow": "open", "path": dir.join("b.md"), "anchor": "sub part"}));
        assert_eq!(follow("#notes"), json!({"ok": true}));
        for (url, why) in [
            ("https://evil.test", "not a link of this document"),
            ("#other", "not a link of this document"),
            ("#nowhere", "no such heading"),
            ("foo:bar", "only http, https and mailto links open"),
            ("missing.md", "no such file"),
        ] {
            assert_eq!(follow(url)["error"], why, "{url}");
        }
        assert_eq!(desk.call(json!({"markdown_scroll": {"tab_id": 11, "anchor": "#later"}}))["result"]["ok"], true);
        assert_eq!(desk.call(json!({"markdown_scroll": {"tab_id": 11, "anchor": "nowhere"}}))["result"]["error"], "no such heading");

        // one whose source the user left open is shown so again
        let mut kept = markdown(12, &path);
        kept["kind"]["markdown_tab"]["source"] = json!(true);
        desk.state(json!([shell(1), kept]));
        let view = desk.with(|s, window, cx| s.mount_markdown(&path, 12, window, cx));
        assert_eq!(desk.cx.read_entity(&view, |v, _| v.mode()), MarkdownMode::Source);
    }

    // The core asks before it reloads a tab it knows is not saved. Of one nobody has looked at it
    // knows nothing, though its file has unsaved text in another tab.
    #[test]
    fn a_reload_nobody_agreed_to_leaves_unsaved_text() {
        const PATH: &str = "/p/a.md";
        let reloads = |sent: &[Value]| sent.iter().filter(|m| m["command"]["doc_reload"].is_object()).count();
        let reload = |confirm: &str| json!({"reload_file": {"tab_id": 7, "confirm": confirm}});
        // typed in a Markdown tab; tab 7 is behind it, and was never mounted
        let dirty = || {
            let mut desk = Desk::new();
            desk.state(json!([markdown(11, PATH), file(7, PATH, "file")]));
            desk.with(|s, window, cx| drop(s.mount(11, window, cx)));
            desk.serve();
            desk.types_in(PATH);
            desk.serve();
            assert!(desk.with(|s, _, _| !s.files.contains_key(&7)));
            desk
        };
        let ask = |desk: &mut Desk, caller: &str, command: Value| {
            desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 0, "caller": {"kind": caller}, "command": command}));
            let sent = desk.serve();
            let answers: Vec<Value> = sent.iter().filter(|m| m["type"] == "finished").map(|m| m["result"]["ok"].clone()).collect();
            (answers, reloads(&sent), tab_facts(&sent, 7).pop().map(|f| f["dirty"].clone()))
        };
        let typed = format!("zero {NOTES}");

        for caller in ["control", "panel", "mod", "script", ""] {
            let mut desk = dirty();
            assert_eq!(ask(&mut desk, caller, reload("")), (vec![json!(false)], 0, Some(json!(true))), "{caller}: refused, and the core is told why");
            assert_eq!((desk.text(PATH), desk.dirty(PATH)), (typed.clone(), true), "{caller}");
            // the core has read that now: another call is one it asked the user about
            assert_eq!(ask(&mut desk, caller, reload("")), (vec![json!(true)], 1, Some(json!(false))), "{caller}");
            assert_eq!((desk.text(PATH), desk.dirty(PATH)), (NOTES.into(), false), "{caller}");
        }
        // the user's own, and one they confirmed
        for (caller, confirm) in [("ui", ""), ("control", "a-token")] {
            let mut desk = dirty();
            assert_eq!(ask(&mut desk, caller, reload(confirm)).0, [json!(true)], "{caller}");
            assert_eq!(desk.text(PATH), NOTES, "{caller}");
        }
        // told, but the call left the core before it can have read that
        let mut desk = dirty();
        desk.with(|s, window, cx| drop(s.mount(7, window, cx)));
        assert!(desk.with(|s, _, _| matches!(s.files[&7].unsaved, Unsaved::Told(_))));
        assert_eq!(ask(&mut desk, "control", reload("")).0, [json!(false)]);
        assert_eq!(desk.text(PATH), typed);
        // a file no tab here has open, with unsaved text in the core
        let mut desk = Desk::new();
        desk.state(json!([shell(1), file(7, PATH, "file")]));
        desk.with(|s, window, cx| drop(s.mount(1, window, cx)));
        desk.texts.insert(3, Text::new(PATH, NOTES, Some(&typed)));
        assert_eq!(ask(&mut desk, "control", reload("")), (vec![json!(false)], 0, Some(json!(true))));
        assert_eq!(desk.text(PATH), typed);
    }

    // The preview parses a long text in the background: until then it has another, or none.
    #[test]
    fn a_long_markdown_file_is_scrolled_once_its_preview_has_it() {
        const PATH: &str = "/p/long.md";
        let long: String = (0..200).map(|n| format!("## Part {n}\n\nSome words about part {n} of it all.\n\n")).collect();
        assert!((8 << 10..12 << 10).contains(&long.len()), "{}", long.len());
        let line = long.lines().position(|l| l == "## Part 180").unwrap() + 1;
        for command in [
            json!({"markdown_scroll": {"tab_id": 11, "anchor": "#part-180"}}),
            json!({"markdown_scroll": {"tab_id": 11, "line": line}}),
            json!({"markdown_open": {"path": PATH, "session": 10, "anchor": "part-180"}}),
        ] {
            let mut desk = Desk::new();
            desk.state(json!([shell(1), markdown(11, PATH)]));
            desk.with(|s, window, cx| drop(s.mount(1, window, cx)));
            desk.texts.insert(3, Text::new(PATH, &long, None));
            let opens = command["markdown_open"].is_object();
            desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": if opens { 11 } else { 0 }, "caller": {"kind": "ui"}, "command": command}));
            if opens {
                desk.with(|s, window, cx| drop(s.mount(11, window, cx)));
            }
            let answers: Vec<Value> = desk.serve().into_iter().filter(|m| m["type"] == "finished").map(|m| m["result"].clone()).collect();
            assert_eq!(answers.iter().map(|r| &r["ok"]).collect::<Vec<_>>(), [&json!(true)], "{command}: {answers:?}");
            desk.show(11);
            let preview = desk.with(|s, window, cx| s.mount_markdown(PATH, 11, window, cx).read(cx).preview().clone());
            let top = desk.cx.read_entity(&preview, |p, _| p.list_state().logical_scroll_top().item_ix);
            assert!((300..=360).contains(&top), "{command}: block {top} is at the top, and part 180 is block 360");
        }
    }

    // One document's commands go one after the other: what becomes of one is said of it alone.
    #[test]
    fn a_document_commands_failure_is_not_the_others() {
        const PATH: &str = "/p/a.rs";
        let mut desk = Desk::new();
        desk.state(json!([file(6, PATH, "file"), file(7, PATH, "file"), file(8, PATH, "diff_disk")]));
        desk.with(|s, window, cx| [6, 7, 8].map(|id| s.mount(id, window, cx).unwrap()));
        desk.serve();
        desk.types_in(PATH);
        desk.serve();
        let ask = |desk: &mut Desk, id: &str, command: Value| {
            desk.hear(json!({"type": "tab_host.call", "id": id, "tab_id": 8, "caller": {"kind": "ui"}, "command": command}));
        };
        let save = |tab_id: u64| json!({"save_file": {"tab_id": tab_id}});
        let compare = json!({"diff_file": {"tab_id": 6, "against": "disk"}});
        let answers = |sent: &[Value]| {
            let finished = sent.iter().filter(|m| m["type"] == "finished");
            finished.map(|m| (m["id"].as_str().unwrap().to_owned(), m["result"]["error"].as_str().unwrap_or("ok").to_owned())).collect::<Vec<_>>()
        };
        let one = |id: &str, says: &str| vec![(id.to_owned(), says.to_owned())];
        // the document's command among them
        let out = |sent: &[Value]| {
            let out: Vec<Value> = sent.iter().filter(|m| m["type"] == "command").cloned().collect();
            assert_eq!(out.len(), 1, "one at a time: {out:?}");
            out[0].clone()
        };
        let kind = |message: &Value| message["command"]["type"].as_str().unwrap().to_owned();
        let (failed, saved) = (|why: &str| json!({"ok": false, "error": why}), json!({"ok": true, "data": {"saved_rev": 2}}));
        let note = |desk: &mut Desk| desk.with(|s, _, _| s.diff_note(8).map(str::to_owned));

        // the comparison fails, and the save behind it goes on
        ask(&mut desk, "c", compare.clone());
        ask(&mut desk, "s", save(6));
        let sent = desk.sent();
        assert_eq!((answers(&sent), kind(&out(&sent))), (one("c", "ok"), "doc_compare".into()));
        desk.answer(&out(&sent), failed("no such text"));
        let sent = desk.sent();
        assert_eq!((kind(&out(&sent)), answers(&sent)), ("doc_save".into(), vec![]), "the save waits for its own answer");
        assert_eq!(note(&mut desk).as_deref(), Some("no such text"));
        desk.answer(&out(&sent), saved);
        assert_eq!(answers(&desk.sent()), one("s", "ok"));

        // a save fails: neither the comparison behind it nor another tab's save does
        desk.types_in(PATH);
        desk.serve();
        ask(&mut desk, "1", save(6));
        ask(&mut desk, "c", compare);
        ask(&mut desk, "2", save(7));
        let sent = desk.sent();
        assert_eq!((answers(&sent), kind(&out(&sent))), (one("c", "ok"), "doc_save".into()));
        desk.answer(&out(&sent), failed("the disk is full"));
        let sent = desk.sent();
        assert_eq!((answers(&sent), kind(&out(&sent))), (one("1", "the disk is full"), "doc_compare".into()));
        assert!(desk.with(|s, _, _| s.comparing.contains(&8)), "the comparison is not what failed");
        desk.answer(&out(&sent), json!({"ok": true, "data": {"against": "disk", "text": "one\n"}}));
        let sent = desk.sent();
        assert_eq!((kind(&out(&sent)), answers(&sent)), ("doc_save".into(), vec![]));
        // the file is gone: the document asks to make it again, and only that answer counts
        desk.answer(&out(&sent), failed("the file is gone from disk"));
        let sent = desk.sent();
        assert_eq!((&out(&sent)["command"]["overwrite_disk"], answers(&sent)), (&json!("missing"), vec![]));
        desk.answer(&out(&sent), json!({"ok": true, "data": {"saved_rev": 3}}));
        assert_eq!(answers(&desk.sent()), one("2", "ok"));

        // two documents' saves, the later one done first
        const OTHER: &str = "/p/b.rs";
        desk.state(json!([file(6, PATH, "file"), file(7, PATH, "file"), file(8, PATH, "diff_disk"), file(9, OTHER, "file")]));
        desk.with(|s, window, cx| drop(s.mount(9, window, cx)));
        desk.serve();
        for path in [PATH, OTHER] {
            desk.types_in(path);
        }
        desk.serve();
        ask(&mut desk, "a", save(6));
        ask(&mut desk, "b", save(9));
        let sent = desk.commands();
        assert_eq!(command_types(&sent), ["doc_save", "doc_save"]);
        desk.answer(&sent[1], json!({"ok": true, "data": {"saved_rev": 2}}));
        assert_eq!(answers(&desk.sent()), one("b", "ok"));
        desk.answer(&sent[0], failed("the disk is full"));
        assert_eq!(answers(&desk.sent()), one("a", "the disk is full"));

        // an edit the core refuses takes what waited behind it along
        desk.types_in(PATH);
        let edit = desk.sent().into_iter().find(|m| m["command"]["type"] == "doc_edit").unwrap();
        ask(&mut desk, "s", save(6));
        assert_eq!(answers(&desk.sent()), []);
        desk.answer(&edit, failed("too large"));
        assert_eq!(answers(&desk.sent()), one("s", "too large"));
    }

    // ⌘S and then an agent's save_file, both behind an edit that is out: two saves, and the agent's is
    // the second, whatever becomes of the first.
    /// Save from the menus, with the keyboard outside of the file: the text goes to the core, and what is
    /// on screen stays.
    #[test]
    fn a_menus_save_needs_no_focus() {
        for (path, tab) in [("/p/a.txt", file(7, "/p/a.txt", "file")), ("/p/a.md", markdown(7, "/p/a.md"))] {
            let mut desk = Desk::new();
            desk.state(json!([tab]));
            desk.show(7);
            desk.serve();
            desk.types_in(path);
            desk.serve();
            assert!(desk.dirty(path), "{path}");
            desk.with(|_, window, cx| window.blur(cx));
            desk.with(|s, window, cx| s.in_editor(7, CodeCommand::Save, window, cx));
            assert!(desk.serve().iter().any(|m| m["command"]["type"] == "doc_save"), "{path}");
            assert!(!desk.dirty(path) && desk.texts.values().all(|d| d.saved == d.rev && d.text.to_string().starts_with("zero ")), "{path}");
            desk.with(|s, window, cx| {
                if let Some(FileView::Markdown(view)) = s.files.get(&7).map(|m| &m.view) {
                    assert_eq!(view.read(cx).mode(), MarkdownMode::Preview);
                }
                assert!(window.focused(cx).is_none());
            });
        }
    }

    #[test]
    fn save_file_is_answered_by_its_own_save_and_not_by_one_before_it() {
        const PATH: &str = "/p/a.rs";
        let answers = |sent: &[Value]| {
            let finished = sent.iter().filter(|m| m["type"] == "finished");
            finished.map(|m| m["result"]["error"].as_str().unwrap_or("ok").to_owned()).collect::<Vec<_>>()
        };
        // the document's
        let commands = |sent: &[Value]| sent.iter().filter(|m| m["command"]["type"].as_str().is_some_and(|t| t.starts_with("doc_"))).cloned().collect::<Vec<_>>();
        let (ok, failed) = (|| json!({"ok": true, "data": {"saved_rev": 2}}), |why: &str| json!({"ok": false, "error": why}));
        let nothing: [&str; 0] = [];
        // up to the answer to the edit: the first save is out
        let queued = || {
            let mut desk = Desk::new();
            desk.state(json!([file(6, PATH, "file")]));
            let editor = desk.with(|s, window, cx| {
                s.mount(6, window, cx);
                s.mount_editor(PATH, 6, window, cx)
            });
            desk.serve();
            desk.types_in(PATH);
            let edit = commands(&desk.sent());
            assert_eq!(command_types(&edit), ["doc_edit"]);
            desk.with(|_, window, cx| {
                editor.update(cx, |e, cx| e.save(window, cx));
            });
            desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 0, "caller": {"kind": "control"}, "command": {"save_file": {"tab_id": 6}}}));
            let sent = desk.sent();
            assert_eq!((commands(&sent).len(), answers(&sent)), (0, vec![]), "both wait for the edit");
            desk.answer(&edit[0], json!({"ok": true, "data": {"rev": 2}}));
            let sent = desk.sent();
            assert_eq!((command_types(&commands(&sent)), answers(&sent)), (vec!["doc_save"], vec![]));
            (desk, commands(&sent).remove(0))
        };

        for (first, second, says) in
            [(ok(), ok(), "ok"), (ok(), failed("the disk is full"), "the disk is full"), (ok(), failed("conflict: the file changed"), CHANGED_ON_DISK), (failed("the disk is full"), ok(), "ok")]
        {
            let (mut desk, save) = queued();
            desk.answer(&save, first);
            let sent = desk.sent();
            assert_eq!(answers(&sent), nothing, "the first save is the user's");
            let save = commands(&sent);
            assert_eq!(command_types(&save), ["doc_save"], "the agent's own");
            desk.answer(&save[0], second);
            assert_eq!(answers(&desk.sent()), [says]);
        }

        // asked again of the core (the file is gone: made anew), each is the save it was
        let (mut desk, mut save) = queued();
        for says in [&[][..], &["ok"]] {
            desk.answer(&save, failed("the file is gone from disk"));
            let sent = desk.sent();
            assert_eq!(answers(&sent), nothing);
            let again = commands(&sent).remove(0);
            assert_eq!(again["command"]["overwrite_disk"], "missing");
            desk.answer(&again, ok());
            let sent = desk.sent();
            assert_eq!(answers(&sent), says);
            save = commands(&sent).pop().unwrap_or_default();
        }

        // neither goes: the core let the document go, and the file is another by now
        let (mut desk, save) = queued();
        desk.answer(&save, failed("no such document"));
        let sent = desk.sent();
        assert_eq!((command_types(&commands(&sent)), answers(&sent)), (vec!["doc_open"], vec![]));
        desk.answer(&commands(&sent)[0], opened(9, "another\n"));
        assert_eq!(answers(&desk.sent()), [CHANGED_ON_DISK]);
    }

    // As the save above: the bar's Reload and Keep Mine wait in the same queue as an agent's.
    #[test]
    fn reload_file_and_keep_buffer_are_answered_by_their_own_command_and_not_by_one_before_it() {
        const PATH: &str = "/p/a.rs";
        let answers = |sent: &[Value]| {
            let finished = sent.iter().filter(|m| m["type"] == "finished");
            finished.map(|m| m["result"]["error"].as_str().unwrap_or("ok").to_owned()).collect::<Vec<_>>()
        };
        // (doc_reload goes as a window.command)
        let name = |m: &Value| m["command"]["type"].as_str().or_else(|| m["command"].as_object()?.keys().next().map(String::as_str)).unwrap_or_default().to_owned();
        let commands = |sent: &[Value]| sent.iter().filter(|m| name(m).starts_with("doc_")).cloned().collect::<Vec<_>>();
        let names = |sent: &[Value]| commands(sent).iter().map(name).collect::<Vec<_>>();
        let (ok, failed) = (|| json!({"ok": true, "data": {"rev": 2, "saved_rev": 1}}), |why: &str| json!({"ok": false, "error": why}));
        let nothing: [&str; 0] = [];
        for (call, sends, by_user) in [("reload_file", "doc_reload", (|s| s.reload()) as fn(&mut DocSync)), ("keep_buffer", "doc_keep", |s| s.keep_mine())] {
            for (first, second, says) in [(ok(), ok(), "ok"), (ok(), failed("no permission"), "no permission"), (failed("no permission"), ok(), "ok")] {
                let mut desk = Desk::new();
                desk.state(json!([file(6, PATH, "file")]));
                desk.with(|s, window, cx| drop(s.mount(6, window, cx)));
                desk.serve();
                let doc = desk.with(|s, _, cx| s.docs.read(cx).get(PATH, cx).unwrap());
                desk.types_in(PATH);
                let edit = commands(&desk.sent());
                desk.answer(&edit[0], json!({"ok": true, "data": {"rev": 2}}));
                desk.cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.save())));
                let save = commands(&desk.sent());
                desk.answer(&save[0], failed("conflict: the file changed"));

                // something is out (a comparison), so that both wait
                desk.cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.compare("disk"))));
                let compare = commands(&desk.sent());
                desk.cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, by_user)));
                desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 0, "caller": {"kind": "ui"}, "command": {call: {"tab_id": 6}}}));
                let sent = desk.sent();
                assert_eq!((commands(&sent).len(), answers(&sent)), (0, vec![]), "{call}: both wait");
                desk.answer(&compare[0], json!({"ok": true, "data": {"against": "disk", "text": "x"}}));
                let out = commands(&desk.sent());
                assert_eq!(names(&out), [sends]);
                desk.answer(&out[0], first);
                let sent = desk.sent();
                assert_eq!(answers(&sent), nothing, "{call}: the first is the user's own");
                let out = commands(&sent);
                assert_eq!(names(&out), [sends], "the one that was called for");
                desk.answer(&out[0], second);
                assert_eq!(answers(&desk.sent()), [says], "{call}");
            }
        }
    }

    // Another link's core has none of an app tab's facts, though nothing of a still one changes.
    #[test]
    #[cfg(target_os = "macos")]
    fn an_app_tabs_facts_go_out_again_on_a_new_link() {
        let _renderer = gpui_kit::platform::current_headless_renderer(); // the frames' device
        let mut desk = Desk::new();
        // (it starts once the core gave a token: no program runs)
        desk.hear(
            json!({"type": "tab_host.call", "id": "h", "tab_id": 13, "caller": {"kind": "ui"}, "command": {"new_app_tab": {"session": 10, "title": "A", "argv": ["/usr/bin/false"], "cwd": "/"}}}),
        );
        let first = tab_facts(&desk.sent(), 13).pop().expect("its facts");
        assert!(first["frames_key"].as_str().is_some_and(|k| !k.is_empty()) && first["app"].is_object(), "{first}");
        for same_core in [true, false] {
            desk.lost();
            desk.up(same_core);
            assert_eq!(tab_facts(&desk.sent(), 13), std::slice::from_ref(&first), "hidden, and as it was");
        }
    }

    #[test]
    fn the_users_browser_comments_are_the_session_theirs_is() {
        let mut desk = Desk::new();
        let comment = json!({"id": 3, "source": "browser", "tab_id": 12, "what": "area", "text": "wide", "crop": ""});
        let sessions = json!({"open_sessions": [{"id": 10, "machine": 0, "title": "s", "active_tab": 7, "comments": [comment]}], "current_session": 10, "home": 0});
        let tabs = json!([shell(7), {"id": 12, "kind": {"browser_tab": {"url": "https://a.test"}}, "title": "A", "pane": 2}]);
        desk.hear(json!({"type": "state.full", "version": 1, "state": {"sessions": sessions, "view": {"home_open": false}, "tabs:10": tabs}}));
        desk.with(|s, _, cx| s.set_visible(7, true, cx));
        let answer = desk.call(json!({"browser_comments": {}}));
        assert_eq!((&answer["result"]["ok"], &answer["result"]["data"]["comments"][0]["text"]), (&json!(true), &json!("wide")), "{answer}");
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

        // a file so long that the core gives its start alone
        desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 8, "caller": {"kind": "ui"}, "command": {"diff_file": {"tab_id": 6, "against": "disk"}}}));
        let asked = desk.commands().remove(0);
        desk.answer(&asked, json!({"ok": true, "data": {"against": "disk", "text": "x".repeat(COMPARE_MAX)}}));
        desk.cx.run_until_parked();
        assert!(desk.with(|s, _, _| s.diff_note(8).map(str::to_owned)).unwrap().contains("first 4 MB"));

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

    // The core refuses to compare with HEAD (docs/PROTOCOL.md, doc_compare): the window reads it.
    #[test]
    fn a_comparison_with_head_is_of_the_text_that_is_here() {
        let repo = crate::git::tests::Repo::new();
        let tracked = repo.write("a.rs", "one\ntwo\n").to_string_lossy().into_owned();
        repo.commit();
        let new = repo.write("new.rs", "one\n").to_string_lossy().into_owned();
        let secret = repo.write(".env", "A=1\n").to_string_lossy().into_owned();
        let mut desk = Desk::new();
        desk.state(json!([file(8, &tracked, "diff_head"), file(9, &new, "diff_head"), file(10, &secret, "diff_head")]));
        let mut open = |tab: u64, path: &str, text: &str| {
            let view = desk.with(|s, _, cx| s.mount_comparison(path, "head", tab, cx));
            let open = desk.commands().remove(0);
            desk.answer(&open, opened(tab, text));
            assert!(desk.commands().is_empty(), "{path}: the core is asked for nothing");
            view
        };
        let views = [open(8, &tracked, "one\n2\n"), open(9, &new, "one\n"), open(10, &secret, "A=1\n")];
        let seen = |desk: &mut Desk, n: usize| {
            desk.cx.run_until_parked();
            desk.cx.read_entity(&views[n], |v, _| (v.hunks().iter().map(|h| h.patch.clone()).collect::<String>(), v.message().map(str::to_owned)))
        };
        let (patch, message) = seen(&mut desk, 0);
        assert!(patch.contains("-two\n+2\n") && message.is_none(), "{patch} {message:?}");
        assert!(seen(&mut desk, 1).0.contains("+one\n"), "a new file is all added");
        let (patch, message) = seen(&mut desk, 2);
        assert!(patch.is_empty() && message.unwrap().contains("credentials"));

        // asked again after a commit: nothing is left of it
        repo.write("a.rs", "one\n2\n");
        repo.commit();
        desk.hear(json!({"type": "tab_host.call", "id": "h", "tab_id": 8, "caller": {"kind": "ui"}, "command": {"diff_file": {"tab_id": 6, "against": "head"}}}));
        let (patch, message) = seen(&mut desk, 0);
        assert_eq!((patch.as_str(), message.as_deref()), ("", Some("Nothing has changed since the last commit")));
    }

    #[test]
    fn who_wrote_a_line_is_of_the_text_that_is_here() {
        let repo = crate::git::tests::Repo::new();
        let path = repo.write("a.rs", "one\ntwo\n").to_string_lossy().into_owned();
        repo.commit();
        let first = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let mut desk = Desk::new();
        desk.state(json!([file(6, &path, "file")]));
        let view = desk.with(|s, window, cx| s.mount_editor(&path, 6, window, cx));
        let commits = Rc::new(RefCell::new(Vec::new()));
        let heard = commits.clone();
        desk.cx.update(|cx| {
            cx.subscribe(&desk.surfaces, move |_, event, _| {
                if let SurfacesEvent::Commit { commit, .. } = event {
                    heard.borrow_mut().push(commit.hash.clone());
                }
            })
            .detach();
        });
        let open = desk.commands().remove(0);
        // (a line is there that is not saved)
        desk.answer(&open, opened(3, "new\none\ntwo\n"));
        let said = |desk: &mut Desk| {
            desk.cx.advance_clock(Duration::from_millis(500));
            desk.cx.run_until_parked();
            desk.cx.read_entity(&view, |v, cx| v.blamed_here(cx).map(|said| said.to_string()))
        };
        let caret = |desk: &mut Desk, line: usize| desk.with(|_, _, cx| view.update(cx, |v, cx| v.go_to(line, 1, cx)));
        assert_eq!(said(&mut desk), None, "it is off until it is asked for");
        desk.with(|s, _, cx| s.toggle_blame(Blames::Line, cx));
        assert_eq!(said(&mut desk).as_deref(), Some("Not committed yet"));
        caret(&mut desk, 2);
        assert!(said(&mut desk).unwrap().ends_with(" · a commit"));

        // the text changes: what was said of another one is gone at once, and comes for this one
        desk.with(|_, window, cx| view.update(cx, |v, cx| v.editor().clone().update(cx, |e, cx| e.insert("x\n", window, cx))));
        assert_eq!(desk.cx.read_entity(&view, |v, cx| v.blamed_here(cx)), None);
        assert!(said(&mut desk).unwrap().ends_with(" · a commit"), "the caret is before what was the second line");
        let late = Blame { commits: vec![BlameCommit::default()], lines: vec![Some(0); 9] };
        desk.with(|_, _, cx| view.update(cx, |v, cx| v.set_blame(Some(late), 0, cx)));
        assert!(said(&mut desk).unwrap().ends_with(" · a commit"), "an answer about another text is let go");

        // the commit of the line, whether it shows or not
        desk.with(|s, _, cx| s.toggle_blame(Blames::Line, cx));
        assert_eq!(said(&mut desk), None);
        desk.with(|s, _, cx| s.show_commit(6, cx));
        assert_eq!(*commits.borrow(), [first]);
        caret(&mut desk, 1);
        desk.with(|s, _, cx| s.show_commit(6, cx));
        assert_eq!((commits.borrow().len(), desk.toasts.borrow().clone()), (1, vec!["This line is not committed yet".to_owned()]));
        // who is in another tab by then went on, or closed this one
        caret(&mut desk, 2);
        let home = |open: bool| json!({"sections": {"view": {"home_open": open}}}).to_string();
        desk.with(|s, _, cx| {
            s.show_commit(6, cx);
            s.on_state(false, &home(true), cx);
        });
        desk.with(|s, _, cx| s.on_state(false, &home(false), cx));
        assert_eq!((commits.borrow().len(), desk.toasts.borrow().len()), (1, 1));
        // a tab that closes is waited for no more
        desk.with(|s, _, cx| {
            s.toggle_blame(Blames::Line, cx);
            s.read_blame(6, cx);
            s.show_commit(6, cx);
            assert!(s.blaming.contains_key(&6));
            s.unmount_file(6, false, cx);
            assert!(s.blaming.is_empty());
        });
        assert_eq!((commits.borrow().len(), desk.toasts.borrow().len()), (1, 1));
    }

    #[test]
    fn why_a_lines_commit_cannot_be_shown_is_said_as_it_is() {
        let repo = crate::git::tests::Repo::new();
        repo.write(".gitattributes", "*.big filter=big\n");
        let files = [(".env", "credentials"), ("a.big", "filter “big”"), ("new.rs", "no commits of this file")].map(|(name, why)| (repo.write(name, "one\n").to_string_lossy().into_owned(), why));
        repo.git(&["add", ".env", "a.big", ".gitattributes"]);
        repo.git(&["commit", "-qm", "made"]);
        repo.git(&["config", "filter.big.clean", "touch ran"]);
        for (path, why) in files {
            let mut desk = Desk::new();
            desk.state(json!([file(6, &path, "file")]));
            desk.with(|s, window, cx| s.mount_editor(&path, 6, window, cx));
            desk.with(|s, _, cx| s.show_commit(6, cx));
            let open = desk.commands().remove(0);
            desk.answer(&open, opened(3, "one\n"));
            desk.with(|s, _, cx| s.show_commit(6, cx));
            let said = desk.toasts.borrow().clone();
            assert!(said.len() == 2 && said[0].contains("still being read") && said[1].contains(why), "{path}: {said:?}");
        }
        assert!(!repo.path("ran").exists());
    }

    #[test]
    fn a_commits_file_shows_its_diff_but_not_a_secret() {
        let repo = crate::git::tests::Repo::new();
        repo.write("a.rs", "one\n");
        repo.write(".env", "A=1\n");
        repo.commit();
        let mut desk = Desk::new();
        let of = |path: &str| CommitFile { root: repo.path(""), commit: "HEAD".into(), path: path.into(), from: None };
        let commit = repo.git(&["rev-parse", "HEAD"]).trim().to_owned();
        let shown = |desk: &mut Desk, path: &str| {
            let of = CommitFile { commit: commit.clone(), ..of(path) };
            let view = desk.with(|s, _, cx| s.mount_commit(of.clone(), cx));
            assert!(desk.with(|s, _, cx| s.mount_commit(of, cx)) == view, "drawn again it is the same");
            desk.cx.read_entity(&view, |v, _| (v.hunks().len(), v.message().unwrap_or_default().to_owned()))
        };
        assert_eq!(shown(&mut desk, "a.rs"), (1, String::new()));
        assert!(desk.with(|s, _, _| s.shows_commit() && s.front_diff(0).is_some()));
        let (hunks, why) = shown(&mut desk, ".env");
        assert!(hunks == 0 && why.contains("credentials"), "{why}");
        assert!(desk.commands().is_empty(), "the core has no part in it");
        desk.with(|s, _, _| s.unmount_commit());
        assert!(desk.with(|s, _, _| s.front_diff(0).is_none()));
    }

    #[test]
    fn an_editors_marks_are_of_git_as_it_is_now() {
        let repo = crate::git::tests::Repo::new();
        let path = repo.write("a.rs", "one\ntwo\nthree\nfour\n").to_string_lossy().into_owned();
        repo.commit();
        let mut desk = Desk::new();
        desk.state(json!([file(6, &path, "file"), file(8, &path, "diff_head")]));
        let view = desk.with(|s, window, cx| {
            s.set_visible(6, true, cx);
            s.mount_editor(&path, 6, window, cx)
        });
        let text = "1\ntwo\nthree\n4\n";
        let open = desk.commands().remove(0);
        desk.answer(&open, opened(3, text));
        let marks = |desk: &mut Desk| {
            desk.cx.advance_clock(Duration::from_millis(300));
            desk.cx.run_until_parked();
            desk.cx.read_entity(&view, |v, _| v.marks().iter().map(|m| (m.lines.clone(), m.staged)).collect::<Vec<_>>())
        };
        assert_eq!(marks(&mut desk), [(0..1, false), (3..4, false)]);

        // the change at the caret, and that alone, goes into the index; asked again, out of it
        desk.with(|_, _, cx| view.update(cx, |v, cx| v.go_to(4, 1, cx)));
        for (staged, index) in [(true, "one\ntwo\nthree\n4\n"), (false, "one\ntwo\nthree\nfour\n")] {
            desk.with(|_, _, cx| view.update(cx, |v, cx| v.stage_change(cx)));
            assert_eq!(marks(&mut desk), [(0..1, false), (3..4, staged)]);
            assert_eq!(repo.git(&["show", ":a.rs"]), index);
        }
        // both, one right after the other: the second waits for the marks as they are after the first
        desk.with(|_, _, cx| {
            view.update(cx, |v, cx| {
                v.stage_change(cx);
                v.go_to(1, 1, cx);
                v.stage_change(cx);
            })
        });
        assert_eq!(marks(&mut desk), [(0..1, false), (3..4, true)]);
        assert_eq!(repo.git(&["show", ":a.rs"]), "one\ntwo\nthree\n4\n");
        desk.with(|_, _, cx| view.update(cx, |v, cx| v.stage_change(cx)));
        assert_eq!(marks(&mut desk), [(0..1, true), (3..4, true)]);
        assert_eq!(repo.git(&["show", ":a.rs"]), text);
        assert!(desk.toasts.borrow().is_empty());

        // a commit made elsewhere: what is on screen follows, and the rest once it is
        assert!(desk.with(|s, _, _| s.git_watch.take()).is_some_and(|w| w.watcher.roots().eq([repo.path(".git")])), "(and from here on this test tells it)");
        repo.write("a.rs", text);
        repo.commit();
        let moved = [repo.path(".git/index").to_string_lossy().into_owned()];
        desk.with(|s, _, cx| s.git_moved(&[repo.path(".git/objects/ab").to_string_lossy().into_owned()], cx));
        assert_eq!(marks(&mut desk).len(), 2, "nothing of HEAD's");
        desk.with(|s, _, cx| {
            s.set_visible(6, false, cx);
            s.git_moved(&moved, cx);
        });
        assert_eq!(marks(&mut desk).len(), 2, "nobody looks at it");
        desk.with(|s, _, cx| s.set_visible(6, true, cx));
        assert_eq!(marks(&mut desk), []);

        // something else was staged between the look and the press, at that line or above it: it stays, and the
        // user is told and sees it
        let (base, editor) = (GitBase { head: text.into(), index: Some(text.into()) }, "one\ntwo\nthree\n4\n");
        let mark = git_marks::git_marks(&base, editor).remove(0);
        // (from two of the file's tabs at once: one)
        desk.with(|s, _, cx| [6, 6].map(|tab| s.stage(tab, Arc::new(base.clone()), editor.into(), mark.clone(), cx)));
        desk.cx.run_until_parked();
        assert_eq!(repo.git(&["show", ":a.rs"]), editor);
        assert!(desk.toasts.borrow_mut().pop().is_some_and(|said| said.contains("being staged")) && desk.toasts.borrow().is_empty());
        for now in ["external\ntwo\nthree\n4\n".to_owned(), format!("1\ntwo\nbackup\n{text}")] {
            repo.stage("a.rs", &now);
            desk.with(|s, _, cx| s.stage(6, Arc::new(base.clone()), editor.into(), mark.clone(), cx));
            desk.cx.run_until_parked();
            assert_eq!(repo.git(&["show", ":a.rs"]), now);
            assert!(desk.toasts.borrow_mut().pop().is_some_and(|said| said.contains("has changed since")));
            assert!(!marks(&mut desk).is_empty());
        }

        // a text with a NUL is a binary there too: nothing of it comes into the editor
        repo.stage("a.rs", "1\0\ntwo\nthree\n4\n");
        desk.with(|s, _, cx| s.git_moved(&moved, cx));
        assert_eq!(marks(&mut desk), []);
        assert!(!desk.cx.read_entity(&view, |v, _| v.has_git()));
        assert!(crate::git::stage(Path::new(&path), text, |_| Ok("x".into())).unwrap_err().contains("binary"));
        desk.with(|s, _, cx| s.close_tab(6, cx));
        assert!(desk.with(|s, _, _| s.bases.is_empty()));
    }

    // The core puts no message, and no Enter, into a prompt the user is writing in: it hears of the writing until
    // its State says so, and again once that prompt was sent. Of an agent of this Mac's only.
    #[test]
    fn the_core_hears_that_an_agents_prompt_is_written_in() {
        let mut desk = Desk::new();
        let tab = |id: u64, machine: u64, kind: &str, typed: bool| json!({"id": id, "machine": machine, "kind": {kind: {}}, "has_term": true, "live": {"pid": 100, "claude_typed": typed}});
        let kinds = [(7, 0, "claude_tab"), (8, 0, "agy_tab"), (9, 0, "copilot_tab"), (11, 0, "agent_tab"), (12, 0, "shell_tab"), (13, 0, "pi_tab"), (14, 2, "claude_tab")];
        let mut write = |typed: bool| -> Vec<u64> {
            desk.state(kinds.iter().map(|&(id, machine, kind)| tab(id, machine, kind, typed)).collect());
            for (id, ..) in kinds {
                let terminal = desk.with(|s, window, cx| s.mount_terminal(id, window, cx));
                desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::Typed)));
            }
            let sent = desk.sent().into_iter().filter(|m| m["type"] == "window.command");
            sent.map(|m| m["command"]["claude_typed"]["tab_id"].as_u64().expect("nothing else")).collect()
        };
        assert_eq!(write(false), [7, 8, 9, 11]);
        assert_eq!(write(true), [0; 0], "the core knows");
        assert_eq!(write(false), [7, 8, 9, 11], "the next prompt");
    }

    // The core watches no folder itself: it hears of what changes in those it asked for, in those of what is
    // open here and where agents have their settings, on each link, and nothing of another machine's.
    #[test]
    fn the_core_hears_what_changes_in_its_folders() {
        let mut desk = Desk::new();
        let moved = Rc::new(Cell::new(0));
        let (counts, surfaces) = (moved.clone(), desk.surfaces.clone());
        desk.cx.update(|cx| cx.subscribe(&surfaces, move |_, event, _| counts.set(counts.get() + u32::from(matches!(event, SurfacesEvent::Moved(_))))).detach());
        let top = desk.dir.path().canonicalize().unwrap();
        let names = ["asked", "session", "project", "checkout", "config", "theirs", "atlas", "other"];
        let at = names.map(|name| top.join(name));
        at.iter().for_each(|f| std::fs::create_dir(f).unwrap());
        let [asked, session, project, checkout, config, theirs, atlas, other] = &at;
        let state = json!({"type": "state.full", "version": 1, "state": {
            "sessions": {"open_sessions": [{"id": 10, "cwd": session}, {"id": 11, "machine": 2, "cwd": theirs}, {"id": 12, "home": true, "cwd": atlas}, {"id": 13}], "current_session": 10},
            "projects": {"projects": [{"id": 1, "cwd": other}, {"id": 2, "cwd": project}], "selected_project": 2},
            "view": {"files": {"checkouts": [{"base": project, "path": checkout}]}},
            "live": {"live": {"watch": [config]}},
        }});
        // what the core is told in time, by path
        let heard = |desk: &mut Desk, done: &dyn Fn(&BTreeSet<PathBuf>) -> bool| {
            let (mut paths, until) = (BTreeSet::new(), std::time::Instant::now() + Duration::from_secs(20));
            while !done(&paths) && std::time::Instant::now() < until {
                for m in desk.sent() {
                    paths.extend(m["command"]["fs_changed"]["paths"].as_array().into_iter().flatten().map(|p| PathBuf::from(p.as_str().unwrap())));
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            paths
        };
        desk.hear(state.clone());
        desk.hear(json!({"type": "window.request", "id": "", "request": {"op": "watch_folder", "path": asked}}));
        let ours = [asked, session, project, checkout, config];
        assert_eq!(heard(&mut desk, &|told| ours.iter().all(|f| told.contains(*f))), ours.map(PathBuf::clone).into(), "each starts");

        let write = |name: &str| at.iter().for_each(|f| std::fs::write(f.join(name), "x").unwrap());
        write("one");
        let files = |name: &str| ours.map(|f| f.join(name));
        let told = heard(&mut desk, &|told| files("one").iter().all(|f| told.contains(f)));
        assert!(files("one").iter().all(|f| told.contains(f)), "{told:?}");
        assert!([theirs, atlas, other].iter().all(|f| !told.iter().any(|p| p.starts_with(f))), "{told:?}");
        desk.cx.run_until_parked();
        assert!(moved.get() > 0, "the window hears of them too");

        // what happens without a link is said once there is one again
        desk.lost();
        write("two");
        std::thread::sleep(Duration::from_millis(500));
        desk.up(true);
        desk.hear(state);
        let told = heard(&mut desk, &|told| files("two").iter().all(|f| told.contains(f)));
        assert!(files("two").iter().all(|f| told.contains(f)), "{told:?}");
    }

    // The first handler that a link matches has it, whatever tab it is in; else it opens as ever.
    #[test]
    fn a_link_goes_to_the_mod_that_is_for_it() {
        let mut desk = Desk::new();
        let path = desk.dir.path().join("a.md").to_string_lossy().into_owned();
        desk.state(json!([{"id": 11, "kind": {"markdown_tab": {"path": path}}}, shell(7)]));
        let opened = Rc::<RefCell<Vec<Value>>>::default();
        let heard = opened.clone();
        let surfaces = desk.surfaces.clone();
        desk.cx.update(|cx| {
            cx.subscribe(&surfaces, move |_, event, _| {
                if let SurfacesEvent::OpenModPane { mod_id, pane, session } = event {
                    heard.borrow_mut().push(json!([mod_id, pane["id"], session]));
                }
            })
            .detach();
        });
        let click = |desk: &mut Desk, url: &str| {
            let (terminal, markdown) = desk.with(|s, window, cx| (s.mount_terminal(7, window, cx), s.mount_markdown(&path, 11, window, cx)));
            desk.sent();
            desk.cx.update(|cx| {
                terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link: LinkTarget::Url(url.into()), in_tab: false }));
                markdown.update(cx, |_, cx| cx.emit(MarkdownEvent::LinkClicked(url.to_owned().into())));
            });
            desk.cx.run_until_parked();
            (desk.commands().into_iter().map(|m| m["command"].clone()).collect::<Vec<_>>(), opened.take())
        };
        let bundle = |mods: Value| json!({"v": 1, "type": "mods.ui_bundle", "mods": mods});
        let adds = |id: &str, handlers: Value| json!({"id": id, "contributes": {"panes": [{"id": "log", "kind": "gpui"}], "link_handlers": handlers}});
        let mods = json!([
            {"id": "plain"},
            adds("bad", json!([{"id": "a", "pattern": "(", "action": "x"}, {"id": "b", "pattern": r"(\w{100}){100}", "action": "x"}, {"id": "c", "pattern": "x(?=y)", "action": "x"}, {"id": "d", "pattern": "test", "pane": "gone"}, {"id": "e", "pattern": "test"}])),
            adds("tidy", json!([{"id": "pr", "pattern": r"^https://git\.test/pull/\d+$", "action": "fetch"}, {"id": "all", "pattern": "git.test", "action": "", "pane": "log"}])),
            adds("late", json!([{"id": "pr", "pattern": "pull", "action": "never"}])),
        ]);
        desk.with(|s, _, _| s.set_link_handlers(&bundle(mods)));
        let action = json!({"type": "mod.action", "mod_id": "tidy", "action_id": "fetch"});
        let as_ever = |url: &str| vec![json!({"type": "terminal_link", "tab_id": 7, "url": url, "external": true}), json!({"type": "markdown_link", "tab_id": 11, "url": url})];
        assert_eq!(click(&mut desk, "https://git.test/pull/12"), (vec![action.clone(), action], vec![]));
        assert_eq!(click(&mut desk, "https://git.test/log"), (vec![], vec![json!(["tidy", "log", 10]), json!(["tidy", "log", 10])]));
        assert_eq!(click(&mut desk, "https://a.test"), (as_ever("https://a.test"), vec![]), "none is for it, nor any that cannot be read");
        // they are no longer running
        desk.with(|s, _, _| s.set_link_handlers(&bundle(json!([]))));
        assert_eq!(click(&mut desk, "https://git.test/pull/12"), (as_ever("https://git.test/pull/12"), vec![]));
    }

    #[test]
    fn a_changes_tab_shows_the_change_that_is_chosen() {
        let mut desk = Desk::new();
        desk.state(json!([{"id": 9, "kind": {"changes_tab": {"root": "/p"}}}]));
        /// What is seen: the lines added, else the message, and the note over them.
        type Seen = (Vec<String>, Option<String>, Option<String>);
        let view = desk.with(|s, _, cx| s.mount_diff(9, cx));
        let seen = |desk: &mut Desk| -> Seen {
            desk.with(|s, _, cx| {
                let v = view.read(cx);
                let added = v.hunks().iter().flat_map(|h| h.patch.lines().filter(|l| l.starts_with('+') && !l.starts_with("+++")).map(str::to_owned)).collect();
                (added, v.message().map(str::to_owned), s.diff_note(9).map(str::to_owned))
            })
        };
        let says = |desk: &mut Desk, changes: Value| {
            desk.with(|s, _, cx| s.set_changes(&changes, cx));
            seen(desk)
        };
        let choose = |desk: &mut Desk, path: &str, more: Value| {
            let mut file = json!({"path": path, "status": "M", "selected": true, "diff_loading": false, "showing_staged": false});
            file.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            says(desk, json!({"selected": 9, "files": [{"path": "other.rs", "status": "M"}, file]}))
        };
        let lines = |all: &[&str]| -> Seen { (all.iter().map(|l| l.to_string()).collect(), None, None) };
        let message = |text: &str| -> Seen { (vec![], Some(text.into()), None) };
        let hunk = |new: &str| format!("@@ -1 +1 @@\n-a\n+{new}\n");
        let reading = json!({"diff_loading": true});

        assert_eq!(seen(&mut desk), message(NO_CHANGE_CHOSEN));
        // another file is never under the lines of the one before it
        assert_eq!(choose(&mut desk, "a.rs", json!({"diff": hunk("one")})), lines(&["+one"]));
        assert_eq!(choose(&mut desk, "b.rs", reading.clone()), message("Reading the changes…"));
        assert_eq!(choose(&mut desk, "b.rs", json!({"diff": hunk("two")})), lines(&["+two"]));
        // the same one read again stays as it is until then
        assert_eq!(choose(&mut desk, "b.rs", reading.clone()), lines(&["+two"]));
        assert_eq!(choose(&mut desk, "b.rs", json!({"diff": hunk("three")})), lines(&["+three"]));
        // the halves of a partly staged file are two
        assert_eq!(choose(&mut desk, "b.rs", json!({"diff_loading": true, "showing_staged": true})), message("Reading the changes…"));
        assert_eq!(choose(&mut desk, "b.rs", json!({"diff": hunk("staged"), "showing_staged": true})), lines(&["+staged"]));
        // cut short: what there is, and that it is
        assert_eq!(choose(&mut desk, "big.rs", json!({"diff": hunk("cut"), "diff_notice": "Diff truncated."})), (vec!["+cut".into()], None, Some("Diff truncated.".into())));
        assert_eq!(choose(&mut desk, "new.rs", json!({"diff": "", "diff_notice": "Renamed from old.rs, no content changes"})), message("Renamed from old.rs, no content changes"));
        // these are listed and never read
        for never in ["binary", "credential"] {
            let (added, why, _) = choose(&mut desk, "x", json!({never: true}));
            assert!(added.is_empty() && why.as_deref().is_some_and(|why| why.contains(never)), "{never}: {why:?}");
        }
        // it was committed, and then so was the rest
        choose(&mut desk, "a.rs", json!({"diff": hunk("one")}));
        assert_eq!(says(&mut desk, json!({"selected": 9, "files": [{"path": "other.rs", "status": "M"}]})), message(NO_CHANGE_CHOSEN));
        assert_eq!(says(&mut desk, json!({"selected": 9, "files": []})), message("No changes"));
        // no Changes tab is in front: one beside it stays as it is
        choose(&mut desk, "a.rs", json!({"diff": hunk("one")}));
        assert_eq!(says(&mut desk, json!({"selected": 0, "files": []})), lines(&["+one"]));
    }

    // Another link's core may have another tab by the same id, and has no change chosen until it says so.
    #[test]
    fn what_a_changes_tab_shows_goes_with_the_link() {
        let mut desk = Desk::new();
        let changes = |root: &str| json!([shell(7), {"id": 9, "kind": {"changes_tab": {"root": root}}}]);
        let chosen = json!({"selected": 9, "files": [{"path": "a.rs", "status": "M", "selected": true, "diff_loading": false, "diff": "@@ -1 +1 @@\n-a\n+b\n", "diff_notice": "Diff truncated."}]});
        let seen = |desk: &mut Desk| {
            desk.with(|s, _, cx| {
                let view = s.mount_diff(9, cx);
                (view.read(cx).hunks().len(), view.read(cx).message().map(str::to_owned), s.diff_note(9).map(str::to_owned))
            })
        };
        for same_core in [true, false] {
            desk.state(changes("/p"));
            desk.with(|s, _, cx| s.set_changes(&chosen, cx));
            assert_eq!(seen(&mut desk), (1, None, Some("Diff truncated.".into())));
            desk.lost();
            desk.up(same_core);
            desk.state(changes("/q"));
            desk.with(|s, _, cx| s.set_changes(&json!({"selected": 0, "files": []}), cx));
            assert_eq!(seen(&mut desk), (0, Some(NO_CHANGE_CHOSEN.into()), None));
        }
        desk.with(|s, _, cx| s.set_changes(&chosen, cx));
        desk.lost();
        desk.up(false);
        desk.state(json!([shell(9)]));
        desk.with(|s, window, cx| {
            s.mount(9, window, cx);
            assert!(s.diff_note(9).is_none() && s.diffs.is_empty());
        });
    }

    /// A checkout with a file of two changes, its Changes tab (9) and what is in the diff.
    fn two_changes() -> (Desk, crate::git::tests::Repo, Entity<DiffView>) {
        let repo = crate::git::tests::Repo::new();
        let lines = |a: &str, b: &str| format!("{a}\n{}{b}\n", (1..=20).map(|n| format!("{n}\n")).collect::<String>());
        repo.write("a.rs", lines("one", "two"));
        repo.commit();
        repo.write("a.rs", lines("ONE\nmore", "TWO"));
        let mut desk = Desk::new();
        desk.state(json!([{"id": 9, "kind": {"changes_tab": {"root": repo.path("")}}}]));
        let view = desk.with(|s, _, cx| s.mount_diff(9, cx));
        (desk, repo, view)
    }

    /// The core says what is in the file now, one half of it, and `status`.
    fn tell_changes(desk: &mut Desk, repo: &crate::git::tests::Repo, staged: bool, more: Value) {
        let diff = repo.git(if staged { &["diff", "--cached", "--", "a.rs"] } else { &["diff", "--", "a.rs"] });
        let hunks = diff.find("\n@@ ").map_or("", |at| &diff[at + 1..]);
        let mut file = json!({"path": "a.rs", "status": "M", "scope": "uncommitted", "selected": true, "diff_loading": false, "showing_staged": staged, "diff": hunks});
        file.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        let changes = json!({"selected": 9, "root": repo.path(""), "files": [file]});
        desk.with(|s, _, cx| s.set_changes(&changes, cx));
    }

    /// The commands about hunks that go out, within a moment or two.
    fn hunk_commands(desk: &mut Desk, some: bool) -> Vec<Value> {
        let mut all = Vec::new();
        for _ in 0..12_000 {
            all.extend(desk.commands().into_iter().filter(|c| c["command"]["type"] == "changes_stage_hunk"));
            if some && !all.is_empty() || !some && !desk.with(|s, _, _| s.hunks.busy) {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        all
    }

    #[test]
    fn hunks_are_staged_one_after_the_other_and_never_one_that_is_gone() {
        let (mut desk, repo, view) = two_changes();
        tell_changes(&mut desk, &repo, false, json!({}));
        let press = |desk: &mut Desk, ix: usize, n: usize| {
            desk.with(|_, window, cx| {
                view.update(cx, |v, cx| {
                    v.go_to_hunk(ix, cx);
                    v.act(n, window, cx);
                });
            });
            desk.with(|_, _, _| ());
        };
        // the file opens at the change last gone to
        desk.commands();
        desk.with(|_, _, cx| {
            view.update(cx, |v, cx| {
                v.go_to_hunk(1, cx);
                v.open_here(cx);
            })
        });
        let opened = desk.commands().into_iter().find(|c| c["command"]["type"] == "open_file").unwrap();
        assert_eq!(opened["command"], json!({"type": "open_file", "path": repo.path("a.rs"), "line": 23}));
        // both at once: the second waits for the first, and goes by the header it has after it
        press(&mut desk, 0, 0);
        press(&mut desk, 1, 0);
        press(&mut desk, 1, 0); // (twice is once)
        let sent = hunk_commands(&mut desk, true);
        assert_eq!(sent.len(), 1, "{sent:?}");
        let c = &sent[0]["command"];
        assert_eq!((&c["tab_id"], &c["path"], &c["status"], &c["reverse"]), (&json!(9), &json!("a.rs"), &json!("M"), &json!(false)));
        assert!(c["hunk"].as_str().unwrap().starts_with("@@ -1,4 +1,5 @@"), "{c}");
        let answer = |desk: &mut Desk, to: &Value, kind: &str, result: Value| {
            desk.hear(json!({"type": kind, "id": to["id"], "request_id": 5, "result": result}));
        };
        answer(&mut desk, &sent[0], "result", json!({"ok": true, "pending": true}));
        assert!(desk.commands().iter().all(|c| c["command"]["type"] != "changes_stage_hunk"), "git is still at it");
        // (as the core does it)
        let whole = std::fs::read_to_string(repo.path("a.rs")).unwrap();
        repo.stage("a.rs", &whole.replace("TWO", "two"));
        answer(&mut desk, &sent[0], "finished", json!({"ok": true}));
        let sent = hunk_commands(&mut desk, true);
        assert!(sent.len() == 1 && sent[0]["command"]["hunk"].as_str().unwrap().starts_with("@@ -20,4 +20,4 @@"), "{sent:?}");
        // the core refuses that one: it can be asked for again
        answer(&mut desk, &sent[0], "result", json!({"ok": false, "error": "no"}));
        tell_changes(&mut desk, &repo, false, json!({}));
        // but an agent wrote over it since it was shown
        std::fs::write(repo.path("a.rs"), whole.replace("TWO", "too")).unwrap();
        press(&mut desk, 0, 0);
        assert_eq!(hunk_commands(&mut desk, false), Vec::<Value>::new());
        assert!(desk.toasts.borrow().last().unwrap().contains("look at it again"));
        // what is staged is unstaged by HEAD's lines
        tell_changes(&mut desk, &repo, true, json!({}));
        press(&mut desk, 0, 0);
        let sent = hunk_commands(&mut desk, true);
        assert_eq!((sent.len(), &sent[0]["command"]["reverse"]), (1, &json!(true)));
        // neither what is committed nor a new file has anything to stage
        for more in [json!({"scope": "committed"}), json!({"status": "untracked"})] {
            tell_changes(&mut desk, &repo, false, more);
            assert!(desk.with(|_, _, cx| !view.read(cx).can_act(0)));
        }
    }

    #[test]
    fn a_hunk_is_discarded_once_the_user_is_sure_and_never_under_unsaved_text() {
        let (mut desk, repo, view) = two_changes();
        let file = repo.path("a.rs");
        let was = std::fs::read_to_string(&file).unwrap();
        tell_changes(&mut desk, &repo, false, json!({}));
        let press = |desk: &mut Desk| {
            desk.with(|_, window, cx| {
                view.update(cx, |v, cx| {
                    v.go_to_hunk(0, cx);
                    v.act(1, window, cx);
                });
            });
            desk.with(|_, _, _| ());
            hunk_commands(desk, false);
            std::fs::read_to_string(repo.path("a.rs")).unwrap()
        };
        assert_eq!(press(&mut desk), was, "it asks");
        assert_eq!(press(&mut desk), was.replace("ONE\nmore", "one"));
        // one that is typed in keeps its file as it is: in a browser, or in a document nobody shows
        std::fs::write(&file, &was).unwrap();
        let path = file.to_str().unwrap().to_owned();
        let docs = |dirty: bool, tabs: Value| json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [{"id": 70, "path": path, "tabs": tabs, "dirty": dirty}]}}});
        for tabs in [json!([5]), json!([])] {
            desk.hear(docs(true, tabs));
            tell_changes(&mut desk, &repo, false, json!({"diff_notice": "again"}));
            assert_eq!((press(&mut desk), press(&mut desk)), (was.clone(), was.clone()));
            assert!(desk.toasts.borrow_mut().pop().unwrap().contains("unsaved text"));
        }
        desk.hear(docs(false, json!([])));
        desk.state(json!([{"id": 9, "kind": {"changes_tab": {"root": repo.path("")}}}, {"id": 1, "kind": {"editor_tab": {"path": path}}}]));
        desk.with(|s, window, cx| drop(s.mount_editor(&path, 1, window, cx)));
        desk.serve();
        desk.types_in(&path);
        assert!(desk.dirty(&path));
        tell_changes(&mut desk, &repo, false, json!({"diff_notice": "again"}));
        assert_eq!((press(&mut desk), press(&mut desk)), (was.clone(), was));
        assert!(desk.toasts.borrow().last().unwrap().contains("unsaved text"));
    }

    // The core has one document for every name of a file, and the path of the one it was opened by.
    #[test]
    fn a_hunk_is_not_discarded_under_text_typed_by_another_name_of_the_file() {
        let (mut desk, repo, view) = two_changes();
        let (file, link) = (repo.path("a.rs"), repo.path("b.rs"));
        let was = std::fs::read_to_string(&file).unwrap();
        std::fs::hard_link(&file, &link).unwrap();
        let refused = |desk: &mut Desk, how: &str| {
            tell_changes(desk, &repo, false, json!({"diff_notice": how}));
            for _ in 0..2 {
                desk.with(|_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.go_to_hunk(0, cx);
                        v.act(1, window, cx);
                    })
                });
                desk.with(|_, _, _| ());
                hunk_commands(desk, false);
            }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), was, "{how}");
            assert!(desk.toasts.borrow_mut().pop().is_some_and(|said| said.contains("unsaved text")), "{how}");
        };
        let docs = |desk: &mut Desk, path: &Path, dirty: bool| {
            desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [{"id": 70, "path": path, "tabs": [5], "dirty": dirty}]}}}));
        };
        docs(&mut desk, &link, true);
        refused(&mut desk, "in a browser");
        // typed here and not sent yet: the core's word is that nothing is unsaved
        docs(&mut desk, &link, false);
        let path = link.to_str().unwrap().to_owned();
        desk.texts.insert(70, Text::new(&path, "one\n", None));
        desk.state(json!([{"id": 9, "kind": {"changes_tab": {"root": repo.path("")}}}, {"id": 1, "kind": {"editor_tab": {"path": path}}}]));
        desk.with(|s, window, cx| drop(s.mount_editor(&path, 1, window, cx)));
        desk.serve();
        desk.types_in(&path);
        refused(&mut desk, "here, by the link");
        // a save made the file anew: the link is a file of its own, and the document is the first's
        std::fs::remove_file(&link).unwrap();
        std::fs::write(&link, "one\n").unwrap();
        docs(&mut desk, &file, false);
        assert!(desk.dirty(&path));
        refused(&mut desk, "here, by what was the link");
        // (the core has it all: what is told of a document that is open here is not older than what is here)
        docs(&mut desk, &file, true);
        assert_eq!(desk.with(|s, _, cx| s.docs.read(cx).unsaved_anywhere(cx)), [path.as_str(), file.to_str().unwrap()]);
    }

    #[test]
    fn window_requests_reach_their_surface() {
        let mut desk = Desk::new();
        let path = desk.dir.path().join("a.md").to_string_lossy().into_owned();
        desk.state(json!([{"id": 11, "kind": {"markdown_tab": {"path": path}}}, shell(7)]));
        let ask = |desk: &mut Desk, request: Value| {
            assert!(!desk.hear(json!({"type": "window.request", "id": "q", "request": request})), "the owner answers");
        };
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
        let place = LinkTarget::File(deckhand_terminal::FileLink { path: "/p/x.rs".into(), line: Some(4), column: Some(7), anchor: None });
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
                json!({"type": "markdown_link", "tab_id": 11, "url": "b.md"}),
            ]
        );
    }

    #[test]
    fn a_files_link_goes_to_its_column() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7)]));
        let terminal = desk.with(|s, window, cx| s.mount_terminal(7, window, cx));
        for (column, then) in [(Some(9), Some((4, 9))), (None, None)] {
            let link = LinkTarget::File(deckhand_terminal::FileLink { path: "/p/x.rs".into(), line: Some(4), column, anchor: None });
            desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::OpenLink { link, in_tab: false })));
            let show = desk.commands().remove(0);
            assert_eq!(show["command"]["type"], "show_file");
            desk.answer(&show, json!({"ok": true, "created_id": 21}));
            assert_eq!(desk.with(|s, _, _| s.goto.remove(&21).map(|to| (to.line, to.column))), then);
        }
    }

    #[test]
    fn a_link_has_a_menu() {
        let mut desk = Desk::new();
        desk.state(json!([shell(7)]));
        desk.show(7);
        let terminal = desk.with(|s, window, cx| s.mount_terminal(7, window, cx));
        let url = LinkTarget::Url("https://a.test/x".into());
        let file = LinkTarget::File(deckhand_terminal::FileLink { path: "/p/x.rs".into(), line: Some(4), column: None, anchor: None });
        let to_url = |external: bool| json!({"type": "terminal_link", "tab_id": 7, "url": "https://a.test/x", "external": external});
        let show = json!({"type": "show_file", "path": "/p/x.rs", "line": 4, "anchor": "", "session": 10});
        // which of its items is chosen: what is sent, or copied
        for (link, item, sent, copied) in [
            (&url, 1, Some(to_url(true)), None),
            (&url, 2, Some(to_url(false)), None),
            (&url, 3, None, Some("https://a.test/x")),
            (&file, 1, Some(show), None),
            (&file, 2, Some(json!({"type": "reveal_in_finder", "path": "/p/x.rs"})), None),
            (&file, 3, None, Some("/p/x.rs")),
        ] {
            desk.cx.update(|cx| cx.write_to_clipboard(ClipboardItem::new_string(String::new())));
            desk.cx.update(|cx| terminal.update(cx, |_, cx| cx.emit(TerminalEvent::LinkMenu { link: link.clone(), position: Point::default() })));
            desk.cx.run_until_parked();
            let (menu, _) = desk.with(|s, _, _| s.link_menu(7)).expect("it is open");
            desk.root.clone().update(&mut desk.cx, |r, cx| {
                r.0 = Some(menu.into());
                cx.notify();
            });
            for key in std::iter::once("").chain(std::iter::repeat_n("down", item)).chain(["enter"]) {
                desk.cx
                    .update_window(desk.window, |_, window, cx| {
                        window.draw(cx).clear(cx);
                        if !key.is_empty() {
                            window.dispatch_keystroke(gpui_kit::Keystroke::parse(key).unwrap(), cx);
                        }
                    })
                    .unwrap();
                desk.cx.run_until_parked();
            }
            assert!(desk.with(|s, _, _| s.link_menu(7)).is_none(), "it closed");
            let commands: Vec<Value> = desk.commands().into_iter().map(|m| m["command"].clone()).collect();
            let clip = desk.cx.update(|cx| cx.read_from_clipboard()).and_then(|c| c.text()).filter(|text| !text.is_empty());
            assert_eq!((commands, clip.as_deref()), (sent.into_iter().collect(), copied), "{link:?} {item}");
        }
    }

    #[test]
    fn the_symbols_of_a_file_are_told_as_they_change() {
        let mut desk = Desk::new();
        desk.state(json!([markdown(11, "/p/notes.md"), file(12, "/p/a.txt", "file")]));
        desk.with(|s, window, cx| s.mount_markdown("/p/notes.md", 11, window, cx));
        let (to, told) = async_channel::unbounded();
        desk.with(|s, _, cx| s.follow_symbols(0, to, cx));
        let names = |desk: &mut Desk| {
            desk.serve();
            desk.cx.advance_clock(READS);
            desk.serve();
            let said: Vec<Value> = std::iter::from_fn(|| told.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect();
            let last = said.last()?["symbols"].as_array()?.iter().map(|one| format!("{} {}", one["name"].as_str().unwrap(), one["line"])).collect::<Vec<_>>();
            Some(last)
        };
        assert_eq!(names(&mut desk), Some(vec!["Notes 1".into(), "Later 5".into()]));
        assert_eq!(names(&mut desk), None, "nothing changed");
        desk.types_in("/p/notes.md"); // "zero # Notes" is no heading
        assert_eq!(names(&mut desk), Some(vec!["Later 5".into()]));
        drop(told);
        desk.types_in("/p/notes.md");
        desk.serve();
        desk.cx.advance_clock(READS);
        desk.serve();
        assert!(desk.with(|s, _, _| s.symbols_for.is_empty()), "nobody waits any more");
    }

    /// Who asks takes the first answer: it is the file's, however early they ask, and there is always one.
    #[test]
    fn the_first_word_on_a_files_symbols_is_its_own() {
        let mut desk = Desk::new();
        let tabs = json!([markdown(11, "/p/notes.md"), file(12, "/p/empty.txt", "file"), file(13, "/p/pic.png", "file"), file(14, "/p/gone.txt", "file")]);
        desk.state(tabs);
        desk.texts.insert(90, Text::new("/p/empty.txt", "", None));
        let ask = |desk: &mut Desk, tab: u64| {
            let (to, told) = async_channel::unbounded();
            desk.with(|s, _, cx| s.follow_symbols(tab, to, cx));
            told
        };
        // what is told, and whether more may come
        let said = |told: &async_channel::Receiver<String>| {
            let all: Vec<Value> = std::iter::from_fn(|| told.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect();
            (all.iter().map(|one| one["symbols"].as_array().unwrap().len()).collect::<Vec<_>>(), !told.is_closed())
        };
        for (tab, count) in [(11, 2), (12, 0)] {
            let before = ask(&mut desk, tab); // the tab is not on screen yet
            desk.with(|s, window, cx| drop(s.mount(tab, window, cx)));
            let opening = ask(&mut desk, tab);
            assert_eq!([said(&before), said(&opening)], [(vec![], true), (vec![], true)], "{tab}: its text is on its way");
            desk.serve();
            desk.serve();
            assert_eq!([said(&before), said(&opening)], [(vec![count], true), (vec![count], true)], "{tab}");
            assert_eq!(said(&ask(&mut desk, tab)), (vec![count], true), "{tab}: it is known");
        }
        // no text, no such tab: an answer, and the last one
        desk.with(|s, window, cx| drop(s.mount(13, window, cx)));
        assert_eq!([13, 99].map(|tab| said(&ask(&mut desk, tab))), [(vec![0], false), (vec![0], false)]);
        // one the core does not open, and one that closes while it is asked about
        let gone = ask(&mut desk, 14);
        desk.with(|s, window, cx| drop(s.mount(14, window, cx)));
        let open = desk.commands().into_iter().find(|asked| asked["command"]["type"] == "doc_open" || asked["type"] == "doc_open").unwrap();
        desk.answer(&open, json!({"ok": false, "error": "is a folder"}));
        desk.cx.run_until_parked();
        assert_eq!(said(&gone), (vec![0], true));
        let waits = ask(&mut desk, 11);
        said(&waits);
        desk.state(json!([]));
        assert_eq!(said(&waits), (vec![], false));
    }

    #[test]
    fn the_symbol_the_caret_is_in_is_told_when_it_is_another() {
        let mut desk = Desk::new();
        desk.state(json!([file(11, "/p/notes.md", "file")]));
        let view = desk.with(|s, window, cx| s.mount_editor("/p/notes.md", 11, window, cx));
        let (to, told) = async_channel::unbounded();
        desk.with(|s, _, cx| s.follow_symbols(0, to, cx));
        desk.serve();
        let said = || std::iter::from_fn(|| told.try_recv().ok()).map(|text| serde_json::from_str::<Value>(&text).unwrap()).collect::<Vec<_>>();
        assert_eq!(said().last().map(|one| (one["symbols"].as_array().unwrap().len(), one["at"].clone())), Some((2, json!(0))));
        let mut to_line = |line: usize| {
            desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(line, 1, cx)));
            desk.cx.run_until_parked();
            said()
        };
        assert_eq!((to_line(3), to_line(5), to_line(7), to_line(1)), (vec![], vec![json!({ "at": 1 })], vec![], vec![json!({ "at": 0 })]));
    }

    // The caret moves while the text is read again, which who asks meanwhile waits for.
    #[test]
    fn where_the_caret_is_is_told_after_what_there_is() {
        let mut desk = Desk::new();
        desk.state(json!([file(11, "/p/notes.md", "file")]));
        let view = desk.with(|s, window, cx| s.mount_editor("/p/notes.md", 11, window, cx));
        desk.serve();
        desk.types_in("/p/notes.md");
        let (to, told) = async_channel::unbounded();
        desk.with(|s, _, cx| s.follow_symbols(11, to, cx));
        desk.cx.update(|cx| view.update(cx, |v, cx| v.go_to(6, 1, cx)));
        desk.cx.run_until_parked();
        desk.cx.advance_clock(READS);
        desk.cx.run_until_parked();
        let said: Vec<Value> = std::iter::from_fn(|| told.try_recv().ok()).map(|text| serde_json::from_str(&text).unwrap()).collect();
        assert_eq!(said.iter().map(|one| (one["symbols"].as_array().map(Vec::len), one["at"].clone())).collect::<Vec<_>>(), [(Some(1), json!(0))]);
    }

    #[test]
    fn back_goes_through_places_across_tabs() {
        let mut desk = Desk::new();
        let (a, b) = (file(11, "/p/a.txt", "file"), file(12, "/p/b.txt", "file"));
        let on = |desk: &mut Desk, tabs: Value| {
            desk.state(tabs);
            let (tab, path) = desk.with(|s, _, _| (s.active_tab(), s.state.tab(s.active_tab()).unwrap().kind().1.unwrap().path.clone()));
            desk.with(|s, window, cx| s.mount_editor(&path, tab, window, cx));
            desk.serve();
            desk.cx.advance_clock(STAYS);
            desk.cx.run_until_parked();
        };
        let go = |desk: &mut Desk, back: bool| desk.with(|s, _, cx| s.go(back, cx));
        let can = |desk: &mut Desk| desk.with(|s, _, _| (s.can_go(true), s.can_go(false)));
        on(&mut desk, json!([a, b]));
        assert_eq!(can(&mut desk), (false, false));
        on(&mut desk, json!([b, a]));
        assert_eq!(can(&mut desk), (true, false));
        assert_eq!(desk.with(|s, _, _| s.recent_files()), ["/p/a.txt", "/p/b.txt"], "the last but the one on screen");
        assert_eq!(go(&mut desk, true), Some(json!({"type": "focus_tab", "tab_id": 11})));
        on(&mut desk, json!([a, b]));
        assert_eq!(can(&mut desk), (false, true), "on the way there nothing is a new place");
        // its tab closed meanwhile
        on(&mut desk, json!([a]));
        assert_eq!(go(&mut desk, false), Some(json!({"type": "open_file", "path": "/p/b.txt", "line": 1, "col": 1, "session": 10})));
        assert_eq!(go(&mut desk, false), None, "there is no more");
    }

    #[test]
    fn terminals_that_are_open_follow_every_change_of_the_look() {
        use deckhand_kit::{DeckhandTheme, ThemeAppearance, apply_theme, set_preferences};
        let mut desk = Desk::new();
        desk.state(json!([shell(7), shell(8)]));
        let open = desk.with(|s, window, cx| s.mount_terminal(7, window, cx));
        let on_screen = |cx: &App, terminal: &Entity<TerminalView>| {
            let options = terminal.read(cx).options();
            let kit = cx.kit();
            assert_eq!(options.palette, TermPalette::of(kit.palette()));
            assert_eq!((&options.font.family, f32::from(options.font.size)), (&kit.typography().mono_family, kit.typography().mono));
            (options.palette.clone(), f32::from(options.font.size))
        };
        let mut after = |change: &dyn Fn(&mut App)| {
            desk.with(|_, _, cx| change(cx));
            desk.cx.update(|cx| on_screen(cx, &open))
        };
        let (dark, size) = after(&|_| {});
        assert_eq!((dark.is_light(), size), (false, 14.0));
        assert!(after(&|cx| apply_theme("warm", ThemeAppearance::Light, cx)).0.is_light());
        assert_eq!(after(&|cx| set_preferences(|p| p.code_size = 20.0, cx)).1, 20.0);
        // the user edits the look on screen: it has the same name and appearance
        let edited = after(&|cx| {
            let mut theme = DeckhandTheme::clone(&cx.kit().theme);
            theme.light.terminal.bg = theme.light.terminal.ansi[15];
            theme.light.terminal.ansi[1] = theme.light.terminal.ansi[2];
            cx.global_mut::<ActiveTheme>().theme = Arc::new(theme);
        });
        assert_eq!(edited.0.ansi[1], edited.0.ansi[2]);
        // one that opens later
        let later = desk.with(|s, window, cx| s.mount_terminal(8, window, cx));
        assert_eq!(desk.cx.update(|cx| on_screen(cx, &later)), edited);
    }

    /// `settings.dim_panes_off`: a pane without the keyboard is dimmed, never what shares the pane that has it.
    #[test]
    fn a_pane_without_the_keyboard_is_dimmed_when_the_user_wants_it() {
        let mut desk = Desk::new();
        let in_pane = |id: u64, pane: u64| {
            let mut tab = shell(id);
            tab["pane"] = pane.into();
            tab
        };
        desk.state(json!([in_pane(7, 1), in_pane(8, 1), in_pane(9, 2)]));
        let active = desk.with(|s, _, _| s.active_tab());
        assert_eq!(active, 7);
        let mut dimmed = |on: bool| {
            desk.hear(json!({"type": "state.delta", "version": 2, "sections": {"settings": {"settings": {"dim_panes_off": !on}}}}));
            desk.with(|s, _, _| [7, 8, 9, 99].map(|tab| s.is_dimmed(tab)))
        };
        assert_eq!(dimmed(true), [false, false, true, false]);
        assert_eq!(dimmed(false), [false; 4]);
    }

    /// `state.delta` as the core writes it (`wire_write` of `Settings`, src/core/state_wire.odin): what is
    /// off is said to be off, and a folder is a path, "" while it is in the main one.
    #[test]
    fn the_settings_are_read_as_the_core_writes_them() {
        let mut desk = Desk::new();
        let mut tab = shell(8);
        tab["pane"] = 2.into();
        desk.state(json!([shell(7), tab]));
        // a page Deckhand's agent opened says who that is
        let caller = json!({"kind": "control"});
        desk.hear(json!({"type": "tab_host.call", "id": "h1", "request_id": 0, "tab_id": 12, "caller": caller, "command": {"browser_open": {"session": 10, "url": "https://a.test"}}}));
        desk.sent();
        let mut hear = |off: bool, name: &str, atlas: &str| {
            let text = format!(
                r#"{{"type":"state.delta","version":2,"sections":{{"settings":{{"settings":{{"confirm":{{}},"theme":"graphite","term_text_pt":0,"reduce_motion":false,"dim_panes_off":{off},"agent_name":"{name}","bell_off":[],"home_dir":"/n","folders":{{"jobs":"","memory":"","atlas":"{atlas}","chats":""}},"jobs_paused":false}}}}}}}}"#
            );
            desk.hear(serde_json::from_str(&text).unwrap());
            let named = desk.sent().iter().any(|m| m["type"] == "window.tab_facts" && m.to_string().contains(&format!(r#""who":"{name}""#)));
            desk.with(|s, _, _| (s.is_dimmed(8), named, s.atlas_folder().clone()))
        };
        let folder = |own: &str| AtlasFolder { own: own.into(), main: "/n".into() };
        assert_eq!(hear(false, "Pilot", "/custom/atlas"), (true, true, folder("/custom/atlas")));
        assert_eq!(hear(true, "Mate", ""), (false, true, folder("")));
    }
}

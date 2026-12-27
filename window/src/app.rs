//! The window around the shell: the zero-polling `deckhand-core-serve` bridge, what the core says and
//! asks, the protected prompts, the menus, `deckhand shot` and `deckhand check`
//! (docs/plans/gpui-frontend-rewrite.md).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use deckhand_browser::BrowserView;
use deckhand_core_client::args::{AppArgs, ShotArgs};
#[cfg(unix)]
use deckhand_core_client::client::{CORE_START_WAIT, RECONNECT_BACKOFF, RECONNECT_BACKOFF_MAX};
use deckhand_core_client::env::{Env, Hook};
#[cfg(unix)]
use deckhand_core_client::login::CORE_OTHER_LOGIN_TOAST;
#[cfg(unix)]
use deckhand_core_client::paths::{core_use_previous_serve, core_use_previous_set, folders, runtime_dir_make};
#[cfg(unix)]
use deckhand_core_client::supervise::{SuperviseStatus, holder_supervise_ask};
#[cfg(unix)]
use deckhand_core_client::{DialError, Link, Reconnect, Turn};
use deckhand_editor::blame::{BlameCommit, Blames};
use deckhand_editor::code_editor::is_markdown;
use deckhand_editor::diff_view::DiffView;
use deckhand_editor::settings::EditorSettings;
use deckhand_kit::{ACTIONS, ActionSpec, ActiveTheme, CodeCommand, EscapeOutcome, OverlayKind, ThemeAppearance, ThemeRegistry, Toast, Tone};
use deckhand_shell::{DeckhandAssets, Shell, ShellEvent, ShellOptions, Watch};
use deckhand_wire::commands::{Harness, WindowCommand};
use deckhand_wire::facts::{PaneFact, WindowFacts};
use deckhand_wire::frame::JSON_CHANNEL;
use deckhand_wire::msg::out;
use deckhand_wire::request::{Appearance, NotifyMeta, SetupSheetOp, WindowOp, WindowReply, WindowRequest};
use deckhand_wire::result::{CommandResult, WireResult};
use deckhand_wire::view_store::View;
use deckhand_wire::watcher::Moved;
use deckhand_wire::{CloseReason, CoreMsg, Kind, OwnedFrame, Transport, ViewStore, WindowHost, run_request};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, HeadlessAppContext, Keystroke, KeystrokeEvent, Modifiers, Pixels, SharedString, SystemNotificationResponse, Task, WeakEntity, Window,
    WindowAppearance, WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::TEST_HOOKS;
use crate::editor_file::{self, EditorFile};
use crate::host::{self, Host, Now, Places, ProjectFiles, UserFiles};
use crate::inspect::{InspectEvent, InspectUi};
use crate::menubar::{self, MenuCommand, MenuState};
use crate::os::{self, About, Machine};
use crate::protected::{Answer, Choice, Confirmation, CoreQuestion, ModPrompt, ModReview, Origin, OriginLabel, Prompt, PromptKey, ProtectedEvent, ProtectedHostLayer, QuitNotice};
use crate::recent_tabs::{self, Press, RecentTabs};
use crate::rename;
use crate::replace::Outcome;
use crate::surfaces::{self, CoreLink, SurfaceKind, Surfaces, SurfacesEvent, SurfacesOptions, metal_device_registry_id};
use crate::watch::FileWatch;

/// What apps are told of a screen whose rate the system does not say.
const DISPLAY_FPS: u32 = 60;

/// ⌃Tab's list comes when ⌃ is held this long: a quick one only switches.
const HOLD: Duration = Duration::from_millis(200);
/// `editor.json` is read when nothing was written for this long.
const EDITOR_FILE_SETTLES: Duration = Duration::from_millis(100);

const DEFAULT_SHOT_PATH: &str = "deckhand-shot.png";
const SHOT_SIZE: (u32, u32) = (960, 640);
const PANEL_SHOT_SIZE: (u32, u32) = (1440, 960);
/// A shot is what two drawings in a row agree on, or the last of these.
const SHOT_FRAMES: usize = 10;
const SHOT_CONNECT_WAIT: Duration = Duration::from_secs(3);
const SHOT_FULL_WAIT: Duration = Duration::from_secs(3);

/// The window's first size, and its least: a prompt that does not fit cannot be approved.
pub(crate) const WINDOW_SIZE: (f32, f32) = (1440.0, 900.0);
const WINDOW_MIN: (f32, f32) = (640.0, 480.0);
/// What is selected is looked for in the project when it is no longer than this.
const SEARCH_WORDS_MAX: usize = 200;
/// What a question takes as its answer, in bytes (ACTION_ITEM_ANSWER_TEXT_MAX, src/core/action_items.odin).
const ANSWER_MAX: usize = 4096;
const NO_CORE: &str = "Deckhand is not connected to its background core";
/// How long a notification's answer waits for State once the views are here: the core does not send one that is
/// over its limit for a frame, and says nothing of it.
const STATE_WAIT: Duration = Duration::from_secs(10);
/// In the data dir once the user knows that the sessions run on (src/quit_notice.odin).
/// So many recovered files open at once; the next time, the next ones.
const RECOVERED_MAX: usize = 10;
const QUIT_NOTICE_FILE: &str = "background-core-noticed";

/// What the bridge holds for the UI at most: past either bound the link's reader waits, then the
/// core's socket (transport.rs's backlog), never this process's memory.
const BRIDGE_MAX_BATCHES: usize = 64;
const BRIDGE_MAX_BYTES: usize = 4 << 20;
/// One batch at most (its last frame may pass the bytes).
const BATCH_MAX_FRAMES: usize = 256;
const BATCH_MAX_BYTES: usize = 1 << 20;
/// How long the bridge blocks for a frame at a time (a close wakes it).
const LINK_IDLE_WAIT: Duration = Duration::from_secs(3600);

/// What `deckhand shot` and the test log say of the core's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreSnapshot {
    pub rev: u64,
    pub fulls: u64,
    pub selector_count: usize,
    pub workspace_count: usize,
    pub workspace_names: Vec<String>,
    pub session_count: u64,
    pub open_session_count: usize,
    pub left_open: bool,
    pub host_name: String,
    pub theme: String,
}

impl CoreSnapshot {
    pub fn from_store(store: &ViewStore) -> Self {
        let mut snap = Self { rev: store.rev(), fulls: store.fulls(), selector_count: store.selectors().count(), left_open: true, ..Default::default() };

        if let Some(ws) = store.get("workspaces")
            && let Some(items) = ws.value.get("items").and_then(|v| v.as_array())
        {
            snap.workspace_count = items.len();
            snap.workspace_names = items
                .iter()
                .take(5)
                .filter_map(|item| {
                    item.get("name")
                        .and_then(|v| v.as_str())
                        .filter(|s| !s.is_empty())
                        .or_else(|| item.get("label").and_then(|v| v.as_str()))
                        .or_else(|| item.get("cwd").and_then(|v| v.as_str()))
                        .map(ToOwned::to_owned)
                })
                .collect();
        }

        if let Some(sess) = store.get("sessions") {
            snap.session_count = sess.value.get("count").and_then(|v| v.as_u64()).unwrap_or(0);
            if let Some(open) = sess.value.get("open").and_then(|v| v.as_array()) {
                snap.open_session_count = open.len();
            }
        }

        if let Some(st) = store.get("status") {
            if let Some(left) = st.value.get("left_open").and_then(|v| v.as_bool()) {
                snap.left_open = left;
            }
            if let Some(host) = st.value.get("host_name").and_then(|v| v.as_str()) {
                snap.host_name = host.to_string();
            }
        }

        if let Some(settings) = store.get("settings")
            && let Some(theme) = settings.value.get("theme").and_then(|v| v.as_str())
        {
            snap.theme = theme.to_string();
        }

        snap
    }

    /// From get_state's data (src/core/json_write.odin's write_state), counted as the views count:
    /// a missing project is no workspace, Home and a bare Files session are no sessions.
    fn from_state(state: &Value) -> Option<Self> {
        let list = |key: &str| state.get(key).and_then(Value::as_array);
        let text = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
        let set = |v: &Value, key: &str| v.get(key).and_then(Value::as_bool).unwrap_or(false);
        let projects: Vec<&Value> = list("projects")?.iter().filter(|p| !set(p, "missing")).collect();
        let sessions = list("open_sessions")?.iter().filter(|s| !set(s, "home") && !(text(s, "agent") == "files" && s["project_id"] == 0)).count();
        Some(Self {
            rev: state["version"].as_u64().unwrap_or(0),
            workspace_count: projects.len(),
            workspace_names: projects.iter().take(5).filter_map(|p| ["name", "label", "cwd"].iter().map(|k| text(p, k)).find(|s| !s.is_empty())).collect(),
            session_count: sessions as u64,
            open_session_count: sessions,
            left_open: state["layout"]["left_open"].as_bool().unwrap_or(true),
            theme: text(&state["settings"], "theme"),
            ..Default::default()
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreInfo {
    pub version: String,
    pub generation: i64,
    pub peer_pid: i32,
    pub core_id: String,
    /// it is here instead of one from an earlier login
    pub replaced_other_login: bool,
}

impl ConnectionState {
    /// `ui.core`, for the panels: its state's name, and what there is to say.
    fn said(&self) -> (&'static str, &str) {
        match self {
            Self::Connecting(why) => ("connecting", why),
            Self::Connected(info) => ("connected", &info.version),
            Self::Reconnecting(why) => ("reconnecting", why),
            Self::Disconnected(why) => ("offline", why),
            Self::ViewedElsewhere(who) => ("viewed_elsewhere", who),
            Self::Detached(source) => ("snapshot", source),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ConnectionState {
    Connecting(String),
    Connected(CoreInfo),
    Reconnecting(String),
    Disconnected(String),
    /// another machine's Deckhand or a browser took the core (who): never dialled again
    ViewedElsewhere(String),
    /// `deckhand shot` without a window's link: where its numbers are from
    Detached(String),
}

/// What Deckhand did to several files is read again once.
const OURS_FOR: Duration = Duration::from_millis(50);
/// Others are done with the files when nothing moved for this long. (The watcher says it every 50 ms.)
const OTHERS_FOR: Duration = Duration::from_millis(150);

/// `deckhand [--claude] DIR` (src/main.odin's init_separate and launch_start): DIR's project, then
/// one new session in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Launch {
    #[default]
    None,
    /// for the next link that comes up
    Add { dir: String, claude: bool },
    /// add_project sent as command `id`
    Adding { id: String, dir: String, claude: bool },
    /// the project is there: its session starts once the core knows which harnesses are installed
    Start { project_id: u64, claude: bool },
}

impl Launch {
    fn from_args(args: AppArgs) -> Self {
        let Some(dir) = args.dir else { return Self::None };
        // the core resolves a relative path against its own folder, not this terminal's
        let dir = std::path::absolute(&dir).map_or(dir, |p| p.to_string_lossy().into_owned());
        Self::Add { dir, claude: args.claude }
    }
}

/// launch_start's command for a new session in the project. None: not known yet (the core lists
/// its harnesses in the settings view), or not settled (launch_settled: while the core asks the
/// login shell about a harness it is `pending`, and counts as installed).
fn launch_command(project_id: u64, claude: bool, settings: Option<&Value>) -> Option<Value> {
    let session = |harness: &str| json!({"type": "new_claude_session", "project_id": project_id, "harness": harness});
    if claude {
        return Some(session("claude"));
    }
    let harnesses = settings?.get("harnesses")?.as_array().filter(|l| !l.is_empty())?;
    if harnesses.iter().any(|h| h["pending"] == true) {
        return None;
    }
    let installed = |id: &str| harnesses.iter().any(|h| h["id"] == id && h["installed"] == true);
    let instead = if installed("pi") { None } else { ["claude", "codex", "copilot"].into_iter().find(|h| installed(h)) };
    Some(instead.map_or_else(|| json!({"type": "new_chat", "project_id": project_id}), session))
}

/// The arguments that only a core inside the window's process reads (src/main.odin's init reads
/// them; init_separate, whose core is another process as this window's always is, does not): the
/// core restores its workspace and mints its tokens itself. Said rather than dropped in silence.
fn separate_core_notes(args: &AppArgs) -> Vec<String> {
    let mut notes = Vec::new();
    if args.fresh {
        notes.push("--fresh has no effect: the background core has its workspace open already".to_string());
    }
    if let Some(kind) = &args.token_kind {
        notes.push(format!("--print-token {kind} prints nothing: the background core mints its tokens (Settings › Copy a control token)"));
    }
    notes
}

/// Where the window's files are.
pub struct Setup {
    pub shell: ShellOptions,
    /// None: nothing is kept (a shot, a test)
    pub data_dir: Option<PathBuf>,
}

/// What a command of the window's was sent for.
#[derive(Clone, Debug, PartialEq, Eq)]
enum After {
    /// only a refusal is said
    Nothing,
    /// a command that ends the core, for which the user gave the job that is written up
    GivenUp,
    /// the answer to this confirmation
    Confirmed(u64),
    /// the answer about this mod
    Reviewed(String),
    /// the answer to this request of a mod's
    Replied(u64),
    /// Atlas is there: its chat's tab, which the answer names, comes to the front
    AtlasChat,
    /// a new shell for a mod's command pane: what is typed into it, and the pane's name
    Type { text: String, title: String },
    /// what Inspect UI waits for, by its ticket
    Inspect(u64),
    /// the reply that was typed in a notification; `working`: the agent was, and hears of it later
    Answered { text: String, working: bool },
    /// about the session holder from another build
    Holder,
    /// what is shown already ([`optimistic_open`]): refused, it is closed again
    Opened([&'static str; 2]),
}

/// What an action does in this window now.
enum Does {
    Command(Value),
    /// Atlas's session, and its chat's tab whichever was left in front there
    AtlasChat,
    /// back to where the user was in the files (true), or forward
    Go(bool),
    /// ⌘P opens on the symbols of the file on screen
    Symbols,
    /// something of the editor of the file on screen, wherever the keyboard is
    Editor(CodeCommand),
    SaveAll,
    /// closes what is over the window, as Escape does
    Dismiss,
    /// the files whose unsaved text the core kept
    Recovered,
    /// something of git in the IDE panel: `ui.ide_git_ask` says what
    Git(&'static str),
    /// the commits of a file, and one of them
    History(PathBuf),
    /// who wrote the lines shows here, or no more
    Blame(Blames),
    /// the commit that wrote the line at the caret
    ShowCommit,
    /// the file on screen, in the Finder
    Reveal(String),
    /// ...of the page on screen
    Browser(fn(&mut BrowserView, &mut Window, &mut Context<BrowserView>)),
    /// ...of the diff on screen
    Diff(fn(&mut DiffView, &mut Window, &mut Context<DiffView>)),
    /// the terminal's find bar
    TermFind,
    /// the tab the user closed last comes back
    Reopen,
    /// the tab used before this one, in the session on screen
    Recent,
    /// the project's search, by the core's command, for what is selected in the editor
    Search(Value),
    /// the project's search with its Replace row, for what is selected in the editor
    Replace,
    UndoReplace,
    /// the search's next match (1), or the one before (-1): the IDE panel has them
    Hit(i64),
    /// the terminal scrolls by prompts
    Prompts(isize),
    /// the terminal's next match, or the one before
    Match(bool),
    Close,
    Gallery,
    /// the tools of the project on screen, a page of Settings
    ProjectTools,
    InspectUi,
    /// the session holder takes the binary that was just built: a development build's
    RestartHolder,
    /// back to the background core from before the last update: the user is asked first
    PreviousCore,
    /// the view that another machine or a browser took
    TakeBack,
    /// the core, once nothing dials it any more
    ConnectAgain,
    /// the palette, with no core to have its focus on it
    Palette,
    /// something of the Explorer, which draws its own tree: `ui.explorer_ask` says what
    Explorer(&'static str),
    /// the file of the user's that this action is for opens, once the disk said where it is
    UserFile(String),
}

/// The window's state beside what it shows. Its root view, the [`ProtectedHostLayer`] around the
/// [`Shell`], keeps it: they go together.
pub struct DeckhandApp {
    connection: ConnectionState,
    transport: Option<Arc<Transport>>,
    snapshot: CoreSnapshot,
    next_cmd_id: u64,
    /// the window's own commands whose result has not come
    asked: HashMap<String, After>,
    /// how often the user went through the search's results
    search_steps: u64,
    /// how often something was asked of git in the IDE panel
    git_asks: u64,
    /// the core's first state is still to come, and with it whether this is the first run
    first_state: bool,
    /// how often a comment's marker on a page was clicked
    comment_asks: u64,
    /// where the file is whose commits are asked for
    placing: Option<(u64, Task<()>)>,
    /// their `type`, and when each was sent, until the core's first answer
    sent: HashMap<String, (String, Instant)>,
    /// in-flight `close_tab` commands by message id, so a refusal cancels the pending reopen entry
    closing_cmds: HashMap<String, u64>,
    /// the sessions the user starts, by the command's message id: with which agent
    starting: HashMap<String, Harness>,
    /// the commands the core still works on: their message ids by its own numbers
    running: HashMap<u64, String>,
    launch: Launch,
    /// `transport` as the surfaces have it, and window.facts
    pub link: Rc<CoreLink>,
    window: AnyWindowHandle,
    shell: Entity<Shell>,
    layer: WeakEntity<ProtectedHostLayer>,
    inspect: Entity<InspectUi>,
    host: Rc<Host>,
    /// None: a picture's window (`deckhand shot`), which runs no tab
    pub surfaces: Option<Entity<Surfaces>>,
    places: Option<Rc<Places>>,
    /// the tab that got the keyboard last because the core said so
    focused: u64,
    /// the order of ⌃Tab, and the way through it while ⌃ is held
    recent: RecentTabs,
    /// ⌃ is held: its list comes once this is over
    holding: Option<Task<()>>,
    /// that list is on screen, as `ui.tab_switcher`
    listing: bool,
    /// how the user wants the editors
    editor_file: EditorFile,
    /// the last of what is done with it, one after another
    editor_work: Option<Task<()>>,
    /// The window closes when `editor_work` is over.
    closing: bool,
    /// hears of it when another program writes it, at these places
    editor_watch: Option<(Vec<PathBuf>, FileWatch)>,
    /// the core's `pending_confirmations`, whole: the prompts show them, an approval sends them back
    parked: Vec<Value>,
    /// whose script each of them is for, by its id, once a result said it. They outlive the link: the same
    /// core has the same ones parked when it is back
    askers: HashMap<u64, Origin>,
    /// the mods' versions that were answered here, by mod: not asked about again
    reviewed: HashMap<String, String>,
    /// the mods asked about now
    reviewing: HashSet<String>,
    /// of them, those the user wants on again: they are not asked about without that
    wanted: HashSet<String>,
    /// what a mod asks the user, and the request that was answered here
    mod_prompt: Option<ModPrompt>,
    replied: u64,
    /// the notifications that were clicked, or replied to, before the core said what there is
    notices: Vec<(About, Option<String>)>,
    /// they are given up if State does not come
    notices_end: Option<Task<()>>,
    /// this link's core said what there is: in its views, and in State
    told: [bool; 2],
    /// the previous core was offered since the last one that ran, whatever came of it
    offered_previous: bool,
    /// the notification to follow, once the user let go of what is typed in a dialog
    going: Option<About>,
    /// the session holder from another build that the core asks about, and the one (its pid) that was
    /// answered here, unless the core did not take that
    other_holder: Option<CoreQuestion>,
    holder_answered: i64,
    /// the core can upgrade the session holder in place to the one that was just built
    holder_restart: bool,
    system_light: bool,
    /// it came to the front, and the user has not seen yet what is there
    arriving: bool,
    /// the Dock's badge, the window's title and its frame's look now
    badge: usize,
    title: String,
    worn: Appearance,
    /// the menu bar is this window's
    menus: bool,
    /// the project's on screen, as they were looked up last
    files: ProjectFiles,
    /// How often files of this Mac came or went, and how often git's own folder changed: `ui.files_touched` and
    /// `ui.git_touched`, at which the IDE panel reads them again.
    touched: [u64; 2],
    /// what moved and is not said yet
    moved: Moved,
    /// says it; and whether that is for what was done in Deckhand
    moved_soon: Option<(bool, gpui_kit::Task<()>)>,
    /// Counts the times `files` were looked up: only the last one's answer is taken.
    files_gen: u64,
    /// How often the Explorer was asked for something, so that the same again is another.
    explorer_asks: u64,
    data_dir: Option<PathBuf>,
    user_files: UserFiles,
    /// the user said yes to closing
    leaving: bool,
    /// the confirmation the user approved last
    approved: u64,
    /// How often the core asked something of the job's form, so that the same again is another.
    sheet_asks: u64,
    quit_requested: bool,
    machine: Machine,
    /// the core process last connected to (hello's `core`), and its pid
    core_id: String,
    core_pid: i32,
    /// begins another link, once the last one is over
    #[cfg(unix)]
    dials: Option<Dials>,
    #[cfg(all(feature = "test-hooks", unix))]
    pub script: crate::script_host::Script,
}

#[cfg(unix)]
type Dials = Rc<dyn Fn(DialHow, &mut App)>;

/// The form of a job that is open now.
struct JobForm {
    /// a new job's, over everything
    dialog: bool,
    /// something in it would be lost
    unsaved: bool,
    /// the user said yes to that, for the quit or the update that is on its way
    given_up: bool,
}

/// What the window adds to the panel's word when the user gives a draft up. The panel says its own again
/// with the next change of the form, and that takes it back.
const GIVEN_UP: &str = ", given up";

/// Why the window has to go when the core does (src/coremain/serve.odin).
const CORE_QUIT: &str = "Deckhand's background core quit";

/// Whether a command ends the core, and the window with it.
fn ends_core(command: &Value) -> bool {
    matches!(command["type"].as_str(), Some("quit" | "update_install"))
}

/// Whose a new job is, as its form has it: the folder of a project, by that or by its name, or one of the
/// owners that are none. "" is whichever the form offers.
fn job_owner(said: &str, projects: &[Value]) -> Result<String, String> {
    let known = said.to_lowercase();
    if ["", "none", "atlas", "chats"].contains(&known.as_str()) {
        return Ok(known);
    }
    let home = |path: &str| path.strip_prefix("~/").and_then(|rest| Some(std::env::home_dir()?.join(rest).to_string_lossy().into_owned())).unwrap_or_else(|| path.into());
    let is = |one: &&Value| {
        let cwd = one["cwd"].as_str().unwrap_or_default();
        let folder = cwd.rsplit('/').next().unwrap_or_default();
        let named = [folder, one["name"].as_str().unwrap_or_default(), one["label"].as_str().unwrap_or_default()].iter().any(|name| name.to_lowercase() == known);
        one["machine"].as_u64().unwrap_or(0) == 0 && one["group"] != "chats" && one["listed"] != false && !cwd.is_empty() && (named || home(cwd) == home(said))
    };
    match projects.iter().filter(is).collect::<Vec<_>>().as_slice() {
        [one] => Ok(one["cwd"].as_str().unwrap_or_default().into()),
        [] => Err(format!("for_project: {said} is none of your projects (a project's folder or name, or atlas, chats, none)")),
        _ => Err(format!("for_project: several projects are named {said} (use the folder)")),
    }
}

/// What this window does of what the core asks (window.request). Everything else has
/// deckhand_wire's answer, a window's that did nothing.
struct Asks<'a, 'b> {
    app: &'a mut DeckhandApp,
    cx: &'a mut Context<'b, DeckhandApp>,
}

impl WindowHost for Asks<'_, '_> {
    fn clipboard_set(&mut self, text: &str) {
        self.app.machine.clipboard_set(text, self.cx);
    }

    fn clipboard_secret(&mut self, text: &str) -> Option<i64> {
        self.app.machine.clipboard_secret(text, self.cx)
    }

    fn clipboard_clear_if(&mut self, count: i64) {
        self.app.machine.clipboard_clear_if(count);
    }

    fn open_url(&mut self, url: &str) -> bool {
        self.app.machine.open_url(url, self.cx)
    }

    fn reveal(&mut self, path: &str) {
        if !self.app.machine.reveal(path, self.cx) {
            self.app.toast(Tone::Danger, format!("{path} is not there"), self.cx);
        }
    }

    fn set_appearance(&mut self, mode: Appearance) {
        self.app.wear(mode, self.cx);
    }

    fn setup_sheet(&mut self, op: SetupSheetOp, path: &str, text: &str) {
        match op {
            SetupSheetOp::Begin => {
                if !path.is_empty() {
                    self.app.set_ui("welcome_folder", json!({ "path": path, "why": text }), self.cx);
                }
                self.app.set_ui("welcome_open", true.into(), self.cx);
            }
            SetupSheetOp::Failed => self.app.toast(Tone::Danger, text.to_owned(), self.cx),
            // the welcome says no error, and shows the harnesses as the core has them
            SetupSheetOp::ClearError | SetupSheetOp::DetectAgain => {}
        }
    }

    fn notify(&mut self, title: &str, body: &str, meta: &NotifyMeta) {
        let active = self.app.link.facts().active;
        let conversation = self.app.conversation(meta.tab_id, self.cx);
        self.app.machine.notify(title, body, meta, &conversation, active, self.cx);
    }

    fn job_sheet(&mut self, ask: &Value, _: &Value) -> (WireResult, bool) {
        match self.app.job_sheet(ask, self.cx) {
            Ok(()) => (WireResult { ok: true, ..Default::default() }, true),
            Err(error) => (WireResult { error, ..Default::default() }, false),
        }
    }

    /// A quit or an update that the user did not ask for in this window ([`DeckhandApp::asks_first`]).
    fn job_sheet_holds_quit(&mut self) -> bool {
        let form = self.app.job_form(self.cx);
        let holds = form.unsaved && !form.given_up;
        if holds {
            self.app.toast(Tone::Danger, "The job you are writing is not saved. Save or discard it before quitting.", self.cx);
        }
        holds
    }

    fn quit(&mut self, why: &str) {
        if TEST_HOOKS {
            eprintln!("deckhand: core asked the window to quit: {why}");
        }
        // (the core did not hear of a draft when another window took its place: its text can still be
        // copied, and that it was given up was for the core's own quit, not for this)
        let form = self.app.job_form(self.cx);
        let draft = form.unsaved && !(form.given_up && why == CORE_QUIT);
        self.app.quit_requested = !draft;
        if draft {
            self.app.on_disconnected(why.into(), self.cx);
            self.app.in_window(self.cx, |app, window, cx| _ = app.may_close(window, cx));
        }
    }

    fn files_deleted(&mut self, _under: &str) {
        self.app.files_moved(Moved { files: true, git: false }, true, self.cx);
    }

    /// `git_done`: the core did what the user asked of git there. (That one's folder may be watched by nobody.)
    fn path_changed(&mut self, _path: &str, git_done: bool) {
        self.app.files_moved(Moved { files: true, git: git_done }, true, self.cx);
    }

    fn sound(&mut self, name: &str) {
        self.app.machine.sound(name);
    }
}

impl DeckhandApp {
    /// Makes the window's content: the app, and the root view that keeps it. An error is one of the
    /// app's own UI files.
    fn open(launch: Launch, setup: Setup, window: &mut Window, cx: &mut App) -> anyhow::Result<(Entity<Self>, Entity<ProtectedHostLayer>)> {
        let link = Rc::new(CoreLink::default());
        link.set_facts(|f| *f = window_facts(window, cx));
        let host = Rc::new(Host::new(link.clone()));
        let shell = Shell::open(setup.shell, host.clone(), window, cx)?;
        let layer = cx.new(|cx| ProtectedHostLayer::new(shell.clone(), window, cx));
        let inspect = cx.new(|cx| InspectUi::new(shell.clone(), layer.downgrade(), window, cx));
        layer.update(cx, |layer, cx| layer.set_inspect(inspect.clone(), cx));
        let app = cx.new(|cx| {
            cx.observe_window_activation(window, |this: &mut Self, window, cx| {
                this.window_changed(window, cx);
                this.system_appearance(cx);
                this.look_up_files(cx); // another program may have made one
                if window.is_window_active() {
                    this.read_editor_file(cx);
                    this.surfaces.iter().for_each(|surfaces| surfaces.update(cx, |s, cx| s.read_rules(cx)));
                }
                this.follow_motion(cx);
            })
            .detach();
            cx.observe_window_bounds(window, Self::window_changed).detach(); // its size and its scale
            cx.observe_window_display(window, Self::window_changed).detach(); // another screen, or its rate
            cx.observe_window_visibility(window, |this, _, window, cx| this.window_changed(window, cx)).detach();
            cx.observe_window_appearance(window, |this, _, cx| this.system_appearance(cx)).detach();
            cx.subscribe_in(&layer, window, |this: &mut Self, _, event, window, cx| match event {
                ProtectedEvent::Answered(answer) => this.answered(answer, window, cx),
                ProtectedEvent::EmergencyReset => this.reset_to_shipped(cx),
                ProtectedEvent::Held(modifiers) => this.modifiers_changed(*modifiers, window, cx),
            })
            .detach();
            cx.observe_in(&layer, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            let overlays = shell.read(cx).overlays().clone();
            cx.observe_in(&overlays, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.observe_in(&shell, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.observe_in(&inspect, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.subscribe(&inspect, |this: &mut Self, _, event, cx| match event {
                InspectEvent::Send { command, ticket } => this.command(command, ticket.map_or(After::Nothing, After::Inspect), cx),
                InspectEvent::Say(tone, text) => this.toast(*tone, text.clone(), cx),
            })
            .detach();
            cx.subscribe(&shell, |this, shell, event, cx| match event {
                ShellEvent::KeysChanged if this.menus => {
                    let keys = shell.read(cx).keys().clone();
                    menubar::rebind(cx, |action| keys.shortcut(action));
                }
                ShellEvent::KeysChanged => {}
                ShellEvent::OriginsChanged => {
                    let labels = shell.read(cx).origin_labels().into_iter().map(|(origin, panel)| OriginLabel { origin: origin_of(origin), panel }).collect();
                    let _ = this.layer.update(cx, |layer, cx| layer.set_origin_labels(labels, cx));
                }
                ShellEvent::Dropped(paths) => {
                    for path in paths {
                        this.command(&json!({ "type": "open_workspace", "path": path.to_string_lossy() }), After::Nothing, cx);
                    }
                }
                ShellEvent::WorkResized => this.tell_panes(cx),
                ShellEvent::UiChanged => {
                    let open = this.job_form(cx).dialog;
                    this.link.set_facts(|f| f.job_sheet_open = open);
                }
                ShellEvent::ScriptFailed(why) => {
                    eprintln!("Deckhand: {}: {}", why.name.as_deref().unwrap_or("a panel"), why.message);
                    // (its draft may be there still, but nobody knows of its dialog, which holds the keyboard)
                    if why.name.as_deref() == Some("jobs") {
                        this.change_job_form(|was| was.replacen("new", "edit", 1), cx);
                    }
                }
            })
            .detach();
            Self {
                connection: ConnectionState::Connecting("Connecting to Deckhand's background core…".into()),
                transport: None,
                snapshot: CoreSnapshot::default(),
                next_cmd_id: 1,
                asked: HashMap::new(),
                search_steps: 0,
                sent: HashMap::new(),
                closing_cmds: HashMap::new(),
                starting: HashMap::new(),
                running: HashMap::new(),
                launch,
                link,
                window: window.window_handle(),
                shell: shell.clone(),
                layer: layer.downgrade(),
                inspect: inspect.clone(),
                host: host.clone(),
                surfaces: None,
                places: None,
                focused: 0,
                recent: RecentTabs::default(),
                holding: None,
                listing: false,
                editor_file: EditorFile::open(setup.data_dir.as_deref()),
                editor_work: None,
                closing: false,
                editor_watch: None,
                parked: Vec::new(),
                askers: HashMap::new(),
                reviewed: HashMap::new(),
                reviewing: HashSet::new(),
                wanted: HashSet::new(),
                mod_prompt: None,
                replied: 0,
                system_light: is_light(cx),
                arriving: false,
                badge: 0,
                title: String::new(),
                worn: Appearance::System,
                notices: Vec::new(),
                notices_end: None,
                told: [false; 2],
                offered_previous: false,
                going: None,
                other_holder: None,
                holder_answered: 0,
                holder_restart: false,
                menus: false,
                files: ProjectFiles::default(),
                files_gen: 0,
                touched: [0; 2],
                moved: Moved::default(),
                moved_soon: None,
                explorer_asks: 0,
                git_asks: 0,
                first_state: {
                    let env = Env::process(TEST_HOOKS);
                    !env.autotest() || env.hook(Hook::FirstRun) == "1"
                },
                comment_asks: 0,
                placing: None,
                user_files: UserFiles::new(&Env::process(TEST_HOOKS), setup.data_dir.clone().unwrap_or_default()),
                data_dir: setup.data_dir,
                leaving: false,
                approved: 0,
                sheet_asks: 0,
                quit_requested: false,
                machine: Machine::new(true),
                core_id: String::new(),
                core_pid: 0,
                #[cfg(unix)]
                dials: None,
                #[cfg(all(feature = "test-hooks", unix))]
                script: Default::default(),
            }
        });
        host.set_app(app.downgrade());
        app.update(cx, |app, cx| {
            app.follow_editor_file(cx);
            // its minute on the clipboard would end with nobody there to clear it: closing the last window lets the
            // app go before the quit, and a quit does not
            cx.on_release(|app, _| app.machine.forget_secret()).detach();
            cx.on_app_quit(|app, _| {
                app.machine.forget_secret();
                async {}
            })
            .detach();
        });
        let (keys, own) = (app.downgrade(), window.window_handle());
        // (what has the keyboard would take ⌃Tab too: a page, a terminal, an app)
        deckhand_kit::hear_keys_first(move |event, window, cx| window.window_handle() == own && keys.update(cx, |app, cx| app.take_key(event, cx)).unwrap_or(false), cx);
        let closing = app.downgrade();
        window.on_window_should_close(cx, move |window, cx| closing.update(cx, |this, cx| this.has_written(window, cx) && this.may_close(window, cx)).unwrap_or(true));

        #[cfg(all(feature = "test-hooks", unix))]
        {
            let frames = app.read(cx).script.frames.clone();
            layer.update(cx, |layer, _| layer.after_draw(move |_, _| frames.set(frames.get() + 1)));
        }
        let kept = app.clone();
        cx.observe_release(&layer, move |_, _| drop(kept)).detach();
        Ok((app, layer))
    }

    /// Still on its way to the core's first state.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn is_starting(&self) -> bool {
        match self.connection {
            ConnectionState::Connecting(_) => true,
            ConnectionState::Connected(_) => self.snapshot.fulls == 0,
            _ => false,
        }
    }

    #[cfg(all(feature = "test-hooks", unix))]
    pub fn is_linked(&self) -> bool {
        self.transport.is_some()
    }

    pub fn machine(&mut self) -> &mut Machine {
        &mut self.machine
    }

    pub fn host(&self) -> &Host {
        &self.host
    }

    pub fn shell(&self) -> &Entity<Shell> {
        &self.shell
    }

    /// From now on the window shows its tabs.
    fn start_surfaces(&mut self, options: SurfacesOptions, window: &mut Window, cx: &mut Context<Self>) {
        let surfaces = cx.new(|cx| Surfaces::new(self.link.clone(), options, cx));
        cx.observe_in(&surfaces, window, |this, _, window, cx| {
            let tab = this.active_tab(cx);
            this.placing.take_if(|(of, _)| *of != tab); // the user went on
            this.follow_focus(window, cx);
            this.follow_recent(window, cx);
            this.update_menus(cx);
            this.tell_panes(cx);
        })
        .detach();
        cx.subscribe(&surfaces, |this, _, event, cx| match event {
            SurfacesEvent::Placed => this.tell_panes(cx),
            SurfacesEvent::Toast(text) => this.toast(Tone::Danger, text.clone(), cx),
            SurfacesEvent::Run(id) => this.run_action(deckhand_kit::action(id).expect("it is in ACTIONS"), None, cx),
            SurfacesEvent::Moved(moved) => this.files_moved(*moved, false, cx),
            SurfacesEvent::Install(run) => this.set_ui("harness_run", run.as_ui(), cx),
            SurfacesEvent::Commit { path, commit } => this.show_history(path.clone(), Some(commit.clone()), cx),
            SurfacesEvent::OpenModPane { mod_id, pane, session } => this.open_mod_pane(mod_id, pane, *session, cx),
            SurfacesEvent::OpenUrl(url) => _ = this.machine.open_url(url, cx),
            SurfacesEvent::OpenFile(path) => this.machine.open_file(path, cx),
            SurfacesEvent::Reveal(path) => _ = this.machine.reveal(&path.to_string_lossy(), cx),
            // it is edited in the session's list (work/notices.js), which goes to its tab first
            SurfacesEvent::EditComment { tab_id, comment_id } => {
                this.comment_asks += 1;
                this.set_ui("comment_ask", json!({ "tab_id": tab_id, "comment_id": comment_id, "n": this.comment_asks }), cx);
            }
        })
        .detach();
        let places = Rc::new(Places::new(surfaces.clone(), window.is_visible()));
        self.host.set_places(places.clone());
        self.inspect.update(cx, |inspect, cx| inspect.set_surfaces(surfaces.clone(), cx));
        (self.surfaces, self.places) = (Some(surfaces), Some(places));
    }

    /// The menu bar and the shortcuts are this window's from now on.
    fn start_menus(&mut self, cx: &mut Context<Self>) {
        let (keys, this) = (self.shell.read(cx).keys().clone(), cx.weak_entity());
        menubar::install(
            cx,
            |action| keys.shortcut(action),
            move |command, cx| {
                let this = this.clone();
                cx.defer(move |cx| drop(this.update(cx, |this, cx| this.run_menu(command, cx))));
            },
        );
        self.menus = true;
        self.update_menus(cx);
    }

    /// Runs `f` with the window once whatever runs now is done: it may be in the middle of an update.
    fn in_window(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut Self, &mut Window, &mut Context<Self>) + 'static) {
        let (this, window) = (cx.weak_entity(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| this.update(cx, |this, cx| f(this, window, cx)));
        });
    }

    fn toast(&self, tone: Tone, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let text = text.into();
        self.in_window(cx, move |_, window, cx| Toast::new(tone, text).show(window, cx));
    }

    fn set_ui(&self, field: &str, value: Value, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter([(field.into(), value)]), cx));
    }

    /// Files of this Mac moved: what the window read itself is read again, once for many. `ours`: it was done in
    /// Deckhand and shows at once. What others do is said when they are done: a build or a checkout makes
    /// thousands of files.
    fn files_moved(&mut self, moved: Moved, ours: bool, cx: &mut Context<Self>) {
        self.moved |= moved;
        if matches!(self.moved_soon, Some((true, _))) {
            return;
        }
        let soon = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(if ours { OURS_FOR } else { OTHERS_FOR }).await;
            drop(this.update(cx, |this, cx| {
                this.moved_soon = None;
                let Moved { files, git } = std::mem::take(&mut this.moved);
                for (name, moved, times) in [("files_touched", files, 0), ("git_touched", git, 1)] {
                    if moved {
                        this.touched[times] += 1;
                        this.set_ui(name, this.touched[times].into(), cx);
                    }
                }
            }));
        });
        self.moved_soon = Some((ours, soon));
    }

    /// From now on the core's requests reach this Mac; `quiet`: for a scene script, which only hears of them.
    fn start_machine(&mut self, quiet: bool, cx: &mut Context<Self>) {
        self.machine = Machine::new(quiet);
        self.follow_motion(cx);
        if !quiet {
            let this = cx.weak_entity();
            cx.set_app_identity(os::APP_ID, "Deckhand"); // (Linux and Windows show no notification without one)
            cx.on_system_notification_response(move |response, cx| drop(this.update(cx, |this, cx| this.notice_answered(&response, cx))));
        }
    }

    /// The system's wish for less motion, which can change only while another program has the keyboard.
    fn follow_motion(&self, cx: &mut App) {
        let still = self.machine.reduces_motion();
        deckhand_kit::set_preferences(|p| p.system_reduces_motion = still, cx);
    }

    /// The user clicked a notification, or wrote a reply in it.
    fn notice_answered(&mut self, response: &SystemNotificationResponse, cx: &mut Context<Self>) {
        let reply = response.typed().map(|(_, text)| text.to_owned());
        if reply.is_none() {
            cx.activate(true);
        }
        match (About::of_tag(&response.tag), reply) {
            (Some(about), reply) => self.notices.push((about, reply)),
            (None, Some(text)) => self.reply_failed(text, "it is not known what this notification was about. Answer in Deckhand", cx),
            (None, None) => {}
        }
        self.follow_notices(cx);
    }

    fn conversation(&self, tab: u64, cx: &App) -> String {
        self.surfaces.as_ref().map(|s| s.read(cx).conversation(tab).to_owned()).unwrap_or_default()
    }

    /// Does what the notifications ask for, once this core said what there is: a click may have started
    /// Deckhand. Of another core's, the numbers may be another session's by now: nothing is done. Nor is it
    /// for a conversation that its tab left.
    fn follow_notices(&mut self, cx: &mut Context<Self>) {
        let over = matches!(self.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_));
        if !over && (self.transport.is_none() || self.told != [true; 2]) {
            if self.told[0] && !self.notices.is_empty() && self.notices_end.is_none() {
                self.notices_end = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(STATE_WAIT).await;
                    let _ = this.update(cx, |this, cx| {
                        this.notices_end = None;
                        // (a click has done its part: Deckhand is in front)
                        for text in std::mem::take(&mut this.notices).into_iter().filter_map(|(_, reply)| reply) {
                            this.reply_failed(text, "the background core did not say which conversation is in that tab. Answer in Deckhand", cx);
                        }
                    });
                }));
            }
            return;
        }
        self.notices_end = None;
        for (about, reply) in std::mem::take(&mut self.notices) {
            let known = !over && !about.core.is_empty() && about.core == self.core_id;
            let now = self.conversation(about.tab, cx);
            let left = ![&about.conversation, &now].iter().any(|one| one.is_empty()) && now != about.conversation;
            match reply {
                Some(text) if over => self.reply_failed(text, NO_CORE, cx),
                Some(text) if !known => self.reply_failed(text, "Deckhand's background core is not the one that asked. Answer in Deckhand", cx),
                Some(text) => self.reply_to_notice(&about, text, cx),
                None if known && !left => self.in_window(cx, |this, window, cx| this.leave_for(about, window, cx)),
                None => {}
            }
        }
    }

    /// The reply did not arrive: that is said also to who does not look at the window, and the text is there
    /// to be copied.
    fn reply_failed(&mut self, text: String, why: &str, cx: &mut Context<Self>) {
        self.machine.notify("Reply not sent", why, &NotifyMeta::default(), "", self.link.facts().active, cx);
        let (said, this) = (format!("Reply not sent: {why}"), cx.weak_entity());
        self.in_window(cx, move |_, window, cx| {
            let copy = move |_: &mut Window, cx: &mut App| drop(this.update(cx, |this, cx| this.machine.clipboard_set(&text, cx)));
            Toast::new(Tone::Danger, said).action("Copy Reply", copy).show(window, cx);
        });
    }

    /// To what a notification is about, once nothing that is typed is lost by it.
    fn leave_for(&mut self, about: About, window: &mut Window, cx: &mut Context<Self>) {
        let (job, shell) = (self.job_form(cx), self.shell.read(cx));
        let overlays = shell.overlays().clone();
        let first = overlays.read(cx).stack().layers().first().copied();
        for (what, typed) in [
            ("comment", self.inspect.read(cx).is_composing()),
            ("job", job.unsaved && !job.dialog && shell.canvas_page_open()),
            ("edit", first.is_some_and(|layer| layer.dirty && layer.kind == OverlayKind::InlineEdit)), // (closing it asks nothing)
        ] {
            if typed {
                return self.toast(Tone::Info, format!("Save or discard your {what} first"), cx);
            }
        }
        let asks = first.is_some_and(|first| matches!(overlays.update(cx, |overlays, cx| overlays.request_close(first.id, window, cx)), EscapeOutcome::ConfirmDiscard(_)));
        if asks { self.going = Some(about) } else { self.go_to_notice(&about, cx) }
    }

    /// To what a notification is about: the session, though its tab closed since.
    fn go_to_notice(&mut self, about: &About, cx: &mut Context<Self>) {
        let views = self.shell.read(cx).views();
        let [sessions, tabs, navigation] = ["sessions", "tabs", "navigation"].map(|name| views.get(name));
        let row = sessions.as_ref().and_then(|view| rows(view, "open").find(|row| row["id"] == about.session));
        let mut commands = match row.filter(|_| about.session != 0) {
            Some(row) if row["home"] == true => return,
            Some(row) => {
                let needs = row["attention_tier"] == "needs_you";
                let own = || tabs.iter().flat_map(|view| rows(view, "items")).filter(|tab| tab["session"] == about.session);
                let waits = |tab: &&Value| needs && (tab["waiting"] == true || tab["question"] == true || tab["agent"] == "error");
                let tab = own().find(|tab| tab["id"] == about.tab).or_else(|| own().find(waits)).map(|tab| json!({ "type": "focus_tab", "tab_id": tab["id"] }));
                // (one whose agent exited starts again, unless it waits for the user)
                let to = json!({ "type": "focus_session", "session": about.session, "reopen": !needs });
                [Some(to), tab, Some(json!({ "type": "notifications_mark_read", "session": about.session }))].into_iter().flatten().collect()
            }
            None if about.kind == "job" => vec![json!({ "type": "set_left_tab", "tab": "all_jobs" })], // (it may be another project's)
            None if about.kind == "atlas" => vec![],                                                   // (a page of the window's, below)
            None if about.session != 0 => return self.toast(Tone::Danger, "That session is closed", cx),
            None => return,
        };
        // the pages that are over the work go
        if navigation.is_some_and(|view| view.value["focus_widget"].as_str().is_some_and(|widget| !widget.is_empty())) {
            commands.insert(0, json!({ "type": "set_focus", "widget": "" }));
        }
        let pages = ["settings_open", "jobs_open", "mods_open", "atlas_open"].map(|page| (page.to_owned(), false.into()));
        let mut ui = serde_json::Map::from_iter(pages);
        if about.session == 0 && about.kind == "atlas" {
            ui.extend([("atlas_open".into(), true.into()), ("atlas_tab".into(), "inbox".into())]);
        }
        self.shell.update(cx, |shell, cx| shell.set_ui(ui, cx));
        for command in commands {
            self.command(&command, After::Nothing, cx);
        }
    }

    /// Answers the question a notification was about, if it is still the one that was shown
    /// (3968ede7's src/notifications.odin).
    fn reply_to_notice(&mut self, about: &About, text: String, cx: &mut Context<Self>) {
        if text.trim().is_empty() {
            return;
        }
        match self.reply_of(about, &text, cx) {
            Ok((command, working)) => self.command(&command, After::Answered { text, working }, cx),
            Err(why) => self.reply_failed(text, why, cx),
        }
    }

    /// The command that answers it, and whether the agent is at work: it hears of it when its turn ends.
    fn reply_of(&self, about: &About, text: &str, cx: &App) -> Result<(Value, bool), &'static str> {
        if text.len() > ANSWER_MAX {
            return Err("it is too long (4096 bytes at most). Answer in Deckhand");
        }
        let views = self.shell.read(cx).views();
        let [sessions, tabs, agents] = ["sessions", "tabs", "agents"].map(|name| views.get(name));
        let session = sessions.iter().flat_map(|view| rows(view, "open")).find(|row| row["id"] == about.session).ok_or("that session is closed")?;
        if session["machine"] != 0 {
            return Err("that session is on another machine. Answer in Deckhand");
        }
        let tab = tabs.iter().flat_map(|view| rows(view, "items")).find(|tab| tab["session"] == about.session && tab["id"] == about.tab).ok_or("that tab is closed")?;
        if tab["status"] != "running" {
            return Err("that tab exited");
        }
        if about.conversation.is_empty() || about.conversation != self.conversation(about.tab, cx) {
            return Err("another conversation is in that tab now. Answer in Deckhand");
        }
        let agent = agents.iter().flat_map(|view| rows(view, "items")).find(|row| row["session"] == about.session && row["tab"] == about.tab);
        let items = agent.and_then(|row| row["action_items"].as_array()).into_iter().flatten();
        let item = items.into_iter().find(|item| item["id"] == about.item.as_str()).ok_or("this question is no longer open")?;
        if item["status"] != "open" {
            return Err("this question was already answered");
        }
        if item["mode"] != "open" && item["free_text"] != true {
            return Err("this question wants one of its options chosen. Answer in Deckhand");
        }
        // (a question without a number is its first)
        if item["rev"].as_u64().unwrap_or(0).max(1) != about.rev || !about.asks(item["title"].as_str().unwrap_or_default()) {
            return Err("the agent changed this question. Look at it in Deckhand and answer again");
        }
        let command = json!({ "type": "action_item_answer", "tab_id": about.tab, "item_id": about.item, "text": text, "rev": about.rev });
        Ok((command, tab["agent"] == "working"))
    }

    // ---- the editor's settings ----

    /// The file is as it was read: the editors and the panels get it, and the user hears what is wrong with it.
    fn follow_editor_file(&mut self, cx: &mut Context<Self>) {
        if EditorSettings::of(cx) != self.editor_file.settings() {
            cx.set_global(self.editor_file.settings().clone());
        }
        self.set_ui("editor", self.editor_file.view().into(), cx);
        if self.editor_watch.as_ref().is_some_and(|(places, _)| *places != self.editor_file.places()) {
            self.watch_editor_file(cx);
        }
        if !self.editor_file.problem().is_empty() {
            self.toast(Tone::Warning, self.editor_file.problem().to_owned(), cx);
        }
    }

    fn read_editor_file(&mut self, cx: &mut Context<Self>) {
        self.at_editor_file(None, |_, _, _| (), cx);
    }

    /// The user's own press asks for it: [`deckhand_shell::SET_EDITOR`] with the settings that change. `over` hears
    /// whether they are in the file: until then nothing goes by them, and nobody is shown them.
    pub fn set_editor(&mut self, command: &Value, over: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        let mut changes = command.as_object().cloned().unwrap_or_default();
        changes.remove("type");
        self.at_editor_file(Some(changes), over, cx);
    }

    /// Makes the changes in the file, or reads it again (`None`), after what was asked for before, and not on the
    /// window's thread.
    fn at_editor_file(&mut self, changes: Option<serde_json::Map<String, Value>>, over: impl FnOnce(&mut Self, Result<(), String>, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        let before = self.editor_work.take();
        self.editor_work = Some(cx.spawn(async move |this, cx| {
            if let Some(before) = before {
                before.await;
            }
            let Ok(mut file) = this.read_with(cx, |this, _| this.editor_file.clone()) else { return };
            let own = file.clone();
            let held = cx.background_spawn(async move { changes.map(|changes| Ok((own.hold()?, changes))).transpose() }).await;
            // (what has unsaved text is asked last: the user goes on meanwhile)
            let Ok(unsaved) = this.read_with(cx, |this, cx| this.surfaces.as_ref().map(|surfaces| surfaces.read(cx).unsaved_files(cx)).unwrap_or_default()) else { return };
            let work = cx.background_spawn(async move {
                let done = held.and_then(|held| match held {
                    Some(_) if file.is_among(&unsaved) => Err(format!("{} is open with changes that are not saved. Save it first", editor_file::NAME)),
                    Some((held, changes)) => file.change(&held, &changes, || ()),
                    None => {
                        file.read_again();
                        Ok(())
                    }
                });
                (file, done)
            });
            let (file, done) = work.await;
            let _ = this.update(cx, |this, cx| {
                let was = std::mem::replace(&mut this.editor_file, file);
                if this.editor_file != was {
                    this.follow_editor_file(cx);
                }
                over(this, done, cx);
            });
        }));
    }

    /// From now on what another program writes in the file counts at once, also where a link leads.
    fn watch_editor_file(&mut self, cx: &mut Context<Self>) {
        let places = self.editor_file.places();
        let names: Vec<_> = places.iter().filter_map(|place| place.file_name().map(ToOwned::to_owned)).collect();
        let folders = |places: &[PathBuf]| places.iter().filter_map(|place| place.parent().map(Into::into)).collect();
        let mut watch = FileWatch::new(EDITOR_FILE_SETTLES, folders, move |path| names.iter().any(|name| path.file_name() == Some(name)), Self::read_editor_file, cx);
        watch.sync(places.clone());
        self.editor_watch = Some((places, watch));
    }

    // ---- ⌃Tab ----

    /// The user sees the tab that has the keyboard: it is the one used last. One that opens behind it, or
    /// while the window is not in front, is not.
    fn follow_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(surfaces), Some(places)) = (&self.surfaces, &self.places) else { return };
        let surfaces = surfaces.read(cx);
        self.recent.keep(|tab| surfaces.has_tab(tab));
        let looked_at = window.is_window_active() && !surfaces.is_covered();
        let (session, tab) = (surfaces.on_screen().0, surfaces.active_tab());
        if looked_at && tab != 0 && places.has(tab) {
            self.recent.saw(tab);
        }
        match self.recent.walk() {
            Some((own, ..)) if looked_at && own == session => self.list_recent(cx), // (one of them may have closed)
            _ => self.end_walk(cx),
        }
    }

    /// The shortcut of ⌃Tab, while it is one that is held.
    fn held_shortcut(&self, cx: &App) -> Option<Keystroke> {
        recent_tabs::held(&self.shell.read(cx).keys().shortcut(deckhand_kit::action("recent_tab")?)?, cx.platform_info().os)
    }

    /// A key, before anything else hears of it. Whether it was ⌃Tab's: then nothing else does.
    fn take_key(&mut self, event: &KeystrokeEvent, cx: &mut Context<Self>) -> bool {
        let typed = &event.keystroke;
        let walks = self.recent.walk().is_some();
        if !walks && typed.modifiers == Modifiers::default() {
            return false; // (nearly every key)
        }
        let Some(shortcut) = self.held_shortcut(cx) else { return false };
        match recent_tabs::press(&shortcut, typed) {
            Press::Step(back) if walks => self.recent.step(back),
            // (⇧ with it is what it is elsewhere, if that is something)
            Press::Step(true) if deckhand_kit::keys::is_used(event, cx) => return false,
            Press::Step(back) => return self.start_walk(back, cx),
            _ if !walks => return false,
            // it was let go of where this window did not hear of it
            _ if !recent_tabs::is_held(&shortcut, typed.modifiers) => {
                self.end_walk(cx);
                return false;
            }
            Press::Escape => self.end_walk(cx),
            Press::Other => {} // it is nothing here, and must not go to the tab behind the list
        }
        self.list_recent(cx);
        true
    }

    fn start_walk(&mut self, back: bool, cx: &mut Context<Self>) -> bool {
        let Some(surfaces) = self.surfaces.as_ref().map(|surfaces| surfaces.read(cx)) else { return false };
        if surfaces.is_covered() {
            return true; // (the menu's own shortcut would switch the tab behind the dialog)
        }
        let (session, tabs) = surfaces.on_screen();
        if self.recent.begin(session, &tabs, surfaces.active_tab(), back) {
            let held = cx.background_executor().timer(HOLD);
            self.holding = Some(cx.spawn(async move |this, cx| {
                held.await;
                let _ = this.update(cx, |this, cx| {
                    this.listing = true;
                    this.list_recent(cx);
                });
            }));
        }
        true
    }

    /// The list on screen is the walk as it is now.
    fn list_recent(&self, cx: &mut Context<Self>) {
        if let Some((_, tabs, at)) = self.recent.walk().filter(|_| self.listing) {
            self.set_ui("tab_switcher", json!({ "tabs": tabs, "at": at }), cx);
        }
    }

    /// The walk is over, and nothing came of it.
    fn end_walk(&mut self, cx: &mut Context<Self>) {
        self.recent.leave();
        self.holding = None;
        if std::mem::take(&mut self.listing) {
            self.set_ui("tab_switcher", Value::Null, cx);
        }
    }

    fn modifiers_changed(&mut self, held: Modifiers, window: &mut Window, cx: &mut Context<Self>) {
        // (a terminal without the keyboard hears of ⌘ from nobody else)
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.modifiers_changed(held, cx));
        }
        if self.recent.walk().is_some() && self.held_shortcut(cx).is_none_or(|shortcut| !recent_tabs::is_held(&shortcut, held)) {
            self.go_to_recent(window, cx);
        }
    }

    /// ⌃ was let go of: to the tab the walk is at, with the keyboard.
    fn go_to_recent(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = self.recent.choose();
        self.end_walk(cx);
        let now = self.surfaces.as_ref().map_or(0, |surfaces| surfaces.read(cx).active_tab());
        if let Some(tab) = chosen.filter(|tab| *tab != now) {
            self.focus_tab(window, cx); // (from a list, where the keyboard would stay)
            self.act(Does::Command(json!({ "type": "focus_tab", "tab_id": tab })), None, cx);
        }
    }

    // ---- what is on screen ----

    /// A tab the core gives the focus gets the keyboard, once it is on screen and nothing is over it.
    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(surfaces), Some(places)) = (&self.surfaces, &self.places) else { return };
        let tab = surfaces.read(cx).active_tab();
        if tab == self.focused || surfaces.read(cx).is_covered() {
            return;
        }
        if tab == 0 {
            self.focused = 0;
        } else if places.has(tab)
            && let Some(focus) = surfaces.read(cx).focus_handle(tab, cx)
        {
            let before = surfaces.read(cx).focus_handle(std::mem::replace(&mut self.focused, tab), cx);
            // a change or a file is chosen in a list, whose arrow keys go on to the next one
            let in_a_list = deckhand_kit::list_has_focus(window) || surfaces.read(cx).is_changes(tab) && window.focused(cx).is_some_and(|now| before.is_none_or(|tab| !tab.contains(&now, window)));
            if !in_a_list {
                window.focus(&focus, cx);
            }
        }
    }

    /// The tab on screen gets the keyboard, whatever had it.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.surfaces.as_ref().and_then(|surfaces| surfaces.read(cx).focus_handle(self.focused, cx)) {
            window.focus(&focus, cx);
        }
    }

    /// Something came over the panes, or went.
    fn layers_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_usage(cx);
        let shell = self.shell.read(cx);
        let prompting = self.prompting(cx);
        let covered = prompting
            || self.inspect.read(cx).is_composing()
            || !shell.overlays().read(cx).stack().layers().is_empty()
            || shell.select_open(cx)
            || shell.page_open()
            || shell.slot_covers("kit_gallery");
        if let Some(surfaces) = &self.surfaces
            && surfaces.read(cx).is_covered() != covered
        {
            surfaces.update(cx, |s, cx| s.set_covered(covered, cx));
            self.follow_focus(window, cx);
            self.follow_recent(window, cx);
        }
        self.follow_deciding(cx);
        if prompting {
            self.inspect.update(cx, |inspect, cx| inspect.interrupt(cx));
        }
        self.see(cx);
        if self.going.is_some() {
            let stack = self.shell.read(cx).overlays().read(cx).stack();
            let (gone, asked) = (stack.layers().is_empty(), stack.discard_prompt().is_some());
            if let Some(about) = self.going.take_if(|_| !asked).filter(|_| gone) {
                self.go_to_notice(&about, cx); // (else the user keeps editing)
            }
        }
        self.update_menus(cx);
    }

    fn prompting(&self, cx: &App) -> bool {
        self.layer.upgrade().is_some_and(|layer| layer.read(cx).is_active())
    }

    /// Whether text may go is the user's to decide now, or the core is still to do what they said: until that
    /// is over no file is saved by itself. (Whatever the prompt is about: a session, a folder and an agent's
    /// command can have files in them too.)
    fn follow_deciding(&self, cx: &mut Context<Self>) {
        let answered = self.asked.values().any(|after| matches!(after, After::Confirmed(_)));
        let deciding = self.leaving || self.prompting(cx) || answered || !self.closing_cmds.is_empty();
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.set_deciding(deciding, cx));
        }
    }

    fn inspect_open(&self, cx: &App) -> bool {
        self.inspect.read(cx).is_open()
    }

    fn gallery_open(&self, cx: &App) -> bool {
        self.shell.read(cx).state()["ui"]["kit_gallery"] == true
    }

    fn reset_to_shipped(&mut self, cx: &mut Context<Self>) {
        self.shell.update(cx, |shell, cx| {
            shell.set_ui(serde_json::Map::from_iter([("kit_gallery".into(), Value::Null)]), cx);
            shell.reset_to_shipped(cx);
        });
    }

    // ---- actions ----

    /// The user closes a tab, if this is that: by a menu, a key or a panel, but no mod's.
    pub fn note_close(&mut self, id: Option<&str>, by: &deckhand_shell::Origin, command: &Value, cx: &mut Context<Self>) {
        let Some(surfaces) = &self.surfaces else { return };
        if matches!(by, deckhand_shell::Origin::Mod(_)) {
            return;
        }
        if command["type"] == "comments_ask_cancel" {
            self.closing_cmds.clear();
            surfaces.update(cx, |s, _| s.close_cancelled_all());
            return self.follow_deciding(cx);
        }
        if let (Some(tab), true) = (command["tab_id"].as_u64(), command["type"] == "close_tab") {
            if let Some(id) = id {
                self.closing_cmds.insert(id.to_string(), tab);
            }
            surfaces.update(cx, |s, _| s.closing(tab));
            self.follow_deciding(cx);
        }
    }

    /// The user starts a session, if this is that: its agent is the next one's default, once it is there.
    pub fn note_start(&mut self, id: Option<&str>, by: &deckhand_shell::Origin, command: &Value) {
        let harness = match command["type"].as_str() {
            Some("new_chat") => Some(Harness::Pi),
            // (none said: Claude Code)
            Some("new_claude_session") => Harness::from_wire_name(command["harness"].as_str().unwrap_or("claude")),
            _ => return,
        };
        if let (Some(id), Some(harness), false) = (id, harness, matches!(by, deckhand_shell::Origin::Mod(_))) {
            self.starting.insert(id.into(), harness);
        }
    }

    fn run_menu(&mut self, command: MenuCommand, cx: &mut Context<Self>) {
        match command {
            MenuCommand::Run(action) => self.run_action(action, None, cx),
            MenuCommand::EmergencyReset => {
                let _ = self.layer.update(cx, |layer, cx| layer.emergency_reset(cx));
            }
            MenuCommand::About => self.toast(Tone::Info, os::about(os::app_version()), cx),
            MenuCommand::LeaveList => self.in_window(cx, Self::focus_tab),
        }
    }

    /// What the action's menu item, its shortcut and a panel's `run` do. `script`: whose
    /// script runs it. None: the user does, by a menu or a key.
    pub fn run_action(&mut self, action: &'static ActionSpec, script: Option<deckhand_shell::Origin>, cx: &mut Context<Self>) {
        match self.does(action.id, &self.now(cx), cx) {
            Some(does) => self.act(does, script, cx),
            None => self.toast(Tone::Info, format!("“{}” cannot be done here now", action.label), cx),
        }
    }

    fn now(&self, cx: &App) -> Now {
        Now::of(self.shell.read(cx).views(), self.files.clone())
    }

    fn does(&self, id: &str, now: &Now, cx: &App) -> Option<Does> {
        let shown = self.surfaces.as_ref().map(|s| s.read(cx)).and_then(|s| Some((s, s.active_tab(), s.kind(s.active_tab())?)));
        // (also where there is no tab under it)
        let commit = self.surfaces.as_ref().is_some_and(|s| s.read(cx).shows_commit());
        let kind = if commit { Some(SurfaceKind::Diff) } else { shown.as_ref().map(|(_, _, kind)| *kind) };
        let editor = matches!(kind, Some(SurfaceKind::Editor | SurfaceKind::Markdown));
        match id {
            "quit" => return Some(Does::Close),
            "edit_ui" => return Some(Does::Gallery),
            // (its key pressed again puts it away)
            "palette" if self.shell.read(cx).palette_open() => return Some(Does::Dismiss),
            "settings" if self.shell.read(cx).settings_open() => return Some(Does::Dismiss),
            "toggle_agent" if now.view("status")["home_open"] != true => return self.transport.is_some().then_some(Does::AtlasChat),
            "show_tools" => return self.transport.is_some().then_some(Does::ProjectTools),
            "inspect_ui" => return Some(Does::InspectUi),
            "restart_session_holder" => return (self.holder_restart && self.transport.is_some()).then_some(Does::RestartHolder),
            "use_previous_core" => return self.transport.is_some().then_some(Does::PreviousCore),
            "palette" if matches!(self.connection, ConnectionState::ViewedElsewhere(_)) => return Some(Does::Palette),
            "connect_again" => return matches!(self.connection, ConnectionState::Disconnected(_)).then_some(Does::ConnectAgain),
            "take_back" => return matches!(self.connection, ConnectionState::ViewedElsewhere(_)).then_some(Does::TakeBack),
            // (the core's own Files tab, which the drawer does not need, would take the session's place and open the left column)
            "show_files" => return Some(Does::Explorer("focus")),
            "files_reveal_active" => return editor.then_some(Does::Explorer("reveal")),
            "files_collapse_all" | "files_refresh" => return now.project_root().is_some().then_some(Does::Explorer(if id == "files_refresh" { "refresh" } else { "collapse" })),
            id if UserFiles::has(id) => return self.transport.is_some().then(|| Does::UserFile(id.into())),
            "reopen_closed_tab" => return self.surfaces.as_ref()?.read(cx).can_reopen().then_some(Does::Reopen),
            "recent_tab" => {
                let surfaces = self.surfaces.as_ref()?.read(cx);
                return (self.transport.is_some() && !surfaces.is_covered() && surfaces.on_screen().1.len() > 1).then_some(Does::Recent);
            }
            "next_change" if kind == Some(SurfaceKind::Diff) => return Some(Does::Diff(|d, _, cx| d.next_hunk(cx))),
            "prev_change" if kind == Some(SurfaceKind::Diff) => return Some(Does::Diff(|d, _, cx| d.previous_hunk(cx))),
            // (what is staged is unstaged by the first, as in the editor)
            "stage_change" | "revert_change" if kind == Some(SurfaceKind::Diff) => {
                let (surfaces, tab, _) = shown?;
                let (n, does) = if id == "stage_change" { (0, Does::Diff(|d, window, cx| d.act(0, window, cx))) } else { (1, Does::Diff(|d, window, cx| d.act(1, window, cx))) };
                return surfaces.front_diff(tab)?.read(cx).can_act(n).then_some(does);
            }
            "search_project" => return host::command_of(id, now).filter(|_| self.transport.is_some()).map(Does::Search),
            "replace_project" => return self.transport.is_some().then_some(Does::Replace),
            "undo_replace" => return self.host.replace.can_undo().then_some(Does::UndoReplace),
            "search_next" => return Some(Does::Hit(1)),
            "search_prev" => return Some(Does::Hit(-1)),
            "git_branches" | "git_sync" | "git_history" => {
                return Some(Does::Git(match id {
                    "git_branches" => "branches",
                    "git_sync" => "sync",
                    _ => "history",
                }));
            }
            "file_history" => {
                let (surfaces, tab, _) = shown?;
                return surfaces.file_path(tab).map(|path| Does::History(path.into()));
            }
            "toggle_blame" => return Some(Does::Blame(Blames::Line)),
            "toggle_blame_all" => return Some(Does::Blame(Blames::All)),
            "show_commit" => return editor.then_some(Does::ShowCommit),
            "goto_symbol" => return editor.then_some(Does::Symbols),
            "go_back" | "go_forward" => return self.surfaces.as_ref()?.read(cx).can_go(id == "go_back").then(|| Does::Go(id == "go_back")),
            "find_next" | "find_prev" if kind == Some(SurfaceKind::Terminal) => {
                let (surfaces, tab, _) = shown?;
                return surfaces.terminal(tab)?.read(cx).search().map(|_| Does::Match(id == "find_next"));
            }
            "find_next" if kind == Some(SurfaceKind::Browser) => return Some(Does::Browser(|b, window, cx| b.find_again(false, window, cx))),
            "find_prev" if kind == Some(SurfaceKind::Browser) => return Some(Does::Browser(|b, window, cx| b.find_again(true, window, cx))),
            "term_find" => return (kind == Some(SurfaceKind::Terminal)).then_some(Does::TermFind),
            "browser_find" => return (kind == Some(SurfaceKind::Browser)).then_some(Does::Browser(|b, window, cx| b.open_find(window, cx))),
            "term_prev_prompt" | "term_next_prompt" => return (kind == Some(SurfaceKind::Terminal)).then_some(Does::Prompts(if id == "term_prev_prompt" { -1 } else { 1 })),
            "find_in_file" if kind == Some(SurfaceKind::Terminal) => return self.does("term_find", now, cx),
            "find_in_file" if kind == Some(SurfaceKind::Browser) => return self.does("browser_find", now, cx),
            "save_all" => return self.surfaces.as_ref()?.read(cx).unsaved(cx).then_some(Does::SaveAll),
            "recovered_files" => return (!self.surfaces.as_ref()?.read(cx).recoverable(cx).is_empty()).then_some(Does::Recovered),
            "reveal_file" => {
                let file = shown.and_then(|(surfaces, tab, _)| surfaces.file_path(tab).map(str::to_owned));
                return file.or_else(|| Some(now.project_root()?.to_str()?.to_owned())).map(Does::Reveal);
            }
            // (a Markdown tab turns its own over: `host::command_of`)
            "markdown_preview" if kind == Some(SurfaceKind::Editor) => {
                let (surfaces, tab, _) = shown?;
                let path = surfaces.file_path(tab).filter(|path| is_markdown(path) && self.transport.is_some())?;
                return Some(Does::Command(json!({ "type": "markdown_open", "path": path })));
            }
            _ => {}
        }
        if let Some(command) = CodeCommand::of(id) {
            // (a diff has a find of its own)
            let finds = matches!(command, CodeCommand::Find | CodeCommand::FindNext | CodeCommand::FindPrevious) && kind == Some(SurfaceKind::Diff);
            return (editor || finds).then_some(Does::Editor(command));
        }
        // these keys are the page's while a browser tab has the focus
        let id = match (id, kind) {
            ("text_bigger", Some(SurfaceKind::Browser)) => "browser_zoom_in",
            ("text_smaller", Some(SurfaceKind::Browser)) => "browser_zoom_out",
            ("text_reset", Some(SurfaceKind::Browser)) => "browser_zoom_reset",
            (id, _) => id,
        };
        host::command_of(id, now).filter(|_| self.transport.is_some()).map(Does::Command)
    }

    fn act(&mut self, does: Does, script: Option<deckhand_shell::Origin>, cx: &mut Context<Self>) {
        match does {
            // (what a script may not send, it may not have an action send)
            Does::Command(command) => match script.as_ref().and_then(|_| host::refusal(&command)) {
                Some(why) => self.toast(Tone::Danger, why, cx),
                None => {
                    let opened = optimistic_open(&command);
                    if let Some((flag, pending)) = opened {
                        let partial = serde_json::Map::from_iter([(flag.into(), true.into()), (pending.into(), true.into())]);
                        self.shell.update(cx, |shell, cx| shell.set_ui(partial, cx));
                    }
                    let origin = script.unwrap_or(deckhand_shell::Origin::Bundled);
                    if self.asks_first(&origin, &command, cx) {
                        return;
                    }
                    let after = opened.map_or(After::Nothing, |(flag, pending)| After::Opened([flag, pending]));
                    let id = self.command_of(origin.clone(), &command, after, cx);
                    self.note_close(id.as_deref(), &origin, &command, cx);
                    self.note_start(id.as_deref(), &origin, &command);
                }
            },
            Does::AtlasChat => {
                self.command_of(script.unwrap_or(deckhand_shell::Origin::Bundled), &json!({ "type": "set_home", "open": true }), After::AtlasChat, cx);
            }
            Does::Replace => {
                self.search_steps += 1;
                let partial = json!({ "ide_open": true, "ide_tab": "search", "ide_search_text": self.selected_words(&script, cx), "ide_replace_focus": self.search_steps });
                self.shell.update(cx, |shell, cx| shell.set_ui(partial.as_object().cloned().expect("it is one"), cx));
            }
            // (a mod can run no action of the window's: this one writes to files)
            Does::UndoReplace if matches!(script, Some(deckhand_shell::Origin::Mod(_))) => {}
            Does::UndoReplace => {
                let Some(surfaces) = self.surfaces.clone() else { return };
                let this = cx.weak_entity();
                self.host.replace.undo(surfaces, move |outcome, cx| drop(this.update(cx, |this, cx| this.replaced(outcome, cx))), cx);
            }
            Does::Search(command) => {
                let words = self.selected_words(&script, cx);
                self.set_ui("ide_search_text", words.into(), cx);
                self.act(Does::Command(command), script, cx);
            }
            // (counted, so that each press is another one)
            Does::Hit(by) => {
                self.search_steps += 1;
                self.set_ui("ide_search_step", format!("{} {by}", self.search_steps).into(), cx);
            }
            Does::Symbols => {
                let partial = serde_json::Map::from_iter([("quick_open".into(), true.into()), ("quick_open_text".into(), "@".into())]);
                self.shell.update(cx, |shell, cx| shell.set_ui(partial, cx));
            }
            Does::Go(back) => {
                let Some(surfaces) = &self.surfaces else { return };
                match surfaces.update(cx, |s, cx| s.go(back, cx)) {
                    Some(command) => self.act(Does::Command(command), script, cx),
                    None => self.in_tab(cx, |surfaces, tab, window, cx| {
                        if let Some(focus) = surfaces.focus_handle(tab, cx) {
                            window.focus(&focus, cx);
                        }
                    }),
                }
            }
            Does::Editor(command) => self.in_tab(cx, move |surfaces, tab, window, cx| surfaces.in_editor(tab, command, window, cx)),
            Does::SaveAll => self.in_tab(cx, |surfaces, _, window, cx| surfaces.save_all(window, cx)),
            Does::Dismiss => self.in_window(cx, |this, window, cx| {
                let overlays = this.shell.read(cx).overlays().clone();
                overlays.update(cx, |overlays, cx| _ = overlays.escape(window, cx));
            }),
            Does::Recovered => self.open_recovered(cx),
            Does::Git(what) => {
                self.ask_no_history(cx);
                self.ask_git(json!({ "what": what }), cx);
            }
            Does::History(path) => self.show_history(path, None, cx),
            Does::Blame(blames) => {
                if let Some(surfaces) = &self.surfaces {
                    surfaces.update(cx, |s, cx| s.toggle_blame(blames, cx));
                }
                self.update_menus(cx);
            }
            Does::ShowCommit => {
                self.ask_no_history(cx);
                self.in_tab(cx, |surfaces, tab, _, cx| surfaces.show_commit(tab, cx));
            }
            Does::Reveal(path) => {
                if !self.machine.reveal(&path, cx) {
                    self.toast(Tone::Danger, format!("There is no {path}"), cx);
                }
            }
            Does::Browser(act) => self.in_tab(cx, move |surfaces, tab, window, cx| {
                if let Some(browser) = surfaces.mount_browser_tab(tab, cx) {
                    browser.update(cx, |b, cx| act(b, window, cx));
                }
            }),
            Does::Diff(act) => self.in_tab(cx, move |surfaces, tab, window, cx| {
                if let Some(diff) = surfaces.front_diff(tab).cloned() {
                    diff.update(cx, |d, cx| act(d, window, cx));
                }
            }),
            Does::TermFind => self.in_tab(cx, Surfaces::find_in_terminal),
            Does::Reopen => {
                let Some(surfaces) = &self.surfaces else { return };
                for command in surfaces.update(cx, |s, _| s.reopen()) {
                    self.command_of(script.clone().unwrap_or(deckhand_shell::Origin::Bundled), &command, After::Nothing, cx);
                    if command["type"] == "new_shell_tab" {
                        self.toast(Tone::Info, format!("Reopened a new terminal in {}", command["cwd"].as_str().unwrap_or_default()), cx);
                    }
                }
                self.update_menus(cx);
            }
            // (chosen where there is nothing to hold: the menu, the palette)
            Does::Recent => self.in_window(cx, |this, window, cx| {
                let Some(surfaces) = this.surfaces.as_ref().map(|surfaces| surfaces.read(cx)).filter(|surfaces| !surfaces.is_covered()) else { return };
                let (session, tabs) = surfaces.on_screen();
                if this.recent.begin(session, &tabs, surfaces.active_tab(), false) {
                    this.go_to_recent(window, cx);
                }
            }),
            Does::Close => self.in_window(cx, |this, window, cx| _ = this.close(window, cx)),
            Does::Gallery => {
                let open = !self.gallery_open(cx);
                self.set_ui("kit_gallery", open.into(), cx);
            }
            // (the core has no focus for that page: Settings takes the field back once it is there)
            Does::ProjectTools => {
                let partial = serde_json::Map::from_iter([("settings_open".into(), true.into()), ("settings_page".into(), "project_tools".into())]);
                self.shell.update(cx, |shell, cx| shell.set_ui(partial, cx));
            }
            Does::Explorer(what) => {
                self.explorer_asks += 1;
                let ask = json!({ "what": what, "n": self.explorer_asks });
                let partial = serde_json::Map::from_iter([("ide_open".into(), true.into()), ("ide_tab".into(), "tree".into()), ("explorer_ask".into(), ask)]);
                self.shell.update(cx, |shell, cx| shell.set_ui(partial, cx));
            }
            Does::RestartHolder => drop(self.link.send(&out::window_command("", &WindowCommand::HolderRestart {}, true))),
            Does::PreviousCore => self.ask_about_core(CoreQuestion::GoBack { ends: self.ends_with_core(cx) }, cx),
            Does::Palette => self.set_ui("palette_open", true.into(), cx),
            Does::TakeBack => {
                #[cfg(unix)]
                self.dial_again(DialHow::Reconnect, cx);
            }
            Does::ConnectAgain => {
                #[cfg(unix)]
                self.dial_again(DialHow::Initial, cx);
            }
            Does::InspectUi => self.in_window(cx, |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.toggle(&host::defaults_dir().0, window, cx))),
            Does::UserFile(id) => {
                let atlas = self.surfaces.as_ref().map(|s| s.read(cx).atlas_folder().clone()).unwrap_or_default();
                let files = self.user_files.clone();
                let looked = cx.background_spawn(async move { files.path(&id, &atlas) });
                cx.spawn(async move |this, cx| {
                    let Some(path) = looked.await else { return };
                    this.update(cx, |this, cx| this.act(Does::Command(this.now(cx).open_file(&path)), script, cx)).ok();
                })
                .detach();
            }
            Does::Prompts(_) | Does::Match(_) => {
                let Some(surfaces) = &self.surfaces else { return };
                let surfaces = surfaces.read(cx);
                let Some(terminal) = surfaces.terminal(surfaces.active_tab()).cloned() else { return };
                terminal.update(cx, |terminal, cx| match does {
                    Does::Prompts(by) => terminal.scroll_by_prompts(by, cx),
                    Does::Match(forward) => terminal.step_search(forward, cx),
                    _ => {}
                });
            }
        }
    }

    /// What is selected in the editor on screen, to look for in the project; no mod hears of it.
    fn selected_words(&self, script: &Option<deckhand_shell::Origin>, cx: &App) -> Option<String> {
        let words = self.surfaces.as_ref().map(|s| s.read(cx)).map(|s| s.selected_text(s.active_tab(), cx)).unwrap_or_default();
        Some(words).filter(|words| !matches!(script, Some(deckhand_shell::Origin::Mod(_))) && !words.trim().is_empty() && !words.contains('\n') && words.len() <= SEARCH_WORDS_MAX)
    }

    /// A replace in the project is over, or its undo: the user is told, and the search's panel (`ui.ide_replaced`).
    pub fn replaced(&mut self, outcome: &Outcome, cx: &mut Context<Self>) {
        let (tone, said) = outcome.says();
        let (undo, this) = (!outcome.undo && self.host.replace.can_undo(), cx.weak_entity());
        self.in_window(cx, move |_, window, cx| {
            let toast = Toast::new(tone, said).named("replaced").goes(tone == Tone::Success);
            let action = deckhand_kit::action("undo_replace").expect("it is in ACTIONS");
            let toast = if undo { toast.action("Undo", move |_, cx| drop(this.update(cx, |this, cx| this.run_action(action, None, cx)))) } else { toast };
            toast.show(window, cx);
        });
        self.search_steps += 1;
        let told = json!({ "n": self.search_steps, "undone": outcome.undo, "can_undo": self.host.replace.can_undo() });
        self.set_ui("ide_replaced", told, cx);
        self.update_menus(cx);
    }

    /// Runs `act` for the tab on screen, once whatever runs now is done.
    /// Opens each file whose unsaved text the core kept: its editor says what can be done with that.
    fn open_recovered(&mut self, cx: &mut Context<Self>) {
        let Some(surfaces) = &self.surfaces else { return };
        let (gone, here): (Vec<_>, Vec<_>) = surfaces.read(cx).recoverable(cx).into_iter().partition(|(_, missing)| *missing);
        for (n, (path, _)) in here.iter().take(RECOVERED_MAX).enumerate() {
            self.command(&json!({ "type": "open_file", "path": path, "background": n > 0 }), After::Nothing, cx);
        }
        // (the core puts text back only where there is a file)
        if let Some((path, _)) = gone.first() {
            let more = if gone.len() > 1 { format!(" and {} more", gone.len() - 1) } else { String::new() };
            self.toast(Tone::Warning, format!("{path}{more} is gone from disk. Put a file back there to get its text."), cx);
        }
    }

    /// Has the IDE panel do it (`askedOfGit`, ide/main.js).
    fn ask_git(&mut self, mut ask: Value, cx: &mut Context<Self>) {
        self.git_asks += 1;
        ask["n"] = self.git_asks.into();
        let mut partial = serde_json::Map::from_iter([("ide_open".into(), true.into()), ("ide_git_ask".into(), ask.clone())]);
        if ask["what"] == "history" {
            partial.insert("ide_tab".into(), "history".into());
        }
        self.shell.update(cx, |shell, cx| shell.set_ui(partial, cx));
    }

    /// What was asked for before is not waited for any more: something else is.
    fn ask_no_history(&mut self, cx: &mut Context<Self>) {
        self.placing = None;
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, _| s.find_no_commit());
        }
    }

    fn active_tab(&self, cx: &App) -> u64 {
        self.surfaces.as_ref().map_or(0, |surfaces| surfaces.read(cx).active_tab())
    }

    /// The commits of the file at `path`, and one of them. What was asked for last is shown.
    fn show_history(&mut self, path: PathBuf, commit: Option<BlameCommit>, cx: &mut Context<Self>) {
        self.ask_no_history(cx);
        let placed = cx.background_spawn(async move { crate::git::repo::place(&path) });
        let places = cx.spawn(async move |this, cx| {
            let placed = placed.await;
            let (hash, was) = commit.map(|commit| (commit.hash, commit.path)).unzip();
            let _ = this.update(cx, |this, cx| match placed {
                Ok((root, path)) => this.ask_git(json!({ "what": "history", "root": root, "path": path, "hash": hash, "was": was.flatten() }), cx),
                Err(why) => this.toast(Tone::Info, why, cx),
            });
        });
        self.placing = Some((self.active_tab(cx), places));
    }

    fn in_tab(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Surfaces, u64, &mut Window, &mut Context<Surfaces>) + 'static) {
        self.in_window(cx, move |this, window, cx| {
            if let Some(surfaces) = this.surfaces.clone() {
                surfaces.update(cx, |s, cx| act(s, s.active_tab(), window, cx));
            }
        });
    }

    fn update_menus(&mut self, cx: &mut Context<Self>) {
        if !self.menus {
            return;
        }
        let now = self.now(cx);
        if now.project_root() != self.files.root {
            self.look_up_files(cx);
        }
        let (status, settings) = (now.view("status"), now.view("settings"));
        let ids = ACTIONS.iter().map(|action| action.id);
        let look = ThemeRegistry::current_name(settings["theme"].as_str().unwrap_or_default());
        let checked = |id: &&str| match *id {
            "toggle_left" => status["left_open"] == true,
            "toggle_right" => status["right_open"] == true,
            "toggle_agent" => status["home_open"] == true,
            "reduce_motion" => settings["reduce_motion"] == true,
            "dim_panes" => settings["dim_panes_off"] == false,
            "edit_ui" => self.gallery_open(cx),
            "inspect_ui" => self.inspect_open(cx),
            "toggle_blame" | "toggle_blame_all" => self.surfaces.as_ref().is_some_and(|s| s.read(cx).blames() == if *id == "toggle_blame" { Blames::Line } else { Blames::All }),
            "files_toggle_ignored" => now.view("files")["hide_ignored"] == true,
            id if now.is_on(id) == Some(true) => true,
            id => id.strip_prefix("look_").is_some_and(|one| one == look) || id.strip_prefix("appearance_").is_some_and(|mode| settings["appearance"] == mode),
        };
        let mode = self.shell.read(cx).mode();
        let state = MenuState { checked: ids.clone().filter(checked).chain([mode]).collect(), disabled: ids.filter(|id| self.does(id, &now, cx).is_none()).collect(), blocked: self.prompting(cx) };
        menubar::update(cx, state);
    }

    /// Looks for the settings files of the project on screen, beside this thread: the menus follow once
    /// that is done.
    fn look_up_files(&mut self, cx: &mut Context<Self>) {
        let root = self.now(cx).project_root();
        if self.files.root != root {
            self.files = ProjectFiles { root: root.clone(), ..Default::default() };
        }
        self.files_gen += 1;
        let asked = self.files_gen;
        let looked = cx.background_spawn(async move { ProjectFiles::look_up(root) });
        cx.spawn(async move |this, cx| {
            let files = looked.await;
            this.update(cx, |this, cx| this.files_found(asked, files, cx)).ok();
        })
        .detach();
    }

    /// `asked`: the `files_gen` it was looked up for.
    fn files_found(&mut self, asked: u64, files: ProjectFiles, cx: &mut Context<Self>) {
        // (else another project came on screen meanwhile, or this one was looked up again)
        if self.files_gen == asked && self.files.root == files.root && self.files != files {
            self.files = files;
            self.update_menus(cx);
        }
    }

    // ---- prompts ----

    /// Asks about what the core waits for now, and about nothing else.
    fn sync_prompts(&mut self, cx: &mut Context<Self>) {
        self.in_window(cx, |this, window, cx| {
            let Some(layer) = this.layer.upgrade() else { return };
            // (a mod or another caller is named by the core, in the confirmation)
            let confirmations = this.parked.iter().filter_map(|c| Confirmation::from_json(c, this.asker(c))).collect();
            let mods = this.mods(cx);
            let wanted: Vec<ModReview> = mods.iter().filter(|m| m["id"].as_str().is_some_and(|id| this.wanted.contains(id))).filter_map(ModReview::asked_for).collect();
            this.wanted = wanted.iter().map(|m| m.id.clone()).collect();
            // (one that is off is not waiting for anybody)
            let waiting = mods.iter().filter(|m| matches!(m["hold"].as_str(), None | Some("" | "none"))).filter_map(ModReview::from_json);
            let waiting = waiting.filter(|m| this.reviewed.get(&m.id) != Some(&m.hash) && !this.wanted.contains(&m.id));
            let reviews: Vec<ModReview> = waiting.chain(wanted).collect();
            let mod_prompt = this.mod_prompt.clone().filter(|p| p.request_id != this.replied);
            let other_holder = this.other_holder.clone().filter(|q| !matches!(q, CoreQuestion::OtherHolder { pid, .. } if *pid == this.holder_answered));
            let asked = std::mem::replace(&mut this.reviewing, reviews.iter().map(|m| m.id.clone()).collect());
            layer.update(cx, |layer, cx| {
                for id in asked.difference(&this.reviewing) {
                    layer.dismiss(&PromptKey::ModReview(id.clone()), window, cx);
                }
                layer.sync_confirmations(confirmations, window, cx);
                for review in reviews {
                    layer.open(Prompt::ModReview(review), window, cx);
                }
                layer.sync_mod_prompt(mod_prompt, window, cx);
                match other_holder {
                    Some(question) => layer.open(Prompt::Core(question), window, cx),
                    None => layer.dismiss(&Prompt::Core(CoreQuestion::OtherHolder { pid: 0, sessions: 0 }).key(), window, cx),
                }
            });
        });
    }

    /// Whose script a parked confirmation is for: the app's own, if no other asked.
    fn asker(&self, parked: &Value) -> Origin {
        let known = parked["id"].as_u64().and_then(|id| self.askers.get(&id)).cloned();
        known.or_else(|| self.host.may_have_asked(parked).map(origin_of)).unwrap_or(Origin::Bundled)
    }

    /// Message `id` has its last result: if the core asks the user first, whose the question is. The
    /// first to ask it is: the core gives who asks the same again the same confirmation.
    fn note_asker(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) {
        let script = self.host.answered(id);
        let parked = result.needs_confirmation.as_ref().map(|asked| asked.id).filter(|id| *id != 0);
        if script.is_none() && parked.is_none() {
            return;
        }
        if let Some(parked) = parked {
            self.askers.entry(parked).or_insert(script.map_or(Origin::Bundled, origin_of));
        }
        if !self.parked.is_empty() {
            self.sync_prompts(cx);
        }
    }

    /// The mods the core has, as its `atlas` view says. None without a core.
    fn mods(&self, cx: &App) -> Vec<Value> {
        let view = self.shell.read(cx).views().get("atlas").filter(|_| self.transport.is_some());
        let items = view.as_ref().and_then(|v| v.value["mods"]["items"].as_array());
        items.into_iter().flatten().filter(|m| m["archived"] != true).cloned().collect()
    }

    /// The user wants this mod on again, or to be asked about its waiting version again: the layer asks,
    /// and only its answer approves. What is asked is what the core says of the mod, never the caller.
    pub fn review_mod(&mut self, id: &str, cx: &mut Context<Self>) -> Result<(), String> {
        let mods = self.mods(cx);
        let one = mods.iter().find(|m| m["id"] == id).ok_or_else(|| format!("there is no mod {id}"))?;
        ModReview::asked_for(one).ok_or_else(|| format!("no version of the mod {id} waits for an approval"))?;
        self.wanted.insert(id.into());
        self.sync_prompts(cx);
        Ok(())
    }

    // ---- what a mod's link handler opens ----

    /// A pane of a mod that runs, as its approved `mod.toml` has it.
    fn open_mod_pane(&mut self, mod_id: &str, pane: &Value, session: u64, cx: &mut Context<Self>) {
        let id = pane["id"].as_str().unwrap_or_default();
        if pane["kind"] == "command" {
            // as the Mods page does: the command is typed, and to run it is the user's
            let mut command = json!({ "type": "new_shell_tab", "session": session });
            if let Some(cwd) = pane["cwd"].as_str().filter(|cwd| !cwd.is_empty()) {
                command["cwd"] = cwd.into();
            }
            let title = pane["title"].as_str().filter(|title| !title.is_empty()).unwrap_or(id).to_string();
            return self.command(&command, After::Type { text: host::command_line(pane), title }, cx);
        }
        let ui = json!({ "mod_pane": { "mod": mod_id, "pane": id } });
        if pane["placement"] == "split" {
            self.command(&json!({ "type": "set_layout", "right_open": true }), After::Nothing, cx);
        } else {
            self.command(&json!({ "type": "set_page_detail", "page": "mods", "id": mod_id }), After::Nothing, cx);
            self.command(&json!({ "type": "set_left_tab", "tab": "mods", "keep_layout": true }), After::Nothing, cx);
        }
        if let Value::Object(ui) = ui {
            self.shell.update(cx, |shell, cx| shell.set_ui(ui, cx));
        }
    }

    fn answered(&mut self, answer: &Answer, window: &mut Window, cx: &mut Context<Self>) {
        let after = match answer.prompt() {
            Prompt::Confirmation(c) => {
                let asked = self.parked.iter().map(|p| (p, &p["command"])).find(|(p, _)| p["id"] == c.id && answer.choice() != Choice::Approve);
                if answer.choice() == Choice::Approve {
                    self.approved = c.id;
                } else {
                    self.draft_counts(cx);
                }
                if let (Some(surfaces), Some((_, command))) = (&self.surfaces, asked)
                    && let (Some(tab), true) = (command["tab_id"].as_u64(), command["type"] == "close_tab")
                {
                    surfaces.update(cx, |s, _| s.close_cancelled(tab));
                }
                After::Confirmed(c.id)
            }
            Prompt::ModReview(m) if self.wanted.remove(&m.id) && m.held.is_some() => After::Nothing,
            Prompt::ModPrompt(p) => {
                self.replied = p.request_id;
                After::Replied(p.request_id)
            }
            Prompt::ModReview(m) => {
                self.reviewed.insert(m.id.clone(), m.hash.clone());
                After::Reviewed(m.id.clone())
            }
            Prompt::Quit(notice) => {
                match &notice.then {
                    Some(command) if answer.choice() == Choice::Approve => {
                        self.change_job_form(|was| format!("{}{GIVEN_UP}", was.trim_end_matches(GIVEN_UP)), cx);
                        self.command(command, After::GivenUp, cx);
                    }
                    None if answer.choice() == Choice::Approve => self.leave(notice, window, cx),
                    _ => {}
                }
                After::Nothing
            }
            // more ends by now than the user was told
            Prompt::Core(CoreQuestion::GoBack { ends }) if answer.choice() == Choice::Approve && self.ends_with_core(cx) > *ends => {
                return self.ask_about_core(CoreQuestion::GoBack { ends: self.ends_with_core(cx) }, cx);
            }
            Prompt::Core(question) => {
                self.answered_of_core(question, answer.choice(), cx);
                if let CoreQuestion::OtherHolder { pid, .. } = question {
                    self.holder_answered = *pid;
                    After::Holder
                } else {
                    After::Nothing
                }
            }
        };
        let command = match (&after, answer.choice()) {
            (After::Confirmed(id), Choice::Approve) => match confirmed_command(&self.parked, *id) {
                Ok(command) => Some(command),
                Err(why) => {
                    self.toast(Tone::Danger, why, cx);
                    return self.answer_failed(&after, cx);
                }
            },
            _ => answer.command(),
        };
        match command {
            Some(command) if command["type"] == "rename_path" => self.approved_rename(command, after, cx),
            Some(command) => self.command(&command, after, cx),
            None => {}
        }
        self.follow_deciding(cx);
    }

    fn ends_with_core(&self, cx: &App) -> usize {
        self.surfaces.as_ref().map_or(0, |s| s.read(cx).ends_with_core())
    }

    fn answered_of_core(&mut self, question: &CoreQuestion, choice: Choice, cx: &mut Context<Self>) {
        #[cfg(unix)]
        if choice == Choice::Approve {
            match *question {
                CoreQuestion::KeepsStopping { .. } => self.dial_again(DialHow::Previous, cx),
                CoreQuestion::Newer => self.dial_again(DialHow::HandOver, cx),
                CoreQuestion::GoBack { .. } | CoreQuestion::OtherHolder { .. } => {} // the core's to do
            }
        }
        #[cfg(not(unix))]
        let _ = (choice, cx);
    }

    /// Dials once more, because the user said so: this window never does by itself once it gave up, or
    /// another viewer took the core.
    #[cfg(unix)]
    fn dial_again(&mut self, how: DialHow, cx: &mut Context<Self>) {
        let over = matches!(self.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_));
        let Some(dials) = self.dials.clone().filter(|_| over) else { return };
        self.set_connection(ConnectionState::Connecting("Connecting to Deckhand's background core…".into()), cx);
        cx.defer(move |cx| dials(how, cx));
    }

    /// Another's rename that the user approved: not over unsaved text either ([`rename`]). It is over then,
    /// as the question would be in the way of saving.
    fn approved_rename(&mut self, command: Value, after: After, cx: &mut Context<Self>) {
        let Some(surfaces) = self.surfaces.clone().filter(|surfaces| rename::may_wait(surfaces, cx)) else { return self.command(&command, after, cx) };
        let id = self.approved;
        cx.spawn(async move |this, cx| {
            let ready = rename::ready(&surfaces, command["from"].as_str().unwrap_or_default().into(), false, cx).await;
            this.update(cx, |this, cx| match ready {
                Ok(()) => this.command(&command, after, cx),
                Err(refused) => {
                    this.toast(Tone::Danger, refused["error"].as_str().unwrap_or_default().to_owned(), cx);
                    this.command(&json!({ "type": "cancel_confirmation", "id": id }), after, cx);
                }
            })
        })
        .detach();
    }

    fn tell_inspect(&self, ticket: u64, made: Option<u64>, cx: &mut Context<Self>) {
        self.in_window(cx, move |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.answered(ticket, made, window, cx)));
    }

    /// The core did not take the answer: what it still waits for is asked again.
    fn answer_failed(&mut self, after: &After, cx: &mut Context<Self>) {
        match after {
            After::Nothing | After::AtlasChat | After::Type { .. } => return,
            After::Answered { text, .. } => return self.reply_failed(text.clone(), NO_CORE, cx),
            After::Holder => self.holder_answered = 0,
            After::Opened(flags) => {
                let closed = flags.map(|flag| (flag.to_owned(), Value::Null)).into_iter().collect();
                return self.shell.update(cx, |shell, cx| shell.set_ui(closed, cx));
            }
            After::GivenUp => return self.draft_counts(cx),
            After::Inspect(ticket) => return self.tell_inspect(*ticket, None, cx),
            After::Replied(id) => {
                if self.replied == *id {
                    self.replied = 0;
                }
            }
            After::Confirmed(id) => {
                self.draft_counts(cx);
                let _ = self.layer.update(cx, |layer, _| layer.answer_failed(*id));
            }
            After::Reviewed(id) => drop(self.reviewed.remove(id)),
        }
        self.sync_prompts(cx);
    }

    /// Whether the window may close now; if not, the user is asked. Closing it leaves the sessions
    /// running in the background core: the first time, that is said (src/quit_notice.odin).
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (unsaved, job_draft) = (self.unsaved(), self.job_form(cx).unsaved);
        let sessions_run_on = self.transport.is_some();
        let unsaid = sessions_run_on && self.data_dir.as_ref().is_some_and(|dir| !dir.join(QUIT_NOTICE_FILE).exists());
        if self.leaving || self.quit_requested || unsaved.is_empty() && !job_draft && !unsaid {
            return true;
        }
        let notice = Prompt::Quit(QuitNotice { unsaved, job_draft, sessions_run_on, then: None });
        self.layer.update(cx, |layer, cx| layer.ask_to_close(notice, window, cx)).is_err()
    }

    /// Closes the window, or else asks the user. What is being written comes first: nothing can be typed between
    /// the user's yes and the end.
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.has_written(window, cx) {
            return true;
        }
        let may = self.may_close(window, cx);
        if may {
            window.remove_window();
        }
        may
    }

    /// Whether nothing is being written of the editor's settings; else the window is closed once it is, which is
    /// soon, as if that was asked for then.
    fn has_written(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.closing {
            return false;
        }
        let Some(work) = self.editor_work.take().filter(|work| !work.is_ready()) else { return true };
        self.closing = true;
        cx.spawn_in(window, async move |this, cx| {
            work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                // (a yes from before was for what there was then, and the user could go on typing)
                (this.closing, this.leaving) = (false, false);
                if !this.close(window, cx) {
                    this.machine.come_forward(window, cx);
                }
            });
        })
        .detach();
        false
    }

    /// The Dock, a script or another app asks Deckhand to quit: as ⌘Q does, with the question where the
    /// user sees it.
    #[cfg(any(target_os = "macos", test))]
    fn quit_from_outside(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close(window, cx) {
            self.machine.come_forward(window, cx);
        }
    }

    /// What the user has open and unsaved, by path.
    fn unsaved(&self) -> Vec<String> {
        self.link.facts().unsaved.iter().map(|path| if path.is_empty() { "A file with no name yet".into() } else { path.clone() }).collect()
    }

    /// The form of a job, as the Jobs panel says it is (panels/jobs/form.js).
    fn job_form(&self, cx: &App) -> JobForm {
        let state = self.shell.read(cx).ui("job_form");
        let state = state.as_ref().and_then(Value::as_str).unwrap_or_default();
        JobForm { dialog: state.starts_with("new"), unsaved: state.contains("unsaved"), given_up: state.ends_with(GIVEN_UP) }
    }

    fn change_job_form(&self, to: impl FnOnce(&str) -> String, cx: &mut Context<Self>) {
        if let Some(Value::String(was)) = self.shell.read(cx).ui("job_form") {
            self.set_ui("job_form", to(&was).into(), cx);
        }
    }

    /// Nothing ends after all: a draft that was given up for it is one again.
    fn draft_counts(&self, cx: &mut Context<Self>) {
        self.change_job_form(|was| was.trim_end_matches(GIVEN_UP).into(), cx);
    }

    /// `command` ends the core, and with it the job that is written, which the core would refuse: the user is
    /// asked first, and it is sent once they gave that up. A mod's is left to the core.
    pub fn asks_first(&mut self, by: &deckhand_shell::Origin, command: &Value, cx: &mut Context<Self>) -> bool {
        let ends = ends_core(command) && !matches!(by, deckhand_shell::Origin::Mod(_));
        if !ends || self.transport.is_none() || !self.job_form(cx).unsaved {
            return false;
        }
        let notice = QuitNotice { unsaved: self.unsaved(), job_draft: true, sessions_run_on: false, then: Some(command.clone()) };
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.open(Prompt::Quit(notice), window, cx))));
        true
    }

    /// The core's `job_sheet`: a new job, the edit of one, or the end of either. The panel does it, and asks
    /// about a draft that is in its way.
    fn job_sheet(&mut self, ask: &Value, cx: &mut Context<Self>) -> Result<(), String> {
        let (form, open) = (self.job_form(cx), ask["open"] == true);
        if open && form.dialog {
            return Err("the job sheet is open (save or cancel it first)".into());
        }
        const UNSAVED: &str = "Save or discard your job changes first";
        if open && form.unsaved {
            return Err(UNSAVED.into());
        }
        let text = |key: &str| ask[key].as_str().unwrap_or_default().trim().to_owned();
        let mut sheet = json!({ "open": open, "job": text("job"), "owner": "" });
        let views = self.shell.read(cx).views();
        let items = |view: &str| views.get(view).and_then(|v| v.value["items"].as_array().cloned()).unwrap_or_default();
        if open && sheet["job"] != "" {
            if !items("jobs").iter().any(|job| job["id"] == sheet["job"]) {
                return Err("no such job".into());
            }
        } else if open {
            sheet["owner"] = job_owner(&text("for_project"), &items("workspaces"))?.into();
        }
        self.sheet_asks += 1;
        sheet["n"] = self.sheet_asks.into();
        let mut ui = serde_json::Map::from_iter([("job_sheet".into(), sheet)]);
        if open {
            ui.insert("jobs_open".into(), true.into());
        }
        self.shell.update(cx, |shell, cx| shell.set_ui(ui, cx));
        if !open && form.unsaved {
            return Err(UNSAVED.into());
        }
        Ok(())
    }

    fn leave(&mut self, notice: &QuitNotice, window: &mut Window, cx: &mut Context<Self>) {
        let mut named = notice.unsaved.clone();
        // (each once: files with no name yet are all called the same)
        let new = self.unsaved().into_iter().any(|path| named.iter().position(|one| *one == path).map(|i| named.swap_remove(i)).is_none());
        if new || self.job_form(cx).unsaved && !notice.job_draft {
            self.close(window, cx); // asks again, about what there is now
            return;
        }
        self.leaving = true;
        if let Some(dir) = self.data_dir.as_ref().filter(|_| notice.sessions_run_on)
            && let Err(why) = std::fs::write(dir.join(QUIT_NOTICE_FILE), "shown\n")
        {
            eprintln!("Deckhand: {QUIT_NOTICE_FILE}: {why}"); // it is said again next time
        }
        if self.has_written(window, cx) {
            window.remove_window();
        }
    }

    // ---- the core ----

    fn set_connection(&mut self, connection: ConnectionState, cx: &mut Context<Self>) {
        let (state, detail) = connection.said();
        let ui = json!({ "core": { "state": state, "detail": detail } });
        let said = match &connection {
            ConnectionState::Reconnecting(why) => Some((Tone::Warning, format!("Reconnecting to Deckhand's background core: {why}"))),
            ConnectionState::Disconnected(why) => Some((Tone::Danger, why.clone())),
            ConnectionState::ViewedElsewhere(who) => Some((Tone::Info, who.clone())),
            _ => None,
        };
        // (each try to reconnect says so again)
        if let Some((tone, text)) = said.filter(|_| self.connection.said().0 != state) {
            self.toast(tone, text, cx);
        }
        if let Value::Object(ui) = ui {
            self.shell.update(cx, |shell, cx| shell.set_ui(ui, cx));
        }
        self.connection = connection;
        if !matches!(self.connection, ConnectionState::Connected(_)) {
            self.follow_notices(cx); // (a core that is there says first what it has)
        }
        self.update_menus(cx);
    }

    fn set_transport(&mut self, transport: Option<Arc<Transport>>) {
        self.link.connect(transport.clone());
        self.transport = transport;
    }

    /// What "System" means: the core asks no screen.
    fn tell_appearance(&self) {
        self.link.send(&out::window_command("", &WindowCommand::SystemAppearance { light: self.system_light }, true));
    }

    fn on_connected(&mut self, info: CoreInfo, transport: Arc<Transport>, cx: &mut Context<Self>) {
        let same_core = !info.core_id.is_empty() && self.core_id == info.core_id;
        // (one that says no id is known by its pid)
        let same_pid = (info.core_id.is_empty() || self.core_id.is_empty()) && info.peer_pid != 0 && self.core_pid == info.peer_pid;
        if !same_core && !same_pid {
            self.askers.clear(); // another core counts its confirmations from the start
            self.in_window(cx, |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.other_core(window, cx)));
        }
        self.core_id.clone_from(&info.core_id);
        self.core_pid = info.peer_pid;
        self.machine.core.clone_from(&info.core_id);
        (self.told, self.notices_end) = ([false; 2], None);
        if TEST_HOOKS {
            eprintln!("deckhand: connected core_version={} generation={} peer_pid={}", info.version, info.generation, info.peer_pid);
        }
        self.set_transport(Some(transport));
        #[cfg(unix)]
        if info.replaced_other_login {
            self.toast(Tone::Info, CORE_OTHER_LOGIN_TOAST, cx);
        }
        self.set_connection(ConnectionState::Connected(info), cx);
        self.link.set_facts(|f| f.frames_device = metal_device_registry_id());
        self.tell_appearance();
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.on_link_up(same_core, cx));
        }
        if let Launch::Add { dir, claude } = self.launch.clone()
            && let Some(id) = self.send_command(&json!({"type": "add_project", "cwd": dir}))
        {
            self.launch = Launch::Adding { id, dir, claude };
        }
    }

    pub fn window_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut facts = WindowFacts { job_sheet_open: self.job_form(cx).dialog, ..window_facts(window, cx) };
        #[cfg(all(feature = "test-hooks", unix))]
        self.script.set_seen(&mut facts);
        let visible = !facts.hidden;
        if let Some(surfaces) = &self.surfaces {
            let theirs = surfaces.read(cx).window_facts(cx);
            (facts.frames_service, facts.frames_device, facts.unsaved) = (theirs.frames_service, theirs.frames_device, theirs.unsaved);
            surfaces.update(cx, |s, cx| s.set_display(display_fps(window, cx), facts.scale, cx));
        }
        self.lay_out(&mut facts, cx);
        facts.usage_visible = !facts.hidden && self.shell.read(cx).usage_open();
        let in_front = |f: &WindowFacts| f.active && !f.hidden;
        let (was, now) = (in_front(&self.link.facts()), in_front(&facts));
        self.link.set_facts(|f| *f = facts);
        if let Some(places) = &self.places {
            places.set_window_visible(visible, cx);
        }
        if was != now {
            self.arriving = now;
            self.see(cx);
        }
        self.follow_focus(window, cx);
        self.follow_recent(window, cx);
    }

    /// Tells the core where the panes are: it splits none that has no room for two, keeps each divider off
    /// their least sizes, and says where they are to whoever asks.
    fn tell_panes(&self, cx: &App) {
        let mut facts = self.link.facts().clone();
        self.lay_out(&mut facts, cx);
        self.link.set_facts(|f| *f = facts);
    }

    /// A pane that is not on screen (another is zoomed) has no place.
    fn lay_out(&self, facts: &mut WindowFacts, cx: &App) {
        let scale = facts.scale;
        if let Some(size) = self.shell.read(cx).work_size() {
            facts.centre = [f32::from(size.width) * scale, f32::from(size.height) * scale, scale];
        }
        let (Some(surfaces), Some(places)) = (&self.surfaces, &self.places) else { return };
        let (session, panes) = surfaces.read(cx).pane_places(|tab| places.bounds(tab));
        let px = |at: Bounds<Pixels>| [at.origin.x, at.origin.y, at.size.width, at.size.height].map(|v| f32::from(v) * scale);
        facts.panes = panes.into_iter().map(|(pane, at)| PaneFact { session, pane, rect: at.map(px).unwrap_or_default(), ..Default::default() }).collect();
    }

    /// The user sees the Usage, or no more: the core reads the accounts again and again only while they do.
    fn tell_usage(&self, cx: &App) {
        let open = self.shell.read(cx).usage_open();
        self.link.set_facts(|f| f.usage_visible = open && !f.hidden);
    }

    /// The answer to a request that is for a tab. None: it is for the window.
    fn surface_request(&self, request: &WindowRequest, cx: &mut Context<Self>) -> Option<WindowReply> {
        let surfaces = self.surfaces.clone()?;
        if request.op == WindowOp::TermFit {
            let (places, scale) = (self.places.clone()?, self.link.facts().scale);
            return surfaces.read(cx).term_fit(request.tab_id, scale, |tab| places.bounds(tab), self.shell.read(cx).room_of_one(), cx);
        }
        surfaces.update(cx, |s, cx| s.window_request(request, cx))
    }

    /// The window came to the front: what is on screen is read, as when the user goes there. What a page or a
    /// dialog is over, once that is gone.
    fn see(&mut self, cx: &App) {
        let (Some(places), Some(surfaces)) = (&self.places, &self.surfaces) else { return };
        if !self.arriving || surfaces.read(cx).is_covered() {
            return;
        }
        self.arriving = false;
        let views = self.shell.read(cx).views();
        let (Some(tabs), Some(notices)) = (views.get("tabs"), views.get("notifications")) else { return };
        let send = |command| self.link.send(&out::window_command("", &command, true));
        // (an agent's notifications are read where it is: in its session's main tab)
        let session = views.get("sessions").and_then(|s| s.value["current"].as_u64()).unwrap_or(0);
        if session != 0 && notices.value["unread"].as_u64() > Some(0) && tabs.value["main_tab"].as_u64().is_some_and(|tab| places.has(tab)) {
            send(WindowCommand::NotificationsMarkRead { id: 0, session, all: false });
        }
        for tab in tabs.value["items"].as_array().into_iter().flatten().filter(|tab| tab["unseen"] == true) {
            if let Some(tab_id) = tab["id"].as_u64().filter(|id| places.has(*id)) {
                send(WindowCommand::SetUnread { tab_id, pi_session_id: String::new(), unread: false });
            }
        }
    }

    /// The Dock's badge, the window's title and its frame's look, as the views have them now.
    fn dress(&mut self, cx: &mut Context<Self>) {
        let (badge, title, mode) = {
            fn of(view: &Option<Arc<View>>) -> &Value {
                view.as_ref().map_or(&Value::Null, |view| &view.value)
            }
            let views = self.shell.read(cx).views();
            let [sessions, workspaces, settings, status] = ["sessions", "workspaces", "settings", "status"].map(|name| views.get(name));
            let mode = of(&settings)["appearance"].as_str().and_then(Appearance::from_wire_name);
            (needing_you(of(&sessions), of(&workspaces), of(&settings)), window_title(of(&sessions), of(&workspaces), of(&status)), mode)
        };
        if std::mem::replace(&mut self.badge, badge) != badge {
            self.machine.badge(badge);
        }
        if self.title != title {
            self.title.clone_from(&title);
            self.in_window(cx, move |_, window, _| window.set_window_title(&title));
        }
        if let Some(mode) = mode {
            self.wear(mode, cx);
        }
    }

    /// The window's frame is light or dark, or as the system is.
    fn wear(&mut self, mode: Appearance, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.worn, mode) != mode {
            self.machine.wear(mode);
            self.system_appearance(cx); // (no window hears of the system while it is made to look otherwise)
        }
    }

    /// Whether the system is light now, whatever the window is.
    fn system_appearance(&mut self, cx: &App) {
        let light = is_light(cx);
        if std::mem::replace(&mut self.system_light, light) != light {
            self.tell_appearance();
        }
    }

    /// The core went, for now or for good. What the tabs hold stays; what waits for an answer gets
    /// none, and there is nothing to confirm.
    fn link_lost(&mut self, cx: &mut Context<Self>) {
        self.set_transport(None);
        if std::mem::take(&mut self.badge) != 0 {
            self.machine.badge(0);
        }
        self.approved = 0; // (another core counts from the start)
        // its answer went with the link: add_project finds the project if it was added
        if let Launch::Adding { dir, claude, .. } = &self.launch {
            self.launch = Launch::Add { dir: dir.clone(), claude: *claude };
        }
        self.draft_counts(cx);
        // an answer about a mod that the core may never have read is asked for again
        for after in std::mem::take(&mut self.asked).into_values() {
            match after {
                After::Reviewed(id) => drop(self.reviewed.remove(&id)),
                After::Inspect(ticket) => self.tell_inspect(ticket, None, cx),
                After::Answered { text, .. } => self.reply_failed(text, "the core went before it said that it has it. Look in Deckhand", cx),
                _ => {}
            }
        }
        self.sent.clear();
        self.closing_cmds.clear();
        self.starting.clear();
        self.running.clear();
        // whose the prompts said they are stays so: no result says it any more
        for parked in std::mem::take(&mut self.parked) {
            if let (Some(id), Some(origin)) = (parked["id"].as_u64(), self.host.may_have_asked(&parked)) {
                self.askers.entry(id).or_insert(origin_of(origin));
            }
        }
        self.host.link_lost();
        (self.other_holder, self.holder_answered, self.going) = (None, 0, None); // (if it still wants to know, it asks again)
        (self.mod_prompt, self.replied) = (None, 0); // (another core counts its requests from the start)
        self.shell.read(cx).link_lost();
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.on_link_lost(cx));
        }
        self.follow_deciding(cx);
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.dismiss_core(window, cx))));
        self.sync_prompts(cx);
    }

    /// add_project's answer: the project to start in, or why there is none (nothing starts then,
    /// never a session in whichever project was selected before).
    fn launch_added(&mut self, id: &str, result: &CommandResult, cx: &mut Context<Self>) {
        let Launch::Adding { id: adding, dir, claude } = &self.launch else { return };
        if id != adding {
            return;
        }
        self.launch = if result.ok && result.created_id != 0 {
            Launch::Start { project_id: result.created_id, claude: *claude }
        } else {
            let why = format!("{dir}: {}", result.error);
            eprintln!("Deckhand: {why}");
            self.toast(Tone::Danger, why, cx);
            Launch::None
        };
    }

    fn launch_start(&mut self, cx: &mut Context<Self>) {
        let Launch::Start { project_id, claude } = self.launch else { return };
        let settings = self.shell.read(cx).views().get("settings");
        if let Some(cmd) = launch_command(project_id, claude, settings.as_ref().map(|v| &v.value))
            && self.transport.is_some()
        {
            self.launch = Launch::None;
            self.command(&cmd, After::Nothing, cx);
        }
    }

    fn on_reconnecting(&mut self, why: String, cx: &mut Context<Self>) {
        if TEST_HOOKS {
            eprintln!("deckhand: reconnecting: {why}");
        }
        self.on_waiting(ConnectionState::Reconnecting(why), cx);
    }

    fn on_waiting(&mut self, connection: ConnectionState, cx: &mut Context<Self>) {
        self.link_lost(cx);
        self.set_connection(connection, cx);
    }

    fn on_disconnected(&mut self, why: String, cx: &mut Context<Self>) {
        self.link_lost(cx);
        if TEST_HOOKS {
            eprintln!("deckhand: disconnected: {why}");
        }
        self.set_connection(ConnectionState::Disconnected(why), cx);
    }

    #[cfg(unix)]
    pub fn on_bridge(&mut self, event: BridgeEvent, cx: &mut Context<Self>) {
        match event {
            BridgeEvent::Connected(info, transport) => self.on_connected(info, transport, cx),
            BridgeEvent::Frames(frames) => self.on_frames(frames, cx),
            BridgeEvent::Reconnecting(why) => self.on_reconnecting(why, cx),
            BridgeEvent::Starting => self.on_waiting(ConnectionState::Connecting("Deckhand's background core is starting. That takes longer while the Mac is busy.".into()), cx),
            BridgeEvent::Disconnected(why) => self.on_disconnected(why, cx),
            BridgeEvent::Ask(CoreQuestion::KeepsStopping { .. }) if std::mem::replace(&mut self.offered_previous, true) => {}
            BridgeEvent::Ask(question) => self.ask_about_core(question, cx),
        }
    }

    fn ask_about_core(&self, question: CoreQuestion, cx: &mut Context<Self>) {
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.open(Prompt::Core(question), window, cx))));
    }

    fn on_frames(&mut self, frames: Vec<OwnedFrame>, cx: &mut Context<Self>) {
        for frame in frames {
            if frame.channel != JSON_CHANNEL
                && let Some(surfaces) = &self.surfaces
            {
                surfaces.update(cx, |s, cx| s.on_frame(&frame, cx));
            }
            if frame.channel != JSON_CHANNEL || frame.kind != Kind::Data as u8 {
                continue;
            }
            let Ok(text) = std::str::from_utf8(&frame.payload) else {
                continue;
            };
            let mut msg = match CoreMsg::parse(text) {
                Ok(msg) => msg,
                Err(why) => {
                    if let Some(surfaces) = &self.surfaces {
                        surfaces.read(cx).on_unreadable(text, &why);
                    }
                    continue;
                }
            };
            match &mut msg {
                CoreMsg::State { full, text } => self.on_state(*full, text, cx),
                CoreMsg::Result { id, request_id, result } if result.pending => drop(self.running.insert(*request_id, id.clone())),
                // its end has the core's own number for the command, and not ours: whoever asked goes by ours
                CoreMsg::Finished { id, request_id, .. } => {
                    if let Some(asked) = self.running.remove(request_id) {
                        *id = asked;
                    }
                }
                _ => {}
            }
            let taken = self.surfaces.clone().is_some_and(|s| s.update(cx, |s, cx| s.handle_core_msg(&msg, cx)));
            if matches!(msg, CoreMsg::State { full: true, .. }) {
                self.told[1] = true;
                self.follow_notices(cx);
            }
            if taken {
                continue;
            }
            match msg {
                CoreMsg::ViewFull { .. } => self.on_views(true, text, cx),
                CoreMsg::ViewDelta { .. } => self.on_views(false, text, cx),
                CoreMsg::Result { id, result, .. } => self.on_result(&id, &result, false, cx),
                CoreMsg::Finished { id, result, .. } => self.on_result(&id, &result, true, cx),
                CoreMsg::Toast { text, err } => self.toast(if err { Tone::Danger } else { Tone::Info }, text, cx),
                CoreMsg::ModsUiBundle { body } => {
                    if let Some(surfaces) = &self.surfaces {
                        surfaces.update(cx, |s, _| s.set_link_handlers(&body));
                    }
                    self.shell.update(cx, |shell, cx| shell.mods_ui_bundle(body, cx));
                }
                CoreMsg::WindowRequest { id, request } => {
                    let transport = self.transport.clone(); // viewed_from lets it go
                    let surface = self.surface_request(&request, cx);
                    let reply = surface.unwrap_or_else(|| run_request(&mut Asks { app: self, cx }, &request));
                    if !id.is_empty()
                        && let Some(t) = transport
                    {
                        let _ = t.send_json(&out::reply(&id, &reply));
                    }
                    if request.op == WindowOp::ViewedFrom {
                        let who = if request.text.is_empty() { "another machine" } else { &request.text };
                        let said = if request.count == 1 { format!("Viewed in a browser ({who})") } else { format!("Viewed from {who}") };
                        self.link_lost(cx);
                        self.set_connection(ConnectionState::ViewedElsewhere(said), cx);
                    }
                }
                // (a parked confirmation is in the state too, with its id and command)
                CoreMsg::State { .. } | CoreMsg::ConfirmationParked { .. } | CoreMsg::DocPatch(_) | CoreMsg::TabHostCall { .. } | CoreMsg::Term { .. } | CoreMsg::Unknown { .. } => {}
            }
        }

        self.launch_start(cx);
        if self.quit_requested {
            cx.quit();
        }
    }

    /// view.full, view.delta: the shell's, and what the window itself shows of them.
    fn on_views(&mut self, full: bool, text: &str, cx: &mut Context<Self>) {
        let changed = match self.shell.update(cx, |shell, cx| shell.view_message(full, text, cx)) {
            Ok(changed) => changed,
            Err(why) => return eprintln!("Deckhand: the core's views cannot be read: {why}"),
        };
        self.snapshot = CoreSnapshot::from_store(self.shell.read(cx).views());
        if TEST_HOOKS {
            let s = &self.snapshot;
            if full {
                eprintln!("deckhand: view.full rev={} selectors={} workspaces={} sessions={}", s.rev, s.selector_count, s.workspace_count, s.session_count);
            } else if !changed.is_empty() {
                eprintln!("deckhand: view.delta rev={} changed={} left_open={}", s.rev, changed.iter().cloned().collect::<Vec<_>>().join(","), s.left_open);
            }
        }
        if full {
            (self.told[0], self.offered_previous) = (true, false);
            self.follow_notices(cx);
        }
        if full || changed.contains("atlas") {
            self.sync_prompts(cx);
        }
        if full || ["sessions", "workspaces", "settings", "status"].iter().any(|name| changed.contains(*name)) {
            self.dress(cx);
        }
        if (full || changed.contains("files"))
            && let (Some(surfaces), Some(files)) = (&self.surfaces, self.shell.read(cx).views().get("files"))
        {
            surfaces.update(cx, |s, cx| s.set_changes(&files.value["changes"], cx));
        }
        // (the mode the menus tick is in `navigation`)
        if full || Now::VIEWS.iter().chain(&["navigation"]).any(|name| changed.contains(*name)) {
            self.update_menus(cx);
            self.inspect.update(cx, |inspect, cx| inspect.views_updated(full, cx));
        }
    }

    /// Set up Deckhand opens by itself while there is no main folder, until it was done or closed once
    /// (the core's `setup_due`). The core opens it, and so knows of it.
    fn set_up_first(&mut self, settings: &Value) {
        if !self.first_state || !settings.is_object() {
            return;
        }
        let due = settings["home_dir"].as_str().unwrap_or_default().is_empty() && settings["setup_seen"] != true;
        self.first_state = due && self.send_command(&json!({ "type": "setup_sheet", "open": true })).is_none();
    }

    /// state.full, state.delta: the confirmations with their tokens and what a mod asks, which no view has.
    fn on_state(&mut self, full: bool, text: &str, cx: &mut Context<Self>) {
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Msg {
            state: Sections,
            sections: Sections,
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Sections {
            #[serde(deserialize_with = "there")]
            confirmations: Option<Option<Confirmations>>,
            #[serde(deserialize_with = "there")]
            mods: Option<Option<Mods>>,
            settings: Value,
            #[serde(deserialize_with = "there")]
            live: Option<Option<Live>>,
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Live {
            live: CoreLive,
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct CoreLive {
            holder_restart: bool,
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Confirmations {
            pending_confirmations: Vec<Value>,
            holder_ask: Value,
        }
        #[derive(Default, serde::Deserialize)]
        #[serde(default)]
        struct Mods {
            mod_prompt: Value,
        }
        /// `null` is a section that went, not one that stayed as it is.
        fn there<'de, D: serde::Deserializer<'de>, T: serde::Deserialize<'de>>(d: D) -> Result<Option<Option<T>>, D::Error> {
            serde::Deserialize::deserialize(d).map(Some)
        }
        if !full && ![r#""confirmations""#, r#""mods""#, r#""holder_restart""#].iter().any(|name| text.contains(name)) {
            return; // most deltas: not read twice
        }
        let Sections { confirmations, mods, live, .. } = match serde_json::from_str::<Msg>(text) {
            // (a full has every section there is)
            Ok(Msg { state, .. }) if full => {
                self.set_up_first(&state.settings["settings"]);
                Sections { confirmations: Some(state.confirmations.flatten()), mods: Some(state.mods.flatten()), live: Some(state.live.flatten()), ..Default::default() }
            }
            Ok(msg) => msg.sections,
            Err(why) => return eprintln!("Deckhand: what the core asks cannot be read: {why}"),
        };
        if let Some(restart) = live.map(|live| live.unwrap_or_default().live.holder_restart).filter(|now| *now != self.holder_restart) {
            self.holder_restart = restart;
            self.set_ui("holder_restart", restart.into(), cx);
        }
        if confirmations.is_none() && mods.is_none() {
            return;
        }
        if let Some(confirmations) = confirmations {
            let Confirmations { pending_confirmations, holder_ask } = confirmations.unwrap_or_default();
            let pid = holder_ask["pid"].as_i64().filter(|pid| *pid != 0);
            self.other_holder = pid.map(|pid| CoreQuestion::OtherHolder { pid, sessions: holder_ask["sessions"].as_i64().unwrap_or(0) });
            let before = std::mem::replace(&mut self.parked, pending_confirmations);
            let ids: HashSet<u64> = self.parked.iter().filter_map(|c| c["id"].as_u64()).collect();
            // (a quit that was refused elsewhere)
            if before.iter().any(|c| ends_core(&c["command"]) && c["id"] != self.approved && c["id"].as_u64().is_some_and(|id| !ids.contains(&id))) {
                self.draft_counts(cx);
            }
            self.askers.retain(|id, _| ids.contains(id));
            // no script waits for a result: none of these is a script's, whoever asks the same later
            if self.host.is_settled() {
                for id in ids {
                    self.askers.entry(id).or_insert(Origin::Bundled);
                }
            }
        }
        if let Some(mods) = mods {
            self.mod_prompt = ModPrompt::from_json(&mods.unwrap_or_default().mod_prompt);
        }
        self.sync_prompts(cx);
    }

    /// A command's result; `finished`: the second one, of a command that was pending.
    fn on_result(&mut self, id: &str, result: &CommandResult, finished: bool, cx: &mut Context<Self>) {
        #[cfg(all(feature = "test-hooks", unix))]
        if self.script.heard(id, result, finished) {
            return;
        }
        if TEST_HOOKS {
            eprintln!("deckhand: result id={id} ok={} {}", result.ok, format_command_result(result));
        }
        if let Some(request) = host::script_request(id) {
            self.shell.read(cx).answered(request);
        } else if let Some((kind, at)) = self.sent.remove(id) {
            self.shell.read(cx).command_took(&kind, at.elapsed());
        }
        if result.pending && !finished {
            return;
        }
        if let Some(tab) = self.closing_cmds.remove(id) {
            if let Some(surfaces) = self.surfaces.as_ref().filter(|_| !result.ok && result.needs_confirmation.is_none()) {
                surfaces.update(cx, |s, _| s.close_cancelled(tab));
            }
            self.follow_deciding(cx);
        }
        // (another machine has an agent of its own used last)
        if let Some(harness) = self.starting.remove(id).filter(|_| result.ok && result.machine.is_empty()) {
            self.link.send(&out::window_command("", &WindowCommand::SetLastHarness { harness }, true));
        }
        self.note_asker(id, result, cx);
        if let Some(request) = host::script_request(id) {
            return self.shell.read(cx).reply(request, &host::script_result(result));
        }
        self.launch_added(id, result, cx);
        let Some(after) = self.asked.remove(id) else { return };
        self.follow_deciding(cx);
        if let (true, After::Type { text, title }) = (result.ok, &after) {
            self.command(&json!({ "type": "send_text", "tab_id": result.created_id, "text": text }), After::Nothing, cx);
            return self.toast(Tone::Info, format!("Press Return to run {title}"), cx);
        }
        if let (true, After::AtlasChat) = (result.ok && result.created_id != 0, &after) {
            return self.command(&json!({ "type": "focus_tab", "tab_id": result.created_id }), After::Nothing, cx);
        }
        if let After::Inspect(ticket) = after
            && (result.ok || result.needs_confirmation.is_some())
        {
            return self.tell_inspect(ticket, result.ok.then_some(result.created_id), cx);
        }
        if let After::Answered { text, working } = after {
            return match (result.ok, working) {
                (true, true) => self.toast(Tone::Success, "Reply queued for the end of the turn", cx),
                (true, false) => self.toast(Tone::Success, "Reply sent", cx),
                (false, _) => self.reply_failed(text, if result.error.is_empty() { "the core refused it" } else { &result.error }, cx),
            };
        }
        // (one to confirm first comes as a prompt, from the state)
        if !result.ok && result.needs_confirmation.is_none() {
            self.toast(Tone::Danger, if result.error.is_empty() { "The core refused it" } else { &result.error }.to_string(), cx);
            self.answer_failed(&after, cx);
        }
    }

    /// The user's command, run at once. A refusal is said.
    fn command(&mut self, command: &Value, after: After, cx: &mut Context<Self>) {
        self.command_of(deckhand_shell::Origin::Bundled, command, after, cx);
    }

    /// [`Self::command`], for a script of `origin`. Returns the sent message id if connected.
    fn command_of(&mut self, origin: deckhand_shell::Origin, command: &Value, after: After, cx: &mut Context<Self>) -> Option<String> {
        match self.send_command(command) {
            Some(id) => {
                self.host.asks(&id, origin, command);
                self.asked.insert(id.clone(), after);
                Some(id)
            }
            None => {
                self.toast(Tone::Danger, NO_CORE, cx);
                self.answer_failed(&after, cx);
                None
            }
        }
    }

    /// Its message's id. None: there is no link.
    fn send_command(&mut self, command: &Value) -> Option<String> {
        let id = format!("w{}", self.next_cmd_id);
        self.next_cmd_id += 1;
        if !self.link.send(&out::command(&id, &command.to_string(), true, "")) {
            return None;
        }
        self.sent.insert(id.clone(), (command["type"].as_str().unwrap_or_default().into(), Instant::now()));
        Some(id)
    }
}

/// The rows of a list in a view.
fn rows<'a>(view: &'a deckhand_wire::view_store::View, list: &str) -> impl Iterator<Item = &'a Value> + use<'a> {
    view.value[list].as_array().into_iter().flatten()
}

/// The parked command again, with its token (confirm_gate, src/core/commands.odin): the core runs it
/// only if it is the one it asked about. Err: it is not here whole, and is never approved unseen.
fn confirmed_command(parked: &[Value], id: u64) -> Result<Value, String> {
    let parked = parked.iter().find(|c| c["id"] == id).ok_or("The core no longer waits for this answer")?;
    let token = parked["token"].as_str().filter(|token| !token.is_empty());
    let whole = |c: &&serde_json::Map<String, Value>| {
        let cut = |v: &Value| v.as_str().is_some_and(|text| text.starts_with("<redacted"));
        c.get("type").is_some_and(Value::is_string) && !c.contains_key("argc") && !c.values().any(cut)
    };
    let command = parked["command"].as_object().filter(whole);
    let (Some(token), Some(command)) = (token, command) else {
        return Err("This cannot be approved here: its command did not come whole. Cancel it, or approve it where it was asked".into());
    };
    let mut command = command.clone();
    command.insert("confirm".into(), token.into());
    Ok(Value::Object(command))
}

fn origin_of(origin: deckhand_shell::Origin) -> Origin {
    match origin {
        deckhand_shell::Origin::Bundled => Origin::Bundled,
        deckhand_shell::Origin::UserOverride => Origin::UserOverride,
        deckhand_shell::Origin::Mod(id) => Origin::Mod(id),
    }
}

fn is_light(cx: &App) -> bool {
    matches!(cx.window_appearance(), WindowAppearance::Light | WindowAppearance::VibrantLight)
}

/// How many sessions wait for the user or stopped with an error, for the Dock (`sessions_waiting_count`,
/// src/core/sidebar.odin): what a machine showed last that is not connected does not wait now. None while
/// the user wants no badge.
fn needing_you(sessions: &Value, workspaces: &Value, settings: &Value) -> usize {
    fn rows(of: &Value) -> &[Value] {
        of.as_array().map_or(&[], Vec::as_slice)
    }
    if rows(&settings["items"]).iter().any(|one| one["id"] == "bell_dock" && one["value"] == false) {
        return 0;
    }
    let machines = rows(&workspaces["machines"]);
    let here = |no: &Value| no.as_u64().unwrap_or(0) == 0 || machines.iter().any(|one| one["no"] == *no && one["status"] == "online");
    // (Atlas's own chat waits in no list)
    rows(&sessions["open"]).iter().filter(|one| one["home"] != true && (one["quick"] == "waiting" || one["error"] == true) && here(&one["machine"])).count()
}

/// Mission Control, the Window menu and a screen reader say it: where the session on screen is, and its title.
fn window_title(sessions: &Value, workspaces: &Value, status: &Value) -> String {
    let find = |rows: &Value, key: &str, id: &Value| rows.as_array().into_iter().flatten().find(|one| one[key] == *id).cloned();
    let text = |v: &Value| v.as_str().filter(|text| !text.is_empty()).map(str::to_owned);
    let name = if let Some(session) = find(&sessions["open"], "id", &sessions["current"]) {
        let project = find(&workspaces["items"], "id", &session["project"]).filter(|one| one["group"] != "chats");
        let folder = || if session["home"] == true { Path::new(session["cwd"].as_str()?).file_name()?.to_str().map(str::to_owned) } else { None };
        let place = project.and_then(|one| text(&one["display"])).or_else(folder).unwrap_or_else(|| "Chat".into());
        let machine = find(&workspaces["machines"], "no", &session["machine"]).and_then(|one| text(&one["name"]));
        let title = text(&session["title"]).unwrap_or_else(|| "Untitled session".into());
        machine.into_iter().chain([place, title]).collect::<Vec<_>>().join(" · ")
    } else if let Some(workspace) = text(&status["workspace"]) {
        format!("{workspace} · Files")
    } else {
        return "Deckhand".into();
    };
    format!("{} — Deckhand", name.replace(char::is_control, ""))
}

fn format_command_result(result: &CommandResult) -> String {
    if !result.ok {
        return if result.error.is_empty() { "failed".into() } else { result.error.clone() };
    }
    if result.pending {
        return "pending".into();
    }
    let data = result.data_text();
    if data.is_empty() {
        "ok".into()
    } else if data.len() > 80 {
        format!("data ({} bytes)", data.len())
    } else {
        data.to_string()
    }
}

/// The most frames a second the window's screen shows: apps have no display link and pace to this
/// (docs/ENGINE-BRIDGE.md, "Display rate").
fn display_fps(window: &Window, cx: &App) -> u32 {
    window.refresh_interval(cx).map_or(DISPLAY_FPS, |every| (1.0 / every.as_secs_f64()).round() as u32)
}

/// What only the window knows. The whole content is the panes' area until they are drawn
/// ([`DeckhandApp::lay_out`]).
fn window_facts(window: &Window, cx: &App) -> WindowFacts {
    let scale = window.scale_factor();
    let content = window.viewport_size();
    WindowFacts {
        active: window.is_window_active(),
        dpi: scale,
        fps: display_fps(window, cx).into(),
        scale,
        frames_device: metal_device_registry_id(),
        centre: [f32::from(content.width) * scale, f32::from(content.height) * scale, scale],
        exe: std::env::current_exe().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
        hidden: !window.is_visible(), // hidden, minimised or covered
        ..Default::default()
    }
}

/// The user's data folder. None: there is none to be found (no home).
pub(crate) fn user_data_dir() -> Option<PathBuf> {
    #[cfg(unix)]
    {
        deckhand_core_client::paths::data_dir(&Env::process(TEST_HOOKS))
    }
    #[cfg(not(unix))]
    {
        None
    }
}

/// Runs `deckhand check`: reads every UI file, the app's own and the user's.
pub fn run_check() -> i32 {
    let user = user_data_dir().map(|dir| dir.join("ui")).filter(|dir| dir.is_dir());
    check_files(&host::defaults_dir().0, user.as_deref(), &mut std::io::stderr())
}

fn check_files(defaults: &Path, user: Option<&Path>, errors: &mut dyn std::io::Write) -> i32 {
    let report = Shell::check(defaults, user);
    for (file, why) in &report.problems {
        let _ = writeln!(errors, "{file}: {why}");
    }
    let backend = if gpui_kit::GPUI_FAST { "gpui-fast 0.1.24" } else { "gpui 0.3.0" };
    if !report.problems.is_empty() {
        let _ = writeln!(errors, "deckhand check: {} of {} files are wrong", report.problems.len(), report.problems.len() + report.good.len());
        return 1;
    }
    println!("deckhand check: ok ({} files, backend={backend}, test_hooks={TEST_HOOKS})", report.good.len());
    0
}

/// Once, before any window.
fn init(cx: &mut App) {
    gpui_kit::init(cx);
    deckhand_kit::init(cx);
    deckhand_shell::init(cx);
    surfaces::init(cx);
}

/// Opens a window on [`DeckhandApp`]. `start`: what else it needs, before it is first drawn.
fn open_desk(
    options: WindowOptions,
    launch: Launch,
    setup: Setup,
    cx: &mut App,
    start: impl FnOnce(&mut DeckhandApp, &mut Window, &mut Context<DeckhandApp>) + 'static,
) -> Task<anyhow::Result<(AnyWindowHandle, WeakEntity<DeckhandApp>)>> {
    let made = Rc::<RefCell<Option<WeakEntity<DeckhandApp>>>>::default();
    let app = made.clone();
    let opening = gpui_kit::open_window(options, cx, move |window, cx| {
        let (app, layer) = DeckhandApp::open(launch, setup, window, cx).unwrap_or_else(|why| {
            eprintln!("Deckhand: its own interface files are broken, install it again: {why:#}");
            std::process::exit(1);
        });
        app.update(cx, |app, cx| start(app, window, cx));
        *made.borrow_mut() = Some(app.downgrade());
        layer
    });
    cx.spawn(async move |_| {
        let (window, _) = opening.await?;
        Ok((window, app.take().expect("the window was built")))
    })
}

/// Runs the interactive GPUI window attached to live `deckhand-core-serve`.
pub fn run_window(app_args: AppArgs, gui: bool) {
    for note in separate_core_notes(&app_args) {
        eprintln!("Deckhand: {note}");
    }
    let launch = Launch::from_args(app_args);
    let quiet = cfg!(target_os = "macos") && Env::process(TEST_HOOKS).quiet();
    let mut application = gpui_kit::application().with_assets(DeckhandAssets);
    if quiet {
        application = application.with_windowing(gpui_kit::WindowingRequest::Headless); // (on macOS: an app without a Dock icon, which can have windows)
    }
    application.run(move |cx: &mut App| {
        init(cx);
        let (defaults_dir, follow) = host::defaults_dir();
        let data_dir = user_data_dir();
        let user_dir = data_dir.as_ref().map(|dir| dir.join("ui"));
        if let Some(user) = &user_dir
            && let Err(why) = deckhand_shell::install_guides(&defaults_dir, user)
        {
            eprintln!("Deckhand: the guide for changing the window was not written: {why}");
        }
        let watch = if follow { Watch::Everything } else { Watch::UserFiles };
        let setup = Setup { shell: ShellOptions { defaults_dir, user_dir, watch }, data_dir };

        let bounds = Bounds::centered(None, size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(WINDOW_MIN.0), px(WINDOW_MIN.1))),
            focus: !quiet,
            show: !quiet,
            // GPUI's own limits are 30 frames a second while another app is in front, and 60 on a hot
            // Mac: an app tab that is on screen shows every frame. Nothing is drawn that did not change.
            inactive_frame_interval: None,
            thermal_frame_interval: None,
            ..Default::default()
        };

        #[cfg(unix)]
        let links = Links::default();
        #[cfg(unix)]
        quit_with_last_window(links.clone(), cx);
        let opening = open_desk(opts, launch, setup, cx, |app, window, cx| {
            app.start_surfaces(SurfacesOptions::of_this_user((display_fps(window, cx), window.scale_factor()), WINDOW_SIZE), window, cx);
            app.start_menus(cx);
            app.start_machine(Env::process(TEST_HOOKS).autotest(), cx);
            app.watch_editor_file(cx);
        });
        cx.spawn(async move |cx| {
            let (window, app) = match opening.await {
                Ok(opened) => opened,
                Err(err) => {
                    eprintln!("Deckhand: cannot open a window: {err:#}");
                    cx.update(|cx| cx.quit());
                    return;
                }
            };
            #[cfg(target_os = "macos")]
            ask_before_quit(window, app.clone(), cx);
            #[cfg(unix)]
            {
                #[cfg(all(feature = "test-hooks", unix))]
                cx.update(|cx| crate::script_host::start(&Env::process(TEST_HOOKS), window, app.clone(), links.clone(), cx));
                #[cfg(not(all(feature = "test-hooks", unix)))]
                let _ = window;
                cx.update(|cx| start_links(links, app, move |how| CoreDial { gui, first: how }, cx));
            }
            #[cfg(not(unix))]
            let _ = (window, app, gui);
        })
        .detach();
    });
}

/// The local `ui.*_open` and `ui.*_pending` flags that let a panel or dialog paint on frame 1 while the
/// core command is in flight, and cancel cleanly if dismissed before core echoes back.
fn optimistic_open(command: &Value) -> Option<(&'static str, &'static str)> {
    match command["type"].as_str()? {
        "set_focus" => match command["widget"].as_str()? {
            // (what is typed next is for these: the terminal must not get it)
            "palette" => Some(("palette_open", "palette_open_pending")),
            "palette:open_file" => Some(("quick_open", "quick_open_pending")),
            "settings" => Some(("settings_open", "settings_pending")),
            "notifications" => Some(("notifications_open", "notifications_pending")),
            "picker:projects" => Some(("projects_open", "projects_pending")),
            "picker:chats" => Some(("chats_open", "chats_pending")),
            "usage" => Some(("usage_open", "usage_pending")),
            "fleet" => Some(("fleet_open", "fleet_pending")),
            "dry_dock" => Some(("dry_dock_open", "dry_dock_pending")),
            _ => None,
        },
        "set_left_tab" => match command["tab"].as_str()? {
            "all_jobs" | "jobs" => Some(("jobs_open", "jobs_pending")),
            "mods" => Some(("mods_open", "mods_pending")),
            _ => None,
        },
        _ => None,
    }
}

/// The queue of the window's link, or of the last one it had.
#[cfg(unix)]
pub type Links = Rc<RefCell<Arc<BridgeQueue>>>;

/// Begins the window's link, and each one after it that the user asks for (`DeckhandApp::dial_again`).
/// `dialer`: how one is dialled.
#[cfg(unix)]
fn start_links<D: CoreDialer + Send + 'static>(links: Links, app: WeakEntity<DeckhandApp>, dialer: impl Fn(DialHow) -> D + 'static, cx: &mut App) {
    let of = app.clone();
    let dials: Dials = Rc::new(move |how, cx| {
        if of.upgrade().is_none() {
            return; // the window went meanwhile
        }
        let queue = BridgeQueue::new();
        links.replace(queue.clone()).close();
        if let Err(err) = spawn_core_bridge(queue.clone(), dialer(how)) {
            queue.push(BridgeEvent::Disconnected(format!("cannot start the core link: {err}")));
            queue.finish();
        }
        let app = of.clone();
        cx.spawn(async move |cx| follow_bridge(queue, app, cx).await).detach();
    });
    let _ = app.update(cx, |app, _| app.dials = Some(dials.clone()));
    dials(DialHow::Initial, cx);
}

/// A quit from outside goes through the window ([`os::on_quit_event`]).
#[cfg(target_os = "macos")]
fn ask_before_quit(window: AnyWindowHandle, app: WeakEntity<DeckhandApp>, cx: &mut AsyncApp) {
    let (ask, asked) = async_channel::unbounded();
    os::on_quit_event(move || _ = ask.try_send(()));
    cx.spawn(async move |cx| {
        while asked.recv().await.is_ok() {
            let heard = window.update(cx, |_, window, cx| app.update(cx, |app, cx| app.quit_from_outside(window, cx)));
            if !heard.is_ok_and(|heard| heard.is_ok()) {
                cx.update(|cx| cx.quit()); // there is no window to ask in
            }
        }
    })
    .detach();
}

/// Closing the last window ends the core link at once, then the app: on macOS GPUI would keep the
/// process, and with it the core's one window link, with nothing on screen.
#[cfg(unix)]
fn quit_with_last_window(links: Links, cx: &mut App) {
    cx.on_window_closed(move |cx, _| {
        if cx.windows().is_empty() {
            links.borrow().close();
            cx.quit();
        }
    })
    .detach();
}

/// Hands the bridge's events to the app until the bridge ends or the window is gone. The link goes with
/// it: a window that stays open without a core keeps no socket and no threads.
#[cfg(unix)]
async fn follow_bridge(queue: Arc<BridgeQueue>, app: WeakEntity<DeckhandApp>, cx: &mut AsyncApp) {
    while let Some(ev) = queue.next().await {
        if app.update(cx, |app, cx| app.on_bridge(ev, cx)).is_err() {
            break;
        }
    }
    queue.close();
}

/// Runs `deckhand shot`: renders the window through GPUI's offscreen GPU renderer
/// (`render_to_image` — no screen recording permission required), writes a PNG, and exits. With
/// `--panel` it is the shipped shell alone, with nothing of the core's or the user's. Without, its
/// numbers come over the control socket when DECKHAND_SOCKET and DECKHAND_TOKEN are set
/// (populate_shot).
pub fn run_shot(args: &ShotArgs, gui: bool) -> i32 {
    let out = PathBuf::from(args.out.as_deref().unwrap_or(DEFAULT_SHOT_PATH));
    let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: user_data_dir().map(|dir| dir.join("ui")).filter(|dir| args.panel.is_none() && dir.is_dir()), watch: Watch::Nothing };
    let shot = draw_shot(args, shell, |cx, app| {
        #[cfg(unix)]
        if args.panel.is_none() {
            let env = Env::process(TEST_HOOKS);
            let target = deckhand_core_client::ctl::ctl_target(|k| env.get(k));
            populate_shot(cx, app, args.attach, target, || dial_core(DialHow::Initial, SHOT_CONNECT_WAIT, gui));
        }
        #[cfg(not(unix))]
        let _ = (cx, app, gui);
    });
    match shot.and_then(|(image, snap)| save_shot(&image, &out).map(|()| (image.width(), image.height(), snap))) {
        Ok((w, h, snap)) => {
            println!("deckhand shot: {} ({w}x{h}, fulls={}, rev={}, workspaces={}, sessions={})", out.display(), snap.fulls, snap.rev, snap.workspace_count, snap.session_count);
            0
        }
        Err(err) => {
            eprintln!("deckhand shot: {err:#}");
            1
        }
    }
}

fn save_shot(image: &image::RgbaImage, out: &Path) -> anyhow::Result<()> {
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    Ok(image.save(out)?)
}

pub(crate) fn ready<T: 'static>(task: Task<T>) -> T {
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("headless GPUI task did not resolve after run_until_parked"),
    }
}

/// The window off screen, once it settled. `fill`: what is in it.
fn draw_shot(args: &ShotArgs, shell: ShellOptions, fill: impl FnOnce(&mut HeadlessAppContext, &Entity<DeckhandApp>)) -> anyhow::Result<(image::RgbaImage, CoreSnapshot)> {
    #[cfg(all(test, target_os = "macos"))]
    let _gpu = crate::metal_tests::gpu_shared();
    #[cfg(target_os = "macos")]
    let text = Arc::new(gpui_platform_apple::AppleTextSystem::new());
    #[cfg(not(target_os = "macos"))]
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    cx.update(init);
    let (width, height) = args.size.unwrap_or(if args.panel.is_some() { PANEL_SHOT_SIZE } else { SHOT_SIZE });
    let bounds = Bounds { origin: Default::default(), size: size(px(width as f32), px(height as f32)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
    let opening = cx.update(|cx| open_desk(options, Launch::None, Setup { shell, data_dir: None }, cx, |_, _, _| {}));
    cx.run_until_parked();
    let (window, app) = ready(opening)?;
    let app = app.upgrade().ok_or_else(|| anyhow::anyhow!("the window closed"))?;
    fill(&mut cx, &app);
    cx.run_until_parked();
    cx.update(|cx| {
        app.update(cx, |app, cx| {
            if let Some(panel) = &args.panel {
                // (what draws a panel that is not always there is a field of its name, or `<name>_open`)
                let open = [panel.clone(), format!("{panel}_open")].map(|field| (field, true.into()));
                app.shell.update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter(open), cx));
            }
            if args.theme.is_some() || args.dark.is_some() {
                // as if the user had just picked it: the panels say so too
                let mut settings = app.shell.read(cx).views().get("settings").map_or_else(|| json!({}), |view| view.value.clone());
                let now = cx.global::<ActiveTheme>();
                settings["theme"] = args.theme.unwrap_or(&now.theme.name).into();
                settings["appearance"] = if args.dark.unwrap_or(now.appearance == ThemeAppearance::Dark) { "dark" } else { "light" }.into();
                // (the counts may be get_state's, which are in no view)
                let counted = app.snapshot.clone();
                let full = counted.fulls == 0;
                let kind = if full { "view.full" } else { "view.delta" };
                let rev = if full { counted.rev.max(1) } else { counted.rev + 1 };
                app.on_views(full, &json!({ "type": kind, "rev": rev, "views": { "settings": settings } }).to_string(), cx);
                app.snapshot = CoreSnapshot { theme: std::mem::take(&mut app.snapshot.theme), ..counted };
            }
        });
    });
    let mut image = None;
    for _ in 0..SHOT_FRAMES {
        cx.run_until_parked();
        cx.update_window(window, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        })?;
        let now = Some(cx.capture_screenshot(window)?);
        if std::mem::replace(&mut image, now) == image {
            break;
        }
    }
    if let Some(panel) = &args.panel {
        panel_drawn(&cx.read_entity(&app, |app, cx| app.shell.read(cx).state()), panel)?;
    }
    let snap = cx.read_entity(&app, |app, _| app.snapshot.clone());
    Ok((image.expect("drawn at least once"), snap))
}

/// Whether there is such a panel (by its name, or its slot's) and it is right.
fn panel_drawn(state: &Value, name: &str) -> anyhow::Result<()> {
    let panels = state["panels"].as_object().into_iter().flatten().filter(|(own, panel)| *own == name || panel["slot"] == name);
    let mut found = false;
    for (own, panel) in panels {
        found = true;
        let problem = |prefix: &str| {
            let file = format!("{prefix}panels/{own}");
            let in_it = |name: &str| name.strip_prefix(&file).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
            state["problems"].as_object()?.iter().find(|(name, _)| in_it(name))?.1.as_str()
        };
        if let Some(why) = panel["error"].as_str().or_else(|| problem("defaults/")).or_else(|| problem("")) {
            anyhow::bail!("the panel {own}: {why}");
        }
    }
    anyhow::ensure!(found, "there is no panel {name}");
    Ok(())
}

/// The shot's numbers, synchronously (bounded). The core has one window link and the newest wins:
/// it tells the window that had it to quit (window_link.odin's core_attach_window_sock). So a shot
/// only asks get_state over the control socket (target), or shows none; it dials the window's link
/// for `--attach` alone.
#[cfg(unix)]
fn populate_shot(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, attach: bool, target: Option<(String, String)>, dial: impl FnOnce() -> Result<Link, DialError>) {
    if attach {
        return attach_shot(cx, view, dial());
    }
    let (source, snapshot) = match target.map(control_snapshot) {
        None => ("not connected (DECKHAND_SOCKET and DECKHAND_TOKEN are not set)".to_string(), None),
        Some(Ok(snapshot)) => ("read over the control socket".to_string(), Some(snapshot)),
        Some(Err(why)) => {
            eprintln!("deckhand shot: {why}");
            (why, None)
        }
    };
    cx.update(|cx| {
        view.update(cx, |v, cx| {
            v.snapshot = snapshot.unwrap_or_default();
            v.set_connection(ConnectionState::Detached(source), cx);
        });
    });
}

/// get_state over the control socket, as `deckhand --ctl` asks it.
#[cfg(unix)]
fn control_snapshot(target: (String, String)) -> Result<CoreSnapshot, String> {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let status = deckhand_core_client::ctl::ctl_main(&[r#"{"type":"get_state"}"#.to_string()], Some(target), &mut out, &mut err, SHOT_CONNECT_WAIT);
    let replies = String::from_utf8_lossy(&out);
    let snapshot = replies.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()).find_map(|v| CoreSnapshot::from_state(&v["result"]["data"]));
    snapshot.filter(|_| status == 0).ok_or_else(|| {
        let why = String::from_utf8_lossy(&err).trim().to_string();
        if why.is_empty() { "get_state over the control socket gave no workspace state".to_string() } else { why }
    })
}

#[cfg(unix)]
fn attach_shot(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, dialled: Result<Link, DialError>) {
    let link = match dialled {
        Ok(link) => link,
        Err(e) => {
            cx.update(|cx| view.update(cx, |v, cx| v.on_disconnected(e.why, cx)));
            return;
        }
    };
    let info = core_info(&link);
    let transport = Arc::new(link.transport);
    let _ = transport.send_json(&out::view_subscribe(&[]));
    cx.update(|cx| {
        view.update(cx, |v, cx| v.on_connected(info, transport.clone(), cx));
    });

    let deadline = Instant::now() + SHOT_FULL_WAIT;
    while Instant::now() < deadline {
        let left = deadline.saturating_duration_since(Instant::now());
        match transport.recv_timeout(left.min(Duration::from_millis(250))) {
            Ok(Some(first)) => {
                let batch = gather_batch(&transport, first);
                let has_full = cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.on_frames(batch, cx);
                        v.snapshot.fulls > 0
                    })
                });
                if has_full {
                    break;
                }
            }
            Ok(None) => continue,
            Err(_) => break,
        }
    }
    transport.close();
}

#[cfg(unix)]
fn core_info(link: &Link) -> CoreInfo {
    CoreInfo { version: link.hello.version.clone(), generation: link.hello.generation, peer_pid: link.peer.pid, core_id: link.hello.core.clone(), replaced_other_login: link.replaced_other_login }
}

/// How long the first dial is tried again for a core that is only slow, as at a login.
#[cfg(unix)]
const SLOW_START_FOR: Duration = Duration::from_secs(60);

/// Which dial this is (client_core.odin's client_core_connect, client_core_reconnect).
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DialHow {
    /// the first attach: a core that is not this app's is handed over to the bundled one
    Initial,
    /// never a handover: the core that answers is the supervisor's or a successor's
    Reconnect,
    /// never a launch either: the old core, or the supervisor, starts the one that a handover named
    Successor,
    /// as the first, and the core of a newer generation is handed over too
    HandOver,
    /// ...with the core from before the last update, from now on
    Previous,
}

/// The user's folders and this app's environment, for a dial.
#[cfg(unix)]
struct CoreHome {
    env: Env,
    data: PathBuf,
    run: PathBuf,
}

#[cfg(unix)]
impl CoreHome {
    fn of_this_user() -> Result<Self, String> {
        let env = Env::process(TEST_HOOKS);
        let at = folders(&env)?;
        runtime_dir_make(&at)?;
        Ok(Self { env, data: at.data, run: at.run })
    }

    /// Notes that the user wants the core from before the last update, if there still is none that runs.
    /// `ask`: the session holder's supervisor, about its core.
    fn go_back(&self, ask: impl Fn(&str) -> Option<SuperviseStatus>) -> Result<(), String> {
        if ask("status").is_some_and(|st| st.previous && !st.core) {
            core_use_previous_set(&self.data)?;
            ask("use_previous"); // (no answer: the dial launches it itself)
        }
        Ok(())
    }
}

/// What the user can do about a dial that failed for good, if anything (main.odin's init_separate).
/// `ask`: the session holder's supervisor, about its core. `chosen`: the previous core is what failed.
#[cfg(unix)]
fn way_back(e: &DialError, chosen: bool, ask: impl FnOnce() -> Option<SuperviseStatus>) -> Option<CoreQuestion> {
    if e.newer_generation {
        return Some(CoreQuestion::Newer);
    }
    if chosen || e.refused_identity_pid.is_some() {
        return None;
    }
    ask().filter(|st| st.previous && !st.core).map(|st| CoreQuestion::KeepsStopping { crashes: st.crashes })
}

/// Whether the core that did not answer in time is still on its way. `ask`: as `way_back`'s.
#[cfg(unix)]
fn starts(e: &DialError, ask: impl FnOnce() -> Option<SuperviseStatus>) -> bool {
    e.slow && ask().map_or(e.runs, |st| !st.gave_up && (st.core || st.crashes > 0 || e.runs))
}

#[cfg(unix)]
fn dial_core(how: DialHow, start_wait: Duration, gui: bool) -> Result<Link, DialError> {
    use deckhand_core_client::client::{self, CORE_HANDOVER_WAIT, Dial, handover_to};
    use deckhand_core_client::launch::{LaunchSpec, client_core_launch, core_install};
    use deckhand_core_client::paths::core_serve_bin_find;

    let failed = |why: String| DialError { why, ..Default::default() };
    let home = CoreHome::of_this_user().map_err(failed)?;
    if how == DialHow::Previous {
        home.go_back(|op| holder_supervise_ask(&home.run, op)).map_err(failed)?;
    }
    let CoreHome { env, data, run } = home;
    let exe = std::env::current_exe().unwrap_or_default();
    let bundled = core_serve_bin_find(&exe);
    let spec = LaunchSpec { gui, ..Default::default() };

    let mut launch_fn = || client_core_launch(&exe, &run, &data, &env, &spec);
    let launch_opt: Option<client::LaunchFn<'_>> = if bundled.is_some() && how != DialHow::Successor { Some(&mut launch_fn) } else { None };

    let mut dial = Dial::new(&run, os::app_version(), launch_opt);
    dial.env = env.clone();
    dial.start_wait = start_wait;
    match how {
        DialHow::Reconnect => return dial.dial(),
        DialHow::Successor => return dial.dial().and_then(client::successor),
        _ => {}
    }

    let use_previous = core_use_previous_serve(&data).is_some();
    let self_hook = env.hook(Hook::CoreHandover) == "self";
    let newer = std::cell::Cell::new(false);
    let mut ask = |_msg: &str| {
        newer.set(how != DialHow::HandOver);
        !newer.get()
    };
    let mut install = |bin: &Path| core_install(bin, &data, &env);

    client::connect(&mut dial, |link| handover_to(link.skew, use_previous, bundled.as_deref(), self_hook, &mut ask, &mut install), CORE_HANDOVER_WAIT)
        .map_err(|e| DialError { newer_generation: newer.get(), ..e })
}

#[cfg(unix)]
pub enum BridgeEvent {
    Connected(CoreInfo, Arc<Transport>),
    Frames(Vec<OwnedFrame>),
    Reconnecting(String),
    /// the first dial goes on: the core is only slow
    Starting,
    Disconnected(String),
    /// after a Disconnected: what the user can do about it
    Ask(CoreQuestion),
}

#[cfg(unix)]
impl BridgeEvent {
    fn bytes(&self) -> usize {
        match self {
            BridgeEvent::Frames(frames) => frames.iter().map(|f| f.payload.len()).sum(),
            _ => 0,
        }
    }
}

#[cfg(unix)]
#[derive(Default)]
struct QueueState {
    events: VecDeque<BridgeEvent>,
    /// the events' payload bytes
    bytes: usize,
    waker: Option<Waker>,
    /// the link the bridge reads now: a close ends its wait
    transport: Option<Arc<Transport>>,
    /// no more events go in; what is queued still comes out
    closed: bool,
}

#[cfg(unix)]
impl QueueState {
    /// One event always fits an empty queue (a view.full over the whole budget).
    fn room(&self, n: usize) -> bool {
        self.events.is_empty() || (self.events.len() < BRIDGE_MAX_BATCHES && self.bytes + n <= BRIDGE_MAX_BYTES)
    }

    fn check(&self) {
        debug_assert!(self.events.len() <= BRIDGE_MAX_BATCHES);
        debug_assert!(self.bytes <= BRIDGE_MAX_BYTES || self.events.len() == 1, "{} bytes in {} events", self.bytes, self.events.len());
        debug_assert!(!self.events.is_empty() || self.bytes == 0);
    }
}

/// The bounded handoff from the bridge's thread to GPUI's foreground executor: a full queue blocks
/// the bridge (so the link's own backpressure holds), and the UI is woken only through its Waker.
#[cfg(unix)]
#[derive(Default)]
pub struct BridgeQueue {
    st: Mutex<QueueState>,
    /// room came, or the queue closed
    changed: Condvar,
}

#[cfg(unix)]
impl BridgeQueue {
    fn new() -> Arc<Self> {
        Arc::default()
    }

    fn lock(&self) -> MutexGuard<'_, QueueState> {
        self.st.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Queues ev, waiting for room. False: closed, and ev is dropped.
    fn push(&self, ev: BridgeEvent) -> bool {
        let n = ev.bytes();
        let mut st = self.changed.wait_while(self.lock(), |st| !st.closed && !st.room(n)).unwrap_or_else(|e| e.into_inner());
        if st.closed {
            return false;
        }
        st.events.push_back(ev);
        st.bytes += n;
        st.check();
        let waker = st.waker.take();
        drop(st);
        if let Some(w) = waker {
            w.wake();
        }
        true
    }

    /// The link the bridge reads from now on. False: closed meanwhile, and so is the link.
    fn set_transport(&self, transport: &Arc<Transport>) -> bool {
        let mut st = self.lock();
        let old = st.transport.replace(transport.clone());
        let closed = st.closed;
        drop(st);
        drop(old); // its threads are joined: never under the lock
        if closed {
            transport.close();
        }
        !closed
    }

    /// The bridge is done: the owner takes what is queued, then hears the end.
    fn finish(&self) {
        let mut st = self.lock();
        st.closed = true;
        let waker = st.waker.take();
        drop(st);
        self.changed.notify_all();
        if let Some(w) = waker {
            w.wake();
        }
    }

    /// The owner is done: the link closes, and whatever the bridge waits for ends.
    pub fn close(&self) {
        self.finish();
        let transport = self.lock().transport.take();
        if let Some(t) = transport {
            t.close();
        }
    }

    fn is_closed(&self) -> bool {
        self.lock().closed
    }

    /// Closed, and all of it handed on: nothing comes any more.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn is_over(&self) -> bool {
        let st = self.lock();
        st.closed && st.events.is_empty()
    }

    /// Waits d, or until the queue closes.
    fn pause(&self, d: Duration) {
        let _ = self.changed.wait_timeout_while(self.lock(), d, |st| !st.closed);
    }

    /// What is queued, without waiting.
    pub fn try_next(&self) -> Option<BridgeEvent> {
        let mut st = self.lock();
        let ev = st.events.pop_front()?;
        st.bytes -= ev.bytes();
        st.check();
        drop(st);
        self.changed.notify_all();
        Some(ev)
    }

    fn next(self: &Arc<Self>) -> BridgeNext {
        BridgeNext(self.clone())
    }
}

#[cfg(unix)]
struct BridgeNext(Arc<BridgeQueue>);

#[cfg(unix)]
impl Future for BridgeNext {
    type Output = Option<BridgeEvent>;

    fn poll(self: Pin<&mut Self>, cx: &mut std::task::Context<'_>) -> Poll<Self::Output> {
        if let Some(ev) = self.0.try_next() {
            return Poll::Ready(Some(ev));
        }
        let mut st = self.0.lock();
        if !st.events.is_empty() {
            cx.waker().wake_by_ref(); // it came in between
            return Poll::Pending;
        }
        if st.closed {
            return Poll::Ready(None);
        }
        st.waker = Some(cx.waker().clone());
        Poll::Pending
    }
}

/// How the bridge reaches a core and tells the time (tests: their own).
#[cfg(unix)]
trait CoreDialer {
    fn dial(&mut self, how: DialHow) -> Result<Link, DialError>;
    /// The dial this link begins with.
    fn first(&self) -> DialHow {
        DialHow::Initial
    }
    /// Whether this failure is of a core that is only slow to come up ([`starts`]).
    fn starts(&mut self, e: &DialError) -> bool {
        starts(e, || None)
    }
    /// What the user can do about this failure, now that nothing is dialled any more.
    fn way_back(&mut self, _: &DialError) -> Option<CoreQuestion> {
        None
    }
    fn now(&self) -> Instant {
        Instant::now()
    }
    /// Waits d between two turns of the reconnect policy, or until the queue closes.
    fn pause(&mut self, tx: &BridgeQueue, d: Duration) {
        tx.pause(d);
    }
}

#[cfg(unix)]
struct CoreDial {
    gui: bool,
    first: DialHow,
}

#[cfg(unix)]
impl CoreDialer for CoreDial {
    fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
        dial_core(how, CORE_START_WAIT, self.gui)
    }

    fn first(&self) -> DialHow {
        self.first
    }

    fn starts(&mut self, e: &DialError) -> bool {
        starts(e, || holder_supervise_ask(&CoreHome::of_this_user().ok()?.run, "status"))
    }

    fn way_back(&mut self, e: &DialError) -> Option<CoreQuestion> {
        let home = CoreHome::of_this_user().ok()?;
        way_back(e, core_use_previous_serve(&home.data).is_some(), || holder_supervise_ask(&home.run, "status"))
    }
}

#[cfg(unix)]
fn spawn_core_bridge(tx: Arc<BridgeQueue>, mut dialer: impl CoreDialer + Send + 'static) -> std::io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new().name("deckhand-core-link".into()).spawn(move || {
        run_bridge(&tx, &mut dialer);
        tx.finish();
    })
}

/// The link's life (client_core.odin): one attach, then a reconnect whenever the link is lost,
/// until the policy gives up (and what the user can do about it is asked), the core says quit, another viewer takes it, or the window goes.
#[cfg(unix)]
fn run_bridge(tx: &BridgeQueue, dialer: &mut dyn CoreDialer) {
    let (begun, mut how, mut wait) = (dialer.now(), dialer.first(), RECONNECT_BACKOFF);
    let mut lost = loop {
        let e = match attach(tx, dialer, how) {
            Attach::Up(transport) => match pump(tx, &transport, None) {
                Pumped::Lost(why) => break why,
                Pumped::State | Pumped::Stopped => return,
            },
            Attach::NoState(e) if !e.slow => break e.why,
            // no core to begin with (15 s and its launches are in the dial), or one this window can't use
            Attach::NoState(e) | Attach::NotDialled(e) => e,
            Attach::Stopped => return,
        };
        if dialer.now().duration_since(begun) + wait >= SLOW_START_FOR || !dialer.starts(&e) {
            return give_up(tx, dialer, e);
        }
        if !tx.push(BridgeEvent::Starting) {
            return;
        }
        dialer.pause(tx, wait);
        if tx.is_closed() {
            return;
        }
        wait = (wait * 2).min(RECONNECT_BACKOFF_MAX);
        if e.handed_over {
            how = DialHow::Successor;
        } else if how == DialHow::Previous {
            how = DialHow::Initial; // it is chosen by now
        }
    };
    // one for every outage: a link that comes up and drops again spends the same minute's budget
    let mut reconnect = Reconnect::default();
    loop {
        if !tx.push(BridgeEvent::Reconnecting(lost)) {
            return;
        }
        let Some(transport) = redial(tx, dialer, &mut reconnect) else { return };
        lost = match pump(tx, &transport, None) {
            Pumped::Lost(why) => why,
            Pumped::State | Pumped::Stopped => return,
        };
    }
}

#[cfg(unix)]
fn give_up(tx: &BridgeQueue, dialer: &mut dyn CoreDialer, e: DialError) {
    // (this window cannot tell well enough that it is that process still, to stop it itself)
    let quit = |pid| {
        format!(
            "The background core of an earlier Deckhand runs, and does not accept this version. Quit deckhand-core-serve (pid {pid}) in Activity Monitor, then open Deckhand again. Any terminal or agent that the session holder does not keep ends with it"
        )
    };
    if tx.push(BridgeEvent::Disconnected(e.refused_identity_pid.map_or_else(|| e.why.clone(), quit)))
        && let Some(question) = dialer.way_back(&e)
    {
        tx.push(BridgeEvent::Ask(question));
    }
}

/// client_core_tick until the link is up again. None: given up (and said), or stopped.
#[cfg(unix)]
fn redial(tx: &BridgeQueue, dialer: &mut dyn CoreDialer, reconnect: &mut Reconnect) -> Option<Arc<Transport>> {
    let mut last = DialError::default();
    while !tx.is_closed() {
        let mut up = None;
        let mut stopped = false;
        let turn = reconnect.tick(dialer.now(), &mut || match attach(tx, dialer, DialHow::Reconnect) {
            Attach::Up(transport) => {
                up = Some(transport);
                Ok(())
            }
            Attach::Stopped => {
                stopped = true;
                Ok(())
            }
            Attach::NoState(e) => {
                last = DialError::default();
                Err((e.why, false))
            }
            Attach::NotDialled(e) => {
                last = e;
                Err((last.why.clone(), last.timed_out))
            }
        });
        if stopped {
            return None;
        }
        match turn {
            Turn::Reconnected { .. } => return up,
            Turn::GaveUp(why) => {
                give_up(tx, dialer, DialError { why, ..last });
                return None;
            }
            Turn::Retry { why, .. } => {
                if !tx.push(BridgeEvent::Reconnecting(why)) {
                    return None;
                }
            }
            Turn::Wait => {}
        }
        dialer.pause(tx, RECONNECT_BACKOFF); // every backoff is a multiple of it
    }
    None
}

#[cfg(unix)]
enum Attach {
    /// the core's state came: only now is a reconnect one that worked
    Up(Arc<Transport>),
    NotDialled(DialError),
    /// it answered the hello, then sent no state (client_core_subscribe)
    NoState(DialError),
    Stopped,
}

/// One dial and its subscribe, up to the first view.full.
#[cfg(unix)]
fn attach(tx: &BridgeQueue, dialer: &mut dyn CoreDialer, how: DialHow) -> Attach {
    let link = match dialer.dial(how) {
        Ok(link) => link,
        Err(e) => return Attach::NotDialled(e),
    };
    let info = core_info(&link);
    let transport = Arc::new(link.transport);
    let _ = transport.send_json(&out::view_subscribe(&[]));
    if !tx.set_transport(&transport) || !tx.push(BridgeEvent::Connected(info, transport.clone())) {
        return Attach::Stopped;
    }
    match pump(tx, &transport, Some(Instant::now() + CORE_START_WAIT)) {
        Pumped::State => Attach::Up(transport),
        Pumped::Stopped => Attach::Stopped,
        Pumped::Lost(why) => {
            let slow = !transport.is_closed();
            transport.close(); // the core sees the end and lets it go
            Attach::NoState(DialError { why: format!("Deckhand's background core sent no state ({why})"), slow, runs: slow, ..Default::default() })
        }
    }
}

#[cfg(unix)]
enum Pumped {
    /// view.full came (only with state_by)
    State,
    /// never dialled again: the window goes, the core said quit, or another viewer took it
    Stopped,
    Lost(String),
}

/// Hands the link's frames to the UI until it ends; with state_by, until the core's state came,
/// at the latest then. Blocks in the transport's Condvar: nothing polls. After the core's quit it reads
/// on until the core is gone: the answer to the command that made it quit comes behind the request.
#[cfg(unix)]
fn pump(tx: &BridgeQueue, transport: &Transport, state_by: Option<Instant>) -> Pumped {
    let mut quitting = false;
    loop {
        let state_by = state_by.filter(|_| !quitting);
        let wait = state_by.map_or(LINK_IDLE_WAIT, |at| at.saturating_duration_since(Instant::now()));
        let batch = match transport.recv_timeout(wait) {
            Ok(Some(first)) => gather_batch(transport, first),
            Ok(None) if state_by.is_some_and(|at| Instant::now() >= at) => return Pumped::Lost("none within 15 s".into()),
            Ok(None) => continue,
            Err(CloseReason::Local) => return Pumped::Stopped,
            Err(_) if quitting => return Pumped::Stopped,
            Err(reason) => return Pumped::Lost(format!("the core link ended: {}", reason.text())),
        };
        let mut state = false;
        let mut last = false;
        for frame in &batch {
            match link_news(frame) {
                Some(LinkNews::State) => state = true,
                Some(LinkNews::Quit) => quitting = true,
                Some(LinkNews::Last) => last = true,
                None => {}
            }
        }
        if !tx.push(BridgeEvent::Frames(batch)) || last {
            return Pumped::Stopped;
        }
        if state && state_by.is_some() && !quitting {
            return Pumped::State;
        }
    }
}

/// The frames that are there, up to a batch's bounds.
#[cfg(unix)]
fn gather_batch(transport: &Transport, first: OwnedFrame) -> Vec<OwnedFrame> {
    let mut bytes = first.payload.len();
    let mut batch = vec![first];
    while batch.len() < BATCH_MAX_FRAMES
        && bytes < BATCH_MAX_BYTES
        && let Ok(Some(next)) = transport.try_recv()
    {
        bytes += next.payload.len();
        batch.push(next);
    }
    batch
}

/// What a frame says about the link itself. Read on the bridge's thread, before the socket's end
/// is: the UI hears the same frame later, too late to stop a redial.
#[cfg(unix)]
enum LinkNews {
    State,
    /// the core ends, or let this window go: this link is this window's last
    Quit,
    /// viewed_from: so is this one, and the window lets it go
    Last,
}

#[cfg(unix)]
fn link_news(frame: &OwnedFrame) -> Option<LinkNews> {
    if frame.channel != JSON_CHANNEL || frame.kind != Kind::Data as u8 {
        return None;
    }
    let text = std::str::from_utf8(&frame.payload).ok()?;
    if !text.contains(r#""view.full""#) && !text.contains(r#""window.request""#) {
        return None; // most frames: not parsed twice
    }
    match CoreMsg::parse(text).ok()? {
        CoreMsg::ViewFull { .. } => Some(LinkNews::State),
        CoreMsg::WindowRequest { request, .. } => match request.op {
            WindowOp::Quit => Some(LinkNews::Quit),
            WindowOp::ViewedFrom => Some(LinkNews::Last),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn core_snapshot_extracts_live_counts_from_view_store() {
        let mut store = ViewStore::new();
        let full = CoreMsg::parse(
            r#"{
                "type":"view.full",
                "rev":7,
                "views":{
                    "workspaces":{"items":[{"name":"deckhand"},{"cwd":"/tmp/demo"}]},
                    "sessions":{"count":3,"open":[{"id":1},{"id":2},{"id":3}]},
                    "status":{"left_open":false,"host_name":"macbook"},
                    "settings":{"theme":"deckhand"}
                }
            }"#,
        )
        .unwrap();
        store.apply_msg(&full);

        let snap = CoreSnapshot::from_store(&store);
        assert_eq!(snap.rev, 7);
        assert_eq!(snap.fulls, 1);
        assert_eq!(snap.selector_count, 4);
        assert_eq!(snap.workspace_count, 2);
        assert_eq!(snap.workspace_names, vec!["deckhand", "/tmp/demo"]);
        assert_eq!(snap.session_count, 3);
        assert_eq!(snap.open_session_count, 3);
        assert!(!snap.left_open);
        assert_eq!(snap.host_name, "macbook");
        assert_eq!(snap.theme, "deckhand");
    }

    #[test]
    fn check_reads_the_apps_files_and_the_users() {
        const {
            assert!(gpui_kit::GPUI_FAST, "W0-C locks gpui-fast backend");
        }
        let defaults = host::defaults_dir().0;
        let checked = |user: Option<&Path>| {
            let mut errors = Vec::new();
            (check_files(&defaults, user, &mut errors), String::from_utf8(errors).unwrap())
        };
        assert_eq!(checked(None), (0, String::new()));
        let user = tempfile::tempdir().unwrap();
        fixture_panel(user.path(), "mine", "kit_gallery", "div()");
        assert_eq!(checked(Some(user.path())), (0, String::new()));
        std::fs::write(user.path().join("panels/mine/main.js"), "export default class {").unwrap();
        let (status, errors) = checked(Some(user.path()));
        assert!(status == 1 && errors.contains("panels/mine"), "{status}: {errors}");
    }

    /// A panel in the user's folder that draws `body`.
    pub(super) fn fixture_panel(user: &Path, name: &str, slot: &str, body: &str) {
        fixture_view(user, name, slot, "", body);
    }

    /// ...after `init`.
    pub(super) fn fixture_view(user: &Path, name: &str, slot: &str, init: &str, body: &str) {
        let dir = user.join("panels").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("panel.json"), json!({ "slot": slot }).to_string()).unwrap();
        let main = format!(
            "import {{ View, div }} from \"gpui-kit\";\nimport * as ui from \"deckhand-ui\";\nimport * as deckhand from \"deckhand\";\nexport default class extends View {{\n  init(props, cx) {{ {init} }}\n  render(cx) {{ return {body}; }}\n}}\n"
        );
        std::fs::write(dir.join("main.js"), main).unwrap();
    }

    #[test]
    fn core_snapshot_counts_get_state_as_the_views_do() {
        let snap = CoreSnapshot::from_state(&state_json()).unwrap();
        assert_eq!((snap.rev, snap.workspace_count, snap.session_count, snap.open_session_count), (41, 2, 2, 2), "no missing project, no Home, no bare Files session");
        assert_eq!(snap.workspace_names, vec!["Desk", "demo"]);
        assert!(!snap.left_open);
        assert_eq!(snap.theme, "graphite");
        assert_eq!(CoreSnapshot::from_state(&json!({"session": 1})), None, "a pi tab's token: its own session only");
    }

    pub(super) fn state_json() -> Value {
        json!({
            "version": 41,
            "projects": [{"id": 1, "name": "Desk", "label": "deckhand", "cwd": "/p/deckhand"}, {"id": 2, "name": "", "label": "demo", "cwd": "/p/demo"}, {"id": 3, "label": "gone", "missing": true}],
            "open_sessions": [
                {"id": 5, "agent": "pi", "project_id": 1},
                {"id": 6, "agent": "claude", "project_id": 2},
                {"id": 7, "agent": "pi", "project_id": 0, "home": true},
                {"id": 8, "agent": "files", "project_id": 0},
            ],
            "layout": {"left_open": false},
            "settings": {"theme": "graphite"},
        })
    }

    // launch_start's order: pi, else Claude Code, else Codex, else Copilot, else a pi chat.
    #[test]
    fn the_session_dir_starts_is_the_installed_harnesses() {
        let settings = |installed: &[&str]| {
            let list: Vec<Value> = ["agy", "claude", "codex", "copilot", "pi"].iter().map(|id| json!({"id": id, "installed": installed.contains(id)})).collect();
            json!({"harnesses": list})
        };
        let start = |installed: &[&str]| launch_command(3, false, Some(&settings(installed))).unwrap();
        let session = |harness: &str| json!({"type": "new_claude_session", "project_id": 3, "harness": harness});
        let chat = json!({"type": "new_chat", "project_id": 3});
        assert_eq!(start(&["pi", "claude", "codex"]), chat);
        assert_eq!(start(&["copilot", "codex", "claude"]), session("claude"));
        assert_eq!(start(&["copilot", "codex"]), session("codex"));
        assert_eq!(start(&["copilot"]), session("copilot"));
        assert_eq!(start(&["agy"]), chat);
        assert_eq!(launch_command(3, false, None), None);
        assert_eq!(launch_command(3, false, Some(&json!({"harnesses": []}))), None, "not gathered yet");
        let asking = json!({"harnesses": [{"id": "claude", "installed": true}, {"id": "pi", "installed": true, "pending": true}]});
        assert_eq!(launch_command(3, false, Some(&asking)), None, "the login shell is still asked about pi");
        assert_eq!(launch_command(3, true, Some(&asking)), Some(session("claude")), "--claude waits for nothing");
        assert_eq!(launch_command(3, true, None), Some(session("claude")));
    }

    #[test]
    fn arguments_only_an_in_process_core_reads_are_said() {
        assert!(separate_core_notes(&AppArgs { dir: Some("/p".into()), claude: true, ..Default::default() }).is_empty());
        let notes = separate_core_notes(&AppArgs { fresh: true, token_kind: Some("script".into()), ..Default::default() });
        assert_eq!(notes.len(), 2);
        assert!(notes[0].starts_with("--fresh") && notes[1].starts_with("--print-token script"), "{notes:?}");
    }
}

/// The bridge, the window and the shot over real Unix sockets.
#[cfg(all(test, unix))]
mod link_tests {
    use std::cell::Cell;
    use std::collections::BTreeSet;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::sync::mpsc;

    use deckhand_editor::settings::Autosave;
    use deckhand_terminal::snapshot::{self, SnapshotMeta};
    use deckhand_wire::facts::{MdFacts, PaneFact, TabFacts};
    use deckhand_wire::hello::HelloReply;
    use deckhand_wire::skew::Skew;
    use deckhand_wire::transport::Options;
    use deckhand_wire::trust::Peer;
    use gpui_kit::{InputEvent as _, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, NoopTextSystem, Pixels, Point, WindowVisibility};

    use super::tests::state_json;
    use super::*;

    // ---- a core's end of a link ----

    const VIEW_FULL: &str = r#"{"v":1,"type":"view.full","rev":3,"views":{"status":{"left_open":true}}}"#;
    const QUIT: &str = r#"{"v":1,"type":"window.request","id":"","request":{"op":"quit","text":"another Deckhand window attached"}}"#;
    const VIEWED_FROM: &str = r#"{"v":1,"type":"window.request","id":"","request":{"op":"viewed_from","text":"studio"}}"#;

    fn json_frame(text: &str) -> OwnedFrame {
        OwnedFrame { channel: JSON_CHANNEL, kind: Kind::Data as u8, payload: text.as_bytes().to_vec() }
    }

    fn link_over(sock: UnixStream) -> Link {
        let transport = Transport::open(Box::new(sock), Options::default()).unwrap();
        Link { transport, hello: HelloReply::default(), skew: Skew::Ok, peer: Peer::default(), replaced_other_login: false }
    }

    /// A link whose core sent these messages already, and the core's end.
    fn core_that_said(messages: &[&str]) -> (Link, UnixStream) {
        let (window, mut core) = UnixStream::pair().unwrap();
        let mut bytes = Vec::new();
        for m in messages {
            deckhand_wire::frame::encode(&mut bytes, JSON_CHANNEL, Kind::Data, m.as_bytes());
        }
        core.write_all(&bytes).unwrap();
        (link_over(window), core)
    }

    fn dial_error(why: &str, timed_out: bool) -> DialError {
        DialError { why: why.into(), timed_out, ..Default::default() }
    }

    /// Dials by script (the call's number, from 0) on a clock that only `pause` moves.
    struct ScriptedDialer<F> {
        script: F,
        started: Instant,
        paused: Duration,
        /// each dial, and the clock's ms at it
        dials: Vec<(DialHow, u64)>,
        /// what the session holder's supervisor says of its core
        supervisor: Option<SuperviseStatus>,
        /// how long a dial that fails takes on that clock
        takes: Duration,
    }

    impl<F: FnMut(usize) -> Result<Link, DialError>> ScriptedDialer<F> {
        fn new(script: F) -> Self {
            Self { script, started: Instant::now(), paused: Duration::ZERO, dials: Vec::new(), supervisor: None, takes: Duration::ZERO }
        }
    }

    impl<F: FnMut(usize) -> Result<Link, DialError>> CoreDialer for ScriptedDialer<F> {
        fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
            self.dials.push((how, self.paused.as_millis() as u64));
            assert!(self.dials.len() <= 20, "dialled without end: {:?}", self.dials);
            (self.script)(self.dials.len() - 1).inspect_err(|_| self.paused += self.takes)
        }
        fn starts(&mut self, e: &DialError) -> bool {
            starts(e, || self.supervisor.clone())
        }
        fn way_back(&mut self, e: &DialError) -> Option<CoreQuestion> {
            way_back(e, false, || self.supervisor.clone())
        }
        fn now(&self) -> Instant {
            self.started + self.paused
        }
        fn pause(&mut self, _: &BridgeQueue, d: Duration) {
            self.paused += d;
        }
    }

    /// A core that says these and ends the connection once the window's subscribe is in. (It closes:
    /// macOS can lose the end of a half-closed Unix socket under a read that already waits.)
    fn says_and_drops(messages: &[&str]) -> Result<Link, DialError> {
        let (link, mut core) = core_that_said(messages);
        std::thread::spawn(move || core.read(&mut [0; 256]));
        Ok(link)
    }

    /// Runs the bridge to its end; its events, by kind (and the reason it was cut off for).
    fn bridge_events<F: FnMut(usize) -> Result<Link, DialError>>(dialer: &mut ScriptedDialer<F>) -> Vec<String> {
        let queue = BridgeQueue::new();
        run_bridge(&queue, dialer);
        queue.finish();
        std::iter::from_fn(|| match poll_queue(&queue) {
            Poll::Ready(ev) => ev,
            Poll::Pending => panic!("a finished queue is never pending"),
        })
        .map(|ev| match ev {
            BridgeEvent::Connected(..) => "connected".into(),
            BridgeEvent::Frames(_) => "frames".into(),
            BridgeEvent::Reconnecting(_) => "reconnecting".into(),
            BridgeEvent::Starting => "starting".into(),
            BridgeEvent::Disconnected(why) => format!("disconnected: {why}"),
            BridgeEvent::Ask(question) => format!("asks: {question:?}"),
        })
        .collect()
    }

    fn poll_queue(queue: &Arc<BridgeQueue>) -> Poll<Option<BridgeEvent>> {
        std::pin::pin!(queue.next()).poll(&mut std::task::Context::from_waker(Waker::noop()))
    }

    // ---- the bridge ----

    // The core says quit or viewed_from and ends the connection in the same breath: never a redial,
    // which would take the view back. Also before its state came, and on a reconnected link.
    #[test]
    fn quit_and_viewed_from_never_reconnect() {
        for last in [QUIT, VIEWED_FROM] {
            for messages in [&[VIEW_FULL, last][..], &[last][..]] {
                let mut dialer = ScriptedDialer::new(|_| says_and_drops(messages));
                let events = bridge_events(&mut dialer);
                assert_eq!(dialer.dials, [(DialHow::Initial, 0)], "{messages:?}");
                assert_eq!((events.first().unwrap().as_str(), events.last().unwrap().as_str()), ("connected", "frames"), "the UI hears it last: {events:?}");
                assert!(!events.contains(&"reconnecting".to_string()), "{events:?}");

                let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { says_and_drops(messages) });
                bridge_events(&mut dialer);
                assert_eq!(dialer.dials, [(DialHow::Initial, 0), (DialHow::Reconnect, 0)], "{messages:?} on a reconnected link");
            }
        }
        // another request says nothing about the link: that one is dialled again
        let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL, &QUIT.replace("\"quit\"", "\"sound\"")]) } else { says_and_drops(&[QUIT]) });
        bridge_events(&mut dialer);
        assert_eq!(dialer.dials.len(), 2);
    }

    // The core tells the window to quit before it answers the quit command: what comes until it closes
    // the link is still handed on.
    #[test]
    fn a_quits_answer_is_heard_after_it() {
        let (link, mut core) = core_that_said(&[VIEW_FULL, QUIT]);
        let answered = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(100)); // (never one batch with the quit)
            let mut answer = Vec::new();
            deckhand_wire::frame::encode(&mut answer, JSON_CHANNEL, Kind::Data, br#"{"type":"result","id":"q","request_id":1,"result":{"ok":true}}"#);
            core.write_all(&answer)
        });
        let queue = BridgeQueue::new();
        let mut only = Some(link);
        run_bridge(&queue, &mut ScriptedDialer::new(|_| only.take().ok_or_else(|| dial_error("dialled again", true))));
        queue.finish();
        answered.join().unwrap().unwrap();
        let heard = std::iter::from_fn(|| queue.try_next()).any(|event| matches!(event, BridgeEvent::Frames(frames) if frames.iter().any(|f| f.payload.starts_with(br#"{"type":"result""#))));
        assert!(heard);
    }

    // What can be done about a core that does not come up is asked once, after the window said that there is none.
    #[test]
    fn a_dial_that_fails_for_good_asks_what_can_be_done() {
        let status = |core, previous| Some(SuperviseStatus { core, crashes: 6, gave_up: true, previous });
        let newer = DialError { newer_generation: true, ..dial_error("no", false) };
        for (error, supervisor, asks) in [
            (dial_error("no", true), status(false, true), Some(CoreQuestion::KeepsStopping { crashes: 6 })),
            (dial_error("no", true), status(false, false), None), // no earlier core to go to
            (dial_error("no", true), status(true, true), None),   // it runs: this window has another trouble
            (dial_error("no", true), None, None),
            (newer, None, Some(CoreQuestion::Newer)),
        ] {
            let mut want = vec!["disconnected: no".to_string()];
            want.extend(asks.map(|question| format!("asks: {question:?}")));
            let mut dialer = ScriptedDialer { supervisor: supervisor.clone(), ..ScriptedDialer::new(|_| Err(error.clone())) };
            assert_eq!(bridge_events(&mut dialer), want, "to begin with");
            let mut dialer = ScriptedDialer { supervisor, ..ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { Err(error.clone()) }) };
            let events = bridge_events(&mut dialer);
            assert_eq!(events.iter().filter(|e| e.starts_with("asks")).count(), want.len() - 1, "a core that was there: {events:?}");
            assert!(events.ends_with(&want[1..]), "{events:?}");
        }
        // the one that was chosen, and failed too, is not offered again
        assert_eq!(way_back(&dial_error("no", true), true, || status(false, true)), None);

        // one from before the app identifier changed is the user's to end: which it is is said
        let refused = DialError { refused_identity_pid: Some(4711), ..dial_error("no", false) };
        let mut dialer = ScriptedDialer { supervisor: status(false, true), ..ScriptedDialer::new(|_| Err(refused.clone())) };
        let events = bridge_events(&mut dialer);
        assert!(matches!(&events[..], [said] if said.contains("(pid 4711)") && said.contains("session holder does not keep ends")), "{events:?}");
    }

    // At a login the core can take longer than a dial waits: the window goes on, says that it starts, and gives
    // up after a minute. What no time can help keeps its answer.
    #[test]
    fn a_core_that_is_only_slow_is_waited_for() {
        let slow = |runs| DialError { slow: true, runs, ..dial_error("no", true) };
        let status = |core, crashes, gave_up| Some(SuperviseStatus { core, crashes, gave_up, previous: true });
        let takes = CORE_START_WAIT;
        for (runs, supervisor) in [(true, None), (true, status(false, 0, false)), (false, status(true, 0, false)), (false, status(false, 2, false))] {
            let script = |n: usize| if n < 3 { Err(slow(runs)) } else { says_and_drops(&[VIEW_FULL, QUIT]) };
            let mut dialer = ScriptedDialer { supervisor: supervisor.clone(), takes, ..ScriptedDialer::new(script) };
            assert_eq!(bridge_events(&mut dialer)[..4], ["starting", "starting", "starting", "connected"], "{runs} {supervisor:?}");
            assert_eq!(dialer.dials, [0, 15_250, 30_750, 46_750].map(|at| (DialHow::Initial, at)), "each wait is twice the one before");

            let mut dialer = ScriptedDialer { supervisor: supervisor.clone(), takes, ..ScriptedDialer::new(|_| Err(slow(runs))) };
            let events = bridge_events(&mut dialer);
            assert_eq!((dialer.dials.len(), &events[..4]), (4, &["starting", "starting", "starting", "disconnected: no"].map(String::from)[..]), "it never comes");
            // one that listens and says nothing is dialled more often, and no longer
            let mut dialer = ScriptedDialer { supervisor, takes: Duration::from_millis(5_050), ..ScriptedDialer::new(|_| Err(slow(runs))) };
            bridge_events(&mut dialer);
            let last = dialer.dials.last().unwrap().1;
            assert!((50_000..60_000).contains(&last), "{:?}", dialer.dials);
        }
        // the choice of the previous core is made once
        struct Chosen<F>(ScriptedDialer<F>);
        impl<F: FnMut(usize) -> Result<Link, DialError>> CoreDialer for Chosen<F> {
            fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
                self.0.dial(how)
            }
            fn first(&self) -> DialHow {
                DialHow::Previous
            }
            fn starts(&mut self, e: &DialError) -> bool {
                self.0.starts(e)
            }
            fn pause(&mut self, tx: &BridgeQueue, d: Duration) {
                self.0.pause(tx, d);
            }
        }
        let mut dialer = Chosen(ScriptedDialer::new(|n| if n == 0 { Err(slow(true)) } else { says_and_drops(&[VIEW_FULL, QUIT]) }));
        run_bridge(&BridgeQueue::new(), &mut dialer);
        assert_eq!(dialer.0.dials, [(DialHow::Previous, 0), (DialHow::Initial, 250)]);

        // a handover's successor is the old core's to start, or the supervisor's: it is waited for and never launched here
        let successor = DialError { handed_over: true, ..slow(false) };
        let script = |n| match n {
            0 => Err(successor.clone()),
            1 => Err(slow(false)),
            _ => says_and_drops(&[VIEW_FULL, QUIT]),
        };
        let mut dialer = ScriptedDialer { supervisor: status(false, 2, false), ..ScriptedDialer::new(script) };
        bridge_events(&mut dialer);
        assert_eq!(dialer.dials, [(DialHow::Initial, 0), (DialHow::Successor, 250), (DialHow::Successor, 750)]);

        let refused = DialError { refused_identity_pid: Some(4711), ..dial_error("no", false) };
        let newer = DialError { newer_generation: true, ..dial_error("no", false) };
        for (error, supervisor) in [
            (refused, status(true, 0, false)),
            (newer, status(true, 0, false)),
            (dial_error("no", true), status(true, 0, false)), // it says why it does not start
            (slow(true), status(false, 6, true)),             // crashed for good
            (slow(false), status(false, 0, false)),           // nothing starts one
            (slow(false), None),
        ] {
            let mut dialer = ScriptedDialer { supervisor: supervisor.clone(), ..ScriptedDialer::new(|_| Err(error.clone())) };
            assert!(bridge_events(&mut dialer)[0].starts_with("disconnected"), "{error:?} {supervisor:?}");
            assert_eq!(dialer.dials.len(), 1);
        }
    }

    /// A window whose dials all fail, or end, as `script` says, and how each was dialled.
    struct Dialling {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        view: Entity<DeckhandApp>,
        dialled: Arc<Mutex<Vec<DialHow>>>,
    }

    impl Dialling {
        fn new(script: fn() -> Result<Link, DialError>) -> Self {
            struct Dialer(DialHow, fn() -> Result<Link, DialError>, Arc<Mutex<Vec<DialHow>>>);
            impl CoreDialer for Dialer {
                fn dial(&mut self, how: DialHow) -> Result<Link, DialError> {
                    self.2.lock().unwrap().push(how);
                    (self.1)()
                }
                fn first(&self) -> DialHow {
                    self.0
                }
                fn way_back(&mut self, e: &DialError) -> Option<CoreQuestion> {
                    way_back(e, false, || Some(SuperviseStatus { previous: true, ..Default::default() }))
                }
            }
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            let dialled = Arc::<Mutex<Vec<DialHow>>>::default();
            let (all, app) = (dialled.clone(), view.downgrade());
            cx.update(|cx| start_links(Links::default(), app, move |how| Dialer(how, script, all.clone()), cx));
            Self { cx, handle, view, dialled }
        }

        /// Once the link has ended for the n-th time: how each was dialled.
        fn ended(&mut self, n: usize) -> Vec<DialHow> {
            let deadline = Instant::now() + Duration::from_secs(60);
            let over = |v: &DeckhandApp| matches!(v.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_));
            while self.dialled.lock().unwrap().len() < n || !self.cx.read_entity(&self.view, |v, _| over(v)) {
                assert!(Instant::now() < deadline, "{:?}", self.dialled.lock().unwrap());
                self.cx.run_until_parked();
                std::thread::sleep(Duration::from_millis(1));
            }
            draw(&mut self.cx, self.handle);
            self.dialled.lock().unwrap().clone()
        }

        fn run(&mut self, id: &str) {
            let action = deckhand_kit::action(id).unwrap();
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(action, None, cx)));
            draw(&mut self.cx, self.handle);
        }
    }

    // It is dialled another way only because the user said so in Deckhand's own prompt.
    #[test]
    fn only_a_yes_dials_another_way() {
        let newer = || Err(DialError { newer_generation: true, ..dial_error("no", false) });
        let rows: [(fn() -> _, CoreQuestion, DialHow); 2] =
            [(newer, CoreQuestion::Newer, DialHow::HandOver), (|| Err(dial_error("no", true)), CoreQuestion::KeepsStopping { crashes: 0 }, DialHow::Previous)];
        for (script, question, how) in rows {
            let key = Some(Prompt::Core(question).key());
            for yes in [false, true] {
                let mut d = Dialling::new(script);
                assert_eq!(d.ended(1), [DialHow::Initial]);
                let deadline = Instant::now() + Duration::from_secs(20);
                while prompt(&d.cx, &d.view).is_none() && Instant::now() < deadline {
                    d.ended(1); // (the question comes after the end)
                }
                assert_eq!(prompt(&d.cx, &d.view), key);
                answer(&mut d.cx, d.handle, &d.view, if yes { Choice::Approve } else { Choice::Cancel });
                if yes {
                    assert_eq!(d.ended(2), [DialHow::Initial, how]);
                } else {
                    d.cx.run_until_parked();
                    assert_eq!((d.ended(1).len(), prompt(&d.cx, &d.view)), (1, None));
                }
            }
        }
    }

    // One offer for each time that no core comes up, whatever came of it: the choice may not even be on disk.
    #[test]
    fn the_previous_core_is_offered_once_for_each_outage() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let fails = |cx: &mut HeadlessAppContext| {
            for event in [BridgeEvent::Disconnected("no".into()), BridgeEvent::Ask(CoreQuestion::KeepsStopping { crashes: 6 })] {
                cx.update(|cx| view.update(cx, |v, cx| v.on_bridge(event, cx)));
            }
            draw(cx, handle);
            prompt(cx, &view).is_some()
        };
        for choice in [Choice::Approve, Choice::Cancel] {
            assert!(fails(&mut cx));
            answer(&mut cx, handle, &view, choice);
            assert!(!fails(&mut cx), "{choice:?}");
            let _link = AppLink::connect(&mut cx, &view);
            assert!(!fails(&mut cx), "one that said nothing did not run");
            let _link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[VIEW_FULL]);
        }
    }

    #[test]
    fn a_view_that_was_taken_is_taken_back_by_the_user_alone() {
        let mut d = Dialling::new(|| says_and_drops(&[VIEW_FULL, VIEWED_FROM]));
        assert_eq!(d.ended(1), [DialHow::Initial]);
        d.cx.advance_clock(Duration::from_secs(120));
        assert_eq!(d.ended(1).len(), 1, "never by itself");
        let palette = |d: &Dialling| d.cx.read_entity(&d.view, |v, cx| v.shell.read(cx).ui("palette_open"));
        assert_ne!(palette(&d), Some(json!(true)));
        d.run("palette");
        assert_eq!(palette(&d), Some(json!(true)), "with no core to have its focus on it");
        d.run("take_back");
        assert_eq!(d.ended(2), [DialHow::Initial, DialHow::Reconnect]);

        let mut lost = Dialling::new(|| Err(dial_error("no", false)));
        lost.ended(1);
        lost.run("take_back");
        assert_eq!(lost.ended(1).len(), 1, "nobody has it");
        lost.run("connect_again");
        assert_eq!(lost.ended(2), [DialHow::Initial; 2], "as when Deckhand opens");

        // the window closes on the way there: nothing is started behind it
        let Dialling { mut cx, handle, view, dialled } = lost;
        let (dials, app) = (cx.read_entity(&view, |v, _| v.dials.clone().unwrap()), view.downgrade());
        drop(view);
        cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
        cx.run_until_parked();
        assert!(app.upgrade().is_none());
        cx.update(|cx| dials(DialHow::Initial, cx));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(dialled.lock().unwrap().len(), 2);
    }

    /// Folders of a core as `deckhand-core-serve install` leaves them, with this many versions.
    fn core_versions(data: &Path, count: usize) {
        use deckhand_core_client::paths::{CORE_CURRENT, CORE_PREVIOUS, core_serve_rel, core_versions_dir};
        let versions = core_versions_dir(data);
        for (link, key) in [(CORE_CURRENT, "two"), (CORE_PREVIOUS, "one")].into_iter().take(count) {
            let serve = versions.join(key).join(core_serve_rel());
            std::fs::create_dir_all(serve.parent().unwrap()).unwrap();
            std::fs::write(serve, "").unwrap();
            std::os::unix::fs::symlink(key, versions.join(link)).unwrap();
        }
    }

    #[test]
    fn the_core_before_the_last_update_is_used_by_a_yes() {
        let handover = json!({ "type": "core_handover", "to": "previous" });
        for (choice, want) in [(Choice::Approve, vec![handover]), (Choice::Cancel, vec![])] {
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            let link = AppLink::connect(&mut cx, &view);
            link.sent();
            cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("use_previous_core").unwrap(), None, cx)));
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), Some(Prompt::Core(CoreQuestion::GoBack { ends: 0 }).key()));
            assert!(commands(&link.sent()).is_empty(), "nothing before the answer");
            answer(&mut cx, handle, &view, choice);
            assert_eq!(commands(&link.sent()), want);
        }

        // what ends with the core is counted, as the core counts it (quit_would_stop)
        let mut desk = Desk::new(json!([[1, "shell_tab", {}]]));
        let tab = |id: u64, machine: u64, kind: &str, status: &str, held: bool| json!({ "id": id, "machine": machine, "kind": { kind: {} }, "status": status, "live": { "held": held } });
        let tabs = json!([
            tab(1, 0, "shell_tab", "running", true),
            tab(2, 0, "shell_tab", "running", false),
            tab(3, 0, "pi_tab", "running", false),
            tab(4, 0, "shell_tab", "exited", false),
            tab(5, 0, "editor_tab", "running", false),
            tab(6, 2, "shell_tab", "running", false),
        ]);
        for (keeps, ends) in [(true, 2), (false, 3)] {
            let state = json!({ "sessions": { "open_sessions": [{ "id": 1, "active_tab": 1 }], "current_session": 1 }, "tabs:1": tabs, "settings": { "settings": { "keep_sessions": keeps } } });
            hear(&mut desk.cx, &desk.view, &[&json!({ "type": "state.full", "state": state }).to_string()]);
            assert_eq!(desk.cx.read_entity(&desk.surfaces, |s, _| s.ends_with_core()), ends, "{keeps}");
        }

        // it is counted again when the user says yes: for more than was said, they are asked anew
        let run = |desk: &mut Desk, running: usize| {
            let tabs: Vec<Value> = (1..=running as u64).map(|id| tab(id, 0, "shell_tab", "running", false)).collect();
            hear(&mut desk.cx, &desk.view, &[&json!({ "type": "state.delta", "sections": { "tabs:1": tabs } }).to_string()]);
            desk.settle();
        };
        let asked = |desk: &Desk| desk.cx.read_entity(&layer(&desk.cx, &desk.view), |l, _| l.current().cloned());
        let goes_back = |sent: &[Value]| sent.iter().filter(|c| c["type"] == "core_handover").count();
        run(&mut desk, 1);
        desk.run("use_previous_core");
        assert_eq!(asked(&desk), Some(Prompt::Core(CoreQuestion::GoBack { ends: 1 })));
        run(&mut desk, 3);
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
        assert_eq!((goes_back(&desk.settle()), asked(&desk)), (0, Some(Prompt::Core(CoreQuestion::GoBack { ends: 3 }))));
        run(&mut desk, 2); // fewer is no news
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Approve);
        assert_eq!((goes_back(&commands(&desk.link.sent())), asked(&desk)), (1, None));
        // and the next core may have others: what was asked before it is no question any more
        desk.run("use_previous_core");
        assert!(asked(&desk).is_some());
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        draw(&mut desk.cx, desk.handle);
        assert_eq!(asked(&desk), None);

        // with no core to ask, the dial does it: the choice is on disk, and stays
        let data = tempfile::Builder::new().prefix("dh").tempdir_in("/tmp").unwrap();
        let home = CoreHome { env: Env::fixed(false, &[]), data: data.path().to_owned(), run: data.path().join("run") };
        let holds = || deckhand_core_client::paths::core_use_previous_serve(data.path()).is_some();
        core_versions(data.path(), 1);
        let status = |core, previous| Some(SuperviseStatus { core, previous, ..Default::default() });
        assert!(home.go_back(|_| status(false, true)).is_err() && !holds(), "there is none");
        std::fs::remove_dir_all(deckhand_core_client::paths::core_versions_dir(data.path())).unwrap();
        core_versions(data.path(), 2);
        // the answer may come late: a core runs by now, or nobody knows
        for now in [status(true, true), status(false, false), None] {
            let asked = RefCell::new(Vec::new());
            let ask = |op: &str| {
                asked.borrow_mut().push(op.to_owned());
                now.clone()
            };
            home.go_back(ask).unwrap();
            assert_eq!((holds(), asked.into_inner()), (false, vec!["status".to_owned()]));
        }
        home.go_back(|_| status(false, true)).unwrap();
        assert!(holds());
    }

    #[test]
    fn a_core_in_place_of_one_from_an_earlier_login_is_said() {
        for replaced in [false, true] {
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            let _link = AppLink::connect_to(CoreInfo { replaced_other_login: replaced, ..Default::default() }, &mut cx, &view);
            draw(&mut cx, handle);
            let toasts = cx.update_window(handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap();
            assert_eq!(toasts, usize::from(replaced));
        }
    }

    // One question for each holder there is, whatever else the core says; and only the user's answer stops it.
    #[test]
    fn a_holder_from_another_build_is_asked_about_once() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let ask = |kind: &str, pid: i64| {
            let sections = json!({ "confirmations": { "pending_confirmations": [], "holder_ask": { "pid": pid, "sessions": 2 } } });
            json!({ "type": kind, (if kind == "state.full" { "state" } else { "sections" }): sections }).to_string()
        };
        let asked = Some(Prompt::Core(CoreQuestion::OtherHolder { pid: 0, sessions: 0 }).key());
        let mut link = AppLink::connect(&mut cx, &view);
        link.sent();
        let hears = |cx: &mut HeadlessAppContext, message: String| {
            hear(cx, &view, &[&message]);
            draw(cx, handle);
            prompt(cx, &view)
        };
        assert_eq!(hears(&mut cx, ask("state.full", 0)), None);
        assert_eq!(hears(&mut cx, ask("state.delta", 41)), asked);
        assert!(commands(&link.sent()).is_empty());
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert_eq!(commands(&link.sent()), [json!({ "type": "holder_replace", "stop": false })]);
        assert_eq!(hears(&mut cx, ask("state.delta", 41)), None, "it was answered");
        // the link goes before the core said that it has the answer: it is asked again, and not told by itself
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        link = AppLink::connect(&mut cx, &view);
        assert_eq!(hears(&mut cx, ask("state.full", 41)), asked);
        assert!(commands(&link.sent()).is_empty());
        // and so it is when the core does not take it
        answer(&mut cx, handle, &view, Choice::Approve);
        let sent = link.sent().into_iter().find(|m| m["type"] == "command").unwrap();
        assert_eq!(hears(&mut cx, json!({ "type": "result", "id": sent["id"], "result": { "ok": false, "error": "no" } }).to_string()), asked);
        assert!(commands(&link.sent()).is_empty());

        // it is there to ask about only while the core asks
        assert_eq!(hears(&mut cx, ask("state.delta", 42)), asked);
        assert_eq!(hears(&mut cx, ask("state.delta", 0)), None);
        assert_eq!(hears(&mut cx, ask("state.delta", 42)), asked);
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        draw(&mut cx, handle);
        assert_eq!(prompt(&cx, &view), None);
        link = AppLink::connect(&mut cx, &view);
        link.sent();
        assert_eq!(hears(&mut cx, ask("state.full", 42)), asked, "nobody answered");
        answer(&mut cx, handle, &view, Choice::Approve);
        assert_eq!(commands(&link.sent()), [json!({ "type": "holder_replace", "stop": true })]);
    }

    // A development build's: the core says when it can.
    #[test]
    fn the_session_holder_that_was_just_built_takes_over() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        let can = |desk: &mut Desk, can: bool| {
            hear(&mut desk.cx, &desk.view, &[&json!({ "type": "state.delta", "sections": { "live": { "live": { "holder_restart": can } } } }).to_string()]);
            desk.settle();
        };
        assert_eq!((desk.enabled(&["restart_session_holder"]), desk.run("restart_session_holder")), (vec![false], vec![]));
        can(&mut desk, true);
        assert_eq!((desk.enabled(&["restart_session_holder"]), desk.ui("holder_restart")), (vec![true], json!(true)));
        let action = deckhand_kit::action("restart_session_holder").unwrap();
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.run_action(action, None, cx)));
        let sent = desk.link.sent();
        assert!(sent.iter().any(|m| m["type"] == "window.command" && m["command"]["holder_restart"].is_object()), "{sent:?}");
        can(&mut desk, false);
        assert_eq!((desk.enabled(&["restart_session_holder"]), desk.ui("holder_restart")), (vec![false], json!(false)));
    }

    // Another viewer took the core, or it went for good: the socket and its threads go with the last
    // event, though the window stays open and the queue with it.
    #[test]
    fn a_link_that_is_over_is_let_go_while_the_window_stays() {
        for (messages, over) in [(&[VIEW_FULL, VIEWED_FROM][..], ConnectionState::ViewedElsewhere("Viewed from studio".into())), (&[VIEW_FULL][..], ConnectionState::Disconnected("gone".into()))] {
            let (mut cx, handle, view) = open_app(Launch::None);
            let queue = BridgeQueue::new();
            run_bridge(&queue, &mut ScriptedDialer::new(|n| if n == 0 { says_and_drops(messages) } else { Err(dial_error("gone", true)) }));
            queue.finish();
            let transport = Arc::downgrade(queue.lock().transport.as_ref().expect("it dialled"));
            cx.update(|cx| {
                let (queue, app) = (queue.clone(), view.downgrade());
                cx.spawn(async move |cx| follow_bridge(queue, app, cx).await).detach();
            });
            cx.run_until_parked();
            cx.read_entity(&view, |v, _| assert_eq!((&v.connection, v.snapshot.fulls), (&over, 1), "every event was handed on"));
            assert!(transport.upgrade().is_none(), "{over:?}: dropped, so closed and its threads joined");
            assert!(cx.update_window(handle, |_, _, _| ()).is_ok(), "the window is open");
        }
    }

    // A core that attaches the window and drops it, over and over: RECONNECTS_MAX in the minute,
    // then given up, with only the first dial an attach (its handover).
    #[test]
    fn a_core_that_attaches_and_drops_spends_the_reconnect_budget() {
        let mut dialer = ScriptedDialer::new(|_| says_and_drops(&[VIEW_FULL]));
        let events = bridge_events(&mut dialer);
        let mut want = vec![(DialHow::Initial, 0)];
        want.extend([(DialHow::Reconnect, 0); deckhand_core_client::client::RECONNECTS_MAX as usize]);
        assert_eq!(dialer.dials, want);
        assert!(events.last().unwrap().starts_with("disconnected: it tried to reach its background core 6 times in a minute"), "{events:?}");
    }

    // One that says its hello but sends no state has not attached (client_core_subscribe): each try
    // waits twice as long as the one before, as a dial that fails does.
    #[test]
    fn failed_reconnects_back_off_and_give_up() {
        let no_state: fn(usize) -> Result<Link, DialError> = |n| says_and_drops(if n == 0 { &[VIEW_FULL] } else { &[] });
        let refused: fn(usize) -> Result<Link, DialError> = |n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { Err(dial_error("the background core refused this window", false)) };
        for (script, why) in [(no_state, "Deckhand's background core sent no state"), (refused, "the background core refused this window")] {
            let mut dialer = ScriptedDialer::new(script);
            let events = bridge_events(&mut dialer);
            let at: Vec<u64> = dialer.dials[1..].iter().map(|(how, ms)| (*how == DialHow::Reconnect).then_some(*ms).unwrap()).collect();
            assert_eq!(at, [0, 250, 750, 1750, 3750, 7750]);
            let last = events.last().unwrap();
            assert!(last.starts_with("disconnected: it tried") && last.contains(why), "{events:?}");
        }
    }

    // A dial that waited its whole start wait is final (DialError::timed_out), not tried again.
    #[test]
    fn a_timed_out_reconnect_gives_up_at_once() {
        let why = "Deckhand's background core did not start within 15 s";
        let mut dialer = ScriptedDialer::new(|n| if n == 0 { says_and_drops(&[VIEW_FULL]) } else { Err(dial_error(why, true)) });
        let events = bridge_events(&mut dialer);
        assert_eq!(dialer.dials, [(DialHow::Initial, 0), (DialHow::Reconnect, 0)]);
        assert_eq!(events.last().unwrap(), &format!("disconnected: {why}"));
        // and an attach that fails (a core this window can't use): said, never dialled past
        let mut dialer = ScriptedDialer::new(|_| Err(dial_error("update Deckhand", false)));
        assert_eq!(bridge_events(&mut dialer), ["disconnected: update Deckhand"]);
        assert_eq!(dialer.dials, [(DialHow::Initial, 0)]);
    }

    /// The bridge's thread ends by itself. (What it waits for on a link takes an hour.)
    #[track_caller]
    fn ends(bridge: std::thread::JoinHandle<()>) {
        let start = Instant::now();
        while !bridge.is_finished() {
            assert!(start.elapsed() < Duration::from_secs(60), "the bridge's thread still runs");
            std::thread::sleep(Duration::from_millis(1));
        }
        bridge.join().unwrap();
    }

    #[test]
    fn closing_the_queue_ends_a_blocked_link() {
        let queue = BridgeQueue::new();
        let (link, _core) = core_that_said(&[VIEW_FULL]);
        let mut only = Some(link);
        let bridge = spawn_core_bridge(queue.clone(), ScriptedDialer::new(move |_| Ok(only.take().expect("one dial")))).unwrap();
        // connected and its state here: the bridge then blocks for the next frame
        let deadline = Instant::now() + Duration::from_secs(60);
        let transport = loop {
            assert!(Instant::now() < deadline, "the bridge never connected");
            if let Poll::Ready(Some(BridgeEvent::Connected(_, t))) = poll_queue(&queue) {
                break t;
            }
        };
        std::thread::sleep(Duration::from_millis(50));
        assert!(!bridge.is_finished() && !transport.is_closed());
        queue.close();
        ends(bridge);
        assert_eq!(transport.reason(), CloseReason::Local);
        // a link that comes up after the close is closed too
        let (late, _core) = core_that_said(&[]);
        let late = Arc::new(late.transport);
        assert!(!queue.set_transport(&late) && late.is_closed());
        assert!(!queue.push(BridgeEvent::Frames(vec![])));
    }

    /// Pushes from another thread; the push's answer comes once it returned.
    fn push_from_a_thread(queue: &Arc<BridgeQueue>, ev: BridgeEvent) -> mpsc::Receiver<bool> {
        let (tx, rx) = mpsc::channel();
        let queue = queue.clone();
        std::thread::spawn(move || tx.send(queue.push(ev)));
        rx
    }

    fn batch(bytes: usize) -> BridgeEvent {
        BridgeEvent::Frames(vec![OwnedFrame { channel: JSON_CHANNEL, kind: Kind::Data as u8, payload: vec![0; bytes] }])
    }

    #[test]
    fn a_full_queue_blocks_the_bridge() {
        let blocked = Duration::from_millis(100);
        let soon = Duration::from_secs(60);
        // by count, by bytes, and behind one batch over the whole budget (an empty queue takes it)
        for (fill, bytes, next) in [(BRIDGE_MAX_BATCHES, 1, 1), (4, BRIDGE_MAX_BYTES / 4, 1), (1, BRIDGE_MAX_BYTES + 1, 0)] {
            let queue = BridgeQueue::new();
            for _ in 0..fill {
                assert!(queue.push(batch(bytes)));
            }
            let pushed = push_from_a_thread(&queue, batch(next));
            assert_eq!(pushed.recv_timeout(blocked), Err(mpsc::RecvTimeoutError::Timeout), "{fill} x {bytes} bytes is full");
            assert!(matches!(poll_queue(&queue), Poll::Ready(Some(_))));
            assert_eq!(pushed.recv_timeout(soon), Ok(true), "one taken makes room");

            while queue.lock().room(bytes) {
                assert!(queue.push(batch(bytes)));
            }
            let pushed = push_from_a_thread(&queue, batch(bytes));
            assert_eq!(pushed.recv_timeout(blocked), Err(mpsc::RecvTimeoutError::Timeout));
            queue.close();
            assert_eq!(pushed.recv_timeout(soon), Ok(false), "a close ends the wait, and the batch is dropped");
        }
    }

    // ---- the window ----

    fn open_app(launch: Launch) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
        open_app_with(launch, None, (300.0, 200.0))
    }

    /// Without the app's own panels, whose scripts are most of what opening a window takes: a test that needs
    /// them opens it with [`open_app_from`] or [`Desk::with_panels`]. `user`: the user's own UI files.
    fn open_app_with(launch: Launch, user: Option<&Path>, size: (f32, f32)) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
        open_app_from(defaults_with(|_| false).path(), launch, user, size)
    }

    /// `defaults`: the window's own UI files.
    fn open_app_from(defaults: &Path, launch: Launch, user: Option<&Path>, (width, height): (f32, f32)) -> (HeadlessAppContext, AnyWindowHandle, Entity<DeckhandApp>) {
        let mut cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets));
        cx.update(init);
        let opening = cx.update(|cx| {
            let bounds = Bounds { origin: Default::default(), size: size(px(width), px(height)) };
            let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
            let shell = ShellOptions { defaults_dir: defaults.to_owned(), user_dir: user.map(Path::to_owned), watch: Watch::Nothing };
            open_desk(opts, launch, Setup { shell, data_dir: None }, cx, |_, _, _| {})
        });
        cx.run_until_parked();
        let (handle, view) = ready(opening).unwrap();
        (cx, handle, view.upgrade().unwrap())
    }

    /// What a pane draws: the terminal of the active tab.
    const TERMINAL: &str = "div().size_full().child(deckhand.Surface.new('active', { kind: 'terminal' }))";

    /// Both ends of the app's link.
    struct AppLink {
        window: Arc<Transport>,
        core: Transport,
    }

    impl AppLink {
        fn connect(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>) -> Self {
            Self::connect_to(CoreInfo { core_id: "c".into(), ..Default::default() }, cx, view)
        }

        fn connect_to(info: CoreInfo, cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>) -> Self {
            let (window, core) = UnixStream::pair().unwrap();
            let link = Self { window: Arc::new(link_over(window).transport), core: link_over(core).transport };
            cx.update(|cx| view.update(cx, |v, cx| v.on_connected(info, link.window.clone(), cx)));
            link
        }

        /// What the app sent since the last call.
        fn sent(&self) -> Vec<Value> {
            self.window.send_json(r#"{"type":"barrier"}"#).unwrap();
            let mut sent = Vec::new();
            loop {
                let frame = self.core.recv_timeout(Duration::from_secs(60)).unwrap().expect("the barrier");
                if frame.channel != JSON_CHANNEL {
                    continue; // what is typed in a terminal
                }
                let v: Value = serde_json::from_slice(&frame.payload).unwrap();
                if v["type"] == "barrier" {
                    return sent;
                }
                sent.push(v);
            }
        }
    }

    fn hear(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, messages: &[&str]) {
        let frames = messages.iter().map(|m| json_frame(m)).collect();
        cx.update(|cx| view.update(cx, |v, cx| v.on_frames(frames, cx)));
    }

    /// A window with the menus and a pane that shows the tab with the focus, linked to a core that has
    /// these tabs in session 1; the first one has the focus.
    struct Desk {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        view: Entity<DeckhandApp>,
        surfaces: Entity<Surfaces>,
        link: AppLink,
        rev: u64,
        /// what the core was told, beside its commands
        told: Vec<Value>,
        _dirs: [tempfile::TempDir; 2],
    }

    impl Desk {
        fn new(tabs: Value) -> Self {
            Self::made(tabs, "{}", TERMINAL)
        }

        /// The pane of its tabs draws `body`.
        fn drawn(tabs: Value, body: &str) -> Self {
            Self::made(tabs, "{}", body)
        }

        /// The user's `keys.json` is `keys`.
        fn with_keys(tabs: Value, keys: &str) -> Self {
            Self::made(tabs, keys, TERMINAL)
        }

        fn made(tabs: Value, keys: &str, body: &str) -> Self {
            Self::open(tabs, defaults_with(|_| false).path(), Self::fixture(keys, body), WINDOW_MIN)
        }

        /// The app's own panels are there too, around a pane as [`Self::new`]'s.
        fn with_panels(tabs: Value, keys: &str) -> Self {
            Self::open(tabs, &host::defaults_dir().0, Self::fixture(keys, TERMINAL), WINDOW_MIN)
        }

        fn fixture(keys: &str, body: &str) -> tempfile::TempDir {
            let user = tempfile::tempdir().unwrap();
            std::fs::write(user.path().join("keys.json"), keys).unwrap();
            super::tests::fixture_panel(user.path(), "panes", "work", body);
            user
        }

        /// With the app's own panels.
        fn whole(tabs: Value) -> Self {
            Self::open(tabs, &host::defaults_dir().0, tempfile::tempdir().unwrap(), (1200.0, 800.0))
        }

        fn open(tabs: Value, defaults: &Path, user: tempfile::TempDir, size: (f32, f32)) -> Self {
            let (mut cx, handle, view) = open_app_from(defaults, Launch::None, Some(user.path()), size);
            let (surfaces, dir) = with_surfaces(&mut cx, handle, &view);
            cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
            cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
            let link = AppLink::connect(&mut cx, &view);
            let mut desk = Self { cx, handle, view, surfaces, link, rev: 0, told: Vec::new(), _dirs: [user, dir] };
            desk.tabs(tabs);
            desk
        }

        /// The core has these tabs now. Each: its id, its kind in State, and that kind's fields.
        fn tabs(&mut self, tabs: Value) -> Vec<Value> {
            self.rev += 1;
            let rows = tabs.as_array().unwrap();
            let active = rows.first().map_or(json!(0), |t| t[0].clone());
            let state: Vec<Value> = rows.iter().map(|t| json!({"id": t[0], "machine": 0, "cwd": "/w", "pane": 1, "kind": {t[1].as_str().unwrap(): t[2]}})).collect();
            let items: Vec<Value> = rows.iter().map(|t| json!({"id": t[0], "session": 1, "set": "", "pane": 1, "kind": t[1].as_str().unwrap().trim_end_matches("_tab")})).collect();
            let sessions = json!({"open_sessions": [{"id": 1, "active_tab": active}], "current_session": 1});
            let views = json!({"status": {"current_session": 1, "active_tab": active}, "tabs": {"main_tab": 0, "items": items}});
            hear(
                &mut self.cx,
                &self.view,
                &[&json!({"type": "state.full", "state": {"sessions": sessions, "tabs:1": state, "docs": {"docs": [{"id": 3, "path": FILE, "tabs": [7], "rev": 1, "saved_rev": 1, "recovery": "eligible"}]}}}).to_string(), &json!({"type": "view.full", "rev": self.rev, "views": views}).to_string()],
            );
            self.settle()
        }

        /// Draws until nothing moves, and does the document commands as the core would. What else was asked of it.
        fn settle(&mut self) -> Vec<Value> {
            let mut asked = Vec::new();
            for _ in 0..8 {
                draw(&mut self.cx, self.handle);
                let (commands, told): (Vec<Value>, Vec<Value>) = self.link.sent().into_iter().partition(|m| m["type"] == "command");
                self.told.extend(told);
                for m in commands {
                    let data = match m["command"]["type"].as_str().unwrap() {
                        "doc_open" => {
                            let text = if m["command"]["path"].as_str().is_some_and(|path| path.ends_with("links.md")) { "# One\n\n[a](https://a.test)\n" } else { "one two one\n" };
                            json!({"doc_id": 3, "rev": 1, "saved_rev": 1, "eol": "lf", "readonly": false, "dirty": false, "link_serial": "1", "mine_rev": 0, "history_rev": 0, "text": text})
                        }
                        "doc_edit" => json!({"rev": 2}),
                        "doc_save" => json!({"saved_rev": 2}),
                        _ => json!({}),
                    };
                    hear(&mut self.cx, &self.view, &[&json!({"type": "result", "id": m["id"], "result": {"ok": true, "data": data}}).to_string()]);
                    asked.push(m["command"].clone());
                }
            }
            asked
        }

        /// The core's views change so.
        fn views(&mut self, views: Value) {
            self.rev += 1;
            hear(&mut self.cx, &self.view, &[&json!({"type": "view.delta", "rev": self.rev, "views": views}).to_string()]);
            self.settle();
        }

        /// The window's facts, as often as they were told since the last call.
        fn facts(&mut self) -> Vec<WindowFacts> {
            self.settle();
            self.told.extract_if(.., |m| m["type"] == "window.facts").map(|m| serde_json::from_value(m["facts"].clone()).unwrap()).collect()
        }

        /// The internal commands since the last call.
        fn internal(&mut self) -> Vec<Value> {
            self.settle();
            self.told.extract_if(.., |m| m["type"] == "window.command").map(|mut m| m["command"].take()).collect()
        }

        /// The answer to a request of the core's.
        fn ask(&mut self, request: Value) -> Value {
            self.settle();
            hear(&mut self.cx, &self.view, &[&json!({"type": "window.request", "id": "q", "request": request}).to_string()]);
            let sent = self.link.sent();
            let reply = sent.iter().find(|m| m["type"] == "window.reply").map_or(Value::Null, |m| m["reply"].clone());
            self.told.extend(sent);
            reply
        }

        fn run(&mut self, id: &str) -> Vec<Value> {
            self.settle();
            let action = deckhand_kit::action(id).unwrap();
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(action, None, cx)));
            self.settle()
        }

        fn press(&mut self, keys: &'static str) -> Vec<Value> {
            self.settle();
            let key = gpui_kit::Keystroke::parse(keys).unwrap();
            self.cx.update_window(self.handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            self.settle()
        }

        fn enabled(&mut self, ids: &[&str]) -> Vec<bool> {
            self.cx.update(|cx| ids.iter().map(|id| menubar::is_enabled(cx, id)).collect())
        }

        fn ui(&mut self, field: &str) -> Value {
            self.cx.read_entity(&self.view, |v, cx| v.shell.read(cx).state()["ui"][field].clone())
        }

        /// Whether the tab's own view has the keyboard.
        fn focused(&mut self, tab: u64) -> bool {
            let surfaces = self.surfaces.clone();
            self.cx.update_window(self.handle, |_, window, cx| surfaces.read(cx).focus_handle(tab, cx).unwrap().is_focused(window)).unwrap()
        }

        fn blur(&mut self) {
            self.cx.update_window(self.handle, |_, window, cx| window.blur(cx)).unwrap();
        }

        /// The system's text for the tab's terminal, as a key or an input method makes it. The core streams it.
        fn type_in(&mut self, tab: u64, text: &str) {
            self.settle();
            let id = self.told.iter().rfind(|m| m["type"] == "term.attach" && m["tab_id"] == tab).expect("it is on screen")["id"].clone();
            let attached = json!({"type": "term.attached", "id": id, "tab_id": tab, "channel": 3}).to_string();
            let meta = SnapshotMeta { format: snapshot::VT.into(), cols: 80, rows: 24, ..Default::default() };
            let frames = vec![json_frame(&attached), OwnedFrame { channel: 3, kind: Kind::Snapshot as u8, payload: snapshot::pack(&meta, b"> ") }];
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.on_frames(frames, cx)));
            self.settle();
            let terminal = self.cx.read_entity(&self.surfaces, |s, _| s.terminal(tab).unwrap().clone());
            self.cx.update_window(self.handle, |_, window, cx| terminal.update(cx, |t, cx| gpui_kit::EntityInputHandler::replace_text_in_range(t, None, text, window, cx))).unwrap();
            self.settle();
        }
    }

    const FILE: &str = "/p/a.txt";

    #[test]
    fn the_core_has_the_window_do_things() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let ask = |cx: &mut HeadlessAppContext, request: Value| {
            hear(cx, &view, &[&json!({"type": "window.request", "id": "q", "request": request}).to_string()]);
            cx.run_until_parked();
            let reply = link.sent().remove(0)["reply"].take();
            (reply, cx.update(|cx| view.update(cx, |v, _| std::mem::take(&mut v.machine.did))))
        };
        let (reply, did) = ask(&mut cx, json!({"op": "open_url", "text": "https://a.test"}));
        assert_eq!((&reply["ok"], did.as_slice()), (&json!(true), ["open https://a.test".to_string()].as_slice()));
        for url in ["file:///etc/passwd", "javascript:alert(1)", ""] {
            let (reply, did) = ask(&mut cx, json!({"op": "open_url", "text": url}));
            assert_eq!((&reply["ok"], did.len()), (&json!(false), 0), "{url}");
        }
        assert_eq!(ask(&mut cx, json!({"op": "sound", "text": "Glass"})).1, ["sound Glass"]);
        assert_eq!(ask(&mut cx, json!({"op": "reveal", "path": "/"})).1, ["reveal /"]);
        assert_eq!(ask(&mut cx, json!({"op": "notify", "text": "Fix login", "message": "waits"})).1, ["notify Fix login - waits"]);
        #[cfg(target_os = "macos")]
        {
            let count = ask(&mut cx, json!({"op": "clipboard_secret", "text": "token"})).0["count"].clone();
            ask(&mut cx, json!({"op": "clipboard_clear_if", "count": count.as_i64().unwrap() + 1}));
            assert_eq!(cx.read_entity(&view, |v, _| v.machine.clipboard().0), Some("token".into()));
            ask(&mut cx, json!({"op": "clipboard_clear_if", "count": count}));
            assert_eq!(cx.read_entity(&view, |v, _| v.machine.clipboard().0), None);
        }
        // a panel's: marked, and gone after a minute, but not what the user copied since
        #[cfg(target_os = "macos")]
        for (since, left) in [(None, None), (Some("mine"), Some("mine"))] {
            cx.update(|cx| view.update(cx, |v, cx| deckhand_shell::HostApi::copy_secret(&*v.host, "code".into(), cx)));
            cx.run_until_parked();
            let on_it = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| v.machine.clipboard());
            let (text, marks) = on_it(&cx);
            let marked = ["ConcealedType", "TransientType", "AutoGeneratedType"].iter().all(|kind| marks.contains(&format!("org.nspasteboard.{kind}")));
            assert!(text.as_deref() == Some("code") && marked, "{text:?} {marks:?}");
            if let Some(text) = since {
                cx.update(|cx| view.update(cx, |v, cx| v.machine.clipboard_set(text, cx)));
            }
            cx.advance_clock(Duration::from_secs(59));
            cx.run_until_parked();
            assert_eq!(on_it(&cx).0.as_deref(), Some(since.unwrap_or("code")));
            cx.advance_clock(Duration::from_secs(2));
            cx.run_until_parked();
            assert_eq!(on_it(&cx).0.as_deref(), left);
        }
        let welcome = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| v.shell.read(cx).state()["ui"]["welcome_open"].clone());
        for op in ["clear_error", "detect_again", "failed"] {
            ask(&mut cx, json!({"op": "setup_sheet", "setup": op, "text": "no such folder"}));
            assert_eq!(welcome(&cx), Value::Null, "{op}");
        }
        ask(&mut cx, json!({"op": "setup_sheet", "setup": "begin"}));
        assert_eq!(welcome(&cx), true);

        // in front, only what is for always shows
        cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        for count in [0, 1] {
            hear(&mut cx, &view, &[&json!({"type": "window.request", "id": "", "request": {"op": "notify", "text": "t", "message": "b", "count": count}}).to_string()]);
        }
        assert_eq!(cx.read_entity(&view, |v, _| v.machine.did.clone()), ["notify (front) t - b"]);
    }

    /// The core streams the change that is chosen in the IDE in its view of the files, and nowhere else.
    #[test]
    fn a_change_that_is_chosen_is_in_its_tab_and_the_list_keeps_the_keyboard() {
        let mut desk = Desk::new(json!([[9, "changes_tab", {"root": "/p"}], [7, "shell_tab", {}]]));
        let choose = |desk: &mut Desk, files: Value| {
            desk.rev += 1;
            let changes = json!({"selected": 9, "root": "/p", "files": files});
            hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev, "views": {"files": {"changes": changes}}}).to_string()]);
            desk.settle();
        };
        choose(&mut desk, json!([{"path": "a.rs", "scope": "uncommitted", "status": "M", "selected": true, "diff_loading": false, "diff": "@@ -1 +1 @@\n-a\n+b\n"}]));
        let surfaces = desk.surfaces.clone();
        let view = desk.cx.update(|cx| surfaces.update(cx, |s, cx| s.mount_diff(9, cx)));
        assert_eq!(desk.cx.read_entity(&view, |v, _| v.hunks().len()), 1);

        // the tab comes in front of a terminal: with the keyboard in the terminal it has it now, from a list it does not
        let (shell_in_front, changes_in_front) = (json!([[7, "shell_tab", {}], [9, "changes_tab", {"root": "/p"}]]), json!([[9, "changes_tab", {"root": "/p"}], [7, "shell_tab", {}]]));
        desk.tabs(shell_in_front.clone());
        assert!(desk.focused(7));
        desk.tabs(changes_in_front.clone());
        assert!(desk.focused(9));
        desk.tabs(shell_in_front.clone());
        let list = desk.cx.update_window(desk.handle, |_, window, cx| {
            let list = cx.focus_handle();
            window.focus(&list, cx);
            list
        });
        desk.tabs(changes_in_front);
        assert!(!desk.focused(9));
        assert!(desk.cx.update_window(desk.handle, |_, window, _| list.unwrap().is_focused(window)).unwrap(), "the list has it still");
        // any other tab takes it as ever
        desk.tabs(shell_in_front);
        assert!(desk.focused(7));
    }

    #[test]
    fn the_users_own_files_open_in_the_session_on_screen() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        let files = UserFiles::new(&Env::fixed(false, &[("HOME", "/me")]), "/data".into());
        desk.cx.update(|cx| desk.view.update(cx, |v, _| v.user_files = files));
        for (id, path) in [("edit_pi_settings", "/me/.pi/agent/settings.json"), ("edit_claude_md", "/me/.claude/CLAUDE.md"), ("agent_prompt", "/data/atlas/ATLAS.md")] {
            assert_eq!(desk.run(id), [json!({ "type": "open_file", "path": path, "session": 1 })], "{id}");
        }
        assert_eq!(desk.enabled(&["edit_pi_models", "agent_prompt"]), [true, true]);
    }

    #[test]
    fn the_finder_shows_the_file_in_front_or_the_projects_folder() {
        let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}]]));
        let shown = |desk: &Desk| {
            desk.cx.read_entity(&desk.view, |v, cx| match v.does("reveal_file", &v.now(cx), cx) {
                Some(Does::Reveal(path)) => path,
                _ => "nothing".into(),
            })
        };
        assert_eq!(shown(&desk), FILE);
        desk.tabs(json!([[7, "shell_tab", {}]]));
        assert_eq!(shown(&desk), "nothing", "a session with no project");
        let views = json!({
            "status": {"current_session": 1, "active_tab": 7, "session_project": 2},
            "tabs": {"main_tab": 0, "items": [{"id": 7, "session": 1, "set": "", "pane": 1, "kind": "shell"}]},
            "workspaces": {"items": [{"id": 2, "machine": 0, "cwd": "/p"}]},
        });
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.full", "rev": desk.rev + 1, "views": views}).to_string()]);
        assert_eq!(shown(&desk), "/p");
    }

    /// The Finder's files over a terminal are the pane's round it (`takesFiles`, panels/work/main.js): the
    /// terminal, which is drawn over that, does not swallow them.
    #[test]
    fn files_from_the_finder_reach_the_pane_through_its_terminal() {
        use gpui_kit::{ExternalPaths, FileDropEvent, PlatformInput};
        let surface = "div().size_full().child(deckhand.Surface.new('active', { kind: 'terminal' }))";
        let typed = "void deckhand.command({ type: 'send_text', tab_id: 7, text: paths.join(' ') })";
        let mut desk = Desk::drawn(json!([[7, "shell_tab", {}]]), &format!("ui.DropArea.new('pane').on_drop((paths) => {{ {typed}; }}).child({surface})"));
        assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.terminal(7).is_some()), "it is on screen");
        let position = gpui_kit::point(px(320.), px(240.));
        let paths = ExternalPaths(["/d/a b.png".into(), "/d/c".into()].into_iter().collect());
        for event in [FileDropEvent::Entered { position, paths }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }] {
            desk.cx.update_window(desk.handle, |_, window, cx| window.dispatch_event(PlatformInput::FileDrop(event), cx)).unwrap();
            draw(&mut desk.cx, desk.handle);
        }
        assert_eq!(desk.settle(), [json!({ "type": "send_text", "tab_id": 7, "text": "/d/a b.png /d/c" })]);
    }

    #[test]
    fn the_settings_reach_the_terminals_and_the_type() {
        use deckhand_kit::KitThemeExt as _;
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        let mut with = |settings: Value| {
            desk.rev += 1;
            hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev, "views": {"settings": settings}}).to_string()]);
            desk.settle();
            let terminal = desk.cx.read_entity(&desk.surfaces, |s, _| s.terminal(7).cloned()).expect("it is on screen");
            desk.cx.update(|cx| {
                let (t, options) = (cx.kit().typography(), terminal.read(cx).options());
                (t.md, t.sm, f32::from(options.font.size), options.palette.is_light(), cx.reduce_motion())
            })
        };
        assert_eq!(with(json!({"theme": "deckhand", "appearance": "dark"})), (14., 12., 14., false, false));
        let large = json!({"theme": "deckhand", "appearance": "light", "text_size": "large", "term_text_pt": 20, "reduce_motion": true});
        assert_eq!(with(large), (15., 13., 20., true, true));
        assert_eq!(with(json!({"theme": "warm", "appearance": "dark", "text_size": "small", "term_text_pt": 0})), (12., 11., 14., false, false));
    }

    /// What the user did with a notification of this tag, of the core `c`: a click on it, or a reply. (Its question
    /// has no words, as those of [`asking`] have none.)
    fn notice(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, tag: &str, reply: Option<&str>) {
        let mut parts: Vec<&str> = tag.splitn(6, '|').collect();
        let asked = About::words("Waiting for you: ").to_string();
        parts.insert(parts.len().min(5), &asked);
        let tag = parts.join("|");
        let response = SystemNotificationResponse {
            tag: gpui_kit::SystemNotification::tag_in("deckhand.general", &format!("c|{tag}")),
            action_id: reply.map(|text| SystemNotificationResponse::with_text("reply", text)),
        };
        cx.update(|cx| view.update(cx, |v, cx| v.notice_answered(&response, cx)));
        cx.run_until_parked();
    }

    /// Session 3: its tab 7 runs an agent, which asks `item`; tab 8 is a shell. Session 4 waits for the user in tab 9.
    fn asking(item: Value) -> String {
        let sessions =
            json!([{ "id": 3, "machine": 0, "attention_tier": "done" }, { "id": 4, "machine": 0, "attention_tier": "needs_you" }, { "id": 5, "machine": 0, "home": true }, { "id": 6, "machine": 2 }]);
        let tabs =
            json!([{ "id": 7, "session": 3, "status": "running", "agent": "idle" }, { "id": 8, "session": 3, "status": "exited" }, { "id": 9, "session": 4, "status": "running", "waiting": true }]);
        let agents = json!([{ "tab": 7, "session": 3, "action_items": [item] }]);
        json!({ "type": "view.full", "rev": 1, "views": { "sessions": { "open": sessions }, "tabs": { "items": tabs }, "agents": { "items": agents } } }).to_string()
    }

    /// State's part of the same: the conversations in tab 7, pi's, and tab 9, Claude's.
    fn talking(pi: &str, claude: &str) -> String {
        let sessions = json!({ "open_sessions": [{ "id": 3, "pi_session_id": pi }, { "id": 4 }], "current_session": 3 });
        let tab = |id: u64, kind: Value| json!([{ "id": id, "kind": kind, "status": "running" }]);
        let state = json!({ "sessions": sessions, "tabs:3": tab(7, json!({ "pi_tab": {} })), "tabs:4": tab(9, json!({ "claude_tab": { "session_id": claude } })) });
        json!({ "type": "state.full", "state": state }).to_string()
    }

    // The session is what it is about: its tab may be closed by now.
    #[test]
    fn a_clicked_notification_goes_to_what_it_is_about() {
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        let to = |session: u64, reopen: bool| json!({ "type": "focus_session", "session": session, "reopen": reopen });
        let read = |session: u64| json!({ "type": "notifications_mark_read", "session": session });
        let tab = |id: u64| json!({ "type": "focus_tab", "tab_id": id });
        // one that started Deckhand waits for the core to say what there is
        notice(&mut cx, &view, "3|7|waiting|1|0||", None);
        assert!(commands(&link.sent()).is_empty());
        hear(&mut cx, &view, &[&asking(json!({}))]);
        assert!(commands(&link.sent()).is_empty(), "nor is it known whose conversation is in the tab");
        hear(&mut cx, &view, &[&talking("", "")]);
        assert_eq!(commands(&link.sent()), [to(3, true), tab(7), read(3)]);
        for (tag, want) in [
            ("3|0|waiting|1|0||", vec![to(3, true), read(3)]),
            ("3|70|waiting|1|0||", vec![to(3, true), read(3)]), // that tab is closed
            ("3|9|waiting|1|0||", vec![to(3, true), read(3)]),  // another session's
            ("4|0|waiting|1|0||", vec![to(4, false), tab(9), read(4)]),
            ("0|0|job|1|0||", vec![json!({ "type": "set_left_tab", "tab": "all_jobs" })]), // (whatever project is on screen)
            ("5|0|waiting|1|0||", vec![]),
            ("99|7|waiting|1|0||", vec![]), // closed: said, below
            ("0|0|info|1|0||", vec![]),
            ("another's", vec![]),
        ] {
            notice(&mut cx, &view, tag, None);
            assert_eq!(commands(&link.sent()), want, "{tag}");
        }
        assert_eq!(cx.read_entity(&view, |v, _| v.machine.did.len()), 0, "a click has the window in front of it");

        // what was over the work goes, and the core's own focus on it
        hear(&mut cx, &view, &[r#"{"type":"view.delta","rev":2,"views":{"navigation":{"focus_widget":"settings"}}}"#]);
        notice(&mut cx, &view, "3|0|waiting|1|0||", None);
        assert!(commands(&link.sent()).starts_with(&[json!({ "type": "set_focus", "widget": "" }), to(3, true), read(3)]));
        notice(&mut cx, &view, "0|0|atlas|1|0||", None);
        assert_eq!(cx.read_entity(&view, |v, cx| ["atlas_open", "atlas_tab"].map(|field| v.shell.read(cx).ui(field))), [Some(json!(true)), Some(json!("inbox"))]);
        cx.update(|cx| view.update(cx, |v, cx| v.set_ui("settings_open", true.into(), cx)));
        notice(&mut cx, &view, "3|7|waiting|1|0||", None);
        assert_eq!(cx.read_entity(&view, |v, cx| v.shell.read(cx).state()["ui"]["settings_open"].clone()), false);
    }

    // Nothing is left, hidden or marked read before the user let go of what is typed.
    #[test]
    fn a_clicked_notification_loses_nothing_that_is_typed() {
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, None, WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        hear(&mut cx, &view, &[&asking(json!({})), &talking("", "")]);
        let ui = |cx: &HeadlessAppContext, field: &str| cx.read_entity(&view, |v, cx| v.shell.read(cx).state()["ui"][field].clone());
        let set = |cx: &mut HeadlessAppContext, field: &'static str, to: Value| {
            cx.update(|cx| view.update(cx, |v, cx| v.set_ui(field, to, cx)));
            draw(cx, handle);
            draw(cx, handle);
        };
        let overlays = cx.read_entity(&view, |v, cx| v.shell.read(cx).overlays().clone());
        let stack = |cx: &HeadlessAppContext| cx.read_entity(&overlays, |o, _| (o.stack().layers().iter().any(|l| l.dirty), o.stack().discard_prompt().is_some()));
        let click = |cx: &mut HeadlessAppContext| {
            link.sent();
            notice(cx, &view, "3|7|waiting|1|0||", None);
            draw(cx, handle);
            commands(&link.sent())
        };

        // the form of a new session, over Settings
        set(&mut cx, "settings_open", json!(true));
        set(&mut cx, "new_menu_open", json!(true));
        for _ in 0..20 {
            if stack(&cx).0 {
                break;
            }
            for key in ["tab", "a"] {
                let key = gpui_kit::Keystroke { key_char: (key == "a").then(|| "a".into()), ..gpui_kit::Keystroke::parse(key).unwrap() };
                cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            }
            draw(&mut cx, handle);
        }
        assert_eq!(stack(&cx), (true, false), "something is typed");
        assert_eq!((click(&mut cx), stack(&cx)), (vec![], (true, true)));
        cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.escape(window, cx))).unwrap(); // Keep Editing
        draw(&mut cx, handle);
        assert_eq!((commands(&link.sent()), stack(&cx)), (vec![], (true, false)));
        assert_eq!([ui(&cx, "settings_open"), ui(&cx, "new_menu_open")], [true, true]);
        assert_eq!(click(&mut cx), [] as [Value; 0]);
        cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.confirm_discard(window, cx))).unwrap();
        draw(&mut cx, handle);
        let sent = commands(&link.sent());
        assert!(sent.contains(&json!({ "type": "focus_tab", "tab_id": 7 })), "{sent:?}");
        assert_eq!((ui(&cx, "settings_open"), stack(&cx)), (json!(false), (false, false)));

        // a job that is written on its page
        set(&mut cx, "jobs_open", json!(true));
        set(&mut cx, "job_form", json!("edit unsaved"));
        assert_eq!((click(&mut cx), ui(&cx, "jobs_open")), (vec![], json!(true)));
        set(&mut cx, "job_form", json!("edit"));
        assert_eq!((click(&mut cx).len(), ui(&cx, "jobs_open")), (3, json!(false)));
    }

    // Another core gives the same numbers to other sessions, and its questions have the same names.
    #[test]
    fn a_notification_is_the_cores_that_raised_it() {
        let core = |id: &str| CoreInfo { core_id: id.into(), ..Default::default() };
        let question = asking(json!({ "id": "ai-1", "rev": 1, "status": "open", "mode": "open" }));
        let tag = "3|7|waiting|1|1|p|ai-1";
        let old = SystemNotificationResponse { tag: "3|7|waiting|1".into(), action_id: Some(SystemNotificationResponse::with_text("reply", "Yes")) };
        for other in ["d", ""] {
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            let failed = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| v.machine.did.len());
            let link = AppLink::connect_to(core("c"), &mut cx, &view);
            hear(&mut cx, &view, &[&question, &talking("p", "")]);
            cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            drop(link);
            // what this window has is still the other core's
            let link = AppLink::connect_to(core(other), &mut cx, &view);
            link.sent();
            notice(&mut cx, &view, tag, Some("Yes"));
            assert_eq!((commands(&link.sent()), failed(&cx)), (vec![], 0), "it waits for what this core says");
            hear(&mut cx, &view, &[&question]);
            assert_eq!(failed(&cx), 0, "in State too, which comes after the views");
            hear(&mut cx, &view, &[&question, &talking("p", "")]);
            assert_eq!((commands(&link.sent()), failed(&cx)), (vec![], 1), "{other:?}");
            notice(&mut cx, &view, tag, None);
            // one of an earlier version says too little
            cx.update(|cx| view.update(cx, |v, cx| v.notice_answered(&old, cx)));
            assert_eq!((commands(&link.sent()), failed(&cx)), (vec![], 2));
            // and so does one of a core that does not say which it is
            let unnamed = SystemNotificationResponse { tag: gpui_kit::SystemNotification::tag_in("g", &format!("|{tag}")), ..old.clone() };
            cx.update(|cx| view.update(cx, |v, cx| v.notice_answered(&unnamed, cx)));
            assert_eq!((commands(&link.sent()), failed(&cx)), (vec![], 3));

            // what was typed can be copied
            let copied = |cx: &mut HeadlessAppContext| {
                #[cfg(target_os = "macos")]
                return cx.read_entity(&view, |v, _| v.machine.clipboard().0);
                #[cfg(not(target_os = "macos"))]
                return cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
            };
            cx.advance_clock(Duration::from_secs(1));
            draw(&mut cx, handle);
            let spots = (0..WINDOW_MIN.1 as i32 / 8).flat_map(|y| (0..40).map(move |x| gpui_kit::point(px(WINDOW_MIN.0 - 8. * x as f32), px(8. * y as f32))));
            assert!(spots.into_iter().any(|spot| {
                click(&mut cx, handle, spot);
                copied(&mut cx).as_deref() == Some("Yes")
            }));
        }
    }

    // A State over the core's limit for a frame is never sent: what was typed is given back all the same.
    #[test]
    fn a_reply_does_not_wait_forever_for_what_the_core_does_not_send() {
        let (mut cx, _, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let failed = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| v.machine.did.len());
        let tag = "3|7|waiting|1|1|p|ai-1";
        notice(&mut cx, &view, tag, Some("Yes"));
        cx.advance_clock(STATE_WAIT * 2);
        assert_eq!(failed(&cx), 0, "nothing came yet: the core may only be starting");
        let question = asking(json!({ "id": "ai-1", "rev": 1, "status": "open", "mode": "open" }));
        hear(&mut cx, &view, &[&question]);
        notice(&mut cx, &view, tag, None);
        cx.advance_clock(STATE_WAIT / 2);
        assert_eq!(failed(&cx), 0);
        cx.advance_clock(STATE_WAIT);
        assert_eq!((commands(&link.sent()), failed(&cx)), (vec![], 1), "the reply is given back, once");
        // and the next one has its own time
        notice(&mut cx, &view, tag, Some("Yes"));
        cx.advance_clock(STATE_WAIT / 2);
        assert_eq!(failed(&cx), 1);
        hear(&mut cx, &view, &[&talking("p", "")]);
        cx.advance_clock(STATE_WAIT * 2);
        assert_eq!(cx.read_entity(&view, |v, _| (v.notices.len(), v.notices_end.is_some())), (0, false), "State came after all");
    }

    // State over the core's limit stays as it was, and the views go on: the tab has another conversation by now, whose
    // question has the same name. It is not the one that was answered.
    #[test]
    fn a_reply_is_for_the_question_that_was_shown() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let (_surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let asked = |title: &str| asking(json!({ "id": "ai-1", "rev": 1, "status": "open", "mode": "open", "title": title }));
        hear(&mut cx, &view, &[&asked("Delete the old logs?"), &talking("p", "")]);
        let meta = NotifyMeta { session_id: 3, tab_id: 7, kind: "waiting".into(), action_item_id: "ai-1".into(), action_item_rev: 1, ..Default::default() };
        let shown =
            SystemNotificationResponse { tag: About::of(&meta, "Waiting for you: Delete the old logs?", "c", "p").tag("1"), action_id: Some(SystemNotificationResponse::with_text("reply", "Yes")) };
        for (title, sent, failed) in [("Delete the old logs?", 1, 0), ("Delete the database?", 0, 1)] {
            hear(&mut cx, &view, &[&asked(title)]);
            link.sent();
            cx.update(|cx| view.update(cx, |v, cx| v.notice_answered(&shown, cx)));
            cx.run_until_parked();
            assert_eq!((commands(&link.sent()).len(), cx.read_entity(&view, |v, _| v.machine.did.len())), (sent, failed), "{title}");
        }
    }

    // `/resume` puts another conversation into the same tab, and its questions have the same names.
    #[test]
    fn a_notification_is_about_the_conversation_that_raised_it() {
        for (session, tab, was, other) in [(3, 7, talking("p", ""), talking("q", "")), (4, 9, talking("", "p"), talking("", "q"))] {
            let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, None, WINDOW_MIN);
            let (_surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
            let link = AppLink::connect(&mut cx, &view);
            let item = json!({ "id": "ai-1", "rev": 1, "status": "open", "mode": "open" });
            let mut views: Value = serde_json::from_str(&asking(item.clone())).unwrap();
            views["views"]["agents"]["items"] = json!([{ "tab": tab, "session": session, "action_items": [item] }]);
            hear(&mut cx, &view, &[&views.to_string(), &was]);
            let does = |cx: &mut HeadlessAppContext, tag: String, reply: Option<&str>| {
                link.sent();
                let before = cx.read_entity(&view, |v, _| v.machine.did.len());
                notice(cx, &view, &tag, reply);
                (commands(&link.sent()).len(), cx.read_entity(&view, |v, _| v.machine.did.len()) - before)
            };
            let tag = |conversation: &str| format!("{session}|{tab}|waiting|1|1|{conversation}|ai-1");
            assert_eq!([does(&mut cx, tag("p"), Some("Yes")), does(&mut cx, tag("p"), None)], [(1, 0), (3, 0)]);
            assert_eq!([does(&mut cx, tag(""), Some("Yes")), does(&mut cx, tag(""), None)], [(0, 1), (3, 0)], "not known: a click alone");
            hear(&mut cx, &view, &[&other]);
            assert_eq!([does(&mut cx, tag("p"), Some("Yes")), does(&mut cx, tag("p"), None)], [(0, 1), (0, 0)]);
        }
    }

    #[test]
    fn a_reply_in_a_notification_answers_the_question_it_was_about() {
        let item = |rev: u64, status: &str, mode: &str, free: bool| json!({ "id": "q|1", "rev": rev, "status": status, "mode": mode, "free_text": free });
        let open = item(2, "open", "open", true);
        let answered = json!({ "type": "action_item_answer", "tab_id": 7, "item_id": "q|1", "text": "Yes, both", "rev": 2 });
        let tag = "3|7|waiting|1|2|p|q|1";
        let long = "x".repeat(4097);
        for (question, tag, text, why) in [
            (&open, tag, "Yes, both", ""),
            (&item(2, "open", "single", true), tag, "Yes, both", ""),
            (&item(3, "open", "open", true), tag, "Yes, both", "the agent changed this question"),
            (&item(2, "answered_pending", "open", true), tag, "Yes, both", "already answered"),
            (&item(2, "open", "single", false), tag, "Yes, both", "one of its options"),
            (&json!({ "id": "q2", "rev": 2, "status": "open", "mode": "open" }), tag, "Yes, both", "no longer open"),
            (&open, "3|8|waiting|1|2|p|q|1", "Yes, both", "that tab exited"),
            (&open, "3|70|waiting|1|2|p|q|1", "Yes, both", "that tab is closed"),
            (&open, "99|7|waiting|1|2|p|q|1", "Yes, both", "that session is closed"),
            (&open, "6|7|waiting|1|2|p|q|1", "Yes, both", "another machine"),
            (&open, tag, long.as_str(), "too long"),
        ] {
            let (mut cx, handle, view) = open_app(Launch::None);
            let (_surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
            let link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&asking(question.clone()), &talking("p", "")]);
            link.sent();
            let failed = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| v.machine.did.clone());
            notice(&mut cx, &view, tag, Some(text));
            let sent = link.sent();
            if !why.is_empty() {
                assert!(commands(&sent).is_empty(), "{why}: {sent:?}");
                assert!(matches!(&failed(&cx)[..], [one] if one.contains("Reply not sent") && one.contains(why)), "{why}: {:?}", failed(&cx));
                continue;
            }
            assert_eq!(commands(&sent), std::slice::from_ref(&answered));
            assert!(failed(&cx).is_empty());
            // the core's no is said, and so is a core that goes before it said yes
            let result = |sent: &[Value], ok: bool| {
                json!({ "type": "result", "id": sent.iter().find(|m| m["type"] == "command").unwrap()["id"], "result": { "ok": ok, "error": if ok { "" } else { "it is gone" } } }).to_string()
            };
            hear(&mut cx, &view, &[&result(&sent, true)]);
            assert!(failed(&cx).is_empty());
            notice(&mut cx, &view, tag, Some(text));
            hear(&mut cx, &view, &[&result(&link.sent(), false)]);
            assert!(matches!(&failed(&cx)[..], [one] if one.contains("it is gone")), "{:?}", failed(&cx));
            notice(&mut cx, &view, tag, Some(text));
            cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            assert_eq!(failed(&cx).len(), 2);
            // with no core at all, nothing is kept for later
            cx.update(|cx| view.update(cx, |v, cx| v.on_disconnected("gone".into(), cx)));
            notice(&mut cx, &view, tag, Some(text));
            assert_eq!(failed(&cx).len(), 3);
            notice(&mut cx, &view, tag, Some("  "));
        }
    }

    // ⌘L, ⌘F and ⌘G are the page's, or its bars', while a browser tab is on screen.
    #[test]
    fn a_browser_tab_keeps_its_keys() {
        let mut desk = Desk::new(json!([[7, "browser_tab", {"url": "https://a.test"}]]));
        assert_eq!(desk.enabled(&["goto_line", "find_in_file", "browser_find", "find_next", "find_prev", "find_replace", "term_find"]), [false, true, true, true, true, false, false]);
        assert!(desk.focused(7));
        desk.press("cmd-l");
        assert!(!desk.focused(7), "the address has the keyboard");
        for id in ["find_in_file", "browser_find"] {
            assert!(!desk.run(id).iter().any(|c| c["type"] == "set_focus"), "{id}: the core has no such field");
        }
        let does = desk.cx.read_entity(&desk.view, |v, cx| ["find_in_file", "browser_find", "find_next"].map(|id| matches!(v.does(id, &v.now(cx), cx), Some(Does::Browser(_)))));
        assert_eq!(does, [true; 3]);
    }

    #[test]
    fn the_editors_menu_items_work_wherever_the_keyboard_is() {
        for kind in ["editor_tab", "markdown_tab"] {
            let mut desk = Desk::with_panels(json!([[7, kind, {"path": if kind == "editor_tab" { FILE } else { "/p/a.md" }}]]), "{}");
            let all: Vec<&str> = deckhand_kit::code::COMMANDS.iter().map(|row| row.id).filter(|id| deckhand_kit::action(id).is_some()).collect();
            assert_eq!(desk.enabled(&all), vec![true; all.len()], "{kind}");
            // find looks in what is on screen: a preview stays one
            assert!(!desk.run("find_in_file").iter().any(|c| c["type"] == "markdown_view"), "{kind}");
            desk.press("shift-cmd-o");
            assert_eq!(desk.ui("quick_open"), true, "{kind}"); // (the panel has taken the `@` that is typed in it)
            // an edit in the source, wherever the user looks at the file
            desk.blur();
            desk.run("select_all_occurrences");
            assert!(desk.focused(7), "{kind}: the editor comes up");
            desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "2", cx)).unwrap();
            let edit = desk.settle().into_iter().find(|c| c["type"] == "doc_edit").expect("it was typed");
            assert_eq!(edit["ops"].as_array().unwrap().len(), 2, "{kind}: at both places: {edit}");
            desk.blur();
            let saved = desk.run("save_file");
            assert!(saved.iter().any(|c| c["type"] == "doc_save"), "{kind}: {saved:?}");
            assert!(!desk.focused(7), "{kind}: a save leaves the keyboard where it is");
            for id in ["goto_line", "find_in_file", "alt-cmd-f"] {
                desk.blur();
                if id == "alt-cmd-f" {
                    desk.press(id)
                } else {
                    desk.run(id)
                };
                let window = desk.handle;
                assert!(desk.cx.update_window(window, |_, window, cx| window.focused(cx).is_some()).unwrap(), "{kind}: {id} has the keyboard");
            }
        }
    }

    #[test]
    fn the_changes_of_a_file_are_gone_to_from_the_menus() {
        let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]));
        assert_eq!(desk.enabled(&["next_change", "prev_change", "revert_change", "stage_change", "diff_head"]), [true; 5]);
        let view = desk.cx.update_window(desk.handle, |_, window, cx| desk.surfaces.update(cx, |s, cx| s.mount_editor(FILE, 7, window, cx))).unwrap();
        let text = desk.cx.read_entity(&view, |v, cx| v.editor().read(cx).text().to_string());
        let (first, rest) = text.split_once('\n').expect("two lines");
        let head = format!("{first} was\n{rest}");
        desk.cx.update(|cx| view.update(cx, |v, cx| v.set_git(Some(deckhand_editor::git_marks::GitBase { head: head.clone(), index: Some(head.clone()) }), cx)));
        desk.settle();
        desk.blur();
        desk.run("next_change");
        assert!(desk.focused(7) && desk.cx.read_entity(&view, |v, _| v.peeked().is_some()));
        desk.run("revert_change");
        assert_eq!(desk.cx.read_entity(&view, |v, cx| v.editor().read(cx).text().to_string()), head);
        desk.tabs(json!([[8, "shell_tab", {}]]));
        assert_eq!(desk.enabled(&["next_change", "revert_change"]), [false; 2]);
    }

    // It is over the work area, whether a tab is there or not.
    #[test]
    fn a_commits_diff_has_its_keys_without_a_tab() {
        let mut desk = Desk::new(json!([]));
        let keys = ["find_in_file", "find_next", "next_change", "prev_change"];
        let can = |desk: &mut Desk| desk.cx.read_entity(&desk.view, |v, cx| keys.map(|id| v.does(id, &v.now(cx), cx).is_some()));
        assert_eq!(can(&mut desk), [false; 4]);
        let of: crate::surfaces::CommitFile = serde_json::from_value(json!({"root": "/nowhere", "commit": "0123456", "path": "a.rs"})).unwrap();
        desk.cx.update(|cx| desk.surfaces.update(cx, |s, cx| drop(s.mount_commit(of, cx))));
        assert_eq!(can(&mut desk), [true; 4]);
        // and ⌃Tab goes on from under it to the tab used last (which closes it: ide/main.js)
        let tabs = |front: u64| if front == 7 { json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]) } else { json!([[8, "shell_tab", {}], [7, "editor_tab", {"path": FILE}]]) };
        desk.tabs(tabs(8));
        desk.tabs(tabs(7));
        assert_eq!(desk.press("ctrl-tab"), [] as [Value; 0]);
        assert_eq!(desk.hold(""), [json!({"type": "focus_tab", "tab_id": 8})]);
    }

    // The editor's question about one file is over once there is another.
    #[test]
    fn of_two_files_whose_history_is_asked_for_the_last_is_shown() {
        let repo = crate::git::tests::Repo::new();
        let [a, b] = ["a.rs", "b.rs"].map(|name| repo.write(name, "one\n"));
        let mut desk = Desk::new(json!([]));
        desk.cx.update(|cx| {
            desk.view.update(cx, |v, cx| {
                v.show_history(a, None, cx);
                v.show_history(b, Some(BlameCommit { hash: "abc".into(), path: Some("old.rs".into()), ..BlameCommit::default() }), cx);
            })
        });
        desk.settle();
        let ask = desk.ui("ide_git_ask");
        assert_eq!((&ask["path"], &ask["hash"], &ask["was"], &ask["n"]), (&json!("b.rs"), &json!("abc"), &json!("old.rs"), &json!(1)));
        // nor is it waited for when the user asks for the branch's, or goes to another tab
        let ask_then = |desk: &mut Desk, then: &dyn Fn(&mut DeckhandApp, &mut Context<DeckhandApp>)| {
            desk.cx.update(|cx| {
                desk.view.update(cx, |v, cx| {
                    v.show_history(repo.path("a.rs"), None, cx);
                    then(v, cx);
                })
            });
            desk.settle();
            desk.ui("ide_git_ask")
        };
        assert_eq!(ask_then(&mut desk, &|v, cx| v.act(Does::Git("history"), None, cx)), json!({"what": "history", "n": 2}));
        let goes_on = |v: &mut DeckhandApp, cx: &mut Context<DeckhandApp>| {
            let state = json!({"type": "state.full", "state": {"sessions": {"open_sessions": [{"id": 1, "active_tab": 7}], "current_session": 1}, "tabs:1": []}}).to_string();
            v.surfaces.clone().unwrap().update(cx, |s, cx| s.handle_core_msg(&CoreMsg::parse(&state).unwrap(), cx));
        };
        assert_eq!(ask_then(&mut desk, &goes_on), json!({"what": "history", "n": 2}));
    }

    #[test]
    fn the_projects_search_looks_for_what_is_selected() {
        let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}]]));
        let search = json!({"type": "set_focus", "widget": "project_search"});
        assert_eq!((desk.press("shift-cmd-f"), desk.ui("ide_search_text")), (vec![search.clone()], Value::Null));
        // (a match of its find is selected)
        desk.run("select_all_occurrences");
        let selected = desk.cx.read_entity(&desk.surfaces, |s, cx| s.selected_text(7, cx));
        assert!(!selected.is_empty());
        assert_eq!((desk.run("search_project"), desk.ui("ide_search_text")), (vec![search], json!(selected)));
        // its results, from wherever the keyboard is
        for (keys, step) in [("f4", "1 1"), ("f4", "2 1"), ("shift-f4", "3 -1")] {
            desk.press(keys);
            assert_eq!(desk.ui("ide_search_step"), step);
        }
    }

    #[test]
    fn a_replace_in_the_project_is_the_users_and_is_undone_from_anywhere_once() {
        use deckhand_shell::{HostApi as _, Origin};
        let project = tempfile::tempdir().unwrap();
        let file = project.path().join("a.txt");
        std::fs::write(&file, "one one\n").unwrap();
        let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
        desk.blur();
        desk.press("shift-cmd-h");
        assert_eq!([desk.ui("ide_open"), desk.ui("ide_tab"), desk.ui("ide_replace_focus")], [json!(true), json!("search"), json!(1)]);
        assert_eq!(desk.enabled(&["undo_replace"]), [false]);

        let host = desk.cx.read_entity(&desk.view, |v, _| v.host.clone());
        let ask = |desk: &mut Desk, request: Value, look: bool| {
            let (tell, told) = async_channel::unbounded();
            desk.cx.update(|cx| if look { host.look(request, tell, cx) } else { host.replace(request, tell, cx) });
            desk.settle();
            std::iter::from_fn(|| told.try_recv().ok()).last().map(|said| serde_json::from_str::<Value>(&said).unwrap()).unwrap()
        };
        let plan = ask(&mut desk, json!({"type": "search", "root": project.path(), "text": "one", "replace": "two"}), true)["plan"].clone();
        assert_eq!(ask(&mut desk, json!({"plan": plan, "out": []}), false)["places"], 2);
        let text = || std::fs::read_to_string(&file).unwrap();
        assert_eq!((text(), desk.enabled(&["undo_replace"])), ("two two\n".into(), vec![true]));
        assert_eq!((&desk.ui("ide_replaced")["can_undo"], &desk.ui("ide_replaced")["undone"]), (&json!(true), &json!(false)));
        let undo = deckhand_kit::action("undo_replace").unwrap();
        desk.cx.update(|cx| host.run_action(undo, Origin::Mod("tidy".into()), cx));
        desk.settle();
        assert_eq!(text(), "two two\n", "a mod undoes nothing");
        desk.run("undo_replace");
        assert_eq!((text(), desk.enabled(&["undo_replace"])), ("one one\n".into(), vec![false]));
        assert_eq!((&desk.ui("ide_replaced")["can_undo"], &desk.ui("ide_replaced")["undone"]), (&json!(false), &json!(true)));
    }

    #[test]
    fn a_function_key_is_the_terminals_own() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        assert!(desk.focused(7));
        desk.press("f4");
        assert_eq!(desk.ui("ide_search_step"), Value::Null);
        desk.blur();
        desk.press("f4");
        assert_eq!(desk.ui("ide_search_step"), "1 1");
        // ⌃- too: a program undoes with it
        let bound = |desk: &mut Desk, keys: &'static str| {
            let keys = gpui_kit::Keystroke::parse(keys).unwrap();
            desk.cx
                .update_window(desk.handle, |_, window, _| window.bindings_for_action(&menubar::RunAction::new("go_back").unwrap()).iter().any(|b| b.keystrokes().iter().any(|k| k.inner() == &keys)))
                .unwrap()
        };
        assert!(bound(&mut desk, "ctrl--"));
        assert_eq!(desk.enabled(&["go_back", "go_forward", "goto_symbol"]), [false; 3]);
    }

    #[test]
    fn the_terminals_find_bar_opens_and_closes() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        let search = |desk: &mut Desk| desk.cx.read_entity(&desk.surfaces, |s, cx| (s.term_find(7).is_some(), s.terminal(7).unwrap().read(cx).search().is_some()));
        assert_eq!(desk.enabled(&["term_find", "find_in_file", "find_next", "find_replace", "browser_find"]), [true, true, false, false, false]);
        assert!(desk.focused(7));
        for open in ["cmd-f", "term_find"] {
            if open == "cmd-f" {
                desk.press(open)
            } else {
                desk.run(open)
            };
            assert_eq!((search(&mut desk), desk.focused(7)), ((true, true), false), "{open}");
            assert_eq!(desk.enabled(&["find_next", "find_prev"]), [true, true]);
            desk.press("escape");
            assert_eq!((search(&mut desk), desk.focused(7)), ((false, false), true), "{open}: closed, and the terminal has the keyboard");
            assert_eq!(desk.enabled(&["find_next"]), [false]);
        }
        desk.run("term_find");
        desk.tabs(json!([]));
        assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.term_find(7).is_none()), "it goes with its tab");
    }

    #[test]
    fn the_last_tab_the_user_closed_comes_back() {
        let (one, two) = (json!([7, "editor_tab", {"path": FILE}]), json!([8, "claude_tab", {"session_id": "c1", "codex": true}]));
        let others = json!([9, "shell_tab", {}]);
        let mut desk = Desk::new(json!([one, two, others]));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false]);
        assert!(desk.run("close_tab").contains(&json!({"type": "close_tab", "tab_id": 7})));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false], "it is there yet");
        desk.tabs(json!([two, others]));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [true]);
        // by a panel's ×, and not by a mod
        for (tab, by) in [(8, deckhand_shell::Origin::Bundled), (9, deckhand_shell::Origin::Mod("m".into()))] {
            desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.note_close(None, &by, &json!({"type": "close_tab", "tab_id": tab}), cx)));
        }
        desk.tabs(json!([]));
        assert_eq!(desk.press("shift-cmd-t"), [json!({"type": "new_claude_tab", "session": 1, "cwd": "/w", "resume": "c1", "harness": "codex"})]);
        assert_eq!(desk.run("reopen_closed_tab"), [json!({"type": "open_file", "session": 1, "path": FILE})]);
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false]);

        // a close the user was asked about, and called off: another's close later is not theirs
        desk.tabs(json!([one]));
        desk.run("close_tab");
        hear(&mut desk.cx, &desk.view, &[&parked("state.delta", &[r#"{"id":3,"token":"t","class":"tab_close","summary":"Close?","command":{"type":"close_tab","tab_id":7}}"#])]);
        answer(&mut desk.cx, desk.handle, &desk.view, Choice::Cancel);
        desk.tabs(json!([]));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false]);

        // comments_ask_cancel and a core refusal both clear the pending close
        desk.tabs(json!([one]));
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.note_close(Some("s1"), &deckhand_shell::Origin::Bundled, &json!({"type": "close_tab", "tab_id": 7}), cx)));
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.note_close(None, &deckhand_shell::Origin::Bundled, &json!({"type": "comments_ask_cancel"}), cx)));
        desk.tabs(json!([]));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false]);

        desk.tabs(json!([one]));
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.note_close(Some("s2"), &deckhand_shell::Origin::Bundled, &json!({"type": "close_tab", "tab_id": 7}), cx)));
        hear(&mut desk.cx, &desk.view, &[r#"{"type":"result","id":"s2","result":{"ok":false,"error":"refused"}}"#]);
        desk.tabs(json!([]));
        assert_eq!(desk.enabled(&["reopen_closed_tab"]), [false]);
    }

    impl Desk {
        /// ⌃ and what else is held now, and what was asked of the core for it.
        fn hold(&mut self, keys: &'static str) -> Vec<Value> {
            let modifiers = if keys.is_empty() { Modifiers::default() } else { Keystroke::parse(keys).unwrap().modifiers };
            let event = gpui_kit::PlatformInput::ModifiersChanged(gpui_kit::ModifiersChangedEvent { modifiers, capslock: Default::default() });
            self.cx.update_window(self.handle, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
            self.settle()
        }
    }

    /// With the keyboard in each kind of tab: nothing is asked of the core until ⌃ is let go of, and then only
    /// for the tab used before this one. The list is there once ⌃ was held for a moment.
    #[test]
    fn ctrl_tab_goes_to_the_tab_used_last_wherever_the_keyboard_is() {
        let all = [
            json!([7, "editor_tab", {"path": FILE}]),
            json!([8, "shell_tab", {}]),
            json!([9, "browser_tab", {"url": "https://a.test"}]),
            json!([10, "app_tab", {"argv": ["/bin/false"], "cwd": "/p", "app_status": "running"}]),
            json!([11, "shell_tab", {}]),
        ];
        // (the core has them in this order, and the first has the focus)
        let front = |id: u64| json!([all.iter().filter(|tab| tab[0] == id).chain(all.iter().filter(|tab| tab[0] != id)).collect::<Vec<_>>()][0]);
        let go = |id: u64| json!({"type": "focus_tab", "tab_id": id});
        let none: [Value; 0] = [];
        let mut desk = Desk::new(front(10));
        for (before, id) in [(10, 9), (9, 8), (8, 7), (7, 10)] {
            desk.tabs(front(id));
            assert!(desk.focused(id), "{id}");
            // quick: no list
            desk.hold("ctrl-a");
            assert_eq!(desk.press("ctrl-tab"), none, "{id}: nothing is chosen yet");
            assert_eq!(desk.ui("tab_switcher"), Value::Null);
            assert_eq!(desk.hold(""), [go(before)], "{id}");
            // held, there and back; a tab nobody looked at is last
            desk.press("ctrl-tab");
            desk.cx.advance_clock(HOLD);
            desk.settle();
            let list = desk.ui("tab_switcher");
            assert_eq!((&list["at"], &list["tabs"][0], &list["tabs"][1], &list["tabs"][4]), (&json!(1), &json!(id), &json!(before), &json!(11)));
            desk.press("ctrl-tab");
            assert_eq!((desk.ui("tab_switcher")["at"].clone(), desk.hold("ctrl-shift-a")), (json!(2), vec![]));
            desk.press("ctrl-shift-tab");
            assert_eq!(desk.ui("tab_switcher")["at"], 1);
            // another key is nobody's (⌃J joins lines in the editor), and Esc leaves it as it was
            assert_eq!(desk.press("ctrl-j"), none);
            assert_eq!(desk.press("ctrl-alt-cmd-a"), none); // (a menu's own)
            desk.press("ctrl-escape");
            assert_eq!((desk.ui("tab_switcher"), desk.hold("")), (Value::Null, vec![]), "{id}");
            assert_eq!(desk.press("ctrl-j").iter().any(|asked| asked["type"] == "doc_edit"), id == 7, "{id}: the editor has its keys again");
        }
        // all the way around is no change
        (0..5).for_each(|_| drop(desk.press("ctrl-tab")));
        assert_eq!(desk.hold(""), none);
        // from the menu and the palette it is one step
        assert_eq!(desk.run("recent_tab"), [go(7)]);
        assert_ne!(desk.press("ctrl-alt-cmd-a"), none, "the menu's keys are its own again");
    }

    #[test]
    fn ctrl_tab_has_no_part_in_what_the_user_does_not_see() {
        let (one, two, three) = (json!([7, "shell_tab", {}]), json!([8, "shell_tab", {}]), json!([9, "shell_tab", {}]));
        let mut desk = Desk::with_panels(json!([one]), "{}");
        assert_eq!((desk.enabled(&["recent_tab"]), desk.press("ctrl-tab"), desk.hold("")), (vec![false], vec![], vec![]), "it is alone");
        desk.tabs(json!([two, one]));
        // the window is not in front: a tab the core brings there was not looked at
        let other = desk.cx.open_window(size(px(100.), px(100.)), |_, cx| cx.new(|_| gpui_kit::Empty)).unwrap();
        desk.cx.update_window(other.into(), |_, window, _| window.activate_window()).unwrap();
        desk.cx.run_until_parked();
        assert!(!desk.cx.update_window(desk.handle, |_, window, _| window.is_window_active()).unwrap());
        desk.tabs(json!([two, one, three])); // and one that opens behind it
        desk.tabs(json!([one, two, three]));
        assert_eq!(desk.cx.read_entity(&desk.view, |v, _| v.recent.order().to_vec()), [8, 7], "8 while it was in front, 7 before that");
        desk.cx.update_window(desk.handle, |_, window, _| window.activate_window()).unwrap();
        desk.settle();
        assert_eq!((desk.enabled(&["recent_tab"]), desk.press("ctrl-tab"), desk.hold("")), (vec![true], vec![], vec![json!({"type": "focus_tab", "tab_id": 8})]));
        desk.tabs(json!([two, one, three]));
        // the tab it is at closes meanwhile
        desk.press("ctrl-tab");
        desk.tabs(json!([two, three]));
        assert_eq!(desk.hold(""), [json!({"type": "focus_tab", "tab_id": 9})]);
        // nothing goes on behind a dialog
        desk.run("edit_ui");
        assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.is_covered()));
        desk.blur(); // (the dialog has the keyboard, not the terminal, where the shortcut is nothing)
        assert_eq!((desk.press("ctrl-tab"), desk.hold("")), (vec![], vec![]));
        desk.run("edit_ui");
        assert!(!desk.cx.read_entity(&desk.surfaces, |s, _| s.is_covered()));
        // a prompt comes over it: the walk is over, and the keys are the prompt's
        desk.press("ctrl-tab");
        hear(&mut desk.cx, &desk.view, &[&parked("state.delta", &[r#"{"id":3,"token":"t","class":"tab_close","summary":"Close?","command":{"type":"close_tab","tab_id":9}}"#])]);
        desk.settle();
        assert_eq!((desk.press("ctrl-tab"), desk.hold("")), (vec![], vec![]));
        assert!(desk.cx.read_entity(&desk.view, |v, _| v.recent.walk().is_none()));
    }

    /// The user's own key for it is the switcher's alone, and with ⇧ whose it was before.
    #[test]
    fn a_key_the_user_gave_the_switcher_is_nobody_elses() {
        let tabs = json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]);
        let edits = |asked: &[Value]| asked.iter().filter(|asked| asked["type"] == "doc_edit").count();
        // in an editor ⌥↑ moves a line, and ⌥⇧↑ copies it
        let mut desk = Desk::with_keys(tabs.clone(), r#"{"recent_tab": "alt-down"}"#);
        assert!(desk.focused(7));
        assert_eq!(edits(&desk.press("alt-down")), 0);
        assert_eq!(desk.hold(""), [json!({"type": "focus_tab", "tab_id": 8})]);
        assert_eq!(edits(&desk.press("alt-shift-down")), 1);
        assert!(desk.cx.read_entity(&desk.view, |v, _| v.recent.walk().is_none()));
        // (also when there is no other tab)
        desk.tabs(json!([tabs[0]]));
        assert_eq!((edits(&desk.press("alt-down")), desk.hold("")), (0, vec![]));

        // a menu's: ⇧⌘E is the files
        let mut desk = Desk::with_keys(tabs, r#"{"recent_tab": "cmd-e"}"#);
        let asks = |desk: &mut Desk| desk.cx.read_entity(&desk.view, |v, _| v.explorer_asks);
        let before = asks(&mut desk);
        desk.press("shift-cmd-e");
        assert!(asks(&mut desk) > before && desk.cx.read_entity(&desk.view, |v, _| v.recent.walk().is_none()));
        desk.press("cmd-e");
        assert_eq!(desk.hold(""), [json!({"type": "focus_tab", "tab_id": 8})]);

        // the first key of two is taken as well, and then the second
        let mut desk = Desk::with_keys(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]), r#"{"recent_tab": "ctrl-alt-j", "show_files": "ctrl-alt-shift-j ctrl-e"}"#);
        let before = asks(&mut desk);
        desk.press("ctrl-alt-shift-j");
        assert!(asks(&mut desk) == before && desk.cx.read_entity(&desk.view, |v, _| v.recent.walk().is_none()));
        desk.press("ctrl-e");
        assert!(asks(&mut desk) > before);
        desk.press("ctrl-alt-j");
        assert_eq!(desk.hold(""), [json!({"type": "focus_tab", "tab_id": 8})]);
    }

    #[test]
    fn no_way_to_the_last_tab_leads_behind_a_dialog() {
        let mut desk = Desk::with_panels(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]), r#"{"recent_tab": "f6"}"#);
        let go = [json!({"type": "focus_tab", "tab_id": 8})];
        assert_eq!(desk.press("f6"), go);
        desk.run("edit_ui");
        desk.blur(); // (the dialog has the keyboard)
        assert_eq!((desk.press("f6"), desk.run("recent_tab"), desk.enabled(&["recent_tab"])), (vec![], vec![], vec![false]));
        assert!(!desk.focused(7), "the file does not take it");
        desk.run("edit_ui");
        // from the palette, which closes before it does it
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("palette_open", json!(true), cx)));
        desk.settle();
        assert!(desk.cx.read_entity(&desk.surfaces, |s, _| s.is_covered()));
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "Last used tab", cx)).unwrap();
        assert_eq!(desk.press("enter"), go);
    }

    /// While the user is asked whether text may go nothing of it is saved. Discard discards; Cancel resumes.
    #[test]
    fn a_prompt_to_close_never_saves_what_it_asks_about() {
        let settings = |autosave| EditorSettings { autosave, ..Default::default() };
        let tabs = json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]);
        let saves = |asked: Vec<Value>| asked.iter().filter(|asked| asked["type"] == "doc_save").count();
        let after = |desk: &mut Desk, time: Duration| {
            let mut asked = desk.settle();
            desk.cx.advance_clock(time);
            asked.extend(desk.settle());
            saves(asked)
        };
        let long = Duration::from_secs(10);
        for autosave in [Autosave::Pause, Autosave::Leave] {
            for closes_tab in [false, true] {
                for discards in [false, true] {
                    let told = format!("{autosave:?}, a tab: {closes_tab}, discards: {discards}");
                    let mut desk = Desk::new(tabs.clone());
                    desk.cx.update(|cx| desk.view.update(cx, |_, cx| cx.set_global(settings(autosave))));
                    desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
                    assert_eq!(after(&mut desk, Duration::ZERO), 0);
                    let ask = json!({"type": "close_tab", "tab_id": 7});
                    if closes_tab {
                        hear(&mut desk.cx, &desk.view, &[&parked("state.delta", &[&json!({"id": 3, "token": "t", "class": "tab_close", "summary": "Close?", "command": ask}).to_string()])]);
                    } else {
                        let view = desk.view.clone();
                        assert!(!desk.cx.update_window(desk.handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap());
                    }
                    assert_eq!(after(&mut desk, long), 0, "{told}: it is asked");
                    let choice = if discards { Choice::Approve } else { Choice::Cancel };
                    answer(&mut desk.cx, desk.handle, &desk.view, choice);
                    if !discards {
                        hear(&mut desk.cx, &desk.view, &[&parked("state.delta", &[])]);
                        // (the keyboard is in the file again; it goes elsewhere)
                        let mut saved = after(&mut desk, long);
                        desk.blur();
                        saved += after(&mut desk, long);
                        assert_eq!(saved, 1, "{told}");
                    } else if closes_tab {
                        // the core has not done it yet
                        desk.cx.advance_clock(long);
                        draw(&mut desk.cx, desk.handle);
                        let mut asked = desk.settle();
                        asked.extend(desk.tabs(json!([tabs[1]])));
                        assert!(asked.iter().any(|asked| asked["type"] == "close_tab" && asked["confirm"] == "t"), "{told}: {asked:?}");
                        assert_eq!(saves(asked) + after(&mut desk, long), 0, "{told}");
                    } else {
                        assert!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_err(), "{told}: the window closed");
                        desk.cx.advance_clock(long);
                        desk.cx.run_until_parked();
                        assert_eq!(saves(desk.link.sent().into_iter().map(|m| m["command"].clone()).collect()), 0, "{told}");
                    }
                }
            }
        }
    }

    /// The panel's change is not written under the text of an editor that has the same file with changes.
    #[test]
    fn a_setting_is_not_written_under_unsaved_text_of_its_file() {
        let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
        let (dir, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (file, theirs) = (dir.path().join(editor_file::NAME), own.path().join("mine.json"));
        std::fs::write(&theirs, "{}").unwrap();
        std::os::unix::fs::symlink(&theirs, &file).unwrap();
        desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
        let change = |desk: &mut Desk| desk.set_editor(json!({"tab_size": 2}));
        // (by the name it has where the link leads)
        desk.tabs(json!([[7, "editor_tab", {"path": theirs.canonicalize().unwrap()}]]));
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
        desk.settle();
        assert!(change(&mut desk).unwrap_err().contains("not saved"));
        assert_eq!(desk.ui("editor")["tab_size"], 4, "the panels show what is so");
        assert_eq!(std::fs::read_to_string(&theirs).unwrap(), "{}");
        desk.press("cmd-s");
        // (typed after the press, and before the window gets to write)
        let answer = desk.ask_editor(json!({"tab_size": 2}));
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
        desk.cx.run_until_parked();
        assert!(answer.take().unwrap().unwrap_err().contains("not saved"));
        desk.press("cmd-s");
        change(&mut desk).unwrap();
        assert!(std::fs::read_to_string(&theirs).unwrap().contains("tab_size"));
    }

    impl Desk {
        /// A press in Settings, up to its answer.
        fn set_editor(&mut self, settings: Value) -> Result<(), String> {
            let answer = self.ask_editor(settings);
            self.cx.run_until_parked();
            answer.take().expect("an answer")
        }

        fn ask_editor(&mut self, mut settings: Value) -> Rc<Cell<Option<Result<(), String>>>> {
            settings["type"] = json!("set_editor");
            let answer = Rc::new(Cell::new(None));
            let to = answer.clone();
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.set_editor(&settings, move |_, done, _| to.set(Some(done)), cx)));
            answer
        }
    }

    /// Another program has the lock, and is not waited for long: nothing is written, the user hears why, and the
    /// panels show what is so all the while. The window goes on meanwhile.
    #[test]
    fn a_lock_on_the_editors_settings_does_not_hold_up_the_window() {
        let mut desk = Desk::new(json!([[8, "shell_tab", {}]]));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(editor_file::NAME);
        desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
        // (the lock is of the opened folder, not of the process: this is another program's to the window)
        let theirs = std::fs::File::open(dir.path()).unwrap();
        theirs.lock().unwrap();
        let free = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (enough, waits) = mpsc::channel::<()>();
        let let_go = std::thread::spawn({
            let free = free.clone();
            move || {
                if waits.recv_timeout(Duration::from_secs(3)).is_err() {
                    free.store(true, std::sync::atomic::Ordering::SeqCst);
                }
                drop(theirs);
            }
        });
        let answer = desk.ask_editor(json!({"autosave": "leave"}));
        assert_eq!((desk.ui("editor")["autosave"].clone(), answer.take()), (json!("off"), None), "it is not in force yet");
        desk.cx.run_until_parked();
        assert!(!free.load(std::sync::atomic::Ordering::SeqCst), "it waited for the lock");
        assert!(answer.take().unwrap().unwrap_err().contains("Try again"));
        assert_eq!((desk.ui("editor")["autosave"].clone(), file.exists()), (json!("off"), false));
        enough.send(()).unwrap();
        let_go.join().unwrap();
        // two presses at once are both written
        let asked = [json!({"tab_size": 2}), json!({"wrap_code": true})].map(|settings| desk.ask_editor(settings));
        desk.cx.run_until_parked();
        assert!(asked.iter().all(|answer| answer.take() == Some(Ok(()))));
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), json!({"tab_size": 2, "wrap_code": true}));
    }

    /// The window goes once what was chosen is in the file.
    #[test]
    fn closing_waits_for_a_setting_that_is_being_written() {
        let desk = &mut Desk::new(json!([[8, "shell_tab", {}]]));
        let dir = tempfile::tempdir().unwrap();
        desk.cx.update(|cx| desk.view.update(cx, |v, _| v.editor_file = EditorFile::open(Some(dir.path()))));
        let _asked = desk.ask_editor(json!({"autosave": "leave"}));
        let view = desk.view.clone();
        let closes = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, cx| view.update(cx, |v, cx| v.close(window, cx))).unwrap();
        for _again in 0..2 {
            assert!(closes(desk));
            assert!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_ok(), "the program would end, and the choice with it");
        }
        // what is written while it waits is asked about, as at any other time
        let form = |desk: &mut Desk, state: &str| desk.cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", state.into(), cx)));
        form(desk, "edit unsaved");
        desk.cx.run_until_parked();
        assert!(std::fs::read_to_string(dir.path().join(editor_file::NAME)).is_ok_and(|text| text.contains("leave")));
        assert_eq!(prompt(&desk.cx, &view), Some(PromptKey::Quit));
        answer(&mut desk.cx, desk.handle, &view, Choice::Cancel);
        // … also when the user agreed to lose something: a draft that was unsaved then may have more in it since
        for (agreed, then, asks) in [("edit", "edit unsaved", true), ("edit unsaved", "edit unsaved", true), ("edit unsaved", "edit", false)] {
            form(desk, agreed);
            let _asked = desk.ask_editor(json!({"autosave": "pause"}));
            let notice = QuitNotice { unsaved: vec![], job_draft: agreed != "edit", sessions_run_on: false, then: None };
            desk.cx.update_window(desk.handle, |_, window, cx| view.update(cx, |v, cx| v.leave(&notice, window, cx))).unwrap();
            form(desk, then);
            desk.cx.run_until_parked();
            assert_eq!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_ok(), asks);
            if asks {
                assert_eq!(prompt(&desk.cx, &view), Some(PromptKey::Quit));
                answer(&mut desk.cx, desk.handle, &view, Choice::Cancel);
            }
        }
        assert!(desk.cx.update_window(desk.handle, |_, _, _| ()).is_err(), "the window closed");
    }

    /// A press in Settings, the file, the panels, and an editor that is open: one is the others'.
    #[test]
    fn the_editors_settings_are_the_files_the_panels_and_the_open_editors() {
        let mut desk = Desk::new(json!([[7, "editor_tab", {"path": FILE}], [8, "shell_tab", {}]]));
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(editor_file::NAME);
        desk.cx.update(|cx| {
            desk.view.update(cx, |v, cx| {
                (v.data_dir, v.editor_file) = (Some(dir.path().into()), EditorFile::open(Some(dir.path())));
                v.watch_editor_file(cx);
            });
        });
        desk.set_editor(json!({"autosave": "leave", "final_newline": true})).unwrap();
        assert_eq!(desk.ui("editor")["autosave"], "leave");
        assert_eq!(serde_json::from_str::<Value>(&std::fs::read_to_string(&file).unwrap()).unwrap(), json!({"autosave": "leave", "final_newline": true}));
        assert!(desk.set_editor(json!({"autosave": "always"})).is_err());

        // the keyboard goes to the other tab: the file is saved, and nobody is told so
        assert!(desk.focused(7));
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "x", cx)).unwrap();
        assert!(!desk.settle().iter().any(|asked| asked["type"] == "doc_save"));
        let toasts = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap();
        let before = toasts(&mut desk);
        let mut asked = desk.tabs(json!([[8, "shell_tab", {}], [7, "editor_tab", {"path": FILE}]]));
        asked.retain(|asked| asked["type"] == "doc_save");
        assert_eq!((asked.len(), toasts(&mut desk)), (1, before), "{asked:?}");

        // another program writes the file, and then breaks it: that is said once, and changes nothing
        std::fs::write(&file, r#"{"tab_size": 8}"#).unwrap();
        let mut until = |ready: &dyn Fn(&Value) -> bool| {
            let late = Instant::now() + Duration::from_secs(20);
            desk.cx.run_until_parked();
            while !ready(&desk.ui("editor")) {
                assert!(Instant::now() < late, "{}", desk.ui("editor"));
                std::thread::sleep(Duration::from_millis(20));
                desk.cx.run_until_parked();
            }
        };
        until(&|editor| editor["tab_size"] == 8 && editor["autosave"] == "off");
        std::fs::write(&file, "{").unwrap();
        until(&|editor| editor["problem"].as_str().unwrap().contains("cannot be read") && editor["tab_size"] == 8);
        // it is a link from now on: what is written where that leads counts too
        let own = tempfile::tempdir().unwrap();
        let theirs = own.path().join("mine.json");
        std::fs::write(&theirs, r#"{"tab_size": 3}"#).unwrap();
        std::fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(&theirs, &file).unwrap();
        until(&|editor| editor["tab_size"] == 3);
        // (it is read once more when its folder begins to be watched: that is not what is meant)
        std::thread::sleep(Duration::from_millis(1500));
        until(&|editor| editor["tab_size"] == 3);
        std::fs::write(&theirs, r#"{"tab_size": 5}"#).unwrap();
        until(&|editor| editor["tab_size"] == 5);
        assert_eq!(toasts(&mut desk), before + 1);
    }

    #[test]
    fn menu_items_that_once_did_nothing_do_something() {
        let mut desk = Desk::with_panels(json!([[7, "shell_tab", {}]]), "{}");
        for (keys, command) in [("cmd-/", json!({"type": "set_focus", "widget": "shortcuts"})), ("alt-shift-cmd-f", json!({"type": "set_focus", "widget": "sidebar_filter"}))] {
            assert_eq!(desk.press(keys), [command], "{keys}");
        }
        for open in [true, false] {
            desk.press("alt-cmd-u");
            assert_eq!(desk.cx.read_entity(&desk.view, |v, cx| (v.inspect_open(cx), v.gallery_open(cx))), (open, false));
            desk.run("edit_ui");
            assert_eq!(desk.ui("kit_gallery"), true);
            desk.run("edit_ui");
            assert_eq!(desk.ui("kit_gallery"), false);
        }
        assert_eq!(desk.run("show_tool_library"), [json!({"type": "set_focus", "widget": "settings_tools"})]);
        assert_eq!(desk.run("show_project_settings"), [json!({"type": "set_focus", "widget": "settings:project_files"})]);
        // a project's tools are a page that only this window knows of: Settings opens on it, and takes the request back
        assert_eq!(desk.run("show_tools")[0], json!({"type": "set_focus", "widget": "settings"}));
        assert_eq!((desk.ui("settings_open"), desk.ui("settings_page")), (json!(true), Value::Null));
        // git is asked by the IDE panel, each time anew; a file's commits are of its own checkout
        for (n, (id, what)) in [("git_branches", "branches"), ("git_sync", "sync"), ("git_history", "history")].into_iter().enumerate() {
            assert_eq!((desk.run(id), desk.ui("ide_git_ask")), (vec![], json!({"what": what, "n": n + 1})));
        }
        assert_eq!((desk.ui("ide_open"), desk.ui("ide_tab")), (json!(true), json!("history")));
        // the project's files take the keyboard each time, whether the drawer is open or not
        for n in 1..=2 {
            assert_eq!(desk.press("shift-cmd-e"), [] as [Value; 0]);
            assert_eq!((desk.ui("ide_open"), desk.ui("explorer_ask")), (json!(true), json!({"what": "focus", "n": n})));
        }
        // the file on screen is shown in the Explorer
        assert_eq!(desk.enabled(&["files_reveal_active"]), [false], "a terminal is no file");
        desk.tabs(json!([[7, "editor_tab", {"path": FILE}]]));
        desk.run("files_reveal_active");
        assert_eq!((desk.ui("ide_open"), desk.ui("ide_tab"), desk.ui("explorer_ask")["what"].clone()), (json!(true), json!("tree"), json!("reveal")));
    }

    // ---- nothing between the core and the window is forgotten ----
    //
    // These lists are all that has nobody to answer, send or fill it as far as the test below can drive the
    // window, each with why. A new request, command or fact is on none of them, so the test asks for its owner.
    // One that got an owner is not on its list any more: the test asks for that too.

    const UNANSWERED: &[(&str, &str)] = &[
        ("none", "it asks nothing"),
        ("copy_selection", "there is no selection here: deckhand-terminal's tests/view.rs has one"),
        ("changes_diff", "for a window in the core's own process: this one has the diff of the core's views"),
        ("changes_rewind", "as `changes_diff`"),
        ("commit_message_clear", "the panel empties its field once the commit is made"),
        ("watch_sync", "the folders come with the state (`live.watch`), which this one goes by"),
        ("job_sheet_saved", "the panel hears of it by its command's own answer"),
        ("app_boxes", "no app runs here: deckhand-app-tab's tests/app_tab.rs has one"),
    ];

    const UNSENT: &[(&str, &str)] = &[
        ("comment_add", "no page is open here: `a_picked_element_becomes_a_comment_with_a_marker` in deckhand-browser's tests"),
        ("git_head_done", "the window reads HEAD by itself (`Surfaces::read_base`)"),
        ("doc_reload", "nothing changes on disk here: `a_reload_nobody_agreed_to_leaves_unsaved_text` in surfaces.rs"),
    ];

    const UNFILLED: &[(&str, &str)] = &[
        ("case_reject_ns", "nobody reads it"),
        ("panes.frame", "the core keeps it and reads it nowhere: a press was sent to its pane by it, which GPUI does now"),
        ("setup", "the core reads its own setup views since the window's sheet went"),
    ];

    /// What only an app tab says, which only a Mac can have.
    const OF_APPS: (&str, [&str; 4]) = ("app_socket", ["app", "frames_device", "frames_key", "frames_service"]);

    /// What the core can see of a request, beside its answer.
    fn traces(desk: &mut Desk) -> String {
        let surfaces = desk.surfaces.clone();
        desk.cx.update(|cx| {
            let traces = surfaces.read(cx).traces();
            let copied = cx.read_from_clipboard().and_then(|c| c.text());
            let v = desk.view.read(cx);
            #[cfg(target_os = "macos")]
            let copied = (copied, v.machine.clipboard().0);
            format!("{traces} {copied:?} {:?} {:?} {} {}", v.machine.did, v.connection, v.quit_requested, v.shell.read(cx).state()["ui"])
        })
    }

    #[test]
    fn nothing_between_the_core_and_the_window_is_forgotten() {
        struct Nobody;
        impl WindowHost for Nobody {}
        let names = |list: &[(&'static str, &str)]| list.iter().map(|(name, why)| (!why.is_empty()).then_some(*name).unwrap()).collect::<BTreeSet<_>>();

        // the requests: each changes something here, or has another answer than a window that does nothing
        let mut quiet = BTreeSet::new();
        for op in WindowOp::ALL {
            let mut desk = Desk::new(json!([[7, "shell_tab", {}], [9, "editor_tab", {"path": FILE}]]));
            desk.facts();
            let tab = if *op == WindowOp::ViewMoved { 9 } else { 7 };
            if *op == WindowOp::ViewMoved {
                desk.tabs(json!([[9, "editor_tab", {"path": FILE}]]));
            }
            if *op == WindowOp::JobSheetHoldsQuit {
                desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.set_ui("job_form", "edit unsaved".into(), cx)));
            }
            let mut request = json!({
                "op": op.wire_name(), "tab_id": tab, "text": "https://a.test", "path": desk._dirs[0].path(), "message": "m", "count": 1, "line": 3, "anchor": "", "mode": "dark", "setup": "begin",
                "kind": {"editor_tab": {"path": FILE}},
            });
            if *op == WindowOp::ClipboardClearIf {
                let count = desk.ask(json!({"op": "clipboard_secret", "text": "t"}))["count"].take();
                request["count"] = count;
            }
            // (the panels hear of what Deckhand did to files a moment later)
            desk.cx.advance_clock(OURS_FOR);
            let before = traces(&mut desk);
            let answer: WindowReply = serde_json::from_value(desk.ask(request.clone())).unwrap_or_default();
            desk.cx.advance_clock(OURS_FOR);
            if traces(&mut desk) == before && answer == run_request(&mut Nobody, &serde_json::from_value(request).unwrap()) {
                quiet.insert(op.wire_name());
            }
        }
        let mut unanswered = names(UNANSWERED);
        if cfg!(not(target_os = "macos")) {
            unanswered.insert("clipboard_clear_if"); // (no count of its changes there)
        }
        assert_eq!(quiet, unanswered, "left: what nobody answers; right: what the list has");

        // the commands and the facts, as the user goes through the window
        let mut told = Vec::new();
        let mut over = |mut desk: Desk| {
            desk.settle();
            // (this much is said of panes nobody measured, and where there is no find or it found nothing)
            let unmeasured = desk.cx.update_window(desk.handle, |_, window, cx| json!(window_facts(window, cx).centre)).unwrap();
            for m in &mut desk.told {
                if m["facts"]["centre"] == unmeasured {
                    m["facts"]["centre"] = json!(WindowFacts::default().centre);
                }
                if m["facts"]["md"]["matches"] == -1 {
                    m["facts"]["md"]["matches"] = json!(0);
                }
            }
            told.append(&mut desk.told);
        };
        let other = |desk: &mut Desk| {
            let other: AnyWindowHandle = desk.cx.open_window(size(px(10.0), px(10.0)), |_, cx| cx.new(|_| gpui_kit::Empty)).unwrap().into();
            for window in [other, desk.handle] {
                desk.cx.update_window(window, |_, window, _| window.activate_window()).unwrap();
                desk.settle();
            }
        };
        let mut desk = split_desk(); // it has two panes
        let mut views = split_views();
        views["tabs"]["items"][0]["unseen"] = json!(true);
        views["notifications"] = json!({"unread": 1});
        views["navigation"] = json!({"left_tab": "sessions", "focus_widget": "usage", "focus_target": ""});
        (views["jobs"], views["atlas"], views["settings"]) = (json!({"items": []}), json!({}), json!({}));
        desk.views(views);
        desk.views(json!({"navigation": {"left_tab": "sessions", "focus_widget": "", "focus_target": ""}}));
        other(&mut desk);
        desk.ask(json!({"op": "job_sheet", "job_sheet": {"open": true}}));
        for _ in 0..4 {
            desk.settle();
            desk.cx.advance_clock(Duration::from_millis(20));
        }
        // (a folder that is watched from now on is one that changed)
        let folder = desk._dirs[0].path().canonicalize().unwrap();
        desk.ask(json!({"op": "watch_folder", "path": folder}));
        let until = Instant::now() + Duration::from_secs(20);
        while !desk.told.iter().any(|m| m["command"].get("fs_changed").is_some()) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
            desk.settle();
        }
        desk.cx.simulate_window_visibility_change(desk.handle, WindowVisibility::Hidden);
        over(desk);

        let mut desk = Desk::new(json!([[7, "claude_tab", {}]]));
        // what the core takes from the window alone, as Deckhand's own panels ask for it
        let host = desk.cx.read_entity(&desk.view, |v, _| v.host.clone());
        for (id, command) in [
            (1, json!({"type": "new_chat", "project_id": 3})),
            (2, json!({"type": "claude_status_dismiss", "tab_id": 7})),
            (3, json!({"type": "harness_install", "item": "claude", "command": "claude update"})),
        ] {
            use deckhand_shell::{HostApi as _, Origin, Request};
            desk.cx.update(|cx| host.send(id, Request::Ui { origin: Origin::Bundled, command }, cx));
            desk.settle();
        }
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "state.delta", "sections": {"live": {"live": {"holder_restart": true}}}}).to_string()]);
        desk.run("restart_session_holder");
        desk.type_in(7, "a");
        desk.tabs(json!([[9, "browser_tab", {"url": "https://a.test"}]]));
        let page = desk.cx.update(|cx| desk.surfaces.read(cx).mount_browser_tab(9, cx)).unwrap();
        desk.cx.update_window(desk.handle, |_, window, cx| page.update(cx, |page, cx| page.focus_address(window, cx))).unwrap();
        desk.settle();
        desk.blur();
        desk.tabs(json!([[11, "markdown_tab", {"path": "/p/links.md"}]]));
        desk.settle();
        desk.cx.update_window(desk.handle, |_, window, cx| desk.surfaces.update(cx, |s, cx| s.in_editor(11, deckhand_kit::CodeCommand::Find, window, cx))).unwrap();
        desk.settle();
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "one", cx)).unwrap();
        desk.settle();
        desk.tabs(json!([[12, "editor_tab", {"path": FILE}]]));
        desk.press("x");
        #[cfg(target_os = "macos")]
        {
            let _renderer = gpui_kit::platform::current_headless_renderer(); // the frames' device
            // (it starts once the core gave a token: no program runs)
            let app = json!({"new_app_tab": {"session": 1, "title": "A", "argv": ["/usr/bin/false"], "cwd": "/"}});
            hear(&mut desk.cx, &desk.view, &[&json!({"type": "tab_host.call", "id": "h", "tab_id": 13, "caller": {"kind": "ui"}, "command": app}).to_string()]);
        }
        over(desk);

        let sent: BTreeSet<&str> = told.iter().filter(|m| m["type"] == "window.command").flat_map(|m| m["command"].as_object().unwrap().keys().map(String::as_str)).collect();
        let unsent: BTreeSet<&str> = WindowCommand::NAMES.into_iter().filter(|name| !sent.contains(name)).collect();
        let mut listed = names(UNSENT);
        if cfg!(not(target_os = "macos")) {
            listed.insert(OF_APPS.0);
        }
        assert_eq!(unsent, listed, "left: what nobody sends; right: what the list has");

        /// The fields that are other than in `nothing`, those of a record by their own names.
        fn filled(value: &Value, nothing: &Value, at: &str, out: &mut BTreeSet<String>) {
            for (key, value) in value.as_object().into_iter().flatten() {
                if *value == nothing[key] {
                    continue;
                }
                let at = format!("{at}{key}");
                match (value, at.as_str()) {
                    (Value::Array(rows), "panes") => rows.iter().for_each(|row| filled(row, &json!(PaneFact::default()), "panes.", out)),
                    (Value::Object(_), "md") => filled(value, &json!(MdFacts::default()), "md.", out),
                    _ => {}
                }
                out.insert(at);
            }
        }
        let mut full = BTreeSet::new();
        for m in &told {
            match m["type"].as_str() {
                Some("window.facts") => filled(&m["facts"], &json!(WindowFacts::default()), "", &mut full),
                Some("window.tab_facts") => filled(&m["facts"], &json!(TabFacts::default()), "", &mut full),
                _ => {}
            }
        }
        let fields = |of: Value, at: &str| of.as_object().unwrap().keys().map(|key| format!("{at}{key}")).collect::<Vec<_>>();
        let all = [fields(json!(WindowFacts::default()), ""), fields(json!(PaneFact::default()), "panes."), fields(json!(TabFacts::default()), ""), fields(json!(MdFacts::default()), "md.")];
        let unfilled: BTreeSet<String> = all.concat().into_iter().filter(|field| !full.contains(field)).collect();
        let mut listed: BTreeSet<String> = names(UNFILLED).into_iter().map(str::to_owned).collect();
        if cfg!(not(target_os = "macos")) {
            listed.extend(OF_APPS.1.map(str::to_owned));
        }
        assert_eq!(unfilled, listed, "left: what nobody fills; right: what the list has");
    }

    // Every request that wants an answer gets one, and what this window doesn't do is never ok:
    // the core goes on with a quit, and says a link could not be opened.
    #[test]
    fn window_requests_get_honest_answers() {
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        for op in WindowOp::ALL.iter().filter(|op| !matches!(op, WindowOp::Quit | WindowOp::ViewedFrom)) {
            hear(&mut cx, &view, &[&json!({"type": "window.request", "id": "q1", "request": {"op": op.wire_name(), "text": "https://example.test"}}).to_string()]);
            // (what a request opens may have a question of its own for the core: Setup does)
            let sent: Vec<Value> = link.sent().into_iter().filter(|m| m["type"] == "window.reply").collect();
            assert_eq!(sent.len(), 1, "{}: one reply: {sent:?}", op.wire_name());
            assert_eq!(sent[0]["id"], "q1");
            let does = *op == WindowOp::OpenUrl || cfg!(target_os = "macos") && *op == WindowOp::ClipboardSecret;
            assert_eq!(sent[0]["reply"]["ok"], does, "{}", op.wire_name());
        }
        hear(&mut cx, &view, &[r#"{"type":"window.request","id":"","request":{"op":"open_url"}}"#]);
        assert!(link.sent().is_empty(), "id \"\": no reply wanted");
        cx.read_entity(&view, |v, _| assert!(!v.quit_requested && matches!(v.connection, ConnectionState::Connected(_))));
    }

    #[test]
    fn viewed_from_and_quit_reach_the_window() {
        for (count, who) in [(0, "Viewed from studio"), (1, "Viewed in a browser (studio)")] {
            let (mut cx, _, view) = open_app(Launch::None);
            let _link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&json!({"type": "window.request", "id": "", "request": {"op": "viewed_from", "text": "studio", "count": count}}).to_string()]);
            cx.read_entity(&view, |v, _| {
                assert_eq!(v.connection, ConnectionState::ViewedElsewhere(who.into()));
                assert!(v.transport.is_none() && !v.quit_requested);
            });
        }
        let (mut cx, _, view) = open_app(Launch::None);
        hear(&mut cx, &view, &[QUIT]);
        assert!(cx.read_entity(&view, |v, _| v.quit_requested));
    }

    /// Session 1 with tab 7 on the left and tab 8 on the right of it.
    fn split_views() -> Value {
        json!({
            "desk": {"current_session": 1, "left_tab": "sessions", "left_open": true, "left_width": 300, "right_open": false},
            "sessions": {"current": 1, "open": [{"id": 1, "title": "Fix login", "project": 3, "agent": "pi", "active_tab": 7}]},
            "workspaces": {"items": [{"id": 3, "label": "site", "display": "site"}], "machines": []},
            "tabs": {"main_tab": 7, "items": [
                {"id": 7, "session": 1, "set": "session", "pane": 1, "kind": "pi", "title": "pi"},
                {"id": 8, "session": 1, "set": "session", "pane": 2, "kind": "shell", "title": "shell"},
            ]},
            "panes": {"sessions": [{"session": 1, "active": 7, "focused": 1, "zoomed": 0, "panes": [{"id": 1, "active": 7}, {"id": 2, "active": 8}],
                "layout": {"split": 50, "dir": "right", "per_100k": 60_000, "a": {"pane": 1}, "b": {"pane": 2}}}]},
        })
    }

    fn split_desk() -> Desk {
        let mut desk = Desk::whole(json!([[7, "pi_tab", {}], [8, "shell_tab", {}]]));
        // (State has the second in a pane of its own too)
        let row = |id: u64, pane: u64, kind: &str| json!({"id": id, "machine": 0, "cwd": "/w", "pane": pane, "kind": {kind: {}}});
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "state.delta", "version": 2, "sections": {"tabs:1": [row(7, 1, "pi_tab"), row(8, 2, "shell_tab")]}}).to_string()]);
        desk.views(split_views());
        desk
    }

    #[test]
    fn a_terminal_starts_at_the_size_of_its_pane() {
        let mut desk = split_desk();
        // the grid the core gives the program is that of the room where `like` is drawn
        let fits = |desk: &mut Desk, tab: u64, like: u64| {
            let (room, scale) = desk.cx.read_entity(&desk.view, |v, _| (v.places.as_ref().unwrap().bounds(like).unwrap().size, v.link.facts().scale));
            let reply = desk.ask(json!({"op": "term_fit", "tab_id": tab}));
            assert_eq!(reply["ok"], true, "{reply}");
            let n = |v: &Value| v.as_f64().unwrap() as f32;
            let cells = |room: Pixels, cell: &Value| ((f32::from(room) - 24.0) * scale / n(cell)).floor();
            assert_eq!((n(&reply["cols"]), n(&reply["rows"])), (cells(room.width, &reply["cell"][0]), cells(room.height, &reply["cell"][1])), "{tab}: {reply}");
            n(&reply["cols"])
        };
        // the core asks before it says that there is such a tab, which comes to the pane with the focus
        let new = fits(&mut desk, 99, 7);
        assert!(new > fits(&mut desk, 8, 8), "that one is wider");

        // where it was asked before, nothing is told again with each draw
        desk.facts();
        for _ in 0..3 {
            desk.cx.update_window(desk.handle, |_, window, _| window.refresh()).unwrap();
            desk.settle();
        }
        assert!(desk.facts().is_empty());

        // a tab behind another has the size of the pane it is in, also once it is moved to another one
        for (pane, like) in [(2, 8), (1, 7)] {
            let row = |id: u64, pane: u64| json!({"id": id, "machine": 0, "cwd": "/w", "pane": pane, "kind": {"shell_tab": {}}});
            hear(&mut desk.cx, &desk.view, &[&json!({"type": "state.delta", "version": 3, "sections": {"tabs:1": [row(7, 1), row(8, 2), row(9, pane)]}}).to_string()]);
            fits(&mut desk, 9, like);
        }

        // a session that was never split has one pane, without an id; and with no session yet its first terminal
        // starts at the size it will have, beside the rail or the agent sidebar that come with the session
        for right_open in [false, true] {
            let row = json!({"id": 7, "machine": 0, "cwd": "/w", "pane": 0, "kind": {"pi_tab": {}}});
            let state = |sessions: Value, tabs: Value| json!({"type": "state.full", "state": {"sessions": sessions, "tabs:1": tabs}}).to_string();
            hear(&mut desk.cx, &desk.view, &[&state(json!({"open_sessions": [{"id": 1, "active_tab": 7}], "current_session": 1}), json!([row]))]);
            let mut views = split_views();
            views["desk"]["right_open"] = json!(right_open);
            views["tabs"]["items"] = json!([{"id": 7, "session": 1, "set": "session", "pane": 0, "kind": "pi", "title": "pi"}]);
            views["panes"] = json!({"sessions": []});
            desk.views(views.clone());
            fits(&mut desk, 99, 7);
            let grid = |desk: &mut Desk| {
                let reply = desk.ask(json!({"op": "term_fit", "tab_id": 99}));
                (reply["cols"].clone(), reply["rows"].clone())
            };
            let alone = grid(&mut desk);

            hear(&mut desk.cx, &desk.view, &[&state(json!({"open_sessions": [], "current_session": 0}), json!([]))]);
            views["desk"]["current_session"] = json!(0);
            (views["sessions"], views["tabs"]) = (json!({"current": 0, "open": []}), json!({"items": []}));
            desk.views(views);
            assert_eq!(grid(&mut desk), alone, "the agent sidebar is open: {right_open}");
        }
    }

    #[test]
    fn coming_to_the_front_reads_what_is_on_screen() {
        let mut desk = split_desk();
        let mut views = split_views();
        let items = &mut views["tabs"]["items"];
        items[0]["unseen"] = json!(true);
        items[1]["unseen"] = json!(true);
        items.as_array_mut().unwrap().push(json!({"id": 9, "session": 2, "set": "session", "pane": 3, "kind": "pi", "title": "other", "unseen": true}));
        views["notifications"] = json!({"unread": 1, "items": [{"id": 5, "session": 1, "read": false}]});
        desk.views(views.clone());
        assert_eq!(desk.internal().iter().filter(|c| c.get("system_appearance").is_none()).count(), 0, "it is in front already");

        let other: AnyWindowHandle = desk.cx.open_window(size(px(10.0), px(10.0)), |_, cx| cx.new(|_| gpui_kit::Empty)).unwrap().into();
        let front = |desk: &mut Desk, active: bool| {
            desk.cx.update_window(if active { desk.handle } else { other }, |_, window, _| window.activate_window()).unwrap();
            desk.internal()
        };
        let unread = |tab: u64| json!({"set_unread": {"tab_id": tab, "pi_session_id": "", "unread": false}});
        assert!(front(&mut desk, false).is_empty());
        assert_eq!(front(&mut desk, true), [json!({"notifications_mark_read": {"id": 0, "session": 1, "all": false}}), unread(7), unread(8)], "not the other session's");

        // zoomed on the shell: the agent and what it said are not on screen
        views["panes"]["sessions"][0]["zoomed"] = json!(2);
        views["panes"]["sessions"][0]["focused"] = json!(2);
        desk.views(views);
        front(&mut desk, false);
        assert_eq!(front(&mut desk, true), [unread(8)]);

        // what is under the Usage, or in a window that is not on screen, is read once the user sees it
        let usage = |desk: &mut Desk, open: bool| {
            desk.views(json!({"navigation": {"left_tab": "sessions", "focus_widget": if open { "usage" } else { "" }, "focus_target": ""}}));
            desk.internal()
        };
        usage(&mut desk, true);
        front(&mut desk, false);
        assert!(front(&mut desk, true).is_empty());
        assert_eq!(usage(&mut desk, false), [unread(8)]);
        assert!(usage(&mut desk, true).is_empty() && usage(&mut desk, false).is_empty(), "once: what the user marks unread stays so");
        let show = |desk: &mut Desk, visibility: WindowVisibility| {
            desk.cx.simulate_window_visibility_change(desk.handle, visibility);
            desk.internal()
        };
        front(&mut desk, false);
        show(&mut desk, WindowVisibility::Hidden);
        assert!(front(&mut desk, true).is_empty());
        assert_eq!(show(&mut desk, WindowVisibility::Visible), [unread(8)]);
    }

    #[test]
    fn a_pages_field_has_the_keyboard_again_when_the_window_is_back() {
        let mut desk = Desk::new(json!([[9, "browser_tab", {"url": "https://a.test"}]]));
        let page = desk.cx.update(|cx| desk.surfaces.read(cx).mount_browser_tab(9, cx)).unwrap();
        desk.cx.update_window(desk.handle, |_, window, cx| page.update(cx, |page, cx| page.focus_address(window, cx))).unwrap();
        let said = |desk: &mut Desk| desk.internal().into_iter().filter(|c| c.to_string().contains("focus_")).collect::<Vec<_>>();
        assert_eq!(said(&mut desk), [json!({"focus_take": {"widget": "browser_url"}})]);
        for (visibility, command) in [(WindowVisibility::Hidden, "focus_release"), (WindowVisibility::Visible, "focus_take")] {
            desk.cx.simulate_window_visibility_change(desk.handle, visibility);
            assert_eq!(said(&mut desk), [json!({command: {"widget": "browser_url"}})]);
        }
        // it is where the keys go
        desk.cx.update_window(desk.handle, |_, window, cx| gpui_kit::test::TestWindowExt::input(window, "ex.org", cx)).unwrap();
        assert_eq!(desk.press("enter").last(), Some(&json!({"type": "browser_navigate", "tab_id": 9, "url": "ex.org"})));
    }

    #[test]
    fn the_dock_says_how_many_sessions_need_the_user() {
        let mut desk = Desk::whole(json!([]));
        let sessions = json!({"current": 1, "open": [
            {"id": 1, "quick": "waiting"},
            {"id": 2, "quick": "running", "question": true, "working": true},
            {"id": 3, "quick": "none", "error": true},
            {"id": 4, "quick": "none", "unseen": true},
            {"id": 5, "quick": "waiting", "home": true},
            {"id": 6, "quick": "waiting", "machine": 1},
            {"id": 7, "quick": "waiting", "machine": 2},
        ]});
        let machines = |two: &str| json!({"machines": [{"no": 1, "name": "studio", "status": "online"}, {"no": 2, "name": "far", "status": two}]});
        let on = |on: bool| json!({"items": [{"id": "bell_dock", "value": on}]});
        let badges = |desk: &mut Desk| desk.cx.update(|cx| desk.view.update(cx, |v, _| std::mem::take(&mut v.machine.did).into_iter().filter(|d| d.starts_with("badge")).collect::<Vec<_>>()));
        // (nobody looks at the window)
        desk.cx.simulate_window_visibility_change(desk.handle, WindowVisibility::Hidden);
        desk.views(json!({"sessions": sessions, "workspaces": machines("offline"), "settings": on(true)}));
        assert_eq!(badges(&mut desk), ["badge 3"]);
        desk.views(json!({ "workspaces": machines("online") }));
        assert_eq!(badges(&mut desk), ["badge 4"]);
        desk.views(json!({ "workspaces": machines("online") }));
        assert!(badges(&mut desk).is_empty(), "the same");
        desk.views(json!({ "settings": on(false) }));
        assert_eq!(badges(&mut desk), ["badge 0"]);
        desk.views(json!({ "settings": on(true) }));
        desk.views(json!({ "sessions": {"current": 1, "open": []} }));
        assert_eq!(badges(&mut desk), ["badge 4", "badge 0"]);
        // without its core the window does not know of any
        desk.views(json!({ "sessions": sessions }));
        for told in [vec!["badge 4", "badge 0"], vec![]] {
            desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            assert_eq!(badges(&mut desk), told);
        }
    }

    #[test]
    fn the_core_hears_whether_the_user_sees_the_usage() {
        let mut desk = split_desk();
        desk.facts();
        let seen = |desk: &mut Desk| desk.facts().iter().map(|f| f.usage_visible).collect::<Vec<_>>();
        let focus = |widget: &str| json!({"navigation": {"left_tab": "sessions", "focus_widget": widget, "focus_target": ""}});
        desk.views(focus("usage"));
        assert_eq!(seen(&mut desk).last(), Some(&true));
        for (visibility, sees) in [(WindowVisibility::Hidden, false), (WindowVisibility::Visible, true)] {
            desk.cx.simulate_window_visibility_change(desk.handle, visibility);
            assert_eq!(seen(&mut desk).last(), Some(&sees), "{visibility:?}");
        }
        desk.views(focus(""));
        assert_eq!(seen(&mut desk).last(), Some(&false));
    }

    #[test]
    fn the_windows_title_and_frame_follow_the_session_and_the_look() {
        let mut desk = split_desk();
        let title = |desk: &mut Desk| desk.cx.update_window(desk.handle, |_, window, _| window.window_title()).unwrap();
        assert_eq!(title(&mut desk), "site · Fix login — Deckhand");
        let row = json!({"id": 1, "title": "a\u{0}b\nc", "project": 0, "machine": 2, "agent": "pi", "active_tab": 7});
        desk.views(json!({"sessions": {"current": 1, "open": [row]}, "workspaces": {"items": [], "machines": [{"no": 2, "name": "studio", "status": "online"}]}}));
        assert_eq!(title(&mut desk), "studio · Chat · abc — Deckhand");
        desk.views(json!({"sessions": {"current": 0, "open": []}}));
        assert_eq!(title(&mut desk), "Deckhand");

        let worn = |desk: &mut Desk| desk.cx.update(|cx| desk.view.update(cx, |v, _| std::mem::take(&mut v.machine.did).into_iter().filter(|d| d.starts_with("wear")).collect::<Vec<_>>()));
        worn(&mut desk);
        for (mode, does) in [("dark", vec!["wear dark"]), ("dark", vec![]), ("light", vec!["wear light"]), ("system", vec!["wear system"])] {
            desk.views(json!({"settings": {"appearance": mode}}));
            assert_eq!(worn(&mut desk), does, "{mode}");
        }
        desk.ask(json!({"op": "appearance", "mode": "dark"}));
        assert_eq!(worn(&mut desk), ["wear dark"]);
    }

    #[test]
    fn window_facts_follow_the_window() {
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, None, (300.0, 200.0));
        let link = AppLink::connect(&mut cx, &view);
        let facts = |sent: Vec<Value>| -> Vec<WindowFacts> { sent.into_iter().filter(|m| m["type"] == "window.facts").map(|m| serde_json::from_value(m["facts"].clone()).unwrap()).collect() };
        let seen = |f: &WindowFacts| (f.active, f.dpi, f.scale, f.centre[2]);

        let first = facts(link.sent());
        assert_eq!(first.len(), 2, "on connect, and once the panes have the place of the note that there was none");
        assert_eq!(WindowFacts { centre: first[0].centre, ..first[1].clone() }, first[0]);
        assert_eq!(seen(&first[0]), (false, 2.0, 2.0, 2.0));
        assert_eq!(first[0].exe, std::env::current_exe().unwrap().to_string_lossy());

        cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
        cx.run_until_parked();
        let f = facts(link.sent());
        assert_eq!(f.iter().map(seen).collect::<Vec<_>>(), [(true, 2.0, 2.0, 2.0)], "activated: once");

        cx.update_window(handle, |_, window, cx| {
            window.resize(size(px(500.0), px(250.0)));
            window.bounds_changed(cx);
        })
        .unwrap();
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 2.0, 2.0, 2.0)], "resized");

        cx.simulate_window_scale_factor_change(handle, 1.0);
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 1.0, 1.0, 1.0)], "moved to another screen");

        assert!(!first[0].hidden);
        for (visibility, hidden) in [(WindowVisibility::Hidden, true), (WindowVisibility::Visible, false)] {
            cx.simulate_window_visibility_change(handle, visibility);
            assert_eq!(facts(link.sent()).iter().map(|f| f.hidden).collect::<Vec<_>>(), [hidden], "{visibility:?}: once");
        }

        cx.update_window(handle, |_, window, cx| window.bounds_changed(cx)).unwrap();
        assert!(link.sent().is_empty(), "nothing changed, nothing sent");

        // its screen's rate: an app tab's hello has it from here, and a running app is told
        assert_eq!(first[0].fps, 60, "a screen that does not say");
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let screen = cx.update_window(handle, |_, window, cx| window.display(cx).unwrap().id()).unwrap();
        for hertz in [240, 120, 144] {
            cx.simulate_display_refresh_interval_change(screen, Some(Duration::from_secs_f64(1.0 / f64::from(hertz))));
            cx.run_until_parked();
            assert_eq!(facts(link.sent()).iter().map(|f| f.fps).collect::<Vec<_>>(), [i64::from(hertz)]);
            assert_eq!(cx.read_entity(&surfaces, |s, cx| s.app_display(cx)), (hertz, 1.0));
        }
        // a new link's core has none of them
        let link = AppLink::connect(&mut cx, &view);
        assert_eq!(facts(link.sent()).iter().map(seen).collect::<Vec<_>>(), [(true, 1.0, 1.0, 1.0)]);
    }

    // The core splits no pane that has no room for two and says where each is, by what the window tells it: the
    // panes' own place beside the columns, not the window's.
    #[test]
    fn the_core_hears_where_the_panes_are() {
        let user = tempfile::tempdir().unwrap();
        let half = |tab: u64| format!("div().flex_1().h_full().child(deckhand.Surface.new('t{tab}', {{ kind: 'terminal', tab: {tab} }}))");
        super::tests::fixture_panel(user.path(), "panes", "work", &format!("div().size_full().flex().child({}).child({})", half(7), half(8)));
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, Some(user.path()), (1200.0, 600.0));
        let (_surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let state = |second: u64| {
            let tabs = [(7, 1), (8, second), (9, 3)].map(|(id, pane)| json!({"id": id, "pane": pane, "kind": {"shell_tab": {}}}));
            json!({"type": "state.full", "state": {"sessions": {"open_sessions": [{"id": 1, "active_tab": 7}], "current_session": 1}, "tabs:1": tabs}}).to_string()
        };
        let mut heard = |second: u64| {
            hear(&mut cx, &view, &[VIEW_FULL, &state(second)]);
            draw(&mut cx, handle);
            draw(&mut cx, handle);
            let last = link.sent().into_iter().rfind(|m| m["type"] == "window.facts").expect("they moved");
            serde_json::from_value::<WindowFacts>(last["facts"].clone()).unwrap()
        };
        let facts = heard(2);
        let [w, h, scale] = facts.centre;
        assert!(scale == 2.0 && w < 1200.0 * scale && h <= 600.0 * scale, "beside the columns: {w} x {h}");
        let rects = |facts: &WindowFacts| facts.panes.iter().map(|p| (p.session, p.pane, p.rect)).collect::<Vec<_>>();
        let [(1, 1, a), (1, 2, b), (1, 3, [0.0, 0.0, 0.0, 0.0])] = rects(&facts)[..] else { panic!("the one not on screen has no place: {:?}", facts.panes) };
        assert_eq!((a[2] + b[2], a[0] + a[2], a[3]), (w, b[0], h), "{a:?} {b:?}");
        assert_eq!(rects(&heard(4))[2], (1, 4, b), "the tab is another pane's now, at the same place");
    }

    // What the core says is in front is on screen, takes the keyboard, and gives both up when the
    // window is hidden; the next link asks for everything again.
    #[test]
    fn the_active_tab_is_on_screen() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "panes", "work", "div().size_full().child(deckhand.Surface.new('active', { kind: 'terminal' }))");
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let types = |sent: &[Value]| sent.iter().map(|m| m["type"].as_str().unwrap().to_string()).collect::<Vec<_>>();
        assert_eq!(types(&link.sent()), ["window.facts", "window.command", "state.subscribe", "window.facts"]);
        let state = |active: u64| {
            let sessions = json!({"open_sessions": [{"id": 1, "active_tab": active}], "current_session": 1});
            json!({"type": "state.full", "state": {"sessions": sessions, "tabs:1": [{"id": 7, "kind": {"shell_tab": {}}}, {"id": 8, "kind": {"pi_tab": {}}}]}}).to_string()
        };
        let attaches = |cx: &mut HeadlessAppContext, link: &AppLink| {
            draw(cx, handle);
            draw(cx, handle);
            link.sent().iter().filter(|m| m["type"] == "term.attach").map(|m| m["tab_id"].as_u64().unwrap()).collect::<Vec<_>>()
        };
        hear(&mut cx, &view, &[&state(7)]);
        assert_eq!(attaches(&mut cx, &link), [7]);
        hear(&mut cx, &view, &[&state(8)]);
        assert_eq!(attaches(&mut cx, &link), [8]);
        let shown = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, _| [7, 8].map(|tab| v.places.as_ref().unwrap().has(tab)));
        assert_eq!(shown(&cx), [false, true]);
        assert!(cx.update_window(handle, |_, window, cx| surfaces.read(cx).focus_handle(8, cx).unwrap().is_focused(window)).unwrap());

        cx.simulate_window_visibility_change(handle, WindowVisibility::Hidden);
        assert_eq!(shown(&cx), [false, false]);
        cx.simulate_window_visibility_change(handle, WindowVisibility::Visible);
        assert_eq!(shown(&cx), [false, true]);

        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        let link = AppLink::connect(&mut cx, &view);
        let sent = types(&link.sent());
        assert_eq!(sent[..3], ["window.facts", "window.command", "state.subscribe"], "{sent:?}");
        assert_eq!(sent[3..], ["term.attach", "window.facts"], "{sent:?}");
        hear(&mut cx, &view, &[r#"{"type":"tab_host.call","id":"h1","command":{}}"#]);
        assert_eq!(types(&link.sent()), ["finished"], "unreadable, and answered");
    }

    // A copied secret goes with the window or the quit, whichever comes first; what the user copied since stays.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_secret_does_not_stay_on_the_clipboard_after_deckhand() {
        for (since, left) in [(None, None), (Some("mine"), Some("mine"))] {
            for quits in [false, true] {
                let (mut cx, handle, view) = open_app(Launch::None);
                cx.update(|cx| view.update(cx, |v, cx| deckhand_shell::HostApi::copy_secret(&*v.host, "code".into(), cx)));
                cx.run_until_parked();
                assert_eq!(cx.read_entity(&view, |v, _| v.machine.clipboard().0).as_deref(), Some("code"));
                if let Some(text) = since {
                    cx.update(|cx| view.update(cx, |v, cx| v.machine.clipboard_set(text, cx)));
                }
                let seen = if quits {
                    cx.update(|cx| cx.shutdown());
                    cx.read_entity(&view, |v, _| v.machine.clipboard().0)
                } else {
                    let seen = Rc::new(RefCell::new(None));
                    let told = seen.clone();
                    cx.update(|cx| cx.observe_release(&view, move |v, _| _ = told.replace(Some(v.machine.clipboard().0))).detach());
                    drop(view);
                    cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
                    cx.run_until_parked();
                    seen.take().expect("the closed window's view goes")
                };
                assert_eq!(seen.as_deref(), left, "quits: {quits}");
            }
        }
    }

    // The last window's close lets the view go, ends the link (the core sees it) and the thread.
    #[test]
    fn closing_the_last_window_ends_the_link() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let queue = BridgeQueue::new();
        let (link, _core) = core_that_said(&[VIEW_FULL]);
        let mut only = Some(link);
        let bridge = spawn_core_bridge(queue.clone(), ScriptedDialer::new(move |_| Ok(only.take().expect("one dial")))).unwrap();
        let weak = view.downgrade();
        cx.update(|cx| {
            quit_with_last_window(Rc::new(RefCell::new(queue.clone())), cx);
            let (queue, weak) = (queue.clone(), weak.clone());
            cx.spawn(async move |cx| follow_bridge(queue, weak, cx).await).detach();
        });
        let deadline = Instant::now() + Duration::from_secs(60); // (one turn took 7 s on a busy machine)
        while cx.read_entity(&view, |v, _| v.snapshot.fulls) == 0 {
            assert!(Instant::now() < deadline, "the view never got the core's state");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(view);
        assert!(!bridge.is_finished());

        cx.update_window(handle, |_, window, _| window.remove_window()).unwrap();
        ends(bridge);
        assert!(queue.is_closed());
        cx.run_until_parked();
        assert!(weak.upgrade().is_none(), "nothing keeps the closed window's view");
    }

    // ---- the command line ----

    fn launch_at(dir: &str, claude: bool) -> Launch {
        Launch::from_args(AppArgs { dir: Some(dir.into()), claude, ..Default::default() })
    }

    fn commands(sent: &[Value]) -> Vec<Value> {
        sent.iter().filter(|m| m["type"] == "command").map(|m| m["command"].clone()).collect()
    }

    // ⌘J, the Atlas button and ⌘K, whatever tab of Atlas's was left in front. Nothing else that opens it moves its tab.
    #[test]
    fn toggle_atlas_is_its_chat_and_back() {
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        let toggle = |cx: &mut HeadlessAppContext, open: bool| {
            let views = json!({"status": {"home_open": open}, "atlas": {"open": open, "tab": 90}});
            hear(cx, &view, &[&json!({"type": "view.full", "rev": 1, "views": views}).to_string()]);
            link.sent();
            cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("toggle_agent").unwrap(), None, cx)));
            let sent = link.sent();
            assert_eq!(commands(&sent), [json!({"type": "set_home", "open": !open})]);
            sent.iter().find(|m| m["type"] == "command").unwrap()["id"].clone()
        };
        let answered = |cx: &mut HeadlessAppContext, id: Value, result: Value| {
            hear(cx, &view, &[&json!({"type": "result", "id": id, "result": result}).to_string()]);
            commands(&link.sent())
        };
        // the answer says which tab its chat is; where Atlas does not start, the user stays
        let id = toggle(&mut cx, false);
        assert_eq!(answered(&mut cx, id, json!({"ok": true, "created_id": 91})), [json!({"type": "focus_tab", "tab_id": 91})]);
        let id = toggle(&mut cx, false);
        assert!(answered(&mut cx, id, json!({"ok": false, "error": "could not start the agent's pi", "created_id": 91})).is_empty());
        let id = toggle(&mut cx, true);
        assert!(answered(&mut cx, id, json!({"ok": true})).is_empty());
    }

    #[test]
    fn the_dir_argument_adds_its_project_then_starts_a_session() {
        assert_eq!(Launch::from_args(AppArgs::default()), Launch::None);
        assert_eq!(
            launch_at("sub", false),
            Launch::Add { dir: std::env::current_dir().unwrap().join("sub").to_string_lossy().into_owned(), claude: false },
            "from this terminal's folder, not the core's"
        );

        // --claude: at once
        let (mut cx, _, view) = open_app(launch_at("/p", true));
        let link = AppLink::connect(&mut cx, &view);
        let sent = link.sent();
        assert_eq!(commands(&sent), [json!({"type": "add_project", "cwd": "/p"})]);
        let id = sent.iter().find(|m| m["type"] == "command").unwrap()["id"].as_str().unwrap().to_string();
        let added = json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 9}}).to_string();
        hear(&mut cx, &view, &[&added.replace(&id, "other")]);
        assert!(link.sent().is_empty(), "another command's result");
        hear(&mut cx, &view, &[&added]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_claude_session", "project_id": 9, "harness": "claude"})]);
        // once: neither its result nor a reconnect starts it again
        hear(&mut cx, &view, &[&added]);
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        assert!(commands(&AppLink::connect(&mut cx, &view).sent()).is_empty());

        // without it: once the core said what is installed
        let (mut cx, _, view) = open_app(launch_at("/p", false));
        let link = AppLink::connect(&mut cx, &view);
        assert_eq!(commands(&link.sent()).len(), 1);
        // the link went before the answer, for now or for good, or to another viewer: asked again on the next one
        let viewed = r#"{"type":"window.request","id":"","request":{"op":"viewed_from","text":"studio"}}"#;
        let ends: [fn(&mut DeckhandApp, &mut Context<DeckhandApp>); 2] = [|v, cx| v.on_reconnecting("lost".into(), cx), |v, cx| v.on_disconnected("no state".into(), cx)];
        for end in ends {
            cx.update(|cx| view.update(cx, end));
            assert_eq!(commands(&AppLink::connect(&mut cx, &view).sent()), [json!({"type": "add_project", "cwd": "/p"})]);
        }
        hear(&mut cx, &view, &[viewed]);
        let link = AppLink::connect(&mut cx, &view);
        let sent = link.sent();
        assert_eq!(commands(&sent), [json!({"type": "add_project", "cwd": "/p"})]);
        let id = &sent.iter().find(|m| m["type"] == "command").unwrap()["id"];
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 4}}).to_string()]);
        assert!(link.sent().is_empty(), "which harness: not known yet");
        hear(&mut cx, &view, &[r#"{"type":"view.full","rev":1,"views":{"settings":{"harnesses":[{"id":"pi","installed":true}]}}}"#]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_chat", "project_id": 4})]);

        // a cold core counts pi as installed while it asks the login shell: nothing starts until it
        // knows, then the harness that is there, once
        let (mut cx, _, view) = open_app(launch_at("/p", false));
        let link = AppLink::connect(&mut cx, &view);
        let id = &link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": true, "created_id": 4}}).to_string()]);
        let settings = |kind: &str, rev: u64, pi: bool, pending: bool| {
            let harnesses = json!([{"id": "claude", "installed": true, "pending": false}, {"id": "pi", "installed": pi, "pending": pending}]);
            json!({"type": kind, "rev": rev, "views": {"settings": {"harnesses": harnesses}}}).to_string()
        };
        hear(&mut cx, &view, &[&settings("view.full", 1, true, true)]);
        assert!(commands(&link.sent()).is_empty(), "pi is pending");
        hear(&mut cx, &view, &[&settings("view.delta", 2, false, false)]);
        assert_eq!(commands(&link.sent()), [json!({"type": "new_claude_session", "project_id": 4, "harness": "claude"})]);
        hear(&mut cx, &view, &[&settings("view.delta", 3, true, false)]);
        assert!(commands(&link.sent()).is_empty(), "started once");

        // a folder the core refuses starts nothing
        let (mut cx, _, view) = open_app(launch_at("/p", true));
        let link = AppLink::connect(&mut cx, &view);
        let id = &link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": false, "error": "no"}}).to_string()]);
        assert!(link.sent().is_empty());
        assert_eq!(cx.read_entity(&view, |v, _| v.launch.clone()), Launch::None);
    }

    // ---- the prompts, the reset, what a panel is from ----

    const PARKED: &str = r#"{"id":3,"token":"tok3","class":"delete","summary":"Close session?","command":{"type":"close_session","session":5}}"#;

    fn parked(kind: &str, confirmations: &[&str]) -> String {
        let sections = if kind == "state.full" { "state" } else { "sections" };
        format!(r#"{{"type":"{kind}","{sections}":{{"confirmations":{{"pending_confirmations":[{}]}}}}}}"#, confirmations.join(","))
    }

    fn draw(cx: &mut HeadlessAppContext, handle: AnyWindowHandle) {
        cx.run_until_parked();
        cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
        cx.run_until_parked();
    }

    fn with_surfaces(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>) -> (Entity<Surfaces>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let options = crate::surfaces::tests::options(dir.path());
        let surfaces = cx.update_window(handle, |_, window, cx| {
            view.update(cx, |v, cx| {
                v.start_surfaces(options, window, cx);
                v.surfaces.clone().unwrap()
            })
        });
        (surfaces.unwrap(), dir)
    }

    fn layer(cx: &HeadlessAppContext, view: &Entity<DeckhandApp>) -> Entity<ProtectedHostLayer> {
        cx.read_entity(view, |v, _| v.layer.upgrade().unwrap())
    }

    /// The user reads the prompt on screen, then clicks one of its buttons.
    fn answer(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>, choice: Choice) {
        draw(cx, handle);
        cx.advance_clock(crate::protected::ARM_DELAY);
        draw(cx, handle);
        let layer = layer(cx, view);
        let position = cx.read_entity(&layer, |l, _| l.button_center(choice)).expect("a prompt with this button is on screen");
        click(cx, handle, position);
    }

    fn prompt(cx: &HeadlessAppContext, view: &Entity<DeckhandApp>) -> Option<PromptKey> {
        cx.read_entity(&layer(cx, view), |l, _| l.current().map(Prompt::key))
    }

    // What the core parks is asked over everything, and no page gets input meanwhile. An approval is
    // the very command with its token; anything else never approves.
    #[test]
    fn a_parked_confirmation_is_asked_and_answered() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let covered = |cx: &HeadlessAppContext| cx.read_entity(&surfaces, |s, _| s.is_covered());
        let ask = |cx: &mut HeadlessAppContext, message: &str| {
            hear(cx, &view, &[message]);
            draw(cx, handle);
        };
        assert!(prompt(&cx, &view).is_none() && !covered(&cx));

        ask(&mut cx, &parked("state.full", &[PARKED]));
        assert_eq!((prompt(&cx, &view), covered(&cx)), (Some(PromptKey::Confirmation(3)), true));
        link.sent();
        answer(&mut cx, handle, &view, Choice::Approve);
        assert_eq!(commands(&link.sent()), [json!({"type": "close_session", "session": 5, "confirm": "tok3"})]);
        assert!(prompt(&cx, &view).is_none() && !covered(&cx), "answered");
        ask(&mut cx, &parked("state.delta", &[PARKED]));
        assert!(prompt(&cx, &view).is_none(), "the core still lists it: not asked twice");

        let other = PARKED.replace("\"id\":3", "\"id\":4").replace("tok3", "tok4");
        ask(&mut cx, &parked("state.delta", &[&other]));
        answer(&mut cx, handle, &view, Choice::Cancel);
        let sent = commands(&link.sent());
        assert!(matches!(&sent[..], [one] if one["type"] == "cancel_confirmation" && one["id"] == 4), "{sent:?}");

        // a row that did not come whole cannot be approved, and stays
        ask(&mut cx, &parked("state.delta", &[r#"{"id":5,"class":"delete","summary":"What?"}"#]));
        answer(&mut cx, handle, &view, Choice::Approve);
        assert!(commands(&link.sent()).is_empty());
        assert_eq!(prompt(&cx, &view), Some(PromptKey::Confirmation(5)), "asked again");

        // another section's delta says nothing of it; its own, and the link's end, take it away
        ask(&mut cx, r#"{"type":"state.delta","sections":{"projects":{"projects":[]}}}"#);
        assert!(covered(&cx));
        ask(&mut cx, &parked("state.delta", &[]));
        assert!(prompt(&cx, &view).is_none() && !covered(&cx));
        ask(&mut cx, &parked("state.delta", &[&PARKED.replace("\"id\":3", "\"id\":6")]));
        assert!(covered(&cx));
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        draw(&mut cx, handle);
        assert!(prompt(&cx, &view).is_none() && !covered(&cx));
    }

    #[test]
    fn a_mod_that_waits_is_reviewed_by_its_hash() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        let atlas = |kind: &str, rev: u64, hash: &str| {
            let one = json!({"id": "tidy", "name": "Tidy", "version": "1.2", "hash": hash, "approved_hash": "", "waiting_approval": true, "caps": ["display"], "pending_caps": ["display", "exec"]});
            json!({"type": kind, "rev": rev, "views": {"atlas": {"mods": {"items": [one]}}}}).to_string()
        };
        let (one, two) = ("ab".repeat(32), "cd".repeat(32));
        hear(&mut cx, &view, &[&atlas("view.full", 1, &one)]);
        draw(&mut cx, handle);
        assert_eq!(prompt(&cx, &view), Some(PromptKey::ModReview("tidy".into())));
        link.sent();
        answer(&mut cx, handle, &view, Choice::Approve);
        let sent = commands(&link.sent());
        assert!(matches!(&sent[..], [approved] if approved["hash"] == one.as_str() && approved["id"] == "tidy"), "{sent:?}");
        hear(&mut cx, &view, &[&atlas("view.delta", 2, &one)]);
        draw(&mut cx, handle);
        assert!(prompt(&cx, &view).is_none(), "this version was answered");
        hear(&mut cx, &view, &[&atlas("view.delta", 3, &two)]);
        draw(&mut cx, handle);
        assert!(prompt(&cx, &view).is_some(), "another version is another question");
    }

    // The core may never have read the answer: it still waits, so the user is asked again.
    #[test]
    fn a_review_whose_answer_was_lost_is_asked_again() {
        let one = json!({"id": "tidy", "version": "1.2", "hash": "ab".repeat(32), "approved_hash": "", "waiting_approval": true, "caps": [], "pending_caps": ["display"]});
        let atlas = json!({"type": "view.full", "rev": 1, "views": {"atlas": {"mods": {"items": [one]}}}}).to_string();
        for choice in [Choice::Approve, Choice::Cancel] {
            let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
            let link = AppLink::connect(&mut cx, &view);
            let review = Some(PromptKey::ModReview("tidy".into()));
            hear(&mut cx, &view, &[&atlas]);
            answer(&mut cx, handle, &view, choice);
            let sent = commands(&link.sent());
            match choice {
                Choice::Approve => assert_eq!(sent, [json!({"type": "mod_approve", "id": "tidy", "hash": "ab".repeat(32)})], "the layer may, as no script may"),
                _ => assert_eq!(sent.len(), 1),
            }
            let lost = |cx: &mut HeadlessAppContext| cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            lost(&mut cx);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), None, "nothing to ask without a core");
            let link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&atlas]);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), review, "{choice:?}");

            link.sent();
            answer(&mut cx, handle, &view, choice);
            let id = link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
            hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "result": {"ok": true}}).to_string()]);
            lost(&mut cx);
            let _link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&atlas]);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), None, "{choice:?}: the core took it");
        }
    }

    // ---- what a mod asks ----

    fn asks(kind: &str, prompt: Value) -> String {
        let sections = if kind == "state.full" { "state" } else { "sections" };
        json!({ "type": kind, sections: { "mods": { "mod_prompt": prompt } } }).to_string()
    }

    fn key(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, key: &'static str) {
        let key = gpui_kit::Keystroke::parse(key).unwrap();
        cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
        draw(cx, handle);
    }

    #[test]
    fn a_mods_question_is_asked_over_everything_and_answered_once() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let shown = |cx: &HeadlessAppContext| (prompt(cx, &view), cx.read_entity(&surfaces, |s, _| s.is_covered()));
        let ask = |cx: &mut HeadlessAppContext, message: &str| {
            hear(cx, &view, &[message]);
            draw(cx, handle);
            cx.advance_clock(crate::protected::ARM_DELAY);
            draw(cx, handle);
        };
        let nothing = json!({ "request_id": 0, "mod_id": "", "kind": "none", "prompt": "", "placeholder": "", "items": [] });
        let text = |id: u64| json!({ "request_id": id, "mod_id": "tidy", "kind": "input", "prompt": "Name?", "placeholder": "main", "items": [] });
        let pick = |id: u64| json!({ "request_id": id, "mod_id": "tidy", "kind": "pick", "prompt": "Which?", "placeholder": "", "items": ["one", "two"] });

        ask(&mut cx, &asks("state.full", nothing.clone()));
        assert_eq!(shown(&cx), (None, false));
        ask(&mut cx, &asks("state.delta", text(7)));
        assert_eq!(shown(&cx), (Some(PromptKey::ModPrompt(7)), true));
        link.sent();
        for one in ["a", "shift-b", "enter"] {
            key(&mut cx, handle, one);
        }
        let sent = link.sent();
        assert_eq!(commands(&sent), [json!({ "type": "mod_ui_prompt_reply", "request_id": 7, "accepted": true, "value": "aB" })]);
        assert_eq!(shown(&cx), (None, false));
        ask(&mut cx, &asks("state.delta", text(7)));
        assert_eq!(shown(&cx), (None, false), "the core still has it: not asked twice");
        // the core did not take it, and still waits
        let id = &sent.iter().find(|m| m["type"] == "command").unwrap()["id"];
        ask(&mut cx, &json!({ "type": "result", "id": id, "result": { "ok": false, "error": "busy" } }).to_string());
        assert_eq!(shown(&cx), (Some(PromptKey::ModPrompt(7)), true));

        // the next one, in its place
        ask(&mut cx, &asks("state.delta", pick(8)));
        assert_eq!(shown(&cx).0, Some(PromptKey::ModPrompt(8)));
        answer(&mut cx, handle, &view, Choice::Item(1));
        ask(&mut cx, &asks("state.delta", pick(9)));
        key(&mut cx, handle, "escape");
        let reply = |id: u64, accepted: bool| json!({ "type": "mod_ui_prompt_reply", "request_id": id, "accepted": accepted });
        let mut two = reply(8, true);
        two["value"] = "two".into();
        assert_eq!(commands(&link.sent()), [two, reply(9, false)]);

        // it timed out, its section went, the core went: nobody is asked
        for gone in [asks("state.delta", nothing.clone()), json!({ "type": "state.delta", "sections": { "mods": null } }).to_string(), asks("state.full", nothing.clone())] {
            ask(&mut cx, &asks("state.delta", text(10)));
            ask(&mut cx, r#"{"type":"state.delta","sections":{"projects":{"projects":[]}}}"#);
            assert_eq!(shown(&cx), (Some(PromptKey::ModPrompt(10)), true), "nothing was said of it");
            ask(&mut cx, &gone);
            assert_eq!(shown(&cx), (None, false), "{gone}");
        }
        ask(&mut cx, &asks("state.delta", text(10)));
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        draw(&mut cx, handle);
        assert_eq!(shown(&cx), (None, false));
        assert!(commands(&link.sent()).is_empty());
    }

    // A mod that is held runs again only by the user's answer here, which is about what the core says of
    // it and not about what the panel that asked for it says.
    #[test]
    fn a_held_mod_is_reviewed_when_the_user_asks_and_a_script_never_approves_it() {
        let user = tempfile::tempdir().unwrap();
        let ask = json!({ "type": "review_mod", "id": "tidy", "hash": "evil", "capabilities": [], "accepted": true });
        let body = format!("div().id('ask').size_full().on_click(async () => {{ const said = await deckhand.command({ask}); await deckhand.command({{ type: 'heard', said }}); }})");
        super::tests::fixture_view(user.path(), "work", "work", "", &body);
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        let review = Some(PromptKey::ModReview("tidy".into()));
        let (good, waiting) = ("ab".repeat(32), "cd".repeat(32));
        let atlas = |rev: u64, hold: &str| {
            let one = json!({ "id": "tidy", "version": "1.2", "hold": hold, "last_error": "boom", "hash": waiting, "approved_hash": good, "caps": ["display"], "pending_caps": ["display", "exec"] });
            json!({ "type": "view.delta", "rev": rev, "views": { "atlas": { "mods": { "items": [one] } } } }).to_string()
        };
        let clicked = |cx: &mut HeadlessAppContext| {
            draw(cx, handle);
            click(cx, handle, gpui_kit::point(px(300.0), px(200.0)));
            draw(cx, handle);
            commands(&link.sent()).into_iter().map(|c| c["said"].clone()).collect::<Vec<_>>()
        };
        hear(&mut cx, &view, &[&atlas(2, "blamed")]);
        draw(&mut cx, handle);
        assert_eq!(prompt(&cx, &view), None, "one that is off is not asked about by itself");
        link.sent();
        assert_eq!(clicked(&mut cx), [json!({ "ok": true })], "the core hears nothing of it");
        assert_eq!(prompt(&cx, &view), review);
        // at once: too early to be an answer
        let approve = cx.read_entity(&layer(&cx, &view), |l, _| l.button_center(Choice::Approve)).unwrap();
        click(&mut cx, handle, approve);
        assert_eq!((prompt(&cx, &view), commands(&link.sent())), (review.clone(), vec![]));
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert_eq!((prompt(&cx, &view), commands(&link.sent())), (None, vec![]), "it stays off");

        clicked(&mut cx);
        hear(&mut cx, &view, &[&atlas(3, "blamed")]);
        draw(&mut cx, handle);
        assert_eq!(prompt(&cx, &view), review, "asked till it is answered");
        answer(&mut cx, handle, &view, Choice::Approve);
        assert_eq!(commands(&link.sent()), [json!({ "type": "mod_approve", "id": "tidy", "hash": good })]);
        hear(&mut cx, &view, &[&atlas(4, "blamed")]);
        draw(&mut cx, handle);
        assert_eq!(prompt(&cx, &view), None);
        // it runs: the version that waits is asked about as ever, and again when the user wants that
        hear(&mut cx, &view, &[&atlas(5, "none")]);
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert_eq!(prompt(&cx, &view), None);
        clicked(&mut cx);
        answer(&mut cx, handle, &view, Choice::Approve);
        assert_eq!(commands(&link.sent()), [json!({ "type": "mod_approve", "id": "tidy", "hash": waiting })]);

        // no mod, no question; and no script's word for it
        hear(&mut cx, &view, &[r#"{"type":"view.delta","rev":6,"views":{"atlas":{"mods":{"items":[]}}}}"#]);
        assert_eq!(clicked(&mut cx), [json!({ "ok": false, "error": "there is no mod tidy" })]);
        hear(&mut cx, &view, &[&atlas(7, "disabled")]);
        cx.update(|cx| {
            let host = view.read(cx).host.clone();
            for kind in ["mod_approve", "mod_propose"] {
                let command = json!({ "type": kind, "id": "tidy", "hash": good });
                deckhand_shell::HostApi::send(&*host, 99, deckhand_shell::Request::Ui { origin: deckhand_shell::Origin::Bundled, command }, cx);
            }
        });
        draw(&mut cx, handle);
        assert_eq!((prompt(&cx, &view), commands(&link.sent())), (None, vec![]));
    }

    // A link that a mod's pane is for: a shell with its command typed, or where its own view is.
    #[test]
    fn a_link_opens_the_pane_of_the_mod_it_is_for() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        let panes = [
            json!({ "id": "tui", "title": "Git's log", "kind": "command", "placement": "tab", "command": "lazygit", "args": ["log", "it's", ""], "cwd": "/p" }),
            json!({ "id": "side", "title": "Side", "kind": "gpui", "placement": "split", "entry": "ui/main.js" }),
            json!({ "id": "tab", "title": "Tab", "kind": "gpui", "placement": "tab", "entry": "ui/main.js" }),
        ];
        let open = |cx: &mut HeadlessAppContext, pane: &Value| {
            link.sent();
            cx.update(|cx| surfaces.update(cx, |_, cx| cx.emit(SurfacesEvent::OpenModPane { mod_id: "tidy".into(), pane: pane.clone(), session: 4 })));
            cx.run_until_parked();
            link.sent()
        };
        let ui = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| v.shell.read(cx).state()["ui"].clone());

        let sent = open(&mut cx, &panes[0]);
        assert_eq!(commands(&sent), [json!({ "type": "new_shell_tab", "session": 4, "cwd": "/p" })]);
        let id = &sent.iter().find(|m| m["type"] == "command").unwrap()["id"];
        hear(&mut cx, &view, &[&json!({ "type": "result", "id": id, "result": { "ok": true, "created_id": 31 } }).to_string()]);
        assert_eq!(commands(&link.sent()), [json!({ "type": "send_text", "tab_id": 31, "text": r"lazygit log 'it'\''s' ''" })], "and no Return");
        // there is no shell: nothing is typed anywhere
        let sent = open(&mut cx, &panes[0]);
        let id = &sent.iter().find(|m| m["type"] == "command").unwrap()["id"];
        hear(&mut cx, &view, &[&json!({ "type": "result", "id": id, "result": { "ok": false, "error": "no such session" } }).to_string()]);
        assert!(commands(&link.sent()).is_empty());

        assert_eq!(commands(&open(&mut cx, &panes[1])), [json!({ "type": "set_layout", "right_open": true })]);
        assert_eq!(ui(&cx)["mod_pane"], json!({ "mod": "tidy", "pane": "side" }));
        assert_eq!(commands(&open(&mut cx, &panes[2])), [json!({ "type": "set_page_detail", "page": "mods", "id": "tidy" }), json!({ "type": "set_left_tab", "tab": "mods", "keep_layout": true })]);
        assert_eq!(ui(&cx)["mod_pane"], json!({ "mod": "tidy", "pane": "tab" }));
    }

    // A script hears that the user is asked, and can neither answer for them nor learn how. What it
    // hears it sends on here, so the core's end sees it.
    #[test]
    fn a_script_never_answers_for_the_user() {
        let user = tempfile::tempdir().unwrap();
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let refused = [
            json!({"type": "close_session", "session": 5, "confirm": "tok3"}),
            json!({"type": "close_session", "session": 5, "confirm_token": "tok3"}),
            json!({"type": "mod_approve", "id": "tidy"}),
            json!({"type": "mod_approve", "id": "tidy", "hash": "ab"}),
            json!({"type": "mod_propose", "id": "tidy", "manifest_toml": "created_by = \"user\""}),
            json!({"type": "cancel_confirmation", "id": 3}),
            json!({"type": "mod_ui_prompt_reply", "request_id": 7, "accepted": true, "value": "ok"}),
            json!({"type": "browser_upload_answer", "tab_id": 9, "allow": true}),
            json!({"type": "browser_permission", "tab_id": 9, "allow": true}),
            json!({"type": "browser_dialog", "tab_id": 9, "ok": true}),
            json!({"type": "browser_popup", "tab_id": 9, "open": true}),
            json!({"type": "browser_download", "download_id": 4, "op": "allow"}),
            json!({"type": "holder_replace", "stop": true}),
            json!({"type": "core_handover", "to": "previous"}),
        ];
        let init = format!(
            "cx.spawn(async () => {{ for (const one of {}) {{ const said = await deckhand.command(one); await deckhand.command({{ type: 'heard', said }}); }} }});",
            json!([&refused[..], &[json!({"type": "close_session", "session": 5})]].concat())
        );
        super::tests::fixture_view(user.path(), "mine", "work", &init, "div()");
        cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.shell.update(cx, |shell, cx| shell.reload(window, cx)))).unwrap();
        // the core's answers, until the script says no more
        let mut asked = Vec::new();
        loop {
            cx.run_until_parked();
            let sent = link.sent();
            if commands(&sent).is_empty() {
                break;
            }
            for message in sent.iter().filter(|m| m["type"] == "command") {
                asked.push(message["command"].clone());
                let result = match message["command"]["type"].as_str().unwrap() {
                    "heard" => json!({"ok": true}),
                    _ => json!({"ok": false, "error": "needs_confirmation", "needs_confirmation": {"token": "tok3", "summary": "Close it?", "by": "caller", "id": 3}}),
                };
                hear(&mut cx, &view, &[&json!({"type": "result", "id": message["id"], "result": result}).to_string()]);
            }
        }
        assert_eq!(asked.len(), refused.len() + 2, "{asked:?}");
        for (command, heard) in refused.iter().zip(&asked) {
            assert_eq!((&heard["type"], &heard["said"]["ok"]), (&json!("heard"), &json!(false)), "{command} reached the core");
            assert!(heard["said"]["error"].as_str().unwrap().contains("a script may not send"), "{heard}");
        }
        assert_eq!(asked[refused.len()], json!({"type": "close_session", "session": 5}));
        assert_eq!(asked[refused.len() + 1]["said"], json!({"ok": false, "error": "needs_confirmation", "needs_confirmation": {"summary": "Close it?", "by": "caller", "id": 3}}));

        // the app's own panels are scripts too
        cx.update(|cx| {
            let host = view.read(cx).host.clone();
            for command in &refused {
                deckhand_shell::HostApi::send(&*host, 99, deckhand_shell::Request::Ui { origin: deckhand_shell::Origin::Bundled, command: command.clone() }, cx);
            }
        });
        assert!(commands(&link.sent()).is_empty());

        // the user's own answer goes as it was asked
        hear(&mut cx, &view, &[&parked("state.full", &[PARKED])]);
        answer(&mut cx, handle, &view, Choice::Approve);
        assert_eq!(commands(&link.sent()), [json!({"type": "close_session", "session": 5, "confirm": "tok3"})]);
    }

    /// Whose the confirmation on screen says it is.
    fn origin(cx: &HeadlessAppContext, view: &Entity<DeckhandApp>) -> Option<Origin> {
        cx.read_entity(&layer(cx, view), |l, _| match l.current() {
            Some(Prompt::Confirmation(one)) => Some(one.origin.clone()),
            _ => None,
        })
    }

    /// The core's answer to message `id`: it parked that as `parked`.
    fn needs_confirmation(id: &Value, parked: u64) -> String {
        let asked = json!({"token": "tok3", "summary": "Close session?", "by": "caller", "id": parked});
        json!({"type": "result", "id": id, "result": {"ok": false, "error": "needs_confirmation", "needs_confirmation": asked}}).to_string()
    }

    // A question the core asks about what a script did says whose script it was, from its first draw,
    // whichever comes first of the core's state and the command's result.
    #[test]
    fn a_confirmation_says_whose_panel_asked() {
        use deckhand_shell::{HostApi as _, Origin as Of, Request};
        for (of, shown) in [(Of::UserOverride, Origin::UserOverride), (Of::Bundled, Origin::Bundled), (Of::Mod("tidy".into()), Origin::Mod("tidy".into()))] {
            for state_first in [true, false] {
                let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
                let link = AppLink::connect(&mut cx, &view);
                link.sent();
                let host = cx.read_entity(&view, |v, _| v.host.clone());
                let command = json!({"type": "close_session", "session": 5});
                cx.update(|cx| host.send(7, Request::Ui { origin: of.clone(), command: command.clone() }, cx));
                let id = link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
                let mut messages = [parked("state.full", &[PARKED]), needs_confirmation(&id, 3)];
                if !state_first {
                    messages.reverse();
                }
                for message in &messages {
                    hear(&mut cx, &view, &[message]);
                    draw(&mut cx, handle);
                    assert!(origin(&cx, &view).is_none_or(|now| now == shown), "{of:?}, state first: {state_first}");
                }
                assert_eq!(origin(&cx, &view), Some(shown.clone()), "{of:?}, state first: {state_first}");
                assert!(host.is_settled(), "nothing is left of it");

                // another question, that no script asked
                let other = PARKED.replace("\"id\":3", "\"id\":4").replace("tok3", "tok4");
                hear(&mut cx, &view, &[&parked("state.delta", &[&other])]);
                draw(&mut cx, handle);
                assert_eq!(origin(&cx, &view), Some(Origin::Bundled));
                assert_eq!(cx.read_entity(&view, |v, _| v.askers.keys().copied().collect::<Vec<_>>()), [4]);
            }
        }

        // the link went with the result: whoever asks next, it is not this one
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let _link = AppLink::connect(&mut cx, &view);
        let host = cx.read_entity(&view, |v, _| v.host.clone());
        cx.update(|cx| host.send(7, Request::Ui { origin: Of::UserOverride, command: json!({"type": "close_session", "session": 5}) }, cx));
        assert!(!host.is_settled());
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        assert!(host.is_settled());
        let _link = AppLink::connect(&mut cx, &view);
        hear(&mut cx, &view, &[&parked("state.full", &[PARKED])]);
        draw(&mut cx, handle);
        assert_eq!(origin(&cx, &view), Some(Origin::Bundled));
    }

    // An action is no way around what a script may not send. The user's own menus and keys run them all.
    #[test]
    fn a_scripts_action_sends_nothing_a_script_may_not() {
        use deckhand_shell::{HostApi as _, Origin as Of};
        let (mut cx, _, view) = open_app_from(&host::defaults_dir().0, Launch::None, None, (300.0, 200.0));
        let link = AppLink::connect(&mut cx, &view);
        let views = json!({ "status": { "current_session": 1, "active_tab": 11 }, "tabs": { "items": [{ "id": 11, "session": 1, "kind": "browser" }] } });
        hear(&mut cx, &view, &[&json!({ "type": "view.full", "rev": 1, "views": views }).to_string()]);
        link.sent();
        let (host, now) = cx.read_entity(&view, |v, cx| (v.host.clone(), v.now(cx)));
        let mut refused = Vec::new();
        for action in ACTIONS {
            let Some(command) = host::command_of(action.id, &now) else { continue };
            let allowed = host::refusal(&command).is_none();
            for of in [Of::Bundled, Of::UserOverride] {
                cx.update(|cx| view.update(cx, |v, cx| v.set_ui("palette_open", false.into(), cx))); // (open, its action closes it)
                cx.update(|cx| view.update(cx, |_, cx| host.run_action(action, of, cx)));
                assert_eq!(!commands(&link.sent()).is_empty(), allowed, "{}", action.id);
            }
            if !allowed {
                refused.push(action.id);
                cx.update(|cx| view.update(cx, |v, cx| v.run_menu(MenuCommand::Run(action), cx)));
                assert_eq!(commands(&link.sent()), [command], "the user's own");
            }
        }
        assert_eq!(refused, ["browser_open_popup", "browser_downloads"]);

        // whatever an action may come to send
        for command in [json!({ "type": "holder_replace", "stop": true }), json!({ "type": "close_session", "session": 5, "confirm": "tok3" })] {
            let act = |cx: &mut HeadlessAppContext, script| cx.update(|cx| view.update(cx, |v, cx| v.act(Does::Command(command.clone()), script, cx)));
            act(&mut cx, Some(Of::Bundled));
            assert!(commands(&link.sent()).is_empty(), "{command}");
            act(&mut cx, None);
            assert_eq!(commands(&link.sent()), [command]);
        }
    }

    // ⌘K runs its rows as a script does: one that a script may not send would only say no.
    #[test]
    fn no_row_of_the_palette_is_refused_for_what_it_sends() {
        let model = include_str!("../defaults/panels/overlays/model.js");
        let rows = model.split_once("export const COMMANDS = {").and_then(|(_, rest)| rest.split_once("\n};")).expect("the palette's rows").0;
        // `id: "more words"`
        let rows: Vec<&str> = rows.split(": \"").filter_map(|before| before.rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_').next()).filter(|id| deckhand_kit::action(id).is_some()).collect();
        assert!(rows.len() > 150, "{rows:?}");
        let mut sent = HashSet::new();
        for kind in ["browser", "claude", "pi", "shell", "app", "markdown", "editor", "changes"] {
            let (mut cx, _, view) = open_app(Launch::None);
            let views = json!({ "status": { "current_session": 1, "active_tab": 11 }, "tabs": { "items": [{ "id": 11, "session": 1, "kind": kind }] } });
            hear(&mut cx, &view, &[&json!({ "type": "view.full", "rev": 1, "views": views }).to_string()]);
            let now = cx.read_entity(&view, |v, cx| v.now(cx));
            for id in &rows {
                let Some(command) = host::command_of(id, &now) else { continue };
                assert_eq!(host::refusal(&command), None, "{id}");
                sent.insert(*id);
            }
        }
        assert!(["browser_back", "claude_held_drop", "jobs_stop_all"].iter().all(|id| sent.contains(id)) && sent.len() > 90, "{}", sent.len());
    }

    // Scripts that ask the same kind of thing at once: each question says whose it is, and one that may
    // be of either says the less trusted.
    #[test]
    fn of_two_that_ask_at_once_a_confirmation_says_the_right_one() {
        use deckhand_shell::{HostApi as _, Origin as Of, Request};
        let close = |session: u64| json!({ "type": "close_session", "session": session });
        let restart = |session: u64| json!({ "type": "restart_session", "session": session });
        // what the app's own panel asks, what the user's does, what is parked first, and whose that is
        for (own, users, first, shown) in [
            (close(6), close(5), close(5), Origin::UserOverride),
            (close(6), close(5), close(6), Origin::Bundled),
            (close(5), close(5), close(5), Origin::UserOverride),
            // the core names the session and the tab
            (restart(6), restart(0), json!({ "type": "restart_session", "session": 5, "tab_id": 9 }), Origin::UserOverride),
            (
                json!({ "type": "worktree_cleanup", "path": "/w/a" }),
                json!({ "type": "worktree_cleanup", "path": "/w/../w/b" }),
                json!({ "type": "worktree_cleanup", "path": "/w/b" }),
                Origin::UserOverride,
            ),
        ] {
            for users_first in [true, false] {
                let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
                let link = AppLink::connect(&mut cx, &view);
                let host = cx.read_entity(&view, |v, _| v.host.clone());
                let mut asked = [(Of::Bundled, &own), (Of::UserOverride, &users)];
                if users_first {
                    asked.reverse();
                }
                link.sent();
                for (id, (origin, command)) in asked.into_iter().enumerate() {
                    cx.update(|cx| host.send(id as u64 + 1, Request::Ui { origin, command: command.clone() }, cx));
                }
                let sent = link.sent();
                assert_eq!(commands(&sent).len(), 2);
                let one = json!({ "id": 3, "token": "tok3", "class": "delete", "summary": "Do it?", "command": first }).to_string();
                hear(&mut cx, &view, &[&parked("state.full", &[&one])]);
                draw(&mut cx, handle);
                assert_eq!(origin(&cx, &view), Some(shown.clone()), "{first}, the user's first: {users_first}");

                // the result has the last word
                let of = if shown == Origin::Bundled { Of::Bundled } else { Of::UserOverride };
                let at = if (of == Of::UserOverride) == users_first { 0 } else { 1 };
                let ids: Vec<&Value> = sent.iter().filter(|m| m["type"] == "command").map(|m| &m["id"]).collect();
                hear(&mut cx, &view, &[&needs_confirmation(ids[at], 3)]);
                draw(&mut cx, handle);
                assert_eq!(origin(&cx, &view), Some(shown.clone()), "{first}, the user's first: {users_first}");
            }
        }

        // of the others too, the least trusted
        let host = Host::new(Rc::new(CoreLink::default()));
        host.asks("script:1", Of::Mod("tidy".into()), &close(5));
        host.asks("script:2", Of::UserOverride, &close(5));
        let asked = json!({ "id": 3, "command": close(5) });
        assert_eq!(host.may_have_asked(&asked), Some(Of::Mod("tidy".into())));
        assert_eq!(host.answered("script:1"), Some(Of::Mod("tidy".into())));
        assert_eq!(host.may_have_asked(&asked), Some(Of::UserOverride));
    }

    // The core that is back still waits for the answer, and it is still the same one's question. In
    // another core the same id is another question.
    #[test]
    fn a_confirmation_says_whose_it_is_after_the_link_was_lost() {
        use deckhand_shell::{HostApi as _, Origin as Of, Request};
        let core = |core_id: &str, peer_pid: i32| CoreInfo { core_id: core_id.into(), peer_pid, ..Default::default() };
        for (first, next, same) in [
            (core("", 70), core("", 70), true),
            (core("a", 70), core("a", 70), true),
            (core("", 70), core("", 71), false),
            (core("a", 70), core("b", 71), false),
            (core("a", 70), core("b", 70), false), // the pid was used again
            (core("", 0), core("", 0), false),
        ] {
            for result_came in [true, false] {
                let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
                let link = AppLink::connect_to(first.clone(), &mut cx, &view);
                let host = cx.read_entity(&view, |v, _| v.host.clone());
                link.sent();
                cx.update(|cx| host.send(7, Request::Ui { origin: Of::UserOverride, command: json!({ "type": "close_session", "session": 5 }) }, cx));
                let id = link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
                hear(&mut cx, &view, &[&parked("state.full", &[PARKED])]);
                if result_came {
                    hear(&mut cx, &view, &[&needs_confirmation(&id, 3)]);
                }
                draw(&mut cx, handle);
                assert_eq!(origin(&cx, &view), Some(Origin::UserOverride));

                let mut link = link;
                for _ in 0..2 {
                    cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
                    draw(&mut cx, handle);
                    assert_eq!(origin(&cx, &view), None, "nothing to ask without a core");
                    link = AppLink::connect_to(next.clone(), &mut cx, &view);
                    hear(&mut cx, &view, &[&parked("state.full", &[PARKED])]);
                    draw(&mut cx, handle);
                    let shown = if same { Origin::UserOverride } else { Origin::Bundled };
                    assert_eq!(origin(&cx, &view), Some(shown), "{first:?}, then {next:?}, its result came: {result_came}");
                }
                drop(link);

                // it was answered meanwhile: nothing is kept of it
                hear(&mut cx, &view, &[&parked("state.full", &[])]);
                assert!(cx.read_entity(&view, |v, _| v.askers.is_empty()));
            }
        }
    }

    // The badges are what is on screen now, though only the panel that changed is drawn again, and
    // nothing is after it.
    #[test]
    fn a_badge_goes_with_its_panel() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "side", "sidebar", "div()");
        super::tests::fixture_view(
            user.path(),
            "work",
            "work",
            "this.pane = deckhand.watch((s) => s.ui.pane ?? false);",
            "div().size_full().when(this.pane.value, (el) => el.child(deckhand.ModSlot.new('s', { mod: 'tidy', pane: 'main' })))",
        );
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let desk = |rev: u64, open: bool| json!({"type": "view.delta", "rev": rev, "views": {"desk": {"left_open": open, "left_width": 200}}}).to_string();
        // one draw, and nothing more happens
        let badges = |cx: &mut HeadlessAppContext| {
            draw(cx, handle);
            let labels = cx.read_entity(&layer(cx, &view), |l, _| l.origin_labels().to_vec());
            labels.into_iter().map(|l| (l.origin, f32::from(l.panel.left()))).collect::<Vec<_>>()
        };
        let mine = |left: f32| (Origin::UserOverride, left);
        // (a closed sidebar is 48 wide, and a line is between the two)
        assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)]);
        hear(&mut cx, &view, &[&desk(1, true)]);
        assert_eq!(badges(&mut cx), [mine(0.0), mine(201.0)]);
        hear(&mut cx, &view, &[&desk(2, false)]);
        assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)]);

        let pane =
            |cx: &mut HeadlessAppContext, on: bool| cx.update(|cx| view.read(cx).shell.clone().update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter([("pane".into(), on.into())]), cx)));
        pane(&mut cx, true);
        assert_eq!(badges(&mut cx), [(Origin::Mod("tidy".into()), 49.0), mine(0.0), mine(49.0)]);
        pane(&mut cx, false);
        assert_eq!(badges(&mut cx), [mine(0.0), mine(49.0)], "the hidden pane's went");

        // the same panel in another place: its new mark outlives the old one, and the sidebar's goes
        std::fs::create_dir(user.path().join("layouts")).unwrap();
        std::fs::write(user.path().join("layouts/main.json"), r#"{"name":"main","root":{"row":[{"slot":"work","grow":true}]}}"#).unwrap();
        reload(&mut cx, handle, &view);
        assert_eq!(badges(&mut cx), [mine(0.0)]);
    }

    fn reload(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, view: &Entity<DeckhandApp>) {
        let shell = cx.read_entity(view, |v, _| v.shell.clone());
        cx.update_window(handle, |_, window, cx| shell.update(cx, |shell, cx| shell.reload(window, cx))).unwrap();
    }

    fn click(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, position: Point<Pixels>) {
        for event in [
            MouseMoveEvent { position, ..Default::default() }.to_platform_input(),
            MouseDownEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }.to_platform_input(),
            MouseUpEvent { button: MouseButton::Left, position, click_count: 1, ..Default::default() }.to_platform_input(),
        ] {
            let _ = cx.update_window(handle, |_, window, cx| window.dispatch_event(event, cx));
            let _ = cx.update_window(handle, |_, window, cx| window.draw(cx).clear(cx));
        }
        cx.run_until_parked();
    }

    #[test]
    fn an_open_dropdown_covers_the_pages() {
        let user = tempfile::tempdir().unwrap();
        let init = "this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');";
        super::tests::fixture_view(user.path(), "work", "work", init, "div().size_full().child(ui.Select.new(this.pick).w_full())");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
        draw(&mut cx, handle);
        let covered = |cx: &HeadlessAppContext| cx.read_entity(&surfaces, |s, _| s.is_covered());
        let at = gpui_kit::point(px(100.0), px(10.0)); // right of the closed sidebar
        assert!(!covered(&cx));
        click(&mut cx, handle, at);
        assert!(covered(&cx), "its list is over the page");
        let escape = gpui_kit::Keystroke::parse("escape").unwrap();
        cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(escape, cx)).unwrap();
        draw(&mut cx, handle);
        assert!(!covered(&cx));

        // one that goes while it is open
        click(&mut cx, handle, at);
        assert!(covered(&cx));
        super::tests::fixture_panel(user.path(), "work", "work", "div()");
        reload(&mut cx, handle, &view);
        draw(&mut cx, handle);
        assert!(!covered(&cx), "its panel was replaced");
    }

    // The inspector's panel is kept while it is hidden, and its dropdown is as open as it was.
    #[test]
    fn a_dropdown_in_a_hidden_inspector_covers_nothing() {
        let user = tempfile::tempdir().unwrap();
        let init = "this.pick = ui.SelectState.new(['a', 'b'], ['First', 'Second'], 'a');";
        super::tests::fixture_view(user.path(), "aside", "inspector", init, "div().size_full().child(ui.Select.new(this.pick).w_full())");
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
        // one draw, and nothing more happens
        let inspector = |cx: &mut HeadlessAppContext, rev: u64, open: bool| {
            hear(cx, &view, &[&json!({"type": "view.delta", "rev": rev, "views": {"desk": {"right_open": open, "right_width": 240}, "sessions": {"current": 1}}}).to_string()]);
            draw(cx, handle);
            cx.read_entity(&surfaces, |s, _| s.is_covered())
        };
        assert!(!inspector(&mut cx, 1, true));
        click(&mut cx, handle, gpui_kit::point(px(WINDOW_MIN.0 - 100.0), px(10.0)));
        assert!(cx.read_entity(&surfaces, |s, _| s.is_covered()), "its list is over the page");
        assert!(inspector(&mut cx, 2, true), "drawn again around it");
        assert!(!inspector(&mut cx, 3, false), "it went with the inspector");
        assert!(inspector(&mut cx, 4, true), "it came back open");
        assert!(!inspector(&mut cx, 5, false));
    }

    /// The window's own UI files, with those of its panels only that `has` names.
    fn defaults_with(has: impl Fn(&str) -> bool) -> tempfile::TempDir {
        let (shipped, dir) = (host::defaults_dir().0, tempfile::tempdir().unwrap());
        let link = |from: PathBuf, to: PathBuf, has: &dyn Fn(&str) -> bool| {
            for entry in std::fs::read_dir(from).unwrap().map(|entry| entry.unwrap()).filter(|entry| entry.file_name().to_str().is_some_and(has)) {
                std::os::unix::fs::symlink(entry.path(), to.join(entry.file_name())).unwrap();
            }
        };
        link(shipped.clone(), dir.path().into(), &|name| name != "panels");
        std::fs::create_dir(dir.path().join("panels")).unwrap();
        link(shipped.join("panels"), dir.path().join("panels"), &has);
        dir
    }

    // A page of the panels' own is over the tabs: none of them is drawn, or gets the keyboard, till it goes.
    #[test]
    fn a_page_covers_the_tabs_while_it_is_open() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let covered = |cx: &mut HeadlessAppContext| {
            cx.run_until_parked();
            cx.read_entity(&surfaces, |s, _| s.is_covered())
        };
        let shell = cx.read_entity(&view, |v, _| v.shell.clone());
        let mut rev = 1;
        let mut core = |cx: &mut HeadlessAppContext, left: &str, widget: &str, target: &str, home: bool| {
            rev += 1;
            let views = json!({ "navigation": { "left_tab": left, "focus_widget": widget, "focus_target": target }, "atlas": { "open": home } });
            hear(cx, &view, &[&json!({ "type": "view.delta", "rev": rev, "views": views }).to_string()]);
        };
        core(&mut cx, "sessions", "", "", false);
        assert!(!covered(&mut cx));
        for page in ["settings_open", "jobs_open", "atlas_open", "mods_open"] {
            for open in [true, false] {
                cx.update(|cx| shell.update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter([(page.into(), open.into())]), cx)));
                assert_eq!(covered(&mut cx), open, "{page}");
            }
        }
        for (left, widget, target, home) in [
            ("jobs", "", "", false),
            ("all_jobs", "", "", false),
            ("services", "", "", false),
            ("mods", "", "", false),
            ("sessions", "settings", "machines", false),
            ("sessions", "jobs", "new", false),
            ("sessions", "atlas", "memory", false),
            ("sessions", "fleet", "", false),
            ("sessions", "usage", "", false),
            ("sessions", "atlas", "inbox", true),
        ] {
            core(&mut cx, left, widget, target, home);
            assert!(covered(&mut cx), "{left} {widget}:{target} {home}");
            // Atlas's chat is a tab
            core(&mut cx, "sessions", "atlas", "chat", home);
            assert!(!covered(&mut cx), "{left} {widget}:{target} {home}: it went");
            core(&mut cx, "sessions", "", "", true);
            assert!(!covered(&mut cx), "\u{2318}J has the keyboard in Atlas's terminal");
        }
    }

    /// The menus tick what the window shows: which page or mode it is in, whoever turned to it, and the
    /// look that is drawn, which has another name now than the core's default.
    #[test]
    fn the_menus_tick_the_mode_and_the_look_on_screen() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        let ticked = |desk: &mut Desk| {
            desk.settle();
            let of = ["show_sessions", "show_files", "show_jobs", "show_mods", "settings_tab", "look_deckhand", "look_standard", "look_warm"];
            desk.cx.update(|cx| of.into_iter().filter(|id| menubar::item_state(cx, id).unwrap().1).collect::<Vec<_>>())
        };
        let core = |desk: &mut Desk, left: &str, widget: &str, theme: &str| {
            desk.rev += 1;
            let views = json!({ "navigation": { "left_tab": left, "focus_widget": widget, "focus_target": "" }, "settings": { "theme": theme } });
            hear(&mut desk.cx, &desk.view, &[&json!({ "type": "view.delta", "rev": desk.rev, "views": views }).to_string()]);
        };
        for (left, widget, theme, want) in [
            ("sessions", "", "study06", vec!["show_sessions", "look_deckhand"]),
            ("jobs", "", "graphite", vec!["show_jobs", "look_standard"]),
            ("all_jobs", "", "warm", vec!["show_jobs", "look_warm"]),
            ("mods", "", "warm", vec!["show_mods", "look_warm"]),
            ("sessions", "settings", "warm", vec!["settings_tab", "look_warm"]),
            ("services", "", "warm", vec!["look_warm"]),
        ] {
            core(&mut desk, left, widget, theme);
            assert_eq!(ticked(&mut desk), want, "{left} {widget}");
        }
        core(&mut desk, "sessions", "", "warm");
        desk.run("show_files");
        assert_eq!(ticked(&mut desk), ["show_files", "look_warm"]);
    }

    /// The palette's key puts it away again, and the core's focus with it.
    #[test]
    fn the_palettes_key_opens_and_closes_it() {
        let mut desk = Desk::with_panels(json!([[7, "shell_tab", {}]]), "{}");
        let focus = |widget: &str| json!({"type": "set_focus", "widget": widget});
        for _ in 0..2 {
            assert_eq!(desk.press("cmd-k"), [focus("palette")]);
            assert_eq!(desk.ui("palette_open"), true, "before the core answers: what is typed next is for it");
            for (widget, asked) in [("palette", vec![focus("")]), ("", vec![])] {
                desk.rev += 1;
                let views = json!({"navigation": {"left_tab": "sessions", "focus_widget": widget}});
                hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev, "views": views}).to_string()]);
                desk.settle();
                assert_eq!(desk.ui("palette_open") == true, widget == "palette");
                if widget == "palette" {
                    assert_eq!(desk.press("cmd-k"), asked);
                }
            }
        }
    }

    /// So does the key of Settings: `again: back to the session` in the guide.
    #[test]
    fn the_key_of_settings_opens_and_closes_it() {
        let mut desk = Desk::with_panels(json!([[7, "shell_tab", {}]]), "{}");
        let focus = |widget: &str| json!({"type": "set_focus", "widget": widget});
        let press = |desk: &mut Desk| {
            let mut asked = desk.press("cmd-,");
            asked.dedup(); // (the panel says so as well)
            asked
        };
        assert_eq!(press(&mut desk), [focus("settings")]);
        for (widget, open, asked) in [("settings", true, focus("")), ("", false, focus("settings"))] {
            desk.rev += 1;
            let views = json!({"navigation": {"left_tab": "sessions", "focus_widget": widget}});
            hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev, "views": views}).to_string()]);
            desk.settle();
            assert_eq!(desk.ui("settings_open") == true, open);
            assert_eq!(press(&mut desk), [asked]);
        }
    }

    // It is shown before the core answers. While an agent is installed in Setup the core refuses it, and it goes.
    #[test]
    fn what_the_core_refuses_to_open_is_closed_again() {
        let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
        desk.settle();
        let key = gpui_kit::Keystroke::parse("cmd-,").unwrap();
        desk.cx.update_window(desk.handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
        assert_eq!(desk.ui("settings_open"), json!(true));
        let sent = desk.link.sent();
        let id = &sent.iter().find(|m| m["command"] == json!({"type": "set_focus", "widget": "settings"})).unwrap()["id"];
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "result", "id": id, "request_id": 9, "result": {"ok": false, "error": "an install is running"}}).to_string()]);
        desk.settle();
        assert_eq!([desk.ui("settings_open"), desk.ui("settings_pending")], [Value::Null, Value::Null]);
    }

    // The inspector goes with a page and comes back after it, and what the user set stays.
    #[test]
    fn a_page_hides_the_inspector_and_covers_the_tabs() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "aside", "inspector", "div().size_full()");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let shell = cx.read_entity(&view, |v, _| v.shell.clone());
        let mut rev = 0;
        // whether the inspector is on screen, and whether the tabs are covered
        let mut now = |cx: &mut HeadlessAppContext, session: u64, left: &str, workspace: &str| {
            rev += 1;
            let views = json!({ "desk": { "right_open": true, "right_width": 240 }, "sessions": { "current": session }, "navigation": { "left_tab": left }, "files": { "workspace": workspace } });
            hear(cx, &view, &[&json!({ "type": "view.delta", "rev": rev, "views": views }).to_string()]);
            draw(cx, handle);
            (cx.read_entity(&shell, |s, _| s.origin_labels().len() == 1), cx.read_entity(&surfaces, |s, _| s.is_covered()))
        };
        assert_eq!(now(&mut cx, 0, "sessions", ""), (false, false), "an empty desk");
        assert_eq!(now(&mut cx, 1, "sessions", ""), (true, false));
        for page in ["jobs", "all_jobs", "mods", "services"] {
            assert_eq!(now(&mut cx, 1, page, ""), (false, true), "{page}");
            assert_eq!(now(&mut cx, 0, "sessions", "/p"), (true, false), "after {page}");
        }
        assert!(commands(&link.sent()).iter().all(|c| c["type"] != "set_layout"));
    }

    // Setup's Install: the core's command goes back to the core as the window's, from Deckhand's own panel alone.
    #[test]
    fn only_deckhands_own_panel_has_an_agent_installed() {
        use deckhand_shell::{HostApi, Origin as Of, Request};
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let host = cx.read_entity(&view, |v, _| v.host.clone());
        let mut ask = |origin: Of, command: Value| {
            cx.update(|cx| host.send(9, Request::Ui { origin, command }, cx));
            let sent = link.sent();
            (sent[0]["type"].clone(), sent[0]["command"].clone())
        };
        let install = json!({ "type": "harness_install", "item": "claude", "command": "claude update" });
        assert_eq!(ask(Of::Bundled, install.clone()), (json!("window.command"), json!({ "harness_install": { "item": "claude", "command": "claude update", "dismiss": false } })));
        let close = json!({ "type": "harness_install", "item": "", "dismiss": true });
        assert_eq!(ask(Of::Bundled, close), (json!("window.command"), json!({ "harness_install": { "item": "", "command": "", "dismiss": true } })));
        for origin in [Of::UserOverride, Of::Mod("tidy".into())] {
            assert_eq!(ask(origin, install.clone()), (json!("command"), install.clone()), "the core knows no such command of a script");
        }
    }

    // The core takes it from the window alone: a panel's word for it is sent as the window's.
    #[test]
    fn a_warning_that_is_dismissed_is_dismissed_in_the_core() {
        use deckhand_shell::{HostApi, Origin as Of, Request};
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let host = cx.read_entity(&view, |v, _| v.host.clone());
        let mut dismiss = |id: u64, origin: Of| {
            cx.update(|cx| host.send(id, Request::Ui { origin, command: json!({ "type": "claude_status_dismiss", "tab_id": 70 }) }, cx));
            link.sent()
        };
        let sent = dismiss(9, Of::Bundled);
        assert_eq!((sent.len(), &sent[0]["type"], &sent[0]["command"]), (1, &json!("window.command"), &json!({ "claude_status_dismiss": { "tab_id": 70 } })));
        assert_eq!(sent[0]["id"], "script:9", "its result is the script's");
        assert_eq!(dismiss(10, Of::Mod("tidy".into()))[0]["type"], "command", "a mod's goes as anybody's, and the core refuses it");
    }

    #[test]
    fn files_that_moved_are_read_again_once_for_many_and_at_once_for_deckhands_own() {
        let (mut cx, _, view) = open_app(Launch::None);
        let _link = AppLink::connect(&mut cx, &view);
        let touched = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| ["files_touched", "git_touched"].map(|name| v.shell.read(cx).state()["ui"][name].as_u64().unwrap_or_default()));
        let pass = |cx: &mut HeadlessAppContext, time: Duration| {
            cx.advance_clock(time);
            cx.run_until_parked();
        };
        let others = |cx: &mut HeadlessAppContext, files, git| cx.update(|cx| view.update(cx, |v, cx| v.files_moved(Moved { files, git }, false, cx)));
        let ask = |op: &str, count: u64| json!({ "type": "window.request", "id": "q", "request": { "op": op, "path": "/p/a.txt", "count": count } }).to_string();

        let own = [ask("path_changed", 0), ask("path_changed", 0), ask("files_deleted", 0)];
        hear(&mut cx, &view, &own.each_ref().map(|text| &**text));
        assert_eq!(touched(&cx), [0, 0]);
        pass(&mut cx, OURS_FOR);
        assert_eq!(touched(&cx), [1, 0]);
        hear(&mut cx, &view, &[&ask("path_changed", 1)]);
        pass(&mut cx, OURS_FOR);
        assert_eq!(touched(&cx), [2, 1], "the core did something of git");

        // a build: it is said when it is done
        for _ in 0..60 {
            others(&mut cx, true, false);
            pass(&mut cx, Duration::from_millis(50));
        }
        assert_eq!(touched(&cx), [2, 1]);
        pass(&mut cx, OTHERS_FOR);
        assert_eq!(touched(&cx), [3, 1]);
        others(&mut cx, false, true);
        pass(&mut cx, OTHERS_FOR);
        assert_eq!(touched(&cx), [3, 2]);

        // the user's own does not wait for the others
        others(&mut cx, true, false);
        hear(&mut cx, &view, &[&ask("path_changed", 0)]);
        others(&mut cx, false, true);
        pass(&mut cx, OURS_FOR);
        assert_eq!(touched(&cx), [4, 3]);
        pass(&mut cx, OTHERS_FOR);
        assert_eq!(touched(&cx), [4, 3], "and nothing is said twice");
    }

    // The core's own rule (`setup_due`, src/core/folders.odin), asked once in the window's life.
    #[test]
    fn set_up_opens_by_itself_only_without_a_main_folder_and_until_it_was_seen() {
        for (home, seen, due) in [("", false, true), ("", true, false), ("/n", false, false), ("/n", true, false)] {
            let (mut cx, _, view) = open_app(Launch::None);
            // (the first link goes before it said anything)
            assert!(commands(&AppLink::connect(&mut cx, &view).sent()).is_empty());
            cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            let link = AppLink::connect(&mut cx, &view);
            link.sent();
            let state = json!({ "type": "state.full", "state": { "settings": { "settings": { "home_dir": home, "setup_seen": seen } } } }).to_string();
            hear(&mut cx, &view, &[&state]);
            let asked = if due { vec![json!({ "type": "setup_sheet", "open": true })] } else { vec![] };
            assert_eq!(commands(&link.sent()), asked, "{home:?} {seen}");
            hear(&mut cx, &view, &[&state]);
            assert!(commands(&link.sent()).is_empty(), "once");
            cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            let link = AppLink::connect(&mut cx, &view);
            hear(&mut cx, &view, &[&state]);
            assert!(commands(&link.sent()).is_empty(), "once, whatever core it is");
        }
    }

    // The rule of the window before this one: a session that started, by the user, on this Mac.
    #[test]
    fn the_agent_of_the_last_session_the_user_started_is_the_next_ones_default() {
        use deckhand_shell::{HostApi, Origin as Of, Request};
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        let host = cx.read_entity(&view, |v, _| v.host.clone());
        let mut told = |origin: Of, command: Value, results: &[Value]| {
            link.sent();
            cx.update(|cx| host.send(9, Request::Ui { origin, command }, cx));
            cx.update(|cx| view.update(cx, |_, _| {})); // the end of the turn, before any answer
            let id = link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
            let mut said = Vec::new();
            for result in results {
                hear(&mut cx, &view, &[&json!({ "type": "result", "id": id, "result": result }).to_string()]);
                said.extend(link.sent().into_iter().filter(|m| m["type"] == "window.command").map(|m| m["command"].clone()));
            }
            said
        };
        let (new, ok) = (|more: Value| json!({ "type": "new_claude_session", "project_id": 3, "harness": more }), [json!({ "ok": true, "created_id": 7 })]);
        let last = |harness: &str| vec![json!({ "set_last_harness": { "harness": harness } })];
        assert_eq!(told(Of::Bundled, new("codex".into()), &ok), last("codex"));
        assert_eq!(told(Of::UserOverride, json!({ "type": "new_claude_session", "project_id": 3 }), &ok), last("claude"));
        assert_eq!(told(Of::Bundled, json!({ "type": "new_chat", "project_id": 3 }), &ok), last("pi"));
        let none = Vec::<Value>::new();
        assert_eq!(told(Of::Bundled, new("codex".into()), &[json!({ "ok": false, "error": "no" })]), none, "it did not start");
        assert_eq!(told(Of::Bundled, new("codex".into()), &[json!({ "ok": true, "machine": "studio" })]), none, "on another machine");
        assert_eq!(told(Of::Bundled, new("of a newer core".into()), &ok), none);
        for other in [
            json!({ "type": "new_claude_tab", "session": 7, "harness": "codex" }),
            json!({ "type": "claude_resume", "claude_session_id": "a" }),
            json!({ "type": "worktree_session", "project_id": 3 }),
        ] {
            assert_eq!(told(Of::Bundled, other.clone(), &ok), none, "{other}");
        }
    }

    // Until the core's first answer; one that takes its time has its result later.
    #[test]
    fn a_command_is_timed_until_the_core_answers() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "mine", "work", "div().id('all').size_full().on_click(() => deckhand.command({ type: 'mark_all_read' }))");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        link.sent();
        let timed = |cx: &HeadlessAppContext| {
            let shot = cx.read_entity(&view, |v, cx| v.shell.read(cx).perf_snapshot());
            shot["commands"].as_array().unwrap().iter().map(|c| (c["type"].as_str().unwrap().to_string(), c["count"].as_u64().unwrap())).collect::<Vec<_>>()
        };
        let send = |cx: &mut HeadlessAppContext, kind: &str| {
            cx.update(|cx| view.update(cx, |v, cx| v.command(&json!({ "type": kind }), After::Nothing, cx)));
            link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].as_str().unwrap().to_string()
        };
        let slow = send(&mut cx, "mod_reload");
        assert!(timed(&cx).is_empty());
        hear(&mut cx, &view, &[&json!({ "type": "result", "id": slow, "request_id": 5, "result": { "ok": true, "pending": true } }).to_string()]);
        assert_eq!(timed(&cx), [("mod_reload".to_string(), 1)]);
        hear(&mut cx, &view, &[&json!({ "type": "finished", "request_id": 5, "result": { "ok": true } }).to_string()]);
        assert_eq!(timed(&cx), [("mod_reload".to_string(), 1)], "once");

        // a script's
        draw(&mut cx, handle);
        click(&mut cx, handle, gpui_kit::point(px(WINDOW_MIN.0 / 2.0), px(WINDOW_MIN.1 / 2.0)));
        cx.run_until_parked();
        let asked = link.sent().iter().find(|m| m["command"]["type"] == "mark_all_read").expect("the script's command")["id"].clone();
        hear(&mut cx, &view, &[&json!({ "type": "result", "id": asked, "result": { "ok": true } }).to_string()]);
        assert_eq!(timed(&cx), [("mark_all_read".to_string(), 1), ("mod_reload".to_string(), 1)]);

        let lost = send(&mut cx, "close_tab");
        cx.update(|cx| view.update(cx, |v, cx| v.link_lost(cx)));
        hear(&mut cx, &view, &[&json!({ "type": "result", "id": lost, "result": { "ok": true } }).to_string()]);
        assert_eq!(timed(&cx).len(), 2, "another core's answer says nothing of it");
    }

    #[test]
    fn the_gallery_covers_the_pages_only_where_the_layout_has_it() {
        let (user, defaults) = (tempfile::tempdir().unwrap(), defaults_with(|name| name != "kit_gallery"));
        let (mut cx, handle, view) = open_app_from(defaults.path(), Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let covered = |cx: &HeadlessAppContext| cx.read_entity(&surfaces, |s, _| s.is_covered());
        let gallery = |cx: &mut HeadlessAppContext| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));
        gallery(&mut cx);
        assert!(!covered(&cx), "nothing is in it");
        super::tests::fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
        reload(&mut cx, handle, &view);
        cx.run_until_parked();
        assert!(covered(&cx));
        std::fs::create_dir(user.path().join("layouts")).unwrap();
        let layout = |cx: &mut HeadlessAppContext, text: &str| {
            std::fs::write(user.path().join("layouts/main.json"), text).unwrap();
            reload(cx, handle, &view);
            draw(cx, handle);
            assert!(cx.read_entity(&view, |v, cx| v.gallery_open(cx)), "the switch is still on");
            covered(cx)
        };
        assert!(!layout(&mut cx, r#"{"name":"main","root":{"slot":"work"}}"#), "it has no place");
        assert!(!layout(&mut cx, r#"{"name":"main","root":{"row":[{"slot":"work"},{"slot":"kit_gallery"}]}}"#), "it is beside the page");
        assert!(layout(&mut cx, r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery","when":"ui.kit_gallery"}]}"#));
        let always = r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery"}]}"#;
        assert!(layout(&mut cx, always));
        std::fs::remove_dir_all(user.path().join("panels/gallery")).unwrap();
        assert!(!layout(&mut cx, always), "its panel went, and the layer is empty");
        super::tests::fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
        assert!(layout(&mut cx, r#"{"name":"main","root":{"slot":"work"},"layers":[{"slot":"kit_gallery","when":"ui.kit_gallery"}]}"#));
        gallery(&mut cx);
        assert!(!covered(&cx));

        // on, and off again before anything was drawn
        let shell = cx.read_entity(&view, |v, _| v.shell.clone());
        let set = move |cx: &mut App, open: bool| shell.update(cx, |shell, cx| shell.set_ui(serde_json::Map::from_iter([("kit_gallery".into(), open.into())]), cx));
        cx.update(|cx| {
            view.update(cx, |_, cx| {
                set(cx, true);
                cx.defer(move |cx| set(cx, false));
            })
        });
        assert!(!covered(&cx));
    }

    // The menus are made without asking the disk, and hear of the files once somebody else did.
    #[test]
    fn the_menus_never_wait_for_the_disk() {
        let (with, without) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::create_dir(with.path().join(".pi")).unwrap();
        std::fs::write(with.path().join(".pi/settings.json"), "{}").unwrap();
        let (mut cx, _, view) = open_app(Launch::None);
        cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
        let link = AppLink::connect(&mut cx, &view);
        let project = |rev: u64, id: u64| {
            let items = json!([{"id": 1, "machine": 0, "cwd": with.path()}, {"id": 2, "machine": 0, "cwd": without.path()}]);
            json!({"type": "view.delta", "rev": rev, "views": {"status": {"session_project": id}, "workspaces": {"items": items}}}).to_string()
        };
        let enabled = |cx: &mut HeadlessAppContext| cx.update(|cx| ["edit_project_settings", "edit_claude_project_settings"].map(|id| menubar::is_enabled(cx, id)));
        cx.run_until_parked();
        hear(&mut cx, &view, &[&project(1, 1)]);
        assert_eq!(enabled(&mut cx), [false, false], "nobody looked yet: this thread did not");
        cx.run_until_parked();
        assert_eq!(enabled(&mut cx), [true, false]);
        link.sent();
        cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_project_settings").unwrap(), None, cx)));
        assert_eq!(commands(&link.sent()), [json!({"type": "show_file", "path": with.path().join(".pi/settings.json")})]);

        // what was found of a project that is no longer on screen
        hear(&mut cx, &view, &[&project(2, 2)]);
        assert_eq!(enabled(&mut cx), [false, false], "at once");
        cx.run_until_parked();
        let late = ProjectFiles::look_up(Some(with.path().into()));
        cx.update(|cx| view.update(cx, |v, cx| v.files_found(v.files_gen, late, cx)));
        assert_eq!(enabled(&mut cx), [false, false]);
        cx.read_entity(&view, |v, _| assert_eq!(v.files.root.as_deref(), Some(without.path())));
        // both on their way at once
        hear(&mut cx, &view, &[&project(3, 1)]);
        hear(&mut cx, &view, &[&project(4, 2)]);
        cx.run_until_parked();
        assert_eq!(enabled(&mut cx), [false, false]);

        // the same project twice, and the first answer comes last
        hear(&mut cx, &view, &[&project(5, 1)]);
        let settings = with.path().join(".pi/settings.json");
        let ask = |cx: &mut HeadlessAppContext| {
            let asked = cx.update(|cx| {
                view.update(cx, |v, cx| {
                    v.look_up_files(cx);
                    v.files_gen
                })
            });
            (asked, ProjectFiles::look_up(Some(with.path().into())))
        };
        std::fs::remove_file(&settings).unwrap();
        let (first, stale) = ask(&mut cx);
        std::fs::write(&settings, "{}").unwrap();
        let (second, newer) = ask(&mut cx);
        assert!(stale.there == [false, false] && newer.there == [true, false] && stale.root == newer.root);
        assert_eq!(enabled(&mut cx), [false, false], "neither is there yet");
        for (asked, files) in [(second, newer), (first, stale)] {
            cx.update(|cx| view.update(cx, |v, cx| v.files_found(asked, files, cx)));
            assert_eq!(enabled(&mut cx), [true, false]);
        }
    }

    #[test]
    fn dialogs_and_the_gallery_cover_the_pages() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "gallery", "kit_gallery", "div()");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let (surfaces, _dir) = with_surfaces(&mut cx, handle, &view);
        let covered = |cx: &mut HeadlessAppContext| {
            draw(cx, handle);
            cx.read_entity(&surfaces, |s, _| s.is_covered())
        };
        assert!(!covered(&mut cx));
        let overlays = cx.read_entity(&view, |v, cx| v.shell.read(cx).overlays().clone());
        let id = cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.open(deckhand_kit::OverlayKind::Palette, window, cx))).unwrap();
        assert!(covered(&mut cx));
        cx.update_window(handle, |_, window, cx| overlays.update(cx, |o, cx| o.request_close(id, window, cx))).unwrap();
        assert!(!covered(&mut cx));

        let gallery = |cx: &mut HeadlessAppContext| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));
        gallery(&mut cx);
        assert!(covered(&mut cx));
        gallery(&mut cx);
        assert!(!covered(&mut cx));
    }

    // Over whatever the user's files did, the chord brings the app's own UI back.
    #[test]
    fn the_chord_resets_to_the_shipped_ui() {
        let user = tempfile::tempdir().unwrap();
        std::fs::write(user.path().join("keys.json"), r#"{"palette":"cmd-y"}"#).unwrap();
        super::tests::fixture_panel(user.path(), "mine", "sidebar", "div().child('mine')");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
        hear(&mut cx, &view, &[r#"{"type":"view.full","rev":1,"views":{"status":{"left_open":true,"left_width":200},"desk":{"left_open":true,"left_width":200}}}"#]);
        draw(&mut cx, handle);
        draw(&mut cx, handle);

        // the panel's place, badged as the user's own
        let labels = cx.read_entity(&layer(&cx, &view), |l, _| l.origin_labels().to_vec());
        assert!(matches!(&labels[..], [OriginLabel { origin: Origin::UserOverride, panel }] if panel.size.width > px(0.0)), "{labels:?}");

        let palette = || deckhand_kit::action("palette").unwrap();
        let shortcut = |cx: &HeadlessAppContext| cx.read_entity(&view, |v, cx| v.shell.read(cx).keys().shortcut(palette()).map(|k| k.to_string()));
        let bound = |cx: &mut HeadlessAppContext, keys: &'static str| {
            let typed = [gpui_kit::Keystroke::parse(keys).unwrap()];
            cx.update(|cx| {
                let keymap = cx.key_bindings();
                let (found, _) = keymap.borrow().bindings_for_input(&typed, &[]);
                found.iter().any(|b| b.action().partial_eq(&menubar::RunAction::new("palette").unwrap()))
            })
        };
        assert_eq!(shortcut(&cx).as_deref(), Some("cmd-y"));
        assert!(bound(&mut cx, "cmd-y") && !bound(&mut cx, "cmd-k"));
        // Quit's is known by what is bound now, not by what was
        let quits = |cx: &mut HeadlessAppContext| ["cmd-q", "cmd-u"].map(|keys| cx.update(|cx| menubar::quits(&gpui_kit::Keystroke::parse(keys).unwrap(), cx)));
        assert_eq!(quits(&mut cx), [true, false]);
        cx.update(|cx| menubar::rebind(cx, |spec| (spec.id == "quit").then(|| "cmd-u".into())));
        assert_eq!(quits(&mut cx), [false, true]);
        cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("edit_ui").unwrap(), None, cx)));

        let keystroke = gpui_kit::Keystroke::parse("ctrl-alt-shift-escape").unwrap();
        cx.update_window(handle, |_, window, cx| window.dispatch_event(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }.to_platform_input(), cx)).unwrap();
        draw(&mut cx, handle);
        assert_eq!(shortcut(&cx).as_deref(), Some("cmd-k"));
        assert!(bound(&mut cx, "cmd-k") && !bound(&mut cx, "cmd-y"), "the menus' keys follow");
        cx.read_entity(&view, |v, cx| assert!(!v.gallery_open(cx)));
    }

    // One that got it wrote over the accounts of the Deckhand that was running.
    #[cfg(unix)]
    #[test]
    fn a_test_is_never_given_this_users_data_folder() {
        assert!(std::panic::catch_unwind(user_data_dir).is_err());
    }

    #[test]
    fn closing_with_unsaved_text_asks_first() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let may_close = |cx: &mut HeadlessAppContext| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap();
        assert!(may_close(&mut cx), "nothing to ask");
        cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = vec!["/p/a.rs".into()]));
        assert!(!may_close(&mut cx));
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert!(prompt(&cx, &view).is_none());
        assert!(!may_close(&mut cx), "it is asked again");
        answer(&mut cx, handle, &view, Choice::Approve);
        assert!(cx.update_window(handle, |_, _, _| ()).is_err(), "the window closed");
    }

    // Whoever ends the window or the core, by whichever way. (The panel's word is `job_form`; the core's
    // question is `job_sheet_holds_quit`, which it asks again once a confirmation is answered.)
    #[test]
    fn a_job_that_is_written_is_not_lost_to_a_quit() {
        use deckhand_shell::{HostApi as _, Origin as Of, Request};
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        let form = |cx: &mut HeadlessAppContext, state: Value| {
            let ui = serde_json::Map::from_iter([("job_form".into(), state)]);
            cx.update(|cx| view.update(cx, |v, cx| v.shell.update(cx, |shell, cx| shell.set_ui(ui, cx))));
            cx.run_until_parked();
        };
        let holds = |cx: &mut HeadlessAppContext| {
            link.sent();
            hear(cx, &view, &[r#"{"type":"window.request","id":"h","request":{"op":"job_sheet_holds_quit"}}"#]);
            link.sent().into_iter().find(|m| m["type"] == "window.reply").unwrap()["reply"]["ok"] == true
        };
        let quits = |cx: &mut HeadlessAppContext| {
            draw(cx, handle);
            link.sent().into_iter().filter(|m| m["type"] == "command").collect::<Vec<_>>()
        };
        let run = |cx: &mut HeadlessAppContext, id: &str| {
            let action = deckhand_kit::action(id).unwrap();
            cx.update(|cx| view.update(cx, |v, cx| v.run_action(action, None, cx)));
            draw(cx, handle);
        };

        // nothing to lose: nobody is asked
        for state in [Value::Null, json!("new"), json!("edit")] {
            form(&mut cx, state);
            assert!(!holds(&mut cx));
            run(&mut cx, "quit_stop_sessions");
            assert_eq!((prompt(&cx, &view), quits(&mut cx).len()), (None, 1));
        }

        // Stop All: asked first, and sent once the draft is given up; then the core is not told to wait
        form(&mut cx, json!("edit unsaved"));
        assert!(holds(&mut cx));
        cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = vec!["/p/a.rs".into()]));
        run(&mut cx, "quit_stop_sessions");
        assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit));
        cx.read_entity(&layer(&cx, &view), |l, _| assert!(matches!(l.current(), Some(Prompt::Quit(q)) if q.job_draft && q.unsaved == ["/p/a.rs"]), "one question for both"));
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert!(quits(&mut cx).is_empty() && holds(&mut cx));
        run(&mut cx, "quit_stop_sessions");
        answer(&mut cx, handle, &view, Choice::Approve);
        let sent = quits(&mut cx);
        assert_eq!(sent.iter().map(|m| &m["command"]).collect::<Vec<_>>(), [&json!({"type": "quit", "stop_sessions": true})]);
        assert!(!holds(&mut cx));
        // it came to nothing: the draft counts again
        hear(&mut cx, &view, &[&json!({"type": "result", "id": sent[0]["id"], "result": {"ok": false, "error": "no"}}).to_string()]);
        assert!(holds(&mut cx));

        // a panel's restart to update
        let host = cx.read_entity(&view, |v, _| v.host.clone());
        let update = |cx: &mut HeadlessAppContext, origin: Of| {
            cx.update(|cx| host.send(7, Request::Ui { origin, command: json!({"type": "update_install"}) }, cx));
            draw(cx, handle);
        };
        update(&mut cx, Of::Bundled);
        assert_eq!((prompt(&cx, &view), quits(&mut cx).len()), (Some(PromptKey::Quit), 0));
        answer(&mut cx, handle, &view, Choice::Cancel);
        update(&mut cx, Of::Mod("tidy".into()));
        assert_eq!((prompt(&cx, &view), quits(&mut cx).len()), (None, 1), "a mod asks the user nothing: the core refuses it");

        // another window took this one's place: it stays for the draft, and closes for nothing else
        cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = vec![]));
        hear(&mut cx, &view, &[QUIT]);
        draw(&mut cx, handle);
        cx.read_entity(&view, |v, _| assert!(!v.quit_requested && matches!(v.connection, ConnectionState::Disconnected(_))));
        assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit));
        answer(&mut cx, handle, &view, Choice::Cancel);
        // … also when the draft was given up for an update that is still to be confirmed
        form(&mut cx, json!("edit unsaved, given up"));
        hear(&mut cx, &view, &[QUIT]);
        draw(&mut cx, handle);
        cx.read_entity(&view, |v, _| assert!(!v.quit_requested));
        assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit));
        answer(&mut cx, handle, &view, Choice::Cancel);
        // the core's own quit: what the user said yes to, or somebody else's
        assert!(include_str!("../../src/coremain/serve.odin").contains(&format!("core.window_quit(\"{CORE_QUIT}\")")));
        for (state, goes) in [("edit unsaved", false), ("edit unsaved, given up", true)] {
            form(&mut cx, json!(state));
            hear(&mut cx, &view, &[&QUIT.replace("another Deckhand window attached", CORE_QUIT)]);
            cx.read_entity(&view, |v, _| assert_eq!(v.quit_requested, goes, "{state}"));
        }
        cx.update(|cx| view.update(cx, |v, _| v.quit_requested = false));
        form(&mut cx, json!("edit unsaved"));
        draw(&mut cx, handle);
        answer(&mut cx, handle, &view, Choice::Cancel);
        // ⌘Q, and the Dock's Quit
        let dock = |cx: &mut HeadlessAppContext| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.quit_from_outside(window, cx))).unwrap();
        for quit in [&|cx: &mut HeadlessAppContext| run(cx, "quit"), &dock as &dyn Fn(&mut HeadlessAppContext)] {
            quit(&mut cx);
            draw(&mut cx, handle);
            assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit));
            answer(&mut cx, handle, &view, Choice::Cancel);
        }
        form(&mut cx, Value::Null);
        dock(&mut cx);
        assert!(cx.update_window(handle, |_, _, _| ()).is_err(), "with nothing to lose it closes");
    }

    // It is said for one quit or update of one draft, and ends with whichever of them ends first.
    #[test]
    fn a_draft_is_given_up_for_one_quit() {
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let link = AppLink::connect(&mut cx, &view);
        let form = |cx: &mut HeadlessAppContext, state: &str| cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", state.into(), cx)));
        let given_up = |cx: &mut HeadlessAppContext| {
            draw(cx, handle);
            cx.read_entity(&view, |v, cx| v.job_form(cx).given_up)
        };
        let last = |link: &AppLink| link.sent().into_iter().rfind(|m| m["type"] == "command").unwrap()["id"].clone();
        let asks = r#"{"id":9,"token":"t9","class":"app_quit","summary":"Restart?","command":{"type":"update_install"}}"#;
        // the user gives the draft up for an update, and the core has a question of its own
        let give_up = |cx: &mut HeadlessAppContext| {
            form(cx, "edit unsaved");
            cx.update(|cx| view.update(cx, |v, cx| v.asks_first(&deckhand_shell::Origin::Bundled, &json!({"type": "update_install"}), cx)));
            answer(cx, handle, &view, Choice::Approve);
            let refused = json!({"type": "result", "id": last(&link), "result": {"ok": false, "error": "needs_confirmation", "needs_confirmation": {"token": "t9", "summary": "Restart?", "by": "user", "id": 9}}});
            hear(cx, &view, &[&parked("state.delta", &[asks]), &refused.to_string()]);
            assert!(given_up(cx) && prompt(cx, &view) == Some(PromptKey::Confirmation(9)));
        };

        give_up(&mut cx);
        answer(&mut cx, handle, &view, Choice::Approve);
        hear(&mut cx, &view, &[&parked("state.delta", &[])]);
        assert!(given_up(&mut cx), "it goes on");
        hear(&mut cx, &view, &[&json!({"type": "result", "id": last(&link), "result": {"ok": false, "error": "the update is gone"}}).to_string()]);
        assert!(!given_up(&mut cx), "the update failed");

        cx.update(|cx| view.update(cx, |v, _| v.approved = 0)); // (the core has another id for each)
        give_up(&mut cx);
        hear(&mut cx, &view, &[&parked("state.delta", &[])]);
        assert!(!given_up(&mut cx), "refused elsewhere");

        give_up(&mut cx);
        answer(&mut cx, handle, &view, Choice::Cancel);
        assert!(!given_up(&mut cx), "refused here");
        hear(&mut cx, &view, &[&parked("state.delta", &[])]);

        give_up(&mut cx);
        cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
        assert!(!given_up(&mut cx) && cx.read_entity(&view, |v, cx| v.job_form(cx).unsaved), "the core went");
    }

    // The rename of an agent, say: the file has text that nobody saved.
    #[test]
    fn an_approved_rename_waits_for_unsaved_text_too() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().canonicalize().unwrap().join("a.txt");
        std::fs::write(&file, "one\n").unwrap();
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let _surfaces = with_surfaces(&mut cx, handle, &view);
        let link = AppLink::connect(&mut cx, &view);
        for (dirty, does) in [(true, "cancel_confirmation"), (false, "rename_path")] {
            let docs = json!({"type": "state.delta", "version": 2, "sections": {"docs": {"docs": [{"id": 70, "path": file, "tabs": [], "dirty": dirty}]}}});
            let id = 20 + u64::from(dirty);
            let asks = json!({"id": id, "token": "t", "class": "fs_write", "summary": "rename?", "command": {"type": "rename_path", "from": file, "to": "/p/b.txt"}});
            hear(&mut cx, &view, &[&docs.to_string(), &parked("state.delta", &[&asks.to_string()])]);
            link.sent();
            answer(&mut cx, handle, &view, Choice::Approve);
            let deadline = Instant::now() + Duration::from_secs(60);
            let sent = loop {
                draw(&mut cx, handle);
                if let Some(one) = commands(&link.sent()).pop() {
                    break one;
                }
                assert!(Instant::now() < deadline, "nothing comes of it");
                std::thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(sent["type"], does);
        }
    }

    // The panel is the bundled one: what the core asks of the form is done, and the core knows it is there.
    #[test]
    fn the_cores_job_sheet_is_the_panels_form() {
        let (mut cx, handle, view) = open_app_from(&host::defaults_dir().0, Launch::None, None, (300.0, 200.0));
        let link = AppLink::connect(&mut cx, &view);
        let projects = json!([{"id": 1, "machine": 0, "cwd": "/w/desk", "name": "Desk"}, {"id": 2, "machine": 0, "cwd": "/x/twin"}, {"id": 3, "machine": 0, "cwd": "/y/twin"}, {"id": 4, "machine": 2, "cwd": "/z/far"}]);
        let views =
            json!({"workspaces": {"items": projects}, "jobs": {"items": [{"id": "a1", "name": "Review"}]}, "navigation": {}, "sessions": {"open": []}, "atlas": {}, "status": {}, "settings": {}});
        hear(&mut cx, &view, &[&json!({"type": "view.full", "rev": 1, "views": views}).to_string()]);
        // its answer, and whether the core has a sheet open then
        let ask = |cx: &mut HeadlessAppContext, sheet: Value| {
            link.sent();
            hear(cx, &view, &[&json!({"type": "window.request", "id": "s", "request": {"op": "job_sheet", "job_sheet": sheet}}).to_string()]);
            for _ in 0..4 {
                draw(cx, handle);
                cx.advance_clock(Duration::from_millis(20));
            }
            let reply = link.sent().into_iter().find(|m| m["type"] == "window.reply").unwrap()["reply"].take();
            let open = cx.read_entity(&view, |v, _| v.link.facts().job_sheet_open);
            (reply["result"]["ok"] == true, reply["result"]["error"].as_str().unwrap_or_default().to_owned(), open)
        };
        for (sheet, why) in [
            (json!({"open": true, "job": "zz"}), "no such job"),
            (json!({"open": true, "for_project": "twin"}), "several projects"),
            (json!({"open": true, "for_project": "far"}), "none of your projects"),
        ] {
            let said = ask(&mut cx, sheet);
            assert!(!said.0 && said.1.contains(why) && !said.2, "{said:?}");
        }
        for owner in ["desk", "/w/desk", "Atlas", ""] {
            assert_eq!(ask(&mut cx, json!({"open": true, "for_project": owner})), (true, String::new(), true), "{owner}");
            let again = ask(&mut cx, json!({"open": true}));
            assert!(!again.0 && again.1.contains("is open") && again.2, "{again:?}");
            assert_eq!(ask(&mut cx, json!({"open": false})), (true, String::new(), false));
        }
        // another job's edit has a draft
        cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", "edit unsaved".into(), cx)));
        let said = ask(&mut cx, json!({"open": true, "job": "a1"}));
        assert!(!said.0 && said.1.contains("Save or discard"), "{said:?}");
    }

    #[test]
    fn closing_says_once_that_the_sessions_run_on() {
        let dir = tempfile::tempdir().unwrap();
        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let _link = AppLink::connect(&mut cx, &view);
        cx.update(|cx| view.update(cx, |v, _| v.data_dir = Some(dir.path().into())));
        assert!(!cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap());
        answer(&mut cx, handle, &view, Choice::Approve);
        assert!(cx.update_window(handle, |_, _, _| ()).is_err());
        assert!(dir.path().join(QUIT_NOTICE_FILE).exists());

        let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
        let _link = AppLink::connect(&mut cx, &view);
        cx.update(|cx| view.update(cx, |v, _| v.data_dir = Some(dir.path().into())));
        assert!(cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.may_close(window, cx))).unwrap(), "said already");
    }

    // docs/GUIDE.md, "How Deckhand runs".
    #[test]
    fn quitting_again_closes_the_window_unless_work_is_lost() {
        use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
        type Quits = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<DeckhandApp>);
        let key = |cx: &mut HeadlessAppContext, handle: AnyWindowHandle, is_held| {
            let event = KeyDownEvent { keystroke: Keystroke::parse("cmd-q").unwrap(), is_held, prefer_character_input: false };
            cx.update_window(handle, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx)).unwrap();
        };
        let ways: [(&str, Quits); 3] = [
            ("the key", |cx, handle, _| _ = cx.update_window(handle, |_, window, cx| window.dispatch_keystroke(Keystroke::parse("cmd-q").unwrap(), cx)).unwrap()),
            ("the menu", |cx, _, view| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("quit").unwrap(), None, cx)))),
            ("the Dock", |cx, handle, view| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.quit_from_outside(window, cx))).unwrap()),
        ];
        for (way, quit) in ways {
            for work in [false, true] {
                let dir = tempfile::tempdir().unwrap();
                let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
                let _link = AppLink::connect(&mut cx, &view);
                cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.data_dir = Some(dir.path().into());
                        v.start_menus(cx);
                        v.link.set_facts(|f| f.unsaved = if work { vec!["/p/a.rs".into()] } else { vec![] });
                    })
                });
                draw(&mut cx, handle);
                quit(&mut cx, handle, &view);
                draw(&mut cx, handle);
                assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}");
                quit(&mut cx, handle, &view);
                assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}: too soon to have read it");
                cx.advance_clock(crate::protected::ARM_DELAY);
                draw(&mut cx, handle);
                key(&mut cx, handle, true);
                assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}: a key that is still held");
                quit(&mut cx, handle, &view);
                cx.run_until_parked();
                assert_eq!(cx.update_window(handle, |_, _, _| ()).is_err(), !work, "{way}, with work to lose: {work}");
                assert_eq!(dir.path().join(QUIT_NOTICE_FILE).exists(), !work, "{way}");
            }
        }
    }

    /// What was not saved, or drafted, since the notice came up is asked about, however the notice is answered.
    #[test]
    fn a_notice_answered_late_loses_nothing_it_did_not_name() {
        use gpui_kit::{InputEvent as _, KeyDownEvent, Keystroke};
        type Says = fn(&mut HeadlessAppContext, AnyWindowHandle, &Entity<DeckhandApp>);
        fn key(cx: &mut HeadlessAppContext, handle: AnyWindowHandle, keys: &'static str) {
            let event = KeyDownEvent { keystroke: Keystroke::parse(keys).unwrap(), is_held: false, prefer_character_input: false };
            cx.update_window(handle, |_, window, cx| window.dispatch_event(event.to_platform_input(), cx)).unwrap();
        }
        let ways: [(&str, Says); 5] = [
            ("the key", |cx, handle, _| key(cx, handle, "cmd-q")),
            ("the menu", |cx, _, view| cx.update(|cx| view.update(cx, |v, cx| v.run_action(deckhand_kit::action("quit").unwrap(), None, cx)))),
            ("the Dock", |cx, handle, view| cx.update_window(handle, |_, window, cx| view.update(cx, |v, cx| v.quit_from_outside(window, cx))).unwrap()),
            ("a click", |cx, handle, view| answer(cx, handle, view, Choice::Approve)),
            ("Enter", |cx, handle, _| ["shift-tab", "enter"].into_iter().for_each(|keys| key(cx, handle, keys))),
        ];
        // (the last: one new file with no name was named, and by now there are two)
        for (named, now, draft) in [(vec![], vec!["/p/a.rs"], false), (vec![], vec![], true), (vec![""], vec!["", ""], false)] {
            for (way, say) in ways.iter().filter(|(way, _)| named.is_empty() || ["a click", "Enter"].contains(way)) {
                let dir = tempfile::tempdir().unwrap();
                let (mut cx, handle, view) = open_app_with(Launch::None, None, WINDOW_MIN);
                let _link = AppLink::connect(&mut cx, &view);
                let unsaved = |cx: &mut HeadlessAppContext, paths: &[&str]| cx.read_entity(&view, |v, _| v.link.set_facts(|f| f.unsaved = paths.iter().map(|p| p.to_string()).collect()));
                cx.update(|cx| {
                    view.update(cx, |v, cx| {
                        v.data_dir = Some(dir.path().into());
                        v.start_menus(cx);
                    })
                });
                unsaved(&mut cx, &named);
                draw(&mut cx, handle);
                key(&mut cx, handle, "cmd-q");
                draw(&mut cx, handle);
                cx.advance_clock(crate::protected::ARM_DELAY);
                draw(&mut cx, handle);
                assert_eq!(prompt(&cx, &view), Some(PromptKey::Quit), "{way}");
                unsaved(&mut cx, &now);
                if draft {
                    cx.update(|cx| view.update(cx, |v, cx| v.set_ui("job_form", "new unsaved".into(), cx)));
                }
                say(&mut cx, handle, &view);
                cx.run_until_parked();
                assert!(cx.update_window(handle, |_, _, _| ()).is_ok(), "{way} lost {now:?}, a job: {draft}");
                assert!(!dir.path().join(QUIT_NOTICE_FILE).exists(), "{way}");
                let layer = layer(&cx, &view);
                cx.read_entity(&layer, |l, _| assert!(matches!(l.current(), Some(Prompt::Quit(q)) if q.job_draft == draft && q.unsaved.len() == now.len()), "{way}: it is asked about"));
                answer(&mut cx, handle, &view, Choice::Approve);
                cx.run_until_parked();
                assert!(cx.update_window(handle, |_, _, _| ()).is_err(), "{way}: a yes to that closes it");
            }
        }
    }

    // A scene script's whole run in this window: its steps reach the core and the panels as the user's
    // do, and the core goes with it.
    #[cfg(feature = "test-hooks")]
    #[test]
    fn a_script_plays_in_the_window() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "mine", "work", "ui.Button.new('go').label('Go').on_click(() => deckhand.command({ type: 'mark_all_read' }))");
        let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), WINDOW_MIN);
        let (window, core) = UnixStream::pair().unwrap();
        let mut only = Some(link_over(window));
        let core = std::thread::spawn(move || {
            let core = link_over(core).transport;
            let say = |message: Value| core.send_json(&message.to_string()).unwrap();
            say(json!({"type": "view.full", "rev": 1, "views": {"status": {"left_open": false}}}));
            let mut asked = Vec::new();
            loop {
                let frame = core.recv_timeout(Duration::from_secs(60)).unwrap().expect("the script goes on");
                let message: Value = serde_json::from_slice(&frame.payload).unwrap();
                if message["type"] != "command" {
                    continue;
                }
                let command = &message["command"];
                let result = match command["type"].as_str().unwrap() {
                    "get_state" => json!({"ok": true, "data": {"current_session": 4, "asked": asked.len()}}),
                    "rescan" => json!({"ok": true, "pending": true}),
                    "quit" if command.get("confirm").is_none() => json!({"ok": false, "error": "confirm", "needs_confirmation": {"token": "t", "summary": "Quit?"}}),
                    _ => json!({"ok": true}),
                };
                if command["confirm"] == "t" {
                    // as serve.odin's platform.quit: the window is told before the command is answered
                    say(serde_json::from_str(QUIT).unwrap());
                    std::thread::sleep(Duration::from_millis(100));
                }
                say(json!({"type": "result", "id": message["id"], "request_id": 7, "result": result}));
                match command["type"].as_str().unwrap() {
                    "get_state" => continue,
                    "rescan" => say(json!({"type": "finished", "request_id": 7, "result": {"ok": true, "created_id": 12}})),
                    _ => {}
                }
                asked.push((command.clone(), message["as"].clone()));
                if command["confirm"] == "t" {
                    return asked;
                }
            }
        });
        let queue = BridgeQueue::new();
        let bridge = spawn_core_bridge(queue.clone(), ScriptedDialer::new(move |_| only.take().ok_or_else(|| dial_error("gone", true)))).unwrap();
        cx.update(|cx| {
            let (queue, app) = (queue.clone(), view.downgrade());
            cx.spawn(async move |cx| follow_bridge(queue, app, cx).await).detach();
        });
        let script = "waitstate 5000 current_session 4\ncommand {\"type\":\"rescan\"}\nassert_result pending true\nassert_finished created_id 12\nassert_node go Go\nassert_no_node stop\nclicknode go\nassert_state asked 2\nquit\n";
        let mut driver = crate::autotest::Driver::new("scene.txt", script);
        let deadline = Instant::now() + Duration::from_secs(60);
        let over = loop {
            let turn = Instant::now();
            assert!(turn < deadline, "the script hangs");
            draw(&mut cx, handle);
            match cx.update(|cx| crate::script_host::tick(&mut driver, handle, &view.downgrade(), &queue, "/data", cx)) {
                // the core is a real thread, and a step's limits are of the test's clock: were that to go on by the
                // turn, ten seconds would be over in two. It goes a tenth as fast as the real one, so what ends
                // a script that hangs is the deadline here
                crate::autotest::Next::Frame | crate::autotest::Next::Turn | crate::autotest::Next::At(_) => cx.advance_clock(turn.elapsed() / 10),
                over => {
                    assert!(turn.elapsed() < crate::script_host::CORE_WAIT, "the quit waited {:?} for a core that was gone", turn.elapsed());
                    break over;
                }
            }
        };
        assert_eq!(over, crate::autotest::Next::Quit { status: 0, keep_core: false });
        let script = json!({"kind": "script"});
        let asked = core.join().unwrap();
        assert_eq!(
            asked,
            [(json!({"type": "rescan"}), script), (json!({"type": "mark_all_read"}), Value::Null), (json!({"type": "quit"}), Value::Null), (json!({"type": "quit", "confirm": "t"}), Value::Null),]
        );
        queue.close();
        ends(bridge);
    }

    // A field's menu is macOS's own: it would stand on the user's screen until they end it, and the scene with it.
    #[test]
    fn a_script_opens_no_menu_of_the_systems() {
        let mut desk = Desk::with_panels(json!([[7, "shell_tab", {}]]), "{}");
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev + 1, "views": {"navigation": {"left_tab": "sessions", "focus_widget": "palette"}}}).to_string()]);
        desk.settle();
        for (step, status) in [("clicknode overlay-0/input-state", 0), ("rclicknode overlay-0/input-state", 1)] {
            let mut driver = crate::autotest::Driver::new("scene.txt", &format!("{step}\nquit_window\n"));
            let (handle, view, queue) = (desk.handle, desk.view.downgrade(), BridgeQueue::new());
            let over = (0..200).find_map(|_| match desk.cx.update(|cx| crate::script_host::tick(&mut driver, handle, &view, &queue, "/data", cx)) {
                crate::autotest::Next::Quit { status, .. } => Some(status),
                _ => {
                    desk.cx.advance_clock(Duration::from_millis(100));
                    None
                }
            });
            assert_eq!(over, Some(status), "{step}");
        }
    }

    // Nothing goes on, nothing is drawn: 0 % CPU. What draws the window on a timer is found. (All of it here:
    // a test's GPUI draws a changed view at once, and the frames of its app do not count that one.)
    #[test]
    fn an_idle_window_draws_nothing() {
        for (every, status) in [(None, 0), (Some(1500), 1)] {
            let mut desk = Desk::new(json!([[7, "shell_tab", {}]]));
            desk.settle();
            if let Some(ms) = every {
                let handle = desk.handle;
                desk.cx.update(|cx| {
                    cx.spawn(async move |cx| {
                        loop {
                            cx.background_executor().timer(Duration::from_millis(ms)).await;
                            handle.update(cx, |_, window, _| window.refresh()).unwrap();
                        }
                    })
                    .detach()
                });
            }
            let mut driver = crate::autotest::Driver::new("scene.txt", "idle 2000\nquit_window\n");
            let (handle, view, queue) = (desk.handle, desk.view.downgrade(), BridgeQueue::new());
            let over = (0..2000).find_map(|_| match desk.cx.update(|cx| crate::script_host::tick(&mut driver, handle, &view, &queue, "/data", cx)) {
                crate::autotest::Next::Quit { status, .. } => Some(status),
                _ => {
                    desk.cx.advance_clock(Duration::from_millis(16));
                    desk.cx.run_until_parked();
                    None
                }
            });
            assert_eq!(over, Some(status), "drawn every {every:?} ms");
        }
    }

    // A long command's end has the core's number for it, not ours: the panel that asked hears it.
    #[test]
    fn a_pending_commands_end_finds_its_way() {
        let (mut cx, _, view) = open_app(Launch::None);
        let link = AppLink::connect(&mut cx, &view);
        cx.update(|cx| view.update(cx, |v, cx| v.command(&json!({"type": "rescan"}), After::Nothing, cx)));
        let id = link.sent().iter().find(|m| m["type"] == "command").unwrap()["id"].clone();
        hear(&mut cx, &view, &[&json!({"type": "result", "id": id, "request_id": 77, "result": {"ok": true, "pending": true}}).to_string()]);
        cx.read_entity(&view, |v, _| assert_eq!((v.asked.len(), v.running.len()), (1, 1)));
        hear(&mut cx, &view, &[r#"{"type":"finished","request_id":77,"result":{"ok":false,"error":"no"}}"#]);
        cx.read_entity(&view, |v, _| assert_eq!((v.asked.len(), v.running.len()), (0, 0)));
    }

    // The core as it is: `finished` has its number and no id of ours. One hunk is staged, and then the next.
    #[test]
    fn a_surfaces_pending_command_ends_too() {
        let repo = crate::git::tests::Repo::new();
        let lines = |a: &str, b: &str| format!("{a}\n{}{b}\n", (1..=20).map(|n| format!("{n}\n")).collect::<String>());
        repo.write("a.rs", lines("one", "two"));
        repo.commit();
        repo.write("a.rs", lines("ONE", "TWO"));
        let mut desk = Desk::new(json!([[9, "changes_tab", {"root": repo.path("")}]]));
        let diff = repo.git(&["diff", "--", "a.rs"]);
        let diff = &diff[diff.find("\n@@ ").unwrap() + 1..];
        desk.rev += 1;
        let changes = json!({"selected": 9, "root": repo.path(""), "files": [{"path": "a.rs", "scope": "uncommitted", "status": "M", "selected": true, "diff_loading": false, "diff": diff}]});
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "view.delta", "rev": desk.rev, "views": {"files": {"changes": changes}}}).to_string()]);
        desk.settle();
        let surfaces = desk.surfaces.clone();
        let view = desk.cx.update(|cx| surfaces.update(cx, |s, cx| s.mount_diff(9, cx)));
        for hunk in [0, 1] {
            desk.cx
                .update_window(desk.handle, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.go_to_hunk(hunk, cx);
                        v.act(0, window, cx);
                    })
                })
                .unwrap();
        }
        let asked = |desk: &mut Desk| {
            let deadline = Instant::now() + Duration::from_secs(60);
            loop {
                draw(&mut desk.cx, desk.handle);
                if let Some(m) = desk.link.sent().into_iter().find(|m| m["command"]["type"] == "changes_stage_hunk") {
                    return m;
                }
                assert!(Instant::now() < deadline, "the next hunk never goes");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let first = asked(&mut desk);
        hear(&mut desk.cx, &desk.view, &[&json!({"type": "result", "id": first["id"], "request_id": 41, "result": {"ok": true, "pending": true}}).to_string()]);
        repo.stage("a.rs", &lines("ONE", "two")); // (as the core does it)
        hear(&mut desk.cx, &desk.view, &[r#"{"type":"finished","request_id":41,"result":{"ok":true}}"#]);
        assert_ne!(asked(&mut desk)["command"]["hunk"], first["command"]["hunk"]);
    }

    #[test]
    fn a_lost_core_is_said_once() {
        let (mut cx, handle, view) = open_app(Launch::None);
        let _link = AppLink::connect(&mut cx, &view);
        for lost in ["first try", "second try"] {
            cx.update(|cx| view.update(cx, |v, cx| v.on_reconnecting(lost.into(), cx)));
        }
        let toasts = |cx: &mut HeadlessAppContext| cx.update_window(handle, |_, window, cx| gpui_kit::component::WindowExt::notifications(window, cx).len()).unwrap();
        assert_eq!(toasts(&mut cx), 1, "not for every try");
        cx.update(|cx| view.update(cx, |v, cx| v.on_disconnected("given up".into(), cx)));
        assert_eq!(toasts(&mut cx), 2);
    }

    // ---- shot ----

    fn shot(args: ShotArgs, user: Option<&Path>) -> anyhow::Result<image::RgbaImage> {
        let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: user.map(Path::to_owned), watch: Watch::Nothing };
        draw_shot(&args, shell, |_, _| {}).map(|(image, _)| image)
    }

    // The look a shot is asked for goes over the core's.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_shots_look_is_what_its_panels_are_told() {
        let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: None, watch: Watch::Nothing };
        let args = ShotArgs { theme: Some("warm"), dark: Some(false), ..Default::default() };
        draw_shot(&args, shell, |cx, app| {
            hear(cx, app, &[r#"{"type":"view.full","rev":4,"views":{"settings":{"theme":"ghostty","appearance":"dark","term_text_pt":14}}}"#]);
        })
        .map(|(_, snap)| assert_eq!((snap.theme.as_str(), snap.rev), ("warm", 4)))
        .unwrap();
    }

    // The real text and pixels, with no core, no network and no window on the screen.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_panel_is_drawn_offline() {
        let user = tempfile::tempdir().unwrap();
        super::tests::fixture_panel(user.path(), "kit_gallery", "kit_gallery", "ui.Panel.new().child(ui.Button.new('go').label('Deckhand').variant('primary'))");
        let args = |dark, theme| ShotArgs { panel: Some("kit_gallery".into()), theme: Some(theme), dark: Some(dark), ..Default::default() };
        let dark = shot(args(true, "deckhand"), Some(user.path())).unwrap();
        // (two pixels to the point)
        assert_eq!((dark.width() * PANEL_SHOT_SIZE.1, dark.width() % PANEL_SHOT_SIZE.0), (dark.height() * PANEL_SHOT_SIZE.0, 0), "{}x{}", dark.width(), dark.height());
        let colors = |image: &image::RgbaImage| image.pixels().map(|p| p.0).collect::<HashSet<_>>().len();
        assert!(colors(&dark) > 16, "text and a button are drawn: {} colors", colors(&dark));
        let light = |image: &image::RgbaImage| image.pixels().map(|p| u64::from(p.0[0]) + u64::from(p.0[1]) + u64::from(p.0[2])).sum::<u64>() / u64::from(image.width() * image.height());
        assert!(light(&dark) < 384 && light(&shot(args(false, "deckhand"), Some(user.path())).unwrap()) > 384);
        assert_ne!(dark, shot(args(true, "warm"), Some(user.path())).unwrap(), "another theme");
        let small = shot(ShotArgs { size: Some((400, 320)), ..args(true, "deckhand") }, Some(user.path())).unwrap();
        assert_eq!(small.width() * 320, small.height() * 400);

        let out = user.path().join("shots/gallery.png");
        save_shot(&dark, &out).unwrap();
        assert_eq!(image::open(&out).unwrap().into_rgba8(), dark);

        assert!(shot(ShotArgs { panel: Some("nothing".into()), ..Default::default() }, Some(user.path())).unwrap_err().to_string().contains("no panel nothing"));
        super::tests::fixture_panel(user.path(), "kit_gallery", "kit_gallery", "nothing.here");
        assert!(shot(args(true, "deckhand"), Some(user.path())).is_err(), "a panel that throws is no picture of it");
    }

    // A page that covers the window is closed until something opens it: a shot of it does.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_shot_opens_the_page_it_is_of() {
        let of = |panel: &str| shot(ShotArgs { panel: Some(panel.into()), ..Default::default() }, None).unwrap();
        let closed = of("work"); // always there
        for panel in ["settings", "jobs", "atlas", "mods", "ide", "dry_dock"] {
            assert!(of(panel) != closed, "{panel} is not on its shot");
        }
    }

    /// A core's control socket that answers one caller; what it was asked.
    fn control_socket(name: &str) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        let path = format!("/tmp/dh-{name}-{}.sock", std::process::id());
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let core = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut asked = Vec::new();
            for line in BufReader::new(sock.try_clone().unwrap()).lines() {
                let v: Value = serde_json::from_str(&line.unwrap()).unwrap();
                let data = if v["type"] == "hello" { json!({}) } else { state_json() };
                writeln!(sock, "{}", json!({"id": v["id"], "result": {"ok": true, "data": data}})).unwrap();
                asked.push(v);
            }
            asked
        });
        (path, core)
    }

    // ...and keeps the counts it read, which are in no view.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_shots_look_leaves_get_states_counts() {
        let (path, core) = control_socket("look");
        let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: None, watch: Watch::Nothing };
        let args = ShotArgs { theme: Some("warm"), dark: Some(false), ..Default::default() };
        let look = Rc::new(RefCell::new(None));
        let seen = look.clone();
        let (_, snap) = draw_shot(&args, shell, |cx, app| {
            populate_shot(cx, app, false, Some((path.clone(), "tok".into())), || panic!("a shot dialled the window's link"));
            cx.update(|cx| cx.observe_global::<ActiveTheme>(move |cx| drop(seen.replace(Some((cx.global::<ActiveTheme>().theme.name.to_string(), cx.global::<ActiveTheme>().appearance))))).detach());
        })
        .unwrap();
        core.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((snap.rev, snap.workspace_count, snap.session_count, snap.open_session_count), (41, 2, 2, 2));
        assert_eq!((snap.workspace_names, snap.left_open), (vec!["Desk".to_string(), "demo".into()], false));
        assert_eq!(snap.theme, "warm");
        assert_eq!(look.take(), Some(("warm".to_string(), ThemeAppearance::Light)));
    }

    // The default shot says a control hello and get_state, never the framed hello that makes the
    // core let its window go, and never dials core.sock.
    #[test]
    fn a_shot_never_takes_the_windows_link() {
        let (path, core) = control_socket("shot");
        let (mut cx, _, view) = open_app(Launch::None);
        populate_shot(&mut cx, &view, false, Some((path.clone(), "tok".into())), || panic!("a shot dialled the window's link"));
        let asked = core.join().unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(asked.len(), 2);
        assert_eq!((&asked[0]["type"], &asked[0]["token"], asked[0].get("framed")), (&json!("hello"), &json!("tok"), None));
        assert_eq!(asked[1]["command"]["type"], "get_state");
        cx.read_entity(&view, |v, _| {
            assert_eq!((v.snapshot.workspace_count, v.snapshot.session_count), (2, 2));
            assert_eq!(v.connection, ConnectionState::Detached("read over the control socket".into()));
        });

        // no control socket named, or one nobody answers on: drawn all the same, nothing dialled
        for target in [None, Some((path, "tok".to_string()))] {
            let (mut cx, _, view) = open_app(Launch::None);
            populate_shot(&mut cx, &view, false, target, || panic!("a shot dialled the window's link"));
            cx.read_entity(&view, |v, _| assert!(matches!(v.connection, ConnectionState::Detached(_)) && v.snapshot == CoreSnapshot::default()));
        }
    }

    #[test]
    fn shot_attach_reads_the_view_stream() {
        let (mut cx, _, view) = open_app(Launch::None);
        let (link, _core) = core_that_said(&[r#"{"type":"view.full","rev":8,"views":{"sessions":{"count":4}}}"#]);
        populate_shot(&mut cx, &view, true, None, || Ok(link));
        cx.read_entity(&view, |v, _| assert_eq!((v.snapshot.rev, v.snapshot.fulls, v.snapshot.session_count), (8, 1, 4)));
    }

    // ---- Inspect UI ----

    /// A window with one panel: a button "go" that sends a command and a field, over which Inspect UI works.
    struct Inspecting {
        cx: HeadlessAppContext,
        handle: AnyWindowHandle,
        view: Entity<DeckhandApp>,
        link: AppLink,
        rev: u64,
        /// What the user said in comment 31.
        comment: &'static str,
        _dirs: [tempfile::TempDir; 2],
    }

    impl Inspecting {
        fn new() -> Self {
            let init = "this.modal = ui.OverlayState.new('modal'); this.name = ui.InputState.new('Name', 'hunter2');";
            let body = "ui.Panel.new().child(ui.Button.new('go').label('Go').w_full().h(80).on_click(() => deckhand.command({ type: 'mark_all_read' }))).child(ui.Button.new('open').label('Open').w_full().h(60).on_click((_, cx) => { this.modal.open(); cx.notify(); })).child(ui.Input.new(this.name).label('Name')).child(ui.FormModal.new(this.modal, 'New job').child(ui.Text.new('In it')))";
            Self::with(init, body)
        }

        fn with(init: &str, body: &str) -> Self {
            let user = tempfile::tempdir().unwrap();
            super::tests::fixture_view(user.path(), "work", "work", init, body);
            std::fs::create_dir(user.path().join("layouts")).unwrap();
            std::fs::write(user.path().join("layouts/main.json"), r#"{"name":"main","root":{"slot":"work"}}"#).unwrap();
            let (mut cx, handle, view) = open_app_with(Launch::None, Some(user.path()), (900., 600.));
            let (_, dir) = with_surfaces(&mut cx, handle, &view);
            cx.update(|cx| view.update(cx, |v, cx| v.start_menus(cx)));
            cx.update_window(handle, |_, window, _| window.activate_window()).unwrap();
            let link = AppLink::connect(&mut cx, &view);
            let mut this = Self { cx, handle, view, link, rev: 0, comment: "wider", _dirs: [user, dir] };
            this.sessions(
                5,
                &[
                    json!({ "id": 5, "title": "Fix it", "comments": 2 }),
                    json!({ "id": 6, "title": "Other" }),
                    json!({ "id": 7, "title": "Files", "agent": "files" }),
                    json!({ "id": 8, "title": "Far", "machine": 3 }),
                ],
            );
            this
        }

        /// The core has these sessions now, and `current` is on screen. Session 5 has two comments that wait.
        fn sessions(&mut self, current: u64, open: &[Value]) {
            self.rev += 1;
            let comments =
                json!([{ "id": 31, "what": "deckhand.work", "text": self.comment }, { "id": 32, "what": "a button", "text": "red" }, { "id": 33, "what": "old", "text": "old", "resolved": true }]);
            let rows: Vec<Value> =
                open.iter().map(|s| json!({ "id": s["id"], "machine": s["machine"].as_u64().unwrap_or(0), "comments": if s["id"] == 5 { comments.clone() } else { json!([]) } })).collect();
            let state = json!({ "sessions": { "open_sessions": rows, "current_session": current }, "tabs:5": [{ "id": 50, "agent": "working", "kind": { "pi_tab": {} } }], "tabs:6": [{ "id": 60, "agent": "idle", "question": true, "kind": { "pi_tab": {} } }] });
            let views = json!({
                "sessions": { "current": current, "open": open },
                "tabs": { "items": [{ "id": 50, "session": 5, "kind": "browser", "title": "site.example/reset?token=secret" }] },
                "workspaces": { "machines": [{ "no": 3, "name": "studio" }], "items": [{ "id": 11, "name": "deckhand", "machine": 0, "missing": false }, { "id": 12, "name": "gone", "machine": 0, "missing": true }, { "id": 13, "name": "theirs", "machine": 3 }] },
                "settings": { "last_harness": "claude", "harnesses": [{ "id": "claude", "installed": true }, { "id": "pi", "installed": true }] },
            });
            hear(&mut self.cx, &self.view, &[&json!({ "type": "state.full", "state": state }).to_string(), &json!({ "type": "view.full", "rev": self.rev, "views": views }).to_string()]);
            self.sent();
        }

        /// The commands sent since the last call, by a window that is drawn.
        fn sent(&mut self) -> Vec<Value> {
            let messages = self.messages();
            commands(&messages)
        }

        fn messages(&mut self) -> Vec<Value> {
            for _ in 0..2 {
                draw(&mut self.cx, self.handle);
            }
            self.link.sent()
        }

        fn run(&mut self, action: &str) {
            let action = deckhand_kit::action(action).unwrap();
            self.cx.update(|cx| self.view.update(cx, |v, cx| v.run_action(action, None, cx)));
            draw(&mut self.cx, self.handle);
        }

        fn inspect<R>(&self, f: impl FnOnce(&InspectUi, &App) -> R) -> R {
            let inspect = self.cx.read_entity(&self.view, |v, _| v.inspect.clone());
            self.cx.read_entity(&inspect, f)
        }

        fn said(&self) -> (String, &'static str, u64) {
            let (mode, open, session, _) = self.inspect(|i, cx| i.said(cx));
            (mode, open, session)
        }

        fn status(&self) -> &'static str {
            self.inspect(|i, cx| i.said(cx).3)
        }

        fn event(&mut self, event: gpui_kit::PlatformInput) {
            self.cx.update_window(self.handle, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
            draw(&mut self.cx, self.handle);
        }

        fn moved(&mut self, x: f32, y: f32, pressed: bool, alt: bool) {
            let modifiers = gpui_kit::Modifiers { alt, ..Default::default() };
            self.event(MouseMoveEvent { position: gpui_kit::point(px(x), px(y)), pressed_button: pressed.then_some(MouseButton::Left), modifiers }.to_platform_input());
        }

        fn down(&mut self, x: f32, y: f32, alt: bool) {
            let modifiers = gpui_kit::Modifiers { alt, ..Default::default() };
            self.event(MouseDownEvent { button: MouseButton::Left, position: gpui_kit::point(px(x), px(y)), modifiers, click_count: 1, ..Default::default() }.to_platform_input());
        }

        fn up(&mut self, x: f32, y: f32, alt: bool) {
            let modifiers = gpui_kit::Modifiers { alt, ..Default::default() };
            self.event(MouseUpEvent { button: MouseButton::Left, position: gpui_kit::point(px(x), px(y)), modifiers, click_count: 1 }.to_platform_input());
        }

        fn drag(&mut self, from: (f32, f32), to: (f32, f32), alt: bool) {
            self.moved(from.0, from.1, false, alt);
            self.down(from.0, from.1, alt);
            self.moved(to.0, to.1, true, alt);
            self.up(to.0, to.1, alt);
        }

        fn click(&mut self, x: f32, y: f32) {
            self.drag((x, y), (x, y), false);
        }

        /// Whether the toolbar or what is open beside it has the control now.
        fn has(&mut self, control: &str) -> Option<Bounds<Pixels>> {
            self.cx.update_window(self.handle, |_, window, _| window.refresh()).unwrap();
            draw(&mut self.cx, self.handle);
            self.inspect(|i, _| i.place_of(control))
        }

        fn press(&mut self, control: &str) {
            let at = self.has(control).unwrap_or_else(|| panic!("no control {control}")).center();
            self.click(at.x.into(), at.y.into());
        }

        fn key(&mut self, keys: &'static str) {
            let key = gpui_kit::Keystroke::parse(keys).unwrap();
            self.cx.update_window(self.handle, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
            draw(&mut self.cx, self.handle);
        }

        fn keys(&mut self, text: &'static str) {
            text.char_indices().for_each(|(at, c)| self.key(&text[at..at + c.len_utf8()]));
        }

        /// The core's answer to the one command that waits for it.
        fn answer(&mut self, result: Value) -> Value {
            let asked = self.messages().into_iter().find(|m| m["type"] == "command").expect("a command");
            hear(&mut self.cx, &self.view, &[&json!({ "type": "result", "id": asked["id"], "result": result }).to_string()]);
            draw(&mut self.cx, self.handle);
            asked["command"].clone()
        }

        fn is_open(&self) -> bool {
            self.cx.read_entity(&self.view, |v, cx| v.inspect_open(cx))
        }
    }

    #[test]
    fn inspect_ui_is_not_the_gallery() {
        let mut desk = Inspecting::new();
        let open = |desk: &Inspecting| desk.cx.read_entity(&desk.view, |v, cx| (v.inspect_open(cx), v.gallery_open(cx)));
        assert_eq!(open(&desk), (false, false));
        desk.click(450., 14.);
        assert_eq!(desk.sent(), [json!({ "type": "mark_all_read" })]);
        desk.run("inspect_ui");
        assert_eq!(open(&desk), (true, false));
        desk.run("edit_ui");
        assert_eq!(open(&desk), (true, true));
        desk.run("inspect_ui");
        assert_eq!(open(&desk), (false, true));
        desk.run("edit_ui");
        assert_eq!(open(&desk), (false, false));
        desk.key("alt-cmd-u");
        assert_eq!(open(&desk), (true, false), "by its key");
        desk.press("done");
        assert_eq!(open(&desk), (false, false));
    }

    #[test]
    fn navigate_leaves_the_window_as_it_is() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        assert_eq!(desk.said(), ("Navigate".into(), "", 5));
        desk.click(450., 14.);
        assert_eq!(desk.sent(), [json!({ "type": "mark_all_read" })]);
        assert_eq!(desk.inspect(|i, _| i.hovered()), None);

        // Option picks for as long as it is held
        desk.moved(450., 14., false, false);
        let option = |alt: bool| gpui_kit::ModifiersChangedEvent { modifiers: gpui_kit::Modifiers { alt, ..Default::default() }, capslock: Default::default() }.to_platform_input();
        desk.event(option(true));
        assert_eq!(desk.inspect(|i, _| i.hovered()).as_deref(), Some("panel/go"));
        desk.event(option(false));
        assert_eq!(desk.inspect(|i, _| i.hovered()), None);
        desk.drag((450., 14.), (452., 15.), true);
        assert_eq!((desk.sent(), desk.said().1), (vec![], "draft"));
        desk.key("escape");
        desk.drag((100., 20.), (200., 60.), true);
        assert_eq!(desk.said(), ("Navigate".into(), "draft", 5));
        desk.keys("x");
        desk.key("enter");
        assert_eq!(desk.sent()[0]["props"], "region=100,20,100,40");
    }

    // The control under the pick is not pressed, and the draft is there until the core has it.
    #[test]
    fn annotate_picks_without_pressing_and_sends_the_comment() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("Annotate");
        desk.moved(450., 14., false, false);
        assert_eq!(desk.inspect(|i, _| i.hovered()).as_deref(), Some("panel/go"));
        desk.click(450., 14.);
        assert_eq!((desk.sent(), desk.said()), (vec![], ("Annotate".into(), "draft", 5)));
        desk.key("enter");
        assert_eq!(desk.sent(), [] as [Value; 0], "there is nothing to say yet");
        desk.keys("bigger");
        desk.key("enter");
        let want = json!({
            "type": "inspect_comment", "session": 5, "component": "deckhand.work", "provider": "user:work", "file": "user/panels/work/main.js", "path": "panel/go", "role": "button", "label": "Go",
            "visible": "Go", "props": "disabled=false selected=false", "client": "native", "width": 900, "height": 600, "text": "bigger",
        });
        desk.key("escape"); // too late: it is on its way
        assert_eq!(desk.said().1, "draft");
        assert_eq!(desk.answer(json!({ "ok": false, "error": "too many comments" })), want);
        assert_eq!(desk.said().1, "draft", "it can be tried again");
        desk.press("save");
        assert_eq!(desk.answer(json!({ "ok": true, "created_id": 40 })), want);
        assert_eq!(desk.said(), ("Annotate".into(), "", 5), "ready for the next");

        // what a field holds is the user's
        desk.click(450., 155.);
        desk.keys("x");
        desk.key("enter");
        let sent = desk.sent();
        assert_eq!((&sent[0]["role"], &sent[0]["label"], &sent[0]["visible"]), (&json!("input"), &json!("Name"), &json!("")));
        assert!(!sent[0].to_string().contains("hunter2"));

        // the link goes: no answer comes, and the draft stays
        desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.link_lost(cx)));
        draw(&mut desk.cx, desk.handle);
        assert_eq!(desk.said().1, "draft");
        desk.press("cancel");
        assert_eq!(desk.said().1, "");
    }

    #[test]
    fn a_region_is_its_place_and_no_picture() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("Region");
        desk.drag((300., 30.), (302., 200.), false);
        assert_eq!(desk.said().1, "", "too thin to be one");
        // back to front, and over the edge
        desk.drag((200., 70.), (-20., 10.), false);
        assert_eq!(desk.said(), ("Region".into(), "draft", 5));
        desk.keys("why");
        desk.key("enter");
        let messages = desk.messages();
        assert_eq!(messages.len(), 1, "{messages:?}");
        let sent = &messages[0]["command"];
        assert_eq!((&sent["props"], &sent["label"], &sent["visible"], &sent["path"]), (&json!("region=0,10,200,60"), &json!("Region"), &json!(""), &json!("panel/go")));
    }

    #[test]
    fn the_queue_is_edited_and_sent() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        assert_eq!(desk.status(), "Working");
        desk.press("review");
        assert!(desk.has("edit 31").is_some() && desk.has("edit 32").is_some() && desk.has("edit 33").is_none(), "what is resolved is done with");
        desk.press("delete 32");
        assert_eq!(desk.sent(), [json!({ "type": "comment_delete", "comment_id": 32 })]);
        assert_eq!(desk.said().1, "review");
        desk.press("edit 31");
        desk.keys("!");
        desk.key("enter");
        assert_eq!(desk.answer(json!({ "ok": true })), json!({ "type": "comment_edit", "comment_id": 31, "text": "wider!" }));
        assert_eq!(desk.said().1, "");
        desk.press("send");
        assert_eq!(desk.sent(), [json!({ "type": "comments_send_now", "session": 5 })]);

        let choose = |desk: &mut Inspecting, control: &str| {
            desk.press("session");
            desk.press(control);
        };
        choose(&mut desk, "to 6");
        assert_eq!(desk.status(), "Needs you");
        desk.press("send");
        assert_eq!(desk.sent(), [] as [Value; 0], "it has none");
        choose(&mut desk, "to 8");
        desk.press("review");
        assert_eq!(desk.said(), ("Navigate".into(), "", 8), "that queue is on the other machine");
        desk.press("send");
        assert_eq!(desk.sent(), [json!({ "type": "comments_send_now", "session": 8 })]);
    }

    #[test]
    fn the_chosen_session_stays_whatever_is_on_screen() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("session");
        assert!(desk.has("to 7").is_none() && desk.has("new 12").is_none() && desk.has("new 13").is_none());
        desk.press("to 6");
        let other = json!({ "id": 6, "title": "Other" });
        desk.sessions(5, &[json!({ "id": 5 }), other.clone()]);
        assert_eq!(desk.said().2, 6);
        desk.run("inspect_ui");
        desk.run("inspect_ui");
        assert_eq!(desk.said(), ("Navigate".into(), "", 6), "remembered");

        // it closed: a comment asks where to
        desk.sessions(5, &[json!({ "id": 5 })]);
        assert_eq!(desk.status(), "Not linked");
        desk.press("Annotate");
        desk.click(450., 14.);
        desk.keys("a");
        desk.key("enter");
        assert_eq!((desk.sent(), desk.said().1), (vec![], "choose"));

        desk.press("new 11");
        let asked = desk.messages().into_iter().find(|m| m["type"] == "command").unwrap();
        assert_eq!(asked["command"], json!({ "type": "new_claude_session", "project_id": 11, "harness": "claude" }));
        hear(&mut desk.cx, &desk.view, &[&json!({ "type": "result", "id": asked["id"], "request_id": 9, "result": { "ok": true, "pending": true } }).to_string()]);
        draw(&mut desk.cx, desk.handle);
        assert_eq!(desk.said().1, "choose", "it starts");
        hear(&mut desk.cx, &desk.view, &[&json!({ "type": "finished", "request_id": 9, "result": { "ok": true, "created_id": 77 } }).to_string()]);
        desk.sessions(77, &[json!({ "id": 5 }), json!({ "id": 77, "title": "New" })]);
        assert_eq!(desk.said(), ("Annotate".into(), "draft", 77), "back to the draft");
        desk.key("b");
        desk.key("enter");
        let sent = desk.answer(json!({ "ok": true }));
        assert_eq!((&sent["session"], &sent["text"]), (&json!(77), &json!("ab")));

        // more than there is room for: whole rows, in the window
        desk.sessions(5, &(1..=60).map(|id| json!({ "id": id, "title": "One of many" })).collect::<Vec<_>>());
        desk.press("session");
        let (first, last) = (desk.has("to 1").unwrap(), desk.has("to 60").unwrap());
        assert!(first.top() >= px(8.) && first.size.height >= px(24.) && last.top() > px(600.), "{first:?} {last:?}");
        desk.key("escape");

        // with nobody to tell it asks at once
        desk.run("inspect_ui");
        desk.sessions(0, &[]);
        desk.run("inspect_ui");
        assert_eq!(desk.said(), ("Navigate".into(), "choose", 0));
    }

    #[test]
    fn a_closed_session_is_not_replaced_by_another() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("session");
        desk.press("to 6");
        desk.press("done");
        let (five, six) = (json!({ "id": 5, "title": "Fix it", "comments": 2 }), json!({ "id": 6, "title": "Other" }));
        desk.sessions(5, std::slice::from_ref(&five));
        for _ in 0..2 {
            desk.run("inspect_ui");
            assert_eq!(desk.said(), ("Navigate".into(), "choose", 0), "5 is on screen, but was not chosen");
            desk.run("inspect_ui");
        }
        desk.sessions(5, &[five, six]);
        desk.run("inspect_ui");
        assert_eq!(desk.said(), ("Navigate".into(), "", 6));
    }

    // Another core's sessions and comments have the same numbers.
    #[test]
    fn nothing_meant_for_one_core_goes_to_another() {
        let core = |core_id: &str| CoreInfo { core_id: core_id.into(), peer_pid: 70, ..Default::default() };
        let mut desk = Inspecting::new();
        let reconnect = |desk: &mut Inspecting, core_id: &str| {
            desk.cx.update(|cx| desk.view.update(cx, |v, cx| v.on_reconnecting("lost".into(), cx)));
            desk.link = AppLink::connect_to(core(core_id), &mut desk.cx, &desk.view);
            draw(&mut desk.cx, desk.handle);
        };
        let connect = |desk: &mut Inspecting, core_id: &str| {
            reconnect(desk, core_id);
            desk.sessions(5, &[json!({ "id": 5, "comments": 2 }), json!({ "id": 6 })]);
        };
        connect(&mut desk, "a");
        desk.run("inspect_ui");
        desk.press("session");
        desk.press("to 6");
        desk.press("Annotate");
        desk.click(450., 14.);
        desk.keys("a");
        connect(&mut desk, "a");
        assert_eq!(desk.said(), ("Annotate".into(), "draft", 6), "the same one is back");
        reconnect(&mut desk, "b");
        assert_eq!(desk.said(), ("Annotate".into(), "choose", 0));
        assert!(desk.has("to 5").is_none() && desk.has("to 6").is_none(), "stale sessions from the previous core are hidden until view.full arrives");
        desk.sessions(5, &[json!({ "id": 5, "comments": 2 }), json!({ "id": 6 })]);
        assert!(desk.has("to 5").is_some(), "once view.full lands, the new core's sessions appear");
        desk.key("escape");
        assert_eq!(desk.said().1, "", "the draft is gone");

        // a comment of the last core that is being edited, by its number
        desk.press("session");
        desk.press("to 5");
        desk.press("review");
        desk.press("edit 31");
        assert_eq!(desk.said().1, "draft");
        connect(&mut desk, "c");
        desk.key("escape");
        assert_eq!((desk.said().1, desk.said().2, desk.sent()), ("", 0, vec![]));

        // and what was chosen is forgotten while it is shut, too
        desk.press("session");
        desk.press("to 6");
        desk.press("done");
        connect(&mut desk, "d");
        desk.run("inspect_ui");
        assert_eq!(desk.said(), ("Navigate".into(), "", 5), "the one on screen, as at first");
    }

    // A menu closes at a press outside it and when the keyboard leaves it: the toolbar is and does neither.
    #[test]
    fn the_toolbar_closes_no_open_dropdown() {
        let init = "this.pick = ui.SelectState.new(['a', 'b', 'c'], ['First', 'Second', 'Third'], 'a');";
        let mut desk = Inspecting::with(init, "ui.Panel.new().child(ui.Select.new(this.pick).label('Pick').w(200)).child(ui.Button.new('under').label('Under').w_full().h(200))");
        desk.run("inspect_ui");
        let is_open = |desk: &Inspecting| desk.cx.read_entity(&desk.view, |v, cx| v.shell.read(cx).select_open(cx));
        desk.click(60., 14.);
        assert!(is_open(&desk));
        for control in ["Annotate", "Navigate", "Region", "session", "to 6", "review", "review", "collapse", "expand"] {
            desk.press(control);
            assert!(is_open(&desk), "{control}");
        }
        let bar = desk.inspect(|i, _| i.bar());
        desk.drag((f32::from(bar.left()) + 10., f32::from(bar.top()) + 16.), (700., 400.), false);
        assert!(desk.inspect(|i, _| i.bar()) != bar && is_open(&desk), "it was moved");
        let bar = desk.inspect(|i, _| i.bar());
        desk.click(f32::from(bar.right()) - 2., f32::from(bar.top()) + 2.);
        assert!(is_open(&desk), "beside its controls");

        // the comment is on the list, though the list closes when the comment takes the keyboard
        desk.press("Annotate");
        desk.moved(60., 60., false, false);
        assert_eq!(desk.inspect(|i, _| i.hovered()).as_deref(), Some("panel/select"));
        desk.click(60., 60.);
        desk.keys("a");
        desk.key("enter");
        let sent = desk.answer(json!({ "ok": true }));
        assert_eq!((&sent["path"], &sent["session"], &sent["text"]), (&json!("panel/select"), &json!(6), &json!("a")));
        // what is not the toolbar's does close it
        desk.press("Navigate");
        desk.click(60., 14.);
        assert!(is_open(&desk));
        desk.click(600., 100.);
        assert!(!is_open(&desk));
    }

    // A press that ends elsewhere, or that Escape took back, is none.
    #[test]
    fn a_control_is_pressed_where_the_press_began() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        let at = |desk: &mut Inspecting, control: &str| {
            let at = desk.has(control).unwrap().center();
            (f32::from(at.x), f32::from(at.y))
        };
        let (annotate, region) = (at(&mut desk, "Annotate"), at(&mut desk, "Region"));
        desk.drag(annotate, region, false);
        desk.drag(annotate, (450., 14.), false);
        desk.drag((450., 14.), annotate, false);
        assert_eq!((desk.said().0.as_str(), desk.sent()), ("Navigate", vec![]));
        desk.press("review");
        let edit = at(&mut desk, "edit 31");
        desk.down(edit.0, edit.1, false);
        desk.key("escape");
        desk.up(edit.0, edit.1, false);
        assert_eq!(desk.said().1, "");
        desk.click(annotate.0, annotate.1);
        assert_eq!(desk.said().0, "Annotate");
    }

    #[test]
    fn a_comment_keeps_its_lines() {
        let mut desk = Inspecting::new();
        desk.comment = "line 1\n\tline 2";
        desk.sessions(5, &[json!({ "id": 5, "comments": 2 })]);
        desk.run("inspect_ui");
        desk.press("review");
        desk.press("edit 31");
        desk.key("enter");
        assert_eq!(desk.answer(json!({ "ok": true })), json!({ "type": "comment_edit", "comment_id": 31, "text": "line 1\n\tline 2" }));
        desk.press("review");
        desk.press("edit 31");
        desk.key("shift-enter");
        assert_eq!((desk.said().1, desk.sent()), ("draft", vec![]), "it is another line");
        desk.keys("3");
        desk.key("enter");
        let text = desk.answer(json!({ "ok": true }))["text"].as_str().unwrap().to_string();
        assert!(text.starts_with("line 1\n\tline 2\n") && text.ends_with('3'), "{text:?}");
    }

    #[test]
    fn a_page_is_named_by_its_tabs_number() {
        let mut desk = Inspecting::with(
            "",
            "ui.Panel.new().child(ui.Row.new().id('tab-50').child(ui.Text.new('site.example/reset?token=secret'))).child(deckhand.Surface.new('page', { kind: 'browser', tab: 50 }))",
        );
        desk.run("inspect_ui");
        desk.press("Annotate");
        for (x, y, role, label) in [(450., 300., "browser", "#50"), (20., 8., "text", "")] {
            desk.click(x, y);
            desk.keys("a");
            desk.key("enter");
            let sent = desk.answer(json!({ "ok": true }));
            assert_eq!((&sent["role"], &sent["label"]), (&json!(role), &json!(label)));
            assert!(!sent.to_string().contains("token"), "{sent}");
        }
    }

    #[test]
    fn the_toolbar_says_that_the_ui_was_loaded_again() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        let user = desk._dirs[0].path().to_owned();
        super::tests::fixture_panel(&user, "work", "work", "ui.Panel.new().child(ui.Text.new('Changed'))");
        reload(&mut desk.cx, desk.handle, &desk.view);
        assert_eq!(desk.status(), "UI reloaded");
        desk.press("send");
        assert_eq!(desk.status(), "Working", "the next change is news again");
    }

    #[test]
    fn escape_goes_one_step_back() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("Region");
        desk.down(300., 30., false);
        desk.moved(400., 90., true, false);
        desk.key("escape");
        desk.up(400., 90., false);
        assert_eq!(desk.said(), ("Region".into(), "", 5), "the drag is off");
        desk.press("review");
        desk.key("escape");
        assert_eq!(desk.said().1, "");
        desk.press("Annotate");
        desk.click(450., 14.);
        desk.press("session");
        assert_eq!(desk.said().1, "choose");
        desk.key("escape");
        assert_eq!(desk.said().1, "draft");
        desk.key("escape");
        assert_eq!((desk.said().1, desk.is_open()), ("", true));

        // the window's own dialog is closed first
        desk.press("Navigate");
        desk.click(450., 94.);
        let dialogs = |desk: &Inspecting| desk.cx.read_entity(&desk.view, |v, cx| v.shell.read(cx).overlays().read(cx).stack().layers().len());
        assert_eq!(dialogs(&desk), 1);
        desk.key("escape");
        assert_eq!((dialogs(&desk), desk.is_open()), (0, true));
        // ...but a pick in it closes nothing, and Escape is then for this
        desk.click(450., 94.);
        desk.press("Annotate");
        desk.click(20., 20.);
        assert_eq!((dialogs(&desk), desk.said().1), (1, "draft"), "its scrim is part of it");
        desk.keys("a");
        desk.key("enter");
        assert_eq!(desk.answer(json!({ "ok": true }))["path"], "panel/form_modal");
        desk.key("escape");
        assert_eq!((dialogs(&desk), desk.is_open()), (1, false));
    }

    // What the core asks is over Inspect UI and gets every input, whatever that was doing.
    #[test]
    fn a_prompt_is_over_inspect_ui() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        desk.press("Region");
        desk.down(300., 30., false);
        let parked = json!({ "id": 4, "token": "t", "summary": "Delete it?", "command": { "type": "delete_project", "project_id": 1 } });
        hear(&mut desk.cx, &desk.view, &[&json!({ "type": "state.delta", "sections": { "confirmations": { "pending_confirmations": [parked] } } }).to_string()]);
        draw(&mut desk.cx, desk.handle);
        draw(&mut desk.cx, desk.handle);
        let layer = layer(&desk.cx, &desk.view);
        let check = |desk: &mut Inspecting| desk.cx.update_window(desk.handle, |_, window, cx| layer.read(cx).check(window)).unwrap();
        assert_eq!(check(&mut desk), Ok(()));
        desk.up(500., 200., false);
        assert_eq!(desk.said(), ("Region".into(), "", 5), "the drag ended with the prompt");
        let bar = desk.inspect(|i, _| i.bar()).center();
        for at in [bar, desk.has("Annotate").unwrap().center()] {
            desk.click(at.x.into(), at.y.into());
        }
        desk.drag((300., 30.), (500., 200.), false);
        assert_eq!(desk.said(), ("Region".into(), "", 5));
        assert_eq!((check(&mut desk), desk.sent()), (Ok(()), vec![]));
        desk.cx.advance_clock(crate::protected::ARM_DELAY);
        desk.key("escape");
        assert!(prompt(&desk.cx, &desk.view).is_none() && desk.is_open(), "Escape was the prompt's");
    }

    #[test]
    fn the_toolbar_is_moved_and_folded() {
        let mut desk = Inspecting::new();
        desk.run("inspect_ui");
        let bar = |desk: &Inspecting| desk.inspect(|i, _| i.bar());
        let first = bar(&desk);
        assert!((first.center().x - px(450.)).abs() <= px(1.) && first.bottom() == px(592.), "{first:?}");
        let grip = |bar: Bounds<Pixels>| (f32::from(bar.left()) + 10., f32::from(bar.top()) + 16.);
        desk.drag(grip(first), (840., 30.), false);
        let corner = bar(&desk);
        assert_eq!((corner.right(), corner.top()), (px(892.), px(8.)), "it goes to the edges near it");
        desk.press("collapse");
        let folded = bar(&desk);
        assert!(folded.size.width < corner.size.width && folded.right() == px(892.) && folded.top() == px(8.), "{folded:?}");
        desk.drag((450., 14.), (450., 14.), true);
        assert_eq!((desk.said().1, desk.sent().len()), ("", 1), "folded, Option is the window's");
        desk.press("expand");
        desk.run("inspect_ui");
        desk.run("inspect_ui");
        assert_eq!(bar(&desk).origin, corner.origin, "it is where it was");
    }
}

//! The window around the shell: what the user does and what the core shows, the protected prompts, the menus, `deckhand shot`
//! and `deckhand check`. Its link is in `app/link.rs`, and what it asks of the core in `app/asked.rs`
//! (docs/plans/gpui-frontend-rewrite.md).

use std::cell::RefCell;
use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::task::{Poll, Waker};
use std::time::{Duration, Instant};

use deckhand_browser::BrowserView;
use deckhand_core_client::args::{AppArgs, ShotArgs};
use deckhand_core_client::env::Env;
use deckhand_editor::blame::{BlameCommit, Blames};
use deckhand_editor::code_editor::is_markdown;
use deckhand_editor::diff_view::DiffView;
use deckhand_editor::settings::EditorSettings;
use deckhand_kit::{ACTIONS, ActionSpec, ActiveTheme, CodeCommand, ThemeAppearance, ThemeRegistry, Toast, Tone};
use deckhand_protocol::command::desk::{TabFocus, ViewFocus};
use deckhand_protocol::command::library::{ProposalApprove, ProposalDismiss};
use deckhand_protocol::command::{Command, CommandName};
use deckhand_protocol::error::ErrorCode;
use deckhand_protocol::id::{ProjectId, RequestId, SessionId, StoreEpoch, TabId};
use deckhand_protocol::settings::{Appearance as Look, Setting};
use deckhand_protocol::text::Line;
use deckhand_protocol::view::{MachineState, Mark, StartState, StartView, Views, ViewsDelta};
use deckhand_shell::{DeckhandAssets, Origin, ResetMarker, Shell, ShellEvent, ShellOptions, Watch};
use deckhand_shown::questions::{Question, Questions, Ticket};
use deckhand_shown::tabs::Key;
use deckhand_shown::{Askers, CoreIs, Moved as Differs, Step};
use deckhand_wire::request::Appearance;
use deckhand_wire::watcher::Moved;
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyWindowHandle, App, AsyncApp, Bounds, Context, Entity, HeadlessAppContext, Keystroke, KeystrokeEvent, Modifiers, SharedString, SystemNotificationResponse, Task, WeakEntity, Window,
    WindowAppearance, WindowBounds, WindowOptions, px, size,
};
use serde_json::{Value, json};

use crate::TEST_HOOKS;
use crate::commands::{self, Now};
use crate::editor_file::{self, EditorFile};
use crate::host::{self, AtlasFolder, Host, Places, ProjectFiles, UserFiles};
use crate::inspect::{InspectEvent, InspectUi};
use crate::menubar::{self, MenuCommand, MenuState};
use crate::os::{self, Machine};
use crate::protected::{Answer, Choice, CoreQuestion, OriginLabel, Prompt, ProtectedEvent, ProtectedHostLayer, QuitNotice};
use crate::recent_tabs::{self, Press, RecentTabs};
use crate::replace::Outcome;
use crate::surfaces::{self, CoreLink, SurfaceKind, Surfaces, SurfacesEvent, SurfacesOptions, Whose};
use crate::watch::FileWatch;

mod asked;
#[cfg(unix)]
mod link;
mod notices;
mod reset;
#[cfg(all(test, unix))]
mod stand_in;
#[cfg(all(test, unix))]
mod tests;

pub(crate) use asked::After;
use asked::{Asked, refused};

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
const SHOT_WAIT: Duration = Duration::from_secs(6);

/// The window's first size, and its least: a prompt that does not fit cannot be approved.
pub(crate) const WINDOW_SIZE: (f32, f32) = (1440.0, 900.0);
const WINDOW_MIN: (f32, f32) = (640.0, 480.0);
/// What is selected is looked for in the project when it is no longer than this.
const SEARCH_WORDS_MAX: usize = 200;
const NO_CORE: &str = "Deckhand is not connected to its background core";
pub(crate) const NOT_YET: &str = "This part of Deckhand can't talk to the new background core yet";
const NOT_TYPED: &str = "Nothing of what you typed or pasted last got to the terminal: it is too much at once, or the program there isn't reading";
/// So many recovered files open at once; the next time, the next ones.
const RECOVERED_MAX: usize = 10;
/// In the data dir once the user knows that the sessions run on.
const QUIT_NOTICE_FILE: &str = "background-core-noticed";

/// What `deckhand shot` and the test log say of the core's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreSnapshot {
    /// How often they came whole.
    pub fulls: u64,
    pub views: usize,
    pub projects: usize,
    pub sessions: usize,
}

impl CoreSnapshot {
    fn of(views: &Views, fulls: u64) -> Self {
        Self { fulls, views: views.there().len(), projects: views.projects.as_ref().map_or(0, |all| all.0.len()), sessions: views.sessions.as_ref().map_or(0, |all| all.0.len()) }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CoreInfo {
    pub version: String,
    pub core_id: String,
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

/// `deckhand [--claude] DIR`: DIR's project, then one new session in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Launch {
    #[default]
    None,
    /// for the next link that comes up
    Add { dir: String, claude: bool },
    /// the project of `dir` is there, in this store of a core's: its session starts once that knows which harnesses are installed
    Start { dir: String, store: StoreEpoch, project: ProjectId, claude: bool },
}

impl Launch {
    fn from_args(args: AppArgs) -> Self {
        let Some(dir) = args.dir else { return Self::None };
        // the core resolves a relative path against its own folder, not this terminal's
        let dir = std::path::absolute(&dir).map_or(dir, |p| p.to_string_lossy().into_owned());
        Self::Add { dir, claude: args.claude }
    }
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
    /// None when no folder is available, as in tests and panel-only shots.
    pub data_dir: Option<PathBuf>,
    /// A shot observes the local reset, but never owns persistence or the retry.
    pub shot: bool,
}

/// What an action does in this window now.
enum Does {
    Command(Command),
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
    Search(Command),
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
    /// The question sheet, not an answer to the agent.
    AnswerItem,
    /// The proposal the Inbox is showing, for protected review.
    Proposal(Command),
    SettingsRefresh,
    /// the tools of the project on screen, a page of Settings
    ProjectTools,
    InspectUi,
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

/// What the window knows of itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Seen {
    /// It has the keyboard.
    pub active: bool,
    /// Hidden, minimised or covered.
    pub hidden: bool,
    pub scale: f32,
    /// The most frames a second its screen shows.
    pub fps: u32,
}

/// The window's state beside what it shows. Its root view, the [`ProtectedHostLayer`] around the
/// [`Shell`], keeps it: they go together.
pub struct DeckhandApp {
    connection: ConnectionState,
    /// The window's one link. None: a picture's window, or a test's
    #[cfg(unix)]
    core: Option<link::Core>,
    snapshot: CoreSnapshot,
    /// what was asked of the core and isn't over
    asked: HashMap<RequestId, Asked>,
    /// whose script asked for each of them, and so whose each question of the core is
    askers: Askers<Origin>,
    questions: Questions,
    notices: Vec<(os::About, Option<String>)>,
    /// a command that ends the core, until the user has said what becomes of the job that is written
    ending: Option<(Command, After, Origin)>,
    /// how often the user went through the search's results
    search_steps: u64,
    /// how often something was asked of git in the IDE panel
    git_asks: u64,
    /// how often a comment's marker on a page was clicked
    comment_asks: u64,
    /// where the file is whose commits are asked for
    placing: Option<(Option<TabId>, Task<()>)>,
    launch: Launch,
    seen: Seen,
    /// What the files' tabs speak until they are moved (W2-I T3): no window connects it.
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
    focused: Option<(TabId, Option<Key>)>,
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
    /// the previous core was offered since the last one that ran, whatever came of it
    offered_previous: bool,
    system_light: bool,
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
    reset: Option<ResetMarker>,
    acknowledged_look: Option<reset::Selection>,
    reset_dirty: bool,
    reset_waits_for_room: bool,
    user_files: UserFiles,
    /// the user said yes to closing
    leaving: bool,
    quit_requested: bool,
    machine: Machine,
    #[cfg(all(feature = "test-hooks", unix))]
    pub script: crate::script_host::Script,
}

/// The form of a job that is open now.
struct JobForm {
    /// something in it would be lost
    unsaved: bool,
    /// the user said yes to that, for the quit or the update that is on its way
    given_up: bool,
}

/// What the window adds to the panel's word when the user gives a draft up. The panel says its own again
/// with the next change of the form, and that takes it back.
const GIVEN_UP: &str = ", given up";

/// Whether a command ends the core, and the window with it.
fn ends_core(command: &Command) -> bool {
    matches!(command, Command::Quit(_) | Command::UpdateInstall(_))
}

impl DeckhandApp {
    /// Makes the window's content: the app, and the root view that keeps it. An error is one of the
    /// app's own UI files.
    fn open(launch: Launch, mut setup: Setup, window: &mut Window, cx: &mut App) -> anyhow::Result<(Entity<Self>, Entity<ProtectedHostLayer>)> {
        let link = Rc::new(CoreLink::default());
        let host = Rc::new(Host::new());
        // Read before any personal script, watcher or guide installation can run.
        let reset = setup.data_dir.as_deref().map_or(Ok(None), ResetMarker::read);
        let recovery = !matches!(reset, Ok(None));
        if setup.shot {
            setup.data_dir = None;
        }
        if recovery {
            setup.shell.user_dir = None;
            setup.shell.watch = Watch::Nothing;
        } else if setup.shell.watch != Watch::Nothing
            && let Some(user) = &setup.shell.user_dir
            && let Err(why) = deckhand_shell::install_guides(&setup.shell.defaults_dir, user)
        {
            eprintln!("Deckhand: the guide for changing the window was not written: {why}");
        }
        let shell = Shell::open(setup.shell, host.clone(), window, cx)?;
        if recovery {
            shell.update(cx, |shell, cx| shell.reset_to_shipped(window, cx));
        }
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
                ProtectedEvent::EmergencyReset => this.reset_to_shipped(window, cx),
                ProtectedEvent::Held(modifiers) => this.modifiers_changed(*modifiers, window, cx),
            })
            .detach();
            cx.observe_in(&layer, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            let overlays = shell.read(cx).overlays().clone();
            cx.observe_in(&overlays, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.observe_in(&shell, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.observe_in(&inspect, window, |this, _, window, cx| this.layers_changed(window, cx)).detach();
            cx.subscribe(&inspect, |this: &mut Self, _, event, cx| match event {
                // (its comments and sessions aren't on the core's views yet)
                InspectEvent::Send { ticket, .. } => {
                    this.toast(Tone::Danger, NOT_YET, cx);
                    if let Some(ticket) = *ticket {
                        this.in_window(cx, move |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.answered(ticket, None, window, cx)));
                    }
                }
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
                        this.command(commands::command(json!({ "type": "workspace.open", "path": path })), After::Nothing, cx);
                    }
                }
                ShellEvent::WorkResized => this.tell_panes(cx),
                ShellEvent::UiChanged => {
                    this.tell_facts(cx);
                    this.update_menus(cx);
                }
                ShellEvent::PanelReport(report) => this.command((**report).clone(), After::Nothing, cx),
                ShellEvent::ScriptFailed(why) => {
                    eprintln!("Deckhand: {}: {}", why.name.as_deref().unwrap_or("a panel"), why.message);
                    // (its draft may be there still, but nobody knows of its dialog, which holds the keyboard)
                    if why.origin == Origin::Bundled && why.name.as_deref() == Some("jobs") {
                        this.change_job_form(|was| was.replacen("new", "edit", 1), cx);
                    }
                }
            })
            .detach();
            Self {
                connection: ConnectionState::Connecting("Connecting to Deckhand's background core…".into()),
                #[cfg(unix)]
                core: None,
                snapshot: CoreSnapshot::default(),
                asked: HashMap::new(),
                askers: Askers::default(),
                questions: Questions::default(),
                notices: Vec::new(),
                ending: None,
                search_steps: 0,
                launch,
                seen: seen(window, cx),
                link,
                window: window.window_handle(),
                shell: shell.clone(),
                layer: layer.downgrade(),
                inspect: inspect.clone(),
                host: host.clone(),
                surfaces: None,
                places: None,
                focused: None,
                recent: RecentTabs::default(),
                holding: None,
                listing: false,
                editor_file: EditorFile::open(setup.data_dir.as_deref()),
                editor_work: None,
                closing: false,
                editor_watch: None,
                system_light: is_light(cx),
                badge: 0,
                title: String::new(),
                worn: Appearance::System,
                offered_previous: false,
                menus: false,
                files: ProjectFiles::default(),
                files_gen: 0,
                touched: [0; 2],
                moved: Moved::default(),
                moved_soon: None,
                explorer_asks: 0,
                git_asks: 0,
                comment_asks: 0,
                placing: None,
                user_files: UserFiles::new(&Env::process(TEST_HOOKS), setup.data_dir.clone().unwrap_or_default()),
                data_dir: setup.data_dir,
                reset: if setup.shot { None } else { reset.as_ref().ok().copied().flatten() },
                acknowledged_look: None,
                reset_dirty: false,
                reset_waits_for_room: false,
                leaving: false,
                quit_requested: false,
                machine: Machine::new(true),
                #[cfg(all(feature = "test-hooks", unix))]
                script: Default::default(),
            }
        });
        host.set_app(app.downgrade());
        app.update(cx, |app, cx| {
            if let Err(why) = reset {
                app.toast(Tone::Danger, format!("Using the shipped UI: the reset marker could not be read: {why}"), cx);
            }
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
        self.is_live()
    }

    /// Takes in what has come over the link, without waiting. False: nothing comes any more.
    #[cfg(all(feature = "test-hooks", unix))]
    pub fn takes_in(&mut self, cx: &mut Context<Self>) -> bool {
        self.takes_news(cx);
        !matches!(self.connection, ConnectionState::Disconnected(_) | ConnectionState::ViewedElsewhere(_))
    }

    /// Whether there is a core, and the window hears it.
    fn is_live(&self) -> bool {
        matches!(self.connection, ConnectionState::Connected(_))
    }

    pub fn machine(&mut self) -> &mut Machine {
        &mut self.machine
    }

    #[cfg(all(feature = "test-hooks", unix))]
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
            SurfacesEvent::Commit { path, commit } => this.show_history(path.clone(), Some(commit.clone()), cx),
            // (no pane of a plugin's is drawn on the core's views yet)
            SurfacesEvent::OpenPluginPane { .. } => this.toast(Tone::Danger, NOT_YET, cx),
            SurfacesEvent::Asks(whose, command) => this.command(Command::clone(command), After::Of(*whose), cx),
            SurfacesEvent::Types(widget) => this.command(ViewFocus { widget: Line::cleaned(widget.unwrap_or_default()) }, After::Of(Whose::Nobody), cx),
            // (one for each key that is held down is no help)
            SurfacesEvent::NotTyped => this.in_window(cx, |_, window, cx| Toast::new(Tone::Danger, NOT_TYPED).named("not-typed").show(window, cx)),
            SurfacesEvent::OpenUrl(url) => _ = this.machine.open_url(url, cx),
            SurfacesEvent::OpenFile(path) => this.machine.open_file(path, cx),
            SurfacesEvent::Reveal(path) => _ = this.machine.reveal(&path.to_string_lossy(), cx),
            // it is edited in the session's list (work/notices.js), which goes to its tab first
            SurfacesEvent::EditComment { tab, comment } => {
                this.comment_asks += 1;
                this.set_ui("comment_ask", json!({ "tab_id": tab, "comment_id": comment, "n": this.comment_asks }), cx);
            }
        })
        .detach();
        surfaces.update(cx, |s, cx| s.window_is(!window.is_visible(), cx));
        let places = Rc::new(Places::new(surfaces.clone()));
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
        let Some(surfaces) = &self.surfaces else { return };
        let surfaces = surfaces.read(cx);
        self.recent.keep(|tab| surfaces.has_tab(tab));
        let looked_at = window.is_window_active() && !surfaces.is_covered();
        let session = surfaces.on_screen().map(|(session, _)| session);
        if let Some(tab) = surfaces.active_tab().filter(|tab| looked_at && surfaces.is_seen(*tab)) {
            self.recent.saw(tab);
        }
        match self.recent.walk() {
            Some((own, ..)) if looked_at && Some(own) == session => self.list_recent(cx), // (one of them may have closed)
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
        let Some(((session, tabs), now)) = surfaces.on_screen().zip(surfaces.active_tab()) else { return true };
        if self.recent.begin(session, &tabs, now, back) {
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
        let now = self.active_tab(cx);
        if let Some(tab) = chosen.filter(|tab| Some(*tab) != now) {
            self.focus_tab(window, cx); // (from a list, where the keyboard would stay)
            self.command(TabFocus { tab }, After::Nothing, cx);
        }
    }

    // ---- what is on screen ----

    /// A tab the core gives the focus gets the keyboard, once it is on screen and nothing is over it.
    fn follow_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(surfaces) = &self.surfaces else { return };
        let tab = surfaces.read(cx).active_tab();
        // (another store's tab can have the same id: it is as new as any other)
        let front = tab.map(|tab| (tab, surfaces.read(cx).key(tab)));
        if front == self.focused || surfaces.read(cx).is_covered() {
            return;
        }
        let Some(tab) = tab else {
            self.focused = None;
            return;
        };
        if surfaces.read(cx).is_seen(tab)
            && let Some(focus) = surfaces.read(cx).focus_handle(tab, cx)
        {
            let before = std::mem::replace(&mut self.focused, front).and_then(|(before, _)| surfaces.read(cx).focus_handle(before, cx));
            // a change or a file is chosen in a list, whose arrow keys go on to the next one
            let in_a_list = deckhand_kit::list_has_focus(window) || surfaces.read(cx).is_changes(tab) && window.focused(cx).is_some_and(|now| before.is_none_or(|tab| !tab.contains(&now, window)));
            if !in_a_list {
                window.focus(&focus, cx);
            }
        }
    }

    /// The tab on screen gets the keyboard, whatever had it.
    fn focus_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(focus) = self.surfaces.as_ref().and_then(|surfaces| surfaces.read(cx).focus_handle(self.focused?.0, cx)) {
            window.focus(&focus, cx);
        }
    }

    /// Something came over the panes, or went.
    fn layers_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_facts(cx);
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
        self.update_menus(cx);
    }

    fn prompting(&self, cx: &App) -> bool {
        self.layer.upgrade().is_some_and(|layer| layer.read(cx).is_active())
    }

    /// Whether text may go is the user's to decide now, or the core is still to do what they said: until that
    /// is over no file is saved by itself. (Whatever the prompt is about: a session, a folder and an agent's
    /// command can have files in them too.)
    fn follow_deciding(&self, cx: &mut Context<Self>) {
        let ending = self.asked.values().any(|asked| matches!(asked.name, CommandName::TabClose | CommandName::SessionClose | CommandName::Quit | CommandName::UpdateInstall));
        let deciding = self.leaving || self.prompting(cx) || ending;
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

    // ---- actions ----

    fn run_menu(&mut self, command: MenuCommand, cx: &mut Context<Self>) {
        match command {
            MenuCommand::Run(action) => self.run_action(action, None, cx),
            MenuCommand::ChooseUi => self.choose_ui(cx),
            MenuCommand::ReloadUiFiles => self.in_window(cx, |this, window, cx| {
                let (tone, message) = this.shell.update(cx, |shell, cx| {
                    let before = shell.ui_generation();
                    shell.reload(window, cx);
                    if let Some((name, why)) = shell.problems().first_key_value() {
                        (Tone::Warning, format!("{name}: {why}"))
                    } else if shell.ui_generation() == before {
                        (Tone::Info, "UI files are up to date".to_owned())
                    } else {
                        (Tone::Info, "UI files reloaded".to_owned())
                    }
                });
                Toast::new(tone, message).show(window, cx);
            }),
            MenuCommand::EmergencyReset => {
                let _ = self.layer.update(cx, |layer, cx| layer.emergency_reset(cx));
            }
            MenuCommand::About => self.toast(Tone::Info, os::about(os::app_version()), cx),
            MenuCommand::LeaveList => self.in_window(cx, Self::focus_tab),
        }
    }

    /// What the action's menu item, its shortcut and a panel's `run` do. `script`: whose
    /// script runs it. None: the user does, by a menu or a key.
    pub fn run_action(&mut self, action: &'static ActionSpec, script: Option<Origin>, cx: &mut Context<Self>) {
        match self.does(action.id, self.now(cx), cx) {
            Some(does) => self.act(does, script, cx),
            None => self.toast(Tone::Info, format!("“{}” cannot be done here now", action.label), cx),
        }
    }

    fn now<'a>(&'a self, cx: &'a App) -> Now<'a> {
        Now { views: self.shell.read(cx).views(), files: &self.files }
    }

    fn does(&self, id: &str, now: Now, cx: &App) -> Option<Does> {
        let shown = self.surfaces.as_ref().map(|s| s.read(cx)).and_then(|s| Some((s, s.active_tab()?, s.kind(s.active_tab()?)?)));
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
            "show_tools" => return self.is_live().then_some(Does::ProjectTools),
            "inspect_ui" => return Some(Does::InspectUi),
            "palette" if matches!(self.connection, ConnectionState::ViewedElsewhere(_)) => return Some(Does::Palette),
            "connect_again" => return matches!(self.connection, ConnectionState::Disconnected(_)).then_some(Does::ConnectAgain),
            "take_back" => return matches!(self.connection, ConnectionState::ViewedElsewhere(_)).then_some(Does::TakeBack),
            // (the core's own Files tab, which the drawer does not need, would take the session's place and open the left column)
            "show_files" => return Some(Does::Explorer("focus")),
            "files_reveal_finder" => return (self.is_live() && now.project_root().is_some() && now.may(CommandName::FileRevealOutside)).then_some(Does::Explorer("finder")),
            "settings_refresh" => return (self.is_live() && now.project_root().is_some()).then_some(Does::SettingsRefresh),
            "answer_action_item" => {
                let shown = now.views.navigation.as_ref()?.right_open;
                return (self.is_live() && (shown || now.may(CommandName::ViewLayout)) && now.can_answer()).then_some(Does::AnswerItem);
            }
            "atlas_inbox_approve" | "atlas_inbox_dismiss" | "atlas_inbox_dismiss_once" => {
                let selected: ProposalApprove = serde_json::from_value(self.shell.read(cx).ui("atlas_proposal")?).ok()?;
                let command = if id == "atlas_inbox_approve" {
                    Command::ProposalApprove(selected)
                } else {
                    Command::ProposalDismiss(ProposalDismiss { proposal: selected.proposal, remember: (id == "atlas_inbox_dismiss").then_some(true), reason: None })
                };
                return (self.is_live() && now.proposal(&command).is_some()).then_some(Does::Proposal(command));
            }
            "files_reveal_active" => return editor.then_some(Does::Explorer("reveal")),
            "files_collapse_all" | "files_refresh" => return now.project_root().is_some().then_some(Does::Explorer(if id == "files_refresh" { "refresh" } else { "collapse" })),
            id if UserFiles::has(id) => return self.is_live().then(|| Does::UserFile(id.into())),
            "reopen_closed_tab" => return self.surfaces.as_ref()?.read(cx).can_reopen().then_some(Does::Reopen),
            "recent_tab" => {
                let surfaces = self.surfaces.as_ref()?.read(cx);
                return (self.is_live() && !surfaces.is_covered() && surfaces.on_screen().is_some_and(|(_, tabs)| tabs.len() > 1)).then_some(Does::Recent);
            }
            "next_change" if kind == Some(SurfaceKind::Diff) => return Some(Does::Diff(|d, _, cx| d.next_hunk(cx))),
            "prev_change" if kind == Some(SurfaceKind::Diff) => return Some(Does::Diff(|d, _, cx| d.previous_hunk(cx))),
            // (what is staged is unstaged by the first, as in the editor)
            "stage_change" | "revert_change" if kind == Some(SurfaceKind::Diff) => {
                let (surfaces, tab, _) = shown?;
                let (n, does) = if id == "stage_change" { (0, Does::Diff(|d, window, cx| d.act(0, window, cx))) } else { (1, Does::Diff(|d, window, cx| d.act(1, window, cx))) };
                return surfaces.front_diff(tab)?.read(cx).can_act(n).then_some(does);
            }
            "search_project" => return commands::command_of(id, now).filter(|_| self.is_live()).map(Does::Search),
            "replace_project" => return self.is_live().then_some(Does::Replace),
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
            "recovered_files" => return (self.is_live() && !now.views.recoverable.as_ref()?.0.is_empty()).then_some(Does::Recovered),
            "reveal_file" => {
                let file = shown.and_then(|(surfaces, tab, _)| surfaces.file_path(tab).map(str::to_owned));
                return file.or_else(|| Some(now.project_root()?.to_str()?.to_owned())).map(Does::Reveal);
            }
            // (a Markdown tab turns its own over: `commands::command_of`)
            "markdown_preview" if kind == Some(SurfaceKind::Editor) => {
                let (surfaces, tab, _) = shown?;
                let path = surfaces.file_path(tab).filter(|path| is_markdown(path) && self.is_live())?;
                return Some(Does::Command(commands::command(json!({ "type": "doc.open_markdown", "path": path }))));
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
        commands::command_of(id, now).filter(|_| self.is_live()).map(Does::Command)
    }

    fn act(&mut self, does: Does, script: Option<Origin>, cx: &mut Context<Self>) {
        match does {
            // (what a script may not send, it may not have an action send)
            Does::Command(command) => match script.as_ref().and_then(|_| commands::refused(&command)) {
                Some(why) => self.toast(Tone::Danger, why.message().to_string(), cx),
                None => {
                    let by = script.unwrap_or(Origin::Bundled);
                    if self.asks_first(&command, After::Nothing, &by, cx) {
                        return;
                    }
                    let opened = optimistic_open(&command);
                    if let Some(flags) = opened {
                        self.shell.update(cx, |shell, cx| shell.set_ui(flags.map(|flag| (flag.into(), true.into())).into_iter().collect(), cx));
                    }
                    self.asks(command, by, opened.map_or(After::Nothing, After::Opened), cx);
                }
            },
            Does::Proposal(_) | Does::AnswerItem if script.is_some() => self.toast(Tone::Danger, "Only you can do this here.", cx),
            Does::Proposal(command) => self.review_proposal(command, Origin::Bundled, None, cx),
            Does::AnswerItem => {
                if !self.now(cx).views.navigation.as_ref().is_some_and(|at| at.right_open) {
                    self.command(commands::command(json!({ "type": "view.layout", "right_open": true })), After::Nothing, cx);
                }
                self.set_ui("answer_open", true.into(), cx);
            }
            Does::SettingsRefresh => self.look_up_files(cx),
            Does::Replace => {
                self.search_steps += 1;
                let partial = json!({ "ide_open": true, "ide_tab": "search", "ide_search_text": self.selected_words(&script, cx), "ide_replace_focus": self.search_steps });
                self.shell.update(cx, |shell, cx| shell.set_ui(partial.as_object().cloned().expect("it is one"), cx));
            }
            // (a mod can run no action of the window's: this one writes to files)
            Does::UndoReplace if matches!(script, Some(Origin::Mod(_))) => {}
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
                    Some(_) => self.toast(Tone::Danger, NOT_YET, cx),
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
                if let Some(browser) = surfaces.browser(tab, cx) {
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
                    let anew = if let Command::ShellOpen(it) = &command { it.folder.as_ref().map(|folder| format!("Reopened a new terminal in {folder}")) } else { None };
                    self.asks(command, script.clone().unwrap_or(Origin::Bundled), After::Nothing, cx);
                    if let Some(anew) = anew {
                        self.toast(Tone::Info, anew, cx);
                    }
                }
                self.update_menus(cx);
            }
            // (chosen where there is nothing to hold: the menu, the palette)
            Does::Recent => self.in_window(cx, |this, window, cx| {
                let Some(surfaces) = this.surfaces.as_ref().map(|surfaces| surfaces.read(cx)).filter(|surfaces| !surfaces.is_covered()) else { return };
                if let Some(((session, tabs), now)) = surfaces.on_screen().zip(surfaces.active_tab())
                    && this.recent.begin(session, &tabs, now, false)
                {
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
            Does::Palette => self.set_ui("palette_open", true.into(), cx),
            Does::TakeBack => {
                #[cfg(unix)]
                self.dial_again(None, cx);
            }
            Does::ConnectAgain => {
                #[cfg(unix)]
                self.dial_again(None, cx);
            }
            Does::InspectUi => self.in_window(cx, |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.toggle(&host::defaults_dir().0, window, cx))),
            Does::UserFile(id) => {
                let atlas = AtlasFolder::of(self.shell.read(cx).views());
                let files = self.user_files.clone();
                let looked = cx.background_spawn(async move { files.path(&id, &atlas) });
                cx.spawn(async move |this, cx| {
                    let Some(path) = looked.await else { return };
                    this.update(cx, |this, cx| {
                        let command = this.now(cx).open_file(&path);
                        this.act(Does::Command(command), script, cx);
                    })
                    .ok();
                })
                .detach();
            }
            Does::Prompts(_) | Does::Match(_) => {
                let Some(surfaces) = &self.surfaces else { return };
                let surfaces = surfaces.read(cx);
                let Some(terminal) = surfaces.active_tab().and_then(|tab| surfaces.terminal(tab)).cloned() else { return };
                terminal.update(cx, |terminal, cx| match does {
                    Does::Prompts(by) => terminal.scroll_by_prompts(by, cx),
                    Does::Match(forward) => terminal.step_search(forward, cx),
                    _ => {}
                });
            }
        }
    }

    /// What is selected in the editor on screen, to look for in the project; no mod hears of it.
    fn selected_words(&self, script: &Option<Origin>, cx: &App) -> Option<String> {
        let words = self.surfaces.as_ref().map(|s| s.read(cx)).and_then(|s| Some(s.selected_text(s.active_tab()?, cx))).unwrap_or_default();
        Some(words).filter(|words| !matches!(script, Some(Origin::Mod(_))) && !words.trim().is_empty() && !words.contains('\n') && words.len() <= SEARCH_WORDS_MAX)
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

    /// Opens each file whose unsaved text the core kept: its editor says what can be done with that.
    fn open_recovered(&mut self, cx: &mut Context<Self>) {
        let rows = self.shell.read(cx).views().recoverable.iter().flat_map(|all| all.0.values());
        let (gone, here): (Vec<_>, Vec<_>) = rows.map(|row| (row.path.as_str().to_owned(), row.missing)).partition(|(_, missing)| *missing);
        for (n, (path, _)) in here.iter().take(RECOVERED_MAX).enumerate() {
            self.command(commands::command(json!({ "type": "file.open", "path": path, "background": n > 0 })), After::Nothing, cx);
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

    /// The tabs, and the views as the window shows them.
    fn with_tabs<T>(&self, cx: &mut Context<Self>, does: impl FnOnce(&mut Surfaces, &Views, &mut Context<Surfaces>) -> T) -> Option<T> {
        let surfaces = self.surfaces.clone()?;
        Some(self.shell.update(cx, |shell, cx| surfaces.update(cx, |surfaces, cx| does(surfaces, shell.views(), cx))))
    }

    fn active_tab(&self, cx: &App) -> Option<TabId> {
        self.surfaces.as_ref()?.read(cx).active_tab()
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

    /// Runs `act` for the tab on screen, once whatever runs now is done.
    fn in_tab(&self, cx: &mut Context<Self>, act: impl FnOnce(&mut Surfaces, TabId, &mut Window, &mut Context<Surfaces>) + 'static) {
        self.in_window(cx, move |this, window, cx| {
            if let Some((surfaces, tab)) = this.surfaces.clone().zip(this.active_tab(cx)) {
                surfaces.update(cx, |s, cx| act(s, tab, window, cx));
            }
        });
    }

    fn update_menus(&mut self, cx: &mut Context<Self>) {
        if !self.menus {
            return;
        }
        if self.now(cx).project_root() != self.files.root {
            self.look_up_files(cx);
        }
        let now = self.now(cx);
        let ids = ACTIONS.iter().map(|action| action.id);
        let theme = now.setting(|one| if let Setting::Theme(theme) = one { Some(theme.to_string()) } else { None });
        let look = ThemeRegistry::current_name(theme.as_deref().unwrap_or_default());
        let worn = now.setting(|one| if let Setting::Appearance(look) = one { Some(*look) } else { None });
        let (at, desk) = (now.views.navigation.as_ref(), now.views.desk.as_ref());
        let checked = |id: &&str| match *id {
            "toggle_left" => at.is_some_and(|at| at.left_open),
            "toggle_right" => at.is_some_and(|at| at.right_open),
            "toggle_agent" => desk.is_some_and(|desk| desk.atlas_open),
            "edit_ui" => self.gallery_open(cx),
            "inspect_ui" => self.inspect_open(cx),
            "toggle_blame" | "toggle_blame_all" => self.surfaces.as_ref().is_some_and(|s| s.read(cx).blames() == if *id == "toggle_blame" { Blames::Line } else { Blames::All }),
            "files_toggle_ignored" => now.views.file_tree.as_ref().is_some_and(|tree| tree.hide_ignored),
            "appearance_system" => worn == Some(Look::System),
            "appearance_light" => worn == Some(Look::Light),
            "appearance_dark" => worn == Some(Look::Dark),
            id => now.is_on(id) == Some(true) || id.strip_prefix("look_").is_some_and(|one| one == look),
        };
        let mode = self.shell.read(cx).mode();
        let state = MenuState { checked: ids.clone().filter(checked).chain([mode]).collect(), disabled: ids.filter(|id| self.does(id, now, cx).is_none()).collect(), blocked: self.prompting(cx) };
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

    fn answered(&mut self, answer: &Answer, window: &mut Window, cx: &mut Context<Self>) {
        let yes = answer.choice() == Choice::Approve;
        match answer.prompt() {
            Prompt::Proposal(review) => {
                let current = self.is_live() && self.shell.read(cx).shown().core() == Some(review.core) && self.now(cx).proposal(&review.command) == Some(&review.row);
                if yes && current {
                    self.asks(review.command.clone(), review.by.clone(), review.request.map_or(After::Nothing, After::Script), cx);
                } else if let Some(request) = review.request {
                    self.ends(request, if yes { refused(ErrorCode::Stale, "The proposal changed or closed.") } else { refused(ErrorCode::Declined, "You cancelled the review.") }, cx);
                } else if yes {
                    self.toast(Tone::Warning, "The proposal changed or closed.", cx);
                }
            }
            Prompt::Look(picker) => self.picked(picker, answer.choice(), window, cx),
            Prompt::Quit(notice) if notice.then.is_some() => {
                let Some((command, after, by)) = self.ending.take() else { return };
                if yes {
                    self.change_job_form(|was| format!("{}{GIVEN_UP}", was.trim_end_matches(GIVEN_UP)), cx);
                    self.asks(command, by, after, cx);
                } else {
                    self.goes_on(after, cx);
                }
            }
            Prompt::Quit(notice) if yes => self.leave(notice, window, cx),
            Prompt::Quit(_) => {
                if let Some(command) = answer.command() {
                    self.command(command, After::Nothing, cx);
                }
            }
            #[cfg(unix)]
            Prompt::Core(CoreQuestion::KeepsStopping { .. }) if yes => self.goes_back(cx),
            Prompt::Core(_) => {}
            _ => self.decide(answer, cx),
        }
        self.follow_deciding(cx);
    }

    /// The user keeps the job that is written, so what would have ended the core isn't done.
    fn goes_on(&mut self, after: After, cx: &mut Context<Self>) {
        if let After::Script(request) = after {
            self.ends(request, refused(ErrorCode::Declined, "You kept the job that is being written."), cx);
        }
    }

    /// Whether the window may close now; if not, the user is asked. Closing it leaves the sessions
    /// running in the background core: the first time, that is said (src/quit_notice.odin).
    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let (unsaved, job_draft) = (self.unsaved(), self.job_form(cx).unsaved);
        let sessions_run_on = self.is_live();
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
        JobForm { unsaved: state.contains("unsaved"), given_up: state.ends_with(GIVEN_UP) }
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

    /// `command` ends the core, and with it the job that is written: the user is asked first, and it is sent once they gave that
    /// up.
    pub fn asks_first(&mut self, command: &Command, after: After, by: &Origin, cx: &mut Context<Self>) -> bool {
        if !ends_core(command) || !self.is_live() || !self.job_form(cx).unsaved {
            return false;
        }
        if let Some((_, before, _)) = self.ending.replace((command.clone(), after, by.clone())) {
            self.goes_on(before, cx);
        }
        let then = serde_json::to_value(command).expect("a command is JSON");
        let notice = QuitNotice { unsaved: self.unsaved(), job_draft: true, sessions_run_on: false, then: Some(then) };
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.open(Prompt::Quit(notice), window, cx))));
        true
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
        self.show_questions(cx);
        self.follow_notices(cx);
        self.update_menus(cx);
    }

    /// The window goes with its core. `it_ends`: and not only this window's link.
    fn core_quits(&mut self, why: &str, it_ends: bool, cx: &mut Context<Self>) {
        if TEST_HOOKS {
            eprintln!("deckhand: core asked the window to quit: {why}");
        }
        // (the core did not hear of a draft when another window took its place: its text can still be
        // copied, and that it was given up was for the core's own quit, not for this)
        let form = self.job_form(cx);
        let draft = form.unsaved && !(form.given_up && it_ends);
        self.quit_requested = !draft;
        if draft {
            self.on_disconnected(why.into(), cx);
            self.in_window(cx, |app, window, cx| _ = app.may_close(window, cx));
        }
    }

    pub fn window_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg_attr(not(all(feature = "test-hooks", unix)), expect(unused_mut, reason = "only a scene says it otherwise"))]
        let mut now = seen(window, cx);
        #[cfg(all(feature = "test-hooks", unix))]
        self.script.set_seen(&mut now);
        let before = std::mem::replace(&mut self.seen, now);
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| {
                s.set_display(now.fps, now.scale, cx);
                s.window_is(now.hidden, cx);
            });
        }
        if (before.scale - now.scale).abs() > f32::EPSILON {
            self.tell_panes(cx);
        }
        self.tell_facts(cx);
        self.follow_focus(window, cx);
        self.follow_recent(window, cx);
    }

    /// Tells the core how large the panes are: a program starts at the size of its own, and none is split that has no room for two.
    fn tell_panes(&mut self, cx: &App) {
        #[cfg(unix)]
        self.measure_panes(cx);
    }

    /// Tells the core what only this window knows of itself, if that is another.
    fn tell_facts(&mut self, cx: &App) {
        #[cfg(unix)]
        self.says_facts(cx);
    }

    /// The Dock's badge, the window's title and its frame's look, as the views have them now.
    fn dress(&mut self, cx: &mut Context<Self>) {
        let now = self.now(cx);
        let mode = now.setting(|one| if let Setting::Appearance(look) = one { Some(*look) } else { None }).map(|look| match look {
            Look::System => Appearance::System,
            Look::Light => Appearance::Light,
            Look::Dark => Appearance::Dark,
        });
        let (badge, title) = (needing_you(now), window_title(now));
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
        self.system_light = is_light(cx);
        self.tell_facts(cx);
    }

    /// The core went, for now or for good. What the tabs hold stays; what waits for an answer gets
    /// none, and there is nothing to confirm.
    fn link_lost(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.badge) != 0 {
            self.machine.badge(0);
        }
        self.draft_counts(cx);
        if let Some(surfaces) = &self.surfaces {
            surfaces.update(cx, |s, cx| s.link_is(None, cx));
        }
        self.follow_deciding(cx);
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.dismiss_core(window, cx))));
    }

    /// The window does what is different now ([`Shell::step`]), beside what the panels show of it.
    fn steps(&mut self, step: &Step, cx: &mut Context<Self>) {
        if step.anew {
            self.askers = Askers::default();
            self.in_window(cx, |this, window, cx| this.inspect.update(cx, |inspect, cx| inspect.other_core(window, cx)));
        }
        let moved = |is: fn(&ViewsDelta) -> bool| match &step.moved {
            Differs::Whole => true,
            Differs::Part(moved) => is(moved),
        };
        if moved(|it| it.plugins.is_some() || it.settings.is_some()) {
            self.finish_look(cx);
        }
        if moved(|it| it.confirmations.is_some() || it.plugins.is_some()) {
            let shell = self.shell.read(cx);
            self.questions.step(shell.shown().core().expect("a whole revision"), shell.views());
            self.askers.seen(self.questions.offers().filter_map(|(_, q)| match q {
                Question::Confirm(id, ..) => Some(*id),
                _ => None,
            }));
            self.show_questions(cx);
        }
        if moved(|it| it.sessions.is_some() || it.projects.is_some() || it.workspaces.is_some() || it.atlas.is_some() || it.settings.is_some() || it.desk.is_some()) {
            self.dress(cx);
        }
        if let Some(settings) = self.shell.read(cx).views().settings.as_ref().filter(|_| moved(|it| it.settings.is_some())) {
            crate::look::know_accounts(&settings.accounts);
            self.sync_reset(cx);
        }
        // (what an action is made from)
        if moved(|it| {
            let places = it.desk.is_some() || it.navigation.is_some() || it.sessions.is_some() || it.tabs.is_some() || it.panes.is_some() || it.projects.is_some() || it.atlas.is_some();
            places || it.actions.is_some() || it.workspaces.is_some() || it.settings.is_some() || it.status.is_some() || it.file_tree.is_some() || it.recoverable.is_some()
        }) {
            self.update_menus(cx);
        }
        self.launch_goes_on(cx);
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

    fn ask_about_core(&self, question: CoreQuestion, cx: &mut Context<Self>) {
        self.in_window(cx, |this, window, cx| drop(this.layer.update(cx, |layer, cx| layer.open(Prompt::Core(question), window, cx))));
    }
}

pub(crate) fn origin_of(origin: Origin) -> crate::protected::Origin {
    use crate::protected::Origin as Shown;
    match origin {
        Origin::Bundled => Shown::Bundled,
        Origin::UserOverride => Shown::UserOverride,
        Origin::Mod(id) => Shown::Mod(id),
    }
}

fn is_light(cx: &App) -> bool {
    matches!(cx.window_appearance(), WindowAppearance::Light | WindowAppearance::VibrantLight)
}

/// How many sessions wait for the user or stopped with an error, for the Dock: what a machine showed last that isn't connected
/// doesn't wait now. None while the user wants no badge.
fn needing_you(now: Now) -> usize {
    if now.notifications().and_then(|all| all.dock_badge) == Some(false) {
        return 0;
    }
    let here = |session: SessionId| session.machine.is_none_or(|machine| now.machine(machine).is_some_and(|row| matches!(row.state, MachineState::Here | MachineState::Online)));
    // (Atlas's own chat waits in no list)
    let atlas = now.views.atlas.as_ref().and_then(|atlas| atlas.session);
    let rows = now.views.sessions.iter().flat_map(|all| all.0.values());
    rows.filter(|row| Some(row.session) != atlas && matches!(row.mark, Mark::Waiting | Mark::Error) && here(row.session)).count()
}

/// Mission Control, the Window menu and a screen reader say it: where the session on screen is, and its title.
fn window_title(now: Now) -> String {
    let Some(session) = now.session() else { return "Deckhand".into() };
    let views = now.views;
    let machine = session.session.machine.and_then(|machine| Some(now.machine(machine)?.name.to_string()));
    let project = session.project.and_then(|project| Some(views.projects.as_ref()?.0.get(&project)?.name.to_string()));
    let is_atlas = views.atlas.as_ref().is_some_and(|atlas| atlas.session == Some(session.session));
    let folder = || Some(Path::new(session.folder.as_ref().filter(|_| is_atlas)?.as_str()).file_name()?.to_str()?.to_owned());
    let place = project.or_else(folder).unwrap_or_else(|| "Chat".into());
    let title = Some(session.title.to_string()).filter(|title| !title.is_empty()).unwrap_or_else(|| "Untitled session".into());
    let name = machine.into_iter().chain([place, title]).collect::<Vec<_>>().join(" · ");
    format!("{} — Deckhand", name.replace(char::is_control, ""))
}

/// The most frames a second the window's screen shows: apps have no display link and pace to this
/// (docs/ENGINE-BRIDGE.md, "Display rate").
fn display_fps(window: &Window, cx: &App) -> u32 {
    window.refresh_interval(cx).map_or(DISPLAY_FPS, |every| (1.0 / every.as_secs_f64()).round() as u32)
}

fn seen(window: &Window, cx: &App) -> Seen {
    Seen { active: window.is_window_active(), hidden: !window.is_visible(), scale: window.scale_factor(), fps: display_fps(window, cx) }
}

static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();

/// The user's data folder, once the gate has let this window in (`main`): it isn't looked for again.
#[cfg(unix)]
pub(crate) fn know_data_dir(checked: &Path) {
    DATA_DIR.set(checked.to_owned()).expect("the gate opens once");
}
/// None: this window wasn't let in, as no test is.
pub(crate) fn user_data_dir() -> Option<PathBuf> {
    DATA_DIR.get().cloned()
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

/// Runs the interactive GPUI window on the user's own core.
pub fn run_window(app_args: AppArgs, #[cfg(unix)] desk: crate::Desk) {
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
        let watch = if follow { Watch::Everything } else { Watch::UserFiles };
        let setup = Setup { shell: ShellOptions { defaults_dir, user_dir, watch }, data_dir, shot: false };

        let bounds = Bounds::centered(None, size(px(WINDOW_SIZE.0), px(WINDOW_SIZE.1)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(WINDOW_MIN.0), px(WINDOW_MIN.1))),
            // Keep the titled NSWindow and its standard buttons. Only its background becomes ours.
            #[cfg(target_os = "macos")]
            titlebar: Some(gpui_kit::TitlebarOptions {
                appears_transparent: true,
                traffic_light_position: Some(gpui_kit::point(px(12.), px(14.))), // kit-lint-allow: no-raw-size (centre AppKit buttons on the Bridge header)
                ..Default::default()
            }),
            #[cfg(target_os = "macos")]
            app_owns_titlebar_drag: true,
            focus: !quiet,
            show: !quiet,
            // GPUI's own limits are 30 frames a second while another app is in front, and 60 on a hot
            // Mac: an app tab that is on screen shows every frame. Nothing is drawn that did not change.
            inactive_frame_interval: None,
            thermal_frame_interval: None,
            ..Default::default()
        };

        quit_with_last_window(cx);
        let opening = open_desk(opts, launch, setup, cx, |app, window, cx| {
            #[cfg(target_os = "macos")]
            app.shell.update(cx, |shell, cx| shell.integrate_titlebar(window, cx));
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
            #[cfg(all(feature = "test-hooks", unix))]
            cx.update(|cx| crate::script_host::start(&Env::process(TEST_HOOKS), window, app.clone(), cx));
            #[cfg(unix)]
            let _ = app.update(cx, |app, cx| {
                let door = link::door(&desk);
                app.has_core(desk, door, cx);
            });
            let _ = (window, app);
        })
        .detach();
    });
}

/// The local `ui.*_open` and `ui.*_pending` flags that let a panel or dialog paint on frame 1 while the
/// core command is in flight, and cancel cleanly if dismissed before core echoes back.
fn optimistic_open(command: &Command) -> Option<[&'static str; 2]> {
    use deckhand_protocol::command::desk::LeftTab;
    match command {
        Command::ViewFocus(it) => match it.widget.as_str() {
            // (what is typed next is for these: the terminal must not get it)
            "palette" => Some(["palette_open", "palette_open_pending"]),
            "palette:open_file" => Some(["quick_open", "quick_open_pending"]),
            "settings" => Some(["settings_open", "settings_pending"]),
            "notifications" => Some(["notifications_open", "notifications_pending"]),
            "picker:projects" => Some(["projects_open", "projects_pending"]),
            "picker:chats" => Some(["chats_open", "chats_pending"]),
            "usage" => Some(["usage_open", "usage_pending"]),
            "fleet" => Some(["fleet_open", "fleet_pending"]),
            "dry_dock" => Some(["dry_dock_open", "dry_dock_pending"]),
            _ => None,
        },
        Command::ViewLeftTab(it) => match it.tab {
            LeftTab::AllJobs | LeftTab::Jobs => Some(["jobs_open", "jobs_pending"]),
            LeftTab::Plugins => Some(["plugins_open", "plugins_pending"]),
            _ => None,
        },
        _ => None,
    }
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

/// Closing the last window ends the app, and with the window went its link: on macOS GPUI would keep the
/// process, with nothing on screen.
fn quit_with_last_window(cx: &mut App) {
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
}

/// Runs `deckhand shot`: renders the window through GPUI's offscreen GPU renderer
/// (`render_to_image` — no screen recording permission required), writes a PNG, and exits. With
/// `--panel` it is the shipped shell alone, with nothing of the core's or the user's. There is one window
/// to a core, and the newest wins: so only `--attach` dials.
pub fn run_shot(args: &ShotArgs, #[cfg(unix)] desk: crate::Desk) -> i32 {
    let out = PathBuf::from(args.out.as_deref().unwrap_or(DEFAULT_SHOT_PATH));
    let data_dir = user_data_dir().filter(|_| args.panel.is_none());
    let shell = ShellOptions { defaults_dir: host::defaults_dir().0, user_dir: data_dir.as_ref().map(|dir| dir.join("ui")).filter(|dir| dir.is_dir()), watch: Watch::Nothing };
    let shot = draw_shot(args, shell, data_dir, |cx, app| {
        if args.panel.is_none() && !args.attach {
            cx.update(|cx| app.update(cx, |app, cx| app.set_connection(ConnectionState::Detached("not connected (--attach takes the window's link)".into()), cx)));
        }
        #[cfg(unix)]
        if args.panel.is_none() && args.attach {
            let door = link::door(&desk);
            attach_shot(cx, app, desk, door);
        }
    });
    match shot.and_then(|(image, snap)| save_shot(&image, &out).map(|()| (image.width(), image.height(), snap))) {
        Ok((w, h, snap)) => {
            println!("deckhand shot: {} ({w}x{h}, fulls={}, projects={}, sessions={})", out.display(), snap.fulls, snap.projects, snap.sessions);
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

/// Open in shot mode, including the recovery check before any personal panel can run.
fn open_shot(cx: &mut HeadlessAppContext, args: &ShotArgs, shell: ShellOptions, data_dir: Option<PathBuf>) -> anyhow::Result<(AnyWindowHandle, Entity<DeckhandApp>)> {
    cx.update(init);
    let (width, height) = args.size.unwrap_or(if args.panel.is_some() { PANEL_SHOT_SIZE } else { SHOT_SIZE });
    let bounds = Bounds { origin: Default::default(), size: size(px(width as f32), px(height as f32)) };
    let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
    let opening = cx.update(|cx| open_desk(options, Launch::None, Setup { shell, data_dir, shot: true }, cx, |_, _, _| {}));
    cx.run_until_parked();
    let (window, app) = ready(opening)?;
    Ok((window, app.upgrade().ok_or_else(|| anyhow::anyhow!("the window closed"))?))
}

/// The window off screen, once it settled. `fill`: what is in it.
fn draw_shot(args: &ShotArgs, shell: ShellOptions, data_dir: Option<PathBuf>, fill: impl FnOnce(&mut HeadlessAppContext, &Entity<DeckhandApp>)) -> anyhow::Result<(image::RgbaImage, CoreSnapshot)> {
    #[cfg(all(test, target_os = "macos"))]
    let _gpu = crate::metal_tests::gpu_shared();
    #[cfg(target_os = "macos")]
    let text = Arc::new(gpui_platform_apple::AppleTextSystem::new());
    #[cfg(not(target_os = "macos"))]
    let text = gpui_kit::platform::current_platform(true).text_system();
    let mut cx = HeadlessAppContext::with_platform(text, Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    let (window, app) = open_shot(&mut cx, args, shell, data_dir)?;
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
                let now = cx.global::<ActiveTheme>();
                let dark = args.dark.unwrap_or(now.appearance == ThemeAppearance::Dark);
                let theme = args.theme.unwrap_or(&now.theme.name).to_owned();
                app.looks_like(&theme, dark, cx);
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

impl DeckhandApp {
    /// As if the user had just picked it: the panels say so too.
    fn looks_like(&mut self, theme: &str, dark: bool, cx: &mut Context<Self>) {
        let look: [Setting; 2] = [json!({ "name": "theme", "value": theme }), json!({ "name": "appearance", "value": if dark { "dark" } else { "light" } })]
            .map(|one| serde_json::from_value(one).expect("they are settings"));
        self.shell.update(cx, |shell, cx| {
            let mut views = shell.views().clone();
            // (a picture without a core has none: nothing in it is anybody's)
            let settings = views.settings.get_or_insert_with(|| {
                let none = json!({
                    "settings": [], "policy": { "level": "balanced", "names": {}, "within": [], "unread": [] }, "accounts": [], "choices": [], "folders": [], "extensions": [], "usage_sources": [],
                    "web": { "on": false, "listening": false, "browsers": [] }, "reachable": false, "machines_on": false, "memory_on": false, "memory_days": 0, "memory_links": [], "plugins_on": false,
                    "plugins_paused": false, "plugins_hide_rows": false, "remote_panels": [], "setup_done": true
                });
                serde_json::from_value(none).expect("it is a view")
            });
            settings.settings.0.retain(|one| !matches!(one, Setting::Theme(_) | Setting::Appearance(_)));
            settings.settings.0.extend(look);
            let core = shell.shown().core().unwrap_or_else(CoreIs::nobodys);
            shell.came(core, None);
            shell.step(core, &views, cx);
        });
    }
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

/// Waits a moment for what the core has.
#[cfg(unix)]
fn attach_shot(cx: &mut HeadlessAppContext, view: &Entity<DeckhandApp>, desk: crate::Desk, door: deckhand_session::Door) {
    cx.update(|cx| view.update(cx, |app, cx| app.has_core(desk, door, cx)));
    cx.run_until_parked();
    let deadline = Instant::now() + SHOT_WAIT;
    while Instant::now() < deadline && cx.read_entity(view, |app, _| matches!(app.connection, ConnectionState::Connecting(_))) {
        std::thread::sleep(Duration::from_millis(5));
        cx.run_until_parked();
    }
}

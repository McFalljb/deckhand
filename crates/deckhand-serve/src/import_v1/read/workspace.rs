//! `workspace.json`: projects, sessions with their tabs and panes, history and settings, and the ones that v1 set aside.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::SystemTime;

use deckhand_files::read::Links;
use serde_json::{Map, Value};

use super::fields::{At, stored};
use super::{Entry, Found, Kind, MIB, Unread, folder_names, here, json_at};

pub const FILE: &str = "workspace.json";
const KIND: Kind = Kind { links: Links::Follow, most: 4 * MIB, version: Some(1) };

pub fn read(data: &Path, home: &Path) -> Found<Workspace> {
    of(&data.join(FILE), home)
}

fn of(file: &Path, home: &Path) -> Found<Workspace> {
    here(|at| Ok(json_at::<Saved>(file, KIND, at)?.meaning(home, at)))
}

/// One that v1 couldn't read (`bad`), or was told not to (`bak`), and gave another name.
#[derive(Clone, Debug, PartialEq)]
pub struct Aside {
    pub file: Entry<Workspace>,
    /// When it was given that name, in seconds since 1970.
    pub at: i64,
    /// When it was saved last.
    pub written: Option<SystemTime>,
}

pub fn aside(data: &Path, home: &Path) -> Found<Vec<Aside>> {
    here(|at| {
        let mut found = vec![];
        for name in folder_names(data, at)? {
            let at = name.strip_prefix(FILE).and_then(|end| end.strip_prefix(".bad-").or(end.strip_prefix(".bak-"))).and_then(|at| at.parse().ok());
            if let Some(at) = at {
                let file = data.join(&name);
                found.push(Aside { at, written: file.symlink_metadata().and_then(|about| about.modified()).ok(), file: Entry { holds: of(&file, home), name } });
            }
        }
        found.sort_by_key(|aside| aside.at);
        Ok(found)
    })
}

// ---- what it means

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub projects: Vec<Project>,
    /// The folder of the one that was chosen.
    pub selected_project: String,
    pub sessions: Vec<Session>,
    /// The id of the one on screen, here or on another machine.
    pub current: Option<String>,
    /// The files that are open beside the sessions of a project, or in a folder of their own.
    pub open_files: Vec<OpenFiles>,
    pub atlas: Option<Atlas>,
    /// Conversations of Claude Code, Codex and Copilot.
    pub history: Vec<Past>,
    pub settings: Settings,
    pub sidebar: Sidebar,
    pub layout: Layout,
    pub files: FilesTab,
}

stored! {
    struct Project {
        cwd: String,
        name: String,
        /// The user added it, rather than that Deckhand found it.
        by_hand: bool = "added",
        /// Only Claude Code has conversations there.
        claude: bool,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Agent {
    Pi,
    Claude,
    Codex,
    Antigravity,
    Copilot,
}

impl Agent {
    fn of_tab(kind: &str) -> Option<Self> {
        Some(match kind {
            "pi" => Self::Pi,
            "claude" => Self::Claude,
            "codex" => Self::Codex,
            "agy" => Self::Antigravity,
            "copilot" => Self::Copilot,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// Its first tab's, whose conversation it is.
    pub agent: Agent,
    pub id: String,
    /// The project's folder.
    pub project: String,
    /// Where it runs: that one, or a worktree of it.
    pub cwd: String,
    /// The folder of Pi's file, if it isn't the usual one.
    pub session_dir: String,
    pub is_chat: bool,
    /// The agent hadn't written its conversation yet.
    pub has_no_file: bool,
    /// The job, and the name of its run, that opened it.
    pub from_job: Option<(String, String)>,
    pub tabs: Tabs,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    /// The chosen one, by [`Tab::place`].
    pub active: i64,
    /// `None`: there is one pane.
    pub panes: Option<Panes>,
    /// Those of the files. `None`: they are in `panes`, as they were before v1.0 of the IDE view.
    pub file_panes: Option<Panes>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tab {
    /// Its number as it was saved: one that can't be read moves no other.
    pub place: usize,
    pub kind: TabKind,
    /// `None`: it isn't known.
    pub pane: Option<usize>,
    /// Whether its pane shows it.
    pub is_shown: bool,
    /// The number of its terminal in v1's session holder.
    pub held: Option<i64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabKind {
    Agent { agent: Agent, id: String, cwd: String, account: String, args: Vec<String> },
    Shell { title: String, cwd: String },
    Editor { path: String },
    Markdown { path: String, is_in_ide: bool },
    Browser { url: String, title: String, opened_by_plugin: String, opened_by: String },
    AtlasView { view: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Panes {
    pub tree: Pane,
    pub focused: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Pane {
    Leaf(usize),
    Split { is_down: bool, ratio: f64, halves: Box<[Pane; 2]> },
}

#[derive(Clone, Debug, PartialEq)]
pub struct OpenFiles {
    pub folder: String,
    pub is_project: bool,
    pub is_current: bool,
    pub tabs: Tabs,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Atlas {
    pub id: String,
    /// The file that it is being moved from. Pi hasn't written the new one yet, so this is the only one there is.
    pub from: Option<String>,
    /// The model that it was started with last.
    pub model: String,
    pub tabs: Tabs,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Past {
    pub agent: Agent,
    pub about: PastAbout,
}

stored! {
    struct PastAbout {
        id: String,
        cwd: String,
        project: String,
        title: String,
        /// The user gave it its title.
        is_named: bool = "named",
        used: i64,
        model: String,
        account: String,
        args: Vec<String>,
        transcript: String,
        codex: bool,
    }

    struct Sidebar {
        pinned_projects: Vec<String>,
        pinned_sessions: Vec<String>,
        hidden_projects: Vec<String>,
        hidden_sessions: Vec<String>,
        expanded: Vec<String>,
        sort: BTreeMap<String, String>,
        folded: BTreeMap<String, bool>,
        view: String,
        show_hidden: bool,
    }

    struct Layout {
        left_open: Option<bool>,
        right_open: Option<bool>,
        left_width: Option<f64>,
        right_width: Option<f64>,
        left_tab: String,
        panels: Vec<String>,
        collapsed: Vec<String>,
        drawer_open: bool,
        drawer_pinned: Option<bool>,
        drawer_width: Option<f64>,
    }

    struct FilesTab {
        recent_folders: Vec<String>,
        expanded: Vec<Expanded>,
        checkouts: Vec<Checkout>,
        hide_ignored: Option<bool>,
        /// (they are in [`Workspace::open_files`])
        folder_sessions: Vec<SavedFiles>,
    }
    struct Expanded {
        root: String,
        dirs: Vec<String>,
    }
    struct Checkout {
        base: String,
        path: String,
    }

    /// `None`, or an empty text: v1's own choice.
    struct Settings {
        home_dir: String,
        folders: Folders,
        /// (what an older v1 called the two; [`Settings::meaning`])
        notes_dir: String,
        chats_dir: String,
        theme: String,
        appearance: String,
        text_size: String,
        terminal_text_size: Option<f64>,
        reduce_motion: Option<bool>,
        dim_panes: Option<bool>,
        agent_name: String,
        agent_model: String,
        last_harness: String,
        claude_skip_permissions: Option<bool>,
        codex_full_access: Option<bool>,
        claude_usage_statusline: Option<bool>,
        claude_usage_background: Option<bool>,
        pi_flags: String,
        claude_flags: String,
        codex_flags: String,
        agy_flags: String,
        copilot_flags: String,
        pi_extensions: BTreeMap<String, bool>,
        pi_path: String,
        claude_accounts: Vec<Account>,
        codex_accounts: Vec<Account>,
        claude_account_last: String,
        claude_account_default: String,
        codex_account_last: String,
        codex_account_default: String,
        agy_account_last: String,
        permission_level: String,
        dial_mods: String,
        dial_atlas_memory: String,
        dial_atlas_skills: String,
        /// Who is asked before what: by caller and kind of command.
        confirm: BTreeMap<String, BTreeMap<String, String>>,
        confirm_close: BTreeMap<String, String>,
        notify: Option<bool>,
        bell: Bell,
        tidy_projects: Option<bool>,
        forgotten_projects: Vec<Project>,
        keep_sessions: Option<bool>,
        remote_machines: Option<bool>,
        machines_reachable: Option<bool>,
        web_access: Option<bool>,
        web_listen: String,
        jobs_path: String,
        jobs_paused: Option<bool>,
        job_limits: Limits,
        mods_enabled: Option<bool>,
        mods_paused: Option<bool>,
        mods_resumed_ts: Option<i64>,
        mod_allow_hide_rows: Option<bool>,
        atlas_learns: Option<bool>,
        /// (an older one's; [`Settings::meaning`])
        learning_paused: bool,
        prompt_recall_enabled: Option<bool>,
        memory_project_links: Vec<Link>,
        memory_fts_retention_days: Option<i64>,
        setup_seen: bool,
    }
    /// Where a part of the main folder is instead.
    struct Folders {
        jobs: String,
        memory: String,
        atlas: String,
        chats: String,
    }
    /// 0 or less: v1's own choice, and of money none. In dollars, seconds and numbers.
    struct Limits {
        max_cost: Option<f64>,
        day: Option<f64>,
        week: Option<f64>,
        month: Option<f64>,
        timeout: Option<f64>,
        stall: Option<f64>,
        max_turns: Option<f64>,
        concurrency: Option<f64>,
        loop_calls: Option<f64>,
        fail_pause: Option<f64>,
    }
    struct Account {
        dir: String,
        label: String,
        added: bool,
        removed: bool,
    }
    struct Link {
        a: String,
        b: String,
    }
    /// Each by `finished`, `waiting`, `errors` and `jobs`.
    struct Bell {
        finished: Option<bool>,
        waiting: Option<bool>,
        errors: Option<bool>,
        jobs: Option<bool>,
        dock: Option<bool>,
        /// (every group's `macos` is `never`; [`Settings::meaning`])
        os: Option<bool>,
        macos: Option<BTreeMap<String, String>>,
        sound: BTreeMap<String, String>,
    }
}

// ---- as it is saved

stored! {
    struct Saved {
        projects: Vec<Project>,
        selected_project: String,
        open_sessions: Vec<Option<SavedSession>>,
        current_session: Option<i64>,
        current_machine_session: Option<String>,
        files_sessions: Vec<SavedFiles>,
        home: Option<SavedAtlas>,
        claude_sessions: Vec<PastAbout>,
        copilot_sessions: Vec<PastAbout>,
        settings: Settings,
        sidebar: Sidebar,
        layout: Layout,
        files: FilesTab,
    }
    struct SavedSession {
        agent: String,
        pi_session_id: String,
        claude_session_id: String,
        cwd: String,
        project: String,
        session_dir: String,
        chat: bool,
        no_file: bool,
        origin_job: String,
        origin_run: String,
        tabs: Vec<Option<SavedTab>>,
        active_tab: i64,
        panes: Option<SavedPanes>,
        ide_panes: Option<SavedPanes>,
    }
    struct SavedAtlas {
        pi_session_id: String,
        fork_from: String,
        model_applied: String,
        held: Option<i64>,
        tabs: Vec<Option<SavedTab>>,
        active_tab: i64,
        panes: Option<SavedPanes>,
        ide_panes: Option<SavedPanes>,
    }
    struct SavedFiles {
        project: String,
        folder: String,
        current: bool,
        tabs: Vec<Option<SavedTab>>,
        active_tab: i64,
        ide_panes: Option<SavedPanes>,
    }
    struct SavedTab {
        kind: String,
        title: String,
        cwd: String,
        path: String,
        ide: bool,
        url: String,
        opened_by_mod: String,
        opened_by_name: String,
        claude_session_id: String,
        account: String,
        args: Vec<String>,
        view: String,
        held: Option<i64>,
    }
    struct SavedPanes {
        tree: Value,
        focused: Option<i64>,
        tab_pane: Vec<Option<i64>>,
        active: Vec<Option<i64>>,
    }
}

const NO_FOLDER: &str = "it names no folder";

impl Saved {
    fn meaning(self, home: &Path, at: &mut At) -> Workspace {
        let Self { mut projects, mut files, mut settings, .. } = self;
        at.retain("projects", &mut projects, NO_FOLDER, |project| project.cwd.starts_with('/'));
        let current = self.current_session.and_then(|current| usize::try_from(current).ok());
        let mut current_id = self.current_machine_session.filter(|_| self.current_session.is_none());
        let mut sessions = vec![];
        for (number, saved) in self.open_sessions.into_iter().enumerate() {
            let session = saved.and_then(|saved| at.within(format_args!(".open_sessions[{number}]"), |at| saved.meaning(at)));
            if current == Some(number) {
                current_id = session.as_ref().map(|session| session.id.clone());
            }
            sessions.extend(session);
        }
        let mut open_files = vec![];
        for (list, saved, is_project) in [(".files_sessions", self.files_sessions, true), (".files.folder_sessions", std::mem::take(&mut files.folder_sessions), false)] {
            for (number, saved) in saved.into_iter().enumerate() {
                open_files.extend(at.within(format_args!("{list}<{number}>"), |at| saved.meaning(is_project, at)));
            }
        }
        let atlas = self.home.and_then(|saved| at.within(".home", |at| saved.meaning(at)));
        let mut history = vec![];
        for (list, mut entries, is_copilot) in [("claude_sessions", self.claude_sessions, false), ("copilot_sessions", self.copilot_sessions, true)] {
            at.retain(list, &mut entries, "it has no id, or no project", |past| !past.id.is_empty() && past.project.starts_with('/'));
            let agent = |past: &PastAbout| {
                if is_copilot {
                    Agent::Copilot
                } else if past.codex {
                    Agent::Codex
                } else {
                    Agent::Claude
                }
            };
            history.extend(entries.into_iter().map(|about| Past { agent: agent(&about), about }));
        }
        settings.meaning(home);
        Workspace { projects, selected_project: self.selected_project, sessions, current: current_id, open_files, atlas, history, settings, sidebar: self.sidebar, layout: self.layout, files }
    }
}

impl Settings {
    /// What an older v1 wrote is what v1 takes it for today.
    fn meaning(&mut self, home: &Path) {
        let mut chats = std::mem::take(&mut self.chats_dir);
        let before = std::mem::take(&mut self.notes_dir);
        if self.home_dir.is_empty() && !before.is_empty() {
            self.home_dir = before;
            if !chats.starts_with('/') {
                chats = home.join("Chats").to_string_lossy().into_owned();
            }
        }
        if self.folders.chats.is_empty() && chats.starts_with('/') && chats != format!("{}/chats", self.home_dir.trim_end_matches('/')) {
            self.folders.chats = chats;
        }
        if std::mem::take(&mut self.learning_paused) {
            self.atlas_learns = Some(false);
        }
        self.bell.meaning();
    }
}

impl Bell {
    fn meaning(&mut self) {
        let groups = [("finished", self.finished), ("waiting", self.waiting), ("errors", self.errors), ("jobs", self.jobs)];
        let is_by_group = self.macos.is_some();
        let macos = self.macos.get_or_insert_default();
        let all_never = self.os.take() == Some(false);
        for (group, is_on) in groups {
            // before the two could be chosen apart, a group that was off in the bell had no banner and no sound either
            let is_off = is_on == Some(false) && !is_by_group;
            if is_off || all_never {
                macos.insert(group.into(), "never".into());
            }
            if is_off {
                self.sound.entry(group.into()).or_insert_with(|| "none".into());
            }
        }
    }
}

impl SavedSession {
    fn meaning(self, at: &mut At) -> Option<Session> {
        let is_pis = self.agent != "claude"; // (which stands for all the others)
        let id = if is_pis { self.pi_session_id } else { self.claude_session_id };
        let project = if self.project.is_empty() { self.cwd.clone() } else { self.project };
        if id.is_empty() || !project.starts_with('/') {
            at.lose("it has no id, or no project");
            return None;
        }
        let of_first = self.tabs.first().and_then(|tab| Agent::of_tab(&tab.as_ref()?.kind)).filter(|agent| *agent != Agent::Pi);
        let agent = if is_pis { Agent::Pi } else { of_first.unwrap_or(Agent::Claude) };
        let tabs = tabs(self.tabs, self.active_tab, self.panes, self.ide_panes, true, at);
        let from_job = (!self.origin_job.is_empty()).then_some((self.origin_job, self.origin_run));
        let cwd = if self.cwd.is_empty() { project.clone() } else { self.cwd };
        Some(Session { agent, id, project, cwd, session_dir: self.session_dir, is_chat: self.chat, has_no_file: self.no_file, from_job, tabs })
    }
}

impl SavedAtlas {
    fn meaning(self, at: &mut At) -> Option<Atlas> {
        let from = Some(self.fork_from).filter(|from| from.starts_with('/'));
        if self.pi_session_id.is_empty() && from.is_none() {
            at.lose("it has no id");
            return None;
        }
        let mut tabs = tabs(self.tabs, self.active_tab, self.panes, self.ide_panes, false, at);
        if let (Some(held), Some(first)) = (self.held, tabs.tabs.first_mut()) {
            first.held.get_or_insert(held);
        }
        Some(Atlas { id: self.pi_session_id, from, model: self.model_applied, tabs })
    }
}

impl SavedFiles {
    fn meaning(self, is_project: bool, at: &mut At) -> Option<OpenFiles> {
        let folder = if is_project { self.project } else { self.folder };
        if !folder.starts_with('/') {
            at.lose(NO_FOLDER);
            return None;
        }
        // (nothing but files is in there, so each is in the files' panes)
        let mut tabs = tabs(self.tabs, self.active_tab, None, self.ide_panes.clone(), true, at);
        if let Some((_, places)) = self.ide_panes.and_then(|panes| panes.meaning()) {
            tabs.tabs.iter_mut().for_each(|tab| (tab.pane, tab.is_shown) = places.of(tab.place));
        }
        Some(OpenFiles { folder, is_project, is_current: self.current, tabs })
    }
}

/// `has_ide`: files have panes of their own. (Atlas has none.)
fn tabs(saved: Vec<Option<SavedTab>>, active: i64, panes: Option<SavedPanes>, file_panes: Option<SavedPanes>, has_ide: bool, at: &mut At) -> Tabs {
    let mut layout = |key: &str, saved: Option<SavedPanes>| {
        let saved = saved?;
        let read = saved.meaning();
        if read.is_none() {
            at.within(key, |at| at.lose("it is no layout, so all is in one pane"));
        }
        read
    };
    let ((panes, main), files) = (layout(".panes", panes).unzip(), file_panes.filter(|_| has_ide).map(|saved| layout(".ide_panes", Some(saved)).unzip()));
    let mut tabs = vec![];
    for (place, tab) in saved.into_iter().enumerate() {
        let Some(tab) = tab else { continue };
        let is_file = tab.kind == "editor" || tab.kind == "markdown" && tab.ide;
        let places = files.as_ref().filter(|_| is_file).map_or(&main, |(_, places)| places);
        let (pane, is_shown) = places.as_ref().map_or((None, false), |places| places.of(place));
        let held = tab.held;
        if let Some(kind) = at.within(format_args!(".tabs[{place}]"), |at| tab.meaning(at)) {
            tabs.push(Tab { place, kind, pane, is_shown, held });
        }
    }
    Tabs { tabs, active, panes, file_panes: files.and_then(|(panes, _)| panes) }
}

impl SavedTab {
    fn meaning(self, at: &mut At) -> Option<TabKind> {
        let agent = Agent::of_tab(&self.kind);
        let kind = match &*self.kind {
            _ if agent.is_some() => TabKind::Agent { agent: agent?, id: self.claude_session_id, cwd: self.cwd, account: self.account, args: self.args },
            "shell" => TabKind::Shell { title: self.title, cwd: self.cwd },
            "editor" if self.path.starts_with('/') => TabKind::Editor { path: self.path },
            "markdown" if self.path.starts_with('/') => TabKind::Markdown { path: self.path, is_in_ide: self.ide },
            "browser" if !self.url.is_empty() => TabKind::Browser { url: self.url, title: self.title, opened_by_plugin: self.opened_by_mod, opened_by: self.opened_by_name },
            "atlas_view" if !self.view.is_empty() => TabKind::AtlasView { view: self.view },
            "editor" | "markdown" | "browser" | "atlas_view" => {
                at.lose("it doesn't say what is in it");
                return None;
            }
            _ => {
                at.lose("nobody knows this kind of tab");
                return None;
            }
        };
        Some(kind)
    }
}

/// For each tab its pane, and for each pane the tab that it shows.
struct PaneOf {
    panes: usize,
    pane: Vec<Option<i64>>,
    shown: Vec<Option<i64>>,
}

impl PaneOf {
    fn of(&self, tab: usize) -> (Option<usize>, bool) {
        let pane = self.pane.get(tab).copied().flatten().and_then(|pane| usize::try_from(pane).ok()).filter(|pane| *pane < self.panes);
        (pane, pane.is_some_and(|pane| self.shown.get(pane).copied().flatten() == i64::try_from(tab).ok()))
    }
}

impl SavedPanes {
    /// `None`: it is no tree of panes that v1 would show.
    fn meaning(self) -> Option<(Panes, PaneOf)> {
        const MOST: usize = 8;
        let mut leaves = vec![];
        let tree = pane(&self.tree, &mut leaves).filter(|_| leaves.len() <= MOST)?;
        let (panes, first) = (leaves.len(), leaves[0]);
        leaves.sort_unstable();
        if leaves.iter().enumerate().any(|(number, leaf)| number != *leaf) {
            return None;
        }
        let focused = self.focused.and_then(|pane| usize::try_from(pane).ok()).filter(|pane| *pane < panes).unwrap_or(first);
        Some((Panes { tree, focused }, PaneOf { panes, pane: self.tab_pane, shown: self.active }))
    }
}

fn pane(value: &Value, leaves: &mut Vec<usize>) -> Option<Pane> {
    let node: &Map<String, Value> = value.as_object()?;
    if let Some(leaf) = node.get("pane") {
        let leaf = usize::try_from(leaf.as_u64().filter(|_| !node.contains_key("split"))?).ok()?;
        leaves.push(leaf);
        return Some(Pane::Leaf(leaf));
    }
    let is_down = match node.get("split")?.as_str()? {
        "right" => false,
        "down" => true,
        _ => return None,
    };
    let ratio = node.get("ratio")?.as_f64()?.clamp(0.05, 0.95);
    let halves = Box::new([pane(node.get("a")?, leaves)?, pane(node.get("b")?, leaves)?]);
    Some(Pane::Split { is_down, ratio, halves })
}

impl Unread for Workspace {}
impl Unread for Vec<Aside> {
    fn unread(&self, _: &str, to: &mut Vec<super::Lost>) {
        self.iter().for_each(|aside| aside.file.holds.unread(&aside.file.name, to));
    }
}

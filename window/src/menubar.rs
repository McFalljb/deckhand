//! The application's menus, built from one table over `deckhand_kit::ACTIONS`: labels, shortcuts and
//! what a click runs are the palette's. macOS shows them in its menu bar; elsewhere the same menus
//! are what gpui-component's `AppMenuBar` draws.
//!
//! What is not in `ACTIONS` is the platform's own (Hide, Minimize...), an edit action that goes to
//! whatever has the keyboard, as its key does, or one of the window's commands that only a menu has
//! (Find next...). Every item has a stable id, the Odin window's: `MenuState` and scenes name it.

use std::{collections::HashSet, rc::Rc};

pub use deckhand_kit::RunAction;
use deckhand_kit::{ACTIONS, ActionSpec, action};
use gpui_kit::{
    Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke, Menu, MenuItem, NoAction, OsAction, Unbind, actions,
    component::{global_state::GlobalState, input},
};

actions!(deckhand_menu, [About, Hide, HideOthers, ShowAll, Minimize, Zoom, FullScreen, BringAllToFront, EmergencyUiReset, ChooseUi, ReloadUiFiles, ShowSettingsTab]);

/// What a menu or a shortcut asks of the window. The rest is done here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MenuCommand {
    Run(&'static ActionSpec),
    About,
    /// The keyboard goes from a list back to the tab on screen.
    LeaveList,
    ReloadUiFiles,
    /// `ProtectedHostLayer::emergency_reset`.
    EmergencyReset,
    ChooseUi,
}

/// What the items show, by item id: an action's own, or the one in `MENUS`.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MenuState {
    pub checked: HashSet<&'static str>,
    pub disabled: HashSet<&'static str>,
    /// Something modal is up (a protected prompt, the job sheet): every action but Quit waits.
    pub blocked: bool,
}

impl MenuState {
    /// Of an action or another command of the window's, which waits while `blocked`.
    fn enabled(&self, id: &str) -> bool {
        id == "quit" || !self.blocked && !self.disabled.contains(id)
    }
}

type RunCommand = Rc<dyn Fn(MenuCommand, &mut App)>;

/// The state shown now, and who runs a command.
struct MenuBar {
    state: MenuState,
    run: RunCommand,
    /// The keys that run an action.
    keys: Vec<String>,
}

impl Global for MenuBar {}

/// Binds the shortcuts and shows the menus. `shortcut` is an action's key now: its
/// `default_shortcut`, unless the user's `keys.json` says otherwise. Call it once, after
/// `gpui_kit::init`.
pub fn install(cx: &mut App, shortcut: impl Fn(&ActionSpec) -> Option<String>, run: impl Fn(MenuCommand, &mut App) + 'static) {
    let keys = action_keys(&shortcut).into_iter().map(|(keys, _)| keys).collect();
    let bindings = key_bindings(cx, shortcut);
    cx.bind_keys(bindings);
    cx.set_global(MenuBar { state: MenuState::default(), run: Rc::new(run), keys });

    fn command(cx: &mut App, command: MenuCommand) {
        let run = cx.global::<MenuBar>().run.clone();
        run(command, cx);
    }
    // deferred: a menu's action may arrive while the active window is being updated
    fn in_window(cx: &mut App, f: fn(&mut gpui_kit::Window)) {
        cx.defer(move |cx| {
            if let Some(window) = cx.active_window() {
                window.update(cx, |_, window, _| f(window)).ok();
            }
        });
    }
    /// Runs what the item `id` is, if it does something now. Else its key is for what has the keyboard
    /// (⌘L is a browser tab's own), but for what is under something modal.
    fn ask(cx: &mut App, id: &str, run: MenuCommand) {
        let state = &cx.global::<MenuBar>().state;
        if state.enabled(id) {
            command(cx, run);
        } else if !state.blocked {
            cx.propagate();
        }
    }
    cx.on_action(|action: &RunAction, cx| ask(cx, action.spec().id, MenuCommand::Run(action.spec())));
    // the window's commands, which wait as the actions do
    fn on_window_command<A: Action>(cx: &mut App, id: &'static str, run: MenuCommand) {
        cx.on_action(move |_: &A, cx| ask(cx, id, run));
    }
    on_window_command::<ShowSettingsTab>(cx, "settings_tab", MenuCommand::Run(action("settings").expect("it is in ACTIONS")));
    on_window_command::<ReloadUiFiles>(cx, "reload_ui_files", MenuCommand::ReloadUiFiles);
    cx.on_action(|_: &About, cx| command(cx, MenuCommand::About));
    cx.on_action(|_: &deckhand_kit::LeaveList, cx| command(cx, MenuCommand::LeaveList));
    on_window_command::<ChooseUi>(cx, "choose_ui", MenuCommand::ChooseUi);
    cx.on_action(|_: &EmergencyUiReset, cx| command(cx, MenuCommand::EmergencyReset));
    cx.on_action(|_: &Hide, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    cx.on_action(|_: &Minimize, cx| in_window(cx, |w| w.minimize_window()));
    cx.on_action(|_: &Zoom, cx| in_window(cx, |w| w.zoom_window()));
    cx.on_action(|_: &FullScreen, cx| in_window(cx, |w| w.toggle_fullscreen()));
    show(cx);
}

/// Binds the actions' shortcuts as they are now, in place of those before.
pub fn rebind(cx: &mut App, shortcut: impl Fn(&ActionSpec) -> Option<String>) {
    let new = action_keys(shortcut);
    let programs = programs_keys(&new, cx);
    let old = std::mem::replace(&mut cx.global_mut::<MenuBar>().keys, new.iter().map(|(keys, _)| keys.clone()).collect());
    let name = RunAction::of(&ACTIONS[0]).name();
    // later bindings win: the old keys run nothing here (another action's binding on them stays), then the new
    let gone = old.into_iter().map(|keys| (keys, Box::new(Unbind(name.into())) as Box<dyn Action>));
    let bindings: Vec<_> = gone.chain(new.into_iter().map(|(keys, run)| (keys, Box::new(run) as Box<dyn Action>))).filter_map(|(keys, action)| binding(&keys, action, cx)).chain(programs).collect();
    cx.bind_keys(bindings);
    show(cx);
}

/// Shows `state`; nothing is rebuilt when it is what the menus show already.
pub fn update(cx: &mut App, state: MenuState) {
    if cx.global::<MenuBar>().state != state {
        cx.global_mut::<MenuBar>().state = state;
        show(cx);
    }
}

/// Whether the action `id` runs now, in the menus or by its shortcut alone.
#[cfg(test)]
pub fn is_enabled(cx: &App, id: &str) -> bool {
    cx.global::<MenuBar>().state.enabled(id)
}

/// Whether the item `id` is enabled and checked now; `None` when the menus have no such item.
#[cfg(test)]
pub fn item_state(cx: &App, id: &str) -> Option<(bool, bool)> {
    item(cx, id).map(|(_, enabled, checked)| (enabled, checked))
}

/// What a click on the item `id` runs, and whether it is enabled and checked now; `None` when the menus
/// have no such item. One of Edit's is for what has the keyboard: it is grey while nothing there takes it.
#[cfg(any(test, feature = "test-hooks"))]
pub fn item(cx: &App, id: &str) -> Option<(Box<dyn Action>, bool, bool)> {
    fn find<'a>(items: &'a [Item], id: &str) -> Option<&'a Item> {
        items.iter().find_map(|item| if let Sub(_, items) = item { find(items, id) } else { Some(item).filter(|item| item.id() == Some(id)) })
    }
    let state = &cx.global::<MenuBar>().state;
    let item = MENUS.iter().find_map(|(_, items)| find(items, id))?;
    let MenuItem::Action { action, checked, disabled, .. } = menu_item(item, state) else { return None };
    Some((action, !disabled, checked))
}

fn show(cx: &mut App) {
    let state = cx.global::<MenuBar>().state.clone();
    cx.set_menus(menus(&state));
    let owned = menus(&state).into_iter().map(Menu::owned).collect();
    GlobalState::global_mut(cx).set_app_menus(owned);
}

fn binding(keys: &str, action: Box<dyn Action>, cx: &App) -> Option<KeyBinding> {
    KeyBinding::load(keys, action, None, false, None, cx).ok()
}

/// Each action's keys, and the other way a press reports them after it: a menu shows an action's first.
fn action_keys(shortcut: impl Fn(&ActionSpec) -> Option<String>) -> Vec<(String, RunAction)> {
    let mut all = Vec::new();
    for spec in ACTIONS {
        let Some(keys) = shortcut(spec) else { continue };
        let typed = as_typed(&keys);
        all.extend([Some(keys), typed].into_iter().flatten().map(|keys| (keys, RunAction::of(spec))));
    }
    all
}

/// A key without ⌘ or ⌥ is for the program in a terminal or an app tab. These go behind the actions' own:
/// of two bindings the later one wins.
fn programs_keys(keys: &[(String, RunAction)], cx: &App) -> Vec<KeyBinding> {
    let theirs = |keys: &str| KeyBinding::load(keys, Box::new(NoAction), KeyBindingContextPredicate::parse("Terminal || AppTab").ok().map(Rc::new), false, None, cx).ok();
    keys.iter().filter(|(keys, _)| !["cmd", "alt"].iter().any(|held| keys.contains(held))).filter_map(|(keys, _)| theirs(keys)).collect()
}

/// Every action's shortcut, in the menus or not, and the platform items'. One that does not parse
/// is left out.
pub fn key_bindings(cx: &App, shortcut: impl Fn(&ActionSpec) -> Option<String>) -> Vec<KeyBinding> {
    let keys = action_keys(shortcut);
    let programs = programs_keys(&keys, cx);
    let mut bindings: Vec<_> = keys.into_iter().filter_map(|(keys, run)| binding(&keys, Box::new(run), cx)).collect();
    bindings.extend(programs);
    let own: [(&str, Box<dyn Action>); 4] = [("cmd-h", Box::new(Hide)), ("alt-cmd-h", Box::new(HideOthers)), ("cmd-m", Box::new(Minimize)), ("ctrl-cmd-f", Box::new(FullScreen))];
    bindings.extend(own.into_iter().filter_map(|(keys, action)| binding(keys, action, cx)));
    bindings
}

/// Whether this key is Quit's now.
pub fn quits(key: &Keystroke, cx: &App) -> bool {
    let quit = RunAction::new("quit").expect("it is in ACTIONS");
    let keymap = cx.key_bindings();
    let (bound, _) = keymap.borrow().bindings_for_input(std::slice::from_ref(key), &[]);
    bound.first().is_some_and(|binding| binding.action().partial_eq(&quit))
}

/// The other way a key press reports a shortcut on a punctuation key: macOS gives `shift-cmd-]` as
/// `cmd-}`, the character Shift makes without the Shift, and ⌘+ is pressed as ⌘= too.
fn as_typed(keys: &str) -> Option<String> {
    if keys == "cmd-+" {
        return Some("cmd-=".into());
    }
    // the last key may be the separator itself: `shift-cmd--`
    let (mods, plain) = match keys.strip_suffix("--") {
        Some(mods) => (mods, "-"),
        None => keys.rsplit_once('-')?,
    };
    let (_, shifted) =
        [("]", "}"), ("[", "{"), ("\\", "|"), ("`", "~"), ("/", "?"), (".", ">"), (",", "<"), ("=", "+"), ("-", "_"), (";", ":"), ("'", "\"")].into_iter().find(|(key, _)| *key == plain)?;
    let mut parts: Vec<&str> = mods.split('-').filter(|m| *m != "shift").collect();
    if parts.len() == mods.split('-').count() {
        return None; // no Shift in it
    }
    parts.push(shifted);
    Some(parts.join("-"))
}

// ---- the table ----

enum Item {
    /// An entry of `ACTIONS`, under its own label.
    Run(&'static str),
    /// The same under the menu's wording.
    Titled(&'static str, &'static str),
    /// By id and title: the window's command that is not in `ACTIONS`. It waits as they do.
    Window(&'static str, &'static str, fn() -> Box<dyn Action>),
    /// The platform's, or one that never waits.
    Own(&'static str, &'static str, fn() -> Box<dyn Action>),
    /// Goes to what has the keyboard.
    Edit(&'static str, &'static str, fn() -> Box<dyn Action>, OsAction),
    Sub(&'static str, &'static [Item]),
    Separator,
}

use Item::{Edit, Own, Run, Separator, Sub, Titled, Window};

impl Item {
    fn id(&self) -> Option<&'static str> {
        match self {
            Run(id) | Titled(id, _) | Window(id, ..) | Own(id, ..) | Edit(id, ..) => Some(id),
            Sub(..) | Separator => None,
        }
    }

    /// Whether it is enabled and checked.
    fn shown(&self, state: &MenuState) -> (bool, bool) {
        let Some(id) = self.id() else { return (true, false) };
        let enabled = if let Own(..) | Edit(..) = self { !state.disabled.contains(id) } else { state.enabled(id) };
        (enabled, state.checked.contains(id))
    }
}

const MENUS: &[(&str, &[Item])] = &[
    (
        "Deckhand",
        &[
            Own("about", "About Deckhand", || Box::new(About)),
            Run("check_updates"),
            Separator,
            Run("settings"),
            Run("setup"),
            Run("edit_ui"),
            Separator,
            Own("hide", "Hide Deckhand", || Box::new(Hide)),
            Own("hide_others", "Hide Others", || Box::new(HideOthers)),
            Own("show_all", "Show All", || Box::new(ShowAll)),
            Separator,
            Run("quit"),
            Run("quit_stop_sessions"),
        ],
    ),
    (
        "File",
        &[
            Titled("add_project", "New Workspace…"),
            Run("new_dry_dock"),
            Run("machine_add"),
            Separator,
            Run("new_menu"),
            Run("new_chat"),
            Titled("new_session", "New session in project"),
            Run("new_shell_tab"),
            Run("new_claude_tab"),
            Run("new_browser_tab"),
            Separator,
            Run("open_file"),
            Run("open_folder"),
            Run("save_file"),
            Run("save_all"),
            Run("recovered_files"),
            Separator,
            Run("close_tab"),
            Run("reopen_closed_tab"),
        ],
    ),
    (
        "Edit",
        &[
            Edit("undo", "Undo", || Box::new(input::Undo), OsAction::Undo),
            Edit("redo", "Redo", || Box::new(input::Redo), OsAction::Redo),
            Separator,
            Edit("cut", "Cut", || Box::new(input::Cut), OsAction::Cut),
            Edit("copy", "Copy", || Box::new(input::Copy), OsAction::Copy),
            Edit("paste", "Paste", || Box::new(input::Paste), OsAction::Paste),
            Edit("select_all", "Select All", || Box::new(input::SelectAll), OsAction::SelectAll),
            Sub(
                "Selection",
                &[
                    Run("select_next_occurrence"),
                    Run("select_all_occurrences"),
                    Run("add_cursor_above"),
                    Run("add_cursor_below"),
                    Separator,
                    Run("expand_selection"),
                    Run("shrink_selection"),
                    Run("goto_bracket"),
                ],
            ),
            Sub(
                "Lines",
                &[
                    Run("toggle_comment"),
                    Run("toggle_block_comment"),
                    Separator,
                    Run("move_line_up"),
                    Run("move_line_down"),
                    Run("duplicate_line_up"),
                    Run("duplicate_line_down"),
                    Run("delete_line"),
                    Run("join_lines"),
                    Separator,
                    Run("indent_lines"),
                    Run("outdent_lines"),
                ],
            ),
            Sub("Code view", &[Run("toggle_wrap"), Run("toggle_whitespace"), Separator, Run("fold"), Run("unfold"), Run("fold_all"), Run("unfold_all")]),
            Separator,
            Titled("find_in_file", "Find…"),
            Run("find_replace"),
            Run("find_next"),
            Run("find_prev"),
            Titled("search_project", "Project Search…"),
            Titled("replace_project", "Project Replace…"),
            Run("undo_replace"),
            Run("search_next"),
            Run("search_prev"),
            Titled("browser_find", "Find in page"),
            Run("term_find"),
            Run("term_prev_prompt"),
            Run("term_next_prompt"),
            Run("goto_line"),
            Run("goto_symbol"),
            Run("go_back"),
            Run("go_forward"),
            Separator,
            Run("diff_head"),
            Run("next_change"),
            Run("prev_change"),
            Run("revert_change"),
            Run("stage_change"),
            Sub("Git", &[Run("git_branches"), Run("git_sync"), Separator, Run("git_history"), Run("file_history"), Separator, Run("toggle_blame"), Run("toggle_blame_all"), Run("show_commit")]),
            Separator,
            Run("filter"),
        ],
    ),
    (
        "View",
        &[
            Titled("palette", "Command Palette"),
            Separator,
            Titled("toggle_left", "Toggle Sidebar"),
            Titled("toggle_right", "Toggle Inspector"),
            Sub("Mode", &[Titled("show_sessions", "Desk"), Titled("show_files", "IDE"), Titled("show_jobs", "Jobs"), Titled("toggle_agent", "Atlas"), Titled("show_mods", "Mods")]),
            Window("settings_tab", "Settings", || Box::new(ShowSettingsTab)),
            Run("attention_view"),
            Run("deck_view"),
            Run("show_fleet"),
            Run("show_tools"),
            Run("show_tool_library"),
            Run("show_project_settings"),
            Run("changes_open"),
            Run("notifications"),
            Run("markdown_preview"),
            Separator,
            Run("split_right"),
            Run("split_down"),
            Run("zoom_pane"),
            Run("equalize_panes"),
            Run("close_pane"),
            Separator,
            Sub(
                "Themes",
                &[
                    Titled("look_deckhand", "Deckhand Signature"),
                    Titled("look_standard", "Standard"),
                    Titled("look_warm", "Warm"),
                    Titled("look_ghostty", "Ghostty"),
                    Separator,
                    Titled("appearance_system", "System"),
                    Titled("appearance_light", "Light"),
                    Titled("appearance_dark", "Dark"),
                ],
            ),
            Run("reduce_motion"),
            Run("dim_panes"),
            Run("text_bigger"),
            Run("text_smaller"),
            Run("text_reset"),
            Separator,
            Titled("browser_zoom_in", "Zoom page in"),
            Titled("browser_zoom_out", "Zoom page out"),
            Titled("browser_zoom_reset", "Page actual size"),
            Titled("browser_devtools", "Developer tools"),
            Run("inspect_ui"),
            Separator,
            Own("full_screen", "Toggle Full Screen", || Box::new(FullScreen)),
        ],
    ),
    (
        "Session",
        &[
            Run("restart_session"),
            Run("close_session"),
            Separator,
            Run("next_session"),
            Run("prev_session"),
            Run("recent_session"),
            Run("least_recent_session"),
            Sub("Go to", &[Run("session_1"), Run("session_2"), Run("session_3"), Run("session_4"), Run("session_5"), Run("session_6")]),
            Separator,
            Run("next_needing_you"),
            Run("prev_needing_you"),
            Run("peek_next_needing_you"),
            Run("mark_unread"),
            Run("mark_all_read"),
            Separator,
            Run("ask_agent"),
        ],
    ),
    (
        "Window",
        &[
            Own("minimize", "Minimize", || Box::new(Minimize)),
            Own("zoom", "Zoom", || Box::new(Zoom)),
            Separator,
            Run("next_tab"),
            Run("prev_tab"),
            Run("recent_tab"),
            Sub("Go to Tab", &[Run("tab_1"), Run("tab_2"), Run("tab_3"), Run("tab_4"), Run("tab_5"), Run("tab_6"), Run("tab_7"), Run("tab_8"), Run("tab_9")]),
            Separator,
            Run("focus_pane_left"),
            Run("focus_pane_right"),
            Run("focus_pane_up"),
            Run("focus_pane_down"),
            Run("move_tab_left"),
            Run("move_tab_right"),
            Run("move_tab_up"),
            Run("move_tab_down"),
            Separator,
            Own("front", "Bring All to Front", || Box::new(BringAllToFront)),
        ],
    ),
    (
        "Help",
        &[
            Run("user_guide"),
            Run("shortcuts"),
            Separator,
            Window("choose_ui", "Appearance & UI…", || Box::new(ChooseUi)),
            Window("reload_ui_files", "Reload UI Files", || Box::new(ReloadUiFiles)),
            // the chord is the protected layer's own, not a binding a menu could show
            Own("emergency_reset", "Emergency UI Reset (⌃⌥⇧Esc)", || Box::new(EmergencyUiReset)),
        ],
    ),
];

pub fn menus(state: &MenuState) -> Vec<Menu> {
    MENUS.iter().map(|(name, items)| Menu::new(*name).items(items.iter().map(|i| menu_item(i, state)))).collect()
}

fn menu_item(item: &Item, state: &MenuState) -> MenuItem {
    let run = |id: &str| RunAction::new(id).unwrap_or_else(|| panic!("the menus name {id}, which is not in ACTIONS"));
    let (enabled, checked) = item.shown(state);
    let shown = |name: &'static str, action, os_action| MenuItem::Action { name: name.into(), action, os_action, checked, disabled: !enabled };
    match item {
        Run(id) => shown(run(id).spec().label, Box::new(run(id)), None),
        Titled(id, title) => shown(title, Box::new(run(id)), None),
        Window(_, title, action) | Own(_, title, action) => shown(title, action(), None),
        Edit(_, title, action, os) => shown(title, action(), Some(*os)),
        Sub(title, items) => MenuItem::submenu(Menu::new(*title).items(items.iter().map(|i| menu_item(i, state)))),
        Separator => MenuItem::separator(),
    }
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap, path::Path, sync::Arc};

    use gpui_kit::prelude::*;
    use gpui_kit::{HeadlessAppContext, Keystroke, NoopTextSystem, OperatingSystem};

    use super::*;

    /// Every item that can be clicked, submenus' too: its title, action, and whether it is checked
    /// and disabled.
    fn flat(menus: Vec<Menu>) -> Vec<(String, Box<dyn Action>, bool, bool)> {
        fn walk(items: Vec<MenuItem>, out: &mut Vec<(String, Box<dyn Action>, bool, bool)>) {
            for item in items {
                match item {
                    MenuItem::Action { name, action, checked, disabled, .. } => out.push((name.to_string(), action, checked, disabled)),
                    MenuItem::Submenu(menu) => walk(menu.items, out),
                    MenuItem::Separator | MenuItem::SystemMenu(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        for menu in menus {
            walk(menu.items, &mut out);
        }
        out
    }

    fn run_id(action: &dyn Action) -> Option<&'static str> {
        action.as_any().downcast_ref::<RunAction>().map(|run| run.spec().id)
    }

    fn defaults(spec: &ActionSpec) -> Option<String> {
        spec.default_shortcut.map(str::to_string)
    }

    #[test]
    fn every_item_is_a_real_action_listed_once() {
        // building them panics on an id that is not in ACTIONS
        let items = flat(menus(&MenuState::default()));
        let mut seen = HashSet::new();
        for (title, action, ..) in &items {
            assert!(!title.is_empty());
            let key = run_id(action.as_ref()).unwrap_or_else(|| action.name());
            assert!(seen.insert(key), "{title}: {key} is in the menus twice");
        }
        for m in MENUS {
            let titles: Vec<String> = flat(vec![Menu::new(m.0).items(m.1.iter().map(|i| menu_item(i, &MenuState::default())))]).into_iter().map(|i| i.0).collect();
            assert_eq!(titles.iter().collect::<HashSet<_>>().len(), titles.len(), "{}: two items with one title", m.0);
        }
    }

    fn ids() -> Vec<&'static str> {
        fn walk(items: &'static [Item], out: &mut Vec<&'static str>) {
            for item in items {
                out.extend(item.id());
                if let Sub(_, items) = item {
                    walk(items, out);
                }
            }
        }
        let mut out = Vec::new();
        MENUS.iter().for_each(|(_, items)| walk(items, &mut out));
        out
    }

    /// What the menus have offered since the window was Odin's, by its id: scenes and users know them.
    /// (Looks that are gone are not among them.)
    #[rustfmt::skip]
    const OFFERED: &[&str] = &[
        "check_updates", "settings", "setup", "edit_ui", "quit", "quit_stop_sessions", "new_menu", "new_chat", "new_session", "new_shell_tab", "new_claude_tab", "new_browser_tab",
        "add_project", "new_dry_dock", "machine_add", "open_folder", "open_file", "close_tab", "restart_session", "close_session", "reopen_closed_tab", "save_file",
        "select_all_occurrences", "find_in_file", "browser_find", "term_find", "term_prev_prompt", "term_next_prompt", "goto_line", "goto_symbol", "search_project", "filter", "inspect_ui",
        "toggle_left", "show_sessions", "attention_view", "deck_view", "show_files", "show_jobs", "show_tools", "show_tool_library", "show_project_settings", "show_fleet", "changes_open",
        "toggle_right", "palette", "notifications", "toggle_agent", "markdown_preview", "appearance_system", "appearance_light", "appearance_dark", "look_warm", "look_ghostty",
        "reduce_motion", "dim_panes", "text_bigger", "text_smaller", "text_reset", "browser_zoom_in", "browser_zoom_out", "browser_zoom_reset", "browser_devtools", "next_tab", "prev_tab",
        "tab_1", "tab_2", "tab_3", "tab_4", "tab_5", "tab_6", "tab_7", "tab_8", "tab_9", "split_right", "split_down", "close_pane", "equalize_panes", "zoom_pane", "focus_pane_left",
        "focus_pane_right", "focus_pane_up", "focus_pane_down", "move_tab_left", "move_tab_right", "move_tab_up", "move_tab_down", "next_session", "prev_session", "next_needing_you",
        "prev_needing_you", "peek_next_needing_you", "recent_session", "least_recent_session", "session_1", "session_2", "session_3", "session_4", "session_5", "session_6", "mark_unread",
        "mark_all_read", "user_guide", "shortcuts", "about", "hide", "hide_others", "show_all", "undo", "redo", "cut", "copy", "paste", "select_all", "find_replace", "find_next",
        "find_prev", "settings_tab", "full_screen", "minimize", "zoom", "front",
    ];

    /// The menus offer all of those, each item once.
    #[test]
    fn offers_every_item_there_has_been() {
        let ours = ids();
        assert_eq!(ours.iter().collect::<HashSet<_>>().len(), ours.len(), "two items have one id");
        assert_eq!(OFFERED.iter().filter(|id| !ours.contains(id)).collect::<Vec<_>>(), Vec::<&&str>::new());

        // and what the scene about the menus asks for
        let scene = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../tests/scripts/menu.txt")).unwrap();
        let asked: Vec<&str> = scene.lines().filter_map(|l| l.strip_prefix("assert_menu ").or(l.strip_prefix("menu "))).map(|l| l.split(' ').next().unwrap()).collect();
        assert!(asked.contains(&"find_next") && asked.contains(&"settings_tab"));
        assert_eq!(asked.into_iter().filter(|id| !ours.contains(id)).collect::<Vec<_>>(), Vec::<&str>::new());
    }

    #[test]
    fn one_key_runs_one_action() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let bindings = cx.update(|cx| key_bindings(cx, defaults));
        let mut keys: HashMap<String, String> = HashMap::new();
        for b in bindings.iter().filter(|b| b.predicate().is_none()) {
            let [stroke] = b.keystrokes() else { panic!("a menu shows single keys only") };
            let runs = run_id(b.action()).unwrap_or(b.action().name()).to_string();
            if let Some(other) = keys.insert(stroke.inner().unparse(OperatingSystem::Mac), runs.clone()) {
                panic!("{:?} runs {other} and {runs}", stroke.inner());
            }
        }
        for spec in ACTIONS {
            let bound = bindings.iter().find(|b| run_id(b.action()) == Some(spec.id)).map(|b| b.keystrokes()[0].inner().clone());
            assert_eq!(bound, spec.default_shortcut.map(|k| Keystroke::parse(k).unwrap()), "{}: the first binding is what the menu shows", spec.id);
        }
        // as macOS reports the presses of ⇧⌘], ⌥⇧⌘` and ⌘=
        for (typed, id) in [("cmd-}", "next_tab"), ("alt-cmd-~", "least_recent_session"), ("cmd-=", "text_bigger")] {
            let press = Keystroke::parse(typed).unwrap();
            assert!(bindings.iter().any(|b| run_id(b.action()) == Some(id) && press.should_match(&b.keystrokes()[0])), "{typed} does not run {id}");
        }
        // and a key without ⌘ or ⌥ is the terminal's while it has the keyboard (but for ⌃Tab, which `app.rs` takes before that)
        let in_terminal: Vec<_> = bindings.iter().filter(|b| b.predicate().is_some()).map(|b| b.keystrokes()[0].inner().unparse(OperatingSystem::Mac)).collect();
        assert_eq!(in_terminal, ["ctrl-tab", "f4", "shift-f4", "ctrl--", "ctrl-shift--", "ctrl-_"]);
        // the user's keys.json: another key, none, and one that does not parse
        let users = |spec: &ActionSpec| match spec.id {
            "palette" => Some("cmd-shift-p".into()),
            "quit" => None,
            "settings" => Some("cmd-nope-what".into()),
            _ => defaults(spec),
        };
        let custom = cx.update(|cx| key_bindings(cx, users));
        let of = |id| custom.iter().filter(|b| run_id(b.action()) == Some(id)).map(|b| b.keystrokes()[0].inner().clone()).collect::<Vec<_>>();
        assert_eq!((of("palette"), of("quit"), of("settings")), (vec![Keystroke::parse("cmd-shift-p").unwrap()], vec![], vec![]));
    }

    #[test]
    fn a_shifted_punctuation_key_is_bound_as_typed_too() {
        for (keys, typed) in [
            ("shift-cmd-]", Some("cmd-}")),
            ("alt-shift-cmd-`", Some("alt-cmd-~")),
            ("shift-cmd--", Some("cmd-_")),
            ("shift--", Some("_")),
            ("cmd-+", Some("cmd-=")),
            ("cmd--", None),
            ("cmd-]", None),
            ("shift-cmd-n", None),
            ("-", None),
        ] {
            assert_eq!(as_typed(keys).as_deref(), typed, "{keys}");
        }
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let bindings = cx.update(|cx| key_bindings(cx, |spec| (spec.id == "text_smaller").then(|| "shift-cmd--".into())));
        let press = Keystroke::parse("cmd-_").unwrap();
        assert!(bindings.iter().any(|b| run_id(b.action()) == Some("text_smaller") && press.should_match(&b.keystrokes()[0])));
    }

    #[test]
    fn items_run_what_they_say_unless_blocked() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let ran = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            gpui_kit::init(cx);
            let ran = ran.clone();
            install(cx, defaults, move |command, _| ran.borrow_mut().push(command));
        });
        let mut click = |id: &'static str| {
            cx.update(|cx| cx.dispatch_action(&RunAction::new(id).unwrap()));
            ran.take()
        };
        assert_eq!(click("palette"), [MenuCommand::Run(action("palette").unwrap())]);
        assert_eq!(click("quit"), [MenuCommand::Run(action("quit").unwrap())]);

        let state = MenuState { checked: HashSet::from(["toggle_left"]), disabled: HashSet::from(["save_file"]), blocked: false };
        let shown = |state: &MenuState, id: &str| flat(menus(state)).into_iter().find(|i| run_id(i.1.as_ref()) == Some(id)).map(|i| (i.2, i.3)).unwrap();
        assert_eq!([shown(&state, "toggle_left"), shown(&state, "save_file"), shown(&state, "palette")], [(true, false), (false, true), (false, false)]);
        let blocked = MenuState { blocked: true, ..state.clone() };
        assert_eq!([shown(&blocked, "palette"), shown(&blocked, "quit")], [(false, true), (false, false)]);

        cx.update(|cx| update(cx, state.clone()));
        let item = |cx: &mut HeadlessAppContext, id: &str| cx.update(|cx| item_state(cx, id));
        assert_eq!(["toggle_left", "save_file", "find_next", "undo", "nope"].map(|id| item(&mut cx, id)), [Some((true, true)), Some((false, false)), Some((true, false)), Some((true, false)), None]);
        cx.update(|cx| cx.dispatch_action(&ShowSettingsTab));
        assert_eq!(ran.take(), [MenuCommand::Run(action("settings").unwrap())]);
        cx.update(|cx| cx.dispatch_action(&ChooseUi));
        assert_eq!(ran.take(), [MenuCommand::ChooseUi]);
        let no_match = MenuState { disabled: HashSet::from(["find_next", "undo"]), ..Default::default() };
        cx.update(|cx| update(cx, no_match));
        assert_eq!(["find_next", "undo", "find_prev"].map(|id| item(&mut cx, id)), [Some((false, false)), Some((false, false)), Some((true, false))]);

        cx.update(|cx| update(cx, blocked.clone()));
        assert_eq!(["find_prev", "settings_tab", "undo", "about"].map(|id| item(&mut cx, id).unwrap().0), [false, false, true, true]);
        for (action, want) in [
            (Box::new(RunAction::new("palette").unwrap()) as Box<dyn Action>, vec![]),
            (Box::new(ShowSettingsTab), vec![]),
            (Box::new(ChooseUi), vec![]),
            (Box::new(ReloadUiFiles), vec![]),
            (Box::new(RunAction::new("quit").unwrap()), vec![MenuCommand::Run(action("quit").unwrap())]),
            (Box::new(About), vec![MenuCommand::About]),
            (Box::new(EmergencyUiReset), vec![MenuCommand::EmergencyReset]),
        ] {
            cx.update(|cx| cx.dispatch_action(action.as_ref()));
            assert_eq!(ran.take(), want, "{}", action.name());
        }
        // what a window without a native menu bar draws
        assert_eq!(cx.update(|cx| GlobalState::global(cx).app_menus().len()), MENUS.len());
        // the same state again builds nothing
        let built = |cx: &mut HeadlessAppContext, state: MenuState| {
            cx.update(|cx| {
                GlobalState::global_mut(cx).set_app_menus(Vec::new());
                update(cx, state);
                !GlobalState::global(cx).app_menus().is_empty()
            })
        };
        assert_eq!([built(&mut cx, blocked), built(&mut cx, MenuState::default())], [false, true]);
    }

    /// ⌘L with nothing to go to a line in is what has the keyboard's (a browser tab's address), but not
    /// what is under a prompt's.
    #[test]
    fn a_key_whose_action_does_nothing_goes_on() {
        struct Page(gpui_kit::FocusHandle, Rc<RefCell<Vec<String>>>);
        impl Render for Page {
            fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
                let heard = self.1.clone();
                gpui_kit::div().size_full().track_focus(&self.0).on_key_down(move |e, _, _| heard.borrow_mut().push(e.keystroke.unparse(OperatingSystem::Mac)))
            }
        }
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let (ran, heard) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let opening = cx.update(|cx| {
            gpui_kit::init(cx);
            let (ran, heard) = (ran.clone(), heard.clone());
            install(cx, defaults, move |command, _| ran.borrow_mut().push(command));
            gpui_kit::open_window(Default::default(), cx, |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                cx.new(|_| Page(focus, heard))
            })
        });
        cx.run_until_parked();
        let (window, _page) = crate::app::ready(opening).unwrap();
        let mut press = |state: &MenuState| {
            let mut all = Vec::new();
            cx.update(|cx| update(cx, state.clone()));
            for keys in ["cmd-l", "cmd-g", "cmd-shift-g"] {
                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                })
                .unwrap();
                all.push((ran.take().len(), heard.take().len()));
            }
            all
        };
        let off = MenuState { disabled: HashSet::from(["goto_line", "find_next", "find_prev"]), ..Default::default() };
        assert_eq!(press(&MenuState::default()), [(1, 0); 3]);
        assert_eq!(press(&off), [(0, 1); 3]);
        assert_eq!(press(&MenuState { blocked: true, ..off }), [(0, 0); 3]);
        assert_eq!(press(&MenuState { blocked: true, ..Default::default() }), [(0, 0); 3]);
    }

    /// All of an editor's keys, with the menus installed: in the text each is the editor's, whatever the
    /// menus have it for, and elsewhere it is what the menus say. For a file's editor and the kit's own.
    #[cfg(target_os = "macos")] // (its keys are the Mac's)
    #[test]
    fn an_editors_keys_are_its_own_before_the_menus() {
        use deckhand_editor::{code_editor::CodeEditorView, doc_store::DocStore, doc_sync::DocCommand};
        use deckhand_kit::{
            CodeCommand, CodeEditor, RunCode,
            code::{COMMANDS, Place},
        };
        use gpui_kit::{AnyView, Focusable as _};

        struct Page {
            editor: AnyView,
            elsewhere: gpui_kit::FocusHandle,
            did: Rc<RefCell<Vec<CodeCommand>>>,
        }
        struct Own(gpui_kit::Entity<gpui_kit::component::input::EditorState>);
        impl Render for Own {
            fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
                CodeEditor::new(&self.0).fill()
            }
        }
        impl Render for Page {
            fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
                let did = self.did.clone();
                // (what the editor would do is in its own tests)
                let editor = gpui_kit::div().size_full().child(self.editor.clone()).capture_action(move |RunCode(command): &RunCode, _, cx| {
                    did.borrow_mut().push(*command);
                    cx.stop_propagation();
                });
                gpui_kit::div().size_full().child(gpui_kit::div().track_focus(&self.elsewhere)).child(editor)
            }
        }

        for of_file in [true, false] {
            let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
            let (ran, did) = (Rc::new(RefCell::new(Vec::new())), Rc::<RefCell<Vec<CodeCommand>>>::default());
            let opening = cx.update(|cx| {
                gpui_kit::init(cx);
                deckhand_kit::init(cx);
                deckhand_editor::init(cx);
                let (ran, did) = (ran.clone(), did.clone());
                install(cx, defaults, move |command, _| ran.borrow_mut().push(command));
                gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                    let (editor, focus) = if of_file {
                        let store = cx.new(|_| DocStore::new(|_: &str, _: &DocCommand| true));
                        let doc = store.update(cx, |store, cx| store.open("/p/a.rs", 1, cx));
                        let view = cx.new(|cx| CodeEditorView::new(doc, window, cx));
                        (AnyView::from(view.clone()), view.focus_handle(cx))
                    } else {
                        let state = CodeEditor::state("", "a (b)", Some(false), window, cx);
                        (AnyView::from(cx.new(|_| Own(state.clone()))), state.focus_handle(cx))
                    };
                    cx.set_global(Caret(focus));
                    cx.new(|cx| Page { editor, elsewhere: cx.focus_handle(), did })
                })
            });
            struct Caret(gpui_kit::FocusHandle);
            impl Global for Caret {}
            cx.run_until_parked();
            let (window, page) = crate::app::ready(opening).unwrap();
            let mut press = |keys: &'static str, in_text: bool| {
                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear(cx);
                    let focus = if in_text { cx.global::<Caret>().0.clone() } else { page.read(cx).elsewhere.clone() };
                    window.focus(&focus, cx);
                    window.draw(cx).clear(cx);
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                })
                .unwrap();
                (did.take(), ran.take().len())
            };
            let mut shared = 0;
            for row in COMMANDS {
                for keys in row.keys {
                    let menus = press(keys, false);
                    assert_eq!(menus.0, [], "{keys} away from the editor");
                    shared += menus.1;
                    let editors = if of_file || row.place != Place::File { (vec![row.command], 0) } else { (vec![], menus.1) };
                    assert_eq!(press(keys, true), editors, "{keys} in the editor (of a file: {of_file})");
                }
            }
            assert!(shared >= 12, "only {shared} keys are the menus' too");

            // and of the component's other keys the menus have only these, on purpose: ⇧⌘F is the project's search
            let taken: Vec<String> = cx.update(|cx| {
                let keymap = cx.key_bindings();
                let keymap = keymap.borrow();
                let components = keymap.bindings().filter(|b| b.predicate().is_some_and(|p| p.to_string() == "Input")).map(|b| b.keystrokes()[0].inner().unparse(OperatingSystem::Mac));
                let menus: HashSet<String> = keymap.bindings().filter(|b| b.predicate().is_none()).map(|b| b.keystrokes()[0].inner().unparse(OperatingSystem::Mac)).collect();
                let editors: HashSet<String> = COMMANDS.iter().flat_map(|row| row.keys).map(|k| Keystroke::parse(k).unwrap().unparse(OperatingSystem::Mac)).collect();
                components.filter(|k| menus.contains(k) && !editors.contains(k)).collect()
            });
            assert_eq!(taken, ["shift-cmd-f"].map(|k| Keystroke::parse(k).unwrap().unparse(OperatingSystem::Mac)));
        }
    }

    /// Whatever `keys.json` says and however often it is read: in a terminal and in an app a key without ⌘ or
    /// ⌥ is the program's, and elsewhere it is what the menus say.
    #[test]
    fn a_programs_keys_stay_its_own_when_keys_json_is_read_again() {
        struct Page(Vec<(&'static str, gpui_kit::FocusHandle)>, Rc<RefCell<Vec<String>>>);
        impl Render for Page {
            fn render(&mut self, _: &mut gpui_kit::Window, _: &mut gpui_kit::Context<Self>) -> impl IntoElement {
                gpui_kit::div().size_full().children(self.0.iter().map(|(place, focus)| {
                    let heard = self.1.clone();
                    gpui_kit::div().key_context(*place).track_focus(focus).on_key_down(move |e, _, _| heard.borrow_mut().push(e.keystroke.unparse(OperatingSystem::Mac)))
                }))
            }
        }
        const PLACES: [&str; 3] = ["Terminal", "AppTab", "Page"];
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let (ran, heard) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let opening = cx.update(|cx| {
            gpui_kit::init(cx);
            let (ran, heard) = (ran.clone(), heard.clone());
            install(cx, defaults, move |command, _| {
                if let MenuCommand::Run(spec) = command {
                    ran.borrow_mut().push(spec.id);
                }
            });
            gpui_kit::open_window(Default::default(), cx, |_, cx| cx.new(|cx| Page(PLACES.map(|place| (place, cx.focus_handle())).into(), heard)))
        });
        cx.run_until_parked();
        let (window, page) = crate::app::ready(opening).unwrap();
        // what a key runs in each place; None: the program there has it
        let press = |cx: &mut HeadlessAppContext, keys: &'static str| {
            PLACES.map(|place| {
                cx.update_window(window, |_, window, cx| {
                    let focus = page.read(cx).0.iter().find(|(of, _)| *of == place).unwrap().1.clone();
                    window.focus(&focus, cx);
                    window.draw(cx).clear(cx);
                    window.dispatch_keystroke(Keystroke::parse(keys).unwrap(), cx);
                })
                .unwrap();
                let (ran, heard) = (ran.take(), heard.take());
                assert_eq!(ran.len() + heard.len(), 1, "{keys} in {place}: {ran:?} {heard:?}");
                ran.first().copied()
            })
        };
        let theirs = |id| [None, None, Some(id)];
        let as_shipped = [("f4", theirs("search_next")), ("ctrl--", theirs("go_back")), ("cmd-k", [Some("palette"); 3])];
        for (keys, runs) in as_shipped {
            assert_eq!(press(&mut cx, keys), runs, "{keys} as the window opens");
        }
        // one that has nothing to do with them, a key of the program's for another, and as it was
        let users = |spec: &ActionSpec| match spec.id {
            "palette" => Some("ctrl-p".into()),
            "go_back" => Some("cmd-f4".into()),
            _ => defaults(spec),
        };
        cx.update(|cx| rebind(cx, users));
        for (keys, runs) in [("f4", theirs("search_next")), ("ctrl--", [None; 3]), ("cmd-f4", [Some("go_back"); 3]), ("ctrl-p", theirs("palette")), ("cmd-k", [None; 3])] {
            assert_eq!(press(&mut cx, keys), runs, "{keys} as the user has it");
        }
        cx.update(|cx| rebind(cx, defaults));
        for (keys, runs) in as_shipped.into_iter().chain([("ctrl-p", [None; 3])]) {
            assert_eq!(press(&mut cx, keys), runs, "{keys} as it was");
        }
    }

    #[test]
    fn new_keys_take_the_place_of_the_old() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        cx.update(gpui_kit::init);
        cx.update(|cx| install(cx, defaults, |_, _| {}));
        let shown = |cx: &mut HeadlessAppContext, id: &str| -> Vec<String> {
            let run = RunAction::new(id).unwrap();
            cx.update(|cx| cx.key_bindings().borrow().bindings_for_action(&run).map(|b| b.keystrokes()[0].inner().unparse(OperatingSystem::Mac)).collect())
        };
        let before = shown(&mut cx, "next_tab");
        assert_eq!(shown(&mut cx, "palette"), ["cmd-k"]);
        let moved = |spec: &ActionSpec| match spec.id {
            "palette" => Some("cmd-shift-p".into()),
            "settings" => None,
            _ => defaults(spec),
        };
        cx.update(|cx| rebind(cx, moved));
        assert_eq!([shown(&mut cx, "palette"), shown(&mut cx, "settings"), shown(&mut cx, "next_tab")], [vec!["cmd-shift-p".to_string()], vec![], before]);
        // and back (the emergency reset)
        cx.update(|cx| rebind(cx, defaults));
        assert_eq!([shown(&mut cx, "palette"), shown(&mut cx, "settings")], [["cmd-k"], ["cmd-,"]]);
    }

    /// The menu bar AppKit has after `set_menus`, as AppKit validates it. AppKit needs the main
    /// thread, which the test harness keeps: a second process of this test does it at its exit.
    #[cfg(target_os = "macos")]
    #[test]
    fn the_native_menu_bar_follows_the_state() {
        const CHILD: &str = "native-menu-bar";
        const PASSED: &str = "the native menu bar is right";
        if std::env::args().any(|arg| arg == CHILD) {
            extern "C" fn at_exit() {
                native::check();
                println!("{PASSED}");
            }
            assert_eq!(unsafe { libc::atexit(at_exit) }, 0);
            return;
        }
        let name = std::thread::current().name().unwrap().to_string();
        let child = std::process::Command::new(std::env::current_exe().unwrap()).args([&name, "--exact", "--nocapture", "--skip", CHILD]).output().unwrap();
        let out = String::from_utf8_lossy(&child.stdout);
        assert!(child.status.success() && out.contains(PASSED), "{}\n{out}\n{}", child.status, String::from_utf8_lossy(&child.stderr));
    }

    #[cfg(target_os = "macos")]
    mod native {
        use std::ffi::c_void;

        use gpui_kit::{Keymap, Platform};
        use objc2::{
            msg_send,
            rc::Retained,
            runtime::{AnyClass, AnyObject, Bool},
        };

        use super::*;

        struct Shown {
            title: String,
            key: String,
            tag: isize,
            enabled: bool,
        }

        /// Every item of the menu bar with an action, after AppKit asked the delegate about it.
        unsafe fn items(menu: *mut AnyObject, out: &mut Vec<Shown>) {
            unsafe {
                let text = |s: *mut AnyObject| {
                    let utf8: *const std::ffi::c_char = msg_send![s, UTF8String];
                    std::ffi::CStr::from_ptr(utf8).to_str().unwrap().to_string()
                };
                let _: () = msg_send![menu, update];
                let n: isize = msg_send![menu, numberOfItems];
                for i in 0..n {
                    let item: *mut AnyObject = msg_send![menu, itemAtIndex: i];
                    let sub: *mut AnyObject = msg_send![item, submenu];
                    let separator: Bool = msg_send![item, isSeparatorItem];
                    if !sub.is_null() {
                        items(sub, out);
                    } else if !separator.as_bool() {
                        let enabled: Bool = msg_send![item, isEnabled];
                        out.push(Shown { title: text(msg_send![item, title]), key: text(msg_send![item, keyEquivalent]), tag: msg_send![item, tag], enabled: enabled.as_bool() });
                    }
                }
            }
        }

        pub fn check() {
            let platform: Rc<dyn Platform> = gpui_kit::platform::current_platform(true);
            // every action has a listener, as `RunAction` has once `install` ran
            platform.on_validate_app_menu_command(Box::new(|_| true));
            let app: *mut AnyObject = unsafe { msg_send![AnyClass::get(c"GPUIApplication").unwrap(), sharedApplication] };
            // `Platform::run` makes the delegate, and does not return: this is the same one
            let delegate: Retained<AnyObject> = unsafe { msg_send![AnyClass::get(c"GPUIApplicationDelegate").unwrap(), new] };
            unsafe {
                let ivar = delegate.class().instance_variable(c"platform").unwrap();
                *ivar.load_ptr::<*mut c_void>(&delegate) = Rc::as_ptr(&platform).cast::<c_void>().cast_mut();
                let _: () = msg_send![app, setDelegate: &*delegate];
            }
            let keymap = Keymap::new(ACTIONS.iter().filter_map(|a| Some(KeyBinding::new(a.default_shortcut?, RunAction::of(a), None))).collect());
            let shown = |state: &MenuState| {
                platform.set_menus(menus(state), &keymap);
                let mut out = Vec::new();
                unsafe { items(msg_send![app, mainMenu], &mut out) };
                out.retain(|item| !item.title.is_empty());
                out
            };
            let want = |state: &MenuState| flat(menus(state)).into_iter().map(|(title, _, _, disabled)| (title, !disabled)).collect::<Vec<_>>();

            let blocked = MenuState { blocked: true, ..Default::default() };
            let some = MenuState { disabled: HashSet::from(["save_file", "find_next", "undo", "copy"]), ..Default::default() };
            for state in [MenuState::default(), blocked, some, MenuState::default()] {
                for _ in 0..20 {
                    let items = shown(&state);
                    let got: Vec<_> = items.iter().map(|i| (i.title.clone(), i.enabled)).collect();
                    assert_eq!(got, want(&state), "{state:?}");
                    // an item's tag is its action's place in the platform's list: that never grows
                    assert_eq!(items.iter().map(|i| i.tag).collect::<Vec<_>>(), (0..items.len() as isize).collect::<Vec<_>>());
                }
            }
            let items = shown(&MenuState::default());
            assert_eq!(items.iter().find(|i| i.title == action("zoom_pane").unwrap().label).unwrap().key, "\r");
            for item in &items {
                assert!(item.key.chars().count() <= 1, "{}: AppKit matches {:?} to no key", item.title, item.key);
            }
        }
    }

    #[test]
    fn no_script_can_build_a_menu_action() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let built = cx.update(|cx| cx.build_action("deckhand::RunAction", Some(serde_json::json!({"id": "quit"}))).is_ok());
        assert!(!built);
        assert_eq!(RunAction::new("nope"), None);
    }
}

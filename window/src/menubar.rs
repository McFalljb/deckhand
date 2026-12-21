//! The application's menus, built from one table over `deckhand_kit::ACTIONS`: labels, shortcuts and
//! what a click runs are the palette's. macOS shows them in its menu bar; elsewhere the same menus
//! are what gpui-component's `AppMenuBar` draws.
//!
//! What is not in `ACTIONS` is either the platform's own (Hide, Minimize...) or an edit action that
//! goes to whatever has the keyboard, as its key does.
#![allow(dead_code, reason = "app.rs wires this in Wave 2B")]

use std::{collections::HashSet, rc::Rc};

use deckhand_kit::{ACTIONS, ActionSpec, action};
use gpui_kit::{
    Action, App, Global, KeyBinding, Menu, MenuItem, OsAction, actions,
    component::{global_state::GlobalState, input},
};

/// Runs one entry of `ACTIONS`. Not registered, so no script can name or build one.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = deckhand, no_json, no_register)]
pub struct RunAction {
    id: &'static str,
}

impl RunAction {
    pub fn new(id: &str) -> Option<Self> {
        action(id).map(|a| Self { id: a.id })
    }

    pub fn spec(&self) -> &'static ActionSpec {
        action(self.id).expect("made from ACTIONS")
    }
}

actions!(deckhand_menu, [About, Hide, HideOthers, ShowAll, Minimize, Zoom, FullScreen, BringAllToFront, EmergencyUiReset]);

/// What a menu or a shortcut asks of the window. The rest is done here.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum MenuCommand {
    Run(&'static ActionSpec),
    About,
    /// `ProtectedHostLayer::emergency_reset`.
    EmergencyReset,
}

/// What the items show, by action id.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct MenuState {
    pub checked: HashSet<&'static str>,
    pub disabled: HashSet<&'static str>,
    /// Something modal is up (a protected prompt, the job sheet): every action but Quit waits.
    pub blocked: bool,
}

impl MenuState {
    fn enabled(&self, id: &str) -> bool {
        id == "quit" || !self.blocked && !self.disabled.contains(id)
    }
}

type RunCommand = Rc<dyn Fn(MenuCommand, &mut App)>;

/// The state shown now, and who runs a command.
struct MenuBar {
    state: MenuState,
    run: RunCommand,
}

impl Global for MenuBar {}

/// Binds the shortcuts and shows the menus. `shortcut` is an action's key now: its
/// `default_shortcut`, unless the user's `keys.json` says otherwise. Call it once, after
/// `gpui_kit::init`.
pub fn install(cx: &mut App, shortcut: impl Fn(&ActionSpec) -> Option<String>, run: impl Fn(MenuCommand, &mut App) + 'static) {
    let bindings = key_bindings(cx, shortcut);
    cx.bind_keys(bindings);
    cx.set_global(MenuBar { state: MenuState::default(), run: Rc::new(run) });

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
    cx.on_action(|action: &RunAction, cx| {
        if cx.global::<MenuBar>().state.enabled(action.id) {
            command(cx, MenuCommand::Run(action.spec()));
        }
    });
    cx.on_action(|_: &About, cx| command(cx, MenuCommand::About));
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

/// Shows `state`; nothing is rebuilt when it is what the menus show already.
pub fn update(cx: &mut App, state: MenuState) {
    if cx.global::<MenuBar>().state != state {
        cx.global_mut::<MenuBar>().state = state;
        show(cx);
    }
}

fn show(cx: &mut App) {
    let state = cx.global::<MenuBar>().state.clone();
    cx.set_menus(menus(&state));
    let owned = menus(&state).into_iter().map(Menu::owned).collect();
    GlobalState::global_mut(cx).set_app_menus(owned);
}

/// Every action's shortcut, in the menus or not, and the platform items'. One that does not parse
/// is left out.
pub fn key_bindings(cx: &App, shortcut: impl Fn(&ActionSpec) -> Option<String>) -> Vec<KeyBinding> {
    let parse = |keys: &str, action: Box<dyn Action>| KeyBinding::load(keys, action, None, false, None, cx).ok();
    let mut bindings = Vec::new();
    for spec in ACTIONS {
        let Some(keys) = shortcut(spec) else { continue };
        let run = RunAction { id: spec.id };
        bindings.extend(parse(&keys, Box::new(run.clone())));
        // after it: a menu shows an action's first
        if let Some(keys) = as_typed(&keys) {
            bindings.extend(parse(&keys, Box::new(run)));
        }
    }
    let own: [(&str, Box<dyn Action>); 4] = [("cmd-h", Box::new(Hide)), ("alt-cmd-h", Box::new(HideOthers)), ("cmd-m", Box::new(Minimize)), ("ctrl-cmd-f", Box::new(FullScreen))];
    bindings.extend(own.into_iter().filter_map(|(keys, action)| parse(keys, action)));
    bindings
}

/// The other way a key press reports a shortcut on a punctuation key: macOS gives `shift-cmd-]` as
/// `cmd-}`, the character Shift makes without the Shift, and ⌘+ is pressed as ⌘= too.
fn as_typed(keys: &str) -> Option<String> {
    if keys == "cmd-+" {
        return Some("cmd-=".into());
    }
    let (mods, plain) = keys.rsplit_once('-').filter(|(mods, key)| !key.is_empty() && mods.split('-').any(|m| m == "shift"))?;
    let (_, shifted) = [("]", "}"), ("[", "{"), ("\\", "|"), ("`", "~"), ("/", "?"), (".", ">"), (",", "<"), ("=", "+"), (";", ":"), ("'", "\"")].into_iter().find(|(key, _)| *key == plain)?;
    let mods: Vec<&str> = mods.split('-').filter(|m| *m != "shift").collect();
    Some(format!("{}-{shifted}", mods.join("-")))
}

// ---- the table ----

enum Item {
    /// An entry of `ACTIONS`, under its own label.
    Run(&'static str),
    /// The same under the menu's wording.
    Titled(&'static str, &'static str),
    /// The platform's, or this window's own.
    Own(&'static str, fn() -> Box<dyn Action>),
    /// Goes to what has the keyboard.
    Edit(&'static str, fn() -> Box<dyn Action>, OsAction),
    Sub(&'static str, &'static [Item]),
    Separator,
}

use Item::{Edit, Own, Run, Separator, Sub, Titled};

const MENUS: &[(&str, &[Item])] = &[
    (
        "Deckhand",
        &[
            Own("About Deckhand", || Box::new(About)),
            Run("check_updates"),
            Separator,
            Run("settings"),
            Run("setup"),
            Run("edit_ui"),
            Separator,
            Own("Hide Deckhand", || Box::new(Hide)),
            Own("Hide Others", || Box::new(HideOthers)),
            Own("Show All", || Box::new(ShowAll)),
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
            Separator,
            Run("close_tab"),
            Run("reopen_closed_tab"),
        ],
    ),
    (
        "Edit",
        &[
            Edit("Undo", || Box::new(input::Undo), OsAction::Undo),
            Edit("Redo", || Box::new(input::Redo), OsAction::Redo),
            Separator,
            Edit("Cut", || Box::new(input::Cut), OsAction::Cut),
            Edit("Copy", || Box::new(input::Copy), OsAction::Copy),
            Edit("Paste", || Box::new(input::Paste), OsAction::Paste),
            Edit("Select All", || Box::new(input::SelectAll), OsAction::SelectAll),
            Run("select_all_occurrences"),
            Separator,
            Titled("find_in_file", "Find…"),
            Titled("search_project", "Project Search…"),
            Titled("browser_find", "Find in page"),
            Run("term_find"),
            Run("term_prev_prompt"),
            Run("term_next_prompt"),
            Run("goto_line"),
            Run("goto_symbol"),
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
            Own("Toggle Full Screen", || Box::new(FullScreen)),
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
            Own("Minimize", || Box::new(Minimize)),
            Own("Zoom", || Box::new(Zoom)),
            Separator,
            Run("next_tab"),
            Run("prev_tab"),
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
            Own("Bring All to Front", || Box::new(BringAllToFront)),
        ],
    ),
    (
        "Help",
        &[
            Run("user_guide"),
            Run("shortcuts"),
            Separator,
            // the chord is the protected layer's own, not a binding a menu could show
            Own("Emergency UI Reset (⌃⌥⇧Esc)", || Box::new(EmergencyUiReset)),
        ],
    ),
];

pub fn menus(state: &MenuState) -> Vec<Menu> {
    MENUS.iter().map(|(name, items)| Menu::new(*name).items(items.iter().map(|i| menu_item(i, state)))).collect()
}

fn menu_item(item: &Item, state: &MenuState) -> MenuItem {
    let own = |name: &'static str, action, os_action| MenuItem::Action { name: name.into(), action, os_action, checked: false, disabled: false };
    match item {
        Run(id) => run_item(id, None, state),
        Titled(id, title) => run_item(id, Some(title), state),
        Own(name, action) => own(name, action(), None),
        Edit(name, action, os) => own(name, action(), Some(*os)),
        Sub(name, items) => MenuItem::submenu(Menu::new(*name).items(items.iter().map(|i| menu_item(i, state)))),
        Separator => MenuItem::separator(),
    }
}

fn run_item(id: &str, title: Option<&'static str>, state: &MenuState) -> MenuItem {
    let run = RunAction::new(id).unwrap_or_else(|| panic!("the menus name {id}, which is not in ACTIONS"));
    MenuItem::action(title.unwrap_or(run.spec().label), run).checked(state.checked.contains(id)).disabled(!state.enabled(id))
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, collections::HashMap, path::Path, sync::Arc};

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
        action.as_any().downcast_ref::<RunAction>().map(|run| run.id)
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

    /// The menus offer every action the Odin window's do, but for the looks that are gone.
    #[test]
    fn covers_the_odin_menu_bar() {
        let source = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../src/menubar.odin")).unwrap();
        let table = source.split_once("MENUBAR := ").unwrap().1.split_once("\n}\n").unwrap().0;
        let odin: Vec<&str> = table.split("action = \"").skip(1).map(|rest| rest.split('"').next().unwrap()).collect();
        assert!(odin.len() > 90, "found only {} actions", odin.len());
        let ours: HashSet<&str> = flat(menus(&MenuState::default())).iter().filter_map(|i| run_id(i.1.as_ref())).collect();
        let missing: Vec<&str> = odin.into_iter().filter(|id| !ours.contains(id) && !matches!(*id, "look_study06" | "look_graphite")).collect();
        assert_eq!(missing, Vec::<&str>::new());
    }

    #[test]
    fn one_key_runs_one_action() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let bindings = cx.update(|cx| key_bindings(cx, defaults));
        let mut keys: HashMap<String, String> = HashMap::new();
        for b in &bindings {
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
    fn items_run_what_they_say_unless_blocked() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let ran = Rc::new(RefCell::new(Vec::new()));
        cx.update(|cx| {
            gpui_kit::init(cx);
            let ran = ran.clone();
            install(cx, defaults, move |command, _| ran.borrow_mut().push(command));
        });
        let mut click = |id: &'static str| {
            cx.update(|cx| cx.dispatch_action(&RunAction { id }));
            ran.take()
        };
        assert_eq!(click("palette"), [MenuCommand::Run(action("palette").unwrap())]);
        assert_eq!(click("quit"), [MenuCommand::Run(action("quit").unwrap())]);

        let state = MenuState { checked: HashSet::from(["toggle_left"]), disabled: HashSet::from(["save_file"]), blocked: false };
        let shown = |state: &MenuState, id: &str| flat(menus(state)).into_iter().find(|i| run_id(i.1.as_ref()) == Some(id)).map(|i| (i.2, i.3)).unwrap();
        assert_eq!([shown(&state, "toggle_left"), shown(&state, "save_file"), shown(&state, "palette")], [(true, false), (false, true), (false, false)]);
        let blocked = MenuState { blocked: true, ..state };
        assert_eq!([shown(&blocked, "palette"), shown(&blocked, "quit")], [(false, true), (false, false)]);

        cx.update(|cx| update(cx, blocked));
        for (action, want) in [
            (Box::new(RunAction { id: "palette" }) as Box<dyn Action>, vec![]),
            (Box::new(RunAction { id: "quit" }), vec![MenuCommand::Run(action("quit").unwrap())]),
            (Box::new(About), vec![MenuCommand::About]),
            (Box::new(EmergencyUiReset), vec![MenuCommand::EmergencyReset]),
        ] {
            cx.update(|cx| cx.dispatch_action(action.as_ref()));
            assert_eq!(ran.take(), want, "{}", action.name());
        }
        // what a window without a native menu bar draws
        assert_eq!(cx.update(|cx| GlobalState::global(cx).app_menus().len()), MENUS.len());
    }

    #[test]
    fn no_script_can_build_a_menu_action() {
        let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
        let built = cx.update(|cx| cx.build_action("deckhand::RunAction", Some(serde_json::json!({"id": "quit"}))).is_ok());
        assert!(!built);
        assert_eq!(RunAction::new("nope"), None);
    }
}

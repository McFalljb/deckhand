//! Every control and shell as a script uses it, drawn, and pressed as the platform presses it. How
//! each looks is the kit's own to test (`deckhand-kit/tests/shells.rs`).

use gpui_kit::{ExternalPaths, FileDropEvent, Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point};

use super::*;

const CONTROLS: &str = r#"ui.ScrollArea.new("all").child(ui.Stack.new().spacing("md").inset("lg").children([
  ui.Section.new("Controls").count(3).action(ui.IconButton.new("add", "plus", "Add").tooltip("Add one").variant("ghost").size("sm")),
  ui.Row.new().spacing("sm").align("center").children([
    ui.Button.new("go").label("Primary").icon("terminal").variant("primary").on_click(() => {}), ui.Button.new("no").label("Delete").variant("danger").disabled(true), ui.Button.new("wait").label("Working").loading(),
    ui.Badge.new("New").tone("accent"), ui.StatusPill.new("success", "Running"), ui.Kbd.new("shift-cmd-n"), ui.Icon.new("claude").size("lg").ink("accent"), ui.BrandMark.new().size("md"), ui.Tooltip.new("Said on hover").child(ui.Text.new("Hover")),
  ]),
  ui.Divider.new(),
  ui.Row.new().spacing("sm").children([ui.Input.new(this.name).flex_1().label("Name").clearable().prefix(ui.Icon.new("search")), ui.SearchInput.new(this.find), ui.Select.new(this.pick).placeholder("Pick").label("Pick")]),
  ui.TextArea.new(this.notes).height(60).label("Notes"),
  ui.CodeEditor.new(this.code).height(120).label("Prompt").toolbar(),
  ui.Row.new().spacing("md").children([ui.Switch.new("s").checked().label("On"), ui.Checkbox.new("c").checked().label("Checked"), ui.SegmentedControl.new("seg", ["List", "Board"]).index(1), ui.Tabs.new("tabs", ["One", "Two"]).index(0)]),
  ui.Card.new().spacing("xs").inset("md").children([ui.HighlightedText.new("deckhand shell", "shell"), ui.KeyValueRow.new("Path", "/work/deckhand").mono(), ui.Text.new("Muted, small").size("sm").ink("muted")]),
  ui.SettingsGroup.new("Group").description("What it is for").child(ui.SettingRow.new("row", "Setting", ui.Switch.new("s2")).description("What it does").error("What is wrong").on_revert(() => {})),
  ui.InlineEditRow.new(this.edit).on_save(() => {}),
  ui.Panel.new().child(ui.EmptyState.new("Nothing here").icon("inbox").description("Until there is").action(ui.Button.new("make").label("Make one"))),
]))"#;

const SHELLS: &str = r#"(() => {
  const list = ui.ListDetailShell.new("list", "Jobs", this.find).count(2).action(ui.Button.new("n").label("New job")).filter(ui.SegmentedControl.new("f", ["All", "Mine"]).index(0))
    .row(ui.Row.new().inset("md", "sm").child(ui.Text.new("First")).selected(true).on_click(() => {})).row(ui.Row.new().inset("md", "sm").child(ui.Text.new("Second")).on_click(() => {}))
    .detail(ui.DataTable.new(this.table, "Runs").density("compact").on_select(() => {}).on_open(() => {})).list_width(260, 200, 400).empty_list("No jobs").empty_detail("Choose a job");
  const rail = ui.InspectorPanel.new("rail", "Details").section("a", "Facts", ui.KeyValueRow.new("Runs", "2"), "2").section("b", "More", ui.RowList.new(this.found).h(80).on_open(() => {}), null, "closed").section("c", "Found", ui.RowList.new(this.rows).h(80).on_open(() => {})).on_close(() => {});
  const places = ui.Area.new("atlas").child(ui.HeaderBar.new().h(36).spacing("md").inset("md", "none").child(ui.Icon.new("bot").ink("accent")).child(ui.HeaderTabs.new("places", ["Chat", "Inbox", "Memory"], [0, 2, 0]).index(1).on_select(() => {})));
  return ui.WorkspacePage.new("page", ["Desk", "Jobs"]).status(ui.StatusPill.new("info", "2 running")).modes(ui.SegmentedControl.new("m", ["A", "B"]).index(0)).action(ui.Button.new("x").label("Act")).right_rail(rail, 280).on_crumb(() => {}).child(ui.Stack.new().size_full().child(ui.Stack.new().h(80).child(ui.WorkspacePage.new("own", []).top_bar(places))).child(ui.Stack.new().flex_1().min_h_0().child(list)));
})()"#;

const SETTINGS: &str = r#"ui.SettingsShell.new("settings", [["looks", "Appearance"], ["keys", "Keyboard"]], "looks", this.find).scope("This Mac").dirty().action(ui.Button.new("save").label("Save")).on_select(() => {})
  .child(ui.SettingsGroup.new("Theme").child(ui.SettingRow.new("t", "Theme", ui.Select.new(this.pick))))"#;

const DIALOGS: &str = r#"[
  ui.FormModal.new(this.modal, "New job").description("Runs on a schedule.").submit_label("Create job").footer_action(ui.Button.new("d").label("Delete…")).submit_disabled(false).submitting(false).width(460).on_submit((cx) => { this.said = 'submitted'; cx.notify(); }).on_close((done, cx) => { this.said += done ? ' done' : ' left'; cx.notify(); })
    .child(ui.Input.new(this.name).label("Name")),
  ui.FormSheet.new(this.sheet, "Edit job").submit_label("Save").on_submit(() => {}).child(ui.Input.new(this.name).label("Name")),
  ui.ConfirmModal.new(this.confirm, "Delete it?", "It cannot be undone.").confirm_label("Delete").cancel_label("Keep").danger().on_confirm((cx) => { this.said = 'yes'; cx.notify(); }).on_close((_, cx) => { this.said += ' kept'; cx.notify(); }),
  ui.CommandPalette.new(this.palette).on_run((id, cx) => { this.said = id; cx.notify(); }),
]"#;

/// A tree of a thousand files, of which it draws those around the ones in view, and a menu at the pointer.
const TREE: &str = r#"ui.Stack.new().size_full()
  .child(ui.SearchInput.new(this.find).on_step(() => this.tree.focus()))
  .child(ui.TreeList.new(this.tree, "Files").keys(["cmd-n"]).rows(1000, this.first)
    .on_range((first, end, cx) => { this.first = Math.max(0, first - 5); this.end = end + 5; cx.notify(); })
    .on_key((key, typed, cx) => { this.said = `${key} ${typed}`; if (key === "end") this.tree.reveal(999); cx.notify(); })
    .on_menu((x, y, cx) => { this.menu.open([{ id: "new", label: "New file", icon: "file" }], x, y); cx.notify(); })
    .children(Array.from({ length: Math.min(1000, this.end) - this.first }, (_, at) => this.first + at).map((at) =>
      ui.TreeRow.new(`row${at}`, `file ${at}`, "file", ...(at < 2 ? [this.tree] : [])).depth(1).note("in src").letter("M").ink("warning").cursor(at === 2).drag(`/p/${at}`)
        .on_click(({ modifiers }, cx) => { this.said = `click ${at} ${modifiers.platform}`; cx.notify(); })
        .on_menu((x, y, cx) => { this.menu.open([{ id: "off", label: "Not now", disabled: true }, { id: `open ${at}`, label: "Open", shortcut: "enter" }, { id: "trash", label: "Move to Trash", danger: true, separated: true }], x, y); cx.notify(); })
        .on_drop((paths, copy, cx) => { this.said = `${paths} on ${at} ${copy}`; cx.notify(); }))))
  .child(ui.ContextMenu.new(this.menu).on_run((id, cx) => { this.said = `ran ${id}`; cx.notify(); }))
  .child(ui.DropArea.new("drop").on_drop((paths, copy, cx) => { this.said = `${paths} in the area`; cx.notify(); }).h(20).child(ui.Button.new("under").label("under it").on_click((_, cx) => { this.said = "pressed"; cx.notify(); })))
  .child(ui.HeldList.new("Over it, and pressed through").open(true).option("First", ui.Text.new("held 0"), false).option("Second", ui.Text.new("held 1"), true))
  .child(text(`said ${this.said}. rows ${this.first} to ${this.end}.`))"#;

const INIT: &str = r#"
  this.name = ui.InputState.new("Name", "nightly"); this.find = ui.InputState.new("Search"); this.notes = ui.TextAreaState.new("Notes", "two\nlines"); this.code = ui.CodeEditorState.new("markdown", "What to do", "Two\nlines");
  this.pick = ui.SelectState.new(["a", "b"], ["First", "Second"], "a"); this.edit = ui.InlineEditState.new("Title", "deckhand"); this.said = '';
  this.table = ui.TableState.new(["Run", "Took"], [200, 90], ["Took"]); this.table.set_rows([{ id: "1", cells: ["First", { text: "2 s", sort: 2 }] }, { id: "2", cells: ["Second", { text: "11 s", sort: 11 }] }]);
  this.found = ui.RowListState.new("None"); this.rows = ui.RowListState.new("Found"); this.rows.set_rows([{ id: "f", label: "a.rs", detail: "src", icon: "file", heading: true, count: 1 }]); this.rows.append([{ id: "h", label: "let é = 1", at: [4, 6], lead: "12" }, { id: "d", label: "inside", depth: 2 }]); this.rows.select("h"); this.rows.select(null);
  this.modal = ui.OverlayState.new("modal"); this.sheet = ui.OverlayState.new("sheet"); this.confirm = ui.OverlayState.new("modal"); this.palette = ui.PaletteState.new();
  this.tree = ui.TreeState.new(); this.tree.set_dragged(["/p/0", "/p/1"]); this.menu = ui.MenuState.new(); this.first = 0; this.end = 10;
  this.find.on("change", (_, cx) => cx.notify());
  this.open = watch((s) => s.jobs.open ?? 'none');"#;

/// The dialogs, over a page; the one `jobs.open` names is opened by a press of the page's button.
fn dialogs() -> String {
    panel(
        INIT,
        &format!(
            "ui.Stack.new().size_full().child(ui.Button.new('open').label('Open').w_full().on_click((_, cx) => {{ this[this.open.value].open(); cx.notify(); }})).child(text(`said ${{this.said}}`)).children({DIALOGS})"
        ),
    )
}

/// A window that is painted, with the system's text, where there is a renderer for it.
pub(super) fn drawn(main: &str) -> Rig {
    #[cfg(target_os = "macos")]
    let cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    #[cfg(not(target_os = "macos"))]
    let cx = HeadlessAppContext::with_asset_source(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets));
    Rig::on(cx, &in_slot("page", "work", main), &[], Watch::Nothing)
}

impl Rig {
    /// `window/target/tmp/shell-<name>.png`, to look at.
    fn picture(&mut self, name: &str) {
        if cfg!(target_os = "macos") {
            let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/tmp");
            fs::create_dir_all(&dir).unwrap();
            self.cx.capture_screenshot(self.window).unwrap().save(dir.join(format!("shell-{name}.png"))).unwrap();
        }
    }

    /// What is painted, where there is a renderer.
    pub(super) fn pixels(&mut self) -> Vec<u8> {
        if cfg!(target_os = "macos") { self.cx.capture_screenshot(self.window).unwrap().into_raw() } else { Vec::new() }
    }

    pub(super) fn press(&mut self, x: f32, y: f32) {
        self.press_with(MouseButton::Left, x, y);
    }

    fn press_with(&mut self, button: MouseButton, x: f32, y: f32) {
        let position = point(px(x), px(y));
        self.cx
            .update_window(self.window, |_, window, cx| {
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position, click_count: 1, ..Default::default() }), cx);
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), cx);
            })
            .unwrap();
        self.settle();
    }

    /// Each with a draw after it, as they come from the system.
    fn events(&mut self, events: impl IntoIterator<Item = PlatformInput>) {
        for event in events {
            self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
            self.settle();
        }
    }

    /// Drags what is at one height to another.
    fn carry(&mut self, from: f32, to: f32) {
        let [from, near, to] = [from, from + 6., to].map(|y| point(px(300.), px(y)));
        let (button, held) = (MouseButton::Left, Some(MouseButton::Left));
        self.events([
            PlatformInput::MouseDown(MouseDownEvent { button, position: from, click_count: 1, ..Default::default() }),
            PlatformInput::MouseMove(MouseMoveEvent { position: near, pressed_button: held, ..Default::default() }),
            PlatformInput::MouseMove(MouseMoveEvent { position: to, pressed_button: held, ..Default::default() }),
            PlatformInput::MouseUp(MouseUpEvent { button, position: to, click_count: 1, ..Default::default() }),
        ]);
    }

    pub(super) fn key(&mut self, key: &'static str) {
        let key = Keystroke::parse(key).unwrap();
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_keystroke(key, cx)).unwrap();
        self.settle();
    }
}

#[test]
fn every_component_draws_from_a_script() {
    let used = [CONTROLS, SHELLS, SETTINGS, DIALOGS, TREE].concat();
    for one in crate::components::registry(false).descriptors() {
        assert!(used.contains(&format!("ui.{}.new(", one.name())), "{} is not drawn here", one.name());
    }
    for (name, body) in [("controls", CONTROLS), ("shells", SHELLS), ("settings", SETTINGS), ("tree", TREE)] {
        let mut rig = drawn(&panel(INIT, body));
        assert_eq!(rig.problems(), json!({}), "{name}");
        assert!(!rig.tree("page").contains("\nerror: "), "{}", rig.tree("page"));
        rig.picture(name);
    }
}

/// What a script puts in an area is in its colours, whenever that is made: a row when the script's elements
/// are, a button only as it is drawn. What is beside it is not, nor what was drawn after it.
#[cfg(target_os = "macos")]
#[test]
fn an_area_colours_what_is_in_it_and_nothing_else() {
    use deckhand_kit::{Area, Color, KitThemeExt as _};
    let place = |area: &str| {
        format!(
            "ui.Area.new('{area}').flex_1().child(ui.HeaderBar.new().h(100)).child(ui.Row.new().h(100).selected(true).on_click(() => {{}})).child(ui.Button.new('{area}').variant('primary').on_click(() => {{}})).child(ui.Divider.new().accent().h(100))"
        )
    };
    let mut rig = drawn(&panel("", &format!("ui.Row.new().size_full().align('start').children([{}, {}, {}])", place("atlas"), place("none"), place("dock"))));
    assert_eq!(rig.problems(), json!({}));
    let image = rig.cx.capture_screenshot(rig.window).unwrap();
    let scale = image.width() / 1200;
    let palette = rig.update(|_, _, cx| cx.kit().palette().clone());
    let at = |x: u32, y: u32| image.get_pixel(x * scale, y * scale).0;
    let near = |[r, g, b, _]: [u8; 4], color: Color| {
        let [cr, cg, cb] = [16, 8, 0].map(|by| (u32::from_str_radix(&color.to_string()[1..7], 16).unwrap() >> by) as u8);
        [(r, cr), (g, cg), (b, cb)].into_iter().all(|(a, b)| a.abs_diff(b) <= 3)
    };
    for (left, area) in [(0, Some(Area::Atlas)), (400, None), (800, Some(Area::Dock))] {
        let x = left + 5; // in the button, which is a small square, clear of its corners
        let (own, inside) = (area.map(|area| palette.area(area).unwrap()), area.map_or(palette.clone(), |area| palette.within(area)));
        if let Some(own) = own {
            assert!(near(at(x, 50), own.band), "{area:?} header {:?}", at(x, 50));
        }
        assert!(near(at(x, 150), inside.bg.selected.over(inside.bg.base)), "{area:?} row {:?}", at(x, 150));
        assert!(near(at(x, 214), inside.accent.primary), "{area:?} button {:?}", at(x, 214));
        assert!(near(at(x, 229), inside.accent.primary), "{area:?} line {:?}", at(x, 229));
    }
}

// where the button is depends on the width of its text
#[cfg(target_os = "macos")]
#[test]
fn a_forms_submit_button_runs_its_handler() {
    let mut rig = drawn(&dialogs());
    rig.full(json!({ "jobs": { "open": "modal" } }));
    rig.press(600., 12.);
    rig.press(769., 464.);
    assert!(rig.tree("page").contains("said submitted"), "{}", rig.tree("page"));
    assert!(rig.update(|shell, _, cx| shell.overlays().read(cx).stack().top().is_some()), "it is the script's to close");
}

#[test]
fn a_press_reaches_the_script_and_a_dialog_takes_its_keys() {
    for (open, keys, said) in [("modal", "escape", "said  left"), ("confirm", "escape", "said  kept"), ("palette", "enter", "said palette")] {
        let mut rig = drawn(&dialogs());
        assert_eq!(rig.problems(), json!({}));
        rig.full(json!({ "jobs": { "open": open } }));
        rig.press(600., 12.);
        rig.picture(&format!("dialog-{open}"));
        assert!(rig.update(|shell, _, cx| shell.overlays().read(cx).stack().top().is_some()), "{open} is open");
        rig.key(keys);
        let tree = rig.tree("page");
        assert!(tree.contains(said), "{open} {keys}: {tree}");
        assert_eq!(rig.problems(), json!({}));
    }
}

/// What nothing in the window takes is the window's to open; but none of it goes through a dialog.
#[test]
fn a_file_dropped_beside_every_place_for_it_is_the_windows() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [dir.path().join("in"), dir.path().join("a.txt")];
    fs::create_dir(&paths[0]).unwrap();
    fs::write(&paths[1], "").unwrap();
    let drop_at = |rig: &mut Rig, y: f32| {
        let position = point(px(300.), px(y));
        rig.events.borrow_mut().clear();
        let finder = [FileDropEvent::Entered { position, paths: ExternalPaths(paths.iter().cloned().collect()) }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }];
        rig.events(finder.map(PlatformInput::FileDrop));
        rig.events.borrow().iter().filter(|event| **event == ShellEvent::Dropped(paths.to_vec())).count()
    };
    const AREA: &str = "ui.Stack.new().size_full().child(ui.DropArea.new('area').h(100).on_outside((folders, files, cx) => { this.said = `${folders.map((one) => one.slice(-3))} ${files.map((one) => one.slice(-6))}`; cx.notify(); })).child(text(`said ${this.said}.`))";
    let mut rig = drawn(&panel(INIT, AREA));
    assert_eq!((drop_at(&mut rig, 50.), drop_at(&mut rig, 400.)), (0, 1));
    let said = "said /in /a.txt.".replace('/', std::path::MAIN_SEPARATOR_STR);
    assert!(rig.tree("page").contains(&format!("{said:?}")), "{}", rig.tree("page"));
    drop(rig);
    // one that would take them twice takes nothing, and says why in its place
    let mut rig = drawn(&panel(INIT, "ui.DropArea.new('area').on_drop(() => {}).on_outside(() => {})"));
    assert_eq!(drop_at(&mut rig, 50.), 1);
    if cfg!(target_os = "macos") {
        let said = rig.pixels();
        drop(rig);
        let mut rig = drawn(&panel(INIT, "ui.Stack.new()"));
        assert!(said != rig.pixels(), "the reason is drawn");
    } else {
        drop(rig);
    }
    // the inspector and the box of a commit's message take one for nobody
    let mut rig = drawn(&panel(INIT, "ui.Stack.new().size_full().child(div().h(100).w_full().on_drop(() => {}).child(ui.TextArea.new(this.notes)))"));
    assert_eq!((rig.problems(), drop_at(&mut rig, 30.), drop_at(&mut rig, 400.)), (json!({}), 0, 1));
    drop(rig);
    for open in ["modal", "sheet", "confirm", "palette"] {
        let mut rig = drawn(&dialogs());
        rig.full(json!({ "jobs": { "open": open } }));
        assert_eq!(drop_at(&mut rig, 700.), 1, "before {open}");
        rig.press(600., 12.);
        assert_eq!((drop_at(&mut rig, 700.), drop_at(&mut rig, 300.)), (0, 0), "{open}");
    }
}

#[test]
fn tab_drop_highlights_only_the_half_that_will_receive_the_tab() {
    let mut rig = drawn(&panel(
        "",
        r#"ui.Stack.new().size_full()
        .child(div().flex().w_full().h(80).flex_none()
          .child(div().id('tab').flex_1().h_full().drag_paths(['/deckhand-tab/7/notes']))
          .child(div().id('other').flex_1().h_full().drag_paths(['/deckhand-tab/8/other'])))
        .child(ui.DropArea.new('pane').flex_1().on_drop(() => command({type:'file'}))
          .on_tab_drop((tab,zone) => command({type:zone,tab}), [7,8], [7], [7,8]))"#,
    ));
    assert_eq!(rig.problems(), json!({}));
    let button = MouseButton::Left;
    let at = |x, y| point(px(x), px(y));
    let carry = |x, y| PlatformInput::MouseMove(MouseMoveEvent { position: at(x, y), pressed_button: Some(button), ..Default::default() });
    let before = rig.pixels();
    for (from, x, y, zone, painted) in [
        (300., 60., 440., Some("left"), [true, false, true, false]),
        (300., 1140., 440., Some("right"), [false, true, false, true]),
        (300., 600., 120., Some("up"), [true, true, false, false]),
        (300., 600., 740., Some("down"), [false, false, true, true]),
        (300., 600., 440., Some("center"), [true; 4]),
        // The other tab can join or split vertically. Its left edge must not fall back to either.
        (900., 60., 440., None, [false; 4]),
    ] {
        let sent = rig.sent().len();
        rig.events([PlatformInput::MouseDown(MouseDownEvent { button, position: at(from, 40.), click_count: 1, ..Default::default() }), carry(from, 52.), carry(x, y)]);
        #[cfg(target_os = "macos")]
        {
            let image = rig.cx.capture_screenshot(rig.window).unwrap();
            let scale = image.width() as usize / 1200;
            let changed = [(240, 240), (960, 240), (240, 640), (960, 640)].map(|(x, y)| {
                let p = 4 * (y * scale * image.width() as usize + x * scale);
                image.as_raw()[p..p + 3] != before[p..p + 3]
            });
            assert_eq!(changed, painted, "{zone:?}");
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (&before, painted);
        rig.events([PlatformInput::MouseUp(MouseUpEvent { button, position: at(x, y), click_count: 1, ..Default::default() })]);
        let expected = zone.map(|zone| json!({"type":zone,"tab":7}));
        assert_eq!(&rig.sent()[sent..], expected.as_slice());
    }
}

#[test]
fn a_tree_has_the_keyboard_for_its_rows_and_a_menu_at_the_pointer() {
    let mut rig = drawn(&panel(INIT, TREE));
    let said = |rig: &mut Rig, what: &str| {
        let tree = rig.tree("page");
        assert!(tree.contains(&format!("said {what}.")), "{what}: {tree}");
        assert_eq!(rig.problems(), json!({}));
    };
    rig.press(300., 12.);
    rig.key("down"); // from the filter into the tree
    rig.key("x");
    said(&mut rig, "x x");
    rig.key("shift-up");
    said(&mut rig, "shift-up ");
    if cfg!(target_os = "macos") {
        rig.key("cmd-n");
        said(&mut rig, "cmd-n ");
    }
    // a row that is dragged onto another, one with all that is chosen, and files of the Finder
    let row = |at: f32| 28. + 24. * at + 12.;
    rig.carry(row(3.), row(5.));
    said(&mut rig, "/p/3 on 5 false");
    rig.carry(row(0.), row(4.));
    said(&mut rig, "/p/0,/p/1 on 4 false");
    let position = point(px(300.), px(row(6.)));
    let finder = [FileDropEvent::Entered { position, paths: ExternalPaths(["/d/pic.png".into()].into_iter().collect()) }, FileDropEvent::Pending { position }, FileDropEvent::Submit { position }];
    rig.events(finder.map(PlatformInput::FileDrop));
    said(&mut rig, "/d/pic.png on 6 true");
    // what is under a place to drop on is pressed as ever
    rig.press(30., 770.);
    said(&mut rig, "pressed");
    rig.carry(row(3.), 770.);
    said(&mut rig, "/p/3 in the area");
    // Escape puts back what is dragged, and it stays put back while the button is held
    let at = |y: f32| point(px(300.), px(y));
    let (button, held) = (MouseButton::Left, Some(MouseButton::Left));
    let over = |y: f32| PlatformInput::MouseMove(MouseMoveEvent { position: at(y), pressed_button: held, ..Default::default() });
    rig.events([PlatformInput::MouseDown(MouseDownEvent { button, position: at(row(3.)), click_count: 1, ..Default::default() }), over(row(3.) + 6.), over(row(5.))]);
    rig.key("escape");
    rig.events([over(row(4.)), over(row(5.)), PlatformInput::MouseUp(MouseUpEvent { button, position: at(row(5.)), click_count: 1, ..Default::default() })]);
    said(&mut rig, "/p/3 in the area");
    rig.carry(row(3.), row(5.));
    said(&mut rig, "/p/3 on 5 false");
    // a row far away is drawn once it is in view, with those around it
    assert!(rig.tree("page").contains("rows 0 to "));
    rig.key("end");
    assert!(rig.tree("page").contains("to 1005."), "{}", rig.tree("page"));
    rig.settle();
    rig.picture("tree-end");
    rig.press(300., 400.);
    assert!(rig.tree("page").contains("said click 9"), "{}", rig.tree("page"));

    let menu = |rig: &mut Rig| rig.update(|shell, _, cx| shell.overlays().read(cx).stack().top().is_some());
    rig.press_with(MouseButton::Right, 300., 400.);
    assert!(menu(&mut rig));
    rig.picture("menu");
    rig.key("down"); // past the one that cannot run
    rig.key("enter");
    assert!(!menu(&mut rig));
    assert!(rig.tree("page").contains("said ran open 9"), "{}", rig.tree("page"));
    // it gave the keyboard back, and Escape closes one without running anything
    rig.key("y");
    said(&mut rig, "y y");
    rig.press_with(MouseButton::Right, 300., 400.);
    rig.key("escape");
    assert!(!menu(&mut rig));
    said(&mut rig, "y y");
}

#[test]
fn a_palette_that_asks_waits_for_what_is_found() {
    let aside = if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" };
    for (keys, said) in [(["b", "enter"], "typed b, ran b"), (["b", aside], "typed b, beside b")] {
        let page = panel(
            "this.palette = ui.PaletteState.new('Any file', 'asks'); this.said = []; this.found = async (text) => { await command({ type: 'close_session', session_id: 3 }); this.palette.set_items([{ id: text, label: `${text}.rs`, section: 'Files', at: [0, 1] }]); this.palette.settle(); this.cx.notify(); }; this.cx = cx; this.palette.open();",
            "ui.Stack.new().size_full().child(text(`said ${this.said.join(', ')}`))
            .child(ui.CommandPalette.new(this.palette).on_run((id, cx) => { this.said.push(`ran ${id}`); cx.notify(); }).on_aside((id, cx) => { this.said.push(`beside ${id}`); cx.notify(); }).on_type((text, cx) => { this.said.push(`typed ${text}`); void this.found(text); cx.notify(); }))",
        );
        let mut rig = Rig::new(&in_slot("page", "work", &page), &[]);
        assert_eq!(rig.problems(), json!({}));
        keys.iter().for_each(|key| rig.key(key));
        assert!(rig.tree("page").contains("said typed b"), "{}", rig.tree("page"));
        assert!(!rig.tree("page").contains(said), "what was there before is not run");
        let asked = rig.host.sent.borrow()[0].0;
        rig.update(|shell, _, _| shell.reply(asked, r#"{"ok":true}"#));
        assert!(rig.tree("page").contains(said), "{}", rig.tree("page"));
        assert_eq!(rig.problems(), json!({}));
    }
}

#[test]
fn a_frameless_modal_has_no_buttons_and_closes_as_any_other() {
    let page = |frameless: &str| {
        panel(
            "this.modal = ui.OverlayState.new('modal'); this.a = ui.InputState.new('A'); this.b = ui.InputState.new('B'); this.left = 0; for (const field of [this.a, this.b]) field.on('change', (_, cx) => cx.notify());",
            &format!(
                "ui.Stack.new().size_full().child(ui.Button.new('open').label('Open').w_full().on_click((_, cx) => {{ this.modal.open(); this.a.focus(); cx.notify(); }})).child(text(`a ${{this.a.value()}}, b ${{this.b.value()}}, left ${{this.left}}`))
                .child(ui.FormModal.new(this.modal, 'Settings'){frameless}.width(900).height(600).on_submit(() => {{}}).on_close((_, cx) => {{ this.left += 1; cx.notify(); }}).child(ui.Stack.new().size_full().child(ui.Input.new(this.a)).child(ui.Input.new(this.b))))"
            ),
        )
    };
    // `frameless()` is on, as any switch; without its frame the fields are all there is to step through
    for (frameless, said) in [(".frameless()", "a xz, b y, left 0"), (".frameless(true)", "a xz, b y, left 0"), (".frameless(false)", "a x, b y, left 0"), ("", "a x, b y, left 0")] {
        let mut rig = drawn(&page(frameless));
        assert_eq!(rig.problems(), json!({}));
        rig.press(600., 12.);
        for key in ["x", "tab", "y", "tab", "z"] {
            rig.key(key);
        }
        rig.picture(&format!("dialog{}", frameless.replace(['.', '(', ')'], "-")));
        assert!(rig.tree("page").contains(said), "{frameless}: {}", rig.tree("page"));
        rig.key("escape");
        assert!(rig.tree("page").contains("left 1"), "{frameless} Escape: {}", rig.tree("page"));
        rig.press(600., 12.);
        rig.press(600., 600.);
        assert!(rig.tree("page").contains("left 1"), "{frameless} a click in it: {}", rig.tree("page"));
        rig.press(20., 780.);
        assert!(rig.tree("page").contains("left 2"), "{frameless} a click outside: {}", rig.tree("page"));
        assert_eq!(rig.problems(), json!({}));
    }
}

#[test]
fn a_dialog_draws_what_escape_does_to_it() {
    // nothing here calls `cx.notify()` when the dialog changes, and no `on_close` does it
    let page = |dirty: bool| {
        panel(
            "this.modal = ui.OverlayState.new('modal');",
            &format!(
                "ui.Stack.new().size_full().child(ui.Button.new('open').label('Open').w_full().on_click(() => {{ this.modal.open(); this.modal.set_dirty({dirty}); }})).child(text(`open ${{this.modal.is_open()}}, renders ${{renders}}`)).child(ui.FormModal.new(this.modal, 'New job'))"
            ),
        )
    };
    let layers = |rig: &mut Rig| {
        rig.update(|shell, _, cx| {
            let stack = shell.overlays().read(cx).stack();
            (stack.layers().len(), stack.discard_prompt().is_some())
        })
    };
    for dirty in [true, false] {
        let mut rig = drawn(&page(dirty));
        assert_eq!(rig.problems(), json!({}));
        let empty = rig.pixels();
        rig.press(600., 12.);
        assert!(rig.tree("page").contains("open true"), "{}", rig.tree("page"));
        let open = rig.pixels();
        rig.key("escape");
        assert_eq!(layers(&mut rig), if dirty { (1, true) } else { (0, false) });
        let after = rig.pixels();
        assert!(rig.tree("page").contains(if dirty { "open true" } else { "open false" }), "{}", rig.tree("page"));
        if cfg!(target_os = "macos") {
            let changed = |a: &[u8], b: &[u8]| a.iter().zip(b).filter(|(a, b)| a != b).count();
            assert!(changed(&empty, &open) > 10_000, "the form is drawn");
            // the question over it, or nothing of it
            assert!(changed(&open, &after) > 10_000, "dirty: {dirty}");
            rig.picture(&format!("escape-{}", if dirty { "asks" } else { "closes" }));
        }
        if dirty {
            // the question takes the keys: Escape keeps the form
            rig.key("escape");
            assert_eq!(layers(&mut rig), (1, false));
            if cfg!(target_os = "macos") {
                assert!(rig.pixels().iter().zip(&after).any(|(a, b)| a != b), "the question is gone");
            }
        }
    }
}

#[test]
fn a_reloaded_panel_takes_its_dialogs_with_it() {
    let page = panel(
        "this.under = ui.OverlayState.new('modal'); this.over = ui.OverlayState.new('modal'); this.under.open(); this.over.open(); this.over.set_dirty(true);",
        "ui.Stack.new().children([ui.FormModal.new(this.under, 'Under'), ui.FormModal.new(this.over, 'Over')])",
    );
    let mut rig = Rig::new(&[], &in_slot("page", "work", &page));
    assert_eq!(rig.problems(), json!({}));
    let layers = |rig: &mut Rig| rig.update(|shell, _, cx| shell.overlays().read(cx).stack().layers().len());
    assert_eq!(layers(&mut rig), 2);
    rig.edit(&[("panels/page/main.js", &panel("", "text('new')"))]);
    rig.settle();
    assert!(rig.tree("page").contains("new"));
    assert_eq!(layers(&mut rig), 0, "nothing would draw them, and they would take Escape");
}

/// A page that has gone closes its own layer, which may not be the top one by then.
#[test]
fn a_script_ends_its_own_layer_and_not_those_over_it() {
    for under in ["", "this.edit.edit();"] {
        let page = panel(
            &format!(
                "this.shell = ui.OverlayState.new('sheet'); this.edit = ui.InlineEditState.new('Title', 'old'); this.palette = ui.PaletteState.new(); this.said = [];
                this.shell.open(); {under} cx.timer.after(20, (cx) => {{ this.palette.open(); cx.notify(); }}); cx.timer.after(40, (cx) => {{ this.edit.cancel(); this.shell.dismiss(); this.shell.dismiss(); cx.notify(); }});"
            ),
            "ui.Stack.new().size_full().child(ui.FormSheet.new(this.shell, 'Jobs').on_close((saved) => this.said.push(saved)).child(ui.InlineEditRow.new(this.edit))).child(ui.CommandPalette.new(this.palette)).child(text(`shell ${this.shell.is_open()}, palette ${this.palette.is_open()}, said ${this.said}, title ${this.edit.value()}`))",
        );
        let mut rig = Rig::new(&in_slot("page", "work", &page), &[]);
        assert_eq!(rig.problems(), json!({}));
        let now = |rig: &mut Rig| rig.update(|shell, window, cx| (shell.overlays().read(cx).stack().layers().iter().map(|l| l.kind).collect::<Vec<_>>(), window.focused(cx)));
        if !under.is_empty() {
            rig.key("x"); // typed, not saved
            assert!(rig.update(|shell, _, cx| shell.overlays().read(cx).stack().layers().iter().any(|l| l.dirty)));
        }
        rig.cx.advance_clock(std::time::Duration::from_millis(25));
        rig.settle();
        let (kinds, focused) = now(&mut rig);
        assert_eq!((kinds.len(), kinds.last()), (2 + usize::from(!under.is_empty()), Some(&deckhand_kit::OverlayKind::Palette)));
        rig.cx.advance_clock(std::time::Duration::from_millis(25));
        rig.settle();
        assert_eq!(now(&mut rig), (vec![deckhand_kit::OverlayKind::Palette], focused), "the palette is as it was, with the keyboard");
        let tree = rig.tree("page");
        assert!(tree.contains("shell false, palette true, said false, title old"), "{tree}");
        assert_eq!(rig.problems(), json!({}));
    }
}

#[test]
fn a_component_has_the_room_its_place_gives_it() {
    let slot = |rig: &mut Rig| {
        assert_eq!(rig.problems(), json!({}));
        let labels = rig.update(|shell, _, _| shell.origin_labels());
        assert_eq!(labels.len(), 1);
        labels[0].1
    };
    const MARK: &str = "deckhand.ModSlot.new('mark', { mod: 'none', pane: 'none' })";

    // Full-bleed content reaches the bottom. Only Work clips and outlines its upper corners.
    for surface in ["sidebar", "work"] {
        let body = format!("div().w(240).h(160).child(ui.Panel.new().frame('{surface}').child(div().size_full().bg('#ff0000').child({MARK})))");
        let mut rig = drawn(&panel("", &body));
        assert_eq!(slot(&mut rig).size, size(px(240.), px(160.)));
        #[cfg(target_os = "macos")]
        {
            let image = rig.cx.capture_screenshot(rig.window).unwrap();
            let scale = image.width() / 1200;
            let (right, bottom) = (240 * scale - 1, 160 * scale - 1);
            use deckhand_kit::KitThemeExt as _;
            let (radius, line) = rig.cx.update(|cx| (f32::from(cx.kit().radius_md()), cx.kit().palette().border.subtle.0));
            let stroke = |x, y| (0..3).all(|i| image.get_pixel(x, y).0[i].abs_diff(line[i]) <= 2);
            assert_eq!(image.get_pixel(right / 2, bottom / 2).0[..3], [255, 0, 0]);
            for x in [0, right] {
                let outlined = surface == "work";
                assert_eq!(stroke(x, bottom / 2), outlined, "{surface}: side outline");
                assert_eq!(stroke(right / 2, 0), outlined, "{surface}: top outline");
                assert_eq!(image.get_pixel(right / 2, bottom).0[..3], [255, 0, 0], "{surface}: bottom hairline");
                assert_eq!(stroke(x, bottom), outlined, "{surface}: side reaches the bottom");
                assert_eq!(image.get_pixel(x.abs_diff(scale), bottom).0[..3], [255, 0, 0], "{surface}: square foot");
                // Along the diagonal, red starts just inside Work's stroke or at the very first pixel.
                let red = (0..right / 2).find(|&d| image.get_pixel(x.abs_diff(d), d).0[0] > 160).unwrap();
                let edge = if outlined { (radius - (radius - 1.) * std::f32::consts::FRAC_1_SQRT_2) * scale as f32 } else { 0. };
                assert!((red as f32 - edge).abs() <= 0.55, "{surface}: red at {red}, expected {edge}");
            }
        }
    }

    // a hairline is as high as its row, however the row places the others
    for align in ["start", "center", "end"] {
        let row =
            format!("ui.Stack.new().size_full().child(ui.Row.new().align('{align}').w(400).child(div().w(100).h(80)).child(ui.Divider.new().vertical().child({MARK})).child(div().w(100).h(20)))");
        let mut rig = drawn(&panel("", &row));
        assert_eq!(slot(&mut rig).size.height, px(80.), "{align}");
    }
    if cfg!(target_os = "macos") {
        let mut rig = drawn(&panel("", "ui.Stack.new().size_full().child(ui.Row.new().align('center').w(400).child(div().w(100).h(80)).child(ui.Divider.new().vertical()).child(div().w(100).h(20)))"));
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() / 1200;
        let inked = (0..80 * scale).filter(|y| (90 * scale..120 * scale).any(|x| image.get_pixel(x, *y) != image.get_pixel(300 * scale, *y))).count();
        assert!(inked as u32 >= 78 * scale, "{inked} of {}", 80 * scale);
    }

    // nothing here: in the middle of its place
    let action = {
        let mut rig = drawn(&panel("", &format!("div().w(600).h(400).child(ui.EmptyState.new('').action(div().w(100).h(10).child({MARK})))")));
        slot(&mut rig)
    };
    assert_eq!(action.center().x, px(300.));
    assert!((action.center().y - px(200.)).abs() < px(40.), "{action:?}");

    // an open dialog is over the page, not in it
    for dialog in ["ui.FormModal.new(this.modal, 'One')", "ui.FormSheet.new(this.sheet, 'One')", "ui.ConfirmModal.new(this.confirm, 'One?', 'Two')"] {
        let state = dialog.split_once("this.").unwrap().1.split([',', ')']).next().unwrap();
        let init = |open: bool| if open { format!("this.{state}.open();") } else { String::new() };
        let body = format!("ui.Stack.new().spacing('lg').size_full().child(div().h(50)).child({dialog}).child(div().h(50).child({MARK}))");
        let place = |open: bool| {
            let main = panel(&format!("this.modal = ui.OverlayState.new('modal'); this.sheet = ui.OverlayState.new('sheet'); this.confirm = ui.OverlayState.new('modal'); {}", init(open)), &body);
            let mut rig = drawn(&main);
            assert_eq!(rig.update(|shell, _, cx| shell.overlays().read(cx).stack().layers().len()), usize::from(open));
            slot(&mut rig)
        };
        assert_eq!(place(true), place(false), "{dialog}");
    }
}

#[test]
fn opening_an_overlay_does_not_redraw_panels_with_closed_overlays() {
    let opener = panel(
        "this.modal = ui.OverlayState.new('modal'); watch((s) => s.ui.open, (was, now) => { if (was === now) return true; now ? this.modal.open() : this.modal.dismiss(); return false; });",
        "ui.Stack.new().child(ui.FormModal.new(this.modal, 'One')).child(text(`opener ${renders} ${this.modal.is_open()}`))",
    );
    let bystander = panel("this.modal = ui.OverlayState.new('modal');", "ui.Stack.new().child(ui.FormModal.new(this.modal, 'Other')).child(text(`bystander ${renders}`))");
    let mut files = Vec::new();
    files.extend(in_slot("opener", "overlays", &opener));
    files.extend(in_slot("bystander", "work", &bystander));
    let mut rig = Rig::new(&files, &[]);
    assert_eq!(rig.problems(), json!({}));

    let count = |rig: &mut Rig, name: &str| -> usize {
        let tree = rig.tree(name);
        tree.split_once(&format!("{name} ")).and_then(|(_, rest)| rest.split([' ', '"']).next()?.parse().ok()).unwrap_or_else(|| panic!("{name}: {tree}"))
    };
    let bystander_before = count(&mut rig, "bystander");
    let opener_before = count(&mut rig, "opener");

    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("open".into(), true.into())]), cx));
    assert!(rig.tree("opener").contains("true"), "{}", rig.tree("opener"));
    assert!(count(&mut rig, "opener") > opener_before, "opener redrew when its modal opened");
    assert_eq!(count(&mut rig, "bystander"), bystander_before, "bystander with a closed OverlayState must not redraw");

    let opener_open = count(&mut rig, "opener");
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("open".into(), false.into())]), cx));
    assert!(rig.tree("opener").contains("false"), "{}", rig.tree("opener"));
    assert!(count(&mut rig, "opener") > opener_open, "opener redrew when its modal closed");
    assert_eq!(count(&mut rig, "bystander"), bystander_before, "bystander must still not redraw on close");
}

/// Every `OverlayState` of the panel stays closed, so nothing else has it draw.
#[test]
fn a_palette_that_closes_draws_its_panel_again() {
    let page = panel(
        "this.palette = ui.PaletteState.new(); this.modal = ui.OverlayState.new('modal'); this.said = 'nothing'; watch((s) => s.ui.open, (was, now) => { if (was === now) return true; if (now) this.palette.open(); return true; });",
        "ui.Stack.new().size_full().child(ui.FormModal.new(this.modal, 'Other')).child(ui.CommandPalette.new(this.palette).on_run((id) => { this.said = id; })).child(text(`page ${renders} ${this.palette.is_open()} ${this.said}`))",
    );
    let mut rig = Rig::new(&in_slot("page", "overlays", &page), &[]);
    assert_eq!(rig.problems(), json!({}));
    let shown = |rig: &mut Rig| -> (usize, String) {
        let tree = rig.tree("page");
        let (n, rest) = tree.split_once("page ").and_then(|(_, rest)| rest.split_once(' ')).unwrap_or_else(|| panic!("{tree}"));
        (n.parse().unwrap(), rest.split(['"', '\n']).next().unwrap().to_owned())
    };
    let is_open = |rig: &mut Rig| rig.update(|shell, _, cx| !shell.overlays().read(cx).stack().layers().is_empty());
    let mut open = false;
    for (way, said) in [("escape", "false nothing"), ("click", "false nothing"), ("enter", "false ")] {
        for now in [false, true] {
            rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("open".into(), now.into())]), cx));
        }
        assert!(is_open(&mut rig), "{way}: it did not open");
        rig.key("n"); // a query draws the palette, not its panel
        let (before, _) = shown(&mut rig);
        match way {
            "click" => rig.press(4., 790.),
            key => rig.key(key),
        }
        open |= is_open(&mut rig);
        let (after, tree) = shown(&mut rig);
        assert_eq!(after, before + 1, "{way}: {tree}");
        assert!(tree.starts_with(said), "{way}: {tree}");
    }
    assert!(!open);
}

#[test]
fn a_code_editor_keeps_its_text_language_and_wrap() {
    let page = panel(
        "this.code = ui.CodeEditorState.new('toml', 'Nothing yet', 'a = 1', true); this.plain = ui.CodeEditorState.new('', '', 'x', false); this.shipped = ui.CodeEditorState.new(); this.heard = 0;
        this.code.on('change', (_, cx) => { this.heard += 1; cx.notify(); });
        watch((s) => s.ui.step, (was, now) => { if (was === now) return true;
            if (now === 1) { this.code.set_value('b = 2'); this.code.set_soft_wrap(false); this.code.set_language('markdown'); }
            if (now === 2) this.code.focus();
            return false; });",
        "ui.Stack.new().size_full().child(ui.CodeEditor.new(this.code).height(200).label('Service')).child(ui.CodeEditor.new(this.plain).toolbar(false).disabled(true)).child(ui.Stack.new().flex_1().min_h_0().child(ui.CodeEditor.new(this.shipped).fill()))
            .child(text(`<${this.code.value()}> ${this.code.soft_wrap()} ${this.plain.soft_wrap()} ${this.shipped.soft_wrap()} heard ${this.heard > 0}`))",
    );
    let mut rig = drawn(&page);
    assert_eq!(rig.problems(), json!({}));
    let shows = |rig: &mut Rig, what: &str| assert!(rig.tree("page").contains(what), "{what}: {}", rig.tree("page"));
    shows(&mut rig, "<a = 1> true false true heard false");
    let step = |rig: &mut Rig, n: u32| rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("step".into(), n.into())]), cx));
    step(&mut rig, 1);
    shows(&mut rig, "<b = 2> false false true");
    step(&mut rig, 2);
    rig.key("x");
    shows(&mut rig, "<xb = 2> false false true heard true");
    // (the panel does not hear of the wrap: it reads it when it draws next)
    rig.key("alt-z");
    step(&mut rig, 3);
    shows(&mut rig, "<xb = 2> true false true heard true");
    assert_eq!(rig.problems(), json!({}));
}

/// The shipped Jobs page on the real runtime: Edit reads the note, and its form is where the details were.
#[cfg(target_os = "macos")]
#[test]
fn a_job_is_edited_in_the_place_of_its_details() {
    let shipped = [
        "jobs/panel.json",
        "jobs/main.js",
        "jobs/form.js",
        "jobs/editor.js",
        "jobs/steps.js",
        "jobs/note.js",
        "jobs/words.js",
        "jobs/ask.js",
        "modals/folder.js",
        "modals/chrome.js",
        "sidebar/title.js",
    ]
    .map(|name| {
        let path = format!("panels/{name}");
        let text = fs::read_to_string(format!("{DEFAULTS}/{path}")).unwrap();
        (path, text)
    });
    let cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    let mut rig = Rig::on(cx, &shipped, &[], Watch::Nothing);
    let job = |id: &str, name: &str| json!({ "id": id, "name": name, "schedule": "manual", "enabled": true, "harness": "pi", "owner_kind": "none", "owner": "", "steps": 1, "prompt": "One", "last_status": "" });
    rig.full(json!({
        "jobs": { "unread": 0, "items": [job("a1", "Morning review"), job("a2", "Digest")], "limits": {} }, "workspaces": { "items": [] }, "sessions": { "open": [] },
        "navigation": { "focus_widget": "", "left_tab": "all_jobs" }, "atlas": { "open": false }, "status": {}, "settings": {},
    }));
    rig.settle();
    assert_eq!(rig.problems(), json!({}));
    rig.picture("jobs");
    let layers = |rig: &mut Rig| rig.update(|shell, _, cx| shell.overlays().read(cx).stack().layers().len());
    let note = "---\nid: a1\nschedule: manual\n---\n# Morning review\n\n## Prompt\nRead the list, and say what is new.\n\n- one\n- two\n";
    rig.press(1030., 84.); // Edit
    let answers = [
        ("job_list", json!({ "jobs": [{ "id": "a1", "path": "/n/a1.md" }] })),
        ("doc_open", json!({ "doc_id": 1, "text": note })),
        ("doc_reload", json!({})),
        ("doc_open", json!({ "doc_id": 1, "text": note })),
    ];
    for (answered, (asks, data)) in answers.into_iter().enumerate() {
        let sent = rig.host.sent.borrow().clone();
        assert_eq!((sent.len(), sent[answered].1.command()["type"].clone()), (answered + 1, json!(asks)));
        rig.update(|shell, _, _| shell.reply(sent[answered].0, &json!({ "ok": true, "data": data }).to_string()));
        rig.settle();
    }
    rig.picture("jobs-edit");
    assert_eq!((rig.problems(), layers(&mut rig)), (json!({}), 0), "it is no dialog");

    // typed in the prompt: Cancel asks, and Escape on the question keeps the draft
    rig.press(700., 400.);
    rig.key("cmd-up");
    rig.key("x");
    rig.key("cmd-f");
    rig.picture("jobs-find");
    rig.key("escape");
    rig.press(1097., 66.);
    assert_eq!(layers(&mut rig), 1);
    rig.picture("jobs-discard");
    rig.key("escape");
    assert_eq!(layers(&mut rig), 0);
    // the keys are the form's with the keyboard in the code: to the settings and back, and save
    rig.key("ctrl-alt-up");
    rig.picture("jobs-settings");
    // The detail lives in a registered slot, outside the outer script tree. Exercise it directly.
    rig.press(480., 280.); // Schedule
    assert!(rig.update(|shell, _, cx| shell.select_open(cx)));
    rig.key("escape");
    rig.key("ctrl-alt-down");
    rig.key("cmd-up");
    rig.key("y");
    rig.key("cmd-enter");
    let sent = rig.sent();
    assert_eq!((sent.len(), &sent[4]["type"], &sent[4]["path"]), (5, &json!("job_save"), &json!("/n/a1.md")));
    assert_eq!(sent[4]["text"], json!(note.replace("Read the", "yxRead the")));

    // Cancel while it is saved asks; the save that goes through ends the edit, and the question with it
    rig.press(1097., 66.);
    assert_eq!(layers(&mut rig), 1);
    let save = rig.host.sent.borrow().last().unwrap().0;
    rig.update(|shell, _, _| shell.reply(save, &json!({ "ok": true, "data": { "path": "/n/a1.md" } }).to_string()));
    rig.settle();
    assert_eq!(layers(&mut rig), 0);
    assert!(!rig.tree("jobs").contains("ConfirmModal"));
    assert_eq!(rig.problems(), json!({}));
}

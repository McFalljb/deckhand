//! The kit in a real window, drawn headless: every control and shell in every look, and the keys
//! that matter driven through the window the way the platform delivers them.
//!
//! The pictures go to `window/target/tmp/kit-*.png`.
#![cfg(target_os = "macos")]

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
    task::Poll,
    time::Duration,
};

use deckhand_kit::*;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable as _, HeadlessAppContext, InteractiveElement as _, IntoElement, KeyBinding, KeyDownEvent, KeyUpEvent,
    Keystroke, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement as _, Pixels, PlatformInput, Point, Render, Styled as _, Subscription, Window, WindowBounds, WindowOptions,
    component::input::{EditorState, InputState, TextareaState},
    div, point, px, size,
};

struct Harness<V: 'static> {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<V>,
}

impl<V: Render> Harness<V> {
    fn open(build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> Self {
        let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        let opening = cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
            let bounds = Bounds { origin: Default::default(), size: size(px(1100.), px(720.)) };
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| build(window, cx)))
        });
        cx.run_until_parked();
        let mut opening = std::pin::pin!(opening);
        let Poll::Ready(opened) = opening.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) else { panic!("the window did not open") };
        let (window, view) = opened.expect("open_window");
        cx.simulate_window_scale_factor_change(window, 1.);
        Self { cx, window, view }
    }

    fn update<R>(&mut self, f: impl FnOnce(&mut V, &mut Window, &mut Context<V>) -> R) -> R {
        let view = self.view.clone();
        let out = self.cx.update_window(self.window, |_, window, cx| view.update(cx, |view, cx| f(view, window, cx))).unwrap();
        self.settle();
        out
    }

    /// Keys as typed: each reaches the window after the last one was drawn.
    fn keys(&mut self, keys: &'static str) {
        for key in keys.split(' ') {
            let key = Keystroke::parse(key).unwrap();
            self.cx
                .update_window(self.window, |_, window, cx| {
                    window.dispatch_keystroke(key.clone(), cx);
                    window.dispatch_event(PlatformInput::KeyUp(KeyUpEvent { keystroke: key }), cx);
                })
                .unwrap();
            self.settle();
        }
    }

    fn settle(&mut self) {
        self.cx.run_until_parked();
        self.cx.update_window(self.window, |_, window, cx| window.draw(cx).clear(cx)).unwrap();
    }

    /// A press and release at each point in turn, a drag when they are apart. `first` runs before
    /// them with nothing drawn in between, as when news arrives just ahead of a click.
    fn mouse(&mut self, down: Point<Pixels>, up: Point<Pixels>, first: impl FnOnce(&mut V, &mut Window, &mut Context<V>)) {
        let (view, button) = (self.view.clone(), MouseButton::Left);
        self.cx
            .update_window(self.window, |_, window, cx| {
                view.update(cx, |view, cx| first(view, window, cx));
                window.dispatch_event(PlatformInput::MouseDown(MouseDownEvent { button, position: down, click_count: 1, ..Default::default() }), cx);
                if up != down {
                    for step in [0.5, 1.] {
                        let position = down + (up - down) * step;
                        window.dispatch_event(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(button), ..Default::default() }), cx);
                        window.draw(cx).clear(cx);
                    }
                }
                window.dispatch_event(PlatformInput::MouseUp(MouseUpEvent { button, position: up, click_count: 1, ..Default::default() }), cx);
            })
            .unwrap();
        self.settle();
    }

    /// The middle of what is drawn in `colour`, give or take a rounding step, and about how many
    /// pixels, from every fifth one.
    fn find(&mut self, colour: Color) -> Option<(Point<Pixels>, usize)> {
        self.settle();
        let image = self.cx.capture_screenshot(self.window).expect("capture_screenshot");
        let ([r, g, b, _], near) = (colour.0, |a: u8, b: u8| a.abs_diff(b) <= 1);
        let (mut x, mut y, mut n) = (0, 0, 0);
        for (column, row, pixel) in image.enumerate_pixels().step_by(5) {
            if near(pixel.0[0], r) && near(pixel.0[1], g) && near(pixel.0[2], b) {
                (x, y, n) = (x + column as usize, y + row as usize, n + 1);
            }
        }
        (n > 0).then(|| (point(px((x / n) as f32), px((y / n) as f32)), n * 5))
    }

    /// Draws the window and returns how much of it each colour covers, from every fifth pixel.
    fn shot(&mut self, name: &str) -> HashMap<[u8; 3], usize> {
        self.settle();
        let image = self.cx.capture_screenshot(self.window).expect("capture_screenshot");
        image.save(format!("{}/kit-{name}.png", env!("CARGO_TARGET_TMPDIR"))).unwrap();
        let mut counts = HashMap::new();
        for pixel in image.pixels().step_by(5) {
            *counts.entry([pixel.0[0], pixel.0[1], pixel.0[2]]).or_default() += 1;
        }
        counts
    }
}

// --- every control and shell -------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Page {
    Controls,
    ListDetail,
    Settings,
    Table,
}

struct Gallery {
    page: Page,
    overlays: Entity<Overlays>,
    modal: Option<OverlayId>,
    sheet: Option<OverlayId>,
    confirm: Option<OverlayId>,
    input: Entity<InputState>,
    search: Entity<InputState>,
    text: Entity<TextareaState>,
    code: Entity<EditorState>,
    select: Entity<SelectOptions>,
    table: Entity<DataTableState>,
    rename: Entity<InlineEditRow>,
    palette: Entity<CommandPalette>,
}

impl Gallery {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let overlays = cx.new(Overlays::new);
        let columns = vec![TableColumn::new("Job", px(220.)), TableColumn::new("Runs", px(90.)).numeric(), TableColumn::new("State", px(140.)).unsortable()];
        let rows =
            (0..40).map(|i| TableRow::new(format!("job-{i}"), [format!("Nightly check {i}").into(), TableCell::number(f64::from(i * 7 % 13), (i * 7 % 13).to_string()), "Idle".into()])).collect();
        Self {
            page: Page::Controls,
            modal: None,
            sheet: None,
            confirm: None,
            input: cx.new(|cx| InputState::new(window, cx).default_value("deckhand")),
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search")),
            text: cx.new(|cx| TextareaState::new(window, cx).default_value("Check the build\nand say what broke.")),
            code: CodeEditor::state("markdown", "# Steps\n\nCheck the build and say what broke.", Some(true), window, cx),
            select: Select::state(vec![SelectOption::new("opus", "Opus"), SelectOption::new("sonnet", "Sonnet")], Some("opus"), window, cx),
            table: DataTable::state(columns, rows, window, cx),
            rename: cx.new(|cx| InlineEditRow::new("Name", "Nightly check", &overlays, window, cx)),
            palette: cx.new(|cx| CommandPalette::new(ACTIONS.iter().map(Into::into).collect(), &overlays, window, cx)),
            overlays,
        }
    }

    fn controls(&self) -> impl IntoElement {
        let row = || div().flex().items_center().gap_2();
        let tones = [Tone::Neutral, Tone::Accent, Tone::Success, Tone::Warning, Tone::Danger, Tone::Info];
        ScrollArea::new("controls").child(
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_4()
                .child(SectionHeader::new("Controls").count(19).action(IconButton::new("add", IconName::Plus, "Add")))
                .child(
                    row()
                        .child(Button::new("primary").label("Run now").primary())
                        .child(Button::new("default").label("Edit"))
                        .child(Button::new("ghost").label("Skip").ghost())
                        .child(Button::new("subtle").label("Suggested").subtle())
                        .child(Button::new("danger").label("Delete").danger())
                        .child(Button::new("disabled").label("Disabled").disabled(true))
                        .child(Button::new("loading").label("Saving").loading(true))
                        .child(Kbd::new("cmd-shift-p")),
                )
                .child(row().children(tones.map(|tone| Badge::new(format!("{tone:?}")).tone(tone))).child(Badge::count(12)))
                .child(row().children(tones.map(|tone| StatusPill::new(tone, format!("{tone:?}")))))
                .child(Divider::horizontal())
                .child(row().child(Switch::new("switch").checked(true)).child(Checkbox::new("check").checked(true).label("Notify me")).child(Checkbox::new("off").label("Quietly")))
                .child(div().w(px(320.)).flex().flex_col().gap_2().children([
                    Input::new(&self.input).accessibility_label("Name").into_any_element(),
                    Input::new(&self.input).accessibility_label("Folder").invalid(true).into_any_element(),
                    SearchInput::new(&self.search).into_any_element(),
                    TextArea::new(&self.text).accessibility_label("Prompt").into_any_element(),
                    Select::new(&self.select).accessibility_label("Model").into_any_element(),
                ]))
                .child(CodeEditor::new(&self.code).accessibility_label("Steps").height(px(110.)))
                .child(Tabs::new("tabs", ["Overview", "Runs", "Settings"]).selected(1))
                .child(KeyValueRow::new("Folder", "~/work").mono())
                .child(HighlightedText::new("New shell tab", vec![0..3, 4..5]))
                .child(self.rename.clone()),
        )
    }

    fn inspector(&self) -> impl IntoElement {
        InspectorPanel::new("inspector", "Details")
            .on_close(|_, _, _| {})
            .section(InspectorSection::new("run", "Last run").badge(Badge::count(3)).child(KeyValueRow::new("State", "Finished")))
            .section(InspectorSection::new("log", "Log").collapsed().child("hidden"))
    }
}

impl Render for Gallery {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let main = match self.page {
            Page::Controls => self.controls().into_any_element(),
            Page::ListDetail => ListDetailShell::new("jobs", "Jobs")
                .count(1)
                .action(IconButton::new("new", IconName::Plus, "New job"))
                .search(&self.search)
                .filter(Button::new("all").label("All").selected(true))
                .row(div().p_2().child("Nightly check"))
                .detail(None::<gpui_kit::Div>)
                .empty_detail(EmptyState::new("No job selected").icon(IconName::Inbox).description("Choose a job to see its runs.").action(Button::new("create").label("New job").primary()))
                .into_any_element(),
            Page::Settings => SettingsShell::new("settings", vec![SettingsNavItem::new("look", "Appearance").icon(IconName::Palette), SettingsNavItem::new("keys", "Keyboard")], "look", &self.search)
                .scope("On this Mac, for every project.")
                .dirty(true)
                .action(Button::new("apply").label("Apply").primary())
                .child(
                    SettingsGroup::new("Look")
                        .description("Colours and type.")
                        .child(SettingRow::new("theme", "Theme", Select::new(&self.select).accessibility_label("Theme")).description("Changes at once.").on_revert(|_, _, _| {}))
                        .child(
                            SettingRow::new("size", "Text size", div().w(px(120.)).child(Input::new(&self.input).accessibility_label("Text size").invalid(true)))
                                .error(Some("Use a number from 10 to 24.")),
                        ),
                )
                .into_any_element(),
            Page::Table => DataTable::new(&self.table, "Jobs").density(Density::Compact).into_any_element(),
        };
        div()
            .relative()
            .size_full()
            .child(
                WorkspacePage::new("page", [Crumb::new("deckhand").on_click(|_, _, _| {}), Crumb::new("Jobs")])
                    .status(StatusPill::new(Tone::Success, "Running"))
                    .modes(SegmentedControl::new("modes", ["List", "Board"]).selected(0))
                    .action(IconButton::new("more", IconName::Ellipsis, "More"))
                    .right_rail(self.inspector(), px(260.))
                    .child(main),
            )
            .children(self.modal.map(|id| {
                FormModal::new(&self.overlays, id, "New job")
                    .description("Runs on its own, on a schedule.")
                    .submit_label("Create job")
                    .on_submit(|_, _| {})
                    .child(Input::new(&self.input).accessibility_label("Name"))
                    .child(TextArea::new(&self.text).accessibility_label("Prompt"))
            }))
            .children(self.sheet.map(|id| FormSheet::new(&self.overlays, id, "Edit job").on_submit(|_, _| {}).footer(Button::new("delete").label("Delete…").ghost()).child(self.rename.clone())))
            .children(self.confirm.map(|id| ConfirmModal::new(&self.overlays, id, "Delete this job?", "Its past runs are kept.").confirm_label("Delete job").danger()))
            .child(self.palette.clone())
    }
}

#[test]
fn every_control_and_shell_draws_in_every_look() {
    let mut h = Harness::open(Gallery::new);
    let looks: Vec<String> = h.cx.update(|cx| cx.global::<ThemeRegistry>().themes().iter().map(|t| t.name.to_string()).collect());
    assert_eq!(looks.len(), 4);
    for look in looks {
        for appearance in ThemeAppearance::ALL {
            h.cx.update(|cx| apply_theme(&look, appearance, cx));
            let base = h.cx.update(|cx| cx.kit().palette().bg.base.0);
            for page in [Page::Controls, Page::ListDetail, Page::Settings, Page::Table] {
                h.update(|g, _, cx| {
                    g.page = page;
                    cx.notify();
                });
                let colours = h.shot(&format!("{look}-{}-{page:?}", appearance.name()).to_lowercase());
                assert!(colours.len() > 50, "{look} {appearance:?} {page:?} drew {} colours", colours.len());
                // The look reached the pixels: its own ground is under a good part of every page.
                let ground = colours.get(&base[..3]).copied().unwrap_or_default();
                assert!(ground * 5 > colours.values().sum(), "{look} {appearance:?} {page:?} is not on its own ground");
            }
        }
    }
}

#[test]
fn every_overlay_draws_over_the_page() {
    let mut h = Harness::open(Gallery::new);
    for appearance in ThemeAppearance::ALL {
        h.cx.update(|cx| apply_theme(DEFAULT_THEME, appearance, cx));
        let name = appearance.name();
        h.shot(&format!("page-{name}"));
        let page = std::fs::read(format!("{}/kit-page-{name}.png", env!("CARGO_TARGET_TMPDIR"))).unwrap();
        let mut seen = HashSet::from([page]);
        let mut expect_new = |h: &mut Harness<Gallery>, what: &str| {
            h.shot(&format!("{what}-{name}"));
            assert!(seen.insert(std::fs::read(format!("{}/kit-{what}-{name}.png", env!("CARGO_TARGET_TMPDIR"))).unwrap()), "{what} changed nothing on screen");
        };

        h.update(|g, window, cx| {
            g.modal = Some(g.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)));
            cx.notify();
        });
        expect_new(&mut h, "modal");
        h.update(|g, window, cx| {
            let id = g.modal.unwrap();
            g.overlays.update(cx, |o, cx| {
                o.set_dirty(id, true, cx);
                o.escape(window, cx)
            })
        });
        expect_new(&mut h, "discard");
        h.update(|g, window, cx| g.overlays.update(cx, |o, cx| o.confirm_discard(window, cx)));

        h.update(|g, window, cx| {
            g.sheet = Some(g.overlays.update(cx, |o, cx| o.open(OverlayKind::Sheet, window, cx)));
            cx.notify();
        });
        h.update(|g, window, cx| g.rename.update(cx, |row, cx| row.edit(window, cx)));
        expect_new(&mut h, "sheet");
        h.keys("escape escape");

        h.update(|g, window, cx| {
            g.confirm = Some(g.overlays.update(cx, |o, cx| o.open(OverlayKind::Confirm, window, cx)));
            cx.notify();
        });
        expect_new(&mut h, "confirm");
        h.keys("escape");

        h.update(|g, window, cx| g.palette.update(cx, |p, cx| p.open(window, cx)));
        h.keys("n s t");
        expect_new(&mut h, "palette");
        h.keys("escape");

        h.update(|_, window, cx| Toast::new(Tone::Success, "Job created").title("Done").show(window, cx));
        h.settle();
        h.cx.advance_clock(Duration::from_secs(1)); // it fades in
        expect_new(&mut h, "toast");
        assert!(h.update(|g, _, cx| g.overlays.read(cx).stack().layers().is_empty()));
    }
}

// --- keys --------------------------------------------------------------------------------------

struct FormPage {
    overlays: Entity<Overlays>,
    form: Option<OverlayId>,
    row: Option<Entity<InlineEditRow>>,
    field: Entity<InputState>,
    fieldless: bool,
    submitted: Rc<Cell<usize>>,
    saved: Rc<RefCell<Vec<String>>>,
    _saved: Subscription,
}

impl FormPage {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let overlays = cx.new(Overlays::new);
        let row = cx.new(|cx| InlineEditRow::new("Name", "old", &overlays, window, cx));
        let saved = Rc::new(RefCell::new(Vec::new()));
        let log = saved.clone();
        let _saved = cx.subscribe(&row, move |_, _, InlineEditEvent::Saved(value): &InlineEditEvent, _| log.borrow_mut().push(value.to_string()));
        Self { overlays, form: None, row: Some(row), field: cx.new(|cx| InputState::new(window, cx)), fieldless: false, submitted: Rc::default(), saved, _saved }
    }

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = Some(self.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)));
        cx.notify();
    }

    fn row(&self) -> &Entity<InlineEditRow> {
        self.row.as_ref().unwrap()
    }

    fn form_is_open(&self, cx: &App) -> bool {
        self.overlays.read(cx).is_open(self.form.unwrap())
    }
}

impl Render for FormPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let submitted = self.submitted.clone();
        div().relative().size_full().children(self.form.map(|id| {
            FormModal::new(&self.overlays, id, "Job")
                .on_submit(move |_, _| submitted.set(submitted.get() + 1))
                .children(self.row.clone())
                .children((!self.fieldless).then(|| Input::new(&self.field).accessibility_label("Folder")))
        }))
    }
}

#[test]
fn escape_leaves_the_inline_edit_then_the_form() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.row().update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x y");
    assert_eq!(h.update(|p, _, cx| p.row().read(cx).input().read(cx).value().to_string()), "oldxy", "typing did not reach the row");

    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| (p.row().read(cx).is_editing(), p.row().read(cx).value().to_string(), p.form_is_open(cx))), (false, "old".into(), true));
    h.keys("escape");
    assert!(!h.update(|p, _, cx| p.form_is_open(cx)));
    assert!(h.update(|p, _, _| p.saved.borrow().is_empty() && p.submitted.get() == 0));
}

#[test]
fn escape_closes_a_form_whose_focused_field_is_gone() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.field.update(cx, |field, cx| field.focus(window, cx)));
    h.keys("x");
    h.update(|p, _, cx| {
        p.fieldless = true;
        cx.notify();
    });
    h.keys("escape");
    assert!(!h.update(|p, _, cx| p.form_is_open(cx)));
}

#[test]
fn enter_saves_the_inline_edit_and_not_the_form_around_it() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.row().update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x enter");
    assert_eq!(h.update(|p, _, cx| (p.saved.borrow().clone(), p.submitted.get(), p.row().read(cx).is_editing(), p.form_is_open(cx))), (vec!["oldx".to_string()], 0, false, true));

    // The form's own field submits it.
    h.update(|p, window, cx| p.field.update(cx, |field, cx| field.focus(window, cx)));
    h.keys("enter");
    assert_eq!(h.update(|p, _, _| p.submitted.get()), 1);
}

#[test]
fn a_dirty_form_asks_before_escape_closes_it() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| {
        p.field.update(cx, |field, cx| field.focus(window, cx));
        let id = p.form.unwrap();
        p.overlays.update(cx, |o, cx| o.set_dirty(id, true, cx));
    });
    let asked = |h: &mut Harness<FormPage>| h.update(|p, _, cx| (p.form_is_open(cx), p.overlays.read(cx).stack().discard_prompt().is_some()));
    h.keys("escape");
    assert_eq!(asked(&mut h), (true, true));
    h.keys("escape");
    assert_eq!(asked(&mut h), (true, false));
    // Keeping it puts the caret back where it was.
    h.keys("z");
    assert_eq!(h.update(|p, _, cx| p.field.read(cx).value().to_string()), "z");

    // The question is a dialog of its own: Tab to "Discard", Enter.
    h.keys("escape tab tab enter");
    assert_eq!(asked(&mut h), (false, false));
}

/// A form over something that takes keys, as a terminal does.
struct HeldPage {
    overlays: Entity<Overlays>,
    form: OverlayId,
    held: bool,
    focus: FocusHandle,
    keys: Vec<String>,
}

impl Render for HeldPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let terminal = div().h(px(100.)).track_focus(&self.focus).on_key_down(cx.listener(|this, event: &KeyDownEvent, _, _| this.keys.push(event.keystroke.key.clone())));
        div().relative().size_full().child(FormModal::new(&self.overlays, self.form, "Job").height(px(400.)).held(self.held).child(terminal))
    }
}

#[test]
fn a_form_that_is_held_has_no_way_out_and_leaves_escape_to_what_has_the_keyboard() {
    let mut h = Harness::open(|window, cx| {
        let overlays = cx.new(Overlays::new);
        let form = overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        HeldPage { overlays, form, held: true, focus, keys: Vec::new() }
    });
    // The window is 1100 by 720, and the form 520 by 400: beside it, its × and its Cancel.
    let ways_out = [point(px(20.), px(700.)), point(px(790.), px(185.)), point(px(715.), px(535.))];
    let is_open = |h: &mut Harness<HeldPage>| h.update(|p, _, cx| p.overlays.read(cx).is_open(p.form));
    let click = |h: &mut Harness<HeldPage>, at: Point<Pixels>| h.mouse(at, at, |_, _, _| {});
    h.keys("escape a");
    assert_eq!((is_open(&mut h), h.update(|p, _, _| p.keys.join(" "))), (true, "escape a".into()));
    for at in ways_out {
        click(&mut h, at);
        assert!(is_open(&mut h), "{at:?}");
    }
    // let go, each of them leaves it again
    h.update(|p, _, cx| {
        p.held = false;
        cx.notify();
    });
    for way in [None, Some(ways_out[0]), Some(ways_out[1]), Some(ways_out[2])] {
        h.update(|p, window, cx| {
            p.form = p.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx));
            window.focus(&p.focus, cx);
            cx.notify();
        });
        assert!(is_open(&mut h));
        match way {
            Some(at) => click(&mut h, at),
            None => h.keys("escape"),
        }
        assert!(!is_open(&mut h), "{way:?}");
    }
    assert_eq!(h.update(|p, _, _| p.keys.join(" ")), "escape a", "Escape was the form's");
}

/// Marks where its parent, which must be `relative`, is drawn.
fn place(seen: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement + use<> {
    let seen = seen.clone();
    gpui_kit::canvas(move |bounds, _, _| seen.set(bounds), |_, _, _, _| {}).absolute().inset_0().size_full()
}

/// A modal with two fields, over a page with one.
struct FramelessPage {
    overlays: Entity<Overlays>,
    modal: Option<OverlayId>,
    frameless: bool,
    height: Option<Pixels>,
    fields: [Entity<InputState>; 3],
    body: Rc<Cell<Bounds<Pixels>>>,
    submitted: Rc<Cell<usize>>,
}

impl FramelessPage {
    fn harness() -> Harness<Self> {
        Harness::open(|window, cx| Self {
            overlays: cx.new(Overlays::new),
            modal: None,
            frameless: true,
            height: None,
            fields: std::array::from_fn(|_| cx.new(|cx| InputState::new(window, cx))),
            body: Rc::default(),
            submitted: Rc::default(),
        })
    }

    fn open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.modal = Some(self.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)));
        self.fields[1].update(cx, |field, cx| field.focus(window, cx));
        cx.notify();
    }

    fn texts(&self, cx: &App) -> [String; 3] {
        self.fields.each_ref().map(|field| field.read(cx).value().to_string())
    }

    /// Whether the modal is open, and whether "Discard changes?" is asked.
    fn state(&self, cx: &App) -> (bool, bool) {
        let stack = self.overlays.read(cx).stack();
        (stack.is_open(self.modal.unwrap()), stack.discard_prompt().is_some())
    }
}

impl Render for FramelessPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let submitted = self.submitted.clone();
        let [page, first, second] = self.fields.each_ref().map(Input::new);
        div().relative().size_full().child(page).children(self.modal.map(|id| {
            let mut modal = FormModal::new(&self.overlays, id, "Settings").description("Not drawn").width(px(900.)).frameless(self.frameless);
            if let Some(height) = self.height {
                modal = modal.height(height);
            }
            modal.on_submit(move |_, _| submitted.set(submitted.get() + 1)).child(div().relative().size_full().child(place(&self.body)).child(first).child(second))
        }))
    }
}

#[test]
fn a_frameless_modal_is_only_its_children_from_edge_to_edge() {
    let mut h = FramelessPage::harness();
    h.update(FramelessPage::open);
    h.shot("frameless");
    // The window is 1100 by 720; the hairline around the card takes one pixel on each side.
    let inside = |width: f32, height: f32| Bounds::centered_at(point(px(550.), px(360.)), size(px(width - 2.), px(height - 2.)));
    let body = |h: &mut Harness<FramelessPage>, height: Option<Pixels>| {
        h.update(|p, _, cx| {
            p.height = height;
            cx.notify();
        });
        h.update(|p, _, _| p.body.get())
    };
    assert_eq!(body(&mut h, None), inside(900., 624.), "the window less 96");
    assert_eq!(body(&mut h, Some(px(500.))), inside(900., 500.));
    let margin = h.cx.update(|cx| cx.kit().spacing().xl);
    assert_eq!(body(&mut h, Some(px(5000.))), inside(900., 720. - 2. * margin), "never past the window");

    // No primary button; the same form with its frame has one.
    let accent = h.cx.update(|cx| cx.kit().palette().accent.primary);
    let buttons = |h: &mut Harness<FramelessPage>| h.find(accent).map_or(0, |(_, pixels)| pixels);
    h.update(|_, window, cx| window.blur(cx));
    assert!(buttons(&mut h) < 100, "{}", buttons(&mut h));
    h.update(|p, _, cx| {
        p.frameless = false;
        cx.notify();
    });
    assert!(buttons(&mut h) > 1000, "{}", buttons(&mut h));
}

#[test]
fn a_frameless_modal_keeps_the_keyboard_and_every_way_out() {
    let mut h = FramelessPage::harness();
    h.update(FramelessPage::open);
    // Its fields are all there is to step through: no ×, Cancel or submit, and nothing of the page.
    h.keys("a tab b tab c");
    assert_eq!(h.update(|p, _, cx| p.texts(cx)), ["", "ac", "b"]);
    h.keys("enter");
    assert_eq!(h.update(|p, _, _| p.submitted.get()), 1);

    let (inside, outside) = (point(px(550.), px(500.)), point(px(20.), px(700.)));
    h.mouse(inside, inside, |_, _, _| {});
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (true, false), "a click in it");
    h.mouse(outside, outside, |_, _, _| {});
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (false, false), "a click outside");
    h.update(FramelessPage::open);
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (false, false), "Escape");

    // With a draft, both ask.
    h.update(FramelessPage::open);
    h.update(|p, _, cx| p.overlays.update(cx, |o, cx| o.set_dirty(p.modal.unwrap(), true, cx)));
    h.mouse(outside, outside, |_, _, _| {});
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (true, true));
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (true, false));
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| p.state(cx)), (true, true));
}

/// An owner takes out its own layer, from under others that stay as they are.
#[test]
fn a_dismissed_layer_leaves_the_ones_over_it_and_their_keyboard() {
    struct Page {
        overlays: Entity<Overlays>,
        under: OverlayId,
        over: OverlayId,
        row: Entity<InlineEditRow>,
        page: FocusHandle,
        closed: Rc<RefCell<Vec<(OverlayId, bool)>>>,
        _closed: Subscription,
    }
    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let forms = [(self.under, "Under"), (self.over, "Over")].map(|(id, title)| FormModal::new(&self.overlays, id, title));
            div().relative().size_full().track_focus(&self.page).child(self.row.clone()).children(forms)
        }
    }
    for with_row in [false, true] {
        let mut h = Harness::open(move |window, cx| {
            let overlays = cx.new(Overlays::new);
            let row = cx.new(|cx| InlineEditRow::new("Name", "old", &overlays, window, cx));
            let page = cx.focus_handle();
            window.focus(&page, cx);
            let open = |window: &mut Window, cx: &mut Context<Page>| overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx));
            let under = open(window, cx);
            if with_row {
                row.update(cx, |row, cx| row.edit(window, cx));
            }
            let over = open(window, cx);
            let closed = Rc::new(RefCell::new(Vec::new()));
            let log = closed.clone();
            let _closed = cx.subscribe(&overlays, move |_, _, OverlayEvent::Closed { id, committed, .. }: &OverlayEvent, _| log.borrow_mut().push((*id, *committed)));
            Page { overlays, under, over, row, page, closed, _closed }
        });
        if with_row {
            // typed in, and then something opened over it
            h.update(|p, window, cx| p.row.read(cx).input().clone().update(cx, |input, cx| input.replace("typed", window, cx)));
            assert!(h.update(|p, _, cx| p.overlays.read(cx).stack().dirty_child(p.under).is_some()));
        }
        let focused = h.update(|_, window, cx| window.focused(cx)).expect("the top layer has the keyboard");
        h.update(|p, window, cx| {
            p.row.update(cx, |row, cx| row.dismiss(window, cx));
            let under = p.under;
            p.overlays.update(cx, |o, cx| o.dismiss(under, window, cx));
        });
        h.update(|p, window, cx| {
            assert!(!p.row.read(cx).is_editing() && p.row.read(cx).value() == "old");
            let stack = p.overlays.read(cx).stack();
            assert_eq!(stack.layers().iter().map(|l| l.id).collect::<Vec<_>>(), [p.over]);
            assert_eq!(stack.discard_prompt(), None);
            assert!(focused.is_focused(window), "the keyboard moved");
            let closed = p.closed.borrow();
            assert_eq!((closed.len(), closed.last()), (1 + usize::from(with_row), Some(&(p.under, false))), "it alone, and not as saved");
        });
        // the top one's end gives the keyboard back to what had it before them all
        h.keys("escape");
        h.update(|p, window, cx| {
            assert!(p.overlays.read(cx).stack().layers().is_empty());
            assert!(p.page.is_focused(window));
        });
    }
}

/// What the form saves would be without what is still being typed in the row.
#[test]
fn a_form_does_not_submit_over_a_row_still_being_edited() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.row().update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x");
    h.update(|p, window, cx| p.field.update(cx, |field, cx| field.focus(window, cx)));
    h.keys("enter");
    let state = |h: &mut Harness<FormPage>| h.update(|p, _, cx| (p.submitted.get(), p.row().read(cx).is_editing(), p.form_is_open(cx)));
    assert_eq!(state(&mut h), (0, true, true));
    // An owner that saved on its own is told too, and nothing closes.
    let outcome = h.update(|p, window, cx| {
        let form = p.form.unwrap();
        p.overlays.update(cx, |o, cx| o.commit(form, window, cx))
    });
    assert!(matches!(outcome, CommitOutcome::BlockedByChild(_)), "{outcome:?}");
    assert_eq!(state(&mut h), (0, true, true));
    assert_eq!(h.update(|p, _, cx| p.row().read(cx).input().read(cx).value().to_string()), "oldx");

    h.update(|p, window, cx| p.row().update(cx, |row, cx| row.save(window, cx)));
    h.update(|p, window, cx| p.field.update(cx, |field, cx| field.focus(window, cx)));
    h.keys("enter");
    assert_eq!(state(&mut h), (1, false, true));
    assert_eq!(h.update(|p, _, _| p.saved.borrow().clone()), ["oldx"]);
}

/// A live list can take away the row that is being edited.
#[test]
fn a_row_dropped_while_edited_leaves_no_layer_behind() {
    for (asked, elsewhere) in [(false, false), (true, false), (false, true)] {
        let mut h = Harness::open(FormPage::new);
        h.update(FormPage::open_form);
        h.update(|p, window, cx| p.row().update(cx, |row, cx| row.edit(window, cx)));
        h.keys("x");
        if asked {
            // "Discard changes?", about a draft that is about to go.
            h.update(|p, window, cx| {
                let form = p.form.unwrap();
                p.overlays.update(cx, |o, cx| o.request_close(form, window, cx));
            });
        }
        if elsewhere {
            h.update(|p, window, cx| p.field.update(cx, |field, cx| field.focus(window, cx)));
        }
        h.update(|p, _, cx| {
            p.row = None;
            cx.notify();
        });
        h.settle();
        assert_eq!(h.update(|p, _, cx| (p.overlays.read(cx).stack().layers().len(), p.overlays.read(cx).stack().discard_prompt())), (1, None));
        if elsewhere {
            h.keys("z");
            assert_eq!(h.update(|p, _, cx| p.field.read(cx).value().to_string()), "z", "the caret was taken away");
        }
        h.keys("escape");
        assert!(!h.update(|p, _, cx| p.form_is_open(cx)), "Escape did not reach the form (asked: {asked}, elsewhere: {elsewhere})");
    }
}

/// Dropping an inline editor while its dirty parent's discard prompt stays open must not leave
/// Keep Editing pointing at the removed input.
#[test]
fn dropping_a_row_under_a_dirty_parent_discard_prompt_keeps_form_focus() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, _, cx| {
        let form = p.form.unwrap();
        p.overlays.update(cx, |o, cx| o.set_dirty(form, true, cx));
    });
    h.update(|p, window, cx| p.row().update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x");
    // Open discard prompt on the dirty parent while focus is inside the inline editor.
    h.update(|p, window, cx| {
        let form = p.form.unwrap();
        p.overlays.update(cx, |o, cx| o.request_close(form, window, cx));
    });
    h.settle();
    assert!(h.update(|p, _, cx| p.overlays.read(cx).stack().discard_prompt().is_some()));

    // Live refresh removes the inline editor; the dirty parent's discard prompt stays open.
    h.update(|p, _, cx| {
        p.row = None;
        cx.notify();
    });
    h.settle();
    assert_eq!(h.update(|p, _, cx| (p.overlays.read(cx).stack().layers().len(), p.overlays.read(cx).stack().discard_prompt().is_some())), (1, true));

    // Keep Editing (Escape on discard prompt) must restore focus to the still-rendered form,
    // so a subsequent Escape reaches the form (re-opening the discard prompt) instead of going to root.
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| (p.form_is_open(cx), p.overlays.read(cx).stack().discard_prompt().is_some())), (true, false));
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| (p.form_is_open(cx), p.overlays.read(cx).stack().discard_prompt().is_some())), (true, true));
}

struct PalettePage {
    palette: Entity<CommandPalette>,
    ran: Rc<RefCell<Vec<String>>>,
    _ran: Subscription,
}

impl Render for PalettePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().child(self.palette.clone())
    }
}

fn palette_of(items: Vec<PaletteItem>) -> Harness<PalettePage> {
    Harness::open(move |window, cx| {
        let overlays = cx.new(Overlays::new);
        let palette = cx.new(|cx| CommandPalette::new(items, &overlays, window, cx));
        let ran = Rc::new(RefCell::new(Vec::new()));
        let log = ran.clone();
        let _ran = cx.subscribe(&palette, move |_, _, event: &PaletteEvent, _| {
            if let PaletteEvent::Run { id, aside } = event {
                log.borrow_mut().push(format!("{id}{}", if *aside { " aside" } else { "" }));
            }
        });
        PalettePage { palette, ran, _ran }
    })
}

impl Harness<PalettePage> {
    fn open_palette(&mut self) {
        self.update(|p, window, cx| p.palette.update(cx, |p, cx| p.open(window, cx)));
    }

    /// The middle of the selected row, if enough of it is in sight.
    fn selected_row(&mut self) -> Option<Point<Pixels>> {
        let colour = self.cx.update(|cx| {
            let bg = &cx.kit().palette().bg;
            bg.selected.over(bg.elevated)
        });
        self.find(colour).filter(|(_, pixels)| *pixels > 10_000).map(|(at, _)| at)
    }
}

/// `one`, `two`, … under one heading.
fn commands(ids: &[&'static str]) -> Vec<PaletteItem> {
    ids.iter().map(|id| PaletteItem::new(*id, *id, "Commands")).collect()
}

#[test]
fn a_click_on_a_row_that_changed_since_it_was_drawn_runs_only_what_it_showed() {
    let disabled = |ids: &[&'static str], off: &str| commands(ids).into_iter().map(|item| PaletteItem { disabled: item.id == off, ..item }).collect::<Vec<_>>();
    let cases = [
        ("nothing changed", commands(&["one", "two", "three"]), Some("three")),
        ("it moved", commands(&["three", "two", "one"]), Some("three")),
        ("the list is shorter", commands(&["one"]), None),
        ("the list is empty", Vec::new(), None),
        ("another is in its place", commands(&["one", "two", "four"]), None),
        ("it was disabled", disabled(&["one", "two", "three"], "three"), None),
    ];
    for (what, items, expected) in cases {
        let mut h = palette_of(commands(&["one", "two", "three"]));
        h.open_palette();
        h.keys("down down");
        let row = h.selected_row().expect("the selected row is not in sight");
        h.mouse(row, row, |p, _, cx| p.palette.update(cx, |p, cx| p.set_items(items, cx)));
        let ran = h.update(|p, _, cx| (p.ran.borrow().clone(), p.palette.read(cx).is_open()));
        assert_eq!(ran, (expected.map(String::from).into_iter().collect(), expected.is_none()), "{what}");
    }
}

#[test]
fn the_selected_command_is_always_in_sight() {
    // The first one that can run is far below the fold.
    let ids: Vec<String> = (0..40).map(|i| format!("command {i}")).collect();
    let items = ids.iter().enumerate().map(|(i, id)| PaletteItem { disabled: i < 30, ..PaletteItem::new(id.clone(), id.clone(), "Commands") }).collect();
    let mut h = palette_of(items);
    h.open_palette();
    assert!(h.selected_row().is_some(), "the first command that can run is not in sight");
    drop(h); // one renderer at a time

    // Every section's first row, going down past the fold and wrapping round.
    let items = (0..6).flat_map(|s| (0..2).map(move |i| PaletteItem::new(format!("{s}.{i}"), format!("Command {s}.{i}"), format!("Section {s}")))).collect();
    let mut h = palette_of(items);
    h.open_palette();
    for step in 0..=12 {
        assert!(h.selected_row().is_some(), "the selected command is not in sight after {step} steps");
        h.keys("down");
    }
    h.keys("up up up");
    assert!(h.selected_row().is_some(), "the last command is not in sight");
}

struct DroppedPalettePage {
    overlays: Entity<Overlays>,
    form: Option<OverlayId>,
    palette: Option<Entity<CommandPalette>>,
}

impl Render for DroppedPalettePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().relative().size_full().children(self.form.map(|id| FormModal::new(&self.overlays, id, "Job"))).children(self.palette.clone())
    }
}

#[test]
fn a_palette_dropped_while_open_leaves_no_layer_behind() {
    let mut h = Harness::open(|window, cx| {
        let overlays = cx.new(Overlays::new);
        let palette = Some(cx.new(|cx| CommandPalette::new(commands(&["one"]), &overlays, window, cx)));
        DroppedPalettePage { overlays, form: None, palette }
    });
    h.update(|p, window, cx| {
        p.form = Some(p.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)));
        cx.notify();
    });
    h.update(|p, window, cx| p.palette.as_ref().unwrap().update(cx, |palette, cx| palette.open(window, cx)));
    let layers = |h: &mut Harness<DroppedPalettePage>| h.update(|p, _, cx| p.overlays.read(cx).stack().layers().len());
    assert_eq!(layers(&mut h), 2);
    h.update(|p, _, cx| {
        p.palette = None;
        cx.notify();
    });
    h.settle();
    assert_eq!(layers(&mut h), 1);
    h.keys("escape");
    assert_eq!(layers(&mut h), 0, "Escape did not reach the form");
}

#[test]
fn the_palette_runs_what_is_typed_or_stepped_to() {
    let mut h = palette_of(ACTIONS.iter().map(Into::into).collect());
    let open = |h: &mut Harness<PalettePage>| h.open_palette();
    let selected = |h: &mut Harness<PalettePage>| h.update(|p, _, cx| p.palette.read(cx).selected().map(|i| i.id.to_string()));

    open(&mut h);
    h.keys("n s t");
    let typed = selected(&mut h).unwrap();
    h.keys("enter");
    assert_eq!(h.update(|p, _, cx| (p.ran.borrow().clone(), p.palette.read(cx).is_open())), (vec![typed.clone()], false));
    assert_eq!(action(&typed).unwrap().label, "New shell tab");

    open(&mut h);
    let first = selected(&mut h);
    assert_eq!(first.as_deref(), Some(ACTIONS[0].id), "the last query was kept");
    h.keys("down");
    assert_ne!(selected(&mut h), first);
    h.keys("up");
    assert_eq!(selected(&mut h), first);
    h.keys("up down"); // wraps round both ends
    assert_eq!(selected(&mut h), first);
    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| (p.ran.borrow().len(), p.palette.read(cx).is_open())), (1, false));
}

struct TablePage(Entity<DataTableState>);

impl Render for TablePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(DataTable::new(&self.0, "Letters"))
    }
}

#[test]
fn the_table_selects_by_key_and_keeps_the_row_when_rows_change() {
    let rows = |ids: &str| ids.chars().map(|c| TableRow::new(c.to_string(), [TableCell::from(c.to_string())])).collect::<Vec<_>>();
    let initial = rows("abc");
    let mut h = Harness::open(move |window, cx| TablePage(DataTable::state(vec![TableColumn::new("Letter", px(200.))], initial, window, cx)));
    let selected = |h: &mut Harness<TablePage>| h.update(|p, _, cx| p.0.read(cx).selected_row().and_then(|i| p.0.read(cx).delegate().row(i).map(|r| r.id.to_string())));
    h.update(|p, window, cx| {
        let handle = gpui_kit::Focusable::focus_handle(p.0.read(cx), cx);
        window.focus(&handle, cx);
        p.0.update(cx, |t, cx| t.set_selected_row(0, cx));
    });
    h.keys("down");
    assert_eq!(selected(&mut h).as_deref(), Some("b"));
    h.update(|p, _, cx| DataTable::set_rows(&p.0, rows("zabc"), cx));
    assert_eq!(selected(&mut h).as_deref(), Some("b"), "the selection moved to another row");
}

#[test]
fn new_rows_keep_the_sort_and_the_widths_and_are_drawn() {
    let rows = |ids: &str| ids.chars().map(|c| TableRow::new(c.to_string(), [TableCell::from(c.to_string()), "x".into()])).collect::<Vec<_>>();
    let initial = rows("bca");
    let columns = vec![TableColumn::new("Letter", px(200.)), TableColumn::new("Other", px(100.))];
    let mut h = Harness::open(move |window, cx| TablePage(DataTable::state(columns, initial, window, cx)));
    let shown = |h: &mut Harness<TablePage>| h.update(|p, _, cx| (0..4).filter_map(|i| p.0.read(cx).delegate().row(i).map(|r| r.id.to_string())).collect::<String>());
    let width = |h: &mut Harness<TablePage>| h.update(|p, _, cx| p.0.read(cx).col_width(0).unwrap());

    // The sort button at the end of the header, and the edge of the column.
    let (sort, edge) = (point(px(186.), px(14.)), point(px(199.), px(14.)));
    h.mouse(sort, sort, |_, _, _| {});
    assert_eq!(shown(&mut h), "cba", "the header did not sort");
    h.mouse(edge, edge + point(px(60.), px(0.)), |_, _, _| {});
    let resized = width(&mut h);
    assert!(resized > px(240.), "the column did not resize: {resized:?}");

    let told = Rc::new(Cell::new(0));
    let count = told.clone();
    let _told = h.update(|p, _, cx| cx.observe(&p.0, move |_, _, _| count.set(count.get() + 1)));
    h.update(|p, _, cx| DataTable::set_rows(&p.0, rows("dbca"), cx));
    assert_eq!(told.get(), 1, "new rows did not ask to be drawn");
    assert_eq!((shown(&mut h).as_str(), width(&mut h)), ("dcba", resized));

    // The header still knows it is sorted: the next click goes on to ascending, not back to descending.
    let sort = sort + point(resized - px(200.), px(0.));
    h.mouse(sort, sort, |_, _, _| {});
    assert_eq!(shown(&mut h), "abcd");
}

// --- focus --------------------------------------------------------------------------------------

struct FocusPage(Entity<InputState>);

impl Render for FocusPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().p(px(40.)).bg(cx.kit().palette().bg.panel.hsla()).child(Input::new(&self.0))
    }
}

/// The audit measures the ring by what the library is known to paint. This looks at what it paints.
#[test]
fn the_focus_ring_on_screen_is_the_one_the_audit_measures() {
    let mut h = Harness::open(|window, cx| FocusPage(cx.new(|cx| InputState::new(window, cx))));
    h.update(|p, window, cx| p.0.update(cx, |input, cx| input.focus(window, cx)));
    let looks: Vec<String> = h.cx.update(|cx| cx.global::<ThemeRegistry>().themes().iter().map(|t| t.name.to_string()).collect());
    for look in looks {
        for appearance in ThemeAppearance::ALL {
            h.cx.update(|cx| apply_theme(&look, appearance, cx));
            let (ring, ground) = h.cx.update(|cx| (contrast::painted_focus_ring(cx.kit().palette().border.focus), cx.kit().palette().bg.panel));
            assert!(contrast::contrast(ring, &[ground]) >= contrast::INDICATOR_MIN);
            // Two bands 3 px high, about 1000 px wide.
            let painted = h.find(ring.over(ground)).map_or(0, |(_, pixels)| pixels);
            assert!(painted > 5000, "{look} {appearance:?}: {painted} pixels of the measured ring");
        }
    }
}

/// Each control of every size, and a fact in both ways, as large as it is drawn.
struct SizePage {
    input: Entity<InputState>,
    seen: Rc<RefCell<HashMap<String, gpui_kit::Size<Pixels>>>>,
}

impl Render for SizePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let seen = |name: String, one: gpui_kit::AnyElement| {
            let seen = self.seen.clone();
            let mark = gpui_kit::canvas(move |b, _, _| _ = seen.borrow_mut().insert(name, b.size), |_, _, _, _| {});
            div().relative().flex_none().child(one).child(mark.absolute().inset_0().size_full())
        };
        let sizes = [("sm", ControlSize::Sm), ("md", ControlSize::Md), ("lg", ControlSize::Lg)].into_iter().flat_map(|(name, size)| {
            [
                seen(format!("button {name}"), Button::new(format!("b-{name}")).label("Run").size(size).into_any_element()),
                seen(format!("icon {name}"), IconButton::new(format!("i-{name}"), IconName::Plus, "Close").size(size).into_any_element()),
                seen(format!("input {name}"), Input::new(&self.input).size(size).into_any_element()),
            ]
        });
        let fact = |name: &str, row: KeyValueRow| seen(name.into(), div().w(px(150.)).child(row).into_any_element());
        div().size_full().flex().flex_col().items_start().children(sizes).child(fact("beside", KeyValueRow::new("Name", "x"))).child(fact("stacked", KeyValueRow::new("Name", "x").stacked()))
    }
}

#[test]
fn controls_are_24_28_and_34_high_and_a_stacked_fact_two_lines() {
    let mut h = Harness::open(|window, cx| SizePage { input: cx.new(|cx| InputState::new(window, cx)), seen: Rc::default() });
    h.settle();
    let seen = h.update(|p, _, _| p.seen.borrow().clone());
    for (name, height) in [("sm", 24.), ("md", 28.), ("lg", 34.)] {
        for control in ["button", "icon", "input"] {
            assert_eq!(seen[&format!("{control} {name}")].height, px(height), "{control} {name}");
        }
        assert_eq!(seen[&format!("icon {name}")].width, px(height), "square");
    }
    assert!(seen["stacked"].height > seen["beside"].height + px(10.), "{seen:?}");
}

/// What fills the modal has square corners of its own: they must not stand out of the round ones.
#[test]
fn what_fills_a_frameless_modal_stays_in_its_round_corners() {
    struct Page {
        overlays: Entity<Overlays>,
        modal: OverlayId,
        filled: bool,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let list = self.filled.then(|| ListDetailShell::new("list", "").row(div().h(px(20.))));
            div().size_full().child(FormModal::new(&self.overlays, self.modal, "Settings").width(px(900.)).height(px(500.)).frameless(true).children(list))
        }
    }

    let mut h = Harness::open(|window, cx| {
        let overlays = cx.new(Overlays::new);
        Page { modal: overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)), overlays, filled: false }
    });
    for appearance in ThemeAppearance::ALL {
        h.cx.update(|cx| apply_theme(DEFAULT_THEME, appearance, cx));
        // The outermost corner pixels of the card, from 100 to 1000 and 110 to 610.
        let mut corners = |filled: bool| {
            h.update(|p, _, cx| {
                p.filled = filled;
                cx.notify();
            });
            h.shot(&format!("frameless-list-{}-{filled}", appearance.name()));
            let image = h.cx.capture_screenshot(h.window).expect("capture_screenshot");
            [(101, 111), (998, 111), (101, 608), (998, 608)].map(|(x, y)| image.get_pixel(x, y).0)
        };
        assert_eq!(corners(true), corners(false), "{appearance:?}");
    }
}

// --- chrome -------------------------------------------------------------------------------------

/// A list and a card, with their titles or without.
struct ChromePage {
    titled: bool,
    search: Entity<InputState>,
    row: Rc<Cell<Bounds<Pixels>>>,
    card: Rc<Cell<Bounds<Pixels>>>,
    control: Rc<Cell<Bounds<Pixels>>>,
}

impl Render for ChromePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let title = if self.titled { "Title" } else { "" };
        let control = div().relative().child(place(&self.control)).child(Switch::new("switch"));
        let group = SettingsGroup::new(title).child(SettingRow::new("row", "Wrap lines", control));
        ListDetailShell::new("list", title)
            .search(&self.search)
            .row(div().relative().h(px(20.)).child(place(&self.row)))
            .detail(Some(div().p(px(20.)).child(div().relative().w(px(400.)).child(place(&self.card)).child(group))))
    }
}

#[test]
fn a_shell_without_a_title_keeps_no_room_for_it() {
    let mut h = Harness::open(|window, cx| ChromePage { titled: true, search: cx.new(|cx| InputState::new(window, cx)), row: Rc::default(), card: Rc::default(), control: Rc::default() });
    let seen = |h: &mut Harness<ChromePage>, titled: bool| {
        h.update(|p, _, cx| {
            p.titled = titled;
            cx.notify();
        });
        h.update(|p, _, _| (p.row.get(), p.card.get(), p.control.get()))
    };
    let (titled, bare) = (seen(&mut h, true), seen(&mut h, false));
    h.shot("untitled");
    let gap = h.cx.update(|cx| cx.kit().spacing().sm);
    assert_eq!(titled.0.top() - bare.0.top(), px(28. + gap), "the list's title and the gap under it");
    assert_eq!(bare.1.size.height, px(48.), "one row in its border");
    assert!(titled.1.size.height > px(48. + gap));
    // A switch takes its own width, at the row's end.
    assert_eq!(bare.1.right() - bare.2.right(), px(17.));
    assert!(bare.2.size.width < px(60.), "{:?}", bare.2);
}

/// The same control sits beside its label when there is room, below it when there is not.
#[test]
fn a_narrow_setting_wraps_the_control_instead_of_squeezing_the_label() {
    struct Rows([Rc<Cell<Bounds<Pixels>>>; 2]);
    impl Render for Rows {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().flex().children([480., 240.].into_iter().enumerate().map(|(i, width)| {
                let control = div().relative().w(px(188.)).h(px(24.)).child(place(&self.0[i]));
                div().w(px(width)).child(SettingRow::new(("mode", i), "Mode", control).description("System follows macOS."))
            }))
        }
    }
    let mut h = Harness::open(|_, _| Rows(Default::default()));
    h.settle();
    let [wide, narrow] = h.update(|p, _, _| p.0.each_ref().map(|v| v.get()));
    assert_eq!([wide.size.width, narrow.size.width], [px(188.); 2]);
    assert!(wide.left() > px(200.) && narrow.left() < px(510.) && narrow.right() <= px(720.), "{wide:?} {narrow:?}");
    assert!(narrow.top() >= wide.bottom(), "{wide:?} {narrow:?}");
}

/// One line between the list and what is beside it, as fine as the hairlines in both.
#[test]
fn a_hairline_parts_the_list_from_the_detail() {
    let mut h = Harness::open(|window, cx| ChromePage { titled: false, search: cx.new(|cx| InputState::new(window, cx)), row: Rc::default(), card: Rc::default(), control: Rc::default() });
    for appearance in ThemeAppearance::ALL {
        h.cx.update(|cx| apply_theme(DEFAULT_THEME, appearance, cx));
        h.settle();
        let (panel, line, base) = h.cx.update(|cx| (cx.kit().palette().bg.panel, cx.kit().palette().border.subtle, cx.kit().palette().bg.base));
        let image = h.cx.capture_screenshot(h.window).expect("capture_screenshot");
        // The list is 300 wide. Low down there is nothing else in either.
        let across: Vec<[u8; 4]> = (298..302).map(|x| image.get_pixel(x, 600).0).collect();
        assert_eq!(across, [panel.0, line.over(panel).0, base.0, base.0], "{appearance:?}");
    }
}

/// In one ink, as an icon is drawn, it would have neither the cap's orange nor the eyes' teal.
#[test]
fn the_brand_mark_is_in_full_colour_at_every_size() {
    struct Page(BrandMarkSize, Rc<Cell<gpui_kit::Size<Pixels>>>);

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let seen = self.1.clone();
            let measure = gpui_kit::canvas(move |b, _, _| seen.set(b.size), |_, _, _, _| {});
            div().size_full().flex().items_start().child(div().relative().flex_none().child(BrandMark::new().size(self.0)).child(measure.absolute().inset_0().size_full()))
        }
    }

    let mut h = Harness::open(|_, _| Page(BrandMarkSize::default(), Rc::default()));
    for scale in [1., 2.] {
        h.cx.simulate_window_scale_factor_change(h.window, scale);
        for (name, mark, edge) in [("sm", BrandMarkSize::Sm, 18.), ("md", BrandMarkSize::Md, 24.), ("lg", BrandMarkSize::Lg, 48.), ("xl", BrandMarkSize::Xl, 64.)] {
            h.update(|page, _, cx| {
                page.0 = mark;
                cx.notify();
            });
            h.settle();
            assert_eq!(h.update(|page, _, _| page.1.get()), size(px(edge), px(edge)), "{name}");
            let image = h.cx.capture_screenshot(h.window).unwrap();
            image.save(format!("{}/kit-brand-{name}-{scale}x.png", env!("CARGO_TARGET_TMPDIR"))).unwrap();
            // pixel for pixel the picture of that size: one scaled as it is drawn has ragged edges
            let width = (edge * scale) as u32;
            let file = format!("{}/assets/skipper/{width}.png", env!("CARGO_MANIFEST_DIR"));
            let png = gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Png, std::fs::read(&file).unwrap());
            let png = h.update(|_, _, cx| png.to_image_data(cx.svg_renderer())).unwrap();
            assert_eq!((png.size(0).width.0, png.size(0).height.0), (width as i32, width as i32), "{file}");
            let (mut solid, mut other) = (0, 0);
            for (at, bgra) in png.as_bytes(0).unwrap().chunks_exact(4).enumerate().filter(|(_, bgra)| bgra[3] == 255) {
                let drawn = image.get_pixel(at as u32 % width, at as u32 / width).0;
                solid += 1;
                other += usize::from([bgra[2], bgra[1], bgra[0]].iter().zip(drawn).any(|(a, b)| a.abs_diff(b) > 2));
            }
            assert!(solid > width * width / 2 && other == 0, "{name} at {scale}x: {other} of {solid} pixels are not those of {file}");
        }
    }
}

struct CodePage {
    code: Entity<EditorState>,
    readonly: bool,
    disabled: bool,
}

impl Render for CodePage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(CodeEditor::new(&self.code).accessibility_label("Code").fill().readonly(self.readonly).disabled(self.disabled))
    }
}

#[test]
fn a_code_editor_edits_wraps_and_finds() {
    let long = format!("one two one\n{}", "word ".repeat(400));
    let mut h = Harness::open(move |window, cx| CodePage { code: CodeEditor::state("", long, Some(true), window, cx), readonly: false, disabled: false });
    let rows = |h: &mut Harness<CodePage>| h.update(|p, _, cx| p.code.read(cx).content_height_f64());
    let wraps = |h: &mut Harness<CodePage>| h.update(|p, _, cx| CodeEditor::soft_wrap(&p.code, cx));
    let first = |h: &mut Harness<CodePage>| h.update(|p, _, cx| p.code.read(cx).value().lines().next().unwrap().to_owned());
    h.update(|p, window, cx| p.code.update(cx, |code, cx| code.focus(window, cx)));
    let wrapped = rows(&mut h);
    assert!(wraps(&mut h));
    h.keys("alt-z");
    assert!(!wraps(&mut h) && rows(&mut h) < wrapped, "{} is not under {wrapped}", rows(&mut h));
    // the toolbar's first button
    h.mouse(point(px(24.), px(14.)), point(px(24.), px(14.)), |_, _, _| {});
    assert!(wraps(&mut h) && rows(&mut h) == wrapped);

    h.update(|p, window, cx| p.code.update(cx, |code, cx| code.focus(window, cx)));
    h.keys("cmd-d cmd-d x");
    assert_eq!(first(&mut h), "x two x");
    h.keys("cmd-z");
    assert_eq!(first(&mut h), "one two one");
    h.keys("escape cmd-up tab");
    assert_eq!(first(&mut h), "    one two one");
    h.keys("shift-tab");
    assert_eq!(first(&mut h), "one two one");
    h.keys("cmd-f");
    assert!(h.update(|p, _, cx| p.code.read(cx).search_session().is_active()));

    h.update(|p, _, cx| CodeEditor::set_language(&p.code, "toml", cx));
    assert_eq!(h.update(|p, _, cx| p.code.read(cx).language_name()), "toml");
}

/// One that is open follows the settings at once, and one that opens later has them.
#[test]
fn a_code_editor_is_as_the_settings_have_the_editors() {
    use code::settings::EditorSettings;
    const TEXT: &str = "a:\n  b:\n    c\n";
    for opened_before in [true, false] {
        for wrap in [None, Some(true), Some(false)] {
            let told = format!("opened before: {opened_before}, wrap: {wrap:?}");
            let set = |h: &mut Harness<CodePage>, change: &dyn Fn(&mut EditorSettings)| {
                h.update(|_, _, cx| {
                    let mut settings = EditorSettings::of(cx).clone();
                    change(&mut settings);
                    cx.set_global(settings);
                });
                h.settle();
            };
            let mut h = Harness::open(move |window, cx| {
                if !opened_before {
                    cx.set_global(EditorSettings { line_numbers: false, indent_guides: false, wrap_code: true, tab_size: 8, hard_tabs: true, ..Default::default() });
                }
                CodePage { code: CodeEditor::state("", TEXT, wrap, window, cx), readonly: false, disabled: false }
            });
            h.settle();
            let look = |h: &mut Harness<CodePage>| {
                let (tab, wraps) = h.update(|p, _, cx| (p.code.read(cx).indent_tab_size(), CodeEditor::soft_wrap(&p.code, cx)));
                (h.cx.capture_screenshot(h.window).unwrap().into_raw(), (tab.tab_size, tab.hard_tabs, wraps))
            };
            let shipped = |h: &mut Harness<CodePage>| set(h, &|s| *s = EditorSettings::default());
            let (first, was) = look(&mut h);
            assert_eq!(was, (2, false, wrap.unwrap_or(!opened_before)), "{told}: its text says how it indents");
            shipped(&mut h);
            let (plain, _) = look(&mut h);
            assert_eq!(first == plain, opened_before, "{told}: with numbers and guides");
            for change in [(|s| s.line_numbers = false) as fn(&mut EditorSettings), |s| s.indent_guides = false] {
                set(&mut h, &change);
                assert!(look(&mut h).0 != plain, "{told}");
                shipped(&mut h);
                assert!(look(&mut h).0 == plain, "{told}");
            }
            // another text has its own word, or none
            h.update(|p, window, cx| CodeEditor::set_value(&p.code, "a", window, cx));
            set(&mut h, &|s| (s.tab_size, s.hard_tabs, s.wrap_code) = (8, true, true));
            assert_eq!(look(&mut h).1, (8, true, wrap.unwrap_or(true)), "{told}");
            // one that was turned over here stays until that is what changes
            if wrap.is_none() {
                h.update(|p, window, cx| CodeEditor::set_soft_wrap(&p.code, false, window, cx));
                set(&mut h, &|s| s.tab_size = 2);
                assert_eq!(look(&mut h).1, (2, true, false));
            }
        }
    }
}

#[test]
fn a_code_editor_to_read_takes_no_edit() {
    let mut h = Harness::open(|window, cx| CodePage { code: CodeEditor::state("", "kept", Some(false), window, cx), readonly: true, disabled: false });
    h.settle();
    h.update(|p, window, cx| p.code.update(cx, |code, cx| code.focus(window, cx)));
    h.keys("x");
    assert_eq!(h.update(|p, _, cx| (p.code.read(cx).value(), CodeEditor::soft_wrap(&p.code, cx))), ("kept".into(), false));
}

gpui_kit::actions!(shells_test, [AppFind, AppReplace, AppSplit, AppWrap]);

/// The window's menus as `menubar::install` has them: shortcuts of no context, bound after the kit's own.
fn menu_keys(h: &mut Harness<CodePage>) -> Rc<RefCell<Vec<&'static str>>> {
    let ran = Rc::<RefCell<Vec<&'static str>>>::default();
    h.cx.update(|cx| {
        cx.bind_keys([KeyBinding::new("cmd-f", AppFind, None), KeyBinding::new("alt-cmd-f", AppReplace, None), KeyBinding::new("cmd-d", AppSplit, None), KeyBinding::new("alt-z", AppWrap, None)]);
        let on = |name| {
            let ran = ran.clone();
            move || ran.borrow_mut().push(name)
        };
        let (find, replace, split, wrap) = (on("find"), on("replace"), on("split"), on("wrap"));
        cx.on_action(move |_: &AppFind, _| find());
        cx.on_action(move |_: &AppReplace, _| replace());
        cx.on_action(move |_: &AppSplit, _| split());
        cx.on_action(move |_: &AppWrap, _| wrap());
    });
    h.settle();
    ran
}

#[test]
fn a_code_editors_keys_are_its_own_before_the_menus() {
    let mut h = Harness::open(|window, cx| CodePage { code: CodeEditor::state("", "one two one", Some(true), window, cx), readonly: false, disabled: false });
    let ran = menu_keys(&mut h);
    let text = |h: &mut Harness<CodePage>| h.update(|p, _, cx| p.code.read(cx).value());
    let search = |h: &mut Harness<CodePage>| h.update(|p, _, cx| p.code.read(cx).search_session().clone());
    let focus = |h: &mut Harness<CodePage>| h.update(|p, window, cx| p.code.update(cx, |code, cx| code.focus(window, cx)));

    // with the keyboard elsewhere they are the menus'
    h.keys("cmd-f alt-cmd-f cmd-d alt-z");
    assert_eq!(ran.take(), ["find", "replace", "split", "wrap"]);
    assert!(!search(&mut h).is_active());

    focus(&mut h);
    h.keys("cmd-d cmd-d x");
    assert_eq!(text(&mut h), "x two x");
    h.keys("cmd-z escape alt-z");
    assert!(!h.update(|p, _, cx| CodeEditor::soft_wrap(&p.code, cx)));

    // the field of the search is typed in, and has the same keys
    h.keys("cmd-right cmd-f");
    h.keys("backspace t w");
    let now = search(&mut h);
    assert!(now.is_active() && !now.replace_mode);
    assert_eq!((now.query.as_str(), now.matcher.len()), ("tw", 1));
    h.keys("cmd-f o");
    assert_eq!(search(&mut h).query.as_str(), "o", "again: what is there is selected");
    h.keys("alt-cmd-f");
    assert!(search(&mut h).replace_mode);
    h.keys("escape");
    assert!(!search(&mut h).is_active());
    h.keys("alt-cmd-f");
    assert!(search(&mut h).is_active() && search(&mut h).replace_mode, "from the text too");
    h.keys("escape");
    assert_eq!((text(&mut h), ran.take()), ("one two one".into(), vec![]), "none of it was the menus', or typed in the text");

    // and none of them is the editor's under a prompt of the window's, whatever has the focus
    h.cx.update_window(h.window, |_, window, cx| {
        cx.set_prompt_builder(gpui_kit::fallback_prompt_renderer);
        drop(window.prompt(gpui_kit::PromptLevel::Info, "Sure?", None, &["Yes"], cx));
        cx.reset_prompt_builder();
    })
    .unwrap();
    focus(&mut h);
    h.keys("cmd-f");
    assert_eq!((search(&mut h).is_active(), ran.take()), (false, vec!["find"]));
}

#[test]
fn a_disabled_code_editor_has_no_find_and_no_wrap() {
    let mut h = Harness::open(|window, cx| CodePage { code: CodeEditor::state("", "one two one", Some(true), window, cx), readonly: false, disabled: false });
    let now = |h: &mut Harness<CodePage>| {
        h.update(|p, _, cx| {
            let code = p.code.read(cx);
            (code.search_session().is_active(), CodeEditor::soft_wrap(&p.code, cx), code.selections().len(), code.value())
        })
    };
    let (wrap, find) = (point(px(24.), px(14.)), point(px(70.), px(14.)));
    let press = |h: &mut Harness<CodePage>, at| h.mouse(at, at, |_, _, _| {});
    // the buttons are where they are pressed
    press(&mut h, find);
    press(&mut h, wrap);
    assert_eq!(now(&mut h), (true, false, 1, "one two one".into()));

    let still = (false, false, 1, "one two one".into());
    h.update(|p, _, cx| {
        p.disabled = true;
        cx.notify();
    });
    h.settle();
    assert_eq!(now(&mut h), still, "a search that was open is closed");
    press(&mut h, find);
    assert_eq!(now(&mut h), still);
    press(&mut h, wrap);
    assert_eq!(now(&mut h), still);
    // with the keyboard in it, however it came there; `cmd-shift-f` is the library's replace
    h.update(|p, window, cx| p.code.update(cx, |code, cx| code.focus(window, cx)));
    h.keys("cmd-f alt-cmd-f cmd-shift-f cmd-d cmd-d alt-z x");
    assert_eq!(now(&mut h), still);
}

struct Rows {
    chosen: Option<usize>,
    last: Rc<Cell<Bounds<Pixels>>>,
}

impl Render for Rows {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let row = |i| div().h(px(40.)).w_full().flex_none().relative().children((i == 99).then(|| place(&self.last)));
        div().size_full().child(ScrollArea::new("rows").reveal(self.chosen).children((0..100).map(row)))
    }
}

#[test]
fn a_scroll_area_shows_the_child_that_is_chosen_and_then_leaves_the_scroll_to_the_user() {
    let last = Rc::new(Cell::new(Bounds::default()));
    let (seen, page) = (last.clone(), px(720.));
    let mut desk = Harness::open(|_, _| Rows { chosen: None, last });
    let choose = |desk: &mut Harness<Rows>, chosen| {
        desk.update(|rows, _, cx| {
            rows.chosen = chosen;
            cx.notify();
        });
        desk.settle();
    };
    assert!(seen.get().top() > page, "far below: {:?}", seen.get());
    choose(&mut desk, Some(99));
    assert_eq!(seen.get().bottom(), page);
    choose(&mut desk, Some(0));
    assert!(seen.get().top() > page);
    // drawn again with the same one: the wheel's place is kept
    let delta = gpui_kit::ScrollDelta::Pixels(point(px(0.), px(-4000.)));
    desk.cx
        .update_window(desk.window, |_, window, cx| window.dispatch_event(PlatformInput::Scroll(gpui_kit::ScrollEvent { position: point(px(50.), px(50.)), delta, ..Default::default() }), cx))
        .unwrap();
    choose(&mut desk, Some(0));
    assert_eq!(seen.get().bottom(), page);
}

struct ListPage {
    list: Entity<RowList>,
    opened: Rc<RefCell<Vec<(String, bool)>>>,
    acted: Rc<RefCell<Vec<String>>>,
    _opened: Subscription,
}

impl ListPage {
    fn new(cx: &mut Context<Self>) -> Self {
        let list = cx.new(|cx| RowList::new("Found", cx));
        let (opened, acted) = (Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let (log, did) = (opened.clone(), acted.clone());
        let _opened = cx.subscribe(&list, move |_, _, event, _| match event {
            RowListEvent::Open { id, aside } => log.borrow_mut().push((id.to_string(), *aside)),
            RowListEvent::Act { id, button } => did.borrow_mut().push(format!("{button} {id}")),
        });
        Self { list, opened, acted, _opened }
    }
}

impl Render for ListPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(cx.kit().palette().bg.panel.hsla()).child(self.list.clone())
    }
}

/// `files` files with `hits` hits in each: `1`, `1.0`, `1.1`, …
fn hits(files: usize, hits: usize) -> Vec<ListRow> {
    let row = |id: String, heading| ListRow { label: id.clone().into(), id: id.into(), heading, lead: (!heading).then(|| "12".into()), ..Default::default() };
    (0..files).flat_map(|file| std::iter::once(row(file.to_string(), true)).chain((0..hits).map(move |hit| row(format!("{file}.{hit}"), false)))).collect()
}

#[test]
fn a_row_list_is_gone_through_by_keys_and_folds() {
    let mut h = Harness::open(|_, cx| ListPage::new(cx));
    h.update(|p, window, cx| {
        p.list.update(cx, |list, cx| {
            list.set_rows(hits(2, 2), cx);
            list.append(vec![ListRow { id: "1.2".into(), label: "more of the last".into(), ..Default::default() }], cx);
        });
        window.focus(&p.list.focus_handle(cx), cx);
    });
    let keys = |h: &mut Harness<ListPage>, keys| {
        h.keys(keys);
        h.update(|p, _, cx| (p.list.read(cx).selected().map(|id| id.to_string()), std::mem::take(&mut *p.opened.borrow_mut())))
    };
    let at = |id: &str| Some(id.to_string());
    assert_eq!(keys(&mut h, "down down enter"), (at("0.0"), vec![("0.0".into(), false)]));
    assert_eq!(keys(&mut h, "down cmd-enter"), (at("0.1"), vec![("0.1".into(), true)]));
    assert_eq!(keys(&mut h, "left"), (at("0"), vec![]), "its file folds, and is selected");
    assert_eq!(keys(&mut h, "down"), (at("1"), vec![]));
    assert_eq!(keys(&mut h, "up right down"), (at("0.0"), vec![]), "and unfolds");
    assert_eq!(keys(&mut h, "up up"), (at("1.2"), vec![]), "around the end");
    assert_eq!(keys(&mut h, "up up up enter"), (at("1"), vec![]), "Enter on a file folds it");
    // from outside, over the hits alone, the folded ones left out
    let step = |h: &mut Harness<ListPage>, forward| h.update(|p, _, cx| p.list.update(cx, |list, cx| list.step(forward, false, cx)).map(|id| id.to_string()));
    assert_eq!([step(&mut h, true), step(&mut h, true), step(&mut h, true), step(&mut h, false)], [at("0.0"), at("0.1"), at("0.0"), at("0.1")]);

    // with all of them folded there is none, and what is selected stays
    let folded = |h: &mut Harness<ListPage>, folded| h.update(|p, _, cx| p.list.update(cx, |list, cx| list.fold_all(folded, cx)));
    folded(&mut h, true);
    assert_eq!((keys(&mut h, "down").0, step(&mut h, true), keys(&mut h, "")), (at("0"), None, (at("0"), vec![])));
    folded(&mut h, false);
    assert_eq!(step(&mut h, true), at("0.0"));
    assert_eq!(keys(&mut h, "down down left"), (at("1"), vec![]));
    assert_eq!(keys(&mut h, "up"), (at("0.1"), vec![]));

    // others: what is folded stays so, and what is gone is not selected
    h.update(|p, _, cx| p.list.update(cx, |list, cx| list.set_rows(hits(3, 1), cx)));
    assert_eq!(keys(&mut h, "down down down"), (at("1"), vec![]));
    assert_eq!(keys(&mut h, "down"), (at("2"), vec![]));

    // a click, far down a long one, on the row that is selected
    h.update(|p, _, cx| {
        p.list.update(cx, |list, cx| {
            list.set_rows(hits(100, 100), cx);
            list.select(Some("70.7".into()), cx);
        })
    });
    let selected = h.cx.update(|cx| cx.kit().palette().bg.selected.over(cx.kit().palette().bg.panel));
    let (at, _) = h.find(selected).expect("the selected row is in sight");
    h.mouse(at, at, |_, _, _| {});
    assert_eq!(h.update(|p, _, _| p.opened.borrow().clone()), [("70.7".to_string(), false)]);
}

#[test]
fn a_rows_buttons_are_its_own_and_rows_are_left_out_and_go() {
    let mut h = Harness::open(|_, cx| ListPage::new(cx));
    h.update(|p, window, cx| {
        p.list.update(cx, |list, cx| {
            let button = |id: &'static str, key: &'static str, off| RowButton { id: id.into(), icon: IconName::Replace.into(), label: id.into(), key: key.into(), off };
            list.set_buttons(vec![button("replace", "shift-enter", false), button("leave", "space", false), button("take", "space", true)], cx);
            let mut rows = hits(2, 3);
            for row in &mut rows {
                (row.acts, row.count) = (row.id != "0.1", row.heading.then_some(3));
                if !row.heading {
                    (row.spans, row.with) = (std::iter::once(0..1).collect(), Some("new".into()));
                }
            }
            list.set_rows(rows, cx);
        });
        window.focus(&p.list.focus_handle(cx), cx);
    });
    let keys = |h: &mut Harness<ListPage>, keys| {
        h.keys(keys);
        h.update(|p, _, _| std::mem::take(&mut *p.acted.borrow_mut()))
    };
    let does = |h: &mut Harness<ListPage>, act: fn(&mut RowList, &mut Context<RowList>)| h.update(|p, _, cx| p.list.update(cx, act));
    let selected = |h: &mut Harness<ListPage>| h.update(|p, _, cx| p.list.read(cx).selected().map(|id| id.to_string()).unwrap_or_default());

    assert_eq!(keys(&mut h, "down down space shift-enter"), ["leave 0.0", "replace 0.0"]);
    assert_eq!(keys(&mut h, "down space shift-enter"), [""; 0], "nothing can be done to that one");
    does(&mut h, |list, cx| list.set_off(&"0.0".into(), true, cx));
    assert_eq!(keys(&mut h, "up space shift-enter"), ["take 0.0"]);
    assert_eq!(keys(&mut h, "up space"), ["leave 0"], "one of its rows is not left out");
    does(&mut h, |list, cx| list.set_off(&"0.2".into(), true, cx));
    assert_eq!(keys(&mut h, "space"), ["take 0"], "all that can be are");
    does(&mut h, |list, cx| list.set_off(&"0".into(), false, cx));
    assert_eq!(keys(&mut h, "space down space"), ["leave 0", "leave 0.0"]);

    // a row that goes leaves its place to the next, and the last takes its heading along
    does(&mut h, |list, cx| list.remove(&"0.0".into(), cx));
    assert_eq!(selected(&mut h), "0.1");
    does(&mut h, |list, cx| list.remove(&"0.1".into(), cx));
    does(&mut h, |list, cx| list.remove(&"0.2".into(), cx));
    assert_eq!(selected(&mut h), "1");
    assert_eq!(keys(&mut h, "down down down up shift-enter"), ["replace 1.1"]);
    does(&mut h, |list, cx| list.remove(&"1".into(), cx));
    assert_eq!((selected(&mut h), keys(&mut h, "down space")), (String::new(), vec![]));
    assert_eq!(h.update(|p, _, _| p.opened.borrow().len()), 0);

    // a heading with nothing that can be done in it is as it was left
    does(&mut h, |list, cx| {
        let mut rows = hits(1, 1);
        rows[0].acts = true;
        list.set_rows(rows, cx);
    });
    assert_eq!(keys(&mut h, "down space"), ["leave 0"]);
    does(&mut h, |list, cx| list.set_off(&"0".into(), true, cx));
    assert_eq!(keys(&mut h, "space"), ["take 0"]);
}

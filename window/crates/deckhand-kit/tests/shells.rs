//! The kit in a real window, drawn headless: every control and shell in every look, and the keys
//! that matter driven through the window the way the platform delivers them.
//!
//! The pictures go to `window/target/tmp/kit-*.png`.
#![cfg(target_os = "macos")]

use std::{
    cell::{Cell, RefCell},
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex, MutexGuard},
    task::Poll,
    time::Duration,
};

use deckhand_kit::*;
use gpui_kit::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Entity, HeadlessAppContext, IntoElement, KeyUpEvent, Keystroke, ParentElement as _, PlatformInput, Render, Styled as _, Subscription,
    Window, WindowBounds, WindowOptions,
    component::input::{InputState, TextareaState},
    div, px, size,
};

/// One headless renderer at a time.
static GPU: Mutex<()> = Mutex::new(());

struct Harness<V: 'static> {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<V>,
    _gpu: MutexGuard<'static, ()>,
}

impl<V: Render> Harness<V> {
    fn open(build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static) -> Self {
        let gpu = GPU.lock().unwrap_or_else(|e| e.into_inner());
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
        Self { cx, window, view, _gpu: gpu }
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
                        .child(SettingRow::new("size", "Text size", Input::new(&self.input).accessibility_label("Text size").invalid(true)).error(Some("Use a number from 10 to 24."))),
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
    row: Entity<InlineEditRow>,
    field: Entity<InputState>,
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
        Self { overlays, form: None, row, field: cx.new(|cx| InputState::new(window, cx)), submitted: Rc::default(), saved, _saved }
    }

    fn open_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.form = Some(self.overlays.update(cx, |o, cx| o.open(OverlayKind::Modal, window, cx)));
        cx.notify();
    }

    fn form_is_open(&self, cx: &App) -> bool {
        self.overlays.read(cx).is_open(self.form.unwrap())
    }
}

impl Render for FormPage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let submitted = self.submitted.clone();
        div().relative().size_full().children(self.form.map(|id| {
            FormModal::new(&self.overlays, id, "Job").on_submit(move |_, _| submitted.set(submitted.get() + 1)).child(self.row.clone()).child(Input::new(&self.field).accessibility_label("Folder"))
        }))
    }
}

#[test]
fn escape_leaves_the_inline_edit_then_the_form() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.row.update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x y");
    assert_eq!(h.update(|p, _, cx| p.row.read(cx).input().read(cx).value().to_string()), "oldxy", "typing did not reach the row");

    h.keys("escape");
    assert_eq!(h.update(|p, _, cx| (p.row.read(cx).is_editing(), p.row.read(cx).value().to_string(), p.form_is_open(cx))), (false, "old".into(), true));
    h.keys("escape");
    assert!(!h.update(|p, _, cx| p.form_is_open(cx)));
    assert!(h.update(|p, _, _| p.saved.borrow().is_empty() && p.submitted.get() == 0));
}

#[test]
fn enter_saves_the_inline_edit_and_not_the_form_around_it() {
    let mut h = Harness::open(FormPage::new);
    h.update(FormPage::open_form);
    h.update(|p, window, cx| p.row.update(cx, |row, cx| row.edit(window, cx)));
    h.keys("x enter");
    assert_eq!(h.update(|p, _, cx| (p.saved.borrow().clone(), p.submitted.get(), p.row.read(cx).is_editing(), p.form_is_open(cx))), (vec!["oldx".to_string()], 0, false, true));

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

#[test]
fn the_palette_runs_what_is_typed_or_stepped_to() {
    let mut h = Harness::open(|window, cx| {
        let overlays = cx.new(Overlays::new);
        let palette = cx.new(|cx| CommandPalette::new(ACTIONS.iter().map(Into::into).collect(), &overlays, window, cx));
        let ran = Rc::new(RefCell::new(Vec::new()));
        let log = ran.clone();
        let _ran = cx.subscribe(&palette, move |_, _, PaletteEvent::Run(id): &PaletteEvent, _| log.borrow_mut().push(id.to_string()));
        PalettePage { palette, ran, _ran }
    });
    let open = |h: &mut Harness<PalettePage>| h.update(|p, window, cx| p.palette.update(cx, |p, cx| p.open(window, cx)));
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

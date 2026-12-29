//! The columns of the shipped layout: how wide each is, the lines between them, and their edges dragged.

use deckhand_kit::KitThemeExt as _;
use gpui_kit::{Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput, point};

use super::*;

/// With a panel of the user's in each column: what is theirs is marked, so it can be measured.
fn columns(views: Value) -> Rig {
    let fill = panel("", "ui.Panel.new()");
    let mut rig = Rig::new(&[], &[in_slot("a", "sidebar", &fill), in_slot("b", "ide", &fill), in_slot("c", "work", &fill), in_slot("d", "inspector", &fill)].concat());
    assert_eq!(rig.problems(), json!({}));
    rig.full(views);
    rig
}

fn desk(left_open: bool, right_open: bool, left: u32, right: u32) -> Value {
    json!({ "desk": { "left_open": left_open, "right_open": right_open, "left_width": left, "right_width": right }, "sessions": { "current": 1 } })
}

impl Rig {
    /// Where each column on screen begins and ends.
    fn spans(&mut self) -> Vec<(f32, f32)> {
        self.settle();
        self.update(|shell, _, _| shell.origin_labels()).into_iter().map(|(_, b)| (b.left().into(), b.right().into())).collect()
    }

    fn mouse(&mut self, event: PlatformInput) {
        self.cx.update_window(self.window, |_, window, cx| window.dispatch_event(event, cx)).unwrap();
        self.settle();
    }

    fn point_at(&mut self, x: f32, held: bool) {
        self.mouse(PlatformInput::MouseMove(MouseMoveEvent { position: point(px(x), px(300.)), pressed_button: held.then_some(MouseButton::Left), modifiers: Modifiers::none() }));
    }

    fn grab(&mut self, x: f32, click_count: usize) {
        self.point_at(x, false);
        self.mouse(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: point(px(x), px(300.)), modifiers: Modifiers::none(), click_count, first_mouse: false }));
    }

    /// Takes hold of the edge there and drags it to `to`.
    fn drag(&mut self, from: f32, to: f32) {
        self.grab(from, 1);
        self.point_at((from + to) / 2., true); // far enough for it to be a drag
        self.point_at(to, true);
    }

    fn drop_at(&mut self, x: f32) {
        self.mouse(PlatformInput::MouseUp(MouseUpEvent { button: MouseButton::Left, position: point(px(x), px(300.)), modifiers: Modifiers::none(), click_count: 1 }));
    }
}

#[test]
fn a_line_is_between_the_columns_that_are_there() {
    let mut rig = columns(desk(true, true, 280, 320));
    assert_eq!(rig.spans(), [(0., 280.), (281., 879.), (880., 1200.)]);
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("ide_open".into(), true.into())]), cx));
    rig.delta(2, desk(true, true, 200, 240));
    assert_eq!(rig.spans(), [(0., 200.), (201., 501.), (502., 959.), (960., 1200.)]);
    rig.delta(3, desk(false, false, 200, 240));
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("ide_open".into(), false.into())]), cx));
    assert_eq!(rig.spans(), [(0., 48.), (49., 1200.)], "a closed sidebar is still there, narrow, and a closed inspector is not");
}

#[test]
fn the_traffic_lights_keep_the_corner_only_while_present() {
    let fill = panel("", "ui.Panel.new()");
    let work = in_slot("work", "work", &fill);
    let mut rig = Rig::new(&[in_slot("sidebar", "sidebar", &fill), work.clone(), in_slot("ide", "ide", &fill), in_slot("overlays", "overlays", &panel("", "div().hidden()"))].concat(), &work);
    rig.full(desk(false, false, 280, 320));
    let corner = |rig: &mut Rig| rig.update(|shell, _, _| shell.origin_labels()[0].1.origin);
    assert_eq!(corner(&mut rig), point(px(49.), px(0.)));
    rig.update(Shell::integrate_titlebar);
    let room = corner(&mut rig);
    let lights = Some(json!(f32::from(deckhand_kit::TRAFFIC_LIGHTS_WIDTH)));
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), lights);
    assert_eq!(room, point(px(49.), px(0.)), "the title spans the rail without widening it or adding a row");
    rig.update(|_, window, _| window.toggle_fullscreen());
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), None);
    assert_eq!(corner(&mut rig), point(px(49.), px(0.)));
    rig.update(|_, window, _| window.toggle_fullscreen());
    assert_eq!(corner(&mut rig), room);
    rig.delta(2, desk(true, false, 200, 320));
    assert_eq!(corner(&mut rig), point(px(201.), px(0.)), "the title does not widen the expanded Bridge");
    assert_eq!(rig.update(|shell, _, _| shell.ui("title_inset")), Some(json!(3)));
    rig.edit(&[("panels/ide/main.js", &fill), ("panels/ide/panel.json", r#"{"slot":"inspector"}"#)]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), None, "a moved IDE no longer protects the corner");
    rig.edit(&[("panels/ide/main.js", ""), ("panels/ide/panel.json", "")]);
    rig.edit(&[("panels/sidebar/main.js", &panel("", "div().size_full()"))]);
    let labels = rig.update(|shell, _, _| shell.origin_labels());
    assert_eq!(labels.len(), 2, "the override keeps its provenance");
    assert!(labels.iter().all(|(_, bounds)| bounds.top() >= px(36.)), "an arbitrary override needs its own inset");
    rig.edit(&[("panels/sidebar/main.js", &fill), ("panels/sidebar/panel.json", "{")]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), None, "the old override is still mounted after a bad save");
    rig.edit(&[("panels/sidebar/panel.json", "")]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), lights, "a matching entry can share the header again");
    rig.edit(&[("panels/work/main.js", &panel("", "div().size_full()"))]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), None, "the neighbouring header must also understand the title");
    rig.edit(&[("panels/work/main.js", &fill)]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), lights);
    rig.edit(&[("panels/extra/main.js", &fill), ("panels/extra/panel.json", r#"{"slot":"overlays"}"#)]);
    assert_eq!(rig.update(|shell, _, _| shell.ui("traffic_lights")), None, "a custom layer can also cover the corner");
}

/// The shell takes the unclaimed part of the title row, not the controls drawn above it.
#[test]
fn titlebar_presses_belong_to_controls_before_the_window() {
    let bar = panel(
        "",
        r#"ui.HeaderBar.new().h(44)
        .child(ui.IconButton.new('action','plus','Add').on_click(() => command({ type: 'add' })))
        .child(ui.IconButton.new('unavailable','plus','Unavailable').disabled(true))
        .child(ui.Text.new('Title'))
        .child(ui.Row.new().w(48).h(40).on_click(() => command({ type: 'show' })))"#,
    );
    let mut rig = Rig::new(
        &[
            in_slot("sidebar", "sidebar", &bar),
            in_slot("work", "work", &bar),
            in_slot("ide", "ide", &bar),
            in_slot("inspector", "inspector", &bar),
            in_slot("overlays", "overlays", &panel("", "div().hidden()")),
        ]
        .concat(),
        &[],
    );
    rig.full(desk(true, true, 280, 320));
    rig.update(Shell::integrate_titlebar);
    let press = |rig: &mut Rig, x, y, click_count| {
        let position = point(px(x), px(y));
        rig.mouse(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: None, modifiers: Modifiers::none() }));
        let down = MouseDownEvent { position, button: MouseButton::Left, click_count, modifiers: Modifiers::none(), first_mouse: false };
        let result = rig.cx.update_window(rig.window, |_, window, cx| window.dispatch_event(PlatformInput::MouseDown(down), cx)).unwrap();
        rig.mouse(PlatformInput::MouseUp(MouseUpEvent { position, button: MouseButton::Left, click_count, modifiers: Modifiers::none() }));
        !result.propagate
    };
    for x in [150., 690., 1110.] {
        assert!(press(&mut rig, x, 20., 2), "unclaimed header at {x}");
        assert!(!press(&mut rig, x, 50., 2), "below the header at {x}");
    }
    // A disabled button consumes the press itself. Neither kind may start a move
    // (the headless platform rejects start_window_move).
    for x in [295., 323., 382., 894., 922.] {
        press(&mut rig, x, 20., 1);
    }
    assert_eq!(rig.sent(), [json!({"type":"add"}), json!({"type":"show"}), json!({"type":"add"})]);
    assert!(press(&mut rig, 278., 20., 2), "the title spans the gap above the divider");
    assert!(!press(&mut rig, 278., 60., 2), "the divider still takes its own double click");
    rig.update(|_, window, _| window.toggle_fullscreen());
    assert!(!press(&mut rig, 690., 20., 2), "fullscreen has no draggable title row");
}

#[test]
fn a_small_window_takes_from_the_columns_beside_the_work() {
    let mut rig = columns(desk(true, true, 480, 560));
    let spans = rig.spans();
    let [side, work, inspector] = spans[..] else { panic!("{spans:?}") };
    assert_eq!(work.1 - work.0, 360.);
    assert!(side.1 > 300. && inspector.1 - inspector.0 > side.1 && inspector.1 == 1200., "{spans:?}");
}

#[test]
fn an_edge_that_is_dragged_sets_the_columns_width_once() {
    let mut rig = columns(desk(true, true, 280, 320));
    rig.drag(278., 285.);
    for x in [290., 310., 350.] {
        rig.point_at(x, true);
        assert_eq!(rig.spans()[0], (0., x));
    }
    assert_eq!(rig.sent(), [] as [Value; 0], "while it is dragged the core hears nothing");
    rig.drop_at(350.);
    assert_eq!(rig.sent(), [json!({ "type": "set_layout", "left_width": 350.0 })]);
    assert_eq!(rig.spans()[0], (0., 350.), "until the core says so");
    rig.delta(2, desk(true, true, 350, 320));
    rig.delta(3, desk(true, true, 200, 320));
    assert_eq!(rig.spans()[0], (0., 200.), "and no longer than that");

    // the other way round on the right, and never past the bounds; let go over another column
    rig.drag(881., 700.);
    assert_eq!(rig.spans()[2], (700., 1200.));
    rig.point_at(100., true);
    rig.drop_at(100.);
    rig.drop_at(100.); // (a click of its own)
    assert_eq!(rig.sent()[1..], [json!({ "type": "set_layout", "right_width": 560.0 })]);
    rig.point_at(900., false);
    assert_eq!(rig.spans()[2], (640., 1200.), "nothing follows the pointer now");
}

#[test]
fn an_edge_clicked_twice_is_where_it_was_at_first() {
    let mut rig = columns(desk(true, true, 300, 400));
    for (rev, x, width, then) in
        [(2, 299., json!({ "type": "set_layout", "left_width": 280.0 }), desk(true, true, 280, 400)), (3, 801., json!({ "type": "set_layout", "right_width": 320.0 }), desk(true, true, 280, 320))]
    {
        rig.grab(x, 1);
        rig.drop_at(x);
        assert_eq!(rig.sent().len(), 0);
        rig.grab(x, 2);
        rig.drop_at(x);
        assert_eq!(rig.sent(), [width]);
        rig.host.sent.borrow_mut().clear();
        rig.delta(rev, then);
    }
    assert_eq!(rig.spans(), [(0., 280.), (281., 879.), (880., 1200.)]);
}

/// The work's panels are over each other in its own column, by their order and then their names.
#[test]
fn a_page_over_the_work_leaves_the_sidebar() {
    // (a page of the window's own keeps the mouse from what is under it in the same way)
    let fill = panel("this.by = props.panel;", "div().size_full().on_mouse_down('left', (_, cx) => { command({ type: 'pressed', by: this.by }); cx.stop_propagation(); })");
    let mut files = [in_slot("side", "sidebar", &fill), in_slot("a_page", "work", &fill), in_slot("z_work", "work", &fill)].concat();
    files[2].1 = json!({ "slot": "work", "order": 40 }).to_string();
    let mut rig = Rig::new(&[], &files);
    assert_eq!(rig.problems(), json!({}));
    rig.full(desk(true, false, 280, 320));
    // (by the panels' names)
    assert_eq!(rig.spans(), [(281., 1200.), (0., 280.), (281., 1200.)]);
    let tall: Vec<f32> = rig.update(|shell, _, _| shell.origin_labels()).into_iter().map(|(_, b)| b.size.height.into()).collect();
    assert_eq!(tall, [800.; 3], "each has all of the column");
    for x in [600., 100.] {
        rig.press(x, 400.);
    }
    let by: Vec<Value> = rig.sent().iter().map(|sent| sent["by"].clone()).collect();
    assert_eq!(by, ["a_page", "side"], "the last in the order is on top, and the sidebar is beside it");
}

#[test]
fn the_inspector_is_there_only_with_something_to_inspect() {
    let mut rig = columns(desk(true, true, 280, 320));
    let nav = |left: &str, widget: &str, target: &str| json!({ "left_tab": left, "focus_widget": widget, "focus_target": target });
    let mut rev = 1;
    let mut shown = |views: Value, ui: Value| {
        // everything the last one had goes first
        let mut all = json!({ "navigation": nav("sessions", "", ""), "sessions": { "current": 0 }, "atlas": { "open": false }, "files": {}, "desk": { "left_open": true, "right_open": true } });
        all.as_object_mut().unwrap().extend(views.as_object().unwrap().clone());
        let mut slice = json!({ "jobs_open": null, "mods_open": null, "atlas_open": null, "settings_open": null });
        slice.as_object_mut().unwrap().extend(ui.as_object().unwrap().clone());
        rev += 1;
        rig.delta(rev, all);
        rig.update(|shell, _, cx| shell.set_ui(serde_json::from_value(slice).unwrap(), cx));
        assert_eq!(rig.sent(), [] as [Value; 0], "it is the user's to close");
        let spans = rig.spans();
        // without it there is no line for it either
        assert!(spans.len() == 3 || spans[1..] == [(281., 1200.)], "{spans:?}");
        spans.len() == 3
    };
    let session = json!({ "current": 3 });
    for (views, ui) in [
        (json!({ "sessions": session }), json!({})),
        (json!({ "sessions": session }), json!({ "settings_open": true })),
        (json!({ "sessions": session, "navigation": nav("sessions", "fleet", "") }), json!({})),
        (json!({ "sessions": session, "navigation": nav("sessions", "atlas", "chat"), "atlas": { "open": true } }), json!({})),
        (json!({ "files": { "workspace": "/p" } }), json!({})),
        (json!({ "desk": { "left_open": true, "right_open": true, "workspace": "p" } }), json!({})),
        (json!({ "atlas": { "open": true } }), json!({})),
    ] {
        assert!(shown(views.clone(), ui.clone()), "{views} {ui}");
    }
    for (views, ui) in [
        (json!({}), json!({})),
        (json!({}), json!({ "inspector_shown": true })), // no script's to say
        (json!({ "sessions": session, "desk": { "left_open": true, "right_open": false } }), json!({})),
        (json!({ "sessions": session, "navigation": nav("jobs", "", "") }), json!({})),
        (json!({ "sessions": session, "navigation": nav("all_jobs", "", "") }), json!({})),
        (json!({ "sessions": session, "navigation": nav("mods", "", "") }), json!({})),
        (json!({ "sessions": session, "navigation": nav("services", "", "") }), json!({})),
        (json!({ "sessions": session, "navigation": nav("sessions", "atlas", "memory") }), json!({})),
        (json!({ "atlas": { "open": true } }), json!({ "atlas_open": true })),
        (json!({ "sessions": session }), json!({ "jobs_open": true })),
        (json!({ "sessions": session }), json!({ "mods_open": true })),
        (json!({ "sessions": session }), json!({ "atlas_open": true })),
    ] {
        assert!(!shown(views.clone(), ui.clone()), "{views} {ui}");
    }
    assert!(shown(json!({ "sessions": session }), json!({})), "it comes back by itself");
}

/// The files' width is the window's own; a closed sidebar has no edge to drag.
#[test]
fn only_a_column_that_is_open_has_an_edge() {
    let mut rig = columns(desk(false, false, 280, 320));
    rig.update(|shell, _, cx| shell.set_ui(Map::from_iter([("ide_open".into(), true.into())]), cx));
    assert_eq!(rig.spans()[1], (49., 349.));
    rig.drag(46., 200.);
    rig.drop_at(200.);
    assert_eq!(rig.spans()[0], (0., 48.));
    rig.drag(347., 449.);
    rig.drop_at(449.);
    assert_eq!(rig.spans()[1], (49., 449.));
    assert_eq!((rig.update(|shell, _, _| shell.state())["ui"]["ide_width"].as_f64(), rig.sent().len()), (Some(400.), 0));
}

/// A hot-reloaded panel keeps its provenance, but must not bring back a second line at Work.
#[cfg(target_os = "macos")]
#[test]
fn one_ground_continues_through_the_grips_and_work_corners() {
    let cx = HeadlessAppContext::with_platform(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    let side = panel("", "ui.Panel.new().frame('sidebar')");
    let work = panel("", "ui.Stack.new().size_full().spacing('none').child(div().h(45).flex_none().child(text(renders))).child(ui.Panel.new().frame('work').flex_1())");
    let panels = [
        in_slot("sidebar", "sidebar", &side),
        in_slot("inspector", "inspector", &side),
        in_slot("ide", "ide", &side),
        in_slot("work", "work", &work),
        in_slot("overlays", "overlays", &panel("", "div().hidden()")),
    ]
    .concat();
    let mut rig = Rig::on(cx, &panels, &in_slot("sidebar", "sidebar", &side), Watch::Nothing);
    rig.full(desk(true, true, 280, 320));
    rig.update(Shell::integrate_titlebar);
    let sample = |rig: &mut Rig| {
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() / 1200;
        let at = |x: u32, y: u32| image.get_pixel(x * scale, y * scale).0;
        // The GPU dithers the gradient by one channel step.
        let continuous = |x, y| assert!((0..3).all(|i| at(x, y)[i].abs_diff(at(270, y)[i]) <= 1), "seam at {x},{y}: {:?} vs {:?}", at(x, y), at(270, y));
        for y in [44, 45, 90] {
            for x in [280, 879, 890] {
                continuous(x, y);
            }
        }
        for x in [281, 878] {
            continuous(x, 45);
        }
        [at(270, 45), at(400, 90)]
    };
    let half_cycle = std::time::Duration::from_secs(5);
    rig.update(|_, window, cx| window.simulate_activation(true, cx));
    let renders = rig.tree("work");
    let still = sample(&mut rig);
    rig.cx.advance_clock(half_cycle);
    rig.settle();
    let lit = sample(&mut rig);
    assert_ne!(still[0], lit[0], "the wash breathes");
    assert_eq!(still[1], lit[1], "never over Work");
    assert_eq!(rig.tree("work"), renders, "the wash does not re-run the panel script");
    rig.cx.advance_clock(half_cycle);
    rig.settle();
    assert_eq!(sample(&mut rig), still, "one full breath takes ten seconds");
    rig.update(|_, window, cx| window.simulate_activation(false, cx));
    rig.cx.advance_clock(half_cycle);
    rig.settle();
    assert_eq!(sample(&mut rig), still, "inactive windows stay still");
    rig.update(|_, window, cx| window.simulate_activation(true, cx));
    assert_eq!(sample(&mut rig), lit, "rejoin the shared phase");
    rig.cx.simulate_window_visibility_change(rig.window, gpui_kit::WindowVisibility::Hidden);
    let hidden = sample(&mut rig);
    rig.cx.advance_clock(half_cycle);
    rig.settle();
    assert_eq!(sample(&mut rig), hidden);
    rig.cx.simulate_window_visibility_change(rig.window, gpui_kit::WindowVisibility::Visible);
    rig.delta(2, json!({"settings":{"reduce_motion":true}}));
    let reduced = sample(&mut rig);
    rig.cx.advance_clock(half_cycle);
    rig.settle();
    assert_eq!(sample(&mut rig), reduced);
}

/// A divider reserves one point even above the resize grip. It must not cut a dark
/// slit in the Atlas header, or leave its tint behind when the session changes.
#[cfg(target_os = "macos")]
#[test]
fn atlas_light_crosses_the_two_header_seams() {
    let cx = HeadlessAppContext::with_platform(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    let fill = panel("", "div().size_full()");
    let panels = ["sidebar", "work", "ide", "inspector", "overlays"].map(|name| in_slot(name, name, &fill)).concat();
    let mut rig = Rig::on(cx, &panels, &[], Watch::Nothing);
    let mut views = desk(true, true, 280, 320);
    views["settings"] = json!({"theme":"ghostty", "appearance":"dark"});
    rig.full(views);
    rig.update(Shell::integrate_titlebar);
    let sample = |rig: &mut Rig| {
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() as f32 / 1200.;
        let at = |x: f32, y: f32| image.get_pixel((x * scale) as u32, (y * scale) as u32).0;
        [(281., 1.), (879., -1.)].map(|(x, dir)| [at(x - dir * 0.5, 42.), at(x + dir * 0.5, 90.), at(x + dir, 46.), at(x + dir * 4., 49.)])
    };
    let plain = sample(&mut rig);
    let home = |open| json!({"desk":{"home_open":open,"left_open":true,"right_open":true,"left_width":280,"right_width":320}});
    rig.delta(2, home(true));
    let atlas = sample(&mut rig);
    for (normal, lit) in plain.into_iter().zip(atlas) {
        assert!(lit[0][1] > normal[0][1] + 20, "no light at the join: {normal:?} -> {lit:?}");
        assert_eq!(normal[1], lit[1], "the pane outline below the header is unchanged");
        assert!(lit[2][1] > normal[2][1] + 15, "dark notch outside the rounded corner: {normal:?} -> {lit:?}");
        assert_eq!(normal[3], lit[3], "no glow inside the curved edge");
    }
    rig.delta(3, home(false));
    assert_eq!(sample(&mut rig), plain);

    // A custom column can put content anywhere, with or without the integrated titlebar.
    let header = |rig: &mut Rig| {
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() / 1200;
        (0..110 * scale).map(|y| image.get_pixel(400 * scale, y).0).collect::<Vec<_>>()
    };
    for (i, name) in ["inspector", "work"].into_iter().enumerate() {
        let path = format!("panels/{name}/main.js");
        rig.edit(&[(&path, &panel("", "ui.Panel.new().size_full()"))]);
        let custom = header(&mut rig);
        rig.delta(4 + i as u64 * 2, home(true));
        assert_eq!(header(&mut rig), custom, "glow over custom {name}");
        rig.edit(&[(&path, "")]);
        assert_eq!(sample(&mut rig), atlas, "restoring {name} restores the glow");
        rig.delta(5 + i as u64 * 2, home(false));
    }
}

/// What an edge looks like, in each look.
#[cfg(target_os = "macos")]
#[test]
fn the_line_is_the_looks_faint_one() {
    let cx = HeadlessAppContext::with_platform(Arc::new(NoopTextSystem::new()), Arc::new(DeckhandAssets), gpui_kit::platform::current_headless_renderer);
    let (fill, wide) = (panel("", "ui.Panel.new()"), panel("", "ui.Panel.new().child(div().absolute().top(0).bottom(0).left(-200).w(2000).bg('#ff0000'))"));
    let mut rig = Rig::on(cx, &[in_slot("a", "sidebar", &fill), in_slot("c", "work", &wide)].concat(), &[], Watch::Nothing);
    for (rev, theme) in ["standard", "deckhand", "ghostty", "warm"].into_iter().enumerate() {
        let mut views = desk(true, false, 280, 320);
        views["settings"] = json!({ "theme": theme, "appearance": "dark" });
        if rev == 0 {
            rig.full(views)
        } else {
            rig.delta(rev as u64 + 1, views)
        }
        rig.settle();
        let image = rig.cx.capture_screenshot(rig.window).unwrap();
        let scale = image.width() as f32 / 1200.;
        let at = |x: f32| image.get_pixel((x * scale) as u32, (300. * scale) as u32).0;
        let [r, g, b, _] = rig.cx.update(|cx| cx.kit().palette().border.subtle).0;
        assert!((0..3).all(|i| at(280.5)[i].abs_diff([r, g, b][i]) <= 2), "{theme}: {:?}", at(280.5));
        assert_eq!(at(290.)[..3], [255, 0, 0], "{theme}: {}", rig.problems());
        let panel = rig.cx.update(|cx| cx.kit().palette().bg.panel).0;
        assert!((0..3).all(|i| at(270.)[i].abs_diff(panel[i]) <= 2), "{theme}: what is too wide for its column stays in it");
    }
}

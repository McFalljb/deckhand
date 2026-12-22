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
    json!({ "desk": { "left_open": left_open, "right_open": right_open, "left_width": left, "right_width": right } })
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

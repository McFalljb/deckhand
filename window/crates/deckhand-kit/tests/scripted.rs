//! What a scene's script finds of the kit. In a process of its own: that one plays is said once, for good.

use std::sync::Arc;

use deckhand_kit::{Badge, Tone, TreeRow, read, seen, show_scripts};
use gpui_kit::base::test_support;
use gpui_kit::{Context, HeadlessAppContext, IntoElement, NoopTextSystem, ParentElement as _, Render, Window, component::IconName, div, prelude::*, test::TestQueryExt as _};

struct Page;

impl Render for Page {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(Badge::new("waiting").tone(Tone::Warning)).child(read("a line")).child(seen(div().id("mine").aria_label("Mine"))).child(TreeRow::new("file", "a.txt", IconName::File))
    }
}

/// While none plays nothing is noted, for it to cost nothing; then ids, labels and texts are there.
#[test]
fn nothing_is_noted_until_a_script_plays() {
    let mut cx = HeadlessAppContext::new(Arc::new(NoopTextSystem::new()));
    cx.update(|cx| {
        gpui_kit::init(cx);
        deckhand_kit::init(cx);
    });
    let window = cx.open_window(gpui_kit::size(gpui_kit::px(400.), gpui_kit::px(300.)), |_, cx| cx.new(|_| Page)).unwrap();
    let mut noted = || {
        cx.update_window(window.into(), |_, window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
            let texts: Vec<_> = test_support::texts(window).iter().map(|text| text.text().to_string()).collect();
            let mut elements: Vec<_> = window.elements().iter().filter_map(|e| Some((e.path().last()?.to_string(), e.label()?.to_string()))).collect();
            elements.sort();
            (texts, elements)
        })
        .unwrap()
    };
    assert_eq!(noted(), (vec![], vec![]));
    show_scripts();
    let (texts, elements) = noted();
    assert_eq!(texts, ["waiting", "a line"]);
    assert_eq!(elements, [("file".to_string(), "a.txt".to_string()), ("mine".to_string(), "Mine".to_string())]);
}

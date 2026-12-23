//! A tree of files: its rows, and the box that has the keyboard for all of them.
//!
//! The rows are drawn by whoever has the files, a page of them at a time. [`TreeList`] is around them:
//! one place for the focus, so it stays while the rows come and go, and the keys that are the tree's
//! while it is there.

use std::{cell::Cell, ops::Range, rc::Rc};

use gpui_kit::{
    Action, AnyElement, App, Bounds, Div, ElementId, FocusHandle, IntoElement, KeyContext, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, OperatingSystem, ParentElement, Pixels, Point,
    RenderOnce, Role, ScrollHandle, SharedString, Stateful, Styled, Window, actions, canvas,
    component::{Icon, IconName, Sizable as _, h_flex, input, scroll::ScrollableElement as _, spinner::Spinner, v_flex},
    div, point,
    prelude::*,
    px,
};

use crate::{
    primitives::{ControlSize, IconButton, seen},
    theme::{Color, KitThemeExt as _},
};

actions!(
    deckhand_kit,
    [
        /// The keyboard goes from a list back to the work: the window gives it to the tab on screen.
        LeaveList
    ]
);

/// The key context of a [`TreeList`]; its `keys` are the shortcuts it takes.
const CONTEXT: &str = "DeckhandTree";
/// How far a level is moved in, the width of a chevron.
const LEVEL: f32 = 12.;

/// A key that [`TreeList::keys`] names, as it is written there.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = deckhand_kit, no_json, no_register)]
struct TreeKey(SharedString);

pub(crate) fn same_key(written: &str, stroke: &Keystroke) -> bool {
    let (here, os) = if cfg!(target_os = "macos") { (written.to_string(), OperatingSystem::Mac) } else { (written.replace("cmd-", "ctrl-"), OperatingSystem::Linux) };
    Keystroke::parse_with_os(&here, os).is_ok_and(|key| key.modifiers == stroke.modifiers && key.key == stroke.key)
}

/// The window's menus bind their shortcuts to no context, which the keymap puts before any binding of a
/// context: what is a tree's while it has the keyboard is taken before the keymap is asked. (Not what is
/// typed in a field in it: that is the last context then.)
pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        let Some(keys) = event.context_stack.last().filter(|context| context.contains(CONTEXT)).and_then(|context| context.get("keys")) else { return };
        if window.has_active_prompt() {
            return;
        }
        if let Some(key) = keys.split_whitespace().find(|key| same_key(key, &event.keystroke)) {
            window.dispatch_action(Box::new(TreeKey(key.to_string().into())), cx);
            cx.stop_propagation();
        }
    })
    .detach();
}

/// Whether a list, not the work, has the keyboard.
pub fn list_has_focus(window: &Window) -> bool {
    window.context_stack().iter().any(|context| context.contains(CONTEXT))
}

/// A key as it is written (`shift-up`), and what it types, if anything.
type KeyHandler = Rc<dyn Fn(&str, &str, &mut Window, &mut App)>;
type PlaceHandler = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;
type Dress = Box<dyn FnOnce(Stateful<Div>) -> Stateful<Div>>;

/// Where a tree is scrolled to. Keep it as long as the tree.
#[derive(Clone, Default)]
pub struct TreeScroll {
    handle: ScrollHandle,
    bounds: Rc<Cell<Bounds<Pixels>>>,
    reveal: Rc<Cell<Option<usize>>>,
}

impl TreeScroll {
    /// Whether a place in the window is under the last of `count` rows, on none of them.
    pub fn is_under_rows(&self, at: Point<Pixels>, count: usize) -> bool {
        f32::from(at.y - self.bounds.get().top() - self.handle.offset().y) >= count as f32 * f32::from(ControlSize::Sm.height())
    }

    /// Brings the row at `index` into view at the next draw: no further than it takes, or to the middle
    /// when it is far.
    pub fn reveal(&self, index: usize) {
        self.reveal.set(Some(index));
    }

    /// How far down it is scrolled.
    pub fn offset(&self) -> Pixels {
        -self.handle.offset().y
    }

    /// The box, in the window, as it was last drawn.
    pub fn bounds(&self) -> Bounds<Pixels> {
        self.bounds.get()
    }
}

/// The offset that has the row at `index` in view, of a list scrolled down by `offset`.
fn revealed(index: usize, offset: f32, room: f32, row: f32) -> f32 {
    let (top, bottom) = (index as f32 * row, (index + 1) as f32 * row);
    if top >= offset && bottom <= offset + room {
        offset
    } else if top < offset - room || bottom > offset + 2. * room {
        top - (room - row) / 2.
    } else if top < offset {
        top
    } else {
        bottom - room
    }
}

/// The rows of `count` that are in view.
fn in_view(count: usize, offset: f32, room: f32, row: f32) -> Range<usize> {
    let end = (((offset + room) / row).ceil().max(0.) as usize).min(count);
    ((offset / row).max(0.) as usize).min(end)..end
}

type RangeHandler = Rc<dyn Fn(Range<usize>, &mut Window, &mut App)>;

/// The box around a tree's rows. It has the keyboard for them.
#[derive(IntoElement)]
pub struct TreeList {
    id: ElementId,
    focus: FocusHandle,
    label: SharedString,
    keys: SharedString,
    on_key: Option<KeyHandler>,
    on_menu: Option<PlaceHandler>,
    dress: Option<Dress>,
    scroll: TreeScroll,
    count: usize,
    first: usize,
    on_range: Option<RangeHandler>,
    children: Vec<AnyElement>,
}

impl TreeList {
    pub fn new(id: impl Into<ElementId>, focus: &FocusHandle, scroll: &TreeScroll, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            focus: focus.clone(),
            label: label.into(),
            keys: SharedString::default(),
            on_key: None,
            on_menu: None,
            dress: None,
            scroll: scroll.clone(),
            count: 0,
            first: 0,
            on_range: None,
            children: Vec::new(),
        }
    }

    /// How many rows there are; its children are those from `first` on.
    pub fn rows(mut self, count: usize, first: usize) -> Self {
        (self.count, self.first) = (count, first);
        self
    }

    /// The rows that are in view, when some of them are not among its children.
    pub fn on_range(mut self, handler: impl Fn(Range<usize>, &mut Window, &mut App) + 'static) -> Self {
        self.on_range = Some(Rc::new(handler));
        self
    }

    /// The shortcuts it takes from the window's own while it has the keyboard: `cmd-n cmd-backspace`.
    pub fn keys(mut self, keys: impl Into<SharedString>) -> Self {
        self.keys = keys.into();
        self
    }

    /// Every key while the list itself has the keyboard: those of [`Self::keys`], what is typed, and the
    /// Edit menu's items as their keys. In a field in the list only Escape comes here.
    pub fn on_key(mut self, handler: impl Fn(&str, &str, &mut Window, &mut App) + 'static) -> Self {
        self.on_key = Some(Rc::new(handler));
        self
    }

    /// The right button beside the rows.
    pub fn on_menu(mut self, handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// What its owner adds to the box: what may be dropped on it.
    pub fn dress(mut self, dress: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.dress = Some(Box::new(dress));
        self
    }
}

impl ParentElement for TreeList {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for TreeList {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let mut context = KeyContext::default();
        context.add(CONTEXT);
        context.set("keys", self.keys.clone());
        let mut this = div().id(self.id).size_full().min_h_0().track_focus(&self.focus).tab_index(0).key_context(context).role(Role::Tree).aria_label(self.label);
        if let Some(on_key) = self.on_key {
            /// An item of the Edit menu, which its key is too.
            fn item<A: Action>(this: Stateful<Div>, key: &'static str, focus: &FocusHandle, on_key: &KeyHandler) -> Stateful<Div> {
                let (focus, on_key) = (focus.clone(), on_key.clone());
                this.on_action(move |_: &A, window, cx| if focus.is_focused(window) { on_key(key, "", window, cx) } else { cx.propagate() })
            }
            let focus = &self.focus;
            this = item::<input::Copy>(this, "cmd-c", focus, &on_key);
            this = item::<input::Cut>(this, "cmd-x", focus, &on_key);
            this = item::<input::Paste>(this, "cmd-v", focus, &on_key);
            this = item::<input::SelectAll>(this, "cmd-a", focus, &on_key);
            this = item::<input::Undo>(this, "cmd-z", focus, &on_key);
            this = item::<input::Redo>(this, "shift-cmd-z", focus, &on_key);
            let (named, escaped, typed, own) = (on_key.clone(), on_key.clone(), on_key, focus.clone());
            this = this
                .on_action(move |key: &TreeKey, window, cx| named(&key.0, "", window, cx))
                // (a field's own Escape ends what is typed in it)
                .on_action(move |_: &input::Escape, window, cx| escaped("escape", "", window, cx))
                .on_key_down(move |event: &KeyDownEvent, window, cx| {
                    if own.is_focused(window) {
                        let stroke = &event.keystroke;
                        let plain = !(stroke.modifiers.platform || stroke.modifiers.control);
                        typed(&stroke.unparse(OperatingSystem::Mac), stroke.key_char.as_deref().filter(|_| plain).unwrap_or_default(), window, cx);
                    }
                });
        }
        if let Some(on_menu) = self.on_menu {
            this = this.on_mouse_down(MouseButton::Right, move |event: &MouseDownEvent, window, cx| on_menu(event.position, window, cx));
        }
        if let Some(dress) = self.dress {
            this = dress(this);
        }
        let row = f32::from(ControlSize::Sm.height());
        let (count, drawn, on_range, scroll) = (self.count, self.first..self.first + self.children.len(), self.on_range, self.scroll.clone());
        // before the rows are placed, so what is revealed is in this very draw
        let measured = canvas(
            move |bounds, window, cx| {
                scroll.bounds.set(bounds);
                let room = f32::from(bounds.size.height);
                if room <= 0. {
                    return;
                }
                let mut offset = -f32::from(scroll.handle.offset().y);
                if let Some(index) = scroll.reveal.take() {
                    offset = revealed(index, offset, room, row);
                }
                offset = offset.min(count as f32 * row - room).max(0.);
                scroll.handle.set_offset(point(px(0.), px(-offset)));
                let seen = in_view(count, offset, room, row);
                if let Some(on_range) = on_range.filter(|_| seen.start < drawn.start || seen.end > drawn.end) {
                    window.defer(cx, move |window, cx| on_range(seen, window, cx));
                }
            },
            |_, _, _, _| {},
        );
        let rows = v_flex().absolute().left_0().right_0().top(px(self.first as f32 * row)).children(self.children);
        this.relative()
            .child(measured.absolute().inset_0())
            .child(div().id("rows").size_full().overflow_y_scroll().track_scroll(&self.scroll.handle).child(div().relative().w_full().h(px(count as f32 * row)).child(rows)))
            .vertical_scrollbar(&self.scroll.handle)
    }
}

/// One file or folder of a tree, 24 px high: a chevron, its icon, its name, and git's word on it.
#[derive(IntoElement)]
pub struct TreeRow {
    id: ElementId,
    name: SharedString,
    /// None: a file.
    open: Option<bool>,
    depth: usize,
    icon: Icon,
    ink: Option<Color>,
    /// After the name, muted: where it is, how many are left.
    note: Option<SharedString>,
    /// Git's letter for it.
    letter: Option<SharedString>,
    /// Something in it changed.
    dot: bool,
    selected: bool,
    cursor: bool,
    faded: bool,
    busy: bool,
    field: Option<AnyElement>,
    on_menu: Option<PlaceHandler>,
    dress: Option<Dress>,
}

impl TreeRow {
    pub fn new(id: impl Into<ElementId>, name: impl Into<SharedString>, icon: impl Into<Icon>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            open: None,
            depth: 0,
            icon: icon.into(),
            ink: None,
            note: None,
            letter: None,
            dot: false,
            selected: false,
            cursor: false,
            faded: false,
            busy: false,
            field: None,
            on_menu: None,
            dress: None,
        }
    }

    /// It is a folder, open or not.
    pub fn folder(mut self, open: bool) -> Self {
        self.open = Some(open);
        self
    }

    pub fn depth(mut self, depth: usize) -> Self {
        self.depth = depth;
        self
    }

    /// The ink of its name and its letter: git's colour.
    pub fn ink(mut self, ink: Color) -> Self {
        self.ink = Some(ink);
        self
    }

    pub fn note(mut self, note: impl Into<SharedString>) -> Self {
        self.note = Some(note.into());
        self
    }

    pub fn letter(mut self, letter: impl Into<SharedString>) -> Self {
        self.letter = Some(letter.into());
        self
    }

    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    /// The keyboard is on it.
    pub fn cursor(mut self, cursor: bool) -> Self {
        self.cursor = cursor;
        self
    }

    /// Git ignores it, or it was cut.
    pub fn faded(mut self, faded: bool) -> Self {
        self.faded = faded;
        self
    }

    pub fn busy(mut self, busy: bool) -> Self {
        self.busy = busy;
        self
    }

    /// In the place of the name: where another is typed.
    pub fn field(mut self, field: AnyElement) -> Self {
        self.field = Some(field);
        self
    }

    /// The right button on it, or a click of its `⋯`.
    pub fn on_menu(mut self, handler: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu = Some(Rc::new(handler));
        self
    }

    /// What its owner adds to the row: a click, what is dragged from it and dropped on it.
    pub fn dress(mut self, dress: impl FnOnce(Stateful<Div>) -> Stateful<Div> + 'static) -> Self {
        self.dress = Some(Box::new(dress));
        self
    }
}

impl RenderOnce for TreeRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        const GROUP: &str = "tree-row";
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let (muted, primary) = (p.text.muted, p.text.primary);
        let ink = if self.faded { muted } else { self.ink.unwrap_or(primary) };
        let glyph = if self.faded {
            muted
        } else if self.open.is_some() {
            p.accent.text
        } else {
            p.text.secondary
        };
        let guide = p.border.subtle;
        let dot = self.ink.unwrap_or(muted);
        let small = move |text: SharedString| div().flex_none().text_size(px(t.xs)).text_color(ink.hsla()).child(text);

        let mut this = h_flex()
            .id(self.id.clone())
            .group(GROUP)
            .w_full()
            .h(ControlSize::Sm.height())
            .flex_none()
            .px(px(s.sm))
            .gap(px(s.xs))
            .rounded(cx.kit().radius_sm())
            .border_1()
            .border_color(if self.cursor { p.border.focus.hsla() } else { gpui_kit::transparent_black() })
            .role(Role::TreeItem)
            .aria_label(if self.open.is_some() { SharedString::from(format!("{}, folder", self.name)) } else { self.name.clone() })
            .aria_selected(self.selected)
            .when_some(self.open, |this, open| this.aria_expanded(open))
            .map(|this| if self.selected { this.bg(p.bg.selected.hsla()) } else { this.hover(|style| style.bg(p.bg.hover.hsla())) })
            .children((0..self.depth).map(|_| div().flex_none().w(px(LEVEL)).h_full().border_r_1().border_color(guide.hsla())))
            .child(div().flex_none().w(px(LEVEL)).children(self.open.map(|open| Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(muted.hsla()))))
            .child(self.icon.xsmall().text_color(glyph.hsla()));
        this = match self.field {
            Some(field) => this.child(div().flex_1().min_w_0().child(field)),
            None => this
                .child(div().min_w_0().truncate().text_size(px(t.sm)).text_color(ink.hsla()).child(self.name.clone()))
                .child(div().flex_1().min_w_0().truncate().text_size(px(t.xs)).text_color(muted.hsla()).children(self.note)),
        };
        if let Some(on_menu) = self.on_menu {
            let pressed = on_menu.clone();
            let more = IconButton::new("more", IconName::Ellipsis, SharedString::from(format!("Actions for {}", self.name))).size(ControlSize::Sm).on_click(move |event, window, cx| {
                cx.stop_propagation(); // the row under it opens the file
                on_menu(event.position(), window, cx);
            });
            // only where it is looked at: a column of them says nothing
            this = this.child(div().flex_none().when(!self.cursor, |this| this.invisible().group_hover(GROUP, |style| style.visible())).child(more)).on_mouse_down(
                MouseButton::Right,
                move |event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    pressed(event.position, window, cx);
                },
            );
        }
        this = this
            .when(self.dot, |this| this.child(div().flex_none().size(px(5.)).rounded_full().bg(dot.hsla())))
            .children(self.letter.map(small))
            .when(self.busy, |this| this.child(Spinner::new().xsmall()));
        match self.dress {
            Some(dress) => dress(this),
            None => this,
        }
        .map(seen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_the_same_however_its_modifiers_are_ordered() {
        let stroke = |keys: &'static str| Keystroke::parse(keys).unwrap();
        let [n, z, session] = if cfg!(target_os = "macos") { ["cmd-n", "cmd-shift-z", "cmd-shift-n"] } else { ["ctrl-n", "ctrl-shift-z", "ctrl-shift-n"] };
        assert!(same_key("cmd-n", &stroke(n)));
        assert!(same_key("shift-cmd-z", &stroke(z)));
        assert!(!same_key("cmd-n", &stroke(session)), "⇧⌘N stays the window's");
        assert!(!same_key("cmd-n", &stroke("n")));
    }

    #[test]
    fn a_row_is_brought_into_view_no_further_than_it_takes() {
        // ten rows of 24 in view, from the fifth on
        let to = |index| revealed(index, 120., 240., 24.);
        assert_eq!([to(5), to(14)], [120., 120.], "it is there");
        assert_eq!([to(4), to(15)], [96., 144.], "one beyond an edge");
        assert_eq!(to(9_000), 9_000. * 24. - 108., "a far one in the middle");
    }

    #[test]
    fn the_rows_in_view_are_no_more_than_there_are() {
        assert_eq!(in_view(10_000, 0., 240., 24.), 0..10);
        assert_eq!(in_view(10_000, 12., 240., 24.), 0..11);
        assert_eq!(in_view(3, 0., 240., 24.), 0..3);
        assert_eq!(in_view(0, 0., 240., 24.), 0..0);
    }
}

//! What a pane shows of a browser tab: the toolbar, the bars under it, the page's newest frame and
//! what is drawn over it. The user's input goes to the page from here; the rest are commands,
//! which go through the core like everyone's.

use std::ops::Range;

use deckhand_kit::{Button, ButtonVariant, ControlSize, IconButton, IconName, Input, KitThemeExt as _, Tone, Tooltip, read};
use deckhand_protocol::command::Command;
use deckhand_protocol::command::pages::{
    BrowserAnswerDialog, BrowserAnswerPermission, BrowserAnswerPopup, BrowserAnswerUpload, BrowserBack, BrowserDevtools, BrowserDownload, BrowserEdit, BrowserFind, BrowserFindClose, BrowserForward,
    BrowserNavigate, BrowserOpen, BrowserOpenOutside, BrowserReload, BrowserStop, BrowserStopAgent, BrowserTakeOver, BrowserZoom, DownloadAction, EditAction, Point as PagePoint, ZoomStep,
};
use deckhand_protocol::id::AskId;
use deckhand_protocol::text::{Line, Text, WebAddress};
use deckhand_protocol::view::PageAsks;
use deckhand_shown::tabs::Key;
use deckhand_surfaces::{SurfaceFit, SurfaceLayout};
use gpui_kit::base::TestTextExt as _;
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::prelude::*;
use gpui_kit::{
    Anchor, AnyElement, App, Bounds, ClipboardItem, Context, CursorStyle, DismissEvent, Div, ElementInputHandler, Entity, EntityInputHandler, FocusHandle, Focusable, Hitbox, HitboxBehavior,
    KeyBinding, KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent, MouseUpEvent, NoAction, Pixels, Point, ScrollDelta,
    ScrollEvent, SharedString, Subscription, UTF16Selection, Window, anchored, canvas, deferred, div, point, px,
};

use crate::page::{MenuAsk, NOT_BUILT_IN, Page, download_id};
use crate::polish::{Download, DownloadState, dialog_text, permission_phrase, zoom_factor, zoom_percent};
use crate::step::Step;
use crate::tabs::{BrowserTabs, BrowserTabsEvent};
use crate::text::{self, one_line, origin};

/// Where the page has the keyboard. The shell's own shortcuts work there; Tab stays the page's.
const PAGE_CONTEXT: &str = "BrowserPage";
/// A wheel's step, in the px Chromium scrolls by.
const WHEEL_STEP: f32 = 40.0;
/// Long requests and upload lists scroll rather than covering the whole page.
const BAR_CONTENT_HEIGHT: f32 = 160.0;
const PROMPT: usize = 2;
const ALERT: usize = 0;

// cef_context_menu_type_flags_t and cef_context_menu_edit_state_flags_t
const MENU_SELECTION: i32 = 1 << 4;
const MENU_EDITABLE: i32 = 1 << 5;
const CAN_CUT: i32 = 1 << 2;
const CAN_COPY: i32 = 1 << 3;
const CAN_PASTE: i32 = 1 << 4;

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys(["tab", "shift-tab"].map(|key| KeyBinding::new(key, NoAction {}, Some(PAGE_CONTEXT))));
}

struct Fields {
    address: Entity<InputState>,
    find: Entity<InputState>,
    prompt: Entity<InputState>,
    comment: Entity<InputState>,
    _events: [Subscription; 4],
    /// which of them has the keyboard, for the core
    _keys: [Subscription; 4],
}

pub struct BrowserView {
    key: Key,
    tabs: Entity<BrowserTabs>,
    focus: FocusHandle,
    fields: Option<Fields>,
    window_subscriptions: Vec<Subscription>,
    /// why the typed address was not opened
    address_error: String,
    /// what the find, prompt and comment fields were last set for
    find_shown: bool,
    /// what the page was last asked to find
    find_asked: String,
    prompt_shown: Option<String>,
    comment_shown: Option<String>,
    menu: Option<(Entity<PopupMenu>, Point<Pixels>, Subscription)>,
    /// what an input method is composing, and its selection (UTF-16)
    composing: Option<(String, Range<usize>)>,
    /// a scroll's part of a px, for the next one
    wheel_rest: (f32, f32),
    over_page: bool,
}

impl Focusable for BrowserView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl BrowserView {
    pub(crate) fn new(key: Key, tabs: Entity<BrowserTabs>, cx: &mut Context<Self>) -> Self {
        Self {
            key,
            tabs,
            focus: cx.focus_handle(),
            fields: None,
            window_subscriptions: Vec::new(),
            address_error: String::new(),
            find_shown: false,
            find_asked: String::new(),
            prompt_shown: None,
            comment_shown: None,
            menu: None,
            composing: None,
            wheel_rest: (0.0, 0.0),
            over_page: false,
        }
    }

    pub fn key(&self) -> Key {
        self.key
    }

    fn page<'a>(&self, cx: &'a App) -> Option<&'a Page> {
        self.tabs.read(cx).page(self.key)
    }

    /// Runs on the tab's page, without a turn: pointer moves come often and leave nothing to do.
    fn with<R>(&self, cx: &mut App, f: impl FnOnce(&mut Page, &mut Step) -> R) -> Option<R> {
        let key = self.key;
        self.tabs.update(cx, |tabs, cx| tabs.with(key, cx, f))
    }

    fn act<R>(&self, cx: &mut App, f: impl FnOnce(&mut Page, &mut Step) -> R) -> Option<R> {
        let key = self.key;
        self.tabs.update(cx, |tabs, cx| {
            let r = tabs.with(key, cx, f);
            tabs.turn(cx);
            r
        })
    }

    /// A command of the user's about this tab.
    fn command(&self, command: impl Into<Command>, cx: &mut App) {
        self.tabs.update(cx, |tabs, _| tabs.user_command(self.key, command.into()));
    }

    /// A button of a bar: a click right after the bars changed is not meant for it.
    fn bar_command(&self, command: Command, cx: &mut App) {
        let now = cx.background_executor().now();
        if self.page(cx).is_some_and(|p| p.bars_take_clicks(now)) {
            self.command(command, cx);
        }
    }

    // ---- fields ----

    fn fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.fields.is_some() {
            return;
        }
        let mut field = |placeholder: &'static str| cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        let (address, find, prompt, comment) = (field("Type a web address"), field("Find in page"), field("Answer"), field("What should the agent know about it?"));
        let _events = [
            cx.subscribe_in(&address, window, |view, field, event: &InputEvent, window, cx| match event {
                InputEvent::PressEnter { .. } => view.go(window, cx),
                InputEvent::Focus => field.update(cx, |f, cx| f.select_all(window, cx)),
                InputEvent::Blur => {
                    view.address_error.clear();
                    cx.notify();
                }
                InputEvent::Change => {}
            }),
            cx.subscribe_in(&find, window, |view, _, event: &InputEvent, _, cx| match event {
                InputEvent::PressEnter { shift, .. } => view.find_step(*shift, cx),
                InputEvent::Change => view.find_typed(cx),
                _ => {}
            }),
            cx.subscribe_in(&prompt, window, |view, _, event: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    view.answer_dialog(true, cx);
                }
            }),
            cx.subscribe_in(&comment, window, |view, _, event: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = event {
                    view.add_comment(window, cx);
                }
            }),
        ];
        // (so they are called in `view.focus`)
        let _keys = [(&address, "browser_url"), (&find, "browser_find"), (&prompt, "browser_prompt"), (&comment, "comment_new")].map(|(field, widget)| {
            cx.subscribe(field, move |view, _, event: &InputEvent, cx| {
                let (key, has) = (view.key, matches!(event, InputEvent::Focus));
                if has || matches!(event, InputEvent::Blur) {
                    view.tabs.update(cx, |tabs, _| tabs.typing(key, widget, has));
                }
            })
        });
        self.fields = Some(Fields { address, find, prompt, comment, _events, _keys });
    }

    /// The fields show what the tab has, while the user is not typing in them.
    fn sync_fields(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let (address, find, prompt, comment) = (fields.address.clone(), fields.find.clone(), fields.prompt.clone(), fields.comment.clone());
        let (shown, find_text, dialog, picked, focus_address, keys_here) = {
            let Some(page) = self.page(cx) else { return };
            let dialog = page.bars.dialog.as_ref().filter(|d| d.kind == PROMPT);
            (
                page.shown_address(),
                page.bars.find.as_ref().map(|f| f.text.clone()),
                dialog.map(|d| (format!("{d:?}"), d.default_text.clone())),
                page.overlay.draft.as_ref().map(|d| d.pick.head()),
                page.focus_address,
                page.visible && self.focus.is_focused(window),
            )
        };
        let set = |field: &Entity<InputState>, text: String, focus: bool, window: &mut Window, cx: &mut Context<Self>| {
            field.update(cx, |f, cx| {
                if f.value() != text {
                    f.set_value(text, window, cx);
                }
                if focus {
                    f.focus(window, cx);
                    f.select_all(window, cx);
                }
            });
        };
        if focus_address && keys_here {
            // (once the page has the keyboard: the window gives it to a new tab after this has drawn it)
            self.with(cx, |page, _| page.focus_address = false);
            set(&address, shown, true, window, cx);
        } else if !address.focus_handle(cx).is_focused(window) {
            set(&address, shown, false, window, cx);
        }
        if self.find_shown != find_text.is_some() {
            self.find_shown = find_text.is_some();
            match find_text {
                Some(text) => {
                    self.find_asked.clone_from(&text);
                    set(&find, text, keys_here, window, cx);
                }
                None if find.focus_handle(cx).is_focused(window) => window.focus(&self.focus, cx),
                None => {}
            }
        }
        let asks = dialog.as_ref().map(|(id, _)| id.clone());
        if self.prompt_shown != asks {
            self.prompt_shown = asks;
            // what was typed for another prompt is never this one's
            set(&prompt, dialog.map(|(_, text)| text).unwrap_or_default(), self.prompt_shown.is_some() && keys_here, window, cx);
            if self.prompt_shown.is_none() && prompt.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
        if self.comment_shown != picked {
            self.comment_shown = picked;
            set(&comment, String::new(), self.comment_shown.is_some(), window, cx);
            if self.comment_shown.is_none() && comment.focus_handle(cx).is_focused(window) {
                window.focus(&self.focus, cx);
            }
        }
    }

    pub fn focus_address(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields(window, cx);
        if self.page(cx).is_some_and(|p| !p.overlay.on)
            && let Some(fields) = &self.fields
        {
            fields.address.update(cx, |f, cx| {
                f.focus(window, cx);
                f.select_all(window, cx);
            });
        }
    }

    fn go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let typed = fields.address.read(cx).value().to_string();
        match text::normalize(&typed).and_then(|_| WebAddress::new(typed.trim()).map_err(|why| why.to_string())) {
            Err(why) => self.address_error = why,
            Ok(url) => {
                self.command(BrowserNavigate { tab: self.key.tab, url }, cx);
                window.focus(&self.focus, cx);
            }
        }
        cx.notify();
    }

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.fields(window, cx);
        let open = self.page(cx).map(|p| (p.browser.is_some(), p.bars.find.is_some()));
        match open {
            Some((true, false)) => {
                window.focus(&self.focus, cx); // (the bar takes the keyboard from the page when it comes)
                self.find("", false, cx);
            }
            Some((true, true)) => {
                if let Some(fields) = &self.fields {
                    fields.find.update(cx, |f, cx| {
                        f.focus(window, cx);
                        f.select_all(window, cx);
                    });
                }
            }
            _ => {}
        }
    }

    fn find(&self, text: &str, back: bool, cx: &mut App) {
        self.command(BrowserFind { tab: self.key.tab, text: Line::cleaned(text), back: Some(back) }, cx);
    }

    fn find_text(&self, cx: &App) -> String {
        self.fields.as_ref().map(|f| f.find.read(cx).value().to_string()).unwrap_or_default()
    }

    fn find_typed(&mut self, cx: &mut Context<Self>) {
        // (the field tells of each letter once several are in it, and asking again goes on to the next match)
        let text = self.find_text(cx);
        if self.find_shown && self.find_asked != text {
            self.find_asked.clone_from(&text);
            self.find(&text, false, cx);
        }
    }

    pub fn find_step(&mut self, back: bool, cx: &mut Context<Self>) {
        let text = self.find_text(cx);
        if self.find_shown && !text.is_empty() {
            self.find(&text, back, cx);
        }
    }

    /// Find next and Find previous, wherever the keyboard is: with nothing to find yet the bar opens.
    pub fn find_again(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.find_shown && !self.find_text(cx).is_empty() { self.find_step(back, cx) } else { self.open_find(window, cx) }
    }

    fn answer_dialog(&mut self, ok: bool, cx: &mut Context<Self>) {
        let answer = if ok && self.prompt_shown.is_some() { self.fields.as_ref().map(|f| f.prompt.read(cx).value().to_string()) } else { None };
        let Some(ask) = self.page(cx).and_then(|page| page.bars.dialog.as_ref()).map(|dialog| dialog.ask) else { return };
        let text = answer.and_then(|text| Text::new(text).ok());
        self.bar_command(BrowserAnswerDialog { tab: self.key.tab, ask, accept: ok, text }.into(), cx);
    }

    fn add_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = self.fields.as_ref().map(|f| f.comment.read(cx).value()) else { return };
        if text.trim().is_empty() {
            return;
        }
        let key = self.key;
        self.tabs.update(cx, |tabs, cx| tabs.add_comment(key, &text, cx));
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn drop_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |page, _| page.overlay.draft = None);
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Comment mode, on or off.
    pub fn toggle_annotate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |page, step| {
            let on = !page.overlay.on;
            page.comment_mode(on, step);
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// Escape in a field: it lets go, and what it was for is over.
    fn escape(&mut self, _: &Escape, window: &mut Window, cx: &mut Context<Self>) {
        let Some(fields) = &self.fields else { return };
        let on = |field: &Entity<InputState>| field.focus_handle(cx).is_focused(window);
        let (find, prompt, comment) = (on(&fields.find), on(&fields.prompt), on(&fields.comment));
        if find {
            self.command(BrowserFindClose { tab: self.key.tab }, cx);
        } else if prompt {
            self.answer_dialog(false, cx);
        } else if comment {
            return self.drop_comment(window, cx);
        }
        window.focus(&self.focus, cx);
        cx.notify();
    }

    // ---- the user's keys ----

    fn focus_changed(&mut self, window: &Window, cx: &mut Context<Self>) {
        let here = self.focus.is_focused(window) && window.is_window_active();
        if !here && self.composing.take().is_some() {
            self.with(cx, |page, step| page.compose("", 0..0, step));
        }
        self.act(cx, |page, _| page.keys_here = here && page.visible);
    }

    /// Deckhand's own keys, with the keyboard anywhere in the tab.
    fn shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let m = key.modifiers;
        if !m.platform || m.control || m.alt {
            return false;
        }
        let zoom = |view: &Self, step, cx: &mut Context<Self>| view.command(BrowserZoom { tab: view.key.tab, step }, cx);
        match (key.key.as_str(), m.shift) {
            ("l", false) => self.focus_address(window, cx),
            ("f", false) => self.open_find(window, cx),
            ("g", back) if self.find_shown => self.find_step(back, cx),
            ("=" | "+", _) => zoom(self, ZoomStep::In, cx),
            ("-", false) => zoom(self, ZoomStep::Out, cx),
            ("0", false) => zoom(self, ZoomStep::Reset, cx),
            ("." | ">", true) => self.toggle_annotate(window, cx),
            _ => return false,
        }
        true
    }

    fn page_key_down(&mut self, e: &KeyDownEvent, cx: &mut Context<Self>) {
        let (key, m) = (&e.keystroke, e.keystroke.modifiers);
        if self.page(cx).is_some_and(|p| p.overlay.on) {
            // the page gets no keys while commenting
            if !m.platform {
                if key.key == "escape" {
                    self.act(cx, |page, step| page.comment_mode(false, step));
                }
                cx.stop_propagation();
            }
            return;
        }
        let edit = match (key.key.as_str(), m == Modifiers::command(), m == Modifiers::command_shift()) {
            ("z", true, _) => Some(0),
            ("z", _, true) => Some(1),
            ("x", true, _) => Some(2),
            ("c", true, _) => Some(3),
            ("v", true, _) => Some(4),
            ("a", true, _) => Some(5),
            _ => None,
        };
        let taken = self.act(cx, |page, step| match edit {
            Some(op) => page.edit(op, step),
            None => page.key_down(key, step),
        });
        if taken == Some(true) {
            cx.stop_propagation(); // or the system types it too
        }
    }

    // ---- the pointer ----

    /// The pointer in the page's logical px.
    fn at(&self, position: Point<Pixels>, cx: &App) -> Option<(f32, f32)> {
        Some(self.page(cx)?.layout?.local(position))
    }

    fn mouse_down(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.at(e.position, cx) else { return };
        window.focus(&self.focus, cx);
        let button = button(e.button);
        self.act(cx, |page, step| {
            page.keys_here = page.visible && window.is_window_active();
            page.sync_focus(step);
            page.pointer = (at.0 as i32, at.1 as i32);
            if page.overlay.on {
                if button == Some(0) && !page.covered(step) {
                    page.comment_down(at);
                }
            } else if let Some(button) = button {
                page.mouse_down(button, e.click_count, e.modifiers, step);
            }
        });
        cx.notify();
    }

    fn mouse_up(&mut self, e: &MouseUpEvent, cx: &mut Context<Self>) {
        let (Some(at), Some(button)) = (self.at(e.position, cx), button(e.button)) else { return };
        let held = self.with(cx, |page, step| {
            if button == 0 && page.overlay.on {
                page.comment_up(at, step);
            }
            if page.holds_button() {
                page.pointer = (at.0 as i32, at.1 as i32);
            }
            page.mouse_up(button, e.click_count, e.modifiers, step) || page.overlay.on
        });
        if held == Some(true) {
            self.act(cx, |_, _| ());
        }
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, inside: bool, cx: &mut Context<Self>) {
        let Some(at) = self.at(e.position, cx) else { return };
        if self.with(cx, |page, step| page.covered(step) && !page.holds_button()) == Some(true) {
            return; // (over_page stays: the page hears that the pointer left once nothing covers it)
        }
        let was_over = std::mem::replace(&mut self.over_page, inside);
        let redraw = self.with(cx, |page, step| {
            if page.overlay.on && !page.holds_button() {
                if inside || was_over || page.commenting_drag() {
                    page.comment_move((inside || page.commenting_drag()).then_some(at), step);
                    return true;
                }
                return false;
            }
            if inside || page.holds_button() {
                page.pointer = (at.0 as i32, at.1 as i32);
                page.mouse_move(e.modifiers, step);
            } else if was_over {
                page.mouse_leave(step);
            }
            !page.bars.tooltip.is_empty()
        });
        if redraw == Some(true) {
            cx.notify();
        }
    }

    fn mouse_exit(&mut self, cx: &mut Context<Self>) {
        if self.with(cx, |page, step| page.covered(step)) != Some(true) && std::mem::take(&mut self.over_page) {
            self.with(cx, |page, step| if page.overlay.on { page.comment_move(None, step) } else { page.mouse_leave(step) });
            cx.notify();
        }
    }

    fn wheel(&mut self, e: &ScrollEvent, cx: &mut Context<Self>) {
        if self.with(cx, |page, step| page.covered(step)) == Some(true) {
            return;
        }
        let Some(at) = self.at(e.position, cx) else { return };
        let (dx, dy) = match e.delta {
            ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
            ScrollDelta::Lines(d) => (d.x * WHEEL_STEP, d.y * WHEEL_STEP),
            ScrollDelta::Pages(d) => (d.x * WHEEL_STEP * 10.0, d.y * WHEEL_STEP * 10.0),
        };
        let (x, y) = (self.wheel_rest.0 + dx, self.wheel_rest.1 + dy);
        self.wheel_rest = (x.fract(), y.fract());
        self.with(cx, |page, step| {
            page.pointer = (at.0 as i32, at.1 as i32);
            page.wheel((x as i32, y as i32), e.modifiers, step);
        });
    }

    // ---- menus ----

    fn open_menu(&mut self, at: Point<Pixels>, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) {
        let view = cx.entity();
        let focus = self.focus.clone();
        let menu = PopupMenu::build(window, cx, |mut menu, _, _| {
            menu = menu.action_context(focus);
            for item in items {
                menu = match item {
                    Item::Separator => menu.separator(),
                    Item::Note(text) => menu.item(PopupMenuItem::label(text)),
                    Item::Do(label, what) => {
                        let view = view.clone();
                        menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| view.update(cx, |view, cx| view.menu_does(what.clone(), window, cx))))
                    }
                };
            }
            menu
        });
        let gone = cx.subscribe_in(&menu, window, |view, _, _: &DismissEvent, window, cx| {
            view.menu = None;
            window.focus(&view.focus, cx);
            view.act(cx, |page, _| page.menu_open = false);
            cx.notify();
        });
        menu.read(cx).focus_handle(cx).focus(window, cx);
        self.menu = Some((menu, at, gone));
        // the menu takes the input: what is held in the page is let go before it is out of reach
        self.act(cx, |page, step| {
            page.release_input(step);
            page.menu_open = true;
        });
        cx.notify();
    }

    /// The tab left the screen: its menu does not come back with it.
    pub(crate) fn drop_menu(&mut self) {
        self.menu = None;
    }

    fn menu_does(&mut self, what: Does, window: &mut Window, cx: &mut Context<Self>) {
        match what {
            Does::Command(command) => self.command(*command, cx),
            Does::ShowDownloads => self.tabs.update(cx, |tabs, cx| tabs.show_downloads(cx)),
            Does::Copy(text) => cx.write_to_clipboard(ClipboardItem::new_string(text)),
            Does::Find => cx.defer_in(window, |view, window, cx| view.open_find(window, cx)),
        }
    }

    /// ⋯
    fn more(&mut self, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page(cx) else { return };
        let tab = self.key.tab;
        let zoom = |label, step| command(label, BrowserZoom { tab, step });
        let mut items = vec![
            Item::Do("Find in page".into(), Does::Find),
            Item::Separator,
            Item::Note(format!("Zoom: {}", zoom_percent(page.bars.zoom)).into()),
            zoom("Zoom in", ZoomStep::In),
            zoom("Zoom out", ZoomStep::Out),
            zoom("Actual size", ZoomStep::Reset),
            Item::Separator,
        ];
        let address = page.shown_address();
        if !address.is_empty() {
            items.push(Item::Do("Copy URL".into(), Does::Copy(address.clone())));
        }
        if text::external_ok(&address) {
            items.push(command("Open in default browser", BrowserOpenOutside { tab }));
        }
        let open = page.bars.devtools;
        items.push(Item::Separator);
        items.push(command(if open { "Close DevTools" } else { "DevTools" }, BrowserDevtools { tab, at: None, close: Some(open) }));
        items.push(Item::Do("Show downloads folder".into(), Does::ShowDownloads));
        self.open_menu(at, items, window, cx);
    }

    fn page_menu(&mut self, ask: MenuAsk, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.page(cx) else { return };
        let Some(layout) = page.layout else { return };
        let at = point(px(layout.x as f32 / layout.scale + ask.at.0 as f32), px(layout.y as f32 / layout.scale + ask.at.1 as f32));
        let items = page_menu_items(&ask, page);
        self.open_menu(at, items, window, cx);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Does {
    Command(Box<Command>),
    /// (which nobody but this window has to know of)
    ShowDownloads,
    Copy(String),
    Find,
}

#[derive(Debug, PartialEq)]
enum Item {
    Separator,
    Note(SharedString),
    Do(SharedString, Does),
}

fn command(label: &'static str, command: impl Into<Command>) -> Item {
    Item::Do(label.into(), Does::Command(Box::new(command.into())))
}

fn page_menu_items(ask: &MenuAsk, page: &Page) -> Vec<Item> {
    let tab = page.key.tab;
    let mut items = Vec::new();
    if page.can_back {
        items.push(command("Back", BrowserBack { tab }));
    }
    if page.can_forward {
        items.push(command("Forward", BrowserForward { tab }));
    }
    items.push(command("Reload", BrowserReload { tab }));
    items.push(Item::Separator);
    if !ask.link.is_empty() {
        if text::normalize(&ask.link).is_ok()
            && text::file_link_ok(&page.url, &ask.link)
            && let Ok(url) = WebAddress::new(&*ask.link)
        {
            items.push(command("Open link in new tab", BrowserOpen { url, session: Some(page.is.session) }));
        }
        items.push(Item::Do("Copy link".into(), Does::Copy(ask.link.clone())));
        items.push(Item::Separator);
    }
    let editable = ask.flags & MENU_EDITABLE != 0;
    let edits = [
        ("Cut", EditAction::Cut, editable && ask.edit & CAN_CUT != 0),
        ("Copy", EditAction::Copy, ask.flags & MENU_SELECTION != 0 || editable && ask.edit & CAN_COPY != 0),
        ("Paste", EditAction::Paste, editable && ask.edit & CAN_PASTE != 0),
        ("Select all", EditAction::SelectAll, editable),
    ];
    let before = items.len();
    items.extend(edits.into_iter().filter(|(.., shows)| *shows).map(|(label, action, _)| command(label, BrowserEdit { tab, action })));
    if items.len() > before {
        items.push(Item::Separator);
    }
    let at = PagePoint { x: ask.at.0.max(0).into(), y: ask.at.1.max(0).into() };
    items.push(command("Inspect", BrowserDevtools { tab, at: Some(at), close: None }));
    items
}

fn button(button: MouseButton) -> Option<i32> {
    match button {
        MouseButton::Left => Some(0),
        MouseButton::Middle => Some(1),
        MouseButton::Right => Some(2),
        MouseButton::Navigate(_) => None,
    }
}

/// cef_cursor_type_t's nearest pointer shape.
fn cursor(kind: i32) -> CursorStyle {
    match kind {
        1 | 35 => CursorStyle::Crosshair,
        2 => CursorStyle::PointingHand,
        3 | 34 => CursorStyle::IBeam,
        6 | 13 | 18 | 19 => CursorStyle::ResizeLeftRight,
        7 | 10 | 14 | 20 => CursorStyle::ResizeUpDown,
        8 | 12 | 15 => CursorStyle::ResizeUpRightDownLeft,
        9 | 11 | 16 => CursorStyle::ResizeUpLeftDownRight,
        32 => CursorStyle::OpenHand,
        41 | 43 => CursorStyle::OperationNotAllowed,
        _ => CursorStyle::Arrow,
    }
}

fn size_text(bytes: i64) -> String {
    match bytes {
        n if n >= 1 << 20 => format!("{:.1} MB", n as f64 / f64::from(1 << 20)),
        n if n >= 1 << 10 => format!("{} KB", n >> 10),
        n => format!("{n} bytes"),
    }
}

fn download_words(d: &Download, folder: &str) -> (Tone, String) {
    let name = one_line(&d.name());
    match d.state {
        DownloadState::Going if d.total > 0 => (Tone::Neutral, format!("Downloading {name} · {}%", 100 * d.received / d.total)),
        DownloadState::Going => (Tone::Neutral, format!("Downloading {name} · {}", size_text(d.received))),
        DownloadState::Done => (Tone::Accent, format!("Downloaded {name} to {folder}")),
        DownloadState::Cancelled => (Tone::Neutral, format!("Download cancelled: {name}")),
        DownloadState::Failed => (Tone::Danger, format!("Download failed: {name}")),
    }
}

// ---- drawing ----

impl BrowserView {
    fn row(&self, id: &'static str, cx: &App) -> gpui_kit::Stateful<Div> {
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        div()
            .id(id)
            .flex()
            .flex_none()
            .items_center()
            .w_full()
            .min_h(ControlSize::Md.height() + px(spacing.xs))
            .px(px(spacing.md))
            .py(px(spacing.xxs) / 2.)
            .gap_x(px(spacing.sm))
            .gap_y(px(spacing.xs))
            .overflow_hidden()
            .bg(palette.bg.elevated.hsla())
            .border_b_1()
            .border_color(palette.border.default.hsla())
            .text_size(px(typography.md))
            .text_color(palette.text.primary.hsla())
    }

    fn dot(tone: Tone, cx: &App) -> Div {
        div().flex_none().size(px(8.0)).rounded_full().bg(tone.colors(cx).0.hsla())
    }

    fn bar(&self, id: &'static str, tone: Tone, text: impl Into<SharedString>, cx: &App) -> gpui_kit::Stateful<Div> {
        self.row(id, cx).child(Self::dot(tone, cx)).child(div().flex_1().min_w_0().truncate().child(read(text)))
    }

    /// The whole request precedes the decision. Neither an input nor a long origin can push the buttons off the right edge.
    fn request(&self, id: &'static str, tone: Tone, message: String, actions: Div, cx: &App) -> gpui_kit::Stateful<Div> {
        let spacing = cx.kit().spacing();
        self.row(id, cx)
            .h_auto()
            .max_h(px(BAR_CONTENT_HEIGHT))
            .overflow_y_scroll()
            .flex_col()
            .py(px(spacing.xs))
            .gap(px(spacing.xs))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .w_full()
                    .items_start()
                    .gap(px(spacing.sm))
                    .child(div().pt(px(spacing.sm)).child(Self::dot(tone, cx)))
                    .child(div().flex_1().min_w_0().whitespace_normal().child(message.clone()).test_text(message)),
            )
            .child(actions.flex().flex_none().w_full().items_center().justify_end().gap(px(spacing.sm)))
    }

    /// Who wants to send files, and where to: the whole origin, on as many lines as it takes, over the
    /// buttons. However narrow the pane, no Allow shows without what it allows.
    fn upload_ask(&self, ask: AskId, who: &str, count: &str, to: &str, cx: &Context<Self>) -> gpui_kit::Stateful<Div> {
        let to = text::spelled_out(&origin(to));
        let answer = |allow| BrowserAnswerUpload { tab: self.key.tab, ask, allow };
        let spacing = cx.kit().spacing();
        self.row("browser-upload", cx)
            .h_auto()
            .flex_col()
            .items_start()
            .py(px(spacing.xs))
            .gap(px(spacing.xs))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .w_full()
                    .gap(px(spacing.sm))
                    .child(Self::dot(Tone::Warning, cx))
                    .child(div().min_w_0().truncate().child(read(one_line(who))))
                    .child(div().flex_none().child(read(format!("wants to upload {count} to")))),
            )
            .child(div().flex_none().w_full().whitespace_normal().font_weight(gpui_kit::FontWeight::BOLD).child(to.clone()).test_text(to))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .gap(px(spacing.sm))
                    .child(self.does("browser-upload-block", "Block", answer(false), cx))
                    .child(self.does("browser-upload-allow", "Allow", answer(true), cx).primary()),
            )
    }

    /// What an Allow sends: each file's whole path on lines of its own, however long, none left out.
    fn upload_files(&self, files: Vec<String>, cx: &App) -> gpui_kit::Stateful<Div> {
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        let row = |path: String| div().flex_none().w_full().whitespace_normal().child(path.clone()).test_text(path);
        div()
            .id("browser-upload-files")
            .flex()
            .flex_none()
            .flex_col()
            .w_full()
            .max_h(px(BAR_CONTENT_HEIGHT))
            .overflow_y_scroll()
            .px(px(spacing.md))
            .py(px(spacing.xs))
            .gap(px(spacing.xs))
            .bg(palette.bg.elevated.hsla())
            .border_b_1()
            .border_color(palette.border.default.hsla())
            .text_size(px(typography.md))
            .text_color(palette.text.primary.hsla())
            .children(files.into_iter().map(row))
    }

    fn does(&self, id: &'static str, label: &'static str, command: impl Into<Command>, cx: &Context<Self>) -> Button {
        let command = command.into();
        Button::new(id).label(label).on_click(cx.listener(move |view, _, _, cx| view.bar_command(command.clone(), cx)))
    }

    fn toolbar(&self, page: &Page, cx: &Context<Self>) -> AnyElement {
        let tab = self.key.tab;
        let plain = |id: &'static str, icon, label: &'static str, command: Command, on: bool, cx: &Context<Self>| {
            IconButton::new(id, icon, label).disabled(!on).on_click(cx.listener(move |view, _, _, cx| view.command(command.clone(), cx)))
        };
        // Wrap whole groups, not individual navigation or takeover buttons. Nothing here depends
        // on the page's last layout: resizing the page can't change which groups fit.
        let kit = cx.kit();
        let em = px(kit.typography().md);
        let group = || div().flex().items_center().gap(px(kit.spacing().sm)).max_w_full();
        let flexible = || group().flex_1().flex_basis(em * 14.).min_w_0();
        let mut bar = self.row("browser-bar", cx).flex_wrap().justify_end();
        let palette = kit.palette();
        if !page.is.opened_by.is_empty() {
            let by = format!("Opened by the plugin {}", one_line(&page.is.opened_by));
            bar = bar.child(
                div().id("browser-opened-by").max_w_full().truncate().text_color(palette.text.secondary.hsla()).child(read(by.clone())).tooltip(move |w, cx| Tooltip::new(by.clone()).build(w, cx)),
            );
        }
        let commenting = page.overlay.on;
        let nav = flexible()
            .child(plain("browser-back", IconName::ChevronLeft, "Back", BrowserBack { tab }.into(), page.can_back, cx))
            .child(plain("browser-forward", IconName::ChevronRight, "Forward", BrowserForward { tab }.into(), page.can_forward, cx))
            .child(if page.loading {
                plain("browser-stop", IconName::Close, "Stop", BrowserStop { tab }.into(), true, cx)
            } else {
                plain("browser-reload", IconName::RotateCw, "Reload", BrowserReload { tab }.into(), page.message != NOT_BUILT_IN, cx)
            });
        // The hint occupies the address's place, so switching mode doesn't move the page.
        bar = bar.child(if commenting {
            let hint = if page.overlay.world.is_some() { "Click an element or drag over an area to comment · Esc leaves" } else { "Waiting for the page…" };
            nav.child(Self::dot(Tone::Accent, cx)).child(div().id("browser-annotate-hint").flex_1().min_w_0().truncate().child(read(hint)).tooltip(move |w, cx| Tooltip::new(hint).build(w, cx)))
        } else {
            let address = self.fields.as_ref().map(|f| Input::new(&f.address).accessibility_label("Web address").invalid(!self.address_error.is_empty()));
            nav.child(div().flex_1().min_w_0().children(address))
        });
        if !self.address_error.is_empty() && !commenting {
            bar = bar.child(div().min_w_0().truncate().text_color(palette.status.danger.hsla()).child(read(self.address_error.clone())));
        }
        if let Some(words) = page.strip_text() {
            let taken = page.agent.user_control;
            let toggle = Button::new("browser-agent-control").label(if taken { "Hand back" } else { "Take over" }).on_click(cx.listener(move |view, _, _, cx| {
                // both sit in one place: a double click must not hand back what it just took
                let now = cx.background_executor().now();
                let ready = view.page(cx).is_some_and(|p| p.agent.control_changed.is_none_or(|at| now >= at + crate::page::BARS_GUARD));
                if ready {
                    view.command(BrowserTakeOver { tab, on: !taken }, cx);
                }
            }));
            bar = bar.child(
                flexible()
                    .child(Self::dot(if taken { Tone::Warning } else { Tone::Accent }, cx))
                    .child(div().id("browser-agent-state").flex_1().min_w_0().truncate().child(read(words.clone())).tooltip(move |w, cx| Tooltip::new(words.clone()).build(w, cx)))
                    .child(toggle)
                    .child(Button::new("browser-agent-stop").label("Stop").on_click(cx.listener(move |view, _, _, cx| view.command(BrowserStopAgent { tab }, cx)))),
            );
        }
        let mut actions = group().flex_wrap().justify_end();
        if page.message.is_empty() {
            actions = actions.child(
                Button::new("browser-annotate")
                    .label("Annotate ⇧⌘.")
                    .variant(if commenting { ButtonVariant::Primary } else { ButtonVariant::default() })
                    .on_click(cx.listener(|view, _, window, cx| view.toggle_annotate(window, cx))),
            );
        }
        if page.browser.is_some() && (zoom_factor(page.bars.zoom) - 1.0).abs() > 0.001 {
            actions = actions.child(
                Button::new("browser-zoom")
                    .label(zoom_percent(page.bars.zoom))
                    .tooltip("Actual size")
                    .on_click(cx.listener(move |view, _, _, cx| view.command(BrowserZoom { tab, step: ZoomStep::Reset }, cx))),
            );
        }
        let more = IconButton::new("browser-more", IconName::Ellipsis, "More").on_click(cx.listener(|view, e: &gpui_kit::ClickEvent, window, cx| view.more(e.position(), window, cx)));
        bar.child(actions.child(more)).into_any_element()
    }

    /// The bars under the toolbar: what the page or an agent asks, and what became of it.
    fn bars(&self, page: &Page, cx: &Context<Self>) -> Vec<AnyElement> {
        let mut bars = Vec::new();
        let (b, tab) = (&page.bars, self.key.tab);
        if b.crashed.is_some() {
            bars.push(self.bar("browser-crash", Tone::Danger, "This page crashed", cx).child(self.does("browser-crash-reload", "Reload", BrowserReload { tab }, cx).primary()));
        }
        // (one question at a time: only that one can be answered)
        let asks = page.asks();
        if let Some(d) = &b.dialog {
            let leave = d.kind > PROMPT;
            let field = self.fields.as_ref().filter(|_| d.kind == PROMPT).map(|f| div().flex_1().min_w_0().child(Input::new(&f.prompt).accessibility_label("Answer")));
            let (no, yes) = match d.kind {
                3 => ("Stay", "Leave"),
                4 => ("Stay", "Reload"),
                _ => ("Cancel", "OK"),
            };
            let answer = |id: &'static str, label, ok, cx: &Context<Self>| Button::new(id).label(label).on_click(cx.listener(move |view, _, _, cx| view.answer_dialog(ok, cx)));
            debug_assert!(leave == (yes != "OK"));
            let actions = div().children(field).when(d.kind != ALERT, |bar| bar.child(answer("browser-dialog-cancel", no, false, cx))).child(answer("browser-dialog-ok", yes, true, cx).primary());
            bars.push(self.request("browser-dialog", Tone::Warning, dialog_text(d.kind, &d.message, &d.origin, &page.url), actions, cx));
        }
        if let (Some(p), Some(PageAsks::Permission(_))) = (&b.permission, &asks) {
            let answer = |allow| BrowserAnswerPermission { tab, ask: p.ask, allow };
            let message = format!("{} wants to {}", text::spelled_out(&origin(&p.origin)), permission_phrase(p.bits));
            let actions = div()
                .child(self.does("browser-permission-block", "Block", answer(false), cx))
                .child(self.does("browser-permission-allow", "Allow", answer(true), cx).primary());
            bars.push(self.request("browser-permission", Tone::Warning, message, actions, cx));
        }
        let download = |id: u32, action| BrowserDownload { download: download_id(id), action };
        if let Some((id, name)) = &b.ask {
            let message = format!("{} wants to download {}", text::spelled_out(&origin(&page.url)), text::spelled_out(name));
            let actions = div()
                .child(self.does("browser-download-block", "Block", download(*id, DownloadAction::Refuse), cx))
                .child(self.does("browser-download-allow", "Allow", download(*id, DownloadAction::Accept), cx).primary());
            bars.push(self.request("browser-download-ask", Tone::Warning, message, actions, cx));
        }
        let tabs = self.tabs.read(cx);
        if let (Some((who, files, to)), Some(PageAsks::Upload(upload))) = (page.upload_words(), &asks) {
            let count = if files.len() == 1 { "this file".into() } else { format!("these {} files", files.len()) };
            bars.push(self.upload_ask(upload.ask, &who, &count, &to, cx));
            bars.push(self.upload_files(files, cx));
        }
        if let Some((ask, url)) = &b.blocked {
            let answer = |open| BrowserAnswerPopup { tab, ask: *ask, open };
            let what = if b.popups > 1 { format!("{} popups blocked", b.popups) } else { "Popup blocked".into() };
            let actions = div()
                .child(self.does("browser-popup-close", "Dismiss", answer(false), cx))
                .child(self.does("browser-popup-open", "Open", answer(true), cx).primary());
            bars.push(self.request("browser-popup", Tone::Neutral, format!("{what}: {}", one_line(&text::public(url))), actions, cx));
        }
        let newest = tabs.downloads().bar(self.key).map(|d| (d.id, d.state, d.open_refusal().is_none(), download_words(d, &d.path.parent().map(|p| tabs.places().shown(p)).unwrap_or_default())));
        if let Some((id, state, opens, (tone, words))) = newest {
            let does = |button: &'static str, label, action, cx: &Context<Self>| self.does(button, label, download(id, action), cx);
            let mut actions = div().flex_wrap();
            if state == DownloadState::Going {
                actions = actions.child(does("browser-download-cancel", "Cancel", DownloadAction::Cancel, cx));
            }
            if state == DownloadState::Done {
                let reveal = does("browser-download-reveal", "Show in Finder", DownloadAction::Reveal, cx);
                actions = if opens { actions.child(reveal).child(does("browser-download-open", "Open", DownloadAction::Open, cx).primary()) } else { actions.child(reveal.primary()) };
            }
            bars.push(self.request("browser-download", tone, words, actions.child(does("browser-download-close", "Dismiss", DownloadAction::Clear, cx)), cx));
        }
        if let (Some(find), Some(fields)) = (&b.find, &self.fields) {
            let count = match find.matches {
                _ if find.text.is_empty() => String::new(),
                0 => "No matches".into(),
                n => format!("{} of {n}", find.active),
            };
            let step = |id: &'static str, icon, label: &'static str, back, cx: &Context<Self>| {
                IconButton::new(id, icon, label).disabled(find.matches <= 0).on_click(cx.listener(move |view, _, _, cx| view.find_step(back, cx)))
            };
            let kit = cx.kit();
            let em = px(kit.typography().md);
            let field = div().flex_1().flex_basis(em * 9.).min_w_0().max_w(px(260.0)).child(Input::new(&fields.find).accessibility_label("Find in page"));
            let results = div()
                .flex()
                .items_center()
                .gap(px(kit.spacing().sm))
                .flex_1()
                .flex_basis(em * 14.)
                .min_w_0()
                .child(div().flex_1().min_w_0().truncate().text_color(kit.palette().text.muted.hsla()).child(count.clone()).test_text(count))
                .child(step("browser-find-previous", IconName::ChevronUp, "Previous match", true, cx))
                .child(step("browser-find-next", IconName::ChevronDown, "Next match", false, cx))
                .child(IconButton::new("browser-find-close", IconName::Close, "Close").on_click(cx.listener(move |view, _, _, cx| view.command(BrowserFindClose { tab }, cx))));
            bars.push(self.row("browser-find", cx).flex_wrap().child(field).child(results));
        }
        if let (Some(draft), Some(fields)) = (&page.overlay.draft, &self.fields) {
            let target = format!("Comment on {}:", draft.pick.head());
            let actions = div()
                .child(div().flex_1().min_w_0().child(Input::new(&fields.comment).accessibility_label("Comment")))
                .child(Button::new("browser-comment-cancel").label("Cancel").on_click(cx.listener(|view, _, window, cx| view.drop_comment(window, cx))))
                .child(Button::new("browser-comment-add").label("Add").primary().on_click(cx.listener(|view, _, window, cx| view.add_comment(window, cx))));
            bars.push(self.request("browser-comment", Tone::Accent, target, actions, cx));
        }
        bars.into_iter().map(IntoElement::into_any_element).collect()
    }

    /// What is shown instead of a page.
    fn notice(&self, page: &Page, cx: &Context<Self>) -> Option<AnyElement> {
        if page.message.is_empty() {
            return None;
        }
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        let missing = page.message == NOT_BUILT_IN;
        let address = page.shown_address();
        let external = text::external_ok(&address);
        let under = if missing && external { "Open the page in your default browser instead." } else { "" };
        let notice = div()
            .absolute()
            .inset_0()
            .occlude()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(spacing.md))
            .p(px(spacing.md))
            .bg(palette.bg.base.hsla())
            .text_size(px(typography.md))
            .text_color(palette.text.secondary.hsla())
            .child(gpui_kit::component::Icon::new(IconName::Globe).text_color(palette.text.muted.hsla()))
            .child(div().text_center().text_color(palette.text.primary.hsla()).child(read(page.message.clone())))
            .when(missing && !address.is_empty(), |n| n.child(div().max_w_full().truncate().child(read(address))))
            .when(!under.is_empty(), |n| n.child(div().text_center().child(read(under))));
        let button = if missing {
            external.then(|| self.does("browser-notice-external", "Open in default browser", BrowserOpenOutside { tab: self.key.tab }, cx))
        } else {
            (!page.waiting).then(|| self.does("browser-notice-reload", "Reload", BrowserReload { tab: self.key.tab }, cx))
        };
        Some(notice.children(button).into_any_element())
    }

    /// Over the page: what comments are on, the pick's outline, an agent's click, the page's
    /// tooltip.
    fn over(&self, page: &Page, cx: &Context<Self>) -> Vec<AnyElement> {
        let tabs = self.tabs.read(cx);
        let drawn = page.drawn(tabs.numbers(page.is.session));
        let kit = cx.kit();
        let (palette, typography, spacing, radius) = (kit.palette().clone(), kit.typography(), kit.spacing(), kit.radius_sm());
        let accent = palette.accent.primary.hsla();
        let boxed = |[x, y, w, h]: [f32; 4], line: f32, fill: f32| div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).border(px(line)).border_color(accent).bg(accent.opacity(fill));
        let label = |x: f32, y: f32| div().absolute().left(px(x)).top(px(y)).px(px(spacing.xs)).rounded(radius).text_size(px(typography.sm)).whitespace_nowrap();
        let (width, height) = (page.view.0.0 as f32, page.view.0.1 as f32);
        let mut over: Vec<AnyElement> = Vec::new();
        over.extend(drawn.picked.map(|b| boxed(b, 2.0, 0.18).into_any_element()));
        for m in drawn.markers {
            over.extend(m.outline.map(|b| boxed(b, 1.0, 0.0).into_any_element()));
            let (tab, comment) = (self.key.tab, m.comment);
            let badge = label(m.badge.0.min(width - 24.0).max(0.0), m.badge.1.min(height - 20.0).max(0.0))
                .id(("browser-marker", comment.local.get()))
                .occlude()
                .cursor_pointer()
                .bg(accent)
                .text_color(palette.text.on_accent.hsla())
                .font_weight(gpui_kit::FontWeight::BOLD)
                .child(read(m.label))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(cx.listener(move |view, _, _, cx| view.tabs.update(cx, |_, cx| cx.emit(BrowserTabsEvent::EditComment { tab, comment }))));
            over.push(badge.into_any_element());
        }
        over.extend(drawn.drag.map(|b| boxed(b, 1.0, 0.15).into_any_element()));
        if let Some((b, words)) = drawn.hover {
            over.push(boxed(b, 1.0, 0.12).into_any_element());
            let line = typography.sm * typography.line_height + 2.0;
            let top = if b[1] >= line { b[1] - line } else { b[1] + 1.0 };
            if !words.is_empty() {
                over.push(
                    label(b[0].clamp(0.0, (width - 24.0).max(0.0)), top).bg(palette.bg.elevated.hsla()).border_1().border_color(palette.border.default.hsla()).child(read(words)).into_any_element(),
                );
            }
        }
        if let Some((_, (x, y))) = page.mark {
            let (x, y) = (x as f32 * page.zoom(), y as f32 * page.zoom());
            over.push(boxed([x - 12.0, y - 12.0, 24.0, 24.0], 2.0, 0.0).into_any_element());
            over.push(div().absolute().left(px(x - 2.0)).top(px(y - 2.0)).size(px(4.0)).bg(accent).into_any_element());
        }
        if !page.bars.tooltip.is_empty() && self.over_page && !page.overlay.on && page.browser.is_some() {
            let (x, y) = (page.pointer.0 as f32, page.pointer.1 as f32);
            let y = if y + 44.0 > height { y - 28.0 } else { y + 18.0 };
            let tip = label(x.min(width * 0.6).max(0.0), y).max_w(px((width - 8.0).max(40.0))).truncate();
            over.push(
                tip.bg(palette.bg.elevated.hsla())
                    .border_1()
                    .border_color(palette.border.default.hsla())
                    .text_color(palette.text.primary.hsla())
                    .child(read(page.bars.tooltip.clone()))
                    .into_any_element(),
            );
        }
        over
    }
}

impl Render for BrowserView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.fields(window, cx);
        if self.window_subscriptions.is_empty() {
            self.window_subscriptions = vec![
                cx.on_focus(&self.focus, window, |view, window, cx| view.focus_changed(window, cx)),
                cx.on_blur(&self.focus, window, |view, window, cx| view.focus_changed(window, cx)),
                cx.observe_window_activation(window, |view, window, cx| view.focus_changed(window, cx)),
            ];
            cx.defer_in(window, |view, window, cx| view.focus_changed(window, cx));
        }
        cx.defer_in(window, |view, window, cx| {
            view.sync_fields(window, cx);
            if let Some(ask) = view.with(cx, |page, _| page.menu.take()).flatten() {
                view.page_menu(ask, window, cx);
            }
        });
        let root = div().size_full().relative().flex().flex_col().bg(cx.kit().palette().bg.base.hsla()).text_color(cx.kit().palette().text.primary.hsla());
        let Some(page) = self.page(cx) else { return root };
        let visible = page.visible;
        let surface = page.slot.as_ref().filter(|_| visible && page.browser.is_some()).map(|slot| slot.element().fit(SurfaceFit::Native).absolute().inset_0());
        let pointer = if page.overlay.on { CursorStyle::Crosshair } else { cursor(page.bars.cursor) };
        let (toolbar, bars, notice, over) = (self.toolbar(page, cx), self.bars(page, cx), self.notice(page, cx), self.over(page, cx));
        let view = cx.entity();
        let input = visible.then(|| {
            let laid = view.clone();
            canvas(
                move |bounds, window, cx| {
                    laid.update(cx, |view, cx| view.laid_out(SurfaceLayout::of(bounds, window.scale_factor()), window, cx));
                    window.insert_hitbox(bounds, HitboxBehavior::Normal)
                },
                move |bounds, over: Hitbox, window, cx| {
                    window.set_cursor_style(pointer, &over);
                    let focus = view.read(cx).focus.clone();
                    window.handle_input(&focus, ElementInputHandler::new(bounds, view.clone()), cx);
                    listen(view, over, window);
                },
            )
            .absolute()
            .inset_0()
        });
        // under the menu, over the tab: a click there only closes the menu
        let menu = self.menu.as_ref().map(|(menu, at, _)| {
            let shield = div().absolute().inset_0().occlude().on_any_mouse_down(|_, _, cx| cx.stop_propagation()).on_scroll(|_, _, cx| cx.stop_propagation());
            let menu = anchored().position(*at).snap_to_window().anchor(Anchor::TopLeft).child(menu.clone());
            deferred(div().absolute().inset_0().child(shield).child(menu)).with_priority(1)
        });
        root.on_action(cx.listener(Self::escape))
            .on_key_down(cx.listener(|view, e: &KeyDownEvent, window, cx| {
                if view.shortcut(&e.keystroke, window, cx) {
                    cx.stop_propagation();
                }
            }))
            .child(toolbar)
            .children(bars)
            .child(
                div()
                    .id(("browser-page", self.key.tab.local.get()))
                    .key_context(PAGE_CONTEXT)
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(|view, e: &KeyDownEvent, _, cx| view.page_key_down(e, cx)))
                    .on_key_up(cx.listener(|view, e: &KeyUpEvent, _, cx| {
                        view.with(cx, |page, step| page.key_up(&e.keystroke, step));
                    }))
                    .on_modifiers_changed(cx.listener(|view, e: &ModifiersChangedEvent, _, cx| {
                        view.with(cx, |page, step| page.modifiers_changed(e.modifiers, step));
                    }))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .children(surface)
                    .children(input)
                    .children(over)
                    .children(notice),
            )
            .children(menu)
    }
}

impl BrowserView {
    fn laid_out(&mut self, layout: SurfaceLayout, window: &mut Window, cx: &mut Context<Self>) {
        let changed = self.with(cx, |page, _| page.layout.replace(layout) != Some(layout));
        if changed == Some(true) {
            cx.defer_in(window, |view, _, cx| {
                view.act(cx, |_, _| ());
            });
        }
    }
}

/// The mouse over the page, and beyond it while a button that went down there is held.
fn listen(view: Entity<BrowserView>, over: Hitbox, window: &mut Window) {
    let (tab, hit) = (view.clone(), over.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase.bubble() && hit.is_hovered(window) {
            tab.update(cx, |view, cx| view.mouse_down(e, window, cx));
        }
    });
    let tab = view.clone();
    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
        if phase.bubble() {
            tab.update(cx, |view, cx| view.mouse_up(e, cx));
        }
    });
    let (tab, hit) = (view.clone(), over.clone());
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase.bubble() {
            let inside = hit.is_hovered(window);
            tab.update(cx, |view, cx| view.mouse_move(e, inside, cx));
        }
    });
    let tab = view.clone();
    window.on_mouse_event(move |_: &MouseExitEvent, phase, _, cx| {
        if phase.bubble() {
            tab.update(cx, |view, cx| view.mouse_exit(cx));
        }
    });
    window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
        if phase.bubble() && over.should_handle_scroll(window) {
            view.update(cx, |view, cx| view.wheel(e, cx));
            cx.stop_propagation();
        }
    });
}

/// Input methods: what they compose shows in the page's own field.
impl EntityInputHandler for BrowserView {
    fn text_for_range(&mut self, range: Range<usize>, adjusted: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let units: Vec<u16> = self.composing.as_ref()?.0.encode_utf16().collect();
        let range = range.start.min(units.len())..range.end.min(units.len());
        let part = String::from_utf16(units.get(range.clone())?).ok()?;
        *adjusted = Some(range);
        Some(part)
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.composing.as_ref().map_or(0..0, |(_, selected)| selected.clone()), reversed: false })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.composing.as_ref().map(|(text, _)| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some((text, _)) = self.composing.take() {
            self.act(cx, |page, step| page.insert_text(&text, step));
        }
    }

    fn paste(&mut self, _: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        self.act(cx, |page, step| page.edit(4, step)); // the page reads the clipboard itself
    }

    fn replace_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, _: &mut Window, cx: &mut Context<Self>) {
        self.composing = None;
        self.act(cx, |page, step| page.insert_text(text, step));
    }

    fn replace_and_mark_text_in_range(&mut self, _: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, _: &mut Window, cx: &mut Context<Self>) {
        let end = text.encode_utf16().count();
        let selected = selected.unwrap_or(end..end);
        self.composing = (!text.is_empty()).then(|| (text.into(), selected.clone()));
        self.act(cx, |page, step| page.compose(text, selected, step));
    }

    /// The candidates' window goes where the user last pointed: the page does not say where its
    /// caret is.
    fn bounds_for_range(&mut self, _: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, cx: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let at = self.page(cx)?.pointer;
        Some(Bounds { origin: bounds.origin + point(px(at.0 as f32), px(at.1 as f32)), size: gpui_kit::size(px(1.0), px(18.0)) })
    }

    fn character_index_for_point(&mut self, _: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        None
    }
}

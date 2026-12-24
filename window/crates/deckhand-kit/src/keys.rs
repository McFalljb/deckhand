//! Who gets a key press: one place asks, in turn, before the keymap and before what has the keyboard.
//!
//! GPUI tells every interceptor of a key, also when one before it took it. So there is one here for the window's
//! own ([`hear_keys_first`]), a list's and an editor's, and who takes the key is the last to hear of it.

use std::rc::Rc;

use gpui_kit::{App, Global, KeystrokeEvent, MouseButton, MouseUpEvent, PlatformInput, Window, point, px};

use crate::{code, tree};

type Takes = Rc<dyn Fn(&KeystrokeEvent, &mut Window, &mut App) -> bool>;

#[derive(Default)]
struct First(Vec<Takes>);

impl Global for First {}

/// `takes` hears of every key press before anything else does, and says whether it is its own: then nothing
/// else hears of it.
pub fn hear_keys_first(takes: impl Fn(&KeystrokeEvent, &mut Window, &mut App) -> bool + 'static, cx: &mut App) {
    cx.default_global::<First>().0.push(Rc::new(takes));
}

/// Whether the key does something where the keyboard is: a shortcut's, also as the first of several, the list's or
/// the editor's.
pub fn is_used(event: &KeystrokeEvent, cx: &App) -> bool {
    tree::key_at(event).is_some() || code::command_at(event, cx).is_some() || cx.key_bindings().borrow().bindings().any(|own| own.match_keystrokes(std::slice::from_ref(&event.keystroke)).is_some())
}

/// Escape puts back what is being dragged.
fn drops_drag(event: &KeystrokeEvent, window: &mut Window, cx: &mut App) -> bool {
    let drops = event.keystroke.key == "escape" && cx.stop_active_drag(window);
    if drops {
        // the element it is of still holds the press, and would be dragged again at the next move: it hears that
        // the button was let go, beside everything
        let up = MouseUpEvent { button: MouseButton::Left, position: point(px(-1.0), px(-1.0)), modifiers: window.modifiers(), click_count: 1 };
        window.defer(cx, |window, cx| {
            window.dispatch_event(PlatformInput::MouseUp(up), cx);
        });
    }
    drops
}

pub(crate) fn init(cx: &mut App) {
    cx.intercept_keystrokes(|event, window, cx| {
        if drops_drag(event, window, cx) {
            return cx.stop_propagation();
        }
        let first = cx.default_global::<First>().0.clone();
        // (the path to a prompt of the window's may lead through what is under it)
        if first.iter().any(|takes| takes(event, window, cx)) || !window.has_active_prompt() && (tree::take_key(event, window, cx) || code::take_key(event, window, cx)) {
            cx.stop_propagation();
        }
    })
    .detach();
}

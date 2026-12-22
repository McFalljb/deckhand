//! The places in a panel that the host fills: a terminal, an editor, a page, a mod's pane.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use gpui_kit::{AnyElement, App, Bounds, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, canvas, div};
use serde_json::Value;

use crate::trust::{Origin, Request};

/// Which of the host's surfaces.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum SurfaceKind {
    Terminal,
    CodeEditor,
    Diff,
    Markdown,
    Image,
    AppTab,
    Browser,
    /// A mod's pane. The shell draws the ones that are its script's; the host gets the rest (a
    /// command in a terminal, one that is not running).
    ModSlot {
        mod_id: String,
        pane_id: String,
    },
}

impl SurfaceKind {
    /// The names `Surface.new(id, { kind })` takes.
    pub const NAMED: [(&'static str, SurfaceKind); 7] =
        [("terminal", Self::Terminal), ("editor", Self::CodeEditor), ("diff", Self::Diff), ("markdown", Self::Markdown), ("image", Self::Image), ("app", Self::AppTab), ("browser", Self::Browser)];

    pub(crate) fn named(name: &str) -> Option<Self> {
        Self::NAMED.into_iter().find(|(own, _)| *own == name).map(|(_, kind)| kind)
    }
}

/// One surface to draw now.
#[derive(Clone, Debug)]
pub struct SurfaceMount {
    /// The panel's name for it. The same `id` is the same surface at the next draw.
    pub id: SharedString,
    pub kind: SurfaceKind,
    /// Whose it is: the panel's that placed it, or the mod's for a [`SurfaceKind::ModSlot`].
    pub origin: Origin,
    /// Everything else the panel said: `{"session": 3, "tab": 0}`.
    pub props: Value,
}

/// Draws surfaces. It is called while the panel around them is drawn, and must keep what it shows
/// (a terminal's texture, a web view) by [`SurfaceMount::id`] or the props between calls.
pub trait SurfaceHost {
    fn mount_surface(&self, req: SurfaceMount, window: &mut Window, cx: &mut App) -> AnyElement;
}

/// What the shell needs of the window around it.
pub trait HostApi: SurfaceHost {
    /// Sends `request.command()` to the core. Give its result to [`crate::Shell::reply`] with `id`.
    fn send(&self, id: u64, request: Request, cx: &mut App);
    /// Runs an action, as its menu item and shortcut do.
    fn run_action(&self, action: &'static deckhand_kit::ActionSpec, cx: &mut App);
}

pub(crate) type Marks = Rc<RefCell<BTreeMap<SharedString, (Origin, Bounds<Pixels>)>>>;

/// Keeps a mark for as long as its element is drawn.
struct Mark {
    marks: Marks,
    key: SharedString,
}

impl Drop for Mark {
    fn drop(&mut self) {
        self.marks.borrow_mut().remove(&self.key);
    }
}

/// `child`, with where it is and whose it is in `marks`: what the host draws its origin labels from. It
/// is seen, and takes the mouse, in that place alone.
#[derive(IntoElement)]
pub(crate) struct Marked {
    pub marks: Marks,
    pub key: SharedString,
    pub origin: Origin,
    pub child: AnyElement,
}

impl RenderOnce for Marked {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (marks, key, origin) = (self.marks, self.key, self.origin);
        // element state goes when the element is no longer drawn, and stays while a cached parent is
        window.use_keyed_state(key.clone(), cx, |_, _| Mark { marks: marks.clone(), key: key.clone() });
        div()
            .relative()
            .size_full()
            .overflow_hidden()
            .child(self.child)
            .child(canvas(move |bounds, _, _| drop(marks.borrow_mut().insert(key, (origin, bounds))), |_, _, _, _| {}).absolute().inset_0().size_full())
    }
}

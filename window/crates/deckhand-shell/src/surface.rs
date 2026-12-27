//! The places in a panel that the host fills: a terminal, an editor, a page, a mod's pane.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use gpui_kit::{AnyElement, App, Bounds, EntityId, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window, canvas, div};
use serde_json::Value;

use crate::{
    provider::Link,
    shell::ShellEvent,
    trust::{Origin, Request},
};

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
    /// Has the core or the window do it. Give its one end to [`crate::Shell::ended`] with `id`, however late that is; that the
    /// user is asked first is none.
    fn send(&self, id: u64, request: Request, cx: &mut App);
    /// Runs an action, as its menu item and shortcut do, for a script of `origin`.
    fn run_action(&self, action: &'static deckhand_kit::ActionSpec, origin: Origin, cx: &mut App);
    /// Has the user choose a folder in the system's own chooser, and calls `chosen` once with what they did.
    fn pick_folder(&self, chosen: Chosen, cx: &mut App);
    /// Puts files on the clipboard, as the Finder's Copy does.
    fn copy_files(&self, paths: Vec<String>, cx: &mut App);
    /// Puts a secret on the clipboard, marked as one, and takes it off again soon.
    fn copy_secret(&self, text: String, cx: &mut App);
    /// Calls `heard` once with the files that are on the clipboard, the Finder's or [`Self::copy_files`]'s; none: other things are.
    fn copied_files(&self, heard: Copied, cx: &mut App);
    /// Looks something up in the files of this Mac, off the window's thread, and sends what it finds as
    /// JSON, at once or bit by bit, until it lets go of `found`. Once that is closed nobody waits any more.
    fn look(&self, request: Value, found: Finds, cx: &mut App);
    /// Replaces what a look found, or stops that. It writes to the user's files: only for their own press.
    fn replace(&self, request: Value, told: Finds, cx: &mut App);
    /// Has git do what the user pressed, off the window's thread, and sends how far it is and how it ended to
    /// `found`. It goes on when nobody waits any more.
    fn git(&self, request: Value, found: Finds, cx: &mut App);
}

/// Where [`HostApi::look`] sends what it finds, [`HostApi::replace`] how far it is, and [`HostApi::git`] what it did.
pub type Finds = async_channel::Sender<String>;

/// Hears of the folder the user chose; `None`: they closed the chooser without one.
pub type Chosen = Box<dyn FnOnce(Result<Option<std::path::PathBuf>, String>)>;

/// Hears which files are on the clipboard.
pub type Copied = Box<dyn FnOnce(Vec<String>)>;

/// What is marked now. The same key may be drawn in two places, or in a new one before the old one goes.
pub(crate) type Marks = RefCell<BTreeMap<(SharedString, EntityId), (Origin, Bounds<Pixels>)>>;

/// It is there for as long as its [`Marked`] is drawn.
struct Mark;

/// A panel may be drawn again without the window around it, so the marks say themselves that they changed.
fn marks_changed(link: &Rc<Link>, cx: &mut App) {
    link.tell_in(cx, |_, cx| cx.emit(ShellEvent::OriginsChanged));
}

/// `child`, with where it is and whose it is in [`Link::marks`]: what the host draws its origin labels from. It
/// is seen, and takes the mouse, in that place alone.
#[derive(IntoElement)]
pub(crate) struct Marked {
    pub link: Rc<Link>,
    pub key: SharedString,
    pub origin: Origin,
    pub child: AnyElement,
}

impl RenderOnce for Marked {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (link, key, origin) = (self.link, self.key, self.origin);
        // element state goes when the element is no longer drawn, and stays while a cached parent is
        let mark = window.use_keyed_state(key.clone(), cx, |_, cx| {
            let (link, own) = (link.clone(), (key.clone(), cx.entity_id()));
            cx.on_release(move |_, cx| {
                link.marks.borrow_mut().remove(&own);
                marks_changed(&link, cx);
            })
            .detach();
            Mark
        });
        let own = (key, mark.entity_id());
        let place = move |bounds, _: &mut Window, cx: &mut App| {
            let now = (origin, bounds);
            let before = link.marks.borrow_mut().insert(own, now.clone());
            if before != Some(now) {
                marks_changed(&link, cx);
            }
        };
        div().relative().size_full().overflow_hidden().child(self.child).child(canvas(place, |_, _, _, _| {}).absolute().inset_0().size_full())
    }
}

//! The browser engine: Chromium (`cef.rs`) when it is built in and not switched off, or none. A
//! test puts its own behind the same trait.
//!
//! What the engine reports comes back as [`Report`]s through a channel, in order, and is acted on
//! by [`crate::BrowserTabs`] later, never inside the engine's own call: that call may come from
//! inside one of ours, with the tab being updated.

/// One of the engine's few browsers. Its slot is used again after it closed; `generation` tells
/// the two apart, so nothing late from the old one reaches the new one's tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BrowserId {
    pub slot: i32,
    pub generation: u32,
}

/// What a report about no open browser comes from.
pub const NO_BROWSER: BrowserId = BrowserId { slot: 0, generation: 0 };

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(dh_cef), allow(dead_code))] // only Chromium makes or reads them all
pub enum Report {
    /// a frame of this size (px) is in the tab's ring
    Painted(u32, u32),
    /// no ring of this frame channel fits a paint of this size, and none may be made yet: paint
    /// again once there is one ([`NO_BROWSER`]'s)
    RingLater {
        channel: u64,
        size: (u32, u32),
    },
    Title(String),
    Address(String),
    Nav {
        loading: bool,
        can_back: bool,
        can_forward: bool,
    },
    /// the browser is gone, and Deckhand did not close it
    Closed,
    /// a popup the user (or an agent) asked for: it has a browser and a frame channel already
    Popup {
        popup: BrowserId,
        channel: u64,
        url: String,
        background: bool,
    },
    PopupBlocked(String),
    /// a DevTools message: a call's result (`call` > 0, `ok`), or an event (0, `method`)
    Devtools {
        call: i32,
        ok: bool,
        method: String,
        json: String,
    },
    /// cef_cursor_type_t
    Cursor(i32),
    Tooltip(String),
    ContextMenu {
        flags: i32,
        edit: i32,
        link: String,
    },
    /// an index into [`crate::polish::DIALOG_NAMES`]
    Dialog {
        kind: usize,
        message: String,
        default_text: String,
        origin: String,
    },
    DialogGone,
    Find {
        count: i32,
        active: i32,
        last: bool,
    },
    /// a download waits for [`Engine::download_answer`]
    DownloadAsks {
        id: u32,
        suggested: String,
    },
    /// 1 going, 2 done, 3 cancelled, 4 failed
    Download {
        id: u32,
        state: i32,
        received: i64,
        total: i64,
        path: String,
        quarantined: bool,
    },
    /// permission bits asked; 0: no longer
    Permission(u32, String),
    Crashed(i32),
    /// a main-frame navigation starts
    Navigated,
    /// a file chooser an agent's action opened was cancelled
    FileDialogCancelled,
}

/// Where the engine keeps its files, and what it may do.
#[derive(Clone, Debug)]
#[cfg_attr(not(dh_cef), allow(dead_code))] // only Chromium makes or reads them all
pub struct StartOptions {
    /// its folder in Deckhand's data dir
    pub root: std::path::PathBuf,
    pub shared_texture: bool,
    pub no_network: bool,
    /// deckhand-test://web/NAME serves this folder
    pub test_pages: Option<std::path::PathBuf>,
}

/// Every call is made on the main thread. A browser that is gone makes a call do nothing.
pub trait Engine {
    /// Built in, and not switched off.
    fn available(&self) -> bool {
        true
    }
    /// Its pages paint into frame rings.
    fn paints(&self) -> bool;
    /// Once; a failure is final.
    fn start(&self, options: &StartOptions) -> Result<(), String>;
    /// Browsers there is room for; `closing`: those that are closing counted too.
    fn free(&self, closing: bool) -> usize;
    fn open(&self, url: &str, size: (i32, i32), scale: f32, channel: u64) -> Option<BrowserId>;
    /// It exists (a popup's comes a little after its tab).
    fn ready(&self, id: BrowserId) -> bool;
    fn close(&self, id: BrowserId);
    fn resize(&self, id: BrowserId, size: (i32, i32), scale: f32);
    fn set_hidden(&self, id: BrowserId, hidden: bool);
    fn focus(&self, id: BrowserId, focused: bool);
    fn invalidate(&self, id: BrowserId);
    fn navigate(&self, id: BrowserId, url: &str);
    /// 0 back, 1 forward, 2 reload, 3 stop
    fn history(&self, id: BrowserId, what: i32);
    fn mouse_move(&self, id: BrowserId, at: (i32, i32), flags: i32, leave: bool);
    /// button: 0 left, 1 middle, 2 right
    fn mouse_click(&self, id: BrowserId, at: (i32, i32), flags: i32, button: i32, up: bool, count: i32);
    fn wheel(&self, id: BrowserId, at: (i32, i32), flags: i32, delta: (i32, i32));
    fn key(&self, id: BrowserId, kind: i32, code: i32, flags: i32, ch: u16);
    /// A DevTools protocol message. False: not sent.
    fn devtools(&self, id: BrowserId, json: &str) -> bool;
    /// 0 undo, 1 redo, 2 cut, 3 copy, 4 paste, 5 select all
    fn edit(&self, id: BrowserId, op: i32);
    fn dialog_answer(&self, id: BrowserId, ok: bool, text: &str) -> bool;
    /// text "": stop
    fn find(&self, id: BrowserId, text: &str, forward: bool, next: bool);
    fn zoom(&self, id: BrowserId) -> f64;
    fn set_zoom(&self, id: BrowserId, level: f64);
    /// None: refused
    fn download_answer(&self, id: BrowserId, download: u32, path: Option<&std::path::Path>) -> bool;
    fn download_cancel(&self, download: u32);
    fn permission_answer(&self, id: BrowserId, allow: bool) -> bool;
    /// at: inspect the element there
    fn devtools_show(&self, id: BrowserId, at: Option<(i32, i32)>) -> bool;
    fn devtools_open(&self, id: BrowserId) -> bool;
    fn devtools_close(&self, id: BrowserId);
    /// A file chooser the page opens is cancelled: an agent acts there.
    fn cancel_file_dialogs(&self, id: BrowserId, cancel: bool);
    /// The ring a channel's paints go into; None: it is gone.
    fn set_ring(&self, channel: u64, ring: Option<deckhand_surfaces::SurfaceSlot>);
    /// How often the clipboard changed. None: not known here.
    fn clipboard_count(&self) -> Option<isize> {
        None
    }
    /// Runs code in the page, for a scene script.
    #[cfg(feature = "test-hooks")]
    fn test_js(&self, _: BrowserId, _: &str) {}
    /// How the page was painted, for a scene script. None: how often the engine was pumped alone.
    #[cfg(feature = "test-hooks")]
    fn test_stats(&self, _: Option<BrowserId>) -> crate::script::PaintStats {
        crate::script::PaintStats::default()
    }
    /// Every browser closes and the engine stops. Blocks for 2 s at most.
    fn shutdown(&self);
}

/// No browser: every tab says so.
pub struct NoEngine;

#[rustfmt::skip]
impl Engine for NoEngine {
    fn available(&self) -> bool { false }
    fn paints(&self) -> bool { false }
    fn start(&self, _: &StartOptions) -> Result<(), String> { Err("not built in".into()) }
    fn free(&self, _: bool) -> usize { 0 }
    fn open(&self, _: &str, _: (i32, i32), _: f32, _: u64) -> Option<BrowserId> { None }
    fn ready(&self, _: BrowserId) -> bool { false }
    fn close(&self, _: BrowserId) {}
    fn resize(&self, _: BrowserId, _: (i32, i32), _: f32) {}
    fn set_hidden(&self, _: BrowserId, _: bool) {}
    fn focus(&self, _: BrowserId, _: bool) {}
    fn invalidate(&self, _: BrowserId) {}
    fn navigate(&self, _: BrowserId, _: &str) {}
    fn history(&self, _: BrowserId, _: i32) {}
    fn mouse_move(&self, _: BrowserId, _: (i32, i32), _: i32, _: bool) {}
    fn mouse_click(&self, _: BrowserId, _: (i32, i32), _: i32, _: i32, _: bool, _: i32) {}
    fn wheel(&self, _: BrowserId, _: (i32, i32), _: i32, _: (i32, i32)) {}
    fn key(&self, _: BrowserId, _: i32, _: i32, _: i32, _: u16) {}
    fn devtools(&self, _: BrowserId, _: &str) -> bool { false }
    fn edit(&self, _: BrowserId, _: i32) {}
    fn dialog_answer(&self, _: BrowserId, _: bool, _: &str) -> bool { false }
    fn find(&self, _: BrowserId, _: &str, _: bool, _: bool) {}
    fn zoom(&self, _: BrowserId) -> f64 { 0.0 }
    fn set_zoom(&self, _: BrowserId, _: f64) {}
    fn download_answer(&self, _: BrowserId, _: u32, _: Option<&std::path::Path>) -> bool { false }
    fn download_cancel(&self, _: u32) {}
    fn permission_answer(&self, _: BrowserId, _: bool) -> bool { false }
    fn devtools_show(&self, _: BrowserId, _: Option<(i32, i32)>) -> bool { false }
    fn devtools_open(&self, _: BrowserId) -> bool { false }
    fn devtools_close(&self, _: BrowserId) {}
    fn cancel_file_dialogs(&self, _: BrowserId, _: bool) {}
    fn set_ring(&self, _: u64, _: Option<deckhand_surfaces::SurfaceSlot>) {}
    fn shutdown(&self) {}
}

/// The engine this build has, and what it reports.
pub fn built_in() -> (std::rc::Rc<dyn Engine>, async_channel::Receiver<(BrowserId, Report)>) {
    #[cfg(dh_cef)]
    return crate::cef::engine();
    #[cfg(not(dh_cef))]
    (std::rc::Rc::new(NoEngine), async_channel::unbounded().1)
}

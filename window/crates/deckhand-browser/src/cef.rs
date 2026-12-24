//! Chromium, through the shim the Odin window uses too (src/native/cef_macos.m, cef_polish.inc).
//!
//! GPUI owns NSApp. At its start the shim gives the running application's class what Chromium
//! asks of NSApp (`CefAppProtocol`: `isHandlingSendEvent`, `setHandlingSendEvent:`, and a
//! `sendEvent:` that sets the flag); the application object stays GPUI's. The shim's message pump
//! is a timer on the main queue that Chromium itself arms, so there is none before the first
//! browser tab, nor work for a page that does nothing.
//!
//! The shim keeps no pointer of its caller's, so its callbacks find [`State`] in a thread local:
//! it, and all of CEF here, is the main thread's. A callback may come while GPUI updates an
//! entity: it only reports, or resizes a frame ring, which no GPUI call holds meanwhile.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::os::unix::ffi::OsStrExt as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;
use std::rc::Rc;
use std::time::Instant;

use deckhand_surfaces::SurfaceSlot;

use crate::engine::{BrowserId, Engine, NO_BROWSER, Report, StartOptions};
use crate::plan::{RING_SETTLE, ring_size};

const SLOTS: usize = 8;
/// A popup's frame channel, made before its tab: past every tab id.
const POPUP_CHANNEL: u64 = 1 << 63;

#[repr(C)]
struct Callbacks {
    painted: extern "C" fn(c_int, c_int, c_int, c_int, *mut c_void),
    ring: extern "C" fn(u64, c_int, c_int) -> c_int,
    title: extern "C" fn(c_int, *const c_char),
    loading: extern "C" fn(c_int, c_int),
    closed: extern "C" fn(c_int),
    log: extern "C" fn(*const c_char),
    address: extern "C" fn(c_int, *const c_char),
    nav: extern "C" fn(c_int, c_int, c_int, c_int),
    popup: extern "C" fn(c_int, c_int, *const c_char, c_int, c_int) -> u64,
}

#[repr(C)]
struct PolishCallbacks {
    cursor: extern "C" fn(c_int, c_int),
    tooltip: extern "C" fn(c_int, *const c_char),
    context_menu: extern "C" fn(c_int, c_int, c_int, *const c_char),
    dialog: extern "C" fn(c_int, c_int, *const c_char, *const c_char, *const c_char),
    find: extern "C" fn(c_int, c_int, c_int, c_int, c_int),
    download_path: extern "C" fn(c_int, u32, *const c_char, *const c_char, *mut c_char, c_int) -> c_int,
    download: extern "C" fn(c_int, u32, c_int, i64, i64, *const c_char, c_int),
    permission: extern "C" fn(c_int, u32, *const c_char),
    crashed: extern "C" fn(c_int, c_int),
    navigated: extern "C" fn(c_int),
    file_dialog: extern "C" fn(c_int) -> c_int,
}

type DevtoolsFn = extern "C" fn(c_int, c_int, c_int, *const c_char, *const u8, usize);

unsafe extern "C" {
    fn dh_cef_start(device: *mut c_void, root: *const c_char, log: *const c_char, shared: c_int, offline: c_int, callbacks: *const Callbacks) -> c_int;
    fn dh_cef_running() -> c_int;
    fn dh_cef_open(url: *const c_char, w: c_int, h: c_int, scale: f32, channel: u64) -> c_int;
    fn dh_cef_resize(id: c_int, w: c_int, h: c_int, scale: f32);
    fn dh_cef_set_hidden(id: c_int, hidden: c_int);
    fn dh_cef_focus(id: c_int, focused: c_int);
    fn dh_cef_invalidate(id: c_int);
    fn dh_cef_mouse_move(id: c_int, x: c_int, y: c_int, mods: c_int, leave: c_int);
    fn dh_cef_mouse_click(id: c_int, x: c_int, y: c_int, mods: c_int, button: c_int, up: c_int, count: c_int);
    fn dh_cef_wheel(id: c_int, x: c_int, y: c_int, mods: c_int, dx: c_int, dy: c_int);
    fn dh_cef_key(id: c_int, kind: c_int, code: c_int, mods: c_int, ch: u16, unmodified: u16);
    fn dh_cef_ready(id: c_int) -> c_int;
    fn dh_cef_free_slots(closing: c_int) -> c_int;
    fn dh_cef_navigate(id: c_int, url: *const c_char);
    fn dh_cef_history(id: c_int, what: c_int);
    fn dh_cef_test_scheme(root: *const c_char) -> c_int;
    fn dh_cef_close(id: c_int);
    fn dh_cef_shutdown();
    fn dh_cef_devtools_callback(f: DevtoolsFn);
    fn dh_cef_devtools_send(id: c_int, json: *const u8, len: usize) -> c_int;
    fn dh_cef_polish_callbacks_set(callbacks: *const PolishCallbacks);
    fn dh_cef_edit(id: c_int, op: c_int);
    fn dh_cef_dialog_answer(id: c_int, ok: c_int, text: *const c_char) -> c_int;
    fn dh_cef_find(id: c_int, text: *const c_char, forward: c_int, next: c_int);
    fn dh_cef_find_stop(id: c_int);
    fn dh_cef_zoom_get(id: c_int) -> f64;
    fn dh_cef_zoom_set(id: c_int, level: f64);
    fn dh_cef_download_cancel(download: u32);
    fn dh_cef_download_answer(id: c_int, download: u32, path: *const c_char) -> c_int;
    fn dh_cef_permission_answer(id: c_int, allow: c_int) -> c_int;
    fn dh_cef_devtools_show(id: c_int, x: c_int, y: c_int) -> c_int;
    fn dh_cef_devtools_open(id: c_int) -> c_int;
    fn dh_cef_devtools_close(id: c_int);
    #[cfg(feature = "test-hooks")]
    fn dh_cef_exec_js(id: c_int, code: *const c_char);
    #[cfg(feature = "test-hooks")]
    fn dh_cef_stats(id: c_int, gpu: *mut u64, cpu: *mut u64, first_paint_ms: *mut f64, pumps: *mut u64, dropped: *mut u64);
}

struct Ring {
    slot: SurfaceSlot,
    made: Option<Instant>,
}

#[derive(Default)]
struct State {
    reports: RefCell<Option<async_channel::Sender<(BrowserId, Report)>>>,
    generations: [Cell<u32>; SLOTS + 1],
    rings: RefCell<HashMap<u64, Ring>>,
    popups: Cell<u64>,
    /// slots whose file choosers are cancelled
    no_file_dialogs: [Cell<bool>; SLOTS + 1],
}

thread_local! {
    static STATE: State = State::default();
}

fn slot_index(id: c_int) -> Option<usize> {
    usize::try_from(id).ok().filter(|i| (1..=SLOTS).contains(i))
}

fn current(id: c_int) -> Option<BrowserId> {
    let i = slot_index(id)?;
    Some(BrowserId { slot: id, generation: STATE.with(|s| s.generations[i].get()) })
}

fn report(id: c_int, report: Report) {
    let Some(id) = current(id) else { return };
    STATE.with(|s| {
        if let Some(reports) = &*s.reports.borrow() {
            let _ = reports.try_send((id, report));
        }
    });
}

/// A download outlives its tab: it is known by its own id.
fn report_download(id: c_int, report: Report) {
    let id = current(id).unwrap_or(NO_BROWSER);
    STATE.with(|s| {
        if let Some(reports) = &*s.reports.borrow() {
            let _ = reports.try_send((id, report));
        }
    });
}

/// What was in the slot is over: anything it still says is about no tab.
fn retire(id: c_int) {
    if let Some(i) = slot_index(id) {
        STATE.with(|s| {
            s.generations[i].update(|g| g.wrapping_add(1));
            s.no_file_dialogs[i].set(false);
        });
    }
}

/// SAFETY (every callback's strings): the shim passes NUL-terminated UTF-8, or null, that lives as
/// long as the call.
fn text(s: *const c_char) -> String {
    if s.is_null() { String::new() } else { unsafe { CStr::from_ptr(s) }.to_string_lossy().into_owned() }
}

fn c_text(s: &str) -> CString {
    CString::new(s.split('\0').next().unwrap_or_default()).unwrap_or_default()
}

fn size(w: c_int, h: c_int) -> (u32, u32) {
    (w.max(0).cast_unsigned(), h.max(0).cast_unsigned())
}

extern "C" fn on_painted(id: c_int, w: c_int, h: c_int, _: c_int, _: *mut c_void) {
    let (w, h) = size(w, h);
    report(id, Report::Painted(w, h));
}

/// A ring for a paint of w x h px, now, unless one was made a moment ago (a drag). 1: made.
extern "C" fn on_ring(channel: u64, w: c_int, h: c_int) -> c_int {
    let (w, h) = size(w, h);
    let made = STATE.with(|s| {
        let mut rings = s.rings.borrow_mut();
        rings.get_mut(&channel).is_some_and(|ring| {
            if ring.made.is_some_and(|at| at.elapsed() < RING_SETTLE) {
                return false;
            }
            ring.made = Some(Instant::now());
            let mut frames = ring.slot.ring_mut();
            let scale = frames.size().map_or(1.0, |(.., scale)| scale);
            frames.resize(ring_size(w), ring_size(h), scale)
        })
    });
    if !made {
        // the shim says no browser, only its channel; the tab knows its own
        STATE.with(|s| {
            if let Some(reports) = &*s.reports.borrow() {
                let _ = reports.try_send((NO_BROWSER, Report::RingLater { channel, size: (w, h) }));
            }
        });
    }
    c_int::from(made)
}

extern "C" fn on_title(id: c_int, title: *const c_char) {
    report(id, Report::Title(text(title)));
}
extern "C" fn on_loading(_: c_int, _: c_int) {} // on_nav says it too
extern "C" fn on_closed(id: c_int) {
    report(id, Report::Closed);
    retire(id);
}
extern "C" fn on_log(line: *const c_char) {
    eprintln!("[browser] {}", text(line));
}
extern "C" fn on_address(id: c_int, url: *const c_char) {
    report(id, Report::Address(text(url)));
}
extern "C" fn on_nav(id: c_int, loading: c_int, back: c_int, forward: c_int) {
    report(id, Report::Nav { loading: loading != 0, can_back: back != 0, can_forward: forward != 0 });
}

/// The popup's browser and frame channel are taken now; its tab is the core's to make, and comes
/// later (`window.opener` keeps working, and nothing waits here).
extern "C" fn on_popup(opener: c_int, slot: c_int, url: *const c_char, gesture: c_int, background: c_int) -> u64 {
    let url = text(url);
    if gesture == 0 {
        report(opener, Report::PopupBlocked(url));
        return 0;
    }
    let Some(popup) = current(slot) else {
        eprintln!("[browser] popup refused: no browser slot left ({})", crate::text::redacted(&url));
        return 0;
    };
    let channel = STATE.with(|s| {
        s.popups.set(s.popups.get() + 1);
        POPUP_CHANNEL | s.popups.get()
    });
    report(opener, Report::Popup { popup, channel, url, background: background != 0 });
    channel
}

extern "C" fn on_devtools(id: c_int, call: c_int, ok: c_int, method: *const c_char, json: *const u8, len: usize) {
    // SAFETY: `len` readable bytes that live as long as the call
    let json = if json.is_null() || len == 0 { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(json, len) }).into_owned() };
    report(id, Report::Devtools { call, ok: ok != 0, method: text(method), json });
}

extern "C" fn on_cursor(id: c_int, kind: c_int) {
    report(id, Report::Cursor(kind));
}
extern "C" fn on_tooltip(id: c_int, tip: *const c_char) {
    report(id, Report::Tooltip(text(tip)));
}
extern "C" fn on_menu(id: c_int, flags: c_int, edit: c_int, link: *const c_char) {
    report(id, Report::ContextMenu { flags, edit, link: text(link) });
}
extern "C" fn on_dialog(id: c_int, kind: c_int, message: *const c_char, default_text: *const c_char, origin: *const c_char) {
    report(id, usize::try_from(kind).map_or(Report::DialogGone, |kind| Report::Dialog { kind: kind.min(4), message: text(message), default_text: text(default_text), origin: text(origin) }));
}
extern "C" fn on_find(id: c_int, _: c_int, count: c_int, active: c_int, last: c_int) {
    report(id, Report::Find { count, active, last: last != 0 });
}
/// Always held: the tab decides (at once if the user's click started it) and answers.
extern "C" fn on_download_path(id: c_int, download: u32, suggested: *const c_char, _: *const c_char, _: *mut c_char, _: c_int) -> c_int {
    report(id, Report::DownloadAsks { id: download, suggested: text(suggested) });
    2
}
extern "C" fn on_download(id: c_int, download: u32, state: c_int, received: i64, total: i64, path: *const c_char, quarantined: c_int) {
    report_download(id, Report::Download { id: download, state, received, total, path: text(path), quarantined: quarantined != 0 });
}
extern "C" fn on_permission(id: c_int, what: u32, origin: *const c_char) {
    report(id, Report::Permission(what, text(origin)));
}
extern "C" fn on_crashed(id: c_int, status: c_int) {
    report(id, Report::Crashed(status));
}
extern "C" fn on_navigated(id: c_int) {
    report(id, Report::Navigated);
}
extern "C" fn on_file_dialog(id: c_int) -> c_int {
    let cancel = slot_index(id).is_some_and(|i| STATE.with(|s| s.no_file_dialogs[i].get()));
    if cancel {
        report(id, Report::FileDialogCancelled);
    }
    c_int::from(cancel)
}

struct Cef;

pub fn engine() -> (Rc<dyn Engine>, async_channel::Receiver<(BrowserId, Report)>) {
    let (tx, rx) = async_channel::unbounded();
    STATE.with(|s| *s.reports.borrow_mut() = Some(tx));
    (Rc::new(Cef), rx)
}

/// The slot, if its browser is still this one.
fn live(id: BrowserId) -> Option<c_int> {
    (current(id.slot) == Some(id)).then_some(id.slot)
}

/// Chromium's RLZ pings Google for its brand code. It has no switch, only a delay in the profile's
/// preferences, read once at the start: ten years (docs/BROWSER.md §2.3).
fn rlz_off(profile: &Path) -> std::io::Result<()> {
    const TEN_YEARS: i64 = 10 * 365 * 24 * 3600;
    let dir = profile.join("Default");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("Preferences");
    let mut preferences = match std::fs::read(&path) {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes).ok().filter(|v| v.is_object()).ok_or_else(|| std::io::Error::other("the profile's Preferences do not parse"))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => serde_json::json!({}),
        Err(e) => return Err(e),
    };
    if preferences["rlz_ping_delay"] == TEN_YEARS {
        return Ok(());
    }
    preferences["rlz_ping_delay"] = TEN_YEARS.into();
    let tmp = dir.join(format!("Preferences.deckhand-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    let written = std::io::Write::write_all(&mut file, preferences.to_string().as_bytes()).and_then(|()| std::fs::rename(&tmp, &path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).unwrap_or_default()
}

// SAFETY, for every call of the shim below: it is made on the main thread (the engine is not Send,
// and is made and kept by the UI's entities), with a slot the shim checks itself, and with
// NUL-terminated strings that outlive the call; the shim copies what it keeps.
impl Engine for Cef {
    fn paints(&self) -> bool {
        true
    }

    fn start(&self, options: &StartOptions) -> Result<(), String> {
        if unsafe { dh_cef_running() } != 0 {
            return Ok(());
        }
        let device = gpui_platform_apple::deckhand_metal::metal_handles().ok_or("no window has drawn yet")?.device;
        let profile = options.root.join("profile");
        std::fs::create_dir_all(&profile).map_err(|e| format!("its profile folder: {e}"))?;
        // the profile's cookies are protected by file permissions alone: only the user may enter it
        for dir in [&options.root, &profile] {
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700)).map_err(|e| format!("its profile folder: {e}"))?;
        }
        if let Err(e) = rlz_off(&profile) {
            eprintln!("[browser] RLZ delay not set: {e}");
        }
        let callbacks = Callbacks { painted: on_painted, ring: on_ring, title: on_title, loading: on_loading, closed: on_closed, log: on_log, address: on_address, nav: on_nav, popup: on_popup };
        let polish = PolishCallbacks {
            cursor: on_cursor,
            tooltip: on_tooltip,
            context_menu: on_menu,
            dialog: on_dialog,
            find: on_find,
            download_path: on_download_path,
            download: on_download,
            permission: on_permission,
            crashed: on_crashed,
            navigated: on_navigated,
            file_dialog: on_file_dialog,
        };
        let (root, log) = (c_path(&profile), c_path(&options.root.join("cef.log")));
        let started = unsafe {
            dh_cef_polish_callbacks_set(&polish);
            dh_cef_devtools_callback(on_devtools);
            dh_cef_start(device, root.as_ptr(), log.as_ptr(), c_int::from(options.shared_texture), c_int::from(options.no_network), &callbacks)
        };
        if started == 0 {
            return Err("it did not start (see the log)".into());
        }
        if let Some(pages) = &options.test_pages
            && unsafe { dh_cef_test_scheme(c_path(pages).as_ptr()) } == 0
        {
            eprintln!("[browser] deckhand-test:// not registered");
        }
        Ok(())
    }

    fn free(&self, closing: bool) -> usize {
        usize::try_from(unsafe { dh_cef_free_slots(c_int::from(closing)) }).unwrap_or(0)
    }

    fn open(&self, url: &str, (w, h): (i32, i32), scale: f32, channel: u64) -> Option<BrowserId> {
        current(unsafe { dh_cef_open(c_text(url).as_ptr(), w, h, scale, channel) })
    }

    fn ready(&self, id: BrowserId) -> bool {
        live(id).is_some_and(|id| unsafe { dh_cef_ready(id) } != 0)
    }

    fn close(&self, id: BrowserId) {
        if let Some(slot) = live(id) {
            retire(slot);
            unsafe { dh_cef_close(slot) }
        }
    }

    fn resize(&self, id: BrowserId, (w, h): (i32, i32), scale: f32) {
        live(id).inspect(|id| unsafe { dh_cef_resize(*id, w, h, scale) });
    }

    fn set_hidden(&self, id: BrowserId, hidden: bool) {
        live(id).inspect(|id| unsafe { dh_cef_set_hidden(*id, c_int::from(hidden)) });
    }

    fn focus(&self, id: BrowserId, focused: bool) {
        live(id).inspect(|id| unsafe { dh_cef_focus(*id, c_int::from(focused)) });
    }

    fn invalidate(&self, id: BrowserId) {
        live(id).inspect(|id| unsafe { dh_cef_invalidate(*id) });
    }

    fn navigate(&self, id: BrowserId, url: &str) {
        live(id).inspect(|id| unsafe { dh_cef_navigate(*id, c_text(url).as_ptr()) });
    }

    fn history(&self, id: BrowserId, what: i32) {
        live(id).inspect(|id| unsafe { dh_cef_history(*id, what) });
    }

    fn mouse_move(&self, id: BrowserId, (x, y): (i32, i32), flags: i32, leave: bool) {
        live(id).inspect(|id| unsafe { dh_cef_mouse_move(*id, x, y, flags, c_int::from(leave)) });
    }

    fn mouse_click(&self, id: BrowserId, (x, y): (i32, i32), flags: i32, button: i32, up: bool, count: i32) {
        live(id).inspect(|id| unsafe { dh_cef_mouse_click(*id, x, y, flags, button, c_int::from(up), count) });
    }

    fn wheel(&self, id: BrowserId, (x, y): (i32, i32), flags: i32, (dx, dy): (i32, i32)) {
        live(id).inspect(|id| unsafe { dh_cef_wheel(*id, x, y, flags, dx, dy) });
    }

    fn key(&self, id: BrowserId, kind: i32, code: i32, flags: i32, ch: u16) {
        live(id).inspect(|id| unsafe { dh_cef_key(*id, kind, code, flags, ch, ch) });
    }

    fn devtools(&self, id: BrowserId, json: &str) -> bool {
        live(id).is_some_and(|id| unsafe { dh_cef_devtools_send(id, json.as_ptr(), json.len()) } != 0)
    }

    fn edit(&self, id: BrowserId, op: i32) {
        live(id).inspect(|id| unsafe { dh_cef_edit(*id, op) });
    }

    fn dialog_answer(&self, id: BrowserId, ok: bool, text: &str) -> bool {
        live(id).is_some_and(|id| unsafe { dh_cef_dialog_answer(id, c_int::from(ok), c_text(text).as_ptr()) } != 0)
    }

    fn find(&self, id: BrowserId, text: &str, forward: bool, next: bool) {
        live(id).inspect(|id| unsafe {
            if text.is_empty() {
                dh_cef_find_stop(*id);
            } else {
                dh_cef_find(*id, c_text(text).as_ptr(), c_int::from(forward), c_int::from(next));
            }
        });
    }

    fn zoom(&self, id: BrowserId) -> f64 {
        live(id).map_or(0.0, |id| unsafe { dh_cef_zoom_get(id) })
    }

    fn set_zoom(&self, id: BrowserId, level: f64) {
        live(id).inspect(|id| unsafe { dh_cef_zoom_set(*id, level) });
    }

    fn download_answer(&self, id: BrowserId, download: u32, path: Option<&Path>) -> bool {
        let path = path.map(c_path);
        live(id).is_some_and(|id| unsafe { dh_cef_download_answer(id, download, path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr())) } != 0)
    }

    fn download_cancel(&self, download: u32) {
        unsafe { dh_cef_download_cancel(download) }
    }

    fn permission_answer(&self, id: BrowserId, allow: bool) -> bool {
        live(id).is_some_and(|id| unsafe { dh_cef_permission_answer(id, c_int::from(allow)) } != 0)
    }

    fn devtools_show(&self, id: BrowserId, at: Option<(i32, i32)>) -> bool {
        let (x, y) = at.unwrap_or((-1, -1));
        live(id).is_some_and(|id| unsafe { dh_cef_devtools_show(id, x, y) } != 0)
    }

    fn devtools_open(&self, id: BrowserId) -> bool {
        live(id).is_some_and(|id| unsafe { dh_cef_devtools_open(id) } != 0)
    }

    fn devtools_close(&self, id: BrowserId) {
        live(id).inspect(|id| unsafe { dh_cef_devtools_close(*id) });
    }

    fn cancel_file_dialogs(&self, id: BrowserId, cancel: bool) {
        if let Some(i) = live(id).and_then(slot_index) {
            STATE.with(|s| s.no_file_dialogs[i].set(cancel));
        }
    }

    fn set_ring(&self, channel: u64, ring: Option<SurfaceSlot>) {
        STATE.with(|s| {
            let mut rings = s.rings.borrow_mut();
            match ring {
                Some(slot) => drop(rings.insert(channel, Ring { slot, made: None })),
                None => drop(rings.remove(&channel)),
            }
        });
    }

    fn clipboard_count(&self) -> Option<isize> {
        // SAFETY: NSPasteboard's class method and accessor, on the main thread
        unsafe {
            let board: *mut objc2::runtime::AnyObject = objc2::msg_send![objc2::class!(NSPasteboard), generalPasteboard];
            (!board.is_null()).then(|| objc2::msg_send![board, changeCount])
        }
    }

    #[cfg(feature = "test-hooks")]
    fn test_js(&self, id: BrowserId, code: &str) {
        live(id).inspect(|id| unsafe { dh_cef_exec_js(*id, c_text(code).as_ptr()) });
    }

    #[cfg(feature = "test-hooks")]
    fn test_stats(&self, id: Option<BrowserId>) -> crate::script::PaintStats {
        let mut s = crate::script::PaintStats::default();
        // SAFETY: five numbers, written before it returns
        unsafe { dh_cef_stats(id.and_then(live).unwrap_or(0), &mut s.gpu, &mut s.cpu, &mut s.first_ms, &mut s.pumps, &mut s.dropped) };
        s
    }

    fn shutdown(&self) {
        unsafe { dh_cef_shutdown() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Off the app bundle there is no framework to load: starting says so, and nothing else of the
    // shim needs one.
    #[test]
    fn without_a_framework_every_call_is_harmless() {
        let (engine, reports) = engine();
        assert!(engine.available() && engine.paints());
        assert_eq!((engine.free(false), engine.free(true)), (SLOTS, SLOTS));
        assert_eq!(engine.open("about:blank", (10, 10), 1.0, 1), None);
        let id = BrowserId { slot: 1, generation: 0 };
        assert!(!engine.ready(id) && !engine.devtools(id, "{}") && !engine.dialog_answer(id, true, "") && !engine.permission_answer(id, true));
        engine.close(id);
        assert_eq!(live(id), None, "a closed browser's id is never its slot's next one's");
        engine.shutdown();
        assert!(reports.try_recv().is_err());
    }

    #[test]
    fn a_slots_late_reports_are_the_old_browsers() {
        let (_engine, reports) = engine();
        on_title(3, c"old".as_ptr());
        on_closed(3);
        on_title(3, c"new".as_ptr());
        let got: Vec<_> = std::iter::from_fn(|| reports.try_recv().ok()).collect();
        assert_eq!(got.iter().map(|(_, r)| r.clone()).collect::<Vec<_>>(), [Report::Title("old".into()), Report::Closed, Report::Title("new".into())]);
        assert!(got[0].0 == got[1].0 && got[1].0 != got[2].0);
        // a popup with no gesture, and one with no slot left, get nothing
        assert_eq!(on_popup(1, 2, c"https://a.b".as_ptr(), 0, 0), 0);
        assert_eq!(on_popup(1, 0, c"https://a.b".as_ptr(), 1, 0), 0);
        let channel = on_popup(1, 2, c"https://a.b".as_ptr(), 1, 1);
        assert!(channel > POPUP_CHANNEL);
        assert!(matches!(reports.try_recv().unwrap().1, Report::PopupBlocked(_)));
        assert!(matches!(reports.try_recv().unwrap().1, Report::Popup { background: true, .. }));
    }

    #[test]
    fn file_choosers_are_cancelled_only_under_an_agent() {
        let (engine, reports) = engine();
        let id = current(4).unwrap();
        assert_eq!(on_file_dialog(4), 0);
        engine.cancel_file_dialogs(id, true);
        assert_eq!(on_file_dialog(4), 1);
        assert_eq!(reports.try_recv().unwrap(), (id, Report::FileDialogCancelled));
        engine.close(id);
        assert_eq!(on_file_dialog(4), 0);
    }

    #[test]
    fn the_rlz_delay_keeps_the_other_preferences() {
        let dir = tempfile::tempdir().unwrap();
        rlz_off(dir.path()).unwrap();
        let path = dir.path().join("Default/Preferences");
        std::fs::write(&path, r#"{"a":1}"#).unwrap();
        rlz_off(dir.path()).unwrap();
        assert_eq!(serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path).unwrap()).unwrap(), serde_json::json!({"a": 1, "rlz_ping_delay": 315360000}));
        std::fs::write(&path, "nope").unwrap();
        assert!(rlz_off(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "nope", "never overwritten");
    }
}

use std::cell::RefCell;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui_kit::{Bounds, Pixels, Window};
use gpui_platform_apple::deckhand_metal::{MetalHandles, PostCommitGuard, metal_handles, register_post_commit_hook};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::CFRetained;
use objc2_core_video::{CVPixelBuffer, CVPixelBufferCreateWithIOSurface, kCVReturnSuccess};
use objc2_io_surface::IOSurfaceRef;
use objc2_metal::MTLTexture;

use super::{Acquired, Poll};

mod ffi {
    use super::*;

    unsafe extern "C" {
        pub fn dh_frames_serve_start(mtl_device: *mut c_void) -> c_int;
        pub fn dh_frames_service() -> *const c_char;
        pub fn dh_frames_device_id() -> u64;
        pub fn dh_frames_chan_open(tab_id: u64, key: *const u8, pgid: c_int, sid: c_int) -> c_int;
        pub fn dh_frames_chan_set_proc(tab_id: u64, pgid: c_int, sid: c_int);
        pub fn dh_frames_chan_key(tab_id: u64, out: *mut u8) -> c_int;
        pub fn dh_frames_chan_stop(tab_id: u64);
        pub fn dh_frames_chan_close(tab_id: u64);
        pub fn dh_frames_ring_new(tab_id: u64, w: c_int, h: c_int, scale: f32) -> u32;
        pub fn dh_frames_ring_free(tab_id: u64, generation: u32, keep_slot: c_int);
        pub fn dh_frames_slot_texture(tab_id: u64, generation: u32, slot: c_int) -> *mut c_void;
        pub fn dh_frames_poll(tab_id: u64, out: *mut Poll) -> c_int;
        pub fn dh_frames_release_now(tab_id: u64, generation: u32, slot: u32);
        pub fn dh_frames_retire(tab_id: u64, generation: u32, slot: u32);
        pub fn dh_frames_shown(tab_id: u64, recv_ms: f64);
        pub fn dh_frames_committed(mtl_queue: *mut c_void);
        pub fn dh_frames_latency(tab_id: u64, out: *mut f64, cap: c_int) -> c_int;
        pub fn dh_frames_read(tab_id: u64, generation: u32, slot: c_int, x: c_int, y: c_int, w: c_int, h: c_int, dst: *mut u8) -> c_int;
        pub fn dh_frames_surface_count(tab_id: u64) -> c_int;
        pub fn dh_frames_surface_total() -> c_int;
        pub fn dh_frames_surface_total_local() -> c_int;
        pub fn dh_frames_peers() -> c_int;
        pub fn dh_frames_local_open(tab_id: u64, mtl_device: *mut c_void) -> c_int;
        pub fn dh_frames_local_acquire(tab_id: u64, w: c_int, h: c_int, generation: *mut u32, slot: *mut c_int, texture: *mut *mut c_void, surface: *mut *mut c_void) -> c_int;
        pub fn dh_frames_local_unacquire(tab_id: u64, generation: u32, slot: c_int);
        pub fn dh_frames_local_slot_state(tab_id: u64, generation: u32, slot: c_int) -> c_int;
        pub fn dh_frames_local_frame(tab_id: u64, generation: u32, slot: c_int, seq: u64, w: c_int, h: c_int) -> c_int;
        pub fn dh_frames_test_track(on: c_int, lag_ms: c_int);
        pub fn dh_frames_sampled(tex: *mut c_void);
        pub fn dh_frames_inflight_writes() -> u64;
        // libSystem's
        pub fn arc4random_buf(buf: *mut c_void, n: usize);
    }
}

fn int(v: u32) -> c_int {
    c_int::try_from(v).unwrap_or(c_int::MAX)
}

/// GPUI's device and queue, once a window's renderer exists, with RELEASE hooked to its frames:
/// `dh_frames_committed` runs after each frame's commit(), and its own empty command buffer on the
/// same queue then completes only after that frame's sampling did.
fn metal() -> Option<MetalHandles> {
    static HOOK: OnceLock<PostCommitGuard> = OnceLock::new();
    let handles = metal_handles()?;
    HOOK.get_or_init(|| {
        // SAFETY: the hook gets the live id<MTLCommandQueue> of the frame, on the thread that
        // draws, which is the one that queues what to release (dh_frames_retire).
        register_post_commit_hook(|queue| unsafe {
            COMMITS.fetch_add(1, Ordering::Relaxed);
            DRAWN.with_borrow_mut(|drawn| {
                for d in drawn.drain(..) {
                    ffi::dh_frames_sampled(d.texture);
                    if let Some(recv_ms) = d.arrived {
                        ffi::dh_frames_shown(d.tab_id, recv_ms);
                    }
                }
            });
            ffi::dh_frames_committed(queue)
        })
    });
    Some(handles)
}

static COMMITS: AtomicU64 = AtomicU64::new(0);

struct Drawn {
    tab_id: u64,
    /// only its address, for [`test_track`]
    texture: *mut c_void,
    /// when its frame arrived, if this is the first scene that has it
    arrived: Option<f64>,
}

thread_local! {
    /// What the scenes drawn since the last commit show, a slot per tab. The native side hears of
    /// it at the commit only: a draw nothing commits puts nothing on the GPU or on screen.
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
}

/// The scene being built samples the tab's slot.
pub fn drawn(tab_id: u64, buffer: &PixelBuffer, arrived: Option<f64>) {
    DRAWN.with_borrow_mut(|drawn| {
        if !drawn.iter().any(|d| d.tab_id == tab_id) {
            drawn.push(Drawn { tab_id, texture: buffer.texture, arrived });
        }
    });
}

/// The slot drawn for the tab since the last commit is replaced: no scene has it any more.
pub fn undrawn(tab_id: u64) {
    DRAWN.with_borrow_mut(|drawn| drawn.retain(|d| d.tab_id != tab_id));
}

/// Frames committed so far, by any window.
pub fn commits() -> u64 {
    COMMITS.load(Ordering::Relaxed)
}

/// Checks the service in (once per process). None: no renderer yet. Some(false): refused, for good.
pub fn start() -> Option<bool> {
    let handles = metal()?;
    // SAFETY: the id<MTLDevice> is retained for the life of the process.
    Some(unsafe { ffi::dh_frames_serve_start(handles.device) } == 1)
}

pub fn service() -> (String, u64) {
    // SAFETY: a NUL-terminated static buffer, written before start() returned.
    unsafe { (CStr::from_ptr(ffi::dh_frames_service()).to_string_lossy().into_owned(), ffi::dh_frames_device_id()) }
}

/// Opens the tab's channel, or resets it for a new process, with a fresh random key.
pub fn chan_open(tab_id: u64) -> bool {
    let mut key = [0u8; 32];
    // SAFETY: arc4random_buf fills the 32 bytes, chan_open copies them. pgid and sid 0 match no sender.
    unsafe {
        ffi::arc4random_buf(key.as_mut_ptr().cast(), key.len());
        ffi::dh_frames_chan_open(tab_id, key.as_ptr(), 0, 0) == 1
    }
}

pub fn chan_key(tab_id: u64) -> Option<[u8; 32]> {
    let mut key = [0u8; 32];
    // SAFETY: writes 32 bytes.
    (unsafe { ffi::dh_frames_chan_key(tab_id, key.as_mut_ptr()) } == 1).then_some(key)
}

pub fn chan_set_proc(tab_id: u64, pid: i32) {
    // SAFETY: plain values. The child leads its own group and session: both are its pid.
    unsafe { ffi::dh_frames_chan_set_proc(tab_id, pid, pid) }
}

pub fn chan_stop(tab_id: u64) {
    // SAFETY: as above.
    unsafe { ffi::dh_frames_chan_stop(tab_id) }
}

pub fn chan_close(tab_id: u64) {
    // SAFETY: frees only the channel's own references to its surfaces.
    unsafe { ffi::dh_frames_chan_close(tab_id) }
}

/// A new ring; 0: no room, or no memory.
pub fn ring_new(tab_id: u64, w: u32, h: u32, scale: f32) -> u32 {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_ring_new(tab_id, int(w), int(h), scale) }
}

pub fn ring_free(tab_id: u64, generation: u32, keep: Option<u32>) {
    // SAFETY: as chan_close.
    unsafe { ffi::dh_frames_ring_free(tab_id, generation, keep.map_or(-1, int)) }
}

pub fn poll(tab_id: u64) -> Option<Poll> {
    let mut out = Poll::default();
    // SAFETY: Poll is dh_frames_poll_t, field for field.
    (unsafe { ffi::dh_frames_poll(tab_id, &mut out) } == 1).then_some(out)
}

pub fn release_now(tab_id: u64, generation: u32, slot: u32) {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_release_now(tab_id, generation, slot) }
}

pub fn retire(tab_id: u64, generation: u32, slot: u32) {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_retire(tab_id, generation, slot) }
}

/// Posts the RELEASEs of what was retired behind every frame committed so far, with no frame of the
/// window's own to do it. Never while a window draws.
pub fn flush() {
    if let Some(handles) = metal() {
        // SAFETY: the id<MTLCommandQueue> is retained for the life of the process.
        unsafe { ffi::dh_frames_committed(handles.command_queue) }
    }
}

pub fn latency(tab_id: u64) -> Vec<f64> {
    let mut out = vec![0.0; 512];
    // SAFETY: writes at most `cap` doubles.
    let n = unsafe { ffi::dh_frames_latency(tab_id, out.as_mut_ptr(), 512) };
    out.truncate(usize::try_from(n).unwrap_or(0));
    out
}

/// BGRA rows of a slot's rect, which must lie inside it.
pub fn read(tab_id: u64, generation: u32, slot: u32, [x, y, w, h]: [u32; 4]) -> Option<Vec<u8>> {
    let mut out = vec![0u8; w as usize * h as usize * 4];
    // SAFETY: writes h rows of w * 4 bytes, or nothing when the rect is not inside the surface.
    (unsafe { ffi::dh_frames_read(tab_id, generation, int(slot), int(x), int(y), int(w), int(h), out.as_mut_ptr()) } == 1).then_some(out)
}

pub fn surface_count(tab_id: u64) -> usize {
    // SAFETY: plain values.
    usize::try_from(unsafe { ffi::dh_frames_surface_count(tab_id) }).unwrap_or(0)
}

/// (surfaces of app tabs, surfaces of local channels, send rights to apps) alive in this process.
pub fn totals() -> (usize, usize, usize) {
    // SAFETY: plain values.
    let n = unsafe { [ffi::dh_frames_surface_total(), ffi::dh_frames_surface_total_local(), ffi::dh_frames_peers()] };
    let [a, b, c] = n.map(|n| usize::try_from(n).unwrap_or(0));
    (a, b, c)
}

/// None: no renderer yet.
pub fn local_open(tab_id: u64) -> Option<bool> {
    let handles = metal()?;
    // SAFETY: as start().
    Some(unsafe { ffi::dh_frames_local_open(tab_id, handles.device) } == 1)
}

/// [`local_open`] on the default GPU, for tests without a window.
#[cfg(test)]
pub fn test_local_open(tab_id: u64) -> bool {
    unsafe extern "C" {
        fn dh_frames_device_for(registry_id: u64) -> *mut c_void;
    }
    // SAFETY: a retained id<MTLDevice>, never released.
    unsafe { ffi::dh_frames_local_open(tab_id, dh_frames_device_for(0)) == 1 }
}

pub fn local_acquire(tab_id: u64, w: u32, h: u32) -> Acquired {
    let (mut generation, mut slot, mut texture, mut surface) = (0, 0, ptr::null_mut(), ptr::null_mut());
    // SAFETY: four out-pointers, written only when it answers 1.
    match unsafe { ffi::dh_frames_local_acquire(tab_id, int(w), int(h), &mut generation, &mut slot, &mut texture, &mut surface) } {
        1 => Acquired::Slot { generation, slot: slot as u32, surface, texture },
        0 => Acquired::NeedsRing,
        -1 => Acquired::Busy,
        _ => Acquired::NoChannel,
    }
}

/// Whether the producer holds the slot: acquired, neither given nor put back.
pub fn local_writing(tab_id: u64, generation: u32, slot: u32) -> bool {
    const WRITING: c_int = 1; // PDF_SLOT_WRITING
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_local_slot_state(tab_id, generation, int(slot)) == WRITING }
}

pub fn local_unacquire(tab_id: u64, generation: u32, slot: u32) {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_local_unacquire(tab_id, generation, int(slot)) }
}

pub fn local_frame(tab_id: u64, generation: u32, slot: u32, seq: u64, w: u32, h: u32) -> bool {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_local_frame(tab_id, generation, int(slot), seq, int(w), int(h)) == 1 }
}

/// Test mode: counts writes into a slot some GPU frame still samples, and holds each frame's
/// completion back by `lag_ms`.
pub fn test_track(on: bool, lag_ms: u32) {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_test_track(on.into(), int(lag_ms)) }
}

pub fn inflight_writes() -> u64 {
    // SAFETY: plain values.
    unsafe { ffi::dh_frames_inflight_writes() }
}

/// A slot's IOSurface as Core Video hands it to Metal: the same memory, no copy. It keeps the
/// surface alive by itself, so a scene that still draws it outlives the ring.
#[derive(Clone)]
pub struct PixelBuffer {
    buffer: CFRetained<CVPixelBuffer>,
    /// the native ring's own texture of the slot: only its address
    texture: *mut c_void,
    surface_id: u32,
    size: (u32, u32),
}

impl PixelBuffer {
    /// For [`crate::FrameRing`] alone, which owns the channel and frees its rings: anyone else's
    /// slot may be freed meanwhile.
    pub(crate) fn of_slot(tab_id: u64, generation: u32, slot: u32) -> Option<Self> {
        // SAFETY: borrowed from the ring, which only this thread frees; retained here at once.
        let texture = unsafe { ffi::dh_frames_slot_texture(tab_id, generation, int(slot)) };
        let surface = {
            // SAFETY: a live id<MTLTexture>, or null.
            let texture: Retained<ProtocolObject<dyn MTLTexture>> = unsafe { Retained::retain(texture.cast()) }?;
            texture.iosurface()?
        };
        let surface: &IOSurfaceRef = &surface;
        let mut buffer: *mut CVPixelBuffer = ptr::null_mut();
        // SAFETY: a live IOSurface and an out-pointer.
        let status = unsafe { CVPixelBufferCreateWithIOSurface(None, surface, None, NonNull::from(&mut buffer)) };
        if status != kCVReturnSuccess {
            return None;
        }
        // SAFETY: created, so ours to release.
        let buffer = unsafe { CFRetained::from_raw(NonNull::new(buffer)?) };
        Some(Self { buffer, texture, surface_id: surface.id(), size: (surface.width() as u32, surface.height() as u32) })
    }

    /// `IOSurfaceGetID` of the surface behind it.
    pub fn surface_id(&self) -> u32 {
        self.surface_id
    }

    /// The whole slot's pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// What `gpui::surface()` takes.
    pub fn cv_pixel_buffer(&self) -> &CFRetained<CVPixelBuffer> {
        &self.buffer
    }

    pub(crate) fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        window.paint_surface(bounds, self.buffer.clone());
    }
}

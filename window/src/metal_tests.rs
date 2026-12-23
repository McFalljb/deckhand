//! macOS GPU contract tests for the W0-C Apple Metal surface patch:
//! 1. A `kCVPixelFormatType_32BGRA` `CVPixelBuffer` renders exact colors and orientation through
//!    `gpui_kit::surface()`, sampled from the live `IOSurface` (a rewrite in place shows in the
//!    next frame: no copy, no re-upload), and the texture bound to the shader is that `IOSurface`'s.
//! 2. Its pixels are premultiplied, blended and masked (rounded clips) as such.
//! 3. `deckhand_metal`'s post-commit hook runs after the frame's `commit()`: a follow-up command
//!    buffer on the exported queue completes only once the frame's GPU work is done, so a producer
//!    may then write the slot again (`dh_frames_committed`'s contract).
//! 4. A hook may own another hook's guard.

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, RwLock, RwLockReadGuard, RwLockWriteGuard, mpsc};
use std::time::Duration;

use block2::RcBlock;
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, Bounds, Context, HeadlessAppContext, Window, WindowBounds, WindowOptions, div, px, rgb, size, surface};
use gpui_platform_apple::AppleTextSystem;
#[cfg(debug_assertions)]
use gpui_platform_apple::deckhand_metal::take_bgra_surface_iosurface_id;
use gpui_platform_apple::deckhand_metal::{metal_handles, register_post_commit_hook};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferCreateWithIOSurface, kCVPixelFormatType_32BGRA, kCVReturnSuccess};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceAllocSize, kIOSurfaceBytesPerElement, kIOSurfaceBytesPerRow, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth};
use objc2_metal::{MTLCommandBuffer, MTLCommandQueue};

/// A producer's handle on a live slot: it writes the `IOSurface` in place while the renderer holds
/// the `CVPixelBuffer` made from it.
struct LiveSurface(CFRetained<IOSurfaceRef>);

// SAFETY: IOSurface is thread-safe; its pixels are written only between lock and unlock.
unsafe impl Send for LiveSurface {}
unsafe impl Sync for LiveSurface {}

impl LiveSurface {
    /// Two horizontal bands in BGRA byte order: [B, G, R, A].
    fn fill(&self, top_rgba: [u8; 4], bottom_rgba: [u8; 4]) {
        let (width, height, stride) = (self.0.width(), self.0.height(), self.0.bytes_per_row());
        // SAFETY: the surface is locked while its rows, each `stride` bytes apart, are written.
        unsafe {
            assert_eq!(self.0.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
            let base = self.0.base_address().as_ptr().cast::<u8>();
            for y in 0..height {
                let [r, g, b, a] = if y < height / 2 { top_rgba } else { bottom_rgba };
                let row = std::slice::from_raw_parts_mut(base.add(y * stride), width * 4);
                for px in row.as_chunks_mut::<4>().0 {
                    *px = [b, g, r, a];
                }
            }
            assert_eq!(self.0.unlock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
        }
    }
}

/// Creates a real `'BGRA'` (`kCVPixelFormatType_32BGRA`) `IOSurface` wrapped zero-copy in a
/// `CVPixelBuffer`, as `src/native/frames_macos.m`'s `make_surface`.
fn make_bgra_surface(width: usize, height: usize) -> (LiveSurface, CFRetained<CVPixelBuffer>) {
    let bpr = unsafe { IOSurfaceRef::align_property(kIOSurfaceBytesPerRow, width * 4) };
    let alloc_size = unsafe { IOSurfaceRef::align_property(kIOSurfaceAllocSize, bpr * height) };

    let keys: [&CFString; 6] = unsafe { [kIOSurfaceWidth, kIOSurfaceHeight, kIOSurfaceBytesPerElement, kIOSurfaceBytesPerRow, kIOSurfaceAllocSize, kIOSurfacePixelFormat] };
    let vals = [
        CFNumber::new_i64(width as i64),
        CFNumber::new_i64(height as i64),
        CFNumber::new_i64(4),
        CFNumber::new_i64(bpr as i64),
        CFNumber::new_i64(alloc_size as i64),
        CFNumber::new_i32(kCVPixelFormatType_32BGRA as i32),
    ];
    let val_refs: [&CFType; 6] = [vals[0].as_ref(), vals[1].as_ref(), vals[2].as_ref(), vals[3].as_ref(), vals[4].as_ref(), vals[5].as_ref()];
    let props = CFDictionary::from_slices(&keys, &val_refs);

    let io_surface: CFRetained<IOSurfaceRef> = unsafe { IOSurfaceRef::new(props.as_opaque()).expect("IOSurfaceRef::new BGRA8 failed") };

    let mut pixel_buffer: *mut CVPixelBuffer = ptr::null_mut();
    let status = unsafe { CVPixelBufferCreateWithIOSurface(None, &io_surface, None, NonNull::from(&mut pixel_buffer)) };
    assert_eq!(status, kCVReturnSuccess, "CVPixelBufferCreateWithIOSurface failed: {status}");
    let pixel_buffer = NonNull::new(pixel_buffer).expect("non-null CVPixelBuffer");
    // SAFETY: CVPixelBufferCreateWithIOSurface transfers ownership (+1 retain) on success.
    (LiveSurface(io_surface), unsafe { CFRetained::from_raw(pixel_buffer) })
}

/// The surface over opaque black, inside a rounded clip (radius 0: none).
struct BgraSurfaceView {
    buffer: CFRetained<CVPixelBuffer>,
    radius: f32,
}

impl Render for BgraSurfaceView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x000000)).child(div().size_full().overflow_hidden().rounded(px(self.radius)).child(surface(self.buffer.clone()).size_full()))
    }
}

fn ready<T: 'static>(task: gpui_kit::Task<T>) -> T {
    use std::future::Future as _;
    let mut task = std::pin::pin!(task);
    match task.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) {
        std::task::Poll::Ready(v) => v,
        std::task::Poll::Pending => panic!("headless task did not complete"),
    }
}

/// A post-commit hook is the whole program's: it hears of the frames other tests draw too. So a test that
/// counts frames has the GPU alone, and the others that draw with it share it.
static GPU_TEST_LOCK: RwLock<()> = RwLock::new(());

fn gpu_alone() -> RwLockWriteGuard<'static, ()> {
    GPU_TEST_LOCK.write().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn gpu_shared() -> RwLockReadGuard<'static, ()> {
    GPU_TEST_LOCK.read().unwrap_or_else(|e| e.into_inner())
}

/// A headless window of `side` x `side` points that draws `buffer`.
fn open_surface_window(buffer: CFRetained<CVPixelBuffer>, side: f32, radius: f32) -> (HeadlessAppContext, AnyWindowHandle) {
    let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
    cx.update(gpui_kit::init);
    let opening = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(side), px(side)) })), focus: false, show: false, ..Default::default() },
            cx,
            move |_, cx| cx.new(|_| BgraSurfaceView { buffer, radius }),
        )
    });
    cx.run_until_parked();
    let (handle, _) = ready(opening).expect("open_window");
    (cx, handle)
}

#[track_caller]
fn assert_px(img: &image::RgbaImage, x: u32, y: u32, want: [u8; 4], what: &str) {
    let got = img.get_pixel(x, y).0;
    assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{what}: got {got:02x?} at ({x}, {y}), expected {want:02x?}");
}

// Non-symmetric RGB values catch any BGRA<->RGBA swap, two bands catch a Y flip, and the rewrite
// in place (the same CVPixelBuffer, nothing uploaded) shows only if Metal samples the live surface
// or a copy made each frame: the bound texture's own IOSurface rules the copy out.
#[test]
fn bgra8_surface_samples_the_live_iosurface() {
    let _gpu_guard = gpu_alone();
    let (live, buffer) = make_bgra_surface(32, 32);
    let (mut cx, handle) = open_surface_window(buffer, 32.0, 0.0);

    for (frame, top, bottom) in [("frame 1", [0x2A, 0x9D, 0xF4, 0xFF], [0xE7, 0x6F, 0x51, 0xFF]), ("frame 2, rewritten in place", [0x11, 0xC8, 0x33, 0xFF], [0x77, 0x05, 0xB9, 0xFF])] {
        live.fill(top, bottom);
        #[cfg(debug_assertions)]
        take_bgra_surface_iosurface_id(); // another frame's
        let img = cx.capture_screenshot(handle).expect("capture_screenshot BGRA8 surface");
        #[cfg(debug_assertions)]
        {
            assert_ne!(live.0.id(), 0);
            assert_eq!(take_bgra_surface_iosurface_id(), live.0.id(), "{frame}: the bound MTLTexture is backed by our IOSurface (0: by none)");
        }
        let (w, h) = img.dimensions();
        assert!(w >= 32 && h >= 32, "unexpected rendered dimensions {w}x{h}");
        // the bands' interiors (the seam row is filtered)
        assert_px(&img, w / 2, h / 4, top, &format!("{frame}: top band"));
        assert_px(&img, w / 2, 3 * h / 4, bottom, &format!("{frame}: bottom band"));
    }
}

// A premultiplied half-transparent pixel over opaque black keeps its color (straight-alpha
// blending would multiply it by its alpha again: 0x40), and the window stays opaque.
#[test]
fn bgra8_surface_blends_premultiplied_alpha() {
    let _gpu_guard = gpu_alone();
    let (live, buffer) = make_bgra_surface(16, 16);
    live.fill([0x80, 0x00, 0x00, 0x80], [0x10, 0x40, 0x20, 0x40]);
    let (mut cx, handle) = open_surface_window(buffer, 16.0, 0.0);
    let img = cx.capture_screenshot(handle).expect("capture_screenshot");
    let (w, h) = img.dimensions();
    assert_px(&img, w / 2, h / 4, [0x80, 0x00, 0x00, 0xFF], "half-transparent red over black");
    assert_px(&img, w / 2, 3 * h / 4, [0x10, 0x40, 0x20, 0xFF], "quarter-opaque green over black");
}

// A rounded clip scales the color with the alpha: outside the corner nothing is added to the
// backdrop, and the antialiased edge lies between the two.
#[test]
fn bgra8_surface_rounded_corners_mask_premultiplied_color() {
    let _gpu_guard = gpu_alone();
    for (alpha, what) in [(0x80, "translucent"), (0xFF, "opaque")] {
        let (live, buffer) = make_bgra_surface(32, 32);
        live.fill([0x80, 0x00, 0x00, alpha], [0x80, 0x00, 0x00, alpha]);
        let (mut cx, handle) = open_surface_window(buffer, 32.0, 12.0);
        let img = cx.capture_screenshot(handle).expect("capture_screenshot");
        let (w, h) = img.dimensions();
        for (x, y) in [(0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)] {
            assert_px(&img, x, y, [0x00, 0x00, 0x00, 0xFF], &format!("{what}: outside the rounded corner"));
        }
        assert_px(&img, w / 2, h / 2, [0x80, 0x00, 0x00, 0xFF], &format!("{what}: inside"));
        assert_px(&img, w / 2, 1, [0x80, 0x00, 0x00, 0xFF], &format!("{what}: the straight edge"));
        // along the corner's diagonal: dark, then partly covered, then full, never brighter
        let diagonal: Vec<u8> = (0..w / 2).map(|i| img.get_pixel(i, i).0[0]).collect();
        assert!(diagonal.is_sorted() && diagonal.iter().all(|r| *r <= 0x81), "{what}: the corner's diagonal {diagonal:02x?}");
        let partly = img.pixels().filter(|p| (0x08..0x78).contains(&p.0[0])).count();
        assert!(partly > 0, "{what}: no antialiased pixel seen");
    }
}

// The hook mirrors `dh_frames_committed`: an empty command buffer on the exported queue, whose
// completion says the frame's sampling is done, and then the producer writes the slot again. Were
// the hook called before the frame's commit(), that buffer would complete first and the frame would
// show the producer's next colors (and deckhand_metal's own status assertion would fail).
#[test]
fn post_commit_hook_runs_after_the_frames_commit() {
    let _gpu_guard = gpu_alone();
    let (this_frame, next_frame) = ([0x10, 0x80, 0xC0, 0xFF], [0xD0, 0x20, 0x30, 0xFF]);
    let (live, buffer) = make_bgra_surface(16, 16);
    live.fill(this_frame, this_frame);
    let (mut cx, handle) = open_surface_window(buffer, 16.0, 0.0);

    let handles = metal_handles().expect("MetalHandles must be registered");
    assert!(!handles.device.is_null() && !handles.command_queue.is_null(), "raw Metal pointers must be non-null");
    assert_ne!(handles.device_registry_id, 0, "MTLDevice registryID must be non-zero");

    let calls = Arc::new(AtomicUsize::new(0));
    let hook_calls = calls.clone();
    let expected_queue = handles.command_queue as usize;
    let live = Arc::new(live);
    let guard = register_post_commit_hook(move |mtl_queue: *mut c_void| {
        assert_eq!(mtl_queue as usize, expected_queue, "the hook gets the shared MTLCommandQueue");
        // SAFETY: `mtl_queue` is the retained `id<MTLCommandQueue>` exported by `deckhand_metal`.
        let queue = unsafe { &*(mtl_queue.cast::<ProtocolObject<dyn MTLCommandQueue>>()) };
        let cb = queue.commandBuffer().expect("follow-up command buffer");
        let (released, done) = mpsc::channel();
        let slot = live.clone();
        let block = RcBlock::new(move |_cb: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
            slot.fill(next_frame, next_frame);
            let _ = released.send(());
        });
        // SAFETY: Metal copies the block; what it captures may move to Metal's completion thread.
        unsafe {
            cb.addCompletedHandler(RcBlock::as_ptr(&block));
        }
        cb.commit();
        done.recv_timeout(Duration::from_secs(60)).expect("the follow-up command buffer never completed");
        hook_calls.fetch_add(1, Ordering::SeqCst);
    });
    assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing committed yet");

    let img = cx.capture_screenshot(handle).expect("capture_screenshot");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "once per committed frame");
    assert_px(&img, img.width() / 2, img.height() / 2, this_frame, "the frame was committed before its hook ran");

    // Dropping the guard unregisters the hook; the slot now holds the producer's next frame.
    drop(guard);
    let img = cx.capture_screenshot(handle).expect("second capture_screenshot");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "a dropped PostCommitGuard unregisters its hook");
    assert_px(&img, img.width() / 2, img.height() / 2, next_frame, "the producer's next frame");
}

// Hook B owns hook A's guard: dropping B's guard drops B's closure, and so A's guard, whose own
// unregister must find the registry unlocked.
#[test]
fn a_hook_may_own_another_hooks_guard() {
    let _gpu_guard = gpu_alone();
    struct Dropped(Arc<AtomicUsize>);
    impl Drop for Dropped {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
    let dropped = Arc::new(AtomicUsize::new(0));
    let (finished, done) = mpsc::channel();
    let counts = dropped.clone();
    std::thread::spawn(move || {
        let a_held = Dropped(counts);
        let a = register_post_commit_hook(move |_| {
            let _ = &a_held;
        });
        let b = register_post_commit_hook(move |_| {
            let _ = &a;
        });
        drop(b);
        let _ = finished.send(());
    });
    if done.recv_timeout(Duration::from_secs(60)).is_err() {
        // the registry's lock is held for good: every later test that registers a hook would hang
        eprintln!("a_hook_may_own_another_hooks_guard: dropping hook B's guard deadlocked");
        std::process::abort();
    }
    assert_eq!(dropped.load(Ordering::SeqCst), 1, "both hooks are gone");
}

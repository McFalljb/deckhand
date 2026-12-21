//! macOS GPU contract tests for the W0-C Apple Metal surface patch:
//! 1. Zero-copy `kCVPixelFormatType_32BGRA` `CVPixelBuffer` backed by a real `IOSurface` renders
//!    exact RGBA pixel colors and orientation through `gpui_kit::surface()`.
//! 2. `gpui_platform_apple::deckhand_metal`'s exported `MTLDevice` / `MTLCommandQueue` handles
//!    and post-commit hook fire strictly after Metal frame submission/commit and accept a
//!    follow-up completion command buffer (mirroring `dh_frames_committed`).

use std::ffi::c_void;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use block2::RcBlock;
use gpui_kit::prelude::*;
use gpui_kit::{Bounds, Context, HeadlessAppContext, Window, WindowBounds, WindowOptions, div, px, size, surface};
use gpui_platform_apple::AppleTextSystem;
use gpui_platform_apple::deckhand_metal::{metal_handles, register_post_commit_hook};
use objc2::runtime::ProtocolObject;
use objc2_core_foundation::{CFDictionary, CFNumber, CFRetained, CFString, CFType};
use objc2_core_video::{CVPixelBuffer, CVPixelBufferCreateWithIOSurface, kCVPixelFormatType_32BGRA, kCVReturnSuccess};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef, kIOSurfaceAllocSize, kIOSurfaceBytesPerElement, kIOSurfaceBytesPerRow, kIOSurfaceHeight, kIOSurfacePixelFormat, kIOSurfaceWidth};
use objc2_metal::{MTLCommandBuffer, MTLCommandQueue};

/// Creates a real `'BGRA'` (`kCVPixelFormatType_32BGRA`) `IOSurface` filled with two distinct
/// horizontal color bands (top = `top_rgba`, bottom = `bottom_rgba`), wrapped zero-copy in a
/// `CVPixelBuffer` — matching `src/native/frames_macos.m`'s `make_surface`.
fn make_bgra_iosurface_pixel_buffer(width: usize, height: usize, top_rgba: [u8; 4], bottom_rgba: [u8; 4]) -> CFRetained<CVPixelBuffer> {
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

    // Fill with BGRA byte order: [B, G, R, A].
    unsafe {
        assert_eq!(io_surface.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
        let base = io_surface.base_address().as_ptr().cast::<u8>();
        let stride = io_surface.bytes_per_row();
        for y in 0..height {
            let [r, g, b, a] = if y < height / 2 { top_rgba } else { bottom_rgba };
            let row = std::slice::from_raw_parts_mut(base.add(y * stride), width * 4);
            for px in row.as_chunks_mut::<4>().0 {
                px[0] = b;
                px[1] = g;
                px[2] = r;
                px[3] = a;
            }
        }
        assert_eq!(io_surface.unlock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
    }

    let mut pixel_buffer: *mut CVPixelBuffer = ptr::null_mut();
    let status = unsafe { CVPixelBufferCreateWithIOSurface(None, &io_surface, None, NonNull::from(&mut pixel_buffer)) };
    assert_eq!(status, kCVReturnSuccess, "CVPixelBufferCreateWithIOSurface failed: {status}");
    let pixel_buffer = NonNull::new(pixel_buffer).expect("non-null CVPixelBuffer");
    // SAFETY: CVPixelBufferCreateWithIOSurface transfers ownership (+1 retain) on success.
    unsafe { CFRetained::from_raw(pixel_buffer) }
}

struct BgraSurfaceView {
    buffer: CFRetained<CVPixelBuffer>,
}

impl Render for BgraSurfaceView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(surface(self.buffer.clone()).size_full())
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

static GPU_TEST_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn bgra8_iosurface_renders_exact_pixels_through_gpui_surface() {
    let _gpu_guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    // Non-symmetric RGB values catch any BGRA<->RGBA channel swap, and two bands catch Y-flip.
    let top_rgba = [0x2A, 0x9D, 0xF4, 0xFF];
    let bottom_rgba = [0xE7, 0x6F, 0x51, 0xFF];
    let buffer = make_bgra_iosurface_pixel_buffer(32, 32, top_rgba, bottom_rgba);

    let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
    cx.update(gpui_kit::init);

    let opening = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(32.0), px(32.0)) })), focus: false, show: false, ..Default::default() },
            cx,
            move |_, cx| cx.new(|_| BgraSurfaceView { buffer }),
        )
    });
    cx.run_until_parked();
    let (handle, _) = ready(opening).expect("open_window");

    let img = cx.capture_screenshot(handle).expect("capture_screenshot BGRA8 surface");
    let (w, h) = (img.width(), img.height());
    assert!(w >= 32 && h >= 32, "unexpected rendered dimensions {w}x{h}");

    // Sample interior of top band and bottom band (avoiding the seam row where linear filter blends).
    let top_px = img.get_pixel(w / 2, h / 4).0;
    let bottom_px = img.get_pixel(w / 2, (3 * h) / 4).0;

    for ch in 0..4 {
        assert!(top_px[ch].abs_diff(top_rgba[ch]) <= 1, "top pixel mismatch: got {top_px:?}, expected {top_rgba:?}");
        assert!(bottom_px[ch].abs_diff(bottom_rgba[ch]) <= 1, "bottom pixel mismatch: got {bottom_px:?}, expected {bottom_rgba:?}");
    }
}

#[test]
fn post_commit_metal_hook_fires_strictly_after_frame_commit() {
    let _gpu_guard = GPU_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let buffer = make_bgra_iosurface_pixel_buffer(16, 16, [0x10, 0x80, 0xC0, 0xFF], [0x10, 0x80, 0xC0, 0xFF]);

    let mut cx = HeadlessAppContext::with_platform(Arc::new(AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
    cx.update(gpui_kit::init);

    let opening = cx.update(|cx| {
        gpui_kit::open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds { origin: Default::default(), size: size(px(16.0), px(16.0)) })), focus: false, show: false, ..Default::default() },
            cx,
            move |_, cx| cx.new(|_| BgraSurfaceView { buffer }),
        )
    });
    cx.run_until_parked();
    let (handle, _) = ready(opening).expect("open_window");

    // Verify MetalHandles are exported once MetalRenderer initialized.
    let handles = metal_handles().expect("MetalHandles must be registered");
    assert!(!handles.device.is_null(), "MTLDevice raw pointer must be non-null");
    assert_ne!(handles.device_registry_id, 0, "MTLDevice registryID must be non-zero");
    assert!(!handles.command_queue.is_null(), "MTLCommandQueue raw pointer must be non-null");

    let calls = Arc::new(AtomicUsize::new(0));
    let queue_matched = Arc::new(AtomicBool::new(false));
    let completion_pair = Arc::new((Mutex::new(false), Condvar::new()));

    let calls_c = calls.clone();
    let queue_matched_c = queue_matched.clone();
    let completion_c = completion_pair.clone();
    let expected_queue = handles.command_queue as usize;

    let guard = register_post_commit_hook(move |mtl_queue: *mut c_void| {
        calls_c.fetch_add(1, Ordering::SeqCst);
        if mtl_queue as usize == expected_queue {
            queue_matched_c.store(true, Ordering::SeqCst);
        }
        // Mirror `dh_frames_committed(void* mtl_queue)`: submit an empty command buffer on the
        // exact exported queue and verify its completion handler runs strictly after GPUI's frame.
        // SAFETY: `mtl_queue` is the retained `id<MTLCommandQueue>` exported by `deckhand_metal`.
        let queue = unsafe { &*(mtl_queue.cast::<ProtocolObject<dyn MTLCommandQueue>>()) };
        if let Some(cb) = queue.commandBuffer() {
            let done = completion_c.clone();
            let block = RcBlock::new(move |_cb: NonNull<ProtocolObject<dyn MTLCommandBuffer>>| {
                let (lock, cv) = &*done;
                *lock.lock().unwrap() = true;
                cv.notify_all();
            });
            unsafe {
                cb.addCompletedHandler(RcBlock::as_ptr(&block));
            }
            cb.commit();
        }
    });

    // Before rendering, the hook has not fired.
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    let _img = cx.capture_screenshot(handle).expect("capture_screenshot");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "post-commit hook must fire once per committed frame");
    assert!(queue_matched.load(Ordering::SeqCst), "hook must receive the shared MTLCommandQueue raw pointer");

    let (lock, cv) = &*completion_pair;
    let mut completed = lock.lock().unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while !*completed {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(!left.is_zero(), "follow-up MTLCommandBuffer completion handler timed out");
        completed = cv.wait_timeout(completed, left).unwrap().0;
    }

    // Dropping the guard unregisters the hook: subsequent commits must not fire it.
    drop(guard);
    let _img2 = cx.capture_screenshot(handle).expect("second capture_screenshot");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "dropped PostCommitGuard must unregister hook");
}

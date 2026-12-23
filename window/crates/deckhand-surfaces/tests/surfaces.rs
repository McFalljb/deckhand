//! Rings in a real window, drawn headless on the GPU: what a producer writes is what the window
//! shows, a slot goes back only when the GPU is done with it, and nothing outlives its tab.
//!
//! The remote half runs against src/native/frames_macos.m's own connect half, in this process: its
//! HELLO, RING, FRAME, RELEASE and RING_DONE go over Mach as an engine's do.
#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::ffi::{c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use deckhand_surfaces::{Acquired, FrameRing, Polled, SurfaceError, SurfaceFit, SurfaceSlot, frame_service, testing};
use gpui_kit::prelude::*;
use gpui_kit::{AnyWindowHandle, Bounds, Context, Entity, HeadlessAppContext, Task, Window, WindowBounds, WindowOptions, div, px, rgb, size};
use gpui_platform_apple::deckhand_metal::{metal_handles, take_bgra_surface_iosurface_id};
use image::RgbaImage;
use objc2::rc::autoreleasepool;
use objc2_core_foundation::{CFGetRetainCount, CFRetained};
use objc2_io_surface::{IOSurfaceLockOptions, IOSurfaceRef};

static GPU: Mutex<()> = Mutex::new(());
const SIDE: f32 = 96.0;
const BACKDROP: [u8; 4] = [0x10, 0x20, 0x30, 0xFF];

/// Fills a surface with one colour, in place.
fn fill(surface: *mut c_void, [r, g, b, a]: [u8; 4]) {
    // SAFETY: a slot this producer holds; locked while its rows are written.
    unsafe {
        let s = &*surface.cast::<IOSurfaceRef>();
        assert_eq!(s.lock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
        let base = s.base_address().as_ptr().cast::<u8>();
        for y in 0..s.height() {
            for px in std::slice::from_raw_parts_mut(base.add(y * s.bytes_per_row()), s.width() * 4).as_chunks_mut::<4>().0 {
                *px = [b, g, r, a];
            }
        }
        assert_eq!(s.unlock(IOSurfaceLockOptions::empty(), ptr::null_mut()), 0);
    }
}

fn colour(i: u32) -> [u8; 4] {
    [(i * 37 + 11) as u8, (i * 91 + 5) as u8, (i * 53 + 200) as u8, 0xFF]
}

#[track_caller]
fn assert_px(img: &RgbaImage, x: u32, y: u32, want: [u8; 4], what: &str) {
    let got = img.get_pixel(x, y).0;
    assert!(got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 1), "{what}: {got:02x?} at ({x}, {y}), not {want:02x?}");
}

struct Pane {
    slot: Option<SurfaceSlot>,
    /// another tab's, over the right half
    second: Option<SurfaceSlot>,
    fit: SurfaceFit,
    radius: f32,
    dim: f32,
    translucent: bool,
    events: Rc<Cell<usize>>,
    last: Rc<Cell<Polled>>,
    _watch: Option<Task<()>>,
}

impl Render for Pane {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .bg(rgb(0x102030))
            .children(self.slot.as_ref().map(|slot| {
                let e = slot.element().fit(self.fit).corner_radius(px(self.radius)).dim(self.dim).size_full();
                if self.translucent { e.translucent() } else { e }
            }))
            .children(self.second.as_ref().map(|slot| div().absolute().top_0().right_0().w(px(SIDE / 2.0)).h_full().child(slot.element().size_full())))
    }
}

struct Desk {
    cx: HeadlessAppContext,
    window: AnyWindowHandle,
    view: Entity<Pane>,
    events: Rc<Cell<usize>>,
    last: Rc<Cell<Polled>>,
    _gpu: MutexGuard<'static, ()>,
}

impl Desk {
    fn open() -> Self {
        let gpu = GPU.lock().unwrap_or_else(|e| e.into_inner());
        let mut cx = HeadlessAppContext::with_platform(Arc::new(gpui_platform_apple::AppleTextSystem::new()), Arc::new(gpui_kit::assets::Assets), gpui_kit::platform::current_headless_renderer);
        cx.allow_parking(); // the Mach queue wakes it from its own thread
        cx.update(gpui_kit::init);
        let (events, last) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(Polled::default())));
        let shared = (events.clone(), last.clone());
        let opening = cx.update(|cx| {
            let bounds = Bounds { origin: Default::default(), size: size(px(SIDE), px(SIDE)) };
            gpui_kit::open_window(WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), focus: false, show: false, ..Default::default() }, cx, |_, cx| {
                cx.new(|_| Pane { slot: None, second: None, fit: SurfaceFit::Native, radius: 0.0, dim: 0.0, translucent: false, events: shared.0, last: shared.1, _watch: None })
            })
        });
        cx.run_until_parked();
        let mut opening = std::pin::pin!(opening);
        let std::task::Poll::Ready(opened) = opening.as_mut().poll(&mut std::task::Context::from_waker(std::task::Waker::noop())) else { panic!("the window did not open") };
        let (window, view) = opened.expect("open_window");
        cx.simulate_window_scale_factor_change(window, 1.0);
        testing::test_track(true, 0);
        Self { cx, window, view, events, last, _gpu: gpu }
    }

    fn show(&mut self, ring: FrameRing) -> SurfaceSlot {
        let slot = SurfaceSlot::new(ring);
        let shown = slot.clone();
        self.pane(move |pane, cx| {
            pane._watch = Some(shown.watch(cx, |pane: &mut Pane, polled, cx| {
                pane.events.set(pane.events.get() + 1);
                pane.last.set(polled);
                if polled.frame {
                    cx.notify();
                }
            }));
            pane.slot = Some(shown);
        });
        slot
    }

    fn pane(&mut self, f: impl FnOnce(&mut Pane, &mut Context<Pane>)) {
        let view = self.view.clone();
        self.cx.update(|cx| {
            view.update(cx, |pane, cx| {
                f(pane, cx);
                cx.notify();
            })
        });
        self.cx.run_until_parked();
    }

    /// The window as the GPU draws it: this is what commits a frame.
    fn shot(&mut self) -> RgbaImage {
        self.cx.run_until_parked();
        self.cx.capture_screenshot(self.window).expect("capture_screenshot")
    }

    #[track_caller]
    fn until(&mut self, what: &str, mut done: impl FnMut(&mut Self) -> bool) {
        let started = Instant::now();
        loop {
            self.cx.run_until_parked();
            if done(self) {
                return;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "never happened: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn acquire(slot: &SurfaceSlot, side: u32) -> (u32, u32, *mut c_void) {
    match slot.ring_mut().acquire(side, side) {
        Acquired::Slot { generation, slot, surface, .. } => (generation, slot, surface),
        other => panic!("no slot: {other:?}"),
    }
}

/// One finished frame of a local producer. Its slot.
fn paint(slot: &SurfaceSlot, seq: u32, side: u32) -> u32 {
    let (generation, s, surface) = acquire(slot, side);
    fill(surface, colour(seq));
    assert!(slot.ring_mut().submit(generation, s, seq.into(), side, side));
    s
}

// RELEASE waits for the GPU, not for the draw: with each frame's completion held back, the slot a
// draw replaced is nobody's until the frame that replaced it is through, and an undrawn or
// uncommitted frame releases nothing.
#[test]
fn a_slot_goes_back_only_once_the_gpu_is_done_with_it() {
    const LAG: Duration = Duration::from_millis(150);
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(1, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let slot = desk.show(ring);

    let first = paint(&slot, 1, 96);
    assert_px(&desk.shot(), 48, 48, colour(1), "frame 1");
    let second = paint(&slot, 2, 96);
    desk.cx.run_until_parked(); // painted into a scene, not committed
    let (generation, third, _) = acquire(&slot, 96);
    assert_eq!([first, second, third].iter().collect::<std::collections::BTreeSet<_>>().len(), 3);
    std::thread::sleep(Duration::from_millis(30));
    assert_eq!(slot.ring_mut().acquire(96, 96), Acquired::Busy, "nothing was committed: frame 1's slot is still held");

    testing::test_track(true, LAG.as_millis() as u32);
    let committed = Instant::now();
    assert_px(&desk.shot(), 48, 48, colour(2), "frame 2");
    let mut busy = 0;
    let back = loop {
        match slot.ring_mut().acquire(96, 96) {
            Acquired::Busy => busy += 1,
            Acquired::Slot { slot, .. } => break slot,
            other => panic!("{other:?}"),
        }
        std::thread::sleep(Duration::from_millis(2));
    };
    assert!(committed.elapsed() >= LAG && busy > 0, "released {:?} after the commit, before the GPU was done", committed.elapsed());
    assert_eq!(back, first, "the slot frame 2 replaced");
    slot.ring_mut().abandon(generation, third);
    assert_eq!(testing::inflight_writes(), 0);
}

// A window that draws and never commits (covered, no drawable) does not starve the producer: it
// gets slots back behind what was committed, and the frame that is shown at last is exact.
#[test]
fn a_window_that_commits_nothing_holds_no_slot_for_good() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(10, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let slot = desk.show(ring);
    paint(&slot, 1, 96);
    desk.shot();
    for seq in 2..=20 {
        desk.until("a slot", |_| {
            let acquired = slot.ring_mut().acquire(96, 96);
            if let Acquired::Slot { generation, slot: s, surface, .. } = acquired {
                fill(surface, colour(seq));
                return slot.ring_mut().submit(generation, s, seq.into(), 96, 96);
            }
            false
        });
        desk.cx.run_until_parked(); // painted only
    }
    assert_px(&desk.shot(), 48, 48, colour(20), "the last frame");
    assert_eq!(testing::inflight_writes(), 0);
}

// Two tabs in a window that draws and does not commit yet: whatever one of them gets meanwhile, the
// other's frame counts as shown only once it was, and the first still gets its slots back.
#[test]
fn a_draw_without_a_commit_tells_nothing_of_the_other_tab() {
    let mut desk = Desk::open();
    let [a, b] = [11, 12].map(|tab| {
        let mut ring = desk.cx.update(|cx| FrameRing::local(tab, cx)).unwrap();
        assert!(ring.resize(96, 96, 1.0));
        ring
    });
    let (a, b) = (desk.show(a), SurfaceSlot::new(b));
    let second = b.clone();
    desk.pane(|pane, _| pane.second = Some(second));
    let draw = |desk: &mut Desk, slot: &SurfaceSlot, seq| {
        desk.until("a slot", |_| {
            let Acquired::Slot { generation, slot: s, surface, .. } = slot.ring_mut().acquire(96, 96) else { return false };
            fill(surface, colour(seq));
            slot.ring_mut().submit(generation, s, seq.into(), 96, 96)
        });
        assert!(slot.ring_mut().poll().frame);
        desk.pane(|_, _| ()); // painted only
    };
    draw(&mut desk, &a, 1);
    draw(&mut desk, &b, 1);
    desk.shot();
    let shown = |slot: &SurfaceSlot| slot.ring().latency().len();
    desk.until("both on screen", |_| (shown(&a), shown(&b)) == (1, 1));

    draw(&mut desk, &b, 2);
    for seq in 2..=9 {
        draw(&mut desk, &a, seq);
    }
    std::thread::sleep(Duration::from_millis(50));
    assert_eq!((shown(&a), shown(&b)), (1, 1), "nothing was committed since");
    let img = desk.shot();
    assert_px(&img, 10, 48, colour(9), "the first tab");
    assert_px(&img, 90, 48, colour(2), "the second");
    desk.until("the frames on screen to count", |_| (shown(&a), shown(&b)) == (2, 2));
    assert_eq!(testing::inflight_writes(), 0);
}

// The window samples the slots themselves (the bound texture's IOSurface is the ring's), wrapped
// once each however many frames they carry.
#[test]
fn frames_are_the_slots_themselves_wrapped_once() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(2, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let slot = desk.show(ring);
    let mut buffers = std::collections::BTreeMap::new();
    for seq in 1..=24 {
        let before = testing::inflight_writes();
        let mut painted = None;
        desk.until("a free slot", |_| {
            if let Acquired::Slot { generation, slot: s, surface, .. } = slot.ring_mut().acquire(96, 96) {
                painted = Some((generation, s, surface));
            }
            painted.is_some()
        });
        let (generation, s, surface) = painted.unwrap();
        fill(surface, colour(seq));
        // SAFETY: the slot's live surface.
        let id = unsafe { &*surface.cast::<IOSurfaceRef>() }.id();
        assert!(slot.ring_mut().submit(generation, s, seq.into(), 96, 96));
        take_bgra_surface_iosurface_id();
        assert_px(&desk.shot(), 48, 48, colour(seq), "the frame");
        assert_ne!(id, 0);
        assert_eq!(take_bgra_surface_iosurface_id(), id, "what the shader sampled is the slot");
        assert_eq!(slot.ring().surface_id(), Some(id));
        let mut ring = slot.ring_mut();
        let (buffer, frame) = ring.present().unwrap();
        assert_eq!((frame.slot, frame.seq), (s, seq.into()));
        let address = CFRetained::as_ptr(buffer.cv_pixel_buffer());
        assert_eq!(*buffers.entry(s).or_insert(address), address, "slot {s} was wrapped again");
        assert_eq!(testing::inflight_writes(), before);
    }
    assert_eq!(slot.ring().presented(), 24);
    assert!(buffers.len() >= 2, "one slot carried every frame: {buffers:?}");
}

// Rings replaced faster than frames come, then the tab closed with a frame on screen: every frame
// is exact, no ring piles up, and every surface dies once the window drew without it.
#[test]
fn resizes_and_a_close_leak_nothing() {
    let mut desk = Desk::open();
    let ring = desk.cx.update(|cx| FrameRing::local(3, cx)).unwrap();
    let slot = desk.show(ring);
    let mut surfaces: Vec<CFRetained<IOSurfaceRef>> = Vec::new();
    // each round's pool, as the run loop's each turn
    for i in 1..=40u32 {
        autoreleasepool(|_| {
            for extra in 0..i % 4 {
                assert!(slot.ring_mut().resize(20 + extra, 20, 1.0), "round {i}: no room for a ring nobody drew into");
            }
            let side = 40 + (i * 7) % 50;
            assert!(slot.ring_mut().resize(side, side, 1.0));
            let (generation, s, surface) = acquire(&slot, side);
            fill(surface, colour(i));
            // SAFETY: the slot's live surface, retained.
            surfaces.push(unsafe { CFRetained::retain(NonNull::new(surface.cast()).unwrap()) });
            assert!(slot.ring_mut().submit(generation, s, i.into(), side, side));
            let img = desk.shot();
            for (x, y) in [(0, 0), (side - 1, 0), (0, side - 1), (side - 1, side - 1)] {
                assert_px(&img, x, y, colour(i), "inside the frame");
            }
            assert_px(&img, side, side, BACKDROP, "outside it");
            assert_eq!(slot.ring().surface_count(), 3, "round {i}: only the ring on screen");
        });
    }
    drop(slot);
    desk.pane(|pane, _| {
        pane.slot = None;
        pane._watch = None;
    });
    assert_eq!(testing::totals(), (0, 0, 0));
    assert_px(&desk.shot(), 5, 5, BACKDROP, "the pane without it");
    // That one frame was enough: ours is the last reference to each, no CVPixelBuffer, texture,
    // scene or texture cache keeps one.
    let kept = || surfaces.iter().filter(|s| CFGetRetainCount(Some(s.as_ref())) != 1).count();
    assert_eq!(kept(), 0, "surfaces outlive their tab");
    assert_eq!(testing::inflight_writes(), 0);
}

// No ring of the size asked for: the one there is stays whole, with its frames and its producer.
#[test]
fn a_ring_that_cannot_be_made_costs_nothing() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(13, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let generation = ring.current();
    let slot = desk.show(ring);
    paint(&slot, 1, 96);
    assert_px(&desk.shot(), 48, 48, colour(1), "the frame");
    let same = |slot: &SurfaceSlot| assert_eq!((slot.ring().size(), slot.ring().current(), slot.ring().surface_count()), (Some((96, 96, 1.0)), generation, 3));
    for (w, h) in [(20_000, 96), (96, 20_000), (0, 96)] {
        assert!(!slot.ring_mut().resize(w, h, 1.0), "{w} x {h}");
        same(&slot);
    }
    paint(&slot, 2, 96);
    assert_px(&desk.shot(), 48, 48, colour(2), "it draws on");

    // nor does a surface go from under a producer that is writing it
    let (generation, s, surface) = acquire(&slot, 96);
    assert!(!slot.ring_mut().resize(48, 48, 1.0));
    same(&slot);
    fill(surface, colour(3));
    assert!(slot.ring_mut().submit(generation, s, 3, 96, 96));
    assert_px(&desk.shot(), 48, 48, colour(3), "the frame it was writing");
    assert!(slot.ring_mut().resize(48, 48, 1.0));
}

// A hidden tab's frames are given back undrawn, and the rings they were in go with them.
#[test]
fn a_discarded_frame_does_not_keep_its_ring() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(14, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let slot = SurfaceSlot::new(ring);
    for seq in 1..=9 {
        paint(&slot, seq, 96);
        assert!(slot.ring_mut().poll().frame);
        assert!(slot.ring_mut().resize(96 + seq, 96, 1.0));
        assert_eq!(testing::totals().1, 6, "the waiting frame's ring and the new one");
        slot.ring_mut().discard();
        assert_eq!(testing::totals().1, 3, "round {seq}: the new ring only");
    }
}

// What came before anybody watched is told as if it came then, and only once.
#[test]
fn a_frame_from_before_the_watch_is_not_lost() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(15, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let Acquired::Slot { generation, slot, surface, .. } = ring.acquire(96, 96) else { panic!("no slot") };
    fill(surface, colour(1));
    assert!(ring.submit(generation, slot, 1, 96, 96));
    std::thread::sleep(Duration::from_millis(20)); // its bell has rung
    desk.show(ring);
    assert_eq!((desk.events.get(), desk.last.get().frame), (1, true));
    assert_px(&desk.shot(), 48, 48, colour(1), "the frame");
    assert_eq!(desk.events.get(), 1);
}

// Nothing runs while nothing arrives, and a frame is one event.
#[test]
fn a_quiet_ring_wakes_nobody() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(4, cx)).unwrap();
    assert!(ring.resize(96, 96, 1.0));
    let slot = desk.show(ring);
    let mut other = desk.cx.update(|cx| FrameRing::local(5, cx)).unwrap();
    assert!(other.resize(8, 8, 1.0));
    paint(&slot, 1, 96);
    desk.shot();
    let seen = desk.events.get();
    assert_eq!(seen, 1);
    // another tab's frames ring the same bell
    let other = SurfaceSlot::new(other);
    paint(&other, 1, 8);
    std::thread::sleep(Duration::from_millis(50));
    desk.shot();
    assert_eq!(desk.events.get(), seen);
    paint(&slot, 2, 96);
    desk.shot();
    assert_eq!(desk.events.get(), seen + 1);
}

// 1:1 at the origin and clipped, scaled into the middle, stretched; a producer's leftover alpha
// ignored unless asked for; a rounded clip; the dimmed frame of an app that died.
#[test]
fn a_frame_is_placed_masked_and_dimmed() {
    let mut desk = Desk::open();
    let mut ring = desk.cx.update(|cx| FrameRing::local(6, cx)).unwrap();
    assert!(ring.resize(64, 32, 1.0)); // larger than the frame: a local ring has headroom
    let slot = desk.show(ring);
    let (generation, s, surface) = acquire(&slot, 32);
    fill(surface, [0x80, 0x40, 0x00, 0x00]); // no alpha at all
    assert!(slot.ring_mut().submit(generation, s, 1, 48, 24));
    let frame = [0x80, 0x40, 0x00, 0xFF];

    let img = desk.shot();
    assert_px(&img, 0, 0, frame, "native: the corner");
    assert_px(&img, 47, 23, frame, "native: the last pixel");
    assert_px(&img, 48, 23, BACKDROP, "native: the slot beyond the frame");
    assert_px(&img, 47, 24, BACKDROP, "native: below the frame");
    desk.pane(|p, _| p.fit = SurfaceFit::Contain); // 96 x 48, in the middle
    let img = desk.shot();
    assert_px(&img, 48, 23, BACKDROP, "contain: above");
    assert_px(&img, 0, 24, frame, "contain: the first row");
    assert_px(&img, 95, 71, frame, "contain: the last pixel");
    assert_px(&img, 95, 72, BACKDROP, "contain: below");
    desk.pane(|p, _| (p.fit, p.radius) = (SurfaceFit::Fill, 20.0));
    let img = desk.shot();
    assert_px(&img, 0, 0, BACKDROP, "rounded: outside the corner");
    assert_px(&img, 95, 95, BACKDROP, "rounded: outside the far corner");
    assert_px(&img, 48, 1, frame, "rounded: the edge");
    desk.pane(|p, _| (p.radius, p.dim) = (0.0, 0.5));
    assert_px(&desk.shot(), 48, 48, [0x40, 0x20, 0x00, 0xFF], "dimmed");
    desk.pane(|p, _| (p.dim, p.translucent) = (0.0, true));
    assert_px(&desk.shot(), 48, 48, [0x90, 0x60, 0x30, 0xFF], "translucent: added to what is under it");
}

// ---- an app, over Mach ----

unsafe extern "C" {
    fn dh_frames_chan_set_proc(tab_id: u64, pgid: c_int, sid: c_int);
    fn dh_frames_connect(service: *const c_char, key: *const u8, tab_id: u64, device: *mut c_void, err: *mut c_char, cap: c_int) -> *mut c_void;
    fn dh_frames_acquire(conn: *mut c_void, generation: *mut u32, slot: *mut c_int, w: *mut c_int, h: *mut c_int, scale: *mut f32, texture: *mut *mut c_void) -> c_int;
    fn dh_frames_unacquire(conn: *mut c_void, slot: c_int);
    fn dh_frames_present(conn: *mut c_void, generation: u32, slot: c_int, seq: u64, tick: u64, queue: *mut c_void);
    fn getpgid(pid: c_int) -> c_int;
    fn getsid(pid: c_int) -> c_int;
}

struct Engine {
    conn: *mut c_void,
    seq: u32,
}

impl Engine {
    fn connect(desk: &mut Desk, slot: &SurfaceSlot, tab_id: u64) -> Self {
        let service = desk.cx.update(|cx| frame_service(cx)).unwrap();
        assert_eq!(service.device, metal_handles().unwrap().device_registry_id);
        let hex = slot.ring().key_hex().to_string();
        let key: Vec<u8> = (0..32).map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap()).collect();
        let name = std::ffi::CString::new(service.name).unwrap();
        // SAFETY: this process' own group; the strings and the key outlive the call.
        let conn = unsafe {
            dh_frames_chan_set_proc(tab_id, getpgid(0), getsid(0));
            dh_frames_connect(name.as_ptr(), key.as_ptr(), tab_id, metal_handles().unwrap().device, ptr::null_mut(), 0)
        };
        assert!(!conn.is_null());
        Self { conn, seq: 0 }
    }

    /// Every slot the app has to draw into now.
    fn hold(&mut self) -> Vec<c_int> {
        let (mut generation, mut slot, mut w, mut h, mut scale, mut texture) = (0, 0, 0, 0, 0.0, ptr::null_mut());
        // SAFETY: out-pointers.
        std::iter::from_fn(|| (unsafe { dh_frames_acquire(self.conn, &mut generation, &mut slot, &mut w, &mut h, &mut scale, &mut texture) } == 1).then_some(slot)).collect()
    }

    fn put_back(&mut self, slots: impl IntoIterator<Item = c_int>) {
        // SAFETY: plain values.
        slots.into_iter().for_each(|slot| unsafe { dh_frames_unacquire(self.conn, slot) });
    }

    /// Draws and sends one frame into a held slot of the newest ring it got: its size. None: no slot.
    fn draw(&mut self) -> Option<(u32, u32)> {
        let (mut generation, mut slot, mut w, mut h, mut scale, mut texture) = (0, 0, 0, 0, 0.0, ptr::null_mut());
        // SAFETY: out-pointers; the texture is a live id<MTLTexture> of a slot this side holds.
        unsafe {
            if dh_frames_acquire(self.conn, &mut generation, &mut slot, &mut w, &mut h, &mut scale, &mut texture) == 0 {
                return None;
            }
            let texture = &*texture.cast::<objc2::runtime::ProtocolObject<dyn objc2_metal::MTLTexture>>();
            let surface = objc2_metal::MTLTexture::iosurface(texture).unwrap();
            self.seq += 1;
            fill(ptr::from_ref::<IOSurfaceRef>(&surface).cast_mut().cast(), colour(self.seq));
            dh_frames_present(self.conn, generation, slot, self.seq.into(), 0, metal_handles().unwrap().command_queue);
        }
        Some((w as u32, h as u32))
    }
}

// An app's frames through many resizes: each ring it moves to shows exact pixels, rings it never
// drew into are freed too, and once it is gone its last frame stays, alone.
#[test]
fn an_apps_rings_follow_its_resizes_and_its_last_frame_stays() {
    let mut desk = Desk::open();
    let ring = desk.cx.update(|cx| FrameRing::for_app(7, cx)).unwrap();
    assert_eq!(desk.cx.update(|cx| FrameRing::for_app(7, cx)).err(), Some(SurfaceError::InUse));
    assert_eq!(ring.key_hex().len(), 64);
    let slot = desk.show(ring);
    let mut engine = Engine::connect(&mut desk, &slot, 7);
    let events = desk.last.clone();
    desk.until("the HELLO", |_| events.get().connected);
    assert!(slot.ring_mut().resize(96, 96, 1.0));

    let mut refused = 0;
    for round in 0..30u32 {
        let side = 30 + (round * 11) % 60;
        // up to three rings at once, as a drag's; the app sees the last
        for extra in (0..round % 3).rev() {
            refused += u32::from(!slot.ring_mut().resize(side + 1 + extra, side, 1.0));
        }
        desk.until("room for the ring", |desk| {
            desk.shot();
            engine.draw();
            slot.ring_mut().resize(side, side, 1.0)
        });
        desk.until("a frame of this size on screen", |desk| {
            engine.draw();
            desk.shot();
            slot.ring().newest().is_some_and(|f| (f.width, f.height) == (side, side))
        });
        let img = desk.shot();
        let seq = slot.ring().newest().unwrap().seq;
        assert_px(&img, side - 1, side - 1, colour(seq as u32), "the newest frame");
        assert_px(&img, side, side, BACKDROP, "outside it");
        desk.until("the older rings to go", |_| slot.ring().surface_count() == 3);
    }
    assert!(refused < 30);
    assert_eq!(testing::inflight_writes(), 0);

    // gone: nothing it sends counts any more
    let last = slot.ring().newest().unwrap();
    slot.ring_mut().app_gone();
    assert_eq!(slot.ring().surface_count(), 1);
    engine.draw();
    std::thread::sleep(Duration::from_millis(30));
    assert_px(&desk.shot(), 0, 0, colour(last.seq as u32), "its last frame");
    assert_eq!(slot.ring().newest().unwrap().seq, last.seq);

    // a new process, a new key: the first frame replaces it
    let old_key = slot.ring().key_hex().to_string();
    assert!(slot.ring_mut().restart());
    assert_ne!(slot.ring().key_hex(), old_key);
    let mut engine = Engine::connect(&mut desk, &slot, 7);
    desk.until("the second HELLO", |_| events.get().connected);
    assert_px(&desk.shot(), 0, 0, colour(last.seq as u32), "still the last frame");
    assert!(slot.ring_mut().resize(96, 96, 1.0));
    engine.seq = last.seq as u32; // however many the first one drew, the kept frame is not taken for a new one
    desk.until("the new app's frame", |desk| {
        engine.draw();
        desk.shot();
        slot.ring().newest().is_some_and(|f| f.seq > last.seq)
    });
    desk.shot(); // (it may have come after the last picture was painted)
    assert_eq!(slot.ring().surface_count(), 3, "the kept frame went");
    drop(slot);
    desk.pane(|pane, _| {
        pane.slot = None;
        pane._watch = None;
    });
    desk.until("the app's send right to go", |_| testing::totals() == (0, 0, 0));
}

// The same rule for another process' slots, whose writes this one cannot see: RELEASE reaches the
// app no sooner than the GPU is done with the frame that replaced the slot, for every slot.
#[test]
fn an_app_gets_a_slot_back_only_behind_the_gpu() {
    const LAG: Duration = Duration::from_millis(120);
    let mut desk = Desk::open();
    let ring = desk.cx.update(|cx| FrameRing::for_app(16, cx)).unwrap();
    let slot = desk.show(ring);
    let mut engine = Engine::connect(&mut desk, &slot, 16);
    let events = desk.last.clone();
    desk.until("the HELLO", |_| events.get().connected);
    assert!(slot.ring_mut().resize(96, 96, 1.0));
    let newest = |slot: &SurfaceSlot| slot.ring().newest().map(|f| f.seq);
    desk.until("the first frame", |_| engine.draw().is_some());
    desk.until("it here", |_| newest(&slot) == Some(1));
    desk.shot();
    testing::test_track(true, LAG.as_millis() as u32);
    for round in 0..4 {
        // two more frames: one replaces what is on screen, the other that one, drawn but never
        // committed, whose slot may come back at once. Then a third holds it.
        desk.until("a slot", |_| engine.draw().is_some());
        let mut seq = u64::from(engine.seq);
        desk.until("the frame painted", |_| newest(&slot) == Some(seq));
        let painted = Instant::now();
        while painted.elapsed() < Duration::from_millis(40) {
            if engine.draw().is_some() {
                seq = engine.seq.into();
                desk.until("the next painted", |_| newest(&slot) == Some(seq));
            }
        }
        let mut held = Vec::new();
        desk.until("the slot of a frame never committed", |_| {
            held.extend(engine.hold());
            !held.is_empty()
        });
        std::thread::sleep(Duration::from_millis(20));
        held.extend(engine.hold());
        assert_eq!(held.len(), 1, "round {round}: nothing was committed, so the slot on screen is still Deckhand's");
        let committed = Instant::now();
        assert_px(&desk.shot(), 48, 48, colour(seq as u32), "the newest frame");
        let back = loop {
            let mut back = engine.hold();
            if let Some(slot) = back.pop() {
                break slot;
            }
            assert!(committed.elapsed() < Duration::from_secs(60), "the slot never came back");
            std::thread::sleep(Duration::from_millis(1));
        };
        assert!(committed.elapsed() >= LAG, "round {round}: released {:?} after the commit, before the GPU was done", committed.elapsed());
        assert_ne!(back, held[0]);
        engine.put_back(held.into_iter().chain([back]));
    }
}

// A HELLO with another key is refused, told once, and gets no ring.
#[test]
fn a_wrong_key_is_refused() {
    let mut desk = Desk::open();
    let ring = desk.cx.update(|cx| FrameRing::for_app(8, cx)).unwrap();
    let _slot = desk.show(ring);
    let service = desk.cx.update(|cx| frame_service(cx)).unwrap();
    let name = std::ffi::CString::new(service.name).unwrap();
    // SAFETY: as Engine::connect.
    unsafe {
        dh_frames_chan_set_proc(8, getpgid(0), getsid(0));
        assert!(!dh_frames_connect(name.as_ptr(), [0u8; 32].as_ptr(), 8, metal_handles().unwrap().device, ptr::null_mut(), 0).is_null());
    }
    let last = desk.last.clone();
    desk.until("the refusal", |_| last.get().rejected);
    assert!(!last.get().connected);
    assert_eq!(testing::totals().2, 0, "no send right was kept");
}

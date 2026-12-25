//! The window's surfaces as a [`Screen`], over the connect half of `src/native/frames_macos.m`.
//!
//! The rules are `docs/ENGINE-BRIDGE.md` §2's, and that file keeps most of them: a new ring is taken up only when a surface
//! is asked for, and a surface is given away only once the GPU has drawn it. What is left for here: draw on the device that
//! the window named, on the one queue, and present behind the picture.

use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr,
    time::Duration,
};

use crate::{
    engine::{Screen, Size, Stats},
    game::Thing,
    link::Welcome,
};

const GROUND: u32 = 0x202830;

/// `fake_box`, in px of the surface.
#[repr(C)]
struct Rect {
    x: c_int,
    y: c_int,
    w: c_int,
    h: c_int,
    rgb: u32,
}

unsafe extern "C" {
    // src/native/frames_macos.m
    fn dh_frames_device_for(registry_id: u64) -> *mut c_void;
    fn dh_frames_connect(service: *const c_char, key: *const u8, tab_id: u64, device: *mut c_void, err: *mut c_char, cap: c_int) -> *mut c_void;
    fn dh_frames_acquire(conn: *mut c_void, ring: *mut u32, slot: *mut c_int, w: *mut c_int, h: *mut c_int, scale: *mut f32, texture: *mut *mut c_void) -> c_int;
    fn dh_frames_present(conn: *mut c_void, ring: u32, slot: c_int, seq: u64, tick: u64, queue: *mut c_void);
    fn dh_frames_conn_suspend(conn: *mut c_void, on: c_int);
    fn dh_frames_conn_dead(conn: *mut c_void) -> c_int;
    fn dh_frames_conn_stats(conn: *mut c_void, sent: *mut u64, dropped: *mut u64, rings: *mut u64, ring: *mut u32, w: *mut c_int, h: *mut c_int);
    // tests/fake-app/render_macos.m
    fn fake_device_id(device: *mut c_void) -> u64;
    fn fake_queue(device: *mut c_void) -> *mut c_void;
    fn fake_render(queue: *mut c_void, texture: *mut c_void, w: c_int, h: c_int, ground: u32, rects: *const Rect, count: c_int, slow_ms: c_int);
}

/// The connection and the queue live as long as the program, so nothing here is ever freed.
struct Window {
    conn: *mut c_void,
    queue: *mut c_void,
    held: Option<Held>,
}

/// The surface that it draws on now.
struct Held {
    ring: u32,
    slot: c_int,
    size: Size,
    texture: *mut c_void,
}

pub fn open(welcome: &Welcome, key: [u8; 32]) -> Result<Box<dyn Screen>, String> {
    let service = CString::new(&*welcome.service).map_err(|_| "a name with a zero byte")?;
    let mut why = [0; 256];
    // SAFETY: the name, the key and the room for the error live until the call that takes them is over. The device and the queue
    // are given to us for good, and the first isn't null on any Mac that has a window.
    let (conn, queue) = unsafe {
        let device = dh_frames_device_for(welcome.device);
        if device.is_null() || fake_device_id(device) != welcome.device {
            return Err(format!("there is no graphics device {}, which the window uses", welcome.device));
        }
        (dh_frames_connect(service.as_ptr(), key.as_ptr(), welcome.tab, device, why.as_mut_ptr(), why.len() as c_int), fake_queue(device))
    };
    // SAFETY: it ends with a zero, whether something was written there or not.
    let why = unsafe { CStr::from_ptr(why.as_ptr()) }.to_string_lossy();
    if conn.is_null() || !why.is_empty() { Err(why.into()) } else { Ok(Box::new(Window { conn, queue, held: None })) }
}

impl Screen for Window {
    fn acquire(&mut self) -> Option<Size> {
        assert!(self.held.is_none(), "it draws on one before it asks for the next");
        let (mut ring, mut slot, mut w, mut h, mut scale, mut texture) = (0, 0, 0, 0, 0.0, ptr::null_mut());
        // SAFETY: a live connection, and six places of the right types.
        let got = unsafe { dh_frames_acquire(self.conn, &mut ring, &mut slot, &mut w, &mut h, &mut scale, &mut texture) };
        self.held = (got != 0).then_some(Held { ring, slot, size: Size { width: w as u32, height: h as u32, scale }, texture });
        self.held.as_ref().map(|held| held.size)
    }

    fn draw(&mut self, picture: &[Thing], seq: u64, tick: u64, slow: Duration) {
        let Held { ring, slot, size: Size { width, height, scale }, texture } = self.held.take().expect("a surface to draw on");
        // (whoever put the square very far away: the C side adds to it, and cuts off what is outside)
        let px = |logical: i64| (logical as f32 * scale).clamp(-1e6, 1e6) as c_int;
        let rects: Vec<Rect> = picture.iter().map(|it| Rect { x: px(it.x), y: px(it.y), w: px(it.w), h: px(it.h), rgb: it.rgb }).collect();
        let slow = c_int::try_from(slow.as_millis()).unwrap_or(c_int::MAX);
        // SAFETY: the texture is the held surface's, which stays until it is presented. The rects live until the call is over.
        unsafe {
            fake_render(self.queue, texture, width as c_int, height as c_int, GROUND, rects.as_ptr(), rects.len() as c_int, slow);
            dh_frames_present(self.conn, ring, slot, seq, tick, self.queue);
        }
    }

    fn stats(&self) -> Stats {
        let (mut stats, mut w, mut h) = (Stats::default(), 0, 0);
        // SAFETY: a live connection, and six places of the right types.
        unsafe { dh_frames_conn_stats(self.conn, &mut stats.sent, &mut stats.dropped, &mut stats.rings, &mut stats.ring, &mut w, &mut h) };
        Stats { width: w as u32, height: h as u32, ..stats }
    }

    fn gone(&self) -> bool {
        // SAFETY: a live connection.
        unsafe { dh_frames_conn_dead(self.conn) != 0 }
    }

    fn hang(&mut self) {
        // SAFETY: a live connection.
        unsafe { dh_frames_conn_suspend(self.conn, 1) }
    }
}

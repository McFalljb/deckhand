use gpui_kit::{Bounds, Pixels, Window};

use super::{Acquired, Poll};

pub fn start() -> Option<bool> {
    Some(false)
}
pub fn service() -> (String, u64) {
    (String::new(), 0)
}
pub fn chan_open(_: u64) -> bool {
    false
}
pub fn chan_key(_: u64) -> Option<[u8; 32]> {
    None
}
pub fn chan_set_proc(_: u64, _: i32) {}
pub fn chan_stop(_: u64) {}
pub fn chan_close(_: u64) {}
pub fn ring_new(_: u64, _: u32, _: u32, _: f32) -> u32 {
    0
}
pub fn ring_free(_: u64, _: u32, _: Option<u32>) {}
pub fn poll(_: u64) -> Option<Poll> {
    None
}
pub fn release_now(_: u64, _: u32, _: u32) {}
pub fn retire(_: u64, _: u32, _: u32) {}
pub fn drawn(_: u64, _: &PixelBuffer, _: Option<f64>) {}
pub fn undrawn(_: u64) {}
pub fn flush() {}
pub fn commits() -> u64 {
    0
}
pub fn latency(_: u64) -> Vec<f64> {
    Vec::new()
}
pub fn read(_: u64, _: u32, _: u32, _: [u32; 4]) -> Option<Vec<u8>> {
    None
}
pub fn surface_count(_: u64) -> usize {
    0
}
pub fn totals() -> (usize, usize, usize) {
    (0, 0, 0)
}
pub fn local_open(_: u64) -> Option<bool> {
    Some(false)
}
pub fn local_acquire(_: u64, _: u32, _: u32) -> Acquired {
    Acquired::NoChannel
}
pub fn local_writing(_: u64, _: u32, _: u32) -> bool {
    false
}
pub fn local_unacquire(_: u64, _: u32, _: u32) {}
pub fn local_frame(_: u64, _: u32, _: u32, _: u64, _: u32, _: u32) -> bool {
    false
}
pub fn test_track(_: bool, _: u32) {}
pub fn inflight_writes() -> u64 {
    0
}

/// There is none here.
#[derive(Clone)]
pub enum PixelBuffer {}

impl PixelBuffer {
    pub(crate) fn of_slot(_: u64, _: u32, _: u32) -> Option<Self> {
        None
    }
    pub fn surface_id(&self) -> u32 {
        match *self {}
    }
    pub fn size(&self) -> (u32, u32) {
        match *self {}
    }
    pub(crate) fn paint(&self, _: Bounds<Pixels>, _: &mut Window) {
        match *self {}
    }
}

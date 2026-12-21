//! src/native/frames_macos.m as safe calls. Elsewhere there are no shared surfaces: the same calls
//! answer "no channel", and no [`PixelBuffer`] can exist.
//!
//! Every call but [`start`]'s service name is for the UI thread, as in the native file: the types
//! that make them ([`crate::FrameRing`]) cannot leave it.

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub use macos::*;

#[cfg(not(target_os = "macos"))]
mod stub;
#[cfg(not(target_os = "macos"))]
pub use stub::*;

/// dh_frames_poll_t: what arrived for a tab since the last poll.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Poll {
    pub flags: u32,
    pub has_frame: i32,
    pub generation: u32,
    pub slot: u32,
    pub seq: u64,
    pub tick: u64,
    pub recv_ms: f64,
    pub cur_gen: u32,
    pub done_gen: u32,
    pub rx: u64,
    pub replaced: u64,
    pub stale: u64,
    pub rejected: u64,
    pub content_w: u32,
    pub content_h: u32,
}

pub const CONNECTED: u32 = 1;
pub const DEAD: u32 = 2;
pub const STALLED: u32 = 4;
pub const REJECTED: u32 = 8;

/// What dh_frames_local_acquire answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Acquired {
    /// The producer's until it is given (`local_frame`) or put back.
    Slot { generation: u32, slot: u32, surface: *mut std::ffi::c_void, texture: *mut std::ffi::c_void },
    /// No ring this large: make one, then ask again.
    NeedsRing,
    /// Every slot is on screen or still drawn by the GPU: drop the frame.
    Busy,
    /// No such local channel.
    NoChannel,
}

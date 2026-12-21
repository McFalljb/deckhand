//! Zero-copy GPU surfaces shared with another process, or drawn by this one, shown by the window
//! (docs/ENGINE-BRIDGE.md §2).
//!
//! - [`frame_service`]: the Mach service apps connect to, for window.facts.
//! - [`FrameRing`]: one tab's ring of IOSurfaces and its rules.
//! - [`SurfaceSlot`]: a ring on screen. [`SurfaceSlot::watch`] wakes a view when a frame arrives,
//!   [`SurfaceSlot::element`] draws the newest one.
//!
//! An app tab uses [`FrameRing::for_app`]; a browser tab, whose frames this process paints,
//! [`FrameRing::local`]. Off macOS neither can be opened, and everything else is the same.
//!
//! A [`PixelBuffer`] comes from its ring only, which owns the slots' memory:
//!
//! ```compile_fail,E0624
//! let _ = deckhand_surfaces::PixelBuffer::of_slot(1, 1, 0);
//! ```

mod ring;
mod slot;
mod sys;
mod wake;

pub use ring::{Frame, FrameRing, FrameService, Polled, SLOTS, SurfaceError, frame_service};
pub use slot::{GpuSurfaceElement, SurfaceFit, SurfaceLayout, SurfaceSlot};
pub use sys::{Acquired, PixelBuffer};

/// For tests: what is alive in this process, and writes into slots the GPU was still reading.
pub mod testing {
    pub use crate::sys::{inflight_writes, test_track, totals};
}

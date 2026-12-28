//! Parts of the lifecycle rig used by the whole-system test binary.

pub mod core;
pub mod gives_way;
pub mod installs;
#[cfg(target_os = "macos")]
pub mod jobs;
pub mod logs;
pub(crate) mod rig;
pub mod stand_in;
#[cfg(target_os = "linux")]
pub mod steps;
pub mod trials;
#[cfg(target_os = "linux")]
pub mod units;

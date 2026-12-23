//! The window ↔ core contract, Rust side (docs/plans/gpui-frontend-rewrite.md, W0-B).
//!
//! - [`frame`]: src/corewire v1's frames, checked against tests/framed-wire/v1/.
//! - [`skew`], [`hello`]: the framed hello and version skew.
//! - [`msg`]: channel 0's JSON messages both ways; [`view_store`]: the view stream's copy.
//! - [`facts`], [`commands`], [`request`], [`doc`], [`result`]: their typed bodies.
//! - [`trust`]: the peer and code-signature checks; [`transport`]: the threaded socket transport.
//! - [`watcher`]: the file watcher that reports Fs_Changed.

pub mod wire_enum;

pub mod commands;
pub mod doc;
pub mod facts;
pub mod frame;
pub mod hello;
pub mod msg;
pub mod request;
pub mod result;
pub mod skew;
pub mod transport;
pub mod view_store;
pub mod watcher;

pub use commands::WindowCommand;
pub use deckhand_trust as trust;
pub use frame::{Frame, Kind, OwnedFrame, Stream};
pub use msg::CoreMsg;
pub use request::{WindowHost, WindowReply, WindowRequest, run_request};
pub use transport::{CloseReason, SendError, Transport};
pub use view_store::ViewStore;

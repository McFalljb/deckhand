//! The window ↔ core contract, Rust side (docs/plans/gpui-frontend-rewrite.md, W0-B).
//!
//! - [`frame`]: src/corewire v1's frames, checked against tests/framed-wire/v1/.
//! - [`version`]: a released version.
//! - [`msg`]: channel 0's JSON messages both ways.
//! - [`facts`], [`commands`], [`request`], [`doc`], [`result`]: their typed bodies.
//! - [`trust`]: the peer and code-signature checks; [`transport`]: the threaded socket transport.
//! - [`watcher`]: the file watcher that reports Fs_Changed.

pub mod wire_enum;

pub mod commands;
pub mod doc;
pub mod facts;
pub mod frame;
pub mod msg;
pub mod request;
pub mod result;
pub mod transport;
pub mod version;
pub mod watcher;

pub use commands::WindowCommand;
pub use deckhand_trust as trust;
pub use frame::{Frame, Kind, OwnedFrame, Stream};
pub use msg::CoreMsg;
pub use request::{WindowReply, WindowRequest};
pub use transport::{CloseReason, SendError, Transport};

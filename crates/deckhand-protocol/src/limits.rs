//! The bounds of the client wire. Every one is about memory or the network, never about how much a person
//! may have. What happens at each is a refusal of that message, or the end of a link that breaks framing.
//! The operational limits (queues, pending requests, workers) are the core's: `deckhand-core::limits`.

use crate::json::JsonLimits;

/// One frame's payload, and one JSON message. A larger one ends the link: the reader can't find the next.
pub const FRAME_BYTES_MAX: u32 = 16 << 20;
/// A client's first message: nobody has said yet who they are. A larger one ends the link.
pub const HELLO_BYTES_MAX: u32 = 16 << 10;
/// One message of a client that speaks lines. A longer one ends the link.
pub const LINE_BYTES_MAX: u32 = 1 << 20;
/// Terminal bytes in one frame, so a flood of output can't hold up a message behind it. More are sent as
/// several frames; a larger frame ends the link.
pub const TERMINAL_CHUNK_MAX: u32 = 64 << 10;

/// The first message.
pub const HELLO_JSON: JsonLimits = JsonLimits { depth: 8, keys: 256 };
/// What a client sends. The deepest real one nests under 20.
pub const CLIENT_JSON: JsonLimits = JsonLimits { depth: 64, keys: 65_536 };
/// What the core sends: a view of everything can hold many rows.
pub const CORE_JSON: JsonLimits = JsonLimits { depth: 64, keys: 2_000_000 };

/// A name, title or label: one line. Longer ones are refused.
pub const LINE_CHARS_MAX: usize = 512;
/// A prompt, a message or a file's new text in one command. Longer ones are refused.
pub const TEXT_BYTES_MAX: usize = 8 << 20;
/// A path: what the systems we run on take.
pub const PATH_BYTES_MAX: usize = 4096;
/// The part of an id a harness, a plugin or a person chose.
pub const ID_BYTES_MAX: usize = 128;

/// Changes in one `doc.edit`, and the text they put in. A larger edit is refused and sent as several.
pub const DOC_OPS_MAX: usize = 1000;
pub const DOC_EDIT_BYTES_MAX: usize = 1 << 20;

/// An image a document shows. A larger one is refused with `too_large`.
pub const IMAGE_BYTES_MAX: u64 = 20 << 20;
/// How a document names an image, as written in it.
pub const IMAGE_SOURCE_BYTES_MAX: usize = 4096;
/// An image's bytes travel in pieces of this size, so that a link stays usable meanwhile.
pub const IMAGE_CHUNK_BYTES: u32 = 256 << 10;

/// Columns and rows of a terminal. Outside of these a size is refused.
pub const GRID_MAX: u16 = 4096;

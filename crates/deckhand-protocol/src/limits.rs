//! The bounds of the client wire. Every one is about memory or the network, never about how much a person
//! may have. What happens at each is a refusal of that message, or the end of a link that breaks framing.
//! Beside each stands who enforces it, and that is where it is tested.
//! The operational limits (queues, pending requests, workers) are the core's: `deckhand-core::limits`.

use crate::json::JsonLimits;

/// One frame's payload, and one JSON message, whether it goes in a frame or as a line: what was taken from a link of
/// the one kind can be passed on over the other. A larger one ends the link: the reader can't find the next.
/// `Frame::split`, `split_line`.
pub const FRAME_BYTES_MAX: u32 = 16 << 20;
/// A client's first message: nobody has said yet who they are. A larger one ends the link. `read_hello`.
pub const HELLO_BYTES_MAX: u32 = 16 << 10;
/// Bytes of a stream in one frame, so neither a flood of output nor a large file holds up a message behind
/// it. More are sent as several frames; a larger frame ends the link. `Frame::split`.
pub const CHUNK_BYTES_MAX: u32 = 64 << 10;

/// The first message. `read_hello`.
pub const HELLO_JSON: JsonLimits = JsonLimits { depth: 8, keys: 256 };
/// Somebody else's JSON inside a message: what an app, a plugin or a page says. `json::Json`.
///
/// **Whatever is taken from somebody can be passed on.** So what can stand in a message has limits of its own, and
/// each message around it has room for it, for its own fields, and for what the next one adds.
pub const JSON: JsonLimits = JsonLimits { depth: 64, keys: 60_000 };
pub const JSON_BYTES_MAX: usize = 1 << 20;
/// What a client sends. A larger one is refused, and the link goes on. `read_client`.
pub const CLIENT_BYTES_MAX: u32 = FRAME_BYTES_MAX - PASSING_ON_BYTES_MAX;
pub const CLIENT_JSON: JsonLimits = JsonLimits { depth: 80, keys: 65_536 };
/// The same, passed on by the Deckhand of another machine: with an agent's rights beside the command, which say
/// at most this much. `read_passed_on`.
pub const PASSED_ON_JSON: JsonLimits = JsonLimits { depth: 96, keys: CLIENT_JSON.keys + 1024 };
pub const PASSING_ON_BYTES_MAX: u32 = 64 << 10;
/// What the core sends: a view of everything can hold many rows. `read_core`, `Replica::large`.
pub const CORE_JSON: JsonLimits = JsonLimits { depth: 96, keys: 2_000_000 };

/// The most memory that reading a client's message takes, for each byte of it. `read_client`.
pub const READ_FACTOR_MAX: usize = 5;

/// A name, title or label: one line. Longer ones are refused. `text::Line`.
pub const LINE_CHARS_MAX: usize = 512;
/// A prompt or a message in one command, as it is written in JSON: a line end takes two bytes there. Longer ones
/// are refused. `text::Text`.
pub const TEXT_BYTES_MAX: usize = 8 << 20;
/// A web address that is sent: signed ones and those with a whole question in them are long. Longer ones are refused.
/// `text::WebAddress`.
pub const URL_BYTES_MAX: usize = 64 << 10;
/// A path: what the systems we run on take. `text::HostPath`, `text::FileArg`.
pub const PATH_BYTES_MAX: usize = 4096;
/// What somebody searches for in files.
pub const SEARCH_BYTES_MAX: usize = 4096;
/// The part of an id a harness, a plugin or a person chose. `id::Name`.
pub const ID_BYTES_MAX: usize = 128;

/// What went wrong besides, of something that is done. More are refused. `activity::Succeeded`, `agent::TaskEndedFact`.
pub const WARNINGS_MAX: usize = 32;
/// Lines that a watch has matched, in one report: as many as v1 told at once. More are refused, and only counted by whoever
/// reports. `agent::TaskOutputFact`.
pub const MATCHED_MAX: usize = 20;

/// The sentence of a refusal, and each text or value in its detail. Longer ones are cut, whoever made them, so that
/// every request can be refused in one frame. `Refusal`.
pub const REFUSAL_BYTES_MAX: usize = 4 << 10;
pub const REFUSAL_DETAIL_BYTES_MAX: usize = 64 << 10;

/// Changes in one `doc.edit`, and the text they put in. A larger edit is refused and sent as several.
/// `DocEdit::check`.
pub const DOC_OPS_MAX: usize = 1000;
pub const DOC_EDIT_BYTES_MAX: usize = 1 << 20;
/// A document. A larger file isn't opened: `too_large`. The core when it opens one, `stream::Incoming`.
pub const DOC_BYTES_MAX: u64 = 20 << 20;

/// An image a document shows. A larger one is refused with `too_large`. The core, `stream::Incoming`.
pub const IMAGE_BYTES_MAX: u64 = 20 << 20;
/// How a document names an image, as written in it. `DocImage::check`, `ImageRoute::read`.
pub const IMAGE_SOURCE_BYTES_MAX: usize = 4096;
/// All views together, as JSON. `Replica::large`.
pub const VIEWS_BYTES_MAX: u64 = 256 << 20;

/// A `service.toml`. `ServiceSave::check`, and the core when it reads one.
pub const SERVICE_TOML_BYTES_MAX: usize = 64 << 10;

/// What a plugin host is given to begin with: the source of each of its workers among it. `HostSettings::write`, and the host.
pub const HOST_SETTINGS_BYTES_MAX: u32 = 8 << 20;
/// A `worker/main.js`, and a file for `deckhand do`. The plugin host, and the core when it reads a package.
pub const WORKER_SOURCE_BYTES_MAX: usize = 256 << 10;
pub const SCRIPT_BYTES_MAX: usize = 1 << 20;

/// What `app.call` hands to an app. `AppCall::check`.
pub const APP_PARAMS_BYTES_MAX: usize = 256 << 10;
/// One line to an app's program or from it: the largest JSON of somebody else's, with room for what the protocol puts
/// around it. A larger one is refused, and ends the link of an app that sends it. `text::AppLine`, `split_line`.
pub const APP_LINE_BYTES_MAX: u32 = JSON_BYTES_MAX as u32 + 4096;

/// Columns and rows of a terminal, as the session holder has them. Outside of these a size is refused. `Grid::check`.
pub const COLUMNS_MAX: u16 = 2000;
pub const ROWS_MAX: u16 = 1000;

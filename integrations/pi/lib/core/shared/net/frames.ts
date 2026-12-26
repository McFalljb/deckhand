// Made by scripts/share-link.mjs from web/src/net/frames.ts. Don't edit: change it there, and run the script.

// How messages and the bytes of streams share the WebSocket: `frame.rs` in the protocol crate. One binary message is
// exactly one frame: [channel u32][kind u8][length u32][payload], numbers little-endian.

import { CHUNK_BYTES_MAX, CLIENT_BYTES_MAX, COLUMNS_MAX, FRAME_BYTES_MAX, HEADER_BYTES, ROWS_MAX, type Grid, type PictureFormat } from "./protocol.ts";

/** A frame of a stream: a terminal, or something large. `offset`: where in the stream it stands. */
export type StreamFrame =
  | { readonly kind: "data" | "report"; readonly channel: number; readonly offset: number; readonly bytes: Uint8Array }
  | { readonly kind: "snapshot"; readonly channel: number; readonly offset: number; readonly grid: Grid; readonly format: PictureFormat; readonly bytes: Uint8Array }
  | { readonly kind: "resize"; readonly channel: number; readonly offset: number; readonly grid: Grid }
  | { readonly kind: "scroll"; readonly channel: number; readonly offset: number }
  | { readonly kind: "credit"; readonly channel: number; readonly bytes: number }
  | { readonly kind: "close"; readonly channel: number }
  | { readonly kind: "focus"; readonly channel: number; readonly gained: boolean };
export type Frame = { readonly kind: "message"; readonly bytes: Uint8Array } | StreamFrame | { readonly kind: "unknown" };

const KINDS = { data: 1, snapshot: 2, resize: 3, credit: 4, close: 5, focus: 6, message: 7, report: 8, scroll: 9 } as const;
const FORMATS: readonly PictureFormat[] = ["vt", "ghostty"]; // 1 and 2
const NOTHING = new Uint8Array(0);

/** The frame in a WebSocket message. `null`: it isn't exactly one, and nobody can say what comes next. */
export function readFrame(message: Uint8Array): Frame | null {
  if (message.length < HEADER_BYTES) return null;
  const head = new DataView(message.buffer, message.byteOffset, message.byteLength);
  const channel = head.getUint32(0, true), kind = message[4], length = head.getUint32(5, true);
  if (length > FRAME_BYTES_MAX || HEADER_BYTES + length !== message.length) return null;
  if (kind < KINDS.data || kind > KINDS.scroll) return { kind: "unknown" };
  if ((kind === KINDS.message) !== (channel === 0)) return null;
  const all = message.subarray(HEADER_BYTES);
  switch (kind) {
    case KINDS.message:
      return { kind: "message", bytes: all };
    case KINDS.credit:
      return length === 4 ? { kind: "credit", channel, bytes: head.getUint32(HEADER_BYTES, true) } : null;
    case KINDS.close:
      return length === 0 ? { kind: "close", channel } : null;
    case KINDS.focus:
      return length === 1 && all[0] <= 1 ? { kind: "focus", channel, gained: all[0] === 1 } : null;
  }
  if (length < 8) return null;
  const offset = head.getUint32(HEADER_BYTES, true) + head.getUint32(HEADER_BYTES + 4, true) * 2 ** 32;
  if (!Number.isSafeInteger(offset)) return null;
  if (kind === KINDS.data || kind === KINDS.report) return length > 8 + CHUNK_BYTES_MAX ? null : { kind: kind === KINDS.data ? "data" : "report", channel, offset, bytes: all.subarray(8) };
  if (kind === KINDS.scroll) return length === 8 ? { kind: "scroll", channel, offset } : null;
  const grid = length >= 16 ? readGrid(head, HEADER_BYTES + 8) : null;
  if (!grid) return null;
  if (kind === KINDS.resize) return length === 16 ? { kind: "resize", channel, offset, grid } : null;
  const format = FORMATS[all[16] - 1];
  return format ? { kind: "snapshot", channel, offset, grid, format, bytes: all.subarray(17) } : null;
}

function readGrid(from: DataView, at: number): Grid | null {
  const [cols, rows, width, height] = [0, 2, 4, 6].map((side) => from.getUint16(at + side, true));
  return cols && rows && cols <= COLUMNS_MAX && rows <= ROWS_MAX ? { cols, rows, width, height } : null;
}

/** The frame as one WebSocket message. Whoever makes frames cuts them first: one that is too large is their mistake. */
export function writeFrame(frame: Exclude<Frame, { kind: "unknown" }>): Uint8Array<ArrayBuffer> {
  const bytes = "bytes" in frame && typeof frame.bytes === "object" ? frame.bytes : NOTHING;
  const fields = { message: 0, data: 8, report: 8, snapshot: 17, resize: 16, scroll: 8, credit: 4, close: 0, focus: 1 }[frame.kind];
  const length = fields + bytes.length;
  if (length > FRAME_BYTES_MAX || ((frame.kind === "data" || frame.kind === "report") && bytes.length > CHUNK_BYTES_MAX)) throw new RangeError(`a frame of ${length} bytes`);
  const out = new Uint8Array(HEADER_BYTES + length), head = new DataView(out.buffer);
  head.setUint32(0, frame.kind === "message" ? 0 : frame.channel, true);
  out[4] = KINDS[frame.kind];
  head.setUint32(5, length, true);
  out.set(bytes, HEADER_BYTES + fields);
  if (frame.kind === "credit") head.setUint32(HEADER_BYTES, frame.bytes, true);
  if (frame.kind === "focus") out[HEADER_BYTES] = frame.gained ? 1 : 0;
  if ("offset" in frame) {
    head.setUint32(HEADER_BYTES, frame.offset % 2 ** 32, true);
    head.setUint32(HEADER_BYTES + 4, Math.floor(frame.offset / 2 ** 32), true);
  }
  if ("grid" in frame) [frame.grid.cols, frame.grid.rows, frame.grid.width, frame.grid.height].forEach((side, i) => head.setUint16(HEADER_BYTES + 8 + 2 * i, side, true));
  if (frame.kind === "snapshot") out[HEADER_BYTES + 16] = 1 + FORMATS.indexOf(frame.format);
  return out;
}

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

/** A message as the frame that carries it. */
export const writeMessage = (message: object): Uint8Array<ArrayBuffer> => writeFrame({ kind: "message", bytes: encoder.encode(JSON.stringify(message)) });
/** The same, for what the user can make as large as they like. `null`: the core takes nothing so large from a page. */
export function writeRequest(message: object): Uint8Array<ArrayBuffer> | null {
  const bytes = encoder.encode(JSON.stringify(message));
  return bytes.length > CLIENT_BYTES_MAX ? null : writeFrame({ kind: "message", bytes });
}
/** The text in these bytes, a mark at its beginning included. It throws if they aren't UTF-8. */
export const textOf = (bytes: Uint8Array): string => decoder.decode(bytes);

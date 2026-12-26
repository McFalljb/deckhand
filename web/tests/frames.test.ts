// Frames as the protocol crate writes them (crates/deckhand-protocol/src/frame.rs has the same bytes in its tests), and
// what is taken from a stream.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { test } from "node:test";
import fc from "fast-check";
import { readFrame, textOf, writeFrame, writeMessage, writeRequest, type Frame } from "../src/net/frames.ts";
import { CHUNK_BYTES_MAX, CLIENT_BYTES_MAX, COLUMNS_MAX, FRAME_BYTES_MAX, ROWS_MAX, type Streamed } from "../src/net/protocol.ts";
import { Channels, type Payload } from "../src/net/streams.ts";
import { Sha256 } from "../src/sha256.ts";

const bytes = (text: string) => Uint8Array.from(text, (c) => c.charCodeAt(0));
const GRID = { cols: 80, rows: 24, width: 720, height: 444 };

const CASES: [Frame, string][] = [
  [{ kind: "message", bytes: bytes("{}") }, "\0\0\0\0\x07\x02\0\0\0{}"],
  [{ kind: "data", channel: 1, offset: 258, bytes: bytes("ls") }, "\x01\0\0\0\x01\x0a\0\0\0\x02\x01\0\0\0\0\0\0ls"],
  [{ kind: "snapshot", channel: 1, offset: 3, grid: GRID, format: "vt", bytes: bytes("$") }, "\x01\0\0\0\x02\x12\0\0\0\x03\0\0\0\0\0\0\0\x50\0\x18\0\xd0\x02\xbc\x01\x01$"],
  [{ kind: "resize", channel: 2, offset: 3, grid: GRID }, "\x02\0\0\0\x03\x10\0\0\0\x03\0\0\0\0\0\0\0\x50\0\x18\0\xd0\x02\xbc\x01"],
  [{ kind: "credit", channel: 256, bytes: 65536 }, "\0\x01\0\0\x04\x04\0\0\0\0\0\x01\0"],
  [{ kind: "close", channel: 1 }, "\x01\0\0\0\x05\0\0\0\0"],
  [{ kind: "focus", channel: 1, gained: true }, "\x01\0\0\0\x06\x01\0\0\0\x01"],
  [{ kind: "report", channel: 1, offset: 258, bytes: bytes("\x1b[I") }, "\x01\0\0\0\x08\x0b\0\0\0\x02\x01\0\0\0\0\0\0\x1b[I"],
  [{ kind: "scroll", channel: 1, offset: 3 }, "\x01\0\0\0\x09\x08\0\0\0\x03\0\0\0\0\0\0\0"],
];

test("the bytes are those of the core", () => {
  for (const [frame, text] of CASES) {
    assert.deepEqual(writeFrame(frame as never), bytes(text), frame.kind);
    assert.deepEqual(readFrame(bytes(text)), frame, frame.kind);
  }
  assert.deepEqual(readFrame(bytes("\x09\0\0\0\xc8\0\0\0\0")), { kind: "unknown" }, "a kind of a later build is skipped");
});

test("what isn't exactly one frame is none", () => {
  const raw = (channel: number, kind: number, payload: number[]) => {
    const out = new Uint8Array(9 + payload.length), head = new DataView(out.buffer);
    head.setUint32(0, channel, true);
    head.setUint32(5, payload.length, true);
    out[4] = kind;
    out.set(payload, 9);
    return out;
  };
  const zeros = (n: number) => new Array(n).fill(0), grid = [80, 0, 24, 0, 9, 0, 18, 0];
  const side = (cols: number, rows = 24) => [...zeros(8), cols & 255, cols >> 8, rows & 255, rows >> 8, ...grid.slice(4)];
  for (const [what, frame] of [
    ["a message on a channel", raw(1, 7, [123, 125])],
    ...[1, 2, 3, 4, 5, 6, 8, 9].map((kind) => [`kind ${kind} on channel 0`, raw(0, kind, zeros(17))] as const),
    ["half an offset", raw(1, 1, zeros(7))], ["no format", raw(1, 2, [...zeros(8), ...grid])], ["another format", raw(1, 2, [...zeros(8), ...grid, 3])],
    ["a size too short", raw(1, 3, zeros(15))], ["and too long", raw(1, 3, [...zeros(8), ...grid, 0])], ["no columns", raw(1, 3, side(0))], ["too many columns", raw(1, 3, side(COLUMNS_MAX + 1))], ["no rows", raw(1, 3, side(80, 0))], ["too many rows", raw(1, 3, side(80, ROWS_MAX + 1))],
    ["credit", raw(1, 4, zeros(3))], ["close", raw(1, 5, [0])], ["focus", raw(1, 6, [2])],
    ["an offset that JavaScript rounds", raw(1, 1, [0, 0, 0, 0, 0, 0, 32, 0])],
    ["a piece that is too large", raw(1, 1, zeros(9 + CHUNK_BYTES_MAX))], ["and one of a report", raw(1, 8, zeros(9 + CHUNK_BYTES_MAX))], ["a scroll too short", raw(1, 9, zeros(7))], ["and too long", raw(1, 9, zeros(9))],
    ["half a header", raw(1, 5, []).subarray(0, 8)], ["a byte too few", raw(0, 7, [123, 125]).subarray(0, 10)], ["a byte too many", Uint8Array.from([...raw(0, 7, []), 0])],
  ] as const) assert.equal(readFrame(frame), null, what);
  assert.ok(readFrame(raw(1, 3, side(COLUMNS_MAX, ROWS_MAX))) && readFrame(raw(1, 1, zeros(8 + CHUNK_BYTES_MAX))) && readFrame(raw(1, 1, [255, 255, 255, 255, 255, 255, 31, 0])));
  assert.throws(() => writeFrame({ kind: "data", channel: 1, offset: 0, bytes: new Uint8Array(CHUNK_BYTES_MAX + 1) }), RangeError);
  assert.throws(() => writeFrame({ kind: "message", bytes: new Uint8Array(FRAME_BYTES_MAX + 1) }), RangeError);
  const most = "x".repeat(CLIENT_BYTES_MAX - 2); // and two quotes
  assert.deepEqual([writeRequest(most as never)!.length, writeRequest((most + "x") as never)], [CLIENT_BYTES_MAX + 9, null]);
});

test("frames come back as they were, and no bytes make it throw", () => {
  const channel = fc.integer({ min: 1, max: 0xffffffff }), offset = fc.maxSafeNat(), some = fc.uint8Array({ maxLength: 40 });
  const grid = fc.record({ cols: fc.integer({ min: 1, max: COLUMNS_MAX }), rows: fc.integer({ min: 1, max: ROWS_MAX }), width: fc.integer({ min: 0, max: 0xffff }), height: fc.integer({ min: 0, max: 0xffff }) }, { noNullPrototype: true });
  const is = <K extends Frame["kind"]>(kind: K) => fc.constant(kind);
  const frame = fc.oneof(
    fc.record({ kind: is("message"), bytes: some }, { noNullPrototype: true }), fc.record({ kind: fc.constantFrom("data" as const, "report" as const), channel, offset, bytes: some }, { noNullPrototype: true }), fc.record({ kind: is("scroll"), channel, offset }, { noNullPrototype: true }),
    fc.record({ kind: is("snapshot"), channel, offset, grid, format: fc.constantFrom("vt" as const, "ghostty" as const), bytes: some }, { noNullPrototype: true }), fc.record({ kind: is("resize"), channel, offset, grid }, { noNullPrototype: true }),
    fc.record({ kind: is("credit"), channel, bytes: fc.integer({ min: 0, max: 0xffffffff }) }, { noNullPrototype: true }), fc.record({ kind: is("close"), channel }, { noNullPrototype: true }), fc.record({ kind: is("focus"), channel, gained: fc.boolean() }, { noNullPrototype: true }),
  );
  fc.assert(fc.property(frame, (it) => assert.deepEqual(readFrame(writeFrame(it)), it)));
  fc.assert(fc.property(fc.uint8Array({ maxLength: 60 }), (it) => void readFrame(it)));
});

test("a text keeps every character, and what isn't UTF-8 is no text", () => {
  for (const text of ["", "\ufeffa\r\nb\r", "ä€𝄞\0"]) assert.equal(textOf(new TextEncoder().encode(text)), text);
  assert.deepEqual(readFrame(writeMessage({ a: "ä" })), { kind: "message", bytes: new TextEncoder().encode('{"a":"ä"}') });
  assert.throws(() => textOf(Uint8Array.of(0xff, 0xfe)));
});

test("a hash is the same however its pieces are cut", () => {
  fc.assert(fc.property(fc.array(fc.uint8Array({ maxLength: 200 }), { maxLength: 6 }), (pieces) => {
    const [ours, theirs] = [new Sha256(), createHash("sha256")];
    for (const piece of pieces) ours.add(piece), theirs.update(piece);
    assert.equal(ours.hex(), theirs.digest("hex"));
  }));
});

// ---- streams

const streamed = (bytes: Uint8Array, channel = 5): Streamed => ({ channel, bytes: bytes.length, hash: createHash("sha256").update(bytes).digest("hex") });
function receiving(of: Streamed, max = 1000) {
  const channels = new Channels(() => false), ends: Payload[] = [];
  channels.receive(of, max, (payload) => ends.push(payload));
  const data = (offset: number, piece: Uint8Array) => channels.frame({ kind: "data", channel: of.channel, offset, bytes: piece });
  return { channels, ends, data, close: () => channels.frame({ kind: "close", channel: of.channel }) };
}

test("something large is there when all of it is, and never before", () => {
  const text = bytes("hello, large world"), it = receiving(streamed(text));
  it.data(0, text.subarray(0, 7));
  it.channels.frame({ kind: "data", channel: 6, offset: 0, bytes: text }); // another stream's, in between
  it.data(7, text.subarray(7));
  assert.deepEqual(it.ends, []);
  it.close();
  it.close();
  assert.deepEqual(it.ends, [{ end: "whole", bytes: text }]);
  const empty = receiving(streamed(bytes("")));
  empty.close();
  assert.deepEqual(empty.ends, [{ end: "whole", bytes: bytes("") }], "an empty file");
});

test("what isn't whole is nothing, and is told once", () => {
  const text = bytes("0123456789"), lost = (why: string) => [{ end: "lost", why }];
  const over = receiving(streamed(text), 9);
  assert.deepEqual(over.ends, lost("too_large"));
  for (const [why, run] of [
    ["gap", (it) => it.data(5, text.subarray(5))],
    ["gap", (it) => (it.data(0, text.subarray(0, 4)), it.data(0, text.subarray(0, 4)))],
    ["damaged", (it) => it.data(0, bytes("0123456789x"))],
    ["damaged", (it) => (it.data(0, text.subarray(0, 9)), it.close())],
    ["damaged", (it) => (it.data(0, bytes("012345678x")), it.close())],
    ["damaged", (it) => it.channels.frame({ kind: "credit", channel: 5, bytes: 1 })],
    ["link", (it) => (it.data(0, text.subarray(0, 9)), it.channels.lost())],
  ] as [string, (it: ReturnType<typeof receiving>) => void][]) {
    const it = receiving(streamed(text));
    run(it);
    it.data(0, text);
    it.close();
    it.channels.lost();
    assert.deepEqual(it.ends, lost(why), why);
  }
});

test("a channel that closed can be another stream's, and whoever had the first neither stops nor writes to that one", () => {
  const heard: string[] = [], sent: unknown[] = [];
  const channels = new Channels((frame) => sent.push(frame) > 0);
  const listen = (name: string) => channels.listen(3, { frame: (frame) => heard.push(`${name} ${frame.kind}`), lost: () => heard.push(`${name} lost`) });
  const credit = { kind: "credit", bytes: 1 } as const;
  const first = listen("first");
  assert.equal(first.send(credit), true);
  channels.frame({ kind: "close", channel: 3 });
  assert.equal(first.send(credit), false, "it closed");
  const second = listen("second");
  first.stop();
  assert.deepEqual([first.send(credit), second.send(credit)], [false, true]);
  channels.frame({ ...credit, channel: 3 });
  channels.lost();
  assert.equal(second.send(credit), false, "its link went");
  const third = listen("third");
  third.stop();
  assert.equal(third.send(credit), false, "it was stopped");
  channels.frame({ ...credit, channel: 3 });
  assert.deepEqual(heard, ["first close", "second credit", "second lost"]);
  assert.deepEqual(sent, [{ ...credit, channel: 3 }, { ...credit, channel: 3 }]);
});

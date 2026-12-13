// The frame codec against the core's golden frames (tests/framed-wire/v1/, frozen forever).

import fc from "fast-check";
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { decodeFrame, decodeSnapshot, encodeFrame, HEADER_SIZE, Kind, MAX_PAYLOAD, text } from "../src/wire.ts";

const dir = join(import.meta.dirname, "../../tests/framed-wire/v1");
const golden = (name: string) => new Uint8Array(readFileSync(join(dir, name)));

const CASES: [string, number, number, string][] = [
  ["data-json.bin", 0, Kind.Data, '{"id":1,"method":"state.subscribe"}'],
  ["data-terminal.bin", 7, Kind.Data, "ls\r"],
  ["snapshot.bin", 0x01020304, Kind.Snapshot, ""],
  ["resize.bin", 7, Kind.Resize, ""],
  ["credit.bin", 7, Kind.Credit, ""],
  ["close.bin", 7, Kind.Close, ""],
  ["focus.bin", 0xffffffff, Kind.Focus, ""],
];

test("golden frames decode and encode to the same bytes", () => {
  for (const [name, channel, kind, payload] of CASES) {
    const bytes = golden(name);
    const f = decodeFrame(bytes);
    assert.ok(f, name);
    assert.equal(f.channel, channel, name);
    assert.equal(f.kind, kind, name);
    assert.equal(text(f.payload), payload, name);
    assert.deepEqual(encodeFrame(f.channel, f.kind, f.payload), bytes, name);
  }
});

test("a snapshot payload splits into meta and body", () => {
  const meta = new TextEncoder().encode('{"format":"vt","offset":42,"cols":80,"rows":24,"inexact":true}');
  const body = new TextEncoder().encode("\x1b[Hhello");
  const p = new Uint8Array(4 + meta.length + body.length);
  new DataView(p.buffer).setUint32(0, meta.length, true);
  p.set(meta, 4);
  p.set(body, 4 + meta.length);
  const s = decodeSnapshot(p);
  assert.ok(s);
  assert.equal(s.meta.format, "vt");
  assert.equal(s.meta.cols, 80);
  assert.equal(text(s.body), "\x1b[Hhello");
  assert.equal(decodeSnapshot(p.subarray(0, 10)), null); // meta cut short
});

test("wire: arbitrary messages survive byte fragmentation; only exact frames decode", () => {
  const sometimes = { multi: 0, header: 0, payload: 0, trailing: 0, oversized: 0 };
  const frame = fc.record({ channel: fc.nat(0xffffffff), kind: fc.nat(255), payload: fc.uint8Array({ maxLength: 256 }) }, { noNullPrototype: true });
  const chunks = fc.array(fc.integer({ min: 1, max: 64 }), { maxLength: 64 });
  fc.assert(fc.property(fc.array(frame, { minLength: 1, maxLength: 6 }), chunks, (messages, widths) => {
    const stream = new Uint8Array(messages.reduce((n, m) => n + HEADER_SIZE + m.payload.length, 0));
    let end = 0;
    for (const m of messages) {
      const bytes = encodeFrame(m.channel, m.kind, m.payload);
      assert.deepEqual(decodeFrame(bytes), m);
      assert.equal(decodeFrame(bytes.subarray(0, HEADER_SIZE - 1)), null);
      assert.equal(decodeFrame(bytes.subarray(0, -1)), null);
      assert.equal(decodeFrame(Uint8Array.of(...bytes, 0)), null);
      stream.set(bytes, end);
      end += bytes.length;
    }
    // WebSocket supplies the message boundaries. Deliver bytes in arbitrary chunks,
    // including chunks spanning frames, but never accept an incomplete message.
    const received = new Uint8Array(stream.length + 5);
    const decoded = [];
    let start = 5, at = 5;
    for (const width of [...widths, stream.length]) {
      const chunk = stream.subarray(at - 5, at - 5 + width);
      received.set(chunk, at);
      at += chunk.length;
      while (start < at) {
        const available = received.subarray(start, at);
        if (available.length < HEADER_SIZE) {
          assert.equal(decodeFrame(available), null);
          sometimes.header++;
          break;
        }
        const next = start + HEADER_SIZE + new DataView(received.buffer, start).getUint32(5, true);
        if (at < next) {
          assert.equal(decodeFrame(available), null);
          if (available.length > HEADER_SIZE) sometimes.payload++;
          break;
        }
        if (at > next) {
          assert.equal(decodeFrame(available), null);
          sometimes.trailing++;
        }
        decoded.push(decodeFrame(received.subarray(start, next)));
        start = next;
      }
      if (at === received.length) break;
    }
    assert.deepEqual(decoded, messages);
    if (decoded.length > 1) sometimes.multi++;
    new DataView(stream.buffer).setUint32(5, MAX_PAYLOAD + 1 + messages[0].kind, true);
    assert.equal(decodeFrame(stream), null);
    sometimes.oversized++;
  }), { seed: 4242, numRuns: 50 });
  // A length mismatch alone must not be what rejects an oversized frame.
  const over = new Uint8Array(HEADER_SIZE + MAX_PAYLOAD + 1);
  new DataView(over.buffer).setUint32(5, MAX_PAYLOAD + 1, true);
  assert.equal(decodeFrame(over.subarray(0, HEADER_SIZE)), null);
  assert.equal(decodeFrame(over), null);
  assert.throws(() => encodeFrame(1, Kind.Data, over.subarray(HEADER_SIZE)), RangeError);
  for (const [branch, n] of Object.entries(sometimes)) assert.ok(n, branch);
});

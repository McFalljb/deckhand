// The web editor over the core's document (web/src/net/doc.ts, views/Editor.tsx): UTF-8 offsets
// and {at, del, ins} ops on the wire, the transform's convergence (generated), clients and a
// reference sequencer converging under any delivery order with the core's link_serial tie-break,
// "\r\n" files kept "\r\n", and the proof: an optimistic local edit, a server patch rebased under
// it, an external disk conflict and a save.
//
// The fake core below follows src/core/doc_service.odin, not this client: doc_open takes path or
// tab_id (never doc_id) and answers the snapshot itself; doc_edit's ops are {at, del, ins} objects of
// UTF-8 bytes, refused as a whole when one is not or falls inside a character or a "\r\n";
// doc_rebase puts the lower link_serial first; a conflicted save says DOC_CONFLICT and nothing more;
// doc_reload of a dirty document asks for a confirmation token.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import fc from "fast-check";
import {
  applyOps, byteOffset, DOC_LINK_DROPPED, DOC_NO_ANSWER, bufIndex, charIndex, clamp, diffOp, DOC_CONFLICT, DOC_MISSING, DocClient, fromWire, lfView, mapPos, toWire, transform, viewIndex,
  type DocLink, type DocOp,
} from "../src/net/doc.ts";
import { FakeEvent, flush, loadBundle, withDom } from "./fakedom.ts";

test("offsets: UTF-16 indices and UTF-8 bytes agree both ways, never inside a character; ops are {at, del, ins}", () => {
  const s = "aü—😀b";
  assert.deepEqual([0, 1, 2, 3, 5, 6].map((i) => byteOffset(s, i)), [0, 1, 3, 6, 10, 11]);
  assert.deepEqual([0, 1, 3, 6, 10, 11].map((b) => charIndex(s, b)), [0, 1, 2, 3, 5, 6]);
  assert.equal(charIndex(s, 2), -1, "inside ü");
  assert.equal(charIndex(s, 8), -1, "inside the emoji");
  assert.deepEqual(toWire([{ at: 2, del: 1, ins: "–" }], s), [{ at: 3, del: 3, ins: "–" }]);
  assert.deepEqual(fromWire([{ at: 3, del: 3, ins: "–" }], s), [{ at: 2, del: 1, ins: "–" }]);
  assert.equal(fromWire([[3, 3, "–"]], s), null, "an array is not an op (doc_ops_parse)");
  assert.equal(fromWire([{ at: 2, del: 1, ins: "x" }], s), null);
  assert.equal(fromWire([{ at: 3, del: 1, ins: "x" }, { at: 0, del: 5, ins: "" }], s), null, "not sorted");
  assert.equal(fromWire([{ at: 2, del: 0, ins: "x" }], "a\r\nb"), null, "inside \\r\\n");
  assert.deepEqual(diffOp("x😀y", "x😃y"), [{ at: 1, del: 2, ins: "😃" }], "a surrogate pair is never split");
  assert.deepEqual(diffOp("a\r\nb", "a\rX\nb"), [{ at: 1, del: 2, ins: "\rX\n" }], "a \\r\\n is never split");
});

test("view: a text area's \\n-only text maps to and from the buffer, never between \\r and \\n", () => {
  const s = "a\r\nb\nc\rd\r\n";
  const v = lfView(s);
  assert.equal(v, "a\nb\nc\nd\n");
  for (let i = 0; i <= v.length; i++) {
    const j = bufIndex(s, i);
    assert.ok(!(j > 0 && s[j - 1] === "\r" && s[j] === "\n"), `view ${i} -> ${j} splits`);
    assert.equal(viewIndex(s, j), i, "round trip");
  }
  assert.equal(viewIndex(s, 2), 1, "inside \\r\\n: before it");
});

const opArb = (len: number) =>
  fc.tuple(fc.integer({ min: 0, max: len }), fc.integer({ min: 0, max: 4 }), fc.constantFrom("", "x", "yz", "ü")).map(([at, del, ins]) => ({ at, del: Math.min(del, len - at), ins }) as DocOp);
const opsArb = (len: number) =>
  fc.array(opArb(len), { maxLength: 3 }).map((xs) => {
    // sorted and non-overlapping, as a batch must be
    const out: DocOp[] = [];
    for (const o of xs.sort((a, b) => a.at - b.at)) {
      const last = out[out.length - 1];
      if (last && o.at < last.at + last.del + (last.del === 0 && o.del === 0 ? 1 : 0)) continue;
      if (last && o.at === last.at) continue;
      out.push(o);
    }
    return out;
  });

// ---- a reference twin of doc_service.odin's ops, in UTF-8 bytes ----

type ByteOp = { at: number; del: number; ins: string };
const ulen = (s: string) => Buffer.byteLength(s);

// doc_pos_map
function refPosMap(p: number, ops: ByteOp[], tieAfter: boolean, insideAfter: boolean): number {
  let delta = 0;
  for (const o of ops) {
    const e = o.at + o.del;
    if (e < p || (o.del > 0 && e === p)) {
      delta += ulen(o.ins) - o.del;
      continue;
    }
    if (o.at > p) break;
    if (o.at === p) {
      if (!tieAfter) break;
      delta += ulen(o.ins);
      if (o.del > 0) break;
      continue;
    }
    return o.at + delta + (insideAfter ? ulen(o.ins) : 0);
  }
  return p + delta;
}

// doc_ops_transform(a, b, a_after)
function refTransform(a: ByteOp[], b: ByteOp[], aAfter: boolean): ByteOp[] {
  const out: ByteOp[] = [];
  for (const o of a) {
    const first = out.length;
    if (o.ins !== "") out.push({ at: refPosMap(o.at, b, aAfter, true), del: 0, ins: o.ins });
    if (o.del === 0) continue;
    const e = o.at + o.del;
    const cuts = [o.at];
    for (const x of b) {
      if (x.at > o.at && x.at < e) cuts.push(x.at);
      if (x.at + x.del > o.at && x.at + x.del < e) cuts.push(x.at + x.del);
    }
    cuts.push(e);
    for (let i = 0; i + 1 < cuts.length; i++) {
      const lo = cuts[i], hi = cuts[i + 1];
      if (hi <= lo) continue;
      if (b.some((x) => x.del > 0 && x.at <= lo && hi <= x.at + x.del)) continue;
      const s0 = refPosMap(lo, b, true, true), t = refPosMap(hi, b, false, false);
      if (t <= s0) continue;
      if (out.length > first && out[out.length - 1].at + out[out.length - 1].del === s0) out[out.length - 1].del += t - s0;
      else out.push({ at: s0, del: t - s0, ins: "" });
    }
  }
  return out;
}

const refApply = (buf: Buffer, ops: ByteOp[]) => {
  let out = buf;
  for (let i = ops.length - 1; i >= 0; i--) out = Buffer.concat([out.subarray(0, ops[i].at), Buffer.from(ops[i].ins), out.subarray(ops[i].at + ops[i].del)]);
  return out;
};
// tb_boundary: not inside a UTF-8 character, never between "\r" and "\n"
const boundary = (buf: Buffer, i: number) => i === 0 || i === buf.length || ((buf[i] & 0xc0) !== 0x80 && !(buf[i - 1] === 13 && buf[i] === 10));

test("transform: base + a + b' = base + b + a' for any two batches (TP1) either way round, the same as the core's (byte twin), mapPos in range", () => {
  let splits = 0;
  fc.assert(
    fc.property(fc.string({ maxLength: 12, unit: fc.constantFrom("a", "b", "ü", "😀", "\r", "\n") }).chain((s) => fc.tuple(fc.constant(s), opsArb(s.length), opsArb(s.length), fc.boolean())), ([s, a0, b0, aFirst]) => {
      // ops on whole characters (the generator's offsets may fall inside a surrogate pair)
      const fix = (ops: DocOp[]) => ops.filter((o) => charIndex(s, byteOffset(s, o.at)) === o.at && charIndex(s, byteOffset(s, o.at + o.del)) === o.at + o.del);
      const a = fix(a0), b = fix(b0);
      const a2 = transform(a, b, aFirst);
      const b2 = transform(b, a, !aFirst);
      if (a2.length > a.length) splits++;
      assert.equal(applyOps(applyOps(s, b), a2), applyOps(applyOps(s, a), b2));
      // the core's doc_ops_transform (a_after = !aFirst), in bytes, gives the same text
      const base = Buffer.from(s);
      const refA2 = refTransform(toWire(a, s), toWire(b, s), !aFirst);
      assert.equal(refApply(refApply(base, toWire(b, s)), refA2).toString(), applyOps(applyOps(s, b), a2));
      const after = applyOps(s, b);
      for (let p = 0; p <= s.length; p++) assert.ok(mapPos(p, b, true) <= after.length && mapPos(p, b, false) >= 0);
    }),
    { numRuns: 3000 },
  );
  assert.ok(splits > 0, "a deletion around a concurrent insertion was split at least once");
});

// ---- the fake core (doc_service.odin's commands) and its clients ----

const sha = (s: string) => createHash("sha256").update(Buffer.from(s)).digest("hex");
type Res = { ok: boolean; data?: any; error?: string; needs_confirmation?: { summary: string; by: string; token?: string } };

class Server {
  buf: Buffer;
  rev = 1;
  saved = 1;
  history: { ops: ByteOp[]; serial: bigint }[] = [{ ops: [], serial: 0n }]; // history[r - 1] made rev r
  disk: string;
  missing = false;
  conflict = false;
  staleOnce = false; // the next doc_edit is refused stale_base (its base fell out of the history)
  token = "";
  path = "/work/notes.md";
  clients: { serial: bigint; queue: any[] }[] = [];
  readonly initial: Buffer;
  constructor(text: string) {
    this.buf = this.initial = Buffer.from(text);
    this.disk = text;
  }
  get text() {
    return this.buf.toString();
  }
  get eol() {
    const nl = this.buf.indexOf(10);
    return nl > 0 && this.buf[nl - 1] === 13 ? "\r\n" : "\n";
  }
  bufAt(rev: number): Buffer {
    let t = this.initial;
    for (let r = 2; r <= rev; r++) t = refApply(t, this.history[r - 1].ops);
    return t;
  }
  // doc_open; mine_rev, history_rev: doc_history_mine (the caller's last batch, the oldest base)
  open(c: any, serial: number | bigint = 0): Res {
    if (!c.path && !c.tab_id) return { ok: false, error: "path or tab_id" };
    if (c.path && c.path !== this.path) return { ok: false, error: "Cannot open: no such file" };
    let mine = 0;
    for (let r = this.rev; r >= 2 && !mine; r--) if (this.history[r - 1].serial === BigInt(serial)) mine = r;
    return { ok: true, data: { doc_id: 7, rev: this.rev, eol: this.eol, readonly: false, dirty: this.rev !== this.saved, mine_rev: mine, history_rev: 1, text: this.text } };
  }
  // doc_edit: doc_ops_parse, doc_edit_apply (validate against base_rev's text, rebase, apply)
  edit(serial: number | bigint, base: number, raw: unknown): Res {
    const who = BigInt(serial);
    if (!Array.isArray(raw)) return { ok: false, error: "ops: a list" };
    const ops: ByteOp[] = [];
    for (const [i, o] of raw.entries()) {
      if (!o || typeof o !== "object" || Array.isArray(o) || !Number.isInteger(o.at) || !Number.isInteger(o.del) || typeof o.ins !== "string") return { ok: false, error: `op ${i}: {at, del, ins}` };
      ops.push({ at: o.at, del: o.del, ins: o.ins });
    }
    if (!ops.length) return { ok: false, error: "no ops" };
    if (base > this.rev) return { ok: false, error: "base_rev is ahead of the document" };
    if (this.staleOnce) return (this.staleOnce = false), { ok: false, error: "stale_base" };
    const at = this.bufAt(base);
    let prev = 0;
    for (const [i, o] of ops.entries()) {
      if (o.at < 0 || o.del < 0 || o.at + o.del > at.length) return { ok: false, error: `op ${i}: past the end (${at.length} bytes)` };
      if (i > 0 && o.at < prev) return { ok: false, error: `op ${i}: ops must be sorted and must not overlap` };
      if (!boundary(at, o.at) || !boundary(at, o.at + o.del)) return { ok: false, error: `op ${i}: not on a character boundary (UTF-8, or inside \\r\\n)` };
      prev = o.at + o.del;
    }
    let out = ops;
    for (let r = base + 1; r <= this.rev; r++) out = refTransform(out, this.history[r - 1].ops, who >= this.history[r - 1].serial); // doc_rebase
    this.commit(out, who, serial);
    return { ok: true, data: { rev: this.rev, rebased: base !== this.rev - 1 } };
  }
  private commit(ops: ByteOp[], who: bigint, wire: unknown) {
    this.buf = refApply(this.buf, ops);
    this.rev++;
    this.history.push({ ops, serial: who });
    for (const c of this.clients) c.queue.push(c.serial === who ? { type: "doc.ack", doc: 7, rev: this.rev } : { type: "doc.patch", doc: 7, rev: this.rev, origin_serial: String(wire), ops });
  }
  save(c: any): Res {
    if (c.rev && c.rev !== this.rev) return { ok: false, error: `rev ${c.rev} is not the document's (${this.rev})` };
    if (this.missing) {
      if (c.overwrite_disk !== "missing") return { ok: false, error: DOC_MISSING };
    } else if (this.conflict && c.overwrite_disk !== sha(this.disk)) return { ok: false, error: DOC_CONFLICT };
    this.disk = this.text;
    this.missing = this.conflict = false;
    this.saved = this.rev;
    return { ok: true, data: { saved_rev: this.rev, disk: sha(this.disk) } };
  }
  reload(c: any): Res {
    if ("confirm" in c && typeof c.confirm !== "string") return { ok: false, error: "confirm: a string" };
    if (this.rev !== this.saved && (!this.token || c.confirm !== this.token)) {
      this.token = "tok-" + this.rev;
      return { ok: false, error: "needs_confirmation", needs_confirmation: { summary: "discard the unsaved changes to notes.md and load it from disk?", by: "user", token: this.token } };
    }
    this.token = "";
    this.commit([{ at: 0, del: this.buf.length, ins: this.disk }], 0n, 0);
    this.saved = this.rev;
    this.conflict = false;
    return { ok: true, data: { rev: this.rev } };
  }
}

function connect(server: Server, serial: number) {
  const entry = { serial: BigInt(serial), queue: [] as any[] };
  server.clients.push(entry);
  const handlers = new Map<string, (m: any) => void>();
  const runs: any[] = [];
  // State's docs section as the core writes it (state_wire.odin: wire_write_fields {docs, docs_recoverable})
  const sections = new Map<string, any>([["docs", { docs: [{ id: 7, path: server.path, tabs: [9] }], docs_recoverable: [] }]]);
  const subs = new Set<() => void>();
  const link: DocLink = {
    store: { sections, subscribe: (fn) => (subs.add(fn), () => subs.delete(fn)) },
    onJson: (type, fn) => (handlers.set(type, fn), () => handlers.delete(type)),
    run: async (c: any) => {
      runs.push(c);
      if (c.type !== "doc_open" && c.doc_id !== 7) return { ok: false, error: "no such document" };
      switch (c.type) {
        case "doc_open":
          return server.open(c, serial);
        case "doc_edit":
          return server.edit(serial, c.base_rev, c.ops);
        case "doc_save":
          return server.save(c);
        case "doc_reload":
          return server.reload(c);
        case "doc_keep":
          server.conflict = false;
          return { ok: true };
        case "doc_compare":
          if (c.against !== "disk") return { ok: false, error: "against: disk, head or recovery" };
          return server.missing ? { ok: false, error: "Cannot open: no such file" } : { ok: true, data: { against: "disk", text: server.disk } };
      }
      return { ok: true };
    },
  };
  const deliver = () => {
    const m = entry.queue.shift();
    if (m) handlers.get(m.type)?.(m);
    return !!m;
  };
  const notify = () => subs.forEach((fn) => fn());
  return { link, deliver, runs, entry, sections, notify };
}

async function settle(...ds: (() => boolean)[]) {
  for (let i = 0; i < 1000; i++) {
    await flush();
    let any = false;
    for (const d of ds) while (d()) any = true;
    if (!any) {
      await flush();
      if (!ds.some((d) => d())) return;
    }
  }
}

test("proof: an optimistic edit, a server patch rebased under it, its ack, then a save", async () => {
  const server = new Server("hello world\n");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 42 }, { serial: 1 });
  assert.ok(await c.open());
  assert.deepEqual(a.runs[0], { type: "doc_open", tab_id: 42, attach: true, interactive: false });
  assert.equal(c.loading, false, "doc_open's reply is the snapshot: no event needed");
  assert.equal(c.local, "hello world\n");
  assert.ok(!c.dirty);
  // typed at once, nothing waits on the core
  c.edit("hello brave world\n", [12, 12]);
  assert.equal(c.local, "hello brave world\n");
  assert.ok(c.dirty);
  c.flushNow();
  assert.deepEqual(a.runs.at(-1), { type: "doc_edit", doc_id: 7, base_rev: 1, ops: [{ at: 6, del: 0, ins: "brave " }] });
  // another client's edit was sequenced first: the core rebases ours, we rebase theirs
  const b = connect(server, 2);
  const other = new DocClient(b.link, { docId: 7 }, { serial: 2 });
  assert.ok(await other.open());
  assert.deepEqual(b.runs[0], { type: "doc_open", path: "/work/notes.md", attach: true, interactive: false }, "a doc id opens by its path from State.docs");
  // (the core took ours already: simulate theirs arriving against rev 1, before our ack is seen)
  assert.ok(server.edit(2, 1, [{ at: 0, del: 5, ins: "HELLO" }]).ok);
  c.edit("hello brave world!\n", [18, 18]); // more typing while one batch is in flight
  while (a.deliver()); // (at once: a slow machine's burst timer would send the typing first, and re-snap)
  await settle(a.deliver, b.deliver);
  assert.equal(c.local, "HELLO brave world!\n", "theirs under ours, our typing kept");
  c.flushNow(); // (the 16 ms burst timer, now)
  await settle(a.deliver, b.deliver);
  assert.equal(server.text, "HELLO brave world!\n");
  assert.equal(c.local, server.text);
  assert.equal(other.local, server.text);
  assert.equal(c.rev, server.rev);
  assert.ok(c.counts.patches >= 1 && c.counts.acks >= 1);
  assert.ok(c.dirty, "edited, not saved");
  assert.ok(await c.save());
  assert.equal(c.savedRev, server.rev);
  assert.ok(!c.dirty);
  assert.ok(a.runs.every((r) => r.type !== "doc_edit" || r.ops.every((o: unknown) => !Array.isArray(o))), "never an array op");
  c.dispose();
  other.dispose();
});

test("wire: the core refuses array ops and a doc_open by doc_id; the client sends neither", async () => {
  const server = new Server("abc");
  assert.equal(server.edit(1, 1, [[0, 0, "x"]]).error, "op 0: {at, del, ins}");
  assert.equal(server.open({ doc_id: 7, attach: true }).error, "path or tab_id");
  const a = connect(server, 1);
  a.sections.set("docs", { docs: [], docs_recoverable: [] }); // not open: nothing to resolve the id with
  const c = new DocClient(a.link, { docId: 7 });
  assert.equal(await c.open(), false);
  assert.equal(c.loading, false);
  assert.match(c.error, /not open/);
  assert.equal(a.runs.length, 0, "no doc_open{doc_id} goes");
  // a row with only a tab: opened by its tab
  a.sections.set("docs", { docs: [{ id: 7, path: "", tabs: [9] }], docs_recoverable: [] });
  const d = new DocClient(a.link, { docId: 7 }, { interactive: true });
  assert.ok(await d.open());
  assert.deepEqual(a.runs.at(-1), { type: "doc_open", tab_id: 9, attach: true, interactive: true });
});

test("stale_base and a revision gap: the client opens the same path again, its typing goes again once", async () => {
  const server = new Server("one two");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { docId: 7 }, { serial: 1 });
  assert.ok(await c.open());
  a.sections.set("docs", { docs: [], docs_recoverable: [] }); // the row is gone from State: the re-snap still knows the path
  server.staleOnce = true;
  c.edit("one, two");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(c.counts.resnaps, 1);
  assert.deepEqual(a.runs.filter((r) => r.type === "doc_open").at(-1), { type: "doc_open", path: "/work/notes.md", attach: true, interactive: false });
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.text, "one, two");
  assert.equal(c.local, server.text);
  assert.equal(c.rev, server.rev);
  // a gap: a patch two ahead
  assert.ok(server.edit(5, server.rev, [{ at: 0, del: 0, ins: "[" }]).ok);
  assert.ok(server.edit(5, server.rev, [{ at: 0, del: 0, ins: "(" }]).ok);
  a.entry.queue.shift(); // the first patch lost
  await settle(a.deliver);
  assert.equal(c.counts.resnaps, 2);
  assert.equal(c.local, "([one, two");
  assert.equal(c.rev, server.rev);
});

// The review's case: web and the Mac's window insert at one place at once. The core orders them by
// link_serial (the lower first); the web must show the same text.
for (const [mine, theirs, want] of [
  [5, 9, "AB-"],
  [9, 5, "BA-"],
] as const) {
  test(`tie-break: an unacked insert at the same offset as another's (serial ${mine} vs ${theirs}) converges to the core's ${want}`, async () => {
    const server = new Server("-");
    const w = connect(server, mine);
    const n = connect(server, theirs);
    const web = new DocClient(w.link, { tabId: 1 }, { serial: mine });
    const win = new DocClient(n.link, { tabId: 2 }, { serial: String(theirs) });
    await web.open();
    await win.open();
    web.edit("A-");
    win.edit("B-");
    win.flushNow(); // sequenced first: rev 2
    web.flushNow(); // rebased by the core over it
    // the window's patch reaches the web while its own batch is unacked (then its ack)
    assert.ok(w.deliver() && w.deliver());
    assert.equal(web.counts.patches, 1);
    assert.equal(web.counts.resnaps, 0, "taken as a patch, not a re-snap");
    await settle(w.deliver, n.deliver);
    assert.equal(server.text, want);
    assert.equal(web.local, want, "the web shows the core's text");
    assert.equal(win.local, want);
    assert.equal(web.confirmed, want);
    // and the offsets it sends next land where it means
    web.edit(web.local + "!");
    web.flushNow();
    await settle(w.deliver, n.deliver);
    assert.equal(server.text, want + "!");
    assert.equal(win.local, server.text);
  });
}

test("proof: the disk changed under unsaved edits: save refuses (DOC_CONFLICT), Compare shows the disk, Overwrite sends its sha256, Keep mine", async () => {
  const server = new Server("one\ntwo\n");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  c.edit("one\ntwo\nthree\n");
  c.flushNow();
  await settle(a.deliver);
  server.disk = "one\nTWO\n";
  server.conflict = true;
  assert.equal(await c.save(), false);
  assert.deepEqual(c.conflict, { disk: sha("one\nTWO\n") }, "the hash of the disk's text (the core's error says no more)");
  assert.ok(c.dirty, "the edits are kept, never dropped");
  const lines = (await c.compare())!;
  assert.deepEqual(lines.filter((l) => l.op !== " ").map((l) => l.op + l.text), ["-TWO", "+two", "+three"]);
  assert.ok(await c.overwrite());
  assert.deepEqual(a.runs.at(-1), { type: "doc_save", doc_id: 7, rev: 2, overwrite_disk: sha("one\nTWO\n") });
  assert.equal(c.conflict, null);
  assert.equal(server.disk, "one\ntwo\nthree\n");
  server.conflict = true;
  await c.save();
  await c.keep();
  assert.equal(c.conflict, null);
  // a conflict known only from State's row: Overwrite fetches the disk's hash first
  server.disk = "other\n";
  server.conflict = true;
  c.setRow({ id: 7, conflict: true });
  assert.deepEqual(c.conflict, { disk: "" });
  assert.ok(await c.overwrite());
  assert.equal(a.runs.at(-1).overwrite_disk, sha("other\n"));
  // the file went: Overwrite recreates it with "missing"
  server.missing = true;
  c.edit(c.local + "four\n");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(await c.save(), false);
  assert.deepEqual(c.conflict, { disk: "missing" });
  assert.ok(await c.overwrite());
  assert.equal(a.runs.at(-1).overwrite_disk, "missing");
  c.dispose();
});

test("reload of a dirty document: the core's confirmation token, never a boolean; then the disk's text", async () => {
  const server = new Server("on disk\n");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  c.edit("on disk\nmine\n");
  c.flushNow();
  await settle(a.deliver);
  await c.reload();
  assert.deepEqual(a.runs.at(-1), { type: "doc_reload", doc_id: 7 });
  assert.deepEqual(c.reloadConfirm, { summary: "discard the unsaved changes to notes.md and load it from disk?", token: server.token });
  assert.equal(server.text, "on disk\nmine\n", "nothing reloaded yet");
  await c.reload(c.reloadConfirm!.token);
  assert.equal(typeof a.runs.filter((r) => r.type === "doc_reload").at(-1).confirm, "string");
  await settle(a.deliver);
  assert.equal(server.text, "on disk\n");
  assert.equal(c.local, "on disk\n");
  assert.equal(c.reloadConfirm, null);
  assert.ok(!c.dirty);
  assert.ok(a.runs.every((r) => r.type !== "doc_reload" || r.confirm === undefined || typeof r.confirm === "string"));
});

test("\\r\\n files: typing, deleting and multi-line edits through the \\n-only view land on whole line ends and keep \\r\\n", async () => {
  const server = new Server("one\r\ntwo\r\nthree\r\n");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 }, { interactive: true });
  await c.open();
  assert.equal(c.eol, "\r\n");
  assert.equal(c.view, "one\ntwo\nthree\n");
  const step = async (view: string) => {
    assert.ok(c.editView(view));
    c.flushNow();
    await settle(a.deliver);
    assert.equal(c.error, "", "the core took every batch");
    assert.equal(c.view, view);
    assert.equal(lfView(server.text), view);
    assert.doesNotMatch(server.text, /(^|[^\r])\n/, "every line end is \\r\\n");
    assert.equal(c.local, server.text);
  };
  await step("one\ntwo!\nthree\n"); // typing at a line's end
  await step("one\ntwo!\nnew\nthree\n"); // a new line
  await step("one\ntwo!new\nthree\n"); // a line end deleted
  await step("one\nX\nY\nZ\n"); // a multi-line paste over several lines
  await step("one\nX\nY\nZ\n\n"); // an empty line at the end
  await step("Z\n"); // lines deleted
  // generated: any one-range edit of the view, any delivery
  await fc.assert(
    fc.asyncProperty(fc.array(fc.tuple(fc.nat(), fc.nat(4), fc.constantFrom("", "x", "\n", "a\nb", "\n\n", "ü")), { maxLength: 12 }), async (edits) => {
      for (const [r, d, ins] of edits) {
        const v = c.view;
        const at = r % (v.length + 1);
        await step(v.slice(0, at) + ins + v.slice(Math.min(v.length, at + d)));
      }
    }),
    { numRuns: 60 },
  );
  const edits = a.runs.filter((r) => r.type === "doc_edit");
  assert.ok(edits.length > 6);
  c.dispose();
});

test("convergence: two clients typing at once over the fake core, any delivery order, the core's serial order", async () => {
  let rounds = 0, patches = 0;
  await fc.assert(
    fc.asyncProperty(fc.array(fc.tuple(fc.nat(2), fc.nat(), fc.constantFrom("", "a", "bc", "ü", "\n")), { maxLength: 24 }), fc.boolean(), async (steps, flip) => {
      const server = new Server("start text");
      const serials = flip ? [7, 3] : [3, 7];
      const ends = serials.map((n) => connect(server, n));
      const cs = ends.map((e, i) => new DocClient(e.link, { docId: 7 }, { serial: serials[i] }));
      for (const c of cs) await c.open();
      for (const [who, r, ins] of steps) {
        if (who === 2) {
          ends[r % 2].deliver();
          continue;
        }
        const c = cs[who];
        const at = r % (c.local.length + 1);
        const del = Math.min(r % 3, c.local.length - at);
        c.edit(c.local.slice(0, at) + ins + c.local.slice(at + del));
        if (r % 2) c.flushNow();
        await flush();
      }
      for (const c of cs) c.flushNow();
      await settle(...ends.map((e) => e.deliver), () => (cs.forEach((c) => c.flushNow()), false));
      rounds++;
      patches += cs[0].counts.patches + cs[1].counts.patches;
      assert.equal(cs[0].local, server.text, "client 1");
      assert.equal(cs[1].local, server.text, "client 2");
      assert.ok(cs.every((c) => c.sent === null && c.rev === server.rev && c.error === ""));
      cs.forEach((c) => c.dispose());
    }),
    { numRuns: 200 },
  );
  assert.ok(rounds > 0 && patches > 0, "remote batches were transformed (not only re-snapped)");
});

test("IME: marked text is never sent; the commit is", async () => {
  const server = new Server("ab");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  c.setComposing(true);
  c.edit("aにb");
  c.flushNow();
  assert.equal(a.runs.filter((r) => r.type === "doc_edit").length, 0);
  c.edit("a日本b");
  c.setComposing(false);
  c.flushNow();
  assert.deepEqual(a.runs.at(-1).ops, [{ at: 1, del: 0, ins: "日本" }]);
  c.dispose();
});

// ---- re-snaps (round 2): the typing moves over what others did, never splits a character ----

const loneSurrogate = /[\ud800-\udbff](?![\udc00-\udfff])|(?<![\ud800-\udbff])[\udc00-\udfff]/;

test("re-snap after an ack gap: typing made while the batch was in flight lands past another client's prefix insert", async () => {
  const server = new Server("foo");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(9, 1, [{ at: 0, del: 0, ins: "hello " }]).ok); // the native window, sequenced first
  c.edit("foo!");
  c.flushNow(); // rebased by the core over it: its ack says rev 3, a gap
  c.edit("foo!x"); // typed while that batch is in flight
  a.entry.queue.length = 0; // no doc.patch reaches a browser (no doc_patch_hook)
  await settle(a.deliver);
  assert.equal(c.counts.resnaps, 1);
  assert.equal(c.local, "hello foo!x", "the x stays after foo!, not 6 characters early");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.text, "hello foo!x");
  assert.equal(c.local, server.text);
});

test("re-snap after stale_base: another client's emoji and our typing never split a surrogate pair", async () => {
  const server = new Server("ab");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(9, 1, [{ at: 1, del: 0, ins: "😀" }]).ok);
  server.staleOnce = true;
  a.entry.queue.length = 0;
  c.edit("abZ");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(c.counts.resnaps, 1);
  assert.doesNotMatch(c.local, loneSurrogate);
  assert.equal(c.local, "a😀bZ");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(c.error, "");
  assert.equal(server.text, "a😀bZ");
  // clamp snaps any offset off a surrogate pair's middle and a "\r\n"'s (start down, end up)
  assert.deepEqual(clamp([{ at: 2, del: 0, ins: "Z" }], "a😀b"), [{ at: 1, del: 0, ins: "Z" }]);
  assert.deepEqual(clamp([{ at: 0, del: 2, ins: "" }], "a😀b"), [{ at: 0, del: 3, ins: "" }]);
  assert.deepEqual(clamp([{ at: 2, del: 0, ins: "x" }], "a\r\nb"), [{ at: 1, del: 0, ins: "x" }]);
  assert.deepEqual(clamp([{ at: 1, del: 1, ins: "" }], "a\r\nb"), [{ at: 1, del: 2, ins: "" }]);
});

test("a failed re-snap after an ack gap: no doc_edit goes on the stale base; the next flush re-snaps first", async () => {
  const server = new Server("foo");
  const a = connect(server, 1);
  const run = a.link.run;
  let failOpen = false;
  a.link.run = async (cmd: any) => (failOpen && cmd.type === "doc_open" ? ((failOpen = false), { ok: false, error: "link lost" }) : run(cmd));
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(9, 1, [{ at: 3, del: 0, ins: " bar" }]).ok);
  c.edit("!foo");
  c.flushNow();
  failOpen = true;
  a.entry.queue.length = 0;
  await settle(a.deliver);
  assert.match(c.error, /link lost/);
  const edits = () => a.runs.filter((r) => r.type === "doc_edit");
  assert.equal(edits().length, 1);
  c.edit("!fXoo");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(edits().length, 1, "nothing sent against the stale base");
  assert.equal(c.local, "!fXoo bar");
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.text, "!fXoo bar", "our first batch is not counted twice");
  assert.ok(edits().every((r, i) => i === 0 || r.base_rev > 1));
  assert.equal(c.rev, server.rev);
});

// A doc_edit whose reply never came (the link dropped, or no answer in time): the core may have
// taken it. The next snapshot's mine_rev says which; the batch is never counted twice nor lost.
for (const lost of [DOC_LINK_DROPPED, DOC_NO_ANSWER]) {
  for (const applied of [true, false]) {
    test(`a doc_edit reply lost ("${lost}"), ${applied ? "after" : "before"} the core took it: "abc" once`, async () => {
      const server = new Server("");
      const a = connect(server, 1);
      const run = a.link.run;
      let drop = false;
      let down = false;
      a.link.run = async (cmd: any) => {
        if (down) return { ok: false, error: "not connected" };
        if (drop && cmd.type === "doc_edit") {
          drop = false;
          down = true; // the link is gone: the re-snap right after fails too
          if (applied) await run(cmd); // the core took it; its reply is what went
          else a.runs.push(cmd);
          return { ok: false, error: lost };
        }
        return run(cmd);
      };
      const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
      await c.open();
      c.edit("abc");
      drop = true;
      c.flushNow();
      a.entry.queue.length = 0; // its ack went with the link
      await settle(a.deliver);
      assert.equal(server.text, applied ? "abc" : "");
      assert.equal(c.local, "abc", "the page keeps the typing meanwhile");
      // back: the next flush re-snaps first (mine_rev), then sends only what the core lacks
      down = false;
      c.flushNow();
      await settle(a.deliver);
      c.flushNow();
      await settle(a.deliver);
      assert.equal(server.text, "abc", "never abcabc, never lost");
      assert.equal(c.local, "abc");
      assert.equal(c.confirmed, "abc");
      assert.equal(a.runs.filter((r) => r.type === "doc_edit").length, applied ? 1 : 2);
      // typing after the lost batch still goes once, on top
      c.edit("abcd");
      c.flushNow();
      await settle(a.deliver);
      assert.equal(server.text, "abcd");
    });
  }
}

test("a lost doc_edit reply with typing after it: the core took it, only the later typing goes again", async () => {
  const server = new Server("x");
  const a = connect(server, 1);
  const run = a.link.run;
  let drop = false;
  a.link.run = async (cmd: any) => {
    if (drop && cmd.type === "doc_edit") {
      drop = false;
      await run(cmd);
      return { ok: false, error: DOC_NO_ANSWER };
    }
    return run(cmd);
  };
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(9, 1, [{ at: 0, del: 0, ins: ">" }]).ok); // another client, before ours
  a.entry.queue.length = 0;
  c.edit("xabc");
  drop = true;
  c.flushNow();
  c.edit("xabc!"); // typed while it was out
  a.entry.queue.length = 0;
  await settle(a.deliver);
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.text, ">xabc!");
  assert.equal(c.local, ">xabc!");
  // the history no longer reaching the batch's revision: not known, the page's text goes whole
  const s2 = new Server("q");
  const a2 = connect(s2, 1);
  const run2 = a2.link.run;
  let drop2 = false;
  a2.link.run = async (cmd: any) => {
    if (drop2 && cmd.type === "doc_edit") {
      drop2 = false;
      await run2(cmd);
      return { ok: false, error: DOC_LINK_DROPPED };
    }
    const r: any = await run2(cmd);
    if (cmd.type === "doc_open" && r.ok) r.data = { ...r.data, mine_rev: 0, history_rev: 99 };
    return r;
  };
  const c2 = new DocClient(a2.link, { tabId: 1 }, { serial: 1 });
  await c2.open();
  c2.edit("qz");
  drop2 = true;
  c2.flushNow();
  a2.entry.queue.length = 0;
  await settle(a2.deliver);
  c2.flushNow();
  await settle(a2.deliver);
  assert.equal(s2.text, "qz");
  assert.equal(c2.local, "qz");
});

// Another client's batch too large for a frame ({"resnap": true}, no ops) arrives while ours is
// in flight: the re-snap's text has ours already (mine_rev), so it never goes twice.
test("a resnap patch while our batch is in flight: \"abc\" once", async () => {
  const server = new Server("");
  const a = connect(server, 1);
  const run = a.link.run;
  let release: () => void = () => {};
  const held = new Promise<void>((r) => (release = r));
  a.link.run = async (cmd: any) => {
    if (cmd.type !== "doc_edit" || a.runs.some((r) => r.type === "doc_edit")) return run(cmd);
    const r = await run(cmd); // the core takes it; its reply comes late
    await held;
    return r;
  };
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(2, 1, [{ at: 0, del: 0, ins: "X" }]).ok); // the other client's, first
  a.entry.queue.length = 0;
  a.entry.queue.push({ type: "doc.patch", doc_id: 7, rev: 2, origin_serial: "2", resnap: true });
  c.edit("abc");
  c.flushNow();
  await settle(a.deliver);
  release();
  await settle(a.deliver);
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.text, "abcX", "never abcXabc (the lower link_serial first at one place)");
  assert.equal(c.local, server.text);
  assert.equal(c.confirmed, server.text);
  assert.equal(a.runs.filter((r) => r.type === "doc_edit").length, 1);
});

test("⌘S while a batch is in flight that ends in an ack gap still saves", async () => {
  const server = new Server("foo");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 }, { serial: 1 });
  await c.open();
  assert.ok(server.edit(9, 1, [{ at: 3, del: 0, ins: " bar" }]).ok);
  c.edit("!foo");
  c.flushNow();
  assert.equal(await c.save(), false, "queued behind the batch");
  a.entry.queue.length = 0;
  await settle(a.deliver);
  assert.equal(c.counts.resnaps, 1);
  await settle(a.deliver);
  assert.equal(server.disk, "!foo bar");
  assert.equal(server.saved, server.rev);
  assert.ok(!c.dirty);
  // and with typing left after the re-snap: it goes first, then the save
  assert.ok(server.edit(9, server.rev, [{ at: 0, del: 0, ins: "> " }]).ok);
  c.edit("!foo bar.");
  c.flushNow();
  c.edit("!foo bar.?");
  assert.equal(await c.save(), false);
  a.entry.queue.length = 0;
  await settle(a.deliver);
  c.flushNow();
  await settle(a.deliver);
  assert.equal(server.disk, "> !foo bar.?");
  assert.ok(!c.dirty);
});

test("a lone \\r in an LF file: Enter after it is a new line, never merged into a \\r\\n", async () => {
  const server = new Server("a\rb");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  assert.equal(c.eol, "\n");
  assert.equal(c.view, "a\nb");
  assert.ok(c.editView("a\n\nb", [2, 2]));
  assert.equal(c.view, "a\n\nb", "the user's newline stays");
  assert.doesNotMatch(c.local, /\r\n/);
  c.flushNow();
  await settle(a.deliver);
  assert.equal(c.error, "");
  assert.equal(lfView(server.text), "a\n\nb");
  assert.doesNotMatch(server.text, /\r\n/);
  // a deletion joining a lone \r and a \n neither
  const s2 = new Server("a\rX\nb");
  const a2 = connect(s2, 1);
  const c2 = new DocClient(a2.link, { tabId: 1 });
  await c2.open();
  assert.ok(c2.editView("a\n\nb"));
  assert.equal(c2.view, "a\n\nb");
  assert.doesNotMatch(c2.local, /\r\n/);
});

// ---- the component ----

test("Editor: line numbers, dirty mark, ⌘S/Ctrl+S saves, the conflict banner's four choices, find", async () => {
  const b = await loadBundle(`export { Editor, editorPalette } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const mod = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "") ? { metaKey: true } : { ctrlKey: true }; // ⌘ on a Mac, Ctrl elsewhere
    const server = new Server("alpha\nbeta\ngamma");
    const a = connect(server, 1);
    let client: any = null;
    b.render(b.h(b.Editor, { link: a.link, target: { tabId: 9 }, title: "notes.md", tabTitle: true, onClient: (c: any) => (client = c) }), root as any);
    await flush();
    await settle(a.deliver);
    await flush();
    const area = root.one("ed-code")!;
    assert.equal(area.value, "alpha\nbeta\ngamma");
    assert.equal(area.getAttribute("aria-label"), "notes.md");
    assert.equal(root.one("ed-editor-name"), null, "the tab already shows the filename");
    assert.equal(root.findAll((e) => e.localName === "button" && e.textContent === "Save").length, 1);
    assert.deepEqual(root.all("ed-ln").map((e) => e.textContent), ["1", "2", "3"]);
    assert.equal(b.editorPalette("goto_line", 8, 0, 2), false, "never move a different editor");
    assert.ok(b.editorPalette("goto_line", 9, 0, 2));
    assert.equal(area.selectionStart, 6);
    assert.ok(b.editorPalette("toggle_wrap", 9, 0));
    await flush();
    assert.equal(root.one("ed-gutter"), null, "a fixed-height gutter cannot match soft wraps");
    assert.deepEqual(root.all("ed-wrap-number").map((e) => e.textContent), ["1", "2", "3"]);
    assert.match(root.one("ed-editor-status")!.textContent, /Ln 2, Col 1.*LF.*Markdown · UTF-8/);
    assert.ok(b.editorPalette("toggle_wrap", 9, 0));
    assert.ok(b.editorPalette("find_in_file", 9, 0));
    await flush();
    assert.ok(root.one("ed-find-input"));
    assert.equal(root.one("ed-dirty"), null);
    area.value = "alpha\nbeta\ngamma\ndelta";
    area.selectionStart = area.selectionEnd = area.value.length;
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    assert.ok(root.one("ed-dirty"), "dirty at once");
    assert.equal(root.all("ed-ln").length, 4);
    assert.match(root.one("ed-editor-status")!.textContent, /Ln 4, Col 6/);
    const save = new FakeEvent("keydown", { key: "s", ...mod, bubbles: true });
    area.dispatchEvent(save);
    assert.ok(save.defaultPrevented);
    await settle(a.deliver);
    await flush();
    assert.equal(server.disk, "alpha\nbeta\ngamma\ndelta");
    assert.equal(root.one("ed-dirty"), null);
    // a remote batch lands while the caret is mid-text: the caret moves with its text
    area.value = "alpha\nbeta\ngamma\ndelta!";
    area.selectionStart = area.selectionEnd = 8;
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    client.selection = [8, 8];
    assert.ok(server.edit(2, server.rev, [{ at: 0, del: 0, ins: ">> " }]).ok);
    while (a.deliver()); // now, before the typing is sent: a machine that stands still for 16 ms would send it first
    await settle(a.deliver);
    await flush();
    assert.equal(area.value, ">> alpha\nbeta\ngamma\ndelta!");
    assert.deepEqual([area.selectionStart, area.selectionEnd], [11, 11]);
    // the disk changes: the banner
    server.disk = "changed";
    server.conflict = true;
    area.dispatchEvent(new FakeEvent("keydown", { key: "s", ...mod, bubbles: true }));
    await settle(a.deliver);
    await flush();
    const banner = root.one("ed-conflict")!;
    assert.equal(banner.getAttribute("role"), "alert");
    assert.deepEqual(banner.findAll((e) => e.localName === "button").map((e) => e.textContent), ["Compare", "Reload", "Keep mine", "Overwrite"]);
    root.button("Compare")!.click();
    await flush();
    await flush();
    assert.ok(root.one("ed-compare"));
    root.button("Overwrite")!.click();
    await flush();
    await flush();
    assert.equal(root.one("ed-conflict"), null);
    assert.equal(server.disk, ">> alpha\nbeta\ngamma\ndelta!");
    // find
    area.dispatchEvent(new FakeEvent("keydown", { key: "f", ...mod, bubbles: true }));
    await flush();
    const box = root.one("ed-find-input")!;
    box.typeIn("a");
    await flush();
    assert.match(root.one("ed-find")!.textContent, /6 found/);
    box.dispatchEvent(new FakeEvent("keydown", { key: "Enter", bubbles: true }));
    assert.equal(area.selectionEnd - area.selectionStart, 1);
  });
});

test("Editor: a \\r\\n file shows \\n in its text area and every edit keeps \\r\\n; a dirty reload asks first", async () => {
  const b = await loadBundle(`export { Editor } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const server = new Server("a\r\nb\r\n");
    const a = connect(server, 1);
    let client: any = null;
    b.render(b.h(b.Editor, { link: a.link, target: { tabId: 9 }, onClient: (c: any) => (client = c) }), root as any);
    await settle(a.deliver);
    await flush();
    assert.deepEqual(a.runs[0], { type: "doc_open", tab_id: 9, attach: true, interactive: true });
    const area = root.one("ed-code")!;
    assert.equal(area.value, "a\nb\n", "a <textarea> holds \\n only");
    area.value = "a\nX\nb\n";
    area.selectionStart = area.selectionEnd = 3;
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    client.flushNow();
    await settle(a.deliver);
    await flush();
    assert.equal(server.text, "a\r\nX\r\nb\r\n");
    assert.equal(client.error, "");
    assert.deepEqual(client.selection, [4, 4], "the caret in the buffer: past X's \\r\\n is never inside it");
    assert.deepEqual(client.viewSelection, [3, 3]);
    await client.reload();
    await flush();
    const ask = root.one("ed-reload-confirm")!;
    assert.equal(ask.getAttribute("role"), "alertdialog");
    root.button("Discard and reload")!.click();
    await settle(a.deliver);
    await flush();
    assert.equal(server.text, "a\r\nb\r\n");
    assert.equal(area.value, "a\nb\n");
    assert.equal(root.one("ed-reload-confirm"), null);
  });
});


test("Editor: State's docs section ({docs, docs_recoverable}) reaches the editor: a conflict from the row shows the banner", async () => {
  const b = await loadBundle(`export { Editor } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const server = new Server("x\n");
    const a = connect(server, 1);
    b.render(b.h(b.Editor, { link: a.link, target: { docId: 7 } }), root as any);
    await settle(a.deliver);
    await flush();
    assert.deepEqual(a.runs[0], { type: "doc_open", path: "/work/notes.md", attach: true, interactive: true });
    assert.ok(root.button("Find") && root.button("Wrap") && root.button("Save"));
    assert.match(root.one("ed-editor-status")!.textContent, /Ln 1, Col 1.*UTF-8/);
    assert.equal(root.one("ed-conflict"), null);
    a.sections.set("docs", { docs: [{ id: 7, path: server.path, tabs: [9], conflict: true }], docs_recoverable: [] });
    a.notify();
    await flush();
    assert.ok(root.one("ed-conflict"), "the row's conflict flag reached the editor");
  });
});

test("Editor IME: another client's edit arriving mid-composition is kept when the composition commits", async () => {
  const b = await loadBundle(`export { Editor } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const server = new Server("ab");
    const a = connect(server, 1);
    let client: any = null;
    b.render(b.h(b.Editor, { link: a.link, target: { tabId: 9 }, onClient: (c: any) => (client = c) }), root as any);
    await settle(a.deliver);
    await flush();
    const area = root.one("ed-code")!;
    assert.equal(area.value, "ab");
    const type = (v: string, at: number) => {
      area.value = v;
      area.selectionStart = area.selectionEnd = at;
      area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    };
    area.dispatchEvent(new FakeEvent("compositionstart", { bubbles: true }));
    type("aにb", 2);
    // an agent's edit lands while the IME holds marked text
    assert.ok(server.edit(2, server.rev, [{ at: 0, del: 0, ins: ">> " }]).ok);
    await settle(a.deliver);
    await flush();
    assert.equal(area.value, "aにb", "the text area is left alone while composing");
    type("a日本b", 3);
    area.dispatchEvent(new FakeEvent("compositionend", { bubbles: true }));
    await flush();
    client.flushNow();
    await settle(a.deliver);
    await flush();
    assert.equal(server.text, ">> a日本b", "the remote edit survives the commit");
    assert.equal(client.local, server.text);
    assert.equal(area.value, ">> a日本b");
  });
});

test("pending typing splices only the edited UTF-16 units; never the delivered base", async () => {
  const a = connect(new Server("ab\r\n😀c"), 1);
  const c = new DocClient(a.link, { tabId: 9 }, { interactive: true });
  await c.open();
  a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 1, runs: [34, 16, 35, 20] });
  a.deliver();
  c.editView("a文b\n😀c");
  assert.deepEqual(Array.from(c.syntax ?? []), [2, 0, 2, 0, 3, 3, 4]);
  c.editView("a文b\nc");
  assert.deepEqual(Array.from(c.syntax ?? []), [2, 0, 2, 0, 4]);
  c.flushNow();
  await settle(a.deliver);
  assert.deepEqual(Array.from(c.syntax ?? []), [2, 0, 2, 0, 4]);
  c.setComposing(true);
  assert.equal(c.syntax, undefined);
  c.setComposing(false);
  a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 2, base: 1, at: 1, del: 4, runs: [34, 16] });
  a.deliver();
  assert.deepEqual(Array.from(c.syntax ?? []), [2, 2, 2, 0, 4]);
  for (const text of ["x", "xy"]) {
    c.editView(text + "a文b\nc");
    c.flushNow();
    await settle(a.deliver);
  }
  // Rev 3 reached the browser after ack 4. Do not paint it, but rev 4
  // still uses it as a base, exactly as the server does.
  a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 3, base: 2, at: 0, runs: [21] });
  a.deliver();
  assert.deepEqual(Array.from(c.syntax ?? []), [0, 0, 2, 2, 2, 0, 4]);
  a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 4, base: 3, at: 1, runs: [23] });
  a.deliver();
  assert.deepEqual(Array.from(c.syntax ?? []), [5, 7, 2, 2, 2, 0, 4]);
  c.dispose();
});

test("browser code: versioned colours, CRLF and emoji, symbol selection jumps in the named editor", async () => {
  const b = await loadBundle(`export { Editor, editorPalette } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const server = new Server("# 😀\r\ndef hello():\r\n    return 1");
    const a = connect(server, 1);
    let client: any = null;
    let symbols = 0;
    b.render(b.h(b.Editor, { link: a.link, target: { tabId: 9 }, onClient: (c: any) => (client = c), onSymbols: () => symbols++ }), root as any);
    await flush();
    await settle(a.deliver);
    const area = root.one("ed-code")!;
    const send = async (data: object) => {
      a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 1, ...data });
      await settle(a.deliver);
      await flush();
    };
    const mod = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "") ? { metaKey: true } : { ctrlKey: true };
    area.dispatchEvent(new FakeEvent("keydown", { key: "o", shiftKey: true, bubbles: true, ...mod }));
    assert.equal(symbols, 1, "the page's own list of symbols opens");
    const runs = [65, 16, 50, 16, 87, 128, 98, 16, 21];
    await send({ doc_id: 8, runs });
    assert.equal(root.one("syn-keyword"), null);
    await send({ runs });
    assert.deepEqual(root.all("syn-keyword").map((e) => e.textContent), ["def", "return"]);
    assert.equal(root.one("syn-function")!.textContent, "hello");
    assert.equal(root.one("syn-comment")!.textContent, "# 😀");
    assert.ok(b.editorPalette("goto_symbol", 9, 0, 2));
    assert.equal(area.selectionStart, 5);
    assert.equal(b.editorPalette("goto_symbol", 8, 0, 2), false);
    assert.ok(b.editorPalette("toggle_wrap", 9, 0));
    await flush();
    assert.equal(root.one("syn-function")!.textContent, "hello");
    area.value = area.value.replace("hello", "world");
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    client.flushNow();
    await settle(a.deliver);
    await flush();
    assert.equal(root.one("syn-function"), null, "never paint an older revision over typing");
    await send({ rev: 2, base: 1, at: 9, del: 5, runs: [87] });
    assert.equal(root.one("syn-function")!.textContent, "world");
    await send({ rev: 1, off: true });
    assert.ok(root.one("syn-function"));
    await send({ rev: 2, off: true }); // older hosts have no reason
    assert.match(root.one("ed-editor-status")!.textContent, /Large file · colours off/);
    await send({ rev: 2, off: true, reason: "unavailable" });
    assert.match(root.one("ed-editor-status")!.textContent, /Colours off/);
    assert.doesNotMatch(root.one("ed-editor-status")!.textContent, /Large file/);
    await send({ rev: 2, off: true, reason: "large" });
    assert.match(root.one("ed-editor-status")!.textContent, /Large file · colours off/);
    assert.equal(root.one("syn-keyword"), null);
    assert.equal(area.value, "# 😀\ndef world():\n    return 1");
    area.typeIn(area.value + "2");
    await flush();
    assert.match(root.one("ed-editor-status")!.textContent, /Large file · colours off/);
  });
});

test("5k editor lines: only visible lines plus overscan need coloured spans", async () => {
  const b = await loadBundle(`export { Editor, editorPalette } from "../views/Editor.tsx";`);
  await withDom(b, async ({ root }) => {
    const lines = Array.from({ length: 5000 }, (_, i) => `let n = ${i};\n`);
    const a = connect(new Server(lines.join("")), 1);
    b.render(b.h(b.Editor, { link: a.link, target: { tabId: 9 } }), root as any);
    await flush();
    await settle(a.deliver);
    a.entry.queue.push({ type: "doc.syntax", doc_id: 7, rev: 1, runs: lines.flatMap((_, i) => [50, 80, String(i).length * 16 + 5, 32]) });
    await settle(a.deliver);
    await flush();
    const area = root.one("ed-code")!;
    assert.ok(root.all("syn-number").length < 500);
    assert.equal(root.one("syn-number")!.textContent, "0");
    const mirror = root.one("ed-code-mirror")!;
    assert.ok(mirror.findAll(() => true).length < 1000 && root.all("ed-ln").length < 500);
    area.typeIn("x" + area.value);
    await flush();
    assert.equal(root.one("ed-code-mirror"), mirror);
    assert.equal(root.one("syn-keyword")?.textContent, "let");
    assert.ok(b.editorPalette("goto_symbol", 9, 0, 4980));
    assert.ok(area.scrollTop > 90000);
    assert.equal(mirror.scrollTop, area.scrollTop);
    assert.equal(root.one("ed-gutter")!.scrollTop, area.scrollTop);
    area.scrollTop = 4980 * 20;
    area.dispatchEvent(new FakeEvent("scroll"));
    await flush();
    assert.equal(root.all("syn-number").at(-1)!.textContent, "4999");
    assert.ok(root.all("syn-number").length < 500);
  });
});

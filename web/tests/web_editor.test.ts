// The web editor over the core's document (web/src/uitree/doc.ts, WebEditor.tsx): UTF-8 offsets
// on the wire, the transform's convergence (generated), two clients and a reference sequencer
// converging under any delivery order, and the proof: an optimistic local edit, a server patch
// rebased under it, an external disk conflict and a save.

import { test } from "node:test";
import assert from "node:assert/strict";
import fc from "fast-check";
import { applyOps, byteOffset, charIndex, diffOp, DocClient, fromWire, mapPos, toWire, transform, type DocLink, type DocOp } from "../src/uitree/doc.ts";
import { FakeEvent, flush, loadBundle, withDom } from "./fakedom.ts";

test("offsets: UTF-16 indices and UTF-8 bytes agree both ways, never inside a character", () => {
  const s = "aü—😀b";
  assert.deepEqual([0, 1, 2, 3, 5, 6].map((i) => byteOffset(s, i)), [0, 1, 3, 6, 10, 11]);
  assert.deepEqual([0, 1, 3, 6, 10, 11].map((b) => charIndex(s, b)), [0, 1, 2, 3, 5, 6]);
  assert.equal(charIndex(s, 2), -1, "inside ü");
  assert.equal(charIndex(s, 8), -1, "inside the emoji");
  assert.deepEqual(toWire([{ at: 2, del: 1, ins: "–" }], s), [[3, 3, "–"]]);
  assert.deepEqual(fromWire([[3, 3, "–"]], s), [{ at: 2, del: 1, ins: "–" }]);
  assert.equal(fromWire([[2, 1, "x"]], s), null);
  assert.equal(fromWire([[3, 1, "x"], [0, 5, ""]], s), null, "not sorted");
  assert.deepEqual(diffOp("x😀y", "x😃y"), [{ at: 1, del: 2, ins: "😃" }], "a surrogate pair is never split");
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

test("transform: base + a + b' = base + b + a' for any two batches (TP1), and mapPos stays in range", () => {
  let splits = 0;
  fc.assert(
    fc.property(fc.string({ maxLength: 12 }).chain((s) => fc.tuple(fc.constant(s), opsArb(s.length), opsArb(s.length))), ([s, a, b]) => {
      const a2 = transform(a, b, false);
      const b2 = transform(b, a, true);
      if (a2.length > a.length) splits++;
      assert.equal(applyOps(applyOps(s, b), a2), applyOps(applyOps(s, a), b2));
      const after = applyOps(s, b);
      for (let p = 0; p <= s.length; p++) assert.ok(mapPos(p, b, true) <= after.length && mapPos(p, b, false) >= 0);
    }),
    { numRuns: 2000 },
  );
  assert.ok(splits > 0, "a deletion around a concurrent insertion was split at least once");
});

// ---- a reference sequencer and its clients ----

class Server {
  text: string;
  rev = 1;
  saved = 1;
  history: DocOp[][] = [[]];
  disk: string;
  conflict = false;
  clients: { serial: number; queue: any[] }[] = [];
  readonly initial: string;
  constructor(text: string) {
    this.text = this.disk = this.initial = text;
  }
  edit(serial: number, base: number, wire: [number, number, string][]): { ok: boolean; data?: any; error?: string } {
    let ops = fromWire(wire, this.textAt(base));
    if (!ops) return { ok: false, error: "bad ops" };
    for (let r = base + 1; r <= this.rev; r++) ops = transform(ops, this.history[r - 1], false);
    const before = this.text;
    this.text = applyOps(this.text, ops);
    this.rev++;
    this.history.push(ops);
    for (const c of this.clients) c.queue.push(c.serial === serial ? { type: "doc.ack", doc: 7, rev: this.rev } : { type: "doc.patch", doc: 7, rev: this.rev, origin: serial, ops: toWire(ops, before) });
    return { ok: true, data: {} };
  }
  textAt(rev: number): string {
    let t = this.initial;
    for (let r = 1; r < rev; r++) t = applyOps(t, this.history[r]);
    return t;
  }
}

function connect(server: Server, serial: number) {
  const entry = { serial, queue: [] as any[] };
  server.clients.push(entry);
  const handlers = new Map<string, (m: any) => void>();
  const runs: any[] = [];
  const link: DocLink = {
    onJson: (type, fn) => (handlers.set(type, fn), () => handlers.delete(type)),
    run: async (c: any) => {
      runs.push(c);
      switch (c.type) {
        case "doc_open":
          entry.queue.push({ type: "doc.snap", doc: 7, rev: server.rev, text: server.text, eol: "\n" });
          return { ok: true, data: { doc_id: 7, rev: server.rev } };
        case "doc_edit":
          return server.edit(serial, c.base_rev, c.ops);
        case "doc_save":
          if (server.conflict && c.overwrite_disk !== "disk-hash") return { ok: false, error: "conflict", data: { disk: { hash: "disk-hash" } } };
          server.disk = server.text;
          server.conflict = false;
          server.saved = server.rev;
          return { ok: true, data: { saved_rev: server.rev } };
        case "doc_keep":
          server.conflict = false;
          return { ok: true };
        case "doc_compare":
          return { ok: true, data: { text: server.disk } };
      }
      return { ok: true };
    },
  };
  const deliver = () => {
    const m = entry.queue.shift();
    if (m) handlers.get(m.type)?.(m);
    return !!m;
  };
  return { link, deliver, runs, entry };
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
  const c = new DocClient(a.link, { tabId: 42 });
  await c.open();
  assert.deepEqual(a.runs[0], { type: "doc_open", attach: true, tab_id: 42 });
  a.deliver();
  assert.equal(c.local, "hello world\n");
  assert.ok(!c.dirty);
  // typed at once, nothing waits on the core
  c.edit("hello brave world\n", [12, 12]);
  assert.equal(c.local, "hello brave world\n");
  assert.ok(c.dirty);
  c.flushNow();
  assert.deepEqual(a.runs.at(-1), { type: "doc_edit", doc_id: 7, base_rev: 1, ops: [[6, 0, "brave "]] });
  // another client's edit was sequenced first: the core rebases ours, we rebase theirs
  const b = connect(server, 2);
  const other = new DocClient(b.link, { docId: 7 });
  await other.open();
  b.deliver();
  // (the core took ours already: simulate theirs arriving against rev 1, before our ack is seen)
  server.edit(2, 1, [[0, 5, "HELLO"]]);
  c.edit("hello brave world!\n", [18, 18]); // more typing while one batch is in flight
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
  c.dispose();
  other.dispose();
});

test("proof: the disk changed under unsaved edits: save refuses, Compare shows the disk, Keep mine, Overwrite", async () => {
  const server = new Server("one\ntwo\n");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  a.deliver();
  c.edit("one\ntwo\nthree\n");
  c.flushNow();
  await settle(a.deliver);
  server.disk = "one\nTWO\n";
  server.conflict = true;
  assert.equal(await c.save(), false);
  assert.deepEqual(c.conflict, { disk: "disk-hash" });
  assert.ok(c.dirty, "the edits are kept, never dropped");
  const lines = (await c.compare())!;
  assert.deepEqual(lines.filter((l) => l.op !== " ").map((l) => l.op + l.text), ["-TWO", "+two", "+three"]);
  assert.ok(await c.overwrite());
  assert.deepEqual(a.runs.at(-1), { type: "doc_save", doc_id: 7, rev: 2, overwrite_disk: "disk-hash" });
  assert.equal(c.conflict, null);
  assert.equal(server.disk, "one\ntwo\nthree\n");
  server.conflict = true;
  await c.save();
  await c.keep();
  assert.equal(c.conflict, null);
  c.dispose();
});

test("convergence: two clients typing at once over a reference sequencer, any delivery order", async () => {
  let rounds = 0;
  await fc.assert(
    fc.asyncProperty(fc.array(fc.tuple(fc.nat(2), fc.nat(), fc.constantFrom("", "a", "bc", "ü")), { maxLength: 24 }), async (steps) => {
      const server = new Server("start text");
          const ends = [connect(server, 1), connect(server, 2)];
      const cs = ends.map((e) => new DocClient(e.link, { docId: 7 }));
      for (const [i, c] of cs.entries()) {
        await c.open();
        ends[i].deliver();
      }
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
      assert.equal(cs[0].local, server.text, "client 1");
      assert.equal(cs[1].local, server.text, "client 2");
      assert.ok(cs.every((c) => c.sent === null && c.rev === server.rev));
      cs.forEach((c) => c.dispose());
    }),
    { numRuns: 150 },
  );
  assert.ok(rounds > 0);
});

test("IME: marked text is never sent; the commit is", async () => {
  const server = new Server("ab");
  const a = connect(server, 1);
  const c = new DocClient(a.link, { tabId: 1 });
  await c.open();
  a.deliver();
  c.setComposing(true);
  c.edit("aにb");
  c.flushNow();
  assert.equal(a.runs.filter((r) => r.type === "doc_edit").length, 0);
  c.edit("a日本b");
  c.setComposing(false);
  c.flushNow();
  assert.deepEqual(a.runs.at(-1).ops, [[1, 0, "日本"]]);
  c.dispose();
});

// ---- the component ----

test("WebEditor: line numbers, dirty mark, ⌘S/Ctrl+S saves, the conflict banner's four choices, find", async () => {
  const b = await loadBundle(`export { WebEditor } from "../uitree/WebEditor.tsx";`);
  await withDom(b, async ({ root }) => {
    const mod = /Mac|iPhone|iPad/.test(globalThis.navigator?.platform ?? "") ? { metaKey: true } : { ctrlKey: true }; // ⌘ on a Mac, Ctrl elsewhere
    const server = new Server("alpha\nbeta\ngamma");
      const a = connect(server, 1);
    let client: any = null;
    b.render(b.h(b.WebEditor, { link: a.link, target: { tabId: 9 }, title: "notes.md", onClient: (c: any) => (client = c) }), root as any);
    await flush();
    await settle(a.deliver);
    await flush();
    const area = root.one("uit-code")!;
    assert.equal(area.value, "alpha\nbeta\ngamma");
    assert.deepEqual(root.all("uit-ln").map((e) => e.textContent), ["1", "2", "3"]);
    assert.equal(root.one("uit-dirty"), null);
    area.value = "alpha\nbeta\ngamma\ndelta";
    area.selectionStart = area.selectionEnd = area.value.length;
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    await flush();
    assert.ok(root.one("uit-dirty"), "dirty at once");
    assert.equal(root.all("uit-ln").length, 4);
    const save = new FakeEvent("keydown", { key: "s", ...mod, bubbles: true });
    area.dispatchEvent(save);
    assert.ok(save.defaultPrevented);
    await settle(a.deliver);
    await flush();
    assert.equal(server.disk, "alpha\nbeta\ngamma\ndelta");
    assert.equal(root.one("uit-dirty"), null);
    // a remote batch lands while the caret is mid-text: the caret moves with its text
    area.value = "alpha\nbeta\ngamma\ndelta!";
    area.selectionStart = area.selectionEnd = 8;
    area.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    client.selection = [8, 8];
    server.edit(2, server.rev, [[0, 0, ">> "]]);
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
    const banner = root.one("uit-conflict")!;
    assert.equal(banner.getAttribute("role"), "alert");
    assert.deepEqual(banner.findAll((e) => e.localName === "button").map((e) => e.textContent), ["Compare", "Reload", "Keep mine", "Overwrite"]);
    root.button("Compare")!.click();
    await flush();
    await flush();
    assert.ok(root.one("uit-compare"));
    root.button("Overwrite")!.click();
    await flush();
    await flush();
    assert.equal(root.one("uit-conflict"), null);
    assert.equal(server.disk, ">> alpha\nbeta\ngamma\ndelta!");
    // find
    area.dispatchEvent(new FakeEvent("keydown", { key: "f", ...mod, bubbles: true }));
    await flush();
    const box = root.one("uit-find-input")!;
    box.typeIn("a");
    await flush();
    assert.match(root.one("uit-find")!.textContent, /6 found/);
    box.dispatchEvent(new FakeEvent("keydown", { key: "Enter", bubbles: true }));
    assert.equal(area.selectionEnd - area.selectionStart, 1);
  });
});

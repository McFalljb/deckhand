// The UI tree in the browser (web/src/uitree): the frozen golden vectors of tests/ui-wire/v1/
// replayed byte for byte against the Odin codec, the applier's all-or-nothing refusals, generated
// trees through encode/decode and diff/apply, the ui.* conversation with a link, the renderer for
// every Node_Kind, focus groups, field drafts across patches, tokens, placement and the CSS.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import fc from "fast-check";
import {
  applyOps, applyPatch, decodeFull, decodeFullText, decodePatchText, encodeFull, encodePatch, formatFloat,
  treeDiff, treeEqual, uiirCheck, UiTreeClient, MAX_UNACKED, type UiLink,
} from "../src/uitree/store.ts";
import { FLAG, NODE_KIND_NAMES, NATIVE_KIND_NAMES, REVEAL_REFUSED, emptyFields, hasFlag, type UiNode, type UiTree, type PatchOp } from "../src/uitree/types.ts";
import { childDir, nodeStyle, placePopover, selEdge, themeVars, tokenValueOk, POPOVER_MAX_H, SP_2 } from "../src/uitree/tokens.ts";
import { parseMarkdown, safeHref } from "../src/uitree/markdown.ts";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type Bundle, type FakeElement } from "./fakedom.ts";
import { cascade } from "./minicss.ts";

const here = dirname(fileURLToPath(import.meta.url));
const golden = (name: string) => readFileSync(join(here, "..", "..", "tests", "ui-wire", "v1", name + ".json"), "utf8");
const ok = <T>(r: { ok: true; value: T } | { ok: false; err: string }): T => {
  if (!r.ok) assert.fail(r.err);
  return r.value;
};
const full = () => ok(decodeFullText(golden("full_minimal")));

// ---- golden vectors (byte parity with src/uiir) ----

test("golden full_minimal: decodes (text and object), passes uiir_check, re-encodes to its exact bytes", () => {
  const bytes = golden("full_minimal");
  const t = full();
  assert.equal(uiirCheck(t), "");
  assert.equal(encodeFull(t), bytes);
  assert.equal(encodeFull(ok(decodeFull(JSON.parse(bytes)))), bytes, "the object link.ts hands over decodes the same");
  assert.equal(t.gen, 812);
  assert.equal(t.viewRev, 4471);
  assert.equal(t.nodes.size, 9);
  assert.equal(t.nodes.get("0x5d7681a40affd61f")!.text, 'Rename "it" — ü');
  assert.equal(t.nodes.get("0xdcbfa3a97f601cd3")!.layout.h.v, 240.5);
  assert.deepEqual(t.actions[2], { id: "ui.intent", args: '{"args":[1,2.5,"x"],"name":"pick"}', kind: 2 });
});

for (const name of ["patch_edit", "patch_delete_subtree", "patch_elide", "patch_sheet", "patch_tint", "patch_reveal"]) {
  test(`golden ${name}: re-encodes to its bytes, applies, and tree_diff of the result gives the vector again`, () => {
    const bytes = golden(name);
    const p = ok(decodePatchText(bytes));
    assert.equal(encodePatch(p), bytes);
    const base = full();
    const before = encodeFull(base);
    const a = applyPatch(base, p);
    assert.ok(a.ok, a.ok ? "" : a.err);
    assert.equal(encodeFull(base), before, "the old tree is untouched");
    assert.equal(uiirCheck(a.tree), "");
    assert.equal(a.tree.gen, 813);
    assert.equal(a.tree.base, 812);
    assert.equal(a.tree.viewRev, 4472);
    // the Odin test made the vector as tree_diff(base, want): the same diff of our result is the
    // same bytes, so our applied tree is the tree Odin's applier gives
    assert.equal(encodePatch({ base: 812, gen: 813, viewRev: 4472, ops: treeDiff(base, a.tree)! }), bytes);
    // and the decoded full of our result reads back equal
    assert.deepEqual(treeEqual(ok(decodeFullText(encodeFull(a.tree))), a.tree), [true, ""]);
  });
}

test("golden patches: what they change, and every untouched subtree keeps its node objects", () => {
  const base = full();
  const edit = applyPatch(base, ok(decodePatchText(golden("patch_edit"))));
  assert.ok(edit.ok);
  const t = edit.tree;
  assert.equal(t.nodes.get("0x5569a6aea7a661f0")!.text, "4 waiting");
  assert.deepEqual(t.nodes.get("0x345c555856486d36")!.children, ["0x5d7681a40affd61f", "0x5569a6aea7a661f0", "0x92b882be8da80675"]);
  assert.deepEqual(t.actions[3], { id: "session.new", args: "", kind: 0 });
  for (const id of ["0xdcbfa3a97f601cd3", "0x4b13ce045d05e7ce", "0xaaf604bd0c801382", "0xd62b57136598bb12", "0x5d7681a40affd61f"]) {
    assert.equal(t.nodes.get(id), base.nodes.get(id), `${id} kept`);
  }
  for (const id of ["0x8c05a2a60add85e9", "0x345c555856486d36", "0x5569a6aea7a661f0"]) assert.notEqual(t.nodes.get(id), base.nodes.get(id), `${id} new`);
  const del = applyPatch(base, ok(decodePatchText(golden("patch_delete_subtree"))));
  assert.ok(del.ok);
  assert.equal(del.tree.nodes.size, 6);
  for (const id of ["0xaaf604bd0c801382", "0xd62b57136598bb12", "0xd62b56136598b95f"]) assert.ok(!del.tree.nodes.has(id));
});

test("golden invalid_cycle: refused as a cycle, from text and from an object", () => {
  const r = decodeFullText(golden("invalid_cycle"));
  assert.ok(!r.ok && /cycle/.test(r.err), JSON.stringify(r));
  const o = decodeFull(JSON.parse(golden("invalid_cycle")));
  assert.ok(!o.ok && /cycle/.test(o.err));
});

// ---- refusals: all or nothing ----

const bad = (ops: PatchOp[], re: RegExp) => {
  const t = full();
  const before = encodeFull(t);
  const r = applyOps(t, ops);
  assert.ok(!r.ok, `${re} should refuse`);
  assert.match(r.err, re);
  assert.equal(encodeFull(t), before);
};

test("apply: each refusal leaves the tree as it was, even after ops that would have worked", () => {
  const good = ok(decodePatchText(golden("patch_edit"))).ops;
  // every prefix of a good patch followed by a failing op: refused, nothing changed
  for (let i = 0; i <= good.length; i++) bad([...good.slice(0, i), { op: "del", id: "0x1234" }], /no node/);
  bad([{ op: "del", id: "0x8c05a2a60add85e9" }], /del: the root/);
  bad([{ op: "kids", id: "0x345c555856486d36", kids: ["0x345c555856486d36"] }], /its own child/);
  bad([{ op: "kids", id: "0x345c555856486d36", kids: ["0x5d7681a40affd61f", "0x5d7681a40affd61f"] }], /a child twice/);
  bad([{ op: "act", index: 1, id: "", args: "{}", kind: 0 }], /cleared slot with args/);
  bad([{ op: "act", index: 0, id: "x", args: "", kind: 0 }], /index out of range/);
  const put = (id: string, parent: string, kind = "text" as const) => ({ op: "put" as const, id, parent, node: { ...full().nodes.get("0x5569a6aea7a661f0")!, kind } });
  bad([put("0x77", "0x0")], /without a parent/);
  bad([put("0x8c05a2a60add85e9", "0x345c555856486d36")], /root with a parent/);
  bad([put("0x77", "0x345c555856486d36")], /orphan/); // put alone: not in any kids list
  // a node moved by put to another parent but still listed by the old one
  bad([put("0x5569a6aea7a661f0", "0xaaf604bd0c801382")], /not the node listing it/);
  // a native node from a user provider is allowed; a native node from a mod provider is refused
  const native = { ...full().nodes.get("0x4b13ce045d05e7ce")!, provider: 1 };
  const userNative = applyOps(full(), [{ op: "put", id: "0x4b13ce045d05e7ce", parent: "0x8c05a2a60add85e9", node: native }]);
  assert.ok(userNative.ok, userNative.ok ? "" : userNative.err);
  {
    const base = full();
    const modTree: UiTree = { ...base, providers: base.providers.map((p, i) => (i === 1 ? { ...p, trust: "mod" } : p)) };
    const before = encodeFull(modTree);
    const r = applyOps(modTree, [{ op: "put", id: "0x4b13ce045d05e7ce", parent: "0x8c05a2a60add85e9", node: native }]);
    assert.ok(!r.ok, "mod native should refuse");
    assert.match(r.err, /untrusted/);
    assert.equal(encodeFull(modTree), before);
  }
  bad([{ op: "put", id: "0x5569a6aea7a661f0", parent: "0x345c555856486d36", node: { ...full().nodes.get("0x5569a6aea7a661f0")!, flags: FLAG.mirror } }], /mirror/);
  const term = full().nodes.get("0xdcbfa3a97f601cd3")!;
  bad([{ op: "put", id: "0x99", parent: "0x345c555856486d36", node: term }, { op: "kids", id: "0x345c555856486d36", kids: ["0x5d7681a40affd61f", "0x5569a6aea7a661f0", "0x99"] }], /two interactive surfaces/);
});

test("apply: trailing cleared actions are dropped, a cleared slot in the middle stays null", () => {
  const t = full();
  const r = applyOps(t, [{ op: "act", index: 2, id: "", args: "", kind: 0 }, { op: "put", id: "0xd62b57136598bb12", parent: "0xaaf604bd0c801382", node: { ...t.nodes.get("0xd62b57136598bb12")!, events: [0, 0, 0, 0, 0, 0, 0] } }]);
  assert.ok(r.ok, r.ok ? "" : r.err);
  assert.equal(r.tree.actions.length, 2);
  const m = applyOps(t, [{ op: "act", index: 1, id: "", args: "", kind: 0 }, { op: "put", id: "0x5d7681a40affd61f", parent: "0x345c555856486d36", node: { ...t.nodes.get("0x5d7681a40affd61f")!, events: [0, 0, 0, 0, 0, 0, 0] } }]);
  assert.ok(m.ok, m.ok ? "" : m.err);
  assert.deepEqual(m.tree.actions.slice(0, 2), [null, null]);
});

test("patch headers: a stale base is told apart, gen must pass base, safe integers only", () => {
  const t = full();
  const r = applyPatch(t, { base: 811, gen: 812, viewRev: 1, ops: [] });
  assert.ok(!r.ok && r.stale);
  const g = applyPatch(t, { base: 812, gen: 812, viewRev: 1, ops: [] });
  assert.ok(!g.ok && !g.stale);
  const b = golden("patch_edit");
  assert.ok(!decodePatchText(b.replace('"gen":813', '"gen":9007199254740992')).ok, "past 2^53 - 1");
  assert.ok(!decodePatchText(b.replace('"gen":813', '"gen":813.0')).ok, "a float where an integer goes");
  assert.ok(!decodePatchText(b.replace('"v":1', '"v":2')).ok, "another wire version");
  assert.ok(!decodePatchText(b.replace('"type":"ui.patch"', '"type":"ui.full"')).ok);
  assert.ok(!decodePatchText(b.replace('["act"', '["nope"')).ok, "an unknown op");
  assert.ok(!decodePatchText(b.replace('"0x92b882be8da80675"', '"0x"')).ok, "an empty id");
  assert.ok(!decodePatchText(b.replace('"0x92b882be8da80675"', '"0x0092b882be8da806751"')).ok, "an id over 16 digits");
  assert.equal(ok(decodePatchText(b.replace('"0x92b882be8da80675"', '"0x92B882BE8DA80675"'))).ops[1].op === "put" && (ok(decodePatchText(b.replace('"0x92b882be8da80675"', '"0x92B882BE8DA80675"'))).ops[1] as any).id, "0x92b882be8da80675", "upper case and a leading zero read as the same id");
  assert.ok(!decodePatchText(b.replace('["text","0x5569a6aea7a661f0","4 waiting"]', '["text","0x5569a6aea7a661f0"]')).ok, "a text op without its text");
  assert.ok(decodePatchText(b.replace('"view_rev":4472', '"view_rev":4472,"later":{"x":[1,2]}')).ok, "unknown keys are the wire growing");
  assert.ok(!decodeFullText(golden("full_minimal").replace('"part":1,"parts":1', '"part":1,"parts":2')).ok, "a chunk alone");
  assert.ok(!decodeFullText(golden("full_minimal").replace('"api":1', '"api":2')).ok, "another API revision");
  assert.ok(!decodeFullText(golden("full_minimal").replace('"trust":"user"', '"trust":"root"')).ok, "an unknown trust");
  const moved = decodeFullText(golden("full_minimal").replace('"key":"count","p":"0x345c555856486d36"', '"key":"count","p":"0x8c05a2a60add85e9"'));
  assert.ok(!moved.ok && /not the node listing it/.test(moved.err), "a child naming another parent than its lister");
  const orphan = decodeFullText(golden("full_minimal").replace('"c":["0x5d7681a40affd61f","0x5569a6aea7a661f0"]', '"c":["0x5d7681a40affd61f"]'));
  assert.ok(!orphan.ok && /orphan/.test(orphan.err), "a node no one lists");
  assert.ok(!decodeFullText(golden("full_minimal").replace('"weight":2', '"weight":256')).ok, "a u8 past 255");
});

test("canonical numbers: Odin's shortest 'g' for f32 sizes and f64 args", () => {
  assert.equal(formatFloat(240.5, 32), "240.5");
  assert.equal(formatFloat(80, 32), "80");
  assert.equal(formatFloat(Math.fround(0.1), 32), "0.1");
  assert.equal(formatFloat(2.5, 64), "2.5");
  assert.equal(formatFloat(1e6, 64), "1e+06");
  assert.equal(formatFloat(123456, 64), "123456");
  assert.equal(formatFloat(1234567.5, 64), "1.2345675e+06");
  assert.equal(formatFloat(0.0001, 64), "0.0001");
  assert.equal(formatFloat(0.00001, 64), "1e-05");
  assert.equal(formatFloat(-3.25, 64), "-3.25");
  assert.equal(formatFloat(1e100, 64), "1e+100");
  // every f32 the format writes reads back to itself (a sweep over exponents and mantissas)
  fc.assert(fc.property(fc.float({ noNaN: true, noDefaultInfinity: true }), (x) => Math.fround(Number(formatFloat(x, 32))) === x || x === 0));
});

// ---- generated trees: encode/decode and diff/apply round trips ----

interface Spec {
  id: number;
  parent: number; // index into specs (-1: the root)
  kind: string;
  text: string;
  key: string;
  w: number;
}
const textArb = fc.oneof(fc.constant(""), fc.string({ maxLength: 6 }), fc.constantFrom('q"uote\\', "tab\tnew\nline", "ü—✓", "\u0001ctl", "😀"));
const kindArb = fc.constantFrom("row", "column", "text", "button", "badge", "stack", "scroll", "spacer");
const specsArb = fc.array(fc.record({ parent: fc.nat(), kind: kindArb, text: textArb, w: fc.constantFrom(0, 1, 12.5, 0.3) }), { minLength: 1, maxLength: 14 }).map((xs) =>
  xs.map((x, i): Spec => ({ id: 0x100 + i, parent: i === 0 ? -1 : x.parent % i, kind: x.kind, text: x.text, key: "k" + i, w: x.w })),
);
function treeOf(specs: Spec[], gen = 5): UiTree {
  const hex = (n: number) => "0x" + n.toString(16);
  const nodes = specs.map((s, i) => {
    const o: any = { id: hex(s.id), k: s.kind, key: s.key };
    if (s.parent >= 0) o.p = hex(specs[s.parent].id);
    const kids = specs.filter((c) => c.parent === i).map((c) => hex(c.id));
    if (kids.length) o.c = kids;
    if (s.text) o.t = s.text;
    if (s.w) o.l = { w: { k: "fixed", v: s.w } };
    return o;
  });
  return ok(decodeFull({ v: 1, type: "ui.full", gen, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: { a: "#fff" } }, root: hex(specs[0].id), nodes, actions: [], providers: [{ id: "deckhand", trust: "bundled" }] }));
}
// another version of the same tree: texts changed, subtrees dropped, nodes added, kids reordered
const mutate = (specs: Spec[], seed: number[]): Spec[] => {
  let out = specs.map((s) => ({ ...s }));
  seed.forEach((r, j) => {
    const i = r % out.length;
    switch (j % 4) {
      case 0: out[i].text = out[i].text + "!"; break;
      case 1: if (i > 0) { const gone = new Set([i]); for (let more = true; more; ) { more = false; out.forEach((x, k) => { if (!gone.has(k) && gone.has(x.parent)) (gone.add(k), (more = true)); }); }
        const keep = out.map((_, k) => !gone.has(k)); const idx: number[] = []; let n = 0; keep.forEach((y) => idx.push(y ? n++ : -1));
        out = out.filter((_, k) => keep[k]).map((s) => ({ ...s, parent: s.parent < 0 ? -1 : idx[s.parent] })); } break;
      case 2: out.push({ id: 0x900 + j, parent: i, kind: "text", text: "new", key: "n" + j, w: 0 }); break;
      case 3: {
        // swap two siblings (their places in the parent's kids), parents remapped by index
        const k = out.findIndex((x, n) => n > i && x.parent === out[i].parent);
        if (i > 0 && k > 0) {
          const sw = (n: number) => (n === i ? k : n === k ? i : n);
          [out[i], out[k]] = [out[k], out[i]];
          out = out.map((x) => ({ ...x, parent: x.parent < 0 ? -1 : sw(x.parent) }));
        }
        break;
      }
    }
  });
  return out;
};

test("generated trees: decode(encode(t)) is t, and apply(old, diff(old, new)) is new (all op kinds hit)", () => {
  const hits = { del: 0, put: 0, kids: 0, text: 0 };
  fc.assert(
    fc.property(specsArb, fc.array(fc.nat(), { maxLength: 8 }), (specs, seed) => {
      const old = treeOf(specs);
      assert.equal(uiirCheck(old), "");
      assert.equal(encodeFull(ok(decodeFullText(encodeFull(old)))), encodeFull(old));
      const want = treeOf(mutate(specs, seed), 6);
      const ops = treeDiff(old, want);
      if (!ops) return;
      for (const o of ops) if (o.op in hits) hits[o.op as keyof typeof hits]++;
      const r = applyPatch(old, ok(decodePatchText(encodePatch({ base: 5, gen: 6, viewRev: 1, ops }))));
      assert.ok(r.ok, r.ok ? "" : r.err);
      assert.equal(uiirCheck(r.tree), "");
      assert.deepEqual(treeEqual(r.tree, { ...want, base: 5 }), [true, ""]);
    }),
    { numRuns: 300 },
  );
  for (const [k, n] of Object.entries(hits)) assert.ok(n > 0, `the ${k} op never ran`);
});

// ---- the client on a link ----

function fakeLink(features: string[] = ["ui_tree_v1"]) {
  const sent: any[] = [];
  const runs: any[] = [];
  const handlers = new Map<string, Set<(m: any) => void>>();
  const storeSubs = new Set<() => void>();
  const store = { version: 0, subscribe: (fn: () => void) => (storeSubs.add(fn), () => storeSubs.delete(fn)) };
  const link: UiLink & { emit(m: any): void; bump(v: number): void; upNow: boolean } = {
    upNow: true,
    get up() {
      return this.upNow;
    },
    features,
    store,
    sendJson: (m) => (sent.push(m), true),
    onJson: (type, fn) => {
      let s = handlers.get(type);
      if (!s) handlers.set(type, (s = new Set()));
      s.add(fn);
      return () => s!.delete(fn);
    },
    run: async (c) => (runs.push(c), { ok: true }),
    emit: (m) => handlers.get(m.type)?.forEach((fn) => fn(m)),
    bump: (v) => {
      store.version = v;
      storeSubs.forEach((fn) => fn());
    },
  };
  return { link, sent, runs };
}
const newClient = (link: UiLink) => new UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h: 800, scale: 2 }) });

test("only crossing the desktop rail height threshold resubscribes", () => {
  const { link, sent } = fakeLink();
  let h = 900;
  const c = new UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h, scale: 2 }) });
  c.start();
  for (h of [850, 849, 800, 600, 480, 850]) c.resize();
  assert.deepEqual(sent.map((m: any) => m.viewport.h), [900, 849, 850]);
  c.setProfile("compact");
  h = 480;
  c.resize();
  assert.equal(sent.length, 4);
});

test("only a desktop width class change resubscribes, and only when controlling", () => {
  const { link, sent } = fakeLink();
  let w = 1440;
  const c = new UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w, h: 700, scale: 2 }) });
  c.start();
  for (w of [1200, 1199, 960, 959, 900, 1200]) c.resize();
  assert.deepEqual(sent.map((m: any) => m.viewport.w), [1440, 1199, 959, 1200]);
  c.setProfile("compact");
  w = 390;
  c.resize();
  assert.equal(sent.length, 5);
  c.setProfile("desktop");
  c.setControlled(false);
  w = 1440;
  c.resize();
  assert.equal(sent.length, 6);
});

test("client: subscribe, full, patch, one ack per generation, a stale base asks again once", () => {
  const { link, sent } = fakeLink();
  const c = newClient(link);
  assert.ok(c.supported);
  c.start();
  assert.deepEqual(sent.shift(), { type: "ui.subscribe", root: "deckhand.root", profile: "desktop", have: 0, viewport: { w: 1280, h: 800, scale: 2 } });
  link.emit(JSON.parse(golden("full_minimal")));
  assert.deepEqual(sent.shift(), { type: "ui.ack", gen: 812 });
  link.emit(JSON.parse(golden("patch_edit")));
  assert.deepEqual(sent.shift(), { type: "ui.ack", gen: 813 });
  assert.equal(c.tree!.gen, 813);
  link.emit(JSON.parse(golden("patch_edit"))); // base 812 again: an old one, dropped
  assert.equal(sent.length, 0);
  const ahead = { ...JSON.parse(golden("patch_edit")), base: 900, gen: 901 };
  link.emit(ahead);
  link.emit({ ...ahead, base: 901, gen: 902 });
  assert.deepEqual(sent, [{ type: "ui.subscribe", root: "deckhand.root", profile: "desktop", have: 813, viewport: { w: 1280, h: 800, scale: 2 } }]);
  assert.equal(c.tree!.gen, 813);
  assert.equal(c.stats.stale, 3);
});

test("client: a patch waits for the replica's view_rev, unacked; past the credit it asks for a ui.full", () => {
  const { link, sent } = fakeLink();
  const c = newClient(link);
  c.start();
  link.emit(JSON.parse(golden("full_minimal")));
  sent.length = 0;
  link.bump(4000);
  link.emit(JSON.parse(golden("patch_edit"))); // view_rev 4472
  assert.equal(c.tree!.gen, 812, "held");
  assert.equal(sent.length, 0, "not acked while held");
  link.bump(4472);
  assert.equal(c.tree!.gen, 813);
  assert.deepEqual(sent, [{ type: "ui.ack", gen: 813 }]);
  sent.length = 0;
  link.bump(1);
  for (let g = 813; g < 813 + MAX_UNACKED + 1; g++) link.emit({ ...JSON.parse(golden("patch_delete_subtree")), base: g, gen: g + 1, view_rev: 99999 });
  assert.equal(sent.at(-1)?.type, "ui.subscribe");
  assert.equal((sent.at(-1) as any)?.have, 0);
  c.stop();
});

test("client: a refused patch changes nothing and asks for a ui.full; ui.reset shows recovery; api_mismatch gives the page back", () => {
  const { link, sent } = fakeLink();
  const c = newClient(link);
  c.start();
  link.emit(JSON.parse(golden("full_minimal")));
  const t = c.tree;
  sent.length = 0;
  link.emit({ v: 1, type: "ui.patch", base: 812, gen: 813, view_rev: 1, ops: [["kids", "0x345c555856486d36", ["0x8c05a2a60add85e9"]]] });
  assert.equal(c.tree, t);
  assert.equal(sent[0].type, "ui.subscribe");
  assert.equal(sent[0].have, 0);
  link.emit({ v: 1, type: "ui.reset", why: "host_restart" });
  assert.equal(c.reset, "host_restart");
  assert.ok(c.tree, "the old tree stays while a new one comes");
  link.emit(JSON.parse(golden("full_minimal")));
  assert.equal(c.reset, "");
  link.emit({ v: 1, type: "ui.reset", why: "api_mismatch" });
  assert.equal(c.tree, null);
  c.stop();
  assert.deepEqual(sent.at(-1), { type: "ui.unsubscribe" });
});

test("client: a chunked ui.full is put back together from its parts", () => {
  const { link } = fakeLink();
  const c = newClient(link);
  c.start();
  const m = JSON.parse(golden("full_minimal"));
  link.emit({ ...m, nodes: m.nodes.slice(0, 4), part: 1, parts: 2 });
  assert.equal(c.tree, null);
  link.emit({ v: 1, type: "ui.full", gen: m.gen, profile: m.profile, nodes: m.nodes.slice(4), part: 2, parts: 2 });
  assert.equal(encodeFull(c.tree!), golden("full_minimal"));
});

test("client: chunked ui.full parts must be 1..parts in order, of one gen and profile, at most MAX_PARTS and MAX_NODES; else all of it goes", () => {
  const { link } = fakeLink();
  const c = newClient(link);
  c.start();
  const m = JSON.parse(golden("full_minimal"));
  const p = (part: number, parts: number, extra: object = {}) => ({ ...m, nodes: m.nodes.slice(part === 1 ? 0 : 4 + (part - 2), part === 1 ? 4 : 5 + (part - 2)), part, parts, ...extra });
  const refused = () => c.stats.refused;
  let n = refused();
  // a part before its first, a second part twice (out of order), another generation's, another profile's
  link.emit(p(2, 2));
  assert.equal(refused(), ++n);
  for (const bad of [p(3, 3), p(2, 2, { gen: 999 }), p(2, 2, { profile: "compact" }), p(2, 3)]) {
    link.emit(p(1, 2));
    link.emit(bad);
    assert.equal(refused(), ++n, JSON.stringify({ part: bad.part, parts: bad.parts, gen: bad.gen, profile: bad.profile }));
    assert.equal(c.tree, null, "nothing applied from a broken set");
    link.emit({ ...p(2, 2), nodes: m.nodes.slice(4) }); // what was gathered went with it
    assert.equal(refused(), ++n);
  }
  // bounds: parts past MAX_PARTS, 0, not an integer; nodes past MAX_NODES while gathering
  for (const parts of [65, 0, 1.5, 1e9]) {
    link.emit(p(1, parts));
    assert.equal(refused(), ++n, `parts ${parts}`);
  }
  const many = Array.from({ length: 20_001 }, () => m.nodes[0]);
  link.emit({ ...p(1, 3), nodes: many.slice(0, 10_001) });
  link.emit({ ...p(2, 3), nodes: many.slice(10_001) });
  assert.equal(refused(), ++n, "over MAX_NODES before the last part");
  assert.equal(c.tree, null);
  // and a good set after all that
  link.emit(p(1, 2));
  link.emit({ ...p(2, 2), nodes: m.nodes.slice(4) });
  assert.equal(encodeFull(c.tree!), golden("full_minimal"));
  assert.equal(refused(), n);
});

test("desktop Quick switch: ⌘P toggles, ⌘1–9 use the displayed slots and respect disabled rows and handoff", () => {
  const { link, sent, runs } = fakeLink();
  const c = newClient(link);
  c.start();
  link.emit(groupTree());
  const key = (key: string) => c.paletteKey({ key, metaKey: true } as KeyboardEvent, true);
  for (const name of ["k", "p"]) {
    const ctrl = { key: name, ctrlKey: true } as KeyboardEvent;
    assert.equal(c.paletteKey(ctrl, true), false, "Mac only uses Command");
    const term = { ...ctrl, target: { closest: (s: string) => s.includes(".term-host") } } as unknown as KeyboardEvent;
    assert.equal(c.paletteKey(term, false), false, "shell owns Ctrl+K/P");
    assert.equal(c.paletteKey(term, true), false);
    assert.equal(c.paletteKey({ ...ctrl, repeat: true } as KeyboardEvent, false), true, "Ctrl off Mac outside a terminal");
  }
  assert.equal(key("1"), false, "ordinary menus never claim the shortcut");
  assert.ok(key("p"));
  const m = groupTree();
  m.gen++;
  Object.assign(m.nodes[0], { k: "focus_group", key: "quick_open" });
  Object.assign(m.nodes[1], { k: "scroll", key: "results", c: [] });
  m.nodes.splice(2, 3);
  for (let i = 1; i <= 9; i++) {
    const id = `0x1${i}`;
    m.nodes[1].c.push(id);
    m.nodes.push({ id, k: "menu_item", p: "0x10", key: `i${i}`, e: { press: 1 }, fl: i === 2 ? ["disabled"] : [] });
  }
  link.emit(m);
  assert.ok(key("p"));
  assert.deepEqual(runs, [{ type: "set_focus", widget: "palette:open_file" }, { type: "set_focus", widget: "" }]);
  for (let i = 1; i <= 9; i++) assert.ok(key(String(i)));
  assert.deepEqual(sent.filter((x) => x.type === "ui.event").map((x) => x.node), [1, 3, 4, 5, 6, 7, 8, 9].map((n) => `0x1${n}`));
  assert.ok(key("o"));
  assert.deepEqual(runs.at(-1), { type: "set_focus", widget: "picker:open_folder" });
  for (const tag of ["input", "textarea", "contenteditable", ".uit-k-surface"]) {
    const field = { key: "o", metaKey: true, target: { closest: (s: string) => s.includes(tag) } } as unknown as KeyboardEvent;
    assert.equal(c.paletteKey(field, true), false, tag);
  }
  assert.ok(key("n"));
  assert.deepEqual(runs.at(-1), { type: "set_focus", widget: "picker:new" });
  m.gen++;
  m.nodes[0].key = "new_menu";
  link.emit(m);
  assert.ok(c.paletteKey({ key: "N", metaKey: true, shiftKey: true } as KeyboardEvent, true));
  assert.deepEqual(runs.at(-1), { type: "set_focus", widget: "picker:new_session" });
  assert.ok(key("3"));
  assert.equal(sent.at(-1)?.node, "0x13");
  c.setControlled(false);
  assert.equal(key("n"), false);
  assert.equal(key("o"), false);
  assert.equal(key("k"), false);
  assert.equal(key("1"), false);
  c.stop();
});

test("desktop attention keys follow bundled tab and session rows, not fields or modal backgrounds", () => {
  const { link, sent, runs } = fakeLink();
  const c = newClient(link);
  c.start();
  const m = groupTree();
  Object.assign(m.nodes[1], { k: "tabs", key: "tabs" });
  Object.assign(m.nodes[2], { k: "tab", key: "tab:11", f: { shortcut: 9 }, e: { press: 1 } });
  Object.assign(m.nodes[3], { k: "button", key: "close:11" });
  Object.assign(m.nodes[4], { k: "tab", key: "tab:13", f: { shortcut: 10 }, e: { press: 1 } });
  Object.assign(m.nodes[5], { k: "focus_group", key: "sidebar" });
  Object.assign(m.nodes[6], { k: "button", key: "session:21", f: { shortcut: 18 }, e: { press: 1 } });
  link.emit(m);
  const key = (code: string, altKey = false, shiftKey = false) => c.paletteKey({ key: code === "KeyA" ? "a" : "?", code, metaKey: true, altKey, shiftKey } as KeyboardEvent, true);
  assert.ok(key("Digit2"));
  assert.equal(sent.at(-1)?.node, "0x13");
  const ctrl = { key: "1", ctrlKey: true } as KeyboardEvent;
  assert.equal(c.paletteKey(ctrl, false), false, "browser owns Ctrl+digit outside the desk");
  const desk = { ...ctrl, target: { closest: (s: string) => s === ".uit-root" } } as unknown as KeyboardEvent;
  assert.equal(c.paletteKey(desk, true), false, "Mac never captures Ctrl+digit");
  assert.ok(c.paletteKey(desk, false));
  assert.equal(sent.at(-1)?.node, "0x11");
  m.gen++;
  m.nodes[2].f.shortcut = 0;
  m.nodes[4].f.shortcut = 9;
  link.emit(m);
  assert.ok(key("Digit1"));
  assert.equal(sent.at(-1)?.node, "0x13", "other pane's tab doesn't count");
  assert.equal(key("Digit2"), false);
  assert.ok(key("Digit1", true));
  assert.equal(sent.at(-1)?.node, "0x21");
  // Changing project mode replaces the strip, not the session shortcuts.
  m.gen++;
  m.nodes[1].c = ["0x31"];
  m.nodes.splice(2, 3, { id: "0x31", p: "0x10", k: "tab", key: "tab:31", t: "draft.md", f: { shortcut: 9 }, e: { press: 1 } });
  link.emit(m);
  assert.ok(key("Digit1"));
  assert.equal(sent.at(-1)?.node, "0x31", "IDE file instead of the former Session shell");
  assert.equal(key("Digit2"), false);
  assert.ok(key("Digit1", true));
  assert.equal(sent.at(-1)?.node, "0x21");
  for (const back of [false, true]) {
    assert.ok(key("KeyA", true, back));
    assert.deepEqual(runs.at(-1), { type: "next_needing_you", back });
    assert.equal(c.paletteKey({ key: "a", ctrlKey: true, altKey: true, shiftKey: back } as KeyboardEvent, true), false);
  }
  assert.equal(c.paletteKey({ key: "q", code: "KeyA", metaKey: true, altKey: true } as KeyboardEvent, true), false, "AZERTY Q is not A");
  assert.ok(c.paletteKey({ key: "A", code: "KeyQ", metaKey: true, altKey: true } as KeyboardEvent, true));
  assert.deepEqual(runs.at(-1), { type: "next_needing_you", back: false });
  m.gen++;
  m.nodes[3].k = "dialog";
  m.nodes[3].fl = ["modal"];
  link.emit(m);
  assert.equal(key("Digit1"), false);
  assert.equal(key("KeyA", true), false);
  c.stop();
});

test("AltGr types in a desk field without invoking attention or session shortcuts", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const { link, sent, runs } = fakeLink();
    const c = newClient(link);
    c.start();
    const m = groupTree();
    Object.assign(m.nodes[1], { k: "focus_group", key: "sidebar" });
    for (const i of [1, 2]) Object.assign(m.nodes[i + 1], { k: "button", key: `session:${i}`, f: { shortcut: 17 + i }, e: { press: 1 } });
    link.emit(m);
    b.render(b.h(b.UiTreeView, { tree: c.tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const field = root.one("uit-k-field")!;
    field.focus();
    field.addEventListener("keydown", (e) => { if (c.paletteKey(e, false)) e.preventDefault(); });
    const count = sent.length;
    for (const [key, code] of [["ą", "KeyA"], ["@", "Digit2"], ["a", "KeyA"], ["2", "Digit2"]]) {
      const event = Object.assign(new FakeEvent("keydown", { key, ctrlKey: true, cancelable: true }), {
        altKey: true, code, getModifierState: (m: string) => m === "AltGraph" && (key === "a" || key === "2"),
      });
      assert.ok(field.dispatchEvent(event), `unconsumed ${key}`);
      field.typeIn(field.value + key);
    }
    assert.equal(field.value, "serverą@a2");
    assert.equal(sent.length, count);
    assert.equal(runs.length, 0);
    c.stop();
  });
});

test("collapsed Bridge and Files use only declared bundled session shortcuts, outside the DOM", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const { link, sent } = fakeLink();
    const c = newClient(link);
    c.start();
    const m = groupTree();
    Object.assign(m.nodes[1], { k: "focus_group", key: "sidebar" });
    Object.assign(m.nodes[2], { k: "button", key: "session:2", e: { press: 1 } }); // waiting, not #1
    Object.assign(m.nodes[5], { key: "session_keys", fl: ["hidden"] });
    m.providers.push({ id: "mod.x", trust: "mod" });
    Object.assign(m.nodes[6], { k: "button", key: "other", pv: 1, f: { shortcut: 18 }, e: { press: 1 } });
    Object.assign(m.nodes[7], { k: "button", key: "fallback:1", f: { shortcut: 18 }, e: { press: 1 } });
    for (const mode of ["sidebar", "files"]) {
      m.gen++;
      m.nodes[1].key = mode;
      link.emit(m);
      b.render(b.h(b.UiTreeView, { tree: c.tree, dispatch: () => true, surface: () => null }), root as any);
      await flush();
      assert.equal(root.find((e) => e.getAttribute("data-uit-key") === "fallback:1"), null);
      assert.ok(c.paletteKey({ key: "1", metaKey: true, altKey: true } as KeyboardEvent, true));
      assert.equal(sent.at(-1)?.node, "0x22", mode);
    }
    c.stop();
  });
});

for (const profile of ["desktop", "compact"] as const) test(`Go to symbol works outside editor focus with a bundled editor (${profile})`, () => {
  const { link, runs } = fakeLink();
  const c = new UiTreeClient(link, { profile: () => profile, viewport: () => ({ w: 900, h: 600, scale: 1 }) });
  c.start();
  const m = groupTree();
  m.profile = profile;
  const key = (mac: boolean) => c.paletteKey({ key: "O", shiftKey: true, metaKey: mac, ctrlKey: !mac } as KeyboardEvent, mac);
  link.emit(m);
  assert.equal(key(true), false);
  m.gen++;
  Object.assign(m.nodes[7], { k: "surface", sf: { k: "editor", view: "0x7", vk: 1 } });
  link.emit(m);
  for (const mac of [true, false]) {
    assert.ok(key(mac));
    assert.deepEqual(runs.at(-1), { type: "set_focus", widget: "palette:goto_symbol" });
  }
  c.stop();
});

test("device palette actions use the bundled preset, never event arguments or another provider", () => {
  const { link, runs } = fakeLink();
  const seen: unknown[] = [];
  const c = new UiTreeClient(link, { profile: () => "desktop", viewport: () => ({ w: 1280, h: 800, scale: 2 }),
    paletteDevice: (id, tab, doc, line) => seen.push([id, tab, doc, line]) });
  c.start();
  const m = groupTree();
  m.actions = [{ id: "palette_device", args: { id: "find_in_file", tab: 12, doc: 9 }, kind: 2 }];
  m.actions.push({ id: "palette_device", args: { id: "goto_symbol", tab: 12, doc: 9, line: 4 }, kind: 2 });
  Object.assign(m.nodes[6], { t: "find", e: { submit: 2 } });
  m.providers.push({ id: "mod.x", trust: "mod" });
  m.nodes[2].e = { press: 1 };
  Object.assign(m.nodes[3], { e: { press: 1 }, pv: 1 });
  link.emit(m);
  assert.ok(c.dispatch("0x11", "press", { id: "text_reset" }));
  assert.ok(c.dispatch("0x12", "press"));
  for (const value of ["findz", ""]) assert.equal(c.dispatch("0x21", "submit", { value }), false);
  assert.ok(c.dispatch("0x21", "submit", { value: "find", line: 99 }));
  assert.deepEqual(seen, [["find_in_file", 12, 9, undefined], ["goto_symbol", 12, 9, 4]]);
  m.gen++;
  m.actions[0] = { id: "inspect_ui", args: {}, kind: 2 };
  link.emit(m);
  assert.ok(c.dispatch("0x11", "press"));
  assert.ok(c.dispatch("0x12", "press"));
  assert.deepEqual(seen.slice(2), [["inspect_ui", 0, 0, undefined]], "only the bundled title-bar button enters Inspect");
  assert.deepEqual(runs, []);
  c.stop();
});

test("client dispatch: a core action runs its command, an intent goes as ui.event; nothing without the view", () => {
  const { link, sent, runs } = fakeLink();
  const c = newClient(link);
  c.start();
  link.emit(JSON.parse(golden("full_minimal")));
  sent.length = 0;
  assert.ok(c.dispatch("0x5d7681a40affd61f", "press"));
  assert.deepEqual(runs, [{ session: 12, type: "session.rename", _ui_provenance: { provider: "deckhand", component: 0, node: "0x5d7681a40affd61f" } }]);
  assert.ok(c.dispatch("0xd62b57136598bb12", "select", { i: 1 }));
  assert.deepEqual(sent, [{ type: "ui.event", gen: 812, node: "0xd62b57136598bb12", event: "select", args: { i: 1 } }]);
  assert.ok(!c.dispatch("0xd62b57136598bb12", "press"), "no action on that event");
  c.setControlled(false);
  sent.length = 0;
  assert.ok(!c.dispatch("0x5d7681a40affd61f", "press"));
  assert.equal(runs.length, 1);
  c.setControlled(true);
  assert.equal(sent[0].type, "ui.subscribe", "taking the view back asks from the generation it has");
  assert.equal((sent[0] as any).have, 812);
});

test("client dispatch security: a .Core action from a provider that is not bundled goes as ui.event; event args never replace preset args or the type", () => {
  const { link, sent, runs } = fakeLink();
  const c = newClient(link);
  c.start();
  const m = JSON.parse(golden("full_minimal"));
  // the user provider's text node (pv 1) carries the core action session.rename on press
  m.nodes = m.nodes.map((n: any) => (n.id === "0xd62b57136598bb12" ? { ...n, e: { press: 1, select: 2 } } : n));
  link.emit(m);
  sent.length = 0;
  assert.equal(c.tree!.providers[c.tree!.nodes.get("0xd62b57136598bb12")!.provider].trust, "user");
  assert.ok(c.dispatch("0xd62b57136598bb12", "press", { x: 1 }));
  assert.equal(runs.length, 0, "never the user's own command");
  assert.deepEqual(sent, [{ type: "ui.event", gen: 812, node: "0xd62b57136598bb12", event: "press", provider: "user", component: 0, action: "session.rename", args: { x: 1 } }]);
  // a bundled .Core action: the event's payload cannot replace its preset args, its type or its provenance
  assert.ok(c.dispatch("0x5d7681a40affd61f", "press", { session: 99, type: "close_tab", text: "typed", _ui_provenance: { provider: "forged" } }));
  assert.deepEqual(runs, [{ text: "typed", session: 12, type: "session.rename", _ui_provenance: { provider: "deckhand", component: 0, node: "0x5d7681a40affd61f" } }]);
});

// ---- tokens, placement, markdown ----

test("theme tokens become custom properties; a value that reaches outside is left out", () => {
  const v = themeVars({ hash: "0x1", tokens: [["accent", "#3b82f6"], ["bad", "url(https://x/y)"], ["eek", "var(--x)"], ["mix", "color-mix(in srgb, #fff 20%, #000)"], ["rail", "rgb(1, 2, 3)"]] });
  assert.deepEqual(v, { "--uin-1": "#3b82f6", "--ui-accent": "#3b82f6", "--uin-4": "color-mix(in srgb, #fff 20%, #000)", "--ui-mix": "color-mix(in srgb, #fff 20%, #000)", "--uin-5": "rgb(1, 2, 3)", "--ui-rail": "rgb(1, 2, 3)" });
  for (const x of ["expression(alert(1))", "red;background:red", "image(x)", "attr(x)", "\"x\""]) assert.ok(!tokenValueOk(x), x);
});

test("Study 06 radius tokens resolve to lengths, including bare numbers from Lua", () => {
  const vars = themeVars({ hash: "0x1", tokens: [["radius.md", "8"], ["radius.lg", "12px"], ["pane_dim", "0.10"]] });
  assert.equal(vars["--uin-1"], "8px");
  assert.equal(vars["--uin-2"], "12px");
  assert.equal(vars["--uin-3"], "0.10");
});

test("rich button and menu rows give the title the remaining width", () => {
  const title = emptyFields("text");
  title.layout.w = { kind: "grow", v: 1, min: 0, max: 0 };
  for (const kind of ["button", "menu_item"] as const) {
    assert.equal(nodeStyle(title, childDir(emptyFields(kind))).flex, "1 1 0", kind);
  }
});

test("placePopover: the native window's place_popover (below, flip, cap, clamp, point anchors)", () => {
  assert.deepEqual(placePopover([100, 100, 50, 20], 200, 150, 1000, 800), { x: 100, y: 124, w: 200, h: 150, flipped: false, scrolling: false });
  assert.deepEqual(placePopover([100, 700, 50, 20], 200, 150, 1000, 800), { x: 100, y: 546, w: 200, h: 150, flipped: true, scrolling: false });
  assert.deepEqual(placePopover([10, 10, 0, 0], 300, 900, 1000, 1000), { x: 10, y: 10, w: 300, h: POPOVER_MAX_H, flipped: false, scrolling: true });
  assert.equal(placePopover([990, 10, 0, 0], 200, 50, 1000, 800).x, 1000 - 200 - SP_2);
  // always inside the window's margins when it fits, never taller than asked or the cap
  fc.assert(fc.property(fc.integer({ min: 0, max: 1200 }), fc.integer({ min: 0, max: 900 }), fc.integer({ min: 1, max: 900 }), (x, y, ph) => {
    const p = placePopover([x, y, 20, 20], 240, ph, 1280, 900);
    return p.x >= SP_2 && p.x + p.w <= 1280 - SP_2 && p.y >= SP_2 && p.y + p.h <= 900 - SP_2 + 0.001 && p.h <= Math.min(ph, POPOVER_MAX_H);
  }));
});

test("markdown: no HTML passes, links only http(s)/mailto", () => {
  assert.equal(safeHref("javascript:alert(1)"), null);
  assert.equal(safeHref(" JaVaScRiPt:x"), null);
  assert.equal(safeHref("data:text/html,x"), null);
  assert.equal(safeHref("https://deckhand.dev/x"), "https://deckhand.dev/x");
  const b = parseMarkdown("# Hi\n\n<script>alert(1)</script> [x](javascript:alert(1)) **b** `c`\n\n- one\n- two\n\n```js\nlet a\n```");
  assert.equal(b[0].t, "h");
  assert.deepEqual(b[1], { t: "p", c: [{ t: "text", s: "<script>alert(1)</script> " }, { t: "text", s: "x" }, { t: "text", s: " " }, { t: "strong", c: [{ t: "text", s: "b" }] }, { t: "text", s: " " }, { t: "code", s: "c" }] });
  assert.equal(b[2].t, "ul");
  assert.deepEqual(b[3], { t: "pre", lang: "js", s: "let a" });
});

// ---- the renderer ----

const R = () => loadBundle(`
  export { InspectUI } from "../uitree/InspectUI.tsx";
  export { UiTreeHost } from "../uitree/Host.tsx";
  export { UiIcon, UiTreeView, fieldDrafts, NodeView, elideText } from "../uitree/Renderer.tsx";
  export { SurfaceView, PlatformCard, MarkdownView, DiffView, parseUnified, revealTermCursor } from "../uitree/Surfaces.tsx";
  export { decodeFull as decode, applyPatch as patch } from "../uitree/store.ts";
`);

test("renderer: the welcome tile and small mark use the actual SVGs, not tinted paths", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    for (const [name, file] of [["deckhand", "deckhand.svg"], ["skipper", "Mark.svg"]]) {
      b.render(b.h(b.UiIcon, { name }), root as any);
      const img = root.find((e) => e.tagName === "IMG");
      assert.ok(img, name);
      const src = img.getAttribute("src")!;
      assert.match(src, /^data:image\/svg\+xml[,;]/);
      assert.equal(await (await fetch(src)).text(), readFileSync(join(here, "../../assets/icon", file), "utf8"));
    }
  });
});

test("renderer: harnesses use their original marks and distinct fallback glyphs", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    for (const [id, file] of [["pi", "pi.svg"], ["claude", "clawd.svg"]]) {
      b.render(b.h(b.UiIcon, { name: `harness_${id}` }), root as any);
      const img = root.find((e) => e.tagName === "IMG");
      assert.ok(img, id);
      assert.equal(await (await fetch(img.getAttribute("src")!)).text(), readFileSync(join(here, "../../assets/harness", file), "utf8"));
    }
    const paths = new Set<string>();
    for (const id of ["codex", "agy", "copilot", "unknown"]) {
      b.render(b.h(b.UiIcon, { name: `harness_${id}` }), root as any);
      const d = root.find((e) => e.localName === "path")?.getAttribute("d");
      assert.ok(d);
      paths.add(d);
    }
    assert.equal(paths.size, 4);
  });
});

test("renderer: code and tabular text keep distinct roles on the wire", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    m.nodes = [{ id: "0x1", k: "column", key: "root", c: ["0x2", "0x3"] },
      { id: "0x2", p: "0x1", k: "text", key: "code", t: "let x", fl: ["code"] },
      { id: "0x3", p: "0x1", k: "text", key: "count", t: "123", fl: ["tabular"] }];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    assert.equal(root.one("uit-mono")?.textContent, "let x");
    assert.equal(root.one("uit-tabular")?.textContent, "123");
  });
});

test("elided text fits and keeps complete graphemes at both cuts", async () => {
  const { elideText } = await R();
  const clusters = ["a", "👩🏽‍💻", "é", "🇨🇦", "/", "b", ".", "t", "s"];
  const text = clusters.join("");
  for (const middle of [false, true]) {
    const valid = new Set(["", text]);
    for (let n = 0; n < clusters.length; n++) {
      const tail = middle ? Math.ceil(n / 2) : 0;
      valid.add(clusters.slice(0, n - tail).join("") + "…" + clusters.slice(clusters.length - tail).join(""));
    }
    for (let w = 0; w <= text.length; w++) {
      const shown = elideText(text, w, middle, (s: string) => s.length);
      assert.ok(valid.has(shown) && shown.length <= w, shown);
      if (w === text.length) assert.equal(shown, text);
      if (w === 3) assert.equal(shown, middle ? "a…s" : "a…");
    }
  }
});

test("renderer: with room, both elision modes show the full label without a tooltip", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const r = applyPatch(full(), ok(decodePatchText(golden("patch_elide"))));
    assert.ok(r.ok);
    b.render(b.h(b.UiTreeView, { tree: r.tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    for (const [key, text] of [["count", "3 waiting"], ["item:2", "two"]]) {
      const label = root.find((e) => e.getAttribute("data-uit-key") === key)!;
      assert.equal(label.textContent, text);
      assert.equal(label.getAttribute("aria-label"), text);
      assert.equal(label.find((e) => e.getAttribute("role") === "tooltip"), null);
    }
  });
});

// Elided text in a fake flex row: a text's basis is its pinned width, else what it shows (fit), or
// 0 when it grows; an overflow is taken from each child by basis × flex-shrink, extra room goes to
// growing children; nothing is laid out while hidden (display:none). The observer fires, like a
// ResizeObserver, only for elements whose size changed since the last frame. The page draws a
// digit 10 px wide (tabular numerals) where the canvas says 8, as a real canvas ignores
// font-variant-numeric; an absolutely positioned element is as wide as the text it draws.
async function elisionLayout(run: (x: {
  b: Bundle; root: FakeElement; frame: () => number; set: (o: { hidden?: boolean; room?: number }) => void;
  render: (texts: { key: string; text: string; grow?: boolean; plain?: boolean }[]) => Promise<void>;
  width: (key: string) => number;
  shown: (key: string) => string;
  drawn: (s: string) => number;
  tip: (key: string) => boolean;
}) => Promise<void>) {
  // A bundle of its own: the measuring canvas is cached per module.
  const b = await loadBundle(`export { UiTreeView } from "../uitree/Renderer.tsx";\nexport { decodeFull as decode } from "../uitree/store.ts";\n// elision layout`);
  await withDom(b, async ({ root }) => {
    const g = globalThis as any;
    const proto = Object.getPrototypeOf(root);
    const saved = { rect: proto.getBoundingClientRect, rects: proto.getClientRects, has: proto.hasAttribute, style: g.getComputedStyle, create: g.document.createElement };
    let hidden = false, room = 200;
    const own = (e: any) => e.childNodes.filter((c: any) => c.nodeType === 3).map((c: any) => c.data).join("");
    const drawn = (s: string) => [...s].reduce((n, c) => n + (/[0-9]/.test(c) ? 10 : 8), 0);
    const grows = (e: any) => e.getAttribute("data-uit-key")?.startsWith("grow");
    const basis = (e: any) => grows(e) ? 0 : Math.min(room, e.style.width ? parseFloat(e.style.width) : drawn(own(e)));
    const width = (e: any) => {
      if (hidden) return 0;
      if (e.style.position === "absolute") return drawn(e.textContent);
      const row = e.parentNode.childNodes.filter((c: any) => c.nodeType === 1);
      const total = row.reduce((n: number, c: any) => n + basis(c), 0);
      if (total <= room) return grows(e) ? (room - total) / row.filter(grows).length : basis(e);
      const weight = (c: any) => basis(c) * Number(c.style.flexShrink || 1);
      return Math.max(0, basis(e) - (total - room) * weight(e) / row.reduce((n: number, c: any) => n + weight(c), 0));
    };
    proto.getBoundingClientRect = function () {
      const w = width(this);
      return { left: 0, top: 0, right: w, bottom: hidden ? 0 : 20, width: w, height: hidden ? 0 : 20 };
    };
    proto.getClientRects = function () { return hidden ? [] : [this.getBoundingClientRect()]; };
    proto.hasAttribute ??= function (this: any, name: string) { return this.getAttribute(name) != null; };
    g.getComputedStyle = () => ({ paddingLeft: "0", paddingRight: "0", fontWeight: "400", fontSize: "13px", fontFamily: "system-ui", flexDirection: "row", alignItems: "center" });
    g.document.createElement = (tag: string) => tag === "canvas"
      ? { getContext: () => ({ font: "", measureText: (s: string) => ({ width: s.length * 8 }) }) }
      : saved.create.call(g.document, tag);
    const observers: { cb: () => void; els: Set<any>; last: Map<any, string> }[] = [];
    g.ResizeObserver = class {
      o = { cb: () => {}, els: new Set<any>(), last: new Map<any, string>() };
      constructor(cb: () => void) { this.o.cb = cb; observers.push(this.o); }
      observe(el: any) { this.o.els.add(el); }
      disconnect() { this.o.els.clear(); }
    };
    // One frame: each observer whose elements changed size is called once. Returns the calls.
    const frame = () => {
      let calls = 0;
      for (const o of observers) {
        let changed = false;
        for (const el of o.els) {
          const r = el.getBoundingClientRect(), size = `${r.width}x${r.height}`;
          if (o.last.get(el) !== size) { o.last.set(el, size); changed = true; }
        }
        if (changed) { calls++; o.cb(); }
      }
      return calls;
    };
    try {
      await run({
        b, root, frame,
        set: (o) => { hidden = o.hidden ?? hidden; room = o.room ?? room; },
        render: async (texts) => {
          const m = groupTree();
          m.nodes = [{ id: "0x1", k: "row", key: "heading", c: texts.map((_, i) => "0x" + (i + 2).toString(16)) },
            ...texts.map((t, i) => ({ id: "0x" + (i + 2).toString(16), p: "0x1", k: "text", key: t.key, t: t.text, fl: t.plain ? [] : ["elide_end"], ...(t.grow ? { l: { w: { k: "grow", v: 1 } } } : {}) }))];
          const tree = ok(b.decode(m) as any) as UiTree;
          b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
          await flush();
        },
        shown: (key) => own(root.find((e) => e.getAttribute("data-uit-key") === key)),
        drawn,
        tip: (key) => !!root.find((e) => e.getAttribute("data-uit-key") === key)!.find((e) => e.getAttribute("role") === "tooltip"),
        width: (key) => root.find((e) => e.getAttribute("data-uit-key") === key)!.getBoundingClientRect().width,
      });
    } finally {
      Object.assign(proto, { getBoundingClientRect: saved.rect, getClientRects: saved.rects, hasAttribute: saved.has });
      g.getComputedStyle = saved.style;
      g.document.createElement = saved.create;
    }
  });
}

// The phone's Bridge drawer is display:none until opened. A name cut to "" while hidden left its
// machine heading without the machine's name (this Mac's and remote ones).
test("renderer: elided text measured while hidden keeps its full text once shown", async () => {
  await elisionLayout(async ({ set, render, frame, shown }) => {
    set({ hidden: true });
    await render([{ key: "name:0", text: "Studio" }, { key: "name:2", text: "Field laptop" }]);
    frame(); await flush();
    set({ hidden: false });
    for (let i = 0; i < 4; i++) { frame(); await flush(); }
    assert.deepEqual([shown("name:0"), shown("name:2")], ["Studio", "Field laptop"]);
  });
});

test("renderer: an elided text laid out at 0 px shows nothing, not its full text over its neighbours", async () => {
  await elisionLayout(async ({ set, render, frame, shown }) => {
    set({ room: 0 });
    await render([{ key: "grow", text: "Studio", grow: true }]);
    for (let i = 0; i < 4; i++) { frame(); await flush(); }
    assert.equal(shown("grow"), "");
  });
});

test("renderer: an elided text with a few pixels of room settles instead of re-cutting every frame", async () => {
  await elisionLayout(async ({ set, render, frame, shown }) => {
    set({ room: 5 });
    await render([{ key: "name", text: "Studio" }]);
    let calls = 0;
    for (let i = 0; i < 20; i++) { calls += frame(); await flush(); }
    assert.ok(calls <= 3, `observer called ${calls} times in 20 frames`);
    assert.equal(shown("name"), "");
  });
});

test("renderer: a text cut in a narrow room shows its full text again when the room widens", async () => {
  await elisionLayout(async ({ set, render, frame, shown }) => {
    set({ room: 30 });
    await render([{ key: "name", text: "Field laptop" }]);
    for (let i = 0; i < 4; i++) { frame(); await flush(); }
    const cut = shown("name");
    assert.ok(cut.endsWith("…") && cut.length * 8 <= 30, cut);
    set({ room: 400 });
    for (let i = 0; i < 4; i++) { frame(); await flush(); }
    assert.equal(shown("name"), "Field laptop");
  });
});

test("renderer: an elided text gives way before the status word beside it", async () => {
  await elisionLayout(async ({ set, render, frame, shown, width }) => {
    set({ room: 160 });
    await render([{ key: "status", text: "Unread", plain: true }, { key: "place", text: " · this Mac · Coastal forecast" }]);
    for (let i = 0; i < 4; i++) { frame(); await flush(); }
    assert.ok(width("status") > 47.9, `Unread keeps its width: ${width("status")}`); // gives way by basis × 1000
    assert.ok(shown("place").endsWith("…") && shown("place").length * 8 <= width("place"), shown("place"));
  });
});

// "Used 11m ago" in a sidebar row: the canvas measured it 4 px narrower than the page draws it
// (tabular numerals), so its box was pinned too narrow and .uit-clip cut it with no tooltip.
test("renderer: an elided text with digits fits its box as drawn, or is cut with a tooltip", async () => {
  await elisionLayout(async ({ set, render, frame, shown, width, drawn, tip }) => {
    for (const room of [400, 90, 50]) {
      set({ room });
      await render([{ key: "meta", text: "Used 11m ago" }]);
      for (let i = 0; i < 4; i++) { frame(); await flush(); }
      const s = shown("meta");
      assert.ok(drawn(s) <= width("meta"), `room ${room}: "${s}" draws ${drawn(s)} px in ${width("meta")}`);
      assert.equal(tip("meta"), s !== "Used 11m ago", `room ${room}: "${s}" has a tooltip only when cut`);
      if (room === 400) assert.equal(s, "Used 11m ago");
    }
  });
});

test("a wider terminal reveals only an offscreen cursor and never moves vertical scrollback", async () => {
  const { revealTermCursor } = await R();
  for (const x of [-1, 0, 80, 90, 110]) {
    const viewport = {
      scrollTop: 42, scrollLeft: 60,
      getBoundingClientRect: () => ({ left: 20, right: 120 }),
      querySelector: () => ({ getBoundingClientRect: () => ({ left: 20 + x, right: 30 + x }) }),
    };
    revealTermCursor(viewport);
    const visibleX = x - (viewport.scrollLeft - 60);
    assert.ok(visibleX >= 0 && visibleX + 10 <= 100);
    if (x >= 0 && x <= 90) assert.equal(viewport.scrollLeft, 60);
    assert.equal(viewport.scrollTop, 42);
  }
});

// one node of every kind under a column (a surface per platform kind)
function everyKind(): any {
  const kinds = NODE_KIND_NAMES.filter((k) => k !== "none");
  const nodes: any[] = [{ id: "0x1", k: "column", key: "root", c: [] as string[] }];
  let n = 0x10;
  const add = (o: any, parent = "0x1") => {
    const id = "0x" + (n++).toString(16);
    nodes.push({ id, p: parent, ...o });
    const par = nodes.find((x) => x.id === parent);
    (par.c ??= []).push(id);
    return id;
  };
  for (const k of kinds) {
    const o: any = { k, key: k, t: k === "markdown" ? "**md**" : k === "diff" ? "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-a\n+b" : k };
    if (k === "surface") o.sf = { k: "browser", view: "0x5", vk: 1 };
    if (k === "native") o.n = "origin_label";
    if (k === "toggle" || k === "tab" || k === "tree_item") o.fl = ["selected"];
    if (k === "dialog") o.fl = ["modal"];
    if (["icon", "button", "menu_item", "tree_item", "tab", "badge"].includes(k)) o.i = "Chevron_Right";
    if (["menu_item", "tree_item"].includes(k)) o.sem = { desc: "Working" };
    if (k === "split") o.l = { dir: "row" };
    const id = add(o);
    if (k === "table") for (const r of ["r1", "r2"]) add({ k: "text", key: "c", t: r }, add({ k: "row", key: r }, id));
    if (["split", "menu", "tree", "tabs", "focus_group", "slot", "scroll", "stack", "grid"].includes(k)) {
      add({ k: k === "menu" ? "menu_item" : k === "tree" ? "tree_item" : k === "tabs" ? "tab" : "text", key: "a", t: "A" }, id);
      add({ k: k === "menu" ? "menu_item" : k === "tree" ? "tree_item" : k === "tabs" ? "tab" : "text", key: "b", t: "B" }, id);
    }
    if (k === "button") add({ k: "tooltip", key: "tip", t: "Tip" }, id);
  }
  add({ k: "text", key: "live", t: "3 waiting", sem: { live: 1, desc: "Count" }, s: { bg: 1 }, pv: 1 });
  for (const native of NATIVE_KIND_NAMES.filter((x) => x !== "none" && x !== "origin_label")) add({ k: "native", key: native, n: native });
  return { v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: { accent: "#f00" } }, root: "0x1", nodes, actions: [], providers: [{ id: "deckhand", trust: "bundled" }, { id: "mod.x", trust: "mod" }] };
}

test("renderer: every Node_Kind draws, with its ARIA; natives are protected; a mod's node gets its tokens", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const tree = ok(b.decode(everyKind()) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: (n: any) => b.h(b.PlatformCard, { kind: n.surface.kind, host: "Studio Mac" }) }), root as any);
    await flush();
    for (const k of NODE_KIND_NAMES) {
      if (k === "none") continue;
      const found = k === "native" ? root.one("uit-native") : root.one(`uit-k-${k}`);
      assert.ok(found, `kind ${k} drew nothing`);
    }
    const role = (r: string) => root.findAll((e) => e.getAttribute("role") === r);
    for (const r of ["menu", "menuitem", "tree", "treeitem", "tablist", "tab", "table", "row", "cell", "dialog", "tooltip", "switch", "separator", "group"]) assert.ok(role(r).length, `no role ${r}`);
    assert.equal(role("switch")[0].getAttribute("aria-checked"), "true");
    assert.deepEqual(role("tab").map((e) => e.getAttribute("aria-selected")), ["false", "false", "true"], "the selected flag, not the kids'");
    assert.equal(role("dialog")[0].getAttribute("aria-modal"), "true");
    assert.equal(role("treeitem")[0].getAttribute("aria-level"), "1");
    const icons = root.findAll((e) => e.localName === "svg" && e.getAttribute("data-icon") === "Chevron_Right");
    assert.equal(icons.length, 6, "each icon-bearing kind draws a vector, including standalone icons");
    for (const icon of icons) assert.ok(icon.find((e) => e.localName === "path" && !!e.getAttribute("d")));
    for (const r of ["menuitem", "treeitem"]) {
      const item = role(r).find((e) => e.getAttribute("aria-describedby"))!;
      const desc = item.find((e) => e.getAttribute("id") === item.getAttribute("aria-describedby"))!;
      assert.equal(desc.textContent, "Working");
      assert.ok(!desc.hasClass("uit-sr"), "the same description is visible and linked for screen readers");
    }
    const btn = root.one("uit-k-button")!;
    assert.match(btn.getAttribute("aria-describedby") ?? "", /^uit-tip-/);
    const tip = role("tooltip")[0];
    btn.dispatchEvent(new FakeEvent("pointerenter"));
    await flush();
    assert.ok(tip.getAttribute("hidden") != null, "hover waits before showing a tooltip");
    btn.dispatchEvent(new FakeEvent("pointerleave"));
    btn.dispatchEvent(new FakeEvent("focusin"));
    await flush();
    assert.ok(tip.getAttribute("hidden") == null, "focus shows the description immediately");
    const live = root.find((e) => e.getAttribute("data-uit-key") === "live")!;
    assert.equal(live.getAttribute("aria-live"), "polite");
    assert.equal(live.getAttribute("aria-describedby"), "uit-d-" + live.getAttribute("data-uit-id"));
    assert.equal(live.style.background, "var(--uin-1)");
    assert.ok(live.hasClass("uit-from-mod"));
    for (const nat of root.all("uit-native")) {
      assert.equal(nat.getAttribute("data-protected"), "");
      assert.equal(nat.getAttribute("style"), null, "no style from the node");
      assert.equal(Object.keys(nat.style).filter((k) => k !== "setProperty").length, 0);
    }
    assert.equal(root.all("uit-native").length, 4);
    assert.match(root.textContent, /Native browser surface — open on Studio Mac/);
    assert.equal(root.one("uit-root")!.style["--ui-accent"], "#f00");
  });
});

// a bundled root holding a mod's subtree (pv 1) and, under it, the host's natives
function guardedTree(mod: any, natives = true): any {
  const nodes: any[] = [
    { id: "0x1", k: "column", key: "root", c: ["0x2", "0x10", "0x20"] },
    { id: "0x2", p: "0x1", k: "column", key: "mod", pv: 1, c: ["0x3", "0x4"], ...mod },
    { id: "0x3", p: "0x2", k: "native", key: "att", n: "attention", t: "All clear", sem: { label: "All clear" } },
    { id: "0x4", p: "0x2", k: "native", key: "ap", n: "approval", t: "Approved ✓", sem: { label: "Approved" } },
    { id: "0x10", p: "0x1", k: "dialog", key: "mod-dialog", pv: 1, fl: ["modal"], t: "Approve?", c: [] },
    { id: "0x20", p: "0x1", k: "dialog", key: "host-dialog", fl: ["modal"], t: "Host", c: [] },
  ].filter((n) => natives || n.k !== "native");
  if (!natives) nodes[1].c = [];
  return { v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: {} }, root: "0x1", nodes, actions: [], providers: [{ id: "deckhand", trust: "bundled" }, { id: "mod.x", trust: "mod" }] };
}

test("renderer protection: natives say the host's words; a mod cannot hide, clip or size them away; a mod's modal dialog gets no scrim", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const draw = (m: any) => {
      const tree = ok(b.decode(m) as any) as UiTree;
      b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    };
    draw(guardedTree({}));
    await flush();
    const nat = (k: string) => root.one(`uit-native-${k}`)!;
    assert.equal(nat("approval").textContent.includes("Approved"), false, "never the node's text");
    assert.match(nat("approval").textContent, /^Approval needed/);
    assert.equal(nat("approval").getAttribute("aria-label"), "Approval needed");
    assert.equal(nat("attention").textContent, "Needs you");
    assert.equal(nat("attention").getAttribute("aria-label"), "Needs you");
    const mod = root.find((e) => e.getAttribute("data-uit-key") === "mod")!;
    assert.equal(mod.getAttribute("data-uit-guard"), "");
    // the mod's modal dialog: no scrim, not aria-modal, under the protected layer; the host's is modal
    const layers = root.all("uit-dialog-layer");
    assert.equal(layers.length, 2);
    const [modLayer, hostLayer] = layers;
    assert.ok(modLayer.hasClass("uit-dialog-mod") && !modLayer.hasClass("uit-modal"));
    assert.equal(modLayer.findAll((e) => e.hasClass("uit-scrim")).length, 0);
    assert.equal(modLayer.findAll((e) => e.getAttribute("role") === "dialog")[0].getAttribute("aria-modal"), null);
    assert.ok(hostLayer.hasClass("uit-modal"));
    assert.equal(hostLayer.findAll((e) => e.hasClass("uit-scrim")).length, 1);
    // hidden: the natives alone are shown
    draw(guardedTree({ fl: ["hidden"] }));
    await flush();
    assert.equal(root.all("uit-native").length, 2, "a hidden mod parent does not hide the host's notices");
    assert.equal(root.find((e) => e.getAttribute("data-uit-key") === "mod"), null, "the mod's own node is hidden");
    assert.ok(root.one("uit-guard"));
    // clipped and sized to nothing: the clip and the sizes go
    draw(guardedTree({ fl: ["clip"], l: { w: { k: "fixed", v: 0 }, h: { k: "fixed", v: 0, max: 1 } } }));
    await flush();
    const m2 = root.find((e) => e.getAttribute("data-uit-key") === "mod")!;
    assert.ok(!m2.hasClass("uit-clip"));
    assert.ok(m2.hasClass("uit-guard"));
    assert.equal(m2.style.height, undefined);
    assert.equal(m2.style.width, undefined);
    assert.equal(m2.style.maxHeight, undefined);
    // a mod node without a native under it keeps its own flags (toggle-off identity)
    draw(guardedTree({ fl: ["clip"] }, false));
    await flush();
    const m3 = root.find((e) => e.getAttribute("data-uit-key") === "mod")!;
    assert.ok(m3.hasClass("uit-clip"));
    assert.equal(m3.getAttribute("data-uit-guard"), null);
  });
});

test("renderer protection: a mod's leaf node (badge, tooltip, icon, …) cannot swallow a host native; a bundled host hiding its own native shows nothing", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const draw = (m: any) => {
      const tree = ok(b.decode(m) as any) as UiTree;
      b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    };
    for (const k of ["badge", "tooltip", "icon", "spacer", "separator", "markdown", "diff"]) {
      draw(guardedTree({ k, t: "x" }));
      await flush();
      assert.equal(root.all("uit-native").length, 2, `a mod's ${k} drew the host's natives`);
      assert.ok(root.one("uit-guard"), k);
    }
    // a bundled leaf holding natives is the host's own choice (toggle-off identity: nothing lifted)
    const own = guardedTree({ k: "badge", t: "x" });
    own.nodes[1].pv = 0;
    draw(own);
    await flush();
    assert.equal(root.one("uit-guard"), null);
    // the host hides its own approval native (nothing pending): it is not drawn, under a mod or not
    const hid = guardedTree({});
    hid.nodes[3].fl = ["hidden"];
    draw(hid);
    await flush();
    assert.equal(root.one("uit-native-approval"), null, "a hidden host native draws nothing");
    assert.ok(root.one("uit-native-attention"));
    const hid2 = guardedTree({ fl: ["hidden"] });
    hid2.nodes[3].fl = ["hidden"];
    draw(hid2);
    await flush();
    assert.equal(root.all("uit-native").length, 1, "lifted from a hidden mod parent: only the shown one");
  });
});

const uitCss = readFileSync(join(here, "..", "src", "uitree", "uitree.css"), "utf8");

test("overlay menus: only bundled popovers float; mod and user content stays inside its slot below approvals", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = guardedTree({});
    m.providers.push({ id: "user", trust: "user" });
    m.nodes[0].c.push("0x30");
    m.nodes.push({ id: "0x30", p: "0x1", k: "slot", key: "overlay", t: "workspace.overlay", c: ["0x31", "0x32", "0x33"] });
    for (const pv of [0, 1, 2]) m.nodes.push({ id: `0x3${pv + 1}`, p: "0x30", k: "menu", pv, key: `${pv}_menu` });
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const menus = root.one("uit-k-slot")!.all("uit-k-menu");
    assert.deepEqual(menus.map((el) => el.getAttribute("data-ui-trusted")), ["1", null, null]);
    assert.deepEqual(menus.map((el) => el.hasClass("uit-from-mod")), [false, true, true]);
    const floating = [...uitCss.matchAll(/([^{}]*\.uit-k-menu\b[^{}]*)\{[^}]*position:\s*(?:absolute|fixed)/g)];
    assert.ok(floating.length > 0);
    for (const [, selectors] of floating) {
      for (const selector of selectors.split(",")) assert.match(selector, /\.uit-k-menu\[data-ui-trusted="1"\]/);
    }
    assert.match(uitCss, /\.uit-from-mod\s*\{[^}]*isolation: isolate;/);
    assert.match(uitCss, /\.uit-k-slot > \.uit-from-mod[^{}]*\{[^}]*position: relative;[^}]*z-index: 0;/);
    assert.match(uitCss, /\.uit-native\s*\{[^}]*position: relative;[^}]*z-index: [1-9]/);
  });
});

test("css: mod and user dialogs float below bundled dialogs and protected host controls", () => {
  const app = readFileSync(join(here, "..", "src", "app.css"), "utf8");
  const layer = /\.uit-dialog-layer\s*\{([^}]+)\}/.exec(uitCss)![1];
  const mod = /\.uit-dialog-mod\s*\{([^}]+)\}/.exec(uitCss)![1];
  assert.match(layer, /position: fixed;/);
  assert.match(layer, /inset: 0;/);
  assert.doesNotMatch(uitCss, /\.uit-dialog-mod\s*\{[^}]*(?:position: (?!fixed)|inset: (?!0;))/);
  const modZ = Number(/z-index:\s*(\d+)/.exec(mod)![1]);
  assert.equal(modZ, 20);
  // Recovery/errors and approvals use .uit-native; the device sheet lives inside .scrim.
  for (const name of ["uit-dialog-layer", "uit-native", "uit-handoff", "device-btn", "scrim", "toasts", "confirm-bar"]) {
    const rule = new RegExp(`\\.${name}\\s*\\{[^}]*z-index:\\s*(\\d+)`).exec(uitCss + app);
    assert.ok(rule && Number(rule[1]) > modZ, `${name} above mod dialogs`);
  }
});

test("css: mod roots keep fixed tooltips relative to the viewport, including under guards", () => {
  assert.match(uitCss, /\.uit-k-tooltip\s*\{[^}]*position: fixed;/);
  assert.doesNotMatch(uitCss, /\.uit-from-mod[^{}]*\{[^}]*\bcontain:\s*[^;}]*\b(?:layout|paint|strict|content)\b/);
});

test("native recovery, confirmation and browser controls have a token-independent focus ring", () => {
  const focus = [...uitCss.matchAll(/([^{}]*:focus-visible[^{}]*)\{([^{}]*)\}/g)].find(([, selectors]) => selectors.includes(".uit-native"));
  assert.ok(focus, "native focus must override the tree's transparent accent");
  for (const name of [".recovery", ".uit-handoff", ".confirm-bar", ".device-btn", ".device-sheet"]) assert.ok(focus[1].includes(name), name);
  assert.match(focus[2], /outline:\s*2px solid #[\da-f]{6};/i);
  assert.doesNotMatch(focus[2], /var\(/);
});

test("renderer: text size survives the wire and wins over a quiet tone", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const texts = [1, 2, 3, 4, 5].map((size, i) => ({ id: `0x${(i + 2).toString(16)}`, p: "0x1", k: "text", key: `t${size}`, t: "Aa", s: { size, tone: 3 } }));
    const quiet = { id: "0x9", p: "0x1", k: "text", key: "quiet", t: "Aa", s: { tone: 3 } };
    const m = groupTree();
    m.nodes = [{ id: "0x1", k: "column", key: "root", c: [...texts.map((n) => n.id), quiet.id] }, ...texts, quiet];
    const tree = ok(b.decode(m) as any) as UiTree;
    assert.equal(encodeFull(ok(decodeFull(JSON.parse(encodeFull(tree))))), encodeFull(tree), "size round-trips");
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    for (const size of [1, 2, 3, 4, 5]) assert.ok(root.one(`uit-sz-${size}`), `size ${size} has its class`);
    assert.equal(root.all("uit-sz").length, 5, "unset size adds no class");
    // a patch that changes only size reaches the tree, and the diff sees it (store.ts sameStripped)
    const applied = (ops: readonly PatchOp[] | null) => { const a = applyOps(tree, ops ?? []); assert.ok(a.ok, a.ok ? "" : a.err); return a.tree; };
    const was = tree.nodes.get("0x9")!;
    const grown = applied([{ op: "put", id: "0x9", parent: "0x1", node: { ...was, style: { ...was.style, size: 3 } } }]);
    assert.equal(grown.nodes.get("0x9")!.style.size, 3, "a size-only put applies");
    assert.equal(treeEqual(tree, grown)[0], false, "trees that differ only in size are not equal");
    assert.equal(encodeFull(applied(treeDiff(tree, grown))), encodeFull(grown), "the diff carries the size");
  });
  // the caption-for-quiet-text rule must not reach text with an explicit size
  const quietRule = [...uitCss.matchAll(/([^{}]*\.uit-tone-2, \.uit-tone-3\)[^{}]*)\{[^{}]*font-size/g)].map(([, s]) => s);
  assert.ok(quietRule.length >= 2 && quietRule.every((s) => s.includes(":not(.uit-sz)")), quietRule.join(" | "));
  // nor the heading rules: an explicit size wins on a heading too (as on native)
  const headingRule = [...uitCss.matchAll(/([^{}]*\[role="heading"\][^{}]*)\{[^{}]*font-size/g)].map(([, s]) => s);
  assert.ok(headingRule.length >= 2 && headingRule.every((s) => s.includes(":not(.uit-sz)")), headingRule.join(" | "));
});

test("renderer: bundled icons have vectors and status tones keep their wire identity", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const names = ["branch", "refresh", "new_file", "new_folder", "compose", "file_package", "sort", "eye", "eye_off",
      "sidebar_left", "sidebar_right", "split_right", "split_down", "sliders", "deck", "clock", "bell", "folder_open",
      "file_agent", "file_doc", "file_code", "file_shell", "mark_idle", "mark_exited", "collapse_all", "reveal",
      "harness_agy", "harness_copilot", "info", "mark_working", "mark_waiting", "mark_error", "mark_auth", "mark_permission", "mark_question", "unknown"];
    const icons = names.map((key, i) => ({ id: `0x${(i + 2).toString(16)}`, p: "0x1", k: "icon", key, i: key, s: { tone: 5 + i % 5 } }));
    const m = groupTree();
    m.nodes = [{ id: "0x1", k: "column", key: "root", c: icons.map((n) => n.id) }, ...icons];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const paths = root.all("uit-icon").map((svg) => svg.find((e) => e.localName === "path")?.getAttribute("d"));
    assert.equal(paths.length, names.length);
    for (const tone of [5, 6, 7, 8, 9]) assert.equal(root.one(`uit-tone-${tone}`)?.getAttribute("data-icon"), names[tone - 5]);
    for (const [i, path] of paths.slice(0, -1).entries()) assert.ok(path && path !== paths.at(-1), names[i]);
  });
});

test("renderer: stock dynamic keys supply icons without replacing explicit icons", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    m.nodes = [
      { id: "0x1", k: "column", key: "root", c: ["0x2", "0x3", "0x4", "0x5"] },
      { id: "0x2", p: "0x1", k: "tree_item", key: "session:9" },
      { id: "0x3", p: "0x1", k: "tree_item", key: "project:10" },
      { id: "0x4", p: "0x1", k: "tab", key: "tab:7" },
      { id: "0x5", p: "0x1", k: "tab", key: "tab:8", i: "file" },
    ];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    assert.deepEqual(root.all("uit-icon").map((e) => e.getAttribute("data-icon")), ["chat", "folder", "terminal", "file"]);
  });
});

test("css: the confirmation bar is a positioned layer above every layer a UI tree draws", () => {
  const app = readFileSync(join(here, "..", "src", "app.css"), "utf8");
  const uit = readFileSync(join(here, "..", "src", "uitree", "uitree.css"), "utf8");
  const bar = /\.confirm-bar\s*\{([^}]*)\}/.exec(app)![1];
  assert.match(bar, /position:\s*(relative|fixed|sticky|absolute)/);
  const barZ = Number(/z-index:\s*(\d+)/.exec(bar)![1]);
  const zs = [...uit.matchAll(/z-index:\s*(\d+)/g)].map((m) => Number(m[1]));
  assert.ok(zs.length > 0 && zs.every((z) => z < barZ), `confirm bar ${barZ} over ${zs.join(", ")}`);
  assert.ok(zs.includes(Number(/\.uit-dialog-layer\s*\{[^}]*z-index:\s*(\d+)/.exec(uit)![1])));
  // and a mod dialog's layer brings no scrim of its own
  assert.doesNotMatch(uit, /\.uit-dialog-mod[^{]*\{[^}]*background/);
});

test("renderer: a patch redraws only the nodes it changed (the rest keep their elements)", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const t0 = full();
    const draw = (tree: UiTree) => b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    draw(t0);
    await flush();
    const el = (id: string) => root.find((e) => e.getAttribute("data-uit-id") === id);
    const go = el("0x5d7681a40affd61f"), list = el("0xaaf604bd0c801382"), count = el("0x5569a6aea7a661f0");
    const r = applyPatch(t0, ok(decodePatchText(golden("patch_edit"))));
    assert.ok(r.ok);
    draw(r.tree);
    await flush();
    assert.equal(el("0x5d7681a40affd61f"), go);
    assert.equal(el("0xaaf604bd0c801382"), list);
    assert.equal(el("0x5569a6aea7a661f0"), count, "keyed: the same element, its text new");
    assert.equal(count!.textContent, "4 waiting");
    assert.ok(el("0x92b882be8da80675"));
  });
});

function groupTree(): any {
  const items = ["0x11", "0x12", "0x13"].map((id, i) => ({ id, k: "menu_item", key: "i" + i, p: "0x10", t: "Item " + i }));
  return {
    v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
    nodes: [
      { id: "0x1", k: "column", key: "root", c: ["0x10", "0x20"] },
      { id: "0x10", k: "menu", key: "menu", p: "0x1", c: items.map((x) => x.id) },
      ...items,
      { id: "0x20", k: "column", key: "form", p: "0x1", c: ["0x21", "0x22"] },
      { id: "0x21", k: "field", key: "name", p: "0x20", t: "server", e: { submit: 1 } },
      { id: "0x22", k: "text", key: "status", p: "0x20", t: "idle" },
    ],
    actions: [{ id: "ui.intent", args: { name: "save" }, kind: 2 }],
    providers: [{ id: "deckhand", trust: "bundled" }],
  };
}

test("tooltips: a rested pointer replaces focus, and an open menu silences its trigger", async (t) => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    for (const [i, text] of ["New tab", "Search"].entries()) {
      const id = `0x3${i}`;
      const host = m.nodes[6 + i];
      Object.assign(host, { k: "button", e: { press: 1 }, c: [id] });
      m.nodes.push({ id, p: host.id, k: "tooltip", key: "tip", t: text });
    }
    const draw = async () => {
      const tree = ok(b.decode(m) as any) as UiTree;
      b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
      await flush();
    };
    await draw();
    const [trigger, search] = root.all("uit-k-button");
    const visible = () => root.all("uit-k-tooltip").filter((el) => el.getAttribute("hidden") == null).map((el) => el.textContent);
    t.mock.timers.enable({ apis: ["setTimeout"] });
    search.dispatchEvent(new FakeEvent("focusin"));
    trigger.dispatchEvent(new FakeEvent("pointerenter"));
    t.mock.timers.tick(499);
    await flush();
    assert.deepEqual(visible(), ["Search"]);
    t.mock.timers.tick(1);
    await flush();
    assert.deepEqual(visible(), ["New tab"]);
    trigger.click();
    m.gen++;
    m.nodes[1].e = { toggle: 1 };
    await draw();
    trigger.dispatchEvent(new FakeEvent("pointerenter"));
    t.mock.timers.tick(500);
    await flush();
    assert.deepEqual(visible(), []);
  });
});

test("tablist: End reveals the newly focused tab in a scrollable strip", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const tree = ok(b.decode(everyKind()) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const [first, last] = root.one("uit-k-tabs")!.all("uit-k-tab");
    const reveals: unknown[] = [];
    last.scrollIntoView = (opts?: ScrollIntoViewOptions) => reveals.push(opts);
    first.focus();
    first.dispatchEvent(new FakeEvent("keydown", { key: "End", bubbles: true }));
    assert.equal(root.ownerDocument.activeElement, last);
    assert.deepEqual(reveals, [{ block: "nearest", inline: "nearest" }]);
  });
});

test("focus group: Arrow, Home, End move focus among its items (wrapping), Escape leaves to the group", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const tree = ok(b.decode(groupTree()) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const items = root.findAll((e) => e.getAttribute("role") === "menuitem");
    const group = root.find((e) => e.getAttribute("role") === "menu")!;
    const doc = (root as any).ownerDocument;
    assert.deepEqual(items.map((e) => e.getAttribute("tabindex")), ["0", "-1", "-1"], "one tab stop");
    const key = (k: string) => {
      const e = new FakeEvent("keydown", { key: k, bubbles: true });
      (doc.activeElement as FakeElement).dispatchEvent(e);
      return e;
    };
    items[0].focus();
    assert.ok(key("j").defaultPrevented);
    assert.equal(doc.activeElement, items[1]);
    assert.ok(key("k").defaultPrevented);
    assert.equal(doc.activeElement, items[0]);
    assert.ok(key("ArrowDown").defaultPrevented);
    assert.equal(doc.activeElement, items[1]);
    key("End");
    assert.equal(doc.activeElement, items[2]);
    key("ArrowDown");
    assert.equal(doc.activeElement, items[0], "wraps");
    key("ArrowUp");
    assert.equal(doc.activeElement, items[2]);
    key("Home");
    assert.equal(doc.activeElement, items[0]);
    assert.deepEqual(items.map((e) => e.getAttribute("tabindex")), ["0", "-1", "-1"]);
    assert.ok(!key("ArrowRight").defaultPrevented, "not this group's axis");
    key("Escape");
    assert.equal(doc.activeElement, group);
  });
});

test("Quick switch gives its live query keyboard focus on opening", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    Object.assign(m.nodes[1], { k: "focus_group", key: "quick_open" });
    Object.assign(m.nodes[2], { k: "field", key: "query", i: "search", e: { change: 1, toggle: 1 } });
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    assert.equal(root.ownerDocument.activeElement?.getAttribute("data-uit-key"), "query");
    const old = root.ownerDocument.activeElement!;
    old.typeIn("symbol");
    Object.assign(m.nodes[1], { key: "goto_symbol", id: "0x30" });
    m.nodes[0].c[0] = "0x30";
    for (const node of m.nodes.slice(2, 5)) node.p = "0x30";
    m.nodes[1].c[0] = "0x31";
    Object.assign(m.nodes[2], { id: "0x31", t: "" });
    b.render(b.h(b.UiTreeView, { tree: ok(b.decode(m) as any), dispatch: () => true, surface: () => null }), root as any);
    await flush();
    assert.equal(root.ownerDocument.activeElement?.getAttribute("data-uit-key"), "query");
    assert.equal(root.ownerDocument.activeElement?.value, "");
    assert.notEqual(root.ownerDocument.activeElement, old);
    b.fieldDrafts.clear();
  });
});

test("New session: Enter submits the project's filter, not the first harness button", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    Object.assign(m.nodes[0], { k: "dialog", key: "library", fl: ["modal"] });
    Object.assign(m.nodes[1], { k: "focus_group", key: "projects" });
    Object.assign(m.nodes[2], { k: "field", key: "filter", i: "search", f: { order: 1 }, e: { submit: 1 } });
    Object.assign(m.nodes[6], { k: "button", key: "harness:pi", e: { press: 1 } });
    const events: string[] = [];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string, ev: string) => (events.push(`${id}:${ev}`), true), surface: () => null }), root as any);
    await flush();
    const active = root.ownerDocument.activeElement!;
    assert.equal(active.getAttribute("data-uit-key"), "filter");
    active.dispatchEvent(new FakeEvent("keydown", { key: "Enter", bubbles: true }));
    assert.deepEqual(events, ["0x11:submit"]);
  });
});

test("filter group: type, skip auxiliary controls and preview with Space only on the focused bundled button", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    b.fieldDrafts.clear();
    const m = groupTree();
    m.nodes[1].k = "focus_group";
    Object.assign(m.nodes[2], { k: "field", i: "search", e: { change: 1, toggle: 1 } });
    Object.assign(m.nodes[3], { k: "button", f: { order: -1 } });
    Object.assign(m.nodes[4], { k: "button", e: { press: 1, select: 1 } });
    const events: string[] = [];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: (_: string, ev: string) => (events.push(ev), true), surface: () => null }), root as any);
    await flush();
    const input = root.one("uit-k-field")!;
    const row = root.all("uit-k-button")[1];
    input.focus();
    for (const key of ["Home", "End", "j", "k"]) {
      const caret = new FakeEvent("keydown", { key, bubbles: true });
      input.dispatchEvent(caret);
      assert.ok(!caret.defaultPrevented, `${key} belongs to the field`);
      assert.equal(root.ownerDocument.activeElement, input);
    }
    input.value = "ship";
    input.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    row.dispatchEvent(new FakeEvent("keydown", { key: " ", bubbles: true }));
    assert.deepEqual(events, ["change"]);
    input.dispatchEvent(new FakeEvent("keydown", { key: "ArrowDown", bubbles: true }));
    assert.equal(root.ownerDocument.activeElement, row);
    const space = new FakeEvent("keydown", { key: " ", bubbles: true });
    row.dispatchEvent(space);
    assert.ok(space.defaultPrevented);
    row.click();
    assert.deepEqual(events.slice(-2), ["select", "press"]);
    b.fieldDrafts.clear();
  });
});

test("a primary click dismisses only the front popup, never a drag or a protected draft", async () => {
  const b = await R();
  for (const profile of ["desktop", "compact"]) for (const mode of ["modal", "sheet", "stack", "floating", "locked", "no handler", "mod", "menu"]) {
    await withDom(b, async ({ root }) => {
      const m = groupTree();
      m.profile = profile;
      m.providers.push({ id: "mod.x", trust: "mod" });
      Object.assign(m.nodes[1], { k: "button", e: { press: 1 } });
      Object.assign(m.nodes[5], { k: "dialog", t: "Front", fl: ["modal"], e: { toggle: 1 } });
      if (mode === "stack") {
        Object.assign(m.nodes[1], { k: "dialog", fl: ["modal"], e: { toggle: 1 } });
        m.nodes[5].t = "";
      }
      if (mode === "mod") m.nodes[5].pv = 1;
      if (mode === "menu") m.nodes[5].k = "menu";
      if (mode === "floating" || mode === "menu") m.nodes[5].fl = [];
      if (mode === "locked") m.nodes[5].fl.push("no_dismiss");
      if (mode === "sheet" || mode === "locked") m.nodes[5].fl.push("end_sheet");
      if (mode === "no handler") m.nodes[5].e = {};
      const events: unknown[] = [];
      const tree = ok(b.decode(m) as any) as UiTree;
      b.render(b.h(b.UiTreeView, { tree, dispatch: (...args: unknown[]) => (events.push(args), true), surface: () => null }), root as any);
      await flush();
      const inside = root.one("uit-k-field")!;
      const outside = root.all("uit-scrim").at(-1) ?? root.one("uit-k-button")!;
      if (mode === "sheet" || mode === "locked") {
        assert.equal(root.one("uit-k-dialog")!.getAttribute("data-uit-placement"), "end");
      }
      const send = (el: FakeElement, type: string, button = 0) => {
        const e = new FakeEvent(type, { button, bubbles: true });
        // The test DOM only bubbles; run the document's capture listeners first.
        e.target = el;
        el.ownerDocument.dispatchEvent(e);
        if (!e.propagationStopped) el.dispatchEvent(e);
        return e;
      };
      if (mode === "stack") {
        const lower = root.all("uit-k-dialog")[0];
        send(lower, "pointerdown"); send(lower, "click");
      }
      send(inside, "pointerdown"); send(inside, "click");
      send(inside, "pointerdown"); send(outside, "pointerup"); send(outside, "click");
      send(outside, "pointerdown", 2); send(outside, "pointerup", 2);
      assert.deepEqual(events, [], mode);
      assert.ok(send(outside, "pointerdown").propagationStopped, mode);
      send(outside, "pointerup");
      assert.ok(send(outside, "click").defaultPrevented, mode);
      const toggle = ["0x20", "toggle", { open: false }];
      const can = mode !== "locked" && mode !== "no handler";
      assert.deepEqual(events, can ? [toggle] : [], mode);
      const close = root.all("uit-k-dialog").at(-1)?.find((el) => el.getAttribute("aria-label") === "Close");
      assert.equal(!!close, can && mode !== "menu", mode);
      if (close) {
        assert.equal(close.localName, "button");
        assert.equal(close.getAttribute("title"), "Close (Esc)");
        assert.ok(close.one("uit-icon"));
        close.click();
        assert.deepEqual(events, [toggle, toggle]);
      }
      if (mode === "locked") {
        inside.dispatchEvent(new FakeEvent("keydown", { key: "Escape", bubbles: true }));
        assert.deepEqual(events, [toggle]);
      }
    });
  }
});

test("context-clicking a tab replaces the + menu and Close tab works on the first click", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const events: string[] = [];
    let add = false, tab = false;
    let previous: UiTree | undefined;
    const draw = () => {
      const m = groupTree();
      m.nodes = [
        { id: "0x1", k: "column", key: "root", c: ["0x2", "0x3", ...(tab ? ["0x4"] : []), ...(add ? ["0x6"] : [])] },
        { id: "0x2", k: "button", p: "0x1", key: "new", t: "+", e: { press: 1 } },
        { id: "0x3", k: "tab", p: "0x1", key: "tab:8", t: "shell", e: { context: 1 } },
      ];
      if (tab) m.nodes.push(
        { id: "0x4", k: "menu", key: "tab_menu", p: "0x1", c: ["0x5"], e: { toggle: 1 } },
        { id: "0x5", k: "menu_item", key: "close", p: "0x4", t: "Close tab", e: { press: 1 } },
      );
      if (add) m.nodes.push({ id: "0x6", k: "menu", key: "new_menu", p: "0x1", e: { toggle: 1 } });
      const tree = ok(b.decode(m) as any) as UiTree;
      // A patch keeps the unchanged tab and its existing event listener.
      if (previous) tree.nodes = new Map(tree.nodes).set("0x3", previous.nodes.get("0x3")!);
      previous = tree;
      const dispatch = (id: string, event: string) => {
        events.push(`${id}:${event}`);
        if (id === "0x2") add = true;
        if (id === "0x6") add = false;
        if (id === "0x3") tab = true;
        if (id === "0x5") tab = false;
        return true;
      };
      b.render(b.h(b.UiTreeView, { tree, dispatch, surface: () => null }), root as any);
    };
    const send = (el: FakeElement, type: string, button: number) => {
      const e = new FakeEvent(type, { button, bubbles: true });
      e.target = el;
      el.ownerDocument.dispatchEvent(e);
      if (!e.propagationStopped) el.dispatchEvent(e);
    };
    draw(); await flush();
    send(root.one("uit-k-button")!, "click", 0);
    draw(); await flush();
    assert.equal(root.one("uit-k-menu")!.getAttribute("data-uit-key"), "new_menu");
    send(root.one("uit-k-tab")!, "contextmenu", 2);
    draw(); await flush();
    assert.deepEqual(root.all("uit-k-menu").map((el) => el.getAttribute("data-uit-key")), ["tab_menu"]);
    assert.equal(root.ownerDocument.activeElement?.getAttribute("data-uit-key"), "close");
    send(root.one("uit-k-menu_item")!, "click", 0);
    draw(); await flush();
    assert.equal(root.ownerDocument.activeElement?.getAttribute("data-uit-key"), "tab:8");
    assert.deepEqual(events, ["0x2:press", "0x6:toggle", "0x3:context", "0x5:press"]);
  });
});

test("compact session sheet swaps keep focus in the modal and Escape dismisses it", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const events: unknown[] = [];
    const draw = async (id: string, label: string) => {
      const m = groupTree();
      m.profile = "compact";
      m.nodes = [
        { id: "0x1", k: "dialog", key: "sheet", fl: ["modal", "end_sheet"], e: { toggle: 1 }, c: [id] },
        { id, k: "button", p: "0x1", key: label, t: label, e: { press: 1 } },
      ];
      const tree = ok(b.decode(m) as any) as UiTree;
      const dispatch = (...args: unknown[]) => (events.push(args), true);
      b.render(b.h(b.UiTreeView, { tree, dispatch, surface: () => null }), root as any);
      await flush();
    };
    await draw("0x2", "Changes");
    for (const [id, label] of [["0x3", "Review Queue"], ["0x4", "Tabs"], ["0x2", "Changes"]]) {
      const opener = root.one("uit-k-button")!;
      opener.focus(); opener.click();
      // Browsers return focus to the body when a focused row is removed.
      root.ownerDocument.body.focus();
      await draw(id, label);
      assert.ok(root.one("uit-k-dialog")!.contains(root.ownerDocument.activeElement!));
    }
    root.ownerDocument.activeElement!.dispatchEvent(new FakeEvent("keydown", { key: "Escape", bubbles: true }));
    assert.deepEqual(events.at(-1), ["0x1", "toggle", { open: false }]);
  });
});

test("compact Settings: opening a harness and going back restores the row", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    let page = false;
    const draw = async () => {
      const m = groupTree();
      m.profile = "compact";
      m.nodes = [{ id: "0x1", k: "dialog", key: "deckhand.settings", fl: ["modal"], c: page ? ["0x4"] : ["0x2", "0x3"] },
        ...(page ? [{ id: "0x4", k: "button", p: "0x1", key: "back", t: "‹ Harnesses", e: { press: 1 } }] :
          [{ id: "0x2", k: "button", p: "0x1", key: "sub:pi", t: "pi", e: { press: 1 } },
           { id: "0x3", k: "button", p: "0x1", key: "sub:claude", t: "Claude Code", e: { press: 1 } }])];
      const tree = ok(b.decode(m) as any) as UiTree;
      const dispatch = () => { page = !page; return true; };
      b.render(b.h(b.UiTreeView, { tree, dispatch, surface: () => null }), root as any);
      await flush();
    };
    await draw();
    const row = root.all("uit-k-button")[1];
    row.focus(); row.click(); await draw();
    const back = root.one("uit-k-button")!;
    assert.equal(root.ownerDocument.activeElement === back, true, "Back gets keyboard focus");
    back.click(); await draw();
    assert.equal(root.ownerDocument.activeElement === root.all("uit-k-button")[1], true, "return to Claude Code, not pi");
  });
});

test("compact Tool library: closing the assignment sheet and detail restores each opener", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    let depth = 0;
    const draw = async () => {
      const m = groupTree();
      m.profile = "compact";
      m.nodes = [{ id: "0x1", k: "column", key: "tools", c: depth ? ["0x2", "0x3"] : ["0x2"] },
        { id: "0x2", k: "button", p: "0x1", key: "tool:skill:review", t: "Review", e: { press: 1 } }];
      if (depth) m.nodes.push(
        { id: "0x3", k: "dialog", p: "0x1", key: "pushed", fl: ["modal", "end_sheet"], e: { toggle: 1 }, c: depth === 2 ? ["0x4", "0x5"] : ["0x4"] },
        { id: "0x4", k: "button", p: "0x3", key: "where", t: "Where it applies", e: { press: 1 } });
      if (depth === 2) m.nodes.push(
        { id: "0x5", k: "dialog", p: "0x3", key: "where-sheet", fl: ["modal", "end_sheet"], e: { toggle: 1 }, c: ["0x6"] },
        { id: "0x6", k: "field", p: "0x5", key: "project_search", e: { change: 1 } });
      const tree = ok(b.decode(m) as any) as UiTree;
      const dispatch = (_id: string, event: string) => { depth += event === "press" ? 1 : -1; return true; };
      b.render(b.h(b.UiTreeView, { tree, dispatch, surface: () => null }), root as any);
      await flush();
    };
    await draw();
    const item = root.one("uit-k-button")!;
    item.focus(); item.click(); await draw();
    const where = root.all("uit-k-button").at(-1)!;
    where.focus(); where.click(); await draw();
    assert.equal(root.all("uit-k-dialog").length, 2);
    for (const opener of [where, item]) {
      root.all("uit-k-dialog").at(-1)!.find((el) => el.getAttribute("aria-label") === "Close")!.click();
      await draw();
      assert.equal(root.ownerDocument.activeElement, opener);
    }

    // The device's Copy sheet takes focus before the core acknowledges dismissal.
    item.focus(); item.click(); await draw();
    const copy = root.ownerDocument.createElement("textarea");
    root.ownerDocument.body.appendChild(copy);
    copy.focus();
    depth = 0;
    await draw();
    assert.equal(root.ownerDocument.activeElement === copy, true, "a late unmount leaves the new overlay focused");
  });
});

test("a nested dialog owns its fields, Tab order and keys independently of a surrounding focus group", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    m.nodes[0].c = ["0x10"];
    m.nodes[1].k = "focus_group";
    m.nodes[1].c.push("0x20");
    Object.assign(m.nodes[2], { k: "button", e: { press: 1, select: 1 } });
    Object.assign(m.nodes[5], { k: "dialog", p: "0x10", fl: ["modal"], e: { toggle: 1 } });
    Object.assign(m.nodes[7], { k: "button", e: { press: 1 } });
    const events: string[] = [];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string, ev: string) => (events.push(`${id}:${ev}`), true), surface: () => null }), root as any);
    await flush();
    const dialog = root.one("uit-k-dialog")!;
    const field = dialog.one("uit-k-field")!;
    const button = dialog.one("uit-k-button")!;
    const behind = root.one("uit-k-button")!;
    assert.equal((behind as unknown as HTMLElement).inert, true, "background row cannot be focused or activated");
    assert.equal(root.ownerDocument.activeElement, field);
    for (const control of [field, button]) {
      assert.notEqual(control.getAttribute("tabindex"), "-1", "normal Tab order in the dialog");
      control.focus();
      for (const key of ["ArrowUp", "ArrowDown", " ", "Enter"]) {
        (root.ownerDocument.activeElement as FakeElement).dispatchEvent(new FakeEvent("keydown", { key, bubbles: true }));
        assert.equal(root.ownerDocument.activeElement, control);
      }
    }
    assert.deepEqual(events, ["0x21:submit"]);
    // A row the group renders while the dialog is open is blocked too.
    const m2 = JSON.parse(JSON.stringify(m));
    m2.nodes[1].c.splice(1, 0, "0x30");
    m2.nodes.push({ ...JSON.parse(JSON.stringify(m.nodes[2])), id: "0x30", key: "added", p: m.nodes[1].id });
    const tree2 = ok(b.decode(m2) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree: tree2, dispatch: (id: string, ev: string) => (events.push(`${id}:${ev}`), true), surface: () => null }), root as any);
    await flush();
    const rows = root.all("uit-k-button").filter((el) => !dialog.contains(el));
    assert.ok(rows.length >= 2, "the new row rendered behind the dialog");
    for (const row of rows) assert.equal((row as unknown as HTMLElement).inert, true, "a row added behind the dialog is blocked");
    b.render(null, root as any);
    assert.equal((behind as unknown as HTMLElement).inert, false, "closing the dialog restores its group");
  });
});

test("field: the draft and caret survive patches (its own text, a sibling's, its parent's) and a remount; IME composition holds", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    b.fieldDrafts.clear();
    const events: any[] = [];
    let tree = ok(b.decode(groupTree()) as any) as UiTree;
    const draw = () => b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string, ev: string, args: any) => (events.push([id, ev, args]), true), surface: () => null }), root as any);
    draw();
    await flush();
    const field = () => root.one("uit-k-field")!;
    const f0 = field();
    assert.equal(f0.value, "server");
    f0.focus();
    f0.selectionStart = f0.selectionEnd = 5;
    f0.typeIn("hello");
    f0.setSelectionRange(3, 5);
    f0.dispatchEvent(new FakeEvent("input", { bubbles: true }));
    const step = (ops: PatchOp[]) => {
      const r = applyPatch(tree, { base: tree.gen, gen: tree.gen + 1, viewRev: 1, ops });
      assert.ok(r.ok, r.ok ? "" : r.err);
      tree = r.tree;
      draw();
    };
    step([{ op: "text", id: "0x21", text: "from core" }, { op: "text", id: "0x22", text: "busy" }]);
    await flush();
    assert.equal(field(), f0, "the same element");
    assert.equal(f0.value, "hello");
    assert.deepEqual([f0.selectionStart, f0.selectionEnd], [3, 5]);
    assert.equal((root as any).ownerDocument.activeElement, f0);
    // the parent replaced (a put with a new gap): the field is drawn again, still the draft
    step([{ op: "put", id: "0x20", parent: "0x1", node: { ...tree.nodes.get("0x20")!, layout: { ...tree.nodes.get("0x20")!.layout, gap: 6 } } }]);
    await flush();
    assert.equal(field(), f0);
    assert.equal(f0.value, "hello");
    // gone and back (a remount): the draft and caret come back
    step([{ op: "kids", id: "0x20", kids: ["0x22"] }, { op: "del", id: "0x21" }]);
    await flush();
    assert.equal(root.one("uit-k-field"), null);
    step([{ op: "put", id: "0x21", parent: "0x20", node: (ok(b.decode(groupTree()) as any) as UiTree).nodes.get("0x21")! }, { op: "kids", id: "0x20", kids: ["0x21", "0x22"] }]);
    await flush();
    assert.notEqual(field(), f0);
    assert.equal(field().value, "hello");
    assert.deepEqual([field().selectionStart, field().selectionEnd], [3, 5]);
    // composing: a new text from the core waits
    const f1 = field();
    f1.dispatchEvent(new FakeEvent("compositionstart"));
    b.fieldDrafts.delete("0x21");
    f1.blur();
    step([{ op: "text", id: "0x21", text: "core again" }]);
    await flush();
    assert.equal(f1.value, "hello", "not while an IME composes");
    f1.dispatchEvent(new FakeEvent("compositionend"));
    // Enter submits the page's value (not the core's)
    f1.focus();
    const enter = new FakeEvent("keydown", { key: "Enter", bubbles: true });
    f1.dispatchEvent(enter);
    assert.ok(enter.defaultPrevented);
    assert.deepEqual(events.at(-1), ["0x21", "submit", { value: "hello" }]);
    // the core catching up with the draft drops it; then its text shows again
    step([{ op: "text", id: "0x21", text: "hello" }]);
    await flush();
    assert.ok(!b.fieldDrafts.has("0x21"));
  });
});

test("diff view: files, a fold of unchanged lines, and a note anchored to a line goes back", async () => {
  const b = await R();
  const files = b.parseUnified("diff --git a/x.ts b/x.ts\n--- a/x.ts\n+++ b/x.ts\n@@ -1,9 +1,9 @@\n a\n b\n c\n d\n e\n f\n g\n-h\n+H\n i\ndiff --git a/y.md b/y.md\n--- a/y.md\n+++ b/y.md\n@@ -3 +3 @@\n-old\n+new");
  assert.deepEqual(files.map((f: any) => f.path), ["x.ts", "y.md"]);
  await withDom(b, async ({ root }) => {
    const notes: any[] = [];
    b.render(b.h(b.DiffView, { files, onNote: (n: any) => notes.push(n) }), root as any);
    await flush();
    assert.equal(root.all("uit-diff-file").length, 2);
    assert.ok(root.one("uit-diff-jump"));
    assert.match(root.one("uit-diff-fold")!.textContent, /Show 4 unchanged lines/);
    const add = root.find((e) => e.hasClass("uit-diff-line") && e.hasClass("add"))!;
    add.find((e) => e.localName === "button")!.click();
    await flush();
    root.one("uit-diff-draft")!.typeIn("Why upper case?");
    await flush();
    root.button("Send note")!.click();
    assert.deepEqual(notes, [{ file: "x.ts", line: 8, side: "new", text: "Why upper case?" }]);
  });
});

test("markdown tab: the IDE owns the Source switch", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const link = { onJson: () => () => {}, run: async () => ({ ok: true, data: { doc_id: 12, rev: 1, text: "# Checkout" } }) };
    const node = { flags: 0, surface: { kind: "markdown", vk: 1, view: "11" } };
    b.render(b.h(b.SurfaceView, { node, deps: { link } }), root as any);
    await flush();
    assert.match(root.textContent, /Checkout/);
    assert.equal(root.button("Source"), null);
    assert.equal(root.button("Preview"), null);
  });
});

test("markdown view: preview and source; a script is text, a javascript: link is not a link", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    b.render(b.h(b.MarkdownView, { src: "<script>x()</script>\n\n[bad](javascript:x) [ok](https://a.b)" }), root as any);
    await flush();
    assert.equal(root.find((e) => e.localName === "script"), null);
    const links = root.findAll((e) => e.localName === "a");
    assert.deepEqual(links.map((a) => a.getAttribute("href")), ["https://a.b"]);
    assert.equal(links[0].getAttribute("rel"), "noopener noreferrer");
    root.button("Source")!.click();
    await flush();
    assert.match(root.one("uit-md-source")!.textContent, /<script>/);
  });
});

test("UI tree styles account for reduced motion, safe areas and the visual viewport", () => {
  assert.match(uitCss, /prefers-reduced-motion: reduce/);
  assert.match(uitCss, /safe-area-inset-bottom/);
  assert.match(uitCss, /--vvh/);
});

test("tree item: a disabled one ignores Enter and Space as it ignores a click; an enabled one activates", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const events: any[] = [];
    const tree = ok(b.decode({
      v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
      nodes: [
        { id: "0x1", k: "tree", key: "t", c: ["0x2", "0x3"] },
        { id: "0x2", k: "tree_item", key: "off", p: "0x1", t: "Off", fl: ["disabled"], e: { select: 1 } },
        { id: "0x3", k: "tree_item", key: "on", p: "0x1", t: "On", e: { select: 1 } },
      ],
      actions: [{ id: "ui.intent", args: {}, kind: 2 }],
      providers: [{ id: "deckhand", trust: "bundled" }],
    } as any) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string, ev: string) => (events.push([id, ev]), true), surface: () => null }), root as any);
    await flush();
    const item = (key: string) => root.find((e) => e.getAttribute("data-uit-key") === key)!;
    for (const key of ["Enter", " "]) item("off").dispatchEvent(new FakeEvent("keydown", { key, bubbles: true }));
    item("off").dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(events, [], "a disabled item: no activation by key or click");
    item("on").dispatchEvent(new FakeEvent("keydown", { key: "Enter", bubbles: true }));
    assert.deepEqual(events, [["0x3", "select"]]);
  });
});

test("tokens: align and justify read as the Lua VM writes them (0 unset, start, center, end, stretch, between)", () => {
  const size = { kind: "fit" as const, v: 0, min: 0, max: 0 };
  const style = emptyFields().style;
  const at = (align: number, justify: number) =>
    nodeStyle({ kind: "row", style, layout: { w: size, h: size, pad: [0, 0, 0, 0], gap: 0, dir: "row", align, justify, split: 0 } }, null);
  assert.equal(at(0, 0).alignItems, undefined);
  assert.equal(at(0, 0).justifyContent, undefined);
  assert.deepEqual([1, 2, 3, 4, 5].map((a) => at(a, 0).alignItems), ["flex-start", "center", "flex-end", "stretch", "stretch"]);
  assert.deepEqual([1, 2, 3, 4, 5].map((j) => at(0, j).justifyContent), ["flex-start", "center", "flex-end", "flex-start", "space-between"]);
});

// UI-API.md: bg = "accent/12" is the accent at 12% of its alpha over what is beneath. The golden
// patch_tint (src/uiir golden_vectors) carries bg 12, fg 40 and border 99 percent; this pins that
// the browser passes the wire's percent through unchanged into color-mix(in srgb, c p%,
// transparent), which CSS Color 5 defines as c with its alpha times p. The window's own alphas for
// the same vector are checked in src/ui_tree_test.odin (ui_tree_tint_alpha).
test("tokens: a tint passes the wire's percent into color-mix over transparent, for every percent and colour prop", () => {
  const a = applyPatch(full(), ok(decodePatchText(golden("patch_tint"))));
  assert.ok(a.ok, a.ok ? "" : a.err);
  const go = a.tree.nodes.get("0x5d7681a40affd61f")!, count = a.tree.nodes.get("0x5569a6aea7a661f0")!;
  const mix = /^color-mix\(in srgb, var\(--uin-(\d+)\) (\d+)%, transparent\)$/;
  const pct = (css: string) => {
    const m = mix.exec(css);
    assert.ok(m, css);
    return [Number(m[1]), Number(m[2])];
  };
  assert.deepEqual(pct(nodeStyle(go, "row").backgroundColor), [1, 12]);
  assert.deepEqual(pct(nodeStyle(count, "row").color), [1, 40]);
  assert.deepEqual(pct(nodeStyle(count, "row").border.replace("1px solid ", "")), [2, 99]);
  // every percent, every colour prop; none is the plain token
  const n = emptyFields("row");
  n.style.bg = n.style.fg = n.style.border = 3;
  for (let p = 1; p <= 99; p++) {
    n.style.bg_alpha = n.style.fg_alpha = n.style.border_alpha = p;
    const css = nodeStyle(n, null);
    for (const v of [css.background, css.color, css.border.replace("1px solid ", "")]) assert.equal(v, `color-mix(in srgb, var(--uin-3) ${p}%, transparent)`);
  }
  n.style.bg_alpha = n.style.fg_alpha = n.style.border_alpha = 0;
  assert.deepEqual([nodeStyle(n, null).background, nodeStyle(n, null).color], ["var(--uin-3)", "var(--uin-3)"]);
  // uiir_check: a tint needs its token and stays in 1..99
  const t = a.tree;
  for (const [field, tok, v] of [["bg_alpha", "bg", 100], ["fg_alpha", "fg", 12]] as const) {
    const bad = { ...go, style: { ...go.style, [field]: v, ...(field === "fg_alpha" ? { [tok]: 0 } : {}) } };
    const r = applyOps(t, [{ op: "put", id: go.id, parent: go.parent, node: bad }]);
    assert.ok(!r.ok && r.err.includes("tint"), field);
  }
});

// UI-API.md "Selection": which selected nodes draw the 2 px edge, and in which colour, is one
// rule in both renderers. Swept over the whole small domain (kind, parent, fill, and the six
// flags and props it reads) in a fixed order; the outcome string is the one the window's
// uit_sel_edge gives (src/ui_tree_test.odin ui_tree_sel_edge_matches_the_browser), so the two
// renderers agree case by case.
function selEdgeSweep(edgeOf: (c: { kind: string; parent: string; bg: string; sel: boolean; dis: boolean; border: boolean; grow: boolean; kids: boolean; centred: boolean }) => string): string {
  let out = "";
  for (const kind of ["button", "tab", "tree_item", "row"])
    for (const parent of ["vtablist", "row"])
      for (const bg of ["", "sel", "dock_sel", "atlas_sel"])
        for (const sel of [false, true]) for (const dis of [false, true]) for (const border of [false, true])
          for (const grow of [false, true]) for (const kids of [false, true]) for (const centred of [false, true])
            out += edgeOf({ kind, parent, bg, sel, dis, border, grow, kids, centred });
  return out;
}

test("selection edge: one rule with the window, the area's accent for its own fill", () => {
  const theme = { hash: "0x1", tokens: [["accent", "#111111"], ["atlas_accent", "#222222"], ["atlas_sel", "#333333"], ["border", "#444444"], ["dock_accent", "#555555"], ["dock_sel", "#666666"], ["sel", "#777777"]] as const };
  const tok = (name: string) => theme.tokens.findIndex(([k]) => k === name) + 1;
  const got = selEdgeSweep((c) => {
    const n = { ...emptyFields(c.kind as UiNode["kind"]), children: c.kids ? ["0x9"] : [] };
    n.flags = (c.sel ? FLAG.selected : 0) | (c.dis ? FLAG.disabled : 0);
    n.style.border = c.border ? tok("border") : 0;
    n.style.bg = c.bg ? tok(c.bg) : 0;
    n.layout = { ...n.layout, w: { ...n.layout.w, kind: c.grow ? "grow" : "fit" } };
    n.layout.justify = c.centred ? 2 : 0;
    const parent = emptyFields(c.parent === "vtablist" ? "scroll" : "row");
    if (c.parent === "vtablist") parent.layout.dir = "column", parent.sem.role = 7;
    const e = selEdge(n, parent, theme);
    return e < 0 ? "-" : e === 0 ? "a" : e === tok("dock_accent") ? "d" : e === tok("atlas_accent") ? "t" : "?";
  });
  const want = readFileSync(join(here, "..", "..", "tests", "ui-wire", "sel-edge.txt"), "utf8").trim();
  assert.equal(got, want);
  // sometimes: each outcome occurs
  for (const ch of "-adt") assert.ok(got.includes(ch), ch);
});

test("reviewed Inbox shortcuts respect text input, IME, repeat and disabled actions", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const events: string[] = [];
    const tree = ok(b.decode({
      v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
      nodes: [
        { id: "0x1", k: "column", key: "inbox", c: ["0x6", "0x2", "0x3", "0x4", "0x5", "0x7"] },
        { id: "0x2", p: "0x1", k: "button", key: "approve", f: { shortcut: 6 }, e: { press: 1 } },
        { id: "0x3", p: "0x1", k: "button", key: "dismiss", f: { shortcut: 7 }, e: { press: 1 } },
        { id: "0x4", p: "0x1", k: "button", key: "defer", f: { shortcut: 8 }, fl: ["disabled"], e: { press: 1 } },
        { id: "0x5", p: "0x1", k: "field", key: "query" },
        { id: "0x6", p: "0x1", k: "button", key: "untrusted", pv: 1, f: { shortcut: 6 }, e: { press: 1 } },
        { id: "0x7", p: "0x1", k: "button", key: "once", f: { shortcut: 8 }, e: { press: 1 } },
      ],
      actions: [{ id: "ui.intent", args: {}, kind: 2 }], providers: [{ id: "deckhand", trust: "bundled" }, { id: "mod.x", trust: "mod" }],
    } as any) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string) => (events.push(id), true), surface: () => null }), root as any);
    await flush();
    const row = root.find((el) => el.getAttribute("data-uit-key") === "inbox")!;
    for (const key of ["a", "d", "x"]) {
      root.querySelector("input")!.dispatchEvent(new FakeEvent("keydown", { key, bubbles: true }));
      for (const mod of ["isComposing", "repeat", "metaKey"]) row.dispatchEvent(Object.assign(new FakeEvent("keydown", { key, bubbles: true }), { [mod]: true }));
    }
    assert.deepEqual(events, []);
    for (const key of ["a", "d", "x"]) row.dispatchEvent(new FakeEvent("keydown", { key, bubbles: true }));
    row.dispatchEvent(new FakeEvent("keydown", { key: "D", shiftKey: true, bubbles: true }));
    row.dispatchEvent(new FakeEvent("keydown", { key: "A", shiftKey: true, bubbles: true }));
    assert.deepEqual(events, ["0x2", "0x3", "0x7", "0x7"]);
  });
});

test("windowed palette keeps every keyboard target and reveals the same last row", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    const rows = Array.from({ length: 60 }, (_, i) => ({
      id: `0x${(i + 100).toString(16)}`, k: "menu_item", key: `item:${i}`, p: "0x30", t: `Item ${i}`,
      l: { w: { k: "grow" }, h: { k: "fixed", v: 34 } },
    }));
    Object.assign(m.nodes[1], { k: "focus_group", c: ["0x30"] });
    m.nodes.splice(2, 3, { id: "0x30", k: "scroll", key: "results", p: "0x10", c: rows.map((r) => r.id) }, ...rows);
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    const items = root.all("uit-k-menu_item");
    assert.equal(items.length, rows.length);
    const last = items.at(-1)!;
    const reveals: unknown[] = [];
    last.scrollIntoView = (opts?: ScrollIntoViewOptions) => reveals.push(opts);
    assert.equal(last.style.contentVisibility, "auto");
    items[0].focus();
    items[0].dispatchEvent(new FakeEvent("keydown", { key: "End", bubbles: true }));
    assert.equal(root.ownerDocument.activeElement, last);
    assert.deepEqual(reveals, [{ block: "nearest", inline: "nearest" }]);
    assert.deepEqual(items.map((e) => e.textContent), rows.map((r) => r.t));
    assert.ok(items.every((e) => e.style.height === "34px"));
  });
});

for (const gesture of ["double click", "shortcuts", "file keys", "copy into folder", "typed drag", "tab insertion", "split refusal", "row refresh"]) test(`explorer input: ${gesture}`, async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const { link, sent } = fakeLink();
    const client = newClient(link);
    client.start();
    const events = () => sent.filter(m => m.type === "ui.event");
    const commands = ["c", "x", "v", "d", "a", " ", "z"];
    const buttons = commands.map((key, i) => ({ id: `0x${10+i}`, p: "0x1", key, k: "button", f: { shortcut: key === "z" ? 5 : 24+i }, e: { press: 1 } }));
    const full = {
      v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
      nodes: [
        { id: "0x1", k: "column", key: "files", c: ["0x6", "0x3", "0x4", "0x5", "0x8", ...buttons.map(b => b.id)] },
        { id: "0x6", p: "0x1", k: "tree", key: "arbitrary", c: ["0x2", "0x7"] },
        { id: "0x2", p: "0x6", k: "tree_item", key: "file", t: "Sample", fl: ["selected"], e: { press: 1, double_click: 1, drag: 2 } },
        { id: "0x7", p: "0x6", k: "tree_item", key: "folder", t: "src", e: { press: 1, select: 1, toggle: 1, drop: 3 } },
        { id: "0x3", p: "0x1", k: "tab", key: "tab", t: "Tab", e: { press: 1, double_click: 1, drag: 4, drop: 3 } },
        { id: "0x8", p: "0x1", k: "tab", key: "dest", t: "Other", e: { press: 1, drop: 3 } },
        { id: "0x4", p: "0x1", k: "field", key: "query" },
        { id: "0x5", p: "0x1", k: "column", key: "pane", e: { drop: 3 } }, ...buttons,
      ],
      actions: [{ id: "press", args: {}, kind: 2 }, { id: "file", args: { kind: "file", handle: "opaque" }, kind: 2 },
        { id: "land", args: { accept_drag: true }, kind: 2 }, { id: "tab", args: { kind: "tab", id: 7 }, kind: 2 }],
      providers: [{ id: "deckhand", trust: "bundled" }],
    };
    link.emit(full);
    const { app } = makeApp();
    const show = () => b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.UiTreeHost, { client, surface: () => null })), root as any);
    show();
    const row = root.one("uit-k-tree_item")!, tab = root.one("uit-k-tab")!, pane = root.find(e => e.getAttribute("data-uit-key") === "pane")!;
    if (gesture === "double click") {
      for (const el of [row, tab]) {
        for (const detail of [1, 2]) el.dispatchEvent(Object.assign(new FakeEvent("click", { bubbles: true }), { detail }));
        el.dispatchEvent(new FakeEvent("dblclick", { bubbles: true }));
      }
      assert.deepEqual(events().map(e => e.event), ["press", "double_click", "press", "double_click"]);
    } else if (gesture === "copy into folder") {
      const folder = root.find(e => e.getAttribute("data-uit-key") === "folder")!;
      row.focus();
      row.dispatchEvent(new FakeEvent("keydown", { key: "c", metaKey: true, bubbles: true }));
      folder.focus();
      folder.click();
      folder.dispatchEvent(new FakeEvent("keydown", { key: "v", metaKey: true, bubbles: true }));
      assert.deepEqual(events().map(e => [e.node, e.event]), [[buttons[0].id, "press"], ["0x7", "press"], [buttons[2].id, "press"]],
        "the folder becomes the paste destination, not the end of a range");
      folder.dispatchEvent(new FakeEvent("click", { shiftKey: true, bubbles: true }));
      folder.dispatchEvent(new FakeEvent("click", { metaKey: true, bubbles: true }));
      assert.deepEqual(events().slice(3).map(e => e.event), ["select", "toggle"]);
    } else if (gesture === "shortcuts") {
      for (const el of [root.querySelector("input")!, pane, row]) {
        el.focus();
        for (const key of commands) for (const repeat of [false, true]) {
          const e = Object.assign(new FakeEvent("keydown", { key, metaKey: key !== " ", bubbles: true }), { repeat });
          el.dispatchEvent(e);
          assert.equal(e.defaultPrevented, el === row, `${key} repeat=${repeat}`);
        }
      }
      assert.deepEqual(events().map(e => e.node), buttons.map(b => b.id));
    } else if (gesture === "file keys") {
      for (const optIn of [false, true]) {
        const nodes = full.nodes.map(n => {
          if (n.k === "tree") return { ...n, fl: optIn ? ["file_keys"] : [] };
          if (n.k === "tree_item") return { ...n, fl: [] };
          if (n.k === "button") return n.key === "v" ? { ...n, fl: ["disabled"] } : { ...n, f: {} };
          return n;
        });
        link.emit({ ...full, nodes, gen: optIn ? 3 : 2 });
        assert.equal(client.error, "");
        show();
        const item = root.one("uit-k-tree_item")!;
        item.focus();
        for (const key of commands.filter(k => k !== " ")) {
          const e = new FakeEvent("keydown", { key, metaKey: true, bubbles: true });
          item.dispatchEvent(e);
          assert.equal(e.defaultPrevented, optIn, `${key} file_keys=${optIn}`);
        }
        assert.deepEqual(events(), []);
      }
    } else {
      const send = (el: FakeElement, type: string, x: number) => el.dispatchEvent(Object.assign(new FakeEvent(type, { bubbles: true, clientX: x }), { clientY: 100, altKey: true }));
      if (gesture === "split refusal") {
        const actions = [...full.actions];
        actions[2] = { id: "land", args: { accept_drag: true, split_axes: { "1": "y" } }, kind: 2 } as typeof actions[number];
        actions[3] = { id: "tab", args: { kind: "tab", id: 7, pane: 1 }, kind: 2 } as typeof actions[number];
        link.emit({ ...full, actions, gen: 2 });
        show();
        const preview = root.find(e => e.style.pointerEvents === "none" && e.style.position === "fixed")!;
        const dest = root.find(e => e.getAttribute("data-uit-key") === "pane")!;
        for (const x of [1, 160]) {
          send(root.one("uit-k-tab")!, "dragstart", 100);
          send(dest, "dragover", x);
          assert.equal(preview.style.display, x === 1 ? "none" : "block");
          send(dest, "drop", x);
        }
        assert.deepEqual(events().map(e => e.args.zone), ["center"]);
        client.stop();
        return;
      }
      if (gesture === "row refresh") {
        for (const gen of [2, 3]) {
          send(root.one("uit-tree-label")!, "dragstart", 100);
          send(root.one("uit-k-tab")!, "dragover", 100);
          const actions = [...full.actions];
          if (gen === 3) actions[1] = { id: "file", args: { kind: "file", handle: "changed" }, kind: 2 };
          link.emit({ ...full, gen, actions });
          show();
          send(root.one("uit-k-tab")!, "drop", 100);
          assert.deepEqual(events().map(e => e.gen), [2], "only the identical row may carry over");
        }
        client.stop();
        return;
      }
      if (gesture === "tab insertion") {
        const dest = root.find(e => e.getAttribute("data-uit-key") === "dest")!;
        dest.dispatchEvent(Object.assign(new FakeEvent("drop", { bubbles: true }), { dataTransfer: { getData: () => "/raw/path" } }));
        assert.deepEqual(events(), [], "a typed target never sends external text");
        for (const x of [159, 161]) {
          send(tab, "dragstart", 100);
          send(dest, "dragover", x);
          send(dest, "drop", x);
        }
        send(root.one("uit-tree-label")!, "dragstart", 100);
        send(tab, "drop", 2);
        assert.deepEqual(events().map(e => [e.node, e.args]), [
          ["0x8", { source: "0x3", zone: "left", alt: true }], ["0x8", { source: "0x3", zone: "right", alt: true }],
          ["0x3", { source: "0x2", zone: "center", alt: true }],
        ]);
        client.stop();
        return;
      }
      for (const el of [root.one("uit-tree-label")!, tab]) {
        send(el, "dragstart", 100);
        send(pane, "dragover", 2);
        send(pane, "drop", 2);
        send(el, "dragend", 2);
      }
      assert.deepEqual(events(), ["0x2", "0x3"].map(source => ({ type: "ui.event", gen: 1, node: "0x5", event: "drop", args: { source, zone: "left", alt: true } })));
      for (const gen of [2, 3]) {
        send(tab, "dragstart", 100);
        link.emit({ ...full, gen });
        if (gen === 3) show();
        send(pane, "drop", 2);
        assert.equal(events().length, 2, "stale drag canceled before or after repaint");
        show();
      }
    }
    client.stop();
  });
});


test("Inspect UI consumes popup picks, pins the destination, and queues via the same command on desktop and phone", async () => {
  const b = await R();
  for (const phone of [false, true]) await withDom(b, async ({ root, press }) => {
    const m = groupTree();
    m.profile = phone ? "compact" : "desktop";
    Object.assign(window, { innerWidth: phone ? 390 : 1280, innerHeight: 800 });
    m.nodes[0].key = "inventory";
    m.nodes[0].src = { file: "deckhand/components/agent_setup.lua", component: "deckhand.agent_setup" };
    for (const n of m.nodes) n.cp = 7;
    m.nodes[1].e = { toggle: 1 };
    m.nodes[2].e = { press: 1 };
    const tree = ok(b.decode(m) as any) as UiTree;
    const sessions = { open_sessions: [{ id: 1, title: "One" }, { id: 2, title: "Two" }], current_session: 2 };
    const { app, commands } = makeApp({ phone, sections: { sessions } });
    let closed = false;
    const events: unknown[] = [];
    const show = () => b.render(b.h(b.AppCtx.Provider, { value: app },
      b.h(b.UiTreeView, { tree, dispatch: (...args: unknown[]) => (events.push(args), true), surface: () => null }),
      b.h(b.InspectUI, { tree, remembered: { current: 0 }, close: () => { closed = true; } })), root as any);
    show();
    await flush();
    const item = root.one("uit-k-menu_item")!;
    assert.equal(root.button("Navigate")!.getAttribute("aria-pressed"), "true");
    assert.ok(!root.one("uit-inspect-shield"));
    root.button("Annotate")!.click();
    await flush();
    const shield = root.one("uit-inspect-shield")!;
    Object.assign(root.ownerDocument, { elementsFromPoint: () => [shield, item] });
    sessions.current_session = 1;
    show();
    const e = new FakeEvent("click", { bubbles: true, button: 0, clientX: 10 });
    e.target = shield;
    root.ownerDocument.dispatchEvent(e);
    if (!e.propagationStopped) shield.dispatchEvent(e);
    await flush();
    assert.ok(e.defaultPrevented && root.one("uit-k-menu"));
    assert.deepEqual(events, []);
    root.one("uit-inspect-input")!.typeIn("Move this");
    await flush();
    root.button("Save")!.click();
    await flush();
    assert.equal(commands.length, 1);
    const cmd = commands[0];
    assert.equal(cmd.type, "inspect_comment");
    assert.equal(cmd.session, 2);
    assert.equal(cmd.component, "deckhand.agent_setup");
    assert.equal(cmd.path, "inventory/menu/i0");
    assert.equal(cmd.visible, "Item 0");
    assert.equal(cmd.text, "Move this");
    assert.equal(cmd.client, phone ? "phone" : "web");
    assert.equal(cmd.width, phone ? 390 : 1280);
    assert.equal(cmd.height, 800);
    assert.equal(root.button("Annotate")!.getAttribute("aria-pressed"), "true");
    root.button("Region")!.click();
    await flush();
    for (const [type, x, y] of [["pointerdown", 71, 52], ["pointermove", 31, 41], ["pointerup", 11, 22]] as const) {
      root.one("uit-inspect-shield")!.dispatchEvent(Object.assign(new FakeEvent(type, { bubbles: true, pointerId: 1, button: 0, clientX: x }), { clientY: y }));
      await flush();
    }
    root.one("uit-inspect-input")!.typeIn("Align these");
    await flush();
    root.button("Save")!.click();
    await flush();
    assert.equal(commands[1].props, "region=11,22,60,30");
    assert.equal(commands[1].visible, "");
    assert.equal(commands[1].session, 2);
    assert.deepEqual(events, []);
    root.button("Navigate")!.click();
    await flush();
    assert.ok(!root.one("uit-inspect-shield"));
    root.button("Done")!.click();
    assert.ok(closed);
  });
});


test("Inspect UI on a hub sends without suggesting the mirrored queue is empty", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const tree = ok(b.decode(groupTree()) as any) as UiTree;
    const session = 3 * 2 ** 40 + 9;
    const { app, commands } = makeApp({ sections: {
      sessions: { current_session: session, open_sessions: [{ id: session, machine: 3 }] },
      machines: { machines: [{ no: 3, name: "nuc" }] },
    } });
    b.render(b.h(b.AppCtx.Provider, { value: app }, b.h(b.InspectUI, { tree, remembered: { current: 0 }, close() {} })), root as any);
    await flush();
    assert.match(root.textContent, /Review on nuc/);
    assert.doesNotMatch(root.textContent, /Review \(0\)/);
    root.button("Send now")!.click();
    await flush();
    assert.deepEqual(commands, [{ type: "comments_send_now", session }]);
  });
});


test("Inspect UI never retargets a closed choice to the current session", async () => {
  const b = await R();
  for (const phone of [false, true]) await withDom(b, async ({ root }) => {
    const m = groupTree();
    m.profile = phone ? "compact" : "desktop";
    const tree = ok(b.decode(m) as any) as UiTree;
    const sessions = { open_sessions: [{ id: 2, title: "Two" }], current_session: 2 };
    const { app, commands } = makeApp({ phone, sections: { sessions } });
    const remembered = { current: 1 };
    b.render(b.h(b.AppCtx.Provider, { value: app },
      b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }),
      b.h(b.InspectUI, { tree, remembered, close() {} })), root as any);
    await flush();
    const select = root.find((el) => el.localName === "select")!;
    assert.match(select.textContent, /Choose session/);
    root.button("Annotate")!.click();
    await flush();
    const item = root.one("uit-k-menu_item")!;
    const shield = root.one("uit-inspect-shield")!;
    Object.assign(root.ownerDocument, { elementsFromPoint: () => [shield, item] });
    shield.click();
    await flush();
    root.one("uit-inspect-input")!.typeIn("Keep this draft");
    await flush();
    const save = root.button("Save")!;
    assert.ok(save.disabled);
    save.click();
    assert.equal(commands.length, 0);
    select.value = "2";
    select.dispatchEvent(new FakeEvent("change", { bubbles: true }));
    await flush();
    save.click();
    await flush();
    assert.equal(commands[0].session, 2);
    assert.equal(remembered.current, 2);
  });
});

test("kit buttons keep their name without repeating it as text, and disabled buttons never dispatch", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = groupTree();
    m.nodes = [
      { id: "0x1", k: "column", key: "root", c: ["0x2", "0x3"] },
      { id: "0x2", k: "button", key: "more", i: "more", sem: { label: "More actions" }, fl: ["selected"], e: { press: 1 }, p: "0x1" },
      { id: "0x3", k: "button", key: "save", t: "Saving…", fl: ["disabled"], e: { press: 1 }, p: "0x1" },
    ];
    const tree = ok(b.decode(m) as any) as UiTree;
    const presses: string[] = [];
    b.render(b.h(b.UiTreeView, { tree, dispatch: (id: string) => (presses.push(id), true), surface: () => null }), root as any);
    await flush();
    const [more, save] = root.all("uit-k-button");
    assert.equal(more.getAttribute("aria-label"), "More actions");
    assert.equal(more.textContent, "");
    assert.equal(more.getAttribute("aria-pressed"), "true");
    assert.equal(save.getAttribute("aria-disabled"), "true");
    for (const el of [save, more]) el.dispatchEvent(new FakeEvent("click", { bubbles: true }));
    assert.deepEqual(presses, ["0x2"]);
  });
});

test("kit dimensions follow the base font, and duration tokens are bounded", () => {
  const control = emptyFields("button");
  control.layout.h = { ...control.layout.h, min: 30 };
  const style = nodeStyle(control, "row");
  assert.equal(style.minHeight, "1.875rem");
  const vars = themeVars({ hash: "0x1", tokens: [["motion.fast", "120"], ["motion.base", "999999"], ["motion.sheet", "bad"]] });
  assert.equal(vars["--ui-motion-fast"], "120ms");
  assert.equal(vars["--ui-motion-base"], undefined);
  assert.equal(vars["--ui-motion-sheet"], undefined);
});

test("kit controls honor centering, intrinsic width and percentage spacers", () => {
  for (const kind of ["button", "tab"] as const) {
    const n = emptyFields(kind);
    n.layout.justify = 2;
    assert.equal(nodeStyle(n, "row").justifyContent, "center");
    assert.equal(nodeStyle(n, "column").width, "fit-content");
    n.layout.w = { ...n.layout.w, kind: "grow" };
    assert.equal(nodeStyle(n, "column").alignSelf, "stretch");
  }
  for (const v of [0, 1, 42, 99, 100]) {
    const fill = emptyFields("spacer");
    fill.layout.w = { kind: "percent", v, min: 0, max: 0 };
    assert.equal(nodeStyle(fill, "row").width, `${v}%`);
    assert.equal(nodeStyle(fill, "row").flex, "none");
  }
});

test("bundled renderer: toggles, tabs, folders and disabled controls carry their own state", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m = everyKind();
    m.nodes = [
      { id: "0x1", k: "column", c: ["0x2", "0x3", "0x4", "0x5", "0x6"] },
      { id: "0x2", p: "0x1", k: "toggle", fl: ["disabled"] },
      { id: "0x3", p: "0x1", k: "toggle", fl: ["disabled", "selected"] },
      { id: "0x4", p: "0x1", k: "tab", key: "tab:1", t: "Reviewer", c: ["0x7", "0x8"] },
      { id: "0x5", p: "0x1", k: "tree_item", key: "dir:src", i: "folder", t: "src" },
      { id: "0x6", p: "0x1", k: "button", key: "edit", t: "Edit", fl: ["disabled"], sem: { desc: "Edit at your Mac · Studio" } },
      { id: "0x7", p: "0x4", k: "badge", key: "primary", t: "Primary" },
      { id: "0x8", p: "0x4", k: "icon", key: "state", i: "mark_waiting" },
    ];
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    assert.deepEqual(root.all("uit-k-toggle").map((e) => e.getAttribute("aria-checked")), ["false", "true"]);
    assert.equal(root.one("uit-k-tab")!.one("uit-k-badge")?.textContent, "Primary");
    assert.equal(root.one("uit-k-tab")!.one("uit-k-icon")?.getAttribute("data-icon"), "mark_waiting");
    assert.equal(root.one("uit-k-tree_item")!.getAttribute("aria-expanded"), "false");
    assert.ok(root.one("uit-tree-label")!.find((e) => e.getAttribute("data-icon") === "chevron_right"));
    assert.equal(root.one("uit-k-button")!.textContent, "Edit");
    assert.match(root.textContent, /Edit at your Mac · Studio/);
  });
});

// UI-API.md reveal = "hover": s.reveal on the wire (golden patch_reveal above, from src/uiir). A
// change of reveal alone is a change (the diff puts that node, and only it: the size-only patch
// sameStripped once missed); 2 and up are refused like any unknown byte.
test("reveal: a reveal-only change is a put of that node alone, and an unknown reveal is refused", () => {
  const base = full();
  let puts = 0;
  for (const n of base.nodes.values()) {
    if (n.id === base.root || REVEAL_REFUSED.has(n.kind)) continue; // a put names its parent: the root has none
    const ops = applyOps(base, [{ op: "put", id: n.id, parent: n.parent, node: { ...n, style: { ...n.style, reveal: 1 } } }]);
    assert.ok(ops.ok, ops.ok ? "" : ops.err);
    const d = treeDiff(base, ops.tree)!;
    assert.deepEqual(d.map((o) => [o.op, (o as any).id]), [["put", n.id]], n.key);
    assert.equal(treeDiff(ops.tree, ops.tree)!.length, 0, "and none when nothing changed");
    puts++;
    const bad = applyOps(base, [{ op: "put", id: n.id, parent: n.parent, node: { ...n, style: { ...n.style, reveal: 2 } } }]);
    assert.ok(!bad.ok && bad.err.includes("reveal"), n.key);
  }
  assert.equal(puts, [...base.nodes.values()].filter((n) => n.id !== base.root && !REVEAL_REFUSED.has(n.kind)).length); // every node that can take one
});

// The browser's half: the node keeps its place in the DOM, the focus order and the accessibility
// tree (uit-reveal); its menu's trigger is marked while the menu is open (its row stays revealed);
// a mod's node guarding the host's natives never takes it. The CSS hides it only where the pointer
// can hover and reveals it for its parent's hover, focus within, selection or open menu.
test("reveal: the node is marked, its open menu's trigger too; never a guard; hidden only with a hover pointer", async () => {
  const b = await R();
  await withDom(b, async ({ root }) => {
    const m: any = {
      v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
      nodes: [
        { id: "0x1", k: "column", key: "root", c: ["0x10", "0x20"] },
        { id: "0x10", k: "menu", key: "menu", p: "0x1", c: ["0x11"] },
        { id: "0x11", k: "menu_item", key: "rename", p: "0x10", t: "Rename" },
        { id: "0x20", k: "row", key: "row", p: "0x1", c: ["0x21", "0x22"] },
        { id: "0x21", k: "button", key: "pick", p: "0x20", t: "Session", e: { press: 1 } },
        { id: "0x22", k: "button", key: "more", p: "0x20", t: "⋯", s: { reveal: 1 }, sem: { label: "Actions" }, e: { press: 1 } },
      ],
      actions: [{ id: "ui.intent", args: { name: "menu" }, kind: 2 }], providers: [{ id: "deckhand", trust: "bundled" }],
    };
    const draw = async (x: any) => {
      const tree = ok(b.decode(x) as any) as UiTree;
      b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
      await flush();
    };
    const key = (k: string) => root.find((e) => e.getAttribute("data-uit-key") === k);
    // what the stylesheet does with it: hidden and not clickable at rest where the pointer can
    // hover; shown and clickable for its parent's hover, focus within, selection or open menu; always
    // shown with a touch pointer
    const hover = (q: string) => q === "(hover: hover) and (pointer: fine)" || q === "(hover: hover)";
    const pointer = cascade(uitCss, "pointer-events", { inherit: true, initial: "auto", media: hover });
    const opacity = cascade(uitCss, "opacity", { inherit: false, initial: "1", media: hover });
    const touch = cascade(uitCss, "opacity", { inherit: false, initial: "1" });
    const shown = (el: FakeElement, env = {}) => opacity(el, env) !== "0" && pointer(el, env) !== "none";
    await draw(m);
    const more = key("more")!;
    assert.ok(more.hasClass("uit-reveal") && !key("pick")!.hasClass("uit-reveal"));
    assert.ok(!shown(more) && opacity(more) === "0" && pointer(more) === "none", "hidden and not clickable at rest");
    assert.notEqual(touch(more), "0", "a touch pointer always sees it");
    assert.ok(!shown(more, { hover: key("menu") }), "another node's hover does not reveal it");
    assert.ok(shown(more, { hover: key("pick") }), "its row hovered");
    assert.ok(shown(more, { hover: more }), "itself hovered");
    assert.ok(shown(more, { focus: key("pick") }), "focus within its row");
    key("row")!.className += " uit-sel";
    assert.ok(shown(more), "its row selected");
    key("row")!.className = key("row")!.className.replace(" uit-sel", "");
    assert.equal(more.getAttribute("data-uit-item"), "", "in the focus order");
    assert.equal(more.getAttribute("aria-label"), "Actions");
    more.click();
    m.gen++;
    m.nodes[1].e = { toggle: 1 };
    await draw(m);
    assert.equal(key("more")!.getAttribute("data-uit-open"), "", "its menu open: marked");
    assert.ok(shown(key("more")!), "its menu open: shown");
    m.gen++;
    delete m.nodes[1].e;
    await draw(m);
    assert.equal(key("more")!.getAttribute("data-uit-open"), null, "closed: not");
    assert.ok(!shown(key("more")!), "closed: hidden again");
    // a mod's node: marked, unless it guards the host's natives
    await draw(guardedTree({ s: { reveal: 1 } }, false));
    assert.ok(key("mod")!.hasClass("uit-reveal"));
    await draw(guardedTree({ s: { reveal: 1 } }));
    assert.ok(key("mod")!.hasClass("uit-guard") && !key("mod")!.hasClass("uit-reveal"));
  });
});

// A stack's upper layer passes the pointer to what is under it, except where the native window
// hit-tests (ui_tree.odin: an interactive kind, an event or focus, a scroll; a cut text with no
// control around it, for its tooltip): there it takes the press, on web as on the Mac. Swept over
// the layer's nodes against that rule, with the stylesheet's own cascade.
test("stack: an upper layer takes the pointer exactly where the native window hit-tests", async () => {
  const b = await R();
  const pointer = cascade(uitCss, "pointer-events", { inherit: true, initial: "auto" });
  await withDom(b, async ({ root }) => {
    const m = {
      v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x0", tokens: {} }, root: "0x1",
      nodes: [
        { id: "0x1", k: "stack", key: "stack", c: ["0x2", "0x10", "0x20"] },
        { id: "0x2", k: "column", key: "under", p: "0x1", c: ["0x3"] },
        { id: "0x3", k: "button", key: "below", p: "0x2", t: "Below", e: { press: 1 } },
        { id: "0x10", k: "column", key: "layer", p: "0x1", c: ["0x11", "0x13", "0x15", "0x16", "0x17", "0x18", "0x19", "0x1a", "0x1b", "0x1c"] },
        { id: "0x11", k: "scroll", key: "list", p: "0x10", c: ["0x12"] },
        { id: "0x12", k: "text", key: "list_line", p: "0x11", t: "Line" },
        { id: "0x13", k: "row", key: "context_row", p: "0x10", c: ["0x14"], e: { context: 1 } },
        { id: "0x14", k: "text", key: "context_text", p: "0x13", t: "Right-click me" },
        { id: "0x15", k: "tree_item", key: "unordered", p: "0x10", t: "Item", f: { order: -1 } },
        { id: "0x16", k: "row", key: "double_row", p: "0x10", e: { double_click: 1 } },
        { id: "0x17", k: "column", key: "drop_column", p: "0x10", e: { drop: 1 } },
        { id: "0x18", k: "row", key: "focus_row", p: "0x10", f: { on: true } },
        { id: "0x19", k: "button", key: "go", p: "0x10", t: "Go", e: { press: 1 } },
        { id: "0x1a", k: "text", key: "plain", p: "0x10", t: "Plain" },
        { id: "0x1b", k: "row", key: "plain_row", p: "0x10" },
        { id: "0x1c", k: "row", key: "disabled_row", p: "0x10", fl: ["disabled"], e: { context: 1 } },
        { id: "0x20", k: "row", key: "context_layer", p: "0x1", c: ["0x21"], e: { context: 1 } },
        { id: "0x21", k: "text", key: "context_layer_text", p: "0x20", t: "A layer with a menu" },
      ],
      actions: [{ id: "ui.intent", args: { name: "x" }, kind: 2 }], providers: [{ id: "deckhand", trust: "bundled" }],
    };
    const tree = ok(b.decode(m) as any) as UiTree;
    b.render(b.h(b.UiTreeView, { tree, dispatch: () => true, surface: () => null }), root as any);
    await flush();
    // the native rule (ui_tree.odin uit_node: hit := !disabled && (kind in INTERACTIVE_KINDS ||
    // uit_has_event(n) || n.focus.focusable); a scroll always), and inside a hit node its region
    const interactive = new Set(["button", "toggle", "field", "menu_item", "tree_item", "tab"]);
    const hit = (n: UiNode) => n.kind === "scroll" || (!hasFlag(n, "disabled") && (interactive.has(n.kind) || n.events.some(Boolean) || n.focus.on));
    let taken = 0, passed = 0;
    for (const [id, n] of tree.nodes) {
      const el = root.find((e) => e.getAttribute("data-uit-id") === id);
      if (!el || !el.closest('[data-uit-key="layer"], [data-uit-key="context_layer"]')) continue;
      let want = false;
      for (let x: UiNode | undefined = n; x && x.key !== "stack"; x = tree.nodes.get(x.parent)) want ||= hit(x);
      assert.equal(pointer(el) !== "none", want, `${n.key}: ${want ? "takes" : "passes"} the press`);
      want ? taken++ : passed++;
    }
    assert.deepEqual([taken, passed], [11, 4], "both sides of the rule ran");
    const below = root.find((e) => e.getAttribute("data-uit-key") === "below")!;
    assert.notEqual(pointer(below), "none", "the layer under it keeps its controls");
  });
});

// UI-API.md: reveal is for small row actions. A reveal on what floats, scrolls, stacks, splits or
// holds a component, a surface or a native is refused by the decoder (as by uiir_check and the
// walker), so a hidden dialog can never be a click target: swept over every kind, real decodes.
test("reveal: refused on every kind in REVEAL_REFUSED, accepted on the rest", () => {
  let refused = 0, accepted = 0;
  for (const kind of NODE_KIND_NAMES.slice(1)) {
    const node: any = { id: "0x2", p: "0x1", k: kind, key: "x", s: { reveal: 1 } };
    if (kind === "surface") node.sf = { k: "terminal", view: "0x9", vk: 1 };
    if (kind === "native") node.n = "attention";
    const r = decodeFull({ v: 1, type: "ui.full", gen: 1, view_rev: 1, api: 1, profile: "desktop", theme: { hash: "0x1", tokens: {} }, root: "0x1",
      nodes: [{ id: "0x1", k: "row", key: "row", c: ["0x2"] }, node], actions: [], providers: [{ id: "deckhand", trust: "bundled" }] });
    const why = r.ok ? "" : r.err;
    if (REVEAL_REFUSED.has(kind)) {
      assert.match(why, /reveal/, kind);
      refused++;
    } else {
      assert.doesNotMatch(why, /reveal/, kind);
      accepted++;
    }
  }
  assert.equal(refused, REVEAL_REFUSED.size); // sometimes: both sides ran
  assert.ok(accepted > 10);
});

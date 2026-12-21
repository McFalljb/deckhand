// A web editor's side of the core-owned document (docs/programmable-ide/W01-ARCHITECTURE.md §6,
// src/core/doc_service.odin): the core sequences every batch (rev + 1 each); this client applies its
// own typing at once and sends it as doc_edit against the last revision it has, keeping one batch in
// flight. doc_open's reply is the snapshot ({doc_id, rev, eol, readonly, dirty, text}: the core
// sends no event for a doc_* command); a doc.snap pushed by a transport is taken the same way.
// doc.patch is another client's batch (transformed here over what is still unconfirmed, with the
// core's tie-break: at one place the lower link_serial goes first), doc.ack the revision our batch
// got. Selection, scroll and IME marked text never leave the page; only committed text is sent.
//
// Texts here are JS strings and ops UTF-16 offsets; on the wire ops are objects {at, del, ins} of
// UTF-8 byte offsets (doc_ops_parse), converted against the text each batch applies to. No offset
// ever falls inside a character or between a "\r\n"'s two characters (doc_ops_validate).

import { sha256Hex } from "../sha256.ts";

export interface DocOp {
  at: number;
  del: number;
  ins: string;
}

export interface WireOp {
  at: number;
  del: number;
  ins: string;
}

export interface DocLink {
  run(command: object): Promise<{ ok: boolean; error?: string; data?: any; needs_confirmation?: { summary: string; by: string; token?: string } }>;
  onJson(type: string, fn: (m: any) => void): () => void;
  // State's sections: "docs" (Doc_Row: id, path, tabs, …) resolves a doc id to what doc_open takes
  store?: { sections: Map<string, any>; subscribe(fn: () => void): () => void };
  can?(type: string): boolean; // the core takes this command from here (left out: every one)
  live?(): boolean; // commands go now (left out: always)
  pairing?(): string | null; // which pairing (device) commands go as; null: unpaired
  parked?: Map<string, DocClient>; // Editor.tsx: documents whose editor went with the view
}

export const FLUSH_MS = 16; // a burst of typing goes as one batch at most this often
export const MAX_BATCH_BYTES = 1 << 20;

// The core's refusals a client acts on (src/core/doc_service.odin).
export const DOC_STALE_BASE = "stale_base";
export const DOC_CONFLICT = "conflict: the file changed on disk (doc_compare, then doc_reload, doc_keep or doc_save with overwrite_disk)";
export const DOC_MISSING = 'the file is gone from disk (doc_save with overwrite_disk "missing" recreates it)';
export const isConflict = (e: string | undefined) => !!e && (e === DOC_CONFLICT || e.startsWith("conflict:"));
// The link's answers when a command's reply never came (link.ts): the core may have run it.
export const DOC_LINK_DROPPED = "the connection to Deckhand dropped";
export const DOC_NO_ANSWER = "no answer from Deckhand";
export const DOC_OFFLINE = "not connected"; // it never went
const replyLost = (e: string | undefined) => e === DOC_LINK_DROPPED || e === DOC_NO_ANSWER;
// The link is away: nothing to tell the user of the document; open() again when it is back.
const away = (e: string | undefined) => e === DOC_LINK_DROPPED || e === DOC_OFFLINE;

// ---- link serials (doc_client_of) ----

// The core orders two clients' inserts at one place by their link_serial (the lower first):
// kind << 56 | web << 55 | hub << 54 | who. A u64, so held as a bigint.
const CALLER_UI = 2n;
// A browser's serial when the page does not know its device number: Caller_Kind.UI with the web
// bit, device 0. That is above the Mac window's (UI, no web bit) and below every agent's (Script,
// Control, Mod …), so the order against those is right; only between two browsers is it a guess.
export const WEB_DEFAULT_SERIAL = (CALLER_UI << 56n) | (1n << 55n);

// A serial as the wire may give it (a number, decimal or 0x-hex string, a bigint), or null.
export function serialOf(v: unknown): bigint | null {
  try {
    if (typeof v === "bigint") return v >= 0n ? v : null;
    if (typeof v === "number") return Number.isSafeInteger(v) && v >= 0 ? BigInt(v) : null;
    if (typeof v === "string" && /^(0x[0-9a-fA-F]{1,16}|[0-9]{1,20})$/.test(v)) return BigInt(v);
  } catch {
    /* not a number */
  }
  return null;
}

// The origin serial of a doc.patch: origin_serial, origin.link_serial or link_serial (or origin
// as a bare serial). Unknown: 0, the core's own (a reload), which the core puts first.
export function patchSerial(m: any): bigint {
  return serialOf(m?.origin_serial) ?? serialOf(m?.origin?.link_serial) ?? serialOf(m?.link_serial) ?? serialOf(m?.origin) ?? 0n;
}

// ---- offsets ----

// The UTF-8 byte offset of UTF-16 index i in s.
export function byteOffset(s: string, i: number): number {
  let b = 0;
  for (let k = 0; k < i && k < s.length; k++) {
    const c = s.charCodeAt(k);
    if (c < 0x80) b += 1;
    else if (c < 0x800) b += 2;
    else if (c >= 0xd800 && c <= 0xdbff && k + 1 < s.length) {
      b += 4;
      k++;
    } else b += 3;
  }
  return b;
}

// The UTF-16 index of UTF-8 byte offset b in s (-1 when b is not on a character boundary).
export function charIndex(s: string, b: number): number {
  let n = 0;
  for (let k = 0; k <= s.length; k++) {
    if (n === b) return k;
    if (n > b || k === s.length) return -1;
    const c = s.charCodeAt(k);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && k + 1 < s.length) {
      n += 4;
      k++;
    } else n += 3;
  }
  return -1;
}

// Index i of s is between a "\r" and its "\n".
export const insideCrlf = (s: string, i: number) => i > 0 && i < s.length && s.charCodeAt(i - 1) === 13 && s.charCodeAt(i) === 10;

export function toWire(ops: readonly DocOp[], base: string): WireOp[] {
  return ops.map((o) => {
    const at = byteOffset(base, o.at);
    return { at, del: byteOffset(base, o.at + o.del) - at, ins: o.ins };
  });
}

// Wire ops against base, or null when one is not {at, del, ins}, out of range, off a character
// boundary (or inside "\r\n"), or the batch is not sorted and non-overlapping.
export function fromWire(ops: unknown, base: string): DocOp[] | null {
  if (!Array.isArray(ops)) return null;
  const out: DocOp[] = [];
  for (const o of ops) {
    if (!o || typeof o !== "object" || Array.isArray(o)) return null;
    const { at: a, del: d, ins } = o as Record<string, unknown>;
    if (!Number.isInteger(a) || !Number.isInteger(d) || typeof ins !== "string" || (a as number) < 0 || (d as number) < 0) return null;
    const at = charIndex(base, a as number);
    const end = charIndex(base, (a as number) + (d as number));
    if (at < 0 || end < at || insideCrlf(base, at) || insideCrlf(base, end)) return null;
    out.push({ at, del: end - at, ins });
  }
  for (let i = 1; i < out.length; i++) if (out[i].at < out[i - 1].at + out[i - 1].del) return null; // sorted, non-overlapping
  return out;
}

// ---- ops ----

// Sorted, non-overlapping ops (all against s) applied.
export function applyOps(s: string, ops: readonly DocOp[]): string {
  let out = s;
  for (let i = ops.length - 1; i >= 0; i--) out = out.slice(0, ops[i].at) + ops[i].ins + out.slice(ops[i].at + ops[i].del);
  return out;
}

const hi = (c: number) => c >= 0xd800 && c <= 0xdbff;

// One op turning a into b (their common ends kept), never splitting a surrogate pair or a "\r\n"
// of a; [] if equal.
export function diffOp(a: string, b: string): DocOp[] {
  if (a === b) return [];
  let p = 0;
  const max = Math.min(a.length, b.length);
  while (p < max && a.charCodeAt(p) === b.charCodeAt(p)) p++;
  if (p > 0 && (hi(a.charCodeAt(p - 1)) || insideCrlf(a, p))) p--;
  let q = 0;
  while (q < max - p && a.charCodeAt(a.length - 1 - q) === b.charCodeAt(b.length - 1 - q)) q++;
  if (q > 0 && (hi(a.charCodeAt(a.length - q - 1)) || insideCrlf(a, a.length - q))) q--;
  return [{ at: p, del: a.length - q - p, ins: b.slice(p, b.length - q) }];
}

// doc_pos_map: where position p goes once ops (a batch on that text) are applied. tieAfter: at an
// insert exactly at p, p goes after the inserted text (else before); insideAfter: p inside a
// replaced range goes after its new text (else to its start).
export function posMap(p: number, ops: readonly DocOp[], tieAfter: boolean, insideAfter: boolean): number {
  let delta = 0;
  for (const o of ops) {
    const e = o.at + o.del;
    if (e < p || (o.del > 0 && e === p)) {
      delta += o.ins.length - o.del;
      continue;
    }
    if (o.at > p) break;
    if (o.at === p) {
      if (!tieAfter) break;
      delta += o.ins.length;
      if (o.del > 0) break;
      continue;
    }
    return o.at + delta + (insideAfter ? o.ins.length : 0); // inside a range the other batch replaced
  }
  return p + delta;
}

// Where position p of the text before ops lands after them (a caret). after: at an insertion right
// at p, land past it (else before); inside a replaced range, past its new text.
export function mapPos(p: number, ops: readonly DocOp[], after: boolean): number {
  return posMap(p, ops, after, true);
}

// doc_ops_transform: a (against the same text as b) rewritten to apply after b. What either deletes
// goes, every insert stays (a deletion around b's insert is split around it); at one place a's
// insert goes before b's when aFirst (a's client has the lower link_serial: the core's
// a_after = a.serial >= b.serial is !aFirst). The result is sorted and non-overlapping.
export function transform(a: readonly DocOp[], b: readonly DocOp[], aFirst: boolean): DocOp[] {
  const aAfter = !aFirst;
  const out: DocOp[] = [];
  for (const o of a) {
    const first = out.length;
    if (o.ins !== "") out.push({ at: posMap(o.at, b, aAfter, true), del: 0, ins: o.ins });
    if (o.del === 0) continue;
    const e = o.at + o.del;
    const cuts = [o.at];
    for (const x of b) {
      if (x.at > o.at && x.at < e) cuts.push(x.at);
      if (x.at + x.del > o.at && x.at + x.del < e) cuts.push(x.at + x.del);
    }
    cuts.push(e);
    for (let i = 0; i + 1 < cuts.length; i++) {
      const lo = cuts[i], hiEnd = cuts[i + 1];
      if (hiEnd <= lo) continue;
      if (b.some((x) => x.del > 0 && x.at <= lo && hiEnd <= x.at + x.del)) continue; // b deleted it already
      const s = posMap(lo, b, true, true);
      const t = posMap(hiEnd, b, false, false);
      if (t <= s) continue;
      const last = out[out.length - 1];
      if (out.length > first && last.at + last.del === s) out[out.length - 1] = { ...last, del: last.del + t - s };
      else out.push({ at: s, del: t - s, ins: "" });
    }
  }
  return out;
}

// ---- the page's view of the text (a <textarea> reads and writes "\n" only) ----

// The text as a text area holds it: every "\r\n" (and a lone "\r") one "\n".
export const lfView = (s: string) => s.replace(/\r\n?/g, "\n");

// Index v of lfView(s) as an index of s (a view "\n" is a whole "\r\n": never between its two).
export function bufIndex(s: string, v: number): number {
  let i = 0;
  for (let n = 0; n < v && i < s.length; n++) i += s.charCodeAt(i) === 13 && s.charCodeAt(i + 1) === 10 ? 2 : 1;
  return i;
}

// Index i of s as an index of lfView(s) (inside a "\r\n": before it).
export function viewIndex(s: string, i: number): number {
  let v = 0;
  for (let k = 0; k < i && k < s.length; v++) {
    const pair = s.charCodeAt(k) === 13 && s.charCodeAt(k + 1) === 10;
    if (pair && k + 1 >= i) break;
    k += pair ? 2 : 1;
  }
  return v;
}

// ---- line diff (Compare) ----

export interface DiffLine {
  op: " " | "-" | "+";
  text: string;
  a: number; // 1-based line in the old text (0 for an added line)
  b: number; // in the new text (0 for a removed line)
}

// The lines turning a into b, longest common subsequence first (past 4M cells: all out, all in).
export function lineDiff(a: string, b: string): DiffLine[] {
  const x = a.split("\n"), y = b.split("\n");
  const out: DiffLine[] = [];
  if (x.length * y.length > 4_000_000) {
    x.forEach((t, i) => out.push({ op: "-", text: t, a: i + 1, b: 0 }));
    y.forEach((t, j) => out.push({ op: "+", text: t, a: 0, b: j + 1 }));
    return out;
  }
  const n = x.length, m = y.length;
  const L = new Uint32Array((n + 1) * (m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) L[i * (m + 1) + j] = x[i] === y[j] ? L[(i + 1) * (m + 1) + j + 1] + 1 : Math.max(L[(i + 1) * (m + 1) + j], L[i * (m + 1) + j + 1]);
  let i = 0, j = 0;
  while (i < n || j < m) {
    if (i < n && j < m && x[i] === y[j]) out.push({ op: " ", text: x[i], a: ++i, b: ++j });
    else if (i < n && (j >= m || L[(i + 1) * (m + 1) + j] >= L[i * (m + 1) + j + 1])) out.push({ op: "-", text: x[i], a: ++i, b: 0 });
    else out.push({ op: "+", text: y[j], a: 0, b: ++j });
  }
  return out;
}

// ---- the client ----

export interface DocConflict {
  disk: string; // the disk's sha256 (hex) for an explicit Overwrite, "missing" when the file went, "" not fetched yet
}

// State's "docs" section as the core writes it ({docs: Doc_Row[], docs_recoverable}, state_wire.odin);
// a bare list is taken too.
export function docRows(sec: any): DocRow[] {
  const rows = Array.isArray(sec) ? sec : sec?.docs;
  return Array.isArray(rows) ? rows : [];
}

// State.docs' row (Doc_Row): its id, file and tabs, and what the core says of it.
export interface DocRow {
  id: number;
  path?: string;
  tabs?: number[];
  rev?: number;
  saved_rev?: number;
  dirty?: boolean;
  conflict?: boolean;
  readonly?: boolean;
  missing?: boolean;
}

// What the page shows: a tab's file, a path, or an open document (resolved through State.docs to
// its path or a tab, which is what doc_open takes).
export interface DocTarget {
  tabId?: number;
  docId?: number;
  path?: string;
}

export interface DocOptions {
  interactive?: boolean; // the attachment that types (the editor); markdown and diff views only read
  serial?: bigint | number | string; // this page's link_serial when known (else WEB_DEFAULT_SERIAL)
}

type OpenArgs = { path: string } | { tab_id: number };

// A textarea edit is in LF-folded UTF-16 units, just like the colour runs.
// Preserve the two unchanged ends; a fresh Uint8Array starts as Plain.
function spliceSyntax(tokens: Uint8Array, from: string, to: string): Uint8Array | undefined {
  if (tokens.length !== from.length || to.length > 512 << 10) return;
  const [op] = diffOp(from, to);
  if (!op) return tokens;
  const next = new Uint8Array(to.length);
  next.set(tokens.subarray(0, op.at));
  next.set(tokens.subarray(op.at + op.del), op.at + op.ins.length);
  return next;
}

export class DocClient {
  docId = 0;
  rev = 0; // the last revision the core confirmed (snap, patch or our ack)
  savedRev = 0; // -1: an earlier one, not known (the core said dirty)
  private code?: { rev: number; tokens: Uint8Array | null; off?: "large" | "unavailable" };
  private projected?: Uint8Array; // local colours, never used as a wire splice base
  confirmed = ""; // the text at rev
  sent: string | null = null; // confirmed + our batch in flight
  pending: DocOp[] | null = null; // that batch, against confirmed
  // a batch whose reply never came (against confirmed) and the revision it was sent on: the core may
  // have taken it; the next snapshot's mine_rev says (src/doc_client.odin's unsure batch)
  private unsure: { ops: DocOp[]; rev: number } | null = null;
  local = ""; // what the page holds: sent (or confirmed) + typing not sent yet (the file's own line ends)
  eol = "\n";
  private fileReadonly = false;
  loading = true;
  composing = false;
  conflict: DocConflict | null = null;
  reloadConfirm: { summary: string; token: string } | null = null; // doc_reload asked for a confirmation
  error = "";
  selection: [number, number] = [0, 0]; // in local
  serial: bigint; // link_serial: the core's tie-break for inserts at one place (the lower first)
  // counters (tests and the inspector): batches sent, remote patches taken, re-snaps
  readonly counts = { sent: 0, patches: 0, acks: 0, snaps: 0, resnaps: 0 };
  private flushTimer: ReturnType<typeof setTimeout> | null = null;
  private saveAfterAck: { overwrite?: string } | null = null;
  private snapParts: string[] = [];
  private offs: (() => void)[] = [];
  private listeners = new Set<() => void>();
  private resnapping = false;
  private needsResnap = false; // a re-snap failed: nothing goes on the stale base until one succeeds
  private domView: string | null = null; // while an IME composes: the text area's text (it is not rewritten meanwhile)
  private openArgs: OpenArgs | null = null; // what doc_open took: a re-snap opens the same
  pairing: string | null | undefined; // the link's, that the typing here was made as
  private readonly link: DocLink;
  private readonly target: DocTarget;
  private readonly interactive: boolean;

  constructor(link: DocLink, target: DocTarget, opts: DocOptions = {}) {
    this.link = link;
    this.pairing = link.pairing?.();
    this.target = target;
    this.interactive = !!opts.interactive;
    this.serial = serialOf(opts.serial) ?? WEB_DEFAULT_SERIAL;
  }

  // From open() to dispose(): one never opened holds nothing of the link's.
  private listen(): void {
    if (this.offs.length) return;
    this.setComposing(false); // the text area an IME composed in went with the last dispose()
    this.offs.push(
      this.link.onJson("doc.snap", (m) => this.onSnap(m)),
      this.link.onJson("doc.patch", (m) => this.onPatch(m)),
      this.link.onJson("doc.ack", (m) => this.onAck(m)),
      this.link.onJson("doc.syntax", (m) => this.onSyntax(m)),
    );
  }

  // The file is, or this page may not edit any.
  get readonly(): boolean {
    return this.fileReadonly || this.link.can?.("doc_edit") === false;
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }
  private changed(): void {
    for (const fn of this.listeners) fn();
  }

  // open() takes it up again, with what the core has not confirmed.
  dispose(): void {
    this.flushNow(); // unsent typing goes before the page lets go
    if (this.flushTimer) clearTimeout(this.flushTimer);
    for (const off of this.offs) off();
    this.offs = [];
  }

  get syntax(): Uint8Array | undefined {
    if (!this.composing) return this.projected;
  }

  get syntaxOff() {
    return this.code?.off;
  }

  private projectSyntax(): void {
    const tokens = this.code?.rev === this.rev && this.code.tokens;
    this.projected = tokens ? spliceSyntax(tokens, lfView(this.confirmed), this.view) : undefined;
  }

  private onSyntax(m: any): void {
    if (!this.interactive || !this.docId || m.doc_id !== this.docId || !Number.isSafeInteger(m.rev) || m.rev < (this.code?.rev ?? 0)) return;
    if (m.off === true) {
      if (m.rev < this.rev) return;
      this.code = { rev: m.rev, tokens: null, off: m.reason === "unavailable" ? "unavailable" : "large" };
    } else {
      const limit = 512 << 10; // DOC_SYNTAX_MAX
      const base = m.base === undefined ? new Uint8Array() : this.code?.rev === m.base ? this.code?.tokens : null;
      const at = m.at ?? 0, del = m.del ?? 0;
      if (!base || !Array.isArray(m.runs) || !Number.isSafeInteger(at) || !Number.isSafeInteger(del) || at < 0 || del < 0 || at + del > base.length) return;
      let size = base.length - del;
      for (const run of m.runs) {
        if (!Number.isSafeInteger(run) || run < 16 || run > (limit << 4) + 15) return;
        size += run >>> 4;
        if (size > limit) return;
      }
      const tokens = new Uint8Array(size);
      tokens.set(base.subarray(0, at));
      let pos = at;
      for (const run of m.runs) {
        const next = pos + (run >>> 4);
        tokens.fill(run & 15, pos, next);
        pos = next;
      }
      tokens.set(base.subarray(at + del), pos);
      this.code = { rev: m.rev, tokens };
    }
    // An ack can overtake a frame needed as the base of the next splice.
    // Retain that base without painting its positions over our typing.
    if (m.rev !== this.rev) return;
    this.projectSyntax();
    this.changed();
  }

  get dirty(): boolean {
    return this.local !== this.confirmed || this.sent !== null || this.rev !== this.savedRev;
  }

  // ---- the text area's view: "\n" for every line end, offsets in it ----

  get view(): string {
    return lfView(this.local);
  }
  get viewSelection(): [number, number] {
    return [viewIndex(this.local, this.selection[0]), viewIndex(this.local, this.selection[1])];
  }
  select(sel: [number, number]): void {
    this.selection = [bufIndex(this.local, sel[0]), bufIndex(this.local, sel[1])];
  }

  // The text area's text changed: its one changed range goes into local with the file's line end
  // for each "\n" typed, every other line end kept as it was (never a "\r\n" split).
  // While an IME composes the text area is not rewritten, so another client's batch taken meanwhile
  // is in view but not in the area: the area's change since it was last read goes over view.
  editView(text: string, sel?: [number, number]): boolean {
    if (this.readonly || this.loading) return false;
    let want = lfView(text);
    if (this.domView !== null) {
      const dom = this.domView;
      this.domView = want;
      if (dom !== this.view) {
        const mine = diffOp(dom, want), remote = diffOp(dom, this.view);
        if (sel) {
          const r2 = transform(remote, mine, true);
          sel = [mapPos(sel[0], r2, false), mapPos(sel[1], r2, false)];
        }
        want = applyOps(this.view, transform(mine, remote, false));
      }
    }
    const [op] = diffOp(this.view, want);
    let next = this.local;
    if (op) {
      const at = bufIndex(this.local, op.at);
      const end = bufIndex(this.local, op.at + op.del);
      next = this.local.slice(0, at) + (this.eol === "\n" ? op.ins : op.ins.replace(/\n/g, this.eol)) + this.local.slice(end);
      // a lone "\r" before the change never takes the "\n" after it into a "\r\n" (the view had two
      // line ends there): it becomes the file's line end, which the view shows the same
      if (at > 0 && next.charCodeAt(at - 1) === 13 && next.charCodeAt(at) === 10) next = next.slice(0, at - 1) + this.eol + next.slice(at);
    }
    return this.edit(next, sel ? [bufIndex(next, sel[0]), bufIndex(next, sel[1])] : undefined);
  }

  // ---- open, snapshots ----

  // What doc_open takes for the target: its tab, its path, or a document id's path (else one of its
  // tabs) from State.docs. null: not known (the document is not open).
  private where(): OpenArgs | null {
    if (this.openArgs) return this.openArgs;
    const t = this.target;
    if (t.tabId) return { tab_id: t.tabId };
    if (t.path) return { path: t.path };
    if (t.docId) {
      const row = docRows(this.link.store?.sections.get("docs")).find((r) => Number(r?.id) === t.docId);
      if (row && typeof row.path === "string" && row.path) return { path: row.path };
      const tab = Array.isArray(row?.tabs) ? Number(row!.tabs[0]) : 0;
      if (tab > 0) return { tab_id: tab };
    }
    return null;
  }

  private async snapshot(): Promise<{ ok: boolean; error?: string; data?: any }> {
    const where = this.where();
    if (!where) return { ok: false, error: "This document is not open in Deckhand" };
    this.openArgs = where;
    return this.link.run({ type: "doc_open", ...where, attach: true, interactive: this.interactive });
  }

  // The first time, and again on each new socket (the core's side of it went with the old one):
  // then the text as it is now, with our unconfirmed typing on top.
  async open(): Promise<boolean> {
    this.listen();
    this.error = "";
    if (this.docId) {
      if (!this.resnapping) await this.resnap();
      return !this.needsResnap;
    }
    this.loading = true;
    const r = await this.snapshot();
    if (!r.ok || typeof r.data?.text !== "string") {
      if (!this.loading) return r.ok; // a doc.snap came first
      if (away(r.error)) return false; // still opening
      this.error = r.ok ? "The document's text did not come" : r.error || "Could not open the document";
      this.loading = false;
      this.changed();
      return false;
    }
    this.takeSnap(r.data);
    return true;
  }

  private mine(m: any): boolean {
    if (!m) return false;
    const d = Number(m.doc ?? m.doc_id);
    if (this.docId) return d === this.docId;
    return this.loading; // a pushed snap can come before doc_open's result
  }

  private onSnap(m: any): void {
    if (!this.mine(m) || typeof m.text !== "string") return;
    const parts = Number(m.parts) || 1;
    if (parts > 1) {
      if (Number(m.part) === 1) this.snapParts = [];
      this.snapParts.push(m.text);
      if (this.snapParts.length < parts) return;
    }
    const text = parts > 1 ? this.snapParts.join("") : m.text;
    this.snapParts = [];
    this.takeSnap({ ...m, text });
  }

  // A whole text ({doc_id | doc, rev, eol, readonly, dirty, saved_rev?, mine_rev?, history_rev?,
  // text}): our unconfirmed typing goes again on it as one batch, moved over what changed since
  // confirmed (the others' batches, as one range) and snapped to whole characters and line ends.
  // A batch whose reply never came counts as the core says: taken (mine_rev past the revision it
  // was sent on) it is in text already and only the typing after it goes again; not taken, it goes
  // again; not known (the history no longer reaches that revision) the page's text goes whole.
  private takeSnap(d: any): void {
    const text = String(d.text);
    const sameDoc = !!this.docId && Number(d.doc_id ?? d.doc) === this.docId;
    this.docId = Number(d.doc_id ?? d.doc) || this.docId;
    if (serialOf(d.link_serial) !== null) this.serial = serialOf(d.link_serial)!;
    this.code = undefined;
    this.projected = undefined;
    this.counts.snaps++;
    const wasLoading = this.loading;
    let base = this.confirmed;
    let known = true;
    const u = this.unsure;
    this.unsure = null;
    if (u && sameDoc && !wasLoading) {
      if (Number(d.mine_rev) > u.rev) base = applyOps(this.confirmed, u.ops); // the core took it
      else if (Number(d.history_rev) > u.rev) known = false;
    }
    const mineOps = wasLoading ? [] : known ? transform(diffOp(base, this.local), diffOp(base, text), false) : diffOp(text, this.local);
    this.confirmed = text;
    this.rev = Number(d.rev) || 0;
    if (typeof d.saved_rev === "number") this.savedRev = d.saved_rev;
    else if (d.dirty === false || (wasLoading && d.dirty !== true)) this.savedRev = this.rev;
    else if (d.dirty === true && this.savedRev >= this.rev) this.savedRev = -1;
    if (typeof d.eol === "string") this.eol = d.eol;
    if (typeof d.readonly === "boolean") this.fileReadonly = d.readonly;
    this.sent = null;
    this.pending = null;
    this.resnapping = false;
    this.needsResnap = false;
    this.local = !mineOps.length ? text : applyOps(text, clamp(mineOps, text));
    this.selection = [Math.min(this.selection[0], this.local.length), Math.min(this.selection[1], this.local.length)];
    this.loading = false;
    this.changed();
    // a save asked for while the batch was in flight: now if nothing is left to send, else after its ack
    if (this.saveAfterAck && this.local === this.confirmed) {
      const s = this.saveAfterAck;
      this.saveAfterAck = null;
      void this.save(s.overwrite);
    }
    this.scheduleFlush();
  }

  // Lost the thread (stale_base, a revision gap, a patch that does not fit): the whole text again
  // from doc_open (the same path or tab), our typing on top. Nothing goes meanwhile, nor after a
  // failed one (rev and confirmed may not agree): the next flush tries again first.
  private resnap(): Promise<void> {
    this.counts.resnaps++;
    // paired again as another device: mine_rev is that one's, so it cannot say what the core took
    // of ours, and none of it goes again
    const pairing = this.link.pairing?.();
    if (pairing !== this.pairing) {
      this.pairing = pairing;
      this.saveAfterAck = null;
      this.dropTyping();
    }
    // a batch still in flight may be in the snapshot's text: mine_rev says (as a lost reply's)
    if (this.sent !== null && this.pending !== null && this.unsure === null) this.unsure = { ops: this.pending, rev: this.rev };
    this.sent = null;
    this.pending = null;
    this.resnapping = true;
    this.needsResnap = true;
    return this.snapshot().then((r) => {
      if (r.ok && typeof r.data?.text === "string") return this.takeSnap(r.data);
      this.resnapping = false;
      if (!away(r.error)) this.error = r.error || "Could not get the document again";
      this.changed();
    });
  }

  // ---- batches ----

  private onPatch(m: any): void {
    if (!this.docId || this.resnapping || this.needsResnap || Number(m?.doc ?? m?.doc_id) !== this.docId) return;
    const rev = Number(m.rev);
    if (!(rev > this.rev)) return; // one we have
    if (rev !== this.rev + 1) return void this.resnap(); // a gap
    const r = fromWire(m.ops, this.confirmed);
    if (!r) return void this.resnap();
    this.counts.patches++;
    // the core's order at one place: the lower link_serial first (doc_rebase)
    const mineFirst = this.serial < patchSerial(m);
    // confirmed' = confirmed + r; our batch and our unsent typing move over r, r over them
    const typed = diffOp(this.sent ?? this.confirmed, this.local);
    this.confirmed = applyOps(this.confirmed, r);
    this.rev = rev;
    let r1: DocOp[] = r;
    if (this.pending && this.sent !== null) {
      r1 = transform(r, this.pending, !mineFirst);
      this.pending = transform(this.pending, r, mineFirst);
      this.sent = applyOps(this.confirmed, this.pending);
    }
    const r2 = transform(r1, typed, !mineFirst);
    this.local = applyOps(this.sent ?? this.confirmed, transform(typed, r1, mineFirst));
    this.projectSyntax(); // never carry local positions across a remote patch
    this.selection = [mapPos(this.selection[0], r2, false), mapPos(this.selection[1], r2, false)];
    this.changed();
  }

  private onAck(m: any): void {
    if (!this.docId || this.resnapping || this.needsResnap || Number(m?.doc ?? m?.doc_id) !== this.docId || this.sent === null) return;
    this.takeAck(Number(m.rev));
  }

  private takeAck(rev: number): void {
    if (this.sent === null || !(rev > this.rev)) return;
    if (rev !== this.rev + 1) {
      // others' batches came between (their patches not here): ours is in the core's text, so only
      // the typing after it goes again on the new snapshot
      this.confirmed = this.sent;
      this.sent = null;
      this.pending = null;
      return void this.resnap();
    }
    this.counts.acks++;
    this.confirmed = this.sent;
    this.rev = rev;
    if (this.code?.rev === rev) this.projectSyntax(); // a frame ahead of its ack
    this.sent = null;
    this.pending = null;
    this.changed();
    if (this.saveAfterAck && this.local === this.confirmed) {
      const s = this.saveAfterAck;
      this.saveAfterAck = null;
      void this.save(s.overwrite);
    }
    this.scheduleFlush();
  }

  // local changed (the page's whole text in local's line ends): selection is where the caret is now.
  edit(text: string, selection?: [number, number]): boolean {
    if (this.readonly || this.loading) return false;
    if (this.projected) this.projected = spliceSyntax(this.projected, this.view, lfView(text));
    this.local = text;
    if (selection) this.selection = selection;
    this.changed();
    this.scheduleFlush();
    return true;
  }

  // on: the text area holds view now and is left alone until off (after the commit's editView)
  setComposing(on: boolean): void {
    if (on && !this.composing) this.domView = this.view;
    if (!on) this.domView = null;
    this.composing = on;
    this.changed();
    if (!on) this.scheduleFlush();
  }

  private scheduleFlush(): void {
    if (this.flushTimer || this.sent !== null || this.composing || this.resnapping || this.local === this.confirmed) return;
    this.flushTimer = setTimeout(() => {
      this.flushTimer = null;
      this.flushNow();
    }, FLUSH_MS);
  }

  // Sends the typing now (one batch in flight at most; IME marked text never).
  flushNow(): void {
    if (this.flushTimer) clearTimeout(this.flushTimer);
    this.flushTimer = null;
    if (this.sent !== null || this.composing || this.loading || this.resnapping || !this.docId || this.local === this.confirmed) return;
    if (this.needsResnap) return void this.resnap();
    const ops = diffOp(this.confirmed, this.local);
    const wire = toWire(ops, this.confirmed);
    if (wire.reduce((n, o) => n + o.ins.length * 3, 0) > MAX_BATCH_BYTES) {
      this.error = "That edit is too large to send at once";
      this.changed();
      return;
    }
    this.sent = this.local;
    this.pending = ops;
    this.counts.sent++;
    const base = this.rev;
    const batch = this.counts.sent;
    void this.link.run({ type: "doc_edit", doc_id: this.docId, base_rev: base, ops: wire }).then((r) => {
      if (r.ok) this.takeAck(Number(r.data?.rev));
      else if (r.error === DOC_STALE_BASE) {
        // refused: not in the core's text (its typing stays in local)
        this.sent = null;
        this.pending = null;
        void this.resnap();
      }
      else if (replyLost(r.error) && this.sent !== null && this.pending && this.counts.sent === batch) {
        // its reply never came: the core may have taken it. Never again on the old base: the
        // re-snap asks (mine_rev), and until one succeeds nothing goes
        this.unsure = { ops: this.pending, rev: base };
        void this.resnap();
      } else if (r.error === DOC_OFFLINE && this.counts.sent === batch) {
        // it never went: it stays typed, and goes on the text open() gets
        this.sent = null;
        this.pending = null;
        this.needsResnap = true;
      } else if (this.sent !== null && this.rev === base) {
        // refused (readonly, too large): the text stays as typed, nothing is confirmed
        this.error = r.error || "The edit was not taken";
        this.sent = null;
        this.pending = null;
        this.changed();
      }
    });
  }

  // ---- save, conflicts ----

  async save(overwrite?: string): Promise<boolean> {
    this.flushNow();
    if (this.sent !== null || this.local !== this.confirmed) {
      this.saveAfterAck = { overwrite };
      return false;
    }
    const cmd: Record<string, unknown> = { type: "doc_save", doc_id: this.docId, rev: this.rev };
    if (overwrite) cmd.overwrite_disk = overwrite;
    const r = await this.link.run(cmd);
    if (r.ok) {
      this.savedRev = Number(r.data?.saved_rev) || this.rev;
      this.conflict = null;
      this.error = "";
    } else if (r.error === DOC_MISSING) {
      this.conflict = { disk: "missing" };
    } else if (isConflict(r.error)) {
      // the core says no more than that: the disk's hash comes from its text (doc_compare)
      this.conflict = { disk: "" };
      this.changed();
      await this.disk();
    } else this.error = r.error || "Could not save";
    this.changed();
    return r.ok;
  }

  // The disk's text now (doc_compare against disk); a conflict takes its sha256 (or "missing"), the
  // hash an Overwrite of what was compared sends.
  private async disk(): Promise<string | null> {
    const r = await this.link.run({ type: "doc_compare", doc_id: this.docId, against: "disk" });
    if (!r.ok || typeof r.data?.text !== "string") {
      if (this.conflict && /no such file/i.test(r.error ?? "")) this.conflict = { disk: "missing" };
      else this.error = r.error || "Could not compare";
      this.changed();
      return null;
    }
    if (this.conflict) this.conflict = { disk: sha256Hex(r.data.text) };
    return r.data.text;
  }

  // Reload from disk. The core asks first when there are unsaved changes (needs_confirmation with
  // a token): reloadConfirm holds it, and reload(token) is the user's yes.
  async reload(token?: string): Promise<void> {
    const cmd: Record<string, unknown> = { type: "doc_reload", doc_id: this.docId };
    if (token) cmd.confirm = token;
    const r = await this.link.run(cmd);
    if (r.ok) {
      this.conflict = null;
      this.reloadConfirm = null;
      this.error = "";
      // the disk's text replaces our typing: none of it goes again
      this.dropTyping();
      await this.resnap();
      return;
    }
    if (r.error === "needs_confirmation" && !token) {
      const nc = (r as any).needs_confirmation ?? {};
      const summary = String(nc.summary ?? "Discard the unsaved changes and load the file from disk?");
      if (typeof nc.token === "string" && nc.token) this.reloadConfirm = { summary, token: nc.token };
      else this.error = `${summary} Confirm it in Deckhand's confirmation bar.`;
    } else this.error = r.error || "Could not reload";
    this.changed();
  }

  private dropTyping(): void {
    this.local = this.confirmed;
    this.projected = undefined;
    this.unsure = null;
    this.sent = null;
    this.pending = null;
    if (this.flushTimer) clearTimeout(this.flushTimer);
    this.flushTimer = null;
  }

  cancelReload(): void {
    this.reloadConfirm = null;
    this.changed();
  }

  async keep(): Promise<void> {
    const r = await this.link.run({ type: "doc_keep", doc_id: this.docId });
    if (r.ok) this.conflict = null;
    else this.error = r.error || "Could not keep this version";
    this.changed();
  }

  // Save over the disk's version: the one compared (or, not fetched yet, the disk's now).
  async overwrite(): Promise<boolean> {
    if (this.conflict && !this.conflict.disk) await this.disk();
    const disk = this.conflict?.disk;
    if (!disk) return false;
    return this.save(disk);
  }

  async compare(): Promise<DiffLine[] | null> {
    const text = await this.disk();
    return text === null ? null : lineDiff(text, this.local);
  }

  async undo(): Promise<void> {
    this.flushNow();
    await this.link.run({ type: "doc_undo", doc_id: this.docId });
  }

  async redo(): Promise<void> {
    this.flushNow();
    await this.link.run({ type: "doc_redo", doc_id: this.docId });
  }

  // The state's row for this doc (State.docs): conflict, saved revision, readonly.
  setRow(row: DocRow | null | undefined): void {
    if (!row || row.id !== this.docId) return;
    let changed = false;
    if (row.conflict && !this.conflict) (this.conflict = { disk: row.missing ? "missing" : "" }), (changed = true);
    if (row.conflict === false && this.conflict && this.conflict.disk === "") (this.conflict = null), (changed = true);
    if (typeof row.saved_rev === "number" && row.saved_rev > this.savedRev && row.saved_rev <= this.rev) (this.savedRev = row.saved_rev), (changed = true);
    if (typeof row.readonly === "boolean" && row.readonly !== this.fileReadonly) (this.fileReadonly = row.readonly), (changed = true);
    if (changed) this.changed();
  }
}

// Index i of s is between a surrogate pair's two halves or a "\r\n"'s.
const inside = (s: string, i: number) => insideCrlf(s, i) || (i > 0 && i < s.length && hi(s.charCodeAt(i - 1)) && (s.charCodeAt(i) & 0xfc00) === 0xdc00);

// ops cut to fit text, each start snapped down and end up to a whole character and line end, kept
// sorted and non-overlapping.
export function clamp(ops: DocOp[], text: string): DocOp[] {
  const len = text.length;
  let prev = 0;
  return ops.map((o) => {
    let at = Math.max(prev, Math.min(o.at, len));
    if (inside(text, at)) at--;
    at = Math.max(prev, at);
    let end = o.del ? Math.max(at, Math.min(o.at + o.del, len)) : at; // an insert stays one
    if (inside(text, end)) end++;
    prev = end;
    return { at, del: end - at, ins: o.ins };
  });
}

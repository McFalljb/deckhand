// A web editor's side of the core-owned document (docs/programmable-ide/W01-ARCHITECTURE.md §6):
// the core sequences every batch (rev + 1 each); this client applies its own typing at once and
// sends it as doc_edit against the last revision it has, keeping one batch in flight. doc.snap
// gives the whole text, doc.patch another client's batch (transformed here over what is still
// unconfirmed), doc.ack the revision our batch got. Selection, scroll and IME marked text never
// leave the page; only committed text is sent.
//
// Texts here are JS strings and ops UTF-16 offsets; on the wire ops are UTF-8 byte offsets
// ([at, del, ins]), converted against the text each batch applies to.

export interface DocOp {
  at: number;
  del: number;
  ins: string;
}

export interface DocLink {
  run(command: object): Promise<{ ok: boolean; error?: string; data?: any }>;
  onJson(type: string, fn: (m: any) => void): () => void;
}

export const FLUSH_MS = 16; // a burst of typing goes as one batch at most this often
export const MAX_BATCH_BYTES = 1 << 20;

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

export function toWire(ops: readonly DocOp[], base: string): [number, number, string][] {
  return ops.map((o) => {
    const at = byteOffset(base, o.at);
    return [at, byteOffset(base, o.at + o.del) - at, o.ins];
  });
}

// Wire ops against base, or null when one is out of range or off a character boundary.
export function fromWire(ops: unknown, base: string): DocOp[] | null {
  if (!Array.isArray(ops)) return null;
  const out: DocOp[] = [];
  for (const o of ops) {
    if (!Array.isArray(o) || typeof o[0] !== "number" || typeof o[1] !== "number" || typeof o[2] !== "string") return null;
    const at = charIndex(base, o[0]);
    const end = charIndex(base, o[0] + o[1]);
    if (at < 0 || end < at) return null;
    out.push({ at, del: end - at, ins: o[2] });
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

// One op turning a into b (their common ends kept), never splitting a surrogate pair; [] if equal.
export function diffOp(a: string, b: string): DocOp[] {
  if (a === b) return [];
  let p = 0;
  const max = Math.min(a.length, b.length);
  while (p < max && a.charCodeAt(p) === b.charCodeAt(p)) p++;
  if (p > 0 && hi(a.charCodeAt(p - 1))) p--;
  let q = 0;
  while (q < max - p && a.charCodeAt(a.length - 1 - q) === b.charCodeAt(b.length - 1 - q)) q++;
  if (q > 0 && hi(a.charCodeAt(a.length - q - 1))) q--;
  return [{ at: p, del: a.length - q - p, ins: b.slice(p, b.length - q) }];
}

// Where position p of the text before ops lands after them. after: at an insertion right at p,
// land past it (else before).
export function mapPos(p: number, ops: readonly DocOp[], after: boolean): number {
  let delta = 0;
  for (const o of ops) {
    if (o.at > p) break;
    if (o.at === p) {
      if (o.del === 0 && !after) break;
      return o.del === 0 ? p + delta + o.ins.length : p + delta + (after ? o.ins.length : 0);
    }
    if (o.at + o.del <= p) delta += o.ins.length - o.del;
    else return o.at + delta + o.ins.length; // inside a deleted range
  }
  return p + delta;
}

// a (against the same text as b) rewritten to apply after b: b's deletions taken out of a's, b's
// insertions kept (a deletion around one is split), a's insertion before b's at the same place
// when aFirst. The result is sorted and non-overlapping.
export function transform(a: readonly DocOp[], b: readonly DocOp[], aFirst: boolean): DocOp[] {
  const out: DocOp[] = [];
  for (const o of a) {
    out.push({ at: mapPos(o.at, b, !aFirst), del: 0, ins: o.ins });
    // the surviving pieces of o's deletion [o.at, o.at + o.del)
    let cuts: [number, number][] = [[o.at, o.at + o.del]];
    for (const x of b) {
      const next: [number, number][] = [];
      for (const [s, e] of cuts) {
        if (x.del > 0) {
          const xs = x.at, xe = x.at + x.del;
          if (xe <= s || xs >= e) next.push([s, e]);
          else {
            if (xs > s) next.push([s, xs]);
            if (xe < e) next.push([xe, e]);
          }
        } else if (x.at > s && x.at < e) next.push([s, x.at], [x.at, e]);
        else next.push([s, e]);
      }
      cuts = next;
    }
    for (const [s, e] of cuts) {
      if (e <= s) continue;
      const ms = mapPos(s, b, true);
      out.push({ at: ms, del: e - s, ins: "" });
    }
  }
  // merge touching ops (an insertion and the deletion that starts where it is)
  const sorted = out.filter((o) => o.del > 0 || o.ins).sort((x, y) => x.at - y.at || (x.del === 0 && y.del > 0 ? -1 : x.del > 0 && y.del === 0 ? 1 : 0)); // stable: a's order kept
  const merged: DocOp[] = [];
  for (const o of sorted) {
    const last = merged[merged.length - 1];
    if (last && last.at + last.del === o.at) merged[merged.length - 1] = { at: last.at, del: last.del + o.del, ins: last.ins + o.ins };
    else merged.push({ ...o });
  }
  return merged;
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
  disk: string; // the disk's hash for an explicit Overwrite ("missing" when the file went)
}

export interface DocRow {
  id: number;
  rev?: number;
  saved_rev?: number;
  dirty?: boolean;
  conflict?: boolean;
  readonly?: boolean;
}

export class DocClient {
  docId = 0;
  rev = 0; // the last revision the core confirmed (snap, patch or our ack)
  savedRev = 0;
  confirmed = ""; // the text at rev
  sent: string | null = null; // confirmed + our batch in flight
  pending: DocOp[] | null = null; // that batch, against confirmed
  local = ""; // what the page shows: sent (or confirmed) + typing not sent yet
  eol = "\n";
  readonly = false;
  loading = true;
  composing = false;
  conflict: DocConflict | null = null;
  error = "";
  selection: [number, number] = [0, 0];
  // counters (tests and the inspector): batches sent, remote patches taken, re-snaps
  readonly counts = { sent: 0, patches: 0, acks: 0, snaps: 0, resnaps: 0 };
  private flushTimer: ReturnType<typeof setTimeout> | null = null;
  private saveAfterAck: { overwrite?: string } | null = null;
  private snapParts: string[] = [];
  private offs: (() => void)[] = [];
  private listeners = new Set<() => void>();
  private readonly link: DocLink;
  private readonly target: { tabId?: number; docId?: number; path?: string };

  constructor(link: DocLink, target: { tabId?: number; docId?: number; path?: string }) {
    this.link = link;
    this.target = target;
    this.offs.push(
      link.onJson("doc.snap", (m) => this.onSnap(m)),
      link.onJson("doc.patch", (m) => this.onPatch(m)),
      link.onJson("doc.ack", (m) => this.onAck(m)),
    );
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }
  private changed(): void {
    for (const fn of this.listeners) fn();
  }

  dispose(): void {
    this.flushNow(); // unsent typing goes before the page lets go
    if (this.flushTimer) clearTimeout(this.flushTimer);
    for (const off of this.offs) off();
    this.offs = [];
  }

  get dirty(): boolean {
    return this.local !== this.confirmed || this.sent !== null || this.rev !== this.savedRev;
  }

  async open(): Promise<boolean> {
    this.loading = true;
    const t = this.target;
    const cmd: Record<string, unknown> = { type: "doc_open", attach: true };
    if (t.tabId) cmd.tab_id = t.tabId;
    else if (t.docId) cmd.doc_id = t.docId;
    else cmd.path = t.path ?? "";
    const r = await this.link.run(cmd);
    if (!r.ok) {
      this.error = r.error || "Could not open the document";
      this.loading = false;
      this.changed();
      return false;
    }
    this.docId = Number(r.data?.doc_id) || this.docId;
    if (typeof r.data?.saved_rev === "number") this.savedRev = r.data.saved_rev;
    this.changed();
    return true;
  }

  private mine(m: any): boolean {
    if (!m) return false;
    const d = Number(m.doc);
    if (this.docId) return d === this.docId;
    return this.loading; // the snap that answers our open can come before its result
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
    this.docId ||= Number(m.doc);
    this.counts.snaps++;
    // our unconfirmed typing goes again on the new text as one batch, at the same places
    const mineOps = diffOp(this.confirmed, this.local);
    const wasLoading = this.loading;
    this.confirmed = text;
    this.rev = Number(m.rev) || 0;
    if (typeof m.saved_rev === "number") this.savedRev = m.saved_rev;
    else if (wasLoading) this.savedRev = this.rev;
    if (typeof m.eol === "string") this.eol = m.eol;
    if (typeof m.readonly === "boolean") this.readonly = m.readonly;
    this.sent = null;
    this.pending = null;
    this.local = wasLoading || !mineOps.length ? text : applyOps(text, clamp(mineOps, text.length));
    this.selection = [Math.min(this.selection[0], this.local.length), Math.min(this.selection[1], this.local.length)];
    this.loading = false;
    this.changed();
    this.scheduleFlush();
  }

  private resnap(): void {
    this.counts.resnaps++;
    this.sent = null;
    this.pending = null;
    void this.link.run({ type: "doc_open", doc_id: this.docId, attach: true });
  }

  private onPatch(m: any): void {
    if (!this.docId || Number(m?.doc) !== this.docId) return;
    const rev = Number(m.rev);
    if (!(rev > this.rev)) return; // one we have
    if (rev !== this.rev + 1) return this.resnap(); // a gap
    const r = fromWire(m.ops, this.confirmed);
    if (!r) return this.resnap();
    this.counts.patches++;
    // confirmed' = confirmed + r; our batch and our unsent typing move over r, r over them
    const typed = diffOp(this.sent ?? this.confirmed, this.local);
    this.confirmed = applyOps(this.confirmed, r);
    this.rev = rev;
    let r1: DocOp[] = r;
    if (this.pending && this.sent !== null) {
      r1 = transform(r, this.pending, true);
      this.pending = transform(this.pending, r, false);
      this.sent = applyOps(this.confirmed, this.pending);
    }
    const r2 = transform(r1, typed, true);
    this.local = applyOps(this.sent ?? this.confirmed, transform(typed, r1, false));
    this.selection = [mapPos(this.selection[0], r2, false), mapPos(this.selection[1], r2, false)];
    this.changed();
  }

  private onAck(m: any): void {
    if (!this.docId || Number(m?.doc) !== this.docId || this.sent === null) return;
    this.takeAck(Number(m.rev));
  }

  private takeAck(rev: number): void {
    if (this.sent === null || !(rev > this.rev)) return;
    if (rev !== this.rev + 1) return this.resnap();
    this.counts.acks++;
    this.confirmed = this.sent;
    this.rev = rev;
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

  // The page's text changed (typing, paste, cut): selection is where the caret is now.
  edit(text: string, selection?: [number, number]): boolean {
    if (this.readonly || this.loading) return false;
    this.local = text;
    if (selection) this.selection = selection;
    this.changed();
    this.scheduleFlush();
    return true;
  }

  setComposing(on: boolean): void {
    this.composing = on;
    if (!on) this.scheduleFlush();
  }

  private scheduleFlush(): void {
    if (this.flushTimer || this.sent !== null || this.composing || this.local === this.confirmed) return;
    this.flushTimer = setTimeout(() => {
      this.flushTimer = null;
      this.flushNow();
    }, FLUSH_MS);
  }

  // Sends the typing now (one batch in flight at most; IME marked text never).
  flushNow(): void {
    if (this.flushTimer) clearTimeout(this.flushTimer);
    this.flushTimer = null;
    if (this.sent !== null || this.composing || this.loading || !this.docId || this.local === this.confirmed) return;
    const ops = diffOp(this.confirmed, this.local);
    const wire = toWire(ops, this.confirmed);
    if (wire.reduce((n, o) => n + o[2].length * 3, 0) > MAX_BATCH_BYTES) {
      this.error = "That edit is too large to send at once";
      this.changed();
      return;
    }
    this.sent = this.local;
    this.pending = ops;
    this.counts.sent++;
    const base = this.rev;
    void this.link.run({ type: "doc_edit", doc_id: this.docId, base_rev: base, ops: wire }).then((r) => {
      if (r.ok) this.takeAck(Number(r.data?.rev));
      else if (r.error === "stale_base") this.resnap();
      else if (this.sent !== null && this.rev === base) {
        // refused (readonly, too large): the text stays as typed, nothing is confirmed
        this.error = r.error || "The edit was not taken";
        this.sent = null;
        this.pending = null;
        this.changed();
      }
    });
  }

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
    } else if (r.error === "conflict") {
      this.conflict = { disk: String(r.data?.disk?.hash ?? r.data?.disk ?? "missing") };
    } else this.error = r.error || "Could not save";
    this.changed();
    return r.ok;
  }

  async reload(): Promise<void> {
    const r = await this.link.run({ type: "doc_reload", doc_id: this.docId, confirm: this.dirty || undefined });
    if (r.ok) {
      this.conflict = null;
      // the core's batch (or snap) replaces our typing: none of it goes again
      this.local = this.sent ?? this.confirmed;
    } else this.error = r.error || "Could not reload";
    this.changed();
  }

  async keep(): Promise<void> {
    const r = await this.link.run({ type: "doc_keep", doc_id: this.docId });
    if (r.ok) this.conflict = null;
    else this.error = r.error || "Could not keep this version";
    this.changed();
  }

  overwrite(): Promise<boolean> {
    return this.save(this.conflict?.disk ?? "missing");
  }

  async compare(): Promise<DiffLine[] | null> {
    const r = await this.link.run({ type: "doc_compare", doc_id: this.docId, against: "disk" });
    if (!r.ok || typeof r.data?.text !== "string") {
      this.error = r.error || "Could not compare";
      this.changed();
      return null;
    }
    return lineDiff(r.data.text, this.local);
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
    if (row.conflict && !this.conflict) (this.conflict = { disk: "" }), (changed = true);
    if (row.conflict === false && this.conflict && this.conflict.disk === "") (this.conflict = null), (changed = true);
    if (typeof row.saved_rev === "number" && row.saved_rev > this.savedRev && row.saved_rev <= this.rev) (this.savedRev = row.saved_rev), (changed = true);
    if (typeof row.readonly === "boolean" && row.readonly !== this.readonly) (this.readonly = row.readonly), (changed = true);
    if (changed) this.changed();
  }
}

function clamp(ops: DocOp[], len: number): DocOp[] {
  return ops.map((o) => {
    const at = Math.min(o.at, len);
    return { at, del: Math.max(0, Math.min(o.del, len - at)), ins: o.ins };
  });
}

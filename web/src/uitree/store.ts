// The browser's copy of the UI tree: the ui.full / ui.patch codec and the all-or-nothing applier,
// mirroring src/uiir (codec.odin's decoder and canonical encoder, diff.odin's tree_apply and
// tree_diff, validate.odin's uiir_check) so both ends agree byte for byte on the golden vectors in
// tests/ui-wire/v1/. Then UiTreeClient: the ui.* conversation on the link's channel 0 (§3.4).
//
// Decoding reads any key order, ignores keys it does not know (the wire only grows) and refuses wrong
// types, out-of-range numbers and integers outside ±(2^53 - 1). From text (decodeFullText,
// decodePatchText) it tells integers from floats as Odin's JSON does; from an object JSON.parse
// already made (what link.ts hands a listener) an integral float counts as an integer.
// A refused message changes nothing.

import {
  API_REVISION, DIR_NAMES, EVENT_NAMES, FLAG, FLAG_NAMES, IR_WIRE, MAX_ACTIONS, MAX_DEPTH, MAX_NODES, MAX_NODES_PER_COMPONENT,
  MAX_SAFE_INT, MAX_STRINGS, MAX_TEXT, MAX_U16, MAX_U32, NATIVE_KIND_NAMES, NODE_KIND_NAMES, PROFILE_NAMES, SIZE_KIND_NAMES,
  SURFACE_KIND_NAMES, REVEAL_HOVER, REVEAL_REFUSED, TINT_MAX, TRUST_NAMES, ACTION_KIND, emptyFields, eventAction,
  type EventKind, type NodeFields, type PatchOp, type Profile, type Size, type UiAction, type UiDiag, type UiNode, type UiPatch,
  type UiProvider, type UiTheme, type UiTree, type UiViewport,
} from "./types.ts";

// ---- strings: UTF-8 length and order ----

// UTF-8 bytes in s, or -1 when s holds a lone surrogate (not UTF-8: Odin's str_ok refuses it).
export function utf8Len(s: string): number {
  let n = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff) {
      const d = s.charCodeAt(i + 1);
      if (!(d >= 0xdc00 && d <= 0xdfff)) return -1;
      n += 4;
      i++;
    } else if (c >= 0xdc00 && c <= 0xdfff) return -1;
    else n += 3;
  }
  return n;
}

// Compares as UTF-8 bytes do (code point order): Odin's string <.
export function cmpBytes(a: string, b: string): number {
  let i = 0, j = 0;
  while (i < a.length && j < b.length) {
    const x = a.codePointAt(i)!, y = b.codePointAt(j)!;
    if (x !== y) return x < y ? -1 : 1;
    i += x > 0xffff ? 2 : 1;
    j += y > 0xffff ? 2 : 1;
  }
  return i < a.length ? 1 : j < b.length ? -1 : 0;
}

const strOk = (s: string) => {
  const n = utf8Len(s);
  return n >= 0 && n <= MAX_TEXT;
};

// ---- JSON: a strict parser that keeps integers apart from floats ----

// A number written with a fraction or exponent (json.Float in Odin).
export class JFloat {
  readonly v: number;
  constructor(v: number) {
    this.v = v;
  }
}
type JVal = null | boolean | number | JFloat | string | JVal[] | { [k: string]: JVal };

const JSON_MAX_DEPTH = 64; // jsonguard.MAX_DEPTH

// False when JSON text s has an integer literal outside ±MAX_SAFE_INT (codec.odin's ints_safe):
// skips strings; literals with a fraction or exponent are the float rules'.
export function intsSafe(s: string): boolean {
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c === 0x22) {
      for (i++; i < s.length && s.charCodeAt(i) !== 0x22; i++) if (s.charCodeAt(i) === 0x5c) i++;
    } else if (c >= 0x30 && c <= 0x39) {
      const start = i;
      while (i < s.length && s.charCodeAt(i) >= 0x30 && s.charCodeAt(i) <= 0x39) i++;
      if (i < s.length && (s[i] === "." || s[i] === "e" || s[i] === "E")) {
        while (i < s.length && "0123456789.eE+-".includes(s[i])) i++;
      } else {
        if (i - start > 16) return false;
        if (Number(s.slice(start, i)) > MAX_SAFE_INT) return false;
      }
      i--;
    }
  }
  return true;
}

export function parseJson(s: string): JVal {
  let i = 0;
  const fail = (what: string): never => {
    throw new DecodeError(`not JSON (${what} at ${i})`);
  };
  const ws = () => {
    while (i < s.length && (s[i] === " " || s[i] === "\t" || s[i] === "\n" || s[i] === "\r")) i++;
  };
  const value = (depth: number): JVal => {
    ws();
    const c = s[i];
    if (c === "{" || c === "[") {
      if (depth >= JSON_MAX_DEPTH) fail("nested too deep");
      i++;
      ws();
      if (c === "[") {
        const a: JVal[] = [];
        if (s[i] === "]") return i++, a;
        for (;;) {
          a.push(value(depth + 1));
          ws();
          if (s[i] === ",") i++;
          else if (s[i] === "]") return i++, a;
          else fail("an array");
        }
      }
      const o: { [k: string]: JVal } = Object.create(null);
      if (s[i] === "}") return i++, o;
      for (;;) {
        ws();
        if (s[i] !== '"') fail("a key");
        const k = str();
        ws();
        if (s[i++] !== ":") fail("a colon");
        o[k] = value(depth + 1);
        ws();
        if (s[i] === ",") i++;
        else if (s[i] === "}") return i++, o;
        else fail("an object");
      }
    }
    if (c === '"') return str();
    if (s.startsWith("true", i)) return (i += 4), true;
    if (s.startsWith("false", i)) return (i += 5), false;
    if (s.startsWith("null", i)) return (i += 4), null;
    const m = /^-?(?:0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/.exec(s.slice(i, i + 400));
    if (!m) return fail("a value");
    i += m[0].length;
    const n = Number(m[0]);
    return m[1] !== undefined || m[2] !== undefined ? new JFloat(n) : n === 0 ? 0 : n;
  };
  const str = (): string => {
    i++;
    let out = "";
    let start = i;
    for (;;) {
      if (i >= s.length) fail("an unterminated string");
      const c = s.charCodeAt(i);
      if (c === 0x22) {
        out += s.slice(start, i++);
        return out;
      }
      if (c < 0x20) fail("a control character in a string");
      if (c !== 0x5c) {
        i++;
        continue;
      }
      out += s.slice(start, i);
      const e = s[i + 1];
      i += 2;
      switch (e) {
        case '"': out += '"'; break;
        case "\\": out += "\\"; break;
        case "/": out += "/"; break;
        case "b": out += "\b"; break;
        case "f": out += "\f"; break;
        case "n": out += "\n"; break;
        case "r": out += "\r"; break;
        case "t": out += "\t"; break;
        case "u": {
          const h = s.slice(i, i + 4);
          if (!/^[0-9a-fA-F]{4}$/.test(h)) fail("a \\u escape");
          out += String.fromCharCode(parseInt(h, 16));
          i += 4;
          break;
        }
        default:
          fail("an escape");
      }
      start = i;
    }
  };
  const v = value(0);
  ws();
  if (i !== s.length) fail("trailing text");
  return v;
}

// An object JSON.parse made: the same refusals intsSafe and the depth guard give the text.
function objectSafe(v: unknown, depth = 0): boolean {
  if (typeof v === "number") return !Number.isInteger(v) || Number.isSafeInteger(v);
  if (typeof v !== "object" || v === null) return true;
  if (depth >= JSON_MAX_DEPTH) return false;
  for (const x of Array.isArray(v) ? v : Object.values(v)) if (!objectSafe(x, depth + 1)) return false;
  return true;
}

// ---- canonical encoding (codec.odin's writers) ----

const isObj = (v: unknown): v is { [k: string]: JVal } => typeof v === "object" && v !== null && !Array.isArray(v) && !(v instanceof JFloat);
const has = (o: object, k: string) => Object.prototype.hasOwnProperty.call(o, k);

export function writeStr(s: string): string {
  let out = '"';
  let start = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0x20 && c !== 0x22 && c !== 0x5c) continue;
    out += s.slice(start, i);
    start = i + 1;
    switch (c) {
      case 0x22: out += '\\"'; break;
      case 0x5c: out += "\\\\"; break;
      case 0x08: out += "\\b"; break;
      case 0x09: out += "\\t"; break;
      case 0x0a: out += "\\n"; break;
      case 0x0c: out += "\\f"; break;
      case 0x0d: out += "\\r"; break;
      default: out += "\\u" + c.toString(16).padStart(4, "0");
    }
  }
  return out + s.slice(start) + '"';
}

// x in Odin's strconv 'g' with the shortest digits (-1 precision) for an f32 (bits 32) or f64.
export function formatFloat(x: number, bits: 32 | 64): string {
  if (x === 0) return Object.is(x, -0) ? "-0" : "0";
  const neg = x < 0;
  const a = Math.abs(x);
  let e = "";
  if (bits === 64) e = a.toExponential();
  else {
    for (let p = 1; p <= 9; p++) {
      e = a.toExponential(p - 1);
      if (Math.fround(Number(e)) === a) break;
    }
  }
  const [mant, ex] = e.split("e");
  let digits = mant.replace(".", "").replace(/0+$/, "");
  if (!digits) digits = "0";
  const exp = parseInt(ex, 10);
  const count = digits.length, dp = exp + 1;
  let out: string;
  if (exp < -4 || exp >= 6) {
    const ae = Math.abs(exp);
    out = digits[0] + (count > 1 ? "." + digits.slice(1) : "") + "e" + (exp < 0 ? "-" : "+") + (ae >= 100 ? String(ae) : String(ae).padStart(2, "0"));
  } else {
    const prec = Math.max(count - dp, 0);
    out = dp > 0 ? digits.slice(0, Math.min(count, dp)) + "0".repeat(Math.max(0, dp - count)) : "0";
    if (prec > 0) {
      const lead = Math.min(Math.max(-dp, 0), prec);
      const lo = Math.min(Math.max(dp, 0), count);
      const hi = Math.max(Math.min(count, dp + prec), lo);
      out += "." + "0".repeat(lead) + digits.slice(lo, hi) + "0".repeat(prec - lead - (hi - lo));
    }
  }
  return neg ? "-" + out : out;
}

// v as canonical JSON (keys sorted, no whitespace, shortest numbers): action args. Throws on a
// number that is not finite.
export function canonicalJson(v: unknown): string {
  if (v === null) return "null";
  if (typeof v === "boolean") return v ? "true" : "false";
  if (v instanceof JFloat || typeof v === "number") {
    const n = v instanceof JFloat ? v.v : v;
    if (!Number.isFinite(n)) throw new DecodeError("action args: a number that is not finite");
    return typeof v === "number" && Number.isInteger(v) ? String(v === 0 ? 0 : v) : formatFloat(n, 64);
  }
  if (typeof v === "string") return writeStr(v);
  if (Array.isArray(v)) return "[" + v.map(canonicalJson).join(",") + "]";
  if (typeof v === "object") {
    const o = v as Record<string, unknown>;
    return "{" + Object.keys(o).sort(cmpBytes).map((k) => writeStr(k) + ":" + canonicalJson(o[k])).join(",") + "}";
  }
  return "null";
}

const writeId = (id: string) => writeStr(id);

function writeSize(parts: string[], name: string, s: Size) {
  if (s.kind === "fit" && s.v === 0 && s.min === 0 && s.max === 0) return;
  const f: string[] = [];
  if (s.kind !== "fit") f.push(`"k":${writeStr(s.kind)}`);
  if (s.v !== 0) f.push(`"v":${formatFloat(s.v, 32)}`);
  if (s.min !== 0) f.push(`"min":${formatFloat(s.min, 32)}`);
  if (s.max !== 0) f.push(`"max":${formatFloat(s.max, 32)}`);
  parts.push(`"${name}":{${f.join(",")}}`);
}

// The node's fields from "k" on (write_node_body): kids given for ui.full, null in a put.
function writeNodeBody(n: NodeFields, parent: string, kids: readonly string[] | null): string {
  const p: string[] = [`"k":${writeStr(n.kind)}`];
  const u = (out: string[], name: string, v: number) => void (v !== 0 && out.push(`"${name}":${v}`));
  const s = (out: string[], name: string, v: string) => void (v !== "" && out.push(`"${name}":${writeStr(v)}`));
  s(p, "key", n.key);
  if (parent !== "0x0") p.push(`"p":${writeId(parent)}`);
  if (kids && kids.length) p.push(`"c":[${kids.map(writeId).join(",")}]`);
  u(p, "pv", n.provider);
  u(p, "cp", n.component);
  const l = n.layout;
  const l0 = [] as string[];
  writeSize(l0, "w", l.w);
  writeSize(l0, "h", l.h);
  if (l.pad.some((x) => x !== 0)) l0.push(`"pad":[${l.pad.join(",")}]`);
  u(l0, "gap", l.gap);
  if (l.dir !== "row") l0.push(`"dir":${writeStr(l.dir)}`);
  u(l0, "align", l.align);
  u(l0, "justify", l.justify);
  u(l0, "split", l.split);
  if (l0.length) p.push(`"l":{${l0.join(",")}}`);
  const st = n.style, s0: string[] = [];
  u(s0, "bg", st.bg);
  u(s0, "fg", st.fg);
  u(s0, "border", st.border);
  u(s0, "radius", st.radius);
  u(s0, "weight", st.weight);
  u(s0, "tone", st.tone);
  u(s0, "motion", st.motion);
  u(s0, "size", st.size);
  u(s0, "bg_alpha", st.bg_alpha);
  u(s0, "fg_alpha", st.fg_alpha);
  u(s0, "border_alpha", st.border_alpha);
  u(s0, "reveal", st.reveal);
  if (s0.length) p.push(`"s":{${s0.join(",")}}`);
  if (n.sem.role || n.sem.live || n.sem.label || n.sem.desc) {
    const m: string[] = [];
    u(m, "role", n.sem.role);
    s(m, "label", n.sem.label);
    s(m, "desc", n.sem.desc);
    u(m, "live", n.sem.live);
    p.push(`"sem":{${m.join(",")}}`);
  }
  if (n.focus.on || n.focus.order || n.focus.nav || n.focus.shortcut) {
    const f: string[] = [];
    if (n.focus.on) f.push(`"on":true`);
    if (n.focus.order) f.push(`"order":${n.focus.order}`);
    u(f, "nav", n.focus.nav);
    u(f, "shortcut", n.focus.shortcut ?? 0);
    p.push(`"f":{${f.join(",")}}`);
  }
  s(p, "t", n.text);
  s(p, "i", n.icon);
  if (n.events.some((r) => r !== 0)) {
    const e: string[] = [];
    EVENT_NAMES.forEach((name, i) => u(e, name, n.events[i] ?? 0));
    p.push(`"e":{${e.join(",")}}`);
  }
  if (n.surface.kind !== "none" || n.surface.view !== "0x0" || n.surface.vk !== 0) {
    const f = [`"k":${writeStr(n.surface.kind)}`];
    if (n.surface.view !== "0x0") f.push(`"view":${writeId(n.surface.view)}`);
    u(f, "vk", n.surface.vk);
    p.push(`"sf":{${f.join(",")}}`);
  }
  if (n.native !== "none") p.push(`"n":${writeStr(n.native)}`);
  if (n.flags) p.push(`"fl":[${FLAG_NAMES.filter((_, i) => n.flags & (1 << i)).map(writeStr).join(",")}]`);
  if (n.src.file || n.src.line || n.src.component) {
    const f: string[] = [];
    s(f, "file", n.src.file);
    u(f, "line", n.src.line);
    s(f, "component", n.src.component);
    p.push(`"src":{${f.join(",")}}`);
  }
  return p.join(",") + "}";
}

const writeAction = (a: UiAction | null) =>
  !a ? "null" : `{"id":${writeStr(a.id)}${a.args ? `,"args":${a.args}` : ""}${a.kind ? `,"kind":${a.kind}` : ""}}`;
const writeTheme = (hash: string, tokens: readonly (readonly [string, string])[]) =>
  `{"hash":${writeId(hash)},"tokens":{${tokens.map(([k, v]) => writeStr(k) + ":" + writeStr(v)).join(",")}}}`;
function writeDiag(provider: string, d: { component: string; file: string; line: number; level: number; text: string }) {
  let out = `{"provider":${writeStr(provider)}`;
  if (d.component) out += `,"component":${writeStr(d.component)}`;
  if (d.file) out += `,"file":${writeStr(d.file)}`;
  if (d.line) out += `,"line":${d.line}`;
  if (d.level) out += `,"level":${d.level}`;
  if (d.text) out += `,"text":${writeStr(d.text)}`;
  return out + "}";
}

export function encodeFull(t: UiTree): string {
  let w = `{"v":1,"type":"ui.full","gen":${t.gen}`;
  if (t.base) w += `,"base":${t.base}`;
  w += `,"view_rev":${t.viewRev},"api":${t.api},"profile":${writeStr(t.profile)},"theme":${writeTheme(t.theme.hash, t.theme.tokens)}`;
  if (t.root) w += `,"root":${writeId(t.root)}`;
  w += `,"nodes":[${t.order.map((id) => {
    const n = t.nodes.get(id)!;
    return `{"id":${writeId(id)},` + writeNodeBody(n, n.parent || "0x0", n.children);
  }).join(",")}]`;
  w += `,"actions":[${t.actions.slice(1).map(writeAction).join(",")}]`;
  w += `,"providers":[${t.providers.map((p) => `{"id":${writeStr(p.id)},"trust":${writeStr(p.trust)}${p.gen ? `,"gen":${p.gen}` : ""}${p.hash ? `,"hash":"${p.hash}"` : ""}}`).join(",")}]`;
  if (t.diags.length) w += `,"diags":[${t.diags.map((d) => writeDiag(t.providers[d.provider]?.id ?? "", d)).join(",")}]`;
  return w + `,"part":1,"parts":1}`;
}

export function encodePatch(p: UiPatch): string {
  const ops = p.ops.map((o) => {
    switch (o.op) {
      case "put": return `["put",${writeId(o.id)},{` + writeNodeBody(o.node, o.parent, null) + "]";
      case "kids": return `["kids",${writeId(o.id)},[${o.kids.map(writeId).join(",")}]]`;
      case "text": return `["text",${writeId(o.id)},${writeStr(o.text)}]`;
      case "del": return `["del",${writeId(o.id)}]`;
      case "act": return `["act",${o.index},${writeAction(o.id ? { id: o.id, args: o.args, kind: o.kind } : null)}]`;
      case "theme": return `["theme",${writeTheme(o.hash, o.tokens)}]`;
      case "diag": return `["diag",${writeDiag(o.provider, o)}]`;
    }
  });
  return `{"v":1,"type":"ui.patch","base":${p.base},"gen":${p.gen},"view_rev":${p.viewRev},"ops":[${ops.join(",")}]}`;
}

// ---- decoding ----

export class DecodeError extends Error {}
const fail = (msg: string): never => {
  throw new DecodeError(msg);
};

const asObj = (v: unknown, what: string) => (isObj(v) ? v : fail(`${what}: not an object`));
const asArr = (v: unknown, what: string) => (Array.isArray(v) ? (v as JVal[]) : fail(`${what}: not an array`));
const asStr = (v: unknown, what: string) => (typeof v === "string" ? v : fail(`${what}: not a string`));
function asUint(v: unknown, what: string, limit: number): number {
  if (typeof v !== "number" || !Number.isInteger(v) || v < 0 || v > limit) return fail(`${what}: not an integer in 0..${limit}`);
  return v === 0 ? 0 : v;
}
export function asId(v: unknown, what: string): string {
  const s = asStr(v, what);
  if (s.length < 3 || s.length > 18 || s[0] !== "0" || s[1] !== "x" || !/^[0-9a-fA-F]+$/.test(s.slice(2))) return fail(`${what}: not a 0x hex id`);
  return "0x" + BigInt(s).toString(16);
}
function asName<T extends string>(v: unknown, names: readonly T[], what: string): T {
  const s = asStr(v, what);
  return names.includes(s as T) ? (s as T) : fail(`${what}: unknown "${s}"`);
}
const F32_MAX = 3.4028234663852886e38;
function asF32(v: unknown, what: string): number {
  const x = v instanceof JFloat ? v.v : typeof v === "number" ? v : NaN;
  if (!Number.isFinite(x) || (v instanceof JFloat && Math.abs(x) > F32_MAX)) return fail(`${what}: not a finite number`);
  return Math.fround(x);
}
const need = (o: { [k: string]: JVal }, k: string) => (has(o, k) ? o[k] : fail(`"${k}" missing`));
const optUint = (o: { [k: string]: JVal }, k: string, limit: number) => (has(o, k) ? asUint(o[k], k, limit) : 0);
const optStr = (o: { [k: string]: JVal }, k: string) => (has(o, k) ? asStr(o[k], k) : "");

function parseMessage(msg: string | object, type: string): { [k: string]: JVal } {
  let v: unknown;
  if (typeof msg === "string") {
    if (!intsSafe(msg)) fail("an unsafe integer (outside ±(2^53 - 1))");
    v = parseJson(msg);
  } else {
    if (!objectSafe(msg)) fail("an unsafe integer (outside ±(2^53 - 1))");
    v = msg;
  }
  const o = asObj(v, "the message");
  if (asUint(need(o, "v"), "v", MAX_SAFE_INT) !== IR_WIRE) fail(`wire version is not ${IR_WIRE}`);
  const t = asStr(need(o, "type"), "type");
  if (t !== type) fail(`type "${t}", not "${type}"`);
  return o;
}

function readSize(l: { [k: string]: JVal }, key: string): Size {
  if (!has(l, key)) return { kind: "fit", v: 0, min: 0, max: 0 };
  const o = asObj(l[key], key);
  return {
    kind: has(o, "k") ? asName(o.k, SIZE_KIND_NAMES, "size k") : "fit",
    v: has(o, "v") ? asF32(o.v, "v") : 0,
    min: has(o, "min") ? asF32(o.min, "min") : 0,
    max: has(o, "max") ? asF32(o.max, "max") : 0,
  };
}

// A node's fields from a node object, and its "p" ("0x0" none).
function readNodeBody(o: { [k: string]: JVal }): { n: NodeFields; parent: string } {
  const n = emptyFields(asName(need(o, "k"), NODE_KIND_NAMES, "k"));
  n.key = optStr(o, "key");
  const parent = has(o, "p") ? asId(o.p, "p") : "0x0";
  n.provider = optUint(o, "pv", MAX_U16);
  n.component = optUint(o, "cp", MAX_U16);
  if (has(o, "l")) {
    const l = asObj(o.l, "l");
    let pad: [number, number, number, number] = [0, 0, 0, 0];
    if (has(l, "pad")) {
      const a = asArr(l.pad, "pad");
      if (a.length !== 4) fail("pad: not 4 numbers");
      pad = a.map((x) => asUint(x, "pad", MAX_U16)) as [number, number, number, number];
    }
    n.layout = {
      w: readSize(l, "w"),
      h: readSize(l, "h"),
      pad,
      gap: optUint(l, "gap", MAX_U16),
      dir: has(l, "dir") ? asName(l.dir, DIR_NAMES, "dir") : "row",
      align: optUint(l, "align", 255),
      justify: optUint(l, "justify", 255),
      split: optUint(l, "split", MAX_U32),
    };
  }
  if (has(o, "s")) {
    const st = asObj(o.s, "s");
    n.style = {
      bg: optUint(st, "bg", MAX_U16), fg: optUint(st, "fg", MAX_U16), border: optUint(st, "border", MAX_U16), radius: optUint(st, "radius", MAX_U16),
      weight: optUint(st, "weight", 255), tone: optUint(st, "tone", 255), motion: optUint(st, "motion", 255), size: optUint(st, "size", 255),
      bg_alpha: optUint(st, "bg_alpha", 255), fg_alpha: optUint(st, "fg_alpha", 255), border_alpha: optUint(st, "border_alpha", 255),
      reveal: optUint(st, "reveal", 255),
    };
  }
  if (has(o, "sem")) {
    const s = asObj(o.sem, "sem");
    n.sem = { role: optUint(s, "role", 255), label: optStr(s, "label"), desc: optStr(s, "desc"), live: optUint(s, "live", 255) };
  }
  if (has(o, "f")) {
    const f = asObj(o.f, "f");
    let on = false, order = 0;
    if (has(f, "on")) on = typeof f.on === "boolean" ? f.on : fail("f.on: not a boolean");
    if (has(f, "order")) {
      const x = f.order;
      order = typeof x === "number" && Number.isInteger(x) && x >= -32768 && x <= 32767 ? x : fail("f.order: not an i16");
    }
    n.focus = { on, order, nav: optUint(f, "nav", 255) };
    if (has(f, "shortcut")) n.focus.shortcut = optUint(f, "shortcut", 255);
  }
  n.text = optStr(o, "t");
  n.icon = optStr(o, "i");
  if (has(o, "e")) {
    const e = asObj(o.e, "e");
    n.events = EVENT_NAMES.map((name) => optUint(e, name, MAX_ACTIONS));
  }
  if (has(o, "sf")) {
    const sf = asObj(o.sf, "sf");
    n.surface = {
      kind: asName(need(sf, "k"), SURFACE_KIND_NAMES, "sf.k"),
      view: has(sf, "view") ? asId(sf.view, "sf.view") : "0x0",
      vk: optUint(sf, "vk", 255),
    };
  }
  if (has(o, "n")) n.native = asName(o.n, NATIVE_KIND_NAMES, "n");
  if (has(o, "fl")) for (const x of asArr(o.fl, "fl")) n.flags |= FLAG[asName(x, FLAG_NAMES, "fl")];
  if (has(o, "src")) {
    const src = asObj(o.src, "src");
    n.src = { file: optStr(src, "file"), line: optUint(src, "line", MAX_U32), component: optStr(src, "component") };
  }
  return { n, parent };
}

function readAction(v: JVal): UiAction | null {
  if (v === null) return null;
  const o = asObj(v, "action");
  const id = asStr(need(o, "id"), "action id");
  if (id === "") fail("an action with an empty id");
  return { id, args: has(o, "args") ? canonicalJson(o.args) : "", kind: optUint(o, "kind", 255) };
}

function readTheme(v: JVal): UiTheme {
  const o = asObj(v, "theme");
  const hash = asId(need(o, "hash"), "theme hash");
  const toks = asObj(need(o, "tokens"), "theme tokens");
  const keys = Object.keys(toks);
  if (keys.length > MAX_U16) fail("theme: too many tokens");
  const tokens = keys.map((k) => [k, asStr(toks[k], "token value")] as const).sort((a, b) => cmpBytes(a[0], b[0]));
  return { hash, tokens };
}

function readDiag(v: JVal) {
  const o = asObj(v, "diag");
  return {
    provider: asStr(need(o, "provider"), "diag provider"),
    component: optStr(o, "component"),
    file: optStr(o, "file"),
    line: optUint(o, "line", MAX_U32),
    level: optUint(o, "level", 255),
    text: optStr(o, "text"),
  };
}

// ---- the working tree (diff.odin's indices as object links) ----

// One node while a tree is decoded or patched: its parent and the chain of children it lists.
interface W {
  id: string;
  f: NodeFields;
  parent: W | null;
  kids: W[];
  dead: boolean;
  prev: UiNode | null; // the committed node it came from (kept when nothing under it changed)
}
interface Work {
  gen: number;
  base: number;
  viewRev: number;
  api: number;
  profile: Profile;
  root: W | null;
  all: W[]; // every node in array order (dead ones too, while patching)
  actions: (UiAction | null)[];
  providers: UiProvider[];
  diags: UiDiag[];
  theme: UiTheme;
}

const nodeStrBytes = (f: NodeFields) => [f.key, f.sem.label, f.sem.desc, f.text, f.icon, f.src.file, f.src.component].reduce((n, s) => n + Math.max(0, utf8Len(s)), 0);

function treeBytes(w: Work, nodes: Iterable<W>): number {
  let n = 0;
  const add = (s: string) => void (n += Math.max(0, utf8Len(s)));
  for (const [k, v] of w.theme.tokens) add(k), add(v);
  for (const a of w.actions) if (a) add(a.id), add(a.args);
  for (const p of w.providers) add(p.id);
  for (const d of w.diags) add(d.component), add(d.file), add(d.text);
  for (const x of nodes) n += nodeStrBytes(x.f);
  return n;
}

// node_fields_check: "" when a node's own fields are fine.
function fieldsCheck(w: Work, n: NodeFields): string {
  if (n.kind === "none") return "a node without a kind";
  if (n.provider >= w.providers.length) return "a node's provider is unknown";
  const ntok = w.theme.tokens.length;
  if (n.style.bg > ntok || n.style.fg > ntok || n.style.border > ntok || n.style.radius > ntok) return "a token not in the theme";
  for (const [a, tok] of [[n.style.bg_alpha, n.style.bg], [n.style.fg_alpha, n.style.fg], [n.style.border_alpha, n.style.border]]) {
    if (a !== 0 && (a > TINT_MAX || tok === 0)) return "a tint out of 1..99 or without its token";
  }
  if (n.style.reveal > REVEAL_HOVER) return "an unknown reveal";
  if (n.style.reveal && REVEAL_REFUSED.has(n.kind)) return "a reveal on a kind that cannot take it";
  for (const r of n.events) if (r !== 0 && (r >= w.actions.length || !w.actions[r])) return "an event names no action";
  for (const f of [n.layout.w.v, n.layout.w.min, n.layout.w.max, n.layout.h.v, n.layout.h.min, n.layout.h.max]) if (!Number.isFinite(f)) return "a size is not finite";
  if ((n.kind === "surface") !== (n.surface.kind !== "none")) return "a surface kind on a node that is not a surface (or none on one)";
  if (n.kind !== "surface" && (n.surface.view !== "0x0" || n.surface.vk !== 0)) return "a surface view on a node that is not a surface";
  if ((n.kind === "native") !== (n.native !== "none")) return "a native kind on a node that is not native (or none on one)";
  if (n.kind === "native" && w.providers[n.provider].trust !== "bundled" && w.providers[n.provider].trust !== "user") return "a native node from an untrusted provider";
  if (n.flags & FLAG.mirror && n.kind !== "surface") return "a mirror flag on a node that is not a surface";
  const elide = n.flags & (FLAG.elide_end | FLAG.elide_middle);
  if (elide && (n.kind !== "text" || elide === (FLAG.elide_end | FLAG.elide_middle))) return "invalid text elision";
  if (n.flags & FLAG.end_sheet && n.kind !== "dialog") return "end sheet is not a dialog";
  if (n.flags >= 1 << FLAG_NAMES.length) return "an unknown flag";
  return "";
}

// uiir_check over a working tree whose `all` are the live nodes: "" or what is wrong.
function checkWork(w: Work): string {
  if (w.api !== API_REVISION) return `api ${w.api}, not ${API_REVISION}`;
  if (!PROFILE_NAMES.includes(w.profile)) return "an unknown profile";
  if (w.gen > MAX_SAFE_INT || w.base > MAX_SAFE_INT || w.viewRev > MAX_SAFE_INT) return "a generation or revision over MAX_SAFE_INT";
  if (w.actions.length < 1 || w.actions[0] !== null) return "action 0 is not the zero sentinel";
  if (w.all.length > MAX_NODES) return "nodes over MAX_NODES";
  if (w.actions.length - 1 > MAX_ACTIONS) return "actions over MAX_ACTIONS";
  if (treeBytes(w, w.all) > MAX_STRINGS) return "strings over MAX_STRINGS";
  if (w.providers.length > MAX_U16 || w.theme.tokens.length > MAX_U16) return "too many providers or tokens";
  const pids = new Set<string>();
  for (const [i, p] of w.providers.entries()) {
    if (!strOk(p.id) || p.id === "") return `provider ${i}: a bad id`;
    if (!TRUST_NAMES.includes(p.trust)) return `provider ${i}: an unknown trust`;
    if (p.gen > MAX_SAFE_INT) return `provider ${i}: a generation over MAX_SAFE_INT`;
    if (pids.has(p.id)) return `provider "${p.id}" twice`;
    pids.add(p.id);
  }
  for (const [i, [name, value]] of w.theme.tokens.entries()) {
    if (!strOk(name) || !strOk(value) || name === "") return `token ${i + 1}: a bad string`;
    if (i > 0 && cmpBytes(w.theme.tokens[i - 1][0], name) >= 0) return "theme tokens not sorted by name (or a name twice)";
  }
  for (const [i, a] of w.actions.entries()) if (a && (!strOk(a.id) || !strOk(a.args) || a.id === "")) return `action ${i}: a bad string`;
  if (w.actions.length > 1 && w.actions[w.actions.length - 1] === null) return "a trailing cleared action";
  for (const [i, d] of w.diags.entries()) {
    if (d.provider >= w.providers.length) return `diagnostic ${i}: an unknown provider`;
    if (!strOk(d.component) || !strOk(d.file) || !strOk(d.text)) return `diagnostic ${i}: a bad string`;
  }
  if ((w.root === null) !== (w.all.length === 0)) return "the root is missing or out of range";
  if (w.root && w.root.parent) return "the root has a parent";
  const ids = new Set<string>();
  const views = new Set<string>();
  const perComponent = new Map<number, number>();
  for (const x of w.all) {
    const n = x.f;
    if (x.id === "0x0") return "a node with id 0";
    if (ids.has(x.id)) return `node id ${x.id} twice`;
    ids.add(x.id);
    if ([n.key, n.text, n.icon, n.sem.label, n.sem.desc, n.src.file, n.src.component].some((s) => !strOk(s))) return `node ${x.id}: a string over MAX_TEXT or not UTF-8`;
    const msg = fieldsCheck(w, n);
    if (msg) return `node ${x.id}: ${msg}`;
    if (n.kind === "surface" && !(n.flags & FLAG.mirror)) {
      const v = n.surface.vk + ":" + n.surface.view;
      if (views.has(v)) return `node ${x.id}: two interactive surfaces for view ${n.surface.view}`;
      views.add(v);
    }
    if (n.component !== 0) {
      const k = n.provider * 65536 + n.component;
      const c = (perComponent.get(k) ?? 0) + 1;
      if (c > MAX_NODES_PER_COMPONENT) return "nodes over MAX_NODES_PER_COMPONENT";
      perComponent.set(k, c);
    }
  }
  if (!w.root) return "";
  // the structure: from the root along the child lists, each child naming its lister as its parent
  const seen = new Set<W>([w.root]);
  const stack: [W, number][] = [[w.root, 1]];
  while (stack.length) {
    const [x, depth] = stack.pop()!;
    if (depth > MAX_DEPTH) return `node ${x.id}: deeper than MAX_DEPTH`;
    for (const c of x.kids) {
      if (seen.has(c)) return `a cycle: node ${c.id} is reached twice`;
      if (c.parent !== x) return `node ${c.id}: its parent is not the node listing it`;
      seen.add(c);
      stack.push([c, depth + 1]);
    }
  }
  if (seen.size !== w.all.length) for (const x of w.all) if (!seen.has(x)) return `node ${x.id}: an orphan (not reachable from the root)`;
  return "";
}

function sameSize(a: Size, b: Size) {
  return a.kind === b.kind && a.v === b.v && a.min === b.min && a.max === b.max;
}
// node_strip equality: every field but the links and strings.
function sameStripped(a: NodeFields, b: NodeFields): boolean {
  const la = a.layout, lb = b.layout, sa = a.style, sb = b.style;
  return (
    a.kind === b.kind && a.provider === b.provider && a.component === b.component &&
    sameSize(la.w, lb.w) && sameSize(la.h, lb.h) && la.pad.every((x, i) => x === lb.pad[i]) && la.gap === lb.gap && la.dir === lb.dir &&
    la.align === lb.align && la.justify === lb.justify && la.split === lb.split &&
    sa.bg === sb.bg && sa.fg === sb.fg && sa.border === sb.border && sa.radius === sb.radius && sa.weight === sb.weight && sa.size === sb.size && sa.tone === sb.tone && sa.motion === sb.motion &&
    sa.bg_alpha === sb.bg_alpha && sa.fg_alpha === sb.fg_alpha && sa.border_alpha === sb.border_alpha && sa.reveal === sb.reveal &&
    a.sem.role === b.sem.role && a.sem.live === b.sem.live &&
    a.focus.on === b.focus.on && a.focus.order === b.focus.order && a.focus.nav === b.focus.nav && (a.focus.shortcut ?? 0) === (b.focus.shortcut ?? 0) &&
    EVENT_NAMES.every((_, i) => (a.events[i] ?? 0) === (b.events[i] ?? 0)) &&
    a.surface.kind === b.surface.kind && a.surface.view === b.surface.view && a.surface.vk === b.surface.vk &&
    a.native === b.native && a.flags === b.flags && a.src.line === b.src.line
  );
}
function sameStrs(a: NodeFields, b: NodeFields, withText: boolean): boolean {
  return a.key === b.key && a.sem.label === b.sem.label && a.sem.desc === b.sem.desc && a.icon === b.icon && a.src.file === b.src.file && a.src.component === b.src.component && (!withText || a.text === b.text);
}
export const sameNodeFields = (a: NodeFields, b: NodeFields) => sameStripped(a, b) && sameStrs(a, b, true);
const sameAction = (a: UiAction | null | undefined, b: UiAction | null | undefined) => (a?.id ?? "") === (b?.id ?? "") && (a?.args ?? "") === (b?.args ?? "") && (a?.kind ?? 0) === (b?.kind ?? 0);
const sameDiag = (a: UiDiag, b: UiDiag) => a.provider === b.provider && a.level === b.level && a.line === b.line && a.component === b.component && a.file === b.file && a.text === b.text;
const sameTheme = (a: UiTheme, b: UiTheme) => a.hash === b.hash && a.tokens.length === b.tokens.length && a.tokens.every(([k, v], i) => k === b.tokens[i][0] && v === b.tokens[i][1]);
const sameProvider = (a: UiProvider, b: UiProvider) => a.id === b.id && a.trust === b.trust && a.gen === b.gen && a.hash === b.hash;

// The committed tree from a checked working tree: nodes in `order`, an unchanged subtree's UiNode
// objects kept (post-order: a node is kept only when all its children were).
function commit(w: Work, order: readonly W[]): UiTree {
  const nodes = new Map<string, UiNode>();
  for (let i = order.length - 1; i >= 0; i--) {
    const x = order[i];
    const parent = x.parent ? x.parent.id : "";
    const kids = x.kids.filter((c) => !c.dead);
    const p = x.prev;
    const kept = p && p.parent === parent && p.children.length === kids.length && kids.every((c, j) => p.children[j] === c.id && nodes.get(c.id) === c.prev) && sameNodeFields(p, x.f);
    nodes.set(x.id, kept ? p : { ...x.f, id: x.id, parent, children: kids.map((c) => c.id) });
  }
  // nodes was filled in reverse: put it in `order`
  const ordered = new Map<string, UiNode>();
  for (const x of order) ordered.set(x.id, nodes.get(x.id)!);
  return {
    gen: w.gen, base: w.base, viewRev: w.viewRev, api: w.api, profile: w.profile,
    root: w.root ? w.root.id : "",
    nodes: ordered,
    order: order.map((x) => x.id),
    actions: w.actions,
    providers: w.providers,
    diags: w.diags,
    theme: w.theme,
  };
}

function workOf(t: UiTree): Work {
  const byId = new Map<string, W>();
  const all: W[] = [];
  for (const id of t.order) {
    const n = t.nodes.get(id)!;
    const x: W = { id, f: n, parent: null, kids: [], dead: false, prev: n };
    byId.set(id, x);
    all.push(x);
  }
  for (const x of all) {
    const n = t.nodes.get(x.id)!;
    x.parent = n.parent ? (byId.get(n.parent) ?? null) : null;
    x.kids = n.children.map((c) => byId.get(c)!).filter(Boolean);
  }
  return {
    gen: t.gen, base: t.base, viewRev: t.viewRev, api: t.api, profile: t.profile,
    root: t.root ? (byId.get(t.root) ?? null) : null,
    all,
    actions: t.actions.slice(),
    providers: t.providers.slice(),
    diags: t.diags.slice(),
    theme: t.theme,
  };
}

// uiir_check for a committed tree (run after every apply in tests, AGENTS.md rule 1).
export function uiirCheck(t: UiTree): string {
  for (const id of t.order) {
    const n = t.nodes.get(id);
    if (!n || n.id !== id) return `node ${id}: not in the map`;
    for (const c of n.children) if (!t.nodes.has(c)) return `node ${id}: an unknown child ${c}`;
    if (n.parent && !t.nodes.has(n.parent)) return `node ${id}: an unknown parent`;
  }
  if (t.nodes.size !== t.order.length) return "the node map and order disagree";
  return checkWork(workOf(t));
}

function lastProvider(ps: readonly UiProvider[], id: string): number {
  for (let i = ps.length - 1; i >= 0; i--) if (ps[i].id === id) return i;
  return -1;
}

export type Decoded<T> = { ok: true; value: T } | { ok: false; err: string };
const refused = (e: unknown): { ok: false; err: string } => {
  if (e instanceof DecodeError) return { ok: false, err: e.message };
  throw e;
};

// A ui.full (one part) into a tree that passes uiir_check, or why not.
export function decodeFull(msg: string | object): Decoded<UiTree> {
  try {
    const o = parseMessage(msg, "ui.full");
    if (optUint(o, "part", MAX_SAFE_INT) > 1 || optUint(o, "parts", MAX_SAFE_INT) > 1) fail("a part of a chunked ui.full");
    const w: Work = {
      gen: asUint(need(o, "gen"), "gen", MAX_SAFE_INT),
      base: optUint(o, "base", MAX_SAFE_INT),
      viewRev: asUint(need(o, "view_rev"), "view_rev", MAX_SAFE_INT),
      api: asUint(need(o, "api"), "api", MAX_U16),
      profile: asName(need(o, "profile"), PROFILE_NAMES, "profile"),
      theme: readTheme(need(o, "theme")),
      root: null,
      all: [],
      actions: [null],
      providers: [],
      diags: [],
    };
    if (has(o, "providers")) {
      for (const pv of asArr(o.providers, "providers")) {
        const po = asObj(pv, "provider");
        const p: UiProvider = {
          id: asStr(need(po, "id"), "provider id"),
          trust: asName(need(po, "trust"), TRUST_NAMES, "trust"),
          gen: optUint(po, "gen", MAX_SAFE_INT),
          hash: "",
        };
        const h = optStr(po, "hash");
        if (h) {
          if (h.length !== 64) fail("provider hash: not 64 hex digits");
          if (!/^[0-9a-fA-F]{64}$/.test(h)) fail("provider hash: not hex");
          p.hash = /^0+$/.test(h) ? "" : h.toLowerCase();
        }
        w.providers.push(p);
      }
    }
    if (has(o, "actions")) {
      const acts = asArr(o.actions, "actions");
      if (acts.length > MAX_ACTIONS) fail("actions over MAX_ACTIONS");
      for (const a of acts) w.actions.push(readAction(a));
    }
    if (has(o, "diags")) {
      for (const dv of asArr(o.diags, "diags")) {
        const g = readDiag(dv);
        const p = lastProvider(w.providers, g.provider);
        if (p < 0) fail(`diag: no provider "${g.provider}"`);
        w.diags.push({ provider: p, component: g.component, file: g.file, line: g.line, level: g.level, text: g.text });
      }
    }
    const nodes = asArr(need(o, "nodes"), "nodes");
    if (nodes.length > MAX_NODES) fail("nodes over MAX_NODES");
    const ids = new Map<string, W>();
    const parents: string[] = [];
    for (const nv of nodes) {
      const no = asObj(nv, "node");
      const id = asId(need(no, "id"), "node id");
      const { n, parent } = readNodeBody(no);
      if (id === "0x0" || ids.has(id)) fail(`node id ${id}: zero or twice`);
      const x: W = { id, f: n, parent: null, kids: [], dead: false, prev: null };
      ids.set(id, x);
      w.all.push(x);
      parents.push(parent);
    }
    nodes.forEach((nv, i) => {
      const x = w.all[i];
      if (parents[i] !== "0x0") x.parent = ids.get(parents[i]) ?? fail(`node ${x.id}: no parent ${parents[i]}`);
      const no = nv as { [k: string]: JVal };
      if (!has(no, "c")) return;
      x.kids = asArr(no.c, "c").map((k) => ids.get(asId(k, "child id")) ?? fail(`node ${x.id}: an unknown child`));
    });
    if (has(o, "root")) w.root = ids.get(asId(o.root, "root")) ?? fail("the root is not a node");
    // a root another node lists is a root with a parent or a sibling (uiir_check refuses both)
    if (w.root) for (const x of w.all) if (x.kids.includes(w.root)) fail("the root has a sibling or a parent");
    const bad = checkWork(w);
    if (bad) fail(bad);
    return { ok: true, value: commit(w, w.all) };
  } catch (e) {
    return refused(e);
  }
}

export const decodeFullText = (s: string) => decodeFull(s);

// A ui.patch's header and ops, or why it is not a well-formed one.
export function decodePatch(msg: string | object): Decoded<UiPatch> {
  try {
    const o = parseMessage(msg, "ui.patch");
    const base = asUint(need(o, "base"), "base", MAX_SAFE_INT);
    const gen = asUint(need(o, "gen"), "gen", MAX_SAFE_INT);
    const viewRev = asUint(need(o, "view_rev"), "view_rev", MAX_SAFE_INT);
    const opsV = asArr(need(o, "ops"), "ops");
    if (opsV.length > 4 * MAX_NODES + MAX_ACTIONS) fail("too many ops");
    const ops: PatchOp[] = [];
    for (const ov of opsV) {
      const a = asArr(ov, "op");
      if (a.length < 2 || a.length > 3) fail("an op is not 2 or 3 items");
      const name = asStr(a[0], "op name");
      const argc = name === "del" || name === "theme" || name === "diag" ? 2 : 3;
      switch (name) {
        case "put":
          if (a.length !== 3) break;
          {
            const { n, parent } = readNodeBody(asObj(a[2], "put"));
            ops.push({ op: "put", id: asId(a[1], "put id"), parent, node: n });
          }
          break;
        case "kids":
          if (a.length !== 3) break;
          {
            const kids = asArr(a[2], "kids").map((k) => asId(k, "kid"));
            ops.push({ op: "kids", id: asId(a[1], "kids id"), kids });
          }
          break;
        case "text":
          if (a.length !== 3) break;
          ops.push({ op: "text", id: asId(a[1], "text id"), text: asStr(a[2], "text") });
          break;
        case "del":
          ops.push({ op: "del", id: asId(a[1], "del id") });
          break;
        case "act":
          if (a.length !== 3) break;
          {
            const index = asUint(a[1], "act index", MAX_ACTIONS);
            const act = readAction(a[2]);
            ops.push({ op: "act", index, id: act?.id ?? "", args: act?.args ?? "", kind: act?.kind ?? 0 });
          }
          break;
        case "theme": {
          const th = readTheme(a[1]);
          ops.push({ op: "theme", hash: th.hash, tokens: th.tokens });
          break;
        }
        case "diag":
          ops.push({ op: "diag", ...readDiag(a[1]) });
          break;
        default:
          fail(`unknown op "${name}"`);
      }
      if (a.length !== argc) fail(`op "${name}": ${a.length} items`);
    }
    return { ok: true, value: { base, gen, viewRev, ops } };
  } catch (e) {
    return refused(e);
  }
}

export const decodePatchText = (s: string) => decodePatch(s);

// ---- applying (tree_apply, tree_apply_patch) ----

export type Applied = { ok: true; tree: UiTree } | { ok: false; err: string; stale?: boolean };

// t with ops applied, all or nothing (diff.odin's op semantics): t itself never changes.
export function applyOps(t: UiTree, ops: readonly PatchOp[]): Applied {
  if (!t.root && ops.length > 0) return { ok: false, err: "a patch to an empty tree" };
  const w = workOf(t);
  const root = w.root;
  const ids = new Map<string, W>(w.all.map((x) => [x.id, x]));
  let bytes = treeBytes(w, w.all);
  const look = (id: string, what: string) => ids.get(id) ?? fail(`${what}: no node ${id}`);
  try {
    ops.forEach((o) => {
      if (w.all.length > 2 * MAX_NODES + 1 || bytes > 2 * MAX_STRINGS) fail("the patch grows the tree past its limits");
      switch (o.op) {
        case "put": {
          if (o.id === "0x0") fail("put: id 0");
          const n = o.node;
          if ([n.key, n.sem.label, n.sem.desc, n.text, n.icon, n.src.file, n.src.component].some((s) => Math.max(0, utf8Len(s)) > MAX_TEXT)) fail("put: a string over MAX_TEXT");
          let p: W | null = null;
          if (o.parent === "0x0") {
            if (o.id !== root!.id) fail(`put: node ${o.id} without a parent`);
          } else if (o.id === root!.id) fail("put: the root with a parent");
          else p = look(o.parent, "put's parent");
          const x = ids.get(o.id);
          if (x) {
            x.f = n;
            x.parent = p;
          } else {
            const y: W = { id: o.id, f: n, parent: p, kids: [], dead: false, prev: null };
            ids.set(o.id, y);
            w.all.push(y);
          }
          bytes += nodeStrBytes(n);
          break;
        }
        case "kids": {
          if (o.kids.length > MAX_NODES) fail("kids: over MAX_NODES");
          const p = look(o.id, "kids");
          const listed = new Set<W>();
          const kids: W[] = [];
          for (const k of o.kids) {
            const c = look(k, "kids' child");
            if (c === p) fail("kids: a node its own child");
            if (listed.has(c)) fail("kids: a child twice");
            listed.add(c);
            c.parent = p;
            kids.push(c);
          }
          p.kids = kids;
          break;
        }
        case "text": {
          if (Math.max(0, utf8Len(o.text)) > MAX_TEXT) fail("text: over MAX_TEXT");
          const x = look(o.id, "text");
          x.f = { ...x.f, text: o.text };
          bytes += Math.max(0, utf8Len(o.text));
          break;
        }
        case "del": {
          const x = look(o.id, "del");
          if (x === root) fail("del: the root");
          const stack = [x];
          for (let steps = 0; stack.length; steps++) {
            if (steps > w.all.length) fail("del: a cycle");
            const j = stack.pop()!;
            if (j.dead) continue;
            j.dead = true;
            ids.delete(j.id);
            for (const c of j.kids) {
              if (c.parent !== j || stack.length > w.all.length) break; // the chain ends at a child another parent took
              stack.push(c);
            }
          }
          break;
        }
        case "act": {
          if (o.index === 0 || o.index > MAX_ACTIONS) fail("act: index out of range");
          if (Math.max(0, utf8Len(o.id)) > MAX_TEXT || Math.max(0, utf8Len(o.args)) > MAX_TEXT) fail("act: over MAX_TEXT");
          if (o.id === "" && (o.args !== "" || o.kind !== 0)) fail("act: a cleared slot with args");
          while (w.actions.length <= o.index) w.actions.push(null);
          w.actions[o.index] = o.id ? { id: o.id, args: o.args, kind: o.kind } : null;
          bytes += utf8Len(o.id) + utf8Len(o.args);
          break;
        }
        case "theme": {
          if (o.tokens.length > MAX_U16) fail("theme: too many tokens");
          for (const [k, v] of o.tokens) if (Math.max(0, utf8Len(k)) > MAX_TEXT || Math.max(0, utf8Len(v)) > MAX_TEXT) fail("theme: over MAX_TEXT");
          w.theme = { hash: o.hash, tokens: o.tokens.map(([k, v]) => [k, v] as const) };
          break;
        }
        case "diag": {
          if ([o.component, o.file, o.text].some((s) => Math.max(0, utf8Len(s)) > MAX_TEXT)) fail("diag: over MAX_TEXT");
          const p = lastProvider(w.providers, o.provider);
          if (p < 0) fail(`diag: no provider "${o.provider}"`);
          w.diags.push({ provider: p, component: o.component, file: o.file, line: o.line, level: o.level, text: o.text });
          break;
        }
      }
    });
  } catch (e) {
    return refused(e);
  }
  while (w.actions.length > 1 && w.actions[w.actions.length - 1] === null) w.actions.pop();
  // rebuild: pre-order from the root without the dead (dropped from the lists); each live node
  // reached once, from the node it names as its parent
  const order: W[] = [];
  const seen = new Set<W>();
  const stack: W[] = [root!];
  while (stack.length) {
    const x = stack.pop()!;
    if (seen.has(x)) return { ok: false, err: `a cycle: node ${x.id} is reached twice` };
    seen.add(x);
    order.push(x);
    const kids: W[] = [];
    for (const c of x.kids) {
      if (c.dead) continue;
      if (c.parent !== x) return { ok: false, err: `node ${c.id}: its parent is not the node listing it` };
      kids.push(c);
    }
    x.kids = kids;
    for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
  }
  const live = w.all.filter((x) => !x.dead);
  if (order.length !== live.length) for (const x of live) if (!seen.has(x)) return { ok: false, err: `node ${x.id}: an orphan (not reachable from the root)` };
  w.all = order;
  const msg = checkWork(w);
  if (msg) return { ok: false, err: msg };
  return { ok: true, tree: commit(w, order) };
}

// A whole ui.patch: refused (t unchanged) unless its base is t's generation and its gen is past it.
export function applyPatch(t: UiTree, p: UiPatch): Applied {
  if (p.base !== t.gen) return { ok: false, err: `patch base ${p.base}, tree generation ${t.gen}`, stale: true };
  if (p.gen <= p.base) return { ok: false, err: `patch generation ${p.gen} not past its base ${p.base}` };
  if (p.gen > MAX_SAFE_INT || p.viewRev > MAX_SAFE_INT) return { ok: false, err: "a generation over MAX_SAFE_INT" };
  const r = applyOps(t, p.ops);
  if (!r.ok) return r;
  return { ok: true, tree: { ...r.tree, gen: p.gen, base: p.base, viewRev: p.viewRev } };
}

// ---- diffing (tree_diff: what turns old into new, for the tests' parity with the Odin encoder) ----

function preorder(t: UiTree): UiNode[] {
  const out: UiNode[] = [];
  if (!t.root) return out;
  const stack = [t.nodes.get(t.root)!];
  while (stack.length) {
    const n = stack.pop()!;
    out.push(n);
    for (let i = n.children.length - 1; i >= 0; i--) stack.push(t.nodes.get(n.children[i])!);
  }
  return out;
}

// The ops that turn old into new (both valid), in the order Del, Theme, Act, Put, Kids, Text, Diag;
// null when a patch cannot say it (another api, profile, root or providers, diagnostics that are not
// old's plus more) and the client needs a ui.full.
export function treeDiff(old: UiTree, nw: UiTree): PatchOp[] | null {
  if (old.api !== nw.api || old.profile !== nw.profile || old.root !== nw.root) return null;
  if (old.providers.length !== nw.providers.length || old.diags.length > nw.diags.length) return null;
  if (!old.providers.every((p, i) => sameProvider(p, nw.providers[i]))) return null;
  if (!old.diags.every((d, i) => sameDiag(d, nw.diags[i]))) return null;
  const out: PatchOp[] = [];
  if (!nw.root) return out;
  const gone = new Set<string>();
  for (const n of preorder(old)) {
    if (n.parent && gone.has(n.parent)) gone.add(n.id);
    else if (!nw.nodes.has(n.id)) {
      gone.add(n.id);
      out.push({ op: "del", id: n.id });
    }
  }
  if (!sameTheme(old.theme, nw.theme)) out.push({ op: "theme", hash: nw.theme.hash, tokens: nw.theme.tokens });
  for (let i = 1; i < Math.max(old.actions.length, nw.actions.length); i++) {
    const a = old.actions[i], b = nw.actions[i];
    if (!sameAction(a, b)) out.push({ op: "act", index: i, id: b?.id ?? "", args: b?.args ?? "", kind: b?.kind ?? 0 });
  }
  const order = preorder(nw);
  const fresh = (n: UiNode) => !old.nodes.has(n.id) || gone.has(n.id);
  for (const n of order) {
    const od = old.nodes.get(n.id);
    if (fresh(n) || !sameStripped(od!, n) || od!.parent !== n.parent || !sameStrs(od!, n, false)) {
      out.push({ op: "put", id: n.id, parent: n.parent || "0x0", node: n });
    }
  }
  for (const n of order) {
    const f = fresh(n);
    const od = old.nodes.get(n.id);
    const same = !f && od!.children.length === n.children.length && od!.children.every((c, i) => c === n.children[i]);
    if (same || (f && n.children.length === 0)) continue;
    out.push({ op: "kids", id: n.id, kids: n.children });
  }
  for (const n of order) {
    if (fresh(n)) continue;
    const od = old.nodes.get(n.id)!;
    if (sameStripped(od, n) && od.parent === n.parent && sameStrs(od, n, false) && od.text !== n.text) out.push({ op: "text", id: n.id, text: n.text });
  }
  for (const d of nw.diags.slice(old.diags.length)) {
    out.push({ op: "diag", provider: nw.providers[d.provider].id, component: d.component, file: d.file, line: d.line, level: d.level, text: d.text });
  }
  return out;
}

// tree_equal: the same header, theme, actions, providers, diagnostics and, by id, the same nodes.
export function treeEqual(a: UiTree, b: UiTree): [boolean, string] {
  if (a.gen !== b.gen || a.base !== b.base || a.viewRev !== b.viewRev || a.api !== b.api || a.profile !== b.profile) return [false, "headers differ"];
  if (!sameTheme(a.theme, b.theme)) return [false, "themes differ"];
  if (a.actions.length !== b.actions.length || !a.actions.every((x, i) => sameAction(x, b.actions[i]))) return [false, "actions differ"];
  if (a.providers.length !== b.providers.length || !a.providers.every((p, i) => sameProvider(p, b.providers[i]))) return [false, "providers differ"];
  if (a.diags.length !== b.diags.length || !a.diags.every((d, i) => sameDiag(d, b.diags[i]))) return [false, "diagnostics differ"];
  if (a.nodes.size !== b.nodes.size || a.root !== b.root) return [false, "node counts or roots differ"];
  for (const [id, x] of a.nodes) {
    const y = b.nodes.get(id);
    if (!y) return [false, `node ${id} only in one tree`];
    if (!sameNodeFields(x, y) || x.parent !== y.parent || x.children.join() !== y.children.join()) return [false, `node ${id} differs`];
  }
  return [true, ""];
}

// ---- the client: ui.* on channel 0 ----

// What UiTreeClient needs of link.ts's Link (an interface, so tests drive it without a socket).
export interface UiLink {
  readonly up: boolean;
  readonly features?: readonly string[];
  readonly store: { readonly version: number; subscribe(fn: () => void): () => void };
  sendJson(msg: object): boolean;
  onJson(type: string, fn: (m: any) => void): () => void;
  run(command: object): Promise<{ ok: boolean; error?: string; data?: any }>;
}

export const UI_FEATURE = "ui_tree_v1";
export const UI_ROOT = "deckhand.root";
export const MAX_UNACKED = 2; // §3.4: at most 2 unacked generations in flight per link
export const MAX_PARTS = 64; // a chunked ui.full's parts, at most (each under MAX_PAYLOAD)
// The key a bundled .Core action's command carries its provenance in ({provider, component, node},
// §3.2): the core reads a command's own fields only, so it is one more field beside them.
export const UI_PROVENANCE = "_ui_provenance";
export const HOLD_MS = 500; // a patch waits this long at most for the replica to reach its view_rev

export interface UiTreeStats {
  full: number;
  patch: number;
  refused: number;
  stale: number;
  held: number;
  resets: number;
  resubscribes: number;
}

// The tree a link's core composes for this page: ui.subscribe on start (and again with the
// generation it has after a stale patch or a reconnect), ui.full / ui.patch applied all or nothing,
// each applied generation acked once, ui.reset shown as a recovery view while a new ui.full comes.
// Activations go out as ui.event (intents, mod and native actions) or as the core action's own
// command. Nothing typed, scrolled or focused ever goes through here.
export class UiTreeClient {
  tree: UiTree | null = null;
  reset = ""; // a ui.reset's why while the next ui.full is awaited
  error = ""; // the last refusal
  controlled = true; // this page has the view (handoff: a displaced page sends nothing)
  readonly stats: UiTreeStats = { full: 0, patch: 0, refused: 0, stale: 0, held: 0, resets: 0, resubscribes: 0 };
  private acked = 0;
  private askedHave = -1;
  private held: UiPatch[] = [];
  private holdTimer: ReturnType<typeof setTimeout> | null = null;
  private holdExpired = false;
  private parts: object[] = [];
  private partNodes = 0;
  private offs: (() => void)[] = [];
  private listeners = new Set<() => void>();
  private started = false;
  private readonly link: UiLink;
  private readonly opts: {
    root?: string;
    profile: () => "desktop" | "compact";
    viewport: () => UiViewport;
    paletteDevice?: (id: string, tab: number, doc: number, line?: number) => void;
  };
  private profileNow: "desktop" | "compact";
  private viewportClass = "";

  constructor(link: UiLink, opts: UiTreeClient["opts"]) {
    this.link = link;
    this.opts = opts;
    this.profileNow = opts.profile();
  }

  // The core serves trees (its hello's features say ui_tree_v1).
  get supported(): boolean {
    return !!this.link.features?.includes(UI_FEATURE);
  }

  get running(): boolean {
    return this.started;
  }

  subscribe(fn: () => void): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  private changed(): void {
    for (const fn of this.listeners) fn();
  }

  // Subscribes (again: a reconnect keeps the tree and asks from its generation).
  start(): void {
    if (!this.started) {
      this.started = true;
      this.offs.push(
        this.link.onJson("ui.full", (m) => this.onFull(m)),
        this.link.onJson("ui.patch", (m) => this.onPatch(m)),
        this.link.onJson("ui.reset", (m) => this.onReset(m)),
        this.link.store.subscribe(() => this.drainHeld()),
      );
    }
    this.askedHave = -1;
    this.acked = 0;
    this.sendSubscribe(this.tree?.gen ?? 0);
  }

  stop(): void {
    if (!this.started) return;
    this.started = false;
    this.link.sendJson({ type: "ui.unsubscribe" });
    for (const off of this.offs) off();
    this.offs = [];
    this.clearHeld();
    this.tree = null;
    this.changed();
  }

  // The page's layout changed (phone ↔ desktop width): another profile means a ui.full.
  setProfile(p: "desktop" | "compact"): void {
    if (p === this.profileNow) return;
    this.profileNow = p;
    if (this.started) this.sendSubscribe(0, true);
  }

  get profile(): "desktop" | "compact" {
    return this.profileNow;
  }

  // Handoff: a page that lost the view sends nothing; getting it back asks from its generation.
  setControlled(on: boolean): void {
    if (on === this.controlled) return;
    this.controlled = on;
    if (on && this.started) this.sendSubscribe(this.tree?.gen ?? 0, true);
    this.changed();
  }

  // Mirror uiir.width_class and uilua.host_set_width, not every resize pixel.
  private bucket({ w, h }: UiViewport) {
    if (this.profileNow === "compact") return "compact";
    return (w < 960 ? "narrow" : w < 1200 ? "medium" : "wide") + (h > 0 && h < 850 ? "-short" : "");
  }

  resize(): void {
    if (this.started && this.controlled && this.bucket(this.opts.viewport()) !== this.viewportClass) {
      this.sendSubscribe(this.tree?.gen ?? 0, true);
    }
  }

  private sendSubscribe(have: number, force = false): void {
    if (!force && have === this.askedHave) return; // the same ask once (a burst of stale patches)
    this.askedHave = have;
    this.stats.resubscribes++;
    const viewport = this.opts.viewport();
    this.viewportClass = this.bucket(viewport);
    this.link.sendJson({ type: "ui.subscribe", root: this.opts.root ?? UI_ROOT, profile: this.profileNow, have, viewport });
  }

  private ack(gen: number): void {
    if (gen <= this.acked) return;
    this.acked = gen;
    this.link.sendJson({ type: "ui.ack", gen });
  }

  private onFull(m: any): void {
    // a chunked ui.full: parts 1..parts in order, one gen and profile, the header from the first
    // part; a part out of order, of another generation, past MAX_PARTS or past MAX_NODES drops
    // what was gathered (and is refused)
    const parts = Number(m?.parts ?? 1);
    if (parts === 1 && (m?.part === undefined || Number(m.part) === 1)) {
      this.parts = []; // a whole one: what was gathered is old
      this.partNodes = 0;
    } else {
      const why = this.takePart(m, parts);
      if (why) {
        this.parts = [];
        this.partNodes = 0;
        this.stats.refused++;
        this.error = why;
        this.changed();
        return;
      }
      if (this.parts.length < parts) return;
      const first = this.parts[0] as any;
      m = { ...first, nodes: this.parts.flatMap((p: any) => p.nodes), part: 1, parts: 1 };
      this.parts = [];
      this.partNodes = 0;
    }
    const r = decodeFull(m);
    if (!r.ok) {
      this.stats.refused++;
      this.error = r.err;
      this.changed();
      return;
    }
    if (r.value.profile !== this.profileNow) return; // an answer to an earlier subscribe
    this.stats.full++;
    this.clearHeld();
    this.tree = r.value;
    this.reset = "";
    this.error = "";
    this.askedHave = -1;
    this.ack(r.value.gen);
    this.changed();
  }

  // One part of a chunked ui.full into this.parts ("" taken, else why it is refused).
  private takePart(m: any, parts: number): string {
    if (!Number.isInteger(parts) || parts < 1 || parts > MAX_PARTS) return `ui.full: parts must be 1..${MAX_PARTS}`;
    const part = Number(m?.part);
    if (part === 1) {
      this.parts = [];
      this.partNodes = 0;
    } else {
      const first = this.parts[0] as any;
      if (!first) return "ui.full: a part before its first";
      if (part !== this.parts.length + 1) return "ui.full: a part out of order";
      if (Number(first.parts) !== parts || m?.gen !== first.gen || m?.profile !== first.profile) return "ui.full: a part of another generation";
    }
    if (!Array.isArray(m?.nodes)) return "ui.full: a part without nodes";
    this.partNodes += m.nodes.length;
    if (this.partNodes > MAX_NODES) return "ui.full: nodes over MAX_NODES";
    this.parts.push(m);
    return "";
  }

  private onPatch(m: any): void {
    if (!this.tree) return; // a ui.full comes first
    const r = decodePatch(m);
    if (!r.ok) {
      this.stats.refused++;
      this.error = r.err;
      this.sendSubscribe(0);
      this.changed();
      return;
    }
    this.held.push(r.value);
    if (this.held.length > MAX_UNACKED) {
      // more than the credit allows waiting on the replica: start again from a ui.full
      this.clearHeld();
      this.sendSubscribe(0);
      return;
    }
    this.drainHeld();
  }

  private drainHeld(): void {
    let changed = false;
    while (this.held.length && this.tree) {
      const p = this.held[0];
      const v = this.link.store.version;
      if (v > 0 && v < p.viewRev && !this.holdExpired) {
        this.stats.held++;
        this.holdTimer ??= setTimeout(() => {
          this.holdTimer = null;
          this.holdExpired = true;
          this.drainHeld();
          this.holdExpired = false;
        }, HOLD_MS);
        break;
      }
      this.held.shift();
      const a = applyPatch(this.tree, p);
      if (!a.ok) {
        this.error = a.err;
        if (a.stale) {
          this.stats.stale++;
          if (p.base < this.tree.gen) continue; // an old one: dropped
          this.clearHeld();
          this.sendSubscribe(this.tree.gen);
        } else {
          this.stats.refused++;
          this.clearHeld();
          this.sendSubscribe(0);
        }
        changed = true;
        break;
      }
      this.stats.patch++;
      this.tree = a.tree;
      this.error = "";
      this.ack(a.tree.gen);
      changed = true;
    }
    if (!this.held.length && this.holdTimer) {
      clearTimeout(this.holdTimer);
      this.holdTimer = null;
    }
    if (changed) this.changed();
  }
  private clearHeld(): void {
    this.held = [];
    if (this.holdTimer) clearTimeout(this.holdTimer);
    this.holdTimer = null;
  }

  private onReset(m: any): void {
    this.stats.resets++;
    this.reset = String(m?.why ?? "host_restart");
    this.clearHeld();
    if (this.reset === "api_mismatch") {
      // this page cannot read the core's trees: back to the page's own screens
      this.tree = null;
    } else if (this.started) this.sendSubscribe(0, true);
    this.changed();
  }

  // Only the owner can navigate. Lua numbers the pane and Bridge; the
  // palette uses displayed slots, including disabled rows.
  paletteKey(e: KeyboardEvent, mac: boolean): boolean {
    const t = this.tree;
    if (!t || !this.controlled || !this.link.up || e.isComposing) return false;
    if (mac ? !e.metaKey || e.ctrlKey : !e.ctrlKey || e.metaKey) return false;
    if (e.ctrlKey && (e.target as Element | null)?.closest?.(".term-host")) return false;
    // AltGr can look like Ctrl+Alt. Even without an AltGraph flag, never
    // reinterpret a composed character (e.g. ą or @) as a physical key.
    if (!mac && e.altKey && e.getModifierState?.("AltGraph")) return false;
    const key = (mac || !e.altKey) && /^Digit[1-9]$/.test(e.code) ? e.code.slice(-1) : e.key.toLowerCase();
    if (key === "o" && e.shiftKey && !e.altKey) {
      if (!preorder(t).some((n) => n.surface.kind === "editor" && !(n.flags & FLAG.hidden) && t.providers[n.provider]?.trust === "bundled")) return false;
      if (!e.repeat) void this.link.run({ type: "set_focus", widget: "palette:goto_symbol" });
      return true;
    }
    if (t.profile !== "desktop") return false;
    if (!mac && /^[1-9]$/.test(key) && !(e.target as Element | null)?.closest?.(".uit-root")) return false;
    if (key === "n" && e.shiftKey && !e.altKey) {
      if (!e.repeat) void this.link.run({ type: "set_focus", widget: "picker:new_session" });
      return true;
    }
    if (key === "o" && !e.shiftKey && !e.altKey) {
      if ((e.target as Element | null)?.closest?.('input,textarea,select,[contenteditable="true"],.uit-k-surface')) return false;
      if (!e.repeat) void this.link.run({ type: "set_focus", widget: "picker:open_folder" });
      return true;
    }
    const attention = e.altKey && key === "a";
    if (!attention && (e.shiftKey || !(e.altKey ? /^[1-6]$/ : /^[knp1-9]$/).test(key))) return false;
    const bundled = (n: UiNode) => t.providers[n.provider]?.trust === "bundled";
    const nodes = preorder(t);
    const group = nodes.find((n) => n.kind === "focus_group" && (n.key === "palette" || n.key === "quick_open" || n.key === "goto_symbol" || n.key === "new_menu") && bundled(n));
    if (key === "n") {
      if (!e.repeat) void this.link.run({ type: "set_focus", widget: group?.key === "new_menu" ? "" : "picker:new" });
      return true;
    }
    if (key === "k" || key === "p") {
      const close = group && group.key !== "new_menu" && (key === "k" || group.key === "quick_open");
      if (!e.repeat) void this.link.run({ type: "set_focus", widget: close ? "" : key === "p" ? "palette:open_file" : "palette" });
      return true;
    }
    if (!group) {
      if (nodes.some((n) => n.kind === "dialog" && n.flags & FLAG.modal)) return false;
      if (attention) {
        if (!e.repeat) void this.link.run({ type: "next_needing_you", back: !!e.shiftKey });
        return true;
      }
      // SHORTCUT_NAMES 9…17: focused pane. 18…23: visible sessions, or
      // the core's fallback declarations when the Bridge is not drawn.
      const shortcut = (e.altKey ? 17 : 8) + Number(key);
      const row = nodes.find((n) => n.kind === (e.altKey ? "button" : "tab") && bundled(n) && !(n.flags & FLAG.hidden) && n.focus.shortcut === shortcut);
      return !!row && (e.repeat || this.dispatch(row.id, "press"));
    }
    if (e.altKey) return false;
    const results = group.children.map((id) => t.nodes.get(id)!).find((n) => n.key === "results" && bundled(n));
    const id = results?.children[Number(key) - 1];
    const row = id && t.nodes.get(id);
    if (!e.repeat && row && row.kind === "menu_item" && bundled(row)) this.dispatch(row.id, "press");
    return true;
  }

  // A user's activation of a node's event: the action's own route. False when nothing went (no
  // action, not up, or this page does not have the view).
  //
  // A .Core action of a bundled provider goes as its command (Caller{kind=.UI} on the core's side)
  // with its provenance {provider, component, node} (§3.2): the action's own args last, so nothing
  // the event carries (a field's value, a drop's text) replaces one of them or the command's type.
  // Any other provider's activation, .Core included, goes as ui.event with its node, provider,
  // component and action: the core runs it as that provider (mod policy, the Safety Dial), never
  // as the user's own command.
  dispatch(nodeId: string, event: EventKind, args: Record<string, unknown> = {}): boolean {
    const t = this.tree;
    if (!t || !this.controlled || !this.link.up || event === "drag") return false;
    const n = t.nodes.get(nodeId);
    if (!n || n.flags & FLAG.disabled) return false;
    const ref = eventAction(n, event);
    const a = ref ? t.actions[ref] : null;
    if (!a) return false;
    const provider = t.providers[n.provider];
    if (!provider) return false;
    if (a.kind === ACTION_KIND.core && provider.trust === "bundled") {
      let base: Record<string, unknown> = {};
      try {
        base = a.args ? JSON.parse(a.args) : {};
      } catch {
        return false;
      }
      if (!base || typeof base !== "object" || Array.isArray(base)) return false;
      void this.link.run({ ...args, ...base, type: a.id, [UI_PROVENANCE]: { provider: provider.id, component: n.component, node: nodeId } });
      return true;
    }
    if (a.kind === ACTION_KIND.core) {
      return this.link.sendJson({ type: "ui.event", gen: t.gen, node: nodeId, event, provider: provider.id, component: n.component, action: a.id, args });
    }
    const bundledIntent = provider.trust === "bundled" && a.kind === ACTION_KIND.intent;
    const device = bundledIntent && a.id === "palette_device";
    // Enter can overtake the tree patch for a live query. Never jump to its old first row.
    if (device && event === "submit" && args.value !== n.text) return false;
    const sent = this.link.sendJson({ type: "ui.event", gen: t.gen, node: nodeId, event, args });
    // The intent closes Quick switch. Only the bundled row can also address
    // this browser's own buffer, and only with its preset (not event data).
    if (sent && bundledIntent && a.id === "inspect_ui" && event === "press") this.opts.paletteDevice?.("inspect_ui", 0, 0);
    if (sent && device) {
      const { id, tab, doc, line } = JSON.parse(a.args || "{}") ?? {};
      if (typeof id === "string" && Number.isSafeInteger(tab) && Number.isSafeInteger(doc)) this.opts.paletteDevice?.(id, tab, doc, line);
    }
    return sent;
  }
}

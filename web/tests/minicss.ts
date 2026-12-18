// A small cascade for one property over a real stylesheet, on the fake DOM: what a browser computes
// for an element from the rules that set it (specificity, then order; inherited when asked), so a
// test can check what the stylesheet does (is this clickable?) without pinning its text. It knows
// the selectors uitree.css uses: type, class, attribute, :is/:where/:not/:has, :first-child and the
// pointer and focus states the test gives. An unknown selector throws: a rule is never skipped for
// being misunderstood. Not a test file itself (node --test runs tests/*.test.ts).

import type { FakeElement } from "./fakedom.ts";

export interface CssEnv {
  media?: (query: string) => boolean; // which @media blocks apply (default: none)
  hover?: FakeElement | null; // the element under the pointer (it and its ancestors match :hover)
  focus?: FakeElement | null; // the focused element
  keyboard?: boolean; // the focus came from the keyboard (:focus-visible)
}

type Compound = { scope?: true; parts: string[] };
type Complex = { compounds: Compound[]; combinators: string[] }; // combinators[i] joins compounds[i] and [i + 1]
interface Rule { selectors: string[]; value: string; important: boolean; order: number }

// Splits at top-level occurrences of sep (outside (), [] and quotes).
function splitTop(s: string, sep: string): string[] {
  const out: string[] = [];
  let depth = 0, quote = "", start = 0;
  for (let i = 0; i < s.length; i++) {
    const c = s[i];
    if (quote) { if (c === quote) quote = ""; continue; }
    if (c === '"' || c === "'") quote = c;
    else if (c === "(" || c === "[") depth++;
    else if (c === ")" || c === "]") depth--;
    else if (depth === 0 && c === sep) { out.push(s.slice(start, i)); start = i + 1; }
  }
  out.push(s.slice(start));
  return out.map((x) => x.trim()).filter(Boolean);
}

function rules(css: string, prop: string, media: (q: string) => boolean): Rule[] {
  const out: Rule[] = [];
  const walk = (s: string) => {
    let i = 0;
    while (i < s.length) {
      const open = s.indexOf("{", i);
      const semi = s.indexOf(";", i);
      if (open < 0) break;
      const head = s.slice(i, open).trim();
      if (head.startsWith("@") && semi >= 0 && semi < open) { i = semi + 1; continue; } // @import ...;
      let depth = 1, j = open + 1;
      for (; j < s.length && depth; j++) depth += s[j] === "{" ? 1 : s[j] === "}" ? -1 : 0;
      const body = s.slice(open + 1, j - 1);
      i = j;
      if (head.startsWith("@media")) { if (media(head.slice(6).trim())) walk(body); continue; }
      if (head.startsWith("@")) continue; // @supports, @keyframes, @property: not modelled
      for (const decl of splitTop(body, ";")) {
        const colon = decl.indexOf(":");
        if (decl.slice(0, colon).trim() !== prop) continue;
        let value = decl.slice(colon + 1).trim();
        const important = /!important$/.test(value);
        value = value.replace(/\s*!important$/, "");
        out.push({ selectors: splitTop(head, ","), value, important, order: out.length });
      }
    }
  };
  walk(css.replace(/\/\*[\s\S]*?\*\//g, ""));
  return out;
}

function parseComplex(sel: string): Complex {
  const compounds: Compound[] = [], combinators: string[] = [];
  let cur = "", depth = 0, quote = "", pending = "";
  const flush = () => {
    if (!cur) return;
    if (compounds.length) combinators.push(pending || " ");
    compounds.push(parseCompound(cur));
    cur = ""; pending = "";
  };
  for (const c of sel.trim()) {
    if (quote) { cur += c; if (c === quote) quote = ""; continue; }
    if (c === '"' || c === "'") quote = c;
    if (c === "(" || c === "[") depth++;
    if (c === ")" || c === "]") depth--;
    if (depth === 0 && (c === " " || c === ">" || c === "+" || c === "~")) {
      flush();
      if (c !== " ") {
        if (c !== ">") throw new Error(`minicss: combinator ${c} in ${sel}`);
        pending = ">";
      }
      continue;
    }
    cur += c;
  }
  flush();
  return { compounds, combinators };
}

function parseCompound(s: string): Compound {
  if (s === ":scope") return { scope: true, parts: [] };
  const parts: string[] = [];
  let i = 0;
  while (i < s.length) {
    let j = i + 1;
    if (s[i] === "[") j = s.indexOf("]", i) + 1;
    else if (s[i] === ":") {
      while (j < s.length && /[\w:-]/.test(s[j])) j++;
      if (s[j] === "(") {
        let depth = 1;
        for (j++; j < s.length && depth; j++) depth += s[j] === "(" ? 1 : s[j] === ")" ? -1 : 0;
      }
    } else while (j < s.length && !/[.[:]/.test(s[j])) j++;
    parts.push(s.slice(i, j));
    i = j;
  }
  return { parts };
}

const kids = (el: FakeElement) => el.childNodes.filter((c) => c.nodeType === 1) as FakeElement[];
const parentOf = (el: FakeElement) => el.parentElement as FakeElement | null;
const contains = (a: FakeElement, b: FakeElement | null | undefined) => !!b && a.contains(b);

function arg(part: string): string {
  return part.slice(part.indexOf("(") + 1, -1);
}

function matchPart(el: FakeElement, part: string, env: CssEnv, scope: FakeElement | null): boolean {
  if (part === "*") return true;
  if (part.startsWith("::")) return false; // a pseudo-element is never the element
  if (part.startsWith(".")) return el.hasClass(part.slice(1));
  if (part.startsWith("[")) {
    const m = /^\[([\w-]+)(?:([$^*]?=)"([^"]*)")?\]$/.exec(part);
    if (!m) throw new Error(`minicss: attribute selector ${part}`);
    const v = el.getAttribute(m[1]);
    if (v == null) return false;
    if (!m[2]) return true;
    return m[2] === "=" ? v === m[3] : m[2] === "$=" ? v.endsWith(m[3]) : m[2] === "^=" ? v.startsWith(m[3]) : v.includes(m[3]);
  }
  if (part.startsWith(":")) {
    const name = part.slice(1).replace(/\(.*$/s, "");
    switch (name) {
      case "is": case "where": return splitTop(arg(part), ",").some((x) => matches(el, x, env));
      case "not": return !splitTop(arg(part), ",").some((x) => matches(el, x, env));
      case "has": return splitTop(arg(part), ",").some((x) => {
        const rel = parseComplex(`:scope ${x}`);
        return el.findAll(() => true).some((d) => matchComplex(d, rel, env, el));
      });
      case "first-child": return !parentOf(el) || kids(parentOf(el)!)[0] === el;
      case "last-child": return !parentOf(el) || kids(parentOf(el)!).at(-1) === el;
      case "hover": return contains(el, env.hover);
      case "focus": return env.focus === el;
      case "focus-within": return contains(el, env.focus);
      case "focus-visible": return env.focus === el && !!env.keyboard;
      case "scope": return el === scope;
      case "disabled": return !!(el as any).disabled;
    }
    throw new Error(`minicss: pseudo-class ${part}`);
  }
  if (part.startsWith("#")) throw new Error(`minicss: id selector ${part}`);
  return el.localName === part.toLowerCase();
}

function matchCompound(el: FakeElement, c: Compound, env: CssEnv, scope: FakeElement | null): boolean {
  if (c.scope) return el === scope;
  return c.parts.every((p) => matchPart(el, p, env, scope));
}

function matchComplex(el: FakeElement, x: Complex, env: CssEnv, scope: FakeElement | null, at = x.compounds.length - 1): boolean {
  if (!matchCompound(el, x.compounds[at], env, scope)) return false;
  if (at === 0) return true;
  const comb = x.combinators[at - 1];
  if (comb === ">") { const p = parentOf(el); return !!p && matchComplex(p, x, env, scope, at - 1); }
  for (let p = parentOf(el); p; p = parentOf(p)) if (matchComplex(p, x, env, scope, at - 1)) return true;
  return false;
}

export function matches(el: FakeElement, selector: string, env: CssEnv = {}): boolean {
  return matchComplex(el, parseComplex(selector), env, null);
}

// [ids, classes, types] of a complex selector, as CSS Selectors 4 counts it.
function specificity(sel: string): number[] {
  const s = [0, 0, 0];
  const add = (t: number[]) => { for (let i = 0; i < 3; i++) s[i] += t[i]; };
  const max = (list: string) => splitTop(list, ",").map(specificity).reduce((a, b) => cmp(a, b) >= 0 ? a : b, [0, 0, 0]);
  for (const c of parseComplex(sel).compounds) {
    for (const p of c.parts) {
      if (p === "*") continue;
      if (p.startsWith("::")) s[2]++;
      else if (p.startsWith(":is(") || p.startsWith(":not(") || p.startsWith(":has(")) add(max(arg(p)));
      else if (p.startsWith(":where(")) continue;
      else if (p.startsWith(".") || p.startsWith("[") || p.startsWith(":")) s[1]++;
      else if (p.startsWith("#")) s[0]++;
      else s[2]++;
    }
  }
  return s;
}
const cmp = (a: number[], b: number[]) => a[0] - b[0] || a[1] - b[1] || a[2] - b[2];

// The computed value of prop for an element: the winning declaration, else its parent's when the
// property inherits, else initial.
export function cascade(css: string, prop: string, opts: { inherit: boolean; initial: string; media?: (q: string) => boolean }) {
  const all = rules(css, prop, opts.media ?? (() => false));
  const value = (el: FakeElement, env: CssEnv = {}): string => {
    let best: { r: Rule; spec: number[] } | null = null;
    for (const r of all) {
      for (const sel of r.selectors) {
        if (!matches(el, sel, env)) continue;
        const spec = specificity(sel);
        if (!best || (r.important !== best.r.important ? r.important : (cmp(spec, best.spec) || r.order - best.r.order) > 0)) best = { r, spec };
      }
    }
    if (best) return best.r.value;
    const p = parentOf(el);
    return opts.inherit && p ? value(p, env) : opts.initial;
  };
  return value;
}

#!/usr/bin/env node
// The window's panels are built from the design system: `deckhand-ui` components and the theme's
// tokens, never a colour, a font size or a home-made button (window/defaults/AGENTS.md, "Looks").
//
//   node scripts/check-ui-kit.mjs [FILE | DIR]...   (default: window/defaults/panels)
//   node scripts/check-ui-kit.mjs --self-test
//
// Each violation is a line `path:line: [rule] message`; the exit code is 1 with any, 2 when there is
// nothing to read. Where a rule has to be broken, say which and why at the end of that line:
//
//   .rounded(px(3)) // kit-lint-allow: no-raw-radius (matches the terminal's own cell)
//
// It also holds the panels to two lists that only get shorter (tests/ui-kit-baseline.json): how often the types of a file say
// `any`, and the tests with a core of their own, for the old core's commands, instead of window/defaults/tests/core.ts.
//
// It reads text, not types: an element kept in a variable is not followed to its later calls.

import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const SELF = fileURLToPath(import.meta.url);
const PANELS = join(dirname(SELF), "..", "window", "defaults", "panels");
const BASELINE = join(dirname(SELF), "..", "tests", "ui-kit-baseline.json");

/** What a panel can import besides its own files (AGENTS.md, "What there is to import"). */
const MODULES = new Set(["deckhand", "deckhand-ui", "gpui-kit"]);

const RULES = {
  "no-raw-color": "a colour comes from the theme: use ink(), tone() or variant()",
  "no-raw-button": "a pressable div has no focus, keyboard or state: use Button, IconButton or Row",
  "no-raw-input": "a div that takes keys has no caret, selection or clipboard: use Input, SearchInput or TextArea",
  "no-raw-modal": "an overlay needs a scrim, focus and Escape: use FormModal, FormSheet, ConfirmModal or CommandPalette",
  "no-raw-text-size": "a text size comes from the theme: use Text with size()",
  "no-raw-radius": "a corner comes from the theme: use Card, Button or another component that has one",
  "no-banned-imports": "a panel imports deckhand, deckhand-ui, gpui-kit and its own files by a relative path",
};
const BAD_ALLOW = "bad-allow";

// ---- reading JavaScript ----

/** What ends a line: a comment, and what an exception is said for. */
const NEWLINE = /\r\n|[\n\r\u2028\u2029]/g;
/** A line that goes on inside a string: it is not in the string's value. */
const CONTINUED = /\\(?:\r\n|[\n\r\u2028\u2029])/g;
/** The token before an expression: a slash after it starts a regular expression, and a parenthesis calls nothing. */
const BEFORE_EXPRESSION = /^$|[(,=:[!&|?{};+\-*%<>~^]$|^(return|typeof|case|in|of|do|else|void|delete|throw|new|await|yield|default)$/;

/**
 * The source with comments blanked (`code`) and with what is in strings blanked too (`bare`), both as
 * long as the source, and the comments and strings with their places.
 */
function scan(source) {
  const code = source.split("");
  const bare = source.split("");
  const comments = [];
  const strings = [];
  const blank = (out, from, to) => {
    for (let i = from; i < to; i++) if (out[i] !== "\n") out[i] = " ";
  };
  const text = (from, to) => {
    strings.push({ at: from, text: source.slice(from, to) });
    blank(bare, from, to);
  };
  // the braces open in each `${}` around this place
  const templates = [];
  let last = ""; // the last token's end: whether a slash divides or starts an expression

  const template = (start) => {
    let i = start;
    while (i < source.length && source[i] !== "`" && !(source[i] === "$" && source[i + 1] === "{")) i += source[i] === "\\" ? 2 : 1;
    text(start, Math.min(i, source.length));
    if (source[i] !== "$") {
      last = "x";
      return i + 1;
    }
    templates.push(0);
    last = "{";
    return i + 2;
  };

  for (let i = 0; i < source.length; ) {
    const c = source[i];
    const two = source.slice(i, i + 2);
    if (two === "//" || two === "/*") {
      const line = two === "//";
      const found = line ? i + 2 + source.slice(i + 2).search(/[\n\r\u2028\u2029]|$/) : source.indexOf("*/", i + 2);
      const end = found < 0 ? source.length : line ? found : found + 2;
      comments.push({ at: i, line, text: source.slice(i + 2, line || found < 0 ? end : end - 2).trim() });
      blank(code, i, end);
      blank(bare, i, end);
      i = end;
    } else if (c === '"' || c === "'") {
      let end = i + 1;
      while (end < source.length && source[end] !== c && !/[\n\r]/.test(source[end])) end += source[end] !== "\\" ? 1 : source.startsWith("\r\n", end + 1) ? 3 : 2;
      text(i + 1, Math.min(end, source.length));
      last = "x";
      i = end + 1;
    } else if (c === "`") {
      i = template(i + 1);
    } else if (c === "/" && BEFORE_EXPRESSION.test(last)) {
      let end = i + 1;
      for (let set = false; end < source.length && source[end] !== "\n" && (set || source[end] !== "/"); end++) {
        if (source[end] === "\\") end++;
        else if (source[end] === "[") set = true;
        else if (source[end] === "]") set = false;
      }
      blank(code, i + 1, end);
      blank(bare, i + 1, end);
      last = "x";
      i = end + 1;
    } else if (two === "++" || two === "--") {
      // after a value it is a value still: `n++ / 2` divides
      last = BEFORE_EXPRESSION.test(last) ? c : "x";
      i += 2;
    } else if (/[\w$]/.test(c)) {
      const word = /^[\w$]+/.exec(source.slice(i, i + 256))[0];
      last = source[i - 1] === "." ? "x" : word; // `it.of` is a value, whatever its name
      i += word.length;
    } else {
      if (templates.length > 0 && c === "{") templates[templates.length - 1]++;
      if (templates.length > 0 && c === "}" && templates[templates.length - 1]-- === 0) {
        templates.pop();
        i = template(i + 1);
        continue;
      }
      if (/\S/.test(c)) last = c;
      i++;
    }
  }
  return { code: code.join(""), bare: bare.join(""), comments, strings };
}

/** The place after the bracket that closes the one at `open`. */
function closing(bare, open) {
  let depth = 0;
  for (let i = open; i < bare.length; i++) {
    if ("([{".includes(bare[i])) depth++;
    else if (")]}".includes(bare[i]) && --depth === 0) return i + 1;
  }
  return bare.length;
}

/** The parenthesis around the place, when it only groups: `(a ? b : c)`, not `f(a)`. -1 when there is none. */
function grouping(bare, at) {
  let depth = 0;
  let open = at - 1;
  for (; open >= 0; open--) {
    if (")]}".includes(bare[open])) depth++;
    else if ("([{".includes(bare[open]) && depth-- === 0) break;
  }
  if (bare[open] !== "(") return -1;
  const [, before = ""] = /([\w$]+|\S)\s*$/.exec(bare.slice(0, open).trimEnd().slice(-256)) ?? [];
  return BEFORE_EXPRESSION.test(before) ? open : -1;
}

/**
 * The calls chained from `from` on, `.name(…)` after `.name(…)`, also those on parentheses around it: each
 * one's name, place and arguments' place.
 */
function chain(bare, from) {
  const calls = [];
  const next = /\s*\??\.\s*([\w$]+)\s*(?=\()/y;
  for (let at = from; ; ) {
    next.lastIndex = at;
    const call = next.exec(bare);
    if (!call) {
      const group = grouping(bare, at);
      if (group < 0) return calls;
      at = closing(bare, group);
      continue;
    }
    const open = next.lastIndex;
    at = closing(bare, open);
    calls.push({ name: call[1], at: open - call[0].trimStart().length + 1, from: open + 1, to: at - 1 });
    // `el` in `.when(ready, (el) => el.on_click(…))` is the same element
    if (call[1] === "when" || call[1] === "map") {
      const args = bare.slice(open + 1, at - 1);
      const inner = /(?:\(\s*([\w$]+)\s*\)|\b([\w$]+))\s*=>/.exec(args);
      const name = inner && (inner[1] ?? inner[2]);
      if (name) for (const use of args.slice(inner.index + inner[0].length).matchAll(new RegExp(`(?<![\\w$.])${name.replaceAll("$", "\\$")}(?![\\w$])`, "g"))) calls.push(...chain(bare, open + 1 + inner.index + inner[0].length + use.index + name.length));
    }
  }
}

// ---- the rules ----

/** The names this file has for an element without a look: `div`, `h_flex`, `v_flex`, or what it calls them. */
function rawNames(bare) {
  const names = new Set(["div", "h_flex", "v_flex"]);
  for (const [, list] of bare.matchAll(/\bimport\b[^;{}]*\{([^}]*)\}/g)) {
    for (const [, , alias] of list.matchAll(/\b(div|h_flex|v_flex)\s+as\s+([\w$]+)/g)) names.add(alias);
  }
  return [...names].map((name) => name.replaceAll("$", "\\$")).join("|");
}

const HEX = /#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![\w-])/gi;
/** The role of a field that is typed in, in the arguments of `role()`. */
const TYPED_IN = /["'`]\w*(?:input|textbox|searchbox)["'`]/;
/** The calls that lay an element over all of what it is in, each of them enough. */
const COVERS = [["inset_0"], ["size_full"], ["w_full", "h_full"], ["top_0", "bottom_0", "left_0", "right_0"]];
/** A length as it is written: `13`, `"13px"`, `px(13)`. */
const LENGTH = /^\s*(?:px\s*\(|rems?\s*\(|["'`]?\s*\.?\d)/;

/** Every violation in one file, by line. */
export function lint(source, path) {
  const { code, bare, comments, strings } = scan(source);
  const starts = [0];
  for (const end of source.matchAll(NEWLINE)) starts.push(end.index + end[0].length);
  const lineOf = (at) => {
    let low = 0;
    for (let high = starts.length - 1; low < high; ) {
      const middle = (low + high + 1) >> 1;
      if (starts[middle] <= at) low = middle;
      else high = middle - 1;
    }
    return low + 1;
  };

  const found = new Map();
  const report = (rule, at, message = RULES[rule]) => {
    const line = lineOf(at);
    found.set(`${line} ${rule}`, { path, line, rule, message });
  };

  const allowed = new Set();
  for (const comment of comments) {
    if (!comment.text.startsWith("kit-lint-allow")) continue;
    const said = /^kit-lint-allow:\s*([\w-]+)\s*\(\s*[^\s)].*\)$/.exec(comment.text);
    if (comment.line && said && Object.hasOwn(RULES, said[1])) allowed.add(`${lineOf(comment.at)} ${said[1]}`);
    else report(BAD_ALLOW, comment.at, `say which rule and why: // kit-lint-allow: <rule> (<reason>), with a rule of ${Object.keys(RULES).join(", ")}`);
  }

  for (const { at, text } of strings) {
    const value = text.replace(CONTINUED, "");
    for (const hex of value.matchAll(HEX)) {
      // "#421" in a sentence is an issue's number; alone it is a colour
      if (!/[a-f]/i.test(hex[0]) && hex[0].length <= 5 && hex[0] !== value.trim()) continue;
      let from = hex.index;
      for (const cut of text.matchAll(CONTINUED)) if (cut.index <= from) from += cut[0].length;
      report("no-raw-color", at + from);
    }
  }
  for (const call of code.matchAll(/(?<![\w$])(?:rgb|hsl)a?\s*\(/gi)) report("no-raw-color", call.index);
  for (const call of bare.matchAll(/\.\s*(?:bg|(?:\w+_)?color|text_bg)\s*\(\s*0x/gi)) report("no-raw-color", call.index);

  for (const root of bare.matchAll(new RegExp(`(?<![\\w$])(?:${rawNames(bare)})\\s*(?=\\(\\s*\\))`, "g"))) {
    // every one of them: an exception is for its own line, not for the rest of the chain
    const calls = chain(bare, closing(bare, root.index + root[0].length));
    const focused = calls.some((call) => call.name === "track_focus");
    for (const { name, at, from, to } of calls) {
      if (name === "on_click") report("no-raw-button", at);
      if ((name === "on_key_down" && focused) || (name === "role" && TYPED_IN.test(code.slice(from, to)))) report("no-raw-input", at);
    }
  }

  // whatever it is called on, a component too: a `Stack` over the window is no more of a dialog
  for (const root of bare.matchAll(/(?<![\w$.])[\w$]+(?:\s*\.\s*[\w$]+)*?\s*(?=\()/g)) {
    const said = new Set();
    for (const call of chain(bare, closing(bare, root.index + root[0].length))) {
      const name = call.name === "inset" && /^\s*0\s*$/.test(code.slice(call.from, call.to)) ? "inset_0" : call.name;
      said.add(name);
      // the call that makes it an overlay, and each one after it that would have
      const covers = COVERS.filter((names) => names.every((one) => said.has(one)));
      if (name === "fixed" || (said.has("absolute") && covers.some((names) => name === "absolute" || names.includes(name)))) report("no-raw-modal", call.at);
    }
  }

  for (const call of bare.matchAll(/\.\s*(text_size|rounded(?:_[a-z]+)?)\s*\(/g)) {
    if (LENGTH.test(code.slice(call.index + call[0].length))) report(call[1] === "text_size" ? "no-raw-text-size" : "no-raw-radius", call.index);
  }

  const imports = /(?<![\w$.])(?:import|export)\b[^;"'`()]*?\bfrom\s*["']|(?<![\w$.])import\s*["']|(?<![\w$.])(?:import|require)\s*\(\s*["'`]/g;
  for (const one of code.matchAll(imports)) {
    const at = one.index + one[0].length;
    const module = strings.find((string) => string.at === at)?.text;
    // not a `from "` that is itself in a string
    if (module !== undefined && !MODULES.has(module) && !/^\.\.?\//.test(module)) report("no-banned-imports", at, `"${module}": ${RULES["no-banned-imports"]}`);
  }

  return [...found].filter(([key]) => !allowed.has(key)).map(([, one]) => one).sort((a, b) => a.line - b.line || a.rule.localeCompare(b.rule));
}

// ---- the command ----

function files(path) {
  if (!statSync(path).isDirectory()) return [path];
  const found = [];
  const seen = new Set(); // a link can lead back to a folder it is in
  const walk = (dir) => {
    const real = realpathSync(dir);
    if (seen.has(real)) return;
    seen.add(real);
    for (const name of readdirSync(dir)) {
      const at = join(dir, name);
      const stat = statSync(at, { throwIfNoEntry: false }); // of what a link leads to, as the window reads it
      if (stat?.isDirectory()) walk(at);
      else if (stat?.isFile() && /\.[jt]s$/.test(name) && !name.endsWith(".d.ts")) found.push(at);
    }
  };
  walk(path);
  return found.sort();
}

const TYPE = /\{(?:[^{}]|\{(?:[^{}]|\{[^{}]*\})*\})*\}/g;
/** (without its comments) */
const OWN_CORE = /\b(?:function|async) command\(|\bcommand(?::| =) (?:async\b|tell\b|\()|^(?![^]*from "\.\/core")[^]*\bdeckhand: (?:\{|[A-Z]{2})/;

/** What in `defaults` isn't as `list` says: a file with more or fewer `any`, and a test with a core of its own that isn't there, or one that has none; and a name without a file. */
function lists(defaults, { any, own_core }) {
  const read = (folder) => files(join(defaults, folder)).map((path) => [relative(join(defaults, folder), path), readFileSync(path, "utf8")]);
  const count = (source) => (source.match(/\/\*\*[^]*?\*\//g) ?? []).flatMap((said) => said.replace(/\n\s*\*/g, "\n").match(TYPE) ?? []).join().match(/\bany\b|\*/g)?.length ?? 0;
  const said = (name, have, want, words) => (have === want ? [] : [`${name}: ${words}`]);
  const anys = read("panels").flatMap(([name, source]) => said(`panels/${name}`, count(source), any[name] ?? 0, `${count(source)} times \`any\`, and the list says ${any[name] ?? 0}: say the type (lib/store.d.ts), or take the number down`));
  const cores = read("tests").filter(([name]) => name !== "core.ts").flatMap(([name, source]) => said(`tests/${name}`, OWN_CORE.test(scan(source).code), own_core.includes(name), own_core.includes(name) ? "it has no core of its own any more: take it off the list" : "a core of its own: use the one of tests/core.ts"));
  const gone = [...Object.keys(any).map((name) => `panels/${name}`), ...own_core.map((name) => `tests/${name}`)].filter((name) => !existsSync(join(defaults, name)));
  return [...anys, ...cores, ...gone.map((name) => `${name}: there is no such file: take it off the list`)];
}

function check(paths) {
  let all;
  try {
    all = paths.flatMap(files);
  } catch (error) {
    console.error(`check-ui-kit: ${error.message}`);
    return 2;
  }
  if (all.length === 0) {
    console.error(`check-ui-kit: no .js or .ts file in ${paths.join(", ")}`);
    return 2;
  }
  const problems = all.flatMap((path) => lint(readFileSync(path, "utf8"), relative(process.cwd(), path) || path));
  for (const { path, line, rule, message } of problems) console.log(`${path}:${line}: [${rule}] ${message}`);
  const listed = realpathSync(paths[0]) === realpathSync(PANELS) ? lists(dirname(PANELS), JSON.parse(readFileSync(BASELINE, "utf8"))) : [];
  for (const one of listed) console.log(one);
  problems.push(...listed);
  console.log(problems.length > 0 ? `check-ui-kit: FAILED: ${problems.length} violation(s) in ${all.length} file(s)` : `check-ui-kit: ok (${all.length} file(s), 0 violations)`);
  return problems.length > 0 ? 1 : 0;
}

// ---- its own test ----

/** What it is, the snippet, and the violations it has, as `line rule`. */
const CASES = [
  ["short hex", `Text.new("a").text_color("#fff")`, ["1 no-raw-color"]],
  ["hex with alpha, on its own line", `div()\n  .bg('#1a2b3c80')`, ["2 no-raw-color"]],
  ["hex in a template", "const c = `${a ? `#1a2b3c` : b}`;", ["1 no-raw-color"]],
  ["digits alone are a colour", `div().bg("#333")`, ["1 no-raw-color"]],
  ["rgb()", `div().bg(rgb(1, 2, 3))`, ["1 no-raw-color"]],
  ["rgba() in a string", `div().bg("rgba(0, 0, 0, 0.5)")`, ["1 no-raw-color"]],
  ["hsl() and hsla()", `a(hsl(1, 2, 3));\nb(hsla(1, 2, 3, 1));`, ["1 no-raw-color", "2 no-raw-color"]],
  ["numeric colours", `div().bg(0x1a2b3c);\ndiv().text_color(0xffffff);\ndiv().border_color( 0xff );`, ["1 no-raw-color", "2 no-raw-color", "3 no-raw-color"]],
  ["a colour in a comment", `// #fff and rgb(1, 2, 3)\n/* .bg(0xff)\n #1a2b3c */ Text.new("a")`, []],
  ["an issue's number, a mask", `Text.new("Fixes #421"); const mask = 0xff & flags;`, []],
  ["an anchor and a private field", `const a = "guide.md#face-off"; class A { #fade = 1; }`, []],

  ["a div with a click", `div().p(4).on_click(() => go())`, ["1 no-raw-button"]],
  ["over lines, after children", `div()\n  .child(Text.new("a) b"))\n  .on_click(() => {})`, ["3 no-raw-button"]],
  ["h_flex, by another name", `import { h_flex as line } from "gpui-kit";\nline().on_click(f)`, ["2 no-raw-button"]],
  ["behind when()", `div().when(ready, (el) => el.p(4).on_click(f))`, ["1 no-raw-button"]],
  ["a child's click is the child's", `div().child(Button.new("a").on_click(f)).children(rows.map((r) => Row.new().on_click(f)))`, []],
  ["a div in a component", `Stack.new().child(div().on_click(f))`, ["1 no-raw-button"]],
  ["a button in parentheses", `(div().p(4)).on_click(f)`, ["1 no-raw-button"]],
  ["a choice in parentheses", `return ((ready ? div().p(4) : Card.new()))\n  .p(1)\n  .on_click(f)`, ["3 no-raw-button"]],
  ["in parentheses behind when()", `div().when(ready, (el) => (el.p(4)).on_click(f))`, ["1 no-raw-button"]],
  ["the parentheses of a call are not the div's", `wrap(div()).on_click(f); Row.new().child((div())).on_click(f)`, []],
  ["every click of a chain", `div()\n  .when(a, (el) => el.on_click(f)) // kit-lint-allow: no-raw-button (measured by hand)\n  .when(b, (el) => el.on_click(g))\n  .on_click(h)`, ["3 no-raw-button", "4 no-raw-button"]],

  ["a home-made input", `div().id("name").role("text_input").track_focus(this.focus).on_key_down(f)`, ["1 no-raw-input"]],
  ["by its role alone", `div().role("textbox");\nh_flex().role('multiline_text_input');\ndiv().role(find ? "search_input" : "group")`, ["1 no-raw-input", "2 no-raw-input", "3 no-raw-input"]],
  ["by its keys, in either order", `div().track_focus(a).on_key_down(f);\nv_flex().on_key_down(f).track_focus(a)`, ["1 no-raw-input", "2 no-raw-input"]],
  ["an input in parentheses", `(div().track_focus(a)).on_key_down(f)`, ["1 no-raw-input"]],
  ["every key handler of a chain", `div().track_focus(a)\n  .when(a, (el) => el.on_key_down(f)) // kit-lint-allow: no-raw-input (a game's keys)\n  .when(b, (el) => el.on_key_down(g))`, ["3 no-raw-input"]],
  ["no input: another role, keys or focus alone", `div().role("group").on_key_down(f); div().track_focus(a); Input.new(this.name).label("text_input")`, []],

  ["a scrim", `div().absolute().inset_0().child(x)`, ["1 no-raw-modal"]],
  ["a scrim the other way round", `div().size_full()\n  .absolute()`, ["2 no-raw-modal"]],
  ["inset(0)", `div().absolute().inset(0)`, ["1 no-raw-modal"]],
  ["a scrim from a component", `Stack.new().absolute().inset_0()`, ["1 no-raw-modal"]],
  ["a scrim by its width and height", `div().absolute().w_full().h_full()`, ["1 no-raw-modal"]],
  ["as wide as what it is in is no scrim", `div().absolute().w_full().top_0()`, []],
  ["a scrim in parentheses", `(div().absolute()).inset_0();\n(div()).absolute().size_full();\n(div().fixed())`, ["1 no-raw-modal", "2 no-raw-modal", "3 no-raw-modal"]],
  ["every scrim of a chain", `div().absolute()\n  .when(a, (el) => el.inset_0()) // kit-lint-allow: no-raw-modal (a drop target)\n  .when(b, (el) => el.inset_0())\n  .when(c, (el) => el.fixed())`, ["3 no-raw-modal", "4 no-raw-modal"]],
  ["fixed()", `div().fixed()`, ["1 no-raw-modal"]],
  ["a corner mark is no scrim", `div().absolute().top_0().right_0()`, []],
  ["inset by a token", `Stack.new().inset("md")`, []],

  ["text_size(px())", `div().text_size(px(13))`, ["1 no-raw-text-size"]],
  ["text_size of a number or a string", `div().text_size(13);\nText.new("a").text_size("0.8rem")`, ["1 no-raw-text-size", "2 no-raw-text-size"]],
  ["rounded(px())", `div().rounded(px(6))`, ["1 no-raw-radius"]],
  ["one corner", `div().rounded_tl(6)`, ["1 no-raw-radius"]],

  ["react", `import React from "react";`, ["1 no-banned-imports"]],
  ["preact, a part of it", `import { h } from 'preact/hooks'`, ["1 no-banned-imports"]],
  ["tailwindcss for its effect", `import "tailwindcss";`, ["1 no-banned-imports"]],
  ["node:fs over lines", `import {\n  readFileSync,\n} from "node:fs";`, ["3 no-banned-imports"]],
  ["fs and child_process", `const fs = require("fs");\nconst run = await import("child_process");`, ["1 no-banned-imports", "2 no-banned-imports"]],
  ["export from", `export { a } from "node:path";`, ["1 no-banned-imports"]],
  ["the ones there are", `import { View } from "gpui-kit";\nimport * as ui from "deckhand-ui";\nimport { run } from "deckhand";\nimport { shallow } from "../../lib/store.js";`, []],
  ["an import in words", `Text.new('import x from "react"')`, []],

  ["allowed with a reason", `div().bg("#fff") // kit-lint-allow: no-raw-color (a user's own colour)`, []],
  ["allowed for another rule", `div().bg("#fff") // kit-lint-allow: no-raw-radius (a user's own colour)`, ["1 no-raw-color"]],
  ["allowed on another line", `// kit-lint-allow: no-raw-color (a user's own colour)\ndiv().bg("#fff")`, ["2 no-raw-color"]],
  ["bare allow", `div().bg("#fff") // kit-lint-allow:`, ["1 bad-allow", "1 no-raw-color"]],
  ["allow without a reason", `div().bg("#fff") // kit-lint-allow: no-raw-color`, ["1 bad-allow", "1 no-raw-color"]],
  ["allow with an empty reason", `div().bg("#fff") // kit-lint-allow: no-raw-color ( )`, ["1 bad-allow", "1 no-raw-color"]],
  ["allow of no rule", `Text.new("a") // kit-lint-allow: no-such-rule (because)`, ["1 bad-allow"]],

  ["quotes in an expression", `const q = /["'\`]/; div().bg("#fff")`, ["1 no-raw-color"]],
  ["a slash that divides", `const half = (a + b) / 2; const t = "/"; div().rounded(6)`, ["1 no-raw-radius"]],
  ["a slash after n++ and n--", `const n = counter++ / 2; div().on_click(f)\nconst m = a[0]-- / 2; div().on_click(f) // a / b`, ["1 no-raw-button", "2 no-raw-button"]],
  ["a slash after ++n and a + +n", `const n = ++i / 2; div().on_click(f);\nconst m = a + /["]/.exec(b); div().on_click(f)`, ["1 no-raw-button", "2 no-raw-button"]],
  ["a slash after a field named as a keyword", `const n = it.of / 2; div().on_click(f) // a / b`, ["1 no-raw-button"]],
  ["a colour over continued lines", `div().bg("#1a\\\n2b3c");\ndiv().bg('\\\r\n#1a2\\\r\nb3c');\ndiv().bg("#ff\\\u2028f")`, ["1 no-raw-color", "4 no-raw-color", "6 no-raw-color"]],
  ["code after a comment that U+2028, U+2029 or a return ends", `// a\u2028div().on_click(f) // b\u2029div().on_click(f) // c\rdiv().on_click(f)`, ["2 no-raw-button", "3 no-raw-button", "4 no-raw-button"]],
  ["an exception ends with its line", `div() // kit-lint-allow: no-raw-button (a reason)\u2028.on_click(f)`, ["2 no-raw-button"]],
  [
    "a panel as it should be",
    `import { View } from "gpui-kit";
import { Button, Card, FormModal, OverlayState, Row, Text } from "deckhand-ui";
export default class extends View {
  init() { this.modal = OverlayState.new("modal"); }
  render() {
    return Card.new().inset("lg").w(320).child(Text.new(\`\${1 / 2} jobs\`).size("sm").ink("muted"))
      .child(Row.new().on_click(() => this.modal.open()).child(Button.new("a").label("Create job").variant("primary")))
      .child(FormModal.new(this.modal, "New job"));
  }
}`,
    [],
  ],
];

function selfTest() {
  const failures = [];
  const expect = (name, got, want) => {
    if (JSON.stringify(got) !== JSON.stringify(want)) failures.push(`${name}: got ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`);
  };
  for (const [name, source, want] of CASES) expect(name, lint(source, "case.js").map(({ line, rule }) => `${line} ${rule}`), want);
  const seen = new Set(CASES.flatMap(([, , want]) => want.map((one) => one.split(" ")[1])));
  for (const rule of [...Object.keys(RULES), BAD_ALLOW]) if (!seen.has(rule)) failures.push(`no case fails with ${rule}`);

  // the command: what it finds, how it says it, and its exit code
  const dir = mkdtempSync(join(realpathSync(tmpdir()), "check-ui-kit-"));
  try {
    const run = (...args) => {
      const { status, stdout } = spawnSync(process.execPath, [SELF, ...args], { cwd: dir, encoding: "utf8" });
      return { status, first: stdout.split("\n")[0] };
    };
    mkdirSync(join(dir, "panels", "deep"), { recursive: true });
    writeFileSync(join(dir, "panels", "types.d.ts"), `declare const a: "#fff";`);
    expect("a folder without a script", run("panels").status, 2);
    writeFileSync(join(dir, "panels", "good.js"), `Text.new("a")`);
    expect("a clean folder", run("panels"), { status: 0, first: "check-ui-kit: ok (1 file(s), 0 violations)" });
    writeFileSync(join(dir, "panels", "deep", "bad.ts"), `\ndiv().bg("#fff")`);
    expect("a folder with a violation", run("panels"), { status: 1, first: `${join("panels", "deep", "bad.ts")}:2: [no-raw-color] ${RULES["no-raw-color"]}` });
    writeFileSync(join(dir, "outside.txt"), `div().on_click(f)`);
    mkdirSync(join(dir, "linked"));
    symlinkSync(join(dir, "outside.txt"), join(dir, "linked", "main.js"));
    expect("a link to a script", run("linked"), { status: 1, first: `${join("linked", "main.js")}:1: [no-raw-button] ${RULES["no-raw-button"]}` });
    mkdirSync(join(dir, "around"));
    writeFileSync(join(dir, "around", "good.js"), `Text.new("a")`);
    symlinkSync("..", join(dir, "around", "up"));
    symlinkSync("nowhere", join(dir, "around", "gone.js"));
    symlinkSync(join(dir, "panels", "deep"), join(dir, "around", "deep"));
    expect("links to folders, around and to nothing", run("around"), { status: 1, first: `${join("around", "deep", "bad.ts")}:2: [no-raw-color] ${RULES["no-raw-color"]}` });
    mkdirSync(join(dir, "tests"));
    writeFileSync(join(dir, "tests", "a.test.ts"), `load({ deckhand: { ...WINDOW, async command(it) {} } });`);
    writeFileSync(join(dir, "tests", "b.test.ts"), `import { standIn } from "./core";\nload({ deckhand: { ...WINDOW, ...deckhand } }); expect({ command: "ls" });`);
    writeFileSync(join(dir, "panels", "good.js"), `/** Not any. @param {{ a: any, b: (c: any) => void }} d */`);
    expect("lists that say it", lists(dir, { any: { "good.js": 2 }, own_core: ["a.test.ts"] }), []);
    expect("lists that don't", lists(dir, { any: { "good.js": 3 }, own_core: ["b.test.ts"] }).map((one) => one.split(":")[0]), ["panels/good.js", "tests/a.test.ts", "tests/b.test.ts"]);
    writeFileSync(join(dir, "tests", "b.test.ts"), `// not from "./core"\nload({ deckhand: { command: mine } });`);
    writeFileSync(join(dir, "panels", "good.js"), `/**\n * @param {{\n *   a: *,\n * }} d **bold**\n */`);
    expect("a star, a comment and names without files", lists(dir, { any: { "good.js": 1, "gone.js": 1 }, own_core: ["a.test.ts", "gone.ts"] }).map((one) => one.split(":")[0]), ["tests/b.test.ts", "panels/gone.js", "tests/gone.ts"]);
    expect("one file of it", run(join("panels", "good.js")).status, 0);
    expect("no such file", run("nowhere").status, 2);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }

  for (const failure of failures) console.log(`check-ui-kit: self-test: ${failure}`);
  console.log(failures.length > 0 ? `check-ui-kit: self-test FAILED: ${failures.length}` : `check-ui-kit: self-test ok (${CASES.length} snippets, ${Object.keys(RULES).length + 1} rules)`);
  return failures.length > 0 ? 1 : 0;
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(SELF)) {
  const args = process.argv.slice(2);
  process.exitCode = args[0] === "--self-test" ? selfTest() : check(args.length > 0 ? args : [PANELS]);
}

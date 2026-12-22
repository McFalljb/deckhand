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
// It reads text, not types: an element kept in a variable is not followed to its later calls.

import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const SELF = fileURLToPath(import.meta.url);
const PANELS = join(dirname(SELF), "..", "window", "defaults", "panels");

/** What a panel can import besides its own files (AGENTS.md, "What there is to import"). */
const MODULES = new Set(["deckhand", "deckhand-ui", "gpui-kit"]);

const RULES = {
  "no-raw-color": "a colour comes from the theme: use ink(), tone() or variant()",
  "no-raw-button": "a pressable div has no focus, keyboard or state: use Button, IconButton or Row",
  "no-raw-modal": "an overlay needs a scrim, focus and Escape: use FormModal, FormSheet, ConfirmModal or CommandPalette",
  "no-raw-text-size": "a text size comes from the theme: use Text with size()",
  "no-raw-radius": "a corner comes from the theme: use Card, Button or another component that has one",
  "no-banned-imports": "a panel imports deckhand, deckhand-ui, gpui-kit and its own files by a relative path",
};
const BAD_ALLOW = "bad-allow";

// ---- reading JavaScript ----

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
      const found = source.indexOf(line ? "\n" : "*/", i + 2);
      const end = found < 0 ? source.length : line ? found : found + 2;
      comments.push({ at: i, line, text: source.slice(i + 2, line || found < 0 ? end : end - 2).trim() });
      blank(code, i, end);
      blank(bare, i, end);
      i = end;
    } else if (c === '"' || c === "'") {
      let end = i + 1;
      while (end < source.length && source[end] !== c && source[end] !== "\n") end += source[end] === "\\" ? 2 : 1;
      text(i + 1, Math.min(end, source.length));
      last = "x";
      i = end + 1;
    } else if (c === "`") {
      i = template(i + 1);
    } else if (c === "/" && /^$|[(,=:[!&|?{};+\-*%<>~^]$|^(return|typeof|case|in|of|do|else|void|delete|throw|new|await|yield)$/.test(last)) {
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
    } else if (/[\w$]/.test(c)) {
      last = /^[\w$]+/.exec(source.slice(i, i + 256))[0];
      i += last.length;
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

/** The calls chained from `from` on, `.name(…)` after `.name(…)`: each one's name, place and arguments' place. */
function chain(bare, from) {
  const calls = [];
  const next = /\s*\??\.\s*([\w$]+)\s*(?=\()/y;
  for (let at = from; ; ) {
    next.lastIndex = at;
    const call = next.exec(bare);
    if (!call) return calls;
    const open = next.lastIndex;
    at = closing(bare, open);
    calls.push({ name: call[1], at: open - call[0].trimStart().length + 1, from: open + 1, to: at - 1 });
    // `el` in `.when(ready, (el) => el.on_click(…))` is the same element
    if (call[1] === "when" || call[1] === "map") {
      const args = bare.slice(open + 1, at - 1);
      const inner = /(?:\(\s*([\w$]+)\s*\)|\b([\w$]+))\s*=>/.exec(args);
      const name = inner && (inner[1] ?? inner[2]);
      if (name) for (const use of args.slice(inner.index + inner[0].length).matchAll(new RegExp(`(?<![\\w$.])${name.replaceAll("$", "\\$")}(?=\\s*\\.)`, "g"))) calls.push(...chain(bare, open + 1 + inner.index + inner[0].length + use.index + name.length));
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
/** A length as it is written: `13`, `"13px"`, `px(13)`. */
const LENGTH = /^\s*(?:px\s*\(|rems?\s*\(|["'`]?\s*\.?\d)/;

/** Every violation in one file, by line. */
export function lint(source, path) {
  const { code, bare, comments, strings } = scan(source);
  const starts = [0];
  for (let i = 0; i < source.length; i++) if (source[i] === "\n") starts.push(i + 1);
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
    for (const hex of text.matchAll(HEX)) {
      // "#421" in a sentence is an issue's number; alone it is a colour
      if (/[a-f]/i.test(hex[0]) || hex[0].length > 5 || hex[0] === text.trim()) report("no-raw-color", at + hex.index);
    }
  }
  for (const call of code.matchAll(/(?<![\w$])(?:rgb|hsl)a?\s*\(/gi)) report("no-raw-color", call.index);
  for (const call of bare.matchAll(/\.\s*(?:bg|(?:\w+_)?color|text_bg)\s*\(\s*0x/gi)) report("no-raw-color", call.index);

  for (const root of bare.matchAll(new RegExp(`(?<![\\w$])(?:${rawNames(bare)})\\s*(?=\\(\\s*\\))`, "g"))) {
    const click = chain(bare, closing(bare, root.index + root[0].length)).find((call) => call.name === "on_click");
    if (click) report("no-raw-button", click.at);
  }

  // whatever it is called on, a component too: a `Stack` over the window is no more of a dialog
  for (const root of bare.matchAll(/(?<![\w$.])[\w$]+(?:\s*\.\s*[\w$]+)*?\s*(?=\()/g)) {
    const calls = chain(bare, closing(bare, root.index + root[0].length));
    const has = (...names) => names.every((name) => calls.some((call) => call.name === name));
    const covers = has("inset_0") || has("size_full") || has("top_0", "bottom_0", "left_0", "right_0") || calls.some((call) => call.name === "inset" && /^\s*0\s*$/.test(code.slice(call.from, call.to)));
    const over = calls.find((call) => call.name === "fixed") ?? (covers && calls.find((call) => call.name === "absolute"));
    if (over) report("no-raw-modal", over.at);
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
  return readdirSync(path, { recursive: true, withFileTypes: true })
    .filter((entry) => entry.isFile() && /\.[jt]s$/.test(entry.name) && !entry.name.endsWith(".d.ts"))
    .map((entry) => join(entry.parentPath, entry.name))
    .sort();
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

  ["a scrim", `div().absolute().inset_0().child(x)`, ["1 no-raw-modal"]],
  ["a scrim the other way round", `div().size_full()\n  .absolute()`, ["2 no-raw-modal"]],
  ["inset(0)", `div().absolute().inset(0)`, ["1 no-raw-modal"]],
  ["a scrim from a component", `Stack.new().absolute().inset_0()`, ["1 no-raw-modal"]],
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

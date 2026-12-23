#!/usr/bin/env node
// The window's native screens (Rust) are built from the design system: `deckhand-kit` pieces and the
// theme's tokens, never a size or a colour typed by hand. check-ui-kit.mjs is the same for the panels.
//
//   node scripts/check-native-kit.mjs                    fails on a raw value the baseline does not have
//   node scripts/check-native-kit.mjs --list             every raw value there is, the baseline's too
//   node scripts/check-native-kit.mjs --update-baseline  lowers the baseline to what is left; never raises it
//   node scripts/check-native-kit.mjs --self-test
//
// Each violation is a line `path:line: [rule] message`; the exit code is 1 with any, 2 when it cannot
// run. Where a rule has to be broken, say which and why at the end of that line:
//
//   .left(px(x - 2.0)) // kit-lint-allow: no-raw-size (centres the mark on the click)
//
// The screens that were there before the check have raw values still: tests/native-kit-baseline.json
// has how many, per file and rule. A count that goes up fails, and one that went down fails until the
// baseline is lowered, so it only ever goes down.
//
// Read are window/src and the crates that use GPUI, without deckhand-kit (it is where raw values
// belong) and without `#[cfg(test)]` code. It reads text, not types: `px(height)` passes whatever
// `height` is, but `px(ROW_HEIGHT)` does not, as a constant is a size typed by hand.

import { existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const SELF = fileURLToPath(import.meta.url);
const ROOT = join(dirname(SELF), "..");
const BASELINE = "tests/native-kit-baseline.json";
const LOWER = "node scripts/check-native-kit.mjs --update-baseline";

const RULES = {
  "no-raw-size": "a size comes from the theme: use cx.kit().spacing(), typography() or radius_sm/md/lg(), or a deckhand-kit piece",
  "no-raw-color": "a colour comes from the theme: use a role of cx.kit().palette()",
};
const BAD_ALLOW = "bad-allow";
const STALE_ALLOWLIST = "stale-allowlist";
const STALE_BASELINE = "stale-baseline";

/**
 * Where raw values belong for good, and why: a file, or a function or constant of it (`file#name`, all of
 * that name). What only has not been moved to the kit yet is the baseline's. An entry that hides nothing
 * fails. Not here, as they are not read at all: ghostty-sys (no GPUI) and metal_tests.rs (tests).
 */
const ALLOWLIST = {
  "window/crates/deckhand-terminal/src/grid.rs": "the terminal's cells: glyphs and lines placed on the font's measured grid, in the colours the program set; no elements",
  "window/crates/deckhand-terminal/src/view.rs#paint": "paints those cells, the selection, the matches and the thumb on whole device pixels",
  "window/crates/deckhand-terminal/src/view.rs#paint_cursor": "the cursor's shapes are parts of a cell",
  "window/crates/deckhand-terminal/src/view.rs#paint_shine": "goes over the selection's cells one by one",
  "window/crates/deckhand-surfaces/src/slot.rs#paint": "black behind a page's or an app's frame, and over it to dim it: it is not the theme's",
  "window/crates/deckhand-browser/src/view.rs#over": "marks placed at the page's own coordinates, kept inside its edges",
  "window/crates/deckhand-browser/src/view.rs#bounds_for_range": "the caret's rectangle told to the input method; nothing is drawn",
  "window/crates/deckhand-app-tab/src/view.rs#overlay": "the app's boxes and their label, at the frame's own coordinates",
  "window/src/app.rs#run_window": "the window's first and least size, told to the system",
  "window/src/protected.rs#check": "points just inside the prompt's edges that are tested for what covers them; nothing is drawn",
};

// ---- reading Rust ----

const TOKEN = /\/\/[^\n]*|\/\*|(?<!\w)(?:b|c)?r(#*)"[\s\S]*?"\1|"(?:\\[\s\S]|[^"\\])*"|'(?:\\.[^'\n]*|[^\\'\n])'/gu;

/** The source with comments and strings blanked (`bare`, as long as the source), and both with their places. */
function scan(source) {
  const comments = [];
  const strings = [];
  let bare = "";
  let last = 0;
  TOKEN.lastIndex = 0;
  for (let token; (token = TOKEN.exec(source)); ) {
    const at = token.index;
    let end = TOKEN.lastIndex;
    if (token[0] === "/*") {
      // they nest
      const edge = /\/\*|\*\//g;
      edge.lastIndex = end;
      for (let depth = 1; depth > 0; ) {
        const next = edge.exec(source);
        depth += next?.[0] === "/*" ? 1 : next ? -1 : -depth;
        end = next ? edge.lastIndex : source.length;
      }
      TOKEN.lastIndex = end;
    }
    const text = source.slice(at, end);
    if (text[0] === "/") comments.push({ at, text });
    else if (text[0] !== "'") strings.push({ at, text });
    bare += source.slice(last, at) + text.replace(/[^\n]/g, " ");
    last = end;
  }
  return { bare: bare + source.slice(last), comments, strings };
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

/** The place after the item (a function, a module, a constant) that starts at `at`: its body or its semicolon. */
function itemEnd(bare, at) {
  for (let i = at; i < bare.length; i++) {
    if (bare[i] === ";") return i + 1;
    if (bare[i] === "{") return closing(bare, i);
    if (bare[i] === "(" || bare[i] === "[") i = closing(bare, i) - 1;
  }
  return bare.length;
}

const TEST_ITEM = /#\[cfg\((?:test|all\(test\b[^\]]*\))\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?(?:(?:async|const|unsafe)\s+)*(?:mod\s+(\w+)|fn\b|impl\b)/g;

// ---- the rules ----

/** The calls that make a length from a number. */
const LENGTH = /(?<![\w.]|\bfn\s+)(?:px|rems|Rems|(?:Pixels|Rems)::from)\s*(?=\()/g;
/** A number with a fraction, as a length's is: `px(num(i + 1)?)` has none. */
const FLOAT = /(?<![\w.])\d[\d_]*(?:\.(?:\d[\d_]*|(?![\w.]))(?:e[+-]?\d+)?|e[+-]?\d+|(?=_?f(?:32|64)))/g;
/** A constant, but for a type's own limits (`f32::MAX`). */
const CONSTANT = /(?<!\b(?:f32|f64|Pixels)::)\b[A-Z][A-Z0-9_]+\b(?!\s*(?:::|[({<]))/;
/**
 * GPUI's own scales: `.p_2()`, `.neg`ative ones, `.w_px()`, `.text_sm()`, `.rounded_md()`. Not a part of
 * what it is in (`.w_full()`, `.w_1_2()`), nor nothing (`.p_0()`), nor a pill (`.rounded_full()`), nor the
 * standard's hairline and indicator (`.border_1()`, `.border_2()`), which have no token.
 */
const SHORTCUT = new RegExp(
  String.raw`\.\s*(?:` +
    [
      String.raw`(?:[mp][trblxy]?|gap(?:_[xy])?|(?:min_|max_)?(?:w|h|size)|inset|top|bottom|left|right)(?:_neg)?_(?:0p5|[1-9]\d*(?:p5)?|px)`,
      String.raw`text_(?:xs|sm|base|lg|xl|[23]xl)`,
      String.raw`rounded(?:_(?:[trbl]|tl|tr|bl|br))?_(?:xs|sm|md|lg|xl|[23]xl)`,
      String.raw`border(?:_[trblxy])?_(?:[3-9]|\d\d)`,
    ].join("|") +
    String.raw`)\s*\(\s*\)`,
  "g",
);

/** The calls that make a colour. `it.hsla()` is not one: that is how a token's colour is read. */
const COLOR = /(?<![\w.]|\bfn\s+)(?:(?:rgb|hsl)a?|black|white|red|green|blue|yellow|opaque_grey)\s*(?=\()/g;
/** `Hsla { … }`, where it is a value and not the type before a body. */
const COLOR_FIELDS = /(?<![\w.]|->\s*(?:\w+::)*|\b(?:for|impl|struct)\s+(?:\w+::)*)(?:Hsla|Rgba)\s*(?=\{)/g;
/**
 * `0x1a2b3c` or `0x1a2b_3cff`, given to something. What is before it is looked at once there is a `0x`:
 * from every place, over long runs of blanks, it took Node 22 minutes.
 */
const HEX_NUMBER = /0x(?<=[(,[:=]\s*0x)(?:[\da-f]_?){6}(?:(?:[\da-f]_?){2})?(?:u32)?(?!\w)/gi;
const HEX_TEXT = /#(?:[0-9a-f]{8}|[0-9a-f]{6}|[0-9a-f]{3,4})(?![\w-])/gi;

/**
 * One file: its `problems`, the modules it has in files of their own for tests only (`tests`), and the
 * places of the functions and constants named in `regions` (`places`, a list for each).
 */
export function lint(source, path, regions = []) {
  const { bare: whole, comments, strings } = scan(source);

  const tests = [];
  const skipped = [];
  for (const item of whole.matchAll(TEST_ITEM)) {
    const end = itemEnd(whole, item.index + item[0].length);
    if (item[1] && whole[end - 1] === ";") tests.push(item[1]);
    skipped.push([item.index, end]);
  }
  const tested = (at) => skipped.some(([from, to]) => at >= from && at < to);
  let bare = whole;
  for (const [from, to] of skipped) bare = bare.slice(0, from) + bare.slice(from, to).replace(/[^\n]/g, " ") + bare.slice(to);

  const problems = [];
  const lineOf = (at) => source.slice(0, at).split("\n").length;
  const report = (rule, at, end) => {
    const said = source.slice(at, end).replace(/\s+/g, " ");
    problems.push({ path, at, line: lineOf(at), rule, message: `\`${said.length > 60 ? `${said.slice(0, 59)}…` : said}\`: ${RULES[rule]}` });
  };

  for (const call of bare.matchAll(LENGTH)) {
    const open = call.index + call[0].length;
    const end = closing(bare, open);
    const args = bare.slice(open + 1, end - 1);
    const typed = [...args.matchAll(FLOAT)].some(([number]) => Number(number.replaceAll("_", "")) !== 0);
    if (typed || CONSTANT.test(args)) report("no-raw-size", call.index, end);
  }
  for (const call of bare.matchAll(SHORTCUT)) report("no-raw-size", call.index, call.index + call[0].length);

  let made = 0; // the end of the last colour: the number in it is not another
  for (const one of [...bare.matchAll(COLOR), ...bare.matchAll(COLOR_FIELDS), ...bare.matchAll(HEX_NUMBER)].sort((a, b) => a.index - b.index)) {
    if (one.index < made) continue;
    const open = one.index + one[0].length;
    made = one[0].startsWith("0") ? open : closing(bare, open);
    report("no-raw-color", one.index, made);
  }
  for (const { at, text } of strings) {
    if (tested(at)) continue;
    for (const hex of text.matchAll(HEX_TEXT)) {
      // "#421" in a sentence is an issue's number; alone it is a colour
      if (!/[a-f]/i.test(hex[0]) && hex[0].length <= 5 && `"${hex[0]}"` !== text) continue;
      report("no-raw-color", at + hex.index, at + hex.index + hex[0].length);
    }
  }

  const allowed = new Set();
  for (const { at, text } of comments) {
    if (tested(at) || !/^\/[/*]+!?\s*kit-lint-allow/.test(text)) continue;
    const said = /^\/\/\s*kit-lint-allow:\s*([\w-]+)\s*\(\s*[^\s)].*\)\s*$/.exec(text);
    if (said && Object.hasOwn(RULES, said[1])) allowed.add(`${lineOf(at)} ${said[1]}`);
    else problems.push({ path, at, line: lineOf(at), rule: BAD_ALLOW, message: `say which rule and why: // kit-lint-allow: <rule> (<reason>), with a rule of ${Object.keys(RULES).join(", ")}` });
  }

  const places = regions.map((name) => [...bare.matchAll(new RegExp(String.raw`\b(?:fn|const|static)\s+${name}\b`, "g"))].map(({ index }) => [index, itemEnd(bare, index)]));
  return { problems: problems.filter(({ line, rule }) => !allowed.has(`${line} ${rule}`)).sort((a, b) => a.at - b.at), tests, places };
}

// ---- the window's sources ----

/** Every .rs file of `root`'s window that can draw, by its path from `root`. */
function sources(root) {
  const crates = join(root, "window", "crates");
  const draws = existsSync(crates)
    ? readdirSync(crates).filter((name) => {
        const manifest = join(crates, name, "Cargo.toml");
        return name !== "deckhand-kit" && existsSync(manifest) && /gpui|deckhand-kit/.test(readFileSync(manifest, "utf8"));
      })
    : [];
  return ["window/src", ...draws.map((name) => `window/crates/${name}/src`)]
    .filter((dir) => existsSync(join(root, dir)))
    .flatMap((dir) => readdirSync(join(root, dir), { recursive: true }).map((name) => `${dir}/${name.replaceAll("\\", "/")}`))
    .filter((path) => path.endsWith(".rs"))
    .sort();
}

/** The raw values of `root`'s window that `allowlist` does not have, and what is wrong with it. */
function survey(root, allowlist) {
  const paths = sources(root);
  const tests = new Set();
  const all = [];
  const unused = new Set(Object.keys(allowlist));
  for (const path of paths) {
    const names = Object.keys(allowlist).flatMap((entry) => (entry.startsWith(`${path}#`) ? [entry.slice(path.length + 1)] : []));
    const found = lint(readFileSync(join(root, path), "utf8"), path, names);
    // where Rust looks for `mod name;`
    const dir = path.replace(/(?:\/(?:lib|main|mod))?\.rs$/, "");
    for (const name of found.tests) tests.add(`${dir}/${name}`);
    for (const problem of found.problems) {
      const inside = names.filter((_, i) => found.places[i].some(([from, to]) => problem.at >= from && problem.at < to)).map((name) => `${path}#${name}`);
      const entries = Object.hasOwn(allowlist, path) ? [path, ...inside] : inside;
      if (problem.rule === BAD_ALLOW || entries.length === 0) all.push(problem);
      else for (const entry of entries) unused.delete(entry);
    }
  }
  const forTests = (path) => [...tests].some((test) => path === `${test}.rs` || path.startsWith(`${test}/`));
  const stale = [...unused].map((entry) => ({ path: "scripts/check-native-kit.mjs", line: 1, rule: STALE_ALLOWLIST, message: `"${entry}" hides nothing: remove it from ALLOWLIST` }));
  return { files: paths.filter((path) => !forTests(path)).length, problems: all.filter(({ path }) => !forTests(path)), stale };
}

// ---- the baseline ----

/** `{ path: { rule: count } }`, in order. */
function count(problems) {
  const counts = {};
  for (const { path, rule } of problems) {
    counts[path] ??= {};
    counts[path][rule] = (counts[path][rule] ?? 0) + 1;
  }
  return counts;
}

function readBaseline(root) {
  const baseline = JSON.parse(readFileSync(join(root, BASELINE), "utf8"));
  for (const [path, rules] of Object.entries(baseline)) {
    for (const [rule, n] of Object.entries(rules)) {
      if (!Object.hasOwn(RULES, rule) || !Number.isInteger(n) || n < 1) throw new Error(`${BASELINE}: "${path}": "${rule}": ${n} is not a rule and how many (at least 1)`);
    }
  }
  return baseline;
}

const line = ({ path, line, rule, message }) => `${path}:${line}: [${rule}] ${message}`;
const total = (problems) => Object.keys(RULES).map((rule) => `${rule} ${problems.filter((one) => one.rule === rule).length}`).join(", ");

/** The check of `root`'s window: its exit code, and what it prints. */
export function check(root = ROOT, { allowlist = ALLOWLIST, update = false } = {}) {
  let baseline;
  let found;
  try {
    baseline = readBaseline(root);
    found = survey(root, allowlist);
    if (found.files === 0) throw new Error("no .rs file in window/src or window/crates");
  } catch (error) {
    return { status: 2, lines: [`check-native-kit: ${error.message}`] };
  }
  const { files, problems, stale } = found;
  const known = problems.filter(({ rule }) => rule !== BAD_ALLOW);
  const now = count(known);
  const lines = [...problems.filter(({ rule }) => rule === BAD_ALLOW), ...stale].map(line);
  const lowered = [];
  for (const path of [...new Set([...Object.keys(now), ...Object.keys(baseline)])].sort()) {
    for (const rule of Object.keys(RULES)) {
      const [is, was] = [now[path]?.[rule] ?? 0, baseline[path]?.[rule] ?? 0];
      if (is > was) {
        const raised = known.filter((one) => one.path === path && one.rule === rule);
        lines.push(...raised.map(line), `${path}:${raised[0].line}: [${rule}] ${is} raw value(s), the baseline has ${was}: take the new one(s) out (for a file that moved, move its entry in ${BASELINE})`);
      } else if (is < was) lowered.push(`${path}:1: [${STALE_BASELINE}] ${rule}: ${is} raw value(s) left, the baseline has ${was}: lower it with ${LOWER}`);
    }
  }
  if (update && lines.length > 0) return { status: 1, lines: [...lines, "check-native-kit: FAILED: the baseline is only ever lowered, and was left as it is"] };
  if (update) {
    writeFileSync(join(root, BASELINE), `${JSON.stringify(now, null, 2)}\n`);
    return { status: 0, lines: [`check-native-kit: ${BASELINE}: ${lowered.length} count(s) lowered; left: ${total(known)}`] };
  }
  lines.push(...lowered);
  if (lines.length > 0) return { status: 1, lines: [...lines, "check-native-kit: FAILED"] };
  return { status: 0, lines: [`check-native-kit: ok (${files} file(s), no new raw values; the baseline has ${total(known)})`] };
}

// ---- its own test ----

/** What it is, the snippet, and the violations it has, as `line rule`. */
const CASES = [
  ["px and rems of a number", `div().p(px(6.)).w(px(220.0))\n.gap(rems(0.5)).h(gpui_kit::px(1e2))`, ["1 no-raw-size", "1 no-raw-size", "2 no-raw-size", "2 no-raw-size"]],
  ["a number in a sum", `px((width - 24.0).max(0.0)); px(2. * m); px(-1_000f32)`, ["1 no-raw-size", "1 no-raw-size", "1 no-raw-size"]],
  ["another way to a length", `let a = Pixels::from(12.); let b = Rems(1.5);`, ["1 no-raw-size", "1 no-raw-size"]],
  ["a constant is typed by hand too", `const ROW: Pixels = px(28.);\ndiv().h(px(ROW_HEIGHT)).w(px(Self::WIDTH)).p(px(SIZE.0))`, ["1 no-raw-size", "2 no-raw-size", "2 no-raw-size", "2 no-raw-size"]],
  ["a token, a measure and nothing", `div().p(px(s.md)).px(px(cx.kit().spacing().sm)).w(px(size)).left(px(at.0 as f32 / scale)).top(px(0.)).h(px(0.0)); px(f32::MAX); px(num(i + 1)?)`, []],
  ["GPUI's scales", `div().p_2().px_3().gap_x_1p5()\n.text_sm().rounded_md().rounded_tl_lg()\n.w_4().min_h_64().mt_neg_2().w_px().border_4()`, [...Array(3).fill("1 no-raw-size"), ...Array(3).fill("2 no-raw-size"), ...Array(5).fill("3 no-raw-size")]],
  ["over lines", `div()\n  .p_4\n  ()\n  .w(px(\n    12.,\n  ))`, ["2 no-raw-size", "4 no-raw-size"]],
  ["parts, nothing, pills and hairlines", `div().w_full().w_1_2().h_auto().p_0().inset_0().rounded_full().rounded_none().border_1().border_b_2().text_center().line_clamp_2()`, []],
  ["a function of that name", `fn px(v: f32) -> u32 { 2.0 }\nit.px(6.0); ScrollDelta::Pixels(d)`, []],

  ["rgb, rgba, hsla and hsl", `div().bg(rgb(0x1a2b3c))\n.bg(gpui_kit::rgba(0x1a2b_3cff))\n.bg(hsla(0.1, 0.2, 0.3, 1.)).bg(hsl(1., 2., 3.))`, ["1 no-raw-color", "2 no-raw-color", "3 no-raw-color", "3 no-raw-color"]],
  ["a colour by its fields", `let c = Hsla { a: 0.8, ..ground };\nlet d: Hsla = gpui_kit::Rgba { r, g, b, a }.into();`, ["1 no-raw-color", "2 no-raw-color"]],
  ["a colour's name", `fill(b, black()); fill(b, Hsla::white())`, ["1 no-raw-color", "1 no-raw-color"]],
  ["hex by itself", `let c = |hex: u32| paint(hex);\nc(0x1414_15ff); let d = 0x93b5ff; [0x112233_u32]`, ["2 no-raw-color", "2 no-raw-color", "2 no-raw-color"]],
  ["hex in a string", `parse("#1a2b3c"); parse("#333"); parse(r##"<g fill="#fff"/>"##)`, ["1 no-raw-color", "1 no-raw-color", "1 no-raw-color"]],
  ["a token's colour, a type, other numbers", `fn ink(c: Color) -> Hsla { p.text.muted.hsla() }\nimpl From<Color> for Hsla { }\nfn rgb(self) -> gpui_kit::Rgba { x.rgb() }\nlet n = bytes / 0x10_0000; let m = f(0xff, 0x2500); say("Fixes #421"); gpui_kit::transparent_black()`, []],

  ["comments and strings are not code", `// px(6.) and rgb(0xffffff)\n/* .p_2() /* px(1.) */ "#fff" */\nsay("px(6.) \\" .p_2()"); say(r#"a " px(6.)"#);`, []],
  ["a quote, a lifetime", `fn a<'a>(b: &'a str) { x('"'); div().p_2() } // '\nlet c = '\\''; div().p_2(); y('"')`, ["1 no-raw-size", "2 no-raw-size"]],
  ["tests are not screens", `#[cfg(test)]\nmod tests {\n  fn a() { px(6.); rgb(0xffffff); say("#fff") } // kit-lint-allow\n}\n#[cfg(all(test, target_os = "macos"))]\n#[allow(x)]\npub(crate) fn b(c: [u8; 2]) { px(6.) }\nfn d() { px(6.) }`, ["8 no-raw-size"]],
  ["what is not only for tests", `#[cfg(any(test, feature = "test-hooks"))]\nfn a() { px(6.) }\n#[cfg(not(test))]\nfn b() { px(6.) }`, ["2 no-raw-size", "4 no-raw-size"]],

  ["allowed with a reason", `div().p(px(6.)).w(px(7.)) // kit-lint-allow: no-raw-size (the cell's own)`, []],
  ["allowed for another rule", `div().p(px(6.)) // kit-lint-allow: no-raw-color (the cell's own)`, ["1 no-raw-size"]],
  ["allowed on another line", `// kit-lint-allow: no-raw-size (the cell's own)\ndiv().p(px(6.))`, ["2 no-raw-size"]],
  ["bare allow", `div().p_2() // kit-lint-allow:`, ["1 no-raw-size", "1 bad-allow"]],
  ["allow without a reason", `div().p_2() // kit-lint-allow: no-raw-size`, ["1 no-raw-size", "1 bad-allow"]],
  ["allow with an empty reason", `div().p_2() // kit-lint-allow: no-raw-size ( )`, ["1 no-raw-size", "1 bad-allow"]],
  ["allow of no rule", `div() // kit-lint-allow: no-raw-button (because)`, ["1 bad-allow"]],
];

function selfTest() {
  const failures = [];
  const expect = (name, got, want) => {
    if (JSON.stringify(got) !== JSON.stringify(want)) failures.push(`${name}: got ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`);
  };
  for (const [name, source, want] of CASES) expect(name, lint(source, "case.rs").problems.map(({ line, rule }) => `${line} ${rule}`), want);
  const seen = new Set(CASES.flatMap(([, , want]) => want.map((one) => one.split(" ")[1])));
  for (const rule of [...Object.keys(RULES), BAD_ALLOW]) if (!seen.has(rule)) failures.push(`no case fails with ${rule}`);

  // the whole check, on a window of its own
  const root = mkdtempSync(join(realpathSync(tmpdir()), "check-native-kit-"));
  try {
    const write = (path, text) => {
      mkdirSync(dirname(join(root, path)), { recursive: true });
      writeFileSync(join(root, path), text);
    };
    const [desk, view, kit] = ["window/src/desk.rs", "window/crates/pane/src/view.rs", "window/crates/deckhand-kit/src/lib.rs"];
    const baseline = (counts) => write(BASELINE, JSON.stringify(counts));
    const left = () => JSON.parse(readFileSync(join(root, BASELINE), "utf8"));
    const run = (options = {}) => {
      const { status, lines } = check(root, { allowlist: {}, ...options });
      return { status, said: lines.slice(0, -1).map((one) => one.replace(/(\]).*/, "$1")) };
    };
    const ok = { status: 0, said: [] };

    write("window/crates/pane/Cargo.toml", `[dependencies]\ngpui-kit.workspace = true`);
    write("window/crates/deckhand-kit/Cargo.toml", `[dependencies]\ngpui-kit.workspace = true`);
    write("window/crates/wire/Cargo.toml", `[dependencies]\nserde.workspace = true`);
    expect("no baseline", run().status, 2);
    baseline({});
    expect("no sources", run().status, 2);
    write(kit, `fn a() { px(6.) }`);
    write("window/crates/wire/src/lib.rs", `const FLAG: u32 = 0x0800_0100;`);
    write("window/crates/pane/tests/view.rs", `fn a() { px(6.) }`);
    write("window/src/main.rs", `mod desk;\n#[cfg(test)]\nmod checks;`);
    write("window/src/checks.rs", `fn a() { px(6.) }`);
    write("window/src/checks/deep.rs", `fn a() { px(6.) }`);
    expect("the kit, a crate that draws nothing, tests", run(), ok);

    write(desk, `fn a() { px(6.); px(7.) }`);
    expect("a new file with raw values", run(), { status: 1, said: Array(3).fill(`${desk}:1: [no-raw-size]`) });
    baseline({ [desk]: { "no-raw-size": 2 } });
    expect("as many as the baseline", run(), ok);
    write(desk, `fn a() { px(6.); px(7.); px(8.) }`);
    expect("one more on the same line", run(), { status: 1, said: Array(4).fill(`${desk}:1: [no-raw-size]`) });
    expect("the baseline is not raised", [run({ update: true }).status, left()], [1, { [desk]: { "no-raw-size": 2 } }]);
    write(desk, `fn a() { px(6.); rgb(0xffffff) }`);
    expect("one rule's is not another's", run(), { status: 1, said: [`${desk}:1: [no-raw-color]`, `${desk}:1: [no-raw-color]`, `${desk}:1: [${STALE_BASELINE}]`] });
    expect("nor lowered while another goes up", [run({ update: true }).status, left()], [1, { [desk]: { "no-raw-size": 2 } }]);
    write(desk, `fn a() { px(6.) }`);
    expect("one fewer", run(), { status: 1, said: [`${desk}:1: [${STALE_BASELINE}]`] });
    expect("the baseline is lowered", [run({ update: true }).status, left(), run()], [0, { [desk]: { "no-raw-size": 1 } }, ok]);
    rmSync(join(root, desk));
    expect("a file that went", run(), { status: 1, said: [`${desk}:1: [${STALE_BASELINE}]`] });
    expect("its entry goes", [run({ update: true }).status, left(), run()], [0, {}, ok]);
    write(desk, `fn a() {} // kit-lint-allow: no-raw-size`);
    expect("a bad allow has no baseline", [run(), run({ update: true }).status], [{ status: 1, said: [`${desk}:1: [${BAD_ALLOW}]`] }, 1]);
    write(desk, ``);

    write(view, `const CELL: Pixels = px(8.);\nfn paint() { px(6.) }\nfn render() { px(7.) }`);
    const cells = { [`${view}#CELL`]: "cells", [`${view}#paint`]: "cells" };
    expect("one function and one constant are allowed", run({ allowlist: cells }), { status: 1, said: Array(2).fill(`${view}:3: [no-raw-size]`) });
    expect("a whole file is", run({ allowlist: { [view]: "cells" } }), ok);
    const stale = { status: 1, said: [`scripts/check-native-kit.mjs:1: [${STALE_ALLOWLIST}]`] };
    expect("an entry for nothing", run({ allowlist: { [view]: "cells", [`${view}#gone`]: "cells" } }), stale);
    expect("an entry for a file that went", run({ allowlist: { [view]: "cells", "window/src/gone.rs": "cells" } }), stale);
    baseline({ [desk]: { "no-raw-size": 0 } });
    expect("a baseline that is none", run().status, 2);
  } finally {
    rmSync(root, { recursive: true, force: true });
  }

  for (const failure of failures) console.log(`check-native-kit: self-test: ${failure}`);
  console.log(failures.length > 0 ? `check-native-kit: self-test FAILED: ${failures.length}` : `check-native-kit: self-test ok (${CASES.length} snippets, ${Object.keys(RULES).length} rules and the ratchet)`);
  return failures.length > 0 ? 1 : 0;
}

if (process.argv[1] && realpathSync(process.argv[1]) === realpathSync(SELF)) {
  const [option, ...more] = process.argv.slice(2);
  if (more.length > 0 || ![undefined, "--list", "--update-baseline", "--self-test"].includes(option)) {
    console.error("usage: node scripts/check-native-kit.mjs [--list | --update-baseline | --self-test]");
    process.exitCode = 2;
  } else if (option === "--self-test") process.exitCode = selfTest();
  else if (option === "--list") for (const one of survey(ROOT, ALLOWLIST).problems) console.log(line(one));
  else {
    const { status, lines } = check(ROOT, { update: option === "--update-baseline" });
    for (const one of lines) (status === 2 ? console.error : console.log)(one);
    process.exitCode = status;
  }
}

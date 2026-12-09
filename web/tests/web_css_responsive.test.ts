import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";

const here = dirname(fileURLToPath(import.meta.url));
const srcDir = join(here, "..", "src");
const appDir = join(srcDir, "app");
const css = readFileSync(join(srcDir, "app.css"), "utf8");

test("every static CSS class referenced in web/src/app/*.tsx is defined in web/src/app.css", () => {
  const defined = new Set([...css.matchAll(/\.([a-zA-Z_-][a-zA-Z0-9_-]*)/g)].map((m) => m[1]));
  const missing: string[] = [];

  for (const file of readdirSync(appDir)) {
    if (!file.endsWith(".tsx")) continue;
    const text = readFileSync(join(appDir, file), "utf8");
    for (const m of text.matchAll(/class="([^"]+)"/g)) {
      for (const cls of m[1].split(/\s+/)) {
        if (cls && !defined.has(cls)) missing.push(`${file}: .${cls}`);
      }
    }
  }

  assert.deepEqual(missing, [], `Undefined CSS classes found:\n${missing.join("\n")}`);
});

test("all 11 mod bar & mod panel classes and key responsive/overflow rules exist in web/src/app.css", () => {
  for (const cls of [
    ".mod-bars",
    ".mod-bar",
    ".mod-bar-text",
    ".mod-badge",
    ".pill-btn",
    ".mod-panel",
    ".mod-panel-head",
    ".mod-panel-table",
    ".mod-panel-table-wrap",
    ".mod-panel-md",
    ".mod-panel-btns",
    ".mod-panel-btn",
    ".machine-name",
    ".mod-icon",
    ".view-switch",
    ".set-nav-list",
    ".ch-phone-sheet-scrim",
    ".action-items-panel",
    ".composer-input",
    ".mod-prompt-form",
    ".file-err-text",
    ".right-scrim",
  ]) {
    assert.ok(css.includes(cls), `expected ${cls} in web/src/app.css`);
  }

  // Responsive breakpoints & container queries
  assert.match(css, /@media\s*\(min-width:\s*761px\)\s*and\s*\(max-width:\s*1080px\)/);
  assert.match(css, /@container\s+set-card\s*\(max-width:\s*520px\)/);
  assert.match(css, /@container\s+set-card\s*\(max-width:\s*360px\)/);
  assert.match(css, /@media\s*\(max-width:\s*920px\)/);
  assert.match(css, /@container\s+job-sheet\s*\(max-width:\s*760px\)/);

  // Bell popover viewport clamping
  assert.match(css, /\.popover\s*\{[^}]*max-width:\s*calc\(100vw\s*-\s*16px\)/s);

  // Deck card harmonized to --bg-panel
  assert.match(css, /\.card\s*\{[^}]*background:\s*var\(--bg-panel\)/s);

  // Topbar & search-pill overflow protection
  assert.match(css, /\.topbar\s*\{[^}]*overflow:\s*hidden;[^}]*min-width:\s*0;/s);
  assert.match(css, /\.search-pill\s*\{[^}]*flex-shrink:\s*1;[^}]*min-width:\s*0;/s);

  // Desktop Changes bars wrap cleanly
  assert.match(css, /\.ch-bar,\s*\.ch-file-bar\s*\{\s*flex-wrap:\s*wrap;\s*\}/);
});

test("applyTermCovered disables stdin and blurs on cover, and re-enables stdin without calling focus on uncover", async () => {
  const res = await build({
    stdin: {
      contents: `export { applyTermCovered } from "./term.ts";`,
      resolveDir: srcDir,
      loader: "ts",
    },
    bundle: true,
    write: false,
    format: "esm",
    plugins: [
      {
        name: "stub-xterm",
        setup(b) {
          b.onResolve({ filter: /^@xterm\// }, (args) => ({ path: args.path, namespace: "stub" }));
          b.onLoad({ filter: /.*/, namespace: "stub" }, () => ({
            contents: `export class Terminal {}; export class FitAddon {};`,
            loader: "js",
          }));
        },
      },
    ],
  });
  const mod = await import(`data:text/javascript;base64,${Buffer.from(res.outputFiles[0].text).toString("base64")}`);
  const applyTermCovered = mod.applyTermCovered as (
    term: { options: { disableStdin?: boolean }; textarea?: { inputMode: string }; focus: () => void; blur: () => void },
    keyboardOn: boolean,
    covered: boolean,
  ) => void;

  let focusCalls = 0;
  let blurCalls = 0;
  const term = {
    options: { disableStdin: false },
    textarea: { inputMode: "text" },
    focus() {
      focusCalls++;
    },
    blur() {
      blurCalls++;
    },
  };

  // covered: false -> true disables stdin, sets inputMode="none", and blurs (no focus).
  applyTermCovered(term, true, true);
  assert.equal(term.options.disableStdin, true);
  assert.equal(term.textarea.inputMode, "none");
  assert.equal(blurCalls, 1);
  assert.equal(focusCalls, 0);

  // covered: true -> false re-enables stdin without calling focus() or blur().
  applyTermCovered(term, true, false);
  assert.equal(term.options.disableStdin, false);
  assert.equal(term.textarea.inputMode, "text");
  assert.equal(blurCalls, 1);
  assert.equal(focusCalls, 0, "uncovering must never call term.focus()");

  // If keyboardOn is false, uncovering keeps stdin disabled.
  applyTermCovered(term, false, false);
  assert.equal(term.options.disableStdin, true);
  assert.equal(term.textarea.inputMode, "none");
  assert.equal(focusCalls, 0);
});

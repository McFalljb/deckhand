import { test } from "node:test";
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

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

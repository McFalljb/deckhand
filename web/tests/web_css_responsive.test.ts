import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { build } from "esbuild";
import { FakeEvent, flush, loadBundle, withDom } from "./fakedom.ts";

const here = dirname(fileURLToPath(import.meta.url));
const srcDir = join(here, "..", "src");
const css = readFileSync(join(srcDir, "app.css"), "utf8");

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

test("compact: visual viewport resize triggers the keyboard layout even with a tall layout viewport", async () => {
  const b = await loadBundle(`export { start } from "./App.tsx";`);
  await withDom(b, async ({ root }) => {
    const vv = Object.assign(root.ownerDocument.createElement("div"), { height: 844, offsetTop: 0 });
    Object.assign(window, { innerHeight: 844, visualViewport: vv });
    // start() opens the link: give it a socket that never connects, so nothing real outlives the
    // test (Node 22's WebSocket fails later with an ErrorEvent the fake DOM's Event rejects).
    class InertSocket {
      static CONNECTING = 0; static OPEN = 1; static CLOSING = 2; static CLOSED = 3;
      readyState = 0; binaryType = "";
      onopen = null; onmessage = null; onclose = null; onerror = null;
      send() {}
      close() { this.readyState = 3; }
    }
    const saved = { location: globalThis.location, fetch: globalThis.fetch, WebSocket: globalThis.WebSocket };
    try {
      Object.assign(globalThis, { location: { hash: "" }, fetch: async () => ({ ok: false }), WebSocket: InertSocket });
      b.start(root);
      await flush();
      for (const height of [844, 400, 570, 571, 844]) {
        vv.height = height;
        vv.dispatchEvent(new FakeEvent("resize"));
        const html = root.ownerDocument.documentElement;
        assert.equal(html.style["--vvh"], `${height}px`);
        assert.equal(html.dataset.kbd === "1", height <= 570, `visual height ${height}`);
      }
      const tree = readFileSync(join(srcDir, "uitree", "uitree.css"), "utf8");
      assert.match(tree, /\[data-kbd="1"\] \.uit-host-compact:has\(\.uit-full-bleed \.term:focus-within\)\s*\{\s*padding-bottom: 0;\s*\}/);
      assert.match(tree, /\[data-uit-key="deckhand\.compact_home"\] > \[data-uit-key="header"\] > \[data-uit-key="top"\]\s*\{\s*padding-right: calc\(var\(--uit-tap\) \+ 4px\);\s*\}/);
    } finally {
      Object.assign(globalThis, saved);
    }
  });
});

// Review W14 r1: on a phone the This browser button sits in the top-right corner, clear of the
// terminal key bar.
test("compact: the This browser button is top-right, never over the phone terminal's bottom bars", () => {
  const rule = /\.device-btn\.phone\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
  assert.match(rule, /width:\s*var\(--tap\)/, rule);
  assert.match(rule, /height:\s*var\(--tap\)/, rule);
  assert.match(rule, /(^|;|\s)top:\s*calc\(/, rule);
  assert.match(rule, /(^|;|\s)right:\s*calc\(/, rule);
  assert.match(rule, /bottom:\s*auto/, rule);
  assert.match(rule, /left:\s*auto/, rule);
});

test("compact: the PTY flexes between two fixed 38px rows in the visual viewport", () => {
  const tree = readFileSync(join(srcDir, "uitree", "uitree.css"), "utf8");
  assert.match(css, /#app\s*\{[^}]*height: var\(--vvh\)/);
  const bar = /\.keybar\s*\{([^}]*)\}/.exec(css)?.[1] ?? "";
  for (const rule of ["height: 38px", "flex: none", "padding: 3px", "gap: 2px"]) assert.ok(bar.includes(rule), rule);
  assert.match(css, /\.phone-term \.term \{ inset: 6px 6px 0 8px;/);
  assert.match(tree, /\[data-uit-key="session_head"\]\s*\{[^}]*height: 38px;[^}]*padding-right: 42px/);
  assert.match(css, /:has\([^{}]*session_head[^{}]*\.device-btn\.phone\s*\{[^}]*width: 38px;[^}]*height: 38px/);
});

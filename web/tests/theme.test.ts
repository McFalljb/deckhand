// The theme pipeline: the four shared theme files are its only source, the committed outputs are
// what they give, every look is whole, and components name tokens, never colours.

import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";
// @ts-expect-error a plain JavaScript build tool, with no types
import { generate, NAMES, readThemes } from "../tools/theme.mjs";
import { THEMES } from "../src/theme.gen.ts";
import { resolveMode, resolveTheme } from "../src/theme.ts";

const web = join(dirname(fileURLToPath(import.meta.url)), "..");
const src = join(web, "src");
const read = (p: string) => readFileSync(join(web, p), "utf8");
const sources = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => /\.(tsx?|css)$/.test(f));

test("the Lua UI tree client is gone: no uitree folder, import or data-uit-key rule", () => {
  assert.equal(existsSync(join(src, "uitree")), false);
  for (const f of sources) assert.doesNotMatch(read(`src/${f}`), /data-uit-key|uitree|\buit-/, f);
});

test("theme.mjs reads window/defaults/themes/*.json and nothing else", () => {
  const tool = read("tools/theme.mjs");
  assert.deepEqual([...tool.matchAll(/readFileSync\(([^;]*?), "utf8"\)/g)].map((m) => m[1]), ["join(dir, `${n}.json`)"]);
  assert.match(tool, /const dir = join\(web, "\.\.", "window", "defaults", "themes"\);/);
  assert.doesNotMatch(tool, /\.odin|\.lua/);
});

test("the committed theme files are the generator's output now", () => {
  const { css, ts } = generate();
  assert.equal(read("src/theme.gen.css"), css, "run: node tools/theme.mjs");
  assert.equal(read("src/theme.gen.ts"), ts, "run: node tools/theme.mjs");
});

test("eight looks, each defining every variable the tokens name, with its own terminal palette", () => {
  const css = read("src/theme.gen.css");
  const used = new Set([...css.slice(0, css.indexOf(":root {")).matchAll(/var\((--dh-[\w-]+)\)/g)].map((m) => m[1]));
  assert.ok(used.size > 40);
  const themes: any = readThemes();
  for (const name of NAMES) {
    for (const mode of ["dark", "light"] as const) {
      const at = css.indexOf(`:root[data-theme="${name}"][data-mode="${mode}"] {`);
      assert.ok(at > 0, `${name} ${mode}`);
      const block = css.slice(at, css.indexOf("}", at));
      const has = new Set([...block.matchAll(/(--dh-[\w-]+):/g)].map((m) => m[1]));
      assert.deepEqual([...used].filter((v) => !has.has(v)), [], `${name} ${mode}`);
      assert.deepEqual((THEMES as any)[name][mode].terminal, themes[name][mode].terminal);
    }
  }
});

test("a theme's name: the old looks lead to the ones that replaced them, an unknown one to the default", () => {
  for (const n of NAMES) assert.equal(resolveTheme(n), n);
  assert.equal(resolveTheme("graphite"), "standard");
  assert.equal(resolveTheme("study06"), "deckhand");
  for (const n of ["", "nope", undefined, null, "constructor", "__proto__"]) assert.equal(resolveTheme(n), "deckhand");
  assert.deepEqual([resolveMode("light", false), resolveMode("dark", true), resolveMode("system", true), resolveMode(undefined, false)], ["light", "dark", "light", "dark"]);
});

test("no component or hand-written style has a raw colour", () => {
  const raw = /#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch)\(/i;
  for (const f of sources) {
    if (/\.gen\.|wire/.test(f)) continue;
    const code = read(`src/${f}`).replace(/\/\*[\s\S]*?\*\//g, "").replace(/(^|\s)\/\/.*$/gm, "");
    const m = raw.exec(code);
    assert.equal(m, null, `${relative(web, join(src, f))}: ${m?.[0]}`);
  }
});

test("every colour utility in a component names a token there is (a wrong one is no style at all)", () => {
  const css = read("src/theme.gen.css");
  const names = (ns: string) => new Set([...css.matchAll(new RegExp(`--${ns}-([\\w-]+):`, "g"))].map((m) => m[1]));
  const color = names("color");
  const own = { bg: names("background-color"), text: names("text-color"), border: names("border-color") } as Record<string, Set<string>>;
  // the words of these utilities that are not colours
  const other = /^(?:xs|sm|md|lg|xl|input|code|left|right|center|[btlrxy](?:-\d)?|\d|collapse|\[.*)$/;
  let seen = 0;
  for (const f of sources.filter((x) => /\.tsx?$/.test(x) && !/\.gen\./.test(x))) {
    for (const m of read(`src/${f}`).matchAll(/(?<=["'`\s:])(bg|text|border)-([a-z][\w-]*)(?=["'`\s])/g)) {
      const [, kind, name] = m;
      if (other.test(name) || name.startsWith("text-")) continue;
      seen++;
      assert.ok(own[kind].has(name) || color.has(name), `${f}: ${m[0]}`);
    }
  }
  assert.ok(seen > 100, `${seen}`);
});

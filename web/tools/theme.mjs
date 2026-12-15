// Exports the looks (Graphite, the default, then Warm, Ghostty and Study 06; dark and light) from the native app's tokens to the web
// client: chrome colours from src/theme.odin, terminal colours from src/core/term_palette.odin.
// Writes web/src/theme.gen.css (CSS variables) and web/src/theme.gen.ts (xterm.js colours).
// Run by build.mjs; the outputs are committed so typecheck and tests need no build.

import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const web = join(dirname(fileURLToPath(import.meta.url)), "..");
const repo = join(web, "..");

// The `.<Look> = { … }` block of the table that starts with `table :=`.
function block(src, table, look = "Graphite") {
  const at = src.indexOf(table + " :=");
  if (at < 0) throw new Error(`no ${table} in the Odin source`);
  const g = src.indexOf("." + look + " =", at);
  if (g < 0) throw new Error(`no ${look} in ${table}`);
  return tableBody(src, g, `${look} in ${table}`);
}

function tableBody(src, start, name) {
  const open = src.indexOf("{", start);
  let depth = 0;
  for (let i = open; i < src.length; i++) {
    if (src[i] === "{") depth++;
    else if (src[i] === "}" && --depth === 0) return src.slice(open + 1, i);
  }
  throw new Error(`unclosed ${name} block`);
}

function hex(nums) {
  const [r, g, b, a = 255] = nums.map((n) => Number(n));
  const h = (x) => x.toString(16).padStart(2, "0");
  return a === 255 ? `#${h(r)}${h(g)}${h(b)}` : `rgba(${r}, ${g}, ${b}, ${(a / 255).toFixed(3)})`;
}

function rgba(s) {
  return hex(s.split(",").map((x) => x.trim()).filter(Boolean));
}

function chrome(body) {
  const out = {};
  for (const m of body.matchAll(/(\w+)\s*=\s*\{([^}]*)\}/g)) out[m[1]] = rgba(m[2]);
  return out;
}

function term(body) {
  const one = (name) => rgba(body.match(new RegExp(`${name}\\s*=\\s*\\{([^}]*)\\}`))[1]);
  const ansiBody = body.slice(body.indexOf("ansi"));
  const ansi = [...ansiBody.matchAll(/\{(0x[^}]*)\}/g)].map((m) => rgba(m[1]));
  if (ansi.length !== 16) throw new Error("expected 16 ANSI colours");
  return { fg: one("fg"), bg: one("bg"), cursor: one("cursor"), ansi };
}

// The editor's colours (EDITOR_COLORS: line numbers, diffs, syntax) as chrome keys.
function editor(body) {
  const out = {};
  for (const k of ["line_number", "current_line", "find_match", "diff_added", "diff_modified", "diff_removed"]) out[k] = rgba(body.match(new RegExp(`\\b${k}\\s*=\\s*\\{([^}]*)\\}`))[1]);
  for (const m of body.matchAll(/\.(\w+)\s*=\s*\{(0x[^}]*)\}/g)) out["syn_" + m[1].toLowerCase()] = rgba(m[2]);
  return out;
}

// The bundled Lua palettes are literal tables. Read only their colour literals;
// don't execute a Lua package during a web build. Check before writing any CSS.
function checkPalette(look, mode, source, native, terminal) {
  const variant = `${look} ${mode}`;
  const group = (source, name) => {
    const start = source.search(new RegExp(`\\b${name}\\s*=\\s*\\{`));
    if (start < 0) throw new Error(`${variant}: missing Lua ${name}`);
    return tableBody(source, start, `${variant} ${name}`);
  };
  const body = group(source, mode);
  const term = group(body, "term"), editor = group(body, "editor");
  const colors = (s) => Object.fromEntries([...s.matchAll(/(\w+)(?:"\])?\s*=\s*"#([\da-f]{6}(?:[\da-f]{2})?)"/gi)]
    .map(([, key, value]) => [key, hex(value.match(/../g).map((n) => parseInt(n, 16)))]));
  const ui = colors(body.replace(term, "").replace(editor, "")), code = colors(editor), tty = colors(term);
  const ansi = [...group(term, "ansi").matchAll(/"(#[\da-f]{6})"/gi)].map((m) => m[1].toLowerCase());
  const check = (name, lua, odin) => {
    if (lua !== odin) throw new Error(`${variant} ${name}: Lua ${lua}, Odin ${odin}`);
  };
  for (const [name, value] of Object.entries(native)) {
    const key = name.replace(/^syn_/, "");
    check(name, name.startsWith("syn_") || key in code ? code[key] : ui[key], value);
  }
  for (const name of ["fg", "bg", "cursor"]) check(`term.${name}`, tty[name], terminal[name]);
  check("term.ansi.length", ansi.length, terminal.ansi.length);
  terminal.ansi.forEach((value, i) => check(`term.ansi[${i}]`, ansi[i], value));
}

const theme = readFileSync(join(repo, "src/theme.odin"), "utf8");
const palette = readFileSync(join(repo, "src/core/term_palette.odin"), "utf8");
const LOOKS = ["Graphite", "Warm", "Ghostty", "Study06"];
const looks = {};
for (const L of LOOKS) {
  const dark = { ...chrome(block(theme, "THEMES", L)), ...editor(block(theme, "EDITOR_COLORS", L)) };
  const light = { ...chrome(block(theme, "THEMES_LIGHT", L)), ...editor(block(theme, "EDITOR_COLORS_LIGHT", L)) };
  looks[L.toLowerCase()] = {
    dark,
    light,
    term: {
      dark: { ...term(block(palette, "TERM_COLORS", L)), selection: dark.term_selection },
      light: { ...term(block(palette, "TERM_COLORS_LIGHT", L)), selection: light.term_selection },
    },
  };
  const lua = readFileSync(join(repo, "ui/deckhand/themes", L.toLowerCase() + ".lua"), "utf8").replace(/--.*$/gm, "");
  const look = looks[L.toLowerCase()];
  for (const mode of ["dark", "light"]) checkPalette(L, mode, lua, look[mode], look.term[mode]);
}
const { dark, light } = looks.graphite;

const KEYS = ["bg_app", "bg_sidebar", "bg_panel", "bg_elevated", "bg_field", "hover", "selected", "text", "text_secondary", "text_muted", "text_on_accent", "border", "accent", "dock_accent", "dock_bg", "dock_sel", "dock_line", "atlas_accent", "atlas_bg", "atlas_sel", "atlas_line", "selection", "scrim", "shadow", "running", "waiting", "done", "error", "line_number", "diff_added", "diff_modified", "diff_removed", "syn_plain", "syn_comment", "syn_keyword", "syn_string", "syn_escape", "syn_number", "syn_constant", "syn_function", "syn_type", "syn_property", "syn_attribute", "syn_tag", "syn_operator", "syn_punctuation", "syn_heading", "syn_link"];
const vars = (t) => KEYS.map((k) => `  --${k.replace(/_/g, "-")}: ${t[k]};`).join("\n");

// the other looks: the page sets data-look and data-light on <html> (app/App.tsx)
const others = LOOKS.slice(1)
  .map((L) => {
    const k = L.toLowerCase();
    return `:root[data-look="${k}"]:not([data-light="1"]) {\n  color-scheme: dark;\n${vars(looks[k].dark)}\n}\n:root[data-look="${k}"][data-light="1"] {\n  color-scheme: light;\n${vars(looks[k].light)}\n}\n`;
  })
  .join("");

const css = `/* Generated by web/tools/theme.mjs from src/theme.odin (every look). Do not edit. */
:root {
  color-scheme: dark;
${vars(dark)}
}
@media (prefers-color-scheme: light) {
  :root:not([data-appearance="dark"]) {
    color-scheme: light;
${vars(light).replace(/^/gm, "  ")}
  }
}
:root[data-appearance="light"] {
  color-scheme: light;
${vars(light)}
}
${others}`;

const termLooks = Object.fromEntries(Object.entries(looks).map(([k, v]) => [k, v.term]));
const ts = `// Generated by web/tools/theme.mjs from src/core/term_palette.odin (every look). Do not edit.
export interface TermColors {
  fg: string;
  bg: string;
  cursor: string;
  selection: string;
  ansi: string[];
}
export const TERM_LOOKS: Record<string, { dark: TermColors; light: TermColors }> = ${JSON.stringify(termLooks)};
`;

writeFileSync(join(web, "src/theme.gen.css"), css);
writeFileSync(join(web, "src/theme.gen.ts"), ts);

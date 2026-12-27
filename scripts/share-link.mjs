#!/usr/bin/env node
// Pi's extension has the web page's link to the core, letter for letter: web/src/net is where it is written and proved. Pi's
// package ships only its own folder, so it gets copies. `--check`: whether they are those of now (scripts/test-js.sh runs that).

import { mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";

const root = join(import.meta.dirname, ".."), to = join(root, "integrations/pi/lib/core/shared");
const read = (path) => readFileSync(join(root, path), "utf8");
const head = (from) => `// Made by scripts/share-link.mjs from ${from}. Don't edit: change it there, and run the script.\n\n`;

/** The numbers of the protocol. Its types are only for whoever checks them: they are gone when this is loaded, and don't ship. */
function protocol() {
  const from = "schema/v2/protocol.gen.ts", numbers = read(from).split("\n").filter((line) => /^export const \w+ = [\d{][^;]*;$/.test(line));
  if (!numbers.some((line) => line.includes("FRAME_BYTES_MAX"))) throw new Error(`${from} has another shape`);
  return `${head(from)}${numbers.join("\n")}\nexport type * from "../../../../../../${from}";\n`;
}
const shared = ["net/frames.ts", "net/link.ts", "net/outside.ts", "net/requests.ts", "net/streams.ts", "sha256.ts"];
const files = new Map([["net/protocol.ts", protocol()], ...shared.map((name) => [name, head(`web/src/${name}`) + read(`web/src/${name}`)])]);

// The integration is installed without schema/, including when a version is loaded through core/current.
const pi = "schema/v2/agent/pi", generated = `${pi}.gen.ts`;
files.set("pi.gen.ts", head(generated) + read(generated));
for (const path of readdirSync(join(root, pi), { recursive: true })) {
  if (path.endsWith(".md")) files.set(`pi/${path}`, read(`${pi}/${path}`));
}

if (process.argv.includes("--check")) {
  const there = readdirSync(to, { recursive: true, withFileTypes: true }).filter((it) => it.isFile()).map((it) => join(it.parentPath, it.name).slice(to.length + 1));
  const wrong = [...new Set([...files.keys(), ...there])].filter((name) => !there.includes(name) || files.get(name) !== readFileSync(join(to, name), "utf8"));
  for (const name of wrong) console.error(`integrations/pi/lib/core/shared/${name} isn't the page's: run node scripts/share-link.mjs`);
  process.exitCode = wrong.length ? 1 : 0;
} else {
  for (const [name, text] of files) {
    mkdirSync(join(to, name, ".."), { recursive: true });
    writeFileSync(join(to, name), text);
  }
}

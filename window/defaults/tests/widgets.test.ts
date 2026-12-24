// A button that leads to a part of Settings, a picker or Atlas says it by the name of a widget. One the core
// does not know (`FOCUS_WIDGETS` in `src/core/commands.odin`) is a button that only says "no such widget".

import { expect, test } from "bun:test";
import { readFileSync, readdirSync } from "node:fs";

const PANELS = new URL("../panels/", import.meta.url).pathname;
const CORE = readFileSync(new URL("../../../src/core/commands.odin", import.meta.url), "utf8");

test("every widget the panels point at is one the core has", () => {
  const [, list] = CORE.match(/^FOCUS_WIDGETS :: \[\?\]string\{([^}]*)\}/m)!;
  const known = new Set([...list.matchAll(/"([^"]+)"/g)].map(([, id]) => id));
  const parted = new Set([...known].filter((id) => id.includes(":")).map((id) => id.split(":")[0]));
  const said = (readdirSync(PANELS, { recursive: true }) as string[])
    .filter((file) => file.endsWith(".js"))
    .flatMap((file) => [...readFileSync(PANELS + file, "utf8").matchAll(/["'`](\w+):(\w+)["'`]/g)].filter(([, widget]) => parted.has(widget)).map(([, widget, part]) => ({ file, id: `${widget}:${part}` })));
  expect(said.length).toBeGreaterThan(10); // (else it no longer reads them)
  expect(said.filter(({ id }) => !known.has(id))).toEqual([]);
});

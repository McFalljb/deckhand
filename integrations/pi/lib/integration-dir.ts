// The folder of Deckhand's pi integration as Deckhand gave it to this pi.
//
// Deckhand passes its -e paths through `<data dir>/core/current/…` when that link points at the
// running core's version (src/core/pi_integration.odin), so pi's /reload after an update loads
// the new version. pi imports an extension by its realpath, though, so `import.meta.url` names
// the version's own folder (`<data dir>/core/<version>-<sha12>/…`), which a later update removes.
// Deckhand sets DECKHAND_PI_DIR to the folder its -e paths are in, and what this
// integration hands its subagents (their extensions and skills), lists for pi
// (resources_discover) or reads later (the agent defaults, rules/gpt.md, agy's MCP shim) is
// resolved from it, so it follows the link too. Subagent children inherit the variable.
//
// The cost is version skew: before a tab's /reload, its children already run the new version's
// extensions (foreground ones inside the tab's own process). So the `Symbol.for("deckhand.*")`
// registries, the `deckhand:*` events and the agy shim's config only ever grow (docs/HARNESSES.md).
import { existsSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { deckhandEnv } from "./protocol.ts";

/** The integration's root as its files were loaded (the realpath pi imported them from). */
const LOADED_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/**
 * The integration's root: DECKHAND_PI_DIR when it is an absolute folder holding
 * extensions.json, else the folder this file was loaded from. Read at each use: cheap, and a
 * test can set the variable after the import.
 */
export function integrationDir(): string {
	const dir = deckhandEnv("DECKHAND_PI_DIR"); // left in process.env for children (protocol.ts)
	if (dir && path.isAbsolute(dir) && existsSync(path.join(dir, "extensions.json"))) return dir;
	return LOADED_ROOT;
}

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
import { existsSync, realpathSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { deckhandEnv } from "./protocol.ts";

/** The integration's root as its files were loaded (the realpath pi imported them from). */
const LOADED_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");

/** An installed core's folder name under `core/`: core_key's `<version>-<sha12>` (`dev-…` for a development build). */
const CORE_KEY_RE = /^[^/]+-[0-9a-f]{12}$/;

function real(p: string): string {
	try {
		return realpathSync(p);
	} catch {
		return p;
	}
}

/** The `<data>/core` folder p is in, through `current` or an installed version's own folder; else undefined. */
function coreTree(p: string): string | undefined {
	const parts = path.resolve(p).split(path.sep);
	for (let i = parts.length - 1; i >= 2; i--) {
		if (parts[i - 1] === "core" && (parts[i] === "current" || CORE_KEY_RE.test(parts[i]))) return parts.slice(0, i).join(path.sep);
	}
	return undefined;
}

/**
 * The integration's root for code loaded from `loadedRoot`, given `given` (DECKHAND_PI_DIR):
 * `given` when it is an absolute folder holding extensions.json inside the same `<data>/core/`
 * tree as `loadedRoot`'s realpath, else `loadedRoot`. The variable stays in process.env for
 * subagent children, so every process below a pi tab inherits it; a pi that loads another copy
 * of the integration (a checkout's tests, a development core) keeps its own.
 */
export function integrationDirFor(loadedRoot: string, given: string | undefined): string {
	if (!given || !path.isAbsolute(given) || !existsSync(path.join(given, "extensions.json"))) return loadedRoot;
	const a = coreTree(given);
	const b = coreTree(real(loadedRoot));
	if (!a || !b || real(a) !== real(b)) return loadedRoot;
	return given;
}

/** The integration's root (integrationDirFor of this copy and DECKHAND_PI_DIR). Read at each use: cheap, and a test can set the variable after the import. */
export function integrationDir(): string {
	return integrationDirFor(LOADED_ROOT, deckhandEnv("DECKHAND_PI_DIR")); // left in process.env for children (protocol.ts)
}

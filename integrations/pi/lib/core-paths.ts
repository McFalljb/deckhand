// Paths into the integration a pi tab started with, kept usable after Deckhand updates.
//
// An installed core lives in `<data dir>/core/<version>-<sha12>/` (src/core/core_versions.odin),
// and a pi tab loads this integration from there. An update makes another version `current`,
// and the core then removes old versions it believes unused. A pi tab can outlive its version.
// Its own modules are already in memory, but anything it hands a child or reads later by path
// (subagent extensions and skills, the agent defaults, the bundled GPT rules, the agy MCP shim)
// would then point into a removed folder.
//
// livePath maps such a path to the same file under `core/current/`: the path through the
// link, never its realpath, so it keeps following later updates for as long as a child runs.
//
// The trade-off is version skew: an old parent then runs a newer version's child extensions,
// including foreground children, which pi-subagents loads into the parent's own process. That
// is only safe while the cross-version contracts stay compatible. Those are the
// `Symbol.for("deckhand.*")` registries on globalThis (lib/protocol.ts's DECKHAND_* slots,
// lib/agy-ledger.ts, extensions/antigravity's killers and probe), the deckhand:* events, the
// agy MCP shim's config file, and the runtime agent definition. Only add to them; never rename,
// remove or reshape. The alternative, a child with no Deckhand extensions, fails anyway:
// pi-subagents reports the missing tools, after the child has done its work.
import { existsSync } from "node:fs";
import path from "node:path";

/** An installed core's folder name under `core/`: core_key's `<version>-<sha12>` (`dev-…` for a development build). */
const CORE_KEY_RE = /^[^/]+-[0-9a-f]{12}$/;

/**
 * Returns `p` when it exists. Otherwise, when `p` is inside `<dir>/core/<version>-<sha12>/`,
 * returns the same relative path under `<dir>/core/current/` when that exists. Otherwise
 * returns `p` unchanged. With `sentinel` (a folder's path to a file it must hold), "exists"
 * means `<p>/<sentinel>` exists, so a folder that a removal emptied or left half-done counts
 * as gone. Call it when the path is used (a launch, a read), never once at module load: a
 * long-lived pi tab must recover after an update.
 *
 * Under Use previous core, `current` still names the newer build the user turned from, so an
 * old tab's children then load that build's extensions against the older running core.
 */
export function livePath(p: string, sentinel?: string): string {
	const present = (q: string) => existsSync(sentinel ? path.join(q, sentinel) : q);
	if (!p || present(p)) return p;
	const abs = path.resolve(p);
	const parts = abs.split(path.sep);
	for (let i = parts.length - 1; i >= 1; i--) {
		if (parts[i - 1] !== "core" || !CORE_KEY_RE.test(parts[i])) continue;
		const cand = [...parts.slice(0, i), "current", ...parts.slice(i + 1)].join(path.sep);
		return present(cand) ? cand : p;
	}
	return p;
}

/** A file every integration folder holds: `livePath(dir, INTEGRATION_SENTINEL)` judges the folder by it. */
export const INTEGRATION_SENTINEL = "extensions/agents/index.ts";

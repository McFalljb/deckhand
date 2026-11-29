/**
 * Deckhand's optional subagents extension (Settings → pi extensions; on by default):
 * - Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher` and
 *   `deckhand.simplifier` with pi-subagents via `pi-subagents:runtime-agent-register:v1` when
 *   pi-subagents is installed.
 * - Exposes Deckhand's bundled workflow skills (`delegate`, `adversarial-review`, `research`,
 *   `simplify`, `worktree-discipline`) and prompt templates (`/delegate`, `/review`, `/research`,
 *   `/simplify`) through pi's `resources_discover` hook (stepping back for pi-kit's overlapping
 *   names when pi-kit is also installed).
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import { discoverDeckhandResources, registerDeckhandAgents, type RegisterSummary } from "../../lib/agents.ts";
import { commandPaths } from "../../lib/claims.ts";
import { isKitGuardrails } from "../../lib/guardrails.ts";

const INTEGRATION_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

function isPiKitLoaded(pi: any): boolean {
	try {
		if (commandPaths(pi, "guardrails").some(isKitGuardrails)) return true;
		if (typeof pi?.getCommands === "function") {
			for (const c of pi.getCommands()) {
				const p = String(c?.sourceInfo?.path ?? "");
				if (/[\\/]pi-kit[\\/]/.test(p)) return true;
			}
		}
	} catch {
		// best-effort check before initialization
	}
	return false;
}

export default function deckhandAgents(pi: any) {
	let active: RegisterSummary | undefined;

	const register = () => {
		if (active) active.disposeAll();
		active = registerDeckhandAgents(pi, INTEGRATION_DIR);
	};

	pi.on("resources_discover", () => discoverDeckhandResources(INTEGRATION_DIR, isPiKitLoaded(pi)));

	pi.on("session_start", () => {
		register();
	});

	pi.on("session_shutdown", () => {
		active?.disposeAll();
		active = undefined;
	});
}

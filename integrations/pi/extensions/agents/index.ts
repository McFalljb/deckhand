/**
 * Deckhand's optional subagents extension (Settings → pi extensions; on by default): registers
 * `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher` and `deckhand.simplifier` with
 * pi-subagents via `pi-subagents:runtime-agent-register:v1` when pi-subagents is installed.
 * Pairs with Deckhand's bundled delegation, review, research, simplification and worktree skills
 * and prompt templates (pi_integration.odin).
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import { registerDeckhandAgents, type RegisterSummary } from "../../lib/agents.ts";

const INTEGRATION_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

export default function deckhandAgents(pi: any) {
	let active: RegisterSummary | undefined;

	const register = () => {
		if (active) active.disposeAll();
		active = registerDeckhandAgents(pi, INTEGRATION_DIR);
	};

	pi.on("session_start", () => {
		register();
	});

	pi.on("session_shutdown", () => {
		active?.disposeAll();
		active = undefined;
	});
}

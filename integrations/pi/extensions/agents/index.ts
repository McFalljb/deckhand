/**
 * Deckhand's optional subagents extension (Settings → pi extensions; on by default):
 * - Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher` and
 *   `deckhand.simplifier` with pi-subagents via `pi-subagents:runtime-agent-register:v1` when
 *   pi-subagents is installed, loading optional 1-file user profiles from
 *   `<PI_KIT_NOTES_DIR>/instructions/agents/<role>.md` with live refresh on `before_agent_start`.
 * - Exposes Deckhand's bundled workflow skills (`delegate`, `adversarial-review`, `research`,
 *   `simplify`, `worktree-discipline`) and prompt templates (`/delegate`, `/review`, `/research`,
 *   `/simplify`) through pi's `resources_discover` hook (stepping back for pi-kit's overlapping
 *   names when pi-kit is also installed).
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import { agentProfilesSignature, discoverDeckhandResources, registerDeckhandAgents, type RegisterSummary } from "../../lib/agents.ts";
import { commandPaths } from "../../lib/claims.ts";
import { isKitGuardrails } from "../../lib/guardrails.ts";

const INTEGRATION_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");

function notesDirFromEnv(): string | undefined {
	return process.env.PI_KIT_NOTES_DIR?.trim() || undefined;
}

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
	let lastNotesDir: string | undefined;
	let lastSig: string | undefined;

	const register = () => {
		const notesDir = notesDirFromEnv();
		// Capture the profile signature BEFORE reading profiles so an edit that lands mid-read
		// is never absorbed into lastSig and skipped on the next turn.
		const sig = agentProfilesSignature(notesDir);
		if (active) active.disposeAll();
		active = registerDeckhandAgents(pi, INTEGRATION_DIR, undefined, notesDir);
		lastNotesDir = notesDir;
		lastSig = sig;
	};

	pi.on("resources_discover", () => discoverDeckhandResources(INTEGRATION_DIR, isPiKitLoaded(pi)));

	pi.on("session_start", () => {
		register();
	});

	pi.on("before_agent_start", () => {
		const notesDir = notesDirFromEnv();
		const sig = agentProfilesSignature(notesDir);
		if (active && notesDir === lastNotesDir && sig === lastSig) return;
		register();
	});

	pi.on("session_shutdown", () => {
		active?.disposeAll();
		active = undefined;
		lastNotesDir = undefined;
		lastSig = undefined;
	});
}

/**
 * Deckhand's optional subagents extension (Settings → pi extensions; on by default):
 * - Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher`,
 *   `deckhand.simplifier`, and custom Deckhand-managed agents from
 *   `<PI_KIT_NOTES_DIR>/instructions/agents/*.md` and `<projectRoot>/.deckhand/agents/*.md`
 *   with pi-subagents via `pi-subagents:runtime-agent-register:v1`, honoring canonical YAML
 *   frontmatter, cross-provider/fallback model routing, and live refresh on `before_agent_start`
 *   and model switches.
 * - Exposes Deckhand's bundled workflow skills (`delegate`, `adversarial-review`, `research`,
 *   `simplify`, `worktree-discipline`) and prompt templates (`/delegate`, `/review`, `/research`,
 *   `/simplify`) through pi's `resources_discover` hook (stepping back for pi-kit's overlapping
 *   names when pi-kit is also installed).
 */
import path from "node:path";
import { fileURLToPath } from "node:url";
import {
	agentProfilesSignature,
	discoverDeckhandResources,
	registerDeckhandAgents,
	type DeckhandAgentSpecsOptions,
	type ModelRef,
	type RegisterSummary,
} from "../../lib/agents.ts";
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

function parentModelKey(ctx: any): string {
	const id = typeof ctx?.model?.id === "string" ? ctx.model.id.trim() : "";
	if (!id) return "";
	const prov = typeof ctx?.model?.provider === "string" ? ctx.model.provider.trim() : "";
	return prov && !id.includes("/") ? `${prov}/${id}` : id;
}

function extractAvailableModels(ctx: any): (string | ModelRef)[] | undefined {
	const reg = ctx?.modelRegistry;
	if (!reg || typeof reg !== "object") return undefined;
	try {
		const raw =
			typeof reg.getAvailable === "function"
				? reg.getAvailable()
				: typeof reg.getAll === "function"
					? reg.getAll()
					: Array.isArray(reg.models)
						? reg.models
						: undefined;
		if (!Array.isArray(raw) || raw.length === 0) return undefined;
		const out: (string | ModelRef)[] = [];
		for (const item of raw) {
			if (typeof item === "string" && item.trim()) out.push(item.trim());
			else if (item && typeof item.id === "string" && item.id.trim()) {
				out.push({
					...(typeof item.provider === "string" && item.provider.trim() ? { provider: item.provider.trim() } : {}),
					id: item.id.trim(),
				});
			}
		}
		return out.length > 0 ? out : undefined;
	} catch {
		return undefined;
	}
}

export default function deckhandAgents(pi: any) {
	let active: RegisterSummary | undefined;
	let lastNotesDir: string | undefined;
	let lastCwd: string | undefined;
	let lastParentModel: string | undefined;
	let lastSig: string | undefined;

	const register = (ctx?: any) => {
		const notesDir = notesDirFromEnv();
		const cwd = typeof ctx?.cwd === "string" && ctx.cwd.trim() ? ctx.cwd.trim() : undefined;
		const pModel = parentModelKey(ctx);
		const availableModels = extractAvailableModels(ctx);
		// Capture the profile signature BEFORE reading profiles so an edit that lands mid-read
		// is never absorbed into lastSig and skipped on the next turn.
		const sig = agentProfilesSignature(notesDir, cwd);
		const opts: DeckhandAgentSpecsOptions | undefined =
			cwd || pModel || availableModels
				? {
						...(cwd ? { cwd } : {}),
						...(pModel ? { parentModel: pModel } : {}),
						...(availableModels ? { availableModels } : {}),
					}
				: undefined;
		if (active) active.disposeAll();
		active = registerDeckhandAgents(pi, INTEGRATION_DIR, undefined, notesDir, opts);
		lastNotesDir = notesDir;
		lastCwd = cwd;
		lastParentModel = pModel;
		lastSig = sig;
	};

	const refreshIfChanged = (ctx?: any) => {
		const notesDir = notesDirFromEnv();
		const cwd = typeof ctx?.cwd === "string" && ctx.cwd.trim() ? ctx.cwd.trim() : undefined;
		const pModel = parentModelKey(ctx);
		const sig = agentProfilesSignature(notesDir, cwd);
		if (active && notesDir === lastNotesDir && cwd === lastCwd && pModel === lastParentModel && sig === lastSig) return;
		register(ctx);
	};

	pi.on("resources_discover", () => discoverDeckhandResources(INTEGRATION_DIR, isPiKitLoaded(pi)));

	pi.on("session_start", (_event: any, ctx?: any) => {
		register(ctx);
	});

	pi.on("before_agent_start", (_event: any, ctx?: any) => {
		refreshIfChanged(ctx);
	});

	pi.on("model_select", (_event: any, ctx?: any) => {
		refreshIfChanged(ctx);
	});

	pi.on("session_shutdown", () => {
		active?.disposeAll();
		active = undefined;
		lastNotesDir = undefined;
		lastCwd = undefined;
		lastParentModel = undefined;
		lastSig = undefined;
	});
}

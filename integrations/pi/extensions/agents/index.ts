/**
 * Deckhand's optional subagents extension (Settings → pi extensions; on by default):
 * - Registers `deckhand.worker`, `deckhand.reviewer`, `deckhand.researcher`,
 *   `deckhand.simplifier`, and custom Deckhand-managed agents from
 *   `<PI_KIT_NOTES_DIR>/instructions/agents/*.md` and `<projectRoot>/.deckhand/agents/*.md`
 *   with pi-subagents via `pi-subagents:runtime-agent-register:v1`, honoring canonical YAML
 *   frontmatter, cross-provider/fallback model routing, and live refresh on `before_agent_start`
 *   and model switches. A name that one of pi-subagents' own agent files already uses (the
 *   user's, or a trusted project's) is left to that file, since registering both breaks every
 *   `subagent` call, and reported once as a warning.
 * - Gives children paths that exist: when an update removed the core version this tab started
 *   on, its extensions and skills come from `core/current` (lib/core-paths.ts), checked again
 *   right before every `subagent` call. When neither exists, a call that runs a Deckhand agent
 *   is blocked with a message to restart the tab.
 * - Exposes Deckhand's bundled workflow skills (`delegate`, `adversarial-review`, `research`,
 *   `simplify`, `worktree-discipline`) and prompt templates (`/delegate`, `/review`, `/research`,
 *   `/simplify`) through pi's `resources_discover` hook (stepping back for pi-kit's overlapping
 *   names when pi-kit is also installed).
 */
import { existsSync } from "node:fs";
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
import { INTEGRATION_SENTINEL, livePath } from "../../lib/core-paths.ts";
import { isKitGuardrails } from "../../lib/guardrails.ts";
import { ANSI } from "../../lib/text.ts";

const INTEGRATION_DIR = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
/** INTEGRATION_DIR, or the same folder under core/current once this tab's version is gone (lib/core-paths.ts). */
const liveDir = () => livePath(INTEGRATION_DIR, INTEGRATION_SENTINEL);

/** Control characters and the invisible ones that reorder or hide text (bidi marks, overrides and isolates, zero-width, line separators). */
const CONTROL_AND_INVISIBLE = /[\x00-\x1f\x7f-\x9f\u061c\u200b-\u200f\u2028\u2029\u202a-\u202e\u2060\u2066-\u2069\ufeff]/g;

/** A name or a file path as inert text for a notification: a path is whatever its owner called it. */
function plainText(s: string): string {
	return s.replace(ANSI, "").replace(CONTROL_AND_INVISIBLE, "");
}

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

/** The agent names a `subagent` execution call runs (`agent`, and each task's and chain step's), at most 256. */
function calledAgents(input: unknown): Set<string> {
	const out = new Set<string>();
	let budget = 256;
	const walk = (v: unknown, depth: number) => {
		if (depth > 6 || budget-- <= 0 || !v || typeof v !== "object") return;
		if (Array.isArray(v)) {
			for (const x of v) walk(x, depth + 1);
			return;
		}
		for (const [k, x] of Object.entries(v)) {
			if (k === "agent" && typeof x === "string") out.add(x.trim());
			else walk(x, depth + 1);
		}
	};
	walk(input, 0);
	return out;
}

function availableModelsSignature(models: (string | ModelRef)[] | undefined): string {
	if (!models || models.length === 0) return "";
	return models
		.map((m) => (typeof m === "string" ? m : m.provider ? `${m.provider}/${m.id}` : m.id))
		.sort()
		.join("\0");
}

export default function deckhandAgents(pi: any) {
	let active: RegisterSummary | undefined;
	let lastNotesDir: string | undefined;
	let lastCwd: string | undefined;
	let lastProjectTrusted: boolean | undefined;
	let lastParentModel: string | undefined;
	let lastAvailSig: string | undefined;
	let lastSig: string | undefined;
	let lastLiveDir: string | undefined; // liveDir() the specs were built from
	let lastShadowed = ""; // the shadowed-profiles warning as last shown

	/** Shows the warning about shadowed profiles once per distinct text, and again after they clear or the session ends. */
	const warnShadowed = (ctx?: any) => {
		const text = (active?.shadowed ?? [])
			.map((s) => `Deckhand agent "${plainText(s.name)}" is not registered: ${plainText(s.path)} already gives pi-subagents an agent of that name, and registering both breaks every subagent call. pi-subagents runs its own until you archive or rename that file.`)
			.join("\n");
		if (!text) lastShadowed = "";
		else if (text !== lastShadowed && ctx?.hasUI) {
			ctx.ui.notify(text, "warning");
			lastShadowed = text; // only once shown: a session without a UI yet still owes it
		}
	};

	const register = (ctx?: any) => {
		const notesDir = notesDirFromEnv();
		const cwd = typeof ctx?.cwd === "string" && ctx.cwd.trim() ? ctx.cwd.trim() : undefined;
		const projectTrusted = ctx?.isProjectTrusted?.() === true;
		const pModel = parentModelKey(ctx);
		const availableModels = extractAvailableModels(ctx);
		const availSig = availableModelsSignature(availableModels);
		// Capture the profile signature BEFORE reading profiles so an edit that lands mid-read
		// is never absorbed into lastSig and skipped on the next turn.
		const sig = agentProfilesSignature(notesDir, cwd, projectTrusted);
		const dir = liveDir();
		const opts: DeckhandAgentSpecsOptions | undefined =
			cwd || projectTrusted || pModel || availableModels
				? {
						...(cwd ? { cwd } : {}),
						...(projectTrusted ? { projectTrusted: true } : {}),
						...(pModel ? { parentModel: pModel } : {}),
						...(availableModels ? { availableModels } : {}),
					}
				: undefined;
		if (active) active.disposeAll();
		active = registerDeckhandAgents(pi, INTEGRATION_DIR, undefined, notesDir, opts);
		warnShadowed(ctx);
		lastNotesDir = notesDir;
		lastCwd = cwd;
		lastProjectTrusted = projectTrusted;
		lastParentModel = pModel;
		lastAvailSig = availSig;
		lastSig = sig;
		lastLiveDir = dir;
	};

	const refreshIfChanged = (ctx?: any) => {
		const notesDir = notesDirFromEnv();
		const cwd = typeof ctx?.cwd === "string" && ctx.cwd.trim() ? ctx.cwd.trim() : undefined;
		const projectTrusted = ctx?.isProjectTrusted?.() === true;
		const pModel = parentModelKey(ctx);
		const availSig = availableModelsSignature(extractAvailableModels(ctx));
		const sig = agentProfilesSignature(notesDir, cwd, projectTrusted);
		if (
			active &&
			notesDir === lastNotesDir &&
			cwd === lastCwd &&
			projectTrusted === lastProjectTrusted &&
			pModel === lastParentModel &&
			availSig === lastAvailSig &&
			sig === lastSig &&
			liveDir() === lastLiveDir
		) {
			warnShadowed(ctx);
			return;
		}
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

	// pi-subagents copies a definition's paths when it is registered, and a turn can outlast an
	// update that removes this tab's core version: re-register with live paths right before a launch.
	pi.on("tool_call", (event: any, ctx?: any) => {
		if (event?.toolName !== "subagent") return undefined;
		refreshIfChanged(ctx);
		const input = event.input;
		if (!input || typeof input !== "object" || typeof input.action === "string") return undefined;
		if (existsSync(path.join(liveDir(), INTEGRATION_SENTINEL))) return undefined;
		const ours = new Set(active?.registered ?? []);
		const named = [...calledAgents(input)].filter((n) => ours.has(n));
		if (named.length === 0) return undefined;
		return {
			block: true,
			reason: `Deckhand: restart this pi tab: the Deckhand version it started with was removed (${INTEGRATION_DIR}), so ${named.join(", ")} cannot load Deckhand's extensions.`,
		};
	});

	pi.on("session_shutdown", () => {
		active?.disposeAll();
		active = undefined;
		lastNotesDir = undefined;
		lastCwd = undefined;
		lastProjectTrusted = undefined;
		lastParentModel = undefined;
		lastAvailSig = undefined;
		lastSig = undefined;
		lastLiveDir = undefined;
		lastShadowed = "";
	});
}

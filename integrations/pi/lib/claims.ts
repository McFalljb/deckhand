// How the bundled integration steps back when another extension provides a piece of it
// (docs/HARNESSES.md "Overlap"; unit-tested in test/deckhand.test.ts and test/conflicts.test.ts).
//
// - Capability claims: at session_start the panels producer emits CAPS_QUERY on pi.events. An
//   extension that provides a capability itself answers with CAPS_CLAIM {capability, owner,
//   version}, then or at any later time; Deckhand's copy leaves that piece to it.
// - Tool names. pi's rule (core/resource-loader.js detectExtensionConflicts, main.js; pi 1.4.0 and
//   1.5.0): two extensions that register one tool or flag name while loading stop pi from starting
//   ("Tool \"x\" conflicts with <path>", exit 1). A tool registered later (at session_start) is never
//   checked: at run time the first extension in load order that has the name wins, and `-e` (ours)
//   loads first. So no bundled extension registers a tool or flag while loading
//   (test/conflicts.test.ts). The required ones (desk, browser) register theirs at session_start and
//   win by load order. The optional shell registers at session_start only when no tool already
//   loaded has one of its names (loadedTools): next to another shell, the user's copy is the one.
// - Command names are not checked: pi keeps every copy and names them `name:1`, `name:2`, … So the
//   optional extensions register a command at session_start only when its name is free
//   (loadedCommands), and the user's copy keeps its plain name.
// - Hooks have no order to win by: every copy's tool_call and turn_end handlers run. So an optional
//   extension made of hooks (guardrails, notes) steps back only for a capability claim.

export const CAPS_QUERY = "deckhand:capabilities?";
export const CAPS_CLAIM = "deckhand:capabilities";
/** The panel capabilities Deckhand's producer offers, by the panel each one is. */
export const PANEL_CAPS: Readonly<Record<string, string>> = { "panels:todos": "todos", "panels:subagents": "subagents", "panels:shells": "shells" };
/** The optional guardrails extension's capability: its tool_call and tool_result hooks. */
export const GUARDRAILS_CAP = "guardrails";
/** The optional notes extension's capability: the compaction reminder. */
export const NOTES_CAP = "notes";
/** The optional memory extension's capability: shared Atlas memory tools and prompt snapshot. */
export const MEMORY_CAP = "memory";
/** The memory extension's tools: another extension that registered one makes it step back. */
export const MEMORY_TOOLS = ["memory_search", "memory_open", "memory_sessions", "memory_read_session", "memory_query", "memory_describe", "atlas_problems", "atlas_case_get", "memory_read", "memory_note", "memory_write", "remember", "skill_list", "skill_write"] as const;

export interface Claim {
	capability: string;
	owner: string;
	version: string;
}

/** A CAPS_CLAIM payload as a claim, or undefined (malformed, or Deckhand's own). */
export function parseClaim(v: unknown): Claim | undefined {
	const c = v as Record<string, unknown> | null | undefined;
	if (!c || typeof c !== "object") return undefined;
	if (typeof c.capability !== "string" || !c.capability || typeof c.owner !== "string" || !c.owner || c.owner === "deckhand") return undefined;
	return { capability: c.capability, owner: c.owner, version: typeof c.version === "string" ? c.version : "" };
}

type Lister = { getAllTools?: () => { name: string; sourceInfo?: { path?: string } }[]; getCommands?: () => { name: string; source?: string; sourceInfo?: { path?: string } }[] };

/**
 * Which of `names` a tool already loaded in this pi has (pi's getAllTools: every extension's and
 * pi's own), with its source file ("" when pi does not say). Empty when pi cannot tell (while
 * extensions load, or a pi without getAllTools): call it at session_start.
 */
export function loadedTools(pi: Lister, names: readonly string[]): Map<string, string> {
	const out = new Map<string, string>();
	try {
		for (const t of pi.getAllTools?.() ?? []) if (names.includes(String(t?.name)) && !out.has(t.name)) out.set(t.name, String(t.sourceInfo?.path ?? ""));
	} catch {}
	return out;
}

/** Which of `names` a slash command already loaded has (any copy: `name`, `name:1`, …), with its source file. Empty when pi cannot tell. */
export function loadedCommands(pi: Lister, names: readonly string[]): Map<string, string> {
	const out = new Map<string, string>();
	try {
		for (const c of pi.getCommands?.() ?? []) {
			const n = String(c?.name ?? "").replace(/:\d+$/, "");
			if (names.includes(n) && !out.has(n)) out.set(n, String(c.sourceInfo?.path ?? ""));
		}
	} catch {}
	return out;
}

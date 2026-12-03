// MCP bridge that exposes pi's active extension tools and system instructions to Google
// Antigravity (`agy acp`) over ACP `session/new` / `session/resume` `mcpServers`.
//
// Like pi-claude-bridge's MCP server:
// - Extracts pi's current tools from pi 1.5's transcript system messages (`toolsAdded`/`toolsRemoved`)
//   or `context.tools`, excluding pi's built-in file/shell tools (which agy already runs natively)
//   and the `antigravity` delegate tool (no recursion).
// - Flattens top-level JSON Schema combinators (`anyOf`/`oneOf`/`allOf`) so every extension tool's
//   schema is a clean `type: "object"` schema on the wire.
// - Serves those tools over an authenticated loopback TCP bridge reached by `agy-mcp-stdio.mjs`
//   (no secrets in argv, no Unix-socket 104-byte path limit, no extra env reads).
// - Each `tools/call` invokes `onToolCall(name, args)`, which in `lib/antigravity.ts` emits a real
//   pi `toolCall` (`stopReason: "toolUse"`) and parks the MCP response until pi executes the tool
//   (with full Deckhand tokens, guardrails, panels and TUI rendering) and returns its `toolResult`
//   on the next `streamSimple` call.
import crypto from "node:crypto";
import fs from "node:fs";
import net from "node:net";
import os from "node:os";
import path from "node:path";
import { fileURLToPath } from "node:url";

export const BRIDGE_MCP_SERVER = "deckhand-pi";

/** Hidden internal proxy tool used to invoke pi's `exposure: "deferred"` tools via `ctx.executeTool()`. */
export const DEFERRED_PROXY_TOOL = "antigravity_deferred_tool";

/** Deterministic cap on deferred tools bridged alongside active tools (avoids bloating agy's tool list). */
export const MAX_DEFERRED_BRIDGED_TOOLS = 32;

/** Pi's built-in file/shell tools that agy already provides natively (avoid exposing duplicates). */
export const PI_BUILTIN_TOOLS = new Set(["read", "write", "edit", "bash", "grep", "find", "ls"]);

/** Tools excluded from the bridge: pi's built-ins, `antigravity` itself, and our internal deferred proxy. */
export const EXCLUDED_TOOLS = new Set([...PI_BUILTIN_TOOLS, "antigravity", DEFERRED_PROXY_TOOL]);

const STDIO_SHIM = path.join(path.dirname(fileURLToPath(import.meta.url)), "agy-mcp-stdio.mjs");

export interface PiToolDef {
	name: string;
	description?: string;
	parameters?: Record<string, unknown>;
}

export type McpContentBlock =
	| { type: "text"; text: string }
	| { type: "image"; data: string; mimeType: string };

export interface McpCallResult {
	content: McpContentBlock[];
	isError?: boolean;
}

export interface ExtractedToolResult {
	toolCallId: string;
	content: McpContentBlock[];
	isError?: boolean;
}

export interface AcpMcpServerSpec {
	name: string;
	command: string;
	args: string[];
	env: { name: string; value: string }[];
}

export interface PiToolBridge {
	readonly serverName: string;
	readonly mcpServerSpec: AcpMcpServerSpec;
	/** Updates the exposed tool list and notifies connected MCP clients when it changed. Returns true if changed. */
	setTools(tools: PiToolDef[]): boolean;
	/** Whether at least one authenticated MCP client is currently connected to this bridge. */
	hasClient(): boolean;
	/** Whether no connected authenticated client has listed the latest tool version. */
	isStale(): boolean;
	/** Waits up to `timeoutMs` (or until `signal` aborts) for an authenticated client to fetch `tools/list` at the latest tool version. */
	waitForRefresh(timeoutMs?: number, signal?: AbortSignal): Promise<boolean>;
	/** Closes any currently connected client sockets (used when tearing down an old agy session before remounting). */
	disconnectClients(): void;
	/** Whether `name` is currently exposed by this bridge. */
	hasTool(name: string): boolean;
	/** Closes the TCP server and removes the temporary 0600 config file and 0700 folder. */
	close(): Promise<void>;
	/** Synchronous cleanup of the temp config dir (process exit). */
	cleanupSync(): void;
}

const isRecord = (v: unknown): v is Record<string, unknown> => !!v && typeof v === "object" && !Array.isArray(v);

const textOf = (content: unknown): string =>
	typeof content === "string"
		? content
		: Array.isArray(content)
			? content
					.filter((b: any) => b?.type === "text" && typeof b.text === "string")
					.map((b: any) => b.text)
					.join("\n")
			: "";

// ---- pi 1.5 transcript extraction (zero dependency on @earendil-works/pi-ai) ----

/**
 * Extracts pi's currently active non-built-in extension tools from `context`.
 * Seeds from `context.tools` when present and replays pi 1.5 system-message `toolsRemoved` /
 * `toolsAdded` deltas in order (matching pi-ai's `normalizeContext` + `getCurrentTools`).
 * Excludes pi's built-in file/shell tools, `antigravity`, and the internal deferred proxy.
 */
export function extractPiTools(context: any): PiToolDef[] {
	const map = new Map<string, PiToolDef>();
	if (Array.isArray(context?.tools)) {
		for (const t of context.tools) if (typeof t?.name === "string" && t.name) map.set(t.name, t);
	}
	for (const m of Array.isArray(context?.messages) ? context.messages : []) {
		if (m?.role !== "system") continue;
		if (Array.isArray(m.toolsRemoved)) {
			for (const t of m.toolsRemoved) {
				const name = typeof t === "string" ? t : typeof t?.name === "string" ? t.name : "";
				if (name) map.delete(name);
			}
		}
		if (Array.isArray(m.toolsAdded)) {
			for (const t of m.toolsAdded) if (typeof t?.name === "string" && t.name) map.set(t.name, t);
		}
	}
	return [...map.values()].filter((t) => !EXCLUDED_TOOLS.has(t.name));
}

/** Pi built-in system prompt sections that agy already supplies itself. */
const AGY_NATIVE_SECTIONS = new Set(["preamble", "tools", "rules", "docs", "cwd", "project_context"]);

/**
 * Filters out `<skill>` blocks inside `<available_skills>` whose `<name>` is already loaded
 * natively by `agy`'s `deckhand-skills` plugin, preventing duplicate skill entries in pi tabs
 * running `antigravity/*` models. Drops empty `<available_skills>` wrappers cleanly.
 */
export function filterAvailableSkills(text: string, nativePluginSkills?: ReadonlySet<string>): string {
	if (!nativePluginSkills || nativePluginSkills.size === 0 || !text.includes("<available_skills>")) {
		return text;
	}
	return text.replace(/<available_skills>([\s\S]*?)<\/available_skills>/g, (full, inner: string) => {
		let keptCount = 0;
		const filtered = inner.replace(/<skill>([\s\S]*?)<\/skill>\s*/g, (skillBlock: string, body: string) => {
			const nameMatch = /<name>\s*([^<\s][^<]*?)\s*<\/name>/i.exec(body);
			if (nameMatch && nativePluginSkills.has(nameMatch[1].trim())) {
				return "";
			}
			keptCount += 1;
			return skillBlock;
		});
		if (keptCount === 0 && !/<skill>/i.test(filtered)) {
			return "";
		}
		return `<available_skills>${filtered}</available_skills>`;
	}).replace(/\n{3,}/g, "\n\n").trim();
}

/**
 * Extracts custom/addendum/skill instructions from a flattened plain pi system prompt (used when
 * older pi or a third-party `before_agent_start` handler returns `{ systemPrompt }` and collapses
 * structured `sections` into one string). Strips only pi's built-in header (`preamble`/`tools`/
 * `rules`/`docs`) and `project_context` so `--append-system-prompt` content (e.g. `ATLAS.md`,
 * `APPEND_SYSTEM.md`, Deckhand guide) before `<available_skills>` is preserved.
 */
function extractPlainPiSystemPrompt(joined: string, nativePluginSkills?: ReadonlySet<string>): string {
	if (joined.length <= 40 || /^You are pi\.?$/i.test(joined)) return "";
	let body = joined;
	if (/^You are (?:a |an expert )?coding assistant\b/i.test(joined)) {
		// Current pi (1.7+) wraps every non-preamble section in `<name>\n...\n</name>` tags.
		// Strip the leading preamble and whole tagged native sections (`tools`, `rules`, `docs`,
		// `project_context`, `cwd`) so `<addendum>` (ATLAS.md, APPEND_SYSTEM.md, guide), `<skills>`,
		// and custom/appended sections survive cleanly.
		if (/\n<(?:tools|rules|docs|addendum|project_context|skills|cwd)>\n/.test(joined)) {
			body = joined.replace(/^You are (?:a |an expert )?coding assistant[^\n]*(?:\n+|$)/i, "");
			body = body.replace(
				/(?:^|\n+)<(tools|rules|docs|project_context|cwd)>\n[\s\S]*?\n<\/\1>(?=\n|$)/g,
				"\n\n",
			);
		} else {
			// Untagged older pi fallback.
			const headerEndMatchers = [
				/(?:^|\n)Pi documentation\b[\s\S]*?following related cross-references\./,
				/<\/rules>/,
				/(?:^|\n)- Show file paths clearly when working with files\b/,
			];
			let cut = -1;
			for (const re of headerEndMatchers) {
				const m = re.exec(joined);
				if (m) {
					cut = m.index + m[0].length;
					break;
				}
			}
			if (cut >= 0) {
				body = joined.slice(cut).trim();
			} else {
				const skillsIdx = joined.indexOf("<available_skills>");
				if (skillsIdx < 0) return "";
				body = joined.slice(skillsIdx).trim();
			}
			body = body.replace(
				/(?:^|\n{2,})Project-specific instructions and guidelines:\s*(?:<project_instructions\b[^>]*>[\s\S]*?<\/project_instructions>\s*)+/g,
				"\n\n",
			);
		}
	}
	return filterAvailableSkills(body, nativePluginSkills).replace(/\n{3,}/g, "\n\n").trim();
}

/**
 * Extracts only pi's non-built-in system prompt sections (skills, addendum, custom extension
 * sections), excluding the bridged tool-name list. Used both by `extractPiSystemPrompt` and to
 * detect mid-session instruction changes (e.g. `/autoresearch`) without triggering spurious
 * resends when background MCP servers connect.
 */
export function extractPiSystemPromptSections(context: any, nativePluginSkills?: ReadonlySet<string>): string | undefined {
	const sections = new Map<string, string>();
	let sawSections = false;
	const plainParts: string[] = [];

	for (const m of Array.isArray(context?.messages) ? context.messages : []) {
		if (m?.role !== "system") continue;
		if (isRecord(m.sections)) {
			sawSections = true;
			for (const [k, v] of Object.entries(m.sections)) {
				if (v === null) sections.delete(k);
				else if (typeof v === "string") sections.set(k, v);
			}
		} else {
			const t = textOf(m.content).trim();
			if (t) plainParts.push(t);
		}
	}
	if (!sawSections && !plainParts.length && typeof context?.systemPrompt === "string" && context.systemPrompt.trim()) {
		plainParts.push(context.systemPrompt.trim());
	}

	const out: string[] = [];
	if (sawSections) {
		// Preserve pi's addendum, skills (e.g. Atlas's deckhand-desk), and every custom extension section
		for (const [name, value] of sections) {
			if (AGY_NATIVE_SECTIONS.has(name)) continue;
			const trimmed = filterAvailableSkills(value.trim(), nativePluginSkills);
			if (trimmed) out.push(trimmed);
		}
	} else if (plainParts.length) {
		const extracted = extractPlainPiSystemPrompt(plainParts.join("\n\n"), nativePluginSkills);
		if (extracted) out.push(extracted);
	}
	const text = out.join("\n\n").trim();
	return text || undefined;
}

/**
 * Extracts pi's session-specific instructions (skills such as Atlas's `deckhand-desk`, appended
 * instructions, and custom extension sections) plus guidance about the bridged `deckhand-pi` MCP
 * tools. Returns undefined when there is nothing to add.
 */
export function extractPiSystemPrompt(context: any, bridgedTools: readonly PiToolDef[], nativePluginSkills?: ReadonlySet<string>): string | undefined {
	const out: string[] = [];
	const core = extractPiSystemPromptSections(context, nativePluginSkills);
	if (core) out.push(core);

	if (bridgedTools.length > 0) {
		const toolSet = new Set(bridgedTools.map((t) => t.name));
		const names = bridgedTools.map((t) => t.name).join(", ");
		const hints: string[] = [];
		if (toolSet.has("bash_bg") || toolSet.has("monitor") || toolSet.has("wake_later")) {
			hints.push(
				"For long-running commands, watchers, builds, test suites, or timers, always prefer bash_bg / monitor / wake_later over built-in background run_command or schedule: built-in background tasks keep the pi turn blocked in Working..., whereas bash_bg releases the turn immediately and appears in Deckhand's Shells panel.",
			);
		}
		if (toolSet.has("subagents_enable") || toolSet.has("subagent")) {
			hints.push(
				"For delegation, external web research, cross-provider adversarial reviews, and simplification, prefer pi's subagent tool (deckhand.worker, deckhand.reviewer, deckhand.researcher, deckhand.simplifier; call subagents_enable({}) first only if subagent is not yet listed) over built-in invoke_subagent.",
			);
		}
		if (toolSet.has("pi_tab_open")) {
			hints.push(
				"For spawning fresh isolated peer Pi tabs (e.g. running /autoresearch or separate agent arms), use pi_tab_open / pi_tab_status / pi_tab_send / pi_tab_close; native wakeups arrive automatically when peers finish.",
			);
		}
		if (toolSet.has("todo") || toolSet.has("browser_tabs") || toolSet.has("desk_show") || toolSet.has("web_search")) {
			hints.push(
				"Prefer Deckhand/pi MCP tools (browser_*, desk_show, app_*, todo, ask_user, web_search/fetch_content) over overlapping built-in equivalents so panels, browser tabs, and policies stay integrated with Deckhand.",
			);
		}
		out.push(
			`[Deckhand pi session]\nYou are running inside a Deckhand pi tab. The "${BRIDGE_MCP_SERVER}" MCP server exposes this pi session's live Deckhand and pi extension tools (${names}). Always prefer these Deckhand/pi MCP tools over overlapping built-in tools.${hints.length ? `\n${hints.map((h) => `- ${h}`).join("\n")}` : ""}`,
		);
	}

	const text = out.join("\n\n").trim();
	return text || undefined;
}

/** Converts a pi `toolResult` message's content into MCP content blocks (preserving text and images). */
export function toolResultToMcpContent(content: unknown): McpContentBlock[] {
	if (typeof content === "string") return [{ type: "text", text: content }];
	if (!Array.isArray(content)) return [{ type: "text", text: "" }];
	const blocks: McpContentBlock[] = [];
	for (const b of content) {
		if (b?.type === "text" && typeof b.text === "string" && b.text) blocks.push({ type: "text", text: b.text });
		else if (b?.type === "image" && typeof b.data === "string" && b.data && typeof b.mimeType === "string" && b.mimeType)
			blocks.push({ type: "image", data: b.data, mimeType: b.mimeType });
	}
	return blocks.length ? blocks : [{ type: "text", text: "" }];
}

/**
 * Walks backward from the end of `messages` until the nearest assistant message, collecting
 * trailing `toolResult` messages (and any user steer text injected between them).
 */
export function extractTrailingToolResults(messages: readonly any[]): { results: ExtractedToolResult[]; steerText: string } {
	const results: ExtractedToolResult[] = [];
	const steers: string[] = [];
	for (let i = messages.length - 1; i >= 0; i--) {
		const m = messages[i];
		if (m?.role === "toolResult" && typeof m.toolCallId === "string" && m.toolCallId) {
			results.unshift({ toolCallId: m.toolCallId, content: toolResultToMcpContent(m.content), isError: m.isError === true });
		} else if (m?.role === "assistant") {
			break;
		} else if (m?.role === "user") {
			const t = textOf(m.content).trim();
			if (t) steers.unshift(t);
		}
	}
	return { results, steerText: steers.join("\n") };
}

// ---- JSON Schema flattening (for MCP tool definitions) ----

const ROOT_COMBINATORS = ["anyOf", "oneOf", "allOf"] as const;

function resolveLocalRef(branch: unknown, root: Record<string, unknown>): unknown {
	if (!isRecord(branch) || typeof branch.$ref !== "string") return branch;
	const m = /^#\/(\$defs|definitions)\/([^/]+)$/.exec(branch.$ref);
	const defs = m && root[m[1]];
	const target = m && isRecord(defs) ? defs[m[2]] : undefined;
	return isRecord(target) ? target : branch;
}

function branchGroup(branch: unknown): string | null {
	if (!isRecord(branch)) return null;
	if (Array.isArray(branch.required) && branch.required.length && branch.required.every((k) => typeof k === "string")) return branch.required.join(", ");
	const keys = isRecord(branch.properties) ? Object.keys(branch.properties) : [];
	return keys.length ? keys.join(", ") : null;
}

function combinatorNote(combinators: readonly string[], branchesOf: (k: string) => unknown[]): string {
	if (!combinators.includes("anyOf") && !combinators.includes("oneOf")) {
		return "Input constraint: all listed parameters apply together (flattened from a JSON Schema allOf).";
	}
	const key = combinators.includes("oneOf") ? "oneOf" : "anyOf";
	const rule = key === "oneOf" ? "Provide parameters for exactly one of" : "Provide parameters for at least one of";
	const groups = [...new Set(branchesOf(key).map(branchGroup).filter((g): g is string => g !== null))];
	if (!groups.length) return `Input constraint: ${rule} the documented parameter groups (flattened from a JSON Schema ${key}).`;
	return `Input constraint: ${rule}: ${groups.map((g) => `(${g})`).join(" or ")}.`;
}

/** Flattens top-level `anyOf`/`oneOf`/`allOf` into a plain `type: "object"` JSON Schema for MCP. */
export function flattenSchema(raw: unknown): { schema: Record<string, unknown>; note?: string } {
	const base: Record<string, unknown> = isRecord(raw) ? raw : { type: "object", properties: {} };
	const combinators = ROOT_COMBINATORS.filter((k) => k in base);
	if (!combinators.length) {
		return { schema: base.type === "object" ? base : { ...base, type: "object", properties: isRecord(base.properties) ? base.properties : {} } };
	}
	const { anyOf: _a, oneOf: _o, allOf: _l, ...rest } = base;
	const branchesOf = (k: string) => (Array.isArray(base[k]) ? (base[k] as unknown[]).map((b) => resolveLocalRef(b, base)) : []);
	const properties: Record<string, unknown> = {};
	const required: string[] = [];
	const addProps = (src: unknown) => {
		if (!isRecord(src) || !isRecord(src.properties)) return;
		for (const [k, v] of Object.entries(src.properties)) if (!(k in properties)) properties[k] = v;
	};
	const addReq = (src: unknown) => {
		if (!isRecord(src) || !Array.isArray(src.required)) return;
		for (const k of src.required) if (typeof k === "string" && !required.includes(k)) required.push(k);
	};
	addProps(base);
	for (const k of combinators) for (const b of branchesOf(k)) addProps(b);
	addReq(base);
	for (const b of branchesOf("allOf")) addReq(b);
	const flat: Record<string, unknown> = { ...rest, type: "object", properties };
	if (required.length) flat.required = required;
	else delete flat.required;
	return { schema: flat, note: combinatorNote(combinators, branchesOf) };
}

// ---- detecting bridge MCP tool calls in agy permission requests ----

/**
 * Whether an agy permission request's `toolCall` is invoking a tool on our own `deckhand-pi` MCP
 * bridge (so `agy-approvals.ts` auto-allows it and lets pi execute it under pi's own policies).
 */
export function isBridgeMcpCall(tc: any, bridge: { server: string; hasTool: (name: string) => boolean } | undefined): string | undefined {
	if (!bridge || !tc || typeof tc !== "object") return undefined;
	const input = isRecord(tc.rawInput) ? tc.rawInput : undefined;
	const str = (v: unknown) => (typeof v === "string" && v.trim() ? v.trim() : undefined);
	const server = str(input?.ServerName) ?? str(input?.serverName) ?? str(input?.server_name) ?? str(input?.server);
	const tool = str(input?.ToolName) ?? str(input?.toolName) ?? str(input?.tool_name) ?? str(input?.tool);
	if (server === bridge.server && tool && bridge.hasTool(tool)) return tool;
	// MCP tool name formatted as `mcp__<server>__<tool>` or `<server>:<tool>` / `<server>/<tool>`
	for (const raw of [tool, str(tc.title), str(tc.name), str(tc._meta?.toolName)]) {
		if (!raw) continue;
		const clean = raw.replace(/^run\s+/i, "").replace(/^mcp tool\s+/i, "").replace(/\?$/, "").trim();
		for (const prefix of [`mcp__${bridge.server}__`, `mcp_${bridge.server}_`, `${bridge.server}:`, `${bridge.server}/`]) {
			if (clean.startsWith(prefix)) {
				const name = clean.slice(prefix.length);
				if (bridge.hasTool(name)) return name;
			}
		}
		// agy sometimes titles an MCP call directly with the tool name (when kind is other / absent and no CommandLine)
		if (!input?.CommandLine && !input?.command && !input?.command_line && !input?.commandLine && (!tc.kind || tc.kind === "other")) {
			if (bridge.hasTool(clean)) return clean;
		}
	}
	return undefined;
}

// ---- loopback TCP MCP bridge ----

function wireTools(tools: readonly PiToolDef[]) {
	return tools.map((t) => {
		const { schema, note } = flattenSchema(t.parameters);
		return {
			name: t.name,
			description: [note, t.description ?? ""].filter(Boolean).join("\n\n"),
			inputSchema: schema,
		};
	});
}

/**
 * Starts a local authenticated TCP MCP server and writes a 0600 config file for `agy-mcp-stdio.mjs`.
 * `onToolCall(name, args)` is called for each MCP `tools/call` and may park until pi returns the result.
 */
export async function createPiToolBridge(
	initialTools: PiToolDef[],
	onToolCall: (name: string, args: Record<string, unknown>) => Promise<McpCallResult>,
	opts: { serverName?: string; instructions?: string } = {},
): Promise<PiToolBridge> {
	const serverName = opts.serverName ?? BRIDGE_MCP_SERVER;
	let tools = [...initialTools];
	let toolNames = new Set(tools.map((t) => t.name));
	let toolKey = JSON.stringify(wireTools(tools));
	let toolsVersion = 1;
	const listWaiters = new Set<{ target: number; resolve: (ok: boolean) => void; timer: NodeJS.Timeout }>();
	const token = crypto.randomBytes(24).toString("hex");
	const sockets = new Set<net.Socket>();
	/** Authenticated client sockets mapped to the highest `toolsVersion` served via `tools/list` on that socket. */
	const authed = new Map<net.Socket, number>();

	const maxListedVersion = (): number => {
		let max = 0;
		for (const v of authed.values()) if (v > max) max = v;
		return max;
	};

	const settleWaiters = (ok: boolean) => {
		for (const w of [...listWaiters]) {
			if (!ok || maxListedVersion() >= w.target) {
				clearTimeout(w.timer);
				listWaiters.delete(w);
				w.resolve(ok);
			}
		}
	};

	const notifyListWaiters = () => settleWaiters(true);

	const send = (sock: net.Socket, msg: unknown) => {
		if (!sock.destroyed) sock.write(`${JSON.stringify(msg)}\n`);
	};

	const handleJsonRpc = async (sock: net.Socket, msg: any) => {
		const id = msg?.id;
		const method = msg?.method;
		if (typeof method !== "string") return;
		if (method === "notifications/initialized" || method === "notifications/cancelled") return;
		if (method === "initialize") {
			return send(sock, {
				jsonrpc: "2.0",
				id,
				result: {
					protocolVersion: typeof msg?.params?.protocolVersion === "string" ? msg.params.protocolVersion : "2024-11-05",
					capabilities: { tools: { listChanged: true } },
					serverInfo: { name: serverName, version: "0.1.0" },
					...(opts.instructions ? { instructions: opts.instructions } : {}),
				},
			});
		}
		if (method === "ping") return send(sock, { jsonrpc: "2.0", id, result: {} });
		if (method === "tools/list") {
			const ver = toolsVersion;
			send(sock, { jsonrpc: "2.0", id, result: { tools: wireTools(tools) } });
			const prev = authed.get(sock) ?? 0;
			if (ver > prev) {
				authed.set(sock, ver);
				notifyListWaiters();
			}
			return;
		}
		if (method === "tools/call") {
			const name = String(msg?.params?.name ?? "");
			const args = isRecord(msg?.params?.arguments) ? msg.params.arguments : {};
			if (!toolNames.has(name)) {
				return send(sock, {
					jsonrpc: "2.0",
					id,
					result: { content: [{ type: "text", text: `Unknown pi tool: ${name}` }], isError: true },
				});
			}
			try {
				const res = await onToolCall(name, args);
				send(sock, {
					jsonrpc: "2.0",
					id,
					result: { content: res.content.length ? res.content : [{ type: "text", text: "" }], ...(res.isError ? { isError: true } : {}) },
				});
			} catch (e) {
				send(sock, {
					jsonrpc: "2.0",
					id,
					result: { content: [{ type: "text", text: `Error running ${name}: ${(e as Error)?.message ?? e}` }], isError: true },
				});
			}
			return;
		}
		if (id !== undefined) send(sock, { jsonrpc: "2.0", id, error: { code: -32601, message: `Method not found: ${method}` } });
	};

	const server = net.createServer((sock) => {
		sockets.add(sock);
		sock.setEncoding("utf8");
		let buf = "";
		let isAuthed = false;
		sock.on("data", (chunk: string) => {
			buf += chunk;
			for (;;) {
				const nl = buf.indexOf("\n");
				if (nl < 0) break;
				const line = buf.slice(0, nl).trim();
				buf = buf.slice(nl + 1);
				if (!line) continue;
				let parsed: any;
				try {
					parsed = JSON.parse(line);
				} catch {
					continue;
				}
				if (!isAuthed) {
					if (parsed?.auth === token) {
						isAuthed = true;
						authed.set(sock, 0);
					} else {
						sock.destroy();
						return;
					}
					continue;
				}
				void handleJsonRpc(sock, parsed);
			}
		});
		const dropSocket = () => {
			sockets.delete(sock);
			authed.delete(sock);
		};
		sock.on("close", dropSocket);
		sock.on("error", dropSocket);
	});

	await new Promise<void>((resolve, reject) => {
		server.once("error", reject);
		server.listen(0, "127.0.0.1", () => {
			server.off("error", reject);
			resolve();
		});
	});
	const addr = server.address();
	const port = typeof addr === "object" && addr ? addr.port : 0;

	const dir = fs.mkdtempSync(path.join(os.tmpdir(), "dh-agymcp-"));
	fs.chmodSync(dir, 0o700);
	const cfgPath = path.join(dir, "mcp.json");
	fs.writeFileSync(cfgPath, `${JSON.stringify({ port, token })}\n`, { mode: 0o600 });

	let cleaned = false;
	const cleanupSync = () => {
		if (cleaned) return;
		cleaned = true;
		try {
			fs.rmSync(dir, { recursive: true, force: true });
		} catch {}
	};

	return {
		serverName,
		mcpServerSpec: {
			name: serverName,
			command: process.execPath,
			args: [STDIO_SHIM, cfgPath],
			env: [],
		},
		setTools(next: PiToolDef[]) {
			tools = [...next];
			toolNames = new Set(tools.map((t) => t.name));
			const nextKey = JSON.stringify(wireTools(tools));
			if (nextKey !== toolKey) {
				toolKey = nextKey;
				toolsVersion += 1;
				for (const sock of authed.keys()) send(sock, { jsonrpc: "2.0", method: "notifications/tools/list_changed" });
				return true;
			}
			return false;
		},
		hasClient() {
			return authed.size > 0;
		},
		isStale() {
			return maxListedVersion() < toolsVersion;
		},
		waitForRefresh(timeoutMs = 1500, signal?: AbortSignal) {
			const target = toolsVersion;
			if (maxListedVersion() >= target || timeoutMs <= 0 || signal?.aborted) {
				return Promise.resolve(maxListedVersion() >= target);
			}
			return new Promise<boolean>((resolve) => {
				const finish = (ok: boolean) => {
					clearTimeout(w.timer);
					listWaiters.delete(w);
					signal?.removeEventListener("abort", onAbort);
					resolve(ok);
				};
				const onAbort = () => finish(maxListedVersion() >= target);
				const w = {
					target,
					resolve: finish,
					timer: setTimeout(() => finish(maxListedVersion() >= target), timeoutMs),
				};
				w.timer.unref?.();
				signal?.addEventListener("abort", onAbort, { once: true });
				listWaiters.add(w);
			});
		},
		disconnectClients() {
			settleWaiters(false);
			for (const sock of [...sockets]) sock.destroy();
			sockets.clear();
			authed.clear();
		},
		hasTool(name: string) {
			return toolNames.has(name);
		},
		async close() {
			for (const w of [...listWaiters]) {
				clearTimeout(w.timer);
				listWaiters.delete(w);
				w.resolve(false);
			}
			for (const sock of sockets) sock.destroy();
			sockets.clear();
			authed.clear();
			await new Promise<void>((resolve) => server.close(() => resolve()));
			cleanupSync();
		},
		cleanupSync,
	};
}

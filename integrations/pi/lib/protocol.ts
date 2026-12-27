// Pure helpers for the Deckhand bridge (unit-tested in test/unit.test.ts). The protocol is Deckhand's
// docs/PROTOCOL.md: NDJSON over a Unix socket, `hello` first, then the pi-tab schema (§4).
// Deckhand's namespace: DECKHAND_* variables, Symbol.for("deckhand.*") tokens and deckhand:* events.

import { createHash, createHmac, randomBytes, timingSafeEqual } from "node:crypto";
import { one, type Panel, type Run, runningLeaves, type ShellRow } from "./rows.ts";

export const V = 1;
// Where a connection's token for the next hello is kept, in memory only (globalThis, so it survives
// a reload or session switch), by the env variable it came from.
const tokenKey = (env: string) => Symbol.for(env === "DECKHAND_TOKEN" ? "deckhand.bridge.token" : `deckhand.token.${env}`);
// Where Deckhand's other variables (DECKHAND_SOCKET, DECKHAND_SHOTS_DIR, …) are kept once taken.
const envKey = (name: string) => (name.endsWith("_TOKEN") ? tokenKey(name) : Symbol.for(`deckhand.env.${name}`));
const slots = () => globalThis as Record<symbol, string | undefined>;

/**
 * Moves every DECKHAND_* variable out of process.env into memory (globalThis), so the children pi
 * spawns after the integration loads (its bash tool, `!` commands, everything else: pi copies
 * process.env at each spawn) inherit none of them: not the tab's token, not Atlas's control token,
 * not the socket's path. Children pi spawned before that (its own package installs at startup) may
 * still have inherited them. Each extension
 * calls it when it loads, and every read goes through it; a reload or session switch runs the
 * extensions again and finds them in memory. A token already in memory wins (the reconnect token
 * a hello returned replaces the single-use env token); any other variable takes the new value.
 * Deleting a variable does not remove it from the process's initial environment (`ps eww` still
 * shows it), which is why the env tokens are single-use.
 */
// Non-secret Deckhand env variables left in process.env on purpose. DECKHAND_WORKER_BRIEF_FILE: the
// path of the parent's 0600 read-only worker brief, which the memory extension sets in process.env
// for pi-subagents' async runner, spawned with a copy of it: nothing else of Deckhand's reaches the
// runner, and taking it out here would undo that on every load.
// Every other process the parent or the runner starts inherits it too, but only a real child
// (lib/subagent-child.ts) reads it.
// DECKHAND_PI_DIR: the folder Deckhand passed the integration's -e paths in
// (<data>/core/current/…, lib/integration-dir.ts), so a subagent child hands its own children
// the same folder.
// Never includes tokens or socket paths.
const INHERITABLE_DECKHAND_ENV = new Set(["DECKHAND_WORKER_BRIEF_FILE", "DECKHAND_PI_DIR"]);

export function adoptEnv(): void {
	const g = slots();
	for (const name of Object.keys(process.env)) { // env-read-ok: adoptEnv lists the names to take DECKHAND_* out
		if (!name.startsWith("DECKHAND_")) continue;
		const v = process.env[name]; // env-read-ok: adoptEnv: DECKHAND_* only
		if (INHERITABLE_DECKHAND_ENV.has(name)) {
			g[envKey(name)] = v || undefined;
			continue;
		}
		delete process.env[name]; // env-read-ok: adoptEnv: DECKHAND_* only
		if (name.endsWith("_TOKEN")) g[envKey(name)] ??= v || undefined;
		else g[envKey(name)] = v || undefined; // empty counts as unset
	}
}
/** A DECKHAND_* variable Deckhand set for this pi (from memory once taken out of process.env). */
export function deckhandEnv(name: string): string | undefined {
	adoptEnv();
	return slots()[envKey(name)] || undefined;
}
/**
 * A job run's pi (DECKHAND_JOB set, `pi --mode json`) prints nothing while a tool waits, and
 * Deckhand's stall watchdog stops a run that is silent that long (docs/ATLAS.md §3.7): a tool that
 * waits sends a progress update this often (ms; tests make it short). The run's timeout still applies.
 */
export const JOB_HEARTBEAT = { ms: 30_000 };
/** Runs `work`; in a job run, with `onUpdate` sending `what` every JOB_HEARTBEAT.ms until it settles. */
export async function heartbeat<T>(onUpdate: ((u: { content: { type: "text"; text: string }[]; details: undefined }) => void) | undefined, what: string, work: Promise<T>): Promise<T> {
	if (!onUpdate || !deckhandEnv("DECKHAND_JOB")) return work;
	const t = setInterval(() => onUpdate({ content: [{ type: "text", text: what }], details: undefined }), JOB_HEARTBEAT.ms);
	try {
		return await work;
	} finally {
		clearInterval(t);
	}
}
/** Tests: forget every DECKHAND_* value kept in memory. */
export function forgetDeckhandEnv(names: readonly string[] = ["DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR"]): void {
	for (const n of names) {
		slots()[envKey(n)] = undefined;
		if (n.endsWith("_TOKEN")) slots()[helloKey(n)] = undefined;
	}
}

/**
 * The token for the next `hello` from env variable `env`. Deckhand's env tokens are single-use: the
 * first successful hello revokes it and returns a `reconnect_token`, valid until the tab exits,
 * which keepToken stores for every later hello. The env variable itself never stays in process.env
 * (adoptEnv); `take` is kept for the callers' sake.
 */
export function envToken(env: string, _take = false): string | undefined {
	return deckhandEnv(env); // env-read-ok: envToken: its callers are checked
}
/** How the token kept for `env` is shown at hello (a symbol of its own, so a token kept by an older
 *  bridge, which has none, stays "plain"). */
const helloKey = (env: string) => Symbol.for(`deckhand.hello.${env}`);
export type HelloKind = "plain" | "challenge";
/**
 * Keep a hello result's reconnect token for every later hello with `env`'s token. `hello`: the
 * result's `reconnect_hello` ("challenge": the token is proved, never sent again).
 */
export function keepToken(env: string, token: unknown, hello?: unknown): void {
	if (typeof token !== "string" || !token) return;
	slots()[tokenKey(env)] = token;
	slots()[helloKey(env)] = hello === "challenge" ? "challenge" : "plain";
}
/** How the token for `env` is shown at hello: "challenge" only for a reconnect token Deckhand said so of. */
export function tokenHello(env: string): HelloKind {
	return slots()[helloKey(env)] === "challenge" ? "challenge" : "plain";
}
/** The pi tab's token (DECKHAND_TOKEN, caller `panel`). */
export const deskToken = (take = false) => envToken("DECKHAND_TOKEN", take);
export const keepReconnectToken = (token: unknown, hello?: unknown) => keepToken("DECKHAND_TOKEN", token, hello);
/** Deckhand's socket (DECKHAND_SOCKET). */
export const deskSocket = () => deckhandEnv("DECKHAND_SOCKET");

/** Whether this pi runs in a Deckhand tab (other extensions can drop terminal-only chrome). */
export const inDesk = () => !!deskSocket() && !!deskToken();

export type Agent = "idle" | "working" | "error";
export interface Status {
	agent: Agent;
	waiting: boolean; // a pi dialog is open
	question: boolean; // idle after a final answer ending with "?"
	blockers: string[];
}

/** One NDJSON line: a request from the bridge, or a reply (`type: "result"`) to one from Deckhand. */
export const line = (msg: Record<string, unknown>) => `${JSON.stringify({ v: V, ...msg })}\n`;
export const reply = (id: unknown, result: { ok: boolean; error?: string; data?: Record<string, unknown> }) => line({ id, type: "result", result });

/** A received line as an object, or undefined (not JSON, not an object, wrong version). */
export function parse(text: string): Record<string, any> | undefined {
	try {
		const m = JSON.parse(text);
		return m && typeof m === "object" && !Array.isArray(m) && (m.v === undefined || m.v === V) ? m : undefined;
	} catch {
		return undefined;
	}
}

// ---- the hello (Deckhand docs/PROTOCOL.md §2: the plain hello and the challenge hello) ----

/** The challenge hello's proofs, as Deckhand computes them (src/core/hello_proof.odin; one shared vector in the tests). */
export const helloKey256 = (token: string) => createHash("sha256").update(token, "utf8").digest();
export const helloTokenId = (key: Buffer) => createHmac("sha256", key).update("deckhand-token-id-v1").digest("hex");
export function helloProof(key: Buffer, role: "core" | "client", clientNonce: string, coreNonce: string): string {
	return createHmac("sha256", key).update(`deckhand-hello-v1\n${role}\n${clientNonce}\n${coreNonce}`).digest("hex");
}
const HEX64 = /^[0-9a-f]{64}$/;
const sameHex = (a: unknown, b: string) => typeof a === "string" && HEX64.test(a) && timingSafeEqual(Buffer.from(a), Buffer.from(b));

/** What the hello flow says after a line from Deckhand. */
export type HelloStep = { send: string } | { ok: Record<string, any> } | { fail: string } | undefined;

/**
 * One connection's hello, for the bridge and the desk tools. With a plain token (an env token, or a
 * reconnect token an older Deckhand gave): `{"type":"hello","token",…,"challenge":true}`, which says
 * this client proves its reconnect token from now on. With a challenge-only reconnect token: its id
 * and a fresh nonce; Deckhand answers with its nonce and its proof, which is checked here before
 * anything else is sent (a program listening where Deckhand should be, without the token's key,
 * gets only the id and the nonce); then this side's proof. The token itself is never sent after
 * its first hello.
 * A successful result's reconnect token is kept (keepToken) by the flow itself, at once.
 */
export class HelloFlow {
	readonly first: string;
	private env: string;
	private id: string;
	private step = 0;
	private key?: Buffer;
	private tokenId = "";
	private nonce = "";
	constructor(env: string, id: string, token: string, nonce = randomBytes(32).toString("hex")) {
		this.env = env;
		this.id = id;
		if (tokenHello(env) === "challenge") {
			this.key = helloKey256(token);
			this.tokenId = helloTokenId(this.key);
			this.nonce = nonce;
			this.first = line({ id, type: "hello", token_id: this.tokenId, nonce });
		} else this.first = line({ id, type: "hello", token, challenge: true });
	}
	/** The id of the line whose reply comes next. */
	get waiting(): string {
		return this.step === 0 ? this.id : `${this.id}p`;
	}
	/** A parsed line from Deckhand; undefined: not the reply this flow waits for. */
	onLine(m: Record<string, any>): HelloStep {
		if (m.id !== this.waiting) return undefined;
		if (m.result?.ok !== true) return { fail: String(m.result?.error ?? "hello refused") };
		if (!this.key) {
			keepToken(this.env, m.result.data?.reconnect_token, m.result.data?.reconnect_hello);
			return { ok: m.result };
		}
		if (this.step === 1) return { ok: m.result };
		const d = m.result.data ?? {};
		if (typeof d.challenge !== "string" || !HEX64.test(d.challenge)) return { fail: "no challenge" };
		if (!sameHex(d.proof, helloProof(this.key, "core", this.nonce, d.challenge))) return { fail: "Deckhand's proof does not verify: not the Deckhand that gave this token" };
		this.step = 1;
		return { send: line({ id: this.waiting, type: "hello.proof", proof: helloProof(this.key, "client", this.nonce, d.challenge) }) };
	}
}

/** Reconnect delay after `attempt` failures: 0.5 s doubling to 30 s. */
export const backoff = (attempt: number) => Math.min(30_000, 500 * 2 ** Math.min(attempt, 6));

interface Msg {
	role?: string;
	stopReason?: string;
	content?: unknown;
}
/** How a run ended, from agent_end's messages: an error, or a final answer that asks the user something. */
export function runOutcome(messages: unknown): { error: boolean; question: boolean } {
	const last = (Array.isArray(messages) ? (messages as Msg[]) : []).filter((m) => m?.role === "assistant").pop();
	if (!last) return { error: false, question: false };
	const text = typeof last.content === "string" ? last.content : Array.isArray(last.content) ? last.content.map((c) => (c?.type === "text" ? String(c.text ?? "") : "")).join("") : "";
	return { error: last.stopReason === "error", question: last.stopReason === "stop" && /\?\s*$/.test(text) };
}

/**
 * The pi-tab status. `idle`: pi's own isIdle() (no run, retry, compaction or queued continuation
 * left; agent_end alone is not idle). `waiting`: a dialog is open. `question`: pi is idle after a
 * final answer that ends with a question.
 */
export function status(s: { idle: boolean; error: boolean; dialogs: number; question: boolean; shells: ShellRow[]; runs: Run[] }): Status {
	return { agent: !s.idle ? "working" : s.error ? "error" : "idle", waiting: s.dialogs > 0, question: s.idle && s.question, blockers: blockers(s.shells, s.runs) };
}

/** Why pi is not idle for wait_idle and reload (a reload would cut these off); empty when it is. */
export function busyReasons(s: Status, queued: boolean): string[] {
	return [...(s.agent === "working" ? ["agent working"] : []), ...(s.waiting ? ["a dialog is open"] : []), ...(queued ? ["messages queued"] : []), ...s.blockers];
}

/**
 * Why pi.prompt must be refused, or undefined. pi rejects a prompt during a manual /compact (it
 * throws inside sendUserMessage, where the error never reaches the caller), so it is refused here.
 */
export function promptRefusal(s: { dialogs: number; compacting: boolean }): string | undefined {
	if (s.dialogs) return "pi is waiting on the user (a dialog is open)";
	if (s.compacting) return "pi is compacting the session; retry when it is idle";
}

/** Background work a reload would kill or that will start another run: kit shells, their undelivered notices and timers, running subagents. Redacted. */
export function blockers(shells: ShellRow[], runs: Run[]): string[] {
	const out: string[] = [];
	for (const r of Array.isArray(shells) ? shells : []) {
		if (!r?.id) out.push(one(r?.status));
		else out.push(`${r.id.startsWith("wk") ? "timer" : "shell"} ${one(r.id)}: ${one(r.label)}`);
	}
	if ((shells as unknown as Record<symbol, unknown> | undefined)?.[SHELL_NOTICE_WAITS] === true) out.push("shell notice: not delivered yet");
	for (const r of Array.isArray(runs) ? runs : []) if (r && runningLeaves(r)) out.push(`subagent ${one(r.label) || one(r.kind) || one(r.id) || "run"}`);
	return out;
}

// ---- comments that go with the user's next message (Deckhand docs/BROWSER.md §3.7) ----

export type Image = { type: "image"; data: string; mimeType: string };
/** What Deckhand's `pi.attach` holds until the user's next message: Deckhand's text block and images. */
export interface Attachment {
	id: string | number;
	text: string;
	images: Image[];
}
export const ATTACH_IMAGES_MAX = 8;
export const ATTACH_DATA_MAX = 6 * 1024 * 1024; // base64 characters across one message's images
const MIMES = ["image/png", "image/jpeg", "image/gif", "image/webp"];
const BASE64 = /^[A-Za-z0-9+/]+={0,2}$/;

/**
 * Images on the wire (`[{mime, data}]`, data base64) as pi's image content; undefined if absent,
 * a string if invalid (the error).
 */
export function wireImages(v: unknown): Image[] | string | undefined {
	if (v === undefined) return undefined;
	if (!Array.isArray(v)) return "images must be a list";
	if (v.length > ATTACH_IMAGES_MAX) return `at most ${ATTACH_IMAGES_MAX} images`;
	const out: Image[] = [];
	let size = 0;
	for (const [i, x] of v.entries()) {
		if (!MIMES.includes(x?.mime)) return `image ${i + 1}: mime must be image/png, image/jpeg, image/gif or image/webp`;
		if (typeof x.data !== "string" || x.data.length % 4 !== 0 || !BASE64.test(x.data)) return `image ${i + 1}: data must be base64`;
		size += x.data.length;
		out.push({ type: "image", data: x.data, mimeType: x.mime });
	}
	if (size > ATTACH_DATA_MAX) return "images too large";
	return out;
}

/** A `pi.attach` message as an attachment, or the error. */
export function parseAttach(m: Record<string, any>): Attachment | string {
	const id = m.attachment_id;
	if ((typeof id !== "number" && typeof id !== "string") || id === "") return "attachment_id is required";
	if (typeof m.text !== "string" || !m.text.trim()) return "text is required";
	const images = wireImages(m.images);
	if (typeof images === "string") return images;
	return { id, text: m.text, images: images ?? [] };
}

/**
 * The input transform: the user's next message typed in pi (source `interactive`) gets the pending
 * attachment after its own text and images. undefined: leave the input as it is (nothing pending,
 * a message from pi.prompt, RPC or another extension, or a `/` command: pi expands templates and
 * skills after this hook, and the block would end up in their arguments).
 */
export function attachInput(e: { text: string; images?: Image[]; source: string }, a: Attachment | undefined): { text: string; images: Image[] } | undefined {
	if (!a || e.source !== "interactive" || e.text.startsWith("/")) return undefined; // pi's own check
	// restored from pi's queue (Esc) with the block already in it: only the images again
	if (e.text.includes(a.text)) return { text: e.text, images: [...(e.images ?? []), ...a.images] };
	return { text: e.text.trim() ? `${e.text}\n\n${a.text}` : a.text, images: [...(e.images ?? []), ...a.images] };
}

/** A message's text (a user message's content is a string or text and image parts). */
function messageText(content: unknown): string {
	if (typeof content === "string") return content;
	if (!Array.isArray(content)) return "";
	return content.map((p) => (p?.type === "text" && typeof p.text === "string" ? p.text : "")).join("\n");
}

/**
 * Deckhand's pending comments in the bridge: what `pi.attach` holds. A message queued while pi works
 * takes them and acks at once (pi has it; Esc puts its text, block included, back in the editor),
 * so Deckhand stops showing them pending (Send now, Clear or Edit cannot double them). An idle
 * prompt acks once its message starts (`started`, from pi's `message_start`): pi may still refuse
 * it (no model, no auth) or another extension take it, and then the comments go with the next.
 */
export class Attacher {
	held: Attachment | undefined;

	/** pi.attach: replaces what is held. */
	set(a: Attachment) {
		this.held = a;
	}
	/** pi.attach_clear, or the connection dropped (Deckhand sends it again, or clears it). */
	clear() {
		this.held = undefined;
	}
	/** The input transform for the user's message (attachInput), with `ack` for a queued one. */
	input(e: { text: string; images?: Image[]; source: string; streamingBehavior?: string }): { text: string; images: Image[]; ack?: string | number } | undefined {
		const a = this.held;
		const out = attachInput(e, a);
		if (!out || !a) return undefined;
		if (!e.streamingBehavior) return out;
		this.held = undefined;
		return { ...out, ack: a.id };
	}
	/** A message started (pi's message_start): the held attachment if it carries it (ack it). */
	started(message: { role?: string; content?: unknown }): (string | number)[] {
		const a = this.held;
		if (!a || message?.role !== "user" || !messageText(message.content).includes(a.text)) return [];
		this.held = undefined;
		return [a.id];
	}
}

/** pi.prompt's message for sendUserMessage: the text alone, or text then images. */
export function promptContent(text: string, images: Image[]): string | ({ type: "text"; text: string } | Image)[] {
	return images.length ? [{ type: "text", text }, ...images] : text;
}

// ---- commands other extensions send over the bridge's connection (deckhand:command) ----

/**
 * The pi.events names of the command RPC: the bridge serves COMMAND_EVENT, desk (Home)
 * CONTROL_EVENT.
 */
export const COMMAND_EVENT = "deckhand:command";
export const CONTROL_EVENT = "deckhand:control:command";
/** desk (Home) says whether its control connection is up: true / false. */
export const CONTROL_READY = "deckhand:control";
/** The bridge says its tab id after each handshake (desk never targets Home's own tab). */
export const TAB_EVENT = "deckhand:tab";
/** The command pi.reload runs. */
export const RELOAD_COMMAND = "deckhand-reload";
/**
 * The panel contract: producers
 * emit PANELS_EVENT with a list of panels; the bridge emits MODE_EVENT (true: Deckhand draws
 * panels, after each handshake; false: no Deckhand) and producers stop drawing their own column.
 * A producer may get ready after the handshake (one that listens only once its own session_start
 * ran: the bridge loads first), so the bridge says the mode again once every
 * session_start handler has run (resources_discover), and whenever MODE_QUERY is emitted.
 */
export const PANELS_EVENT = "kit:desk:panels";
export const PANEL_ACTION_EVENT = "kit:desk:panel_action";
export const MODE_EVENT = "kit:desk:mode";
export const MODE_QUERY = "kit:desk:mode?";
/** Background shells and timers as rows (ShellRow[]), from a shell extension (the bundled optional
 *  `shell`, or another): the Shells panel (`panels`) and the bridge's blockers. */
export const SHELL_ROWS_EVENT = "kit:shell:rows";
/** Emitted by `extensions/antigravity` when `agy` compacted on its own without triggering pi's `session_compact`. */
export const AGY_COMPACTED_EVENT = "deckhand:antigravity:compacted";
/** Emitted by Deckhand extensions when queuing a `deliverAs: "steer"` message (invisible to `hasPendingMessages()`). */
export const EXT_STEER_EVENT = "deckhand:extension:steer";
/** Emitted by the bridge when a validated `peer.deliver` frame is injected into pi. */
export const PEER_DELIVER_EVENT = "deckhand:peer_deliver";
/** Emitted by the bridge when a validated `peer.reply` frame is injected into pi. */
export const PEER_REPLY_EVENT = "deckhand:peer_reply";

/** Whether the Deckhand bridge handshake capabilities support native peer messaging. */
export function supportsPeerMail(capabilities: unknown): boolean {
	return Array.isArray(capabilities) && (capabilities.includes("pi_tab") || capabilities.includes("peer_mail"));
}
/** Marks the rows the bundled `shell` emits (an own property of the array: pi's event bus passes it on). */
export const OUR_SHELL_ROWS = Symbol.for("deckhand.shell.rows");
/** On those rows: true while a shell's notice waits to reach the agent. It starts a turn, so pi is not idle yet (blockers). */
export const SHELL_NOTICE_WAITS = Symbol.for("deckhand.shell.notice");
/**
 * A SHELL_ROWS_EVENT's rows to keep, or undefined to ignore it. Ours (OUR_SHELL_ROWS) always count;
 * another producer's only until ours were seen. Next to a shell with our tool names ours
 * steps back and publishes nothing, so the other's rows count; this guards against any other
 * producer that publishes (empty) rows next to a shell of ours that stands.
 */
export function shellRows(seen: { ours: boolean }, v: unknown): ShellRow[] | undefined {
	if (!Array.isArray(v)) return undefined;
	if ((v as unknown as Record<symbol, unknown>)[OUR_SHELL_ROWS] === true) seen.ours = true;
	else if (seen.ours) return undefined;
	return v as ShellRow[];
}

/** One producer's PANELS_EVENT into the bridge's panels by name (several producers may publish). */
export function mergePanels(into: Map<string, Panel>, list: unknown): void {
	for (const p of Array.isArray(list) ? list : []) {
		if (!p || typeof p !== "object" || typeof p.panel !== "string" || !p.panel || !Array.isArray(p.rows)) continue;
		into.set(p.panel, p as Panel);
	}
}
export type CommandOutcome = { result: Record<string, any> } | { error: string };
/**
 * The Deckhand core-routed commands that deckhand:command / deckhand:control:command forward:
 * - browser tools (never the user-only ones: browser_upload_answer, browser_agent_take_over,
 *   browser_agent_stop),
 * - app tools (app_call, app_screenshot, app_input, app_events, get_state, new_app_tab,
 *   app_restart, app_close, app_declared; Deckhand keeps a pi tab to its own session and declared
 *   names),
 * - desk_show (show_file),
 * - Atlas memory, skills and instructions customization tools
 *   (core enforces scoping and the Safety Dial on mutations).
 */
export const BROWSER_COMMANDS: ReadonlySet<string> = new Set([
	"browser_tabs", "browser_open", "browser_navigate", "browser_read", "browser_screenshot", "browser_wait", "browser_console", "browser_network", "browser_comments",
	"browser_click", "browser_type", "browser_press", "browser_scroll", "browser_select", "browser_hover", "browser_upload",
	"app_call", "app_screenshot", "app_input", "app_events", "get_state",
	"new_app_tab", "app_restart", "app_close", "app_declared",
	"show_file", "changes_open",
	"memory_search", "memory_open", "memory_sessions", "memory_read_session", "memory_query", "memory_describe", "memory_rebuild",
	"memory_write", "remember", "memory_loaded", "memory_note", "memory_timeline", "memory_nap",
	"skill_list", "skill_write", "skill_lint", "skill_record_use", "memory_recall",
	"instructions_get", "instructions_set", "instructions_adopt",
	"skills_inventory", "skill_set_scope", "skill_adopt", "skills_adopt_all", "skill_trust_assets", "skills_trust_all",
]);
/** Why a command may not go over deckhand:command / deckhand:control:command, or undefined. */
export function browserRefusal(cmd: unknown): string | undefined {
	const type = (cmd as Record<string, unknown> | undefined)?.type;
	if (typeof type !== "string" || !BROWSER_COMMANDS.has(type)) return `This route forwards only allowlisted Deckhand pi-extension commands (${[...BROWSER_COMMANDS].join(", ")}), not ${JSON.stringify(type ?? null)}.`;
}

/**
 * Deckhand commands in flight on one connection, by our line id: a command's `result` line ends it,
 * or, when pending, the `finished` event with its request_id (Deckhand sends that to the requester
 * even without a subscription). A finished event seen before its result line is kept (a few).
 */
/** The line that asks Deckhand to stop a long-running command of this connection (`request_id`: its id). */
export const cancelLine = (id: string, rid: number) => line({ id, type: "cancel", request_id: rid });

export class CommandCalls {
	private byId = new Map<string, { done: (o: CommandOutcome) => void; rid?: number }>();
	private byRid = new Map<number, string>();
	private early = new Map<number, Record<string, any>>();
	private cancelledIds = new Set<string>(); // cancelled before Deckhand's pending reply (its request id) came
	private cancelledRids = new Set<number>(); // cancelled in Deckhand: their late finished is dropped
	private sendCancel: (rid: number) => void;
	/** `sendCancel`: ask Deckhand to stop request `rid` (fire and forget). */
	constructor(sendCancel: (rid: number) => void = () => {}) {
		this.sendCancel = sendCancel;
	}
	private cancelRid(rid: number) {
		this.cancelledRids.add(rid);
		if (this.cancelledRids.size > 32) this.cancelledRids.delete(this.cancelledRids.values().next().value!);
		this.early.delete(rid);
		this.sendCancel(rid);
	}
	/**
	 * We gave up on it (the caller cancelled, or it timed out): end it here at once with `o`, and stop
	 * it in Deckhand (now, or once its request id comes).
	 */
	cancel(id: string, o: CommandOutcome = { error: "cancelled" }) {
		const call = this.byId.get(id);
		if (!call) return;
		if (call.rid !== undefined) this.cancelRid(call.rid);
		else {
			this.cancelledIds.add(id);
			if (this.cancelledIds.size > 32) this.cancelledIds.delete(this.cancelledIds.values().next().value!);
		}
		this.end(id, o);
	}
	/** Waits for line `id`'s outcome. */
	start(id: string, done: (o: CommandOutcome) => void) {
		this.byId.set(id, { done, rid: undefined });
	}
	/** A `result` line: true if it was one of ours. */
	onResult(m: Record<string, any>): boolean {
		const call = this.byId.get(m.id);
		if (!call) {
			if (!this.cancelledIds.delete(m.id)) return false;
			if (m.result?.pending && typeof m.request_id === "number") this.cancelRid(m.request_id);
			return true;
		}
		const result = m.result ?? { ok: false, error: "no result" };
		if (result.pending && typeof m.request_id === "number") {
			if (this.early.has(m.request_id)) {
				const r = this.early.get(m.request_id)!;
				this.early.delete(m.request_id);
				this.end(m.id, { result: r });
			} else {
				call.rid = m.request_id;
				this.byRid.set(m.request_id, m.id);
			}
			return true;
		}
		this.end(m.id, { result });
		return true;
	}
	/** A `finished` event: true if it ended one of ours. */
	onFinished(m: Record<string, any>): boolean {
		if (typeof m.request_id !== "number") return false;
		if (this.cancelledRids.delete(m.request_id)) return true; // ended here already
		const id = this.byRid.get(m.request_id);
		if (id === undefined) {
			this.early.set(m.request_id, m.result ?? {});
			if (this.early.size > 32) this.early.delete(this.early.keys().next().value!);
			return false;
		}
		this.end(id, { result: m.result ?? {} });
		return true;
	}
	/** Stop waiting for one (cancelled, timed out). */
	end(id: string, o: CommandOutcome) {
		const call = this.byId.get(id);
		if (!call) return;
		this.byId.delete(id);
		if (call.rid !== undefined) this.byRid.delete(call.rid);
		call.done(o);
	}
	/** The connection closed: every call ends with `error`. */
	failAll(error: string) {
		for (const id of [...this.byId.keys()]) this.end(id, { error });
		this.early.clear();
		this.cancelledIds.clear();
		this.cancelledRids.clear();
	}
	get size() {
		return this.byId.size;
	}
}

/** A v2 launch belongs to one process. Never promote a control token, or borrow the parent's
 * credentials for a foreground subagent. Reload finds the Agent, not an environment snapshot. */
export function takeLaunch() {
	const socket = process.env.DECKHAND_SOCKET, token = process.env.DECKHAND_TOKEN;
	delete process.env.DECKHAND_SOCKET;
	delete process.env.DECKHAND_TOKEN;
	delete process.env.DECKHAND_CONTROL_TOKEN;
	adoptEnv();
	return socket && token ? { socket, token, pid: process.pid } : undefined;
}

/** Construct each child's environment independently. Nothing is exported through process.env,
 * tool arguments, the transcript, shell history or the process command line. */
export function shellEnvironment(place: { socket: string; token: string }, source = process.env): NodeJS.ProcessEnv { // env-read-ok: the executing agent's own environment
	const env = Object.fromEntries(Object.entries(source).filter(([key]) => !key.startsWith("DECKHAND_")));
	return { ...env, DECKHAND_SOCKET: place.socket, DECKHAND_TOKEN: place.token };
}

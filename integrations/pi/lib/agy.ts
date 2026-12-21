// One Antigravity session: an `agy acp` process (lib/acp.ts) with one ACP session in it, in agy's
// `default` mode. The steps are t3code's (provider-acp AcpSessionRuntime startOnce with
// authenticateEagerly, AntigravityAcpSupport): initialize, `authenticate` with the account's method
// (always: agy picks its credential source from the method, and accepts methods it does not list),
// session/new (or session/resume), the mode, then the model by its `model` config option
// (session/set_config_option); thinking by the option of category `thought_level`. The profile and
// environment are the account's (lib/agy-accounts.ts). No sign-in: auth_required, "No browser is
// available here" (agy 1.5 without a display), or a sign-in link on agy's output.
import { ToolCallTracker } from "./agy-approvals.ts";
import { AcpConnection, type AcpConnectionOptions, AcpError, AGY_MIN_VERSION, AGY_RECOMMENDED_VERSION, answerAgentRequest, type CloseTimes, scrubbedEnv, agyTooOld, initializeParams, SignInRequired } from "./acp.ts";

/** agy's default mode could not be confirmed (setMode): nothing is sent to that session. */
export class ModeUnconfirmed extends AcpError {}

export const SIGN_IN_HINT = "Antigravity is not signed in: run /antigravity login";
const STARTUP_TIMEOUT_MS = 60_000;

export interface AgyModel {
	id: string;
	name: string;
	description?: string;
}

/** The models a session offers: its `model` config option (or v1's `models.availableModels`). */
export function modelsOf(setup: any): AgyModel[] {
	const opt = configOption(setup?.configOptions, "model");
	if (opt) return selectValues(opt).map((o) => ({ id: o.value, name: o.name || o.value, ...(o.description ? { description: o.description } : {}) }));
	const avail = setup?.models?.availableModels;
	if (Array.isArray(avail))
		return avail.filter((m: any) => typeof m?.modelId === "string" && m.modelId).map((m: any) => ({ id: m.modelId, name: typeof m.name === "string" && m.name ? m.name : m.modelId }));
	return [];
}

/** A config option by id, or (for model and thinking) by category. */
export function configOption(options: unknown, idOrCategory: string): any {
	if (!Array.isArray(options)) return undefined;
	return options.find((o: any) => o?.id === idOrCategory) ?? options.find((o: any) => o?.category === idOrCategory);
}

/** A select option's values, flattening groups. */
export function selectValues(opt: any): { value: string; name: string; description?: string }[] {
	if (opt?.type !== "select" || !Array.isArray(opt.options)) return [];
	return opt.options.flatMap((o: any) => ("value" in (o ?? {}) ? [o] : Array.isArray(o?.options) ? o.options : [])).filter((o: any) => typeof o?.value === "string" && o.value);
}

export interface AgySessionOptions {
	agyPath: string;
	cwd: string;
	/** Resume this agy session id instead of starting a new one (session/resume, when advertised). */
	resumeId?: string;
	/** Fork this agy session id into a new session (session/fork, when advertised). */
	forkId?: string;
	/** MCP servers mounted into the session (`session/new`, `session/resume`, and `session/fork`). */
	mcpServers?: unknown[];
	/** Extra system instructions appended on `session/new` / `session/fork` when agy advertises `_meta.antigravity.systemPrompt.append`. */
	systemPrompt?: string;
	/** agy's arguments (the account's profile: agyArgs); `acp` alone by default. */
	args?: string[];
	/** Makes the process's own TMPDIR folder right before agy starts (agy-accounts runDir); removed when it ends. */
	makeRunDir?: () => string;
	env?: NodeJS.ProcessEnv;
	/** The sign-in method passed to `authenticate` (the account's). */
	authMethod?: string;
	/** What a missing sign-in says (the account's command). */
	signInHint?: string;
	/** An interactive sign-in (Gemini Enterprise): agy's link is shown here instead of failing, and authenticate may take this long. */
	signIn?: { showLink: (url: string) => void; timeoutMs: number };
	onUpdate?: (params: any) => void;
	/**
	 * Answers agy's requests of the client (lib/agy-approvals.ts decide); a permission request that
	 * names its tool call by id only comes with what agy's updates said of that call. Without it,
	 * every request is declined (answerAgentRequest).
	 */
	answer?: AcpConnectionOptions["answer"];
	onAgentRequest?: AcpConnectionOptions["onAgentRequest"];
	onExit?: () => void;
	spawnImpl?: AcpConnectionOptions["spawnImpl"];
	/** Override shutdown wait/grace durations (tests); defaults to CLOSE_STDIN_WAIT_MS / CLOSE_TERM_GRACE_MS. */
	closeTimes?: CloseTimes;
}

export class AgySession {
	readonly conn: AcpConnection;
	sessionId = "";
	initialize: any = {};
	configOptions: any[] = [];
	modes: any;
	models: AgyModel[] = [];
	agentVersion = "";
	/** Whether `systemPrompt` was delivered via `session/new` or `session/fork` `_meta.antigravity.systemPrompt.append`. */
	systemPromptApplied = false;
	/** Whether this session was opened via ACP `session/fork`. */
	forked = false;
	/** Latest context-window occupancy and capacity from ACP `usage_update` notifications. */
	contextUsed?: number;
	contextSize?: number;
	/** Slash command names last advertised by ACP `available_commands_update`, or undefined if never sent. */
	availableCommands?: Set<string>;
	private earlyCommands?: Map<string, Set<string>>;
	private commandsWaiters: (() => void)[] = [];
	private signInSeen = false;
	private signInWaiters: ((url: string) => void)[] = [];
	private readonly closeTimes?: CloseTimes;
	private closed = false;
	busy = false;

	private constructor(conn: AcpConnection, closeTimes?: CloseTimes) {
		this.conn = conn;
		this.closeTimes = closeTimes;
	}

	/** Starts agy and opens (or resumes) a session in `default` mode. Throws SignInRequired, AcpError. */
	static async open(o: AgySessionOptions): Promise<AgySession> {
		let self!: AgySession;
		const calls = new ToolCallTracker();
		const answer = o.answer;
		const onAgentRequest = o.onAgentRequest;
		const conn = new AcpConnection(o.agyPath, o.args ?? ["acp"], {
			cwd: o.cwd,
			makeRunDir: o.makeRunDir,
			env: o.env ?? scrubbedEnv(),
			spawnImpl: o.spawnImpl,
			// agy's own changes to its session (mode, options) are tracked whether or not a turn runs
			onUpdate: (p) => {
				if (self?.closed) return;
				self?.track(p);
				calls.track(p);
				o.onUpdate?.(p);
			},
			...(answer ? { answer: (m: string, p: any) => (self?.closed ? answerAgentRequest(m, p) : answer(m, calls.withTracked(m, p))) } : {}),
			...(onAgentRequest ? { onAgentRequest: (m: string, p: any, a: unknown) => { if (!self?.closed) onAgentRequest(m, p, a); } } : {}),
			onSignIn: (url) => (self?.closed ? undefined : o.signIn ? o.signIn.showLink(url) : self?.sawSignIn(url)),
			onExit: () => o.onExit?.(),
		});
		self = new AgySession(conn, o.closeTimes);
		conn.start();
		try {
			await self.handshake(o);
			return self;
		} catch (e) {
			await conn.close(o.closeTimes);
			throw e;
		}
	}

	private hint = SIGN_IN_HINT;

	private sawSignIn(url: string) {
		this.signInSeen = true;
		for (const w of this.signInWaiters.splice(0)) w(url);
	}

	/** `p`, failing with SignInRequired as soon as agy prints a sign-in link. */
	private untilSignIn<T>(p: Promise<T>): Promise<T> {
		if (this.signInSeen) return Promise.reject(new SignInRequired(this.hint));
		return new Promise<T>((resolve, reject) => {
			this.signInWaiters.push(() => reject(new SignInRequired(this.hint)));
			p.then(resolve, reject);
		});
	}

	private async handshake(o: AgySessionOptions) {
		if (o.signInHint) this.hint = o.signInHint;
		const init = await this.conn.request("initialize", initializeParams(), STARTUP_TIMEOUT_MS);
		this.initialize = init ?? {};
		this.agentVersion = String(this.initialize?.agentInfo?.version ?? this.initialize?.info?.version ?? "");
		if (agyTooOld(this.agentVersion))
			throw new AcpError(`Antigravity CLI ${this.agentVersion} is older than ${AGY_MIN_VERSION}, the first that serves other clients: update agy (${AGY_RECOMMENDED_VERSION} or newer)`);
		const signedOut = (e: unknown) =>
			e instanceof SignInRequired ||
			(e instanceof AcpError &&
				// agy 1.5.18: oauth-personal over SSH with no sign-in (-32603 "No browser is available here (…)
				// Run `agy acp --login` …"), and gemini-api-key with no key (-32602 "GEMINI_API_KEY is not
				// set; …"). Each means the account's own sign-in command (this.hint), not agy's advice.
				((e.code === -32603 && /No browser is available here/.test(String(e.data ?? e.message))) || (e.code === -32602 && /GEMINI_API_KEY is not set/.test(String(e.message)))));
		const method = o.authMethod ?? "oauth-personal";
		try {
			await this.untilSignIn(this.conn.request("authenticate", { methodId: method }, o.signIn?.timeoutMs ?? STARTUP_TIMEOUT_MS));
		} catch (e) {
			throw signedOut(e) ? new SignInRequired(this.hint) : e;
		}
		let created: any;
		let via: "resume" | "fork" | "new" = "new";
		try {
			const caps = this.initialize?.agentCapabilities ?? {};
			const mcpServers = Array.isArray(o.mcpServers) ? o.mcpServers : [];
			const canAppendSys = caps?._meta?.antigravity?.systemPrompt?.append === true;
			const sysMeta = o.systemPrompt && canAppendSys ? { _meta: { antigravity: { systemPrompt: { append: o.systemPrompt } } } } : {};
			if (o.resumeId && caps?.sessionCapabilities?.resume != null) {
				via = "resume";
				const r = await this.untilSignIn(this.conn.request("session/resume", { sessionId: o.resumeId, cwd: o.cwd, mcpServers }, STARTUP_TIMEOUT_MS));
				created = { ...r, sessionId: o.resumeId };
			} else if (o.forkId && caps?.sessionCapabilities?.fork != null) {
				via = "fork";
				created = await this.untilSignIn(this.conn.request("session/fork", { sessionId: o.forkId, cwd: o.cwd, mcpServers, ...sysMeta }, STARTUP_TIMEOUT_MS));
			} else {
				created = await this.untilSignIn(this.conn.request("session/new", { cwd: o.cwd, mcpServers, ...sysMeta }, STARTUP_TIMEOUT_MS));
				if (o.systemPrompt && canAppendSys) this.systemPromptApplied = true;
			}
		} catch (e) {
			throw signedOut(e) ? new SignInRequired(this.hint) : e;
		}
		if (typeof created?.sessionId !== "string" || !created.sessionId)
			throw new AcpError(`Antigravity: session/${via} returned no session id`);
		if (via === "fork") {
			if (created.sessionId === o.forkId)
				throw new AcpError(`Antigravity: session/fork returned same session id (${created.sessionId})`);
			this.forked = true;
			if (o.systemPrompt && this.initialize?.agentCapabilities?._meta?.antigravity?.systemPrompt?.append === true) {
				this.systemPromptApplied = true;
			}
		}
		this.sessionId = created.sessionId;
		if (this.earlyCommands?.has(this.sessionId)) this.availableCommands = this.earlyCommands.get(this.sessionId);
		this.earlyCommands = undefined;
		this.configOptions = Array.isArray(created.configOptions) ? created.configOptions : [];
		this.modes = created.modes;
		this.models = modelsOf(created);
		await this.setMode("default");
	}

	/** Whether `/compact` is available: true unless ACP advertised available commands without `"compact"`. */
	get supportsCompactCommand(): boolean {
		return this.availableCommands === undefined || this.availableCommands.has("compact");
	}

	/** Waits briefly for the initial ACP `available_commands_update` (e.g. right after `session/resume`). */
	waitForAvailableCommands(timeoutMs: number, signal?: AbortSignal): Promise<void> {
		if (this.availableCommands !== undefined || !this.conn.alive || this.closed || signal?.aborted || timeoutMs <= 0) {
			return Promise.resolve();
		}
		return new Promise<void>((resolve) => {
			let settled = false;
			const done = () => {
				if (settled) return;
				settled = true;
				clearTimeout(timer);
				signal?.removeEventListener("abort", done);
				const i = this.commandsWaiters.indexOf(done);
				if (i >= 0) this.commandsWaiters.splice(i, 1);
				resolve();
			};
			const timer = setTimeout(done, timeoutMs);
			signal?.addEventListener("abort", done, { once: true });
			this.commandsWaiters.push(done);
			void this.conn.exited.then(done);
		});
	}

	/** agy's session/update for this session: config_option_update, current_mode_update, usage_update, available_commands_update. */
	track(p: any) {
		const u = p?.update;
		if (u?.sessionUpdate === "available_commands_update" && Array.isArray(u.availableCommands)) {
			const names = new Set<string>();
			for (const c of u.availableCommands) {
				if (typeof c?.name === "string" && c.name.trim()) names.add(c.name.trim());
			}
			if (!this.sessionId) {
				if (typeof p?.sessionId === "string" && p.sessionId) {
					this.earlyCommands ??= new Map();
					this.earlyCommands.set(p.sessionId, names);
				}
				return;
			}
			if (p?.sessionId !== this.sessionId) return;
			this.availableCommands = names;
			for (const w of this.commandsWaiters.splice(0)) w();
			return;
		}
		if (!this.sessionId || p?.sessionId !== this.sessionId) return;
		if (u?.sessionUpdate === "config_option_update" && Array.isArray(u.configOptions)) this.configOptions = u.configOptions;
		else if (u?.sessionUpdate === "current_mode_update" && typeof u.currentModeId === "string" && u.currentModeId) {
			const id = u.currentModeId;
			if (this.modes) this.modes = { ...this.modes, currentModeId: id };
			this.configOptions = this.configOptions.map((x: any) => (x?.category === "mode" && x?.type === "select" ? { ...x, currentValue: id } : x));
		} else if (u?.sessionUpdate === "usage_update") {
			const used = typeof u.used === "number" ? u.used : typeof u.contextTokens === "number" ? u.contextTokens : undefined;
			const size = typeof u.size === "number" ? u.size : typeof u.contextWindow === "number" ? u.contextWindow : undefined;
			if (typeof used === "number" && Number.isFinite(used) && used >= 0) this.contextUsed = Math.round(used);
			if (typeof size === "number" && Number.isFinite(size) && size > 0) this.contextSize = Math.round(size);
		}
	}

	/** agy's current mode as it last said. */
	get currentMode(): string | undefined {
		return this.configOptions.find((x: any) => x?.category === "mode" && x?.type === "select")?.currentValue ?? this.modes?.currentModeId;
	}

	/**
	 * agy's mode: by its `mode` config option, else session/set_mode when it reports modes. Fails
	 * closed: a session that reports neither, or whose option does not take the value, is refused
	 * (its mode decides what agy does without asking).
	 */
	async setMode(modeId: string) {
		const refuse = () =>
			new ModeUnconfirmed(`Deckhand cannot confirm that Antigravity runs in its ${modeId} mode (this agy reports no mode it can set): not sending messages to it; update agy`);
		const modeOpt = () => this.configOptions.find((x: any) => x?.category === "mode" && x?.type === "select");
		const opt = modeOpt();
		if (opt) {
			if (opt.currentValue !== modeId) await this.setConfig(opt.id, modeId);
			if (modeOpt()?.currentValue !== modeId) throw refuse();
			return;
		}
		if (!this.modes || !Array.isArray(this.modes.availableModes)) throw refuse();
		if (this.modes.currentModeId !== modeId) {
			if (!this.modes.availableModes.some((m: any) => m?.id === modeId)) throw refuse();
			await this.conn.request("session/set_mode", { sessionId: this.sessionId, modeId }, STARTUP_TIMEOUT_MS);
			this.modes = { ...this.modes, currentModeId: modeId };
		}
	}

	async setConfig(configId: string, value: string) {
		const r = await this.conn.request("session/set_config_option", { sessionId: this.sessionId, configId, value }, STARTUP_TIMEOUT_MS);
		if (Array.isArray(r?.configOptions)) this.configOptions = r.configOptions;
		else this.configOptions = this.configOptions.map((x: any) => (x?.id === configId ? { ...x, currentValue: value } : x));
	}

	get currentModel(): string | undefined {
		return configOption(this.configOptions, "model")?.currentValue;
	}

	/** Selects `modelId` (agy's own default for "default"). Throws when the account has no such model. */
	async selectModel(modelId: string) {
		if (!modelId || modelId === "default") return;
		const opt = configOption(this.configOptions, "model");
		if (!opt) throw new AcpError(`This Antigravity session offers no model choice, so it cannot run '${modelId}': pick Antigravity (agy's default model) in /model`);
		if (!selectValues(opt).some((v) => v.value === modelId)) throw new AcpError(`Antigravity model '${modelId}' is not available for this account: pick another in /model`);
		if (opt.currentValue !== modelId) {
			await this.setConfig(opt.id, modelId);
			this.contextSize = undefined;
		}
	}

	/** Thinking: pi's level when agy's `thought_level` option has a value of that name (or "off" when pi turns thinking off and agy offers "off"). */
	async selectThinking(level: string | undefined) {
		const opt = configOption(this.configOptions, "thought_level");
		if (!opt) return;
		const vals = selectValues(opt);
		const target = level ?? (vals.some((v) => v.value === "off") ? "off" : undefined);
		if (!target) return;
		if (vals.some((v) => v.value === target) && opt.currentValue !== target) await this.setConfig(opt.id, target);
	}

	get thinkingLevels(): string[] {
		return selectValues(configOption(this.configOptions, "thought_level")).map((v) => v.value);
	}

	/** One prompt turn; resolves with agy's PromptResponse ({stopReason, usage?}). */
	/** session/prompt, with only the kinds of block agy said it takes (promptBlocksFor). */
	prompt(prompt: unknown[]): Promise<any> {
		return this.conn.request("session/prompt", { sessionId: this.sessionId, prompt: promptBlocksFor(this.initialize?.agentCapabilities?.promptCapabilities, prompt) });
	}

	cancel() {
		this.conn.notify("session/cancel", { sessionId: this.sessionId });
	}

	/** session/close when agy advertises it, then the process ends. */
	async close(t?: CloseTimes) {
		this.closed = true;
		if (this.conn.alive && this.initialize?.agentCapabilities?.sessionCapabilities?.close != null && this.sessionId)
			await this.conn.request("session/close", { sessionId: this.sessionId }, 2000).catch(() => {});
		await this.conn.close(t ?? this.closeTimes);
	}
}

/** The models of a throwaway session (closed again), for /model. */
export async function probeModels(o: Omit<AgySessionOptions, "resumeId" | "forkId">): Promise<{ models: AgyModel[]; thinking: string[]; version: string }> {
	const s = await AgySession.open(o);
	try {
		return { models: s.models, thinking: s.thinkingLevels, version: s.agentVersion };
	} finally {
		await s.close();
	}
}

type BareOptions = Pick<AgySessionOptions, "agyPath" | "cwd" | "args" | "env" | "spawnImpl" | "makeRunDir">;

/**
 * The prompt blocks agy takes, by its initialize's promptCapabilities: text always; image, audio
 * and embedded resources only when it says true (agy 1.5.18: image and embeddedContext, no audio).
 * A block left out becomes a short note, so the model knows something was there.
 */
export function promptBlocksFor(caps: any, blocks: unknown[]): unknown[] {
	const takes: Record<string, boolean> = { image: caps?.image === true, audio: caps?.audio === true, resource: caps?.embeddedContext === true };
	return blocks.map((b: any) => {
		const t = b?.type;
		if (t === "text" || t === "resource_link" || !(t in takes) || takes[t]) return b;
		return { type: "text", text: `[An ${t === "resource" ? "attached file" : t} was left out: this Antigravity CLI does not take ${t === "resource" ? "attached files" : `${t} input`}]` };
	});
}

/** `initialize` only (no session, no sign-in): agy's reported version. */
export async function agyVersion(o: BareOptions): Promise<string> {
	const conn = new AcpConnection(o.agyPath, o.args ?? ["acp"], { cwd: o.cwd, env: o.env ?? scrubbedEnv(), spawnImpl: o.spawnImpl, makeRunDir: o.makeRunDir });
	conn.start();
	try {
		const init = await conn.request("initialize", initializeParams(), 30_000);
		return String(init?.agentInfo?.version ?? init?.info?.version ?? "");
	} finally {
		await conn.close();
	}
}

/** Sign-out by agy's own ACP `logout` (t3code AntigravityAuth.logout): its saved login goes, its history stays. */
export async function agyLogout(o: BareOptions): Promise<void> {
	const conn = new AcpConnection(o.agyPath, o.args ?? ["acp"], { cwd: o.cwd, env: o.env ?? scrubbedEnv(), spawnImpl: o.spawnImpl, makeRunDir: o.makeRunDir });
	conn.start();
	try {
		const init = await conn.request("initialize", initializeParams(), 30_000);
		if (init?.agentCapabilities?.auth?.logout == null) throw new AcpError("This Antigravity version cannot sign out: update agy");
		await conn.request("logout", {}, 90_000);
	} finally {
		await conn.close();
	}
}

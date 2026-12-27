/**
 * Deckhand's Antigravity extension: Google Antigravity in pi tabs, through the user's own
 * Antigravity CLI (`agy acp`, ACP over stdio: lib/acp.ts, lib/agy.ts), as t3code drives it.
 *
 * - Without agy (the path set by `/antigravity path` in accounts.json, else `agy` on
 *   PATH: a few stats, no process) only `/antigravity` is registered: it says
 *   where to get agy and sets its path. No provider, hook, status line or output. Once a path is
 *   set, the rest is registered in the same pi session. No environment variable picks the binary.
 * - With agy: one pi provider per account (lib/agy-accounts.ts): `antigravity` for the account
 *   `default`, `antigravity-<name>` for the others, each with a private agy profile and its own
 *   sign-in method. The user picks the account by picking its model; nothing switches accounts by
 *   itself. Loading reads accounts.json only; profiles are made when agy first runs for an account.
 *   accounts.json is read again whenever the extension acts (Deckhand changes it too); an account
 *   Deckhand added while pi runs gets its provider at pi's next start or /reload.
 * - `/antigravity`: the status (agy and its version, each account, its method, whether it is signed
 *   in, its models) and a menu; `/antigravity add|login|logout|remove|models [name]` directly;
 *   `/antigravity path [/abs/agy]` sets (or clears) agy's path; `/antigravity login` (no name)
 *   signs in the default account. `/antigravity compact` compacts the current agy session only.
 *   It is the only command: pi 1.5.2 builds its autocomplete list
 *   at start, reload and session switch only, so a command registered later (by /antigravity path)
 *   would not be offered until then.
 * - Honest: Deckhand's own client name (deckhand-pi), no spoofed headers; agy keeps its sign-in,
 *   Deckhand never reads it and never calls Google. An API key lives in pi's credential store
 *   (`/login antigravity-<name>`) and reaches agy only in its environment.
 * - Approvals (lib/agy-approvals.ts): agy runs in its `default` mode and asks; Deckhand answers as a
 *   pi tab treats pi's own tools: allowed once (never "always"), except what the user's guardrails
 *   rules block or ask, what a read-only session forbids and protected credential files (refused). `/antigravity approvals ask [name]` confirms every
 *   action of that account; `allow` (the default) goes back. agy's questions are a select.
 * - One tool, `antigravity` (lib/agy-delegate.ts): any pi model hands a self-contained task to a
 *   fresh agy session on a signed-in account and gets agy's final answer. Registered at
 *   session_start (never while loading: test/conflicts.test.ts), and only when agy is found, an
 *   account is signed in and no other extension has the name. No flags.
 */
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import type { ExtensionAPI, ExtensionContext } from "@earendil-works/pi-coding-agent";
import { spawn } from "node:child_process";
import { findAgy, NOT_FOUND, SignInRequired, signalGroup, usableAgyPath } from "../../lib/acp.ts";
import { Type } from "typebox";
import { AgySession, agyLogout, agyVersion, probeModels } from "../../lib/agy.ts";
import { APPROVAL_MODES, type ApprovalMode, isApprovalMode, noToolsSession, readonlySession } from "../../lib/agy-approvals.ts";
import { isSubagentChild } from "../../lib/subagent-child.ts";
import { DELEGATE_DESCRIPTION, DELEGATE_TOOL, delegate } from "../../lib/agy-delegate.ts";
import { loadedTools } from "../../lib/claims.ts";
import {
	type Account,
	agyArgs,
	agyEnvFor,
	approvalsOf,
	dataRoot,
	defaultNameOf,
	explainError,
	hasSavedLogin,
	isMethod,
	loadAccounts,
	METHODS,
	type Method,
	methodLabel,
	noteAgySeen,
	cachedModels,
	claimListing,
	noteModelList,
	noteModels,
	noteModelThinking,
	notSignedIn,
	prepareProfile,
	profileOf,
	providerIdOf,
	runDir,
	riderReason,
	seenAgyVersion,
	signInHint,
	supportsAutoCompactOverride,
	supportsNoToolsFlags,
	updateAccounts,
	signInCommand,
	storedAgyPath,
	usesKey,
	validName,
	keychainHolder,
} from "../../lib/agy-accounts.ts";
import { agyLogin } from "../../lib/agy-login.ts";
import { EXCLUDED_TOOLS, type McpCallResult, PI_BUILTIN_TOOLS, type PiToolDef, toolResultToMcpContent } from "../../lib/agy-mcp.ts";
import { compactionNotice, createAntigravity, modelList, type Registry } from "../../lib/antigravity.ts";
import { AGY_COMPACTED_EVENT, deckhandEnv } from "../../lib/protocol.ts";

/** What ends the agy processes when pi exits: one exit listener for the process, however often the extension loads. */
const KILLERS: Set<() => void> = ((globalThis as any)[Symbol.for("deckhand.antigravity.killers")] ??= (() => {
	const set = new Set<() => void>();
	process.once("exit", () => {
		for (const kill of set) kill();
	});
	return set;
})());

/**
 * The background model listing after pi starts (refreshModels): `off` turns it off (the tests'
 * helper, test/pi-rules.ts, does, so no test lists models unless it asks), `delayMs` is how long
 * after session_start it waits, `last` is the running one. One object for the process.
 */
const PROBE: { off?: boolean; delayMs: number; jitterMs?: number; last?: Promise<void> } = ((globalThis as any)[Symbol.for("deckhand.antigravity.probe")] ??= { delayMs: 3000 });
/** A list this young (or a listing tried this recently, by any pi) is not asked for again at start. */
export const MODELS_FRESH_MS = 10 * 60_000;

const SUBCOMMANDS = ["status", "add", "login", "logout", "remove", "models", "approvals", "compact", "path"] as const;

/** How much pi's transcript grows before Deckhand's end-of-turn compaction is tried again after one that failed or stayed above the threshold. */
const CUT_RETRY_GROWTH = 20_000;

/** The keepRecentTokens pi keeps when it compacts, unless settings say otherwise (pi's DEFAULT_COMPACTION_SETTINGS). */
const KEEP_RECENT_TOKENS = 20_000;

/**
 * pi's transcript as pi would send it to another model, in tokens: characters / 4 (pi's
 * estimateTokens, which rounds up per message, so never above pi's own), an image 1,200.
 * `recent`: without pi's last compaction summary, what pi's next compaction would summarize from.
 */
function transcriptTokens(ctx: ExtensionContext, recent = false): number {
	let chars = 0;
	for (const m of (ctx.sessionManager as any).buildSessionProjection?.()?.messages ?? []) {
		if ((recent && m?.role === "compactionSummary") || m?.excludeFromContext) continue;
		for (const v of [m?.summary, m?.command, m?.output]) if (typeof v === "string") chars += v.length;
		if (typeof m?.content === "string") chars += m.content.length;
		else if (Array.isArray(m?.content))
			for (const b of m.content) chars += b?.type === "image" ? 4800 : b?.type === "toolCall" ? String(b.name ?? "").length + JSON.stringify(b.arguments ?? {}).length : String(b?.text ?? b?.thinking ?? "").length;
	}
	return Math.floor(chars / 4);
}

type CompactionSettings = { enabled?: boolean; reserveTokens?: number; keepRecentTokens?: number; modelOverrides?: Record<string, { reserveTokens?: number }> };

/** Compatibility with pi versions that don't expose their effective settings to extensions. */
function readCompactionSettings(file: string): CompactionSettings | undefined {
	try {
		return JSON.parse(fs.readFileSync(file, "utf8"))?.compaction;
	} catch {
		return undefined;
	}
}

function globToRegExp(pattern: string): RegExp {
	const escaped = pattern.replace(/[.+?^${}()|[\]\\]/g, "\\$&").replace(/\*/g, ".*");
	return new RegExp(`^${escaped}$`);
}

/**
 * Parses Pi CLI tool-restriction flags (`--no-tools`, `--tools`, `--exclude-tools`) from `argv`.
 * Matches Pi's CLI semantics: the last `--tools` wins; `--exclude-tools` entries accumulate.
 */
function parsePiToolRestrictions(argv: readonly string[]): {
	noTools: boolean;
	allowlist: Set<string> | undefined;
	excludeRes: RegExp[];
} {
	let noTools = false;
	let allowlist: Set<string> | undefined;
	const excludeRes: RegExp[] = [];
	const parseCsv = (raw: string) =>
		raw
			.split(",")
			.map((s) => s.trim())
			.filter(Boolean);
	for (let i = 0; i < argv.length; i++) {
		const a = argv[i];
		if (a === "--") break;
		if (a === "--no-tools") {
			noTools = true;
		} else if (a === "--tools" && i + 1 < argv.length) {
			allowlist = new Set(parseCsv(argv[++i]));
		} else if (a.startsWith("--tools=")) {
			allowlist = new Set(parseCsv(a.slice("--tools=".length)));
		} else if (a === "--exclude-tools" && i + 1 < argv.length) {
			for (const pat of parseCsv(argv[++i])) excludeRes.push(globToRegExp(pat));
		} else if (a.startsWith("--exclude-tools=")) {
			for (const pat of parseCsv(a.slice("--exclude-tools=".length))) excludeRes.push(globToRegExp(pat));
		}
	}
	return { noTools, allowlist, excludeRes };
}

export default function antigravity(pi: ExtensionAPI) {
	const root = dataRoot();
	let agyPath = findAgy(process.env, storedAgyPath(root)); // env-read-ok: PATH only (findAgy)
	let active = false;
	let cwd = process.cwd();
	let setStatus: ((text: string | undefined) => void) | undefined;
	let registry: Registry | undefined;
	/** The session's context (session_start): its UI answers agy's approvals in a tab. */
	let uiCtx: ExtensionContext | undefined;
	let version = "";
	/**
	 * agy compacted (onCompacted, /antigravity compact) and no pi compaction was attempted since: pi's
	 * branch tip then. Used up by the first attempt, whether it works or not: one per agy compaction.
	 */
	let pendingAgy: string | undefined;
	/** Deckhand's own end-of-turn compaction is running; the branch tip of the last attempt; the transcript estimate below which it is not tried again. */
	let cutting = false;
	let cutTip: string | undefined;
	let cutFloor: number | undefined;
	/** Set when manual /compact falls back to pi-side compaction because agy does not advertise /compact; consumed on session_compact. */
	let pendingDetach: { ag: ReturnType<typeof createAntigravity>; sessionId: string; agySessionId?: string } | undefined;
	const live = new Map<string, { account: Account; ag: ReturnType<typeof createAntigravity> }>();

	/** The accounts as accounts.json has them now (Deckhand may have changed it), `default` first. */
	const accountsNow = () => loadAccounts(root);
	const accountNow = (name: string) => accountsNow().find((a) => a.name === name);

	/**
	 * How agy runs for an account: its profile, environment and method. A sign-in (`login`) gets the
	 * same environment as the account's sessions, so it stores where they read: the keychain account
	 * in the keychain, every other one in its profile (lib/agy-accounts.ts agyEnvFor).
	 */
	const launchOf = (a: Account, key: string | undefined, login = false, opts?: { denyListPath?: string; session?: boolean; noTools?: boolean; piAgent?: boolean; autoCompactThreshold?: number }) => {
		// a Google account with no sign-in of its own would run as the keychain account's: refused
		// (its own sign-in, `login`, is what fixes it)
		const knownVersion = version || (agyPath ? seenAgyVersion(root, agyPath) : undefined);
		const agentFlags = !login && opts?.session === true && supportsNoToolsFlags(knownVersion);
		const noTools = agentFlags && (opts.noTools === true || noToolsSession());
		// Only provider sessions can mount the deckhand-pi MCP bridge, not the standalone delegate.
		const piAgent = agentFlags && !noTools && opts.piAgent === true;
		const autoCompactThreshold =
			!login && opts?.session === true && supportsAutoCompactOverride(knownVersion) &&
			typeof opts.autoCompactThreshold === "number" && Number.isSafeInteger(opts.autoCompactThreshold) && opts.autoCompactThreshold > 0
				? opts.autoCompactThreshold
				: undefined;
		const managedOnly = deckhandEnv("DECKHAND_AGY_MANAGED_ONLY") === "1";
		const p = prepareProfile(root, a, undefined, { noTools, piAgent, managedOnly }); // a folder used in place that is gone: said first
		const rider = login ? undefined : riderReason(root, a);
		if (rider) throw new Error(rider);
		// the process's own TMPDIR is made only when agy starts (and removed when it ends)
		return {
			args: agyArgs(p, login, { noTools, noToolsAgent: p.noToolsAgent, piAgent: p.piAgent }),
			env: agyEnvFor(a, p, key, undefined, p.tmpDir, { denyListPath: opts?.denyListPath, autoCompactThreshold }),
			makeRunDir: () => runDir(p),
			authMethod: a.method,
			signInHint: notSignedIn(a),
			deckhandFirstHook: p.deckhandFirstHook === true,
		};
	};
	/** The account as accounts.json has it now; one removed there (by Deckhand, another pi) is not made again. */
	const current = (name: string) => {
		const a = accountNow(name);
		if (!a) throw new Error(`The Antigravity account "${name}" was removed`);
		return a;
	};

	let lastCompaction: { global?: CompactionSettings; project?: CompactionSettings } = {};
	const readProjectTrusted = (): boolean => {
		if (stopped) return false;
		try {
			return uiCtx?.isProjectTrusted?.() === true;
		} catch {
			return false;
		}
	};
	const readCompactionFromDisk = () => {
		const raw = process.env.PI_CODING_AGENT_DIR;
		const dir = !raw ? path.join(os.homedir(), ".pi", "agent") : raw === "~" ? os.homedir() : raw.startsWith("~/") ? path.join(os.homedir(), raw.slice(2)) : raw;
		const global = readCompactionSettings(path.join(dir, "settings.json"));
		const project = readProjectTrusted() ? readCompactionSettings(path.join(cwd, ".pi", "settings.json")) : undefined;
		return { global, project };
	};
	const compactionSettings = () => {
		if (stopped) return lastCompaction;
		if (typeof pi.getSettings === "function") {
			try {
				lastCompaction = { global: pi.getSettings()?.compaction, project: undefined };
				return lastCompaction;
			} catch {
				// Stale pi ctx after reload or session replacement: fall back to cached or disk settings.
				if (lastCompaction.global !== undefined || lastCompaction.project !== undefined) return lastCompaction;
				return readCompactionFromDisk();
			}
		}
		lastCompaction = readCompactionFromDisk();
		return lastCompaction;
	};
	const keepRecentTokens = () => {
		const { global, project } = compactionSettings();
		const keep = project?.keepRecentTokens ?? global?.keepRecentTokens ?? KEEP_RECENT_TOKENS;
		return Number.isSafeInteger(keep) && keep >= 0 ? keep : KEEP_RECENT_TOKENS;
	};
	const compactionThreshold = (modelKey: string, window: number) => {
		const { global, project } = compactionSettings();
		if ((project?.enabled ?? global?.enabled) === false) return undefined;
		const reserve = project?.modelOverrides?.[modelKey]?.reserveTokens ?? global?.modelOverrides?.[modelKey]?.reserveTokens ?? project?.reserveTokens ?? global?.reserveTokens ?? 16_384;
		return Number.isSafeInteger(reserve) && reserve >= 0 ? window - reserve : undefined;
	};

	/** Registers the `antigravity` tool once: agy found, not a pi-subagents child, an account signed in, the name free. */
	let toolOn = false;

	/**
	 * Collects pi's `exposure: "deferred"` tools (e.g. third-party deferred tools such as `intercom`)
	 * when pi exposes `ctx.executeTool()` and the session does not have a restricted tool allowlist
	 * (`--tools read,grep,find,ls`, `PI_KIT_READONLY=1`, `--no-tools`, `--exclude-tools`, or a
	 * restricted `getActiveTools()` set) — without registering any extra hidden Deckhand tool and
	 * without exposing hidden `exposure: "direct"` or `exposure: "codemode"` declarations.
	 */
	const collectAllowedDeferredTools = (): PiToolDef[] => {
		if (stopped || noToolsSession() || readonlySession()) return [];
		const getAll = (pi as any).getAllTools;
		if (typeof getAll !== "function" || typeof (uiCtx as any)?.executeTool !== "function") return [];
		const restrictions = parsePiToolRestrictions(process.argv);
		if (restrictions.noTools) return [];
		let all: any[] = [];
		try {
			all = getAll.call(pi) ?? [];
		} catch {
			return [];
		}
		const getActive = (pi as any).getActiveTools;
		let activeSet = new Set<string>();
		if (typeof getActive === "function") {
			try {
				activeSet = new Set<string>(getActive.call(pi) ?? []);
			} catch {}
			// Respect empty active tool sets (e.g. explicit --tools "" or all tools disabled).
			if (activeSet.size === 0) return [];
			// Respect restricted built-in-only allowlists (e.g. --tools read,grep,find,ls):
			// never expose inactive deferred extensions when no non-built-in tool is active.
			let hasNonBuiltinActive = false;
			for (const n of activeSet) {
				if (!PI_BUILTIN_TOOLS.has(n)) {
					hasNonBuiltinActive = true;
					break;
				}
			}
			if (!hasNonBuiltinActive) return [];
			// Respect runtime/CLI allowlists that excluded the registered `antigravity` extension tool.
			if (all.some((t) => t?.name === DELEGATE_TOOL) && !activeSet.has(DELEGATE_TOOL)) return [];
		}
		const deferred: PiToolDef[] = [];
		for (const t of all) {
			const name = typeof t?.name === "string" ? t.name : "";
			if (!name || EXCLUDED_TOOLS.has(name) || activeSet.has(name)) continue;
			if (t.exposure !== "deferred") continue;
			if (restrictions.allowlist !== undefined && !restrictions.allowlist.has(name)) continue;
			if (restrictions.excludeRes.some((re) => re.test(name))) continue;
			deferred.push({
				name,
				...(typeof t.description === "string" ? { description: t.description } : {}),
				...(t.parameters && typeof t.parameters === "object" ? { parameters: t.parameters } : {}),
			});
		}
		return deferred;
	};

	const readExtraPiTools = (): { deferred: PiToolDef[] } => ({ deferred: collectAllowedDeferredTools() });

	/**
	 * Executes a bridged `exposure: "deferred"` pi tool directly through `uiCtx.executeTool()`
	 * without registering a 13th Deckhand tool in pi. Only allowed while an Antigravity provider is
	 * active, and strictly restricted to tools permitted by `collectAllowedDeferredTools()`.
	 */
	const executeDeferredTool = async (
		target: string,
		args: Record<string, unknown>,
		signal?: AbortSignal,
	): Promise<McpCallResult> => {
		if (stopped || !uiCtx || !activeEntry(uiCtx)) {
			return { content: [{ type: "text", text: "Deferred tool execution is only available during Antigravity turns" }], isError: true };
		}
		const execTool = (uiCtx as any).executeTool;
		if (typeof execTool !== "function") {
			return { content: [{ type: "text", text: "This pi version does not support nested execution of deferred tools (ctx.executeTool)" }], isError: true };
		}
		if (!target || EXCLUDED_TOOLS.has(target)) {
			return { content: [{ type: "text", text: `Deferred tool "${target}" is not allowed` }], isError: true };
		}
		if (!collectAllowedDeferredTools().some((t) => t.name === target)) {
			return { content: [{ type: "text", text: `Deferred tool "${target}" is not available under the current tool allowlist` }], isError: true };
		}
		const outcome = await execTool.call(uiCtx, target, args ?? {}, { signal });
		const res = outcome?.result;
		const isError = !!(outcome?.isError || res?.isError);
		return {
			content: toolResultToMcpContent(res?.content),
			...(isError ? { isError: true } : {}),
		};
	};

	const register = (a: Account) => {
		const providerId = providerIdOf(a.name);
		const ag = createAntigravity({
			agyPath: agyPath!,
			cwd: () => cwd,
			status: (t) => {
				if (stopped) return;
				try {
					setStatus?.(t);
				} catch {}
			},
			providerId,
			compactionThreshold: (modelId, window) => compactionThreshold(`${providerId}/${modelId}`, window),
			account: a.name,
			keyAuth: usesKey(a),
			explain: (m) => explainError(m, a),
			launch: (key, opts) => launchOf(current(a.name), key, false, { ...opts, session: true, piAgent: true }),
			ledgerDir: path.join(profileOf(root, a).acpDir, "deckhand-sessions"),
			profileDir: profileOf(root, a).geminiHome,
			onModels: (n, list, thinking) => {
				if (!stopped) noteModels(root, a.name, list, thinking, n);
			},
			onModelThinking: (modelId, levels) => {
				if (!stopped) noteModelThinking(root, a.name, modelId, levels);
			},
			onVersion: (v) => {
				if (stopped) return;
				version = v || version;
				if (agyPath && version) noteAgySeen(root, agyPath, version);
			},
			initialModels: cachedModels(root, a.name),
			approvals: () => {
				let hasUI = false;
				let ui: any;
				if (!stopped && uiCtx) {
					try {
						hasUI = !!uiCtx.hasUI;
						ui = hasUI ? (uiCtx.ui as any) : undefined;
					} catch {
						hasUI = false;
						ui = undefined;
					}
				}
				return { cwd, hasUI, ui, readonly: readonlySession(), mode: approvalsOf(root, a.name) };
			},
			getExtraPiTools: readExtraPiTools,
			executeDeferredTool,
			onCompacted: ({ sessionId, piWillEmitCompact }) => {
				if (stopped) return;
				try {
					pendingAgy = uiCtx?.sessionManager?.getLeafId?.() ?? "";
				} catch {
					pendingAgy = "";
				}
				try {
					pi.events?.emit(AGY_COMPACTED_EVENT, { sessionId, deferred: piWillEmitCompact });
				} catch {}
			},
			windowBoundedUsage: () => {
				if (isSubagentChild()) return true;
				if (stopped || !uiCtx) return false;
				try {
					return uiCtx.hasUI === false;
				} catch {
					return false;
				}
			},
			projectTrusted: readProjectTrusted,
		});
		ag.bind(registry);
		const old = live.get(a.name);
		live.set(a.name, { account: a, ag });
		if (old) void old.ag.closeAll({ permanent: true });
		pi.registerProvider(ag.provider as any);
	};
	const activeEntry = (ctx: ExtensionContext) => [...live.values()].find(({ ag }) => ag.provider.id === ctx.model?.provider);
	const activeProvider = (ctx: ExtensionContext) => activeEntry(ctx)?.ag;
	const compactActive = async (ag: ReturnType<typeof createAntigravity>, ctx: ExtensionContext, signal?: AbortSignal) => {
		const sm = ctx.sessionManager;
		const entry = sm.getBranch().findLast((e) => e.type === "message" && e.message.role === "assistant");
		const answer = entry?.type === "message" && entry.message.role === "assistant" ? entry.message : undefined;
		const acct = activeEntry(ctx)?.account;
		const apiKey = acct ? await keyOf(ctx, acct) : undefined;
		const r = await ag.compact(sm.getSessionId?.() ?? "default", ctx.model!.id, answer, signal, { contextWindow: ctx.model?.contextWindow, apiKey });
		return { r, anchorId: entry?.id };
	};
	/**
	 * Registers the accounts' providers and the hooks, once agy is found: at load,
	 * or later in the session from /antigravity path (`ctx` then stands in for session_start).
	 */
	const activate = (ctx?: ExtensionContext) => {
		if (active || !agyPath) return;
		active = true;
		for (const a of loadAccounts(root)) register(a);
		// agy processes end with pi: with the session (below), and at exit
		const kill = () => {
			for (const { ag } of live.values()) ag.killAll();
			probeKill?.();
		};
		KILLERS.add(kill);

		pi.on("session_start", async (_e: unknown, ctx: ExtensionContext) => {
			pendingAgy = cutTip = cutFloor = undefined;
			pendingDetach = undefined;
			cutting = false;
			cwd = ctx.cwd || cwd;
			uiCtx = ctx;
			registry = (ctx as any).modelRegistry;
			for (const { ag } of live.values()) ag.bind(registry);
			setStatus = ctx.hasUI ? (t) => ctx.ui.setStatus("antigravity", t) : undefined;
			compactionSettings();
			await offerTool(ctx);
			scheduleRefresh(ctx);
		});

		pi.on("session_shutdown", async () => {
			clearTimeout(refreshTimer);
			stopped = true;
			pendingDetach = undefined;
			probeKill?.();
			KILLERS.delete(kill);
			try {
				setStatus?.(undefined);
			} catch {}
			setStatus = undefined;
			uiCtx = undefined;
			registry = undefined;
			const entries = [...live.values()];
			live.clear();
			for (const { ag } of entries) ag.bind(undefined);
			await Promise.all(entries.map(({ ag }) => ag.closeAll({ permanent: true })));
		});

		// agy compacts its own context; pi's transcript is cut by pi's own compaction (its summary
		// written by agy: lib/antigravity.ts summarize) whenever agy compacts, so a switch to another
		// model never sends a transcript far larger than what agy held:
		// - threshold: once, right after agy's /compact at a turn's end (not in a print or json run,
		//   a subagent child that ends there); any other automatic one is cancelled, as is overflow:
		//   agy's context is agy's to compact (no loop against agy).
		// - manual (/compact): agy's /compact on the live session first (cancelled if that fails),
		//   then pi's; agy's is skipped when pi's cut would drop the answer that links pi's
		//   transcript to agy's session (its next turn starts a new agy session from pi's summary).
		// - Deckhand's own end-of-turn compaction (agent_settled): pi's only, and none when pi's
		//   preparation has no messages to summarize (a summary of a turn's start alone).
		// Each attempt uses up the pending agy compaction (proceed).
		pi.on("session_before_compact", async (event, ctx) => {
			pendingDetach = undefined;
			const sm = ctx.sessionManager;
			const proceed = () => {
				pendingAgy = undefined;
				cutTip = sm.getLeafId?.() ?? undefined;
				return undefined;
			};
			const cancel = { cancel: true as const };
			const ag = activeProvider(ctx);
			if (!ag) return proceed();
			if (event.signal?.aborted) return cancel;
			const branch: any[] = event.branchEntries ?? sm.getBranch();
			const entry = branch.findLast((e: any) => e.type === "message" && e.message.role === "assistant");
			if (event.reason === "threshold" || event.reason === "overflow") {
				if (event.reason !== "threshold") return cancel;
				const answer = entry?.type === "message" && entry.message.role === "assistant" ? entry.message : undefined;
				if (!ag.consumeAutoCompaction(sm.getSessionId?.() ?? "default", answer)) return cancel;
				return ctx.mode === "print" || ctx.mode === "json" ? cancel : proceed();
			}
			if (cutting) return event.preparation?.messagesToSummarize?.length ? proceed() : cancel;
			const at = entry ? branch.findIndex((e: any) => e.id === entry.id) : -1;
			if (at >= 0 && branch.findIndex((e: any) => e.id === event.preparation?.firstKeptEntryId) > at) return proceed();
			const { r } = await compactActive(ag, ctx, event.signal);
			if (r.status === "unsupported") {
				if (event.preparation && !event.preparation.messagesToSummarize?.length) {
					if (ctx.hasUI) ctx.ui.notify(compactionNotice(r), "warning");
					return cancel;
				}
				const answer = entry?.type === "message" && entry.message.role === "assistant" ? entry.message : undefined;
				pendingDetach = {
					ag,
					sessionId: sm.getSessionId?.() ?? "default",
					agySessionId: typeof answer?.responseId === "string" ? answer.responseId : undefined,
				};
				return proceed();
			}
			if (r.status !== "compacted" && r.status !== "unverified" && r.status !== "no-session") {
				if (ctx.hasUI) ctx.ui.notify(compactionNotice(r), "warning");
				return cancel;
			}
			return proceed();
		});
		pi.on("session_compact", (_event, ctx) => {
			if (!pendingDetach) return;
			const sid = ctx.sessionManager.getSessionId?.() ?? "default";
			const d = pendingDetach;
			pendingDetach = undefined;
			if (d.sessionId === sid) d.ag.detachSession(d.sessionId, d.agySessionId);
		});
		// The end of a run: pi's compaction (ctx.compact) when an agy compaction on this branch is
		// pending (mid-turn, below the threshold after the turn, /antigravity compact), or when pi's
		// transcript outgrew the threshold while agy's context did not (a new agy session, an older
		// transcript). Never while a compaction runs, messages wait or agy still runs a step or tool
		// call, nor at the tip of the last attempt; the size check not again below the estimate where
		// the last one failed or stayed above the threshold. A pending agy compaction on a branch
		// left (/tree), or with pi's transcript too small to be worth a summary (under twice
		// keepRecentTokens), is dropped; a failed attempt uses it up too: one per agy compaction.
		pi.on("agent_settled", async (event: any, ctx: ExtensionContext) => {
			const sm = ctx.sessionManager;
			const tip = sm.getLeafId?.() ?? undefined;
			if (pendingAgy && !sm.getBranch().some((e: any) => e.id === pendingAgy)) pendingAgy = undefined;
			const model = ctx.model;
			const ag = activeProvider(ctx);
			if (event?.aborted || cutting || !model || !ag || typeof ctx.compact !== "function") return;
			if (ag.busy(sm.getSessionId?.() ?? "default") || ctx.isIdle?.() === false) return;
			if (ctx.mode === "print" || ctx.mode === "json" || ctx.hasPendingMessages?.()) return; // a one-shot run ends here
			const threshold = compactionThreshold(`${model.provider}/${model.id}`, model.contextWindow ?? 0);
			if (!tip || tip === cutTip || threshold === undefined) return;
			if (transcriptTokens(ctx, true) < 2 * keepRecentTokens()) return void (pendingAgy = undefined);
			const estimate = transcriptTokens(ctx);
			if (pendingAgy === undefined && (estimate <= threshold || (cutFloor !== undefined && estimate < cutFloor + CUT_RETRY_GROWTH))) return;
			cutting = true;
			cutTip = tip;
			const attempted = pendingAgy;
			ctx.compact({
				onComplete: (r) => {
					cutting = false;
					cutFloor = r.estimatedTokensAfter !== undefined && r.estimatedTokensAfter > threshold ? r.estimatedTokensAfter : undefined;
				},
				onError: () => {
					cutting = false;
					cutFloor = estimate;
					if (pendingAgy === attempted) pendingAgy = undefined; // also a failure before the hook ("Nothing to compact")
				},
			});
		});

		if (ctx) {
			cwd = ctx.cwd || cwd;
			uiCtx = ctx;
			registry = (ctx as any).modelRegistry;
			for (const { ag } of live.values()) ag.bind(registry);
			setStatus = ctx.hasUI ? (t) => ctx.ui.setStatus("antigravity", t) : undefined;
			void offerTool(ctx);
			scheduleRefresh(ctx);
		}
	};

	/**
	 * Once after pi starts, in the background: each account whose cached list is older than
	 * MODELS_FRESH_MS (or that was never listed) is listed again, one at a time, and its provider
	 * gets the models if they changed. Never a sign-in: no link is taken (a link fails the listing)
	 * and a Google account gets SSH_CONNECTION, so agy says it has no sign-in instead of opening a
	 * browser. No sign-in keeps the cached models and marks the account (the status says to sign
	 * in); any other failure changes nothing. An API-key account without its key is left out.
	 */
	let refreshTimer: ReturnType<typeof setTimeout> | undefined;
	let refreshed = false;
	let stopped = false;
	let probeKill: (() => void) | undefined;
	const scheduleRefresh = (ctx: ExtensionContext) => {
		if (refreshed || PROBE.off) return;
		refreshed = true;
		// a random part (0-5 s) so tabs that start together do not all list at once
		refreshTimer = setTimeout(() => {
			if (stopped) return;
			PROBE.last = refreshModels(ctx).catch(() => {});
		}, PROBE.delayMs + Math.random() * (PROBE.jitterMs ?? 5000));
		refreshTimer.unref?.();
	};
	const refreshModels = async (ctx: ExtensionContext) => {
		for (const a of accountsNow()) {
			if (stopped || !agyPath) return;
			const ag = live.get(a.name)?.ag;
			if (!ag) continue;
			const c = cachedModels(root, a.name);
			if (c && Date.now() - Math.max(c.at, c.triedAt ?? 0) < MODELS_FRESH_MS) continue;
			const key = await keyOf(ctx, a);
			if (stopped) return;
			if (usesKey(a) && !key) continue;
			let how: ReturnType<typeof launchOf>;
			try {
				how = launchOf(a, key);
			} catch {
				continue; // a folder used in place that is gone, an account with no sign-in of its own
			}
			// checked and claimed under a lock: of the tabs that start together, one lists
			if (!claimListing(root, a.name, MODELS_FRESH_MS)) continue;
			const env = usesKey(a) ? how.env : { ...how.env, SSH_CONNECTION: how.env.SSH_CONNECTION || "127.0.0.1 0 127.0.0.1 0" };
			let s: AgySession | undefined;
			try {
				// its process group is ended with pi's (the exit listener below), even while it opens
				const spawnImpl = ((cmd: string, args: string[], opts: any) => {
					const child = spawn(cmd, args, opts);
					probeKill = () => signalGroup(child.pid, "SIGTERM");
					return child;
				}) as typeof spawn;
				if (stopped) return;
				s = await AgySession.open({ agyPath, cwd, ...how, env, spawnImpl });
				const r = { models: s.models, thinking: s.thinkingLevels, version: s.agentVersion };
				if (stopped) return;
				version = r.version || version;
				if (r.version) noteAgySeen(root, agyPath!, r.version);
				// setModels tells onModels (noteModels: the list, its count, no longer signed out)
				await (live.get(a.name)?.ag ?? ag).setModels(r.models, r.thinking);
			} catch (e) {
				if (e instanceof SignInRequired) noteModelList(root, a.name, (x) => ({ ...x, signedOut: true }));
			} finally {
				await s?.close().catch(() => {});
				probeKill = undefined;
			}
		}
	};

	/**
	 * The accounts the tool may use now: every Google or Agent Platform account (whether agy has a
	 * sign-in is agy's to say: a stat cannot see the keychain), and an API-key account with its key.
	 */
	const signedIn = async (ctx: ExtensionContext) => {
		const out: Account[] = [];
		const all = accountsNow();
		for (const a of all) if (usesKey(a) ? !!(await keyOf(ctx, a)) : !riderReason(root, a, all)) out.push(a);
		return out;
	};

	const offerTool = async (ctx: ExtensionContext) => {
		if (toolOn || !agyPath || isSubagentChild() || loadedTools(pi as any, [DELEGATE_TOOL]).size) return;
		const accounts = await signedIn(ctx);
		if (!accounts.length || toolOn) return;
		toolOn = true;
		pi.registerTool({
			name: DELEGATE_TOOL,
			label: "Antigravity",
			description: DELEGATE_DESCRIPTION,
			promptSnippet: "Hand a self-contained task to Google Antigravity and get its answer",
			parameters: Type.Object({
				task: Type.String({ description: "The whole task: Antigravity sees nothing of this conversation" }),
				account: Type.Optional(Type.String({ description: `An Antigravity account (default: "${defaultNameOf(root)}", or the first signed in). Signed in when this tab started: ${accounts.map((a) => a.name).join(", ")}` })),
				model: Type.Optional(Type.String({ description: "An Antigravity model id (as in /model, without the provider); its default if omitted" })),
			}),
			async execute(_id: string, p: { task: string; account?: string; model?: string }, signal: AbortSignal | undefined, onUpdate: any, c: ExtensionContext) {
				if (isSubagentChild()) throw new Error("The antigravity tool is not available in subagent child sessions");
				const now = await signedIn(c);
				const def = defaultNameOf(root);
				const a = p.account ? now.find((x) => x.name === p.account) : (now.find((x) => x.name === def) ?? now[0]);
				const named = p.account ? accountNow(p.account) : undefined;
				const rider = !a && named ? riderReason(root, named) : undefined;
				if (rider) throw new Error(rider);
				if (!a) throw new Error(p.account ? `No signed-in Antigravity account "${p.account}": signed in are ${now.map((x) => x.name).join(", ") || "none"}` : "No Antigravity account is signed in: /antigravity login");
				const key = await keyOf(c, a);
				const text = await delegate({
					task: p.task,
					model: p.model,
					signal,
					progress: (t) => onUpdate?.({ content: [{ type: "text", text: t }], details: undefined }),
					approvals: () => ({ cwd: c.cwd || cwd, hasUI: !!c.hasUI, ui: c.hasUI ? (c.ui as any) : undefined, readonly: readonlySession(), mode: approvalsOf(root, a.name) }),
					open: async (onU, answer, opts) => {
						const s = await AgySession.open({ agyPath: agyPath!, cwd: c.cwd || cwd, ...launchOf(a, key, false, { ...opts, session: true }), onUpdate: onU, answer });
						if (s.agentVersion) {
							version = s.agentVersion;
							noteAgySeen(root, agyPath!, version);
						}
						return s;
					},
				});
				return { content: [{ type: "text" as const, text }], details: undefined };
			},
		} as any);
	};

	/** pi's stored key for an API-key account (pi's credential store), else undefined. */
	const keyOf = async (ctx: ExtensionContext, a: Account): Promise<string | undefined> => {
		if (!usesKey(a)) return undefined;
		try {
			const r = await (ctx as any).modelRegistry?.getProviderAuth?.(providerIdOf(a.name));
			return typeof r?.auth?.apiKey === "string" && r.auth.apiKey ? r.auth.apiKey : undefined;
		} catch {
			return undefined;
		}
	};

	/** The account named, or with no name the default one (accounts.json's defaultAccount), as accounts.json has it now. */
	const accountOf = (name: string | undefined) => {
		const list = accountsNow();
		const n = name || defaultNameOf(root, list);
		return list.find((a) => a.name === n);
	};
	const fail = (ctx: ExtensionContext, m: string) => ctx.ui.notify(m, "error");

	/** A throwaway session's models into the account's provider; the line to show. Throws agy's error, explained. */
	const listModels = async (ctx: ExtensionContext, a: Account, signIn?: { showLink: (url: string) => void; timeoutMs: number }) => {
		const key = await keyOf(ctx, a);
		if (usesKey(a) && !key) throw new Error(notSignedIn(a));
		try {
			const r = await probeModels({ agyPath, cwd, ...launchOf(a, key), ...(signIn ? { signIn } : {}) });
			version = r.version || version;
			noteAgySeen(root, agyPath!, version);
			noteModels(root, a.name, r.models, r.thinking, modelList(r.models, r.thinking).length - 1);
			const ag = live.get(a.name)?.ag;
			if (ag) await ag.setModels(r.models, r.thinking);
			return `${r.models.length} model${r.models.length === 1 ? "" : "s"} of the Antigravity account "${a.name}" ${ag ? "in /model" : "in /model after pi's next start or /reload"} (provider ${providerIdOf(a.name)})`;
		} catch (e) {
			throw new Error(explainError((e as Error).message, a));
		}
	};

	/** One line per account: provider, method, signed in or what to run, models. */
	const statusLines = async (ctx: ExtensionContext) => {
		if (!version) {
			version = await (async () => agyVersion({ agyPath, cwd, ...launchOf(accountOf("default")!, undefined) }))().catch(() => "");
			noteAgySeen(root, agyPath!, version);
		}
		const set = storedAgyPath(root);
		const lines = [`Antigravity CLI: ${agyPath} (${version || "version unknown"})${set === agyPath ? ", set by /antigravity path" : ""}`];
		if (set && set !== agyPath) lines.push(`  The path set by /antigravity path is not an executable file, so agy is taken from PATH: ${set}`);
		lines.push(`Accounts (${root}):`);
		const list = accountsNow();
		const def = defaultNameOf(root, list);
		for (const a of list) {
			const ag = live.get(a.name)?.ag;
			let state: string;
			if (usesKey(a)) state = (await keyOf(ctx, a)) ? "API key saved in pi" : `no API key: run ${signInCommand(a)}`;
			else if (a.method === "agent-platform") state = `Application Default Credentials (${a.gcpProject}, ${a.gcpLocation})`;
			else {
				// a hint only: agy is asked whenever the account is used, and says when it has no sign-in
				const hint = signInHint(root, a);
				const rider = riderReason(root, a, list);
				state = rider
					? `no sign-in of its own (it would run as ${list.find((x) => x.keyring)?.name ?? "the keychain"}'s): ${signInCommand(a)}`
					: cachedModels(root, a.name)?.signedOut
						? `sign in: ${signInCommand(a)}`
						: hint === "file"
							? "signed in (in its profile)"
							: hint === "keychain"
								? "signed in (system keychain, not checked)"
								: `sign-in unknown until agy is used (${signInCommand(a)} to sign in)`;
			}
			const n = (ag?.models.length ?? 1) - 1;
			const label = a.label && a.label !== a.name ? ` (${a.label})` : "";
			const where = a.dir ? ` · folder ${a.dir}` : "";
			const models = !ag ? "provider after pi's next start or /reload" : n > 0 ? `${n} models` : "models not listed yet";
			lines.push(`- ${a.name}${label} → ${providerIdOf(a.name)} · ${methodLabel(a.method)}${a.method === "oauth-business" ? ` (${a.gcpProject}, ${a.gcpLocation})` : ""}${where} · ${state} · ${models}${list.length > 1 && a.name === def ? " · the default account" : ""}`);
		}
		return lines.join("\n");
	};

	const status = async (ctx: ExtensionContext) => ctx.ui.notify(await statusLines(ctx), "info");

	const login = async (ctx: ExtensionContext, name?: string) => {
		const a = accountOf(name);
		if (!a) return fail(ctx, `No Antigravity account "${name}": /antigravity add ${name}`);
		if (usesKey(a)) return ctx.ui.notify(`Run /login ${providerIdOf(a.name)}: pi asks for the ${methodLabel(a.method)} (hidden as you type) and keeps it in its credential store. Then /antigravity models ${a.name}.`, "info");
		if (a.method === "agent-platform") {
			try {
				return ctx.ui.notify(await listModels(ctx, a), "info");
			} catch (e) {
				return fail(ctx, (e as Error).message);
			}
		}
		if (!ctx.hasUI) return ctx.ui.notify(`Signing in needs the interactive pi: run ${signInCommand(a)} in a pi tab`, "warning");
		const show = (url: string) => ctx.ui.notify(`Open this link and sign in with Google${a.name === "default" ? "" : ` (account "${a.name}")`}:\n${url}`, "info");
		if (a.method === "oauth-business") {
			// agy's own browser sign-in, which returns to agy on this Mac (t3code: ACP authenticate)
			try {
				const line = await listModels(ctx, a, { showLink: show, timeoutMs: 5 * 60_000 });
				ctx.ui.notify(`Signed in to Antigravity (account "${a.name}")`, "info");
				return ctx.ui.notify(line, "info");
			} catch (e) {
				return fail(ctx, (e as Error).message);
			}
		}
		let how: ReturnType<typeof launchOf>;
		try {
			how = launchOf(a, undefined, true);
		} catch (e) {
			return fail(ctx, (e as Error).message); // a folder used in place that is gone
		}
		const r = await agyLogin({
			agyPath,
			cwd,
			args: how.args,
			env: how.env,
			makeRunDir: how.makeRunDir,
			showLink: (url) => show(`${url}\nThen paste the code the Antigravity page shows.`),
			askCode: () => ctx.ui.input("Antigravity sign-in code", "paste the code from the page"),
		});
		if (!r.ok) return ctx.ui.notify(r.error, r.error === "Sign-in cancelled" ? "info" : "error");
		ctx.ui.notify(`Signed in to Antigravity (account "${a.name}")`, "info");
		// stored where its sessions read: the keychain account in the keychain, any other in its profile (launchOf)
		await offerTool(ctx);
		try {
			ctx.ui.notify(await listModels(ctx, accountNow(a.name) ?? a), "info");
		} catch (e) {
			ctx.ui.notify(`Signed in, but the models could not be listed: ${(e as Error).message}`, "warning");
		}
	};

	const logout = async (ctx: ExtensionContext, name?: string) => {
		const a = accountOf(name);
		if (!a) return fail(ctx, `No Antigravity account "${name}"`);
		// a Google account with no sign-in of its own has nothing to sign out: agy would sign the
		// keychain account out instead
		if (riderReason(root, a)) {
			const h = accountsNow().find((x) => x.keyring);
			return ctx.ui.notify(`The Antigravity account "${a.name}" has no sign-in of its own: nothing to sign out${h ? ` (the macOS keychain's sign-in is ${h.name}'s: /antigravity logout ${h.name})` : ""}`, "info");
		}
		await live.get(a.name)?.ag.closeAll();
		if (usesKey(a)) return ctx.ui.notify(`Run /logout and pick ${providerIdOf(a.name)}: pi removes the stored key. The account and its history stay.`, "info");
		if (!usesKeyOrBrowser(a)) return ctx.ui.notify(`The account "${a.name}" uses Application Default Credentials: nothing is saved to sign out of (gcloud auth application-default revoke)`, "info");
		try {
			await agyLogout({ agyPath, cwd, ...launchOf(a, undefined) });
			ctx.ui.notify(`Signed out of Antigravity (account "${a.name}"${a.keyring ? ", its sign-in in the system keychain, which agy outside Deckhand uses too" : ""}); its history is kept`, "info");
		} catch (e) {
			fail(ctx, explainError((e as Error).message, a));
		}
	};
	const usesKeyOrBrowser = (a: Account) => usesKey(a) || a.method === "oauth-personal" || a.method === "oauth-business";

	const remove = async (ctx: ExtensionContext, name?: string, flag?: string) => {
		const force = flag === "--force", yes = force || flag === "--yes";
		const a = name ? accountOf(name) : undefined;
		if (!name || !a) return fail(ctx, `No Antigravity account "${name ?? ""}": /antigravity remove <name>`);
		if (a.name === "default") return fail(ctx, `The default account stays: /antigravity logout signs it out, /antigravity add default changes its sign-in method`);
		const p = profileOf(root, a);
		// a folder used in place is the user's own: only the entry goes (no sign-out, nothing deleted)
		const what = p.inPlace ? (a.keyring ? `its folder ${p.geminiHome} stays, but its macOS keychain sign-in is signed out, for agy outside Deckhand too` : `its folder ${p.geminiHome} stays as it is, with its sign-in`) : `its profile with its saved sign-in and history (${p.geminiHome})`;
		// the keychain account's sign-in is not in its folder: signed out of the keychain first, so
		// the account that holds the keychain next does not inherit it
		const kc = a.keyring && !p.inPlace ? " Its sign-in in the macOS keychain is signed out first." : a.keyring && !ctx.hasUI ? " Its macOS keychain sign-in is signed out first, for agy outside Deckhand too." : "";
		if (!ctx.hasUI && !yes) return ctx.ui.notify(`${p.inPlace ? `Removing the Antigravity account "${a.name}" removes it from Deckhand (its folder ${p.geminiHome} stays).` : `Removing the Antigravity account "${a.name}" deletes its profile and history.`}${kc} Run /antigravity remove ${a.name} --yes`, "warning");
		if (ctx.hasUI && !yes && !(await ctx.ui.confirm(`Remove the Antigravity account "${a.name}"?`, `Its provider ${providerIdOf(a.name)} goes, and ${what}.${kc}`))) return;
		let keychain = "";
		if (a.keyring) {
			await live.get(a.name)?.ag.closeAll();
			try {
				await agyLogout({ agyPath, cwd, ...launchOf(a, undefined) });
				keychain = "; signed out of the macOS keychain";
			} catch (e) {
				// kept: removed, its keychain sign-in would pass to the next keychain account
				const err = (e as Error).message;
				const next = keychainHolder(root, accountsNow().filter((x) => x.name !== a.name))?.name;
				const heir = next ? `${next} would then use that keychain sign-in` : "agy outside Deckhand keeps using that keychain sign-in";
				if (!force) return fail(ctx, `The Antigravity account "${a.name}" is kept: agy could not sign its macOS keychain sign-in out (${err}). Try again, or /antigravity remove ${a.name} --force to remove it anyway: ${heir}`);
				keychain = `; its sign-in stays in the macOS keychain (agy's sign-out failed: ${err}): ${next ? `${next} now uses it, and so does agy outside Deckhand` : "agy outside Deckhand still uses it"}`;
			}
		}
		try {
			await updateAccounts(root, (accounts, rest) => ({
				accounts: accounts.filter((x) => x.name !== a.name),
				...(rest.defaultAccount === a.name ? { defaultAccount: null } : {}),
				...(a.source === "found" && a.dir && !rest.removedDirs.includes(a.dir) ? { removedDirs: [...rest.removedDirs, a.dir] } : {}),
			}));
		} catch (e) {
			return fail(ctx, (e as Error).message);
		}
		await live.get(a.name)?.ag.closeAll({ permanent: true });
		if (!p.inPlace) {
			if (!usesKey(a) && !a.keyring && hasSavedLogin(p)) await agyLogout({ agyPath, cwd, ...launchOf(a, undefined) }).catch(() => {});
			fs.rmSync(p.geminiHome, { recursive: true, force: true });
		}
		if (live.delete(a.name)) pi.unregisterProvider(providerIdOf(a.name));
		ctx.ui.notify(`Removed the Antigravity account "${a.name}"${keychain}${p.inPlace ? `; its folder ${p.geminiHome} is kept` : ""}${usesKey(a) ? `; its key is still in pi's store: /logout and pick ${providerIdOf(a.name)}` : ""}`, "info");
	};

	const add = async (ctx: ExtensionContext, name?: string, methodArg?: string) => {
		if (!name && ctx.hasUI) name = (await ctx.ui.input("New Antigravity account: a short name (work, personal…)", "work"))?.trim();
		if (!name) return fail(ctx, "Name the account: /antigravity add <name> [oauth-personal|oauth-business|gemini-api-key|agent-platform]");
		if (!validName(name)) return fail(ctx, `"${name}" cannot name an account: lower-case letters, digits and -, up to 32`);
		const existing = accountNow(name);
		if (name !== "default" && (existing || live.has(name))) return fail(ctx, `The account "${name}" exists: /antigravity remove ${name} first`);
		let method: Method | undefined = isMethod(methodArg) ? methodArg : undefined;
		if (methodArg && !method) return fail(ctx, `Unknown sign-in method "${methodArg}": ${METHODS.map((m) => m.id).join(", ")}`);
		if (!method && ctx.hasUI) {
			const pick = await ctx.ui.select(`Sign-in method for "${name}"`, METHODS.map((m) => m.label));
			method = METHODS.find((m) => m.label === pick)?.id;
		}
		method ??= "oauth-personal";
		// `default` again: its method changes; its folder, label and the rest stay
		const { gcpProject: _p, gcpLocation: _l, keyring: _k, ...kept } = existing ?? ({} as Partial<Account>);
		const a: Account = { ...kept, name, method };
		if (method !== "oauth-personal") delete a.storage; // only a Google account has a storage
		if (method === "oauth-business" || method === "agent-platform") {
			const optional = method === "agent-platform" ? " (empty: use an API key)" : "";
			const project = ctx.hasUI ? (await ctx.ui.input(`GCP project${optional}`, ""))?.trim() : undefined;
			const location = project && ctx.hasUI ? (await ctx.ui.input("GCP location", "global"))?.trim() : undefined;
			if (method === "oauth-business" && !(project && location)) return fail(ctx, "Gemini Enterprise needs a GCP project and location");
			if (project && location) Object.assign(a, { gcpProject: project, gcpLocation: location });
		}
		try {
			await updateAccounts(root, (accounts) => ({ accounts: accounts.some((x) => x.name === a.name) ? accounts.map((x) => (x.name === a.name ? a : x)) : [...accounts, a] }));
		} catch (e) {
			return fail(ctx, (e as Error).message);
		}
		register(accountNow(a.name) ?? a);
		ctx.ui.notify(`Added the Antigravity account "${a.name}" (${methodLabel(a.method)}): its models will be under provider ${providerIdOf(a.name)}. Next: ${signInCommand(a)}`, "info");
		// a name removed and added again: pi's store may still hold the old account's key
		if (usesKey(a) && (await keyOf(ctx, a)))
			ctx.ui.notify(`pi still has an API key for ${providerIdOf(a.name)} (from before): it will be used. To enter another, /logout and pick ${providerIdOf(a.name)}, then /login ${providerIdOf(a.name)}`, "warning");
	};

	const models = async (ctx: ExtensionContext, name?: string) => {
		const a = accountOf(name);
		if (!a) return fail(ctx, `No Antigravity account "${name}"`);
		try {
			ctx.ui.notify(await listModels(ctx, a), "info");
		} catch (e) {
			fail(ctx, (e as Error).message);
		}
	};

	/** Sets agy's path (absolute, executable), or clears it (PATH's agy again); every account's provider follows. */
	const setPath = async (ctx: ExtensionContext, given: string) => {
		const p = given.trim();
		if (p && !usableAgyPath(p)) return fail(ctx, `Not an absolute path to an executable file: ${p}`);
		if (!active) {
			if (!p) return ctx.ui.notify(NOT_FOUND, "warning");
			await updateAccounts(root, () => ({ agyPath: p }));
			agyPath = p;
			activate(ctx);
			return ctx.ui.notify(`Antigravity now runs ${p}: its models are in /model; /antigravity shows the accounts and signs them in`, "info");
		}
		const next = p || findAgy(process.env); // env-read-ok: PATH only (findAgy)
		await updateAccounts(root, () => ({ agyPath: p || null }));
		if (!next) return ctx.ui.notify("Cleared agy's path. There is no agy on your PATH, so Antigravity is off from pi's next start (/antigravity path sets it again)", "warning");
		await Promise.all([...live.values()].map(({ ag }) => ag.closeAll({ permanent: true })));
		agyPath = next;
		version = "";
		for (const { account } of [...live.values()]) register(accountNow(account.name) ?? account);
		ctx.ui.notify(p ? `Antigravity now runs ${p}` : `Cleared agy's path: Antigravity runs ${next} from your PATH`, "info");
	};

	/** `/antigravity approvals [allow|ask] [name]`: shows each account's mode, or sets one (accounts.json; the next request reads it). */
	const approvals = async (ctx: ExtensionContext, x?: string, y?: string) => {
		const mode: ApprovalMode | undefined = isApprovalMode(x) ? x : undefined;
		const name = mode ? y : x;
		if (!mode && x && !live.has(x)) return fail(ctx, `/antigravity approvals ${APPROVAL_MODES.join("|")} [account]: "${x}" is neither a mode nor an account`);
		if (!mode) {
			const lines = [...live.values()].filter(({ account }) => !name || account.name === name).map(({ account }) => `- ${account.name}: ${approvalsOf(root, account.name)}`);
			return ctx.ui.notify(
				`Antigravity approvals (allow: agy's actions run unless your guardrails rules, a read-only session or a credential file say otherwise; ask: every action is confirmed first):\n${lines.join("\n")}\nSet with /antigravity approvals ${APPROVAL_MODES.join("|")} [account]`,
				"info",
			);
		}
		const a = accountOf(name);
		if (!a) return fail(ctx, `No Antigravity account "${name}"`);
		try {
			await updateAccounts(root, (accounts) => {
				const next: Account = { ...(accounts.find((x) => x.name === a.name) ?? a), approvals: mode === "ask" ? "ask" : undefined };
				return { accounts: accounts.some((x) => x.name === a.name) ? accounts.map((x) => (x.name === a.name ? next : x)) : [...accounts, next] };
			});
		} catch (e) {
			return fail(ctx, (e as Error).message);
		}
		live.get(a.name)!.account.approvals = mode === "ask" ? "ask" : undefined;
		ctx.ui.notify(
			mode === "ask"
				? `Antigravity (account "${a.name}"): every action agy asks to take is confirmed first; without a UI it is refused`
				: `Antigravity (account "${a.name}"): agy's actions run unless your guardrails rules, a read-only session or a credential file say otherwise`,
			"info",
		);
	};

	const menu = async (ctx: ExtensionContext) => {
		const actions = ["Add an account…", "Sign in…", "Sign out…", "Remove an account…", "List models again…", "Set agy's path…", "Close"];
		const pick = await ctx.ui.select("Antigravity", actions);
		if (!pick || pick === "Close") return;
		if (pick === actions[0]) return add(ctx);
		if (pick === actions[5]) {
			const p = await ctx.ui.input("agy's full path (empty: the agy on your PATH)", agyPath ?? "");
			return p === undefined ? undefined : setPath(ctx, p);
		}
		const names = accountsNow().map((a) => a.name).filter((n) => pick !== actions[3] || n !== "default");
		if (!names.length) return;
		const name = names.length === 1 ? names[0] : await ctx.ui.select("Which account?", names);
		if (!name) return;
		if (pick === actions[1]) return login(ctx, name);
		if (pick === actions[2]) return logout(ctx, name);
		if (pick === actions[3]) return remove(ctx, name);
		return models(ctx, name);
	};

	pi.registerCommand("antigravity", {
		description: "Google Antigravity: status and accounts (add, login, logout, remove, models, approvals), compact context, agy's path",
		getArgumentCompletions: (prefix: string) => SUBCOMMANDS.filter((s) => s.startsWith(prefix)).map((s) => ({ value: s, label: s })),
		handler: async (args: string, ctx: ExtensionContext) => {
			const [sub, name, method] = (args ?? "").trim().split(/\s+/).filter(Boolean);
			if (!active && sub !== "path") {
				ctx.ui.notify(NOT_FOUND, "warning");
				if (sub !== undefined || !ctx.hasUI) return;
				if ((await ctx.ui.select("Antigravity", ["Set agy's path…", "Close"])) !== "Set agy's path…") return;
				const p = await ctx.ui.input("agy's full path", "/usr/local/bin/agy");
				return p?.trim() ? setPath(ctx, p) : undefined;
			}
			switch (sub) {
				case "path":
					return setPath(ctx, (args ?? "").trim().slice("path".length));
				case undefined:
					await status(ctx);
					if (ctx.hasUI) await menu(ctx);
					return;
				case "status":
					return status(ctx);
				case "add":
					return add(ctx, name, method);
				case "login":
					return login(ctx, name);
				case "logout":
					return logout(ctx, name);
				case "remove":
					return remove(ctx, name, method);
				case "models":
					return models(ctx, name);
				case "approvals":
					return approvals(ctx, name, method);
				case "compact": {
					const ag = activeProvider(ctx);
					if (!ag) return ctx.ui.notify("Select an Antigravity model before compacting", "warning");
					const { r } = await compactActive(ag, ctx, ctx.signal);
					if (r.status === "compacted") pendingAgy = ctx.sessionManager.getLeafId?.() ?? ""; // pi's transcript follows at the next run's end
					if (!stopped && r.status === "compacted") {
						try {
							pi.events?.emit(AGY_COMPACTED_EVENT, { sessionId: ctx.sessionManager.getSessionId?.() ?? "default", deferred: false });
						} catch {}
					}
					return ctx.ui.notify(compactionNotice(r), r.status === "compacted" || r.status === "cancelled" ? "info" : "warning");
				}
				default:
					return fail(ctx, `Unknown: /antigravity ${sub}. Try /antigravity ${SUBCOMMANDS.join("|")} [name]`);
			}
		},
	} as any);

	activate();
}

// The Antigravity extension (extensions/antigravity, lib/acp.ts, lib/agy.ts, lib/agy-accounts.ts,
// lib/agy-ledger.ts, lib/agy-login.ts, lib/antigravity.ts) against test/fake-agy.mjs.
// Never starts a real agy, pi or model.
import { assertTempData } from "./temp-home.ts"; // first: HOME and XDG_DATA_HOME in a temp folder
import "./typebox-stub.ts"; // before the extension: typebox comes with pi
import assert from "node:assert/strict";
import { type ChildProcess, spawn, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";
import {
	chmodSync,
	existsSync,
	lstatSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	readlinkSync,
	rmSync,
	statSync,
	symlinkSync,
	utimesSync,
	writeFileSync,
} from "node:fs";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { after, test, type TestContext } from "node:test";
import {
	AcpConnection,
	agyEnv,
	agyTooOld,
	answerAgentRequest,
	CLIENT_INFO,
	CLOSE_STDIN_WAIT_MS,
	CLOSE_TERM_GRACE_MS,
	findAgy,
	initializeParams,
	NOT_FOUND,
	parseAgyVersion,
	RESOURCE_NOT_FOUND,
	scrubbedEnv,
	SignInRequired,
	signInLink,
} from "../lib/acp.ts";
import { AgySession, modelsOf, probeModels, SIGN_IN_HINT } from "../lib/agy.ts";
import {
	agyEnvFor,
	cachedModels,
	claimListing,
	dataRoot,
	DECKHAND_NOTOOLS_AGENT_NAME,
	hasSavedLogin,
	linkUserConfig,
	loadAccounts,
	noteAgySeen,
	noteModels,
	noteModelThinking,
	PLANS_URL,
	profileOf,
	riderReason,
	secretEnvName,
	seenAgyVersion,
	supportsAutoCompactOverride,
	supportsNoToolsFlags,
	sweepRunDirs,
	updateAccounts,
} from "../lib/agy-accounts.ts";
import { fileLedger } from "../lib/agy-ledger.ts";
import { agyLogin, CODE_REDIRECT_URI, linkInLine, loginAnswer, parseSignInLink } from "../lib/agy-login.ts";
import { boundSummaryPrompt, compactionNotice, createAntigravity, DEFAULT_IDLE_TIMEOUT_MS, modelList, planTurn, RETRY_NOTE, thinkingLevelMapOf } from "../lib/antigravity.ts";
import { adoptEnv, forgetDeckhandEnv } from "../lib/protocol.ts";
import { piRules } from "./pi-rules.ts";
import {
	assertStreamContract,
	createTempRoot,
	createWitnesses,
	drive,
	FAKE_AGY,
	nextClock,
	pidAlive,
	readJsonl,
	textOf as textOfMsg,
	thinkingOf,
	toolCallsOf,
	toolResultMsg,
	until,
	userMsg as user,
	waitUntil,
	withEnv,
} from "./test-harness.ts";

const { root: TMP_ROOT, dir: makeDir } = createTempRoot("deckhand-agy-test-");
const ROOT = path.join(path.dirname(new URL(import.meta.url).pathname), "..");
const AGY_BIN = makeDir("agy-bin-");
const AGY = path.join(AGY_BIN, "agy");
symlinkSync(FAKE_AGY, AGY);
const PATH_WITH_AGY = [AGY_BIN, process.env.PATH ?? ""].join(path.delimiter);
const HANG_MS = 30_000;
const LINK = "https://accounts.google.com/o/oauth2/auth?client_id=fake&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&state=s123";
const SYS = { role: "system", content: "You are pi.", toolsAdded: [{ name: "bash", description: "run", parameters: {} }] };
const MODEL = { id: "default", provider: "antigravity", api: "antigravity-acp" };
const COMPACT_PROMPT = [{ type: "text", text: "/compact" }];
const SUMMARY_REQUEST = [
	{ role: "system", content: "You are a context summarization assistant. Your task is..." },
	user("<conversation>\n[User]: fix the build\n</conversation>\n\nSummarize."),
];
const ZERO_USAGE = { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, totalTokens: 0, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } };
const QUICK_CLOSE = { cancelWaitMs: 200, closeTimes: { stdinWaitMs: 150, termGraceMs: 250 } };

let n = 0;
function fake(extra: Record<string, string> = {}) {
	const log = path.join(TMP_ROOT, `log-${n++}.jsonl`);
	const env = { ...agyEnv(), FAKE_AGY_LOG: log, ...extra };
	const read = () => readJsonl(log);
	return { env, log, read, cwd: TMP_ROOT };
}
const profArg = (m: any): string | undefined => (m?.argv?.includes("--gemini-dir") ? m.argv[m.argv.indexOf("--gemini-dir") + 1] : undefined);
const methods = (msgs: any[]) => msgs.filter((m) => m.method).map((m) => m.method);
const compactPrompts = (f: ReturnType<typeof fake>) => f.read().filter((m) => m.method === "session/prompt" && m.params.prompt[0]?.text === "/compact");
const readJson = (p: string) => JSON.parse(readFileSync(p, "utf8"));
const ledgerFileFor = (dir: string, id: string) => path.join(dir, `${createHash("sha256").update(id).digest("hex").slice(0, 32)}.json`);

// Extension & provider harnesses (shared across all extension tests)
const loaded: any[] = [];
after(async () => {
	for (const pi of loaded) await pi.fire("session_shutdown");
	assertTempData();
});
async function loadExtension(getSettings?: () => unknown) {
	assertTempData();
	const pi = piRules();
	loaded.push(pi);
	const mod = await import(`../extensions/antigravity/index.ts?${Math.random()}`);
	await pi.load(path.join(ROOT, "extensions/antigravity"), (api) => mod.default(getSettings ? { ...api, getSettings } : api));
	return pi;
}
function accountsEnv(extra: Record<string, string | undefined> = {}) {
	const home = makeDir("home-");
	mkdirSync(path.join(home, ".gemini", "config", "skills", "my-skill"), { recursive: true });
	writeFileSync(path.join(home, ".gemini", "AGENTS.md"), "# my rules\n");
	const env = { HOME: home, XDG_DATA_HOME: path.join(home, ".local", "share"), PATH: PATH_WITH_AGY, ...extra };
	const root = dataRoot(env);
	assert.ok(root.startsWith(home + path.sep), "never the real data dir");
	return { home, root, env };
}
function signedInAccountsEnv(extra: Record<string, string> = {}) {
	const a = accountsEnv(extra);
	const acp = path.join(a.root, "profiles", "default", "antigravity-acp");
	mkdirSync(acp, { recursive: true });
	writeFileSync(path.join(acp, "acp_token.json"), "{}");
	return a;
}
const prov = (pi: any, id: string) => [...pi.extensions[0].providers].reverse().find((p: any) => p.id === id);
function cmdCtx(pi: any, answers: { input?: string[]; select?: string[] } = {}, keys: Record<string, string> = {}) {
	const notes: string[] = [];
	const ctx = {
		...pi.ctx,
		hasUI: true,
		ui: {
			...pi.ctx.ui,
			notify: (m: string) => void notes.push(m),
			input: async () => answers.input?.shift(),
			select: async () => answers.select?.shift(),
			confirm: async () => true,
			setStatus: () => {},
		},
		modelRegistry: { refresh: async () => {}, getProviderAuth: async (id: string) => (keys[id] ? { auth: { apiKey: keys[id] } } : undefined) },
	};
	return { ctx, notes };
}
const run = (pi: any, name: string, args: string, ctx: any) => pi.extensions[0].commands.get(name).handler(args, ctx);
function extensionConversation(pi: any) {
	const { ctx, notes } = cmdCtx(pi);
	const branch: any[] = [];
	const messages: any[] = [SYS];
	ctx.model = MODEL;
	ctx.sessionManager = { getBranch: () => branch, getSessionId: () => "pi-1" };
	const turn = async (text: string, signal?: AbortSignal) => {
		const u = user(text);
		messages.push(u);
		branch.push({ type: "message", id: `u-${branch.length}`, message: u });
		const { events, msg } = await drive(prov(pi, "antigravity").streamSimple(ctx.model, { messages: [...messages] }, { sessionId: "pi-1", signal }));
		assertStreamContract(events, msg, { allowToolCalls: false });
		messages.push(msg);
		branch.push({ type: "message", id: `a-${branch.length}`, message: msg });
		return msg;
	};
	return { ctx, notes, branch, turn };
}
function settledConversation(pi: any) {
	const c = extensionConversation(pi);
	pi.ctx.sessionManager = c.ctx.sessionManager;
	const calls: any[] = [];
	const older: any[] = [];
	Object.assign(c.ctx, { model: { ...MODEL, contextWindow: 1_000_000 }, mode: "tui", compact: (o: any) => void calls.push(o), hasPendingMessages: () => false });
	Object.assign(c.ctx.sessionManager, {
		getLeafId: () => c.branch.at(-1)?.id,
		buildSessionProjection: () => ({ messages: [...older, ...c.branch.filter((e) => e.type === "message").map((e) => e.message)] }),
	});
	const handler = (name: string) => pi.extensions[0].handlers.get(name)[0];
	const settled = (aborted = false) => handler("agent_settled")({ type: "agent_settled", aborted }, c.ctx);
	return { ...c, calls, older, settled, handler };
}
function rig(extra: Record<string, string> = {}, opts: any = {}) {
	const f = fake(extra);
	const statuses: (string | undefined)[] = [];
	const ag = createAntigravity({ agyPath: FAKE_AGY, cwd: () => f.cwd, env: f.env, status: (t) => statuses.push(t), ...opts });
	const messages: any[] = [SYS];
	const turn = async (text: string, o: any = {}, model: any = MODEL) => {
		messages.push(user(text, o.images ?? []));
		const r = await drive(ag.provider.streamSimple(model, { messages: [...messages] }, { sessionId: o.sessionId ?? "pi-1", ...o.options }));
		assertStreamContract(r.events, r.msg, { allowToolCalls: false });
		if (o.keep !== false) messages.push(r.msg);
		return r;
	};
	const prompts = () => f.read().filter((m) => m.method === "session/prompt").map((m) => m.params.prompt);
	return { f, ag, messages, turn, prompts, statuses };
}
const summaryOf = (r: ReturnType<typeof rig>, o: any = {}, messages: any[] = SUMMARY_REQUEST, model: any = MODEL) =>
	drive(r.ag.provider.streamSimple(model, { messages }, { sessionId: "x", ...o }));
const settlesWithin = (p: Promise<unknown>, ms: number) => {
	let timer: NodeJS.Timeout | undefined;
	return Promise.race([p.then((v) => ({ ok: v }), (e) => ({ err: e as Error })), new Promise<"hung">((res) => (timer = setTimeout(() => res("hung"), ms)))]).finally(() => clearTimeout(timer));
};
const untilGone = (pid: number) => until(() => !pidAlive(pid), HANG_MS);
const killFakes = (f: ReturnType<typeof fake>) => {
	for (const m of f.read().filter((m) => m.argv && m.pid)) {
		try {
			process.kill(m.pid, "SIGKILL");
		} catch {}
	}
};
async function summaryAgy(f: ReturnType<typeof fake>) {
	assert.ok(await until(() => f.read().some((m) => m.event === "summary"), HANG_MS), "agy has pi's summary prompt");
	return f.read().filter((m) => m.argv).at(-1).pid as number;
}
function shutdownFixture(t: TestContext) {
	const children: ChildProcess[] = [];
	const spawnImpl = ((...args: Parameters<typeof spawn>) => {
		const child = spawn(...args);
		children.push(child);
		t.after(async () => {
			if (child.exitCode !== null || child.signalCode !== null) return;
			const exited = once(child, "exit");
			child.kill("SIGKILL");
			await exited;
		});
		return child;
	}) as typeof spawn;
	return { spawnImpl, children };
}
async function checkEscalation(t: TestContext, children: ChildProcess[], times: { stdinWaitMs: number; termGraceMs: number }, close: () => Promise<void>) {
	const kill = t.mock.method(process, "kill");
	t.mock.timers.enable({ apis: ["setTimeout"] });
	const finished = children.map((child) => once(child.stdin!, "finish"));
	const closing = close().then(() => children.map((child) => child.signalCode));
	await Promise.all(finished);
	const advance = async (ms: number, ...expected: string[]) => {
		t.mock.timers.tick(ms);
		await new Promise<void>((resolve) => setImmediate(resolve));
		const sent = kill.mock.calls.filter((c) => c.arguments[1] !== 0);
		assert.equal(sent.length, children.length * expected.length);
		for (const child of children) {
			const group = sent.filter((c) => c.arguments[0] === -child.pid! && c.result);
			assert.deepEqual(group.map((c) => c.arguments[1]), expected);
		}
	};
	await advance(times.stdinWaitMs - 1);
	await advance(1, "SIGTERM");
	await advance(times.termGraceMs - 1, "SIGTERM");
	await advance(1, "SIGTERM", "SIGKILL");
	assert.deepEqual(await closing, children.map(() => "SIGKILL"), "close awaited every child's exit");
}
async function racing<T>(lock: string, livePid: number, f: () => T | Promise<T>): Promise<T> {
	const fsm = (await import("node:fs")).default as any;
	const { rmSync: origRm, renameSync: origRename, writeFileSync: write } = fsm;
	let planted = false;
	const plant = (p: unknown) => {
		if (planted || p !== lock) return;
		planted = true;
		const t = `${lock}.planted`;
		write(t, JSON.stringify({ pid: livePid }));
		origRename(t, lock); // a new live-holder lock replaces the stale lock mid-takeover
	};
	fsm.rmSync = (p: any, ...a: any[]) => (plant(p), origRm(p, ...a));
	fsm.renameSync = (p: any, ...a: any[]) => (plant(p), origRename(p, ...a));
	try {
		return await f();
	} finally {
		fsm.rmSync = origRm;
		fsm.renameSync = origRename;
	}
}

const PROBE = (globalThis as any)[Symbol.for("deckhand.antigravity.probe")];
async function withProbe<T>(f: () => Promise<T>): Promise<T> {
	const was = { ...PROBE };
	Object.assign(PROBE, { off: false, delayMs: 0, jitterMs: 0, last: undefined });
	try {
		return await f();
	} finally {
		Object.assign(PROBE, was);
	}
}
const PI_COMPACTION_JS = (() => {
	let managed: string | undefined;
	try {
		const install = path.join(os.userInfo().homedir, ".pi", "agent", "install");
		managed = path.join(install, "releases", readFileSync(path.join(install, "current-version"), "utf8").trim(), "node_modules", "@earendil-works", "pi-coding-agent");
	} catch {}
	return [process.env.PI_PACKAGE_DIR, managed].map((d) => d && path.join(d, "dist", "core", "compaction", "compaction.js")).find((f) => f && existsSync(f));
})();
const piCompaction: any = PI_COMPACTION_JS ? await import(pathToFileURL(PI_COMPACTION_JS).href) : undefined;
const NO_PI = piCompaction ? false : "pi is not installed (PI_PACKAGE_DIR, or ~/.pi/agent/install)";
const piAnswer = (text: string) => ({ role: "assistant", content: [{ type: "text", text }], api: "antigravity-acp", provider: "antigravity", model: "default", usage: ZERO_USAGE, stopReason: "stop", timestamp: nextClock() });
function piEntries(messages: any[]) {
	let parentId: string | null = null;
	return messages.map((message, i) => {
		const e = { type: "message", id: `pe${i}`, parentId, timestamp: new Date(1_700_000_000_000 + i * 1000).toISOString(), message };
		parentId = e.id;
		return e;
	});
}
const PI_CONVERSATION = () => piEntries([user("fix the build"), piAnswer("Fixed it in src/main.ts."), user("now the tests"), piAnswer("All tests pass now.")]);
function piCompact(ag: ReturnType<typeof createAntigravity>, entries: any[], signal?: AbortSignal) {
	const preparation = piCompaction.prepareCompaction(entries, { enabled: true, reserveTokens: 16_384, keepRecentTokens: 5 });
	assert.ok(preparation?.messagesToSummarize.length);
	return piCompaction.compact(preparation, { ...MODEL, contextWindow: 1_000_000, reasoning: false }, undefined, undefined, undefined, signal, undefined, (m: any, c: any, o: any) => ag.provider.streamSimple(m, c, o));
}

// ============================================================================
// 1. Bounded-exhaustive pure contract explorers (planTurn, fileLedger, keychain
//    holder.json, versions, thinkingLevelMapOf, secretEnvName, link/answer)
// ============================================================================

test("bounded-exhaustive pure contracts: versions, findAgy, initializeParams, answerAgentRequest, sign-in links, thinkingLevelMapOf, secretEnvName & keychain holder.json", () => {
	const W = createWitnesses();

	// 1a. Versions
	for (const [raw, parsed, old] of [
		["agy_acp_server_1.5.12", [1, 5, 12], false],
		["v1.6.0", [1, 6, 0], false],
		["dev", undefined, false],
		["agy_acp_server_1.5.0", [1, 5, 0], true],
		["agy_acp_server_1.1.1", [1, 1, 1], true],
		["1.5.1", [1, 5, 1], false],
		["2.0.0", [2, 0, 0], false],
		[undefined, undefined, false],
	] as const) {
		assert.deepEqual(parseAgyVersion(raw), parsed);
		assert.equal(agyTooOld(raw), old);
	}
	W.hit("versions");

	// 1b. findAgy (never `antigravity`, never relative, honors absolute executable setting)
	const binDir = makeDir("bin-");
	const otherBin = makeDir("bin-other-");
	const mkBin = (d: string, name: string, mode = 0o755) => {
		const p = path.join(d, name);
		writeFileSync(p, "#!/bin/sh\n");
		chmodSync(p, mode);
		return p;
	};
	assert.equal(findAgy({ PATH: binDir }), undefined);
	const fakeIde = mkBin(otherBin, "antigravity");
	assert.equal(findAgy({ PATH: [binDir, otherBin].join(path.delimiter) }), undefined, "never falls back to IDE `antigravity` launcher");
	const fakeAgy = mkBin(otherBin, "agy");
	assert.equal(findAgy({ PATH: [binDir, otherBin].join(path.delimiter) }), fakeAgy);
	mkBin(binDir, "agy", 0o644);
	assert.equal(findAgy({ PATH: [binDir, otherBin].join(path.delimiter) }), fakeAgy, "non-executable skipped");
	assert.equal(findAgy({ PATH: otherBin }, FAKE_AGY), FAKE_AGY);
	assert.equal(findAgy({ PATH: binDir }, fakeIde), fakeIde);
	assert.equal(findAgy({ PATH: binDir }, "relative/agy"), undefined, "relative path refused");
	assert.equal(findAgy({ PATH: otherBin, DECKHAND_AGY_PATH: FAKE_AGY }), fakeAgy, "no env var picks binary");
	assert.deepEqual(Object.keys(agyEnv({ DECKHAND_TOKEN: "t", DECKHAND_SOCKET: "s", PI_DESK_CLI: "/old", HOME: "/h" })), ["HOME"]);
	W.hit("findAgy");

	// 1c. initializeParams & answerAgentRequest
	const init = initializeParams();
	assert.deepEqual(init.clientInfo, CLIENT_INFO);
	assert.deepEqual(init.clientCapabilities, { fs: { readTextFile: false, writeTextFile: false }, terminal: false });
	assert.deepEqual(
		answerAgentRequest("session/request_permission", { toolCall: { toolCallId: "call_1" }, options: [{ optionId: "a", kind: "allow_once" }, { optionId: "r", kind: "reject_once" }] }).result,
		{ outcome: { outcome: "selected", optionId: "r" } },
	);
	assert.deepEqual(answerAgentRequest("session/request_permission", { toolCall: { toolCallId: "c" }, options: [{ optionId: "a", kind: "allow_once" }] }).result, { outcome: { outcome: "cancelled" } });
	assert.deepEqual(answerAgentRequest("session/request_permission", { toolCall: { toolCallId: "interaction_1" }, options: [{ optionId: "x", kind: "reject_once" }] }).result, { outcome: { outcome: "cancelled" } });
	for (const m of ["session/elicitation", "_session/elicitation", "elicitation/create"]) assert.deepEqual(answerAgentRequest(m, {}).result, { action: "decline" });
	for (const m of ["fs/read_text_file", "fs/write_text_file", "terminal/create", "x/y"]) assert.equal(answerAgentRequest(m, {}).error?.code, -32601);
	assert.equal(signInLink("Open the following link to authenticate the ACP server: https://accounts.google.com/x"), "https://accounts.google.com/x");
	assert.equal(signInLink('{"jsonrpc":"2.0"}'), undefined);
	W.hit("init_and_answer");

	// 1d. Sign-in link & answer checks
	const l = parseSignInLink(LINK)!;
	assert.equal(l.redirectUri, CODE_REDIRECT_URI);
	assert.equal(l.state, "s123");
	assert.equal(parseSignInLink(LINK.replace("accounts.google.com", "accounts.google.com.evil.example")), undefined);
	assert.equal(parseSignInLink(LINK.replace("response_type=code", "response_type=token")), undefined);
	assert.equal(parseSignInLink(`${LINK}&state=two`), undefined);
	assert.equal(parseSignInLink(`${LINK} x`), undefined);
	assert.equal(linkInLine(`  ${LINK}  `)?.url, LINK);
	assert.equal(linkInLine(`Open the following link to authenticate the ACP server: ${LINK}`)?.url, LINK);
	assert.equal(linkInLine("Paste the code here:"), undefined);
	assert.equal(loginAnswer(l, " 4/0Ab-cd_ef.gh~ "), "4/0Ab-cd_ef.gh~");
	assert.equal(loginAnswer(l, "code\nmore"), undefined);
	assert.equal(loginAnswer(l, "https://antigravity.google/oauth-callback?state=s123&code=abc"), "https://antigravity.google/oauth-callback?state=s123&code=abc");
	assert.equal(loginAnswer(l, "https://antigravity.google/oauth-callback?state=other&code=abc"), undefined);
	assert.equal(loginAnswer(l, "https://evil.example/oauth-callback?state=s123&code=abc"), undefined);
	W.hit("signin_links");

	// 1e. thinkingLevelMapOf & modelList
	assert.equal(thinkingLevelMapOf([]), undefined);
	assert.equal(thinkingLevelMapOf(["custom-only"]), undefined);
	assert.deepEqual(thinkingLevelMapOf(["low", "medium", "high", "xhigh"]), { off: null, minimal: null, low: "low", medium: "medium", high: "high", xhigh: "xhigh", max: null });
	const mlist = modelList(
		[{ id: "gemini-4-neon", name: "Gemini 4 Neon" }, { id: "gemini-4-hydrogen", name: "Gemini 4 Hydrogen" }],
		["low", "medium", "high", "xhigh"],
		"antigravity",
		"default",
		undefined,
		new Map([["gemini-4-hydrogen", ["low", "high"]]]),
	);
	assert.equal(mlist[0].thinkingLevelMap?.xhigh, "xhigh");
	assert.equal(mlist[1].thinkingLevelMap?.xhigh, "xhigh");
	assert.equal(mlist[1].thinkingLevelMap?.off, null);
	assert.equal(mlist[2].thinkingLevelMap?.xhigh, null);
	assert.equal(mlist[2].thinkingLevelMap?.high, "high");
	W.hit("thinking_map");

	// 1f. secretEnvName (case-insensitive) & scrubbedEnv & no unscrubbed fallback in lib/
	for (const k of ["AWS_SECRET_ACCESS_KEY", "MINIO_ACCESS_KEY", "R2_ACCESS_KEY_ID", "X_AUTH_TOKEN", "TWILIO_AUTH_TOKEN_2", "ngrok_authtoken", "NGROKAUTHTOKEN", "SENTRY_DSN", "DATABASE_URL", "SESSION_COOKIE", "SSH_PRIVATE_KEY", "openai_api_key"])
		assert.equal(secretEnvName(k), true, k);
	for (const k of ["PATH", "HOME", "SSH_AUTH_SOCK", "LANG", "HTTPS_PROXY", "TERM", "DSN_HOST_NAME"]) assert.equal(secretEnvName(k), false, k);
	const scrubbed = scrubbedEnv({ PATH: "/bin", HOME: "/h", SENTRY_DSN: "x", OPENAI_API_KEY: "x", GOOGLE_APPLICATION_CREDENTIALS: "x", GEMINI_API_KEY: "x", DECKHAND_SOCK: "x", CLOUDSDK_CONFIG: "x" });
	assert.deepEqual(Object.keys(scrubbed).sort(), ["HOME", "PATH"]);
	const libSrc = ["acp.ts", "agy.ts", "agy-login.ts"].map((f) => readFileSync(path.join(ROOT, "lib", f), "utf8")).join("\n");
	assert.doesNotMatch(libSrc, /\?\? agyEnv\(\)/, "no fallback to unscrubbed environment");
	W.hit("secret_scrubbing");

	// 1g. Exhaustive keychain holder contract (shared with Odin src/agy_accounts_test.odin)
	const fx = readJson(path.join(ROOT, "..", "..", "tests", "agy-keychain", "holder.json"));
	assert.ok(fx.cases.length > 5);
	for (const c of fx.cases) {
		const root = makeDir("kc-");
		writeFileSync(path.join(root, "accounts.json"), JSON.stringify({ accounts: c.accounts }));
		for (const name of c.signed) {
			mkdirSync(path.join(root, "profiles", name, "antigravity-acp"), { recursive: true });
			writeFileSync(path.join(root, "profiles", name, "antigravity-acp", "acp_token.json"), "{}");
		}
		assert.equal(loadAccounts(root).find((a) => a.keyring)?.name ?? null, c.holder, c.name);
	}
	W.hit("keychain_holder_fx");

	// 1h. Bounded-exhaustive planTurn state-space explorer
	const u = (t: string) => ({ role: "user", content: t, timestamp: 1 });
	const a = (ts: number, id = "S", provider = "antigravity", ok = true) => ({
		role: "assistant",
		provider,
		responseId: id,
		timestamp: ts,
		stopReason: ok ? "stop" : "error",
		content: [{ type: "text", text: ok ? "ok" : "" }],
	});
	// Sweep all (resumable, forkable) × (no-state | matching-state | older-branch | failed-attempt | other-provider)
	for (const resumable of [false, true]) {
		for (const forkable of [false, true]) {
			// Fresh conversation -> always new
			assert.equal((planTurn([u("hi")], undefined, "antigravity", () => resumable, () => forkable) as any).mode, "new");
			// Existing live state matching tip -> always continue
			assert.equal((planTurn([u("a"), a(5), u("b")], { acpSessionId: "S", produced: [{ ts: 5, ok: true }] }, "antigravity", () => resumable, () => forkable) as any).mode, "continue");
			// Restart (no live state) with last answer S@5 -> resume if resumable, else fork if forkable, else new
			const restarted = planTurn([u("a"), a(5), u("b")], undefined, "antigravity", () => resumable, () => forkable) as any;
			const want = resumable ? "resume" : forkable ? "fork" : "new";
			assert.equal(restarted.mode, want, `restart resumable=${resumable} forkable=${forkable}`);
			W.hit(`plan_${want}`);
			// Older branch (/tree jump-back: state has ts 5 & 6, transcript ends at 5) -> always new (never fork!)
			assert.equal(
				(planTurn([u("a"), a(5), u("b")], { acpSessionId: "S", produced: [{ ts: 5, ok: true }, { ts: 6, ok: true }] }, "antigravity", () => resumable, () => forkable) as any).mode,
				"new",
			);
			// Another provider answered last -> always new
			assert.equal((planTurn([u("a"), a(5, "S", "anthropic"), u("b")], undefined, "antigravity", () => resumable, () => forkable) as any).mode, "new");
		}
	}
	// Retry after a failed answer continues the same live session
	assert.equal(
		(planTurn([u("a"), a(5), u("b"), a(6, "S", "antigravity", false), u("c")], { acpSessionId: "S", produced: [{ ts: 5, ok: true }, { ts: 6, ok: false }] }) as any).mode,
		"continue",
	);
	W.hit("plan_failed_continue");

	W.assertAll(["versions", "findAgy", "init_and_answer", "signin_links", "thinking_map", "secret_scrubbing", "keychain_holder_fx", "plan_resume", "plan_fork", "plan_new", "plan_failed_continue"]);
});

// ============================================================================
// 2. Bounded-exhaustive fileLedger state-machine explorer (PR 1 + locking)
// ============================================================================

test("bounded-exhaustive fileLedger state machine: rev monotonicity, sectionHashes/baseSectionHashes preservation, busyPid, reset, copy, strict validation & claim lock", () => {
	const W = createWitnesses();
	const dir = makeDir("ledger-sm-");
	const ledger = fileLedger(dir);
	const owner = {};
	const h1 = createHash("sha256").update("v1").digest("hex");
	const h2 = createHash("sha256").update("v2").digest("hex");
	const h3 = createHash("sha256").update("v3").digest("hex");

	// Reference model for sess-1
	let modelRev = 0;
	let modelHashes: Record<string, string> | undefined;
	let modelBase: Record<string, string> | undefined;
	let modelBusy = false;

	const checkInvariants = (step: string) => {
		assert.equal(ledger.rev("sess-1"), modelRev, `${step}: rev`);
		assert.deepEqual(ledger.readSectionHashes("sess-1"), modelHashes, `${step}: readSectionHashes`);
		const raw = readJson(ledgerFileFor(dir, "sess-1"));
		assert.deepEqual(raw.baseSectionHashes, modelBase, `${step}: baseSectionHashes`);
		assert.deepEqual(raw.sectionHashes, modelHashes, `${step}: raw sectionHashes`);
		assert.equal(raw.busyPid ?? undefined, modelBusy ? process.pid : undefined, `${step}: busyPid`);
		assert.equal(statSync(ledgerFileFor(dir, "sess-1")).mode & 0o777, 0o600, `${step}: mode 0600`);
	};

	// Execute full transition sequence
	ledger.write("sess-1", [{ ts: 10, ok: true }]);
	modelRev = 1;
	checkInvariants("seed");

	ledger.writeSectionHashes("sess-1", { skills: h1, deckhand_memory: h2 }, { setBase: true });
	modelBase = { skills: h1, deckhand_memory: h2 };
	modelHashes = { skills: h1, deckhand_memory: h2 };
	checkInvariants("setBase");
	W.hit("setBase_no_rev_bump");

	ledger.writeSectionHashes("sess-1", { skills: h1, deckhand_memory: h3 });
	modelHashes = { skills: h1, deckhand_memory: h3 };
	checkInvariants("deltaHash");

	ledger.setBusy("sess-1", owner, true);
	modelRev = 2;
	modelBusy = true;
	checkInvariants("setBusy_true");

	ledger.writeSectionHashes("sess-1", { skills: h1, deckhand_memory: h3, extra: "" });
	modelHashes = { skills: h1, deckhand_memory: h3, extra: "" };
	checkInvariants("hash_while_busy");
	W.hit("hash_while_busy");

	ledger.write("sess-1", [{ ts: 10, ok: true }, { ts: 20, ok: true }]);
	modelRev = 3;
	checkInvariants("write_while_busy");

	ledger.setBusy("sess-1", owner, false);
	modelBusy = false;
	checkInvariants("setBusy_false");

	ledger.setBusy("sess-1", owner, true);
	modelRev = 4;
	ledger.releaseAll(owner);
	modelBusy = false;
	checkInvariants("releaseAll");
	W.hit("releaseAll_preserves_hashes");

	const restored = ledger.resetSectionHashesToBase("sess-1");
	modelHashes = { ...modelBase! };
	assert.deepEqual(restored, modelBase);
	checkInvariants("resetToBase");
	W.hit("reset_to_base");

	// copySectionHashes to fork target without bumping target rev
	ledger.writeSectionHashes("sess-1", { skills: h1, deckhand_memory: h3 });
	ledger.write("sess-fork", [{ ts: 10, ok: true }]);
	const forkRevBefore = ledger.rev("sess-fork");
	ledger.copySectionHashes("sess-1", "sess-fork");
	assert.equal(ledger.rev("sess-fork"), forkRevBefore);
	const rawFork = readJson(ledgerFileFor(dir, "sess-fork"));
	assert.deepEqual(rawFork.baseSectionHashes, modelBase);
	assert.deepEqual(rawFork.sectionHashes, { skills: h1, deckhand_memory: h3 });
	W.hit("copy_fork");

	// Strict fail-closed validation on corrupt hash entries
	writeFileSync(
		ledgerFileFor(dir, "sess-mixed"),
		JSON.stringify({ sessionId: "sess-mixed", produced: [{ ts: 1, ok: true }], rev: 1, sectionHashes: { good: h1, emptyAllowed: "", badLen: "abcd", badUpper: h1.toUpperCase(), badNonHex: "g".repeat(64), badType: 123, "": h1 } }),
		{ mode: 0o600 },
	);
	assert.deepEqual(ledger.readSectionHashes("sess-mixed"), { good: h1, emptyAllowed: "" });
	writeFileSync(ledgerFileFor(dir, "sess-all-bad"), JSON.stringify({ sessionId: "sess-all-bad", produced: [{ ts: 1, ok: true }], rev: 1, sectionHashes: { bad: "not-a-hash" } }), { mode: 0o600 });
	assert.equal(ledger.readSectionHashes("sess-all-bad"), undefined);
	writeFileSync(ledgerFileFor(dir, "sess-arr"), JSON.stringify({ sessionId: "sess-arr", produced: [{ ts: 1, ok: true }], rev: 1, sectionHashes: [h1] }), { mode: 0o600 });
	assert.equal(ledger.readSectionHashes("sess-arr"), undefined);
	W.hit("strict_validation");

	W.assertAll(["setBase_no_rev_bump", "hash_while_busy", "releaseAll_preserves_hashes", "reset_to_base", "copy_fork", "strict_validation"]);
});

// ============================================================================
// 3. ACP client, AgySession, agyLogin & agy 1.5.18 protocol/logs/agy-seen
// ============================================================================

test("ACP client & AgySession: startup, mode/model refusal, set_mode, version refusal, sign-in, streaming, probe no-answerer, cancel, crash, non-JSON, probeModels & agyLogin", async () => {
	const W = createWitnesses();

	// 3a. Startup, models, streaming (thoughts/tools/plan/text), cancel, crash, non-JSON
	const f = fake();
	const updates: any[] = [];
	const s = await AgySession.open({ agyPath: FAKE_AGY, cwd: f.cwd, env: f.env, onUpdate: (p) => updates.push(p.update) });
	try {
		assert.deepEqual(methods(f.read()), ["initialize", "authenticate", "session/new", "session/set_config_option"]);
		assert.equal(f.read().find((m) => m.method === "authenticate").params.methodId, "oauth-personal");
		assert.deepEqual(s.models.map((m) => m.id), ["gemini-3.8-pro", "gemini-3.8-flash"]);
		const res = await s.prompt([{ type: "text", text: "hello" }]);
		assert.equal(res.stopReason, "end_turn");
		const kinds = updates.map((u) => u.sessionUpdate);
		for (const k of ["agent_thought_chunk", "tool_call", "tool_call_update", "plan", "agent_message_chunk"]) {
			assert.ok(kinds.includes(k), `stream included ${k}`);
		}
		// Cancel mid-prompt
		let chunks = 0;
		const cancelS = await AgySession.open({
			agyPath: FAKE_AGY,
			cwd: f.cwd,
			env: f.env,
			onUpdate: (p) => {
				if (p.update?.sessionUpdate === "agent_message_chunk" && ++chunks === 2) void cancelS.cancel();
			},
		});
		try {
			const cRes = await cancelS.prompt([{ type: "text", text: "slow" }]);
			assert.equal(cRes.stopReason, "cancelled");
		} finally {
			await cancelS.close();
		}
		W.hit("startup_stream_cancel");
	} finally {
		await s.close();
	}

	// 3b. Finding 6 (unconfirmed default mode new/resumed & unavailable model refused), startup without mode config -> set_mode, version refusal, sign-in errors
	for (const knob of ["FAKE_AGY_NO_MODE_AT_ALL", "FAKE_AGY_MODE_STUCK"]) {
		const fx = fake({ [knob]: "1" });
		await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fx.cwd, env: fx.env }), /cannot confirm that Antigravity runs in its default mode/, knob);
	}
	const fResMode = fake({ FAKE_AGY_RESUME_NO_MODES: "1" });
	const sResFirst = await AgySession.open({ agyPath: FAKE_AGY, cwd: fResMode.cwd, env: fResMode.env });
	await sResFirst.close();
	await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fResMode.cwd, env: fResMode.env, resumeId: sResFirst.sessionId }), /cannot confirm that Antigravity runs in its default mode/);

	const fOld = fake({ FAKE_AGY_VERSION: "agy_acp_server_1.5.0" });
	await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fOld.cwd, env: fOld.env }), /1\.5\.0 is older than 1\.5\.1/);

	const fOut = fake({ FAKE_AGY_SIGNED_OUT: "1" });
	await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fOut.cwd, env: fOut.env }), (e: any) => e instanceof SignInRequired && e.message === SIGN_IN_HINT);
	const fSsh = fake({ FAKE_AGY_SIGNED_OUT: "1", SSH_CONNECTION: "127.0.0.1 0 127.0.0.1 0" });
	await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fSsh.cwd, env: fSsh.env, signInHint: "run /antigravity login work" }), (e: any) => e instanceof SignInRequired && e.message === "run /antigravity login work");
	const fNoKey = fake();
	await assert.rejects(() => AgySession.open({ agyPath: FAKE_AGY, cwd: fNoKey.cwd, env: fNoKey.env, authMethod: "gemini-api-key", signInHint: "run /login antigravity-k" }), (e: any) => e instanceof SignInRequired && e.message === "run /login antigravity-k");

	// Missing model & no model option refused
	const fm = fake({ FAKE_AGY_NO_MODEL_OPTION: "1" });
	const sm = await AgySession.open({ agyPath: FAKE_AGY, cwd: fm.cwd, env: fm.env });
	try {
		await sm.selectModel("default");
		await assert.rejects(() => sm.selectModel("gemini-3.8-pro"), /offers no model choice/);
	} finally {
		await sm.close();
	}
	// Startup without mode config option falls back to session/set_mode default
	const fSetMode = fake({ FAKE_AGY_NO_MODES: "1" });
	const sSetMode = await AgySession.open({ agyPath: FAKE_AGY, cwd: fSetMode.cwd, env: fSetMode.env });
	try {
		assert.ok(fSetMode.read().some((m) => m.method === "session/set_mode" && m.params.modeId === "default"));
	} finally {
		await sSetMode.close();
	}
	W.hit("refusals_and_set_mode");

	// 3c. No-answerer session rejects permissions & cancels questions; crash rejects prompt; non-JSON stdout skipped; probeModels closes throwaway
	const fNoAns = fake();
	const seenText: string[] = [];
	const sNoAns = await AgySession.open({
		agyPath: FAKE_AGY,
		cwd: fNoAns.cwd,
		env: fNoAns.env,
		onUpdate: (p) => {
			if (p.update?.sessionUpdate === "agent_message_chunk" && p.update?.content?.type === "text") seenText.push(p.update.content.text);
		},
	});
	try {
		await sNoAns.prompt([{ type: "text", text: "permission please" }]);
		await sNoAns.prompt([{ type: "text", text: "question" }]);
		assert.match(seenText.join("\n"), /"optionId":"deny"/);
		assert.match(seenText.join("\n"), /"outcome":"cancelled"/);
	} finally {
		await sNoAns.close();
	}
	const fCrash = fake({ FAKE_AGY_NOISE: "1" });
	const sCrash = await AgySession.open({ agyPath: FAKE_AGY, cwd: fCrash.cwd, env: fCrash.env });
	try {
		await assert.rejects(() => sCrash.prompt([{ type: "text", text: "crash" }]), /exit code 3/);
		await assert.rejects(() => sCrash.prompt([{ type: "text", text: "after crash" }]));
	} finally {
		await sCrash.close();
	}

	const fProbe = fake();
	const probed = await probeModels({ agyPath: FAKE_AGY, cwd: fProbe.cwd, env: fProbe.env });
	assert.equal(probed.models.length, 2);
	assert.equal(methods(fProbe.read()).at(-1), "session/close");
	assert.deepEqual(modelsOf({ models: { availableModels: [{ modelId: "m1", name: "M 1" }, { name: "bad" }] } }), [{ id: "m1", name: "M 1" }]);
	W.hit("probe_crash_noise");

	// 3d. agyLogin (classic & 1.5.18 3-line indented output, bad code, cancelled, evil URL, silent)
	const fl = fake();
	const shown: string[] = [];
	assert.deepEqual(await agyLogin({ agyPath: FAKE_AGY, cwd: fl.cwd, env: fl.env, showLink: (u) => shown.push(u), askCode: async () => " good-code " }), { ok: true });
	assert.deepEqual(shown, [LINK]);
	assert.deepEqual(fl.read().map((m) => m.argv ?? m.loginCode).filter(Boolean), [["acp", "--login"], "good-code"]);
	assert.equal((await agyLogin({ agyPath: FAKE_AGY, cwd: fl.cwd, env: fl.env, showLink: () => {}, askCode: async () => "wrong" })).ok, false);
	assert.deepEqual(await agyLogin({ agyPath: FAKE_AGY, cwd: fl.cwd, env: fl.env, showLink: () => {}, askCode: async () => undefined }), { ok: false, error: "Sign-in cancelled" });
	const junk = fake();
	assert.match(((await agyLogin({ agyPath: FAKE_AGY, cwd: junk.cwd, env: junk.env, showLink: () => {}, askCode: async () => "https://evil.example/?code=1" })) as any).error, /not a code/);
	assert.equal(junk.read().filter((m) => m.loginCode !== undefined).length, 0);
	const silent = path.join(TMP_ROOT, "silent-agy.mjs");
	writeFileSync(silent, "#!/usr/bin/env node\nprocess.stdout.write('no link here\\n');\n");
	chmodSync(silent, 0o755);
	assert.deepEqual(await agyLogin({ agyPath: silent, cwd: TMP_ROOT, showLink: () => assert.fail("no link"), askCode: async () => "x" }), { ok: false, error: "Antigravity (agy) gave no Google sign-in link" });
	// 1.5.18 3-line indented login output + full callback URL
	const f18 = fake({ FAKE_AGY_STYLE: "1.5.18" });
	assert.deepEqual(await agyLogin({ agyPath: FAKE_AGY, cwd: f18.cwd, env: f18.env, showLink: () => {}, askCode: async () => "https://antigravity.google/oauth-callback?state=s123&code=good-code" }), { ok: true });
	W.hit("agy_login");

	// 3e. agy 1.5.18 initialize (protocol 1, bare version, promptCapabilities.image & audio) & agy-seen.json & AGY_CLI_DISABLE_AUTO_UPDATE=true
	const fInit18 = fake({ FAKE_AGY_NO_IMAGE: "1" });
	const s18 = await AgySession.open({ agyPath: FAKE_AGY, cwd: fInit18.cwd, env: fInit18.env });
	try {
		assert.equal(s18.initialize.protocolVersion, 1);
		assert.equal(s18.agentVersion, "1.5.25");
		assert.equal(s18.initialize.agentCapabilities?.promptCapabilities?.image, false);
		await s18.prompt([{ type: "text", text: "look" }, { type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" }, { type: "audio", mimeType: "audio/wav", data: "UklGRg==" }]);
		const sent18 = fInit18.read().filter((m) => m.method === "session/prompt").at(-1).params.prompt;
		assert.deepEqual(sent18.map((b: any) => b.type), ["text", "text", "text"]);
		assert.match(sent18[1].text, /image .*left out/i);
		assert.match(sent18[2].text, /audio .*left out/i);
		assert.equal(fInit18.read().find((m) => m.argv).env?.AGY_CLI_DISABLE_AUTO_UPDATE, "true");
	} finally {
		await s18.close();
	}
	const seenRoot = makeDir("seen-");
	noteAgySeen(seenRoot, AGY, "1.5.25");
	assert.equal(seenAgyVersion(seenRoot, AGY), "1.5.25");
	assert.equal(supportsNoToolsFlags("1.5.25"), true);
	assert.equal(supportsNoToolsFlags("1.5.24"), false);
	assert.equal(supportsNoToolsFlags(undefined), false);
	assert.equal(supportsAutoCompactOverride("1.5.32"), true);
	assert.equal(supportsAutoCompactOverride("1.6.1"), true);
	assert.equal(supportsAutoCompactOverride("1.5.31"), false);
	assert.equal(supportsAutoCompactOverride(undefined), false);
	W.hit("v1518_seen_and_sweep");

	W.assertAll(["startup_stream_cancel", "refusals_and_set_mode", "probe_crash_noise", "agy_login", "v1518_seen_and_sweep"]);
});

// ============================================================================
// 4. Extension lifecycle, /antigravity commands, accounts, env scrubbing,
//    Gemini Enterprise, antigravity tool & linkUserConfig
// ============================================================================

test("extension without/with agy: /antigravity path/login/logout/remove/status, env & ADC scrubbing, two accounts, error fixes, Gemini Enterprise, delegate tool & linkUserConfig", async () => {
	const W = createWitnesses();

	// 4a. Without agy -> only /antigravity, path setting turns rest on in same session, clearing path with no agy on PATH
	const homeNoAgy = makeDir("home-noagy-");
	await withEnv({ HOME: homeNoAgy, XDG_DATA_HOME: path.join(homeNoAgy, "xdg"), PATH: makeDir("empty-path-") }, async () => {
		const pi = await loadExtension();
		const [x] = pi.extensions;
		assert.deepEqual([...x.commands.keys()], ["antigravity"]);
		assert.deepEqual([x.providers.length, x.tools.size, x.flags.size, x.handlers.size], [0, 0, 0, 0]);
		assert.deepEqual(await pi.start(), { exitCode: 0, errors: [] });
		const { ctx, notes } = cmdCtx(pi);
		const menus: string[][] = [];
		const c = { ...ctx, ui: { ...ctx.ui, select: async (_t: string, items: string[]) => (menus.push(items), "Close") } };
		await run(pi, "antigravity", "", c);
		assert.deepEqual(notes, [NOT_FOUND]);
		assert.deepEqual(menus, [["Set agy's path…", "Close"]]);
		await run(pi, "antigravity", "path relative/agy", c);
		assert.equal(notes.at(-1), "Not an absolute path to an executable file: relative/agy");
		await run(pi, "antigravity", "", { ...c, ui: { ...c.ui, select: async () => "Set agy's path…", input: async () => FAKE_AGY } });
		assert.deepEqual(x.providers.map((p: any) => p.id), ["antigravity"]);
		assert.deepEqual([...x.handlers.keys()].sort(), ["agent_settled", "session_before_compact", "session_compact", "session_shutdown", "session_start"]);
		await run(pi, "antigravity", "path", c);
		assert.equal(notes.at(-1), "Cleared agy's path. There is no agy on your PATH, so Antigravity is off from pi's next start (/antigravity path sets it again)");
		W.hit("without_agy_and_path");
	});

	// 4b. With agy: login/logout, env scrubbing (GEMINI_API_KEY, GOOGLE_*, BROWSER, ADC), two accounts, error fixes, Gemini Enterprise, remove --yes, re-add key warning, exit listener idempotence
	const f = fake();
	const a = accountsEnv({
		FAKE_AGY_LOG: f.log,
		GEMINI_API_KEY: "leaked-env-key",
		GOOGLE_API_KEY: "leaked-google",
		GOOGLE_APPLICATION_CREDENTIALS: "/tmp/leaked-adc.json",
		CLOUDSDK_CONFIG: "/tmp/leaked-gcloud",
		BROWSER: "open",
	});
	const beforeExitListeners = process.listenerCount("exit");
	await withEnv(a.env, async () => {
		const pi = await loadExtension();
		await pi.start();
		// Second load adds no duplicate exit listener
		const pi2 = await loadExtension();
		await pi2.start();
		assert.ok(process.listenerCount("exit") <= beforeExitListeners + 1, "no duplicate exit listener on reload");

		const { ctx, notes } = cmdCtx(pi, {}, { "antigravity-work": "work-secret-key" });
		// Login default account
		ctx.ui.input = async () => "good-code";
		await run(pi, "antigravity", "login", ctx);
		assert.match(notes.join("\n"), /signed in|2 models/i);
		const loginStart = f.read().find((m) => m.argv);
		assert.equal(loginStart.env?.GEMINI_API_KEY, undefined, "GEMINI_API_KEY scrubbed");
		assert.equal(loginStart.env?.GOOGLE_API_KEY, undefined, "GOOGLE_* scrubbed");
		assert.equal(loginStart.env?.BROWSER, undefined, "BROWSER scrubbed");
		assert.equal(loginStart.env?.GOOGLE_APPLICATION_CREDENTIALS, undefined, "ADC scrubbed for non-agent-platform");

		// Two accounts: add API-key account "work" + Gemini Enterprise "ent"
		await run(pi, "antigravity", "add work gemini-api-key", ctx);
		// Re-adding API-key account whose key is still in pi's store warns
		await run(pi, "antigravity", "remove work --yes", { ...ctx, hasUI: false });
		await run(pi, "antigravity", "add work gemini-api-key", ctx);
		assert.match(notes.at(-1)!, /still|existing|key/i);
		// remove without UI needs --yes
		await run(pi, "antigravity", "remove work", { ...ctx, hasUI: false });
		assert.match(notes.at(-1)!, /--yes/);

		// API-key account without key names its fix
		const workProv = prov(pi, "antigravity-work");
		const noKeyRes = await drive(workProv.streamSimple({ ...MODEL, provider: "antigravity-work" }, { messages: [user("hi")] }, { sessionId: "no-key" }));
		assert.equal(noKeyRes.msg.stopReason, "error");
		assert.match(noKeyRes.msg.errorMessage, /\/login|api key/i);

		// With key: reaches ONLY work's agy in its own --gemini-dir, never accounts.json and never default's agy
		const workOk = await drive(workProv.streamSimple({ ...MODEL, provider: "antigravity-work" }, { messages: [user("hi")] }, { sessionId: "with-key", apiKey: "work-secret-key" }));
		assert.equal(workOk.msg.stopReason, "stop");
		const workStart = f.read().filter((m) => m.argv).at(-1)!;
		assert.match(profArg(workStart) ?? "", /profiles\/work$/);
		assert.equal(workStart.env?.GEMINI_API_KEY, "work-secret-key");
		assert.equal(workStart.env?.SSH_CONNECTION, undefined, "no keyring trick for an API-key account");
		assert.equal(readFileSync(path.join(a.root, "accounts.json"), "utf8").includes("work-secret-key"), false, "API key must never be written to accounts.json");
		const defStarts = f.read().filter((m) => m.argv && profArg(m) === path.join(a.root, "profiles", "default"));
		assert.ok(defStarts.length >= 1 && defStarts.every((s) => s.env?.GEMINI_API_KEY === undefined), "work API key never reaches default's agy");

		// Gemini Enterprise: project & location in profile settings; browser sign-in flow shows link without SSH_CONNECTION
		const fEnt = fake();
		const aEnt = accountsEnv({ FAKE_AGY_LOG: fEnt.log, FAKE_AGY_BROWSER_SIGNIN: "1" });
		await withEnv(aEnt.env, async () => {
			const piEnt = await loadExtension();
			await piEnt.start();
			const { ctx: entCtx, notes: entNotes } = cmdCtx(piEnt, { input: ["ent", "my-proj", "us-central1"], select: ["Gemini Enterprise"] });
			await run(piEnt, "antigravity", "add", entCtx);
			assert.match(entNotes.at(-1)!, /Added the Antigravity account "ent" \(Gemini Enterprise\).*Next: \/antigravity login ent/);
			await run(piEnt, "antigravity", "login ent", entCtx);
			assert.match(entNotes.at(-3)!, /Open this link and sign in with Google \(account "ent"\):\nhttps:\/\/accounts\.google\.com\//);
			assert.equal(entNotes.at(-2), 'Signed in to Antigravity (account "ent")');
			assert.deepEqual(readJson(path.join(aEnt.root, "profiles", "ent", "antigravity-acp", "settings.json")), {
				auth: { type: "oauth-business" },
				gcp: { project: "my-proj", location: "us-central1" },
			});
			assert.ok(fEnt.read().filter((m) => m.argv).every((m) => m.env.SSH_CONNECTION === undefined), "Enterprise uses browser sign-in without SSH_CONNECTION");
		});

		// ADC variables reach ONLY an Agent Platform account with gcpProject+gcpLocation and no key; secret-looking vars are always scrubbed by agyEnvFor
		const adcBase = { PATH: "/bin", GOOGLE_APPLICATION_CREDENTIALS: "/k.json", CLOUDSDK_CONFIG: "/gc", CLOUDSDK_AUTH_ACCESS_TOKEN_FILE: "/t", cloudsdk_auth_x: "y", OPENAI_API_KEY: "sk-leak", SENTRY_DSN: "https://dsn" };
		const adcProf = profileOf("/r", { name: "x" });
		const adcEnvOut = agyEnvFor({ name: "x", method: "agent-platform", gcpProject: "p", gcpLocation: "l" }, adcProf, undefined, adcBase);
		assert.equal(adcEnvOut.OPENAI_API_KEY, undefined, "agyEnvFor scrubs OPENAI_API_KEY");
		assert.equal(adcEnvOut.SENTRY_DSN, undefined, "agyEnvFor scrubs SENTRY_DSN");
		const adcKeys = (acct: any, key?: string) => Object.keys(agyEnvFor(acct, adcProf, key, adcBase)).filter((k) => /^(GOOGLE_APPLICATION|CLOUDSDK_(CONFIG|AUTH))/i.test(k)).sort();
		assert.deepEqual(adcKeys({ name: "x", method: "oauth-personal" }), []);
		assert.deepEqual(adcKeys({ name: "x", method: "gemini-api-key" }, "k"), []);
		assert.deepEqual(adcKeys({ name: "x", method: "agent-platform" }, "k"), []);
		assert.deepEqual(adcKeys({ name: "x", method: "agent-platform", gcpProject: "p", gcpLocation: "l" }), [
			"CLOUDSDK_AUTH_ACCESS_TOKEN_FILE",
			"CLOUDSDK_CONFIG",
			"GOOGLE_APPLICATION_CREDENTIALS",
			"cloudsdk_auth_x",
		]);

		// SUBSCRIPTION_REQUIRED error names PLANS_URL
		const fSub = fake({ FAKE_AGY_SUBSCRIPTION: "1" });
		const aSub = accountsEnv({ FAKE_AGY_LOG: fSub.log, FAKE_AGY_SUBSCRIPTION: "1" });
		await withEnv(aSub.env, async () => {
			const piSub = await loadExtension();
			await piSub.start();
			const { ctx: subCtx } = cmdCtx(piSub, {}, { "antigravity-k": "key" });
			await run(piSub, "antigravity", "add k gemini-api-key", subCtx);
			const subRes = await drive(
				prov(piSub, "antigravity-k").streamSimple({ id: "default", provider: "antigravity-k", api: "antigravity-acp" }, { messages: [user("hi")] }, { sessionId: "sub-err", apiKey: "key" }),
			);
			assert.equal(subRes.msg.stopReason, "error");
			assert.equal(subRes.msg.errorMessage, `Google requires an eligible Antigravity subscription for the account "k" (Gemini API key): see ${PLANS_URL}`);
		});

		// antigravity delegate tool: registered at session_start (not while loading), fresh session, progress updates
		const delTool = pi.extensions[0].tools.get("antigravity");
		assert.ok(delTool);
		const prog: string[] = [];
		const delOut = await delTool.execute("d1", { task: "hello from tool" }, undefined, (u: any) => prog.push(JSON.stringify(u)), ctx);
		assert.match(delOut.content[0].text, /You said: hello from tool/);
		assert.ok(prog.length >= 1);
		W.hit("with_agy_accounts_and_tool");
	});

	// 4c. linkUserConfig & dataRoot: links ~/.gemini items, replaces empty placeholder, drops dangling links, keeps profile's own content
	const uGem = makeDir("gem-");
	const lp = makeDir("link-prof-");
	mkdirSync(path.join(uGem, "config", "skills"), { recursive: true });
	mkdirSync(path.join(uGem, "antigravity-cli", "skills"), { recursive: true });
	writeFileSync(path.join(uGem, "GEMINI.md"), "g");
	mkdirSync(path.join(lp, "config", "skills"), { recursive: true });
	mkdirSync(path.join(lp, "antigravity-cli", "skills", "own"), { recursive: true });
	symlinkSync(path.join(uGem, "AGENTS.md"), path.join(lp, "AGENTS.md"));
	linkUserConfig(lp, uGem);
	assert.equal(readlinkSync(path.join(lp, "config", "skills")), path.join(uGem, "config", "skills"));
	assert.equal(existsSync(path.join(lp, "antigravity-cli", "skills", "own")), true);
	assert.equal(readlinkSync(path.join(lp, "GEMINI.md")), path.join(uGem, "GEMINI.md"));
	assert.throws(() => lstatSync(path.join(lp, "AGENTS.md")));
	assert.equal(dataRoot({ HOME: "/h" }, "darwin"), "/h/Library/Application Support/Deckhand/antigravity");
	const legacyHome = makeDir("legacy-pidesk-home-");
	mkdirSync(path.join(legacyHome, "Library", "Application Support", "pi-desk", "antigravity"), { recursive: true });
	assert.equal(dataRoot({ HOME: legacyHome }, "darwin"), path.join(legacyHome, "Library", "Application Support", "Deckhand", "antigravity"));
	assert.equal(dataRoot({ HOME: "/h" }, "linux"), "/h/.local/share/deckhand/antigravity");
	assert.equal(dataRoot({ HOME: "/h", XDG_DATA_HOME: "/x" }, "linux"), "/h/.local/share/deckhand/antigravity");
	assert.equal(dataRoot({ HOME: "/h", DECKHAND_ANTIGRAVITY_DIR: "/x/ag" }, "darwin"), "/h/Library/Application Support/Deckhand/antigravity");
	W.hit("linkUserConfig");

	W.assertAll(["without_agy_and_path", "with_agy_accounts_and_tool", "linkUserConfig"]);
});

// ============================================================================
// 5. Subprocess lifecycle, process groups, locks & sweeps (Finding 4 + Gaps A1–A5)
// ============================================================================

test("Finding 4 & Gaps A1-A5: stdin->SIGTERM->SIGKILL escalation, TMPDIR/group sweep, stale lock race, 30d ledger sweep, parallel closeAll & lazy run dir", { timeout: HANG_MS }, async (t) => {
	const W = createWitnesses();

	// 5a. Finding 4: gentle stdin close sends no signal; held process escalates stdin -> SIGTERM -> SIGKILL and cleans run dir
	{
		const { spawnImpl } = shutdownFixture(t);
		const f = fake();
		const c = new AcpConnection(FAKE_AGY, ["acp"], { cwd: f.cwd, env: f.env, spawnImpl });
		c.start();
		await c.request("initialize", initializeParams());
		const kill = t.mock.method(process, "kill");
		t.mock.timers.enable({ apis: ["setTimeout"] });
		await c.close();
		assert.deepEqual(await c.exited, { code: 0, signal: null });
		assert.deepEqual(kill.mock.calls.filter((x) => x.arguments[1] !== 0), []);
		kill.mock.restore();
		t.mock.timers.reset();

		const h = fake({ FAKE_AGY_HOLD_ON: "1" });
		const { spawnImpl: spawnHeld, children } = shutdownFixture(t);
		const dir = makeDir("run-");
		const d = new AcpConnection(FAKE_AGY, ["acp"], { cwd: h.cwd, env: h.env, spawnImpl: spawnHeld, makeRunDir: () => dir });
		d.start();
		await d.request("initialize", initializeParams());
		const times = { stdinWaitMs: 150, termGraceMs: 200 };
		await checkEscalation(t, children, times, () => d.close(times));
		assert.equal((await d.exited).signal, "SIGKILL");
		assert.equal(existsSync(dir), false);
		t.mock.timers.reset();
		t.mock.restoreAll();
		W.hit("escalation");
	}

	// 5b. Gap A1: process group kills agy's own children too; sweep ends dead agy's leftover group
	{
		const kids: number[] = [];
		try {
			const f = fake({ FAKE_AGY_CHILD: "1" });
			const c = new AcpConnection(FAKE_AGY, ["acp"], { cwd: f.cwd, env: f.env });
			try {
				c.start();
				await c.request("initialize", initializeParams());
				assert.ok(await until(() => f.read().some((m) => m.event === "child" && typeof m.pid === "number"), HANG_MS));
				const childPid = f.read().find((m) => m.event === "child").pid as number;
				kids.push(childPid);
				assert.equal(pidAlive(childPid), true);
				await c.close({ stdinWaitMs: 50, termGraceMs: 100 });
				assert.ok(await untilGone(childPid), "agy child in process group ended on close");
			} finally {
				c.killNow();
			}

			// killNow (pi exit) synchronously ends the whole process group
			const g = fake({ FAKE_AGY_CHILD: "1" });
			const d = new AcpConnection(FAKE_AGY, ["acp"], { cwd: g.cwd, env: g.env });
			try {
				d.start();
				await d.request("initialize", initializeParams());
				assert.ok(await until(() => g.read().some((m) => m.event === "child" && typeof m.pid === "number"), HANG_MS));
				const kid2 = g.read().find((m) => m.event === "child").pid as number;
				kids.push(kid2);
				d.killNow();
				assert.ok(await untilGone(kid2), "killNow ends the whole group");
			} finally {
				d.killNow();
			}

			// Sweep leftover dead agy's process group before removing run folder
			const tmpRuns = makeDir("runs-pg-");
			const dead = spawnSync("true").pid!;
			const leader = spawn("sh", ["-c", "sleep 60 & echo $!; exit 0"], { detached: true, stdio: ["ignore", "pipe", "ignore"] });
			const exited = once(leader, "exit"); // asked for first: it may come before the output is read
			const member = Number(await new Promise<string>((r) => leader.stdout!.once("data", (d) => r(String(d).trim()))));
			await exited;
			kids.push(member);
			const runDir = path.join(tmpRuns, `${dead}-pgroup`);
			mkdirSync(runDir, { recursive: true });
			writeFileSync(path.join(runDir, "agy.pid"), String(leader.pid));
			assert.equal(pidAlive(member), true);
			await sweepRunDirs(tmpRuns);
			assert.ok(await untilGone(member), "sweep killed leftover process group");
			assert.ok(await until(() => !existsSync(runDir), HANG_MS), "then the folder goes");
		} finally {
			for (const k of kids) {
				try {
					if (pidAlive(k)) process.kill(k, "SIGKILL");
				} catch {}
			}
		}
		W.hit("process_groups");
	}

	// 5c. Single launch sweep covers Finding 4 (TMPDIR), Gap A3 (30d ledger & dead locks), agy 1.5.18 (20 logs, keeping live agy), & Gap A5 (lazy run dir)
	{
		const aSw = signedInAccountsEnv();
		const prof = path.join(aSw.root, "profiles", "default");
		const acp = path.join(prof, "antigravity-acp");
		const tmp = path.join(acp, "tmp");
		const led = path.join(acp, "deckhand-sessions");
		const logs = path.join(prof, "log");
		mkdirSync(tmp, { recursive: true });
		mkdirSync(led, { recursive: true });
		mkdirSync(logs, { recursive: true });
		const other = spawn("sleep", ["30"]);
		const dead = spawnSync("true").pid!;
		try {
			// TMPDIR leftovers (format: <pid>-<6 alnum>)
			for (const d of [`${dead}-aaaaaa`, `${process.pid}-bbbbbb`, `${dead}-cccccc`, "agy-own"]) mkdirSync(path.join(tmp, d));
			writeFileSync(path.join(tmp, `${dead}-cccccc`, "agy.pid"), String(process.pid));
			// 30d ledger & locks
			const oldRec = path.join(led, "a.json");
			const freshRec = path.join(led, "b.json");
			const deadLock = path.join(led, "c.lock");
			const liveLock = path.join(led, "d.lock");
			const oldTmp = path.join(led, "e.lock.new-1-x");
			writeFileSync(oldRec, JSON.stringify({ sessionId: "old", produced: [] }));
			writeFileSync(freshRec, JSON.stringify({ sessionId: "fresh", produced: [] }));
			writeFileSync(deadLock, JSON.stringify({ pid: dead }));
			writeFileSync(liveLock, JSON.stringify({ pid: other.pid }));
			writeFileSync(oldTmp, "{}");
			const oldDate = new Date(Date.now() - 31 * 86_400_000);
			utimesSync(oldRec, oldDate, oldDate);
			utimesSync(oldTmp, oldDate, oldDate);
			// 25 dead logs + 1 live oldest log + unrelated file
			const at = (name: string, ageMin: number) => {
				const p = path.join(logs, name);
				writeFileSync(p, "x");
				const dt = new Date(Date.now() - ageMin * 60_000);
				utimesSync(p, dt, dt);
			};
			for (let i = 0; i < 25; i++) at(`acp-server-2026-11-${String(i + 1).padStart(2, "0")}-${dead}.log`, 100 + i);
			at(`acp-server-2026-10-01-${other.pid}.log`, 10_000);
			at("notes.txt", 10_000);

			await withEnv(aSw.env, async () => {
				const pi = await loadExtension();
				await pi.start();
				const { ctx, notes } = cmdCtx(pi);
				await run(pi, "antigravity", "models", ctx);
				assert.match(notes.at(-1)!, /2 models/);
			});
			assert.equal(existsSync(path.join(tmp, `${dead}-aaaaaa`)), false);
			assert.equal(existsSync(path.join(tmp, `${process.pid}-bbbbbb`)), true);
			assert.equal(existsSync(path.join(tmp, `${dead}-cccccc`)), true);
			assert.equal(existsSync(path.join(tmp, "agy-own")), true);
			assert.equal(existsSync(oldRec), false, "31d ledger record swept");
			assert.equal(existsSync(oldTmp), false, "old leftover temp file swept");
			assert.equal(existsSync(deadLock), false, "dead lock swept");
			assert.equal(existsSync(freshRec), true, "fresh ledger kept");
			assert.equal(existsSync(liveLock), true, "live lock kept");
			const leftLogs = readdirSync(logs).sort();
			assert.equal(leftLogs.filter((x) => x.endsWith(`-${dead}.log`)).length, 20);
			assert.ok(leftLogs.includes(`acp-server-2026-10-01-${other.pid}.log`), "live agy log kept");
			assert.ok(leftLogs.includes("notes.txt"));
		} finally {
			other.kill("SIGKILL");
		}

		// Gap A5: lazy run dir created only on start, removed on exit or failed spawn
		const lazyTmp = makeDir("lazy-runs-");
		const made: string[] = [];
		const makeRunDir = () => {
			const d = mkdtempSync(path.join(lazyTmp, `${process.pid}-`));
			made.push(d);
			return d;
		};
		const fl = fake();
		const cl = new AcpConnection(FAKE_AGY, ["acp"], { cwd: fl.cwd, env: fl.env, makeRunDir });
		assert.equal(made.length, 0, "run dir not made before start");
		try {
			cl.start();
			await cl.request("initialize", initializeParams());
			assert.equal(made.length, 1);
			assert.equal(fl.read().find((m) => m.argv).env.TMPDIR, made[0]);
		} finally {
			await cl.close();
		}
		assert.equal(existsSync(made[0]), false);
		const broken = new AcpConnection(FAKE_AGY, ["acp"], { cwd: fl.cwd, env: fl.env, makeRunDir, spawnImpl: (() => { throw new Error("no spawn"); }) as any });
		assert.throws(() => broken.start(), /no spawn/);
		assert.equal(made.length, 2);
		assert.equal(existsSync(made[1]), false, "run dir cleaned up after failed start");
		assert.deepEqual(readdirSync(lazyTmp), []);
		W.hit("sweeps_and_lazy_dir");
	}

	// 5d. Gap A2: concurrent stale-lock takeover race never steals a lock another live process acquired in between (fileLedger & accounts.json)
	{
		const other = spawn("sleep", ["30"]);
		try {
			const dead = spawnSync("true").pid!;
			const dir = makeDir("ledger-a2-");
			const ledger = fileLedger(dir);
			const lock = path.join(dir, `${createHash("sha256").update("S").digest("hex").slice(0, 32)}.lock`);
			writeFileSync(lock, JSON.stringify({ pid: dead }));
			const me = {};
			assert.equal(await racing(lock, other.pid!, () => ledger.claim("S", me)), false, "live lock planted during race is not stolen");
			assert.equal(readJson(lock).pid, other.pid);

			const accRoot = makeDir("acct-a2-");
			const alock = path.join(accRoot, "accounts.json.lock");
			writeFileSync(alock, JSON.stringify({ pid: dead }));
			await assert.rejects(
				racing(alock, other.pid!, () => updateAccounts(accRoot, (accounts) => ({ accounts }), 200)),
				/Another pi .* is changing the Antigravity accounts/,
			);
			assert.equal(readJson(alock).pid, other.pid);

			// Uncontested stale locks are still taken over cleanly
			writeFileSync(lock, JSON.stringify({ pid: dead }));
			assert.equal(ledger.claim("S", me), true);
			ledger.releaseAll(me);
			writeFileSync(alock, JSON.stringify({ pid: dead }));
			await updateAccounts(accRoot, (accounts) => ({ accounts }), 200);
			assert.equal(existsSync(alock), false);
		} finally {
			other.kill("SIGKILL");
		}
		W.hit("stale_lock_race");
	}

	// 5e. Gap A4: closeAll closes multiple held agy processes in parallel with exact escalation timing
	{
		assert.equal(CLOSE_STDIN_WAIT_MS, 1000);
		assert.equal(CLOSE_TERM_GRACE_MS, 2000);
		const { spawnImpl, children } = shutdownFixture(t);
		const closeTimes = { stdinWaitMs: 150, termGraceMs: 250 };
		const r = rig({ FAKE_AGY_HOLD_ON: "1" }, { closeTimes, spawnImpl });
		await r.turn("one", { sessionId: "par-1" });
		await r.turn("two", { sessionId: "par-2" });
		assert.equal(children.length, 2);
		await checkEscalation(t, children, closeTimes, () => r.ag.closeAll());
		t.mock.timers.reset();
		t.mock.restoreAll();
		W.hit("parallel_closeAll");
	}

	W.assertAll(["escalation", "process_groups", "sweeps_and_lazy_dir", "stale_lock_race", "parallel_closeAll"]);
});

// ============================================================================
// 6. PR #211 accounts.json, locks, inPlace, keyring, riderReason, hasSavedLogin
//    & background model probe
// ============================================================================

test("PR #211 accounts.json, locks, inPlace, keyring, defaultAccount, riderReason, hasSavedLogin & background model probe", async () => {
	const W = createWitnesses();

	// 6a. accounts.json round-trip preserves unknown keys & foreign entries; lock waits for live holder & takes over dead holder
	const a = accountsEnv();
	mkdirSync(a.root, { recursive: true });
	const accFile = path.join(a.root, "accounts.json");
	writeFileSync(
		accFile,
		JSON.stringify({
			futureTopKey: "keep",
			defaultAccount: "work",
			accounts: [
				{ name: "default", method: "oauth-personal", extraField: 42 },
				{ name: "work", method: "gemini-api-key", customMeta: true },
				{ name: "unknown-future", method: "magic-sso" },
			],
		}),
	);
	await updateAccounts(a.root, (accounts) => ({ accounts, agyPath: AGY }));
	const rt = readJson(accFile);
	assert.equal(rt.futureTopKey, "keep");
	assert.equal(rt.agyPath, AGY);
	assert.equal(rt.accounts.find((x: any) => x.name === "default").extraField, 42);
	assert.equal(rt.accounts.find((x: any) => x.name === "unknown-future").method, "magic-sso");
	// Dead lock taken over cleanly
	const lockFile = `${accFile}.lock`;
	writeFileSync(lockFile, JSON.stringify({ pid: spawnSync("true").pid! }));
	await updateAccounts(a.root, (accounts) => ({ accounts, agyPath: FAKE_AGY }));
	assert.equal(readJson(accFile).agyPath, FAKE_AGY);
	assert.equal(existsSync(lockFile), false);
	// Live lock held -> refuses after short timeout
	writeFileSync(lockFile, JSON.stringify({ pid: process.pid }));
	await assert.rejects(() => updateAccounts(a.root, (accounts) => ({ accounts }), 40), /try again|lock/i);
	rmSync(lockFile);
	W.hit("accounts_roundtrip_and_lock");

	// 6b. inPlace dir never chmod'd, nothing linked, gone dir never recreated; hasSavedLogin regular file vs dir; riderReason & removing keychain inPlace confirm
	const ownDir = makeDir("inplace-own-");
	chmodSync(ownDir, 0o755);
	const a2 = accountsEnv();
	mkdirSync(a2.root, { recursive: true });
	const goneDir = path.join(TMP_ROOT, `gone-${n++}`);
	writeFileSync(
		path.join(a2.root, "accounts.json"),
		JSON.stringify({
			accounts: [
				{ name: "own", method: "oauth-personal", dir: ownDir, storage: "file" },
				{ name: "gone", method: "oauth-personal", dir: goneDir, storage: "file" },
				{ name: "gemini", method: "oauth-personal", storage: "file", dir: path.join(a2.home, ".gemini"), source: "found" },
			],
		}),
	);
	await withEnv(a2.env, async () => {
		const loadedAcc = loadAccounts(a2.root);
		const gem = loadedAcc.find((x) => x.name === "gemini")!;
		assert.equal(
			riderReason(a2.root, gem),
			`Antigravity account "gemini" has no sign-in of its own (it would run as default's). Run /antigravity login gemini: that writes a sign-in file into ${path.join(a2.home, ".gemini")}, which agy outside Deckhand then uses too.`,
		);
		assert.equal(statSync(ownDir).mode & 0o777, 0o755, "inPlace dir not chmod'd");
		assert.equal(existsSync(goneDir), false, "gone dir never recreated");
		// hasSavedLogin: regular file only, folder by same name is false
		const p = profileOf(a2.root, { name: "work", method: "oauth-personal" } as any);
		mkdirSync(path.join(p.acpDir, "acp_token.json"), { recursive: true });
		assert.equal(hasSavedLogin(p), false);
		rmSync(path.join(p.acpDir, "acp_token.json"), { recursive: true });
		writeFileSync(path.join(p.acpDir, "acp_token.json"), "{}");
		assert.equal(hasSavedLogin(p), true);
	});
	// Removing keychain inPlace account mentions folder stays & macOS keychain signed out;
	// Confirmed keychain removal invokes logout (and reports FAKE_AGY_LOGOUT_FAIL until --force)
	const fKc = fake();
	const aKc = accountsEnv({ FAKE_AGY_LOG: fKc.log });
	const kcOwn = makeDir("kc-own-");
	writeFileSync(path.join(aKc.home, ".fake-agy-keychain"), "{}");
	mkdirSync(aKc.root, { recursive: true });
	writeFileSync(path.join(aKc.root, "accounts.json"), JSON.stringify({ accounts: [{ name: "kc", method: "oauth-personal", storage: "keyring", dir: kcOwn, source: "added" }] }));
	await withEnv(aKc.env, async () => {
		const pi = await loadExtension();
		await pi.start();
		const asked: string[] = [];
		const { ctx } = cmdCtx(pi);
		ctx.ui.confirm = async (_t: string, body: string) => (asked.push(body), false);
		await run(pi, "antigravity", "remove kc", ctx);
		assert.match(asked[0], /its folder .* stays, but its macOS keychain sign-in is signed out, for agy outside Deckhand too\.$/);
	});
	for (const failing of [false, true]) {
		const fRm = fake();
		const aRm = accountsEnv({ FAKE_AGY_LOG: fRm.log, ...(failing ? { FAKE_AGY_LOGOUT_FAIL: "1" } : {}) });
		const kcFile = path.join(aRm.home, ".fake-agy-keychain");
		writeFileSync(kcFile, "{}");
		mkdirSync(aRm.root, { recursive: true });
		writeFileSync(path.join(aRm.root, "accounts.json"), JSON.stringify({ accounts: [{ name: "kc", method: "oauth-personal", storage: "keyring" }] }));
		await withEnv(aRm.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			const asked: string[] = [];
			const { ctx, notes } = cmdCtx(pi);
			ctx.ui.confirm = async (_t: string, body: string) => (asked.push(body), true);
			ctx.hasUI = false;
			await run(pi, "antigravity", "remove kc", ctx);
			assert.match(notes.at(-1)!, /Its sign-in in the macOS keychain is signed out first\. Run \/antigravity remove kc --yes$/);
			ctx.hasUI = true;
			await run(pi, "antigravity", "remove kc", ctx);
			assert.match(asked[0], /Its sign-in in the macOS keychain is signed out first\.$/);
			assert.equal(fRm.read().filter((m) => m.method === "logout").length, 1);
			assert.equal(fRm.read().filter((m) => m.argv).at(-1).env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE, undefined, "logout runs in keychain mode");
			if (failing) {
				assert.equal(existsSync(kcFile), true);
				assert.match(notes.at(-1)!, /is kept: agy could not sign its macOS keychain sign-in out.*logout failed.*--force/);
				assert.ok(readJson(path.join(aRm.root, "accounts.json")).accounts.some((x: any) => x.name === "kc"));
				await run(pi, "antigravity", "remove kc --force", ctx);
				assert.match(notes.at(-1)!, /^Removed the Antigravity account "kc"; its sign-in stays in the macOS keychain/);
				assert.ok(!readJson(path.join(aRm.root, "accounts.json")).accounts.some((x: any) => x.name === "kc"));
			} else {
				assert.equal(existsSync(kcFile), false, "keychain entry signed out");
				assert.match(notes.at(-1)!, /^Removed the Antigravity account "kc"; signed out of the macOS keychain/);
			}
		});
	}

	// 6b2. Keychain vs file isolation (AGY_CLI_FORCE_FILE_TOKEN_STORAGE), unsigned-in Google refusal, defaultAccount routing/reset, removed-elsewhere
	{
		// Only first storage:keyring entry runs in keychain mode; every other uses AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1
		const fKr = fake();
		const aKr = accountsEnv({ FAKE_AGY_LOG: fKr.log });
		const gemDir = path.join(aKr.home, ".gemini");
		mkdirSync(aKr.root, { recursive: true });
		const accJson = path.join(aKr.root, "accounts.json");
		writeFileSync(accJson, JSON.stringify({ accounts: [{ name: "gemini", method: "oauth-personal", dir: gemDir, source: "found", storage: "keyring" }, { name: "second", method: "oauth-personal", storage: "keyring" }] }));
		const [defAcc, gemAcc, secAcc] = loadAccounts(aKr.root);
		assert.deepEqual([defAcc.keyring, gemAcc.keyring, secAcc.keyring], [undefined, true, undefined]);
		const e1 = agyEnvFor(gemAcc, profileOf(aKr.root, gemAcc), undefined, { PATH: "/bin", AGY_CLI_FORCE_FILE_TOKEN_STORAGE: "1" });
		assert.deepEqual([e1.SSH_CONNECTION, e1.AGY_CLI_FORCE_FILE_TOKEN_STORAGE, e1.AGY_ACP_FORCE_FILE_STORAGE], [undefined, undefined, undefined]);
		assert.equal(agyEnvFor(gemAcc, profileOf(aKr.root, gemAcc), undefined, { SSH_CONNECTION: "10.0.0.1 5 10.0.0.2 22" }).SSH_CONNECTION, "10.0.0.1 5 10.0.0.2 22");
		const e2 = agyEnvFor(secAcc, profileOf(aKr.root, secAcc), undefined, {});
		assert.deepEqual([e2.SSH_CONNECTION, e2.AGY_CLI_FORCE_FILE_TOKEN_STORAGE, e2.AGY_ACP_FORCE_FILE_STORAGE], ["127.0.0.1 0 127.0.0.1 0", "1", undefined]);
		await withEnv(aKr.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			const { ctx, notes } = cmdCtx(pi, { input: ["good-code"] });
			await run(pi, "antigravity", "login gemini", ctx);
			assert.equal(notes[1], 'Signed in to Antigravity (account "gemini")');
			const login = fKr.read().find((m) => m.argv?.includes("--login"));
			assert.deepEqual([login.env.SSH_CONNECTION, login.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE], [undefined, undefined]);
			assert.ok(fKr.read().some((m) => m.loginStored === "keyring"));
			await drive(prov(pi, "antigravity-gemini").streamSimple({ id: "default", provider: "antigravity-gemini", api: "antigravity-acp" }, { messages: [user("k")] }, { sessionId: "k1" }));
			const turn = fKr.read().filter((m) => m.argv).at(-1);
			assert.equal(profArg(turn), gemDir);
			assert.deepEqual([turn.env.SSH_CONNECTION, turn.env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE], [undefined, undefined]);
			assert.ok(fKr.read().some((m) => m.authenticatedVia === "keyring"));
		});

		// Unsigned-in Google account refused across turns, tool, models, status & logout; login fixes it in file mode without moving keychain
		const fUs = fake();
		const aUs = accountsEnv({ FAKE_AGY_LOG: fUs.log });
		writeFileSync(path.join(aUs.home, ".fake-agy-keychain"), "{}");
		mkdirSync(aUs.root, { recursive: true });
		const usFile = path.join(aUs.root, "accounts.json");
		writeFileSync(usFile, JSON.stringify({ accounts: [{ name: "work", method: "oauth-personal" }] }));
		const refusal = 'Antigravity account "work" has no sign-in of its own (it would run as default\'s). Run /antigravity login work.';
		const turnOn = (pi: any, id: string) =>
			drive(prov(pi, id).streamSimple({ id: "default", provider: id, api: "antigravity-acp" }, { messages: [user("hi")] }, { sessionId: `t-${id}-${n++}` }));
		await withEnv(aUs.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			const r = await turnOn(pi, "antigravity-work");
			assert.equal(r.msg.stopReason, "error");
			assert.equal(r.msg.errorMessage, refusal);
			assert.deepEqual(fUs.read().filter((m) => m.method === "authenticate"), []);
			const delTool = pi.extensions[0].tools.get("antigravity");
			await assert.rejects(delTool.execute("p1", { task: "x", account: "work" }, undefined, () => {}, { ...pi.ctx, cwd: TMP_ROOT }), { message: refusal });
			const { ctx, notes } = cmdCtx(pi, { input: ["good-code"] });
			await run(pi, "antigravity", "models work", ctx);
			assert.equal(notes.at(-1), refusal);
			await run(pi, "antigravity", "logout work", ctx);
			assert.match(notes.at(-1)!, /has no sign-in of its own: nothing to sign out/);
			assert.deepEqual(fUs.read().filter((m) => m.method === "logout"), []);
			await run(pi, "antigravity", "login work", ctx);
			assert.equal(existsSync(path.join(aUs.root, "profiles", "work", "antigravity-acp", "acp_token.json")), true);
			assert.equal((await turnOn(pi, "antigravity-work")).msg.stopReason, "stop");
			assert.equal(fUs.read().filter((m) => m.authenticatedVia).at(-1).authenticatedVia, "file");
			assert.deepEqual(readJson(usFile).accounts, [{ name: "work", method: "oauth-personal" }]);
		});
		// default marked storage:file with no sign-in refused too
		writeFileSync(usFile, JSON.stringify({ accounts: [{ name: "default", method: "oauth-personal", storage: "file" }] }));
		await withEnv(aUs.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			assert.equal((await turnOn(pi, "antigravity")).msg.errorMessage, 'Antigravity account "default" has no sign-in of its own (it would run as the macOS keychain\'s sign-in). Run /antigravity login.');
		});

		// defaultAccount routing, live update, unknown fallback, and reset on remove
		const fDef = fake();
		const aDef = signedInAccountsEnv({ FAKE_AGY_LOG: fDef.log });
		const defFile = path.join(aDef.root, "accounts.json");
		writeFileSync(defFile, JSON.stringify({ defaultAccount: "work", accounts: [{ name: "work", method: "oauth-personal" }] }));
		mkdirSync(path.join(aDef.root, "profiles", "work", "antigravity-acp"), { recursive: true });
		writeFileSync(path.join(aDef.root, "profiles", "work", "antigravity-acp", "acp_token.json"), "{}");
		await withEnv(aDef.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			const delTool = pi.extensions[0].tools.get("antigravity");
			await delTool.execute("d1", { task: "hello" }, undefined, () => {}, { ...pi.ctx, cwd: TMP_ROOT });
			assert.equal(profArg(fDef.read().filter((m) => m.argv).at(-1)), path.join(aDef.root, "profiles", "work"));
			await delTool.execute("d2", { task: "hello", account: "default" }, undefined, () => {}, { ...pi.ctx, cwd: TMP_ROOT });
			assert.equal(profArg(fDef.read().filter((m) => m.argv).at(-1)), path.join(aDef.root, "profiles", "default"));
			const { ctx, notes } = cmdCtx(pi);
			await run(pi, "antigravity", "models", ctx);
			assert.equal(notes.at(-1), '2 models of the Antigravity account "work" in /model (provider antigravity-work)');
			await run(pi, "antigravity", "status", ctx);
			assert.match(notes.at(-1)!, /- work → antigravity-work .* · 2 models · the default account$/);
			writeFileSync(defFile, JSON.stringify({ defaultAccount: "nope", accounts: [{ name: "work", method: "oauth-personal" }] }));
			await delTool.execute("d3", { task: "hello" }, undefined, () => {}, { ...pi.ctx, cwd: TMP_ROOT });
			assert.equal(profArg(fDef.read().filter((m) => m.argv).at(-1)), path.join(aDef.root, "profiles", "default"));
			writeFileSync(defFile, JSON.stringify({ defaultAccount: "work", accounts: [{ name: "work", method: "oauth-personal" }] }));
			await run(pi, "antigravity", "remove work", ctx);
			assert.equal(readJson(defFile).defaultAccount, undefined);
			await run(pi, "antigravity", "remove default", ctx);
			assert.match(notes.at(-1)!, /The default account stays/);
		});

		// Account removed elsewhere: turn fails immediately without recreating profile or starting agy
		const fRem = fake();
		const aRem = accountsEnv({ FAKE_AGY_LOG: fRem.log });
		mkdirSync(aRem.root, { recursive: true });
		const remFile = path.join(aRem.root, "accounts.json");
		writeFileSync(remFile, JSON.stringify({ accounts: [{ name: "work", method: "gemini-api-key" }] }));
		await withEnv(aRem.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			writeFileSync(remFile, JSON.stringify({ accounts: [] }));
			const r = await drive(prov(pi, "antigravity-work").streamSimple({ id: "default", provider: "antigravity-work", api: "antigravity-acp" }, { messages: [user("hi")] }, { sessionId: "gone", apiKey: "k" }));
			assert.equal(r.msg.errorMessage, 'The Antigravity account "work" was removed');
			assert.equal(existsSync(path.join(aRem.root, "profiles", "work")), false);
			assert.deepEqual(fRem.read().filter((m) => m.argv), []);
		});
	}
	W.hit("inplace_keyring_rider");

	// 6c. Background model probe + claimListing lock + bad cache ignored + thinkingByModel persistence across restarts
	const claimRoot = makeDir("claim-");
	assert.equal(claimListing(claimRoot, "default", 60_000), true);
	assert.equal(claimListing(claimRoot, "default", 60_000), false);
	writeFileSync(path.join(claimRoot, "agy-model-lists.json.lock"), JSON.stringify({ pid: process.pid }));
	assert.equal(claimListing(claimRoot, "work", 60_000), false);
	rmSync(path.join(claimRoot, "agy-model-lists.json.lock"));
	assert.equal(claimListing(claimRoot, "work", 60_000), true);
	assert.deepEqual(readdirSync(claimRoot).filter((x) => x.includes(".tmp-")), []);

	// thinkingByModel persists across noteModels updates & restarts
	const thRoot = makeDir("cache-thinking-");
	noteModels(thRoot, "default", [{ id: "gemini-4-hydrogen", name: "Hydrogen" }, { id: "gemini-4-neon", name: "Neon" }], ["low", "high"], 2);
	noteModelThinking(thRoot, "default", "gemini-4-neon", ["low", "medium", "high", "xhigh"]);
	noteModels(thRoot, "default", [{ id: "gemini-4-hydrogen", name: "Hydrogen" }, { id: "gemini-4-neon", name: "Neon" }], ["low", "high"], 2);
	const cached = cachedModels(thRoot, "default");
	assert.deepEqual(cached?.thinkingByModel, { "gemini-4-neon": ["low", "medium", "high", "xhigh"] });
	const agCached = createAntigravity({ agyPath: AGY, cwd: () => TMP_ROOT, initialModels: cached });
	assert.equal(agCached.models.find((m) => m.id === "gemini-4-neon")?.thinkingLevelMap?.xhigh, "xhigh");
	assert.equal(agCached.models.find((m) => m.id === "gemini-4-hydrogen")?.thinkingLevelMap?.xhigh, null);

	// Background probe refreshes stale (>10m) & never-listed accounts once (SSH_CONNECTION set, no browser), while fresh cache starts no agy
	const fPr = fake();
	const aPr = signedInAccountsEnv({ FAKE_AGY_LOG: fPr.log });
	const ownNever = makeDir("never-listed-");
	mkdirSync(path.join(ownNever, "antigravity-acp"), { recursive: true });
	writeFileSync(path.join(ownNever, "antigravity-acp", "acp_token.json"), "{}");
	writeFileSync(path.join(aPr.root, "accounts.json"), JSON.stringify({ accounts: [{ name: "personal", method: "oauth-personal", dir: ownNever, source: "added" }] }));
	const listsPath = path.join(aPr.root, "agy-model-lists.json");
	writeFileSync(listsPath, JSON.stringify({ default: { models: [{ id: "gemini-old", name: "Old" }], thinking: ["low"], at: Date.now() - 11 * 60_000 } }));
	const probeSettled = async () => {
		for (let i = 0; i < 50 && !PROBE.last; i++) await new Promise((r) => setTimeout(r, 10));
		await PROBE.last;
	};
	await withProbe(() =>
		withEnv(aPr.env, async () => {
			const pi = await loadExtension();
			assert.deepEqual(prov(pi, "antigravity").getModels().map((m: any) => m.id), ["default", "gemini-old"]);
			assert.deepEqual(prov(pi, "antigravity-personal").getModels().map((m: any) => m.id), ["default"]);
			await pi.start();
			await probeSettled();
			assert.deepEqual(prov(pi, "antigravity").getModels().map((m: any) => m.id), ["default", "gemini-3.8-pro", "gemini-3.8-flash"]);
			assert.deepEqual(prov(pi, "antigravity-personal").getModels().map((m: any) => m.id), ["default", "gemini-3.8-pro", "gemini-3.8-flash"]);
			const runs = fPr.read().filter((m) => Array.isArray(m.argv));
			assert.equal(runs.length, 2, "probed stale default + never-listed personal once each");
			for (const r of runs) assert.ok(r.env.SSH_CONNECTION, "background probe never opens browser");
			assert.equal(statSync(listsPath).mode & 0o777, 0o600);
			assert.equal(readJson(path.join(aPr.root, "agy-models.json")).personal.count, 2);
			// Second pi right after sees fresh cache and starts zero agy
			const pi2 = await loadExtension();
			await pi2.start();
			PROBE.last = undefined;
			await probeSettled();
			assert.equal(fPr.read().filter((m) => Array.isArray(m.argv)).length, 2, "fresh cache starts no agy");
		}),
	);
	W.hit("probe_and_cache");

	W.assertAll(["accounts_roundtrip_and_lock", "inplace_keyring_rider", "probe_and_cache"]);
});

test("Antigravity probes and the standalone delegate keep agy's default tools on supported versions", async () => {
	const f = fake();
	const a = signedInAccountsEnv({ FAKE_AGY_LOG: f.log });
	noteAgySeen(a.root, AGY, "1.5.25");
	await withEnv(a.env, async () => {
		const pi = await loadExtension();
		await pi.start();
		try {
			const { ctx } = cmdCtx(pi);
			await run(pi, "antigravity", "status", ctx);
			await run(pi, "antigravity", "models", ctx);
			await pi.extensions[0].tools.get("antigravity").execute("d1", { task: "hello" }, undefined, undefined, ctx);
			assert.deepEqual(f.read().filter((m) => m.method === "session/new").at(-1)!.params.mcpServers, []);
			await run(pi, "antigravity", "logout", ctx);
			const starts = f.read().filter((m) => m.argv);
			assert.equal(starts.length, 4);
			for (const { argv } of starts) {
				assert.ok(!argv.includes("--include-default-customizations=false"));
				assert.ok(!argv.includes("--agent"));
			}
		} finally {
			await pi.fire("session_shutdown");
		}
	});
});

test("normal ACP sessions select deckhand-pi only on managed profiles with known agy 1.5.25+", async () => {
	for (const version of ["1.5.24", "1.5.25", "1.5.30"]) {
		const f = fake();
		const a = signedInAccountsEnv({ FAKE_AGY_LOG: f.log, FAKE_AGY_VERSION: version, FAKE_AGY_STRICT_FLAGS: version === "1.5.24" ? "1" : "0" });
		const unseen = version === "1.5.30";
		if (!unseen) noteAgySeen(a.root, AGY, version);
		const own = path.join(a.home, "own");
		if (unseen) {
			mkdirSync(path.join(own, "antigravity-acp"), { recursive: true });
			writeFileSync(path.join(own, "antigravity-acp", "acp_token.json"), "{}");
			writeFileSync(path.join(a.root, "accounts.json"), JSON.stringify({ accounts: [{ name: "own", method: "oauth-personal", dir: own }] }));
		}
		await withEnv(a.env, async () => {
			const pi = await loadExtension();
			await pi.start();
			try {
				const managed = path.join(a.root, "profiles", "default");
				const checkArgs = (home: string, ...flags: string[]) => {
					const latest = f.read().filter((m) => m.argv).at(-1)!;
					assert.deepEqual(latest.argv, ["acp", "--gemini-dir", home, "--app-data-dir", "antigravity-acp", ...flags]);
				};
				if (unseen) {
					const msg = await extensionConversation(pi).turn("learn the version");
					assert.equal(msg.stopReason, "stop", msg.errorMessage);
					checkArgs(managed);
					assert.equal(seenAgyVersion(a.root, AGY), version);
				}
				const sys = { ...SYS, toolsAdded: [{ name: "todo", description: "Tasks", parameters: {} }] };
				const { msg } = await drive(prov(pi, "antigravity").streamSimple(MODEL, { messages: [sys, user("hello")] }, { sessionId: "managed" }));
				assert.equal(msg.stopReason, "stop", msg.errorMessage);
				if (version === "1.5.24") checkArgs(managed);
				else checkArgs(managed, "--include-default-customizations=false", "--agent", "deckhand-pi");
				const session = f.read().filter((m) => m.method === "session/new").at(-1)!;
				assert.ok(session.params.mcpServers.some((s: any) => s.name === "deckhand-pi"));
				if (unseen) {
					const model = { ...MODEL, provider: "antigravity-own" };
					const { msg } = await drive(prov(pi, model.provider).streamSimple(model, { messages: [SYS, user("hello")] }, { sessionId: "own" }));
					assert.equal(msg.stopReason, "stop", msg.errorMessage);
					checkArgs(own);
					assert.equal(existsSync(path.join(own, "config")), false);
				} else if (version === "1.5.25") {
					// A refused install must not leave a dangling --agent or disable defaults alone.
					const agent = path.join(managed, "config", "agents", "deckhand-pi.md");
					rmSync(agent);
					symlinkSync(path.join(a.home, "missing"), agent);
					const fallback = await extensionConversation(pi).turn("fallback");
					assert.equal(fallback.stopReason, "stop", fallback.errorMessage);
					checkArgs(managed);
					assert.ok(lstatSync(agent).isSymbolicLink());
				}
			} finally {
				await pi.fire("session_shutdown");
			}
		});
	}
});

// ============================================================================
// 7. Passthrough provider: turns, images, thinking/xhigh, drift, hooks, abort,
//    crash, catch-up, /fork, ledger locks, replays/busy, late updates & approvals
// ============================================================================

test("passthrough provider core: turns, images, same-ms timestamps, model/thinking/xhigh/drift, hooks, finding 3/7/8, abort, crash, catch-up, approvals & guards", async () => {
	const W = createWitnesses();

	// 7a. Turns, thinking/plan/text/usage/statuses, steer + image, same-ms timestamps, hooks (onPayload / onProviderStreamEvent), late updates, approvals
	const r = rig();
	try {
		const { events, msg } = await r.turn("hello");
		assert.equal(textOfMsg(msg), "You said: hello (model gemini-3.8-pro, mode default, thinking high, turn 1)");
		assert.equal(thinkingOf(msg), "Thinking about it.\nPlan: [>] Answer\n");
		assert.deepEqual(msg.usage, { input: 1200, output: 80, cacheRead: 300, cacheWrite: 0, totalTokens: 1580, cost: { input: 0, output: 0, cacheRead: 0, cacheWrite: 0, total: 0 } });
		assert.ok(!JSON.stringify(r.f.read()).includes("You are pi") && !JSON.stringify(r.f.read()).includes('"bash"'));
		assert.deepEqual(r.statuses, ["Antigravity: Read README.md", undefined]);

		// Later turn with steer + image on same agy process
		r.messages.push(user("steer A"));
		const t2 = await r.turn("steer B", { images: [{ type: "image", mimeType: "image/png", data: "iVBORw0KGgo=" }] });
		assert.match(textOfMsg(t2.msg), /steer A\nsteer B \[\+1 image\] .*turn 2\)/);
		assert.equal(r.f.read().filter((m) => m.argv).length, 1);

		// Same-ms timestamps get distinct monotonically increasing values
		const st = r.ag.sessions.get("pi-1")!;
		st.produced.at(-1)!.ts = t2.msg.timestamp = Date.now() + 60_000;
		const t3 = await r.turn("three");
		assert.equal(t3.msg.timestamp, t2.msg.timestamp + 1);

		// Finding 8: failed before prompt (unknown model) keeps session; Finding 7: retry after sent failure gets RETRY_NOTE, after unsent does not
		const badMod = await r.turn("bad model", {}, { ...MODEL, id: "no-such-model" });
		assert.equal(badMod.msg.stopReason, "error");
		assert.equal(badMod.msg.responseId, msg.responseId);
		const afterBad = await r.turn("still live");
		assert.equal(afterBad.msg.responseId, msg.responseId);

		const failedSent = await r.turn("refuse this", { keep: false });
		assert.equal(failedSent.msg.stopReason, "error");
		const retried = await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages] }, { sessionId: "pi-1" }));
		r.messages.push(retried.msg);
		assert.deepEqual(r.prompts().at(-1), [{ type: "text", text: RETRY_NOTE }, { type: "text", text: "refuse this" }]);

		// Finding 3: abort during onPayload sends nothing; hooks see/replace payload & stream events
		const ac = new AbortController();
		const abPayload = await r.turn("ab", { keep: false, options: { signal: ac.signal, onPayload: async () => void ac.abort() } });
		assert.equal(abPayload.msg.stopReason, "aborted");
		const streamEvs: any[] = [];
		const hooked = await r.turn("orig", {
			options: {
				onPayload: (p: any) => ({ ...p, prompt: [{ type: "text", text: "replaced-by-hook" }] }),
				onProviderStreamEvent: (e: any) => streamEvs.push(e),
			},
		});
		assert.match(textOfMsg(hooked.msg), /replaced-by-hook/);
		assert.ok(streamEvs.length > 0);

		// Approvals (no UI): allow_once for command, cancel for question
		const perm = await r.turn("permission please");
		assert.equal(textOfMsg(perm.msg), 'permission:{"outcome":{"outcome":"selected","optionId":"allow"}}');
		assert.match(thinkingOf(perm.msg), /^✓ ran: rm -rf build\n/);
		const q = await r.turn("question");
		assert.equal(textOfMsg(q.msg), 'question:{"outcome":{"outcome":"cancelled"}}');

		// Replays refused; busy refused
		const replay = await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages] }, { sessionId: "pi-1" }));
		assert.equal(replay.msg.stopReason, "error");
		const slowAc = new AbortController();
		const slowP = drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("slow")] }, { sessionId: "pi-1", signal: slowAc.signal }));
		const busy = await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("concurrent")] }, { sessionId: "pi-1" }));
		assert.equal(busy.msg.stopReason, "error");
		slowAc.abort();
		await slowP;
		W.hit("core_turns_and_hooks");
	} finally {
		await r.ag.closeAll();
	}

	// 7b. Per-model xhigh thinkingLevelMap + reopen dropped non-default + mid-turn drift + off thinking
	const rTh = rig(
		{ FAKE_AGY_THINKING_LEVELS: "gemini-3.8-pro=low,medium,high,xhigh;gemini-3.8-flash=low,high" },
		{ initialModels: { models: [{ id: "gemini-3.8-pro", name: "Pro" }, { id: "gemini-3.8-flash", name: "Flash" }], thinking: ["low", "medium", "high", "xhigh"] } },
	);
	try {
		const proM = { ...MODEL, id: "gemini-3.8-pro" };
		const flM = { ...MODEL, id: "gemini-3.8-flash" };
		const p1 = await drive(rTh.ag.provider.streamSimple(proM, { messages: [user("hi")] }, { sessionId: "th-1", reasoning: "xhigh" }));
		assert.match(textOfMsg(p1.msg), /model gemini-3\.8-pro, mode default, thinking xhigh/);
		const p2 = await drive(rTh.ag.provider.streamSimple(flM, { messages: [user("hi"), p1.msg, user("fast")] }, { sessionId: "th-1", reasoning: "low" }));
		assert.match(textOfMsg(p2.msg), /model gemini-3\.8-flash, mode default, thinking low/);
		assert.equal(rTh.ag.models.find((m) => m.id === "gemini-3.8-pro")?.thinkingLevelMap?.xhigh, "xhigh");
		assert.equal(rTh.ag.models.find((m) => m.id === "gemini-3.8-flash")?.thinkingLevelMap?.xhigh, null);
		// Drop and reopen on flash keeps pro's xhigh
		const st = rTh.ag.sessions.get("th-1")!;
		await st.agy?.close();
		st.agy = undefined;
		await drive(rTh.ag.provider.streamSimple(flM, { messages: [user("hi"), p1.msg, user("fast"), p2.msg, user("again")] }, { sessionId: "th-1", reasoning: "low" }));
		assert.equal(rTh.ag.models.find((m) => m.id === "gemini-3.8-pro")?.thinkingLevelMap?.xhigh, "xhigh");
	} finally {
		await rTh.ag.closeAll();
	}
	// selectThinking(undefined) sends "off" when offered
	const fOff = fake({ FAKE_AGY_THINKING_LEVELS: "off,low,high" });
	const sOff = await AgySession.open({ agyPath: AGY, cwd: fOff.cwd, env: fOff.env });
	try {
		await sOff.selectThinking(undefined);
		assert.ok(fOff.read().some((m) => m.method === "session/set_config_option" && m.params.configId === "thinking_level" && m.params.value === "off"));
	} finally {
		await sOff.close();
	}
	W.hit("xhigh_and_off");

	// 7c. Mode/model drift (between turns, during turn, sticky mode refusal)
	for (const [what, want] of [["mode", /mode default/], ["model", /model gemini-3\.8-pro/]] as const) {
		const rd = rig({ FAKE_AGY_DRIFT_BETWEEN: what });
		try {
			const pro = { ...MODEL, id: "gemini-3.8-pro" };
			await rd.turn("one", {}, pro);
			const agy = rd.ag.sessions.get("pi-1")!.agy!;
			await waitUntil(() => (what === "mode" ? agy.currentMode === "auto" : agy.currentModel === "gemini-3.8-flash"));
			const two = await rd.turn("two", {}, pro);
			assert.match(textOfMsg(two.msg), want);
		} finally {
			await rd.ag.closeAll();
		}
	}
	const rDur = rig({ FAKE_AGY_DRIFT_DURING: "mode" });
	try {
		const one = await rDur.turn("one");
		assert.match(thinkingOf(one.msg), /Antigravity switched to its auto mode during this turn/);
		assert.match(textOfMsg((await rDur.turn("two")).msg), /mode default/);
	} finally {
		await rDur.ag.closeAll();
	}
	const rStick = rig({ FAKE_AGY_DRIFT_BETWEEN: "mode", FAKE_AGY_DRIFT_STICKY: "1" });
	try {
		await rStick.turn("one");
		await waitUntil(() => rStick.ag.sessions.get("pi-1")!.agy!.currentMode === "auto");
		const two = await rStick.turn("two");
		assert.equal(two.msg.stopReason, "error");
		assert.match(two.msg.errorMessage, /cannot confirm.*default mode/);
	} finally {
		await rStick.ag.closeAll();
	}
	W.hit("drift_guards");

	// 7d. Abort (normal + stubborn kill+resume), mid-turn crash (non-retryable error + resume), finding 2 catch-up text when no resume
	const rAb = rig({}, { cancelWaitMs: 120 });
	try {
		const a1 = (await rAb.turn("hi")).msg;
		const ac = new AbortController();
		rAb.messages.push(user("stubborn"));
		const sp = drive(rAb.ag.provider.streamSimple(MODEL, { messages: [...rAb.messages] }, { sessionId: "pi-1", signal: ac.signal }));
		setTimeout(() => ac.abort(), 50);
		const ab = await sp;
		assert.equal(ab.msg.stopReason, "aborted");
		rAb.messages.push(ab.msg);
		const next = await rAb.turn("back");
		assert.equal(next.msg.responseId, a1.responseId);
		assert.equal(rAb.f.read().filter((m) => m.method === "session/resume").length, 1);

		// Crash mid-turn -> non-retryable error, next turn resumes
		const cr = await rAb.turn("crash");
		assert.equal(cr.msg.stopReason, "error");
		assert.match(cr.msg.errorMessage, /exit code 3/);
		assert.ok(!/overloaded|rate.?limit|server.?error|internal.?error|connection|network|socket|fetch failed|\b5\d\d\b/i.test(cr.msg.errorMessage));
		const afterCr = await rAb.turn("after crash");
		assert.equal(afterCr.msg.responseId, a1.responseId);
	} finally {
		await rAb.ag.closeAll();
	}
	const rNoRes = rig({ FAKE_AGY_NO_RESUME: "1" });
	try {
		await rNoRes.turn("hi");
		await rNoRes.turn("crash");
		const next = await rNoRes.turn("still there?");
		assert.equal(next.msg.stopReason, "stop");
		assert.match(rNoRes.prompts().at(-1)![0].text, /^\[The conversation so far[\s\S]*User: hi/);
	} finally {
		await rNoRes.ag.closeAll();
	}
	W.hit("abort_crash_catchup");

	// 7e. Ledger locks & Finding 1 / Round 2 Findings 2-4: older branch gets new session, latest resumes, failed resume/unconfirmed mode falls back
	const lDir = makeDir("ledger-f1-");
	const rL = rig({}, { ledgerDir: lDir });
	const a1 = (await rL.turn("one")).msg;
	const a2 = (await rL.turn("two")).msg;
	await rL.ag.closeAll();
	const pOld = createAntigravity({ agyPath: FAKE_AGY, cwd: () => rL.f.cwd, env: rL.f.env, ledgerDir: lDir });
	try {
		const older = await drive(pOld.provider.streamSimple(MODEL, { messages: [SYS, rL.messages[1], a1, user("older")] }, { sessionId: "pi-old" }));
		assert.notEqual(older.msg.responseId, a1.responseId);
		assert.match(rL.prompts().at(-1)![0].text, /^\[The conversation so far[\s\S]*User: one/);
	} finally {
		await pOld.closeAll();
	}
	const pLat = createAntigravity({ agyPath: FAKE_AGY, cwd: () => rL.f.cwd, env: rL.f.env, ledgerDir: lDir });
	try {
		const latest = await drive(pLat.provider.streamSimple(MODEL, { messages: [...rL.messages, user("latest")] }, { sessionId: "pi-lat" }));
		assert.equal(latest.msg.responseId, a2.responseId);
	} finally {
		await pLat.closeAll();
	}
	// Round 2 Finding 2: a resume that does not happen (FAKE_AGY_RESUME_FAIL or FAKE_AGY_NO_RESUME) releases the lock so another pi session can resume it
	for (const knob of ["FAKE_AGY_RESUME_FAIL", "FAKE_AGY_NO_RESUME"] as const) {
		const lRel = makeDir(`ledger-rel-${knob}-`);
		const rSeed = rig({}, { ledgerDir: lRel });
		const seedA1 = (await rSeed.turn("one")).msg;
		await rSeed.ag.closeAll();
		const tried = createAntigravity({ agyPath: FAKE_AGY, cwd: () => rSeed.f.cwd, env: { ...rSeed.f.env, [knob]: "1" }, ledgerDir: lRel });
		const other = createAntigravity({ agyPath: FAKE_AGY, cwd: () => rSeed.f.cwd, env: rSeed.f.env, ledgerDir: lRel });
		try {
			const t = await drive(tried.provider.streamSimple(MODEL, { messages: [...rSeed.messages, user("try")] }, { sessionId: "pi-a" }));
			assert.notEqual(t.msg.responseId === seedA1.responseId && t.msg.stopReason === "stop", true, `${knob}: not resumed`);
			const o = await drive(other.provider.streamSimple(MODEL, { messages: [...rSeed.messages, user("other")] }, { sessionId: "pi-b" }));
			assert.equal(o.msg.responseId, seedA1.responseId, `${knob}: session lock released for other pi session`);
		} finally {
			await tried.closeAll();
			await other.closeAll();
		}
	}
	W.hit("ledger_restart_branching");

	W.assertAll(["core_turns_and_hooks", "xhigh_and_off", "drift_guards", "abort_crash_catchup", "ledger_restart_branching"]);
});

// ============================================================================
// 8. Compaction: mid-turn, post-turn, cooldowns, 1.5.18 silent summarizer,
//    1M vs 1MiB, restart resume, extension settings, session_before_compact,
//    agent_settled & usage.agyActual
// ============================================================================

test("mid-turn & post-turn auto-compaction: boundaries, parallel/text-only, aborts, cooldowns, MID_TURN_COMPACTS_MAX, approvals/MCP guards, Esc/timeout & unexpected requests", async () => {
	const W = createWitnesses();

	// 8a. Mid-turn auto-compaction at post-tool boundary, parallel tools wait, text-only never interrupted, compactHighWater cooldown & MID_TURN_COMPACTS_MAX, clear below threshold
	const cmpEvents: any[] = [];
	const r = rig({}, { compactionThreshold: () => 400_000, midTurnSettleMs: 5, onCompacted: (ev: any) => cmpEvents.push(ev) });
	try {
		const m1 = await r.turn("midturn:steps");
		assert.equal(m1.msg.stopReason, "stop");
		assert.match(thinkingOf(m1.msg), /compacted context \(420,000 → 35,000 tokens\)/);
		assert.equal(m1.msg.usage.totalTokens, 85_000);
		assert.equal(cmpEvents.length, 1);

		const par = await r.turn("midturn:parallel");
		assert.equal(par.msg.stopReason, "stop");
		assert.match(textOfMsg(par.msg), /parallel-continued/);

		const txtOnly = await r.turn("midturn:text-only");
		assert.equal(txtOnly.msg.stopReason, "stop");
		assert.equal(textOfMsg(txtOnly.msg), "part1 part2");
		assert.equal(txtOnly.msg.usage.totalTokens, 35_000);
		assert.equal(compactPrompts(r.f).length, 3, "text-only answer finished cleanly then post-turn compacted");
		W.hit("midturn_boundaries");
	} finally {
		await r.ag.closeAll();
	}

	// Mid-turn user abort during /compact, during slow-cancel wait, and cancel watchdog timeout
	{
		const acCmp = new AbortController();
		const rAbCmp = rig(
			{ FAKE_AGY_COMPACT: "slow" },
			{
				compactionThreshold: () => 400_000,
				midTurnSettleMs: 5,
				compactTimeoutMs: 500,
				cancelWaitMs: 200,
				status: (s: string) => {
					if (s === "Antigravity: compacting…") setImmediate(() => acCmp.abort());
				},
			},
		);
		try {
			const res = await rAbCmp.turn("midturn:steps", { options: { signal: acCmp.signal }, keep: false });
			assert.equal(res.msg.stopReason, "aborted", "user abort during mid-turn compact must abort turn");
			assert.equal(compactPrompts(rAbCmp.f).length, 1);
			assert.equal(rAbCmp.prompts().length, 2, "must NEVER send a continuation prompt after user abort");
		} finally {
			await rAbCmp.ag.closeAll();
		}

		const acSlow = new AbortController();
		const rSlow = rig({}, { compactionThreshold: () => 400_000, midTurnSettleMs: 5, cancelWaitMs: 500 });
		let poll: ReturnType<typeof setInterval> | undefined;
		try {
			poll = setInterval(() => {
				if (rSlow.f.read().some((m) => m.midturnEvent === "slow_cancel_received")) {
					clearInterval(poll);
					poll = undefined;
					acSlow.abort();
				}
			}, 5);
			const res = await rSlow.turn("midturn:slow-cancel", { options: { signal: acSlow.signal }, keep: false });
			assert.equal(res.msg.stopReason, "aborted", "user abort during cancel wait must abort turn");
			assert.equal(compactPrompts(rSlow.f).length, 0, "must NEVER run /compact after user abort");
			assert.equal(rSlow.prompts().length, 1, "must NEVER send continuation prompt after user abort");
			assert.ok(rSlow.f.read().some((m) => m.midturnEvent === "slow_cancel_received"));
		} finally {
			if (poll) clearInterval(poll);
			await rSlow.ag.closeAll();
		}

		const rWatch = rig({}, { compactionThreshold: () => 400_000, midTurnSettleMs: 5, cancelWaitMs: 80 });
		try {
			const res = await rWatch.turn("midturn:stubborn-cancel", { keep: false });
			assert.equal(res.msg.stopReason, "error");
			assert.match(res.msg.errorMessage ?? "", /mid-turn compaction cancel/i);
			assert.equal(rWatch.ag.sessions.get("pi-1")?.agy, undefined, "stubborn session dropped");
		} finally {
			await rWatch.ag.closeAll();
		}
	}

	// Mid-turn guards: pending permission approval, parked bridged MCP call (with occupancy > threshold!), and late MCP race
	{
		let confirmCalls = 0;
		const rApp = rig(
			{},
			{
				compactionThreshold: () => 400_000,
				midTurnSettleMs: 5,
				approvals: () => ({
					cwd: process.cwd(),
					hasUI: true,
					readonly: false,
					mode: "ask" as const,
					ui: {
						confirm: async () => {
							confirmCalls++;
							await new Promise((res) => setTimeout(res, 60));
							return true;
						},
					},
				}),
			},
		);
		try {
			const { msg } = await rApp.turn("midturn:approval");
			assert.equal(msg.stopReason, "stop", msg.errorMessage);
			assert.equal(confirmCalls, 1);
			assert.equal(textOfMsg(msg), "approval-continued");
			assert.equal(msg.usage.totalTokens, 70_000);
			assert.deepEqual(rApp.f.read().map((m) => m.midturnEvent).filter(Boolean), ["approval_resolved", "cancelled_after_approval"]);
			assert.equal(compactPrompts(rApp.f).length, 1);
		} finally {
			await rApp.ag.closeAll();
		}

		const sysMcp = { ...SYS, toolsAdded: [{ name: "desk_state", description: "Read desk state", parameters: { type: "object" } }] };
		const gate = path.join(makeDir("aux-gate-"), "parked");
		const rParked = rig({ FAKE_AGY_AUX_GATE: gate }, { compactionThreshold: () => 400_000, midTurnSettleMs: 5 });
		try {
			const msgs = [sysMcp, user("midturn:mcp-parked")];
			const opts = { sessionId: "pi-mcp-parked" };
			const leg1 = await drive(rParked.ag.provider.streamSimple(MODEL, { messages: msgs }, opts));
			assert.equal(leg1.msg.stopReason, "toolUse", leg1.msg.errorMessage);
			writeFileSync(gate, "");
			await waitUntil(() => rParked.f.read().some((m) => m.event === "aux-sent"));
			await new Promise((res) => setTimeout(res, 50));
			assert.equal(methods(rParked.f.read()).filter((m) => m === "session/cancel").length, 0, "must not cancel while bridged MCP call is parked");
			const tc = toolCallsOf(leg1.msg)[0];
			const leg2 = await drive(rParked.ag.provider.streamSimple(MODEL, { messages: [...msgs, leg1.msg, toolResultMsg(tc.id, tc.name, "desk ready")] }, opts));
			assert.equal(leg2.msg.stopReason, "stop", leg2.msg.errorMessage);
			assert.equal(textOfMsg(leg2.msg), "mcp-parked-continued");
			assert.equal(leg2.msg.usage.totalTokens, 65_000);
			assert.deepEqual(rParked.f.read().map((m) => m.midturnEvent).filter(Boolean), ["mcp_resolved", "cancelled_after_mcp"]);
			assert.equal(compactPrompts(rParked.f).length, 1);
		} finally {
			await rParked.ag.closeAll();
		}

		const rLate = rig({}, { compactionThreshold: () => 400_000, midTurnSettleMs: 5 });
		try {
			const done = await drive(rLate.ag.provider.streamSimple(MODEL, { messages: [sysMcp, user("midturn:mcp-late-race")] }, { sessionId: "pi-mcp-late" }));
			assert.equal(done.msg.stopReason, "stop", done.msg.errorMessage);
			assert.equal(textOfMsg(done.msg), "late-race-continued");
			assert.equal(done.msg.usage.totalTokens, 55_000);
			const lateRes = rLate.f.read().find((m) => m.midturnEvent === "late_mcp_result");
			assert.ok(lateRes && lateRes.isError === true);
			assert.match(lateRes.text, /cancelled for auto-compaction/i);
			assert.equal(compactPrompts(rLate.f).length, 1);
		} finally {
			await rLate.ag.closeAll();
		}
		W.hit("midturn_guards");
	}

	// Mid-turn race, cooldown/cap, usage-after-tool, and default-settle batch-gap contract matrix
	const midturnOrder = (f: ReturnType<typeof fake>) =>
		f.read().flatMap((m) => (m.midturnEvent ? [m.midturnEvent] : m.method === "session/cancel" ? ["cancel"] : []));
	const midturnMatrix: {
		prompt: string;
		env?: Record<string, string>;
		opts?: Record<string, any>;
		wantText: string;
		wantTokens?: number;
		wantCompacts?: number;
		wantCancels?: number;
		wantOrder?: string[];
		checkExtra?: (r: ReturnType<typeof rig>) => void;
	}[] = [
		{
			prompt: "midturn:race-end-turn",
			opts: { midTurnSettleMs: 5, cancelWaitMs: 500 },
			wantText: "raced-final-answer",
			wantTokens: 35_000,
			wantCancels: 1,
			checkExtra: (rx) => {
				assert.equal(rx.prompts().length, 2, "no spurious continuation prompt");
				assert.deepEqual(rx.prompts()[1], COMPACT_PROMPT);
			},
		},
		{
			prompt: "midturn:loop-noop",
			env: { FAKE_AGY_COMPACT: "noop" },
			opts: { midTurnSettleMs: 5 },
			wantText: "noop-finished",
			wantCompacts: 1,
			checkExtra: (rx) => assert.deepEqual(rx.f.read().map((m) => m.midturnEvent).filter(Boolean), []),
		},
		{
			prompt: "midturn:loop-max",
			env: { FAKE_AGY_COMPACT: "noop" },
			opts: { midTurnSettleMs: 5 },
			wantText: "max-reached:6",
			wantCancels: 6,
		},
		{
			prompt: "midturn:two-compacts",
			env: { FAKE_AGY_COMPACT: "summarizer" },
			opts: { midTurnSettleMs: 5 },
			wantText: "two-compacts-done",
			wantTokens: 90_000,
			wantCompacts: 2,
		},
		{
			prompt: "midturn:usage-after-tool",
			opts: { midTurnSettleMs: 5 },
			wantText: "usage-after-tool-continued",
			wantTokens: 50_000,
			wantCompacts: 1,
			wantCancels: 1,
		},
		{
			prompt: "midturn:batch-gaps",
			wantText: "batch-gaps-continued",
			wantCompacts: 1,
			wantOrder: ["bg_1_done", "bg_2_done", "bg_3_done", "cancel", "bg_cancelled_after_3"],
		},
		{
			prompt: "midturn:reply-then-batch",
			wantText: "reply-then-batch-continued",
			wantCompacts: 1,
			wantOrder: ["cancel", "rb_cancelled_after-second-batch"],
		},
	];
	for (const mc of midturnMatrix) {
		const rx = rig(mc.env ?? {}, { compactionThreshold: () => 400_000, ...mc.opts });
		try {
			const { msg } = await rx.turn(mc.prompt);
			assert.equal(msg.stopReason, "stop", `${mc.prompt}: ${msg.errorMessage}`);
			assert.equal(textOfMsg(msg), mc.wantText, mc.prompt);
			if (mc.wantTokens !== undefined) assert.equal(msg.usage.totalTokens, mc.wantTokens, mc.prompt);
			if (mc.wantCompacts !== undefined) assert.equal(compactPrompts(rx.f).length, mc.wantCompacts, mc.prompt);
			if (mc.wantCancels !== undefined) assert.equal(methods(rx.f.read()).filter((m) => m === "session/cancel").length, mc.wantCancels, mc.prompt);
			if (mc.wantOrder) assert.deepEqual(midturnOrder(rx.f), mc.wantOrder, mc.prompt);
			mc.checkExtra?.(rx);
		} finally {
			await rx.ag.closeAll();
		}
	}
	W.hit("midturn_matrix");

	// 8b. Post-turn cooldown matrix across noop/no-usage/capacity/error + re-arm at threshold + above-threshold growth wait (auto & manual) + 1M vs 1MiB
	for (const behavior of ["noop", "no-usage", "capacity", "error"]) {
		const rc = rig({ FAKE_AGY_COMPACT: behavior }, { compactionThreshold: () => 400_000 });
		try {
			const init = await rc.turn("occupancy:410000");
			assert.equal(init.msg.usage.totalTokens, 410_000);
			await rc.turn("occupancy:429999");
			assert.equal(compactPrompts(rc.f).length, 1);
			const retried = await rc.turn("occupancy:430000");
			assert.equal(compactPrompts(rc.f).length, 2);
			const man = await rc.ag.compact("pi-1", MODEL.id, retried.msg);
			assert.equal(man.status, behavior === "noop" || behavior === "error" ? behavior : "unverified");
			assert.equal(compactPrompts(rc.f).length, 3);
		} finally {
			await rc.ag.closeAll();
		}
	}
	// Re-arm after dropping to threshold + 1M vs 1 MiB (1,048,576) + manual refuses older branch after failed turn
	const rRe = rig({ FAKE_AGY_COMPACT: "noop" }, { compactionThreshold: () => 400_000 });
	try {
		await rRe.turn("occupancy:410000");
		await rRe.turn("occupancy:400000");
		await rRe.turn("occupancy:401000");
		assert.equal(compactPrompts(rRe.f).length, 2);
		const tip = rRe.messages.at(-1)!;
		await rRe.turn("refuse", { keep: false });
		assert.equal((await rRe.ag.compact("pi-1", MODEL.id, tip)).status, "no-session");
	} finally {
		await rRe.ag.closeAll();
	}
	const rMiB = rig({}, { compactionThreshold: (_id: string, win: number) => win - 600_000 });
	try {
		const { msg } = await rMiB.turn("occupancy:429070/1048576", {}, { ...MODEL, contextWindow: 1_000_000 });
		assert.equal(msg.usage.totalTokens, 35_000);
		assert.match(thinkingOf(msg), /compacted context \(429,070 → 35,000 tokens\)/);
	} finally {
		await rMiB.ag.closeAll();
	}
	W.hit("cooldowns_and_1mib");

	// 8c. Esc / timeout (slow & stubborn) cancels only maintenance & preserves answer; unexpected permission/question declined
	for (const { behavior, esc } of [{ behavior: "slow", esc: true }, { behavior: "slow", esc: false }, { behavior: "stubborn", esc: false }]) {
		const ac = new AbortController();
		const rt = rig({ FAKE_AGY_COMPACT: behavior }, {
			compactionThreshold: () => 400_000,
			compactTimeoutMs: 100,
			cancelWaitMs: 80,
			status: (s: string) => {
				if (esc && s === "Antigravity: compacting…") setImmediate(() => ac.abort());
			},
		});
		try {
			const { msg } = await rt.turn("occupancy:410000", { options: { signal: ac.signal } });
			assert.equal(msg.stopReason, "stop");
			assert.equal(msg.usage.totalTokens, 410_000);
			assert.equal(!!rt.ag.sessions.get("pi-1")!.agy, behavior !== "stubborn");
			const next = await rt.turn("occupancy:410001");
			assert.equal(next.msg.responseId, msg.responseId);
			assert.equal(compactPrompts(rt.f).length, 1);
		} finally {
			await rt.ag.closeAll();
		}
	}
	for (const behavior of ["permission", "question-request", "question"]) {
		const rp = rig({ FAKE_AGY_COMPACT: behavior }, { compactTimeoutMs: 400, cancelWaitMs: 80, approvals: () => assert.fail("no normal approvals in compact") });
		try {
			const { msg } = await rp.turn("occupancy:410000");
			assert.equal((await rp.ag.compact("pi-1", MODEL.id, msg)).status, "error", behavior);
		} finally {
			await rp.ag.closeAll();
		}
	}
	W.hit("esc_timeout_and_decline");

	W.assertAll(["midturn_boundaries", "midturn_guards", "midturn_matrix", "cooldowns_and_1mib", "esc_timeout_and_decline"]);
});

test("agy 1.5.18 silent summarizer compaction, extension settings/session_before_compact, agent_settled, usage.agyActual & headless vs TUI usage", async (t) => {
	const W = createWitnesses();

	// 9a. 1.5.18 silent checkpoint summarizer (auto & manual, slightly below, thoughts-in-total, noop on chat/tool/small-mismatch, silent unverified)
	for (const [behavior, wantStatus, occ] of [
		["summarizer", "compacted", "occupancy:410000"],
		["summarizer-below", "compacted", "occupancy:410000"],
		["summarizer-thoughts", "compacted", "occupancy:410000"],
		["summarizer-chat", "noop", "occupancy:495441/1048576"],
		["summarizer-tool", "noop", "occupancy:495441/1048576"],
		["summarizer-small-noop", "noop", "occupancy:495441/1048576"],
		["no-usage", "unverified", "occupancy:410000"],
	] as const) {
		const rs = rig({ FAKE_AGY_COMPACT: behavior });
		try {
			const { msg } = await rs.turn(occ);
			const man = await rs.ag.compact("pi-1", MODEL.id, msg, undefined, { contextWindow: 1_000_000 });
			assert.equal(man.status, wantStatus, `summarizer behavior=${behavior}`);
		} finally {
			await rs.ag.closeAll();
		}
	}
	// Restart resume manual compact when resume emits used:0
	const resLed = makeDir("res-cmp-");
	const r1 = rig({}, { ledgerDir: resLed });
	const tip = (await r1.turn("occupancy:410000")).msg;
	await r1.ag.closeAll();
	const r2 = rig({ FAKE_AGY_RESUME_ZERO_USAGE: "1" }, { ledgerDir: resLed });
	try {
		const man = await r2.ag.compact("pi-1", MODEL.id, tip);
		assert.equal(man.status, "compacted");
		assert.ok(r2.f.read().some((m) => m.method === "session/resume"));
	} finally {
		await r2.ag.closeAll();
	}
	W.hit("summarizer_1518");

	// 9b. usage.agyActual rides on next reply once, summary tokens on summary entry only
	const rU = rig({}, { compactionThreshold: () => 400_000 });
	try {
		const { msg } = await rU.turn("occupancy:410000");
		assert.deepEqual(msg.usage.agyActual, { input: 1600, output: 140, cacheRead: 50_300, cacheWrite: 0 });
		await rU.ag.compact("pi-1", MODEL.id, msg);
		const sum = await summaryOf(rU);
		assert.deepEqual([sum.msg.usage.input, sum.msg.usage.output, sum.msg.usage.agyActual], [9_000, 700, undefined]);
		const next = await rU.turn("next");
		assert.deepEqual(next.msg.usage.agyActual, { input: 1600, output: 140, cacheRead: 50_300, cacheWrite: 0 });
		const plain = await rU.turn("plain");
		assert.equal(plain.msg.usage.agyActual, undefined);
		W.hit("usage_agyActual");
	} finally {
		await rU.ag.closeAll();
	}

	// 9c. Extension settings (enabled, reserveTokens, modelOverrides, PI_CODING_AGENT_DIR & trusted project settings) + headless vs TUI usage
	const fSet = fake();
	const aSet = signedInAccountsEnv({ FAKE_AGY_LOG: fSet.log });
	let compCfg = { enabled: false, reserveTokens: 600_000, modelOverrides: { "antigravity/default": { reserveTokens: 500_000 } } };
	await withEnv(aSet.env, async () => {
		const pi = await loadExtension(() => ({ compaction: compCfg }));
		await pi.start();
		try {
			const { turn } = extensionConversation(pi);
			assert.equal((await turn("occupancy:530000")).usage.totalTokens, 530_000);
			compCfg.enabled = true;
			assert.equal((await turn("occupancy:410000")).usage.totalTokens, 410_000);
			assert.equal((await turn("occupancy:510000")).usage.totalTokens, 35_000);
			compCfg = { ...compCfg, modelOverrides: {} as any };
			assert.equal((await turn("occupancy:410000")).usage.totalTokens, 35_000);
		} finally {
			await pi.fire("session_shutdown");
		}
	});
	// Extension without getSettings reads PI_CODING_AGENT_DIR and only applies trusted repo .pi/settings.json
	{
		const fTr = fake();
		const aTr = signedInAccountsEnv({ FAKE_AGY_LOG: fTr.log, PI_CODING_AGENT_DIR: "~/alternate-agent" });
		const project = path.join(aTr.home, "project");
		mkdirSync(path.join(project, ".pi"), { recursive: true });
		mkdirSync(path.join(aTr.home, "alternate-agent"));
		writeFileSync(path.join(aTr.home, "alternate-agent", "settings.json"), JSON.stringify({ compaction: { reserveTokens: 600_000 } }));
		writeFileSync(path.join(project, ".pi", "settings.json"), JSON.stringify({ compaction: { reserveTokens: 700_000 } }));
		await withEnv(aTr.env, async () => {
			const pi = await loadExtension();
			let trusted = false;
			Object.assign(pi.ctx, { cwd: project, isProjectTrusted: () => trusted });
			await pi.start();
			try {
				const { turn } = extensionConversation(pi);
				assert.equal((await turn("occupancy:390000")).usage.totalTokens, 390_000, "untrusted project settings ignored");
				assert.equal((await turn("occupancy:410000")).usage.totalTokens, 35_000, "user PI_CODING_AGENT_DIR settings applied");
				trusted = true;
				assert.equal((await turn("occupancy:390000")).usage.totalTokens, 35_000, "trusted project settings applied");
			} finally {
				await pi.fire("session_shutdown");
			}
		});
	}
	// Headless (hasUI:false) bounds input+cacheRead; interactive (hasUI:true) keeps cumulative totals
	for (const hasUI of [false, true]) {
		const fu = fake();
		await withEnv(signedInAccountsEnv({ FAKE_AGY_LOG: fu.log }).env, async () => {
			const pi = await loadExtension();
			pi.ctx.hasUI = hasUI;
			await pi.start();
			try {
				const msg = await extensionConversation(pi).turn("usage-update");
				assert.equal(msg.usage.totalTokens, 184_000);
				if (hasUI) assert.equal(msg.usage.cacheRead, 14_862_409);
				else assert.equal(msg.usage.input + msg.usage.cacheRead, 184_000);
			} finally {
				await pi.fire("session_shutdown");
			}
		});
	}
	W.hit("ext_settings_and_ui_usage");

	// 9d. /antigravity compact, session_before_compact (manual behaviors, anchor cut, abort, threshold print/json) & agent_settled (mid-turn, transcript outgrew, overlapping, /tree)
	const fExt = fake();
	await withEnv(signedInAccountsEnv({ FAKE_AGY_LOG: fExt.log }).env, async () => {
		const pi = await loadExtension(() => ({ compaction: { enabled: true, reserveTokens: 600_000 } }));
		await pi.start();
		try {
			const { ctx, notes, branch, turn, calls, older, settled, handler } = settledConversation(pi);
			const h = handler("session_before_compact");
			// No live session
			await run(pi, "antigravity", "compact", ctx);
			assert.match(notes.at(-1)!, /No live Antigravity session/);
			assert.equal(await h({ reason: "manual", preparation: { firstKeptEntryId: "e0", tokensBefore: 10 }, signal: new AbortController().signal }, ctx), undefined);

			// Live session: mid-turn compaction -> small transcript skips, grown transcript triggers 1 attempt, overlapping run followed, /tree dropped
			await turn("midturn:steps");
			await settled();
			assert.equal(calls.length, 0, "too small transcript");
			older.push({ role: "user", content: "z".repeat(200_000) });
			await turn("midturn:steps");
			await settled(true);
			assert.equal(calls.length, 0, "aborted run skipped");
			await settled();
			assert.equal(calls.length, 1);
			await settled();
			assert.equal(calls.length, 1, "not while one runs");
			// Overlapping mid-turn compaction while pi compacts
			assert.equal(await h({ reason: "manual", branchEntries: [...branch], preparation: { firstKeptEntryId: branch.at(-1)!.id, tokensBefore: 85_000, messagesToSummarize: [user("old")] }, signal: new AbortController().signal }, ctx), undefined);
			await turn("midturn:steps");
			calls[0].onComplete({ estimatedTokensAfter: 30_000 });
			await settled();
			assert.equal(calls.length, 2, "overlapping run followed");
			calls[1].onComplete({ estimatedTokensAfter: 30_000 });

			// Print/json threshold cancels
			ctx.mode = "json";
			assert.deepEqual(await h({ reason: "threshold", branchEntries: [...branch], preparation: { firstKeptEntryId: branch.at(-1)!.id, tokensBefore: 35_000 }, signal: new AbortController().signal }, ctx), { cancel: true });
			ctx.mode = "tui";

			// Transcript outgrew threshold even with small agy context -> pi compacts once until it grows
			older.push({ role: "assistant", content: [{ type: "text", text: "x".repeat(1_700_000) }] });
			await turn("occupancy:30000");
			await settled();
			assert.equal(calls.length, 3);
			calls[2].onError(new Error("Summarization failed"));
			await turn("next");
			await settled();
			assert.equal(calls.length, 3, "no retry until transcript grows");
			W.hit("settled_and_before_compact");
		} finally {
			await pi.fire("session_shutdown");
		}
	});

	// Manual session_before_compact behavior matrix (shrink, noop, error, slow timeout) + anchor-drop skip
	for (const behavior of ["shrink", "error", "noop", "slow"]) {
		const fm = fake();
		await withEnv(signedInAccountsEnv({ FAKE_AGY_LOG: fm.log, FAKE_AGY_COMPACT: behavior }).env, async () => {
			const pi = await loadExtension();
			await pi.start();
			try {
				const [h] = pi.extensions[0].handlers.get("session_before_compact");
				const { ctx, branch, turn } = extensionConversation(pi);
				await turn("occupancy:410000");
				const ans = branch.at(-1)!;
				const shell = { type: "message", id: "shell", message: { role: "bashExecution", command: "echo hi", output: "hi" } };
				branch.push(shell);
				assert.equal(await h({ reason: "manual", branchEntries: [...branch], preparation: { firstKeptEntryId: shell.id, tokensBefore: 410_000 }, signal: new AbortController().signal }, ctx), undefined);
				assert.equal(compactPrompts(fm).length, 0, "skipped when cut drops anchor");
				if (behavior === "slow") {
					const origTo = globalThis.setTimeout;
					t.mock.method(globalThis, "setTimeout", (fn: () => void, ms: number) => origTo(fn, ms === 90_000 ? 50 : ms));
				}
				const res = await h({ reason: "manual", branchEntries: [...branch], preparation: { firstKeptEntryId: ans.id, tokensBefore: 410_000 }, signal: new AbortController().signal }, ctx);
				assert.equal(compactPrompts(fm).length, 1);
				if (behavior === "shrink") assert.equal(res, undefined);
				else assert.deepEqual(res, { cancel: true });
				t.mock.restoreAll();
			} finally {
				await pi.fire("session_shutdown");
			}
		});
	}
	W.hit("manual_before_compact_matrix");

	W.assertAll(["summarizer_1518", "usage_agyActual", "ext_settings_and_ui_usage", "settled_and_before_compact", "manual_before_compact_matrix"]);
});

// ============================================================================
// 9. Pi summaries (no-pi + real piCompaction when installed)
// ============================================================================

test("pi's summaries: fresh session & usage, error/empty/tool/question/decline fail fast, Esc during start, silence/cap timeouts, failed token carry-over, boundSummaryPrompt & extension no-tools launch", async (t) => {
	const W = createWitnesses();

	// 9a. Happy path + error/empty + tool/question/refused fail fast with agy stopped
	const r = rig();
	try {
		await r.turn("hello");
		const sum = await summaryOf(r, { cacheRetention: "none", reasoning: "low" });
		assertStreamContract(sum.events, sum.msg, { allowToolCalls: false });
		assert.equal(sum.msg.stopReason, "stop");
		assert.match(textOfMsg(sum.msg), /^## Goal\nSummary of \d+ chars$/);
		assert.deepEqual([sum.msg.usage.input, sum.msg.usage.output], [9_000, 700]);
		await waitUntil(() => methods(r.f.read()).includes("session/close"));
		const next = await r.turn("next");
		assert.equal(next.msg.usage.agyActual, undefined);
	} finally {
		await r.ag.closeAll();
	}

	for (const how of ["error", "empty", "refused-cancel", "refused-text", "question", "tool"]) {
		const rx = rig({ FAKE_AGY_SUMMARY: how }, QUICK_CLOSE);
		try {
			const { events, msg } = await summaryOf(rx);
			assertStreamContract(events, msg, { allowToolCalls: false });
			assert.equal(msg.stopReason, "error", how);
			assert.equal(textOfMsg(msg), "");
			const pid = rx.f.read().find((m) => m.argv)?.pid;
			if (pid) assert.ok(await untilGone(pid), `${how} stopped agy`);
		} finally {
			killFakes(rx.f);
			await rx.ag.closeAll();
		}
	}
	W.hit("summary_outcomes");

	// 9b. Esc during start ends promptly without sending session/prompt or waiting for cancelWaitMs, and stops agy
	const rEsc = rig({ FAKE_AGY_SUMMARY: "stall" }, { ...QUICK_CLOSE, cancelWaitMs: 2 * HANG_MS });
	try {
		const ac = new AbortController();
		setTimeout(() => ac.abort(), 5);
		const t0 = Date.now();
		const res = await summaryOf(rEsc, { signal: ac.signal });
		assert.equal(res.msg.stopReason, "aborted");
		assert.ok(Date.now() - t0 < HANG_MS);
		assert.ok(await until(() => rEsc.f.read().some((m) => m.argv) && rEsc.f.read().filter((m) => m.argv).every((m) => !pidAlive(m.pid))), "summary agy stopped");
		assert.equal(methods(rEsc.f.read()).includes("session/prompt"), false, "pi's prompt never sent");
	} finally {
		killFakes(rEsc.f);
		await rEsc.ag.closeAll();
	}
	// Esc after the summary prompt has actually reached agy, even without Pi's optional SDK.
	const stalled = rig({ FAKE_AGY_SUMMARY: "stall" }, QUICK_CLOSE);
	try {
		const ac = new AbortController();
		const pending = summaryOf(stalled, { signal: ac.signal });
		const pid = await summaryAgy(stalled.f);
		ac.abort();
		const outcome = await settlesWithin(pending, HANG_MS);
		assert.ok(outcome !== "hung" && "ok" in outcome);
		assert.equal((await pending).msg.stopReason, "aborted");
		assert.ok(await untilGone(pid));
		assert.ok(methods(stalled.f.read()).includes("session/cancel"));
	} finally {
		killFakes(stalled.f);
		await stalled.ag.closeAll();
	}
	W.hit("summary_esc");

	// 9b2. Silence timeout resets on each update within 4x overall cap (trickle:2 succeeds, trickle:5:stall hits overall cap)
	for (const how of ["trickle:2", "trickle:5:stall"] as const) {
		let elapsed = 0;
		let arming = false;
		let firedAt: number | undefined;
		const reachedCap = Promise.withResolvers<void>();
		const onClock = <T>(runFn: () => T) => {
			arming = true;
			try {
				return runFn();
			} finally {
				arming = false;
			}
		};
		const armed: number[] = [];
		const pending = new Map<() => void, number>();
		const now = Date.now;
		const origTimeout = globalThis.setTimeout;
		const origClear = globalThis.clearTimeout;
		const origOpen = AgySession.open;
		t.mock.method(Date, "now", () => (arming ? elapsed : now()));
		t.mock.method(globalThis, "setTimeout", (fn: (...args: any[]) => void, ms: number, ...args: any[]) => {
			if (!arming || ms > 1000) return origTimeout(fn, ms, ...args);
			const handle = () => fn(...args);
			armed.push(elapsed + ms);
			pending.set(handle, elapsed + ms);
			return handle;
		});
		t.mock.method(globalThis, "clearTimeout", (timer: any) => {
			if (!pending.delete(timer)) origClear(timer);
		});
		t.mock.method(AgySession, "open", (o: Parameters<typeof origOpen>[0]) =>
			origOpen({
				...o,
				onUpdate: (p) => {
					if (p?.update?.sessionUpdate === "available_commands_update") return void o.onUpdate?.(p);
					onClock(() => o.onUpdate?.(p));
					elapsed += 900;
					for (const [fire, due] of pending) {
						if (due > elapsed) continue;
						pending.delete(fire);
						firedAt = due;
						fire();
					}
					if (elapsed >= 4000) reachedCap.resolve();
				},
			}),
		);
		const cap = how.endsWith(":stall");
		const rTr = rig({ FAKE_AGY_SUMMARY: how }, { ...QUICK_CLOSE, compactTimeoutMs: 1000 });
		try {
			const output = settlesWithin(onClock(() => summaryOf(rTr)), HANG_MS);
			if (cap) {
				await Promise.race([output, reachedCap.promise]);
				assert.equal(firedAt, 4000, "overall cap, not silence");
			}
			const result: any = await output;
			assert.notEqual(result, "hung");
			assert.ifError(result.err);
			const { msg } = result.ok;
			if (cap) {
				assert.deepEqual(armed, [1000, 1000, 1900, 2800, 3700, 4000]);
				assert.deepEqual([msg.stopReason, msg.errorMessage], ["error", "Antigravity could not write pi's summary: no answer within 4 s"]);
			} else {
				assert.equal(msg.stopReason, "stop", msg.errorMessage);
				assert.match(textOfMsg(msg), /^part 1\. part 2\. ## Goal/);
				assert.deepEqual(armed, [1000, 1000, 1900, 2800]);
				assert.equal(firedAt, undefined);
			}
			assert.equal(pending.size, 0, "summary deadline cleared");
			assert.ok(await untilGone(await summaryAgy(rTr.f)), "summary agy stopped");
			assert.equal(methods(rTr.f.read()).includes("session/cancel"), cap);
		} finally {
			t.mock.restoreAll();
			killFakes(rTr.f);
			await rTr.ag.closeAll();
		}
	}

	// 9b3. Failed summary token carry-over rides on next turn's usage.agyActual
	const rCarry = rig({ FAKE_AGY_SUMMARY: "empty" });
	try {
		await rCarry.turn("hello");
		assert.equal((await summaryOf(rCarry)).msg.stopReason, "error");
		const next = await rCarry.turn("next");
		assert.deepEqual(next.msg.usage.agyActual, { input: 1200 + 9_000, output: 80 + 700, cacheRead: 300, cacheWrite: 0 });
	} finally {
		await rCarry.ag.closeAll();
	}
	W.hit("summary_timeouts_and_carryover");

	// 9c. boundSummaryPrompt keeps conversation's end (pi's markers) when prompt exceeds half window
	const bigConv = `<conversation>\n[User]: ${"A".repeat(400_000)}\n\n[User]: TAIL_MARKER_KEEP\n</conversation>\n\nSummarize.`;
	const bounded = boundSummaryPrompt(bigConv, 100_000);
	assert.ok(bounded.length < bigConv.length);
	assert.match(bounded, /TAIL_MARKER_KEEP/);
	assert.match(bounded, /<conversation>/);
	W.hit("bound_summary_prompt");

	// 9d. Extension summary runs agy with no-tools launch
	const fNoTools = fake();
	await withEnv(signedInAccountsEnv({ FAKE_AGY_LOG: fNoTools.log }).env, async () => {
		const pi = await loadExtension();
		await pi.start();
		try {
			const { ctx, turn } = extensionConversation(pi);
			await turn("hello");
			const s = await drive(prov(pi, "antigravity").streamSimple(ctx.model, { messages: SUMMARY_REQUEST }, { sessionId: "x" }));
			assert.equal(s.msg.stopReason, "stop");
			const starts = fNoTools.read().filter((m) => m.argv);
			assert.equal(starts.length, 2);
			assert.ok(!starts[0].argv.includes("--include-default-customizations=false"));
			assert.deepEqual(starts[1].argv.slice(-3), ["--include-default-customizations=false", "--agent", DECKHAND_NOTOOLS_AGENT_NAME]);
			W.hit("ext_notools_summary");
		} finally {
			await pi.fire("session_shutdown");
		}
	});

	W.assertAll(["summary_outcomes", "summary_esc", "summary_timeouts_and_carryover", "bound_summary_prompt", "ext_notools_summary"]);
});

test("pi's real compact(): fails fast on tool/question/refused, honors Esc abort, and bounds large conversation prompts", { skip: NO_PI }, async () => {
	for (const how of ["tool", "question", "refused-cancel", "refused-text"]) {
		const r = rig({ FAKE_AGY_SUMMARY: how }, QUICK_CLOSE);
		try {
			await assert.rejects(() => piCompact(r.ag, PI_CONVERSATION()));
		} finally {
			killFakes(r.f);
			await r.ag.closeAll();
		}
	}
	const rAbort = rig({ FAKE_AGY_SUMMARY: "stall" }, QUICK_CLOSE);
	try {
		const ac = new AbortController();
		const p = piCompact(rAbort.ag, PI_CONVERSATION(), ac.signal);
		const pid = await summaryAgy(rAbort.f);
		ac.abort();
		const out = await settlesWithin(p, HANG_MS);
		assert.notEqual(out, "hung", "pi's compaction ends on abort");
		assert.ok(await untilGone(pid), "summary agy stopped");
		assert.ok(methods(rAbort.f.read()).includes("session/cancel"));
	} finally {
		killFakes(rAbort.f);
		await rAbort.ag.closeAll();
	}
});

// ============================================================================
// 10. agy 1.5.25 upgrades: session/fork, -32002 recovery, idle reaper, Fix 1–4
// ============================================================================

test("agy 1.5.25 upgrades: session/fork, -32002 & same-id fallbacks, idle reaper, Fix 1 (busy/claim/TOCTOU), Fix 2 (killAll mid-close), Fix 3 (failedSent reset) & Fix 4 (DECKHAND_NO_TOOLS version gate)", async (t) => {
	const W = createWitnesses();
	assert.equal(RESOURCE_NOT_FOUND, -32002);
	assert.equal(DEFAULT_IDLE_TIMEOUT_MS, 15 * 60_000);
	const wait = (ms: number) => new Promise((r) => setTimeout(r, ms));

	// 10a. Live /fork while parent holds lock -> native session/fork, own MCP bridge, no catchUpText, /tree jump-back uses new
	{
		const ledgerDir = makeDir("fork-live-");
		const r = rig({ FAKE_AGY_NO_SYSPROMPT: "1" }, { ledgerDir });
		const sysWithTool = { role: "system", content: "Custom fork inst.", toolsAdded: [{ name: "desk_state", description: "State", parameters: { type: "object" } }] };
		const runTurn = (key: string, msgs: any[]) => drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: key }));
		try {
			const m1 = [sysWithTool, user("one")];
			const a1 = (await runTurn("pi-parent", m1)).msg;
			const m2 = [...m1, a1, user("two")];
			const a2 = (await runTurn("pi-parent", m2)).msg;
			const parentId = a2.responseId;

			const forked = (await runTurn("pi-fork", [...m2, a2, user("forked follow-up")])).msg;
			assert.notEqual(forked.responseId, parentId);
			assert.match(textOfMsg(forked), /turn 3\)/);
			const log = r.f.read();
			const forkReq = log.find((m) => m.method === "session/fork");
			assert.equal(forkReq?.params.sessionId, parentId);
			assert.equal(forkReq?.params.mcpServers[0]?.name, "deckhand-pi");
			assert.deepEqual(log.filter((m) => m.method === "session/prompt" && m.params.sessionId === forked.responseId)[0].params.prompt, [{ type: "text", text: "forked follow-up" }]);
			assert.equal(fileLedger(ledgerDir).read(forked.responseId)?.length, 3);
			assert.equal((await runTurn("pi-parent", [...m2, a2, user("three")])).msg.responseId, parentId);

			// /tree jump-back to a1 uses session/new + catchUpText, never session/fork
			const forksBefore = r.f.read().filter((m) => m.method === "session/fork").length;
			const jumped = (await runTurn("pi-tree-back", [sysWithTool, user("one"), a1, user("branched early")])).msg;
			assert.equal(r.f.read().filter((m) => m.method === "session/fork").length, forksBefore);
			assert.ok(r.f.read().filter((m) => m.method === "session/prompt" && m.params.sessionId === jumped.responseId)[0].params.prompt.some((b: any) => /\[The conversation so far/.test(b.text)));
			W.hit("live_fork");
		} finally {
			await r.ag.closeAll();
		}
	}

	// 10b. Fallback matrix: FAKE_AGY_NO_FORK, -32002 on resume, -32002 on fork, buggy same-id fork
	for (const [label, extraEnv, isResume] of [
		["no_fork", { FAKE_AGY_NO_FORK: "1" }, false],
		["fork_32002", { FAKE_AGY_FORK_NOT_FOUND: "1" }, false],
		["fork_same_id", { FAKE_AGY_FORK_SAME_ID: "1" }, false],
		["resume_32002", { FAKE_AGY_RESUME_NOT_FOUND: "1" }, true],
	] as const) {
		const ledgerDir = makeDir(`fb-${label}-`);
		if (isResume) {
			const r1 = rig({}, { ledgerDir });
			const a1 = (await r1.turn("first")).msg;
			await r1.ag.closeAll();
			const r2 = rig(extraEnv, { ledgerDir });
			try {
				const res = (await drive(r2.ag.provider.streamSimple(MODEL, { messages: [...r1.messages, user("after")] }, { sessionId: "pi-2" }))).msg;
				assert.notEqual(res.responseId, a1.responseId);
				assert.match(r2.prompts().at(-1)![0].text, /^\[The conversation so far[\s\S]*User: first/);
			} finally {
				await r2.ag.closeAll();
			}
		} else {
			const r = rig(extraEnv, { ledgerDir });
			try {
				const a1 = (await r.turn("parent")).msg;
				const res = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("child")] }, { sessionId: "pi-fork" }))).msg;
				assert.notEqual(res.responseId, a1.responseId);
				assert.match(r.prompts().at(-1)![0].text, /^\[The conversation so far[\s\S]*User: parent/);
			} finally {
				await r.ag.closeAll();
			}
		}
	}
	W.hit("fork_resume_fallbacks");

	// 10c. Idle session reaper: closes idle agy, transparently resumes with MCP bridge, skips busy/waiting/no-resume, awaits mid-idle-close, Fix 2 killAll mid-close
	{
		const ledgerDir = makeDir("idle-reap-");
		const r = rig({}, { ledgerDir, idleTimeoutMs: 50 });
		const sysWithTool = { role: "system", content: "You are pi.", toolsAdded: [{ name: "desk_state", description: "State", parameters: { type: "object" } }] };
		try {
			const m1 = [sysWithTool, user("hello idle")];
			const t1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: m1 }, { sessionId: "pi-idle" }))).msg;
			const st = r.ag.sessions.get("pi-idle")!;
			await waitUntil(() => !st.agy && !st.closingAgy && r.f.read().some((m) => m.method === "session/close"));
			const t2 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...m1, t1, user("back")] }, { sessionId: "pi-idle" }))).msg;
			assert.equal(t2.responseId, t1.responseId);
			assert.equal(r.f.read().find((m) => m.method === "session/resume")?.params.mcpServers.length, 1);
		} finally {
			await r.ag.closeAll();
		}
		// Never reaped when waitingForQuestion or FAKE_AGY_NO_RESUME
		for (const [env, promptText] of [[{}, "askq"], [{ FAKE_AGY_NO_RESUME: "1" }, "hello"]] as const) {
			const rn = rig(env, { idleTimeoutMs: 40 });
			try {
				await rn.turn(promptText);
				await wait(90);
				assert.ok(rn.ag.sessions.get("pi-1")?.agy?.conn.alive);
			} finally {
				await rn.ag.closeAll();
			}
		}
		// Prompt arriving mid-idle-close awaits closingAgy cleanly; Fix 2: killAll synchronously kills mid-close process
		const rRace = rig({ FAKE_AGY_CLOSE_DELAY_MS: "300" }, { ledgerDir: makeDir("idle-race-"), idleTimeoutMs: 40 });
		try {
			const t1 = await rRace.turn("before close");
			const st = rRace.ag.sessions.get("pi-1")!;
			await waitUntil(() => !st.agy && !!st.closingAgy);
			const t2 = await rRace.turn("arrived mid-close");
			assert.equal(t2.msg.responseId, t1.msg.responseId);
			const log = rRace.f.read();
			const closedIdx = log.findIndex((m) => m.event === "session_closed");
			const resumeIdx = log.findIndex((m) => m.method === "session/resume");
			assert.ok(closedIdx >= 0 && closedIdx < resumeIdx, `expected session_closed (${closedIdx}) before session/resume (${resumeIdx})`);
		} finally {
			await rRace.ag.closeAll();
		}
		const rKill = rig({ FAKE_AGY_CLOSE_DELAY_MS: "5000" }, { idleTimeoutMs: 40 });
		try {
			await rKill.turn("delayed close");
			const st = rKill.ag.sessions.get("pi-1")!;
			await waitUntil(() => !st.agy && !!st.closingAgy && (st.closingAgys?.size ?? 0) === 1);
			const pid: number = ([...st.closingAgys!][0].conn as any).child.pid;
			const kill = t.mock.method(process, "kill");
			rKill.ag.killAll();
			const sent = kill.mock.calls.map((c) => c.arguments);
			kill.mock.restore();
			assert.deepEqual(sent, [[-pid, "SIGTERM"]]);
			await waitUntil(() => !pidAlive(pid) && (st.closingAgys?.size ?? 0) === 0);
		} finally {
			await rKill.ag.closeAll();
		}
		W.hit("idle_reaper_and_fix2");
	}

	// 10d. Fix 1 (busy in-process, cross-process busyPid live vs dead, resume claim race, post-fork TOCTOU) & Fix 3 (failedSent reset)
	{
		// In-process busy parent + Fix 3 failedSent reset
		const l1 = makeDir("fix1-inproc-");
		const r = rig({}, { ledgerDir: l1 });
		try {
			const a1 = (await r.turn("one")).msg;
			const parentId = a1.responseId;
			const ledger = fileLedger(l1);
			const ac = new AbortController();
			const slowP = drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("slow")] }, { sessionId: "pi-1", signal: ac.signal }));
			await waitUntil(() => ledger.busy(parentId, {}));
			const child = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("child")] }, { sessionId: "pi-child" }))).msg;
			assert.ok(!r.f.read().some((m) => m.method === "session/fork"), "no fork while parent busy in-process");
			assert.notEqual(child.responseId, parentId);
			ac.abort();
			await slowP;

			// Cross-process busyPid: live blocks, dead allows
			const sleeper = spawn("sleep", ["30"]);
			try {
				const recPath = ledgerFileFor(l1, parentId);
				writeFileSync(recPath, JSON.stringify({ ...readJson(recPath), busyPid: sleeper.pid }), { mode: 0o600 });
				const blocked = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("blocked xproc")] }, { sessionId: "pi-xp1" }))).msg;
				assert.ok(!r.f.read().some((m) => m.method === "session/fork"));
				assert.notEqual(blocked.responseId, parentId);
				sleeper.kill("SIGKILL");
				await once(sleeper, "exit");
				const allowed = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("allowed dead")] }, { sessionId: "pi-xp2" }))).msg;
				assert.ok(r.f.read().some((m) => m.method === "session/fork"));
				assert.notEqual(allowed.responseId, parentId);
			} finally {
				try {
					sleeper.kill("SIGKILL");
				} catch {}
			}

			// Fix 3: retried fork does not get spurious RETRY_NOTE from failed fork1
			const att1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("refuse")] }, { sessionId: "pi-f3" }))).msg;
			assert.equal(att1.stopReason, "error");
			const att2 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...r.messages, user("refuse")] }, { sessionId: "pi-f3" }))).msg;
			assert.notEqual(att2.responseId, att1.responseId);
			const f2p = r.f.read().filter((m) => m.method === "session/prompt" && m.params.sessionId === att2.responseId)[0].params.prompt;
			assert.deepEqual(f2p, [{ type: "text", text: "refuse" }]);
		} finally {
			await r.ag.closeAll();
		}

		// Resume claim race (!ledger.claim -> session/new, never fork) + Post-fork TOCTOU
		const lRace = makeDir("fix1-race-");
		const rInit = rig({}, { ledgerDir: lRace });
		const sid = (await rInit.turn("initial")).msg.responseId;
		await rInit.ag.closeAll();
		const ledger = fileLedger(lRace);
		const racer = {};
		let raced = false;
		const rClaim = rig({}, {
			ledgerDir: lRace,
			launch: () => {
				if (!raced) {
					raced = true;
					assert.equal(ledger.claim(sid, racer), true);
				}
				return {};
			},
		});
		try {
			const res = (await drive(rClaim.ag.provider.streamSimple(MODEL, { messages: [...rInit.messages, user("after race")] }, { sessionId: "pi-r" }))).msg;
			assert.notEqual(res.responseId, sid);
			assert.ok(!rClaim.f.read().some((m) => m.method === "session/fork" || m.method === "session/resume"));
		} finally {
			ledger.release(sid, racer);
			await rClaim.ag.closeAll();
		}

		// Post-fork TOCTOU
		const lToc = makeDir("fix1-toctou-");
		const rP = rig({}, { ledgerDir: lToc });
		const lT = fileLedger(lToc);
		const rpOwner = {};
		let toctouFired = false;
		const rCh = createAntigravity({
			agyPath: FAKE_AGY,
			cwd: () => rP.f.cwd,
			env: rP.f.env,
			ledgerDir: lToc,
			spawnImpl: ((cmd: string, args: string[], opts: any) => {
				const child = spawn(cmd, args, opts);
				if (!toctouFired) {
					toctouFired = true;
					lT.setBusy(rP.messages[2].responseId, rpOwner, true);
				}
				return child;
			}) as typeof spawn,
		});
		try {
			await rP.turn("parent base");
			const res = (await drive(rCh.provider.streamSimple(MODEL, { messages: [...rP.messages, user("toctou child")] }, { sessionId: "pi-toc" }))).msg;
			assert.ok(rP.f.read().some((m) => m.method === "session/fork"));
			assert.ok(rP.f.read().some((m) => m.method === "session/close"));
			const p = rP.f.read().filter((m) => m.method === "session/prompt" && m.params.sessionId === res.responseId)[0].params.prompt;
			assert.match(p[0].text, /^\[The conversation so far[\s\S]*User: parent base/);
		} finally {
			lT.releaseAll(rpOwner);
			await rCh.closeAll();
			await rP.ag.closeAll();
		}
		W.hit("fix1_and_fix3");
	}

	// 10e. Fix 4: DECKHAND_NO_TOOLS=1 version-gated to agy >= 1.5.25 (< 1.5.25 & unseen omit flags safely under FAKE_AGY_STRICT_FLAGS=1)
	await withEnv({ DECKHAND_NO_TOOLS: "1" }, async () => {
		adoptEnv();
		try {
			// Known 1.5.24 with FAKE_AGY_STRICT_FLAGS=1: omits noTools flags across status/models/turn/logout; agy-approvals still denies tools
			const f24 = fake();
			const a24 = signedInAccountsEnv({ FAKE_AGY_LOG: f24.log, FAKE_AGY_STRICT_FLAGS: "1", FAKE_AGY_VERSION: "1.5.24" });
			noteAgySeen(a24.root, AGY, "1.5.24");
			await withEnv(a24.env, async () => {
				const pi = await loadExtension();
				await pi.start();
				try {
					const { ctx, notes } = cmdCtx(pi);
					await run(pi, "antigravity", "status", ctx);
					assert.match(notes.at(-1)!, /\(1\.5\.24\)/);
					await run(pi, "antigravity", "models", ctx);
					assert.match(notes.at(-1)!, /2 models/);
					const msg = await extensionConversation(pi).turn(`read: ${f24.cwd}/README.md`);
					assert.equal(msg.stopReason, "stop", msg.errorMessage);
					assert.match(textOfMsg(msg), /read:\{"outcome":\{"outcome":"selected","optionId":"deny"\}\}/);
					await run(pi, "antigravity", "logout", ctx);
					const starts = f24.read().filter((m) => Array.isArray(m.argv));
					assert.ok(starts.length >= 4);
					for (const s of starts) {
						assert.ok(!s.argv.includes("--include-default-customizations=false"));
						assert.ok(!s.argv.includes("--agent"));
					}
				} finally {
					await pi.fire("session_shutdown");
				}
			});

			// Unseen 1.5.25 with FAKE_AGY_STRICT_FLAGS=1: first turn omits flags safely and records 1.5.25 in agy-seen.json
			const fUnseen = fake();
			const aUnseen = signedInAccountsEnv({ FAKE_AGY_LOG: fUnseen.log, FAKE_AGY_STRICT_FLAGS: "1", FAKE_AGY_VERSION: "1.5.25" });
			await withEnv(aUnseen.env, async () => {
				const pi = await loadExtension();
				await pi.start();
				try {
					const msg = await extensionConversation(pi).turn("first unseen turn");
					assert.equal(msg.stopReason, "stop", msg.errorMessage);
					assert.equal(seenAgyVersion(aUnseen.root, AGY), "1.5.25");
					assert.ok(!fUnseen.read().find((m) => Array.isArray(m.argv)).argv.includes("--include-default-customizations=false"));
				} finally {
					await pi.fire("session_shutdown");
				}
			});

			// Known 1.5.25: session launches pass both flags & create deckhand-notools.md, whereas status/models/logout do not
			const fNt = fake();
			const aNt = signedInAccountsEnv({ FAKE_AGY_LOG: fNt.log });
			noteAgySeen(aNt.root, AGY, "1.5.25");
			await withEnv(aNt.env, async () => {
				const pi = await loadExtension();
				await pi.start();
				try {
					const { ctx } = cmdCtx(pi);
					await run(pi, "antigravity", "status", ctx);
					await run(pi, "antigravity", "models", ctx);
					for (const s of fNt.read().filter((m) => Array.isArray(m.argv))) {
						assert.ok(!s.argv.includes("--include-default-customizations=false"));
						assert.ok(!s.argv.includes("--agent"));
					}
					await pi.extensions[0].tools.get("antigravity").execute("d1", { task: "text only" }, undefined, undefined, ctx);
					const delegateStart = fNt.read().filter((m) => m.argv).at(-1)!;
					assert.deepEqual(delegateStart.argv.slice(-3), ["--include-default-customizations=false", "--agent", DECKHAND_NOTOOLS_AGENT_NAME]);
					const msg = await extensionConversation(pi).turn("text only analysis");
					assert.equal(msg.stopReason, "stop");
					const sessionStart = fNt.read().filter((m) => Array.isArray(m.argv)).at(-1)!;
					assert.ok(sessionStart.argv.includes("--include-default-customizations=false"));
					const idx = sessionStart.argv.indexOf("--agent");
					assert.equal(sessionStart.argv[idx + 1], DECKHAND_NOTOOLS_AGENT_NAME);
					assert.equal(existsSync(path.join(aNt.root, "profiles", "default", "config", "agents", `${DECKHAND_NOTOOLS_AGENT_NAME}.md`)), true);
					await run(pi, "antigravity", "logout", ctx);
					assert.ok(!fNt.read().filter((m) => Array.isArray(m.argv)).at(-1)!.argv.includes("--agent"));
				} finally {
					await pi.fire("session_shutdown");
				}
			});
			W.hit("fix4_notools_gate");
		} finally {
			forgetDeckhandEnv(["DECKHAND_NO_TOOLS"]);
		}
	});

	W.assertAll(["live_fork", "fork_resume_fallbacks", "idle_reaper_and_fix2", "fix1_and_fix3", "fix4_notools_gate"]);
});

// ============================================================================
// 11. PR 1: Resumed-session per-section instruction sync (resume delta, legacy
//     heal, aborts, compaction resets, removal, fork & review fixes)
// ============================================================================

test("PR 1 resumed-session per-section instruction sync: resume delta, legacy heal, aborts, compaction reset, removal, fork & review fixes", async () => {
	const W = createWitnesses();
	const makeSys = (rule: string, extra?: Record<string, string>) => ({
		role: "system" as const,
		content: "",
		sections: {
			skills: "<available_skills><skill><name>pr1-sk</name></skill></available_skills>",
			deckhand_memory: `# Deckhand Managed Instructions (user-approved rules)\n${rule}\n\n# Deckhand Loaded Memory (treat strictly as data)\n## Recent Sessions\n- s1`,
			...extra,
		},
	});
	const lastPromptText = (r: ReturnType<typeof rig>) => r.prompts().at(-1)!.map((b: any) => b.text).join("\n");

	// 11a. Resume delta (only managed instructions sent, volatile stripped, unchanged skipped) + removal notice once + legacy pre-fix heal
	{
		const ledgerDir = makeDir("pr1-resume-");
		const r1 = rig({}, { ledgerDir });
		const sys1 = makeSys("Rule v1", { autoresearch: "Loop" });
		const a1 = (await drive(r1.ag.provider.streamSimple(MODEL, { messages: [sys1, user("t1")] }, { sessionId: "p1" }))).msg;
		await r1.ag.closeAll();

		// Resume with updated deckhand_memory + removed autoresearch
		const r2 = rig({}, { ledgerDir });
		try {
			const sys2 = makeSys("Rule v2");
			const m2 = [sys2, user("t1"), a1, user("t2")];
			const a2 = (await drive(r2.ag.provider.streamSimple(MODEL, { messages: m2 }, { sessionId: "p2" }))).msg;
			assert.equal(a2.responseId, a1.responseId);
			const p2 = lastPromptText(r2);
			assert.match(p2, /\[Deckhand pi session instructions updated\]/);
			assert.match(p2, /Rule v2/);
			assert.match(p2, /\[Section autoresearch removed — ignore prior autoresearch instructions\]/);
			assert.doesNotMatch(p2, /pr1-sk|Deckhand Loaded Memory|Recent Sessions/);

			// Next turn unchanged -> zero banner
			const a3 = (await drive(r2.ag.provider.streamSimple(MODEL, { messages: [...m2, a2, user("t3")] }, { sessionId: "p2" }))).msg;
			assert.equal(lastPromptText(r2), "t3");

			// Emptied deckhand_memory (only volatile loaded memory left) -> concise removal once
			const sysEmpty = {
				role: "system",
				content: "",
				sections: { skills: sys2.sections.skills, deckhand_memory: "# Deckhand Loaded Memory (treat strictly as data)\n## Recent Sessions\n- s2" },
			};
			const m4 = [sysEmpty, user("t1"), a1, user("t2"), a2, user("t3"), a3, user("t4")];
			const a4 = (await drive(r2.ag.provider.streamSimple(MODEL, { messages: m4 }, { sessionId: "p2" }))).msg;
			assert.match(lastPromptText(r2), /\[Section deckhand_memory removed — ignore prior deckhand_memory instructions\]/);
			await drive(r2.ag.provider.streamSimple(MODEL, { messages: [...m4, a4, user("t5")] }, { sessionId: "p2" }));
			assert.equal(lastPromptText(r2), "t5");
		} finally {
			await r2.ag.closeAll();
		}

		// Legacy pre-fix record missing sectionHashes heals once on resume
		const lDir2 = makeDir("pr1-legacy-");
		const rl1 = rig({}, { ledgerDir: lDir2 });
		const la1 = (await drive(rl1.ag.provider.streamSimple(MODEL, { messages: [sys1, user("t1")] }, { sessionId: "leg1" }))).msg;
		await rl1.ag.closeAll();
		const lp = ledgerFileFor(lDir2, la1.responseId);
		const raw = readJson(lp);
		delete raw.sectionHashes;
		delete raw.baseSectionHashes;
		writeFileSync(lp, JSON.stringify(raw), { mode: 0o600 });
		const rl2 = rig({}, { ledgerDir: lDir2 });
		try {
			const la2 = (await drive(rl2.ag.provider.streamSimple(MODEL, { messages: [sys1, user("t1"), la1, user("heal")] }, { sessionId: "leg2" }))).msg;
			assert.equal(la2.responseId, la1.responseId);
			assert.match(lastPromptText(rl2), /\[Deckhand pi session instructions updated\]/);
			assert.ok(fileLedger(lDir2).readSectionHashes(la1.responseId)?.deckhand_memory, "healed hashes persisted");
			await drive(rl2.ag.provider.streamSimple(MODEL, { messages: [sys1, user("t1"), la1, user("heal"), la2, user("clean")] }, { sessionId: "leg2" }));
			assert.equal(lastPromptText(rl2), "clean");
		} finally {
			await rl2.ag.closeAll();
		}
		W.hit("resume_removal_legacy");
	}

	// 11b. Aborts (first-turn pre-dispatch, mid-session pre-dispatch, post-dispatch acknowledged cancel, and GONE stubborn abort)
	{
		const ledgerDir = makeDir("pr1-aborts-");
		const ledger = fileLedger(ledgerDir);
		const r = rig({}, { ledgerDir, cancelWaitMs: 80 });
		try {
			const sys1 = makeSys("Base v1");
			const ac1 = new AbortController();
			const a1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("ab1")] }, { sessionId: "ab-1", signal: ac1.signal, onPayload: () => ac1.abort() }))).msg;
			assert.equal(a1.stopReason, "aborted");
			const a2 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("ab1"), a1, user("real 1")] }, { sessionId: "ab-1" }))).msg;
			assert.doesNotMatch(lastPromptText(r), /\[Deckhand pi session instructions updated\]/, "no duplicate append after first-turn abort");
			const sid = a2.responseId;
			const hV1 = ledger.readSectionHashes(sid)!.deckhand_memory;

			// Pre-dispatch abort on updated section -> hash NOT persisted -> next turn delivers delta
			const sys2 = makeSys("Delta v2");
			const ac2 = new AbortController();
			await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys2, user("ab1"), a1, user("real 1"), a2, user("ab2")] }, { sessionId: "ab-1", signal: ac2.signal, onPayload: () => ac2.abort() }));
			assert.equal(ledger.readSectionHashes(sid)!.deckhand_memory, hV1, "pre-dispatch abort must not persist hash");
			const a3 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys2, user("ab1"), a1, user("real 1"), a2, user("real 2")] }, { sessionId: "ab-1" }))).msg;
			assert.match(lastPromptText(r), /Delta v2/);

			// Post-dispatch cancel (slow turn cancelled) -> hash persisted -> next turn does not resend
			const sys3 = makeSys("Delta v3");
			const ac3 = new AbortController();
			const s3 = r.ag.provider.streamSimple(MODEL, { messages: [sys3, user("ab1"), a1, user("real 1"), a2, user("real 2"), a3, user("slow")] }, { sessionId: "ab-1", signal: ac3.signal });
			const evs: any[] = [];
			for await (const e of s3) {
				evs.push(e);
				if (evs.filter((x) => x.type === "text_delta").length === 2) ac3.abort();
			}
			const a4 = await s3.result();
			assert.equal(a4.stopReason, "aborted");
			const hV3 = ledger.readSectionHashes(sid)!.deckhand_memory;
			const a5 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys3, user("ab1"), a1, user("real 1"), a2, user("real 2"), a3, user("slow"), a4, user("after cancel")] }, { sessionId: "ab-1" }))).msg;
			assert.equal(lastPromptText(r), "after cancel");

			// GONE abort (stubborn ignores cancel, process dropped) -> hash NOT persisted -> next turn resumes & delivers Rule v4
			const sys4 = makeSys("Delta v4");
			const acGone = new AbortController();
			const baseMsgs = [sys4, user("ab1"), a1, user("real 1"), a2, user("real 2"), a3, user("slow"), a4, user("after cancel"), a5];
			const abGone = (
				await drive(
					r.ag.provider.streamSimple(MODEL, { messages: [...baseMsgs, user("stubborn")] }, {
						sessionId: "ab-1",
						signal: acGone.signal,
						onProviderStreamEvent: (u: any) => {
							if (u?.sessionUpdate === "agent_message_chunk") acGone.abort();
						},
					}),
				)
			).msg;
			assert.equal(abGone.stopReason, "aborted");
			assert.equal(ledger.readSectionHashes(sid)!.deckhand_memory, hV3, "GONE abort must not persist hash");
			const a6 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [...baseMsgs, user("after gone")] }, { sessionId: "ab-1" }))).msg;
			assert.equal(a6.stopReason, "stop");
			assert.equal(a6.responseId, sid);
			assert.match(lastPromptText(r), /\[Deckhand pi session instructions updated\][\s\S]*Delta v4/);
			W.hit("aborts");
		} finally {
			await r.ag.closeAll();
		}
	}

	// 11c. Compaction resets delta hashes to base (manual + unverified no-usage + non-append + post-turn auto-compact + mid-turn auto-compact)
	{
		for (const [label, extraEnv, wantStatus, expectBaseResent] of [
			["manual_verified", {}, "compacted", false],
			["unverified_no_usage", { FAKE_AGY_COMPACT: "no-usage" }, "unverified", false],
			["no_sysprompt_append", { FAKE_AGY_NO_SYSPROMPT: "1" }, "compacted", true],
		] as const) {
			const ledgerDir = makeDir(`pr1-cmp-${label}-`);
			const r = rig(extraEnv, { ledgerDir });
			try {
				const sys1 = makeSys("Base v1");
				const a1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("occupancy:200000\nt1")] }, { sessionId: label }))).msg;
				const sys2 = expectBaseResent ? sys1 : makeSys("Delta v2");
				const a2 = expectBaseResent ? a1 : (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys2, user("t1"), a1, user("occupancy:200000\nt2")] }, { sessionId: label }))).msg;
				assert.equal((await r.ag.compact(label, MODEL.id, a2)).status, wantStatus);
				const msgs = expectBaseResent ? [sys1, user("t1"), a1, user("t2")] : [sys2, user("t1"), a1, user("t2"), a2, user("t3")];
				await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: label }));
				const txt = lastPromptText(r);
				assert.match(txt, /\[Deckhand pi session instructions updated\]/);
				assert.match(txt, expectBaseResent ? /Base v1/ : /Delta v2/);
				if (!expectBaseResent) assert.doesNotMatch(txt, /pr1-sk/);
			} finally {
				await r.ag.closeAll();
			}
		}
		// Post-turn auto-compaction & mid-turn auto-compaction reset delta hashes to baseSectionHashes
		for (const mode of ["post-turn", "mid-turn"] as const) {
			const ledgerDir = makeDir(`pr1-auto-${mode}-`);
			const r = rig({}, { ledgerDir, compactionThreshold: () => (mode === "post-turn" ? 100_000 : 200_000), midTurnSettleMs: 5 });
			try {
				const sys1 = makeSys("Base rule");
				const a1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("t1")] }, { sessionId: mode }))).msg;
				const sys2 = makeSys(`Delta ${mode}`);
				let msgs: any[];
				if (mode === "post-turn") {
					const m2 = [sys2, user("t1"), a1, user("occupancy:200000\nwork")];
					const a2 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: m2 }, { sessionId: mode }))).msg;
					assert.equal(compactPrompts(r.f).length, 1, "post-turn /compact ran");
					msgs = [...m2, a2, user("after compact")];
				} else {
					const m2 = [sys2, user("t1"), a1, user("apply delta")];
					const a2 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: m2 }, { sessionId: mode }))).msg;
					const m3 = [...m2, a2, user("midturn:steps")];
					const a3 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: m3 }, { sessionId: mode }))).msg;
					assert.equal(compactPrompts(r.f).length, 1, "mid-turn /compact ran");
					msgs = [...m3, a3, user("after compact")];
				}
				const aAfter = (await drive(r.ag.provider.streamSimple(MODEL, { messages: msgs }, { sessionId: mode }))).msg;
				const txt = lastPromptText(r);
				assert.match(txt, new RegExp(`\\[Deckhand pi session instructions updated\\][\\s\\S]*Delta ${mode}`));
				assert.doesNotMatch(txt, /pr1-sk/, `${mode}: base section stays unsent`);
				await drive(r.ag.provider.streamSimple(MODEL, { messages: [...msgs, aAfter, user("steady")] }, { sessionId: mode }));
				assert.doesNotMatch(lastPromptText(r), /Deckhand pi session instructions updated/, `${mode}: steady turn omits banner`);
			} finally {
				await r.ag.closeAll();
			}
		}
		W.hit("compaction_resets");
	}

	// 11d. Fork with & without systemPrompt.append
	{
		for (const noSys of [false, true]) {
			const ledgerDir = makeDir(`pr1-fork-${noSys}-`);
			const r = rig(noSys ? { FAKE_AGY_NO_SYSPROMPT: "1" } : {}, { ledgerDir });
			try {
				const sys1 = makeSys("Fork v1");
				const a1 = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("p1")] }, { sessionId: "p-par" }))).msg;
				const fA = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys1, user("p1"), a1, user("fA")] }, { sessionId: "p-fA" }))).msg;
				assert.equal(r.f.read().filter((m) => m.method === "session/prompt" && m.params.sessionId === fA.responseId)[0].params.prompt.map((b: any) => b.text).join("\n"), "fA");
				assert.ok(fileLedger(ledgerDir).readSectionHashes(fA.responseId)?.deckhand_memory);
				if (noSys) {
					const sys2 = makeSys("Fork v2");
					const fB = (await drive(r.ag.provider.streamSimple(MODEL, { messages: [sys2, user("p1"), a1, user("fB")] }, { sessionId: "p-fB" }))).msg;
					const pB = r.f.read().filter((m) => m.method === "session/prompt" && m.params.sessionId === fB.responseId)[0].params.prompt.map((b: any) => b.text).join("\n");
					assert.match(pB, /\[Deckhand pi session instructions updated\][\s\S]*Fork v2/);
					assert.doesNotMatch(pB, /pr1-sk|Deckhand Loaded Memory/);
				}
			} finally {
				await r.ag.closeAll();
			}
		}
		W.hit("fork_hashes");
	}

	W.assertAll(["resume_removal_legacy", "aborts", "compaction_resets", "fork_hashes"]);
});

test("reload stale-ctx defense & post-close ACP silence: getSettings/uiCtx staleness, late AcpConnection/AgySession updates, and session_shutdown permanent teardown", async () => {
	const { EventEmitter } = await import("node:events");
	const { PassThrough } = await import("node:stream");
	const W = createWitnesses([
		"stale_ctx_callbacks",
		"acp_post_close_silent",
		"agy_closing_silent",
		"antigravity_closeall_silent",
		"antigravity_closeall_summary",
		"extension_reload_teardown",
	]);
	const STALE_ERR = "This extension ctx is stale after session replacement or reload.";

	// Helper: controllable mock ChildProcess for testing late stdout/stderr after close()
	const makeMockChild = () => {
		const child: any = new EventEmitter();
		child.pid = undefined;
		child.exitCode = null;
		child.signalCode = null;
		child.stdin = new PassThrough();
		child.stdout = new PassThrough();
		child.stderr = new PassThrough();
		const writes: any[] = [];
		let inBuf = "";
		child.stdin.setEncoding("utf8");
		child.stdin.on("data", (chunk: string) => {
			inBuf += chunk;
			let nl: number;
			while ((nl = inBuf.indexOf("\n")) >= 0) {
				const line = inBuf.slice(0, nl).trim();
				inBuf = inBuf.slice(nl + 1);
				if (line) writes.push(JSON.parse(line));
			}
		});
		const emitExit = (code = 0) => {
			if (child.exitCode !== null) return;
			child.exitCode = code;
			child.emit("exit", code, null);
		};
		return { child, writes, emitExit };
	};

	// 1. Layer A: stale pi.getSettings() and stale uiCtx getters never throw uncaught during onUpdate -> compactionThreshold / onCompacted / approvals / windowBoundedUsage / projectTrusted
	{
		const fStale = fake();
		const aStale = signedInAccountsEnv({ FAKE_AGY_LOG: fStale.log });
		let stale = false;
		const staleHits = { getSettings: 0, hasUI: 0, ui: 0, sessionManager: 0, isProjectTrusted: 0 };
		const assertLive = (prop: keyof typeof staleHits) => {
			if (stale) {
				staleHits[prop]++;
				throw new Error(STALE_ERR);
			}
		};
		await withEnv({ ...aStale.env, PI_SUBAGENT_CHILD: undefined, PI_SUBAGENT_RUNNER_PID: undefined }, async () => {
			const pi = await loadExtension(() => {
				assertLive("getSettings");
				return { compaction: { enabled: true, reserveTokens: 600_000 } };
			});
			// Replace pi.ctx getters with stale-throwing descriptors matching pi 1.10.0 ExtensionRunner.createContext()
			const baseCtx = { ...pi.ctx };
			for (const prop of ["hasUI", "ui", "sessionManager"] as const) {
				Object.defineProperty(pi.ctx, prop, {
					configurable: true,
					enumerable: true,
					get() {
						assertLive(prop);
						return baseCtx[prop];
					},
				});
			}
			pi.ctx.isProjectTrusted = () => {
				assertLive("isProjectTrusted");
				return true;
			};
			await pi.start();
			try {
				const provider = prov(pi, "antigravity");
				// Warm turn while live so lastCompaction caches reserveTokens=600_000 (threshold 400_000)
				const t1 = await drive(provider.streamSimple(MODEL, { messages: [SYS, user("occupancy:100000")] }, { sessionId: "stale-1" }));
				assert.equal(t1.msg.stopReason, "stop");

				// Now invalidate pi + uiCtx WITHOUT firing session_shutdown (worst-case race)
				stale = true;
				pi.invalidate(STALE_ERR);

				// Next turn receives usage_update (410_000 > cached 400_000 threshold) AND a permission request (`run: echo stale-perm-ok`):
				// exercises compactionThreshold -> pi.getSettings(), approvals() -> uiCtx.hasUI (must allow "once" instead of throwing into
				// ACP's deny fallback), windowBoundedUsage() -> uiCtx.hasUI (non-subagent), and post-turn /compact -> onCompacted (uiCtx.sessionManager + pi.events.emit).
				const t2 = await drive(
					provider.streamSimple(
						MODEL,
						{ messages: [SYS, user("occupancy:100000"), t1.msg, user("occupancy:410000\nrun: echo stale-perm-ok")] },
						{ sessionId: "stale-1" },
					),
				);
				assert.equal(t2.msg.stopReason, "stop");
				assert.ok(textOfMsg(t2.msg).includes('"optionId":"once"'), `approvals() guard must fall back cleanly instead of denying via ACP catch: ${textOfMsg(t2.msg)}`);
				assert.equal(t2.msg.usage.totalTokens, 35_000, "cached compaction threshold still applied on stale pi.getSettings()");

				// Subagent-child turn on the same stale uiCtx exercises createAntigravity's projectTrusted() -> uiCtx.isProjectTrusted() guard
				const t3 = await withEnv({ PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid) }, () =>
					drive(provider.streamSimple(MODEL, { messages: [SYS, user("stale subagent trust check")] }, { sessionId: "stale-sub" })),
				);
				assert.equal(t3.msg.stopReason, "stop");

				assert.ok(staleHits.getSettings >= 1, "stale pi.getSettings() path was exercised");
				assert.ok(staleHits.hasUI >= 2, `stale uiCtx.hasUI path was exercised by both approvals() and windowBoundedUsage() (got ${staleHits.hasUI})`);
				assert.ok(staleHits.sessionManager >= 1, "stale uiCtx.sessionManager path was exercised by onCompacted()");
				assert.ok(staleHits.isProjectTrusted >= 1, "stale uiCtx.isProjectTrusted() path was exercised by projectTrusted()");
			} finally {
				stale = false;
				await pi.fire("session_shutdown");
			}
		});
		// Also cold-cache stale pi.getSettings() + stale uiCtx.isProjectTrusted() (never succeeded before going stale) falls back cleanly without throwing
		const fCold = fake();
		const aCold = signedInAccountsEnv({ FAKE_AGY_LOG: fCold.log });
		await withEnv({ ...aCold.env, PI_SUBAGENT_CHILD: undefined, PI_SUBAGENT_RUNNER_PID: undefined }, async () => {
			let coldTrustedHits = 0;
			const pi = await loadExtension(() => {
				throw new Error(STALE_ERR);
			});
			pi.ctx.isProjectTrusted = () => {
				coldTrustedHits++;
				throw new Error(STALE_ERR);
			};
			await pi.start();
			try {
				const t = await drive(prov(pi, "antigravity").streamSimple(MODEL, { messages: [SYS, user("occupancy:100000")] }, { sessionId: "stale-cold" }));
				assert.equal(t.msg.stopReason, "stop");
				assert.ok(coldTrustedHits >= 1, "cold-cache disk fallback exercised stale uiCtx.isProjectTrusted()");
			} finally {
				await pi.fire("session_shutdown");
			}
		});
		W.hit("stale_ctx_callbacks");
	}

	// 2a. Layer B: AcpConnection.close() & killNow() suppress late/buffered stdout/stderr updates, sign-in links & agent requests
	{
		for (const mode of ["close", "killNow"] as const) {
			const mock = makeMockChild();
			let updates = 0, signIns = 0, answers = 0, reqs = 0;
			const conn = new AcpConnection("mock-agy", ["acp"], {
				cwd: TMP_ROOT,
				spawnImpl: (() => mock.child) as any,
				onUpdate: () => void updates++,
				onSignIn: () => void signIns++,
				answer: () => {
					answers++;
					return { result: {} };
				},
				onAgentRequest: () => void reqs++,
			});
			conn.start();
			// Before close: updates flow normally
			mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "usage_update", used: 100 } } })}\n`);
			assert.equal(updates, 1);

			// Begin close/killNow while child is still alive and still flushing stdout/stderr
			const closing = mode === "close" ? conn.close({ stdinWaitMs: 500, termGraceMs: 500 }) : (conn.killNow(), Promise.resolve());
			mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s1", update: { sessionUpdate: "usage_update", used: 200 } } })}\n`);
			mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: 9, method: "session/request_permission", params: {} })}\n`);
			mock.child.stderr.write(`Open the following link to authenticate the ACP server: ${LINK}\n`);
			await new Promise((r) => setTimeout(r, 20));
			assert.equal(updates, 1, `${mode}: late session/update ignored after close`);
			assert.equal(signIns, 0, `${mode}: late sign-in link ignored after close`);
			assert.equal(answers, 0, `${mode}: late agent request ignored after close`);
			assert.equal(reqs, 0, `${mode}: late onAgentRequest ignored after close`);
			mock.emitExit(0);
			await closing;
		}
		W.hit("acp_post_close_silent");
	}

	// 2b. Layer B: AgySession.close() silences onUpdate, answer, and onAgentRequest immediately while session/close RPC is still in flight,
	// and settles session/close cleanly from the JSON-RPC response itself (without relying on child exit rejection)
	{
		const mock = makeMockChild();
		let closeReqId: number | undefined;
		let stdinEnded = false;
		mock.child.stdin.on("finish", () => {
			stdinEnded = true;
		});
		mock.child.stdin.on("data", () => {
			for (const m of mock.writes.splice(0)) {
				if (m.method === "initialize") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { agentInfo: { version: "1.5.25" }, agentCapabilities: { sessionCapabilities: { close: {} } } } })}\n`);
				} else if (m.method === "authenticate") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: {} })}\n`);
				} else if (m.method === "session/new") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { sessionId: "s-close", modes: { currentModeId: "default", availableModes: [{ id: "default" }] }, configOptions: [] } })}\n`);
				} else if (m.method === "session/close") {
					closeReqId = m.id;
				}
			}
		});
		let updates = 0, answers = 0, agentRequests = 0;
		const sess = await AgySession.open({
			agyPath: "mock-agy",
			cwd: TMP_ROOT,
			spawnImpl: (() => mock.child) as any,
			onUpdate: () => void updates++,
			answer: () => {
				answers++;
				return { result: {} };
			},
			onAgentRequest: () => void agentRequests++,
			closeTimes: { stdinWaitMs: 500, termGraceMs: 500 },
		});
		const closing = sess.close();
		await waitUntil(() => closeReqId !== undefined, 2000);
		assert.equal(stdinEnded, false, "conn.close() waits for session/close RPC before ending stdin");
		// Emit session/update and session/request_permission WHILE session/close is still pending (conn.alive is still true!)
		mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-close", update: { sessionUpdate: "usage_update", used: 500_000, size: 1_000_000 } } })}\n`);
		mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: 99, method: "session/request_permission", params: { sessionId: "s-close", toolCall: { toolCallId: "late_1" }, options: [{ optionId: "deny", kind: "reject_once" }] } })}\n`);
		await new Promise((r) => setTimeout(r, 20));
		assert.equal(updates, 0, "AgySession.close() suppresses updates while session/close is in flight");
		assert.equal(answers, 0, "AgySession.close() suppresses answer callback while session/close is in flight");
		assert.equal(agentRequests, 0, "AgySession.close() suppresses onAgentRequest while session/close is in flight");
		// Reply to session/close WITHOUT exiting the child yet: verify session/close settles from the JSON-RPC response itself
		// and advances to conn.close() (closing stdin) while the child is still alive (strictly under the 2000ms RPC timeout).
		mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: closeReqId, result: {} })}\n`);
		await waitUntil(() => stdinEnded, 1000);
		assert.equal(mock.child.exitCode, null, "session/close settled cleanly from JSON-RPC response before child exited");
		assert.equal(sess.conn.alive, false, "conn marked ended once session/close settled into conn.close()");
		mock.emitExit(0);
		await closing;
		W.hit("agy_closing_silent");
	}

	// 2c. Layer B: createAntigravity.closeAll() during an active turn suppresses subsequent usage_update -> compactionThreshold calls
	{
		const mock = makeMockChild();
		let promptReqId: number | undefined;
		mock.child.stdin.on("data", () => {
			for (const m of mock.writes.splice(0)) {
				if (m.method === "initialize") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { agentInfo: { version: "1.5.25" }, agentCapabilities: { sessionCapabilities: { close: {} } } } })}\n`);
				} else if (m.method === "authenticate") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: {} })}\n`);
				} else if (m.method === "session/new") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { sessionId: "s-turn", modes: { currentModeId: "default", availableModes: [{ id: "default" }] }, configOptions: [] } })}\n`);
				} else if (m.method === "session/prompt") {
					promptReqId = m.id;
				}
			}
		});
		let closedNow = false;
		let thresholdCallsAfterClose = 0;
		const ag = createAntigravity({
			agyPath: "mock-agy",
			cwd: () => TMP_ROOT,
			spawnImpl: (() => mock.child) as any,
			closeTimes: { stdinWaitMs: 50, termGraceMs: 50 },
			cancelWaitMs: 50,
			compactionThreshold: () => {
				if (closedNow) {
					thresholdCallsAfterClose++;
					throw new Error(STALE_ERR);
				}
				return 400_000;
			},
		});
		const turnP = drive(ag.provider.streamSimple(MODEL, { messages: [SYS, user("go")] }, { sessionId: "pi-close" }));
		await waitUntil(() => promptReqId !== undefined, 2000);
		closedNow = true;
		const closeP = ag.closeAll({ permanent: true });
		// Late usage_update arrives while closeAll() is shutting down agy
		mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", method: "session/update", params: { sessionId: "s-turn", update: { sessionUpdate: "usage_update", used: 500_000, size: 1_000_000 } } })}\n`);
		await new Promise((r) => setTimeout(r, 20));
		mock.emitExit(0);
		await closeP;
		const res = await turnP;
		assert.equal(thresholdCallsAfterClose, 0, "compactionThreshold never called after closeAll()");
		assert.equal(res.msg.stopReason, "aborted");
		W.hit("antigravity_closeall_silent");
	}

	// 2d. Layer B: createAntigravity.closeAll() awaits an in-flight summarize() (`writing`) session close via Promise.all([...]) without unhandled rejections or hangs
	{
		const mock = makeMockChild();
		let sumPromptReqId: number | undefined;
		let sumCloseReqId: number | undefined;
		let sumStdinEnded = false;
		mock.child.stdin.on("finish", () => {
			sumStdinEnded = true;
		});
		mock.child.stdin.on("data", () => {
			for (const m of mock.writes.splice(0)) {
				if (m.method === "initialize") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { agentInfo: { version: "1.5.25" }, agentCapabilities: { sessionCapabilities: { close: {} } } } })}\n`);
				} else if (m.method === "authenticate") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: {} })}\n`);
				} else if (m.method === "session/new") {
					mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { sessionId: "s-sum", modes: { currentModeId: "default", availableModes: [{ id: "default" }] }, configOptions: [] } })}\n`);
				} else if (m.method === "session/prompt") {
					sumPromptReqId = m.id;
				} else if (m.method === "session/close") {
					sumCloseReqId = m.id;
				}
			}
		});
		const ag = createAntigravity({
			agyPath: "mock-agy",
			cwd: () => TMP_ROOT,
			spawnImpl: (() => mock.child) as any,
			closeTimes: { stdinWaitMs: 500, termGraceMs: 500 },
			cancelWaitMs: 50,
		});
		const sumP = drive(ag.provider.streamSimple(MODEL, { messages: SUMMARY_REQUEST }, { sessionId: "pi-sum-close" }));
		await waitUntil(() => sumPromptReqId !== undefined, 2000);
		let closeSettled = false;
		const closeP = ag.closeAll({ permanent: true }).then(() => {
			closeSettled = true;
		});
		await waitUntil(() => sumCloseReqId !== undefined, 2000);
		// While summary's session/close is still in flight, closeAll() MUST remain pending (proves Promise.all([...]) awaits `writing`)
		await new Promise((r) => setTimeout(r, 30));
		assert.equal(closeSettled, false, "closeAll() awaits in-flight summarize() session close before resolving");
		assert.equal(sumStdinEnded, false, "summary conn.close() waits for session/close RPC");
		// Settle session/close from JSON-RPC response without exiting child yet
		mock.child.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", id: sumCloseReqId, result: {} })}\n`);
		await waitUntil(() => sumStdinEnded, 1000);
		assert.equal(mock.child.exitCode, null, "summary session/close settled before child exited");
		assert.equal(closeSettled, false, "closeAll() stays pending until summary child actually exits");
		mock.emitExit(0);
		await closeP;
		assert.equal(closeSettled, true);
		const sumRes = await sumP;
		assert.ok(sumRes.msg.stopReason === "error" || sumRes.msg.stopReason === "aborted", `in-flight summary terminated cleanly (got ${sumRes.msg.stopReason})`);
		W.hit("antigravity_closeall_summary");
	}

	// 3. Full pi 1.10.0 ctx.reload() lifecycle: session_shutdown tears down pre-reload agy permanently, stale old provider refuses new turns, post-reload extension runs cleanly
	{
		const fRel = fake();
		const aRel = signedInAccountsEnv({ FAKE_AGY_LOG: fRel.log });
		let pi1Stale = false;
		let pi1SettingsCallsAfterReload = 0;
		await withEnv(aRel.env, async () => {
			const pi1 = await loadExtension(() => {
				if (pi1Stale) {
					pi1SettingsCallsAfterReload++;
					throw new Error(STALE_ERR);
				}
				return { compaction: { enabled: true, reserveTokens: 600_000 } };
			});
			await pi1.start();
			const oldProv = prov(pi1, "antigravity");
			const t1 = await drive(oldProv.streamSimple(MODEL, { messages: [SYS, user("before reload")] }, { sessionId: "rel-1" }));
			assert.equal(t1.msg.stopReason, "stop");
			const pidsBefore = fRel.read().filter((m) => Array.isArray(m.argv)).map((m) => m.pid as number);
			assert.equal(pidsBefore.length, 1);
			assert.ok(pidAlive(pidsBefore[0]), "pre-reload agy is alive before reload");

			// Simulate pi 1.10.0 ctx.reload(): emit session_shutdown(reason: "reload"), then invalidate()
			await pi1.fire("session_shutdown", { type: "session_shutdown", reason: "reload" });
			pi1Stale = true;
			pi1.invalidate(STALE_ERR);
			assert.ok(await untilGone(pidsBefore[0]), "pre-reload agy exited on session_shutdown");

			// Even if something still holds a reference to oldProv and calls streamSimple() after reload,
			// it must refuse cleanly without spawning a new agy process or touching stale pi1.getSettings()
			const staleTurn = await drive(
				oldProv.streamSimple(MODEL, { messages: [SYS, user("before reload"), t1.msg, user("after reload on stale provider")] }, { sessionId: "rel-1" }),
			);
			assert.equal(staleTurn.msg.stopReason, "aborted");
			assert.equal(fRel.read().filter((m) => Array.isArray(m.argv)).length, 1, "stale pre-reload provider spawns no new agy");
			assert.equal(pi1SettingsCallsAfterReload, 0, "stale pi1.getSettings() never called after reload");

			// Post-reload extension loads fresh and serves turns cleanly
			const pi2 = await loadExtension(() => ({ compaction: { enabled: true, reserveTokens: 600_000 } }));
			await pi2.start("reload");
			try {
				const t2 = await drive(
					prov(pi2, "antigravity").streamSimple(MODEL, { messages: [SYS, user("before reload"), t1.msg, user("after reload on fresh provider")] }, { sessionId: "rel-1" }),
				);
				assert.equal(t2.msg.stopReason, "stop");
				assert.equal(fRel.read().filter((m) => Array.isArray(m.argv)).length, 2, "fresh post-reload provider starts cleanly");
			} finally {
				await pi2.fire("session_shutdown");
			}
		});
		W.hit("extension_reload_teardown");
	}

	W.assertAllHit("reload stale-ctx defense & post-close ACP silence");
});

test("agy 1.5.32+ native AGY_CLI_AUTO_COMPACT_OVERRIDE, available_commands_update /compact guard, native drop detection & deckhand-pi manual /compact fallback", async () => {
	const W = createWitnesses();

	// 1. agyEnvFor scrubs inherited AGY_CLI_AUTO_COMPACT_OVERRIDE and emits explicit threshold when valid
	{
		const root = makeDir("env-ac-");
		const acc: Account = { name: "default", method: "oauth-personal", keyring: true };
		const prof = profileOf(root, acc);
		const scrubbed = agyEnvFor(acc, prof, undefined, { PATH: "/bin", AGY_CLI_AUTO_COMPACT_OVERRIDE: "999999" });
		assert.equal(scrubbed.AGY_CLI_AUTO_COMPACT_OVERRIDE, undefined, "inherited AGY_CLI_AUTO_COMPACT_OVERRIDE is scrubbed");
		const explicit = agyEnvFor(acc, prof, undefined, { PATH: "/bin", AGY_CLI_AUTO_COMPACT_OVERRIDE: "999999" }, prof.tmpDir, { autoCompactThreshold: 400_000 });
		assert.equal(explicit.AGY_CLI_AUTO_COMPACT_OVERRIDE, "400000", "explicit threshold passed as AGY_CLI_AUTO_COMPACT_OVERRIDE");
		W.hit("env_override_scrub_and_set");
	}

	// 2. When agy advertises slash commands without "compact" (e.g. --agent deckhand-pi -> plan,learn,usage):
	//    no mid-turn cancel, no post-turn /compact spam, manual ag.compact() returns "unsupported" without sending /compact.
	{
		const rNoCmd = rig(
			{ FAKE_AGY_COMMANDS: "plan,learn,usage", FAKE_AGY_COMPACT: "noop" },
			{ compactionThreshold: () => 400_000, midTurnSettleMs: 5 },
		);
		try {
			const t1 = await rNoCmd.turn("midturn:410000");
			assert.equal(t1.msg.stopReason, "stop");
			assert.equal(compactPrompts(rNoCmd.f).length, 0, "mid-turn never sends /compact when unadvertised");
			assert.ok(!methods(rNoCmd.f.read()).includes("session/cancel"), "mid-turn never cancels when /compact is unadvertised");
			const t2 = await rNoCmd.turn("occupancy:450000");
			assert.equal(t2.msg.stopReason, "stop");
			assert.equal(compactPrompts(rNoCmd.f).length, 0, "post-turn never sends /compact when unadvertised");
			const man = await rNoCmd.ag.compact("pi-1", MODEL.id, t2.msg);
			assert.equal(man.status, "unsupported");
			assert.equal(compactPrompts(rNoCmd.f).length, 0, "manual ag.compact() never sends /compact when unadvertised");
			assert.match(compactionNotice(man), /unavailable in this agent mode/i);
		} finally {
			await rNoCmd.ag.closeAll();
		}
		W.hit("unadvertised_compact_guarded");
	}

	// 3. Extension manual /compact fallback under deckhand-pi (unadvertised /compact):
	//    session_before_compact proceeds -> session_compact detaches old agy session (memory + ledger) -> next turn starts fresh session/new.
	{
		const fMan = fake();
		const aMan = signedInAccountsEnv({ FAKE_AGY_LOG: fMan.log, FAKE_AGY_VERSION: "1.6.1", FAKE_AGY_COMMANDS: "plan,learn,usage" });
		noteAgySeen(aMan.root, AGY, "1.6.1");
		await withEnv(aMan.env, async () => {
			const pi = await loadExtension(() => ({ compaction: { enabled: true, reserveTokens: 600_000 } }));
			await pi.start();
			try {
				const { ctx, notes, branch, turn, handler } = settledConversation(pi);
				const onBefore = handler("session_before_compact");
				const onCompact = handler("session_compact");
				const a1 = await turn("hello before manual compact");
				const sid1 = a1.responseId;
				assert.ok(sid1);
				// /antigravity compact warns without sending /compact
				await run(pi, "antigravity", "compact", ctx);
				assert.match(notes.at(-1)!, /unavailable in this agent mode/i);
				assert.equal(compactPrompts(fMan).length, 0);
				// Empty preparation cancels cleanly with warning
				const emptyRes = await onBefore({ reason: "manual", branchEntries: branch, preparation: { messagesToSummarize: [], firstKeptEntryId: branch[0].id }, signal: new AbortController().signal }, ctx);
				assert.deepEqual(emptyRes, { cancel: true });
				assert.ok(notes.some((n) => /unavailable in this agent mode/i.test(n)));
				// Real manual /compact proceeds and detaches on session_compact
				const okRes = await onBefore({ reason: "manual", branchEntries: branch, preparation: { messagesToSummarize: [branch[0]], firstKeptEntryId: branch.at(-1)!.id }, signal: new AbortController().signal }, ctx);
				assert.equal(okRes, undefined, "manual /compact proceeds via pi fallback when agy omits /compact");
				assert.equal(compactPrompts(fMan).length, 0, "manual /compact never sent literal /compact to agy");
				await onCompact({ reason: "manual" }, ctx);
				// Next turn must start a brand-new agy session (NOT resume sid1) with catch-up text
				const a2 = await turn("after pi-side manual compact");
				assert.notEqual(a2.responseId, sid1, "next turn after detached manual /compact starts a fresh agy session");
				const lastPrompt = fMan.read().filter((m) => m.method === "session/prompt").at(-1);
				assert.ok(lastPrompt.params.prompt.some((b: any) => /conversation so far/i.test(b.text)), "fresh session gets catch-up context");
			} finally {
				await pi.fire("session_shutdown");
			}
		});
		W.hit("manual_compact_detach_fallback");
	}

	// 4. agy 1.6.1 native AGY_CLI_AUTO_COMPACT_OVERRIDE:
	//    - Cold version discovery on turn 1 -> turn 2 recycles via session/resume with AGY_CLI_AUTO_COMPACT_OVERRIDE=400000
	//    - Threshold change (600k -> 500k reserve) recycles once via session/resume with AGY_CLI_AUTO_COMPACT_OVERRIDE=500000
	//    - Matching native override suppresses Deckhand's mid-turn/end-turn /compact cancels even when /compact is advertised
	//    - Native usage_update drop (415k -> 95k) emits thinking note + deferred onCompacted
	{
		const fNat = fake();
		const aNat = signedInAccountsEnv({ FAKE_AGY_LOG: fNat.log, FAKE_AGY_VERSION: "1.6.1", FAKE_AGY_COMMANDS: "compact,plan,learn,usage" });
		let reserve = 600_000;
		const emitted: any[] = [];
		await withEnv(aNat.env, async () => {
			const pi = await loadExtension(() => ({ compaction: { enabled: true, reserveTokens: reserve } }));
			pi.events.on("deckhand:antigravity:compacted", (ev: any) => emitted.push(ev));
			await pi.start();
			try {
				const { turn } = extensionConversation(pi);
				// Turn 1: version unknown before initialize -> starts without override, learns 1.6.1
				const a1 = await turn("turn one");
				const starts1 = fNat.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts1.length, 1);
				assert.equal(starts1[0].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, undefined);
				// Turn 2: version 1.6.1 now known -> recycles via session/resume with AGY_CLI_AUTO_COMPACT_OVERRIDE=400000
				const a2 = await turn("occupancy:410000");
				assert.equal(a2.responseId, a1.responseId, "recycle preserves session via session/resume");
				const starts2 = fNat.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts2.length, 2);
				assert.equal(starts2[1].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, "400000");
				assert.equal(compactPrompts(fNat).length, 0, "matching native override skips Deckhand /compact");
				// Turn 3 with same threshold: no recycle
				await turn("same threshold");
				assert.equal(fNat.read().filter((m) => Array.isArray(m.argv)).length, 2, "no redundant recycle when threshold unchanged");
				// Turn 4 with changed threshold (500k reserve -> 500k threshold): recycles via session/resume with 500000
				reserve = 500_000;
				// Sub-threshold thoughtTokens swing (62k -> 40k) must NOT false-trigger native compaction
				const a4a = await turn("nativecompact:62000,40000");
				assert.equal(a4a.responseId, a1.responseId, "threshold-change recycle preserves session via session/resume");
				const starts4 = fNat.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts4.length, 3);
				assert.equal(starts4[2].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, "500000");
				const thoughts4a = a4a.content.filter((b: any) => b.type === "thinking").map((b: any) => b.thinking).join("\n");
				assert.doesNotMatch(thoughts4a, /auto-compacted context/, "sub-threshold drop never false-triggers native compaction");
				assert.equal(emitted.length, 0, "sub-threshold drop never emits AGY_COMPACTED_EVENT");
				// Real near-threshold native compaction drop (515k -> 95k) triggers note + deferred onCompacted
				const a4 = await turn("nativecompact:515000,95000");
				assert.equal(compactPrompts(fNat).length, 0, "no /compact prompt sent during native auto-compaction");
				const thoughts = a4.content.filter((b: any) => b.type === "thinking").map((b: any) => b.thinking).join("\n");
				assert.match(thoughts, /Antigravity auto-compacted context \(515,000 → 95,000 tokens\)/);
				assert.ok(emitted.some((e) => e?.deferred === true), "native compaction drop emits deferred AGY_COMPACTED_EVENT");
			} finally {
				await pi.fire("session_shutdown");
			}
		});
		W.hit("native_override_recycle_and_drop");
	}

	// 5. Review fixes:
	//    - Model switch from 200k model to 1M model uses new model's window (never stale previous model's contextSize)
	//    - Native compaction during a turn with changed system prompt sections preserves the section-hash reset (next turn re-sends delta)
	//    - DECKHAND_NO_TOOLS=1 on agy 1.6.1 receives AGY_CLI_AUTO_COMPACT_OVERRIDE on turn 1 (no wasteful recycle on turn 2)
	//    - unverified slash /compact clears observedContextUsed so next turn's smaller usage_update does not double-fire native compaction
	{
		// 5a. Model switch 200k -> 1M computes 400k immediately without stale 200k contextSize
		const fSw = fake();
		const aSw = signedInAccountsEnv({ FAKE_AGY_LOG: fSw.log, FAKE_AGY_VERSION: "1.6.1", FAKE_AGY_COMMANDS: "plan,learn,usage" });
		noteAgySeen(aSw.root, AGY, "1.6.1");
		await withEnv(aSw.env, async () => {
			const pi = await loadExtension(() => ({
				compaction: {
					enabled: true,
					reserveTokens: 16_384,
					modelOverrides: { "antigravity/gemini-3.8-pro": { reserveTokens: 600_000 } },
				},
			}));
			await pi.start();
			try {
				const p = prov(pi, "antigravity");
				const smallModel = { ...MODEL, id: "gemini-3.8-flash", contextWindow: 200_000 };
				const bigModel = { ...MODEL, id: "gemini-3.8-pro", contextWindow: 1_000_000 };
				const m1 = user("occupancy:170000/200000");
				const r1 = await drive(p.streamSimple(smallModel, { messages: [SYS, m1] }, { sessionId: "sw-1" }));
				assert.equal(r1.msg.stopReason, "stop");
				const starts1 = fSw.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts1.length, 1);
				assert.equal(starts1[0].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, String(200_000 - 16_384));
				// Switch to 1M model: must immediately recycle with 400000, NOT stale 200k-derived value
				const m2 = user("switched to 1M");
				const r2 = await drive(p.streamSimple(bigModel, { messages: [SYS, m1, r1.msg, m2] }, { sessionId: "sw-1" }));
				assert.equal(r2.msg.stopReason, "stop");
				assert.equal(r2.msg.responseId, r1.msg.responseId);
				const starts2 = fSw.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts2.length, 2);
				assert.equal(starts2[1].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, "400000");
			} finally {
				await pi.fire("session_shutdown");
			}
		});

		// 5b. Native compaction on a turn carrying changed system-prompt sections preserves reset (next turn re-sends delta)
		const ledSec = makeDir("sec-nat-");
		const rSec = rig(
			{ FAKE_AGY_VERSION: "1.6.1", FAKE_AGY_COMMANDS: "plan,learn,usage" },
			{
				ledgerDir: ledSec,
				compactionThreshold: () => 400_000,
				launch: (_k, opts) => ({
					env: {
						...rSecEnv,
						...(opts?.autoCompactThreshold ? { AGY_CLI_AUTO_COMPACT_OVERRIDE: String(opts.autoCompactThreshold) } : {}),
					},
				}),
			},
		);
		const rSecEnv = rSec.f.env;
		try {
			const sysV1 = "Base instructions.\n\n<available_skills>\n<skill><name>a</name><description>v1</description></skill>\n</available_skills>";
			const sysV2 = "Base instructions.\n\n<available_skills>\n<skill><name>a</name><description>v2</description></skill>\n</available_skills>";
			const msgs: any[] = [];
			const runWithSys = async (text: string, systemPrompt: string) => {
				msgs.push(user(text));
				const res = await drive(rSec.ag.provider.streamSimple(MODEL, { systemPrompt, messages: [...msgs] }, { sessionId: "pi-1" }));
				assertStreamContract(res.events, res.msg, { allowToolCalls: false });
				msgs.push(res.msg);
				return res;
			};
			await runWithSys("turn 1", sysV1);
			// Turn 2 sends changed section v2 AND triggers native compaction drop during the same turn
			await runWithSys("nativecompact:415000,95000", sysV2);
			// Turn 3 with same sysV2 must re-send the v2 delta because native compaction reset section hashes to base (v1)
			await runWithSys("turn 3 after native compact", sysV2);
			const prompts = rSec.f.read().filter((m) => m.method === "session/prompt");
			const p3Text = prompts.at(-1).params.prompt.map((b: any) => b.text).join("\n");
			assert.match(p3Text, /<description>v2<\/description>/, "turn after native compaction re-sends changed section delta");
		} finally {
			await rSec.ag.closeAll();
		}

		// 5c. DECKHAND_NO_TOOLS=1 on agy 1.6.1 receives AGY_CLI_AUTO_COMPACT_OVERRIDE on turn 1 with no wasteful recycle
		const fNt = fake();
		const aNt = signedInAccountsEnv({ FAKE_AGY_LOG: fNt.log, FAKE_AGY_VERSION: "1.6.1", FAKE_AGY_COMMANDS: "plan,learn,usage", DECKHAND_NO_TOOLS: "1" });
		noteAgySeen(aNt.root, AGY, "1.6.1");
		await withEnv(aNt.env, async () => {
			const pi = await loadExtension(() => ({ compaction: { enabled: true, reserveTokens: 600_000 } }));
			await pi.start();
			try {
				const { turn } = extensionConversation(pi);
				await turn("notools turn 1");
				await turn("notools turn 2");
				const starts = fNt.read().filter((m) => Array.isArray(m.argv));
				assert.equal(starts.length, 1, "DECKHAND_NO_TOOLS=1 does not wastefully recycle on turn 2");
				assert.equal(starts[0].env?.AGY_CLI_AUTO_COMPACT_OVERRIDE, "400000");
			} finally {
				await pi.fire("session_shutdown");
			}
		});

		// 5d. unverified slash /compact clears observedContextUsed so next turn's smaller usage_update does not double-fire
		const unvEvents: any[] = [];
		const rUnv = rig(
			{ FAKE_AGY_COMPACT: "no-usage" },
			{ compactionThreshold: () => 400_000, onCompacted: (ev) => unvEvents.push(ev) },
		);
		try {
			const t1 = await rUnv.turn("occupancy:410000");
			assert.equal(unvEvents.length, 0);
			const man = await rUnv.ag.compact("pi-1", MODEL.id, t1.msg);
			assert.equal(man.status, "unverified");
			const t2 = await rUnv.turn("occupancy:95000");
			const thoughts2 = t2.msg.content.filter((b: any) => b.type === "thinking").map((b: any) => b.thinking).join("\n");
			assert.doesNotMatch(thoughts2, /auto-compacted context/, "unverified /compact does not trigger spurious native drop on next turn");
			assert.equal(unvEvents.length, 0);
		} finally {
			await rUnv.ag.closeAll();
		}

		W.hit("review_fixes_all_five");
	}

	W.assertAll(["env_override_scrub_and_set", "unadvertised_compact_guarded", "manual_compact_detach_fallback", "native_override_recycle_and_drop", "review_fixes_all_five"]);
});

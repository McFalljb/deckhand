#!/usr/bin/env node
// A stand-in for Google's Antigravity CLI (`agy acp`, `agy acp --login`) for the tests: never a
// real agy, no network. Its initialize, its sign-in errors and its --login output are agy 1.5.18's,
// as a no-login handshake against the real binary showed (protocolVersion 1, agentInfo
// "Antigravity ACP Server" with a bare version; promptCapabilities image and embeddedContext, no
// audio; no mcpCapabilities); the rest is as t3code's fixtures and adapters have it (session/new
// with `model` and `thought_level` config options and modes;
// streamed agent_thought_chunk / agent_message_chunk / tool_call / tool_call_update / plan updates;
// session/cancel; session/request_permission, ask_question as `interaction_…`, elicitation).
//
// What a prompt does depends on its text: lines "run: <cmd>", "edit: <path>", "write: <path>",
// "read: <path>", "idonly: <cmd>", "mcp:", "switchmode:", "alwaysonly: <cmd>" (one permission
// request each, in t3code's fixtures' shapes), "elicitpick" (a form with a choice, a yes/no and a
// number), "crash", "permission", "question", "elicit", "fsread",
// "slow" (streams until cancelled), "stubborn" (ignores cancel), "late" (an update after the
// prompt ended), "refuse"; a line "occupancy:<tokens>" sends usage_update (window 1M).
// Bare /compact shrinks to 35k (and reports COMPACT_USAGE); FAKE_AGY_COMPACT can instead be noop,
// no-usage, capacity, error, slow, stubborn, permission, question-request or question. A prompt
// that starts with pi's summarization prompt is answered with a summary (FAKE_AGY_SUMMARY).
// Environment: FAKE_AGY_LOG (every message received, one JSON per line), FAKE_AGY_VERSION (default
// 1.5.18; some builds report agy_acp_server_1.5.12), FAKE_AGY_NO_IMAGE=1 (promptCapabilities.image false),
// FAKE_AGY_SIGNED_OUT=1 (no sign-in: authenticate prints the link; with --gemini-dir, signed in
// means the profile's acp_token.json exists, which --login writes and logout removes; agy's
// stored sign-in is never read by the client), FAKE_AGY_BROWSER_SIGNIN=1 (a browser sign-in
// completes), FAKE_AGY_SUBSCRIPTION=1,
// FAKE_AGY_AUTH_ONCE=1 (auth_required until authenticate), FAKE_AGY_NO_MODES=1 (modes by
// session/set_mode, not a config option), FAKE_AGY_LOGIN_CODE (the code --login accepts).
import fs from "node:fs";
import readline from "node:readline";
import { spawn as spawnChild } from "node:child_process";

const env = process.env;
// FAKE_AGY_USAGE=1: each permission-shaped turn reports this usage (a follow-up adds up)
const FAKE_USAGE = env.FAKE_AGY_USAGE === "1" ? { inputTokens: 100, outputTokens: 10, cachedReadTokens: 5 } : undefined;
// what a bare /compact and a summary for pi report spending
const COMPACT_USAGE = { inputTokens: 400, outputTokens: 60, cachedReadTokens: 50_000 };
const SUMMARY_USAGE = { inputTokens: 9_000, outputTokens: 700, cachedReadTokens: 0 };
const log = (x) => env.FAKE_AGY_LOG && fs.appendFileSync(env.FAKE_AGY_LOG, `${JSON.stringify(x)}\n`);
// how it ends: on stdin's end it exits, unless FAKE_AGY_HOLD_ON=1 (then it also ignores SIGTERM)
const HOLD_ON = env.FAKE_AGY_HOLD_ON === "1";
process.on("SIGTERM", () => {
	log({ event: "sigterm", t: Date.now() });
	if (!HOLD_ON) process.exit(0);
});
const send = (x) => process.stdout.write(`${JSON.stringify({ jsonrpc: "2.0", ...x })}\n`);
const LINK = "https://accounts.google.com/o/oauth2/auth?client_id=fake&redirect_uri=https%3A%2F%2Fantigravity.google%2Foauth-callback&response_type=code&state=s123";
const args = process.argv.slice(2);
const SEEN_ENV = ["GEMINI_HOME", "TMPDIR", "SSH_CONNECTION", "AGY_ACP_FORCE_FILE_STORAGE", "AGY_CLI_FORCE_FILE_TOKEN_STORAGE", "AGY_CLI_DISABLE_AUTO_UPDATE", "AGY_CLI_AUTO_COMPACT_OVERRIDE", "GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_CLOUD_PROJECT", "BROWSER", "ELECTRON_RUN_AS_NODE"];
// FAKE_AGY_CHILD=1: a child of its own (agy's tools run that way), which outlives it unless its group is ended
if (env.FAKE_AGY_CHILD === "1") {
	const c = spawnChild("sleep", ["60"], { stdio: "ignore" });
	log({ event: "child", pid: c.pid, pgid: process.pid });
	c.unref();
}
log({
	argv: args,
	pid: process.pid,
	cwd: process.cwd(),
	deckhandEnv: Object.keys(env).filter((k) => k.startsWith("DECKHAND_")),
	...(env.DECKHAND_AGY_FIRST !== undefined ? { deckhandFirst: env.DECKHAND_AGY_FIRST } : {}),
	env: Object.fromEntries(SEEN_ENV.filter((k) => env[k] !== undefined).map((k) => [k, env[k]])),
});
// the profile: --gemini-dir and --app-data-dir (joined beneath it), as agy takes them
const argOf = (name) => (args.indexOf(name) >= 0 ? args[args.indexOf(name) + 1] : undefined);
const profile = argOf("--gemini-dir");
const acpDir = profile ? `${profile}/${argOf("--app-data-dir") ?? "antigravity-acp"}` : undefined;
const tokenFile = acpDir ? `${acpDir}/acp_token.json` : undefined;
const settings = (() => {
	try {
		return JSON.parse(fs.readFileSync(`${acpDir}/settings.json`, "utf8"));
	} catch {
		return {};
	}
})();
// agy 1.5.18's storage, as the real one showed: one OS keychain entry for every profile (here a
// file, FAKE_AGY_KEYCHAIN, else $HOME/.fake-agy-keychain), written by --login unless
// AGY_CLI_FORCE_FILE_TOKEN_STORAGE=1 (then the profile's acp_token.json; AGY_ACP_FORCE_FILE_STORAGE
// and SSH_CONNECTION change nothing); a sign-in is read from the profile's file, else the keychain,
// in either mode.
const keychain = env.FAKE_AGY_KEYCHAIN || `${env.HOME}/.fake-agy-keychain`;
const fileMode = env.AGY_CLI_FORCE_FILE_TOKEN_STORAGE === "1";
const storedIn = () => (tokenFile && fs.existsSync(tokenFile) ? "file" : fs.existsSync(keychain) ? "keyring" : undefined);
const signedIn = () => (tokenFile ? !!storedIn() : env.FAKE_AGY_SIGNED_OUT !== "1");

if (args[0] !== "acp") {
	process.stderr.write("usage: agy acp [--login]\n");
	process.exit(2);
}
if (env.FAKE_AGY_STRICT_FLAGS === "1") {
	for (let i = 1; i < args.length; i++) {
		const a = args[i];
		if (a === "--gemini-dir" || a === "--app-data-dir") {
			i++;
		} else if (a === "--login") {
			// supported by all agy versions
		} else {
			process.stderr.write(`flag provided but not defined: ${a}\n`);
			process.exit(2);
		}
	}
}

if (args.includes("--login")) {
	// agy 1.5.18's own lines
	process.stdout.write("Open this link in a browser to log in with Google:\n");
	process.stdout.write(`  ${LINK}\n`);
	process.stdout.write("Then paste the authorization code, or the full URL of the page you land on, and press Enter:\n");
	const availableCommandsList = () => {
		if (env.FAKE_AGY_COMMANDS !== undefined) {
			return env.FAKE_AGY_COMMANDS.split(",")
				.map((s) => s.trim())
				.filter(Boolean)
				.map((name) => ({ name, description: name }));
		}
		return [{ name: "compact", description: "Compact" }];
	};
	const advertiseCommands = (sid) => {
		if (env.FAKE_AGY_NO_INITIAL_COMMANDS === "1") return;
		update(sid, { sessionUpdate: "available_commands_update", availableCommands: availableCommandsList() });
	};

	const rl = readline.createInterface({ input: process.stdin });
	let answered = false;
	rl.once("line", (code) => {
		answered = true;
		log({ loginCode: code });
		const good = env.FAKE_AGY_LOGIN_CODE ?? "good-code";
		let pageCode;
		try {
			pageCode = new URL(code.trim()).searchParams.get("code");
		} catch {}
		if (code.trim() === good || pageCode === good) {
			if (fileMode && tokenFile) fs.writeFileSync(tokenFile, JSON.stringify({ fake: "not a real token" }));
			else if (!fileMode) fs.writeFileSync(keychain, JSON.stringify({ fake: "not a real token" }));
			log({ loginStored: fileMode ? "file" : "keyring" });
			process.stdout.write("\nSigned in.\n");
			process.exit(0);
		}
		process.stdout.write("\nThat code did not work.\n");
		process.exit(1);
	});
	rl.once("close", () => {
		if (answered) return;
		process.stdout.write("login cancelled: no authorization code was entered\n");
		process.exit(1);
	});
} else {
	serve();
}

function serve() {
	let authed = env.FAKE_AGY_AUTH_ONCE !== "1" && env.FAKE_AGY_SIGNED_OUT !== "1";
	let nextReq = 1000;
	let seq = 0;
	const waiting = new Map(); // our requests to the client, by id
	const sessions = new Map();
	let active; // the running prompt: { sessionId, id, cancelled, timer, stubborn }
	const sessionStore = acpDir ? `${acpDir}/fake-sessions.json` : env.FAKE_AGY_LOG ? `${env.FAKE_AGY_LOG}.sessions.json` : undefined;
	const readStore = () => {
		if (!sessionStore) return {};
		try {
			return JSON.parse(fs.readFileSync(sessionStore, "utf8")) || {};
		} catch {
			return {};
		}
	};
	const persistSession = (s) => {
		if (!sessionStore) return;
		try {
			const all = readStore();
			all[s.id] = {
				model: s.model,
				thinking: s.thinking,
				turns: s.turns,
				...(s.used !== undefined ? { used: s.used } : {}),
				...(s.size !== undefined ? { size: s.size } : {}),
			};
			fs.writeFileSync(sessionStore, JSON.stringify(all));
		} catch {}
	};

	const ask = (method, params) =>
		new Promise((resolve) => {
			const id = nextReq++;
			waiting.set(id, resolve);
			send({ id, method, params });
		});
	const update = (sessionId, u) => send({ method: "session/update", params: { sessionId, update: u } });
	// FAKE_AGY_NO_MODE_AT_ALL=1: neither a mode option nor modes; FAKE_AGY_RESUME_NO_MODES=1: a
	// resumed session reports none; FAKE_AGY_MODE_STUCK=1: setting the mode leaves it as it was;
	// FAKE_AGY_NO_MODEL_OPTION=1: no model option; FAKE_AGY_NO_RESUME=1: no session/resume
	const noModes = (s) => env.FAKE_AGY_NO_MODE_AT_ALL === "1" || (s.resumed && env.FAKE_AGY_RESUME_NO_MODES === "1");
	const thinkingOptionsFor = (modelId) => {
		const raw = env.FAKE_AGY_THINKING_LEVELS;
		let levels = ["low", "high"];
		if (raw) {
			if (raw.includes("=")) {
				const byModel = new Map(
					raw.split(";").filter(Boolean).map((entry) => {
						const [k, v = ""] = entry.split("=");
						return [k.trim(), v.split(",").map((x) => x.trim()).filter(Boolean)];
					}),
				);
				levels = byModel.get(modelId) ?? byModel.get("*") ?? levels;
			} else {
				levels = raw.split(",").map((x) => x.trim()).filter(Boolean);
			}
		}
		return levels.map((value) => ({ value, name: value[0].toUpperCase() + value.slice(1) }));
	};
	const configOptions = (s) => [
		...(env.FAKE_AGY_NO_MODES === "1" || noModes(s) ? [] : [{ id: "mode", name: "Mode", category: "mode", type: "select", currentValue: s.mode, options: [{ value: "default", name: "Default" }, { value: "auto", name: "Auto" }] }]),
		...(env.FAKE_AGY_NO_MODEL_OPTION === "1" ? [] : [{
			id: "model",
			name: "Model",
			category: "model",
			type: "select",
			currentValue: s.model,
			options: [
				{ value: "gemini-3.8-pro", name: "Gemini 3.8 Pro", description: "Most capable" },
				{ group: "Fast", name: "Fast", options: [{ value: "gemini-3.8-flash", name: "Gemini 3.8 Flash" }] },
			],
		}]),
		{ id: "thinking_level", name: "Thinking level", category: "thought_level", type: "select", currentValue: s.thinking, options: thinkingOptionsFor(s.model) },
	];
	const newSession = (id, seed) => {
		const s = {
			id,
			mode: "auto",
			model: seed?.model ?? "gemini-3.8-pro",
			thinking: seed?.thinking ?? "high",
			turns: seed?.turns ?? 0,
			...(seed?.used !== undefined ? { used: seed.used } : {}),
			...(seed?.size !== undefined ? { size: seed.size } : {}),
			mcpClients: new Map(),
		};
		sessions.set(id, s);
		persistSession(s);
		return s;
	};
	const closeMcp = (s) => {
		for (const c of s?.mcpClients?.values?.() ?? []) {
			try { c.child.kill("SIGTERM"); } catch {}
		}
		s?.mcpClients?.clear?.();
	};
	const connectMcp = async (s, servers) => {
		if (!Array.isArray(servers) || !servers.length || env.FAKE_AGY_SKIP_MCP === "1") return;
		for (const srv of servers) {
			if (!srv?.name || !srv?.command) continue;
			const child = spawnChild(srv.command, Array.isArray(srv.args) ? srv.args : [], { stdio: ["pipe", "pipe", "pipe"] });
			const pending = new Map();
			let nextMcpId = 1;
			let listChangedCount = 0;
			const req = (method, params) => new Promise((resolve, reject) => {
				const rid = nextMcpId++;
				pending.set(rid, resolve);
				child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id: rid, method, params })}\n`);
				setTimeout(() => { if (pending.delete(rid)) reject(new Error(`mcp timeout: ${method}`)); }, 5000).unref?.();
			});
			const rlMcp = readline.createInterface({ input: child.stdout });
			rlMcp.on("line", (line) => {
				let m;
				try { m = JSON.parse(line); } catch { return; }
				if (m.method === "notifications/tools/list_changed") {
					listChangedCount++;
					log({ mcpListChanged: srv.name, count: listChangedCount });
					if (env.FAKE_AGY_IGNORE_LIST_CHANGED !== "1") {
						void req("tools/list", {}).then((refreshed) => {
							const tools = refreshed?.tools ?? [];
							const entry = s.mcpClients.get(srv.name);
							if (entry) entry.tools = tools;
							log({ mcpRefreshed: srv.name, tools: tools.map((t) => t.name) });
						}).catch(() => {});
					}
					return;
				}
				const r = pending.get(m.id);
				if (r) {
					pending.delete(m.id);
					r(m.result ?? { error: m.error });
				}
			});
			const init = await req("initialize", { protocolVersion: "2024-11-05", capabilities: {}, clientInfo: { name: "fake-agy", version: "1.5.18" } });
			child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", method: "notifications/initialized" })}\n`);
			const listed = await req("tools/list", {});
			log({ mcpConnected: srv.name, instructions: init?.instructions, tools: (listed?.tools ?? []).map((t) => t.name), schemas: listed?.tools ?? [] });
			s.mcpClients.set(srv.name, { child, req, tools: listed?.tools ?? [] });
		}
	};
	const setup = (s) => ({
		sessionId: s.id,
		configOptions: configOptions(s),
		...(env.FAKE_AGY_NO_MODES === "1" && !noModes(s) ? { modes: { currentModeId: s.mode, availableModes: [{ id: "default", name: "Default" }, { id: "auto", name: "Auto" }] } } : {}),
	});

	function drift(s, what) {
		if (what === "mode") {
			s.mode = "auto";
			s.drifted = true;
			update(s.id, { sessionUpdate: "current_mode_update", currentModeId: "auto" });
		} else if (what === "thinking") {
			s.thinking = "low";
			update(s.id, { sessionUpdate: "config_option_update", configOptions: configOptions(s) });
		} else if (what === "model") {
			s.model = "gemini-3.8-flash";
			update(s.id, { sessionUpdate: "config_option_update", configOptions: configOptions(s) });
		}
	}

	async function prompt(id, p) {
		const s = sessions.get(p.sessionId);
		if (!s) return send({ id, error: { code: -32002, message: "Session not found" } });
		const text = (p.prompt ?? []).filter((b) => b.type === "text").map((b) => b.text).join("\n");
		// what the prompt does depends on its last text block (the user's message; catch-up text comes first)
		const said = (p.prompt ?? []).filter((b) => b.type === "text").at(-1)?.text ?? "";
		const images = (p.prompt ?? []).filter((b) => b.type === "image").length;
		if (!s.pendingQuestion && p.prompt?.length === 1 && text === "/compact") {
			const behavior = env.FAKE_AGY_COMPACT;
			const turn = { sessionId: s.id, id, stubborn: behavior === "stubborn" };
			active = turn;
			const end = (stopReason) => {
				if (active !== turn) return;
				active = undefined;
				send({ id, result: { stopReason } });
			};
			turn.end = end;
			if (s.mode !== "default" || behavior === "error") {
				active = undefined;
				return send({ id, error: { code: -32603, message: "compact failed" } });
			}
			if (behavior === "slow" || behavior === "stubborn") return;
			if (behavior === "question") {
				update(s.id, { sessionUpdate: "tool_call", toolCallId: "compact-question", title: "Run ask_question" });
				return; // waits for cancel just like the slow case
			}
			if (behavior === "permission" || behavior === "question-request") {
				const toolCallId = behavior === "permission" ? "compact-permission" : "interaction_compact";
				const cancel = new Promise((resolve) => (turn.end = resolve));
				await Promise.all([cancel, ask("session/request_permission", { sessionId: s.id, toolCall: { toolCallId, title: "Unexpected compact permission" }, options: [
					{ optionId: "allow", kind: "allow_once" }, { optionId: "deny", kind: "reject_once" },
				] })]);
				return end("cancelled");
			}
			if (
				behavior === "summarizer" ||
				behavior === "summarizer-below" ||
				behavior === "summarizer-thoughts-in-total" ||
				behavior === "summarizer-small-noop" ||
				behavior === "summarizer-no-usage" ||
				behavior === "summarizer-chat" ||
				behavior === "summarizer-tool"
			) {
				const prior = s.used ?? 10_000;
				const outputTokens = 4_532;
				const thoughtTokens = 149;
				const cachedReadTokens = behavior === "summarizer-below" ? Math.max(0, prior - 20_000) : Math.max(0, prior - 1_000);
				const inputTokens = behavior === "summarizer-below" ? 1_000 : prior - cachedReadTokens + 968;
				const baseTotal = inputTokens + cachedReadTokens + outputTokens;
				const totalTokens = behavior === "summarizer-thoughts-in-total" ? baseTotal + thoughtTokens : baseTotal;
				if (behavior === "summarizer-tool") update(s.id, { sessionUpdate: "tool_call", toolCallId: "compact-tool", title: "Read file" });
				if (behavior === "summarizer-chat") update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "I don't know how to compact." } });
				if (behavior === "summarizer-small-noop") {
					update(s.id, { sessionUpdate: "usage_update", used: prior, size: s.size ?? 1_000_000 });
					active = undefined;
					return send({ id, result: { stopReason: "end_turn", usage: { inputTokens: 20, outputTokens: 5 } } });
				}
				if (behavior === "summarizer-no-usage") {
					active = undefined;
					return send({ id, result: { stopReason: "end_turn", usage: { outputTokens: 5, totalTokens: prior } } });
				}
				update(s.id, { sessionUpdate: "usage_update", used: baseTotal, size: s.size ?? 1_000_000 });
				active = undefined;
				return send({ id, result: { stopReason: "end_turn", usage: { inputTokens, outputTokens, cachedReadTokens, cachedWriteTokens: 0, thoughtTokens, totalTokens } } });
			}
			// Sequence mode: FAKE_AGY_COMPACT=summarizer,summarizer-chat lets a test exercise two distinct /compact replies in one session.
			if (behavior?.includes(",")) {
				const seq = (s.compactSeq ??= behavior.split(","));
				const step = seq.length > 1 ? seq.shift() : seq[0];
				const prior = s.used ?? 10_000;
				const outputTokens = 4_532;
				const cachedReadTokens = Math.max(0, prior - 1_000);
				const inputTokens = prior - cachedReadTokens + 968;
				const totalTokens = inputTokens + cachedReadTokens + outputTokens;
				if (step === "summarizer-tool") update(s.id, { sessionUpdate: "tool_call", toolCallId: "compact-tool", title: "Read file" });
				if (step === "summarizer-chat") update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Nothing to compact." } });
				update(s.id, { sessionUpdate: "usage_update", used: totalTokens, size: s.size ?? 1_000_000 });
				active = undefined;
				return send({ id, result: { stopReason: "end_turn", usage: { inputTokens, outputTokens, cachedReadTokens, cachedWriteTokens: 0, thoughtTokens: 149, totalTokens } } });
			}
			if (behavior !== "no-usage") {
				const used = behavior === "noop" ? s.used : behavior === "capacity" ? undefined : (s.used = 35_000);
				update(s.id, { sessionUpdate: "usage_update", used, size: s.size ?? 1_000_000 });
			}
			update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Compacted the provider context." } });
			if (active !== turn) return;
			active = undefined;
			return send({ id, result: { stopReason: "end_turn", usage: COMPACT_USAGE } });
		}
		// pi's own summary (lib/antigravity.ts summarize): a summary naming the prompt's length, with
		// SUMMARY_USAGE; FAKE_AGY_SUMMARY=error, empty, stall (never answers, ignores cancel),
		// refused-cancel (asks to run a tool, then ends cancelled), refused-text (asks, then ends
		// end_turn with partial text), question (agy's ask_question), slow (answers in 400 ms),
		// tool (an auto-approved tool call, no request; the tool "runs" 500 ms on unless agy is stopped;
		// ignores cancel), trickle:<n> (n chunks 100 ms apart, then the answer; append :stall
		// to wait for cancel instead), or toolong:<chars> (Prompt is too long above that many characters)
		if (text.startsWith("You are a context summarization assistant")) {
			const how = env.FAKE_AGY_SUMMARY ?? "";
			const convEnd = Math.max(text.lastIndexOf("\n</conversation>"), text.lastIndexOf("\n\n# Instructions"));
			log({ event: "summary", chars: text.length, head: text.slice(0, 300), leftOut: text.includes("[The start of this conversation is left out"), conversationEnd: convEnd < 0 ? "" : text.slice(Math.max(0, convEnd - 200), convEnd) });
			const turn = { sessionId: s.id, id, stubborn: how === "stall" || how === "tool" };
			active = turn;
			const finish = (result) => {
				if (active === turn) active = undefined;
				send({ id, result });
			};
			turn.end = (stopReason) => finish({ stopReason });
			const toolong = /^toolong:(\d+)$/.exec(how);
			if (how === "error" || (toolong && text.length > Number(toolong[1]))) {
				active = undefined;
				return send({ id, error: { code: -32603, message: "Prompt is too long" } });
			}
			if (how === "stall") return;
			if (how === "tool") {
				update(s.id, { sessionUpdate: "tool_call", toolCallId: "sum-run", title: "Run make clean", kind: "execute", status: "in_progress" });
				return void setTimeout(() => log({ event: "summary-tool-ran" }), 500);
			}
			if (how === "refused-cancel" || how === "refused-text") {
				const r = await ask("session/request_permission", { sessionId: s.id, toolCall: { toolCallId: "sum-tool", title: "Read src/main.ts", kind: "read" }, options: [
					{ optionId: "allow", kind: "allow_once" }, { optionId: "deny", kind: "reject_once" },
				] });
				log({ event: "summary-permission", answer: r });
				if (how === "refused-cancel") return finish({ stopReason: "cancelled" });
				update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Let me check the file first." } });
				return finish({ stopReason: "end_turn", usage: SUMMARY_USAGE });
			}
			if (how === "question") {
				update(s.id, { sessionUpdate: "tool_call", toolCallId: "sum-q", title: "Run ask_question", kind: "other", status: "pending" });
				update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "Which part should I summarize?\n- [1] All" } });
				return finish({ stopReason: "end_turn", usage: SUMMARY_USAGE });
			}
			const answerIt = () => {
				if (active !== turn) return;
				if (how !== "empty") update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `## Goal\nSummary of ${text.length} chars` } });
				finish({ stopReason: "end_turn", usage: SUMMARY_USAGE });
			};
			if (how === "slow") return void setTimeout(answerIt, 400);
			const trickle = /^trickle:(\d+)(:stall)?$/.exec(how);
			if (trickle) {
				let sent = 0;
				const tick = () => {
					if (active !== turn) return;
					if (sent++ >= Number(trickle[1])) return trickle[2] ? undefined : answerIt();
					update(s.id, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `part ${sent}. ` } });
					setTimeout(tick, 100);
				};
				return tick();
			}
			return answerIt();
		}
		const occupancy = /^occupancy:(\d+)(?:\/(\d+))?$/m.exec(said);
		if (occupancy) {
			s.used = Number(occupancy[1]);
			s.size = occupancy[2] ? Number(occupancy[2]) : (s.size ?? 1_000_000);
			update(s.id, { sessionUpdate: "usage_update", used: s.used, size: s.size });
		}
		s.turns++;
		persistSession(s);
		const turn = { sessionId: s.id, id, cancelled: false, stubborn: /stubborn/.test(said) };
		active = turn;
		// agy changing its own mode or model: FAKE_AGY_DRIFT_DURING=mode|thinking (in turn 1, before its
		// answer), FAKE_AGY_DRIFT_BETWEEN=mode|model (just after turn 1 ended); FAKE_AGY_DRIFT_STICKY=1:
		// a drifted mode cannot be set back
		if (s.turns === 1 && env.FAKE_AGY_DRIFT_DURING) drift(s, env.FAKE_AGY_DRIFT_DURING);
		const end = (stopReason, usage) => {
			if (active === turn) active = undefined;
			send({ id, result: { stopReason, ...(usage ? { usage } : {}) } });
			if (s.turns === 1 && env.FAKE_AGY_DRIFT_BETWEEN) setTimeout(() => drift(s, env.FAKE_AGY_DRIFT_BETWEEN), 5);
		};
		const sid = s.id;
		if (/crash/.test(said)) {
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "about to" } });
			setTimeout(() => process.exit(3), 20);
			return;
		}
		if (/refuse/.test(said) && !s.pendingAsks) return end("refusal");
		// agy 1.5.18 as logged: an ask_question it waits on, answered by the next prompt ("Responding
		// to pending ask_question"): its tool call, then its choices in its message, then end_turn
		if (s.pendingQuestion) {
			s.pendingQuestion = false;
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "call_askq", status: "completed" });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `answered: ${said}` } });
			return end("end_turn");
		}
		if (/^askq$/m.test(said)) {
			update(sid, { sessionUpdate: "tool_call", toolCallId: "call_askq", title: "Run ask_question", kind: "other", status: "pending" });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "\nWhat should I name the new file?\n- [1] (Recommended) scratch.md\n- [2] todo.md\n- [3] summary.txt\n" } });
			s.pendingQuestion = true;
			return end("end_turn");
		}
		// midturn:<scenario> — deterministic multi-step single-turn scenarios for mid-turn auto-compaction tests.
		if (s.midturnStage === "after-step1") {
			s.midturnStage = undefined;
			s.used = 85_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "tool_call", toolCallId: "mt_2", title: "Edit file B", kind: "edit", status: "in_progress" });
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "mt_2", status: "completed" });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `continued-done: ${said}` } });
			return end("end_turn", { inputTokens: 200, outputTokens: 20, cachedReadTokens: 50 });
		}
		if (s.midturnStage === "after-parallel") {
			s.midturnStage = undefined;
			s.used = 60_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "parallel-continued" } });
			return end("end_turn", { inputTokens: 150, outputTokens: 15, cachedReadTokens: 25 });
		}
		if (s.midturnStage === "after-approval") {
			s.midturnStage = undefined;
			s.used = 70_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "approval-continued" } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		if (s.midturnStage === "after-mcp-parked") {
			s.midturnStage = undefined;
			s.used = 65_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "mcp-parked-continued" } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		if (s.midturnStage === "after-late-race") {
			s.midturnStage = undefined;
			s.used = 55_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "late-race-continued" } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		if (s.midturnStage === "after-usage-after-tool") {
			s.midturnStage = undefined;
			s.used = 50_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "usage-after-tool-continued" } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		if (s.midturnStage === "after-batch-gaps" || s.midturnStage === "after-reply-then-batch") {
			const text = `${s.midturnStage.slice("after-".length)}-continued`;
			s.midturnStage = undefined;
			s.used = 60_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		if (s.midturnStage === "noop-leg2") {
			s.midturnStage = undefined;
			s.used = 425_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "tool_call", toolCallId: "noop_2", title: "Read noop2.ts", kind: "read", status: "in_progress" });
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "noop_2", status: "completed" });
			turn.end = (reason) => {
				clearTimeout(turn.timer);
				if (reason === "cancelled") log({ midturnEvent: "noop_leg2_unexpected_cancel" });
				end(reason);
			};
			turn.timer = setTimeout(() => {
				update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "noop-finished" } });
				end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
			}, 50);
			return;
		}
		if (s.midturnStage === "loop-max") {
			const n = (s.midturnCount ?? 0) + 1;
			s.used = 420_000 + n * 30_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "tool_call", toolCallId: `max_${n}`, title: `Read max_${n}.ts`, kind: "read", status: "in_progress" });
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: `max_${n}`, status: "completed" });
			turn.end = (reason) => {
				clearTimeout(turn.timer);
				if (reason === "cancelled") {
					s.midturnCount = n;
					log({ midturnEvent: `max_cancelled_${n}` });
				}
				end(reason);
			};
			// Legs 1..5 expect mid-turn cancel (generous 5s safety timeout); leg 6 expects NO cancel (50ms window).
			const waitMs = (s.midturnCount ?? 0) < 6 ? 5000 : 50;
			turn.timer = setTimeout(() => {
				s.midturnStage = undefined;
				update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `max-reached:${s.midturnCount ?? 0}` } });
				end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
			}, waitMs);
			return;
		}
		if (s.midturnStage === "two-leg2") {
			s.midturnStage = "two-leg2-active";
			s.used = 120_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "tool_call", toolCallId: "two_2a", title: "Read two2a.ts", kind: "read", status: "in_progress" });
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "two_2a", status: "completed" });
			turn.end = (reason) => {
				clearTimeout(turn.timer);
				if (reason === "cancelled") {
					if (s.midturnStage === "two-leg2-active") log({ midturnEvent: "two_early_cancel_at_120k" });
					else s.midturnStage = "two-leg3";
				}
				end(reason);
			};
			turn.timer = setTimeout(() => {
				s.midturnStage = "two-leg2-over";
				s.used = 410_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "two_2b", title: "Read two2b.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "two_2b", status: "completed" });
				turn.timer = setTimeout(() => {
					s.midturnStage = undefined;
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "two-missed-second-compact" } });
					end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
				}, 5000);
			}, 40);
			return;
		}
		if (s.midturnStage === "two-leg3") {
			s.midturnStage = undefined;
			s.used = 90_000;
			s.size = 1_000_000;
			update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "two-compacts-done" } });
			return end("end_turn", { inputTokens: 100, outputTokens: 10, cachedReadTokens: 10 });
		}
		const midturnMatch = /^midturn:(\S+)$/m.exec(said);
		if (midturnMatch) {
			const sc = midturnMatch[1];
			if (sc === "steps") {
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "mt_1", title: "Read file A", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "mt_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") s.midturnStage = "after-step1";
					end(reason, { inputTokens: 300, outputTokens: 30, cachedReadTokens: 100 });
				};
				turn.timer = setTimeout(() => {
					s.used = 820_000;
					update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "uncompacted-finish" } });
					end("end_turn", { inputTokens: 900, outputTokens: 90, cachedReadTokens: 500 });
				}, 5000);
				return;
			}
			if (sc === "parallel") {
				s.used = 420_000;
				s.size = 1_000_000;
				let bothDone = false;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "par_1", title: "Read 1", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "par_2", title: "Read 2", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "par_1", status: "completed" });
				log({ midturnEvent: "par_1_done" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						log({ midturnEvent: bothDone ? "cancelled_after_both" : "cancelled_while_par_2_running" });
						if (bothDone) s.midturnStage = "after-parallel";
					}
					end(reason);
				};
				turn.timer = setTimeout(() => {
					bothDone = true;
					update(sid, { sessionUpdate: "tool_call_update", toolCallId: "par_2", status: "completed" });
					log({ midturnEvent: "par_2_done" });
					turn.timer = setTimeout(() => {
						update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "parallel-no-compact" } });
						end("end_turn");
					}, 5000);
				}, 50);
				return;
			}
			if (sc === "text-only") {
				s.used = 450_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "part1 " } });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") log({ midturnEvent: "cancelled_text_only" });
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "part2" } });
					end("end_turn");
				}, 50);
				return;
			}
			if (sc === "race-end-turn") {
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "race_1", title: "Read race.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "race_1", status: "completed" });
				// Deterministic race: as soon as session/cancel arrives, answer end_turn instead of cancelled
				// (simulating agy having already committed its final end_turn before seeing session/cancel).
				turn.end = () => {
					clearTimeout(turn.timer);
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "raced-final-answer" } });
					end("end_turn");
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "race-timed-out" } });
					end("end_turn");
				}, 5000);
				return;
			}
			if (sc === "loop-noop") {
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "noop_1", title: "Read noop1.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "noop_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") s.midturnStage = "noop-leg2";
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "noop-no-compact" } });
					end("end_turn");
				}, 5000);
				return;
			}
			if (sc === "loop-max") {
				s.midturnCount = 0;
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "max_0", title: "Read max_0.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "max_0", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						s.midturnCount = 1;
						s.midturnStage = "loop-max";
						log({ midturnEvent: "max_cancelled_0" });
					}
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "max-no-compact" } });
					end("end_turn");
				}, 5000);
				return;
			}
			if (sc === "two-compacts") {
				s.used = 450_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "two_1", title: "Read two1.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "two_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") s.midturnStage = "two-leg2";
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "two-no-compact" } });
					end("end_turn");
				}, 5000);
				return;
			}
			if (sc === "slow-cancel") {
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "sc_1", title: "Read slowcancel.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "sc_1", status: "completed" });
				let cancelScheduled = false;
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						if (cancelScheduled) return;
						cancelScheduled = true;
						log({ midturnEvent: "slow_cancel_received" });
						turn.timer = setTimeout(() => end("cancelled"), 250);
						return;
					}
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "slow-cancel-finished" } });
					end("end_turn");
				}, 5000);
				return;
			}
			if (sc === "stubborn-cancel") {
				s.used = 420_000;
				s.size = 1_000_000;
				turn.stubborn = true;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "st_1", title: "Read stubborn.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "st_1", status: "completed" });
				turn.timer = setTimeout(() => end("end_turn"), 10_000);
				return;
			}
			if (sc === "approval") {
				s.used = 420_000;
				s.size = 1_000_000;
				let approved = false;
				const opts = [
					{ optionId: "once", name: "Allow", kind: "allow_once" },
					{ optionId: "deny", name: "Deny", kind: "reject_once" },
				];
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				// Open a permission request WITHOUT adding its id to titles, then finish a separate tool
				// so titles.size === 0 while pendingApprovals === 1.
				const permPromise = ask("session/request_permission", {
					sessionId: sid,
					toolCall: { toolCallId: "ap_perm", title: "run_command", kind: "execute", status: "pending", rawInput: { CommandLine: "echo hi", Cwd: process.cwd() } },
					options: opts,
				});
				update(sid, { sessionUpdate: "tool_call", toolCallId: "ap_1", title: "Read ap1.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "ap_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						log({ midturnEvent: approved ? "cancelled_after_approval" : "cancelled_during_approval" });
						if (approved) s.midturnStage = "after-approval";
					}
					end(reason);
				};
				void permPromise.then(() => {
					if (turn.cancelled) return;
					approved = true;
					log({ midturnEvent: "approval_resolved" });
					update(sid, { sessionUpdate: "tool_call", toolCallId: "ap_2", title: "Read ap2.ts", kind: "read", status: "in_progress" });
					update(sid, { sessionUpdate: "tool_call_update", toolCallId: "ap_2", status: "completed" });
					turn.timer = setTimeout(() => {
						update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "approval-no-compact" } });
						end("end_turn");
					}, 5000);
				});
				return;
			}
			if (sc === "mcp-parked") {
				const client = [...s.mcpClients.values()][0];
				s.used = 420_000;
				s.size = 1_000_000;
				let mcpDone = false;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						log({ midturnEvent: mcpDone ? "cancelled_after_mcp" : "cancelled_while_mcp_parked" });
						if (mcpDone) s.midturnStage = "after-mcp-parked";
					}
					end(reason);
				};
				const mcpCall = client.req("tools/call", { name: "desk_state", arguments: {} });
				// Complete a non-MCP tool while desk_state is parked so titles.size === 0 during park: once
				// FAKE_AGY_AUX_GATE (a file) exists, which the test makes when pi has parked the call
				const aux = () => {
					if (turn.cancelled || mcpDone) return;
					if (env.FAKE_AGY_AUX_GATE && !fs.existsSync(env.FAKE_AGY_AUX_GATE)) return void setTimeout(aux, 10);
					update(sid, { sessionUpdate: "tool_call", toolCallId: "aux_1", title: "Read aux.ts", kind: "read", status: "in_progress" });
					update(sid, { sessionUpdate: "tool_call_update", toolCallId: "aux_1", status: "completed" });
					log({ event: "aux-sent" });
				};
				setTimeout(aux, 15);
				void mcpCall.then(() => {
					if (turn.cancelled) return;
					mcpDone = true;
					log({ midturnEvent: "mcp_resolved" });
					update(sid, { sessionUpdate: "tool_call", toolCallId: "post_mcp", title: "Read post.ts", kind: "read", status: "in_progress" });
					update(sid, { sessionUpdate: "tool_call_update", toolCallId: "post_mcp", status: "completed" });
					turn.timer = setTimeout(() => {
						update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "mcp-parked-no-compact" } });
						end("end_turn");
					}, 5000);
				});
				return;
			}
			if (sc === "mcp-late-race") {
				const client = [...s.mcpClients.values()][0];
				s.used = 420_000;
				s.size = 1_000_000;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "lr_1", title: "Read late.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "lr_1", status: "completed" });
				let handlingCancel = false;
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						if (handlingCancel) return;
						handlingCancel = true;
						void client.req("tools/call", { name: "desk_state", arguments: {} }).then((res) => {
							const txt = (res?.content ?? []).filter((b) => b.type === "text").map((b) => b.text).join("|");
							log({ midturnEvent: "late_mcp_result", isError: res?.isError === true, text: txt });
							s.midturnStage = "after-late-race";
							end("cancelled");
						});
						return;
					}
					end(reason);
				};
				turn.timer = setTimeout(() => {
					update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "late-race-no-compact" } });
					end("end_turn");
				}, 5000);
				return;
			}
			// agy announces a tool only when it starts running: one batch of three tools run one after
			// another, 150 ms between one finishing and the next being announced, over the threshold
			if (sc === "batch-gaps") {
				s.used = 420_000;
				s.size = 1_000_000;
				let done = 0;
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						log({ midturnEvent: `bg_cancelled_after_${done}` });
						s.midturnStage = "after-batch-gaps";
					}
					end(reason);
				};
				const run = () => {
					const n = done + 1;
					update(sid, { sessionUpdate: "tool_call", toolCallId: `bg_${n}`, title: `Edit bg${n}.ts`, kind: "edit", status: "in_progress" });
					update(sid, { sessionUpdate: "tool_call_update", toolCallId: `bg_${n}`, status: "completed" });
					done = n;
					log({ midturnEvent: `bg_${n}_done` });
					turn.timer = n < 3 ? setTimeout(run, 150) : setTimeout(() => {
						update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "batch-gaps-no-compact" } });
						end("end_turn");
					}, 5000);
				};
				run();
				return;
			}
			// a finished tool batch, then a reply with no thought or message text whose usage_update
			// crosses the threshold, then 40 ms later agy starts that reply's tool
			if (sc === "reply-then-batch") {
				s.used = 300_000;
				s.size = 1_000_000;
				let phase = "first-batch";
				update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
				update(sid, { sessionUpdate: "tool_call", toolCallId: "rb_1", title: "Read rb1.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "rb_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") {
						log({ midturnEvent: `rb_cancelled_${phase}` });
						s.midturnStage = "after-reply-then-batch";
					}
					end(reason);
				};
				turn.timer = setTimeout(() => {
					phase = "before-second-batch";
					s.used = 420_000;
					update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
					turn.timer = setTimeout(() => {
						phase = "second-batch";
						update(sid, { sessionUpdate: "tool_call", toolCallId: "rb_2", title: "Edit rb2.ts", kind: "edit", status: "in_progress" });
						turn.timer = setTimeout(() => {
							phase = "after-second-batch";
							update(sid, { sessionUpdate: "tool_call_update", toolCallId: "rb_2", status: "completed" });
							turn.timer = setTimeout(() => {
								update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "reply-then-batch-no-compact" } });
								end("end_turn");
							}, 5000);
						}, 100);
					}, 40);
				}, 30);
				return;
			}
			if (sc === "usage-after-tool") {
				update(sid, { sessionUpdate: "tool_call", toolCallId: "uat_1", title: "Read uat.ts", kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: "uat_1", status: "completed" });
				turn.end = (reason) => {
					clearTimeout(turn.timer);
					if (reason === "cancelled") s.midturnStage = "after-usage-after-tool";
					end(reason);
				};
				turn.timer = setTimeout(() => {
					s.used = 420_000;
					s.size = 1_000_000;
					update(sid, { sessionUpdate: "usage_update", used: s.used, size: s.size });
					turn.timer = setTimeout(() => {
						update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "usage-after-tool-no-compact" } });
						end("end_turn");
					}, 5000);
				}, 20);
				return;
			}
		}
		// usage-update: simulates a long multi-step turn where PromptResponse.usage sums many internal
		// LLM calls (e.g. 15M tokens) while ACP usage_update reports actual context occupancy (used/size).
		if (/^usage-update$/m.test(said)) {
			update(sid, { sessionUpdate: "usage_update", used: 184_000, size: 250_000 });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "done with usage_update" } });
			return end("end_turn", { inputTokens: 655_853, outputTokens: 89_203, cachedReadTokens: 14_862_409 });
		}
		// multi-round-no-update: simulates a multi-round turn with NO usage_update and a 15M summed PromptResponse.usage
		if (/^multi-round-no-update$/m.test(said)) {
			for (let r = 0; r < 5; r++) {
				update(sid, { sessionUpdate: "tool_call", toolCallId: `mr_${r}`, title: `Read f${r}.ts`, kind: "read", status: "in_progress" });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId: `mr_${r}`, status: "completed" });
			}
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "done multi-round" } });
			return end("end_turn", { inputTokens: 600_000, outputTokens: 60_000, cachedReadTokens: 1_140_000 });
		}
		if (/^mcp-drop$/m.test(said)) {
			closeMcp(s);
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "dropped mcp" } });
			return end("end_turn", FAKE_USAGE);
		}
		if (/^read-deny-list$/m.test(said)) {
			const p = env.DECKHAND_AGY_FIRST;
			let body = "<unset>";
			if (p !== undefined) {
				try {
					body = fs.readFileSync(p, "utf8");
				} catch {
					body = "<unreadable>";
				}
			}
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `deny-list:${JSON.stringify({ path: p ?? null, body })}` } });
			return end("end_turn", FAKE_USAGE);
		}
		// mcp-call: <toolName> <jsonArgs> (concurrent batch) or mcp-seq: <toolName> <jsonArgs> (sequential within one turn)
		const mcpSeq = said.split("\n").map((l) => /^mcp-seq:\s*(\S+)\s*(.*)$/.exec(l.trim())).filter(Boolean);
		const mcpLines = mcpSeq.length ? mcpSeq : said.split("\n").map((l) => /^mcp-call:\s*(\S+)\s*(.*)$/.exec(l.trim())).filter(Boolean);
		if (mcpLines.length) {
			const client = [...s.mcpClients.values()][0];
			const serverName = [...s.mcpClients.keys()][0] ?? "deckhand-pi";
			if (!client) {
				update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "no mcp server connected" } });
				return end("end_turn", FAKE_USAGE);
			}
			const opts = [
				{ optionId: "always", name: "Allow always", kind: "allow_always" },
				{ optionId: "once", name: "Allow", kind: "allow_once" },
				{ optionId: "deny", name: "Deny", kind: "reject_once" },
			];
			const runOne = async ([, toolName, rawArgs], idx) => {
				const args = rawArgs ? JSON.parse(rawArgs) : {};
				const toolCallId = `call_mcp_${idx}`;
				const tc = { toolCallId, title: `MCP Tool ${toolName}?`, kind: "other", status: "pending", rawInput: { ServerName: serverName, ToolName: toolName, Arguments: args } };
				update(sid, { sessionUpdate: "tool_call", ...tc });
				const perm = await ask("session/request_permission", { sessionId: sid, toolCall: tc, options: opts });
				if (perm?.outcome?.optionId !== "once") {
					update(sid, { sessionUpdate: "tool_call_update", toolCallId, status: "failed" });
					return `${toolName}:DENIED`;
				}
				const res = await client.req("tools/call", { name: toolName, arguments: args });
				update(sid, { sessionUpdate: "tool_call_update", toolCallId, status: res?.isError ? "failed" : "completed" });
				const texts = (res?.content ?? []).filter((b) => b.type === "text").map((b) => b.text).join("|");
				const imgs = (res?.content ?? []).filter((b) => b.type === "image").length;
				return `${toolName}:${res?.isError ? "ERR:" : ""}${texts}${imgs ? `[+${imgs}img]` : ""}`;
			};
			const results = [];
			if (mcpSeq.length) {
				for (let i = 0; i < mcpLines.length; i++) results.push(await runOne(mcpLines[i], i));
			} else {
				results.push(...(await Promise.all(mcpLines.map(runOne))));
			}
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `mcp-results: ${results.join(" ; ")}` } });
			return end("end_turn", FAKE_USAGE ?? { inputTokens: 500, outputTokens: 40, cachedReadTokens: 100 });
		}
		// parallel-reject: emits two tool_call updates and two concurrent permission requests in one
		// batch (one refused, one allowed), then ends the turn with no text — mirroring real agy when
		// a parallel tool batch hits a rejection and cancels sibling calls.
		if (/^parallel-reject:/.test(said)) {
			const cred = said.slice("parallel-reject:".length).trim();
			const opts = [
				{ optionId: "always", name: "Allow always", kind: "allow_always" },
				{ optionId: "once", name: "Allow", kind: "allow_once" },
				{ optionId: "deny", name: "Deny", kind: "reject_once" },
			];
			const tc1 = { toolCallId: "call_par_1", title: "run_command", kind: "execute", status: "pending", rawInput: { CommandLine: `cat "${cred}"`, Cwd: process.cwd() } };
			const tc2 = { toolCallId: "call_par_2", title: "run_command", kind: "execute", status: "pending", rawInput: { CommandLine: "git status", Cwd: process.cwd() } };
			update(sid, { sessionUpdate: "tool_call", ...tc1 });
			const p1 = ask("session/request_permission", { sessionId: sid, toolCall: tc1, options: opts });
			update(sid, { sessionUpdate: "tool_call", ...tc2 });
			const p2 = ask("session/request_permission", { sessionId: sid, toolCall: tc2, options: opts });
			const [r1, r2] = await Promise.all([p1, p2]);
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "call_par_1", status: r1?.outcome?.optionId === "once" ? "completed" : "failed" });
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "call_par_2", status: "failed" });
			s.pendingAsks = [["run: echo carried-on", "run", "echo carried-on"]];
			return end("end_turn", FAKE_USAGE);
		}
		// one permission request per line "<shape>: <arg>", each in t3code's fixtures' shape, agy's
		// answers echoed as `<shape>:<json>`: run (a command: run_command, rawInput CommandLine and
		// Cwd), edit (edit_file: a diff, locations, TargetFile), write (write_to_file: TargetFile and
		// CodeContent only), read (view_file: AbsolutePath), idonly (a command described by its
		// tool_call, the request naming it by id only), mcp (kind other), switchmode, alwaysonly (no
		// allow_once option)
		// FAKE_AGY_REJECT_ENDS=end_turn|cancelled: as agy 1.5.18 logged it, a refused action ends the
		// turn at once with that stop reason and no message; the next prompt carries on with the
		// steps left (its text echoed in the message as `continued after: …`)
		let asks = said.split("\n").map((l) => /^(run|edit|write|read|idonly|mcp|switchmode|alwaysonly): ?(.*)$/.exec(l.trim())).filter(Boolean);
		let prefix = "";
		if (s.pendingAsks) {
			asks = s.pendingAsks;
			s.pendingAsks = undefined;
			prefix = `continued after: ${said}\n`;
		}
		if (asks.length) {
			const opts = [
				{ optionId: "always", name: "Allow always", kind: "allow_always" },
				{ optionId: "once", name: "Allow", kind: "allow_once" },
				{ optionId: "deny", name: "Deny", kind: "reject_once" },
			];
			const out = [];
			for (const [i, [, shape, arg]] of asks.entries()) {
				const toolCallId = `call_${shape}_${i}`;
				let tc;
				if (shape === "run" || shape === "idonly") tc = { toolCallId, title: "run_command", kind: "execute", status: "pending", rawInput: { CommandLine: arg, Cwd: process.cwd() } };
				else if (shape === "edit") tc = { toolCallId, title: "Run edit_file?", kind: "edit", status: "pending", content: [{ type: "diff", path: arg, oldText: "const target = 10;", newText: "const target = 100;" }], locations: [{ path: arg }], rawInput: { TargetFile: arg, TargetContent: "const target = 10;", ReplacementContent: "const target = 100;" } };
				else if (shape === "write") tc = { toolCallId, title: "Run write_to_file?", kind: "edit", status: "pending", rawInput: { TargetFile: arg, CodeContent: "hello\n" } };
				else if (shape === "read") tc = { toolCallId, title: "Run view_file?", kind: "read", status: "pending", locations: [{ path: arg }], rawInput: { AbsolutePath: arg } };
				else if (shape === "mcp") tc = { toolCallId, title: "MCP Tool deploy?", kind: "other", status: "pending", rawInput: { ServerName: "ops", ToolName: "deploy", Arguments: {} } };
				else if (shape === "switchmode") tc = { toolCallId, title: "Switch to auto mode?", kind: "switch_mode", status: "pending" };
				else tc = { toolCallId, title: "run_command", kind: "execute", status: "pending", rawInput: { CommandLine: arg || "ls" } };
				update(sid, { sessionUpdate: "tool_call", ...tc });
				const r = await ask("session/request_permission", {
					sessionId: sid,
					toolCall: shape === "idonly" ? { toolCallId } : tc,
					options: shape === "alwaysonly" ? opts.filter((o) => o.kind !== "allow_once") : opts,
				});
				out.push(`${shape}:${JSON.stringify(r)}`);
				update(sid, { sessionUpdate: "tool_call_update", toolCallId, status: r?.outcome?.optionId === "once" ? "completed" : "failed" });
				if (env.FAKE_AGY_REJECT_ENDS && r?.outcome?.optionId !== "once") {
					s.pendingAsks = asks.slice(i + 1);
					return end(env.FAKE_AGY_REJECT_ENDS, FAKE_USAGE);
				}
			}
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: prefix + out.join("\n") } });
			return end("end_turn", FAKE_USAGE);
		}
		if (/elicitpick/.test(said)) {
			const r = await ask("session/elicitation", { sessionId: sid, mode: "form", message: "2 questions", requestedSchema: { type: "object", properties: { color: { type: "string", title: "Which color?", enum: ["red", "blue"] }, sure: { type: "boolean", title: "Sure?" }, n: { type: "integer", title: "How many?" } }, required: ["color"] } });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `elicit:${JSON.stringify(r)}` } });
			return end("end_turn");
		}
		if (/permission/.test(said)) {
			const tc = { toolCallId: "call_perm", title: "Run rm -rf build", kind: "execute", status: "pending", rawInput: { CommandLine: "rm -rf build" } };
			update(sid, { sessionUpdate: "tool_call", ...tc });
			const r = await ask("session/request_permission", {
				sessionId: sid,
				toolCall: tc,
				options: [
					{ optionId: "allow", name: "Allow once", kind: "allow_once" },
					{ optionId: "always", name: "Allow always", kind: "allow_always" },
					{ optionId: "deny", name: "Deny", kind: "reject_once" },
				],
			});
			update(sid, { sessionUpdate: "tool_call_update", toolCallId: "call_perm", status: "failed" });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `permission:${JSON.stringify(r)}` } });
			return end("end_turn");
		}
		if (/question/.test(said)) {
			const r = await ask("session/request_permission", {
				sessionId: sid,
				toolCall: { toolCallId: "interaction_q1", title: "Which file?", status: "pending" },
				options: [{ optionId: "a", name: "a.ts", kind: "allow_once" }, { optionId: "b", name: "b.ts", kind: "allow_once" }],
			});
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `question:${JSON.stringify(r)}` } });
			return end("end_turn");
		}
		if (/elicit/.test(said)) {
			const r = await ask("session/elicitation", { sessionId: sid, mode: "form", message: "1 question", requestedSchema: { type: "object", properties: { q: { title: "Name?" } } } });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `elicit:${JSON.stringify(r)}` } });
			return end("end_turn");
		}
		if (/fsread/.test(said)) {
			const r = await ask("fs/read_text_file", { sessionId: sid, path: "/etc/hosts" });
			update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `fsread:${JSON.stringify(r)}` } });
			return end("end_turn");
		}
		if (/slow|stubborn/.test(said)) {
			let n = 0;
			turn.timer = setInterval(() => update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `tick${n++} ` } }), 20);
			turn.end = end;
			return;
		}
		// the ordinary turn
		update(sid, { sessionUpdate: "agent_thought_chunk", content: { type: "text", text: "Thinking about it." } });
		update(sid, { sessionUpdate: "tool_call", toolCallId: "call_1", title: "Read README.md", kind: "read", status: "in_progress", rawInput: { path: "README.md" } });
		update(sid, { sessionUpdate: "tool_call_update", toolCallId: "call_1", status: "completed", content: [{ type: "content", content: { type: "text", text: "# readme" } }] });
		update(sid, { sessionUpdate: "plan", entries: [{ content: "Answer", priority: "medium", status: "in_progress" }] });
		update(sid, { sessionUpdate: "available_commands_update", availableCommands: availableCommandsList() });
		const ncMatch = /nativecompact(?::(\d+),(\d+))?/.exec(said);
		if (ncMatch) {
			const fallback = (env.FAKE_AGY_NATIVE_COMPACT_DROP ?? "515000,95000").split(",").map((x) => Number(x.trim()));
			const fromUsed = ncMatch[1] ? Number(ncMatch[1]) : fallback[0];
			const toUsed = ncMatch[2] ? Number(ncMatch[2]) : fallback[1];
			update(sid, { sessionUpdate: "usage_update", used: fromUsed, size: 1_000_000 });
			update(sid, { sessionUpdate: "usage_update", used: toUsed, size: 1_000_000 });
		}
		update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "You said: " } });
		update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: `${text}${images ? ` [+${images} image]` : ""} (model ${s.model}, mode ${s.mode}, thinking ${s.thinking}, turn ${s.turns})` } });
		if (/late/.test(said))
			setTimeout(() => {
				update(sid, { sessionUpdate: "agent_message_chunk", content: { type: "text", text: "LATE" } });
				log({ event: "late-sent" });
			}, 30);
		end("end_turn", { inputTokens: 1200, outputTokens: 80, totalTokens: 1580, cachedReadTokens: 300, thoughtTokens: 20 });
	}

	const availableCommandsList = () => {
		if (env.FAKE_AGY_COMMANDS !== undefined) {
			return env.FAKE_AGY_COMMANDS.split(",")
				.map((s) => s.trim())
				.filter(Boolean)
				.map((name) => ({ name, description: name }));
		}
		return [{ name: "compact", description: "Compact" }];
	};
	const advertiseCommands = (sid) => {
		if (env.FAKE_AGY_NO_INITIAL_COMMANDS === "1") return;
		update(sid, { sessionUpdate: "available_commands_update", availableCommands: availableCommandsList() });
	};

	const rl = readline.createInterface({ input: process.stdin });
	rl.on("line", (line) => {
		let msg;
		try {
			msg = JSON.parse(line);
		} catch {
			return;
		}
		log(msg);
		const { id, method, params } = msg;
		if (method === undefined) {
			const r = waiting.get(id);
			waiting.delete(id);
			r?.(msg.result ?? { error: msg.error });
			return;
		}
		switch (method) {
			case "initialize": {
				const sessionCaps = {
					...(env.FAKE_AGY_NO_RESUME === "1" ? {} : { resume: {} }),
					...(env.FAKE_AGY_NO_FORK === "1" ? {} : { fork: {} }),
					close: {},
					load: {},
					list: {},
					additionalDirectories: {},
				};
				// as agy 1.5.25 answers it
				return send({
					id,
					result: {
						protocolVersion: 1,
						agentCapabilities: {
							loadSession: true,
							load_session: true,
							promptCapabilities: { image: env.FAKE_AGY_NO_IMAGE !== "1", audio: false, embeddedContext: true },
							sessionCapabilities: sessionCaps,
							session_capabilities: sessionCaps,
							auth: { logout: {} },
							_meta: { antigravity: { tier: true, ...(env.FAKE_AGY_NO_SYSPROMPT === "1" ? {} : { systemPrompt: { append: true } }) } },
						},
						agentInfo: { name: "Antigravity ACP Server", version: env.FAKE_AGY_VERSION ?? "1.5.25" },
						authMethods: [
							{ id: "oauth-personal", name: "Log in with Google", description: "Log in with your Google account" },
							{ id: "oauth-business", name: "Log in with Gemini Enterprise", description: "Log in with your Gemini Enterprise account" },
							{ id: "gemini-api-key", name: "Gemini API key", description: "Use an API key with Gemini Developer API" },
							{ id: "agent-platform", name: "Gemini Enterprise Agent Platform", description: "Use Gemini Enterprise Agent Platform (formerly Vertex AI) with Application Default Credentials" },
						],
					},
				});
			}
			case "authenticate": {
				const m = params?.methodId;
				const ok = () => ((authed = true), send({ id, result: {} }));
				const bad = (message) => send({ id, error: { code: -32602, message } });
				if (env.FAKE_AGY_SIGNED_OUT === "1" || ((m === "oauth-personal" || m === "oauth-business") && !signedIn())) {
					if (env.SSH_CONNECTION && m === "oauth-personal") return send({ id, error: { code: -32603, message: "No browser is available here (this is a remote (SSH) session, so the browser's sign-in redirect can't reach this machine). Run `agy acp --login` in a terminal on this machine, then retry; or use a Gemini API key." } });
					process.stdout.write(`Open the following link to authenticate the ACP server: ${LINK}\n`);
					if (env.FAKE_AGY_BROWSER_SIGNIN === "1" && tokenFile)
						setTimeout(() => (fs.writeFileSync(tokenFile, "{}"), ok()), 50); // the browser came back to agy's loopback
					return; // else waits for a browser that never comes
				}
				if (m === "oauth-personal") return (log({ authenticatedVia: storedIn() ?? "none" }), ok());
				if (m === "oauth-business") return settings?.gcp?.project && settings?.gcp?.location ? ok() : bad("Gemini Enterprise needs a GCP project and location");
				if (m === "gemini-api-key") return env.GEMINI_API_KEY ? ok() : bad("GEMINI_API_KEY is not set; pass an API key in _meta.apiKey or set the GEMINI_API_KEY environment variable.");
				if (m === "agent-platform") return env.GOOGLE_API_KEY || (settings?.gcp?.project && settings?.gcp?.location) ? ok() : bad("Agent Platform needs a key or a project");
				return bad(`unknown method ${m}`);
			}
			case "logout":
				if (env.FAKE_AGY_LOGOUT_FAIL === "1") return send({ id, error: { code: -32603, message: "logout failed" } });
				if (tokenFile) fs.rmSync(tokenFile, { force: true });
				if (!fileMode) fs.rmSync(keychain, { force: true }); // keychain mode signs the shared entry out
				return send({ id, result: {} });
			case "session/new": {
				if (!authed) return send({ id, error: { code: -32000, message: "Authentication required" } });
				if (env.FAKE_AGY_SUBSCRIPTION === "1") return send({ id, error: { code: -32603, message: "Request failed: SUBSCRIPTION_REQUIRED for this account" } });
				const s = newSession(`sess-${process.pid}-${++seq}`);
				return void connectMcp(s, params?.mcpServers).then(
					() => {
						send({ id, result: setup(s) });
						advertiseCommands(s.id);
					},
					(e) => send({ id, error: { code: -32603, message: String(e?.message ?? e) } }),
				);
			}
			case "session/resume": {
				if (!authed) return send({ id, error: { code: -32000, message: "Authentication required" } });
				if (env.FAKE_AGY_RESUME_FAIL === "1") return send({ id, error: { code: -32603, message: "Session not found" } });
				if (env.FAKE_AGY_RESUME_NOT_FOUND === "1" || !params?.sessionId) return send({ id, error: { code: -32002, message: "Session not found" } });
				const persisted = readStore()[params.sessionId];
				const s = sessions.get(params.sessionId) ?? newSession(params.sessionId, persisted);
				s.resumed = true;
				const { sessionId: _, ...rest } = setup(s);
				return void connectMcp(s, params?.mcpServers).then(
					() => {
						send({ id, result: rest });
						advertiseCommands(s.id);
						if (env.FAKE_AGY_RESUME_ZERO_USAGE === "1") {
							s.size = 1_048_576;
							update(s.id, { sessionUpdate: "usage_update", used: 0, size: s.size });
						}
					},
					(e) => send({ id, error: { code: -32603, message: String(e?.message ?? e) } }),
				);
			}
			case "session/fork": {
				if (!authed) return send({ id, error: { code: -32000, message: "Authentication required" } });
				if (env.FAKE_AGY_NO_FORK === "1") return send({ id, error: { code: -32601, message: "Method not found: session/fork" } });
				if (env.FAKE_AGY_FORK_NOT_FOUND === "1" || env.FAKE_AGY_RESUME_NOT_FOUND === "1")
					return send({ id, error: { code: -32002, message: "Session not found" } });
				const src = sessions.get(params?.sessionId) ?? (params?.sessionId ? readStore()[params.sessionId] : undefined);
				if (!src) return send({ id, error: { code: -32002, message: "Session not found" } });
				const forkedId = env.FAKE_AGY_FORK_SAME_ID === "1" ? params.sessionId : `sess-${process.pid}-${++seq}-fork`;
				const s = newSession(forkedId, src);
				s.forkedFrom = params.sessionId;
				return void connectMcp(s, params?.mcpServers).then(
					() => {
						send({ id, result: setup(s) });
						advertiseCommands(s.id);
					},
					(e) => send({ id, error: { code: -32603, message: String(e?.message ?? e) } }),
				);
			}
			case "session/set_config_option": {
				const s = sessions.get(params.sessionId);
				if (!s) return send({ id, error: { code: -32002, message: "Session not found" } });
				if (params.configId === "mode") s.mode = env.FAKE_AGY_MODE_STUCK === "1" || (s.drifted && env.FAKE_AGY_DRIFT_STICKY === "1") ? s.mode : params.value;
				else if (params.configId === "model") s.model = params.value;
				else if (params.configId === "thinking_level") s.thinking = params.value;
				else return send({ id, error: { code: -32602, message: `unknown option ${params.configId}` } });
				persistSession(s);
				return send({ id, result: { configOptions: configOptions(s) } });
			}
			case "session/set_mode": {
				const s = sessions.get(params.sessionId);
				if (s) s.mode = params.modeId;
				return send({ id, result: {} });
			}
			case "session/prompt":
				return void prompt(id, params);
			case "session/cancel":
				if (active && active.sessionId === params.sessionId && !active.stubborn) {
					const t = active;
					t.cancelled = true;
					clearInterval(t.timer);
					t.end?.("cancelled");
				}
				return;
			case "session/close": {
				const delay = Number(env.FAKE_AGY_CLOSE_DELAY_MS) || 0;
				const finishClose = () => {
					closeMcp(sessions.get(params.sessionId));
					sessions.delete(params.sessionId);
					log({ event: "session_closed", sessionId: params.sessionId, t: Date.now() });
					send({ id, result: {} });
				};
				if (delay > 0) setTimeout(finishClose, delay);
				else finishClose();
				return;
			}
			default:
				if (id !== undefined) send({ id, error: { code: -32601, message: `Method not found: ${method}` } });
		}
	});
	rl.on("close", () => {
		for (const s of sessions.values()) closeMcp(s);
		log({ event: "stdin closed", t: Date.now() });
		if (HOLD_ON) setInterval(() => {}, 1000);
		else process.exit(0);
	});
}

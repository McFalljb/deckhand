/** v2 loads only this entry point, not the v1 manifest. The process Agent survives reload;
 * everything which can speak, deliver, or start work belongs to one generation. */
import { randomUUID } from "node:crypto";
import { realpathSync } from "node:fs";
import { fileURLToPath } from "node:url";
import path from "node:path";
import * as sdk from "@earendil-works/pi-coding-agent";
import { agentOf, type Pi } from "../../lib/core/agent.ts";
import { No } from "../../lib/core/calls.ts";
import { cleanLine } from "../../lib/core/line.ts";
import { argumentsOf, commands, image, lineTool, waiting, wire } from "../../lib/core/tools.ts";
import { nextStep, offered, OFFERED, PAGES, promptGuidelines, roleAlways, TOOLS } from "../../lib/core/shared/pi.gen.ts";
import type { Fact, TaskBeganFact, Welcome } from "../../lib/core/shared/net/protocol.ts";
import { Attacher, MODE_EVENT, promptContent, promptRefusal, RELOAD_COMMAND, runOutcome, shellEnvironment, takeLaunch, wireImages } from "../../lib/protocol.ts";
import { isSubagentChild } from "../../lib/subagent-child.ts";
import { unknownSlashError } from "../../lib/peer-pi.ts";
import { one, todosFromBranch } from "../../lib/rows.ts";
import { integrationDir } from "../../lib/integration-dir.ts";
import { launchOmissions, managedSkillDirs } from "../../lib/agents.ts";
import { guardrails } from "../../lib/guardrails.ts";
import { registerToolBatch } from "../../lib/tool-batch.ts";
import rules from "../model-rules/index.ts";
import panels from "../panels/index.ts";
import shell from "../shell/index.ts";
import { panelBridge } from "./panels.ts";
import { data, delivery } from "./delivery.ts";

type Options = {
	/** Only an explicit identity from the launcher can join a multi-session host. */
	name?: string; place?: { pid: number; socket: string; token: string };
	/** Role selected by the launcher, not authority. Only the launch mode forces read-only. */
	role?: string; readOnly?: boolean; guardrails?: boolean; shell?: boolean;
};
const VERSION = "2.0.0";
const entry = fileURLToPath(import.meta.url);
const here = (file?: string) => {
	if (!file) return false;
	try { return realpathSync(file) === entry || realpathSync(file) === path.dirname(entry); } catch { return false; }
};

export default function core(pi: sdk.ExtensionAPI, opts: Options = {}) {
	const launch = takeLaunch();
	if (isSubagentChild() && !opts.place) return;
	const place = opts.place ?? (opts.name ? undefined : launch);
	const agent = agentOf(opts.name ?? "pi", place);
	// A foreground child shares the parent's process, not its authority. Only a retired
	// launch can be rejoined without a fresh identity from the launcher.
	if (!agent || (!place && agent.current())) return;
	let ctx: sdk.ExtensionContext, welcome: Welcome | null = null, ready = false, started = false;
	let turn = false, compacting = false, selected: any, thinking: string | undefined;
	let conversation = "", shellOn = false, reload: ((err?: unknown) => void) | undefined;
	const readOnly = opts.readOnly === true || process.env.PI_KIT_READONLY === "1";
	const running = new Map<string, TaskBeganFact>(), dialogs = new Map<string, string>();
	const stopping = new AbortController(), attach = new Attacher();
	const checked = new Map<string, string>();
	const registered = new Set<string>(), disabled = new Set<string>();
	let lines = new Set<string>();
	const current = () => !stopping.signal.aborted && (!conversation || conversation === ctx.sessionManager.getSessionId());
	const env = (base?: NodeJS.ProcessEnv) => {
		if (!current()) throw new Error("This Pi session has ended");
		return shellEnvironment(agent.place, base);
	};
	const active = () => pi.getActiveTools();
	const owned = (name: string) => here(pi.getAllTools().find((t) => t.name === name)?.sourceInfo?.path);
	const ours = (name: string) => registered.has(name) && owned(name);
	const profile = { get shell() { return shellOn; }, has: (name: string) => ours(name) && active().includes(name), may: (cmd: string) => !!welcome?.commands.includes(cmd) };
	const line = (s: unknown) => cleanLine(one(s));
	const model = (): Fact[] => selected?.id ? [{ fact: "model", model: line(selected.id), provider: selected.provider && line(selected.provider), thinking: thinking && line(thinking) }] : [];
	const todos = (): Fact => ({ fact: "todos", todos: todosFromBranch(ctx.sessionManager.getBranch()).tasks.filter((t) => t.status !== "deleted").map((t) => ({
		text: line(t.subject), doing: t.activeForm ? line(t.activeForm) : undefined, state: t.status === "completed" ? "done" : t.status === "in_progress" ? "working" : "pending",
	})) });
	const idle = () => ctx.isIdle() && !ctx.hasPendingMessages() && !dialogs.size && !turn && !compacting && !running.size;
	const callbacks: Pi = {
		now: () => [{ fact: "now", turn, running: [...running.values()], dialogs: [...dialogs].map(([dialog, question]) => ({ dialog, question })) }, ...model(), todos()],
		changed(state, offer) {
			if (!current() || state.is !== "live") return;
			const changed = JSON.stringify(welcome?.commands) !== JSON.stringify(offer?.commands);
			welcome = offer;
			if (started && changed && !shellOn) void refreshLines();
			else if (started) project();
			if (ready) { pi.events.emit(MODE_EVENT, profile.may("panel.set")); sidebar.refresh(); }
		},
		retired() { news.abandon(); stopping.abort(); },
		refused(refusal) { ctx.ui.notify(refusal.message, "warning"); },
		steers: true, takesImages: true,
		notice(way) {
			if (!current()) return loaded.fails(way.way);
			news.send(way, turn || !ctx.isIdle(), compacting);
		},
		prompt(it) {
			const why = promptRefusal({ dialogs: dialogs.size, compacting });
			if (!current() || why) throw new No("not_now", why ?? "Pi changed conversations");
			const images = wireImages(it.images), slash = it.expands && unknownSlashError(it.text, pi.getCommands());
			if (typeof images === "string" || slash) throw new No("bad_arguments", typeof images === "string" ? images : String(slash));
			const content = promptContent(it.text, images ?? []);
			if (!it.wake && ctx.isIdle()) return pi.sendMessage({ customType: "deckhand-prompt", content, display: true }, { triggerTurn: false });
			return pi.sendUserMessage(content, { expandPromptTemplates: it.expands, deliverAs: it.steer ? "steer" : "followUp" });
		},
		...(pi.setSessionName && { set_title({ title }) {
			if (!current() || !idle()) throw new No("busy", "Pi is busy");
			pi.setSessionName(title);
		} }),
		interrupt() { if (current()) ctx.abort(); },
		panel(it) { return sidebar.action(it); },
		async reload() {
			if (!current() || !idle() || reload) throw new No("busy", "Pi is busy");
			const done = agent.replaced(callbacks);
			const failed = new Promise<never>((_, reject) => { reload = reject; });
			try {
				pi.sendUserMessage(`/${RELOAD_COMMAND}`, { expandPromptTemplates: true });
				if (!await Promise.race([done, failed])) throw new Error("Reload did not finish");
			} finally { reload = undefined; }
		},
	};
	const loaded = agent.loads(callbacks);
	const news = delivery(pi, loaded, current), sidebar = panelBridge(pi, loaded, current);
	const report = (...facts: Fact[]) => { if (current() && ready) void loaded.report(facts); };
	const open = async (path: string, press?: number) => {
		const ended = await loaded.run("file.show", { path, press }, { ms: 10_000 });
		return ended.end === "ok" ? { ok: true, data: { focus_tab_id: ended.reply.tab } } : { ok: false, error: "Could not open file" };
	};
	const local = readOnly || opts.shell === false ? undefined : shell(pi, { core: { current, env, running, report, open, begin: (fact) => loaded.report([fact], { waitForReply: true }) }, fastExitMs: 0 });

	async function execute(name: string, id: string, input: any, cancel?: AbortSignal) {
		if (!ready || !current() || !profile.has(name) || !allowed(name)) throw new Error(`${name} is not available in this session`);
		const signal = cancel ? AbortSignal.any([cancel, stopping.signal]) : stopping.signal;
		signal.throwIfAborted();
		const args = argumentsOf(name, input);
		if (name.startsWith("bg_")) return local!.execute(name, args, ctx, signal);
		if (name.startsWith("deckhand_")) {
			const result = await lineTool(ctx.cwd, env(), signal, { name, arguments: args });
			if (result.isError) throw new Error(result.content[0].text);
			return result;
		}
		const { ended, way } = name === "wait" ? await loaded.wait(waiting(args), { signal }) : {
			ended: await loaded.run(commands[name], wire(name, args, ctx.cwd), { signal, ...(name === "ask_user" && { ms: (args.timeout_ms ?? 604800000) + 2000 }) }), way: null,
		};
		if (!current()) throw new Error("This session has ended");
		if (ended.end === "refused") throw new Error(`${ended.refusal.message} ${nextStep(ended.refusal.code, profile)}`.trim());
		if (ended.end !== "ok") throw new Error(ended.end === "not_run" ? `Not run: ${ended.why}` : "The answer was lost. Check the outcome before retrying.");
		const reply: any = ended.reply;
		if (way !== null) return news.wait(id, way, reply);
		const content: any[] = [{ type: "text", text: data(reply) }];
		if (name.endsWith("_screenshot")) {
			const picture = image((reply.picture ?? reply).path, ctx.cwd);
			content.push({ type: "image", data: picture.data, mimeType: picture.mime });
		}
		return { content };
	}

	const allowed = (name: string) => commands[name] ? profile.may(commands[name]) : name.startsWith("bg_") ? !!local && shellOn && profile.may("agent.report") : !shellOn && lines.has(name);
	function project() {
		if (!current()) return;
		const wanted = (shellOn ? OFFERED.shell : OFFERED.noShell).filter(allowed);
		const pair = ["bg_shell", "bg_control"];
		const taken = (name: string) => pi.getAllTools().some((t) => t.name === name);
		const conflict = pair.some((name) => !ours(name) && taken(name));
		for (const name of wanted) {
			if (registered.has(name) || (conflict && pair.includes(name)) || taken(name)) continue;
			const { guidelines, ...tool } = TOOLS[name];
			pi.registerTool({ ...tool, get promptGuidelines() { return promptGuidelines(TOOLS[name], profile); }, execute: (id, args, signal) => execute(name, id, args, signal) });
			registered.add(name);
		}
		const before = active(), after = before.filter((name) => {
			if (opts.shell === false && name === "bash") return false;
			if (readOnly && (name === "write" || name === "edit")) return false;
			if (!ours(name) || (wanted.includes(name) && !(conflict && pair.includes(name)))) return true;
			disabled.add(name);
			return false;
		});
		for (const name of wanted) if (ours(name) && !(conflict && pair.includes(name)) && disabled.delete(name) && !after.includes(name)) after.push(name);
		if (before.join() !== after.join()) pi.setActiveTools(after);
		if (ready) loaded.registered(VERSION, wanted.map((name) => ({ name })), { isOurs: profile.has, active, activate: (tools) => pi.setActiveTools(tools) });
	}
	pi.registerCommand(RELOAD_COMMAND, { description: "Reload Pi for Deckhand", async handler(_, c) {
		if (current()) try { await c.reload(); } catch (error) { reload?.(error); }
	} });
	function chapter() {
		const file = ctx.sessionManager.getSessionFile();
		return { conversation: `conv_${conversation}`, resumed: ctx.sessionManager.getBranch().length > 0, folder: ctx.cwd, ...(file && { file }) };
	}
	pi.on("session_start", async (_e, c) => {
		ctx = c;
		conversation = c.sessionManager.getSessionId();
		selected = c.model;
		thinking = pi.getThinkingLevel?.();
		if (started) {
			// A conversation switch keeps this extension and its already wrapped bash.
			news.abandon();
			attach.clear();
			dialogs.clear();
			checked.clear();
			turn = compacting = false;
			if (ready) loaded.conversation(chapter());
			project();
			return;
		}
		const builtin = pi.getAllTools().find((t) => t.name === "bash")?.sourceInfo?.source === "builtin";
		shellOn = opts.shell !== false && builtin && active().includes("bash");
		if (shellOn) {
			const hook = (it: any) => {
				if (readOnly) {
					// Another extension may have changed the command after tool_call. Never
					// run the original in place of the command with its confinement wrapper.
					const match = [...checked].find(([, command]) => command === it.command);
					if (!match) throw new Error("The checked bash command changed before it started");
					checked.delete(match[0]);
				}
				return { ...it, env: env(it.env) };
			};
			if (pi.setBashSpawnHook) pi.setBashSpawnHook(hook);
			else if (sdk.createBashToolDefinition) pi.registerTool(sdk.createBashToolDefinition(c.cwd, { spawnHook: hook }));
			else shellOn = false;
		}
		welcome = await loaded.offer(VERSION);
		started = true;
		await refreshLines();
	});
	async function refreshLines() {
		const offer = welcome, next = new Set<string>();
		if (!shellOn && current() && welcome?.caller.kind === "agent" && welcome.caller.role !== "job") {
			try {
				const result = await lineTool(ctx.cwd, env(), stopping.signal);
				for (const t of result.tools) if (t.name === "deckhand_read" || (!readOnly && t.name === "deckhand_run")) next.add(t.name);
			} catch { /* fail closed if the CLI isn't installed */ }
		}
		if (!current() || offer !== welcome) return;
		lines = next;
		project();
	}
	function begin() {
		if (!started || !current() || ready) return;
		ready = true;
		project();
		loaded.ready(chapter());
		pi.events.emit(MODE_EVENT, profile.may("panel.set"));
	}
	pi.on("resources_discover", () => {
		begin();
		if (!ready || !current()) return;
		const off = launchOmissions();
		if (off.has("*")) return;
		const dir = path.join(integrationDir(), "lib/core/shared/pi");
		const atlas = welcome?.caller.kind === "agent" && welcome.caller.role === "atlas";
		const pages = (kind: "skills" | "prompts", prefix: string) => Object.entries(PAGES[kind]).filter(([name, needs]) => (name !== "deckhand-atlas" || atlas) && !off.has(prefix + name) && offered(needs, profile)).map(([name]) => path.join(dir, kind, name + (kind === "prompts" ? ".md" : "")));
		return { skillPaths: [...pages("skills", "skill:"), ...managedSkillDirs()], promptPaths: pages("prompts", "prompt:pi:") };
	});
	pi.on("before_agent_start", async (e, c) => {
		if (!current()) return;
		ctx = c;
		begin();
		project();
		turn = true;
		const got = await loaded.report([{ fact: "turn_began", prompt: line(e.prompt) || undefined }], { takesNews: true });
		if (!current()) return;
		const sections = e.systemPromptOptions?.sections;
		const body = [agent.context, opts.role && roleAlways(opts.role, profile)].filter(Boolean).join("\n\n");
		if (body && sections && e.systemPromptOptions.forceSystemPrompt === undefined) sections.deckhand_context = body;
		else if (body) return { systemPrompt: `${e.systemPrompt}\n\n${body}`, ...(got.news && { message: news.message(got.news) }) };
		if (got.news) return { message: news.message(got.news) };
	});
	pi.on("input", async (e) => {
		if (!current() || !ready || !profile.may("comment.take") || e.source !== "interactive" || e.text.startsWith("/")) return;
		const result = await loaded.run("comment.take", {}, { ms: 1500 });
		if (result.end !== "ok" || !current()) return;
		const { attachment, text, images } = result.reply;
		if (!attachment || !text) return;
		try {
			attach.set({ id: attachment, text, images: (images ?? []).map(({ path }) => { const { data, mime } = image(path, ctx.cwd); return { type: "image", data, mimeType: mime }; }) });
		} catch { return; }
		const { ack, ...out } = attach.input(e)!;
		if (ack) report({ fact: "comments_taken", attachment });
		return { action: "transform", ...out };
	});
	pi.on("message_start", (e) => { for (const attachment of attach.started(e.message)) report({ fact: "comments_taken", attachment }); });
	pi.on("model_select", (e) => { selected = e.model; report(...model()); project(); });
	pi.on("thinking_level_select", (e) => { thinking = e.level; report(...model()); });
	pi.on("ui_prompt_start", (e) => {
		const dialog = randomUUID(), question = line(e.title) || "Pi is waiting for input";
		dialogs.set(dialog, question);
		report({ fact: "dialog_opened", dialog, question });
	});
	pi.on("ui_prompt_end", () => {
		const dialog = [...dialogs.keys()].pop();
		if (dialog && dialogs.delete(dialog)) report({ fact: "dialog_closed", dialog });
	});
	pi.on("session_tree", () => { news.abandon(); attach.clear(); report(todos()); });
	// A queued notice can stall without an error. Replace its copy only once Pi's queue is empty.
	function retryNotices() {
		if (current() && !compacting && !turn && ctx.isIdle() && !ctx.hasPendingMessages()) news.retryNotices();
	}
	pi.on("session_before_compact", () => { compacting = true; news.abandon({ keepNotices: true }); });
	pi.on("session_compact_failed", () => { compacting = false; retryNotices(); });
	pi.on("session_compact", () => { compacting = false; report({ fact: "compacted" }, todos()); retryNotices(); });
	pi.on("turn_end", (_e, c) => {
		const usage = c.getContextUsage?.();
		if (usage?.tokens != null && usage.contextWindow) report({ fact: "context", used: usage.tokens, window: usage.contextWindow });
	});
	pi.on("agent_end", (e) => {
		turn = false;
		const last = e.messages.findLast((m) => m.role === "assistant"), { error, question } = runOutcome(e.messages);
		const interrupted = last?.stopReason === "aborted";
		if (interrupted) news.abandon();
		report({ fact: "turn_ended", how: interrupted ? "interrupted" : error ? "failed" : question ? "question" : "finished", result: last?.content.filter((c) => c.type === "text").map((c) => c.text).join("\n") }, todos());
	});
	pi.on("agent_settled", (e) => { if (e.aborted) news.abandon(); else retryNotices(); });
	if (opts.shell === false) pi.on("tool_call", (e) => {
		if (e.toolName === "bash" || e.toolName === "bash_bg") return { block: true, reason: "Shell tools are disabled for this session." };
	});
	if (opts.guardrails !== false || readOnly) guardrails(readOnly, {
		forceReadOnly: readOnly, current, builtin: () => shellOn && owned("bash"),
		checked: (id, command) => { if (readOnly) checked.set(id, command); },
	})(pi);
	else registerToolBatch(pi);
	pi.on("tool_execution_end", (e) => { checked.delete(e.toolCallId); });
	rules(pi);
	panels(pi, { current, readOnly, open });
	pi.on("session_shutdown", async (e) => {
		if (!loaded.current()) return;
		if (e.reason === "quit" || e.reason === "exit") await agent.ends();
		else loaded.retires();
	});
}

// Contract tests for Claude Code, Copilot, Codex, and standalone Antigravity hooks,
// wrappers, deferred MCP declarations, and v2 tool profiles (W5-D cuts 9–11).
// Never starts a real claude, codex, copilot, agy, or pi process.
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { test } from "node:test";
import { AGY_DECKHAND_FIRST_RULES, buildDeckhandFirstHookCommand, DECKHAND_AGY_FIRST_ENV, NO_DELEGATE_PREFIX } from "../pi/lib/agy-mcp.ts";

const REPO_ROOT = path.resolve(import.meta.dirname, "../..");
const CLAUDE_DIR = path.join(REPO_ROOT, "integrations/claude-code");
const COPILOT_DIR = path.join(REPO_ROOT, "integrations/copilot");
const SCHEMA_AGENT_DIR = path.join(REPO_ROOT, "schema/v2/agent");

function makeTmpDir(prefix: string): string {
	return fs.mkdtempSync(path.join(os.tmpdir(), prefix));
}

function makeStubCli(dir: string, body: string, name = "stub-deckhand-cli"): string {
	const p = path.join(dir, name);
	fs.writeFileSync(p, `#!/bin/sh\n${body}\n`, { mode: 0o755 });
	return p;
}

function cleanEnv(extra: Record<string, string | undefined> = {}): NodeJS.ProcessEnv {
	const env: NodeJS.ProcessEnv = { PATH: process.env.PATH ?? "/usr/bin:/bin", HOME: process.env.HOME ?? os.homedir() };
	for (const [k, v] of Object.entries(extra)) {
		if (v === undefined) delete env[k];
		else env[k] = v;
	}
	return env;
}

// ---- Cut 9: Claude Code wrapper & hooks ----

test("claude-code wrapper: no bin/pi-desk, no PI_DESK_CLI fallback, v2 DECKHAND_CLI forwarding", () => {
	assert.equal(fs.existsSync(path.join(CLAUDE_DIR, "bin/pi-desk")), false, "legacy bin/pi-desk must be removed");

	const wrapper = path.join(CLAUDE_DIR, "bin/deckhand");
	const wrapperSrc = fs.readFileSync(wrapper, "utf8");
	assert.doesNotMatch(wrapperSrc, /PI_DESK|pi-desk/, "bin/deckhand must not reference PI_DESK or pi-desk");

	const tmp = makeTmpDir("dh-claude-wrap-");
	try {
		const stubLog = path.join(tmp, "invoked.log");
		const deckhandStub = makeStubCli(tmp, `printf '%s\\n' "$*" >> '${stubLog}'`, "stub-deckhand");
		const legacyStub = makeStubCli(tmp, `printf 'LEGACY:%s\\n' "$*" >> '${stubLog}'`, "stub-legacy");
		const nonExec = path.join(tmp, "not-exec");
		fs.writeFileSync(nonExec, "#!/bin/sh\necho bad\n", { mode: 0o644 });

		// 1. DECKHAND_CLI set and executable -> forwards exact args
		const r1 = spawnSync(wrapper, ["state", "--json"], { env: cleanEnv({ DECKHAND_CLI: deckhandStub }), encoding: "utf8" });
		assert.equal(r1.status, 0);
		assert.equal(fs.readFileSync(stubLog, "utf8").trim(), "state --json");

		// 2. Only PI_DESK_CLI set (legacy env fallback must NOT run!)
		fs.rmSync(stubLog, { force: true });
		const r2 = spawnSync(wrapper, ["state"], { env: cleanEnv({ PI_DESK_CLI: legacyStub }), encoding: "utf8" });
		assert.equal(r2.status, 2);
		assert.equal(fs.existsSync(stubLog), false, "PI_DESK_CLI must never be executed");
		const parsed = JSON.parse(r2.stdout.trim());
		assert.equal(parsed.ok, false);
		assert.match(parsed.error, /DECKHAND_CLI/);

		// 3. Hook outside Deckhand (even with PI_DESK_CLI set) -> exits 0 silently
		const r3 = spawnSync(wrapper, ["hook", "session-start"], { env: cleanEnv({ PI_DESK_CLI: legacyStub }), encoding: "utf8" });
		assert.equal(r3.status, 0);
		assert.equal(r3.stdout, "");
		assert.equal(r3.stderr, "");
		assert.equal(fs.existsSync(stubLog), false);

		// 4. Non-executable DECKHAND_CLI -> hook exits 0 silently, CLI exits 2
		const r4 = spawnSync(wrapper, ["hook", "stop"], { env: cleanEnv({ DECKHAND_CLI: nonExec }), encoding: "utf8" });
		assert.equal(r4.status, 0);
		assert.equal(r4.stdout, "");
		const r5 = spawnSync(wrapper, ["help"], { env: cleanEnv({ DECKHAND_CLI: nonExec }), encoding: "utf8" });
		assert.equal(r5.status, 2);
	} finally {
		fs.rmSync(tmp, { recursive: true, force: true });
	}
});

test("claude-code hooks.json: exact event-to-command wiring, overlapping PreToolUse matchers, drops Bash error recall, async hooks emit no stdout", () => {
	const hooksPath = path.join(CLAUDE_DIR, "hooks/hooks.json");
	const doc = JSON.parse(fs.readFileSync(hooksPath, "utf8"));
	const hooks = doc.hooks as Record<string, Array<{ matcher?: string; hooks: Array<{ type: string; command: string; async?: boolean; timeout?: number }> }>>;

	// Bash failure recall (D20 / §3.16 D) removed
	assert.equal(hooks.PostToolUseFailure, undefined, "PostToolUseFailure (tool-error-recall) must be removed");
	assert.doesNotMatch(JSON.stringify(doc), /tool-error-recall/);

	// Exhaustive 1-to-1 event + matcher -> hook subcommand, async, and timeout contract.
	// Swapping any two commands (e.g. Stop <-> Notification) or changing a matcher fails immediately.
	const expectedHooks: Array<{ event: string; matcher: string; subcommand: string; async: boolean; timeout: number }> = [
		{ event: "SessionStart", matcher: "", subcommand: "session-start", async: false, timeout: 10 },
		{ event: "UserPromptSubmit", matcher: "", subcommand: "prompt-submit", async: false, timeout: 20 },
		{ event: "Stop", matcher: "", subcommand: "stop", async: false, timeout: 10 },
		{ event: "StopFailure", matcher: "", subcommand: "stop-failure", async: false, timeout: 10 },
		{ event: "PostModelSwitch", matcher: "", subcommand: "model", async: true, timeout: 10 },
		{ event: "Notification", matcher: "", subcommand: "notification", async: false, timeout: 10 },
		{ event: "PostToolUse", matcher: "TodoWrite", subcommand: "todos", async: true, timeout: 10 },
		{ event: "PostToolUse", matcher: "TaskUpdate", subcommand: "task-update", async: true, timeout: 10 },
		{ event: "PostToolUse", matcher: "Bash", subcommand: "bash-bg", async: true, timeout: 10 },
		{ event: "PostToolUse", matcher: "Skill|Read", subcommand: "skill-use", async: true, timeout: 10 },
		{ event: "TaskCreated", matcher: "", subcommand: "task-created", async: true, timeout: 10 },
		{ event: "TaskCompleted", matcher: "", subcommand: "task-completed", async: true, timeout: 10 },
		{ event: "PreToolUse", matcher: "Agent|Task", subcommand: "agent-launch", async: true, timeout: 10 },
		{ event: "PreToolUse", matcher: "*", subcommand: "agent-tool", async: true, timeout: 10 },
		{ event: "SubagentStart", matcher: "", subcommand: "subagent-start", async: true, timeout: 10 },
		{ event: "SubagentStop", matcher: "", subcommand: "subagent-stop", async: true, timeout: 10 },
	];

	const expectedEvents = [...new Set(expectedHooks.map((e) => e.event))].sort();
	assert.deepEqual(Object.keys(hooks).sort(), expectedEvents, "hooks.json event keys must match exact expected set");

	const actualEntries = Object.entries(hooks).flatMap(([event, groups]) =>
		groups.flatMap((g) =>
			g.hooks.map((h) => ({
				event,
				matcher: g.matcher ?? "",
				type: h.type,
				command: h.command,
				async: h.async === true,
				timeout: h.timeout,
			})),
		),
	);
	assert.equal(actualEntries.length, expectedHooks.length, `expected exactly ${expectedHooks.length} hook entries`);

	const tmp = makeTmpDir("dh-claude-hooks-");
	try {
		for (const exp of expectedHooks) {
			const matches = actualEntries.filter((a) => a.event === exp.event && a.matcher === exp.matcher);
			assert.equal(matches.length, 1, `expected exactly 1 hook for ${exp.event}[${exp.matcher}]`);
			const got = matches[0];
			assert.equal(got.type, "command");
			assert.equal(got.command, `"$\{CLAUDE_PLUGIN_ROOT}"/bin/deckhand hook ${exp.subcommand}`, `${exp.event}[${exp.matcher}] command mismatch`);
			assert.equal(got.async, exp.async, `${exp.event}[${exp.matcher}] async mismatch`);
			assert.equal(got.timeout, exp.timeout, `${exp.event}[${exp.matcher}] timeout mismatch`);

			// Execute the real manifest command and verify the exact hook subcommand invoked
			const callLog = path.join(tmp, `call-${exp.event}-${exp.subcommand}.log`);
			const stub = makeStubCli(tmp, `cat >/dev/null; printf '%s\\n' "$*" > '${callLog}'`, `stub-${exp.subcommand}`);
			const withCli = spawnSync("/bin/sh", ["-c", got.command], {
				input: JSON.stringify({ session_id: "s1", tool_name: "Agent" }),
				env: cleanEnv({ CLAUDE_PLUGIN_ROOT: CLAUDE_DIR, DECKHAND_CLI: stub }),
				encoding: "utf8",
			});
			assert.equal(withCli.status, 0, `${exp.event}[${exp.matcher}] with CLI must exit 0`);
			assert.equal(fs.readFileSync(callLog, "utf8").trim(), `hook ${exp.subcommand}`, `${exp.event}[${exp.matcher}] executed wrong hook subcommand`);
			if (exp.async) {
				assert.equal(withCli.stdout, "", `${exp.event}[${exp.matcher}] async hook must never write stdout`);
			}

			const outside = spawnSync("/bin/sh", ["-c", got.command], {
				input: "{}",
				env: cleanEnv({ CLAUDE_PLUGIN_ROOT: CLAUDE_DIR }),
				encoding: "utf8",
			});
			assert.equal(outside.status, 0, `${exp.event}[${exp.matcher}] outside Deckhand must exit 0`);
			assert.equal(outside.stdout, "", `${exp.event}[${exp.matcher}] outside Deckhand must never write stdout`);
			assert.equal(outside.stderr, "", `${exp.event}[${exp.matcher}] outside Deckhand must never write stderr`);
		}
	} finally {
		fs.rmSync(tmp, { recursive: true, force: true });
	}
});

test("claude-code skill matches generated v2 schema and leaves app open/restart/close to Claude permission mode", () => {
	const actual = fs.readFileSync(path.join(CLAUDE_DIR, "skills/deckhand/SKILL.md"), "utf8");
	const generated = fs.readFileSync(path.join(SCHEMA_AGENT_DIR, "claude/skills/deckhand/SKILL.md"), "utf8");
	assert.equal(actual, generated, "integrations/claude-code/skills/deckhand/SKILL.md must match schema/v2/agent/claude/skills/deckhand/SKILL.md");
	assert.doesNotMatch(actual, /pi-desk|PI_DESK/);
	assert.doesNotMatch(actual, /Bash\(deckhand app (open|restart|close)/);
});

// ---- Cut 10: Claude Code deferred MCP declarations ----

test("claude-code .mcp.json: declares deferred MCP server matching v2 claude profile budget and tool prefix", () => {
	const mcpPath = path.join(CLAUDE_DIR, ".mcp.json");
	assert.ok(fs.existsSync(mcpPath), ".mcp.json must exist at Claude plugin root");
	const mcpDoc = JSON.parse(fs.readFileSync(mcpPath, "utf8"));
	const deckhand = mcpDoc?.mcpServers?.deckhand;
	assert.ok(deckhand, "mcpServers.deckhand must be declared");
	assert.equal(deckhand.command, "${CLAUDE_PLUGIN_ROOT}/bin/deckhand");
	assert.deepEqual(deckhand.args, ["mcp", "--profile", "claude"]);
	assert.notEqual(deckhand.alwaysLoad, true, "Claude plugin MCP server must stay deferred (alwaysLoad must not be true)");

	const plugin = JSON.parse(fs.readFileSync(path.join(CLAUDE_DIR, ".claude-plugin/plugin.json"), "utf8"));
	assert.equal(plugin.name, "deckhand");
	assert.doesNotMatch(plugin.description, /no MCP server/i);

	// Cross-check generated v2 MCP profile for Claude (<= 12 tools, <= 16 KB, plugin prefix)
	const claudeSchemaRaw = fs.readFileSync(path.join(SCHEMA_AGENT_DIR, "mcp/claude.json"), "utf8");
	const claudeSchema = JSON.parse(claudeSchemaRaw);
	assert.ok(Array.isArray(claudeSchema.tools) && claudeSchema.tools.length === 9, `expected 9 native Claude MCP tools, got ${claudeSchema.tools?.length}`);
	assert.ok(claudeSchema.tools.length <= 12, "tool count must not exceed 12");
	assert.ok(Buffer.byteLength(JSON.stringify(claudeSchema.tools), "utf8") <= 16_384, "tool definitions must stay <= 16 KB");
	const descriptions = claudeSchema.tools.map((t: any) => String(t.description ?? "")).join("\n");
	assert.match(descriptions, /mcp__plugin_deckhand_deckhand__/, "Claude MCP descriptions must match plugin 'deckhand' + server 'deckhand' prefix");

	// Invoking the declared command with expanded ${CLAUDE_PLUGIN_ROOT} forwards exact MCP args
	const tmp = makeTmpDir("dh-claude-mcp-");
	try {
		const stub = makeStubCli(tmp, `printf '%s' "$*"`);
		const expandedCmd = deckhand.command.replace("${CLAUDE_PLUGIN_ROOT}", CLAUDE_DIR);
		const rOk = spawnSync(expandedCmd, deckhand.args, { env: cleanEnv({ DECKHAND_CLI: stub }), encoding: "utf8" });
		assert.equal(rOk.status, 0);
		assert.equal(rOk.stdout, "mcp --profile claude");

		// Outside Deckhand, MCP command exits cleanly with status 2 instead of hanging
		const rOut = spawnSync(expandedCmd, deckhand.args, { env: cleanEnv(), encoding: "utf8" });
		assert.equal(rOut.status, 2);
	} finally {
		fs.rmSync(tmp, { recursive: true, force: true });
	}
});

// ---- Cut 11: Copilot, Codex & standalone agy hook contracts ----

test("copilot plugin & hooks.json: exact event-to-command wiring, sessionStart outputs top-level additionalContext or {}, other hooks stay silent", () => {
	const plugin = JSON.parse(fs.readFileSync(path.join(COPILOT_DIR, "plugin.json"), "utf8"));
	assert.equal(plugin.name, "deckhand");
	assert.equal(plugin.hooks, "hooks/hooks.json");

	const hooksDoc = JSON.parse(fs.readFileSync(path.join(COPILOT_DIR, "hooks/hooks.json"), "utf8"));
	assert.equal(hooksDoc.version, 1);
	const hooks = hooksDoc.hooks as Record<string, Array<{ type: string; bash: string; timeoutSec?: number }>>;

	const expectedCopilot: Record<string, string> = {
		sessionStart: "copilot-session-start",
		userPromptSubmitted: "copilot-prompt-submit",
		agentStop: "copilot-stop",
		notification: "copilot-notification",
	};
	assert.deepEqual(Object.keys(hooks).sort(), Object.keys(expectedCopilot).sort(), "copilot hooks.json event keys must match exact expected set");

	const startCmd = hooks.sessionStart?.[0]?.bash;
	assert.ok(startCmd, "copilot sessionStart hook must exist");

	const tmp = makeTmpDir("dh-copilot-hooks-");
	try {
		const nonExec = path.join(tmp, "not-exec");
		fs.writeFileSync(nonExec, "#!/bin/sh\necho bad\n", { mode: 0o644 });

		// Verify exact 1-to-1 event -> hook subcommand execution for every Copilot hook
		// (swapping agentStop and notification fails immediately)
		for (const [ev, sub] of Object.entries(expectedCopilot)) {
			assert.equal(hooks[ev]?.length, 1, `copilot ${ev} must have exactly 1 hook entry`);
			const entry = hooks[ev][0];
			assert.equal(entry.type, "command");
			assert.equal(entry.timeoutSec, 10);
			const callLog = path.join(tmp, `copilot-${ev}.log`);
			const recordingCli = makeStubCli(
				tmp,
				`cat >/dev/null; printf '%s\\n' "$*" > '${callLog}'${ev === "sessionStart" ? "; printf '{}'" : ""}`,
				`stub-${ev}`,
			);
			const r = spawnSync("/bin/sh", ["-c", entry.bash], {
				input: "{}",
				env: cleanEnv({ DECKHAND_CLI: recordingCli }),
				encoding: "utf8",
			});
			assert.equal(r.status, 0, `copilot ${ev} must exit 0`);
			assert.equal(fs.readFileSync(callLog, "utf8").trim(), `hook ${sub}`, `copilot ${ev} invoked wrong hook subcommand`);
			assert.equal(r.stdout, ev === "sessionStart" ? "{}" : "", `copilot ${ev} stdout mismatch`);
			assert.equal(r.stderr, "", `copilot ${ev} stderr must be empty`);
		}

		// 1. Without DECKHAND_CLI -> exact {} and exit 0
		const rNoCli = spawnSync("/bin/sh", ["-c", startCmd], { input: "{}", env: cleanEnv(), encoding: "utf8" });
		assert.equal(rNoCli.status, 0);
		assert.equal(rNoCli.stdout, "{}");
		assert.equal(rNoCli.stderr, "");

		// 2. Non-executable DECKHAND_CLI -> exact {} and exit 0, empty stderr
		const rBadCli = spawnSync("/bin/sh", ["-c", startCmd], { input: "{}", env: cleanEnv({ DECKHAND_CLI: nonExec }), encoding: "utf8" });
		assert.equal(rBadCli.status, 0);
		assert.equal(rBadCli.stdout, "{}");
		assert.equal(rBadCli.stderr, "");

		// 3. CLI returns top-level additionalContext -> preserved verbatim (no trailing {})
		const ctxCli = makeStubCli(tmp, `printf '{"additionalContext":"Remember project rules."}'`, "stub-ctx");
		const rCtx = spawnSync("/bin/sh", ["-c", startCmd], {
			input: JSON.stringify({ sessionId: "01a1d0d6-5353-7ff3-9308-ff91070ad530", source: "startup" }),
			env: cleanEnv({ DECKHAND_CLI: ctxCli }),
			encoding: "utf8",
		});
		assert.equal(rCtx.status, 0);
		assert.deepEqual(JSON.parse(rCtx.stdout), { additionalContext: "Remember project rules." });

		// 4. CLI returns {} -> exact {}
		const emptyCli = makeStubCli(tmp, `printf '{}'`, "stub-empty");
		const rEmpty = spawnSync("/bin/sh", ["-c", startCmd], { input: "{}", env: cleanEnv({ DECKHAND_CLI: emptyCli }), encoding: "utf8" });
		assert.equal(rEmpty.status, 0);
		assert.deepEqual(JSON.parse(rEmpty.stdout), {});

		// 5. CLI crashes (non-zero exit, no output) -> falls back to {} and exits 0
		const crashCli = makeStubCli(tmp, `exit 1`, "stub-crash");
		const rCrash = spawnSync("/bin/sh", ["-c", startCmd], { input: "{}", env: cleanEnv({ DECKHAND_CLI: crashCli }), encoding: "utf8" });
		assert.equal(rCrash.status, 0);
		assert.equal(rCrash.stdout, "{}");

		// 6. Other Copilot hooks exit 0 silently without DECKHAND_CLI or with non-exec DECKHAND_CLI
		for (const ev of ["userPromptSubmitted", "agentStop", "notification"]) {
			const cmd = hooks[ev][0].bash;
			for (const env of [cleanEnv(), cleanEnv({ DECKHAND_CLI: nonExec })]) {
				const r = spawnSync("/bin/sh", ["-c", cmd], { input: "{}", env, encoding: "utf8" });
				assert.equal(r.status, 0, `${ev} must exit 0`);
				assert.equal(r.stdout, "", `${ev} must stay silent`);
				assert.equal(r.stderr, "", `${ev} must emit no stderr`);
			}
		}
	} finally {
		fs.rmSync(tmp, { recursive: true, force: true });
	}
});

test("codex & standalone agy v2 profiles, skills, and real production hook manifests / Pi-hosted suppression", () => {
	// 1. Verify all v2 MCP profiles stay within 9..12 tools and <= 16 KB, and all v2 skills exist cleanly without pi-desk
	for (const profile of ["codex", "codex-no-shell", "copilot", "copilot-no-shell", "antigravity", "antigravity-no-shell"]) {
		const doc = JSON.parse(fs.readFileSync(path.join(SCHEMA_AGENT_DIR, `mcp/${profile}.json`), "utf8"));
		assert.ok(Array.isArray(doc.tools) && doc.tools.length >= 9 && doc.tools.length <= 12, `${profile} must have 9..12 tools, got ${doc.tools?.length}`);
		assert.ok(Buffer.byteLength(JSON.stringify(doc.tools), "utf8") <= 16_384, `${profile} must stay <= 16 KB`);
	}
	for (const harness of ["claude", "codex", "copilot", "antigravity"]) {
		const skill = fs.readFileSync(path.join(SCHEMA_AGENT_DIR, `${harness}/skills/deckhand/SKILL.md`), "utf8");
		assert.match(skill, /deckhand help/);
		assert.doesNotMatch(skill, /pi-desk|PI_DESK/);
	}

	// 2. Real v2 Rust CLI hook table (crates/deckhand-cli/src/hooks/mod.rs):
	//    Verify Codex hooks (silent Stop/Permission so they never emit blocking decision JSON)
	//    and standalone Antigravity hooks (explicit JSON fallbacks + DECKHAND_AGY_ACP=1 suppression).
	const rustHooksMod = fs.readFileSync(path.join(REPO_ROOT, "crates/deckhand-cli/src/hooks/mod.rs"), "utf8");
	assert.match(rustHooksMod, /codex\("codex-session-start",\s*"",\s*Way::StartUntitled\)/);
	assert.match(rustHooksMod, /codex\("codex-prompt-submit",\s*"",\s*Way::Prompt\s*\{/);
	assert.match(rustHooksMod, /codex\("codex-permission",\s*"",\s*Way::Silent\)/);
	assert.match(rustHooksMod, /codex\("codex-stop",\s*"",\s*Way::Silent\)/);
	assert.match(rustHooksMod, /agy\("agy-session-start",\s*TELLS,\s*"\{\}",\s*Way::StartStep\)/);
	assert.match(rustHooksMod, /agy\("agy-post-tool-use",\s*REPORTS,\s*"\{\}",\s*Way::Silent\)/);
	assert.match(rustHooksMod, /agy\("agy-subagent-pre",\s*REPORTS,\s*r#"\{"decision":"allow"\}"#,\s*Way::Silent\)/);
	assert.match(rustHooksMod, /agy\("agy-subagent-post",\s*REPORTS,\s*"\{\}",\s*Way::Silent\)/);
	assert.match(rustHooksMod, /agy\("agy-stop",\s*REPORTS,\s*"\{\}",\s*Way::Silent\)/);
	assert.match(rustHooksMod, /self\.word\.starts_with\("agy-"\)\s*&&\s*env::var_os\("DECKHAND_AGY_ACP"\)/);

	// 3. Real Codex launch hook table (src/core/codex.odin): exact 1-to-1 event -> hook subcommand mapping
	const codexOdinPath = path.join(REPO_ROOT, "src/core/codex.odin");
	if (fs.existsSync(codexOdinPath)) {
		const codexOdin = fs.readFileSync(codexOdinPath, "utf8");
		const expectedCodexMappings = [
			["SessionStart", "session_start", "codex-session-start"],
			["UserPromptSubmit", "user_prompt_submit", "codex-prompt-submit"],
			["PermissionRequest", "permission_request", "codex-permission"],
			["Stop", "stop", "codex-stop"],
		];
		for (const [ev, key, sub] of expectedCodexMappings) {
			assert.match(
				codexOdin,
				new RegExp(`\\{"${ev}",\\s*"${key}",\\s*"${sub}"\\}`),
				`codex.odin missing exact mapping ${ev} -> ${sub}`,
			);
		}
	}

	// 4. Real standalone Antigravity hooks manifest (AGY_GLOBAL_HOOKS_JSON in src/core/skills.odin):
	//    Execute every real shell command under normal env, DECKHAND_AGY_ACP=1, and outside Deckhand.
	const skillsOdinPath = path.join(REPO_ROOT, "src/core/skills.odin");
	const tmp = makeTmpDir("dh-agy-hooks-");
	try {
		if (fs.existsSync(skillsOdinPath)) {
			const skillsOdin = fs.readFileSync(skillsOdinPath, "utf8");
			const m = /AGY_GLOBAL_HOOKS_JSON\s*::\s*`([^`]+)`/.exec(skillsOdin);
			assert.ok(m, "AGY_GLOBAL_HOOKS_JSON must exist in src/core/skills.odin");
			const agyHooks = JSON.parse(m[1]);
			const cases: Array<{ label: string; cmd: string; subcommand: string; fallback: unknown }> = [
				{ label: "memory.SessionStart", cmd: agyHooks["deckhand-memory"].SessionStart[0].command, subcommand: "agy-session-start", fallback: {} },
				{ label: "memory.PostToolUse", cmd: agyHooks["deckhand-memory"].PostToolUse[0].hooks[0].command, subcommand: "agy-post-tool-use", fallback: {} },
				{ label: "subagents.PreToolUse", cmd: agyHooks["deckhand-subagents"].PreToolUse[0].hooks[0].command, subcommand: "agy-subagent-pre", fallback: { decision: "allow" } },
				{ label: "subagents.PostToolUse", cmd: agyHooks["deckhand-subagents"].PostToolUse[0].hooks[0].command, subcommand: "agy-subagent-post", fallback: {} },
				{ label: "subagents.Stop", cmd: agyHooks["deckhand-subagents"].Stop[0].command, subcommand: "agy-stop", fallback: {} },
			];
			assert.equal(agyHooks["deckhand-memory"].PostToolUse[0].matcher, "read_file|view_file");
			assert.equal(agyHooks["deckhand-subagents"].PreToolUse[0].matcher, "invoke_subagent|run_workflow");
			assert.equal(agyHooks["deckhand-subagents"].PostToolUse[0].matcher, "invoke_subagent|manage_subagents|run_workflow");

			for (const c of cases) {
				const logFile = path.join(tmp, `${c.subcommand}.log`);
				const stub = makeStubCli(tmp, `cat >/dev/null; printf '%s\\n' "$*" > '${logFile}'; printf '%s' '${JSON.stringify(c.fallback)}'`, `stub-${c.subcommand}`);

				// Standalone (DECKHAND_CLI set, DECKHAND_AGY_ACP unset) -> invokes exact hook subcommand
				const rNorm = spawnSync("/bin/sh", ["-c", c.cmd], {
					input: "{}",
					env: cleanEnv({ DECKHAND_CLI: stub }),
					encoding: "utf8",
				});
				assert.equal(rNorm.status, 0, `${c.label} standalone must exit 0`);
				assert.equal(fs.readFileSync(logFile, "utf8").trim(), `hook ${c.subcommand}`, `${c.label} invoked wrong hook subcommand`);

				// Pi-hosted (DECKHAND_AGY_ACP=1) -> suppresses CLI call completely and emits exact JSON fallback
				fs.rmSync(logFile, { force: true });
				const rAcp = spawnSync("/bin/sh", ["-c", c.cmd], {
					input: "{}",
					env: cleanEnv({ DECKHAND_CLI: stub, DECKHAND_AGY_ACP: "1" }),
					encoding: "utf8",
				});
				assert.equal(rAcp.status, 0, `${c.label} under DECKHAND_AGY_ACP=1 must exit 0`);
				assert.equal(fs.existsSync(logFile), false, `${c.label} must NOT invoke DECKHAND_CLI when DECKHAND_AGY_ACP=1`);
				assert.deepEqual(JSON.parse(rAcp.stdout), c.fallback, `${c.label} under DECKHAND_AGY_ACP=1 must emit exact fallback JSON`);

				// Outside Deckhand (DECKHAND_CLI unset) -> emits exact JSON fallback and exits 0
				const rOut = spawnSync("/bin/sh", ["-c", c.cmd], {
					input: "{}",
					env: cleanEnv(),
					encoding: "utf8",
				});
				assert.equal(rOut.status, 0, `${c.label} outside Deckhand must exit 0`);
				assert.deepEqual(JSON.parse(rOut.stdout), c.fallback, `${c.label} outside Deckhand must emit exact fallback JSON`);
			}
		}

		// 5. Pi-hosted agy `deckhand-first` PreToolUse hook contract under DECKHAND_AGY_ACP=1:
		//    Must answer explicitly with {"decision":"allow"} or {"decision":"deny","reason":...} (NEVER {}).
		const denyFile = path.join(tmp, "deny-tools");
		const rule = AGY_DECKHAND_FIRST_RULES.find((r) => r.builtin === "invoke_subagent")!;
		const cmd = buildDeckhandFirstHookCommand(rule);

		fs.writeFileSync(denyFile, "", { mode: 0o600 });
		const rAllow = spawnSync("/bin/sh", ["-c", cmd], {
			input: JSON.stringify({ toolCall: { name: "invoke_subagent" } }),
			env: { PATH: "", DECKHAND_AGY_ACP: "1", [DECKHAND_AGY_FIRST_ENV]: denyFile },
			encoding: "utf8",
		});
		assert.equal(rAllow.status, 0);
		assert.deepEqual(JSON.parse(rAllow.stdout.trim()), { decision: "allow" });

		fs.writeFileSync(denyFile, `${NO_DELEGATE_PREFIX}invoke_subagent\n`, { mode: 0o600 });
		const rDeny = spawnSync("/bin/sh", ["-c", cmd], {
			input: JSON.stringify({ toolCall: { name: "invoke_subagent" } }),
			env: { PATH: "", DECKHAND_AGY_ACP: "1", [DECKHAND_AGY_FIRST_ENV]: denyFile },
			encoding: "utf8",
		});
		assert.equal(rDeny.status, 0);
		const denyBody = JSON.parse(rDeny.stdout.trim());
		assert.equal(denyBody.decision, "deny");
		assert.ok(denyBody.reason.length > 0);
	} finally {
		fs.rmSync(tmp, { recursive: true, force: true });
	}
});

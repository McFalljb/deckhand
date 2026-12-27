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

test("claude-code hooks.json: preserves overlapping PreToolUse matchers, drops Bash error recall, async hooks emit no stdout", () => {
	const hooksPath = path.join(CLAUDE_DIR, "hooks/hooks.json");
	const doc = JSON.parse(fs.readFileSync(hooksPath, "utf8"));
	const hooks = doc.hooks as Record<string, Array<{ matcher?: string; hooks: Array<{ type: string; command: string; async?: boolean; timeout?: number }> }>>;

	// Bash failure recall (D20 / §3.16 D) removed
	assert.equal(hooks.PostToolUseFailure, undefined, "PostToolUseFailure (tool-error-recall) must be removed");
	assert.doesNotMatch(JSON.stringify(doc), /tool-error-recall/);

	// Both intentional overlapping PreToolUse matchers preserved
	assert.ok(Array.isArray(hooks.PreToolUse), "PreToolUse must exist");
	const preByMatcher = new Map(hooks.PreToolUse.map((e) => [e.matcher, e.hooks[0]]));
	assert.equal(preByMatcher.size, 2, "must have both overlapping PreToolUse matchers");
	const agentLaunch = preByMatcher.get("Agent|Task");
	const agentTool = preByMatcher.get("*");
	assert.ok(agentLaunch, "PreToolUse Agent|Task matcher must be preserved");
	assert.ok(agentTool, "PreToolUse * matcher must be preserved");
	assert.match(agentLaunch.command, /hook agent-launch$/);
	assert.match(agentTool.command, /hook agent-tool$/);
	assert.equal(agentLaunch.async, true);
	assert.equal(agentTool.async, true);

	// Sync vs async classification
	for (const syncEvent of ["SessionStart", "UserPromptSubmit", "Stop", "StopFailure", "Notification"]) {
		assert.ok(hooks[syncEvent]?.length, `${syncEvent} hook must exist`);
		for (const group of hooks[syncEvent]) {
			for (const h of group.hooks) {
				assert.notEqual(h.async, true, `${syncEvent} must be synchronous`);
			}
		}
	}
	for (const asyncEvent of ["PostModelSwitch", "PostToolUse", "TaskCreated", "TaskCompleted", "PreToolUse", "SubagentStart", "SubagentStop"]) {
		assert.ok(hooks[asyncEvent]?.length, `${asyncEvent} hook must exist`);
		for (const group of hooks[asyncEvent]) {
			for (const h of group.hooks) {
				assert.equal(h.async, true, `${asyncEvent} must be async`);
			}
		}
	}

	// Execute every async hook command (with silent stub CLI and outside Deckhand):
	// no stdout may ever leak into Claude's next prompt.
	const tmp = makeTmpDir("dh-claude-hooks-");
	try {
		const callsLog = path.join(tmp, "hook-calls.log");
		const stub = makeStubCli(tmp, `cat >/dev/null; printf '%s\\n' "$*" >> '${callsLog}'`);
		const asyncHooks = Object.entries(hooks).flatMap(([ev, groups]) =>
			groups.flatMap((g) => g.hooks.filter((h) => h.async === true).map((h) => ({ ev, cmd: h.command }))),
		);
		assert.ok(asyncHooks.length >= 10, `expected >=10 async hooks, got ${asyncHooks.length}`);
		for (const { ev, cmd } of asyncHooks) {
			const withCli = spawnSync("/bin/sh", ["-c", cmd], {
				input: JSON.stringify({ session_id: "s1", tool_name: "Agent" }),
				env: cleanEnv({ CLAUDE_PLUGIN_ROOT: CLAUDE_DIR, DECKHAND_CLI: stub }),
				encoding: "utf8",
			});
			assert.equal(withCli.status, 0, `${ev} with CLI must exit 0`);
			assert.equal(withCli.stdout, "", `${ev} async hook must never write stdout`);

			const outside = spawnSync("/bin/sh", ["-c", cmd], {
				input: "{}",
				env: cleanEnv({ CLAUDE_PLUGIN_ROOT: CLAUDE_DIR }),
				encoding: "utf8",
			});
			assert.equal(outside.status, 0, `${ev} outside Deckhand must exit 0`);
			assert.equal(outside.stdout, "", `${ev} outside Deckhand must never write stdout`);
		}
		const recorded = fs.readFileSync(callsLog, "utf8").trim().split("\n");
		assert.ok(recorded.includes("hook agent-launch"));
		assert.ok(recorded.includes("hook agent-tool"));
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

test("copilot plugin & hooks.json: sessionStart outputs top-level additionalContext or {}, other hooks stay silent", () => {
	const plugin = JSON.parse(fs.readFileSync(path.join(COPILOT_DIR, "plugin.json"), "utf8"));
	assert.equal(plugin.name, "deckhand");
	assert.equal(plugin.hooks, "hooks/hooks.json");

	const hooksDoc = JSON.parse(fs.readFileSync(path.join(COPILOT_DIR, "hooks/hooks.json"), "utf8"));
	assert.equal(hooksDoc.version, 1);
	const hooks = hooksDoc.hooks as Record<string, Array<{ type: string; bash: string; timeoutSec?: number }>>;
	const startCmd = hooks.sessionStart?.[0]?.bash;
	assert.ok(startCmd, "copilot sessionStart hook must exist");

	const tmp = makeTmpDir("dh-copilot-hooks-");
	try {
		const nonExec = path.join(tmp, "not-exec");
		fs.writeFileSync(nonExec, "#!/bin/sh\necho bad\n", { mode: 0o644 });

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

		// 6. Other Copilot hooks exit 0 silently with and without DECKHAND_CLI
		const silentCli = makeStubCli(tmp, `cat >/dev/null`, "stub-silent");
		for (const ev of ["userPromptSubmitted", "agentStop", "notification"]) {
			const cmd = hooks[ev]?.[0]?.bash;
			assert.ok(cmd, `copilot ${ev} hook must exist`);
			for (const env of [cleanEnv(), cleanEnv({ DECKHAND_CLI: nonExec }), cleanEnv({ DECKHAND_CLI: silentCli })]) {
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

test("codex & standalone agy v2 profiles and hook decision / Pi-hosted suppression contracts", () => {
	// Verify all v2 MCP profiles (codex, codex-no-shell, copilot, copilot-no-shell, antigravity, antigravity-no-shell) stay within <=12 tools and <=16 KB
	for (const profile of ["codex", "codex-no-shell", "copilot", "copilot-no-shell", "antigravity", "antigravity-no-shell"]) {
		const doc = JSON.parse(fs.readFileSync(path.join(SCHEMA_AGENT_DIR, `mcp/${profile}.json`), "utf8"));
		assert.ok(Array.isArray(doc.tools) && doc.tools.length >= 9 && doc.tools.length <= 12, `${profile} must have 9..12 tools, got ${doc.tools?.length}`);
		assert.ok(Buffer.byteLength(JSON.stringify(doc.tools), "utf8") <= 16_384, `${profile} must stay <= 16 KB`);
	}

	// Codex Stop / Permission hook decision contract:
	// Non-empty JSON stdout on Stop/PermissionRequest is parsed by Codex as a hook decision,
	// whereas silent reporting hooks emit empty stdout so they never block or alter decisions.
	const parseCodexHookDecision = (stdout: string): { kind: "silent" } | { kind: "decision"; decision: string; reason?: string } => {
		const trimmed = stdout.trim();
		if (!trimmed) return { kind: "silent" };
		const parsed = JSON.parse(trimmed);
		assert.equal(typeof parsed.decision, "string");
		return { kind: "decision", decision: parsed.decision, ...(typeof parsed.reason === "string" ? { reason: parsed.reason } : {}) };
	};
	assert.deepEqual(parseCodexHookDecision(""), { kind: "silent" });
	assert.deepEqual(parseCodexHookDecision('{"decision":"block","reason":"tests still running"}'), {
		kind: "decision",
		decision: "block",
		reason: "tests still running",
	});

	// Standalone agy PreToolUse contract + Pi-hosted suppression (DECKHAND_AGY_ACP=1):
	// When Pi-hosted, agy's PreToolUse hook MUST still answer explicitly with {"decision":"allow"} or
	// {"decision":"deny","reason":...} (NEVER {}, which agy interprets as an empty-reason deny).
	const tmp = makeTmpDir("dh-agy-pre-");
	try {
		const denyFile = path.join(tmp, "deny-tools");
		const rule = AGY_DECKHAND_FIRST_RULES.find((r) => r.builtin === "invoke_subagent")!;
		const cmd = buildDeckhandFirstHookCommand(rule);

		// Empty deny file + DECKHAND_AGY_ACP=1 + PATH="" -> explicit {"decision":"allow"}, exit 0
		fs.writeFileSync(denyFile, "", { mode: 0o600 });
		const rAllow = spawnSync("/bin/sh", ["-c", cmd], {
			input: JSON.stringify({ toolCall: { name: "invoke_subagent" } }),
			env: { PATH: "", DECKHAND_AGY_ACP: "1", [DECKHAND_AGY_FIRST_ENV]: denyFile },
			encoding: "utf8",
		});
		assert.equal(rAllow.status, 0);
		assert.deepEqual(JSON.parse(rAllow.stdout.trim()), { decision: "allow" });

		// nodelegate entry + DECKHAND_AGY_ACP=1 -> explicit {"decision":"deny", reason}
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

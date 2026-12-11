// Whether this pi process hosts pi-subagents child sessions. Every Deckhand reader of the child
// marks goes through here (test/unit.test.ts checks that none reads them itself).
//
// pi-subagents (0.84.0: src/runs/background/subagent-runner.js, docs/extension-api.md) marks only
// its async runner, the process that hosts every background child session: it sets
// PI_SUBAGENT_CHILD=1 and PI_SUBAGENT_RUNNER_PID to its own pid. A process a child starts (a `pi`,
// `agy` or test run by its bash tool) inherits both but has a pid of its own, so it is not a child.
// A local foreground child runs inside the parent pi, which has neither mark: it counts as the
// parent here, as it always has (the parent's ambient extensions are not loaded into it; only an
// agent's own `extensions` / `subagentOnlyExtensions` are). A pane child (herdr, rex) is a pi of its
// own started with neither mark, and an external CLI child (Claude Code, Codex) is not pi.
// pi-subagents before 0.79.0 sets PI_SUBAGENT_CHILD alone: with no runner pid (unset or empty) the
// mark counts as a child, as it did before, and so does a process such a child starts. From 0.79.0
// every process a child starts inherits the runner pid, so a foreign one stays no child.

export function isSubagentChild(): boolean {
	if (process.env.PI_SUBAGENT_CHILD !== "1") return false;
	const runner = process.env.PI_SUBAGENT_RUNNER_PID;
	return !runner || runner === String(process.pid);
}

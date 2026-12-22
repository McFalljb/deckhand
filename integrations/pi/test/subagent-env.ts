// Loaded before every test file (`node --test --import ./test/subagent-env.ts`: package.json and
// scripts/test-js.sh) and imported by the files that use SUBAGENT_CHILD. Each test process starts
// as one a pi-subagents child's bash tool would start: PI_SUBAGENT_CHILD=1 and a runner pid not its
// own, as inherited (lib/subagent-child.ts). So the suite runs the same inside a subagent and out,
// and an extension that takes the inherited marks for its own fails here, in CI too. The outer
// session's DECKHAND_WORKER_BRIEF_FILE and PI_SUBAGENT_PARENT_SESSION, if any, are taken out.
//
// Extensions make and prune session scratch folders (lib/guardrails.ts scratchTmp: in /tmp when
// TMPDIR is long or /tmp itself). A test process with such a TMPDIR (scripts/test-js.sh sets a short
// one) gets its own folder, so no test touches the user's real sessions' folders.
import { mkdtempSync, rmSync } from "node:fs";
import os from "node:os";
import { scratchTmp } from "../lib/guardrails.ts";

if (scratchTmp() === "/tmp") {
	const dir = mkdtempSync("/tmp/dhjs-");
	process.env.TMPDIR = dir;
	process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
}
process.env.PI_SUBAGENT_CHILD = "1";
process.env.PI_SUBAGENT_RUNNER_PID = String(process.ppid);
delete process.env.PI_SUBAGENT_PARENT_SESSION;
delete process.env.DECKHAND_WORKER_BRIEF_FILE;

/** The marks of a real pi-subagents child, the async runner itself: the runner pid is this process's. */
export const SUBAGENT_CHILD = { PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid) } as const;

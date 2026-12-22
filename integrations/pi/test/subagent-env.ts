// Loaded before every test file (`node --test --import ./test/subagent-env.ts`: package.json and
// scripts/test-js.sh) and imported by the files that use SUBAGENT_CHILD. Each test process starts
// as one a pi-subagents child's bash tool would start: PI_SUBAGENT_CHILD=1 and a runner pid not its
// own, as inherited (lib/subagent-child.ts). So the suite runs the same inside a subagent and out,
// and an extension that takes the inherited marks for its own fails here, in CI too. The outer
// session's DECKHAND_WORKER_BRIEF_FILE and PI_SUBAGENT_PARENT_SESSION, if any, are taken out.
//
// Extensions make and prune session scratch folders, in /tmp/deckhand-scratch-<uid> when TMPDIR is
// long or /tmp itself (lib/guardrails.ts scratchTmp). So each test process always gets a short temp
// folder of its own, whatever it inherits: also a folder nested in it stays short, and no test
// touches the user's real sessions' folders (Scope.env in pi-suite-helpers.ts refuses a longer one).
import { mkdtempSync, rmSync } from "node:fs";

const dir = mkdtempSync("/tmp/dh");
process.env.TMPDIR = dir;
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
process.env.PI_SUBAGENT_CHILD = "1";
process.env.PI_SUBAGENT_RUNNER_PID = String(process.ppid);
delete process.env.PI_SUBAGENT_PARENT_SESSION;
delete process.env.DECKHAND_WORKER_BRIEF_FILE;

/** The marks of a real pi-subagents child, the async runner itself: the runner pid is this process's. */
export const SUBAGENT_CHILD = { PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid) } as const;

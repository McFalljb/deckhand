// The first import of every test file (kit.test.ts checks that), so `node --test test/<file>.test.ts`
// alone is enough; `--import ./test/subagent-env.ts` (package.json, scripts/test-js.sh) does the same.
//
// Nothing of the user's is in reach: HOME, PI_CODING_AGENT_DIR and TMPDIR are a folder of the test
// process's own, and no DECKHAND_*, PI_* or GIT_* variable comes in from outside (the desk's socket
// and tokens, the notes folder; a git hook's GIT_DIR or GIT_INDEX_FILE would aim a fixture's git at
// the user's repository), nor their ssh agent. PI_SUBAGENTS_DIR and PI_PACKAGE_DIR stay: they ask for
// tests (optional.test.ts; antigravity.test.ts, of the pi version there).
//
// The folder is in the session's scratch folder when there is one: a read-only session can write
// nowhere else. Extensions make and prune session scratch folders in /tmp/deckhand-scratch-<uid>, the
// user's real ones, when TMPDIR is long (lib/guardrails.ts scratchTmp): never in a test, whatever its
// length. A Unix socket's path must fit in 103 bytes, of which this folder's may take 75.
//
// Each test process also starts as one a pi-subagents child's bash tool would start:
// PI_SUBAGENT_CHILD=1 and a runner pid not its own, as inherited (lib/subagent-child.ts). So the suite
// runs the same inside a subagent and out, and an extension that takes the inherited marks for its
// own fails here, in CI too.
import assert from "node:assert/strict";
import { existsSync, mkdirSync, mkdtempSync, realpathSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import os from "node:os";
import path from "node:path";

const scratch = process.env.DECKHAND_SCRATCH;
const dir = mkdtempSync(path.join(scratch && existsSync(scratch) ? scratch : "/tmp", "dh"));
process.on("exit", () => rmSync(dir, { recursive: true, force: true }));
for (const k of Object.keys(process.env)) if (/^(?:(?:DECKHAND|PI|GIT)_|SSH_AUTH_SOCK$)/.test(k) && k !== "PI_SUBAGENTS_DIR" && k !== "PI_PACKAGE_DIR") delete process.env[k];
process.env.TMPDIR = dir;
process.env.HOME = path.join(dir, "home");
process.env.PI_CODING_AGENT_DIR = path.join(dir, "home/.pi/agent");
mkdirSync(process.env.PI_CODING_AGENT_DIR, { recursive: true });
process.env.PI_SUBAGENT_CHILD = "1";
process.env.PI_SUBAGENT_RUNNER_PID = String(process.ppid);
(globalThis as any)[Symbol.for("test.deckhand.scratchTmpMax")] = Infinity;

/** Throws unless the scratch folders made with `tmp` as TMPDIR are in this test process's own folder. */
export function assertOwnScratch(tmp = os.tmpdir()): void {
	// loaded only here, after the environment is set
	const { scratchRoot, scratchTmp } = createRequire(import.meta.url)("../lib/guardrails.ts");
	const root = path.resolve(scratchRoot(scratchTmp(tmp)));
	assert.ok([dir, realpathSync(dir)].some((own) => root.startsWith(`${own}/`)), `refusing to run: scratch folders would be made in ${root}, not in this test's ${dir}`);
}
assertOwnScratch();

/** The marks of a real pi-subagents child, the async runner itself: the runner pid is this process's. */
export const SUBAGENT_CHILD = { PI_SUBAGENT_CHILD: "1", PI_SUBAGENT_RUNNER_PID: String(process.pid) } as const;

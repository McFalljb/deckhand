/**
 * The operating system's write limit for a read-only session's `bash` (lib/guardrails.ts): the
 * command, and everything it starts, may write files only under the session's scratch folder. The
 * kernel decides, so no spelling of a path, variable, `cd` or script gets around it. Reads, network
 * and what may be run stay as they are.
 *
 * - macOS: /usr/bin/sandbox-exec with PROFILE.
 * - Linux: bubblewrap (`bwrap`), where it is installed and may make its namespaces. Its processes see
 *   only each other, and all end with the command. A setuid bwrap is not used. /run/user is empty but
 *   for the user's ssh agent (agentSocket).
 * - Elsewhere, or when the check in confinement() fails (pi itself in a sandbox, say): none, and
 *   the text guard (lib/shell-scanner.ts) refuses commands as before.
 *
 * It stops an agent's mistakes and careless commands; it is not a sandbox for hostile code. Not
 * covered:
 * - what a program that already runs does when asked over a socket or a system service: a tmux or
 *   Docker server, the desk itself, on Linux system services and sockets outside /run/user;
 * - on macOS, signals to the user's other processes, and two kinds of temporary files with fixed
 *   names outside the folder (PROFILE);
 * - remote machines, reading, and the network.
 */
import { spawnSync } from "node:child_process";
import { existsSync, lstatSync, realpathSync, rmSync, statSync } from "node:fs";
import path from "node:path";

/** Rewrites a bash command so that it runs with writes only under `scratch` (a real path: realScratch). */
export type Confine = (command: string, scratch: string) => string;

// macOS's mktemp ignores TMPDIR unless it is given a template.
export const READ_ONLY_HINT = 'read-only session: writes are only allowed under $DECKHAND_SCRATCH (mktemp: use mktemp "$TMPDIR/x.XXXX")';

// The last matching rule wins. S: the scratch folder's real path.
// - The folder itself can't be removed or renamed: a symlink put in its place would move the next
//   command's limit to wherever it points.
// - /bin/bash 3.2 keeps heredocs in /var/tmp/sh-thd-<n>, and Apple's diff copies a pipe (`diff <(a) <(b)`)
//   to /tmp/diff.<random>, whatever TMPDIR says. Any command may make, change or remove files so named.
// - `open`, Apple Events (osascript) and `defaults write` have a program outside the limit do the work.
// - A sandboxed process can't start a setuid program. ps is one; it writes nothing.
const PROFILE = `(version 1)
(allow default)
(deny file-write*)
(allow file-write* (subpath (param "S")) (subpath "/dev/fd")
	(literal "/dev/null") (literal "/dev/tty") (literal "/dev/stdout") (literal "/dev/stderr"))
(deny file-write-unlink (literal (param "S")))
(allow file-write-data (literal "/private/var/tmp"))
(allow file-write-create file-write-data file-write-unlink
	(regex #"^/private/var/tmp/sh-thd-[0-9]+$") (regex #"^/private/tmp/diff\\.[A-Za-z0-9]+$"))
(allow process-exec (with no-sandbox) (literal "/bin/ps"))
(deny lsopen)
(deny appleevent-send)
(deny user-preference-write)`;

export const shellQuote = (s: string): string => `'${s.replaceAll("'", `'\\''`)}'`;

// Fixed paths: not one that $PATH may name.
const SANDBOX_EXEC = "/usr/bin/sandbox-exec";
const BWRAPS = ["/usr/bin/bwrap", "/usr/local/bin/bwrap", "/run/wrappers/bin/bwrap", "/run/current-system/sw/bin/bwrap"];

/** Whether `p` is a bwrap to use, so not a setuid one: that makes no user namespace, and the command keeps the user's rights over their other processes. */
export function plainBwrap(p: string): boolean {
	try {
		return (statSync(p).mode & 0o4000) === 0;
	} catch {
		return false;
	}
}

/** The socket of the user's ssh agent (SSH_AUTH_SOCK, links followed) when it is in their /run/user folder; never D-Bus's or systemd's, which would run a command unconfined. */
function agentSocket(): string | undefined {
	try {
		const real = realpathSync(process.env.SSH_AUTH_SOCK ?? "");
		const name = path.relative(`/run/user/${process.getuid?.()}`, real);
		return /^\.\.(?:\/|$)|^systemd\/|(?:^|\/)bus$/.test(name) || !statSync(real).isSocket() ? undefined : real;
	} catch {
		return undefined;
	}
}

function candidate(): Confine | undefined {
	// `exec`: the shell pi started becomes the confined one, so its process group and exit code hold.
	const run = (argv: string[], command: string) => `exec ${argv.map(shellQuote).join(" ")} "\${BASH:-bash}" -c -- ${shellQuote(command)}`;
	if (process.platform === "darwin" && existsSync(SANDBOX_EXEC)) return (command, scratch) => run([SANDBOX_EXEC, "-D", `S=${scratch}`, "-p", PROFILE], command);
	const bwrap = process.platform === "linux" ? BWRAPS.find(plainBwrap) : undefined;
	if (!bwrap) return undefined;
	// /run/user: the user's own services (systemd, D-Bus) listen there and would run a command unconfined.
	const hidden = existsSync("/run/user") ? ["--tmpfs", "/run/user"] : [];
	return (command, scratch) => {
		// Looked up for each command, and -try: the agent may have ended or restarted. By its real path: a link to it in /run/user is hidden.
		const agent = agentSocket();
		const shown = agent ? ["--ro-bind-try", agent, agent, "--setenv", "SSH_AUTH_SOCK", agent] : [];
		return run([bwrap, "--ro-bind", "/", "/", "--dev", "/dev", "--unshare-pid", "--proc", "/proc", "--unshare-ipc", ...hidden, ...shown, "--unsetenv", "DBUS_SESSION_BUS_ADDRESS",
			"--bind", scratch, scratch, "--cap-drop", "ALL", "--die-with-parent", "--"], command);
	};
}

/**
 * This machine's way to confine a command, checked by running one: a write in `scratch` must work
 * and one next to it must fail. undefined: none that works.
 */
export function confinement(scratch: string): Confine | undefined {
	const confine = candidate();
	if (!confine) return undefined;
	const inside = path.join(scratch, ".confine-check");
	const outside = `${scratch}.confine-check`;
	try {
		const r = spawnSync("bash", ["-c", confine(`: > ${shellQuote(inside)} && ! : > ${shellQuote(outside)}`, scratch)], { stdio: "ignore", timeout: 10_000 });
		return r.status === 0 && existsSync(inside) && !existsSync(outside) ? confine : undefined;
	} catch {
		return undefined;
	} finally {
		for (const f of [inside, outside]) rmSync(f, { force: true });
	}
}

/** The real path of a session's scratch folder, or undefined when it is not a directory itself (its parents may be links). */
export function realScratch(scratch: string): string | undefined {
	try {
		return lstatSync(scratch).isDirectory() ? realpathSync(scratch) : undefined;
	} catch {
		return undefined;
	}
}

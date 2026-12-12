/**
 * Research jobs: a job's `access: research` (src/core/jobs.odin job_argv: `--tools read,find,ls,bash`,
 * `-e extensions/guardrails/readonly.ts`, PI_KIT_READONLY=1 and PI_KIT_RESEARCH=1). A read-only
 * session that reads untrusted transcripts and has a shell, guarded in three layers:
 *
 * - The boundary: every bash command runs under macOS's sandbox-exec with SANDBOX_PROFILE
 *   (sandboxedCommand). No network (Unix sockets too, so not Deckhand's socket); writes only to the
 *   session's scratch folder (also the command's TMPDIR) and /dev/null, /dev/zero, /dev/tty,
 *   /dev/fd/N, and /var/tmp/sh-thd-N (macOS's bash 3.2 makes here-documents there whatever TMPDIR
 *   says, once access(2) finds /var/tmp writable); no reads of credentials (researchSecretPath's rules, as regexes and parameters); no
 *   keychain, Launch Services, Apple events or pasteboard. Child processes inherit it. Without
 *   sandbox-exec (Linux), with no scratch folder, or when the profile does not load, the shell is
 *   refused: never run unsandboxed.
 * - The read tools: `read` refuses a credential file, and `ls` and `find` a credential folder
 *   (researchToolBlock). pi's own `grep` is not given to research jobs (it searches hidden files
 *   in pi's process, outside the sandbox): searches go through the shell (`rg`, `grep`).
 * - The shell scanner's research list (lib/shell-scanner.ts mutatingReason `research`): an
 *   accident guard that says why early, not the boundary.
 *
 * Credentials here are credential-paths.ts' rules for agents (agentCredentialChecker), and by name
 * wherever they are: its secret-looking file names (secretLookingName: .env, .netrc, id_*, *.pem,
 * a data file named for a token, ...), its secret folders (SECRET_FOLDERS but .git), Claude's,
 * Codex's and agy's sign-in files, the keychains, and Deckhand's own secrets in its data folder
 * (DECKHAND_SECRETS).
 */

import { execFileSync } from "node:child_process";
import { accessSync, constants, lstatSync, mkdirSync, realpathSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import { dataRoot } from "./agy-accounts.ts";
import { AGY_TOKEN_FILES, agentCredentialChecker, both, canonical, DATA_EXTENSIONS, PI_SIGN_IN_FILES, SECRET_DOTFILES, SECRET_FOLDERS, secretLookingName } from "./credential-paths.ts";

export const SANDBOX_EXEC = "/usr/bin/sandbox-exec";

/** Deckhand's own secrets at the top of its data folder: tokens, paired browsers, sockets and the window's token, the browser profile, agy's profiles. */
export const DECKHAND_SECRETS = new Set(["tokens.json", "web-devices.json", "usage-salt", "run", "browser", "antigravity"]);
/** Secret folders by name anywhere (credential-paths.ts SECRET_FOLDERS; not .git, which research reads). */
const SECRET_DIRS = [...SECRET_FOLDERS].filter((d) => d !== ".git");
const CLAUDE_SECRET = (name: string) => name === ".credentials.json" || name === ".claude.json" || name.startsWith(".claude.json.");

// env-read-ok: HOME by name (through os.homedir's fallback)
const homeOf = (env: NodeJS.ProcessEnv) => path.resolve(env.HOME || os.homedir());

/** Deckhand's data folders (the core's data_dir_under: the new and old name on macOS). */
function dataDirs(env: NodeJS.ProcessEnv): string[] {
	const home = homeOf(env);
	if (process.platform !== "darwin") return [path.dirname(dataRoot(env))];
	const support = path.join(home, "Library", "Application Support");
	return [path.join(support, "Deckhand"), path.join(support, "pi-desk")];
}

const under = (p: string, dir: string) => p === dir || p.startsWith(dir.endsWith("/") ? dir : `${dir}/`);

/** Whether `abs` (absolute) is a credential file or folder, or lies in one, for a research session. */
export function researchSecretPath(abs: string, env: NodeJS.ProcessEnv = process.env): boolean { // env-read-ok: HOME and the checker's names
	const creds = agentCredentialChecker(env);
	const home = homeOf(env);
	const datas = dataDirs(env).flatMap(both);
	const keychains = both(path.join(home, "Library", "Keychains"));
	for (const p of both(path.resolve(abs))) {
		if (creds.isPath(p) || creds.isFolder(p)) return true;
		const parts = p.toLowerCase().split("/").filter(Boolean);
		const name = parts[parts.length - 1] ?? "";
		if (parts.some((d) => SECRET_DIRS.includes(d))) return true;
		if (secretLookingName(name) || CLAUDE_SECRET(name) || AGY_TOKEN_FILES.has(name)) return true;
		if (keychains.some((k) => under(p, k))) return true;
		for (const d of datas) if (p !== d && under(p, d) && DECKHAND_SECRETS.has(p.slice(d.length + 1).split("/")[0])) return true;
	}
	return false;
}

/**
 * Why a research session's read tool must not run, or undefined: `read` of a credential file,
 * `ls` or `find` of a credential folder (names below an allowed folder may show; their content
 * never), and pi's `grep` at all. Other tools: undefined (bash is the sandbox's).
 */
export function researchToolBlock(tool: string, input: unknown, cwd: string, env: NodeJS.ProcessEnv = process.env): string | undefined { // env-read-ok: researchSecretPath's names
	if (tool === "grep") return "Research job: pi's grep tool is off (it would search secret files); search with rg or grep in bash, which runs sandboxed.";
	if (tool !== "read" && tool !== "ls" && tool !== "find") return undefined;
	const raw = (input as { path?: unknown } | undefined)?.path;
	const given = typeof raw === "string" && raw !== "" ? raw : ".";
	const home = homeOf(env);
	const expanded = given === "~" ? home : given.startsWith("~/") ? path.join(home, given.slice(2)) : given;
	const abs = path.resolve(cwd, expanded.startsWith("@") ? expanded.slice(1) : expanded);
	return researchSecretPath(abs, env) ? `Research job: ${tool} of a credential file or folder is not allowed (${given}).` : undefined;
}

// ---- the sandbox ----

/** Case-insensitive regex text for a lower-case name (its letters as [aA]; . and other specials escaped). */
const ci = (s: string) => s.replace(/[a-z]/g, (c) => `[${c}${c.toUpperCase()}]`).replace(/[.+*?^$(){}|\\-]/g, (c) => `\\${c}`);
const alt = (names: Iterable<string>) => [...names].map(ci).join("|");

/**
 * The research shell's sandbox profile (SBPL). Static text from the lists above and in
 * credential-paths.ts: every path comes in by parameter (sandboxParams, resolved), never spliced
 * in. Later rules win: writes are denied, then allowed in the scratch folder and a few devices.
 */
export const SANDBOX_PROFILE = `(version 1)
(allow default)
(deny network*)
(deny file-write*)
(allow file-write*
  (subpath (param "SCRATCH"))
  (literal "/dev/null") (literal "/dev/zero") (literal "/dev/tty") (literal "/dev/dtracehelper")
  (regex #"^/dev/fd/[0-9]+$")
  (literal "/private/var/tmp")
  (require-all (subpath "/private/var/tmp") (regex #"/sh-thd-[0-9]+$")))
(deny file-read-data
  (regex #"/(${alt(SECRET_DIRS)})(/|$)")
  (regex #"/(${ci(".env")}(\\.[^/]*)?|${alt(SECRET_DOTFILES)}|${ci("id_")}[^/]*|[^/]*\\.(${alt(["key", "pem", "p12"])}))$")
  (require-all
    (regex #"/[^/]*(${alt(["token", "secret", "credential"])})[^/]*$")
    (require-any (regex #"/\\.?[^/.]*$") (regex #"\\.(${alt([...DATA_EXTENSIONS].filter(Boolean).map((e) => e.slice(1)))})$")))
  (regex #"/(${ci(".credentials.json")}|${ci(".claude.json")}[^/]*|${alt(AGY_TOKEN_FILES)})$")
  (regex #"/${ci(".codex")}/${ci("auth.json")}$")
  (literal (param "CODEX_AUTH"))
  ${[...PI_SIGN_IN_FILES].map((f) => `(literal (string-append (param "PI_AGENT") "/${f}"))`).join(" ")}
  (subpath (string-append (param "PI_AGENT") "/intercom"))
  (require-all (subpath (param "PI_AGENT")) (regex #"/${ci("cursor-sdk")}[^/]*\\.${ci("json")}$"))
  (subpath (param "KEYCHAINS"))
${["DATA_1", "DATA_2"].flatMap((d) => [...DECKHAND_SECRETS].map((s) => `  (subpath (string-append (param "${d}") "/${s}"))`)).join("\n")})
(deny mach-lookup
  (global-name "com.apple.SecurityServer") (global-name "com.apple.securityd.xpc")
  (global-name "com.apple.coreservices.launchservicesd") (global-name "com.apple.coreservices.appleevents")
  (global-name "com.apple.pasteboard.1"))
`;

/** The profile's parameters: resolved, absolute paths (a symlinked home or folder must not open a hole). */
export function sandboxParams(scratchReal: string, env: NodeJS.ProcessEnv = process.env): Record<string, string> { // env-read-ok: HOME, PI_CODING_AGENT_DIR, CODEX_HOME by name
	const home = homeOf(env);
	const real = (p: string) => canonical(p) ?? p;
	const agent = path.resolve(env.PI_CODING_AGENT_DIR ? env.PI_CODING_AGENT_DIR.replace(/^~(?=\/|$)/, home) : path.join(home, ".pi", "agent"));
	const codex = env.CODEX_HOME && path.isAbsolute(env.CODEX_HOME) ? env.CODEX_HOME : path.join(home, ".codex");
	const [d1, d2 = d1] = dataDirs(env);
	return {
		SCRATCH: scratchReal,
		PI_AGENT: real(agent),
		CODEX_AUTH: real(path.join(codex, "auth.json")),
		KEYCHAINS: real(path.join(home, "Library", "Keychains")),
		DATA_1: real(d1),
		DATA_2: real(d2),
	};
}

const SAFE_WORD = /^[A-Za-z0-9_/.,:=+@%-]+$/;
const q = (s: string) => (SAFE_WORD.test(s) ? s : `'${s.replace(/'/g, `'\\''`)}'`);

// Profiles (with their parameters) that loaded: checked once each, with sandbox-exec running /usr/bin/true.
const loaded = new Map<string, string | undefined>();

export const RESEARCH_NO_SHELL = "Research job: there is no shell on this system (its sandbox needs macOS's sandbox-exec); use the read, ls and find tools.";

/**
 * `cmd` as it runs in a research session: under sandbox-exec with SANDBOX_PROFILE, TMPDIR in the
 * scratch folder, through /bin/bash. Or why it is refused (never run unsandboxed). `o` is for tests.
 */
export function sandboxedCommand(cmd: string, scratch: string, env: NodeJS.ProcessEnv = process.env, o: { platform?: string; exe?: string; profile?: string } = {}): { command?: string; refuse?: string } { // env-read-ok: sandboxParams' names
	if ((o.platform ?? process.platform) !== "darwin") return { refuse: RESEARCH_NO_SHELL };
	const exe = o.exe ?? SANDBOX_EXEC, profile = o.profile ?? SANDBOX_PROFILE;
	let real: string;
	try {
		if (!scratch || !path.isAbsolute(scratch) || !lstatSync(scratch).isDirectory()) throw new Error();
		real = realpathSync(scratch);
	} catch {
		return { refuse: "Research job: the shell needs the session's scratch folder, which could not be made." };
	}
	try {
		accessSync(exe, constants.X_OK);
	} catch {
		return { refuse: `Research job: the shell's sandbox (${exe}) is missing, so the shell is off.` };
	}
	const tmp = path.join(real, ".tmp");
	try {
		mkdirSync(tmp, { recursive: true, mode: 0o700 });
	} catch {}
	const params = Object.entries(sandboxParams(real, env)).flatMap(([k, v]) => ["-D", `${k}=${v}`]);
	const key = JSON.stringify([exe, profile, params]);
	if (!loaded.has(key)) {
		let err: string | undefined;
		try {
			execFileSync(exe, [...params, "-p", profile, "/usr/bin/true"], { stdio: ["ignore", "ignore", "pipe"], timeout: 10_000 });
		} catch (e) {
			err = String((e as { stderr?: Buffer }).stderr ?? (e as Error).message).trim().slice(0, 200) || "it exited with an error";
		}
		loaded.set(key, err);
	}
	const err = loaded.get(key);
	if (err !== undefined) return { refuse: `Research job: the shell's sandbox did not load (${err}), so the shell is off.` };
	return { command: `exec /usr/bin/env TMPDIR=${q(tmp)} ${[exe, ...params, "-p", profile, "/bin/bash", "-c", cmd].map(q).join(" ")}` };
}

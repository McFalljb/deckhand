/**
 * Conservative shell command scanner for read-only sessions (PI_KIT_READONLY=1, read-only
 * subagents, read-only jobs, and Antigravity execute approvals). Accident guard, not a sandbox.
 *
 * In scope:
 * - output redirections to a file;
 * - command words in `MUTATING_COMMANDS`, also behind the wrappers in `WRAPPERS`;
 * - git subcommands per `GIT_ALWAYS_MUTATING`, `GIT_ALLOW_SUB`, and `GIT_RULES`;
 * - in-place flags (`sed -i`/`-I`, `perl -i`, `awk -i inplace`);
 * - `find -delete` / `-exec` and `fd -x`;
 * - dynamic command words from `$(...)`, backticks, or brace expansion;
 * - command text written literally in the command and run by `bash -c`, `eval`, `trap`, `ssh`,
 *   `watch`, `parallel`, `env -S`, `flock -c`, a heredoc or here-string fed to a shell, or
 *   `find -exec` / `fd -x` (scanned as written);
 * - piping directly into a shell with no `-c` and no script operand;
 * - fail-closed refusal on syntax the scanner cannot parse with confidence.
 *
 * Out of scope:
 * - anything a tool does through its own options, config, or mini-language (sed/awk scripts,
 *   `git -c`, `git fetch` refspecs, `ssh -o`, `--output`, `curl -o`, `sort -o`, `tar`, `make`,
 *   package managers, `docker`, `kubectl`, editors);
 * - input the guard cannot see (script files, stdin into groups/compounds, `<` file or
 *   process-substitution stdin into a shell, plain `$VAR` command words);
 * - interpreters (`python3 -c`, `node -e`, `ruby -e`).
 *
 * A new finding is in scope only if it is one of these categories, or it is a command word
 * or wrapper missing from a list.
 *
 * Scratch folder: with a `scratch` root (mutatingReason's option; the session's DECKHAND_SCRATCH),
 * output redirections and `SCRATCH_COMMANDS` run directly (not through xargs, parallel, find -exec
 * or fd -x, which add operands) are allowed when every target is under that folder: written as
 * `$DECKHAND_SCRATCH/...`, `${DECKHAND_SCRATCH}/...` or the literal path, with no `..` segment, no
 * glob, no `{ }`, no `$'...'` quoting, and no symlink leading out of the folder (the nearest
 * existing ancestor, and the target itself when it exists, are resolved with realpath); `rm` of the
 * folder itself is refused; `cp` copies plain files only, and `mv` is not allowed. Only in the command's own shell: never inside text a nested shell
 * runs (`bash -c`, `eval`, `ssh`, `watch`, `flock -c`, a heredoc fed to a shell, ...), whose
 * environment (or machine) may differ. And not at all when the command names DECKHAND_SCRATCH
 * other than as `$DECKHAND_SCRATCH` / `${DECKHAND_SCRATCH}` (an assignment, `export`, `unset`,
 * `read`, `for`, `declare`, `env -u`, `${DECKHAND_SCRATCH:=...}`) or mentions IFS: such a command
 * could change what the variable expands to. Obfuscated changes (a name built at run time) are out
 * of scope, like interpreters.
 *
 * The folder may also be reached through a variable (`S="$DECKHAND_SCRATCH/x"; ... > "$S/y"`) or a
 * `cd` (`cd "$DECKHAND_SCRATCH" && ... > y`). A command those rules refuse is scanned once more,
 * following both (Track). That scan fails closed: it only adds to what the first one allows, and it
 * gives up on the whole command (`lost`, so the first scan's answer stands) at anything it does not
 * model exactly, whether or not it matters there: text run in this shell (`eval`, `.`, `trap`),
 * functions, `enable`, `exec`, `pushd`, `env -C`, `cd` in a loop or pipeline, a `cd` or assignment
 * with a redirection that can fail or after `||`, expansions whose error makes bash drop the rest of the line,
 * nested or unmatched compound commands, and every keyword it does not know.
 */

import { lstatSync, realpathSync } from "node:fs";
import path from "node:path";

const MAX_SCAN_DEPTH = 32;
const MAX_BACKTRACKS = 64;
const MAX_WRAPPERS = 64;
const MUTATING_COMMANDS = new Set([
	"sudo", "doas", "rm", "mv", "cp", "scp", "chmod", "chown", "touch", "mkdir", "rmdir", "ln", "truncate", "install", "trash",
]);
const SAFE_OUTPUT_TARGETS = new Set(["/dev/null", "/dev/stdout", "/dev/stderr"]);
// Commands allowed on scratch targets only, with the short flags each may take (any other option refuses).
// No `mv` and no recursive or link-keeping `cp` (-r -R -a -P): the symlink check runs once, at scan
// time, so either could carry a symlink under a path checked earlier in the same command.
const SCRATCH_COMMANDS: Record<string, string> = { mkdir: "pv", rm: "rRfdv", cp: "fpLnv", touch: "acm", tee: "a" };

interface Word {
	text: string;
	/** The word as written (quotes and expansions kept); only words readWord made have it. */
	raw?: string;
	hasExpansion: boolean;
	hasCmdSubst: boolean;
	hasUnquotedBrace: boolean;
	isProcSub: boolean;
	quoted: boolean;
	isAssignment: boolean;
}
interface PendingHeredoc { delim: string; stripTabs: boolean; quoted: boolean; execAsShell?: boolean; }
interface StdinInfo { piped: boolean; hereStrings: Word[]; heredocs: PendingHeredoc[]; }
class Refuse {
	reason: string;
	constructor(reason: string) { this.reason = reason; }
}

const EMPTY_STDIN: StdinInfo = { piped: false, hereStrings: [], heredocs: [] };
const baseName = (s: string) => s.slice(s.lastIndexOf("/") + 1);
// The scratch root for the scan in progress (mutatingReason sets it; scans are synchronous).
let scratch: { given: string; real: string } | undefined;
/** Runs `fn` with no scratch exemption: for text another shell runs (see the header). */
function withoutScratch<T>(fn: () => T): T {
	const saved = scratch;
	scratch = undefined;
	try { return fn(); } finally { scratch = saved; }
}
const scanNested = (text: string, depth: number) => withoutScratch(() => inSubshell(() => scanShell(text, depth + 1)));

/** What the tracking scan knows at one point: variables naming scratch paths, and the folder when it is one. */
interface Known { vars: Record<string, string>; cwd?: string }
/** How the tracking scan follows variables and `cd` (see the header). `Known` values are replaced, never changed. */
interface Track {
	/** Now, within the current `&&` / `||` list. */
	now: Known;
	/** Whichever commands of that list ran. */
	sure: Known;
	/** Before that list: what holds after one that ran in the background. */
	before: Known;
	/** No `&&` or `||` yet in the list: its command surely runs. */
	first: boolean;
	/** A `||` was in the list: what follows it may be skipped, also with an `&&` after it (`true || S=x && ...`). */
	either: boolean;
	/** The open compound command (at most one: a second is `lost`). A `;` inside it does not end the list around it. */
	open?: "for" | "do" | "if" | "{";
}
const NOTHING: Known = { vars: {} };
const newTrack = (known: Known): Track => ({ now: known, sure: known, before: known, first: true, either: false });
let tracking = false; // the second scan (mutatingReason)
let track = newTrack(NOTHING);
let whole = ""; // the command as given: where a followed variable's name may appear only once
/** The tracking scan met something it does not model: it refuses, and the first scan's answer stands. */
const lost = (): void => { if (tracking && scratch) throw new Refuse("not followed"); };
/** Runs `fn` for text a subshell runs: it starts with what is known here, and changes nothing here. */
function inSubshell<T>(fn: () => T): T {
	const saved = track;
	track = newTrack(saved.now);
	try {
		const out = fn();
		if (track.open) lost();
		return out;
	} finally { track = saved; }
}
/** The current `&&` / `||` list ended with `;`, a newline or (`background`) `&`. */
function endList(background = false): void {
	if (track.open) return;
	track = newTrack(background ? track.before : track.sure);
}
const KEYWORDS = new Set(["if", "then", "elif", "else", "fi", "for", "do", "done", "{", "}", "while", "until", "case", "select", "function", "time", "!"]);
/** An unquoted keyword where a command starts. One compound at a time, each closed by its own word. */
function followKeyword(word: string): void {
	if (!tracking || !KEYWORDS.has(word)) return;
	const open = track.open;
	if (!open && (word === "if" || word === "for" || word === "{")) track.open = word;
	else if (open === "for" && word === "do") track.open = "do";
	else if ((open === "do" && word === "done") || (open === "if" && word === "fi") || (open === "{" && word === "}")) track.open = undefined;
	else if (!(open === "if" && (word === "then" || word === "elif" || word === "else"))) lost();
}
// Variables an assignment does not simply set (computed, read-only: bash drops the rest of the line, or
// read by the shell itself), and TMPDIR.
const SPECIAL_VAR = /^(?:_|BASH\w*|COMP\w*|DIRSTACK|EPOCH\w*|EUID|FUNCNAME|GROUPS|HISTCMD|LINENO|MAPFILE|OLDPWD|OPT\w*|PIPESTATUS|PPID|PWD|RANDOM|READLINE\w*|REPLY|SECONDS|SHELLOPTS|SRANDOM|TMPDIR|UID|ZSH\w*|argv|cdpath|fpath|path|pipestatus|status)$/;
// Builtins that run text or a file in this shell, change what a command word means, or set
// variables or the folder in ways the scan does not follow.
const NOT_FOLLOWED = new Set([
	".", "source", "eval", "trap", "enable", "alias", "unalias", "exec", "shopt", "pushd", "popd", "chdir",
	"read", "mapfile", "readarray", "getopts", "declare", "typeset", "local", "readonly", "let", "unset",
]);
// Text whose expansion can fail so that bash drops the rest of the line (arithmetic, any `${` but the
// plain forms) or that runs in this shell (bash 5.3 `${ cmd; }`), and a CR, which is no blank to bash.
const PLAIN_BRACES = /\$\{#?[A-Za-z_]\w*(?:(?::?[-+]|##?|%%?|\/)[^{}$`]*)?\}/g;
const canFollow = (cmd: string) => !/\(\(|\$\[|\r/.test(cmd) && !cmd.replace(PLAIN_BRACES, "").includes("${");

/** A command's effect on what is known. `piped`: it is in a pipeline; `redirected`: with a redirection that may fail. */
function follow(words: Word[], piped: boolean, redirected: boolean): void {
	if (!tracking || !scratch) return;
	const k = words.findIndex((w) => !w.isAssignment);
	for (const w of k < 0 ? words : words.slice(0, k)) {
		const name = /^[A-Za-z_]\w*(?=\+?=)/.exec(w.text)?.[0]; // none: a subscript, which is arithmetic
		if (!name || SPECIAL_VAR.test(name)) lost();
	}
	if (k < 0) {
		if (redirected) lost();
		const m = /^([A-Za-z_]\w*)=([^]*)$/.exec(words[0].raw ?? "");
		if (!m || m[1] === "PATH" || words.length > 1 || piped || track.open) return;
		const uses = new RegExp(`\\$${m[1]}(?![A-Za-z0-9_])|\\$\\{${m[1]}\\}`, "g");
		if (whole.replace(uses, " ").match(new RegExp(`(?<![A-Za-z0-9_])${m[1]}(?![A-Za-z0-9_])`, "g"))?.length !== 1) return;
		const value = inScratch({ ...words[0], raw: m[2], text: words[0].text.slice(m[1].length + 1) }, false);
		if (value === undefined) return;
		if (track.either) lost();
		track.now = { ...track.now, vars: { ...track.now.vars, [m[1]]: value } };
		if (track.first) track.sure = { ...track.sure, vars: { ...track.sure.vars, [m[1]]: value } };
		return;
	}
	const cmd = words[k].text, args = words.slice(k + 1);
	// a command word made by an expansion or a glob may be any builtin, unless it is one quoted path
	if (words[k].hasExpansion ? !/^"[^"]*\/[^"]*"$/.test(words[k].raw ?? "") : cmd !== "[" && /[*?[]/.test(cmd)) lost();
	if (NOT_FOLLOWED.has(cmd)) lost();
	if (Object.hasOwn(WRAPPERS, baseName(cmd))) {
		if (args.some((w) => w.text === "cd" || NOT_FOLLOWED.has(w.text))) lost();
		if ((cmd === "builtin" || cmd === "command") && args.some((w) => w.hasExpansion)) lost();
		if (baseName(cmd) === "env" && args.some((w) => w.text.startsWith("-"))) lost(); // -C, -S
	}
	if (cmd === "printf" && args[0]?.text.startsWith("-")) lost();
	if (cmd === "set" && !args.every((w) => /^(?:[-+][euxo]+|pipefail)$/.test(w.text))) lost();
	if (cmd === "export" && !args.every((w) => /^[A-Za-z_]\w*(?:=|$)/.test(w.raw ?? "") && !SPECIAL_VAR.test(w.text.split("=")[0]))) lost();
	if (cmd === "for" && track.open === "for" && SPECIAL_VAR.test(args[0]?.text ?? "")) lost();
	if (cmd !== "cd") return;
	if (k > 0 || args.length !== 1 || args[0].text.startsWith("-") || piped || redirected || track.open || track.either) lost();
	const to = inScratch(args[0], false);
	const exists = to !== undefined && (to === scratch.given || to === scratch.real); // any other folder: cd may fail
	track.now = { ...track.now, cwd: to };
	track.sure = { ...track.sure, cwd: exists && track.first ? to : undefined };
}

// "$NAME/any text", or $NAME (bare or in quotes) then plain path characters; also ${NAME}.
const VAR_PATH = /^(?:"\$(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\})(\/[^"$`\\{}]*)?"|("?)\$(?:([A-Za-z_]\w*)|\{([A-Za-z_]\w*)\})\4(\/[A-Za-z0-9._@%+=:,\/-]*)?)$/;
const under = (p: string, root: string) => p === root || p.startsWith(root.endsWith("/") ? root : `${root}/`);
const trimSlash = (p: string) => (p.length > 1 && p.endsWith("/") ? p.slice(0, -1) : p);

/** The path `w` names (`relative`: also from a followed `cd`) when it is under the scratch folder and cannot lead out of it; else undefined. */
function inScratch(w: Word, relative = true): string | undefined {
	if (!scratch || w.isProcSub || w.hasCmdSubst || w.hasUnquotedBrace) return undefined;
	const raw = w.raw ?? w.text;
	if (raw.includes("$'")) return undefined; // ANSI-C escapes (\x2e) the checks below would not see
	let p: string;
	if (w.hasExpansion) {
		const m = VAR_PATH.exec(raw);
		if (!m) return undefined;
		const name = m[1] ?? m[2] ?? m[5] ?? m[6];
		const value = name === "DECKHAND_SCRATCH" ? scratch.given : Object.hasOwn(track.now.vars, name) ? track.now.vars[name] : undefined;
		if (value === undefined) return undefined;
		// unquoted, the value would be split or globbed if it had such characters
		if (m[4] === "" && /[\s*?[]/.test(value)) return undefined;
		p = value + (m[3] ?? m[7] ?? "");
	} else {
		if (/[{}]/.test(raw)) return undefined;
		p = w.text;
		if (relative && track.now.cwd !== undefined && p !== "" && !p.startsWith("/") && !raw.startsWith("~")) p = `${track.now.cwd}/${p}`;
	}
	// a glob after whichever root the path starts with (the root itself may hold such characters)
	const root = under(p, scratch.given) ? scratch.given : under(p, scratch.real) ? scratch.real : undefined;
	if (!root || !path.isAbsolute(p) || /[*?[{}]/.test(p.slice(root.length)) || p.split("/").includes("..")) return undefined;
	p = trimSlash(path.normalize(p));
	if (!under(p, scratch.given) && !under(p, scratch.real)) return undefined;
	try {
		let probe = p;
		for (;;) {
			try { lstatSync(probe); break; } catch (e) { if ((e as NodeJS.ErrnoException).code !== "ENOENT") return undefined; }
			const up = path.dirname(probe);
			if (up === probe) return undefined;
			probe = up;
		}
		return under(realpathSync(probe), scratch.real) ? p : undefined;
	} catch {
		return undefined;
	}
}

/** Whether `cmd args` (a SCRATCH_COMMANDS entry) touches only scratch paths, with allowed flags only. `relative`: as inScratch's. */
function scratchCommandOk(cmd: string, args: Word[], relative: boolean): boolean {
	const flags = SCRATCH_COMMANDS[cmd];
	let operands = 0, opts = true;
	for (const w of args) {
		if (opts && w.text === "--") { opts = false; continue; }
		if (opts && w.text.startsWith("-") && w.text.length > 1 && !w.hasExpansion) {
			if (w.text.startsWith("--") || ![...w.text.slice(1)].every((c) => flags.includes(c))) return false;
			continue;
		}
		const p = inScratch(w, relative);
		if (!p) return false;
		// removing the folder itself would leave the session without one
		if (cmd === "rm" && (p === scratch!.given || p === scratch!.real)) return false;
		operands++;
	}
	return operands > 0;
}

// ---- Single shared option tokenizer ----

// val: attached rest of group else next arg; nextVal: always next arg and keeps reading group (bash -oc pipefail);
// optVal: attached rest only (perl -i.bak); digits: optional attached digits then continues group (perl -0777pi, -lpi).
interface OptSpec {
	val?: string;
	nextVal?: string;
	optVal?: string;
	digits?: string;
	longVal?: string[];
	interleave?: boolean;
	plus?: boolean;
	loneDashFlag?: boolean;
}
interface ParsedOpts {
	flags: Set<string>;
	operands: Word[];
	sawDoubleDash: boolean;
	has(name: string): boolean;
	value(name: string): Word | undefined;
	allValues(name: string): Word[];
}

function parseOpts(args: Word[], spec: OptSpec, start = 0): ParsedOpts {
	const flags = new Set<string>(), values = new Map<string, Word[]>();
	let operands: Word[] = [], sawDoubleDash = false;
	const longVal = spec.longVal ? new Set(spec.longVal) : undefined;
	const addVal = (k: string, w: Word) => { const list = values.get(k); list ? list.push(w) : values.set(k, [w]); };
	const appendRest = (from: number) => {
		if (operands.length === 0) operands = args.slice(from);
		else for (let k = from; k < args.length; k++) operands.push(args[k]);
	};

	for (let i = start; i < args.length; i++) {
		const w = args[i], a = w.text;
		if (a === "--") { sawDoubleDash = true; appendRest(i + 1); break; }
		if (a === "-") {
			if (spec.loneDashFlag) { flags.add("-"); continue; }
			if (!spec.interleave) { appendRest(i); break; }
			operands.push(w); continue;
		}
		const isPlus = spec.plus && a.startsWith("+") && a.length > 1;
		if (!a.startsWith("-") && !isPlus) {
			if (!spec.interleave) { appendRest(i); break; }
			operands.push(w); continue;
		}
		if (a.startsWith("--")) {
			const eq = a.indexOf("="), name = eq >= 0 ? a.slice(0, eq) : a;
			flags.add(name);
			if (eq >= 0) addVal(name, { ...w, text: a.slice(eq + 1) });
			else if (longVal?.has(name) && i + 1 < args.length) addVal(name, args[++i]);
			continue;
		}
		const pfx = isPlus ? "+" : "-";
		for (let j = 1; j < a.length; j++) {
			const c = a[j], flag = pfx + c;
			flags.add(flag);
			if (spec.val?.includes(c)) {
				if (j < a.length - 1) addVal(flag, { ...w, text: a.slice(j + 1) });
				else if (i + 1 < args.length) addVal(flag, args[++i]);
				break;
			}
			if (spec.nextVal?.includes(c)) {
				if (i + 1 < args.length) addVal(flag, args[++i]);
				continue;
			}
			if (spec.optVal?.includes(c)) {
				if (j < a.length - 1) addVal(flag, { ...w, text: a.slice(j + 1) });
				break;
			}
			if (spec.digits?.includes(c)) {
				if (c === "0" && (a[j + 1] === "x" || a[j + 1] === "X")) { j++; while (j + 1 < a.length && /[0-9a-fA-F]/.test(a[j + 1])) j++; }
				else while (j + 1 < a.length && a[j + 1] >= "0" && a[j + 1] <= "7") j++;
			}
		}
	}
	return {
		flags, operands, sawDoubleDash,
		has: (n) => flags.has(n),
		value: (n) => { const v = values.get(n); return v?.[v.length - 1]; },
		allValues: (n) => values.get(n) ?? [],
	};
}

// ---- Wrapper table ----

interface WrapperEntry {
	opts?: OptSpec;
	skipPositional?: number;
	hook?: (p: ParsedOpts, depth: number) => string | { next: Word[] } | undefined;
}
const XARGS_OPTS: OptSpec = { val: "adEIJLnPRSs", longVal: ["--arg-file", "--delimiter", "--eof", "--replace", "--max-lines", "--max-args", "--max-procs", "--max-chars", "--process-slot-var"] };
const TIMEOUT_OPTS: OptSpec = { val: "ks", longVal: ["--kill-after", "--signal"] };

const WRAPPERS: Record<string, WrapperEntry> = {
	builtin: {}, nohup: {}, setsid: {}, noglob: {}, nocorrect: {}, busybox: {}, toybox: {}, unbuffer: {},
	time: {
		opts: { val: "fo", longVal: ["--format", "--output"] },
		hook: (p) => {
			for (const out of [...p.allValues("-o"), ...p.allValues("--output")]) {
				if (out.hasExpansion || !SAFE_OUTPUT_TARGETS.has(out.text)) return `time writes "${out.text}"`;
			}
			return { next: p.operands };
		},
	},
	arch: { opts: { val: "de" } },
	caffeinate: { opts: { val: "tw" } },
	nice: { opts: { val: "n", longVal: ["--adjustment"] } },
	stdbuf: { opts: { val: "ioe", longVal: ["--input", "--output", "--error"] } },
	exec: { opts: { val: "a" } },
	timeout: { opts: TIMEOUT_OPTS, skipPositional: 1 },
	gtimeout: { opts: TIMEOUT_OPTS, skipPositional: 1 },
	xargs: { opts: XARGS_OPTS },
	gxargs: { opts: XARGS_OPTS },
	ionice: { opts: { val: "cnpPu", longVal: ["--class", "--classdata"] } },
	chrt: { skipPositional: 1 },
	taskset: { skipPositional: 1 },
	command: { hook: (p) => (p.has("-v") || p.has("-V") ? undefined : { next: p.operands }) },
	env: {
		opts: { val: "uCPSa", longVal: ["--unset", "--chdir", "--split-string", "--argv0"], loneDashFlag: true },
		hook: (p, d) => {
			for (const v of [...p.allValues("-S"), ...p.allValues("--split-string")]) { const bad = scanNested(`env ${v.text}`, d); if (bad) return bad; } // its text may start with env's own options
			let k = 0;
			while (k < p.operands.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(p.operands[k].text)) k++;
			return { next: k === 0 ? p.operands : p.operands.slice(k) };
		},
	},
	flock: {
		opts: { val: "wEc", longVal: ["--wait", "--timeout", "--conflict-exit-code", "--command"] },
		hook: (p, d) => {
			const c = p.value("-c") ?? p.value("--command");
			if (c) return scanNested(c.text, d);
			const rest = p.operands.slice(1);
			if (rest[0]?.text === "-c" || rest[0]?.text === "--command") return rest[1] ? scanNested(rest[1].text, d) : "flock -c missing command";
			if (rest[0]?.text.startsWith("--command=")) return scanNested(rest[0].text.slice(10), d);
			return { next: rest };
		},
	},
	watch: {
		opts: { val: "n", longVal: ["--interval"] },
		hook: (p, d) => p.operands.length === 0 ? undefined : p.has("-x") || p.has("--exec") ? { next: p.operands } : scanNested(p.operands.map((w) => w.text).join(" "), d),
	},
	parallel: {
		opts: { val: "jSaCdEILnNP", longVal: ["--jobs", "--sshlogin", "--sshloginfile", "--arg-file", "--delim", "--eof", "--max-lines", "--max-args", "--max-procs", "--results", "--joblog", "--workdir", "--wd", "--tagstring", "--timeout", "--colsep", "--block"] },
		hook: (p, d) => {
			const cut = p.operands.findIndex((w) => /^:::[+:]?$/.test(w.text) || w.text === "::::" || w.text === "::::+");
			const sub = cut >= 0 ? p.operands.slice(0, cut) : p.operands;
			if (sub.length === 0) return undefined;
			return sub.length === 1 && /[\s|&;<>]/.test(sub[0].text) ? scanNested(sub[0].text, d) : { next: sub };
		},
	},
};

// ---- Git rules ----

const GIT_GLOBAL_OPTS: OptSpec = { val: "Cc", longVal: ["--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"] };
const GIT_ALWAYS_MUTATING = new Set([
	"commit", "push", "pull", "merge", "rebase", "reset", "checkout", "checkout-index", "switch", "restore",
	"am", "cherry-pick", "revert", "gc", "prune", "add", "stage", "rm", "mv", "init", "clone",
	"update-ref", "update-index", "write-tree", "commit-tree", "read-tree", "filter-branch", "pack-refs", "repack", "maintenance", "subtree",
]);
const GIT_ALLOW_SUB: Record<string, { allow: Set<string>; bareOk?: boolean; bareReason?: string; noLeadingOpts?: boolean; opts?: OptSpec }> = {
	stash: { allow: new Set(["list", "show"]), bareReason: "git stash (push)", noLeadingOpts: true },
	worktree: { allow: new Set(["list"]) },
	submodule: { allow: new Set(["status", "summary"]), bareOk: true },
	bisect: { allow: new Set(["log", "view", "visualize"]) },
	notes: { allow: new Set(["list", "show", "get-ref"]), bareOk: true, opts: { longVal: ["--ref"] } },
	"sparse-checkout": { allow: new Set(["list"]) },
	rerere: { allow: new Set(["status", "diff"]) },
	lfs: { allow: new Set(["ls-files", "status", "env"]) },
};
const GIT_MUTATING_REMOTE = new Set(["add", "remove", "rm", "rename", "set-url", "prune", "update", "set-head", "set-branches"]);

function checkGitListOrCreate(sub: string, args: Word[], spec: OptSpec, mut: string[], list: string[]): string | undefined {
	const p = parseOpts(args, spec);
	for (const f of mut) if (p.has(f)) return `git ${sub} ${f}`;
	return list.some((f) => p.has(f)) || p.operands.length === 0 ? undefined : `git ${sub} creates ref`;
}

const GIT_RULES: Record<string, (args: Word[]) => string | undefined> = {
	clean: (a) => { const p = parseOpts(a, { val: "e", longVal: ["--exclude"], interleave: true }); return p.has("-n") || p.has("--dry-run") ? undefined : "git clean"; },
	replace: (a) => {
		if (a.length === 0) return undefined;
		const p = parseOpts(a, { interleave: true });
		const bad = ["-d", "--delete", "-f", "--force", "--edit", "-g", "--graft", "--convert-graft-file"].some((f) => p.has(f));
		return !bad && (p.has("-l") || p.has("--list")) ? undefined : "git replace";
	},
	apply: (a) => {
		const p = parseOpts(a, { interleave: true });
		if (p.has("--apply")) return "git apply --apply";
		return p.has("--check") || p.has("--stat") || p.has("--numstat") || p.has("--summary") ? undefined : "git apply";
	},
	tag: (a) => checkGitListOrCreate("tag", a,
		{ val: "umF", digits: "n", interleave: true, longVal: ["--sort", "--format", "--contains", "--no-contains", "--points-at", "--merged", "--no-merged", "--cleanup", "--trailer", "--local-user", "--message", "--file"] },
		["-d", "--delete", "-a", "--annotate", "-s", "--sign", "-u", "--local-user", "-f", "--force", "-m", "--message", "-F", "--file", "-e", "--edit", "--create-reflog"],
		["-l", "--list", "-n", "--contains", "--no-contains", "--points-at", "--merged", "--no-merged", "-v", "--verify"]),
	branch: (a) => checkGitListOrCreate("branch", a,
		{ val: "u", interleave: true, longVal: ["--sort", "--format", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at", "--set-upstream-to"] },
		["-d", "-D", "--delete", "-m", "-M", "--move", "-c", "-C", "--copy", "-f", "--force", "-u", "--set-upstream-to", "--unset-upstream", "--edit-description", "-t", "--track", "--no-track", "--create-reflog"],
		["-a", "--all", "-r", "--remotes", "-l", "--list", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"]),
	config: (a) => {
		const first = a[0]?.text;
		if (first === "get" || first === "list") return undefined;
		if (first === "set" || first === "unset" || first === "edit" || first === "remove-section" || first === "rename-section") return `git config ${first}`;
		const p = parseOpts(a, { val: "f", longVal: ["--file", "--blob", "--default", "--type", "--expiry-date"], interleave: true });
		for (const f of ["--unset", "--unset-all", "--add", "--replace-all", "--remove-section", "--rename-section", "-e", "--edit"]) if (p.has(f)) return `git config ${f}`;
		const hasRead = p.has("-l") || p.has("--list") || p.has("--get") || [...p.flags].some((f) => f.startsWith("--get-"));
		return hasRead || p.operands.length <= 1 ? undefined : "git config writes value";
	},
	reflog: (a) => (a[0]?.text === "expire" || a[0]?.text === "delete" ? `git reflog ${a[0].text}` : undefined),
	remote: (a) => { const s = parseOpts(a, {}).operands[0]?.text; return s && GIT_MUTATING_REMOTE.has(s) ? `git remote ${s}` : undefined; },
	"merge-file": (a) => { const p = parseOpts(a, { interleave: true }); return p.has("-p") || p.has("--stdout") ? undefined : "git merge-file"; },
	"symbolic-ref": (a) => { const p = parseOpts(a, { val: "m", interleave: true }); return p.has("-d") || p.has("--delete") ? "git symbolic-ref -d" : p.operands.length >= 2 ? "git symbolic-ref writes ref" : undefined; },
	"hash-object": (a) => (parseOpts(a, { val: "t", longVal: ["--path"], interleave: true }).has("-w") ? "git hash-object -w" : undefined),
	"format-patch": (a) => (parseOpts(a, { val: "o", longVal: ["--output-directory"], interleave: true }).has("--stdout") ? undefined : "git format-patch writes files"),
	bundle: (a) => (parseOpts(a, {}).operands[0]?.text === "create" ? "git bundle create" : undefined),
};

function checkGit(words: Word[]): string | undefined {
	const top = parseOpts(words, GIT_GLOBAL_OPTS);
	if (top.operands.length === 0) return undefined;
	const sub = top.operands[0].text, subArgs = top.operands.slice(1);
	if (subArgs[0]?.text === "-h" || subArgs[0]?.text === "--help") return undefined;
	if (GIT_ALWAYS_MUTATING.has(sub)) return `git ${sub}`;
	if (Object.hasOwn(GIT_ALLOW_SUB, sub)) {
		const spec = GIT_ALLOW_SUB[sub], p = parseOpts(subArgs, spec.opts ?? {});
		const first = p.operands[0]?.text;
		if (p.sawDoubleDash || (spec.noLeadingOpts && p.flags.size > 0)) return spec.bareReason ?? `git ${sub}`;
		return first === undefined ? (spec.bareOk ? undefined : spec.bareReason ?? `git ${sub}`) : spec.allow.has(first) ? undefined : `git ${sub} ${first}`;
	}
	return Object.hasOwn(GIT_RULES, sub) ? GIT_RULES[sub](subArgs) : undefined;
}

// ---- Tool checkers ----

const SED_OPTS: OptSpec = { val: "efl", optVal: "iI", longVal: ["--expression", "--file", "--line-length"], interleave: true };
const PERL_OPTS: OptSpec = { val: "eEI", optVal: "iMmdCFVx", digits: "0l" };
const AWK_OPTS: OptSpec = { val: "iFfeEvlW", longVal: ["--include", "--field-separator", "--file", "--source", "--exec", "--assign", "--load", "--lint"] };
const RSYNC_OPTS: OptSpec = {
	val: "eBfTM", interleave: true,
	longVal: ["--rsh", "--exclude", "--include", "--filter", "--files-from", "--exclude-from", "--include-from", "--compare-dest", "--copy-dest", "--link-dest", "--backup-dir", "--suffix", "--bwlimit", "--chmod", "--chown", "--log-file", "--out-format", "--temp-dir", "--partial-dir", "--port", "--address", "--password-file", "--timeout", "--contimeout", "--max-size", "--min-size", "--modify-window", "--block-size", "--checksum-choice", "--compress-level", "--iconv", "--info", "--debug", "--usermap", "--groupmap", "--remote-option", "--rsync-path"],
};
const SSH_OPTS: OptSpec = { val: "BbcDEeFIiJLlmOopPQRSWw" };
const SHELL_OPTS: OptSpec = { nextVal: "oO", longVal: ["--rcfile", "--init-file"], plus: true };
const SHELL_NAMES = new Set(["bash", "sh", "zsh", "dash", "ksh", "fish"]);

const checkExecWords = (sub: Word[], label: string, depth: number) =>
	sub.length === 0 ? `${label} missing command` : depth + 1 > MAX_SCAN_DEPTH ? "could not parse: nesting too deep" : checkSimpleCommand(sub, depth + 1, EMPTY_STDIN, true);

const shellReadsStdin = (p: ParsedOpts) => !p.has("-c") && !p.has("--command") && (p.has("-s") || p.operands.length === 0 || p.operands[0].text === "-");

function scanShellStdin(stdin: StdinInfo, depth: number): string | undefined {
	for (const hs of stdin.hereStrings) { const bad = scanNested(hs.text, depth); if (bad) return bad; }
	for (const hd of stdin.heredocs) hd.execAsShell = true;
}

function isRemoteShellStdin(remoteCmd: string): boolean {
	const parts = remoteCmd.split(/\s+/);
	if (!SHELL_NAMES.has(baseName(parts[0]))) return false;
	const args: Word[] = parts.slice(1).map((text) => ({ text, hasExpansion: false, hasCmdSubst: false, hasUnquotedBrace: false, isProcSub: false, quoted: false, isAssignment: false }));
	return shellReadsStdin(parseOpts(args, SHELL_OPTS));
}

function makeShellChecker(name: string): ToolChecker {
	return (args, depth, stdin) => {
		const p = parseOpts(args, SHELL_OPTS), longCmd = p.value("--command");
		if (longCmd) return scanNested(longCmd.text, depth);
		if (p.has("-c") || p.has("--command")) return p.operands[0] ? scanNested(p.operands[0].text, depth) : `${name} -c missing command`;
		if (!shellReadsStdin(p)) return undefined;
		const bad = scanShellStdin(stdin, depth);
		if (bad) return bad;
		if (stdin.piped) return "pipes a script into a shell (cannot be inspected)";
	};
}

type ToolChecker = (args: Word[], depth: number, stdin: StdinInfo) => string | undefined;
const TOOL_CHECKERS: Record<string, ToolChecker> = {
	git: (a) => checkGit(a),
	sed: (a) => { const p = parseOpts(a, SED_OPTS); return p.has("-i") ? "sed -i" : p.has("-I") ? "sed -I" : p.has("--in-place") ? "sed --in-place" : undefined; },
	gsed: (a) => TOOL_CHECKERS.sed(a, 0, EMPTY_STDIN),
	perl: (a) => (parseOpts(a, PERL_OPTS).has("-i") ? "perl -i" : undefined),
	awk: (a) => {
		const p = parseOpts(a, AWK_OPTS);
		return [...p.allValues("-i"), ...p.allValues("--include")].some((w) => /^inplace(?:\.awk)?$/.test(w.text)) ? "awk -i inplace" : undefined;
	},
	gawk: (a) => TOOL_CHECKERS.awk(a, 0, EMPTY_STDIN),
	nawk: (a) => TOOL_CHECKERS.awk(a, 0, EMPTY_STDIN),
	mawk: (a) => TOOL_CHECKERS.awk(a, 0, EMPTY_STDIN),
	find: (a, d) => {
		for (let i = 0; i < a.length; i++) {
			const t = a[i].text;
			if (t === "-delete" || t === "-fls" || t === "-fprint" || t === "-fprint0" || t === "-fprintf") return `find ${t}`;
			if (t === "-exec" || t === "-execdir" || t === "-ok" || t === "-okdir") {
				const sub: Word[] = [];
				for (i++; i < a.length && a[i].text !== ";" && a[i].text !== "+"; i++) sub.push(a[i]);
				const bad = checkExecWords(sub, `find ${t}`, d);
				if (bad) return bad;
			}
		}
	},
	gfind: (a, d) => TOOL_CHECKERS.find(a, d, EMPTY_STDIN),
	fd: (a, d) => {
		for (let i = 0; i < a.length; i++) {
			const t = a[i].text;
			if (t === "--") break;
			const m = /^--exec(?:-batch)?(?:=(.*))?$/.exec(t);
			if (m || /^-[A-Za-z]*[xX]$/.test(t)) {
				const sub: Word[] = m?.[1] !== undefined ? [{ ...a[i], text: m[1] }] : [];
				for (i++; i < a.length && a[i].text !== ";"; i++) sub.push(a[i]);
				const bad = checkExecWords(sub, `fd ${t}`, d);
				if (bad) return bad;
			}
		}
	},
	fdfind: (a, d) => TOOL_CHECKERS.fd(a, d, EMPTY_STDIN),
	dd: (a) => { const out = a.find((w) => /^of=(?!\/dev\/null$)/.test(w.text)); return out ? `dd ${out.text}` : undefined; },
	rsync: (a) => { const p = parseOpts(a, RSYNC_OPTS); return p.has("-n") || p.has("--dry-run") ? undefined : "rsync"; },
	tee: (a) => {
		for (const w of parseOpts(a, {}).operands) {
			if (!w.isProcSub && (w.hasExpansion || !SAFE_OUTPUT_TARGETS.has(w.text))) return `tee writes "${w.text}"`;
		}
	},
	trap: (a, d) => {
		const p = parseOpts(a, {});
		if (p.has("-p") || p.has("-l")) return undefined;
		const act = p.operands[0];
		return !act || act.text === "" || act.text === "-" ? undefined : scanNested(act.text, d);
	},
	eval: (a, d) => { const r = a[0]?.text === "--" ? a.slice(1) : a; return r.length === 0 ? undefined : scanNested(r.map((w) => w.text).join(" "), d); },
	ssh: (a, d, stdin) => {
		const p1 = parseOpts(a, SSH_OPTS);
		if (p1.operands.length === 0) return undefined;
		const afterHost = p1.operands.slice(1);
		const remote = afterHost.length === 0 ? [] : p1.sawDoubleDash ? afterHost : parseOpts(afterHost, SSH_OPTS).operands;
		const remoteCmd = remote.map((w) => w.text).join(" ").trim();
		if (remoteCmd) { const bad = scanNested(remoteCmd, d); if (bad) return bad; }
		if (!remoteCmd || isRemoteShellStdin(remoteCmd)) return scanShellStdin(stdin, d);
	},
	bash: makeShellChecker("bash"), sh: makeShellChecker("sh"), zsh: makeShellChecker("zsh"),
	dash: makeShellChecker("dash"), ksh: makeShellChecker("ksh"), fish: makeShellChecker("fish"),
};

// appendsArgs: the command gets more operands than written (xargs, parallel, find -exec, fd -x).
function checkSimpleCommand(words: Word[], depth: number, stdin: StdinInfo, appendsArgs = false): string | undefined {
	let k = 0;
	while (k < words.length && words[k].isAssignment) k++;
	let cur = words, start = k, curStdin = stdin, steps = 0;
	while (start < cur.length) {
		const w = cur[start];
		if (w.hasCmdSubst) return "dynamic command word (command substitution)";
		if (w.hasUnquotedBrace) return "dynamic command word (brace expansion)";
		const cmd = baseName(w.text);
		if (Object.hasOwn(WRAPPERS, cmd)) {
			if (++steps > MAX_WRAPPERS) return "could not parse: too many wrappers";
			const spec = WRAPPERS[cmd], p = parseOpts(cur, spec.opts ?? {}, start + 1);
			if (cmd === "xargs" || cmd === "gxargs" || cmd === "parallel") { curStdin = EMPTY_STDIN; appendsArgs = true; }
			if (spec.hook) {
				const res = spec.hook(p, depth);
				if (typeof res === "string" || res === undefined) return res;
				cur = res.next; start = 0;
			} else {
				cur = p.operands; start = spec.skipPositional ?? 0;
			}
			continue;
		}
		if (!appendsArgs && Object.hasOwn(SCRATCH_COMMANDS, cmd) && scratchCommandOk(cmd, cur.slice(start + 1), steps === 0)) return undefined; // a wrapper may change the folder
		if (MUTATING_COMMANDS.has(cmd)) return cmd;
		return Object.hasOwn(TOOL_CHECKERS, cmd) ? TOOL_CHECKERS[cmd](cur.slice(start + 1), depth, curStdin) : undefined;
	}
}

// ---- Lexical scanner & recursive-descent list parser ----

const LEADING_KEYWORDS = new Set(["!", "if", "then", "elif", "else", "do", "while", "until"]);
const isVarStart = (ch: string) => /[A-Za-z_@*#?$!0-9-]/.test(ch);
const isWordBreak = (ch: string) => " \t\r\n|&;<>()".includes(ch);
const fail = (reason: string): never => { throw new Refuse(reason); };

function scanShell(src: string, depth = 0, mode: "command" | "heredoc" = "command"): string | undefined {
	try { scanShellInner(src, depth, mode); return undefined; }
	catch (e) { return e instanceof Refuse ? e.reason : "could not parse"; }
}

function scanShellInner(src: string, depth: number, mode: "command" | "heredoc"): void {
	const checkDepth = (d: number) => { if (d > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep"); };
	checkDepth(depth);
	let i = 0, backtracks = 0;

	const skipHoriz = () => {
		while (i < src.length) {
			if (src[i] === " " || src[i] === "\t" || src[i] === "\r") { i++; continue; }
			if (src[i] === "\\") { if (i + 1 >= src.length) fail("could not parse: trailing backslash"); if (src[i + 1] === "\n") { i += 2; continue; } }
			break;
		}
	};

	const consumeAnsiCQuote = (): string => {
		i += 2;
		let out = "";
		while (i < src.length) {
			if (src[i] === "'") { i++; return out; }
			if (src[i] === "\\") {
				if (i + 1 >= src.length) fail("could not parse: unterminated $' quote");
				const n = src[i + 1];
				out += n === "n" ? "\n" : n === "t" ? "\t" : n === "r" ? "\r" : n;
				i += 2; continue;
			}
			out += src[i++];
		}
		fail("could not parse: unterminated $' quote");
	};

	const consumeBacktick = (inDouble: boolean, d: number) => {
		checkDepth(d + 1);
		i++;
		let body = "";
		while (i < src.length) {
			if (src[i] === "`") { i++; inSubshell(() => scanShellInner(body, d + 1, "command")); return; }
			if (src[i] === "\\") {
				if (i + 1 >= src.length) fail("could not parse: unterminated backtick");
				const n = src[i + 1];
				body += n === "$" || n === "`" || n === "\\" || (inDouble && n === '"') ? n : "\\" + n;
				i += 2; continue;
			}
			body += src[i++];
		}
		fail("could not parse: unterminated backtick");
	};

	/** Single shared lexical helper for quotes, escapes, and expansions across all contexts. */
	const consumeAtom = (d: number, queue: PendingHeredoc[], quotes: "all" | "double-only" | "heredoc"): { matched: boolean; text?: string; quoted?: boolean; hasExpansion?: boolean; hasCmdSubst?: boolean } => {
		const ch = src[i];
		if (ch === "\\") {
			if (quotes === "heredoc") { i += "$`\\\n".includes(src[i + 1] ?? "") ? 2 : 1; return { matched: true }; }
			if (i + 1 >= src.length) fail("could not parse: trailing backslash");
			const n = src[i + 1]; i += 2;
			if (n === "\n") return { matched: true, text: "" };
			return quotes === "double-only" ? { matched: true, text: '"\\$`'.includes(n) ? n : "\\" + n } : { matched: true, text: n, quoted: true };
		}
		if (ch === "'" && quotes === "all") {
			const end = src.indexOf("'", ++i);
			if (end < 0) fail("could not parse: unterminated single quote");
			const text = src.slice(i, end); i = end + 1;
			return { matched: true, text, quoted: true };
		}
		if (ch === '"' && quotes !== "heredoc") return { matched: true, quoted: true, ...consumeDoubleQuote(d, queue) };
		if (ch === "$" && src[i + 1] === "'" && quotes !== "heredoc") return { matched: true, text: consumeAnsiCQuote(), quoted: true };
		if (ch === "$" && src[i + 1] === '"' && quotes === "all") { i++; return { matched: true, quoted: true, ...consumeDoubleQuote(d, queue) }; }
		if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") {
			const savedI = i, savedQ = queue.length;
			if (tryConsumeDoubleParen(3, d, queue)) return { matched: true, hasExpansion: true, hasCmdSubst: false };
			if (++backtracks > MAX_BACKTRACKS) fail("could not parse: ambiguous nested parentheses");
			i = savedI; queue.length = savedQ;
			checkDepth(d + 1); i += 2; inSubshell(() => parseList(")", d + 1, [], true));
			return { matched: true, hasExpansion: true, hasCmdSubst: true };
		}
		if (ch === "$" && src[i + 1] === "(") { checkDepth(d + 1); i += 2; inSubshell(() => parseList(")", d + 1, [], true)); return { matched: true, hasExpansion: true, hasCmdSubst: true }; }
		if (ch === "$" && src[i + 1] === "{") return { matched: true, hasExpansion: true, hasCmdSubst: consumeParamExpansion(d, queue, quotes !== "all") };
		if (ch === "`") { consumeBacktick(quotes === "double-only", d); return { matched: true, hasExpansion: true, hasCmdSubst: true }; }
		return { matched: false };
	};

	const consumeDoubleQuote = (d: number, queue: PendingHeredoc[]) => {
		i++;
		let text = "", hasExpansion = false, hasCmdSubst = false;
		while (i < src.length) {
			const ch = src[i];
			if (ch === '"') { i++; return { text, hasExpansion, hasCmdSubst }; }
			if (ch === "\\" || ch === "`" || (ch === "$" && (src[i + 1] === "(" || src[i + 1] === "{"))) {
				const a = consumeAtom(d, queue, "double-only");
				if (a.text) text += a.text;
				if (a.hasExpansion) hasExpansion = true;
				if (a.hasCmdSubst) hasCmdSubst = true;
				continue;
			}
			if (ch === "$") {
				if (i + 1 < src.length && isVarStart(src[i + 1])) { hasExpansion = true; text += "$" + src[i + 1]; i += 2; }
				else { text += "$"; i++; }
				continue;
			}
			const start = i;
			while (i < src.length && !'"\\$`'.includes(src[i])) i++;
			text += src.slice(start, i);
		}
		fail("could not parse: unterminated double quote");
	};

	const consumeParamExpansion = (d: number, queue: PendingHeredoc[], literalSingle: boolean): boolean => {
		checkDepth(d + 1); i += 2;
		let hasCmdSubst = false;
		while (i < src.length) {
			if (src[i] === "}") { i++; return hasCmdSubst; }
			const a = consumeAtom(d + 1, queue, literalSingle ? "double-only" : "all");
			if (a.matched) { if (a.hasCmdSubst) hasCmdSubst = true; continue; }
			i++;
		}
		fail("could not parse: unterminated ${...} expansion");
	};

	const tryConsumeDoubleParen = (advance: number, d: number, queue: PendingHeredoc[]): boolean => {
		checkDepth(d + 1); i += advance;
		let parens = 0;
		while (i < src.length) {
			if (parens === 0 && src[i] === ")") { if (src[i + 1] === ")") { i += 2; return true; } return false; }
			if (consumeAtom(d + 1, queue, "all").matched) continue;
			if (src[i] === "(") parens++; else if (src[i] === ")") parens--;
			i++;
		}
		fail("could not parse: unterminated arithmetic expression");
	};

	const consumeHeredocs = (queue: PendingHeredoc[], d: number) => {
		for (const hd of queue.splice(0)) {
			let body = "", closed = false;
			while (i < src.length) {
				const nl = src.indexOf("\n", i), raw = src.slice(i, nl < 0 ? src.length : nl);
				i = nl < 0 ? src.length : nl + 1;
				const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
				if ((hd.stripTabs ? line.replace(/^\t+/, "") : line) === hd.delim) { closed = true; break; }
				body += line + "\n";
			}
			if (!closed) fail(`could not parse: unterminated heredoc (${hd.delim})`);
			if (hd.execAsShell) withoutScratch(() => inSubshell(() => scanShellInner(body, d + 1, "command")));
			else if (!hd.quoted) inSubshell(() => {
				track = newTrack(NOTHING); // its $(...) ran with the command it belongs to, before what follows on that line
				scanShellInner(body, d + 1, "heredoc");
			});
		}
	};

	const readWord = (d: number, queue: PendingHeredoc[]): Word | undefined => {
		const from = i;
		let text = "", hasExpansion = false, hasCmdSubst = false, hasUnquotedBrace = false;
		let isProcSub = false, quoted = false, started = false, isAssignment = false, sawEq = false, eqPos = -1;
		const braceStack: boolean[] = [];
		while (i < src.length) {
			const ch = src[i];
			if ((ch === "<" || ch === ">") && src[i + 1] === "(") {
				checkDepth(d + 1); i += 2; inSubshell(() => parseList(")", d + 1, [], true));
				started = isProcSub = hasExpansion = true; text += "/dev/fd/procsub"; continue;
			}
			if (ch === "(" && isAssignment && i === eqPos + 1) {
				checkDepth(d + 1); i++;
				while (true) {
					skipHoriz();
					if (i >= src.length) fail("could not parse: unterminated array literal");
					if (src[i] === ")") { i++; break; }
					if (src[i] === "\n") { i++; continue; }
					if (src[i] === "#") { const nl = src.indexOf("\n", i); i = nl < 0 ? src.length : nl; continue; }
					if (!readWord(d + 1, queue)) fail("could not parse: unexpected token in array literal");
				}
				continue;
			}
			if (isWordBreak(ch)) break;
			started = true;
			const a = consumeAtom(d, queue, "all");
			if (a.matched) {
				if (a.text) text += a.text;
				if (a.quoted) quoted = true;
				if (a.hasExpansion) hasExpansion = true;
				if (a.hasCmdSubst) hasCmdSubst = true;
				continue;
			}
			if (ch === "$" && i + 1 < src.length && isVarStart(src[i + 1])) { hasExpansion = true; text += "$" + src[i + 1]; i += 2; continue; }
			if (ch === "{") braceStack.push(false);
			else if (braceStack.length > 0 && (ch === "," || (ch === "." && src[i + 1] === "."))) braceStack[braceStack.length - 1] = true;
			else if (ch === "}" && braceStack.length > 0 && braceStack.pop()) hasUnquotedBrace = true;
			if (ch === "=" && !sawEq && !quoted) { sawEq = true; if (/^[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?$/.test(text)) { isAssignment = true; eqPos = i; } }
			text += ch; i++;
		}
		return started ? { text, raw: src.slice(from, i), hasExpansion, hasCmdSubst, hasUnquotedBrace, isProcSub, quoted, isAssignment } : undefined;
	};

	const consumeDoubleBracket = (queue: PendingHeredoc[], d: number) => {
		let atTokenStart = true;
		while (i < src.length) {
			const before = i; skipHoriz();
			if (i > before) atTokenStart = true;
			if (i >= src.length) fail("could not parse: unterminated [[ ... ]]");
			if (src[i] === "\n") { i++; atTokenStart = true; if (queue.length > 0) consumeHeredocs(queue, d); continue; }
			if (atTokenStart && src[i] === "]" && src[i + 1] === "]" && (i + 2 >= src.length || isWordBreak(src[i + 2]))) { i += 2; return; }
			if (consumeAtom(d, queue, "all").matched) { atTokenStart = false; continue; }
			atTokenStart = false; i++;
		}
		fail("could not parse: unterminated [[ ... ]]");
	};

	const consumeCase = (queue: PendingHeredoc[], d: number) => {
		checkDepth(d + 1);
		const skipSep = () => {
			while (i < src.length) {
				skipHoriz();
				if (src[i] === "#") { const nl = src.indexOf("\n", i); i = nl < 0 ? src.length : nl; }
				else if (src[i] === "\n") { i++; if (queue.length > 0) consumeHeredocs(queue, d); }
				else break;
			}
		};
		skipHoriz();
		if (!readWord(d, queue)) fail("could not parse: missing case subject");
		skipSep();
		const inW = readWord(d, queue);
		if (!inW || inW.quoted || inW.text !== "in") fail("could not parse: expected 'in' in case");
		while (true) {
			skipSep();
			if (i >= src.length) fail("could not parse: unterminated case statement");
			if (src[i] === "(") i++;
			for (let first = true; ; first = false) {
				skipHoriz();
				const pat = readWord(d, queue);
				if (!pat) fail("could not parse: bad case pattern");
				if (first && !pat.quoted && pat.text === "esac") return;
				skipHoriz();
				if (src[i] === "|") { i++; continue; }
				if (src[i] === ")") { i++; break; }
				fail("could not parse: expected ')' in case pattern");
			}
			if (parseList("case-end", d + 1, queue, false)) return;
		}
	};

	const startsRedir = (): boolean => {
		if (src[i] === "&" && src[i + 1] === ">") return true;
		if ((src[i] === "<" || src[i] === ">") && src[i + 1] !== "(") return true;
		if (src[i] >= "0" && src[i] <= "9") { let k = i; while (k < src.length && src[k] >= "0" && src[k] <= "9") k++; return (src[k] === "<" || src[k] === ">") && src[k + 1] !== "("; }
		return src[i] === "{" && /^\{[A-Za-z_][A-Za-z0-9_]*\}[<>](?!\()/.test(src.slice(i, i + 64));
	};

	const parseRedir = (queue: PendingHeredoc[], d: number, stdin: StdinInfo) => {
		let op: string;
		if (src[i] === "&" && src[i + 1] === ">") { op = src[i + 2] === ">" ? "&>>" : "&>"; i += op.length; }
		else {
			if (src[i] === "{") { const m = /^\{[A-Za-z_][A-Za-z0-9_]*\}(?=[<>])/.exec(src.slice(i, i + 64)); if (m) i += m[0].length; }
			else while (i < src.length && src[i] >= "0" && src[i] <= "9") i++;
			const [c1, c2, c3] = [src[i], src[i + 1], src[i + 2]];
			op = c1 === "<" && c2 === "<" && c3 === "<" ? "<<<" : c1 === "<" && c2 === "<" && c3 === "-" ? "<<-"
				: c1 === "<" && (c2 === "<" || c2 === ">" || c2 === "&") ? c1 + c2 : c1 === ">" && (c2 === ">" || c2 === "|" || c2 === "&") ? c1 + c2 : c1;
			i += op.length;
		}
		skipHoriz();
		const target = readWord(d, queue);
		if (!target) fail(`could not parse: missing redirection target after ${op}`);
		if (op === "<<" || op === "<<-") { const hd: PendingHeredoc = { delim: target.text, stripTabs: op === "<<-", quoted: target.quoted }; queue.push(hd); stdin.heredocs.push(hd); return; }
		if (op === "<<<") { stdin.hereStrings.push(target); return; }
		if (op === "<" || op === "<&") return;
		if (op === ">&") { if ((!target.hasExpansion && (SAFE_OUTPUT_TARGETS.has(target.text) || /^(?:\d+-?|-)$/.test(target.text))) || inScratch(target)) return; fail(`redirects output to "${target.text}"`); }
		if (op === "<>") { if (target.hasExpansion || target.text !== "/dev/null") fail(`redirects read/write to "${target.text}"`); return; }
		if (!target.isProcSub && (target.hasExpansion || !SAFE_OUTPUT_TARGETS.has(target.text)) && !inScratch(target)) fail(`redirects output to "${target.text}"`);
	};

	const parseList = (stopAt: ")" | "case-end" | undefined, d: number, queue: PendingHeredoc[], drainAtClose: boolean): boolean => {
		let words: Word[] = [], stdin: StdinInfo = { piped: false, hereStrings: [], heredocs: [] };
		let redir = false, mayFail = false; // the command has a redirection; one other than to /dev/null
		const flush = (nextPiped = false) => {
			if (words.length > 0) {
				const bad = checkSimpleCommand(words, d, stdin);
				if (bad) fail(bad);
				follow(words, stdin.piped || nextPiped, mayFail);
			}
			words = []; stdin = { piped: nextPiped, hereStrings: [], heredocs: [] };
			redir = mayFail = false;
		};
		let joins = false; // right after `&&`, `||` or `|`: a newline does not end the list there
		while (true) {
			skipHoriz();
			if (i >= src.length) {
				flush();
				if (stopAt !== undefined) fail(stopAt === ")" ? "could not parse: unterminated group" : "could not parse: unterminated case");
				if (queue.length > 0) fail(`could not parse: unterminated heredoc (${queue[0].delim})`);
				return false;
			}
			const ch = src[i];
			if (ch === "#") { const nl = src.indexOf("\n", i); i = nl < 0 ? src.length : nl; continue; }
			if (ch === "\n") {
				if (!joins) { flush(); endList(); }
				i++;
				if (queue.length > 0) consumeHeredocs(queue, d);
				continue;
			}
			joins = false;
			if (ch === ";") {
				flush();
				endList();
				if (src[i + 1] === ";" || src[i + 1] === "&") {
					if (stopAt !== "case-end") fail(`could not parse: unexpected ${src.slice(i, i + 2)}`);
					i += src[i + 1] === ";" && src[i + 2] === "&" ? 3 : 2; return false;
				}
				i++; continue;
			}
			if (ch === "|") {
				flush(src[i + 1] !== "|");
				if (src[i + 1] === "|" && !track.open) { track.now = track.sure; track.first = false; track.either = true; }
				i += src[i + 1] === "|" || src[i + 1] === "&" ? 2 : 1;
				joins = true;
				continue;
			}
			if (ch === "&" && src[i + 1] !== ">") {
				flush();
				if (src[i + 1] !== "&") endList(true);
				else if (!track.open) track.first = false;
				joins = src[i + 1] === "&";
				i += joins ? 2 : 1;
				continue;
			}
			if (ch === ")") {
				flush();
				if (stopAt !== ")") fail("could not parse: unexpected ')'");
				if (drainAtClose && queue.length > 0) fail(`could not parse: unterminated heredoc (${queue[0].delim})`);
				i++; return false;
			}
			if (ch === "(") {
				if (src[i + 1] === "(") {
					const savedI = i, savedQ = queue.length;
					if (tryConsumeDoubleParen(2, d, queue)) continue;
					if (++backtracks > MAX_BACKTRACKS) fail("could not parse: ambiguous nested parentheses");
					i = savedI; queue.length = savedQ;
				}
				if (words.length > 0) lost(); // a function
				if (words.length === 1 && src[i + 1] === ")") { words = []; i += 2; continue; }
				flush(); checkDepth(d + 1); i++; inSubshell(() => parseList(")", d + 1, queue, false)); continue;
			}
			if (startsRedir()) {
				const from = i;
				parseRedir(queue, d, stdin);
				redir = true;
				if (!/^(?:[0-9]|&)?>>?[ \t]*\/dev\/null$/.test(src.slice(from, i))) mayFail = true;
				continue;
			}
			const w = readWord(d, queue);
			if (!w) fail("could not parse: unexpected character");
			if (words.length === 0 && !w.quoted) {
				if (stopAt === "case-end" && w.text === "esac") return true;
				if (redir && KEYWORDS.has(w.text)) lost(); // to bash it is a command's name there
				followKeyword(w.text);
				if (w.text === "[[") { consumeDoubleBracket(queue, d); continue; }
				if (w.text === "case") { consumeCase(queue, d); continue; }
				if (w.text === "coproc") fail("coproc is not supported in read-only sessions");
				if (w.text === "time") {
					for (let m; (m = /^[ \t]+(-p|--)(?=[ \t\r\n;&|()]|$)/.exec(src.slice(i, i + 8))); ) { i += m[0].length; if (m[1] === "--") break; }
					continue;
				}
				if (w.text === "{" || w.text === "}" || w.text === "fi" || w.text === "done" || LEADING_KEYWORDS.has(w.text)) continue;
				if (w.text === "function") { skipHoriz(); if (!readWord(d, queue)) fail("could not parse: missing function name"); skipHoriz(); if (src[i] === "(" && src[i + 1] === ")") i += 2; continue; }
			}
			words.push(w);
		}
	};

	if (mode === "heredoc") { while (i < src.length) if (!consumeAtom(depth, [], "heredoc").matched) i++; return; }
	parseList(undefined, depth, [], true);
}

/**
 * Returns a short reason why `cmd` is mutating (or could not be parsed safely) in a read-only
 * session, or `undefined` when the command is read-only. Never throws. `opts.scratch`: the
 * session's scratch folder, where writes are allowed (see the header).
 */
export function mutatingReason(cmd: string, opts?: { scratch?: string }): string | undefined {
	let real: string | undefined;
	// The folder itself must be a directory, not a symlink (its parents may be: /var -> /private/var).
	try { if (opts?.scratch && path.isAbsolute(opts.scratch) && lstatSync(opts.scratch).isDirectory()) real = realpathSync(opts.scratch); } catch {}
	// A command that names the variable other than by expanding it, or touches IFS, could change
	// what $DECKHAND_SCRATCH expands to: no exemption (it is scanned as without a folder).
	const named = cmd.replace(/\$DECKHAND_SCRATCH(?![A-Za-z0-9_])|\$\{DECKHAND_SCRATCH\}/g, "").includes("DECKHAND_SCRATCH");
	if (named || /\bIFS\b/.test(cmd)) real = undefined;
	scratch = real ? { given: trimSlash(path.normalize(opts!.scratch!)), real } : undefined;
	track = newTrack(NOTHING);
	try {
		const reason = scanShell(cmd, 0);
		if (reason === undefined || !scratch || !canFollow(cmd)) return reason;
		tracking = true;
		whole = cmd;
		track = newTrack(NOTHING);
		return scanShell(cmd, 0) === undefined && !track.open ? undefined : reason;
	} finally {
		scratch = undefined;
		tracking = false;
	}
}

/** Whether `cmd` is mutating (or fails closed) for a read-only session. */
export function isMutatingCommand(cmd: string): boolean { return mutatingReason(cmd) !== undefined; }

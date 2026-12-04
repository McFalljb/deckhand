/**
 * Conservative shell command scanner for read-only sessions (PI_KIT_READONLY=1, read-only
 * subagents, read-only jobs, and Antigravity execute approvals).
 *
 * Scope: catches accidental mutation by a well-behaved agent; this is NOT a sandbox.
 * Known limits (allowed by design):
 * - Interpreters (`python3 -c`, `node -e`, `ruby -e`) and script files (`bash script.sh`).
 * - Tools that write through their own options or subcommands (`sort -o`, `curl -o`, `wget`,
 *   `tar`, `unzip`, `patch`, `make`, package managers, `docker`, `kubectl`, editors).
 * - A command word supplied by a plain variable (`$CMD arg`, `"$EDITOR"`).
 *
 * Anything the scanner cannot parse with confidence (unbalanced quotes, unterminated heredoc
 * or substitution, excessive nesting, or non-literal strings in `bash -c` / `eval` / `ssh`)
 * fails closed with a short reason.
 */

const MAX_SCAN_DEPTH = 32;
const MAX_BACKTRACKS = 64;

const MUTATING_COMMANDS = new Set([
	"sudo", "doas", "rm", "mv", "cp", "chmod", "chown", "touch", "mkdir", "rmdir", "ln", "truncate", "install", "trash",
]);
const SAFE_OUTPUT_TARGETS = new Set(["/dev/null", "/dev/stdout", "/dev/stderr"]);

interface Word {
	text: string;
	hasExpansion: boolean;
	hasCmdSubst: boolean;
	hasUnquotedBrace: boolean;
	isProcSub: boolean;
	quoted: boolean;
	isAssignment: boolean;
}
interface PendingHeredoc {
	delim: string;
	stripTabs: boolean;
	quoted: boolean;
	execAsShell?: boolean;
}
interface StdinInfo {
	fromPipe: boolean;
	fromFileOrProcSub: boolean;
	hereStrings: Word[];
	heredocs: PendingHeredoc[];
}
class Refuse {
	reason: string;
	constructor(reason: string) {
		this.reason = reason;
	}
}

const EMPTY_STDIN: StdinInfo = { fromPipe: false, fromFileOrProcSub: false, hereStrings: [], heredocs: [] };
const baseName = (s: string) => s.slice(s.lastIndexOf("/") + 1);
const firstNonFlag = (args: string[]) => args.find((a) => !a.startsWith("-"));

// ---- Data-driven wrapper table ----

interface WrapperSpec {
	argOpts?: Set<string>;
	shortArgOpts?: string;
	skipPositional?: number;
}
const XARGS_SPEC: WrapperSpec = {
	argOpts: new Set(["--arg-file", "--delimiter", "--eof", "--replace", "--max-lines", "--max-args", "--max-procs", "--max-chars", "--process-slot-var"]),
	shortArgOpts: "adEIJLnPRSs",
};
const TIMEOUT_SPEC: WrapperSpec = { argOpts: new Set(["--kill-after", "--signal"]), shortArgOpts: "ks", skipPositional: 1 };
const WRAPPERS: Record<string, WrapperSpec> = {
	builtin: {}, nohup: {}, setsid: {}, noglob: {}, nocorrect: {}, busybox: {}, toybox: {},
	caffeinate: { shortArgOpts: "tw" },
	nice: { argOpts: new Set(["--adjustment"]), shortArgOpts: "n" },
	stdbuf: { argOpts: new Set(["--input", "--output", "--error"]), shortArgOpts: "ioe" },
	exec: { shortArgOpts: "a" },
	timeout: TIMEOUT_SPEC, gtimeout: TIMEOUT_SPEC,
	xargs: XARGS_SPEC, gxargs: XARGS_SPEC,
	ionice: { argOpts: new Set(["--class", "--classdata"]), shortArgOpts: "cnpPu" },
	chrt: { skipPositional: 1 },
	taskset: { skipPositional: 1 },
};
const ENV_ARG_OPTS = new Set(["-u", "--unset", "-C", "--chdir", "-P", "-a", "--argv0"]);
const FLOCK_ARG_OPTS = new Set(["-w", "--wait", "--timeout", "-E", "--conflict-exit-code"]);

function skipOpts(words: Word[], idx: number, spec: WrapperSpec): number {
	while (idx < words.length && words[idx].text.startsWith("-") && words[idx].text.length > 1) {
		const a = words[idx].text;
		if (a === "--") { idx++; break; }
		if (a.startsWith("--")) { idx += !a.includes("=") && spec.argOpts?.has(a) ? 2 : 1; continue; }
		let tookNext = false;
		if (spec.shortArgOpts) {
			for (let j = 1; j < a.length; j++) {
				if (spec.shortArgOpts.includes(a[j])) { if (j === a.length - 1) tookNext = true; break; }
			}
		}
		idx += tookNext ? 2 : 1;
	}
	return idx + (spec.skipPositional ?? 0);
}

// ---- Git rules (single named table) ----

const GIT_GLOBAL_ARG_OPTS = new Set(["-C", "-c", "--git-dir", "--work-tree", "--namespace", "--config-env", "--super-prefix", "--attr-source"]);
const GIT_MUTATING_REMOTE = new Set(["add", "remove", "rm", "rename", "set-url", "prune", "update", "set-head", "set-branches"]);
const GIT_DANGEROUS_KEYS = new Set(["core.pager", "core.sshcommand", "core.editor", "diff.external", "credential.helper", "core.fsmonitor", "core.hookspath"]);
const GIT_CONFIG_VAL_OPTS = new Set(["-f", "--file", "--blob", "--default", "--type", "--expiry-date"]);
const GIT_FETCH_VAL_OPTS = new Set(["--depth", "--deepen", "--shallow-since", "--shallow-exclude", "--negotiation-tip", "--filter", "--refmap", "-j", "--jobs", "-o", "--server-option", "--upload-pack", "--submodule-prefix", "--recurse-submodules-default"]);

function checkGitConfigKv(kv: string): string | undefined {
	const eq = kv.indexOf("=");
	const key = (eq >= 0 ? kv.slice(0, eq) : kv).toLowerCase();
	const val = eq >= 0 ? kv.slice(eq + 1) : "";
	if (val.startsWith("!") || key.startsWith("alias.") || key.endsWith(".textconv") || GIT_DANGEROUS_KEYS.has(key)) {
		return `git -c ${key} can run commands`;
	}
}

function hasFlag(args: string[], shortChars: string, longNames: string[]): boolean {
	for (const a of args) {
		if (a === "--") break;
		if (!a.startsWith("-") || a === "-") continue;
		if (a.startsWith("--")) {
			const name = a.includes("=") ? a.slice(0, a.indexOf("=")) : a;
			if (longNames.includes(name)) return true;
		} else if (shortChars && [...shortChars].some((c) => a.slice(1).includes(c))) {
			return true;
		}
	}
	return false;
}

function checkGitListOrCreate(
	sub: string,
	args: string[],
	s: { mutLong: Set<string>; mutShort: string; listLong: Set<string>; listShort: string; valOpts: Set<string>; stopAt?: string },
): string | undefined {
	let hasListing = false, positionals = 0, afterDash = false;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (!afterDash && a === "--") { afterDash = true; continue; }
		if (afterDash || !a.startsWith("-") || a === "-") { positionals++; continue; }
		if (a.startsWith("--")) {
			const eq = a.indexOf("="), name = eq >= 0 ? a.slice(0, eq) : a;
			if (s.mutLong.has(name)) return `git ${sub} ${name}`;
			if (s.listLong.has(name)) hasListing = true;
			if (eq < 0 && s.valOpts.has(name)) i++;
			continue;
		}
		for (let j = 1; j < a.length; j++) {
			if (s.mutShort.includes(a[j])) return `git ${sub} -${a[j]}`;
			if (s.listShort.includes(a[j])) hasListing = true;
			if (s.stopAt?.includes(a[j])) break;
		}
	}
	return hasListing || positionals === 0 ? undefined : `git ${sub} creates ref`;
}

const GIT_TAG_SPEC = {
	mutLong: new Set(["--delete", "--annotate", "--sign", "--local-user", "--force", "--message", "--file", "--edit", "--create-reflog"]),
	mutShort: "dasufmFe",
	listLong: new Set(["--list", "--contains", "--no-contains", "--points-at", "--merged", "--no-merged", "--verify"]),
	listShort: "lnv",
	valOpts: new Set(["--sort", "--format", "--column", "--color", "--contains", "--no-contains", "--points-at", "--merged", "--no-merged", "--cleanup", "--trailer"]),
	stopAt: "n",
};
const GIT_BRANCH_SPEC = {
	mutLong: new Set(["--delete", "--move", "--copy", "--force", "--set-upstream-to", "--unset-upstream", "--edit-description", "--track", "--no-track", "--create-reflog"]),
	mutShort: "dDmMcCfut",
	listLong: new Set(["--all", "--remotes", "--list", "--verbose", "--show-current", "--contains", "--no-contains", "--merged", "--no-merged", "--points-at"]),
	listShort: "arlv",
	valOpts: new Set(["--sort", "--format", "--column", "--color", "--abbrev", "--contains", "--no-contains", "--points-at", "--merged", "--no-merged"]),
};

const GIT_ALWAYS_MUTATING = new Set([
	"commit", "push", "pull", "merge", "rebase", "reset", "checkout", "checkout-index", "switch", "restore",
	"am", "cherry-pick", "revert", "gc", "prune", "add", "stage", "rm", "mv", "init", "clone",
	"update-ref", "update-index", "write-tree", "commit-tree", "read-tree", "filter-branch",
	"pack-refs", "repack", "maintenance", "subtree",
]);
const hasGitOutput = (args: string[], shortO: boolean) =>
	hasFlag(args, shortO ? "o" : "", shortO ? ["--output", "--output-directory"] : ["--output"]);

// Conditional git subcommand rules (every subcommand in GIT_ALWAYS_MUTATING is unconditionally mutating).
const GIT_SUBCOMMAND_RULES: Record<string, (args: string[]) => string | undefined> = {
	clean: (a) => (hasFlag(a, "n", ["--dry-run"]) ? undefined : "git clean"),
	replace: (a) =>
		a.length === 0 || (hasFlag(a, "l", ["--list"]) && !hasFlag(a, "dfg", ["--delete", "--force", "--edit", "--graft", "--convert-graft-file"]))
			? undefined : "git replace",
	apply: (a) => {
		let dry = false;
		for (const x of a) {
			if (x === "--") break;
			if (x === "--apply") return "git apply --apply";
			if (x === "--check" || x === "--stat" || x === "--numstat" || x === "--summary") dry = true;
		}
		return dry ? undefined : "git apply";
	},
	stash: (a) => (a[0] === "list" || a[0] === "show" ? undefined : `git stash${a[0] ? ` ${a[0]}` : ""}`),
	tag: (a) => checkGitListOrCreate("tag", a, GIT_TAG_SPEC),
	branch: (a) => checkGitListOrCreate("branch", a, GIT_BRANCH_SPEC),
	worktree: (a) => (a[0] === "list" ? undefined : `git worktree${a[0] ? ` ${a[0]}` : ""}`),
	submodule: (a) => { const s = firstNonFlag(a); return s === undefined || s === "status" || s === "summary" ? undefined : `git submodule ${s}`; },
	bisect: (a) => (a[0] === "log" || a[0] === "view" || a[0] === "visualize" ? undefined : `git bisect${a[0] ? ` ${a[0]}` : ""}`),
	reflog: (a) => (a[0] === "expire" || a[0] === "delete" ? `git reflog ${a[0]}` : undefined),
	notes: (a) => {
		let s: string | undefined;
		for (let i = 0; i < a.length; i++) {
			if (a[i] === "--ref") { i++; continue; }
			if (!a[i].startsWith("-")) { s = a[i]; break; }
		}
		return s === undefined || s === "list" || s === "show" || s === "get-ref" ? undefined : `git notes ${s}`;
	},
	config: (a) => {
		if (a[0] === "get" || a[0] === "list") return undefined;
		if (a[0] === "set" || a[0] === "unset" || a[0] === "edit" || a[0] === "remove-section" || a[0] === "rename-section") return `git config ${a[0]}`;
		let hasRead = false, pos = 0, afterDash = false;
		for (let i = 0; i < a.length; i++) {
			const x = a[i];
			if (!afterDash && x === "--") { afterDash = true; continue; }
			if (afterDash || !x.startsWith("-") || x === "-") { pos++; continue; }
			const eq = x.indexOf("="), name = eq >= 0 ? x.slice(0, eq) : x;
			if (name === "--unset" || name === "--unset-all" || name === "--add" || name === "--replace-all" || name === "--remove-section" || name === "--rename-section" || name === "-e" || name === "--edit") return `git config ${name}`;
			if (name === "-l" || name === "--list" || name === "--get" || name.startsWith("--get-")) hasRead = true;
			if (eq < 0 && GIT_CONFIG_VAL_OPTS.has(name)) i++;
		}
		return hasRead || pos <= 1 ? undefined : "git config writes value";
	},
	remote: (a) => { const s = firstNonFlag(a); return s && GIT_MUTATING_REMOTE.has(s) ? `git remote ${s}` : undefined; },
	"merge-file": (a) => (hasFlag(a, "p", ["--stdout"]) ? undefined : "git merge-file"),
	"sparse-checkout": (a) => (a[0] === "list" ? undefined : `git sparse-checkout${a[0] ? ` ${a[0]}` : ""}`),
	"merge-tree": (a) => (hasFlag(a, "", ["--write-tree"]) ? "git merge-tree --write-tree" : undefined),
	"symbolic-ref": (a) => {
		if (hasFlag(a, "d", ["--delete"])) return "git symbolic-ref -d";
		let pos = 0;
		for (let i = 0; i < a.length; i++) {
			if (a[i] === "--") { pos += a.length - i - 1; break; }
			if (a[i] === "-m") { i++; continue; }
			if (!a[i].startsWith("-")) pos++;
		}
		return pos >= 2 ? "git symbolic-ref writes ref" : undefined;
	},
	"hash-object": (a) => (hasFlag(a, "w", []) ? "git hash-object -w" : undefined),
	rerere: (a) => (a[0] === "status" || a[0] === "diff" ? undefined : `git rerere${a[0] ? ` ${a[0]}` : ""}`),
	lfs: (a) => (a[0] === "ls-files" || a[0] === "status" || a[0] === "env" ? undefined : `git lfs${a[0] ? ` ${a[0]}` : ""}`),
	fetch: (a) => {
		let all = false, pos = 0;
		for (let i = 0; i < a.length; i++) {
			const x = a[i];
			if (x === "--") break;
			if (x === "--all" || x === "--multiple") { all = true; continue; }
			if (x.startsWith("-") && x.length > 1) { if (!x.includes("=") && GIT_FETCH_VAL_OPTS.has(x)) i++; continue; }
			if (!all && pos > 0 && x.includes(":")) return `git fetch refspec ${x}`;
			pos++;
		}
	},
	diff: (a) => (hasGitOutput(a, false) ? "git diff --output" : undefined),
	log: (a) => (hasGitOutput(a, false) ? "git log --output" : undefined),
	show: (a) => (hasGitOutput(a, false) ? "git show --output" : undefined),
	archive: (a) => (hasGitOutput(a, true) ? "git archive -o" : undefined),
	"format-patch": (a) => (!hasFlag(a, "", ["--stdout"]) || hasGitOutput(a, true) ? "git format-patch writes files" : undefined),
	bundle: (a) => (firstNonFlag(a) === "create" ? "git bundle create" : undefined),
};

function checkGit(words: Word[]): string | undefined {
	const args = words.map((w) => w.text);
	let i = 0;
	while (i < args.length && args[i].startsWith("-")) {
		const a = args[i];
		if (a === "--") return undefined;
		if (a === "-c" || a === "--config-env") { const bad = checkGitConfigKv(args[i + 1] ?? ""); if (bad) return bad; i += 2; continue; }
		if (a.startsWith("-c") && a.length > 2) { const bad = checkGitConfigKv(a.slice(2)); if (bad) return bad; i++; continue; }
		if (a.startsWith("--config-env=")) { const bad = checkGitConfigKv(a.slice(13)); if (bad) return bad; i++; continue; }
		i += GIT_GLOBAL_ARG_OPTS.has(a) ? 2 : 1;
	}
	if (i >= args.length) return undefined;
	const sub = args[i], subArgs = args.slice(i + 1);
	if (hasFlag(subArgs, "h", ["--help"])) return undefined;
	if (GIT_ALWAYS_MUTATING.has(sub)) return `git ${sub}`;
	return Object.hasOwn(GIT_SUBCOMMAND_RULES, sub) ? GIT_SUBCOMMAND_RULES[sub](subArgs) : undefined;
}

// ---- Tool checkers ----

function checkSedScript(script: string): string | undefined {
	let i = 0;
	const skipDelim = (d: string): boolean => {
		let cls = false;
		while (i < script.length) {
			const c = script[i++];
			if (c === "\\" && i < script.length) { i++; continue; }
			if (c === "[" && !cls) cls = true;
			else if (c === "]" && cls) cls = false;
			else if (c === d && !cls) return true;
		}
		return false;
	};
	while (i < script.length) {
		while (i < script.length && " \t\r\n;{}".includes(script[i])) i++;
		if (i >= script.length) break;
		if (script[i] === "#") { const nl = script.indexOf("\n", i); i = nl < 0 ? script.length : nl + 1; continue; }
		while (i < script.length) {
			while (i < script.length && (script[i] === " " || script[i] === "\t")) i++;
			const c = script[i];
			if ((c >= "0" && c <= "9") || "$+,~!".includes(c)) { i++; continue; }
			if (c === "/") { i++; skipDelim("/"); continue; }
			if (c === "\\" && i + 1 < script.length) { const d = script[i + 1]; i += 2; skipDelim(d); continue; }
			break;
		}
		if (i >= script.length) break;
		const cmd = script[i++];
		if (cmd === "w" || cmd === "W") return `sed ${cmd} writes a file`;
		if (cmd === "e") return "sed e executes commands";
		if (cmd === "s" && i < script.length) {
			const d = script[i++];
			if (skipDelim(d) && skipDelim(d)) {
				while (i < script.length && !";\n}".includes(script[i])) {
					const f = script[i++];
					if (f === "w" || f === "W") return "sed s///w writes a file";
					if (f === "e") return "sed s///e executes commands";
				}
			}
		} else if (cmd === "y" && i < script.length) {
			const d = script[i++]; skipDelim(d); skipDelim(d);
		} else if ("aicrR:btT".includes(cmd)) {
			const nl = script.indexOf("\n", i); i = nl < 0 ? script.length : nl + 1;
		}
	}
}

function checkSed(words: Word[]): string | undefined {
	const args = words.map((w) => w.text), scripts: string[] = [];
	let sawScript = false, firstPos: string | undefined;
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--") { if (!sawScript && firstPos === undefined && i + 1 < args.length) firstPos = args[i + 1]; break; }
		if (a === "--in-place" || a.startsWith("--in-place=")) return "sed --in-place";
		if (a === "--expression") { sawScript = true; if (i + 1 < args.length) scripts.push(args[++i]); continue; }
		if (a.startsWith("--expression=")) { sawScript = true; scripts.push(a.slice(13)); continue; }
		if (a === "--file" || a.startsWith("--file=")) { sawScript = true; if (a === "--file") i++; continue; }
		if (a.startsWith("--")) continue;
		if (a.startsWith("-") && a.length > 1) {
			for (let j = 1; j < a.length; j++) {
				const c = a[j];
				if (c === "i" || c === "I") return `sed -${c}`;
				if (c === "e") { sawScript = true; scripts.push(j === a.length - 1 ? args[++i] ?? "" : a.slice(j + 1)); break; }
				if (c === "f") { sawScript = true; if (j === a.length - 1) i++; break; }
			}
			continue;
		}
		if (!sawScript && firstPos === undefined) firstPos = a;
	}
	if (!sawScript && firstPos !== undefined) scripts.push(firstPos);
	for (const s of scripts) { const bad = checkSedScript(s); if (bad) return bad; }
}

function checkPerl(words: Word[]): string | undefined {
	const args = words.map((w) => w.text);
	for (let i = 0; i < args.length; i++) {
		const a = args[i];
		if (a === "--" || !a.startsWith("-") || a === "-") break;
		if (a.startsWith("--")) continue;
		for (let j = 1; j < a.length; j++) {
			const c = a[j];
			if (c === "i") return "perl -i";
			if (c === "e" || c === "E") { if (j === a.length - 1) i++; break; }
			if (c === "0") {
				if (a[j + 1] === "x" || a[j + 1] === "X") { j++; while (j + 1 < a.length && /[0-9a-fA-F]/.test(a[j + 1])) j++; }
				else while (j + 1 < a.length && a[j + 1] >= "0" && a[j + 1] <= "7") j++;
				continue;
			}
			if (c === "l") { while (j + 1 < a.length && a[j + 1] >= "0" && a[j + 1] <= "7") j++; continue; }
			if ("IMmdCFVx".includes(c)) { if (c === "I" && j === a.length - 1) i++; break; }
		}
	}
}

function checkAwkProgram(prog: string): string | undefined {
	let s = "";
	for (let i = 0; i < prog.length; i++) {
		if (prog[i] === '"') {
			s += '""'; i++;
			while (i < prog.length && prog[i] !== '"') { if (prog[i] === "\\") i++; i++; }
		} else if (prog[i] === "#") {
			const nl = prog.indexOf("\n", i); i = nl < 0 ? prog.length : nl; s += "\n";
		} else s += prog[i];
	}
	if (/\bsystem\s*\(/.test(s)) return "awk system()";
	if (/\|&?\s*getline\b/.test(s)) return "awk getline from command";
	const re = /\bprintf?\b/g;
	for (let m; (m = re.exec(s)); ) {
		let parens = 0;
		for (let j = m.index + m[0].length; j < s.length; j++) {
			const c = s[j];
			if (c === "(") parens++;
			else if (c === ")") { if (parens > 0) parens--; }
			else if (parens === 0) {
				if (c === ";" || c === "}" || c === "\n") break;
				if (c === ">" && s[j + 1] !== "=") return "awk print redirection";
				if (c === "|" && s[j + 1] !== "|") return "awk print pipe";
			}
		}
	}
}

const AWK_VAL_OPTS = new Set(["-F", "--field-separator", "-v", "--assign", "-l", "--load"]);
function checkAwk(words: Word[]): string | undefined {
	const args = words.map((w) => w.text), progs: string[] = [];
	let sawProg = false, i = 0;
	for (; i < args.length; i++) {
		const a = args[i];
		if (a === "--") { i++; break; }
		if (!a.startsWith("-") || a === "-") break;
		if (a === "-i" || a === "--include") { if (/^inplace(?:\.awk)?$/.test(args[i + 1] ?? "")) return "awk -i inplace"; i++; continue; }
		if (a.startsWith("-i") && /^inplace(?:\.awk)?$/.test(a.slice(2))) return "awk -i inplace";
		if (a.startsWith("--include=") && /^inplace(?:\.awk)?$/.test(a.slice(10))) return "awk --include=inplace";
		if (a === "-e" || a === "--source") { sawProg = true; if (i + 1 < args.length) progs.push(args[++i]); continue; }
		if (a.startsWith("--source=")) { sawProg = true; progs.push(a.slice(9)); continue; }
		if (a === "-f" || a === "--file" || a === "-E" || a === "--exec") { sawProg = true; i++; continue; }
		if (a.startsWith("--file=") || a.startsWith("--exec=")) { sawProg = true; continue; }
		if (AWK_VAL_OPTS.has(a)) i++;
	}
	if (!sawProg && i < args.length) progs.push(args[i]);
	for (const p of progs) { const bad = checkAwkProgram(p); if (bad) return bad; }
}

const FIND_ONE_ARG = new Set([
	"-name", "-iname", "-path", "-ipath", "-wholename", "-iwholename", "-regex", "-iregex", "-lname", "-ilname",
	"-type", "-xtype", "-maxdepth", "-mindepth", "-user", "-group", "-uid", "-gid", "-perm", "-size",
	"-mtime", "-atime", "-ctime", "-mmin", "-amin", "-cmin", "-newer", "-anewer", "-cnewer",
	"-samefile", "-inum", "-links", "-fstype", "-printf", "-context", "-regextype", "-files0-from",
]);
function checkFind(args: Word[], depth: number): string | undefined {
	for (let i = 0; i < args.length; i++) {
		const a = args[i].text;
		if (a === "-delete" || a === "-fls" || a === "-fprint" || a === "-fprint0" || a === "-fprintf") return `find ${a}`;
		if (a === "-exec" || a === "-execdir" || a === "-ok" || a === "-okdir") {
			const sub: Word[] = [];
			for (i++; i < args.length && args[i].text !== ";" && args[i].text !== "+"; i++) sub.push(args[i]);
			if (sub.length === 0) return `find ${a} missing command`;
			if (depth + 1 > MAX_SCAN_DEPTH) return "could not parse: nesting too deep";
			const bad = checkSimpleCommand(sub, depth + 1, EMPTY_STDIN);
			if (bad) return bad;
		} else if (FIND_ONE_ARG.has(a)) i++;
	}
}

const FD_VAL_OPTS = new Set([
	"-d", "--max-depth", "--min-depth", "--exact-depth", "-t", "--type", "-e", "--extension", "-E", "--exclude",
	"-c", "--color", "-j", "--threads", "-S", "--size", "-o", "--owner", "--changed-within", "--changed-before",
	"--base-directory", "--search-path", "--format", "--max-results", "--strip-cwd-prefix", "--path-separator",
]);
function checkFd(args: Word[], depth: number): string | undefined {
	for (let i = 0; i < args.length; i++) {
		const a = args[i].text;
		if (a === "--") break;
		if (a === "-x" || a === "-X" || a === "--exec" || a === "--exec-batch") {
			const sub: Word[] = [];
			for (i++; i < args.length && args[i].text !== ";"; i++) sub.push(args[i]);
			if (sub.length === 0) return `fd ${a} missing command`;
			if (depth + 1 > MAX_SCAN_DEPTH) return "could not parse: nesting too deep";
			const bad = checkSimpleCommand(sub, depth + 1, EMPTY_STDIN);
			if (bad) return bad;
		} else if (!a.includes("=") && FD_VAL_OPTS.has(a)) i++;
	}
}

const SSH_SPEC: WrapperSpec = { shortArgOpts: "BbcDEeFIiJLlmOopPQRSWw" };
function checkSsh(args: Word[], depth: number): string | undefined {
	let i = skipOpts(args, 0, SSH_SPEC);
	if (i >= args.length) return undefined;
	const endedAtDash = i > 0 && args[i - 1].text === "--";
	i++; // skip destination ([user@]host)
	if (!endedAtDash) i = skipOpts(args, i, SSH_SPEC); // OpenSSH also accepts options and `--` after destination
	const remote = args.slice(i);
	if (remote.length === 0) return undefined;
	if (remote.some((w) => w.hasExpansion)) return "ssh command contains expansion (use single quotes)";
	return scanShell(remote.map((w) => w.text).join(" "), depth + 1);
}

function makeShellChecker(name: string): ToolChecker {
	return (args, depth, stdin) => {
		let hasC = false, hasS = false, i = 0;
		for (; i < args.length; i++) {
			const a = args[i].text;
			if (a === "--") { i++; break; }
			if (a === "-o" || a === "+o" || a === "-O" || a === "+O" || a === "--rcfile" || a === "--init-file") { i++; continue; }
			if (a === "--command") { hasC = true; continue; }
			if (a.startsWith("--command=")) return args[i].hasExpansion ? `${name} --command contains expansion` : scanShell(a.slice(10), depth + 1);
			if (a.startsWith("--")) continue;
			if ((a.startsWith("-") || a.startsWith("+")) && a.length > 1) {
				if (a.startsWith("-")) { if (a.slice(1).includes("c")) hasC = true; if (a.slice(1).includes("s")) hasS = true; }
				continue;
			}
			break;
		}
		if (hasC) {
			const w = args[i];
			if (!w) return `${name} -c missing command`;
			if (w.hasExpansion) return `${name} -c argument contains expansion (use single quotes)`;
			return scanShell(w.text, depth + 1);
		}
		if (!hasS && i < args.length) return args[i].isProcSub ? `${name} runs script from process substitution` : undefined;
		for (const hs of stdin.hereStrings) {
			if (hs.hasExpansion) return `${name} here-string contains expansion`;
			const bad = scanShell(hs.text, depth + 1);
			if (bad) return bad;
		}
		for (const hd of stdin.heredocs) hd.execAsShell = true;
		if (stdin.fromPipe) return `${name} reads commands from stdin (pipe)`;
		if (stdin.fromFileOrProcSub) return `${name} reads commands from stdin (<)`;
	};
}

type ToolChecker = (args: Word[], depth: number, stdin: StdinInfo) => string | undefined;
const TOOL_CHECKERS: Record<string, ToolChecker> = {
	git: (a) => checkGit(a),
	sed: (a) => checkSed(a), gsed: (a) => checkSed(a),
	perl: (a) => checkPerl(a),
	awk: (a) => checkAwk(a), gawk: (a) => checkAwk(a), nawk: (a) => checkAwk(a), mawk: (a) => checkAwk(a),
	find: (a, d) => checkFind(a, d), gfind: (a, d) => checkFind(a, d),
	fd: (a, d) => checkFd(a, d), fdfind: (a, d) => checkFd(a, d),
	dd: (a) => { const out = a.find((w) => /^of=(?!\/dev\/null$)/.test(w.text)); return out ? `dd ${out.text}` : undefined; },
	rsync: (a) => (hasFlag(a.map((w) => w.text), "n", ["--dry-run"]) ? undefined : "rsync"),
	tee: (a) => {
		let afterDash = false;
		for (const w of a) {
			if (!afterDash && w.text === "--") { afterDash = true; continue; }
			if (!afterDash && w.text.startsWith("-") && w.text.length > 1) continue;
			if (w.hasExpansion || !SAFE_OUTPUT_TARGETS.has(w.text)) return `tee writes "${w.text}"`;
		}
	},
	trap: (a, d) => {
		let i = 0;
		while (i < a.length && a[i].text.startsWith("-") && a[i].text.length > 1) {
			if (a[i].text === "--") { i++; break; }
			if (a[i].text.includes("p") || a[i].text.includes("l")) return undefined;
			i++;
		}
		const act = a[i];
		if (!act || act.text === "" || act.text === "-") return undefined;
		return act.hasExpansion ? "trap action contains expansion" : scanShell(act.text, d + 1);
	},
	eval: (a, d) => {
		const rest = a[0]?.text === "--" ? a.slice(1) : a;
		if (rest.length === 0) return undefined;
		return rest.some((w) => w.hasExpansion) ? "eval argument contains expansion" : scanShell(rest.map((w) => w.text).join(" "), d + 1);
	},
	ssh: (a, d) => checkSsh(a, d),
	bash: makeShellChecker("bash"), sh: makeShellChecker("sh"), zsh: makeShellChecker("zsh"),
	dash: makeShellChecker("dash"), ksh: makeShellChecker("ksh"), fish: makeShellChecker("fish"),
};

function checkSimpleCommand(words: Word[], depth: number, stdin: StdinInfo): string | undefined {
	let idx = 0;
	while (idx < words.length && words[idx].isAssignment) idx++;
	while (idx < words.length) {
		const w = words[idx];
		if (w.hasCmdSubst) return "dynamic command word (command substitution)";
		if (w.hasUnquotedBrace) return "dynamic command word (brace expansion)";
		const cmd = baseName(w.text);
		if (cmd === "env") {
			idx++;
			while (idx < words.length) {
				const a = words[idx].text;
				if (a === "--") { idx++; break; }
				if (a === "-") { idx++; continue; }
				if (a === "-S" || a === "--split-string") {
					const next = words[idx + 1];
					if (!next || next.hasExpansion) return "env -S argument contains expansion";
					const bad = scanShell(next.text, depth + 1);
					if (bad) return bad;
					idx += 2; continue;
				}
				if ((a.startsWith("-S") && a.length > 2) || a.startsWith("--split-string=")) {
					if (words[idx].hasExpansion) return "env -S argument contains expansion";
					const bad = scanShell(a.startsWith("-S") ? a.slice(2) : a.slice(15), depth + 1);
					if (bad) return bad;
					idx++; continue;
				}
				if (ENV_ARG_OPTS.has(a)) { idx += 2; continue; }
				if (a.startsWith("-")) { idx++; continue; }
				break;
			}
			while (idx < words.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[idx].text)) idx++;
			continue;
		}
		if (cmd === "command") {
			idx++;
			while (idx < words.length && words[idx].text.startsWith("-")) {
				const a = words[idx].text;
				if (a === "--") { idx++; break; }
				if (!a.startsWith("--") && (a.includes("v") || a.includes("V"))) return undefined;
				idx++;
			}
			continue;
		}
		if (cmd === "time") {
			idx++;
			while (idx < words.length && words[idx].text.startsWith("-")) {
				const a = words[idx].text;
				if (a === "--") { idx++; break; }
				if (a === "-o" || a === "--output" || a.startsWith("--output=") || (!a.startsWith("--") && a.includes("o"))) return "time -o writes a file";
				idx += a === "-f" || a === "--format" ? 2 : 1;
			}
			continue;
		}
		if (cmd === "flock") {
			idx++;
			let cmdWord: Word | undefined;
			while (idx < words.length && words[idx].text.startsWith("-") && words[idx].text.length > 1) {
				const a = words[idx].text;
				if (a === "--") { idx++; break; }
				if (a === "-c" || a === "--command") { cmdWord = words[idx + 1]; idx += 2; continue; }
				idx += !a.includes("=") && FLOCK_ARG_OPTS.has(a) ? 2 : 1;
			}
			if (cmdWord) return cmdWord.hasExpansion ? "flock -c argument contains expansion" : scanShell(cmdWord.text, depth + 1);
			idx++; // skip lockfile / fd
			continue;
		}
		if (Object.hasOwn(WRAPPERS, cmd)) { idx = skipOpts(words, idx + 1, WRAPPERS[cmd]); continue; }
		if (MUTATING_COMMANDS.has(cmd)) return cmd;
		return Object.hasOwn(TOOL_CHECKERS, cmd) ? TOOL_CHECKERS[cmd](words.slice(idx + 1), depth, stdin) : undefined;
	}
}

// ---- Lexical scanner & recursive-descent list parser ----

const LEADING_KEYWORDS = new Set(["!", "if", "then", "elif", "else", "do", "while", "until"]);
const COMPOUND_STARTERS = new Set(["{", "(", "[[", "((", "if", "while", "until", "for", "case", "select"]);
const isVarStart = (ch: string) => /[A-Za-z_@*#?$!0-9-]/.test(ch);
const isWordBreak = (ch: string) => " \t\r\n|&;<>()".includes(ch);
const fail = (reason: string): never => { throw new Refuse(reason); };

function scanShell(src: string, depth = 0, mode: "command" | "heredoc" = "command"): string | undefined {
	try {
		scanShellInner(src, depth, mode);
		return undefined;
	} catch (e) {
		if (e instanceof Refuse) return e.reason;
		return "could not parse";
	}
}

function scanShellInner(src: string, depth: number, mode: "command" | "heredoc"): void {
	if (depth > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
	let i = 0, backtracks = 0;

	const skipHoriz = () => {
		while (i < src.length) {
			if (src[i] === " " || src[i] === "\t" || src[i] === "\r") { i++; continue; }
			if (src[i] === "\\") {
				if (i + 1 >= src.length) fail("could not parse: trailing backslash");
				if (src[i + 1] === "\n") { i += 2; continue; }
			}
			break;
		}
	};

	const consumeSingleQuote = (): string => {
		const end = src.indexOf("'", ++i);
		if (end < 0) fail("could not parse: unterminated single quote");
		const s = src.slice(i, end);
		i = end + 1;
		return s;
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
				i += 2;
				continue;
			}
			out += src[i++];
		}
		fail("could not parse: unterminated $' quote");
	};

	const consumeBacktick = (inDouble: boolean, d: number) => {
		if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
		i++;
		let body = "";
		while (i < src.length) {
			if (src[i] === "`") { i++; scanShellInner(body, d + 1, "command"); return; }
			if (src[i] === "\\") {
				if (i + 1 >= src.length) fail("could not parse: unterminated backtick");
				const n = src[i + 1];
				body += n === "$" || n === "`" || n === "\\" || (inDouble && n === '"') ? n : "\\" + n;
				i += 2;
				continue;
			}
			body += src[i++];
		}
		fail("could not parse: unterminated backtick");
	};

	/** Single shared lexical helper for quotes, escapes, and expansions across all contexts. */
	const consumeAtom = (
		d: number,
		queue: PendingHeredoc[],
		quotes: "all" | "double-only" | "heredoc",
	): { matched: boolean; text?: string; quoted?: boolean; hasExpansion?: boolean; hasCmdSubst?: boolean } => {
		const ch = src[i];
		if (ch === "\\") {
			if (quotes === "heredoc") { i += "$`\\\n".includes(src[i + 1] ?? "") ? 2 : 1; return { matched: true }; }
			if (i + 1 >= src.length) fail("could not parse: trailing backslash");
			const n = src[i + 1];
			i += 2;
			if (n === "\n") return { matched: true, text: "" };
			if (quotes === "double-only") return { matched: true, text: '"\\$`'.includes(n) ? n : "\\" + n };
			return { matched: true, text: n, quoted: true };
		}
		if (ch === "'" && quotes === "all") return { matched: true, text: consumeSingleQuote(), quoted: true };
		if (ch === '"' && quotes !== "heredoc") return { matched: true, quoted: true, ...consumeDoubleQuote(d, queue) };
		if (ch === "$" && src[i + 1] === "'" && quotes !== "heredoc") return { matched: true, text: consumeAnsiCQuote(), quoted: true };
		if (ch === "$" && src[i + 1] === '"' && quotes === "all") { i++; return { matched: true, quoted: true, ...consumeDoubleQuote(d, queue) }; }
		if (ch === "$" && src[i + 1] === "(" && src[i + 2] === "(") return { matched: true, hasExpansion: true, hasCmdSubst: consumeDollarDoubleParen(d, queue) };
		if (ch === "$" && src[i + 1] === "(") { consumeCmdSubst(d); return { matched: true, hasExpansion: true, hasCmdSubst: true }; }
		if (ch === "$" && src[i + 1] === "{") return { matched: true, hasExpansion: true, hasCmdSubst: consumeParamExpansion(d, queue, quotes === "double-only") };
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

	const consumeParamExpansion = (d: number, queue: PendingHeredoc[], inDouble: boolean): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
		i += 2;
		let hasCmdSubst = false;
		while (i < src.length) {
			if (src[i] === "}") { i++; return hasCmdSubst; }
			const a = consumeAtom(d + 1, queue, inDouble ? "double-only" : "all");
			if (a.matched) { if (a.hasCmdSubst) hasCmdSubst = true; continue; }
			i++;
		}
		fail("could not parse: unterminated ${...} expansion");
	};

	const tryConsumeDoubleParen = (advance: number, d: number, queue: PendingHeredoc[]): boolean => {
		if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
		i += advance;
		let parens = 0;
		while (i < src.length) {
			if (parens === 0 && src[i] === ")") {
				if (src[i + 1] === ")") { i += 2; return true; }
				return false; // single `)` closes first -> backtrack to subshell / $(...)
			}
			if (consumeAtom(d + 1, queue, "all").matched) continue;
			if (src[i] === "(") parens++;
			else if (src[i] === ")") parens--;
			i++;
		}
		fail("could not parse: unterminated arithmetic expression");
	};

	const consumeDollarDoubleParen = (d: number, queue: PendingHeredoc[]): boolean => {
		const savedI = i, savedQ = queue.length;
		if (tryConsumeDoubleParen(3, d, queue)) return false;
		if (++backtracks > MAX_BACKTRACKS) fail("could not parse: ambiguous nested parentheses");
		i = savedI; queue.length = savedQ;
		consumeCmdSubst(d);
		return true;
	};

	const consumeCmdSubst = (d: number) => {
		if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
		i += 2;
		parseList(")", d + 1, [], true);
	};

	const consumeHeredocs = (queue: PendingHeredoc[], d: number) => {
		for (const hd of queue.splice(0)) {
			let body = "", closed = false;
			while (i < src.length) {
				const nl = src.indexOf("\n", i);
				const raw = src.slice(i, nl < 0 ? src.length : nl);
				i = nl < 0 ? src.length : nl + 1;
				const line = raw.endsWith("\r") ? raw.slice(0, -1) : raw;
				if ((hd.stripTabs ? line.replace(/^\t+/, "") : line) === hd.delim) { closed = true; break; }
				body += line + "\n";
			}
			if (!closed) fail(`could not parse: unterminated heredoc (${hd.delim})`);
			if (hd.execAsShell) scanShellInner(body, d + 1, "command");
			else if (!hd.quoted) scanShellInner(body, d + 1, "heredoc");
		}
	};

	const readWord = (d: number, queue: PendingHeredoc[]): Word | undefined => {
		let text = "", hasExpansion = false, hasCmdSubst = false, hasUnquotedBrace = false;
		let isProcSub = false, quoted = false, started = false, isAssignment = false, sawEq = false, eqPos = -1;
		const braceStack: boolean[] = [];

		while (i < src.length) {
			const ch = src[i];
			if ((ch === "<" || ch === ">") && src[i + 1] === "(") {
				if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
				i += 2;
				parseList(")", d + 1, [], true);
				started = isProcSub = hasExpansion = true;
				text += "/dev/fd/procsub";
				continue;
			}
			if (ch === "(" && isAssignment && i === eqPos + 1) {
				if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
				i++;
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
			if (ch === "=" && !sawEq && !quoted) {
				sawEq = true;
				if (/^[A-Za-z_][A-Za-z0-9_]*(?:\[[^\]]*\])?\+?$/.test(text)) { isAssignment = true; eqPos = i; }
			}
			text += ch; i++;
		}
		return started ? { text, hasExpansion, hasCmdSubst, hasUnquotedBrace, isProcSub, quoted, isAssignment } : undefined;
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
		if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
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
		if (src[i] >= "0" && src[i] <= "9") {
			let k = i;
			while (k < src.length && src[k] >= "0" && src[k] <= "9") k++;
			return (src[k] === "<" || src[k] === ">") && src[k + 1] !== "(";
		}
		return src[i] === "{" && /^\{[A-Za-z_][A-Za-z0-9_]*\}[<>](?!\()/.test(src.slice(i, i + 64));
	};

	/** Single redirection parser and target reader. */
	const parseRedir = (queue: PendingHeredoc[], d: number, stdin: StdinInfo) => {
		let op: string;
		if (src[i] === "&" && src[i + 1] === ">") {
			op = src[i + 2] === ">" ? "&>>" : "&>";
			i += op.length;
		} else {
			if (src[i] === "{") { const m = /^\{[A-Za-z_][A-Za-z0-9_]*\}(?=[<>])/.exec(src.slice(i, i + 64)); if (m) i += m[0].length; }
			else while (i < src.length && src[i] >= "0" && src[i] <= "9") i++;
			const [c1, c2, c3] = [src[i], src[i + 1], src[i + 2]];
			op = c1 === "<" && c2 === "<" && c3 === "<" ? "<<<"
				: c1 === "<" && c2 === "<" && c3 === "-" ? "<<-"
				: c1 === "<" && (c2 === "<" || c2 === ">" || c2 === "&") ? c1 + c2
				: c1 === ">" && (c2 === ">" || c2 === "|" || c2 === "&") ? c1 + c2 : c1;
			i += op.length;
		}
		skipHoriz();
		const target = readWord(d, queue);
		if (!target) fail(`could not parse: missing redirection target after ${op}`);
		if (op === "<<" || op === "<<-") {
			const hd: PendingHeredoc = { delim: target.text, stripTabs: op === "<<-", quoted: target.quoted };
			queue.push(hd); stdin.heredocs.push(hd);
			return;
		}
		if (op === "<<<") { stdin.hereStrings.push(target); return; }
		if (op === "<") { if (target.isProcSub || target.hasExpansion || target.text !== "/dev/null") stdin.fromFileOrProcSub = true; return; }
		if (op === "<&") return;
		if (op === ">&") {
			if (!target.hasExpansion && (SAFE_OUTPUT_TARGETS.has(target.text) || /^(?:\d+-?|-)$/.test(target.text))) return;
			fail(`redirects output to "${target.text}"`);
		}
		if (op === "<>") { if (target.hasExpansion || target.text !== "/dev/null") fail(`redirects read/write to "${target.text}"`); return; }
		if (!target.isProcSub && (target.hasExpansion || !SAFE_OUTPUT_TARGETS.has(target.text))) fail(`redirects output to "${target.text}"`);
	};

	const parseList = (stopAt: ")" | "case-end" | undefined, d: number, queue: PendingHeredoc[], drainAtClose: boolean): boolean => {
		let words: Word[] = [];
		let stdin: StdinInfo = { fromPipe: false, fromFileOrProcSub: false, hereStrings: [], heredocs: [] };
		const flush = (nextPipe = false) => {
			if (words.length > 0) { const bad = checkSimpleCommand(words, d, stdin); if (bad) fail(bad); }
			words = [];
			stdin = { fromPipe: nextPipe, fromFileOrProcSub: false, hereStrings: [], heredocs: [] };
		};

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
			if (ch === "\n") { flush(); i++; if (queue.length > 0) consumeHeredocs(queue, d); continue; }
			if (ch === ";") {
				flush();
				if (src[i + 1] === ";" || src[i + 1] === "&") {
					if (stopAt !== "case-end") fail(`could not parse: unexpected ${src.slice(i, i + 2)}`);
					i += src[i + 1] === ";" && src[i + 2] === "&" ? 3 : 2;
					return false;
				}
				i++; continue;
			}
			if (ch === "|") { flush(src[i + 1] !== "|"); i += src[i + 1] === "|" || src[i + 1] === "&" ? 2 : 1; continue; }
			if (ch === "&" && src[i + 1] !== ">") { flush(); i += src[i + 1] === "&" ? 2 : 1; continue; }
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
				if (words.length === 1 && src[i + 1] === ")") { words = []; i += 2; continue; }
				flush();
				if (d + 1 > MAX_SCAN_DEPTH) fail("could not parse: nesting too deep");
				i++;
				parseList(")", d + 1, queue, false);
				continue;
			}
			if (startsRedir()) { parseRedir(queue, d, stdin); continue; }

			const w = readWord(d, queue);
			if (!w) fail("could not parse: unexpected character");
			if (words.length === 0 && !w.quoted) {
				if (stopAt === "case-end" && w.text === "esac") return true;
				if (w.text === "[[") { consumeDoubleBracket(queue, d); continue; }
				if (w.text === "case") { consumeCase(queue, d); continue; }
				if (w.text === "{" || w.text === "}" || LEADING_KEYWORDS.has(w.text)) continue;
				if (w.text === "time") {
					while (true) {
						skipHoriz();
						const save = i, peek = readWord(d, queue);
						if (!peek || peek.quoted || !peek.text.startsWith("-")) { i = save; break; }
						const a = peek.text;
						if (a === "--") break;
						if (a === "-o" || a === "--output" || a.startsWith("--output=") || (!a.startsWith("--") && a.includes("o"))) fail("time -o writes a file");
						if (a === "-f" || a === "--format") { skipHoriz(); readWord(d, queue); }
					}
					continue;
				}
				if (w.text === "coproc") {
					const save1 = i; skipHoriz();
					const name = readWord(d, queue);
					if (name && !name.quoted && /^[A-Za-z_][A-Za-z0-9_]*$/.test(name.text)) {
						const save2 = i; skipHoriz();
						let isComp = src[i] === "(";
						if (!isComp) { const nw = readWord(d, queue); isComp = !!nw && !nw.quoted && COMPOUND_STARTERS.has(nw.text); i = save2; }
						if (isComp) continue;
					}
					i = save1; continue;
				}
				if (w.text === "function") {
					skipHoriz();
					if (!readWord(d, queue)) fail("could not parse: missing function name");
					skipHoriz();
					if (src[i] === "(" && src[i + 1] === ")") i += 2;
					continue;
				}
			}
			words.push(w);
		}
	};

	if (mode === "heredoc") {
		while (i < src.length) if (!consumeAtom(depth, [], "heredoc").matched) i++;
		return;
	}
	parseList(undefined, depth, [], true);
}

/**
 * Returns a short reason why `cmd` is mutating (or could not be parsed safely) in a read-only
 * session, or `undefined` when the command is read-only. Never throws.
 */
export function mutatingReason(cmd: string): string | undefined {
	return scanShell(cmd, 0);
}

/** Whether `cmd` is mutating (or fails closed) for a read-only session. */
export function isMutatingCommand(cmd: string): boolean {
	return mutatingReason(cmd) !== undefined;
}

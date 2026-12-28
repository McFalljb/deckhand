#!/usr/bin/env python3
"""Every environment read in what Deckhand ships names its variable with a string literal from the
list below (docs/plans/background-core.md §5.3, "A genuine binary under attacker config";
src/core/test_hooks.odin). A test or development knob goes through hook_env() instead, which a release
build compiles out; a name built at run time ("DECKHAND_%s") could not be checked at all, so it is
refused here. A name in a same-file string constant (Odin `X :: "NAME"` or `X : string : "NAME"`,
TypeScript `const X = "NAME"`) counts as written there: the constant's value is checked, marker or
not. On a marked line a constant's name (UPPER_CASE, pkg.UPPER) that is not defined once in the
file is refused unless the marker names its value, a known one (`// env-read-ok: DECKHAND_X`).
Any other way to the environment is refused unless its line is marked (MARKER): TypeScript's
process.env anywhere but `.NAME` or `[...]` (`const env = process.env`, a spread, a destructuring,
Object.keys), process itself as a value (`= process;`, `{ env } = process`) and an import or
require of process or node:process; Objective-C's NSProcessInfo environment by anything but a
literal key (the word anywhere in code); C's environ, _NSGetEnviron and secure_getenv; Odin's
os.environ() (under any import name) and replace_environment_placeholders(). posix.environ and the holder's _NSGetEnviron() hand the environment on to execve
and posix_spawn as it is; they are not looked at.
Rust (crates/*/src, window/src, window/crates; not tests, build scripts or vendored crates) is held
to the same list: std::env::var, var_os, vars and option_env!, and Env::get, which wraps them. Its
reads that aren't by a literal are listed here (RUST_OK), not marked. The bundled panels
(window/defaults) read no environment at all. Rust and JavaScript are read a whole file at a time
(rust_code, js_code): a call may break over lines, and a template's ${...} is code.
scripts/check-release-build.sh runs this (so release.sh does); ./build.sh test too, with its own
test (tests/check-env-reads-test.sh).

Usage: scripts/check-env-reads.py [--root DIR]   (exit 1 and one line per bad read; DIR: tests)
       scripts/check-env-reads.py --rust-words   (also list Rust literals for check-release-build.sh)
"""
import pathlib
import re
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
if len(sys.argv) == 3 and sys.argv[1] == "--root":
    ROOT = pathlib.Path(sys.argv[2]).resolve()

# Read by Deckhand, its CLI or its holder in every build: user and system environment, the user's
# own settings, and what Deckhand itself sets for its tabs (src/core/test_hooks.odin says why the
# DECKHAND_ ones are not hooks; scripts/check-release-build.sh ALLOWED is the binary-side list).
KNOWN = {
    "HOME", "TMPDIR", "SHELL", "PATH", "XDG_CONFIG_HOME", "XDG_RUNTIME_DIR", "XDG_DATA_HOME",
    "PI_CODING_AGENT_DIR", "CLAUDE_CONFIG_DIR", "PI_KIT_NOTES_DIR",
    "CLAUDE_CODE_PROJECT_DIR_NAME",  # Claude Code's own (the user's env): how it names project folders
    "CODEX_HOME",  # Codex's own (the user's env, as tabs get it): its folder, which the credential guard refuses (codex.odin)
    "COPILOT_HOME",  # Copilot CLI's own (the user's env, as tabs get it): its folder, which the credential guard refuses (copilot.odin)
    "GIT_SSH", "GIT_SSH_COMMAND", "GIT_SSH_VARIANT",  # git's own (the user's env): the window's fetch, pull and push add BatchMode to that ssh (window/src/git/run.rs)
    "GIT_DIR", "GIT_WORK_TREE", "GIT_CEILING_DIRECTORIES",  # git's own (the user's env): git_toplevel_fast defers to `git` when set (fs_model.odin)
    "NVM_DIR", "FNM_DIR",  # nvm's and fnm's folders as tabs get them: harness binaries looked for there by stat (harness.odin)
    "CFFIXED_USER_HOME",  # browser.odin: only a test-mode check that the scene set it
    "DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_MOD_TOKEN", "DECKHAND_CLAUDE_TOKEN", "DECKHAND_SHOTS_DIR", "DECKHAND_AGY_ACP", "DECKHAND_AGY_FIRST", "DECKHAND_COPILOT_SESSION",  # the CLIs' transport & harness hook guards
    "DECKHAND_GUI_LAUNCH", "DECKHAND_CEF_SHARED_TEXTURE",  # the user's workarounds
    "DECKHAND_NO_CEF",  # =1: the window opens no browser tabs (window/src/surfaces.rs); build.sh's own switch too
    "_DECKHAND_RESPONSIBLE",  # the holder's own TCC re-exec marker (src/holder/sys_darwin.odin; check-release-build.sh)
    "DECKHAND_STATUSLINE_DEPTH",  # deckhand statusline's own guard against running itself again (statusline.odin)
    "DECKHAND_STATUSLINE_USER",  # a Claude tab's own status line command from its start, run when Deckhand does not answer (usage_claude.odin)
    # their old names, read after the new ones (src/core/env_names.odin: the rename's fallback)
    "PI_DESK_SOCKET", "PI_DESK_TOKEN", "PI_DESK_CLAUDE_TOKEN", "PI_DESK_SHOTS_DIR",
    "PI_DESK_GUI_LAUNCH", "PI_DESK_CEF_SHARED_TEXTURE",
}
# Test and development knobs read outside hook_env, each compiled out of release builds where it
# is read (the check on the release binary forbids the name too).
HOOK_ONLY = {
    "DECKHAND_TEST_HURRY": "crates/deckhand-cli/src/edge.rs",  # cfg!(debug_assertions)
    "DECKHAND_CEF_SPARE": "src/native/cef_macos.m",  # #ifndef DH_RELEASE
    "DECKHAND_CEF_NETLOG": "src/native/cef_macos.m",  # #ifndef DH_RELEASE
    "DECKHAND_HOLDER_HOOKS": "src/holder/keeper.odin",  # when TEST_HOOKS (holder)
    "DECKHAND_SCRIPT_FAIL_FAST": "window/src/autotest.rs",  # mod autotest: feature test-hooks
    "DECKHAND_SCRIPT_STEP": "window/src/autotest.rs",  # mod autotest: feature test-hooks
}
# Rust reads that name no literal, each reviewed: (file, what is read) -> why. One that is no
# longer there fails too.
RUST_OK = {
    ("crates/deckhand-client/src/place.rs", "SOCKET"): "deckhand_protocol::environment::SOCKET (DECKHAND_SOCKET)",
    ("crates/deckhand-client/src/place.rs", "TOKEN"): "deckhand_protocol::environment::TOKEN (DECKHAND_TOKEN)",
    ("crates/deckhand-cli/src/edge.rs", "deckhand_client::SOCKET"): "DECKHAND_SOCKET, re-exported from deckhand_protocol",
    ("crates/deckhand-cli/src/edge.rs", "deckhand_client::TOKEN"): "DECKHAND_TOKEN, re-exported from deckhand_protocol",
    ("crates/deckhand-cli/src/statusline.rs", "DEPTH"): "DECKHAND_STATUSLINE_DEPTH, its recursion guard",
    ("crates/deckhand-serve/src/serve.rs", "vars_os"): "began_with: initial environment for child programs",
    ("crates/deckhand-holder/src/world/responsible.rs", "_NSGetEnviron"): "passed on to posix_spawn whole when re-executing",
    ("window/crates/deckhand-core-client/src/env.rs", "key"): "Env::get itself: its callers are checked here",
    ("window/crates/deckhand-core-client/src/env.rs", "vars_os"): "Env::all: handed on to a child whole",
    ("window/crates/deckhand-core-client/src/login_env.rs", "vars_os"): "of_this_process: all that a start from the Dock is compared with",
    ("window/crates/deckhand-core-client/src/login_env.rs", "name"): "usual_folders: HOME and pi's folder, by literals below it",
    ("window/crates/deckhand-editor/src/local_images.rs", "name"): "HOME and the agents' folders, by literals below it",
    ("window/src/surfaces.rs", "name"): "hook: only with TEST_HOOKS",
}
# A read whose argument is not a literal is allowed only with a marker comment on its line,
# `// env-read-ok: <why>` (each reviewed: hook_env itself, a loop over a literal list, a wrapper
# whose callers are checked here).
MARKER = "env-read-ok:"
# the shipped pi integration: what it reads of Deckhand's (deckhandEnv / envToken; the PI_KIT_*
# names are Deckhand's too: what it sets for pi tabs and jobs, and the shell's knobs)
TS_KNOWN = {
    "DECKHAND_SOCKET", "DECKHAND_TOKEN", "DECKHAND_CONTROL_TOKEN", "DECKHAND_SHOTS_DIR",
    "DECKHAND_JOB", "DECKHAND_RUN_DIR", "DECKHAND_NO_TOOLS",
    "DECKHAND_WORKER_BRIEF_FILE",
    "DECKHAND_SCRATCH",  # written, not read: a session's scratch folder, for its shells (guardrails.ts)
    "DECKHAND_TOOLS_OFF",  # launch-specific tool ids or ["*"] on catalog read failure; stripped by adoptEnv
    "DECKHAND_AGY_MANAGED_ONLY",  # managed-only opt-in for Antigravity profiles; stripped by adoptEnv
    "DECKHAND_PI_SKILL_DIRS",  # core-checked explicit profile and discovery mounts, stripped by adoptEnv
    "DECKHAND_PI_DIR",  # the folder Deckhand passed its -e paths in (core/current: lib/integration-dir.ts)
    "PI_CODING_AGENT_DIR", "PI_KIT_NOTES_DIR", "PI_KIT_READONLY", "PI_SUBAGENT_CHILD",
    "PI_SUBAGENT_RUNNER_PID",  # pi-subagents' own: its async runner's pid, which tells a real child from a process one starts (subagent-child.ts)
    "PI_SUBAGENTS_TEMP_ROOT",
    "PI_SUBAGENT_EXTRA_AGENT_DIRS",  # pi-subagents' own: more agent folders, read to know the agent names it already has (agents.ts)
    "PI_KIT_SHELL_LOG_CAP", "PI_KIT_SHELL_CHECKIN_MS",
    "SSH_AUTH_SOCK",  # the user's ssh agent: its socket stays in reach of a confined command (confine.ts)
}

# the name is the first argument, or the second (env_lookup's list, the _buf variants' buffer first)
CALL = re.compile(r"\b(?:os\.|c\.|posix\.)?(get_env|lookup_env|getenv)(?:_alloc)?\s*\(\s*([^,)]*)|\b(env_lookup|get_env_buf|lookup_env_buf)\s*\([^,]*,\s*([^,)]*)")
# (optional chaining too: process?.env?.NAME, process.env?.["NAME"])
TS_CALL = re.compile(r"\b(deckhandEnv|envToken)\s*\(\s*([^,)]*)|process\s*\??\.\s*env\s*\??\.\s*([A-Za-z_][A-Za-z0-9_]*)|process\s*\??\.\s*env\s*(?:\?\.)?\[\s*([^\]]*)\]")
# process.env as a whole (or process["env"], globalThis.process.env): an alias, a spread, a
# destructuring, Object.keys... (what TS_CALL takes is left out: `.NAME` and `[...]`)
TS_WHOLE = re.compile(r"\bprocess\s*(?:\??\.\s*env\b(?!\s*(?:\??\.\s*[A-Za-z_]|(?:\?\.)?\[))|\[\s*[\"'`]env[\"'`]\s*\])")
# process itself as a value (strings blanked first): `= process;`, `{ env } = process`,
# `(globalThis as any).process`; and an import or require of process or node:process
# (followed by what ends a value: text such as `process group` in a nested template is not one)
# (not a property of something else: opts.process, job.process ?? null; globalThis's is process)
TS_PROCESS = re.compile(r"(?:(?<![.\w$])|(?<=globalThis\.)|(?<=\)\.))process\b(?=\s*(?:[;,)}\]]|\n|$|as\b|\?(?!\.)|\|\||&&))")
TS_IMPORT = re.compile(r"(?:\bfrom|\brequire\s*\(|\bimport\s*\()\s*[\"'`](?:node:)?process[\"'`]")
# Objective-C: NSProcessInfo's environment dictionary (the word anywhere in code: its `]` may be on
# the next line), by a literal key only
OBJC_ENV = re.compile(r"\benvironment\b")
OBJC_KEY = re.compile(r"environment\s*\]?\s*(?:\[\s*|objectForKey:\s*)@\"([A-Za-z_][A-Za-z0-9_]*)\"")
# C and Objective-C: the environment as a whole, or a read the calls above don't check
C_WHOLE = re.compile(r"\b(?:environ|_?NSGetEnviron|secure_getenv)\b")
# Odin: the environment as a whole
# (os under any import name: os2.environ(; and the placeholders it expands from the environment)
ODIN_WHOLE = re.compile(r"\b\w+\.environ\s*\(|\breplace_environment_placeholders\s*\(")
# Rust: a read by name, the environment as a whole (vars), or either as a value (no parenthesis);
# Env::get (deckhand-core-client/src/env.rs) by the name every caller gives it
# (over a whole file: any space may be a line break)
RUST_READ = re.compile(r"\benv\s*::\s*(vars?(?:_os)?)\b(?:\s*\(\s*([^)]*)\))?|\b(option_env\s*!)\s*[(\[{]\s*([^)\]}]*)[)\]}]|\b(env\s*\.\s*get)\s*\(\s*([^)]*)\)")
RUST_OTHER = re.compile(r"\buse\s+std\s*::\s*env\s*::\s*(?:vars?\b|var_os\b|vars_os\b|\{[^}]*\bvars?(?:_os)?\b)|\b(?:secure_)?getenv\b|\benviron\b|\b_?NSGetEnviron\b")
# the panels: any way to an environment a JavaScript runtime has
PANEL_ENV = re.compile(r"\b(?:process\s*(?:\?\.|\.|\[)|(?:Bun|Deno)\s*\??\.\s*env\b|import\.meta\.env\b)")
LIT = re.compile(r'^"([A-Za-z_][A-Za-z0-9_]*)"$')
IDENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
# a constant's name (FOO, pkg.FOO): on a marked line, refused unless resolved or named by the marker
UPPER = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*\.)?_?[A-Z][A-Z0-9_]*$")
NAMED = re.compile(r"\b_?[A-Z][A-Z0-9_]*[A-Z0-9]\b")
# same-file string constants (one per line, at any indent): Odin's `X :: "NAME"`, TypeScript's
# `const X = "NAME"` (export, `as const` too); Odin's typed `X : string : "NAME"` too
ODIN_CONST = re.compile(r'^\s*([A-Za-z_][A-Za-z0-9_]*)\s*:\s*(?:string\s*)?:\s*"([A-Za-z_][A-Za-z0-9_]*)"\s*(?://.*)?$')
TS_CONST = re.compile(r'^\s*(?:export\s+)?const\s+([A-Za-z_$][A-Za-z0-9_$]*)\s*(?::\s*string\s*)?=\s*["\'`]([A-Za-z_][A-Za-z0-9_]*)["\'`]\s*(?:as\s+const\s*)?;?\s*(?://.*)?$')


def constants(lines, pattern):
    """name -> value of the file's string constants; a name defined twice (shadowed in another
    scope, perhaps) is left out: it could be either."""
    out, twice = {}, set()
    for line in lines:
        m = pattern.match(line)
        if not m:
            continue
        if m.group(1) in out and out[m.group(1)] != m.group(2):
            twice.add(m.group(1))
        out[m.group(1)] = m.group(2)
    for k in twice:
        del out[k]
    return out


def sources():
    for base, pats in (("src", ("*.odin", "*.m", "*.c", "*.h", "*.inc")), ("tools", ("*.odin",))):
        for pat in pats:
            for p in sorted((ROOT / base).rglob(pat)):
                if p.name.endswith("_test.odin") or "/tests/" in str(p):
                    continue
                yield p


def rust_sources():
    for p in sorted((ROOT / "crates").glob("*/src/**/*.rs")):
        if not {"tests", "proofs", "tests.rs", "proofs.rs"}.intersection(p.relative_to(ROOT).parts):
            yield p
    for base in ("window/src", "window/crates"):
        for p in sorted((ROOT / base).rglob("*.rs")):
            parts = p.relative_to(ROOT / base).parts
            if "vendor" not in parts and "tests" not in parts and p.name != "build.rs":
                yield p


def without_tests(code, bare):
    """rust_code's two texts with each `#[cfg(test)] mod NAME { ... }` at the top level blanked."""
    lines, bares = code.split("\n"), bare.split("\n")
    inside = False
    for i, line in enumerate(bares):
        if line.startswith("#[cfg(test)]") and i + 1 < len(bares) and re.match(r"mod \w+ \{", bares[i + 1]):
            inside = True
        if inside:
            lines[i] = bares[i] = ""
            inside = line.rstrip() != "}"
    return "\n".join(lines), "\n".join(bares)


def blank(out, a, b):
    """out[a:b] as spaces, its line breaks kept: positions and line numbers still match."""
    for i in range(a, min(b, len(out))):
        if out[i] != "\n":
            out[i] = " "


RUST_TOKEN = re.compile(r"""//|/\*|\b[bc]?r(#*)"|["']""")  # where a comment or a literal may start
RUST_BLOCK = re.compile(r"/\*|\*/")
RUST_CHAR = re.compile(r"'(?:\\(?:u\{[^}]*\}|x..|.)|[^\\'])'", re.S)


def rust_code(text):
    """(code, bare) of a Rust file, both as long as it: its comments blanked (block comments nest),
    and in bare its strings' contents too. None: a string or a comment that does not end."""
    code, bare = list(text), list(text)
    i, n = 0, len(text)
    while token := RUST_TOKEN.search(text, i):
        i = start = token.start()
        if token.group(0) == "//":
            i = text.find("\n", i)
            i = n if i < 0 else i
            blank(code, start, i)
            blank(bare, start, i)
        elif token.group(0) == "/*":
            depth, i = 1, i + 2
            while depth:
                m = RUST_BLOCK.search(text, i)
                if not m:
                    return None
                depth += 1 if m.group(0) == "/*" else -1
                i = m.end()
            blank(code, start, i)
            blank(bare, start, i)
        elif token.group(1) is not None:  # r"...", r#"..."#
            end = text.find('"' + token.group(1), token.end())
            if end < 0:
                return None
            blank(bare, token.end(), end)
            i = end + 1 + len(token.group(1))
        elif text[i] == '"':
            i += 1
            while i < n and text[i] != '"':
                i += 2 if text[i] == "\\" else 1
            if i >= n:
                return None
            blank(bare, start + 1, i)
            i += 1
        elif m := RUST_CHAR.match(text, i):
            i = m.end()
            blank(bare, start + 1, i - 1)
        else:  # a lifetime
            i += 1
    return "".join(code), "".join(bare)


JS_TOKEN = re.compile(r"""["'`/{}]""")  # where a comment, a literal or a brace is
JS_TEMPLATE = re.compile(r"`|\$\{|\\")
JS_REGEX = re.compile(r"/(?![*/])(?:\\.|\[(?:\\.|[^\]\\\n])*\]|[^/\\\[\n])+/")
# what a / after it starts a regular expression, not a division
JS_BEFORE_REGEX = re.compile(r"(?:^|[(,=:\[!&|?{;+\-*%~^<>]|(?<![\w$.])(?:return|typeof|case|in|of|delete|void|throw|else|do|yield|await))\s*$")


def js_code(text):
    """(code, bare, notes) of a JavaScript or TypeScript file, all as long as it: its comments
    blanked; in bare the contents of its strings, regular expressions and templates too, but not a
    template's ${...}, which is code (braces, strings and templates in it nest); and its // comments
    alone. None: a template, a brace or a comment that does not end."""
    code, bare, notes = list(text), list(text), list(text)
    blank(notes, 0, len(text))
    inside = []  # what is open here: "`" a template, "$" its ${, "{" a brace
    i, n = 0, len(text)
    while token := (JS_TEMPLATE if inside and inside[-1] == "`" else JS_TOKEN).search(text, i):
        if inside and inside[-1] == "`":
            blank(bare, i, token.start())
            i = token.end()
            if token.group(0) == "`":
                inside.pop()
            elif token.group(0) == "${":
                inside.append("$")
            else:  # an escape
                blank(bare, i - 1, i + 1)
                i += 1
            continue
        i = start = token.start()
        ch = token.group(0)
        if text.startswith("//", i):
            i = text.find("\n", i)
            i = n if i < 0 else i
            notes[start:i] = text[start:i]
            blank(code, start, i)
            blank(bare, start, i)
        elif text.startswith("/*", i):
            i = text.find("*/", i + 2) + 2
            if i < 2:
                return None
            blank(code, start, i)
            blank(bare, start, i)
        elif ch in "\"'":
            i += 1
            while i < n and text[i] not in (ch, "\n"):  # (a line's end ends it: it is not a template)
                i += 2 if text[i] == "\\" else 1
            blank(bare, start + 1, i)
            i += 1
        elif ch == "/" and (m := JS_REGEX.match(text, i)) and JS_BEFORE_REGEX.search("".join(bare[max(0, i - 200):i])):
            i = m.end()
            blank(bare, start + 1, i - 1)
        else:
            if ch in "`{":
                inside.append(ch)
            elif ch == "}":
                if not inside:
                    return None
                inside.pop()
            i += 1
    return None if inside else ("".join(code), "".join(bare), "".join(notes))


def split_comment(line, quotes):
    """(code, comment): the line cut at its first // outside a string (quotes: the string quote
    characters of the language; a backtick string has no escapes)."""
    q = None
    i = 0
    while i < len(line):
        ch = line[i]
        if q:
            if ch == "\\" and q != "`":
                i += 2
                continue
            if ch == q:
                q = None
        elif ch in quotes:
            q = ch
        elif line.startswith("//", i):
            return line[:i], line[i:]
        i += 1
    return line, ""


def strip_blocks(lines, quotes):
    """The lines with /* ... */ comments blanked (they may span lines), strings kept."""
    out, inside = [], False
    for line in lines:
        b, q, i = [], None, 0
        while i < len(line):
            if inside:
                if line.startswith("*/", i):
                    inside = False
                    i += 2
                else:
                    i += 1
                continue
            ch = line[i]
            if q:
                b.append(ch)
                if ch == "\\" and q != "`" and i + 1 < len(line):
                    b.append(line[i + 1])
                    i += 2
                    continue
                if ch == q:
                    q = None
            elif ch in quotes:
                q = ch
                b.append(ch)
            elif line.startswith("//", i):
                b.append(line[i:])
                break
            elif line.startswith("/*", i):
                inside = True
                i += 2
                continue
            else:
                b.append(ch)
            i += 1
        out.append("".join(b))
    return out


DECL = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*\s*:")


def blank_strings(code, quotes):
    """code with its string literals' contents blanked (same length: positions still match)."""
    out, q, i = list(code), None, 0
    while i < len(code):
        ch = code[i]
        if q:
            if ch == "\\" and q != "`" and i + 1 < len(code):
                out[i] = out[i + 1] = " "
                i += 2
                continue
            if ch == q:
                q = None
            else:
                out[i] = " "
        elif ch in quotes:
            q = ch
        i += 1
    return "".join(out)


def marker_vouches(arg, comment, known):
    """On a marked line, a name that is not a literal and not a same-file constant: a lower-case
    one (a wrapper's parameter, a loop over a literal list) is the marker's to explain; a
    constant's name (UPPER) only when the marker names the value it holds, a known one."""
    if not UPPER.match(arg):
        return True
    named = [w for w in NAMED.findall(comment[comment.find(MARKER) + len(MARKER):]) if w != arg.split(".")[-1]]
    return any(w in known for w in named)


def line_of(text, m):
    return text.count("\n", 0, m.start()) + 1


def main():
    bad = []
    for p in sources():
        rel = str(p.relative_to(ROOT))
        lines = strip_blocks(p.read_text(errors="replace").splitlines(), "\"'`" if p.suffix == ".odin" else "\"'")
        consts = constants(lines, ODIN_CONST) if p.suffix == ".odin" else {}
        for n, line in enumerate(lines, 1):
            code, comment = split_comment(line, "\"'`")
            marked = MARKER in comment
            bc = blank_strings(code, "\"'`" if p.suffix == ".odin" else "\"'")
            if p.suffix == ".m":
                for m in OBJC_ENV.finditer(bc):
                    k = OBJC_KEY.match(code, m.start())
                    if k is None:
                        if not marked:
                            bad.append(f"{rel}:{n}: NSProcessInfo environment: read by a literal key (@\"NAME\") only (or mark the line: // {MARKER} why)")
                    elif k.group(1) not in KNOWN and HOOK_ONLY.get(k.group(1)) != rel:
                        bad.append(f"{rel}:{n}: environment[@\"{k.group(1)}\"]: not a known variable (a test knob? read it with hook_env)")
            if p.suffix != ".odin" and not marked:
                for m in C_WHOLE.finditer(bc):
                    bad.append(f"{rel}:{n}: {m.group(0)}: the environment as a whole, or a read this check can't follow (or mark the line: // {MARKER} why)")
            if p.suffix == ".odin" and not marked and ODIN_WHOLE.search(bc):
                bad.append(f"{rel}:{n}: {ODIN_WHOLE.search(bc).group(0).strip()}: the environment as a whole: read a variable by name (or mark the line: // {MARKER} why)")
            for m in CALL.finditer(code):
                fn, arg = (m.group(1), m.group(2)) if m.group(1) else (m.group(3), m.group(4))
                arg = arg.strip()
                if arg == "" or DECL.match(arg):
                    # a declaration (proc(k: string)) says no name; else the name is on another
                    # line, where it can't be checked
                    if "proc" in code:
                        continue
                    bad.append(f"{rel}:{n}: {fn}(: the name is not on the call's line")
                    continue
                lit = LIT.match(arg)
                if not lit and IDENT.match(arg) and arg in consts:
                    lit = re.match(r"(.*)", consts[arg])  # a constant: its value is the name read
                if lit:
                    name = lit.group(1)
                    if name in KNOWN:
                        continue
                    if HOOK_ONLY.get(name) == rel:
                        continue
                    bad.append(f"{rel}:{n}: {fn}(\"{name}\"): not a known variable (a test knob? read it with hook_env)")
                elif not marked:
                    bad.append(f"{rel}:{n}: {fn}({arg}): the name is not a string literal (or mark the line: // {MARKER} why)")
                elif not marker_vouches(arg, comment, KNOWN):
                    bad.append(f"{rel}:{n}: {fn}({arg}): a constant not defined once in this file: the marker must name its value (// {MARKER} NAME)")
    for p in sorted((ROOT / "integrations").rglob("*.ts")):
        if "/test/" in str(p) or "node_modules" in str(p) or p.name.endswith(".test.ts"):
            continue
        rel = str(p.relative_to(ROOT))
        read = js_code(p.read_text(errors="replace"))
        if read is None:
            bad.append(f"{rel}:1: this check cannot follow its templates, braces or comments to the end")
            continue
        full_code, full_bare, full_comment = read
        codes, comments = full_code.split("\n"), full_comment.split("\n")
        consts = constants(codes, TS_CONST)
        for m in TS_WHOLE.finditer(full_code):
            if full_bare[m.start()] != full_code[m.start()]:
                continue
            n = line_of(full_code, m)
            if MARKER not in comments[n - 1]:
                bad.append(f"{rel}:{n}: process.env as a whole (an alias, spread, destructuring or listing): read it by name, process.env.NAME (or mark the line: // {MARKER} why)")
        for pat, src in ((TS_PROCESS, full_bare), (TS_IMPORT, full_code)):
            for m in pat.finditer(src):
                if full_bare[m.start()] != full_code[m.start()]:
                    continue
                n = line_of(src, m)
                if MARKER not in comments[n - 1]:
                    bad.append(f"{rel}:{n}: process itself (an alias, a destructuring, an import): read process.env.NAME (or mark the line: // {MARKER} why)")
        for m in TS_CALL.finditer(full_bare):
            n = line_of(full_bare, m)
            code, comment = codes[n - 1], comments[n - 1]
            marked = MARKER in comment
            arg = (full_code[m.start(2):m.end(2)] if m.group(2) is not None else full_code[m.start(4):m.end(4)] if m.group(4) is not None else "").strip()
            name = m.group(3)
            if name is None:
                if arg == "" or DECL.match(arg):
                    if "function" in code or "=>" in code:
                        continue  # declarations
                    bad.append(f"{rel}:{n}: env read: the name is not on the call's line")
                    continue
                lit = re.match(r'^["\'`]([A-Za-z_][A-Za-z0-9_]*)["\'`]$', arg)
                if not lit and IDENT.match(arg) and arg in consts:
                    lit = re.match(r"(.*)", consts[arg])  # a constant: its value is the name read
                if not lit:
                    if marked and marker_vouches(arg, comment, TS_KNOWN):
                        continue
                    if marked:
                        bad.append(f"{rel}:{n}: env read ({arg}): a constant not defined once in this file: the marker must name its value (// {MARKER} NAME)")
                        continue
                    bad.append(f"{rel}:{n}: env read ({arg}): the name is not a string literal (or mark the line: // {MARKER} why)")
                    continue
                name = lit.group(1)
            if name not in TS_KNOWN:
                bad.append(f"{rel}:{n}: env read {name}: not a known variable (a test knob in shipped code?)")
    rust_ok = set()
    words = set()
    for p in rust_sources():
        rel = str(p.relative_to(ROOT))
        read = rust_code(p.read_text())
        if read is None:
            bad.append(f"{rel}:1: this check cannot follow its strings or comments to the end")
            continue
        code, bc = without_tests(*read)
        if sys.argv[1:] == ["--rust-words"] and rel.startswith("crates/"):
            words.update(re.findall(r'"([A-Za-z][A-Za-z0-9_]+)"', code))
        for m in RUST_OTHER.finditer(bc):
            if (rel, m.group(0)) in RUST_OK:
                rust_ok.add((rel, m.group(0)))
                continue
            bad.append(f"{rel}:{line_of(bc, m)}: {' '.join(m.group(0).split())}: read it as std::env::var(\"NAME\"), which this check follows")
        for m in RUST_READ.finditer(bc):
            n = line_of(bc, m)
            fn = re.sub(r"\s", "", m.group(1) or m.group(3) or m.group(5))
            raw_arg = (
                code[m.start(2):m.end(2)] if m.group(2) is not None
                else code[m.start(4):m.end(4)] if m.group(4) is not None
                else code[m.start(6):m.end(6)] if m.group(6) is not None
                else ""
            )
            arg = raw_arg.strip().removesuffix(",").rstrip()
            lit = LIT.match(arg)
            if lit:
                if fn == "option_env!" and lit.group(1) == "DECKHAND_VERSION":
                    continue  # baked into the core and CLI at build time, never read at runtime
                if lit.group(1) not in KNOWN and HOOK_ONLY.get(lit.group(1)) != rel:
                    bad.append(f"{rel}:{n}: {fn}(\"{lit.group(1)}\"): not a known variable (a test knob? read it with Env::hook)")
            elif (rel, arg or fn) in RUST_OK:
                rust_ok.add((rel, arg or fn))
            else:
                bad.append(f"{rel}:{n}: {fn}({arg}): the name is not a string literal (or list it in RUST_OK, with why)")
    for rel, what in RUST_OK:
        if (rel, what) not in rust_ok and (ROOT / rel).exists():
            bad.append(f"scripts/check-env-reads.py: RUST_OK lists {what} in {rel}, which no longer reads it")
    for p in sorted((ROOT / "window/defaults").rglob("*.[jt]s")):
        if p.name.endswith(".test.ts") or "node_modules" in p.parts:
            continue
        read = js_code(p.read_text())
        if read is None:
            bad.append(f"{p.relative_to(ROOT)}:1: this check cannot follow its templates, braces or comments to the end")
            continue
        for m in PANEL_ENV.finditer(read[1]):
            bad.append(f"{p.relative_to(ROOT)}:{line_of(read[1], m)}: a panel reads no environment")
    for b in bad:
        print("check-env-reads:", b, file=sys.stderr)
    if bad:
        return 1
    if sys.argv[1:] == ["--rust-words"]:
        print(*sorted(words), sep="\n")
    else:
        print("check-env-reads: every environment read names a known variable")
    return 0


if __name__ == "__main__":
    sys.exit(main())

#!/usr/bin/env python3
"""What v1 does, read from its source, for the parity list (docs/plans/rust-core-rewrite.md §5).

Writes docs/plans/v1-inventory.json: one item for every command, event, setting, store, tool, limit,
text, test, scene and guide block found in v1; and beside it docs/plans/v1-logic.json: one for every
procedure that decides something. scripts/check-parity.py compares both with
docs/plans/rust-core-parity.toml, and with v1's source again while there is one. This file is apart
from the check because it goes with v1's source (W6-D); the inventory it wrote stays.

  parity_inventory.py --source DIR            write the inventory
  parity_inventory.py --source DIR --counts   items per kind, beside a second count made another way

An item is {id, kind, where, text}. The id holds no line number, so an unrelated edit moves nothing;
`text` holds what a user or an agent would notice when it changes. The rules, in order:

* Nothing is left out because it looks internal. A reader decides that in the parity file, in the open.
* A pattern that finds too little is worse than one that finds too much, so each kind has a floor
  (FLOORS) and most have a second count (second_counts) that shares no code with the first.
* Every platform's code counts: a `when ODIN_OS` or `cfg` block is read like any other.
"""
import argparse
import ast
import bisect
import hashlib
import json
import pathlib
import re
import subprocess
import sys

REPO = pathlib.Path(__file__).resolve().parent.parent
OUT = REPO / "docs/plans/v1-inventory.json"
LOGIC = "v1-logic.json"  # beside it: as large as the rest, and read by another kind of reader

# Fewer than this means that a pattern broke, not that v1 shrank: about nine tenths of what was there
# at v0.32.0, the last v1 release. Lower one only after reading why.
FLOORS = {
    "acp_method": 16, "agent_profile": 7, "agent_tool": 95, "authority": 477, "caller_kind": 43, "clamp": 605,
    "cli_kind": 20, "cmd_part": 126, "command": 421, "command_field": 828, "component": 73, "confirm": 56, "control": 1230,
    "default": 36, "default_arg": 1051, "doc": 1167, "env": 117, "event": 13, "extension": 12, "flag": 160, "formal": 8,
    "gateway_rule": 23, "guide": 1411, "harness_hook": 18, "hook": 34, "json_key": 1878, "limit": 1939, "logic": 5664,
    "look": 4, "manual": 27, "menu_item": 136, "message": 2924, "mod_api": 33, "mod_capability": 8, "mod_command": 135,
    "mod_example": 4, "mod_key": 29, "native": 76, "notice": 191, "panel": 13, "pi_command": 4,
    "pi_event": 120, "pill": 150, "program": 281, "prompt": 4, "protocol_doc": 701, "reply_field": 2120, "scene": 99,
    "scene_step": 80, "setting": 63, "settings_page": 77, "shortcut": 72, "skill": 7, "slot": 7, "state_field": 558,
    "state_section": 18, "store": 432, "table": 116, "test_hook": 46, "test_js": 1124, "test_odin": 1953, "test_py": 33,
    "test_rust": 982, "test_shell": 268, "timer": 208, "unit_file": 84, "view_selector": 19, "web_client": 50,
    "web_code": 5, "web_header": 14, "web_route": 10, "window_action": 258, "window_flag": 10, "window_key": 27,
    "window_message": 39, "window_op": 25, "window_own_action": 205, "word": 402,
}


# ---- reading source ----------------------------------------------------------------------------

class Source:
    """One file: its text, the code without comments and literals (same offsets), and the literals."""

    def __init__(self, root, path):
        self.path = path.relative_to(root).as_posix()
        self._pairs = self._scopes = None
        self.text = path.read_text(encoding="utf-8", errors="replace")
        self._lines = [m.end() for m in re.finditer("\n", self.text)]
        self.lang = {".odin": "odin", ".rs": "rust", ".c": "odin", ".m": "odin"}.get(path.suffix, "js")
        self.code, self.literals, self.plain = mask(self.text, self.lang)
        self.all_code, self.all_literals = self.code, self.literals
        if self.lang == "rust":  # its unit tests live in the file they test
            for m in re.finditer(r"#\[cfg\((?:all\()?test\b[^\]]*\]\s*(?:#\[[^\]]*\]\s*)*(?:pub\s+)?mod\s+\w+\s*\{", self.code):
                a, b = m.end(), self.pairs.get(m.end() - 1, m.end())
                self.code = self.code[:a] + re.sub(r"[^\n]", " ", self.code[a:b]) + self.code[b:]
                self.literals = [x for x in self.literals if not a <= x[0] < b]

    def line(self, at):
        return bisect.bisect_right(self._lines, at) + 1

    def where(self, at):
        return f"{self.path}:{self.line(at)}"

    @property
    def pairs(self):
        """Each opening bracket's closing one."""
        if self._pairs is None:
            self._pairs, stack = {}, []
            for m in re.finditer(r"[()\[\]{}]", self.all_code):
                if m.group() in "([{":
                    stack.append(m.start())
                elif stack:
                    self._pairs[stack.pop()] = m.start()
        return self._pairs

    def inside(self, at):
        """The text between the bracket at `at` and its other half."""
        return self.text[at + 1:self.pairs.get(at, at + 1)]

    @property
    def scopes(self):
        """(start, end, name) of each named function and top-level declaration."""
        if self._scopes is None:
            self._scopes = sorted(self._find_scopes())
        return self._scopes

    def _find_scopes(self):
        if self.lang == "odin":
            # a declaration in the first column, or one tab in when a `when` block holds it
            for m in re.finditer(r"^(\t?)([A-Za-z_]\w*)\s*:(?::|[^:=\n]*[:=])", self.code, re.M):
                if m.group(1) and not self._in_when(m.start()):
                    continue
                yield m.start(), self._block_end(m.end(), m.start()), m.group(2)
            return
        if self.lang == "rust":
            decl = r"\b(?:fn|struct|enum|trait|macro_rules!|const|static)\s+([A-Za-z_]\w*)"
        else:
            decl = (r"\bfunction\s*\*?\s*([A-Za-z_$][\w$]*)|\b(?:const|let|var|class|interface|type|enum)\s+([A-Za-z_$][\w$]*)"
                    r"|^[ \t]+(?:async\s+)?(?!if\b|for\b|while\b|switch\b|catch\b|return\b)([A-Za-z_$][\w$]*)\s*\([^()\n]*\)\s*(?::[^{\n]*)?\{")
        for m in re.finditer(decl, self.code, re.M):
            yield m.start(), self._block_end(m.end(), m.start()), next(g for g in m.groups() if g)

    def _in_when(self, at):
        """Whether the last first-column line before `at` opens a `when` block."""
        for m in reversed(list(re.finditer(r"^(\S[^\n]*)$", self.code[:at], re.M))):
            if m.group(1).startswith("}") and not re.match(r"\}\s*else\b", m.group(1)):
                return False
            if not m.group(1).startswith(("@", "//", "}")):
                return m.group(1).startswith("when")
        return False

    def _block_end(self, at, start):
        """Where what starts here ends: its body's closing brace, or the end of its line."""
        i, end = at, len(self.code)
        while i < end:
            c = self.code[i]
            if c in "([{":
                close = self.pairs.get(i, i)
                if c == "{" and re.match(r"\s*(?:$|[^\s,)\-:=>])", self.code[close + 1:close + 40] + "\n") and i > start:
                    return close
                i = close
            elif c == "\n":
                # a body can follow on the next line only after an open expression
                if not re.search(r"(?:[=,(>|&]|->[^\n]*|where[^\n]*)\s*$", self.code[start:i]):
                    return i
            elif c == ";":
                return i
            i += 1
        return end

    def scope(self, at):
        """The innermost named thing around `at`."""
        i = bisect.bisect_right(self.scopes, (at, 1 << 60, ""))
        for start, end, name in reversed(self.scopes[max(0, i - 400):i]):
            if start <= at <= end:
                return name
        return "-"

    def call(self, at):
        """The function whose argument list holds `at` directly, or ''."""
        depth = 0
        for i in range(at - 1, max(0, at - 1500), -1):
            c = self.code[i]
            if c in ")]}":
                depth += 1
            elif c in "([{":
                if depth == 0:
                    if c != "(":
                        return ""
                    m = re.search(r"([\w.$!]+)\s*$", self.code[max(0, i - 80):i])
                    return m.group(1) if m else ""
                depth -= 1
        return ""


STRINGS = {
    "odin": r'"(?:[^"\\\n]|\\.)*"|`[^`]*`|\'(?:\\[^\n][^\'\n]*|[^\\\'\n])\'|//[^\n]*|/\*|\*/',
    "rust": r'b?r(#*)".*?"\1|b?"(?:[^"\\]|\\.)*"|b?\'(?:\\[^\n][^\'\n]*|[^\\\'\n])\'|//[^\n]*|/\*|\*/',
    "js": r'"(?:[^"\\\n]|\\.)*"|\'(?:[^\'\\\n]|\\.)*\'|`|//[^\n]*|/\*.*?\*/|/(?![/*])(?:[^/\\\n\[]|\\.|\[(?:[^\]\\\n]|\\.)*\])+/',
}


def mask(text, lang):
    """The code with comments and literals blanked out (newlines kept), [(start, end, value)] of the
    literals, and the text with only its comments blanked out."""
    out, literals, plain = list(text), [], list(text)
    rx = re.compile(STRINGS[lang], re.S)

    def blank(a, b):
        for i in range(a, b):
            if out[i] != "\n":
                out[i] = " "

    def comment_out(a, b):
        blank(a, b)
        plain[a:b] = out[a:b]

    i = depth = comment = 0
    while m := rx.search(text, i):
        a, b, s = m.start(), m.end(), m.group()
        if s in ("/*", "*/") and lang != "js":  # Odin's and Rust's nest
            if s == "/*":
                comment = a if depth == 0 else comment
                depth += 1
            elif depth:
                depth -= 1
                if depth == 0:
                    comment_out(comment, b)
            i = b
            continue
        if depth:
            i = a + 1 if s[0] in "\"'`" or s.startswith("//") else b
            continue
        if s.startswith("//") or s.startswith("/*"):
            comment_out(a, b)
        elif lang == "js" and s == "`":
            b = template_end(text, a)
            literals.append((a, b, text[a + 1:b - 1]))
            blank(a + 1, b - 1)
        elif lang == "js" and s[0] == "/":
            # a division unless something that cannot end a value comes first
            before = re.search(r"(\w+|\S)\s*$", text[max(0, a - 60):a])
            if before and not re.fullmatch(r"[(,=:\[!&|?{};+\-*%<>~^]|return|typeof|case|in|of|=>", before.group(1)):
                i = a + 1
                continue
            blank(a + 1, b - 1)
        else:
            q = re.search(r"[\"'`]", s).end()
            tail = len(m.group(1) or "") if lang == "rust" else 0
            if s.lstrip("b")[0] != "'" or lang == "js":
                literals.append((a, b, s[q:len(s) - 1 - tail]))
            blank(a + q, b - 1 - tail)
        i = b
    return "".join(out), literals, "".join(plain)


def template_end(text, a):
    """The end of the template literal that starts at `a`; ${...} may hold others."""
    i = a + 1
    while i < len(text):
        c = text[i]
        if c == "\\":
            i += 2
            continue
        if c == "`":
            return i + 1
        if text.startswith("${", i):
            depth, i = 1, i + 2
            while i < len(text) and depth:
                c = text[i]
                if c == "`":
                    i = template_end(text, i)
                    continue
                if c in "\"'":
                    m = re.compile(r"(?:[^\\\n%s]|\\.)*%s" % (c, c)).match(text, i + 1)
                    i = m.end() if m else i + 1
                    continue
                depth += {"{": 1, "}": -1}.get(c, 0)
                i += 1
            continue
        i += 1
    return len(text)


# ---- the inventory -----------------------------------------------------------------------------

class Inventory:
    def __init__(self, root):
        self.root = pathlib.Path(root)
        self.items, self._seen, self._sources, self._once = [], {}, {}, {}

    def add(self, kind, name, where, text):
        """One item. The same name twice in a file is told apart by its order there."""
        text = re.sub(r"\s+", " ", str(text)).strip()
        base = f"{kind}:{name}"
        n = self._seen[base] = self._seen.get(base, 0) + 1
        self.items.append({"id": base if n == 1 else f"{base}#{n}", "kind": kind, "where": where, "text": text})

    def once(self, kind, name, where, text=""):
        """An item found in several places: one row, all its places."""
        item = self._once.get((kind, name))
        if item is None:
            self.add(kind, name, where, text)
            self._once[kind, name] = self.items[-1]
        elif where.split(":")[0] not in item["where"]:
            item["where"] += ", " + where

    def files(self, *globs, tests=False):
        """The sources that match; without test files unless asked."""
        found = {p for g in globs for p in self.root.glob(g) if p.is_file()}
        out = []
        for p in sorted(found):
            rel = p.relative_to(self.root).as_posix()
            if re.search(r"/(vendor|node_modules|dist|build|target|\.git)/", "/" + rel):
                continue
            is_test = bool(re.search(r"_test\.\w+$|\.test\.\w+$|(^|/)tests?(/|\.rs$)|(^|/)autotest\.", rel))
            if is_test == tests or tests is None:
                if p not in self._sources:
                    self._sources[p] = Source(self.root, p)
                out.append(self._sources[p])
        return out

    def one(self, path):
        return self.files(path, tests=None)[0]

    def read(self, path):
        return (self.root / path).read_text(encoding="utf-8")


def slug(text, size=56):
    """Words of a text, for an id that says what it is."""
    s = re.sub(r"[^A-Za-z0-9]+", "-", re.sub(r"\\[ntr\"]|%[-+.\d]*[a-zA-Z]", " ", text)).strip("-").lower()
    return s[:size].strip("-") or hashlib.sha256(text.encode()).hexdigest()[:8]


def rows(src, name):
    """[(offset, text)] of the {...} rows of the table `name`, Odin's `.Key = {...}` ones with their key."""
    m = re.search(rf"^[ \t]*(?:pub )?(?:const |static )?{name}\b[^\n]*?[=:]=?\s*(?:#partial\s*)?(?:&?\[[^\n]*?\]\s*)?[\w.^\[\]]*\s*[{{\[]\s*$", src.code, re.M)
    if not m:
        raise SystemExit(f"parity_inventory: no table {name} in {src.path}")
    at = m.end() - 1
    while src.code[at] not in "{[":
        at -= 1
    end, out, i = src.pairs[at], [], at + 1
    while i < end:
        if src.code[i] in "{(":
            start = max(src.code.rfind(c, at, i) for c in ",{[(\n") + 1
            out.append((i, src.text[start:src.pairs[i] + 1].strip()))
            i = src.pairs[i]
        i += 1
    return out


def fields(row):
    """`name = value` pairs of an Odin row, strings without their quotes."""
    return {k: v.strip("`\"") for k, v in re.findall(r'(\w+)\s*=\s*("(?:[^"\\]|\\.)*"|`[^`]*`|\.\w+|\w+(?:\([^)]*\))?|\{.*?\}\}|\{[^{}]*\})', row)}


# ---- what v1 offers: commands, events, views, state ----------------------------------------------


def commands(inv):
    src = inv.one("src/core/command_table.odin")
    typed = {c["type"]: c for c in json.loads(inv.read("schema/released-v1.json"))["commands"]}
    for at, row in rows(src, "COMMAND_SPECS"):
        f = fields(row)
        args = " ".join(f"{a['name']}:{a.get('type', '')}{'' if a.get('required') else '?'}" for a in typed.get(f["type"], {}).get("args", []) if isinstance(a, dict))
        extra = [f"{k} {v.lstrip('.')}" for k, v in f.items() if k not in ("type", "args", "does", "who")]
        inv.add("command", f["type"], src.where(at), " | ".join(filter(None, [f"({f.get('args', '')})", f["does"], f"who {f['who'].lstrip('.')}", *extra, args and f"typed {args}"])))
    # a field's `cmd` tag holds what the table leaves out: its bound, its default, the names it takes,
    # who alone may send it, and what a log shows of it
    for src in inv.files("src/core/*.odin"):
        for m in re.finditer(r'(?:^\t|\{)(\w+(?:,\s*\w+)*)\s*:\s*([^\n`]*?)`cmd:"([^"`]*)"`,?([^\n]*)', src.text, re.M):
            for field in re.split(r",\s*", m.group(1)):
                inv.add("command_field", f"{src.scope(m.start(1))}.{field}", src.where(m.start(1)), f"{m.group(2)} | {m.group(3)} | {m.group(4).strip(' /}')}")


def protocol(inv):
    released = json.loads(inv.read("schema/released-v1.json"))
    for e in released["events"]:
        inv.add("event", e["event"], "schema/released-v1.json", " ".join(f"{f['name']}:{f['type']}" for f in e["fields"]))
    src = inv.one("src/core/window_hooks.odin")
    at = src.code.index("{", src.code.index("Window_Op :: enum"))
    for m in re.finditer(r"^\t([A-Z]\w*),([^\n]*)$", src.text[at:src.pairs[at]], re.M):
        if m.group(1) != "None":
            inv.add("window_op", m.group(1).lower(), src.where(at + m.start()), m.group(2).strip(" /"))
    for src in inv.files("src/core/*.odin", "src/corewire/*.odin"):
        for a, _, v in src.literals:
            if re.fullmatch(r"(window|state|view|doc|docs|term|terminal|hub|confirmation|bridge|pi|panel|tab|action_items|claude|app|web|mod|mods|file|image|page)\.[a-z_.]+", v) and not v.endswith((".md", ".toml", ".token")):
                inv.once("window_message", v, src.where(a), v)
    src = inv.one("src/core/ui_view.odin")
    for at, row in rows(src, "UI_VIEW_SELECTOR_DECLS"):
        words = re.findall(r'"([^"]*)"', row)
        inv.add("view_selector", words[0], src.where(at), f"bundled_only {'true' in row.split(',')[1]} | keys {' '.join(words[1:])}")
    # a selector the stream has beside the table's (view_stream.odin)
    src = inv.one("src/core/view_stream.odin")
    for a, _, v in src.literals:
        if v == "queued_answers":
            inv.once("view_selector", v, src.where(a), "sent beside the table's selectors")


def state(inv):
    """What state.subscribe carries: each section, and each field of State's types that is not skipped."""
    src = inv.one("src/core/state_wire.odin")
    for at, row in rows(src, "STATE_SECTIONS"):
        words = re.findall(r'"([^"]*)"', row)
        inv.add("state_section", words[0], src.where(at), "fields " + " ".join(words[1:]))
    for m in re.finditer(r'^SECTION_\w+\s*::\s*"(\w+:)"', src.text, re.M):
        inv.add("state_section", m.group(1) + "<id>", src.where(m.start()), "one per session or tab")
    skips = {tuple(re.findall(r'"([^"]*)"', row)[:2]) for _, row in rows(src, "STATE_WIRE_SKIPS")}
    structs = {}
    for f in inv.files("src/core/*.odin"):
        for m in re.finditer(r"^(\w+)\s*::\s*struct\s*(?:#\w+\s*)*\{", f.code, re.M):
            at = m.end() - 1
            structs[m.group(1)] = (f, at, f.code[at + 1:f.pairs[at]])
    todo, seen = ["State"], set()
    while todo:
        name = todo.pop()
        if name in seen or name not in structs:
            continue
        seen.add(name)
        f, at, body = structs[name]
        for m in re.finditer(r"^\t([a-z_]\w*(?:,\s*[a-z_]\w*)*)\s*:\s*([^\n=]+?),?[ \t]*$", body, re.M):
            for field in re.split(r",\s*", m.group(1)):
                if (name, field) in skips:
                    continue
                inv.add("state_field", f"{name}.{field}", f.where(at + 1 + m.start()), m.group(2))
                todo += re.findall(r"[A-Z]\w*", m.group(2))


# ---- settings, environment, stores -----------------------------------------------------------------


def settings(inv):
    src = inv.one("src/core/settings_registry.odin")
    for at, row in rows(src, "SETTINGS"):
        f = fields(row)
        inv.add("setting", f["id"], src.where(at), re.sub(r"^\{|\}$", "", row))
    # Every key of the files Deckhand keeps and of the answers it gives: a struct field with a name of
    # its own in JSON, or a key written by hand, whose line also says when it is left out (its default).
    for src in inv.files("src/core/*.odin", "src/holder/*.odin"):
        answers = re.search(r"/(?:ui_|\w+_wire|json_write|command|socket|window_|view_stream|atlas_overview|state_)", src.path)
        kind = "reply_field" if answers else "json_key"
        for m in re.finditer(r'^\t+(\w+)\s*:\s*([^\n`]*?)`json:"([^"`]+)"', src.text, re.M):
            inv.add(kind, f"{src.path}:{src.scope(m.start())}.{m.group(3).split(',')[0]}", src.where(m.start()), f"{m.group(1)}: {m.group(2)} {m.group(3)}")
        # `kv_str(&w, "key"`, `ks(&w, "key"`, `get_str(o, "key"`, `o["key"]`, and JSON text in a format
        for a, _, v in src.literals:
            line = src.text[src.text.rfind("\n", 0, a) + 1:src.text.find("\n", a)].strip()
            before = src.code[max(0, a - 60):a]
            keys = re.findall(r'\\?"([a-z][a-z0-9_]*)\\?"\s*:', v)
            if re.fullmatch(r"[a-z][a-z0-9_]{0,40}", v) and re.search(r"\w\[$|\b\w+\(&?[\w.]+(?:\.b)?, $", before) and not re.search(r"\b(?:env|has_prefix|has_suffix|contains|index|append|fmt\.\w+|expect\w*)\(", before.split("\n")[-1][-30:]):
                keys.append(v)
            for key in keys:
                inv.once(kind, f"{src.path}:{key}", src.where(a), line[:240])
    for src in inv.files("src/core/*.odin"):  # what is on or off until the user chooses
        for m in re.finditer(r"^\w*(?:DEFAULT|_default_on)\w*\s*:[:=]\s*[^\n]+", src.text, re.M):
            inv.add("default", f"{src.path}:{src.scope(m.start())}", src.where(m.start()), m.group())


ENV = re.compile(r"\b(?:DECKHAND|PI_DESK|PI_KIT|PI|CLAUDE|CODEX|COPILOT|GEMINI|AGY|XDG|GIT|NVM|FNM|SSH|CFFIXED|ENABLE)_[A-Z0-9_]+\b|\b(?:HOME|PATH|SHELL|TMPDIR|USER|LOGNAME|LANG|TERM|COLORTERM|TERM_PROGRAM|TERM_PROGRAM_VERSION|NO_COLOR|TERMINFO|NOTIFY_SOCKET)\b")


def environment(inv):
    """Every environment name in what ships, read or given to a child."""
    hooks = inv.one("src/core/test_hooks.odin")
    at = hooks.code.index("{", hooks.code.index("HOOK_ENV := [Hook]string"))
    test_only = set()
    for m in re.finditer(r'\.(\w+)\s*=\s*"(\w+)"', hooks.text[at:hooks.pairs[at]]):
        test_only.add(m.group(2))
        inv.add("test_hook", m.group(2), hooks.where(at + m.start()), "read only in builds with test hooks")
    for src in inv.files("src/**/*.odin", "tools/**/*.odin", "window/src/**/*.rs", "window/crates/*/src/**/*.rs", "integrations/**/*.ts", "integrations/**/*.mjs"):
        if src.path == "src/core/command_table.odin":
            continue
        for a, _, v in src.literals:
            for m in ENV.finditer(v):
                name = m.group()
                if src.lang == "js" and v[max(0, m.start() - 2):m.start()] == "${" and v[m.start() - 3:m.start() - 2] != "\\":
                    continue  # a constant of the script's, not of the environment
                if src.path.endswith(("env_names.odin", "core-client/src/env.rs")) and not name.startswith(("DECKHAND_", "PI_")):
                    name = "DECKHAND_" + name  # listed there without what they all start with
                if name in test_only or "." in name:
                    continue
                gives = re.match(re.escape(m.group()) + "=", v[m.start():])
                plain = v == m.group()
                if not (gives or plain or "$" + name in v or "\\${" + name in v or src.lang == "odin" and "${" + name in v):
                    continue  # named in a sentence
                inv.once("env", name, src.where(a), "given to a child" if gives else "read")
        if src.lang == "js":
            for m in re.finditer(r"\benv\.([A-Z][A-Z0-9_]+)", src.code):
                if m.group(1) not in test_only:
                    inv.once("env", m.group(1), src.where(m.start()), "read")
    for path in ("integrations/claude-code/bin/deckhand", "integrations/claude-code/bin/pi-desk", "integrations/copilot/hooks/hooks.json"):
        for m in re.finditer(r"\$\{?([A-Z][A-Z0-9_]+)", inv.read(path)):
            inv.once("env", m.group(1), path, "read")


FILE_NAME = re.compile(r"[\w.%~<>-]*\.(?:json|jsonl|db|md|toml|sock|lock|log|txt|tsv|plist|service|scope|djr|sig|zip|zst|gz|sh|pid|token|key|png|html|old|bak|tmp|refused|partial|service|app|js|css|ts|error|last|yaml|yml)\b(?![\w(])")


def stores(inv):
    """Every file or folder name in what reads or writes the disk, whoever's folder it is in."""
    for src in inv.files("src/**/*.odin", "tools/**/*.odin", "window/src/**/*.rs", "window/crates/*/src/**/*.rs", "integrations/**/*.ts", "integrations/**/*.mjs"):
        if src.path.endswith(("command_table.odin", "settings_registry.odin", "build.rs", "actions.rs", "file_kinds.odin", "icons_core.odin")) or "/syntax/" in src.path:
            continue
        for a, _, v in src.literals:
            line = src.text[src.text.rfind("\n", 0, a) + 1:a]
            if re.match(r"\s*(?:import|export|\} from|#load|when|foreign)\b", line) or "import(" in line or re.search(r"result\.|\bfrom\s*$|#load\($", v + line):
                continue
            if len(v) > 300 or "://" in v and " " not in v:
                continue
            names = set(FILE_NAME.findall(v)) if " " not in v.strip() or "/" in v else set()
            # a path made of parts: "%s/recovery", "/v2/core"
            names |= {p.rstrip("/") for p in re.findall(r"(?:%s|%v|\{\w*\}|\$\{[^}]*\})/((?:[.\w-]+/)*[.\w-]+)/?", v)}
            if src.lang == "odin" and re.fullmatch(r"\.?[a-z][\w.-]{2,40}", v) and src.code[:a].rstrip()[-1:] in ",{" and re.search(r"filepath\.join\(\{[^}]*$|mkdir\w*\([^)]*$", src.code[max(0, a - 160):a]):
                names.add(v)  # a part of filepath.join({dir, "part"})
            before = src.code[max(0, a - 160):a]
            if src.lang == "odin" and re.fullmatch(r"(?:/[\w.-]+)+/?", v) and re.search(r"(?:concatenate|join)\(\{[^}]*$", before):
                names.add(v.strip("/"))  # {dir, "/recovery"}
            if src.lang == "odin" and re.fullmatch(r"[\w.-]{2,}", v) and re.search(r"\bupath\([^()]*,\s*$|\b\w*(?:dir|folder|file)\s*=\s*$", before):
                names.add(v)  # upath(data, "updates"), stage_subdir = "codex-deckhand"
            if src.lang == "rust" and re.fullmatch(r"\.?[\w-][\w./-]+", v) and re.search(r"(?:\.join\(|\b[A-Z_]*(?:FILE|DIR)[A-Z_]*: &(?:'static )?str = )$", before):
                names.add(v)  # dir.join("browser")
            if src.lang == "rust":
                names |= {"<name>." + kind for kind in re.findall(r"^\{\w*\}\.([a-z]+)$", v)}  # keys.error, beside keys.json
            if src.lang == "js" and re.fullmatch(r"\.?[\w-][\w./-]+", v) and re.search(r"\b(?:join|resolve)\((?:[^()]|\([^()]*\))*,\s*$", before):
                names.add(v)  # join(dir, "profiles")
            for name in names:
                if re.fullmatch(r"[\d.%a-z]?\.?\w{1,5}", name) and not re.search(r"\w{2,}\.\w", name) and "/" not in name and not re.fullmatch(r"[a-z]{3,5}", name):
                    continue
                inv.once("store", name, src.where(a), src.scope(a))
        if src.lang == "odin":  # a folder named by a constant
            for m in re.finditer(r'^(\w*(?:DIR|FILE|FOLDER|SOCK|LOCK)\w*)\s*::\s*"([^"\n\\ :]+)"', src.text, re.M):
                inv.once("store", m.group(2), src.where(m.start()), m.group(1))


# ---- the programs: what can be typed ----------------------------------------------------------------


def programs(inv):
    """Every word and flag that a binary looks for in its arguments."""
    where = {
        "deckhand": ["tools/deckhand-cli/*.odin"], "deckhand-core-serve": ["src/coremain/*.odin"], "deckhand-core": ["src/holder/*.odin"],
        "deckhand-mod-host": ["tools/deckhand-mod-host/*.odin"], "update-sign": ["tools/update-sign/*.odin"],
    }
    for program, globs in where.items():
        for src in inv.files(*globs):
            for a, b, v in src.literals:
                line = src.code[src.code.rfind("\n", 0, a) + 1:a]
                compared = re.search(r"(?:==|!=|\bcase)\s*(?:\"\s*\",\s*)*$", re.sub(r'"[^"]*"', '" "', line)) or src.code[b:b + 4].strip().startswith("==")
                flag_list = src.call(a) == "parse_flags" or re.search(r"parse_flags\([^)]*$|(?:values|bools|flags)\s*(?::=|=)[^\n]*$", line)
                if re.fullmatch(r"--?[a-z][\w-]*", v):
                    inv.once("flag", f"{program}:{src.scope(a)}:{v}", src.where(a), v)
                elif flag_list and re.fullmatch(r"[a-z][\w-]*", v):
                    inv.once("flag", f"{program}:{src.scope(a)}:--{v}", src.where(a), "--" + v)
                elif compared and re.fullmatch(r"[a-z_]+(?:[ -][a-z-]+)*", v) and (program != "deckhand" or re.search(r"args\[|name ==|switch|case", line)):
                    kind = "hook" if src.path.endswith("hooks.odin") and "case" in line else "program"
                    inv.once(kind, f"{program}:{src.scope(a)}:{v}", src.where(a), v)
    src = inv.one("tools/deckhand-cli/args.odin")
    at = src.code.index("{", src.code.index("Kind :: enum"))
    for m in re.finditer(r"\b[A-Z]\w+", src.code[at:src.pairs[at]]):
        inv.add("cli_kind", m.group(), src.where(at + m.start()), "a shape of call and of output (format.odin)")


# Where the window does actions itself: each word they know is an item of its own.
OWN_ACTIONS = ("window/src/app.rs", "window/src/host.rs", "window/src/surfaces.rs")


def window_program(inv):
    for src in inv.files("window/crates/deckhand-core-client/src/args.rs", "window/crates/deckhand-core-client/src/ctl.rs"):
        for a, _, v in src.literals:
            if (re.fullmatch(r"--[a-z-]+", v) or v in ("shot", "check")):
                inv.once("window_flag", v, src.where(a), v)
    src = inv.one("window/crates/deckhand-kit/src/actions.rs")
    at = src.code.index("[", src.code.index("ACTIONS: &[ActionSpec] =") + len("ACTIONS: &[ActionSpec] ="))
    for m in re.finditer(r'\ba\((.*)\),', src.text[at:src.pairs[at]]):
        words = re.findall(r'"((?:[^"\\]|\\.)*)"', m.group(1))
        ident, label, keys, command, section = words
        category = re.search(r"C::(\w+)", m.group(1)).group(1)
        inv.add("window_action", ident, src.where(at + m.start()), f"{label} | {category} | keys {keys or 'none'} | command {command or 'none: the window itself'} | guide {section}")
    # what the window does itself for an action, and which command it makes of another
    for path in OWN_ACTIONS:
        src = inv.one(path)
        for m in re.finditer(r'^[ \t]*((?:"\s*"\s*\|\s*)*"\s*")\s*(?:if [^\n]*)?=>', src.code, re.M):
            line = src.text[m.start():src.text.index("\n", m.end())].strip()
            for word in re.findall(r'"([a-z_][\w.]*)"', src.text[m.start(1):m.end(1)]):
                inv.once("window_own_action", f"{src.scope(m.start())}:{word}", src.where(m.start()), line[:300])
    src = inv.one("window/src/menubar.rs")
    at = src.code.index("[", src.code.index("const MENUS: &[(&str, &[Item])] =") + len("const MENUS: &[(&str, &[Item])] ="))
    for m in re.finditer(r"^[ \t]*(?=\S)([^\n]*\"[^\n]*)$", src.text[at:src.pairs[at]], re.M):
        words = re.findall(r'"((?:[^"\\]|\\.)*)"', m.group(1))
        inv.add("menu_item", slug("-".join(words)), src.where(at + m.start()), m.group(1).strip())
    for name in ("keys", "keys-macos", "keys-linux", "keys-windows"):
        path = f"window/defaults/{name}.json"
        if (inv.root / path).exists():
            for action, keys in json.loads(inv.read(path)).items():
                inv.add("shortcut", f"{name}:{action}", path, keys)
    for p in sorted((inv.root / "window/defaults/panels").iterdir()):
        if (p / "panel.json").exists():
            inv.add("panel", p.name, f"window/defaults/panels/{p.name}/panel.json", (p / "panel.json").read_text())
    for m in re.finditer(r'"slot"\s*:\s*"(\w+)"', inv.read("window/defaults/layouts/main.json")):
        inv.once("slot", m.group(1), "window/defaults/layouts/main.json", "a place in the window's layout")


def window_panels(inv):
    """What the panels let someone do: the pages of Settings, what can be pressed or chosen, and the keys that are in no keys.json."""
    path = "window/defaults/panels/settings/model.js"
    src = inv.one(path)
    places = {}  # {page or page.part: the settings of the core's registry on it}
    for m in re.finditer(r'^\s+"?([\w.]+)"?: "([a-z][\w ]*)",$', src.inside(src.code.index("(", src.code.index("const PLACES ="))), re.M):
        places[m.group(1)] = m.group(2)
    for at, row in lists(src, "PAGES"):
        page, label, _, words, group = strings(row)
        inv.add("settings_page", page, src.where(at), f"{label} | in {group or 'no part of the list'} | found by {words} | settings {places.pop(page, 'none of the core')}")
    for at, row in lists(src, "TABS"):
        page = re.search(r"(\w+): $", src.text[:at]).group(1)
        for n, label in enumerate(strings(row)):
            inv.add("settings_page", f"{page}.{n}", src.where(at), f"{label} | settings {places.pop(f'{page}.{n}', 'none of the core')}")
    for place, ids in places.items():  # Harnesses has a part for each harness
        inv.add("settings_page", place, path, f"settings {ids}")
    for at, row in lists(src, "MORE"):  # what is on a page and no setting of the core's; one row can stand for each harness
        ident, place, label = [v for a, _, v in src.literals if a > at][:3]
        inv.add("settings_page", f"{place}/{ident}".replace("harnesses.${id}", "harnesses"), src.where(at), f"{label} | {row}")

    actions = {i["id"].partition(":")[2] for i in inv.items if i["kind"] == "window_action"}
    for src in inv.files("window/defaults/panels/**/*.js", "window/defaults/lib/*.js"):
        held = []  # what the controls' own items say
        for m in re.finditer(r"[(\[{]", src.code):
            # a list of the actions says again what each action's own item says
            if (tone := re.match(rf'\[\s*"({TONES})",\s*(.*?"((?:[^"\\\\]|\\\\.)*)")', src.text[m.start():])) and "\n" not in tone.group(2):
                inv.add("pill", f"{src.path}:{slug(tone.group(3), 40)}", src.where(m.start()), f"{tone.group(1)} | {tone.group(2)}")
            elif found := control(src, m.start()):
                name, said, end = found
                held.append(range(m.start(), end))
                if name not in actions or "=>" in said:
                    inv.add("control", f"{src.path}:{name}", src.where(m.start()), said)
        for m in re.finditer(r'\.(on_\w+|on(?=\("))(\()', src.code):  # and what is done where no control says it: a row, a list, a text field
            if not any(m.start() in one for one in held):
                inside = src.inside(m.start(2))
                event = m.group(1) if m.group(1) != "on" else "on_" + strings(inside)[0]
                inv.add("control", f"{src.path}:{src.scope(m.start())}:{event}", src.where(m.start()), whole([f"{m.group()}{inside})"]))
        for m in re.finditer(r"\bkey === ", src.code):
            key = next((v for a, _, v in src.literals if a == m.end()), "")
            if re.fullmatch(r"(?:(?:cmd|ctrl|alt|shift)-)+.+|f\d+|enter|escape|space|tab|menu|backspace|delete|left|right|up|down|home|end|pageup|pagedown", key):
                end = src.text.index("\n", m.end())
                inv.once("window_key", f"{src.path}:{src.scope(m.start())}:{key}", src.where(m.start()), src.text[m.start():end].strip())
    for src in inv.files("window/src/**/*.rs", "window/crates/*/src/**/*.rs"):
        for m in re.finditer(r"^[^\n]*\bKeyBinding::new\([^\n]*$", src.code, re.M):
            inv.add("window_key", f"{src.path}:{src.scope(m.start())}", src.where(m.end()), src.text[m.start():m.end()].strip())


def lists(src, name):
    """[(offset, text)] of the lists in the panels' table `name`, also those that a call makes for each of something."""
    at = re.search(r"[\[{]", src.code[src.code.index(f"const {name} = "):]).start() + src.code.index(f"const {name} = ")
    out, i = [], at + 1
    while i < src.pairs[at]:
        if src.code[i] == "[" and not re.match(r'\["\s*"(?:, "\s*")*\]\.flatMap', src.code[i:]):
            out.append((i, src.inside(i)))
            i = src.pairs[i]
        i += 1
    return out


def strings(text):
    return re.findall(r'"((?:[^"\\]|\\.)*)"', text)


TONES = "neutral|accent|info|success|warning|danger"  # a state's colour, before its word: ["danger", "Timed out"]
PRESSED = r"\b(?:Button|IconButton|Switch|Checkbox|Tabs|SegmentedControl|HeaderTabs|Select|FormModal|FormSheet|ConfirmModal|InlineEditRow|DropArea|CommandPalette|ContextMenu)\.new$"
TELLS = re.compile(r"\s*\.(label|tooltip|disabled|confirm_label|submit_label|on_\w+)(\()")
WORD = r"""["`][a-z][\w-]*["`]"""
ICON = re.compile(rf"(?:[^\"`,]*\?\s*{WORD}\s*:\s*)*{WORD}")  # "play", or one of two: on ? "pause" : "play"


def control(src, at):
    """(its name, what it says and does, its end) of the control whose arguments the bracket at `at` holds; None when it is no control.
    A control is a piece of the kit that is pressed or chosen from, or, for the panels' own helpers, menus and forms,
    anything that starts with an id and a label: `button("save", "Save", …)`, `["hide", "Hide", …]`, `{ id: "a", label: "A" }`,
    also with an icon between them: `tool("add", "plus", "Add", …)`; or a helper's id and what it does: `toggle("on", now, () => …)`."""
    inside, before = src.inside(at), src.code[max(0, at - 40):at]
    piece = re.search(PRESSED, before)
    head = re.match(r"""\s*(?:(?:id|key): )?(["`])((?:(?!\1)[^\\\n]|\\.)*)\1\s*,\s*(?:label: )?([^\n]*)""", inside)
    if src.code[at] == "{" and not re.match(r"\s*(?:id|key): .*?, label: ", inside):
        return None
    if not piece:
        if not head or not re.fullmatch(r"[a-z][\w.:${}()\[\]-]*", head.group(2)):
            return None
        labelled = re.match(r"""[^,]*["`][A-Z$]""", head.group(3))
        if not labelled and not (src.code[at] == "(" and helper(arguments(src, at)[1:])):
            return None
        if re.search(r"\b(?:Icon|Badge|StatusPill|Text|describe|test|it|watch)(?:\.new)?$|\.(?:on\w*|leave|whileOpen)$|=\s*$", before):
            return None
    said, end = [src.text[max(0, at - 24):at].split("\n")[-1].split(" ")[-1] + src.text[at] + inside], src.pairs.get(at, at) + 1
    while m := re.compile(r"\s*\.\w+(\()").match(src.code, end):
        if TELLS.match(src.code, end):
            said.append(src.text[end:m.end()].strip() + src.inside(m.start(1)) + ")")
        end = src.pairs.get(m.start(1), m.start(1)) + 1
    name = head.group(2) if head and re.match(r"[a-z]", head.group(2)) else slug(inside, 40)
    return re.sub(r"\s+", "", name), whole(said), end


def arguments(src, at):
    """The arguments of the call whose bracket is at `at`."""
    out, start, i, end = [], at + 1, at + 1, src.pairs.get(at, at + 1)
    while i < end:
        if src.code[i] == ",":
            out.append(src.text[start:i].strip())
            start = i + 1
        i = src.pairs.get(i, i) + 1
    return out + [src.text[start:end].strip()]


def helper(rest):
    """Whether what follows an id makes a control: an icon and a label, or something to do."""
    return len(rest) > 1 and ICON.fullmatch(rest[0]) and re.match(r"""[^,]*["`][A-Z]""", rest[1]) \
        or any(re.match(r"(?:async\s*)?(?:\([^()]*(?:\([^()]*\)[^()]*)*\)|\w+)\s*=>", a) for a in rest)


def whole(said):
    """Kept short, but a change behind the cut shows too."""
    short = cut(said, 200, 700)
    return short if short == cut(said, 1 << 20, 1 << 20) else f"{short} | sha {digest(' '.join(said))}"


def window_looks(inv):
    """What a theme, a layout, a panel or a mod's pane is made of."""
    for p in sorted([*(inv.root / "window/defaults/themes").glob("*.json"), *(inv.root / "window/defaults/layouts").glob("*.json")]):
        rel, text = p.relative_to(inv.root).as_posix(), p.read_text()
        inv.add("look", rel.removeprefix("window/defaults/").removesuffix(".json"), rel, f"{json.loads(text).get('label', json.loads(text)['name'])} | sha {digest(text)}")
    src = inv.one("window/defaults/types/deckhand-ui.d.ts")
    for m in re.finditer(r"^  export const (\w+): \{[^\n]*new: ([^\n]*?) \};?$", src.text, re.M):
        kind = re.search(rf"^  export (?:interface|type) {m.group(1)}(?:Element)?\b", src.code, re.M)
        body = src.inside(src.code.index("{", src.code.index("> & " if "type" in kind.group() else " ", kind.end())))
        methods = [name for name in dict.fromkeys(re.findall(r"^    (?:readonly )?(\w+)[(?:]", body, re.M)) if not name.startswith("__")]
        inv.add("component", m.group(1), src.where(m.start()), f"{m.group(2)} | {' '.join(methods)} | sha {digest(body)}")
    src = inv.one("window/defaults/types/gpui-kit.d.ts")
    for m in re.finditer(r'^declare (?:module "\s*"|const|function|class|var)[^\n]*$', src.code, re.M):
        name = re.sub(r"^declare (?:module|const|function|class|var) |[\"{]", "", src.text[m.start():m.end()]).split("(")[0].split(":")[0].strip()
        body = src.inside(m.end() - 1) if src.code[m.end() - 1] == "{" else src.text[m.start():m.end()]
        inv.once("component", f"gpui-kit:{name}", src.where(m.start()), f"{len(re.findall('export', body))} exports | sha {digest(body)}")


def scene_steps(inv):
    """What a scene script can do and check: each word of `autotest.rs` and `script_host.rs`."""
    for src in (inv.one("window/src/autotest.rs"), *inv.files("window/src/script_host.rs", "window/src/script_host/*.rs")):
        # an arm of its `match`: `"wait" =>`, or with the words after it, `("menu", [id]) =>`
        for m in re.finditer(r'^[ \t]*(\(?)((?:"\s*"\s*\|\s*)*"\s*")\s*(?:,[^\n]*?\)\s*)?(?:if [^\n]*)?=>', src.code, re.M):
            if m.group(1) or src.scope(m.start()) == "step_of" or "assert_" in src.text[m.start(2):m.end(2)]:
                for word in strings(src.text[m.start(2):m.end(2)]):
                    inv.once("scene_step", word, src.where(m.start()), src.text[m.start():src.text.index("\n", m.end())].strip()[:200])
    src = inv.one("window/src/autotest.rs")
    for m in re.finditer(r"\bmatches!\(\s*(?:tested|name),", src.code):
        for word in strings(src.inside(m.start() + len("matches!"))):
            inv.once("scene_step", f"assert_{word}", src.where(m.start()), "an assertion that `eventually` tries again")


def native(inv):
    """The C and Objective-C behind the core and the window: each function that Odin or Rust calls."""
    for src in inv.files("src/**/*.m", "src/**/*.c"):
        for m in re.finditer(r"^(?!static\b|return\b|typedef\b|else\b)[A-Za-z_][\w* ]*?\b(\w+)\([^;{]*\)\s*\{", src.code, re.M):
            about = test_text(src, m.start(1))
            inv.add("native", f"{src.path}:{m.group(1)}", src.where(m.start(1)), f"{src.text[m.start():m.end() - 1].strip()} | {about} | sha {digest(src.plain[m.start():src.pairs[m.end() - 1]])}")


# ---- what agents get ----------------------------------------------------------------------------------


def balanced_calls(src, name):
    """(offset, first argument's text) of each call of `name`."""
    for m in re.finditer(rf"\.{name}\s*(?:<[^>\n]*>)?\s*\(", src.code):
        yield m.start(), src.inside(m.end() - 1), m.end()


def agents(inv):
    integrations = inv.files("integrations/pi/extensions/**/*.ts", "integrations/pi/lib/*.ts", "integrations/pi/lib/*.mjs")
    constants = {}
    for src in integrations:
        for m in re.finditer(r'\bconst\s+([A-Z][A-Z0-9_]+)\s*(?::[^=\n]+)?=\s*"([^"\n]+)"', src.text):
            constants[m.group(1)] = m.group(2)
    for src in integrations:
        short = re.sub(r"^integrations/pi/(extensions/|lib/)|(/index)?\.ts$", "", src.path)
        for at, body, start in balanced_calls(src, "registerTool"):
            m = re.search(r"^\s*(?:name:\s*([^\n]+?)|name),?\s*$", body, re.M) or re.match(r"\s*\{\s*name:\s*([^\n,]+),", body)
            names = tool_names(src, at, m.group(1) if m else "?", constants)
            what = body.split("async execute")[0].split("execute:")[0]
            for name in names:
                inv.add("agent_tool", f"pi:{short}:{name}", src.where(at), what)
        # tools described as data and registered in a loop
        for m in re.finditer(r"^[ \t]*\{?\s*name:\s*\"((?:app|agy|pi|desk|deckhand|browser|memory)_[a-z_]+)\"", src.text, re.M):
            if not any(i["id"].endswith(":" + m.group(1)) for i in inv.items if i["kind"] == "agent_tool"):
                at = src.code.rfind("{", 0, m.start() + src.text[m.start():].index("name"))
                inv.add("agent_tool", f"pi:{short}:{m.group(1)}", src.where(m.start()), src.inside(at).split("execute")[0])
        for at, body, _ in balanced_calls(src, "registerCommand"):
            word = re.match(r"\s*(?:\"([^\"]+)\"|(\w+))", body)
            inv.add("pi_command", word.group(1) or constants.get(word.group(2), word.group(2)), src.where(at), body.split("handler")[0])
        for name in ("registerFlag", "registerShortcut", "registerProvider", "registerMessageRenderer", "registerEntryRenderer"):
            for at, body, _ in balanced_calls(src, name):
                inv.add("pi_command", f"{name}:{slug(body.split(',')[0])}", src.where(at), body[:300])
        for m in re.finditer(r"\bpi\.(?:on|events\.on|events\.emit)\(\s*", src.code):
            event = re.match(r"[\"`']?([\w:.$ {}-]+)", src.text[m.end():])
            inv.once("pi_event", f"{short}:{event.group(1).strip()}", src.where(m.start()), src.text[m.start():m.end()] + event.group(1))
    src = inv.one("tools/deckhand-cli/mcp.odin")
    for at, row in rows(src, "MCP_TOOLS"):
        words = re.findall(r'"((?:[^"\\]|\\.)*)"', row)
        inv.add("agent_tool", f"mcp:{words[0]}", src.where(at), f"deckhand {words[1]} | {words[2]} | read_only {'true' in row.split(words[2])[1][:8] if words[2] else ', true,' in row} | {words[3]}")
    # the gateway that packs Pi's tools for Antigravity: what it says it hides or keeps
    src = inv.one("integrations/pi/lib/agy-mcp.ts")
    for m in re.finditer(r"^(?:export )?const ([A-Z][A-Z0-9_]+)\s*(?::[^=\n]+)?=\s*([^\n]+)", src.text, re.M):
        inv.add("gateway_rule", m.group(1), src.where(m.start()), m.group(2))
    for e in json.loads(inv.read("integrations/pi/extensions.json"))["extensions"]:
        inv.add("extension", e["name"], "integrations/pi/extensions.json", json.dumps({k: v for k, v in e.items() if k != "name"}, ensure_ascii=False))
    for harness in ("claude-code", "copilot"):
        path = f"integrations/{harness}/hooks/hooks.json"
        for event, entries in json.loads(inv.read(path))["hooks"].items():
            for e in entries:
                inv.add("harness_hook", f"{harness}:{event}:{e.get('matcher', '')}".rstrip(":"), path, json.dumps(e))
    for path in ("integrations/claude-code/bin/deckhand", "integrations/claude-code/bin/pi-desk", "integrations/copilot/plugin.json"):
        inv.add("extension", path.removeprefix("integrations/"), path, inv.read(path))
    for kind, globs in {
        "skill": ["integrations/**/skills/**/*"], "prompt": ["integrations/pi/prompts/*", "integrations/pi/rules/*"],
        "agent_profile": ["integrations/claude-code/agents/*", "integrations/pi/lib/agent-defaults/*"],
    }.items():
        for p in sorted({p for g in globs for p in inv.root.glob(g) if p.is_file()}):
            rel = p.relative_to(inv.root).as_posix()
            body = p.read_text(encoding="utf-8", errors="replace")
            head = re.match(r"---\n(.*?)\n---", body, re.S)
            inv.add(kind, rel.removeprefix("integrations/"), rel, f"{head.group(1) if head else body[:200]} | sha {hashlib.sha256(body.encode()).hexdigest()[:12]}")
    for src in integrations + inv.files("src/core/*.odin"):
        for a, _, v in src.literals:
            if re.fullmatch(r"(?:session|fs|terminal|initialize|authenticate|thread|turn|item|account|model|notifications?|tools)/[a-zA-Z_/]+|initialize|authenticate", v) and re.search(r"acp|agy|codex|mcp|usage", src.path):
                inv.once("acp_method", v, src.where(a), v)


def tool_names(src, at, expression, constants):
    """The names one registerTool gives: a literal, a constant, or a template over the calls of its wrapper."""
    if expression is None:  # `name,` in a loop over rows that start with it
        loop = [m for m in re.finditer(r"\bfor \(const \[name\b[^\]]*\] of (\[)", src.code) if m.start() < at < src.pairs[src.code.index("{", src.pairs[m.start(1)])]]
        if loop:
            return re.findall(r'\[\s*"([^"]+)"', src.inside(loop[-1].start(1)))
        expression = "name"
    if m := re.fullmatch(r'"([^"]+)"', expression):
        return [m.group(1)]
    if expression in constants:
        return [constants[expression]]
    if m := re.fullmatch(r"`([^`$]*)\$\{(\w+)\}([^`]*)`", expression):
        wrapper = re.findall(r"\b(?:const|function)\s+(\w+)\s*(?:=\s*)?\(", src.code[:at])[-1]
        words = re.findall(rf"\b{wrapper}\(\s*\"(\w+)\"", src.text) or re.findall(rf"for \(const {m.group(2)} of \[([^\]]+)\]", src.text)
        words = [w for word in words for w in re.findall(r"\w+", word)]
        if words:
            return [m.group(1) + w + m.group(3) for w in words]
    raise SystemExit(f"parity_inventory: {src.where(at)}: a tool whose name this can't read: {expression}")


# ---- mods, web access, trust -------------------------------------------------------------------------


def mods(inv):
    src = inv.one("src/core/mod_host.odin")
    for m in re.finditer(r"\bcase\s+((?:\"\s*\"(?:,\s*)?)+):", src.code):
        scope = src.scope(m.start())
        if re.search(r"manifest|_key$|toml|capab|placement|kind|safety", scope):
            for word in re.findall(r'"([^"]+)"', src.text[m.start():m.end()]):
                inv.once("mod_key", f"{scope}:{word}", src.where(m.start()), src.text[m.start():src.text.index("\n", m.end())].strip())
    for f in inv.files("src/core/mod_*.odin", "src/core/state.odin"):
        for m in re.finditer(r"^Mod_Cap(?:ability)?\w*\s*::\s*enum[^{\n]*\{", f.code, re.M):
            for w in re.finditer(r"^\t([A-Z]\w+),?([^\n]*)", f.text[m.end():f.pairs[m.end() - 1]], re.M):
                inv.add("mod_capability", w.group(1).lower(), f.where(m.end() + w.start()), w.group(2).strip(" /"))
        # which capability each command a mod sends needs
        for m in re.finditer(r"\bcase\s+((?:\"\s*\"(?:,\s*)?)+):\s*(?:return\s+)?([^\n]*(?:\n\t+return[^\n]*)?)", f.code):
            if f.path.endswith("mod_caller.odin"):
                for word in re.findall(r'"([^"]+)"', f.text[m.start(1):m.end(1)]):
                    inv.once("mod_command", word, f.where(m.start()), f.text[m.start(2):m.end(2)])
    src = inv.one("src/js_sandbox/prelude.js")
    at = src.code.index("{", src.code.index("const deck = {"))
    group = ""
    for m in re.finditer(r"^(\t+)([a-z]\w*)(,|: *([^\n]*))$", src.text[at:src.pairs[at]], re.M):
        group = "" if len(m.group(1)) == 2 else group
        inv.add("mod_api", f"deck.{group}{m.group(2)}", src.where(at + m.start()), m.group(3).strip(", :") or f"the function {m.group(2)}")
        group = m.group(2) + "." if m.group(3).endswith("{") else group
    for path in ("window/crates/deckhand-shell/src/js/deckhand.d.ts",):
        src = inv.one(path)
        for m in re.finditer(r"^[ \t]*(?:export |declare )*(?:function |const |interface |type )?([A-Za-z_]\w*)\??\s*(?:<[^>\n]*>)?\s*[(:=][^\n]*", src.code, re.M):
            inv.once("mod_api", f"panel:{src.scope(m.start())}:{m.group(1)}", src.where(m.start()), src.text[m.start():m.end()].strip())
    for p in sorted((inv.root / "examples/mods").iterdir()):
        if p.is_dir():
            inv.add("mod_example", p.name, f"examples/mods/{p.name}", (p / "mod.toml").read_text() if (p / "mod.toml").exists() else "")


def web(inv):
    for src in inv.files("src/core/web*.odin", "web/src/**/*.ts", "web/src/**/*.tsx", "web/public/*.js"):
        for a, _, v in src.literals:
            for route in re.findall(r"(?:^|(?<=[ `}]))(/(?:api/[\w/]+|ws|sw\.js|manifest\.webmanifest|assets|icons?)\b[\w./-]*)", v):
                inv.once("web_route", route, src.where(a), route)
            if src.lang == "odin":
                for header in re.findall(r"(?:^|\\r\\n|\n)([A-Z][A-Za-z]+(?:-[A-Z][A-Za-z]+)+): ?([^\\\n]*)", v):
                    inv.once("web_header", header[0], src.where(a), header[1])
                if re.fullmatch(r"[a-z]+(?:-[a-z]+)+", v) and re.search(r"header|http", src.scope(a) + src.path):
                    inv.once("web_header", v, src.where(a), "read from the request")
        for m in re.finditer(r"\b(?:44\d\d|100\d|101\d)\b", src.code):
            inv.once("web_code", m.group(), src.where(m.start()), src.text[src.text.rfind("\n", 0, m.start()) + 1:src.text.index("\n", m.end())].strip())
    for p in sorted((inv.root / "web/src").rglob("*.ts*")):
        rel = p.relative_to(inv.root).as_posix()
        exports = re.findall(r"^export (?:default )?(?:async )?(?:function|const|class)\s+(\w+)", p.read_text(), re.M)
        inv.add("web_client", rel.removeprefix("web/src/"), rel, "exports " + " ".join(exports))


def trust(inv):
    legend, cells = {}, []
    for line in inv.read("tests/authority/matrix.golden").splitlines():
        if m := re.match(r"#\s+(\w+)\s{2,}(.+)", line):
            legend[m.group(1)] = m.group(2)
        elif line and not line.startswith("#"):
            cells.append(line)
    for line in cells:
        name, _, rest = line.partition(" ")
        inv.add("authority", name.strip("|:"), "tests/authority/matrix.golden", rest)
    for name, what in legend.items():
        inv.add("caller_kind", name, "tests/authority/matrix.golden", what)
    for src in inv.files("src/core/commands.odin", "src/core/safety_dial.odin", "src/core/hello_proof.odin", "src/core/state.odin", "src/core/socket.odin", "src/core/window_sock.odin"):
        for m in re.finditer(r"^((?:Caller|Command_Class|Safety|Confirm|Hello|Peer|Client)\w*)\s*::\s*enum[^{\n]*\{", src.code, re.M):
            for w in re.finditer(r"^\t([A-Z]\w+),?([^\n]*)", src.text[m.end():src.pairs[m.end() - 1]], re.M):
                inv.add("caller_kind", f"{m.group(1)}.{w.group(1)}", src.where(m.end() + w.start()), w.group(2).strip(" /"))


# ---- what the source says and nobody wrote down ----------------------------------------------------------


CODE = ("src/**/*.odin", "tools/**/*.odin", "window/src/**/*.rs", "window/crates/*/src/**/*.rs", "window/defaults/panels/**/*.js",
        "window/defaults/lib/*.js", "web/src/**/*.ts", "web/src/**/*.tsx", "integrations/**/*.ts", "integrations/**/*.mjs", "src/js_sandbox/*.js", "src/native/*.js")
CONSTANT = {
    "odin": r"^\t?([A-Z][A-Z0-9_]*[A-Z0-9])\s*(?::\s*[\w.\[\]^]+\s*:|::)\s*([^\n]+)",
    "rust": r"^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:const|static)\s+([A-Z][A-Z0-9_]*)\s*:\s*[^=\n]+=\s*([^\n]+)",
    "js": r"^[ \t]*(?:export\s+)?const\s+([A-Z][A-Z0-9_]*[A-Z0-9])\s*(?::[^=\n]+)?=\s*([^\n]+)",
}


def facts(inv):
    """Limits, timers, clamps, tables, and every sentence a user or an agent can be shown."""
    for src in inv.files(*CODE):
        if src.path.endswith("ghostty-sys/src/raw.rs"):
            continue  # bindgen's copy of ghostty's header
        taken = []
        for m in re.finditer(CONSTANT[src.lang], src.code, re.M):
            name, value = m.group(1), m.group(2)
            opening = re.search(r"[{\[]\s*$", value)
            if opening:  # a table: its rows are behaviour, so any change shows
                at = m.start(2) + opening.start()
                body = src.inside(at)
                if name not in ("COMMAND_SPECS", "MCP_TOOLS", "ACTIONS", "MENUS", "SETTINGS"):  # inventoried row by row
                    flat = re.sub(r"\s+", " ", body).strip()
                    inv.add("table", f"{src.path}:{name}", src.where(m.start()), f"{flat[:400]} | sha {hashlib.sha256(flat.encode()).hexdigest()[:12]}")
                continue
            if re.search(r"\d|\b(?:true|false)\b|[A-Z]{3,}", value) and not re.match(r"\s*(?:proc|struct|enum|distinct|#type|LazyLock)", value):
                taken.append((m.start(), m.end()))
                inv.add("limit", f"{src.path}:{name}", src.where(m.start()), src.text[m.start(2):m.end(2)].split("//")[0].strip().rstrip(";,") + (" | " + c.group(1) if (c := re.search(r"//\s*(.+)", src.text[m.start():src.text.find("\n", m.start())])) else ""))
        # numbers written where they are used
        inline = {
            "odin": r"\b\d[\d_.]*\s*\*\s*time\.(?:Second|Millisecond|Minute|Hour|Microsecond)\b",
            "rust": r"\bDuration::from_\w+\(\s*[\d_.]+\s*\)",
            "js": r"\bset(?:Timeout|Interval)\(",
        }[src.lang]
        for m in re.finditer(inline, src.code):
            if any(a <= m.start() < b for a, b in taken):
                continue
            text = src.text[src.text.rfind("\n", 0, m.start()) + 1:src.text.index("\n", m.end())].strip()
            if src.lang == "js":
                text = m.group() + " … " + re.sub(r"\s+", " ", src.inside(m.end() - 1))[-60:] + ")"
            inv.add("timer", f"{src.path}:{src.scope(m.start())}", src.where(m.start()), text)
        clamps = {}
        for m in re.finditer(r"\b(?:clamp|math\.clamp|Math\.(?:min|max)|min|max)\s*\(|\blen\([^()\n]*\)\s*(?:<|>|<=|>=)\s*\d{2,}|\.length\s*[<>]=?\s*\d{2,}|\.len\(\)\s*[<>]=?\s*\d{2,}|\.clamp\(", src.code):
            text = src.text[m.start():m.end()]
            if text.endswith("("):
                inner = src.inside(m.end() - 1)
                if not re.search(r"\b\d|[A-Z]{3}", inner) or len(inner) > 200:
                    continue
                text += inner + ")"
            clamps.setdefault(src.scope(m.start()), []).append((m.start(), text))
        for scope, these in clamps.items():
            inv.add("clamp", f"{src.path}:{scope}", src.where(these[0][0]), " ¦ ".join(t for _, t in these))
        # what a missing or empty value becomes
        missing = {
            "odin": r'\bif [\w.^]+ (?:==|<=) (?:0|"") do [\w.^]+ = [^\n]+|[\w.^]+ (?:>|!=|==|<=) (?:0|"") \? [^\n]+|\.\? or_else [^\n]+',
            "rust": r"\bunwrap_or\((?!\))[^\n]+", "js": r'(?:\?\?|\|\|) (?:-?\d|"\w|true|false)[^\n]*',
        }[src.lang]
        found = {}
        for m in re.finditer(missing, src.text):
            if src.code[m.start()] == src.text[m.start()]:  # not in a comment or a literal
                found.setdefault(src.scope(m.start()), []).append((m.start(), m.group().split(" // ")[0]))
        for scope, these in found.items():
            inv.add("default_arg", f"{src.path}:{scope}", src.where(these[0][0]), " ¦ ".join(t for _, t in these))
        sentences(inv, src)


NOTICE = re.compile(r"(?:^|\.)(?:toasts?|notify\w*|show_toast|post_notification|addNotification)$")
CONFIRM = re.compile(r"(?:^|\.)(?:\w*confirm\w*|ask_\w+|ctx\.ui\.(?:confirm|select|input))$")
LOG_ONLY = re.compile(r"(?:^|\.)(?:log_ln|log_\w+|logf?|assertf?|panicf?|unreachable|debug_\w+|expect|unwrap_or_else|eprintln!|assert!|debug_assert!|panic!|println!|debug|unimplemented_contextless)$")


def understood(src, a, b, line):
    """Whether the word at `a` is one that a `case`, an arm of a `match` or a `return` holds."""
    if src.lang == "odin":
        return re.search(r"\bcase\s*(?:\"\s*\",\s*)*$|\breturn\b[^\n]*$", line)
    # (the window's own actions have an item each: OWN_ACTIONS)
    return src.lang == "rust" and src.path not in OWN_ACTIONS and re.search(r"^\s*(?:\|\s*)?(?:Some\()?(?:\"\s*\"\)?\s*\|\s*(?:Some\()?)*$", line) \
        and re.match(r"\)?\s*(?:=>|\||if\b)", src.code[b:b + 40])


def sentences(inv, src):
    if src.path in ("src/core/command_table.odin", "src/core/settings_registry.odin", "window/crates/deckhand-kit/src/actions.rs", "window/src/menubar.rs"):
        return  # inventoried row by row
    calls, said = set(), {}
    for a, b, v in src.literals:
        call = src.call(a)
        words = re.search(r"[A-Za-z]{2,}[^A-Za-z0-9{}%]*\s[^A-Za-z0-9{}%]*[A-Za-z]{2,}", v)
        line = src.code[src.code.rfind("\n", 0, a) + 1:a]
        for kind, rx in (("notice", NOTICE), ("confirm", CONFIRM)):
            if rx.search(call) and not (src.lang == "rust" and re.search(r"notify", call)):
                calls.add(a)
                if words or kind == "notice" and " " in v:
                    inv.add(kind, f"{src.path}:{src.scope(a)}:{slug(v)}", src.where(a), v)
                    break
        else:
            if words and not LOG_ONLY.search(call):
                said.setdefault(("message", src.scope(a)), []).append((a, v))
            elif re.fullmatch(r"[a-z][a-z0-9_.-]{1,48}", v) and understood(src, a, b, line):
                # a bare word it understands or answers: a code, a verb, a value
                said.setdefault(("word", src.scope(a)), []).append((a, v))
    for (kind, scope), found in said.items():
        # one item for each function: what it says or understands, in the order of the source
        inv.add(kind, f"{src.path}:{scope}", src.where(found[0][0]), " ¦ ".join(v for _, v in found))
    # a notice or a question whose words are made elsewhere
    for m in re.finditer(r"\b(?:confirm_gate|bucket_b_confirm_gate|needs_confirm|toasts?|notify_\w+)\s*\(", src.code):
        body_end = src.pairs.get(m.end() - 1, m.end())
        if src.code[body_end + 1:body_end + 3].strip().startswith(("->", "{")) or "::" in src.code[src.code.rfind("\n", 0, m.start()) + 1:m.start()]:
            continue
        if src.lang == "rust" and "notify" in m.group():
            continue  # gpui's and a condition variable's
        if not any(m.end() <= a <= body_end for a in calls):
            kind = "confirm" if "confirm" in m.group() else "notice"
            inv.add(kind, f"{src.path}:{src.scope(m.start())}:call", src.where(m.start()), src.text[m.start():body_end + 1][:300])


# What a line of a body decides: a branch, a loop's end, a truth value, or a state or deadline it sets.
DECIDES = re.compile(r"^(?:\} )?(?:else )?(?:if|when|switch|case)\b|&&|\|\||\bor_else\b|\s\?\s|^for\s+(?!.*\bin\b)[^{;]*[<>=!]|^return\b.*(?:[<>=!]=|\s[<>]\s|\bin\b)")
SETS = re.compile(r"^[\w.^\[\]]*(?:deadline|until|due|_at|status|state|phase|retry|pending|attempts|failures|backoff)\w*(?:\[[^\]]*\])?\s*[-+|&]?=[^=]")
LEAVES = re.compile(r"^(?:return|continue|break|fallthrough)\b")


def digest(text):
    """Changes when a word or a sign of the code does, not when a line or a comment moves."""
    return hashlib.sha256(" ".join(re.findall(r"\w+|[^\w\s]", text)).encode()).hexdigest()[:16]


def cut(parts, each, whole):
    """The parts, each and all of them kept short; what is left out is counted, and in the sha."""
    out, size = [], 0
    for n, part in enumerate(parts):
        part = re.sub(r"\s+", " ", part).strip()
        part = part if len(part) <= each else part[:each] + "…"
        size += len(part)
        if size > whole:
            return " ¦ ".join([*out, f"… {len(parts) - n} more"])
        out.append(part)
    return " ¦ ".join(out)


def procedures(src):
    """(offset of the name, name, body's start, body's end) of an Odin file's own procedures."""
    # also one held in a variable, whose type may stand before it: `name: proc(…) = proc(…) {`
    for m in re.finditer(r"^\t?([A-Za-z_]\w*)\s*:(?:[:=]|\s*proc\b[^\n=]*=)\s*(?:#\w+\s*)*proc\b[^(\n]*\(", src.all_code, re.M):
        if m.group().startswith("\t") and not src._in_when(m.start()):
            continue
        at = src.pairs[m.end() - 1]
        while at < len(src.all_code) and src.all_code[at] not in "{\n":
            at = src.pairs.get(at, at) + 1 if src.all_code[at] in "([" else at + 1
        if src.all_code[at:at + 1] == "{":  # else it is foreign, or a type
            yield m.start(1), m.group(1), at, src.pairs[at]


def rows_that_act(src):
    """[(id, its place)] of a table whose rows hold procedures: v1's palette says there what each action does and when it can be used."""
    ids = {a: v for a, _, v in src.all_literals}
    rows = [(ids[m.end()], range(m.start(1), src.pairs[m.start(1)] + 1)) for m in re.finditer(r"^\t(\{)id = ", src.all_code, re.M)]
    return rows if any(re.search(r"\bproc\(", src.all_code[row.start:row.stop]) for _, row in rows) else []


def decisions(body):
    """The lines of a body that decide something, in order and in full, each with the first short thing
    it leads to: that a queue is full says little without what goes then."""
    lines, out, i = [x.strip() for x in body.split("\n") if x.strip()], [], 0
    while i < len(lines):
        line = lines[i]
        while i + 1 < len(lines) and len(line) < 400 and re.search(r"(?:&&|\|\|)$" + ("|[,(]$" if DECIDES.search(line) else ""), line):
            i += 1  # a condition over several lines
            line += " " + lines[i]
        if DECIDES.search(line):
            then = lines[i + 1] if line[-1] in "{:" and i + 1 < len(lines) else ""
            line = re.sub(r"\s*\{$", "", line)
            if LEAVES.match(then) or len(then) <= 200 and re.match(r"[^}]", then) and then[-1] not in "{,(" and not DECIDES.search(then) and not SETS.match(then):
                line += " → " + then
                i += 1
            out.append(line)
        elif SETS.match(line):
            out.append(line)
        i += 1
    return out


def logic(inv):
    """One item for each procedure that decides something, so that no rule can go unseen: a turned
    condition or a deleted guard changes it. Odin only, because only Odin is rewritten: the window, web/
    and integrations/ stay in their language, and there git shows a guard that goes."""
    for src in inv.files("src/**/*.odin", "tools/**/*.odin"):
        plain, last = [], 0
        for name, row in rows_that_act(src):
            inv.add("logic", f"{src.path}:{name}", src.where(row.start), f"{' '.join(src.plain[row.start:row.stop].split())} | sha {digest(src.plain[row.start:row.stop])}")
        for at, name, start, end in [*procedures(src), (len(src.all_code), "", 0, 0)]:
            # between two of them there may be a list of overloads or a foreign one, but no body
            missed = re.search(r"\bproc\b[^\n{}]*\)[^\n{}]*\{", src.all_code[last:at])
            if missed and not any(last + missed.start() in row for _, row in rows_that_act(src)):
                raise SystemExit(f"parity_inventory: {src.where(last + missed.start())}: a procedure that no item holds")
            if not name:
                break
            last = end
            body = src.plain[start + 1:end]
            found = decisions(body)
            if any(DECIDES.search(line) for line in found):
                about = test_text(src, at)
                about = "" if about == name.replace("_", " ") else about + " | "
                inv.add("logic", f"{src.path}:{name}", src.where(at), f"{about}{' ¦ '.join(found)} | sha {digest(src.plain[at:end])}")
            else:
                plain.append((name, src.plain[at:end]))
        if plain:
            inv.add("logic", f"{src.path}:(no decision)", src.path, f"{len(plain)}: {' '.join(n for n, _ in plain)} | sha {digest(' '.join(b for _, b in plain))}")


# ---- tests, scenes and docs ------------------------------------------------------------------------------


def tests(inv):
    for src in inv.files("src/**/*.odin", "tools/**/*.odin", "tests/**/*.odin", tests=None):
        # `@(test)`, `@test`, `@(test, private)`; before a proc, maybe after other attributes and comments
        for m in re.finditer(r"^[ \t]*@\s*(?:test\b|\([^)\n]*\btest\b[^)\n]*\))(?:\s*@[^\n]*)*\s*([A-Za-z_]\w*)\s*::", src.all_code, re.M):
            inv.add("test_odin", f"{src.path}:{m.group(1)}", src.where(m.start(1)), f"{test_text(src, m.start(1))} | {test_cases(src, m.end())}")
    for src in inv.files("window/src/**/*.rs", "window/crates/**/*.rs", tests=None):
        for m in re.finditer(r"#\[(?:[\w:]+::)?test(?:\([^\]]*\))?\](?:\s*#\[[^\]]*\])*\s*(?:pub\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)", src.all_code):
            inv.add("test_rust", f"{src.path}:{m.group(1)}", src.where(m.start(1)), test_text(src, m.start(1)))
    for src in inv.files("web/tests/**/*.ts", "window/defaults/**/*.test.ts", "integrations/**/*.test.ts", "tests/*_test.mjs", tests=None):
        groups = []
        for m in re.finditer(r"(?<![\w.])(test|it|describe)(?:\.(?:only|skip|todo|each|concurrent))*\s*\(", src.all_code):
            name = next(((a, v) for a, _, v in src.all_literals if a >= m.end()), None)
            if name is None or src.all_code[m.end():name[0]].strip():
                if src.all_code[m.end():m.end() + 1] == "[":  # .each([...])(name
                    continue
                name = (m.end(), "computed name: " + src.text[m.end():m.end() + 60].split("\n")[0])
            close = src.pairs.get(m.end() - 1, m.end())
            groups = [g for g in groups if g[0] > m.start()]
            title = " > ".join([g[1] for g in groups] + [name[1]])
            if m.group(1) == "describe":
                groups.append((close, name[1]))
            else:
                inv.add("test_js", f"{src.path}:{slug(title, 90)}", src.where(m.start()), title)
        # one test() in a loop is a case for each of its rows, which the row's own text names
        for m in re.finditer(r"for \(const [^)]*\) \{?\s*(?:test|it)\(", src.all_code):
            inv.add("test_js", f"{src.path}:loop", src.where(m.start()), src.text[m.start():src.text.index("\n", m.end())])
    for p in sorted((inv.root / "tests").glob("*.py")):
        rel = p.relative_to(inv.root).as_posix()
        tree = ast.parse(p.read_text())
        for node in ast.walk(tree):
            if isinstance(node, ast.FunctionDef) and node.name.startswith("test"):
                inv.add("test_py", f"{rel}:{node.name}", f"{rel}:{node.lineno}", ast.get_docstring(node) or node.name)
        if not rel.endswith("_test.py"):
            inv.add("test_py", rel, rel, (ast.get_docstring(tree) or "").split("\n\n")[0])
    for p in sorted([*(inv.root / "tests").glob("*.sh"), *(inv.root / "tests").glob("*_test.c"), *(inv.root / "tests/scripts").glob("*")]):
        rel = p.relative_to(inv.root).as_posix()
        if p.is_file():
            comment = re.search(r"\A(?:#!.*\n)?((?:#.*\n)+|(?://.*\n)+|\"\"\".*?\"\"\")", p.read_text(errors="replace"), re.S)
            inv.add("test_shell", rel, rel, re.sub(r"^(?:#+|//+) ?", "", comment.group(1), flags=re.M)[:400] if comment else p.name)
    for p in sorted((inv.root / "tests/formal").rglob("*")):
        rel = p.relative_to(inv.root).as_posix()
        if p.is_file() and p.suffix in (".qnt", ".mjs", ".py", ".smt2") and "node_modules" not in rel:
            inv.add("formal", rel, rel, re.sub(r"^\s*//+ ?", "", " ".join(p.read_text().splitlines()[:4])))


def test_text(src, at):
    """What a test says it checks: the comment above it, else its name."""
    above = src.text[:src.text.rfind("\n", 0, at)].split("\n")
    note = []
    while above and re.match(r"\s*(?://|@|#\[|$)", above[-1]):
        line = above.pop()
        if not line.strip() and note:
            break
        if line.strip().startswith("//"):
            note.insert(0, line.strip(" \t/"))
    name = re.match(r"\w+", src.text[at:]).group()
    return " ".join(note)[:400] or name.replace("_", " ")


def test_cases(src, at):
    """What an Odin test tries, in order: the comments that head its cases, and what each expect says."""
    start = src.all_code.index("{", at)
    end, found = src.pairs[start], []
    for m in re.finditer(r"^[ \t]*(//[^\n]*(?:\n[ \t]*//[^\n]*)*)", src.text[start:end], re.M):
        found.append((start + m.start(1), re.sub(r"\s*//+\s*", " ", m.group(1)).strip()))
    for m in re.finditer(r"\b(?:\w+\.)?\w*(?:expect|check)\w*\(", src.all_code[start:end]):
        a = start + m.end() - 1
        said = [v for x, y, v in src.all_literals if a < x < src.pairs[a] and re.search(r"[a-z]{2,}[^a-z]+[a-z]{2,}", v)]
        # without a message of its own, what it compares
        found.append((a, said[-1] if said else re.sub(r"^t,\s*", "", src.inside(a))))
    return f"{cut([v for _, v in sorted(found)], 200, 2400)} | sha {digest(src.plain[start:end])}"


def scenes(inv):
    for n, line in enumerate(inv.read("tests/scenes.txt").splitlines(), 1):
        if not line.strip() or line.startswith("#"):
            continue
        if line.startswith("@"):
            inv.add("unit_file", f"{line.split()[0]}:{n if line.split()[0] != '@unit' else line.split()[1]}", f"tests/scenes.txt:{n}", line)
            continue
        cells = [c.strip() for c in line.split("|")]
        if len(cells) >= 4:
            script = inv.root / f"tests/scripts/{cells[0]}.sh"
            about = re.search(r"\A#!.*\n((?:#.*\n)+)", script.read_text()) if script.exists() else None
            inv.add("scene", cells[0], f"tests/scenes.txt:{n}", " | ".join(cells[1:]) + (" | " + re.sub(r"^#+ ?", "", about.group(1), flags=re.M)[:300] if about else ""))
        else:
            raise SystemExit(f"parity_inventory: tests/scenes.txt:{n}: not a scene: {line}")
    for p in sorted((inv.root / "tests/cmd").glob("*.cmd")):
        rel, results = p.relative_to(inv.root).as_posix(), parts_of(p.with_suffix(".golden"))
        for (part, start, steps), (heading, _, outcome) in zip(parts_of(p), results, strict=True):
            if part != heading:
                raise SystemExit(f"parity_inventory: {rel}: {part!r} has no results of its own in the golden file")
            if part != "start" or steps:
                sha = hashlib.sha256("\n".join(steps + outcome).encode()).hexdigest()[:12]
                inv.add("cmd_part", f"{p.stem}:{slug(part, 80)}", f"{rel}:{start}", f"{part} | {cut(outcome or steps, 200, 4000)} | {len(steps)} steps, sha {sha}")


def parts_of(path):
    """A command script, or the golden file that repeats it with every result, cut at its `# --` lines: [(heading, line, lines)]."""
    out = [("start", 1, [])]
    for n, line in enumerate(path.read_text().splitlines(), 1):
        if line.startswith("# --"):
            out.append((line[4:].strip(), n, []))
        elif line.strip() and not line.startswith("#"):
            out[-1][2].append(line.strip())
    return out


def blocks(text):
    """Markdown cut into its blocks: (line, headings, kind, text). Every line that is not blank is in one."""
    lines, heads, out, i = text.splitlines(), [], [], 0
    while i < len(lines):
        line = lines[i]
        start, m = i, re.match(r"(#{1,6})\s+(.*)", line)
        if not line.strip():
            i += 1
            continue
        if m:
            heads = heads[:len(m.group(1)) - 1] + [""] * (len(m.group(1)) - 1 - len(heads)) + [m.group(2)]
            kind, i = "heading", i + 1
        elif re.match(r"\s*(```|~~~)", line):
            fence = line.strip()[:3]
            i += 1
            while i < len(lines) and not lines[i].strip().startswith(fence):
                i += 1
            kind, i = "code", i + 1
        elif line.lstrip().startswith("|"):
            kind, i = ("rule" if re.fullmatch(r"[\s|:-]+", line) else "row"), i + 1
        elif line.lstrip().startswith("<!--"):
            while i < len(lines) and "-->" not in lines[i]:
                i += 1
            kind, i = "comment", i + 1
        elif re.fullmatch(r"\s*(---+|\*\*\*+)\s*", line):
            kind, i = "rule", i + 1
        else:
            bullet = re.match(r"\s*(?:[-*+]|\d+[.)])\s", line)
            kind = "bullet" if bullet else "paragraph"
            i += 1
            # up to the next block: a blank line, a heading, another bullet, a table or a fence
            while i < len(lines) and lines[i].strip() and not re.match(r"\s*(?:#{1,6}\s|[-*+]\s|\d+[.)]\s|```|~~~|\||<!--)", lines[i]):
                i += 1
        out.append((start + 1, i, [h for h in heads if h], kind, "\n".join(lines[start:i])))
    return out


# Kinds of block that promise nothing: how a table is drawn, and notes to whoever edits the file.
IGNORED_BLOCKS = {"rule", "comment"}
DOCS = {"guide": ["docs/GUIDE.md"], "manual": ["tools/deckhand-cli/manual.md"], "protocol_doc": ["docs/PROTOCOL.md"],
        "doc": ["docs/PERSISTENCE.md", "docs/BROWSER.md", "docs/ATLAS.md", "docs/CLAUDE-TABS.md", "docs/CODEX.md", "docs/HARNESSES.md", "docs/TAB-PROTOCOL.md", "docs/ENGINE-BRIDGE.md", "docs/UI-API.md"]}


def docs(inv):
    for kind, paths in DOCS.items():
        for path in paths:
            text = inv.read(path)
            covered = set()
            for start, end, heads, what, body in blocks(text):
                covered.update(range(start, end + 1))
                if what in IGNORED_BLOCKS:
                    continue
                head = slug(heads[-1] if heads else "top", 40)
                name = f"{head}:{slug(re.sub(r'[*`]', '', body), 60)}"
                inv.add(kind, name if len(paths) == 1 else f"{pathlib.Path(path).stem.lower()}:{name}", f"{path}:{start}", f"{' > '.join(heads)} | {what} | {body}")
            missed = [n for n, line in enumerate(text.splitlines(), 1) if line.strip() and n not in covered]
            if missed:
                raise SystemExit(f"parity_inventory: {path}: lines in no block: {missed[:20]}")


# ---- running it --------------------------------------------------------------------------------------------

def build(source):
    inv = Inventory(source)
    for part in (commands, protocol, state, settings, environment, stores, programs, window_program, window_panels, window_looks, scene_steps, native, agents, mods, web, trust, facts, logic, tests, scenes, docs):
        part(inv)
    inv.items.sort(key=lambda i: (i["kind"], i["id"]))
    return inv.items


def too_few(items):
    """What a broken pattern looks like: kinds with less than their floor."""
    n = counts(items)
    return [f"{kind}: {n.get(kind, 0)} found, at least {floor} expected" for kind, floor in sorted(FLOORS.items()) if n.get(kind, 0) < floor]


def counts(items):
    out = {}
    for i in items:
        out[i["kind"]] = out.get(i["kind"], 0) + 1
    return out


def second_counts(root):
    """The big kinds counted again by plain text search, sharing nothing with the readers above."""
    def grep(pattern, *globs, skip=r"(?!)"):
        n = 0
        for p in {p for g in globs for p in pathlib.Path(root).glob(g)}:
            if p.is_file() and not re.search(r"/(vendor|node_modules)/|" + skip, p.as_posix()):
                n += sum(1 for line in p.read_text(errors="replace").splitlines() if re.search(pattern, line))
        return n
    return {
        "command": grep(r'^\t\{type = "', "src/core/command_table.odin"),
        "authority": grep(r"^[a-z]", "tests/authority/matrix.golden"),
        "scene": grep(r"^[a-z][\w-]*\s*\|", "tests/scenes.txt"),
        "test_odin": grep(r"@\(?\s*test\b|@\([^)]*\btest\b", "src/**/*.odin", "tools/**/*.odin", "tests/**/*.odin"),
        "test_rust": grep(r"^\s*#\[(\w+::)?test\b", "window/src/**/*.rs", "window/crates/**/*.rs"),
        "test_js": grep(r"^\s*(await )?(test|it)(\.\w+)*\(", "web/tests/**/*.ts", "window/defaults/**/*.test.ts", "integrations/**/*.test.ts", "tests/*_test.mjs"),
        "look": grep(r'^  "name": "', "window/defaults/themes/*.json", "window/defaults/layouts/*.json"),
        "component": grep(r"\bnew: \(", "window/defaults/types/deckhand-ui.d.ts") + grep(r"^declare ", "window/defaults/types/gpui-kit.d.ts"),
        "window_action": grep(r'^    a\("', "window/crates/deckhand-kit/src/actions.rs"),
        "agent_tool": grep(r"registerTool\(\{", "integrations/pi/**/*.ts", skip=r"/test/") + grep(r'^\t\{"\w+", "', "tools/deckhand-cli/mcp.odin"),
        "setting": grep(r'^\t\{id = "', "src/core/settings_registry.odin"),
        "cmd_part": grep(r"^# --", "tests/cmd/*.cmd"),
        "view_selector": grep(r'^\t\.\w+ += \{"', "src/core/ui_view.odin"),
        "harness_hook": grep(r'"(command|bash)": ', "integrations/claude-code/hooks/hooks.json", "integrations/copilot/hooks/hooks.json"),
    }


def dump(items, commit):
    head = json.dumps({"source_commit": commit, "frozen": False}, indent=1)[:-2]
    return head + ',\n "items": [\n' + ",\n".join("  " + json.dumps(i, ensure_ascii=False) for i in items) + "\n ]\n}\n"


def main():
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--source", required=True, help="v1's source tree")
    p.add_argument("--out", default=str(OUT))
    p.add_argument("--counts", action="store_true", help="print the counts, write nothing")
    a = p.parse_args()
    items = build(a.source)
    if a.counts:
        again = second_counts(a.source)
        for kind, n in sorted(counts(items).items()):
            print(f"{kind:18} {n:6}  floor {FLOORS.get(kind, 0):5}" + (f"  second count {again[kind]}" if kind in again else ""))
        print(f"{'all':18} {len(items):6}")
    if few := too_few(items):
        print("parity_inventory: too few of a kind, so a pattern broke:\n  " + "\n  ".join(few), file=sys.stderr)
        return 1
    if not a.counts:
        old = pathlib.Path(a.out)
        if old.exists() and json.loads(old.read_text()).get("frozen"):
            print(f"parity_inventory: {a.out} is frozen; a change to it needs the user", file=sys.stderr)
            return 1
        commit = subprocess.run(["git", "-C", a.source, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        rules = [i for i in items if i["kind"] == "logic"]
        rest = [i for i in items if i["kind"] != "logic"]
        old.write_text(dump(rest, commit))
        old.with_name(LOGIC).write_text(dump(rules, commit))
        print(f"{len(rest)} items from {commit[:8]} in {a.out}, and {len(rules)} in {LOGIC} beside it")
    return 0


if __name__ == "__main__":
    sys.exit(main())

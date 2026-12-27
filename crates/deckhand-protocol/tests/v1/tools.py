#!/usr/bin/env python3
"""Everything v1 gave an agent to call: its CLI's commands, its MCP tools and Pi's tools, each with its arguments.

  tools.py V1_SOURCE > tools.txt      (a checkout of v0.32.3)

One line for each: `cli tab-command`, or `mcp browser_click button` for an argument. What became of each is in
tools.toml, and tests/it/v1_tools.rs holds the two together.
"""
import re
import sys
from pathlib import Path

v1 = Path(sys.argv[1])
found = set()


def add(kind, name, args=()):
    found.add(f"{kind} {name}")
    found.update(f"{kind} {name} {arg}" for arg in args)


def inside(text, at):
    """What stands between the bracket at `at` and its partner."""
    depth, quote, start = 0, None, at + 1
    while at < len(text):
        c = text[at]
        if quote:
            if c == "\\":
                at += 1
            elif c == quote:
                quote = None
        elif c in "\"'`":
            quote = c
        elif c == "/" and text[at + 1] == "/":
            at = text.index("\n", at)
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
            if depth == 0:
                return text[start:at]
        at += 1
    raise ValueError(text[start : start + 80])


def fields(text):
    """The fields of an object literal's own level: `tab`, `text: …`, `...target`."""
    names, depth, item, quote = [], 0, "", None
    i = 0
    while i < len(text):
        c = text[i]
        if quote:
            if c == "\\":
                i += 1
            elif c == quote:
                quote = None
        elif c in "\"'`":
            quote = c
        elif c == "/" and text[i + 1 : i + 2] == "/":
            i = text.find("\n", i)
            if i < 0:
                break
        elif c in "([{":
            depth += 1
        elif c in ")]}":
            depth -= 1
        elif c == "," and depth == 0:
            names.append(item)
            item = ""
            i += 1
            continue
        if depth == 0 and not quote:
            item += c
        i += 1
    names.append(item)
    return [re.match(r"[\s]*(\.\.\.)?\s*([A-Za-z_]\w*)", name) for name in names if name.strip()]


def object_of(source, at):
    """The names in the `{…}` at `at`, with those of the constants that it takes in."""
    names = []
    for match in fields(inside(source, at)):
        if match[1]:
            spread = re.search(rf"\b{match[2]}\s*(?::[^=]+)?=\s*(?:Type\.Object\()?\{{", source)
            names += object_of(source, spread.end() - 1)
        else:
            names.append(match[2])
    return names


# ---- Pi's tools
# Names that aren't written where the tool is made.
NAMED = {
    "DELEGATE_TOOL": ["antigravity"],  # integrations/pi/lib/agy-delegate.ts
    "DEFERRED_PROXY_TOOL": ["antigravity_deferred_tool"],  # integrations/pi/lib/agy-mcp.ts
    "`browser_${kind}`": ["browser_console", "browser_network"],  # integrations/pi/extensions/browser/index.ts
}
sources = [*sorted((v1 / "integrations/pi/extensions").glob("*/index.ts")), v1 / "integrations/pi/lib/app-tools.ts"]
for path in sources:
    source = path.read_text()
    for call in re.finditer(r"pi\.registerTool\(\{", source):
        tool = inside(source, call.end() - 1)
        at = call.end() - 1 + 1
        name = re.search(r"^\s*name(?:: (.*?))?,", tool, re.M)[1]
        parameters = re.search(r"^\s*parameters: (?:Type\.Object\((\{)|(\w+))", tool, re.M)
        if parameters[1]:
            args = object_of(source, at + parameters.start(1))
        else:
            named = re.search(rf"\b{parameters[2]}\s*(?::[^=]+)?=\s*Type\.(?:Object|Unsafe[^(]*)\(\{{", source)
            args = object_of(source, named.end() - 1)
        if name and name.startswith('"'):
            names = [name.strip('"')]
        else:
            names = NAMED.get(name) or re.findall(r'"(app_[a-z]+)"', source[source.rfind("for (const ", 0, call.start()) : call.start()])
            assert names, name
        for one in names:
            add("pi", one, args)

# ---- the MCP tools
mcp = (v1 / "tools/deckhand-cli/mcp.odin").read_text()
for name, args in re.findall(r'^\t\{"(\w+)", "[^"]*", "([^"]*)", (?:true|false),', mcp, re.M):
    add("mcp", name, [arg.strip("-?!*") for arg in args.split()])
for tool, words in re.findall(r'if tool_name == "(\w+)" do return `\{"type":"string","enum":\[([^\]]*)\]', mcp):
    found.update(f"mcp {tool} action={word}" for word in re.findall(r'"(\w+)"', words))

# ---- the CLI, by its usage texts
def split(text, by):
    """At `by`, but not inside brackets."""
    parts, depth = [""], 0
    for word in re.split(r"(\s+|[\[\]()])", text):
        depth += (word in "[(") - (word in "])") if word in tuple("[]()") else 0
        if word == by and depth == 0:
            parts.append("")
        else:
            parts[-1] += word
    return [part.strip() for part in parts if part.strip()]


flags = set()
for name, usage in [("args", "USAGE"), ("memory", "MEMORY_USAGE"), ("skills", "SKILL_USAGE"), ("peer", "PEER_USAGE"), ("mod", "MOD_USAGE"), ("do", "DO_USAGE")]:
    source = (v1 / f"tools/deckhand-cli/{name}.odin").read_text()
    text = re.search(rf"^{usage} :: `(.*?)`", source, re.S | re.M)[1]
    for line in re.findall(r"^  (.*)", text, re.M):
        line = re.sub(r"  \(.*|^deckhand ", "", line)
        for command in split(line, "|") if name == "args" else [line]:
            words = re.match(r"(?:(app|api|peer|memory|skill|mod) )?([a-z|-]+)(?= |$)", command)
            if not words or name == "args" and {"peer", "do"} & {words[1], words[2]} or name == "do" and words[2] != "do":
                continue
            rest = command[words.end() :]
            args = re.findall(r"--([a-z][a-z-]*)", rest)
            flags.update(args)
            places = re.sub(r"--[a-z-]+(?: (?:<[^>]*>|[^\s\]\[()]+))?", "", rest)
            args += [place.lower().strip("<>.").split(".")[0] for place in re.findall(r"<[^>]+>|\b[A-Z][A-Z_]+(?:\.\w+)?", places)]
            for word in words[2].split("|"):
                add("cli", ".".join(filter(None, [words[1], word])), args)
    for line in re.findall(r"parse_flags\(\w+, (.*)\)$", source, re.M):
        for flag in re.findall(r'"([a-z][a-z-]*)"', re.sub(r'name == "[^"]*"', "", line)):
            assert flag in flags or flag in ("ttl-s", "timeout-s"), f"--{flag} isn't in the usage of {name}"

print("# Made by tools.py from v0.32.3: v1's CLI commands, MCP tools and Pi tools, each with its arguments.")
print("\n".join(sorted(found)))

"""Copy canonical theme colours into their Odin mirrors. Edit a canonical file, then run from the
repository root:

    python3 tools/theme-sync.py            # every look and mode
    python3 tools/theme-sync.py --check    # exit 1 if a mirror differs (what would change)

- window/defaults/themes/*.json -> src/core/term_palette.odin, TERM_COLORS / TERM_COLORS_LIGHT: the
  whole of both tables, a row for every Theme_Id. The older names show the look that replaced them.
- ui/deckhand/themes/*.lua -> src/theme.odin, THEMES / THEMES_LIGHT: only fields the mirror already
  has; editor colours are left alone. web/tools/theme.mjs checks these values.
"""

import difflib
import json
import re
import sys
from pathlib import Path

LOOKS = ["Graphite", "Warm", "Ghostty", "Study06"]
# Theme_Id -> the theme file its terminals use, in the enum's order.
TERM_LOOKS = {"Graphite": "standard", "Warm": "warm", "Ghostty": "ghostty", "Study06": "deckhand", "Standard": "standard", "Deckhand": "deckhand"}


def table(src, start):
    open_ = src.index("{", start)
    depth = 0
    for i in range(open_, len(src)):
        depth += {"{": 1, "}": -1}.get(src[i], 0)
        if depth == 0:
            return open_ + 1, i
    raise ValueError("unclosed table")


def lua_colors(path, mode):
    src = re.sub(r"--.*$", "", Path(path).read_text(), flags=re.M)
    a, b = table(src, re.search(rf"\b{mode}\s*=\s*\{{", src).start())
    body = src[a:b]
    for nested in ("term", "editor"):
        m = re.search(rf"\b{nested}\s*=\s*\{{", body)
        if m:
            x, y = table(body, m.start())
            body = body[: m.start()] + body[y + 1 :]
    return {k: v.lower() for k, v in re.findall(r'(\w+)\s*=\s*"#([\da-fA-F]{6}(?:[\da-fA-F]{2})?)"', body)}


def odin_rgba(h):
    n = [int(h[i : i + 2], 16) for i in range(0, len(h), 2)]
    a = n[3] if len(n) == 4 else 255
    return "{" + ", ".join(f"0x{x:02x}" for x in n[:3]) + f", {a}" + "}"


def sync(text, block_name, look, values, changes):
    m = re.search(rf"^{block_name}\s*:=", text, flags=re.M)
    a, b = table(text, m.start())
    lm = re.search(rf"\.{look}\s*=\s*\{{", text[a:b])
    x, y = table(text, a + lm.start())
    body = text[x:y]

    def repl(fm):
        name, old = fm.group(1), fm.group(3)
        if name not in values:
            return fm.group(0)
        new = odin_rgba(values[name])
        norm = lambda s: [int(v, 0) for v in s.strip("{}").replace(" ", "").split(",")]
        if norm(old) == norm(new):
            return fm.group(0)
        changes.append(f"{block_name} .{look} {name}: {old} -> {new}")
        return fm.group(1) + fm.group(2) + new

    body = re.sub(r"\b(\w+)(\s*=\s*)(\{[^{}]*\})", repl, body)
    return text[:x] + body + text[y:]


def odin_hex(h):
    if not re.fullmatch(r"#[0-9a-f]{6}", h):
        raise ValueError(f"a terminal colour is #rrggbb in lower case, not {h!r}")
    return odin_rgba(h[1:])


def term_rows(mode):
    """The rows of one TERM_COLORS table."""
    out = ["\n"]
    for look, name in TERM_LOOKS.items():
        term = json.loads(Path(f"window/defaults/themes/{name}.json").read_text())[mode]["terminal"]
        ansi = [odin_hex(c) for c in term["ansi"]]
        if len(ansi) != 16:
            raise ValueError(f"{name}.json {mode}: {len(ansi)} ANSI colours, not 16")
        out.append(f"\t.{look} = {{\n")
        for field in ("fg", "bg", "cursor"):
            out.append(f"\t\t{field:<6} = {odin_hex(term[field])},\n")
        out.append("\t\tansi   = {\n")
        out += ["\t\t\t" + ", ".join(ansi[i : i + 4]) + ",\n" for i in range(0, 16, 4)]
        out.append("\t\t},\n\t},\n")
    return "".join(out)


def sync_term(text, block_name, mode, changes):
    a, b = table(text, re.search(rf"^{block_name}\s*:=", text, flags=re.M).start())
    old, new = text[a:b], term_rows(mode)
    if old != new:
        before, after = old.splitlines(), new.splitlines()
        changes += [f"{block_name}: {line.strip()}" for line in difflib.unified_diff(before, after, lineterm="", n=0) if not line.startswith(("---", "+++", "@@"))]
    return text[:a] + new + text[b:]


def main():
    check = "--check" in sys.argv
    theme_path, term_path = Path("src/theme.odin"), Path("src/core/term_palette.odin")
    theme, term = theme_path.read_text(), term_path.read_text()
    changes = []
    for mode, tblock, pblock in (("dark", "THEMES", "TERM_COLORS"), ("light", "THEMES_LIGHT", "TERM_COLORS_LIGHT")):
        term = sync_term(term, pblock, mode, changes)
        for look in LOOKS:
            theme = sync(theme, tblock, look, lua_colors(f"ui/deckhand/themes/{look.lower()}.lua", mode), changes)
    print("\n".join(changes) or "mirrors match")
    if check:
        sys.exit(1 if changes else 0)
    theme_path.write_text(theme)
    term_path.write_text(term)


if __name__ == "__main__":
    main()

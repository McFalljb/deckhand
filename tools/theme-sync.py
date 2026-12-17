"""Copy bundled Lua theme colours into their Odin mirrors (src/theme.odin THEMES / THEMES_LIGHT and
src/core/term_palette.odin TERM_COLORS / TERM_COLORS_LIGHT bg), the values web/tools/theme.mjs
checks. The Lua files are canonical: edit them, then run from the repository root:

    python3 tools/theme-sync.py            # every look and mode
    python3 tools/theme-sync.py --check    # exit 1 if a mirror differs (what would change)

Only fields the mirror already has are written; editor and ANSI colours are left alone.
"""

import re
import sys
from pathlib import Path

LOOKS = ["Graphite", "Warm", "Ghostty", "Study06"]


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
            if nested == "term":
                term = body[x:y]
            body = body[: m.start()] + body[y + 1 :]
    out = {k: v.lower() for k, v in re.findall(r'(\w+)\s*=\s*"#([\da-fA-F]{6}(?:[\da-fA-F]{2})?)"', body)}
    tbg = re.search(r'\bbg\s*=\s*"#([\da-fA-F]{6})"', term)
    return out, tbg.group(1).lower() if tbg else None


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


def main():
    check = "--check" in sys.argv
    theme_path, term_path = Path("src/theme.odin"), Path("src/core/term_palette.odin")
    theme, term = theme_path.read_text(), term_path.read_text()
    changes = []
    for look in LOOKS:
        for mode, tblock, pblock in (("dark", "THEMES", "TERM_COLORS"), ("light", "THEMES_LIGHT", "TERM_COLORS_LIGHT")):
            ui, tbg = lua_colors(f"ui/deckhand/themes/{look.lower()}.lua", mode)
            theme = sync(theme, tblock, look, ui, changes)
            if tbg:
                term = sync(term, pblock, look, {"bg": tbg}, changes)
    print("\n".join(changes) or "mirrors match")
    if check:
        sys.exit(1 if changes else 0)
    theme_path.write_text(theme)
    term_path.write_text(term)


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Every user action and its shortcut is in the user guide (docs/GUIDE.md), and every command the
user or agents may send is in the guide or the protocol (docs/PROTOCOL.md). A new action or command
fails here until the docs mention it. What is read:
  src/core/command_table.odin                COMMAND_SPECS: the rows whose `who` is in DOCUMENTED_WHO
  window/crates/deckhand-kit/src/actions.rs  ACTIONS: label, default shortcut, docs section
  window/src/menubar.rs                      the menus' titles and shortcuts (when it exists)
  window/defaults/keys*.json                 the shortcuts (when they exist)
  window/defaults/panels/overlays/*.js       ⌘K's rows: the same as the guide's palette table, both ways
A table this cannot read, or a much shorter one than it was, is an error too: never a silent pass.

Usage: scripts/check-docs-coverage.py [--root DIR]   (exit 1 and one line per gap; DIR: the repo)
       scripts/check-docs-coverage.py --self-test    (planted gaps must be found)
"""
import json
import pathlib
import re
import shutil
import sys
import tempfile

ROOT = pathlib.Path(__file__).resolve().parent.parent
GUIDE, PROTOCOL = "docs/GUIDE.md", "docs/PROTOCOL.md"
COMMANDS = "src/core/command_table.odin"
ACTIONS = "window/crates/deckhand-kit/src/actions.rs"
MENUBAR = "window/src/menubar.rs"
KEYS = "window/defaults/keys*.json"
PALETTE, MACHINES = "window/defaults/panels/overlays/model.js", "window/defaults/panels/overlays/machines.js"
PALETTE_TABLE = "## All palette actions"
# The core still has these, and the window has no place for them: the guide does not promise them.
# (`browser_*` are the page's own bar's, by the user's press alone: `host::refusal` in window/src/host.rs)
NO_PLACE = {
    "new_session_flags", "new_claude_tab_flags", "new_codex_tab_flags", "new_agy_tab_flags", "new_copilot_tab_flags",
    "confirm_pending", "cancel_pending", "settings_refresh", "atlas_inbox_approve", "atlas_inbox_dismiss",
    "atlas_inbox_dismiss_once", "detach_window", "attach_window",
    "browser_open_popup", "browser_downloads",
    "take_back",
}

# Commands of these callers need no docs: queries, a tab's own bridge, Deckhand itself... The rest do.
DOCUMENTED_WHO = {"User", "User_Here", "Anyone"}
FOLDER_LABELS = ["Folders", "Open in IDE…", "Recent folders", "Add as project", "Remove from recents", "Reveal in Finder"]
GUIDE_SENTENCES = ["without being added as a project"]
# Shortcuts that are neither actions nor in the menu bar.
EXTRA_SHORTCUTS = [
    "J, K", "⌘N then ⌘2", "1–9, ⌘↩, Esc", "⌘⌫, ⌥⌫", "⌘←, ⌘→", "⌥←, ⌥→", "⌘-click, ⇧⌘-click", "⌘/", "⌘D",
    "⌥⌘↑, ⌥⌘↓", "⌥-click", "⌃G", "⌘], ⌘[", "⌘↑, ⌘↓", "←→↑↓, ↩, Esc", "⌘⌫", "F2",
]
# Far fewer rows than there are: the table moved or changed shape, and this no longer reads it.
MIN_COMMANDS, MIN_ACTIONS = 300, 150

MODIFIERS = [("ctrl", "⌃"), ("alt", "⌥"), ("shift", "⇧"), ("cmd", "⌘")]  # in Apple's order
NAMED_KEYS = {"enter": "↩", "left": "←", "right": "→", "up": "↑", "down": "↓", "backspace": "⌫", "escape": "Esc",
              "tab": "Tab", "space": "Space", "-": "−"}
STROKE = re.compile(r"(?:(?:ctrl|alt|shift|cmd)-)+(?:[a-z0-9]+|[^\sa-z0-9])")
RUST_STR = r'"((?:[^"\\]|\\.)*)"'
# What may hold a quote or a comment's start, in Odin and Rust: a raw string, a string, Odin's `raw`
# one, a character, a line comment, a block comment's two ends.
LEXEME = re.compile(r"""(?<!\w)r(?P<hashes>\#*)"(?P<raw>.*?)"(?P=hashes)|"(?:[^"\\]|\\.)*"|`[^`]*`|'(?:\\[^\n][^'\n]*|[^\\'\n])'"""
                    r"|//[^\n]*|/\*|\*/", re.S)


class Unreadable(Exception):
    """A table is not where, or not what, this reads."""


def glyphs(stroke: str) -> str:
    """`shift-cmd-n` as the guide writes it: ⇧⌘N."""
    mods, key = re.fullmatch(r"((?:(?:ctrl|alt|shift|cmd)-)*)(.+)", stroke).groups()
    held = mods.split("-")
    return "".join(g for m, g in MODIFIERS if m in held) + NAMED_KEYS.get(key, key.upper())


def unescape(literal: str) -> str:
    return re.sub(r"\\(.)", r"\1", literal)


def plain(text: str) -> str:
    """Odin or Rust source without its comments (block ones nest), a raw string as a plain one."""
    out, pos, depth, start = [], 0, 0, 0
    while m := (re.compile(r"/\*|\*/") if depth else LEXEME).search(text, pos):
        t = m.group()
        if not depth:
            out.append(text[pos:m.start()])
        pos = m.end()
        if t == "/*":
            depth, start = depth + 1, start if depth else m.start()
        elif t == "*/" and depth:
            depth -= 1
            if not depth:
                out.append(" ")
        elif not t.startswith("//"):
            out.append(t if m["raw"] is None else '"' + re.sub(r'(["\\])', r"\\\1", m["raw"]) + '"')
    if depth:
        raise Unreadable(f"a comment without an end: {text[start:start + 60]!r}")
    return "".join(out) + text[pos:]


def lists(guide: str, keys: str) -> bool:
    """The guide has this shortcut itself, not only as the end of another (⌘E in ⇧⌘E) or its start."""
    after = r"(?!\w)" if keys[-1].isalnum() else ""
    return re.search(rf"(?<![\w⌃⌥⇧⌘]){re.escape(keys)}{after}", guide) is not None


def read_commands(text: str) -> list[tuple[str, str]]:
    """(type, who) of each COMMAND_SPECS row; a row without `who` has the enum's first value."""
    text = plain(text)
    enum = re.search(r"Command_Who :: enum \{\s*(\w+)", text)
    start = re.search(r"COMMAND_SPECS := \[\?\]Command_Spec \{", text)
    if not enum or not start:
        raise Unreadable(f"{COMMANDS}: no Command_Who or COMMAND_SPECS")
    token = re.compile(r'"(?:[^"\\\n]|\\.)*"|`[^`]*`|[{}]|\w+|[^\s\w]')
    rows, row, depth, prev = [], None, 1, ["", ""]
    for m in token.finditer(text, start.end()):
        t = m.group()
        if t == "{":
            depth += 1
            if depth == 2:
                row = {"who": enum.group(1)}
        elif t == "}":
            depth -= 1
            if depth == 1:
                if "type" not in row:
                    raise Unreadable(f"{COMMANDS}: a row without a type after {rows[-1][0] if rows else 'the start'}")
                rows.append((row["type"], row["who"]))
            elif depth == 0:
                return rows
        elif depth == 2 and prev == ["type", "="]:
            row["type"] = t.strip('"`')
        elif depth == 2 and prev == ["=", "."] and field == "who":
            row["who"] = t
        if t == "=":
            field = prev[1]
        prev = [prev[1], t]
    raise Unreadable(f"{COMMANDS}: COMMAND_SPECS has no end")


def read_palette(text: str, machines: str, labels: dict[str, str]) -> list[str]:
    """The names of ⌘K's own rows, which are ACTIONS' but for the few in OWN, and the words before a machine's name."""
    block = re.search(r"^export const COMMANDS = \{\n(.*?)^\};", text, re.S | re.M)
    rows = re.findall(rf"\b(\w+): {RUST_STR}", block.group(1)) if block else []
    own = re.search(r"^const OWN = \{(.*)\};$", text, re.M)
    names = labels | dict(re.findall(rf"(\w+): {RUST_STR}", own.group(1)) if own else [])
    if lost := [row for row, _ in rows if row not in names]:
        raise Unreadable(f"{PALETTE}: {lost[0]} is neither in ACTIONS nor in OWN")
    back = re.search(r"^const BACK = \{(.*)\};$", machines, re.M)
    words = re.findall(r': "([^"]+)"', back.group(1)) + re.findall(r'\["\w+", "([^"]+)", \{', machines) if back else []
    if len(rows) < MIN_ACTIONS or len(words) < 4:
        raise Unreadable(f"{PALETTE}, {MACHINES}: only {len(rows)} rows and {len(words)} of a machine read")
    return [names[row] for row, _ in rows] + words


def read_palette_table(guide: str, known: set[str]) -> list[str]:
    """The names in the first column. A cell has one, or some with commas between; `1–6` stands for six."""
    table = guide.partition(PALETTE_TABLE)[2].partition("\n## ")[0]
    cells = [line.split("|")[1].strip() for line in table.splitlines() if line.startswith("| ")][1:]
    names = [name for cell in cells for name in ([cell] if cell in known else cell.split(", "))]
    counted = [(re.fullmatch(r"(.* )(\d)–(\d)", name), name) for name in names]
    return [one for m, name in counted for one in ([f"{m[1]}{n}" for n in range(int(m[2]), int(m[3]) + 1)] if m else [name])]


def read_actions(text: str) -> list[dict]:
    block = re.search(r"pub const ACTIONS: &\[ActionSpec\] = &\[\n(.*?)^\];", text, re.S | re.M)
    if not block:
        raise Unreadable(f"{ACTIONS}: no ACTIONS")
    row = re.compile(rf"a\(\s*{RUST_STR},\s*{RUST_STR},\s*[\w:]+,\s*{RUST_STR},\s*{RUST_STR},\s*{RUST_STR},?\s*\),?")
    rest = re.sub(r"^\s*//[^\n]*$", "", row.sub("", block.group(1)), flags=re.M).strip()
    if rest:
        raise Unreadable(f"{ACTIONS}: a row this cannot read: {rest.splitlines()[0].strip()}")
    names = ("id", "label", "shortcut", "command", "section")
    return [dict(zip(names, map(unescape, m.groups()))) for m in row.finditer(block.group(1))]


def read_menubar(text: str) -> tuple[list[str], list[str], list[str], list[str]]:
    """The top menus' names, the items' own titles, the action ids and the menus' own shortcuts."""
    text = plain(text)
    table = re.search(r"const MENUS: [^=]*= &\[\n(.*?)^\];", text, re.S | re.M)
    if not table:
        raise Unreadable(f"{MENUBAR}: no MENUS")
    body = table.group(1)
    tops = re.findall(rf"(?<![\w])\(\s*{RUST_STR},\s*&\[", body)
    titles = re.findall(rf"\b(?:Titled|Window|Own|Edit)\(\s*{RUST_STR},\s*{RUST_STR}", body)
    subs = re.findall(rf"\bSub\(\s*{RUST_STR}", body)
    ids = re.findall(rf"\b(?:Run|Titled)\(\s*{RUST_STR}", body)
    if not tops or not ids:
        raise Unreadable(f"{MENUBAR}: MENUS has no menus or no actions")
    strokes = re.findall(rf"\(\s*{RUST_STR},\s*Box::new\(", text)
    return [*map(unescape, tops)], [unescape(t) for _, t in titles] + [*map(unescape, subs)], ids, [*map(unescape, strokes)]


def strokes_in(value) -> list[str]:
    """Every shortcut in a keys file, as a key or as a value."""
    if isinstance(value, dict):
        return [s for pair in value.items() for part in pair for s in strokes_in(part)]
    if isinstance(value, list):
        return [s for part in value for s in strokes_in(part)]
    return [value] if isinstance(value, str) and STROKE.fullmatch(value) else []


def check(root: pathlib.Path) -> tuple[list[str], str]:
    """The gaps, one line each, and what was checked."""
    guide, protocol = (root / GUIDE).read_text(), (root / PROTOCOL).read_text()
    headings = {line.lstrip("#").strip() for line in guide.splitlines() if line.startswith("##")}
    gaps = []

    def in_guide(text: str, what: str):
        if text not in guide:
            gaps.append(f"{GUIDE} does not {what}")

    def shortcut(keys: str, what: str):
        if not lists(guide, keys):
            gaps.append(f"{GUIDE} does not list shortcut {what}")

    for label in FOLDER_LABELS:
        in_guide(f"**{label}**", f"mention folder action {label!r}")
    for sentence in GUIDE_SENTENCES:
        in_guide(sentence, f"say {sentence!r}")
    for keys in EXTRA_SHORTCUTS:
        shortcut(keys, keys)

    actions = read_actions((root / ACTIONS).read_text())
    if len(actions) < MIN_ACTIONS:
        raise Unreadable(f"{ACTIONS}: only {len(actions)} actions read")
    for a in actions:
        if a["id"] in NO_PLACE:
            continue
        in_guide(a["label"], f"mention action {a['label']!r} ({a['id']})")
        if a["shortcut"]:
            shortcut(glyphs(a["shortcut"]), f"{glyphs(a['shortcut'])} ({a['id']})")
        if a["section"] not in headings:
            gaps.append(f"{GUIDE} has no heading {a['section']!r} ({a['id']})")
    # the palette and the File menu share the documented name of ⌘O
    if not any(a["id"] == "open_folder" and a["label"] in FOLDER_LABELS for a in actions):
        gaps.append(f"{ACTIONS}: open_folder is not one of the documented folder actions")

    offered = set(read_palette((root / PALETTE).read_text(), (root / MACHINES).read_text(), {a["id"]: a["label"] for a in actions}))
    promised = set(read_palette_table(guide, offered))
    gaps += [f"{GUIDE}'s palette table has {name!r}, and ⌘K does not" for name in sorted(promised - offered)]
    gaps += [f"{GUIDE}'s palette table does not have ⌘K's {name!r}" for name in sorted(offered - promised)]

    commands = read_commands((root / COMMANDS).read_text())
    if len(commands) < MIN_COMMANDS:
        raise Unreadable(f"{COMMANDS}: only {len(commands)} commands read")
    documented = [t for t, who in commands if who in DOCUMENTED_WHO]
    for t in documented:
        if f"`{t}`" not in guide and f"`{t}`" not in protocol:
            gaps.append(f"neither {GUIDE} nor {PROTOCOL} mentions command `{t}`")

    seen = f"{len(actions)} actions, {len(documented)} of {len(commands)} commands"
    if (root / MENUBAR).exists():
        tops, titles, ids, strokes = read_menubar((root / MENUBAR).read_text())
        for top in tops:
            in_guide(f"**{top}**", f"have a **{top}** menu")
        for title in titles:
            in_guide(title, f"mention menu item {title!r}")
        for stroke in strokes:
            shortcut(glyphs(stroke), f"{glyphs(stroke)} (menu bar)")
        for unknown in sorted(set(ids) - {a["id"] for a in actions}):
            gaps.append(f"{MENUBAR}: {unknown} is not in ACTIONS")
        seen += f", {len(tops)} menus"
    else:
        seen += f", no {MENUBAR} yet"
    files = sorted(root.glob(KEYS))
    for path in files:
        name = path.relative_to(root)
        try:
            strokes = strokes_in(json.loads(path.read_text()))
        except ValueError as e:
            raise Unreadable(f"{name}: {e}") from None
        for stroke in strokes:
            shortcut(glyphs(stroke), f"{glyphs(stroke)} ({name})")
    seen += f", {len(files)} keys files" if files else f", no {KEYS} yet"
    return gaps, seen


def self_test() -> int:
    """Plants one gap at a time in a copy of the repo's files: each must be found, and only it."""
    menubar = """fn key_bindings() {
    let own: [(&str, Box<dyn Action>); 1] = [("%s", Box::new(Hide))];
}
const MENUS: &[(&str, &[Item])] = &[
    (
        "%s",
        &[
            Own("hide", "%s", || Box::new(Hide)),
            Run("%s"),
        ],
    ),
];
"""
    good_menu = ("cmd-h", "File", "Hide Deckhand", "settings")
    row = '    a("planted_action", "%s", C::View, "%s", "", "%s"),\n'
    spec = '\t{type = "planted_command", does = "a {brace}, who = .Internal", who = .%s},\n'

    def insert(path, before, text):
        def plant(root):
            old = (root / path).read_text()
            assert before in old, (path, before)
            (root / path).write_text(old.replace(before, before + text, 1))
        return plant

    def write(path, text):
        def plant(root):
            (root / path).parent.mkdir(parents=True, exist_ok=True)
            (root / path).write_text(text)
        return plant

    def replace(path, old, new):
        def plant(root):
            text = (root / path).read_text()
            assert old in text, (path, old)
            (root / path).write_text(text.replace(old, new))
        return plant

    specs, table = "COMMAND_SPECS := [?]Command_Spec {\n", "pub const ACTIONS: &[ActionSpec] = &[\n"

    def menu(i, value):
        return write(MENUBAR, menubar % (*good_menu[:i], value, *good_menu[i + 1:]))

    def both(*plants):
        return lambda root: [plant(root) for plant in plants]

    good_bar = menubar % good_menu
    late = good_bar + 'fn more_bindings() {\n    let own = [("%s", Box::new(Hide))];\n}\n'
    cmd_y = insert(ACTIONS, table, row % ("Usage", "cmd-y", "Usage"))

    # name, what is planted, the one gap expected (None: still clean; Unreadable: an error)
    cases = [
        ("the live repo", lambda root: None, None),
        *((f"an undocumented {who} command", insert(COMMANDS, specs, spec % who), "mentions command `planted_command`")
          for who in sorted(DOCUMENTED_WHO)),
        ("a command with no who (Anyone)", insert(COMMANDS, specs, '\t{type = "planted_command"},\n'), "mentions command `planted_command`"),
        *((f"a {who} command needs no docs", insert(COMMANDS, specs, spec % who), None)
          for who in ("Query", "Report", "Bridge", "Internal", "Own_Session", "User_Control", "Claude")),
        ("a command only PROTOCOL.md has", lambda root: (insert(COMMANDS, specs, spec % "User")(root),
                                                         insert(PROTOCOL, "\n", "`planted_command`\n")(root)), None),
        ("a command named without backticks", lambda root: (insert(COMMANDS, specs, spec % "User")(root),
                                                            insert(PROTOCOL, "\n", "planted_command\n")(root)), "command `planted_command`"),
        ("an undocumented action", insert(ACTIONS, table, row % ("Planted nowhere", "", "Usage")), "mention action 'Planted nowhere'"),
        ("an undocumented shortcut", insert(ACTIONS, table, row % ("Usage", "ctrl-alt-shift-cmd-y", "Usage")), "list shortcut ⌃⌥⇧⌘Y"),
        ("an action without its section", insert(ACTIONS, table, row % ("Usage", "", "Planted section")), "no heading 'Planted section'"),
        ("a folder action not in the guide", replace(GUIDE, "**Recent folders**", "Recent folders"), "folder action 'Recent folders'"),
        ("⌘O under another name", both(replace(ACTIONS, '"open_folder", "Open in IDE…"', '"open_folders", "Open in IDE…"'), replace(PALETTE, 'open_folder: "', 'open_folders: "')), "open_folder is not"),
        ("a palette row the guide lacks", both(insert(PALETTE, "  Navigation: {\n", '    planted: "",\n'), insert(PALETTE, "const OWN = { ", 'planted: "Planted row", ')), "does not have ⌘K's 'Planted row'"),
        ("an action the palette's table lacks", insert(PALETTE, "  Navigation: {\n", '    separate_core: "",\n'), "does not have ⌘K's 'Run sessions in a background core'"),
        ("a palette row without words", insert(PALETTE, "  Navigation: {\n", '    planted: "",\n'), Unreadable),
        ("a promised action ⌘K lacks", replace(GUIDE, "| Refresh usage |", "| Refresh usage, Planted name |"), "has 'Planted name', and ⌘K does not"),
        ("a machine's row the guide lacks", replace(MACHINES, '"Remove machine"', '"Fleet"'), "'Remove machine', and ⌘K does not"),
        ("a palette of another shape", replace(PALETTE, "export const COMMANDS", "export const ROWS"), Unreadable),
        ("a documented menu bar", write(MENUBAR, menubar % good_menu), None),
        *((f"a shortcut the guide has only as {keys}", both(cmd_y, insert(GUIDE, "\n", f"Press {keys}.\n")), "list shortcut ⌘Y")
          for keys in ("⇧⌘Y", "⌥⌘Y", "⌃⌘Y", "⌃⌥⇧⌘Y", "⌘Yes")),
        *((f"a shortcut the guide has in {text!r}", both(cmd_y, insert(GUIDE, "\n", text + "\n")), None)
          for text in ("⇧⌘Y or ⌘Y.", "(⌘Y)", "**⌘Y**", "`⌘Y`", "⌘Y/⌘Z")),
        *((f"an undocumented menu item, {raw}", write(MENUBAR, good_bar.replace('"Hide Deckhand"', raw)), f"menu item {title!r}")
          for raw, title in (('r"Planted item"', "Planted item"), ('r#"Planted "raw" item"#', 'Planted "raw" item'),
                             ('r##"Planted "# item"##', 'Planted "# item'))),
        ("an undocumented menu, raw", write(MENUBAR, good_bar.replace('"File"', 'r#"Planted"#')), "a **Planted** menu"),
        ("a documented menu item, raw", write(MENUBAR, good_bar.replace('"Hide Deckhand"', 'r#"Hide Deckhand"#')), None),
        ("a documented shortcut after MENUS", write(MENUBAR, late % "cmd-h"), None),
        ("an undocumented shortcut after MENUS", write(MENUBAR, late % "ctrl-alt-shift-cmd-y"), "list shortcut ⌃⌥⇧⌘Y"),
        ("a shortcut in a menu bar's comment", write(MENUBAR, good_bar + '/* ("ctrl-alt-shift-cmd-y", Box::new(Hide)) */\n'), None),
        *((f"an undocumented User command, then {note!r}", insert(COMMANDS, specs, (spec % "User").replace(".User}", f".User {note}}}")),
           "mentions command `planted_command`")
          for note in ("/* was: who = .Internal */", "/* /* was: */ who = .Internal */", "/* who = .Internal,\n\t*/", "// was: who = .Internal\n\t")),
        ("an Internal command, once User", insert(COMMANDS, specs, (spec % "Internal").replace(".Internal},", ".Internal /* was: who = .User */},")), None),
        ("a comment with no end", insert(COMMANDS, specs, "\t/* who = .Internal\n"), Unreadable),
        ("an undocumented menu shortcut", menu(0, "ctrl-alt-shift-cmd-y"), "list shortcut ⌃⌥⇧⌘Y"),
        ("an undocumented menu", menu(1, "Planted"), "a **Planted** menu"),
        ("an undocumented menu item", menu(2, "Planted item"), "menu item 'Planted item'"),
        ("a menu item of no action", menu(3, "planted_id"), "planted_id is not in ACTIONS"),
        ("documented keys", write("window/defaults/keys.json", '{"cmd-k": "palette", "settings": ["cmd-,"]}'), None),
        ("undocumented keys", write("window/defaults/keys-x.json", '{"palette": "ctrl-alt-shift-cmd-y"}'), "list shortcut ⌃⌥⇧⌘Y"),
        ("keys that are not JSON", write("window/defaults/keys.json", "{"), Unreadable),
        ("a menu bar of another shape", write(MENUBAR, "fn menus() {}\n"), Unreadable),
        ("an action row of another shape", insert(ACTIONS, table, '    b("x"),\n'), Unreadable),
        ("a renamed command table", replace(COMMANDS, "COMMAND_SPECS :=", "SPECS :="), Unreadable),
        ("an emptied command table", replace(COMMANDS, specs, specs + "}\nOLD := [?]Command_Spec {\n"), Unreadable),
    ]
    failed = 0
    for name, plant, want in cases:
        with tempfile.TemporaryDirectory() as tmp:
            root = pathlib.Path(tmp)
            for path in (GUIDE, PROTOCOL, COMMANDS, ACTIONS, PALETTE, MACHINES):
                (root / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copy(ROOT / path, root / path)
            plant(root)
            try:
                gaps, _ = check(root)
                ok = gaps == [] if want is None else want is not Unreadable and len(gaps) == 1 and want in gaps[0]
            except Unreadable as e:
                gaps, ok = [str(e)], want is Unreadable
        if not ok:
            failed += 1
            print(f"check-docs-coverage: self-test: {name}: got {gaps[:3]}", file=sys.stderr)
    print(f"check-docs-coverage: self-test: {len(cases) - failed} of {len(cases)} cases as expected")
    return 1 if failed else 0


def main() -> int:
    args = sys.argv[1:]
    if args == ["--self-test"]:
        return self_test()
    if args and not (len(args) == 2 and args[0] == "--root"):
        print(__doc__, file=sys.stderr)
        return 2
    root = pathlib.Path(args[1]).resolve() if args else ROOT
    try:
        gaps, seen = check(root)
    except (Unreadable, OSError) as e:
        print(f"check-docs-coverage: {e}", file=sys.stderr)
        return 1
    for gap in gaps:
        print(gap)
    if gaps:
        print(f"check-docs-coverage: {len(gaps)} gaps ({seen})", file=sys.stderr)
        return 1
    print(f"check-docs-coverage: ok ({seen})")
    return 0


if __name__ == "__main__":
    sys.exit(main())

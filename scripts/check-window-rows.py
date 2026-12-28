#!/usr/bin/env python3
"""Has the window lost anything that v1's had? (docs/plans/rust-core-rewrite.md §5)

v1's own reader (scripts/parity_inventory.py) reads today's window/, and what it finds is compared with the
frozen list, docs/plans/v1-inventory.json: actions, menus, shortcuts, notices, questions, settings, controls,
panels, themes, layout and files. Gone or reworded is red, with the row's id. Nothing is built.

  check-window-rows.py [--junit FILE]     the check, and its cases by kind for check-parity.py --ran
  check-window-rows.py close --ran FILE…  close W5-B's rows that these results prove: v1's tests that passed under
                                          the same name, off v1's core, and the lists where being there is all a row says
  check-window-rows.py --self-test        take one of each away and see that its row, and no other, is named

What moved to another file is not lost; a notice or a question only within its panel or its crate. Whoever drops or rewords something on purpose says so in its row of
docs/plans/rust-core-parity.toml: closed by a test of its own (`progress`, `test`), or `changed by plan`. Then it is
not looked at here. An item of a group gets a row of its own for that. A row that this check closed is looked at for good.
It shows that something is there, never that it works. For rows that are still open it looks less closely, and whoever closes
such a row has it look closer: it doesn't see code and words inside a template's ${…}, a label without a small letter ("OK"), a
notice whose words are made elsewhere, another command that v2 has merged into the same one, nor a pill or a file's name that
is still said elsewhere; and it leaves out a row whose note begins with "without".
"""
import argparse
import collections
import contextlib
import fnmatch
import functools
import importlib
import io
import json
import pathlib
import re
import shutil
import sys
import tempfile
from xml.sax.saxutils import quoteattr

sys.dont_write_bytecode = True
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import parity_inventory as v1

parity = importlib.import_module("check-parity")
KINDS = ["action_dispatch", "window_action", "window_own_action", "menu_item", "shortcut", "window_key", "notice", "confirm", "settings_page", "control", "pill", "panel", "slot", "look", "store"]
# of these a row says only that something is there: its words, its place, its key
CLOSES = {"menu_item", "shortcut", "notice", "confirm", "settings_page", "panel", "slot", "look"}


class Window(v1.Inventory):
    """Only window/: the core's own files are no part of this, and go."""

    def files(self, *globs, tests=False):
        return super().files(*(g for g in globs if g.startswith("window/")), tests=tests)

    def one(self, path):
        return super().one(path) if (self.root / path).is_file() else sys.exit(f"check-window-rows: {path} is gone: v1's lists stand in it. Say in read() where they are now")

    def read(self, path):  # (without it, all that stood in it is gone)
        return super().read(path) if (self.root / path).is_file() else ""


def read(root):
    inv = Window(root)
    v1.OWN_ACTIONS = tuple(src.path for src in inv.files("window/src/**/*.rs"))  # (an action may move to a file of its own)
    v1.window_program(inv)
    v1.window_panels(inv)
    for look in [*inv.root.glob("window/defaults/themes/*.json"), *inv.root.glob("window/defaults/layouts/*.json")]:
        text = look.read_text()
        inv.add("look", look.relative_to(inv.root / "window/defaults").with_suffix("").as_posix(), look.relative_to(inv.root).as_posix(), f"{json.loads(text).get('label', json.loads(text)['name'])} | sha {v1.digest(text)}")
    v1.stores(inv)
    for src in inv.files(*v1.CODE):
        if not src.path.endswith("ghostty-sys/src/raw.rs"):
            v1.sentences(inv, src)
    return [i for i in inv.items if i["kind"] in KINDS]


def plain(text):
    """Without what a template puts in: that is code."""
    while (less := re.sub(r"\$\{[^{}]*\}", "$", text)) != text:
        text = less
    return text


def words(text):
    """What the code shows: its texts that begin with a capital. (v1's list cut some of the code off.)"""
    found = [a or b for part in plain(text).split(" ¦ ") for a, b in re.findall(r'"((?:[^"\\]|\\.)*)"|`((?:[^`\\]|\\.)*)`', part)]
    return tuple(w for w in found if re.match(r"[A-Z][^A-Z_]", w))


def folder(item):
    """The panel's, or the crate's."""
    return re.match(r"window/(?:defaults/panels/[^/]+|src|[^/]+/[^/:]+)", item["where"])[0]


def says(item, names):
    """What has to be there still, whatever file and code it is in now; None when the item says nothing by itself."""
    kind, text, name = item["kind"], item["text"], re.sub(r"#\d+$", "", item["id"]).rpartition(":")[2]
    if kind == "window_action":
        head, _, rest = text.partition(" | command ")
        command, _, guide = rest.partition(" | ")
        return kind, name, head, guide, names.get(command, command)
    if kind == "window_own_action":
        return kind, names.get(name, name)
    if kind == "store":
        return kind, name
    if kind == "control" or kind == "window_key" and ".js:" in item["where"]:
        return kind, folder(item), name
    if kind == "menu_item":
        return kind, item["menu"], text
    if kind == "shortcut":
        return kind, item["id"], text
    if kind in ("notice", "confirm"):
        if name == "call":  # its words are made elsewhere, or in the middle of the code
            return (kind, folder(item), *words(text)) if words(text) else None
        return kind, folder(item), plain(text)
    return kind, name if kind in ("panel", "slot", "look", "settings_page") else "", plain(text)


def in_menus(items):
    """Each menu item with the menu it stands under: the last title above it, a line with nothing but that."""
    menu = ""
    for item in sorted((i for i in items if i["kind"] == "menu_item"), key=lambda i: int(i["where"].rpartition(":")[2])):
        menu = item["text"] if item["text"].startswith('"') else menu
        item["menu"] = menu


# The frozen inventory predates #733. Check these exact v0.33.0 replacements (a00389a31)
# against their original row IDs; do not accept either spelling or change suite membership.
PANELS = "window/defaults/panels"
RELEASE_ROWS = {
    "look:themes/deckhand": "Deckhand | sha 005c86c418ad2ea5",
    "look:themes/ghostty": "Ghostty | sha aeca2a48e5aab303",
    "look:themes/standard": "Standard | sha 7d9290c2e74807b4",
    "look:themes/warm": "Warm | sha e910b2d0168e039c",
    "settings_page:alerts": "Notifications, Keys & Updates | in Workspace | found by alerts bell sound macos dock keyboard version download | settings none of the core",
}
# Some of the new words are indirect (the preview toast and project empty state),
# or on another control (Add folder is now the form's submit). Require the use too.
RELEASE_PANELS = {
    f"confirm:{PANELS}/atlas/log.js:Log:undo-them-all": (
        'ConfirmModal.new(this.confirm, "Undo eligible changes?"', '.confirm_label("Undo changes")'),
    f"control:{PANELS}/dry_dock/main.js:this-question-discard-changes-what-you-c": (
        'ConfirmModal.new(this.question, "Discard changes?", this.discarding)', '.confirm_label("Discard")',
        'askDiscard(next, message = "Your unsaved Dry Dock changes will be lost.")', '.on_confirm((cx) => this.next(cx))'),
    f"control:{PANELS}/kit_gallery/main.js:this-confirm-delete-nightly-audit-its-sc": (
        'ConfirmModal.new(this.confirm, "Delete “Nightly audit”?", "The job’s note moves to the Trash. Its past runs stay in the data folder.")', '.confirm_label("Delete job")'),
    f"control:{PANELS}/kit_gallery/main.js:this-modal-create-job": (
        'FormModal.new(this.modal, this.editing ? "Edit job" : "Create job")', '.submit_label(this.editing ? "Save changes" : "Create job")'),
    f"notice:{PANELS}/kit_gallery/main.js:KitGallery:job-created-preview-only": (
        'const message = this.editing ? "Changes saved (preview only)" : "Job created (preview only)";', 'toast(message, "success")'),
    f"control:{PANELS}/modals/chats.js:inbox": (
        'empty("inbox", query ? `No chat matches “${query}”` : "No chats yet", query ? "Try a different search." : agents.length ? "Choose an agent above to chat outside a project." : "Set up an agent to start a conversation.")',),
    f"control:{PANELS}/modals/fleet.js:layout-dashboard": (
        'empty("layout-dashboard", "No open sessions", "Start a session on this Mac or a connected machine to track it here.")',),
    f"control:{PANELS}/modals/message.js:message-circle": (
        'empty("message-circle", "No agent to write to", "Start a session to send a message to its agent.", Button.new("message-new").label("New session…")',),
    f"control:{PANELS}/modals/message.js:search": (
        'empty("search", "No agent found", "Try a different session, project or agent name.")',),
    f"control:{PANELS}/modals/projects.js:folder": (
        'some ? ["No matching projects", "Change the search or scope to see more projects."] : ["No projects yet", "Add a folder to start your first project."]', 'empty("folder", none, how)'),
    f"control:{PANELS}/overlays/main.js:new-add": (
        'Button.new("new-path").label(path ? "Use existing" : "Add by path")', '.submit_label(path ? "Add folder"', '.on_submit(() => void (path ? this.addFolder() : this.start()))'),
}


def lost(p, items, root):
    """[(kind, id, what became of it)] of what isn't there any more."""
    names = parity.command_names(p)
    in_menus(p.items)
    in_menus(items)
    owners, now, there = p.owners(), {i["id"]: i for i in items}, collections.Counter(says(i, names) for i in items)
    asked = collections.defaultdict(list)
    out = []

    @functools.cache
    def panel(path):
        files = [v1.mask(f.read_text(), "js") for f in sorted((root / path).rglob("*.js"))]
        return "\n".join(code for code, _, _ in files), "\n".join(text for _, _, text in files)

    shown = functools.cache(lambda path: plain(panel(path)[1]))

    for item in p.items:
        if item["kind"] in KINDS and item["where"].startswith("window/") and (said := says(item, names)):
            key = item["id"]
            if key in RELEASE_ROWS:
                if now.get(key, {}).get("text") != RELEASE_ROWS[key]:
                    out.append((item["kind"], key, f"expected v0.33.0: {RELEASE_ROWS[key]}"))
            elif key in RELEASE_PANELS:
                code, source = panel(folder(item))
                for part in RELEASE_PANELS[key]:
                    # Each fragment starts in code, not in a comment or a quoted example.
                    if not any(code[m.start()] == part[0] for m in re.finditer(re.escape(part), source)):
                        out.append((item["kind"], key, f"missing v0.33.0: {part}"))
                        break
            elif looked_at(owners[key]):
                asked[said].append(item)
                continue
            if key in now and says(now[key], names) == said:
                there[said] -= 1  # it stands for itself, not for another that is gone
    for said, these in asked.items():
        if short := len(these) - there[said]:
            these.sort(key=lambda i: i["id"] in now and says(now[i["id"]], names) == said)
            out += [(i["kind"], i["id"], f"reworded: {now[i['id']]['text'][:200]}\n      it was: {i['text'][:200]}" if i["id"] in now else f"gone. It was: {i['text'][:200]}") for i in these[:max(short, 0)]]
        for i in these[max(short, 0):] if said[0] == "control" else ():
            if missing := [w for w in words(i["text"]) if w not in shown(folder(i))]:
                out.append((i["kind"], i["id"], f"doesn't say {', '.join(map(repr, missing))} any more"))
    return sorted(out)


def looked_at(row):
    by = parity.listed(row, "test")
    return row.get("progress") == "suite" or row["status"] in ("kept", "merged") and not row.get("note", "").startswith("without ") and (parity.is_open(row) or any(t.startswith(f"v2:{parity.WINDOW_ROWS}::") for t in by))


def check(root, junit=None):
    p = parity.Parity(root)
    items = read(root)
    found = lost(p, items, root)
    report = parity.Report()
    parity.check_actions(p, report)
    for rule, why in report.faults:
        if rule == "action.registry" and any(why.startswith(id_ + ":") for _, id_, _ in found):
            continue
        found.append(("action_dispatch", rule, why))
    for _, id_, what in found:
        print(f"  {id_}\n      {what}")
    if found:
        print(f"check-window-rows: {len(found)} things of v1's window are gone or reworded. Put them back; or, if that is meant, say so in the row: a test of its own, or `changed by plan`")
    if junit:
        red = {kind for kind, _, _ in found}
        if red & {"window_action", "window_own_action"}:
            red.add("action_dispatch")
        cases = [f"<testcase name={quoteattr(kind)}>{'<failure/>' if kind in red else ''}</testcase>" for kind in KINDS]
        pathlib.Path(junit).write_text(f'<testsuites><testsuite name="{parity.WINDOW_ROWS}">\n' + "\n".join(cases) + "\n</testsuite></testsuites>\n")
    return found


# ---- closing rows --------------------------------------------------------------------------------------------

def on_v1(root, commands):
    """old(file): whether a Rust file of the window plays v1's core: it, or a file that it uses, names that one's crates; or
    it, or a helper of its tests, names v1's commands or reads v1's source."""
    crates = re.compile(r"\bdeckhand_(?:wire|core_client)\b")
    speaks = re.compile(r'(?:include_str!|repo_file)\([^)]*\.odin"|"(?:' + "|".join(sorted(commands)) + ')"')
    code, has = {}, collections.defaultdict(set)  # {file: (its crate, its text)}, {(crate, a module or what one declares): files}
    for top in [root / "window/src", *(root / "window/crates").glob("*")]:
        for f in top.rglob("*.rs"):
            if "vendor" not in f.parts:
                crate, text = "deckhand" if top.name == "src" else top.name.replace("-", "_"), re.sub(r"//.*", "", f.read_text())
                code[f] = crate, text
                declared = re.findall(r"(?m)^(?:pub(?:\([^)]*\))? )?(?:async |unsafe )*(?:struct|enum|fn|trait|type|const|static) (\w+)", text)
                for name in [f.parent.name if f.name in ("mod.rs", "lib.rs", "main.rs") else f.stem, *declared]:
                    has[crate, name].add(f)

    def used(f):
        crate, text = code[f]
        for of, path in re.findall(r"\b(crate|super|self|deckhand_\w+)::(\{[^;]*?\}|[\w:]+(?:\{[^;]*?\})?)", text):
            for name in re.findall(r"\w+", path):
                yield from has.get((of if of.startswith("deckhand_") else crate, name), ())
        for name in re.findall(r"(?m)^mod (\w+);", text):
            yield from (g for g in has.get((crate, name), ()) if f.parent in g.parents)
        if re.search(r"(?m)^use super::", text) and f.parent / "mod.rs" in code:
            yield f.parent / "mod.rs"

    @functools.cache
    def old(f):
        seen, todo = {f}, [f]
        while todo:
            for g in set(used(todo.pop())) - seen:
                seen.add(g)
                if "tests" in g.parts or g.name == "lib.rs":  # a test's helpers count with what they use in turn
                    todo.append(g)
        return any(crates.search(code[g][1]) or (g == f or "tests" in g.parts) and speaks.search(code[g][1]) for g in seen)
    return old


def old_panels(root):
    """(the panels' test files that play v1's core, the panels they are of): tests/ui-kit-baseline.json lists who does, or they read its source."""
    own = set(json.loads((root / "tests/ui-kit-baseline.json").read_text())["own_core"])
    texts = {f.name: f.read_text() for f in (root / "window/defaults/tests").glob("*.ts")}
    old = {name for name, text in texts.items() if name in own or '.odin"' in text or own & {f"{m}.ts" for m in re.findall(r'from "\./(\w+)"', text)}}
    return old, {panel for name in old for panel in re.findall(r"panels/(\w+)", texts[name])}


def rust_test(row, ran):
    """v1's test of the window's crates, as the results name it: the names it can have there."""
    _, path, name = row["id"].split(":", 2)
    m = re.fullmatch(r"window/(?:crates/([\w-]+)/)?(src|tests)/(.+?)(?:/mod)?\.rs", path)
    crate, top, inside = m[1] or "deckhand", m[2], m[3].replace("/", "::")
    suite = f"v2:{crate}::{inside}::" if top == "tests" else f"v2:{crate}::{'' if inside in ('lib', 'main') else inside + '::'}"
    return [t for t in ran if re.fullmatch(re.escape(suite) + r"(?:tests?::)?" + re.escape(name), t)]


def close(root, files):
    p, ran = parity.Parity(root), parity.results(files)
    old_rust = on_v1(root, {r["id"][8:] for r in p.rows if re.match(r"command:\w*_\w*$", r["id"])})  # (v2's have a point)
    items, (old, of_old), has = {i["id"]: i for i in p.items}, old_panels(root), parity.written(root)
    red = {id_ for _, id_, _ in lost(p, read(root), root)}
    closed, left = collections.Counter(), collections.Counter()

    def proof(row, kind):
        """(the test, why v1 can't be asked), or why there is none."""
        item = items.get(row["id"])
        if kind in CLOSES:
            path = item["where"].split(":")[0]
            if row["id"] in red or not looked_at(row):
                return "gone, reworded, or without a part of it"
            if kind == "settings_page" and "/" in row["id"]:
                return "a single setting: its page's lane shows that it works"
            if kind in ("notice", "confirm"):
                if row["id"].partition("#")[0].endswith(":call"):
                    return "its words are made elsewhere"
                if path.split("/")[3] in of_old if path.startswith("window/defaults/") else old_rust(root / path):
                    return "said by a file that is still on v1's core"
            return [f"v2:{parity.WINDOW_ROWS}::{kind}"], "a list of v1's window: the same words, place or key read from its source and from today's"
        if kind == "test_rust":
            path = root / row["id"].split(":")[1]
            if not path.exists() or old_rust(path):
                return "a test on v1's core"
            return rust_test(row, ran), "v1's own test of the window, unchanged in name, on code that has nothing of v1's core"
        if kind == "test_js" and "window/defaults/" in row["id"]:
            named = [t for t in ran if t.startswith("v2:window/defaults/") and t.partition("::")[2] == item["text"]]
            if any(t[3:].partition("::")[0].rpartition("/")[2] in old or "/lib/" in t for t in named):
                return "a test on v1's core"
            return named, "v1's own test of the panels, unchanged in name, on no core or on v2's"
        return "nothing here proves it"
    lines = (root / parity.ROWS).read_text().splitlines()
    at = {m[1]: n for n, line in enumerate(lines) if (m := re.match(r'  \{ id = "((?:[^"\\]|\\.)*)"', line))}
    for row in p.rows:
        kind = row["id"].partition(":")[0]
        if row["lane"] != "W5-B" or row["status"] != "kept" or not parity.is_open(row):
            continue
        found = proof(row, kind)
        if not isinstance(found, str) and not (len(found[0]) == 1 and ran.get(found[0][0]) and has(found[0][0])):
            found = "no pass of exactly this test among the results"
        if isinstance(found, str):
            left[kind, found] += 1
            continue
        closed[kind] += 1
        row.update(progress="done", test=found[0][0], no_v1_pass=found[1], v1_cases=[row["id"]])
        lines[at[json.dumps(row["id"], ensure_ascii=False)[1:-1]]] = "  { " + ", ".join(f"{f} = {json.dumps(row[f], ensure_ascii=False)}" for f in parity.ORDER if f in row) + " },"
    (root / parity.ROWS).write_text("\n".join(lines) + "\n")
    print("\n".join([*(f"closed {n:5}  {kind}" for kind, n in closed.most_common()), *(f"open   {n:5}  {kind}: {why}" for (kind, why), n in left.most_common())]))


# ---- does it see what is taken away? ------------------------------------------------------------------------

ACTIONS, MODEL, FORM, MENUS = "window/crates/deckhand-kit/src/actions.rs", "window/defaults/panels/settings/model.js", "window/defaults/panels/jobs/main.js", "window/src/menubar.rs"
TAKEN = [  # (what, [(file, its text, what stands there then)], the rows that are named, and no others)
    ("an action, a notice and a setting", [
        (ACTIONS, r'(?m)^    a\("add_cursor_above".*\n', ""),
        ("window/defaults/panels/atlas/log.js", r'toast\(`\$\{plural\(undone', 'say(`${plural(undone'),
        (MODEL, r'"Skills & prompts"', '"Skills"')],
     ["window_action:add_cursor_above", "notice:window/defaults/panels/atlas/log.js:Log:*", "settings_page:tools.0"]),
    ("a shortcut that is another", [("window/defaults/keys.json", r'"attention_view": "[^"]*"', '"attention_view": "alt-9"')], ["shortcut:keys:attention_view"]),
    ("a menu's word", [(MENUS, "About Deckhand", "About")], ["menu_item:about-about-deckhand"]),
    ("a button's word", [(FORM, '"Discard changes"', '"Discard"'), ("window/defaults/panels/update_bar/main.js", '"Quit Deckhand"', '"Quit"')], ["confirm:*:discard-changes", "control:window/defaults/panels/update_bar/main.js:*"]),
    ("a panel", [("window/defaults/panels/status_bar/panel.json", r'"order": 0', '"order": 1')], ["panel:status_bar"]),
    ("a notice that moved to another file", [("window/defaults/panels/atlas/log.js", r"(?s)\A(.*)\Z", ""), ("window/defaults/panels/atlas/diary.js", r"(?s)\A.*\Z", None)], []),
    ("a shortcut that only macOS keeps", [("window/defaults/keys.json", r'"attention_view": "[^"]*",', ""), ("window/defaults/keys-macos.json", r"\A\Z", '{"attention_view": "alt-cmd-."}')], ["shortcut:keys:attention_view"]),
    ("a menu item in another menu", [(MENUS, r'Run\("find_prev"\),\n', ""), (MENUS, r'(?=Run\("deck_view"\),)', 'Run("find_prev"),\n')], ["menu_item:find-prev"]),
    ("a menu item that does something else", [(MENUS, r"Box::new\(About\)", "Box::new(Quit)")], ["menu_item:about-about-deckhand"]),
    ("a question that another part of the window asks", [("window/crates/deckhand-kit/src/shells/form.rs", "What you changed here has not been saved", "Not saved"),
        ("window/defaults/panels/work/main.js", r"\Z", 'confirm("What you changed here has not been saved.");\n')], ["confirm:window/crates/deckhand-kit/src/shells/form.rs:*"]),
    ("a notice whose words only a row with a test of its own still says", [
        (parity.ROWS, r'(?<=KitGallery:would-run-commands-find-one-one-id-id-label", status = "kept", )', 'progress = "done", test = "v2:own", '),
        ("window/defaults/panels/kit_gallery/main.js", r'Would run “\$\{id\}”', "Ran it")], ["notice:*:KitGallery:would-run-id"]),
    ("a button's word that only a comment has", [("window/defaults/panels/update_bar/main.js", '"Try Again"', '"Retry" /* Try Again */')], ["control:*connect-again"]),
    ("a file that is gone", [("window/defaults/layouts/main.json", r"(?s)\A.*\Z", "")], ["slot:*"] * 8),
    ("the sixteen pre-#733 expectations do not pass for the release", [
        *((f"window/defaults/themes/{theme}.json", '"xxs": 2', '"xxs": 1') for theme in ("deckhand", "ghostty", "standard", "warm")),
        (MODEL, "alerts bell sound", "bell sound"),
        (f"{PANELS}/atlas/log.js", 'confirm_label\\("Undo changes"', 'confirm_label("Undo them all"'),
        (f"{PANELS}/dry_dock/main.js", "Your unsaved Dry Dock changes will be lost.", "What you changed here has not been saved."),
        (f"{PANELS}/kit_gallery/main.js", "The job’s note moves to the Trash", "Its schedule is removed"),
        (f"{PANELS}/kit_gallery/main.js", 'this.editing \\? "Edit job" : "Create job"', '"Create job"'),
        (f"{PANELS}/kit_gallery/main.js", 'toast\\(message, "success"\\)', '`toast(message, "success")`'),
        (f"{PANELS}/modals/chats.js", "Try a different search.", "Try another word."),
        (f"{PANELS}/modals/fleet.js", "Start a session on this Mac or a connected machine to track it here.", "What you start is listed here, on every machine."),
        (f"{PANELS}/modals/message.js", "Start a session to send a message to its agent.", "An agent that runs in a session is listed here."),
        (f"{PANELS}/modals/message.js", "Try a different session, project or agent name.", "No session, project or agent has these words."),
        (f"{PANELS}/modals/projects.js", "Add a folder to start your first project.", "Add a folder to start agents in it."),
        (f"{PANELS}/overlays/main.js", r"path \? this.addFolder\(\) : this.start\(\)", "this.start()"),
    ], [*RELEASE_ROWS, *RELEASE_PANELS]),
]


def self_test():
    failed = 0
    with tempfile.TemporaryDirectory() as made:
        for what, changes, wanted in TAKEN:
            root = pathlib.Path(made, "tree")
            shutil.rmtree(root, ignore_errors=True)
            shutil.copytree(parity.REPO / "window", root / "window", ignore=shutil.ignore_patterns("target", "vendor", "node_modules"))
            shutil.copytree(parity.REPO / "docs/plans", root / "docs/plans")
            before = ""
            for path, old, new in changes:
                text = (root / path).read_text() if (root / path).exists() else ""
                now, n = re.subn(old, lambda _: before if new is None else new, text, count=1)
                (root / path).write_text(now) if now else (root / path).unlink()
                before = text
                assert n == 1 and now != text, f"{what}: {path} has nothing like that to take away"
            with contextlib.redirect_stdout(io.StringIO()):
                ids = [id_ for _, id_, _ in check(root)]
            if len(ids) != len(wanted) or not all(fnmatch.filter(ids, one) for one in wanted):
                failed += 1
                print(f"NOT AS IT SHOULD BE: {what}\n  wanted: {wanted}\n  named: {ids}")
    print(f"check-window-rows --self-test: {len(TAKEN) - failed} of {len(TAKEN)} as they should be")
    return failed


def main():
    a = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    a.add_argument("do", nargs="?", choices=["close"])
    a.add_argument("--ran", nargs="+", default=[], metavar="FILE")
    a.add_argument("--junit", metavar="FILE")
    a.add_argument("--self-test", action="store_true")
    a = a.parse_args()
    if a.self_test:
        return 1 if self_test() else 0
    if a.do:
        close(parity.REPO, a.ran)
        return 0
    return 1 if check(parity.REPO, a.junit) else 0


if __name__ == "__main__":
    sys.exit(main())

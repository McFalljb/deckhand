"""Which stores there are, from three sides: the plan's tables (§4.1 to §4.3), v1's source and the fixture.

Each side is held against the others: a name in the plan or in v1's source that the fixture lacks is
a fault, and so is a file of the fixture that the plan doesn't name and UNNAMED doesn't explain. What
is left out on purpose is in the lists below, and an entry there that no longer applies is a fault too.
"""
import fnmatch
import os
import pathlib
import re
import sys

HERE = os.path.dirname(os.path.realpath(__file__))
REPO = os.path.dirname(os.path.dirname(HERE))
sys.path.append(f"{REPO}/scripts")

import parity_inventory  # noqa: E402  (W0-B's reader of v1's source)

# How the plan writes a place -> where the fixture has it. The jobs folder is one the user moved.
PLACES = [("<main folder>/jobs/", "home/elsewhere/jobs/"), ("<main folder>/", "home/deckhand/"), ("<data dir>/", "data/"), ("<run>/", "data/run/"), ("<pi agent dir>/", "home/.pi/agent/"),
          ("<account>/", "home/.claude*/"), ("<home>/", "home/.codex*/"), ("$COPILOT_HOME/", "home/.copilot/"), ("~/", "home/")]
# A store the plan names in words.
WORDS = {"Antigravity's seen and model caches": "antigravity/agy-{seen,models,model-lists}.json"}
# In code marks in those tables, and no file: a variable, a citation, a flag, a system service, a folder that is
# only a place (`<run>`), v2's own names.
NOT_A_FILE = re.compile(r"^[A-Z_]+$|^\$?\w+$|^<[^>]*>$|^(src|window|crates)/|\.odin|^-|/v2/|\.v2\.|-v2|^v2/|/agent-notes/|^dev\.|\.(service|scope|sock)$")
# Names of the plan's that can't be in a copy of the folders.
ELSEWHERE = {"deckhand-comments": "a folder in the system's temporary one", "ssh-*.ctl": "a socket of ssh's"}

# Names v1's source has for what is no store. Everything else there, but for what the parity list calls
# another program's, must be in the fixture.
# (memory.md: MEMORY.md as v1 compares it, in small letters; extensions/memory: a folder of our own Pi extension)
NO_STORE = set("""
. .. Contents Contents/Info.plist Contents/MacOS ../Helpers/Deckhand ../build.sh build.sh build-web.sh Cargo.toml absent default exe info share stat sudo tag ready
file.sig file.txt new.md out.txt tmp.txt sec-scan.md released-v1.json version.json ci.yml .editorconfig agents.override.md DeckhandEditor applying autostash MERGE_AUTOSTASH deckhand-tests-have-no-home deckhand-mod-host test-asid- test-holder-rev deckhand-shot.png
.local/share/pi-desk pi-desk pi-desk- pi-desk.app dev.pi-desk.app deckhand-core.service
memory.md extensions/memory
""".split())
# Half a file under its passing name, a socket, a folder in the system's temporary one: nothing an importer can meet and use.
PASSING = set("""
%s%s.app %s%s.json %s%s.sig .%s.deckhand-%d.tmp %s.%s.tmp %s.json %s.old %s.sig %s.tmp %srelease.json .%s.%d.%d.tmp .%s.%d.tmp .%s.tmp .deny-tools.tmp .mod-mem- .pending- .png.tmp .purge- .tmp-
png.tmp zip.sha256 job- job.plist core.sock successor.sock holder- holder-%s.sock ssh- comment- comment-%d-%d.png deckhand-comments deckhand-codex-XXXXXX deckhand-modexec- deckhand-run-
deckhand-subagents- dh-agydeny- dh-agymcp- dh-hook- dh-skill-verify-
""".split())
# v1 names these files by a pattern. The pattern alone would match anything, so each is known by where its source is.
BY_PLACE = {"<name>.log": ("window/crates/deckhand-app-tab/src/view.rs:", "data/apps/*.log"),  # what an app tab's program printed
            "<name>.error": ("window/crates/deckhand-shell/src/", "data/ui/*.error"),  # beside a panel that doesn't load
            "<name>.txt": ("window/src/script_host.rs:", None)}  # tree_dump: only a test asks for it, in a folder it names
# Files of the fixture that no table names, and why that is right.
UNNAMED = {
    "data/{core,instance}.lock": "§4.4 step 1: the importer takes them",
    "data/{jobs,services}/*/run.lock": "§4.5: held while one runs",
    "data/jobs/scheduler.log": "§4.2, in v2's column: the same file",
    "data/run/{core,holder,diagnostics}.log": "§4.3 says only: logs",
    "data/atlas/ATLAS.md.bak-*": "what the user had written before v1 put a new text there: it stays where it is",
    "data/a-file-v1-does-not-know.json": "not v1's: it must be left alone and listed",
    "home/elsewhere/papers/**": "the user's own files, in a folder opened by itself",
}
# These hold nothing: that they are there says it, or they were empty.
EMPTY = re.compile(r"\.lock$|/machines-reachable\.grant$|/stderr\.log$|/script\.err$|/instructions/pi\.md$|\.codex[^/]*/config\.toml$")


# ---- the plan ----

def plan_names(plan):
    """[(section, name as the plan writes it)]: what stands in code marks where a table of §4.1 to §4.3 says what v1 has."""
    out, section, column = [], "", 0
    for line in plan[plan.index("### 4.1 "):plan.index("### 4.4 ")].splitlines():
        if line.startswith("### "):
            section = "§" + line.split()[1]
        if not line.startswith("|"):
            column = None
            continue
        cells = [c.strip() for c in re.split(r"(?<!\\)\|", line)[1:-1]]
        if column is None:  # the table's first line
            column = next((i for i, c in enumerate(cells) if c == "v1" or c.startswith("Where")), 0)
            continue
        cell = cells[column]
        out += [(section, n) for n in re.findall(r"`([^`]+)`", cell) if not NOT_A_FILE.search(n) and n not in ELSEWHERE] + [(section, w) for w in WORDS if w in cell]
    return out


def patterns(name):
    """A name of the plan's as patterns of the fixture's paths, one for each {alternative}."""
    name = WORDS.get(name, name)
    for a, b in PLACES:
        name = name.replace(a, b)
    if m := re.search(r"\{([^{}]*)\}", name):
        return [p for x in m[1].split(",") for p in patterns(name[:m.start()] + x + name[m.end():])]
    name = re.sub(r"<[^>]*>|YYYY|MM|DD", "*", name).removesuffix("[.zst]").strip("/")
    body = "".join({"**/": "(?:.*/)?", "*": "[^/]*"}.get(x, re.escape(x)) for x in re.split(r"(\*\*/|\*)", name))
    return [re.compile(("" if re.match(r"(home|data)/", name) else "(?:.*/)?") + body + "(?:/.*)?$")]


# ---- the fixture ----

def fixture_files(top):
    """{path: whether there is something in it}, links included."""
    out = {}
    for p, dirs, files in os.walk(top):
        for f in files + [d for d in dirs if os.path.islink(f"{p}/{d}")]:
            path = f"{p}/{f}"
            out[os.path.relpath(path, top)] = os.path.islink(path) or os.path.getsize(path) > 0 or bool(EMPTY.search(path))
    return out


# ---- v1's source ----

def source_names(v1, parity):
    """({a name that v1 gives a file or folder of Deckhand's: where}, faults in the lists above)."""
    inv = parity_inventory.Inventory(pathlib.Path(v1))
    parity_inventory.stores(inv)
    found = {i["id"].removeprefix("store:"): i["where"] for i in inv.items}
    others = set(re.findall(r'id = "store:([^"]*)"[^\n]*note = "another program', parity))
    wrong = [f"stores.py leaves out {n}, and v1's source has no such name" for n in sorted((NO_STORE | PASSING | {*BY_PLACE}) - {*found})]
    if len(found) < 400:  # v0.32.0 has 481
        wrong.append(f"v1's source gives only {len(found)} names of files: it wasn't read right")
    return {n: w for n, w in found.items() if n not in others | NO_STORE | PASSING}, wrong


def glob_of(name, where):
    """The name as a pattern of whole parts of a path; None: it is no store. A fault as text when it can't be told."""
    if "<" in name:
        source, at = BY_PLACE.get(name, ("", None))
        return at if source and all(w.strip().startswith(source) for w in where.split(",")) else f"v1's source names {name} ({where}): say in stores.py (BY_PLACE) which files those are"
    glob = re.sub(r"%\w|X{6}", "*", name)
    return f"*/{glob}{'*' if re.search(r'[-.]$', glob) else ''}/*"


# ---- the three together ----

def compare(plan, parity, v1, top):
    """The faults, as text."""
    files, wrong, named = fixture_files(top), [], []
    for section, name in plan_names(plan):
        for p in patterns(name):
            if p.match("data/any/file") and p.match("home/other"):
                wrong.append(f"{section} of the plan names {name}, which could be any file")
                continue
            named.append(p)
            if not any(full and p.match(f) for f, full in files.items()):
                wrong.append(f"{section} of the plan names {name}, and the fixture has nothing there")
    names, stale = source_names(v1, parity)
    wrong += stale
    for name, where in names.items():
        glob = glob_of(name, where)
        if glob and glob.startswith("v1's source"):
            wrong.append(glob)
        elif glob and not any(fnmatch.fnmatchcase(f if "<" in name else f"/{f}/", glob) for f in files):
            wrong.append(f"v1's source names {name} ({where.split(',')[0]}), and the fixture has no such file")
    known = {n: patterns(n) for n in UNNAMED}
    ours = [f for f in files if re.match(r"data/|home/(deckhand|elsewhere)/", f) and not any(p.match(f) for p in named)]
    wrong += [f"no table of §4.1 to §4.3 names {f}, and stores.py (UNNAMED) doesn't say why" for f in sorted(ours) if not any(p.match(f) for ps in known.values() for p in ps)]
    wrong += [f"stores.py explains {n}, and the fixture has no such file, or the plan names it now" for n, ps in known.items() if not all(any(p.match(f) for f in ours) for p in ps)]
    return wrong

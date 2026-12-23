"""Which stores there are, from three sides: the plan's tables (§4.1 to §4.3), v1's source and the fixture.

A name in the plan or in v1's source that the fixture lacks is a fault. A file of the fixture that no
table of the plan names is only said: the plan has to decide what becomes of it.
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
# In code marks in those tables, and no file: a variable, a citation, a flag, a system service, v2's own names.
NOT_A_FILE = re.compile(r"^[A-Z_]+$|^\$?\w+$|^(src|window|crates)/|\.odin|^-|/v2/|\.v2\.|-v2|^dev\.|\.(service|scope|sock)$")

# Names v1's source has for what is no store. Everything else there, but for what the parity list calls
# another program's, must be in the fixture.
NO_STORE = set("""
. .. Contents Contents/Info.plist Contents/MacOS ../Helpers/Deckhand ../build.sh build.sh build-web.sh Cargo.toml absent default exe info share stat sudo tag ready
file.sig file.txt new.md out.txt tmp.txt sec-scan.md released-v1.json version.json ci.yml .editorconfig agents.override.md DeckhandEditor applying autostash MERGE_AUTOSTASH deckhand-tests-have-no-home deckhand-mod-host test-asid- test-holder-rev deckhand-shot.png
.local/share/pi-desk pi-desk pi-desk- pi-desk.app dev.pi-desk.app deckhand-core.service
""".split())
# Half a file under its passing name, a socket, a folder in the system's temporary one: nothing an importer can meet and use.
PASSING = set("""
%s%s.app %s%s.json %s%s.sig %s.%s.deckhand-%d.tmp .%s.deckhand-%d.tmp %s.%s.tmp %s.json %s.old %s.sig %s.tmp %srelease.json .%s.%d.%d.tmp .%s.%d.tmp .%s.tmp .deny-tools.tmp .mod-mem- .pending- .png.tmp .purge- .tmp-
png.tmp zip.sha256 job- job.plist core.sock successor.sock holder- holder-%s.sock ssh- comment- comment-%d-%d.png deckhand-comments deckhand-codex-XXXXXX deckhand-modexec- deckhand-run-
deckhand-subagents- dh-agydeny- dh-agymcp- dh-hook- dh-skill-verify-
""".split())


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
        out += [(section, n) for n in re.findall(r"`([^`]+)`", cell) if not NOT_A_FILE.search(n)] + [(section, w) for w in WORDS if w in cell]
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
            # a lock is empty as it should be
            out[os.path.relpath(path, top)] = os.path.islink(path) or os.path.getsize(path) > 0 or f.endswith(".lock")
    return out


# ---- v1's source ----

def source_names(v1, parity):
    """{a name that v1 gives a file or folder of Deckhand's: where}."""
    inv = parity_inventory.Inventory(pathlib.Path(v1))
    parity_inventory.stores(inv)
    others = set(re.findall(r'id = "store:([^"]*)"[^\n]*note = "another program', parity))
    return {i["id"].removeprefix("store:"): i["where"].split(",")[0] for i in inv.items if i["id"].removeprefix("store:") not in others | NO_STORE | PASSING}


def in_fixture(name, paths):
    """Whether a path of the fixture has the name, %d and the like (or XXXXXX) standing for anything, as whole parts of it."""
    glob = re.sub(r"%\w|X{6}", "*", name)
    glob += "*" if re.search(r"[-.]$", glob) else ""
    return any(fnmatch.fnmatchcase("/" + p + "/", f"*/{glob}/*") for p in paths)


# ---- the three together ----

def compare(plan, parity, v1, top):
    """(faults, the fixture's files that no table of the plan names)."""
    files, wrong, named = fixture_files(top), [], []
    for section, name in plan_names(plan):
        for p in patterns(name):
            named.append(p)
            if not any(full and p.match(f) for f, full in files.items()):
                wrong.append(f"{section} of the plan names {name}, and the fixture has nothing there")
    for name, where in source_names(v1, parity).items():
        if not in_fixture(name, files):
            wrong.append(f"v1's source names {name} ({where}), and the fixture has no such file")
    ours = [f for f in files if re.match(r"data/|home/(deckhand|elsewhere)/", f) and "does-not-know" not in f]
    return wrong, sorted(f for f in ours if not any(p.match(f) for p in named))

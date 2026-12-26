"""The broken variants: each is the whole fixture with one small change, by name.

`v2` says in one sentence what §4.4 of the plan asks for, `instead` and `truth` what make.py's
expected.json then has otherwise. What v1 makes of the change is checked with v1 itself: either it
shows what is there (`shows`), and then v2 must import it, however odd it looks; or the file is really
broken, and `sees` says what v1 shows instead.
"""
import json
import os
import shutil
import sqlite3
import sys

import whole

GONE = "unreadable"  # in expected.json: it can't be known, and is reported. Never the same as empty
REPORTED = "Named in the report and left as it is; everything else is imported."


class Only:
    """In a patch: this and nothing of what was there."""

    def __init__(self, value):
        self.value = value


class Variant:
    def __init__(self, do, says, v2, shows=(), sees=None, names=(), instead=None, truth=None, alone=True, late=False, fingerprint="", here=None):
        self.do, self.says, self.v2 = do, says, v2
        self.sees = sees  # {an answer of v1side.Look's: from the right answer, what v1 gives instead (make.fits)}
        self.shows = tuple(sees or shows)  # which of those answers it is about
        self.names = names if callable(names) else lambda d: list(names)  # what the report must name: a path in the data folder, a full one elsewhere, a timeline
        self.instead = instead or (lambda d: {})  # a merge patch (RFC 7396) on whole.expected()
        self.truth = truth or (lambda d: None)  # changes the description to what is in the files now
        self.alone = alone  # a run of v1 of its own; the others share one with every store damaged the same way
        self.late = late  # done to the copy v1 will use, because it couldn't be copied afterwards
        self.fingerprint = fingerprint  # against the whole fixture's (§4.4, the switch's record): "same" or "changed"
        self.here = here  # (description, OUT) -> faults: a check without v1, for what v1 can't be asked


def every(kind, d, file):
    """`held` for all jobs, services or plugins."""
    ids = {"job": [j["id"] for j in d["jobs"] if j.get("note") not in (whole.CURATOR, whole.NAP)], "service": ["u/" + s["slug"] for s in d["services"]], "plugin": [m["id"] for m in d["mods"]]}[kind]
    return {f"{kind}:{i}": file for i in ids}


# ---- JSON stores, each damaged in every way ----

def last_run(d):
    return f"jobs/harbor-report/runs/{d['jobs'][0]['runs'][-1]['name']}/meta.json"


LAST_RUN = "jobs/harbor-report/runs/LAST/meta.json"
STOPS = "The import stops and asks. No project, session or setting is imported, and none is invented. The settings hold the global pause and the spending limits, and say where the main folder is: nothing is looked for in the default place instead."
# file: (what v1 shows then, what depends on it in v2)
JSON = {
    "workspace.json": ({
        "projects": lambda g: ..., "sessions": lambda g: {}, "file_tabs": lambda g: {}, "history": lambda g: {}, "pinned": lambda g: [], "atlas": lambda g: "nothing…", "main_folder": lambda g: "",
        "accounts": lambda g: {**g, "claude": [], "codex": []}, "settings": lambda g: {**dict.fromkeys(g, ...), "agent_name": "", "job_limits": {}, "memory_project_links": [], "folders": {}}}, STOPS),
    "workspace-ids.json": ({"workspace_ids": lambda g: {k: g[k] for k in "12"}}, "The docks are imported without their numbers from here, and that is reported."),  # it begins to count again
    "project-harnesses.json": ({"project_harnesses": lambda g: "invalid"}, REPORTED),
    "harness-overlays.json": ({"overlays": lambda g: []}, REPORTED),
    "tool-catalog.json": ({"tool_choices": lambda g: "refused: …"}, REPORTED + " A project's tools aren't taken to be on because the file that turned them off can't be read."),
    "setup-templates.json": ({"templates": lambda g: [], "template_links": lambda g: 0}, REPORTED),
    "instruction-plans/evidence.json": ({"instruction_plans": lambda g: [{**p, "status": "none", "edited": False, "change_id": 0} for p in g]}, REPORTED + " Every managed instruction file counts as edited by the user until they say otherwise."),
    "dry_docks.json": ({"docks": lambda g: "refused: dry_docks.json …", "recipes": lambda g: {}}, REPORTED + " The folders under docks/ stay."),
    "machines.json": ({"machines": lambda g: {}}, REPORTED),
    "antigravity/accounts.json": ({"accounts": lambda g: {**g, "antigravity": ["default", "work"]}}, REPORTED + " It is a shared file, so v2 doesn't write it either."),  # what the folders tell
    "jobs/lantern-sweep/state.json": ({"jobs": lambda g: {**g, "lantern-sweep": {**g["lantern-sweep"], "due": ..., "paused": "", "last_run": "", "last_status": "", "last_headline": "", "recent": []}}},
                                      "That job stays paused, and the report says why."),
    LAST_RUN: ({"jobs": lambda g: {**g, "harbor-report": {**g["harbor-report"], "unread": 0, "runs": ("no answer…", dict(list(g["harbor-report"]["runs"].items())[:2]), {**g["harbor-report"]["runs"], max(g["harbor-report"]["runs"]): ...})}},
                "spent": lambda g: ("nothing…", round(g - 1.5, 6))},
               "All jobs stay paused: a spending limit is set, it adds up what every job cost, and what this run cost isn't known. The user can accept the gap. The other jobs' costs are known and kept."),
    "services.json": ({"services": lambda g: {}}, "Nothing starts from it."),
    "mod-state.json": ({"mods": lambda g: {i: {**m, "hold": "disabled", "approved": True, "archived": False} for i, m in g.items()}}, "No plugin starts from it, and the report says that which were turned off isn't known."),
    "skill-asset-manifests.json": ({"skill_trust": lambda g: dict.fromkeys(g, False)}, "Nobody reads it: the user is asked about the skills' extra files, as always."),
    "ledger.json": ({"ledger": lambda g: "refused: …"}, REPORTED + " The backups stay on disk."),
    "metrics/skill-stats.json": ({"skills": lambda g: {i: {**x, "uses": 0} for i, x in g.items()}}, REPORTED + " Uses aren't counted from zero without saying so."),
    "metrics/pending-proposals.json": ({"pending": lambda g: ("refused: …", [])}, REPORTED),
    "metrics/rejected-proposals.json": ({"rejected": lambda g: ("refused: …", [])}, REPORTED + " So a proposal the user turned down can come back; the report says that."),
    "adoption-backups/adopt_0a1b2c3d/manifest.json": ({"adoptions": lambda g: g[1:]}, REPORTED + " The backup beside it stays."),
    "update.json": ({"update_checks": lambda g: True}, "Whether v2 may look for updates by itself isn't known, so it doesn't before the user says so. The switch screen reads the old app's place here: without it, *Go back* shows the steps to reinstall."),
}


def stops(d):
    return Only({"import": "stops and asks", "secrets": d["secrets"]})


def of_state(d):
    """What only a job's state.json knows."""
    known = ("enabled", "runs", "unfinished_runs")
    return dict.fromkeys((k for k in whole.expected(d)["jobs"]["lantern-sweep"] if k not in known), GONE)


# file: what expected.json has otherwise when the file can't be read, where that isn't simply its answers above
INSTEAD = {
    "workspace.json": stops,
    "antigravity/accounts.json": lambda d: {"accounts": {"antigravity": GONE}},
    "jobs/lantern-sweep/state.json": lambda d: {"jobs": {"lantern-sweep": of_state(d)}, "held": {"job:lantern-sweep": "jobs/lantern-sweep/state.json"}},
    LAST_RUN: lambda d: {"spent": GONE, "jobs": {"harbor-report": {"runs": {d["jobs"][0]["runs"][-1]["name"]: GONE}}}, "held": every("job", d, last_run(d))},
    "services.json": lambda d: {"services": GONE, "held": every("service", d, "services.json")},
    "mod-state.json": lambda d: {"plugins": {m["id"]: {"hold": GONE, "archived": GONE} for m in d["mods"]}, "held": every("plugin", d, "mod-state.json")},
    "ledger.json": lambda d: {"ledger": GONE, "ledger_changes": GONE, "undo_unfinished": GONE},
    "skill-asset-manifests.json": lambda d: {},
    "metrics/skill-stats.json": lambda d: {"skills": {s["slug"]: {"uses": GONE} for s in d["skills"]}},
    "adoption-backups/adopt_0a1b2c3d/manifest.json": lambda d: {"adoptions": [a["id"] for a in d["adoptions"][1:]]},
    "update.json": lambda d: {"previous_app": GONE, "update_checks": GONE},
}


def swap_types(v):
    """The same keys, each with a value of another type."""
    if isinstance(v, dict):
        return {k: x if k in ("v", "version") else swap_types(x) for k, x in v.items()}
    if isinstance(v, list):
        return {"0": swap_types(v[0])} if v else "none"
    return [v] if isinstance(v, (str, bool)) else str(v)


def damaged(text, how):
    if how == "cut":
        return text[: len(text) * 6 // 10]
    if how == "corrupt":
        middle = text.index('"', len(text) // 3)
        return text[:middle] + "\x00\x01" + text[middle + 1:]
    if how == "empty":
        return ""
    v = json.loads(text)
    if how == "types":
        return whole.dumps(swap_types(v))
    v["version" if "version" in v else "v"] = 99
    return whole.dumps({**v, "a_later_key": {"kept": True}})


HOWS = {"cut": "is cut short", "corrupt": "has two bad bytes in the middle", "empty": "is empty", "types": "has every value of a wrong type", "newer": "says it is version 99",
        "locked": "can't be read (mode 000)", "linked": "is a symbolic link to a good copy"}


def damage(name, how):
    def do(d, fixture):
        path = f"{fixture}/data/{last_run(d) if name == LAST_RUN else name}"
        if how == "locked":
            os.chmod(path, 0)
        elif how == "linked":
            aside = f"{fixture}/home/moved/{name.replace('/', '_')}"
            os.makedirs(os.path.dirname(aside), exist_ok=True)
            os.replace(path, aside)
            os.symlink(f"{d['home']}/moved/{name.replace('/', '_')}", path)
        else:
            with open(path, encoding="utf-8") as f:
                text = f.read()
            with open(path, "w", encoding="utf-8") as f:
                f.write(damaged(text, how))
    return do


# Damage that isn't any to v1: it follows the link, or never looks at a version.
V1_FOLLOWS = ("workspace.json", "workspace-ids.json", "machines.json", "antigravity/accounts.json", "jobs/lantern-sweep/state.json", LAST_RUN, "update.json")
V1_LOOKS_AT_VERSION = ("workspace.json", "project-harnesses.json", "harness-overlays.json", "tool-catalog.json", "setup-templates.json", "dry_docks.json", "mod-state.json", "ledger.json")

VARIANTS = {}
ALONE = ("workspace.json", "ledger.json", LAST_RUN)  # what v1 shows of other stores depends on these
for _file, (_sees, _v2) in JSON.items():
    for _how, _says in HOWS.items():
        _fine = _how == "linked" and _file in V1_FOLLOWS or _how == "newer" and _file not in V1_LOOKS_AT_VERSION
        _more = {"shows": tuple(_sees)} if _fine else {
            "sees": _sees, "names": (lambda d: [last_run(d)]) if _file == LAST_RUN else [_file] if _file != "skill-asset-manifests.json" else [], "instead": INSTEAD.get(_file) or (lambda d, sees=_sees: dict.fromkeys(sees, GONE))}
        VARIANTS[f"{_file.removesuffix('.json').replace('/', '-')}-{_how}"] = Variant(
            damage(_file, _how), f"{_file} {_says}", "v1 reads it like any other, so it is imported." if _fine else _v2, alone=_file in ALONE, late=_how == "locked", **_more)


# ---- memory-timelines.db ----

DB = "memory-timelines.db"


def add(sql):
    """The database with more in it, as it lies on disk while v1 is killed: `sql` in the log, not in the file."""
    def do(d, fixture):
        path = f"{fixture}/data/{DB}"
        db = sqlite3.connect(path, isolation_level=None)
        db.execute("PRAGMA wal_autocheckpoint=0")
        sql(d, db)
        for end in ("", "-wal", "-shm"):
            shutil.copy(path + end, f"{path}{end}.copy")
        db.close()
        for end in ("", "-wal", "-shm"):
            os.replace(f"{path}{end}.copy", path + end)
            os.chmod(path + end, 0o600)
    return do


def later(d, n):
    """The same description with n entries more in one timeline; what was there stays as it is."""
    x = d["timelines"][d["uni"]]
    return {**d, "timelines": {**d["timelines"], d["uni"]: {**x, "later": [(d["now"] - 90, "job:harbor-report", "job"), (d["now"] - 30, "user", "user")][:n]}}}


def two_more(d, db):
    for n in (1, 2):  # two transactions: the last may be torn
        db.execute("BEGIN")
        for table, old, new in zip(("entries", "blocks"), *(whole.timeline_rows(later(d, m), d["uni"]) for m in (n - 1, n))):
            for row in [r for r in new if r not in old]:
                db.execute(f"INSERT INTO {table} VALUES({','.join('?' * (len(row) + 1))})", (d["uni"], *row))
        db.execute("COMMIT")


def torn_log(d, fixture):
    add(two_more)(d, fixture)
    path = f"{fixture}/data/{DB}-wal"
    os.truncate(path, os.path.getsize(path) - 100)


def hot_journal(d, fixture):
    """A transaction half written into the file, its way back in -journal."""
    path = f"{fixture}/data/{DB}"
    db = sqlite3.connect(path, isolation_level=None)
    db.execute("PRAGMA journal_mode=DELETE")
    db.execute("PRAGMA cache_size=1")
    db.execute("BEGIN")
    db.execute("UPDATE entries SET text = 'half written ' || text")
    db.execute("UPDATE blocks SET rev = rev + 100")
    for i in range(400):  # enough to push pages out to the file before the commit
        db.execute("INSERT INTO entries VALUES('half',?,0,'user','user',?)", (i, "x" * 200))
    for end in ("", "-journal"):
        shutil.copy(path + end, f"{path}{end}.copy")
    db.execute("ROLLBACK")
    db.close()
    for end in ("", "-journal"):
        os.replace(f"{path}{end}.copy", path + end)
        os.chmod(path + end, 0o600)


def sql(*statements):
    def do(d, fixture):
        db = sqlite3.connect(f"{fixture}/data/{DB}")
        for s in statements:
            db.execute(s, {"harbor": d["harbor"]} if ":harbor" in s else {})
        db.commit()
        db.close()
    return do


def raw(change):
    def do(d, fixture):
        path = f"{fixture}/data/{DB}"
        with open(path, "rb") as f:
            data = f.read()
        with open(path, "wb") as f:
            f.write(change(data))
    return do


SOME_OUT = "Every entry, summary and waiting block that can be read comes in. The report names the project and what is missing, until the user repairs it, retries or gives it up."
ALL_OUT = "No timeline is imported or started. The report names the file."


def timeline(name, do, says, v2, sees=None, damage=None, newer=0, fingerprint=""):
    """sees: what v1 answers about every timeline; damage: {a row of harbor's timeline: what is there now, None for nothing}."""
    def truth(d):
        d.update(later(d, newer))
        if damage:
            d["timelines"][d["harbor"]]["damage"] = damage
    if damage:  # v1 has a check for it (memory_tree_check) and doesn't run it: only its answers can tell
        more = {**({"sees": sees} if sees else {"shows": ("timelines", "timelines_take")}), "names": lambda d: [DB, d["harbor"]]}
    elif sees:
        more = {"sees": {"timelines": lambda g: dict.fromkeys(g, sees)}, "names": [DB], "instead": lambda d: {"timelines": GONE}}
    else:
        more = {"shows": ("timelines",)}
    VARIANTS[f"timelines-{name}"] = Variant(do, says, v2, truth=truth, late=name == "locked", fingerprint=fingerprint, **more)


timeline("log", add(two_more), "the newest entries are only in -wal, as after a crash", "Those entries are read too: the file is opened with its log (or copied with SQLite's backup), never alone.", newer=2, fingerprint="changed")
timeline("log-torn", torn_log, "-wal ends in the middle of its last transaction", "Everything up to the last whole transaction is imported.", newer=1)
timeline("repacked", sql("VACUUM"), "the file has other bytes and the same rows", "v1 wrote nothing new: the switch's record compares rows, not bytes.", fingerprint="same")
timeline("hot-journal", hot_journal, "a transaction is half written, with its -journal beside it", "The half-written transaction is undone in a copy. v1's file isn't changed, and what is imported is what was there before it.",
         sees="refused: attempt to write a readonly database")
VARIANTS["timelines-hot-journal"].instead, VARIANTS["timelines-hot-journal"].names = (lambda d: {}), (lambda d: [])  # v1 only looks; v2 can do better
timeline("cut", raw(lambda b: b[: len(b) * 6 // 10]), "the file is cut short", ALL_OUT, sees="refused: database disk image is malformed")
timeline("corrupt", raw(lambda b: b[:100] + b"\xff" * 4000 + b[4100:]), "its first page is overwritten", ALL_OUT, sees="refused: database disk image is malformed")
timeline("empty", raw(lambda b: b""), "the file has no bytes", ALL_OUT + " An empty file isn't a database v1 wrote.", sees={"entries": 0, "waiting": 0, "next": ""})
timeline("locked", lambda d, fixture: os.chmod(f"{fixture}/data/{DB}", 0), "the file can't be read (mode 000)", ALL_OUT, sees="refused: unable to open database file")
timeline("linked", damage(DB, "linked"), "the file is a symbolic link", ALL_OUT, sees="refused: invalid memory timelines file")
timeline("gap", sql("DELETE FROM entries WHERE scope = :harbor AND seq = 4"), "one project's entry is gone from the middle", SOME_OUT, damage={4: None},
         sees=dict.fromkeys(("timelines", "timelines_take"), lambda g: {p: "refused: …" if p.endswith("/harbor") else x for p, x in g.items()}))
timeline("block-gone", sql("DELETE FROM blocks WHERE scope = :harbor AND lo = 4 AND width = 4"), "one project's waiting block is gone, and every entry is there", SOME_OUT, damage={(4, 4): None})
timeline("child-waits", sql("UPDATE blocks SET summary = NULL, rev = 1 WHERE scope = :harbor AND lo = 0 AND width = 2"), "one project has a summary whose own half still waits for one, and every entry is there", SOME_OUT, damage={(0, 2): (0, 2, 1, None)})


# ---- jobs, sessions, folders ----

def cut_job(d, fixture):
    """The core was killed while the job's agent worked: events and no meta.json, and v1's state from before."""
    j, r = d["jobs"][0], {"name": f"{whole.stamp(d['now'] - 600)}-1", "at": d["now"] - 600}
    whole.put_run(whole.Tree(d, fixture), j, r, f"{d['data']}/jobs/{j['id']}/runs/{r['name']}", meta=False)


def stopped_run(d):
    return f"{whole.stamp(d['now'] - 600)}-1"


VARIANTS["job-stopped"] = Variant(
    cut_job, "a run has events but no meta.json: Deckhand died in the middle, and so did the agent", "The run is imported as one that didn't finish and isn't run again by itself. What it cost isn't known and a spending limit is set, so all jobs stay paused.",
    ("jobs",), truth=lambda d: d["jobs"][0].update(unfinished=[stopped_run(d)]), names=lambda d: [f"jobs/harbor-report/runs/{stopped_run(d)}"],
    instead=lambda d: {"spent": GONE, "held": every("job", d, f"jobs/harbor-report/runs/{stopped_run(d)}")})


def edit_workspace(change):
    def do(d, fixture):
        path = f"{fixture}/data/workspace.json"
        with open(path, encoding="utf-8") as f:
            w = json.load(f)
        change(d, w)
        with open(path, "w", encoding="utf-8") as f:
            f.write(whole.dumps(w))
    return do


def only_a_shell(d, w):
    w["open_sessions"] = [{"pi_session_id": whole.uid(77), "no_file": True, "cwd": d["harbor"], "session_dir": "", "project": d["harbor"], "active_tab": 1,
                           "tabs": [{"kind": "pi"}, {"kind": "shell", "title": "only me", "cwd": f"{d['harbor']}/src"}]}]


def only_shell(d):
    d["sessions"] = [{"agent": "pi", "id": whole.uid(77), "cwd": d["harbor"], "project": d["harbor"], "active": 1, "tabs": [("pi", {}, 0), ("shell", {"title": "only me", "cwd": f"{d['harbor']}/src"}, 0)]}]


VARIANTS["session-only-shell"] = Variant(edit_workspace(only_a_shell), "the only session has a shell and no conversation (no_file)", "The session is imported with its shell and that shell's folder.", ("sessions",), truth=only_shell)
VARIANTS["jobs-paused-all"] = Variant(edit_workspace(lambda d, w: w["settings"].update(jobs_paused=True)), "the user has paused all jobs", "All jobs stay paused.", ("jobs_paused_all", "jobs"),
                                      truth=lambda d: d.update(jobs_paused_all=True))
VARIANTS["settings-limits-bad"] = Variant(
    edit_workspace(lambda d, w: w["settings"].update(jobs_paused="yes", job_limits="none")), "the workspace is fine, but for the global pause and the spending limits: they are words",
    "All jobs stay paused until the user has said what the limits are. Everything else is imported.", names=["workspace.json"],
    sees={"jobs_paused_all": lambda g: False, "settings": lambda g: {**g, "job_limits": {}}}, instead=lambda d: {"jobs_paused_all": GONE, "settings": {"job_limits": GONE}, "held": every("job", d, "workspace.json")})


def older(d, w):
    st = w["settings"]
    st["notes_dir"] = st.pop("home_dir")
    st["learning_paused"] = True


VARIANTS["workspace-older"] = Variant(edit_workspace(older), "an older v1 wrote the workspace: notes_dir for the main folder, and learning_paused", "Both mean what they meant to v1: the same main folder, and Agent memory is off.",
                                      ("main_folder", "settings", "notes"), truth=lambda d: d["settings"].update(atlas_learns=False))


def set_aside(ago, saved, full):
    """Beside workspace.json, saved so many seconds ago, one that v1 couldn't read and put aside that long ago (the number in its name).
    full: there is still everything in the present one; otherwise it is as v1 begins."""
    def do(d, fixture):
        path = f"{fixture}/data/workspace.json"
        with open(path, encoding="utf-8") as f:
            text = f.read()
        aside = f"{path}.bad-{d['now'] - ago}"
        with open(aside, "w", encoding="utf-8") as f:
            f.write(damaged(text, "cut"))
        os.utime(aside, (d["now"] - ago - 5,) * 2)  # its last save: v1 only gives it another name
        if not full:
            with open(path, "w", encoding="utf-8") as f:
                f.write(whole.dumps({"v": 1, "projects": [{"cwd": d["harbor"]}], "open_sessions": [], "settings": {"setup_seen": True}}))
        os.utime(path, (d["now"] - saved,) * 2)
    return do


def aside(ago, saved, full):
    names = lambda d: [f"workspace.json.bad-{d['now'] - ago}"]  # noqa: E731
    return {"do": set_aside(ago, saved, full), "names": names, "here": lambda d, out: [] if os.path.exists(f"{out}/data/{names(d)[0]}") and os.path.getmtime(f"{out}/data/workspace.json") == d["now"] - saved else ["the two files' times aren't as said"]}


FULL = ("projects", "sessions", "settings")
VARIANTS["workspace-set-aside"] = Variant(
    **aside(60, 30, False), says="v1 couldn't read workspace.json a minute ago and put it aside. Thirty seconds ago it saved the almost empty one it began with", v2=STOPS + " The almost empty one isn't taken for the user's.",
    instead=stops, sees={k: JSON["workspace.json"][0][k] for k in ("sessions", "history", "pinned", "accounts", "main_folder", "settings")})
VARIANTS["workspace-set-aside-old"] = Variant(
    **aside(300 * whole.DAY, 60, True), says="v1 put a workspace.json aside 300 days ago. The present one is full and was saved a minute ago", v2="The present one is imported. The report names the old one, and it stays.", shows=FULL)
VARIANTS["workspace-set-aside-newer"] = Variant(  # v1 has no way to know, and shows the older one
    **aside(60, 3600, True), says="v1 put a workspace.json aside a minute ago. The present one is full, and was saved an hour ago: somebody has put a copy back", v2=STOPS + " The user says whether the older one will do.", instead=stops, shows=FULL)


OLD_PLACE = "Library/Application Support" if sys.platform == "darwin" else ".local/share"
OLD_NAMES = ("Deckhand", "pi-desk") if sys.platform == "darwin" else ("deckhand", "pi-desk")


def both_folders(d, fixture):
    """The data folder in its real place, a link where it was (the paths in it still hold), and the one from before the rename beside it."""
    place = f"{fixture}/home/{OLD_PLACE}"
    os.makedirs(f"{place}/{OLD_NAMES[1]}")
    os.rename(f"{fixture}/data", f"{place}/{OLD_NAMES[0]}")
    os.symlink(f"home/{OLD_PLACE}/{OLD_NAMES[0]}", f"{fixture}/data")
    with open(f"{place}/{OLD_NAMES[1]}/workspace.json", "w", encoding="utf-8") as f:
        f.write(whole.dumps({"v": 1, "projects": [{"cwd": d["closed"], "name": "From before", "added": True}], "open_sessions": [], "settings": {}}))
    open(f"{place}/{OLD_NAMES[1]}/core.lock", "w").close()


def both_there(d, out):
    at = [f"{out}/home/{OLD_PLACE}/{n}" for n in OLD_NAMES]
    texts = [open(f"{p}/workspace.json", encoding="utf-8").read() for p in at if os.path.isdir(p) and not os.path.islink(p)]
    return [] if len(set(texts)) == 2 and os.path.samefile(f"{out}/data", at[0]) else ["there aren't two real folders with different contents"]


VARIANTS["both-folders"] = Variant(
    both_folders, f"the data folder is home/{OLD_PLACE}/{OLD_NAMES[0]}, and {OLD_NAMES[1]} from before the rename is a real folder beside it, with another project",
    "v1's own rule: the new folder, unless a session holder still answers in the old one (the test starts one). It is asked once, before anything is stopped. Nothing of the two is mixed, and the report names the other.",
    here=both_there, names=lambda d: [f"{d['home']}/{OLD_PLACE}/{OLD_NAMES[1]}"], instead=lambda d: {"with_a_holder_in_the_old_folder": {"projects": [d["closed"]], "names": {d["closed"]: "From before"}, "sessions": {}}})
VARIANTS["overlays-gone"] = Variant(lambda d, fixture: os.remove(f"{fixture}/data/harness-overlays.json"), "harness-overlays.json isn't there yet: v1 makes it when it needs it",
                                    "Nothing is wrong. If it is there later, as in the whole fixture, v1 has run since: the switch's record has the names of files that weren't there.", ("overlays",), truth=lambda d: d.update(overlays=[]), fingerprint="changed")


# ---- memory ----

def memory_elsewhere(d, fixture):
    edit_workspace(lambda d, w: w["settings"]["folders"].update(memory=f"{d['home']}/elsewhere/memory"))(d, fixture)
    whole.Tree(d, fixture).put(f"{d['home']}/elsewhere/memory/USER.md", "- [kind:fact v:1 src:user] A decoy about a sextant. <!-- ^mem_000000ff -->\n")


def also_searched(d):
    d["settings"]["folders"]["memory"] = f"{d['home']}/elsewhere/memory"
    d["also_searched"] = [f"{d['home']}/elsewhere/memory"]


VARIANTS["memory-folder-set"] = Variant(memory_elsewhere, "the settings name another folder for memory, with one note in it",
                                        "The notes are the ones in <main folder>/memory: v1 writes and lists only those, whatever the setting says. The other folder is only searched, for the user and Atlas.", ("notes", "memory_search", "settings"), truth=also_searched)


def no_main_folder(d):
    del d["settings"]["home_dir"]
    d["settings"]["folders"]["chats"] = d["chats"]  # chats_dir, an older v1's word, counts where no main folder has them
    d.update(notes={}, archive=[], skills=[], memory_dir="")


VARIANTS["main-folder-none"] = Variant(
    edit_workspace(lambda d, w: w["settings"].pop("home_dir")), "no main folder is set, and there are timelines", "The timelines are imported all the same, and v2's notes go to <data dir>/v2/notes/. The files that lie in the old main folder aren't looked for.",
    ("main_folder", "notes", "skills", "timelines"), truth=no_main_folder, instead=lambda d: {"instructions": []})
VARIANTS["skills-seen-gone"] = Variant(lambda d, fixture: os.remove(f"{fixture}/data/metrics/codex-skill-seen.txt"), "metrics/codex-skill-seen.txt is missing",
                                       "The first index build counts no uses, so a draft skill stays a draft.", instead=lambda d: {"skill_uses_seen": 0},
                                       sees={"skills": lambda g: {**g, "tide-table": {"status": "active", "version": 1, "uses": 3}}})  # v1 counts one again, and that switches it on


def without(d, file, lines=None):
    """The notes of whole.expected() without those of a file, or of some lines of it."""
    return Only({i: n for (i, f, at, *_), n in zip([n for n in whole.notes(d) if n[1] != "ARCHIVE.md"], whole.expected(d)["notes"].values()) if f != file or lines and at not in lines})


def locked_note(file):
    return lambda d, fixture: os.chmod(f"{fixture}{d['memory_dir'][len(d['root']):]}/{file}", 0)


def bad_line(d, fixture):
    path = f"{fixture}{d['memory_dir'][len(d['root']):]}/recall/lesson.md"
    with open(path, encoding="utf-8") as f:
        lines = f.read().split("\n")
    lines[1] = lines[1][:40]
    with open(path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines))


VARIANTS["note-file-locked"] = Variant(
    locked_note("recall/fact.md"), "recall/fact.md can't be read (mode 000)", "Every other note is imported, and the report names the file.", late=True, names=lambda d: [f"{d['memory_dir']}/recall/fact.md"],
    instead=lambda d: {"notes": without(d, "recall/fact.md"), "notes_unreadable": {"recall/fact.md": "all"}}, sees={"notes": lambda g: {i: n for i, n in g.items() if n["file"] != "memory/recall/fact.md"}})
VARIANTS["note-line-bad"] = Variant(
    bad_line, "the second line of recall/lesson.md is cut short, between two good ones", "Both good notes are imported, and the report names the file and the line.", names=lambda d: [f"{d['memory_dir']}/recall/lesson.md", "2"],
    instead=lambda d: {"notes": without(d, "recall/lesson.md", [2]), "notes_unreadable": {"recall/lesson.md": [2]}}, sees={"notes": lambda g: {i: n for i, n in g.items() if (n["file"], n["line"]) != ("memory/recall/lesson.md", 2)}})
VARIANTS["forgotten-locked"] = Variant(
    locked_note("FORGOTTEN.md"), "FORGOTTEN.md can't be read (mode 000)", "No note, archived one or timeline entry comes in before the user has decided: which of them were to be forgotten isn't known.", late=True,
    names=lambda d: [f"{d['memory_dir']}/FORGOTTEN.md"], instead=lambda d: {"notes_archived": GONE, "notes_in_the_backup_only": GONE, "held": {"notes": f"{d['memory_dir']}/FORGOTTEN.md", "timelines": f"{d['memory_dir']}/FORGOTTEN.md"}},
    sees={"timelines_take": lambda g: dict.fromkeys(g, "refused: …")})


CHANGED = ("The harbour build needs a barometer.", "The harbour build needs a barometer and a wind vane.")


def change_note(d, fixture):
    path = f"{fixture}{d['memory_dir'][len(d['root']):]}/recall/fact.md"
    with open(path, encoding="utf-8") as f:
        text = f.read()
    with open(path, "w", encoding="utf-8") as f:
        f.write(text.replace(f"v:3 src:user] {CHANGED[0]}", f"v:4 src:user] {CHANGED[1]}"))


def note_changed(d):
    kind, _, x = d["notes"]["recall/fact.md"][0]
    d["older_note"] = list(whole.expected(d)["notes"].items())[len(d["notes"]["USER.md"])]
    d["notes"]["recall/fact.md"][0] = (kind, CHANGED[1], {**x, "v": 4})


VARIANTS["note-changed"] = Variant(
    change_note, "the text of one note is another than in the whole fixture, under the same id", "Imported alone: like any note. Imported a second time, after the whole fixture: the changed note comes in beside the older one, the report lists it, and nothing else is added or comes back.",
    ("notes",), truth=note_changed, names=lambda d: [d["older_note"][0]], instead=lambda d: {"after_the_whole_fixture": {"kept_beside_it": dict([d["older_note"]])}})


# ---- Deckhand's own jobs, and an Undo that stopped ----

EDIT = "\nAlso read the log.\n"


def edit_own_notes(d, fixture):
    for j in own_jobs(d):
        with open(f"{fixture}{d['jobs_dir'][len(d['root']):]}/{j['slug']}.md", "a", encoding="utf-8") as f:
            f.write(EDIT)


def own_jobs(d):
    return [j for j in d["jobs"] if "note" in j]


VARIANTS["own-jobs-edited"] = Variant(
    edit_own_notes, "the user has added a line to both job notes that Deckhand made itself", "Both are imported, paused, and the report says why.", ("jobs",), names=lambda d: [f"{d['jobs_dir']}/{j['slug']}.md" for j in own_jobs(d)],
    truth=lambda d: [j.update(note=j["note"] + EDIT) for j in own_jobs(d)], instead=lambda d: {"held": {f"job:{j['id']}": f"{d['jobs_dir']}/{j['slug']}.md" for j in own_jobs(d)}})
VARIANTS["own-job-deleted"] = Variant(
    lambda d, fixture: os.remove(f"{fixture}{d['jobs_dir'][len(d['root']):]}/memory-nap-drainer.md"), "the user has deleted a job that Deckhand made itself; its marker in metrics/ is there", "It doesn't come back.", ("jobs",),
    truth=lambda d: d.update(jobs=[j for j in d["jobs"] if j["id"] != "memory-nap-drainer"]))

UNDONE = ("rule:global/AGENTS.md", "skill:release-notes", "skill:old-lamp")  # changed together, and to be undone together


def stop_undo(blocked):
    """The files as an Undo of three left them that ended after the first, and the record it keeps in the ledger (src/core/ledger.odin, ledger_write_groups)."""
    def do(d, fixture):
        path = f"{fixture}/data/ledger.json"
        with open(path, encoding="utf-8") as f:
            led = json.load(f)
        first, seal, members = led["next_change_id"] + 1, "deckhand-undo-v1:", ""
        for i, e in enumerate(led["entries"][[x["id"] for x in led["entries"]].index(name)] for name in UNDONE):
            file = fixture + e["path"][len(d["root"]):]
            with open(file, encoding="utf-8") as f:
                now = f.read()
            before, names = now + "\nBefore the change.\n", [f"{d['now'] - 900}-{whole.sha(e['id'] + x)[:12]}.bak" for x in ("undo", "now")]
            for name, text in zip(names, (before, now)):
                whole.Tree(d, fixture).data(f"ledger-backups/{name}", text)
            if i == 0:
                with open(file, "w", encoding="utf-8") as f:
                    f.write(before)
            e.update(hash=whole.ledger_hash(now), prev_hash=whole.ledger_hash(before), prev_snapshot_path=names[0], snapshot_path=names[1], ts=d["now"] - 900, change_id=first + i)
            seal += "0:0:" + whole.dumps(e)
            members += f",{first + i}:0:0:{names[0]}:{names[1]}"
            if not blocked:  # one that still has them is in conflict with the record
                e["prev_snapshot_path"] = ""
                del e["snapshot_path"]
            led["changes"].append({"change_id": first + i, "entry_id": e["id"], "kind": e["kind"], "action": "recorded", "who": "user", "why": "asked", "diff_summary": "three at once", "ts": d["now"] - 900,
                                   "undoable": True, "linked_change_id": 2**62, "group_id": first})
        led["next_change_id"] = first + 2
        rows = whole.sha(seal) + "R" + members
        led["undo_v1"] = whole.sha(rows) + rows
        with open(path, "w", encoding="utf-8") as f:
            f.write(whole.dumps(led))
    return do


for _name, _blocked, _says in (("restoring", False, "an Undo of three files stopped after the first: that one is old again, a skill and another are still new"), ("blocked", True, "the record of an unfinished Undo of three files doesn't fit the rest of the ledger")):
    VARIANTS[f"undo-{_name}"] = Variant(
        stop_undo(_blocked), _says, "The history is imported. What the Undo touched stays off, isn't exported and isn't changed until the user has looked at it, and the report names it.", ("ledger", "undo"),
        truth=lambda d, name=_name: d.update(undo=[{"phase": name, "touched": list(UNDONE), "change": len(d["ledger"]) + 1}]), names=["ledger.json", *UNDONE], instead=lambda d: {"held": dict.fromkeys(UNDONE, "ledger.json")})


# ---- definitions and unsaved edits ----

def cut_text(name):
    def do(d, fixture):
        path = f"{fixture}/data/{name}"
        os.truncate(path, os.path.getsize(path) * 6 // 10)
    return do


VARIANTS["mod-toml-cut"] = Variant(cut_text("mods/word-count/mod.toml"), "a mod's mod.toml is cut short", "That plugin isn't installed and nothing starts from it.", names=["mods/word-count/mod.toml"],
                                   instead=lambda d: {"plugins": {"word-count": GONE}, "held": {"plugin:word-count": "mods/word-count/mod.toml"}}, sees={"mods": lambda g: {**g, "word-count": {**g["word-count"], "error": True}}})
VARIANTS["service-toml-cut"] = Variant(cut_text("services/lamp/service.toml"), "a service's service.toml is cut short: no longer the bytes the user approved", "Nothing starts from it until the user has looked at it.",
                                       names=["services/lamp/service.toml"], instead=lambda d: {"services": {"u/lamp": {"definition": GONE}}, "held": {"service:u/lamp": "services/lamp/service.toml"}},
                                       sees={"services": lambda g: {**g, "u/lamp": {**g["u/lamp"], "changed": True}}})


def recovery(change):
    def do(d, fixture):
        path = f"{fixture}/data/{whole.journal_name(d, 0)}"
        with open(path, "rb") as f:
            data = f.read()
        with open(path, "wb") as f:
            f.write(change(data))
    return do


def last_change_lost(d):
    d["recovery"][0].update(text=d["recovery"][0]["snap"], changes=[])


VARIANTS["recovery-torn"] = Variant(recovery(lambda b: b[:-20]), "an unsaved file's last change is half written, as after a crash", "The text up to the last whole change is offered.", ("recovery",), truth=last_change_lost)
VARIANTS["recovery-corrupt"] = Variant(recovery(lambda b: b"\0" + b[1:]), "an unsaved file's first line can't be read", "It is named in the report and stays: it may be the only copy of what the user typed.",
                                       names=lambda d: [whole.journal_name(d, 0)], instead=lambda d: {"recovery": {whole.journal_name(d, 0): GONE}}, sees={"recovery": lambda g: dict(list(g.items())[1:])})  # v1 deletes it

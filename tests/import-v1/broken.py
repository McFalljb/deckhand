"""The broken variants: each is the whole fixture with one small change, by name.

What v1 does with each is observed, not guessed: `make.py --check` compares it with observed.json.
What v2 must do is §4.4 of the plan, in one sentence each (`v2`).
"""
import json
import os
import shutil
import sqlite3

import whole

HERE = os.path.dirname(os.path.realpath(__file__))
REPORTED = "Named in the report and left as it is; everything else is imported."


class Variant:
    def __init__(self, do, says, v2, shows, files=(), alone=True, nudge=False, hold="", real_root=True, instead=None, late=False, only=False):
        self.do, self.says, self.v2 = do, says, v2
        self.shows = shows  # which of v1side.Look's answers it is about
        self.files = files  # and which files
        self.alone = alone  # a run of v1 of its own; the others share one with every store damaged the same way
        self.nudge, self.hold = nudge, hold
        self.instead = instead or {}  # expected.json's values that are others here: a merge patch, or a function of the description
        self.only = only  # v1 is asked for `shows` and nothing else
        self.late = late  # done to the copy v1 will use, because it couldn't be copied afterwards
        self.real_root = real_root  # False: v1 can't be started on it in the isolation


# ---- JSON stores, each damaged in every way ----

LAST_RUN = "jobs/harbor-report/runs/LAST/meta.json"
# file: (which answers show it, what depends on it in v2)
JSON = {
    "workspace.json": (("projects", "sessions", "history", "accounts", "settings", "pinned", "atlas_session"),
                       "No project, session or setting is imported and none is invented. The settings hold the global pause and the spending limits, so all jobs stay paused. They also say where the main folder and its parts are: notes and jobs aren't looked for in the default place instead."),
    "workspace-ids.json": ((), "The docks are imported without their numbers from here, and that is reported."),
    "project-harnesses.json": (("project_harnesses",), REPORTED),
    "harness-overlays.json": (("overlays",), REPORTED),
    "tool-catalog.json": (("tool_choices",), REPORTED + " A project's tools aren't taken to be on because the file that turned them off can't be read."),
    "setup-templates.json": (("templates", "template_links"), REPORTED),
    "instruction-plans/evidence.json": (("instruction_plans",), REPORTED + " Every managed instruction file counts as edited by the user until they say otherwise."),
    "dry_docks.json": (("docks", "recipes"), REPORTED + " The folders under docks/ stay."),
    "machines.json": (("machines",), REPORTED),
    "antigravity/accounts.json": (("accounts",), REPORTED + " It is a shared file, so v2 doesn't write it either."),
    "jobs/lantern-sweep/state.json": (("jobs",), "That job stays paused, and the report says why."),
    LAST_RUN: (("jobs", "spent"), "That job stays paused: what the run cost and whether it was read aren't known."),
    "services.json": (("services",), "Nothing starts from it."),
    "mod-state.json": (("mods",), "No plugin starts from it: each asks for approval anyway."),
    "skill-asset-manifests.json": (("skill_trust",), REPORTED + " The skills' extra files count as not trusted."),
    "ledger.json": (("ledger",), REPORTED + " The backups stay on disk."),
    "metrics/skill-stats.json": (("skills",), REPORTED + " Uses aren't counted from zero without saying so."),
    "metrics/pending-proposals.json": (("pending",), REPORTED),
    "metrics/rejected-proposals.json": (("rejected",), REPORTED + " So a proposal the user turned down can come back; the report says that."),
    "adoption-backups/adopt_0a1b2c3d/manifest.json": (("adoptions",), REPORTED + " The backup beside it stays."),
    "update.json": (("update",), "Not imported. The switch screen reads it for the old app's place: without it, *Go back* shows the steps to reinstall."),
    "grants.json": (("grants",), "Not imported, so nothing changes."),
    "web-devices.json": (("browsers",), "Not imported, so nothing changes."),
}


GONE = "unreadable"
# file: what expected.json has otherwise when the file can't be read, where that isn't simply its answers above
INSTEAD = {
    "workspace.json": lambda d: {**dict.fromkeys(("projects", "names", "pinned", "hidden", "sessions", "atlas_session", "history", "settings"), GONE), "accounts": {"claude": GONE, "codex": GONE},
                                 "jobs": {j["id"]: {"paused": GONE} for j in d["jobs"]}},
    "workspace-ids.json": lambda d: {"workspace_ids": GONE},
    "antigravity/accounts.json": lambda d: {"accounts": {"antigravity": GONE}},
    "jobs/lantern-sweep/state.json": lambda d: {"jobs": {"lantern-sweep": dict.fromkeys(("due", "paused", "failures", "needs_you", "handled"), GONE)}},
    LAST_RUN: lambda d: {"spent": GONE, "jobs": {"harbor-report": {"paused": GONE, "unread": GONE}}},
    "ledger.json": lambda d: {"ledger": GONE, "ledger_changes": GONE},
    "skill-asset-manifests.json": lambda d: {},
    "metrics/skill-stats.json": lambda d: {"skills": {s["slug"]: {"uses": GONE} for s in d["skills"]}},
    "adoption-backups/adopt_0a1b2c3d/manifest.json": lambda d: {"adoptions": [a["id"] for a in d["adoptions"][1:]]},
    "update.json": lambda d: {}, "grants.json": lambda d: {}, "web-devices.json": lambda d: {},
}


def place(d, fixture, name):
    last = d["jobs"][0]["runs"][-1]["name"]
    return f"{fixture}/data/{name.replace('LAST', last)}"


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
        path = place(d, fixture, name)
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


VARIANTS = {}
ALONE = ("workspace.json", "ledger.json", LAST_RUN)  # what v1 shows of other stores depends on these
for _file, (_shows, _v2) in JSON.items():
    for _how, _says in HOWS.items():
        VARIANTS[f"{_file.removesuffix('.json').replace('/', '-')}-{_how}"] = Variant(
            damage(_file, _how), f"{_file} {_says}", _v2, _shows, (_file,), alone=_file in ALONE, only=_file == LAST_RUN, late=_how == "locked", nudge=_file != "workspace.json",
                                                                                                instead=INSTEAD.get(_file) or dict.fromkeys(_shows, GONE))


# ---- memory-timelines.db ----

DB = "memory-timelines.db"
SCOPES = ("timelines",)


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


def two_more(d, db):
    for seq in (3, 4):  # two transactions: the last may be torn
        db.execute("BEGIN")
        db.execute("INSERT INTO entries VALUES(?,?,?,?,?,?)", (d["uni"], seq, d["now"], "user", "user", whole.entry(d["uni"], seq)))
        if seq == 3:
            db.execute("INSERT INTO blocks VALUES(?,2,2,0,NULL)", (d["uni"],))
            db.execute("INSERT INTO blocks VALUES(?,0,4,0,NULL)", (d["uni"],))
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


READ_ONLY = "That timeline is read-only or unavailable, and the others are imported. No new entry starts a second history."
ALL_OUT = "No timeline is imported or started. The report names the file, and new entries wait."


def timeline(name, do, says, v2, instead):
    VARIANTS[f"timelines-{name}"] = Variant(do, says, v2, SCOPES, (DB,), nudge=True, instead=instead, late=name == "locked")


def more(n):
    """`two_more` of the smallest timeline, up to n entries."""
    return lambda d: {"timelines": {d["uni"]: {"entries": n, "waiting": {f"{lo}+{w}": 0 for lo, w in whole.blocks(n) if lo + w > 2}}}}


def one_out(d):
    return {"timelines": {d["harbor"]: GONE}}


NO_LINES = {"timelines": GONE}


timeline("log", add(two_more), "the newest entries are only in -wal, as after a crash", "Those entries are read too: the file is opened with its log (or copied with SQLite's backup), never alone.", more(5))
timeline("log-torn", torn_log, "-wal ends in the middle of its last transaction", "Everything up to the last whole transaction is imported.", more(4))
timeline("hot-journal", hot_journal, "a transaction is half written, with its -journal beside it", "The half-written transaction is undone in a copy. v1's file isn't changed, and what is imported is what was there before it.", {})
timeline("cut", raw(lambda b: b[: len(b) * 6 // 10]), "the file is cut short", ALL_OUT, NO_LINES)
timeline("corrupt", raw(lambda b: b[:100] + b"\xff" * 4000 + b[4100:]), "its first page is overwritten", ALL_OUT, NO_LINES)
timeline("empty", raw(lambda b: b""), "the file has no bytes", ALL_OUT + " An empty file isn't a database v1 wrote.", NO_LINES)
timeline("locked", lambda d, fixture: os.chmod(f"{fixture}/data/{DB}", 0), "the file can't be read (mode 000)", ALL_OUT, NO_LINES)
timeline("linked", damage(DB, "linked"), "the file is a symbolic link", ALL_OUT, NO_LINES)
timeline("gap", sql("DELETE FROM entries WHERE scope = :harbor AND seq = 4"), "one project's entry is gone from the middle", READ_ONLY, one_out)
timeline("block-gone", sql("DELETE FROM blocks WHERE scope = :harbor AND lo = 4 AND width = 4"), "one project's waiting block is gone", READ_ONLY, one_out)
timeline("child-waits", sql("UPDATE blocks SET summary = NULL, rev = 1 WHERE scope = :harbor AND lo = 0 AND width = 2"), "one project has a summary whose own half still waits for one", READ_ONLY, one_out)


# ---- jobs, sessions, folders ----

def cut_job(d, fixture):
    """The core was killed while the job's agent worked: events and no meta.json, and v1's state from before."""
    j = d["jobs"][0]
    r = {"name": f"{whole.stamp(d['now'] - 600)}-1", "at": d["now"] - 600}
    t = whole.Tree(d, fixture)
    whole.put_run(t, j, r, f"{d['data']}/jobs/{j['id']}/runs/{r['name']}", meta=False)


def unfinished(d):
    return {"jobs": {"harbor-report": {"unfinished": [f"{whole.stamp(d['now'] - 600)}-1"]}}}


VARIANTS["job-stopped"] = Variant(cut_job, "a run has events but no meta.json: Deckhand died in the middle, and so did the agent",
                                  "The run is imported as one that didn't finish and is reported. It isn't run again by itself.", ("jobs",), instead=unfinished)
VARIANTS["job-running"] = Variant(cut_job, "the same, and the job's agent still lives: it holds run.lock",
                                  "Never reached: the switch stops the agent first (§4.5). An importer that finds the lock held stops.", ("jobs", "job_run_again"), hold="jobs/harbor-report/run.lock", instead=unfinished)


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


VARIANTS["session-only-shell"] = Variant(edit_workspace(only_a_shell), "the only session has a shell and no conversation (no_file)", "The session is imported with its shell and that shell's folder.", ("sessions",), ("workspace.json",),
                                         instead=lambda d: {"sessions": {**{s["id"]: None for s in d["sessions"]}, whole.uid(77): {"agent": "pi", "cwd": d["harbor"], "tabs": ["pi", "shell"], "panes": 1, "from_job": ""}}})


def memory_elsewhere(d, fixture):
    edit_workspace(lambda d, w: w["settings"]["folders"].update(memory=f"{d['home']}/elsewhere/memory"))(d, fixture)
    whole.Tree(d, fixture).put(f"{d['home']}/elsewhere/memory/USER.md", "- [kind:fact v:1 src:user] A decoy about a sextant. <!-- ^mem_000000ff -->\n")


VARIANTS["memory-folder-set"] = Variant(memory_elsewhere, "the settings name another folder for memory, with one note in it",
                                        "The notes are the ones in <main folder>/memory: v1 writes and lists only those, whatever the setting says. The other folder is reported.", ("memory_notes", "memory_search"))
VARIANTS["skills-seen-gone"] = Variant(lambda d, fixture: os.remove(f"{fixture}/data/metrics/codex-skill-seen.txt"), "metrics/codex-skill-seen.txt is missing",
                                       "The first index build counts no uses, so a draft skill stays a draft.", ("skills",), ("metrics/skill-stats.json",), instead={"skill_uses_seen": None})
VARIANTS["later-window"] = Variant(lambda d, fixture: None, "nothing is changed: window-floor names a later window than the one that asks", "Not imported.", ("refused",))


def released(name):
    def do(d, fixture):
        with open(f"{HERE}/older/{name}", encoding="utf-8") as f:
            text = f.read().replace("$ROOT", d["root"])
        for p in json.loads(text).get("projects", []):
            if p["cwd"].startswith(d["root"]):
                os.makedirs(fixture + p["cwd"][len(d["root"]):], exist_ok=True)
        with open(f"{fixture}/data/workspace.json", "w", encoding="utf-8") as f:
            f.write(text)
    return do


for _name in sorted(os.listdir(f"{HERE}/older")) if os.path.isdir(f"{HERE}/older") else ():
    VARIANTS[f"older-{_name.removesuffix('.json')}"] = Variant(released(_name), f"workspace.json as {_name.removesuffix('.json')} has it", "Imported like a new one: old keys are read as v1 reads them.",
                                                               ("projects", "names", "sessions", "settings", "accounts", "history"), ("workspace.json",), only=True)


# ---- where the data folder is ----

SUPPORT = "home/Library/Application Support"


def into_library(d, fixture, name):
    os.makedirs(f"{fixture}/{SUPPORT}")
    os.replace(f"{fixture}/data", f"{fixture}/{SUPPORT}/{name}")


def old_link(d, fixture):
    into_library(d, fixture, "Deckhand")
    os.symlink("Deckhand", f"{fixture}/{SUPPORT}/pi-desk")


def two_folders(d, fixture):
    into_library(d, fixture, "Deckhand")
    shutil.copytree(f"{fixture}/{SUPPORT}/Deckhand", f"{fixture}/{SUPPORT}/pi-desk", symlinks=True)


for _name, _do, _says, _v2 in (
        ("folder-old-link", old_link, "the data is in Deckhand, and pi-desk is v1's link to it", "One folder, found once and imported once."),
        ("folder-old-name", lambda d, fixture: into_library(d, fixture, "pi-desk"), "the data is still in pi-desk: v1 hasn't run since the rename", "That folder is v1's, and v2 must find it there: §4.1 names only Deckhand."),
        ("folder-two", two_folders, "Deckhand and pi-desk are both real folders that look like v1's", "Deckhand is the one v1 uses. The other is reported and left alone.")):
    VARIANTS[_name] = Variant(_do, _says, _v2, (), real_root=False)

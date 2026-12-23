"""The broken variants: each is the whole fixture with one small change, by name.

`v2` says in one sentence what §4.4 of the plan asks for, `instead` and `truth` what make.py's
expected.json then has otherwise. `v1_reads` is checked with v1 itself: a file that v1 reads like a good
one is good for v2 too, however odd it looks; one that v1 doesn't is really broken.
"""
import json
import os
import shutil
import sqlite3

import whole

GONE = "unreadable"  # in expected.json: it can't be known, and is reported. Never the same as empty
REPORTED = "Named in the report and left as it is; everything else is imported."


class Variant:
    def __init__(self, do, says, v2, shows, file="", instead=None, truth=None, v1_reads=False, alone=True, late=False):
        self.do, self.says, self.v2, self.v1_reads = do, says, v2, v1_reads
        self.file = file if callable(file) else lambda d: file  # what the report must name, "" for nothing
        self.shows = shows  # which of v1side.Look's answers it is about; none: v1 can't be asked
        self.instead = instead or (lambda d: {})  # a merge patch (RFC 7396) on whole.expected()
        self.truth = truth or (lambda d: None)  # changes the description to what is in the files now
        self.alone = alone  # a run of v1 of its own; the others share one with every store damaged the same way
        self.late = late  # done to the copy v1 will use, because it couldn't be copied afterwards


# ---- JSON stores, each damaged in every way ----

def last_run(d):
    return f"jobs/harbor-report/runs/{d['jobs'][0]['runs'][-1]['name']}/meta.json"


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
    "mod-state.json": (("mods",), "No plugin starts from it, and the report says that which were turned off isn't known."),
    "skill-asset-manifests.json": (("skill_trust",), REPORTED + " The skills' extra files count as not trusted."),
    "ledger.json": (("ledger",), REPORTED + " The backups stay on disk."),
    "metrics/skill-stats.json": (("skills",), REPORTED + " Uses aren't counted from zero without saying so."),
    "metrics/pending-proposals.json": (("pending",), REPORTED),
    "metrics/rejected-proposals.json": (("rejected",), REPORTED + " So a proposal the user turned down can come back; the report says that."),
    "adoption-backups/adopt_0a1b2c3d/manifest.json": (("adoptions",), REPORTED + " The backup beside it stays."),
    "update.json": (("update",), "Not imported. The switch screen reads it for the old app's place: without it, *Go back* shows the steps to reinstall."),
}

# file: what expected.json has otherwise when the file can't be read, where that isn't simply its answers above
INSTEAD = {
    "workspace.json": lambda d: {**dict.fromkeys(("projects", "names", "pinned", "hidden", "sessions", "atlas_session", "history", "settings", "jobs_paused_all"), GONE), "accounts": {"claude": GONE, "codex": GONE},
                                 "jobs": {j["id"]: {"paused": GONE} for j in d["jobs"]}},
    "workspace-ids.json": lambda d: {"workspace_ids": GONE},
    "antigravity/accounts.json": lambda d: {"accounts": {"antigravity": GONE}},
    "jobs/lantern-sweep/state.json": lambda d: {"jobs": {"lantern-sweep": dict.fromkeys(("due", "paused", "failures", "needs_you", "handled"), GONE)}},
    LAST_RUN: lambda d: {"spent": GONE, "jobs": {"harbor-report": {"paused": GONE, "unread": GONE}}},
    "ledger.json": lambda d: {"ledger": GONE, "ledger_changes": GONE},
    "skill-asset-manifests.json": lambda d: {"trusted_skill_files": GONE},
    "metrics/skill-stats.json": lambda d: {"skills": {s["slug"]: {"uses": GONE} for s in d["skills"]}},
    "adoption-backups/adopt_0a1b2c3d/manifest.json": lambda d: {"adoptions": [a["id"] for a in d["adoptions"][1:]]},
    "update.json": lambda d: {"previous_app": GONE},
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
for _file, (_shows, _v2) in JSON.items():
    for _how, _says in HOWS.items():
        _fine = _how == "linked" and _file in V1_FOLLOWS or _how == "newer" and _file not in V1_LOOKS_AT_VERSION
        VARIANTS[f"{_file.removesuffix('.json').replace('/', '-')}-{_how}"] = Variant(
            damage(_file, _how), f"{_file} {_says}", "v1 reads it like any other, so it is imported." if _fine else _v2, _shows, "" if _fine else last_run if _file == LAST_RUN else _file, v1_reads=_fine, alone=_file in ALONE, late=_how == "locked",
            instead=None if _fine else INSTEAD.get(_file) or (lambda d, shows=_shows: dict.fromkeys(shows, GONE)))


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


def timeline(name, do, says, v2, instead=None, truth=None, v1_reads=False):
    VARIANTS[f"timelines-{name}"] = Variant(do, says, v2, ("timelines",), DB if instead else "", instead, truth, v1_reads, late=name == "locked")


def grown(n):
    return lambda d: d["timelines"][d["uni"]].update(entries=n)


def one_out(d):
    return {"timelines": {d["harbor"]: GONE}}


def all_out(d):
    return {"timelines": GONE}


timeline("log", add(two_more), "the newest entries are only in -wal, as after a crash", "Those entries are read too: the file is opened with its log (or copied with SQLite's backup), never alone.", truth=grown(5), v1_reads=True)
timeline("log-torn", torn_log, "-wal ends in the middle of its last transaction", "Everything up to the last whole transaction is imported.", truth=grown(4), v1_reads=True)
timeline("hot-journal", hot_journal, "a transaction is half written, with its -journal beside it", "The half-written transaction is undone in a copy. v1's file isn't changed, and what is imported is what was there before it.")
timeline("cut", raw(lambda b: b[: len(b) * 6 // 10]), "the file is cut short", ALL_OUT, all_out)
timeline("corrupt", raw(lambda b: b[:100] + b"\xff" * 4000 + b[4100:]), "its first page is overwritten", ALL_OUT, all_out)
timeline("empty", raw(lambda b: b""), "the file has no bytes", ALL_OUT + " An empty file isn't a database v1 wrote.", all_out)
timeline("locked", lambda d, fixture: os.chmod(f"{fixture}/data/{DB}", 0), "the file can't be read (mode 000)", ALL_OUT, all_out)
timeline("linked", damage(DB, "linked"), "the file is a symbolic link", ALL_OUT, all_out)
timeline("gap", sql("DELETE FROM entries WHERE scope = :harbor AND seq = 4"), "one project's entry is gone from the middle", READ_ONLY, one_out)
timeline("block-gone", sql("DELETE FROM blocks WHERE scope = :harbor AND lo = 4 AND width = 4"), "one project's waiting block is gone", READ_ONLY, one_out)
timeline("child-waits", sql("UPDATE blocks SET summary = NULL, rev = 1 WHERE scope = :harbor AND lo = 0 AND width = 2"), "one project has a summary whose own half still waits for one", READ_ONLY, one_out)


# ---- jobs, sessions, folders ----

def cut_job(d, fixture):
    """The core was killed while the job's agent worked: events and no meta.json, and v1's state from before."""
    j, r = d["jobs"][0], {"name": f"{whole.stamp(d['now'] - 600)}-1", "at": d["now"] - 600}
    whole.put_run(whole.Tree(d, fixture), j, r, f"{d['data']}/jobs/{j['id']}/runs/{r['name']}", meta=False)


VARIANTS["job-stopped"] = Variant(cut_job, "a run has events but no meta.json: Deckhand died in the middle, and so did the agent", "The run is imported as one that didn't finish and is reported. It isn't run again by itself.",
                                  ("jobs",), truth=lambda d: d["jobs"][0].update(unfinished=[f"{whole.stamp(d['now'] - 600)}-1"]), v1_reads=True)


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


VARIANTS["session-only-shell"] = Variant(
    edit_workspace(only_a_shell), "the only session has a shell and no conversation (no_file)", "The session is imported with its shell and that shell's folder.", ("sessions",), v1_reads=True,
    truth=lambda d: d.update(sessions=[{"agent": "pi", "id": whole.uid(77), "cwd": d["harbor"], "project": d["harbor"], "tabs": [("pi", {}, 0), ("shell", {"title": "only me", "cwd": f"{d['harbor']}/src"}, 0)]}]))
VARIANTS["jobs-paused-all"] = Variant(edit_workspace(lambda d, w: w["settings"].update(jobs_paused=True)), "the user has paused all jobs", "All jobs stay paused.", ("jobs_paused_all", "jobs"),
                                      truth=lambda d: d.update(jobs_paused_all=True), v1_reads=True)


def memory_elsewhere(d, fixture):
    edit_workspace(lambda d, w: w["settings"]["folders"].update(memory=f"{d['home']}/elsewhere/memory"))(d, fixture)
    whole.Tree(d, fixture).put(f"{d['home']}/elsewhere/memory/USER.md", "- [kind:fact v:1 src:user] A decoy about a sextant. <!-- ^mem_000000ff -->\n")


VARIANTS["memory-folder-set"] = Variant(memory_elsewhere, "the settings name another folder for memory, with one note in it",
                                        "The notes are the ones in <main folder>/memory: v1 writes and lists only those, whatever the setting says. The other folder is reported.", ("memory_notes", "memory_search"), v1_reads=True)
VARIANTS["skills-seen-gone"] = Variant(lambda d, fixture: os.remove(f"{fixture}/data/metrics/codex-skill-seen.txt"), "metrics/codex-skill-seen.txt is missing",
                                       "The first index build counts no uses, so a draft skill stays a draft.", ("skills",), instead=lambda d: {"skill_uses_seen": 0})


# ---- definitions and unsaved edits ----

def cut_text(name):
    def do(d, fixture):
        path = f"{fixture}/data/{name}"
        os.truncate(path, os.path.getsize(path) * 6 // 10)
    return do


VARIANTS["mod-toml-cut"] = Variant(cut_text("mods/word-count/mod.toml"), "a mod's mod.toml is cut short", "That plugin isn't installed and nothing starts from it.", ("mods",), "mods/word-count/mod.toml",
                                   instead=lambda d: {"mods": {"word-count": GONE}})
VARIANTS["service-toml-cut"] = Variant(cut_text("services/lamp/service.toml"), "a service's service.toml is cut short: no longer the bytes the user approved", "Nothing starts from it until the user has looked at it.",
                                       ("services",), "services/lamp/service.toml", instead=lambda d: {"services": {"u/lamp": {"changed": True}}})


def recovery(change):
    def do(d, fixture):
        path = f"{fixture}/data/{whole.journal_name(d, 0)}"
        with open(path, "rb") as f:
            data = f.read()
        with open(path, "wb") as f:
            f.write(change(data))
    return do


VARIANTS["recovery-torn"] = Variant(recovery(lambda b: b[:-20]), "an unsaved file's last change is half written, as after a crash", "The text up to the last whole change is offered.", ("recovery",),
                                    truth=lambda d: d["recovery"][0].update(text=d["recovery"][0]["snap"]), v1_reads=True)
VARIANTS["recovery-corrupt"] = Variant(recovery(lambda b: b"\0" + b[1:]), "an unsaved file's first line can't be read", "It is named in the report and stays: it may be the only copy of what the user typed.", ("recovery",),
                                       lambda d: whole.journal_name(d, 0), instead=lambda d: {"recovery": {d["recovery"][0]["path"]: GONE}})

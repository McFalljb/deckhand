"""What v1's files say, read by other code than wrote them: SQLite, a few patterns, and §3.16 F's rule for whose a note is.

whole.expected() comes from the description, so it can't show that the files say the same. Where v1 itself doesn't
show something (a timeline's dates and authors, a note's owner, what stands in ARCHIVE.md), this does.
"""
import glob
import re
import sqlite3

NOTE = re.compile(r"- \[(?P<tags>[^\]]*)\] (?P<text>.*) <!-- \^(?P<id>mem_\w+) -->(?P<end>.*)")
UUID = re.compile(r"[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}")
AGENTS = {"pi": ".pi/agent/sessions/*/*.jsonl", "claude": ".claude*/projects/*/*.jsonl", "codex": ".codex*/sessions/*/*/*/rollout-*", "copilot": ".copilot/session-state/*/events.jsonl",
          "antigravity": ".gemini/antigravity-cli/conversations/*.db"}


def owner(file, tags, text, projects):
    """Whose a note is: the one project that `[scope: projects=…]` and `project:` agree on. projects: {folder: its name}."""
    said, scope = [], re.search(r"\[scope: ([^\]]*)\]", text)
    if scope:
        axes = dict(x.strip().split("=", 1) for x in scope[1].split(";"))
        if not axes.keys() <= {"projects", "harnesses", "models"} or not set(axes.get("harnesses", "pi").split(",")) <= {"pi", "claude", "codex", "agy", "copilot"}:
            return "unknown"
        if "projects" in axes:
            said.append(set(axes["projects"].split(",")))
    if "project" in tags:  # what is left of a name without all but these letters, and of that the first 48: in this order
        said.append({p for p, name in projects.items() if re.sub(r"[^A-Za-z0-9._-]", "", name)[:48] == tags["project"]})
    if not said:
        return "everyone" if file == "USER.md" else "unknown"
    both = set.intersection(*said)
    return both.pop() if len(both) == 1 and all(len(s) == 1 for s in said) else "unknown"


def notes(folder, projects):
    def lines(file):
        try:
            with open(f"{folder}/{file}", encoding="utf-8") as f:
                return [m for m in map(NOTE.fullmatch, f.read().splitlines()) if m]
        except PermissionError:
            return []
    out = {}
    for file in ("USER.md", "recall/fact.md", "recall/lesson.md"):
        for m in lines(file):
            tags = dict(t.partition(":")[::2] for t in m["tags"].split())
            out[m["id"]] = {"owner": owner(file, tags, m["text"], projects), "pinned": file == "USER.md", "text": m["text"], "v": int(tags["v"]), "src": tags["src"], "locked": "locked" in tags,
                            "error": tags.get("trigger", ""), "refs": tags["refs"].split(",") if "refs" in tags else []}
    try:
        with open(f"{folder}/FORGOTTEN.md", encoding="utf-8") as f:
            gone = re.findall(r"^- (.*) \([\d-]+, \^mem_\w+\)$", f.read(), re.M)
    except PermissionError:
        return {"notes": out}
    old = {m["id"]: m["text"] for m in lines("ARCHIVE.md")}
    return {"notes": out, "notes_archived": {i: t for i, t in old.items() if t.lower() not in gone}, "notes_in_the_backup_only": {i: t for i, t in old.items() if t.lower() in gone}}


def timelines(path):
    """{scope: its rows}; the log beside the file is read too, and a half-written transaction is undone."""
    db, out = sqlite3.connect(path), {}
    for scope, seq, *row in db.execute("SELECT scope, seq, at, actor, source, text FROM entries"):
        out.setdefault(scope, {"entries": {}, "summaries": {}, "waiting": {}})["entries"][str(seq)] = dict(zip(("at", "actor", "source", "text"), row))
    for scope, lo, width, rev, text in db.execute("SELECT * FROM blocks"):
        out[scope]["summaries" if text else "waiting"][f"{lo}+{width}"] = {"rev": rev, "text": text} if text else rev
    db.close()
    return out


def transcripts(out, root):
    found = {}
    for agent, pattern in [*((a, f"{out}/home/{p}") for a, p in AGENTS.items()), ("atlas", f"{out}/data/home/*.jsonl"), ("antigravity", f"{out}/data/antigravity/profiles/*/antigravity-cli/conversations/*.db")]:
        for path in glob.glob(pattern):
            with open(path, "rb") as f:
                said = re.search(rb'"(?:content|text)":"([^"]*)"', f.read())
            at = root + path[len(out):]
            found[at] = {"agent": agent, "account": "" if agent in ("pi", "atlas") else re.split("/(?:projects|sessions|session-state|conversations)/", at)[0], "id": UUID.findall(at)[-1], "said": said[1].decode() if said else ""}
    return found


def differences(out, root, want):
    """Where the files of the fixture at OUT say something else than `want`, whole.expected()'s form."""
    if want["import"] != "goes on":
        return []
    names = {p: want["names"].get(p) or p.rpartition("/")[2] for p in want["projects"]}
    found = {"transcripts": transcripts(out, root), **(notes(out + want["memory_dir"][len(root):], names) if want["memory_dir"] else {})}
    if isinstance(want["timelines"], dict):
        found["timelines"] = timelines(f"{out}/data/memory-timelines.db")
        want = {**want, "timelines": {s: {k: x[k] for k in ("entries", "summaries", "waiting")} for s, x in want["timelines"].items()}}
    return [f"the files say of {k} {i}: {x.get(i)}, and expected.json: {want[k].get(i)}" for k, x in found.items() for i in sorted({*x, *want[k]}) if x.get(i) != want[k].get(i)]

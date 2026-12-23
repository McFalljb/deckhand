"""The whole fixture: what is in it (describe), and how v1 writes it down (build).

describe(root, now) is the content in neutral terms: nothing in it is a v1 format. build() turns it
into v1's files under OUT/data and OUT/home, whose paths say ROOT (where v1 or the importer will find
them). expected() counts and names what is in the description, never what is in the files.
Everything is made up. The same root and now give the same bytes.
"""
import base64
import hashlib
import json
import os
import sqlite3
import time
import zlib

NOW = 1_800_000_000  # 2027-01-15 08:00 UTC, when nobody says otherwise
DAY, HOUR = 86400, 3600
CACHED = "A title from the cache"
LONG = "A very long name that goes on, " * 9 + "and ends here"
UNICODE = "møte-日本語-🌊"


def uid(n):
    return f"{n:08x}-1111-4222-8333-444455556666"


def sha(b):
    return hashlib.sha256(b.encode() if isinstance(b, str) else b).hexdigest()


def stamp(t, form="%Y%m%dT%H%M%SZ"):
    return time.strftime(form, time.gmtime(t))


# ---- what is in it ----

def describe(root, now):
    home, data = f"{root}/home", f"{root}/data"
    main, work = f"{home}/deckhand", f"{home}/work"
    harbor, lantern, uni, closed = f"{work}/harbor", f"{work}/lantern", f"{work}/{UNICODE}", f"{work}/closed"
    chats, jobs = f"{main}/chats", f"{home}/elsewhere/jobs"  # jobs: a folder of its own, not under the main one
    d = {"root": root, "now": now, "home": home, "data": data, "main": main, "chats": chats, "memory_dir": f"{main}/memory", "jobs_dir": jobs,
         "harbor": harbor, "lantern": lantern, "uni": uni, "closed": closed,
         "claude2": f"{home}/.claude-work", "codex2": f"{home}/.codex-work"}
    d["projects"] = [
        {"cwd": harbor, "name": "Harbor"}, {"cwd": lantern, "name": LONG}, {"cwd": uni, "name": ""},
        {"cwd": f"{work}/gone", "name": "Its folder is gone"}]
    d["pinned"], d["hidden"] = [harbor, uni], [lantern]
    # a tab: (kind, what it holds, the pane it is in)
    d["sessions"] = [
        {"agent": "pi", "id": uid(1), "cwd": harbor, "project": harbor, "active": 1, "tabs": [
            ("pi", {}, 0), ("shell", {"title": "server", "cwd": f"{harbor}/src"}, 1), ("shell", {"title": UNICODE, "cwd": harbor}, 2),
            ("claude", {"id": uid(11), "cwd": harbor, "account": d["claude2"], "args": ["--model", "opus"]}, 0),
            ("editor", {"path": f"{harbor}/src/main.txt"}, None), ("markdown", {"path": f"{harbor}/README.md"}, 0),
            ("browser", {"url": "https://example.com/docs?q=1#f", "title": "Docs"}, 2)],
         "panes": {"split": "right", "ratio": 0.42, "a": 0, "b": {"split": "down", "ratio": 0.7, "a": 1, "b": 2}}, "shows": [0, 1, 2], "focused": 1},
        {"agent": "claude", "id": uid(12), "cwd": lantern, "project": lantern, "active": 1,
         "tabs": [("claude", {"id": uid(12), "cwd": lantern}, None), ("shell", {"title": "sh", "cwd": lantern}, None)]},
        {"agent": "codex", "id": uid(13), "cwd": harbor, "project": harbor, "active": 0,
         "tabs": [("codex", {"id": uid(13), "cwd": harbor, "account": d["codex2"]}, None)]},
        {"agent": "pi", "id": uid(4), "cwd": chats, "project": chats, "chat": True, "active": 0, "tabs": [("pi", {}, None)]},
        {"agent": "pi", "id": uid(5), "cwd": lantern, "project": lantern, "active": 0, "tabs": [("pi", {}, None)],
         "job": ("harbor-report", stamp(now - 2 * DAY) + "-1")},
        {"agent": "pi", "id": uid(6), "cwd": f"{work}/gone", "project": f"{work}/gone", "active": 0, "tabs": [("pi", {}, None)]}]
    d["atlas_session"] = uid(9)
    d["history"] = [
        {"id": uid(11), "cwd": harbor, "title": "Fix the harbour lights", "used": now - 3 * HOUR, "named": True, "account": d["claude2"], "model": "opus"},
        {"id": uid(12), "cwd": lantern, "title": UNICODE + " " + "x" * 40, "used": now - 5 * HOUR, "account": f"{home}/.claude"},
        {"id": uid(13), "cwd": harbor, "title": "Port the tide table", "used": now - 7 * HOUR, "codex": True, "account": d["codex2"]},
        {"id": uid(14), "cwd": lantern, "title": "", "used": now - 9 * DAY}]
    d["accounts"] = {"claude": [{"dir": d["claude2"], "label": "Work"}], "codex": [{"dir": d["codex2"], "label": "Second"}],
                     "antigravity": [{"name": "default", "label": "", "method": "oauth-personal"},
                                     {"name": "work", "label": "Work", "method": "gemini-api-key"},
                                     {"name": "in-place", "label": UNICODE, "method": "oauth-personal", "dir": f"{home}/.gemini-side"}]}
    d["settings"] = {"theme": "warm", "appearance": "dark", "text_size": "large", "terminal_text_size": 15, "reduce_motion": True,
                     "agent_name": "Navigator", "job_limits": {"max_cost": 2.5, "day": 10.0, "week": 50.25, "fail_pause": 4}}
    d["jobs_paused_all"] = False
    d["editor"] = {"autosave": "leave", "trim_spaces": True, "tab_size": 3}  # the window's own: v1's core never reads it
    d["layout"] = {"left_width": 280, "right_width": 360, "drawer_width": 420}

    def run(ago, n, status, **more):
        at = now - ago
        return {"name": f"{stamp(at)}-{n}", "at": at, "status": status, "read": True, "cost": 0.0, "needs": [], **more}
    d["jobs"] = [
        # a job with everything: runs read and unread, money spent, a handoff, a session still open
        {"id": "harbor-report", "slug": "harbor-report", "name": "Harbor report", "schedule": "0 9 * * 1-5", "enabled": True, "folder": harbor,
         "steps": ["Script: tides", "Prompt", "Follow-up", "Handoff"], "due": now + 20 * HOUR, "last_end": now - 4 * HOUR,
         "script_last": "tide 4.2\n", "opened": [(uid(5), lantern)], "handoff_open": {"example-web": uid(5)},
         "needs": ["Approve the tide change"], "handled": False,
         "runs": [run(2 * DAY, 1, "ok", cost=0.25, handoff=True), run(DAY, 1, "failed", cost=0.05),
                  run(4 * HOUR, 1, "needs_you", cost=1.5, read=False, needs=["Approve the tide change"])]},
        {"id": "lantern-sweep", "slug": "lantern-sweep", "name": "Lantern sweep", "schedule": "every 6h", "enabled": True, "folder": lantern,
         "steps": ["Prompt"], "due": now + 3 * HOUR, "last_end": now - 3 * HOUR, "failures": 4, "paused": "4 failures in a row",
         "runs": [run(3 * HOUR, 1, "timeout", read=False)]},
        # a note's id needn't be its file's name; a one-off that has run must not run again
        {"id": "one-off", "slug": "Only once " + UNICODE, "name": "Only once", "schedule": "at " + time.strftime("%Y-%m-%d %H:%M", time.localtime(now - 5 * DAY)),
         "enabled": True, "folder": harbor, "steps": ["Prompt"], "due": 0, "last_at": (now - 5 * DAY) // 60 * 60, "last_end": now - 5 * DAY + 90,
         "runs": [run(5 * DAY, 1, "ok")]},
        {"id": "skipped", "slug": "skipped", "name": "Skipped", "schedule": "30 7 * * *", "enabled": True, "folder": harbor, "steps": ["Script"],
         "due": now + 9 * HOUR, "skip": ("paused", 7), "needs": ["Look at the log"], "handled": True, "runs": []},
        # Deckhand retired this one once; the user turned it on again afterwards, so it stays on
        {"id": "atlas-weekly-curator", "slug": "atlas-weekly-curator", "name": "Weekly curator", "schedule": "0 6 * * 0", "enabled": True, "folder": "~",
         "steps": ["Prompt"], "due": now + 30 * HOUR, "runs": [], "by": "deckhand"},
        {"id": "off", "slug": "off", "name": "Turned off", "schedule": "manual", "enabled": False, "folder": "~", "steps": ["Prompt"], "due": 0, "runs": [],
         "form": 1}]  # saved by an older v1: approvals, no v
    d["job_without_note"] = "note-gone"  # its folder is there, its note isn't
    d["seeded_jobs"] = {"curator-job-seeded": True, "curator-job-retired": True, "nap-drainer-job-seeded": True}  # the last one's note was deleted by the user

    d["notes"] = {
        "USER.md": [("preference", "Prefers short answers.", {"src": "user"}), ("fact", "Works from " + UNICODE + ".", {"src": "user", "locked": True})],
        "recall/fact.md": [("fact", "The harbour build needs a barometer.", {"src": "user", "v": 3}), ("fact", LONG, {"src": "agent"})],
        "recall/lesson.md": [("lesson", "Check the tide table before a release.", {"src": "agent", "project": "harbor"}),
                             ("lesson", "Said by the old memory.", {"src": "atlas_auto"})],
        "ARCHIVE.md": [("fact", "The lantern used whale oil.", {"src": "user", "end": "archived"}), ("fact", "The password is on the door.", {"src": "user", "end": "forgotten"})]}
    d["forgotten"] = ["the password is on the door."]
    d["other_notes"] = {"MEMORY.md": "# Old memory\n\n- Written by hand, before ids.\n", f"daily/{stamp(now - DAY, '%Y-%m-%d')}.md": "Walked the pier.\n",
                        ".history/USER.md.1": "- [kind:preference v:1 src:user] Prefers long answers. <!-- ^mem_00000001 -->\n"}
    # each scope: its entries, how many of the oldest are summarised, and revisions of waiting blocks {(lo, width): rev}
    d["timelines"] = {
        "atlas": {"entries": 21, "summed": 16, "revs": {(16, 2): 2, (16, 4): 1}},
        harbor: {"entries": 9, "summed": 4, "revs": {(4, 2): 3, (0, 8): 5}},
        uni: {"entries": 3, "summed": 2, "revs": {}},
        closed: {"entries": 2, "summed": 0, "revs": {}}}  # its project isn't open any more
    d["recovery"] = [
        {"path": f"{harbor}/src/main.txt", "base": "one\ntwo\n", "snap": "one\ntwo and a half\n", "ops": [[4, 0, "a "]], "text": "one\na two and a half\n", "rev": 7, "state": "same"},
        {"path": f"{lantern}/{UNICODE}.txt", "base": "oil\n", "snap": "oil and 🌊\n", "ops": [], "text": "oil and 🌊\n", "rev": 2, "state": "diverged", "disk": "changed since\n"},
        {"path": f"{work}/gone/lost.txt", "base": "x", "snap": "the only copy\n", "ops": [], "text": "the only copy\n", "rev": 1, "state": "missing"}]
    d["skills"] = [
        {"slug": "release-notes", "status": "active", "version": 2, "by": "user", "uses": 5, "files": {"template.txt": "Dear all,\n", "bin/tag.sh": "#!/bin/sh\necho v1\n"}},
        {"slug": "tide-table", "status": "draft", "version": 1, "by": "agent", "uses": 2, "evidence": "seen in 2 sessions"},  # one more use makes it active
        {"slug": "old-lamp", "status": "archived", "version": 4, "by": "user", "uses": 1}]
    d["skills_seen"] = [(uid(13), "tide-table"), (uid(22), "tide-table"), ("copilot:" + uid(21), "release-notes")]
    d["instructions"] = {"AGENTS.md": "Shared rules.\n", "CLAUDE.md": "Be brief.\n", "codex.md": "Use the tide table.\n", "pi.md": "", "agy.md": "Ask first.\n", "copilot.md": "No emoji.\n"}
    d["overrides"] = {"claude": "append", "codex": "replace", "pi": "inherit"}
    # harness, workspace, how its last apply went, the text v1 made, whether the user changed the file since
    d["plans"] = [("claude", "", "applied", "Shared rules.\n\nBe brief.\n", False), ("codex", harbor, "applied", "Use the tide table.\n", False),
                  ("copilot", "", "applied", "Shared rules.\n", True), ("pi", uni, "failed", "Shared rules.\n", False)]
    d["subagent"], d["prompt"] = "reviewer", "standup"
    d["ledger"] = [{"id": f"skill:{s['slug']}", "kind": "skill"} for s in d["skills"]] + [{"id": "memory:recall/fact.md", "kind": "memory"}, {"id": "rule:global/AGENTS.md", "kind": "prompt"}]
    d["adoptions"] = [{"id": "adopt_0a1b2c3d", "kind": "instruction", "restored": False}, {"id": "adopt_4e5f6071", "kind": "skill", "restored": True}]
    d["pending"] = [{"id": "prop_00000001", "summary": "Update codex instructions (13 bytes)", "kind": "customization"},
                    {"id": "prop_00000002", "summary": "A kind v1 no longer acts on", "kind": "lesson"}]
    d["rejected"] = [{"id": "rej_00000001", "summary": "Add a skill for " + UNICODE, "reason": "not now", "kind": "customization"},
                     {"id": "rej_00000002", "summary": "An old kind", "reason": "", "kind": "lesson"}]
    d["mods"] = [{"id": "word-count", "hold": "none", "approved": True, "uses": 12}, {"id": "night-light", "hold": "disabled", "approved": True, "uses": 0},
                 {"id": "changed", "hold": "none", "approved": False, "uses": 0, "caps": ["exec"]}]  # its files aren't the ones the user approved
    d["services"] = [{"slug": "tide-server", "name": "Tide server", "start": "deckhand", "stopped": True, "restarts": 3, "exit": 1},
                     {"slug": "lamp", "name": "Lamp " + UNICODE, "start": "manual", "stopped": False, "restarts": 0, "exit": None},
                     {"slug": "later", "name": "From a later version", "start": "manual", "stopped": False, "restarts": 0, "exit": None, "unknown": "watch = [\"src\"]\n"}]
    d["machines"] = [{"no": 1, "name": "Buoy", "target": "deck@buoy.example", "os": "linux", "arch": "x86_64", "via": ""},
                     {"no": 3, "name": UNICODE, "target": "gull", "os": "macos", "arch": "arm64", "via": "deck@pier.example"}]
    d["docks"] = [{"id": "dock-1a2b", "name": "Night shift", "recipe": "night", "resources": [("harbor", "copy", harbor), ("lantern", "symlink", lantern)]}]
    d["recipes"] = [{"id": "night", "name": "Night", "resources": [("harbor", "copy", harbor)], "tools": ["skill:release-notes=on"]}]
    d["project_harness"] = [{"workspace": harbor, "harness": "claude", "account": d["claude2"], "model": "opus", "thinking": "", "flags": "--verbose"},
                            {"workspace": uni, "harness": "pi", "account": "", "model": "anthropic/opus", "thinking": "high", "flags": ""}]
    d["templates"] = [{"id": "writer", "name": "Writer", "rev": 2, "selections": [("skill:release-notes", "on")]}]
    d["template_links"] = [(harbor, "writer", "live")]
    d["tools"] = [(harbor, "skill:release-notes", "on", "template:writer"), (lantern, "skill:release-notes", "off", "user")]
    d["overlays"] = [{"id": "ov_00000001", "harness": "claude", "row": "claude", "min": "2.1.200", "why": "ours is pinned"}]
    d["workspace_ids"] = [(1, f"{harbor}", False, 0), (2, f"{harbor}", True, 1), (3, f"{uni}", False, 0), (4, f"{uni}", True, 3), (7, f"{data}/docks/dock-1a2b", False, 0)]
    d["transcripts"] = {"pi": [uid(1), uid(4), uid(5)], "atlas": [uid(9)], "claude": [uid(11), uid(12)], "codex": [uid(13), uid(15)], "copilot": [uid(21)], "antigravity": [uid(31)]}
    d["previous_app"] = f"{home}/Applications/Deckhand.app.old-0.9.1"
    # never in a backup, and nothing v2 may print
    d["credentials"] = ["home/.claude/.credentials.json", "home/.codex/auth.json", "home/.gemini/antigravity-cli/antigravity-oauth-token", "data/antigravity/profiles/work/antigravity-cli/antigravity-oauth-token",
                        "data/antigravity/profiles/work/antigravity-acp/acp_token.json", "data/browser/profile/Default/Cookies", "data/run/window.token", "data/jobs/approval.key"]
    return d


def blocks(n):
    """Every block v1 keeps for n entries: (lo, width), whole and aligned."""
    w = 2
    while w <= n:
        yield from ((lo, w) for lo in range(0, n - w + 1, w))
        w *= 2


def expected(d):
    """Counts and identities by store, from the description alone."""
    runs = [(j["id"], r) for j in d["jobs"] for r in j["runs"]]
    line = {s: {"entries": t["entries"], "summaries": sum(lo + w <= t["summed"] for lo, w in blocks(t["entries"])),
                "waiting": {f"{lo}+{w}": t["revs"].get((lo, w), 0) for lo, w in blocks(t["entries"]) if lo + w > t["summed"]}} for s, t in d["timelines"].items()}
    return {
        "projects": [p["cwd"] for p in d["projects"]],
        "names": {p["cwd"]: p["name"] for p in d["projects"] if p["name"]},
        "pinned": d["pinned"], "hidden": d["hidden"],
        "sessions": {s["id"]: {"agent": s["agent"], "cwd": s["cwd"], "tabs": [k for k, _, _ in s["tabs"]], "panes": 1 + max((p or 0) for _, _, p in s["tabs"]),
                               "from_job": s["job"][0] if s.get("job") else ""} for s in d["sessions"]},
        "atlas_session": d["atlas_session"],
        "history": [h["id"] for h in d["history"]],
        "accounts": {k: [a.get("dir") or a["name"] for a in v] for k, v in d["accounts"].items()},
        "settings": d["settings"],
        "jobs": {j["id"]: {"due": j["due"], "paused": j.get("paused", ""), "enabled": j["enabled"], "failures": j.get("failures", 0), "runs": [r["name"] for r in reversed(j["runs"])],
                           "unread": [r["name"] for r in j["runs"] if not r["read"]], "needs_you": j.get("needs", []), "handled": j.get("handled", False),
                           "last_end": j.get("last_end", 0), "last_at": j.get("last_at", 0), "last_status": j["runs"][-1]["status"] if j["runs"] else "", "skipped": list(j.get("skip", ("", 0))),
                           "script_sha256": sha(j["script_last"]) if "script_last" in j else "", "opened": [s for s, _ in j.get("opened", [])], "handoff_open": j.get("handoff_open", {}),
                           "unfinished_runs": j.get("unfinished", [])} for j in d["jobs"]},
        "jobs_paused_all": d["jobs_paused_all"], "editor": d["editor"], "credentials": d["credentials"], "previous_app": d["previous_app"],
        "trusted_skill_files": [s["slug"] for s in d["skills"] if s.get("files")],
        "spent": round(sum(r["cost"] for _, r in runs), 6),
        "job_without_note": d["job_without_note"],
        "memory_notes": {f: len(v) for f, v in d["notes"].items()},
        "timelines": line,
        "recovery": {r["path"]: {"text_sha256": sha(r["text"]), "state": r["state"]} for r in d["recovery"]},
        "skills": {s["slug"]: {"status": s["status"], "version": s["version"], "uses": s["uses"]} for s in d["skills"]},
        "skill_uses_seen": len(d["skills_seen"]),
        "instructions": sorted(d["instructions"]),
        "instruction_plans": [{"harness": h, "workspace": w, "status": s, "edited": e} for h, w, s, _, e in d["plans"]],
        "ledger": [e["id"] for e in d["ledger"]], "ledger_changes": len(d["ledger"]),
        "adoptions": [a["id"] for a in d["adoptions"]],
        "pending": [p["id"] for p in d["pending"]], "rejected": [r["id"] for r in d["rejected"]],
        "mods": {m["id"]: {"hold": m["hold"], "approved": m["approved"]} for m in d["mods"]},
        "services": {"u/" + s["slug"]: {"stopped_by_user": s["stopped"], "restarts": s["restarts"], "changed": False, "runs_here": "unknown" not in s} for s in d["services"]},
        "machines": {str(m["no"]): m["name"] for m in d["machines"]},
        "docks": [x["id"] for x in d["docks"]], "recipes": [x["id"] for x in d["recipes"]],
        "project_harnesses": len(d["project_harness"]), "templates": [t["id"] for t in d["templates"]], "template_links": len(d["template_links"]),
        "tool_choices": len(d["tools"]), "overlays": [o["id"] for o in d["overlays"]], "workspace_ids": len(d["workspace_ids"]),
        "transcripts": {k: len(v) for k, v in d["transcripts"].items()},
    }


# what is said in these agents' transcripts and nowhere else
SAID = {"claude": "polish lens", "codex": "port tide table", "codex, compressed": "stow anchor"}


def shown(d):
    """The part of expected() that v1 can be asked about, in the words of v1side.Look."""
    e = expected(d)
    for k in ("job_without_note", "skill_uses_seen", "ledger_changes", "workspace_ids", "editor", "credentials", "previous_app", "trusted_skill_files"):
        del e[k]
    e["projects"].sort()
    e["ledger"].sort()
    for j in e["jobs"].values():
        for k in ("failures", "last_end", "last_at", "last_status", "skipped", "script_sha256", "opened", "handoff_open", "unfinished_runs"):
            del j[k]  # proved by what v1 keeps when it saves the job
        j["unread"] = len(j["unread"])
    e["memory_notes"] = {f: n for f, n in e["memory_notes"].items() if f != "ARCHIVE.md"}  # v1 lists and finds only what isn't archived
    e["memory_search"] = {"barometer": ["memory/recall/fact.md"], "whale oil": []}
    for t in e["timelines"].values():
        first = min(t["waiting"], key=lambda k: (int(k.split("+")[1]), int(k.split("+")[0])), default="")  # the smallest and oldest is summarised next
        t.update(waiting=len(t["waiting"]), next=f"{first} rev {t['waiting'][first]}" if first else "")
        del t["summaries"]
    e["pending"] = [p["id"] for p in d["pending"] if p["kind"] == "customization"]
    e["rejected"] = [p["id"] for p in d["rejected"] if p["kind"] == "customization"]
    e["services"] = {k: {"stopped_by_user": s["stopped_by_user"], "restarts": s["restarts"], "changed": False, "runs": False} for k, s in e["services"].items() if s["runs_here"]}
    e["tool_choices"] = [mode for _, _, mode, _ in d["tools"]]
    e["pi_titles"] = {uid(1): CACHED, uid(5): f"Mend the pier, {uid(5)[:8]}"}
    e["transcripts"] = dict.fromkeys(SAID, True)
    for m in e["mods"].values():
        m["error"] = False
    e["ledger_check"] = []
    e["skill_trust"] = {s["slug"]: True for s in d["skills"] if s.get("files")}
    e.update(grants=1, browsers=1, update={"checks": False, "skipped": "0.9.9"})  # stores v2 doesn't import
    return e


# ---- v1's files ----

class Tree:
    def __init__(self, d, out):
        self.d, self.out = d, out

    def put(self, path, text, mode=0o600, at=None):
        """`path` as v1 sees it (under ROOT); at: its time, NOW otherwise."""
        real = self.out + path[len(self.d["root"]):]
        os.makedirs(os.path.dirname(real), mode=0o700, exist_ok=True)
        with open(real, "wb") as f:
            f.write(text.encode() if isinstance(text, str) else text)
        os.chmod(real, mode)
        t = at if at is not None else self.d["now"]
        os.utime(real, (t, t))

    def data(self, name, value, **more):
        self.put(f"{self.d['data']}/{name}", value if isinstance(value, (str, bytes)) else dumps(value) + "\n", **more)

    def folder(self, path, at=None):
        real = self.out + path[len(self.d["root"]):]
        os.makedirs(real, mode=0o700, exist_ok=True)
        if at:
            os.utime(real, (at, at))


def dumps(v):
    return json.dumps(v, ensure_ascii=False, separators=(",", ":"))


def ledger_hash(text):
    b = text.encode()
    return sha(b"deckhand-ledger-file-v1\0" + len(b).to_bytes(8, "little") + b)


def workspace(d):
    def tab(kind, x):
        t = {"kind": kind}
        if kind in ("claude", "codex"):
            t["claude_session_id"] = x["id"]
        t.update({k: x[k] for k in ("title", "url", "path", "cwd", "account", "args") if k in x})
        return t

    def tree(p):
        return {"pane": p} if isinstance(p, int) else {"split": p["split"], "ratio": p["ratio"], "a": tree(p["a"]), "b": tree(p["b"])}
    sessions = []
    for i, s in enumerate(d["sessions"]):
        o = {} if s["agent"] == "pi" else {"agent": "claude", "claude_session_id": s["id"]}  # Codex too: its tab's kind says which
        o.update({"pi_session_id": s["id"] if s["agent"] == "pi" else "", "cwd": s["cwd"], "session_dir": "", "project": s["project"]})
        if s.get("job"):
            o["origin_job"], o["origin_run"] = s["job"]
        if s.get("chat"):
            o["chat"] = True
        o["tabs"] = [tab(k, x) for k, x, _ in s["tabs"]]
        o["active_tab"] = s["active"]
        if s.get("panes"):
            o["panes"] = {"tree": tree(s["panes"]), "tab_pane": [p or 0 for _, _, p in s["tabs"]], "active": s["shows"], "focused": s["focused"]}
        if i == 0:
            o["tabs"][0]["held"], o["tabs"][1]["held"] = 7, 9  # terminals of a session holder that is gone
        sessions.append(o)
    history = [{"id": h["id"], "cwd": h["cwd"], "project": h["cwd"], **({"title": h["title"]} if h["title"] else {}), "used": h["used"],
                **{k: h[k] for k in ("named", "model", "account", "codex") if k in h}} for h in d["history"]]
    st = d["settings"]
    return {
        "v": 1, "holder": "0123456789abcdef",
        "projects": [{"cwd": p["cwd"], **({"name": p["name"]} if p["name"] else {}), "added": True} for p in d["projects"]], "selected_project": d["harbor"],
        "open_sessions": sessions, "current_session": 0,
        "files_sessions": [{"project": d["uni"], "tabs": [{"kind": "editor", "path": f"{d['uni']}/notes.txt"}], "active_tab": 0}],
        "home": {"pi_session_id": d["atlas_session"], "model_applied": "anthropic/opus"},
        "layout": {**d["layout"], "left_open": True, "right_open": False, "drawer_pinned": True, "panels": ["todos"], "collapsed": ["shells"], "left_tab": "files"},
        "files": {"expanded": [{"root": d["harbor"], "dirs": ["src"]}], "hide_ignored": True},
        "claude_sessions": history,
        "sidebar": {"pinned_projects": d["pinned"], "pinned_sessions": [uid(1)], "hidden_projects": d["hidden"], "sort": {"projects": "name"}, "folded": {"chats": True}, "show_hidden": True},
        "usage": [{"key": f"codex:{d['codex2']}", "source": "codex", "home": d["codex2"], "label": "Second", "plan": "example", "status": "ok", "credits": "", "limit_hit": False,
                   "read_at": d["now"] - HOUR, "account_hash": "", "windows": [{"name": "5h", "used_percent": 12.5, "window_mins": 300, "resets_at": d["now"] + HOUR}]}],
        "settings": {
            "confirm": {"control": {"tab_close": "trusted"}}, "confirm_close": {"shell": "always"}, **st, "atlas_learns": True, "keep_sessions": True, "remote_machines": False,
            "claude_accounts": [{**a, "added": True} for a in d["accounts"]["claude"]], "claude_account_default": d["claude2"],
            "codex_accounts": [{**a, "added": True} for a in d["accounts"]["codex"]],
            "bell": {"finished": False, "macos": {"waiting": "always"}, "sound": {"finished": "tink"}}, "pi_extensions": {"alpha": True, "zeta": False},
            # both spellings: v1 reads an old key where the new one isn't there (chats_dir: this one is where chats are anyway)
            "home_dir": d["main"], "chats_dir": d["chats"], "chats_readonly": True, "folders": {"jobs": d["jobs_dir"]}, "setup_seen": True, "pi_path": f"{d['root']}/bin/pi",
            "a_setting_v1_does_not_know": {"kept": False}},
        "a_key_v1_does_not_know": ["from", "a later version"]}


def job_note(d, j):
    body = {"Script": "```sh\necho tide 4.2\n```", "Script: tides": "```sh\necho tide 4.2\n```", "Prompt": "Write the report.", "Follow-up": "Now shorten it.",
            "Handoff": "Fix what {item_file} lists in {folder}."}
    lines = ["---", "type: job", f"id: {j['id']}", f"enabled: {'true' if j['enabled'] else 'false'}", f'schedule: "{j["schedule"]}"', f"folder: {j['folder']}", f"access: {'full' if 'Handoff' in j['steps'] else 'read'}",
             "notify: attention", f"updated_by: {j.get('by', 'user')}", "tags: [job, example]", "---", f"# {j['name']}", "", "Text of the user's own, kept as it is.", ""]
    for s in j["steps"]:
        lines += [f"## {s}", body[s], ""]
    lines += ["## Recent runs"] + job_recent(d, j)
    return "\n".join(lines) + "\n"


def job_recent(d, j):
    out = [f"- {time.strftime('%Y-%m-%d %H:%M', time.localtime(r['at']))} {r['status']} 1m30s — {headline(r)} · [run](file://{d['data']}/jobs/{j['id']}/runs/{r['name']}/summary.md)"
           for r in reversed(j["runs"])]
    if j.get("skip"):
        out.insert(0, f"- {time.strftime('%Y-%m-%d %H:%M', time.localtime(d['now'] - DAY))} · skipped (paused) ×{j['skip'][1]}")
    return out


def headline(r):
    return f"The run was {r['status']}"


def put_jobs(t):
    d = t.d
    for j in d["jobs"]:
        t.put(f"{d['jobs_dir']}/{j['slug']}.md", job_note(d, j), 0o644)
        last = j["runs"][-1] if j["runs"] else None
        state = {"v": 3, "next_due": j["due"], "last_end": j.get("last_end", 0), "last_at": j.get("last_at", 0), "failures": j.get("failures", 0), "paused": bool(j.get("paused")),
                 "skip_count": j.get("skip", ("", 0))[1]}
        if j.get("handled"):
            state["needs_you_handled"] = True
        state.update({"paused_why": j.get("paused", ""), "last_status": last["status"] if last else "", "last_headline": headline(last) if last else "", "last_run": last["name"] if last else "",
                      "skip_reason": j.get("skip", ("", 0))[0], "script_hash": sha(j["script_last"]) if j.get("script_last") else "", "recent": job_recent(d, j), "needs_you": j.get("needs", []),
                      "opened": [{"pi_session_id": s, "cwd": c} for s, c in j.get("opened", [])], "handoff_open": j.get("handoff_open", {})})
        if j.get("form") == 1:  # as released before approvals went (v1 ignores them)
            state = {"next_due": 0, "last_end": 0, "failures": 0, "paused": False, "approved_mac": "FAKE-NOT-A-MAC", "approved_on": 1, "approved_def": "x"}
        put_state(t, j["id"], state)
        base = f"{d['data']}/jobs/{j['id']}"
        t.put(f"{base}/run.lock", "")
        if j.get("script_last"):
            t.put(f"{base}/script.last", j["script_last"])
            t.put(f"{base}/steps/tides.last", j["script_last"])
        for r in j["runs"]:
            put_run(t, j, r, f"{base}/runs/{r['name']}")
    put_state(t, d["job_without_note"], {"v": 3, "next_due": 0, "last_end": d["now"] - 40 * DAY, "last_at": 0, "failures": 0, "paused": False, "skip_count": 0})
    t.put(f"{d['data']}/jobs/scheduler.log", f"{stamp(d['now'] - DAY, '%Y-%m-%dT%H:%M:%SZ')} harbor-report: started\n")
    for name in d["seeded_jobs"]:
        t.data(f"metrics/{name}", "1\n")


def put_state(t, job, state):
    t.put(f"{t.d['data']}/jobs/{job}/state.json", dumps(state) + "\n")


def run_meta(d, j, r):
    steps = [{"kind": s.split(":")[0].lower(), "name": s.partition(": ")[2], "status": "ok", "seconds": 30} for s in j["steps"]]
    return {"v": 1, "job": j["id"], "status": r["status"], "scheduled_at": r["at"], "started": r["at"], "ended": r["at"] + 90, "exit": 0 if r["status"] == "ok" else 1, "cost": r["cost"],
            "turns": 3, "tokens": 1200, "no_summary": False, "delivered": True, "read": r["read"], "headline": headline(r), "needs_you": r["needs"],
            "blocked": [{"tool": "bash", "command": "git push", "cwd": j["folder"], "sha256": sha("git push")}] if r["status"] == "failed" else [],
            "opened": [{"kind": "session", "id": 12, "cwd": c, "pi_session_id": s} for s, c in j.get("opened", [])] if r.get("handoff") else [],
            "handoff": [{"key": "example-web", "status": "opened", "folder": d["lantern"], "session": 12, "pi_session_id": uid(5)},
                        {"key": "example-docs", "status": "failed", "folder": f"{d['home']}/work/none", "reason": "clone", "detail": "not found"}] if r.get("handoff") else [], "steps": steps}


def put_run(t, j, r, folder, meta=True):
    d, end = t.d, r["at"] + 90
    for f in ("preamble.md", "steps/2.preamble.md"):
        t.put(f"{folder}/{f}", "You run as a job.\n", at=end)
    t.put(f"{folder}/events.jsonl", dumps({"type": "session", "version": 3, "id": uid(100), "cwd": j["folder"]}) + "\n" + dumps({"type": "agent_start"}) + "\n", at=end)
    t.put(f"{folder}/stderr.log", "", at=end)
    t.put(f"{d['data']}/jobs/{j['id']}/sessions/{r['name']}.jsonl", dumps({"type": "session", "version": 3, "id": uid(100), "cwd": j["folder"]}) + "\n", at=end)
    if meta:
        t.put(f"{folder}/summary.md", f"# {j['name']} — {r['status']}\n\n## Summary\n{headline(r)}\n", at=end)
        t.put(f"{folder}/meta.json", dumps(run_meta(d, j, r)) + "\n", at=end)
    if any(s.startswith("Script") for s in j["steps"]):
        t.put(f"{folder}/script.out", "tide 4.2\n", at=end)
        t.put(f"{folder}/script.err", "", at=end)
        t.put(f"{folder}/steps/tides.out", "tide 4.2\n", at=end)
    if r.get("handoff"):
        t.put(f"{folder}/handoff.json", dumps({"items": [{"key": "example-web", "folder": d["lantern"], "title": "One CVE", "data": "CVE-2026-10001"}]}), at=end)
        t.put(f"{folder}/handoff/example-web.md", "CVE-2026-10001\n", at=end)
    t.folder(folder, at=end)


def put_memory(t):
    d, n = t.d, 0
    for file, notes in d["notes"].items():
        lines = []
        for kind, text, x in notes:
            n += 1
            tags = f"kind:{kind} v:{x.get('v', 1)} src:{x['src']}" + (f" project:{x['project']}" if "project" in x else "") + (" locked" if x.get("locked") else "")
            end = f" ({x['end']} {stamp(d['now'] - 20 * DAY, '%Y-%m-%d')})" if "end" in x else ""
            lines.append(f"- [{tags}] {text} <!-- ^mem_{n:08x} -->{end}")
        t.put(f"{d['memory_dir']}/{file}", "\n".join(lines) + "\n")
    t.put(f"{d['memory_dir']}/FORGOTTEN.md", "".join(f"- {x} ({stamp(d['now'] - 20 * DAY, '%Y-%m-%d')}, ^mem_{n:08x})\n" for x in d["forgotten"]))
    for file, text in d["other_notes"].items():
        t.put(f"{d['memory_dir']}/{file}", text)


def entry(scope, seq):
    return f"Entry {seq} of {os.path.basename(scope)}: the tide was {seq % 7}.{seq % 10} m"


# v1's own (src/core/memory_tree.odin, memory_tree_open)
TIMELINES = """
CREATE TABLE IF NOT EXISTS entries (
	scope TEXT NOT NULL, seq INTEGER NOT NULL CHECK(seq >= 0), at INTEGER NOT NULL,
	actor TEXT NOT NULL, source TEXT NOT NULL, text TEXT NOT NULL, PRIMARY KEY(scope,seq));
CREATE INDEX IF NOT EXISTS agent_entries ON entries(at) WHERE actor != 'user';
CREATE TABLE IF NOT EXISTS blocks (
	scope TEXT NOT NULL, lo INTEGER NOT NULL, width INTEGER NOT NULL,
	rev INTEGER NOT NULL DEFAULT 0 CHECK(rev >= 0), summary TEXT, PRIMARY KEY(scope,lo,width),
	CHECK(lo >= 0 AND width >= 2 AND (width & (width-1)) = 0 AND lo % width = 0));
CREATE INDEX IF NOT EXISTS pending_blocks ON blocks(scope,width,lo) WHERE summary IS NULL;
"""


def timeline_rows(d):
    for scope, x in d["timelines"].items():
        for i in range(x["entries"]):
            yield "INSERT INTO entries VALUES(?,?,?,?,?,?)", (scope, i, d["now"] - (x["entries"] - i) * HOUR, "user" if i % 3 == 0 else "atlas", "user" if i % 3 == 0 else "agent", entry(scope, i))
        for lo, w in blocks(x["entries"]):
            done = lo + w <= x["summed"]
            yield "INSERT INTO blocks VALUES(?,?,?,?,?)", (scope, lo, w, x["revs"].get((lo, w), 0), f"Entries {lo} to {lo + w - 1}, in short" if done else None)


def put_timelines(t):
    path = f"{t.out}/data/memory-timelines.db"
    db = sqlite3.connect(path, isolation_level=None)
    db.execute("PRAGMA journal_mode=WAL")
    db.executescript(f"BEGIN;{TIMELINES}COMMIT;")
    db.execute("BEGIN")
    for sql, row in timeline_rows(t.d):
        db.execute(sql, row)
    db.execute("COMMIT")
    db.close()
    os.chmod(path, 0o600)


def journal_name(d, i):
    return f"recovery/{sha(d['recovery'][i]['path'])[:16]}-{d['now'] * 10**9:x}-{i + 1}.djr"


def journal(d, r):
    """A recovery file (src/core/doc_journal.odin): a header, then records, each with the CRC-32 of what is before it."""
    def record(body):
        return f'{body},"crc":{zlib.crc32(body.encode())}}}\n'
    head = dumps({"v": 1, "path": r["path"], "dev": 1, "ino": 2, "base_sha256": sha(r["base"]), "base_size": len(r["base"].encode()), "created": d["now"] - HOUR}) + "\n"
    out = head + record(dumps({"snap": r["snap"], "rev": r["rev"] - len(r["ops"])})[:-1])
    for i, op in enumerate(r["ops"]):
        out += record(dumps({"rev": r["rev"] - len(r["ops"]) + i + 1, "ops": [op]})[:-1])
    return out


def skill_text(s):
    return f"""---
name: {s['slug']}
description: "Says how to do {s['slug']}"
version: {s['version']}
created_by: {s['by']}
status: {s['status']}
locked: false
pinned: false
usage_count: 0
last_used_ts: 0
evidence: "{s.get('evidence', '')}"
---

# {s['slug']}

1. Run `git describe --tags --abbrev=0` to find the last tag.
2. Run `git log --oneline TAG..HEAD` and group the commits.
3. Check that every pull request is named once.

## Error Recovery

If there is no tag, run `git log --oneline` and say that it is the first release.
"""


def put_library(t):
    d, now = t.d, t.d["now"]
    stats, manifests = {}, {}
    for s in d["skills"]:
        text, base = skill_text(s), f"{d['main']}/skills/{s['slug']}"
        t.put(f"{base}/SKILL.md", text)
        for f, body in s.get("files", {}).items():
            t.put(f"{base}/{f}", body, 0o755 if f.endswith(".sh") else 0o644)
        if s.get("files"):
            m = "".join(f"{f}\0{int(f.endswith('.sh'))}\0{sha(body)}\n" for f, body in sorted(s["files"].items()))
            manifests[s["slug"]] = {"manifest_sha256": sha(m), "file_count": len(s["files"]), "updated_ts": now - 5 * DAY}
        stats[s["slug"]] = {"draft_hash": ledger_hash(text), "usage_count": s["uses"], "last_used_ts": now - DAY, "first_seen_ts": now - 30 * DAY, "graduated_version": 0,
                            "version_uses": s["uses"], "last_version": s["version"]}
    t.data("skill-asset-manifests.json", manifests)
    t.data("metrics/skill-stats.json", stats)
    t.data("metrics/skill-usage.jsonl", "".join(
        dumps({"ts": stamp(now - (i + 1) * HOUR, "%Y-%m-%dT%H:%M:%SZ"), "skill": s["slug"], "version": s["version"], "trigger": "agent", "harness": "codex", "cost_delta_usd": 0.0}) + "\n"
        for s in d["skills"] for i in range(s["uses"])))
    t.data("metrics/codex-skill-seen.txt", "".join(f"{a}\t{b}\n" for a, b in d["skills_seen"]))
    for f, text in d["instructions"].items():
        t.put(f"{d['main']}/instructions/{f}", text)
    t.put(f"{d['main']}/instructions/overrides.json", dumps(d["overrides"]) + "\n")
    t.put(f"{d['main']}/instructions/agents/{d['subagent']}.md", f"---\nname: {d['subagent']}\ndescription: Reads a change and says what is wrong\n---\nRead the diff first.\n")
    t.put(f"{d['main']}/instructions/prompts/{d['prompt']}.md", "Say what was done yesterday.\n")
    t.put(f"{d['main']}/atlas/HEARTBEAT.md", "Look at the tide once an hour.\n")
    t.put(f"{d['data']}/atlas/ATLAS.md", "You are the navigator. This text is the user's own.\n")

    targets = []
    sources = {"claude": ["AGENTS.md", "CLAUDE.md"], "codex": ["AGENTS.md", "codex.md"]}
    for i, (harness, ws, status, text, edited) in enumerate(d["plans"]):
        name = "global" if not ws else sha(ws)[:16]
        dest = f"{d['data']}/instruction-plans/{harness}/{name}.md"
        if status != "failed":
            t.put(dest, text + "A line the user added.\n" if edited else text)
        targets.append({"harness": harness, "workspace": ws, "destination": dest, "digest": sha(text), "change_id": i + 1 if status == "applied" else 0, "status": status,
                        "error": "the folder could not be made" if status == "failed" else "", "ts": now - 6 * DAY,
                        "sources": [{"path": f"{d['main']}/instructions/{f}", "digest": sha(d["instructions"][f])} for f in sources.get(harness, ["AGENTS.md"])]})
    t.data("instruction-plans/evidence.json", {"v": 1, "targets": targets})

    places = {"memory": (f"{d['memory_dir']}/recall/fact.md", None), "prompt": (f"{d['main']}/instructions/AGENTS.md", "Older rules.\n")}
    entries, changes = [], []
    for i, e in enumerate(d["ledger"], 1):
        path, before = places.get(e["kind"], (f"{d['main']}/skills/{e['id'][6:]}/SKILL.md", None))
        with open(t.out + path[len(d["root"]):], encoding="utf-8") as f:
            text = f.read()
        ts, snap = now - (20 - i) * DAY, f"{now - (20 - i) * DAY}-{sha(e['id'])[:12]}.bak"
        t.data(f"ledger-backups/{snap}", text)
        prev = f"{ts}-{sha(e['id'] + 'before')[:12]}.bak" if before else ""
        if before:
            t.data(f"ledger-backups/{prev}", before)
        why = {"who": "user", "why": "asked", "diff_summary": f"add {e['id']}"}
        entries.append({"id": e["id"], "kind": e["kind"], "path": path, "hash": ledger_hash(text), "status": "active", **why, "prev_hash": ledger_hash(before) if before else "",
                        "prev_snapshot_path": prev, "snapshot_path": snap, "ts": ts, "change_id": i})
        changes.append({"change_id": i, "entry_id": e["id"], "kind": e["kind"], "action": "recorded", **why, "ts": ts, "undoable": bool(before)})
    t.data("ledger.json", {"v": 1, "next_change_id": len(entries), "entries": entries, "changes": changes})
    for a in d["adoptions"]:
        skill = a["kind"] == "skill"
        name = "tidy-up" if skill else "CLAUDE.md"
        t.data(f"adoption-backups/{a['id']}/manifest.json", {
            "id": a["id"], "kind": a["kind"], "harness": "claude", "account": "Claude", "source_path": f"{d['home']}/.claude/" + (f"skills/{name}" if skill else name),
            "dest_path": f"{d['main']}/" + (f"skills/{name}" if skill else f"instructions/{name}"), "archived": True, "backup_rel": f"payload/{name}", "ts": now - 12 * DAY,
            "restored": a["restored"], "restored_ts": now - 11 * DAY if a["restored"] else 0})
        if skill:  # what goes back with it
            t.data(f"adoption-backups/{a['id']}/asset-manifest.json", {name: {"manifest_sha256": sha(""), "file_count": 0, "updated_ts": now - 12 * DAY}})
        t.data(f"adoption-backups/{a['id']}/payload/{name}" + ("/SKILL.md" if skill else ""), skill_text({"slug": name, "version": 1, "by": "user", "status": "active"}) if skill else "Be brief.\n")
    cmd = dumps({"type": "instructions_set", "target": "codex", "text": "Codex rules.\n"})
    t.data("metrics/pending-proposals.json", {"version": 2, "proposals": [
        {"id": p["id"], "kind": p["kind"], "signature": "cust_" + sha(p["id"])[:16], "scope_key": "", "scope_projects": "", "scope_harnesses": "", "scope_models": "", "session_id": uid(1),
         "project_tag": "", "summary": p["summary"], "why": "asked by the agent", "suggested_scope": "", "seen_sessions": 1, "seen_session_ids": uid(1), "similar_to": "", "conflict_note": "",
         **({"custom_cmd_type": "instructions_set", "custom_cmd_json": cmd} if p["kind"] == "customization" else {"a_retired_field": True}), "created_ts": now - 2 * DAY} for p in d["pending"]]})
    t.data("metrics/rejected-proposals.json", {"version": 1, "entries": [
        {"id": r["id"], "signature": "cust_" + sha(r["id"])[:16], "target_surface": r["kind"], "scope_key": "", "summary": r["summary"], "reason": r["reason"], "created_ts": now - 3 * DAY} for r in d["rejected"]]})


def put_per_project(t):
    d, now = t.d, t.d["now"]
    t.data("workspace-ids.json", json.dumps({"next": 7, "entries": [{"id": i, "checkout": c, "path": p, "dev": 1, "ino": 1000 + i, "workspace": w} for i, p, c, w in d["workspace_ids"]]}, indent=2, ensure_ascii=False))
    t.data("project-harnesses.json", {"v": 1, "choices": d["project_harness"]})
    t.data("harness-overlays.json", {"v": 1, "overlays": [
        {"overlay_id": o["id"], "owner_kind": "user", "mod_id": "", "harness": o["harness"], "row_id": o["row"], "status": "active", "min_version": o["min"], "install_cmd": "", "update_cmd": "",
         "expanded_install_cmd": "", "expanded_update_cmd": "", "why": o["why"], "created_ts": now - DAY, "status_rules": []} for o in d["overlays"]]})
    rows = {}
    for ws, tool, mode, origin in d["tools"]:
        rows.setdefault(ws, []).append({"id": tool, "mode": mode, "origin": origin})
    t.data("tool-catalog.json", {"v": 1, "managed_only": False, "defs": [], "globals": [], "workspaces": [{"key": ws, "managed_only": "", "tools": x} for ws, x in rows.items()]})
    old = {"source": "user_direct", "author": "user_direct", "created_from": ""}
    t.data("setup-templates.json", {"v": 1, "templates": [
        {"id": x["id"], "rev": x["rev"], "name": x["name"], "harness": "claude", "model": "", "selections": [{"id": a, "mode": b} for a, b in x["selections"]], "provenance": old, "history": []}
        for x in d["templates"]], "links": [{"project_id": p, "template_id": x, "mode": m, "pinned_rev": 0, "applied_rev": 2, "overrides": []} for p, x, m in d["template_links"]]})
    t.data("dry_docks.json", {"v": 1, "docks": [
        {"id": x["id"], "workspace_id": 7, "name": x["name"], "root_dir": f"{d['data']}/docks/{x['id']}", "recipe_id": x["recipe"], "created_at": now - 4 * DAY, "last_opened_at": now - DAY,
         "resources": [{"alias": a, "method": m, "source_path": s, "mount_path": f"{d['data']}/docks/{x['id']}/{a}", "branch": "",
                        "live_write_warning": f"Writes change {s}" if m == "symlink" else "", "made_branch": False} for a, m, s in x["resources"]]} for x in d["docks"]],
        "recipes": [{"id": x["id"], "name": x["name"], "description": "", "resources": [{"alias": a, "method": m, "source_path": s, "branch": ""} for a, m, s in x["resources"]],
                     "tool_overrides": x["tools"]} for x in d["recipes"]]})
    for x in d["docks"]:
        for a, m, s in x["resources"]:
            if m == "symlink":
                os.symlink(s, f"{t.out}/data/docks/{x['id']}/{a}")
            else:
                t.data(f"docks/{x['id']}/{a}/README.md", "A copy to work in.\n", mode=0o644)
    t.data("machines.json", {"next": 4, "machines": [{**{k: m[k] for k in ("no", "name", "target", "os", "arch")}, "core_path": "", "via": m["via"], "a_key_v1_does_not_know": 1} for m in d["machines"]]})


def service_toml(d, s):
    return f'name = "{s["name"]}"\nargv = ["/bin/sleep", "600"]\ncwd = "{d["harbor"]}"\nstart = "{s["start"]}"\nrestart = "on-failure"\n' + s.get("unknown", "")


def service_hash(toml, argv0):
    return sha(b"deckhand-service-v1\0" + str(len(toml.encode())).encode() + b":" + toml.encode() + b"\0argv0\0" + argv0.encode())


def mod_files(m):
    return f'id = "{m["id"]}"\nversion = "1.0.0"\napi = 1\nname = "{m["id"].title()}"\n' + (f'capabilities = {dumps(m["caps"])}\n' if "caps" in m else ""), "export default {}\n"


def mod_hash(toml, js):
    return sha(f"deckhand-mod-v1\0{len(toml)}:{toml}\0000:\0worker\0{len(js)}:{js}")


def put_programs(t):
    d, now, rows = t.d, t.d["now"], []
    for s in d["services"]:
        toml = service_toml(d, s)
        rows.append({"id": "u/" + s["slug"], "owner": "user", "created_by": "user", "approved_by": "user", "hash": service_hash(toml, "/bin/sleep"), "argv0": "/bin/sleep", "approved_at": now - 3 * DAY,
                     "stopped_by_user": s["stopped"], "restarts": s["restarts"], **({"last_exit": {"code": s["exit"], "signal": 0}} if s["exit"] is not None else {}), "toml": toml, "a_key_v1_does_not_know": "x"})
        t.data(f"services/{s['slug']}/service.toml", toml)
        t.data(f"services/{s['slug']}/logs/current.log", "listening\n")
        t.data(f"services/{s['slug']}/run.lock", "")
    t.data("services.json", {"v": 1, "services": rows, "a_top_key_v1_does_not_know": True})
    mods = {}
    for m in d["mods"]:
        toml, js = mod_files(m)
        t.data(f"mods/{m['id']}/mod.toml", toml)
        t.data(f"mods/{m['id']}/worker/main.js", js)
        mods[m["id"]] = {"approved_hash": mod_hash(toml if m["approved"] else toml + "# before\n", js), "hold": m["hold"], "last_error": "", "use_count": m["uses"], "error_count_total": 0, "total_ms": 40 * m["uses"],
                         "last_used_ts": now - DAY if m["uses"] else 0, "first_seen_ts": now - 9 * DAY, "baseline_metric": -1.0, "current_metric": -1.0, "archived": False}
    t.data("mod-state.json", {"v": 1, "mods": mods})
    t.data("ui/theme/night.json", dumps({"name": "Night", "colors": {}}), mode=0o644)
    for f in ("keys.json", "layouts/main.json", "panels/tides/panel.json"):
        t.data(f"ui/{f}", "{}\n", mode=0o644)


def zstd(text):
    """A zstd frame whose one block isn't compressed: Python 3.11 has no zstd, and this way the bytes are always the same."""
    b = text.encode()
    assert 256 <= len(b) < 65536 + 256
    return bytes.fromhex("28b52ffd60") + (len(b) - 256).to_bytes(2, "little") + (1 | len(b) << 3).to_bytes(3, "little") + b


def put_agents(t):
    """The agents' own folders, and each one's transcripts."""
    d, now, home = t.d, t.d["now"], t.d["home"]
    ts = stamp(now - DAY, "%Y-%m-%dT%H:%M:%S.000Z")

    def lines(*rows):
        return "".join(dumps(r) + "\n" for r in rows)

    def pi(folder, i, cwd, said):
        t.put(f"{folder}/{stamp(now - DAY, '%Y-%m-%dT%H-%M-%S-000Z')}_{i}.jsonl", lines(
            {"type": "session", "version": 3, "id": i, "timestamp": ts, "cwd": cwd},
            {"type": "message", "id": "a1", "parentId": None, "timestamp": ts, "message": {"role": "user", "content": [{"type": "text", "text": said}], "timestamp": now * 1000}},
            {"type": "message", "id": "a2", "parentId": "a1", "timestamp": ts, "message": {"role": "assistant", "content": [{"type": "text", "text": "Done: " + said}], "timestamp": now * 1000}}), at=now - DAY)
    where = {s["id"]: s["cwd"] for s in d["sessions"]}
    for i in d["transcripts"]["pi"]:
        pi(f"{home}/.pi/agent/sessions/--{where[i].lstrip('/').replace('/', '-')}--", i, where[i], f"Mend the pier, {i[:8]}")
    for i in d["transcripts"]["atlas"]:
        pi(f"{d['data']}/home", i, d["main"], "Navigator, chart the course")
    for h in d["history"]:
        if h["id"] in d["transcripts"]["claude"]:
            t.put(f"{h['account']}/projects/{''.join(c if c.isascii() and c.isalnum() else '-' for c in h['cwd'])}/{h['id']}.jsonl", lines(
                {"type": "user", "uuid": uid(201), "parentUuid": None, "sessionId": h["id"], "cwd": h["cwd"], "timestamp": ts, "message": {"role": "user", "content": "Polish the lens"}},
                {"type": "assistant", "uuid": uid(202), "parentUuid": uid(201), "sessionId": h["id"], "cwd": h["cwd"], "timestamp": ts,
                 "message": {"role": "assistant", "model": "stand-in", "content": [{"type": "text", "text": "The lens shines."}]}}), at=now - DAY)
        if h["id"] in d["transcripts"]["codex"]:
            t.put(f"{h['account']}/sessions/{stamp(now - DAY, '%Y/%m/%d')}/rollout-{stamp(now - DAY, '%Y-%m-%dT%H-%M-%S')}-{h['id']}.jsonl", lines(
                {"timestamp": ts, "type": "session_meta", "payload": {"id": h["id"], "timestamp": ts, "cwd": h["cwd"], "source": "cli", "originator": "codex_cli_rs", "cli_version": "0.0.0"}},
                {"timestamp": ts, "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Port the tide table"}]}},
                # a skill it used, which v1 has counted already (codex-skill-seen.txt)
                {"timestamp": ts, "type": "response_item", "payload": {"type": "function_call", "call_id": "c1", "name": "read_file", "arguments": dumps({"path": f"{d['main']}/skills/tide-table/SKILL.md"})}},
                {"timestamp": ts, "type": "response_item", "payload": {"type": "function_call_output", "call_id": "c1", "output": "Says how to do tide-table"}}), at=now - DAY)
            t.put(f"{h['account']}/session_index.jsonl", lines({"id": h["id"], "thread_name": h["title"], "updated_at": ts}))
    i, day = uid(15), now - 40 * DAY  # one that Codex has compressed
    t.put(f"{d['codex2']}/sessions/{stamp(day, '%Y/%m/%d')}/rollout-{stamp(day, '%Y-%m-%dT%H-%M-%S')}-{i}.jsonl.zst", zstd(lines(
        {"timestamp": ts, "type": "session_meta", "payload": {"id": i, "timestamp": ts, "cwd": d["harbor"], "source": "cli", "originator": "codex_cli_rs", "cli_version": "0.0.0"}},
        {"timestamp": ts, "type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"type": "input_text", "text": "Stow the anchor"}]}})), at=day)
    for i in d["transcripts"]["copilot"]:
        t.put(f"{home}/.copilot/session-state/{i}/events.jsonl", lines(
            {"type": "session.start", "id": uid(211), "timestamp": ts, "parentId": None, "data": {"sessionId": i, "context": {"cwd": d["harbor"]}}},
            {"type": "user.message", "id": uid(212), "timestamp": ts, "parentId": uid(211), "data": {"content": "Count the gulls"}}), at=now - DAY)
    for place in (f"{home}/.gemini/antigravity-cli", f"{d['data']}/antigravity/profiles/work/antigravity-cli"):
        for i in d["transcripts"]["antigravity"]:
            t.put(f"{place}/conversations/{i}.db", "FAKE: agy's own format, never read by Deckhand\n")
        t.put(f"{place}/conversation_summaries.db", "FAKE: agy's own format\n")
        t.put(f"{place}/settings.json", "{}\n")
    for f, text in ((".claude/settings.json", "{}\n"), (".claude-work/settings.json", "{}\n"), (".codex/config.toml", ""), (".codex-work/config.toml", ""), (".gemini-side/antigravity-cli/settings.json", "{}\n")):
        t.put(f"{home}/{f}", text)
    # which answers Deckhand got in an agy conversation, and what it told it: Deckhand's own, in agy's folder
    t.data(f"antigravity/profiles/work/antigravity-acp/deckhand-sessions/{sha(uid(31))[:32]}.json", {"sessionId": uid(31), "produced": [{"ts": (now - DAY) * 1000, "ok": True}], "rev": 1, "sectionHashes": {"memory": sha("x")}})
    t.put(f"{home}/.pi/agent/APPEND_SYSTEM.md", "Answer in one paragraph.\n")
    for f in d["credentials"]:
        t.put(f"{d['root']}/{f}", "FAKE-CREDENTIAL-NOT-REAL\n")
    t.data("antigravity/accounts.json", json.dumps({"accounts": [{k: v for k, v in a.items() if v} for a in d["accounts"]["antigravity"]], "defaultAccount": "work",
                                                    "a_key_v1_does_not_know": 1}, indent=2, ensure_ascii=False) + "\n")


def put_files(t):
    """The projects' own files, and the files that recovered edits belong to."""
    d = t.d
    for f, text in ((f"{d['harbor']}/README.md", "# Harbor\n"), (f"{d['harbor']}/src/main.txt", "one\ntwo\n"), (f"{d['lantern']}/README.md", "# Lantern\n"), (f"{d['uni']}/notes.txt", "x\n"),
                    (f"{d['chats']}/AGENTS.md", "Chats run here.\n")):
        t.put(f, text, 0o644)
    for i, r in enumerate(d["recovery"]):
        if r["state"] == "diverged":
            t.put(r["path"], r["disk"], 0o644)
        elif r["state"] == "same":
            t.put(r["path"], r["base"], 0o644)
        t.data(journal_name(d, i), journal(d, r))
    os.chmod(f"{t.out}/data/recovery", 0o700)


def b64(b):
    return base64.urlsafe_b64encode(b).rstrip(b"=").decode()


def put_not_imported(t):
    """What §4.3 says v2 starts fresh. Whatever would be a secret says that it is a fake."""
    d, now = t.d, t.d["now"]
    fake = b"FAKE NOT A KEY  FAKE NOT A KEY  "
    t.data("tokens.json", "deckhand-mac 1 tokens " + "0" * 64 + "\n" + dumps({"v": 1, "holder": "0123456789abcdef", "tokens": [{"term": 7, "kind": "pi", "sha256": sha("FAKE")}]}) + "\n")
    t.data("handover.json", "deckhand-mac 1 handover " + "0" * 64 + "\n" + dumps(
        {"v": 1, "min_reader": 1, "holder": "0123456789abcdef", "written": now - HOUR, "terminals": [{"term": 7, "offset": 120, "sha256": sha("FAKE SNAPSHOT\n"), "format": "vt", "inexact": False}]}) + "\n")
    t.data("handover/7.snap", "FAKE SNAPSHOT\n")
    t.data("window-floor", "0.9.0\n")
    t.data("update.json", {"checks": False, "last_ok": now - DAY, "last_try": now - DAY, "skip": "0.9.9", "backup": d["previous_app"], "backup_for": "0.9.2",
                           "backup_starts": 1, "staged": ""})
    t.data("grants.json", {"v": 1, "next_id": 2, "next_group": 1, "migrated": True, "propose_only": 0, "grants": [
        {"id": 1, "user": "uid:501", "agent": {"harness": "pi", "profile": "default"}, "machine": "pier.example", "actions": 32, "targets": [{"kind": 1, "id": "2"}], "duration": 2, "created_from": 0,
         "created_ts": now - DAY, "last_used_ts": 0, "state": 0, "ended": "", "boot": "0123456789abcdef", "groups": 0, "undone_groups": 0}], "groups": []})
    t.data("web-devices.json", {"v": 1, "devices": [{"id": "0123456789ab", "name": "A phone", "hash": sha("FAKE TOKEN"), "key": sha("FAKE KEY"), "paired": now - 9 * DAY, "last_seen": now - DAY}]})
    t.data("web_push_subscriptions.json", {"v": 1, "subscriptions": [{"device_id": "0123456789ab", "endpoint": "https://push.example/FAKE", "p256dh": b64(b"\x04" + fake * 2), "auth": b64(fake[:16]), "created": now - 9 * DAY}]})
    t.data("web_push_vapid.json", {"v": 1, "private_key": b64(fake), "public_key": b64(b"\x04" + fake * 2)})
    t.data("usage-salt", fake)
    ns = (now - DAY) * 10**9
    rows = {"session-titles.tsv": ["pi-desk session titles 2"], "codex-sessions.tsv": ["deckhand codex sessions 1"]}  # v1's old name is still in the first one's
    for p, _, names in sorted(os.walk(f"{t.out}/home")):
        for f in sorted(names):
            path, size = f"{d['home']}{p[len(t.out) + 5:]}/{f}", os.path.getsize(f"{p}/{f}")
            if uid(1) in path:  # only this one: v1 reads the others' transcripts
                rows["session-titles.tsv"].append(f"{size}\t{ns}\t{size}\t0\t0\t{path}\t\t{CACHED}\t")
            elif f.startswith("rollout-") and f.endswith(".jsonl"):
                rows["codex-sessions.tsv"].append(f"{size}\t{ns}\t{ns}\tcli\t{f[-42:-6]}\t{d['codex2']}\t{d['harbor']}\t{path}")
    for name, lines in rows.items():
        t.data(name, "\n".join(lines) + "\n")
    t.data("claude-hints.json", {"version_dismissed": "2.1.200"})
    t.data("memory-metrics.jsonl", dumps({"ts": now - DAY, "op": "search", "ms": 3}) + "\n")
    t.data("antigravity/agy-seen.json", {"path": f"{d['home']}/.local/bin/agy", "size": 1, "mtime": now - DAY, "version": "1.5.25"})
    t.data("antigravity/agy-models.json", {"work": {"count": 3, "at": now - DAY}})
    t.data("antigravity/agy-model-lists.json", {"work": {"models": [{"id": "stand-in", "name": "Stand-in"}], "thinking": [], "at": (now - DAY) * 1000}})
    t.data("background-core-noticed", "shown\n")
    db = sqlite3.connect(f"{t.out}/data/memory-index.db")  # a cache from some older v1: this one makes it again, and §4.3 imports nothing of it
    db.execute("CREATE TABLE stale(text)")
    db.commit()
    db.close()
    t.data("a-file-v1-does-not-know.json", {"left": "alone"})


def put_unnamed(t):
    """What v1 has in its folders beside the stores of §4.2 and §4.3 (stores.py finds them in its source)."""
    d, now = t.d, t.d["now"]
    t.data("editor.json", d["editor"])
    t.data("commands.log", dumps({"ts": stamp(now - DAY, "%Y-%m-%dT%H:%M:%SZ"), "event": "command", "command": {"type": "get_state"}}) + "\n")
    t.data("commands.log.1", "{}\n")
    for f in ("core.log", "holder.log", "diagnostics.log"):
        t.data(f"run/{f}", "Deckhand: started\n")
    t.data("run/core.refused", "another Deckhand is running\n")
    t.data("core/.install.lock", "")
    t.data("core/10-0123456789ab/deckhand-core", "not a program\n")
    os.symlink("10-0123456789ab", f"{t.out}/data/core/current")
    # as Chromium lays it out; its own formats aren't imitated
    t.data("browser/profile/Default/Preferences", {"rlz": {"disabled": True}})
    t.data("browser/cef.log", "started\n")
    for f in ("comments/c-4242-1.png", "apps/shots/7-1.png"):
        t.data(f, b"\x89PNG\r\n\x1a\n")
    t.data("grant-bases/1/mod.toml", mod_files(d["mods"][0])[0])
    t.data("grant-bases/1/worker-main.js", mod_files(d["mods"][0])[1])
    t.data("machines-reachable.grant", "")  # it says what it says by being there; Linux only
    t.data("mod-execs", "999999 1\n")  # pid and start time of a program a mod runs: no such process
    t.data("pi-handoff/1a2b3c4d.jsonl", dumps({"type": "session", "version": 3, "id": uid(41), "cwd": d["harbor"]}) + "\n")
    t.data("machine-install/job-a1b2c3/release.json", "{}\n")
    t.data("updates/dl-a1b2c3/zip.sig", "not a signature\n")
    t.data("atlas/GUIDE.md", "# Guide\n")
    t.data("atlas/ATLAS.md.bak-2026-01-01", "An older starter.\n")
    # what v1 makes from skills and subagents for each agent. Running agents and links in agy's profiles use these paths
    skill = skill_text(d["skills"][0])
    for folder in ("pi", "codex", "pi-explicit", "pi-projects/0123456789abcdef", "pi-explicit-projects/0123456789abcdef", "claude-plugin/skills", "claude-projects/0123456789abcdef/skills", "agy-plugin/skills",
                   "agy-projects/0123456789abcdef/skills", "copilot-plugin/skills", "copilot-projects/0123456789abcdef/skills"):
        t.data(f"harness-skills/{folder}/{d['skills'][0]['slug']}/SKILL.md", skill)
    for f in ("claude-deckhand/0123456789abcdef/agents/reviewer.md", "agy-subagents/0123456789abcdef/agents/reviewer.md", "copilot-deckhand/0123456789abcdef/agents/deckhand-reviewer.agent.md",
              "codex-deckhand/0123456789abcdef/deckhand-reviewer.toml"):
        t.data(f"harness-skills/{f}", "Read the diff first.\n")
    os.makedirs(f"{t.out}/data/antigravity/profiles/work/config/plugins")
    os.symlink(f"{d['data']}/harness-skills/agy-plugin", f"{t.out}/data/antigravity/profiles/work/config/plugins/deckhand-skills")
    t.put(f"{d['main']}/instructions/agents/.archived/scout.md", "---\nname: scout\ndescription: Not used any more\n---\nLook around.\n")
    # in the user's projects
    for f, text in (("agents/keeper.md", "---\nname: keeper\ndescription: Keeps the lamp\n---\nTrim the wick.\n"), ("prompts/watch.md", "Who is on watch?\n"), ("skills/knots/SKILL.md", "Tie a bowline.\n"),
                    ("apps.json", '{"apps": []}\n')):
        t.put(f"{d['harbor']}/.deckhand/{f}", text, 0o644)
    t.put(f"{d['lantern']}/.pi-desk/apps.json", '{"apps": []}\n', 0o644)  # its name before the rename: v1 still reads it
    t.put(f"{d['home']}/work/.dh-clone-4242-1/README.md", "half a clone\n", 0o644)


def build(d, out):
    """Writes the whole fixture into OUT/data and OUT/home."""
    os.makedirs(f"{out}/data", mode=0o700)
    t = Tree(d, out)
    t.data("workspace.json", dumps(workspace(d)))
    for name in ("core.lock", "instance.lock"):
        t.data(name, "")
    put_files(t)
    put_memory(t)
    put_timelines(t)
    put_jobs(t)
    put_per_project(t)
    put_library(t)
    put_programs(t)
    put_agents(t)
    put_not_imported(t)
    put_unnamed(t)

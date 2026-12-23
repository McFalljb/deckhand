"""Runs inside the parity runner's sandbox (box.py): starts the real v1 on the fixture, asks it what it
sees, and says that in the same neutral terms as whole.expected(). It compares nothing.
"""
import contextlib
import json
import os
import re
import sqlite3
import time
import traceback

import broken
import v1
import whole

# What v1 prints whatever it finds: anything else is about what it read, and is reported.
CHATTER = re.compile(r"serve: (pid|stopp)|^export |^\[autotest\]|workspace restored|first layout|session started|file I/O on the core|FILES listed"
                     r"|workspace save checks|^\s*$|saved \(spec")


def main(base, world, job):
    os.makedirs(world, exist_ok=True)
    fixture, d = f"{world}-fixture", whole.describe(world, int(time.time()))
    whole.build(d, fixture)
    chosen = [broken.VARIANTS[name] for name in job["variants"]]
    for v in chosen:
        if not v.late:
            v.do(d, fixture)
    with open(f"{fixture}/data/window-floor", "w") as f:  # a stand-in window has no version: with the fixture's own floor v1 turns it away
        f.write("0.0.0\n")
    driver = v1.Driver(world, f"{base}/v1", f"{base}/window_relay", prepared=fixture)
    for v in chosen:
        if v.late:  # on the runner's own copy: it can't copy a file it can't read
            v.do(d, world)
    for v in chosen:
        v.truth(d)
    before = files(f"{world}/data")
    out = {"seen": {}, "nudged": {}, "trouble": ""}
    try:
        driver.start()
        out["seen"] = Look(driver, d).all({k for v in chosen for k in v.shows})
        if not chosen:
            out["nudged"] = nudge(driver, d)
        driver.stop()
    except Exception as e:  # the check says it, with the variant
        out["trouble"] = f"{type(e).__name__}: {e}\n{traceback.format_exc()[-1500:]}"
    finally:
        driver.close()
    after = files(f"{world}/data")
    out["expected"] = {k: x for k, x in whole.shown(d).items() if not chosen or k in out["seen"]}
    out["log"] = sorted({re.sub(r"^\S+Z ", "", line).removeprefix("Deckhand: ") for line in driver.core_log().splitlines() if not CHATTER.search(line)})
    out["lost"] = {k: lost(before[k], after.get(k, b"")) for k in before if k.endswith(".json") and after.get(k) != before[k]}
    out["written"] = sorted(k for k in before if after.get(k) != before[k])
    old, new = (rows(f"{at}/data/memory-timelines.db") for at in (fixture, world))
    out["rows_lost"] = [r for r in old if r not in new]
    return json.loads(json.dumps(out, ensure_ascii=False).replace(world, "$ROOT"))


def files(top):
    """{path: what is there} for every file under the data folder, links not followed."""
    out = {}
    for p, dirs, names in os.walk(top):
        for f in names + [x for x in dirs if os.path.islink(f"{p}/{x}")]:
            path = f"{p}/{f}"
            try:
                if os.path.islink(path):
                    out[os.path.relpath(path, top)] = os.readlink(path)
                else:
                    with open(path, "rb") as h:
                        out[os.path.relpath(path, top)] = h.read()
            except OSError as e:
                out[os.path.relpath(path, top)] = type(e).__name__
    return out


def lost(before, after):
    """Where a JSON store's old values aren't in the new one, or are others: ["services[u/lamp].toml", ...]. Lists are matched by their items' ids."""
    def leaves(v, at=""):
        if isinstance(v, dict):
            for k, x in v.items():
                yield from leaves(x, f"{at}.{k}".strip("."))
        elif isinstance(v, list):
            for i, x in enumerate(v):
                key = next((x[k] for k in ("id", "no", "name", "key", "overlay_id", "workspace", "template_id", "cwd", "root", "kind") if k in x), i) if isinstance(x, dict) else i
                yield from leaves(x, f"{at}[{key}]")
        else:
            yield at, v
    try:
        old, new = dict(leaves(json.loads(before))), dict(leaves(json.loads(after)))
    except (ValueError, TypeError):
        return ["it wasn't JSON, or isn't now"]
    return sorted(k for k, v in old.items() if k not in new or new[k] != v)


def rows(path):
    try:
        with contextlib.closing(sqlite3.connect(f"file:{path}?mode=ro", uri=True)) as db:
            return [[*r] for table in ("entries", "blocks") for r in db.execute(f"SELECT * FROM {table}")]
    except sqlite3.Error:
        return []


class Look:
    """What v1 shows its user, store by store. A command v1 refuses is what it shows: "refused: why"."""

    def __init__(self, driver, d):
        self.driver, self.d, self.asked, self.listed = driver, d, {}, None
        self.state = self.ask({"type": "get_state"})
        self.project = {p["cwd"]: p["id"] for p in self.state["projects"]}

    def ask(self, command, who="user"):
        r = self.driver.act(who, {"command": command})
        if r.kind != "done":
            return f"{r.kind}: {r.text}"
        data = r.data.get("data")
        try:
            return json.loads(data) if isinstance(data, str) and data[:1] in "{[" else data
        except ValueError:
            return "v1 answers with JSON that doesn't parse"

    def all(self, only=()):
        out = {}
        for name in dir(self):
            if name.startswith("see_") and (not only or name[4:] in only):
                try:
                    out[name[4:]] = getattr(self, name)()
                except (KeyError, TypeError, IndexError, StopIteration) as e:  # an answer without what is looked for: a refusal, mostly
                    out[name[4:]] = f"nothing ({type(e).__name__})"
        return out

    def see_projects(self):
        return sorted(p["cwd"] for p in self.state["projects"] if p["cwd"] != self.d["chats"])

    def see_names(self):
        return {p["cwd"]: p["name"] for p in self.state["projects"] if p["name"] and p["cwd"] != self.d["chats"]}

    def see_pinned(self):
        return self.state["sidebar"]["pinned_projects"]

    def see_hidden(self):
        return self.state["sidebar"]["hidden_projects"]

    def tabs(self, s):
        """A session's tabs as whole.tab() says them, its trees of panes, and which tab is the active one."""
        def leaves(tree, n=None):
            node = tree["nodes"][tree["root"] if n is None else n]
            return [node["pane"]] if node["leaf"] else leaves(tree, node["a"]) + leaves(tree, node["b"])

        def shape(tree, n=None):
            node = tree["nodes"][tree["root"] if n is None else n]
            return leaves(tree).index(node["pane"]) if node["leaf"] else {"split": node["dir"], "ratio": round(node["ratio"], 3), "a": shape(tree, node["a"]), "b": shape(tree, node["b"])}
        st, out = self.driver.user.state, []
        panes, files = st[f"panes:{s['id']}"], s["ide"]
        for t in st[f"tabs:{s['id']}"]:
            (kind, x), = t["kind"].items()
            kind = kind.removesuffix("_tab")
            tab = {k: x[k] for k in ("path", "url", "view", "args", "account") if x.get(k)}
            if kind in ("claude", "copilot", "agy"):
                kind, tab["id"] = next((y.get("harness") or y["kind"], y["claude_session_id"]) for q in self.state["open_sessions"] for y in q["tabs"] if y["id"] == t["id"])
            if kind in ("shell", "browser"):
                tab["title"] = t["title"]
            if kind == "editor":
                del tab["view"]
            if t.get("cwd"):
                tab["cwd"] = t["cwd"]
            here = panes["nodes"] and t["pane"] in leaves(panes)
            tab["pane"] = leaves(panes).index(t["pane"]) if here else f"file {leaves(files).index(t['pane'])}" if files["nodes"] and t["pane"] in leaves(files) else "none"
            out.append({"kind": kind, **tab})
        active = s["active_tab"] or next((p["active"] for p in panes["panes"] if p["id"] == panes["focused_pane"]), 0)  # it mirrors the pane's, and may be 0 while a session isn't shown
        return {"tabs": out, "panes": shape(panes) if len(panes["panes"]) > 1 else None, "file_panes": shape(files) if len(files["panes"]) > 1 else None,
                "active": next((i for i, t in enumerate(st[f"tabs:{s['id']}"]) if t["id"] == active), -1)}

    def see_sessions(self):
        out, project = {}, {i: cwd for cwd, i in self.project.items()}
        for s in self.driver.user.state["sessions"]["open_sessions"]:
            if s["agent"] == "files" or s["home"]:
                continue
            x = self.tabs(s)
            if not x["file_panes"] and any(t["kind"] == "editor" for t in x["tabs"]):
                del x["active"]
            out[s["pi_session_id"]] = {"agent": x["tabs"][0]["kind"], "cwd": s["cwd"], "project": project[s["project_id"]], "from_job": [s["origin_job"], s["origin_run"]] if s["origin_job"] else [], **x}
        return out

    def see_file_tabs(self):
        return {s["cwd"]: self.tabs(s)["tabs"] for s in self.driver.user.state["sessions"]["open_sessions"] if s["agent"] == "files"}

    def see_atlas(self):
        s = next(s for s in self.driver.user.state["sessions"]["open_sessions"] if s["home"])
        x = self.tabs(s)
        return {"id": s["pi_session_id"], "active": x["active"], "tabs": x["tabs"]}

    def see_pi_titles(self):
        for _ in range(60):
            out = {s["pi_session_id"]: s["title"] for s in self.driver.user.state["sessions"]["open_sessions"] if s["pi_session_id"] in (whole.uid(1), whole.uid(5))}
            if all(out.values()):
                break
            time.sleep(0.25)
            self.ask({"type": "get_state"})
        return out

    def see_history(self):
        out = {}
        both = self.driver.user.state["claude"]
        for h in both["claude_history"] + both.get("copilot_history", []):
            agent = h.get("harness") or ("codex" if h["codex"] else "claude")
            out[h["id"]] = {"agent": agent, **{k: h[k] for k in ("cwd", "title", "used", "named", "model", "account", "args")}}
        running = next((t["session_id"] for s in self.driver.user.state["sessions"]["open_sessions"] for t in (x["kind"].get("claude_tab") for x in self.driver.user.state[f"tabs:{s['id']}"]) if t and t["model"]), "")
        for k in ("used", "model"):
            out.get(running, {}).pop(k, "")
        return out

    def see_accounts(self):
        return {"claude": [a["dir"] for a in self.state["claude_accounts"] if a["source"] == "added"], "codex": [a["dir"] for a in self.state["codex_accounts"] if a["source"] == "added"],
                "antigravity": [a["dir"] if a["name"] == "in-place" else a["name"] for a in self.state["antigravity_accounts"]]}

    def see_settings(self):
        s = self.driver.user.state["settings"]["settings"]
        out = {k: s[k] for k in ("theme", "appearance", "text_size", "reduce_motion", "agent_name", "atlas_learns", "memory_project_links", "memory_fts_retention_days", "claude_account_default", "home_dir", "keep_sessions",
                                 "remote_machines")}
        ours = self.d["settings"]
        return {**out, "terminal_text_size": s["term_text_pt"], "job_limits": {k: v for k, v in s["job_limits"].items() if v}, "folders": {k: v for k, v in s["folders"].items() if v},
                "pi_extensions": {x["name"]: x["on"] for x in s["pi_extensions"]},
                **{k: {a: {b: s[k][a][b] for b in v} if isinstance(v, dict) else s[k][a] for a, v in ours[k].items()} for k in ("confirm", "confirm_close") if k in ours}}

    def see_main_folder(self):
        return self.driver.user.state["settings"]["settings"]["home_dir"]

    def see_update_checks(self):
        return self.state["update"]["checks"]

    def see_workspace_ids(self):
        """The numbers v1 has for folders: it needs them for the first file it opens, and then writes its list with what it kept of the old one."""
        self.ask({"type": "doc_open", "path": f"{self.d['harbor']}/README.md"})
        with open(f"{self.d['data']}/workspace-ids.json", encoding="utf-8") as f:
            return {str(e["id"]): e["path"] for e in json.load(f)["entries"] if e["id"] <= 7}

    def job_list(self):
        if not self.listed:
            for _ in range(48):  # v1 reads the notes a few seconds after its start
                self.listed = self.ask({"type": "job_list"})
                if self.listed["jobs"]:
                    break
                time.sleep(0.25)
        return self.listed

    def runs(self, job):
        if job not in self.asked:
            try:
                r = self.ask({"type": "job_runs", "job": job, "limit": 100}, "atlas")  # whose connection ends at such a line; the window's would wait
            except v1.Trouble:  # v1 puts each meta.json into its answer as it is (jobs.odin, job_runs_json), so with a bad one the line isn't JSON
                r = "no answer the runner can read"
            self.asked[job] = r["runs"] if isinstance(r, dict) else r
        return self.asked[job]

    def see_jobs(self):
        out = {}
        for j in sorted(self.job_list()["jobs"], key=lambda j: j["id"] == self.d["jobs"][0]["id"]):  # last: after an answer nobody can read, the runner reads no more
            runs = self.runs(j["id"])
            out[j["id"]] = x = {"due": j["next_due"], "paused": j["paused_why"] if j["paused"] else "", "handled": j.get("needs_you_handled", False),
                                **{k: j[k] for k in ("enabled", "needs_you", "unread", "last_run", "last_status", "last_headline", "recent")},
                                "runs": {r["run"]: {k: r["meta"][k] for k in ("status", "cost", "read", "delivered")} for r in runs} if isinstance(runs, list) else runs}
            if j["error"]:
                x["error"] = j["error"]
        return out

    def see_spent(self):
        return round(sum(r["meta"]["cost"] for j in self.job_list()["jobs"] for r in self.runs(j["id"])), 6)

    def see_jobs_paused_all(self):
        return self.job_list()["paused"]

    def see_notes(self):
        out = {}
        for tier in ("loaded", "recall"):
            r = self.ask({"type": "memory_list", "tier": tier, "limit": 100})
            for i in r["items"] if isinstance(r, dict) else []:
                known = whole.expected(self.d)["notes"].get(i["id"], {})
                out[i["id"]] = {**known, "pinned": tier == "loaded", "text": i["text"], "v": i["version"], "src": i["source"], "locked": i["locked"]}
                if "trigger" in i:
                    out[i["id"]]["error"] = i["trigger"]
        return out

    def search(self, query, wait=True, **more):
        for _ in range(60):  # the index is made while v1 runs
            r = self.ask({"type": "memory_search", "query": query, **more})
            if not isinstance(r, dict):
                return r
            if r["hits"] or not wait:
                break
            time.sleep(0.25)
        return r["hits"]

    def see_memory_search(self):
        return {q: sorted({h["title"].partition(" — ")[0] for h in self.search(q, wait, kind="memory")}) for q, wait in (("barometer", True), ("whale oil", False))}

    def see_transcripts(self):
        """Words only that agent's transcript has, looked for in every project and account. In test mode v1 indexes no others."""
        return {a: bool(self.search(q, kind="transcript", all_projects=True, all_accounts=True)) for a, q in whole.SAID.items()}

    def see_timelines(self):
        out = {}
        for scope in self.d["timelines"]:
            r = self.ask({"type": "memory_timeline", "scope": scope})
            if not isinstance(r, dict):
                out[scope] = r
                continue
            waiting = self.ask({"type": "memory_timeline", "scope": scope, "pending_only": True})
            row = next(iter(waiting["scopes"]), {}) if isinstance(waiting, dict) else {}
            nap = row.get("next_nap") or {}
            out[scope] = {"entries": r["lines"][-1]["hi"] + 1 if r["lines"] else 0, "waiting": row.get("pending_count", 0) if isinstance(waiting, dict) else waiting,
                          "next": f"{nap['lo']}+{nap['width']} rev {nap['rev']}" if nap else ""}
        return out

    def see_timelines_take(self):
        """Whether a timeline takes one more entry: v1 looks only then whether it is whole."""
        return {cwd: "done" if isinstance(r := self.ask({"type": "memory_note", "text": "One entry more", "project_id": self.project[cwd]}), dict) else r for cwd in (self.d["harbor"], self.d["uni"])}

    def see_recovery(self):
        out = {}
        for r in self.driver.user.state["docs"]["docs_recoverable"]:
            both = self.ask({"type": "doc_recover", "journal_id": r["journal_id"], "action": "compare"})
            out[f"recovery/{r['journal_id']}.djr"] = {"path": r["path"], "text": both["text"], "state": "missing" if r["missing"] else "diverged" if r["diverged"] else "same"}
        return out

    def see_skills(self):
        self.see_transcripts()  # while v1 reads Codex's, it counts the skills they used
        return {s["name"]: {"status": s["status"], "version": s["version"], "uses": s["usage_count"]} for s in self.ask({"type": "skill_list"})["skills"]}

    def see_skill_trust(self):
        return {s["name"]: s["assets"]["trusted"] for s in self.ask({"type": "skills_inventory"})["deckhand_skills"] if s["assets"]["has_assets"]}

    def see_instructions(self):
        r = self.ask({"type": "instructions_get", "target": "global"})
        return sorted((["AGENTS.md"] if r["global"]["exists"] else []) + [os.path.basename(h["override_path"]) for h in r["harnesses"].values() if h["override_exists"]])

    def see_instruction_plans(self):
        out = []
        for p in self.d["plans"]:
            r = self.ask({"type": "instruction_plan", "harness": p["harness"], **({"project_id": self.project[p["workspace"]]} if p["workspace"] else {})})
            e = r["plans"][0]["evidence"]
            out.append({"harness": p["harness"], "workspace": p["workspace"], "status": e.get("applied", e["status"]), "edited": "changed on disk" in e.get("reason", ""), "change_id": e.get("change_id", 0),
                        "destination": r["plans"][0]["destination"]})
        return out

    def see_undo(self):
        """What v1 says to undoing each group whose undoing it hadn't finished."""
        out = []
        for u in self.d.get("undo", []):
            r = self.ask({"type": "ledger_undo", "change_id": u["change"]})
            out.append("restoring" if isinstance(r, dict) and r["undone"] == len(u["touched"]) else "blocked" if "manual recovery required" in str(r) else r)  # it goes on, or it can't
        return out

    def see_ledger(self):
        r = self.ask({"type": "ledger_list"})
        return "refused: " + str(r.get("reason", "")) if r["rejected"] else sorted(e["id"] for e in r["entries"] if not e["id"].startswith("mod:"))

    def see_ledger_check(self):
        r = self.ask({"type": "ledger_check"})
        return r["out_of_band"]

    def see_adoptions(self):
        return sorted(a["id"] for a in self.ask({"type": "adoption_list"})["adoptions"])

    def see_pending(self):
        r = self.ask({"type": "proposal_list"})
        return [p["id"] for p in r["proposals"]] if isinstance(r, dict) else r

    def see_rejected(self):
        r = self.ask({"type": "rejection_list"})
        return [p["id"] for p in r["entries"]] if isinstance(r, dict) else r

    def see_mods(self):
        return {m["id"]: {"hold": m["hold"], "archived": m["archived"], "approved": m["status"] != "pending_approval", "error": m["last_error"] != ""} for m in self.ask({"type": "mod_list"})["mods"]}

    def see_services(self):
        return {s["id"]: {"stopped_by_user": s["stopped_by_user"], "restarts": s["restarts"], "changed": s["changed"], "runs": s["status"] != "stopped"} for s in self.ask({"type": "service_list"})["services"]}

    def see_machines(self):
        return {str(m["no"]): {k: m[k] for k in ("name", "target", "os", "arch")} for m in self.driver.user.state["machines"]["machines"]}

    def see_docks(self):
        r = self.ask({"type": "dry_dock_list"})
        return {x["id"]: {"name": x["name"], "recipe": x["recipe_id"], "resources": [{"source": y["source_path"], **{k: y[k] for k in ("alias", "method", "branch", "made_branch")}} for y in x["resources"]]}
                for x in self.driver.user.state["dry_docks"]["dry_docks"]} if isinstance(r, dict) else r

    def see_recipes(self):
        return {x["id"]: {"name": x["name"], "tools": x["tool_overrides"], "resources": [{"source": y["source_path"], **{k: y[k] for k in ("alias", "method", "branch")}} for y in x["resources"]]}
                for x in self.driver.user.state["dry_docks"]["dock_recipes"]}

    def see_project_harnesses(self):
        cp = self.driver.user.state["control_plane"]
        if cp["project_harnesses_invalid"]:
            return "invalid"
        return sum(any(p[k] == "project" for k in p if k.endswith("_source")) for h in cp["harnesses"] for p in h["projects"])

    def see_templates(self):
        cp = self.driver.user.state["control_plane"]
        return cp["templates_error"] or [t["id"] for t in cp["templates"]]

    def see_template_links(self):
        return len(self.driver.user.state["control_plane"]["links"])

    def see_tool_choices(self):
        out = []
        for ws, tool, *_ in self.d["tools"]:
            r = self.ask({"type": "catalog_list", "project_id": self.project[ws]})
            if not isinstance(r, dict):
                return r
            out += [t["resolution"]["workspace"] for t in r["tools"] if t["resolution"]["id"] == tool]
        return out

    def see_overlays(self):
        r = self.ask({"type": "harness_overlay_list"})
        return [o["overlay_id"] for o in r["overlays"]] if isinstance(r, dict) else r

    def see_grants(self):
        r = self.ask({"type": "grant_list", "all": True})
        return len(r["grants"]) if isinstance(r, dict) else r

    def see_browsers(self):
        return len(self.ask({"type": "web_devices"})["devices"])


def nudge(driver, d):
    """One harmless change to each store, so that v1 writes it whole and what it kept can be read."""
    look = Look(driver, d)
    p = {cwd: look.project.get(cwd, 0) for cwd in (d["uni"], d["lantern"])}
    asks = {
        "machines.json": {"type": "machine_rename", "no": 1, "name": "Bell buoy"},
        "dry_docks.json": {"type": "dry_dock_create", "name": "Day shift", "resources": [{"alias": "harbor", "method": "copy", "source_path": d["harbor"]}]},
        "tool-catalog.json": {"type": "catalog_set_activation", "project_id": p[d["uni"]], "tool_id": "skill:release-notes", "mode": "off"},
        "setup-templates.json": {"type": "setup_template_save", "id": "writer", "name": "Writer two", "harness": "claude", "selections": ["skill:release-notes=on"]},
        "project-harnesses.json": {"type": "set_project_harness", "project_id": p[d["lantern"]], "harness": "pi", "field": "thinking", "value": "low"},
        "harness-overlays.json": {"type": "harness_overlay_set", "harness": "codex", "row_id": "codex", "min_version": "99.0.0", "why": "ours too"},
        "metrics/pending-proposals.json": {"type": "proposal_dismiss", "id": "prop_00000001", "remember": True, "reason": "no"},
        "metrics/skill-stats.json": {"type": "skill_record_use", "name": "release-notes", "version": 2, "trigger": "user", "harness": "pi", "cost_delta_usd": 0.5},
        "skill-asset-manifests.json": {"type": "skill_trust_assets", "name": "release-notes"},
        "mod-state.json": {"type": "mod_disable", "id": "word-count"},
        "ledger.json": {"type": "memory_write", "op": "add", "text": "The lamp needs a new wick.", "target": "recall", "kind": "fact"},
        "memory-timelines.db": {"type": "memory_note", "text": "One entry more"},
        "services.json": {"type": "service_save", "id": "u/lamp", "toml": whole.service_toml(d, d["services"][1]) + 'description = "Changed"\n'},
        "antigravity/accounts.json": {"type": "rename_antigravity_account", "account": "work", "label": "Work two"},
        "jobs/harbor-report/state.json": {"type": "job_set_enabled", "job": "harbor-report", "on": False},
        "jobs/off/state.json": {"type": "job_set_enabled", "job": "off", "on": True},
        "grants.json": {"type": "grant_revoke", "id": 1},
    }
    said = {}
    for name, c in asks.items():
        r = driver.act("user", {"command": c})
        if r.kind == "asks":
            r = driver.act("user", {"answer": "yes"})
        said[name] = r.kind if r.kind == "done" else f"{r.kind}: {r.text}"
    return said

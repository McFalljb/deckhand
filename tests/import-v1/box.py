"""Runs a script of ours beside a real v1 build, inside the parity runner's sandbox.

tests/parity owns the isolation and is used as it is: run.outer() copies the v1 programs, proves the
sandbox, works in a throwaway folder and checks from outside that nothing is left. What it runs here
is a scenario of three steps: stop the core it started, write our files, start our script. The
script (v1side.py) uses the runner's own v1.Driver on a folder of its own. The runner ends a script
after 60 s, so the work is cut into jobs.
"""
import json
import os
import sys

sys.dont_write_bytecode = True
HERE = os.path.dirname(os.path.realpath(__file__))
sys.path.insert(1, os.path.join(os.path.dirname(HERE), "parity"))

import run  # noqa: E402
from isolation import Refused  # noqa: E402, F401  (for our callers)

MARK = "@@result@@ "
GO = """import json, os, sys
kit = os.path.dirname(os.path.realpath(__file__))
for name, text in json.load(open(kit + "/files.json")).items():
    os.makedirs(os.path.dirname(f"{kit}/{name}"), exist_ok=True)
    with open(f"{kit}/{name}", "w") as f:
        f.write(text)
base = os.path.dirname(os.path.dirname(os.path.dirname(kit)))
sys.dont_write_bytecode = True
sys.path[:0] = [kit, base + "/runner"]
import v1side
print(%r + json.dumps(v1side.main(base, os.path.dirname(kit) + "/v", json.load(open(kit + "/job.json")))))
""" % MARK


def boxed(build, jobs, files, at_once=3, say=print):
    """v1side.main(base, world, job) for each of jobs {name: job}, `files` {name: text} beside it.
    {name: what it returned, or {"trouble": why}}."""
    def step(text):
        return text.replace("$", "$$")  # the runner fills in $names
    raws = [{"name": name, "quiet": True, "raw": {"title": name, "domain": "import-v1", "step": [
        {"core": "stop"},
        {"write": {"$world/kit/files.json": step(json.dumps(files)), "$world/kit/job.json": step(json.dumps(job)), "$world/kit/go.py": step(GO)}},
        {"run": [sys.executable, "-I", "$world/kit/go.py"], "exit": 0}]}} for name, job in jobs.items()]
    runs, _ = run.outer(build, raws, at_once, raw=True, say=say)
    out = {}
    for r in runs:
        told = next((line.split(MARK, 1)[1] for line in "\n".join(r["log"]).splitlines() if MARK in line), None)
        out[r["name"]] = json.loads(told) if told and r["ok"] else {"trouble": r["error"] or "\n".join(r["log"])[-3000:]}
    return out

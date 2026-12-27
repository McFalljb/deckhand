#!/usr/bin/env python3
"""Where the time of this run went, in its summary and in this job's log: five lines (the run, compiling, tests, the slowest tests,
what is over a limit), and then each job. Whoever is over a limit is warned of.

    job-times.py [FOLDER]   FOLDER: the run's artifacts `rust-junit-*`, each in a folder of its name
"""
import json
import os
import re
import subprocess
import sys
import xml.etree.ElementTree as xml
from datetime import datetime
from pathlib import Path

LIMIT, SLOW = 5.0, 5.0  # minutes of a run and of a job, seconds of a test (.config/nextest.toml says SLOW then, too)
COMPILES = re.compile(r"Build|The test binary|Run scripts/check-rust\.sh")
# whose step compiles and tests: the tests' time is the results' own
BOTH = {"rust (macos-15)": "rust-junit-macos-15", "rust (what mustn't compile)": "rust-junit-refused"}

run = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/runs/{os.environ['GITHUB_RUN_ID']}/attempts/{os.environ.get('GITHUB_RUN_ATTEMPT', '1')}/jobs?per_page=100"
said = subprocess.run(["gh", "api", "--paginate", "--jq", ".jobs[]", run], check=True, capture_output=True, text=True).stdout
jobs = [job for job in map(json.loads, said.splitlines()) if job["completed_at"] and job["conclusion"] != "skipped"]
at = lambda text: datetime.fromisoformat(text.replace("Z", "+00:00"))
begin = min(at(job["created_at"]) for job in jobs)
minutes = lambda a, b: (b - a).total_seconds() / 60

# the tests, as cargo-nextest wrote them down. (The other results have no times)
tested, slowest, count, failed = {}, {}, 0, 0
for file in sorted(Path(sys.argv[1]).glob("*/*junit.xml")) if sys.argv[1:] else ():
    root = xml.parse(file).getroot()
    if not root.get("time"):
        continue
    tested[file.parent.name] = float(root.get("time")) / 60
    count, failed = count + int(root.get("tests", 0)), failed + int(root.get("failures", 0)) + int(root.get("errors", 0))
    for test in root.iter("testcase"):
        name = f"{test.get('name')} ({test.get('classname')}{', macOS' if 'macos' in file.parent.name else ''})"
        slowest[name] = max(slowest.get(name, 0), float(test.get("time", 0)))
slow = sorted(slowest.items(), key=lambda it: -it[1])

compiled, rows, over = {}, [], []
for job in sorted(jobs, key=lambda job: at(job["completed_at"]), reverse=True):
    created, started, ended = (at(job[name]) for name in ("created_at", "started_at", "completed_at"))
    took = minutes(started, ended)
    rows.append(f"| {job['name']} | {minutes(created, started):.1f} | {took:.1f} | {minutes(begin, ended):.1f} |")
    if took > LIMIT:
        over.append(f"{job['name']} took {took:.1f} minutes")
    steps = [step for step in job["steps"] if COMPILES.match(step["name"]) and step["conclusion"] != "skipped" and step["completed_at"]]
    if steps:
        its = sum(minutes(at(step["started_at"]), at(step["completed_at"])) for step in steps)
        compiled[job["name"]] = max(0, its - tested.get(BOTH.get(job["name"]), 0))
whole = max(minutes(begin, at(job["completed_at"])) for job in jobs)
if whole > LIMIT:
    over.insert(0, f"the run took {whole:.1f} minutes")
for it in over:
    print(f"::warning::{it}: the limit is {LIMIT:.0f}")

most = lambda of: "{:.1f} min at most ({}), {:.1f} in all".format(max(of.values()), max(of, key=of.get), sum(of.values())) if of else "none"
footer = [
    f"run      {whole:.1f} min; the longest job {max((minutes(at(job['started_at']), at(job['completed_at'])), job['name']) for job in jobs)[1]}",
    f"compile  {most(compiled)}",
    f"tests    {most(tested)}; {count} tests, {failed} failed",
    f"slowest  {'; '.join(f'{seconds:.1f} s {name}' for name, seconds in slow[:5]) or 'none'}",
    f"over     {len(over)} times {LIMIT:.0f} min; {sum(seconds > SLOW for _, seconds in slow)} tests {SLOW:.0f} s",
]
table = ["| Job | waited | took | ended after |", "|---|---|---|---|", *rows]
print("\n".join([*table, *footer]))
with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
    summary.write("\n".join(["### Minutes", "```", *footer, "```", *table, ""]))

#!/usr/bin/env python3
"""How long each job of this run took, and what waited: in the run's summary. Whoever takes longer than five minutes is warned of."""
import json
import os
import subprocess
from datetime import datetime

LIMIT = 5.0
run = f"repos/{os.environ['GITHUB_REPOSITORY']}/actions/runs/{os.environ['GITHUB_RUN_ID']}/attempts/{os.environ.get('GITHUB_RUN_ATTEMPT', '1')}/jobs?per_page=100"
said = subprocess.run(["gh", "api", "--paginate", "--jq", ".jobs[]", run], check=True, capture_output=True, text=True).stdout
jobs = [job for job in map(json.loads, said.splitlines()) if job["completed_at"] and job["conclusion"] != "skipped"]
at = lambda text: datetime.fromisoformat(text.replace("Z", "+00:00"))
begin = min(at(job["created_at"]) for job in jobs)
minutes = lambda a, b: (b - a).total_seconds() / 60
lines = ["| Job | waited | took | ended after |", "|---|---|---|---|"]
for job in sorted(jobs, key=lambda job: at(job["completed_at"]), reverse=True):
    created, started, ended = (at(job[name]) for name in ("created_at", "started_at", "completed_at"))
    took = minutes(started, ended)
    lines.append(f"| {job['name']} | {minutes(created, started):.1f} | {took:.1f} | {minutes(begin, ended):.1f} |")
    if took > LIMIT:
        print(f"::warning::{job['name']} took {took:.1f} minutes: the limit is {LIMIT:.0f}")
whole = max(minutes(begin, at(job["completed_at"])) for job in jobs)
if whole > LIMIT:
    print(f"::warning::the run took {whole:.1f} minutes: the limit is {LIMIT:.0f}")
print("\n".join(lines))
with open(os.environ["GITHUB_STEP_SUMMARY"], "a") as summary:
    summary.write("\n".join(["### Minutes", *lines, ""]))

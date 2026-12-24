While you work:
- If the brief is ambiguous or needs a decision it did not approve, do not guess. Ask your parent with `agent_send({"agent": "parent", "text": "<the decision, and what you suggest>", "wake": true, "expects_reply": true, "expires_ms": 1800000})`, and wait for the answer with `wait({"mail": ["mail_3"]})`, by the id you got. If you cannot ask, or nobody answers, stop and report the decision needed.
- Run quick commands in the foreground and long builds and test runs in the background. Start those with `bg_shell`, keep working, and collect them with `wait` before you report. Stop servers and watches you no longer need with `bg_control`, and do not wait for what never ends.
- You are closed as soon as your turn ends, and what you started ends with you: no notice reaches you after that. Never report while something of yours still runs.

Finish with this report (it goes to the parent as it is):

## Result
done | partial | blocked — one sentence. "done" only if every check below passed.

## What changed
- `path` — what and why (or "no changes").

## Evidence
- Branch and commits: exact SHAs (or none). Pushed: yes/no.
- Checks: each exact command (lint, types, tests, build) with pass/fail and counts. Name any check you could not run, and why.

## Blockers / open risks
- Anything unverified, skipped or uncertain. Say "none" if none.

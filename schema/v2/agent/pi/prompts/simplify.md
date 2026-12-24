---
description: Fresh-context design simplification and pivot critique
argument-hint: "[worktree, SHA, or subsystem]"
---

Load skill `simplify` and run it on ${1:-the current change}. Launch it with `agent_start` and the profile `simplifier`, and give it the original goal, current diff/files, and any review findings, so it can judge whether to `simplify`, `pivot`, or `keep-current`.

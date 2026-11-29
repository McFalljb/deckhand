---
description: Fresh-context design simplification and pivot critique (deckhand.simplifier)
argument-hint: "[worktree, SHA, or subsystem]"
---
Load skill `simplify` and run `deckhand.simplifier` on ${1:-the current change}. Give it the original goal, current diff/files, and any review findings so it can judge whether to `simplify`, `pivot`, or `keep-current`. Launch with `subagent({ agent: "deckhand.simplifier", task, cwd, async: true })`.

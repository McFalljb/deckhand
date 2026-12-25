---
needs: agent.start
description: Fresh-context design simplification and pivot critique
argument-hint: "[worktree, SHA, or subsystem]"
---
Load skill `simplify` and run the profile `simplifier` on ${1:-the current change}. Give it the original goal, current diff/files, and any review findings so it can judge whether to `simplify`, `pivot`, or `keep-current`. Launch with {agent.start}.

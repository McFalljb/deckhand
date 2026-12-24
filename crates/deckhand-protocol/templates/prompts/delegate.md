---
needs: agent.start
description: Plan and launch parallel background workers for a task
argument-hint: "<task>"
---
Load skill `delegate` and follow it for this task: $@

First list the independent pieces you would hand to workers (one line each, with worktree and branch). Create the worktrees, then launch each with {agent.start} and the profile `worker`, in the same turn. Tell me in one or two lines what is running, with the agent ids.

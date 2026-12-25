---
needs: agent.start
description: Adversarial second-model review of the current change before merge
argument-hint: "[worktree or SHA] [reviewer provider/model]"
---
Load skill `adversarial-review` and run it on ${1:-the change we just finished}. Reviewer model: ${2:-pick one from a different provider than the author's and tell me which}. Launch with {agent.start}, the profile `reviewer` and that model. Verify every finding before reporting it, and escalate automatically to the profile `simplifier` if round 2 still surfaces multiple or structural issues.

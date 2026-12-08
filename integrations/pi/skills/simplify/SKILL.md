---
name: simplify
description: Run a fresh-context, read-only design & simplification critic (deckhand.simplifier) to step back from an implementation and propose a simpler design or pivot that achieves the original goal. Use ad-hoc on complex diffs/subsystems, or automatically when round 2 review still surfaces multiple or structural issues. Main session only.
---

# Design simplification & pivot check (deckhand.simplifier)

Invoke `deckhand.simplifier` either:
- **Ad-hoc:** when an implementation, diff, or subsystem feels tangled, over-abstracted, or brittle.
- **Automatically:** during adversarial review when round 2 still has multiple confirmed P0/P1 findings or structural/recurring issues (instead of launching a third patch round).

## 1. Make the tool available
If only `subagents_enable` is listed (not `subagent`), call `subagents_enable({})` once.

## 2. Brief
```markdown
# Simplification review: <short change or subsystem name>

## Original goal
What the user originally asked for and the non-negotiable requirements/invariants.

## Current state
Worktree path: <wt>
Diff / files: `git diff <BASE>..<HEAD>` (or list of files for an existing subsystem).

## Why we are stepping back
<Either: "Ad-hoc complexity check — <concern>" or the round 1 & round 2 review findings and why patches are not cleanly converging.>

## Rules
Read-only. Challenge the design itself against the original goal. Never weaken correctness,
security, or data integrity just to cut lines — return `VERDICT: keep-current` if the
complexity is genuinely essential.

## Output
Your agent prompt's format: Root cause of complexity, Proposed simplification / pivot,
Tradeoffs & invariants preserved, Bounded implementation sketch, Verdict.
```

## 3. Launch
```ts
subagent({ agent: "deckhand.simplifier", task: "<brief>", cwd: "<wt>", model: "<provider/id:high>", async: true })
```
Prefer a strong reasoning model (ideally different from the original author) with fresh context. You can also configure `deckhand.simplifier`'s default `model`, `thinking`, `fallbackModels`, or `crossProvider: true` in `<main folder>/instructions/agents/simplifier.md` (YAML frontmatter, editable in **Atlas → Instructions & Skills → Subagent Profiles**).

## 4. Act on the verdict
- Verify the simplifier's claims against the code and the original goal.
- If `simplify` or `pivot` is compelling, present the proposal and tradeoffs to the user (or execute within approved scope via the worker if it's a pure internal simplification).
- If `keep-current`, report why the complexity is essential and resolve only the remaining material findings with the user.

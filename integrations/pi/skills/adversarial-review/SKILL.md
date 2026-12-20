---
name: adversarial-review
description: Get a fresh-context, read-only adversarial review (deckhand.reviewer) of a non-trivial change from a different model/provider before merge, capped at 2 rounds, with automatic escalation to deckhand.simplifier when round 2 still surfaces multiple or structural issues. Main session only.
---

# Adversarial review by a second model

## 1. Choose the depth by risk (heuristic)
Treat risk tiering as a judgment heuristic rather than a rigid reviewer-count formula:
- Routine, reversible docs or config cleanup: targeted checks plus your own inspection. No reviewer needed.
- Non-trivial behavior change: typically **one** `deckhand.reviewer` on a different model from the author's.
- Consequential (security, concurrency, data integrity, auth, payments, migrations, cross-component contracts) or user asks for parallel review: consider **two** independent reviewers launched together with distinct risk angles (at least one on a different provider), neither seeing the other's findings.
- Several small PRs on one feature: one review of the combined change, not one per PR.
- Before any review: **targeted checks for the changed files** (matching lint, type, and unit test filter — not full CI) pass. The reviewer looks for what tests miss.

## 2. Pin the target
```bash
git -C <wt> fetch origin
git -C <wt> merge-base origin/main HEAD    # BASE
git -C <wt> rev-parse HEAD                 # HEAD: the review covers this commit only
```

## 3. Pick the reviewer model
A different model from the author's, ideally a different provider. `deckhand.reviewer` defaults to `crossProvider: true`, automatically preferring a different subscription provider (`claude-bridge/*`, `antigravity/*`, `openai-codex/*`) from the parent when no explicit model is set (never silently selecting a direct paid API key). Narrow-lens fast/low-cost reviewers (e.g., `opencode-go/*`, Gemini Helium) are also an option alongside cross-provider frontier reviewers when a focused lens fits — choose by depth vs breadth without forcing them. List options with `subagent({ action: "models" })` or `pi --list-models`. Pass `model: "provider/id:high"` to override for one run, or pin `model`, `thinking`, `fallbackModels`, and `crossProvider` in `<main folder>/instructions/agents/reviewer.md` (YAML frontmatter, editable in **Atlas → Instructions & Skills → Subagent Profiles**).
If no other provider is configured, say so instead of quietly using the author's model.

## 4. Brief
```markdown
# Adversarial review of <short change name> at <HEAD>

## Goal of the change
<one paragraph: the requirement it serves>

## Scope
`git diff <BASE>..<HEAD>` in this worktree, plus these related files: <paths>.
Angle: <e.g. correctness and edge cases | concurrency and data integrity | security>.
Attack these first: <the 3-5 riskiest things about this change>. Don't audit untouched code.

## Validation evidence so far
<tests the worker ran, with pass/fail; CI state if any>

## Rules
Read-only. Targeted tests or tiny scratch repros only (never full repo test suites): <exact narrow command | not allowed>.

## Output
Your agent prompt's format: findings most severe first with file:line, failure scenario,
severity, confidence; then the reviewed SHA and VERDICT.
```

## 5. Run it
```ts
subagent({ agent: "deckhand.reviewer", task: "<brief>", cwd: "<wt>", model: "<provider/id:high>", async: true })
```
For two reviewers, launch both in the same turn, each with its own angle and model. Keep working; completions arrive asynchronously.

## 6. Verify every finding
Read the code yourself and mark each finding **confirmed**, **plausible** (needs a test to settle), or **rejected** (with the reason). Never relay or act on an unverified claim. Report to the user: reviewed SHA, reviewer model(s), verdicts, confirmed findings, and rejected findings with reasons.

## 7. Fix, re-review (cap: 2 rounds), and automatic simplification
- Send accepted fixes to the **original** worker (with a failing test first for each accepted behavioral bug):
  `subagent({ action: "resume", id: "<worker run id>", message: "<accepted findings and fix>" })`.
- Round 2 covers only the fix diff and still-open findings (fresh `deckhand.reviewer` or `resume` with the new HEAD and round-1 resolutions).
- **Automatic Simplifier trigger:** If round 2 still surfaces **multiple confirmed P0/P1 issues** or **structural/recurring issues** (or earlier if fixes are layering patches onto patches instead of converging), **do not start a round 3 patch cycle**. Instead, load skill `simplify` and run `deckhand.simplifier` against the original goal, full diff, and review history. Present its simplification/pivot proposal (or `keep-current` verdict) alongside the open findings to the user before writing more patches.
- Otherwise stop after round 2, list leftover P2 polish, wait for CI to go green, and ask the user before merging.

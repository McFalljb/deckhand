---
name: delegate
description: Split work into self-contained tasks and run them as parallel background pi-subagents children (deckhand.worker, deckhand.researcher, deckhand.simplifier, or custom Deckhand subagent profiles), each with a complete brief and its own git worktree for edits, then collect, verify and relay their reports. Available with standing authorization; the main session decides whether to work solo or orchestrate for multi-step implementation, external research, multi-source investigations, and long runs. Not for single-fact lookups or quick checks. Main session only.
---

# Delegate to background subagents (pi-subagents)

You are the parent session. Children start fresh: they never see this conversation, only the
task text you give them.

## 0. Make the tool available
If only `subagents_enable` is listed (not `subagent`), call `subagents_enable({})` once; the
`subagent` tool is available on the next request. Delegation within the user's approved scope
is authorized by AGENTS.md.

## 1. Pick the right agent
- `deckhand.worker` — self-contained implementation, multi-file repo investigations, read-only system/log diagnosis, long runs (builds, tests, backfills).
- `deckhand.researcher` — deep external research across web, official docs, RFCs, papers, conference talks, benchmarks, and postmortems (see skill `research`).
- `deckhand.reviewer` — fresh-context, read-only adversarial code/design review (see skill `adversarial-review`).
- `deckhand.simplifier` — fresh-context, read-only design & simplification critic, ad-hoc or when review rounds keep surfacing issues (see skill `simplify`).
- Custom Deckhand profiles (`<main folder>/instructions/agents/<slug>.md` or trusted `<project>/.deckhand/agents/<slug>.md`, managed in **Atlas → Instructions & Skills → Subagent Profiles**) — registered dynamically alongside the built-in roles; YAML frontmatter configures `mode`, `model`, `thinking`, `fallbackModels`, `crossProvider`, `tools`/`excludeTools`, `skills`, and `mcpServers` without writer/read-only lockouts.
- Keep in the parent: decisions, synthesis, talking to the user, single-fact lookups, and small low-risk edits.
- One writer per checkout. Two tasks that edit the same files are one task, or run one after the other.

## 2. Isolate each code-changing task
Create the worktree yourself (skill `worktree-discipline`), so the branch lives on for the PR and CI gate:
```bash
git -C <repo> fetch origin
git -C <repo> worktree add -b <type>/<slug> <parent>/<repo>-worktrees/<slug> origin/main
```
Pass it as `cwd`. Read-only investigations, research, reviews, and simplifications may run in the repo or target worktree directly.

## 3. Write a complete brief
Fill every section; "none" is a valid answer, a missing section is not. Workers already get their
standard rules, `bash_bg`/`bg_wait` lifecycle (long builds in the background, collected before the
report), `contact_supervisor`, and report format from their
agent prompt — don't repeat that boilerplate in the brief.
```markdown
# <one-line goal>

## Goal and success criteria
What "done" means, checkably (tests that pass, behavior observed, a question answered).

## Context
Known facts, file paths, relevant commits, prior findings, data locations, related docs.

## Binding constraints
- Workspace & git: <worktree path> on branch <branch>; commit locally (or: "push to origin <branch> allowed").
- Extra allowed actions (ssh/prod/external): none (or exact allowed action).
- Checks: exact narrow test filter for the changed files/symbols (<single test file, test name/filter, or package>); do NOT run full repo, integration, or scene suites (leave full suites to CI / merge gate). On review-fix rounds, re-run only tests covering the fix.
- Extra constraints: <env vars, toolchains, scope limits, or "none">.

## Deliverable
Default agent report, plus <any extra artifact/file path, or "none">.
```

## 4. Launch
One call per task, all in the same turn for parallel work:
```ts
subagent({ agent: "deckhand.worker", task: "<brief>", cwd: "<worktree>", async: true })
```
- `model: "provider/id:thinking"` overrides the agent's model and thinking for one run.
- **Model tiering:** frontier models remain the default for real implementation workers on complex codebases, orchestration, architecture, subtle bugs, and deep research/reviews. Fast/low-cost models (e.g., DeepSeek V4.1 Flash `:max`, Gemini Helium) are optional when breadth, speed, or volume fits (wide audits, narrow-lens review fan-outs, purely mechanical sweeps backed by tests, best-of-N loops) — never force flash models where frontier is better, including deep research.
- Tell the user in one line per worker what is running (worktree, branch, run id). Then keep working or end your turn. Each completion arrives as a background notification; do not poll or sleep.

## 5. While they run
- Check: `subagent({ action: "status", id })`, or `options: { view: "transcript", lines: 80 }`.
- Redirect a running worker: `subagent({ action: "steer", id, message })`.
- Answer supervisor questions with `subagent_supervisor({ action: "reply", replyTo, message })` (ask the user about material choices).
- Stop: `subagent({ action: "stop", id })`.
- The user can also inspect live structured **Subagent cards** in Deckhand's right sidebar (click to peek/open transcript, inline **Steer…** / **Reply to supervisor…** / **Resume…**, **Re-run**, **Open Changes / Diff**, **Interrupt** / **Stop**, and collapsible workflow/nested trees).

## 6. Collect and verify
- Check every worker's claims yourself: `git -C <wt> log --oneline origin/main..`, `git -C <wt> diff --stat origin/main..`. A report without exact check commands and results is not done: send it back with `resume`.
- Relay briefly to the user: what changed, commits, test evidence, and open risks.
- Follow-ups, accepted review fixes, and CI fixes go to the **same** worker:
  `subagent({ action: "resume", id: "<worker run id>", message: "<follow-up brief>" })`.
- If a launch or child setup fails, report the exact error and worktree state. Do not quietly fall back.

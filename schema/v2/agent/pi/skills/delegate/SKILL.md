---
name: delegate
description: Split work into self-contained tasks and run them as agents in the background, side by side (the profiles worker, researcher and simplifier, or the user's own), each with a complete brief and, if it edits, a git worktree of its own, then collect, verify and relay their reports. Available with standing authorization; the main session decides whether to work solo or orchestrate for multi-step implementation, external research, multi-source investigations, and long runs. Not for single-fact lookups or quick checks. Main session only.
---

# Delegate to agents in the background

You are the parent session. Children start fresh: they never see this conversation, only the prompt you give them.

## 1. Pick the right profile
Delegation within the user's approved scope is authorized by AGENTS.md.
- `worker` — self-contained implementation, multi-file repo investigations, read-only system/log diagnosis, long runs (builds, tests, backfills).
- `researcher` — deep external research across web, official docs, RFCs, papers, conference talks, benchmarks, and postmortems (see skill `research`).
- `reviewer` — fresh-context, read-only adversarial code/design review (see skill `adversarial-review`).
- `simplifier` — fresh-context, read-only design and simplification critic, ad-hoc or when review rounds keep surfacing issues (see skill `simplify`).
- The user's own profiles, from `<main folder>/instructions/agents/<slug>.md` or a trusted `<project>/.deckhand/agents/<slug>.md`: `deckhand agent profile list` lists all there are. The head of each file sets `mode`, `model`, `thinking`, `fallbackModels`, `crossProvider`, `tools`/`excludeTools`, `skills`, and `mcpServers`.
- Keep in the parent: decisions, synthesis, talking to the user, single-fact lookups, and small low-risk edits.
- One writer per checkout. Two tasks that edit the same files are one task, or run one after the other.

## 2. Isolate each code-changing task
Create the worktree yourself (skill `worktree-discipline`), so the branch lives on for the PR and CI gate:
```bash
git -C <repo> fetch origin
git -C <repo> worktree add -b <type>/<slug> <parent>/<repo>-worktrees/<slug> origin/main
```
Pass it as the `folder`. Read-only investigations, research, reviews, and simplifications may run in the repo or target worktree directly.

## 3. Write a complete brief
Fill every section; "none" is a valid answer, a missing section is not. Workers already get their standard rules, how to run and collect long builds, how to ask you, and the report format from their profile — don't repeat that in the brief.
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
The profile's report, plus <any extra artifact/file path, or "none">.
```

## 4. Launch
One call per task, all in the same turn for parallel work:
```
agent_start({"harness": "pi", "profile": "worker", "prompt": "<brief>", "folder": "<worktree>", "key": "<slug>"})
```
- `"model": "<provider/id>"` and `"thinking": "high"` override the profile's for one run.
- **Model tiering:** frontier models remain the default for real implementation workers on complex codebases, orchestration, architecture, subtle bugs, and deep research/reviews. Fast/low-cost models (e.g., DeepSeek V4.1 Flash at `max`, Gemini Helium) are optional when breadth, speed, or volume fits (wide audits, narrow-lens review fan-outs, purely mechanical sweeps backed by tests, best-of-N loops) — never force flash models where frontier is better, including deep research.
- Tell the user in one line per worker what is running (worktree, branch, the agent's id). Then keep working or end your turn. You are told when each one is done; do not poll or sleep.

## 5. While they run
- Check, with the last entries of its conversation: `agent_status({"agent": "agt_5", "tail": 20})`.
- Redirect a running worker: `agent_send({"agent": "agt_5", "text": "<what changes>", "wake": true})`.
- Answer its question: `agent_reply({"mail": "mail_3", "text": "<answer>"})` (ask the user about material choices).
- Stop it: `agent_stop({"agent": "agt_5"})`.
- The user sees each child in Deckhand's right sidebar, and can open, steer, answer, resume and stop it there.

## 6. Collect and verify
- `agent_status({"agent": "agt_5"})` has the whole report. Check every claim yourself: `git -C <wt> log --oneline origin/main..`, `git -C <wt> diff --stat origin/main..`. A report without exact check commands and results is not done: send it back.
- Relay briefly to the user: what changed, commits, test evidence, and open risks.
- Follow-ups, accepted review fixes, and CI fixes go to the **same** worker. Once it has ended: `deckhand agent resume agt_5 '<follow-up brief>'`. For a long brief put `-` in its place and give the text on standard input.
- If a launch or child setup fails, report the exact error and worktree state. Do not quietly fall back.

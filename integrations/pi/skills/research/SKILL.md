---
name: research
description: Run a read-only external research subagent (deckhand.researcher) across the web, official docs, RFCs, academic papers, conference talks, and benchmarks, grounded in repo constraints with cited primary sources and tradeoffs. Main session only.
---

# External research (deckhand.researcher)

Use `deckhand.researcher` whenever a question requires surveying external primary sources (official docs, specs/RFCs, papers, conference talks/transcripts, release notes, benchmarks, or engineering postmortems) rather than a quick single-fact lookup.

## 1. Make the tool available
If only `subagents_enable` is listed (not `subagent`), call `subagents_enable({})` once.

## 2. Brief
```markdown
# Research: <short question>

## Question & decision this informs
What exact decision we are trying to make and what a useful answer must settle.

## Local context & constraints
Repo stack, versions, OS/runtime constraints, relevant local file paths to inspect (if any).

## Sources & angles to prioritize
Official docs / specs / papers / conference talks / benchmarks / prior art to check.

## Rules
Read-only. Primary sources first; include exact URLs, dates, versions, and caveats.
Never include secrets, PII, or private repo code in search queries.

## Output
Your agent prompt's format: Bottom line, Findings & tradeoffs, Sources, Gaps / unverified.
```

## 3. Launch
```ts
subagent({ agent: "deckhand.researcher", task: "<brief>", cwd: "<repo>", async: true })
```
Run in parallel with siblings when a question spans distinct domains, assigning each sibling a distinct non-overlapping angle. Pick frontier vs fast/low-cost models based on depth vs breadth (frontier remains the default for deep research; never force flash models for deep research). Keep working; the report arrives asynchronously.

## 4. Synthesize
Verify key claims and version compatibility against the local codebase before recommending a path to the user.

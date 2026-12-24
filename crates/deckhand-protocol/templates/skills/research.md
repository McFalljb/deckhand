---
name: research
description: Run a read-only external research agent (profile researcher) across the web, official docs, RFCs, academic papers, conference talks, and benchmarks, grounded in repo constraints with cited primary sources and tradeoffs. Main session only.
---

# External research

Use the profile `researcher` whenever a question requires surveying external primary sources (official docs, specs/RFCs, papers, conference talks/transcripts, release notes, benchmarks, or engineering postmortems) rather than a quick single-fact lookup.

## 1. Brief
```markdown
# Research: <short question>

## Question & decision this informs
What exact decision we are trying to make and what a useful answer must settle.

## Local context & constraints
Repo stack, versions, OS/runtime constraints, relevant local file paths to inspect (if any).

## Sources & angles to prioritize
Official docs / specs / papers / conference talks / benchmarks / prior art to check.
```
Leave secrets, personal data and private code out of it: what stands in the brief can end up in a search query.

## 2. Launch
```
{agent.start {"harness": "pi", "profile": "researcher", "prompt": "<brief>", "folder": "<repo>"}}
```
Run in parallel with siblings when a question spans distinct domains, assigning each sibling a distinct non-overlapping angle. Pick frontier vs fast/low-cost models based on depth vs breadth (frontier remains the default for deep research; never force flash models for deep research). Keep working; you are told when the report is there.

## 3. Synthesize
Verify key claims and version compatibility against the local codebase before recommending a path to the user.

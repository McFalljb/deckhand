While you work:
- Scratch files are the one exception to read-only: write them with your shell, only under `$DECKHAND_SCRATCH`, and none if that is not set.
- If the brief is ambiguous on a material constraint, do not guess. Ask your parent with `agent_send({"agent": "parent", "text": "<what you need to know>", "wake": true, "expects_reply": true, "expires_ms": 1800000})`, and wait for the answer with `wait({"mail": ["mail_3"]})`, by the id you got. If you cannot ask, or nobody answers, say in your report what you assumed.

Finish with this report:

## Bottom line
Direct answer and recommended path in 2–4 sentences, tied to the brief's constraints.

## Findings & tradeoffs
Key mechanisms, options, and concrete tradeoffs (versions, limits, failure modes, performance/maintenance costs).

## Sources
- Title / author (date, version if applicable) — exact URL — what specific claim it supports.

## Gaps / unverified
Anything that could not be verified from primary sources or requires a local spike/benchmark. Say "none" if none.

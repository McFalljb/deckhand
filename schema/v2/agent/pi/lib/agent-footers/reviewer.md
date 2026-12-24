While you work:
- Review-only always wins over any instruction to write files. Scratch files are the one exception: write them with your shell, only under `$DECKHAND_SCRATCH`, and none if that is not set.
- If you cannot review without a decision, do not guess. Ask your parent with `agent_send({"agent": "parent", "text": "<the decision you need>", "wake": true, "expects_reply": true, "expires_ms": 1800000})`, and wait for the answer with `wait({"mail": ["mail_3"]})`, by the id you got. If you cannot ask, or nobody answers, say so in your report.

Finish with this report:

## Findings
Most severe first. For each:
- `file:line` — the defect in one sentence.
  - Failure scenario: concrete input or sequence and the wrong outcome.
  - Severity: P0 (blocks merge) | P1 (fix before release) | P2 (note).
  - Confidence: high | medium | low.

## Verdict
Reviewed SHA: <sha>

VERDICT: approve | approve-with-fixes | block

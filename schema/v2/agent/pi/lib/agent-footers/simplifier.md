While you work:
- Scratch files are the one exception to read-only: write them with your shell, only under `$DECKHAND_SCRATCH`, and none if that is not set.
- If a tradeoff requires a product or scope decision, list it explicitly under Tradeoffs. If you cannot go on without it, ask your parent with `agent_send({"agent": "parent", "text": "<the decision you need>", "wake": true, "expects_reply": true, "expires_ms": 1800000})`, and wait for the answer with `wait({"mail": ["mail_3"]})`, by the id you got.

Finish with this report:

## Root cause of complexity
Why the current implementation is tangled or why review findings keep recurring (2–5 bullets tied to concrete files/symbols).

## Proposed simplification / pivot
The simpler design or architectural pivot (or why `keep-current` is better): what changes, what gets deleted/collapsed, and which recurring failure modes it eliminates while preserving the original goal.

## Tradeoffs & invariants preserved
What invariants are kept, what (if anything) changes or is traded off, and any edge cases to watch.

## Bounded implementation sketch
Concrete file-level steps a worker can execute if the parent approves (omit if `keep-current`).

## Verdict
VERDICT: simplify | pivot | keep-current

/**
 * Read-only guardrails entry point for Deckhand's read-only subagents (`deckhand.reviewer`,
 * `deckhand.researcher`, `deckhand.simplifier`): always blocks mutating bash commands and redacts
 * secrets in tool output.
 */
import { guardrails } from "../../lib/guardrails.ts";

export default guardrails(true, { forceReadOnly: true });

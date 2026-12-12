/**
 * Read-only guardrails entry point for Deckhand's read-only subagents (`deckhand.reviewer`,
 * `deckhand.researcher`, `deckhand.simplifier`) and research jobs (a job's `access: research`,
 * which also sets PI_KIT_RESEARCH=1: lib/research.ts): always blocks mutating bash commands and
 * redacts secrets in tool output.
 */
import { guardrails } from "../../lib/guardrails.ts";

export default guardrails(true, { forceReadOnly: true, research: process.env.PI_KIT_RESEARCH === "1" });

/**
 * Deckhand's optional notes reminder (Settings → pi extensions; off by default). When the
 * context passes PI_KIT_NOTES_REMIND_PERCENT (default 75; 0 turns it
 * off) of the window, one note asks the session to rewrite its session note's status block before
 * pi compacts. Re-arms after each compaction. Not in pi-subagents children.
 *
 * - No paths of its own: the note names the notes folder only when PI_KIT_NOTES_DIR is set (Deckhand
 *   sets it to the main folder: folders.odin), and the session decides whether it keeps a note at
 *   all (the user's AGENTS.md).
 * - Timing: due on a turn that ran tools (the run goes on) and passed the threshold; sent at the
 *   next turn_start or agent_end, never starting a turn (a final answer is never followed by an
 *   extra turn).
 * - Stays quiet for good next to an extension that claims NOTES_CAP (lib/claims.ts).
 */
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { CAPS_CLAIM, CAPS_QUERY, NOTES_CAP, parseClaim } from "../../lib/claims.ts";
import { isSubagentChild } from "../../lib/subagent-child.ts";

export const NOTES_TYPE = "deckhand-notes";

/** The reminder's text: the notes folder only when PI_KIT_NOTES_DIR names one. */
export function reminderText(percent: number, notesDir: string | undefined): string {
	const where = notesDir ? ` (in ${notesDir})` : "";
	return `Context is ${percent.toFixed(1)}% full and will be compacted soon. If this session keeps a session note${where}, rewrite its status block now: goal, in flight (ids, output paths), waiting on the user, next step. Then carry on.`;
}

export default function notes(pi: ExtensionAPI) {
	const raw = process.env.PI_KIT_NOTES_REMIND_PERCENT;
	const PERCENT = raw ? Number(raw) : 75;
	if (isSubagentChild() || !(PERCENT > 0)) return;
	let reminded = false; // since the last compaction
	let due: number | undefined; // the context percent of a reminder not sent yet
	let other = false; // another notes reminder is loaded: this one stays quiet

	pi.events.on(CAPS_CLAIM, (c) => {
		if (parseClaim(c)?.capability === NOTES_CAP) other = true;
	});
	pi.on("session_start", () => {
		pi.events.emit(CAPS_QUERY, { from: "deckhand", capabilities: [NOTES_CAP] });
	});
	pi.on("session_compact", () => {
		reminded = false;
		due = undefined;
	});
	pi.on("turn_end", (event, ctx) => {
		if (other || reminded || !event.toolResults.length) return;
		const percent = ctx.getContextUsage()?.percent;
		if (percent == null || percent < PERCENT) return;
		reminded = true;
		due = percent;
	});
	const send = () => {
		if (due === undefined) return;
		if (other) return void (due = undefined);
		const percent = due;
		due = undefined;
		// triggerTurn false: during a run, appended at the end of this turn; after it, at once
		pi.sendMessage({ customType: NOTES_TYPE, display: true, content: reminderText(percent, process.env.PI_KIT_NOTES_DIR || undefined), details: undefined }, { triggerTurn: false });
	};
	pi.on("turn_start", send);
	pi.on("agent_end", send);
}

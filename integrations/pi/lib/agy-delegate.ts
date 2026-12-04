// The `antigravity` tool (extensions/antigravity): any pi model hands a self-contained task to a
// fresh agy session and gets agy's final answer back. The session is the same as a tab's
// (lib/agy.ts): the account's profile and environment, Deckhand's identity, no fs or terminal
// capability, agy's requests answered by the same approvals as a tab's (lib/agy-approvals.ts: the
// calling tab's UI, folder, read-only flag and the account's mode; no UI, as in print mode or a
// subagent, means what would be asked is refused), agy's `default` mode set and confirmed before
// the prompt goes out (fail closed), abort sends session/cancel. One session per call, closed at
// the end: nothing is resumed or kept.
import { type ApprovalContext, decide, noDelegationSession } from "./agy-approvals.ts";
import { createDenyListFile, deniedAgyBuiltins, type DenyListFile, NO_DELEGATE_DENY_WRITE_ERROR } from "./agy-mcp.ts";
import { type AgySession, ModeUnconfirmed } from "./agy.ts";

export const DELEGATE_TOOL = "antigravity";
export const DELEGATE_DESCRIPTION =
	"Hand a self-contained task to Google Antigravity (the user's own agy CLI, on one of their signed-in accounts) and get its final answer. It runs in a fresh Antigravity session in this tab's folder, with no memory of this conversation: put everything it needs in `task`. Antigravity uses its own tools (reading and editing files, running commands) under the same approvals as this tab: the user's guardrails rules, read-only sessions, protected credential files; what would need the user's confirmation is refused when there is no UI. Use it for a second opinion or a separate piece of work, not for edits you can make yourself.";
const CANCEL_WAIT_MS = 10_000;
const PROGRESS_MAX = 4000;

const clip1 = (s: unknown, n = 80) => {
	const t = String(s ?? "").replace(/\s+/g, " ").trim();
	return t.length > n ? `${t.slice(0, n - 1)}…` : t;
};

export interface DelegateRun {
	/** Opens the session (AgySession.open with the account's launch), routing its updates and agy's requests (to answer) here. */
	open: (
		onUpdate: (params: any) => void,
		answer: (method: string, params: any) => Promise<any>,
		opts?: { denyListPath?: string },
	) => Promise<AgySession>;
	/** How agy's requests are judged (the calling tab's; lib/agy-approvals.ts). */
	approvals: () => Omit<ApprovalContext, "signal">;
	task: string;
	model?: string;
	signal?: AbortSignal;
	/** The progress so far (tool calls, plan, the answer's tail). */
	progress?: (text: string) => void;
	/** Optional atomic write override for tests of fail-closed deny-file creation. */
	writeDenyFile?: (tmp: string, dest: string, content: string) => void;
}

/** Runs the task; resolves with agy's final text (and what was refused). Throws on a failure or an abort. */
export async function delegate(o: DelegateRun): Promise<string> {
	if (o.signal?.aborted) throw new Error("Antigravity task cancelled");
	let text = "";
	const notes: string[] = [];
	const declined: string[] = [];
	let modeLeft = false;
	let agy: AgySession | undefined;
	const show = () => {
		const body = [...notes.slice(-12), text ? `\n${text}` : ""].join("\n").trim();
		o.progress?.(body.length > PROGRESS_MAX ? `…${body.slice(-PROGRESS_MAX)}` : body);
	};
	const onUpdate = (p: any) => {
		const u = p?.update;
		switch (u?.sessionUpdate) {
			case "agent_message_chunk":
				if (u.content?.type === "text") text += String(u.content.text ?? "");
				break;
			case "tool_call":
				notes.push(`→ ${clip1(u.title || u.kind || "a tool")}`);
				break;
			case "plan":
				if (Array.isArray(u.entries) && u.entries.length) notes.push(`Plan: ${u.entries.map((e: any) => clip1(e?.content, 40)).join("; ")}`);
				break;
			case "current_mode_update":
			case "config_option_update":
				if (agy?.currentMode && agy.currentMode !== "default") modeLeft = true;
				break;
			default:
				return;
		}
		show();
	};
	const answer = async (method: string, params: any) => {
		const d = await decide(method, params, { ...o.approvals(), signal: o.signal });
		if (!d.allowed) declined.push(d.note.replace(/^✗ /, ""));
		if (!d.quiet) {
			notes.push(d.note);
			show();
		}
		return d.answer;
	};
	let denyFile: DenyListFile | undefined;
	if (noDelegationSession() || o.approvals().readonly) {
		try {
			denyFile = createDenyListFile({ noDelegate: true, writeDenyFile: o.writeDenyFile });
		} catch {
			throw new Error(NO_DELEGATE_DENY_WRITE_ERROR);
		}
		if (!denyFile.update(deniedAgyBuiltins(() => false, { noDelegate: true })) && !denyFile.ready) {
			denyFile.cleanupSync();
			throw new Error(NO_DELEGATE_DENY_WRITE_ERROR);
		}
	}
	let cancelled = false;
	const onAbort = () => {
		cancelled = true;
		agy?.cancel();
		setTimeout(() => void agy?.close(), CANCEL_WAIT_MS).unref?.();
	};
	try {
		agy = await o.open(onUpdate, answer, denyFile ? { denyListPath: denyFile.path } : undefined);
		try {
			await agy.setMode("default");
		} catch (e) {
			if (e instanceof ModeUnconfirmed) throw new Error("Antigravity did not confirm its default mode, so the task was not sent");
			throw e;
		}
		if (o.model) await agy.selectModel(o.model);
		if (o.signal?.aborted) throw new Error("Antigravity task cancelled");
		o.signal?.addEventListener("abort", onAbort, { once: true });
		const r = await agy.prompt([{ type: "text", text: o.task }]);
		if (cancelled || r?.stopReason === "cancelled") throw new Error("Antigravity task cancelled");
		const tail: string[] = [];
		if (declined.length) tail.push(`Refused: ${declined.join("; ")}`);
		if (modeLeft) tail.push("Note: Antigravity left its default mode during the task");
		if (r?.stopReason && r.stopReason !== "end_turn") tail.push(`Antigravity stopped: ${r.stopReason}`);
		return [text.trim() || "(Antigravity gave no text)", ...tail].join("\n\n");
	} catch (e) {
		if (cancelled) throw new Error("Antigravity task cancelled");
		throw e;
	} finally {
		o.signal?.removeEventListener("abort", onAbort);
		await agy?.close();
		denyFile?.cleanupSync();
	}
}

// Text helpers the panels, the bridge and the shell share (unit-tested in test/unit.test.ts).
// Copied from pi-kit (extensions/shell/lines.ts clip/duration); redact is lib/guardrails.ts's, so
// the bundled integration needs nothing from pi-kit.

import { redact } from "./guardrails.ts";

export { redact };

export const MAX_LINE = 300; // characters kept per line
export const MATCH_CAP = 4096; // chars of a line that are matched and redacted (bounds their cost)

const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07/g;

/**
 * Strip terminal escapes and carriage-return redraws, redact secrets, then cap the length.
 * Redaction runs before the cut, so a cut never leaves a token too short to be recognised.
 */
export function clip(line: string): string {
	const plain = line.replace(ANSI, "");
	const shown = plain.slice(plain.lastIndexOf("\r") + 1);
	// Past MATCH_CAP, drop the token-like fragment the cut leaves, since it may be part of a secret.
	const head = shown.length > MATCH_CAP ? shown.slice(0, MATCH_CAP).replace(/[\w+/=.-]+$/, "") : shown;
	const safe = redact(head, true);
	const more = shown.length - head.length + Math.max(0, safe.length - MAX_LINE);
	return more > 0 ? `${safe.slice(0, MAX_LINE)}… [${more} more chars]` : safe;
}

export function duration(ms: number): string {
	const s = Math.round(ms / 1000);
	return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m${String(s % 60).padStart(2, "0")}s`;
}

const fitPlain = (s: string, max: number) => (s.length <= max ? s : max <= 1 ? "…" : `${s.slice(0, max - 1)}…`);

/**
 * Registers a one-line collapsed transcript renderer for a Deckhand custom message (`deckhand-shell`,
 * `deckhand-todos`); expanded, returns `undefined` so pi draws the full text as before. The agent's
 * copy is never shortened.
 */
export function registerOneLineMessageRenderer(
	pi: { registerMessageRenderer?: (type: string, fn: (message: any, options: any, theme: any) => any) => void },
	customType: string,
	summarize: (content: string, details: unknown) => { head: string; more?: number; expandable?: boolean } | undefined,
	truncate: (text: string, maxWidth: number) => string = fitPlain,
): void {
	try {
		pi.registerMessageRenderer?.(customType, (message: any, options: any, theme: any) => {
			if (options?.expanded) return undefined; // pi's own rendering of the full text
			const c = message?.content;
			const content =
				typeof c === "string"
					? c
					: Array.isArray(c)
						? c.map((b: any) => (b?.type === "text" && typeof b.text === "string" ? b.text : "")).join("\n")
						: "";
			const summary = summarize(content, message?.details);
			if (!summary?.head) return undefined;
			const { head, more = 0, expandable = more > 0 } = summary;
			let hint = "";
			if (expandable) {
				let key = "";
				try {
					key = typeof options?.keyHint === "function" ? String(options.keyHint("app.tools.expand", "to expand") ?? "") : "";
				} catch {}
				const moreText = more > 0 ? `+${more} line${more === 1 ? "" : "s"}` : "";
				const parts = [moreText, key].filter(Boolean);
				if (parts.length) hint = ` (${parts.join(", ")})`;
			}
			const pad = " ".repeat(Math.max(0, Number(options?.outputPad) || 0));
			const dim = (t: string) => {
				try {
					return typeof theme?.fg === "function" ? theme.fg("dim", t) : t;
				} catch {
					return t;
				}
			};
			return {
				// the hint stays whole: the first line gives way to it
				render: (width: number) => [pad + truncate(head, Math.max(8, width - pad.length - hint.length)) + dim(hint)],
				invalidate() {},
			};
		});
	} catch {}
}

// Text helpers the panels, the bridge and the shell share (unit-tested in test/unit.test.ts);
// redact is lib/guardrails.ts's.

import { redact } from "./guardrails.ts";

export { redact };

export const MAX_LINE = 300; // characters kept per line
export const MATCH_CAP = 4096; // chars of a line that are matched and redacted (bounds their cost)

export const ANSI = /\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)/g;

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

export const KEY_REDACTED = "[private key block redacted]";

const KEY_BEGIN = /-----BEGIN [A-Z ]*PRIVATE KEY-----/;
const KEY_END = /-----END [A-Z ]*PRIVATE KEY-----/;

/**
 * Drop the lines of a private key block that spans several lines: the BEGIN line becomes
 * KEY_REDACTED, the lines up to and including END are dropped (undefined).
 */
export function keyFilter(state: { inKey: boolean }, line: string): string | undefined {
	if (state.inKey) {
		if (KEY_END.test(line)) state.inKey = false;
		return undefined;
	}
	const at = line.search(KEY_BEGIN);
	if (at < 0 || KEY_END.test(line.slice(at))) return line;
	state.inKey = true;
	return line.slice(0, at) + KEY_REDACTED;
}

/**
 * Where to start reading lines that may begin inside a key block (a window into the output, or the
 * output after a skip): just past an END marker that has no BEGIN before it, else 0.
 */
export function afterOpenKey(lines: string[]): number {
	const end = lines.findIndex((l) => KEY_END.test(l));
	return end >= 0 && !lines.slice(0, end + 1).some((l) => KEY_BEGIN.test(l)) ? end + 1 : 0;
}

/**
 * Untrusted text of several lines for a row's details (a task, a command, an output's last lines):
 * escapes stripped, private key blocks dropped (keyFilter), each line's carriage-return redraws
 * dropped and its secrets redacted, blank lines at both ends dropped, then at most maxLines lines
 * and maxBytes bytes: the first ones, or the last ones when tail. Long lines are kept whole (unlike clip); undefined when nothing is left.
 */
export function block(text: unknown, maxLines: number, maxBytes: number, tail = false): string | undefined {
	if (typeof text !== "string" || !text) return undefined;
	// bound the work: never look at more than twice what can be kept
	const src = text.length > maxBytes * 2 ? (tail ? text.slice(-maxBytes * 2) : text.slice(0, maxBytes * 2)) : text;
	// the cut may leave part of a secret too short to be recognised: drop the token-like fragment at it
	const cut = src === text ? src : tail ? src.replace(/^[\w+/=.-]+/, "") : src.replace(/[\w+/=.-]+$/, "");
	let lines = cut.replace(ANSI, "").split(/\r?\n/);
	const open = afterOpenKey(lines); // a tail may start inside a private key block
	const key = { inKey: false };
	lines = [...(open ? [KEY_REDACTED] : []), ...lines.slice(open)].flatMap((l) => {
		const kept = keyFilter(key, l);
		return kept === undefined ? [] : [redact(kept.slice(kept.lastIndexOf("\r") + 1), true).replace(/[\x00-\x08\x0b-\x1f\x7f]/g, " ").trimEnd()];
	});
	while (lines.length && !lines[lines.length - 1]) lines.pop();
	while (lines.length && !lines[0]) lines.shift();
	lines = tail ? lines.slice(-maxLines) : lines.slice(0, maxLines);
	let out = lines.join("\n");
	if (Buffer.byteLength(out, "utf8") > maxBytes) {
		const buf = Buffer.from(out, "utf8");
		if (tail) {
			let at = buf.length - maxBytes;
			while (at < buf.length && (buf[at]! & 0xc0) === 0x80) at++;
			out = buf.subarray(at).toString("utf8");
		} else {
			let end = maxBytes;
			while (end > 0 && (buf[end]! & 0xc0) === 0x80) end--;
			out = buf.subarray(0, end).toString("utf8");
		}
	}
	return out || undefined;
}

export function duration(ms: number): string {
	const s = Math.round(ms / 1000);
	return s < 60 ? `${s}s` : `${Math.floor(s / 60)}m${String(s % 60).padStart(2, "0")}s`;
}

/**
 * Conservative terminal column width for callers without `@earendil-works/pi-tui` (e.g. `panels`):
 * strips ANSI/OSC escapes, counts tabs as 3 columns (matching pi-tui), printable ASCII and `…` as
 * 1 column, and any other non-ASCII code point as 2 columns so wide CJK/emoji are never undercounted.
 */
function plainVisibleWidth(s: string): number {
	const clean = String(s).replace(ANSI, "");
	let w = 0;
	for (const ch of clean) {
		if (ch === "\t") w += 3;
		else {
			const cp = ch.codePointAt(0)!;
			w += cp <= 0x7f || cp === 0x2026 ? 1 : 2;
		}
	}
	return w;
}

/** Conservative plain-text truncator whose result never exceeds `maxWidth` under `plainVisibleWidth`. */
function fitPlain(s: string, maxWidth: number): string {
	if (maxWidth <= 0) return "";
	const clean = String(s).replace(ANSI, "");
	if (plainVisibleWidth(clean) <= maxWidth) return clean;
	if (maxWidth === 1) return "…";
	const budget = maxWidth - 1;
	let out = "";
	let w = 0;
	for (const ch of clean) {
		const cw = ch === "\t" ? 3 : ch.codePointAt(0)! <= 0x7f || ch === "…" ? 1 : 2;
		if (w + cw > budget) break;
		out += ch;
		w += cw;
	}
	return `${out}…`;
}

export interface LineFitter {
	truncate: (text: string, maxWidth: number) => string;
	width: (text: string) => number;
}

const DEFAULT_FITTER: LineFitter = { truncate: fitPlain, width: plainVisibleWidth };

/**
 * Registers a one-line collapsed transcript renderer for a Deckhand custom message (`deckhand-shell`,
 * `deckhand-todos`); expanded, returns `undefined` so pi draws the full text as before. The agent's
 * copy is never shortened. Never returns a line wider than `width` (pi-tui throws on overflow).
 */
export function registerOneLineMessageRenderer(
	pi: { registerMessageRenderer?: (type: string, fn: (message: any, options: any, theme: any) => any) => void },
	customType: string,
	summarize: (content: string, details: unknown) => { head: string; more?: number; expandable?: boolean } | undefined,
	fit: LineFitter = DEFAULT_FITTER,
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
			const padLen = Math.max(0, Math.floor(Number(options?.outputPad) || 0));
			const hintWidth = hint ? fit.width(hint) : 0;
			const dim = (t: string) => {
				try {
					return typeof theme?.fg === "function" ? theme.fg("dim", t) : t;
				} catch {
					return t;
				}
			};
			return {
				render: (width: number) => {
					const w = Math.max(0, Math.floor(Number(width) || 0));
					if (w <= 0) return [""];
					const pad = padLen < w ? " ".repeat(padLen) : "";
					const avail = w - pad.length;
					// Keep the hint whole when at least 8 columns remain for the head; drop it in narrow panes.
					const showHint = hint.length > 0 && avail >= 8 + hintWidth;
					const headBudget = showHint ? avail - hintWidth : avail;
					const line = pad + fit.truncate(head, headBudget) + (showHint ? dim(hint) : "");
					return [fit.width(line) <= w ? line : fit.truncate(line, w)];
				},
				invalidate() {},
			};
		});
	} catch {}
}

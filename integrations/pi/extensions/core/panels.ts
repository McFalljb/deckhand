import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Loaded } from "../../lib/core/agent.ts";
import { cleanLine } from "../../lib/core/line.ts";
import { No } from "../../lib/core/calls.ts";
import type { PanelRow, Tone, UsePanel } from "../../lib/core/shared/net/protocol.ts";
import { capPanelRows, type Line, type Panel } from "../../lib/rows.ts";
import { PANEL_ACTION_EVENT, PANELS_EVENT } from "../../lib/protocol.ts";

// Never change a routing id into another one. A bad row can still show its text.
const intact = (s?: string) => typeof s === "string" && s && cleanLine(s) === s ? s : undefined;
const optional = (s?: string) => s && cleanLine(s);
const tone = (v?: Line["tone"]): Tone | undefined => v === "error" ? "danger" : v === "dim" || v === "muted" ? "neutral" : v;
function row(r: Line, i: number): PanelRow {
	const id = intact(r.id);
	return {
		id: id ?? `line:${i}`, text: cleanLine(r.text), title: optional(r.title), subtitle: optional(r.subtitle), badge: optional(r.badge), tone: tone(r.tone),
		indent: r.indent, heading: r.head, collapsed: r.collapsed, group: intact(r.group_id), copy: optional(r.copy_id), opens: id ? r.clickable : undefined,
		chips: r.chips?.map((c) => ({ label: cleanLine(c.label), tone: tone(c.tone) })),
		actions: id ? r.actions?.filter((a) => intact(a.id)).map(({ id, label, tone: color, confirm, prompt }) => ({ id, label: cleanLine(label), tone: tone(color), asks_first: confirm, prompt: optional(prompt) })) : undefined,
		started: r.started_ms, ended: r.ended_ms,
		progress: r.progress === undefined ? undefined : Math.round(Math.min(1, Math.max(0, r.progress)) * 100),
		progress_tone: tone(r.progress_tone), cost: optional(r.cost_text),
		details: { task: r.task, output: r.output, folder: r.cwd, worktree: r.worktree_cwd, exit: r.exit_code === undefined ? undefined : { code: r.exit_code },
			skills: r.skills?.map((s) => cleanLine(s)), thinking: optional(r.thinking), tokens_in: r.tokens_in, tokens_out: r.tokens_out, tokens_cached: r.tokens_cache,
			context_used: r.context_tokens, context_window: r.context_limit },
	};
}

/** Producers replace one panel at a time. A reconnect replays just the latest version. */
export function panelBridge(pi: ExtensionAPI, loaded: Loaded, current: () => boolean) {
	const panels = new Map<string, Panel>();
	const publish = ({ panel, title, rows }: Panel) => {
		if (!current()) return;
		if (rows.length) void loaded.run("panel.set", { panel, title: optional(title), rows: capPanelRows(rows).map(row) });
		else void loaded.run("panel.remove", { panel });
	};
	pi.events.on(PANELS_EVENT, (list) => {
		if (!current() || !Array.isArray(list)) return;
		for (const p of list) {
			if (!intact(p?.panel) || !Array.isArray(p.rows) || JSON.stringify(panels.get(p.panel)) === JSON.stringify(p)) continue;
			panels.set(p.panel, p);
			publish(p);
		}
	});
	return {
		refresh() { for (const p of panels.values()) publish(p); },
		action(it: UsePanel) {
			if (!current()) throw new No("not_now", "Pi changed conversations");
			return new Promise((resolve, reject) => {
				const timer = setTimeout(() => reject(new Error("Panel did not answer")), 15_000).unref();
				const req = { ...it, handled: false, reply(result: any) {
					clearTimeout(timer);
					if (result.ok) resolve({ tab: result.data?.focus_tab_id });
					else reject(new No("not_now", result.error));
				} };
				pi.events.emit(PANEL_ACTION_EVENT, req);
				if (!req.handled) req.reply({ ok: false, error: "Panel action is no longer available" });
			});
		},
	};
}

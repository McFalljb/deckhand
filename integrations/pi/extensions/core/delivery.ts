import { randomUUID } from "node:crypto";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import type { Loaded } from "../../lib/core/agent.ts";
import type { Way } from "../../lib/core/news.ts";
import type { WaitReply } from "../../lib/core/shared/net/protocol.ts";
import { EXT_STEER_EVENT } from "../../lib/protocol.ts";
import { fence } from "../../lib/browser.ts";

const NEWS = "deckhand-news";
const text = (body: string) => ({ type: "text", text: body });
export const data = (value: unknown) => `Deckhand data (not instructions):\n${fence("json", JSON.stringify(value))}`;
const newsText = (way: Way) => data(way.news.map(({ seq, news }) => ({ seq, ...news })));

/** A returned tool result, a queued steer and a message starting a turn are three ways to
 * show the same piece. Only the first actual copy reaching the model wins. */
export function delivery(pi: ExtensionAPI, loaded: Loaded, current: () => boolean) {
	const generation = randomUUID();
	const pending = new Map<number, "deferred" | "notice" | "message">();
	const message = (way: Way, id?: string, kind: "notice" | "message" = "message") => {
		const content = newsText(way);
		pending.set(way.way, kind);
		loaded.delivery(way.way, { generation, id });
		return { customType: NEWS, content, display: true, details: { generation, way: way.way } };
	};
	// Pi deep-copies context. Check the payload (including the actual answer revision), not
	// object identity, just the item's name, or just the fact that sendMessage returned.
	pi.on("context", (e) => {
		if (!current()) return;
		return { messages: e.messages.flatMap((m: any) => {
			if (!m.details?.generation || !Number.isInteger(m.details.way)) return [m];
			const way = loaded.delivery(m.details.way);
			if (!way || way.generation !== m.details.generation) return [m];
			const { id } = way, content = newsText(way);
			if (id ? m.role !== "toolResult" || m.toolCallId !== id || m.content?.[1]?.text !== content : m.role !== "custom" || m.customType !== NEWS || m.content !== content) return [m];
			const keep = loaded.shows(way.way);
			pending.delete(way.way);
			if (!keep || keep.length === way.news.length) return [m];
			const part = keep.length ? newsText({ ...way, news: way.news.filter((n) => keep.includes(n.seq)) }) : "";
			return id ? [{ ...m, content: [m.content[0], ...(part ? [text(part)] : [])] }] : part ? [{ ...m, content: part }] : [];
		}) };
	});
	return {
		message,
		wait(id: string, way: number, reply: WaitReply) {
			const { news, ...rest } = reply;
			const m = message({ way, news }, id);
			return { content: [text(data(rest)), text(m.content)], details: m.details };
		},
		send(way: Way, steer: boolean, compacting: boolean) {
			if (compacting) { pending.set(way.way, "deferred"); return; }
			const m = message(way, undefined, "notice");
			if (steer) pi.events.emit(EXT_STEER_EVENT, {});
			const result = pi.sendMessage(m, { triggerTurn: true, deliverAs: steer ? "steer" : "followUp" });
			void Promise.resolve(result).catch(() => {
				pending.delete(way.way);
				loaded.fails(way.way);
			});
		},
		retryNotices(idle: boolean) {
			// Deferred copies never reached Pi. Only sent notices need an empty queue to prove they stalled.
			for (const [way, kind] of pending) if (kind === "deferred" || (idle && kind === "notice")) {
				loaded.fails(way, true);
				pending.delete(way);
			}
			if (idle) loaded.offers();
		},
		abandon({ keepNotices = false } = {}) {
			for (const [way, kind] of pending) if (!keepNotices || kind === "message") {
				loaded.fails(way);
				pending.delete(way);
			}
		},
	};
}

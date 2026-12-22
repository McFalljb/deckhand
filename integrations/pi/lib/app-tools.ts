// The tools for a Deckhand app tab's program: app_call, app_screenshot, app_input, app_events. The
// one definition, registered by extensions/desk (Home) or extensions/browser (a pi tab), never both.

import { Type } from "typebox";
import type { ExtensionAPI } from "@earendil-works/pi-coding-agent";
import { appCallCommand, appEventsText, appInputEvents, appReplyText, shotFile, shotText } from "./app.ts";

type R = Record<string, any>;
const text = (s: string) => ({ content: [{ type: "text" as const, text: s }], details: undefined });

/** `run`: one Deckhand command's result, thrown when it could not be sent. `listedBy`: the tool that lists app tabs. */
export function registerAppTools(pi: ExtensionAPI, listedBy: string, run: (command: R, ms: number, signal?: AbortSignal) => Promise<R>): void {
	const appTab = Type.Number({ description: `The app tab's id (${listedBy})` });
	pi.registerTool({
		name: "app_call",
		label: "Call an app tab",
		description:
			'Call a method of the program in an app tab. Methods are the app\'s own: call "tab.describe" first and use only what it lists; never guess names. Errors carry a code (not_supported: no such method; timeout; tab_gone: it exited).',
		promptSnippet: "Call a method of the app in a Deckhand app tab (tab.describe first)",
		parameters: Type.Object({
			tab: appTab,
			method: Type.String(),
			params: Type.Optional(Type.Object({}, { additionalProperties: true })),
			timeout_s: Type.Optional(Type.Number({ description: "Default 10, max 600" })),
		}),
		async execute(_id, p, signal) {
			const cmd = appCallCommand(p.tab, p.method, p.params as R | undefined, p.timeout_s);
			return text(appReplyText(p.tab, p.method, await run(cmd, (cmd.timeout_ms ?? 10_000) + 5000, signal)));
		},
	});
	pi.registerTool({
		name: "app_screenshot",
		label: "Screenshot an app tab",
		description: "See the frame an app tab shows now (PNG), also while the app is busy or stalled, and its last one after it exited. rect {x, y, w, h} crops, in the tab's logical px.",
		promptSnippet: "See the frame a Deckhand app tab shows now",
		parameters: Type.Object({ tab: appTab, rect: Type.Optional(Type.Object({ x: Type.Number(), y: Type.Number(), w: Type.Number(), h: Type.Number() })) }),
		async execute(_id, p, signal) {
			const r = await run({ type: "app_screenshot", tab_id: p.tab, ...(p.rect && { rect: p.rect }) }, 40_000, signal);
			if (!r.ok) return text(appReplyText(p.tab, "app_screenshot", r));
			const d = r.data ?? {};
			const about = shotText(p.tab, d);
			const shot = shotFile(p.tab, d.path);
			if ("why" in shot) return text(`${about}\n(Not attached: ${shot.why}.)`);
			return { content: [{ type: "text" as const, text: about }, { type: "image" as const, data: shot.png.toString("base64"), mimeType: "image/png" }], details: undefined };
		},
	});
	pi.registerTool({
		name: "app_input",
		label: "Input to an app tab",
		description:
			'Send input to an app tab, in order: {"event":"key","action":"down"|"up","key":"w","mods":[]}, {"event":"char","text":"a"}, {"event":"mouse","action":"down"|"up","button":"left","x":1,"y":2,"clicks":1}, {"event":"move","x":1,"y":2}, {"event":"scroll","dx":0,"dy":-3,"x":1,"y":2}. Sokol key names, lower case (a, 1, space, enter, left, left_shift, f6); a key stays down until its "up"; x, y in logical px.',
		promptSnippet: "Send keys, text and mouse input to a Deckhand app tab",
		parameters: Type.Object({ tab: appTab, events: Type.Array(Type.Object({ event: Type.String() }, { additionalProperties: true })) }),
		async execute(_id, p, signal) {
			const r = await run({ type: "app_input", tab_id: p.tab, events: appInputEvents(p.events) }, 10_000, signal);
			if (!r.ok) throw new Error(`Deckhand: ${r.error ?? "input not sent"}`);
			return text(`Sent ${r.data?.sent ?? p.events.length} input event(s) to tab ${p.tab}.`);
		},
	});
	pi.registerTool({
		name: "app_events",
		label: "App tab events",
		description: "Read an app tab's recent events of one topic (log, or those tab.describe lists), oldest first; the last 500 are kept. Pass the returned next as since.",
		promptSnippet: "Read a Deckhand app tab's recent events",
		parameters: Type.Object({ tab: appTab, topic: Type.String(), since: Type.Optional(Type.Number()), limit: Type.Optional(Type.Number({ description: "Default 100" })) }),
		async execute(_id, p, signal) {
			const cmd = { type: "app_events", tab_id: p.tab, topic: p.topic, ...(p.since !== undefined && { since: p.since }), ...(p.limit !== undefined && { limit: p.limit }) };
			const r = await run(cmd, 10_000, signal);
			if (!r.ok) throw new Error(`Deckhand: ${r.error ?? "no events"}`);
			return text(appEventsText(p.tab, p.topic, r.data));
		},
	});
}

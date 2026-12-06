// pi's rules for several extensions in one process, written from pi's own source (1.4.0 and 1.5.0
// agree on all of these; paths are in @earendil-works/pi-coding-agent/dist):
//
// - Load order: `-e` paths first, then the settings' and packages' (core/resource-loader.js
//   `mergePaths(cliEnabledExtensions, enabledExtensions)`). Each factory runs to completion in turn.
// - While loading, getAllTools and getCommands throw (core/extensions/loader.js: "Action methods
//   cannot be called during extension loading").
// - After every factory ran, a tool or flag name registered by two extensions is an error
//   (core/resource-loader.js detectExtensionConflicts: "Tool \"x\" conflicts with <path>"), and any
//   error makes pi exit 1 before the session starts (main.js: hasRuntimeErrors → process.exit(1)).
//   Commands are not checked: every copy is kept, named `name:1`, `name:2`, … when there are
//   several (core/extensions/runner.js resolveRegisteredCommands).
// - Then session_start runs every extension's handlers in load order, each awaited
//   (runner.js emit). registerTool still works then (docs/extensions.md "Dynamic Tool Loading"),
//   and is never checked for conflicts: at run time the first extension in load order that has a
//   name wins (runner.js getAllRegisteredTools: "first registration per name wins").
// - Once every session_start handler has run, resources_discover runs (same order, awaited), on
//   every session start: startup, reload, new, resume, fork (agent-session.js bindExtensions:
//   `await emit(sessionStartEvent)`, then `extendResourcesFromExtensions`; docs/extensions.md
//   "SessionStart --> resources_discover").
//
// node --test never runs pi; this is what the tests load our extensions into.
import os from "node:os";

// extensions/antigravity's background model listing after session_start: off in every test that
// loads the extension here, unless the test turns it on (and sets its delay)
((globalThis as any)[Symbol.for("deckhand.antigravity.probe")] ??= { delayMs: 3000 }).off = true;

type Ext = { path: string; tools: Map<string, any>; commands: Map<string, any>; flags: Map<string, any>; handlers: Map<string, any[]>; providers: any[]; unregistered: string[] };

export function piRules() {
	const exts: Ext[] = [];
	let loading = true;
	let staleMessage: string | undefined;
	let onSendUserMessage: ((content: any, opts?: any) => unknown) | undefined;
	const listeners = new Map<string, ((x: any) => void)[]>();
	const unsubscribers = new Set<() => void>();
	const emitted: [string, any][] = [];
	const assertActive = () => {
		if (staleMessage) throw new Error(staleMessage);
	};
	const events = {
		on: (e: string, f: any) => {
			assertActive();
			listeners.set(e, [...(listeners.get(e) ?? []), f]);
			let active = true;
			const off = () => {
				if (!active) return;
				active = false;
				unsubscribers.delete(off);
				listeners.set(e, (listeners.get(e) ?? []).filter((g) => g !== f));
			};
			unsubscribers.add(off);
			return off;
		},
		emit: (e: string, x: any) => {
			assertActive();
			emitted.push([e, x]);
			for (const f of listeners.get(e) ?? []) f(x);
		},
	};
	/** Matches pi 1.7+/1.8's oldRunner.invalidate() after session_shutdown on /reload. */
	function invalidate(message = "This extension ctx is stale after session replacement or reload.") {
		if (staleMessage) return;
		staleMessage = message;
		for (const off of [...unsubscribers]) off();
		unsubscribers.clear();
	}
	const notInitialized = () => {
		throw new Error("Extension runtime not initialized. Action methods cannot be called during extension loading.");
	};
	/** The run-time tools: the first extension in load order that has a name wins. */
	const allTools = () => {
		const out = new Map<string, { name: string; owner: string; tool: any; sourceInfo: { path: string } }>();
		for (const x of exts) for (const [name, tool] of x.tools) if (!out.has(name)) out.set(name, { name, owner: x.path, tool, sourceInfo: { path: x.path } });
		return [...out.values()];
	};
	const allCommands = () => {
		const list = exts.flatMap((x) => [...x.commands.values()].map((c) => ({ ...c, owner: x.path })));
		const count = (n: string) => list.filter((c) => c.name === n).length;
		const seen = new Map<string, number>();
		return list.map((c) => {
			const k = (seen.get(c.name) ?? 0) + 1;
			seen.set(c.name, k);
			return { ...c, name: count(c.name) > 1 ? `${c.name}:${k}` : c.name, source: "extension", sourceInfo: { path: c.owner } };
		});
	};
	const notices: string[] = [];
	const widgets = new Map<string, unknown>();
	const ui = {
		notify: (m: string) => void notices.push(m),
		confirm: async () => true,
		select: async () => undefined,
		setWidget: (k: string, w: unknown) => void widgets.set(k, w),
		setStatus: () => {},
	};
	const ctx: any = { mode: "tui", cwd: os.tmpdir(), hasUI: true, ui, isIdle: () => true, hasPendingMessages: () => false, getContextUsage: () => undefined, sessionManager: { getBranch: () => [] } };

	/** Runs one extension's factory, as pi loads `path`. */
	async function load(path: string, factory: (pi: any) => unknown) {
		const x: Ext = { path, tools: new Map(), commands: new Map(), flags: new Map(), handlers: new Map(), providers: [], unregistered: [] };
		exts.push(x);
		const api = {
			registerTool: (t: any) => {
				assertActive();
				x.tools.set(t.name, t);
			},
			registerCommand: (name: string, c: any) => {
				assertActive();
				x.commands.set(name, { name, ...c });
			},
			registerFlag: (name: string, f: any) => {
				assertActive();
				x.flags.set(name, f);
			},
			registerShortcut: () => {
				assertActive();
			},
			// pi queues registrations made while loading and applies them once the runner starts
			// (runner.js); a provider id registered twice: the later replaces the earlier
			registerProvider: (p: any, config?: any) => {
				assertActive();
				x.providers.push(config ? { id: p, ...config } : p);
			},
			unregisterProvider: (id: string) => {
				assertActive();
				x.unregistered.push(id);
			},
			on: (e: string, f: any) => {
				assertActive();
				x.handlers.set(e, [...(x.handlers.get(e) ?? []), f]);
			},
			events,
			getAllTools: () => {
				assertActive();
				return loading ? notInitialized() : allTools().map(({ name, sourceInfo }) => ({ name, sourceInfo }));
			},
			getCommands: () => {
				assertActive();
				return loading ? notInitialized() : allCommands();
			},
			sendMessage: () => {
				assertActive();
			},
			sendUserMessage: (content: any, opts?: any) => {
				assertActive();
				return onSendUserMessage?.(content, opts);
			},
		};
		await factory(api);
	}
	/** pi's start: the conflict check (errors: pi exits 1), then session_start. */
	async function start(reason = "startup"): Promise<{ exitCode: number; errors: string[] }> {
		loading = false;
		const errors: string[] = [];
		for (const kind of ["tools", "flags"] as const) {
			const owners = new Map<string, string>();
			for (const x of exts)
				for (const name of x[kind].keys()) {
					const o = owners.get(name);
					if (o && o !== x.path) errors.push(`Failed to load extension "${x.path}": ${kind === "tools" ? `Tool "${name}"` : `Flag "--${name}"`} conflicts with ${o}`);
					else owners.set(name, x.path);
				}
		}
		if (errors.length) return { exitCode: 1, errors };
		await fire("session_start", { type: "session_start", reason });
		await fire("resources_discover", { type: "resources_discover", cwd: ctx.cwd, reason: reason === "reload" ? "reload" : "startup" });
		return { exitCode: 0, errors };
	}
	async function fire(e: string, ev: any = {}) {
		const out: any[] = [];
		for (const x of exts) for (const f of x.handlers.get(e) ?? []) out.push(await f(ev, ctx));
		return out;
	}
	return {
		load,
		start,
		fire,
		invalidate,
		setSendUserMessage: (fn: ((content: any, opts?: any) => unknown) | undefined) => void (onSendUserMessage = fn),
		ctx,
		notices,
		widgets,
		emitted,
		events,
		tools: allTools,
		commands: allCommands,
		extensions: exts,
	};
}

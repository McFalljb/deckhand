// The `deck` API every sandboxed Deckhand script sees, in plain JavaScript over two host functions,
// so that each engine that runs mods (QuickJS-NG in deckhand-mod-host and `deckhand do`, the
// window's engine) gives them the same one. conformance_fixture.js is its contract.
//
// An expression: a function (host, options) that installs the globals once and returns the driver.
//   host.call(json, waitsForUser): the command's reply JSON, or a promise of it; throws or rejects
//     when the command could not be sent. waitsForUser: do not count the wait against the time limit.
//   host.log(line)
//   options: {mode: "mod" | "script", args: [string], events: [matcher] | null}
//     events: what the manifest's [[events]] declare (null: none declared, nothing is filtered)
//   driver.loaded(): the source has run; deck.on and deck.action are refused from here on
//   driver.dispatch(name, event, actionId): runs the handlers, returns how many ran, throws the
//     first error. A handler's rejected promise is the engine's to report (its unhandled rejection).
// The host drains the job queue after each of these, under the same limits.
(function (host, options) {
	"use strict";

	const isMod = options.mode === "mod";
	const MAX_JSON = 256 * 1024;
	const { parse, stringify } = JSON;
	const define = Object.defineProperty;

	// Code only from the approved source: no eval, no Function, by any of their constructors.
	for (const sample of [function () {}, async function () {}, function* () {}, async function* () {}]) {
		const proto = Object.getPrototypeOf(sample);
		const blocked = function () {
			throw new EvalError("code generation from strings is disabled");
		};
		define(blocked, "name", { value: "Function" });
		define(blocked, "prototype", { value: proto, writable: false });
		define(proto, "constructor", { value: blocked, writable: false, configurable: false });
	}
	define(globalThis, "Function", { value: Function.prototype.constructor, writable: false, configurable: false });
	define(globalThis, "eval", { value: Function.prototype.constructor, writable: false, configurable: false });
	delete globalThis.SharedArrayBuffer;
	delete globalThis.Atomics;

	const isObject = (v) => v !== null && typeof v === "object" && !Array.isArray(v);
	const isText = (v, max) => typeof v === "string" && v.length > 0 && v.length <= max;
	const check = (ok, what) => {
		if (!ok) throw new TypeError(what);
	};

	function show(v) {
		if (typeof v === "string") return v;
		if (v instanceof Error) return `${v}\n${v.stack}`;
		if (typeof v === "object" && v !== null) {
			try {
				return stringify(v);
			} catch {}
		}
		return String(v);
	}
	const log = (...values) => host.log(values.map(show).join("\t"));

	async function send(command, waitsForUser) {
		check(isObject(command) && isText(command.type, 128), "deck.call: expected a command object {type, ...}");
		const text = stringify(command);
		if (text.length > MAX_JSON) throw new RangeError("deck.call: the command exceeds 256 KiB");
		let reply;
		try {
			const sent = host.call(text, waitsForUser);
			reply = parse(typeof sent === "string" ? sent : await sent);
		} catch (e) {
			throw new Error(`${command.type}: ${e.message}`);
		}
		if (!isObject(reply) || reply.ok !== true) {
			throw new Error(`${command.type}: ${(isObject(reply) && reply.error) || "command failed"}`);
		}
		return reply;
	}
	const call = (command) => send(command, false);

	// The user's answer, or null: cancelled, timed out, no window, or another prompt is open.
	async function prompt(kind, given) {
		const o = typeof given === "string" ? { prompt: given } : given;
		check(isObject(o) && isText(o.prompt, 4096), `deck.ui.${kind}: expected {prompt, ...}`);
		const command = { type: "mod_ui_prompt", kind, prompt: o.prompt };
		if (kind === "pick") {
			check(Array.isArray(o.items) && o.items.length > 0 && o.items.every((i) => typeof i === "string"), "deck.ui.pick: items must be a list of strings");
			command.items = o.items;
		} else if (o.placeholder !== undefined) {
			command.placeholder = String(o.placeholder);
		}
		if (o.timeout_ms !== undefined) command.timeout_ms = o.timeout_ms;
		const reply = await send(command, true);
		const answer = isObject(reply.data) ? reply.data : reply;
		return answer.ok === true && typeof answer.value === "string" ? answer.value : null;
	}

	let loading = isMod;
	const listeners = []; // {matcher, handler}
	const actions = new Map(); // action id -> handler
	const execs = new Map(); // exec_id -> resolve

	const matches = (matcher, name) => (matcher.endsWith("*") ? name.startsWith(matcher.slice(0, -1)) : matcher === name);
	const OWN_EVENTS = ["mod.action", "mod.exec.done"]; // sent to their mod whatever it declares

	function on(event, handler) {
		check(loading, isMod ? "deck.on: only while the mod loads" : "deck.on: only in a mod");
		check(isText(event, 128), "deck.on: expected an event name, or a prefix ending in *");
		check(typeof handler === "function", "deck.on: expected a handler function");
		check(
			options.events === null || OWN_EVENTS.includes(event) || options.events.some((m) => matches(m, event)),
			`deck.on: "${event}" is not in mod.toml's [[events]]`,
		);
		listeners.push({ matcher: event, handler });
	}

	// deck.action(name, handler): the handler of the [[actions]] that name it. An action mod.toml does
	// not declare is registered with deck.action({id, title, subtitle?, handler}).
	function action(spec, handler) {
		check(loading, isMod ? "deck.action: only while the mod loads" : "deck.action: only in a mod");
		const o = typeof spec === "string" ? { id: spec, handler } : spec;
		check(isObject(o) && isText(o.id, 64), "deck.action: expected (name, handler) or {id, title, handler}");
		check(typeof o.handler === "function", "deck.action: expected a handler function");
		actions.set(o.id, o.handler);
		const command = { type: "mod_register_action", action_id: o.id, title: o.title === undefined ? "" : String(o.title) };
		if (o.subtitle !== undefined) command.subtitle = String(o.subtitle);
		// not returned: a refusal is an unhandled rejection, which fails the load
		call(command).then((reply) => {
			for (const id of reply.data?.actions ?? []) actions.set(id, o.handler);
		});
	}

	// deck.exec("git", ["fetch"], opts) runs a program; deck.exec("git fetch | tail -1", opts) a shell
	// line. Resolves with the command's end ({exec_id, code, stdout, stderr, timed_out, ...}), whatever
	// its exit code; rejects when Deckhand refused to run it. `.started` resolves with its exec_id.
	function exec(command, args, opts) {
		const spec = { type: "mod_exec" };
		const started = (async () => {
			check(isMod, "deck.exec: only in a mod");
			check(isText(command, MAX_JSON), "deck.exec: expected a command");
			if (Array.isArray(args)) spec.argv = [command, ...args.map(String)];
			else spec.cmd = command;
			const o = (Array.isArray(args) ? opts : (args ?? opts)) ?? {};
			check(isObject(o), "deck.exec: expected (command, args?, {cwd, stdin, env, timeout_s}?)");
			for (const key of ["cwd", "stdin", "env", "timeout_s"]) if (o[key] !== undefined) spec[key] = o[key];
			return (await call(spec)).data.exec_id;
		})();
		const done = started.then((id) => new Promise((resolve) => execs.set(id, resolve)));
		started.catch(() => {}); // reported through done
		return define(done, "started", { value: started });
	}

	const own = (session_id) => (session_id === undefined ? {} : { session_id });
	const deck = {
		call,
		state: async () => (await call({ type: "get_state" })).data,
		log,
		toast: (message) => call({ type: "notify_post", title: show(message) }),
		ui: { input: (o) => prompt("input", o), pick: (o) => prompt("pick", o) },
		on,
		action,
		exec,
		panel: {
			set: (spec) => call({ ...spec, type: "mod_panel_set" }),
			remove: (panel_id, session_id) => call({ type: "mod_panel_remove", panel_id, ...own(session_id) }),
		},
		bar: {
			set: (spec) => call({ ...spec, type: "bar.set" }),
			remove: (bar_id, session_id) => call({ type: "bar.remove", bar_id, ...own(session_id) }),
		},
		style: {
			set: (spec) => call({ ...spec, type: "mod_style_set" }),
			clear: (target_kind, target_id) => call({ type: "mod_style_clear", target_kind, target_id }),
		},
	};
	if (!isMod) deck.args = [...options.args];
	for (const part of Object.values(deck)) if (typeof part === "object") Object.freeze(part);
	define(globalThis, "deck", { value: Object.freeze(deck), writable: false, configurable: false });
	// standard output is the script's result alone: console goes where deck.log goes
	globalThis.console = Object.freeze({ log, info: log, warn: log, error: log, debug: log });

	return {
		loaded() {
			loading = false;
		},
		dispatch(name, event, actionId) {
			const run = listeners.filter((l) => matches(l.matcher, name)).map((l) => l.handler);
			if (name === "mod.action" && actions.has(actionId)) run.push(actions.get(actionId));
			if (name === "mod.exec.done" && execs.has(event.exec_id)) {
				run.push(execs.get(event.exec_id));
				execs.delete(event.exec_id);
			}
			const errors = [];
			for (const handler of run) {
				try {
					handler(event);
				} catch (e) {
					errors.push(e);
				}
			}
			if (errors.length > 0) throw errors[0];
			return run.length;
		},
	};
})

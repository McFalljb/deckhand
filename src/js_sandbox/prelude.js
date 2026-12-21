// The `deck` API every sandboxed Deckhand script sees, in plain JavaScript over two host functions,
// so that each engine that runs mods (QuickJS-NG in deckhand-mod-host and `deckhand do`, the
// window's engine) gives them the same one. conformance_fixture.js is its contract.
//
// An expression: a function (host, options) that installs the globals once and returns the driver.
//   host.call(json): the command's reply JSON, or a promise of it; throws or rejects when the
//     command could not be sent. The host checks the command itself, and leaves the wait for a
//     mod_ui_prompt's answer (kind input or pick) out of the time limit.
//   host.log(line)
//   options: {mode: "mod" | "script", args: [string], events: [matcher] | null}
//     events: what the manifest's [[events]] declare (null: none declared, nothing is filtered)
//   driver.loaded(): the source has run; deck.on and deck.action are refused from here on
//   driver.dispatch(name, event, actionId): runs the handlers, returns how many ran, throws the
//     first error. A handler's rejected promise is the engine's to report (its unhandled rejection).
// The host drains the job queue after each of these, under the same limits.
//
// This runs before the script does, and the script can change every global and prototype after it. So
// what runs later here uses only what it took now (never a method looked up on a value, for...of or
// spread), and keeps its own state in objects and arrays without a prototype: no setter there sees
// the listeners. The host still filters events itself.
(function (host, options) {
	"use strict";

	const { Array, Error, EvalError, Object, Promise, RangeError, String, TypeError } = globalThis;
	const { parse, stringify } = JSON;
	const { isArray } = Array;
	const { defineProperty: define, freeze, setPrototypeOf } = Object;
	const { bind, call: callOf } = Function.prototype;
	const uncurry = bind.bind(callOf); // uncurry(f)(self, ...args) is f.call(self, ...args)
	const startsWith = uncurry(String.prototype.startsWith);
	const endsWith = uncurry(String.prototype.endsWith);
	const slice = uncurry(String.prototype.slice);
	const then = uncurry(Promise.prototype.then);
	const { call: hostCall, log: hostLog } = host;

	const isMod = options.mode === "mod";
	const MAX_JSON = 256 * 1024;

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

	const isObject = (v) => v !== null && typeof v === "object" && !isArray(v);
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
	const log = (...values) => {
		let line = "";
		for (let i = 0; i < values.length; i++) line += (i > 0 ? "\t" : "") + show(values[i]);
		hostLog(line);
	};

	async function call(command) {
		check(isObject(command) && isText(command.type, 128), "deck.call: expected a command object {type, ...}");
		const text = stringify(command);
		if (text.length > MAX_JSON) throw new RangeError("deck.call: the command exceeds 256 KiB");
		let reply;
		try {
			const sent = hostCall(text);
			reply = parse(typeof sent === "string" ? sent : await sent);
		} catch (e) {
			throw new Error(`${command.type}: ${e.message}`);
		}
		if (!isObject(reply) || reply.ok !== true) {
			throw new Error(`${command.type}: ${(isObject(reply) && reply.error) || "command failed"}`);
		}
		return reply;
	}

	// The user's answer, or null: cancelled, timed out, no window, or another prompt is open.
	async function prompt(kind, given) {
		const o = typeof given === "string" ? { prompt: given } : given;
		check(isObject(o) && isText(o.prompt, 4096), `deck.ui.${kind}: expected {prompt, ...}`);
		const command = { __proto__: null, type: "mod_ui_prompt", kind, prompt: o.prompt };
		if (kind === "pick") {
			let ok = isArray(o.items) && o.items.length > 0;
			for (let i = 0; ok && i < o.items.length; i++) ok = typeof o.items[i] === "string";
			check(ok, "deck.ui.pick: items must be a list of strings");
			command.items = o.items;
		} else if (o.placeholder !== undefined) {
			command.placeholder = String(o.placeholder);
		}
		if (o.timeout_ms !== undefined) command.timeout_ms = o.timeout_ms;
		const reply = await call(command);
		const answer = isObject(reply.data) ? reply.data : reply;
		return answer.ok === true && typeof answer.value === "string" ? answer.value : null;
	}

	let loading = isMod;
	const bare = () => setPrototypeOf({}, null);
	const listeners = setPrototypeOf([], null); // {matcher, handler}
	const declared = options.events && setPrototypeOf(options.events, null);
	const actions = bare(); // action id -> handler
	const execs = bare(); // exec_id -> resolve

	const matches = (matcher, name) => (endsWith(matcher, "*") ? startsWith(name, slice(matcher, 0, -1)) : matcher === name);

	function isDeclared(event) {
		if (!declared || event === "mod.action" || event === "mod.exec.done") return true; // those two go to their mod whatever it declares
		for (let i = 0; i < declared.length; i++) if (matches(declared[i], event)) return true;
		return false;
	}

	function on(event, handler) {
		check(loading, isMod ? "deck.on: only while the mod loads" : "deck.on: only in a mod");
		check(isText(event, 128), "deck.on: expected an event name, or a prefix ending in *");
		check(typeof handler === "function", "deck.on: expected a handler function");
		check(isDeclared(event), `deck.on: "${event}" is not in mod.toml's [[events]]`);
		listeners[listeners.length] = { matcher: event, handler };
	}

	// deck.action(name, handler): the handler of the [[actions]] that name it. An action mod.toml does
	// not declare is registered with deck.action({id, title, subtitle?, handler}).
	function action(spec, handler) {
		check(loading, isMod ? "deck.action: only while the mod loads" : "deck.action: only in a mod");
		const o = typeof spec === "string" ? { id: spec, handler } : spec;
		check(isObject(o), "deck.action: expected (name, handler) or {id, title, handler}");
		const { id, title, subtitle, handler: run } = o;
		check(isText(id, 64), "deck.action: expected (name, handler) or {id, title, handler}");
		check(typeof run === "function", "deck.action: expected a handler function");
		actions[id] = run;
		const command = { __proto__: null, type: "mod_register_action", action_id: id, title: title === undefined ? "" : String(title) };
		if (subtitle !== undefined) command.subtitle = String(subtitle);
		// not returned: a refusal is an unhandled rejection, which fails the load
		then(call(command), (reply) => {
			const ids = reply.data?.actions;
			if (isArray(ids)) for (let i = 0; i < ids.length; i++) actions[ids[i]] = run;
		});
	}

	// deck.exec("git", ["fetch"], opts) runs a program; deck.exec("git fetch | tail -1", opts) a shell
	// line. Resolves with the command's end ({exec_id, code, stdout, stderr, timed_out, ...}), whatever
	// its exit code; rejects when Deckhand refused to run it. `.started` resolves with its exec_id.
	function exec(command, args, opts) {
		const spec = { __proto__: null, type: "mod_exec" };
		const started = (async () => {
			check(isMod, "deck.exec: only in a mod");
			check(isText(command, MAX_JSON), "deck.exec: expected a command");
			if (isArray(args)) {
				spec.argv = setPrototypeOf([command], null);
				for (let i = 0; i < args.length; i++) spec.argv[i + 1] = String(args[i]);
			} else spec.cmd = command;
			const o = (isArray(args) ? opts : (args ?? opts)) ?? {};
			check(isObject(o), "deck.exec: expected (command, args?, {cwd, stdin, env, timeout_s}?)");
			const { cwd, stdin, env, timeout_s } = o;
			if (cwd !== undefined) spec.cwd = cwd;
			if (stdin !== undefined) spec.stdin = stdin;
			if (env !== undefined) spec.env = env;
			if (timeout_s !== undefined) spec.timeout_s = timeout_s;
			return (await call(spec)).data.exec_id;
		})();
		const done = then(started, (id) => new Promise((resolve) => (execs[id] = resolve)));
		then(started, undefined, () => {}); // reported through done
		return define(done, "started", { __proto__: null, value: started });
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
	for (const part of Object.values(deck)) if (typeof part === "object") freeze(part);
	define(globalThis, "deck", { value: freeze(deck), writable: false, configurable: false });
	// standard output is the script's result alone: console goes where deck.log goes
	globalThis.console = freeze({ log, info: log, warn: log, error: log, debug: log });

	return {
		loaded() {
			loading = false;
		},
		dispatch(name, event, actionId) {
			let ran = 0;
			let failed = false;
			let error;
			const run = (handler) => {
				ran++;
				try {
					handler(event);
				} catch (e) {
					if (!failed) error = e;
					failed = true;
				}
			};
			const done = name === "mod.exec.done" ? event.exec_id : undefined;
			for (let i = 0; i < listeners.length; i++) if (matches(listeners[i].matcher, name)) run(listeners[i].handler);
			if (name === "mod.action" && actions[actionId]) run(actions[actionId]);
			if (done !== undefined && execs[done]) {
				const resolve = execs[done];
				delete execs[done];
				run(resolve);
			}
			if (failed) throw error;
			return ran;
		},
	};
})

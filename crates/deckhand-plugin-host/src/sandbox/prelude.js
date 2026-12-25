// The `deck` API that a plugin's worker and a `deckhand do` script see, in plain JavaScript over two host functions.
// tests/conformance.js is its contract.
//
// An expression: a function (host, options) that installs the globals once and returns the driver.
//   host.call(json): the end of one command, as JSON: {"reply": …} or {"refusal": {code, message}}. Throws when the script
//     may not go on. The host checks the command itself, and leaves the wait for a `plugin.prompt` out of the time limit.
//   host.log(line)
//   options: {mode: "worker" | "script", args: [string], events: [matcher] | null, handlers: [name]}
//     events: what plugin.toml's [[events]] name (null: it has none, and nothing is filtered)
//     handlers: the names that its [[actions]] go by: `handler`, or else `id`
//   driver.loaded(): the source has run; deck.on and deck.action are refused from here on
//   driver.dispatch(name, event, handler): runs what listens, and `handler` if that names an action. Returns how many ran, and
//     throws the first error. A handler's rejected promise is the engine's to report (its unhandled rejection).
// The host drains the job queue after each of these, under the same limits.
//
// What a refused command comes to is an Error with the core's sentence and its `code`. What nobody has answered is one, too, and
// its sentence says what is known. `needs_confirmation`: the user is asked first. The script isn't held up by that: the question
// stays with the user, also when the script has ended, and what they agree to is done.
//
// This runs before the script does, and the script can change every global and prototype after it. So
// what runs later here uses only what it took now (never a method looked up on a value, for...of or
// spread), and keeps its own state in objects and arrays without a prototype: no setter there sees
// the listeners. The host still filters events itself.
(function (host, options) {
	"use strict";

	const { Array, Error, EvalError, Object, Promise, RangeError, String, TypeError } = globalThis;
	const { parse, stringify } = JSON;
	const { ceil } = Math;
	const { isArray } = Array;
	const { defineProperty: define, freeze, keys, setPrototypeOf } = Object;
	const { bind, call: callOf } = Function.prototype;
	const uncurry = bind.bind(callOf); // uncurry(f)(self, ...args) is f.call(self, ...args)
	const startsWith = uncurry(String.prototype.startsWith);
	const endsWith = uncurry(String.prototype.endsWith);
	const slice = uncurry(String.prototype.slice);
	const charCodeAt = uncurry(String.prototype.charCodeAt);
	const then = uncurry(Promise.prototype.then);
	const { call: hostCall, log: hostLog } = host;

	const isWorker = options.mode === "worker";
	const MAX_JSON = 256 * 1024;
	const MAX_LINE = 512; // characters: `Line` in the protocol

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
	/** What somebody wrote, on one line and no longer than one may be. */
	function line(text) {
		let out = "";
		for (let i = 0; i < text.length && i < MAX_LINE; i++) {
			const code = charCodeAt(text, i);
			out += code < 32 || (code >= 127 && code < 160) ? " " : text[i];
		}
		return out;
	}

	// The host answers at once, so a program that was started is known here before anything else runs (`exec`).
	function ask(command) {
		check(isObject(command) && isText(command.type, 128), "deck.call: expected a command object {type, ...}");
		const text = stringify(command);
		if (text.length > MAX_JSON) throw new RangeError("deck.call: the command exceeds 256 KiB");
		const { reply, refusal } = parse(hostCall(text));
		if (refusal === undefined) return reply;
		throw define(new Error(refusal.message), "code", { __proto__: null, value: refusal.code, enumerable: true });
	}
	const call = async (command) => ask(command);

	// The user's answer, or null: they closed it or let it be, there is no window, or another question is open.
	async function prompt(name, kind, given) {
		const o = typeof given === "string" ? { prompt: given } : given;
		check(isObject(o) && isText(o.prompt, 4096), `deck.ui.${name}: expected {prompt, ...}`);
		const { prompt: question, items, placeholder, timeout_ms } = o;
		const command = { __proto__: null, type: "plugin.prompt", kind, question, timeout_ms };
		if (kind === "choice") {
			let ok = isArray(items) && items.length > 0;
			for (let i = 0; ok && i < items.length; i++) ok = typeof items[i] === "string";
			check(ok, "deck.ui.pick: items must be a list of strings");
			command.items = items;
		} else if (placeholder !== undefined) command.placeholder = String(placeholder);
		try {
			const { accepted, value = "" } = ask(command);
			if (!accepted) return null;
			return kind === "confirm" ? true : value;
		} catch (e) {
			const { code } = e;
			if (code === "busy" || code === "no_window" || code === "timeout") return null;
			throw e;
		}
	}

	let loading = isWorker;
	const bare = () => setPrototypeOf({}, null);
	const listeners = setPrototypeOf([], null); // {matcher, handler}
	const declared = options.events && setPrototypeOf(options.events, null);
	const named = bare(); // the names of handlers that plugin.toml has
	for (const name of options.handlers) named[name] = true;
	const actions = bare(); // name -> handler
	let refused; // the first registration that failed: {error}
	const execs = bare(); // exec -> {resolve, reject}

	const matches = (matcher, name) => (endsWith(matcher, "*") ? startsWith(name, slice(matcher, 0, -1)) : matcher === name);

	// These go to their plugin whatever plugin.toml names. The host says so as well (`is_declared`).
	const isOwn = (event) => event === "plugin.action" || event === "plugin.exec_done" || event === "missed";
	function isDeclared(event) {
		if (!declared || isOwn(event)) return true;
		for (let i = 0; i < declared.length; i++) if (matches(declared[i], event)) return true;
		return false;
	}

	// "missed": things happened that nobody can say any more. How everything is now, deck.state says.
	function on(event, handler) {
		check(loading, isWorker ? "deck.on: only while the worker loads" : "deck.on: only in a plugin's worker");
		check(isText(event, 128), "deck.on: expected an event name, or a prefix ending in *");
		check(typeof handler === "function", "deck.on: expected a handler function");
		check(isDeclared(event), `deck.on: "${event}" is not in plugin.toml's [[events]]`);
		listeners[listeners.length] = { __proto__: null, matcher: event, handler };
	}

	// deck.action(name, handler): what the [[actions]] do that go by this name. One that plugin.toml doesn't have is added with
	// deck.action({id, title, subtitle?, handler}).
	function action(spec, handler) {
		check(loading, isWorker ? "deck.action: only while the worker loads" : "deck.action: only in a plugin's worker");
		const o = typeof spec === "string" ? { id: spec, handler } : spec;
		check(isObject(o), "deck.action: expected (name, handler) or {id, title, handler}");
		const { id, title, subtitle, handler: run } = o;
		check(isText(id, 64), "deck.action: expected (name, handler) or {id, title, handler}");
		check(typeof run === "function", "deck.action: expected a handler function");
		if (named[id] !== true) {
			check(isText(title, MAX_LINE), `deck.action: "${id}" is not in plugin.toml's [[actions]], so it needs a title`);
			// a refusal fails the load, also if the worker catches it: without the action it would be another plugin
			try {
				ask({ __proto__: null, type: "plugin.register_action", action: id, title, subtitle });
			} catch (error) {
				refused ??= { __proto__: null, error };
				throw error;
			}
		}
		actions[id] = run;
	}

	// deck.exec("git", ["fetch"], opts) runs a program; deck.exec("git fetch | tail -1", opts) a shell line. Resolves with the
	// command's end (`plugin.exec_status`'s reply, and its exit code as `code`), whatever that is; rejects when Deckhand refused
	// to run it. `.started` resolves with its id.
	function exec(command, args, opts) {
		let its;
		const done = new Promise((resolve, reject) => (its = { __proto__: null, resolve, reject }));
		const started = (async () => {
			check(isWorker, "deck.exec: only in a plugin's worker");
			check(isText(command, MAX_JSON), "deck.exec: expected a command");
			const hasArgs = isArray(args);
			const argv = setPrototypeOf([command], null);
			if (hasArgs) for (let i = 0; i < args.length; i++) argv[i + 1] = String(args[i]);
			const o = (hasArgs ? opts : (args ?? opts)) ?? {};
			check(isObject(o), "deck.exec: expected (command, args?, {cwd, stdin, env, timeout_s}?)");
			const { cwd: folder, stdin, env, timeout_s } = o;
			check(timeout_s === undefined || (timeout_s > 0 && timeout_s < 1e6), "deck.exec: timeout_s is a number of seconds");
			const { exec: id } = ask({
				__proto__: null,
				type: "plugin.exec",
				command: hasArgs ? { __proto__: null, kind: "argv", argv } : { __proto__: null, kind: "shell", line: command },
				folder,
				stdin,
				env,
				timeout_ms: timeout_s === undefined ? undefined : ceil(timeout_s * 1000),
			});
			execs[id] = its;
			return id;
		})();
		then(started, undefined, its.reject);
		return define(done, "started", { __proto__: null, value: started });
	}
	function ended(status) {
		const { exec: id, exit, state } = status;
		if (state !== "done") return false;
		define(status, "code", { __proto__: null, value: exit?.code, enumerable: true });
		const its = execs[id];
		if (its === undefined) return false;
		delete execs[id];
		its.resolve(status);
		return true;
	}
	/** The end of one of them may be among what was missed. How many somebody hears of now, as with `ended`. */
	function askForEnds() {
		let heard = 0;
		for (const id in execs) {
			try {
				if (ended(ask({ __proto__: null, type: "plugin.exec_status", exec: id }))) heard++;
			} catch (e) {
				const { reject } = execs[id];
				delete execs[id];
				reject(e);
				heard++;
			}
		}
		return heard;
	}

	// The core has the values, and nobody here keeps a copy. Both give those that it answers, by their key: one that has no value
	// isn't there.
	const store = {
		get: async (...names) => {
			for (let i = 0; i < names.length; i++) check(typeof names[i] === "string", "deck.store.get: expected keys");
			return ask({ __proto__: null, type: "plugin.store", get: names.length > 0 ? setPrototypeOf(names, null) : undefined }).values;
		},
		// null takes a key out. So whatever JSON would make null or leave out is refused: NaN, undefined, a function.
		set: async (values) => {
			check(isObject(values), "deck.store.set: expected {key: value}");
			const names = keys(values);
			const set = bare(); // each is read once, and what was looked at is what is sent
			for (let i = 0; i < names.length; i++) {
				const value = values[names[i]];
				const json = stringify(value);
				check(json !== undefined && (json !== "null" || value === null), `deck.store.set: "${names[i]}" has no JSON value (null takes it out)`);
				set[names[i]] = parse(json);
			}
			return ask({ __proto__: null, type: "plugin.store", set }).values;
		},
	};

	const deck = {
		call,
		state: (select) => call({ __proto__: null, type: "state.get", select }),
		log,
		toast: (message) => call({ __proto__: null, type: "notice.post", title: line(show(message)) }),
		ui: {
			input: (o) => prompt("input", "text", o),
			pick: (o) => prompt("pick", "choice", o),
			confirm: (o) => prompt("confirm", "confirm", o),
		},
		on,
		action,
		exec,
		store,
		bar: {
			set: (bar) => call({ __proto__: null, type: "plugin.bar_set", bar }),
			remove: (bar, on) => call({ __proto__: null, type: "plugin.bar_remove", bar, on }),
		},
		style: {
			set: (style) => call({ __proto__: null, type: "plugin.style_set", style }),
			clear: (which) => call({ __proto__: null, type: "plugin.style_clear", which }),
		},
	};
	if (!isWorker) deck.args = [...options.args];
	for (const part of Object.values(deck)) if (typeof part === "object") freeze(part);
	define(globalThis, "deck", { value: freeze(deck), writable: false, configurable: false });
	// standard output is the script's result alone: console goes where deck.log goes
	globalThis.console = freeze({ log, info: log, warn: log, error: log, debug: log });

	return {
		loaded() {
			loading = false;
			if (refused !== undefined) throw refused.error;
		},
		dispatch(name, event, handler) {
			let ran = 0;
			let failed = false;
			let error;
			const run = (what) => {
				ran++;
				try {
					what(event);
				} catch (e) {
					if (!failed) error = e;
					failed = true;
				}
			};
			if (name === "plugin.exec_done" && ended(event.status)) ran++;
			if (name === "missed") ran += askForEnds();
			for (let i = 0; i < listeners.length; i++) if (matches(listeners[i].matcher, name)) run(listeners[i].handler);
			if (name === "plugin.action" && actions[handler]) run(actions[handler]);
			if (failed) throw error;
			return ran;
		},
	};
})

// The contract of a sandboxed Deckhand script, run as a mod's worker module by every engine that runs
// mods: QuickJS-NG here (js_sandbox_test.odin) and the window's engine. An engine conforms when, with
// this file loaded as a module over prelude.js:
//
// 1. The host answers host.call as the table below says, and records every command and log line.
//      get_state            {"ok":true,"data":{"version":7,"sessions":[{"id":1,"name":"é ✓"}]}}
//      mod_register_action  {"ok":true,"data":{"actions":["<action_id>"]}}, for "aliased"
//                           {"ok":true,"data":{"actions":["menu.one","menu.two"]}}
//      mod_exec             {"ok":true,"data":{"exec_id":41}}
//      mod_ui_prompt        pick:  {"ok":true,"data":{"ok":true,"value":"b"}}
//                           input: {"ok":true,"data":{"ok":false,"reason":"cancelled"}}
//      echo                 {"ok":true,"data":<the command>}
//      anything else        {"ok":false,"error":"refused"}
// 2. It dispatches, in this order, draining the job queue after the load and after each one:
//      tab.opened {"n":1}; tab.closed {"n":2}; session.idle {"n":3}; mod.action with menu.two;
//      mod.exec.done {"exec_id":41,"code":0,"stdout":"out"}; check {}
// 3. No dispatch fails but these, each once, with an error holding the text:
//      throws {} "TypeError: thrown on purpose"; rejects {} "Error: rejected on purpose"
// 4. The last log line of `check` is "conformance: ok". Any other is what differs.
//
// The options are {mode: "mod", args: [], events: ["tab.*", "session.idle", "check", "throws", "rejects"]}.

const failures = [];
function expect(what, got, want) {
	const a = JSON.stringify(got);
	const b = JSON.stringify(want);
	if (a !== b) failures.push(`${what}: got ${a}, want ${b}`);
}
function refused(what, fn, type) {
	try {
		fn();
		failures.push(`${what}: not refused`);
	} catch (e) {
		if (!(e instanceof type)) failures.push(`${what}: threw ${e}`);
	}
}
async function rejected(what, promise, text) {
	try {
		await promise;
		failures.push(`${what}: not refused`);
	} catch (e) {
		if (!String(e).includes(text)) failures.push(`${what}: ${e}`);
	}
}

// ---- the language: closures, classes, modules' strict mode, microtask order ----

const counters = [1, 2, 3].map((n) => () => (n += 1));
counters[0]();
expect("closures", counters.map((c) => c()), [3, 3, 4]);
expect("strict", (function () { return this === undefined; })(), true);

class Point {
	#x = 1;
	static origin = new Point();
	get x() { return this.#x; }
	*[Symbol.iterator]() { yield* [this.#x, 2n ** 3n === 8n]; }
}
expect("classes", [...Point.origin], [1, true]);

const order = [];
Promise.resolve().then(() => order.push("micro 1")).then(() => order.push("micro 3"));
queueMicrotask(() => order.push("micro 2"));
order.push("sync");
async function* numbers() { for (const n of [1, 2]) yield await n; }
const collected = [];
for await (const n of numbers()) collected.push(n);
expect("async iteration", collected, [1, 2]);

// ---- JSON to the host and back ----

const value = { s: "é ✓ \u{1f600} \"\\\n", n: [0, -1.5, 1e21, true, null], nested: { a: [{ b: [] }] } };
const { type, ...echoed } = (await deck.call({ type: "echo", ...value })).data;
expect("JSON round trip", echoed, value);
const state = await deck.state();
expect("deck.state", [state.version, state.sessions[0].name], [7, "é ✓"]);
await rejected("a refused command", deck.call({ type: "nope" }), "refused");
await rejected("a command without a type", deck.call({}), "deck.call");
await rejected("a command that is not an object", deck.call("get_state"), "deck.call");
await rejected("a command too large", deck.call({ type: "echo", s: "x".repeat(300 * 1024) }), "256 KiB");

// ---- the sandbox ----

for (const name of ["os", "std", "require", "process", "fetch", "Deno", "Bun", "WebAssembly", "Worker", "setTimeout", "Atomics", "SharedArrayBuffer"]) {
	expect(`no global ${name}`, typeof globalThis[name], "undefined");
}
refused("eval", () => globalThis.eval("1"), EvalError);
refused("Function", () => new Function("return 1"), EvalError);
for (const fn of [() => {}, async () => {}, function* () {}, async function* () {}]) {
	refused("a function's constructor", () => fn.constructor("return 1"), EvalError);
	refused("a function prototype's constructor", () => Object.getPrototypeOf(fn).constructor("return 1"), EvalError);
}
await rejected("import", import("os"), "");
refused("deck is frozen", () => { deck.call = null; }, TypeError);
refused("deck.ui is frozen", () => { deck.ui.pick = null; }, TypeError);
refused("deck cannot be replaced", () => { globalThis.deck = null; }, TypeError);
let depth = 0;
refused("recursion", () => { (function down() { depth++; down(); })(); }, RangeError);
expect("recursion was real", depth > 100, true);

// ---- registration ----

const seen = [];
deck.on("tab.*", (event) => seen.push(["tab.*", event.n]));
deck.on("tab.opened", async (event) => { await null; seen.push(["tab.opened", event.n]); });
deck.on("session.idle", (event) => seen.push(["session.idle", event.n]));
deck.on("throws", () => { throw new TypeError("thrown on purpose"); });
deck.on("rejects", async () => { await null; throw new Error("rejected on purpose"); });
refused("an event mod.toml does not declare", () => deck.on("job.finished", () => {}), TypeError);
refused("a handler that is not a function", () => deck.on("tab.opened", 1), TypeError);
deck.action("aliased", (event) => {
	seen.push(["action", event.action_id]);
	const run = deck.exec("git", ["status", 1], { cwd: "/w", timeout_s: 9 });
	run.started.then((id) => seen.push(["started", id]));
	return run.then((end) => seen.push(["done", end.code, end.stdout]));
});
deck.action({ id: "own", title: "Own", subtitle: "Mine", handler() {} });

deck.on("check", async () => {
	expect("microtask order", order, ["sync", "micro 1", "micro 2", "micro 3"]);
	expect("events and actions", seen, [
		["tab.*", 1], ["tab.opened", 1], ["tab.*", 2], ["session.idle", 3],
		["action", "menu.two"], ["started", 41], ["done", 0, "out"],
	]);
	refused("deck.on after the load", () => deck.on("tab.opened", () => {}), TypeError);
	refused("deck.action after the load", () => deck.action("late", () => {}), TypeError);
	expect("deck.ui.pick", await deck.ui.pick({ prompt: "Which?", items: ["a", "b"] }), "b");
	expect("deck.ui.input", await deck.ui.input({ prompt: "Name?", placeholder: "x" }), null);
	await rejected("deck.toast refused", deck.toast("hello"), "refused");
	deck.log("logged", { a: 1 }, 2);
	deck.log(failures.length === 0 ? "conformance: ok" : `conformance: ${failures.join("; ")}`);
});

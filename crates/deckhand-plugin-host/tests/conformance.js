// The contract of a sandboxed Deckhand script, run as a plugin's worker by every engine that runs one: QuickJS-NG here
// (src/sandbox/tests.rs). An engine conforms when, with this file loaded as a module over src/sandbox/prelude.js:
//
// 1. The host answers host.call as the table below says, and records every command and log line.
//      state.get               {"reply":{"sessions":[{"session":"ses_1","name":"é ✓"}]}}
//      plugin.register_action  {"reply":{}}
//      plugin.exec             {"reply":{"exec":"exec_7","state":"queued"}}, and for "slow" exec_8
//      plugin.exec_status      {"reply":{"exec":"exec_8","state":"done","exit":{"signal":9}}}
//      plugin.prompt           by its question: "Which?" {"accepted":true,"value":"b"}; "Sure?" {"accepted":true};
//                              "Name?" {"accepted":false}; "Now?" the refusal busy; any other bad_arguments
//      plugin.store            {"reply":{"values":…}}: what `set` has without its nulls, or {"n":0} without a `set`
//      echo                    {"reply":<the command>}
//      anything else           {"refusal":{"code":"not_found","message":"There is none."}}
// 2. It dispatches, in this order, draining the job queue after the load and after each one:
//      tab.exited {"n":1}; tab.changed {"n":2}; core.tick {"n":3}; plugin.action {"action":"menu.two"} for the handler shared;
//      plugin.exec_done {"status":{"exec":"exec_7","state":"done","exit":{"code":4},"stdout":"out"}}; missed {}; check {}
// 3. No dispatch fails but these, each once, with an error holding the text:
//      throws {} "TypeError: thrown on purpose"; rejects {} "Error: rejected on purpose"
// 4. The last log line of `check` is "conformance: ok". Any other is what differs.
//
// The options are {mode: "worker", args: [], events: ["tab.*", "core.tick", "check", "throws", "rejects"], handlers: ["shared"]}.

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
async function rejected(what, promise, text, code) {
	try {
		await promise;
		failures.push(`${what}: not refused`);
	} catch (e) {
		if (!(e instanceof Error) || !String(e).includes(text) || e.code !== code) failures.push(`${what}: ${e} (${e.code})`);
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
const { type, ...echoed } = await deck.call({ type: "echo", ...value });
expect("JSON round trip", echoed, value);
expect("deck.state", (await deck.state()).sessions[0].name, "é ✓");
await rejected("a refused command", deck.call({ type: "nope" }), "Error: There is none.", "not_found");
await rejected("a command without a type", deck.call({}), "deck.call");
await rejected("a command that is not an object", deck.call("state.get"), "deck.call");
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
refused("deck.store is frozen", () => { deck.store.get = null; }, TypeError);
refused("deck cannot be replaced", () => { globalThis.deck = null; }, TypeError);
let depth = 0;
refused("recursion", () => { (function down() { depth++; down(); })(); }, RangeError);
expect("recursion was real", depth > 100, true);

// ---- registration ----

const seen = [];
deck.on("tab.*", (event) => seen.push(["tab.*", event.n]));
deck.on("tab.exited", async (event) => { await null; seen.push(["tab.exited", event.n]); });
deck.on("core.tick", (event) => seen.push(["core.tick", event.n]));
deck.on("missed", () => seen.push(["missed"]));
deck.on("throws", () => { throw new TypeError("thrown on purpose"); });
deck.on("rejects", async () => { await null; throw new Error("rejected on purpose"); });
refused("an event plugin.toml does not name", () => deck.on("job.finished", () => {}), TypeError);
refused("a handler that is not a function", () => deck.on("tab.exited", 1), TypeError);
deck.action("shared", (event) => {
	seen.push(["action", event.action]);
	const slow = deck.exec("slow");
	slow.then((end) => seen.push(["slow", end.exit.signal, end.code === undefined]));
	const run = deck.exec("git", ["status", 1], { cwd: "/w", timeout_s: 1.5, env: { A: "b" } });
	run.started.then((id) => seen.push(["started", id]));
	return run.then((end) => seen.push(["done", end.code, end.stdout]));
});
deck.action({ id: "own", title: "Own", subtitle: "Mine", handler() {} });
refused("an action plugin.toml does not have, without a title", () => deck.action("other", () => {}), TypeError);

deck.on("check", async () => {
	expect("microtask order", order, ["sync", "micro 1", "micro 2", "micro 3"]);
	expect("events and actions", seen, [
		["tab.*", 1], ["tab.exited", 1], ["tab.*", 2], ["core.tick", 3],
		["action", "menu.two"], ["started", "exec_7"], ["done", 4, "out"], ["missed"], ["slow", 9, true],
	]);
	refused("deck.on after the load", () => deck.on("tab.exited", () => {}), TypeError);
	refused("deck.action after the load", () => deck.action("late", () => {}), TypeError);

	expect("deck.ui.pick", await deck.ui.pick({ prompt: "Which?", items: ["a", "b"] }), "b");
	expect("deck.ui.confirm", await deck.ui.confirm("Sure?"), true);
	expect("deck.ui.input, closed", await deck.ui.input({ prompt: "Name?", placeholder: "x", timeout_ms: 9 }), null);
	expect("deck.ui.input while another question is open", await deck.ui.input("Now?"), null);
	await rejected("a prompt that is wrong", deck.ui.input("Else?"), "Error", "bad_arguments");
	await rejected("a choice of nothing", deck.ui.pick({ prompt: "Which?", items: [] }), "deck.ui.pick");

	expect("deck.store.get", await deck.store.get("n", "none"), { n: 0 });
	expect("deck.store.get of all", await deck.store.get(), { n: 0 });
	expect("deck.store.set", await deck.store.set({ a: [1], b: null, c: false }), { a: [1], c: false });
	for (const none of [NaN, undefined, () => {}, new Date(NaN)]) await rejected(`deck.store.set to ${none}`, deck.store.set({ a: none }), "deck.store.set");

	await deck.bar.set({ id: "b", text: "t", on: { all: true } }).catch(() => {});
	await deck.bar.remove("b", { session: "ses_1" }).catch(() => {});
	await deck.style.set({ on: { kind: "session", session: "ses_1" }, color: "red" }).catch(() => {});
	await deck.style.clear({ match: { kind: "file" } }).catch(() => {});
	await rejected("deck.toast refused", deck.toast(`hello\n${"x".repeat(600)}`), "There is none.", "not_found");
	deck.log("logged", { a: 1 }, 2);
	deck.log(failures.length === 0 ? "conformance: ok" : `conformance: ${failures.join("; ")}`);
});

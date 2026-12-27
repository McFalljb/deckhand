// Settings: browsers that are paired, whether machines are on, and which plugins of other machines may show a panel here.
// (What draws them: settings_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { changes, copied, core, cx, draw, escape, flip, focus, LATER, model, named, old, open, own, press, refuse, secrets, SEEN, settle, setUi, show, start, store, sure, timers, toasts, view } from "./settings_core";

const DAY = 86_400_000, NOW = Date.now();
const [BOX, MINI, GONE] = ["00000000000000a2", "00000000000000a3", "00000000000000a9"];
const [ONE, TWO, OLD] = ["1", "2", "3"].map((digit) => digit.repeat(64));
const PHONE = { device: "dev_1", name: "Phone", paired: NOW - 3 * DAY, seen: NOW - DAY, connected: true }, LAPTOP = { device: "dev_2", name: "", paired: NOW - DAY };
const WEB = { on: true, listening: true, browsers: [PHONE, LAPTOP], listen: { address: "127.0.0.1:7433" }, address: "http://studio:7433" };
const machine = (id: string, name: string, state = "online") => ({ machine: id, name, state, os: "linux", arch: "x86_64" });
const MACHINES = { here: { ...machine("00000000000000a1", "studio", "here"), os: "macOS" }, machines: [machine(BOX, "box"), machine(MINI, "mini", "offline")], order: [], recent: [], docks: [], recipes: [] };
const settings = (more: object = {}) => ({ ...SEEN.settings, web: WEB, ...more });
const begin = (views: object = {}) => start({ settings: settings(), workspaces: MACHINES, plugins: {}, ...views });
beforeEach(() => begin());

const texts = () => named("Text").map(({ args }) => args[0]);
const pills = () => named("StatusPill").map(({ args }) => args[1]);
const off = (id: string) => last(named("Button", id)[0], "disabled");
const rows = (start: string) => named("SettingRow").filter(({ args }) => args[0].startsWith(start)).map(({ args }) => args[1]);
const hint = (id: string) => last(named("SettingRow", id)[0], "description");
const question = () => named("ConfirmModal")[0]?.args as [unknown, string, string];
const web = async (more: object) => (show({ settings: { web: { ...WEB, ...more } } }), await settle());
const save = async (text: string) => {
  view.edits.web_listen.set_value(text);
  last(named("InlineEditRow", view.edits.web_listen)[0], "on_save")(text, cx);
  await settle();
};

// ---- a code ----

const CODE = "ABC-123", UNTIL = NOW + 300_000;
const reply = { code: CODE, until: UNTIL, address: "http://studio:7433" };
/** What the core does for `web.pair`: it says until when, and never the code. */
const pairs = (until = UNTIL, code = CODE) => core.on("web.pair", () => (show({ settings: { web: { ...WEB, pairing: until } } }), { ...reply, until, code }));
/** Whether the code is anywhere: on screen, or in what the panel or the window keeps. */
const kept = (code = CODE) => {
  const seen = new Set();
  return [draw(), view, store.getState()].map((one) => JSON.stringify(one, (_, value) => (typeof value === "object" && value ? (seen.has(value) ? undefined : (seen.add(value), value)) : value)).includes(code));
};
const HERE = [true, true, false], NOWHERE = [false, false, false];
async function shown() {
  await begin();
  await open("web");
  pairs();
  await press("web-pair-go");
  expect([kept(), timers.length]).toEqual([HERE, 1]);
}

describe("a pairing code", () => {
  test("is shown with where to type it and how long, and is copied as a secret", async () => {
    await shown();
    expect([texts().includes("http://studio:7433"), pills().includes("5:00 left"), changes()]).toEqual([true, true, [{ type: "web.pair" }]]);
    await press("web-pair-copy-code");
    expect([secrets, copied]).toEqual([[CODE], []]);
    await press("web-pair-copy-address");
    expect([secrets, copied]).toEqual([[CODE], ["http://studio:7433"]]);
    expect(JSON.stringify([changes(), old, toasts]).includes(CODE)).toBe(false);
  });

  test("goes when it is over: used, expired, replaced or taken back by the core, or web access is off", async () => {
    await shown();
    timers[0].run(); // a second on
    expect([kept(), timers.length]).toEqual([HERE, 1]);
    view.pairing.ends = Date.now();
    timers[0].run();
    expect([kept(), timers.length, texts().includes("The code has expired. Show a new one.")]).toEqual([NOWHERE, 0, true]);
    for (const [now, said] of [
      [{ browsers: [PHONE, LAPTOP, { device: "dev_3", name: "Tablet", paired: NOW }] }, "Tablet is paired. The code cannot be used again."],
      [{ on: false, listening: false }, "Web access is off, so the code no longer works."],
      [{}, "The code no longer works. Show a new one."], // five wrong tries, or the core was restarted
      [{ pairing: UNTIL + 1 }, "The code no longer works. Show a new one."], // somebody asked for another
    ] as const) {
      await shown();
      await web(now);
      expect([said, kept(), texts().includes(said)]).toEqual([said, NOWHERE, true]);
      timers[0]?.run();
      expect(timers).toEqual([]); // nothing counts any more
    }
  });

  test("goes with the page: whatever else is shown, and when Settings closes", async () => {
    for (const leave of [escape, () => press("web-pair-hide"), () => view.show("appearance", cx), () => view.turn(cx, { tab: 1 }), () => focus("settings:web_devices"), () => (setUi({ settings_open: false }), focus("")), () => setUi({ palette_open: true })]) {
      await shown();
      await leave();
      await settle();
      expect([String(leave), kept()]).toEqual([String(leave), NOWHERE]);
      await open("web");
      expect([String(leave), kept()]).toEqual([String(leave), NOWHERE]);
    }
  });

  test("that comes late is shown to nobody who did not wait for it", async () => {
    for (const [name, leave] of Object.entries({ stays: async () => {}, closes: escape, "opens it anew": async () => (await escape(), await open("web")), "another page": () => open("appearance"), "there and back": async () => (await open("appearance"), await open("web")) })) {
      await begin();
      await open("web");
      core.on("web.pair", () => LATER);
      await press("web-pair-go");
      expect(off("web-pair-go")).toBe(true); // one at a time
      await leave();
      show({ settings: { web: { ...WEB, pairing: UNTIL } } });
      core.finish(core.running("web.pair"), reply);
      await settle();
      expect([name, kept()]).toEqual([name, name === "stays" ? HERE : NOWHERE]);
    }
  });

  test("hidden while a new one is asked for, neither is shown", async () => {
    await shown();
    core.on("web.pair", () => LATER);
    await press("web-pair-go");
    await press("web-pair-hide");
    show({ settings: { web: { ...WEB, pairing: UNTIL + 5000 } } });
    core.finish(core.running("web.pair"), { ...reply, until: UNTIL + 5000, code: "XYZ-789" });
    await settle();
    expect([kept(), kept("XYZ-789"), view.pairing]).toEqual([NOWHERE, NOWHERE, null]);
    pairs(UNTIL + 9000);
    await press("web-pair-go"); // and one that is asked for after that is
    expect(kept()).toEqual(HERE);
  });

  test("is gone at once when Settings closes, also when it is opened again before anything else", async () => {
    await shown();
    setUi({ palette_open: true });
    expect([view.up, view.pairing, timers]).toEqual([false, null, []]);
    setUi({ palette_open: false, settings_open: false });
    setUi({ settings_open: true });
    expect([view.up, view.pairing, kept()]).toEqual([true, null, NOWHERE]);
    await settle();
    expect([kept(), timers]).toEqual([NOWHERE, []]);
  });

  test("a new one takes the place of the last, and a refusal is said", async () => {
    await shown();
    pairs(UNTIL + 5000, "XYZ-789");
    await press("web-pair-go");
    expect([kept(), kept("XYZ-789")]).toEqual([NOWHERE, HERE]);
    await begin();
    await open("web");
    core.on("web.pair", () => refuse("busy", "Not now."));
    await press("web-pair-go");
    expect([toasts, view.pairing]).toEqual([[["Not now.", "danger"]], null]);
  });
});

// ---- the browsers, and where it listens ----

describe("web access", () => {
  test("each browser is there with when it was here, and is revoked once the user says so", async () => {
    await open("web");
    expect([rows("device-"), pills()]).toEqual([["Phone", "A browser"], ["Listening", "Connected"]]);
    expect(hint("device-dev_1")).toBe(`Paired ${model.when(PHONE.paired / 1000)} · Last seen ${model.when(PHONE.seen / 1000)}`);
    expect(hint("device-dev_2")).toEndWith("Last seen never");
    await press("device-dev_1-revoke");
    expect([question()[1], changes()]).toEqual(["Revoke Phone?", []]);
    await sure();
    expect(changes()).toEqual([{ type: "web.revoke", device: "dev_1" }]);
    await web({ browsers: [] });
    expect(texts()).toContain("None. A browser is here once it is paired.");
    await web({ browsers: [{ ...PHONE, this_one: true }] });
    expect(pills()).toContain("This browser");
  });

  test("the switch, and an address that can be one: any other stays what it was", async () => {
    await open("web");
    await flip("web_access", false);
    const good = ["0.0.0.0:80", "[::1]:7433", "[::]:7433", "[2001:db8::1]:7433", "[1:2:3:4:5:6:7:8]:1", "[1:2:3:4:5:6:7::]:1", "[::ffff:127.0.0.1]:65535"];
    for (const text of [...good.map((one) => ` ${one} `), ""]) await save(text);
    expect(changes()).toEqual([{ type: "web.set_access", on: false }, ...good.map((address) => ({ type: "web.set_listen", at: { address } })), { type: "web.set_listen", at: { all_interfaces: true } }]);
    await open("web");
    for (const text of ["localhost:80", "7433", "1.2.3.4", "1.2.3.400:80", "1.2.3.4:0", "1.2.3.4:65536", "http://1.2.3.4:80", "01.2.3.4:80", "1.2.3:80", "[dead]:7433", "[]:80", "[:::]:80", "[1::2::3]:80", "[1:2:3:4:5:6:7]:80", "[1:2:3:4:5:6:7:8:9]:80", "[1:2:3:4::5:6:7:8]:80", "[12345::1]:80", "[1.2.3.4::]:80", "[::1.2.3.400]:80", "[::1]", "[::1]:0", "::1:80"]) {
      await save(text);
      expect([text, changes(), toasts.length, view.edits.web_listen.value()]).toEqual([text, [], 1, "127.0.0.1:7433"]);
      toasts.length = 0;
    }
    await web({ listen: { all_interfaces: true } });
    expect([view.edits.web_listen.value(), texts().includes("It listens on every network this Mac is on.")]).toEqual(["", true]);
  });

  test("an address that cannot be sent by the time it is saved is not shown as if it were", async () => {
    for (const hold of [() => setUi({ core: { state: "reconnecting" } }), () => show({ actions: { can: [] } }), () => (core.on("web.set_access", () => LATER), view.do(cx, { type: "web.set_access", on: true }))]) {
      await begin();
      await open("web");
      const [row] = named("InlineEditRow", view.edits.web_listen);
      hold();
      await settle();
      view.edits.web_listen.set_value("0.0.0.0:80");
      last(row, "on_save")("0.0.0.0:80", cx);
      expect([view.edits.web_listen.value(), changes().filter(({ type }) => type === "web.set_listen"), toasts]).toEqual(["127.0.0.1:7433", [], []]);
    }
  });

  test("says how it is: off, starting, listening, or why it could not", async () => {
    await open("web");
    for (const [now, state, ready] of [[{ on: false, listening: false }, "Off", false], [{ listening: false }, "Starting…", false], [{ listening: false, problem: "The port is taken." }, "Could not start", false], [{}, "Listening", true]] as const) {
      await web({ browsers: [], ...now });
      expect([pills(), off("web-pair-go"), texts().includes("The port is taken.")]).toEqual([[state], !ready, state === "Could not start"]);
    }
  });
});

// ---- machines ----

test("whether machines are on, and how many there are; they have a window of their own", async () => {
  await open("web/Machines");
  expect(hint("machines")).toBe("2 machines.");
  await flip("remote_machines", false);
  await flip("machines_reachable", true);
  expect(changes()).toEqual([{ type: "machine.set_enabled", on: false }, { type: "machine.set_reachable", on: true }]);
  show({ settings: { machines_on: false } });
  await settle();
  expect(hint("machines")).toBe("2 machines. Off, so Deckhand connects to none of them.");
  await press("machines-show");
  expect([view.shell.is_open(), store.getState().ui.machines_open]).toEqual([false, true]);
});

// ---- the panels of other machines' plugins ----

const adds = (...kinds: string[]) => ({ actions: [], events: [], panes: kinds.map((kind) => ({ id: kind, kind, title: "Board" })), link_handlers: [], services: [] });
const remotely = (id: string, approved: string | undefined, more: object = {}) => ({ [id]: { about: { plugin: id, name: "Board", version: "1.2", state: "running", package: approved ?? ONE, ...(approved && { approved }), capabilities: [], errors: 0, adds: adds("panel"), ...more }, shown: { bars: [], styles: [], actions: [] }, data: {} } });
const given = (machine: string, plugin: string, hash: string) => ({ machine, plugin, package: hash, at: NOW - DAY });
const on = (id: string, plugin: string, hash: string) => `panel-${id}-${plugin}-${hash.slice(0, 12)}`;
const remote = async (plugins: object, ...remote_panels: object[]) => (await begin({ plugins, settings: settings({ remote_panels }) }), await open("web/Machines"));
const inRow = (id: string) => all(named("SettingRow", id)[0].args[2]).filter(({ component }) => ["Button", "StatusPill"].includes(component)).map(({ component, args }) => (component === "Button" ? args[0].replace(`${id}-`, "") : args[1]));

describe("a panel of another machine's plugin", () => {
  test("is approved for one machine, one plugin and one version: another of any of them is not", async () => {
    await remote({ ...remotely(`board@${BOX}`, ONE), ...remotely(`board@${MINI}`, ONE), ...remotely(`chart@${BOX}`, ONE), ...remotely(`list@${BOX}`, TWO) }, given(BOX, `board@${BOX}`, ONE), given(BOX, `list@${BOX}`, OLD));
    expect([on(BOX, "board", ONE), on(MINI, "board", ONE), on(BOX, "chart", ONE), on(BOX, "list", TWO), on(BOX, "list", OLD)].map(inRow)).toEqual([
      ["Shown here", "back"], ["Not shown here", "review"], ["Not shown here", "review"], ["Another version", "review"], ["Not running there", "back"],
    ]);
    expect(hint(on(MINI, "board", ONE))).toBe("mini · v1.2 · 111111111111");
  });

  test("the window is asked to ask about just that version, in the click; the panel never approves", async () => {
    await remote(remotely(`board@${BOX}`, ONE, { package: TWO, state: "waiting_for_review" })); // (its edit is none until it is approved there)
    own.answers.review_remote_panel = { end: "ok", reply: {} };
    expect(rows("panel-")).toEqual(["Board"]);
    last(named("Button", `${on(BOX, "board", ONE)}-review`)[0], "on_click")({}, cx);
    expect(old).toEqual([{ type: "review_remote_panel", machine: BOX, plugin: "board", package: ONE }]); // before anything is waited for
    await settle();
    expect([changes(), toasts]).toEqual([[], []]);
    for (const [answer, said] of [[{ end: "refused", refusal: { code: "unsupported", message: "It changed." } }, "It changed."], [{ end: "refused", refusal: { code: "not_now", message: "" } }, "Deckhand could not ask that"]] as const) {
      own.answers.review_remote_panel = answer;
      toasts.length = 0;
      await press(`${on(BOX, "board", ONE)}-review`);
      expect([toasts, view.sending]).toEqual([[[said, "danger"]], 0]);
    }
  });

  test("is taken back by its package, and the question names each machine where that ends", async () => {
    await remote(remotely(`board@${BOX}`, ONE), given(BOX, `board@${BOX}`, ONE), given(MINI, `board@${MINI}`, ONE), given(GONE, `list@${GONE}`, TWO));
    await press(`${on(BOX, "board", ONE)}-back`);
    expect([question()[1], question()[2].includes("board of box, board of mini"), question()[2].includes("list"), changes()]).toEqual(["Stop showing Board here?", true, false, []]);
    await sure();
    expect(changes()).toEqual([{ type: "plugin.revoke_remote_panel", package: ONE }]);
    expect(hint(on(GONE, "list", TWO))).toStartWith(`a machine that is gone (${GONE})`);
  });

  test("only what draws one there is listed; none, and not read yet, are said", async () => {
    await remote({ ...remotely("own", ONE), ...remotely(`new@${BOX}`, undefined), ...remotely(`plain@${BOX}`, ONE, { adds: adds() }), ...remotely(`bare@${BOX}`, ONE, { adds: undefined }), ...remotely(`top@${BOX}`, ONE, { adds: adds("terminal") }), ...remotely(`gone@${BOX}`, ONE, { archived: true }) });
    expect([rows("panel-"), texts().some((text) => text.startsWith("None. A plugin that runs on another machine"))]).toEqual([[], true]);
    await remote({ ...remotely(`both@${BOX}`, ONE, { adds: adds("terminal", "panel") }) });
    expect(rows("panel-")).toEqual(["Board"]);
    await begin({ plugins: undefined, settings: settings({ remote_panels: [given(BOX, `board@${BOX}`, ONE)] }) }); // (whether it runs there is not known)
    await open("web/Machines");
    expect([rows("panel-"), pills(), texts().includes("Not read yet")]).toEqual([[], [], true]);
  });
});

// ---- what holds for all of it ----

/** All that would change something, each with whether it can be pressed. */
const controls = () => draw().filter((one) => (one.component === "Switch" || (one.component === "Button" && /revoke|pair-go|back|review/.test(one.args[0])))).map((one) => [one.args[0], last(one, "disabled") !== true] as const);
const FULL = () => ({ plugins: remotely(`board@${BOX}`, ONE), settings: settings({ remote_panels: [given(MINI, `board@${MINI}`, TWO)] }) });

test("before it is read nothing is claimed; offline, while something is sent and where the core does not take it nothing can be pressed", async () => {
  await start(Object.fromEntries(Object.keys(SEEN).map((name) => [name, undefined])));
  for (const [scene, unread] of [["web/Web access", 4], ["web/Machines", 4]] as const) {
    await open(scene);
    expect([scene, controls().filter(([, can]) => can), named("InlineEditRow"), texts().some((text) => /^None/.test(text))]).toEqual([scene, [], [], false]);
    expect([scene, [...texts(), ...pills(), ...named("SettingRow").map((one) => last(one, "description") ?? "")].filter((text) => text.startsWith("Not read yet")).length]).toEqual([scene, unread]);
  }
  for (const [name, hold] of [
    ["offline", () => setUi({ core: { state: "reconnecting" } })],
    ["not allowed", () => show({ actions: { can: ["view.focus"] } })],
    ["busy", async () => (core.on("web.set_access", () => LATER), view.do(cx, { type: "web.set_access", on: true }))],
  ] as const) {
    for (const scene of ["web/Web access", "web/Machines"]) {
      await begin(FULL());
      await open(scene);
      expect([name, controls().filter(([, can]) => !can)]).toEqual([name, []]);
      await hold();
      await settle();
      expect([name, controls().length > 1, controls().filter(([, can]) => can), named("InlineEditRow")]).toEqual([name, true, [], []]);
      if (name === "busy") core.finish(core.running("web.set_access"), {});
      await settle();
    }
  }
});

test("a yes that comes when it cannot be sent any more sends nothing", async () => {
  for (const [scene, id] of [["web/Web access", "device-dev_1-revoke"], ["web/Machines", `${on(MINI, "board", TWO)}-back`]]) {
    for (const hold of [() => setUi({ core: { state: "reconnecting" } }), () => show({ actions: { can: [] } })]) {
      await begin(FULL());
      await open(scene);
      await press(id);
      await hold();
      await settle();
      await sure();
      expect([id, changes(), toasts]).toEqual([id, [], []]);
    }
  }
});

test("whatever is looked for is marked on its page", async () => {
  await begin(FULL());
  const found = model.index().filter(({ id, place }: any) => id && place.startsWith("web"));
  expect(found.length).toBeGreaterThanOrEqual(7);
  for (const { id } of found) {
    for (const web of [WEB, { ...WEB, browsers: [] }]) {
      show({ settings: { web } });
      await open();
      view.visit(id);
      await settle();
      expect([id, named("Row").filter((one) => last(one, "label") === "The setting you looked for").length]).toEqual([id, 1]);
    }
  }
});

test("whatever is pressed is a command the core takes", async () => {
  const types = new Set<string>();
  for (const scene of ["web/Web access", "web/Machines"]) {
    await begin(FULL());
    await open(scene);
    for (const [id] of controls()) {
      await begin(FULL());
      pairs();
      own.answers.review_remote_panel = { end: "ok", reply: {} };
      await open(scene);
      if (named("Switch", id).length) await flip(id.replace("-switch", ""), false);
      else await press(id);
      if (view.sure.is_open()) await sure();
      for (const { type } of [...changes(), ...old]) types.add(type); // (`settle` fails for one the core does not know)
    }
  }
  expect([...types].sort()).toEqual(["machine.set_enabled", "machine.set_reachable", "plugin.revoke_remote_panel", "review_remote_panel", "web.pair", "web.revoke", "web.set_access"]);
});

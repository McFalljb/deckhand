// The dialog of the machines. (What it is drawn on: modals_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { last } from "./load";
import { at, button, cards, change, core, cx, draw, escape, focus, forget, LATER, named, nothings, OFF, ON, open, opened, panel, press, pressable, refuse, sent, settled, setUi, show, submit, texts, toasts, top } from "./modals_core";

const id = (n: number) => `00000000000000b${n}`;
const row = (n: number, name: string, state: string, more: object = {}) => ({ machine: id(n), name, state, os: "linux", arch: "x86_64", ...more });
const ROWS = [
  row(1, "box", "online", { address: "me@box", version: "2.0.0", core: "run-1" }), row(2, "mini", "offline", { address: "mini", os: "macOS", arch: "arm64", problem: "It did not answer", said: "ssh: timed out" }),
  row(3, "far", "needs_login", { address: "me@far" }), row(4, "new", "not_installed"), row(5, "keyed", "refused", { address: "me@keyed", problem: "Its key is not the one it had" }),
  row(6, "old", "needs_update", { can_update: true }), row(7, "theirs", "needs_update", { can_update: false }), row(8, "busy", "updating", { core: "run-8", doing: "Copying…" }), row(9, "late", "stale"),
];
const FAR = Object.fromEntries([60, 61].map((n) => [at(`ses_${n}`, id(1)), { session: at(`ses_${n}`, id(1)), title: "There", placement: "host", tabs: [], created: 1, unsent_comments: 0, mark: "quiet", unseen: false, missing: false, hidden: false }]));
const page = () => panel.pages.machines;
const having = (rows: object[], edit = (_: any) => {}) => opened("machines", (v) => ((v.workspaces.machines = rows), Object.assign(v.sessions, FAR), edit(v)));
beforeEach(() => having(ROWS));

const act = (n: number) => `machines-act-${id(n)}`;
const can = (id: string) => Boolean(button(id) && pressable(button(id)));
const fields = () => named("Input").map((one) => last(one, "label")).filter((label) => /^(Address|Name)$/.test(label));
/** The question on screen, and the user's yes to it. */
const question = () => named("ConfirmModal").filter((one) => one.args[0].is_open()).map((one) => one.args.slice(1) as string[])[0];
async function yes() {
  const asked = named("ConfirmModal").find((one) => one.args[0].is_open())!;
  asked.args[0].commit();
  last(asked, "on_confirm")(cx);
  await settled();
}
const COMMAND = (type: string, n: number, more: object = {}) => ({ type, machine: id(n), ...more });

describe("the machines", () => {
  test("are each listed with how they are, and how many sessions run there", () => {
    expect(named("StatusPill").map((one) => one.args)).toEqual([
      ["success", "Online"], ["neutral", "Offline"], ["warning", "Needs you to log in"], ["warning", "Not installed"], ["danger", "Refused"], ["warning", "Needs an update"], ["warning", "Needs an update"], ["info", "Copying…"], ["warning", "Not answering"],
    ]);
    expect(texts()).toEqual(expect.arrayContaining(["me@box · Deckhand 2.0.0 · Linux x86_64 · 2 sessions", "mini · macOS arm64", "It did not answer", "ssh: timed out", "Update Deckhand on that machine: this one did not install it there."]));
  });

  test("each button sends its command, and the window stays", async () => {
    for (const [press_, request] of [
      [act(2), COMMAND("machine.connect", 2)], [act(5), COMMAND("machine.connect", 5)], [act(9), COMMAND("machine.connect", 9)], [act(6), COMMAND("machine.update", 6)], [act(8), COMMAND("machine.update", 8, { cancel: true })],
      [`machines-again-${id(3)}`, COMMAND("machine.connect", 3)], [`machines-remove-${id(1)}`, COMMAND("machine.remove", 1)],
    ] as const) {
      await having(ROWS);
      await press(press_);
      expect([press_, sent, open(), question()]).toEqual([press_, [request], ["Machines"], undefined]);
    }
    expect([act(1), act(7), `machines-again-${id(2)}`, `machines-repair-${id(1)}`].map(button)).toEqual([undefined, undefined, undefined, undefined]);
    expect(can(`machines-page-${id(2)}`)).toBe(false); // it is off
    await having([row(1, "box", "online", { can_update: true }), row(8, "busy", "updating")]);
    expect(last(button(act(1)), "label")).toBe("Update");
    await press(act(8)); // over ssh, for nothing else is linked
    expect(sent).toEqual([COMMAND("machine.repair", 8, { cancel: true })]);
  });

  test("a changed key is never taken without a yes to that: whatever pairs a machine again asks first, and says so", async () => {
    for (const [n, button_, address] of [[2, `machines-repair-${id(2)}`, "mini"], [3, act(3), "me@far"], [4, act(4), "new"], [5, `machines-repair-${id(5)}`, "me@keyed"], [6, `machines-repair-${id(6)}`, "old"], [7, `machines-repair-${id(7)}`, "theirs"], [9, `machines-repair-${id(9)}`, "late"]] as const) {
      await having(ROWS);
      await press(button_);
      const { name, state } = ROWS[n - 1];
      const [title, message] = question();
      expect([n, sent, title]).toEqual([n, [], `Pair ${name} again and replace its key?`]);
      expect([n, message.includes(address), message.includes("trusts the key that computer shows now"), message.includes("Its key may have changed: then this can be another computer")]).toEqual([n, true, true, state === "refused"]);
      named("ConfirmModal")[0].args[0].dismiss(); // no
      await settled();
      expect([n, sent, question(), open()]).toEqual([n, [], undefined, ["Machines"]]);
      await press(button_);
      await yes();
      expect([n, sent, open()]).toEqual([n, [COMMAND("machine.repair", n)], state === "needs_login" ? [] : ["Machines"]]); // (it logs in in a tab, which this would be over)
    }
  });

  test("that question goes by how the machine is by then, and with the window", async () => {
    await press(`machines-repair-${id(2)}`);
    await change((v) => (v.workspaces.machines[1].state = "refused"));
    expect(question()[1]).toContain("Its key may have changed");
    await change((v) => (v.workspaces.machines = v.workspaces.machines.filter(({ machine }: any) => machine !== id(2))));
    expect([question(), page().sure.is_open(), page().repairing, open()]).toEqual([undefined, false, "", ["Machines"]]);
    // a second invalidated repair prompt in the same mounted panel without an intervening store update still closes
    await press(`machines-repair-${id(5)}`);
    await change((v) => (v.settings.machines_on = false));
    expect([question(), page().sure.is_open(), page().repairing, nothings()]).toEqual([undefined, false, "", ["Machines are off"]]);
    await change((v) => (v.settings.machines_on = true));
    expect([question(), page().sure.is_open()]).toEqual([undefined, false]); // (it is not asked again by itself)
    await having(ROWS);
    await press(`machines-repair-${id(2)}`);
    setUi({ machines_open: null }); // by somebody else
    setUi({ machines_open: true });
    await settled();
    expect([question(), sent]).toEqual([undefined, []]);
    // a yes when it cannot be sent any more is none
    for (const hold of [() => setUi(OFF), () => change((v) => (v.actions = { can: ["machine.connect"] }))]) {
      await having(ROWS);
      await press(`machines-repair-${id(2)}`);
      await hold();
      await settled();
      await yes();
      expect([sent, toasts]).toEqual([[], []]);
    }
  });

  test("a login that is done leaves the form alone: what is typed there, and one that was opened since", async () => {
    const type = (text: string) => page().target.set_value(text);
    const opens = () => press("machines-add");
    for (const [name, before, since, stays] of [
      ["nothing", () => {}, () => {}, false], ["empty all along", opens, () => {}, false], ["typed since", () => {}, async () => (await opens(), type("me@nuc")), true],
      ["opened since", () => {}, opens, true], ["typed in the one there was", opens, () => type("me@nuc"), true], ["typed before", async () => (await opens(), type("me@nuc")), () => {}, true],
    ] as const) {
      await having(ROWS);
      core.on("machine.repair", () => LATER);
      await before();
      await press(act(3));
      await yes();
      await since();
      const typed = page().target.value();
      core.finish(core.running("machine.repair"), {});
      await settled();
      expect([name, open(), page().target.value(), toasts]).toEqual([name, stays ? ["Machines"] : [], typed, []]);
    }
  });

  test("one thing at a time is sent for a machine; what runs there can be cancelled, and the others wait for nothing", async () => {
    core.on("machine.connect", () => LATER);
    await press(act(2));
    expect([act(2), `machines-repair-${id(2)}`, `machines-remove-${id(2)}`, act(9)].map(can)).toEqual([false, false, false, true]);
    await change((v) => (v.workspaces.machines[1].state = "updating"));
    expect(can(act(2))).toBe(true);
    await change((v) => (v.workspaces.machines[1].state = "offline"));
    core.finish(core.running("machine.connect"), refuse("busy", "Not now."));
    await settled();
    expect([toasts, can(act(2))]).toEqual([["Not now."], true]);
  });

  test("a name is changed over it; a page that opens closes it, one that does not leaves both", async () => {
    const ask = () => page().ask;
    await press(`machines-rename-${id(1)}`);
    ask().field.set_value("crate");
    await submit();
    expect([sent, open()]).toEqual([[COMMAND("machine.rename", 1, { name: "crate" })], ["Machines"]]);
    forget();
    await press(`machines-page-${id(1)}`);
    ask().field.set_value("http://box:3000"); // no port of that machine
    await submit();
    expect([sent, texts().includes("Enter a port from 1 to 65535, and a path after it if you want one."), open()]).toEqual([[], true, ["Machines", "Open web page on box"]]);
    core.on("machine.open_page", () => refuse("unreachable", "Nothing listens there."));
    ask().field.set_value("3000/docs");
    await submit();
    expect([sent, texts().includes("Nothing listens there."), open()]).toEqual([[COMMAND("machine.open_page", 1, { port: 3000, path: "/docs" })], true, ["Machines", "Open web page on box"]]);
    core.on("machine.open_page", () => ({ tab: "tab_10", session: "ses_1" }));
    ask().field.set_value("3000");
    await submit();
    expect([sent.at(-1), open()]).toEqual([COMMAND("machine.open_page", 1, { port: 3000 }), []]);
  });

  test("a page that opens after the window was closed does not close the next one", async () => {
    core.on("machine.open_page", () => LATER);
    await press(`machines-page-${id(1)}`);
    page().ask.field.set_value("3000");
    await submit();
    setUi({ machines_open: null });
    await settled();
    setUi({ machines_open: true });
    core.finish(core.running("machine.open_page"), { tab: "tab_10", session: "ses_1" });
    await settled();
    expect(open()).toEqual(["Machines"]);
  });
});

describe("one more", () => {
  const pairs = (reply: any) => core.on("machine.pair", () => reply);
  const type = (target: string, name = "") => (page().target.set_value(target), page().name.set_value(name));

  test("Cancel, close and opening a page ask before clearing a draft; Keep editing retains both fields", async () => {
    for (const button of ["machines-cancel", "machines-close", `machines-page-${id(1)}`]) {
      await having(ROWS);
      await press("machines-add");
      type("me@nuc", "Nook");
      core.on("machine.open_page", () => ({ tab: "tab_10", session: "ses_1" }));
      await press(button);
      if (button.startsWith("machines-page-")) {
        page().ask.field.set_value("3000");
        await submit();
      }
      expect(question()?.[0]).toBe("Discard changes?");
      const ask = named("ConfirmModal").find((one) => one.args[0].is_open())!;
      expect(last(ask, "cancel_label")).toBe("Keep editing");
      ask.args[0].dismiss();
      await settled();
      expect([open(), page().target.value(), page().name.value()]).toEqual([["Machines"], "me@nuc", "Nook"]);
      await press("machines-close");
      await yes();
      expect([open(), page().target.value(), page().name.value()]).toEqual([[], "", ""]);
    }
  });

  test("is added right there: once, and refused it stays with the reason", async () => {
    expect(fields()).toEqual([]);
    await press("machines-add");
    expect([page().target.focused > 0, last(top(), "submit_disabled"), page().modal.dirty]).toEqual([true, true, false]);
    type(" me@nuc ");
    expect(page().modal.dirty).toBe(true); // so that what is typed is asked about before it is lost
    pairs(LATER);
    await submit(); // Enter
    expect(last(top(), "submit_disabled")).toBe(true);
    core.finish(core.running("machine.pair"), refuse("conflict", "me@nuc is one of your machines."));
    await settled();
    expect([sent, toasts, texts().includes("me@nuc is one of your machines."), page().target.value()]).toEqual([[{ type: "machine.pair", target: "me@nuc" }], [], true, " me@nuc "]);
    type("me@nuc", "Nook");
    expect(texts()).not.toContain("me@nuc is one of your machines.");
    pairs({ machine: id(1) });
    forget();
    await press("machines-add-go");
    expect([sent, fields(), page().target.value(), page().modal.dirty, open()]).toEqual([[{ type: "machine.pair", target: "me@nuc", name: "Nook" }], [], "", false, ["Machines"]]);
  });

  test("where ssh asks for something, its tab is shown and this is out of the way", async () => {
    pairs({ machine: id(1), tab: "tab_80" });
    await press("machines-add");
    type("me@nuc");
    await submit();
    expect([sent.at(-1), open()]).toEqual([{ type: "tab.focus", tab: "tab_80" }, []]);
  });

  test("an answer that comes after its form was left, closed or changed does nothing to what is typed since", async () => {
    for (const [leave, kept] of [[async () => (await press("machines-cancel"), await yes()), false], [async () => (await escape(), setUi({ machines_open: true })), false], [async () => {}, true]] as const) {
      for (const said of [{ machine: id(1), tab: "tab_80" }, refuse("unreachable", "No such host.")]) {
        await having(ROWS);
        pairs(LATER);
        await press("machines-add");
        type("me@one");
        await submit();
        await leave();
        await settled();
        if (!kept) {
          expect(fields()).toEqual([]);
          await press("machines-add");
          expect(page().target.value()).toBe("");
        }
        const since = kept ? "me@two" : "me@one"; // (in another form the same is another draft, too)
        type(since);
        forget();
        core.finish(core.running("machine.pair"), said as any);
        await settled();
        const failed = !("machine" in said);
        expect([page().target.value(), fields().length, last(top(), "submit_disabled"), sent, texts().includes("No such host."), toasts]).toEqual([since, 2, false, [], false, failed ? ["No such host."] : []]);
      }
    }
  });

  test("the action to add one opens the form, also when the window is there already", async () => {
    for (const before of [() => {}, () => focus("settings:machines"), () => setUi({ machines_open: true })]) {
      await show();
      await before();
      await focus("settings:machine_add");
      expect([open(), fields().length, page().target.focused > 0]).toEqual([["Machines"], 2, true]);
      await escape();
      expect([open(), sent]).toEqual([[], [{ type: "view.focus", widget: "" }]]);
    }
  });

  test("without any the form is there, with nothing to cancel it for", async () => {
    await having([]);
    expect([fields().length, page().target.focused, button("machines-cancel"), button("machines-add"), cards()]).toEqual([2, 1, undefined, undefined, ["Add your first machine"]]);
  });

  test("offline or not allowed the form keeps what is typed, and sends nothing", async () => {
    for (const hold of [() => setUi(OFF), () => change((v) => (v.actions = { can: ["machine.connect"] }))]) {
      await having(ROWS);
      await press("machines-add");
      type("me@nuc");
      await hold();
      await settled();
      expect([can("machines-add-go"), last(top(), "submit_disabled")]).toEqual([false, true]);
      last(top(), "on_submit")(cx); // (Enter, before it was drawn again)
      await settled();
      expect([sent, page().target.value(), page().form.sending]).toEqual([[], "me@nuc", false]);
      setUi(ON);
      await change((v) => (v.actions = { can: ["machine.pair"] }));
      pairs({ machine: id(1) });
      await submit();
      expect(sent).toEqual([{ type: "machine.pair", target: "me@nuc" }]);
    }
  });
});

describe("while machines are off", () => {
  const off = (v: any) => (v.settings.machines_on = false);

  test("they are kept and can be turned on here; none is acted on, and none is added", async () => {
    await having(ROWS, off);
    expect([cards(), draw().filter(pressable).map((one) => one.args[0])]).toEqual([["Kept · 9"], ["machines-close", "machines-on"]]);
    expect(last(top(), "submit_disabled")).toBe(true);
    await press("machines-on");
    expect(sent).toEqual([{ type: "machine.set_enabled", on: true }]);
    await change((v) => (v.settings.machines_on = true));
    expect(can(act(2))).toBe(true);
  });

  test("turned on, the form for a first one has the keyboard; not in a window that was closed since", async () => {
    for (const [leave, focused, adding] of [[async () => {}, 1, true], [escape, 0, false], [async () => (await escape(), setUi({ machines_open: true })), 0, false]] as const) {
      await having([], off);
      core.on("machine.set_enabled", () => LATER);
      await press("machines-on");
      expect(can("machines-on")).toBe(false);
      await leave();
      await settled();
      const before = page().target.focused;
      await change((v) => (v.settings.machines_on = true));
      core.finish(core.running("machine.set_enabled"), {});
      await settled();
      expect([page().target.focused - before, page().adding]).toEqual([focused, adding]);
    }
  });
});

test("not read yet is neither off nor none, and only what the core takes can be pressed", async () => {
  for (const gone of ["settings", "workspaces"]) {
    await opened("machines", (v) => delete v[gone]);
    expect([gone, nothings(), fields(), draw().filter(pressable).map((one) => one.args[0])]).toEqual([gone, ["Loading machines…"], [], ["machines-close"]]);
  }
  await having(ROWS, (v) => (v.actions = { can: ["machine.rename", "view.focus"] }));
  expect(draw().filter(pressable).map((one) => one.args[0]).filter((id) => !id.startsWith("machines-rename-"))).toEqual(["machines-close"]);
});

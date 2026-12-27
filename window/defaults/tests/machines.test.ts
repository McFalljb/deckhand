// The dialog of the machines. (What draws them: modals.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { act, answers, button, cards, change, draw, escape, flags, focus, named, open, opened, panel, press, pressable, sent, session, settled, setUi, show, submit, texts, toasts, top } from "./modals";
import { last } from "./load";
// ---- the machines ----

describe("the machines", () => {
  beforeEach(() => opened("machines"));
  const page = () => panel.pages.machines;
  /** Of the form, while it is there. */
  const fields = () => named("Input").map((one) => last(one, "label")).filter((label) => /^(Address|Name)$/.test(label));
  const off = (v: any) => (v.settings.machines.enabled = v.workspaces.machines_enabled = false);

  test("are each listed with how they are, and how many sessions run there", () => {
    expect(named("StatusPill").map((one) => one.args)).toEqual([["success", "Online"], ["neutral", "Offline"], ["warning", "Needs you to log in"], ["info", "Installing…"]]);
    expect(texts()).toEqual(expect.arrayContaining(["me@box · Deckhand 0.31.3 · Linux x86_64 · 1 session", "It did not answer", "ssh: timed out"]));
  });

  test("each button sends its command, and only what goes to a tab closes the window", async () => {
    for (const [id, request, stays] of [
      ["machines-act-8", { type: "machine_connect", no: 8 }, true],
      ["machines-act-10", { type: "machine_install", no: 10, cancel: true }, true],
      ["machines-again-9", { type: "machine_connect", no: 9 }, true],
      ["machines-remove-7", { type: "machine_remove", no: 7 }, true],
      ["machines-act-9", { type: "machine_login", no: 9 }, false],
    ] as const) {
      await opened("machines");
      press(id);
      await settled();
      expect([sent, open()]).toEqual([[request], stays ? ["Machines"] : []]);
    }
    await opened("machines");
    expect(["machines-act-7", "machines-again-7", "machines-again-8", "machines-again-10"].map(button)).toEqual([undefined, undefined, undefined, undefined]);
    expect(pressable(button("machines-page-8"))).toBe(false); // it is off
    change((v) => (v.workspaces.allowed = { machine_connect: false, machine_add: false }));
    expect([pressable(button("machines-act-8")), pressable(button("machines-add"))]).toEqual([false, false]);
  });

  test("a name is changed over it; a page that opens closes it, one that does not leaves both", async () => {
    press("machines-rename-7");
    page().prompt.field.set_value("crate");
    submit();
    await settled();
    expect([sent.splice(0), open()]).toEqual([[{ type: "machine_rename", no: 7, name: "crate" }], ["Machines"]]);
    press("machines-page-7");
    page().prompt.field.set_value("3000/docs");
    answers.machine_open_page = { ok: false, error: "nothing listens there" };
    submit();
    await settled();
    expect([sent.splice(0), toasts, open()]).toEqual([[{ type: "machine_open_page", no: 7, port: 3000, path: "/docs" }], ["nothing listens there"], ["Machines", "Open web page on box"]]);
    delete answers.machine_open_page;
    submit();
    await settled();
    expect([open(), flags()]).toEqual([[], []]);
  });

  test("one is added right there: once, and refused it stays with the reason", async () => {
    expect(fields()).toEqual([]);
    press("machines-add");
    expect([page().target.focused > 0, last(top(), "submit_disabled")]).toEqual([true, true]);
    expect(page().modal.dirty).toBe(false);
    page().target.set_value(" me@nuc ");
    expect(page().modal.dirty).toBe(true); // so that what is typed is asked about before it is lost
    answers.machine_add = { ok: false, error: "me@nuc is already in your machines" };
    submit(); // Enter
    expect(last(top(), "submit_disabled")).toBe(true);
    await settled();
    expect([sent.splice(0), toasts, texts().includes("me@nuc is already in your machines"), page().target.value()]).toEqual([[{ type: "machine_add", target: "me@nuc" }], [], true, " me@nuc "]);
    page().name.set_value("Nook");
    expect(texts()).not.toContain("me@nuc is already in your machines");
    delete answers.machine_add;
    press("machines-add-go");
    await settled();
    expect(page().modal.dirty).toBe(false);
    expect([sent, fields(), page().target.value(), open()]).toEqual([[{ type: "machine_add", target: "me@nuc", name: "Nook" }], [], "", ["Machines"]]);
  });

  /** An answer to `type` that comes when it is called. */
  const late = (type: string) => {
    let answer: (answer: any) => void = () => {};
    answers[type] = new Promise((resolve) => (answer = resolve));
    return answer;
  };

  test("an answer that comes after its form was left, or the window closed, does nothing to what is typed since", async () => {
    for (const leave of [() => press("machines-cancel"), () => (escape(), setUi({ machines_open: true }))]) for (const said of [{ ok: true }, { ok: false, error: "no such host" }]) {
      await opened("machines");
      const answer = late("machine_add");
      press("machines-add");
      page().target.set_value("me@one");
      submit();
      leave();
      expect(fields()).toEqual([]);
      press("machines-add");
      expect(page().target.value()).toBe("");
      page().target.set_value("me@two");
      expect([last(top(), "submit_disabled"), last(button("machines-add-go"), "loading")]).toEqual([false, false]);
      answer(said);
      await settled();
      expect([page().target.value(), fields().length, last(top(), "submit_disabled"), texts().includes("no such host")]).toEqual(["me@two", 2, false, false]);
    }
  });

  test("a page that opens after the window was closed does not close the next one", async () => {
    const answer = late("machine_open_page");
    press("machines-page-7");
    page().prompt.field.set_value("3000");
    submit();
    setUi({ machines_open: null }); // by somebody else
    setUi({ machines_open: true });
    answer({ ok: true });
    await settled();
    expect(open()).toEqual(["Machines"]);
  });

  test("turned on, the form for a first one has the keyboard; not in a window that was closed since", async () => {
    const none = (v: any) => (off(v), (v.settings.machines.items = []));
    for (const [leave, focused, adding] of [[() => {}, 1, true], [escape, 0, false], [() => (escape(), setUi({ machines_open: true })), 0, false]] as const) {
      await opened("machines", none);
      const answer = late("set_remote_machines");
      press("machines-on");
      leave();
      const before = page().target.focused;
      change((v) => (v.settings.machines.enabled = true));
      answer({ ok: true });
      await settled();
      expect([page().target.focused - before, page().adding]).toEqual([focused, adding]);
    }
  });

  test("the action to add one opens the form, also when the window is there already", () => {
    for (const before of [() => {}, () => focus("settings:machines"), () => setUi({ machines_open: true })]) {
      show();
      before();
      focus("settings:machine_add");
      expect([open(), fields().length, page().target.focused]).toEqual([["Machines"], 2, 1]);
      escape();
      expect([open(), sent]).toEqual([[], [{ type: "view.focus", widget: "" }]]);
    }
  });

  test("without any the form is there, with nothing to cancel it for", async () => {
    await opened("machines", (v) => (v.settings.machines.items = []));
    expect([fields().length, page().target.focused, button("machines-cancel"), button("machines-add"), cards()]).toEqual([2, 1, undefined, undefined, ["Add your first machine"]]);
  });

  test("off, they are kept and can be turned on here; none is acted on, and none is added", async () => {
    await opened("machines", off);
    expect([cards(), draw().filter(pressable).map((one) => one.args[0])]).toEqual([["Kept · 4"], ["machines-close", "machines-on"]]);
    expect(last(top(), "submit_disabled")).toBe(true);
    press("machines-on");
    await settled();
    expect(sent).toEqual([{ type: "set_remote_machines", on: true }]);
    change((v) => (v.settings.machines.enabled = true));
    expect(button("machines-act-8")).toBeDefined();
  });
});

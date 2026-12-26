// The setup checklist (panels/overlays/setup.js). (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { begin, changes, command, copied, CORE, cx, dismiss, does, failed, focus, folder, harness, held, ids, named, now, open, Overlays, press, read, replies, rig, sent, settings, settle, setUi, start, state, timers, update, view } from "./settings";
beforeEach(begin);

describe("the setup checklist", () => {
  const setup = async (more: any = {}, agents: any[] = []) => {
    await start({ ...CORE, desk: {}, ui: { welcome_open: true }, ...more });
    replies.get_state = { focus: { agents } };
    [rig.watches, rig.sent] = [[], []];
    rig.view = new Overlays();
    view.init(undefined, cx);
    await settle();
    await settle();
    expect(view.layers.welcome.is_open()).toBe(true);
  };
  const form = () => named("FormModal", view.layers.welcome)[0];
  const submit = async () => (last(form(), "on_submit")(cx), await settle());
  const buttons = () => ids().filter((id) => String(id).startsWith("setup-"));

  test("opens by itself, and offers each agent what it needs", async () => {
    await setup();
    expect(sent).toEqual([{ type: "get_state" }]); // for what the core would run
    rig.sent = [];
    expect(named("BrandMark").map((one) => last(one, "size"))).toEqual(["xl"]);
    // pi is there; Claude Code is too old, Antigravity is missing, Copilot is still looked for, Codex only wants a sign-in
    expect(buttons()).toEqual(["setup-check", "setup-copy-claude", "setup-install-agy", "setup-browse", "setup-main-folder"]);
    expect(named("Text", "Sign in on its own screen, in its first tab.")).toHaveLength(1);
    await press("setup-install-agy");
    expect(sent).toEqual([{ type: "install_agy" }]); // the core asks first
    rig.sent = [];
    await press("setup-check");
    expect(sent).toEqual([{ type: "rescan" }, { type: "set_focus", widget: "setup" }, { type: "get_state" }]);
  });

  test("shows how the copy that is there is updated, as the core has it, and never a way to a second one", async () => {
    const old = { state: "too_old", update_available: true };
    const nix = { update_command: "nix profile upgrade pi", update_note: "Installed with nix: update it there" };
    const rows = [harness("pi", { ...old, ...nix }), harness("claude", { ...old, update_note: "Installed with mise: update it with that package manager" })];
    await setup({ settings: { ...settings, harnesses: rows } }, [{ id: "pi", action: "update", command: nix.update_command, runnable: false }, { id: "claude", action: "update", runnable: false }]);
    expect(buttons().filter((id) => /-(copy|run)-/.test(id))).toEqual(["setup-copy-pi"]);
    for (const row of rows) expect(named("Text", `This version is too old for Deckhand. ${row.update_note}.`)).toHaveLength(1);
    await press("setup-copy-pi");
    expect(copied).toEqual([nix.update_command]);
    // a released core says neither: as it was, by the plan it has, else by the maker's way
    await setup({ settings: { ...settings, harnesses: [harness("pi", old), harness("claude", old)] } }, [{ id: "pi", action: "update", command: "npm install -g pi", runnable: true }]);
    expect(named("Text", "This version is too old for Deckhand.")).toHaveLength(2);
    expect([named("Text", "npm install -g pi").length, buttons().includes("setup-run-pi"), named("Text").some((one) => String(one.args[0]).endsWith("https://claude.ai/install.sh | bash"))]).toEqual([1, true, true]);
  });

  const AGENTS = [{ id: "claude", action: "update", command: "claude update", runnable: true }, { id: "codex", action: "none" }];
  const installing = (status: string, more: any = {}) => ({ term_id: 88, item: "claude", status, code: 0, ...more });

  test("updates an agent in a terminal below it, by the core's own command", async () => {
    await setup({}, AGENTS);
    expect(buttons()).toEqual(["setup-check", "setup-copy-claude", "setup-run-claude", "setup-install-agy", "setup-browse", "setup-main-folder"]);
    rig.sent = [];
    await press("setup-run-claude");
    expect(sent).toEqual([{ type: "harness_install", item: "claude", command: "claude update" }]);
    setUi({ harness_run: installing("running") });
    await settle();
    expect(named("Surface").map((one) => one.args)).toEqual([["install-88", { kind: "terminal", tab: 88 }]]);
    expect(["setup-run-claude", "setup-run-close"].map((id) => last(named("Button", id)[0], "disabled"))).toEqual([true, true]);
    setUi({ harness_run: installing("failed", { code: 3 }) });
    await settle();
    expect(named("Text").some((one) => String(one.args[0]).includes("exit code 3"))).toBe(true);
    rig.sent = [];
    await press("setup-run-close");
    expect(changes()).toEqual([{ type: "harness_install", item: "", dismiss: true }]);
    setUi({ harness_run: null });
    await settle();
    expect(named("Surface")).toEqual([]);
  });

  const held = () => last(form(), "held");
  /** The user leaves it: Escape, Cancel, × or a click beside it. */
  const leave = async () => (view.layers.welcome.close(), await settle());
  const wait = async (ms: number) => {
    const due = timers.filter((one) => one.ms === ms);
    rig.timers = timers.filter((one) => one.ms !== ms);
    for (const { run } of due) run();
    await settle();
  };

  test("has one way out beside its own button, and none while an install runs", async () => {
    await setup({}, AGENTS);
    expect([held(), last(form(), "footer_action"), ids().filter((id) => String(id).startsWith("welcome-"))]).toEqual([false, undefined, ["welcome-browse", "welcome-open"]]);
    setUi({ harness_run: installing("running") });
    await settle();
    expect(held()).toBe(true);
    // a folder can still be added: that alone does not close it
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("~/Notes");
    replies.add_project = { created_id: 1 };
    replies.set_home_dir = { ok: false, error: "no such folder" };
    rig.sent = [];
    await submit();
    expect([sent.map((one) => one.type), view.welcomeFolder.value(), view.mainFolder.value()]).toEqual([["set_home_dir"], "/code/one", "~/Notes"]);
    view.mainFolder.set_value("");
    await submit();
    expect([sent.at(-1).type, view.welcomeFolder.value(), view.layers.welcome.is_open()]).toEqual(["add_project", "", true]);
    setUi({ harness_run: installing("done") });
    await settle();
    expect(held()).toBe(false);
    await leave();
    expect([view.layers.welcome.is_open(), sent.at(-1)]).toEqual([false, { type: "setup_sheet", open: false }]);
  });

  test("keeps what was typed until the core has it closed", async () => {
    await setup({}, AGENTS);
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("~/Notes");
    const typed = () => [view.welcomeFolder.value(), view.mainFolder.value(), view.layers.welcome.is_open()];
    // an install that this did not hear of yet
    replies.setup_sheet = { ok: false, error: "an install is running" };
    view.layers.welcome.close();
    setUi({ harness_run: installing("running") });
    await settle();
    await settle();
    expect(typed()).toEqual(["/code/one", "~/Notes", true]);
    // without a core it closes all the same
    setUi({ harness_run: null });
    await settle();
    replies.setup_sheet = { ok: false, error: "not connected" };
    await leave();
    expect(typed()).toEqual(["/code/one", "~/Notes", false]);
    setUi({ welcome_open: true });
    await settle();
    delete replies.setup_sheet;
    await leave();
    expect(typed()).toEqual(["", "", false]);
  });

  test("asks again for what the core would run while it looks for the agents, a few times", async () => {
    const asks = () => sent.filter((one) => one.type === "get_state").length;
    await setup();
    expect([asks(), buttons().includes("setup-run-claude")]).toEqual([1, false]);
    replies.get_state = { focus: { agents: AGENTS } };
    await wait(150);
    expect([asks(), buttons().includes("setup-run-claude"), timers]).toEqual([2, true, []]);
    // none ever: it gives up
    rig.timers = [];
    await setup();
    for (let i = 0; i < 10 && timers.length > 0; i++) await wait(timers[0].ms);
    expect([asks(), timers]).toEqual([5, []]);
    // closed, it asks no more
    await setup();
    await leave();
    await wait(150);
    expect([asks(), timers]).toEqual([1, []]);
  });

  test("Check again, and a refusal, read anew what the core would run", async () => {
    const now = () => last(named("Button", "setup-run-claude")[0], "on_click");
    await setup({}, AGENTS);
    const other = [{ ...AGENTS[0], command: "npm update claude" }];
    // the core lets go of what it knew, and looks again
    replies.get_state = { focus: { agents: [] } };
    await press("setup-check");
    replies.get_state = { focus: { agents: other } };
    await wait(150);
    now()({}, cx);
    await settle();
    expect(sent.at(-1)).toEqual({ type: "harness_install", item: "claude", command: "npm update claude" });
    replies.harness_install = { ok: false, error: "The checklist changed: nothing was run" };
    replies.get_state = { focus: { agents: AGENTS } };
    now()({}, cx);
    await settle();
    expect(sent.slice(-2).map((one) => one.type)).toEqual(["harness_install", "get_state"]);
    delete replies.harness_install;
    now()({}, cx);
    await settle();
    expect(sent.at(-1).command).toBe("claude update");
  });

  test("copies the command to install or to update one, where the core runs none", async () => {
    await setup({}, [{ id: "claude", action: "update", command: "brew upgrade claude", runnable: false }]);
    await press("setup-copy-claude");
    expect([copied, buttons().includes("setup-run-claude")]).toEqual([["brew upgrade claude"], false]); // the core knows how this one was installed
    await setup({ settings: { ...settings, harnesses: ["pi", "claude", "codex", "copilot"].map((id) => harness(id, { installed: false, state: "missing" })) } });
    const manifest = read("../../src/core/harness_manifest.odin") + read("../../src/core/codex.odin");
    for (const id of ["pi", "claude", "codex", "copilot"]) {
      rig.copied = [];
      await press(`setup-copy-${id}`);
      expect([id, copied.length, manifest.includes(copied[0])]).toEqual([id, 1, true]);
    }
    expect(changes()).toEqual([]);
  });

  test("the core is asked again while it still looks for an agent, whose command it does not know until then", async () => {
    await setup({}, [{ id: "claude", state: "unchecked" }]);
    expect([buttons().includes("setup-run-claude"), timers.length]).toEqual([false, 1]);
    replies.get_state = { focus: { agents: [{ id: "claude", state: "missing", command: "claude update", runnable: true }] } };
    rig.sent = [];
    timers[0].run();
    await settle();
    expect([buttons().includes("setup-run-claude"), sent, timers.length]).toEqual([true, [{ type: "get_state" }], 1]);
  });

  test("offers the main folder the core found, and says how; what is typed stays, and so does what is set", async () => {
    const found = { path: "/notes", why: "named in ~/.pi/agent/AGENTS.md; it has a sessions/ folder" };
    const why = () => named("Text", `Found: ${found.why}.`).length;
    await setup({ ui: { welcome_open: true, welcome_folder: found } });
    expect([view.mainFolder.value(), why(), last(form(), "submit_disabled"), last(form(), "submit_label")]).toEqual(["/notes", 1, false, "Use folder"]);
    expect(now.ui.welcome_folder).toBeNull();
    view.mainFolder.set_value("/mine");
    await settle();
    expect(why()).toBe(0);
    // it opens by itself before the core has said, or is asked for again while it is open
    setUi({ welcome_folder: found });
    await settle();
    expect(view.mainFolder.value()).toBe("/mine");
    view.mainFolder.set_value("");
    setUi({ welcome_folder: { path: "~/Deckhand", why: "" } });
    await settle();
    expect([view.mainFolder.value(), why()]).toEqual(["~/Deckhand", 0]);
    await submit();
    expect(changes()).toEqual([{ type: "set_home_dir", path: "~/Deckhand", create: true }, { type: "setup_sheet", open: false }]);
  });

  test("sets the main folder, and then adds the project", async () => {
    await setup();
    expect(last(form(), "submit_disabled")).toBe(true);
    view.mainFolder.set_value("~/Deckhand");
    await press("setup-main-folder");
    const home = { type: "set_home_dir", path: "~/Deckhand", create: true };
    expect([changes(), view.mainFolder.value(), view.layers.welcome.is_open()]).toEqual([[home], "", true]);
    // both that were typed and not saved, in their order; when the first is refused nothing is lost
    view.mainFolder.set_value("~/Deckhand");
    view.welcomeFolder.set_value("/code/one");
    replies.set_home_dir = { ok: false, error: "no such folder" };
    rig.sent = [];
    await submit();
    expect([changes(), view.layers.welcome.is_open(), view.welcomeFolder.value()]).toEqual([[home], true, "/code/one"]);
    replies.set_home_dir = {};
    replies.add_project = { created_id: 1 };
    rig.sent = [];
    await submit();
    expect([sent, view.layers.welcome.is_open()]).toEqual([[home, { type: "add_project", cwd: "/code/one" }, { type: "setup_sheet", open: false }], false]);
  });
});

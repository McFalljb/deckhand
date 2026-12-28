// The setup checklist (panels/overlays/setup.js). (What draws it: overlays.ts.)
import { describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { button, copied, core, draw, escape, form, LATER, named, opened, own, press, refuse, row, sent, settle, setUi, show, start, submit, tab, texts, toasts, ui, view } from "./overlays";

const START = {
  everywhere: [
    { harness: "pi", name: "pi", state: "ready" },
    { harness: "claude", name: "Claude Code", state: "too_old", needs: "A newer version", install: { item: "cli", target: "one", command: "claude update", update: true, runs_here: true } },
    { harness: "codex", name: "Codex", state: "ready", needs: "Sign in on its own screen" },
    { harness: "antigravity", name: "Antigravity", state: "missing", install: { item: "cli", target: "two", command: "install-agy", update: false, runs_here: true } },
    { harness: "copilot", name: "Copilot", state: "missing", install: { item: "cli", target: "copy", command: "brew install --cask copilot-cli", update: false, runs_here: false } },
  ],
  projects: [],
};
const recent = [{ folder: "/work/site", name: "site", missing: false }, { folder: "/work/gone", name: "gone", missing: true }];
const setup = async (views: any = {}, fields: any = {}) => {
  await start({ welcome_open: true, ...fields }, { start: START, workspaces: { recent }, ...views });
  core.on("agent.install", ({ action }) => (action === "dismiss" ? {} : (install("running"), { tab: "tab_88" })));
  core.on("workspace.open", () => ({ session: "ses_9" }));
  expect(opened()).toEqual(["welcome"]);
};
const install = (state: string, exit?: object) => show({ tabs: { tab_88: tab(88, { kind: "shell", state, ...(exit && { exit }) }) } });
const buttons = () => draw().filter((one) => ["Button", "IconButton"].includes(one.component)).map((one) => String(one.args[0])).filter((id) => id.startsWith("setup-"));
const pills = () => all({ drawn: form("welcome") }).filter((one) => one.component === "StatusPill");
const held = () => last(form("welcome"), "held");
const CLOSED = { type: "setup.open", open: false };
const HOME = { type: "folder.set", folder: "main", path: "/me/Deckhand", create: true, also: [{ folder: "chats" }] };
const ADD = { type: "project.add", what: { kind: "folder", folder: "/code/one" } };

describe("the setup checklist", () => {
  test("the local sheet restores the install tab even after the window forgot it", async () => {
    await start({}, {
      settings: { setup: { suggestion: "/me/Deckhand" }, setup_done: false },
      start: { ...START, installer: { harness: "claude", tab: "tab_88" } },
      tabs: { tab_88: tab(88, { kind: "shell", state: "running" }) },
    });
    expect([opened(), view.mainFolder.value(), held()]).toEqual([["welcome"], "/me/Deckhand", true]);
  });

  test("offers each agent what the core says that it needs, and asks for nothing by itself", async () => {
    await setup();
    expect([sent, named("BrandMark").map((one) => last(one, "size"))]).toEqual([[], ["xl"]]);
    expect(buttons()).toEqual(["setup-check", "setup-copy-claude", "setup-run-claude", "setup-copy-antigravity", "setup-run-antigravity", "setup-copy-copilot", "setup-browse", "setup-main-folder"]);
    expect(pills().map((one) => one.args[1])).toEqual(["Installed", "Update needed", "Installed", "Missing", "Missing"]);
    for (const said of ["A newer version", "Sign in on its own screen", "claude update", "brew install --cask copilot-cli"]) expect([said, texts().includes(said)]).toEqual([said, true]);
    expect(["setup-run-claude", "setup-run-antigravity", "setup-copy-copilot"].map((id) => last(button(id), "label"))).toEqual(["Update", "Install", "Copy install command"]);
    await press("setup-check");
    expect(sent).toEqual([{ type: "project.rescan" }, { type: "setup.open", open: true }]);
  });

  test("follows what the core finds; until it said anything it is looking", async () => {
    await setup({ start: { everywhere: [] } });
    expect(texts()).toContain("Looking for them…");
    show({ start: { everywhere: [{ harness: "claude", name: "Claude Code", state: "looking" }] } });
    await settle();
    expect([pills().map((one) => one.args), buttons().includes("setup-run-claude")]).toEqual([[["info", "Checking"]], false]);
    show({ start: START });
    await settle();
    expect(buttons()).toContain("setup-run-claude");
  });

  test("copies the command where the core does not run it", async () => {
    await setup();
    await press("setup-copy-copilot");
    await press("setup-copy-claude");
    expect([copied, sent]).toEqual([["brew install --cask copilot-cli", "claude update"], []]);
    expect(toasts.map(([said]) => said)).toEqual(Array(2).fill("Copied: run it in a terminal, then Check again"));
  });

  test("installs in a terminal above the checklist, by the command that was shown, one at a time", async () => {
    await setup();
    await press("setup-run-claude");
    expect(sent).toEqual([{ type: "agent.install", harness: "claude", action: "update", item: "cli", target: "one", command: "claude update" }]);
    expect(named("Surface").map((one) => one.args)).toEqual([["install-tab_88", { kind: "terminal", tab: "tab_88" }]]);
    expect(["setup-run-claude", "setup-run-antigravity", "setup-run-close"].map((id) => last(button(id), "disabled"))).toEqual([true, true, true]);
    install("exited", { code: 3 });
    await settle();
    expect(texts()).toContain("Claude Code · Failed with exit code 3. See the output below.");
    install("exited", { signal: 9 });
    await settle();
    expect(texts()).toContain("Claude Code · Failed. See the output below.");
    install("exited", { code: 0 });
    await settle();
    expect(texts()).toContain("Claude Code · Finished.");
    await press("setup-run-close");
    expect([sent.at(-1), named("Surface")]).toEqual([{ type: "agent.install", harness: "claude", action: "dismiss", tab: "tab_88" }, []]);
    await press("setup-run-antigravity");
    expect(sent.at(-1)).toEqual({ type: "agent.install", harness: "antigravity", action: "install", item: "cli", target: "two", command: "install-agy" });
  });

  test("a refused install runs nothing and says why; the next press sends the command that is shown by then", async () => {
    await setup();
    core.on("agent.install", () => (show({ start: { everywhere: [{ ...START.everywhere[1], install: { item: "cli", target: "copy", command: "npm update claude", update: true, runs_here: true } }] } }), refuse("stale", "The command is another one by now.")));
    await press("setup-run-claude");
    expect([toasts, named("Surface")]).toEqual([[["The command is another one by now.", "danger"]], []]);
    show({ start: { everywhere: [{ ...START.everywhere[1], install: { item: "cli", target: "copy", command: "npm update claude", update: true, runs_here: true } }] } });
    await settle();
    await press("setup-run-claude");
    expect(sent.at(-1).command).toBe("npm update claude");
  });

  test("has one way out beside its own button, and none while an install runs", async () => {
    await setup();
    expect([held(), last(form("welcome"), "footer_action")]).toEqual([false, undefined]);
    await press("setup-run-claude");
    expect(held()).toBe(true);
    // a folder can still be added: that alone does not close it
    view.welcomeFolder.set_value("/code/one");
    await submit("welcome");
    expect([sent.at(-1), view.welcomeFolder.value(), opened()]).toEqual([ADD, "", ["welcome"]]);
    install("exited", { code: 0 });
    await settle();
    expect(held()).toBe(false);
    await escape("welcome");
    expect([opened(), sent.at(-1)]).toEqual([[], CLOSED]);
  });

  test("keeps what was typed until the core has it closed", async () => {
    await setup();
    const typed = () => [view.welcomeFolder.value(), view.mainFolder.value(), opened()];
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("/me/Deckhand");
    core.on("setup.open", () => refuse("busy", "An install runs.")); // one that this did not hear of
    await escape("welcome");
    expect([typed(), toasts]).toEqual([["/code/one", "/me/Deckhand", ["welcome"]], [["An install runs.", "danger"]]]);
    // refused for another reason it closes all the same
    core.on("setup.open", () => refuse("internal"));
    await escape("welcome");
    expect(typed()).toEqual(["/code/one", "/me/Deckhand", []]);
    core.on("setup.open", () => ({}));
    setUi({ welcome_open: true });
    await settle();
    await escape("welcome");
    expect([typed(), ui()]).toEqual([["", "", []], {}]);
  });

  test("offers the main folder that was found, and says how; what is typed stays", async () => {
    const found = { path: "/notes", why: "named in ~/.pi/agent/AGENTS.md; it has a sessions/ folder" };
    const why = () => texts().includes(`Found: ${found.why}.`);
    await setup({}, { welcome_folder: found });
    expect([view.mainFolder.value(), why(), last(form("welcome"), "submit_disabled"), last(form("welcome"), "submit_label"), "welcome_folder" in ui()]).toEqual(["/notes", true, false, "Use folder", false]);
    view.mainFolder.set_value("/mine");
    setUi({ welcome_folder: found });
    await settle();
    expect([view.mainFolder.value(), why()]).toEqual(["/mine", false]);
    view.mainFolder.set_value("");
    setUi({ welcome_folder: { path: "/me/Deckhand", why: "" } });
    await settle();
    await submit("welcome");
    expect(sent).toEqual([{ ...HOME, finish: true }, CLOSED]);
  });

  test("the main folder is a whole path; the one that is set is said, and is no change", async () => {
    await setup({ settings: { folders: [{ folder: "main", path: "/notes", chosen: true }] } });
    expect([last(button("setup-main-folder"), "label"), texts().includes("Now /notes. Nothing is moved when you change it.")]).toEqual(["Change", true]);
    for (const [typed, off, wrong] of [["~/Deckhand", true, true], ["/notes", true, false], ["/me/Deckhand", false, false]] as const) {
      view.mainFolder.set_value(typed);
      expect([typed, last(button("setup-main-folder"), "disabled"), texts().includes("Write its whole path, from the first /.")]).toEqual([typed, off, wrong]);
    }
    expect(last(form("welcome"), "submit_disabled")).toBe(false);
    view.mainFolder.set_value("~/Deckhand");
    expect(last(form("welcome"), "submit_disabled")).toBe(true);
  });

  test("sets the main folder, and then adds the project; when the first is refused nothing is lost", async () => {
    await setup();
    expect(last(form("welcome"), "submit_disabled")).toBe(true);
    view.mainFolder.set_value("/me/Deckhand");
    await press("setup-main-folder");
    expect([sent, view.mainFolder.value(), opened()]).toEqual([[HOME], "", ["welcome"]]);
    view.mainFolder.set_value("/me/Deckhand");
    view.welcomeFolder.set_value("/code/one");
    view.chatsFolder.set_value("/me/Conversations");
    const finish = { ...HOME, finish: true, also: [{ folder: "chats", path: "/me/Conversations", create: true }] };
    core.on("folder.set", () => refuse("not_found", "no such folder"));
    sent.length = 0;
    await submit("welcome");
    expect([sent, opened(), view.welcomeFolder.value()]).toEqual([[finish], ["welcome"], "/code/one"]);
    core.on("folder.set", () => ({}));
    sent.length = 0;
    await submit("welcome");
    expect([sent, opened()]).toEqual([[finish, ADD, CLOSED], []]);
  });

  test("a folder that is set late leaves what was typed since", async () => {
    await setup();
    core.on("folder.set", () => LATER);
    view.mainFolder.set_value("/me/Deckhand");
    await press("setup-main-folder");
    view.mainFolder.set_value("/me/Other");
    core.finish(core.running("folder.set"), {});
    await settle();
    expect(view.mainFolder.value()).toBe("/me/Other");
  });

  test("a recent folder or a typed one becomes a project, or is only opened", async () => {
    for (const add of [() => last(row("Add site"), "on_click")({}, view.cx), () => (view.welcomeFolder.set_value("/work/site"), submit("welcome"))]) {
      await setup();
      expect(row("Add gone")).toBeUndefined();
      await add();
      await settle();
      expect([sent, opened()]).toEqual([[{ type: "project.add", what: { kind: "folder", folder: "/work/site" } }, CLOSED], []]);
    }
    await setup();
    own.folder = "/work/site";
    await press("welcome-browse");
    await press("welcome-open");
    expect([sent, opened()]).toEqual([[{ type: "workspace.open", path: "/work/site" }, CLOSED], []]);
  });

  test("opens whatever there is or is not on the desk", async () => {
    for (const views of [{ projects: { prj_1: undefined }, sessions: { ses_7: undefined, ses_8: undefined } }, {}]) {
      await setup(views);
      await escape("welcome");
      expect([opened(), sent]).toEqual([[], [CLOSED]]);
    }
  });

  test("without a link it shows the last there was, says so, and has nothing to press but Copy", async () => {
    await setup({}, { core: { state: "reconnecting" } });
    view.welcomeFolder.set_value("/code/one");
    view.mainFolder.set_value("/me/Deckhand");
    expect(texts()).toContain("Deckhand is not connected. What you typed stays here.");
    expect(["setup-check", "setup-run-claude", "setup-main-folder", "welcome-open"].map((id) => last(button(id), "disabled"))).toEqual([true, true, true, true]);
    expect([last(form("welcome"), "submit_disabled"), last(row("Add site"), "disabled"), last(button("setup-copy-copilot"), "disabled")]).toEqual([true, true, undefined]);
  });
});

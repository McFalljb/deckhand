// Settings: the harnesses, a project, Atlas. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { accounts, at, begin, changes, choose, chosen, command, copied, CORE, cx, does, draw, field, fill, flip, focus, folder, harness, ids, inProject, last, made, named, onScreen, open, overlay, press, ran, rig, sent, settings, Settings, settle, start, sure, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("accounts, with the commands of their own agent", async () => {
    const free = settings.harnesses.map((one) => ({ ...one, projects: [] })); // no project has one chosen
    update({ settings: { ...settings, harnesses: free } });
    await open("harnesses");
    for (const [harness, use, remove, add] of [
      ["claude", { type: "set_claude_account_default", harness: "claude" }, { type: "remove_claude_account", harness: "claude" }, { type: "add_claude_account", harness: "claude", dir: "/me/.x", label: "X" }],
      ["codex", { type: "set_claude_account_default", harness: "codex" }, { type: "remove_claude_account", harness: "codex" }, { type: "add_claude_account", harness: "codex", dir: "/me/.x", label: "X" }],
      ["agy", { type: "set_antigravity_account_default" }, { type: "remove_antigravity_account" }, { type: "add_antigravity_account", dir: "/me/.x", label: "X", method: "oauth-personal" }],
    ] as const) {
      view.set(cx, { harness, unfolded: `${harness}-account-1` });
      rig.sent = [];
      await press(`${harness}-account-1-use`);
      await press(`${harness}-account-1-remove`);
      expect([view.sure.is_open(), changes().length]).toEqual([true, 1]); // asked first
      await sure();
      await press(`${harness}-account-add`);
      field("dir").set_value("~/.x"); // the core knows ~ only for Antigravity's
      expect([harness, named("Text", "Give the whole path, from /.").length]).toEqual([harness, harness === "agy" ? 0 : 1]);
      await fill({ dir: "/me/.x", label: "X" });
      expect(changes()).toEqual([{ ...use, account: `${harness}-work` }, { ...remove, account: `${harness}-work` }, add]);
      expect(ids()).not.toContain(`${harness}-account-0-remove`);
    }
  });

  test("an account a project chose is given back before it can go", async () => {
    await open("harnesses/claude");
    view.set(cx, { unfolded: "claude-account-1" });
    expect(last(named("Button", "claude-account-1-remove")[0], "disabled")).toBe(true);
    await press("claude-account-1-free-1");
    expect(changes()).toEqual([{ type: "set_project_harness", project_id: 1, harness: "claude", field: "account", value: "" }]);
    update({ settings: { ...settings, harnesses: settings.harnesses.map((one) => (one.id === "claude" ? { ...one, projects: [inProject(1, "One")] } : one)) } });
    expect(last(named("Button", "claude-account-1-remove")[0], "disabled")).toBe(false);
  });

  test("an account is signed in to, started, shown and renamed back", async () => {
    await open("harnesses/codex");
    await settle();
    const begun = { type: "new_claude_session", project_id: 1, account: "codex-work", harness: "codex" };
    for (const [act, command, leaves] of [["sign-in", begun, true], ["start", begun, true], ["reveal", { type: "reveal_in_finder", path: "/home/me/.codex-work" }, false]] as const) {
      await open("harnesses/codex");
      view.set(cx, { unfolded: "codex-account-1" });
      await press(`codex-account-1-${act}`);
      expect([act, changes(), view.shell.is_open()]).toEqual([act, [command], !leaves]);
    }
    await press("codex-account-1-rename");
    await fill({ label: "" });
    expect(changes().at(-1)).toEqual({ type: "rename_claude_account", harness: "codex", account: "codex-work", label: "" });
    view.set(cx, { harness: "agy", unfolded: "agy-account-1" });
    expect(ids()).not.toContain("agy-account-1-sign-in"); // it signs in from pi
    await press("agy-account-1-login");
    expect(copied).toEqual(["/antigravity login agy-work"]);
    // with no session on screen it asks which project
    update({ tools: { ...CORE.tools, project: null } });
    rig.sent = [];
    await press("agy-account-1-start");
    await fill({ project: "2" });
    expect(changes()).toEqual([{ ...begun, project_id: 2, account: "agy-work", harness: "agy" }]);
  });

  test("the default model starts from what is saved, and the thinking stays when only that is changed", async () => {
    await open("harnesses/pi");
    await press("pi-model-set");
    expect([field("model").value(), field("thinking").value()]).toEqual(["b/model", "high"]); // what the project that follows it has
    expect(field("model").options.map(({ value }: any) => value)).toEqual(["", "a/model", "b/model"]); // pi's own list, and the one that is set
    await fill({ model: "a/model" });
    await press("pi-model-set");
    await fill({ thinking: "low" });
    const saved = { type: "set_harness_model", harness: "pi" };
    expect(changes()).toEqual([{ ...saved, model: "a/model", thinking: "high" }, { ...saved, model: "b/model", thinking: "low" }]);
    // when each project has its own, it is not known, and that is said instead of shown as empty
    const own = { model: "a/model", model_source: "project", thinking: "low", thinking_source: "project" };
    update({ settings: { ...settings, harnesses: [harness("pi", { projects: [inProject(1, "One", own)] })] } });
    await press("pi-model-set");
    expect(view.form.description).toContain("cannot be shown");
  });

  test("a project's choices say what decided each, and are changed and given back one by one", async () => {
    await open("project");
    const said = () => draw().filter(({ component }) => component === "StatusPill").map(({ args }) => args[1]);
    expect(said()).toEqual(expect.arrayContaining(["This project", "Harness"]));
    view.pickProject(2, cx);
    expect(said()).toEqual(expect.arrayContaining(["Last used", "Global default"]));
    view.pickProject(1, cx);
    await settle();
    rig.sent = [];
    await press("project-harness-claude-set");
    expect(field("account").value()).toBe("claude-work"); // by its id, though the core says its name
    expect(field("thinking").options.map(({ value }: any) => value)).toEqual(["", "low", "medium", "high", "max"]);
    await fill({ thinking: "max" });
    await press("project-harness-claude-account-default");
    await press("project-harness-claude-reset");
    const about = { type: "set_project_harness", project_id: 1, harness: "claude" };
    expect(changes()).toEqual([{ ...about, field: "thinking", value: "max" }, { ...about, field: "account", value: "" }, { ...about, field: "all" }]);
    // an account whose folder is gone cannot be chosen
    update({ settings: { ...settings, claude_accounts: [settings.claude_accounts[0], settings.claude_accounts[1], { id: "lost", name: "Lost", missing: true }] } });
    await press("project-harness-claude-set");
    field("account").set_value("lost");
    expect(view.missing()).toContain("folder is gone");
  });

  test("an agent lists the projects that differ, each with the way to its settings", async () => {
    await open("harnesses/claude");
    const listed = () => named("SettingRow").filter(({ args }) => /^claude-project-\d+$/.test(args[0])).map((one) => [one.args[1], last(one, "description")]);
    expect(listed()).toEqual([["One", "Account: Work"]]); // Two follows the defaults
    await press("claude-project-1-open");
    expect([view.page, view.planTarget.id, changes()]).toEqual(["project", 1, []]);
    // one that is not on this Mac any more has no settings to go to: its choices can still be dropped
    await open("harnesses/claude");
    update({ settings: { ...settings, harnesses: settings.harnesses.map((one) => (one.id === "claude" ? { ...one, projects: [inProject(99, "Gone", { model: "m", model_source: "project" })] } : one)) } });
    expect(ids()).not.toContain("claude-project-99-open");
    await press("claude-project-99-reset");
    expect(changes()).toEqual([{ type: "set_project_harness", project_id: 99, harness: "claude", field: "all" }]);
  });

  test("setup rules are over an agent's settings only while one waits", async () => {
    await open("harnesses/pi");
    const at = () => [ids().indexOf("harness-rules"), ids().indexOf("pi-model")];
    const [waiting, model] = at();
    expect([waiting >= 0, waiting < model]).toEqual([true, true]);
    update({ settings: { ...settings, harness_overlays: [] } });
    expect(at()[0]).toBeGreaterThan(at()[1]);
    await press("harness-rules");
    expect([view.harness, ids().includes("overlay-add")]).toEqual(["rules", true]);
  });

  test("a setup rule is used as a template, and makes a new one", async () => {
    await open("harnesses/rules");
    const words = draw().filter(({ component }) => component === "Button").map((one) => last(one, "label"));
    expect(words).toContain("Use as template…");
    expect(words).not.toContain("Edit…");
    await press("overlay-0-template");
    expect(last(named("FormModal", view.dialog)[0], "submit_label")).toBe("Save as new overlay");
    await fill({ min_version: "1.1.0" });
    expect(changes()).toEqual([{ type: "harness_overlay_set", harness: "pi", row_id: "pi-subagents", min_version: "1.1.0", install_cmd: "pi install x" }]);
  });

  test("Project Settings is of the project on screen, wherever it is opened from", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    focus("settings:project_files");
    await settle();
    expect([view.page, sent.filter(({ type }) => type === "catalog_list")]).toEqual(["project", [{ type: "catalog_list", project_id: 1 }]]);
    expect(named("Text", "Only in One.")).toHaveLength(1);
    expect(named("Row").filter((one) => last(one, "label") === "The setting you looked for")).toEqual([]); // nobody looked for its files
    rig.sent = [];
    await press("project-claude-settings-open");
    expect(changes()).toEqual([{ type: "open_file", path: "/code/one/.claude/settings.json" }]);
    // a file that is not there is made when the user says so
    await open("project");
    await press("project-file-1-open");
    expect(changes()).toEqual([{ type: "create_file", path: "/code/one/CLAUDE.md" }, { type: "open_file", path: "/code/one/CLAUDE.md" }]);
    await does("project", () => press("project-start-claude-go"), { type: "new_claude_session", project_id: 1 });
    await does("project", () => press("project-start-pi-go"), { type: "new_chat", project_id: 1 });
    // and it goes with the session
    await open("project");
    onScreen({ id: 2, label: "Two", harness: "pi", workspace: "/code/two" });
    await settle();
    expect(sent).toContainEqual({ type: "catalog_list", project_id: 2 });
    onScreen(null);
    expect([named("EmptyState").length, ids().filter((id) => id.startsWith("project-"))]).toEqual([1, ["project-new-session"]]);
  });

  test("Project Settings has the projects on its left, and shows the one that is chosen", async () => {
    const list = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])).filter((one) => one.component === "Row" && last(one, "on_click"));
    const choose = async (label: string) => {
      last(list().find((one) => last(one, "label") === label)!, "on_click")({}, cx);
      await settle();
    };
    const chosen = () => list().filter((one) => last(one, "selected")).map((one) => last(one, "label"));
    await open("project");
    expect([list()[0], chosen()].map((one: any) => (Array.isArray(one) ? one : last(one, "label")))).toEqual(["All settings", ["One"]]);
    rig.sent = [];
    await choose("Two");
    expect([chosen(), named("Text", "Only in Two.").length, sent]).toEqual([["Two"], 1, [{ type: "catalog_list", project_id: 2 }]]);
    await does("project", async () => (await choose("Two"), await press("project-start-pi-go")), { type: "new_chat", project_id: 2 });
    await open("project");
    await choose("Two");
    rig.sent = [];
    await press("project-file-AGENTS.md-open");
    expect(changes()[0]).toEqual({ type: "open_file", path: "/code/two/AGENTS.md" });
    // what the core tells of the project on screen alone is not shown as another one's
    await open("project");
    await choose("Two");
    expect(ids().filter((id) => id.startsWith("memory-"))).toEqual([]);
    await choose("All settings");
    expect([view.page, view.planTarget.id]).toEqual(["appearance", 1]);
  });

  test("memory is linked with the project on screen, by its name", async () => {
    update({ workspaces: { ...CORE.workspaces, selected: 2 } });
    await open("atlas/Memory");
    expect(named("SettingsGroup", "Memory linked with One")).toHaveLength(1);
    await flip("memory-2-linked", true);
    expect(changes()).toEqual([{ type: "set_project_memory_link", project_id: 1, target_project_id: 2, linked: true }]);
    onScreen(null);
    expect(named("Switch", "memory-2-linked")).toEqual([]);
  });

  test("Atlas's prompt is opened where the core has it", async () => {
    await does("atlas", () => press("atlas-prompt-edit")); // the window's action finds it, in a folder of its own too
    expect([ran, view.shell.is_open()]).toEqual([["agent_prompt"], false]);
  });
});

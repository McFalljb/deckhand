// Settings: skills, subagents and MCP servers. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { at, begin, changes, CHATS, chosen, command, copied, CORE, cx, does, draw, EDIT, failed, field, fill, harness, hold, ids, last, made, named, open, overlay, press, PROFILE, profileChange, question, read, REPLIES, replies, rig, SCENES, scope, sent, settings, settle, shell, start, sure, TABS, toasts, tool, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("what a check of a skill says is of the project it was asked for, and of no other", async () => {
    const said = () => named("Text").filter(({ args }) => String(args[0]).startsWith("It is ")).map(({ args }) => args[0]);
    const check = async () => (view.set(cx, { unfolded: "skill-0" }), await press("skill-0-verify"));
    const reply = (status: string) => ({ ...REPLIES.skill_verify, status });
    await open("tools");
    await scope("1");
    const one = hold("skill_verify");
    await check();
    await scope("2");
    view.set(cx, { unfolded: "skill-0" });
    await one(reply("of_one"));
    expect([said(), view.verified]).toEqual([[], null]);
    // nor does it replace what was said of the other one since, or a later answer of its own project
    await scope("1");
    const [slow, late] = [hold("skill_verify"), hold("skill_verify")];
    await check();
    await check();
    await late(reply("newer"));
    await slow(reply("older"));
    expect(said()).toEqual(["It is well formed · Newer"]);
    // and what is there of one project is not drawn for another, nor for the library
    for (const [project, root, shown] of [["1", "/code/one", 1], ["1", "/code/two", 0], ["1", undefined, 0], ["0", "/code/one", 0], ["0", undefined, 1]] as const) {
      await scope(project);
      view.set(cx, { unfolded: "skill-0", verified: { ...REPLIES.skill_verify, root } });
      expect([project, root, said().length]).toEqual([project, root, shown]);
    }
    // the checks run where it was checked, also when the press comes just after another project was chosen
    await scope("2");
    await check();
    const go = last(named("Button", "skill-0-run")[0], "on_click");
    await scope("1");
    rig.sent = [];
    go({}, cx);
    await settle();
    expect([changes(), view.verified]).toEqual([[{ type: "skill_verify", name: "review", project_root: "/code/two", run_checks: true, confirm_digest: "cd" }], null]);
  });

  test("what is made or copied is for the project that is chosen, not the one on screen", async () => {
    await open("tools");
    await scope("2"); // One is on screen
    await press("skill-add");
    expect(field("access").value()).toBe("here");
    await fill({ name: "s", description: "d" });
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-verify");
    view.turn(cx, { tab: 3 });
    await settle();
    await press("profile-add");
    await fill({ slug: "p" });
    view.set(cx, { unfolded: "profile-0" });
    await press("profile-0-clone");
    await fill({ slug: "c" });
    await press("native-0-adopt");
    await fill({});
    const where = { scope: "project", project_cwd: "/code/two" };
    expect(changes()).toEqual([
      expect.objectContaining({ type: "skill_write", op: "add", scope_projects: "/code/two" }),
      { type: "skill_verify", name: "review", project_root: "/code/two" },
      { type: "subagent_profile_create", slug: "p", template: "blank", ...where },
      { type: "subagent_profile_clone", source_role: "worker", source_scope: "global", source_project_cwd: "", target_slug: "c", ...where },
      { type: "subagent_adopt", source_path: "/n/helper.md", ...where, archive_native: true },
    ]);
    // it is not sent anywhere else when that project goes
    await press("profile-add");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    rig.sent = [];
    await fill({ slug: "q" });
    expect([changes(), toasts.at(-1)?.[1]]).toEqual([[], "warning"]);
  });

  test("a skill goes to the projects that are ticked, and none ticked is no answer", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-share");
    field("access").set_value("some");
    expect(view.missing()).toContain("tick one or more");
    await fill({ projects: "/code/one\n/code/two", every: "some", harnesses: "pi" });
    expect(changes().at(-1)).toEqual({ type: "skill_set_scope", name: "review", harnesses: "pi", projects: "/code/one,/code/two", expected_version: 3, expected_path: EDIT.path, expected_hash: "h" });
    // the boxes are what sets them
    await press("skill-0-share");
    field("access").set_value("some");
    last(named("Checkbox", "tick-projects-1")[0], "on_change")(true, cx);
    expect(field("projects").value()).toBe("/code/two");
  });

  test("a skill is archived after a question, and one an agent hides stays listed", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-archive");
    expect(changes()).toEqual([]);
    await sure();
    expect(changes()).toEqual([{ type: "skill_write", op: "archive", name: "review", expected_version: 3 }]);
    update({ settings: { ...settings, skills: [settings.skills[0], { ...settings.skills[3], name: "review", enabled: false }] } });
    expect(all(named("SettingRow", "skill-1")[0].args[2]).find(({ component }) => component === "StatusPill")!.args[1]).toBe("Deckhand's is used");
    view.set(cx, { unfolded: "skill-1" });
    replies.skill_adopt = { ...REPLIES.skill_adopt, slug: "review", conflict: true };
    await press("skill-1-adopt");
    expect(field("name").value()).toBe("review-imported");
    field("name").set_value("review");
    expect(view.missing()).toContain("taken");
  });

  test("a subagent's models, other providers, tools it may not use and projects", async () => {
    await open("tools/Subagents");
    view.set(cx, { unfolded: "profile-0" });
    await press("profile-0-edit");
    await fill({ cross_provider: "yes", fallback_models: "a/x, b/y", exclude_tools: "bash", access: "some", projects: "/code/two" });
    expect(changes().at(-1)).toMatchObject({ type: "subagent_profile_set", cross_provider: true, fallback_models: ["a/x", "b/y"], exclude_tools: ["bash"], projects: ["/code/two"] });
    expect(Object.keys(changes().at(-1))).not.toContain("harnesses"); // what was not touched is not sent
    await press("profile-0-model");
    await fill({ model: "a/model" });
    expect(changes().at(-1)).toEqual({ type: "subagent_profile_set", role: "worker", scope: "global", project_cwd: "", model: "a/model", expected_hash: "h1", expected_path: PROFILE.path });
    update({ settings: { ...settings, subagent_native: [{ ...settings.subagent_native[0], already_in_deckhand: true }] } });
    await press("native-0-adopt");
    expect(field("slug").value()).toBe("helper-imported");
    await fill({});
    expect(changes().at(-1)).toMatchObject({ type: "subagent_adopt", slug: "helper-imported" });
  });

  test("every changed skill file is trusted at once, after a question", async () => {
    await open("tools");
    await press("skills-trust-all");
    expect(changes()).toEqual([]);
    replies.skills_trust_all = { trusted_count: 0, failed: [{ name: "review", error: "unsafe" }] };
    await sure();
    expect(changes()).toEqual([{ type: "skills_trust_all" }]);
    expect(toasts).toEqual([["Not trusted: review (unsafe)", "danger"]]);
    // an agent's own and an archived one are not Deckhand's to trust
    update({ settings: { ...settings, skills: settings.skills.map((skill) => ({ ...skill, trusted: skill.source !== "native" && skill.status !== "archived" })) } });
    expect(ids()).not.toContain("skills-trust-all");
  });

  test("tools are only looked at where they cannot be managed", async () => {
    /** What another machine's user or a browser's may do to the mods all the same (`src/core/command_table.odin`): stop them, and look; and take back the last change. */
    const ANYONES = ["set_mods_paused", "mod_check", "restart_without_mods", "ledger_undo"];
    const local = ["mods-reload", "mods-pause", "mods_enabled-switch", ...["guardrails", "shell", "agents", "model_rules", "memory", "action_items"].map((name) => `pi_ext_${name}-switch`)];
    for (const scope of ["0", "1"] as const) {
      const off = new Set<string>();
      for (let tab = 0; tab < TABS.tools.length; tab++) {
        for (const paused of [false, true]) {
          const show = async () => {
            await start({ ...CORE, settings: { ...settings, can_manage_tools: false, safety: { ...settings.safety, mods_paused: paused } } });
            await open("tools");
            view.scope.set_value(scope);
            view.set(cx, { tab, unfolded: "skill-0" });
            view.refresh();
            await settle();
            rig.sent = [];
          };
          await show();
          for (const one of named("Switch")) expect([scope, tab, one.args[0], last(one, "disabled")]).toEqual([scope, tab, one.args[0], true]);
          const controls = draw().filter(({ component }) => component === "Button" || component === "Switch");
          for (const one of controls) if (last(one, "disabled")) off.add(one.args[0]);
          expect(ids().filter((id) => /-(add|edit|adopt-all|off|revert)$/.test(id) && !id.startsWith("mcp-"))).toEqual([]);
          // and whatever can still be pressed changes nothing that is this Mac's to change
          for (const { args } of controls.filter((one) => one.component === "Button" && !last(one, "disabled"))) {
            await show();
            await press(args[0]);
            if (view.sure.is_open()) await sure();
            for (const { type, ...rest } of changes()) if (type !== "open_file") expect([args[0], type, ANYONES.includes(type) && rest.paused !== false]).toEqual([args[0], type, true]);
          }
        }
      }
      expect(local.filter((id) => !off.has(id))).toEqual([]);
    }
    // nor is anything switched or added where they are on
    const off = new Set<string>();
    for (const [name, show] of SCENES.filter(([name]) => /^(library|project_tools)/.test(name))) {
      for (const detail of [{}, { unfolded: "about" }]) {
        await start({ ...CORE, settings: { ...settings, can_manage_tools: false } });
        replies.catalog_list = { ...REPLIES.catalog_list, tools: [...REPLIES.catalog_list.tools, { ...tool("skill:other", "skills"), resolution: { ...tool("skill:other", "skills").resolution, on: false } }] };
        await open("library");
        show();
        view.refresh();
        await settle();
        view.set(cx, detail);
        for (const one of [...named("Switch"), ...named("Button"), ...named("IconButton")]) if (last(one, "disabled")) off.add(one.args[0]);
        expect([name, named("Switch").filter((one) => !last(one, "disabled"))]).toEqual([name, []]);
        expect([name, ids().filter((id) => /^(skill|profile)-\d/.test(id))]).toEqual([name, []]); // nothing to do with the tool itself
      }
    }
    for (const id of ["default-on", "place-1-on", `place-${CHATS}-inherit`, "everywhere-on", "everywhere-inherit", "tool-1-add", "tools-policy-on", "tools-policy-inherit"]) expect([id, off.has(id)]).toEqual([id, true]);
  });

  test("each agent is offered only what the core does for it", async () => {
    const core = (path: string) => read(`../../src/core/${path}`);
    // `update_bar`: whose tabs can be restarted onto a newer version
    const updates = ["claude", "codex", "copilot"].filter((id) => core(`harness_${id}.odin`).includes("update_bar = true"));
    await open("harnesses/pi");
    for (const { id } of settings.harnesses) {
      view.set(cx, { harness: id });
      expect([id, ids().filter((id) => id.endsWith("-restart-go"))]).toEqual([id, id === "pi" || updates.includes(id) ? [`${id}-restart-go`] : []]);
    }
    view.set(cx, { harness: "claude" });
    rig.sent = [];
    await press("claude-restart-go");
    expect(changes()).toEqual([{ type: "claude_restart_changed", harness: "claude", update: true }]);

    const refused = core("harness_overlay.odin").match(/if c\.harness != \.(\w+) && c\.harness != \.(\w+) && c\.harness != \.(\w+) \{/)!;
    await open("harnesses/rules");
    await press("overlay-add");
    expect(field("harness").options.map(({ value }: any) => value).sort()).toEqual(refused.slice(1).map((name) => name.toLowerCase()).sort());
  });

  test("MCP servers are listed, with the way to change them where they are kept", async () => {
    await open("tools");
    view.set(cx, { tab: 1 });
    expect(named("SettingRow", "mcp-0")[0].args[1]).toBe("docs");
    await press("mcp-claude-add");
    expect(copied).toEqual(["claude mcp add --scope user <name> -- <command>"]);
    expect(changes()).toEqual([]);
    expect(ids()).not.toContain("mcp-0-open"); // "user" is no file
    update({ settings: { ...settings, mcp_servers: [{ ...settings.mcp_servers[0], origin: "/home/me/.claude.json" }] } });
    await press("mcp-0-open");
    expect([changes(), view.shell.is_open()]).toEqual([[{ type: "open_file", path: "/home/me/.claude.json" }], false]);
  });

  test("a skill is saved over the file that was read, and only over it", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    await press("skill-0-edit");
    await fill({ body: "1. New\n2. Steps\n" });
    expect(changes()).toEqual([
      { type: "skill_list", edit_path: "/s/review/SKILL.md" },
      { type: "skill_write", op: "update", name: "review", description: "Reviews", body: "1. New\n2. Steps\n", expected_version: 3, expected_path: EDIT.path, expected_hash: "h" },
    ]);
  });

  test("a subagent keeps the rules that were not touched", () => {
    const values = { text: "Do.", description: "Works", mode: "writer", model: "", thinking: "high", harnesses: "pi", tools: "", skills: "", mcp_servers: "" };
    const same = { type: "subagent_profile_set", role: "worker", scope: "global", project_cwd: "", text: `${PROFILE.frontmatter}Do.`, expected_hash: "h1", expected_path: PROFILE.path };
    expect(profileChange(PROFILE, values)).toEqual(same);
    expect(profileChange(PROFILE, { ...values, harnesses: "", tools: "read, bash", mode: "read-only" })).toEqual({ ...same, mode: "read-only", harnesses: [""], tools: ["read", "bash"] });
  });
});

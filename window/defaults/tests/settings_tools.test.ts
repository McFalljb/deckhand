// Settings: skills, subagents and MCP servers. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { last, all } from "./load";
import { CORE, EDIT, PROFILE, REPLIES, TABS, at, begin, changes, chosen, command, copied, cx, does, draw, failed, field, fill, harness, hold, ids, named, open, press, profileChange, question, ran, replies, rig, scope, sent, settings, settle, start, sure, toasts, tool, update, view } from "./settings";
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

  test("the tools are found by name, agent and state", async () => {
    await open("tools");
    const shown = () => named("SettingRow").map(({ args }) => args[0]).filter((id) => /^skill-\d$/.test(id));
    const cut = (state: string, harness = "", words = "") => (view.filters.state.set_value(state), view.filters.harness.set_value(harness), view.finder.set_value(words), shown());
    expect(cut("all")).toEqual(["skill-0", "skill-1", "skill-2", "skill-3"]);
    expect(cut("all", "", "/s/draft")).toEqual(["skill-1"]);
    expect(cut("archived")).toEqual(["skill-2"]);
    expect(cut("review")).toEqual(["skill-0"]);
    expect(cut("all", "codex")).not.toContain("skill-3"); // Claude Code's own
    expect(cut("local")).toEqual([]);
    expect(named("Text", "None that the filters leave.").length).toBeGreaterThan(0);
    await press("tools-clear");
    expect(shown()).toHaveLength(4);
  });

  test("when the project of the tools goes, the library's are read", async () => {
    await open("tools");
    await scope("2");
    rig.sent = [];
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    await settle();
    expect(sent).toContainEqual({ type: "catalog_list", project_id: 0 });
    expect(view.catalog.tools).toHaveLength(REPLIES.catalog_list.tools.length);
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
      for (let tab = 0; tab < TABS.tools.indexOf("Project setups"); tab++) {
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
  });

  test("a mod is approved in Deckhand's own prompt: here it says so, and shows the way", async () => {
    await open("tools");
    view.set(cx, { tab: 4 });
    const about = (i: number) => [named("SettingRow", `mod-${i}`)[0]].map((one) => [last(one, "description"), all(one.args[2]).find(({ component }) => component === "StatusPill")!.args[1]])[0];
    expect(about(0)).toEqual(["May use: exec · Deckhand asks you itself before this version runs.", "Needs your approval"]);
    expect(about(1)).toEqual(["May use: ui", "On"]);
    expect(about(2)).toEqual(["It runs again after you approve it in Deckhand's own prompt.", "Off"]);
    expect(about(3)).toEqual(["It runs again after you approve it in Deckhand's own prompt.", "Stopped after errors"]);
    expect(ids().filter((id) => /^mod-\d-page$/.test(id))).toEqual(["mod-0-page", "mod-2-page", "mod-3-page"]);
    await press("mod-0-page");
    expect([ran, changes(), view.shell.is_open()]).toEqual([["show_mods"], [], false]);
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

describe("lists with much in them", () => {
  const KINDS = ["skills", "prompts", "extensions", "subagents"];
  const many = <T>(count: number, make: (i: number) => T) => Array.from({ length: count }, (_, i) => make(i));
  /** `size` of all there is: 1 is 120 skills, 100 that were removed and 200 tools in the catalog, and as much of the rest. */
  const load = (size = 1) => {
    const [half, full] = [60 * size, 100 * size];
    const skill = (i: number, more: any) => ({ id: `s${i}`, name: `s${i}`, status: "active", enabled: true, trusted: true, version: 1, path: `/s/s${i}/SKILL.md`, description: "Does", harness: "claude", projects: ["/code/one"], ...more });
    replies.adoption_list = { adoptions: many(full, (i) => ({ id: `b${i}`, kind: i % 2 ? "skill_removed" : "native_skill_removed", source_path: `/s/lost${i}`, restored: false })) };
    replies.catalog_list = {
      ...REPLIES.catalog_list,
      tools: many(200 * size, (i) => tool(["skill:s", "prompt:pi:p", "extension:e", "subagent:a"][i % 4] + (i >> 2), KINDS[i % 4])),
    };
    update({
      workspaces: { selected: 1, items: [...CORE.workspaces.items, ...many(30, (i) => ({ id: 100 + i, name: `p${i}`, label: `p${i}`, group: "projects", cwd: `/code/p${i}` }))] },
      settings: {
        ...settings,
        skills: [...many(half, (i) => skill(i, { source: "deckhand" })), ...many(half, (i) => skill(half + i, { source: "native" }))],
        plugins: many(full, (i) => ({ harness: "claude", account: "", name: `p${i}`, enabled: true })),
        mcp_servers: many(full, (i) => ({ harness: "claude", account: "", name: `m${i}`, transport: "stdio", origin: "/x" })),
        subagent_profiles: many(half, (i) => ({ id: `a${i}`, name: `a${i}`, role: `a${i}`, scope: "global", path: `/a/a${i}.md`, hash: "h", project_cwd: "" })),
        subagent_native: many(half, (i) => ({ name: `n${i}`, harness: "claude", scope: "global", path: `/n/n${i}.md` })),
      },
    });
  };
  /** Of each card, how many rows of a list it has. */
  const listed = () => Object.fromEntries(named("SettingsGroup").map((card) => [card.args[0], card.calls.flatMap(({ args }) => args.flat()).filter((one) => one?.drawn?.component === "SettingRow" && /-\d+$/.test(one.drawn.args[0])).length]));
  const PLACES = ["tools", "tools/MCP servers", "tools/Extensions & plugins", "tools/Subagents"];

  test("shows no more than a page of any list, and one row for all that was removed", async () => {
    load();
    await open("tools");
    expect(listed()).toMatchObject({ "Shared skills": 25, "In the agents' own folders": 25, Removed: 0, Prompts: 25 });
    expect(named("SettingRow").filter(({ args }) => String(args[0]).startsWith("removed")).map(({ args }) => args[1])).toEqual(["Removed backups (100)"]);
    await open("tools/MCP servers");
    expect(listed()["Claude Code's MCP servers"]).toBe(25);
    await open("tools/Extensions & plugins");
    expect(listed()).toMatchObject({ Plugins: 25 });
    await open("tools/Subagents");
    expect(listed()).toMatchObject({ Subagents: 25, "In the agents' own folders": 25 });
  });

  test("shows more when asked, and starts again for another tab, project or filter", async () => {
    load();
    await open("tools");
    const shown = () => listed()["Shared skills"];
    const more = () => named("Button").filter(({ args }) => args[0] === "page-skills").map((one) => last(one, "label"))[0];
    expect(more()).toBe("Show more (35 remaining)");
    const RESETS: [string, () => any][] = [
      ["a filter", async () => { view.filters.state.set_value("local"); last(named("Select", view.filters.state)[0], "on_change")("local", cx); }],
      ["the filters gone", () => press("tools-clear")],
      ["words", () => view.finder.set_value("s")],
      ["a project", () => scope("1")],
      ["a tab", async () => { view.turn(cx, { tab: 1 }); view.turn(cx, { tab: 0 }); }],
      ["a page", async () => { view.show("web", cx); view.show("tools", cx); }],
    ];
    for (const [name, reset] of RESETS) {
      await press("page-skills");
      expect([name, shown(), more()]).toEqual([name, 50, "Show more (10 remaining)"]);
      await reset();
      await settle();
      expect([name, shown()]).toEqual([name, 25]);
    }
    view.finder.set_value("");
    await press("page-skills");
    await press("page-skills");
    expect([shown(), more()]).toEqual([60, undefined]); // all of them, each once
    expect(new Set(ids()).size).toBe(ids().length);

    await press("removed-more");
    expect(listed().Removed).toBe(20);
    expect(last(named("Button", "page-removed")[0], "label")).toBe("Show more (80 remaining)");
    await press("page-removed");
    expect(listed().Removed).toBe(40);
    rig.sent = [];
    await press("removed-39-restore");
    expect(changes()).toEqual([{ type: "adoption_restore", id: "b39" }]);
    await press("removed-more");
    expect(listed().Removed).toBe(0);
  });

  test("a draw asks the window for no more, however much there is, and is quick", async () => {
    /** Draws a place, and says how often a control was asked for its value, and how long the quickest of a few took. */
    const cost = async (place: string, size: number) => {
      await start();
      load(size);
      await open(place);
      await scopeTo(place);
      let asked = 0;
      for (const one of [view.finder, view.projectSearch, view.scope, view.filters.state, view.filters.harness]) {
        const { value } = one;
        one.value = () => (asked++, value());
      }
      view.render(cx);
      const reads = asked;
      const took = Array.from({ length: 5 }, () => { const from = Bun.nanoseconds(); view.render(cx); return (Bun.nanoseconds() - from) / 1e6; });
      return { reads, ms: Math.min(...took) };
    };
    const scopeTo = async (place: string) => { if (place.startsWith("tools")) await scope("1"); };
    for (const place of PLACES) {
      const [one, ten] = [await cost(place, 1), await cost(place, 10)];
      expect([place, ten.reads]).toEqual([place, one.reads]);
      expect([place, one.reads < 25]).toEqual([place, true]);
      expect([place, one.ms < 20]).toEqual([place, true]);
    }
  });
});

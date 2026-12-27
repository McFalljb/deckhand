// What is true of all of Settings' pages, as long as some are on the old core (settings.ts). The frame's own tests are in
// settings.test.ts, on the new one. Whoever moves the last page moves what is left here, too.
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { all, type Drawn, last } from "./load";
import { ACTIONS, at, begin, changes, command, COMMANDS, CORE, cx, DETAILS, does, draw, escape, field, FILES, focus, focuses, harness, harnessState, hold, ICONS, ids, index, layers, mounted, named, open, PANEL, press, ran, read, readLimit, redrawn, REGISTRY, REPLIES, rig, SCENES, scope, sent, Settings, settings, settle, setUi, shell, start, state, steps, sure, tool, update, view } from "./settings";
beforeEach(begin);

describe("open and closed", () => {
  test("what is read when it opens is drawn when it comes, though a selector asked for it", async () => {
    view.page = "tools";
    setUi({ settings_open: true });
    expect(sent.map(({ type }) => type)).toEqual(["set_focus", "catalog_list", "adoption_list"]);
    [rig.redrawn, rig.notified] = [0, 0];
    await settle();
    expect(redrawn).toBeGreaterThan(0); // `cx.notify()` would draw nothing here
    expect(named("Button", "prompts-0-open")).toHaveLength(1); // of the catalog
  });
});

describe("the pages", () => {
  beforeEach(() => open());
  const marked = () => named("Row").filter((one) => last(one, "label") === "The setting you looked for");

  test("each says something, before the core has and after", async () => {
    const titles = () => named("SettingsGroup").map((one) => one.args[0]);
    for (const [name, show] of SCENES) {
      show();
      view.refresh();
      await settle();
      expect([name, titles().length > 0]).toEqual([name, true]);
    }

    await start({ ui: { settings_open: true } });
    for (const [name, show] of SCENES) {
      show();
      expect([name, titles().length + named("EmptyState").length > 0]).toEqual([name, true]);
    }
  });

  test("every switch of the core's registry is on one of them, once, but for what it moves back itself", () => {
    const seen = SCENES.flatMap(([, show]) => (show(), ids()));
    for (const { id } of REGISTRY.filter(({ kind }) => kind === "Switch")) expect([id, seen.filter((one) => one === `${id}-switch`).length]).toEqual([id, ["separate_core", "prompt_recall_enabled"].includes(id) ? 0 : 1]);
  });

  test("all that is found is there to be marked, whatever the core has", async () => {
    const CORES: [string, any][] = [
      ["all", CORE],
      ["nothing yet", { settings: { items: settings.items } }],
      ["another machine's", { ...CORE, settings: { ...settings, can_manage_tools: false, machines: { enabled: false, items: [] }, web: { enabled: false, devices: [] } } }],
    ];
    for (const [name, core] of CORES) {
      await start({ ...core, ui: { settings_open: true } });
      for (const one of index().filter(({ id }: any) => id)) {
        view.go(cx, one);
        await settle();
        const absent = name === "nothing yet" && (one.place.startsWith("harnesses.") || one.place === "project" || one.id === "sound-finished" || one.id === "notify_grid" || one.id === "confirm_close" || one.id === "confirm_policy");
        if (!absent) expect([name, one.id, marked().length]).toEqual([name, one.id, 1]);
      }
    }
  });

  test("every icon is in the window", () => {
    const drawn = SCENES.flatMap(([, show]) => DETAILS.flatMap((detail) => (show(), view.set(cx, detail), draw())));
    const icons = new Set(drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0]))));
    expect(icons.size).toBeGreaterThan(20);
    expect([...icons].filter((icon) => !ICONS.has(icon))).toEqual([]);
  });

  test("every page draws where nothing is yet: no project, no session, no agent but those looked for", async () => {
    await start({ ...CORE, workspaces: { selected: 0, items: [], recent_folders: [] }, sessions: { ...CORE.sessions, open: [], current: 0 } });
    await open();
    for (const [name, show] of SCENES) {
      show();
      await settle();
      expect([name, draw().length > 0]).toEqual([name, true]);
    }
  });

  test("ids are said once, and a state is drawn in one place, on every page and in every form", async () => {
    const check = (where: string) => {
      const [said, states] = [ids(), mounted(draw())];
      expect([where, said.filter((id, i) => said.indexOf(id) !== i)]).toEqual([where, []]);
      expect([where, states.filter((one, i) => states.indexOf(one) !== i).map(({ kind, args }) => [kind, ...args])]).toEqual([where, []]);
    };
    for (const [name, show] of SCENES) {
      for (const detail of DETAILS) {
        show();
        view.set(cx, detail);
        check(name);
      }
    }
    // there and back again: the same states, not new ones
    const states = () => mounted(draw());
    at("atlas", "Jobs")();
    const first = states();
    at("appearance")();
    expect(states().length).not.toBe(first.length);
    at("atlas", "Jobs")();
    expect(states().every((one, i) => one === first[i])).toBe(true);
    view.set(cx, { page: "harnesses", harness: "agy", unfolded: "" });
    await press("agy-account-add");
    check("a form over a page");
  });
});

describe("an answer that comes late", () => {
  const gone = () => {
    expect([view.shell.is_open(), view.dialog.is_open(), layers, view.form, view.pairing]).toEqual([false, false, [], null, null]);
    expect(draw().map(({ component }) => component)).toEqual(["div"]);
  };
  /** Everything that reads before it opens a form, and what it reads. */
  const FORMS: [string, any, string][] = [
    ["instructions", {}, "instructions-pi-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-edit"], ["tools", { unfolded: "skill-0" }, "skill-0-share"],
    ["tools", { unfolded: "skill-3" }, "skill-3-adopt"], ["tools", {}, "skills-adopt-all"], ["tools", { tab: 3, unfolded: "profile-0" }, "profile-0-edit"],
  ];

  test("opens no form over a window that has closed Settings, or has opened it anew", async () => {
    for (const [page, more, id] of FORMS) {
      for (const again of [false, true]) {
        await start();
        await open(page);
        view.set(cx, more);
        const type = await (async () => {
          await press(id);
          const { type } = changes()[0];
          expect([id, view.dialog.is_open()]).toEqual([id, true]); // when nobody closes it
          view.dialog.commit();
          await settle();
          return type;
        })();
        const answer = hold(type);
        await press(id);
        await escape();
        if (again) await open(page);
        await answer();
        if (again) expect([id, view.dialog.is_open(), view.form]).toEqual([id, false, null]);
        else gone();
      }
    }
    await start();
    view.ask(cx, { title: "Any", submit: "Go", fields: [], run: () => [] });
    gone();
  });

  test("leaves no pairing code behind", async () => {
    await open("web");
    for (const again of [false, true]) {
      const answer = hold("web_pair");
      await press("web-pair-go");
      await escape();
      if (again) await open("web");
      await answer();
      if (!again) gone();
      expect(view.pairing).toBeNull();
      await open("web");
      expect(named("Text", "ABC-123")).toEqual([]);
    }
  });

  test("does not replace a newer form", async () => {
    await open("tools");
    view.set(cx, { unfolded: "skill-0" });
    const [first, second] = [hold("skill_list"), hold("skill_list")];
    await press("skill-0-edit");
    await press("skill-0-share");
    await second();
    expect(view.form.title).toBe("Who gets review");
    field("every").set_value("some");
    field("harnesses").set_value("pi");
    await first();
    expect([view.form.title, field("harnesses").value()]).toEqual(["Who gets review", "pi"]);
    // nor one that needed nothing read, nor comes after that was closed
    for (const close of [false, true]) {
      await start();
      await open("tools");
      view.set(cx, { unfolded: "skill-0" });
      const late = hold("skill_list");
      for (const id of close ? ["skill-add", "skill-0-edit"] : ["skill-0-edit", "skill-add"]) await press(id);
      if (close) (view.dialog.close(), await settle());
      await late();
      expect(view.form?.title).toBe(close ? undefined : "New skill");
    }
  });

  test("does not replace what was read after it", async () => {
    const list = (id: string) => ({ ...REPLIES.catalog_list, tools: [tool(id, "extensions")] });
    const shown = () => view.catalog.tools.map(({ name }: any) => name);
    await open("tools");
    const [first, second] = [hold("catalog_list"), hold("catalog_list")];
    view.refresh();
    view.refresh();
    await second(list("new"));
    await first(list("old"));
    expect(shown()).toEqual(["new"]);
    // nor what was read when it was open before
    const before = hold("catalog_list");
    view.refresh();
    await escape();
    [rig.redrawn, rig.sent] = [0, []];
    await before(list("before"));
    expect([shown(), redrawn]).toEqual([["new"], 0]);
    for (const [page, type, keeps] of [["tools", "adoption_list", "backups"], ["safety", "grant_list", "access"]]) {
      await open(page);
      const [first, second] = [hold(type), hold(type)];
      view.refresh();
      view.refresh();
      await second({ mark: 2 });
      await first({ mark: 1 });
      expect([type, view[keeps]]).toEqual([type, { mark: 2 }]);
    }
  });

  test("does not replace the plan of the agent that was asked for after it, nor bring one back", async () => {
    const plan = (text: string) => ({ plans: [{ layers: [], conflicts: [], managed_text: text }] });
    await open("instructions");
    const [first, second, third] = [hold("instruction_plan"), hold("instruction_plan"), hold("instruction_plan")];
    await press("instructions-pi-plan");
    await press("instructions-claude-plan");
    await second(plan("claude's"));
    await first(plan("pi's"));
    expect([view.planned.harness, view.planned.plan.managed_text]).toEqual(["claude", "claude's"]);
    await press("instructions-pi-plan");
    await press("instructions-claude-hide");
    await third(plan("pi's"));
    expect(view.planned).toBeNull();
    const last = hold("instruction_plan");
    await press("instructions-pi-plan");
    await escape();
    await last(plan("pi's"));
    expect(view.planned).toBeNull();
  });

  test("what the pages show is read once, also when the core points elsewhere at once", async () => {
    const reads = () => sent.filter(({ type }) => type === "catalog_list").length;
    focus("settings:skills");
    await settle();
    expect(reads()).toBe(1);
    await escape();
    rig.sent = [];
    view.page = "tools";
    setUi({ settings_open: true }); // the core then says it has its focus there
    await settle();
    expect([reads(), focuses()]).toEqual([1, ["settings"]]);
  });
});

/** What only Deckhand's own prompt sends (`refusal` in `window/src/host.rs`). */
const NEVER = [...read("../src/host.rs").match(/if matches!\(\s*kind,([^)]+)\)/s)![1].matchAll(/"(\w+)"/g)].map(([, type]) => type);
/** Commands of the core that `schema/released-v1.json` has not yet: out of here, and of the panel's cast, when it does. */
const UNRELEASED = new Map<string, Map<string, boolean>>();
/** The window's own, which the core never hears of (`window/src/editor_file.rs`). */
const OWN = new Map([["set_editor", new Map(Object.keys(CORE.ui.editor).filter((key) => key !== "problem" && key !== "path").map((key) => [key, false]))]]);
/** Arguments the core takes and its list of commands leaves out (`command_harness` in `src/core/harness.odin`). */
const UNLISTED: Record<string, string[]> = { new_claude_session: ["harness"] };

test("what the panel sends that has no type yet is the core's, and approving a mod is not in it", () => {
  expect(NEVER).toEqual(expect.arrayContaining(["mod_approve", "mod_propose"]));
  for (const file of FILES) for (const type of NEVER) expect([file, readFileSync(`${PANEL}/${file}`, "utf8").includes(type)]).toEqual([file, false]);
  for (const [type, args] of UNRELEASED) {
    expect(read("../../src/core/command_table.odin")).toContain(`{type = "${type}", args = "${[...args.keys()].join(", ")}"`);
    expect([type, COMMANDS.has(type)]).toEqual([type, false]);
  }
  expect(read("../../src/core/harness.odin")).toMatch(/case New_Claude_Session: +return c\.harness, true/);
  for (const [type, args] of Object.entries(UNLISTED)) for (const arg of args) expect([type, arg, COMMANDS.get(type)!.has(arg)]).toEqual([type, arg, false]); // or it goes from here
});

test("whatever is pressed, on any page, is a command the core has, with its arguments", async () => {
  const types = new Set<string>();
  const check = () => {
    for (const { type, ...args } of sent) {
      types.add(type);
      expect(NEVER).not.toContain(type);
      const known = COMMANDS.get(type) ?? OWN.get(type) ?? UNRELEASED.get(type);
      expect([type, Boolean(known)]).toEqual([type, true]);
      expect([type, Object.keys(args).filter((arg) => !known!.has(arg) && !UNLISTED[type]?.includes(arg)), [...known!].filter(([arg, needed]) => needed && args[arg] === undefined).map(([arg]) => arg)]).toEqual([type, [], []]);
      expect([type, "confirm" in args, "confirm_token" in args]).toEqual([type, false, false]); // the window's own to send
    }
    for (const id of ran) expect([id, ACTIONS.has(id)]).toEqual([id, true]);
    [rig.sent, rig.ran] = [[], []];
  };
  const given: Record<string, (one: Drawn) => any[]> = { on_click: () => [{}, cx], on_change: (one) => [one.component === "Select" ? "1" : true, cx], on_select: () => [1, cx], on_save: () => ["5", cx], on_confirm: () => [cx], on_submit: () => [cx] };

  // what can be pressed, each with a name: what it is, what it says, and which of those that are and say the same
  const handlers = () => {
    const seen = new Map<string, number>();
    const drawn = draw();
    const list = new Set(drawn.find((one) => one.component === "ListDetailShell")!.calls.filter(({ name }) => name === "row").flatMap(({ args }) => all(args[0])));
    return drawn.filter((one) => !last(one, "disabled")).flatMap((one) => one.calls.filter(({ name }) => given[name]).map(({ name, args }) => {
      const what = JSON.stringify([one.component, name, one.args.filter((arg) => typeof arg === "string"), last(one, "label"), last(one, "title")]);
      seen.set(what, (seen.get(what) ?? 0) + 1);
      return { one, name, does: args[0], listed: list.has(one), key: `${what} ${seen.get(what)}` };
    }));
  };
  for (const scope of ["0", "1", "2"]) { // the second project has a setup
    const gone = new Set<string>(); // the pages of the list, which are gone to from every page for the first project, and once for each other
    for (const [, show] of SCENES) {
      const reset = async (detail: any) => {
        await start();
        await open();
        view.scope.set_value(scope);
        view.grantee.set_value("1");
        show();
        view.refresh();
        await settle();
        view.set(cx, { verified: REPLIES.skill_verify, ...detail });
        rig.sent = [];
      };
      await reset({});
      const plain = handlers();
      const known = new Set(plain.map(({ key }) => key));
      // a detail is pressed for what it brings: the rest of its page is pressed without it
      const pressed = DETAILS.flatMap((detail: any) => {
        if (Object.keys(detail).length === 0) return plain.flatMap(({ key, listed }, i) => (listed && scope !== "0" && gone.size === gone.add(key).size ? [] : [[detail, i]]));
        const was = Object.fromEntries(Object.keys(detail).map((key) => [key, view[key]]));
        view.set(cx, detail);
        const brought = handlers().flatMap(({ key }, i) => (known.has(key) ? [] : [[detail, i]]));
        view.set(cx, was);
        return brought;
      });
      for (const [detail, i] of pressed) {
        await reset(detail);
        const { one, name, does } = handlers()[i];
        expect([one.component, one.args[0], name, typeof does(...given[name](one))?.then]).toEqual([one.component, one.args[0], name, "undefined"]); // the runtime takes no promise from a callback
        await settle();
        if (view.sure.is_open()) await sure();
        if (view.form) {
          for (const { key, optional, state } of view.form.fields) if (!optional && !state.value()) state.set_value(({ port: "80", dir: "/x" } as any)[key] ?? "x");
          const spare = view.form.fields.find(({ state, kind }: any) => kind === "text" && !state.value());
          if (view.missing()) spare?.state.set_value("x");
          expect([view.form.title, view.missing()]).toEqual([view.form.title, ""]);
          last(named("FormModal", view.dialog)[0], "on_submit")(cx);
        }
        await settle();
        check();
      }
    }
  }
  // each of these is somewhere to be pressed
  for (const type of [
    "set_theme", "set_appearance", "set_text_size", "set_terminal_text_size", "set_reduce_motion", "set_dim_panes", "set_layout", "open_workspace", "set_home_dir", "set_folder", "setup_sheet", "set_keep_sessions", "set_tidy_projects",
    "set_pi_path", "set_harness_model", "set_harness_flags", "set_claude_default_flags", "set_claude_usage", "set_project_harness", "reset_project_harnesses", "add_claude_account", "rename_claude_account", "set_claude_account_default", "remove_claude_account",
    "add_antigravity_account", "rename_antigravity_account", "set_antigravity_account_default", "remove_antigravity_account", "install_agy", "harness_overlay_set", "harness_overlay_approve", "harness_overlay_remove", "instructions_set", "set_agent_name", "set_agent_model",
    "catalog_set_activations", "catalog_set_policy", "skill_write", "skill_set_scope", "skill_graduate", "skill_trust_assets", "skill_verify", "skill_remove", "skill_purge", "skill_adopt", "skills_adopt_all", "skills_trust_all", "setup_template_save", "setup_template_apply", "setup_template_sync", "setup_template_unlink", "instruction_plan", "instructions_adopt", "adoption_restore", "adoption_purge", "prompt_create", "set_pi_extension",
    "subagent_profile_create", "subagent_profile_set", "subagent_profile_clone", "subagent_profile_archive", "subagent_profile_purge", "subagent_adopt", "subagents_adopt_all", "set_mods_enabled", "set_mods_paused", "mod_disable", "mod_revert", "mod_reload", "mod_check", "restart_without_mods",
    "set_permission_level", "set_safety_dial", "set_confirm_policy", "set_close_confirm", "set_job_limits", "jobs_pause", "set_memory_fts_retention", "set_project_memory_link", "set_atlas_learns", "grant_create", "grant_narrow", "grant_pause", "grant_resume", "grant_revoke", "grant_undo_group", "ledger_undo", "copy_control_token",
    "set_web_access", "set_web_listen", "web_pair", "web_revoke", "set_remote_machines", "set_machines_reachable",
    "new_claude_session", "new_chat", "open_file", "create_file", "reveal_in_finder", "copy_control_token", "set_notifications", "set_notify", "update_check", "update_download", "update_later", "update_skip", "set_update_check",
  ])
    expect([type, types.has(type)]).toEqual([type, true]);
}, 240_000); // (five seconds of work: a minute was not enough on a Mac with a load of 200)

describe("what is worked out", () => {
  test("a harness's state and its steps", () => {
    const of = (more: any) => harnessState(harness("pi", more))[1];
    expect([of({}), of({ pending: true, installed: false }), of({ installed: false, state: "missing" }), of({ state: "too_old" }), of({ signed_out: true }), of({ state: "error" })]).toEqual(["Installed", "Checking…", "Not installed", "Update needed", "Signed out", "Not loaded"]);
    const done = (more: any) => steps("claude", harness("claude", more)).map((step: any) => step.done);
    expect([done({}), done({ installed: false }), done({ signed_out: true }), done({ update_available: true })]).toEqual([[true, true, true], [false, false, false], [true, true, false], [true, false, true]]);
    const update = (more: any) => steps("pi", harness("pi", { update_available: true, ...more }))[1];
    expect(update({ update_command: "nix profile upgrade pi", update_note: "Installed with nix: update it there" })).toMatchObject({ command: "nix profile upgrade pi", text: "Update it: this version is too old for Deckhand · Installed with nix: update it there" });
    // a released core says neither: as it was
    expect(update({})).toEqual({ id: "version", done: false, text: "Update it: this version is too old for Deckhand", command: steps("pi", harness("pi", { installed: false }))[0].command });
  });

  test("a limit is a number the core takes", () => {
    expect(readLimit("max_cost", "0.5")).toEqual([0.5, ""]);
    expect(readLimit("stall", " 1 ")).toEqual([1, ""]);
    for (const [id, text] of [["stall", "0"], ["max_turns", "1.5"], ["day", "-1"], ["day", ""], ["day", "x"], ["day", "Infinity"], ["max_turns", "1e10"]]) expect([id, text, readLimit(id, text)[0]]).toEqual([id, text, null]);
  });
});

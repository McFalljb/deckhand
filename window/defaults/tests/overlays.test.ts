// The overlays: the palette, the launcher, Go to file, the welcome, ⌃Tab's list. (What draws them: overlays.ts.)
import { describe, expect, test } from "bun:test";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last } from "./load";
import {
  ACTIONS, button, choose, core, EDITOR_KEYS, escape, focus, form, LATER, layer, looks, model, mountedOnce, named, of, opened, own, press, project, ran, read, redraws, refuse, REPO, row, SEEN, sent, session, settle, setUi, show, start, STARTS, store, submit, tab, texts, toasts, ui, view, cx,
} from "./overlays";

const OFF = { core: { state: "offline" } }, ON = { core: { state: "connected" } };

test("the scripts keep to the kit, with no exception and no `any`", () => {
  for (const name of ["main", "model", "find", "recent", "setup", "machines"]) {
    const source = read(`panels/overlays/${name}.js`);
    expect([name, lint(source, `overlays/${name}.js`), source.includes("kit-lint-allow"), /\{(any|\*)\}|\bany\b[\[>|]/.test(source)]).toEqual([name, [], false, false]);
  }
});

test("take no room and send nothing while nothing is open; what the core says then draws nothing", async () => {
  await start();
  const [root] = [view.render(cx).drawn];
  expect([opened(), root.calls.map((call: any) => call.name), sent]).toEqual([[], ["absolute", "top_0", "left_0", "when", ...Array(6).fill("child")], []]);
  mountedOnce();
  const news = [
    { sessions: { ses_7: session(7, "Another name", { used: 100 }) } }, { projects: { prj_2: project("prj_2", "site") }, workspaces: { recent: [{ folder: "/work/x", name: "x", missing: false }] } },
    { start: { last: "pi" } }, { settings: { memory_days: 30 } }, { docs: {} },
  ];
  for (const [name, drawn] of [["", [false, false, false]], ["new_menu_open", [true, true, true]]] as const) {
    await start(name ? { [name]: true } : {});
    for (const [i, views] of news.entries()) {
      const count = redraws;
      show(views);
      await settle();
      expect([name, Object.keys(views), redraws > count]).toEqual([name, Object.keys(views), drawn[i] ?? false]);
    }
  }
});

test("⌃Tab's list is there while the window says so, at the tab it says, and draws again for nothing else", async () => {
  const many = Array.from({ length: 30 }, (_, i) => tab(i + 1, { kind: "shell", state: "at_prompt" }));
  Object.assign(many[1], { title: "a.rs", shows: { kind: "doc", view: "editor", path: "a.rs", doc: "doc_1" } });
  Object.assign(many[2], { mark: "waiting" });
  const doc = { doc: "doc_1", path: "a.rs", rev: 3, saved: 1, disk: "same", line_end: "lf", readonly: false, tabs: ["tab_2"], recovery: "kept" };
  await start({}, { tabs: Object.fromEntries(many.map((one) => [one.tab, one])), docs: { doc_1: doc } });
  const rows = () => named("HeldList").flatMap(({ calls }) => calls.filter(({ name }) => name === "option").map(({ args }) => [args[0], args[2]]));
  expect(rows()).toEqual([]);
  setUi({ tab_switcher: { tabs: ["tab_3", "tab_2", "tab_99", "tab_1"], at: 1 } });
  // (99 has closed, and the core shows it no more)
  expect(rows()).toEqual([["Tab 3, waiting for you", false], ["a.rs, unsaved changes", true], ["Tab 1", false]]);
  const was = redraws;
  show({ navigation: { left_width: 301 } });
  await settle();
  expect(redraws).toBe(was);
  show({ docs: { doc_1: { ...doc, saved: 3 } } });
  await settle();
  expect(rows()[1]).toEqual(["a.rs", true]);
  // of many, those around the one it is at
  for (const [at, first, end] of [[0, 1, 12], [15, 10, 21], [29, 19, 30]]) {
    setUi({ tab_switcher: { tabs: many.map((one) => one.tab), at } });
    const name = many[at].title;
    expect([rows().length, rows()[0][0], rows().at(-1)![0], rows().filter(([, chosen]) => chosen)]).toEqual([12, `Tab ${first}`, `Tab ${end}`, [[name, true]]]);
  }
  setUi({ tab_switcher: null });
  expect([rows(), sent]).toEqual([[], []]);
});

describe("opening and closing", () => {
  test("a palette opens with its field, and its field goes with it", async () => {
    await start({ palette_open: true });
    expect(opened()).toEqual(["palette_open"]);
    await escape("palette_open");
    expect([opened(), "palette_open" in ui()]).toEqual([[], false]);
    setUi({ palette_open: true });
    await settle();
    expect(opened()).toEqual(["palette_open"]);
  });

  test("one closed and asked for again before it is drawn opens again", async () => {
    await start();
    for (const target of ["new_session", "new_chat"]) {
      focus("");
      focus(`picker:${target}`);
      await settle();
      expect([target, opened()]).toEqual([target, ["new_menu_open"]]);
      await escape("new_menu_open");
      expect([opened(), sent.at(-1)]).toEqual([[], { type: "view.focus", widget: "" }]);
    }
  });

  test("one that opened before the core knew takes its focus back, however early it closes", async () => {
    for (const [name, at] of [["palette_open", "palette"], ["quick_open", "palette:open_file"]]) {
      await start({ [name]: true, [`${name}_pending`]: true });
      expect([opened(), sent]).toEqual([[name], []]);
      core.on("view.focus", () => LATER);
      await escape(name); // before the core said anything
      expect([opened(), sent]).toEqual([[], [{ type: "view.focus", widget: "" }]]);
      focus(at); // it says what was asked first
      await settle();
      expect(opened()).toEqual([]);
      focus("");
      core.finish(core.running("view.focus"), {});
      await settle();
      expect([opened(), name in ui(), `${name}_pending` in ui()]).toEqual([[], false, false]);
      focus(at); // and later it opens as ever
      await settle();
      expect(opened()).toEqual([name]);
    }
  });

  test("a shortcut's focus opens its layer, and is given back before what was chosen runs", async () => {
    await start();
    for (const [at, name] of [["palette", "palette_open"], ["palette:open_file", "quick_open"], ["picker:new", "new_menu_open"]]) {
      sent.length = 0;
      focus(at);
      await settle();
      expect([name, opened(), ui()[name]]).toEqual([name, [name], true]);
      await (name === "new_menu_open" ? escape(name) : choose(name, "settings"));
      expect([sent, opened()]).toEqual([[{ type: "view.focus", widget: "" }], []]);
    }
    expect(ran).toEqual(["settings", "settings"]);
  });

  test("the core's picker of projects is not the new session's form", async () => {
    await start({}, { navigation: { focus: "picker:projects" } });
    expect([opened(), sent, model.opensFor("picker:projects")]).toEqual([[], [], ""]);
    for (const target of ["", ":new", ":choose", ":new_session", ":new_chat", ":add_project"]) expect([target, model.opensFor(`picker${target}`)]).toEqual([target, "new_menu_open"]);
  });

  test("one that goes leaves what is over it, and what is typed there", async () => {
    await start({ welcome_open: true });
    setUi({ new_menu_open: true });
    await settle();
    view.title.set_value("Audit");
    setUi({ welcome_open: false });
    await settle();
    expect([opened(), view.title.value(), ui().new_menu_open]).toEqual([["new_menu_open"], "Audit", true]);
  });

  test("the project's search is asked for anew every time", async () => {
    await start();
    for (const [times, ask] of [[1, () => focus("project_search")], [2, () => focus("project_search")]] as const) {
      ask();
      await settle();
      expect([ui().ide_open, ui().ide_tab, ui().ide_search_focus, sent.at(-1)]).toEqual([true, "search", times, { type: "view.focus", widget: "" }]);
    }
    setUi({ palette_open: true });
    await settle();
    await choose("palette_open", "search_project");
    expect(ui().ide_search_focus).toBe(3);
  });

  test("a file the core opens shows the Explorer beside it; closing that leaves Files, and no other page", async () => {
    await start();
    setUi({ ide_open: true });
    await settle();
    setUi({ ide_open: false });
    await settle();
    expect(sent).toEqual([]);
    show({ desk: { left_tab: "files" } });
    await settle();
    expect([ui().ide_open, ui().ide_tab, "explorer_ask" in ui(), sent]).toEqual([true, "explorer", false, []]); // (the keyboard is the file's)
    setUi({ ide_open: false });
    await settle();
    expect(sent).toEqual([{ type: "view.left_tab", tab: "sessions", keep_layout: true }]);
    show({ desk: { left_tab: "jobs" } });
    await settle();
    expect(sent).toHaveLength(1);
  });
});

describe("the palette", () => {
  const run = async (id: string, views: any = {}, fields: any = {}) => {
    await start({ palette_open: true, ...fields }, views);
    await choose("palette_open", id);
  };

  test("has every section, the window's own words and keys, and the open sessions", async () => {
    await start({ palette_open: true, ...ON, holder_restart: true });
    const { items } = layer("palette_open");
    expect([...new Set(items.map((one: any) => one.section))]).toEqual(["Navigation", "Sessions", "Tabs", "IDE and files", "Editor", "Git and changes", "Layout", "Themes", "Settings", "Developer", "Open sessions"]);
    expect(items.filter((one: any, i: number) => items.findIndex(({ id }: any) => id === one.id) !== i)).toEqual([]);
    const actions = new Map(ACTIONS.map((one) => [one.id, one]));
    const rows = items.filter((one: any) => !model.jump(one.id));
    expect(rows.length).toBeGreaterThan(230);
    expect(rows.filter(({ id }: any) => !actions.has(id)).map(({ id, label }: any) => [id, label])).toEqual([["handoff", "Hand off session…"], ["message_agent", "Message an agent…"], ["ide_close", "Close the IDE"], ["ide_changes", "Review changes"]]);
    expect(rows.filter(({ id, label }: any) => actions.has(id) && label !== actions.get(id)!.label)).toEqual([]);
    const keys = { ...JSON.parse(read("keys.json")), ...Object.fromEntries(EDITOR_KEYS.map(([id, , shortcut]: string[]) => [id, shortcut])) };
    expect(rows.filter((one: any) => one.shortcut !== keys[one.id]).map((one: any) => [one.id, one.shortcut, keys[one.id]])).toEqual([]);
    expect(rows.filter(({ id }: any) => id === "take_back" || id === "separate_core")).toEqual([]);
    expect(items.filter((one: any) => one.always).map((one: any) => [one.id, one.detail])).toEqual([["open_file", "By its name, with a line of it; or a session or a project"]]);
    // neither the one on screen nor Atlas's
    expect(items.filter((one: any) => one.section === "Open sessions").map((one: any) => [one.id, one.label, one.detail])).toEqual([["session:ses_8", "Fix the handshake", "deckhand · Codex"]]);
  });

  test("has what is not always possible only while it is", () => {
    const has = (id: string, ui: any) => model.paletteItems({ ui, views: {} }).some((one: any) => one.id === id);
    expect([has("restart_session_holder", { holder_restart: true }), has("restart_session_holder", {}), has("use_previous_core", ON), has("use_previous_core", OFF)]).toEqual([true, false, true, false]);
  });

  test.each(["undo_replace", "restart_session_holder"])("does %s by the press itself, before anything is waited for", async (id) => {
    await start({ palette_open: true });
    last(named("CommandPalette", layer("palette_open"))[0], "on_run")(id, cx);
    expect(ran).toEqual([id]);
    await settle();
    expect(ran).toEqual([id]);
  });

  test("an item runs its action, opens its part of the window, or shows its session", async () => {
    await run("split_right");
    expect([ran, sent, "palette_open" in ui()]).toEqual([["split_right"], [], false]);
    for (const [id, fields] of Object.entries<any>(model.OPENS)) {
      await run(id);
      expect([id, Object.fromEntries(Object.keys(fields).map((field) => [field, ui()[field]])), ran]).toEqual([id, fields, []]);
    }
    await run("session:ses_8");
    expect(sent).toEqual([{ type: "session.focus", session: "ses_8" }]);
  });

  test("the way to an open question shows the Inspector, which has it", async () => {
    await run("answer_action_item");
    expect([ui().answer_open, sent]).toEqual([true, [{ type: "view.layout", right_open: true }]]);
    await run("answer_action_item", { navigation: { right_open: true } });
    expect(sent).toEqual([]);
  });

  test("a refusal is said, by its code alone nothing is guessed; one the user declined says nothing", async () => {
    for (const [answer, said] of [[refuse("gone", "It is closed."), [["It is closed.", "danger"]]], [refuse("declined", "You said no."), []]] as const) {
      await start({ palette_open: true });
      core.on("session.focus", () => answer);
      await choose("palette_open", "session:ses_8");
      expect(toasts).toEqual(said as any);
    }
  });

  test("while there is no link the sessions are still listed, and are nothing to choose", async () => {
    await start({ palette_open: true, ...OFF });
    const last = () => layer("palette_open").items.at(-1);
    expect(last()).toMatchObject({ id: "session:ses_8", disabled: true });
    // large offline palettes chunk into <= 100 items per bridge call
    const many = Object.fromEntries(Array.from({ length: 20 }, (_, i) => [`ses_${20 + i}`, session(20 + i, `Task ${i}`)]));
    const seenSizes: number[] = [];
    const origSet = layer("palette_open").set_items.bind(layer("palette_open"));
    const origAppend = layer("palette_open").append.bind(layer("palette_open"));
    layer("palette_open").set_items = (items: any[]) => (seenSizes.push(items.length), origSet(items));
    layer("palette_open").append = (items: any[]) => (seenSizes.push(items.length), origAppend(items));
    show({ sessions: many });
    await settle();
    expect(seenSizes.every((n) => n <= 100)).toBe(true);
    expect(seenSizes.length).toBeGreaterThan(1);
    setUi(ON);
    await settle();
    expect("disabled" in last()).toBe(false);
  });

  describe("has each machine by name, with what it needs now", () => {
    const id = (n: number) => `00000000000000b${n}`;
    const machines = [["box", "offline"], ["mini", "online"], ["far", "needs_login"], ["raw", "not_installed"], ["keyed", "refused"]].map(([name, state], n) => ({ machine: id(n), name, state, os: "linux", arch: "x86_64" }));
    const begin = (views: object = {}, on = true) => start({ palette_open: true }, { workspaces: { machines }, settings: { machines_on: on }, ...views });
    const rows = () => layer("palette_open").items.filter((one: any) => one.section === "Machines").map((one: any) => one.label);
    const asked = () => named("ConfirmModal").find((one) => one.args[0].is_open());

    test("only what can be sent now", async () => {
      await begin();
      expect(rows()).toEqual([
        "Connect to box", "Remove machine box", "Open web page on mini", "Add folder on mini", "Remove machine mini", "Log in to far", "Remove machine far", "Remove machine raw", "Connect to keyed", "Remove machine keyed",
      ]);
      await begin({ actions: { can: ["machine.connect", "machine.open_page"] } });
      expect(rows()).toEqual(["Connect to box", "Open web page on mini", "Connect to keyed"]);
      setUi({ core: { state: "reconnecting" } });
      await settle();
      expect(rows()).toEqual([]);
      await begin({}, false);
      expect(rows()).toEqual([]);
      for (const unread of ["workspaces", "settings"]) {
        await begin({ [unread]: undefined });
        expect([unread, rows()]).toEqual([unread, []]);
      }
    });

    test("one is connected to or removed at once, and says why not", async () => {
      await begin();
      core.on("machine.connect", () => refuse("unreachable", "It is off."));
      await choose("palette_open", `machine-back:${id(0)}`);
      await choose("palette_open", `machine-remove:${id(1)}`);
      expect([sent, toasts]).toEqual([[{ type: "machine.connect", machine: id(0) }, { type: "machine.remove", machine: id(1) }], [["It is off.", "danger"]]]);
    });

    test("a port and a folder are asked for, and what cannot be one is not sent", async () => {
      for (const [what, title, wrong, typed, request] of [
        ["page", "Open web page on mini", "70000", "3000/docs", { type: "machine.open_page", machine: id(1), port: 3000, path: "/docs" }],
        ["folder", "Add folder on mini", "code/app", "~/code/app", { type: "project.add", what: { kind: "folder", folder: "~/code/app", machine: id(1) } }],
      ] as const) {
        await begin();
        core.on("machine.open_page", () => ({ tab: "tab_1", session: "ses_1" }));
        await choose("palette_open", `machine-${what}:${id(1)}`);
        const form = () => named("FormModal", view.asking.modal)[0];
        expect([view.asking.modal.is_open(), form().args[1]]).toEqual([true, title]);
        for (const text of [wrong, typed]) {
          view.asking.field.set_value(text);
          last(form(), "on_submit")(cx);
          await settle();
          expect([text, sent, view.asking.problem !== "", view.asking.modal.is_open()]).toEqual([text, text === wrong ? [] : [request], text === wrong, text === wrong]);
        }
      }
    });

    test("to log in pairs it again, so its key is asked about first", async () => {
      await begin();
      await choose("palette_open", `machine-back:${id(2)}`);
      expect([sent, asked()!.args[1]]).toEqual([[], "Pair far again and replace its key?"]);
      last(asked(), "on_confirm")(cx);
      await settle();
      expect(sent).toEqual([{ type: "machine.repair", machine: id(2) }]);
    });

    test("that question goes by how the machine is by then, and ends with it", async () => {
      const now = (edit: (all: typeof machines) => typeof machines) => show({ workspaces: { machines: edit(machines) } });
      const ask = async () => (await begin(), await choose("palette_open", `machine-back:${id(2)}`));
      await ask();
      expect(asked()!.args[2]).not.toContain("Its key may have changed");
      now((all) => all.map((one) => (one.name === "far" ? { ...one, state: "refused" } : one)));
      await settle();
      expect(asked()!.args[2]).toContain("Its key may have changed");
      for (const ends of [() => now((all) => all.filter(({ name }) => name !== "far")), () => show({ settings: { machines_on: false } })]) {
        await ask();
        const [{ args: [layer] }] = [asked()!];
        ends();
        await settle();
        expect([layer.is_open(), named("ConfirmModal"), view.repairing]).toEqual([false, [], ""]);
      }
      // losing the link or the right to repair closes the prompt so no stale button stays enabled
      for (const hold of [() => setUi({ core: { state: "reconnecting" } }), () => show({ actions: { can: ["machine.connect"] } })]) {
        await ask();
        const [{ args: [layer] }] = [asked()!];
        hold();
        await settle();
        expect([layer.is_open(), named("ConfirmModal"), view.repairing, sent, toasts]).toEqual([false, [], "", [], []]);
      }
    });
  });
});

describe("⌘K starts and stops as the buttons do", () => {
  const FAR = project("prj_6@00000000000000a2", "far", { launch_revision: "r1" });
  const run = async (id: string, views: any = {}) => {
    await start({ palette_open: true }, { projects: { [FAR.project]: FAR }, ...views });
    await choose("palette_open", id);
  };
  const question = () => named("ConfirmModal").find((one) => one.args[0].is_open());
  const yes = async () => {
    last(question(), "on_confirm")(cx);
    await settle();
  };
  const held = (count: number, revision = 4) => tab(80, { kind: "agent", agent: "agt_8", ...(count && { held: Array.from({ length: count }, () => ({ text: "Go", at: 1, from: { kind: "user_here" }, maybe_there: false })), held_revision: revision }) });
  const onTab = (count: number) => ({ desk: { tab: "tab_80" }, tabs: { tab_80: held(count) } });

  test("a new chat is outside the projects, with the last agent, its account and its model", async () => {
    await run("new_chat");
    expect([sent, opened()]).toEqual([[{ type: "agent.start", harness: "claude", place: { kind: "session" }, account: "Work", model: "sonnet" }], []]);
    await run("new_chat", { start: { everywhere: STARTS.filter((one) => one.state !== "ready") } });
    expect([sent, toasts]).toEqual([[], [["No agent is installed for a chat", "danger"]]]);
  });

  test("a new session is on the selected project, on its own machine", async () => {
    await run("new_session");
    expect([sent, opened(), view.project.value()]).toEqual([[], ["new_menu_open"], "prj_1"]);
    const machines = [{ machine: "00000000000000a2", rows: [{ harness: "pi", name: "pi", state: "ready" }] }];
    await run("new_session", { desk: { project: FAR.project }, start: { machines } });
    expect([sent, opened()]).toEqual([[{ type: "agent.start", harness: "pi", place: { kind: "session", project: FAR.project }, launch_revision: "r1" }], []]);
    await run("new_session", { desk: { project: FAR.project } });
    expect([sent, toasts]).toEqual([[], [["No agent is ready to start there", "danger"]]]);
  });

  test("the form says it when the selected project is not one of its own; a new chat's is on Chats", async () => {
    for (const [target, on, chosen, said] of [["new_session", FAR.project, "prj_1", true], ["new_session", "prj_1", "prj_1", false], ["new_chat", FAR.project, "chats", false]] as const) {
      await start({}, { projects: { [FAR.project]: FAR }, desk: { project: on }, navigation: { focus: `picker:${target}` } });
      expect([target, opened(), view.project.value(), texts().some((one) => one.includes("“far” is on another machine"))]).toEqual([target, ["new_menu_open"], chosen, said]);
    }
  });

  test("what cannot be taken back is always asked about, and nothing is sent at a no", async () => {
    const job = (name: string, more: object = {}) => ({ job: name, name, schedule: "daily", schedule_words: "Every day", enabled: true, paused: false, queued: false, unread: 0, placement: "host", ...more });
    const jobs = { jobs: { jobs: [job("a", { current: { run: "run_1", started: 1, turns: 0 } }), job("b")] } };
    for (const [id, views, words, command] of [
      ["jobs_stop_all", jobs, ["Stop all running jobs?", "Every job that runs now will be stopped, whatever it is at."], { type: "job.stop", which: { all: true } }],
      ["claude_held_drop", onTab(2), ["Drop the waiting messages?", "Every message that waits for Claude in this tab will be dropped, and not sent."], { type: "agent.held", agent: "agt_8", action: "drop_all", revision: 4 }],
    ] as const) {
      await run(id, views);
      const act = last(question(), "on_confirm");
      expect([id, question()!.args.slice(1), sent, ran]).toEqual([id, [...words], [], []]);
      question()!.args[0].dismiss();
      await settle();
      expect([id, question(), sent]).toEqual([id, undefined, []]); // no
      if (id === "jobs_stop_all") core.on("job.stop", () => ({ count: 1 }));
      act(cx);
      await settle();
      expect([id, sent, ran]).toEqual([id, [command], []]);
    }
  });

  test("it is about the tab that was in front when it was chosen, and the messages that waited then", async () => {
    await run("claude_held_drop", { ...onTab(1), navigation: { focus: "palette" } });
    show({ desk: { tab: "tab_70" }, tabs: { tab_80: held(2, 5) } });
    core.on("agent.held", ({ revision }) => (revision === 5 ? {} : refuse("stale", "Other messages wait by now.")));
    await settle();
    await yes();
    expect([sent.at(-1), toasts]).toEqual([{ type: "agent.held", agent: "agt_8", action: "drop_all", revision: 4 }, [["Other messages wait by now.", "danger"]]]);
  });

  test("with nothing to stop or drop it says so, and sends nothing", async () => {
    for (const [id, views, said] of [
      ["jobs_stop_all", {}, "No job runs"],
      ["claude_held_drop", onTab(0), "No message waits for Claude"],
      ["claude_held_drop", { desk: { tab: "tab_80" }, tabs: { tab_80: tab(80, { kind: "shell", state: "at_prompt" }) } }, "“Claude: drop the waiting messages” cannot be done here now"],
    ] as const) {
      await run(id, views);
      expect([id, sent, ran, question(), toasts]).toEqual([id, [], [], undefined, [[said, "info"]]]);
    }
  });
});

describe("Go to file", () => {
  const doc = (n: number, view: string, title: string) => tab(n, { kind: "doc", view, path: title }, { title, session: "ses_7" });
  const tabs = { tab_41: doc(41, "editor", "lib.rs"), tab_42: doc(42, "page", "a.md") };
  const file_tree = { root: REPO, checkouts: [], expanded: [], hide_ignored: false, filter: "", page: 0, tree: { rows: [], pages: 0, loading: false }, changes: [], loading: false, outline: [] };
  const begin = (at = "tab_41", fields: any = {}, views: any = {}) => start({ quick_open: true, ...fields }, { tabs, desk: { tab: at }, file_tree, ...views });
  const palette = () => layer("quick_open");
  const type = async (text: string) => (last(named("CommandPalette", palette())[0], "on_type")(text, cx), await settle());
  const file = (rel: string, more: any = {}) => ({ path: `${REPO}/${rel}`, name: rel.split("/").at(-1), folder: rel.split("/").slice(0, -1).join("/"), at: [], recent: false, ...more });
  const answer = async (said: any) => (looks.at(-1)!.say(said), await settle());
  const listed = () => palette().items.map((one: any) => [one.section, one.label]);

  test("looks in the checkout on screen, or in the folder that the drawer shows", async () => {
    await begin();
    expect(looks.at(-1)!.request).toEqual({ type: "files", root: REPO, text: "", most: 50 });
    await answer({ files: [] });
    await type("a");
    expect(looks.at(-1)!.request).toEqual({ type: "files", root: REPO, text: "a", most: 50 });
    await answer({ files: [] });
    setUi({ ide_root: "/other" });
    await type("b");
    expect(looks.at(-1)!.request.root).toBe("/other");
  });

  test("closing it stops what is looked up, and opened again it looks anew", async () => {
    await begin();
    const [first] = looks;
    await escape("quick_open");
    expect(first.stopped).toBe(true);
    setUi({ quick_open: true });
    await settle();
    first.say(null); // what was stopped ends only now, and says nothing
    await settle();
    expect([looks.length, looks[1]?.stopped]).toEqual([2, false]);
    await answer({ files: [file("src/a.rs")] });
    expect(listed()).toContainEqual(["Files", "a.rs"]);
  });

  test("with nothing typed: the files the user was in, sessions, projects, and the other files", async () => {
    await begin();
    expect([sent, palette().settled]).toEqual([[], 0]); // the core is asked for nothing
    await answer({ files: [file("src/a.rs", { recent: true }), file("README.md")] });
    expect(listed()).toEqual([["Recent files", "a.rs"], ["Open sessions", "Fix the handshake"], ["Projects", "deckhand"], ["Files", "README.md"]]);
    expect([palette().settled, palette().items.some((one: any) => "at" in one)]).toEqual([1, false]);
    for (const [id, command] of [["session:ses_8", { type: "session.focus", session: "ses_8" }], ["project:prj_1", { type: "project.select", project: "prj_1" }]] as const) {
      await begin();
      await choose("quick_open", id);
      expect(sent).toEqual([command]);
    }
  });

  test("why no files are listed is said among the rest, and is nothing to choose", async () => {
    await begin();
    await answer({ files: [], error: "Files are not listed here" });
    expect(palette().items[0]).toEqual({ id: "none", label: "Files are not listed here", section: "Files", disabled: true });
    expect(listed()).toContainEqual(["Open sessions", "Fix the handshake"]);
  });

  test("what is typed is looked up one at a time, and only the last of it is shown, whatever the desk does", async () => {
    await begin();
    for (const text of ["m", "ma", "main"]) await type(text);
    show({ sessions: { ses_9: session(9, "Main work") }, desk: { project: undefined } });
    await settle();
    expect(looks).toHaveLength(1);
    await answer({ files: [file("old.rs")] });
    expect([looks.map((one) => one.request.text), palette().items, palette().settled, opened()]).toEqual([["", "main"], [], 0, ["quick_open"]]);
    await answer({ files: [file("src/main.rs", { at: [[0, 4]] }), file("main/b.rs")] });
    expect(palette().items.slice(0, 2)).toEqual([
      { id: `file:${REPO}/src/main.rs`, label: "main.rs", section: "Files", detail: "src", at: [0, 4] },
      { id: `file:${REPO}/main/b.rs`, label: "b.rs", section: "Files", detail: "main", at: [] }, // its folder matched
    ]);
    // the sessions and projects are still there, for the palette to find
    expect(listed().slice(2)).toEqual([["Open sessions", "Fix the handshake"], ["Open sessions", "Main work"], ["Projects", "deckhand"]]);
    // going offline disables already-shown file, line and symbol results without another lookup, and re-enables online
    setUi(OFF);
    await settle();
    expect(palette().items.every((one: any) => one.disabled === true)).toBe(true);
    setUi(ON);
    await settle();
    expect(palette().items.some((one: any) => one.disabled)).toBe(false);
    await type(":12");
    await answer({ files: [] });
    setUi(OFF);
    await settle();
    expect(palette().items[0].disabled).toBe(true);
    await type("@");
    await answer({ symbols: [{ name: "main", kind: "function", line: 1, detail: "" }] });
    expect(palette().items[0].disabled).toBe(true);
    setUi(ON);
    await settle();
    expect(palette().items[0].disabled).toBeUndefined();
  });

  test("a file opens at its line and column, and with ⌘ beside the one there", async () => {
    await begin("tab_41", { ide_commit: "abc" });
    await answer({ files: [] });
    await type("main:12:5");
    expect(looks.at(-1)!.request.text).toBe("main");
    await answer({ files: [file("a:b.rs")] });
    core.on("file.open", () => ({ tab: "tab_50", session: "ses_7" }));
    await choose("quick_open", `file:${REPO}/a:b.rs`);
    expect([sent, opened(), "ide_commit" in ui()]).toEqual([[{ type: "file.open", path: `${REPO}/a:b.rs`, line: 12, column: 5 }], [], false]);
  });

  test("⌘ puts it in the pane beside, makes that when there is none, and leaves a file that is open there", async () => {
    const pane = (n: number, ...on: number[]) => ({ kind: "pane", pane: `pane_${n}`, tabs: on.map((it) => `tab_${it}`), active: `tab_${on[0]}`, within: "split_1" });
    const split = { kind: "split", split: "split_1", side_by_side: true, per_mille: 500 };
    const main = { nodes: [{ kind: "pane", pane: "pane_1", tabs: ["tab_70"], active: "tab_70" }], focused: "pane_1" };
    const move = { type: "tab.move", tab: "tab_50", pane: "pane_3" };
    for (const [nodes, reply, after] of [
      [[{ ...pane(2, 41), within: undefined }], { tab: "tab_50", session: "ses_7" }, [{ type: "pane.split", direction: "right", content: { move: "tab_50" } }]],
      [[split, pane(2, 41), pane(3, 42)], { tab: "tab_50", session: "ses_7" }, [move]],
      [[split, pane(2, 41), pane(3, 42)], { tab: "tab_42", session: "ses_7" }, []], // it is there
      [[split, pane(2, 41), pane(3, 42)], { tab: "tab_50", session: "ses_8" }, []], // in a session of its own
      [undefined, { tab: "tab_50", session: "ses_7" }, []], // the only one
    ] as const) {
      await begin("tab_41", {}, { panes: { ses_7: { main, ...(nodes && { files: { nodes, focused: "pane_2" } }) } } });
      await answer({ files: [file("b.rs")] });
      core.on("file.open", () => reply as any);
      core.on("pane.split", () => ({ pane: "pane_4" }));
      await choose("quick_open", `file:${REPO}/b.rs`, true);
      expect(sent).toEqual([{ type: "file.open", path: `${REPO}/b.rs` }, ...after]);
    }
  });

  test("a line alone is one of the file on screen", async () => {
    for (const [at, command] of [["tab_41", { type: "doc.goto", tab: "tab_41", line: 120, column: 3 }], ["tab_42", { type: "doc.scroll", tab: "tab_42", line: 120 }]] as const) {
      await begin(at);
      await answer({ files: [] });
      await type(":120:3");
      await answer({ files: [] });
      expect(palette().items.map((one: any) => [one.label, one.disabled])).toEqual([["Go to line 120, column 3", false]]);
      await choose("quick_open", "line:");
      expect(sent).toEqual([command]);
    }
    await begin("tab_70"); // an agent's tab
    await answer({ files: [] });
    await type(":7");
    await answer({ files: [] });
    expect(palette().items.map((one: any) => [one.label, one.detail, one.disabled])).toEqual([["Go to line 7", "No file is on screen", true]]);
  });

  test("@ is a symbol of the file on screen, from ⇧⌘O too", async () => {
    const symbols = [{ name: "Thing", kind: "struct", line: 3, column: 8, depth: 0 }, { name: "new", kind: "method", line: 9, column: 5, depth: 1, detail: "Thing" }];
    await begin("tab_41", { quick_open_text: "@" });
    expect([palette().query, looks.at(-1)!.request, "quick_open_text" in ui()]).toEqual(["@", { type: "symbols", tab: "tab_41" }, false]);
    await answer({ symbols });
    expect(palette().items.map((one: any) => [one.label, one.detail])).toEqual([["Thing", "struct · line 3"], ["new", "method · Thing · line 9"]]);
    expect(looks.at(-1)!.stopped).toBe(true);
    const { settled } = palette();
    await type("@ne"); // the palette finds it itself
    expect([looks.length, palette().settled]).toEqual([1, settled + 1]);
    await choose("quick_open", "symbol:1");
    expect(sent).toEqual([{ type: "doc.goto", tab: "tab_41", line: 9, column: 5 }]);
    await begin("tab_42", { quick_open_text: "@" });
    await answer({ symbols: Array.from({ length: 2000 }, (_, i) => ({ name: `h${i}`, kind: "heading", line: i + 1, column: 1, depth: 0 })) });
    expect(palette().items).toHaveLength(2000);
    await choose("quick_open", "symbol:1999");
    expect(sent).toEqual([{ type: "doc.scroll", tab: "tab_42", line: 2000 }]);
    await begin("tab_70", { quick_open_text: "@" });
    expect([looks, palette().items]).toEqual([[], []]);
  });

  test("an answer after it closed is dropped, and it opens empty", async () => {
    await begin();
    await escape("quick_open");
    await answer({ files: [file("late.rs")] });
    expect([palette().items, opened()]).toEqual([[], []]);
    setUi({ quick_open: true });
    await settle();
    expect(looks.at(-1)!.request.text).toBe("");
  });

  test("what is typed is words, a line and a column", () => {
    const plan = (text: string, line = 0, col = 0) => ({ text, line, col });
    expect(["main.rs:120", "main.rs:", "main.rs:12:5", ":7", "a b", " x: ", "a:b:3", ""].map(model.findPlan)).toEqual([
      plan("main.rs", 120), plan("main.rs"), plan("main.rs", 12, 5), plan("", 7), plan("a b"), plan("x"), plan("a:b", 3), plan(""),
    ]);
  });
});

test("Open in IDE… opens a project's files, a folder's, or one the Mac's chooser gives", async () => {
  const recent = [{ folder: "/work/site", name: "site", missing: false }, { folder: "/gone", name: "gone", missing: true }, { folder: REPO, name: "deckhand", missing: false }];
  const begin = async (fields = {}) => {
    await start(fields, { workspaces: { recent }, navigation: { focus: "picker:open_folder" } });
    core.on("workspace.open", () => ({ session: "ses_9" }));
  };
  await begin();
  expect(opened()).toEqual(["folder_open"]);
  expect(layer("folder_open").items.map((one: any) => [one.section, one.label, one.always ?? false])).toEqual([["Projects", "deckhand", false], ["Recent folders", "site", false], ["Another folder", "Browse…", true]]);
  await choose("folder_open", `browse:${REPO}`);
  expect([sent, ui()]).toEqual([[{ type: "view.focus", widget: "" }], { ide_open: true, ide_tab: "explorer", ide_root: REPO }]);
  for (const [picked, id, path] of [[null, "folder:/work/site", "/work/site"], ["/me/new", "browse", "/me/new"], [null, "browse", ""]] as const) {
    await begin();
    own.folder = picked;
    await choose("folder_open", id);
    expect([id, of("workspace.open"), ui().ide_open === true]).toEqual([id, path ? [{ type: "workspace.open", path }] : [], path !== ""]);
  }
  await begin();
  core.on("workspace.open", () => refuse("not_permitted", "Your home folder is no workspace"));
  await choose("folder_open", "folder:/work/site");
  expect([ui().ide_open, toasts]).toEqual([undefined, [["Your home folder is no workspace", "danger"]]]);
  await begin(OFF);
  expect(layer("folder_open").items.map((one: any) => one.disabled ?? false)).toEqual([false, true, true]);
});

describe("a new session", () => {
  const begin = (views: any = {}) => start({ new_menu_open: true }, views);
  const pick = (name: string) => last(row(name), "on_click")({}, cx);
  const disabled = () => last(form("new_menu_open"), "submit_disabled");
  const claude = { type: "agent.start", harness: "claude", place: { kind: "session", project: "prj_1" }, account: "Work", model: "sonnet" };
  const two = { projects: { prj_5: project("prj_5", "site") }, workspaces: { order: ["prj_5", "prj_1"] } };

  test("starts what is picked, in the project picked, with the account and the model it is shown with", async () => {
    for (const [name, command] of Object.entries({
      pi: { type: "agent.start", harness: "pi", place: { kind: "session", project: "prj_1" }, model: "opus" },
      "Claude Code": claude,
      Shell: { type: "shell.open", session: "ses_7" },
      Browser: { type: "browser.open", session: "ses_7", url: "localhost:3000" },
    })) {
      await begin();
      for (const type of ["shell.open", "browser.open"] as const) core.on(type, () => ({ tab: "tab_90", session: "ses_7" }));
      expect(view.project.options).toEqual([{ value: "prj_1", label: `deckhand · ${REPO}` }, { value: "chats", label: "Chats · /me/Chats" }]);
      expect(view.project.value()).toBe("prj_1");
      pick(name);
      view.address.set_value("localhost:3000");
      mountedOnce();
      await submit("new_menu_open");
      expect([name, sent]).toEqual([name, [command, ...("place" in command ? [] : [{ type: "session.focus", session: "ses_7" }])]]);
      expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
    }
  });

  test("offers what is there, with the last one used, as the project chose it", async () => {
    await begin({ tools: { place: { default: true }, harnesses: [{ harness: "pi", name: "pi", installed: true, can: {}, isolation: "no", terminals: true, version: "1.2.0" }], tools: [], managed_only: { everywhere: false, here: "inherit", on: false }, instruction_files: [], templates: [], links: [] } });
    const statuses = all({ drawn: form("new_menu_open") }).filter((one) => one.component === "StatusPill" || (one.component === "Text" && /^(Installed|Checking|Built in)/.test(one.args[0])));
    expect(statuses.map((one) => one.args)).toEqual([["Installed 1.2.0"], ["Installed"], ["danger", "Missing"], ["Installed"], ["Checking"], ["Built in"], ["Built in"]]);
    expect(["pi", "Claude Code", "Codex"].map((name) => last(row(name), "selected"))).toEqual([false, true, false]);
    expect([last(row("Codex"), "disabled"), texts().includes("Work · sonnet")]).toEqual([true, true]);
    expect(model.defaultHarness(STARTS, "codex")).toBe("pi");
    await begin({ start: { projects: [{ project: "prj_1", rows: [{ harness: "claude", name: "Claude Code", state: "ready", account: "Home", model: "haiku" }] }] } });
    expect(texts().includes("Home · haiku")).toBe(true);
    await submit("new_menu_open");
    expect(sent).toEqual([{ ...claude, account: "Home", model: "haiku" }]);
  });

  test("one that cannot start says why, and starts nothing", async () => {
    for (const [name, why] of [["Copilot", "Deckhand still looks for Copilot."], ["Codex", "Codex is not installed."]]) {
      await begin();
      pick(name);
      expect([disabled(), texts().includes(why)]).toEqual([true, true]);
      await submit("new_menu_open");
      expect(sent).toEqual([]);
    }
    await begin({ start: { everywhere: [{ harness: "pi", name: "pi", state: "too_old" }] } });
    expect([disabled(), texts().includes("pi is too old for Deckhand. “Set up Deckhand…” updates it.")]).toEqual([true, true]);
  });

  test("the title and the prompt go with the start, once; Antigravity is given neither, as nothing is typed into it", async () => {
    await begin();
    view.title.set_value(" Audit ");
    view.prompt.set_value("Check the lockfiles");
    core.on("agent.start", () => ({ agent: "agt_9", session: "ses_9", warnings: ["Its version is not known."] }));
    await submit("new_menu_open");
    await settle();
    expect([sent, toasts]).toEqual([[{ ...claude, title: "Audit", prompt: "Check the lockfiles" }], [["Its version is not known.", "warning"]]]);
    // pi also receives its title and prompt once
    await begin();
    pick("pi");
    view.title.set_value(" Pi audit ");
    view.prompt.set_value("Check Cargo.lock");
    await submit("new_menu_open");
    await settle();
    expect(sent).toEqual([{ type: "agent.start", harness: "pi", model: "opus", place: { kind: "session", project: "prj_1" }, title: "Pi audit", prompt: "Check Cargo.lock" }]);
    await begin();
    const asked = () => [...named("TextArea", view.prompt), ...named("Input", view.title)].length;
    expect(asked()).toBe(2);
    view.title.set_value("Audit");
    view.prompt.set_value("Go");
    pick("Antigravity");
    expect(asked()).toBe(0);
    await submit("new_menu_open");
    expect(sent).toEqual([{ type: "agent.start", harness: "antigravity", place: { kind: "session", project: "prj_1" } }]);
  });

  test("a shell needs a session to open in, of this project and with an agent", async () => {
    await begin({ sessions: { ses_7: undefined, ses_8: undefined } });
    expect(disabled()).toBe(false);
    pick("Shell");
    expect(disabled()).toBe(true); // (Atlas's is none)
    await submit("new_menu_open");
    expect(sent).toEqual([]);
  });

  test("a folder becomes a project, typed or from the Mac's chooser, and is the one picked", async () => {
    await begin();
    await press("new-browse");
    expect(sent).toEqual([]);
    core.on("project.add", () => (show(two), { project: "prj_5" }));
    await press("new-path");
    view.folder.set_value(" /work/site ");
    await submit("new_menu_open");
    expect(sent).toEqual([{ type: "project.add", what: { kind: "folder", folder: "/work/site" } }]);
    expect([view.project.value(), view.folder.value()]).toEqual(["prj_5", ""]);
    await submit("new_menu_open");
    expect(sent.at(-1)).toEqual({ ...claude, place: { kind: "session", project: "prj_5" } });
    await begin();
    own.folder = "/work/site";
    await press("new-browse");
    expect(of("project.add")).toHaveLength(1);
  });

  test("Enter only adds the folder until it appears; Stop waiting keeps the drafts and ignores a late project", async () => {
    for (const stop of [false, true]) {
      await begin();
      view.prompt.set_value("Audit");
      await press("new-path");
      expect([view.folder.focused, disabled()]).toEqual([1, true]);
      view.folder.set_value("/work/site");
      await submit("new_menu_open");
      expect(last(button("new-stop-waiting"), "label")).toBe("Stop waiting");
      await submit("new_menu_open");
      expect(sent).toEqual([{ type: "project.add", what: { kind: "folder", folder: "/work/site" } }]);
      if (stop) await press("new-stop-waiting");
      show(two);
      await settle();
      expect([view.project.value(), view.folder.value(), view.prompt.value()]).toEqual([stop ? "prj_1" : "prj_5", stop ? "/work/site" : "", "Audit"]);
      if (stop) await press("new-path");
      await submit("new_menu_open");
      expect(sent.at(-1)).toEqual({ ...claude, place: { kind: "session", project: stop ? "prj_1" : "prj_5" }, prompt: "Audit" });
    }
  });

  test("a folder that is added late changes neither what was typed since nor the form that is open by then", async () => {
    await begin();
    core.on("project.add", () => LATER);
    await press("new-path");
    view.folder.set_value("/work/site");
    await submit("new_menu_open");
    view.folder.set_value("/work/other");
    core.show({ projects: { ...SEEN.projects, ...two.projects } } as any);
    core.finish(core.running("project.add"), { project: "prj_5" });
    await settle();
    expect([view.project.value(), view.folder.value()]).toEqual(["prj_5", "/work/other"]);
    await begin();
    core.on("project.add", () => LATER);
    await press("new-path");
    view.folder.set_value("/work/site");
    await submit("new_menu_open");
    layer("new_menu_open").leave();
    setUi({ new_menu_open: true });
    await settle();
    core.finish(core.running("project.add"), { project: "prj_5" });
    await settle();
    expect(view.project.value()).toBe("prj_1");
  });

  test("opens on the project the sidebar is on, each time, and stays on it with what was typed, whatever the desk does", async () => {
    const reopen = async () => (setUi({ new_menu_open: true }), await settle(), view.project.value());
    await start({}, two);
    const { focused } = view.title;
    expect(await reopen()).toBe("prj_1");
    expect([view.title.focused, view.project.options.map((one: any) => one.value)]).toEqual([focused + 1, ["prj_5", "prj_1", "chats"]]); // Enter starts it
    view.title.set_value("Audit");
    show({ desk: { project: "prj_5" }, projects: { prj_6: project("prj_6", "new") }, start: { last: "pi" } });
    await settle();
    expect([view.project.options.length, view.project.value(), view.title.value(), last(row("Claude Code"), "selected")]).toEqual([4, "prj_1", "Audit", true]);
    await submit("new_menu_open");
    expect(sent).toEqual([{ ...claude, title: "Audit" }]);
    expect([await reopen(), last(row("pi"), "selected")]).toEqual(["prj_5", true]);
  });

  test("is on the project it was opened for, also one that is hidden", async () => {
    const projects = { prj_9: project("prj_9", "tidied", { hidden: true }), prj_10: project("prj_10", "other", { hidden: true }) };
    await begin({ projects, desk: { project: "prj_9" } });
    const shown = () => [view.project.value(), view.project.options.map((one: any) => one.value)];
    expect(shown()).toEqual(["prj_9", ["prj_1", "prj_9", "chats"]]);
    show({ desk: { project: "prj_1" } });
    await settle();
    expect(shown()).toEqual(["prj_9", ["prj_1", "prj_9", "chats"]]);
    // if the selected project disappears while drafting, never silently switch to Chats
    view.prompt.set_value("Keep me in prj_9");
    show({ projects: { prj_1: undefined, prj_9: undefined, prj_10: undefined } });
    await settle();
    expect([view.project.value(), disabled()]).toEqual([null, true]);
    await submit("new_menu_open");
    expect(sent).toEqual([]);
  });

  test("a refusal is said and keeps the form; a draft is not dropped unasked", async () => {
    await begin();
    core.on("agent.start", () => refuse("gone", "the folder is gone"));
    view.title.set_value("Audit");
    await submit("new_menu_open");
    expect([toasts, opened(), view.title.value()]).toEqual([[["the folder is gone", "danger"]], ["new_menu_open"], "Audit"]);
    setUi({ new_menu_open: false });
    await settle();
    expect([opened(), ui().new_menu_open]).toEqual([["new_menu_open"], true]);
    view.title.set_value("");
    setUi({ new_menu_open: false });
    await settle();
    expect([opened(), "new_menu_open" in ui()]).toEqual([[], false]);
  });

  test("without a link it starts nothing, says so and keeps what was typed; with one again it goes on", async () => {
    await begin();
    view.title.set_value("Audit");
    setUi(OFF);
    await settle();
    expect([disabled(), last(button("new-browse"), "disabled"), texts().includes("Deckhand is not connected. What you typed stays here.")]).toEqual([true, true, true]);
    await submit("new_menu_open");
    await press("new-path");
    view.folder.set_value("/work/site");
    expect(disabled()).toBe(true);
    await submit("new_menu_open");
    expect(sent).toEqual([]);
    await press("new-path");
    setUi(ON);
    await settle();
    expect([disabled(), view.title.value()]).toEqual([false, "Audit"]);
  });

  test("where nobody can tell whether it started it says that, keeps the form and sends nothing again", async () => {
    await begin();
    core.on("agent.start", () => LATER);
    view.title.set_value("Audit");
    await submit("new_menu_open");
    core.restart();
    await settle();
    for (let i = 0; i < 40 && toasts.length === 0; i++) await settle();
    expect([toasts, opened(), view.title.value(), of("agent.start").length]).toEqual([[["It may have been done or not: look before you do it again.", "warning"]], ["new_menu_open"], "Audit", 1]);
  });
});

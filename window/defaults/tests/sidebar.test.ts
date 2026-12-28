// The sidebar. (What draws them: sidebar.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, STATES } from "./load";
import { conversation } from "./modals_core";
import { ACTIONS, agent, at, begin, BOX, button, CAN, changes, CHECKOUTS, checkout, choose, click, COMMANDS, core, cx, defaults, draw, facts, FILES, FILTER, folder, LANE, lastSent, LATER, LIBRARY, listed, menu, MINI, model, named, navigate, OWN, panel, pick, pills, press, project, projects, ran, read, refuse, rows, SEEN, sent, session, settled, setUi, show, Sidebar, StatusBar, store, submit, texts, toasts, TREE, update, UpdateBar } from "./sidebar";
beforeEach(() => begin());

describe("the files", () => {
  test("each manifest is of a slot the layout has", () => {
    const manifests = LANE.map((name) => JSON.parse(read(`panels/${name}/panel.json`)));
    expect(manifests).toEqual([{ slot: "sidebar", order: 0 }, { slot: "status_bar", order: 0 }]);
    const layout = JSON.parse(read("layouts/main.json"));
    const placed = JSON.stringify([layout.root, layout.layers]);
    for (const { slot } of manifests) expect([slot, layout.slots.includes(slot) && placed.includes(`"slot":"${slot}"`)]).toEqual([slot, true]);
  });

  test("the scripts keep to the kit, with no exception", () => {
    expect(FILES.length).toBeGreaterThanOrEqual(5);
    for (const file of FILES) {
      const source = read(file);
      expect([file, lint(source, file)]).toEqual([file, []]);
      expect(source).not.toContain("kit-lint-allow");
    }
  });

  test("every command and action they name is one there is", () => {
    expect([COMMANDS.size > 200, ACTIONS.size > 100]).toEqual([true, true]);
    const source = FILES.map(read).join("\n");
    const types = [...source.matchAll(/type: "([\w.]+)"/g)].map(([, type]) => type);
    expect(types.length).toBeGreaterThan(30);
    expect(types.filter((type) => !COMMANDS.has(type))).toEqual([]);
    expect([...source.matchAll(/\brun\("(\w+)"\)/g)].map(([, id]) => id).filter((id) => !ACTIONS.has(id))).toEqual([]);
  });
});

const machines = async (extra = {}) => update({ ...SEEN, ...extra });
const projectsTab = () => setUi({ sidebar_tab: "projects" });
const filter = (more: object) => navigate({ filter: { ...FILTER, ...more } });
const ui = () => store.getState().ui;
const row = (label: string) => named("Row").find((one) => last(one, "label") === label);
const request = (type: string) => sent.filter((one) => one.type === type);
const chooseProject = (entry: string) => pick("more-project-prj_1", entry);
const chooseSession = (entry: string) => pick("more-session-ses_1", entry);
const enter = (text: string) => { panel.prompt.field.set_value(text); submit(); };
const first = "Session 1, pi, Running";
const waiting = "Fix login, Claude Code, Waiting";
const chat = "What is Odin, Claude Code, Idle";
const dock = "Payments, Copilot, Unread";
const looks: [string, () => unknown][] = [
  ["sessions", () => {}], ["sessions by project, one line each", () => Object.assign(panel, { grouped: true, dense: true })],
  ["projects", () => { projectsTab(); for (const id of [1, 2, 3]) panel.expanded.add(`prj_${id}`); }],
  ["the machines", () => machines()], ["a search", () => press("search-open")],
  ["the rail", () => navigate({ left_open: false })], ["the empty sidebar", () => update({ sessions: {}, projects: {} })],
  ["the status bar", () => { setUi({ core: { state: "offline" } }); show(StatusBar); }],
];

test("no two controls share an id, and no two a state", async () => {
  for (const [name, look] of looks) {
    await begin();
    await look();
    const drawn = draw();
    const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    const mounted = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
    expect(mounted.filter((one, i) => mounted.indexOf(one) !== i || one.released)).toEqual([]);
    expect(sent).toEqual([]); // drawing does nothing but draw
  }
});

test("every icon is in the window", async () => {
  for (const [name, look] of looks) {
    await begin();
    await look();
    const icons = draw().flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])));
    if (name !== "the status bar") expect(icons.length).toBeGreaterThan(0);
    expect(icons.filter((icon) => !LIBRARY.has(icon) && !OWN.has(icon))).toEqual([]);
  }
});

test("whatever is pressed, and whatever the menus offer, asks the core only for what it knows", async () => {
  for (const [name, look] of looks) {
    await begin();
    await look();
    for (const one of draw()) {
      if (last(one, "disabled") || !last(one, "on_click")) continue;
      if (one.component === "Row") last(one, "on_click")({}, cx);
      if (!one.component.endsWith("Button")) continue;
      const id = one.args[0];
      panel.menu?.dismiss();
      last(one, "on_click")({}, cx);
      for (const item of menu()) {
        if (item.disabled) continue;
        last(one, "on_click")({}, cx);
        choose(item.id);
      }
      expect(id).toBeTruthy();
    }
    await settled();
    expect(toasts).toEqual([]);
  }
});

test("before the core said anything, and after it said nothing much, each is drawn", async () => {
  await begin({});
  expect(named("Tooltip")).toHaveLength(8);
  await navigate({});
  expect(named("EmptyState")[0].args[0]).toBe("Waiting for Deckhand");
  await update({ sessions: {} });
  expect(named("EmptyState")[0].args[0]).toBe("No open sessions");
});

describe("each section of open sessions has a filter of its own", () => {
  test("sessions, chats and Dry Docks are apart, and the header has no filter and no menu", () => {
    expect(listed()).toEqual(["Sessions, 2", first, waiting, "Chats, 1", chat, "Dry Docks, 1", dock]);
    expect([button("filter"), button("bridge-menu")]).toEqual([undefined, undefined]);
  });
  test("the filter of one leaves the others, and the core, alone", () => {
    pick("filter-chats", "waiting");
    expect([listed().includes(chat), listed().includes(first), listed().includes(dock), sent]).toEqual([false, true, true, []]);
    pick("filter-chats", "all");
    expect(listed()).toContain(chat);
  });
  test("that of the sessions is the core's, and only theirs", async () => {
    await filter({ running: true });
    expect(listed()).toEqual(["Sessions, 1", first, "Chats, 1", chat, "Dry Docks, 1", dock]);
  });
  test("a section stays, with its filter, when nothing fits", () => {
    pick("filter-docks", "running");
    expect([listed().includes("Dry Docks, 0"), last(button("filter-docks"), "label"), texts().includes("No dry docks fit this filter")]).toEqual([true, "Running", true]);
  });
  test("what the search is narrowed to, and what is typed there, is its own", () => {
    const before = listed();
    press("search-open");
    press("search-filter-pinned");
    panel.search.set_value("Payments");
    expect([listed(), results()]).toEqual([before, ["Payments, Copilot"]]);
    press("search-close");
    expect([listed(), panel.search.value()]).toEqual([before, ""]);
  });
});

test("folders of the Finder become projects, and files alone open, on the open column and on the rail", async () => {
  for (const left_open of [false, true]) {
    await navigate({ left_open });
    const drop = last(named("DropArea")[0], "on_outside");
    drop(["/a", "/b"], ["/ignored"]);
    await settled();
    drop([], ["/file"]);
    await settled();
    expect(sent.splice(0)).toEqual([...["/a", "/b"].map((folder) => ({ type: "project.add", what: { kind: "folder", folder } })), { type: "workspace.open", path: "/file" }]);
  }
});

describe("the rail, while the column is shut", () => {
  beforeEach(() => navigate({ left_open: false }));
  test("is there only then", async () => {
    const tips = named("Tooltip").map((one) => one.args[0]);
    expect(tips).toHaveLength(8);
    await navigate({});
    expect(named("Tooltip").some((one) => tips.includes(one.args[0]))).toBe(false);
  });
  test("has a tip on each icon, with what waits there, and a tint", () => {
    expect(named("Tooltip").map((one) => one.args[0])).toEqual(rows());
    expect([rows().includes("Fleet, 2 need you"), rows().includes("Notifications, 2 unread"), named("Icon").map((one) => last(one, "ink")).includes("warning")]).toEqual([true, true, true]);
  });
  test("goes to each of them", () => {
    for (const name of rows()) click(name);
    expect([ran, ui().fleet_open, panel.menu.is_open(), panel.searchModal.is_open()]).toEqual([["toggle_left", "toggle_agent", "show_projects", "notifications", "settings"], true, true, true]);
  });
});

describe("the header", () => {
  test("has the bell, the way to shut the column, Atlas and the search", () => {
    for (const id of ["bell", "hide-bridge", "atlas", "search-open"]) press(id);
    expect([ran, panel.search.focused]).toEqual([["notifications", "toggle_left", "toggle_agent"], true]);
  });
  test("has Skipper in full colour beside the name, not an icon in one ink", () => {
    expect([named("BrandMark").length, texts().includes("Deckhand")]).toEqual([1, true]);
  });
  test("New… offers a session, a chat, a Dry Dock, a project and a folder", async () => {
    press("new");
    expect(menu().map(({ id }) => id)).toEqual(["session", "chat", "dock", "project", "folder", "chat-pi", "chat-claude"]);
    for (const id of ["session", "chat", "dock"]) pick("new", id);
    expect([ui().new_menu_open, ui().dry_dock_open, lastSent()]).toEqual([true, true, { type: "agent.start", harness: "pi", place: { kind: "session" } }]);
    pick("new", "folder");
    enter("/here");
    await settled();
    expect(lastSent()).toEqual({ type: "workspace.open", path: "/here" });
  });
  test("a folder is chosen in the Mac's own chooser, and is used at once", async () => {
    pick("new", "project");
    folder("/picked");
    press("prompt-browse");
    await settled();
    expect([lastSent(), panel.prompt.modal.is_open()]).toEqual([{ type: "project.add", what: { kind: "folder", folder: "/picked" } }, false]);
  });
  test("a chat starts with any agent that is installed", async () => {
    for (const harness of ["pi", "claude"]) {
      pick("new", `chat-${harness}`);
      expect(lastSent()).toEqual({ type: "agent.start", harness, place: { kind: "session" } });
    }
    await update({ start: { everywhere: [], projects: [] } });
    pick("new", "chat");
    await update({ start: null });
    pick("new", "chat");
    expect(toasts).toEqual(["No agent is installed for a chat", "The Chats folder is not available"]);
  });
  test("the filter of the sessions is the core's: each is asked for, and what it says is what is listed", async () => {
    for (const [id, key] of [["running", "running"], ["waiting", "waiting"], ["pinned", "pinned"], ["hidden", "show_hidden"]]) {
      pick("filter-sessions", id);
      expect(lastSent()).toEqual({ type: "view.filter", [key]: true });
      await filter({ [key]: true });
      expect([listed().includes(first), listed().includes(waiting)]).toEqual([["running", "show_hidden"].includes(key), ["waiting", "show_hidden"].includes(key)]);
    }
    pick("filter-sessions", "attention");
    expect(lastSent()).toEqual({ type: "view.sidebar", view: "attention" });
    await navigate({ sidebar: "attention" });
    expect(listed()).toContain("Needs you, 1");
    pick("filter-sessions", "read-all");
    expect(lastSent()).toEqual({ type: "session.mark_all_read" });
  });
  test("the order is asked for of the list on screen, and is the core's ranks", async () => {
    pick("filter-sessions", "sort-name");
    expect(lastSent()).toEqual({ type: "view.sort", section: "sessions", by: "name" });
    await navigate({ open: ["ses_2", "ses_1"], projects: ["prj_3", "prj_2", "prj_1"] });
    expect(listed().slice(1, 3)).toEqual([waiting, first]);
    projectsTab();
    pick("filter-projects", "sort-created");
    expect([lastSent(), projects()]).toEqual([{ type: "view.sort", section: "projects", by: "created" }, ["Checkout", "website", "deckhand"]]);
  });
  test("a hidden one is left out until it is asked for, or waits for the user", async () => {
    const { sessions } = defaults();
    await update({ sessions: { ses_1: { ...sessions.ses_1, hidden: true }, ses_2: { ...sessions.ses_2, hidden: true } } });
    expect(listed()).toEqual(["Sessions, 1", waiting]);
    await filter({ show_hidden: true });
    expect(listed()).toContain(first);
  });
  test("the filter has the keyboard when the core points at it, each time and also as the column opens", async () => {
    const ask = { focus: "sidebar_filter" };
    await navigate(ask);
    expect(panel.search.focused).toBe(true);
    await navigate({});
    panel.search.focused = false;
    await navigate(ask);
    expect(panel.search.focused).toBe(true);
    show(Sidebar);
    await settled();
    expect([panel.search.focused, request("view.focus")]).toEqual([true, Array(3).fill({ type: "view.focus", widget: "" })]);
  });
  test("an echo of an earlier key does not undo a later one, and a filter from elsewhere is shown", async () => {
    panel.search.set_value("a");
    panel.search.set_value("ab");
    await filter({ text: "a" });
    expect(panel.search.value()).toBe("ab");
    await filter({ text: "elsewhere" });
    expect([panel.search.value(), sent.map(({ text }) => text)]).toEqual(["elsewhere", ["a", "ab"]]);
  });
});

const results = () => all({ drawn: named("ScrollArea", "search-results")[0] }).filter((one) => one.component === "Row" && last(one, "on_click")).map((one) => last(one, "label"));

describe("the sidebar's sessions", () => {
  test("are in sections; Atlas's own is not among them", async () => {
    await update({ sessions: { ...defaults().sessions, ses_5: session(5, "Starred", { pinned: 0 }) } });
    expect(listed().slice(0, 4)).toEqual(["Sessions, 3", "Pinned, 1", "Starred, pi, Idle", "Active, 2"]);
    expect(texts()).not.toContain("Atlas itself");
  });
  test("only one that waits, asks, runs or failed has a pill, and the first two the !", async () => {
    const { sessions } = defaults();
    await update({ sessions: { ...sessions, ses_4: { ...sessions.ses_4, mark: "error" }, ses_5: session(5, "Asked", { mark: "question" }) } });
    expect(pills().map(([, word]) => word).sort()).toEqual(["Error", "Question", "Running", "Waiting"]);
    expect(named("Icon", "circle-alert")).toHaveLength(2);
    await update({ agents: { agt_10: agent(10, "pi", { activity: { state: "idle", after: "finished" } }) }, sessions: { ses_1: session(1, "Done") } });
    expect(listed()).toContain("Done, pi, Done");
    await update({ sessions: { ses_1: session(1, "Done", { unseen: true }) } });
    expect(listed()).toContain("Done, pi, Finished");
  });
  test("each harness has an icon and an ink of its own", async () => {
    for (const [harness, ink] of [["pi", "info"], ["claude", "accent"], ["codex", "success"], ["copilot", "primary"], ["antigravity", "link"]]) {
      await update({ agents: { agt_10: agent(10, harness) } });
      expect(last(named("Icon", harness)[0], "ink")).toBe(ink);
    }
    await update({ sessions: { ses_1: session(1, "Files", { main: undefined }) } });
    expect(listed()).toContain("Files, Files, Idle");
    await update({ sessions: { ses_1: session(1, "Shell") }, tabs: { tab_10: { ...SEEN.tabs.tab_10, shows: { kind: "shell", state: "running" } } } });
    expect(listed()).toContain("Shell, Terminal, Idle");
    await update({ tabs: { tab_10: { ...SEEN.tabs.tab_10, shows: { kind: "browser", url: "about:blank", loading: false, page: "open", private_page: false, per_cent_zoom: 100 } } } });
    expect(listed()).toContain("Shell, Browser, Idle");
  });
  test("a click on one shows it, and starts it again if its agent has exited", async () => {
    setUi({ plugins_open: true, plugins_pending: true });
    await update({ agents: { agt_10: agent(10, "pi", { activity: { state: "exited", outcome: { result: "done", warnings: [] } } }) } });
    core.on("agent.resume", () => ({ agent: "agt_10" }));
    click(first);
    await settled();
    expect([sent, ui().plugins_open]).toEqual([[{ type: "view.left_tab", tab: "sessions", keep_layout: true }, { type: "session.focus", session: "ses_1" }, { type: "agent.resume", what: { kind: "agent", agent: "agt_10" } }], false]);
  });
  test("a right click anywhere on one opens the menu of its ⋯", () => {
    press("more-session-ses_1");
    const before = menu();
    panel.menu.dismiss();
    const right = named("div").find((one) => one.calls.some((call) => call.name === "on_mouse_down"));
    right!.calls.find((call) => call.name === "on_mouse_down")!.args[1]({}, cx);
    expect(menu()).toEqual(before);
  });
  test("by project, each heading with the project's own actions", () => {
    pick("filter-sessions", "grouped");
    expect(listed().slice(1, 5)).toEqual(["deckhand, 1", first, "website, 1", waiting]);
    pick("more-group-project-prj_2", "pin");
    expect(lastSent()).toEqual({ type: "session.pin", what: { kind: "project", project: "prj_2" }, pinned: true });
  });
  test("a folded group keeps what waits for the user, and so does a folded section", () => {
    pick("filter-sessions", "grouped");
    click("website, 1");
    expect(listed()).toContain(waiting);
    click("Sessions, 2");
    expect(listed().slice(0, 3)).toEqual(["Sessions, 2", waiting, "Chats, 1"]);
    expect(lastSent()).toEqual({ type: "view.fold", section: "sessions", folded: true });
  });
  test("the menu says why it is as it is, and has what can be done; the list does not move for it", async () => {
    const before = listed();
    press("more-session-ses_1");
    expect([menu()[0].label, menu()[0].disabled, listed()]).toEqual(["It is at work", true, before]);
    for (const id of ["pin", "hide", "unread", "restart", "message", "handoff", "close", "path", "reveal"]) chooseSession(id);
    await settled();
    const what = { kind: "session", session: "ses_1" };
    expect(sent).toEqual(expect.arrayContaining([
      { type: "session.pin", what, pinned: true }, { type: "session.hide", what, hidden: true }, { type: "session.mark_unread", session: "ses_1", tab: "tab_10", unread: true },
      { type: "session.close", session: "ses_1" }, { type: "agent.restart", which: { kind: "one", agent: "agt_10" } },
      { type: "file.copy_path", path: "/me/history" }, { type: "file.reveal_outside", path: "/me/history" },
    ]));
    expect([ui().message_to, ui().handoff_open]).toEqual([{ session: "ses_1" }, true]);
    pick("more-session-ses_3", "read");
    expect(lastSent()).toEqual({ type: "session.mark_unread", session: "ses_3", unread: false });
  });
  test("one is renamed in a dialog, which stays when the core refuses the name", async () => {
    core.on("conversation.rename", () => refuse("busy", "Try later"));
    chooseSession("rename");
    enter("New name");
    await settled();
    expect([lastSent(), panel.prompt.modal.is_open(), texts().includes("Try later")]).toEqual([{ type: "conversation.rename", conversation: "conv_11", title: "New name" }, true, true]);
    core.on("conversation.rename", () => ({}));
    submit();
    await settled();
    expect(panel.prompt.modal.is_open()).toBe(false);
  });
  test("the info of one is shown, and from there copied or sent to Atlas", async () => {
    core.on("agent.send", () => ({ mail: "mail_1", state: "queued" }));
    press("info-session-ses_1");
    await settled();
    expect(named("KeyValueRow").map(({ args }) => args)).toEqual(expect.arrayContaining([["Session", "conv_11"], ["Agent", "pi"], ["Folder", "/me/deckhand"], ["Title", "Info of conv_11"]]));
    submit();
    await settled();
    expect(lastSent()).toEqual({ type: "conversation.info", conversation: "conv_11", copy: true });
    chooseSession("info");
    await settled();
    press("info-send");
    expect(lastSent()).toEqual({ type: "agent.send", to: "agt_90", text: "The facts" });
  });
  test("info that cannot be read says why, and a late answer is not shown for another session", async () => {
    core.on("conversation.info", ({ conversation }) => conversation === "conv_11" ? LATER : refuse("busy", "Not ready"));
    press("info-session-ses_1");
    await settled();
    press("info-session-ses_2");
    await settled();
    core.finish(core.running("conversation.info"), facts("conv_11"));
    await settled();
    expect([texts().includes("Not ready"), named("KeyValueRow")]).toEqual([true, []]);
  });
  test("info that was copied for one session does not close that of the next, nor is it sent twice", async () => {
    core.on("conversation.info", ({ conversation, copy }) => copy ? LATER : facts(conversation));
    press("info-session-ses_1");
    await settled();
    submit(); submit();
    press("info-session-ses_2");
    await settled();
    expect(core.runningAll("conversation.info")).toHaveLength(1);
    core.finish(core.running("conversation.info"), facts("conv_11"));
    await settled();
    expect([panel.info.modal.is_open(), panel.info.facts.conversation]).toEqual([true, "conv_12"]);
  });
  test("a branch is what the files on screen say, not what was asked for earlier", async () => {
    projectsTab();
    core.on("worktree.list", () => ({ root: TREE.root, worktrees: CHECKOUTS, branches: [], loading: false }));
    click("deckhand");
    await settled();
    press("back");
    await update({ file_tree: { ...TREE, checkouts: [checkout(TREE.root, "fresh")] } });
    expect(texts()).toContain("deckhand · fresh");
  });
  test("what the core refuses is said; what it asks about is not, for the window asks", async () => {
    core.on("session.close", () => refuse("busy", "It is busy"));
    chooseSession("close");
    await settled();
    core.asksFirst("session.close", "Stop it?");
    chooseSession("close");
    await settled();
    expect([toasts, core.asks().length]).toEqual([["It is busy"], 1]);
  });
  test("with none, there is a way to start one, or to what is hidden, or out of the filters", async () => {
    await update({ sessions: {} });
    press("empty-new");
    expect(ui().new_menu_open).toBe(true);
    await update({ sessions: { ses_1: session(1, "Hidden", { hidden: true }) } });
    press("empty-hidden");
    expect(lastSent()).toEqual({ type: "view.filter", show_hidden: true });
    await filter({ running: true });
    press("empty-clear");
    expect(lastSent()).toEqual({ type: "view.filter", running: false, waiting: false, pinned: false });
  });
  test("a change of something else does not draw it again", async () => {
    const before = changes;
    setUi({ unrelated: true });
    await update({ usage: null });
    expect(changes).toBe(before);
  });
});

describe("the search", () => {
  beforeEach(() => { press("search-open"); });
  test("has open sessions, projects, saved sessions and saved chats in one list, or one of them", () => {
    const all = results();
    const each = [1, 2, 3, 4].map((n) => (last(named("SegmentedControl")[0], "on_select")(n, cx), results()));
    expect([each.map((part) => part.length), each.flat()]).toEqual([[4, 3, 2, 1], all]);
  });
  test("result 31 is reachable in each group without moving other groups; a new query resets them", async () => {
    const rows = (make: (i: number) => [string, object]) => Object.fromEntries(Array.from({ length: 31 }, (_, i) => make(i + 1)));
    await update({
      sessions: rows((i) => [`ses_${100 + i}`, session(100 + i, `Match ${i}`)]),
      projects: rows((i) => [`prj_${i}`, project(`prj_${i}`, `Match ${i}`)]),
      history: {
        ...rows((i) => [`conv_${i}`, conversation(i, `Match ${i}`, { project: "prj_1" })]),
        ...rows((i) => [`conv_${i + 31}`, conversation(i + 31, `Match ${i}`)]),
      },
    });
    expect(results()).toHaveLength(120);
    for (const [i, group] of ["chats", "saved", "projects", "open"].entries()) {
      press(`show-more-search-${group}`);
      expect(results()).toHaveLength(121 + i);
    }
    panel.search.set_value("Match");
    expect(results()).toHaveLength(120);
  });
  test("finds by title, project and harness", () => {
    for (const query of ["LOGIN", "website claude", "fix code"]) {
      panel.search.set_value(query);
      expect(results()).toEqual(["Fix login, Claude Code"]);
    }
  });
  test("keeps to its filters: nothing saved runs, and no project does", () => {
    press("search-filter-running");
    expect(results()).toEqual(["Session 1, pi"]);
    press("search-filter-waiting");
    expect(results()).toEqual(["Session 1, pi", "Fix login, Claude Code"]);
    press("search-clear");
    expect(results()).toHaveLength(10);
  });
  test("a saved one is resumed by what its harness calls it, and one whose file is gone is not", () => {
    click("Lost, pi");
    expect(sent).toEqual([]);
    press("search-open");
    click("Old work, pi");
    expect(lastSent()).toEqual({ type: "session.open", conversation: "conv_1", project: "prj_1" });
  });
  test("Enter takes the first that is found: an open session, a project, a saved one", () => {
    for (const [text, want] of [["Fix login", { type: "session.focus", session: "ses_2" }], ["/me/website", { type: "project.select", project: "prj_2" }], ["question", { type: "session.open", conversation: "conv_3" }]] as const) {
      press("search-open");
      panel.search.set_value(text);
      draw();
      panel.search.submit();
      expect([lastSent(), panel.searchModal.is_open()]).toEqual([want, false]);
    }
  });
});

describe("other machines", () => {
  const far = "Far away, Claude Code, Idle";
  const other = (n: number, title: string, more = {}) => session(n, title, { project: at("prj_6"), ...more }, at);
  beforeEach(() => machines());
  test("are a tree: this Mac first, and in each machine its sessions, chats and Dry Docks", async () => {
    await update({ sessions: { ...SEEN.sessions, [at("ses_4")]: other(4, "A chat", { project: undefined }), [at("ses_3")]: other(3, "Dock", { project: at("prj_3") }) }, projects: { ...SEEN.projects, [at("prj_3")]: project(at("prj_3"), "Dock", { dock: at("dock_3") }) } });
    expect(listed()[0]).toBe("studio, This Mac, 5");
    expect(listed().slice(listed().indexOf("box, Online, 3"), -2)).toEqual(["box, Online, 3", "Sessions, 1", far, "Chats, 1", "A chat, Terminal, Idle", "Dry Docks, 1", "Dock, Terminal, Idle", "mini, Offline, 1"]);
  });
  test("without one, or while they are off, this Mac is no level of its own", async () => {
    await update({ settings: { ...SEEN.settings, machines_on: false } });
    expect([listed()[0], listed().includes(far)]).toEqual(["Sessions, 3", false]);
    await update({ settings: SEEN.settings, workspaces: defaults().workspaces });
    expect(listed()[0]).toBe("Sessions, 3");
  });
  test("a fold is of one machine's section, and is kept as machines come and go", async () => {
    click("Sessions, 1");
    await update({ workspaces: defaults().workspaces });
    await update({ workspaces: SEEN.workspaces });
    expect([listed().includes(far), listed().includes(first)]).toEqual([false, true]);
  });
  test("fold, but for what waits there, of each kind", async () => {
    await update({ sessions: { ...SEEN.sessions, [at("ses_4")]: other(4, "Needs me", { project: undefined, mark: "waiting" }) } });
    click("box, Online, 2");
    expect([listed().includes(far), listed().includes("Needs me, Terminal, Waiting")]).toEqual([false, true]);
    click("studio, This Mac, 5");
    expect(listed()).toContain(waiting);
  });
  test("a section's filter is its own, the core's is of every machine, and a machine it leaves nothing of is not there", async () => {
    pick("filter-chats", "waiting");
    expect(listed()).toContain(far);
    await filter({ waiting: true });
    expect([listed().includes(waiting), listed().some((line) => /^(box|mini)/.test(line))]).toEqual([true, false]);
  });
  test("a filter that is on has its button in sight, or one that clears it, whatever is folded or left out", async () => {
    pick("filter-chats", "waiting");
    click("studio, This Mac, 3");
    expect(button("filter-chats")).toBeUndefined();
    press("filters-clear");
    expect(button("filters-clear")).toBeUndefined();
    await filter({ pinned: true });
    press("filters-clear");
    expect(lastSent()).toEqual({ type: "view.filter", running: false, waiting: false, pinned: false });
  });
  test("what was waiting on a machine that is off is no wait: it folds away, stays hidden, and fits no such filter", async () => {
    const s = { ...SEEN.sessions[at("ses_7", MINI)], mark: "waiting", hidden: true };
    await update({ sessions: { [s.session]: s } });
    expect(texts()).not.toContain(s.title);
    await filter({ show_hidden: true });
    expect(listed()).toContain("Out of reach, pi, Offline");
    click("mini, Offline, 1");
    expect(texts()).not.toContain(s.title);
    await filter({ waiting: true, show_hidden: true });
    expect(listed()).not.toContain("mini, Offline, 1");
  });
  test("two machines can have a session of the same number", async () => {
    await update({ sessions: { ...SEEN.sessions, [at("ses_1")]: other(1, "Same") } });
    chooseSession("close");
    pick(`more-session-${at("ses_1")}`, "close");
    expect(sent.map(({ session }) => session)).toEqual(["ses_1", at("ses_1")]);
  });
  test("one with nothing open says so in a line, with the way to a first folder", async () => {
    await update({ projects: {}, sessions: {} });
    expect(texts()).toContain("Nothing open");
    press(`folder-machine-${BOX}`);
    expect(button("prompt-browse")).toBeUndefined();
    enter("~/app");
    expect(lastSent()).toEqual({ type: "project.add", what: { kind: "folder", folder: "~/app", machine: BOX } });
  });
  test("one that is off is connected from its line; the machines have a window", () => {
    press(`act-machine-${MINI}`);
    click("Machines, 2");
    expect([lastSent(), ui().machines_open]).toEqual([{ type: "machine.connect", machine: MINI }, true]);
  });
  test("the core's words for what a machine needs are each a command", async () => {
    for (const [state, type] of [["offline", "machine.connect"], ["stale", "machine.connect"], ["refused", "machine.connect"], ["needs_login", "machine.repair"], ["not_installed", "machine.repair"], ["needs_update", "machine.update"], ["updating", "machine.update"]]) {
      await update({ workspaces: { ...SEEN.workspaces, machines: [{ ...SEEN.workspaces.machines[0], state }] } });
      sent.length = 0;
      press(`act-machine-${BOX}`);
      if (type === "machine.repair") {
        expect([sent, panel.sure.is_open()]).toEqual([[], true]);
        last(named("ConfirmModal")[0], "on_confirm")();
      }
      expect(sent).toEqual([{ type, machine: BOX, ...(state === "updating" && { cancel: true }) }]);
    }
  });
  test("a page of it, its name, and to let it go", async () => {
    core.on("machine.open_page", () => ({ tab: "tab_44", session: "ses_4" }));
    const select = (id: string) => pick(`more-machine-${BOX}`, id);
    select("page"); enter("65536");
    expect(sent).toEqual([]);
    enter("3000/docs"); await settled();
    select("rename"); enter("Tower"); await settled();
    select("remove");
    expect(sent).toEqual([{ type: "machine.open_page", machine: BOX, port: 3000, path: "/docs" }, { type: "machine.rename", machine: BOX, name: "Tower" }, { type: "machine.remove", machine: BOX }]);
  });
});

describe("the sidebar's projects", () => {
  beforeEach(projectsTab);
  test("have a way back to the sessions, which leaves a page beside them open", async () => {
    await update({ desk: { ...SEEN.desk, left_tab: "plugins" } });
    press("back");
    expect([listed().includes(first), sent]).toEqual([true, []]);
  });
  test("a tab of the core's that is about a project shows them, each time", async () => {
    press("back");
    for (const left_tab of ["docks", "tools", "inventory", "project_settings"]) {
      await update({ desk: { ...SEEN.desk, left_tab } });
      expect(projects()).toHaveLength(3);
      press("back"); await settled();
      expect(lastSent()).toEqual({ type: "view.left_tab", tab: "sessions", keep_layout: true });
    }
  });
  test("a click selects one, which is marked, and asks for its checkouts until git is done", async () => {
    let calls = 0;
    core.on("worktree.list", ({ path }) => ({ root: path!, branches: [], worktrees: [], loading: ++calls < 3 }));
    click("website");
    await settled();
    expect([sent[0], request("worktree.list"), last(row("website"), "selected")]).toEqual([{ type: "project.select", project: "prj_2" }, Array(3).fill({ type: "worktree.list", path: "/me/website" }), true]);
  });
  test("each has its branch and what is not pushed; its checkouts and sessions are under it", async () => {
    press("expand-project-prj_1");
    expect(sent[0]).toEqual({ type: "view.expand_row", path: TREE.root, expanded: true });
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    expect(rows()).toEqual(expect.arrayContaining(["Browse feat/x", first, "Resume Old work, pi"]));
    click("Browse feat/x");
    await settled();
    expect([lastSent(), ui().ide_root]).toEqual([{ type: "file_tree.set_root", path: "/me/wt/x", base: TREE.root }, "/me/wt/x"]);
    press("work-prj_1-/me/wt/x");
    expect(lastSent()).toEqual({ type: "worktree.session", project: "prj_1", path: "/me/wt/x", harness: "pi" });
    press("clean-prj_1-/me/wt/x");
    expect(lastSent()).toEqual({ type: "worktree.remove", path: "/me/wt/x" });
  });
  test("one that is not on screen is browsed in its own folder", async () => {
    pick("more-project-prj_2", "files");
    await settled();
    expect([lastSent(), ui().ide_root, ui().ide_open]).toEqual([{ type: "project.select", project: "prj_2" }, "/me/website", true]);
  });
  test("two projects of one repository have the same checkouts, and buttons of their own", async () => {
    await update({ projects: { ...defaults().projects, prj_2: project("prj_2", "second", { folder: TREE.root }) } });
    for (const id of [1, 2]) {
      press(`expand-project-prj_${id}`);
      press(`work-prj_${id}-/me/wt/x`);
      expect(lastSent().project).toBe(`prj_${id}`);
    }
    expect(rows().filter((one) => one === "Browse feat/x")).toHaveLength(2);
  });
  test("its menu: pin, rename, remove; and forgetting what is gone", async () => {
    chooseProject("pin"); chooseProject("rename"); enter("Name"); await settled();
    chooseProject("hide"); chooseProject("path"); chooseProject("reveal");
    const what = { kind: "project", project: "prj_1" };
    expect(sent).toEqual([{ type: "session.pin", what, pinned: true }, { type: "project.rename", project: "prj_1", name: "Name" }, { type: "session.hide", what, hidden: true }, { type: "file.copy_path", path: TREE.root }, { type: "file.reveal_outside", path: TREE.root }]);
    await update({ projects: { prj_1: project("prj_1", "Gone", { missing: true }) } });
    chooseProject("forget"); press("forget-missing");
    expect(request("project.forget_missing")).toEqual(Array(2).fill({ type: "project.forget_missing", which: { projects: ["prj_1"] } }));
  });
  test("adding one, by its path or a folder that was open; one that is refused stays to be put right", async () => {
    core.on("project.add", () => refuse("busy", "This cannot be added"));
    press("add-project"); enter("/folder"); await settled();
    expect([lastSent().what, panel.prompt.field.value(), texts().includes("This cannot be added")]).toEqual([{ kind: "folder", folder: "/folder" }, "/folder", true]);
    panel.prompt.field.set_value(""); click("Choose notes");
    expect(lastSent().what.folder).toBe("/me/notes");
  });
  test("the folders the IDE had open are below them: open, add, reveal, forget", () => {
    click("Open notes in the IDE");
    for (const id of ["add", "reveal", "forget"]) pick("more-folder-/me/notes", id);
    const path = "/me/notes";
    expect(sent).toEqual([{ type: "workspace.open", path }, { type: "project.add", what: { kind: "folder", folder: path } }, { type: "file.reveal_outside", path }, { type: "workspace.forget", path }]);
  });
  test("a dock's project says so, and opens the docks", () => {
    expect(projects()).toContain("Checkout");
    press("dock-project-prj_3");
    expect(ui().dry_dock_open).toBe(true);
  });
});

describe("the pages at the bottom", () => {
  test("are named, each with its number", () => {
    expect(rows().slice(-10)).toEqual(["Dry Docks, 1", "Projects, 3", "Chats, 2", "Machines", "Open in IDE", "All jobs", "Mods", "Services", "Usage", "Global settings"]);
  });
  test("a mod that needs the user and a service that failed are marked", async () => {
    await update({
      plugins: { pending: { about: { plugin: "pending", name: "Pending", version: "1", package: "ab".repeat(32), state: "waiting_for_review", errors: 0, capabilities: [] }, shown: { actions: [], bars: [], styles: [] }, data: {} } },
      services: { "u/test": { service: "u/test", name: "Test", status: "failed", health: "none", restarts: 0, stopped_by_user: false, changed: false, start: "deckhand", restart: "never", hash: "ab".repeat(32), placement: "host" } },
    });
    expect(rows()).toEqual(expect.arrayContaining(["Mods, 1, 1 needs you", "Services, 1 failed"]));
  });
  test("go to their pages, and the page on screen is marked", async () => {
    for (const [name, tab] of [["All jobs", "all_jobs"], ["Mods", "plugins"], ["Services", "services"]]) {
      click(name); await settled();
      expect([lastSent(), last(row(name), "selected")]).toEqual([{ type: "view.left_tab", tab, keep_layout: true }, true]);
    }
    last(named("Row").findLast((one) => last(one, "label") === "Dry Docks, 1"), "on_click")({}, cx);
    click("Machines"); click("Usage"); click("Global settings");
    expect([ui().dry_dock_open, ui().machines_open, ran]).toEqual([true, true, ["usage_page", "settings"]]);
  });
  test("a project starts any agent of the machine it is on", async () => {
    await machines(); projectsTab();
    for (const id of ["prj_1", at("prj_6")]) {
      for (const harness of ["pi", "claude"]) {
        pick(`more-project-${id}`, harness);
        expect(lastSent()).toEqual({ type: "agent.start", harness, place: { kind: "session", project: id }, ...(id.includes("@") && { launch_revision: "rev-1" }) });
      }
    }
    press(`more-project-${at("prj_6")}`);
    expect(menu().map(({ id }) => id)).not.toContain("files");
  });
  test("a new session in a project of another machine starts there, from its button, its menu and New…", async () => {
    const project = at("prj_6");
    await machines({ desk: { ...SEEN.desk, project } }); projectsTab();
    press(`new-project-${project}`); pick(`more-project-${project}`, "start"); pick("new", "session");
    expect(sent).toEqual(Array(3).fill({ type: "agent.start", harness: "pi", place: { kind: "session", project }, launch_revision: "rev-1" }));
  });
  test("Projects and Chats open over the window, and the sessions stay listed", () => {
    const before = listed();
    click("Projects, 3"); click("Chats, 2");
    expect([ran, sent, listed()]).toEqual([["show_projects", "show_chats"], [], before]);
  });
});

test("ago, in the one unit that says it", () => {
  expect([0, 30, 90, 7200, 200000].map((s) => model.ago(s && 1e6 - s, 1e6))).toEqual(["", "now", "1m", "2h", "2d"]);
});

describe("retained clicks and replies", () => {
  test("a replacement project cannot take the old menu, prompt, checkout or start", async () => {
    projectsTab();
    press("expand-project-prj_1");
    const clean = last(button("clean-prj_1-/me/wt/x"), "on_click");
    const start = last(button("new-project-prj_1"), "on_click");
    chooseProject("rename");
    press("more-project-prj_1");
    await update({ projects: { prj_1: project("prj_1", "replacement") } });
    sent.length = 0;
    clean({}, cx); start({}, cx); choose("hide"); enter("Stale");
    expect([sent, panel.prompt.modal.is_open()]).toEqual([[], true]);
    chooseProject("hide");
    expect(lastSent().what).toEqual({ kind: "project", project: "prj_1" });
  });
  test("changing a launch revision or disconnecting a machine cancels its retained click", async () => {
    await machines(); projectsTab();
    const id = at("prj_6");
    press(`more-project-${id}`);
    await update({ projects: { [id]: { ...SEEN.projects[id], launch_revision: "rev-2" } } });
    choose("pi");
    expect(sent).toEqual([]);
    pick(`more-project-${id}`, "pi");
    expect(lastSent().launch_revision).toBe("rev-2");
    press(`more-project-${id}`);
    await update({ workspaces: defaults().workspaces });
    choose("hide");
    expect(sent).toHaveLength(1);
  });
  test("even a handler already drawn rechecks offline and actions, including absent actions", async () => {
    const focus = last(row(first), "on_click");
    const page = last(row("Mods"), "on_click");
    press("more-session-ses_1");
    setUi({ core: { state: "offline" } });
    focus({}, cx); page({}, cx); choose("close");
    setUi({ core: null });
    for (const actions of [null, { can: [] }]) {
      await update({ actions }); focus({}, cx); page({}, cx);
    }
    expect([sent, ui().plugins_open]).toEqual([[], undefined]);
    await update({ actions: { can: CAN } });
    click(first);
    expect(lastSent()).toEqual({ type: "session.focus", session: "ses_1" });
  });
  test("an earlier selection's delayed reply cannot open a new menu on today's project", async () => {
    projectsTab();
    core.on("project.select", ({ project }) => project === "prj_1" ? LATER : (core.show({ desk: { ...SEEN.desk, project } }), {}));
    press("new-project-prj_1");
    click("website");
    await settled();
    core.finish(core.running("project.select"), {});
    await settled();
    expect([ui().new_menu_open, last(row("website"), "selected")]).toEqual([undefined, true]);
    press("new-project-prj_2"); await settled();
    expect(ui().new_menu_open).toBe(true);
  });
  test("saving the submitted project name cannot discard text typed afterwards", async () => {
    projectsTab();
    core.on("project.rename", () => LATER);
    chooseProject("rename"); enter("Then");
    await settled();
    panel.prompt.field.set_value("Now");
    core.finish(core.running("project.rename"), {});
    await settled();
    expect([panel.prompt.modal.is_open(), panel.prompt.field.value(), lastSent().name]).toEqual([true, "Now", "Then"]);
  });
});

test("a copy goes only to the run and folder of the named machine; saved menus use the conversation id", async () => {
  const id = at("prj_6");
  await machines({
    projects: { ...SEEN.projects, prj_1: { ...SEEN.projects.prj_1, elsewhere: [id] } },
    workspaces: { ...SEEN.workspaces, machines: [{ ...SEEN.workspaces.machines[0], core: "visit-1" }] },
    sessions: defaults().sessions,
  });
  core.on("conversation.resume_copy", () => ({ session: "ses_8" }));
  chooseSession(`continue-${id}`);
  expect(lastSent()).toEqual({ type: "conversation.resume_copy", conversation: "conv_11", to: BOX, project: id, core: "visit-1", folder: "/srv/server" });
  press("more-session-ses_1");
  await update({ workspaces: SEEN.workspaces });
  choose(`continue-${id}`);
  expect(request("conversation.resume_copy")).toHaveLength(1);
  projectsTab();
  press("expand-project-prj_1");
  for (const entry of ["pin", "hide", "resume"]) pick("more-saved-conv_1", entry);
  const what = { kind: "conversation", conversation: "conv_1" };
  expect(sent.slice(-3)).toEqual([{ type: "session.pin", what, pinned: true }, { type: "session.hide", what, hidden: true }, { type: "session.open", project: "prj_1", conversation: "conv_1" }]);
  await settled();
  await update({ history: { conv_1: { ...defaults().history.conv_1, gone: true } } });
  press("more-saved-conv_1");
  expect(menu().map((item) => item.id)).not.toContain(`continue-${id}`);
});

describe("the status bar", () => {
  test("leaves a lost session holder to the update bar, which has the way back", async () => {
    await update({ actions: { can: ["holder.recover"] }, status: { version: "1.0", holder: "lost", offers: [], update: { state: "up_to_date", checks: true, later: false, signed: true } } });
    setUi({ core: { state: "connected" } });
    show(StatusBar);
    expect([texts(), pills(), named("Panel")]).toEqual([[], [], []]);
    show(UpdateBar);
    expect(texts()).toContain("Session holder disconnected");
    press("holder.recover");
    await settled();
    expect(sent).toEqual([{ type: "holder.recover" }]);
  });
});

test("search's pinned filter keeps the first pinned project (pinned: 0) and attention mode groups offline sessions as Idle", async () => {
  await update({
    projects: {
      prj_1: project("prj_1", "deckhand", { pinned: 0 }),
      prj_2: project("prj_2", "website", { pinned: 1 }),
    },
  });
  press("search-open");
  press("search-filter-pinned");
  expect(results()).toContain("deckhand");
  expect(results()).toContain("website");
  press("search-close");

  await machines({
    navigation: { ...defaults().navigation, sidebar: "attention" },
    sessions: {
      [at("ses_7", MINI)]: { ...SEEN.sessions[at("ses_7", MINI)], mark: "waiting", used: 90 },
    },
  });
  const allTexts = texts();
  expect(allTexts).toContain("Idle");
  expect(allTexts).not.toContain("Needs you");
});

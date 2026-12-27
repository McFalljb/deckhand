// The sidebar. (What draws them: sidebar.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, ROOT, STATES } from "./load";
import { ACTIONS, answers, begin, button, change, choose, chosen, click, COMMANDS, createDeckhandStore, cx, dialog, draw, DryDocks, FILES, LANE, lastSent, LIBRARY, listed, menu, model, named, newSession, OWN, panel, pick, pills, press, PROJECTS, projects, ran, read, rig, rows, sent, session, settled, setUi, show, Sidebar, startIn, starts, state, StatusBar, store, submit, texts, toasts, views, watching } from "./sidebar";
beforeEach(begin);

describe("the files", () => {
  test("each manifest is of a slot the layout has", () => {
    const manifests = LANE.map((name) => JSON.parse(read(`panels/${name}/panel.json`)));
    expect(manifests).toEqual([{ slot: "sidebar", order: 0, not_yet: true }, { slot: "overlays", order: 20, not_yet: true }, { slot: "status_bar", order: 0 }]);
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

/** Two more machines: one that is on, with a session, and one that is not. */
const machines = () =>
  change((v) => {
    Object.assign(v.workspaces, {
      machines_enabled: true,
      machines: [{ no: 7, name: "box", status: "offline", label: "Offline", action: "Connect" }, { no: 8, name: "mini", status: "online", label: "Online", action: "", hub_add_project: true }],
    });
    v.settings.machines = { items: [{ no: 7, why: "The connection timed out" }] };
    v.sessions.open.push(session(4, { project: 0, machine: 8, title: "Far away", agent: "codex", shown_at: 0 }), session(5, { project: 2, title: "Fresh", shown_at: 0 }));
  });

/** The panels in what they can look like: whatever is folded is open. */
const LOOKS: [string, () => void][] = [
  ["sessions", () => show(Sidebar).folded.clear()],
  ["sessions by project, one line each", () => Object.assign(show(Sidebar), { grouped: true, dense: true }).folded.clear()],
  ["projects", () => {
    setUi({ sidebar_tab: "projects" });
    change((v) => Object.assign(v.workspaces, { can_forget_missing: true, machines_enabled: true, machines: [{ no: 7, name: "box", status: "offline", action: "Connect", label: "Offline" }] }));
    show(Sidebar);
    for (const id of [1, 2, 3]) panel.expanded.add(id);
  }],
  ["the machines", () => {
    machines();
    show(Sidebar);
  }],
  ["a search", () => {
    change((v) => (v.sessions.filter = "o"));
    show(Sidebar);
  }],
  ["the rail", () => {
    change((v) => (v.desk.left_open = false));
    show(Sidebar);
  }],
  ["the empty sidebar", () => {
    change((v) => Object.assign(v, { sessions: { open: [] }, workspaces: { items: [] } }));
    show(Sidebar);
  }],
  ["the docks", () => {
    setUi({ dry_dock_open: true });
    show(DryDocks);
    panel.opened = "checkout";
    panel.adding = panel.folder(cx);
  }],
  ["a new dock", () => {
    setUi({ dry_dock_open: true });
    show(DryDocks);
    click("Use the template Full stack");
  }],
  ["the status bar", () => {
    setUi({ core: { state: "offline", detail: "no answer" } });
    show(StatusBar);
  }],
];

describe.each(LOOKS)("%s", (name, look) => {
  beforeEach(look);

  test("no two controls share an id, and no two a state", () => {
    const drawn = draw();
    const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    const mounted = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
    expect(mounted.filter((one, i) => mounted.indexOf(one) !== i || one.released)).toEqual([]);
    expect(sent).toEqual([]); // drawing does nothing but draw
  });

  test("every icon is in the window", () => {
    const icons = draw().flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter(({ name }) => name === "icon").map(({ args }) => args[0])));
    if (name !== "the status bar") expect(icons.length).toBeGreaterThan(0);
    expect(icons.filter((icon) => !LIBRARY.has(icon) && !OWN.has(icon))).toEqual([]);
  });

  test("whatever is pressed, and whatever the menus offer, asks the core only for what it knows", async () => {
    const pressed = new Set<string>();
    const pressAll = async () => {
      for (const { component, args } of draw().filter((one) => last(one, "on_click") && last(one, "disabled") !== true)) {
        const [id] = args;
        if (component === "Row" || pressed.has(id)) continue;
        pressed.add(id);
        look(); // each from the same start
        press(id);
        await settled();
        // a menu: whatever it offers
        for (const { id: entry, disabled } of panel.menu ? menu() : []) {
          if (disabled) continue;
          look();
          pick(id, entry);
          await settled();
        }
      }
      look();
      for (const row of named("Row")) if (last(row, "disabled") !== true) last(row, "on_click")?.({}, cx);
      await settled();
    };
    await pressAll();
    if (name !== "the status bar") expect(pressed.size + sent.length + ran.length).toBeGreaterThan(0);
  }, 60_000); // (a second of work on a machine that is idle)
});

test("before the core said anything, and after it said nothing much, each is drawn", () => {
  store.setState(createDeckhandStore().getState(), true);
  for (const Panel of [Sidebar, DryDocks, StatusBar]) {
    show(Panel);
    expect(draw().length).toBeGreaterThan(0);
  }
  // the layout gives the column its room once the core says that it is open: until then it is the rail
  show(Sidebar);
  expect([named("Tooltip").length, named("SearchInput").length]).toEqual([8, 0]);
  store.setState({ desk: { left_open: true } });
  expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Waiting for Deckhand"]);
});

// ---- the sidebar ----

const REOPEN = (id: number) => ({ type: "focus_session", session: id, reopen: true });
const headings = () => listed().filter((label) => /, \d+$/.test(label));
const NAV = ["Dry Docks", "Projects", "Chats", "Machines", "Open in IDE", "All jobs", "Mods", "Services", "Usage", "Settings"];
const titles = () => rows().filter((label) => /, (pi|Claude Code|Codex|Copilot|Antigravity), /.test(label)).map((label) => label.split(", ")[0]);
describe("each section of open sessions has a filter of its own", () => {
  const section = (key: string) => last(button(`filter-${key}`), "label") ?? "";
  const OPEN = [
    { id: 51, title: "Fix it", project: 901, working: true },
    { id: 52, title: "Plan it", project: 901 },
    { id: 61, title: "Chat one", project: 902, waiting: true, attention_rank: 1 },
    { id: 62, title: "Chat two", project: 902 },
    { id: 71, title: "Dock one", project: 903, working: true },
    { id: 72, title: "Dock two", project: 903, hidden: true },
  ].map((one) => ({ agent: "pi", harness: "pi", machine: 0, ...one }));
  beforeEach(() => {
    change((v) => {
      v.sessions.open = OPEN;
      v.workspaces.items = [{ id: 901, name: "app", cwd: "/a" }, { id: 902, name: "Chats", group: "chats", cwd: "/c" }, { id: 903, name: "both", cwd: "/d" }];
      v.workspaces.docks = [{ id: "d", project: 903, name: "Both" }];
      Object.assign(v.workspaces, { machines_enabled: false, machines: [] });
    });
    show(Sidebar);
  });

  test("sessions, chats and Dry Docks are apart, and the header has no filter and no menu", () => {
    expect(titles()).toEqual(["Fix it", "Plan it", "Chat one", "Chat two", "Dock one"]);
    expect(["filter", "bridge-menu"].filter((id) => named("Button").concat(named("IconButton")).some((one) => one.args[0] === id))).toEqual([]);
  });

  test("the filter of one leaves the others, and the core, alone", () => {
    pick("filter-chats", "waiting");
    expect(titles()).toEqual(["Fix it", "Plan it", "Chat one", "Dock one"]);
    pick("filter-docks", "hidden");
    expect(titles()).toEqual(["Fix it", "Plan it", "Chat one", "Dock one", "Dock two"]);
    expect([section("chats"), section("docks"), section("sessions")]).toEqual(["Waiting", "Hidden too", ""]);
    expect(sent).toEqual([]);
    pick("filter-chats", "all");
    expect(titles()).toContain("Chat two");
  });

  test("that of the sessions is the core's, and only theirs", () => {
    pick("filter-sessions", "running");
    expect(lastSent()).toEqual({ type: "set_filter", running: true });
    change((v) => (v.sessions.only_running = true));
    expect(titles()).toEqual(["Fix it", "Chat one", "Chat two", "Dock one"]);
  });

  test("a section stays, with its filter, when nothing fits", () => {
    pick("filter-docks", "waiting");
    expect(titles()).not.toContain("Dock one");
    expect(section("docks")).toBe("Waiting");
    pick("filter-docks", "all");
    expect(titles()).toContain("Dock one");
  });

  test("what the search is narrowed to, and what is typed there, is its own", () => {
    press("search-open");
    press("search-filter-waiting");
    expect(sent).toEqual([]);
    expect(rows().filter((label) => /^(Fix|Plan|Chat|Dock) \w+, pi$/.test(label))).toEqual(["Chat one, pi"]); // what is found
    expect(titles()).toEqual(["Fix it", "Plan it", "Chat one", "Chat two", "Dock one"]); // the list behind it
    press("search-close");
    press("search-open");
    expect(last(button("search-filter-waiting"), "selected")).toBe(false);
  });
});

test("folders of the Finder become projects, and files alone open, on the open column and on the rail", async () => {
  for (const left_open of [true, false]) {
    change((v) => (v.desk.left_open = left_open));
    show(Sidebar);
    for (const [folders, files, asked] of [
      [["/me/a", "/me/b"], ["/me/c.txt"], [{ type: "add_project", cwd: "/me/a" }, { type: "add_project", cwd: "/me/b" }]],
      [[], ["/me/c.txt"], [{ type: "open_workspace", path: "/me/c.txt" }]],
    ]) {
      sent.length = 0;
      last(named("DropArea")[0], "on_outside")(folders, files, {});
      await settled();
      expect(sent).toEqual(asked);
    }
  }
});

describe("the rail, while the column is shut", () => {
  const tips = () => named("Tooltip").map((one) => one.args[0]);
  const ink = (label: string) => {
    const row = named("Row").find((one) => last(one, "label") === label)!;
    return last(all(last(row, "child")).find((one) => one.component === "Icon")!, "ink");
  };
  beforeEach(() => {
    change((v) => ((v.desk.left_open = false), (v.attention.inbox_pending = 3)));
    show(Sidebar);
  });

  test("is there only then", () => {
    expect([tips().length, button("new")]).toEqual([8, undefined]);
    change((v) => (v.desk.left_open = true));
    expect([tips().length, button("new") !== undefined]).toEqual([0, true]);
  });

  test("has a tip on each icon, with what waits there, and a tint", () => {
    const [atlas, fleet, bell] = ["Atlas, 3 for you", "Fleet, 1 needs you", "Notifications, 4 unread"];
    expect(tips()).toEqual(["Show Bridge, ⌘B", "New…", atlas, "Search sessions, projects and chats", "Projects", fleet, bell, "Settings, ⌘,"]);
    expect(rows()).toEqual(tips());
    expect([ink(atlas), ink(fleet), ink(bell)]).toEqual(["accent", "warning", "accent"]);
    change((v) => Object.assign(v, { attention: {}, notifications: {} }));
    expect([ink("Atlas"), ink("Fleet"), ink("Notifications")]).toEqual(["accent", "secondary", "secondary"]); // Atlas has its own colour, always
    // what agents wrote to each other counts while it waits for the user's word, not while it is queued
    change((v) => (v.tabs = { items: [{ id: 10, session: 1, peer_notices: [{ awaiting: true }, { awaiting: false }] }, { id: 20, session: 2, held_texts: { count: 3 }, peer_notices: [{ awaiting: true }] }] }));
    expect(ink("Notifications, 2 to approve")).toBe("warning");
  });

  test("goes to each of them", () => {
    for (const label of tips()) click(label);
    expect([ran, panel.searchModal.is_open()]).toEqual([["toggle_left", "toggle_agent", "show_projects", "notifications", "settings"], true]);
    expect(menu().map(({ id }: any) => id)).toEqual(["session", "chat", "dock", "project", "folder"]);
    // over the window: the column stays shut
    expect([store.getState().ui, sent]).toEqual([{ fleet_open: true }, []]);
  });
});

describe("the header", () => {
  beforeEach(() => void show(Sidebar));

  test("has the bell, the way to shut the column, Atlas and the search", () => {
    change((v) => (v.attention.inbox_pending = 120));
    expect(["4", "99+"].filter((n) => named("Badge", n).length === 0)).toEqual([]);
    for (const id of ["bell", "hide-bridge", "atlas", "search-open"]) press(id);
    expect([ran, panel.searchModal.is_open(), panel.search.focused]).toEqual([["notifications", "toggle_left", "toggle_agent"], true, true]);
    expect(last(button("atlas"), "selected")).toBe(false);
    change((v) => ((v.desk.home_open = true), (v.sessions.agent_name = "Skipper")));
    expect([last(button("atlas"), "selected"), last(button("atlas"), "label")]).toEqual([true, "Skipper"]);
    click("Skipper: 120 for you");
    expect(ran.at(-1)).toBe("atlas_tab_inbox");
    // Atlas is a pi: without one there is no way to it here
    change((v) => (v.settings.harnesses = [{ id: "pi", installed: false }]));
    expect(button("atlas")).toBeUndefined();
    change((v) => (v.desk.left_open = false));
    expect(rows()).not.toContain("Skipper, 120 for you");
  });

  test("has Skipper in full colour beside the name, not an icon in one ink", () => {
    const row = named("Row").find((one) => one.calls.some((call) => call.args[0]?.drawn?.component === "BrandMark"))!;
    expect(row.calls.filter((call) => call.name === "child").slice(0, 2).map((call) => [call.args[0].drawn.component, call.args[0].drawn.args[0]])).toEqual([["BrandMark", undefined], ["Text", "Deckhand"]]);
    expect(named("Icon", "deckhand")).toEqual([]);
  });

  test("New… offers a session, a chat, a Dry Dock, a project and a folder", async () => {
    pick("new", "session");
    pick("new", "dock");
    expect(store.getState().ui).toMatchObject({ new_menu_open: true, dry_dock_open: true });
    change((v) => (v.settings.harnesses = [{ id: "pi", installed: true }]));
    pick("new", "chat");
    expect(lastSent()).toMatchObject({ project_id: 4 });
    pick("new", "folder");
    panel.prompt.field.set_value(" /me/other ");
    submit();
    await settled();
    expect([lastSent(), dialog()]).toEqual([{ type: "open_workspace", path: "/me/other" }, undefined]);
  });

  test("a folder is chosen in the Mac's own chooser, and is used at once", async () => {
    for (const [entry, request] of [["folder", { type: "open_workspace", path: "/me/a b" }], ["project", { type: "add_project", cwd: "/me/a b" }]] as const) {
      rig.sent = [];
      rig.chosen = null; // closed without one
      pick("new", entry);
      press("prompt-browse");
      await settled();
      expect([sent, panel.prompt.modal.is_open()]).toEqual([[], true]);
      rig.chosen = "/me/a b";
      press("prompt-browse");
      await settled();
      expect([sent, panel.prompt.modal.is_open()]).toEqual([[request], false]);
    }
    // it could not open: said, and the path can still be typed
    rig.chosen = new Error("a folder is being chosen already");
    pick("new", "folder");
    press("prompt-browse");
    await settled();
    expect([toasts, panel.prompt.modal.is_open()]).toEqual([["a folder is being chosen already"], true]);
  });

  test("a chat starts with any agent that is installed", () => {
    change((v) => (v.settings.harnesses = [{ id: "pi", installed: true }, { id: "codex", installed: true }, { id: "agy", installed: true }, { id: "copilot", installed: false }]));
    for (const id of ["chat-pi", "chat-codex", "chat-agy"]) pick("new", id);
    expect(sent).toEqual([{ type: "new_chat", project_id: 4 }, { type: "new_claude_session", project_id: 4, harness: "codex" }, { type: "new_claude_session", project_id: 4, harness: "agy" }]);
    press("new");
    expect(menu().map(({ id }: any) => id)).not.toContain("chat-copilot");
    change((v) => v.workspaces.items.splice(3, 1)); // with no Chats folder there is none to start
    press("new");
    expect(menu().filter(({ id }: any) => id.startsWith("chat-"))).toEqual([]);
  });

  test("the filter of the sessions is the core's: each is asked for, and what it says is what is listed", () => {
    const FILTERS: [string, string, any, (v: any) => void, string[]][] = [
      ["running", "Running", { type: "set_filter", running: true }, (v) => (v.sessions.only_running = true), ["Session 1"]],
      ["waiting", "Waiting", { type: "set_filter", waiting: true }, (v) => Object.assign(v.sessions, { only_running: false, only_waiting: true }), ["Fix login"]],
      ["pinned", "Pinned", { type: "set_filter", pinned: true }, (v) => (Object.assign(v.sessions, { only_waiting: false, only_pinned: true }), (v.sessions.open[0].pinned = true)), ["Session 1"]],
      ["attention", "Needs you", { type: "set_sidebar_view", view: "attention" }, (v) => Object.assign(v.sessions, { only_pinned: false, view: "attention" }), ["Fix login", "Session 1"]],
    ];
    const label = () => last(button("filter-sessions"), "label") ?? "";
    const own = () => titles().filter((title) => title !== "Payments"); // that one is in a Dry Dock
    expect(label()).toBe("");
    for (const [id, name, request, said, expected] of FILTERS) {
      const before = label();
      pick("filter-sessions", id);
      expect([lastSent(), label()]).toEqual([request, before]); // not before the core says so
      change(said);
      expect([label(), own()]).toEqual([name, expected]);
      press("filter-sessions");
      expect(menu().filter(({ section, detail }: any) => section === "Show sessions" && detail).map(({ id }: any) => id)).toEqual([id]);
    }
    choose("all");
    expect(sent.slice(-2)).toEqual([{ type: "set_filter", running: false, waiting: false, pinned: false }, { type: "set_sidebar_view", view: "projects" }]);
    change((v) => (v.sessions.only_running = true));
    expect(label()).toBe("Needs you +1");
  });

  test("the order is asked for of the list on screen, and is the core's ranks", () => {
    pick("filter-sessions", "sort-name");
    expect(lastSent()).toEqual({ type: "set_sort", section: "sessions", by: "name" });
    change((v) => {
      v.sessions.sort = "name";
      v.sessions.open[0].sort_order.name = 9;
    });
    expect(titles().slice(0, 2)).toEqual(["Fix login", "Session 1"]);
    setUi({ sidebar_tab: "projects" });
    pick("filter-projects", "sort-created");
    expect(lastSent()).toEqual({ type: "set_sort", section: "projects", by: "created" });
    change((v) => (v.workspaces.sort = "created"));
    expect(projects()).toEqual(["Checkout", "website", "deckhand"]);
  });

  test("a hidden one is left out until it is asked for, or waits for the user", () => {
    change((v) => (v.sessions.open[0].hidden = true));
    expect(titles()).not.toContain("Session 1");
    pick("filter-sessions", "hidden");
    expect(lastSent()).toEqual({ type: "set_filter", show_hidden: true });
    change((v) => (v.sessions.show_hidden = true));
    expect(titles()).toContain("Session 1");
    change((v) => ((v.sessions.show_hidden = false), (v.sessions.open[0].waiting = true)));
    expect(titles()).toContain("Session 1");
  });

  test("the filter has the keyboard when the core points at it, each time and also as the column opens", async () => {
    const asked = async () => {
      await settled();
      const { focused } = panel.search;
      panel.search.focused = false;
      return [focused, sent.splice(0)];
    };
    const point = (focus_widget: string) => change((v) => (v.navigation = { focus_widget }));
    expect(await asked()).toEqual([false, []]);
    for (const _ of [1, 2]) {
      point("sidebar_filter");
      expect(await asked()).toEqual([true, [{ type: "set_focus", widget: "" }]]);
      point("");
      expect(await asked()).toEqual([false, []]);
    }
    point("palette");
    expect(await asked()).toEqual([false, []]);
    point("sidebar_filter");
    await asked();
    show(Sidebar);
    expect(await asked()).toEqual([true, [{ type: "set_focus", widget: "" }]]);
  });

  test("an echo of an earlier key does not undo a later one, and a filter from elsewhere is shown", () => {
    panel.search.set_value("a");
    panel.search.set_value("ab");
    change((v) => (v.sessions.filter = "a"));
    expect(panel.search.value()).toBe("ab");
    change((v) => (v.sessions.filter = "ab"));
    const before = sent.length;
    change((v) => (v.sessions.filter = "from the CLI"));
    expect([panel.search.value(), sent.length]).toEqual(["from the CLI", before]);
  });
});

describe("the sidebar's sessions", () => {
  beforeEach(() => void show(Sidebar));
  /** The row of a session, and all that is in it. */
  const row = (title: string) => {
    const found = named("Row").find((one) => last(one, "label")?.startsWith(`${title}, `))!;
    return all({ drawn: found });
  };

  test("are in sections; Atlas's own is not among them", () => {
    expect(headings()).toEqual(["Sessions, 2", "Dry Docks, 1"]);
    expect(titles()).toEqual(["Session 1", "Fix login", "Payments"]);
    const chosen = named("Row").filter((row) => last(row, "selected") === true).map((row) => last(row, "label"));
    expect(chosen).toEqual(["Session 1, pi, Running"]);
    change((v) => (v.sessions.open[1].pinned = true));
    expect(headings()).toEqual(["Sessions, 2", "Pinned, 1", "Active, 1", "Dry Docks, 1"]);
  });

  test("only one that waits, asks, runs or failed has a pill, and the first two the !", () => {
    const STATES: [any, any[], boolean, string?][] = [
      [{ waiting: true, error: true }, [["warning", "Waiting"]], true],
      [{ question: true }, [["info", "Question"]], true],
      [{ working: true }, [["success", "Running"]], false],
      [{ error: true }, [["danger", "Error"]], false],
      [{}, [], false],
      [{ done: true }, [], false],
      [{ unseen: true, done: true }, [], false, "Finished · deckhand"],
      [{ quick: "exited" }, [], false, "Exited · deckhand"],
    ];
    for (const [more, expected, asks, about = "deckhand"] of STATES) {
      change((v) => (v.sessions.open = [session(1, more)]));
      const drawn = row("Session 1");
      expect(drawn.filter((one) => one.component === "StatusPill").map((one) => one.args)).toEqual(expected);
      expect(drawn.some((one) => one.component === "Icon" && one.args[0] === "circle-alert" && last(one, "ink") === "warning")).toBe(asks);
      expect(drawn.filter((one) => one.component === "Text").map((one) => one.args[0])).toEqual(["Session 1", about]);
    }
  });

  test("each harness has an icon and an ink of its own", () => {
    const icons = ["pi", "claude", "codex", "agy", "copilot"].map((harness) => {
      change((v) => (v.sessions.open = [session(1, { harness })]));
      const icon = row("Session 1").find((one) => one.component === "Icon")!;
      return [icon.args[0], last(icon, "ink")];
    });
    expect(icons.map(([icon]) => icon)).toEqual(["pi", "claude", "codex", "antigravity", "copilot"]);
    expect(new Set(icons.map(([, ink]) => ink)).size).toBe(5);
    expect(icons.filter(([, ink]) => ["warning", "danger", "muted", undefined].includes(ink))).toEqual([]);
  });

  test("a click on one shows it, and starts it again if its agent has exited", () => {
    click(/^Fix login/);
    pick("more-session-1", "focus");
    expect(sent).toEqual([REOPEN(2), REOPEN(1)]);
  });

  test("a right click anywhere on one opens the menu of its ⋯", () => {
    pick("filter-sessions", "grouped");
    const boxes = named("div").flatMap((box) => box.calls.filter((call) => call.name === "on_mouse_down").map(({ args: [button, press] }) => ({ button, press, more: all({ drawn: box }).find((one) => String(one.args[0]).startsWith("more-"))! })));
    expect(boxes.map(({ button, more }) => [button, more.args[0]])).toEqual([["right", "more-group-project-1"], ["right", "more-session-1"], ["right", "more-group-project-2"], ["right", "more-session-2"], ["right", "more-session-3"]]);
    for (const { press: rightClick, more } of boxes) {
      const [byKey, byMouse] = [() => press(more.args[0]), () => rightClick({ position: { x: 1, y: 1 } }, cx)].map((open) => (open(), menu().map((one: any) => [one.id, one.label])));
      expect(byKey.length).toBeGreaterThan(3);
      expect(byMouse).toEqual(byKey);
    }
  });

  test("by project, each heading with the project's own actions", () => {
    pick("filter-sessions", "grouped");
    expect(headings()).toEqual(["Sessions, 2", "deckhand, 1", "website, 1", "Dry Docks, 1"]);
    pick("more-group-project-2", "pin");
    expect(lastSent()).toEqual({ type: "set_pinned", project_id: 2, pinned: true });
  });

  test("a folded group keeps what waits for the user, and so does a folded section", () => {
    change((v) => (v.sessions.open[0].pinned = true));
    click("Active, 1");
    click("Pinned, 1");
    click("Dry Docks, 1");
    expect(titles()).toEqual(["Fix login"]);
    click("Sessions, 2");
    expect([titles(), headings()]).toEqual([["Fix login"], ["Sessions, 2", "Dry Docks, 1"]]);
  });

  test("the menu says why it is as it is, and has what can be done; the list does not move for it", () => {
    const before = rows();
    press("more-session-3");
    expect(rows()).toEqual(before);
    expect(menu()[0]).toEqual({ id: "why", label: "It has something new", section: "Payments", disabled: true });
    expect(menu().map(({ id }: any) => id)).toEqual(["why", "info", "pin", "down", "read", "restart", "close", "focus", "reveal", "path", "hide"]);
    const does = (id: string, session = 3) => (pick(`more-session-${session}`, id), lastSent());
    expect(does("pin")).toEqual({ type: "set_pinned", pi_session_id: "pi-3", pinned: false });
    expect(does("down")).toEqual({ type: "set_pinned", pi_session_id: "pi-3", pinned: true, index: 1 });
    expect(does("reveal")).toEqual({ type: "reveal", project_id: 3, pi_session_id: "pi-3" });
    expect(does("path")).toEqual({ type: "copy_path", project_id: 3, pi_session_id: "pi-3" });
    expect(does("hide")).toEqual({ type: "set_hidden", pi_session_id: "pi-3", hidden: true });
    expect(does("read")).toEqual({ type: "set_unread", pi_session_id: "pi-3", unread: false });
    expect(does("unread", 1)).toEqual({ type: "set_unread", tab_id: 10, unread: true });
    expect(does("restart")).toEqual({ type: "restart_session", session: 3 });
    expect(does("close")).toEqual({ type: "close_session", session: 3 });
    // a message to its agent, once there is one that takes it
    change((v) => (v.tabs = { items: [{ id: 30, session: 3, kind: "pi", harness: "pi", status: "running" }, { id: 20, session: 2, kind: "claude", harness: "claude", status: "exited" }] }));
    does("message");
    expect(store.getState().ui).toMatchObject({ message_open: true, message_to: { session: 3 } });
    press("more-session-2");
    expect(menu().find(({ id }: any) => id === "message")).toMatchObject({ disabled: true, detail: "Its agent is not running" });
    panel.menu.shown = false;
    pick("more-session-1", "handoff"); // of the one on screen
    expect(store.getState().ui.handoff_open).toBe(true);
  });

  test("one is renamed in a dialog, which stays when the core refuses the name", async () => {
    pick("more-session-2", "rename");
    expect([dialog().args[1], panel.prompt.field.value(), panel.prompt.field.focused]).toEqual(["Rename session", "Fix login", true]);
    const dirty = () => panel.prompt.modal.dirty;
    expect(dirty()).toBe(false);
    panel.prompt.field.set_value("  ");
    expect([last(dialog(), "submit_disabled"), dirty()]).toEqual([true, true]); // so that it is asked about before it is lost
    panel.prompt.field.set_value("Fix login");
    expect(dirty()).toBe(false);
    panel.prompt.field.set_value("  Fix the login ");
    answers.claude_rename = { ok: false, error: "it is busy" };
    submit();
    submit(); // twice is once
    await settled();
    expect(sent).toEqual([{ type: "claude_rename", claude_session_id: "pi-2", title: "Fix the login" }]);
    expect([toasts, dialog() !== undefined, last(dialog(), "submitting")]).toEqual([["it is busy"], true, false]);
    rig.answers = {};
    submit();
    await settled();
    expect(dialog()).toBeUndefined();
  });

  test("the info of one is shown, and from there copied or sent to Atlas", async () => {
    const of = { type: "session_info", project_id: 1, pi_session_id: "pi-1" };
    answers.session_info = { ok: true, data: { text: "…", title: "Session 1", cwd: "/me/deckhand", created: "2026-11-01T12:00:03Z", model: "" } };
    press("info-session-1");
    expect([dialog().args[1], texts().includes("Loading…"), last(dialog(), "submit_disabled")]).toEqual(["Session info", true, true]);
    await settled();
    expect(named("KeyValueRow").map((one) => one.args)).toEqual([["Title", "Session 1"], ["Folder", "/me/deckhand"], ["Created", "2026-11-01 12:00 UTC"]]);
    submit();
    await settled();
    expect([sent, toasts, dialog()]).toEqual([[of, { ...of, to: "clipboard" }], ["Copied"], undefined]);
    pick("more-session-1", "info"); // the same, from the menu
    await settled();
    press("info-send");
    await settled();
    expect([lastSent(), dialog()]).toEqual([{ ...of, to: "agent" }, undefined]);
  });

  test("info that cannot be read says why, and a late answer is not shown for another session", async () => {
    answers.session_info = { ok: false, error: "its file is gone" };
    press("info-session-1");
    await settled();
    expect(texts()).toContain("its file is gone");
    expect([last(dialog(), "submit_disabled"), button("info-send")]).toEqual([true, undefined]);
    let late: (answer: any) => void = () => {};
    answers.session_info = new Promise((answer) => (late = answer));
    press("info-session-1");
    answers.session_info = { ok: true, data: { title: "Second" } };
    press("info-session-2");
    await Promise.resolve();
    late({ ok: true, data: { title: "First" } });
    await settled();
    expect(named("KeyValueRow").map((one) => one.args[1])).toEqual(["Second"]);
  });

  test("info that was copied for one session does not close that of the next, nor is it sent twice", async () => {
    answers.session_info = { ok: true, data: { title: "First" } };
    press("info-session-1");
    await settled();
    let late: (answer: any) => void = () => {};
    answers.session_info = new Promise((answer) => (late = answer));
    submit();
    submit(); // twice is once
    press("info-send");
    expect(last(dialog(), "submitting")).toBe(true);
    expect(sent.filter(({ to }) => to)).toEqual([{ type: "session_info", project_id: 1, pi_session_id: "pi-1", to: "clipboard" }]);
    answers.session_info = { ok: true, data: { title: "Second" } };
    for (const again of ["info-session-1", "info-session-2"]) press(again); // the same one again is another dialog too
    late({ ok: true });
    await settled();
    expect([dialog()?.args[1], last(dialog(), "submitting"), named("KeyValueRow").map((one) => one.args[1])]).toEqual(["Session info", false, ["Second"]]);
    // one the core refuses stays, and can be sent again
    answers.session_info = { ok: false, error: "it is busy" };
    submit();
    await settled();
    expect([last(dialog(), "submitting"), toasts.at(-1)]).toEqual([false, "it is busy"]);
  });

  test("a branch is what the files on screen say, not what was asked for earlier", async () => {
    answers.list_worktrees = { ok: true, data: { loading: false, worktrees: [{ path: "/me/deckhand", branch: "main" }, { path: "/me/website", branch: "next" }] } };
    change((v) => ((v.sessions.open[0].cwd = "/me/deckhand"), (v.sessions.open[1].cwd = "/me/website")));
    panel.look(cx, views.workspaces.items[0]);
    await settled();
    expect(texts()).toEqual(expect.arrayContaining(["deckhand · main", "website · next"]));
    change((v) => (v.files.worktrees[0].branch = "feat/switched"));
    expect(texts()).toEqual(expect.arrayContaining(["deckhand · feat/switched", "website · next"]));
    expect(texts()).not.toContain("deckhand · main");
  });

  test("what the core refuses is said; what it asks about is not, for the window asks", async () => {
    answers.close_session = { ok: false, error: "it is busy" };
    pick("more-session-1", "close");
    await settled();
    expect(toasts).toEqual(["it is busy"]);
    answers.close_session = { ok: false, error: "confirm", needs_confirmation: { summary: "Close?" } };
    pick("more-session-1", "close");
    await settled();
    expect(toasts).toHaveLength(1);
  });

  test("with none, there is a way to start one, or to what is hidden, or out of the filters", () => {
    const empty = () => named("EmptyState").map((one) => one.args[0]);
    expect(empty()).toEqual([]);
    change((v) => v.sessions.open.splice(2, 1)); // the one in a Dry Dock
    change((v) => ((v.sessions.only_waiting = true), (v.sessions.open[1].waiting = false), (v.sessions.open[1].quick = "idle")));
    expect(empty()).toEqual(["No matching sessions"]);
    press("empty-clear");
    expect(lastSent()).toEqual({ type: "set_filter", running: false, waiting: false, pinned: false });
    change((v) => ((v.sessions.only_waiting = false), (v.sessions.open = [session(1, { hidden: true })])));
    expect(empty()).toEqual(["Every session is hidden"]);
    press("empty-hidden");
    expect(lastSent()).toEqual({ type: "set_filter", show_hidden: true });
    change((v) => (v.sessions.open = []));
    expect(empty()).toEqual(["No open sessions"]);
    press("empty-new");
    expect(store.getState().ui.new_menu_open).toBe(true);
  });

  test("a change of something else does not draw it again", () => {
    const changes = () => watching.reduce((n, one) => n + one.changes, 0);
    const before = changes();
    change((v) => Object.assign(v, { usage: { today: 1 }, tabs: { items: [] }, services: { items: [{ id: "web", status: "stopped" }] } }));
    change((v) => ((v.desk.right_width = 400), (v.desk.left_width = 300), (v.sessions.count = 3), (v.workspaces.dock_recipes = [])));
    setUi({ palette_open: true });
    expect(changes()).toBe(before);
    change((v) => (v.sessions.open[0].title = "Renamed"));
    expect(changes()).toBe(before + 1);
  });
});

describe("the search", () => {
  beforeEach(() => {
    show(Sidebar);
    press("search-open");
  });
  /** What it finds, without the headings. */
  const found = () => all({ drawn: named("ScrollArea", "search-results")[0] }).filter((one) => one.component === "Row" && last(one, "on_click")).map((row) => last(row, "label").split(", ")[0]);
  const search = (text: string) => panel.search.set_value(text);
  const scope = (index: number) => last(named("SegmentedControl", "search-scope")[0], "on_select")(index, cx);

  test("has open sessions, projects, saved sessions and saved chats in one list, or one of them", () => {
    search("o");
    expect(lastSent()).toEqual({ type: "set_filter", text: "o" });
    const [open, projects, saved, chats] = [["Fix login", "Session 1", "Payments"], ["Checkout"], ["Old work", "Older login work", "Lost"], ["A question"]];
    expect(found().sort()).toEqual([...open, ...projects, ...saved, ...chats].sort());
    for (const [index, kind] of [[1, open], [2, projects], [3, saved], [4, chats]] as const) {
      scope(index);
      expect(found().sort()).toEqual([...kind].sort());
    }
  });

  test("finds by title, project and harness", () => {
    for (const [text, names] of [["login", ["Fix login", "Older login work"]], ["CLAUDE website", ["Fix login", "Older login work"]], ["old work", ["Old work", "Older login work"]], ["secret", []]] as const) {
      search(text);
      expect([text, found()]).toEqual([text, [...names]]);
    }
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Nothing matches “secret”"]);
    press("search-empty-clear");
    expect([panel.search.value(), named("EmptyState")]).toEqual(["", []]);
  });

  test("keeps to its filters: nothing saved runs, and no project does", () => {
    press("search-filter-running");
    expect(found()).toEqual(["Session 1"]);
  });

  test("a saved one is resumed by what its harness calls it, and one whose file is gone is not", () => {
    click(/^Older login work/);
    expect(sent.filter(({ type }) => type === "open_session")).toEqual([{ type: "open_session", project_id: 2, pi_session_id: "claude-uuid" }]);
    press("search-open");
    expect(last(named("Row").find((row) => /^Lost,/.test(last(row, "label")))!, "disabled")).toBe(true);
  });

  test("Enter takes the first that is found: an open session, a project, a saved one", () => {
    for (const [text, request] of [
      ["login", REOPEN(2)],
      ["me/website", { type: "select_project", project_id: 2 }],
      ["old work", { type: "open_session", project_id: 1, pi_session_id: "old" }],
    ] as const) {
      if (!panel.searchModal.is_open()) press("search-open");
      search(text);
      draw();
      panel.search.submit();
      expect([lastSent(), panel.searchModal.is_open()]).toEqual([request, false]);
    }
    draw();
    const before = sent.length;
    panel.search.submit(); // it is shut
    expect(sent.length).toBe(before);
  });
});

describe("other machines", () => {
  beforeEach(() => {
    machines();
    show(Sidebar);
  });

  /** The tree as it reads: machines, sections, groups and sessions, each by its name. */
  const tree = () => listed().map((label) => label.split(", ")[0]);

  test("are a tree: this Mac first, and in each machine its sessions, chats and Dry Docks", () => {
    expect(tree()).toEqual([
      "studio", "Sessions", "Session 1", "Fix login", "Fresh", "Dry Docks", "Payments",
      "box", "mini", "Chats", "Far away",
    ]);
    expect(headings().filter((label) => /^(studio|box|mini)/.test(label))).toEqual(["studio, This Mac, 4", "box, Offline, 0", "mini, Online, 1"]);
    expect(texts()).toEqual(expect.arrayContaining(["This Mac", "Offline", "The connection timed out", "Online"]));
    expect(button("machine-add")).toBeUndefined();
    // the sessions are the plain list they are without another machine: a row says its project, and has no heading for it
    expect(headings().some((label) => /^(deckhand|website), /.test(label))).toBe(false);
    expect(texts().filter((text) => /^(deckhand|website)\b/.test(text)).length).toBeGreaterThan(1);
  });

  test("without one, or while they are off, this Mac is no level of its own", () => {
    const top = ["Sessions", "Session 1", "Fix login", "Fresh", "Dry Docks", "Payments"];
    change((v) => (v.workspaces.machines_enabled = false));
    expect(tree()).toEqual(top);
    change((v) => Object.assign(v.workspaces, { machines_enabled: true, machines: [] }));
    expect(tree()).toEqual(top);
  });

  test("a fold is of one machine's section, and is kept as machines come and go", () => {
    change((v) => v.sessions.open.push(session(6, { project: 4, title: "A chat here" })));
    click("Chats, 1"); // this Mac's
    expect([tree().includes("A chat here"), tree().includes("Far away")]).toEqual([false, true]);
    change((v) => (v.workspaces.machines_enabled = false));
    expect(tree()).not.toContain("A chat here");
  });

  test("fold, but for what waits there, of each kind", () => {
    change((v) => v.sessions.open.push(session(6, { project: 0, machine: 8, title: "Also far" })));
    click(/^mini, /);
    expect(tree().slice(-1)).toEqual(["mini"]);
    change((v) => (v.sessions.open.find((s: any) => s.id === 4).waiting = true));
    expect(tree().slice(-2)).toEqual(["mini", "Far away"]);
  });

  test("a section's filter is its own, the core's is of every machine, and a machine it leaves nothing of is not there", () => {
    change((v) => v.sessions.open.push(session(6, { project: 4, title: "A chat here" })));
    pick("filter-m8-chats", "waiting");
    expect([tree().includes("Far away"), tree().includes("A chat here"), texts().includes("No chats fit this filter")]).toEqual([false, true, true]);
    pick("filter-m8-chats", "all");
    change((v) => (v.sessions.only_running = true));
    expect(tree()).toEqual(["studio", "Sessions", "Session 1", "Chats", "A chat here", "Dry Docks", "Payments", "mini", "Chats", "Far away"]);
  });

  test("a filter that is on has its button in sight, or one that clears it, whatever is folded or left out", () => {
    const seen = { buttons: 0, line: 0, empty: 0 };
    const clearing = () => ["filters-clear", "empty-clear"].filter(button);
    const set = (key: string) => !!button(`filter-${key}`) && last(button(`filter-${key}`), "label") !== undefined;
    for (const here of [[1, 6], [1], [6], []]) for (const core of [{}, { only_waiting: true }, { only_running: true }, { view: "attention" }]) for (const own of ["", "waiting", "running"]) for (const folds of [[], [0], [8], [0, 8]]) {
      change((v) => {
        v.sessions.open = [session(1), session(6, { project: 4, title: "A chat here", waiting: true })].filter(({ id }) => here.includes(id)).concat(session(4, { project: 0, machine: 8, title: "Far away" }));
        Object.assign(v.sessions, { only_waiting: false, only_running: false, view: "projects" }, core);
      });
      show(Sidebar);
      if (own) panel.filters = { "m8-chats": { ...model.NO_FILTER, sort: "name", [own]: true } };
      for (const no of folds) panel.folded.add(`machine-${no}`);
      const which = JSON.stringify([here, core, own, folds]);
      const on = Object.keys(core).length > 0;
      const buttons = [on && set("sessions"), !!own && set("m8-chats")];
      expect([which, on && !buttons[0] && clearing().length === 0, !!own && !buttons[1] && clearing().length === 0]).toEqual([which, false, false]);
      expect([which, clearing().length < 2]).toEqual([which, true]);
      if (buttons.some(Boolean)) seen.buttons++;
      const [clear] = clearing();
      if (!clear) continue;
      seen[clear === "filters-clear" ? "line" : "empty"]++;
      rig.sent = [];
      press(clear);
      // it takes away what has no button of its own, and only that
      expect([which, sent.some(({ type, waiting }) => type === "set_filter" && waiting === false)]).toEqual([which, on && !buttons[0]]);
      expect([which, model.isNarrowed(panel.filters["m8-chats"] ?? {})]).toEqual([which, !!own && buttons[1]]);
    }
    expect(Object.values(seen).every((n) => n > 0)).toBe(true);
  }, 60_000);

  test("what was waiting on a machine that is off is no wait: it folds away, stays hidden, and fits no such filter", () => {
    const off = (status: string) => change((v) => (v.workspaces.machines[1].status = status));
    change((v) => {
      Object.assign(v.sessions.open.find((s: any) => s.id === 4), { waiting: true, attention_rank: 1 });
      v.sessions.open.push(session(6, { project: 0, machine: 8, title: "Put away", waiting: true, hidden: true, attention_rank: 1 }));
    });
    const far = () => tree().filter((name) => ["Far away", "Put away"].includes(name));
    for (const [status, waits] of [["online", ["Far away", "Put away"]], ["offline", []]] as const) {
      off(status);
      show(Sidebar);
      expect(far()).toEqual(waits.length > 0 ? [...waits] : ["Far away"]);
      for (const id of ["waiting", "attention"]) {
        pick("filter-m8-chats", id);
        expect([status, id, far()]).toEqual([status, id, [...waits]]);
        pick("filter-m8-chats", "all");
      }
      click(/^Chats, /);
      expect([status, far()]).toEqual([status, [...waits]]);
      click(/^mini, /);
      expect([status, far()]).toEqual([status, [...waits]]);
    }
  });

  test("two machines can have a session of the same number", () => {
    change((v) => v.sessions.open.push(session(1, { project: 0, machine: 8, title: "Also one" })));
    const ids = named("IconButton").map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
  });

  test("one with nothing open says so in a line, with the way to a first folder", async () => {
    expect(button("folder-machine-8")).toBeUndefined();
    change((v) => (v.sessions.open = v.sessions.open.filter((s: any) => s.id !== 4)));
    change((v) => v.settings.machines.items.push({ no: 8, why: "Its jobs stop when you log out" })); // which is no reason for that
    expect(texts()).toEqual(expect.arrayContaining(["Its jobs stop when you log out", "Nothing open"]));
    press("folder-machine-8");
    panel.prompt.field.set_value("~/work");
    submit();
    await settled();
    expect(lastSent()).toEqual({ type: "add_project", cwd: "~/work", machine: 8 });
    // refused there: this Mac's core has a toast for it (`route_toast`), so there is none of the panel's
    press("folder-machine-8");
    answers.add_project = { ok: false, error: "no such folder" };
    panel.prompt.field.set_value("/gone");
    submit();
    await settled();
    expect([toasts, texts().includes("no such folder")]).toEqual([[], true]);
    panel.prompt.modal.close();
    expect(button("prompt-browse")).toBeUndefined(); // the chooser is this Mac's
    change((v) => v.workspaces.items.push({ id: 20, name: "far", cwd: "/far", machine: 8 }));
    expect([texts().includes("Nothing open"), button("folder-machine-8")]).toEqual([true, undefined]);
  });

  test("one that is off is connected from its line; the machines have a window", () => {
    press("act-machine-7");
    expect(lastSent()).toEqual({ type: "machine_connect", no: 7 });
    expect(button("act-machine-8")).toBeUndefined();
    change((v) => (v.workspaces.allowed = { machine_connect: false }));
    expect(last(button("act-machine-7"), "disabled")).toBe(true);
    click("Machines, 2");
    expect(store.getState().ui.machines_open).toBe(true);
  });

  test("the core's words for what a machine needs are each a command", () => {
    const of = (action: string) => model.machineCommand({ no: 1, action });
    expect(of("Cancel")).toEqual({ type: "machine_install", no: 1, cancel: true });
    expect(["Install…", "Update", "Retry", "Log in…", "Keep running…", "Connect", "Take back", "Try again"].map((action) => of(action).type)).toEqual([
      "machine_install", "machine_install", "machine_install", "machine_login", "machine_linger", "machine_connect", "machine_connect", "machine_connect",
    ]);
    expect(of("")).toBeNull();
    // and there are no others (`machine_action_label`)
    const source = readFileSync(`${ROOT}../../src/core/settings_files.odin`, "utf8");
    const said = [...source.slice(source.indexOf("machine_action_label ::")).split("\n}\n")[0].matchAll(/return "([^"]+)"/g)].map(([, action]) => action);
    expect(said.length).toBeGreaterThan(8);
    expect(said.filter((action) => !of(action))).toEqual([]);
  });

  test("a page of it, its name, and to let it go", async () => {
    const answer = async (text: string) => {
      panel.prompt.field.set_value(text);
      submit();
      await settled();
    };
    pick("more-machine-8", "page");
    const before = sent.length;
    await answer("99999");
    expect([sent.length, last(named("Input", panel.prompt.field)[0], "invalid"), dialog() !== undefined]).toEqual([before, true, true]);
    await answer("3000/docs");
    expect([lastSent(), dialog()]).toEqual([{ type: "machine_open_page", no: 8, port: 3000, path: "/docs" }, undefined]);
    pick("more-machine-8", "rename");
    await answer("maxi");
    expect(lastSent()).toEqual({ type: "machine_rename", no: 8, name: "maxi" });
    pick("more-machine-8", "remove");
    expect(lastSent()).toEqual({ type: "machine_remove", no: 8 });
    expect(button("more-machine-0")).toBeUndefined(); // there is nothing to do with this Mac
    press("more-machine-7");
    expect(menu().filter(({ disabled }: any) => disabled).map(({ id }: any) => id)).toEqual(["page"]); // it is off
  });
});

describe("the sidebar's projects", () => {
  beforeEach(() => {
    setUi({ sidebar_tab: "projects" });
    show(Sidebar);
  });

  test("have a way back to the sessions, which leaves a page beside them open", () => {
    expect(projects()).toEqual(PROJECTS);
    change((v) => (v.desk.left_tab = "all_jobs"));
    press("back");
    expect([store.getState().ui.sidebar_tab, projects(), sent]).toEqual([undefined, [], []]);
  });

  test("a tab of the core's that is about a project shows them, each time", () => {
    setUi({ sidebar_tab: null });
    for (const tab of ["project_settings", "docks"]) {
      expect(projects()).toEqual([]);
      change((v) => (v.desk.left_tab = tab));
      expect(projects()).toEqual(PROJECTS);
      press("back");
      expect(sent.splice(0)).toEqual([{ type: "set_left_tab", tab: "sessions", keep_layout: true }]);
      change((v) => (v.desk.left_tab = "sessions"));
    }
  });

  test("a click selects one, which is marked, and asks for its checkouts until git is done", async () => {
    let asked = 0;
    Object.defineProperty(answers, "list_worktrees", { get: () => ({ ok: true, data: { loading: ++asked < 3, worktrees: [{ path: "/me/website", branch: "next", dirty: 1 }] } }) });
    click("website");
    await settled();
    expect(sent.map(({ type }) => type)).toEqual(["select_project", ...Array(3).fill("list_worktrees")]);
    expect(sent[0]).toEqual({ type: "select_project", project_id: 2 });
    change((v) => (v.workspaces.selected = 2));
    const chosen = named("Row").filter((row) => last(row, "selected") === true).map((row) => last(row, "label"));
    expect(chosen).toEqual(["website"]);
    expect(texts()).toContain("next · 1 changed");
  });

  test("each has its branch and what is not pushed; its checkouts and sessions are under it", async () => {
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    press("expand-project-1");
    expect(rows()).toContain("Browse feat/x");
    expect(rows()).toContain("Session 1, pi, Running");
    click("Browse feat/x");
    expect(lastSent()).toEqual({ type: "files_set_root", path: "/me/wt/x", base: "/me/deckhand" });
    expect(store.getState().ui).toMatchObject({ ide_open: true, ide_tab: "explorer", ide_root: "/me/wt/x" });
    press("clean-1-/me/wt/x");
    press("work-1-/me/wt/x");
    await settled();
    expect(sent).toContainEqual({ type: "worktree_cleanup", path: "/me/wt/x" });
    expect(sent).toContainEqual({ type: "worktree_session", project_id: 1, path: "/me/wt/x" });
  });

  test("one that is not on screen is browsed in its own folder", async () => {
    pick("more-project-2", "files");
    await settled();
    expect(sent.map(({ type }) => type)).not.toContain("files_set_root"); // its own folder is no other checkout
    expect(store.getState().ui).toMatchObject({ ide_open: true, ide_tab: "explorer", ide_root: "/me/website" });
  });

  test("two projects of one repository have the same checkouts, and buttons of their own", async () => {
    change((v) => v.files.worktrees.push({ path: "/me/website", branch: "site" }));
    press("expand-project-1");
    press("expand-project-2");
    const ids = draw().filter((one) => one.component === "IconButton").map((one) => one.args[0]);
    expect(ids.filter((id) => /^(clean|work)-.*x$/.test(id)).sort()).toEqual(["clean-1-/me/wt/x", "clean-2-/me/wt/x", "work-1-/me/wt/x", "work-2-/me/wt/x"]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    press("work-2-/me/wt/x");
    expect(lastSent()).toEqual({ type: "worktree_session", project_id: 2, path: "/me/wt/x" });
    await settled();
  });

  test("its menu: pin, rename, remove; and forgetting what is gone", async () => {
    pick("more-project-1", "pin");
    expect(lastSent()).toEqual({ type: "set_pinned", project_id: 1, pinned: true });
    press("new-project-2");
    await settled();
    expect([lastSent(), store.getState().ui.new_menu_open]).toEqual([{ type: "select_project", project_id: 2 }, true]);
    pick("more-project-2", "rename");
    panel.prompt.field.set_value(""); // back to the folder's name
    submit();
    await settled();
    expect(lastSent()).toEqual({ type: "rename_project", project_id: 2, name: "" });
    pick("more-project-2", "hide");
    expect(lastSent()).toEqual({ type: "set_hidden", project_id: 2, hidden: true });
    expect(button("forget-missing")).toBeUndefined();
    change((v) => ((v.workspaces.can_forget_missing = true), (v.workspaces.items[1].missing = true)));
    expect(pills()).toContainEqual(["danger", "Missing"]);
    press("forget-missing");
    expect(lastSent()).toEqual({ type: "projects_forget_missing" });
    pick("more-project-2", "forget");
    expect(lastSent()).toEqual({ type: "projects_forget_missing", cwds: ["/me/website"] });
    change((v) => (v.sessions.show_hidden = true));
    expect(projects()).toContain("secret");
  });

  test("adding one, by its path or a folder that was open; one that is refused stays to be put right", async () => {
    press("add-project");
    answers.add_project = { ok: false, error: "no such folder" };
    panel.prompt.field.set_value(" /me/new ");
    submit();
    await settled();
    expect([lastSent(), toasts, dialog().args[1]]).toEqual([{ type: "add_project", cwd: "/me/new" }, ["no such folder"], "Add project"]);
    rig.answers = {};
    panel.prompt.field.set_value("note");
    click("Choose notes");
    await settled();
    expect([lastSent(), dialog()]).toEqual([{ type: "add_project", cwd: "/me/notes" }, undefined]);
  });

  test("the folders the IDE had open are below them: open, add, reveal, forget", () => {
    click("Open notes in the IDE");
    for (const id of ["add", "reveal", "forget"]) pick("more-folder-r1", id);
    const path = "/me/notes";
    expect(sent).toEqual([{ type: "open_workspace", path }, { type: "add_project", cwd: path }, { type: "reveal_in_finder", path }, { type: "forget_workspace", path }]);
    click("Folders, 1");
    expect(rows()).not.toContain("Open notes in the IDE");
    change((v) => (v.workspaces.recent_folders = [{ id: "r2", label: "elsewhere" }])); // no path: not of this Mac
    expect(rows().filter((label) => label.startsWith("Folders"))).toEqual([]);
  });

  test("a dock's project says so, and opens the docks", () => {
    press("dock-project-3");
    expect(store.getState().ui.dry_dock_open).toBe(true);
    expect(button("dock-project-1")).toBeUndefined();
  });
});

describe("the pages at the bottom", () => {
  const nav = () => rows().slice(-NAV.length);
  beforeEach(() => {
    change((v) =>
      Object.assign(v, {
        jobs: { unread: 2, items: [{}, {}, {}] },
        atlas: { mods: { items: [{ id: "a" }, { id: "b" }, { id: "gone", archived: true, needs_you: true }] } },
        services: { items: [{ status: "running" }, { status: "running" }, { status: "stopped" }] },
      }),
    );
    show(Sidebar);
  });

  test("are named, each with its number", () => {
    expect(nav()).toEqual(["Dry Docks, 2", "Projects, 3", "Chats, 1", "Machines", "Open in IDE", "All jobs, 3", "Mods, 2", "Services, 2", "Usage", "Settings"]);
    expect(texts()).toEqual(expect.arrayContaining([...NAV, "⌘,"]));
  });

  test("a mod that needs the user and a service that failed are marked", () => {
    const marks = () => named("Row").filter((row) => /^(Mods|Services)/.test(last(row, "label") ?? "")).map((row) => all({ drawn: row }).filter((one) => one.component === "Icon" && one.args[0] === "circle-alert").map((one) => last(one, "ink")));
    expect(marks()).toEqual([[], []]);
    change((v) => ((v.atlas.mods.items[0].needs_you = true), (v.services.items[2].status = "failed")));
    expect(marks()).toEqual([["warning"], ["danger"]]);
    expect(nav()).toEqual(expect.arrayContaining(["Mods, 2, 1 needs you", "Services, 2, 1 failed"]));
  });

  test("go to their pages, and the page on screen is marked", () => {
    click("Dry Docks, 2");
    expect(store.getState().ui.dry_dock_open).toBe(true);
    for (const label of ["All jobs, 3", "Mods, 2", "Services, 2", "Usage", "Settings"]) click(label);
    expect(sent).toEqual(["all_jobs", "mods", "services"].map((tab) => ({ type: "set_left_tab", tab, keep_layout: true })));
    expect(ran).toEqual(["usage_page", "settings"]);
    expect([store.getState().ui.jobs_open, store.getState().ui.mods_open]).toEqual([false, false]);
    for (const label of ["All jobs, 3", "Mods, 2", "Services, 2"]) {
      setUi({ atlas_open: true });
      click(label);
      expect([label, store.getState().ui.atlas_open]).toEqual([label, false]); // it would stay over the page
    }
    click("All jobs, 3");
    expect(store.getState().ui.jobs_open).toBe(true);
    click("Mods, 2");
    expect([store.getState().ui.jobs_open, store.getState().ui.mods_open]).toEqual([false, true]);
    change((v) => (v.desk.left_tab = "mods"));
    expect(named("Row").filter((row) => last(row, "selected") === true && nav().includes(last(row, "label"))).map((row) => last(row, "label"))).toEqual(["Mods, 2"]);
    click("Open in IDE");
    expect(dialog().args[1]).toBe("Open folder in the IDE");
  });

  test("a project starts any agent of the machine it is on", () => {
    const agents = (project: any) => starts(project).map(([id, , , request]: any) => [id, request]);
    change((v) => (v.settings.harnesses = [{ id: "claude", installed: true }, { id: "codex", installed: false }, { id: "copilot", installed: true }]));
    expect(agents({ id: 1, machine: 0 })).toEqual([["claude", { type: "new_claude_session", project_id: 1 }], ["copilot", { type: "new_claude_session", project_id: 1, harness: "copilot" }]]);
    // another machine says what it has itself, and starts no Copilot; the folder is the one that was listed
    change((v) => (v.workspaces.machines = [{ no: 8, harnesses: { pi: true, claude: false, codex: true, agy: false } }]));
    expect(agents({ id: 6, machine: 8, launch_revision: "r" })).toEqual([["pi", { type: "new_chat", project_id: 6, launch_revision: "r" }], ["codex", { type: "new_claude_session", project_id: 6, launch_revision: "r", harness: "codex" }]]);
  });

  test("a new session in a project of another machine starts there, from its button, its menu and New…", async () => {
    const far = { id: 6, name: "far", cwd: "/far", machine: 8, launch_revision: "r" };
    change((v) => ((v.workspaces.items = [...v.workspaces.items, far]), (v.workspaces.selected = 6)));
    for (const start of [() => startIn(far), newSession]) {
      rig.sent = [];
      await start();
      await settled();
      expect([sent, store.getState().ui.new_menu_open]).toEqual([[{ type: "new_chat", project_id: 6, launch_revision: "r" }], undefined]);
    }
  });

  test("Projects and Chats open over the window, and the sessions stay listed", () => {
    const before = rows();
    click("Projects, 3");
    click("Chats, 1");
    // by the window's actions, which tell the core as well: it sends its order of the projects then
    expect([ran, sent, rows()]).toEqual([["show_projects", "show_chats"], [], before]);
  });
});

test("ago, in the one unit that says it", () => {
  expect([0, 30, 90, 7200, 200000].map((s) => model.ago(s && 1e6 - s, 1e6))).toEqual(["", "now", "1m", "2h", "2d"]);
});

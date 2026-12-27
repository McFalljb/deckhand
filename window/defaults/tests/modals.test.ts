// The dialogs over the work. (What draws them: modals.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readdirSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, last, made, ROOT, STATES } from "./load";
import { act, answers, button, cards, change, click, COMMANDS, createDeckhandStore, cx, draw, escape, flags, focus, FOCUS, groupOf, ICONS, messageTo, Modals, named, open, opened, panel, pick, press, pressable, ran, read, refusalOf, REFUSED, rev, rig, rows, sent, session, sessionRefusal, settled, setUi, show, spanOf, state, store, submit, takersOf, texts, timers, TITLES, toasts, top, until, watching, WIDTHS } from "./modals";
test("the panel is over the work, before the pages that cover it, and its scripts keep to the kit", () => {
  expect(JSON.parse(read("panels/modals/panel.json"))).toEqual({ slot: "overlays", order: 25, not_yet: true });
  const files = readdirSync(`${ROOT}panels/modals`).filter((file) => file.endsWith(".js"));
  expect(files.length).toBeGreaterThanOrEqual(6);
  for (const file of files) {
    const source = read(`panels/modals/${file}`);
    expect([file, lint(source, file)]).toEqual([file, []]);
    expect([file, source.includes("kit-lint-allow"), /\.close\(\)/.test(source)]).toEqual([file, false, false]);
    for (const [, type] of source.matchAll(/type: "([\w.]+)"/g)) expect([type, COMMANDS.has(type)]).toEqual([type, true]);
  }
  expect(COMMANDS.size).toBeGreaterThan(300);
});

test("no panel's handler is written to answer with a command's promise", () => {
  for (const name of ["sidebar", "dry_dock", "modals", "status_bar", "update_bar"]) {
    for (const file of readdirSync(`${ROOT}panels/${name}`).filter((file) => file.endsWith(".js"))) {
      expect([name, file, [...read(`panels/${name}/${file}`).matchAll(/=> (send|command|copied|startIn|lookAt|cx\.spawn)\(.*/g)].map(([line]) => line)]).toEqual([name, file, []]);
    }
  }
});

// ---- opening and closing ----

describe.each(TITLES)("%s", (name, title) => {
  test("closed, it is not drawn, and no change of the core's draws the panel", () => {
    show();
    const nothing = () => draw().map(({ component }) => component);
    const still = () => {
      const before = watching.map((one) => one.changes);
      change((v) => {
        v.sessions.open[0].title += "!";
        v.sessions.history.pop();
        v.sessions.chat_history.pop();
        v.workspaces.items[0].name += "!";
        v.notifications.unread++;
        v.notifications.items.pop();
        v.usage.items.pop();
        v.attention.needing_you++;
        v.files.worktrees.pop();
        v.settings.harnesses.pop();
      });
      setUi({ palette_open: !store.getState().ui.palette_open });
      expect([watching.map((one) => one.changes), nothing()]).toEqual([before, ["Stack"]]);
    };
    still();
    setUi({ [`${name}_open`]: true });
    escape();
    still(); // and after it was open
    expect(sent.filter(({ type }) => type !== "list_worktrees")).toEqual([]);
  });

  test("a field of ui opens it, and Escape takes the field back", () => {
    show();
    setUi({ [`${name}_open`]: true });
    expect([open(), named("FormSheet").length]).toEqual([[title], 0]);
    expect(top().args[0].args).toEqual(["modal"]);
    escape();
    expect([open(), flags(), sent.filter(({ type }) => type === "set_focus")]).toEqual([[], [], []]);
    setUi({ [`${name}_open`]: true });
    expect(open()).toEqual([title]);
    setUi({ [`${name}_open`]: null }); // by somebody else
    expect(open()).toEqual([]);
  });

  test("is made as the others are: from edge to edge, one bar at its top with the way out, and no footer", async () => {
    await opened(name);
    const modal = top();
    expect(modal.calls.map((call) => call.name)).toContain("frameless");
    expect(modal.calls.filter((call) => /^(submit_label|footer_action|description|height)$/.test(call.name))).toEqual([]);
    expect(Object.values(WIDTHS)).toContain(last(modal, "width"));
    const bars = named("Row").filter((one) => last(one, "inset") === "lg" && all({ drawn: one }).some(({ component, args }) => component === "IconButton" && args[1] === "close"));
    expect(bars.map((bar) => all({ drawn: bar }).filter(({ component }) => ["Icon", "Text", "IconButton"].includes(component)).map((one) => one.component === "Text" ? last(one, "size") : one.component)).map((parts) => [parts.slice(0, 2), parts.at(-1)])).toEqual([[["Icon", "lg"], "IconButton"]]);
    expect(named("HeaderBar").length).toBe(1); // it has the line under it
    press(`${name}-close`);
    expect([open(), flags()]).toEqual([[], []]);
  });

  test("the core's focus opens it, however it is written, and gets it back once", () => {
    show();
    for (const write of [() => focus(FOCUS[name]), () => change((v) => (v.navigation = { focus_widget: FOCUS[name] }))]) {
      write();
      expect(open()).toEqual([title]);
      rig.sent = [];
      escape();
      expect([open(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
      // asked for by a click before the core has told of it
      setUi({ [`${name}_open`]: true });
      expect(open()).toEqual([title]);
      change((v) => (v.navigation = {}));
      expect(open()).toEqual([title]);
      setUi({ [`${name}_open`]: null });
      expect(open()).toEqual([]);
    }
  });

  test("it is open from the start when it was asked for before, also before the core said anything", () => {
    show((v) => ([v.navigation.focus_widget, v.navigation.focus_target] = FOCUS[name].split(":")));
    expect(open()).toEqual([title]);
    rig.watching = [];
    store.setState(createDeckhandStore().getState(), true);
    setUi({ [`${name}_open`]: true });
    rig.panel = new Modals();
    panel.init(undefined, cx);
    expect(open()).toEqual([title]);
  });

  test("no two controls share an id, no two a state, and every icon is in the window", async () => {
    await opened(name);
    const drawn = draw();
    const ids = drawn.filter((one) => ["Button", "IconButton", "SegmentedControl", "ScrollArea", "ListDetailShell"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.filter((id, i) => ids.indexOf(id) !== i)).toEqual([]);
    const states = drawn.flatMap((one) => one.args).filter((given) => STATES.includes(given?.kind));
    expect(states.filter((one, i) => states.indexOf(one) !== i)).toEqual([]);
    const icons = drawn.flatMap((one) => (one.component === "Icon" ? [one.args[0]] : one.component === "IconButton" ? [one.args[1]] : one.calls.filter((call) => call.name === "icon").map(({ args }) => args[0])));
    expect(icons.length).toBeGreaterThan(0);
    expect(icons.filter((icon) => !ICONS.has(icon))).toEqual([]);
    expect(sent).toEqual([]); // drawing does nothing but draw
  });

  test("whatever is pressed answers with nothing, and asks the core only for what it knows", async () => {
    await opened(name);
    const again = () => opened(name);
    const count = draw().filter(pressable).length;
    expect(count).toBeGreaterThan(1);
    for (let i = 0; i < count; i++) {
      act(() => last(draw().filter(pressable)[i], "on_click")({}, cx));
      await settled();
      await again();
    }
    for (const { args, calls } of named("SegmentedControl")) for (let i = 0; i < args[1].length; i++) act(() => calls.find((call) => call.name === "on_select")!.args[0](i, cx));
    await again();
    if (last(top(), "on_submit") && last(top(), "submit_disabled") !== true) submit(); // Enter
    await settled();
  });
});

test("what is done from one is done after its focus is given back, and the session on screen stays until then", async () => {
  show();
  focus("fleet");
  click("Go to Fix login, Claude Code");
  await settled();
  expect(sent).toEqual([{ type: "set_focus", widget: "" }, { type: "focus_session", session: 2, reopen: true }]);
  expect(open()).toEqual([]);
});

// ---- the projects ----

describe("the projects", () => {
  const listed = () => named("ListDetailShell")[0].calls.filter(({ name }) => name === "row").map(({ args }) => args[0].drawn).filter(({ component }) => component === "Row").map((row) => last(row, "label")).filter((label) => label && label !== "Add project…");
  const heading = () => named("Text").find((one) => last(one, "size") === "lg")?.args[0];
  beforeEach(() => opened("projects"));

  test("are all listed, by a search and a scope", () => {
    expect(listed()).toEqual(["website", "deckhand", "far", "server"]);
    expect(texts()).toContain("main · 3 changed · ↑2 ↓1");
    expect(texts()).toContain("next"); // it was asked for as this opened
    pick("projects-scope", 1);
    expect(listed()).toEqual(["website"]);
    pick("projects-scope", 2);
    expect(listed()).toEqual(["far", "server"]);
    pick("projects-scope", 0);
    panel.pages.projects.search.set_value("me/deck");
    expect([listed(), heading()]).toEqual([["deckhand"], "deckhand"]);
    panel.pages.projects.search.set_value("nothing");
    expect([listed(), named("EmptyState").map((one) => one.args[0]), last(top(), "submit_disabled")]).toEqual([[], ["No matching projects"], true]);
    press("projects-close"); // there is a way out of that too
  });

  test("are in the core's own order, which knows every saved session", () => {
    const rank: any = { website: 4, deckhand: 2, far: 0, server: 3 };
    change((v) => v.workspaces.items.forEach((one: any) => (one.rank = rank[one.name] ?? 0)));
    expect(listed()).toEqual(["deckhand", "server", "website", "far"]);
  });

  test("the one that is chosen is selected, not opened: its folder, worktrees and sessions are shown", async () => {
    expect(heading()).toBe("deckhand");
    click("website");
    await settled();
    expect(sent).toEqual([{ type: "select_project", project_id: 2 }, { type: "list_worktrees", path: "/me/website" }]);
    expect([open(), heading()]).toEqual([["Projects"], "website"]);
    expect(texts()).toEqual(expect.arrayContaining(["/me/website", "next"]));
    expect(rows()).toContain("Focus Fix login, Claude Code");
    click("deckhand");
    expect(rows()).toEqual(expect.arrayContaining(["Browse feat/x", "Focus Session 1, pi", "Resume Old work, pi"]));
    expect(rows()).not.toContain("Resume Lost work, pi"); // its file is gone
  });

  test("each opens in the IDE in its own folder, and a worktree in its own", () => {
    for (const [does, ui] of [
      [() => press("projects-ide"), { ide_root: "/me/deckhand" }],
      [() => click("Browse feat/x"), { ide_root: "/me/wt/x" }],
    ] as const) {
      setUi({ projects_open: true });
      does();
      expect(store.getState().ui).toEqual({ ide_open: true, ide_tab: "explorer", ...ui });
    }
    expect(sent.filter(({ type }) => type === "files_set_root")).toEqual([{ type: "files_set_root", path: "/me/wt/x", base: "/me/deckhand" }]);
  });

  test("a session starts there: with the picker, with an agent at once, in a worktree, on another machine", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects");
      does();
      await settled();
      expect([sent.splice(0), store.getState().ui]).toEqual([[{ type: "select_project", project_id: 1 }], { new_menu_open: true }]);
    }
    const starting = async (does: () => void, project = 1) => {
      await opened("projects");
      panel.pages.projects.chosen = project;
      does();
      await settled();
      expect(open()).toEqual([]);
      return sent.at(-1);
    };
    expect(button("projects-start-codex")).toBeUndefined(); // it is not installed
    expect(await starting(() => press("projects-start-pi"))).toEqual({ type: "new_chat", project_id: 1 });
    expect(await starting(() => press("projects-start-claude"))).toEqual({ type: "new_claude_session", project_id: 1 });
    expect(await starting(() => press("projects-work-/me/wt/x"))).toEqual({ type: "worktree_session", project_id: 1, path: "/me/wt/x" });
    expect(await starting(() => press("projects-start-claude"), 6)).toEqual({ type: "new_claude_session", project_id: 6, launch_revision: "rev-1" });
    expect(await starting(submit, 6)).toEqual({ type: "new_chat", project_id: 6, launch_revision: "rev-1" });
    await opened("projects");
    panel.pages.projects.chosen = 7; // its machine is off
    expect([last(top(), "submit_disabled"), pressable(button("projects-new")), pressable(button("projects-start-pi")), button("projects-ide")]).toEqual([true, false, false, undefined]);
  });

  test("on a machine without an agent a session opens too: it is the way to a shell there", async () => {
    for (const does of [submit, () => press("projects-new")]) {
      await opened("projects");
      change((v) => (v.workspaces.machines[0].harnesses = { pi: false, claude: false, codex: false }));
      panel.pages.projects.chosen = 6;
      expect([last(top(), "submit_disabled"), pressable(button("projects-new")), button("projects-start-pi")]).toEqual([false, true, undefined]);
      does();
      await settled();
      expect(sent.splice(0).at(-1)).toEqual({ type: "new_chat", project_id: 6, launch_revision: "rev-1" });
    }
  });

  test("pin, rename, remove, forget, and to add one: it stays open for each", async () => {
    press("projects-pin-1");
    press("projects-pin-2");
    press("projects-remove");
    press("projects-forget");
    expect(sent.splice(0)).toEqual([
      { type: "set_pinned", project_id: 1, pinned: true }, { type: "set_pinned", project_id: 2, pinned: false },
      { type: "set_hidden", project_id: 1, hidden: true }, { type: "projects_forget_missing" },
    ]);
    press("projects-rename");
    panel.pages.projects.prompt.field.set_value("Desk");
    submit();
    await settled();
    click("Add project…");
    expect(open()).toEqual(["Projects", "Add project"]);
    click("Choose notes");
    await settled();
    expect([sent, open()]).toEqual([[{ type: "rename_project", project_id: 1, name: "Desk" }, { type: "add_project", cwd: "/me/notes" }], ["Projects"]]);
    change((v) => ((v.workspaces.can_forget_missing = false), (v.workspaces.allowed = { add_project: false })));
    expect([button("projects-forget"), rows().includes("Add project…")]).toEqual([undefined, false]);
  });

  test("what asks for a folder goes with the dialog, and is not a part of it", () => {
    click("Add project…");
    const modal = named("FormModal").find((one) => one.args[1] === "Projects")!;
    expect(all({ drawn: modal }).filter(({ component }) => component === "FormModal")).toHaveLength(1);
    setUi({ projects_open: null });
    expect([open(), panel.pages.projects.prompt.modal.is_open()]).toEqual([[], false]);
  });

  test("closed, it asks git for no more, and what comes late draws nothing", async () => {
    show();
    let late: (answer: any) => void = () => {};
    answers.list_worktrees = new Promise((answer) => (late = answer));
    setUi({ projects_open: true });
    draw();
    while (timers.length > 0) timers.shift()!();
    await Promise.resolve();
    escape();
    late({ ok: true, data: { worktrees: [{ path: "/me/website", branch: "late" }], loading: true } });
    await settled();
    expect([sent.filter(({ type }) => type === "list_worktrees").length, panel.pages.projects.git.size]).toEqual([1, 0]);
  });
});

// ---- the chats ----

describe("the chats", () => {
  beforeEach(() => opened("chats"));

  test("are the open and the saved ones, and only chats", () => {
    expect(rows()).toEqual(["Focus What is Odin, Claude Code", "Focus Rename me, pi", "Resume A question, pi", "Resume A record, Claude Code"]);
    expect(texts()).toContain("pi · 1h");
    panel.pages.chats.search.set_value("RECORD");
    expect(rows()).toEqual(["Resume A record, Claude Code"]);
    panel.pages.chats.search.set_value("none of them");
    expect([rows(), named("EmptyState").map((one) => one.args[0]), last(top(), "submit_disabled")]).toEqual([[], ["No chat matches “none of them”"], true]);
  });

  test("a new one, one to go to and one to resume: each closes the dialog", async () => {
    for (const [does, request] of [
      [() => press("chats-new"), { type: "new_chat", project_id: 4 }],
      [() => press("chats-start-claude"), { type: "new_claude_session", project_id: 4 }],
      [() => press("chats-go-5"), { type: "focus_session", session: 5, reopen: true }],
      [() => click("Focus What is Odin, Claude Code"), { type: "focus_session", session: 4, reopen: true }],
      [() => press("chats-go-saved-chat"), { type: "open_session", project_id: 4, pi_session_id: "chat" }],
      [() => click("Resume A record, Claude Code"), { type: "open_session", project_id: 4, pi_session_id: "claude-uuid" }],
      [() => (panel.pages.chats.search.set_value("question"), submit()), { type: "open_session", project_id: 4, pi_session_id: "chat" }],
    ] as const) {
      await opened("chats");
      does();
      await settled();
      expect([sent, open(), flags()]).toEqual([[request], [], []]);
    }
    await opened("chats", (v) => (v.workspaces.allowed = { new_chat: false }));
    expect([pressable(button("chats-new")), pressable(button("chats-start-claude"))]).toEqual([false, false]);
  });

  test("rename and hide keep it open; only what has a name to change has the first", async () => {
    const renamed = async (id: string, name: string) => {
      press(id);
      panel.pages.chats.prompt.field.set_value(name);
      submit();
      await settled();
    };
    await renamed("chats-rename-5", "One");
    await renamed("chats-rename-4", "Two");
    await renamed("chats-rename-saved-rec", "Three");
    expect(button("chats-rename-saved-chat")).toBeUndefined();
    press("chats-hide-4");
    press("chats-hide-saved-rec");
    expect(sent).toEqual([
      { type: "pi_rename", pi_session_id: "pi-5", name: "One" }, { type: "claude_rename", claude_session_id: "pi-4", title: "Two" }, { type: "claude_rename", claude_session_id: "claude-uuid", title: "Three" },
      { type: "set_hidden", pi_session_id: "pi-4", hidden: true }, { type: "set_hidden", pi_session_id: "claude-uuid", hidden: true },
    ]);
    expect(open()).toEqual(["Chats"]);
    change((v) => (v.sessions.open[3].hidden = true));
    expect(rows()).not.toContain("Focus What is Odin, Claude Code");
  });
});

// ---- the Fleet ----

describe("the Fleet", () => {
  beforeEach(() => opened("fleet"));

  test("has every session of every machine once, by how much it needs the user", () => {
    expect(cards()).toEqual(["Needs you · 1", "Waiting · 1", "Errors · 1", "Working · 1", "Idle · 3"]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["7", "1 needs you", "1 waiting", "1 error", "1 working", "3 idle"]);
    expect(rows().filter((label) => label.startsWith("Go to"))).toHaveLength(7); // not Atlas's own
    expect(texts().filter((text) => /studio|box|mini/.test(text))).toHaveLength(7);
    change((v) => (v.workspaces.machines_enabled = false));
    expect(rows().some((label) => /Far away|Out of reach/.test(label))).toBe(false);
  });

  test("a session is in the first group that fits, and idle while its machine is off", () => {
    const FITS: [any, string][] = [[{ waiting: true, error: true, question: true }, "waiting"], [{ error: true, unseen: true }, "errors"], [{ question: true, working: true }, "needs"], [{ unseen: true }, "needs"], [{ quick: "running" }, "working"], [{}, "idle"]];
    for (const [s, group] of FITS) expect([s, groupOf(s), groupOf(s, false)]).toEqual([s, group, "idle"]);
  });

  test("goes to the next, marks one or all as read, and says when nobody waits", async () => {
    press("fleet-read-5");
    press("fleet-read-all");
    expect([sent.splice(0), open()]).toEqual([[{ type: "set_unread", pi_session_id: "pi-5", unread: false }, { type: "mark_all_read" }], ["Fleet"]]);
    press("fleet-next");
    expect([sent, open()]).toEqual([[{ type: "next_needing_you" }], []]);
    await opened("fleet", (v) => ((v.attention.needing_you = 0), (v.sessions.open = [])));
    expect([pressable(button("fleet-next")), last(top(), "submit_disabled"), named("EmptyState").map((one) => one.args[0]), texts().includes("Nothing needs you.")]).toEqual([false, true, ["No open sessions"], true]);
  });
});

// ---- the usage ----

describe("the usage", () => {
  beforeEach(() => opened("usage"));
  const facts = () => named("KeyValueRow").map((one) => one.args);

  test("has the totals, and each account with its limits, its credits and its models", () => {
    expect(texts()).toEqual(expect.arrayContaining(["$1.00", "1.2k tokens · 3 turns", "$10.00", "$40.00", "4.0M tokens · 3 turns", "Claude Code · .claude-work", "Read 5m ago", "5h window", "Resets in 2h", "opus · Weekly"]));
    expect(named("Badge").map((one) => [one.args[0], last(one, "tone")])).toEqual([["Max", undefined], ["96% used", "danger"], ["Unknown", "neutral"]]);
    expect(named("StatusPill").map((one) => one.args)).toEqual([["danger", "Limit reached"]]);
    expect(facts()).toEqual([["Used", "1.2k tokens · $1.00"], ["Credits", "$4 left"], ["Extra spend", "extra usage $2"], ["opus", "1.0k tokens · $0.90"], ["Status", "Signed out"], ["Used", "0 tokens · $0.00"]]);
    pick("usage-models", 2);
    expect(facts().slice(3, 5)).toEqual([["opus", "3.0M tokens · $35.00"], ["haiku", "1.0k tokens · $1.00"]]);
  });

  test("is read again when asked, once at a time", () => {
    const reading = () => last(button("usage-refresh"), "loading");
    press("usage-refresh");
    expect([sent, open(), reading()]).toEqual([[{ type: "refresh_usage" }], ["Usage"], false]);
    change((v) => (v.usage.items[0].reading = true));
    expect(reading()).toBe(true);
    change((v) => (v.usage = { items: [], totals: {} }));
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["No usage reported yet"]);
  });

  test("a limit's length and the time to its reset are in one unit", () => {
    expect([10080, 4320, 300, 45, 0].map((window_mins) => spanOf({ window_mins }))).toEqual(["Weekly", "3d window", "5h window", "45m window", "Limit"]);
    expect([-5, 60, 7000, 86400 * 4].map((s) => until(1000 + s, 1000))).toEqual(["0m", "1m", "2h", "4d"]);
  });
});

// ---- the notifications ----

describe("the notifications", () => {
  beforeEach(() => opened("notifications"));
  const titles = () => rows().map((label) => label.split(" · ")[0]);

  test("are listed, all or the unread, and lead to where they are from", async () => {
    expect(titles()).toEqual(["Fix login", "Nightly", "Account"]); // the last one leads nowhere and is read
    expect(texts()).toContain("Long gone");
    pick("notices-filter", 1);
    expect([titles(), texts().includes("Long gone")]).toEqual([["Fix login", "Nightly"], false]);
    click("Fix login · Needs you · unread");
    // its tab is not the one in front of its session
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 1 }, { type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
    await opened("notifications");
    click("Nightly · Job finished · unread");
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 2 }, { type: "set_left_tab", tab: "all_jobs", keep_layout: true }], []]);
    await opened("notifications");
    click("Account · Error");
    expect([ran, sent]).toEqual([["settings"], []]);
  });

  test("are marked as read, one or all, and cleared; it stays open", () => {
    press("notice-read-2");
    press("notices-read-all");
    press("notices-clear");
    expect([sent, open()]).toEqual([[{ type: "notifications_mark_read", id: 2 }, { type: "notifications_mark_read", all: true }, { type: "notifications_clear" }], ["Notifications"]]);
    change((v) => ((v.notifications.unread = 0), v.notifications.items.forEach((one: any) => (one.read = true))));
    expect([pressable(button("notices-read-all")), titles()]).toEqual([false, ["Fix login", "Nightly", "Account"]]);
    pick("notices-filter", 1);
    expect(named("EmptyState").map((one) => one.args[0])).toEqual(["Nothing unread"]);
    change((v) => (v.notifications.items = []));
    expect([named("EmptyState").map((one) => one.args[0]), pressable(button("notices-clear"))]).toEqual([["No notifications"], false]);
  });

  test("above them is all that waits for an agent, of every session, and only while something does", async () => {
    expect(cards().filter((name) => name.startsWith("Waiting"))).toEqual([]);
    const mail = (mail_id: string, more: any = {}) => ({ mail_id, ask_id: "", from_tab: 10, from_harness: "pi", from_title: "Session 1", awaiting: true, bytes: 1536, ...more });
    const wait = (v: any) => {
      v.tabs.items = [
        { id: 10, session: 1, kind: "pi", harness: "pi", status: "running", held_texts: { count: 0 }, peer_notices: [mail("queued", { awaiting: false })] },
        { id: 21, session: 2, kind: "claude", harness: "codex", status: "running", peer_notices: [mail("m1", { ask_id: "a1" })] },
        { id: 40, session: 4, kind: "claude", harness: "claude", status: "running", peer_muted: true, peer_notices: [mail("m2")] },
        { id: 50, session: 5, kind: "claude", harness: "claude", status: "running", held_texts: { count: 2, who: "Atlas", message: "2 messages from Atlas wait: you are typing a message · “Say: Claude is working · “now””" } },
        { id: 51, session: 5, kind: "claude", harness: "claude", status: "running", waiting: true, held_texts: { count: 1, who: "you" } },
        { id: 52, session: 5, kind: "claude", harness: "claude", status: "running", held_texts: { count: 1, who: "Atlas", message: "1 message from Atlas waits: Claude is working · “Hello”" } },
      ];
    };
    change(wait);
    expect(cards()).toContain("Waiting messages · 6");
    // what the user has to approve is first
    expect(titles().slice(0, 6)).toEqual(["Show the tab: Session 1 asks Fix login", "Show the tab: Session 1 writes to What is Odin", "Show the tab: Session 1 writes to Session 1", "Show the tab: Rename me", "Show the tab: Rename me", "Show the tab: Rename me"]);
    for (const id of ["wait-approve-m1", "wait-drop-m1", "wait-unmute-m2", "wait-drop-queued", "wait-send-50", "wait-drop-held-50"]) press(id);
    await settled();
    expect([sent, open()]).toEqual([
      [
        { type: "peer_approve", mail_id: "m1" }, { type: "peer_drop", mail_id: "m1" }, { type: "peer_set_mute", tab_id: 40, muted: false }, { type: "peer_drop", mail_id: "queued" },
        { type: "claude_held", tab_id: 50, op: "send" }, { type: "claude_held", tab_id: 50, op: "drop" },
      ],
      ["Notifications"],
    ]);
    // the core refuses these: a muted tab's, one that waits for no word, and one whose agent has a question or is at work
    expect([button("wait-approve-m2"), button("wait-approve-queued"), pressable(button("wait-send-51")), pressable(button("wait-send-52"))]).toEqual([undefined, undefined, false, false]);
    expect(texts()).toContain("pi · 1.5 KB · its tab is muted: unmute it to approve");
    // approvals are counted with the unread; what is queued or held is not
    expect(named("HeaderBar").length && named("Badge").map((one) => one.args[0])).toEqual(["4"]);
    rig.sent = [];
    click("Show the tab: Session 1 asks Fix login");
    expect([sent, open()]).toEqual([[{ type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
  });

  test("early Escape on an optimistic open cancels core focus and ignores the late echo", async () => {
    show();
    let resolveCancel!: (v: any) => void;
    answers.set_focus = new Promise((r) => (resolveCancel = r));
    setUi({ notifications_open: true, notifications_pending: true });
    draw();
    expect(open()).toEqual(["Notifications"]);
    // Escape before core echoes focus_widget: "notifications"
    escape();
    expect([open(), sent]).toEqual([[], [{ type: "set_focus", widget: "" }]]);
    // Core's intermediate echo of the original optimistic set_focus arrives
    change((v) => (v.navigation.focus_widget = "notifications"));
    draw();
    expect(open()).toEqual([]);
    // Cancel finishes and core clears focus
    change((v) => (v.navigation.focus_widget = ""));
    resolveCancel({ ok: true });
    await settled();
    expect(open()).toEqual([]);
  });
});

test("Projects schedules worktree loading from render via cx.timer.after, not from the store hook", async () => {
  show();
  setUi({ projects_open: true });
  // Before render(), nothing was sent from the store follow() callback
  expect(sent).toEqual([]);
  draw();
  expect(timers.length).toBeGreaterThan(0);
  await settled();
  expect(sent.some((cmd) => cmd.type === "list_worktrees")).toBe(true);
});

// ---- a message to an agent ----

describe("a message", () => {
  const agent = (id: number, session: number, harness: string, more: any = {}) => ({ id, session, kind: harness === "pi" ? "pi" : "claude", harness, title: harness, status: "running", agent: "idle", waiting: false, machine: 0, peer_supported: true, held_texts: { count: 0 }, ...more });
  const TABS = () => [
    agent(10, 1, "pi"), agent(20, 2, "claude"), agent(21, 2, "codex", { title: "Reviewer" }), agent(30, 3, "copilot"), agent(60, 6, "claude", { machine: 7, peer_supported: false }),
    // none of these takes one
    agent(11, 1, "agy", { peer_supported: false }), agent(31, 3, "pi", { status: "exited" }), agent(40, 4, "claude", { status: "not_started" }), agent(50, 1, "codex", { peer_supported: false }), agent(70, 7, "pi", { machine: 8 }),
    { id: 80, session: 5, kind: "shell", status: "running" },
  ];
  const ask = (to: any = {}, edit = (_: any) => {}) => {
    show((v) => ((v.tabs.items = TABS()), edit(v)));
    setUi(messageTo(to));
  };
  const again = (to: any) => setUi(messageTo(to));
  const put = (id: number, more: any) => change((v) => Object.assign(v.tabs.items.find((one: any) => one.id === id), more));
  const field = () => named("TextArea")[0]?.args[0];
  const type = (text: string) => act(() => field().set_value(text));
  const send = async (text: string) => (type(text), press("message-send"), await settled());
  /** An answer of the core's that comes when it is told to. */
  const later = (type: string) => {
    let done: any;
    answers[type] = new Promise((resolve) => (done = resolve));
    return async (answer: any) => (done(answer), await settled());
  };
  const REFUSED = { ok: false, error: "no" };

  test("goes to the tab by its kind, as it was typed, and closes", async () => {
    for (const [tab, type] of [[10, "pi_prompt"], [20, "claude_prompt"], [21, "claude_prompt"], [30, "claude_prompt"], [60, "claude_prompt"]] as const) {
      ask({ tab });
      expect([open().length, field().focused]).toEqual([1, 1]);
      await send("  Look at it\nand run the tests ");
      expect([sent, open(), flags()]).toEqual([[{ type, tab_id: tab, text: "Look at it\nand run the tests" }], [], []]);
    }
    expect(toasts).toEqual(["Far away gets it once it is idle"]); // the other machine does not say when
    ask({ tab: 20 });
    answers.claude_prompt = { ok: true, data: { held: 1, waits: "Claude is working" } };
    type("Hello");
    submit(); // ⌘↩
    await settled();
    expect(toasts).toEqual(["Fix login gets it later: Claude is working"]);
  });

  test("only an agent that the core takes one for is offered", () => {
    ask();
    expect(rows().map((label) => label.replace(/^Message ([^,]+), .*$/, "$1"))).toEqual(["Session 1", "Fix login", "Fix login", "Broken", "Far away"]);
    const state = store.getState();
    const why = Object.fromEntries(state.tabs.items.map((tab: any) => [tab.id, refusalOf(state, tab)]));
    expect(why).toEqual({
      10: "", 20: "", 21: "", 30: "", 60: "", 11: "Antigravity takes none", 31: "Its agent is not running", 40: "Its agent is not running", 50: "Its Codex is too old", 70: "Its machine is offline", 80: null,
    });
    expect([1, 2, 4, 5, 7].map((id) => sessionRefusal(state, id))).toEqual(["", "", "Its agent is not running", null, "Its machine is offline"]);
    // a chat's Codex is never a peer, so that says nothing of its age
    change((v) => (v.tabs.items = [agent(41, 4, "codex", { peer_supported: false })]));
    expect(refusalOf(store.getState(), store.getState().tabs.items[0])).toBe("");
  });

  test("it says that a message is held only when it is", () => {
    const note = (more: any) => {
      show((v) => (v.tabs.items = [agent(30, 3, "claude", more)]));
      return takersOf(store.getState())[0].note ?? "";
    };
    expect(note({})).toBe("");
    expect(note({ held_texts: { count: 1 } })).toStartWith("Held until");
    expect(note({ waiting: true })).toContain("held");
    show((v) => ((v.tabs.items = [agent(30, 3, "claude")]), (v.sessions.open.find((one: any) => one.id === 3).working = true)));
    expect(takersOf(store.getState())[0].note).toStartWith("Held until");
  });

  test("of several agents one is chosen first: by a click, or with Enter after a search", async () => {
    ask({ session: 2 });
    expect([field(), rows().length, sent]).toEqual([undefined, 2, []]);
    click("Message Fix login, website · Reviewer · Codex");
    await send("Hello");
    expect(sent).toEqual([{ type: "claude_prompt", tab_id: 21, text: "Hello" }]);
    ask({ session: 1 }); // of its agents one takes a message
    expect(field()).toBeDefined();
    ask();
    act(() => named("Input")[0].args[0].set_value("far"));
    submit();
    await send("Hello");
    expect(sent).toEqual([{ type: "claude_prompt", tab_id: 60, text: "Hello" }]);
    show((v) => (v.tabs.items = []));
    again({});
    expect(named("EmptyState").length).toBe(1);
    press("message-new");
    expect([ran, open()]).toEqual([["new_session"], []]);
  });

  test("what was typed is kept for its agent until it is sent", async () => {
    ask({ tab: 10 });
    type("For ten");
    escape();
    again({ tab: 20 });
    expect(field().value()).toBe("");
    type("For twenty");
    press("message-other");
    click("Message Session 1, deckhand · pi");
    expect(field().value()).toBe("For ten");
    press("message-send");
    await settled();
    again({ tab: 10 });
    expect(field().value()).toBe("");
    escape();
    again({ tab: 20 });
    expect(field().value()).toBe("For twenty");
  });

  test("a refusal is said in the dialog, and the text stays", async () => {
    ask({ tab: 10 });
    for (const [error, words] of [["pi is waiting for the user", "Not sent. pi waits for your answer first."], ["no bridge connected for this tab", "Not sent. pi is not ready yet. Try again in a moment."], ["text is over 64 KB", "Not sent. Text is over 64 KB"]]) {
      answers.pi_prompt = { ok: false, error };
      await send("Hello");
      expect([open().length, field().value(), texts().includes(words), toasts]).toEqual([1, "Hello", true, []]);
    }
    type("Hello!");
    expect(texts().some((text) => String(text).startsWith("Not sent"))).toBe(false);
  });

  test("it is not sent while the core would refuse it, and the dialog says why", async () => {
    ask({ tab: 10 });
    type("Hello");
    const stopped = () => [last(button("message-send"), "disabled"), last(top(), "submit_disabled"), texts().some((text) => /takes no message|no more can|no longer running/.test(text))];
    expect(stopped()).toEqual([false, false, false]);
    put(10, { waiting: true });
    expect(stopped()).toEqual([true, true, true]);
    put(10, { waiting: false });
    expect(stopped()).toEqual([false, false, false]);
    put(10, { status: "exited" }); // it is gone while one writes
    expect([stopped(), field().value()]).toEqual([[true, true, true], "Hello"]);
    ask({ tab: 20 });
    type("Hello");
    put(20, { waiting: true, held_texts: { count: 7 } }); // held, so taken
    expect(stopped()).toEqual([false, false, false]);
    put(20, { held_texts: { count: 8 } });
    expect(stopped()).toEqual([true, true, true]);
    put(20, { held_texts: { count: 0 } });
    type("  ");
    expect(stopped()).toEqual([true, true, false]);
    expect(sent).toEqual([]);
  });

  test("an answer that comes late touches no other agent's dialog", async () => {
    for (const answer of [{ ok: true }, REFUSED]) {
      ask({ tab: 10 });
      const done = later("pi_prompt");
      type("For ten");
      press("message-send"); // nothing is settled before the core answers
      expect([last(button("message-send"), "loading"), pressable(button("message-send"))]).toEqual([true, false]); // and not twice
      escape();
      again({ tab: 20 });
      type("For twenty");
      await done(answer);
      expect([open(), field().value(), texts().some((text) => String(text).startsWith("Not sent"))]).toEqual([["Message Fix login"], "For twenty", false]);
      expect(toasts).toEqual([answer.ok ? "Sent to Session 1" : "Session 1 did not get your message, which is kept. No"]);
      escape();
      again({ tab: 10 });
      expect(field().value()).toBe(answer.ok ? "" : "For ten");
    }
  });

  test("says that an agent works only when it is that one, and where several are, nothing", () => {
    const pills = () => named("StatusPill").map((one) => one.args[1]);
    ask({ tab: 30 }, (v) => ((v.sessions.open[2] = { ...v.sessions.open[2], working: true, error: false }), (v.tabs.items = v.tabs.items.filter((one: any) => one.id !== 31))));
    expect(pills()).toEqual(["Running"]);
    ask({ tab: 21 }, (v) => (v.sessions.open[1].working = true));
    expect(pills()).toEqual([]);
    put(21, { waiting: true });
    expect(pills()).toEqual(["Waiting"]);
  });

  test("its tab is shown from it, with the text kept; closed, it watches nothing", () => {
    ask({ tab: 21 });
    type("Half a");
    press("message-tab");
    expect([sent, open()]).toEqual([[{ type: "focus_session", session: 2, reopen: true }, { type: "focus_tab", tab_id: 21 }], []]);
    const before = watching.map((one) => one.changes);
    put(21, { waiting: true });
    expect(watching.map((one) => one.changes)).toEqual(before);
    again({ tab: 21 });
    expect(field().value()).toBe("Half a");
  });
});

// The rail of the work area, while the agent sidebar is shut. (What draws it, and what it sends to: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { agent, begin, can, draw, end, items, named, offered, rail, ran, run, SEEN, setUi, OFF, settle, show, start, store, does, took } from "./work";

const NOTICES = [
  { notice: "ntc_1", kind: "error", title: "It broke", at: 1, read: false, session: "ses_8", tab: "tab_90" }, { notice: "ntc_2", kind: "finished", title: "Done", at: 2, read: true, session: "ses_7", tab: "tab_70" },
  { notice: "ntc_3", kind: "waiting", title: "Which one?", at: 3, read: false, session: "ses_7", tab: "tab_71" }, { notice: "ntc_4", kind: "job", ended: "failed", title: "", at: 4, read: false, session: "ses_7", tab: "tab_999" },
];
const asked = (item: string, state: object) => ({ asked: { item, question: "?" }, rev: 1, state, free_text: true });
const task = (n: number, kind: string, more: object = {}) => ({ task: `task_${n}`, kind, title: `t${n}`, started: 1, ...more });
const SHOWS = { action_items: [asked("q", { state: "open" }), asked("p", { state: "answered", rev: 1, chosen: [], text: "Yes" })], todos: [{ text: "Write", state: "pending" }, { text: "Read", state: "done" }] };
const DONE = { result: "done", warnings: [] };
const TASKS = [task(1, "subagent"), task(2, "subagent", { agent: "agt_91" }), task(3, "subagent", { ended: 2, outcome: DONE }), task(4, "command"), task(5, "command", { ended: 2, exit: { code: 0 } })];
const SHUT = {
  navigation: { ...SEEN.navigation, right_open: false },
  tabs: { ...SEEN.tabs, tab_70: { ...SEEN.tabs.tab_70, shows: { ...SEEN.tabs.tab_70.shows, ...SHOWS } }, tab_90: { ...SEEN.tabs.tab_50, tab: "tab_90", session: "ses_8", shows: { kind: "agent", agent: "agt_90", ...SHOWS } } },
  agents: { ...SEEN.agents, agt_70: { ...SEEN.agents.agt_70, tasks: TASKS }, agt_90: agent(90, "pi"), agt_91: { ...agent(91, "pi", { parent: "agt_70", activity: { state: "needs_user", ask: "ask_1" } }), tab: undefined } },
  notifications: { unread: 3, rows: NOTICES },
};
const of = () => rail.railOf(store.getState());
/** The rail's own buttons, by what they say. */
const buttons = () => named("Panel").flatMap((it) => all({ drawn: it })).filter((it) => it.component === "Row" && last(it, "on_click"));
const bell = () => does(last(buttons()[1], "on_click"), {});
beforeEach(async () => (await begin(), await start(SHUT)));
afterEach(end);

describe("the rail, while the agent sidebar is shut", () => {
  test("is there while the sidebar is shut and there is a session, and counts that session's alone", async () => {
    expect(of()).toEqual({ unread: 2, asks: 1, todos: 2, done: 1, crew: 3, working: 1, waiting: 1, shells: 2, running: 1 });
    expect(buttons().map((it) => last(it, "label"))).toEqual([
      "Show the agent sidebar, ⌥⌘B", "Notifications of this session, 2 unread", "Action items, 1 open", "Todos, 1 of 2 done", "Subagents, 1 working, 1 waiting", "Background shells, 1 running",
    ]);
    await show({ navigation: SEEN.navigation });
    expect([of(), buttons()]).toEqual([null, []]);
    await show({ navigation: SHUT.navigation, desk: { atlas_open: false, left_tab: "sessions" } });
    expect([of(), buttons()]).toEqual([null, []]);
    await start({ navigation: undefined }); // nobody knows yet whether it is shut
    expect(of()).toBeNull();
  });

  test("the bell opens its menu; everything else opens the sidebar", async () => {
    const did = [];
    for (const it of buttons()) {
      const before = ran.length;
      await does(last(it, "on_click"), {});
      did.push(ran[before] ?? items().map(({ id }) => id));
    }
    expect(did).toEqual(["toggle_right", ["notice-ntc_4", "notice-ntc_3", "notice-ntc_2", "all"], "toggle_right", "toggle_right", "toggle_right", "toggle_right"]);
    expect(took()).toEqual([]);
  });

  test("a notification of the session shows its tab and is read; the others are in their window", async () => {
    await bell();
    expect(items().map(({ label, detail }) => [label, detail?.replace(/ · [^·]*$/, "")])).toEqual([["Job failed", "Unread · Job failed"], ["Which one?", "Unread · Needs you"], ["Done", "Finished"], ["All notifications…", undefined]]);
    const reads = (n: number) => ({ type: "notice.mark_read", which: { notice: `ntc_${n}` } }), shows = (n: number) => ({ type: "tab.focus", tab: `tab_${n}` });
    for (const [id, sends] of [["notice-ntc_3", [reads(3), shows(71)]], ["notice-ntc_2", [shows(70)]], ["notice-ntc_4", [reads(4)]]] as const) {
      await run(id);
      expect([id, took()]).toEqual([id, [...sends]]);
    }
    await run("all");
    expect(ran).toEqual(["notifications"]);
    // each kind has its word, and one that only a newer core has is a notification all the same
    const kinds = [["finished", "Finished"], ["waiting", "Needs you"], ["error", "Error"], ["exited", "Exited"], ["service", "Service"], ["plugin", "Mod"], ["agent", "Agent"], ["job", "Job finished", "finished"], ["job", "Job needs you", "needs_user"], ["job", "Job failed", "failed"], ["of a newer core", "Notification"]];
    const rows = kinds.map(([kind, , ended], i) => ({ notice: `ntc_${i}`, kind, title: "", at: 100 - i, read: true, session: "ses_7", ...(ended && { ended }) }));
    expect(rail.railNotices({ ...store.getState(), views: { ...store.getState().views, notifications: { unread: 0, rows } } }).map((one: any) => one.label)).toEqual([...kinds.map(([, word]) => word), "All notifications…"]);
    // none is not the same as not read yet
    for (const [notifications, words] of [[{ unread: 0, rows: [] }, "No notifications from this session"], [undefined, "Its notifications are not read yet"]] as const) {
      await start({ ...SHUT, notifications });
      expect(rail.railNotices({ ...store.getState(), views: { ...store.getState().views, notifications } }).map((one: any) => [one.id, one.label, one.disabled === true])).toEqual([["none", words, true], ["all", "All notifications…", false]]);
    }
  });

  test("offline, or without leave, the bell still lists them, and none can be chosen", async () => {
    await can("notice.mark_read");
    await bell();
    expect(offered()).toEqual(["notice-ntc_3", "notice-ntc_2", "all"]); // they still lead to their tabs
    await run("notice-ntc_3");
    expect(took()).toEqual([{ type: "tab.focus", tab: "tab_71" }]);
    setUi(OFF);
    await settle();
    await bell();
    expect([items().length, offered()]).toEqual([4, ["all"]]);
    await run("notice-ntc_3");
    expect([took(), draw().length > 0]).toEqual([[], true]);
  });
});

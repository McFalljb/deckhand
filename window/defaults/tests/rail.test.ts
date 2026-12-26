// The rail of the work area, while the agent sidebar is shut. (What draws them: inspector.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { AGENT, begin, change, cx, last, open, Rail, read, rig, told, views } from "./inspector";
beforeEach(begin);

describe("the rail, while the agent sidebar is shut", () => {
  const NOTICES = [{ id: 3, kind: "waiting", title: "Which one?", session: 7, tab: 71 }, { id: 2, kind: "finished", title: "Done", session: 7, tab: 70, read: true }, { id: 1, kind: "error", title: "It broke", session: 8, tab: 80 }];
  const rows = (tones: any) => Object.entries<string>(tones).map(([id, badge]) => ({ id, title: id, badge }));
  const panels = [{ id: "todos", rows: [{ id: "1", text: "Write" }, { id: "2", text: "Read", badge: "done" }] }, { id: "subagents", rows: rows({ a: "running", b: "waiting", c: "done" }) }, { id: "background", rows: [{ text: "● bash · cargo build" }, { text: "✓ bash · ls" }] }];
  const agent = { ...AGENT, panels, action_items: [{ id: "q", status: "open" }, { id: "p", status: "answered_pending" }] };
  const other = { session: 8, tab: 80, action_items: [{ id: "z", status: "open" }] };

  test("is there while the sidebar is shut and there is a session, and counts that session's alone", () => {
    change({ notifications: { items: NOTICES, unread: 2 }, agents: { items: [agent, other] } });
    expect(Rail.railOf(views)).toEqual({ unread: 1, asks: 1, todos: 2, done: 1, crew: 3, working: 1, waiting: 1, shells: 2, running: 1 });
    change({ desk: { right_open: true } });
    expect(Rail.railOf(views)).toBeNull();
    change({ desk: { right_open: false, current_session: 0 } });
    expect(Rail.railOf(views)).toBeNull();
  });

  test("the bell opens its menu; everything else opens the sidebar", () => {
    let bells = 0;
    const drawn = all(Rail.rail(Rail.railOf(views), () => void bells++));
    const presses = drawn.map((one) => last(one, "on_click")).filter(Boolean);
    const did = presses.map((go) => {
      [rig.told, bells] = [[], 0];
      go({}, cx);
      return bells > 0 ? "bell" : told[0].args[0];
    });
    expect(did).toEqual(["toggle_right", "bell", "toggle_right", "toggle_right", "toggle_right", "toggle_right"]);
  });

  test("a notification of the session shows its tab and is read; the others are in their window", () => {
    change({ notifications: { items: NOTICES } });
    const items = Rail.railNotices(views);
    expect(items.map((one: any) => one.id)).toEqual(["notice-3", "notice-2", "all"]);
    const does = (at: number) => {
      rig.told = [];
      items[at].on();
      return told.map(({ args }) => args[0]);
    };
    expect(does(0)).toEqual([{ type: "notifications_mark_read", id: 3 }, { type: "focus_tab", tab_id: 71 }]);
    expect(does(1)).toEqual([{ type: "focus_tab", tab_id: 70 }]);
    expect(does(2)).toEqual(["notifications"]);
    change({ notifications: { items: [] } });
    expect(Rail.railNotices(views).map((one: any) => [one.id, one.disabled === true])).toEqual([["none", true], ["all", false]]);
  });
});

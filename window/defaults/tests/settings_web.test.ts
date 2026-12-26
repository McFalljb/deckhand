// Settings: the web, pairing and machines. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { begin, changes, does, escape, flip, focus, focuses, named, now, open, press, save, sent, settings, Settings, settle, start, sure, timers, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("the web, pairing and whether machines are on", async () => {
    await does("web", () => flip("web_access-switch", false), { type: "set_web_access", on: false });
    await does("web", () => save("web_listen", " 127.0.0.1:7433 "), { type: "set_web_listen", address: "127.0.0.1:7433" });
    await does("web", () => press("web-pair-go"), { type: "web_pair" });
    expect(named("Text", "ABC-123")).toHaveLength(1);
    expect(named("StatusPill").map((one) => one.args[1])).toContain("5:00 left");
    expect(sent.some((one) => JSON.stringify(one).includes("ABC-123"))).toBe(false);
    await open("web");
    await press("device-0-revoke");
    expect(changes()).toEqual([]); // asked first
    await sure();
    expect(changes()).toEqual([{ type: "web_revoke", id: "d1" }]);
    await does("web/Machines", () => flip("remote_machines-switch", false), { type: "set_remote_machines", on: false });
  });

  test("a pairing code goes when it is over: too late, used, or web access is off", async () => {
    const code = () => named("Text", "ABC-123").length;
    const shown = async () => {
      await start();
      await open("web");
      await press("web-pair-go");
      expect([code(), timers.length]).toEqual([1, 1]);
    };
    await shown();
    timers[0].run(); // a second on
    expect([code(), timers.length]).toEqual([1, 1]);
    view.pairing.ends = Date.now();
    timers[0].run();
    expect([code(), timers.length, named("Text", "The code has expired. Show a new one.").length]).toEqual([0, 0, 1]);
    for (const [web, said] of [[{ devices: [...settings.web.devices, { id: "d2", name: "Tablet" }] }, "Tablet is paired. The code cannot be used again."], [{ enabled: false, listening: false }, "Web access is off, so the code no longer works."]] as const) {
      await shown();
      update({ settings: { ...settings, web: { ...settings.web, ...web } } });
      expect([code(), named("Text", said).length]).toEqual([0, 1]);
      timers[0]?.run();
      expect(timers).toEqual([]); // nothing counts any more
    }
  });

  test("the machines are in a window of their own: Settings leads there, and the core's focus on them does not open it", async () => {
    await open("web/Machines");
    await press("machines-show");
    expect([view.shell.is_open(), now.ui.machines_open]).toEqual([false, true]);
    await start();
    for (const target of ["machines", "machine_add"]) {
      update({ navigation: { focus_widget: "settings", focus_target: target } });
      await settle();
      expect([target, view.shell.is_open()]).toEqual([target, false]);
    }
    // from Settings the window goes there, and the focus stays where it went
    await start();
    await open("web");
    update({ navigation: { focus_widget: "settings", focus_target: "machine_add" } });
    await settle();
    expect([view.shell.is_open(), focuses()]).toEqual([false, []]);
  });

  test("a pairing code goes with the page", async () => {
    await open("web");
    await press("web-pair-go");
    expect(view.pairing).not.toBeNull();
    await escape();
    expect(view.pairing).toBeNull();
  });
});

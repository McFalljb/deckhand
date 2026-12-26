// Settings: appearance, editor, files, sessions, notifications. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { begin, card, cards, changes, choose, chosen, copied, CORE, cx, does, draw, escape, field, fill, flip, folder, hold, ids, measured, named, now, open, press, ran, read, replies, rig, select, sent, settings, settle, setUi, toasts, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("the look", async () => {
    await does("appearance", () => card("Warm theme"), { type: "set_theme", name: "warm" });
    await does("appearance", () => choose("appearance-mode", "Light"), { type: "set_appearance", mode: "light" });
    await does("appearance", () => choose("appearance-mode", "Dark")); // it is that already
    await does("appearance", () => choose("text-size", "Large"), { type: "set_text_size", size: "large" });
    await does("appearance", () => press("term-text-more"), { type: "set_terminal_text_size", pt: 15 });
    await does("appearance", () => flip("reduce_motion-switch", true), { type: "set_reduce_motion", on: true });
    await does("appearance", () => flip("dim_panes-switch", false), { type: "set_dim_panes", on: false });
    expect(cards("theme").map((one) => last(one, "label"))).toEqual(["Deckhand Signature theme", "Standard theme", "Ghostty theme", "Warm theme"]);
    // one saved under a name from before is the theme that it is now, and the user's own is there as well
    for (const [saved, theme, all] of [["study06", "Deckhand Signature theme", 4], ["graphite", "Standard theme", 4], ["my_own", "My own theme", 5]] as const) {
      update({ settings: { ...settings, theme: saved } });
      expect([saved, chosen("theme"), cards("theme").length]).toEqual([saved, [theme], all]);
    }
  });

  test("the editor: the window's own, asked for before the press is over", async () => {
    await open("editor");
    const { problem: _, path: __, ...known } = CORE.ui.editor;
    // (nothing is waited for: later the window refuses it)
    last(named("Switch", "trim_spaces-toggle")[0], "on_change")(true, cx);
    expect(sent).toEqual([{ type: "set_editor", trim_spaces: true }]);
    await settle();
    for (const id of ["final_newline", "wrap_code", "wrap_markdown", "line_numbers", "indent_guides"] as const) {
      expect(last(named("Switch", `${id}-toggle`)[0], "checked")).toBe(known[id]);
      await does("editor", () => flip(`${id}-toggle`, !known[id]), { type: "set_editor", [id]: !known[id] });
    }
    await does("editor", () => choose("autosave-when", "After a pause"), { type: "set_editor", autosave: "pause" });
    await does("editor", () => choose("hard_tabs-with", "Tabs"), { type: "set_editor", hard_tabs: true });
    await does("editor", () => choose("tab_size-width", "2"), { type: "set_editor", tab_size: 2 });
    // a width of the user's own file is one to choose too
    setUi({ editor: { ...known, tab_size: 3 } });
    expect(named("SegmentedControl", "tab_size-width")[0].args[1]).toEqual(["2", "4", "8", "3"]);

    replies.set_editor = { ok: false, error: "editor.json cannot be read" };
    await flip("wrap_code-toggle", true);
    expect(toasts).toEqual([["editor.json cannot be read", "danger"]]);
    // a file that is wrong is said here, with the way to it
    setUi({ editor: { ...known, problem: "editor.json cannot be read", path: "/data/editor.json" } });
    await does("editor", () => press("editor-file"), { type: "open_file", path: "/data/editor.json" });
    // the core opens it in Atlas's session when there is no other
    update({ sessions: { current: 0, open: [] } });
    await does("editor", () => press("editor-file"), { type: "open_file", path: "/data/editor.json", background: true });
  });

  test("the layout and the window's own files", async () => {
    await open("layout");
    await press("kit-gallery-open");
    expect([now.ui.kit_gallery, view.shell.is_open()]).toEqual([true, false]);
    // the core takes no path from ~, and says where the mods are, which are beside it
    await does("layout", () => press("ui-folder-open"), { type: "atlas_overview" }, { type: "open_workspace", path: "/home/me/.local/share/deckhand/ui" });
    expect(view.shell.is_open()).toBe(false);
    replies.atlas_overview = { paths: { mods_dir: "" } };
    await does("layout", () => press("ui-folder-open"), { type: "atlas_overview" });
    expect([copied.length, toasts.length]).toEqual([1, 1]);
    await does("layout", () => press("inspector-reset-go"), { type: "set_layout", right_open: true, right_width: 320 }); // and nothing else of the window
    await does("layout", () => flip("inspector-toggle", false), { type: "set_layout", right_open: false });
    await does("layout", () => select("width", "400"), { type: "set_layout", right_width: 400 });
    await open("layout");
    await press("layout-reset-go");
    const first = (slot: string) => JSON.parse(read("layouts/main.json")).root.column[1].row.find((one: any) => one.slot === slot).size.default;
    expect(changes()).toEqual([{ type: "set_layout", left_open: true, right_open: true, left_width: first("sidebar"), right_width: first("inspector"), drawer_width: 420, drawer_pinned: false }]);
    expect(named("Kbd").map((one) => one.args[0])).toContain("ctrl-alt-shift-escape");
  });

  test("how fast the window draws is measured when the page is opened and when it is asked for, never by drawing", async () => {
    const stats = (max_ms: number, more: any) => ({ count: 9, last_ms: 1, p50_ms: 1.25, p95_ms: 4, max_ms, slow_count: 0, ...more });
    /** The times on the page, those that hold up a frame marked. */
    const times = () => named("Text").filter(({ args }) => /^[\d.]+ ms$/.test(args[0])).map((one) => `${one.args[0]}${last(one, "ink") === "warning" ? "!" : ""}`);
    const said = (which: RegExp) => named("Text").map(({ args }) => args[0]).filter((text) => which.test(text));
    await open("layout");
    expect(named("Text", "Telemetry available in the desktop window.")).toHaveLength(1);
    expect(ids()).not.toContain("perf-refresh");
    rig.snapshot = { frames: stats(12, {}), panels: [stats(16, { name: "rail" }), stats(40, { name: "settings" })], commands: [3, 9, 1, 7, 5, 8].map((ms) => stats(ms, { type: `c${ms}` })) };
    await open("layout");
    expect(times()).toEqual(["1.3 ms", "4.0 ms", "12.0 ms", "40.0 ms!", "16.0 ms", "9.0 ms", "8.0 ms", "7.0 ms", "5.0 ms", "3.0 ms"]);
    expect([said(/^(rail|settings)$/), said(/^c\d$/)]).toEqual([["settings", "rail"], ["c9", "c8", "c7", "c5", "c3"]]); // the slowest first
    rig.measured = 0;
    draw();
    update({ settings: { ...settings, theme: "warm" }, status: { ...CORE.status, right_width: 400 } });
    draw();
    expect(measured).toBe(0);
    rig.snapshot = { frames: stats(99, {}), panels: [], commands: [] };
    await press("perf-refresh");
    expect([measured, times(), changes()]).toEqual([1, ["1.3 ms", "4.0 ms", "99.0 ms!"], []]);
  });

  test("the agents' own files and folders", async () => {
    await open("sessions");
    // where they are is the window's to say: PI_CODING_AGENT_DIR and CLAUDE_CONFIG_DIR may put them elsewhere
    for (const [id, action] of [["pi-settings", "edit_pi_settings"], ["pi-models", "edit_pi_models"], ["pi-agents", "edit_pi_agents_md"], ["claude-settings", "edit_claude_settings"], ["claude-md", "edit_claude_md"]]) {
      rig.ran = [];
      await does("sessions", () => press(`file-${id}-open`)); // no path is sent
      expect([ran, view.shell.is_open()]).toEqual([[action], false]);
    }
    await open("sessions");
    // one that is where it is by default has nothing to reset
    expect(ids().filter((id) => /^folder-\w+-reset$/.test(id))).toEqual(["folder-memory-reset", "folder-chats-reset"]);
    expect(ids().filter((id) => /^folder-\w+-(reveal|change)$/.test(id))).toHaveLength(8);
    await does("sessions", () => press("folder-memory-reset"), { type: "set_folder", kind: "memory", path: "" });
    // the folder before is still said to be there
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "main_folder" ? { ...item, value: "/old" } : item)) } });
    await open("sessions");
    await press("main-folder-change");
    for (const [chosen, now] of [[null, "/old"], ["/chosen", "/chosen"]]) {
      rig.folder = chosen;
      await press("browse-path");
      expect(field("path").value()).toBe(now); // it is in the form, to be saved
    }
    await fill({ path: "/new" });
    expect(changes()).toEqual([{ type: "set_home_dir", path: "/new", create: false }]);
    update({ settings: { ...settings, items: settings.items.map((item) => (item.id === "main_folder" ? { ...item, value: "/new" } : item)) } });
    await press("main-folder-former-reveal");
    expect(changes().at(-1)).toEqual({ type: "reveal_in_finder", path: "/old" });
  });

  test("notifications and updates", async () => {
    await does("alerts", () => flip("bell-errors-on", false), { type: "set_notifications", errors: false });
    await does("alerts", () => select("os_jobs", "always"), { type: "set_notifications", macos: { jobs: "always" } });
    await does("alerts", () => select("sound_waiting", "tink"), { type: "set_notifications", sound: { waiting: "tink" } });
    await does("alerts/Updates", () => press("update-check"), { type: "update_check" });
    await does("alerts/Updates", () => press("update-download"), { type: "update_download" });
    await does("alerts/Updates", () => flip("update_checks-switch", false), { type: "set_update_check", on: false });
    expect(ids()).not.toContain("update-install");
    expect(named("StatusPill").map((one) => one.args[1])).toContain("Signed");
    update({ settings: { ...settings, updates: { ...settings.updates, phase: "ready" } } });
    await does("alerts/Updates", () => press("update-install"), { type: "update_install" });
  });

  test("what the core refuses is said, and the controls go back to what is set", async () => {
    await open("atlas/Memory");
    replies.set_memory_fts_retention = { ok: false, error: "Not now" };
    view.selects.retention.set_value("0");
    await select("retention", "0");
    expect(toasts).toEqual([["Not now", "danger"]]);
    expect(view.selects.retention.value()).toBe("90");
    // what the core asks the user itself is no refusal
    replies.set_memory_fts_retention = { ok: false, error: "", needs_confirmation: { summary: "Sure?" } };
    await select("retention", "0");
    expect(toasts).toHaveLength(1);
  });

  test("the controls follow the core", async () => {
    await open("atlas");
    update({ settings: { ...settings, theme: "ghostty", agent_name: "Ada", memory_fts_retention: 0, job_limits: { ...settings.job_limits, day: 12 } } });
    expect([view.edits.agent_name.value(), view.selects.retention.value(), view.edits.day.value()]).toEqual(["Ada", "0", "12"]);
    await open("appearance");
    expect(chosen("theme")).toEqual(["Ghostty theme"]);
  });
});

// Settings: permissions and grants. (What draws them: settings.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { begin, card, changes, choose, chosen, command, CORE, cx, does, draw, flip, harness, ids, last, named, open, press, ran, replies, save, select, settle, shell, toasts, TWO, update, view } from "./settings";
beforeEach(begin);

describe("what is changed", () => {
  test("a grant is for the project on screen until another is chosen, and for none when that goes", async () => {
    update({ tools: { ...CORE.tools, project: TWO } });
    await open("safety/Agent access");
    await press("grant-add");
    expect(view.grantee.value()).toBe("2"); // not the first there is
    await flip("grant-action-skill-on", true);
    const create = () => named("Button", "grant-create")[0];
    const stale = last(create(), "on_click");
    update({ workspaces: { ...CORE.workspaces, items: CORE.workspaces.items.slice(0, 1) } });
    expect([view.grantee.value(), last(create(), "disabled")]).toEqual(["0", true]);
    stale({}, cx);
    await settle();
    expect([changes(), toasts.length]).toEqual([[], 1]);
    view.grantee.set_value("1");
    await press("grant-create");
    expect(changes()).toEqual([{ type: "grant_create", harness: "pi", profile: "default", actions: ["skill"], targets: ["project:1"], duration: "until_revoked", created_from: "ui_action" }]);
  });

  test("safety: one level is the core's own command, which takes back the confirmations' own rules too", async () => {
    await does("safety", () => card("Free permission level"), { type: "set_permission_level", level: "free" });
    // also the level that is shown: the dials may differ, and the rules
    await does("safety", () => press("permission-level-all"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => card("Balanced permission level"), { type: "set_permission_level", level: "balanced" });
    await does("safety", () => choose("dial-mods-level", "Balanced"), { type: "set_safety_dial", area: "mods", level: "balanced" });
    await does("safety/Confirmations", () => choose("confirm-delete-mode", "Never ask"), { type: "set_confirm_policy", caller: "control", class: "delete", mode: "auto" });
    await does("safety/Confirmations", () => choose("close-shell-rule", "Always"), { type: "set_close_confirm", tab_kind: "shell", rule: "always" });
    await does("atlas/Memory", () => select("retention", "0"), { type: "set_memory_fts_retention", days: 0 });
    await does("atlas/Jobs", () => save("max_cost", "2.5"), { type: "set_job_limits", max_cost: 2.5 });
    await does("atlas/Jobs", () => save("loop_calls", "1"));
    expect(toasts.at(-1)).toEqual(["Loop stop: Enter a whole number of 2 or more.", "danger"]);
    await does("atlas/Jobs", () => save("day", "abc"));
    expect([view.edits.loop_calls.value(), view.edits.day.value()]).toEqual(["5", "5"]); // not what was typed
    // none of these is in the core's history: Undo is of one that is, when that was the last
    replies.catalog_set_policy = { change_id: 41 };
    view.do(cx, { type: "catalog_set_policy", managed_only: "on" });
    await settle();
    await does("safety/Undo history", () => press("undo-last-go"), { type: "ledger_undo", change_id: 41 });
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

  test("what an agent may change is named, as the core names it", async () => {
    await open("safety/Agent access");
    const said = (id: string) => named("SettingRow", id)[0];
    expect(last(said("grant-0"), "description")).toContain("Skills, Themes · One, File /etc/a:b, Project 99 · ");
    expect(said("saves-0").args[1]).toBe("Skill review");
    expect(last(said("saves-0"), "description")).toStartWith("pi · default · 2 saves"); // of grant 7, whose they are
    expect(JSON.stringify(draw().map(({ args }) => args.filter((arg) => typeof arg === "string")))).not.toContain("undefined");
  });
});

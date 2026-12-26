// The project's apps, in the list of new tabs. (What draws them: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { answers, begin, button, cx, draw, end, label, last, named, offered, pick, press, put, putSession, rig, settle, submit, tab, toasted, took, work } from "./work";
beforeEach(begin);
afterEach(end);

describe("the project's apps", () => {
  const form = () => named("FormModal").find((one) => one.args[1] === "New app tab")!;
  const rows = () => all({ drawn: form() }).filter((one) => one.component === "Row").map((one) => last(one, "label"));
  const APPS = [{ name: "board", argv: ["bun", "board.ts"] }, { name: "docs", argv: ["docs"] }, { name: "board", argv: ["rm", "board.ts"] }];

  test("are read when asked for; the first that fits opens in the session they were read for", async () => {
    answers.app_declared = { ok: true, data: { apps: APPS } };
    await pick("new-tab-1", "app");
    // of two with one name only the first is offered: the core opens that one for either
    expect([work.adding.appForm.shown, rows()]).toEqual([true, ["board, bun board.ts", "docs, docs"]]);
    work.adding.app.set_value("DO");
    expect([rows(), last(form(), "submit_label")]).toEqual([["docs, docs", "Run as a command, DO"], "Open docs"]);
    put({ desk: { current_session: 8 } });
    await submit("FormModal", "New app tab");
    expect(took()).toEqual([{ type: "app_declared", session: 7 }, { type: "new_app_tab", session: 7, name: "docs" }]);
    expect(work.adding.appForm.shown).toBe(false);
  });

  test("a command opens one where none is declared", async () => {
    answers.app_declared = { ok: true, data: { apps: [] } };
    await pick("new-tab-1", "app");
    expect([last(form(), "submit_disabled"), rows()]).toEqual([true, []]);
    work.adding.app.set_value(" bun x.ts ");
    expect(last(form(), "submit_label")).toBe("Run command");
    answers.new_app_tab = { ok: false, error: "not found" };
    await submit("FormModal", "New app tab");
    expect([work.adding.appForm.shown, work.adding.app.value(), toasted]).toEqual([true, " bun x.ts ", [["not found", "danger"]]]);
    rig.answers = {};
    await submit("FormModal", "New app tab");
    expect(took().slice(1)).toEqual(Array(2).fill({ type: "new_app_tab", session: 7, command: "bun x.ts" }));
  });

  test("an answer for a form that was left is not for the one after it", async () => {
    const waiting: ((said: any) => void)[] = [];
    const ask = async () => { // (`press` would wait for the answer)
      answers.app_declared = new Promise((done) => waiting.push(done));
      last(button("new-tab-1"), "on_click")({ click_count: 1 }, cx);
      last(named("CommandPalette")[0], "on_run")("app", cx);
      draw();
    };
    await ask();
    work.adding.appForm.dismiss();
    await ask();
    waiting[0]({ ok: true, data: { apps: APPS } });
    await new Promise((done) => setTimeout(done, 0));
    expect(rows()).toEqual([]);
    waiting[1]({ ok: true, data: { apps: APPS.slice(1, 2) } });
    await settle();
    expect(rows()).toEqual(["docs, docs"]);
    putSession({ machine: 1 });
    await press("new-tab-1");
    expect(offered()).not.toContain("app");
  });
});

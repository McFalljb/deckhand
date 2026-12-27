// The Services page. (What draws them: jobs.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { answers, Atlas, atlas, begin, cancel, control, copied, cx, draw, end, everything, hold, isClosed, modal, named, offers, open, page, panel, press, redraws, rig, row, rows, running, sameIdTwice, sameStateTwice, sent, services, Services, settle, setUi, slice, state, store, take, texts, timers } from "./jobs";
import { last, made } from "./load";
beforeEach(begin);
afterEach(end);

describe("Services", () => {
  const left = async () => (slice("navigation", { left_tab: "sessions" }), settle());
  const back = async () => (slice("navigation", { left_tab: "services" }), settle());

  test("is a page of its own: opened by the core, closed by its button, and nothing of Atlas's on it", async () => {
    for (const [navigation, back_] of [
      [{ left_tab: "services" }, [{ type: "set_left_tab", tab: "sessions", keep_layout: true }]],
      [{ focus_widget: "services", left_tab: "sessions" }, [{ type: "set_focus", widget: "" }]],
    ] as const) {
      await services({ navigation });
      expect([isClosed(), named("WorkspacePage")[0].args[1], named("Area"), control("atlas-tabs")]).toEqual([false, ["Services"], [], undefined]);
      sent.length = 0;
      await press("services-close");
      expect(sent.splice(0)).toEqual(back_);
    }
    // while it is closed nothing the core says draws it
    await open(Services);
    rig.redraws = 0;
    slice("services", { items: [] });
    expect(redraws).toBe(0);
  });

  test("Mods or a page of Atlas that was just asked for is not under it", async () => {
    await services();
    for (const flag of ["mods_open", "jobs_open", "atlas_open"]) {
      setUi({ [flag]: true });
      await settle();
      expect([flag, isClosed()]).toEqual([flag, true]);
      setUi({ [flag]: false });
      await settle();
    }
    expect([isClosed(), everything]).toEqual([false, []]);
  });

  test("what can be done in each status, and why not", () => {
    const able = (status: string, more = {}, state = {}) => Object.entries(offers({ status, open: "x", ...more }, state)).filter(([, on]) => on).map(([name]) => name).join();
    expect(["stopped", "failed", "backoff", "waiting", "starting", "running", "unhealthy", "stopping", "away"].map((one) => able(one))).toEqual(["start", "start", "start,stop", "stop", "stop,restart", "stop,restart,open", "stop,restart", "", ""]);
    expect([able("stopped", { changed: true }), able("stopped", {}, { keep_sessions: false }), able("running", {}, { may_run: false })]).toEqual(["start,why", "start,why", "open"]);
  });

  test("start, stop, restart, open: the ones to look at come first", async () => {
    await services();
    expect(rows()).toEqual(["Database", "Web"]);
    expect(texts()).toContain(":5432");
    await press("service-start");
    const { items } = store.getState().services;
    slice("services", { items: items.map((one: any) => ({ ...one, status: one.id === "u/db" ? "running" : "failed" })) });
    expect(rows()).toEqual(["Database", "Web"]); // nothing moves under the pointer
    slice("services", { items });
    await row("Web");
    await press("service-restart");
    await press("service-stop");
    await press("service-open");
    expect(take()).toEqual([{ type: "service_start", id: "u/db" }, { type: "service_restart", id: "u/web" }, { type: "service_stop", id: "u/web" }, { type: "set_left_tab", tab: "sessions", keep_layout: true }, { type: "browser_open", url: "http://127.0.0.1:5173/" }]);
  });

  test("a log is followed while it is shown, and no longer", async () => {
    let n = 0;
    rig.answers = { service_logs: () => ({ text: `line ${++n}\n`, from: 0 }) };
    await services();
    const tick = async () => {
      for (const run of timers.splice(0)) run(cx);
      await settle();
    };
    await press("service-logs");
    await tick();
    expect([texts().includes("line 2"), n]).toEqual([true, 2]);
    await press("service-copy");
    expect(copied).toBe("line 2\n");
    await left();
    await tick();
    await tick();
    expect([n, timers.length]).toEqual([2, 0]);
    answers.service_logs = new Error("Logs are on your Mac");
    await services();
    await press("service-logs");
    expect([texts().includes("Logs are on your Mac"), timers.length]).toEqual([true, 0]);
  });

  test("its text: a new one, a changed one, a refusal that keeps the draft", async () => {
    rig.answers = { service_list: { spec: 'name = "Web"', changed_spec: 'name = "Web 2"' }, service_save: new Error("argv is missing") };
    await services();
    const page = panel;
    await press("services-new");
    expect([page.editor.shown, page.editor.dirty]).toEqual([true, false]);
    page.text.set_value('name = "New"');
    expect(page.editor.dirty).toBe(true);
    await left(); // it is over the page, which stays until it is done
    expect(page.editor.shown && named("FormModal", page.editor).length).toBe(1);
    await modal("FormModal", "on_submit");
    expect([page.editor.shown, page.text.value(), texts().includes("argv is missing")]).toEqual([true, 'name = "New"', true]);
    answers.service_save = { id: "u/new" };
    const form = named("FormModal", page.editor)[0];
    await modal("FormModal", "on_submit");
    last(form, "on_close")(true, cx);
    expect([page.editor.shown, isClosed()]).toEqual([false, true]);
    await back();
    await row("Web");
    await press("service-edit");
    expect(page.text.value()).toBe('name = "Web 2"');
    expect(named("CodeEditor").map((one) => [one.args[0] === page.text, one.args[0].args[0]])).toEqual([[true, "toml"]]);
    await modal("FormModal", "on_submit");
    const save = { type: "service_save", toml: 'name = "New"' };
    expect(take()).toEqual([save, save, { type: "service_list", id: "u/web" }, { type: "service_save", id: "u/web", toml: 'name = "Web 2"' }]);
  });

  test("a text or a save that is answered late is not for the draft that is open by then", async () => {
    await services();
    const page = panel;
    const list = hold("service_list");
    const kept = () => [page.editor.shown, page.editor.dirty, page.text.value(), page.edited?.id, page.sending];
    const begin = async (text: string) => (await press("services-new"), page.text.set_value(text));
    await row("Web");
    await press("service-edit");
    await begin("mine");
    await list(0, { spec: "theirs" });
    expect(kept()).toEqual([true, true, "mine", "", false]);
    await cancel(page.editor);

    const save = hold("service_save");
    for (const [i, said] of [{ id: "u/web" }, new Error("argv is missing")].entries()) {
      await press("service-edit");
      await list(i + 1, { spec: "theirs" });
      await modal("FormModal", "on_submit");
      await cancel(page.editor);
      await begin("mine too");
      await save(i, said);
      expect([kept(), texts().includes("argv is missing")]).toEqual([[true, true, "mine too", "", false], false]);
      await cancel(page.editor);
    }

    // typed on: the rest is an edit of the one that was made
    await begin("one");
    await modal("FormModal", "on_submit");
    page.text.set_value("two");
    await save(2, { id: "u/one" });
    expect(kept()).toEqual([true, true, "two", "u/one", false]);
    take();
    await modal("FormModal", "on_submit");
    await save(3, { id: "u/one" });
    expect([take(), page.editor.shown]).toEqual([[{ type: "service_save", id: "u/one", toml: "two" }], false]);

    // the page is asked away while its form is sent: the answer is still for that form
    await begin("on its way");
    await modal("FormModal", "on_submit");
    await left();
    await save(4, new Error("argv is missing"));
    expect([kept(), texts().includes("argv is missing"), isClosed()]).toEqual([[true, true, "on its way", "", false], true, false]);
    await cancel(page.editor);
    expect(isClosed()).toBe(true);
    await back();

    // a text that comes once the page is gone does not open over what is there
    last(named("FormModal", page.editor)[0], "on_close")(true, cx);
    await press("service-edit");
    await left();
    await list(3, { spec: "theirs" });
    expect(page.editor.shown).toBe(false);
  });

  test("a deletion is asked about first", async () => {
    await services();
    await press("service-delete");
    expect(take()).toEqual([]);
    await modal("ConfirmModal", "on_confirm");
    expect(take()).toEqual([{ type: "service_delete", id: "u/db" }]);
  });

  test("none, and none that may start", async () => {
    await services({ services: { keep_sessions: false, may_save: true, items: [] } });
    expect(texts()).toContain("No services");
    await press("services-keep");
    expect(take()).toEqual([{ type: "set_keep_sessions", on: true }]);
  });
});

test("whatever is pressed on Services or Atlas's memory is a command the old core has, and no id is there twice", async () => {
  rig.answers = { memory_timeline: { scopes: [{ scope: "atlas", project_id: 0, pending_count: 1, label: "Atlas" }, { scope: "/gone", project_id: 0, pending_count: 2, label: "gone" }], total_pending: 3 }, memory_search: { total: 0, hits: [] } };
  for (const show of [() => atlas("memory"), () => services()]) {
    await show();
    expect([sameStateTwice(), sameIdTwice()]).toEqual([[], []]);
    const ids = draw().filter((one) => ["Button", "IconButton"].includes(one.component)).map((one) => one.args[0]);
    expect(ids.length).toBeGreaterThan(2);
    for (const button of ids) {
      await show();
      if (last(control(button), "disabled") !== true) await press(button);
      for (const one of named("ConfirmModal")) if (one.args[0].shown) await modal("ConfirmModal", "on_confirm");
    }
  }
  expect(new Set(everything.map((one) => one.type)).size).toBeGreaterThan(5);
});

// The project's apps, in the list of new tabs. (What draws them, and what they send to: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all, last } from "./load";
import { begin, BOX, core, end, form, LATER, OFF, offered, pick, press, refuse, run, SEEN, SESSION, session, setUi, settle, show, start, submit, toasted, took, work } from "./work";
beforeEach(begin);
afterEach(end);

describe("the project's apps", () => {
  const TITLE = "New app tab";
  const rows = () => all({ drawn: form(TITLE) }).filter((one) => one.component === "Row").map((one) => last(one, "label"));
  const app = (name: string, ...argv: string[]) => ({ name, argv, folder: "/w/deckhand" });
  const APPS = [app("board", "bun", "board.ts"), { name: "docs", argv: ["docs"], folder: "/w/parent" }, app("board", "rm", "board.ts")];
  const has = (apps: any[]) => core.on("app.list", () => ({ session: "ses_7", apps }) as any);
  const opens = (more: object) => ({ type: "app.open", session: "ses_7", app: more });

  test("are read when asked for; the first that fits opens in the session they were read for", async () => {
    has(APPS);
    await pick("new-tab-pane_1", "app");
    // of two with one name only the first is offered: the core opens that one for either; folder shows where it runs
    expect([work.adding.appForm.is_open(), rows()]).toEqual([true, ["board, bun board.ts · /w/deckhand", "docs, docs · /w/parent"]]);
    work.adding.app.set_value("DO");
    expect([rows(), last(form(TITLE), "submit_label")]).toEqual([["docs, docs · /w/parent", "Run as a command, DO"], "Open docs"]);
    await show({ desk: { ...SEEN.desk, session: "ses_8", tab: "tab_90" } });
    await submit(TITLE);
    expect([took(), work.adding.appForm.is_open()]).toEqual([[{ type: "app.list", session: "ses_7" }, opens({ kind: "listed", name: "docs" })], false]);
  });

  test("a command opens one where none is declared, as a shell reads it", async () => {
    await pick("new-tab-pane_1", "app");
    expect([last(form(TITLE), "submit_disabled"), rows()]).toEqual([true, []]);
    work.adding.app.set_value(" bun x.ts --name 'a b' ");
    expect(last(form(TITLE), "submit_label")).toBe("Run command");
    core.on("app.open", () => refuse("not_found", "No such program."));
    await submit(TITLE);
    expect([work.adding.appForm.is_open(), work.adding.app.value(), toasted]).toEqual([true, " bun x.ts --name 'a b' ", [["No such program.", "danger"]]]);
    core.on("app.open", () => ({ tab: "tab_99", session: "ses_7" }));
    await submit(TITLE);
    expect([took().slice(1), work.adding.appForm.is_open()]).toEqual([Array(2).fill(opens({ kind: "one_off", argv: ["/bin/sh", "-c", "bun x.ts --name 'a b'"] })), false]);
  });

  test("an answer for a form that was left is not for the one after it", async () => {
    core.on("app.list", () => LATER);
    await pick("new-tab-pane_1", "app");
    work.adding.appForm.dismiss();
    await settle();
    await pick("new-tab-pane_1", "app");
    const [first, second] = core.runningAll("app.list");
    core.finish(first, { session: "ses_7", apps: APPS } as any);
    await settle();
    expect(rows()).toEqual([]);
    core.finish(second, { session: "ses_7", apps: APPS.slice(1, 2) } as any);
    await settle();
    expect(rows()).toEqual(["docs, docs · /w/parent"]);
    // nor does one that opened late close the form that is open now
    core.on("app.open", () => LATER);
    await submit(TITLE);
    work.adding.appForm.dismiss();
    await settle();
    has([]);
    await pick("new-tab-pane_1", "app");
    core.finish(core.running("app.open"), { tab: "tab_99", session: "ses_7" });
    await settle();
    expect(work.adding.appForm.is_open()).toBe(true);
  });

  test("they are of this Mac, and nothing opens while nothing can be sent", async () => {
    has(APPS);
    await pick("new-tab-pane_1", "app");
    took();
    setUi(OFF);
    await settle();
    expect([last(form(TITLE), "submit_disabled"), all({ drawn: form(TITLE) }).filter((one) => one.component === "Row").map((one) => last(one, "disabled"))]).toEqual([true, [true, true]]);
    await press("new-tab-pane_1");
    expect(offered()).toEqual([]);
    await run("app"); // it was on screen when the link went
    expect(took()).toEqual([]);
    const far = `ses_7@${BOX}`;
    await start({ sessions: { [far]: { ...session(7, "Far", SESSION.tabs), session: far } }, desk: { ...SEEN.desk, session: far }, panes: undefined });
    await press("new-tab-");
    expect(offered()).toEqual(["shell"]);
  });
});

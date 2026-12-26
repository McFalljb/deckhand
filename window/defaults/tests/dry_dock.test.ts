// The Dry Docks page. (What draws them: sidebar.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { answers, API, begin, button, change, chosen, click, cx, dialog, draw, DryDocks, form, last, lastSent, listed, made, menu, named, panel, pills, press, rig, rows, sent, session, settled, setUi, show, state, store, texts, toasts, VIEWS, watching } from "./sidebar";
beforeEach(begin);

// ---- the docks ----

describe("the Dry Docks", () => {
  const dock = () => named("FormModal")[0];
  const open = () => setUi({ dry_dock_open: true });
  /** The runtime says that it closed once it did. */
  const closed = () => {
    panel.modal.shown = false;
    closing(false, cx);
  };
  /** The answer to whether a draft is left. */
  const question = () => named("ConfirmModal")[0];
  const discard = () => {
    question().args[0].commit();
    last(question(), "on_confirm")(cx);
  };
  /** Starts the form from the template there is. */
  const use = () => click("Use the template Full stack");
  const changes = () => watching.reduce((n, one) => n + one.changes, 0);
  let closing: any;
  beforeEach(() => {
    show(DryDocks);
    open();
    closing = last(dock(), "on_close");
  });

  test("closed, nothing is drawn; the flag opens and closes it, and closing takes the flag back", () => {
    expect(panel.modal.is_open()).toBe(true);
    closed();
    expect(store.getState().ui.dry_dock_open).toBe(false);
    expect(draw().map(({ component, calls }) => [component, calls])).toEqual([["Stack", []]]);
    open();
    expect(dock()).toBeDefined();
    setUi({ dry_dock_open: false });
    expect(panel.modal.is_open()).toBe(false);
  });

  test("closed, no change of the core's draws it: before it was open, and after", () => {
    const EDITS: ((v: any) => void)[] = [
      (v) => v.workspaces.items.push({ id: 6, name: "new", cwd: "/me/new", listed: true, machine: 0 }),
      (v) => v.workspaces.docks.push({ id: "new", name: "New", project: 0, resources: [] }),
      (v) => (v.workspaces.dock_recipes = []),
      (v) => (v.workspaces.allowed = { add_project: false }),
      (v) => (v.sessions.open[0].title = "Renamed"),
    ];
    const still = () => {
      for (const edit of EDITS) {
        const [before, said] = [changes(), watching.map((one) => one.select(store.getState()))];
        change(edit);
        const now = watching.map((one) => one.select(store.getState()));
        expect([now.length, now.every((value, i) => value === said[i]), changes()]).toEqual([said.length, true, before]);
      }
    };
    closed();
    still();
    rig.views = VIEWS();
    change(() => {});
    setUi({ dry_dock_open: null });
    show(DryDocks);
    still();
  });

  test("open, a change of the docks draws it once, and so does each of the others", () => {
    for (const edit of [(v: any) => v.workspaces.docks.pop(), (v: any) => v.workspaces.items.pop(), (v: any) => (v.workspaces.dock_recipes = []), (v: any) => (v.workspaces.allowed = { add_project: false })]) {
      const before = changes();
      change(edit);
      expect(changes()).toBe(before + 1);
    }
  });

  test("one with a draft stays when it is not wanted any more, with all that is in it", () => {
    use();
    setUi({ dry_dock_open: false });
    expect([panel.modal.is_open(), question().args[0].is_open()]).toEqual([true, true]);
    expect(rows()).toContain("Checkout, 2 folders");
    expect(rows()).toContain("Use the template Full stack");
    discard();
    expect([panel.modal.is_open(), sent]).toEqual([false, []]);
  });

  test("is a dialog from edge to edge: the docks and the templates in a list, and beside it the form or the dock that is chosen", () => {
    expect([dock().args[0].args, last(dock(), "width"), named("FormSheet"), dock().calls.some(({ name }) => name === "frameless")]).toEqual([["modal"], 960, [], true]);
    const heading = () => named("Text").filter((one) => last(one, "size") === "lg").map((one) => one.args[0]);
    expect(rows().slice(0, 4)).toEqual(["New Dry Dock", "Checkout, 2 folders", "Idle, 0 folders", "Use the template Full stack"]);
    expect([heading(), button("open-checkout")]).toEqual([["New Dry Dock"], undefined]);
    click("Checkout, 2 folders");
    expect([heading(), button("create-dock"), last(dock(), "submit_disabled")]).toEqual([["Checkout"], undefined, true]); // Enter makes none from here
    change((v) => v.workspaces.docks.shift()); // it is gone, by the CLI
    expect(heading()).toEqual(["New Dry Dock"]);
  });

  test("the way out asks about a draft, which stays while the docks are looked at", () => {
    use();
    click("Checkout, 2 folders");
    click("New Dry Dock");
    expect([panel.name.value(), panel.folders.length]).toEqual(["Full stack", 2]);
    press("docks-close");
    expect([panel.modal.is_open(), question().args[0].is_open()]).toEqual([true, true]);
    discard();
    expect(panel.modal.is_open()).toBe(false);
    open();
    closed();
    open();
    press("docks-close"); // with none it only closes
    expect([panel.modal.is_open(), panel.question.is_open()]).toEqual([false, false]);
  });

  test("a question about the draft goes with it, when the dock is there after all", async () => {
    use();
    answers.dry_dock_create = { ok: false, needs_confirmation: { summary: "It is live" } };
    last(dock(), "on_submit")(cx);
    await settled();
    click("Checkout, 2 folders");
    press("open-checkout");
    expect(question().args[0].is_open()).toBe(true);
    change((v) => v.workspaces.docks.push({ id: "full-stack", name: "Full stack", project: 0, resources: [] }));
    expect([panel.modal.is_open(), panel.question.is_open()]).toEqual([false, false]);
  });

  test("the core's own action opens it, and closing tells the core", () => {
    closed();
    change((v) => (v.navigation.focus_widget = "dry_dock"));
    expect(panel.modal.is_open()).toBe(true);
    closing = last(dock(), "on_close");
    closed();
    expect(lastSent()).toEqual({ type: "set_focus", widget: "" });
  });

  test("each dock says what it is up to, and what is in it", () => {
    expect(rows()).toContain("Checkout, 2 folders");
    expect(pills()).toEqual([["accent", "Unread"], ["neutral", "Not open"]]);
    click("Checkout, 2 folders");
    expect(texts()).toEqual(expect.arrayContaining(["app/", "feature/pay", "It is live.", "/me/docs", "Payments"]));
  });

  test("its actions: open, stop, changes, discard", async () => {
    click("Checkout, 2 folders");
    press("open-checkout");
    await settled();
    expect(sent).toEqual([{ type: "select_project", project_id: 3 }, { type: "focus_session", session: 3 }]);
    expect(panel.modal.is_open()).toBe(false);

    panel.modal.open();
    click("Idle, 0 folders");
    press("open-idle"); // no project yet, and so no session
    await settled();
    expect([lastSent(), store.getState().ui.new_menu_open]).toEqual([{ type: "add_project", folder_id: "idle" }, true]);

    panel.modal.open();
    click("Checkout, 2 folders");
    press("stop-checkout-3");
    expect(lastSent()).toEqual({ type: "close_session", session: 3 });
    press("remove-checkout-docs");
    expect(lastSent()).toEqual({ type: "dry_dock_remove_resource", dock_id: "checkout", alias: "docs" });
    expect(button("changes-checkout-docs")).toBeUndefined(); // a copy has no history to compare with
    press("changes-checkout-app");
    expect(sent).toContainEqual({ type: "changes_open", session: 3, path: "/docks/checkout/app" });
  });

  test.each([
    ["Checkout, 2 folders", "open-checkout", [{ type: "select_project", project_id: 3 }, { type: "focus_session", session: 3 }], undefined],
    ["Idle, 0 folders", "open-idle", [{ type: "add_project", folder_id: "idle" }], true],
    ["Checkout, 2 folders", "changes-checkout-app", [{ type: "changes_open", session: 3, path: "/docks/checkout/app" }, { type: "focus_session", session: 3 }], undefined],
  ])("with a draft, in %s %s does nothing until the draft is let go", async (name, id, expected, menu) => {
    use();
    click(name);
    press(id);
    await settled();
    expect([sent, store.getState().ui.new_menu_open, panel.modal.is_open(), question().args[0].is_open()]).toEqual([[], undefined, true, true]);

    question().args[0].close(); // "Keep editing"
    await settled();
    expect([sent, panel.modal.is_open(), panel.name.value()]).toEqual([[], true, "Full stack"]);
    closed(); // and left later by Escape: what was not gone to then is not gone to now
    await settled();
    expect([sent, store.getState().ui.new_menu_open]).toEqual([[], undefined]);

    open();
    use();
    click(name);
    press(id);
    discard();
    await settled();
    expect([sent, store.getState().ui.new_menu_open, panel.modal.is_open()]).toEqual([expected, menu, false]);
  });

  test("a folder is added to one that is there", async () => {
    click("Checkout, 2 folders");
    press("add-checkout");
    expect(last(button("add-folder-checkout"), "disabled")).toBe(true);
    rig.chosen = "/me/Other files";
    press(`browse-${panel.adding.id}`);
    await settled();
    expect([panel.adding.source.value(), panel.adding.alias.value()]).toEqual(["/me/Other files", "Other-files"]); // named after it
    panel.adding.alias.set_value("APP");
    rig.chosen = "/me/other";
    press(`browse-${panel.adding.id}`);
    await settled();
    expect(panel.adding.alias.value()).toBe("APP"); // unless it has a name
    expect(texts()).toContain("There is a folder APP already.");
    panel.adding.alias.set_value("other");
    press("add-folder-checkout");
    await settled();
    expect(lastSent()).toEqual({ type: "dry_dock_add_resource", dock_id: "checkout", alias: "other", method: "clone", source_path: "/me/other" });
    expect(panel.adding).toBeNull();
  });

  /** Fills in one more folder of the dock Checkout, and sends it. */
  const add = (alias: string, method = "clone") => {
    press("add-checkout");
    const draft = panel.adding;
    draft.method = method;
    draft.alias.set_value(alias);
    draft.source.set_value(`/me/${alias}`);
    press("add-folder-checkout");
    return draft;
  };
  const arrives = (alias: string, dock = 0) => change((v) => v.workspaces.docks[dock].resources.push({ alias, method: "symlink", source: `/me/${alias}` }));

  test("a live folder is asked about, and its draft ends when it is there", async () => {
    click("Checkout, 2 folders");
    answers.dry_dock_add_resource = { ok: false, needs_confirmation: { summary: "It is live" } };
    const draft = add("live", "symlink");
    await settled();
    arrives("another"); // not that one
    arrives("live", 1); // nor there
    expect([panel.adding === draft, panel.modal.dirty, toasts]).toEqual([true, true, []]);
    arrives("live");
    expect([panel.adding, panel.modal.dirty, draft.alias.released]).toEqual([null, false, true]);
    expect(texts()).not.toContain("There is a folder live already.");
  });

  test("a folder that is there ends its own draft only", async () => {
    click("Checkout, 2 folders");
    answers.dry_dock_add_resource = { ok: false, needs_confirmation: { summary: "It is live" } };
    add("live", "symlink");
    await settled();
    last(button(`drop-${panel.adding.id}`), "on_click")({}, cx);
    press("add-checkout");
    const other = panel.adding;
    other.alias.set_value("live");
    arrives("live");
    expect([panel.adding === other, other.alias.released]).toEqual([true, false]);

    // it was sent, and is another folder by the time that is there
    other.alias.set_value("next");
    other.source.set_value("/me/next");
    press("add-folder-checkout");
    await settled();
    other.alias.set_value("later");
    arrives("next");
    expect([panel.adding === other, other.alias.value(), panel.modal.dirty]).toEqual([true, "later", true]);

    // the core refused it, and somebody else added one of that name
    answers.dry_dock_add_resource = { ok: false, error: "no such folder" };
    press("add-folder-checkout");
    await settled();
    arrives("later");
    expect(panel.adding === other).toBe(true);
  });

  test("a late answer about one folder leaves the draft of another alone", async () => {
    change((v) => (v.workspaces.docks[1].resources = [{ alias: "app", method: "copy", source: "/me/app" }]));
    click("Checkout, 2 folders");
    const first = add("first");
    click("Idle, 1 folder"); // before the core answered
    press("add-idle");
    const second = panel.adding;
    second.alias.set_value("second");
    second.source.set_value("/me/second");
    await settled();
    expect(sent.map(({ type, alias }) => [type, alias])).toEqual([["dry_dock_add_resource", "first"]]);
    expect([first.alias.released, panel.adding === second, second.alias.released, second.source.value(), panel.modal.dirty]).toEqual([true, true, false, "/me/second", true]);
  });

  test("a new one is made of a name and folders, and only then", async () => {
    const disabled = () => last(dock(), "submit_disabled");
    expect(disabled()).toBe(true);
    panel.name.set_value("Search ");
    expect([disabled(), texts().includes("Add at least one folder.")]).toEqual([true, true]);
    click("Add website");
    expect(rows()).not.toContain("Add website"); // it is in there
    press("other-folder");
    expect(disabled()).toBe(true);
    panel.folders[1].alias.set_value("notes");
    panel.folders[1].source.set_value("/me/notes");
    last(named("SegmentedControl", `method-${panel.folders[1].id}`)[0], "on_select")(3, cx);
    panel.folders[0].branch.set_value("feature/search");
    expect([disabled(), panel.modal.dirty]).toEqual([false, true]);
    last(dock(), "on_submit")(cx);
    expect(last(dock(), "submitting")).toBe(true);
    last(dock(), "on_submit")(cx); // twice is once
    await settled();
    expect(sent.filter(({ type }) => type === "dry_dock_create")).toEqual([
      { type: "dry_dock_create", name: "Search", open: true, resources: [{ alias: "website", method: "clone", source_path: "/me/website", branch: "feature/search" }, { alias: "notes", method: "symlink", source_path: "/me/notes" }] },
    ]);
    expect(panel.modal.is_open()).toBe(false);
  });

  test("a template fills the form, and is kept and deleted", async () => {
    use();
    expect([panel.name.value(), ...panel.folders.map((one: any) => one.alias.value())]).toEqual(["Full stack", "app", "api"]);
    press("save-template");
    expect(lastSent()).toMatchObject({ type: "dry_dock_recipe_save", name: "Full stack", description: "App and API", resources: [{ alias: "app", method: "clone", source_path: "/me/app", branch: "main" }, { alias: "api", method: "copy", source_path: "/me/api" }] });
    last(dock(), "on_submit")(cx);
    expect(lastSent()).toMatchObject({ type: "dry_dock_create", recipe_id: "full" });
    press("forget-full");
    expect(lastSent()).toEqual({ type: "dry_dock_recipe_delete", id: "full" });
    await settled();
  });

  test("a template that is gone is not what the new dock is from, whoever deleted it", async () => {
    const created = () => {
      last(dock(), "on_submit")(cx);
      return sent.findLast(({ type }) => type === "dry_dock_create");
    };
    answers.dry_dock_create = { ok: false, error: "no" };
    use();
    answers.dry_dock_recipe_delete = { ok: false, error: "it is busy" };
    press("forget-full");
    await settled();
    expect(panel.recipe).toBe("full");
    answers.dry_dock_recipe_delete = { ok: true };
    press("forget-full");
    await settled();
    expect([panel.recipe, panel.name.value(), panel.folders.length]).toEqual([null, "Full stack", 2]); // the draft stays
    expect(created()).not.toHaveProperty("recipe_id");
    await settled();

    use();
    expect(created()).toHaveProperty("recipe_id", "full");
    await settled();
    change((v) => (v.workspaces.dock_recipes = [])); // by the CLI
    expect(created()).not.toHaveProperty("recipe_id");
    await settled();
  });

  test("one the core refuses keeps its draft; one it asks about ends when it is there", async () => {
    use();
    answers.dry_dock_create = { ok: false, error: "no such folder" };
    last(dock(), "on_submit")(cx);
    await settled();
    expect([panel.modal.is_open(), panel.name.value(), toasts, last(dock(), "submitting")]).toEqual([true, "Full stack", ["no such folder"], false]);

    answers.dry_dock_create = { ok: false, needs_confirmation: { summary: "It is live" } };
    last(dock(), "on_submit")(cx);
    await settled();
    expect([panel.modal.is_open(), toasts.length]).toEqual([true, 1]);
    change((v) => v.workspaces.docks.push({ id: "full-stack", name: "Full stack", project: 0, resources: [] }));
    await settled();
    expect([panel.modal.is_open(), toasts.at(-1)]).toEqual([false, "Full stack is ready"]);
  });

  test("closing lets go of the draft and its fields", () => {
    use();
    const fields = panel.folders.flatMap((one: any) => [one.alias, one.source, one.branch]);
    closed();
    expect(fields.every((state: any) => state.released)).toBe(true);
    expect([panel.folders, panel.name.value(), panel.recipe]).toEqual([[], "", null]);
  });

  test("with none, it says so", () => {
    change((v) => (v.workspaces.docks = []));
    expect(texts()).toContain("No Dry Docks yet.");
  });

  test("a folder's rules are the core's", () => {
    const fine = { alias: "app", method: "clone", source: "/me/app", branch: "feature/x" };
    expect(form.folderProblem(fine, [])).toBe("");
    for (const wrong of [
      { alias: "" }, { alias: "a b" }, { alias: "a/b" }, { alias: ".git" }, { alias: "-x" }, { alias: "a..b" }, { alias: "a".repeat(65) }, { alias: "App" }, { source: "me/app" }, { source: "" },
      { branch: "a b" }, { branch: "-x" }, { branch: "/x" }, { branch: "x/" }, { branch: "x.lock" }, { branch: "a..b" }, { branch: "a@{b" }, { branch: "a~1" },
    ]) expect([wrong, form.folderProblem({ ...fine, ...wrong }, wrong.alias === "App" ? ["app"] : []) !== ""]).toEqual([wrong, true]);
    expect(form.folderProblem({ ...fine, method: "copy", branch: "a b" }, [])).toBe(""); // it has none
    for (const name of ["my app", "../x", "...", "é", "a..b"]) expect([name, form.folderProblem({ ...fine, alias: form.aliasOf(name) }, [])]).toEqual([name, ""]);
    for (const name of ["", "a/b", "<b>", "x".repeat(121)]) expect(form.setupProblems(name, [fine]).hint).not.toBe("");
    expect(form.setupProblems("Fine", [fine])).toEqual({ hint: "", problems: [""] });
  });

  test("closing after core ack does not reopen while set_focus('') is in flight", async () => {
    setUi({ dry_dock_open: true, dry_dock_pending: true });
    change((v) => (v.navigation.focus_widget = "dry_dock"));
    await Promise.resolve();
    expect(panel.modal.is_open()).toBe(true);
    // Close while focus_widget is still "dry_dock": mask drops 3 -> 2 and must stay closed
    panel.modal.dismiss();
    panel.closed(cx);
    expect([panel.modal.is_open(), sent.at(-1)]).toEqual([false, { type: "set_focus", widget: "" }]);
  });
});

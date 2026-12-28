// The Dry Docks, on v2's core. (What draws them: pages_core.ts.)
import { beforeEach, describe, expect, test } from "bun:test";
import { readFileSync } from "node:fs";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { last, ROOT } from "./load";
import { agree, click, connected, control, core, does, docks, draw, DryDocks, ids, isOff, LATER, named, noIcons, own, press, pressAll, redrawn, refuse, rows, said, sent, setUi, settle, show, start, store, submit, toasts, twice, view } from "./pages_core";

const quiet = { mark: "quiet", unseen: false, missing: false, hidden: false } as const;
const project = (id: string, name: string, more: object = {}) => ({ [id]: { project: id, name, folder: `/me/${name}`, repository: true, temporary: false, ...quiet, ...more } });
const session = (id: string, title: string, more: object = {}) => ({ [id]: { session: id, title, placement: "host", tabs: [], created: 1, unsent_comments: 0, ...quiet, ...more } });
const machine = (id: string, state: string) => ({ machine: id, name: "Studio", state, os: "macos", arch: "aarch64" });
const docked = (alias: string, method: string, more: object = {}, branch?: string) => ({ resource: { alias, method, source: `/me/${alias}`, ...(branch && { branch }) }, live: false, at: `/docks/checkout/${alias}`, ...more });
const dock = (id: string, name: string, resources: object[] = [], more: object = {}) => ({ dock: id, name, created: 1, resources, folder: `/docks/${name.toLowerCase()}`, ...more });
const CHECKOUT = dock("dock_checkout", "Checkout", [docked("app", "worktree", { live: true, warning: "It is live." }, "feature/pay"), docked("docs", "copy")], { project: "prj_3" });
const IDLE = dock("dock_idle", "Idle");
const FULL = { recipe: "recipe_full", name: "Full stack", description: "App and API", resources: [{ alias: "app", method: "worktree", branch: "main", source: "/me/app" }, { alias: "api", method: "copy", source: "/me/api" }] };
const SPACES = { here: machine("00000000000000a1", "here"), machines: [], order: [], recent: [], docks: [CHECKOUT, IDLE], recipes: [FULL] };
const NAVIGATION = { left_open: true, right_open: true, left_width: 280, right_width: 320, drawer_width: 400, drawer_pinned: false, sidebar: "projects", folded: [], sort: {} };
const CAN = [
  "changes.open", "dock.add_resource", "dock.create", "dock.list", "dock.recipe_delete", "dock.recipe_save", "dock.remove_resource", "file.reveal_outside", "project.add", "project.select",
  "session.close", "session.focus", "view.focus", "view.left_tab",
];
const SEEN: { [view: string]: any } = {
  desk: { atlas_open: false, left_tab: "sessions" },
  navigation: NAVIGATION,
  workspaces: SPACES,
  projects: { ...project("prj_1", "deckhand"), ...project("prj_2", "website", { used: 9 }), ...project("prj_3", "checkout", { dock: "dock_checkout" }), ...project("prj_4", "secret", { hidden: true }), ...project("prj_5@00000000000000a2", "far"), ...project("prj_6", "notes", { repository: false }) },
  sessions: { ...session("ses_1", "Session 1", { project: "prj_1" }), ...session("ses_3", "Payments", { project: "prj_3", unseen: true, used: 5 }), ...session("ses_4", "Older", { project: "prj_3", used: 2 }) },
  actions: { can: CAN },
};

const begin = (views: object = {}, ui: object = { dry_dock_open: true }, before = () => {}) =>
  start(DryDocks, { ...SEEN, ...views }, ui, () => {
    for (const type of ["dock.create", "dock.add_resource", "dock.remove_resource"] as const) core.on(type, () => ({ dock: "dock_new", project: "prj_9" }));
    core.on("dock.recipe_save", () => ({ recipe: "recipe_new" }));
    core.on("project.add", () => ({ project: "prj_8" }));
    core.on("changes.open", () => ({ tab: "tab_9", session: "ses_3" }));
    before();
  });
const spaces = (more: object) => show({ workspaces: { ...SPACES, ...more } });
const form = () => named("FormModal")[0];
const question = () => view.question.is_open();
/** The form as it was filled in from the template there is. */
const use = () => click("Use the template Full stack");
const typed = async (state: any, text: string) => (state.set_value(text), await settle());
const answer = async (command: any, said: any) => (core.finish(core.running(command), said), await show({}));
const of = (type: string) => sent.filter((one) => one.type === type);
const MADE = { dock: "dock_new", project: "prj_9" } as const;

describe("the Dry Docks", () => {
  beforeEach(() => begin());

  test("its file is over the window, and keeps the kit's rules with no exception", () => {
    const source = readFileSync(`${ROOT}panels/dry_dock/main.js`, "utf8");
    expect(JSON.parse(readFileSync(`${ROOT}panels/dry_dock/panel.json`, "utf8"))).toEqual({ slot: "overlays", order: 20 });
    expect([lint(source, "main.js"), source.includes("kit-lint-allow")]).toEqual([[], false]);
  });

  test("closed, nothing is drawn; the flag opens and closes it, and closing takes the flag back", async () => {
    expect(view.modal.is_open()).toBe(true);
    await press("docks-close");
    expect([view.modal.is_open(), store.getState().ui.dry_dock_open]).toEqual([false, false]);
    expect(draw().map(({ component, calls }) => [component, calls])).toEqual([["Stack", []]]);
    setUi({ dry_dock_open: true });
    await settle();
    expect(form()).toBeDefined();
    setUi({ dry_dock_open: false });
    await settle();
    expect([view.modal.is_open(), sent]).toEqual([false, []]);
  });

  test("closed, no change of the core's draws it: before it was open, and after", async () => {
    const still = async () => {
      const before = redrawn;
      await show({ projects: project("prj_1", "renamed"), sessions: {}, workspaces: { ...SPACES, docks: [] }, actions: { can: [] } });
      expect([redrawn - before, sent]).toEqual([0, []]);
    };
    await press("docks-close");
    await still();
    await begin({}, {});
    await still();
  });

  test("open, a change of the docks draws it once, and so does each of the others", async () => {
    for (const views of [{ workspaces: { ...SPACES, docks: [IDLE] } }, { projects: project("prj_1", "renamed") }, { sessions: {} }, { actions: { can: [] } }]) {
      const before = redrawn;
      await show(views);
      expect(redrawn).toBe(before + 1);
    }
  });

  test("not read yet, couldn't be read, none and not connected are four things", async () => {
    await begin({ workspaces: undefined, projects: undefined }, undefined, () => core.on("dock.list", () => refuse("not_now", "It is starting.")));
    expect([sent, said().includes("The docks couldn't be read: It is starting."), said().includes("The projects are not read yet.")]).toEqual([[{ type: "dock.list" }], true, true]);
    core.on("dock.list", () => ({ docks: [], recipes: [] }));
    await press("docks-retry");
    expect([said().includes("Not read yet."), said().includes("No Dry Docks yet.")]).toEqual([true, false]);
    await spaces({ docks: [] });
    expect(said()).toContain("No Dry Docks yet.");

    await begin({ workspaces: undefined }, { dry_dock_open: true, core: { state: "offline" } }, () => core.on("dock.list", () => ({ docks: [], recipes: [] })));
    expect([sent, said().includes("Not read yet.")]).toEqual([[], true]);
    await connected(true);
    expect(sent).toEqual([{ type: "dock.list" }]);
  });

  test("without a link the docks are there to look at, and a draft stays", async () => {
    await use();
    await connected(false);
    expect([last(form(), "submit_disabled"), said().includes("Not connected: your draft stays here."), isOff("save-template")]).toEqual([true, true, true]);
    await click("Checkout, 2 folders");
    expect(ids().filter((id) => !isOff(id))).toEqual(["docks-close", "duplicate-dock_checkout"]);
    await connected(true);
    await click("New Dry Dock");
    expect([view.name.value(), view.folders.length, last(form(), "submit_disabled")]).toEqual(["Full stack", 2, false]);
    await show({ actions: { can: ["dock.list"] } });
    expect([last(form(), "submit_disabled"), said().includes("Docks are made at the host itself.")]).toEqual([true, true]);
  });

  test("one with a draft stays when it is not wanted any more, with all that is in it", async () => {
    await use();
    setUi({ dry_dock_open: false });
    await settle();
    expect([view.modal.is_open(), question()]).toEqual([true, true]);
    expect(rows()).toEqual(expect.arrayContaining(["Checkout, 2 folders", "Use the template Full stack"]));
    await agree();
    expect([view.modal.is_open(), sent]).toEqual([false, []]);
  });

  test("is a dialog from edge to edge: the docks and the templates in a list, and beside it the form or the dock that is chosen", async () => {
    expect([form().args[0].args, last(form(), "width"), form().calls.some(({ name }) => name === "frameless")]).toEqual([["modal"], 960, true]);
    const heading = () => named("Text").filter((one) => last(one, "size") === "lg").map((one) => one.args[0]);
    expect(rows().slice(0, 4)).toEqual(["New Dry Dock", "Checkout, 2 folders", "Idle, 0 folders", "Use the template Full stack"]);
    expect([heading(), control("open-dock_checkout")]).toEqual([["New Dry Dock"], undefined]);
    await click("Checkout, 2 folders");
    expect([heading(), control("create-dock"), last(form(), "submit_disabled")]).toEqual([["Checkout"], undefined, true]); // Enter makes none from here
    await typed(view.find, "stack");
    expect([rows(), said().includes("No matching docks.")]).toEqual([["New Dry Dock", "Use the template Full stack"], true]);
    await spaces({ docks: [IDLE] }); // it is gone, by the CLI
    expect(heading()).toEqual(["New Dry Dock"]);
  });

  test("the way out asks about a draft, which stays while the docks are looked at", async () => {
    await use();
    await click("Checkout, 2 folders");
    await click("New Dry Dock");
    expect([view.name.value(), view.folders.length]).toEqual(["Full stack", 2]);
    await press("docks-close");
    expect([view.modal.is_open(), question()]).toEqual([true, true]);
    await agree();
    expect(view.modal.is_open()).toBe(false);
  });

  test("the core's own action opens it, and closing tells the core", async () => {
    await begin({}, {});
    expect(view.modal.is_open()).toBe(false);
    await show({ navigation: { ...NAVIGATION, focus: "dry_dock" } });
    expect(view.modal.is_open()).toBe(true);
    expect(await press("docks-close")).toEqual([{ type: "view.focus", widget: "" }]);
    expect(view.modal.is_open()).toBe(false);
  });

  test("closing after core ack does not reopen while view.focus is in flight", async () => {
    await begin({}, { dry_dock_open: true, dry_dock_pending: true }, () => core.on("view.focus", () => LATER));
    await press("docks-close"); // before the core told of the focus
    await show({ navigation: { ...NAVIGATION, focus: "dry_dock" } });
    expect([view.modal.is_open(), sent]).toEqual([false, [{ type: "view.focus", widget: "" }]]);
    await answer("view.focus", {});
  });

  test("each dock says what it is up to, and what is in it", async () => {
    expect(named("StatusPill").map((one) => one.args)).toEqual([["accent", "Unread"], ["neutral", "Not open"]]);
    await click("Checkout, 2 folders");
    expect(said()).toEqual(expect.arrayContaining(["app/", "feature/pay", "It is live.", "/me/docs", "Payments", "/docks/checkout"]));
    await show({ sessions: { ...session("ses_1", "Quiet", { project: "prj_3" }), ...session("ses_2", "Asks", { project: "prj_3", mark: "waiting" }) } });
    expect(named("StatusPill")[0].args).toEqual(["warning", "Waiting"]);
    await show({ sessions: null });
    expect(named("StatusPill")[0].args).toEqual(["neutral", "Not read yet"]);
  });

  test("its actions: open, stop, changes, discard", async () => {
    await click("Checkout, 2 folders");
    expect(await press("stop-dock_checkout-ses_4")).toEqual([{ type: "session.close", session: "ses_4" }]);
    expect(await press("remove-dock_checkout-docs")).toEqual([{ type: "dock.remove_resource", dock: "dock_checkout", alias: "docs" }]);
    expect(await press("reveal-dock_checkout")).toEqual([{ type: "file.reveal_outside", path: "/docks/checkout" }]);
    expect(control("changes-dock_checkout-docs")).toBeUndefined(); // a copy has no history to compare with
  });

  test.each([
    ["Checkout, 2 folders", "open-dock_checkout", [{ type: "project.select", project: "prj_3" }, { type: "session.focus", session: "ses_3" }], undefined],
    ["Idle, 0 folders", "open-dock_idle", [{ type: "project.add", what: { kind: "dock", dock: "dock_idle" } }], true], // no project yet, and so no session
    ["Checkout, 2 folders", "changes-dock_checkout-app", [{ type: "changes.open", session: "ses_3", path: "/docks/checkout/app" }, { type: "session.focus", session: "ses_3" }], undefined],
  ])("with a draft, in %s %s does nothing until the draft is let go", async (name, id, expected, menu) => {
    await click(name);
    expect([await press(id), view.modal.is_open(), store.getState().ui.new_menu_open]).toEqual([expected, false, menu]);

    await begin();
    await use();
    await click(name);
    expect([await press(id), store.getState().ui.new_menu_open, view.modal.is_open(), question()]).toEqual([[], undefined, true, true]);
    view.question.close(); // "Keep editing"
    await settle();
    expect([sent, view.modal.is_open(), view.name.value()]).toEqual([[], true, "Full stack"]);
    await press(id);
    await agree();
    expect([sent, store.getState().ui.new_menu_open, view.modal.is_open()]).toEqual([expected, menu, false]);
  });

  test("a dock that can't be opened leads nowhere", async () => {
    core.on("project.select", () => refuse("not_found", "It is gone."));
    await click("Checkout, 2 folders");
    expect([await press("open-dock_checkout"), toasts, store.getState().ui.new_menu_open]).toEqual([[{ type: "project.select", project: "prj_3" }], ["It is gone."], undefined]);
  });

  test("each button is held until its command is answered", async () => {
    core.on("dock.remove_resource", () => LATER);
    await click("Checkout, 2 folders");
    await press("remove-dock_checkout-docs");
    expect([isOff("remove-dock_checkout-docs"), isOff("remove-dock_checkout-app")]).toEqual([true, false]);
    await answer("dock.remove_resource", refuse("no_access", "It has work that isn't committed."));
    expect([isOff("remove-dock_checkout-docs"), toasts]).toEqual([false, ["It has work that isn't committed."]]);
  });

  /** Fills in one more folder of the dock that is shown, and sends it. */
  const add = async (alias: string, id = "dock_checkout", method = "copy") => {
    await press(`add-${id}`);
    const draft = view.adding;
    draft.method = method;
    draft.alias.set_value(alias);
    draft.source.set_value(`/me/${alias}`);
    await press(`add-folder-${id}`);
    return draft;
  };

  test("a folder is added to one that is there", async () => {
    await click("Checkout, 2 folders");
    await press("add-dock_checkout");
    expect(isOff("add-folder-dock_checkout")).toBe(true);
    own.folder = "/me/Other files";
    await press(`browse-${view.adding.id}`);
    expect([view.adding.source.value(), view.adding.alias.value()]).toEqual(["/me/Other files", "Other-files"]); // named after it
    view.adding.alias.set_value("APP");
    own.folder = "/me/other";
    await press(`browse-${view.adding.id}`);
    expect([view.adding.alias.value(), said().includes("There is a folder APP already.")]).toEqual(["APP", true]); // unless it has a name
    await typed(view.adding.alias, "other");
    expect(await press("add-folder-dock_checkout")).toEqual([{ type: "dock.add_resource", dock: "dock_checkout", resource: { alias: "other", method: "copy", source: "/me/other" } }]);
    expect(view.adding).toBeNull();
  });

  test("switching docks or using a template leaves a partial addition until discard", async () => {
    await click("Checkout, 2 folders");
    await press("add-dock_checkout");
    await typed(view.adding.alias, "work");
    for (const switchTo of [() => click("Idle, 0 folders"), use]) {
      await switchTo();
      expect([question(), view.modal.dirty]).toEqual([true, true]);
      view.question.close();
      await settle();
      expect([view.opened, view.adding.alias.value()]).toEqual(["dock_checkout", "work"]);
    }
    await use();
    await agree();
    expect([view.modal.is_open(), view.name.value(), view.adding]).toEqual([true, "Full stack", null]);
  });

  test("a live folder is asked about, and its draft ends when it is there", async () => {
    core.on("dock.add_resource", () => LATER); // Deckhand's own prompt is up
    await click("Checkout, 2 folders");
    const draft = await add("live", "dock_checkout", "symlink");
    expect([view.adding === draft, view.modal.dirty, isOff("add-folder-dock_checkout")]).toEqual([true, true, true]);
    await answer("dock.add_resource", refuse("declined"));
    expect([view.adding === draft, isOff("add-folder-dock_checkout"), toasts]).toEqual([true, false, []]); // the user said no
    await press("add-folder-dock_checkout");
    await answer("dock.add_resource", MADE);
    expect([view.adding, view.modal.dirty, draft.alias.released]).toEqual([null, false, true]);
  });

  test("a folder that is there ends its own draft only", async () => {
    core.on("dock.add_resource", () => LATER);
    await click("Checkout, 2 folders");
    await add("next");
    const draft = view.adding;
    await typed(draft.alias, "later"); // it was sent, and is another folder by the time that is there
    await answer("dock.add_resource", MADE);
    expect([view.adding === draft, draft.alias.value(), view.modal.dirty]).toEqual([true, "later", true]);
    await press("add-folder-dock_checkout");
    await press(`drop-${draft.id}`); // left out before the answer
    await press("add-dock_checkout");
    const other = view.adding;
    await typed(other.alias, "later");
    await answer("dock.add_resource", MADE);
    expect([view.adding === other, other.alias.released]).toEqual([true, false]);
  });

  test("a late answer about one folder leaves the draft of another alone", async () => {
    core.on("dock.add_resource", () => LATER);
    await click("Checkout, 2 folders");
    const first = await add("first");
    await click("Idle, 0 folders"); // before the core answered
    expect(question()).toBe(true);
    await agree();
    await press("add-dock_idle");
    const second = view.adding;
    second.alias.set_value("second");
    second.source.set_value("/me/second");
    await answer("dock.add_resource", MADE);
    expect(of("dock.add_resource").map(({ dock, resource }) => [dock, resource.alias])).toEqual([["dock_checkout", "first"]]);
    expect([first.alias.released, view.adding === second, second.alias.released, second.source.value(), view.modal.dirty]).toEqual([true, true, false, "/me/second", true]);
  });

  test("a new one is made of a name and folders, and only then", async () => {
    core.on("dock.create", () => LATER);
    const disabled = () => last(form(), "submit_disabled");
    expect(disabled()).toBe(true);
    await typed(view.name, "Search ");
    expect([disabled(), said().includes("Add at least one folder.")]).toEqual([true, true]);
    expect(rows().filter((label) => label.startsWith("Add "))).toEqual(["Add deckhand", "Add website", "Add notes"]); // one with a session first; none that is a dock, hidden or elsewhere
    await click("Add website");
    await click("Add notes");
    expect(rows()).not.toContain("Add website"); // it is in there
    await press("other-folder");
    expect(disabled()).toBe(true);
    const [, , third] = view.folders;
    third.alias.set_value("lib");
    third.source.set_value("~/lib");
    const pick = (id: number, index: number) => does(last(named("SegmentedControl").find((one) => one.args[0] === `method-${id}`), "on_select"), index);
    await pick(third.id, 2);
    await typed(view.folders[0].branch, "feature/search");
    expect([disabled(), view.modal.dirty]).toEqual([false, true]);
    await submit();
    expect(last(form(), "submitting")).toBe(true);
    await does(last(form(), "on_submit")); // twice is once
    expect(of("dock.create")).toEqual([
      { type: "dock.create", name: "Search", open: true, resources: [{ alias: "website", method: "worktree", source: "/me/website", branch: "feature/search" }, { alias: "notes", method: "copy", source: "/me/notes" }, { alias: "lib", method: "symlink", source: "~/lib" }] },
    ]);
    await answer("dock.create", MADE);
    expect([view.modal.is_open(), toasts, sent.at(-1)]).toEqual([false, ["Search is ready"], { type: "view.left_tab", tab: "sessions", keep_layout: true }]);
  });

  test("a new one that isn't all that was asked for says so", async () => {
    core.on("dock.create", () => ({ dock: "dock_new", missing: ["lint", "docs"] }));
    await use();
    await submit();
    expect(toasts).toEqual(["Full stack is ready", "It could not be opened as a project. These tools of its template are not here: lint, docs."]);
  });

  test("a template fills the form, and is kept and deleted", async () => {
    await use();
    expect([view.name.value(), ...view.folders.map((one: any) => one.alias.value())]).toEqual(["Full stack", "app", "api"]);
    expect(await press("save-template")).toEqual([{ type: "dock.recipe_save", name: "Full stack", description: "App and API", resources: FULL.resources }]);
    expect(toasts).toEqual(["Saved the template Full stack"]);
    expect(await press("forget-recipe_full")).toEqual([{ type: "dock.recipe_delete", recipe: "recipe_full" }]);
    await click("Checkout, 2 folders");
    expect(await press("template-dock_checkout")).toEqual([{ type: "dock.recipe_save", name: "Checkout", resources: CHECKOUT.resources.map((one: any) => one.resource) }]);
    await press("duplicate-dock_checkout");
    expect([question(), view.name.value()]).toEqual([true, "Full stack"]);
    await agree();
    expect([view.opened, view.name.value(), view.folders[0].branch.value()]).toEqual(["", "Checkout copy", "feature/pay"]);
  });

  test("a template that is gone is not what the new dock is from, whoever deleted it", async () => {
    core.on("dock.create", () => refuse("not_now"));
    const from = async () => (await submit())[0].recipe;
    await use();
    core.on("dock.recipe_delete", () => refuse("busy"));
    await press("forget-recipe_full");
    expect(await from()).toBe("recipe_full");
    core.on("dock.recipe_delete", () => ({}));
    await press("forget-recipe_full");
    expect([view.name.value(), view.folders.length, await from()]).toEqual(["Full stack", 2, undefined]); // the draft stays
    await use();
    await agree();
    await spaces({ recipes: [] }); // by the CLI
    expect(await from()).toBeUndefined();
  });

  test("one the core refuses keeps its draft; one it asks about ends when it is there", async () => {
    await use();
    core.on("dock.create", () => refuse("not_found", "no such folder"));
    await submit();
    expect([view.modal.is_open(), view.name.value(), toasts, last(form(), "submitting")]).toEqual([true, "Full stack", ["no such folder"], false]);
    core.on("dock.create", () => LATER);
    await submit();
    expect([view.modal.is_open(), last(form(), "submitting"), toasts.length]).toEqual([true, true, 1]);
    await answer("dock.create", MADE);
    expect([view.modal.is_open(), toasts.at(-1)]).toEqual([false, "Full stack is ready"]);
  });

  test("a question about the draft goes with it, when the dock is there after all", async () => {
    core.on("dock.create", () => LATER);
    await use();
    await submit();
    await click("Checkout, 2 folders");
    await press("open-dock_checkout");
    expect(question()).toBe(true);
    await answer("dock.create", MADE);
    expect([view.modal.is_open(), question(), of("project.select")]).toEqual([false, false, []]);
  });

  test("an answer to what was sent takes nothing that was typed since", async () => {
    core.on("dock.create", () => LATER);
    await use();
    await submit();
    await typed(view.name, "Another");
    await answer("dock.create", MADE);
    expect([view.modal.is_open(), view.name.value(), view.folders.length, last(form(), "submitting"), toasts]).toEqual([true, "Another", 2, false, ["Full stack is ready"]]);
    // a folder for another dock is typed meanwhile: the form goes, and that stays
    await submit();
    await click("Idle, 0 folders");
    await press("add-dock_idle");
    await typed(view.adding.source, "/me/api");
    await answer("dock.create", MADE);
    expect([view.modal.is_open(), view.name.value(), view.adding.source.value(), view.modal.dirty]).toEqual([true, "", "/me/api", true]);
    // it was closed, and opened for another one
    await begin({}, undefined, () => core.on("dock.create", () => LATER));
    await use();
    await submit();
    await press("docks-close");
    await agree();
    setUi({ dry_dock_open: true });
    await settle();
    await typed(view.name, "Mine");
    await answer("dock.create", refuse("not_found", "no such folder"));
    expect([view.modal.is_open(), view.name.value(), last(form(), "submitting"), toasts]).toEqual([true, "Mine", false, ["no such folder"]]);
    // that one is sent, too, before the first is answered: it still waits for its own answer
    await use();
    await agree();
    await submit();
    const first = core.running("dock.create");
    await press("docks-close");
    await agree();
    setUi({ dry_dock_open: true });
    await settle();
    await use();
    await submit();
    core.finish(first, refuse("busy"));
    await show({});
    expect(last(form(), "submitting")).toBe(true);
  });

  test("closing lets go of the draft and its fields", async () => {
    await use();
    const fields = view.folders.flatMap((one: any) => [one.alias, one.source, one.branch]);
    view.modal.dismiss(); // Escape
    await settle();
    expect(fields.every((state: any) => state.released)).toBe(true);
    expect([view.folders, view.name.value(), view.recipe]).toEqual([[], "", null]);
  });

  test("a folder's rules are the core's", () => {
    const { aliasOf, folderProblem, METHODS, setupProblems } = docks;
    expect(METHODS).toEqual(["worktree", "copy", "symlink"]);
    const fine = { alias: "app", method: "worktree", source: "/me/app", branch: "feature/x" };
    expect(folderProblem(fine, [])).toBe("");
    for (const wrong of [
      { alias: "" }, { alias: "a b" }, { alias: "a/b" }, { alias: ".git" }, { alias: "-x" }, { alias: "a..b" }, { alias: "a".repeat(65) }, { alias: "App" }, { source: "me/app" }, { source: "" }, { source: "~ada/app" },
      { branch: "a b" }, { branch: "-x" }, { branch: "/x" }, { branch: "x/" }, { branch: "x.lock" }, { branch: "a..b" }, { branch: "a@{b" }, { branch: "a~1" },
    ]) expect([wrong, folderProblem({ ...fine, ...wrong }, (wrong as any).alias === "App" ? ["app"] : []) !== ""]).toEqual([wrong, true]);
    expect(folderProblem({ ...fine, method: "copy", branch: "a b" }, [])).toBe(""); // it has none
    for (const name of ["my app", "../x", "...", "é", "a..b"]) expect([name, folderProblem({ ...fine, alias: aliasOf(name) }, [])]).toEqual([name, ""]);
    for (const name of ["", "a/b", "<b>", "x".repeat(121)]) expect(setupProblems(name, [fine]).hint).not.toBe("");
    expect(setupProblems("Fine", [fine])).toEqual({ hint: "", problems: [""] });
  });

  test("a dock of another machine cannot be edited locally or opened while offline", async () => {
    const FAR_DOCK = dock("dock_far@00000000000000a2", "Far", [docked("app", "worktree", { at: undefined })], { folder: undefined, project: "prj_9@00000000000000a2" });
    const FAR_RECIPE = { recipe: "recipe_far@00000000000000a2", name: "Far template", resources: [{ alias: "app", method: "copy", source: "/remote/app" }] };
    await begin({ workspaces: { ...SPACES, machines: [machine("00000000000000a2", "offline")], docks: [FAR_DOCK], recipes: [FULL, FAR_RECIPE] } });
    await click("Far, 1 folder");
    expect([
      "add-dock_far@00000000000000a2",
      "remove-dock_far@00000000000000a2-app",
      "duplicate-dock_far@00000000000000a2",
      "template-dock_far@00000000000000a2",
      "reveal-dock_far@00000000000000a2",
      "open-dock_far@00000000000000a2",
      "forget-recipe_far@00000000000000a2",
    ].every(isOff)).toBe(true);
    expect(said()).toContain("Offline");
  });

  test("whatever is pressed is a command the protocol has, and no two controls or states are one", async () => {
    const looks: [() => Promise<void>, string[]][] = [
      [async () => (await begin(), await use()), ["dock.create", "dock.recipe_delete", "dock.recipe_save"]],
      [async () => (await begin(), await click("Checkout, 2 folders"), await press("add-dock_checkout")), ["changes.open", "dock.recipe_delete", "dock.recipe_save", "dock.remove_resource", "file.reveal_outside", "project.select", "session.close", "session.focus"]],
    ];
    for (const [look, commands] of looks) {
      const { types } = await pressAll(async () => {
        await look();
        expect([twice(), noIcons(), sent]).toEqual([[], [], []]);
      });
      types.delete("view.left_tab");
      expect([...types].sort()).toEqual(commands);
    }
  });
});

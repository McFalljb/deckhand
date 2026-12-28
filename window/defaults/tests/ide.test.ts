// The IDE drawer. (What draws them: ide.ts.)
import { afterAll, beforeAll, beforeEach, describe, expect, test } from "bun:test";
import { lint } from "../../../scripts/check-ui-kit.mjs";
import { all, type Drawn, last, made } from "./load";
import { answers, change, changesTab, core, done, panes, sessions, tree, begin, board, button, CHANGED, changeGroups, chosen, COMMANDS, copied, cx, draw, FILES, folderOf, follow, gitLooks, gits, gitSays, goOnClock, Ide, keyboard, look, type Look, looks, mountedOnce, named, NOTHING, notified, now, of, Ops, pass, pathsToType, poll, press, PROJECT, ran, read, replaces, REPO, repoRoot, rig, row, SCRIPTS, sent, SESSIONS, settle, setUi, show, start, state, stopClock, store, ticks, timers, titles, toasts, typed, uncommitted, view, VIEWS } from "./ide";
import { refuse } from "./core";
beforeAll(stopClock);
afterAll(goOnClock);
beforeEach(begin);

describe("the panels' files", () => {
  test("each names its slot, which the layout has", () => {
    expect(JSON.parse(read("panels/ide/panel.json"))).toEqual({ slot: "ide", order: 0 });
    expect(JSON.parse(read("panels/overlays/panel.json"))).toEqual({ slot: "overlays", order: 0 });
    const layout = JSON.parse(read("layouts/main.json"));
    expect(JSON.stringify(layout.root)).toContain('{"slot":"ide","when":"ui.ide_open"');
    expect(layout.layers.at(-1)).toEqual({ slot: "overlays" });
  });

  test("the scripts keep to the kit, with no exception", () => {
    for (const script of SCRIPTS) {
      expect([script, lint(read(`panels/${script}`), script)]).toEqual([script, []]);
      expect(read(`panels/${script}`)).not.toContain("kit-lint-allow");
    }
  });

  test("every command they name is a v2 command or belongs to the window", () => {
    const names = SCRIPTS.flatMap((script) => [...read(`panels/${script}`).matchAll(/\btype: "([\w.]+)"/g)].map(([, type]) => type));
    expect(new Set(names).size).toBeGreaterThan(25);
    const looked = ["search", "files", "symbols", "git_state", "git_branches", "git_name", "git_log", "git_commit"]; // `look`'s, which are no commands
    expect(names.filter((type) => !COMMANDS.includes(type) && type !== "save_and_rename" && !looked.includes(type))).toEqual([]);
  });
});

describe("the explorer", () => {
  const open = async (views: any = VIEWS) => {
    await start(Ide, { ide_open: true, ide_tab: "explorer" }, views);
    await settle();
  };

  test("the header names the checkout, closes, and has the tab `ui` says", async () => {
    await open();
    expect(named("Text", "deckhand")).toHaveLength(1);
    expect(last(button("ide-checkout"), "label")).toBe("main");
    const tabs = () => named("Tabs", "ide-tabs")[0];
    expect(tabs().args[1]).toEqual(["Explorer", "Changes 3", "History", "Search"]);
    last(tabs(), "on_select")(3, cx);
    expect([store.getState().ui.ide_tab, last(tabs(), "index")]).toEqual(["search", 3]);
    const resize = (width: number) => last(draw()[0], "on_size_change")({ width, height: 480 }, cx);
    resize(200); // narrower than the saved width
    expect(last(button("ide-view-search"), "selected")).toBe(true);
    press("ide-view-history");
    resize(300);
    expect([store.getState().ui.ide_tab, last(tabs(), "index")]).toEqual(["history", 2]);
    press("ide-close");
    expect(store.getState().ui.ide_open).toBe(false);
  });

  test("git's word is on the files, and on the folders they are in, by their path from the repository", async () => {
    for (const root of [REPO, `${REPO}/src`]) {
      answers["file.list"] = ({ path }) => ({ path, git_pending: false, entries: path === REPO ? [{ name: "src", kind: "folder" }, { name: "new.md", kind: "file" }] : [{ name: "a.rs", kind: "file" }, { name: "same.rs", kind: "file" }] });
      await open({ ...VIEWS, file_tree: { ...FILES, root, checkouts: [] } });
      const marks = named("TreeRow").map((one) => [one.args[1], last(one, "letter"), last(one, "ink"), one.calls.some((call) => call.name === "dot")]);
      expect(marks).toEqual(root === REPO ? [["src", undefined, "warning", true], ["new.md", "?", "success", false]] : [["a.rs", "M", "warning", false], ["same.rs", undefined, undefined, false]]);
    }
  });

  test("says what there is when there are no files to draw", async () => {
    answers["file.list"] = () => new Promise(() => {});
    await open();
    expect(titles()).toEqual(["Reading the files…"]);
    show(NOTHING);
    await settle();
    expect(titles()).toEqual(["No project is open"]);
    press("ide-add");
    expect(store.getState().ui.new_menu_open).toBe(true);
  });
});

describe("the outline", () => {

  const on = (active: number) => ({ ...VIEWS, desk: { ...VIEWS.desk, tab: `tab_${active}` } });
  const symbol = (name: string, line: number, depth = 0) => ({ name, kind: "fn", line, column: 4, depth });
  const say = async (said: any) => (looks.at(-1)!.say(said), await settle());
  const list = () => named("RowList")[0]?.args[0];
  const open = async (active_tab = 41, ui: any = {}) => {
    await start(Ide, { ide_open: true, ide_tab: "tree", ...ui }, on(active_tab));
    await settle();
  };

  test("lists the symbols of the file on screen and marks the one the cursor is in", async () => {
    await open();
    expect(looks.map((one) => one.request)).toEqual([{ type: "symbols", tab: 41 }]);
    expect(list()).toBeUndefined(); // nothing for a file that has none, or not yet
    await say({ symbols: [symbol("Thing", 3), symbol("new", 9, 1)], at: 1 });
    expect([list().rows, list().chosen]).toEqual([[{ id: "0", label: "Thing" }, { id: "1", label: "new", depth: 1 }], "1"]);
    await say({ at: 0 });
    expect(list().chosen).toBe("0");
    await say({ at: null });
    expect(list().chosen).toBeNull();
    last(named("RowList")[0], "on_open")("1", false, cx);
    expect(sent.at(-1)).toEqual({ type: "doc.goto", tab: "tab_41", line: 9, column: 4 });
  });

  test("goes with the file on screen: an older one says nothing more, and a row of it goes nowhere", async () => {
    await open();
    const first = looks.at(-1)!;
    await say({ symbols: Array.from({ length: 2000 }, (_, i) => symbol(`f${i}`, i + 1)), at: null });
    expect(list().rows).toHaveLength(2000);
    show(on(42));
    await settle();
    expect([first.stopped, looks.at(-1)!.request.tab, list().rows.length]).toEqual([true, 42, 2000]);
    sent.length = 0;
    last(named("RowList")[0], "on_open")("5", false, cx);
    expect(sent.filter((one) => one.type === "doc.goto" || one.type === "doc.scroll")).toEqual([]);
    await say({ symbols: [symbol("Install", 12)], at: null });
    last(named("RowList")[0], "on_open")("0", false, cx);
    expect(sent.at(-1)).toEqual({ type: "doc.scroll", tab: "tab_42", line: 12 });
    // a terminal has none, and while the drawer shows its changes nothing is followed
    show(on(70));
    await settle();
    expect([list(), looks.at(-1)!.stopped, looks.length]).toEqual([undefined, true, 2]);
    show(on(41));
    setUi({ ide_tab: "changes" });
    await settle();
    expect(looks).toHaveLength(2);
    setUi({ ide_tab: "tree" });
    await settle();
    expect(looks.at(-1)!.request.tab).toBe(41);
  });

  test("folds, and stays so", async () => {
    await open();
    await say({ symbols: [symbol("a", 1)], at: 0 });
    press("outline-fold");
    expect([list(), button("outline-fold").args[1]]).toEqual([undefined, "chevron-right"]);
    setUi({ ide_open: false });
    await settle();
    setUi({ ide_open: true });
    await settle();
    await say({ symbols: [symbol("a", 1)], at: 0 });
    expect(list()).toBeUndefined();
    press("outline-fold");
    expect(list().rows).toHaveLength(1);
  });
});

describe("the explorer's tree", () => {
  // the core streams a tree for its Files tab alone, and that tab puts the project's files in the session's place
  const DESK = { ...VIEWS.desk, left_tab: "sessions", session: "ses_7" };
  const BESIDE = { ...VIEWS, desk: DESK };
  const DIRS: Record<string, any[]> = {
    [REPO]: [{ name: "src", kind: "folder" }, { name: "README.md", kind: "file" }, { name: "out.log", kind: "file", git: "ignored" }],
    [`${REPO}/src`]: [{ name: "core", kind: "folder" }, { name: "main.rs", kind: "file" }],
    [`${REPO}/src/core`]: [{ name: "a.odin", kind: "file" }],
    "/work/site": [{ name: "index.html", kind: "file" }],
  };
  const open = async (views: any = BESIDE) => {
    answers["file.list"] = ({ path }) => DIRS[path] ? { path, git_pending: false, entries: DIRS[path] } : refuse("not_now", "no such folder");
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    await start(Ide, { ide_open: true, ide_tab: "tree" }, views);
    await settle();
  };
  const listed = () => named("TreeRow").map((one) => one.args[1]).filter(Boolean);
  const click = async (name: string) => (last(named("TreeRow").find((one) => one.args[1] === name), "on_click")({ modifiers: {}, click_count: 1 }, cx), settle());
  const filter = (text: string) => view.explorer.filter.set_value(text);

  test("lists the folders itself, and leaves the core's left tab as it is", async () => {
    await open();
    expect(sent[0]).toEqual({ type: "file.list", path: REPO, ignored: true });
    expect(listed()).toEqual(["src", "README.md", "out.log"]);
    await click("src");
    await click("core");
    expect(listed()).toEqual(["src", "core", "a.odin", "main.rs", "README.md", "out.log"]);
    await click("README.md");
    expect(sent.at(-1)).toEqual({ type: "file.open", path: `${REPO}/README.md`, preview: true });
    await click("src");
    expect(listed()).toEqual(["src", "README.md", "out.log"]);
    await click("src"); // what was open in it is closed too
    press("files-collapse");
    expect(listed()).toHaveLength(3);
    expect(["view.left_tab", "file_tree.expand", "file_tree.collapse_all", "file_tree.page"].flatMap(of)).toEqual([]);
    // the tab leads back to this one, not to the name that turns the core's on
    last(named("Tabs", "ide-tabs")[0], "on_select")(0, cx);
    expect(store.getState().ui.ide_tab).toBe("tree");
  });

  test("the second of two clicks waits for what the first one opened", async () => {
    await open();
    const waiting: ((said: any) => void)[] = [];
    answers["file.open"] = () => new Promise((done) => waiting.push(done));
    const row = named("TreeRow").find((one) => one.args[1] === "README.md");
    for (const click_count of [1, 2]) last(row, "on_click")({ modifiers: {}, click_count }, cx);
    await settle();
    const path = `${REPO}/README.md`;
    expect(of("file.open")).toEqual([{ type: "file.open", path, preview: true }]);
    waiting[0]({ tab: "tab_41", session: "ses_7" });
    await settle();
    expect(of("file.open")).toEqual([{ type: "file.open", path, preview: true }, { type: "file.open", path }]);
    waiting[1]({ tab: "tab_41", session: "ses_7" });
    await settle();
  });

  test("a partly readable folder stays open and says what went wrong", async () => {
    await open();
    answers["file.list"] = ({ path }) => ({ path, git_pending: false, entries: DIRS[path], problem: "Some names could not be read" });
    await click("src");
    expect(listed()).toContain("main.rs");
    expect(toasts.at(-1)).toEqual(["src: Some names could not be read", "warning"]);
  });

  test("a folder that cannot be read stays shut, and says why", async () => {
    await open();
    answers["file.list"] = () => (refuse("not_now", "Can't open: permission denied"));
    await click("src");
    expect([toasts.at(-1), last(named("TreeRow").find((one) => one.args[1] === "src"), "folder")]).toEqual([["src: Can't open: permission denied", "warning"], false]);
  });

  test("asks for the open folders again, and at once after a change of its own", async () => {
    await open();
    sent.length = 0;
    view.explorer.asked("refresh");
    await settle();
    expect(of("file.list")).toEqual([{ type: "file.list", path: REPO, ignored: true }]);
    expect(listed()).toHaveLength(3);
    sent.length = 0;
    press("files-new-folder");
    await settle();
    view.explorer.name.set_value("lib");
    view.explorer.name.fire("submit");
    await settle();
    expect(sent.map((one) => one.type).slice(0, 2)).toEqual(["file.create_folder", "file.list"]);
  });

  test("the filter finds files in all of the checkout, and an older answer is dropped", async () => {
    await open();
    const waiting: ((said: any) => void)[] = [];
    answers["file.find"] = () => new Promise((done) => waiting.push(done));
    filter("a");
    await typed();
    filter("a.od");
    await typed();
    expect([of("file.find").map(({ root, query }) => [root, query]), titles(), of("file_tree.filter")]).toEqual([[[REPO, "a"], [REPO, "a.od"]], ["Reading the files…"], []]);
    waiting[1]({ root: REPO, loading: false, paths: ["src/core/a.odin"], more: 1 });
    waiting[0]({ root: REPO, loading: false, more: 0, paths: ["README.md"] });
    await settle();
    expect([listed(), named("TreeRow", "file-more").length]).toEqual([["a.odin"], 1]);
    expect(last(named("TreeRow")[0], "note")).toBe("src/core");
    // a cold index is asked again
    filter("zzz");
    await typed();
    waiting[2]({ root: REPO, loading: true, paths: [], more: 0 });
    await settle();
    await typed();
    waiting[3]({ root: REPO, loading: false, more: 0, paths: [] });
    await settle();
    expect(titles()).toEqual(["No file matches “zzz”"]);
    filter("");
    await typed();
    expect(listed()).toHaveLength(3);
  });

  test("while the core reads the files they are asked for again by one timer, and not beside it", async () => {
    await open();
    timers.clear();
    const waiting: ((said: any) => void)[] = [];
    answers["file.find"] = () => new Promise((done) => waiting.push(done));
    const reading = async (at: number) => (waiting[at]({ root: REPO, loading: true, paths: [], more: 0 }), settle());
    const tick = async () => (poll(), settle());
    filter("a");
    await typed();
    await reading(0);
    expect(timers.size).toBe(1);
    for (const _ of ["4s", "8s"]) await tick();
    expect([of("file.find").length, timers.size]).toEqual([1, 1]);
    // two that were sent before either was answered leave one timer
    await typed();
    await tick();
    expect(of("file.find")).toHaveLength(3);
    await reading(1);
    await reading(2);
    expect(timers.size).toBe(1);
    // other words, and another checkout, end the wait for the ones before
    const [old] = timers;
    filter("b");
    for (const run of [...timers]) if (run !== old) timers.delete(run) && run();
    await settle();
    expect([timers.has(old), of("file.find").at(-1).query]).toEqual([false, "b"]);
    await reading(3);
    expect(timers.size).toBe(1);
    show({ file_tree: { ...BESIDE.file_tree, root: "/work/site", checkouts: [tree("/work/site", "gh-pages")] } });
    await settle();
    expect([timers.size, of("file.find").at(-1).root]).toEqual([0, "/work/site"]);
  });

  test("files that changed are read again at once, and not while the drawer is shut", async () => {
    await open();
    for (const [n, ide_open, read] of [[1, true, true], [1, true, false], [2, false, false]] as const) {
      sent.length = 0;
      rig.now = now + 4000;
      setUi({ files_touched: n, ide_open });
      await settle();
      expect([n, of("file.list").length > 0]).toEqual([n, read]);
    }
  });

  // each `list_dir` has the core read a folder and ask git about it, on the one thread it does everything on
  test("a storm of changes is a handful of readings, one at a time with a rest between them, and the last state shows", async () => {
    await open();
    const folders = Array.from({ length: 10 }, (_, i) => `d${i}`);
    let [files, going, most] = [0, 0, 0];
    const waves: { from: number; to: number }[] = [];
    answers["file.list"] = ({ path }) => {
      if (going++ === 0) waves.push({ from: now, to: NaN });
      most = Math.max(most, going);
      const entries = path === REPO ? folders.map((name) => ({ name, kind: "folder" })) : [{ name: `f${files}`, kind: "file" }];
      return new Promise((done) => cx.timer.after(200, () => (--going === 0 && (waves.at(-1)!.to = now), done({ path, git_pending: false, entries }))));
    };
    for (const name of folders) view.explorer.tree.open.add(`${REPO}/${name}`);
    view.explorer.asked("refresh");
    await pass(4000);
    waves.length = most = 0;
    for (files = 1; files <= 2000; files++) {
      if (files % 40 === 0) await pass(60); // 3 s of it
      setUi({ files_touched: files });
    }
    const last = --files;
    await pass(2000);
    expect(waves.length).toBeGreaterThan(1);
    expect([waves.length <= 6, most]).toEqual([true, 11]);
    for (const [i, { from }] of waves.entries()) if (i > 0) expect(from - waves[i - 1].to).toBeGreaterThanOrEqual(500);
    expect(listed().filter((name) => name === `f${last}`)).toHaveLength(10);
  });

  test("what the user asks for while a reading is under way is one more after it, without the rest", async () => {
    await open();
    const waiting: (() => void)[] = [];
    answers["file.list"] = ({ path }) => new Promise((done) => waiting.push(() => done({ path, git_pending: false, entries: [{ name: `n${waiting.length}`, kind: "file" }] })));
    sent.length = 0;
    for (const _ of ["one", "two", "three"]) view.explorer.asked("refresh");
    await settle();
    expect(of("file.list")).toHaveLength(1);
    waiting[0]();
    await settle();
    expect(of("file.list")).toHaveLength(2);
    waiting[1]();
    await settle();
    expect([of("file.list").length, listed()]).toEqual([2, ["n2"]]);
  });

  test("the branch is read again where git's own folder changed, not for every file", async () => {
    await open();
    const read = async (ui: any) => {
      rig.now = now + 4000;
      rig.gitLooks = [];
      setUi(ui);
      await settle();
      return gitLooks.filter((one) => one.request.type === "git_state").length;
    };
    expect([await read({ files_touched: 1 }), await read({ git_touched: 1 })]).toEqual([0, 1]);
  });

  test("what is found or listed again as it was draws nothing", async () => {
    const again = async () => {
      await settle();
      rig.notified = 0;
      sent.length = 0;
      poll();
      await settle();
      return [sent.map((one) => one.type).filter((type) => type !== "changes.list"), notified];
    };
    await open();
    expect(await again()).toEqual([["file.list"], 0]);
    answers["file.list"] = ({ path }) => ({ path, git_pending: false, entries: DIRS[REPO] });
    await again();
    expect(await again()).toEqual([["file.list"], 0]);
    answers["file.list"] = ({ path }) => ({ path, git_pending: false, entries: [] });
    expect(await again()).toEqual([["file.list"], 1]);
    let paths = ["src/a.rs"];
    answers["file.find"] = () => ({ root: REPO, loading: false, more: 0, paths: [...paths] });
    filter("a");
    await typed();
    expect(await again()).toEqual([["file.find"], 0]);
    paths = ["src/a.rs", "src/b.rs"];
    expect(await again()).toEqual([["file.find"], 1]);
  });

  test("another checkout is asked about at once, also while git's word on the one before is on its way", async () => {
    let answer!: (result: any) => void;
    answers["changes.list"] = ({ path }) => (path === REPO ? new Promise((done) => (answer = done)) : { root: path, loading: false, truncated: false, files: [change("b.rs")] });
    await start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, tabs: {}, file_tree: NOTHING.file_tree });
    await settle();
    setUi({ ide_root: "/work/other" });
    await settle();
    answer({ root: REPO, loading: false, truncated: false, files: [] });
    await settle();
    expect(of("changes.list").map((one) => one.path)).toEqual([REPO, "/work/other"]);
    expect(named("Tabs", "ide-tabs")[0].args[1]).toEqual(["Explorer", "Changes 1", "History", "Search"]);
  });

  test("a Changes tab with nothing chosen in it has the list of changes beside it, until the user goes elsewhere", async () => {
    const tabs = ({ open = true, changes = CHANGED, ...more } = {}) => ({ desk: { ...VIEWS.desk, tab: open ? "tab_30" : "tab_70" }, file_tree: { ...FILES, changes, ...more } });
    const tab = async () => (await settle(), store.getState().ui.ide_tab);
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    await start(Ide, { ide_open: true, ide_tab: "tree" }, { ...VIEWS, ...tabs({ open: false, changes: [] }) });
    expect(await tab()).toBe("tree");
    show(tabs({ loading: true, changes: [] })); // it opened, whoever asked for it
    expect(await tab()).toBe("tree");
    show(tabs({}));
    expect(await tab()).toBe("changes");
    setUi({ ide_tab: "tree" });
    show(tabs({ changes: CHANGED.slice(1) }));
    expect(await tab()).toBe("tree");
    // of a clean checkout the first reading is all it waits for, and none once the user went to Search
    const again = async (...then: (() => void)[]) => {
      show(tabs({ open: false, changes: [] }));
      setUi({ ide_tab: "tree" });
      show(tabs({ changes: [] })); // not read yet
      for (const next of then) { await settle(); next(); }
      show(tabs({}));
      return tab();
    };
    const [reads, read] = [() => show(tabs({ loading: true, changes: [] })), () => show(tabs({ loading: false, changes: [] }))];
    expect(await again(reads)).toBe("changes");
    expect(await again(reads, read)).toBe("tree");
    expect(await again(reads, () => setUi({ ide_tab: "search" }), () => setUi({ ide_tab: "tree" }))).toBe("tree");
    // one that shows a file already asks for none
    show(tabs({ open: false }));
    show(tabs({ selected: { file: CHANGED[0].file, scope: "uncommitted", staged: false } }));
    expect(await tab()).toBe("tree");
  });

  test("git's word that is still being read is asked for again by one timer, without the files", async () => {
    await open({ ...BESIDE, tabs: {} }); // no Changes tab says it
    timers.clear();
    answers["changes.list"] = () => ({ root: REPO, loading: true, truncated: false, files: [] });
    sent.length = 0;
    for (const _ of ["4s", "8s"]) {
      poll();
      await settle();
      expect(timers.size).toBe(1);
    }
    sent.length = 0;
    await typed();
    expect([sent.map((one) => one.type), timers.size]).toEqual([["changes.list"], 1]);
  });

  test("Atlas, and a session of another machine, have no files here: none of an unrelated project are shown", async () => {
    const REMOTE = { ...SESSIONS[0], session: "ses_7@00000000000000a2", folder: REPO };
    for (const [name, views] of Object.entries<any>({
      Home: { desk: { ...DESK, atlas_open: true } },
      "Home, before its session is there": { desk: { ...DESK, atlas_open: true }, sessions: sessions(SESSIONS.slice(0, 2)) },
      "Atlas's session": { desk: { ...DESK, session: "ses_2" } },
      Atlas: { atlas: { ...VIEWS.atlas, open: true } },
      "another machine": { desk: { ...DESK, session: REMOTE.session }, sessions: sessions([REMOTE]) },
    })) {
      await open({ ...BESIDE, ...views });
      expect([name, titles(), sent]).toEqual([name, ["No project is open"], []]);
    }
  });

  test("a folder that was asked for by its path is shown, until the drawer closes or another session comes", async () => {
    const root = () => store.getState().ui.ide_root;
    await open();
    setUi({ ide_root: "/work/site" });
    await settle();
    expect([listed(), named("Text", "site").length, root()]).toEqual([["index.html"], 1, "/work/site"]);
    // what else moves leaves it
    show({ sessions: sessions([...SESSIONS].reverse()), desk: { ...DESK, project: "prj_5" } });
    setUi({ ide_tab: "changes" });
    await settle();
    expect(root()).toBe("/work/site");
    setUi({ ide_open: false });
    await settle();
    expect(root()).toBeUndefined();
    setUi({ ide_open: true, ide_tab: "tree", ide_root: "/work/site" });
    await settle();
    expect(listed()).toEqual(["index.html"]);
    show({ desk: { ...DESK, session: "ses_8" } });
    await settle();
    expect([root(), listed()]).toEqual([undefined, ["src", "README.md", "out.log"]]);
    // over Atlas too, which has no files of its own
    show({ desk: { ...DESK, atlas_open: true } });
    await settle();
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(listed()).toEqual(["index.html"]);
  });

  test("another checkout is another tree; what cannot be read says why", async () => {
    await open();
    await click("src");
    show({ file_tree: { ...BESIDE.file_tree, root: "/work/site", checkouts: [tree("/work/site", "gh-pages")] } });
    await settle();
    expect([listed(), last(button("ide-checkout"), "label")]).toEqual([["index.html"], "gh-pages"]);
    show({ file_tree: { ...BESIDE.file_tree, root: "/work/gone", checkouts: [tree("/work/gone", "x")] } });
    await settle();
    expect([titles(), last(named("EmptyState")[0], "description")]).toEqual([["The files could not be read"], "no such folder"]);
    // a session in a folder without git is where it says
    show({ file_tree: null, sessions: sessions([{ ...SESSIONS[0], folder: "/work/site" }]) });
    await settle();
    expect([listed(), button("ide-checkout")]).toEqual([["index.html"], undefined]);
  });

  test("ignored files go and come with the switch", async () => {
    await open();
    answers["file_tree.hide_ignored"] = ({ hide }) => (show({ file_tree: { ...BESIDE.file_tree, hide_ignored: hide } }), {});
    press("files-more");
    last(named("ContextMenu")[0], "on_run")("ignored", cx);
    await settle();
    expect(of("file.list").at(-1)).toEqual({ type: "file.list", path: REPO, ignored: false });
  });
});

describe("the checkouts", () => {
  const TREES = [tree(REPO), tree("/work/fix", "fix/parser", {}, { work: { changed: 2, ahead: 1, merged: false } }), tree("/work/old", "", { missing: true }), tree("/work/bare", "", { bare: true })];
  const menu = (which: "menu" | "more" = "menu") => view.checkouts[which];
  const ids = (which: "menu" | "more" = "menu") => menu(which).items.filter((one: any) => !one.disabled).map((one: any) => one.id);
  const choose = async (id: string, which: "menu" | "more" = "menu") => {
    expect([menu(which).shown, ids(which)]).toEqual([true, expect.arrayContaining([id])]);
    menu(which).shown = false;
    last(named("CommandPalette", menu(which))[0], "on_run")(id, cx);
    await settle();
    return sent.splice(0);
  };
  const ask = async (more: any = {}, desk: any = {}) => {
    await start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, desk: { ...VIEWS.desk, session: "ses_7", ...desk }, file_tree: { ...FILES, checkouts: TREES, ...more } });
    await settle();
    sent.length = 0;
    press("ide-checkout");
    await settle();
  };

  test("the drawer goes to another one", async () => {
    await ask();
    const item = (id: string) => menu().items.find((one: any) => one.id === id);
    expect([item("switch:/work/fix").label, item("switch:/work/fix").detail, item("switch:/work/old").disabled]).toEqual(["fix/parser", "↑1 · 2 changed", true]);
    expect(menu().items.some((one: any) => one.id.includes("bare") || one.id === `switch:${REPO}`)).toBe(false);
    expect(await choose("switch:/work/fix")).toEqual([{ type: "file_tree.set_root", path: "/work/fix" }]);
    await ask({ root: `${REPO}/src` });
    expect(ids().filter((id: string) => id.startsWith("switch:"))).toEqual([]);
  });

  test("a terminal, the changes, a session and the path are of this one", async () => {
    await ask();
    const run = async (id: string) => (await ask(), choose(id));
    expect(await run("terminal")).toEqual([{ type: "shell.open", session: "ses_7", folder: REPO }]);
    expect(await run("changes")).toEqual([{ type: "changes.open", session: "ses_7", path: REPO }]);
    expect(await run("session:pi")).toEqual([{ type: "worktree.session", project: "prj_1", harness: "pi", path: REPO }]);
    expect(await run("session:claude")).toEqual([{ type: "worktree.session", project: "prj_1", harness: "claude", path: REPO }]);
    expect(await run("reveal")).toEqual([{ type: "file.reveal_outside", path: REPO }]);
    expect([await run("copy-path"), copied]).toEqual([[], REPO]);
    expect([await run("copy-branch"), copied]).toEqual([[], "main"]);
    await ask({}, { session: undefined });
    expect(ids()).not.toContain("terminal"); // it needs a session to be in
    expect(ids()).not.toContain("session:codex"); // it is not installed
  });

  test("the same is done in another one without going there", async () => {
    await ask();
    expect(ids().filter((id: string) => id.startsWith("more:"))).toEqual(["more:/work/fix"]);
    expect(await choose("more:/work/fix")).toEqual([]);
    expect(await choose("terminal", "more")).toEqual([{ type: "shell.open", session: "ses_7", folder: "/work/fix" }]);
  });

  test("a list that comes once the drawer closed, or shows another checkout, opens no menu", async () => {
    const trees = TREES;
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    for (const [name, leave] of Object.entries<() => void>({
      closed: () => setUi({ ide_open: false }),
      "closed and opened": () => (setUi({ ide_open: false }), setUi({ ide_open: true })),
      moved: () => show({ file_tree: { ...FILES, checkouts: [], root: "/work/site" } }),
      "asked for by its path": () => setUi({ ide_root: "/work/site" }),
    })) {
      let answer: any;
      answers["worktree.list"] = () => new Promise((done) => (answer = done));
      await ask({ checkouts: [] });
      leave();
      await settle();
      answer({ root: REPO, branches: [], loading: false, worktrees: trees });
      await settle();
      expect([name, menu().shown]).toEqual([name, false]);
    }
    // of two that were asked for, the last one's
    const waiting: any[] = [];
    answers["worktree.list"] = () => new Promise((done) => waiting.push(done));
    await ask({ checkouts: [] });
    press("ide-checkout");
    waiting[0]({ root: REPO, branches: [], loading: false, worktrees: [] });
    await settle();
    expect(menu().shown).toBe(false);
    waiting[1]({ root: REPO, branches: [], loading: false, worktrees: trees });
    await settle();
    expect([menu().shown, ids().includes("switch:/work/fix")]).toEqual([true, true]);
  });

  test("of a folder that was asked for by its path, they are its own, and so is what is done in one", async () => {
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    const SITE = { ...PROJECT, project: "prj_5", name: "site", folder: "/work/site", branch: "trunk" };
    answers["worktree.list"] = () => ({ root: "/work/site", loading: false, branches: [], worktrees: [tree("/work/site", "trunk"), tree("/work/draft", "draft")] });
    const on = async () => {
      await start(Ide, { ide_open: true, ide_tab: "changes", ide_root: "/work/site" }, { ...VIEWS, projects: { prj_1: PROJECT, prj_5: SITE }, file_tree: { ...FILES, checkouts: TREES } });
      await settle();
      sent.length = 0;
      press("ide-checkout");
      await settle();
    };
    await on();
    expect([sent.splice(0), ids().filter((id: string) => id.startsWith("switch:"))]).toEqual([[{ type: "worktree.list", path: "/work/site" }], ["switch:/work/draft"]]);
    expect(await choose("session:pi")).toEqual([{ type: "worktree.session", project: "prj_5", harness: "pi", path: "/work/site" }]);
    // to another of it: the core's checkout stays the session's own
    await on();
    sent.length = 0;
    expect((await choose("switch:/work/draft")).filter((one) => one.type === "file_tree.set_root")).toEqual([]);
    expect([store.getState().ui.ide_root, last(button("ide-checkout"), "label")]).toEqual(["/work/draft", undefined]);
    // back to one of the session's: the core has it from there on
    setUi({ ide_root: "/work/fix" });
    await settle();
    press("ide-checkout");
    await settle();
    sent.length = 0;
    expect((await choose(`switch:${REPO}`))[0]).toEqual({ type: "file_tree.set_root", path: REPO });
    expect(store.getState().ui.ide_root).toBeUndefined();
  });

  test("the core is asked for them where its view has none", async () => {
    answers["worktree.list"] = () => ({ root: REPO, loading: false, branches: [], worktrees: TREES });
    await ask({ checkouts: [] });
    expect(sent).toEqual([{ type: "worktree.list", path: REPO }]);
    expect(ids()).toContain("switch:/work/fix");
    expect(menu().items.some((one: any) => one.id === `switch:${REPO}`)).toBe(false);
  });
});

describe("the branch, and the other side", () => {
  const STATE = { root: REPO, branch: "main", head: "a1b2c3d", upstream: "origin/main", ahead: 0, behind: 0, target: "origin/main", unpushed: 0, remotes: ["origin"], why: null, doing: null, conflicts: 0, seen: { on: "refs/heads/main", at: "a1b2c3d", remote: "origin", upstream: { at: "1" } } };
  const { seen } = STATE;
  const branch = (name: string, more: any = {}) => ({ name, ref: `refs/${more.remote ? "remotes" : "heads"}/${name}`, commit: `c-${name}`, own: name, remote: null, here: false, tree: null, upstream: null, at: 1_700_000_000, subject: "a commit", merged: false, ...more });
  const open = async (state: any = {}, views: any = {}, ui: any = {}) => {
    gitSays.git_state = () => ({ state: { ...STATE, ...state } });
    await start(Ide, { ide_open: true, ide_tab: "changes", ...ui }, { ...VIEWS, desk: { ...VIEWS.desk, session: "ses_7" }, ...views });
    await settle();
  };
  const asked = () => gits.map((one) => one.request);
  const end = async (said: any) => (gits.at(-1)!.say({ state: STATE, ...said }), gits.at(-1)!.say(null), settle());
  const choose = async (palette: any, id: string) => {
    expect([palette.shown, palette.items.filter((one: any) => !one.disabled).map((one: any) => one.id)]).toEqual([true, expect.arrayContaining([id])]);
    palette.shown = false;
    last(named("CommandPalette", palette)[0], "on_run")(id, cx);
    await settle();
  };
  const told = () => named("FormModal", view.branch.telling)[0];
  const words = (one: Drawn) => one.calls.flatMap((call) => call.args).filter((arg) => arg?.drawn).flatMap(all).filter((drawn) => drawn.component === "Text").map((drawn) => drawn.args[0]);
  /** An agent of the session on screen that works in this checkout. */
  const AT_WORK = { sessions: sessions([{ ...SESSIONS[0], folder: `${REPO}/src`, mark: "working" }]) };

  test("one button does the next step, and it alone reaches the network", async () => {
    const step = async (state: any) => {
      await open(state);
      for (const tick of ticks) tick();
      await settle();
      expect(asked()).toEqual([]); // nothing by itself
      const next = button("git-next");
      if (!next) return null;
      press("git-next");
      const [request] = asked();
      rig.gits = [];
      return [next.component === "Button" ? last(next, "label") : next.args[2], request.do];
    };
    expect(await step({})).toEqual(["Fetch: see what is new on origin, and change nothing here", "fetch"]);
    expect(await step({ behind: 2 })).toEqual(["Pull 2", "pull"]);
    expect(await step({ ahead: 3, unpushed: 3 })).toEqual(["Push 3", "push"]);
    expect(await step({ ahead: 3, unpushed: 3, behind: 1 })).toEqual(["Pull 1", "pull"]);
    expect(await step({ upstream: null, unpushed: null })).toEqual(["Publish", "push"]);
    expect(await step({ branch: null, upstream: null, target: null, unpushed: null })).toEqual(["Fetch: see what is new on origin, and change nothing here", "fetch"]);
    expect(await step({ head: null, upstream: null, target: null, unpushed: null, remotes: [], seen: { ...seen, remote: null } })).toBeNull();
    expect(await step({ doing: "rebase" })).toBeNull();
  });

  test("it says how far it is, it stops, and a second thing waits", async () => {
    await open({ unpushed: 1, ahead: 1 });
    press("git-next");
    gits[0].say({ progress: 40 });
    await settle();
    expect([named("Text", "Pushing 40%").length, button("git-next")]).toEqual([1, undefined]);
    view.branch.start(view.branch.state, { do: "fetch" });
    press("git-stop");
    expect(asked()).toEqual([{ do: "push", root: REPO, seen }, { do: "stop", root: REPO }]);
    gits[0].say({ ok: false, kind: "stopped", why: "Stopped", state: { ...STATE, unpushed: 1 } });
    gits[0].say(null);
    await settle();
    expect([toasts.at(-1), last(button("git-next"), "label")]).toEqual([["Stopped", "neutral"], "Push 1"]);
  });

  test("while an agent works in this checkout, what changes its files is asked about first", async () => {
    await open({ behind: 1 }, AT_WORK);
    press("git-next");
    expect([asked(), view.branch.asking.shown]).toEqual([[], true]);
    expect(named("ConfirmModal", view.branch.asking)[0].args[2]).toContain("“Port the renderer” is working");
    last(named("ConfirmModal", view.branch.asking)[0], "on_confirm")(cx);
    expect(asked()).toEqual([{ do: "pull", root: REPO, seen }]);
    // a push changes nothing here; nor does one that works in a checkout inside this one matter
    await open({ unpushed: 1 }, AT_WORK);
    press("git-next");
    expect(asked().at(-1)).toEqual({ do: "push", root: REPO, seen });
    await open({ behind: 1 }, { ...AT_WORK, file_tree: { ...FILES, checkouts: [tree(REPO), tree(`${REPO}/src`)] } });
    rig.gits = [];
    press("git-next");
    expect(asked()).toEqual([{ do: "pull", root: REPO, seen }]);
  });

  test("when both sides have commits, the user says how they are joined", async () => {
    const fetched = { ...seen, upstream: { at: "2" } };
    const apart = async () => {
      await open({ behind: 2, ahead: 1 });
      press("git-next");
      await end({ ok: false, kind: "apart", why: "Both sides have commits of their own", state: { ...STATE, behind: 2, ahead: 1, seen: fetched } });
      rig.gits = [];
    };
    await apart();
    expect(words(told()).join()).toContain("main has 1 commit of its own, and origin/main has 2");
    last(told(), "on_submit")(cx);
    expect(asked()).toEqual([{ do: "join", root: REPO, how: "merge", seen: fetched }]);
    await apart();
    press("git-rebase");
    expect(asked()).toEqual([{ do: "join", root: REPO, how: "rebase", seen: fetched }]);
    // one that stops is left as git does, with a way back that is asked about
    const doing = { ...STATE, doing: "rebase", conflicts: 1 };
    gitSays.git_state = () => ({ state: doing });
    await end({ ok: false, kind: "conflict", why: "1 file is in conflict", state: doing });
    expect(named("Text", "Rebase: 1 file in conflict")).toHaveLength(1);
    press("git-abort");
    expect(asked()).toHaveLength(1);
    last(named("ConfirmModal", view.branch.asking)[0], "on_confirm")(cx);
    expect(asked().at(-1)).toEqual({ do: "abort", root: REPO, seen });
  });

  test("each refusal says what gets the user on", async () => {
    const refused = async (said: any) => {
      await open({ unpushed: 1, ahead: 1 });
      sent.length = ran.length = 0;
      press("git-next");
      await end({ ok: false, ...said, state: { ...STATE, unpushed: 1, ahead: 1 } });
    };
    await refused({ kind: "pull_first", why: "" });
    expect([toasts.at(-1), last(button("git-next"), "label")]).toEqual([["origin/main has commits that are not here. Pull first.", "warning"], "Pull"]);
    await refused({ kind: "sign_in", why: "Git needs a password or a key", said: "fatal: could not read Username" });
    last(told(), "on_submit")(cx);
    expect([told().args[1], of("shell.open")]).toEqual(["Git needs to sign in", [{ type: "shell.open", session: "ses_7", folder: REPO }]]);
    await refused({ kind: "unsaved", why: "", files: ["src/a.rs"] });
    last(told(), "on_submit")(cx);
    expect([words(told()).includes("src/a.rs"), ran]).toEqual([true, ["save_all"]]);
    await refused({ kind: "in_the_way", why: "", files: ["src/a.rs", "b.md"] });
    expect(words(told())).toEqual(expect.arrayContaining(["src/a.rs", "b.md"]));
    await refused({ kind: "would_lose", why: "Git does not have these files, and would write over them", files: ["local"] });
    expect(words(told())).toEqual(["Git does not have these files, and would write over them:", "local", expect.stringContaining("in a terminal")]);
    await refused({ kind: "moved", why: "This checkout is on wip now. Nothing was done: look again" });
    expect(toasts.at(-1)).toEqual(["This checkout is on wip now. Nothing was done: look again", "warning"]);
    await refused({ kind: "failed", why: "no such thing", said: "fatal: no such thing\nmore" });
    expect(words(told()).filter((text: string) => text.includes("no such thing"))).toEqual(["fatal: no such thing"]);
    sent.length = 0;
    last(told(), "on_submit")(cx);
    expect(of("shell.open")).toHaveLength(1);
  });

  test("the branches are in the menu of the one it is on", async () => {
    const BRANCHES = [
      branch("main", { here: true, upstream: "refs/remotes/origin/main" }),
      branch("fix/parser", { tree: "/work/fix" }),
      branch("--odd", { merged: true }),
      branch("wip"),
      branch("origin/main", { remote: "origin", own: "main" }),
      branch("team/x/feat/new", { remote: "team/x", own: "feat/new" }),
      branch("mine", { upstream: "refs/remotes/origin/theirs" }), // (here under another name)
      branch("origin/theirs", { remote: "origin", own: "theirs" }),
      branch("origin/wip"), // (one of this repository is called so)
      branch("origin/wip", { remote: "origin", own: "wip", upstream: null }),
      ...Array.from({ length: 300 }, (_, i) => branch(`old/${i}`)),
    ];
    gitSays.git_branches = () => ({ branches: BRANCHES });
    const ask = async () => {
      await open({}, { file_tree: { ...FILES, checkouts: [tree(REPO), tree("/work/fix", "fix/parser")] } });
      rig.gits = [];
      sent.length = 0;
      press("ide-checkout");
      await settle();
    };
    const { menu } = (await ask(), view.checkouts);
    const ids = menu.items.map((one: any) => one.id);
    // one that is checked out elsewhere is gone to there, and one of the other side's that is here already is not offered again
    expect(ids.filter((id: string) => /^(switch|branch|remote):(?!refs.heads.old)/.test(id))).toEqual(["branch:refs/heads/--odd", "branch:refs/heads/wip", "branch:refs/heads/mine", "branch:refs/heads/origin/wip", "switch:/work/fix", "remote:refs/remotes/team/x/feat/new"]);
    expect(new Set(ids).size).toBe(ids.length);
    expect(ids).toContain("branch:refs/heads/old/299");
    await choose(menu, "branch:refs/heads/origin/wip");
    expect(asked()).toEqual([{ do: "switch", root: REPO, branch: { ref: "refs/heads/origin/wip", commit: "c-origin/wip" }, seen }]);
    await ask();
    await choose(view.checkouts.menu, "remote:refs/remotes/team/x/feat/new");
    expect(asked()).toEqual([{ do: "create", root: REPO, name: "feat/new", from: { ref: "refs/remotes/team/x/feat/new", commit: "c-team/x/feat/new" }, follows: true, seen }]);
    await ask();
    await choose(view.checkouts.menu, "branch-delete");
    expect(view.branch.goners.items.map((one: any) => one.id)).toEqual(["refs/heads/--odd"]);
    await choose(view.branch.goners, "refs/heads/--odd");
    expect([asked(), sent]).toEqual([[{ do: "delete", root: REPO, branch: { ref: "refs/heads/--odd", commit: "c---odd" }, seen }], []]);
  });

  test("git says of a new branch's name whether it takes it, and a late word is not of another name", async () => {
    await open();
    view.branch.startNew(view.branch.state, [branch("wip")]);
    const { naming, name, from } = view.branch;
    const form = () => named("FormModal", naming)[0];
    gitSays.git_name = (request: any) => ({ problem: request.name.includes("..") ? "Git takes no branch of this name" : null });
    name.set_value("a..b");
    await settle();
    last(form(), "on_submit")(cx);
    expect([words(form()), last(form(), "submit_disabled"), asked()]).toEqual([["Git takes no branch of this name"], true, []]);
    let late = (_: any) => {};
    const says = gitSays.git_name;
    gitSays.git_name = () => new Promise((resolve) => (late = resolve));
    name.set_value("a..");
    gitSays.git_name = says;
    name.set_value("good");
    expect(last(form(), "submit_disabled")).toBe(true);
    await settle();
    late({ problem: "Git takes no branch of this name" });
    await settle();
    expect(last(form(), "submit_disabled")).toBe(false);
    from.set_value("refs/heads/wip");
    last(form(), "on_submit")(cx);
    expect(asked()).toEqual([{ do: "create", root: REPO, name: "good", from: { ref: "refs/heads/wip", commit: "c-wip" }, seen }]);
  });
});

describe("a press is about the checkout it was made in", () => {
  const [A, B] = [REPO, "/work/other"];
  const stateOf = (root: string, more: any = {}) => ({ root, branch: "main", head: "a", upstream: "origin/main", ahead: 1, behind: 1, target: "origin/main", unpushed: 1, remotes: ["origin"], why: null, doing: null, conflicts: 0, seen: { at: `of ${root}`, remote: "origin", upstream: { at: "1" } }, ...more });
  const asked = () => gits.map((one) => one.request);
  const open = async (more: any = {}) => {
    gitSays.git_state = ({ root }) => ({ state: stateOf(root, more) });
    gitSays.git_branches = () => ({ branches: [] });
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    await start(Ide, { ide_open: true, ide_tab: "changes" }, VIEWS);
    await settle();
  };
  const go = async (root: string) => (setUi({ ide_root: root }), await settle(), tick(), await settle());
  const tick = poll;
  const end = async (own: Look, said: any) => (own.say(said), own.say(null), settle());

  test("a late answer opens nothing over another one, and marks nothing there", async () => {
    await open();
    press("git-next");
    const [pull] = gits;
    await go(B);
    expect(view.branch.state.root).toBe(B);
    await end(pull, { ok: false, kind: "apart", why: "Both sides have commits of their own", state: stateOf(A) });
    expect([view.branch.telling.shown, view.branch.state.root, toasts.at(-1)]).toEqual([false, B, ["The pull failed in deckhand: Both sides have commits of their own", "warning"]]);
    // a push refused there does not have this one pull first
    await open({ behind: 0 });
    press("git-next");
    const push = gits.at(-1)!;
    await go(B);
    await end(push, { ok: false, kind: "pull_first", why: "", state: stateOf(A, { behind: 0 }) });
    expect(last(button("git-next"), "label")).toBe("Push 1");
    await go(A);
    expect(last(button("git-next"), "label")).toBe("Pull");
  });

  test("a dialog goes with its checkout, and does nothing in another", async () => {
    await open();
    press("git-next");
    await end(gits[0], { ok: false, kind: "apart", why: "", state: stateOf(A) });
    const { telling, asking } = view.branch;
    const merge = last(named("FormModal", telling)[0], "on_submit");
    expect(telling.shown).toBe(true);
    await go(B);
    expect(telling.shown).toBe(false);
    merge(cx);
    expect([gits.length, toasts.at(-1)?.[1]]).toEqual([1, "info"]);
    await open({ doing: "merge" });
    press("git-abort");
    const abort = last(named("ConfirmModal", asking)[0] ?? named("ConfirmModal", view.branch.asking)[0], "on_confirm");
    await go(B);
    expect(view.branch.asking.shown).toBe(false);
    const before = gits.length;
    abort(cx);
    expect(gits).toHaveLength(before);
  });

  test("the window's own actions ask of the checkout on screen, as it is now", async () => {
    await open({ behind: 0, unpushed: 1 });
    setUi({ ide_open: false });
    await settle();
    gitSays.git_state = ({ root }) => ({ state: stateOf(root, { behind: 0, unpushed: 5 }) });
    setUi({ ide_open: true, ide_root: B, ide_git_ask: { what: "sync", n: 1 } });
    await settle();
    expect([view.branch.menu.shown, view.branch.items[0].detail]).toEqual([true, "Push 5 commits to origin/main"]);
    view.branch.items[0].on(cx);
    expect(asked().at(-1)).toEqual({ do: "push", root: B, seen: stateOf(B).seen });
    // a repository without a commit has no branch yet, and may have a new one
    await open({ head: null });
    setUi({ ide_git_ask: { what: "branches", n: 2 } });
    await settle();
    expect(view.checkouts.items.map((one: any) => one.id)).toContain("branch-new");
  });

  test("git that is slow for once hides nothing, and what is not waited for any more ends", async () => {
    await open();
    press("git-next");
    gitSays.git_state = () => ({ error: "Git took too long" });
    tick();
    await settle();
    expect([view.branch.state.root, button("git-stop") !== undefined]).toEqual([A, true]);
    gitSays.git_state = () => new Promise(() => {});
    tick();
    await settle();
    await go(B);
    expect(gitLooks.filter((one) => one.request.type === "git_state" && one.request.root === A).at(-1)!.stopped).toBe(true);
  });

  test("a fetch and a push say what they did", async () => {
    const said = async (does: string, before: any, after: any, more: any = {}) => {
      await open(before);
      view.branch.start(view.branch.state, { do: does });
      await end(gits.at(-1)!, { ok: true, state: stateOf(A, after), ...more });
      return toasts.at(-1)[0];
    };
    const at = (commit: string) => ({ at: `of ${A}`, remote: "origin", upstream: { at: commit } });
    expect(await said("fetch", { behind: 3 }, { behind: 3 })).toBe("Fetched origin: nothing new on origin/main");
    expect(await said("fetch", { behind: 3 }, { behind: 5, seen: at("2") })).toBe("Fetched origin: 2 new commits on origin/main");
    expect(await said("fetch", { behind: 3 }, { behind: 1, seen: at("2") })).toBe("Fetched origin: origin/main is another now");
    expect(await said("fetch", { upstream: null, behind: 0 }, { upstream: null, behind: 0 })).toBe("Fetched origin");
    expect(await said("push", {}, { target: "origin/main" }, { to: "fork/review" })).toBe("Pushed to fork/review");
  });

  test("what cannot be read once it is done is not said to be as before, and is asked for again", async () => {
    for (const [does, says] of [["fetch", "Fetched"], ["pull", "Pulled"], ["push", "Pushed"]]) {
      await open();
      view.branch.start(view.branch.state, { do: does });
      const reads = () => gitLooks.filter((one) => one.request.type === "git_state").length;
      const before = reads();
      await end(gits.at(-1)!, { ok: true, state: null, to: "origin/main" });
      expect([toasts.at(-1)[0], reads()]).toEqual([says, before + 1]);
    }
  });
});

describe("the history", () => {
  const commit = (n: number) => ({ hash: `hash-${n}`, short: `h${n}`, author: "Ada", at: 1_700_000_000, subject: `step ${n}`, refs: [] });
  const WHOLE = { hash: "hash-1", short: "h1", author: "Ada", email: "", at: 1, message: "step 1\n\nwhy", merge: false, count: 2, files: [{ path: "src/new.rs", from: "src/old.rs", status: "R", added: 1, removed: 0 }, { path: "b.md", status: "A", added: null, removed: null }] };
  let log: any[] = [];
  const open = async (ui: any = {}) => {
    log = [];
    gitSays.git_state = () => ({ state: { root: REPO, branch: "main", head: "a", upstream: null, ahead: 0, behind: 0, target: null, unpushed: null, remotes: [], why: null, doing: null, conflicts: 0, seen: { remote: null, upstream: null } } });
    gitSays.git_log = (request) => (log.push(request), { commits: request.text === "none" ? [] : [commit(request.skip + 1), commit(request.skip + 2)], more: request.skip === 0 });
    gitSays.git_commit = ({ hash }) => (hash === "gone" ? { error: "This repository does not have this commit" } : { commit: { ...WHOLE, hash } });
    await start(Ide, { ide_open: true, ide_tab: "history", ...ui }, VIEWS);
    await settle();
  };
  const rows = () => view.commits.list.rows.map((one: any) => one.id);
  const choose = async (list: any, id: string) => (last(named("RowList", list)[0], "on_open")(id, false, cx), settle());
  const shown = () => store.getState().ui.ide_commit;
  const escape = async () => {
    const box = named("div").find((one) => last(one, "on_key_down") && all({ drawn: one }).some((inner) => inner.component === "RowList"))!;
    last(box, "on_key_down")({ keystroke: "escape" }, cx);
    await settle();
  };

  test("it comes a page at a time, and is searched when the typing stops", async () => {
    await open();
    expect([log.length, log[0], rows()]).toEqual([1, expect.objectContaining({ type: "git_log", root: REPO, text: "", skip: 0 }), ["hash-1", "hash-2", "/more"]]);
    await choose(view.commits.list, "/more");
    expect([log[1].skip, rows()]).toEqual([2, ["hash-1", "hash-2", "hash-3", "hash-4"]]);
    view.commits.words.set_value("no");
    view.commits.words.set_value("none");
    expect(log).toHaveLength(2);
    await typed();
    expect([log.length, log[2].text, titles()]).toEqual([3, "none", ["No matches"]]);
  });

  test("a commit shows its message and its files, and a file its diff until the user goes to a tab", async () => {
    await open();
    await choose(view.commits.list, "hash-2");
    expect([named("Text", "step 1").length, named("Text", "why").length, view.commits.files.rows.map((one: any) => one.id)]).toEqual([1, 1, ["src/new.rs", "b.md"]]);
    await choose(view.commits.files, "src/new.rs");
    expect(shown()).toEqual({ root: REPO, hash: "hash-2", short: "h1", subject: "step 1", path: "src/new.rs", from: "src/old.rs" });
    press("history-copy");
    expect(copied).toBe("hash-2");
    // Escape goes back a step at a time
    await escape();
    expect([shown(), view.commits.commit?.hash]).toEqual([undefined, "hash-2"]);
    await escape();
    expect(view.commits.commit).toBeNull();
    for (const leave of [() => setUi({ ide_tab: "changes" }), () => setUi({ ide_open: false }), () => show({ desk: { ...VIEWS.desk, tab: "tab_99" } })]) {
      await open();
      await choose(view.commits.list, "hash-1");
      await choose(view.commits.files, "b.md");
      expect(shown()?.path).toBe("b.md");
      leave();
      await settle();
      expect(shown()).toBeUndefined();
    }
  });

  test("the editor asks for a file's commits and for one of them, in the checkout the file is of", async () => {
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
    await open({ ide_tab: "tree" });
    setUi({ ide_tab: "history", ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 1 } });
    await settle();
    expect([log.at(-1).path, shown()?.path, store.getState().ui.ide_git_ask, store.getState().ui.ide_root]).toEqual(["src/new.rs", "src/new.rs", undefined, undefined]);
    press("history-all");
    await settle();
    expect(log.at(-1).path).toBeUndefined();
    setUi({ ide_git_ask: { what: "history", root: "/work/other", path: "x.rs", hash: null, n: 2 } });
    await settle();
    expect([store.getState().ui.ide_root, log.at(-1)]).toEqual(["/work/other", expect.objectContaining({ root: "/work/other", path: "x.rs" })]);
    // a line from before the file had this name
    gitSays.git_commit = ({ hash }) => ({ commit: { ...WHOLE, hash, files: [{ path: "src/old.rs", status: "A", added: 1, removed: 0 }] } });
    setUi({ ide_root: null, ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", was: "src/old.rs", hash: "hash-1", n: 3 } });
    await settle();
    expect([log.at(-1).path, shown()?.path, view.commits.list.selected()]).toEqual(["src/new.rs", "src/old.rs", "hash-1"]);
    // the list may be read after the commit is
    let late = (_: any) => {};
    gitSays.git_log = () => new Promise((resolve) => (late = resolve));
    setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", was: "src/old.rs", hash: "hash-7", n: 4 } });
    await settle();
    late({ commits: [commit(1), commit(7)], more: false });
    await settle();
    expect(view.commits.list.selected()).toBe("hash-7");
    gitSays.git_commit = () => ({ error: "This repository does not have this commit" });
    // a commit that is not there leaves what is shown
    await view.commits.show("gone");
    expect(toasts.at(-1)).toEqual(["This repository does not have this commit", "danger"]);
  });

  test("a page that could not be read can be asked for again", async () => {
    const reads = () => log.length;
    await open();
    const says = gitSays.git_log;
    gitSays.git_log = () => ({ error: "Git took too long" });
    await choose(view.commits.list, "/more");
    expect([toasts.at(-1), rows()]).toEqual([["Git took too long", "danger"], ["hash-1", "hash-2", "/more"]]);
    gitSays.git_log = says;
    await choose(view.commits.list, "/more");
    expect(rows()).toHaveLength(4);
    // the first one too: by the button, by Enter, and when the tab is gone to again
    const agains = [() => press("history-again"), () => view.commits.words.fire("submit"), async () => (setUi({ ide_tab: "changes" }), await settle(), setUi({ ide_tab: "history" }))];
    for (const again of agains) {
      gitSays.git_log = () => ({ error: "Git took too long" });
      view.commits.start();
      await settle();
      expect(titles()).toEqual(["No history to show"]);
      gitSays.git_log = says;
      const before = reads();
      await again();
      await settle();
      expect([reads(), rows()[0]]).toEqual([before + 1, "hash-1"]);
    }
  });

  test("a commit that comes when it is not waited for any more is let go, and git ends", async () => {
    for (const leave of [() => setUi({ ide_root: "/work/other" }), escape, () => setUi({ ide_open: false })]) {
      await open();
      answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [] });
      let late = (_: any) => {};
      gitSays.git_commit = () => new Promise((resolve) => (late = resolve));
      await choose(view.commits.list, "hash-1");
      await leave();
      await settle();
      expect(gitLooks.filter((one) => one.request.type === "git_commit").at(-1)!.stopped).toBe(true);
      late({ commit: WHOLE });
      await settle();
      expect(view.commits.commit).toBeNull();
    }
    // another file's commits, or the whole branch's
    for (const path of ["b.rs", ""]) {
      await open();
      let late = (_: any) => {};
      gitSays.git_commit = () => new Promise((resolve) => (late = resolve));
      setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 1 } });
      await settle();
      setUi({ ide_git_ask: { what: "history", root: REPO, path, hash: null, n: 2 } });
      await settle();
      expect(gitLooks.filter((one) => one.request.type === "git_commit").at(-1)!.stopped).toBe(true);
      late({ commit: WHOLE });
      await settle();
      expect([view.commits.path, view.commits.commit, shown()]).toEqual([path, null, undefined]);
    }
    // the first of two waits still for where the checkout is
    await open();
    const state = gitSays.git_state({});
    let known = (_: any) => {};
    gitSays.git_state = () => new Promise((resolve) => (known = resolve));
    setUi({ ide_git_ask: { what: "history", root: REPO, path: "src/new.rs", hash: "hash-1", n: 3 } });
    await settle();
    setUi({ ide_git_ask: { what: "history", n: 4 } });
    await settle();
    known(state);
    await settle();
    expect([view.commits.path, view.commits.commit, shown()]).toEqual(["", null, undefined]);
    // the keyboard is not left in a list that is gone
    await open();
    await choose(view.commits.list, "hash-1");
    const { focused } = view.commits.words;
    await escape();
    expect(view.commits.words.focused).toBe(focused + 1);
  });
});

/** A disk as the core's commands see it: they put nothing where something is, and the Trash gives back what it took. */
class Disk {
  files = new Map<string, { id: number; text: string; dir: boolean }>();
  bin = new Map<string, [string, any][]>();
  next = 1;
  constructor(paths: string[]) {
    for (const path of paths) this.make(path.replace(/\/$/, ""), path.endsWith("/"));
  }
  make(path: string, dir = false, text = path) {
    for (let up = folderOf(path); up.length > REPO.length; up = folderOf(up)) if (!this.files.has(up)) this.files.set(up, { id: this.next++, text: "", dir: true });
    this.files.set(path, { id: this.next++, text: dir ? "" : text, dir });
  }
  under = (path: string) => [...this.files].filter(([one]) => one === path || one.startsWith(`${path}/`));
  has = (path: string) => [...this.files.keys()].some((one) => one.normalize("NFC").toLowerCase() === path.normalize("NFC").toLowerCase());
  names = (folder: string) => [...this.files].filter(([path]) => folderOf(path) === folder).map(([path, { dir }]) => ({ name: path.split("/").pop()!, kind: dir ? "folder" : "file" }));
  stamp = (path: string) => {
    const file = this.files.get(path);
    return file ? { file: `${file.id}`, state: JSON.stringify(this.under(path).sort(([a], [b]) => (a < b ? -1 : 1)).map(([one, { id, text }]) => [one.slice(path.length), id, text])), empty: this.under(path).length === 1 } : null;
  };
  /** Every path with what is in it, whatever became of the files' ids. */
  shot = () => Object.fromEntries([...this.files].map(([path, { text }]) => [path, text] as const).sort(([a], [b]) => (a < b ? -1 : 1)));
  answers(): typeof answers {
    const no = (error: string) => refuse("not_now", error);
    const trash = (paths: string[]) => {
      if (paths.some((path) => !this.files.has(path))) return no("no such file");
      const restore = paths.map((path) => {
        const id = `trash_${this.next++}`;
        this.bin.set(id, this.under(path));
        for (const [one] of this.bin.get(id)!) this.files.delete(one);
        return { path, trash: id };
      });
      return { trashed: restore, failed: [] };
    };
    return {
      "changes.list": () => ({ root: REPO, loading: false, truncated: false, files: [] }),
      "file.list": ({ path }) => (path === REPO || this.files.get(path)?.dir ? { path, git_pending: false, entries: this.names(path).sort((a, b) => (a.kind === b.kind ? a.name.localeCompare(b.name) : a.kind === "folder" ? -1 : 1)) } : no("no such folder")),
      "file.create": ({ path }) => (this.has(path) ? no("it exists") : (this.make(path), { path })),
      "file.create_folder": ({ path }) => (this.has(path) ? no("it exists") : (this.make(path, true), { path })),
      "file.move": ({ from, to }) => {
        if (!this.files.has(from)) return no("no such file");
        if (this.has(to) && from.toLowerCase() !== to.toLowerCase()) return no("the target already exists");
        const moved = this.under(from);
        for (const [path] of moved) this.files.delete(path);
        for (const [path, file] of moved) this.files.set(to + path.slice(from.length), file);
        return { path: to };
      },
      "file.copy": ({ from, to, unique }) => {
        const source = this.files.has(from) ? this.under(from) : [[from, { text: "outside", dir: false }] as const];
        const [stem, end] = to.includes(".") ? [to.slice(0, to.lastIndexOf(".")), to.slice(to.lastIndexOf("."))] : [to, ""];
        let free = to;
        for (let i = 1; unique && this.has(free); i++) free = `${stem} copy${i > 1 ? ` ${i}` : ""}${end}`;
        if (this.has(free)) return no("the target already exists");
        for (const [path, { text, dir }] of source) this.make(free + path.slice(from.length), dir, text);
        return { path: free, copied: source.length, failed: [], skipped: [] };
      },
      "file.trash": ({ paths }) => trash(paths),
      "file.restore": ({ trash: id }) => {
        const kept = this.bin.get(id);
        if (!kept || this.has(kept[0][0])) return no("its place is taken");
        for (const [path, file] of kept) this.files.set(path, file);
        this.bin.delete(id);
        return { path: kept[0][0] };
      },
      "file.open": () => ({ tab: "tab_41", session: "ses_7" }),

      "file_tree.hide_ignored": () => ({}),
    };
  }
}

describe("the explorer's files", () => {
  const DESK = { ...VIEWS.desk, left_tab: "sessions" };
  const TABS = VIEWS.tabs;
  let disk: Disk;
  const open = async (paths = ["src/", "src/a.rs", "src/deep/", "src/deep/b.rs", "docs/", "README.md", "zoo.txt"], views: any = {}) => {
    disk = new Disk(paths.map((path) => `${REPO}/${path}`));
    rig.answers = disk.answers();
    rig.stamps = disk.stamp;
    await start(Ide, { ide_open: true, ide_tab: "tree" }, { ...VIEWS, desk: DESK, tabs: TABS, ...views });
    await settle();
    rig.keyboard = view.explorer.list;
    sent.length = 0;
  };
  const rows = () => named("TreeRow");
  const line = (rel: string) => rows().find((one) => one.args[0] === `file:${REPO}/${rel}`);
  const listed = () => rows().map((one) => one.args[0].replace(`file:${REPO}/`, ""));
  const chosen = () => rows().filter((one) => last(one, "selected")).map((one) => one.args[0].replace(`file:${REPO}/`, ""));
  const cursor = () => rows().find((one) => last(one, "cursor"))?.args[0].replace(`file:${REPO}/`, "");
  const key = async (...keys: string[]) => {
    view.explorer.jumped = undefined; // the last letter was long ago
    for (const one of keys) {
      last(named("TreeList")[0], "on_key")(one, one.length === 1 ? one : "", cx);
      await settle();
    }
  };
  const click = async (rel: string, modifiers: any = {}, click_count = 1) => (last(line(rel), "on_click")({ modifiers, click_count }, cx), settle());
  const enter = async (name: string) => {
    view.explorer.name.set_value(name);
    view.explorer.name.fire("submit");
    await settle();
  };
  const menu = () => view.explorer.menu.items.map((one: any) => one.id);
  const run = async (id: string) => {
    const item = view.explorer.menu.items.find((one: any) => one.id === id);
    if (!item || item.disabled) throw new Error(`${id} is not offered`);
    last(named("ContextMenu")[0], "on_run")(id, cx);
    await settle();
  };
  const right = async (rel: string) => (last(rel ? line(rel) : named("TreeList")[0], "on_menu")(30, 140, cx), settle());
  const drop = async (paths: string[], rel = "", copy = false) => (last(rel ? line(rel) : named("TreeList")[0], "on_drop")(paths, copy, cx), settle());
  const changes = () => sent.filter(({ type }) => !["file.list", "changes.list", "file.open", "file.find"].includes(type));
  /** An answer that is given when the test wants to. */
  const hold = (type: string) => {
    let answer!: (result: any) => void;
    answers[type] = () => new Promise((done) => (answer = done));
    return async (result: any = {}) => (answer(result), settle());
  };

  describe("the keyboard", () => {
    test("goes through the rows, in and out of folders, and to a name that is typed", async () => {
      await open();
      await key("down");
      expect([cursor(), listed()]).toEqual(["docs", ["docs", "src", "README.md", "zoo.txt"]]);
      await key("down", "right", "right", "right"); // opens it, goes in, opens that
      expect([cursor(), listed()]).toEqual(["src/deep", ["docs", "src", "src/deep", "src/deep/b.rs", "src/a.rs", "README.md", "zoo.txt"]]);
      await key("left", "left", "left"); // closes it, goes out, closes that
      expect([cursor(), listed().length]).toEqual(["src", 4]);
      await key("end");
      expect(cursor()).toBe("zoo.txt");
      await key("down", "home", "up");
      expect(cursor()).toBe("docs");
      await key("r");
      expect(cursor()).toBe("README.md");
      await key("z", "o");
      expect(cursor()).toBe("zoo.txt");
      expect(view.explorer.list.revealed).toBe(3);
    });

    test("the path, menu, open, parent and duplicate shortcuts use the chosen file", async () => {
      await open();
      await key("s", "right", "right", "cmd-up");
      expect(cursor()).toBe("src");
      await key("r", "alt-cmd-c");
      expect(copied).toBe(`${REPO}/README.md`);
      await key("shift-alt-cmd-c");
      expect(copied).toBe("README.md");
      await key("menu");
      expect(menu()).toContain("open");
      await key("cmd-down", "cmd-d");
      expect(of("file.open")).toEqual([{ type: "file.open", path: `${REPO}/README.md` }]);
      expect(of("file.copy")).toEqual([{ type: "file.copy", from: `${REPO}/README.md`, to: `${REPO}/README.md`, unique: true }]);
      expect(disk.has(`${REPO}/README copy.md`)).toBe(true);
    });

    test("the Finder action reveals only one selected row", async () => {
      await open();
      const reveal = async () => {
        setUi({ explorer_ask: { what: "finder" } });
        await settle();
      };
      await reveal();
      await key("end");
      await reveal();
      await key("shift-up");
      await reveal();
      expect(of("file.reveal_outside")).toEqual([{ type: "file.reveal_outside", path: `${REPO}/zoo.txt` }]);
    });

    test("is the tree's when the files are asked for, before they are read too", async () => {
      await open();
      rig.keyboard = null;
      setUi({ explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "docs"]);
      await key("end");
      rig.keyboard = null;
      setUi({ explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "zoo.txt"]);
      await start(Ide, { ide_open: true, ide_tab: "tree", explorer_ask: { what: "focus" } });
      await settle();
      expect([keyboard, cursor()]).toEqual([view.explorer.list, "docs"]);
    });

    test("Space looks at a file and keeps the keyboard, Enter opens it to stay and gives it away", async () => {
      await open();
      await key("r", "space");
      expect([of("file.open"), keyboard]).toEqual([[{ type: "file.open", path: `${REPO}/README.md`, preview: true }], view.explorer.list]);
      await key("enter");
      expect([of("file.open").at(-1), keyboard]).toEqual([{ type: "file.open", path: `${REPO}/README.md` }, null]);
    });

    test("the filter: ↓ goes to what it found, Enter opens the best of it, once it is found", async () => {
      await open();
      const waiting: ((said: any) => void)[] = [];
      answers["file.find"] = () => new Promise((done) => waiting.push(done));
      view.explorer.filter.set_value("b.r");
      view.explorer.filter.fire("submit");
      await settle();
      expect(of("file.open")).toEqual([]);
      waiting[0]({ root: REPO, loading: false, more: 0, paths: ["src/deep/b.rs", "web/b.rs"] });
      await settle();
      expect(of("file.open")).toEqual([{ type: "file.open", path: `${REPO}/src/deep/b.rs` }]);
      last(named("SearchInput")[0], "on_step")(1, cx);
      expect([cursor(), keyboard]).toEqual(["src/deep/b.rs", view.explorer.list]);
    });

    test("the cursor and what is chosen stay through a refresh; what is gone leaves its place to the next", async () => {
      await open();
      await key("r", "shift-down");
      expect([cursor(), chosen()]).toEqual(["zoo.txt", ["README.md", "zoo.txt"]]);
      disk.make(`${REPO}/NEWS.md`);
      poll();
      await settle();
      expect([listed().length, cursor(), chosen()]).toEqual([5, "zoo.txt", ["README.md", "zoo.txt"]]);
      disk.files.delete(`${REPO}/zoo.txt`);
      poll();
      await settle();
      expect([cursor(), chosen()]).toEqual(["README.md", ["README.md"]]);
    });

    test("ten thousand files are a page of rows, and the last is a key away", async () => {
      await open(Array.from({ length: 10_000 }, (_, i) => `f${String(i).padStart(5, "0")}`));
      expect([last(named("TreeList")[0], "rows"), rows().length]).toEqual([10_000, 60]);
      await key("end");
      expect(view.explorer.list.revealed).toBe(9_999);
      last(named("TreeList")[0], "on_range")(9_980, 10_000, cx);
      expect([listed().at(-1), rows().length, cursor()]).toEqual(["f09999", 40, "f09999"]);
      // more than the core takes together, or the window's bridge
      await key("cmd-a", "cmd-backspace", "cmd-c", "cmd-d");
      expect([changes(), board, view.explorer.list.dragged, toasts.length]).toEqual([[], [], [], 3]);
    });
  });

  describe("choosing", () => {
    test("⌘-click, ⇧-click and ⌘A; a plain click chooses one and shows it, two keep it open", async () => {
      await open();
      await click("README.md");
      expect([chosen(), of("file.open")]).toEqual([["README.md"], [{ type: "file.open", path: `${REPO}/README.md`, preview: true }]]);
      await click("docs", { platform: true });
      expect(chosen()).toEqual(["docs", "README.md"]);
      await click("docs", { platform: true });
      expect(chosen()).toEqual(["README.md"]);
      await click("README.md");
      await click("docs", { shift: true });
      expect(chosen()).toEqual(["docs", "src", "README.md"]);
      await key("cmd-a");
      expect([chosen().length, view.explorer.list.dragged.length]).toEqual([4, 4]);
      expect(line("src")!.args[3]).toBe(view.explorer.list);
      sent.length = 0;
      await click("zoo.txt", {}, 2);
      expect([of("file.open"), chosen()]).toEqual([[{ type: "file.open", path: `${REPO}/zoo.txt` }], ["zoo.txt"]]);
      expect(last(line("zoo.txt"), "drag")).toBe(`${REPO}/zoo.txt`);
    });

    test("two clicks on a folder open it, and do not close it again", async () => {
      await open();
      await click("src");
      await click("src", {}, 2);
      expect(listed()).toContain("src/a.rs");
    });

    test("all that is chosen goes to the Trash at once, a folder with what is chosen in it", async () => {
      await open();
      await click("src");
      await click("src/a.rs", { shift: true });
      await click("zoo.txt", { platform: true });
      await key("cmd-backspace");
      expect(changes()).toEqual([{ type: "file.trash", paths: [`${REPO}/src`, `${REPO}/zoo.txt`] }]);
      expect([listed(), cursor()]).toEqual([["docs", "README.md"], "README.md"]);
      await key("cmd-z");
      expect([listed().length, chosen()]).toEqual([4, ["src", "zoo.txt"]]);
    });
  });

  describe("names", () => {
    test("F2 writes over the name in its row, the end of it apart; Escape leaves it", async () => {
      await open();
      await key("r", "f2");
      const { name } = view.explorer;
      expect([name.value(), name.selected, last(line("README.md"), "field")?.drawn.component]).toEqual(["README.md", "README", "Input"]);
      await key("escape");
      expect([last(line("README.md"), "field"), keyboard]).toEqual([undefined, view.explorer.list]);
      await key("f2");
      await enter("ABOUT.md");
      expect([changes(), cursor()]).toEqual([[{ type: "file.move", from: `${REPO}/README.md`, to: `${REPO}/ABOUT.md` }], "ABOUT.md"]);
      await key("f2");
      await enter("zoo.txt");
      expect([toasts, name.value(), view.explorer.naming.op]).toEqual([[["the target already exists", "danger"]], "zoo.txt", "rename"]);
    });

    // The window refuses it, as the core has the text by the old name alone.
    test("a file with unsaved text is renamed once it is saved, or not at all", async () => {
      await open();
      const move = answers["file.move"];
      const refused = refuse("unsaved_changes", "Not renamed");
      [answers["file.move"], answers.save_and_rename] = [() => refused, (args) => ({ end: "ok", reply: move(args) })];
      const rename = { type: "file.move", from: `${REPO}/README.md`, to: `${REPO}/ABOUT.md` };
      const answer = async (yes: boolean) => (last(named("ConfirmModal", view.explorer.saving)[0], "on_close")(yes, cx), yes && last(named("ConfirmModal", view.explorer.saving)[0], "on_confirm")(cx), settle());
      await key("r", "f2");
      await enter("ABOUT.md");
      expect([view.explorer.saving.shown, changes(), last(named("ConfirmModal", view.explorer.saving)[0], "confirm_label")]).toEqual([true, [rename], "Save and rename"]);
      await answer(false);
      expect([changes(), view.explorer.name.value(), view.explorer.naming.sending, toasts]).toEqual([[rename], "ABOUT.md", false, []]);
      await enter("ABOUT.md");
      await answer(true);
      expect([changes(), cursor(), toasts]).toEqual([[rename, rename, { ...rename, type: "save_and_rename" }], "ABOUT.md", []]);
      // it could not be saved: that is said, and asked once
      answers.save_and_rename = () => ({ end: "refused", refusal: refused.refusal });
      await drop([`${REPO}/ABOUT.md`], "src");
      expect(last(named("ConfirmModal", view.explorer.saving)[0], "confirm_label")).toBe("Save and move");
      await answer(true);
      expect(toasts).toEqual([["Not renamed", "danger"]]);
    });

    test("⌘N asks for a file in the folder that is chosen, and opens it; the button by the filter too", async () => {
      await open();
      await key("s", "cmd-n");
      expect(listed().slice(0, 4)).toEqual(["docs", "src", "file-new", "src/deep"]);
      await enter(" new/mod.rs ");
      expect(changes()).toEqual([{ type: "file.create", path: `${REPO}/src/new/mod.rs` }]);
      expect([of("file.open").at(-1), chosen()]).toEqual([{ type: "file.open", path: `${REPO}/src/new/mod.rs` }, ["src/new/mod.rs"]]);
      sent.length = 0;
      press("files-new-folder");
      await settle();
      await enter("sub");
      expect([changes(), of("file.open")]).toEqual([[{ type: "file.create_folder", path: `${REPO}/src/new/sub` }], []]);
    });

    test("a click elsewhere takes a good name, and lets go of none or a bad one", async () => {
      await open();
      const { name } = view.explorer;
      for (const [text, made] of [["", 0], ["../x", 0], ["good.md", 1]] as const) {
        sent.length = 0;
        press("files-new-file");
        await settle();
        name.set_value(text);
        name.fire("blur");
        await settle();
        expect([text, changes().length, view.explorer.naming]).toEqual([text, made, null]);
      }
    });

    test("a path that leads out of the folder is not sent", async () => {
      await open();
      press("files-new-file");
      await settle();
      for (const name of ["/etc/x", "../x", "a//b", "a/./b", "a/", "a\u0007"]) {
        await enter(name);
        expect([name, changes(), last(named("Input")[0], "invalid")]).toEqual([name, [], true]);
      }
    });

    test("an answer for a name, a checkout or a drawer that was left opens nothing in what came after", async () => {
      const other = { ...FILES, root: "/work/site", checkouts: [tree("/work/site")] };
      const leave: [string, () => void][] = [
        ["Escape", () => last(named("TreeList")[0], "on_key")("escape", "", cx)],
        ["another checkout", () => show({ file_tree: other })],
        ["there and back", () => (show({ file_tree: other }), show({ file_tree: FILES }))],
        ["closed", () => setUi({ ide_open: false })],
        ["closed and opened", () => (setUi({ ide_open: false }), setUi({ ide_open: true }))],
      ];
      for (const [how, go] of leave) {
        await open();
        press("files-new-file");
        await settle();
        const late = hold("file.create");
        await enter("a.md");
        view.explorer.name.fire("submit");

        await go();
        await settle();
        expect([how, view.explorer.naming]).toEqual([how, null]);
        await late({ path: `${REPO}/a.md` });
        expect([how, of("file.create").length, of("file.open")]).toEqual([how, 1, []]);
      }
    });
  });

  describe("the menu", () => {
    test("is at the pointer, for the row it is on or for all that is chosen, and the same behind its ⋯", async () => {
      await open();
      await right("README.md");
      expect([view.explorer.menu.at, chosen()]).toEqual([[30, 140], ["README.md"]]);
      expect(menu()).toEqual(["open", "open-side", "compare", "new-file", "new-folder", "terminal", "cut", "copy", "paste", "duplicate", "copy-path", "copy-relative", "reveal", "prompt", "rename", "trash"]);
      await click("docs", { platform: true });
      await right("README.md");
      expect(chosen()).toEqual(["docs", "README.md"]); // it is one of them
      await run("copy-relative");
      expect(copied).toBe("docs\nREADME.md");
      await right("zoo.txt");
      expect(chosen()).toEqual(["zoo.txt"]);
      await run("reveal");
      expect(changes()).toEqual([{ type: "file.reveal_outside", path: `${REPO}/zoo.txt` }]);
      await right("");
      expect(menu()).toEqual(["new-file", "new-folder", "terminal", "paste", "reveal"]);
      await key("shift-f10");
      expect(menu()).toContain("trash");
    });

    test("a terminal in the folder, the paths in the prompt, the file against HEAD", async () => {
      await open(undefined, { file_tree: { ...FILES, changes: [change("README.md")] } });
      await right("src");
      await run("terminal");
      await run("prompt");
      await right("README.md");
      await run("compare");
      expect(sent.filter(({ type }) => !["file.list", "changes.list"].includes(type))).toEqual([
        { type: "shell.open", session: "ses_7", folder: `${REPO}/src` },
        { type: "terminal.send_text", tab: "tab_70", text: `'${REPO}/src' `, generated: true },
        { type: "file.open", path: `${REPO}/README.md`, preview: true },
        { type: "changes.diff_file", tab: "tab_41", with: "head" },
      ]);
      await right("zoo.txt");
      expect(view.explorer.menu.items.find((one: any) => one.id === "compare").disabled).toBe(true); // as it was committed
    });

    test("to the side is the other pane, or a new one where the file is not alone", async () => {
      const ide = (tabs: number[][]) => ({ desk: { ...DESK, left_tab: "files" }, panes: panes(tabs) });

      const cases: [string, any, any[]][] = [
        ["alone", ide([[41]]), []],
        ["with another", ide([[41, 42]]), [{ type: "pane.split", direction: "right", content: { move: "tab_41" } }]],
        ["two panes", ide([[41], [42]]), [{ type: "tab.move", tab: "tab_41", pane: "pane_2" }]],
        ["it is there", ide([[42], [41]]), []],
      ];
      for (const [name, views, wanted] of cases) {
        await open(undefined, views);
        await key("r", "cmd-enter");
        expect([name, changes()]).toEqual([name, wanted]);
      }
    });
  });

  describe("cut, copy, paste and drop", () => {
    test("a copy goes into the folder that is chosen, and beside itself in its own", async () => {
      await open();
      await key("r", "cmd-c");
      expect(board).toEqual([`${REPO}/README.md`]);
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "file.copy", from: `${REPO}/README.md`, to: `${REPO}/docs/README.md` }]);
      expect(cursor()).toBe("docs/README.md");
      await key("r", "cmd-c", "cmd-v");
      expect(disk.has(`${REPO}/README copy.md`)).toBe(true);
      await key("s", "cmd-c", "cmd-v"); // a folder does not go into itself
      expect(disk.has(`${REPO}/src copy/deep/b.rs`)).toBe(true);
    });

    test("what was cut moves once; once other files are on the clipboard it is a copy of those", async () => {
      await open();
      await key("r", "cmd-x");
      expect(last(line("README.md"), "faded")).toBe(true);
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "file.move", from: `${REPO}/README.md`, to: `${REPO}/docs/README.md` }]);
      expect([board, view.explorer.cut]).toEqual([[`${REPO}/docs/README.md`], []]);
      await key("z", "cmd-x");
      rig.board = ["/Users/me/Desktop/pic.png"]; // in the Finder
      sent.length = 0;
      await key("home", "cmd-v");
      expect(changes()).toEqual([{ type: "file.copy", from: "/Users/me/Desktop/pic.png", to: `${REPO}/docs/pic.png` }]);
    });

    test("another checkout dismisses a clash, even if Replace was just pressed", async () => {
      for (const pressed of [true, false]) {
        await open(["docs/", "docs/a.rs", "a.rs"]);
        await drop([`${REPO}/a.rs`], "docs");
        expect(view.explorer.asking.is_open()).toBe(true);
        if (pressed) press("clash-replace");
        setUi({ ide_root: "/work/site" });
        await settle();
        expect([pressed, view.explorer.asking.is_open(), changes()]).toEqual([pressed, false, []]);
      }
    });

    test("another checkout dismisses Save and move and a late yes saves nothing", async () => {
      await open();
      answers["file.move"] = () => refuse("unsaved_changes", "Not moved");
      answers.save_and_rename = () => refuse("not_now", "Too late");
      await drop([`${REPO}/README.md`], "docs");
      const { saving } = view.explorer;
      expect(saving.is_open()).toBe(true);
      const yes = last(named("ConfirmModal", saving)[0], "on_confirm");
      setUi({ ide_root: "/work/site" });
      await settle();
      yes(cx);
      await settle();
      expect([saving.is_open(), of("save_and_rename")]).toEqual([false, []]);
    });

    test("names that are taken are asked about once, for all of them", async () => {
      const say = { keep: () => last(named("FormModal")[0], "on_submit")(cx), replace: () => press("clash-replace"), skip: () => press("clash-skip"), leave: () => view.explorer.asking.leave() };
      const wanted: Record<string, any> = {
        keep: { "docs/a.rs": "old", "docs/a copy.rs": "new", "docs/b.rs": "b" },
        replace: { "docs/a.rs": "new", "docs/b.rs": "b" },
        skip: { "docs/a.rs": "old", "a.rs": "new", "docs/b.rs": "b" },
        leave: { "docs/a.rs": "old", "a.rs": "new", "b.rs": "b" },
      };
      for (const copy of [false, true]) {
        for (const [answer, go] of Object.entries(say)) {
          await open([]);
          for (const [path, text] of [["docs/a.rs", "old"], ["a.rs", "new"], ["b.rs", "b"]]) disk.make(`${REPO}/${path}`, false, text);
          poll();
          await settle();
          const before = disk.shot();
          await drop([`${REPO}/a.rs`, `${REPO}/b.rs`], "docs", copy);
          expect([answer, view.explorer.asking.shown, disk.shot()]).toEqual([answer, true, before]);
          go();
          await settle();
          const all = copy ? { "a.rs": "new", "b.rs": "b", ...wanted[answer] } : wanted[answer];
          if (copy && answer === "leave") delete all["docs/b.rs"];
          expect([copy, answer, disk.shot()]).toEqual([copy, answer, { [`${REPO}/docs`]: "", ...Object.fromEntries(Object.entries(all).map(([path, text]) => [`${REPO}/${path}`, text])) }]);
          // and all of it is undone, what was replaced too
          for (let i = 0; i < 3; i++) await key("cmd-z");
          expect([copy, answer, disk.shot()]).toEqual([copy, answer, before]);
        }
      }
    });

    test("what is put back goes to the Trash again from where it was put", async () => {
      await open(["README.md"]);
      await click("README.md");
      await key("cmd-backspace");
      // the folder was a link, and leads elsewhere since
      const { "file.restore": restore } = answers;
      answers["file.restore"] = (one) => ({ ...restore(one), path: "/real/README.md" });
      rig.stamps = (path) => disk.stamp(path.replace("/real", REPO));
      await key("cmd-z");
      sent.length = 0;
      await key("shift-cmd-z");
      expect(sent.filter((one: any) => one.type === "file.trash")).toEqual([{ type: "file.trash", paths: ["/real/README.md"] }]);
    });

    test("a file is not replaced by one that does not come after all", async () => {
      for (const copy of [false, true]) {
        for (const come of [[], ["a.rs"]]) {
          await open([]);
          for (const [path, text] of [["docs/a.rs", "old a"], ["docs/b.rs", "old b"], ["a.rs", "new a"], ["b.rs", "new b"]]) disk.make(`${REPO}/${path}`, false, text);
          poll();
          await settle();
          const before = disk.shot();
          const { "file.move": rename, "file.copy": copies, "file.trash": trash } = answers;
          // (the core tells where the folder is that a link leads to)
          answers["file.trash"] = (one) => {
            const data = trash(one);
            return { ...data, trashed: data.trashed.map(({ path, trash }: { path: string; trash: string }) => ({ path: path.replace(REPO, "/real"), trash })) };
          };
          // (the user leaves the question whether it is saved first; a copy has none)
          const comes = (one: any) => come.includes(one.from.split("/").pop());
          answers["file.move"] = (one) => (comes(one) ? rename(one) : refuse("unsaved_changes", "Not renamed"));
          answers["file.copy"] = (one) => (comes(one) ? copies(one) : refuse("not_now", "the disk is full"));
          await drop([`${REPO}/a.rs`, `${REPO}/b.rs`], "docs", copy);
          press("clash-replace");
          await settle();
          if (!copy) last(named("ConfirmModal", view.explorer.saving)[0], "on_close")(false, cx);
          await settle();
          const after = { ...before, ...(come.length > 0 && { [`${REPO}/docs/a.rs`]: "new a" }) };
          if (come.length > 0 && !copy) delete after[`${REPO}/a.rs`];
          expect([copy, come, disk.shot()]).toEqual([copy, come, after]);
          for (let i = 0; i < 3; i++) await key("cmd-z");
          Object.assign(answers, { "file.move": rename, "file.copy": copies });
          for (let i = 0; i < 3; i++) await key("cmd-z");
          expect([copy, come, disk.shot()]).toEqual([copy, come, before]);
        }
      }
    });

    test("a name is taken however its letters are written, and one of two alike is no old file to replace", async () => {
      await open(["docs/", "docs/cafe\u0301.txt"]);
      const both = async (paths: string[], answer: string) => (await drop(paths, "docs"), press(answer), settle());
      await both(["/Users/me/caf\u00e9.txt"], "clash-replace");
      expect(changes()).toEqual([{ type: "file.trash", paths: [`${REPO}/docs/cafe\u0301.txt`] }, { type: "file.copy", from: "/Users/me/caf\u00e9.txt", to: `${REPO}/docs/caf\u00e9.txt` }]);
      sent.length = 0;
      await both(["/a/x.txt", "/b/x.txt"], "clash-replace");
      expect(changes()).toEqual([{ type: "file.copy", from: "/a/x.txt", to: `${REPO}/docs/x.txt` }, { type: "file.copy", from: "/b/x.txt", to: `${REPO}/docs/x.txt`, unique: true }]);
      expect([disk.has(`${REPO}/docs/x copy.txt`), toasts]).toEqual([true, []]);
    });

    test("rows move to where they are dropped, the Finder's files are copied there", async () => {
      await open();
      await drop([`${REPO}/README.md`, `${REPO}/zoo.txt`], "src");
      expect(changes()).toEqual(["README.md", "zoo.txt"].map((name) => ({ type: "file.move", from: `${REPO}/${name}`, to: `${REPO}/src/${name}` })));
      sent.length = 0;
      await drop(["/Users/me/pic.png"], "src/a.rs"); // on a file: in its folder
      await drop(["/Users/me/pic.png"]);
      expect(changes()).toEqual(["src/", ""].map((folder) => ({ type: "file.copy", from: "/Users/me/pic.png", to: `${REPO}/${folder}pic.png` })));
      // nowhere else, into itself, and a tab
      sent.length = 0;
      await drop([`${REPO}/src`]);
      await drop([`${REPO}/src`], "src/deep");
      await drop(["/deckhand-tab/71/zsh"], "src");
      expect([changes(), toasts]).toEqual([[], [["src cannot go into itself", "warning"]]]);
    });

    test("paths are typed so that no shell reads more in them", () => {
      expect(pathsToType(["/a b/it's", "-rf"])).toBe(`'/a b/it'\\''s' './-rf' `);
      expect(pathsToType([`${REPO}/src/a.rs`, `${REPO}/a;b`, "/etc/x", `${REPO}/#x`], { agent: true, cwd: REPO })).toBe("src/a.rs 'a;b' '/etc/x' './#x' ");
      expect(pathsToType(["/a\nrm"])).toBe("");
    });
  });

  describe("undo", () => {
    test("whatever was done, undoing all of it is how it was, and doing it again is how it became", async () => {
      let seed = 7;
      const pick = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
      const kinds = new Set<string>();
      await start(Ide, { ide_open: false });
      for (let round = 0; round < 60; round++) {
        disk = new Disk(["src/", "src/a", "src/deep/b", "docs/", "c", "d"].map((path) => `${REPO}/${path}`));
        rig.answers = disk.answers();
        rig.stamps = disk.stamp;
        const ops = new Ops(view.explorer.ide.send, () => {});
        const shots = [disk.shot()];
        for (let i = 0; i < 8; i++) {
          const paths = [...disk.files.keys()];
          const one = paths[pick(paths.length)];
          const folders = [REPO, ...paths.filter((path) => disk.files.get(path)!.dir && !path.startsWith(one))];
          const into = folders[pick(folders.length)];
          const before = ops.of(REPO).undo.length;
          const kind = ["create", "folder", "move", "copy", "trash"][pick(5)];
          if (!one && ["move", "copy", "trash"].includes(kind)) continue;
          if (kind === "create" || kind === "folder") await done(ops.create(REPO, `${into}/n${i}`, kind === "folder"));
          if (kind === "move") await done(ops.move(REPO, [{ from: one, to: `${into}/m${i}` }]));
          if (kind === "copy") await done(ops.copy(REPO, [{ from: one, to: `${into}/k${i}` }, { from: one, to: one, unique: true }]));
          if (kind === "trash") await done(ops.trash(REPO, [one]));
          if (ops.of(REPO).undo.length > before) shots.push(disk.shot()), kinds.add(kind);
        }
        for (const turn of [0, 1]) {
          for (let i = shots.length - 2; i >= 0; i--) expect([round, turn, i, (await done(ops.back(REPO, "undo")), disk.shot())]).toEqual([round, turn, i, shots[i]]);
          for (let i = 1; i < shots.length; i++) expect([round, turn, i, (await done(ops.back(REPO, "redo")), disk.shot())]).toEqual([round, turn, i, shots[i]]);
        }
      }
      expect([kinds.size, toasts]).toEqual([5, []]);
    }, 60_000); // 60 full histories and two undo/redo cycles each, now over the wire.

    test("what somebody wrote to since stays, and so does what took a file's place", async () => {
      await open();
      const refuses = async (change: () => void, why: string) => {
        change();
        const before = disk.shot();
        toasts.length = 0;
        await key("cmd-z");
        expect([toasts, disk.shot()]).toEqual([[[expect.stringContaining(why), expect.any(String)]], before]);
      };
      press("files-new-file");
      await settle();
      await enter("new.md");
      await refuses(() => (disk.files.get(`${REPO}/new.md`)!.text = "words"), "new.md changed since");
      await key("r", "f2");
      await enter("moved.md");
      await refuses(() => disk.make(`${REPO}/README.md`), "already exists"); // the core's own word
      await refuses(() => disk.make(`${REPO}/moved.md`), "moved.md is another file now");
      await key("z", "cmd-backspace");
      await refuses(() => disk.make(`${REPO}/zoo.txt`), "its place is taken");
      disk.files.delete(`${REPO}/zoo.txt`);
      // where the system does not say which file one is
      rig.stamps = (path) => disk.stamp(path) && { ...disk.stamp(path), file: null };
      press("files-new-file");
      await settle();
      await enter("untold.md");
      await refuses(() => {}, "files cannot be told apart");
      [rig.stamps] = [disk.stamp, view.explorer.ops.of(REPO).undo.pop()];
      await key("cmd-z"); // and can be tried again
      expect(disk.has(`${REPO}/zoo.txt`)).toBe(true);
    });

    test("each of several is known as it was made, whatever happens to it while the rest are", async () => {
      await open();
      const { ops } = view.explorer;
      const own = answers["file.copy"];
      answers["file.copy"] = (request) => {
        if (request.to.endsWith("big")) disk.files.get(`${REPO}/small`)!.text = "words"; // saved in an editor
        return own(request);
      };
      await done(ops.copy(REPO, [{ from: "/a/small", to: `${REPO}/small` }, { from: "/a/big", to: `${REPO}/big` }]));
      await done(ops.back(REPO, "undo"));
      expect([disk.has(`${REPO}/small`), toasts]).toEqual([true, [["Not undone: small changed since", "warning"]]]);
    });

    test("twenty of them are kept, for each checkout, and a new one ends what could be done again", async () => {
      await open([]);
      const { ops } = view.explorer;
      for (let i = 0; i < 25; i++) await done(ops.create(REPO, `${REPO}/n${i}`, false));
      expect([ops.of(REPO).undo.length, ops.of("/work/site").undo.length]).toEqual([20, 0]);
      await done(ops.back(REPO, "undo"));
      expect(ops.next(REPO, "redo")).toBe("Put n24 back");
      await done(ops.create(REPO, `${REPO}/other`, false));
      expect(ops.next(REPO, "redo")).toBe("");
    });

    test("one thing at a time", async () => {
      await open();
      const answer = hold("file.copy");
      await right("README.md");
      await run("duplicate");
      expect(last(line("README.md"), "busy")).toBe(true);
      await key("cmd-backspace");
      expect([changes().length, toasts]).toEqual([1, [["Another file operation is still running", "warning"]]]);
      await answer({ path: `${REPO}/README copy.md`, copied: 1, failed: [], skipped: [{ path: ".env", why: "a credential: not copied" }] });
      expect([last(line("README.md"), "busy"), toasts.at(-1)]).toEqual([false, ["Left out of the copy: .env", "warning"]]);
    });
  });

  describe("the file in front", () => {
    const FRONT = { desk: { ...DESK, left_tab: "files", tab: "tab_41" }, panes: panes([[41]]) };

    test("is marked when it is asked for, in the folders it is in", async () => {
      await open(undefined, FRONT);
      const ask = async (what: string, n: number) => (setUi({ explorer_ask: { what, n } }), settle());
      await ask("reveal", 1);
      expect([cursor(), listed().includes("src/deep/b.rs")]).toEqual(["src/deep/b.rs", true]);
      await ask("collapse", 2);
      expect(listed()).toHaveLength(4);
      await ask("reveal", 3);
      expect(cursor()).toBe("src/deep/b.rs");
      // each is asked once
      expect(store.getState().ui.explorer_ask).toBeUndefined();
      sent.length = 0;
      setUi({ ide_tab: "changes" });
      await settle();
      expect(of("doc.state")).toEqual([]);
    });

    test("is followed only when the user has it so", async () => {
      await open(undefined, FRONT);
      expect(of("doc.state")).toEqual([]);
      press("files-more");
      await run("follow");
      expect(cursor()).toBe("src/deep/b.rs");
      press("files-more");
      expect(view.explorer.menu.items.find((one: any) => one.id === "follow").checked).toBe(true);
    });
  });
});

describe("the changes", () => {
  const open = async (files = FILES, tabs = VIEWS.tabs) => {
    await start(Ide, { ide_open: true, ide_tab: "changes" }, { ...VIEWS, file_tree: files, tabs });
    await settle();
  };
  const groups = () => named("Section").map((one) => [one.args[0], last(one, "count")]);

  test("are in groups with counts; a partly staged file is in two, one of the branch's commits in a folded one", async () => {
    await open();
    expect(groups()).toEqual([["Staged", 1], ["Unstaged", 2], ["Untracked", 1], ["Committed", 1]]);
    expect(named("Badge").map((one) => one.args[0])).toEqual(["M", "M", "D", "?"]);
    expect(named("Text", "+3")).toHaveLength(2);
    expect(named("Text", "-8")).toHaveLength(1);
    for (const files of [uncommitted(CHANGED), []]) for (const file of files) expect(changeGroups(files).some((group: any) => group.files.includes(file))).toBe(true);
  });

  /** The rows of the changes that are marked, by their group. */
  const marked = () => named("Row").filter((one) => last(one, "id")?.startsWith("change:") && last(one, "selected")).map((one) => last(one, "id").slice(7));
  const key = (keystroke: string) => draw().map((one) => last(one, "on_key_down")).find(Boolean)({ keystroke }, cx);
  /** The core's view once it has the change chosen. */
  const chosen = (path: string, staged = false) => ({ ...FILES, selected: { file: CHANGED.find((row) => row.file.path === path)!.file, scope: "uncommitted", staged } });

  test("a press shows it in the big area, whichever half of it, and never in the drawer", async () => {
    await open();
    const [staged, unstaged] = named("Row").filter((one) => last(one, "label") === "src/a.rs");
    last(staged, "on_click")({}, cx);
    expect(marked()).toEqual(["staged:modified:src/a.rs"]); // at once
    await settle();
    last(unstaged, "on_click")({}, cx);
    await settle();
    const select = (staged: boolean) => ({ type: "changes.select", tab: "tab_30", change: { file: CHANGED[0].file, scope: "uncommitted", staged } });
    expect(sent).toEqual([select(true), select(false)]);
    expect(marked()).toEqual(["unstaged:modified:src/a.rs"]); // taken, and the view that says so is yet to come
    // then it is marked as the core has it
    show({ file_tree: { ...chosen("src/a.rs", true), diff: { text: "@@ -1 +1 @@\n-old\n+new", loading: false } } });
    await settle();
    expect(marked()).toEqual(["staged:modified:src/a.rs"]);
    expect(named("Text", "+new")).toEqual([]);
    show({ file_tree: FILES });
    await settle();
    expect(marked()).toEqual([]);
    // one that is refused is not marked
    answers["changes.select"] = () => (refuse("not_now", "that file no longer has changes"));
    last(row("new.md"), "on_click")({}, cx);
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    await settle();
    expect(marked()).toEqual([]);
  });

  test("the arrow keys go through the list from the one that is shown, and keep the keyboard", async () => {
    await open();
    const went = async (...keys: string[]) => {
      sent.length = 0;
      for (const one of keys) {
        key(one);
        await settle();
      }
      expect(view.keys.is_focused()).toBe(true);
      return sent.map((one) => [one.change.file.path, one.change.staged]);
    };
    view.keys.focus();
    expect(await went("up")).toEqual([["src/a.rs", true]]);
    expect(await went("up")).toEqual([]); // that is the first
    expect(await went("down", "down", "down", "down")).toEqual([["src/a.rs", false], ["src/gone.rs", false], ["new.md", false]]);
    expect(await went("up")).toEqual([["src/gone.rs", false]]);
    expect(await went("enter")).toEqual([["src/gone.rs", false]]); // its tab was closed, say
    expect(await went("left", "cmd-down")).toEqual([]);
    // it is committed: the next one took its place
    show({ file_tree: { ...FILES, changes: CHANGED.filter((file) => file.file.path !== "src/gone.rs") } });
    await settle();
    expect(await went("down")).toEqual([["new.md", false]]);
    // on a button of a row, Enter is the button's
    rig.keyboard = null;
    sent.length = 0;
    key("enter");
    await settle();
    expect(sent).toEqual([]);
  });

  test("what the branch committed unfolds, and is looked at like the rest but not staged", async () => {
    await open();
    expect(row("old.rs")).toBeUndefined();
    press("commits-fold");
    last(row("old.rs"), "on_click")({}, cx);
    await settle();
    expect(sent).toEqual([{ type: "changes.select", tab: "tab_30", change: { file: CHANGED[3].file, scope: "committed", staged: false } }]);
    expect(["stage", "revert", "unstage"].map((id) => button(`${id}:committed:added:old.rs`))).toEqual([undefined, undefined, undefined]);
    // a file that was committed and changed again is two
    const both = [change("old.rs"), CHANGED[3]];
    show({ file_tree: { ...FILES, changes: both, selected: { file: CHANGED[3].file, scope: "committed", staged: false } } });
    await settle();
    expect(marked()).toEqual(["committed:added:old.rs"]);
    key("space");
    key("k");
    await settle();
    expect(sent.slice(1).map((one) => [one.type, one.change.scope])).toEqual([["changes.select", "uncommitted"]]);
  });

  test("J, K and the buttons go through the files; Space stages one and goes on to the next", async () => {
    await open();
    view.keys.focus();
    for (const go of [() => key("j"), () => key("j"), () => key("k"), () => press("change-next")]) {
      go();
      await settle();
    }
    expect(sent.map((one) => [one.change.file.path, one.change.staged])).toEqual([["src/a.rs", true], ["src/a.rs", false], ["src/a.rs", true], ["src/a.rs", false]]);
    sent.length = 0;
    key("space");
    await settle();
    expect(sent.map((one) => [one.type, (one.file ?? one.change.file).path])).toEqual([["changes.stage", "src/a.rs"], ["changes.select", "src/gone.rs"]]);
    // one that is refused stays the one that is chosen
    answers["changes.stage"] = () => (refuse("not_now", "no"));
    sent.length = 0;
    key("space");
    await settle();
    expect(sent.map((one) => one.type)).toEqual(["changes.stage"]);
  });

  test("a whole group is staged a file at a time, without conflicts and secrets, and can be stopped", async () => {
    const more = ["b.rs", "c.rs", "d.rs"].map((path) => change(path));
    const odd = [change("both.rs", "conflicted"), change(".env", "modified", { credential: true })];
    await open({ ...FILES, changes: [CHANGED[0], ...more, ...odd] });
    const held: any[] = [];
    answers["changes.stage"] = () => new Promise((done) => held.push(done));
    press("all:unstaged");
    await settle();
    expect(of("changes.stage").map((one) => one.file.path)).toEqual(["src/a.rs"]); // the core does one at a time
    expect(last(button("stage:unstaged:modified:b.rs"), "disabled")).toBe(true);
    held[0]({});
    await settle();
    press("all:unstaged"); // enough
    held[1](refuse("not_now", "the index is locked"));
    await settle();
    expect(of("changes.stage").map((one) => [one.file.path, one.file.state])).toEqual([["src/a.rs", "modified"], ["b.rs", "modified"]]);
    expect(toasts.map(([text]) => text)).toEqual(["b.rs: the index is locked", "Left out, stage by itself: both.rs, .env"]);
    press("all:staged");
    await settle();
    expect(of("changes.unstage")).toEqual([{ type: "changes.unstage", tab: "tab_30", file: { path: "src/a.rs", state: "modified" } }]);
  });

  test("of several chosen before the tab is there, only the last is shown", async () => {
    let opened: any;
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: CHANGED });
    answers["changes.open"] = () => new Promise((done) => (opened = () => done({ tab: "tab_31", session: "ses_7" })));
    await open({ ...FILES, changes: [] }, {});
    last(row("src/gone.rs"), "on_click")({}, cx);
    await settle();
    const first = opened;
    last(row("new.md"), "on_click")({}, cx);
    opened();
    await settle();
    expect(first).toBe(opened);
    await settle();
    expect(of("changes.select").map((one) => one.change.file.path)).toEqual(["new.md"]);
  });

  test("once staged, the mark follows the file to its other half", async () => {
    await open(chosen("new.md"));
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    const files = [change("new.md", "added", { staged: "all" })];
    show({ file_tree: { ...FILES, changes: files, selected: { file: files[0].file, scope: "uncommitted", staged: true } } });
    await settle();
    expect(marked()).toEqual(["staged:added:new.md"]);
  });

  describe("with none of this Mac's sessions on screen", () => {
    const NO_TAB = { ...FILES, changes: [] };
    const DECK = { left_tab: "files", project: "prj_1", atlas_open: false };
    const FOLDER = { ...SESSIONS[0], session: "ses_12", main: undefined, folder: REPO, used: 1 };
    const AGENT = { ...SESSIONS[0], folder: REPO };
    const without = async (files: any[], open: any[] = [], more: any = {}) => {
      sent.length = toasts.length = 0;
      answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files, ...more.listed });
      answers["changes.open"] ??= () => ({ tab: "tab_31", session: "ses_7" });
      await start(Ide, { ide_open: true, ide_tab: "changes", ...more.ui }, { ...VIEWS, desk: DECK, sessions: sessions(open), tabs: {}, file_tree: NO_TAB, ...more.views });
      await settle();
    };
    const click = (path: string) => last(row(path), "on_click")({}, cx);
    const did = () => sent.filter((one) => one.type !== "changes.list");
    const select = (path: string) => ({ type: "changes.select", tab: "tab_31", change: { file: CHANGED.find((one) => one.file.path === path)!.file, scope: "uncommitted", staged: false } });
    const told = () => (store.getState().ui.ide_note as { title: string } | undefined)?.title;

    test("one of the folder's own is asked for by its id, the core's Files session first", async () => {
      const away = { ...AGENT, session: "ses_9@00000000000000a2", used: 99 };
      const cases: [any[], number, any?][] = [
        [[AGENT, FOLDER, away], 12],
        [[{ ...AGENT, session: "ses_6", used: 3 }, AGENT, away, { ...AGENT, session: "ses_5", folder: "/work/site", used: 50 }], 7],
        [[{ ...away }, AGENT], 7, { views: { desk: { ...DECK, session: away.session } }, ui: { ide_root: REPO } }],
      ];
      for (const [open, session, more] of cases) {
        await without(CHANGED, open, more);
        click("src/gone.rs");
        await settle();
        expect(did()).toEqual([{ type: "changes.open", session: `ses_${session}`, path: REPO }, select("src/gone.rs")]);
      }
    });

    test("a changed file is opened when there is none, once, and stays: no tab is closed or replaced", async () => {
      let opened: any;
      answers["file.open"] = () => new Promise((done) => (opened = () => ((rig.keyboard = null), show({ desk: { ...DECK, session: "ses_12" } }), done({ tab: "tab_55", session: "ses_7" }))));
      for (const [path, file] of [["new.md", "new.md"], ["src/gone.rs", "src/a.rs"]]) {
        await without(CHANGED);
        click(path);
        await settle();
        click("src/gone.rs"); // before the first is answered
        opened();
        await settle();
        expect(did()).toEqual([{ type: "file.open", path: `${REPO}/${file}` }, { type: "changes.open", path: REPO }, select("src/gone.rs")]);
        expect(view.keys.is_focused()).toBe(true); // the file had taken the keyboard
      }
    });

    test("the drawer stays in the folder that was asked for, though its session comes on screen", async () => {
      answers["file.open"] = () => (show({ desk: { ...DECK, session: "ses_12" } }), { tab: "tab_55", session: "ses_7" });
      await without(CHANGED, [], { ui: { ide_root: "/work/site" } });
      click("new.md");
      await settle();
      expect([did().map((one) => one.type), store.getState().ui.ide_root]).toEqual([["file.open", "changes.open", "changes.select"], "/work/site"]);
    });

    test("in a folder of a repository, it is a file of that folder", async () => {
      const files = ["api/x.go", "apps/web/a.ts", "apps/web/b.ts"].map((path) => change(path));
      const at = (root: string, listed: any) => without(files, [], { listed, views: { file_tree: { ...NO_TAB, root, checkouts: [] } } });
      await at("/work/mono/apps/web", { root: "/work/mono" });
      click("api/x.go");
      await settle();
      expect(of("file.open")).toEqual([{ type: "file.open", path: "/work/mono/apps/web/a.ts" }]);
      // the core has the folder by its real name
      await at("/tmp/mono", { root: "/private/tmp/mono" });
      click("api/x.go");
      await settle();
      expect(of("file.open")).toEqual([{ type: "file.open", path: "/private/tmp/mono/api/x.go" }]);
    });

    test("nothing is opened when no file of it can be: the big area says so, until that is no longer so", async () => {
      const closed = [CHANGED[1], change(".env", "untracked", { credential: true }), change("a.bin", "untracked", { binary: true }), change("sub/", "untracked")];
      const press_it = async () => {
        await without(closed);
        click("src/gone.rs");
        await settle();
        expect([did(), told(), marked()]).toEqual([[], "deckhand has no session yet", []]);
      };
      await press_it();
      for (const gone of [() => setUi({ ide_tab: "tree" }), () => setUi({ ide_open: false }), () => setUi({ ide_root: "/work/site" }), () => show({ desk: { ...DECK, session: "ses_7" } })]) {
        await press_it();
        gone();
        await settle();
        expect(told()).toBeUndefined();
      }
      // so it does when the core refuses the file, which says why
      answers["file.open"] = () => (refuse("not_now", "Open a session to open files outside a project"));
      await without(CHANGED);
      press("stage:unstaged:modified:src/a.rs");
      await settle();
      expect([did().map((one) => one.type), told(), toasts]).toEqual([["file.open"], "deckhand has no session yet", [["Open a session to open files outside a project", "danger"]]]);
      // and the next try starts without it
      answers["file.open"] = () => ({ tab: "tab_55", session: "ses_7" });
      click("new.md");
      await settle();
      expect(told()).toBeUndefined();
    });

    test("a checkout that was left while its session was made gets no Changes tab", async () => {
      let opened: any;
      answers["file.open"] = () => new Promise((done) => (opened = () => done({ tab: "tab_55", session: "ses_7" })));
      await without(CHANGED);
      click("new.md");
      await settle();
      setUi({ ide_root: "/work/site" });
      opened();
      await settle();
      expect(did().map((one) => one.type)).toEqual(["file.open"]);
    });
  });

  test("what is chosen in one checkout is not in the next", async () => {
    const listed = [CHANGED[0], CHANGED[1], CHANGED[2]];
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: listed });
    // taken by the core, whose view does not move
    await open();
    last(row("new.md"), "on_click")({}, cx);
    await settle();
    expect(marked()).toEqual(["untracked:untracked:new.md"]);
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(marked()).toEqual([]);
    answers["changes.open"] = () => ({ tab: "tab_31", session: "ses_7" });
    key("down"); // from the top, not from where it was in the other
    await settle();
    expect(of("changes.select").at(-1)).toMatchObject({ tab: "tab_31", change: { file: { path: "src/a.rs" }, staged: true } });
    // on its way still
    let opened: any;
    answers["changes.open"] = () => new Promise((done) => (opened = () => done({ tab: "tab_31", session: "ses_7" })));
    await open({ ...FILES, changes: [] }, {});
    sent.length = 0;
    last(row("new.md"), "on_click")({}, cx);
    setUi({ ide_root: "/work/site" });
    await settle();
    expect(marked()).toEqual([]);
    opened();
    await settle();
    expect([of("changes.select"), marked()]).toEqual([[], []]);
  });

  test("without a Changes tab in front they are asked for, and one is opened to act", async () => {
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [change("b.rs", "modified", { staged: "partly", added: 2, removed: 0 })] });
    answers["changes.open"] = () => ({ tab: "tab_31", session: "ses_7" });
    await open({ ...FILES, changes: [] }, {});
    expect(sent[0]).toEqual({ type: "changes.list", path: REPO });
    expect(groups()).toEqual([["Staged", 1], ["Unstaged", 1]]);
    last(row("b.rs"), "on_click")({}, cx);
    await settle();
    expect(of("changes.open")).toEqual([{ type: "changes.open", path: REPO }]);
    expect(of("changes.select").map((one) => one.tab)).toEqual(["tab_31"]);
  });

  describe("of a project in a folder of its repository", () => {
    const TOP = "/work/mono";
    const AT = `${TOP}/apps/web`;
    const CHANGE = change("apps/web/src/a.ts", "modified", { staged: "partly" });
    const inside = (root: string, checkouts: string[] = [TOP]) => open({ ...FILES, root, checkouts: checkouts.map((path) => tree(path)), changes: [CHANGE] }, { ...VIEWS.tabs, tab_30: changesTab(TOP) });

    test("are the repository's: its tab is used again", async () => {
      await inside(AT);
      expect(groups()).toEqual([["Staged", 1], ["Unstaged", 1]]);
      last(row(CHANGE.file.path), "on_click")({}, cx);
      await settle();
      press(`stage:unstaged:modified:${CHANGE.file.path}`);
      await settle();
      expect(sent.map((one) => [one.type, one.tab])).toEqual([["changes.select", "tab_30"], ["changes.stage", "tab_30"]]);
    });

    test("are never those of a repository it is not in, or of one around its own", async () => {
      const cases: [string, string[]][] = [
        ["/work/mono-two", []],
        [`${TOP}/.worktrees/fix`, [TOP, `${TOP}/.worktrees/fix`]],
      ];
      for (const [root, worktrees] of cases) {
        sent.length = 0;
        answers["changes.open"] = () => ({ tab: "tab_31", session: "ses_7" });
        answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [change("b.rs")] });
        await inside(root, worktrees);
        press("stage:unstaged:modified:b.rs");
        await settle();
        expect([of("changes.open"), of("changes.stage").map((one) => one.tab)]).toEqual([[{ type: "changes.open", path: root }], ["tab_31"]]);
      }
      // both open: the deepest
      expect(repoRoot(`${TOP}/vendor/lib/src`, undefined, [{ root: `${TOP}/vendor/lib` }, { root: TOP }])).toBe(`${TOP}/vendor/lib`);
      expect([repoRoot(TOP, undefined, [{ root: AT }]), repoRoot("", FILES), repoRoot(AT, undefined)]).toEqual(["", "", ""]);
    });
  });

  test("stage, unstage and revert name the entry; the core asks before it reverts", async () => {
    await open();
    core.asksFirst("changes.discard", "Discard?");
    for (const id of ["unstage:staged:modified:src/a.rs", "stage:unstaged:deleted:src/gone.rs", "revert:untracked:untracked:new.md"]) {
      press(id);
      expect(last(button(id), "loading")).toBe(true); // and nothing else can start
      press("stage:unstaged:modified:src/a.rs");
      await settle();
    }
    expect(sent).toEqual([
      { type: "changes.unstage", tab: "tab_30", file: { path: "src/a.rs", state: "modified" } },
      { type: "changes.stage", tab: "tab_30", file: { path: "src/gone.rs", state: "deleted" } },
      { type: "changes.discard", tab: "tab_30", file: { path: "new.md", state: "untracked" }, trash: true },
    ]);
    expect(core.asks()).toHaveLength(1);
    core.userAnswers(core.asks()[0], false);
    await settle();
    expect(toasts).toEqual([]);
  });

  test("revert allows Trash for new names, not for ordinary edits or deletions", async () => {
    await open({ ...FILES, changes: [...CHANGED, change("add.rs", "added", { staged: "partly" }), change("to.rs", "renamed", { staged: "partly", from: "from.rs" })] });
    for (const id of ["added:add.rs", "renamed:to.rs", "modified:src/a.rs", "deleted:src/gone.rs"]) {
      press(`revert:unstaged:${id}`);
      await settle();
    }
    expect(of("changes.discard").map(({ file, trash }) => [file.state, trash ?? false])).toEqual([["added", true], ["renamed", true], ["modified", false], ["deleted", false]]);
  });

  test("offline or denied actions keep the list and draft, even for a stale press", async () => {
    await open();
    view.message.set_value("Preserve this");
    const submit = last(button("commit"), "on_click");
    for (const state of ["offline", "connected"]) {
      setUi({ core: { state } });
      if (state === "connected") show({ actions: { can: [] } });
      await settle();
      expect(last(button("commit"), "disabled")).toBe(true);
      expect(last(button("stage:unstaged:modified:src/a.rs"), "disabled")).toBe(true);
      submit({}, cx);
      key("cmd-enter");
      await settle();
      expect([sent, view.message.value(), groups()[0]]).toEqual([[], "Preserve this", ["Staged", 1]]);
    }
    show({ actions: { can: ["changes.commit"] } });
    await settle();
    press("commit");
    await settle();
    expect(sent).toEqual([{ type: "changes.commit", tab: "tab_30", message: "Preserve this" }]);
  });

  test("revoking stage during a batch stops the remaining files", async () => {
    await open();
    core.on("changes.stage", () => (show({ actions: { can: ["changes.list"] } }), {}));
    press("all:unstaged");
    await settle();
    expect(sent).toEqual([{ type: "changes.stage", tab: "tab_30", file: CHANGED[0].file }]);
    expect(last(button("all:unstaged"), "disabled")).toBe(true);
  });

  test("a commit needs a message and something staged, and keeps the message when it is refused", async () => {
    await open();
    const disabled = () => last(button("commit"), "disabled");
    expect(disabled()).toBe(true);
    view.message.set_value("Fix it ");
    expect(disabled()).toBe(false);
    answers["changes.commit"] = () => (refuse("not_now", "the hook said no"));
    press("commit");
    await settle();
    expect([view.message.value(), toasts]).toEqual(["Fix it ", [["the hook said no", "danger"]]]);
    rig.answers = {};
    // ⌘Return commits from the message and from the list
    key("cmd-enter");
    await settle();
    expect(of("changes.commit").at(-1)).toEqual({ type: "changes.commit", tab: "tab_30", message: "Fix it" });
    expect(view.message.value()).toBe("");
    view.message.set_value("More");
    show({ file_tree: { ...FILES, changes: CHANGED.slice(1) } });
    await settle();
    expect(disabled()).toBe(true);
    key("cmd-enter");
    await settle();
    expect(of("changes.commit")).toHaveLength(2);
  });

  test("none, still reading, and no repository", async () => {
    await open({ ...FILES, changes: [] });
    expect(titles()).toEqual(["No changes"]);
    show({ file_tree: { ...FILES, changes: [], loading: true } });
    await settle();
    expect(titles()).toEqual(["Reading the changes…"]);
    answers["changes.list"] = () => (refuse("not_now", "not in a git repository"));
    await open({ ...FILES, changes: [] }, {});
    expect(titles()).toEqual(["No changes to show"]);
    expect(toasts).toEqual([]);
  });
});

test("a file that is dropped on the commit message is taken for nothing, so the window does not open it", async () => {
  await start(Ide, { ide_open: true, ide_tab: "changes" });
  await settle();
  const box = draw().find((one) => one.component === "div" && all({ drawn: one }).some((inside) => inside.component === "TextArea") && last(one, "on_drop"))!;
  last(box, "on_drop")({ paths: ["/tmp/a.txt"] }, cx);
  expect(toasts).toEqual([]);
});

describe("the search", () => {
  const FOUND = [
    { path: `${REPO}/docs/b.md`, rel: "docs/b.md", count: 1, hits: [{ line: 3, column: 3, text: "A needle.", at: [2, 8] }] },
    { path: `${REPO}/src/a.rs`, rel: "src/a.rs", count: 2, hits: [{ line: 12, column: 9, text: "let needle = 1;", at: [4, 10] }, { line: 40, column: 1, text: "needles();", at: [0, 6] }] },
  ];
  const search = () => view.search;
  const open = async (ui = {}) => {
    await start(Ide, { ide_open: true, ide_tab: "search", ...ui });
    await settle();
  };
  const find = async (text: string, found: any[] = FOUND, more = false) => {
    search().words.set_value(text);
    await typed();
    if (found.length > 0) looks.at(-1)!.say({ files: found });
    looks.at(-1)!.say({ done: true, more });
    looks.at(-1)!.say(null);
    await settle();
  };
  const rows = () => search().list.rows.map((one: any) => one.id);
  const opened = () => of("file.open").map(({ path, line, column, preview }) => [path.slice(REPO.length + 1), line, column, preview]);

  test("looks once the typing stops, and shows by file what comes, as it comes", async () => {
    await open();
    expect([search().words.focused, titles()]).toEqual([1, ["Search this project"]]);
    for (const text of ["n", "need", "needle"]) search().words.set_value(text);
    expect(looks).toEqual([]);
    await typed();
    expect(looks.map((one) => one.request)).toEqual([{ type: "search", root: REPO, text: "needle", case: false, word: false, regex: false, ignored: false, include: "", exclude: "" }]);
    expect(titles()).toEqual(["Searching…"]);
    looks[0].say({ files: FOUND.slice(0, 1) });
    await settle();
    expect(rows()).toEqual(["/docs/b.md", "docs/b.md:3:3"]);
    const [, { hits, ...file }] = FOUND; // in two portions
    looks[0].say({ files: [{ ...file, hits: hits.slice(0, 1) }] });
    looks[0].say({ files: [{ ...file, rest: true, hits: hits.slice(1) }] });
    looks[0].say({ done: true, more: true });
    await settle();
    expect(rows()).toEqual(["/docs/b.md", "docs/b.md:3:3", "/src/a.rs", "src/a.rs:12:9", "src/a.rs:40:1"]);
    expect(search().list.rows[3]).toMatchObject({ label: "let needle = 1;", at: [4, 10], lead: "12" });
    expect(named("Text", "3+")).toHaveLength(1);
    expect(sent).toEqual([]);
  });

  test("a great many come in, and a file at the top is in no folder", async () => {
    await open();
    const hits = Array.from({ length: 400 }, (_, i) => ({ line: i + 1, column: 1, text: "needle", at: [0, 6] }));
    await find("needle", [{ path: `${REPO}/README.md`, rel: "README.md", count: 400, hits }]);
    expect(rows()).toHaveLength(401);
    expect(search().list.rows[0]).toMatchObject({ label: "README.md", detail: "" });
    expect(named("Text", "400 in 1 file")).toHaveLength(1);
  });

  test("the next key stops it, and what it still says is for nobody", async () => {
    await open();
    await find("needle");
    search().words.set_value("other");
    await typed();
    const [, other] = looks;
    expect(rows()).toHaveLength(5); // until there is another answer
    search().words.set_value("others");
    expect(other.stopped).toBe(true);
    other.say({ files: FOUND.slice(0, 1) });
    await settle();
    expect(rows()).toHaveLength(5);
    search().words.fire("submit"); // at once, and it opens nothing of the old ones
    expect([looks.length, opened()]).toEqual([3, []]);
    looks[2].say({ done: true, more: false });
    looks[2].say(null);
    await settle();
    expect([rows(), titles()]).toEqual([[], ["No matches"]]);
  });

  test("the switches and the globs are part of what it asks, and what is wrong is said", async () => {
    await open();
    await find("needle");
    for (const id of ["search-case", "search-word", "search-regex", "search-files"]) press(id);
    last(named("Switch", "search-ignored")[0], "on_change")(true, cx);
    search().include.set_value("src/**");
    search().exclude.set_value("*.lock");
    await typed();
    expect(looks).toHaveLength(2);
    expect(looks[1].request).toMatchObject({ case: true, word: true, regex: true, ignored: true, include: "src/**", exclude: "*.lock" });
    looks[1].say({ error: "unclosed group" });
    await settle();
    expect([last(named("SearchInput")[0], "invalid"), named("Text", "unclosed group").length, rows()]).toEqual([true, 1, []]);
    press("search-files"); // folds the fields away, which asks nothing
    await typed();
    expect(looks).toHaveLength(2);
  });

  test("a row opens at its line and column, by a press, by Enter and by F4 from anywhere", async () => {
    await open();
    await find("needle");
    last(named("RowList")[0], "on_open")("src/a.rs:40:1", false, cx);
    expect(opened()).toEqual([["src/a.rs", 40, 1, true]]);
    search().words.fire("submit");
    last(named("SearchInput")[0], "on_step")(1, cx);
    expect(search().list.selected()).toBe("/src/a.rs"); // the arrows go over the names of the files too
    setUi({ ide_open: false });
    for (const step of ["1 1", "2 1", "3 -1"]) {
      setUi({ ide_search_step: step });
      await settle();
    }
    expect(opened().slice(1)).toEqual([["docs/b.md", 3, 3, true], ["src/a.rs", 12, 9, true], ["src/a.rs", 40, 1, true], ["src/a.rs", 12, 9, true]]);
    expect(store.getState().ui.ide_open).toBe(false);
  });

  test("F4 opens what the files that are folded have, however they were folded", async () => {
    await open();
    await find("needle");
    for (const file of FOUND) search().list.folded.add(`/${file.rel}`);
    search().list.select(`/${FOUND[1].rel}`);
    setUi({ ide_search_step: "1 1" });
    await settle();
    expect(opened()).toEqual([["src/a.rs", 12, 9, true]]);
  });

  test("the file in front is another, and the keyboard stays where it is", async () => {
    const front = (active: number) => ({ desk: { ...VIEWS.desk, tab: `tab_${active}` }, panes: panes([[41, 42]]) });

    await start(Ide, { ide_open: true, ide_tab: "search", ide_follow: true }, { ...VIEWS, ...front(41) });
    await settle();
    await find("needle");
    const { focused } = search().words;
    show(front(42));
    await settle();
    show(front(41));
    await settle();
    expect(search().words.focused).toBe(focused);
    setUi({ ide_search_focus: 1 }); // and it is asked for as ever
    await settle();
    expect(search().words.focused).toBe(focused + 1);
  });

  test("F4 with nothing found goes to the search", async () => {
    await start(Ide, { ide_open: false });
    setUi({ ide_search_step: "1 1" });
    await settle();
    expect(store.getState().ui).toMatchObject({ ide_open: true, ide_tab: "search" });
  });

  test("⌘ opens it beside the file that is there", async () => {
    answers["file.open"] = () => ({ tab: "tab_90", session: "ses_7" });
    const aside = async (views: any) => {
      await start(Ide, { ide_open: true, ide_tab: "search" }, { ...VIEWS, ...views });
      await settle();
      await find("needle");
      sent.length = 0;
      last(named("RowList")[0], "on_open")("docs/b.md:3:3", true, cx);
      await settle();
      return sent.slice(1);
    };

    expect(await aside({})).toEqual([]);
    expect(of("file.open")).toEqual([{ type: "file.open", path: `${REPO}/docs/b.md`, line: 3, column: 3 }]);
    expect(await aside({ panes: panes([[41]]) })).toEqual([{ type: "pane.split", direction: "right", content: { move: "tab_90" } }]);
    expect(await aside({ panes: panes([[41], [], []], 2) })).toEqual([{ type: "tab.move", tab: "tab_90", pane: "pane_3" }]);
    expect(await aside({ panes: panes([[41], []], 2) })).toEqual([{ type: "tab.move", tab: "tab_90", pane: "pane_1" }]);
  });

  test("what was looked for before is there while the field is empty", async () => {
    await open();
    for (const text of ["one", "two", "one"]) {
      await find(text);
      search().words.fire("submit");
    }
    await find("never opened");
    search().words.set_value("");
    expect(search().list.rows.map((one: any) => one.label)).toEqual(["Recent searches", "one", "two"]);
    last(named("RowList")[0], "on_open")("past:1", false, cx);
    expect([search().words.value(), looks.at(-1)!.request.text]).toEqual(["two", "two"]);
  });

  test("⇧⌘F looks for what is selected, once, and has the keyboard every time", async () => {
    await open({ ide_search_text: "chosen words" });
    expect([search().words.value(), looks.map((one) => one.request.text), store.getState().ui.ide_search_text]).toEqual(["chosen words", ["chosen words"], undefined]);
    search().words.set_value("mine");
    setUi({ ide_open: false });
    setUi({ ide_open: true });
    await settle();
    expect([search().words.focused, search().words.value()]).toEqual([2, "mine"]);
    show({ file_tree: { ...FILES, filter: "x" } });
    await settle();
    setUi({ ide_tab: "explorer" });
    await settle();
    setUi({ ide_open: false });
    setUi({ ide_open: true });
    await settle();
    expect(search().words.focused).toBe(2);
  });

  test("another checkout is looked through instead, and git is asked once how many files it changed", async () => {
    answers["changes.list"] = () => ({ root: REPO, loading: false, truncated: false, files: [change("b.rs")] });
    await open();
    await find("needle");
    setUi({ ide_root: "/work/other" });
    await settle();
    expect(looks.at(-1)!.request).toMatchObject({ root: "/work/other", text: "needle" });
    expect(named("Tabs", "ide-tabs")[0].args[1]).toEqual(["Explorer", "Changes 1", "History", "Search"]);
    await find("other");
    expect(of("changes.list")).toEqual([{ type: "changes.list", path: "/work/other" }]);
  });
});

describe("replacing what the search found", () => {
  const hit = (line: number, column: number, at: number[], instead: string | undefined = "pin") => ({ line, column, text: "needle needle", at, ...(instead !== undefined && { with: instead }) });
  const FOUND = [
    { path: `${REPO}/a.rs`, rel: "a.rs", count: 3, stays: null, hits: [hit(1, 1, [0, 6]), hit(1, 8, [7, 13]), hit(5, 1, [0, 6])] },
    { path: `${REPO}/src/b.rs`, rel: "src/b.rs", count: 1, stays: null, hits: [hit(2, 1, [0, 6])] },
    { path: `${REPO}/old.txt`, rel: "old.txt", count: 1, stays: "not UTF-8", hits: [{ line: 1, column: 1, text: "needle", at: [0, 6] }] },
  ];
  const search = () => view.search;
  const answer = async (plan: number, found: any[] = FOUND, more = false, note = "") => {
    await typed();
    looks.at(-1)!.say({ files: found });
    looks.at(-1)!.say({ done: true, more, note, plan });
    looks.at(-1)!.say(null);
    await settle();
  };
  const open = async () => {
    await start(Ide, { ide_open: true, ide_tab: "search" });
    await settle();
    search().words.set_value("needle");
    await answer(0, FOUND.map((file) => ({ ...file, stays: undefined, hits: file.hits.map(({ line, column, text, at }: any) => ({ line, column, text, at })) })));
    press("search-replace");
    search().with.set_value("pin");
    await answer(7);
  };
  const all = () => last(button("search-replace-all"), "label");
  const act = (id: string, name: string) => last(named("RowList")[0], "on_act")(id, name, cx);
  const row = (id: string) => search().list.rows.find((one: any) => one.id === id);
  const rows = () => search().list.rows.map((one: any) => one.id);
  const ends = async (end: any) => {
    replaces.at(-1)!.say({ done: 1, of: 2 });
    replaces.at(-1)!.say({ over: true, places: 1, files: 1, left: [], moved: {}, ...end });
    replaces.at(-1)!.say(null);
    await settle();
  };

  test("each place shows what would be there, and the one button says how much that is", async () => {
    await open();
    expect(looks.at(-1)!.request).toMatchObject({ text: "needle", replace: "pin" });
    expect([row("a.rs:1:1"), row("old.txt:1:1")]).toMatchObject([{ with: "pin", acts: true }, { label: "needle" }]);
    expect([row("old.txt:1:1").acts, row("/old.txt").acts, row("/old.txt").detail]).toEqual([undefined, undefined, "Not replaced: not UTF-8"]);
    expect(all()).toBe("Replace 4 in 2 files");
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 7, out: [] }]);
  });

  test("a place or a file is left out and taken back in, and stays so while the new words change", async () => {
    await open();
    act("a.rs:1:8", "leave");
    act("a.rs:1:8", "leave");
    act("/src/b.rs", "leave");
    act("old.txt:1:1", "leave");
    expect([all(), row("a.rs:1:8").off, row("/src/b.rs").off]).toEqual(["Replace 2 in 1 file", true, true]);
    act("/src/b.rs", "take");
    expect(all()).toBe("Replace 3 in 2 files");
    search().with.set_value("pins");
    expect(last(button("search-replace-all"), "disabled")).toBe(true); // what is shown is for the old words
    press("search-replace-all");
    act("a.rs:1:1", "replace");
    act("a.rs:1:8", "take");
    const before = sent.length;
    last(named("RowList")[0], "on_open")("a.rs:1:1", false, cx);
    await settle();
    expect([replaces, sent.slice(before), row("a.rs:1:8").off]).toEqual([[], [], true]);
    await answer(8);
    expect([all(), row("a.rs:1:8").off]).toEqual(["Replace 3 in 2 files", true]);
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 8, out: ["a.rs:1:8"] }]);
    await ends({});
    search().words.set_value("other");
    await answer(9);
    expect(all()).toBe("Replace 4 in 2 files"); // another search leaves nothing out
  });

  test("one place goes from the list, and what is left of its line is looked at again", async () => {
    await open();
    act("a.rs:5:1", "replace");
    expect(replaces[0].request).toEqual({ plan: 7, out: [], only: "a.rs:5:1" });
    const asked = looks.length;
    await ends({});
    expect([looks.length, rows(), all()]).toEqual([asked, ["/a.rs", "a.rs:1:1", "a.rs:1:8", "/src/b.rs", "src/b.rs:2:1", "/old.txt", "old.txt:1:1"], "Replace 3 in 2 files"]);
    // (one of what is left can be taken back in by itself)
    act("/a.rs", "leave");
    act("a.rs:1:1", "take");
    expect(all()).toBe("Replace 2 in 2 files");
    act("a.rs:1:8", "take");
    act("/src/b.rs", "replace");
    await ends({});
    expect([looks.length, rows(), all()]).toEqual([asked, ["/a.rs", "a.rs:1:1", "a.rs:1:8", "/old.txt", "old.txt:1:1"], "Replace 2 in 1 file"]);
    act("a.rs:1:8", "leave");
    act("a.rs:1:1", "replace");
    await ends({ moved: { "a.rs:1:8": 5 } });
    expect(looks.at(-1)!.request).toMatchObject({ again: true, replace: "pin" });
    await answer(8, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }]);
    expect(row("a.rs:1:5").off).toBe(true); // it is where it is now
  });

  test("a file that was left as it is says why, and the undo has the choices of before", async () => {
    await open();
    act("a.rs:1:8", "leave");
    press("search-replace-all");
    act("a.rs:1:8", "take"); // not while it runs
    expect(button("search-undo")).toBeUndefined();
    press("search-stop");
    expect(replaces.at(-1)!.request).toEqual({ stop: true });
    replaces.pop();
    await ends({ left: [["src/b.rs", "it changed meanwhile"]], moved: { "a.rs:1:8": 5 } });
    setUi({ ide_replaced: { n: 1, undone: false, can_undo: true } });
    await answer(8, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }, FOUND[1]]);
    expect([row("/src/b.rs").detail, row("a.rs:1:5").off]).toEqual(["Not replaced: it changed meanwhile", true]);
    press("search-undo");
    expect(ran).toEqual(["undo_replace"]);
    setUi({ ide_replaced: { n: 2, undone: true, can_undo: false } });
    await settle();
    expect(looks.at(-1)!.request.again).toBeUndefined();
    await answer(9);
    expect([row("a.rs:1:8").off, all(), row("/src/b.rs").detail, button("search-undo")]).toEqual([true, "Replace 3 in 2 files", "src", undefined]);
  });

  test("other words while it runs are looked for at its end, and an error is said", async () => {
    await open();
    press("search-replace-all");
    const { length } = looks;
    search().words.set_value("other");
    await typed();
    expect(looks.length).toBe(length);
    replaces[0].say({ error: "it is gone" });
    replaces[0].say(null);
    await settle();
    expect([toasts, looks.length, looks.at(-1)!.request.text, looks.at(-1)!.request.again]).toEqual([[["it is gone", "danger"]], length + 1, "other", undefined]);
  });

  test("a search asked for while one place is replaced comes after it, and offers nothing of what was put in", async () => {
    await open();
    act("a.rs:1:8", "leave");
    act("a.rs:5:1", "replace");
    const { length } = looks;
    press("search-again");
    await settle();
    expect([looks.length, button("search-replace-all") !== undefined, last(button("search-replace-all"), "disabled")]).toEqual([length, true, true]);
    await ends({});
    expect([looks.length, looks.at(-1)!.request.again]).toEqual([length + 1, true]);
    await answer(8, [{ ...FOUND[0], hits: [hit(1, 1, [0, 6]), hit(1, 8, [7, 13]), { line: 5, column: 1, text: "needle", at: [0, 6] }] }, FOUND[1]]);
    expect(all()).toBe("Replace 2 in 2 files"); // as the list shows: the one that was done is no part of it
    press("search-replace-all");
    expect(replaces.at(-1)!.request).toEqual({ plan: 8, out: ["a.rs:1:8"] });
    // other words to put in, meanwhile: what is left out is so where it is now
    search().with.set_value("pins");
    await typed();
    await ends({ moved: { "a.rs:1:8": 5 } });
    expect(looks.at(-1)!.request).toMatchObject({ replace: "pins" });
    await answer(9, [{ ...FOUND[0], count: 1, hits: [hit(1, 5, [4, 10])] }]);
    expect([row("a.rs:1:5").off, all()]).toEqual([true, "Replace"]);
  });

  test("a file that is left out is so with all that is found in it later", async () => {
    await open();
    const nothing = { line: 1, column: 8, text: "needle needle", at: [7, 13] }; // it is there already, in other letters
    const file = (hits: any[], more: any = {}) => ({ ...FOUND[0], count: 2, hits, ...more });
    search().with.set_value("Needle");
    await typed();
    looks.at(-1)!.say({ files: [file([nothing, hit(2, 1, [0, 6])], { count: 3 })] });
    await settle();
    act("/a.rs", "leave");
    act("a.rs:2:1", "take"); // not before the others are here: they would come in with it
    looks.at(-1)!.say({ files: [file([hit(5, 1, [0, 6])], { count: 3, rest: true }), FOUND[1]] });
    looks.at(-1)!.say({ done: true, more: false, note: "", plan: 8 });
    looks.at(-1)!.say(null);
    await settle();
    expect([row("/a.rs").off, row("a.rs:5:1").off, all()]).toEqual([true, true, "Replace 1 in 1 file"]);
    search().with.set_value("pin");
    await answer(9, [file([hit(1, 8, [7, 13]), hit(5, 1, [0, 6])]), FOUND[1]]);
    expect([row("a.rs:1:8").off, all()]).toEqual([true, "Replace 1 in 1 file"]);
    press("search-replace-all");
    expect(replaces.map((one) => one.request)).toEqual([{ plan: 9, out: ["/a.rs"] }]);
    await ends({});
    await answer(10, [file([hit(1, 8, [7, 13]), hit(5, 1, [0, 6])]), FOUND[1]]);
    // one of it is taken back in: the others stay out
    act("a.rs:5:1", "take");
    expect([row("a.rs:1:8").off, all()]).toEqual([true, "Replace 2 in 2 files"]);
    press("search-replace-all");
    expect(replaces.at(-1)!.request).toEqual({ plan: 10, out: ["a.rs:1:8"] });
  });

  test("more than there is room for, and a pattern that may not be meant, are said", async () => {
    await open();
    search().with.set_value("$2");
    await answer(8, FOUND, true, "The pattern has no group 2: nothing is put in for it.");
    expect([named("Text", "There are more. Only those shown are replaced."), named("Text", "The pattern has no group 2: nothing is put in for it.")].map((one) => one.length)).toEqual([1, 1]);
  });

  test("⇧⌘H opens the row and has the keyboard in it, once there is something to look for", async () => {
    await start(Ide, { ide_open: false });
    setUi({ ide_open: true, ide_tab: "search", ide_search_text: null, ide_replace_focus: 1 });
    await settle();
    expect([search().on.replace, search().words.focused, search().with.focused ?? 0]).toEqual([true, 1, 0]);
    setUi({ ide_search_text: "chosen", ide_replace_focus: 2 });
    await settle();
    expect([search().words.value(), looks.at(-1)!.request.replace, search().with.focused]).toEqual(["chosen", "", 1]);
    setUi({ ide_search_focus: 1 });
    await settle();
    expect([search().words.focused, search().with.focused]).toEqual([2, 1]);
  });
});

test("no state is in two places, whichever tab the IDE shows", async () => {
  for (const ide_tab of ["explorer", "changes", "search"]) {
    await start(Ide, { ide_open: true, ide_tab });
    await settle();
    mountedOnce();
  }
});

// W5-C F: Files tree, actions (create, rename, cut/copy/paste, duplicate, Trash, Undo Trash, local path copy),
// selection safety when the tree mutates, Find a file, Find in files, and `doc.recover` with `recoverable`.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { FileArg, FileRow, FileTreeView, RecoverableRow, TrashedFile, Views } from "../src/net/protocol.ts";
import { Core } from "../src/net/core.ts";
import { large, LATER, refuse } from "./core.ts";
import { at, desk, Hand, tab } from "./desk.ts";
import { FakeEvent, flush, loadBundle, withDom } from "./fakedom.ts";
import { seeded } from "./seeds.ts";
import { TerminalsCore } from "./terminals.ts";

const ROOT_A: FileArg = `@${"0".repeat(32)}/repo-a`;
const ROOT_B: FileArg = `@${"1".repeat(32)}/repo-b`;

const FILE_BUNDLE = `
export { PageCtx } from "../page/app/context.ts";
export { Page } from "../page/store/page.ts";
export { Sheets, Toasts } from "../page/app/Over.tsx";
export { Files } from "../page/screens/Files.tsx";
export { fileWorkOf, isCompleteTree, visibleSelection } from "../page/screens/FileActions.tsx";
export { useBrowser } from "../page/app/browser.ts";
`;

const row = (name: string, root: FileArg, more: Partial<FileRow> = {}): FileRow => ({
  name,
  kind: "file",
  depth: 0,
  expanded: false,
  path: `${root}/${name}`,
  ...more,
});

const fileTree = (more: Partial<FileTreeView> = {}): FileTreeView => ({
  root: ROOT_A,
  checkouts: [
    { path: ROOT_A, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main" } },
    { path: ROOT_B, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feat" } },
  ],
  expanded: [],
  hide_ignored: true,
  filter: "",
  page: 0,
  tree: { rows: [row("a.ts", ROOT_A, { git: "modified" }), row("b.ts", ROOT_A)], pages: 1, loading: false },
  changes: [],
  loading: false,
  outline: [],
  ...more,
});

async function mountFiles(
  views: Views,
  run: (ctx: { core: TerminalsCore; hand: Hand; page: Core }) => Promise<void>,
): Promise<void> {
  const b = await loadBundle(FILE_BUNDLE);
  const core = new TerminalsCore({ views: { ...desk(), ...at("ses_1", "tab_12"), ...views } });
  const browser = core.browser();
  const page = new Core(browser);
  const parts = { Terminal: () => null, Document: () => null, gridOf: () => null, fontSize: () => 13, setFontSize: () => {} };
  await withDom(b, async ({ root }) => {
    const g = globalThis as any, listeners = new Map<string, Set<(e?: FakeEvent) => void>>(), { document: doc, window: win } = g;
    doc.hasFocus = () => true;
    const timers = new Map<number, () => void>();
    let nextTimer = 1;
    Object.assign(win, {
      location: { hash: "", pathname: "/", search: "" },
      history: { replaceState: () => {} },
      matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
      addEventListener: (t: string, fn: () => void) => (listeners.get(t) ?? listeners.set(t, new Set()).get(t)!).add(fn),
      removeEventListener: (t: string, fn: () => void) => listeners.get(t)?.delete(fn),
      send: (t: string, e?: FakeEvent) => listeners.get(t)?.forEach((fn) => fn(e)),
      setTimeout: (fn: () => void, ms = 0) => { const id = nextTimer++; timers.set(id, core.clock.after(ms, fn)); return id; },
      clearTimeout: (id: number) => { timers.get(id)?.(); timers.delete(id); },
    });
    const uiPage = new b.Page(page, parts);
    const Host = () => {
      b.useBrowser(uiPage);
      return b.h(b.PageCtx.Provider, { value: uiPage }, b.h("div", null, b.h(b.Files, null), b.h(b.Sheets, null), b.h(b.Toasts, null)));
    };
    const hand = new Hand(root, core);
    b.render(b.h(Host, null), root as unknown as Element);
    await flush();
    page.start();
    await hand.pass();
    await run({ core, hand, page });
    b.render(null, root as unknown as Element);
    uiPage.dispose();
    await flush();
  });
  page.dispose();
  core.check();
}

test("Files: four states, tree controls, ignored files inherited without search, root independent of Changes", async () => {
  await mountFiles({}, async ({ core, hand }) => {
    assert.match(hand.text, /Nothing is known of the files yet/);

    // Show loading, then problem, then empty, then populated with search already present on core.
    core.show({ file_tree: fileTree({ tree: { rows: [], pages: 1, loading: true } }) });
    await hand.pass();
    assert.match(hand.text, /Reading…/);

    core.show({ file_tree: fileTree({ tree: { rows: [], pages: 1, loading: false, problem: "Permission denied." } }) });
    await hand.pass();
    assert.match(hand.text, /Permission denied\./);

    core.show({
      tabs: { ...desk().tabs, tab_13: tab("tab_13", "ses_1", { kind: "changes", root: ROOT_B }) },
      file_tree: fileTree({
        expanded: [`${ROOT_A}/src`],
        hide_ignored: true,
        search: { text: "old-search-from-mac", loading: false, hits: [{ path: "a.ts", line: 3, text: "old-search-from-mac" }], more: 0 },
        tree: { rows: [row("src", ROOT_A, { kind: "folder", expanded: true }), row("a.ts", ROOT_A, { depth: 1 })], pages: 2, loading: false },
      }),
    });
    await hand.pass();

    // Inherited hide_ignored and expanded, root stays ROOT_A (not Changes' ROOT_B), filter starts empty.
    assert.match(hand.text, /repo-a/);
    assert.match(hand.text, /Show ignored/);
    assert.equal(hand.field("Filter files").value, "");

    // Expand/collapse, collapse all, reveal active doc tab, toggle ignored, paginate, filter.
    await hand.press("Show ignored");
    assert.deepEqual(hand.last(), { type: "file_tree.hide_ignored", hide: false });

    await hand.press("Collapse all");
    assert.deepEqual(hand.last(), { type: "file_tree.collapse_all", root: ROOT_A });

    await hand.press("Reveal active");
    assert.deepEqual(hand.last(), { type: "file_tree.reveal", tab: "tab_12" });

    await hand.press("Next page");
    assert.deepEqual(hand.last(), { type: "file_tree.page", page: 1 });

    await hand.types("Filter files", "a.ts");
    await hand.press("Apply file filter");
    assert.deepEqual(hand.last(), { type: "file_tree.filter", text: "a.ts" });

    // Switching to Find in files does NOT show inherited Mac search until this browser searches.
    await hand.press("Find in files");
    assert.equal(hand.field("Find in files").value, "");
    assert.doesNotMatch(hand.text, /old-search-from-mac/);
    await hand.types("Find in files", "needle");
    await hand.press("Run search in files");
    assert.deepEqual(hand.last(), { type: "file.search", text: "needle" });
  });
});

test("Files: incomplete list never offers Select all; tree mutation before Trash names only what the user saw", async () => {
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand }) => {
    // Incomplete cases must NEVER show Select all.
    const incompleteTrees: FileTreeView["tree"][] = [
      { rows: [row("a.ts", ROOT_A)], pages: 1, loading: true },
      { rows: [row("a.ts", ROOT_A)], pages: 2, loading: false },
      { rows: [row("a.ts", ROOT_A)], pages: 1, loading: false, more: 5 },
      { rows: [row("a.ts", ROOT_A)], pages: 1, loading: false, problem: "Truncated" },
      { rows: [row("a.ts", ROOT_A, { more: 2 })], pages: 1, loading: false },
      { rows: [{ name: "bad", kind: "file", depth: 0, expanded: false }], pages: 1, loading: false },
    ];
    for (const tree of incompleteTrees) {
      core.show({ file_tree: fileTree({ tree }) });
      await hand.pass();
      assert.equal(hand.buttons("Select all").length, 0, JSON.stringify(tree));
    }

    // Complete tree offers Select all.
    core.show({ file_tree: fileTree({ tree: { rows: [row("a.ts", ROOT_A), row("b.ts", ROOT_A)], pages: 1, loading: false } }) });
    await hand.pass();
    assert.equal(hand.buttons("Select all").length, 1);

    // Proof 1: User chooses Select all ([a.ts, b.ts]), then c.ts arrives and b.ts disappears before Trash.
    await hand.press("Select all");
    core.show({
      file_tree: fileTree({
        tree: { rows: [row("c.ts", ROOT_A), row("a.ts", ROOT_A), row("d.ts", ROOT_A)], pages: 1, loading: false },
      }),
    });
    await hand.pass();
    core.on("file.trash", ({ paths }) => ({ trashed: paths.map((path, i) => ({ trash: `trash_${i + 1}`, path })), failed: [] }));
    await hand.press("Trash");
    assert.deepEqual(hand.last(), { type: "file.trash", paths: [`${ROOT_A}/a.ts`] });

    // Proof 2: Tree changes mid-tap (between pointerdown and click on Trash) -> press is rejected.
    core.show({ file_tree: fileTree({ tree: { rows: [row("a.ts", ROOT_A), row("b.ts", ROOT_A)], pages: 1, loading: false } }) });
    await hand.pass();
    await hand.press("Select a.ts");
    await hand.press("Select b.ts");
    const trashBefore = hand.button("Trash");
    core.show({ file_tree: fileTree({ tree: { rows: [row("a.ts", ROOT_A)], pages: 1, loading: false } }) });
    await hand.pass();
    const sentBefore = hand.sent().length;
    hand.puts(trashBefore, hand.button("Trash"));
    await hand.pass();
    assert.equal(hand.sent().length, sentBefore, "mid-tap change sends nothing");
  });
});

test("Files: new file/folder, rename, duplicate, cut/copy/paste single-checkout rule, local copy sheet, Trash partial + Undo Trash", async () => {
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand }) => {
    core.on("file.create", ({ path }) => ({ path }));
    core.on("file.create_folder", ({ path }) => ({ path }));
    core.on("file.open", () => ({ tab: "tab_99", session: "ses_1" }));
    core.on("file.move", ({ to }) => ({ path: to }));
    core.on("file.copy", ({ to }) => ({ path: to, copied: 1, skipped: [], failed: [] }));

    // New file creates and opens it.
    await hand.press("New file");
    await hand.types("New file name", "hello.ts");
    await hand.press("Create file");
    assert.deepEqual(hand.sent().slice(-2), [
      { type: "file.create", path: `${ROOT_A}/hello.ts` },
      { type: "file.open", path: `${ROOT_A}/hello.ts`, session: "ses_1" },
    ]);

    // New folder.
    await hand.press("New folder");
    await hand.types("New folder name", "sub");
    await hand.press("Create folder");
    assert.deepEqual(hand.last(), { type: "file.create_folder", path: `${ROOT_A}/sub` });

    // Select a.ts -> Copy relative path uses this device's Copy sheet, NEVER offers "Copy path" or sends file.copy_path.
    await hand.press("Select a.ts");
    assert.equal(hand.buttons("Copy path").length, 0, "browser must not label a stripped handle as a full host path");
    await hand.press("Copy relative path");
    assert.equal(hand.field("Text to copy").value, "a.ts");
    await hand.press("Close");
    assert.equal(hand.sent().some((c) => c.type === "file.copy_path"), false);

    // Handle-only bare checkout root (`@` + 32 hex digits) with nested & multiple file handles and preview action.
    const BARE_ROOT: FileArg = `@${"2".repeat(32)}`;
    const nestedApp = row("app.ts", `${BARE_ROOT}/src`, { depth: 1 });
    const nestedUtil = row("util.ts", `${BARE_ROOT}/src/nested`, { depth: 2 });
    core.show({
      file_tree: fileTree({
        root: BARE_ROOT,
        tree: { rows: [nestedApp, nestedUtil], pages: 1, loading: false },
      }),
    });
    await hand.pass();
    await hand.press("Select app.ts");
    assert.equal(hand.buttons("Copy path").length, 0, "bare handle checkout must not offer Copy path");
    await hand.press("Copy relative path");
    assert.equal(hand.field("Text to copy").value, "src/app.ts");
    assert.doesNotMatch(hand.field("Text to copy").value, /@[0-9a-f]{32}/, "must never expose opaque handles");
    await hand.press("Close");

    await hand.press("Select util.ts");
    await hand.press("Copy relative path");
    assert.equal(hand.field("Text to copy").value, "src/app.ts\nsrc/nested/util.ts");
    assert.doesNotMatch(hand.field("Text to copy").value, /@[0-9a-f]{32}/);
    await hand.press("Close");

    // Preview action also offers Copy relative path (never Copy path or file.copy_path).
    core.on("doc.open", () => ({ doc: "doc_55", rev: 1, line_end: "lf", readonly: false, serial: "1", oldest_base: 0, saved: 1, text: large("export const x = 1;\n") }));
    core.on("doc.close", () => ({ closed: true }));
    await hand.press("util.ts");
    await hand.pass(50);
    assert.equal(hand.buttons("Copy path").length, 0, "preview must not offer Copy path");
    await hand.press("Copy relative path");
    assert.equal(hand.field("Text to copy").value, "src/nested/util.ts");
    assert.doesNotMatch(hand.field("Text to copy").value, /@[0-9a-f]{32}/);
    await hand.press("Close");
    await hand.press("Back to files");
    assert.equal(hand.sent().some((c) => c.type === "file.copy_path"), false);

    core.show({ file_tree: fileTree() });
    await hand.pass();
    await hand.press("Select a.ts");

    // Rename a.ts -> a2.ts.
    await hand.press("Rename");
    await hand.types("New name", "a2.ts");
    await hand.press("Save name");
    assert.deepEqual(hand.last(), { type: "file.move", from: `${ROOT_A}/a.ts`, to: `${ROOT_A}/a2.ts` });

    // Duplicate b.ts.
    await hand.press("Select b.ts");
    await hand.press("Duplicate");
    assert.deepEqual(hand.last(), { type: "file.copy", from: `${ROOT_A}/b.ts`, to: `${ROOT_A}/b.ts`, unique: true });

    // Cut b.ts in ROOT_A, switch root to ROOT_B -> Paste is refused in words and sends NO command!
    await hand.press("Cut");
    core.show({ file_tree: fileTree({ root: ROOT_B, tree: { rows: [row("other.ts", ROOT_B)], pages: 1, loading: false } }) });
    await hand.pass();
    const beforeCrossPaste = hand.sent().length;
    await hand.press(/^Paste/);
    assert.equal(hand.sent().length, beforeCrossPaste, "cross-checkout cut/paste sends no command");
    assert.match(hand.text, /stay within one checkout/);

    // Switch back to ROOT_A -> Paste into folder `sub` succeeds via file.move.
    core.show({ file_tree: fileTree({ root: ROOT_A, tree: { rows: [row("sub", ROOT_A, { kind: "folder" }), row("a.ts", ROOT_A), row("b.ts", ROOT_A)], pages: 1, loading: false } }) });
    await hand.pass();
    await hand.press("Select sub");
    await hand.press(/^Paste/);
    assert.deepEqual(hand.last(), { type: "file.move", from: `${ROOT_A}/b.ts`, to: `${ROOT_A}/sub/b.ts` });

    // Partial batch Trash + Undo Trash restoring exact batch ids one by one.
    await hand.press("Clear (1)");
    await hand.press("Select a.ts");
    await hand.press("Select b.ts");
    core.on("file.trash", () => ({
      trashed: [{ trash: "trash_11", path: `${ROOT_A}/a.ts` }],
      failed: [{ path: `${ROOT_A}/b.ts`, why: "Locked by another process" }],
    }));
    await hand.press("Trash");
    assert.match(hand.text, /Trashed 1, couldn't trash: b\.ts \(Locked by another process\)/);

    const restored: string[] = [];
    core.on("file.restore", ({ trash }) => (restored.push(trash), { path: `${ROOT_A}/a.ts` }));
    await hand.press("Undo Trash (1)");
    assert.deepEqual(restored, ["trash_11"]);
    assert.match(hand.text, /Restored 1 item/);
  });
});

test("Files: Find a file polls while loading and Enter opens best match", async () => {
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand }) => {
    let calls = 0;
    core.on("file.find", () => (++calls === 1 ? { root: ROOT_A, paths: [], more: 0, loading: true } : { root: ROOT_A, paths: ["src/main.ts", "src/other.ts"], more: 0, loading: false }));
    core.on("file.open", () => ({ tab: "tab_77", session: "ses_1" }));
    await hand.press("Find file");
    await hand.types("Find a file", "main");
    await hand.sends("Find a file");
    assert.equal(calls, 1);
    await hand.pass(600);
    assert.equal(calls, 2);
    assert.deepEqual(hand.last(), { type: "file.open", path: `${ROOT_A}/src/main.ts`, session: "ses_1" });
  });
});

test("Files: recoverable unsaved documents respect useMayEver, stream compare, and bind restore/discard to shown rev", async () => {
  const rec: { [k: string]: RecoverableRow } = {
    copy_1: { path: `${ROOT_A}/notes.md`, rev: 4, at: 1000, bytes: 120, diverged: true, missing: false, drawn: false },
  };
  await mountFiles({ file_tree: fileTree(), recoverable: rec }, async ({ core, hand }) => {
    assert.match(hand.text, /Recoverable unsaved files.*notes\.md.*Changed on disk/s);

    // Compare streams both texts and draws diff.
    core.on("doc.recover", ({ action }) =>
      action === "compare" ? { text: large("line 1\nrecovered\n"), disk: large("line 1\ndisk\n"), diverged: true } : { doc: "doc_9" });
    await hand.press("Compare");
    assert.match(hand.text, /Disk \(−\) and recovery copy \(\+\)/);
    assert.match(hand.text, /recovered/);

    // Mid-tap revision change blocks stale Restore press.
    const restoreBtn = hand.button("Restore");
    core.show({ recoverable: { copy_1: { ...rec.copy_1, rev: 5 } } });
    await hand.pass();
    const sentBefore = hand.sent().length;
    hand.puts(restoreBtn, hand.button("Restore"));
    await hand.pass();
    assert.equal(hand.sent().length, sentBefore);

    // Fresh press on rev 5 restores.
    await hand.press("Restore");
    assert.deepEqual(hand.last(), { type: "doc.recover", copy: "copy_1", action: "restore" });

    // Without doc.recover permission, recoverable section is hidden.
    core.show({ actions: { can: ["file_tree.expand"] } });
    await hand.pass();
    assert.doesNotMatch(hand.text, /Recoverable unsaved files/);
  });
});

test("Files property: selection never expands across tree mutations and incomplete trees never allow Select all", async () => {
  const { isCompleteTree, visibleSelection } = await loadBundle(FILE_BUNDLE);
  const rowArb = fc.record({
    name: fc.constantFrom("a.ts", "b.ts", "c.ts", "d.ts", "e.ts"),
    hasPath: fc.boolean(),
    more: fc.constantFrom(undefined, 0, 2),
    problem: fc.constantFrom(undefined, "Denied"),
  }).map(({ name, hasPath, more, problem }): FileRow => ({
    name,
    kind: "file",
    depth: 0,
    expanded: false,
    ...(hasPath ? { path: `${ROOT_A}/${name}` } : {}),
    ...(more ? { more } : {}),
    ...(problem ? { problem } : {}),
  }));
  const treeArb = fc.record({
    rows: fc.array(rowArb, { maxLength: 6 }),
    pages: fc.constantFrom(1, 2),
    loading: fc.boolean(),
    more: fc.constantFrom(undefined, 3),
    problem: fc.constantFrom(undefined, "Truncated"),
  });
  for (const run of seeded(30)) {
    fc.assert(
      fc.property(treeArb, treeArb, fc.array(fc.constantFrom("a.ts", "b.ts", "c.ts", "d.ts", "e.ts"), { maxLength: 5 }), (before, after, picks) => {
        const complete = isCompleteTree(before);
        if (before.loading || before.pages > 1 || before.more || before.problem || before.rows.length === 0 || before.rows.some((r) => !r.path || r.more || r.problem)) {
          assert.equal(complete, false);
        } else {
          assert.equal(complete, true);
        }
        const chosen = [...new Set(picks.map((n) => `${ROOT_A}/${n}`))].filter((p) => before.rows.some((r) => r.path === p));
        const sent = visibleSelection(chosen, after.rows);
        // Every path sent to Trash MUST have been chosen by the user AND still be present in `after`.
        for (const p of sent) {
          assert.ok(chosen.includes(p));
          assert.ok(after.rows.some((r) => r.path === p));
        }
        // Any newly appeared file not in `chosen` is NEVER included.
        for (const r of after.rows) {
          if (r.path && !chosen.includes(r.path)) assert.ok(!sent.includes(r.path));
        }
      }),
      run,
    );
  }
});

test("Files REGRESSION: unpair during in-flight Cut/Paste or Undo Trash never repopulates cleared state, and older Undo never overwrites newer Trash", async () => {
  const { fileWorkOf } = await loadBundle(FILE_BUNDLE);

  // Part 1: Unpair while Cut/Paste (file.move) is in flight -> Requests.giveUp() resolves as unknown, clipboard stays null.
  await mountFiles({ file_tree: fileTree({ tree: { rows: [row("sub", ROOT_A, { kind: "folder" }), row("a.ts", ROOT_A)], pages: 1, loading: false } }) }, async ({ core, hand, page }) => {
    core.on("file.move", () => LATER);
    await hand.press("Select a.ts");
    await hand.press("Cut");
    await hand.press("Clear (1)");
    await hand.press("Select sub");
    await hand.press(/^Paste/);
    assert.ok(core.running("file.move"));

    page.unpaired();
    await hand.pass();
    assert.equal(fileWorkOf(page).getState().clipboard, null, "unpair must not allow Paste continuation to repopulate clipboard");
  });

  // Part 2: Unpair while Undo Trash (file.restore) is in flight -> lastTrashed stays null.
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand, page }) => {
    core.on("file.trash", () => ({ trashed: [{ trash: "trash_51", path: `${ROOT_A}/a.ts` }], failed: [] }));
    core.on("file.restore", () => LATER);
    await hand.press("Select a.ts");
    await hand.press("Trash");
    await hand.press("Undo Trash (1)");
    assert.ok(core.running("file.restore"));

    page.unpaired();
    await hand.pass();
    assert.equal(fileWorkOf(page).getState().lastTrashed, null, "unpair must not allow Undo Trash continuation to repopulate lastTrashed");
  });

  // Part 3: Older Undo Trash finishing (both failure and success) after a newer Trash batch must NOT overwrite or clear the newer batch.
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand, page }) => {
    let trashCall = 0;
    core.on("file.trash", ({ paths }) => ({
      trashed: paths.map((path) => ({ trash: `trash_${++trashCall}` as const, path })),
      failed: [],
    }));
    core.on("file.restore", () => LATER);

    // Trash batch 1 (a.ts) and start Undo Trash 1 (held in flight).
    await hand.press("Select a.ts");
    await hand.press("Trash");
    await hand.press("Undo Trash (1)");
    const reqUndo1 = core.running("file.restore");

    // While Undo 1 is still in flight, trash batch 2 (b.ts).
    await hand.press("Select b.ts");
    await hand.press("Trash");
    const batch2 = fileWorkOf(page).getState().lastTrashed;
    assert.deepEqual(batch2?.items.map((it: TrashedFile) => it.trash), ["trash_2"]);

    // Undo 1 fails -> must NOT overwrite batch 2 with trash_1!
    core.finish(reqUndo1, refuse("not_found", "Gone from Trash"));
    await hand.pass();
    assert.deepEqual(fileWorkOf(page).getState().lastTrashed?.items.map((it: TrashedFile) => it.trash), ["trash_2"]);

    // Also test Undo 2 succeeding after a batch 3 is trashed -> must NOT clear batch 3!
    await hand.press("Undo Trash (1)");
    const reqUndo2 = core.running("file.restore");
    await hand.press("Select a.ts");
    await hand.press("Trash");
    assert.deepEqual(fileWorkOf(page).getState().lastTrashed?.items.map((it: TrashedFile) => it.trash), ["trash_3"]);
    core.finish(reqUndo2, { path: `${ROOT_A}/b.ts` });
    await hand.pass();
    assert.deepEqual(fileWorkOf(page).getState().lastTrashed?.items.map((it: TrashedFile) => it.trash), ["trash_3"]);
  });
});

test("Files REGRESSION: switching root resets open create/rename prompts and discards stale pending Find replies", async () => {
  await mountFiles({ file_tree: fileTree() }, async ({ core, hand }) => {
    core.on("file.create", ({ path }) => ({ path }));
    core.on("file.move", ({ to }) => ({ path: to }));
    core.on("file.open", () => ({ tab: "tab_77", session: "ses_1" }));

    // 1. Open New file prompt under ROOT_A, switch root to ROOT_B -> prompt must be closed/reset.
    await hand.press("New file");
    await hand.types("New file name", "leak.ts");
    core.show({ file_tree: fileTree({ root: ROOT_B, tree: { rows: [row("only-b.ts", ROOT_B)], pages: 1, loading: false } }) });
    await hand.pass();
    assert.equal(hand.buttons("Create file").length, 0, "New file prompt from ROOT_A must close when switching to ROOT_B");

    // 2. Open Rename prompt under ROOT_B, switch root back to ROOT_A -> prompt must be closed/reset.
    await hand.press("Select only-b.ts");
    await hand.press("Rename");
    assert.equal(hand.buttons("Save name").length, 1);
    core.show({ file_tree: fileTree({ root: ROOT_A }) });
    await hand.pass();
    assert.equal(hand.buttons("Save name").length, 0, "Rename prompt from ROOT_B must close when switching to ROOT_A");

    // 3. Start Find a file (Enter -> openBest: true) under ROOT_A, switch to ROOT_B before reply arrives -> delayed reply from ROOT_A is discarded and NEVER opens A's file!
    core.on("file.find", () => LATER);
    await hand.press("Find file");
    await hand.types("Find a file", "secret");
    await hand.sends("Find a file");
    const reqFindA = core.running("file.find");

    core.show({ file_tree: fileTree({ root: ROOT_B, tree: { rows: [row("only-b.ts", ROOT_B)], pages: 1, loading: false } }) });
    await hand.pass();

    const opensBefore = hand.sent().filter((c) => c.type === "file.open").length;
    core.finish(reqFindA, { root: ROOT_A, paths: ["secret-a.ts"], more: 0, loading: false });
    await hand.pass();
    assert.equal(hand.sent().filter((c) => c.type === "file.open").length, opensBefore, "delayed Find reply from ROOT_A must never open A's file under ROOT_B");
    assert.doesNotMatch(hand.text, /secret-a\.ts/, "delayed Find reply from ROOT_A must not render under ROOT_B");
  });
});

test("Files ACCEPTANCE: recovery comparison preserves expanded context across unrelated view updates and resets when comparison is replaced", async () => {
  const middle = Array.from({ length: 10 }, (_, i) => `common line ${i + 1}`).join("\n");
  const diskV1 = `first-disk\n${middle}\nlast-disk\n`;
  const recV1 = `first-rec\n${middle}\nlast-rec\n`;
  const diskV2 = `second-disk\n${middle}\nend-disk\n`;
  const recV2 = `second-rec\n${middle}\nend-rec\n`;
  let useSecond = false;
  const rec: { [k: string]: RecoverableRow } = {
    copy_1: { path: `${ROOT_A}/notes.md`, rev: 4, at: 1000, bytes: 240, diverged: true, missing: false, drawn: false },
  };
  await mountFiles({ file_tree: fileTree(), recoverable: rec }, async ({ core, hand }) => {
    core.on("doc.recover", ({ action }) =>
      action === "compare"
        ? { text: large(useSecond ? recV2 : recV1), disk: large(useSecond ? diskV2 : diskV1), diverged: true }
        : { doc: "doc_9" });

    // 1. Open comparison -> unchanged middle lines are folded behind "Show N unchanged lines".
    await hand.press("Compare");
    assert.equal(hand.buttons(/^Show \d+ unchanged lines$/).length, 1);
    assert.doesNotMatch(hand.text, /common line 5/);

    // 2. Expand unchanged context -> hidden middle line becomes visible.
    await hand.press(/^Show \d+ unchanged lines$/);
    assert.match(hand.text, /common line 5/);
    assert.equal(hand.buttons(/^Show \d+ unchanged lines$/).length, 0);

    // 3. Publish an unrelated view update -> expanded unchanged lines MUST remain expanded!
    core.show({
      sessions: {
        ...desk().sessions,
        ses_1: { ...desk().sessions!.ses_1!, unsent_comments: 3 },
      },
      recoverable: { copy_1: { ...rec.copy_1 } },
    });
    await hand.pass();
    assert.match(hand.text, /common line 5/, "unrelated view update must not collapse expanded recovery context");
    assert.equal(hand.buttons(/^Show \d+ unchanged lines$/).length, 0);

    // 4. Replace comparison with new texts -> fresh collapsed context!
    useSecond = true;
    await hand.press("Compare");
    assert.match(hand.text, /second-rec/);
    assert.equal(hand.buttons(/^Show \d+ unchanged lines$/).length, 1, "replaced comparison must start with fresh collapsed context");
    assert.doesNotMatch(hand.text, /common line 5/);
  });
});

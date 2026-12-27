// W5-C C: Changes (staged/unstaged/committed, j/k navigation, partly staged diffs, commit failure &
// per-checkout isolation proof, untracked-only disk fallback, no changes.discard) and Review Queue.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { ChangeRow, CommentRow, FileArg, FileTreeView, TabId, Views } from "../src/net/protocol.ts";
import { Core } from "../src/net/core.ts";
import { large, LATER, refuse } from "./core.ts";
import { at, desk, Hand } from "./desk.ts";
import { FakeEvent, flush, loadBundle, withDom } from "./fakedom.ts";
import { TerminalsCore } from "./terminals.ts";

const ROOT_A: FileArg = `@${"0".repeat(32)}/repo-a`;
const ROOT_B: FileArg = `@${"1".repeat(32)}/repo-b`;

const CHANGES_BUNDLE = `
export { PageCtx } from "../page/app/context.ts";
export { Page } from "../page/store/page.ts";
export { Toasts } from "../page/app/Over.tsx";
export { Changes } from "../page/screens/Changes.tsx";
export { useBrowser } from "../page/app/browser.ts";
`;

const DIFF_ONE = "diff --git a/app.ts b/app.ts\n--- a/app.ts\n+++ b/app.ts\n@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
const DIFF_TWO = "diff --git a/app.ts b/app.ts\n--- a/app.ts\n+++ b/app.ts\n@@ -1,2 +1,2 @@\n one\n-two\n+THREE\n";

const change = (path: string, more: Partial<ChangeRow> = {}): ChangeRow => ({
  file: { path, state: "modified" },
  scope: "uncommitted",
  staged: "none",
  binary: false,
  credential: false,
  added: 1,
  removed: 1,
  ...more,
});

const fileTree = (more: Partial<FileTreeView> = {}): FileTreeView => ({
  root: ROOT_A,
  checkouts: [
    { path: ROOT_A, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main" } },
    { path: ROOT_B, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feature" } },
  ],
  expanded: [],
  hide_ignored: false,
  filter: "",
  page: 0,
  tree: { rows: [], pages: 1, loading: false },
  changes: [
    change("staged.ts", { staged: "all" }),
    change("partly.ts", { staged: "partly" }),
    change("unstaged.ts", { staged: "none" }),
    change("new.ts", { file: { path: "new.ts", state: "untracked" }, staged: "none" }),
    change("gone.ts", { file: { path: "gone.ts", state: "deleted" }, staged: "none" }),
    change("done.ts", { file: { path: "done.ts", state: "added" }, scope: "committed", staged: "none" }),
  ],
  loading: false,
  outline: [],
  ...more,
});

async function mountChanges(
  opts: { views?: Views; tab?: TabId; root?: FileArg },
  run: (ctx: { core: TerminalsCore; hand: Hand; page: Core; switchTab: (tab: TabId, root: FileArg) => Promise<void> }) => Promise<void>,
): Promise<void> {
  const b = await loadBundle(CHANGES_BUNDLE);
  const core = new TerminalsCore({ views: { ...desk(), ...at("ses_1", opts.tab ?? "tab_13"), ...opts.views } });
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
    let curTab = opts.tab ?? "tab_13";
    let curRoot = opts.root ?? ROOT_A;
    const renderNow = () => {
      const Host = () => {
        b.useBrowser(uiPage);
        return b.h(b.PageCtx.Provider, { value: uiPage }, b.h("div", null, b.h(b.Changes, { tab: curTab, root: curRoot, session: "ses_1" }), b.h(b.Toasts, null)));
      };
      b.render(b.h(Host, null), root as unknown as Element);
    };
    const hand = new Hand(root, core);
    renderNow();
    await flush();
    page.start();
    await hand.pass();
    const switchTab = async (nextTab: TabId, nextRoot: FileArg) => {
      curTab = nextTab;
      curRoot = nextRoot;
      renderNow();
      await hand.pass();
    };
    await run({ core, hand, page, switchTab });
    b.render(null, root as unknown as Element);
    uiPage.dispose();
    await flush();
  });
  page.dispose();
  core.check();
}

test("Changes: staged/unstaged/committed lists, j/k navigation, partly staged diff switching, stage/unstage, no discard", async () => {
  await mountChanges({ views: { file_tree: fileTree() } }, async ({ core, hand }) => {
    // Discard is never built for browsers.
    assert.equal(hand.buttons(/Discard/i).length, 0);

    // Partly staged file appears in BOTH Staged and Unstaged lists.
    assert.equal(hand.buttons(/^partly\.ts/).length, 2);

    // j/k navigation moves across entries and sends changes.select.
    const container = hand.root.find((el) => el.getAttribute("role") === "region" && el.getAttribute("aria-label") === "Changes")!;
    container.dispatchEvent(new FakeEvent("keydown", { key: "j", bubbles: true }));
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "changes.select", tab: "tab_13", change: { file: { path: "staged.ts", state: "modified" }, scope: "uncommitted", staged: true } });

    container.dispatchEvent(new FakeEvent("keydown", { key: "j", bubbles: true }));
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "changes.select", tab: "tab_13", change: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: true } });

    // Typing j inside Commit message input does NOT trigger file navigation.
    const msgField = hand.field("Commit message");
    const sentBeforeJ = hand.sent().length;
    msgField.dispatchEvent(new FakeEvent("keydown", { key: "j", bubbles: true }));
    await hand.pass();
    assert.equal(hand.sent().length, sentBeforeJ);

    // Partly staged diff shows Staged/Unstaged switcher and both diffs; staging/unstaging names the side/hunk.
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: true },
        diff: { text: DIFF_ONE, loading: false },
      }),
    });
    await hand.pass();
    assert.match(hand.text, /TWO/);
    await hand.press(/^Unstage hunk/);
    assert.deepEqual(hand.last(), { type: "changes.unstage", tab: "tab_13", file: { path: "partly.ts", state: "modified" }, hunk: "@@ -1,2 +1,2 @@" });

    await hand.press("Unstaged");
    assert.deepEqual(hand.last(), { type: "changes.select", tab: "tab_13", change: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: false } });
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: DIFF_TWO, loading: false },
      }),
    });
    await hand.pass();
    assert.match(hand.text, /THREE/);
    await hand.press(/^Stage hunk/);
    assert.deepEqual(hand.last(), { type: "changes.stage", tab: "tab_13", file: { path: "partly.ts", state: "modified" }, hunk: "@@ -1,2 +1,2 @@" });

    // k navigates up from partly.ts (unstaged) -> partly.ts (staged) -> staged.ts.
    container.dispatchEvent(new FakeEvent("keydown", { key: "k", bubbles: true }));
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "changes.select", tab: "tab_13", change: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: true } });
    container.dispatchEvent(new FakeEvent("keydown", { key: "k", bubbles: true }));
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "changes.select", tab: "tab_13", change: { file: { path: "staged.ts", state: "modified" }, scope: "uncommitted", staged: true } });
  });
});

test("Changes: only an untracked uncommitted unstaged file may show disk text in place of a missing diff", async () => {
  await mountChanges({ views: { file_tree: fileTree() } }, async ({ core, hand }) => {
    core.on("doc.open", () => ({ doc: "doc_99", rev: 1, line_end: "lf", readonly: false, serial: "1", oldest_base: 0, saved: 1, text: large("alpha\nbeta\n") }));
    core.on("doc.close", () => ({ closed: true }));

    // Untracked file opens via doc.open and draws all '+' lines.
    await hand.press(/^new\.ts/);
    await hand.pass(50);
    assert.ok(hand.sent().some((c) => c.type === "doc.open"));
    const diffLines = hand.root.all("diff-line");
    assert.equal(diffLines.length, 2);
    assert.ok(diffLines.every((el) => el.getAttribute("data-op") === "+"));

    // Non-untracked files without a diff NEVER call doc.open.
    const docOpensAfterUntracked = hand.sent().filter((c) => c.type === "doc.open").length;
    for (const name of [/^staged\.ts/, /^unstaged\.ts/, /^done\.ts/]) {
      await hand.press(name);
      assert.match(hand.text, /does not send this file's diff/);
      assert.equal(hand.root.all("diff-line").length, 0);
    }
    await hand.press(/^gone\.ts/);
    assert.match(hand.text, /was deleted/);
    assert.equal(hand.buttons("Open file").length, 0);
    assert.equal(hand.sent().filter((c) => c.type === "doc.open").length, docOpensAfterUntracked);
  });
});

test("Changes PROOF: switching checkout while a commit is in flight keeps answer and message on the first checkout", async () => {
  await mountChanges({ views: { file_tree: fileTree() } }, async ({ core, hand, page, switchTab }) => {
    core.on("changes.list", () => ({ root: ROOT_B, loading: false, files: [change("b_only.ts", { staged: "all" })], truncated: false, branch: "feature" }));
    core.on("changes.open", () => ({ tab: "tab_19", session: "ses_1" }));
    core.on("changes.commit", () => LATER);

    // 1. Start commit in checkout A (ROOT_A).
    await hand.types("Commit message", "fix in repo A");
    assert.equal(page.hasUnsent(), true);
    await hand.press("Commit");
    const reqA = core.running("changes.commit");
    assert.deepEqual(hand.last(), { type: "changes.commit", tab: "tab_13", message: "fix in repo A" });

    // 2. Switch to checkout B (ROOT_B) — does NOT touch file_tree.set_root!
    await hand.press("feature");
    assert.equal(hand.sent().some((c) => c.type === "file_tree.set_root"), false);
    await switchTab("tab_19", ROOT_B);
    assert.equal(hand.field("Commit message").value, "");
    await hand.types("Commit message", "feat in repo B");

    // 3. Checkout A's commit fails while viewing checkout B -> B's draft is untouched, A keeps its message & error!
    core.finish(reqA, refuse("program_failed", "Hook failed in A."));
    await hand.pass();
    assert.match(hand.text, /Commit in repo-a failed: Hook failed in A\./);
    assert.equal(hand.field("Commit message").value, "feat in repo B", "checkout B draft must not be clobbered");

    // 4. Switch back to checkout A -> preserved message & error are still on A!
    await switchTab("tab_13", ROOT_A);
    assert.equal(hand.field("Commit message").value, "fix in repo A");
    assert.match(hand.text, /Hook failed in A\./);

    // 5. Retry commit on A, switch to B, succeed on A -> clears A only, leaves B intact!
    await hand.press("Commit");
    const reqA2 = core.running("changes.commit");
    await switchTab("tab_19", ROOT_B);
    assert.equal(hand.field("Commit message").value, "feat in repo B");
    core.finish(reqA2, {});
    await hand.pass();
    assert.match(hand.text, /Committed in repo-a\./);
    assert.equal(hand.field("Commit message").value, "feat in repo B");
    await switchTab("tab_13", ROOT_A);
    assert.equal(hand.field("Commit message").value, "");
  });
});

test("Changes & Review Queue: line comment waits on diff reload until re-tapped, queue edits/resolves/deletes/sends/clears", async () => {
  const comments: CommentRow[] = [];
  let nextId = 1;
  await mountChanges(
    {
      views: {
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_ONE, loading: false },
        }),
      },
    },
    async ({ core, hand }) => {
      core.on("comment.list", () => ({ comments: [...comments] }));
      core.on("comment.add", ({ on, text }) => {
        const id = `com_${nextId}` as const;
        comments.push({
          comment: id,
          number: nextId++,
          source: "code",
          session: "ses_1",
          what: "Code comment",
          text,
          resolved: false,
          has_crop: false,
          tab: "tab_13",
          path: on.kind === "code" ? on.path : undefined,
          line: on.kind === "code" ? on.line : undefined,
        });
        return { comment: id };
      });
      core.on("comment.edit", ({ comment, text }) => {
        const row = comments.find((c) => c.comment === comment);
        if (row) row.text = text;
        return {};
      });
      core.on("comment.resolve", ({ comment, resolved }) => {
        const row = comments.find((c) => c.comment === comment);
        if (row) row.resolved = resolved;
        return {};
      });
      core.on("comment.delete", ({ comment }) => {
        const idx = comments.findIndex((c) => c.comment === comment);
        if (idx >= 0) comments.splice(idx, 1);
        return {};
      });
      core.on("comment.clear", () => ((comments.length = 0), {}));
      core.on("comment.send", () => ((comments.length = 0), {}));

      // Open unstaged.ts diff and tap a line to comment.
      await hand.press(/^unstaged\.ts/);
      await hand.press("Comment on new line 2");
      await hand.types("Line comment", "Please check this edge case");

      // Diff reloads while typing -> draft waits with preserved text and disabled Add comment until user taps a line again!
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_TWO, loading: false },
        }),
      });
      await hand.pass();
      assert.match(hand.text, /Diff reloaded — tap a line/);
      assert.equal(hand.field("Line comment").value, "Please check this edge case");
      assert.equal(hand.button("Add comment").disabled, true);

      // Re-tap line on new diff -> Add comment enables and sends comment.add!
      await hand.press("Comment on new line 2");
      assert.equal(hand.button("Add comment").disabled, false);
      await hand.press("Add comment");
      assert.deepEqual(hand.last(), {
        type: "comment.add",
        on: { kind: "code", tab: "tab_13", path: "unstaged.ts", line: 2, hunk: "@@ -1,2 +1,2 @@" },
        text: "Please check this edge case",
        session: "ses_1",
      });

      // Open Review Queue -> list, edit, resolve, send tab comments, add another, delete, clear.
      await hand.press("Review Queue");
      assert.match(hand.text, /Please check this edge case/);

      await hand.press("Edit");
      await hand.types("Edit comment #1", "Updated comment text");
      await hand.press("Save comment");
      assert.deepEqual(hand.sent().filter((c) => c.type === "comment.edit"), [{ type: "comment.edit", comment: "com_1", text: "Updated comment text" }]);
      assert.match(hand.text, /Updated comment text/);

      await hand.press("Resolve");
      assert.deepEqual(hand.sent().filter((c) => c.type === "comment.resolve"), [{ type: "comment.resolve", comment: "com_1", resolved: true }]);
      assert.match(hand.text, /Resolved/);

      await hand.press("Send tab comments");
      assert.deepEqual(hand.sent().filter((c) => c.type === "comment.send"), [{ type: "comment.send", session: "ses_1", which: { tab: "tab_13" } }]);
      assert.match(hand.text, /No unsent comments\./);

      // Add two more -> delete one, clear the rest.
      await hand.press("Comment on old line 2");
      await hand.types("Line comment", "Second");
      await hand.press("Add comment");
      await hand.press("Comment on new line 1");
      await hand.types("Line comment", "Third");
      await hand.press("Add comment");
      assert.match(hand.text, /Second.*Third/s);

      hand.buttons("Delete")[0].click();
      await hand.pass();
      assert.equal(hand.sent().some((c) => c.type === "comment.delete"), true);

      await hand.press("Clear all");
      assert.equal(hand.sent().some((c) => c.type === "comment.clear"), true);
      assert.match(hand.text, /No unsent comments\./);
    },
  );
});

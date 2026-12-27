// W5-C C: Changes (staged/unstaged/committed, j/k navigation, partly staged diffs, commit failure &
// per-checkout isolation proof, untracked-only disk fallback, no changes.discard) and Review Queue.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { ChangeRow, CommentRow, FileArg, FileTreeView, SessionId, TabId, Views } from "../src/net/protocol.ts";
import { Core } from "../src/net/core.ts";
import { large, LATER, refuse } from "./core.ts";
import { at, desk, Hand } from "./desk.ts";
import { FakeEvent, flush, loadBundle, withDom, type Bundle } from "./fakedom.ts";
import type { Browser } from "./browser.ts";
import { TerminalsCore } from "./terminals.ts";

const ROOT_A: FileArg = `@${"0".repeat(32)}/repo-a`;
const ROOT_B: FileArg = `@${"1".repeat(32)}/repo-b`;

const CHANGES_BUNDLE = `
export { PageCtx } from "../page/app/context.ts";
export { Page } from "../page/store/page.ts";
export { Drawers, Toasts } from "../page/app/Over.tsx";
export { Changes } from "../page/screens/Changes.tsx";
export { More } from "../page/screens/Session.tsx";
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
  opts: { views?: Views; tab?: TabId; root?: FileArg; session?: SessionId; isPhone?: boolean; init?: (core: TerminalsCore) => void },
  run: (ctx: {
    core: TerminalsCore;
    browser: Browser;
    bundle: Bundle;
    hand: Hand;
    page: Core;
    switchTab: (tab: TabId, root: FileArg, session?: SessionId) => Promise<void>;
  }) => Promise<void>,
): Promise<void> {
  const b = await loadBundle(CHANGES_BUNDLE);
  const startTab = opts.tab ?? "tab_13";
  const startSession = opts.session ?? "ses_1";
  const core = new TerminalsCore({ views: { ...desk(), ...at(startSession, startTab), ...opts.views } });
  let curTab = startTab;
  let curRoot = opts.root ?? ROOT_A;
  let curSession = startSession;
  core.on("changes.list", ({ tab }) => ({
    root: tab === curTab ? curRoot : ROOT_A,
    loading: false,
    files: opts.views?.file_tree?.changes ?? [],
    truncated: false,
    branch: curRoot === ROOT_A ? "main" : "feature",
  }));
  opts.init?.(core);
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
      matchMedia: (q: string) => ({ matches: Boolean(opts.isPhone && q.includes("max-width")), addEventListener() {}, removeEventListener() {} }),
      addEventListener: (t: string, fn: () => void) => (listeners.get(t) ?? listeners.set(t, new Set()).get(t)!).add(fn),
      removeEventListener: (t: string, fn: () => void) => listeners.get(t)?.delete(fn),
      send: (t: string, e?: FakeEvent) => listeners.get(t)?.forEach((fn) => fn(e)),
      setTimeout: (fn: () => void, ms = 0) => { const id = nextTimer++; timers.set(id, core.clock.after(ms, fn)); return id; },
      clearTimeout: (id: number) => { timers.get(id)?.(); timers.delete(id); },
    });
    const uiPage = new b.Page(page, parts);
    const renderNow = () => {
      const Host = () => {
        b.useBrowser(uiPage);
        return b.h(
          b.PageCtx.Provider,
          { value: uiPage },
          b.h("div", null, opts.isPhone ? b.h(b.More, null) : null, b.h(b.Changes, { tab: curTab, root: curRoot, session: curSession }), b.h(b.Drawers, null), b.h(b.Toasts, null)),
        );
      };
      b.render(b.h(Host, null), root as unknown as Element);
    };
    const hand = new Hand(root, core);
    renderNow();
    await flush();
    page.start();
    await hand.pass();
    const switchTab = async (nextTab: TabId, nextRoot: FileArg, nextSession = curSession) => {
      curTab = nextTab;
      curRoot = nextRoot;
      curSession = nextSession;
      renderNow();
      await hand.pass();
    };
    await run({ core, browser, bundle: b, hand, page, switchTab });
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
    assert.deepEqual(hand.sent().filter((c) => c.type === "changes.unstage").at(-1), { type: "changes.unstage", tab: "tab_13", file: { path: "partly.ts", state: "modified" }, hunk: "@@ -1,2 +1,2 @@" });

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
    assert.deepEqual(hand.sent().filter((c) => c.type === "changes.stage").at(-1), { type: "changes.stage", tab: "tab_13", file: { path: "partly.ts", state: "modified" }, hunk: "@@ -1,2 +1,2 @@" });

    // Open file passes the first-hunk line to file.open.
    const HUNK_DIFF = "diff --git a/partly.ts b/partly.ts\n--- a/partly.ts\n+++ b/partly.ts\n@@ -12,3 +14,3 @@\n ctx\n-old\n+new\n";
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "partly.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: HUNK_DIFF, loading: false },
      }),
    });
    await hand.pass();
    core.on("file.open", () => ({ tab: "tab_88", session: "ses_1" }));
    await hand.press("Open file");
    assert.deepEqual(hand.last(), { type: "file.open", path: `${ROOT_A}/partly.ts`, session: "ses_1", line: 15 });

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
    core.on("changes.list", ({ tab }) => tab === "tab_19"
      ? { root: ROOT_B, loading: false, files: [change("b_only.ts", { staged: "all" })], truncated: false, branch: "feature" }
      : { root: ROOT_A, loading: false, files: fileTree().changes, truncated: false, branch: "main" });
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

test("Changes REGRESSION: returning to checkout A after reviewing B never displays B's files/diff or stages B's file under A, and B's fetched list refreshes on stage/unstage/commit", async () => {
  // Scenario A: Core's file_tree.root stays ROOT_A while core's reviewed checkout (`chosen`) moved to ROOT_B.
  await mountChanges({ views: { file_tree: fileTree({ changes: [change("a_only.ts", { staged: "none" })] }) } }, async ({ core, hand, switchTab }) => {
    core.on("changes.open", () => ({ tab: "tab_19", session: "ses_1" }));
    core.on("changes.list", ({ tab }) => tab === "tab_13"
      ? { root: ROOT_A, loading: false, files: [change("a_only.ts", { staged: "none" })], truncated: false, branch: "main" }
      : { root: ROOT_B, loading: false, files: [change("b_only.ts", { staged: "none" }), change("shared.ts", { staged: "none" })], truncated: false, branch: "feature" });

    // Switch to checkout B via changes.open; core updates file_tree.changes/selected/diff to B while file_tree.root stays ROOT_A.
    await hand.press("feature");
    core.show({
      file_tree: fileTree({
        root: ROOT_A,
        changes: [change("b_only.ts", { staged: "none" }), change("shared.ts", { staged: "none" })],
        selected: { file: { path: "shared.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: "diff --git a/shared.ts b/shared.ts\n--- a/shared.ts\n+++ b/shared.ts\n@@ -1,1 +1,1 @@\n-old\n+FROM_CHECKOUT_B\n", loading: false },
      }),
    });
    await switchTab("tab_19", ROOT_B);
    assert.match(hand.text, /b_only\.ts/);

    // Return to checkout A's tab via tab switch (core's chosen is STILL ROOT_B, so file_tree still carries B's files/diff while file_tree.root === ROOT_A!).
    await switchTab("tab_13", ROOT_A);
    assert.match(hand.text, /a_only\.ts/);
    assert.doesNotMatch(hand.text, /b_only\.ts/, "returning to A must never show B's files");
    assert.doesNotMatch(hand.text, /shared\.ts/, "returning to A must never offer staging B's same-named file under A");
    assert.equal(hand.buttons("Stage shared.ts").length, 0);

    // Selecting a_only.ts on A runs changes.select; once core updates file_tree to A, A's diff renders.
    core.on("changes.select", () => {
      core.show({
        file_tree: fileTree({
          root: ROOT_A,
          changes: [change("a_only.ts", { staged: "none" })],
          selected: { file: { path: "a_only.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: "diff --git a/a_only.ts b/a_only.ts\n--- a/a_only.ts\n+++ b/a_only.ts\n@@ -1,1 +1,1 @@\n-old\n+FROM_CHECKOUT_A\n", loading: false },
        }),
      });
      return {};
    });
    await hand.press(/^a_only\.ts/);
    assert.match(hand.text, /FROM_CHECKOUT_A/);
    assert.doesNotMatch(hand.text, /FROM_CHECKOUT_B/);
  });

  // Scenario B: Checkout B mounted directly while file_tree.root === ROOT_A fetches via changes.list and MUST refresh after stage, unstage, and commit.
  let stageState: "none" | "all" | "committed" = "none";
  let listCalls = 0;
  await mountChanges(
    {
      tab: "tab_19",
      root: ROOT_B,
      views: { file_tree: fileTree({ root: ROOT_A }) },
      init: (core) => {
        core.on("changes.list", () => {
          listCalls++;
          return {
            root: ROOT_B,
            loading: false,
            files: stageState === "committed" ? [] : [change("b_file.ts", { staged: stageState })],
            truncated: false,
            branch: "feature",
          };
        });
      },
    },
    async ({ core, hand }) => {
      core.on("changes.stage", () => ((stageState = "all"), {}));
      core.on("changes.unstage", () => ((stageState = "none"), {}));
      core.on("changes.commit", () => ((stageState = "committed"), {}));

      assert.ok(listCalls >= 1);
      assert.equal(hand.buttons("Stage b_file.ts").length, 1);

      // Stage -> refreshes B's fetched list to Staged!
      const beforeStage = listCalls;
      await hand.press("Stage b_file.ts");
      assert.ok(listCalls > beforeStage, "staging on fetched checkout must re-run changes.list");
      assert.equal(hand.buttons("Unstage b_file.ts").length, 1);

      // Unstage -> refreshes B's fetched list back to Unstaged!
      const beforeUnstage = listCalls;
      await hand.press("Unstage b_file.ts");
      assert.ok(listCalls > beforeUnstage, "unstaging on fetched checkout must re-run changes.list");
      assert.equal(hand.buttons("Stage b_file.ts").length, 1);

      // Re-stage then commit -> refreshes B's fetched list to empty!
      await hand.press("Stage b_file.ts");
      const beforeCommit = listCalls;
      await hand.types("Commit message", "ship B");
      await hand.press("Commit");
      assert.ok(listCalls > beforeCommit, "committing on fetched checkout must re-run changes.list");
      assert.match(hand.text, /No changes\./);
    },
  );
});

test("Changes REGRESSION: replacing a diff between pointerdown and click invalidates interactive line and hunk buttons", async () => {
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
      await hand.press(/^unstaged\.ts/);
      const lineBefore = hand.button("Comment on new line 2");
      const hunkBefore = hand.button(/^Stage hunk/);

      // Replace diff with DIFFERENT content at the EXACT SAME hunk header ("@@ -1,2 +1,2 @@") and line index!
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_TWO, loading: false },
        }),
      });
      await hand.pass();

      const lineAfter = hand.button("Comment on new line 2");
      const hunkAfter = hand.button(/^Stage hunk/);
      assert.notEqual(lineAfter, lineBefore, "diff revision change must mount a fresh line button");
      assert.notEqual(hunkAfter, hunkBefore, "diff revision change must mount a fresh hunk action button");

      // Stale tap (pointerdown on old button, click on new button) must be blocked by followKeys!
      const sentBefore = hand.sent().length;
      hand.puts(hunkBefore, hunkAfter);
      await hand.pass();
      assert.equal(hand.sent().length, sentBefore, "stale hunk tap must send nothing");

      hand.puts(lineBefore, lineAfter);
      await hand.pass();
      assert.equal(hand.buttons("Add comment").length, 0, "stale line tap must not open a comment composer");
    },
  );
});

test("Review REGRESSION: retapping a line or refreshing the diff during in-flight comment.add never wedges the composer read-only", async () => {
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
      core.on("comment.add", () => LATER);
      await hand.press(/^unstaged\.ts/);
      await hand.press("Comment on new line 2");
      await hand.types("Line comment", "Check null case");
      await hand.press("Add comment");
      const req1 = core.running("comment.add");
      assert.equal(hand.field("Line comment").readOnly, true);

      // 1. Retap another line while comment.add is in flight, then fail comment.add -> composer must unlock (readOnly = false)!
      await hand.press("Comment on new line 1");
      core.finish(req1, refuse("internal", "Temporary error"));
      await hand.pass();
      assert.equal(hand.field("Line comment").readOnly, false, "composer must not stay permanently read-only after retap + failure");
      assert.equal(hand.button("Add comment").disabled, false);

      // 2. Start comment.add again, refresh the diff while it is in flight, then fail -> composer unlocks with Diff reloaded warning!
      await hand.press("Add comment");
      const req2 = core.running("comment.add");
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_TWO, loading: false },
        }),
      });
      await hand.pass();
      core.finish(req2, refuse("internal", "Failed during refresh"));
      await hand.pass();
      assert.equal(hand.field("Line comment").readOnly, false, "composer must unlock after diff refresh + failure");
      assert.match(hand.text, /Diff reloaded — tap a line/);

      // 3. Re-tap line, start comment.add, refresh diff while in flight, then SUCCEED -> draft clears cleanly!
      await hand.press("Comment on new line 2");
      await hand.press("Add comment");
      const req3 = core.running("comment.add");
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_ONE, loading: false },
        }),
      });
      await hand.pass();
      core.finish(req3, { comment: "com_99" });
      await hand.pass();
      assert.equal(hand.buttons("Add comment").length, 0, "successful comment.add during diff refresh must clear the draft");
    },
  );
});

test("Review REGRESSION: two sessions reviewing the same checkout/file do not share line-comment drafts", async () => {
  await mountChanges(
    {
      tab: "tab_13",
      root: ROOT_A,
      session: "ses_1",
      views: {
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_ONE, loading: false },
        }),
      },
    },
    async ({ core, hand, switchTab }) => {
      core.on("comment.add", () => ({ comment: "com_1" }));

      // Session 1 (tab_13) taps line 2 and types a draft.
      await hand.press(/^unstaged\.ts/);
      await hand.press("Comment on new line 2");
      await hand.types("Line comment", "Session 1 note");

      // Switch to Session 2 (tab_23) reviewing the exact same checkout, file, and diff text.
      await switchTab("tab_23", ROOT_A, "ses_2");
      await hand.press(/^unstaged\.ts/);
      assert.equal(hand.buttons("Add comment").length, 0, "Session 2 must NOT inherit Session 1's draft");

      // Session 2 writes its own comment and submits -> must carry tab_23 + ses_2 (never tab_13)!
      await hand.press("Comment on new line 2");
      await hand.types("Line comment", "Session 2 note");
      await hand.press("Add comment");
      assert.deepEqual(hand.last(), {
        type: "comment.add",
        on: { kind: "code", tab: "tab_23", path: "unstaged.ts", line: 2, hunk: "@@ -1,2 +1,2 @@" },
        text: "Session 2 note",
        session: "ses_2",
      });

      // Returning to Session 1 still preserves Session 1's own untouched draft!
      await switchTab("tab_13", ROOT_A, "ses_1");
      await hand.press(/^unstaged\.ts/);
      assert.equal(hand.field("Line comment").value, "Session 1 note");
    },
  );
});

test("ReviewQueue REGRESSION: shortened comments are delete-only and never offer Edit", async () => {
  await mountChanges({ views: { file_tree: fileTree() } }, async ({ core, hand }) => {
    core.on("comment.list", () => ({
      comments: [
        { comment: "com_1", number: 1, source: "code", session: "ses_1", what: "Code", text: "See …/secret.ts", resolved: false, has_crop: false, tab: "tab_13", path: "a.ts", line: 1, shortened: true },
        { comment: "com_2", number: 2, source: "code", session: "ses_1", what: "Code", text: "Normal comment", resolved: false, has_crop: false, tab: "tab_13", path: "a.ts", line: 2 },
      ],
    }));

    await hand.press("Review Queue");
    assert.match(hand.text, /See …\/secret\.ts/);
    assert.match(hand.text, /Normal comment/);
    // Only the non-shortened comment offers Edit; both offer Delete.
    assert.equal(hand.buttons("Edit").length, 1, "shortened comment must not offer Edit");
    assert.equal(hand.buttons("Delete").length, 2, "both shortened and normal comments must offer Delete");
    await hand.press("Edit");
    assert.equal(hand.field("Edit comment #2").value, "Normal comment");
  });
});

test("Phone Actions: pending-comment dot reflects unsent_comments and opens Review Queue", async () => {
  const comments: CommentRow[] = [
    { comment: "com_1", number: 1, source: "code", session: "ses_1", what: "Code comment", text: "Phone queued comment", resolved: false, has_crop: false, tab: "tab_13", path: "unstaged.ts", line: 2 },
  ];
  await mountChanges({ isPhone: true, views: { file_tree: fileTree() } }, async ({ core, hand }) => {
    core.on("comment.list", () => ({ comments: [...comments] }));
    core.on("comment.send", () => ((comments.length = 0), {}));

    // With unsent_comments = 0, no pending-comments indicator dot on Actions.
    assert.equal(hand.root.find((el) => el.getAttribute("aria-label") === "Pending comments"), null);

    // When unsent_comments > 0, Actions shows the pending-comment dot and accessible count.
    core.show({
      sessions: {
        ...desk().sessions,
        ses_1: { ...desk().sessions!.ses_1!, unsent_comments: 1 },
      },
    });
    await hand.pass();
    assert.ok(hand.root.find((el) => el.getAttribute("aria-label") === "Pending comments"), "dot must mark pending comments on phone Actions");
    await hand.press(/^Session actions, 1 pending comment$/);
    await hand.press(/^Review Queue \(1\)/);
    assert.match(hand.text, /Phone queued comment/);

    // Sending from Review Queue inside phone Actions clears pending comments.
    await hand.press("Send tab comments");
    assert.deepEqual(hand.sent().filter((c) => c.type === "comment.send"), [{ type: "comment.send", session: "ses_1", which: { tab: "tab_13" } }]);
    core.show({
      sessions: {
        ...desk().sessions,
        ses_1: { ...desk().sessions!.ses_1!, unsent_comments: 0 },
      },
    });
    await hand.pass();
    assert.equal(hand.root.find((el) => el.getAttribute("aria-label") === "Pending comments"), null);
  });
});

test("Changes ACCEPTANCE: lost changes.open replays after reconnect, returning to A never lets B's same-named rows/diff drive A, and notifications refresh without unrelated refetches", async () => {
  const DIFF_A = "diff --git a/shared.ts b/shared.ts\n--- a/shared.ts\n+++ b/shared.ts\n@@ -1,1 +1,1 @@\n-old\n+FROM_CHECKOUT_A\n";
  const DIFF_B = "diff --git a/shared.ts b/shared.ts\n--- a/shared.ts\n+++ b/shared.ts\n@@ -1,1 +1,1 @@\n-old\n+FROM_CHECKOUT_B\n";
  const rowsA = [change("a_only.ts", { staged: "none" }), change("shared.ts", { staged: "none" })];
  const rowsB = [change("b_only.ts", { staged: "none" }), change("shared.ts", { staged: "none" })];
  let listCalls = 0;
  let aRowsNow = [...rowsA];
  await mountChanges(
    {
      views: { file_tree: fileTree({ root: ROOT_A, changes: rowsA }) },
      init: (core) => {
        core.on("changes.list", ({ tab }) => {
          listCalls++;
          return tab === "tab_19"
            ? { root: ROOT_B, loading: false, files: rowsB, truncated: false, branch: "feature" }
            : { root: ROOT_A, loading: false, files: aRowsNow, truncated: false, branch: "main" };
        });
      },
    },
    async ({ core, browser, hand, switchTab }) => {
      let openRuns = 0;
      core.on("changes.open", () => {
        openRuns++;
        // Core sets client's reviewed checkout (`chosen`) to B while file_tree.root stays ROOT_A.
        core.show({
          file_tree: fileTree({
            root: ROOT_A,
            changes: rowsB,
            selected: { file: { path: "shared.ts", state: "modified" }, scope: "uncommitted", staged: false },
            diff: { text: DIFF_B, loading: false },
          }),
        });
        return { tab: "tab_19", session: "ses_1" };
      });

      // 1. Trigger B's changes.open and cut the link BEFORE receipt.
      hand.button("feature").click();
      browser.cut();
      assert.equal(openRuns, 0, "changes.open must be lost before reaching core");

      // 2. Reconnect -> core answers not_run to request.outcome -> Requests replays changes.open and succeeds!
      await hand.pass(1100);
      assert.equal(openRuns, 1, "lost changes.open must replay after reconnect");
      assert.ok(core.heard.some((m) => m.type === "command" && m.command.type === "request.outcome"));

      // 3. View B's tab, then return to A's tab while core's file_tree still carries B's rows & shared.ts diff (and file_tree.root === ROOT_A!).
      await switchTab("tab_19", ROOT_B);
      assert.match(hand.text, /b_only\.ts/);

      await switchTab("tab_13", ROOT_A);
      assert.match(hand.text, /a_only\.ts/);
      assert.doesNotMatch(hand.text, /b_only\.ts/, "returning to A after replayed open must never show B's rows");
      assert.doesNotMatch(hand.text, /FROM_CHECKOUT_B/, "returning to A must never show B's diff");

      // 4. Selecting shared.ts on A must NOT consume B's same-named file_tree.selected/diff before A's changes.select confirms!
      core.on("changes.select", () => LATER);
      await hand.press(/^shared\.ts/);
      const selReq = core.running("changes.select");
      assert.doesNotMatch(hand.text, /FROM_CHECKOUT_B/, "unconfirmed selection on A must never show B's same-named diff");
      assert.equal(hand.buttons(/^Stage hunk/).length, 0, "unconfirmed selection must not offer B's hunk actions");

      // 5. Confirm A's selection with A's diff -> ONLY A's verified diff renders and drives A's actions.
      core.show({
        file_tree: fileTree({
          root: ROOT_A,
          changes: rowsA,
          selected: { file: { path: "shared.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_A, loading: false },
        }),
      });
      core.finish(selReq, {});
      await hand.pass();
      assert.match(hand.text, /FROM_CHECKOUT_A/);
      assert.doesNotMatch(hand.text, /FROM_CHECKOUT_B/);

      // 6. An outstanding checkout open invalidates confirmation and does not race a new selection.
      core.on("changes.open", () => LATER);
      await hand.press("feature");
      const openReq = core.running("changes.open");
      assert.doesNotMatch(hand.text, /FROM_CHECKOUT_A/, "starting checkout open must invalidate confirmed diff");
      const selectsBefore = hand.sent().filter((c) => c.type === "changes.select").length;
      await hand.press(/^a_only\.ts/);
      assert.equal(hand.sent().filter((c) => c.type === "changes.select").length, selectsBefore, "outstanding changes.open must not race a new changes.select");
      core.finish(openReq, { tab: "tab_19", session: "ses_1" });
      await hand.pass();

      // 7. Unrelated view update does NOT refetch changes.list; a changes notification DOES refresh it.
      const callsBeforeUnrelated = listCalls;
      core.show({ sessions: { ...desk().sessions, ses_1: { ...desk().sessions!.ses_1!, unsent_comments: 2 } } });
      await hand.pass();
      assert.equal(listCalls, callsBeforeUnrelated, "unrelated view updates must not refetch changes.list");

      aRowsNow = [change("a_only.ts", { staged: "all" }), change("shared.ts", { staged: "none" })];
      core.show({ file_tree: fileTree({ root: ROOT_A, changes: aRowsNow }) });
      await hand.pass();
      assert.ok(listCalls > callsBeforeUnrelated, "changes notification must trigger changes.list refresh");
      assert.equal(hand.buttons("Unstage a_only.ts").length, 1);
    },
  );
});

test("Review ACCEPTANCE: diff refresh + comment.add completion before passive effects flush never wedges read-only, and A -> B -> A never reattaches", async () => {
  await mountChanges(
    {
      views: {
        file_tree: fileTree({
          selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
          diff: { text: DIFF_ONE, loading: false },
        }),
      },
    },
    async ({ core, bundle, hand }) => {
      core.on("comment.add", () => LATER);
      await hand.press(/^unstaged\.ts/);
      await hand.press("Comment on new line 2");
      await hand.types("Line comment", "Edge case note");
      await hand.press("Add comment");
      const req1 = core.running("comment.add");
      assert.equal(hand.field("Line comment").readOnly, true);

      // Pause Preact's passive effect queue (simulating browser frame timing before passive effects flush).
      const savedRaf = bundle.options.requestAnimationFrame;
      const queuedEffects: Array<() => void> = [];
      bundle.options.requestAnimationFrame = (cb: () => void) => { queuedEffects.push(cb); };
      const flushEffects = () => {
        while (queuedEffects.length) queuedEffects.shift()!();
      };
      try {
        // 1. Diff refreshes to DIFF_TWO during pending comment.add, then comment.add FAILS before passive effects flush.
        core.show({
          file_tree: fileTree({
            selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
            diff: { text: DIFF_TWO, loading: false },
          }),
        });
        await hand.pass();
        core.finish(req1, refuse("internal", "Failed before effect"));
        await hand.pass();
        flushEffects();
        await hand.pass();

        assert.equal(hand.field("Line comment").readOnly, false, "refusal before passive effects must preserve editable text (never stuck read-only)");
        assert.equal(hand.field("Line comment").value, "Edge case note");
        assert.match(hand.text, /Diff reloaded — tap a line/);
        assert.equal(hand.button("Add comment").disabled, true);

        // 2. Diff switches back to DIFF_ONE (A -> B -> A) -> invalidated target must NOT silently reattach!
        core.show({
          file_tree: fileTree({
            selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
            diff: { text: DIFF_ONE, loading: false },
          }),
        });
        await hand.pass();
        flushEffects();
        await hand.pass();

        assert.match(hand.text, /Diff reloaded — tap a line/, "A -> B -> A must not silently reattach an invalidated target");
        assert.equal(hand.button("Add comment").disabled, true, "Add comment must remain disabled until user retaps");

        // 3. Retap on DIFF_ONE, submit comment.add, refresh to DIFF_TWO, then SUCCEED before passive effects flush -> draft removed cleanly!
        await hand.press("Comment on new line 2");
        assert.equal(hand.button("Add comment").disabled, false);
        await hand.press("Add comment");
        const req2 = core.running("comment.add");

        core.show({
          file_tree: fileTree({
            selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
            diff: { text: DIFF_TWO, loading: false },
          }),
        });
        await hand.pass();
        core.finish(req2, { comment: "com_100" });
        await hand.pass();
        flushEffects();
        await hand.pass();

        assert.equal(hand.buttons("Add comment").length, 0, "success before passive effects must cleanly remove draft");
      } finally {
        bundle.options.requestAnimationFrame = savedRaf;
        flushEffects();
      }
    },
  );
});

test("Changes ACCEPTANCE: Open file is disabled before selection confirmation and during diff loading, then opens first changed line once ready", async () => {
  const HUNK_DIFF = "diff --git a/unstaged.ts b/unstaged.ts\n--- a/unstaged.ts\n+++ b/unstaged.ts\n@@ -12,3 +14,3 @@\n ctx\n-old\n+new\n";
  await mountChanges({ views: { file_tree: fileTree() } }, async ({ core, hand }) => {
    core.on("changes.select", () => LATER);
    core.on("file.open", () => ({ tab: "tab_88", session: "ses_1" }));

    // 1. Select unstaged.ts -> before selection confirmation, Open file is disabled and sends zero file.open.
    await hand.press(/^unstaged\.ts/);
    const selReq = core.running("changes.select");
    assert.equal(hand.button("Open file").disabled, true, "Open file must be disabled before selection confirmation");
    await hand.press("Open file");
    assert.equal(hand.sent().filter((c) => c.type === "file.open").length, 0, "must send zero file.open before confirmation");

    // 2. Selection confirms with diff still loading -> Open file stays disabled and sends zero file.open.
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: "", loading: true },
      }),
    });
    core.finish(selReq, {});
    await hand.pass();
    assert.equal(hand.button("Open file").disabled, true, "Open file must be disabled while diff is loading");
    await hand.press("Open file");
    assert.equal(hand.sent().filter((c) => c.type === "file.open").length, 0, "must send zero file.open while loading");

    // 3. Diff completes -> Open file enables and sends exactly one file.open with the first changed line (15).
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: HUNK_DIFF, loading: false },
      }),
    });
    await hand.pass();
    assert.equal(hand.button("Open file").disabled, false);
    await hand.press("Open file");
    assert.deepEqual(hand.sent().filter((c) => c.type === "file.open"), [
      { type: "file.open", path: `${ROOT_A}/unstaged.ts`, session: "ses_1", line: 15 },
    ]);

    // 4. Legitimate terminal no-hunk diff (e.g. mode-only / empty diff, loading: false) still enables Open file without line.
    core.show({
      file_tree: fileTree({
        selected: { file: { path: "unstaged.ts", state: "modified" }, scope: "uncommitted", staged: false },
        diff: { text: "", loading: false },
      }),
    });
    await hand.pass();
    assert.equal(hand.button("Open file").disabled, false);
    await hand.press("Open file");
    assert.deepEqual(hand.last(), { type: "file.open", path: `${ROOT_A}/unstaged.ts`, session: "ses_1" });
  });
});

test("Changes REGRESSION: ft.loading flips do not refetch changes.list; deleted file renders diff/comments/hunks; loading untracked waits before UntrackedDiff", async () => {
  const DEL_DIFF = "diff --git a/gone.ts b/gone.ts\n--- a/gone.ts\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-old one\n-old two\n";
  const UNTRACKED_DIFF = "diff --git a/new.ts b/new.ts\n--- /dev/null\n+++ b/new.ts\n@@ -0,0 +1,2 @@\n+from core\n+second line\n";
  let listCalls = 0;
  await mountChanges(
    {
      views: { file_tree: fileTree() },
      init: (core) => {
        core.on("changes.list", () => {
          listCalls++;
          return { root: ROOT_A, loading: false, files: fileTree().changes, truncated: false, branch: "main" };
        });
      },
    },
    async ({ core, hand }) => {
      core.on("comment.add", () => ({ comment: "com_77" }));
      core.on("doc.open", () => ({ doc: "doc_77", rev: 1, line_end: "lf", readonly: false, serial: "1", oldest_base: 0, saved: 1, text: large("disk fallback\n") }));
      core.on("doc.close", () => ({ closed: true }));

      // 1. Repeated ft.loading flips must NOT trigger extra changes.list calls.
      const callsBeforeFlip = listCalls;
      core.show({ file_tree: fileTree({ loading: true }) });
      await hand.pass();
      core.show({ file_tree: fileTree({ loading: false }) });
      await hand.pass();
      core.show({ file_tree: fileTree({ loading: true }) });
      await hand.pass();
      assert.equal(listCalls, callsBeforeFlip, "ft.loading toggles must not refetch changes.list");

      // 2. Deleted file with a real core deletion diff renders diff, old-line comment, and Stage hunk — without Open file.
      await hand.press(/^gone\.ts/);
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "gone.ts", state: "deleted" }, scope: "uncommitted", staged: false },
          diff: { text: DEL_DIFF, loading: false },
        }),
      });
      await hand.pass();
      assert.match(hand.text, /old one/);
      assert.equal(hand.buttons("Open file").length, 0, "deleted file must not offer Open file");
      assert.equal(hand.buttons(/^Stage hunk/).length, 1, "deleted file diff must allow Stage hunk");
      await hand.press("Comment on old line 1");
      await hand.types("Line comment", "Why remove old one?");
      await hand.press("Add comment");
      assert.deepEqual(hand.sent().filter((c) => c.type === "comment.add").at(-1), {
        type: "comment.add",
        on: { kind: "code", tab: "tab_13", path: "gone.ts", line: 1, hunk: "@@ -1,2 +0,0 @@" },
        text: "Why remove old one?",
        session: "ses_1",
      });

      // 3. Untracked file with pending selection or loading diff waits ("Reading the diff…") and does NOT call doc.open.
      core.on("changes.select", () => LATER);
      await hand.press(/^new\.ts/);
      const selReq = core.running("changes.select");
      assert.match(hand.text, /Reading the diff…/);
      assert.equal(hand.sent().filter((c) => c.type === "doc.open").length, 0, "must not call doc.open while changes.select is pending");

      core.show({
        file_tree: fileTree({
          selected: { file: { path: "new.ts", state: "untracked" }, scope: "uncommitted", staged: false },
          diff: { text: "", loading: true },
        }),
      });
      core.finish(selReq, {});
      await hand.pass();
      assert.match(hand.text, /Reading the diff…/);
      assert.equal(hand.sent().filter((c) => c.type === "doc.open").length, 0, "must not call doc.open while core diff is loading");

      // Once core supplies the real diff, render it directly without falling back to doc.open.
      core.show({
        file_tree: fileTree({
          selected: { file: { path: "new.ts", state: "untracked" }, scope: "uncommitted", staged: false },
          diff: { text: UNTRACKED_DIFF, loading: false },
        }),
      });
      await hand.pass();
      assert.match(hand.text, /from core/);
      assert.equal(hand.sent().filter((c) => c.type === "doc.open").length, 0, "must not call doc.open when core supplies the untracked diff");
    },
  );
});

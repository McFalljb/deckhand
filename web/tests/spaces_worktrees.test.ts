// Part L contracts: Spaces (project add/rename/forget_missing, Dry Docks, recent folders,
// hide/unhide, mark_all_read), Worktrees (list, open in Files without moving Changes,
// start session, identity-bound remove), conversation search (monotonic serials & stale-reply
// rejection), Session Info (actual folder & transcript path via local copy sheet, never display
// name, never credentials), conversation rename, and Send to Atlas (paste without submit +
// local copy fallback on failure or copied=true).

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { ConversationId, Views, WorktreeRow } from "../src/net/protocol.ts";
import { LATER, refuse } from "./core.ts";
import { at, desk, keyed, onScreen, session } from "./desk.ts";
import { seeded } from "./seeds.ts";

const SIZE = { pane: { cols: 80, rows: 24, width: 640, height: 384 } };
const ROOT_MAIN = `@${"0".repeat(32)}/w`;
const ROOT_FEAT = `@${"1".repeat(32)}/wt-feat`;
const ROOT_CHANGES = `@${"2".repeat(32)}/wt-review`;

const mainText = (hand: { root: { find(p: (it: { localName: string }) => boolean): { textContent: string } | null } }) =>
  hand.root.find((it) => it.localName === "main")!.textContent;

test("Spaces: add project from Dry Dock or recent folder without host paths, forget missing, hide/unhide, rename, and mark all read", async () => {
  const base = desk();
  const views: Views = {
    projects: {
      ...base.projects,
      prj_7: {
        project: "prj_7",
        name: "gone-repo",
        folder: `@${"3".repeat(32)}/gone`,
        repository: true,
        mark: "quiet",
        unseen: false,
        missing: true,
        temporary: false,
        hidden: false,
      },
    },
    workspaces: {
      ...base.workspaces!,
      order: ["prj_1", "prj_7", `prj_3@${"1".repeat(16)}`],
      docks: [
        {
          dock: "dock_1",
          name: "API Bundle",
          created: 1,
          folder: "/private/should-never-appear/dock",
          resources: [{ live: true, resource: { alias: "api", method: "worktree", source: `@${"4".repeat(32)}/api` } }],
        },
      ],
      recent: [
        { folder: `@${"5".repeat(32)}/scratch`, name: "scratch-tool", missing: false },
        { folder: `@${"6".repeat(32)}/lost`, name: "missing-recent", missing: true },
      ],
    },
  };

  await onScreen({ isPhone: true, views }, async ({ hand, core }) => {
    core.on("session.mark_all_read", () => ({ count: 2 }));
    core.on("project.forget_missing", () => ({ count: 1 }));
    core.on("project.add", () => ({ project: "prj_9" }));

    await hand.press("Spaces");
    // Host paths and hidden projects must not appear by default.
    assert.doesNotMatch(mainText(hand), /should-never-appear|secret|missing-recent|0000/);
    assert.match(mainText(hand), /API Bundle.*api.*scratch-tool/s);

    // Mark all read
    await hand.press("Mark all read");
    assert.deepEqual(hand.sent().at(-1), { type: "session.mark_all_read" });
    assert.match(hand.text, /Marked 2 as read/);

    // Forget missing (single row + all missing)
    await hand.press("Forget gone-repo");
    assert.deepEqual(hand.sent().at(-1), { type: "project.forget_missing", which: { projects: ["prj_7"] } });
    await hand.press("Forget missing");
    assert.deepEqual(hand.sent().at(-1), { type: "project.forget_missing", which: { all: true } });

    // Show hidden and unhide secret project
    await hand.press("Show hidden (1)");
    assert.match(mainText(hand), /secret/);
    await hand.press("Unhide");
    assert.deepEqual(hand.sent().at(-1), { type: "session.hide", what: { kind: "project", project: "prj_2" }, hidden: false });

    // Add from Dry Dock by dock id (never raw path)
    await hand.press("Open session");
    assert.deepEqual(hand.sent().find((c) => c.type === "project.add"), { type: "project.add", what: { kind: "dock", dock: "dock_1" } });

    // Go back to Spaces and add from recent folder handle
    await hand.press("Back");
    await hand.press("Add project");
    assert.deepEqual(hand.sent().filter((c) => c.type === "project.add").at(-1), {
      type: "project.add",
      what: { kind: "folder", folder: `@${"5".repeat(32)}/scratch` },
    });

    // Rename project and bind to shown identity
    await hand.press("Back");
    await hand.press(/^app/);
    await hand.press("Rename project");
    await hand.types("Project name", "app-renamed");
    await hand.press("Save name");
    assert.deepEqual(hand.sent().at(-1), { type: "project.rename", project: "prj_1", name: "app-renamed" });
  });
});

test("Worktrees: list checkouts, open in Files without moving Changes root, start session, and bind remove to shown identity", async () => {
  const worktrees: WorktreeRow[] = [
    { path: ROOT_MAIN, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main", commit: "111122223333" }, work: { changed: 0, merged: true } },
    { path: ROOT_FEAT, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feat/login", commit: "aaaabbbbcccc" }, work: { changed: 2, merged: false, ahead: 1 } },
  ];
  const views: Views = {
    file_tree: {
      root: ROOT_MAIN,
      checkouts: worktrees,
      expanded: [],
      hide_ignored: false,
      filter: "",
      page: 0,
      tree: { rows: [], pages: 1, loading: false },
      changes: [],
      loading: false,
      outline: [],
    },
    tabs: {
      ...desk().tabs,
      tab_13: { ...desk().tabs!.tab_13!, shows: { kind: "changes", root: ROOT_CHANGES } },
    },
  };

  await onScreen({ isPhone: true, views }, async ({ hand, core, page }) => {
    let listReply = {
      root: ROOT_MAIN,
      base: ROOT_MAIN,
      loading: false,
      worktrees,
      branches: [{ name: "chore/cleanup", current: false, merged: true, subject: "Tidy scripts" }],
    };
    core.on("worktree.list", () => listReply);
    core.on("worktree.session", () => ({ session: "ses_4", tab: "tab_40" }));
    core.on("worktree.remove", () => ({}));
    core.on("file_tree.set_root", ({ path }) => {
      if (path) core.show({ file_tree: { ...views.file_tree!, root: path } });
      return {};
    });

    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Worktrees");

    assert.deepEqual(hand.sent().at(-1), { type: "worktree.list", path: ROOT_MAIN });
    assert.match(mainText(hand), /main.*In Files.*feat\/login.*2 changed.*1 ahead.*chore\/cleanup/s);

    // Open feat/login in Files: moves file_tree.root, NEVER mutates Changes tab root!
    await hand.press("Open in Files");
    assert.deepEqual(hand.sent().at(-1), { type: "file_tree.set_root", path: ROOT_FEAT, base: ROOT_MAIN });
    assert.equal(page.shown.getState().views.file_tree?.root, ROOT_FEAT);
    const changesTab = page.shown.getState().views.tabs?.tab_13;
    assert.equal(changesTab?.shows.kind === "changes" && changesTab.shows.root, ROOT_CHANGES, "Changes root stays independent of Files root");

    // Start new session in feat/login worktree
    const featStartBtn = hand.buttons("New session here")[1];
    assert.ok(featStartBtn);
    featStartBtn.click();
    await hand.pass();
    assert.deepEqual(hand.sent().at(-1), { type: "worktree.session", project: "prj_1", path: ROOT_FEAT, size: SIZE });

    // Return to Worktrees and test identity-bound removal
    await hand.press("Back");
    await hand.press("Worktrees");
    await hand.press("Remove worktree…");
    assert.equal(hand.buttons("Confirm remove worktree").length, 1);

    // If the worktree identity changes before confirming, confirmation must reset (no stale remove)
    listReply = {
      ...listReply,
      worktrees: [
        worktrees[0],
        { ...worktrees[1], git: { ...worktrees[1].git!, commit: "dddddddd9999" } },
      ],
    };
    await hand.press("Refresh worktrees");
    assert.equal(hand.buttons("Confirm remove worktree").length, 0, "changed commit resets remove confirmation");

    // Confirm on the fresh identity — worktree.remove asks at the Mac before executing (browser can only cancel)!
    core.asksFirst("worktree.remove", "Remove worktree feat/login?");
    await hand.press("Remove worktree…");
    await hand.press("Confirm remove worktree");
    const confirmDialog = hand.dialog("Confirm");
    assert.ok(confirmDialog, "worktree.remove opens confirmation dialog");
    assert.match(confirmDialog.textContent, /itself can agree to this/);
    assert.equal(hand.buttons("Confirm").length, 0, "browser cannot self-approve worktree.remove");
    assert.equal(core.did.some((it) => it.command.type === "worktree.remove"), false, "not executed before Mac confirms");
    const removeAsk = core.asks().find((id) => !["ask_1002", "ask_1003"].includes(id))!;
    core.userAnswers(removeAsk, true);
    await hand.pass();
    assert.equal(core.did.some((it) => it.command.type === "worktree.remove"), true, "executed after Mac confirms");
    assert.deepEqual(hand.sent().filter((c) => c.type === "worktree.remove"), [{ type: "worktree.remove", path: ROOT_FEAT }]);
  });
});

test("Session Info: respects browser handle contract (no opaque handle/host path leaks), copies relative path & facts, renames, and Send to Atlas falls back to local copy", async () => {
  const base = desk();
  const views: Views = {
    sessions: {
      ...base.sessions,
      ses_1: session(1, { mark: "working", conversation: "conv_1", title: "Friendly Display Name" }),
    },
  };
  await onScreen({ isPhone: true, views }, async ({ hand, core }) => {
    const nestedHandle = `@${"0".repeat(32)}/packages/api`;
    const bareHandle = `@${"0".repeat(32)}`;
    const infoText = "Project: app (packages/api)\nTitle: Friendly Display Name";
    let currentTitle = "Friendly Display Name";
    let currentFolder = nestedHandle;

    core.on("conversation.info", ({ conversation, copy }) => {
      assert.equal(copy, undefined, "browser must not ask the Mac to copy to the Mac clipboard");
      return {
        conversation,
        harness: "pi",
        title: currentTitle,
        folder: currentFolder,
        // Real browser wire contract: `file` is local-only HostPath and omitted for browsers.
        text: infoText,
        project: "prj_1",
        model: "sonnet",
        used: 10,
      };
    });
    core.on("conversation.rename", ({ title }) => {
      currentTitle = title;
      return {};
    });

    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Session info for Friendly Display Name");

    const sheet = () => hand.dialog("Session info")!;
    // Opaque @<32hex> handle must NEVER be displayed or offered as a host path!
    assert.doesNotMatch(sheet().textContent, new RegExp(`@${"0".repeat(32)}`));
    assert.match(sheet().textContent, /packages\/api/);
    assert.match(sheet().textContent, /Available on desk only/);
    assert.doesNotMatch(sheet().textContent, /Bearer|sk-|token/i);
    assert.equal(hand.buttons("Copy folder path").length, 0, "never label browser handle as host folder path");
    assert.equal(hand.buttons("Copy transcript path").length, 0, "omitted local-only transcript file has no copy button");

    const closeCopy = async () => {
      const btn = hand.dialog("Copy")!.find((it) => it.localName === "button" && hand.nameOf(it) === "Close")!;
      btn.click();
      await hand.pass();
    };

    // Copy relative path -> nested path under handle, NEVER opaque handle or display name!
    await hand.press("Copy relative path");
    assert.equal(hand.field("Text to copy").value, "packages/api");
    assert.notEqual(hand.field("Text to copy").value, nestedHandle);
    assert.notEqual(hand.field("Text to copy").value, "Friendly Display Name");
    await closeCopy();

    // Copy session info -> full formatted facts
    await hand.press("Copy session info");
    assert.equal(hand.field("Text to copy").value, infoText);
    await closeCopy();

    // Send to Atlas succeeds (pastes without submitting)
    core.on("atlas.draft", () => ({ copied: false }));
    await hand.press("Send to Atlas");
    assert.deepEqual(hand.sent().at(-1), { type: "atlas.draft", conversation: "conv_1" });
    assert.match(hand.text, /Pasted into Atlas without sending/);

    // Send to Atlas returns copied=true fallback -> opens local copy sheet with facts!
    core.on("atlas.draft", () => ({ copied: true, why: "Atlas prompt is busy" }));
    await hand.press("Send to Atlas");
    assert.match(hand.text, /Atlas prompt is busy/);
    assert.equal(hand.field("Text to copy").value, infoText);
    await closeCopy();

    // Send to Atlas refuses/fails -> still opens local copy sheet so facts are available to copy!
    core.on("atlas.draft", () => refuse("not_installed", "Atlas is not installed."));
    await hand.press("Send to Atlas");
    assert.match(hand.text, /Atlas is not installed/);
    assert.equal(hand.field("Text to copy").value, infoText);
    await closeCopy();

    // Rename conversation (also switches to bare handle on refresh to verify bare-handle desktop-only handling)
    currentFolder = bareHandle;
    await hand.types("Conversation title", "Renamed Session");
    await hand.press("Rename conversation");
    assert.deepEqual(hand.sent().filter((c) => c.type === "conversation.rename"), [
      { type: "conversation.rename", conversation: "conv_1", title: "Renamed Session" },
    ]);
    assert.match(sheet().textContent, /Renamed Session/);
    assert.doesNotMatch(sheet().textContent, new RegExp(`@${"0".repeat(32)}`));
    assert.match(sheet().textContent, /stays on desk/);
    assert.equal(hand.buttons("Copy relative path").length, 0, "bare handle has no relative path to copy");
    assert.equal(hand.buttons("Copy folder path").length, 0, "bare handle is never copied as host path");
  });
});

test("Regression (F4): pending atlas.draft never restores old session facts after unpair or switching conversations", async () => {
  const base = desk();
  const views: Views = {
    sessions: {
      ...base.sessions,
      ses_1: session(1, { mark: "working", conversation: "conv_1", title: "Alpha" }),
      ses_2: session(2, { mark: "waiting", conversation: "conv_2", title: "Beta" }),
    },
  };
  await onScreen({ isPhone: true, views }, async ({ hand, core, browser }) => {
    core.on("conversation.info", ({ conversation }) => ({
      conversation,
      harness: "pi",
      title: conversation === "conv_1" ? "Alpha" : "Beta",
      folder: `@${"0".repeat(32)}`,
      text: `Facts of ${conversation}`,
      project: "prj_1",
    }));
    core.on("atlas.draft", () => LATER);

    // Case 1: switch conversations while atlas.draft is pending, then refuse -> no stale copy sheet!
    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Session info for Alpha");
    await hand.press("Send to Atlas");
    const firstReq = core.running("atlas.draft");
    // Close Alpha's sheet and open Beta's sheet
    await hand.press("Close");
    await hand.press("Session info for Beta");
    core.finish(firstReq, refuse("not_installed", "Atlas is not installed."));
    await hand.pass();
    assert.equal(hand.dialog("Copy"), null, "delayed refusal for old conversation must not open Copy sheet");

    // Case 2: unpair while atlas.draft is pending -> Requests.giveUp resolves unknown -> never opens Copy sheet even after re-pairing!
    await hand.press("Send to Atlas");
    assert.equal(core.runningAll("atlas.draft").length, 1);
    const savedPaired = browser.paired;
    browser.cut();
    browser.paired = null;
    await hand.pass(1100);
    // Re-pair so paired sheets would render if the old continuation had stored a stale Copy sheet in UI state.
    browser.paired = savedPaired;
    await hand.pass(1100);
    assert.equal(hand.dialog("Copy"), null, "unpair during pending atlas.draft must never retain or open Copy sheet with old facts");
  });
});

test("Regression (F6): worktree.remove is link-bound and never replays across reconnect after not_run", async () => {
  const worktrees: WorktreeRow[] = [
    { path: ROOT_MAIN, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main", commit: "111122223333" }, work: { changed: 0, merged: true } },
    { path: ROOT_FEAT, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feat/login", commit: "aaaabbbbcccc" }, work: { changed: 0, merged: true } },
  ];
  await onScreen({ isPhone: true }, async ({ hand, core, browser }) => {
    core.on("worktree.list", () => ({ root: ROOT_MAIN, base: ROOT_MAIN, loading: false, worktrees, branches: [] }));
    core.on("worktree.remove", () => ({}));

    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Worktrees");
    await hand.press("Remove worktree…");
    // Click confirm and cut link before command arrives at core; on reconnect core replies not_run.
    hand.button("Confirm remove worktree").click();
    browser.cut();
    await hand.pass(1500);
    assert.equal(
      core.did.filter((it) => it.command.type === "worktree.remove").length,
      0,
      "destructive worktree.remove must not replay on new link after not_run",
    );
  });
});

test("Regression (F7): delayed worktree.session, project.add, and session.hide replies never override newer navigation", async () => {
  const base = desk();
  const views: Views = {
    workspaces: {
      ...base.workspaces!,
      docks: [{ dock: "dock_1", name: "API Bundle", created: 1, resources: [] }],
    },
  };
  await onScreen({ isPhone: true, views }, async ({ hand, core, page }) => {
    const worktrees: WorktreeRow[] = [
      { path: ROOT_MAIN, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main", commit: "111122223333" } },
    ];
    core.on("worktree.list", () => ({ root: ROOT_MAIN, base: ROOT_MAIN, loading: false, worktrees, branches: [] }));
    core.on("worktree.session", () => LATER);
    core.on("project.add", () => LATER);
    core.on("session.hide", () => LATER);

    // 1. Start worktree.session, navigate to Session 2 before it finishes -> must stay on Session 2!
    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Worktrees");
    await hand.press("New session here");
    const wtReq = core.running("worktree.session");
    await hand.press(/^Now/);
    await hand.press("Open Session 2");
    assert.equal(page.shown.getState().views.desk?.session, "ses_2");
    core.finish(wtReq, { session: "ses_4", tab: "tab_40" });
    await hand.pass();
    assert.equal(page.shown.getState().views.desk?.session, "ses_2", "delayed worktree.session must not hijack newer session navigation");

    // 2. Start project.add (Dry Dock), navigate to Atlas before it finishes -> must stay on Atlas!
    await hand.press("Back");
    await hand.press("Spaces");
    await hand.press("Open session");
    const addReq = core.running("project.add");
    await hand.press(/^Atlas/);
    const selectBefore = hand.sent().filter((c) => c.type === "project.select").length;
    core.finish(addReq, { project: "prj_9" });
    await hand.pass();
    assert.equal(hand.sent().filter((c) => c.type === "project.select").length, selectBefore, "delayed project.add must not select project after navigating away");

    // 3. Hide project, navigate to Session 1 before it finishes -> must stay on Session 1!
    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Hide project");
    const hideReq = core.running("session.hide");
    await hand.press(/^Now/);
    await hand.press(/^Session 1/);
    assert.equal(page.shown.getState().views.desk?.session, "ses_1");
    core.finish(hideReq, {});
    await hand.pass();
    assert.equal(page.shown.getState().views.desk?.session, "ses_1", "delayed project hide must not navigate back to Spaces");
  });
});

test("Spaces: refused machine offers machine-specific Try again while offline offers Connect", async () => {
  const base = desk();
  const REFUSED_BOX = "2".repeat(16);
  const views: Views = {
    workspaces: {
      ...base.workspaces!,
      machines: [
        { os: "linux", arch: "x86_64", machine: "1".repeat(16), name: "Offline box", state: "offline" },
        { os: "linux", arch: "x86_64", machine: REFUSED_BOX, name: "Refused box", state: "refused" },
      ],
    },
  };
  await onScreen({ isPhone: true, views }, async ({ hand }) => {
    await hand.press("Spaces");
    assert.equal(hand.buttons("Connect").length, 1);
    assert.equal(hand.buttons("Try again").length, 1);
    await hand.press("Try again");
    assert.deepEqual(hand.sent().at(-1), { type: "machine.connect", machine: REFUSED_BOX });
  });
});

test("Spaces: hiding sessions/conversations, local filters, and clearing drafts on unpair", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, browser, page }) => {
    await hand.press("Spaces");
    await hand.press(/^app/);

    // Local filter narrows Spaces open sessions list
    await hand.press("Waiting");
    assert.match(mainText(hand), /Session 2/);
    assert.doesNotMatch(mainText(hand), /Session 1/);
    await hand.press("All");
    assert.match(mainText(hand), /Session 1/);

    // Hide open session and earlier conversation
    await hand.press("Hide Session 1");
    assert.deepEqual(hand.sent().at(-1), { type: "session.hide", what: { kind: "session", session: "ses_1" }, hidden: true });
    await hand.press("Hide An earlier one");
    assert.deepEqual(hand.sent().at(-1), { type: "session.hide", what: { kind: "conversation", conversation: "conv_old" }, hidden: true });

    // Unsent rename draft blocks auto-reload and clears cleanly on unpair
    await hand.press("Rename project");
    await hand.types("Project name", "unsent-name");
    assert.equal(page.hasUnsent(), true, "dirty rename draft registers via holdsUnsent");

    browser.cut();
    browser.paired = null;
    await hand.pass(1100);
    assert.equal(page.hasUnsent(), false, "unpair clears local rename draft");
  });
});

test("Property (multi-seed): conversation.search monotonic serials always discard out-of-order late replies", async () => {
  for (const { seed, numRuns } of seeded(12)) {
    await fc.assert(
      fc.asyncProperty(
        fc.array(fc.stringMatching(/^[a-z]{2,8}$/), { minLength: 2, maxLength: 5 }),
        fc.boolean(),
        async (queries, reverseFinish) => {
          const hist = keyed(
            "conversation",
            queries.map((q, i) => ({
              conversation: `conv_${i + 1}` as ConversationId,
              harness: "pi",
              title: `Hit ${q} #${i + 1}`,
              changed: i + 1,
              hidden: false,
              gone: false,
            })),
          );
          await onScreen({ isPhone: true, views: { history: hist } }, async ({ hand, core }) => {
            const pending: Array<{ req: ReturnType<typeof core.running>; serial: number; hit: ConversationId }> = [];
            core.on("conversation.search", () => LATER);

            await hand.press("Spaces");
            for (let i = 0; i < queries.length; i++) {
              await hand.types("Search conversations", queries[i]);
              await hand.sends("Search conversations");
              const running = core.runningAll("conversation.search").at(-1)!;
              const lastCmd = hand.sent().filter((c) => c.type === "conversation.search").at(-1)! as { serial: number };
              pending.push({ req: running, serial: lastCmd.serial, hit: `conv_${i + 1}` as ConversationId });
            }

            // Strictly increasing serials
            for (let i = 1; i < pending.length; i++) {
              assert.ok(pending[i].serial > pending[i - 1].serial);
            }

            // Finish out of order (newest first when reverseFinish, else oldest first)
            const order = reverseFinish ? [...pending].reverse() : pending;
            for (const item of order) {
              core.finish(item.req, { serial: item.serial, hits: [item.hit] });
              await hand.pass();
            }

            // Only the newest query's hit must be displayed!
            assert.ok(mainText(hand).includes(`Hit ${queries.at(-1)} #${queries.length}`), `expected latest hit for ${queries.at(-1)}`);
            for (let i = 0; i < queries.length - 1; i++) {
              assert.ok(!mainText(hand).includes(`Hit ${queries[i]} #${i + 1}`), `stale hit #${i + 1} must not appear`);
            }
          });
        },
      ),
      { seed, numRuns },
    );
  }
});

test("Spaces: permission gating hides unavailable L commands and leaves views readable", async () => {
  await onScreen({ isPhone: true, views: { ...at(), actions: { can: ["session.show_none", "project.select"] } } }, async ({ hand }) => {
    await hand.press("Spaces");
    assert.equal(hand.buttons("Mark all read").length, 0);
    assert.equal(hand.buttons("Search conversations").length, 0);
    await hand.press(/^app/);
    assert.match(mainText(hand), /Session 1.*An earlier one/s);
    assert.equal(hand.buttons("Worktrees").length, 0);
    assert.equal(hand.buttons("Rename project").length, 0);
    assert.equal(hand.buttons(/Hide/).length, 0);
  });
});

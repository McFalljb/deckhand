// The frame of the new page (src/page/app): the link and pairing, approvals, the links of notifications, what stands over it, and
// what holds for every screen.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { AskRow, CommandName, Refusal, Views } from "../src/net/protocol.ts";
import { destination } from "../src/page/app/routes.ts";
import { BROWSERS_COMMANDS, inBrowser } from "./browser.ts";
import { large, LATER, refuse } from "./core.ts";
import { agentIn, asked, at, bell, crashed, desk, keyed, job, keys, needs, onScreen, tab, type Hand, type OnScreen } from "./desk.ts";
import { FakeEvent, type FakeElement } from "./fakedom.ts";

// ---- approvals

const wants = (n: number, summary: string, more: object = { token: "a".repeat(64), may_cancel: true }): AskRow => asked(`ask_${1000 + n}`, { kind: "confirm", command: "file.trash", summary, may_cancel: false, ...more }, { at: n });
const confirmations = (...rows: AskRow[]): Views => ({ confirmations: keyed("ask", rows) });
/** A finger or a mouse on this, and then off it. */
const puts = (it: FakeElement) => it.dispatchEvent(new FakeEvent("pointerdown", { bubbles: true }));
const lifts = (it: FakeElement) => it.dispatchEvent(new FakeEvent("click", { bubbles: true, detail: 1 }));

test("an approval: the oldest first and how many more; yes and no go to the core, and one that this browser can't answer holds up no other", async () => {
  await onScreen({}, async ({ hand, core, page }) => {
    core.asksFirst("file.trash", "3 files.");
    const [one, two] = ["/a", "/b"].map((path) => page.run("file.trash", { paths: [path] }));
    await hand.pass();
    core.show(confirmations(wants(-2, "Only there", { may_cancel: false })));
    await hand.pass();
    const bar = () => hand.dialog("Confirm");
    assert.match(bar()!.textContent, /3 files\..*1 more after this/s);
    assert.doesNotMatch(bar()!.textContent, /Only there/);
    await hand.press("Confirm");
    assert.equal((await one).end, "ok");
    assert.doesNotMatch(bar()!.textContent, /more after/);
    await hand.press("Cancel");
    const ended = await two;
    assert.equal(ended.end === "refused" && ended.refusal.code, "declined");
    assert.equal(bar(), null);
    // of this one there is only a no
    core.show(confirmations(wants(1, "Take it away?", { may_cancel: true })));
    await hand.pass();
    assert.match(bar()!.textContent, /Take it away\?.*itself can agree to this/s);
    assert.equal(hand.buttons("Confirm").length, 0);
  });
});

test("an approval agrees to what was shown when the finger or the key went down: if anything else stands there by then, nothing is sent and the new words are there", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const decided = () => core.heard.filter((it) => it.type === "command" && it.command.type.startsWith("confirm.")).length;
    let n = 0;
    for (const becomes of ["the same row with other words", "another row", "a row before it", "none"])
      for (const how of ["a finger, on what is there now", "a finger, on what was", "a key"])
        for (const name of ["Confirm", "Cancel"]) {
          n += 3;
          const what = `${becomes}, ${how}, ${name}`, before = decided(), first = wants(n, `Do ${n}?`), worse = (n: number) => wants(n, "Do something worse?");
          core.show(confirmations(first));
          await hand.pass();
          const button = hand.button(name);
          if (how !== "a key") puts(button);
          core.show(becomes === "none" ? confirmations() : becomes === "another row" ? confirmations(worse(n + 1)) : becomes === "a row before it" ? confirmations(worse(n - 1), first) : confirmations(worse(n)));
          await hand.pass();
          const now = hand.buttons(name)[0] ?? button;
          // (a key that comes up presses the button that still has the focus: one that is gone has none)
          if (how !== "a key") lifts(how === "a finger, on what was" ? button : now);
          else if (now === button) button.click();
          await hand.pass();
          assert.equal(decided(), before, what);
          assert.equal(hand.dialog("Confirm")?.textContent.includes("Do something worse?") ?? false, becomes !== "none", what);
          if (becomes === "none") continue;
          // and what is read now can be decided
          puts(hand.button(name));
          lifts(hand.button(name));
          await hand.pass();
          assert.equal(decided(), before + 1, what);
          core.show(confirmations());
          await hand.pass();
        }
  });
});

test("an approval over another link is another one, and a key or a screen reader needs no pointer", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    core.show(confirmations(wants(2, "First question")));
    await hand.pass();
    const button = hand.button("Confirm");
    puts(button);
    browser.cut();
    await hand.pass(1100);
    lifts(hand.button("Confirm"));
    await hand.pass();
    assert.deepEqual([hand.sent(), hand.button("Confirm") === button], [[], false]);
    await hand.press("Confirm");
    assert.equal(hand.sent().length, 1);
  });
});

// ---- the link

const refused = (code: Refusal["code"], message: string): Refusal => ({ code, message });

test("without a link the last views stay, and nothing can be done; each reason has its words and its one button", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    const isInert = () => hand.root.find((it) => it.getAttribute("inert") !== null) !== null;
    assert.equal(isInert(), false);
    await hand.press(/^Notifications/);
    core.isDown = true;
    browser.cut();
    await hand.pass();
    assert.match(hand.text, /Reconnecting….*Session 1/s);
    assert.deepEqual([isInert(), hand.dialog("Notifications"), hand.buttons("Try again").length], [true, null, 1]);
    core.isDown = false;
    await hand.press("Try again");
    assert.deepEqual([hand.dialog("Notifications") !== null, hand.buttons("Try again").length], [true, 0]);
    await hand.press("Close");
    assert.equal(isInert(), false);

    core.endLinks(refused("switched_off", "Web access is switched off."));
    await hand.pass(60_000);
    assert.match(hand.text, /Web access is switched off\..*Session 1/s);
    assert.equal(browser.wires.length, 2, "only the user tries again");
    await hand.press("Try again");
    assert.equal(isInert(), false);
  });
});

test("another version: the page loads itself anew, but not while something typed isn't sent; then a bar offers it", async () => {
  for (const types of [false, true]) {
    await onScreen({}, async ({ hand, core, browser }) => {
      if (types) await hand.types("Reply", "a thought");
      core.restart({ version: "2.1.0" });
      await hand.pass(1100);
      assert.equal(browser.reloads, types ? 0 : 1);
      if (!types) return;
      assert.match(hand.text, /Deckhand was updated.*haven't sent is lost/);
      assert.equal(hand.field("Reply").value, "a thought");
      // once nothing is unsent, there is nothing to warn of
      await hand.types("Reply", "");
      assert.doesNotMatch(hand.text, /haven't sent/);
      await hand.press("Reload page");
      assert.equal(browser.reloads, 1);
    });
  }
  await onScreen({}, async ({ hand, core, browser }) => {
    await hand.types("Reply", "a thought");
    core.endLinks(refused("client_outdated", "This page is too old."));
    await hand.pass();
    assert.match(hand.text, /This page is too old\..*haven't sent is lost/);
    assert.deepEqual([hand.field("Reply").value, browser.reloads], ["a thought", 0]);
    await hand.press("Reload anyway");
    assert.equal(browser.reloads, 1);
  });
  // a document's text is unsent, too, until the user doesn't need it
  await onScreen({}, async ({ hand, core, documents }) => {
    core.on("doc.open", () => ({ doc: "doc_1", rev: 3, line_end: "lf", readonly: false, serial: "5", oldest_base: 0, saved: 1, text: large("ab") }));
    core.on("doc.edit", () => refuse("internal"));
    const file = documents.open("doc_1", "tab_12"), leaves = file.enters("tab_12", true);
    await hand.pass();
    file.types([{ at: 0, delete: 0, insert: "mine" }], { from: 4, to: 4 }, 0);
    await hand.pass(100);
    core.endLinks(refused("client_outdated", "This page is too old."));
    await hand.pass();
    assert.ok(hand.buttons("Reload anyway").length);
    leaves();
    file.drops();
    await hand.pass();
    assert.ok(hand.buttons("Reload page").length);
  });
});

test("unpaired: nothing of what was shown, typed, said, still ran or was to come is left, the page says why and asks for a code; then it begins with Now", async () => {
  await onScreen({}, async ({ hand, core, browser, page, win, ui }) => {
    await hand.types("Reply", "a secret");
    core.on("shell.open", () => LATER);
    await hand.press(/^Session 1/);
    await hand.press("New shell");
    core.say({ type: "toast", text: "Private project finished", tone: "warning" });
    await hand.pass();
    assert.match(hand.text, /Private project finished/);
    browser.cut();
    win.location.hash = "#s/ses_4";
    win.send("hashchange");
    browser.paired = null;
    await hand.pass(1100);
    assert.match(hand.text, /doesn't let this browser in any more/);
    assert.doesNotMatch(hand.text, /Session|secret|Private project finished|Nobody can tell/);
    assert.ok(hand.field("Pairing code") && hand.buttons("Pair").length === 1);
    assert.deepEqual([page.hasUnsent(), browser.stored, ui().ui.getState().toasts], [false, null, []]);

    browser.stored = browser.paired = "2".repeat(64);
    core.show(at("ses_1", "tab_10"));
    page.start();
    await hand.pass();
    assert.deepEqual(hand.last(), { type: "session.show_none" });
    assert.match(hand.text, /Needs you/);
    assert.equal(hand.field("Reply").value, "");
  });
});

test("another store has other ids: the page begins on Now, wherever the user was or a notification led", async () => {
  for (const taps of [false, true]) {
    await onScreen({}, async ({ hand, core, win }) => {
      await hand.press(/^Session 1/);
      await hand.press("Session actions");
      core.restart({ store: false });
      if (taps) {
        await hand.pass();
        win.location.hash = "#s/ses_4";
        win.send("hashchange");
      }
      await hand.pass(1100);
      assert.deepEqual([hand.last(), hand.dialog("Session")], [{ type: "session.show_none" }, null]);
      assert.match(hand.text, /Needs you/);
    });
  }
});

// ---- the links of notifications

test("a notification's link is a session or none, and anything else is no place", () => {
  const to = (session: string) => ({ session, tab: null });
  const cases = [["#s/ses_5", to("ses_5")], [`#s/ses_5@${"1".repeat(16)}`, to(`ses_5@${"1".repeat(16)}`)], ["#deck", null], ["", undefined], ["#s/5", undefined], ["#s/ses_0", undefined], ["#s/ses_1.5", undefined], ["#s/tab_5", undefined], ["#s/ses_5/x", undefined],
    ["#s/ses_1234567890123456789", to("ses_1234567890123456789")], ["#s/ses_12345678901234567890", undefined], ["#s/ses_1@bad", undefined], [`#s/ses_1@${"A".repeat(16)}`, undefined], [`#s/ses_1@${"0".repeat(17)}`, undefined], ["#jobs", undefined]] as const;
  for (const [hash, is] of cases) assert.deepEqual(destination(hash), is, hash);
});

test("a notification that is tapped goes there once: when the page opens, while it is open, and after a lost link the last one", async () => {
  await onScreen({ isPhone: true, hash: "#s/ses_4" }, async ({ hand, core, browser, win }) => {
    const goes = () => core.heard.flatMap((it) => (it.type === "command" && /^session\.(focus|show_none)$/.test(it.command.type) ? [it.command] : []));
    const taps = (hash: string) => ((win.location.hash = hash), win.send("hashchange"));
    assert.deepEqual([goes(), win.location.hash], [[{ type: "session.focus", session: "ses_4" }], ""], "loaded anew, it goes there no more");
    assert.match(hand.text, /terminal of tab_40/);
    taps("#nowhere");
    core.isDown = true;
    browser.cut();
    await hand.pass();
    taps("#s/ses_1");
    taps("#s/ses_2");
    await hand.pass();
    assert.equal(goes().length, 1);
    core.isDown = false;
    await hand.pass(30_000);
    assert.deepEqual(goes().slice(1), [{ type: "session.focus", session: "ses_2" }]);
    taps("#deck");
    await hand.pass();
    assert.match(hand.text, /Needs you/);
  });
});

// ---- over the page, and around it

test("the core's messages show for a while, and it hears whether the page is looked at", async () => {
  await onScreen({}, async ({ hand, core }) => {
    core.say({ type: "toast", text: "The build is done.", tone: "success" });
    await hand.pass();
    assert.match(hand.text, /The build is done\./);
    assert.deepEqual(core.heard.find((it) => it.type === "facts"), { type: "facts", focused: true, hidden: false, light: false });
  });
});

test("a terminal's link, text to copy and text to select stand in a sheet; what covers a terminal is known to it", async () => {
  await onScreen({}, async ({ hand, ui }) => {
    await hand.press(/^Session 1/);
    const isShown = () => hand.root.one("a-terminal")!.getAttribute("data-shown");
    assert.equal(isShown(), "true");
    for (const [url, opens] of [["https://a.b/c", true], ["mailto:a@b.c", false], ["javascript:x()", false], ["file:///etc/passwd", false]] as const) {
      ui().asks({ is: "link", url });
      await hand.pass();
      const link = hand.root.find((it) => it.localName === "a");
      assert.deepEqual([hand.text.includes(url), link?.getAttribute("href") ?? null, isShown()], [true, opens ? url : null, "false"]);
      if (link) assert.equal(link.getAttribute("rel"), "noopener noreferrer");
    }
    await hand.press("Copy");
    assert.equal(hand.field("Text to copy").value, "file:///etc/passwd");
    ui().asks({ is: "select", text: "all of it" });
    await hand.pass();
    await hand.press("Copy");
    assert.equal(hand.field("Text to copy").value, "all of it");
    await hand.press("Close");
    assert.equal(isShown(), "true");
  });
});

// ---- every screen

const FC_ROOT = `@${"0".repeat(32)}/w`;
const FC_ROOT_B = `@${"1".repeat(32)}/w2`;
const FC_DIFF = "diff --git a/u.ts b/u.ts\n--- a/u.ts\n+++ b/u.ts\n@@ -1,2 +1,2 @@\n one\n-two\n+TWO\n";
const FC_CHANGES = [
  { file: { path: "s.ts", state: "modified" as const }, scope: "uncommitted" as const, staged: "all" as const, binary: false, credential: false, added: 1, removed: 0 },
  { file: { path: "u.ts", state: "modified" as const }, scope: "uncommitted" as const, staged: "none" as const, binary: false, credential: false, added: 1, removed: 1 },
];
const fcTree = (more: object = {}): Views => ({
  file_tree: {
    root: FC_ROOT,
    checkouts: [
      { path: FC_ROOT, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main" } },
      { path: FC_ROOT_B, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feat" } },
    ],
    expanded: [`${FC_ROOT}/src`],
    hide_ignored: true,
    filter: "",
    page: 0,
    tree: {
      rows: [
        { name: "src", kind: "folder", depth: 0, expanded: true, path: `${FC_ROOT}/src` },
        { name: "a.ts", kind: "file", depth: 1, expanded: false, path: `${FC_ROOT}/a.ts` },
      ],
      pages: 2,
      loading: false,
    },
    changes: FC_CHANGES,
    loading: false,
    outline: [],
    selected: { file: { path: "u.ts", state: "modified" }, scope: "uncommitted", staged: false },
    diff: { text: FC_DIFF, loading: false },
    ...more,
  },
  recoverable: { copy_1: { path: `${FC_ROOT}/draft.md`, rev: 2, at: 1, bytes: 42, diverged: false, missing: false, drawn: false } },
});
const fcHandlers = (core: OnScreen["core"]) => {
  core.on("changes.open", () => ({ tab: "tab_13", session: "ses_1" }));
  core.on("changes.list", () => ({ root: FC_ROOT, loading: false, files: FC_CHANGES, truncated: false, branch: "main" }));
  core.on("file.find", ({ root }) => ({ root: root ?? FC_ROOT, paths: ["a.ts"], more: 0, loading: false }));
  core.on("file.create", ({ path }) => ({ path }));
  core.on("file.create_folder", ({ path }) => ({ path }));
  core.on("file.move", ({ to }) => ({ path: to }));
  core.on("file.copy", ({ to }) => ({ path: to, copied: 1, skipped: [], failed: [] }));
  core.on("file.trash", ({ paths }) => ({ trashed: paths.map((path, i) => ({ trash: `trash_${i + 1}`, path })), failed: [] }));
  core.on("file.restore", () => ({ path: `${FC_ROOT}/a.ts` }));
  core.on("file.open", () => ({ tab: "tab_12", session: "ses_1" }));
  core.on("doc.open", () => ({ doc: "doc_2", rev: 1, line_end: "lf", readonly: false, serial: "1", oldest_base: 0, saved: 1, text: large("hello\n") }));
  core.on("doc.close", () => ({ closed: true }));
  core.on("doc.recover", ({ action }) => (action === "compare" ? { text: large("a\n"), disk: large("b\n"), diverged: true } : { doc: "doc_1" }));
  core.on("comment.list", () => ({
    comments: [
      { comment: "com_1", number: 1, source: "code", session: "ses_1", what: "Code", text: "Fix this", resolved: false, has_crop: false, tab: "tab_13", path: "u.ts", line: 2 },
      { comment: "com_2", number: 2, source: "code", session: "ses_1", what: "Code", text: "Check that", resolved: false, has_crop: false, tab: "tab_13", path: "u.ts", line: 1 },
    ],
  }));
  core.on("comment.add", () => ({ comment: "com_2" }));
};
const openFiles = async ({ hand, core, ui }: OnScreen) => (await hand.press(/^Session 1/), core.show({ ...at("ses_1", "tab_12"), ...fcTree() }), await hand.pass(), ui().opens("files"), await hand.pass());
const ROOT_W = `@${"0".repeat(32)}/w`;
const ROOT_WT = `@${"1".repeat(32)}/wt`;
function wireLX({ core }: OnScreen): void {
  core.on("session.mark_all_read", () => ({ count: 1 }));
  core.on("project.add", () => ({ project: "prj_1" }));
  core.on("project.forget_missing", () => ({ count: 1 }));
  core.on("worktree.list", () => ({
    root: ROOT_W,
    loading: false,
    worktrees: [
      { path: ROOT_W, main: true, can_remove: false, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "main", commit: "11112222" } },
      { path: ROOT_WT, main: false, can_remove: true, git: { bare: false, detached: false, locked: false, missing: false, forgettable: false, branch: "feat", commit: "33334444" } },
    ],
    branches: [{ name: "chore", current: false }],
  }));
  core.on("worktree.session", () => ({ session: "ses_4", tab: "tab_40" }));
  core.on("conversation.search", ({ serial }) => ({ serial, hits: ["conv_old"] }));
  core.on("conversation.info", ({ conversation }) => ({
    conversation,
    harness: "pi",
    title: "An earlier one",
    folder: `${ROOT_W}/packages/api`,
    text: "Project: app (packages/api)",
  }));
  core.on("atlas.draft", () => ({ copied: false }));
  core.on("agent.reload", () => ({ now: ["agt_1"], once_idle: [], cant: [] }));
  core.on("library.instructions", () => ({ files: [{ target: { kind: "everyone" }, mode: "inherit", text: "Rules", tokens: 4, read_only: true, warnings: [] }], native: [] }));
  core.on("memory.open", ({ what }) => ({
    what,
    title: "A note",
    text: "Remember this",
    date: 1,
    note: { note: "note_1#1234abcd", text: "Remember this", date: 1, owner: { kind: "everyone" }, author: { kind: "user_here" }, pinned: false, locked: false },
  }));
  core.on("memory.note", ({ replace, owner }) => {
    if (replace && owner) throw new Error("memory.note must not send both replace and owner");
    return { note: "note_1#5678ef01", owner: owner ?? { kind: "everyone" } };
  });
  core.on("skill.list", ({ edit }) => ({
    skills: edit === "deploy-check"
      ? [{ skill: "deploy-check", origin: "user", description: "Check deploy", version: 2, status: "active", by_agent: false, locked: false, pinned: false, uses: 1, files: { count: 1, bytes: 20, trusted: true, changed: false }, atlas_may_change: true, hash: "1".repeat(64), text: "Run check" }]
      : [],
    native: [],
  }));
  core.on("skill.write", ({ skill, op }) => ({ skill, version: 2, status: op === "archive" ? "archived" : "active" }));
  core.on("job.runs", () => ({ runs: [{ run: "run_1", status: "ok", started: 1, ended: 2, read: true, headline: "Run 1 is done" }] }));
  core.on("job.create", () => ({ job: "daily" }));
}
const drawer = (name: string | RegExp) => async (it: OnScreen) => (await it.hand.press(/^Session 1/), await it.hand.press(name));
const EVERY: { readonly [name: string]: (it: OnScreen) => Promise<unknown> } = {
  now: async () => {}, spaces: ({ hand }) => hand.press("Spaces"),
  "add project": async ({ hand, core }) => (core.show({ workspaces: { ...desk().workspaces!, docks: [{ dock: "dock_1", name: "Bundle", created: 1, resources: [{ live: true, resource: { alias: "api", method: "worktree", source: ROOT_WT } }] }] } }), await hand.pass(), await hand.press("Spaces")),
  "missing project": async ({ hand, core }) => (core.show({ projects: { ...desk().projects, prj_1: { ...desk().projects!.prj_1!, missing: true } } }), await hand.pass(), await hand.press("Spaces")),
  chats: async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^Chats/)),
  "a project": async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^app/)),
  "rename project": async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^app/), await hand.press("Rename project")),
  worktrees: async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^app/), await hand.press("Worktrees")),
  "remove worktree": async ({ hand, core }) => (core.asksFirst("worktree.remove", "Remove worktree?"), await hand.press("Spaces"), await hand.press(/^app/), await hand.press("Worktrees"), await hand.press("Remove worktree…")),
  "session info": async ({ hand }) => (await hand.press("Spaces"), await hand.press(/^app/), await hand.press("Session info for An earlier one")),
  "a session": ({ hand }) => hand.press(/^Session 1/),
  "an agent that has ended": async ({ hand, core }) => (core.show(crashed()), await hand.press(/^Session 1/)),
  "a program that has ended": async ({ hand, core }) => (core.show(at("ses_1", "tab_11")), await hand.pass()),
  "a page of a browser": async ({ hand, core }) => (core.show(at("ses_1", "tab_14")), await hand.pass()),
  "session's drawer": drawer("Session actions"),
  tabs: async (it) => it.isPhone && (await drawer(/^Tabs/)(it)),
  sessions: async (it) => it.isPhone && (await drawer("Switch session")(it)),
  notices: async ({ hand, core }) => (core.show(bell({ notice: "ntc_1", kind: "finished", title: "Session 4 is done", at: 1, read: false, session: "ses_4", tab: "tab_40" })), await hand.pass(), await hand.press(/^Notifications/)),
  "an approval": async ({ hand, core }) => (core.show({ ...confirmations(wants(1, "Sure?")), attention: { rows: [needs(1, { mark: "waiting", ask: "ask_1001" })], proposals: 0, mail: 0 } }), await hand.pass()),
  "a link": async ({ hand, ui }) => (await hand.press(/^Session 1/), ui().asks({ is: "link", url: "https://a.b" }), await hand.pass()),
  "a new session": async ({ hand, ui }) => (await hand.press(/^Session 1/), ui().opens("new"), await hand.pass()),
  "where a new session is": async ({ hand, ui }) => (await hand.press(/^Session 1/), ui().opens("new"), await hand.pass(), await hand.press("Change")),
  palette: async ({ hand }) => (await hand.press(/^Session 1/), await hand.press("Session actions"), await hand.press("Close"), keys(hand, "KeyK"), await hand.pass()),
  jobs: ({ hand }) => hand.press(/^Jobs/),
  "new job": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press("New job")),
  "job limits": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press("Limits")),
  "a job": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press(/^The nightly/)),
  "job runs": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press(/^The nightly/), await hand.press("Run history")),
  "job owner": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press(/^The nightly/), await hand.press("Change owner")),
  "trash job": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press(/^The nightly/), await hand.press("Trash job…")),
  "a job that runs": async ({ hand }) => (await hand.press(/^Jobs/), await hand.press(/^The sweep/)),
  "a job that is off": async ({ hand, core }) => (core.show({ jobs: { ...desk().jobs!, paused: true, jobs: [job("off", { enabled: false, paused: true })] } }), await hand.pass(), await hand.press(/^Jobs/), await hand.press(/^The off/)),
  "all jobs paused": async ({ hand, core }) => (core.show({ jobs: { ...desk().jobs!, paused: true } }), await hand.pass(), await hand.press(/^Jobs/)),
  atlas: ({ hand }) => hand.press(/^Atlas/),
  "atlas without a chat": async ({ hand, core }) => (core.show({ atlas: { ...desk().atlas!, session: undefined } }), await hand.pass(), await hand.press(/^Atlas/)),
  memory: async ({ hand }) => (await hand.press(/^Atlas/), await hand.press("Memory")),
  "new memory note": async ({ hand }) => (await hand.press(/^Atlas/), await hand.press("Memory"), await hand.press("New note"), await hand.types("Memory note", "Remember this")),
  "memory item": async ({ hand }) => (await hand.press(/^Atlas/), await hand.press("Memory"), await hand.press("Open A note")),
  instructions: async ({ hand }) => (await hand.press(/^Atlas/), await hand.press("Instructions")),
  skills: async ({ hand, core }) => (
    core.show({ library: { skills: [{ skill: "deploy-check", origin: "user", description: "Check deploy", version: 2, status: "active", by_agent: false, locked: false, pinned: false, uses: 1, files: { count: 1, bytes: 20, trusted: true, changed: false }, atlas_may_change: true, hash: "1".repeat(64) }], profiles: [], native: [], refreshing: false } }),
    await hand.pass(),
    await hand.press(/^Atlas/),
    await hand.press("Skills"),
    await hand.press("Create skill")
  ),
  "what was changed": async ({ hand }) => (await hand.press(/^Atlas/), await hand.press("Log")),
  settings: ({ hand }) => hand.press("Settings"),
  "agent chat": async ({ hand, core, isPhone }) => {
    core.show({ chat: { agt_1: {} }, tabs: { ...desk().tabs, tab_10: tab("tab_10", "ses_1", agentIn(1, { banner: { kind: "silent", text: "Not reporting", revision: "1" } })) } });
    await hand.press(/^Session 1/);
    if (isPhone) await hand.press(/^Tabs,/);
  },
  plugins: async ({ hand, core }) => {
    core.show({ plugins: { timer: { about: { plugin: "timer", name: "Timer", version: "1", state: "running", package: "a".repeat(64), errors: 0, capabilities: [] }, data: {}, shown: { actions: [{ id: "go", title: "Count down" }], styles: [], bars: [] } } } });
    await hand.press("Search");
    await hand.press("PluginsGo");
  },
  services: async ({ hand, core }) => {
    const row = { hash: "b".repeat(64), health: "none", restarts: 0, changed: false, stopped_by_user: false, start: "manual", restart: "never", placement: "host" } as const;
    core.show({ services: { one: { ...row, service: "one", name: "One", status: "running" }, two: { ...row, service: "two", name: "Two", status: "stopped" } } });
    await hand.press("Search");
    await hand.press("ServicesGo");
  },
  "settings harnesses": async ({ hand, core }) => (
    core.show({ status: { ...desk().status!, offers: [{ harness: "pi", offer: "files", later: false }] } }),
    await hand.pass(),
    await hand.press("Settings"),
    await hand.press("Harnesses")
  ),
  "settings account actions": async ({ hand }) => (
    await hand.press("Settings"),
    await hand.press("Harnesses"),
    await hand.press("Rename claude private-account"),
    await hand.press("Remove claude private-account")
  ),
  "an action": async ({ hand, core }) => (core.show({ tabs: { ...desk().tabs, tab_10: tab("tab_10", "ses_1", agentIn(1, { panels: [{ panel: "p", title: "P", rev: 7, rows: [{ id: "r", text: "R", actions: [{ id: "a", label: "Act" }] }] }] })) } }), await hand.press(/^Session 1/)),
  files: openFiles,
  "files new file": async (it) => (await openFiles(it), await it.hand.press("New file")),
  "files new folder": async (it) => (await openFiles(it), await it.hand.press("New folder")),
  "files selected": async (it) => (await openFiles(it), await it.hand.press("Select a.ts"), await it.hand.press("Trash"), await it.hand.press("Select a.ts"), await it.hand.press("Rename")),
  "files find": async (it) => (await openFiles(it), await it.hand.press("Find file")),
  "files search": async (it) => (await openFiles(it), await it.hand.press("Find in files")),
  changes: async ({ hand, core }) => (core.show({ ...at("ses_1", "tab_13"), ...fcTree() }), await hand.pass()),
  "changes diff": async ({ hand, core }) => (core.show({ ...at("ses_1", "tab_13"), ...fcTree() }), await hand.pass(), await hand.press(/^u\.ts/), await hand.press("Comment on new line 2")),
  "changes review": async ({ hand, core }) => (core.show({ ...at("ses_1", "tab_13"), ...fcTree() }), await hand.pass(), await hand.press("Review Queue"), await hand.press("Edit")),
};
/** Every command that a browser may send: where it is sent from the page, or what has it. */
const HERE: { readonly [where: string]: readonly CommandName[] } = {
  "the page itself": ["session.show_none", "session.focus", "tab.focus"], approvals: ["confirm.accept", "confirm.cancel"], answers: ["action_item.answer", "agent.send", "ask.answer", "panel.action"],
  sessions: ["agent.restart", "agent.resume", "session.close", "session.hide", "session.mark_unread", "session.pin", "shell.open", "tab.close"],
  spaces: ["conversation.search", "machine.connect", "project.add", "project.forget_missing", "project.rename", "project.select", "session.mark_all_read", "session.open"],
  worktrees: ["worktree.list", "worktree.remove", "worktree.session"],
  "session info": ["atlas.draft", "conversation.info", "conversation.rename"],
  notices: ["notice.clear", "notice.mark_read"],
  palette: ["session.next_needing_you"], "a new session": ["agent.start"],
  settings: ["agent.account.remove", "agent.account.rename", "agent.reload", "agent.reload_later", "project.rescan", "setting.set", "setup.refresh_shell_env", "usage.refresh"],
  Atlas: ["atlas.start", "ledger.list", "ledger.undo", "library.instructions", "memory.note", "memory.open", "memory.rebuild", "memory.search", "skill.list", "skill.write"],
  agent: ["agent.status", "agent.stop", "agent.dismiss_banner"], plugins: ["plugin.list", "plugin.action", "plugin.disable", "plugin.pause_all"], services: ["service.list", "service.start", "service.stop", "service.restart"],
  jobs: ["job.create", "job.follow_up", "job.mark_read", "job.open", "job.pause", "job.report", "job.resume", "job.run", "job.runs", "job.set_enabled", "job.set_limits", "job.set_owner", "job.stop", "job.trash"],
  files: ["file.find", "file.search", "file.create", "file.create_folder", "file.move", "file.copy", "file.trash", "file.restore", "file.open", "file_tree.expand", "file_tree.collapse_all", "file_tree.reveal", "file_tree.set_root", "file_tree.filter", "file_tree.hide_ignored", "file_tree.page", "doc.open", "doc.recover"],
  changes: ["changes.open", "changes.list", "changes.select", "changes.stage", "changes.unstage", "changes.commit", "comment.list", "comment.add", "comment.edit", "comment.delete", "comment.resolve", "comment.clear", "comment.send"],
};
const SENDS = Object.values(HERE).flat();
const NOT_HERE: { readonly [what: string]: string } = {
  "the documents": "doc.close doc.compare doc.edit doc.image doc.keep doc.redo doc.reload doc.save doc.undo changes.diff_file",
  "the link": "request.outcome",
  "the views say it": "state.get help wait notice.list agent.list agent.held agent.capabilities agent.rule.list doc.state file.list dock.list job.list browser.tabs app.list proposal.list proposal.rejected grant.list",
  "the page does it itself": "terminal.copy_selection terminal.open_link terminal.send_text view.focus view.layout view.panel view.panel_collapse view.sidebar view.fold view.expand_row view.sort view.filter view.left_tab view.page_detail doc.goto doc.wrap doc.scroll doc.open_markdown doc.view_source doc.follow_link file.copy_path comment.keep",
  "only the machine shows it": "tab.keep tab.move pane.split pane.close pane.focus pane.resize pane.equalize pane.zoom atlas.show atlas.pick_model atlas.set_model atlas.set_name atlas.overview quit update.check update.skip update.later update.download browser.open browser.navigate browser.back browser.forward browser.reload browser.stop browser.read browser.screenshot browser.wait browser.console browser.network browser.click browser.hover browser.type browser.press browser.scroll browser.select browser.upload browser.zoom browser.find browser.find_close browser.edit browser.devtools browser.stop_agent app.open app.restart app.input app.events app.call app.screenshot app.inspect grant.create grant.pause grant.resume grant.revoke grant.narrow grant.undo_group changes.discard",
  "agents and scripts": "memory.sql ledger.check skill.lint skill.record_use agent.profile.list library.instruction_plan library.tools library.template_apply library.template_sync library.adoptions file.show",
  "nobody yet": "request.cancel agent.interrupt",
  "package authors and the window's own plugin panes": "plugin.check plugin.propose plugin.revert plugin.open",
};

test("each command that a browser may send is sent by a screen, or something else has it", () => {
  assert.deepEqual([...SENDS, ...Object.values(NOT_HERE).flatMap((it) => it.split(" "))].sort(), [...BROWSERS_COMMANDS].sort());
});

test("every control on every screen has a name and is at least 44 x 44 px, and smaller only for a fine pointer on a wide page", async () => {
  let seen = 0;
  for (const isPhone of [true, false]) {
    for (const [name, goes] of Object.entries(EVERY)) {
      await onScreen({ isPhone }, async (it) => {
        fcHandlers(it.core);
        wireLX(it);
        await goes(it);
        for (const control of it.hand.root.findAll((it) => ["button", "input", "textarea", "a"].includes(it.localName))) {
          const all = control.className.split(/\s+/), what = `${name}, ${isPhone ? "phone" : "wide"}: <${control.localName}> ${it.hand.nameOf(control)}`;
          assert.ok((all.includes("min-h-11") || all.includes("min-h-14")) && all.includes("min-w-11"), `${what} is too small`);
          for (const size of all.flatMap((it) => /^(?:h-|w-|size-|min-h-|min-w-)(\d+)$/.exec(it)?.[1] ?? [])) assert.ok(Number(size) >= 11, `${what} has ${size}`);
          assert.ok(it.hand.nameOf(control), `${what} has no name`);
          seen++;
        }
      });
    }
  }
  assert.ok(seen > 200, `${seen}`);
});

/** One of the screens, with something in each field. */
const visits = (name: string, isPhone: boolean, views: Views, run: (it: OnScreen) => Promise<void>) =>
  onScreen({ isPhone, views }, async (it) => {
    it.core.on("agent.status", () => ({ agent: desk().agents!.agt_1! }));
    it.core.on("plugin.list", () => ({ plugins: [], enabled: true, paused: false }));
    it.core.on("plugin.disable", () => ({ warnings: [] }));
    it.core.on("service.list", () => ({ services: [] }));
    for (const cmd of ["service.start", "service.stop", "service.restart"] as const) it.core.on(cmd, ({ service }) => ({ service, status: "starting" }));
    fcHandlers(it.core);
    wireLX(it);
    await EVERY[name](it);
    for (const field of it.hand.root.findAll((it) => it.localName === "input" && it.getAttribute("role") !== "combobox")) field.typeIn(field.getAttribute("type") === "number" ? "5" : "words");
    await it.hand.pass();
    await run(it);
  });
/** (The stand-in core counts what it did in the bell, also what a screen reads.) */
const formOf = (el: FakeElement): string => {
  for (let cur = el.parentElement as FakeElement | null; cur; cur = cur.parentElement as FakeElement | null) {
    if (cur.localName === "form") {
      const label = cur.findAll((n) => n.localName === "input" || n.localName === "textarea")[0]?.getAttribute("aria-label");
      return label ? `[${label}] ` : "";
    }
  }
  return "";
};
const idOf = (hand: Hand, it: FakeElement) =>
  `${formOf(it)}${hand.nameOf(it).replace(/\d+ not read/, "not read")} ${it.className}`;
/** Presses the one with this id, and says what the core then heard. */
async function presses({ hand, core }: OnScreen, id: string, what: string): Promise<CommandName[]> {
  const before = core.heard.length;
  const button = hand.buttons().find((it) => idOf(hand, it) === id);
  assert.ok(button, `${what} isn't there`);
  button.click();
  await hand.pass();
  assert.doesNotMatch(hand.text, /This browser may not do that/, what);
  const sent = core.heard.slice(before).flatMap((it) => (it.type === "command" ? [it.command.type] : []));
  if (sent.includes("worktree.remove")) {
    const cancel = hand.dialog("Confirm")?.find((it) => it.localName === "button" && hand.nameOf(it) === "Cancel");
    if (cancel) (cancel.click(), await hand.pass());
  }
  return sent;
}
const without = (command: CommandName): Views => ({ actions: { can: SENDS.filter((it) => it !== command) } });
/** What the user reads, whether or not they can press it. */
const READS = /Session \d|Title tab_\d+|An earlier one|Say more|Which one\?|Run rm -rf build\?|Sure\?|app|far/g;

test("no dead end: each button does something that a browser may do, and without the right to one command nothing leads to it and all can still be read", async () => {
  const does = new Map<string, CommandName[]>(), screens = [true, false].flatMap((isPhone) => Object.keys(EVERY).map((name) => ({ name, isPhone, says: `${name}, ${isPhone ? "phone" : "wide"}` })));
  for (const { name, isPhone, says } of screens) {
    // (each on a page of its own, as a tap may go elsewhere, and once: it is the same button on the next screen)
    for (let isMore = true; isMore; ) {
      await visits(name, isPhone, {}, async (it) => {
        const id = it.hand.buttons().map((button) => idOf(it.hand, button)).find((id) => !does.has(id));
        if ((isMore = id !== undefined)) does.set(id!, await presses(it, id!, `${says}: ${id}`));
      });
    }
  }
  // (fields send with Enter: screens.test.ts. Whoever begins says where they are)
  const sent = new Set<CommandName>(["session.show_none", ...[...does.values()].flat()]);
  assert.deepEqual([...sent].filter((it) => inBrowser(it) === "refuse"), []);
  assert.deepEqual([...sent].sort(), [...SENDS].sort());

  const left = new Map<string, { command: CommandName; name: string; isPhone: boolean; id: string }>();
  for (const { name, isPhone, says } of screens) {
    await visits(name, isPhone, {}, async ({ hand, core }) => {
      // (what the palette lists is only there to be done)
      const reads = new Set(name === "palette" ? [] : hand.text.match(READS));
      for (const command of SENDS) {
        core.show(without(command));
        await hand.pass();
        for (const it of reads) assert.ok(hand.text.includes(it), `${says} without ${command}: ${it} can't be read`);
        for (const id of hand.buttons().map((it) => idOf(hand, it))) if (does.get(id)?.includes(command) ?? true) left.set(`${command} ${id}`, { command, name, isPhone, id });
      }
    });
  }
  // what is still there does without it, and so does a page that begins
  for (const { command, name, isPhone, id } of left.values()) {
    await visits(name, isPhone, {}, async (it) => {
      it.core.show(without(command));
      await it.hand.pass();
      assert.ok(!(await presses(it, id, `${name} without ${command}: ${id}`)).includes(command), `${name}: ${id} sends ${command}`);
    });
  }
  await visits("now", true, without("session.show_none"), async ({ hand, core }) => {
    assert.match(hand.text, /Needs you/);
    assert.doesNotMatch(hand.text, /This browser may not do that/);
    assert.deepEqual(core.heard.filter((it) => it.type === "command"), []);
  });
});

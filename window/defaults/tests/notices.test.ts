// The notices over the work. (What draws them, and what they send to: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { last } from "./load";
import {
  agent, begin, box, button, can, comment, copied, core, cx, document_, does, end, front, has, inUi, isOff, LATER, OFF, ON, page, press, ran, refuse, says, SEEN, sent, session, SESSION, setUi, settle, show, showAgent, showPanes, showSession, showTab, split, start, start_, starts,
  status, tab, toasted, took, work,
} from "./work";
beforeEach(begin);
afterEach(end);

const label = (id: string) => last(button(id), "label");
const EXITED = (outcome: object) => ({ activity: { state: "exited", outcome } });

describe("the notices", () => {
  test("there are none while the core has nothing to say", () => {
    expect(work.notices.render(work.session.value, work.focusedTab())).toBeNull();
  });

  test("why the tab in front ended is said, with the ways to start it again", async () => {
    const why = "Codex failed: exit code 1.", resume = { type: "agent.resume", what: { kind: "agent", agent: "agt_70" } };
    await showAgent(EXITED({ result: "failed", code: "program_failed", message: "exit code 1" }));
    expect(says(why)).toBe(true);
    await press("exit-restart");
    await press("exit-restart-model");
    expect(took()).toEqual([resume, { ...resume, pick_model: true }]);
    for (const [outcome, words] of [[{ result: "done", warnings: [] }, "Codex ended."], [{ result: "stopped" }, "Codex was stopped."], [{ result: "failed", code: "not_installed", message: "it is not there" }, "Codex failed: it is not there."]] as const) {
      await showAgent(EXITED(outcome));
      expect([words, says(words), has("exit-restart-model")]).toEqual([words, true, false]); // no other model helps those
    }
    await show({ panes: { ses_7: { main: { ...split().main, focused: "pane_2" } } } });
    expect(has("exit-restart")).toBe(false); // it is not in front
  });

  test("what other agents ask of the tab in front is approved or dropped", async () => {
    const mail = (n: number, state: string, more: object = {}) => ({ mail: `mail_${n}`, from: { agent: "agt_80", harness: "pi", title: "Reviewer" }, bytes: 2048, state, expects_reply: false, ...more });
    await showTab(70, { shows: { waiting_mail: [mail(2, "queued", { from: { agent: "agt_81", harness: "codex", title: "" }, bytes: 12 }), mail(1, "awaiting_approval", { expects_reply: true }), mail(3, "read")] } });
    expect(["Reviewer asks Fix the release · pi · 2.0 KB · expects a reply · Awaiting approval", "Codex writes to Fix the release · Codex · 12 B · Queued"].map(says)).toEqual([true, true]);
    expect([has("peer-approve-mail_2"), has("peer-drop-mail_3")]).toEqual([false, false]);
    await press("peer-approve-mail_1");
    await press("peer-drop-mail_2");
    expect(took()).toEqual([{ type: "agent.mail_approve", mail: "mail_1" }, { type: "agent.mail_drop", mail: "mail_2" }]);
    await showAgent({ muted: true });
    expect([isOff("peer-approve-mail_1"), isOff("peer-drop-mail_1")]).toEqual([true, false]);
  });

  test("files whose unsaved text was kept are said until they are put off, and again when there are more", async () => {
    const kept = (count: number) => show({ recoverable: Object.fromEntries(Array.from({ length: count }, (_, i) => [`rec_${i + 1}`, { path: `/a/${i}`, rev: 2, at: 1, bytes: 3, diverged: false, missing: false, drawn: false }])) });
    await kept(2);
    expect(says("Deckhand kept unsaved text of 2 files when it stopped.")).toBe(true);
    await press("recovered-show");
    expect(ran).toEqual(["recovered_files"]);
    await press("recovered-later");
    expect(has("recovered-show")).toBe(false);
    await kept(3);
    expect(has("recovered-show")).toBe(true);
    await kept(0);
    expect(has("recovered-show")).toBe(false);
  });

  describe("what changed for a harness", () => {
    const offer = (kind: string, more: object = {}) => ({ harness: "codex", offer: kind, later: false, ...more });
    const need = (kind: string, more: object = {}) => ({ restart: false, state: "open", offer: kind, ...more });
    /** The session's own agent and another of Codex, in another session. */
    const both = (offers: object[], first: object[], second: object[] = []) =>
      show({ status: status({ offers }), tabs: { ...SEEN.tabs, tab_70: { ...SEEN.tabs.tab_70, shows: { kind: "agent", agent: "agt_70", needs: first } }, tab_90: tab(90, { kind: "agent", agent: "agt_90", needs: second }, "x", { session: "ses_8" }) }, agents: { ...SEEN.agents, agt_90: agent(90, "codex") } });

    test("each reload and update has its own commands, on a session and without one", async () => {
      const kinds: [string, object, string][] = [
        ["files", { files: { count: 2 } }, "2 files that Codex reads changed."], ["version", { version: "1.4" }, "Codex 1.4 is installed, and older ones run."], ["integration", {}, "Deckhand's own part for Codex changed."],
        ["extensions", {}, "The extensions of Codex changed."], ["tools", {}, "The tools of Codex changed."],
      ];
      for (const desk of [SEEN.desk, { atlas_open: false, left_tab: "sessions" }]) {
        await show({ desk });
        for (const [kind, more, words] of kinds) {
          await both([offer(kind, more)], [need(kind)], [need(kind, { restart: true })]);
          const key = `codex-${kind}`, which = { kind: "changed", harness: "codex", offer: kind };
          expect([kind, says(words), label(`${key}-reload`), label(`${key}-restart`)]).toEqual([kind, true, "Reload 1", "Restart 2"]);
          for (const what of ["reload", "restart", "later"]) await press(`${key}-${what}`);
          expect(took()).toEqual([{ type: "agent.reload", which }, { type: "agent.restart", which }, { type: "agent.reload_later", harness: "codex", offer: kind }]);
          // put off, or needed by nobody, it is not there
          await both([offer(kind, { ...more, later: true })], [need(kind)], [need(kind)]);
          expect([kind, has(`${key}-later`), has("tab-reload")]).toEqual([kind, false, false]);
          await both([offer(kind, more)], []);
          expect([kind, has(`${key}-later`)]).toEqual([kind, false]);
        }
      }
    });

    test("the files that changed are listed, with what each agent does", async () => {
      await both([offer("files", { files: { count: 2, names: ["~/a.md", "~/b.md"] } })], [need("files", { state: "queued" })], [need("files", { restart: true, state: "by_hand" })]);
      const details = ["~/a.md", "~/b.md", "Fix the release: reloads once it is idle", "Docs: restarts only by hand: Deckhand can't"];
      expect([details.filter(says), has("codex-files-reload"), has("codex-files-restart")]).toEqual([[], false, false]);
      await press("codex-files-details");
      expect(details.filter(says)).toEqual(details);
      await press("codex-files-details");
      expect(details.filter(says)).toEqual([]);
    });

    test("the tab in front is reloaded alone, by its own agent's command", async () => {
      const which = { kind: "one", agent: "agt_70" };
      for (const [restart, type, words] of [[false, "agent.reload", "Reload this tab"], [true, "agent.restart", "Restart this tab"]] as const) {
        await both([offer("files")], [need("files", { restart })], [need("files")]);
        expect(label("tab-reload")).toBe(words);
        await press("tab-reload");
        expect(took()).toEqual([{ type, which }]);
      }
      // the bar over it says the same where that is about this one alone
      await both([offer("files")], [need("files")]);
      expect([has("codex-files-reload"), has("tab-reload")]).toEqual([true, false]);
      // one that is under way is said, and can't be asked for again
      await both([], [{ restart: true, state: "queued" }]);
      expect([says("Codex restarts once it is idle."), has("tab-reload")]).toEqual([true, false]);
    });
  });

  test("a warning is dismissed in the core, which says it no more", async () => {
    const banner = (kind: string, more: object = {}) => showTab(70, { shows: { banner: { kind, text: "Something is wrong.", ...more } } });
    const actions = () => ["start", "copy", "settings", "dismiss"].filter((one) => has(`warning-${one}`));
    await show({ start: { everywhere: starts("codex").map((one) => ({ ...one, ...(one.harness === "codex" && { install: { item: "cli", target: "copy", command: "npm i -g codex", update: true, runs_here: true } }) })), projects: [] } });
    await banner("too_old", { revision: "1" });
    expect([says("Something is wrong."), actions()]).toEqual([true, ["copy", "dismiss"]]);
    await press("warning-copy");
    expect([copied, toasted]).toEqual([["npm i -g codex"], [["Copied: paste it in a shell tab", "success"]]]);
    await banner("silent", { revision: "2" });
    expect(actions()).toEqual(["settings", "dismiss"]);
    await press("warning-settings");
    await press("warning-dismiss");
    await banner("not_started");
    expect(actions()).toEqual(["start"]);
    await press("warning-start");
    expect(took()).toEqual([{ type: "view.focus", widget: "settings:codex_status" }, { type: "agent.dismiss_banner", agent: "agt_70", kind: "silent", revision: "2" }, { type: "agent.resume", what: { kind: "agent", agent: "agt_70" } }]);
    await banner("quota", { revision: "3", until: new Date().setHours(17, 5, 0, 0) });
    expect([says("Something is wrong. It goes on at 17:05."), actions()]).toEqual([true, ["dismiss"]]);
  });

  test("messages that wait are sent or dropped, of the list that was seen", async () => {
    const held = (count: number, more: object = {}) => showTab(70, { shows: { held: Array.from({ length: count }, (_, i) => ({ text: `text ${i}`, at: 1, from: { kind: "script" }, maybe_there: false })), held_revision: 4, ...more } });
    await held(2, { held_why: "user_typing" });
    expect(says("Waiting: 2 from a script · you are typing a message · “text 0”")).toBe(true);
    expect(label("held-drop")).toBe("Drop all 2");
    await press("held-send");
    await press("held-drop");
    expect(took()).toEqual(["send_first", "drop_all"].map((action) => ({ type: "agent.held", agent: "agt_70", action, revision: 4 })));
    // what the core would not pass over isn't offered
    await held(1, { held_why: "working" });
    expect([isOff("held-send"), label("held-drop"), isOff("held-drop")]).toEqual([true, "Drop", false]);
  });

  describe("comments", () => {
    const ROWS = [
      comment(5, "Review layout", { source: "window" }), comment(6, "Rename it", { tab: "tab_70", path: "a.ts", line: 3 }), comment(8, "hidden", { tab: "tab_70", shortened: true }),
    ];
    let rows: any[];
    const [list, edit, text] = [() => sent.filter(({ type }) => type === "comment.list").length, (n: number, words: string) => ({ type: "comment.edit", comment: `com_${n}`, text: words }), () => work.notices.comments.text];
    const ask = async (more: object) => (setUi({ comment_ask: { tab: "tab_70", comment: "com_6", n: 1, ...more } }), await settle());
    /** They are there, and so many are counted. */
    const have = async (all: any[], count = all.length) => ((rows = all), await showSession({ unsent_comments: count }));
    beforeEach(async () => {
      core.on("comment.list", ({ session }) => ({ comments: session === "ses_7" ? rows : [] }) as any);
      await have(ROWS);
    });

    test("a click on a page's marker goes to its tab and opens that comment", async () => {
      await ask({});
      expect([took(), has("comment-save"), text().value(), inUi()]).toEqual([[{ type: "tab.focus", tab: "tab_70" }], true, "Rename it", {}]);
      // the same again leaves what is typed; anything else of `ui` asks for nothing
      text().set_value("Rename it to site");
      setUi({ ide_open: true });
      await settle();
      expect(took()).toEqual([]);
      await ask({ n: 2 });
      expect([took().length, text().value()]).toEqual([1, "Rename it to site"]);
      // one whose words are not all here is not opened, nor is one whose tab is gone
      await press("comment-cancel");
      await ask({ comment: "com_8", n: 3 });
      expect(has("comment-save")).toBe(false);
      core.on("tab.focus", () => refuse("not_found", "It is gone."));
      await ask({ n: 4 });
      expect([has("comment-save"), toasted]).toEqual([false, [["It is gone.", "danger"]]]);
    });

    test("one that was clicked before the panel was there is opened", async () => {
      await start({ sessions: { ...SEEN.sessions, ses_7: { ...SEEN.sessions.ses_7, unsent_comments: 3 } } }, { comment_ask: { tab: "tab_70", comment: "com_6", n: 1 } }, () => {
        core.on("comment.list", () => ({ comments: ROWS }));
      });
      expect([took(), has("comment-save"), text().value(), inUi()]).toEqual([[{ type: "tab.focus", tab: "tab_70" }], true, "Rename it", {}]);
    });

    test("follow-up reads respect comment.list, active session, stale clicks, and unread tabs", async () => {
      // Unread tabs with a session-level comment (no tab) plus a tab comment must not crash render
      await start({ tabs: undefined, sessions: { ...SEEN.sessions, ses_7: { ...SEEN.sessions.ses_7, unsent_comments: 2 } } }, {}, () => {
        core.on("comment.list", () => ({ comments: [ROWS[0], ROWS[1]] }));
      });
      expect([says("2 comments not sent yet"), has("comments-send-tab")]).toEqual([true, false]);

      // Late delete and late save from session A must not re-read and blank session B's comments
      await start({ sessions: { ...SEEN.sessions, ses_7: { ...SEEN.sessions.ses_7, unsent_comments: 2 }, ses_8: session(8, "Other", ["tab_90"], { unsent_comments: 1 }) } }, {}, () => {
        core.on("comment.list", ({ session: s }) => ({ comments: s === "ses_7" ? ROWS : [comment(9, "B note", { session: "ses_8", source: "window" })] }));
      });
      await press("comments-show");
      core.on("comment.delete", () => LATER);
      start_("comment-delete-com_5");
      await settle();
      const [del] = core.runningAll("comment.delete");
      await show({ desk: { ...SEEN.desk, session: "ses_8", tab: "tab_90" } });
      expect(says("B note")).toBe(true);
      const afterSwitchDel = sent.length;
      core.finish(del, {});
      await settle();
      expect([says("B note"), sent.slice(afterSwitchDel).some((c) => c.type === "comment.list")]).toEqual([true, false]);

      await show({ desk: SEEN.desk });
      await press("comment-edit-com_5");
      text().set_value("Updated A");
      core.on("comment.edit", () => LATER);
      start_("comment-save");
      await settle();
      const [edit] = core.runningAll("comment.edit");
      await show({ desk: { ...SEEN.desk, session: "ses_8", tab: "tab_90" } });
      expect(says("B note")).toBe(true);
      const afterSwitchEdit = sent.length;
      core.finish(edit, {});
      await settle();
      expect([says("B note"), sent.slice(afterSwitchEdit).some((c) => c.type === "comment.list")]).toEqual([true, false]);

      // Follow-up read after delete/edit is skipped when comment.list is not allowed
      await show({ desk: SEEN.desk });
      await show({ actions: { can: SEEN.actions.can.filter((c) => c !== "comment.list") } });
      core.on("comment.delete", () => ({}));
      const before = sent.length;
      await press("comment-delete-com_5");
      expect(sent.slice(before).some((c) => c.type === "comment.list")).toBe(false);
    });

    test("of two clicks the last one counts, whichever is answered first", async () => {
      core.on("tab.focus", () => LATER);
      await ask({ comment: "com_6", n: 1 });
      await ask({ comment: "com_5", n: 2 });
      const [first, second] = core.runningAll("tab.focus");
      core.finish(second, {});
      await settle();
      const afterSecond = list();
      core.finish(first, {});
      await settle();
      expect([list(), text().value(), inUi()]).toEqual([afterSecond, "Review layout", {}]);
    });

    test("are listed when asked for, sent now, and deleted", async () => {
      expect([says("3 comments not sent yet"), has("comment-delete-com_5")]).toEqual([true, false]);
      await press("comments-send");
      await press("comments-show");
      expect(["a.ts:3 · Rename it", "Review layout"].filter(says)).toHaveLength(2);
      expect([5, 6, 8].map((id) => has(`comment-edit-com_${id}`))).toEqual([true, true, false]); // a shortened text would be saved as it is shown
      await press("comment-delete-com_8");
      expect(took()).toEqual([{ type: "comment.send", session: "ses_7", which: { all: true } }, { type: "comment.delete", comment: "com_8" }]);
      await press("comments-show");
      expect(has("comment-delete-com_5")).toBe(false);
      await have([]);
      expect(has("comments-send")).toBe(false);
    });

    test("they are read again when there are more, and never another session's", async () => {
      const before = list();
      await show({ tabs: { ...SEEN.tabs, tab_71: { ...SEEN.tabs.tab_71, title: "make" } } });
      expect(list()).toBe(before);
      await press("comments-show");
      await have([...ROWS, comment(9, "One more")]);
      expect(says("One more")).toBe(true);
      // an answer for the session before counts for nothing
      core.on("comment.list", () => LATER);
      await have([]);
      await have(ROWS, 2);
      const old = core.running("comment.list");
      core.on("comment.list", () => ({ comments: [{ ...comment(1, "Another's"), session: "ses_8" }] }) as any);
      await show({ sessions: { ...SEEN.sessions, ses_7: { ...SESSION, unsent_comments: 2 }, ses_8: session(8, "Docs", ["tab_90"], { unsent_comments: 1 }) }, desk: { ...SEEN.desk, session: "ses_8", tab: "tab_90" } });
      core.finish(old, { comments: ROWS } as any);
      await settle();
      expect([says("Another's"), says("Review layout")]).toEqual([true, false]);
    });

    test("a page's go without the others", async () => {
      await show({ panes: { ses_7: split({ focused: "pane_2" }) }, desk: { ...SEEN.desk, tab: "tab_72" } });
      expect(has("comments-send-tab")).toBe(false);
      await have([...ROWS, comment(9, "Too wide", { source: "page", tab: "tab_72" })]);
      expect([label("comments-send-tab"), label("comments-send")]).toEqual(["Send this page's", "Send now"]);
      await press("comments-send-tab");
      expect(took()).toEqual([{ type: "comment.send", session: "ses_7", which: { tab: "tab_72" } }]);
      await front(70);
      await showPanes(split());
      expect(label("comments-send-tab")).toBe("Send this tab's");
      // where all of them are its own, one button does for both; and one that is resolved isn't sent
      await have([comment(6, "Rename it", { tab: "tab_70" })]);
      expect([has("comments-send-tab"), has("comments-send")]).toEqual([false, true]);
      await have([comment(6, "Rename it", { tab: "tab_70", resolved: true }), comment(5, "x")]);
      expect(has("comments-send-tab")).toBe(false);
    });

    test("one is written again, not as nothing, and stays with the words when it is refused", async () => {
      await press("comments-show");
      await press("comment-edit-com_6");
      expect(text().value()).toBe("Rename it");
      text().set_value("  ");
      expect(isOff("comment-save")).toBe(true);
      text().set_value(" Rename both ");
      core.on("comment.edit", () => refuse("not_found", "It is gone."));
      await press("comment-save");
      expect([toasted, text().value()]).toEqual([[["It is gone.", "danger"]], " Rename both "]);
      core.on("comment.edit", () => ({}));
      await press("comment-save");
      expect([took(), has("comment-save")]).toEqual([Array(2).fill(edit(6, "Rename both")), false]);
    });

    test("Esc leaves it as it was, and Command-Enter saves", async () => {
      const key = (keystroke: string) => does(last(box("comment-field"), "on_key_down"), { keystroke });
      await press("comments-show");
      for (const [keystroke, sends] of [["escape", []], ["cmd-enter", [edit(6, "Rename both")]]] as const) {
        await press("comment-edit-com_6");
        text().set_value("Rename both");
        await key("a");
        expect(has("comment-save")).toBe(true);
        await key(keystroke);
        expect([has("comment-save"), took()]).toEqual([false, [...sends]]);
      }
      // it is no way around the button, which can't be pressed offline
      await press("comment-edit-com_6");
      text().set_value("Again");
      setUi(OFF);
      await settle();
      await key("cmd-enter");
      expect([took(), text().value(), isOff("comment-save")]).toEqual([[], "Again", true]);
      setUi(ON);
      await settle();
      await key("cmd-enter");
      expect(took()).toEqual([edit(6, "Again")]);
    });

    test("an answer to one that was left does not close the one after it, or take what was typed since", async () => {
      core.on("comment.edit", () => LATER);
      const answer = async () => (core.finish(core.running("comment.edit"), {}), await settle());
      const shows = () => [has("comment-save"), text().value()];
      const save = async () => (start_("comment-save"), await settle());
      await press("comments-show");
      await press("comment-edit-com_6");
      await save();
      await press("comment-cancel");
      await press("comment-edit-com_5");
      text().set_value("Half typed");
      await answer();
      expect(shows()).toEqual([true, "Half typed"]);
      // typed on in the same field
      await save();
      text().set_value("Half typed, and more");
      await answer();
      expect(shows()).toEqual([true, "Half typed, and more"]);
      // opened again with the very words that were sent: it is another edit all the same
      await save();
      await press("comment-cancel");
      await press("comment-edit-com_5");
      text().set_value("Half typed, and more");
      await answer();
      expect(shows()).toEqual([true, "Half typed, and more"]);
      await save();
      await answer();
      expect(has("comment-save")).toBe(false);
      expect(took().map((one) => one.text)).toEqual(["Rename it", "Half typed", "Half typed, and more", "Half typed, and more"]);
    });

    test("without leave they are counted, and nothing else", async () => {
      await start({ sessions: { ...SEEN.sessions, ses_7: { ...SESSION, unsent_comments: 2 } }, actions: { can: [] } });
      expect([says("2 comments not sent yet"), isOff("comments-show"), isOff("comments-send"), list()]).toEqual([true, true, true, 0]);
      await can();
      expect([list(), isOff("comments-send")]).toEqual([1, false]); // and are read once that may be
    });
  });
});

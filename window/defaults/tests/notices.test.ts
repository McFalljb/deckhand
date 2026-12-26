// The notices over the work. (What draws them: work.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { answers, begin, box, button, cx, end, has, items, label, last, named, ONE, pending, press, put, putPanes, putSession, putTab, ran, rig, sent, settle, setUi, SPLIT, start, store, submit, tab, TABS, toasted, took, work } from "./work";
beforeEach(begin);
afterEach(end);

test("comments that were asked about before the panel was there are asked about", async () => {
  start({ tabs: { main_tab: 70, items: TABS.map((one) => (one.id === 71 ? { ...one, comments_ask: true } : one)) } });
  expect(work.unsent.shown).toBe(true);
  await submit("FormModal", "Send this tab's comments first?");
  expect(took()).toEqual([{ type: "close_tab", tab_id: 71, comments: "send" }]);
  start();
  expect(work.unsent.shown).toBe(false);
});

describe("the notices", () => {
  const putTabs = (more: any) => put((s: any) => ({ tabs: { ...s.tabs, ...more } }));
  const says = (text: string) => named("Text", text).length > 0;
  /** An answer that is given when the test wants to. */
  const hold = (type: string) => {
    let answer!: (result: any) => void;
    answers[type] = new Promise((done) => (answer = done));
    return async (result: any = { ok: true }) => (answer(result), settle());
  };

  test("there are none while the core has nothing to say", () => {
    expect(work.notices.render(work.session.value, work.focusedTab())).toBeNull();
  });

  test("why the tab in front ended is said, with the ways to start it again", async () => {
    putTab(70, { exit_message: "Codex ended: exit code 1", status: "exited" });
    expect([says("Codex ended: exit code 1"), has("exit-restart-model")]).toEqual([true, false]);
    await press("exit-restart");
    putTab(70, { kind: "pi", pick_model: true });
    await press("exit-restart-model");
    expect(took()).toEqual([{ type: "claude_restart", tab_id: 70 }, { type: "pi_restart", tab_id: 70, pick_model: true }]);
    putPanes({ ...ONE, active: 71, panes: [{ id: 1, active: 71 }] });
    expect(says("Codex ended: exit code 1")).toBe(false);
  });

  test("what other agents ask of the tab in front is approved or dropped", async () => {
    const ask = { mail_id: "m1", ask_id: "a", from_tab: 80, from_harness: "pi", from_title: "Reviewer", awaiting: true, bytes: 2048 };
    putTab(70, { peer_notices: [ask, { mail_id: "m2", from_tab: 81, from_harness: "codex", from_title: "Codex", awaiting: false, bytes: 12 }] });
    expect(["Peer ask from Reviewer (pi, tab 80) · 2.0 KB · Awaiting approval", "Peer message from Codex (tab 81) · 12 B · Queued"].map(says)).toEqual([true, true]);
    expect(has("peer-approve-m2")).toBe(false);
    await press("peer-approve-m1");
    await press("peer-drop-m2");
    expect(took()).toEqual([{ type: "peer_approve", mail_id: "m1" }, { type: "peer_drop", mail_id: "m2" }]);
    putTab(70, { peer_muted: true });
    expect(last(button("peer-approve-m1"), "disabled")).toBe(true);
  });

  test("files whose unsaved text was kept are said until they are put off, and again when there are more", async () => {
    const kept = (recoverable: number) => put({ docs: { recoverable } });
    kept(2);
    expect(says("Deckhand kept unsaved text of 2 files when it stopped.")).toBe(true);
    await press("recovered-show");
    expect(ran).toEqual(["recovered_files"]);
    await press("recovered-later");
    expect(has("recovered-show")).toBe(false);
    kept(3);
    expect(has("recovered-show")).toBe(true);
    kept(0);
    expect(has("recovered-show")).toBe(false);
  });

  test("a browser that has the desk is said, and it is taken back", async () => {
    put({ notifications: { web: { listening: true, viewer: "Safari" } } });
    expect(says("Viewed in Safari")).toBe(true);
    await press("viewer-take-back");
    expect(took()).toEqual([{ type: "focus_session", session: 7 }]);
  });

  test("each reload and update has its own commands, on a session and without one", async () => {
    const bars: [string, any, any][] = [
      ["pi_update", { type: "pi_restart_updated" }, { type: "pi_reload_later", restart: true }],
      ["pi_reload", { type: "pi_reload_all", only_changed: true }, { type: "pi_reload_later" }],
      ["claude_reload", { type: "claude_restart_changed" }, { type: "claude_reload_later" }],
      ["claude_update", { type: "claude_restart_changed", update: true }, { type: "claude_reload_later", update: true }],
    ];
    for (const desk of [{ current_session: 7 }, {}]) {
      put({ desk });
      for (const [key, now, later] of bars) {
        putTabs({ [key]: { message: `${key} says`, can: true, details: ["one tab"] } });
        expect([key, says(`${key} says`), says("one tab")]).toEqual([key, true, false]);
        await press(`${key}-details`);
        expect([key, says("one tab")]).toEqual([key, true]);
        await press(`${key}-now`);
        await press(`${key}-later`);
        expect(took()).toEqual([now, later]);
        putTabs({ [key]: { message: "busy", can: false } });
        expect([key, has(`${key}-now`), has(`${key}-later`)]).toEqual([key, false, true]);
        putTabs({ [key]: undefined });
        expect([key, has(`${key}-later`)]).toEqual([key, false]);
      }
    }
  });

  test("the files that changed for Claude Code are listed", async () => {
    putTabs({ claude_reload: { message: "2 files changed", can: true, files: ["~/a.md", "~/b.md"] } });
    await press("claude_reload-details");
    expect(["~/a.md", "~/b.md"].filter(says)).toEqual(["~/a.md", "~/b.md"]);
  });

  test("the tab in front is reloaded alone, by its own agent's command", async () => {
    putTab(70, { reload: "changed" });
    await press("tab-reload");
    putTab(70, { kind: "pi", harness: "pi" });
    await press("tab-reload");
    expect(took()).toEqual([{ type: "claude_restart_changed", harness: "codex" }, { type: "pi_reload", tab_id: 70 }]);
    for (const other of [{ reload: "update" }, { reload: "" }, { reload: "changed", kind: "claude", harness: "claude" }]) {
      putTab(70, other);
      expect(has("tab-reload")).toBe(false);
    }
  });

  test("a warning is dismissed in the core, which says it no more", async () => {
    putTab(70, { harness_warnings: ["Hooks missing"], update_command: "claude update", hooks_silent: true });
    let copied = "";
    last(button("warning-copy"), "on_click")({}, { ...cx, write_to_clipboard: (text: string) => void (copied = text) });
    expect([copied, toasted.length]).toEqual(["claude update", 1]);
    await press("warning-settings");
    expect(took()).toEqual([{ type: "set_focus", widget: "settings:claude_status" }]);
    await press("warning-dismiss");
    expect(took()).toEqual([{ type: "claude_status_dismiss", tab_id: 70 }]);
    putTab(70, { harness_warnings: ["Too old"], kind: "pi" }); // pi's goes when it is put right
    expect([says("Too old"), has("warning-dismiss")]).toEqual([true, false]);
  });

  test("messages that wait are sent or dropped", async () => {
    putTab(70, { held_texts: { count: 2, who: "Atlas" } });
    expect(says("2 messages from Atlas waiting")).toBe(true);
    await press("held-send");
    await press("held-drop");
    expect(took()).toEqual([{ type: "claude_held", tab_id: 70, op: "send" }, { type: "claude_held", tab_id: 70, op: "drop" }]);
  });

  describe("comments", () => {
    beforeEach(() => {
      putTabs({ pending_comments: 2, session_comments: [{ id: 5, text: "Review layout", resolved: false }] });
      putTab(70, { comment_list: [{ id: 6, text: "Rename it", file: "a.ts", line: 3, resolved: false }, { id: 8, text: "hidden", resolved: false, redacted: true }] });
    });

    test("a click on a page's marker goes to its tab and opens that comment", async () => {
      setUi({ comment_ask: { tab_id: 70, comment_id: 6, n: 1 } });
      await settle();
      expect(took()).toEqual([{ type: "focus_tab", tab_id: 70 }]);
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "Rename it"]);
      // the same again leaves what is typed; anything else of `ui` asks for nothing
      work.notices.text.set_value("Rename it to site");
      expect(store.getState().ui.comment_ask).toBeFalsy(); // that it goes is what draws the list with the field
      setUi({ ide_open: true });
      await settle();
      expect(took()).toEqual([]);
      setUi({ comment_ask: { tab_id: 70, comment_id: 6, n: 2 } });
      await settle();
      expect([took().length, work.notices.text.value()]).toEqual([1, "Rename it to site"]);
      // one whose words are not all here is not opened
      await press("comment-cancel");
      setUi({ comment_ask: { tab_id: 70, comment_id: 8, n: 3 } });
      await settle();
      expect(has("comment-save")).toBe(false);
    });

    test("are listed when asked for, sent now, and deleted", async () => {
      expect([says("2 comments not sent yet"), has("comment-delete-5")]).toEqual([true, false]);
      await press("comments-send");
      await press("comments-show");
      expect(["a.ts:3 · Rename it", "Review layout"].filter(says)).toHaveLength(2);
      expect([5, 6, 8].map((id) => has(`comment-edit-${id}`))).toEqual([true, true, false]); // a shortened text would be saved as it is shown
      await press("comment-delete-8");
      expect(took()).toEqual([{ type: "comments_send_now", session: 7 }, { type: "comment_delete", comment_id: 8 }]);
      await press("comments-show");
      expect(has("comment-delete-5")).toBe(false);
    });

    const pageInFront = (id = 72) => putPanes({ ...SPLIT, panes: SPLIT.panes.map((pane) => (pane.id === 2 ? { ...pane, active: id } : pane)), focused: 2, active: id });
    const words = (id: string) => last(button(id), "label");

    test("a page's go to pi without the others", async () => {
      putSession({ agent: "pi" });
      pageInFront();
      putTab(72, { comments: 1, comment_list: [{ id: 9, text: "Too wide", resolved: false }] });
      expect([words("comments-send-tab"), words("comments-send")]).toEqual(["Send this page's", "Send now"]);
      await press("comments-send-tab");
      expect(took()).toEqual([{ type: "comments_send_now", session: 7, tab_id: 72 }]);
    });

    test("without pi a page's take all of the session's along, and the button says so", async () => {
      put((s: any) => ({ tabs: { ...s.tabs, session_comments: [], items: [...s.tabs.items.map((one: any) => ({ ...one, comments: 0, comment_list: [] })), tab(74, "browser", "docs", { pane: 2 })] } }));
      const on = (id: number, resolved = false) => ({ comments: 1, comment_list: [{ id, text: "Too wide", resolved }] });
      putTab(72, on(9));
      putTab(74, on(10));
      for (const id of [72, 74]) {
        pageInFront(id);
        expect([id, words("comments-send-tab"), has("comments-send")]).toEqual([id, "Send all 2 pending", false]); // the core refuses the session's own while a page is in front
        await press("comments-send-tab");
        expect(took()).toEqual([{ type: "comments_send_now", session: 7, tab_id: id }]);
      }
      // one that is resolved is not sent
      putTab(72, on(9, true));
      putTabs({ pending_comments: 1 });
      expect(words("comments-send-tab")).toBe("Send this page's");
    });

    test("one is written again, not as nothing, and stays with the words when it is refused", async () => {
      await press("comments-show");
      await press("comment-edit-6");
      expect(work.notices.text.value()).toBe("Rename it");
      work.notices.text.set_value("  ");
      expect(last(button("comment-save"), "disabled")).toBe(true);
      work.notices.text.set_value(" Rename both ");
      answers.comment_edit = { ok: false, error: "gone" };
      await press("comment-save");
      expect([toasted, work.notices.text.value()]).toEqual([[["gone", "danger"]], " Rename both "]);
      rig.answers = {};
      await press("comment-save");
      expect(took()).toEqual(Array(2).fill({ type: "comment_edit", comment_id: 6, text: "Rename both" }));
      expect(has("comment-save")).toBe(false);
    });

    test("Esc leaves it as it was, and Command-Enter saves", async () => {
      const key = (keystroke: string) => last(box("comment-field"), "on_key_down")({ keystroke }, { ...cx, stop_propagation() {} });
      await press("comments-show");
      await press("comment-edit-6");
      work.notices.text.set_value("Rename both");
      key("escape");
      expect([has("comment-save"), took()]).toEqual([false, []]);
      await press("comment-edit-6");
      work.notices.text.set_value("Rename both");
      key("cmd-enter");
      expect(took()).toEqual([{ type: "comment_edit", comment_id: 6, text: "Rename both" }]);
    });

    test("an answer to one that was left does not close the one after it", async () => {
      await press("comments-show");
      await press("comment-edit-6");
      const answer = hold("comment_edit");
      last(button("comment-save"), "on_click")({}, cx); // (`press` would wait for the answer)
      last(button("comment-cancel"), "on_click")({}, cx);
      last(button("comment-edit-5"), "on_click")({}, cx);
      work.notices.text.set_value("Half typed");
      await answer();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "Half typed"]);
    });

    test("nor does it take what was typed since, in the same field or in that comment's opened again", async () => {
      const save = () => last(button("comment-save"), "on_click")({}, cx);
      await press("comments-show");
      await press("comment-edit-6");
      work.notices.text.set_value("First");
      const first = hold("comment_edit");
      save();
      work.notices.text.set_value("First, and more");
      await first();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "First, and more"]);
      const second = hold("comment_edit");
      save();
      last(button("comment-cancel"), "on_click")({}, cx);
      last(button("comment-edit-6"), "on_click")({}, cx);
      work.notices.text.set_value("First, and more"); // the very words that were sent: it is another edit all the same
      await second();
      expect([has("comment-save"), work.notices.text.value()]).toEqual([true, "First, and more"]);
      const third = hold("comment_edit");
      save();
      await third();
      expect(has("comment-save")).toBe(false);
      expect(took().map(({ text }) => text)).toEqual(["First", "First, and more", "First, and more"]);
    });
  });
});

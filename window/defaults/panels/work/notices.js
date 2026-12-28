// What the work area says over its panes: that the desk or the session is shown or runs elsewhere, files an
// agent read that changed, a newer pi or Claude Code, messages of other agents and comments that wait, and
// what is wrong with the tab in front. Nothing while there is nothing.

import { div } from "gpui-kit";
import { Button, IconButton, Row, Stack, Text, TextArea, TextAreaState } from "deckhand-ui";
import { run, setUi, store, toast, watch } from "deckhand";
import { HARNESSES, bytesText, isAgent, isAway, machineOf } from "./model.js";
import { shallow } from "../../lib/store.js";
import { follow, send } from "./send.js";

/** @typedef {import("deckhand").Command} Command */

/**
 * The notices of every agent's tab, as `tabs` has them: what restarts them, what puts it off, and the words.
 * @type {[string, string, string, Command, Command][]}
 */
const RELOADS = [
  ["pi_update", "Restart", "Which pi tabs run an older pi", { type: "pi_restart_updated" }, { type: "pi_reload_later", restart: true }],
  ["pi_reload", "Reload", "Which files changed, and what each pi tab does", { type: "pi_reload_all", only_changed: true }, { type: "pi_reload_later" }],
  ["claude_reload", "Restart", "Which files changed", { type: "claude_restart_changed" }, { type: "claude_reload_later" }],
  ["claude_update", "Restart", "What a restart does", { type: "claude_restart_changed", update: true }, { type: "claude_reload_later", update: true }],
];
const RESUMES = "Each tab resumes its conversation. Background work stops.";

const NONE = Object.freeze([]);

export class Notices {
  /** In the view's `init`: what it watches ends with the view. @param {any} cx one that is good across an `await` */
  constructor(cx) {
    this.reloads = RELOADS.map(([key]) => watch((s) => s.tabs?.[key] ?? null));
    this.pending = watch((s) => s.tabs?.pending_comments ?? 0);
    this.ofSession = watch((s) => s.tabs?.session_comments ?? NONE);
    this.machine = watch(machineOf, shallow);
    /** The browser that has the desk now. */
    this.viewer = watch((s) => s.notifications?.web?.viewer ?? "");
    /** Files whose unsaved text the core kept when it stopped. */
    this.recoverable = watch((s) => s.docs?.recoverable ?? 0);
    this.later = 0; // so many of them were put off here
    this.details = ""; // the notice whose details are shown
    this.listing = false; // the comments are shown
    this.editing = 0; // the comment that is being written again
    this.editGen = 0; // which opening of the field this is
    this.text = TextAreaState.new("Comment");
    this.text.on("change", (_, cx) => cx.notify());
    // a comment's marker on a page was clicked: `n` counts (`ui` is another object after every change)
    follow((s) => s.ui.comment_ask?.n, (n) => {
      const ask = /** @type {any} */ (store.getState().ui.comment_ask);
      if (n) cx.spawn((cx) => this.asked(cx, ask));
    });
  }

  /** @param {any} session @param {any} tab the tab in front */
  render(session, tab) {
    const rows = [
      ...(session ? this.elsewhere(session) : []),
      ...this.recovered(),
      ...RELOADS.flatMap(([key, ...words], i) => (this.reloads[i].value ? this.reload(key, this.reloads[i].value, words) : [])),
      ...(tab ? [...this.ended(tab), ...this.ownReload(tab), ...this.warnings(tab), ...this.held(tab), ...this.peers(tab)] : []),
      ...(session ? this.comments(session, tab) : []),
    ];
    return rows.length > 0 ? Stack.new().flex_none().spacing("xs").inset("md", "xs").children(rows) : null;
  }

  // ---- elsewhere ----

  elsewhere(session) {
    const machine = this.machine.value;
    const viewer = this.viewer.value;
    const rows = [];
    if (viewer) rows.push(line(`Viewed in ${viewer}`).child(act("viewer-take-back", "Take Back", { type: "focus_session", session: session.id })));
    if (isAway(machine)) {
      const { no, name, status, action, label } = machine;
      const again = { offline: "Reconnect", taken: "Take Back" }[status] ?? action;
      const request = status === "needs_login" ? { type: "machine_login", no } : { type: "machine_connect", no };
      rows.push(
        line(`On ${name} · ${(label || status).toLowerCase()}`, "warning")
          // (what installs or updates it is asked on its own page)
          .when(["offline", "taken", "needs_login", "refused"].includes(status) && Boolean(again), (row) => row.child(act("machine-again", again, /** @type {Command} */ (request)))),
      );
    }
    return rows;
  }

  /** Unsaved text from before the core stopped. Each file's editor says what can be done with its own. */
  recovered() {
    const count = this.recoverable.value;
    if (count === 0 || count === this.later) return [];
    const put = (_, cx) => {
      this.later = count;
      cx.notify();
    };
    return [
      line(`Deckhand kept unsaved text of ${plural(count, "file")} when it stopped.`)
        .child(Button.new("recovered-later").label("Later").size("sm").variant("ghost").tooltip("Hide this. Show recovered files is in the palette").on_click(put))
        .child(Button.new("recovered-show").label(count === 1 ? "Open the file" : "Open the files").size("sm").on_click(() => run("recovered_files"))),
    ];
  }

  /** Why the process of the tab in front is gone, and how it starts again. */
  ended(tab) {
    if (!tab.exit_message) return [];
    const type = tab.kind === "pi" ? "pi_restart" : "claude_restart";
    return [
      line(tab.exit_message, "warning")
        .when(tab.status === "exited" && isAgent(tab), (row) => row.child(act("exit-restart", "Restart", { type, tab_id: tab.id })))
        .when(tab.pick_model === true, (row) => row.child(act("exit-restart-model", "Restart with model…", { type, tab_id: tab.id, pick_model: true }).variant("ghost"))),
    ];
  }

  // ---- reloads ----

  reload(key, { message, can, details, files }, [label, tip, now, later]) {
    const open = this.details === key;
    const lines = files ? [RESUMES, ...files] : (details ?? NONE);
    return [
      line(message)
        .child(
          Button.new(`${key}-details`)
            .label(open ? "Hide details" : "Details")
            .tooltip(tip)
            .size("sm")
            .variant("ghost")
            .on_click((_, cx) => {
              this.details = open ? "" : key;
              cx.notify();
            }),
        )
        .child(act(`${key}-later`, "Later", later).variant("ghost").tooltip("Hide this until the next change"))
        .when(can === true, (row) => row.child(act(`${key}-now`, label, now))),
      ...(open ? [Stack.new().inset("sm", "none").children((lines.length > 0 ? lines : ["No tab is running"]).map((text) => note(text)))] : []),
    ];
  }

  /** The tab in front read a file that changed: it alone can be reloaded. Claude Code's have the notice of them all. */
  ownReload(tab) {
    if (tab.reload !== "changed") return [];
    if (tab.kind === "pi") return [line("A file pi reads changed.").child(act("tab-reload", "Reload this tab", { type: "pi_reload", tab_id: tab.id }))];
    if (tab.harness !== "codex" && tab.harness !== "copilot") return [];
    return [line("A file it reads at its start changed.").child(act("tab-reload", "Restart changed tabs", { type: "claude_restart_changed", harness: tab.harness }))];
  }

  // ---- the agent in front ----

  warnings(tab) {
    if (!isAgent(tab)) return [];
    return (tab.harness_warnings ?? NONE).map((text) =>
      line(text, "warning")
        .when(Boolean(tab.update_command), (row) =>
          row.child(
            Button.new("warning-copy").label("Copy update command").tooltip(tab.update_command).size("sm").on_click((_, cx) => {
              cx.write_to_clipboard(tab.update_command);
              toast("Copied: paste it in a shell tab", "success");
            }),
          ),
        )
        .when(tab.hooks_silent === true, (row) => row.child(act("warning-settings", "Show settings", { type: "set_focus", widget: "settings:claude_status" })))
        .when(tab.kind === "claude", (row) =>
          row.child(
            // (the window sends it as its own: the core remembers it, for this run or for this version)
            act("warning-dismiss", "Dismiss", /** @type {any} */ ({ type: "claude_status_dismiss", tab_id: tab.id })).variant("ghost"),
          ),
        ),
    );
  }

  /** Messages for the agent that wait for it to be ready. */
  held(tab) {
    const { count = 0, message, who } = tab.held_texts ?? {};
    if (count === 0) return [];
    const words = message || `${plural(count, "message")} from ${who || "Atlas"} waiting`;
    return [line(words).child(act("held-send", "Send now", { type: "claude_held", tab_id: tab.id, op: "send" })).child(act("held-drop", count > 1 ? `Drop all ${count}` : "Drop", { type: "claude_held", tab_id: tab.id, op: "drop" }).variant("ghost"))];
  }

  /** Messages of other agents to the one in front: who asks and how much. The core never shows what they say. */
  peers(tab) {
    return (tab.peer_notices ?? NONE).map(({ mail_id, ask_id, from_tab, from_harness, from_title, awaiting, bytes }) => {
      const harness = HARNESSES[from_harness] ?? (from_harness || "agent");
      const from = from_title && from_title !== harness ? `${from_title} (${harness}, tab ${from_tab})` : `${harness} (tab ${from_tab})`;
      // (the user's in src/core/command_table.odin, but newer than the released commands the types are of)
      const answer = (type) => /** @type {any} */ ({ type, mail_id });
      return line(`Peer ${ask_id ? "ask" : "message"} from ${from} · ${bytesText(bytes)} · ${awaiting ? "Awaiting approval" : "Queued"}`, awaiting ? "warning" : "secondary")
        .when(awaiting === true, (row) =>
          row.child(
            act(`peer-approve-${mail_id}`, "Approve", answer("peer_approve"))
              .variant("primary")
              .disabled(tab.peer_muted === true)
              .tooltip(tab.peer_muted ? "Unmute this tab before approving" : "The agent gets it once it is ready"),
          ),
        )
        .child(act(`peer-drop-${mail_id}`, "Drop", answer("peer_drop")).variant("ghost"));
    });
  }

  // ---- comments the agent has not got ----

  /**
   * The session's own, and those of the tab in front. pi takes a page's without the others. In a session
   * without pi the hook of its agent takes all there are, and only the page's own command goes: the core
   * refuses the session's while a page is in front (`Comments_Send_Now`, src/core/comments.odin).
   */
  comments(session, tab) {
    const all = this.pending.value;
    const listed = [...(tab?.comment_list ?? NONE), ...this.ofSession.value];
    if (all === 0 && listed.length === 0) return [];
    const page = tab?.kind === "browser" && tab.comments > 0;
    const together = page && session.agent === "claude"; // the core's word for a session without pi, whichever agent it has
    const others = all > (tab?.comment_list ?? NONE).filter(({ resolved }) => !resolved).length;
    return [
      line(`${plural(all || listed.length, "comment")} not sent yet`)
        .when(listed.length > 0, (row) =>
          row.child(
            Button.new("comments-show").label(this.listing ? "Hide" : "Show").size("sm").variant("ghost").on_click((_, cx) => {
              Object.assign(this, { listing: !this.listing, editing: 0 });
              cx.notify();
            }),
          ),
        )
        .when(page, (row) => row.child(act("comments-send-tab", together && others ? `Send all ${all} pending` : "Send this page's", { type: "comments_send_now", session: session.id, tab_id: tab.id })))
        .when(all > 0 && !together, (row) => row.child(act("comments-send", "Send now", { type: "comments_send_now", session: session.id }))),
      ...(this.listing ? listed.map((comment) => this.comment(comment)) : []),
    ];
  }

  comment({ id, text, file, line: at, resolved, redacted }) {
    if (this.editing === id) {
      const typed = this.text.value().trim();
      const field = div().id("comment-field");
      field.on_key_down(({ keystroke }, cx) => {
        if (keystroke === "escape") this.edit(cx, 0);
        else if (keystroke === "cmd-enter" && typed !== "") this.save(cx, id, typed);
        else return;
        cx.stop_propagation();
      });
      return Stack.new()
        .spacing("xs")
        .inset("sm", "none")
        .child(field.child(TextArea.new(this.text).label("Comment").height(64)))
        .child(
          Row.new()
            .spacing("xs")
            .justify("end")
            .child(Button.new("comment-cancel").label("Cancel").size("sm").variant("ghost").on_click((_, cx) => this.edit(cx, 0)))
            .child(Button.new("comment-save").label("Save").size("sm").disabled(typed === "").on_click((_, cx) => void this.save(cx, id, typed))),
        );
    }
    return Row.new()
      .spacing("xs")
      .inset("sm", "none")
      .child(note(file ? `${file}:${at} · ${text}` : text, resolved ? "muted" : "secondary").flex_1().min_w_0())
      // its paths were shortened for this viewer: saved, it would lose them
      .when(!redacted, (row) => row.child(IconButton.new(`comment-edit-${id}`, "pencil", "Edit comment").size("sm").variant("ghost").on_click((_, cx) => this.edit(cx, id, text))))
      .child(IconButton.new(`comment-delete-${id}`, "delete", "Delete comment").size("sm").variant("ghost").on_click(() => void send({ type: "comment_delete", comment_id: id })));
  }

  /** Opens the comment whose marker was clicked, once its tab is in front. */
  async asked(cx, { tab_id, comment_id }) {
    if (!(await send({ type: "focus_tab", tab_id })).ok) return;
    const tab = store.getState().tabs?.items?.find((one) => one.id === tab_id);
    const comment = tab?.comment_list?.find((one) => one.id === comment_id);
    if (!comment || comment.redacted) return;
    this.listing = true;
    if (this.editing !== comment_id) this.edit(cx, comment_id, comment.text); // (what is typed for it already stays)
    else this.text.focus();
    // whoever told of the change is who `cx` goes with, so its `notify` may draw another view: this draws this one
    setUi({ comment_ask: null });
  }

  edit(cx, id, text = "") {
    this.editing = id;
    this.editGen += 1;
    this.text.set_value(text);
    if (id) this.text.focus();
    cx.notify();
  }

  /** By the time the core answers the field may have been opened anew, or typed in: then it stays. */
  save(cx, id, text) {
    const { editGen } = this;
    cx.spawn(async (cx) => {
      const { ok } = await send({ type: "comment_edit", comment_id: id, text });
      if (ok && editGen === this.editGen && this.text.value().trim() === text) this.edit(cx, 0);
    });
  }
}

const plural = (count, word) => `${count} ${word}${count === 1 ? "" : "s"}`;

/** @param {string} text @param {"muted" | "secondary"} ink */
const note = (text, ink = "muted") => Text.new(text).size("sm").ink(ink).wrap();

/** One notice: its words, and room for what can be done. @param {string} text @param {"secondary" | "warning"} ink */
const line = (text, ink = "secondary") => Row.new().spacing("xs").child(Text.new(text).size("sm").ink(ink).wrap().flex_1().min_w_0());

/** @param {string} id @param {string} label @param {Command} request */
const act = (id, label, request) => Button.new(id).label(label).size("sm").on_click(() => void send(request));

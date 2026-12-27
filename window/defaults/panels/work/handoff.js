// The Handoff sheet, open while `ui.handoff_open` is true: another agent goes on beside this session
// with the user's note as its first prompt, or a copy of a pi conversation goes on on another machine.

import { setUi, store, toast } from "deckhand";
import { CodeEditor, CodeEditorState, FormSheet, OverlayState, Select, SelectState, SettingRow, Stack, Text } from "deckhand-ui";
import { handoffOf } from "../inspector/model.js";
import { startsIn } from "../modals/parts.js";
import { went } from "../settings/model.js";
import { isAway, sessionOf } from "./model.js";
import { follow, may, send } from "./send.js";

/** @import { DeckhandState, PanelCommand } from "../../lib/store.js" */

/** Who can take the session, and what hands it over. `copies`: the conversation goes along, so there is no note. @typedef {{ value: string, label: string, copies: boolean, request: (note: string) => PanelCommand<"agent.start" | "conversation.resume_copy"> }} Target */

/** An agent that is ready where the session is, or a machine that has its project, too. For the session on screen. @param {DeckhandState} s @returns {Target[]} */
export function targetsOf(s) {
  const session = sessionOf(s);
  if (!session || session.home || session.files) return [];
  const revision = s.views.projects?.[session.project]?.launch_revision;
  // (a chat of another machine has no project to say which: its own id does)
  const here = isAway(session) ? [] : startsIn(s.views, session.project ?? session.id);
  return [
    ...here.map(({ harness, name }) => ({
      value: harness, label: name, copies: false,
      request: (/** @type {string} */ note) => /** @type {const} */ ({ type: "agent.start", harness, place: { kind: "tab", session: session.id }, ...(note && { prompt: note }), ...(revision && { launch_revision: revision }) }),
    })),
    ...handoffOf(s).filter((one) => one.online).map(({ label, online, ...to }) => ({
      value: `machine:${to.project}`, label: `This conversation, on ${label}`, copies: true,
      request: () => /** @type {const} */ ({ type: "conversation.resume_copy", ...to }),
    })),
  ];
}

export class Handoff {
  /** In the view's `init`. */
  constructor() {
    this.sheet = OverlayState.new("sheet");
    this.target = SelectState.new([]);
    this.note = CodeEditorState.new("markdown", "What is done, what is left, and what to look out for");
    this.note.on("change", () => this.sheet.set_dirty(this.note.value().trim() !== ""));
    /** The session that is handed off, whatever is on screen by then. */
    this.title = "";
    /** @type {Target[]} */
    this.targets = [];
    this.sending = false;
    /** Which opening of the sheet this is: an answer to what an earlier one sent is not for it. */
    this.gen = 0;
    const opened = follow((s) => s.ui.handoff_open === true, (open) => (open ? this.open() : this.sheet.dismiss()));
    if (opened.value) this.open();
  }

  /** For the session on screen now, whatever is on screen when it is sent. */
  open() {
    if (this.sheet.is_open()) return;
    this.renew();
    const state = store.getState();
    const session = sessionOf(state);
    this.title = session ? `“${session.title || "Untitled session"}” stays as it is.` : "";
    this.targets = targetsOf(state);
    this.target.set_options(this.targets.map(({ value, label }) => ({ value, label })));
    const other = this.targets.find((one) => one.value !== session.harness) ?? this.targets[0];
    if (other) this.target.set_value(other.value);
    this.sheet.open();
  }

  renew() {
    this.gen++;
    this.sending = false;
  }

  /** The one that is chosen. */
  chosen() {
    return this.targets.find((one) => one.value === this.target.value());
  }

  submit(cx) {
    const target = this.chosen();
    if (this.sending || !target) return;
    this.sending = true;
    const { gen } = this;
    const wanted = () => gen === this.gen;
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await send(target.request(this.note.value().trim()), wanted);
      if (!wanted()) return;
      this.sending = false;
      if (went(ended)) this.sheet.commit();
      const { warnings = [] } = /** @type {{ warnings?: string[] }} */ (ended.end === "ok" ? ended.reply : {});
      if (warnings.length > 0) toast(`${target.label} is open, but: ${warnings.join(" ")}`, "warning");
      cx.notify();
    });
  }

  render() {
    const target = this.chosen();
    const none = this.targets.length === 0;
    const copies = target?.copies === true;
    return FormSheet.new(this.sheet, "Hand off")
      .description(this.title || "Open a session to hand it off.")
      .submit_label("Hand off")
      .submit_disabled(!target || !may(copies ? "conversation.resume_copy" : "agent.start"))
      .submitting(this.sending)
      .on_submit((cx) => this.submit(cx))
      .on_close((_, cx) => {
        this.renew();
        this.note.set_value("");
        setUi({ handoff_open: false });
        cx.notify();
      })
      .child(
        Stack.new()
          .spacing("md")
          .child(SettingRow.new("handoff-target", "To", Select.new(this.target).label("Hand off to").placeholder("Nobody can take it").disabled(none).on_change((_, cx) => cx.notify())))
          .child(
            Text.new(copies ? "A copy of the conversation goes to that machine and goes on there." : "It starts in this session's folder without this conversation, so say in the note what it has to know.")
              .size("sm")
              .ink("muted")
              .wrap(),
          )
          .when(!copies, (stack) => stack.child(Text.new("Note").weight("medium")).child(CodeEditor.new(this.note).label("Note for the next agent").height(280).disabled(none))),
      );
  }
}

// The Handoff sheet, open while `ui.handoff_open` is true: another agent goes on beside this session
// with the user's note as its first prompt, or a copy of a pi conversation goes on on another machine.

import { command, setUi, store, toast } from "deckhand";
import { CodeEditor, CodeEditorState, FormSheet, OverlayState, Select, SelectState, SettingRow, Stack, Text } from "deckhand-ui";
import { HARNESSES, sessionOf } from "./model.js";
import { follow, send } from "./send.js";

const MACHINE = "machine:";

/** Who can take the session: an agent installed here, or a machine the core offers (`pi_handoff`). */
export function targetsOf(session, harnesses) {
  if (!session || session.home || session.agent === "files") return [];
  const here = (harnesses ?? [])
    // a new pi session is made from the folder, which must be here
    .filter(({ id, installed }) => installed && HARNESSES[id] && (id !== "pi" || (!session.machine && session.cwd)))
    .map(({ id }) => ({ value: id, label: HARNESSES[id] }));
  const elsewhere = (session.handoff ?? []).filter((one) => one.to_project_id).map((one) => ({ value: `${MACHINE}${one.to_project_id}`, label: `This conversation, on ${one.label}` }));
  return [...here, ...elsewhere];
}

/**
 * The commands that hand `session` to `target`, one after the other. Returns whether all of them went.
 * `wanted` is `send`'s: once the sheet was left, nothing more is sent.
 */
async function handOff(session, target, note, wanted) {
  if (target.startsWith(MACHINE)) {
    const { project_id, pi_session_id, to_project_id, run, folder } = session.handoff.find((one) => `${MACHINE}${one.to_project_id}` === target);
    return (await send({ type: "pi_handoff", project_id, pi_session_id, to_project_id, run, folder }, wanted)).ok;
  }
  if (target === "pi") {
    const opened = await send({ type: "pi_tab_open", cwd: session.cwd, title: session.title, ...(note && { prompt: note }) }, wanted);
    // it opens behind what is on screen
    return opened.ok && wanted() && (await send({ type: "focus_tab", tab_id: opened.created_id }, wanted)).ok;
  }
  // the core takes `harness` too; it is left out for Claude Code
  const opened = await send({ type: "new_claude_tab", session: session.id, ...(target !== "claude" && { harness: target }) }, wanted);
  if (!opened.ok || !note || !wanted()) return opened.ok;
  const told = await command({ type: "claude_prompt", tab_id: opened.created_id, text: note });
  if (!told.ok && wanted()) toast(`${HARNESSES[target]} is open, but did not get your note: ${told.error}`, "danger");
  return told.ok;
}

export class Handoff {
  /** In the view's `init`. */
  constructor() {
    this.sheet = OverlayState.new("sheet");
    this.target = SelectState.new([]);
    this.note = CodeEditorState.new("markdown", "What is done, what is left, and what to look out for");
    this.note.on("change", () => this.sheet.set_dirty(this.note.value().trim() !== ""));
    this.session = null;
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
    this.session = sessionOf(state);
    this.targets = targetsOf(this.session, state.settings.harnesses);
    this.target.set_options(this.targets);
    const other = this.targets.find((one) => one.value !== (this.session.harness || this.session.agent)) ?? this.targets[0];
    if (other) this.target.set_value(other.value);
    this.sheet.open();
  }

  renew() {
    this.gen++;
    this.sending = false;
  }

  submit(cx) {
    const target = this.target.value();
    if (this.sending || !this.targets.some((one) => one.value === target)) return;
    this.sending = true;
    const { gen } = this;
    const wanted = () => gen === this.gen;
    cx.notify();
    cx.spawn(async (cx) => {
      const done = await handOff(this.session, target, this.note.value().trim(), wanted);
      if (!wanted()) return;
      this.sending = false;
      if (done) this.sheet.commit();
      cx.notify();
    });
  }

  render() {
    const none = this.targets.length === 0;
    const copies = this.target.value()?.startsWith(MACHINE) ?? false;
    return FormSheet.new(this.sheet, "Hand off")
      .description(this.session ? `“${this.session.title || "Untitled session"}” stays as it is.` : "Open a session to hand it off.")
      .submit_label("Hand off")
      .submit_disabled(none)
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

// The sessions that wait for the user and those that finished unseen, from the window's store. A click
// asks the worker to show one: a pane can only run its own mod's actions.

import { View } from "gpui-kit";
import { EmptyState, Panel, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

/** Lists are made anew by every selector: the same words are the same list. */
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** What the pane shows of the open sessions: those that wait, then those that finished unseen. */
export function sessionsOf(state) {
  const open = (state.sessions.open ?? []).filter((one) => !one.home).map(({ id, title, waiting, question, done, unseen }) => ({ id, title: title || "Untitled session", waits: !!(waiting || question), finished: !!(done && unseen) }));
  return { waiting: open.filter((one) => one.waits), finished: open.filter((one) => one.finished && !one.waits) };
}

export default class FinishedSessions extends View {
  init() {
    this.sessions = watch(sessionsOf, same);
    this.refused = "";
  }

  jump(cx, session) {
    const sent = action(`jump_${session}`); // before the first await: later it is nobody's click
    cx.spawn(async (cx) => {
      const { ok, error } = await sent;
      this.refused = ok ? "" : error || "Deckhand refused it.";
      cx.notify();
    });
  }

  group(title, sessions, tone, word) {
    return Section.new(title)
      .count(sessions.length)
      .children(
        sessions.map(({ id, title }) =>
          Row.new()
            .spacing("sm")
            .inset("sm", "xs")
            .label(`Go to ${title}`)
            .on_click((_, cx) => this.jump(cx, id))
            .child(Text.new(title).flex_1().min_w_0())
            .child(StatusPill.new(tone, word)),
        ),
      );
  }

  render() {
    const { waiting, finished } = this.sessions.value;
    if (waiting.length + finished.length === 0) return EmptyState.new("Nothing finished yet").icon("circle-check").description("A session is listed here when its agent finishes a turn or waits for you.");
    return Panel.new().child(
      ScrollArea.new("finished").child(
        Stack.new()
          .spacing("lg")
          .inset("md")
          .when(this.refused !== "", (el) => el.child(Text.new(this.refused).ink("danger").wrap()))
          .when(waiting.length > 0, (el) => el.child(this.group("Waiting for you", waiting, "warning", "Waiting")))
          .when(finished.length > 0, (el) => el.child(this.group("Finished", finished, "success", "Finished"))),
      ),
    );
  }
}

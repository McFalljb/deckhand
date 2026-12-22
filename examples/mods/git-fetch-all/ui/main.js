// A button that fetches, and how the last ones went. A pane sees nothing of its worker: what it knows of
// a fetch are the worker's notices, which Deckhand marks `[mod:git-fetch-all]`.

import { View } from "gpui-kit";
import { Button, Panel, Row, ScrollArea, Stack, StatusPill, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

const MARK = "[mod:git-fetch-all] ";
const SHOWN = 5;

/** Lists are made anew by every selector: the same words are the same list. */
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const resultsOf = (state) =>
  (state.notifications.items ?? [])
    .filter((one) => one.title?.startsWith(MARK))
    .slice(0, SHOWN)
    .map(({ title, kind }) => ({ text: title.slice(MARK.length), failed: kind === "error" }));

export default class GitFetch extends View {
  init() {
    this.results = watch(resultsOf, same);
    this.asked = null; // what was shown when the user asked: until there is more, it runs
    this.refused = "";
  }

  fetch(cx) {
    const sent = action("git_fetch_all"); // before the first await: later it is nobody's click
    this.asked = this.results.value;
    this.refused = "";
    cx.notify();
    cx.spawn(async (cx) => {
      const { ok, error } = await sent;
      if (ok) return;
      this.asked = null;
      this.refused = error || "Deckhand refused it.";
      cx.notify();
    });
  }

  render() {
    const results = this.results.value;
    const runs = this.asked === results;
    return Panel.new().child(
      ScrollArea.new("fetch").child(
        Stack.new()
          .spacing("md")
          .inset("md")
          .child(Text.new("git fetch --all --prune, in every project of this Mac that is a repository.").ink("muted").wrap())
          .child(Row.new().child(Button.new("fetch-all").label(runs ? "Fetching…" : "Fetch all").icon("refresh-cw").variant("primary").on_click((_, cx) => this.fetch(cx))))
          .when(this.refused !== "", (el) => el.child(Text.new(this.refused).ink("danger").wrap()))
          .children(results.map(({ text, failed }) => Stack.new().spacing("xxs").child(Row.new().child(StatusPill.new(failed ? "danger" : "success", failed ? "Some failed" : "Done"))).child(Text.new(text).wrap()))),
      ),
    );
  }
}

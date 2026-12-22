// A button that fetches, and how the last ones went. A pane sees nothing of its worker: what it knows of
// a fetch are the worker's notices, which Deckhand marks `[mod:git-fetch-all]`.

import { View } from "gpui-kit";
import { Button, Panel, Row, ScrollArea, Stack, StatusPill, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

const MARK = "[mod:git-fetch-all] ";
const SHOWN = 5;

/** Lists are made anew by every selector: the same notices are the same list. Two of the same words have two ids. */
const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);

const resultsOf = (state) =>
  (state.notifications.items ?? [])
    .filter((one) => one.title?.startsWith(MARK))
    .slice(0, SHOWN)
    .map(({ id, title, kind }) => ({ id, text: title.slice(MARK.length), failed: kind === "error" }));

export default class GitFetch extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.results = watch(resultsOf, same);
    this.asked = null; // what was shown when the user asked, until there is more or Deckhand has answered
    this.refused = "";
  }

  fetch(cx) {
    const sent = action("git_fetch_all"); // before the first await: later it is nobody's click
    this.asked = this.results.value;
    this.refused = "";
    cx.notify();
    // A notice may never come: which of them the bell keeps is the user's choice. So the answer ends it too.
    void (async () => {
      const { ok, error } = await sent.catch((why) => ({ ok: false, error: why.message }));
      this.asked = null;
      this.refused = ok ? "" : error || "Deckhand refused it.";
      this.cx.notify();
    })();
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

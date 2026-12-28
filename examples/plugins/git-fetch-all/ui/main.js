import { View } from "gpui-kit";
import { Button, Panel, Row, ScrollArea, Stack, StatusPill, Text } from "deckhand-ui";
import { action, watch } from "deckhand";

export default class GitFetch extends View {
  init() {
    this.data = watch(s => s.views.plugins?.["git-fetch-all"]?.data);
    this.refused = "";
  }

  fetch(cx) {
    const sent = action("fetch");
    cx.spawn(async cx => {
      try {
        const end = await sent;
        this.refused = end.end === "refused" ? end.refusal.message : end.end === "not_run" ? end.why : end.end === "unknown" ? "No answer" : "";
      } catch (error) {
        this.refused = String(error);
      }
      cx.notify();
    });
  }

  render() {
    const { batch, summaries } = this.data?.value ?? {};
    const running = !!(batch && typeof batch === "object" && "running" in batch && batch.running);
    const rows = batch && typeof batch === "object" && "rows" in batch && Array.isArray(batch.rows) ? batch.rows : [];
    return Panel.new().child(ScrollArea.new("fetch").child(Stack.new().spacing("sm").inset("md")
      .child(Text.new("git fetch --all --prune in up to 32 local repositories.").ink("muted").wrap())
      .child(Button.new("fetch-all").label(running ? "Fetching…" : "Fetch all").icon("refresh-cw").disabled(running).on_click((_, cx) => this.fetch(cx)))
      .when(!!this.refused, el => el.child(Text.new(this.refused ?? "").ink("danger").wrap()))
      .children(rows.map(({ name, result }) => Row.new().spacing("sm").child(Text.new(name)).child(Text.new(result || "Pending").wrap())))
      .children((Array.isArray(summaries) ? summaries : []).map(({ title, failed }) => StatusPill.new(failed ? "danger" : "success", title)))));
  }
}

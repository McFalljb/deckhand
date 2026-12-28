// Activity & Audit: every change Atlas and the agents made to what Deckhand keeps, newest first, with its undo.

import { Badge, Card, ConfirmModal, InputState, OverlayState, Row, ScrollArea, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { toast, watch } from "deckhand";
import { ask } from "./ask.js";
import { entry, facts, line, listDetail, matches, moment, note, plural, press, sentence } from "./words.js";

export const KINDS = ["all", "mod", "skill", "memory", "prompt"];

/** Changes, adopted files and dismissed proposals as one list. */
export function entries(atlas, { dismissed = false, kind = "all", query = "" }) {
  const { items = [], adoptions = [] } = atlas.log ?? {};
  const all = dismissed
    ? (atlas.dismissed_log ?? []).map((one, i) => ({ key: `dismissed-${one.id}-${i}`, is: "dismissed", ts: one.created_ts, title: one.summary, why: one.reason, actor: "", kind: "", action: "dismissed", one }))
    : [
        ...items.map((one) => ({ key: `change-${one.change_id}`, is: "change", ts: one.ts, title: one.summary || `${sentence(one.action)} ${one.entry}`, why: one.why, actor: one.actor || "unknown", kind: one.kind, action: one.action, one })),
        ...adoptions.map((one) => ({ key: `adoption-${one.id}`, is: "adoption", ts: one.ts, title: `Adopted ${one.name}`, why: "", actor: one.harness, kind: one.kind, action: one.restored ? "restored" : "adopted", one })),
      ];
  return all.filter((one) => (dismissed || kind === "all" || one.kind === kind) && matches(query, one.title, one.why, one.actor, one.kind, one.action, one.one.entry)).sort((a, b) => (b.ts ?? 0) - (a.ts ?? 0));
}

export class Log {
  constructor(atlas) {
    this.atlas = atlas;
    this.state = watch((s) => s.atlas);
    this.search = InputState.new("Search the log");
    this.search.on("change", (_, cx) => cx.notify());
    this.kind = 0;
    this.dismissed = false;
    this.chosen = "";
    this.showDetail = false;
    this.checked = null; // what ledger_check found
    this.confirm = OverlayState.new("modal");
    this.since = null; // the starting point for a bulk undo
  }

  shown() {}

  hidden() {
    this.checked = null;
  }

  render() {
    const atlas = this.state.value;
    const error = [atlas.log?.error, atlas.log?.adoptions_error].filter(Boolean).join(" · ");
    const list = entries(atlas, { dismissed: this.dismissed, kind: KINDS[this.kind], query: this.search.value() });
    const chosen = list.find((one) => one.key === this.chosen) ?? list[0];
    const actions = [
      press("log-check", "Check files", (cx) => ask(cx, { type: "ledger_check" }, (said) => void (this.checked = said)))
        .size("sm").variant("ghost").tooltip("Whether every file is as this log says"),
      press("log-tools", "Compare tools", () => this.atlas.leave({ type: "set_focus", widget: "settings_tools" })).size("sm").variant("ghost").tooltip("Compare projects in Settings → Tool Library"),
    ];
    const filters = [];
    if (!this.dismissed) filters.push(SegmentedControl.new("log-kind", KINDS.map(sentence)).index(this.kind).on_select((kind, cx) => ((this.kind = kind), cx.notify())));
    filters.push(press("log-dismissed", `Dismissed · ${(atlas.dismissed_log ?? []).length}`, (cx) => ((this.dismissed = !this.dismissed), cx.notify())).size("sm").selected(this.dismissed));
    const shell = listDetail(this, {
      id: "log", title: this.dismissed ? "Dismissed" : "Changes", count: list.length, width: 380, min: 320, max: 560, actions, filters,
      rows: list.map((one) => this.row(one, one === chosen)), back: "Back to activity",
      empty: this.dismissed ? "Nothing was dismissed" : this.kind || this.search.value() ? "No change matches" : "No changes yet",
      selected: chosen?.key, detail: chosen ? () => this.detail(chosen) : null,
    });
    return Stack.new()
      .size_full()
      .spacing("none")
      .when(error, (el) => el.child(Row.new().inset("lg", "sm").child(line(error, "danger"))))
      .when(this.checked, (el) => el.child(this.verdict(this.checked)))
      .child(Stack.new().flex_1().min_h_0().child(shell));
  }

  verdict({ checked = 0, out_of_band: odd = [] }) {
    return Row.new()
      .inset("lg", "sm")
      .justify("between")
      .flex_wrap()
      .child(odd.length === 0 ? line(`${plural(checked, "file")} checked: all are as the log says.`, "success") : line(`Changed outside Deckhand: ${odd.map((one) => `${one.id}${one.missing ? " (missing)" : ""}`).join(", ")}`, "warning"))
      .child(press("log-verdict", "OK", (cx) => ((this.checked = null), cx.notify())).size("sm"));
  }

  badges({ actor, kind, action }) {
    return Row.new()
      .spacing("xs")
      .when(actor, (el) => el.child(Badge.new(actor).tone(actor === "user" ? "neutral" : "accent")))
      .when(kind, (el) => el.child(Badge.new(kind)))
      .child(Text.new(sentence(action)).size("sm").ink("muted"));
  }

  row(one, selected) {
    return entry(one.title || "No summary", selected, (cx) => ((this.chosen = one.key), (this.showDetail = true), cx.notify()), this.badges(one), ...(one.ts ? [note(moment(one.ts))] : []));
  }

  detail(entry) {
    const { is, one, title, why, ts } = entry;
    return ScrollArea.new(`log-${entry.key}`).child(
      Stack.new()
        .inset("lg")
        .spacing("lg")
        .child(Text.new(title || "No summary").size("lg").weight("semibold").wrap())
        .child(this.badges(entry))
        .when(why && why !== title, (el) => el.child(line(why)))
        .child(
          Card.new().children(
            facts([
              ["When", ts ? moment(ts) : ""],
              ["Change", one.change_id ? `#${one.change_id}` : ""],
              ["Of", one.entry],
              ["Goes with", one.linked ? `#${one.linked}` : ""],
              ["Harness", one.harness],
              ["From", one.source],
              ["To", one.dest],
            ]),
          ),
        )
        .when(is === "change", (el) =>
          el.child(
            Row.new()
              .spacing("sm")
              .flex_wrap()
              .when(one.undoable, (el) => el.child(press("log-undo", "Undo", (cx) => ask(cx, { type: "ledger_undo", change_id: one.change_id })).icon("undo-2")))
              .when(ts, (el) =>
                el.child(
                  press("log-since", "Undo since then…", (cx) => {
                    this.since = one;
                    this.confirm.open();
                    cx.notify();
                  }),
                ),
              )
              .when(!one.undoable, (el) => el.child(note("This change cannot be undone by itself."))),
          ),
        )
        .when(is === "adoption", (el) => el.child(Row.new().child(one.restored ? StatusPill.new("neutral", "Restored") : press("log-restore", "Restore the original", (cx) => ask(cx, { type: "adoption_restore", id: one.id })).icon("undo-2")))),
    );
  }

  busy() {
    return this.confirm.is_open();
  }

  overlays() {
    const { ts = 0 } = this.since ?? {};
    return [
      ConfirmModal.new(this.confirm, "Undo eligible changes?", `Undo changes across all projects since ${moment(ts)}, even those hidden by filters. Changes that can’t be undone are skipped. This cannot be redone.`)
        .confirm_label("Undo changes")
        .danger()
        .on_confirm((cx) => ask(cx, { type: "ledger_undo", since_ts: ts }, ({ undone = 0, skipped = [] }) => toast(`${plural(undone, "change")} undone${skipped.length > 0 ? `, ${skipped.length} left as they are` : ""}.`)))
        .on_close((_, cx) => this.atlas.settled(cx)),
    ];
  }
}

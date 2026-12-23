// Activity & Audit: every change Atlas and the agents made to what Deckhand keeps, newest first, with its undo.

import { Badge, Card, ConfirmModal, InputState, ListDetailShell, OverlayState, Row, ScrollArea, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { toast, watch } from "deckhand";
import { ask } from "./ask.js";
import { entry, facts, line, matches, moment, note, plural, press, sentence } from "./words.js";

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
    this.checked = null; // what ledger_check found
    this.confirm = OverlayState.new("modal");
    this.since = null; // the change everything after goes with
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
    const shell = ListDetailShell.new("atlas-log", this.dismissed ? "Dismissed" : "Changes", this.search)
      .count(list.length)
      .list_width(380, 300, 560)
      .action(
        press("log-check", "Check files", (cx) => ask(cx, { type: "ledger_check" }, (said) => void (this.checked = said)))
          .size("sm")
          .variant("ghost")
          .tooltip("Whether every file is as this log says"),
      )
      .action(press("log-tools", "Compare tools", () => this.atlas.leave({ type: "set_left_tab", tab: "inventory", keep_layout: true })).size("sm").variant("ghost").tooltip("Which tools each project has"))
      .when(!this.dismissed, (el) => el.filter(SegmentedControl.new("log-kind", KINDS.map(sentence)).index(this.kind).on_select((kind, cx) => ((this.kind = kind), cx.notify()))))
      .filter(
        press("log-dismissed", `Dismissed · ${(atlas.dismissed_log ?? []).length}`, (cx) => ((this.dismissed = !this.dismissed), cx.notify()))
          .size("sm")
          .selected(this.dismissed),
      )
      .empty_list(this.dismissed ? "Nothing was dismissed" : this.kind || this.search.value() ? "No change matches" : "No changes yet")
      .empty_detail("No change selected");
    for (const one of list) shell.row(this.row(one, one === chosen));
    if (chosen) shell.detail(this.detail(chosen));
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
    return entry(one.title || "No summary", selected, (cx) => ((this.chosen = one.key), cx.notify()), this.badges(one), ...(one.ts ? [note(moment(one.ts))] : []));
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
              .when(one.undoable, (el) => el.child(press("log-undo", "Undo", (cx) => ask(cx, { type: "ledger_undo", change_id: one.change_id })).icon("undo-2")))
              .when(ts, (el) =>
                el.child(
                  press("log-since", "Undo everything since…", (cx) => {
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
      ConfirmModal.new(this.confirm, "Undo everything since then?", `Every change since ${moment(ts)} is undone. This cannot be redone.`)
        .confirm_label("Undo them all")
        .danger()
        .on_confirm((cx) => ask(cx, { type: "ledger_undo", since_ts: ts }, ({ undone = 0, skipped = [] }) => toast(`${plural(undone, "change")} undone${skipped.length > 0 ? `, ${skipped.length} left as they are` : ""}.`)))
        .on_close((_, cx) => this.atlas.settled(cx)),
    ];
  }
}

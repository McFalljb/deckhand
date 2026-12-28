// Activity & Audit: every change Atlas and the agents made to what Deckhand keeps, newest first, with its undo.

import { Badge, Card, ConfirmModal, InputState, OverlayState, Row, ScrollArea, SegmentedControl, Stack, StatusPill, Text } from "deckhand-ui";
import { store, toast } from "deckhand";
import { clash, entry, facts, line, listDetail, matches, moment, note, plural, press, sentence } from "./words.js";

/** @typedef {import("../../lib/protocol.gen.js").LedgerRow} Change */
/** @typedef {import("../../lib/protocol.gen.js").LedgerReply} Changes */
/** @typedef {import("../../lib/protocol.gen.js").AdoptionRow} Adoption */
/** @typedef {import("../../lib/protocol.gen.js").RejectedRow} Rejected */
/** One line of the log: `kind` and `action` are what it is found and shown by. @typedef {{ key: string, at: number, title: string, why?: string, actor: string, kind: string, action: string, change?: Change, adoption?: Adoption, rejected?: Rejected }} Entry */

export const KINDS = ["all", "plugin", "skill", "memory", "prompt", "other"];
/** How many changes are asked for at once. */
const PAGE = 100;
/** A change that is no longer, or not yet, as it was made. @type {Partial<Record<Change["state"], ["neutral" | "warning", string]>>} */
const STATES = { pending: ["warning", "Under way"], reverted: ["neutral", "Undone"], changed_outside: ["warning", "Changed outside Deckhand"] };

/** Who made a change; nobody is known for one that was made past Deckhand. @param {Change["by"]} by */
function actorOf(by) {
  if (!by) return "unknown";
  if (by.kind === "agent") return by.role === "atlas" ? "atlas" : store.getState().views.agents?.[by.agent]?.title || "agent";
  return by.kind.startsWith("user") ? "user" : by.kind === "plugin" ? by.plugin : by.kind;
}

/** Changes and adopted files, or dismissed proposals, as one list. @param {import("./main.js").default["got"]} got @returns {Entry[]} */
export function entries({ changes, adoptions, rejected }, { dismissed = false, kind = "all", query = "" }) {
  const all = dismissed
    ? (rejected?.reply?.rejected ?? []).map((one) => ({ key: one.rejection, at: one.at, title: one.summary, why: one.reason, actor: "", kind: "", action: "dismissed", rejected: one }))
    : [
        ...(changes?.reply?.changes ?? []).map((one) => ({ key: one.change, at: one.at, title: one.summary || `${sentence(one.action)} ${one.path}`, why: one.why, actor: actorOf(one.by), kind: one.kind, action: one.action, change: one })),
        ...(adoptions?.reply?.backups ?? []).map((one) => ({ key: one.backup, at: one.at, title: `Adopted ${one.name}`, why: "", actor: one.harness, kind: one.kind, action: one.restored ? "restored" : "adopted", adoption: one })),
      ];
  const fits = (/** @type {Entry} */ one) => kind === "all" || one.kind === kind || (kind === "other" && !KINDS.includes(one.kind));
  const said = (/** @type {Entry} */ one) => [one.title, one.why, one.actor, one.kind, one.action, one.rejected?.target, one.change?.path, ...(one.change?.paths ?? [])];
  return all.filter((/** @type {Entry} */ one) => (dismissed || fits(one)) && matches(query, ...said(one))).sort((a, b) => b.at - a.at);
}

export class Log {
  /** @param {import("./main.js").default} atlas */
  constructor(atlas) {
    this.atlas = atlas;
    this.search = InputState.new("Search the log");
    this.search.on("change", (_, cx) => cx.notify());
    this.kind = 0;
    this.dismissed = false;
    this.chosen = "";
    this.showDetail = false;
    /** What the check of the files found. @type {import("../../lib/protocol.gen.js").LedgerCheckReply | null} */
    this.checked = null;
    this.confirm = OverlayState.new("modal");
    this.since = 0; // the starting point for a bulk undo
  }

  hidden() {
    this.checked = null;
  }

  /** All of its lists again, as far back as they were read. */
  read(cx) {
    const { got } = this.atlas;
    this.atlas.read(cx, "changes", { type: "ledger.list", limit: Math.max(PAGE, got.changes?.reply?.changes.length ?? 0) });
    this.atlas.read(cx, "adoptions", { type: "library.adoptions" });
    this.atlas.read(cx, "rejected", { type: "proposal.rejected" });
  }

  older(cx, after) {
    this.atlas.read(cx, "changes", { type: "ledger.list", after, limit: PAGE }, (/** @type {Changes} */ more, /** @type {Changes} */ before) => ({ ...more, changes: [...before.changes, ...more.changes] }));
    cx.notify();
  }

  check(cx) {
    const { turn } = this.atlas;
    this.atlas.send(cx, { type: "ledger.check" }, "log-check", (said) => void (turn === this.atlas.turn && (this.checked = said)));
  }

  render() {
    const { changes, adoptions, rejected } = this.atlas.got;
    const list = entries(this.atlas.got, { dismissed: this.dismissed, kind: KINDS[this.kind], query: this.search.value() });
    const chosen = list.find((one) => one.key === this.chosen) ?? list[0];
    const problems = [...new Set((this.dismissed ? [rejected?.problem] : [changes?.problem, changes?.reply?.unreadable, adoptions?.problem]).filter(Boolean))];
    const unreadable = this.dismissed ? Boolean(rejected?.problem) : Boolean(changes?.problem || changes?.reply?.unreadable || adoptions?.problem);
    const unread = this.dismissed ? !rejected?.reply : !changes?.reply || !adoptions?.reply;
    const empty = unreadable ? "Could not be read" : unread ? "Not read yet" : this.dismissed ? (this.search.value() ? "No proposal matches" : "Nothing was dismissed") : this.kind || this.search.value() ? "No change matches" : "No changes yet";
    const { after } = changes?.reply ?? {};
    const actions = [
      press("log-check", "Check files", (cx) => this.check(cx)).size("sm").variant("ghost").tooltip("Whether every file is as this log says").disabled(this.atlas.sending.has("log-check") || !this.atlas.can("ledger.check")),
      press("log-tools", "Compare tools", () => this.atlas.leave({ type: "view.focus", widget: "settings_tools" })).size("sm").variant("ghost").tooltip("Compare projects in Settings → Tool Library").disabled(!this.atlas.can("view.focus")),
    ];
    const filters = [];
    if (!this.dismissed) filters.push(SegmentedControl.new("log-kind", KINDS.map(sentence)).index(this.kind).on_select((kind, cx) => ((this.kind = kind), cx.notify())));
    filters.push(press("log-dismissed", rejected?.reply ? `Dismissed · ${rejected.reply.rejected.length}` : "Dismissed", (cx) => ((this.dismissed = !this.dismissed), cx.notify())).size("sm").selected(this.dismissed));
    const rows = list.map((one) => this.row(one, one === chosen));
    if (after && !this.dismissed) rows.push(Row.new().inset("sm").child(press("log-older", "Load older changes", (cx) => this.older(cx, after)).size("sm").disabled(changes.asked > 0 || !this.atlas.can("ledger.list"))));
    const shell = listDetail(this, {
      id: "log", title: this.dismissed ? "Dismissed" : "Changes", count: list.length, width: 380, min: 320, max: 560, actions, filters, rows, empty,
      back: "Back to activity", selected: chosen?.key === this.chosen, detail: chosen ? () => this.detail(chosen) : null,
    });
    return Stack.new()
      .size_full()
      .spacing("none")
      .when(problems.length > 0, (el) => el.child(Row.new().inset("lg", "sm").child(line(problems.join(" · "), "danger"))))
      .when(changes?.reply?.recovered, (el) => el.child(Row.new().inset("lg", "sm").child(line(changes.reply.recovered, "warning"))))
      .when(this.checked, (el) => el.child(this.verdict(this.checked)))
      .child(Stack.new().flex_1().min_h_0().child(shell));
  }

  /** @param {import("../../lib/protocol.gen.js").LedgerCheckReply} said */
  verdict({ checked, changed_outside: odd, unreadable = [] }) {
    return Row.new()
      .inset("lg", "sm")
      .justify("between")
      .flex_wrap()
      .child(
        Stack.new()
          .spacing("xxs")
          .child(odd.length === 0 ? line(`${plural(checked, "file")} checked: all are as the log says.`, unreadable.length > 0 ? "secondary" : "success") : line(`Changed outside Deckhand: ${odd.map((one) => `${one.path}${one.now ? "" : " (missing)"}`).join(", ")}`, "warning"))
          .when(unreadable.length > 0, (el) => el.child(line(`Could not be read: ${unreadable.join(", ")}`, "warning"))),
      )
      .child(press("log-verdict", "OK", (cx) => ((this.checked = null), cx.notify())).size("sm"));
  }

  /** @param {Entry} one */
  badges({ actor, kind, action, change }) {
    const state = STATES[change?.state];
    return Row.new()
      .spacing("xs")
      .when(actor, (el) => el.child(Badge.new(actor).tone(actor === "user" ? "neutral" : "accent")))
      .when(kind, (el) => el.child(Badge.new(kind)))
      .child(Text.new(sentence(action)).size("sm").ink("muted"))
      .when(state, (el) => el.child(StatusPill.new(...state)));
  }

  /** @param {Entry} one */
  row(one, selected) {
    return entry(one.title || "No summary", selected, (cx) => ((this.chosen = one.key), (this.showDetail = true), cx.notify()), this.badges(one), note(moment(one.at)));
  }

  /** @param {Entry} entry */
  detail(entry) {
    const { title, why, at, change, adoption, rejected } = entry;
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
              ["When", moment(at)],
              ["Change", change?.change],
              ["Of", change?.paths?.join("\n") || change?.path || rejected?.target],
              ["Goes with", change?.undone_with?.join(", ")],
              ["Harness", adoption?.harness],
              ["From", adoption?.source],
              ["To", adoption?.to],
            ]),
          ),
        )
        .child(Row.new().spacing("sm").flex_wrap().children(change ? this.undoes(change) : [adoption ? this.restores(adoption) : this.allows(rejected)])),
    );
  }

  /** @param {Change} one */
  undoes({ change, at, undoable, state }) {
    const since = (cx) => {
      this.since = at;
      this.confirm.open();
      cx.notify();
    };
    return [
      undoable ? this.atlas.act("log-undo", "Undo", { type: "ledger.undo", what: { kind: "change", change } }, clash).icon("undo-2") : null,
      press("log-since", "Undo since then…", since).disabled(this.atlas.sending.has("log-since") || !this.atlas.can("ledger.undo")),
      undoable || state === "reverted" ? null : note("This change cannot be undone by itself."),
    ].filter(Boolean);
  }

  /** @param {Adoption} one */
  restores({ backup, restored }) {
    return restored ? StatusPill.new("neutral", "Restored") : this.atlas.act("log-restore", "Restore the original", { type: "library.adoption_restore", backup }).icon("undo-2");
  }

  /** What was turned down for good can be proposed again. @param {Rejected} one */
  allows({ rejection }) {
    return this.atlas.act("log-allow", "Allow it again", { type: "proposal.restore", rejection }, (_, cx) => this.read(cx)).tooltip("Agents may propose this again. Nothing is changed now");
  }

  busy() {
    return this.confirm.is_open();
  }

  overlays() {
    const { since } = this;
    return [
      ConfirmModal.new(this.confirm, "Undo eligible changes?", `Undo changes across all projects since ${moment(since)}, even those hidden by filters. Changes that can’t be undone are skipped. This cannot be redone.`)
        .confirm_label("Undo changes")
        .danger()
        .on_confirm((cx) =>
          this.atlas.send(cx, { type: "ledger.undo", what: { kind: "since", since } }, "log-since", (reply) => {
            const [undone, skipped] = [reply.undone.length, reply.skipped];
            if (!clash(reply)) toast(`${plural(undone, "change")} undone${skipped.length > 0 ? `, ${skipped.length} left as they are` : ""}.`);
          }),
        )
        .on_close((_, cx) => this.atlas.settled(cx)),
    ];
  }
}

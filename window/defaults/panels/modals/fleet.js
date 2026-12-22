// The Fleet: every open session of this Mac and the machines it is linked to, by how much it needs the user.

import { Badge, Button, EmptyState, FormModal, IconButton, OverlayState, Row, ScrollArea, Section, Stack, StatusPill } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { count, inner, send } from "../sidebar/act.js";
import { markUnread } from "../sidebar/menus.js";
import { ago, harness, isWaiting, isWorking, machineTone, placesOf, ranked, titleOf } from "../sidebar/model.js";
import { focusOn, note, sessionRow, words } from "./parts.js";

/** The groups in their order: a name, its tone, and what one session and more of them are called in the summary. @type {[string, string, import("./parts.js").Tone, string, string][]} */
const GROUPS = [
  ["needs", "Needs you", "info", "needs you", "need you"],
  ["waiting", "Waiting", "warning", "waiting", "waiting"],
  ["errors", "Errors", "danger", "error", "errors"],
  ["working", "Working", "success", "working", "working"],
  ["idle", "Idle", "neutral", "idle", "idle"],
];

/** Which group a session is in: it waits, failed, asked or finished, works, or does nothing. One that is out of reach is idle. */
export const groupOf = (s, online = true) =>
  !online ? "idle" : isWaiting(s) ? "waiting" : s.error ? "errors" : s.question || s.unseen ? "needs" : isWorking(s) ? "working" : "idle";

export class Fleet {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.state = watch(
      host.whileOpen("fleet", ({ sessions, workspaces, attention }) => ({
        open: sessions.open, current: sessions.current, items: workspaces.items, docks: workspaces.docks, enabled: workspaces.machines_enabled, machines: workspaces.machines, host: workspaces.host, needing: attention?.needing_you ?? 0,
      })),
      shallow,
    );
  }

  go(request) {
    this.host.leave("fleet", () => void send(request));
  }

  draw() {
    const { open = [], current, items, docks, enabled, machines = [], host, needing } = this.state.value;
    const linked = new Map(enabled ? machines.map((one) => [one.no, one]) : []);
    const places = placesOf(items, docks);
    const online = (s) => !s.machine || linked.get(s.machine)?.status === "online";
    const sessions = ranked(open.filter((s) => !s.home && (!s.machine || linked.has(s.machine))), "attention");
    const groups = GROUPS.map(([key, title, tone, ...called]) => ({ title, tone, called, rows: sessions.filter((s) => groupOf(s, online(s)) === key) })).filter(({ rows }) => rows.length > 0);
    const row = (s) =>
      sessionRow(
        s,
        {
          about: words(places.get(s.project)?.name ?? "Chats", harness(s)[1], linked.size > 0 && (linked.get(s.machine)?.name ?? (host || "this Mac")), ago(s.shown_at)),
          verb: "Go to", online: online(s), selected: s.id === current, go: () => this.go(focusOn(s.id)),
        },
        ...(s.unseen ? [IconButton.new(`fleet-read-${s.id}`, "check", `Mark ${titleOf(s)} as read`).size("sm").on_click(inner(() => markUnread(s, false)))] : []),
      );
    return FormModal.new(this.modal, "Fleet")
      .description("Every open session, on this Mac and your other machines.")
      .width(920)
      .submit_label("Next needing you")
      .submit_disabled(needing === 0)
      .on_submit(() => this.go({ type: "next_needing_you" }))
      .footer_action(note(needing === 0 ? "Nothing needs you" : ""))
      .child(
        Stack.new()
          .h(560)
          .spacing("md")
          .child(
            Row.new()
              .flex_none()
              .flex_wrap()
              .spacing("sm")
              .children(groups.map(({ tone, called, rows }) => Badge.new(count(rows.length, called[0], called[1])).tone(tone)))
              .children([...linked.values()].map((one) => StatusPill.new(machineTone(one), words(one.name, one.label || one.status))))
              .child(Stack.new().flex_1())
              .child(Button.new("fleet-read-all").label("Mark all read").size("sm").variant("ghost").disabled(!sessions.some((s) => s.unseen)).on_click(() => void send({ type: "mark_all_read" }))),
          )
          .child(
            ScrollArea.new("fleet-list").child(
              Stack.new()
                .spacing("lg")
                .children(groups.map(({ title, rows }) => Section.new(title).count(rows.length).spacing("xxs").children(rows.map(row))))
                .when(groups.length === 0, (list) => list.child(Stack.new().h(300).flex_none().child(EmptyState.new("No open sessions").icon("layout-dashboard").description("What you start is listed here, on every machine.")))),
            ),
          ),
      );
  }
}

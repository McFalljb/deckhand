// The Fleet: every open session of this Mac and the machines it is linked to, by how much it needs the user.

import { Badge, Button, IconButton, OverlayState, Stack, StatusPill } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { count, inner, send } from "../sidebar/act.js";
import { markUnread } from "../sidebar/menus.js";
import { ago, harness, isWaiting, isWorking, machineTone, placesOf, ranked, sessionKey, titleOf } from "../sidebar/model.js";
import { body, empty, frame, group, header, page, toolbar } from "./chrome.js";
import { focusOn, sessionRow, words } from "./parts.js";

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

  draw(cx) {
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
          about: words(s.unseen && s.done && "Unread", places.get(s.project)?.name ?? "Chats", harness(s)[1], linked.size > 0 && (linked.get(s.machine)?.name ?? (host || "this Mac")), ago(s.shown_at)),
          verb: "Go to", online: online(s), selected: s.id === current, go: () => this.go(focusOn(s.id)),
        },
        ...(s.unseen ? [IconButton.new(`fleet-read-${sessionKey(s)}`, "check", `Mark ${titleOf(s)} as read`).size("sm").on_click(inner(() => markUnread(s, false)))] : []),
      );
    const next = () => this.go({ type: "next_needing_you" });
    return frame(this.modal, "Fleet", "report")
      .submit_disabled(needing === 0)
      .on_submit(next)
      .child(
        page(
          cx,
          header(cx,
            { id: "fleet", icon: "layout-dashboard", title: "Fleet", about: needing === 0 ? "Nothing needs you." : "All machines", count: sessions.length, close: () => this.host.end("fleet") },
            Button.new("fleet-read-all").label("Mark all read").variant("ghost").disabled(!sessions.some((s) => s.unseen)).on_click(() => void send({ type: "mark_all_read" })),
            Button.new("fleet-next").label("Next needing you").icon("arrow-right").variant("primary").disabled(needing === 0).on_click(next),
          ),
          (groups.length > 0 || linked.size > 0) &&
            toolbar(
              groups.map(({ tone, called, rows }) => Badge.new(count(rows.length, called[0], called[1])).tone(tone)),
              Stack.new().flex_1(),
              [...linked.values()].map((one) => StatusPill.new(machineTone(one), words(one.name, one.label || one.status))),
            ),
          body("fleet-list", [
            groups.map(({ title, rows }) => group(title, rows.length, rows.map(row))),
            groups.length === 0 && empty("layout-dashboard", "No open sessions", "Start a session on this Mac or a connected machine to track it here."),
          ]),
        ),
      );
  }
}

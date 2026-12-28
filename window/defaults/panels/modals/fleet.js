// The Fleet: every open session of this Mac and the machines it is linked to, by how much it needs the user.

import { Badge, Button, IconButton, OverlayState, Stack, StatusPill } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { plural } from "../../lib/words.js";
import { body, empty, frame, group, header, page, toolbar } from "./chrome.js";
import { about, byUse, inRow, isAtlas, machineIn, machineOf, may, online, runsIn, send, sessionRow, shows, since, titleOf, unread, words } from "./parts.js";

/** @typedef {import("./parts.js").SessionRow} SessionRow */
/** @typedef {import("./parts.js").Tone} Tone */

/** The groups in their order: a name, its tone, and what one session and more of them are called in the summary. @type {[string, string, Tone, string, string][]} */
const GROUPS = [
  ["needs", "Needs you", "info", "needs you", "need you"],
  ["waiting", "Waiting", "warning", "waiting", "waiting"],
  ["errors", "Errors", "danger", "error", "errors"],
  ["working", "Working", "success", "working", "working"],
  ["idle", "Idle", "neutral", "idle", "idle"],
];
/** How a machine is. @type {{ [state in import("../../lib/protocol.gen.js").MachineState]?: [Tone, string] }} */
const STATES = {
  online: ["success", "Online"], connecting: ["info", "Connecting"], reconnecting: ["info", "Reconnecting"], updating: ["info", "Updating"], offline: ["neutral", "Offline"], stale: ["warning", "Not answering"],
  needs_login: ["warning", "Needs you to log in"], needs_update: ["warning", "Needs an update"], not_installed: ["warning", "Not installed"], refused: ["danger", "Refused"], unsupported: ["danger", "Not supported"],
};
const read = shows("sessions", "tabs", "agents", "tools", "start", "atlas", "projects", "workspaces", "settings", "attention", "desk", "actions");

/** Which group a session is in, by its mark. One that is out of reach is idle. @param {Pick<SessionRow, "mark" | "unseen">} s */
export function groupOf({ mark, unseen }, reached = true) {
  if (!reached) return "idle";
  if (mark === "waiting") return "waiting";
  if (mark === "error") return "errors";
  return mark === "question" || mark === "unseen" || unseen ? "needs" : mark === "working" ? "working" : "idle";
}

export class Fleet {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    /** @type {{ readonly value: ReturnType<typeof read> }} */
    this.state = watch(host.whileOpen("fleet", read), shallow);
  }

  /** @param {import("../../lib/store.js").PanelCommand} request */
  go(request) {
    this.host.leave("fleet", () => void send(request));
  }

  row(/** @type {SessionRow} */ s, linked) {
    const v = this.state.value;
    const { session } = s;
    const where = linked && (machineIn(v, session)?.name ?? (v.workspaces.here.name || "this Mac"));
    return sessionRow(
      v,
      s,
      { about: words(s.unseen && s.mark !== "quiet" && s.mark !== "unseen" && "Unread", s.project ? v.projects?.[s.project]?.name : s.main && "Chats", runsIn(v, s)[1], where, since(s.used)), verb: "Go to", off: v.offline, selected: session === v.desk?.session, go: () => this.go({ type: "session.focus", session }) },
      s.unseen && IconButton.new(`fleet-read-${session}`, "check", `Mark ${titleOf(s)} as read`).size("sm").disabled(!may(v, "session.mark_unread")).on_click(inRow(() => void send({ type: "session.mark_unread", session, unread: false }))),
    );
  }

  draw(cx) {
    const v = this.state.value;
    const machines = v.settings?.machines_on === false ? [] : (v.workspaces?.machines ?? []);
    // the core has the order in which they need the user; then the last used first
    const place = new Map(v.attention?.rows.map((row, i) => /** @type {const} */ ([row.session, i])).reverse());
    const all = byUse(Object.values(v.sessions ?? {}).filter((s) => !isAtlas(v, s) && (!machineOf(s.session) || machines.some((one) => one.machine === machineOf(s.session)))));
    const sessions = all.toSorted((a, b) => (place.get(a.session) ?? Infinity) - (place.get(b.session) ?? Infinity) || 0);
    const groups = GROUPS.map(([key, title, tone, ...called]) => ({ title, tone, called, rows: sessions.filter((s) => groupOf(s, online(v, s.session)) === key) })).filter(({ rows }) => rows.length > 0);
    const needing = v.attention?.rows.some((row) => row.session) === true;
    const able = needing && may(v, "session.next_needing_you");
    const next = () => this.go({ type: "session.next_needing_you" });
    return frame(this.modal, "Fleet", "report")
      .submit_disabled(!able)
      .on_submit(next)
      .child(
        page(
          cx,
          header(cx,
            { id: "fleet", icon: "layout-dashboard", title: "Fleet", about: about(v.offline, v.attention && !needing ? "Nothing needs you." : "All machines"), count: sessions.length, close: () => this.host.end("fleet") },
            Button.new("fleet-read-all").label("Mark all read").variant("ghost").disabled(!may(v, "session.mark_all_read") || !sessions.some((s) => s.unseen)).on_click(() => void send({ type: "session.mark_all_read" })),
            Button.new("fleet-next").label("Next needing you").icon("arrow-right").variant("primary").disabled(!able).on_click(next),
          ),
          (groups.length > 0 || machines.length > 0) &&
            toolbar(
              groups.map(({ tone, called, rows }) => Badge.new(plural(rows.length, called[0], called[1])).tone(tone)),
              Stack.new().flex_1(),
              machines.map(({ name, state }) => StatusPill.new((STATES[state] ?? ["neutral"])[0], words(name, STATES[state]?.[1] ?? state))),
            ),
          body("fleet-list", [
            groups.map(({ title, rows }) => group(title, rows.length, rows.map((s) => this.row(s, machines.length > 0)))),
            !v.sessions && unread("layout-dashboard"),
            v.sessions && groups.length === 0 && empty("layout-dashboard", "No open sessions", "Start a session on this Mac or a connected machine to track it here."),
          ]),
        ),
      );
  }
}

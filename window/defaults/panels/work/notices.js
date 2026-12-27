// What the work area says over its panes: that the session's machine is away, what changed for the harnesses since their agents
// started, messages and comments that wait, and what is wrong with the agent in front. Nothing while there is nothing.

import { Button, Stack } from "deckhand-ui";
import { run, setUi, toast, watch } from "deckhand";
import { clock } from "../inspector/model.js";
import { waitsOf } from "../modals/notifications.js";
import { shallow } from "../../lib/store.js";
import { plural } from "../../lib/words.js";
import { Comments } from "./comments.js";
import { act, line, note } from "./line.js";
import { isAway, offersOf, putOffOf, restartOf, sameRows, sessionOf, stepOf, withModel } from "./model.js";

/** @import { AgentNeed, Banner, HarnessId, HeldWhy, MachineState } from "../../lib/protocol.gen.js" */
/** @import { Session, Tab } from "./model.js" */

/** How another machine is, and what brings it back: asking it again, or its own window. @type {Partial<Record<MachineState, [string, "again" | "machines" | ""]>>} */
const AWAY = {
  connecting: ["connecting…", ""],
  reconnecting: ["connecting again…", ""],
  updating: ["it gets a newer Deckhand…", ""],
  offline: ["offline", "again"],
  stale: ["not heard of for a while", "again"],
  refused: ["it refused this Mac", "machines"],
  needs_login: ["it needs you to sign in", "machines"],
  needs_update: ["its Deckhand is too old", "machines"],
  not_installed: ["it has no Deckhand", "machines"],
  unsupported: ["Deckhand does not run there", "machines"],
};
/** What the user's *Send now* passes over: what they typed, and that nobody knows whether it is there. @type {(HeldWhy | undefined)[]} */
const SENDS = [undefined, "user_typing", "maybe_there"];
/** Where the settings of a harness are. @param {string} harness */
const settingsOf = (harness) => `settings:${harness === "antigravity" ? "agy" : harness}_status`;
const RESUMES = "Each goes on with its conversation, once it is idle.";

export class Notices {
  /** In the view's `init`: what it watches ends with the view. @param {import("gpui-kit").Context} cx one that is good across an `await` */
  constructor(cx) {
    this.offers = watch(offersOf, sameRows);
    this.putOff = watch(putOffOf);
    /** Files whose unsaved text the core kept when it ended. */
    this.recoverable = watch((s) => Object.keys(s.views.recoverable ?? {}).length);
    /** What waits for the agent in front, as the notifications have it. */
    this.waits = watch((s) => {
      const { tabs, agents, sessions, tools, start, atlas, projects, actions, notifications } = s.views;
      const front = tabs?.[sessionOf(s)?.front];
      return front?.shows.kind === "agent" ? waitsOf({ offline: false, tabs: { [front.tab]: front }, agents, sessions, tools, start, atlas, projects, actions, notifications }) : [];
    }, sameRows);
    /** How the program is installed anew that is too old, by its harness. */
    this.installs = watch((s) => Object.fromEntries((s.views.start?.everywhere ?? []).filter((one) => one.install).map((one) => [one.harness, one.install.command])), shallow);
    this.later = 0; // so many of the files were put off here
    this.details = ""; // the notice whose details are shown
    this.comments = new Comments(cx);
  }

  /** @param {Session | null} session @param {Tab | undefined} tab the tab in front */
  render(session, tab) {
    const rows = [
      ...(session ? this.elsewhere(session) : []),
      ...this.recovered(),
      ...this.offers.value.flatMap((offer) => this.offer(offer)),
      ...(tab?.agent ? [...this.ended(tab), ...this.needs(tab), ...this.banner(tab), ...this.waiting(tab)] : []),
      ...(session ? this.comments.render(session, tab) : []),
    ];
    return rows.length > 0 ? Stack.new().flex_none().spacing("xs").inset("md", "xs").children(rows) : null;
  }

  /** @param {Session} session */
  elsewhere(session) {
    if (!isAway(session)) return [];
    const [how, back] = AWAY[session.state] ?? ["not connected", ""];
    return [
      line(`On ${session.machine || "another machine"} · ${how}`, "warning")
        .when(back === "again", (row) => row.child(act("machine-again", "Reconnect", { type: "machine.connect", machine: session.remote })))
        // (what installs it, or pairs it again, is asked there)
        .when(back === "machines", (row) => row.child(Button.new("machine-show").label("Show machines").size("sm").on_click(() => setUi({ machines_open: true })))),
    ];
  }

  /** Unsaved text from before the core ended. Each file's editor says what can be done with its own. */
  recovered() {
    const count = this.recoverable.value;
    if (count === 0 || count === this.later) return [];
    const put = (_, cx) => {
      this.later = count;
      cx.notify();
    };
    return [
      line(`Deckhand kept unsaved text of ${plural(count, "file")} when it stopped.`)
        .child(Button.new("recovered-later").label("Later").size("sm").variant("ghost").tooltip("Hide this. Show recovered files is in the palette").on_click(put))
        .child(Button.new("recovered-show").label(count === 1 ? "Open the file" : "Open the files").size("sm").on_click(() => run("recovered_files"))),
    ];
  }

  // ---- what changed for the harnesses ----

  /** @param {ReturnType<typeof offersOf>[number]} offer */
  offer({ key, harness, offer, message, reload, restart, details }) {
    const open = this.details === key;
    const which = /** @type {const} */ ({ kind: "changed", harness, offer });
    return [
      line(message)
        .child(
          Button.new(`${key}-details`)
            .label(open ? "Hide details" : "Details")
            .tooltip("What changed, and what each agent does")
            .size("sm")
            .variant("ghost")
            .on_click((_, cx) => {
              this.details = open ? "" : key;
              cx.notify();
            }),
        )
        .child(act(`${key}-later`, "Later", { type: "agent.reload_later", harness, offer }).variant("ghost").tooltip("Hide this until the next change"))
        .when(reload > 0, (row) => row.child(act(`${key}-reload`, `Reload ${reload}`, { type: "agent.reload", which })))
        .when(restart > 0, (row) => row.child(act(`${key}-restart`, `Restart ${reload + restart}`, { type: "agent.restart", which }).tooltip(RESUMES))),
      ...(open ? [Stack.new().inset("sm", "none").children([...(restart > 0 ? [RESUMES] : []), ...details.split("\n")].map((text) => note(text)))] : []),
    ];
  }

  /** What the agent in front needs itself, unless the bar over it is about this one alone or the user put that off. @param {Tab} tab */
  needs({ id, agent, harness, name, shows }) {
    if (shows.kind !== "agent") return [];
    const off = this.putOff.value.split(" ");
    const isSaid = (/** @type {AgentNeed} */ { offer }) => this.offers.value.some((one) => one.only === id && one.offer === offer) || off.includes(`${harness}-${offer}`);
    const all = (shows.needs ?? []).filter((need) => !isSaid(need));
    const open = all.filter((need) => need.state === "open");
    const restart = open.some((need) => need.restart);
    const which = /** @type {const} */ ({ kind: "one", agent });
    return [
      ...(open.length > 0 ? [line(`What ${name} reads at its start changed.`).child(act("tab-reload", restart ? "Restart this tab" : "Reload this tab", restart ? { type: "agent.restart", which } : { type: "agent.reload", which }))] : []),
      ...all.filter((need) => need.state !== "open").slice(0, 1).map((need) => line(`${name} ${stepOf(need)}.`)),
    ];
  }

  // ---- the agent in front ----

  /** Why its program is gone, and how it starts again. @param {Tab} tab */
  ended(tab) {
    if (!tab.ended) return [];
    return [line(`${tab.ended}.`, "warning").child(act("exit-restart", "Restart", restartOf(tab).command)).when(tab.picks_model, (row) => row.child(act("exit-restart-model", "Restart with model…", withModel(tab)).variant("ghost")))];
  }

  /** What is wrong with it, in the core's words. @param {Tab} tab */
  banner({ agent, harness, shows }) {
    const banner = shows.kind === "agent" ? shows.banner : undefined;
    if (!banner) return [];
    const install = banner.kind === "too_old" ? this.installs.value[harness] : "";
    const until = banner.kind === "quota" && banner.until ? ` It goes on at ${clock(banner.until)}.` : "";
    return [
      line(banner.text + until, "warning")
        .when(banner.kind === "not_started", (row) => row.child(act("warning-start", "Try again", { type: "agent.resume", what: { kind: "agent", agent } })))
        .when(Boolean(install), (row) =>
          row.child(
            Button.new("warning-copy").label("Copy update command").tooltip(install).size("sm").on_click((_, cx) => {
              cx.write_to_clipboard(install);
              toast("Copied: paste it in a shell tab", "success");
            }),
          ),
        )
        .when(banner.kind === "silent" || banner.kind === "signed_out", (row) => row.child(act("warning-settings", "Show settings", { type: "view.focus", widget: settingsOf(harness) })))
        .when(banner.revision !== undefined, (row) => row.child(act("warning-dismiss", "Dismiss", { type: "agent.dismiss_banner", agent, kind: banner.kind, revision: banner.revision }).variant("ghost"))),
    ];
  }

  /** Messages of other agents to it, and texts that wait for it to be ready. Of the first the core never shows what they say. @param {Tab} tab */
  waiting({ agent, muted }) {
    return this.waits.value.map((one) => {
      const { mail, title, about, awaiting } = one;
      if (!mail) {
        const { why, count, revision } = /** @type {{ why?: HeldWhy, count: number, revision?: number }} */ (one);
        const able = SENDS.includes(why);
        const held = (/** @type {"send_first" | "drop_all"} */ action) => /** @type {const} */ ({ type: "agent.held", agent, action, revision }); // of the list as it is shown
        return line(`Waiting: ${about}`)
          .child(act("held-send", "Send now", held("send_first"), !able).tooltip(!able ? "Not yet: it can't take it now" : why === "maybe_there" ? "It is typed once more, also if it is there already" : "Without waiting for what is typed in its tab"))
          .child(act("held-drop", count > 1 ? `Drop all ${count}` : "Drop", held("drop_all")).variant("ghost"));
      }
      return line(`${title} · ${about} · ${awaiting ? "Awaiting approval" : "Queued"}`, awaiting ? "warning" : "secondary")
        .when(awaiting, (row) =>
          row.child(act(`peer-approve-${mail}`, "Approve", { type: "agent.mail_approve", mail }, muted).variant("primary").tooltip(muted ? "Unmute this tab before approving" : "The agent gets it once it is ready")),
        )
        .child(act(`peer-drop-${mail}`, "Drop", { type: "agent.mail_drop", mail }).variant("ghost"));
    });
  }
}

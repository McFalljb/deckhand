// What the dialogs share: what they read of the core and send to it, how they write a number, and a row for a session.

import { Icon, StatusPill, Text } from "deckhand-ui";
import { command, store, toast } from "deckhand";
import { ago, harnessIcon } from "../../lib/words.js";
import { went, whyNot } from "../settings/model.js";
import { Prompt } from "../sidebar/dialogs.js";
import { empty, row } from "./chrome.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelViews} Views */
/** @typedef {import("../../lib/protocol.gen.js").SessionRow} SessionRow */
/** @typedef {import("../../lib/protocol.gen.js").ConversationRow} ConversationRow */
/** @typedef {import("../../lib/protocol.gen.js").ProjectRow} ProjectRow */
/** @typedef {import("../../lib/protocol.gen.js").StartRow} StartRow */
/** @typedef {import("gpui-kit").Context} Context */
/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */
/** @typedef {"accent" | "info" | "success" | "link" | "primary" | "secondary" | "muted"} Ink */

export const note = (text) => Text.new(text).size("sm").ink("muted");

/** What there is of these, in one line. */
export const words = (...parts) => parts.filter(Boolean).join(" · ");

export { amount } from "../../lib/words.js";
export const money = (n = 0) => `$${n.toFixed(2)}`;
/** How long ago one of the core's times is, which are in milliseconds. */
export const since = (at = 0) => ago(at / 1000);

// ---- what the core shows, and what is sent ----

/** Without a word of the link there is one: the window says it when that changes. @param {State} s */
export const isOffline = ({ ui }) => (/** @type {{ state: string } | undefined} */ (ui.core)?.state ?? "connected") !== "connected";

/** These of the core's views, as a page draws them. `offline`: they are the last ones, and nothing can be sent. @template {keyof Views} N @param {N[]} names @returns {(s: State) => { offline: boolean } & Pick<Views, N>} */
export const shows = (...names) => (s) => /** @type {{ offline: boolean } & Pick<Views, N>} */ ({ offline: isOffline(s), ...Object.fromEntries(names.map((name) => [name, s.views[name]])) });

/** Whether this window may send it now. @param {{ offline: boolean } & Pick<Views, "actions">} v @param {import("../../lib/store.js").PanelCommandName} type */
export const may = ({ offline, actions }, type) => !offline && (!actions || actions.can.includes(type));

/** What a bar says of its dialog: without a link, that. */
export const about = (offline, text) => (offline ? "Not connected: this is how it was." : text);

/** Empty isn't unknown: what there is before the core said anything of it. */
export const unread = (icon) => empty(icon, "Not read yet", "It is listed here as soon as Deckhand has it.");

/**
 * Sends a command, and says why it wasn't done. What the user has to agree to first Deckhand asks itself.
 * A handler that calls this answers nothing (`void`): the window refuses a promise from one.
 * @template {import("../../lib/store.js").PanelCommandName} T
 * @param {import("../../lib/store.js").PanelCommand<T>} request
 */
export async function send(request) {
  const ended = await command(request);
  if (ended.end === "refused" && ended.refusal.code === "still_running" && ended.refusal.detail?.kind === "held" && ended.refusal.detail.tab) {
    void command({ type: "tab.focus", tab: ended.refusal.detail.tab });
  }
  const why = whyNot(ended);
  if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
  return ended;
}

/** The sidebar's one field, for a command of the new core's. What is refused stays, with the reason under it. (With the sidebar on the new core, T5, its own does this.) */
export class Ask extends Prompt {
  submit(/** @type {Context | import("gpui-kit").AsyncContext} */ cx, text = this.field.value().trim()) {
    const [{ question }, typed] = [this, this.field.value()];
    if (!question || this.sending || (!text && !question.blank)) return;
    const req = /** @type {import("../../lib/store.js").PanelCommand | string} */ (question.make(text));
    if (typeof req === "string") return (this.problem = req), cx.notify(); // what is wrong with it
    const s = store.getState();
    if (!may({ offline: isOffline(s), actions: s.views.actions }, req.type)) {
      this.problem = isOffline(s) ? "Not connected." : "Not allowed right now.";
      cx.notify();
      return;
    }
    this.sending = true;
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await command(req);
      const why = whyNot(ended);
      if (this.question !== question) return void (why && toast(why, "danger")); // it was left, and may ask for something else by now
      this.sending = false;
      if (!went(ended)) {
        if (this.field.value() === typed) this.problem = why;
        else if (why) toast(why, ended.end === "unknown" ? "warning" : "danger");
      } else if (this.field.value() === typed) {
        this.modal.commit(); // (what was typed since is still to be sent)
        question.then?.();
      }
      cx.notify();
    });
  }
}

// ---- machines, harnesses and how a thing is ----

/** An id of another machine's says which: `prj_3@00000000000000a2`; "" for this one. @param {string} id */
export const machineOf = (id) => id.split("@")[1] ?? "";
/** @param {Pick<Views, "workspaces">} v @param {string} id */
export const machineIn = ({ workspaces }, id) => workspaces?.machines.find((one) => one.machine === machineOf(id));
/** Whether what has this id can be reached. @param {Pick<Views, "workspaces">} v @param {string} id */
export const online = (v, id) => !machineOf(id) || machineIn(v, id)?.state === "online";

/** The dot of a tab, a session or a project in words. @type {Record<import("../../lib/protocol.gen.js").Mark, [Tone, string]>} */
const MARKS = { waiting: ["warning", "Waiting"], error: ["danger", "Error"], unseen: ["accent", "Unread"], question: ["info", "Question"], working: ["success", "Running"], exited: ["neutral", "Exited"], quiet: ["neutral", "Idle"] };
/** @param {{ mark: import("../../lib/protocol.gen.js").Mark, unseen: boolean }} one @returns {[Tone, string]} */
export const statusOf = ({ mark, unseen }, reached = true) => (!reached ? ["neutral", "Offline"] : MARKS[mark === "quiet" && unseen ? "unseen" : mark]);

/** The inks of the harnesses: none has that of a warning or a failure, which are for what needs the user. Their icons have their names. @type {Record<string, Ink>} */
const INKS = { pi: "info", claude: "accent", codex: "success", antigravity: "link", copilot: "primary" };
/** What the user calls a harness. @param {Pick<Views, "tools" | "start">} v @param {string} id */
export const harnessName = ({ tools, start }, id) => (tools?.harnesses.find((one) => one.harness === id) ?? start?.everywhere.find((one) => one.harness === id))?.name ?? id;
export const iconOf = (id) => (Object.hasOwn(INKS, id) ? id : harnessIcon(id));

/** @typedef {Pick<Views, "tabs" | "agents" | "tools" | "start" | "atlas">} Runs */
/** The agent of a tab, if there is one in it. @param {Pick<Views, "tabs" | "agents">} v @param {string} tab */
export function agentIn({ tabs, agents }, tab) {
  const shown = tabs?.[tab]?.shows;
  return shown?.kind === "agent" ? agents?.[shown.agent] : undefined;
}
/** What runs in a session: its icon, its name, its ink. @param {Runs} v @param {SessionRow} session @returns {[string, string, Ink]} */
export function runsIn(v, { main }) {
  if (!main) return ["folder", "Files", "secondary"];
  const id = agentIn(v, main)?.harness;
  if (!id && v.tabs?.[main]?.shows.kind === "agent") return ["bot", "Agent", "secondary"]; // it is starting
  return id ? [iconOf(id), harnessName(v, id), INKS[id] ?? "secondary"] : ["terminal", "Terminal", "secondary"];
}
/** Whether a session is Atlas's own. @param {Runs} v @param {SessionRow} session */
export const isAtlas = (v, { session, main }) => session === v.atlas?.session || agentIn(v, main)?.role === "atlas";

export const titleOf = ({ title }) => title || "Untitled session";
/** @param {readonly SessionRow[]} sessions */
export const byUse = (sessions) => sessions.toSorted((a, b) => (b.used ?? 0) - (a.used ?? 0));
/** The conversations that aren't open: the pinned first, and then the newest. @param {Pick<Views, "history">} v @param {(one: ConversationRow) => boolean} fits */
export const savedOf = ({ history = {} }, fits) => Object.values(history).filter((one) => !one.hidden && fits(one)).toSorted((a, b) => (a.pinned ?? Infinity) - (b.pinned ?? Infinity) || b.changed - a.changed);

// ---- starting, and going to a thing ----

/** What can be started in a project, or as a chat, and as what, as the core has it for that place. @param {Pick<Views, "start">} v @param {string} [project] @returns {readonly StartRow[]} */
export function startsIn({ start }, project = "") {
  const machine = machineOf(project);
  const all = (machine ? start?.machines?.find((one) => one.machine === machine)?.rows : start?.everywhere) ?? [];
  const own = start?.projects.find((one) => one.project === project)?.rows ?? [];
  return all.map((row) => own.find((one) => one.harness === row.harness) ?? row).filter((one) => one.state === "ready");
}

/** A session of its own for an agent: in a project, bound to the folder that this is shown for, or a chat. @param {string} harness @param {ProjectRow} [project] */
export const launch = (harness, project) => ({
  type: /** @type {const} */ ("agent.start"),
  harness,
  place: { kind: /** @type {const} */ ("session"), ...(project && { project: project.project }) },
  ...(project?.launch_revision && { launch_revision: project.launch_revision }),
});

/** Shows a tab, or its session where that has none of this name any more. @param {SessionRow["session"]} session @param {import("../../lib/protocol.gen.js").TabId} [tab] */
export function showTab(session, tab) {
  void send(tab && store.getState().views.tabs?.[tab] ? { type: "tab.focus", tab } : { type: "session.focus", session });
}

/** @typedef {{ about: string, verb: string, go: (cx: Context) => void, off?: boolean, selected?: boolean }} How */

/** An open session: what it is, how it is and what a click does. @param {Runs & Pick<Views, "workspaces">} v @param {SessionRow} s @param {How} how */
export function sessionRow(v, s, { about, verb, go, off = false, selected = false }, ...actions) {
  const [[icon, runs, ink], title, reached] = [runsIn(v, s), titleOf(s), online(v, s.session)];
  return row(
    { icon: Icon.new(icon).ink(reached ? ink : "muted"), name: title, about, label: `${verb} ${title}, ${runs}`, strong: s.unseen, selected, disabled: off || s.missing, go },
    s.pinned !== undefined && Icon.new("star-fill").size("sm").ink("muted"),
    s.missing ? StatusPill.new("danger", "Missing") : StatusPill.new(...statusOf(s, reached)),
    ...actions,
  );
}

/** A conversation that isn't open. @param {Pick<Views, "tools" | "start">} v @param {ConversationRow} c @param {How} how */
export function savedRow(v, c, { about, verb, go, off = false }, ...actions) {
  const title = titleOf(c);
  return row(
    { icon: Icon.new(iconOf(c.harness)).ink("muted"), name: title, about, label: `${verb} ${title}, ${harnessName(v, c.harness)}`, disabled: off || c.gone, go },
    c.pinned !== undefined && Icon.new("star-fill").size("sm").ink("muted"),
    c.gone && StatusPill.new("danger", "Missing"),
    ...actions,
  );
}

/** A small button in a row, which has a click of its own. */
export const inRow = (act) => (_, /** @type {Context} */ cx) => {
  cx.stop_propagation();
  act(cx);
};

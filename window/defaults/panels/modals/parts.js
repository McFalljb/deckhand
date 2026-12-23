// What the dialogs share: how they write a number, and a row for a session.

import { Icon, StatusPill, Text } from "deckhand-ui";
import { store } from "deckhand";
import { send } from "../sidebar/act.js";
import { harness, statusOf, titleOf } from "../sidebar/model.js";
import { row } from "./chrome.js";

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

export const note = (text) => Text.new(text).size("sm").ink("muted");

/** What there is of these, in one line. */
export const words = (...parts) => parts.filter(Boolean).join(" · ");

/** `950`, `12.3k`, `4.0M`. */
export const amount = (n = 0) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
export const money = (n = 0) => `$${n.toFixed(2)}`;

/** What the user opened, so one whose agent has exited starts again. `reopen` is the window's own (Focus_Session, commands.odin). */
export const focusOn = (session) => /** @type {any} */ ({ type: "focus_session", session, reopen: true });

/** Shows a session, and of its tabs the one that is meant when another is in front. */
export function showTab(session, tab) {
  void send(focusOn(session));
  const { sessions, tabs } = store.getState();
  const front = sessions.open?.find((one) => one.id === session)?.active_tab;
  if (tab !== front && tabs?.items?.some((one) => one.id === tab && one.session === session)) void send({ type: "focus_tab", tab_id: tab });
}

/**
 * A session, open or saved: what it is, how it is and what a click does.
 * @param {any} s
 * @param {{ about: string, verb: string, go: (cx: any) => void, online?: boolean, saved?: boolean, selected?: boolean }} how
 */
export function sessionRow(s, { about, verb, go, online = true, saved = false, selected = false }, ...actions) {
  const [[icon, runs, ink], title] = [harness(s), titleOf(s)];
  return row(
    { icon: Icon.new(icon).ink(saved || !online ? "muted" : ink), name: title, about: about || runs, label: `${verb} ${title}, ${runs}`, strong: !!s.unseen, selected, disabled: !!s.gone, go },
    !!s.pinned && Icon.new("star-fill").size("sm").ink("muted"),
    saved ? !!s.gone && StatusPill.new("danger", "Missing") : StatusPill.new(...statusOf(s, online)),
    ...actions,
  );
}

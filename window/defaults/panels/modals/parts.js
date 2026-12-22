// What the dialogs share: how they write a number, and a row for a session.

import { Icon, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { harness, statusOf, titleOf } from "../sidebar/model.js";

/** @typedef {"neutral" | "accent" | "info" | "success" | "warning" | "danger"} Tone */

export const note = (text) => Text.new(text).size("sm").ink("muted");

/** What there is of these, in one line. */
export const words = (...parts) => parts.filter(Boolean).join(" · ");

/** `950`, `12.3k`, `4.0M`. */
export const amount = (n = 0) => (n >= 1e6 ? `${(n / 1e6).toFixed(1)}M` : n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
export const money = (n = 0) => `$${n.toFixed(2)}`;

/** What the user opened, so one whose agent has exited starts again. `reopen` is the window's own (Focus_Session, commands.odin). */
export const focusOn = (session) => /** @type {any} */ ({ type: "focus_session", session, reopen: true });

/**
 * A session, open or saved: what it is, how it is and what a click does.
 * @param {any} s
 * @param {{ about: string, verb: string, go: (cx: any) => void, online?: boolean, saved?: boolean, selected?: boolean }} how
 */
export function sessionRow(s, { about, verb, go, online = true, saved = false, selected = false }, ...actions) {
  const [[icon, runs, ink], title] = [harness(s), titleOf(s)];
  return Row.new()
    .spacing("sm")
    .inset("sm", "xs")
    .label(`${verb} ${title}, ${runs}`)
    .selected(selected)
    .disabled(!!s.gone)
    .on_click((_, cx) => go(cx))
    .child(Icon.new(icon).ink(saved || !online ? "muted" : ink))
    .child(Stack.new().flex_1().min_w_0().child(Text.new(title).weight(s.unseen ? "medium" : "normal")).child(note(about || runs).size("xs")))
    .when(!!s.pinned, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")))
    .when(!saved || !!s.gone, (row) => row.child(saved ? StatusPill.new("danger", "Missing") : StatusPill.new(...statusOf(s, online))))
    .children(actions);
}

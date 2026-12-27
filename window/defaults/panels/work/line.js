// How the work area says something over its panes: one line for each thing, with what can be done about it.

import { Button, Row, Text } from "deckhand-ui";
import { may, send } from "./send.js";

/** @param {string} text @param {"muted" | "secondary"} ink */
export const note = (text, ink = "muted") => Text.new(text).size("sm").ink(ink).wrap();

/** One notice: its words, and room for what can be done. @param {string} text @param {"secondary" | "warning"} ink */
export const line = (text, ink = "secondary") => Row.new().spacing("xs").child(Text.new(text).size("sm").ink(ink).wrap().flex_1().min_w_0());

/** What can be done about it, when it can be now. @param {string} id @param {string} label @param {import("../../lib/store.js").PanelCommand} request */
export const act = (id, label, request, off = false) => Button.new(id).label(label).size("sm").disabled(off || !may(request.type)).on_click(() => void send(request));

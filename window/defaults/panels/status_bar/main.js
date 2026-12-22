// The bottom line, there only while something is wrong with the core's link or the session holder:
// what it is, and the way back. While all is well it is empty and takes no space.

import { View } from "gpui-kit";
import { Button, Divider, Panel, Row, Stack, StatusPill, Text } from "deckhand-ui";
import { watch } from "deckhand";
import { send } from "../sidebar/act.js";

/** `ui.core.state` as the window names it: its tone and its word. */
/** @type {Record<string, ["neutral" | "accent" | "success" | "warning" | "danger" | "info", string]>} */
export const CORE = {
  connected: ["success", "Connected"],
  connecting: ["accent", "Connecting"],
  reconnecting: ["warning", "Reconnecting"],
  offline: ["danger", "Disconnected"],
  disconnected: ["danger", "Disconnected"],
  viewed_elsewhere: ["info", "Viewed elsewhere"],
  snapshot: ["neutral", "Snapshot"],
};

const titled = (name) => name[0].toUpperCase() + name.slice(1);

export default class StatusBar extends View {
  init() {
    this.core = watch((s) => /** @type {any} */ (s.ui.core));
    this.lost = watch((s) => s.desk.holder_lost === true);
  }

  render() {
    const { state, detail } = this.core.value ?? { state: "connecting", detail: "" };
    const lost = this.lost.value;
    if (state === "connected" && !lost) return Stack.new();
    const [tone, word] = CORE[state] ?? ["neutral", titled(state || "unknown")];
    // (connected, the detail is only the core's version)
    const why = state === "connected" ? "" : (detail ?? "");
    const bar = Row.new()
      .w_full()
      .spacing("sm")
      .inset("sm", "xxs")
      .child(StatusPill.new(tone, word))
      .when(lost, (row) => row.child(StatusPill.new("warning", "Session holder lost")))
      .child(Text.new(why).size("sm").ink("muted").flex_1().min_w_0())
      .when(lost, (row) => row.child(Button.new("holder-recover").label("Recover").tooltip("Attach to the sessions again").size("sm").on_click(() => send({ type: "holder_recover" }))));
    return Panel.new().child(Divider.new()).child(bar);
  }
}

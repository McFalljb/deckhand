// The bottom line, there only while the core's link is not up: how it is. While all is well it is empty and
// takes no space. A session holder that is gone is the update bar's to say, with the way back.

import { View } from "gpui-kit";
import { Divider, Panel, Row, Stack, StatusPill, Text, Tooltip } from "deckhand-ui";
import { watch } from "deckhand";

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

const titled = (name) => name[0].toUpperCase() + name.slice(1).replaceAll("_", " ");

export default class StatusBar extends View {
  init() {
    this.core = watch((s) => /** @type {any} */ (s.ui.core));
  }

  render() {
    const { state, detail } = this.core.value ?? { state: "connecting", detail: "" };
    if (state === "connected") return Stack.new();
    const [tone, word] = CORE[state] ?? ["neutral", titled(state || "unknown")];
    const bar = Row.new()
      .w_full()
      .spacing("sm")
      .inset("md", "xs")
      .child(StatusPill.new(tone, word).flex_none())
      .when(!!detail, (row) => row
        .child(Tooltip.new(detail).flex_1().min_w_0().child(Text.new(detail).size("sm").ink("secondary")))
        .child(Stack.new().w(88).flex_none())); // the host's override label sits at the trailing edge
    return Panel.new().child(Divider.new()).child(bar);
  }
}

// The running mods and their panes.

import { div } from "gpui-kit";
import { Badge, Button, Card, EmptyState, Row, Stack, Text } from "deckhand-ui";
import { ModSlot, run } from "deckhand";
import { panesOf } from "./model.js";

/** A mod's pane beside the work. It is as high as what is in it, within bounds: that is the mod's. */
export const modPane = (view, { mod, pane, title }) =>
  view.group(`mod-${mod}-${pane}`, title, mod, [div().id(`mod-pane-${mod}-${pane}`).w_full().min_h(96).max_h(480).overflow_y_scroll().child(ModSlot.new(`mod-${mod}-${pane}`, { mod, pane }))]);

export function modsTab(view) {
  const mods = view.mods.value ?? [];
  const manage = Button.new("mods-manage").label("Manage mods").size("sm").on_click(() => run("show_mods"));
  if (mods.length === 0) {
    return EmptyState.new("No mods are running").icon("layout-dashboard").description("A mod you approved shows its panes here.").action(manage);
  }
  return Stack.new()
    .spacing("lg")
    .inset("md")
    .children(panesOf(mods).map((pane) => modPane(view, pane)))
    .child(view.group("mods", "Running mods", mods.length, [...mods.map(running), Row.new().child(manage)]));
}

const running = ({ id, hash, caps }) =>
  Card.new()
    .child(Row.new().spacing("sm").child(Text.new(id).weight("medium").flex_1()).child(Text.new((hash ?? "").slice(0, 8)).size("xs").ink("muted").mono()))
    .child(Row.new().spacing("xs").flex_wrap().children(caps?.length > 0 ? caps.map((cap) => Badge.new(cap)) : [Text.new("No capabilities").size("sm").ink("muted")]));

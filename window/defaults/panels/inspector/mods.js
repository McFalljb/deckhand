// The running mods and their panes.

import { Badge, Button, Card, EmptyState, Row, Section, Stack, Text } from "deckhand-ui";
import { ModSlot, run } from "deckhand";
import { panesOf } from "./model.js";

export function modsTab(view) {
  const mods = view.mods.value ?? [];
  const manage = Button.new("mods-manage").label("Manage mods").size("sm").on_click(() => run("show_mods"));
  if (mods.length === 0) {
    return EmptyState.new("No mods are running").icon("layout-dashboard").description("A mod you approved shows its panes here.").action(manage);
  }
  return Stack.new()
    .spacing("lg")
    .inset("md")
    .children(
      panesOf(mods).map(({ mod, pane, title }) =>
        Section.new(title)
          .action(Badge.new(mod))
          // its place has a height of its own: what is in it is the mod's, and may be as large as it is let
          .child(Stack.new().h(280).child(ModSlot.new(`mod-${mod}-${pane}`, { mod, pane }))),
      ),
    )
    .child(view.group("mods", "Running mods", mods.length, [...mods.map(running), Row.new().child(manage)]));
}

const running = ({ id, hash, caps }) =>
  Card.new()
    .child(Row.new().spacing("sm").child(Text.new(id).weight("medium").flex_1()).child(Text.new((hash ?? "").slice(0, 8)).size("xs").ink("muted").mono()))
    .child(Row.new().spacing("xs").flex_wrap().children(caps?.length > 0 ? caps.map((cap) => Badge.new(cap)) : [Text.new("No capabilities").size("sm").ink("muted")]));

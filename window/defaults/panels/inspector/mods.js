// The panes of the running mods.

import { div } from "gpui-kit";
import { ModSlot } from "deckhand";

/** A mod's pane beside the work. It is as high as what is in it, within bounds: that is the mod's. */
export const modPane = (view, { mod, pane, title }) =>
  view.group(`mod-${mod}-${pane}`, title, mod, [div().id(`mod-pane-${mod}-${pane}`).w_full().min_h(96).max_h(480).overflow_y_scroll().child(ModSlot.new(`mod-${mod}-${pane}`, { mod, pane }))]);

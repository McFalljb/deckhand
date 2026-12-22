// A thin bar of how full something is, in one of the theme's status colours.

import { div } from "gpui-kit";
import { Text } from "deckhand-ui";

const HEIGHT = 3;
/** Wider than any place a bar is in: what is past its end is cut off. */
const FULL = "█".repeat(160);

/**
 * `share` is from 0 to 1. The theme gives a panel its status colours as ink alone, so the bar is a line of
 * full blocks, of which the middle is seen.
 * @param {"info" | "success" | "warning" | "danger"} tone
 */
export const meter = (cx, share, tone) =>
  div()
    .w_full()
    .h(HEIGHT)
    .rounded_full()
    .overflow_hidden()
    .bg(cx.theme().colors.border)
    .when(share > 0, (el) =>
      el.child(
        div()
          .relative()
          .h(HEIGHT)
          .w(`${Math.max(1, Math.round(share * 100))}%`)
          .overflow_hidden()
          .child(div().absolute().top(-8).left(0).w(2000).child(Text.new(FULL).size("xl").ink(tone))),
      ),
    );

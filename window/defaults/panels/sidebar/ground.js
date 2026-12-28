// One stationary wash behind the header, scrolling content and footer. Keep the panel's
// own ground underneath, so the tint blends with the current theme even on the icon rails.
import { Background } from "gpui-kit";
import { Stack } from "deckhand-ui";

export function sidebarGround({ primary, surface }, right = false) {
  return Stack.new().size_full().spacing("none")
    .bg(Background.linear_gradient(right ? 210 : 150, primary, surface).opacity(0.1));
}

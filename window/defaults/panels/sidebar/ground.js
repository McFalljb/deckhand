// The native row paints one ground through the title, rails and exposed Work corners.
import { Stack } from "deckhand-ui";

// Keep the old arguments for panels that override this module.
export function sidebarGround(_colors, _right = false) {
  return Stack.new().size_full().spacing("none");
}

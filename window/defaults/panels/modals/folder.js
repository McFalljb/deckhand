// The way to a folder of this Mac without typing its path: the button beside a field for one.

import { Button } from "deckhand-ui";
import { pickFolder, toast } from "deckhand";

/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} Context */
/** @typedef {(path: string, cx: import("gpui-kit").AsyncContext) => void} Then */

/**
 * Opens the Mac's own folder chooser, and hands over the folder that is chosen in it; nothing when none is.
 * It is the click's own to ask for, so nothing may be waited for before this.
 * @param {Context} cx
 * @param {Then} then
 */
export function chooseFolder(cx, then) {
  const picked = pickFolder();
  cx.spawn(async (cx) => {
    try {
      const path = await picked;
      if (path) then(path, cx);
    } catch (error) {
      toast(error instanceof Error ? error.message : String(error), "danger");
    }
  });
}

/** Not beside a field for a folder of another machine: the chooser is this Mac's. */
export const browseButton = (/** @type {string} */ id, /** @type {Then} */ then) =>
  Button.new(id).label("Browse…").icon("folder-open").tooltip("Choose it in the Mac's own window").on_click((_, cx) => chooseFolder(cx, then));

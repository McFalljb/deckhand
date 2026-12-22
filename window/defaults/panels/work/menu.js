// The menus of the work area. Each is the palette with what it has to offer, so the keyboard, Escape and
// the focus are the palette's.

import { CommandPalette, PaletteState } from "deckhand-ui";

/** @typedef {{ id: string, label: string, section: string, detail?: string, disabled?: boolean, on: (cx: any) => void }} Item */

export class Menus {
  /** In the view's `init`. */
  constructor() {
    this.palette = PaletteState.new();
    /** What the open menu offers, asked anew when one of it is chosen: the menu may have been open for a while. @type {() => Item[]} */
    this.items = () => [];
  }

  /** @param {() => Item[]} items */
  show(items) {
    this.items = items;
    this.palette.set_items(items().map(({ id, label, section, detail, disabled }) => ({ id, label, section, ...(detail && { detail }), ...(disabled && { disabled }) })));
    this.palette.open();
  }

  render() {
    return CommandPalette.new(this.palette).on_run((id, cx) => void this.items().find((one) => one.id === id && !one.disabled)?.on(cx));
  }
}

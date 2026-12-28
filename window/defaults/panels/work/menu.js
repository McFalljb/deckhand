// The menus of the work area. Each is the palette with what it has to offer, so the keyboard, Escape and
// the focus are the palette's.

import { CommandPalette, PaletteState } from "deckhand-ui";

/** @typedef {{ id: string, label: string, section: string, detail?: string, disabled?: boolean, on: (cx: import("gpui-kit").Context) => void }} Item */

export class Menus {
  /** In the view's `init`. */
  constructor(cx) {
    this.cx = cx;
    // The placeholder belongs to the palette state, not its list of items.
    this.palettes = {
      session: PaletteState.new("Search session actions"),
      pane: PaletteState.new("Search pane and tab actions"),
      tab: PaletteState.new("Search tab actions"),
      newTab: PaletteState.new("Choose what to open in a new tab"),
      project: PaletteState.new("Find a session or open a project"),
      notices: PaletteState.new("Search this session’s notifications"),
    };
    this.palette = this.palettes.session;
    /** What the open menu offers, asked anew when one of it is chosen: the menu may have been open for a while. @type {() => Item[]} */
    this.items = () => [];
  }

  /** @param {keyof Menus["palettes"]} kind @param {() => Item[]} items */
  show(kind, items) {
    this.palette = this.palettes[kind];
    this.items = items;
    this.offer();
    this.palette.open();
    this.cx.notify();
  }

  /** Has the menu say what is so by now. */
  offer() {
    this.palette.set_items(this.items().map(({ id, label, section, detail, disabled }) => ({ id, label, section, ...(detail && { detail }), ...(disabled && { disabled }) })));
  }

  render() {
    return CommandPalette.new(this.palette).on_run((id, cx) => void this.items().find((one) => one.id === id && !one.disabled)?.on(cx));
  }
}

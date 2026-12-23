// The list of ⌃Tab: the tabs of the session on screen, the one used last first, while ⌃ is held. The window hears
// the keys, keeps the order (`window/src/recent_tabs.rs`) and goes to the one chosen; this only shows where it is.

import { HeldList, Icon, Row, Text } from "deckhand-ui";
import { iconOf, markOf, titleOf } from "../work/model.js";

/** How many tabs its list shows at most: those around the one it is at. */
const SWITCHER_MAX = 12;

/**
 * The tabs of `ui.tab_switcher`, `{ tabs, at }`, which the window sets while ⌃ is held: their ids, the one used last
 * first, and which of them is chosen when ⌃ is let go of. Null while there is no list.
 */
export function switcherOf(s) {
  const { tabs, at } = s.ui.tab_switcher ?? {};
  if (!tabs?.length) return null;
  const from = Math.max(0, Math.min(at - Math.floor(SWITCHER_MAX / 2), tabs.length - SWITCHER_MAX));
  const rows = new Map((s.tabs?.items ?? []).map((tab) => [tab.id, tab]));
  return tabs.slice(from, from + SWITCHER_MAX).flatMap((id, i) => {
    const tab = rows.get(id);
    return tab ? [{ icon: iconOf(tab), title: titleOf(tab), unsaved: Boolean(tab.dirty), mark: markOf(tab), chosen: from + i === at }] : [];
  });
}

/** The list itself. An unsaved file and what a tab wants of the user are marked as in the strip of tabs. */
export function switcher(rows) {
  const list = HeldList.new("Tabs, the last used first").open(true);
  for (const { icon, title, unsaved, mark, chosen } of rows) {
    const row = Row.new()
      .spacing("sm")
      .child(Icon.new(icon).size("sm").ink(chosen ? "accent" : "muted"))
      .child(Text.new(title).flex_1().min_w_0().truncate())
      .when(unsaved, (it) => it.child(Text.new("Unsaved").size("sm").ink("muted").flex_none()))
      .when(mark !== null, (it) => it.child(Icon.new(mark.icon).size("sm").ink(mark.ink)));
    list.option([title, unsaved && "unsaved changes", mark?.text].filter(Boolean).join(", "), row, chosen);
  }
  return list;
}

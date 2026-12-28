// The bar at the top of Atlas: the same over its chat, which is in the work area (`../work`), and over its
// pages, so that nothing of it moves on the way from one to the other.

import { div } from "gpui-kit";
import { HeaderBar, HeaderTabs, Icon, IconButton, Row, Stack, Text } from "deckhand-ui";
import { waiting } from "./inbox.js";
import { titleSpace } from "../sidebar/title.js";

/** As high as any session's. */
const HEIGHT = 44;

/** Each page: its id in `ui.atlas_tab`, its name, and the focus that makes the core gather what it shows. */
export const TABS = [
  ["inbox", "Inbox", "atlas:inbox"],
  ["memory", "Memory", "atlas:memory"],
  ["log", "Activity & Audit", "atlas:log"],
];
export const IDS = ["chat", ...TABS.map(([id]) => id)];

/** The core keeps a tab for each page in Atlas's session, by the page's name: ⌘2 and the next tab go there. */
export const pageOf = (tab) => (tab?.kind === "atlas_view" ? (TABS.find(([, name]) => name === tab.title)?.[0] ?? "") : "");

/** What waits in the inbox. */
export const waitsOf = (s) => waiting(s.atlas, s.settings).count;

/**
 * `on`: which of `IDS` is on screen, "" for a tab that Atlas has open. `go` takes one of them, `back` leaves Atlas.
 * @param {{ atlasWidth?: number, titleHere: { value: number }, integrated: { value: boolean } }} view
 * @param {{ name?: string, on: string, waits: number, go: (id: string) => void, back: () => void }} what
 */
export function bar(view, { name, on, waits, go, back }, ...actions) {
  // Home and the pages occupy the same work slot. Measure it here, including on Home without a page.
  const compact = view.atlasWidth - view.titleHere.value < 540;
  const tabs = HeaderTabs.new("atlas-tabs", ["Chat", ...TABS.map(([, label]) => label)], IDS.map((id) => (id === "inbox" ? waits : 0))).index(IDS.indexOf(on)).on_select((index) => go(IDS[index]));
  const row = Row.new()
    .spacing("xs")
    .h(view.integrated.value ? HEIGHT + 1 : compact ? 36 : HEIGHT)
    .w_full()
    .when(!!view.titleHere.value, (el) => el.child(titleSpace(view.titleHere.value, 4)))
    .child(IconButton.new("atlas-back", "arrow-left", "Back to your work").variant("ghost").on_click(() => back()))
    .child(Icon.new("bot").ink("accent").flex_none())
    .child(Text.new(name || "Atlas").weight("semibold").min_w_0())
    .when(!compact, (el) => el.child(tabs))
    .child(Row.new().spacing("none").flex_1().justify("end").children(actions));
  return div().id("atlas-bar").flex_none().w_full()
    .on_size_change(({ width }, cx) => {
      if (view.atlasWidth === width) return;
      view.atlasWidth = width;
      cx.notify();
    })
    .child((view.integrated.value ? Stack.new().w_full().flex_none().spacing("none").h(compact ? 73 : HEIGHT + 1) : HeaderBar.new()).inset("xs", "none").child(compact
      ? Stack.new().spacing("none").w_full().child(row).child(Row.new().h(view.integrated.value ? 28 : 36).child(tabs))
      : row));
}

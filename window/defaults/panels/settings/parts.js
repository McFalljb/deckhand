// The pieces the pages are written with. Each takes the ids it gives its controls: no two are alike.

import { BrandMark, Button, Card, Icon, Row, SegmentedControl, SettingRow, SettingsGroup, Stack, StatusPill, Switch, Tabs, Text } from "deckhand-ui";

/** @typedef {import("gpui-kit").Element} Element */
/** @typedef {import("gpui-kit").Context} Context */

/** What there is of a list with lists in it: a kit element takes only elements. */
export const present = (list) => list.flat(Infinity).filter(Boolean);

// ---- the setting a search led to: marked, and its card first, for a page cannot be scrolled from here ----

/** What a page is drawn with: the setting looked for, whether the card being made has it, that card, and the page's tabs. @type {{ id: string, found: boolean, card: Element | null, tabs: Element | null, dismiss: (cx: Context) => void }} */
let sought = { id: "", found: false, card: null, tabs: null, dismiss: () => {} };

/** Draws a page. The card with the setting `id` comes first, or right under the tabs the page starts with. */
export function sighted(id, dismiss, draw) {
  sought = { id, found: false, card: null, tabs: null, dismiss };
  const page = present(draw());
  const { card, tabs } = sought;
  if (!page.includes(card)) return page;
  const others = page.filter((one) => one !== card);
  others.splice(tabs && others[0] === tabs ? 1 : 0, 0, card);
  return others;
}

/** The place of a setting: `element` as it is, or marked when it is the one looked for. A click takes the mark away. */
export function spot(id, element) {
  if (!id || id !== sought.id || sought.found) return element;
  const { dismiss } = sought;
  sought.found = true;
  return Row.new().label("The setting you looked for").selected(true).on_click((_, cx) => void dismiss(cx)).child(Stack.new().flex_1().min_w_0().child(element));
}

/** A card, or another part of a page, that is made: it comes first when the setting looked for is in it. */
export function whole(part) {
  if (sought.found) sought.card ??= part;
  return part;
}

/** What a page starts with, whatever is looked for on it: its tabs, or the cards that stand for them. */
export function lead(part) {
  sought.tabs ??= part;
  return part;
}

/** Settings in one card. A row that does not apply is left out: `cond && row(...)`. */
export function group(title, description, ...rows) {
  const card = whole(SettingsGroup.new(title).children(present(rows)));
  return description ? card.description(description) : card;
}

/** A titled part of a page that is not a list of rows: cards to choose from, or numbers. */
export const block = (title, description, ...children) =>
  whole(
    Stack.new()
      .spacing("sm")
      .child(Stack.new().spacing("xxs").child(Text.new(title).size("sm").weight("semibold").ink("secondary")).children(description ? [note(description)] : []))
      .children(present(children)),
  );

/** Beside each other and as wide as each other; under each other where one would be less than `least` wide. */
export const columns = (least, ...all) => Row.new().align("stretch").spacing("sm").flex_wrap().children(present(all).map((one) => Stack.new().flex_1().min_w(least).child(one)));

/** One of a few things to choose from, as a card that says what it is. */
export const option = (label, selected, choose, ...children) =>
  Card.new()
    .inset("xxs")
    .flex_1()
    .child(
      Row.new()
        .flex_1()
        .align("start")
        .spacing("sm")
        .inset("sm")
        .label(label)
        .selected(selected)
        .on_click((_, cx) => void choose(cx))
        .children(present(children)),
    );

/** What a card is about, at its top: an icon, a name, how it is, a line about it, and what is done with it. */
export const hero = (id, { icon, title, about = "", mono = false, state = null }, ...controls) =>
  spot(
    id,
    Row.new()
      .spacing("md")
      .inset("lg", "md")
      .child(icon === "deckhand" ? BrandMark.new().size("md") : Icon.new(icon).size("lg").ink("accent"))
      .child(
        Stack.new()
          .flex_1()
          .min_w_0()
          .spacing("xxs")
          .child(Row.new().spacing("sm").child(Text.new(title).size("lg").weight("semibold")).children(present([state && pill(state)])))
          .children(about ? [Text.new(about).size("sm").ink("muted").mono(mono)] : []),
      )
      .children(present(controls)),
  );

/** A setting on one line: its name, what it is now when there is something to say of that, and its controls. */
export const slim = (id, name, value, ...controls) =>
  spot(
    id,
    Row.new()
      .spacing("sm")
      .inset("lg", "xs")
      .child(value ? Text.new(name).w(120).flex_none() : Text.new(name).flex_1().min_w_0())
      .children(value ? [value.flex_1().min_w_0()] : [])
      .children(present(controls)),
  );

// A callback of the kit gives nothing back: what a page's own handler returns ends here, so none can hand the
// runtime a promise.

/** The parts of a page: `labels`, the one that is shown, and what shows another. */
export function parts(id, labels, index, change) {
  return lead(Tabs.new(id, labels).index(index).on_select((index, cx) => void change(index, cx)));
}

/** One setting: its name, what it does, and its control. */
export const row = (id, label, hint, control, error = "") =>
  spot(
    id,
    SettingRow.new(id, label, control)
      .when(Boolean(hint), (it) => it.description(hint))
      .when(Boolean(error), (it) => it.error(error)),
  );

/** `tip`: what pointing at it says, for one whose words cannot say all of it. */
export const button = (id, label, on, { variant = "secondary", disabled = false, loading = false, icon = "", tip = "" } = {}) =>
  Button.new(id)
    .label(label)
    .variant(/** @type {"secondary"} */ (variant))
    .disabled(disabled)
    .when(loading, (it) => it.loading(true))
    .when(icon !== "", (it) => it.icon(icon))
    .when(tip !== "", (it) => it.tooltip(tip))
    .on_click((_, cx) => void on(cx));

/** A button that changes something, only while the core allows it.
 * @param {import("./main.js").default} v @param {import("../../lib/protocol.gen.js").CommandName} type
 * @param {string} id @param {string} label @param {(cx: Context) => unknown} on */
export const act = (v, type, id, label, on, more = /** @type {Parameters<typeof button>[3]} */ ({})) => button(id, label, (cx) => v.may(type) && on(cx), { ...more, disabled: more.disabled || !v.may(type) });

export const beside = (...controls) => Row.new().align("center").justify("end").spacing("sm").children(present(controls));

/** On or off. `undefined` is not known yet: it cannot be switched. */
export const toggle = (id, on, change, disabled = false) =>
  Switch.new(id)
    .checked(on === true)
    .disabled(disabled || on === undefined)
    .on_change((on, cx) => void change(on, cx));

/** One of two to four short choices, `[value, label]`. `again`: the one that is set can be chosen too. */
export const pick = (id, choices, value, change, { again = false } = {}) =>
  SegmentedControl.new(id, choices.map(([, label]) => label))
    .index(Math.max(0, choices.findIndex(([own]) => own === value)))
    .on_select((index, cx) => {
      if (again || choices[index][0] !== value) change(choices[index][0], cx);
    });

export const pill = ([tone, text]) => StatusPill.new(tone, text);

/** What a thing is now, beside its name; `mono` for a path. */
export const dim = (text, mono = false) => Text.new(text).size("sm").ink("muted").mono(mono);

/** A sentence of its own in a card, or under one. */
export const note = (text, ink = "muted") => Text.new(text).size("sm").ink(/** @type {"muted"} */ (ink)).wrap();
export const said = (text, ink) => Row.new().inset("lg", "sm").child(note(text, ink).flex_1().min_w_0());

/** What does not fit beside a label, in a card: a row edited in place, a list under its heading. */
export const wide = (...children) => Stack.new().spacing("xs").inset("lg", "sm").children(present(children));

/** Controls on a line of their own, which wraps. */
export const line = (...controls) => Row.new().align("center").spacing("sm").flex_wrap().children(present(controls));

/** How many of a long list are drawn at first, and with each press of its button. */
export const PAGE = 25;

/** The first of a long list, each as `draw` has it, and a button for more while there are any. `id` is the list's own. */
export function paged(v, id, items, draw, size = PAGE) {
  const shown = v.pages[id] ?? size;
  const left = items.length - shown;
  return [items.slice(0, shown).map(draw), left > 0 && wide(line(button(`page-${id}`, `Show more (${left} remaining)`, (cx) => v.set(cx, { pages: { ...v.pages, [id]: shown + size } }), { variant: "ghost" })))];
}

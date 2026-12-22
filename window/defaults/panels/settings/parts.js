// The pieces the pages are written with. Each takes the ids it gives its controls: no two are alike.

import { Button, Row, SegmentedControl, SettingRow, SettingsGroup, Stack, StatusPill, Switch, Text } from "deckhand-ui";

/** What there is of a list with lists in it: a kit element takes only elements. */
export const present = (list) => list.flat(Infinity).filter(Boolean);

/** Settings in one card. A row that does not apply is left out: `cond && row(...)`. */
export function group(title, description, ...rows) {
  const card = SettingsGroup.new(title).children(present(rows));
  return description ? card.description(description) : card;
}

/** One setting: its name, what it does, and its control. */
export const row = (id, label, hint, control, error = "") =>
  SettingRow.new(id, label, control)
    .when(Boolean(hint), (it) => it.description(hint))
    .when(Boolean(error), (it) => it.error(error));

export const button = (id, label, on, { variant = "secondary", disabled = false, loading = false } = {}) =>
  Button.new(id)
    .label(label)
    .variant(/** @type {"secondary"} */ (variant))
    .disabled(disabled)
    .when(loading, (it) => it.loading(true))
    .on_click((_, cx) => on(cx));

export const beside = (...controls) => Row.new().align("center").justify("end").spacing("sm").children(present(controls));

/** On or off. `undefined` is not known yet: it cannot be switched. */
export const toggle = (id, on, change, disabled = false) =>
  Switch.new(id)
    .checked(on === true)
    .disabled(disabled || on === undefined)
    .on_change(change);

/** One of two to four short choices, `[value, label]`. `again`: the one that is set can be chosen too. */
export const pick = (id, choices, value, change, { again = false } = {}) =>
  SegmentedControl.new(id, choices.map(([, label]) => label))
    .index(Math.max(0, choices.findIndex(([own]) => own === value)))
    .on_select((index, cx) => (again || choices[index][0] !== value) && change(choices[index][0], cx));

export const pill = ([tone, text]) => StatusPill.new(tone, text);

/** A sentence of its own in a card, or under one. */
export const note = (text, ink = "muted") => Text.new(text).size("sm").ink(/** @type {"muted"} */ (ink)).wrap();
export const said = (text, ink) => Row.new().inset("lg", "sm").child(note(text, ink).flex_1().min_w_0());

/** What does not fit beside a label, in a card: a row edited in place, a list under its heading. */
export const wide = (...children) => Stack.new().spacing("xs").inset("lg", "sm").children(present(children));

/** Controls on a line of their own, which wraps. */
export const line = (...controls) => Row.new().align("center").spacing("sm").flex_wrap().children(present(controls));

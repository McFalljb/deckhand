// What every dialog to look around in is made of, Settings and the Dry Docks too: a bar at its top with its
// name, what is done in it and the way out, a strip under that to search or sift, and cards of rows. With a
// list on its left, the bar is that of what is chosen in it. None but "Message" has a footer: there is nothing to submit.

import { Background } from "gpui-kit";
import { Badge, Button, Divider, EmptyState, FormModal, HeaderBar, Icon, IconButton, ListDetailShell, Row, ScrollArea, SettingsGroup, Stack, Text } from "deckhand-ui";

/** How wide each kind is: Settings, one with a list on its left, one with numbers in it, one list, and one thing to write. */
export const WIDTHS = { settings: 1120, split: 960, report: 860, feed: 760, note: 560 };
/** The list on the left: how wide it is, and how far it can be dragged. */
export const RAIL = /** @type {const} */ ([224, 192, 340]);
/** As wide as a card of settings gets (`SettingsGroup`). */
const COLUMN = 820;

/** The dialog itself, its children from edge to edge. A cast, for types from before the kit had `frameless`. @returns {import("deckhand-ui").FormModalElement} */
export const frame = (modal, name, /** @type {keyof typeof WIDTHS} */ kind) => /** @type {any} */ (FormModal.new(modal, name).width(WIDTHS[kind])).frameless();

const present = (all) => all.flat(Infinity).filter(Boolean);

/**
 * The bar at the top: what it is about, what is done with that, and the way out.
 * @param {import("gpui-kit").Context} cx
 * @param {{ id: string, icon: string, title: string, about?: string, count?: number, close: (cx: any) => void }} what `count` is of what is in it
 */
export function header(cx, { id, icon, title, about = "", count = 0, close }, ...actions) {
  const { primary, surface } = cx.theme().colors;
  // Actions can wrap, but the close button must stay reachable beside the heading.
  const heading = Row.new()
    .flex_1().flex_basis(180).min_w_0().spacing("sm")
    .child(Icon.new(icon).ink("accent"))
    .child(
      Stack.new().flex_1().min_w_0().spacing("xxs")
        .child(Row.new().spacing("sm").child(Text.new(title).size("lg").weight("semibold").min_w_0()).when(count > 0, (row) => row.child(Badge.new(String(count)))))
        .when(!!about, (stack) => stack.child(Text.new(about).size("sm").ink("muted").wrap())),
    );
  return HeaderBar.new().child(
    Row.new().flex_1().min_w_0().inset("lg", "md").spacing("sm")
      .when(id !== "docks", (bar) => bar.bg(Background.linear_gradient(105, primary, surface).opacity(0.1)))
      .child(Row.new().flex_1().min_w_0().spacing("sm").flex_wrap().child(heading).children(present(actions)))
      .child(IconButton.new(`${id}-close`, "close", "Close (Esc)").flex_none().on_click((_, cx) => void close(cx))),
  );
}

/** The strip under it, for a search, for what the list is cut down to, or for what is done less often. */
export const toolbar = (...children) => Stack.new().flex_none().child(Row.new().inset("lg", "sm").spacing("sm").flex_wrap().children(present(children))).child(Divider.new());

/** What scrolls under those. @param {"md" | "xl"} [space] between its cards */
export const body = (id, children, space = "md") => ScrollArea.new(id).child(Stack.new().inset("lg", "md").child(Stack.new().w_full().max_w(COLUMN).spacing(space).children(present(children))));

/** All of a dialog without a list on its left, on the ground that a chosen thing has in one with a list. */
export const page = (cx, ...parts) => Stack.new().size_full().bg(cx.theme().colors.background).children(present(parts));

/** A dialog with a list on its left. The detail has a `header` and a `body` of its own. */
export const split = (id, search) => ListDetailShell.new(id, "", search).list_width(...RAIL);

export const detail = (...parts) => Stack.new().size_full().children(present(parts));

/** The name of a part of the list on the left. */
export const railTitle = (name) => Row.new().inset("sm", "xs").child(Text.new(name.toUpperCase()).size("xs").weight("medium").ink("muted"));

export const railNote = (text) => Row.new().inset("sm", "xs").child(Text.new(text).size("sm").ink("muted").wrap());

/**
 * A thing in the list on the left.
 * @param {{ icon: string, name: string, about?: string, label?: string, selected?: boolean, disabled?: boolean, alert?: boolean, go: (cx: any) => void }} what `label`: what a screen reader says, `alert`: what is about it needs a look
 */
export const railRow = ({ icon, name, about = "", label = name, selected = false, disabled = false, alert = false, go }, ...marks) =>
  Row.new()
    .spacing("sm")
    .inset("sm", "xs")
    .label(label)
    .selected(selected)
    .disabled(disabled)
    .on_click((_, cx) => void go(cx))
    .child(Icon.new(icon).ink(selected ? "accent" : "muted"))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(name).weight(selected ? "semibold" : "normal").ink(selected ? "accent" : "primary").wrap(!about))
        .children(about ? [Text.new(about).size("xs").ink(alert ? "warning" : "muted")] : []),
    )
    .children(present(marks));

/** Rows that belong together, in one card under their name and how many there are. */
export const group = (name, count, ...rows) => SettingsGroup.new(count > 0 ? `${name} · ${count}` : name).children(present(rows));

/** Something in a card that is no row: buttons beside each other, or fields under each other. */
export const inside = (...children) => Stack.new().inset("lg", "md").spacing("md").children(present(children));
export const buttons = (...children) => Row.new().flex_wrap().spacing("sm").children(present(children));

/**
 * A thing in a card: what it is, what is known of it, and what is done with it.
 * @param {{ icon?: any, name: string, about?: string, label?: string, strong?: boolean, quiet?: boolean, mono?: boolean, selected?: boolean, disabled?: boolean, go?: ((cx: any) => void) | null }} what
 */
export const row = ({ icon, name, about = "", label = name, strong = false, quiet = false, mono = false, selected = false, disabled = false, go }, ...marks) =>
  Row.new()
    .spacing("sm")
    .inset("md", "sm")
    .when(!!go, (row) => row.label(label).selected(selected).disabled(disabled).on_click((_, cx) => void go?.(cx)))
    .children(present([icon]))
    .child(
      Stack.new()
        .flex_1()
        .min_w_0()
        .child(Text.new(name).weight(strong || selected ? "semibold" : "normal").ink(selected ? "accent" : quiet ? "secondary" : "primary").mono(mono).wrap())
        .children(about ? [Text.new(about).size("xs").ink("muted")] : []),
    )
    .children(present(marks));

/** More of a long list, once it is asked for. */
export const more = (id, left, show) => left > 0 && Button.new(id).label(`Show more (${left})`).size("sm").variant("ghost").on_click((_, cx) => (show(), cx.notify()));

/** What there is instead of a list with nothing in it. @param {any} [action] the button that gets the user on */
export const empty = (icon, title, text, action) => Stack.new().h(240).flex_none().child(EmptyState.new(title).icon(icon).description(text).when(!!action, (it) => it.action(action)));

// The open sessions while none is on screen: a card each, those that need the user first.

import { Badge, BrandMark, Button, Card, EmptyState, Icon, IconButton, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { run, setUi } from "deckhand";
import { may, send } from "./send.js";

/** @import { SessionId } from "../../lib/protocol.gen.js" */
/** @import { deckOf } from "./model.js" */

const GROUPS = [["needs", "Needs you"], ["working", "Working"], ["other", "Other sessions"]];

const newSession = () => setUi({ new_menu_open: true });

/** @param {ReturnType<typeof deckOf>} sessions @param {(what: { session: SessionId }) => void} close */
export function deck(sessions, close) {
  if (sessions.length === 0) return nothing();
  return Stack.new()
    .size_full()
    .child(
      Row.new()
        .flex_none()
        .inset("lg", "md")
        .child(Text.new("Deck").size("lg").weight("semibold").flex_1().min_w_0())
        .child(Button.new("deck-new").label("New session").icon("plus").variant("primary").on_click(newSession)),
    )
    .child(
      ScrollArea.new("deck").flex_1().min_h_0().child(
        Stack.new().inset("lg", "none").pb(24).spacing("lg").children(
          GROUPS.flatMap(([id, title]) => {
            const those = sessions.filter((one) => one.group === id);
            return those.length > 0 ? [Section.new(title).count(those.length).child(Row.new().flex_wrap().align("stretch").spacing("md").children(those.map((one) => card(one, close))))] : [];
          }),
        ),
      ),
    );
}

function card({ id, title, icon, place, tone, status, unread, pinned }, close) {
  const focus = () => void send({ type: "session.focus", session: id });
  return Card.new()
    .inset("none")
    .spacing("none")
    // as many beside each other as there is room for
    .flex_grow(1)
    .flex_shrink(1)
    .flex_basis(280)
    .min_w_0()
    .max_w(440)
    .child(
      Row.new()
        .label(`${title}, ${place}, ${status}`)
        .spacing("sm")
        .inset("md", "sm")
        .align("start")
        .disabled(!may("session.focus"))
        .on_click(focus)
        .child(Icon.new(icon).mt(2))
        .child(Stack.new().flex_1().min_w_0().spacing("xxs").child(Text.new(title).weight("medium")).child(Text.new(place).size("sm").ink("muted"))),
    )
    .child(
      Row.new()
        .spacing("xs")
        .inset("md", "none")
        .pb(8)
        .child(StatusPill.new(tone, status))
        .when(unread, (row) => row.child(Badge.new("Unread").tone("info")))
        .child(Stack.new().flex_1())
        .child(
          IconButton.new(`deck-pin-${id}`, pinned ? "star-fill" : "star", pinned ? `Unpin ${title}` : `Pin ${title}`)
            .size("sm")
            .variant("ghost")
            .disabled(!may("session.pin"))
            .on_click(() => void send({ type: "session.pin", what: { kind: "session", session: id }, pinned: !pinned })),
        )
        .child(Button.new(`deck-focus-${id}`).label("Focus").size("sm").variant("ghost").disabled(!may("session.focus")).on_click(focus))
        .child(IconButton.new(`deck-close-${id}`, "close", `Close ${title}`).size("sm").variant("ghost").disabled(!may("session.close")).on_click(() => close({ session: id }))),
    );
}

const nothing = () =>
  Stack.new()
    .size_full()
    .align("center")
    .justify("center")
    .child(BrandMark.new().size("lg"))
    .child(
      EmptyState.new("Nothing is open")
        .h("auto")
        .description("Start a session with an agent, or choose one on the left.")
        .action(
          Row.new()
            .spacing("sm")
            .flex_wrap()
            .justify("center")
            .child(Button.new("home-chat").label("New session").icon("plus").variant("primary").on_click(newSession))
            .child(Button.new("home-project").label("Open project").icon("folder-open").on_click(() => run("add_project")))
            .child(Button.new("home-palette").label("Command palette").icon("search").on_click(() => setUi({ palette_open: true }))),
        ),
    );

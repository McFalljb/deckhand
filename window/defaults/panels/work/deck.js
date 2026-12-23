// The open sessions while none is on screen: a card each, those that need the user first.

import { Badge, BrandMark, Button, Card, EmptyState, Icon, IconButton, Row, ScrollArea, Section, Stack, StatusPill, Text } from "deckhand-ui";
import { run, setUi } from "deckhand";
import { harnessOf, iconOf, sessionOf, statusOf } from "./model.js";
import { reopen, send } from "./send.js";

const GROUPS = [["needs", "Needs you"], ["working", "Working"], ["other", "Other sessions"]];
const NONE = Object.freeze([]);

/** What a card says of each session, flat; nothing while a session is on screen. */
export function deckOf(s) {
  if (sessionOf(s)) return NONE;
  const { items = [], machines = [] } = s.workspaces;
  return (s.sessions.open ?? NONE).filter((one) => !one.home).map((one) => {
    const project = items.find(({ id }) => id === one.project);
    const machine = one.machine ? machines.find(({ no }) => no === one.machine)?.name : "";
    const [tone, status] = statusOf(one);
    return {
      id: one.id,
      title: one.title || "Untitled session",
      icon: iconOf({ kind: one.agent, harness: harnessOf(one) }),
      place: [!project || project.group === "chats" ? "Chats" : project.name || project.label, machine].filter(Boolean).join(" · "),
      group: one.waiting || one.error || (one.question && !one.working) || one.unseen ? "needs" : one.working ? "working" : "other",
      tone,
      status,
      unread: one.unseen === true,
      pinned: one.pinned === true,
      chat: one.pi_session_id || "",
    };
  });
}

const newSession = () => setUi({ new_menu_open: true });

/** @param {ReturnType<typeof deckOf>} sessions @param {(what: { session: number }) => void} close */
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

function card({ id, title, icon, place, tone, status, unread, pinned, chat }, close) {
  const focus = () => reopen(id);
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
        .when(chat !== "", (row) =>
          row.child(
            IconButton.new(`deck-pin-${id}`, pinned ? "star-fill" : "star", pinned ? `Unpin ${title}` : `Pin ${title}`)
              .size("sm")
              .variant("ghost")
              .on_click(() => void send({ type: "set_pinned", pi_session_id: chat, pinned: !pinned })),
          ),
        )
        .child(Button.new(`deck-focus-${id}`).label("Focus").size("sm").variant("ghost").on_click(focus))
        .child(IconButton.new(`deck-close-${id}`, "close", `Close ${title}`).size("sm").variant("ghost").on_click(() => close({ session: id }))),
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

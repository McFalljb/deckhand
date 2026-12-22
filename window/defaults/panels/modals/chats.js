// The chats: those that are open, those that were, and a new one.

import { Button, EmptyState, FormModal, IconButton, InputState, OverlayState, Row, ScrollArea, SearchInput, Section, Stack } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { inner, send } from "../sidebar/act.js";
import { Prompt } from "../sidebar/dialogs.js";
import { hideRow, newChat, renameOpen, renameSaved } from "../sidebar/menus.js";
import { ago, harness, matches, placesOf, ranked, savedId, savedSessions, statusOf, titleOf } from "../sidebar/model.js";
import { focusOn, sessionRow, words } from "./parts.js";

const PAGE = 40;

/** The open chats, the last shown first, and the saved ones; of both those with every word of `query`. */
export function chatsOf({ open = [], saved = [], places }, query) {
  const mine = open.filter((s) => !s.home && !s.hidden && places.get(s.project)?.chats && matches(query, titleOf(s), harness(s)[1], statusOf(s)[1]));
  return { open: ranked(mine, "recent"), saved: savedSessions(saved, { places, query, pinned: false, hidden: false }) };
}

export class Chats {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.prompt = new Prompt();
    this.limit = PAGE;
    this.search = InputState.new("Search chats");
    this.search.on("change", (_, cx) => {
      this.limit = PAGE;
      cx.notify();
    });
    this.state = watch(
      host.whileOpen("chats", (s) => ({ items: s.workspaces.items, may: s.workspaces.allowed?.new_chat !== false, open: s.sessions.open, saved: s.sessions.chat_history, current: s.sessions.current })),
      shallow,
    );
  }

  opened() {
    this.search.focus();
  }

  closed() {
    this.prompt.modal.dismiss();
    this.search.set_value("");
  }

  go(request) {
    this.host.leave("chats", () => void send(request));
  }

  focus = (s) => this.go(focusOn(s.id));
  resume = (s) => this.go({ type: "open_session", project_id: s.project_id, pi_session_id: savedId(s) });

  /** The buttons of a row. `sid`: what the core knows it by, none before it is saved. */
  actions(key, s, sid, verb, act, rename) {
    const title = titleOf(s);
    return [
      ...(rename ? [IconButton.new(`chats-rename-${key}`, "pencil", `Rename ${title}`).size("sm").on_click(inner((cx) => this.prompt.open(cx, rename)))] : []),
      ...(sid ? [IconButton.new(`chats-hide-${key}`, "eye-off", `Hide ${title}. Nothing is deleted`).size("sm").on_click(inner(() => hideRow({ pi_session_id: sid }, true)))] : []),
      Button.new(`chats-go-${key}`).label(verb).size("sm").disabled(!!s.gone).on_click(inner(() => act(s))),
    ];
  }

  draw() {
    const { items, may, open: all, saved: history, current } = this.state.value;
    const query = this.search.value().trim();
    const { open, saved } = chatsOf({ open: all, saved: history, places: placesOf(items) }, query);
    const resumable = saved.find((s) => !s.gone);
    const list = Stack.new()
      .spacing("lg")
      .when(open.length > 0, (list) =>
        list.child(
          Section.new("Open")
            .count(open.length)
            .spacing("xxs")
            .children(
              open.map((s) =>
                sessionRow(s, { about: words(harness(s)[1], ago(s.shown_at)), verb: "Focus", go: () => this.focus(s), selected: s.id === current }, ...this.actions(s.id, s, s.pi_session_id, "Focus", this.focus, renameOpen(s))),
              ),
            ),
        ),
      )
      .when(saved.length > 0, (list) =>
        list.child(
          Section.new("Saved")
            .count(saved.length)
            .spacing("xxs")
            .children(
              saved
                .slice(0, this.limit)
                .map((s) => sessionRow(s, { about: words(harness(s)[1], ago(s.updated_ts)), verb: "Resume", go: () => this.resume(s), saved: true }, ...this.actions(`saved-${s.id}`, s, savedId(s), "Resume", this.resume, renameSaved(s)))),
            )
            .when(saved.length > this.limit, (section) =>
              section.child(
                Button.new("chats-more").label(`Show more (${saved.length - this.limit})`).size("sm").variant("ghost").on_click((_, cx) => {
                  this.limit += PAGE;
                  cx.notify();
                }),
              ),
            ),
        ),
      )
      .when(open.length + saved.length === 0, (list) =>
        list.child(Stack.new().h(260).flex_none().child(EmptyState.new(query ? `No chat matches “${query}”` : "No chats yet").icon("inbox").description(query ? "Try another word." : "A chat is an agent outside of your projects."))),
      );
    return FormModal.new(this.modal, "Chats")
      .description("Agents outside of your projects.")
      .width(760)
      .submit_label(query ? "Open first match" : "Open latest")
      .submit_disabled(!open[0] && !resumable)
      .on_submit(() => (open[0] ? this.focus(open[0]) : this.resume(resumable)))
      .child(
        Stack.new()
          .h(520)
          .spacing("md")
          .child(Row.new().flex_none().spacing("sm").child(Stack.new().flex_1().min_w_0().child(SearchInput.new(this.search).label("Search chats"))).child(Button.new("chats-new").label("New chat").icon("plus").variant("primary").disabled(!may).on_click(() => this.host.leave("chats", newChat))))
          .child(ScrollArea.new("chats-list").child(list)),
      );
  }
}

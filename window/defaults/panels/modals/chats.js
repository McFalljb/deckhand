// The chats: those that are open, those that were, and a new one.

import { Button, IconButton, InputState, OverlayState, SearchInput } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { inner, send } from "../sidebar/act.js";
import { Prompt } from "../sidebar/dialogs.js";
import { chatStarts, hideRow, newChat, renameOpen, renameSaved } from "../sidebar/menus.js";
import { ago, harness, matches, placesOf, ranked, savedId, savedSessions, statusOf, titleOf } from "../sidebar/model.js";
import { body, buttons, empty, frame, group, header, inside, more, page, toolbar } from "./chrome.js";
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
      host.whileOpen("chats", (s) => ({ items: s.workspaces.items, may: s.workspaces.allowed?.new_chat !== false, open: s.sessions.open, saved: s.sessions.chat_history, current: s.sessions.current, harnesses: s.settings.harnesses })),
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

  draw(cx) {
    const { items, may, open: all, saved: history, current } = this.state.value;
    const query = this.search.value().trim();
    const { open, saved } = chatsOf({ open: all, saved: history, places: placesOf(items) }, query);
    const resumable = saved.find((s) => !s.gone);
    const agents = query ? [] : chatStarts();
    const enter = () => void (open[0] ? this.focus(open[0]) : this.resume(resumable));
    // Enter in the search goes to the first of what it finds
    return frame(this.modal, "Chats", "feed")
      .submit_disabled(!open[0] && !resumable)
      .on_submit(enter)
      .child(
        page(
          cx,
          header(
            { id: "chats", icon: "inbox", title: "Chats", about: "Agents outside of your projects.", close: () => this.host.end("chats") },
            Button.new("chats-new").label("New chat").icon("plus").variant("primary").disabled(!may).on_click(() => this.host.leave("chats", newChat)),
          ),
          toolbar(SearchInput.new(this.search).label("Search chats").flex_1()),
          body("chats-list", [
            agents.length > 0 &&
              group("New chat with", 0, inside(buttons(agents.map(([id, name, icon, request]) => Button.new(`chats-start-${id}`).label(name).icon(icon).size("sm").disabled(!may).on_click(() => this.go(request)))))),
            open.length > 0 &&
              group(
                "Open",
                open.length,
                open.map((s) =>
                  sessionRow(s, { about: words(harness(s)[1], ago(s.shown_at)), verb: "Focus", go: () => this.focus(s), selected: s.id === current }, ...this.actions(s.id, s, s.pi_session_id, "Focus", this.focus, renameOpen(s))),
                ),
              ),
            saved.length > 0 &&
              group(
                "Saved",
                saved.length,
                saved
                  .slice(0, this.limit)
                  .map((s) => sessionRow(s, { about: words(harness(s)[1], ago(s.updated_ts)), verb: "Resume", go: () => this.resume(s), saved: true }, ...this.actions(`saved-${s.id}`, s, savedId(s), "Resume", this.resume, renameSaved(s)))),
              ),
            more("chats-more", saved.length - this.limit, () => (this.limit += PAGE)),
            open.length + saved.length === 0 && empty("inbox", query ? `No chat matches “${query}”` : "No chats yet", query ? "Try a different search." : agents.length ? "Choose an agent above to chat outside a project." : "Chats let you work with an agent outside a project."),
          ]),
        ),
      );
  }
}

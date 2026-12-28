// The chats: those that are open, those that were, and a new one.

import { Button, IconButton, InputState, OverlayState, SearchInput } from "deckhand-ui";
import { watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { matches } from "../sidebar/model.js";
import { body, buttons, empty, frame, group, header, inside, more, page, toolbar } from "./chrome.js";
import { Ask, about, byUse, harnessName, iconOf, inRow, isAtlas, launch, may, note, online, runsIn, savedOf, savedRow, send, sessionRow, shows, since, startsIn, statusOf, titleOf, unread, words } from "./parts.js";

/** @typedef {import("./parts.js").SessionRow} SessionRow */
/** @typedef {import("./parts.js").ConversationRow} ConversationRow */

const PAGE = 40;
const read = shows("sessions", "history", "tabs", "agents", "tools", "start", "atlas", "workspaces", "desk", "actions");

/** The open chats, the last used first, and the saved ones; of both those with every word of `query`. @param {ReturnType<typeof read>} v */
export function chatsOf(v, query) {
  // (without a project there are also folders that were opened by themselves: only files are in those, and no first tab)
  const mine = Object.values(v.sessions ?? {}).filter((s) => !s.project && s.main && !s.hidden && !isAtlas(v, s) && matches(query, titleOf(s), runsIn(v, s)[1], statusOf(s, online(v, s.session))[1]));
  return { open: byUse(mine), saved: savedOf(v, (c) => !c.project && matches(query, titleOf(c), harnessName(v, c.harness))) };
}

/** What asks for another title of a conversation. @param {SessionRow | ConversationRow} one */
const rename = (one) => ({ title: "Rename session", label: "Session name", submit: "Rename", value: titleOf(one), make: (title) => ({ type: "conversation.rename", conversation: one.conversation, title }) });

export class Chats {
  constructor(host) {
    this.host = host;
    this.modal = OverlayState.new("modal");
    this.prompt = new Ask();
    this.limit = PAGE;
    this.search = InputState.new("Search chats");
    this.search.on("change", (_, cx) => {
      this.limit = PAGE;
      cx.notify();
    });
    /** @type {{ readonly value: ReturnType<typeof read> }} */
    this.state = watch(host.whileOpen("chats", read), shallow);
  }

  opened() {
    this.search.focus();
  }

  closed() {
    this.prompt.modal.dismiss();
    this.search.set_value("");
  }

  /** @param {import("../../lib/store.js").PanelCommand} request */
  go(request) {
    this.host.leave("chats", () => void send(request));
  }

  focus = (/** @type {SessionRow} */ s) => this.go({ type: "session.focus", session: s.session });
  resume = (/** @type {ConversationRow} */ c) => this.go({ type: "session.open", conversation: c.conversation });

  /** The buttons of a row. `what`: the session or the conversation that it hides. @param {SessionRow | ConversationRow} one @param {import("../../lib/protocol.gen.js").Pinnable} what @param {() => void} act */
  actions(one, what, verb, act, off) {
    const [v, title, key] = [this.state.value, titleOf(one), what.kind === "session" ? what.session : one.conversation];
    return [
      ...(one.conversation ? [IconButton.new(`chats-rename-${key}`, "pencil", `Rename ${title}`).size("sm").disabled(!may(v, "conversation.rename")).on_click(inRow((cx) => this.prompt.open(cx, rename(one))))] : []),
      IconButton.new(`chats-hide-${key}`, "eye-off", `Hide ${title}. Nothing is deleted`).size("sm").disabled(!may(v, "session.hide")).on_click(inRow(() => void send({ type: "session.hide", what, hidden: true }))),
      Button.new(`chats-go-${key}`).label(verb).size("sm").disabled(off).on_click(inRow(act)),
    ];
  }

  openRow(/** @type {SessionRow} */ s) {
    const v = this.state.value;
    const go = () => this.focus(s);
    const how = { about: words(runsIn(v, s)[1], since(s.used)), verb: "Focus", go, off: v.offline, selected: s.session === v.desk?.session };
    return sessionRow(v, s, how, ...this.actions(s, { kind: "session", session: s.session }, "Focus", go, v.offline || s.missing));
  }

  savedRow(/** @type {ConversationRow} */ c) {
    const [v, go] = [this.state.value, () => this.resume(c)];
    const off = !may(v, "session.open");
    return savedRow(v, c, { about: words(harnessName(v, c.harness), since(c.changed)), verb: "Resume", go, off }, ...this.actions(c, { kind: "conversation", conversation: c.conversation }, "Resume", go, off || c.gone));
  }

  draw(cx) {
    const v = this.state.value;
    const query = this.search.value().trim();
    const { open, saved } = chatsOf(v, query);
    const [first, resumable] = [open.find((s) => !s.missing), may(v, "session.open") ? saved.find((c) => !c.gone) : undefined];
    const [agents, able] = [startsIn(v), may(v, "agent.start")];
    // a new one is with the agent that was started last
    const usual = agents.find((one) => one.harness === v.start.last) ?? agents[0];
    const known = v.sessions && v.history;
    const enter = () => (first ? this.focus(first) : resumable && this.resume(resumable));
    // Enter in the search goes to the first of what it finds
    return frame(this.modal, "Chats", "feed")
      .submit_disabled(v.offline || (!first && !resumable))
      .on_submit(enter)
      .child(
        page(
          cx,
          header(cx,
            { id: "chats", icon: "inbox", title: "Chats", about: about(v.offline, "Conversations outside projects"), close: () => this.host.end("chats") },
            Button.new("chats-new").label("New chat").icon("plus").variant("primary").disabled(!able || !usual).on_click(() => this.go(launch(usual.harness))),
          ),
          toolbar(SearchInput.new(this.search).label("Search chats").flex_1()),
          body("chats-list", [
            !query && agents.length > 0 && group("New chat with", 0, inside(buttons(agents.map(({ harness, name }) => Button.new(`chats-start-${harness}`).label(name).icon(iconOf(harness)).size("sm").disabled(!able).on_click(() => this.go(launch(harness))))))),
            !query && v.start && agents.length === 0 && note("No agent is ready to start a chat with. Settings › Harnesses says what each needs."),
            open.length > 0 && group("Open", open.length, open.map((s) => this.openRow(s))),
            saved.length > 0 && group("Saved", saved.length, saved.slice(0, this.limit).map((c) => this.savedRow(c))),
            more("chats-more", saved.length - this.limit, () => (this.limit += PAGE)),
            !known && unread("inbox"),
            known && open.length + saved.length === 0 && empty("inbox", query ? `No chat matches “${query}”` : "No chats yet", query ? "Try a different search." : agents.length ? "Choose an agent above to chat outside a project." : "Set up an agent to start a conversation."),
          ]),
        ),
      );
  }
}

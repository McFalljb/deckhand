// The comments that the agents of the session on screen have not got: how many, which, and what is done with them. The views
// have only how many there are, so the comments themselves are asked for, and again whenever that is another number.

import { div } from "gpui-kit";
import { Button, IconButton, Row, Stack, TextArea, TextAreaState } from "deckhand-ui";
import { command, setUi, store } from "deckhand";
import { plural } from "../../lib/words.js";
import { went } from "../settings/model.js";
import { act, line, note } from "./line.js";
import { sessionOf } from "./model.js";
import { follow, may, send } from "./send.js";

/** @import { CommentId, CommentRow, SessionId, TabId } from "../../lib/protocol.gen.js" */
/** @import { Session, Tab } from "./model.js" */
/** @typedef {import("gpui-kit").Context | import("gpui-kit").AsyncContext} Cx */

export class Comments {
  /** In the view's `init`. @param {Cx} cx one that is good across an `await` */
  constructor(cx) {
    this.cx = cx;
    /** Those of `of`, as the core said them last. @type {CommentRow[]} */
    this.rows = [];
    /** @type {SessionId | undefined} */
    this.of = undefined;
    this.reads = 0; // which reading is the last
    this.listing = false; // they are shown
    /** The one that is being written again. @type {CommentId | ""} */
    this.editing = "";
    this.editGen = 0; // which opening of the field this is
    this.text = TextAreaState.new("Comment");
    this.text.on("change", (_, cx) => cx.notify());
    const unsent = follow((s) => {
      const session = sessionOf(s);
      return session?.unsent > 0 && may("comment.list", s) ? `${session.id} ${session.unsent}` : "";
    }, (some) => some && this.read(/** @type {SessionId} */ (some.split(" ")[0])));
    if (unsent.value) void this.read(/** @type {SessionId} */ (unsent.value.split(" ")[0]));
    // a comment's marker on a page was clicked, `{ tab, comment, n }`: `n` counts (`ui` is another object after every change)
    const asked = follow((s) => /** @type {{ n?: number } | undefined} */ (s.ui.comment_ask)?.n, (n) => n && this.cx.spawn((cx) => this.asked(cx)));
    if (asked.value) this.cx.spawn((cx) => this.asked(cx));
  }

  /** @param {SessionId} session */
  async read(session) {
    if (!may("comment.list")) return;
    const turn = ++this.reads;
    const ended = await command({ type: "comment.list", session });
    // (what can't be read is still counted, and asked for again with `Show`)
    if (turn !== this.reads || ended.end !== "ok") return;
    Object.assign(this, { rows: ended.reply.comments, of: session });
    this.cx.notify();
  }

  /** @param {Session} session @param {Tab | undefined} tab the one in front */
  render(session, tab) {
    const all = session.unsent;
    if (all === 0) return [];
    const rows = this.of === session.id ? this.rows : [];
    const own = tab ? rows.filter((one) => one.tab === tab.id && !one.resolved).length : 0;
    return [
      line(`${plural(all, "comment")} not sent yet`)
        .child(
          Button.new("comments-show").label(this.listing ? "Hide" : "Show").size("sm").variant("ghost").disabled(!this.listing && !may("comment.list")).on_click((_, cx) => {
            Object.assign(this, { listing: !this.listing, editing: "" });
            if (this.listing) void this.read(session.id); // one that was written again elsewhere is counted as before
            cx.notify();
          }),
        )
        .when(own > 0 && own < all, (row) => row.child(act("comments-send-tab", tab.shows.kind === "browser" ? "Send this page's" : "Send this tab's", { type: "comment.send", session: session.id, which: { tab: tab.id } })))
        .child(act("comments-send", "Send now", { type: "comment.send", session: session.id, which: { all: true } })),
      ...(this.listing ? rows.map((one) => this.comment(one)) : []),
    ];
  }

  /** @param {CommentRow} comment */
  comment({ comment: id, session, text, path, line: at, resolved, shortened }) {
    if (this.editing === id) {
      const typed = this.text.value().trim();
      const off = typed === "" || !may("comment.edit");
      const field = div().id("comment-field");
      field.on_key_down(({ keystroke }, cx) => {
        if (keystroke === "escape") this.edit(cx, "");
        else if (keystroke === "cmd-enter" && !off) this.save(cx, session, id, typed);
        else return;
        cx.stop_propagation();
      });
      return Stack.new()
        .spacing("xs")
        .inset("sm", "none")
        .child(field.child(TextArea.new(this.text).label("Comment").height(64)))
        .child(
          Row.new()
            .spacing("xs")
            .justify("end")
            .child(Button.new("comment-cancel").label("Cancel").size("sm").variant("ghost").on_click((_, cx) => this.edit(cx, "")))
            .child(Button.new("comment-save").label("Save").size("sm").disabled(off).on_click((_, cx) => this.save(cx, session, id, typed))),
        );
    }
    return Row.new()
      .spacing("xs")
      .inset("sm", "none")
      .child(note(path ? `${path}${at ? `:${at}` : ""} · ${text}` : text, resolved ? "muted" : "secondary").flex_1().min_w_0())
      // its paths were shortened for this viewer: saved, it would lose them
      .when(!shortened, (row) => row.child(IconButton.new(`comment-edit-${id}`, "pencil", "Edit comment").size("sm").variant("ghost").disabled(!may("comment.edit")).on_click((_, cx) => this.edit(cx, id, text))))
      .child(IconButton.new(`comment-delete-${id}`, "delete", "Delete comment").size("sm").variant("ghost").disabled(!may("comment.delete")).on_click(() => void this.delete(session, id)));
  }

  async delete(session, id) {
    if (went(await send({ type: "comment.delete", comment: id })) && sessionOf(store.getState())?.id === session) await this.read(session);
  }

  /** Opens the comment whose marker was clicked, once its tab is in front. */
  async asked(cx) {
    const ask = /** @type {{ tab: TabId, comment: CommentId, n: number }} */ (store.getState().ui.comment_ask);
    const isLast = () => /** @type {{ n?: number } | undefined} */ (store.getState().ui.comment_ask)?.n === ask.n;
    if (!went(await send({ type: "tab.focus", tab: ask.tab }, isLast)) || !isLast()) return;
    const session = store.getState().views.tabs?.[ask.tab]?.session;
    if (session) await this.read(session);
    if (!isLast()) return;
    const comment = this.of === session && this.rows.find((one) => one.comment === ask.comment);
    if (comment && !comment.shortened) {
      this.listing = true;
      if (this.editing !== ask.comment) this.edit(cx, ask.comment, comment.text); // (what is typed for it already stays)
      else this.text.focus();
    }
    // whoever told of the change is who `cx` goes with, so its `notify` may draw another view: this draws this one
    setUi({ comment_ask: null });
  }

  /** @param {Cx} cx @param {CommentId | ""} id */
  edit(cx, id, text = "") {
    this.editing = id;
    this.editGen += 1;
    this.text.set_value(text);
    if (id) this.text.focus();
    cx.notify();
  }

  /** By the time the core answers the field may have been opened anew, or typed in: then it stays. @param {Cx} cx @param {SessionId} session @param {CommentId} id @param {string} text */
  save(cx, session, id, text) {
    const { editGen } = this;
    cx.spawn(async (cx) => {
      if (!went(await send({ type: "comment.edit", comment: id, text }))) return;
      if (editGen === this.editGen && this.text.value().trim() === text) this.edit(cx, "");
      if (sessionOf(store.getState())?.id === session) await this.read(session);
    });
  }
}

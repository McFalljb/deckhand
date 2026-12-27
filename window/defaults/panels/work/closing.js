// Closing a tab or a session. Nothing goes with it that the user didn't agree to: what would be lost the core says by refusing,
// one kind after the other, so this asks and sends again until the core has no question left. (What runs in it the core asks
// about by itself, as before any command.)

import { Button, FormModal, OverlayState, Row, Stack, Text } from "deckhand-ui";
import { setUi, store, toast } from "deckhand";
import { nameIn } from "./model.js";
import { follow, may, send } from "./send.js";

/** @import { DocDecision, DocRow, SessionId, TabId } from "../../lib/protocol.gen.js" */
/** @import { DeckhandState } from "../../lib/store.js" */

/** What closes. @typedef {{ tab: TabId, session?: undefined } | { session: SessionId, tab?: undefined }} Closes */
/** What the user has decided already. @typedef {{ comments?: "send" | "drop", unsaved?: DocDecision[] }} Decided */
/** What they are asked. `docs`: those with text that isn't in their files, with the revision that they are asked about; without any it is about comments. @typedef {{ what: Closes, decided: Decided, docs?: DocRow[] }} Asks */

const request = (/** @type {Closes} */ what, /** @type {Decided} */ decided) => (what.tab ? /** @type {const} */ ({ type: "tab.close", tab: what.tab, ...decided }) : /** @type {const} */ ({ type: "session.close", session: what.session, ...decided }));
const isThere = (/** @type {DeckhandState} */ { views }, /** @type {Closes} */ what) => Boolean(what.tab ? views.tabs?.[what.tab] : views.sessions?.[what.session]);

/** The documents with unsaved text that no other tab shows. @param {DeckhandState} s @param {Closes} what */
function unsavedIn({ views }, what) {
  const tabs = what.tab ? [what.tab] : (views.sessions?.[what.session]?.tabs ?? []);
  return Object.values(views.docs ?? {}).filter((doc) => doc.saved !== doc.rev && doc.tabs.length > 0 && doc.tabs.every((tab) => tabs.includes(tab)));
}

export class Closing {
  /** In the view's `init`. @param {import("gpui-kit").Context} cx one that is good across an `await` */
  constructor(cx) {
    this.cx = cx;
    this.form = OverlayState.new("modal");
    /** @type {Asks | null} */
    this.asks = null;
    this.gen = 0; // which close is the last
    // one that was closed elsewhere, or by itself: its question goes with it
    follow((s) => this.asks !== null && !isThere(s, this.asks.what), (gone) => gone && this.form.dismiss());
    // A key or a menu of the window's closed something, and the core refused that for what would be lost: `{ tab }` or
    // `{ session }`, and `n`, which counts. It is asked for once more, so that what is asked about is what is so now.
    const asked = follow((s) => /** @type {{ n?: number } | undefined} */ (s.ui.close_ask)?.n, (n) => n && this.askedFor());
    if (asked.value) this.askedFor(); // since before the panel was there
  }

  askedFor() {
    const what = /** @type {Closes} */ (store.getState().ui.close_ask);
    this.cx.spawn(async () => {
      setUi({ close_ask: null });
      await this.close(what);
    });
  }

  /** @param {Closes} what @param {Decided} [decided] */
  async close(what, decided = {}) {
    const turn = ++this.gen;
    const ended = await send(request(what, decided), () => turn === this.gen);
    if (turn !== this.gen) return ended;
    const code = ended.end === "refused" ? ended.refusal.code : "";
    const docs = code === "unsaved_changes" ? unsavedIn(store.getState(), what) : undefined;
    if (code === "unsent_comments" || docs?.length > 0) {
      this.asks = { what, decided, docs };
      this.form.open();
      this.cx.notify();
    } else if (docs && ended.end === "refused") toast(ended.refusal.message, "danger"); // it has some that isn't seen here
    return ended;
  }

  render() {
    const { asks } = this;
    const { what, decided, docs } = asks ?? {};
    const answer = (/** @type {Decided} */ more) => {
      this.form.commit();
      void this.close(what, { ...decided, ...more });
    };
    const able = Boolean(asks) && may(request(what, decided).type);
    const kept = (/** @type {DocDecision["then"]} */ then) => answer({ unsaved: docs.map(({ doc, rev }) => ({ doc, rev, then })) });
    const [title, about, label, go, drop] = docs
      ? ["Save what you changed?", "This is not in its files yet, and no other tab shows it.", "Save and close", () => kept("save"), () => kept("discard")]
      : what?.tab
        ? ["Send this tab's comments first?", "The agent has not got the comments you made here.", "Send and close", () => answer({ comments: "send" }), () => answer({ comments: "drop" })]
        : ["Drop this session's comments?", "The agent has not got the comments you made. They go with the session.", "Drop and close", () => answer({ comments: "drop" }), null];
    return FormModal.new(this.form, title)
      .description(about)
      .submit_label(label)
      .submit_disabled(!able)
      .on_submit(() => go())
      .when(drop !== null, (modal) => modal.footer_action(Button.new("close-drop").label(docs ? "Discard and close" : "Drop and close").variant("danger").disabled(!able).on_click(() => drop())))
      .when(docs !== undefined, (modal) => modal.child(Stack.new().spacing("xs").children(docs.map(({ path }) => Row.new().child(Text.new(nameIn(path)).mono())))))
      // (by the time it hears of that it may ask for the next thing)
      .on_close(() => void (this.asks === asks && (this.asks = null)));
  }
}

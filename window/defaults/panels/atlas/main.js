// Atlas's pages: its inbox, its memory and its log. They are over the work area while something asks for
// one of them. Atlas's chat is not one of them: its terminal is in the work area, under the same bar
// (`bar.js`), and this page steps aside for it.

import { View, div } from "gpui-kit";
import { Area, IconButton, Row, Stack, WorkspacePage } from "deckhand-ui";
import { command, run, setUi, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { isOffline, may, send, shows } from "../modals/parts.js";
import { whyNot, went } from "../settings/model.js";
import { watchTitle } from "../sidebar/title.js";
import { TABS, bar, waitsOf } from "./bar.js";
import { Inbox } from "./inbox.js";
import { Log } from "./log.js";
import { Memory } from "./memory.js";
import { line, press } from "./words.js";

/** @typedef {import("../../lib/store.js").DeckhandState} State */
/** @typedef {import("../../lib/store.js").PanelCommandName} Name */
/** @typedef {import("gpui-kit").Context} Context */
/** @template {Name} T @typedef {import("../../lib/protocol.gen.js").Commands[T]["reply"]} Reply */
/** What a page read by itself: the last answer, why there is no newer one, and whether one is on its way. @template {Name} T @typedef {{ reply?: Reply<T>, problem?: string, asked: number }} Got */

const IDS = TABS.map(([id]) => id);
const CHAT = "atlas:chat";
const PAGES = ["jobs", "all_jobs", "services"]; // the left columns that are a page under this one

// (not `agents` and `projects`, which move all the time: their names are looked up as something is drawn)
const read = shows("atlas", "attention", "library", "plugins", "workspaces", "tools", "start", "settings", "actions");
/** @typedef {ReturnType<typeof read>} Read */

const focusOf = (/** @type {State} */ { views }) => views.navigation?.focus ?? "";

/** The page the core asks for, "" for none of them. @param {State} s */
export function wanted(s) {
  const focus = focusOf(s);
  if (focus === CHAT) return "";
  return TABS.find(([, , widget]) => widget === focus)?.[0] ?? (focus.split(":")[0] === "atlas" ? "inbox" : "");
}

/** The tab in front in Atlas's session. @param {State} s */
const activeOf = ({ views: { atlas, sessions } }) => sessions?.[atlas?.session]?.active;

/** The page whose tab is in front in Atlas's session, "" for any other tab. @param {State} s */
function frontOf(s) {
  const shown = s.views.tabs?.[activeOf(s)]?.shows;
  return shown?.kind === "atlas" ? shown.page : "";
}

/** What decides whether it shows, and which page. @param {State} s */
const placeOf = (s) => ({
  focus: focusOf(s),
  left: s.views.desk?.left_tab, // `undefined`: the core said nothing yet
  home: s.views.desk?.atlas_open === true,
  wants: wanted(s),
  front: frontOf(s),
  asked: s.ui.atlas_open === true,
  mods: s.ui.plugins_open === true,
  session: s.views.desk?.session ?? "",
  tab: String(s.ui.atlas_tab),
});

/** When what the pages read by themselves has something new. @param {State} s */
const newsOf = (s) => [isOffline(s), s.views.atlas?.last_change, s.views.atlas?.proposals.length, waitsOf(s)].join();

export default class Atlas extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.atlasWidth = Infinity;
    this.cx = cx;
    this.tab = "inbox"; // the one that was asked for last
    this.on = ""; // the one that is shown, "" while this is closed
    this.turn = 0; // of where the user went: an answer from before that is not for what is there now
    /** @type {Partial<ReturnType<typeof placeOf>>} */
    this.was = {}; // what `follow` read last
    this.claimed = []; // the focuses this page asked for itself, until the core tells of them
    this.dismissedFocus = ""; // stale core focus dismissed locally while offline/disallowed
    this.news = ""; // what the page that is shown has read
    /** @type {{ rules?: Got<"agent.rule.list">, changes?: Got<"ledger.list">, adoptions?: Got<"library.adoptions">, rejected?: Got<"proposal.rejected"> }} */
    this.got = {};
    this.reads = 0; // of what the pages asked for
    this.sending = new Set(); // what was pressed and has no answer yet

    // `follow` changes the store itself, so it waits for the end of the change it hears of: that is still before the draw.
    const followOf = (s) => JSON.stringify([placeOf(s), newsOf(s)]);
    let followKey = followOf(store.getState());
    // Closed and staying closed: one constant, so that nothing the core says draws it.
    this.state = watch((s) => {
      const next = followOf(s);
      if (next !== followKey) {
        followKey = next;
        void Promise.resolve().then(() => this.follow());
      }
      return this.on || s.ui.atlas_open === true || wanted(s) ? read(s) : null;
    }, shallow);

    this.pages = { inbox: new Inbox(this, cx), memory: new Memory(this, cx), log: new Log(this) };
    this.follow();
  }

  /** What there is of the core's views. @returns {Partial<Read>} */
  get views() {
    return this.state.value ?? {};
  }

  /** Reads from the state whether it shows, and which tab. Home by itself is Atlas's chat, which is no page of this. */
  follow() {
    const state = store.getState();
    const { was } = this;
    const now = (this.was = placeOf(state));

    if (now.focus !== this.dismissedFocus) this.dismissedFocus = "";
    const wants = now.focus === this.dismissedFocus ? "" : now.wants;
    if (now.home && now.front !== was.front) {
      if (now.front) return this.pick(now.front);
      if (was.home && (now.asked || wants)) return this.chat(false); // from a page's tab to another of Atlas's own
    }
    // Atlas's session, whatever page was over the work: the tab in front there (⌘J has the chat's own come there), or the chat for one that is a page
    if (now.home && was.home === false && !wants && (now.asked || now.front)) return this.chat(now.front !== "");

    const mine = now.focus === was.focus ? -1 : this.claimed.lastIndexOf(now.focus);
    if (mine >= 0) this.claimed.splice(0, mine + 1);
    else if (wants && wants !== was.wants) this.tab = wants;
    if (IDS.includes(now.tab) && (now.tab !== was.tab || (now.asked && !was.asked))) this.tab = now.tab;

    // the core went on to Jobs, Services, Mods, or a session that is not Atlas's, which are under this page
    const isHome = now.home || now.session === state.views.atlas?.session;
    const moved = was.left !== undefined;
    const otherTab = moved && ((now.left !== was.left && [...PAGES, "plugins"].includes(now.left)) || (now.focus !== was.focus && now.focus === "services") || (now.mods && !was.mods));
    const otherSession = moved && now.session !== was.session && now.session !== "" && !isHome && !wants;
    // ⌘J, or the Deck view, with a page of its bar over it: no other session may say so
    const leftHome = was.home && !now.home && was.asked && !wants;
    if (otherTab || otherSession || leftHome) return this.away();
    if (now.focus === CHAT && was.focus !== CHAT) return this.chat();
    this.show(now.asked || wants ? this.tab : "");
  }

  show(tab) {
    const before = this.on;
    // a form that is open holds a draft, and the window under it takes no input: it is finished first
    if (tab !== before && !this.pages[before]?.busy?.()) {
      this.on = tab;
      if (tab) this.turn += 1;
      if (before) this.pages[before].hidden();
      if (tab) {
        // Jobs or Services is not left open under this: it would come back when this closes, and the core would take asking for it as nothing new
        if (!before && PAGES.includes(store.getState().views.desk?.left_tab)) void this.point({ type: "view.left_tab", tab: "sessions", keep_layout: true });
        // a field or a prompt that has the core's focus keeps it
        if (before || !focusOf(store.getState())) this.claim(TABS.find(([id]) => id === tab)[2]);
      }
      this.cx.notify();
    }
    const news = this.on && `${this.on} ${newsOf(store.getState())}`;
    if (news && news !== this.news && !isOffline(store.getState())) this.pages[this.on].read?.(this.cx);
    this.news = news;
  }

  /** Moves the core's focus to `widget`. */
  claim(widget) {
    if (widget === (this.claimed.at(-1) ?? focusOf(store.getState()))) return;
    this.claimed.push(widget);
    void this.point({ type: "view.focus", widget }).then((done) => void (done || (this.claimed = [])));
  }

  /** Tells the core what is in front here. Without a link or permission nothing is sent. @param {import("../../lib/store.js").PanelCommand} request */
  async point(request) {
    return may(read(store.getState()), request.type) && went(await send(request));
  }

  /** What was asked for meanwhile can show: a form of a page closed, or a page. */
  settled(cx) {
    this.follow();
    cx.notify();
  }

  /** @param {string} id one of `IDS` of the bar */
  pick(id) {
    if (id === "chat") return this.chat();
    this.dismissedFocus = "";
    this.tab = id;
    setUi({ atlas_open: true, atlas_tab: id });
    this.follow();
  }

  /** Takes back everything that keeps it open; `home`: whether Home goes with it. */
  close(home = true) {
    const state = store.getState();
    const { focus, home: isHome } = placeOf(state);
    this.turn += 1;
    setUi({ atlas_open: false });
    if (wanted(state) || focus === CHAT || (this.claimed.length > 0 && !["jobs", "services"].includes(focus.split(":")[0]))) {
      this.claimed = [];
      if (!may(read(state), "view.focus") && wanted(state)) this.dismissedFocus = focus;
      void this.point({ type: "view.focus", widget: "" });
    }
    if (home && isHome) void this.point({ type: "atlas.show", open: false });
    this.show("");
  }

  /** Closes it for something else, and leaves Home as it is. */
  away() {
    this.close(false);
    this.settled(this.cx);
  }

  /** Goes on to something else: a session, Settings, a page of the browser. @param {import("../../lib/store.js").PanelCommand} request */
  leave(request) {
    if (!may(read(store.getState()), request.type)) return;
    this.away();
    void send(request);
  }

  /** Atlas's chat: Home's session, in the work area. `front`: the chat's own tab too, not the one that is there. */
  chat(front = true) {
    const state = store.getState();
    const cur = read(state);
    const before = this.on;
    this.close(false);
    this.settled(this.cx);
    const { turn } = this;
    // (the page comes back if there is no chat, unless the user went on meanwhile)
    if (may(cur, "atlas.show")) void send({ type: "atlas.show", open: true }).then((ended) => void (!went(ended) && before && turn === this.turn && this.pick(before)));
    const { tab } = state.views.atlas ?? {};
    const active = activeOf(state);
    if (front && tab && active && active !== tab && may(cur, "tab.focus")) void send({ type: "tab.focus", tab });
  }

  // ---- what its pages send and read ----

  /** Whether this window may send it now. @param {Name} type */
  can(type) {
    return may(/** @type {Read} */ (this.views), type);
  }

  /** Sends what was pressed, once: `key` is what waits for the answer. `done` hears that. @template {Name} T @param {Context} cx @param {import("../../lib/store.js").PanelCommand<T>} request @param {string} key @param {(reply: Reply<T>, cx: Context) => void} [done] */
  send(cx, request, key, done) {
    if (this.sending.has(key) || !may(read(store.getState()), request.type)) return;
    this.sending.add(key);
    cx.notify();
    cx.spawn(async (cx) => {
      const ended = await send(request);
      this.sending.delete(key);
      if (ended.end === "ok") done?.(ended.reply, cx);
      cx.notify();
    });
  }

  /** The button for that. One that can't be sent now, or is on its way, can't be pressed. @template {Name} T @param {string} id @param {string} label @param {import("../../lib/store.js").PanelCommand<T>} request @param {(reply: Reply<T>, cx: Context) => void} [done] */
  act(id, label, request, done, key = id) {
    return press(id, label, (cx) => this.send(cx, request, key, done)).disabled(this.sending.has(key) || !this.can(request.type));
  }

  /** Reads a list into `got`. Only the answer to the last question counts, and one that can't be read leaves the one before. @param {Context} cx @param {keyof Atlas["got"]} what @param {import("../../lib/store.js").PanelCommand} request @param {(reply: object, before?: object) => object} join */
  read(cx, what, request, join = (reply) => reply) {
    if (!may(read(store.getState()), request.type)) return;
    const [before, asked] = [this.got[what], (this.reads += 1)];
    Object.assign(this.got, { [what]: { ...before, asked } });
    cx.spawn(async (cx) => {
      const ended = await command(request);
      if (this.got[what].asked !== asked) return;
      Object.assign(this.got, { [what]: { reply: ended.end === "ok" ? join(ended.reply, before?.reply) : before?.reply, problem: whyNot(ended), asked: 0 } });
      cx.notify();
    });
  }

  // ---- drawing ----

  get compact() {
    return this.atlasWidth < 720;
  }

  render() {
    if (!this.on) return div().hidden();
    const { atlas, offline } = this.views;
    const page = this.pages[this.on];
    const keep = (_, cx) => cx.stop_propagation(); // what is under the page hears nothing of the mouse
    const top = bar(
      this,
      { name: atlas?.name, on: this.on, waits: this.pages.inbox.count(), go: (id) => this.pick(id), back: () => this.close() },
      IconButton.new("atlas-inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")),
    );
    const notes = [offline && "Not connected: this is how it was.", atlas?.notes_problem].filter(Boolean);
    return div()
      .size_full()
      .on_mouse_down("left", keep)
      .on_mouse_down("right", keep)
      .on_scroll_wheel(keep)
      .child(
        Area.new("atlas")
          .size_full()
          .child(
            WorkspacePage.new("atlas-page", [])
              .top_bar(top)
              .when(this.on === "inbox" && !this.compact, (el) => el.right_rail(this.pages.inbox.rail(), 280))
              .child(
                Stack.new()
                  .size_full()
                  .spacing("none")
                  .children(notes.map((text) => Row.new().inset("lg", "sm").child(line(text, "warning"))))
                  .child(Stack.new().flex_1().min_h_0().child(page.render())),
              ),
          )
          .children(page.overlays?.() ?? []),
      );
  }
}

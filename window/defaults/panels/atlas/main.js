// Atlas's pages: its inbox, its memory and its log. They are over the work area while something asks for
// one of them. Atlas's chat is not one of them: Home's terminal is in the work area, under the same bar
// (`bar.js`), and this page steps aside for it.

import { View, div } from "gpui-kit";
import { Area, IconButton, Row, Stack, WorkspacePage } from "deckhand-ui";
import { run, setUi, store, toast, watch } from "deckhand";
import { ask } from "./ask.js";
import { TABS, bar, pageOf } from "./bar.js";
import { Inbox } from "./inbox.js";
import { Log } from "./log.js";
import { Memory } from "./memory.js";
import { line } from "./words.js";

const IDS = TABS.map(([id]) => id);
const CHAT = "atlas:chat";
const PAGES = ["jobs", "all_jobs", "services"]; // the left columns that are a page under this one

/** The core's focus as `set_focus` takes it. */
const focusOf = ({ navigation }) => [navigation.focus_widget, navigation.focus_target].filter(Boolean).join(":");

/** The page the core asks for, "" for none of them. */
export function wanted(s) {
  const focus = focusOf(s);
  if (focus === CHAT) return "";
  return TABS.find(([, , widget]) => widget === focus)?.[0] ?? (s.navigation.focus_widget === "atlas" ? "inbox" : "");
}

/** The tab in front in Atlas's session. */
const activeOf = ({ sessions }) => sessions.open?.find((one) => one.id === sessions.home)?.active_tab;

/** The page whose tab is in front in Atlas's session, "" for any other tab. */
function frontOf(s) {
  const { tabs } = /** @type {any} */ (s);
  const active = activeOf(s);
  return active ? pageOf(tabs?.items?.find((tab) => tab.id === active)) : "";
}

export default class Atlas extends View {
  init(_, cx) {
    this.cx = cx;
    this.tab = "inbox"; // the one that was asked for last
    this.on = ""; // the one that is shown, "" while this is closed
    this.aside = false; // Home stays on screen without this page over it, until it is left
    this.told = store.getState().ui.atlas_aside === true; // what the window was told last of that
    this.was = {}; // what `follow` read last
    this.claimed = []; // the focuses this page asked for itself, until the core tells of them

    // What decides whether it shows, for a new draw. `follow` changes the store itself, so it waits for
    // the end of the change it hears of: that is still before the draw.
    const followOf = (s) => JSON.stringify([s.ui.atlas_open, s.ui.atlas_tab, s.atlas.open, focusOf(s), s.navigation.left_tab, s.ui.mods_open, s.sessions.current ?? 0, frontOf(s)]);
    let followKey = followOf(store.getState());
    watch((s) => {
      const next = followOf(s);
      if (next !== followKey) {
        followKey = next;
        void Promise.resolve().then(() => this.follow());
      }
      // Closed and staying closed: return one constant so switching sessions does not redraw Atlas.
      return this.on || s.ui.atlas_open === true || s.atlas.open === true || wanted(s) ? next : "";
    });
    this.state = watch((s) => s.atlas);
    this.settings = watch((s) => s.settings);

    this.pages = { inbox: new Inbox(this, cx), memory: new Memory(this, cx), log: new Log(this) };
    this.follow();
  }

  /**
   * Reads from the state whether it shows, and which tab, and tells the window when Home is on screen
   * without this page over it: `ui.atlas_aside`, which `Shell::page_open` reads.
   */
  follow() {
    this.read();
    const aside = this.aside && !this.on;
    // by what this said last, not by what is there: with another of this over the store, as after a reload, each would undo the other's for ever
    if (aside === this.told) return;
    this.told = aside;
    setUi({ atlas_aside: aside });
  }

  read() {
    const state = store.getState();
    const { was } = this;
    const now = {
      focus: focusOf(state),
      left: state.navigation.left_tab,
      home: state.atlas.open === true,
      wants: wanted(state),
      front: frontOf(state),
      asked: state.ui.atlas_open === true,
      mods: state.ui.mods_open === true,
      session: state.sessions.current ?? 0,
      tab: String(state.ui.atlas_tab),
    };
    this.was = now;
    if (was.home && !now.home) this.aside = false;

    if (now.home && was.home && now.front !== was.front) {
      if (now.front) Object.assign(this, { tab: now.front, aside: false });
      else if (!this.aside) return this.chat(false); // from a page's tab to another of Atlas's own
    }

    const mine = now.focus === was.focus ? -1 : this.claimed.lastIndexOf(now.focus);
    if (mine >= 0) this.claimed.splice(0, mine + 1);
    else if (now.wants && now.wants !== was.wants) this.tab = now.wants;
    if (IDS.includes(now.tab) && (now.tab !== was.tab || (now.asked && !was.asked))) this.tab = now.tab;

    // the core went on to Jobs, Services, Mods, or a non-Home session, which are under this page
    const isHome = now.home || state.sessions.open?.some((one) => one.id === now.session && one.home === true);
    const otherTab = was.focus !== undefined && ((now.left !== was.left && [...PAGES, "mods"].includes(now.left)) || (now.focus !== was.focus && now.focus === "services") || (now.mods && !was.mods));
    const otherSession = was.focus !== undefined && now.session !== was.session && now.session > 0 && !isHome && !now.wants;
    // ⌘J, or the Deck view, with a page of its bar over it: no other session may say so
    const leftHome = was.home && !now.home && was.asked && !now.wants;
    if (otherTab || otherSession || leftHome) return this.away();
    if (now.focus === CHAT && was.focus !== CHAT) return this.chat();
    this.show(now.asked || now.wants || (now.home && !this.aside) ? this.tab : "");
  }

  show(tab) {
    const before = this.on;
    // a form that is open holds a draft, and the window under it takes no input: it is finished first
    if (tab === before || this.pages[before]?.busy?.()) return;
    this.on = tab;
    if (before) this.pages[before].hidden();
    if (!tab) return;
    // Jobs or Services is not left open under this: it would come back when this closes, and the core would take asking for it as nothing new
    if (!before && PAGES.includes(store.getState().navigation.left_tab)) ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true });
    this.pages[tab].shown(this.cx);
    // the core gathers most of this only for who has its focus; a field or a prompt that has it keeps it
    if (before || !focusOf(store.getState())) this.claim(TABS.find(([id]) => id === tab)[2]);
  }

  /** Moves the core's focus to `widget`. */
  claim(widget) {
    if (widget === (this.claimed.at(-1) ?? focusOf(store.getState()))) return;
    this.claimed.push(widget);
    ask(this.cx, { type: "set_focus", widget }, undefined, (why) => {
      this.claimed = [];
      this.refused(why);
    });
  }

  /** A form of a page closed: what was asked for meanwhile can show. */
  settled(cx) {
    this.follow();
    cx.notify();
  }

  refused(why) {
    toast(why, "danger");
  }

  /** @param {string} id one of `IDS` of the bar */
  pick(id) {
    if (id === "chat") return this.chat();
    this.tab = id;
    setUi({ atlas_open: true, atlas_tab: id });
    this.follow();
  }

  /** Takes back everything that keeps it open; `home`: whether Home goes with it. */
  close(home = true) {
    const state = store.getState();
    const { navigation, atlas } = state;
    setUi({ atlas_open: false });
    if (wanted(state) || focusOf(state) === CHAT || (this.claimed.length > 0 && !["jobs", "services"].includes(navigation.focus_widget))) {
      this.claimed = [];
      ask(this.cx, { type: "set_focus", widget: "" });
    }
    if (home && atlas.open === true) ask(this.cx, { type: "set_home", open: false });
  }

  /** Closes it for something else, and leaves Home as it is. */
  away() {
    this.close(false);
    this.step(store.getState().atlas.open === true);
  }

  /** Goes on to something else: a session, Settings, a page of the browser. */
  leave(request) {
    this.away();
    ask(this.cx, request);
  }

  /** Atlas's chat: Home's session, in the work area. `front`: the chat's own tab too, not the one that is there. */
  chat(front = true) {
    this.close(false);
    this.step(true);
    ask(this.cx, { type: "set_home", open: true }, undefined, (why) => {
      this.step(false);
      this.refused(why);
    });
    const state = store.getState();
    const { tab } = state.atlas;
    const active = activeOf(state);
    if (front && tab && active && active !== tab) ask(this.cx, { type: "focus_tab", tab_id: tab });
  }

  /** Whether Home may be on screen without this page over it. */
  step(aside) {
    this.aside = aside;
    this.follow();
    this.cx.notify();
  }

  // ---- drawing ----

  render() {
    if (!this.on) return div().hidden();
    const { name, notes_warning: warning } = this.state.value;
    const page = this.pages[this.on];
    const keep = (_, cx) => cx.stop_propagation(); // what is under the page hears nothing of the mouse
    const top = bar(
      { name, on: this.on, waits: this.pages.inbox.waiting().count, go: (id) => this.pick(id), back: () => this.close() },
      IconButton.new("atlas-inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")),
    );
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
              .when(this.on === "inbox", (el) => el.right_rail(this.pages.inbox.rail(), 280))
              .child(
                Stack.new()
                  .size_full()
                  .spacing("none")
                  .when(warning, (el) => el.child(Row.new().inset("lg", "sm").child(line(warning, "warning"))))
                  .child(Stack.new().flex_1().min_h_0().child(page.render())),
              ),
          )
          .children(page.overlays?.() ?? []),
      );
  }
}

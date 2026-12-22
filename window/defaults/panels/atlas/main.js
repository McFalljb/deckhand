// Atlas: the home agent's inbox, memory and log, and the services of the desk. It is over the work area
// while something asks for one of its pages. Atlas's chat is not one of them: Home's terminal is in the
// work area, and this page steps aside for it. Fleet and Usage are windows of their own.

import { View, div } from "gpui-kit";
import { Button, IconButton, Row, Stack, StatusPill, Tabs, WorkspacePage } from "deckhand-ui";
import { setUi, store, toast, watch } from "deckhand";
import { ask } from "./ask.js";
import { Inbox } from "./inbox.js";
import { Log } from "./log.js";
import { Memory } from "./memory.js";
import { Services } from "./services.js";
import { line } from "./words.js";

/** Each tab: its id in `ui.atlas_tab`, its name, and the focus that makes the core gather what it shows. */
export const TABS = [
  ["overview", "Overview", "atlas:inbox"],
  ["memory", "Memory", "atlas:memory"],
  ["services", "Services", ""],
  ["log", "Audit Log", "atlas:log"],
];
const IDS = TABS.map(([id]) => id);
const CHAT = "atlas:chat";
const JOBS = ["jobs", "all_jobs"]; // the left columns that are the Jobs page

/** The core's focus as `set_focus` takes it. */
const focusOf = ({ navigation }) => [navigation.focus_widget, navigation.focus_target].filter(Boolean).join(":");

/** The tab the core asks for, "" for none of them. */
export function wanted(s) {
  const focus = focusOf(s);
  if (focus === CHAT) return "";
  const [id] = TABS.find(([, , widget]) => widget && widget === focus) ?? [];
  if (id) return id;
  const { focus_widget: widget, left_tab: left } = s.navigation;
  if (widget === "atlas") return "overview";
  return widget === "services" || left === "services" ? "services" : "";
}

export default class Atlas extends View {
  init(_, cx) {
    this.cx = cx;
    this.tab = "overview"; // the one that was asked for last
    this.on = ""; // the one that is shown, "" while this is closed
    this.aside = false; // Home stays on screen without this page over it, until it is left
    this.told = store.getState().ui.atlas_aside === true; // what the window was told last of that
    this.was = {}; // what `follow` read last
    this.claimed = []; // the focuses this page asked for itself, until the core tells of them

    // What decides whether it shows, for a new draw. `follow` changes the store itself, so it waits for
    // the end of the change it hears of: that is still before the draw.
    const followOf = (s) => JSON.stringify([s.ui.atlas_open, s.ui.atlas_tab, s.atlas.open, focusOf(s), s.navigation.left_tab, s.ui.mods_open, s.sessions.current ?? 0]);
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

    this.pages = { overview: new Inbox(this, cx), memory: new Memory(this, cx), services: new Services(this, cx), log: new Log(this) };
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
      asked: state.ui.atlas_open === true,
      mods: state.ui.mods_open === true,
      session: state.sessions.current ?? 0,
      tab: String(state.ui.atlas_tab),
    };
    this.was = now;
    if (was.home && !now.home) this.aside = false;

    const mine = now.focus === was.focus ? -1 : this.claimed.lastIndexOf(now.focus);
    if (mine >= 0) this.claimed.splice(0, mine + 1);
    else if (now.wants && now.wants !== was.wants) this.tab = now.wants;
    if (IDS.includes(now.tab) && (now.tab !== was.tab || (now.asked && !was.asked))) this.tab = now.tab;

    // the core went on to Jobs, Mods, or a non-Home session, which are under this page
    const isHome = now.home || state.sessions.open?.some((one) => one.id === now.session && one.home === true);
    const otherTab = was.focus !== undefined && ((now.left !== was.left && (JOBS.includes(now.left) || now.left === "mods")) || (now.mods && !was.mods));
    const otherSession = was.focus !== undefined && now.session !== was.session && now.session > 0 && !isHome && !now.wants;
    if (otherTab) return this.away(false);
    if (otherSession) return this.away(true);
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
    // Jobs is not left open under this: it would come back when this closes, and the core would take asking for it as nothing new
    if (!before && JOBS.includes(store.getState().navigation.left_tab)) ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true });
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

  pick(index) {
    const id = IDS[index];
    const { left_tab: left } = store.getState().navigation;
    this.tab = id;
    // before the page claims its focus: this takes one of Atlas's away
    if (left === "services" && id !== "services") ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true });
    setUi({ atlas_open: true, atlas_tab: id });
    this.follow();
  }

  /** Takes back everything that keeps it open; `home`: what to do about Home being on screen; `leaveTab`: clear `services` left_tab too. */
  close(home = true, leaveTab = true) {
    const { navigation, atlas } = store.getState();
    const focused = focusOf(store.getState());
    setUi({ atlas_open: false });
    if (wanted({ navigation: { ...navigation, left_tab: "" } }) || focused === CHAT || (this.claimed.length > 0 && navigation.focus_widget !== "jobs")) {
      this.claimed = [];
      ask(this.cx, { type: "set_focus", widget: "" });
    }
    if (leaveTab && navigation.left_tab === "services") ask(this.cx, { type: "set_left_tab", tab: "sessions", keep_layout: true });
    if (home && atlas.open === true) ask(this.cx, { type: "set_home", open: false });
  }

  /** Closes it for something else, and leaves Home as it is. */
  away(leaveTab = true) {
    this.close(false, leaveTab);
    this.step(store.getState().atlas.open === true);
  }

  /** Goes on to something else: a session, Settings, a page of the browser. */
  leave(request) {
    this.away();
    ask(this.cx, request);
  }

  /** Atlas's chat: Home's session, in the work area. */
  chat() {
    this.close(false);
    this.step(true);
    ask(this.cx, { type: "set_home", open: true }, undefined, (why) => {
      this.step(false);
      this.refused(why);
    });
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
    const { name, notes_warning: warning, tab: running } = this.state.value;
    const page = this.pages[this.on];
    const waits = this.pages.overview.waiting().count;
    const keep = (_, cx) => cx.stop_propagation(); // what is under the page hears nothing of the mouse
    const [, title] = TABS.find(([id]) => id === this.on);
    return div()
      .size_full()
      .on_mouse_down("left", keep)
      .on_mouse_down("right", keep)
      .on_scroll_wheel(keep)
      .child(
        Stack.new()
          .size_full()
          .spacing("none")
          .child(
            WorkspacePage.new("atlas-page", [name || "Atlas", title])
              .when(waits > 0, (el) => el.status(StatusPill.new("warning", waits === 1 ? "1 waits for you" : `${waits} wait for you`)))
              .modes(Tabs.new("atlas-tabs", TABS.map(([, label]) => label)).index(IDS.indexOf(this.on)).on_select((index) => this.pick(index)))
              .action(Button.new("atlas-chat").label(running ? "Open chat" : `Start ${name || "Atlas"}`).icon("bot").on_click(() => this.chat()))
              .action(IconButton.new("atlas-close", "close", "Close").on_click(() => this.close()))
              .when(this.on === "overview", (el) => el.right_rail(this.pages.overview.rail(), 280))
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

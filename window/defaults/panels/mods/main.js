// The Mods page: every mod there is, what it may do and what it adds, over the work area. It is open while
// `ui.mods_open` is set or the core's left column is on Mods. Approving a version is not among what it
// does: the window asks for that itself, in a prompt no script can answer.

import { View, div } from "gpui-kit";
import { Badge, Button, ConfirmModal, Divider, EmptyState, Icon, IconButton, InputState, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Select, SelectState, Stack, StatusPill, Text } from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { follow, send } from "../sidebar/act.js";
import { pageWithTitle, watchTitle } from "../sidebar/title.js";
import { detail } from "./detail.js";
import { FILTERS, STRIKES, capability, commandLine, countsOf, elsewhere, isOpen, modsOf, nameOf, placeOf, shortHash, shownMods, statusOf, versionOf } from "./model.js";

/** What the header counts, each with its tone. @type {[string, "success" | "warning" | "neutral" | "danger"][]} */
const COUNTED = [["running", "success"], ["pending", "warning"], ["disabled", "neutral"], ["quarantined", "danger"]];

export default class Mods extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx; // good across an `await`, which a handler's is not

    // This is always on screen: while the page is closed each of these is one and the same value,
    // whatever the store does, so nothing draws it.
    const shown = (read) => (s) => (isOpen(s) ? read(s) : null);
    this.shown = watch(isOpen);
    this.listed = watch(shown((s) => s.atlas.mods ?? null));
    this.live = watch(shown((s) => s.mods.items));
    this.session = watch(shown((s) => s.sessions.current ?? 0));

    this.search = InputState.new("Search mods");
    this.search.on("change", (_, cx) => cx.notify());
    this.filter = SelectState.new(FILTERS.map(([id]) => id), FILTERS.map(([, label]) => label), "all");
    this.keys = cx.focus_handle(); // the page's own, for when there is no search to type in
    this.question = OverlayState.new("modal");
    this.asked = null; // what the question is about

    this.areaWidth = Infinity;
    /** The order of the list since one of it was used: none moves under the pointer. @type {string[] | null} */
    this.order = null;
    this.busy = new Set(); // what was sent and is not answered
    this.stale = false; // what the core does not send by itself is to be read
    this.entering = true; // the page has not taken the keyboard since it opened
    this.visit = 0; // goes up when the page closes: what was asked before is of another visit
    this.reading = 0; // the last time `mod_list` was asked for: an older answer is no news
    this.adds = null; // what it said: `mod_list` alone has what a mod adds
    this.problem = "";
    this.folder = ""; // where the mods are
    this.cancelling = false; // dismissed while an optimistic set_left_tab("mods") is still in flight

    // the core's own word for which mod is shown: a mod's card sets it
    const named = follow(shown((s) => (s.navigation.page_detail?.page === "mods" ? s.navigation.page_detail.id : "")), (id) => {
      if (id) {
        this.chosen = id;
        this.showDetail = true;
      }
    });
    this.chosen = named.value || "";
    this.showDetail = !!this.chosen;
    const versions = follow(shown((s) => modsOf(s.atlas.mods?.items, s.mods.items).map(versionOf).join("\n")), (now) => (now === null ? this.left() : void (this.stale = true)));
    this.stale = versions.value !== null;

    let place = placeOf(store.getState());
    watch((s) => {
      if (s.ui.mods_open === true) this.cancelling = false;
      if (s.navigation.left_tab === "mods" && !this.cancelling && s.ui.mods_pending === true) {
        Promise.resolve().then(() => setUi({ mods_pending: null }));
      }
      const was = place;
      place = placeOf(s);
      if (elsewhere(was, place)) this.away();
    });
  }

  // ---- what is shown ----

  /** Whether mods run at all: the switch, and the pause. */
  power() {
    const { enabled = true, paused = false } = this.listed.value ?? {};
    return { enabled, paused };
  }

  mods() {
    const mods = modsOf(this.listed.value?.items, this.live.value);
    const at = ({ id }) => (this.order?.includes(id) ? this.order.indexOf(id) : mods.length);
    return this.order ? mods.sort((a, b) => at(a) - at(b)) : mods;
  }

  /** One is used, the first one when none was chosen: it stays where it is, and on screen. */
  hold(id = this.chosen || this.shownMods()[0]?.id) {
    this.chosen = id ?? "";
    this.order ??= this.mods().map((mod) => mod.id);
  }

  shownMods() {
    return shownMods(this.mods(), this.search.value(), this.filter.value() ?? "all");
  }

  /**
   * What opening the page asks for, and a new version of a mod. A draw may neither send nor move the
   * keyboard, so it is done after it, by a timer: that is this view's own. A hook of the store has no
   * view, and a promise made in a draw goes on in whichever panel's turn it is, so an answer to what
   * those ask would not draw this one.
   */
  arrive() {
    if (!this.stale) return;
    this.stale = false;
    const { visit } = this;
    this.cx.timer.after(0, () => {
      if (visit !== this.visit) return;
      this.read();
      if (!this.entering) return;
      this.entering = false;
      (this.mods().length > 0 && !(this.compact && this.showDetail) ? this.search : this.keys).focus();
    });
  }

  /** Asks for what the core does not send by itself: what each mod adds, and where they are. */
  read() {
    const reading = ++this.reading;
    void (async () => {
      const [list, overview] = await Promise.all([command({ type: "mod_list" }), command({ type: "atlas_overview" })]);
      if (reading !== this.reading) return; // asked again since, or closed
      this.adds = list.ok ? (list.data?.mods ?? []) : this.adds;
      this.problem = list.ok ? "" : list.error || "Deckhand did not answer.";
      this.folder = overview.data?.paths?.mods_dir || this.folder;
      this.cx.notify();
    })();
  }

  // ---- what it does ----

  /** The page is gone, whoever closed it: nothing of it goes on. */
  left() {
    this.visit++;
    this.reading++;
    Object.assign(this, { adds: null, problem: "", asked: null, order: null, stale: false, entering: true });
    if (this.question.is_open()) this.question.dismiss();
  }

  /** The window goes on to something else: no question stays over that, nor the page if a panel had opened it. */
  away() {
    if (this.question.is_open()) this.question.dismiss();
    // not from within a selector: the watches after it would hear of the changes in the wrong order
    if (store.getState().ui.mods_open) Promise.resolve().then(() => setUi({ mods_open: false }));
  }

  close() {
    const state = store.getState();
    const { left_tab } = state.navigation;
    const pending = state.ui.mods_pending === true;
    setUi({ mods_open: false, ...(pending ? { mods_pending: null } : {}) });
    if (left_tab === "mods" || pending) {
      if (pending && left_tab !== "mods") this.cancelling = true;
      void send({ type: "set_left_tab", tab: "sessions", keep_layout: true }).finally(() => {
        this.cancelling = false;
        this.cx.notify();
      });
    }
  }

  /**
   * Sends one command and holds its button until it is answered. `done` hears of it only on the visit
   * that asked.
   * @param {string} key
   * @param {{ type: string; [argument: string]: unknown }} request the types are of the last released commands: `mod_open` is newer
   * @param {(result: import("deckhand").Result) => void} [done]
   */
  act(key, request, done) {
    if (this.busy.has(key)) return;
    this.hold();
    this.busy.add(key);
    this.cx.notify();
    const { visit } = this;
    void (async () => {
      const result = await send(/** @type {any} */ (request));
      this.busy.delete(key);
      this.cx.notify();
      if (result.data?.warning) toast(result.data.warning, "warning");
      if (result.ok && visit === this.visit) done?.(result);
    })();
  }

  /**
   * Asks before what stops a mod or takes its files back. The answer is for the version that was on
   * screen: one that came meanwhile is another question.
   * @param {{ mod: any, title: string, message: string, verb: string, request: any }} asked
   */
  ask(asked) {
    this.hold(asked.mod.id);
    this.asked = asked;
    this.question.open();
    this.cx.notify();
  }

  confirmed() {
    const { mod, request } = this.asked;
    const now = this.mods().find((one) => one.id === mod.id);
    if (!now || versionOf(now) !== versionOf(mod)) return toast(`${nameOf(mod)} changed meanwhile. Look at it again.`, "warning");
    this.act(`${request.type}:${mod.id}`, request);
  }

  runAction(mod, { id, label }) {
    this.act(`run:${mod.id}:${id}`, { type: "mod.action", mod_id: mod.id, action_id: id }, () => toast(`Asked ${nameOf(mod)}: ${label || id}`));
  }

  /**
   * Opens a shell with a command pane's command typed in it: to run it is the user's. No command of the
   * core's opens a mod's pane, and what a window types into a shell never presses Return.
   */
  launch(mod, pane) {
    const key = `launch:${mod.id}:${pane.id}`;
    if (this.busy.has(key)) return;
    this.busy.add(key);
    this.cx.notify();
    const { visit } = this;
    void (async () => {
      const shell = await send({ type: "new_shell_tab", session: this.session.value, ...(pane.cwd ? { cwd: pane.cwd } : {}) });
      // the shell is there now, so it gets its command though the page was closed meanwhile
      const typed = shell.ok && (await send({ type: "send_text", tab_id: shell.created_id, text: commandLine(pane) })).ok;
      this.busy.delete(key);
      this.cx.notify();
      if (!typed) return;
      if (visit === this.visit) this.close();
      toast(`Press Return to run ${pane.title || pane.id}`);
    })();
  }

  /** Shows the mods' folder in Files. The core moves its left column there: the page has nothing to give back. */
  openFolder() {
    this.act("folder", { type: "open_workspace", path: this.folder }, () => setUi({ mods_open: false }));
  }

  copyPath(cx, path) {
    cx.write_to_clipboard(path);
    toast("Path copied");
  }

  clear(cx) {
    this.search.set_value("");
    this.filter.set_value("all");
    cx.notify();
  }

  // ---- drawing ----

  get compact() {
    return this.areaWidth < 680;
  }

  /** What is under the page hears nothing of the mouse, nor of the keys once it has the keyboard. Escape in a question is the question's. */
  page(content) {
    const keep = (_, cx) => cx.stop_propagation();
    return div()
      .id("mods-area")
      .on_size_change(({ width }, cx) => {
        if (this.areaWidth === width) return;
        this.areaWidth = width;
        cx.notify();
      })
      .size_full()
      .on_mouse_down("left", keep)
      .on_mouse_down("right", keep)
      .on_scroll_wheel(keep)
      .on_key_down(({ keystroke }, cx) => {
        if (keystroke !== "escape" || this.question.is_open()) return;
        cx.stop_propagation();
        this.close();
      })
      .child(div().size_full().track_focus(this.keys).child(content));
  }

  render() {
    // closed, it is nothing at all, and takes no click
    if (!this.shown.value || this.cancelling) return div().hidden();
    this.arrive();
    const mods = this.mods();
    const counts = countsOf(mods);
    const { enabled, paused } = this.power();
    const summary = Row.new().spacing("xs").flex_wrap().children(COUNTED
      .filter(([group]) => counts[group] && (group !== "running" || (enabled && !paused)))
      .map(([group, tone]) => Badge.new(`${counts[group]} ${group}`).tone(tone)));
    return this.page(
      Stack.new()
        .size_full()
        .spacing("none")
        .child(
          pageWithTitle("mods-page", "Mods", this.titleHere.value, this.compact ? null : summary)
            .action(IconButton.new("mods-refresh", "refresh-cw", "Refresh: look for mods that changed on disk").variant("ghost").loading(this.busy.has("check")).on_click(() => this.act("check", { type: "mod_check" }, () => this.read())))
            .action(IconButton.new("mods-reload", "rotate-cw", "Reload every mod from its folder").variant("ghost").loading(this.busy.has("reload")).on_click(() => this.act("reload", { type: "mod_reload" }, () => this.read())))
            .when(this.folder !== "", (el) => el.action(IconButton.new("mods-folder", "folder-open", "Open the mods folder").variant("ghost").loading(this.busy.has("folder")).on_click(() => this.openFolder())))
            .action(IconButton.new("mods-close", "close", "Close Mods").variant("ghost").on_click(() => this.close()))
            .child(Stack.new().size_full().spacing("none").children(this.notices()).child(Stack.new().flex_1().min_h_0().child(mods.length === 0 ? this.none() : this.list(mods, summary)))),
        )
        .child(this.confirm()),
    );
  }

  /** What is so for all of them. */
  notices() {
    const { enabled, paused } = this.power();
    const notice = (text, tone, action) => Row.new().spacing("md").inset("lg", "sm").child(Text.new(text).ink(tone).wrap().flex_1().min_w_0()).when(action, (el) => el.child(action));
    const on = (key, label, request) => Button.new(`mods-${key}`).label(label).size("sm").loading(this.busy.has(key)).on_click(() => this.act(key, request));
    const problem = this.listed.value?.error || this.problem;
    return [
      ...(enabled ? [] : [notice("Mods are off.", "secondary", on("enable", "Turn mods on", { type: "set_mods_enabled", on: true }))]),
      ...(enabled && paused ? [notice("Mods are paused. No mods are running.", "warning", on("resume", "Resume", { type: "set_mods_paused", paused: false }))] : []),
      ...(problem ? [notice(`Could not read the mods: ${problem}`, "danger")] : []),
    ];
  }

  none() {
    if (this.listed.value === null) return EmptyState.new("Reading the mods…").icon("layout-dashboard");
    return EmptyState.new("No mods installed")
      .icon("layout-dashboard")
      .description(`Add a mod folder containing mod.toml to ${this.folder || "the mods folder in Deckhand’s data folder"}. See examples/mods in the Deckhand repository for examples.`)
      .action(Button.new("mods-first").label("Look again").icon("refresh-cw").loading(this.busy.has("reload")).on_click(() => this.act("reload", { type: "mod_reload" }, () => this.read())));
  }

  list(mods, summary) {
    const shown = this.shownMods();
    // the chosen one while the filters leave it, else the first
    const current = shown.find((one) => one.id === this.chosen) ?? shown[0];
    if (this.compact && this.showDetail && current?.id === this.chosen) {
      return Stack.new().size_full().spacing("none")
        .child(Row.new().flex_none().inset("md", "xs").child(Button.new("mods-back").icon("arrow-left").label("Back to mods").variant("ghost").on_click((_, cx) => {
          this.showDetail = false;
          cx.notify();
        })))
        .child(Divider.new())
        .child(Stack.new().flex_1().min_h_0().child(detail(this, current)));
    }
    const filtered = this.search.value().trim() !== "" || (this.filter.value() ?? "all") !== "all";
    const filters = [
      Select.new(this.filter).label("Status").size("sm").on_change((_, cx) => cx.notify()),
      ...(filtered ? [Button.new("mods-clear").label("Clear filters").size("sm").variant("ghost").on_click((_, cx) => this.clear(cx))] : []),
    ];
    const rows = shown.map((mod) => this.row(mod, mod === current));
    const empty = `Clear the filters to see all ${mods.length}.`;
    if (this.compact) {
      return Stack.new().size_full().spacing("none")
        .child(Stack.new().flex_none().inset("md").spacing("sm")
          .child(summary)
          .child(SearchInput.new(this.search).label("Search mods").clearable())
          .child(Row.new().spacing("xs").flex_wrap().children(filters)))
        .child(Divider.new())
        .child(rows.length ? ScrollArea.new("mods-list").child(Stack.new().inset("xs").spacing("xxs").children(rows)) : EmptyState.new("No mods match").description(empty));
    }
    const shell = ListDetailShell.new("mods-list", "All mods", this.search)
      .count(shown.length)
      .list_width(340, 280, Math.min(520, this.areaWidth - 336))
      .empty_list("No mods match", empty)
      .empty_detail("No mod selected", "Select a mod to review its permissions and features.")
      .when(current, (el) => el.detail(detail(this, current)));
    for (const filter of filters) shell.filter(filter);
    for (const row of rows) shell.row(row);
    return shell;
  }

  row(mod, selected) {
    const [tone, word] = statusOf(mod, this.power());
    const caps = [...new Set([...(mod.caps ?? []), ...(mod.pending_caps ?? [])])];
    return Row.new()
      .align("start")
      .spacing("sm")
      .inset("sm")
      .label(`${nameOf(mod)}, ${word}`)
      .selected(selected)
      .on_click((_, cx) => {
        this.hold(mod.id);
        this.showDetail = true;
        cx.notify();
      })
      .child(Icon.new("layout-dashboard").ink("secondary"))
      .child(
        Stack.new()
          .spacing("xxs")
          .flex_1()
          .min_w_0()
          .child(Row.new().spacing("sm").child(Text.new(nameOf(mod)).weight("medium").flex_1().min_w_0()).child(StatusPill.new(tone, word)))
          .child(Text.new([mod.id, mod.version && `v${mod.version}`, shortHash(mod.hash)].filter(Boolean).join(" · ")).size("sm").ink("muted").mono())
          .when(caps.length > 0, (el) => el.child(Row.new().spacing("xs").flex_wrap().children(caps.map((cap) => Badge.new(cap).tone(capability(cap)[1] ? "warning" : "neutral")))))
          .when(mod.errors > 0 || mod.last_error, (el) => el.child(Text.new(mod.errors > 0 ? `${mod.errors} of ${STRIKES} strikes` : "Failed before, no strikes now").size("sm").ink(mod.errors > 0 ? "danger" : "muted"))),
      );
  }

  confirm() {
    const { title = "", message = "", verb = "" } = this.asked ?? {};
    return ConfirmModal.new(this.question, title, message).confirm_label(verb).danger().on_confirm(() => this.confirmed()).on_close((_, cx) => cx.notify());
  }
}

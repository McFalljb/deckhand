// The Mods page: every mod there is, what it may do and what it adds, over the work area. It is open while
// `ui.plugins_open` is set or the left column is on it. Approving a version is not among what it does: the
// window asks for that itself, in a prompt no script can answer.

import { View, div } from "gpui-kit";
import { Badge, Button, ConfirmModal, Divider, EmptyState, Icon, IconButton, InputState, ListDetailShell, OverlayState, Row, ScrollArea, SearchInput, Select, SelectState, Stack, StatusPill, Text } from "deckhand-ui";
import { command, setUi, store, toast, watch } from "deckhand";
import { isOffline, machineOf, went, whyNot } from "../overlays/model.js";
import { follow } from "../sidebar/act.js";
import { pageWithTitle, watchTitle } from "../sidebar/title.js";
import { detail } from "./detail.js";
import { FILTERS, STRIKES, capability, capsOf, commandLine, countsOf, elsewhere, isOpen, modsOf, nameOf, placeOf, runs, shortHash, shownMods, statusOf, versionOf, whyNoShell } from "./model.js";

/** @typedef {import("./model.js").State} State */
/** @typedef {import("./model.js").Mod} Mod */
/** @typedef {import("../../lib/store.js").PanelCommandName} Name */
/** What is asked before it is sent, of the version that was on screen. @typedef {{ mod: Mod, core?: string, key: string, title: string, message: string, verb: string, request: import("../../lib/store.js").PanelCommand<"plugin.disable" | "plugin.revert"> }} Asked */

/** What the header counts, each with its tone. @type {[string, "success" | "warning" | "neutral" | "danger"][]} */
const COUNTED = [["running", "success"], ["pending", "warning"], ["disabled", "neutral"], ["quarantined", "danger"]];

/** Sends a command, and says why it wasn't done. What the user has to agree to first Deckhand asks itself. @template {Name} T @param {import("../../lib/store.js").PanelCommand<T>} request */
async function send(request) {
  if (!canSend(request.type)) return;
  const ended = await command(request);
  const why = whyNot(ended);
  if (why) toast(why, ended.end === "refused" ? "danger" : "warning");
  return ended;
}

/** Checked at the click too: the actions of an earlier draw grant nothing. */
function canSend(type) {
  const { ui, views } = store.getState();
  if (isOffline(ui)) return false;
  // Only the window may approve. The permission here lets us ask it to show its prompt.
  return type === "review_mod" ? views.actions?.can.includes("plugin.approve") === true : views.actions?.can.includes(type) === true;
}

export default class Mods extends View {
  init(_, cx) {
    this.titleHere = watchTitle();
    this.cx = cx; // good across an `await`, which a handler's is not

    // This is always on screen: while the page is closed each of these is one and the same value,
    // whatever the store does, so nothing draws it.
    /** @template T @param {(s: State) => T} read @returns {(s: State) => T | null} */
    const shown = (read) => (s) => (isOpen(s) ? read(s) : null);
    this.plugins = watch(shown((s) => s.views.plugins));
    this.allowed = follow(shown((s) => s.views.actions), () => { this.stale = true; });
    this.hideRows = watch(shown((s) => s.views.settings?.plugins_hide_rows));
    this.enabled = watch(shown((s) => s.views.settings?.plugins_on ?? true));
    this.paused = watch(shown((s) => s.views.settings?.plugins_paused ?? false));
    this.machines = watch(shown((s) => s.views.settings?.machines_on ? s.views.workspaces?.machines : undefined));
    this.live = watch(shown((s) => s.mods.items));
    this.session = watch(shown((s) => s.views.desk?.session));
    // what was to be read is asked for again once there is a connection
    this.offline = follow(shown((s) => isOffline(s.ui)), (offline) => void (this.stale ||= offline === false));

    this.search = InputState.new("Search mods");
    this.search.on("change", (_, cx) => cx.notify());
    this.filter = SelectState.new(FILTERS.map(([id]) => id), FILTERS.map(([, label]) => label), "all");
    this.keys = cx.focus_handle(); // the page's own, for when there is no search to type in
    this.question = OverlayState.new("modal");
    /** What the question is about. @type {Asked | null} */
    this.asked = null;

    this.areaWidth = Infinity;
    /** The order of the list since one of it was used: none moves under the pointer. @type {string[] | null} */
    this.order = null;
    /** What was sent and is not answered. @type {Set<string>} */
    this.busy = new Set();
    this.entering = true; // the page has not taken the keyboard since it opened
    this.visit = 0; // goes up when the page closes: what was asked before is of another visit
    this.reading = 0; // the last time it was read: an older answer is no news
    this.problem = ""; // why the mods can't be read
    this.folder = ""; // where the mods are
    this.cancelling = false; // dismissed while an optimistic view.left_tab is still in flight

    // the core's own word for which mod is shown: a mod's card sets it
    const named = follow(shown(({ views: { navigation } }) => (navigation?.page === "plugins" ? navigation.plugin : "")), (id) => {
      if (id) {
        this.chosen = id;
        this.showDetail = true;
      }
    });
    this.chosen = named.value || "";
    this.showDetail = !!this.chosen;
    this.shown = follow(isOpen, (open) => (open ? void (this.stale = true) : this.left()));
    this.stale = this.shown.value; // what the core does not show by itself is to be read

    let place = placeOf(store.getState());
    watch((s) => {
      if (s.ui.plugins_open === true) this.cancelling = false;
      if (s.views.desk?.left_tab === "plugins" && !this.cancelling && s.ui.plugins_pending === true) {
        Promise.resolve().then(() => setUi({ plugins_pending: null }));
      }
      const was = place;
      place = placeOf(s);
      if (elsewhere(was, place)) this.away();
    });
  }

  // ---- what is shown ----

  /** Whether mods run at all: the switch, and the pause. */
  power() {
    return { enabled: this.enabled.value !== false, paused: this.paused.value === true };
  }

  /** A button belongs to this visit and this exact choice. The switches affect all packages, not just the one in front. */
  guard(type, mod, press) {
    const { visit } = this;
    const machine = mod && machineOf(mod.plugin);
    const peer = () => this.machines.value?.find((one) => one.machine === machine);
    const core = machine && peer()?.core;
    const all = () => JSON.stringify([this.power(), this.hideRows.value, Object.values(this.plugins.value ?? {}).map(({ about }) => versionOf(about))]);
    const versions = mod ? null : all();
    const allowed = () => canSend(type) && (!machine || (peer()?.state === "online" && core === peer().core));
    return {
      off: !allowed(),
      click: () => {
        if (visit !== this.visit || !this.shown.value || !allowed()) return;
        if (mod ? !this.current(mod) : versions !== all()) return;
        if ((type === "plugin.action" || type === "plugin.open") && !runs(mod, this.power())) return;
        press();
      },
    };
  }

  current(mod) {
    const shown = this.shownMods();
    const current = shown.find((one) => one.plugin === this.chosen) ?? shown[0];
    return current && versionOf(current) === versionOf(mod);
  }

  mods() {
    const mods = modsOf(this.plugins.value) ?? [];
    const at = ({ plugin }) => (this.order?.includes(plugin) ? this.order.indexOf(plugin) : mods.length);
    return this.order ? mods.sort((a, b) => at(a) - at(b)) : mods;
  }

  /** The other machine a mod is on, by its name; "" for one of this Mac. */
  machineName(plugin) {
    const id = machineOf(plugin);
    return id && (this.machines.value?.find((one) => one.machine === id)?.name ?? "another machine");
  }

  /** One is used, the first one when none was chosen: it stays where it is, and on screen. */
  hold(id = this.chosen || this.shownMods()[0]?.plugin) {
    this.chosen = id ?? "";
    this.order ??= this.mods().map((mod) => mod.plugin);
  }

  shownMods() {
    return shownMods(this.mods(), this.search.value(), this.filter.value() ?? "all");
  }

  /**
   * What opening the page asks for. A draw may neither send nor move the keyboard, so it is done after
   * it, by a timer: that is this view's own. A hook of the store has no view, and a promise made in a
   * draw goes on in whichever panel's turn it is, so an answer to what those ask would not draw this one.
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

  /** Asks for what the core does not show by itself: where the mods are, and why there are none to see. */
  read() {
    if (this.offline.value || !this.shown.value) return;
    const reading = ++this.reading;
    this.problem = "";
    this.busy.add("read");
    this.cx.notify();
    void (async () => {
      const [list, overview] = await Promise.all([this.plugins.value || !canSend("plugin.list") ? null : command({ type: "plugin.list" }), canSend("atlas.overview") ? command({ type: "atlas.overview" }) : null]);
      if (reading !== this.reading) return; // asked again since, or closed
      this.busy.delete("read");
      this.problem = list ? whyNot(list) : "";
      this.folder = (overview?.end === "ok" && overview.reply.plugins_folder) || this.folder;
      this.cx.notify();
    })();
  }

  // ---- what it does ----

  /** The page is gone, whoever closed it: nothing of it goes on. */
  left() {
    this.visit++;
    this.reading++;
    this.busy.delete("read");
    Object.assign(this, { problem: "", asked: null, order: null, stale: false, entering: true });
    if (this.question.is_open()) this.question.dismiss();
  }

  /** The window goes on to something else: no question stays over that, nor the page if a panel had opened it. */
  away() {
    this.asked = null;
    if (this.question.is_open()) this.question.dismiss();
    // not from within a selector: the watches after it would hear of the changes in the wrong order
    if (store.getState().ui.plugins_open) Promise.resolve().then(() => setUi({ plugins_open: false }));
  }

  close() {
    const { ui, views } = store.getState();
    const isLeft = views.desk?.left_tab === "plugins";
    const pending = ui.plugins_pending === true;
    setUi({ plugins_open: false, ...(pending ? { plugins_pending: null } : {}) });
    if ((isLeft || pending) && canSend("view.left_tab")) {
      if (pending && !isLeft) this.cancelling = true;
      void send({ type: "view.left_tab", tab: "sessions", keep_layout: true }).finally(() => {
        this.cancelling = false;
        this.cx.notify();
      });
    }
  }

  /** Does something once, and holds its button until that is over. @param {string} key @param {() => Promise<void>} work */
  busyWith(key, work) {
    if (this.busy.has(key)) return;
    this.hold();
    this.busy.add(key);
    this.cx.notify();
    void work().finally(() => {
      this.busy.delete(key);
      this.cx.notify();
    });
  }

  /**
   * Sends one command and holds its button until it is answered. `done` hears of it only on the visit
   * that asked.
   * @template {Name} T
   * @param {string} key
   * @param {import("../../lib/store.js").PanelCommand<T>} request
   * @param {(reply: import("../../lib/protocol.gen.js").Commands[T]["reply"] | undefined) => void} [done]
   */
  act(key, request, done) {
    const { visit } = this;
    const chosen = this.chosen;
    this.busyWith(key, async () => {
      const ended = await send(request);
      if (!ended) return;
      if (ended.end === "ok" && "warnings" in ended.reply) for (const one of /** @type {string[]} */ (ended.reply.warnings)) toast(one, "warning");
      if (went(ended) && visit === this.visit && (!chosen || this.chosen === chosen)) done?.(ended.end === "ok" ? ended.reply : undefined);
    });
  }

  /**
   * Has the window open Deckhand's own prompt about a mod: only the answer there approves. It is the window's
   * command and not the core's, and is taken in the click itself, never after an `await`.
   */
  review(/** @type {Mod} */ { plugin }) {
    this.busyWith(`review:${plugin}`, async () => {
      // WINDOWS_OWN in trust.rs. This gesture opens a native prompt, not a protocol request.
      const ask = /** @type {(request: { type: "review_mod", id: string }) => Promise<import("../../lib/store.js").Ended>} */ (/** @type {unknown} */ (command));
      const ended = await ask({ type: "review_mod", id: plugin });
      const why = whyNot(ended);
      if (!went(ended) && why) toast(why, ended.end === "unknown" ? "warning" : "danger");
    });
  }

  /** What a mod says that a click on it does. A page of its own is in a session's tab, so this one makes room. */
  open(/** @type {Mod} */ mod) {
    const { plugin } = mod;
    this.act(`open:${plugin}`, { type: "plugin.open", plugin }, (reply) => {
      if (!this.current(mod)) return;
      if (reply?.note) toast(reply.note);
      if (reply?.opened === "page") this.close();
    });
  }

  /**
   * Asks before what stops a mod or takes its files back. The answer is for the version that was on
   * screen: one that came meanwhile is another question.
   * @param {Asked} asked
   */
  ask(asked) {
    this.hold(asked.mod.plugin);
    this.asked = { ...asked, core: this.machines.value?.find((one) => one.machine === machineOf(asked.mod.plugin))?.core };
    this.question.open();
    this.cx.notify();
  }

  confirmed(asked) {
    if (!asked || this.asked !== asked || !this.shown.value) return;
    const { mod, key, request, core } = asked;
    this.asked = null;
    const now = this.mods().find((one) => one.plugin === mod.plugin);
    if (!now || versionOf(now) !== versionOf(mod)) return toast(`${nameOf(mod)} changed meanwhile. Look at it again.`, "warning");
    const peer = this.machines.value?.find((one) => one.machine === machineOf(mod.plugin));
    if (!this.current(mod) || (machineOf(mod.plugin) && (peer?.state !== "online" || peer.core !== core))) return;
    this.act(`${key}:${mod.plugin}`, request);
  }

  /** As the mod, and as the version that is approved: the core refuses another's. @param {Mod} mod */
  runAction(mod, { id, label }) {
    const generation = machineOf(mod.plugin) ? undefined : mod.generation;
    this.act(`run:${mod.plugin}:${id}`, { type: "plugin.action", plugin: mod.plugin, package: mod.approved, generation, action: id }, () => toast(`Asked ${nameOf(mod)}: ${label || id}`));
  }

  /**
   * Opens a shell with a command pane's command typed in it: to run it is the user's. What a window types
   * into a shell never presses Return.
   * @param {Mod} mod @param {import("./model.js").Pane} pane
   */
  launch(mod, pane, session) {
    const { visit } = this;
    const machine = machineOf(mod.plugin);
    const peer = () => store.getState().views.workspaces?.machines.find((one) => one.machine === machine);
    const core = machine && peer()?.core;
    const existing = store.getState().views.tabs;
    const allowed = () => {
      const { views } = store.getState();
      const now = views.plugins?.[mod.plugin]?.about;
      return now && versionOf(now) === versionOf(mod) && runs(now, { enabled: views.settings?.plugins_on !== false, paused: views.settings?.plugins_paused === true }) &&
        (!machine || (views.settings?.machines_on && peer()?.state === "online" && peer().core === core)) && canSend("terminal.send_text");
    };
    if (session !== this.session.value || whyNoShell(mod, pane, session) || !allowed()) return;
    const text = commandLine(pane);
    this.busyWith(`launch:${mod.plugin}:${pane.id}`, async () => {
      const shell = await send({ type: "shell.open", session, ...(pane.folder ? { folder: pane.folder } : {}) });
      // the shell is there now, so it gets its command though the page was closed meanwhile
      if (shell?.end !== "ok" || shell.reply.session !== session || machineOf(shell.reply.tab) !== machineOf(session) || !allowed()) return;
      const tab = store.getState().views.tabs?.[shell.reply.tab];
      if (existing?.[shell.reply.tab] || (tab && (tab.session !== session || tab.shows.kind !== "shell"))) return;
      const typed = await send({ type: "terminal.send_text", tab: shell.reply.tab, text });
      if (!typed || !went(typed)) return;
      if (visit === this.visit && this.current(mod)) this.close();
      toast(`Press Return to run ${pane.title || pane.id}`);
    });
  }

  /** Shows the mods' folder in the Explorer, in place of the page. */
  openFolder() {
    this.act("folder", { type: "workspace.open", path: this.folder }, () => {
      this.close();
      setUi({ ide_open: true, ide_tab: "explorer", ide_root: null });
    });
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
    /** What is done to all of them, or to where they are. */
    const action = (key, icon, label, type, press) => {
      const { off, click } = this.guard(type, null, press);
      return IconButton.new(`mods-${key}`, icon, label).variant("ghost").disabled(off).loading(this.busy.has(key)).on_click(click);
    };
    const folder = this.folder;
    const hide = this.hideRows.value;
    return this.page(
      Stack.new()
        .size_full()
        .spacing("none")
        .child(
          pageWithTitle("mods-page", "Mods", this.titleHere.value, this.compact ? null : summary)
            .action(action("refresh", "refresh-cw", "Refresh: look for mods that changed on disk", "plugin.check", () => this.act("refresh", { type: "plugin.check" })))
            .action(action("reload", "rotate-cw", "Reload every mod from its folder", "plugin.reload", () => this.reload()))
            .when(this.enabled.value && !this.paused.value, (el) => el.action(action("pause", "circle-check", "Pause all mods", "plugin.pause_all", () => this.act("pause", { type: "plugin.pause_all", paused: true }))))
            .when(hide !== undefined, (el) => el.action(action("hide-rows", "layout-dashboard", hide ? "Prevent mods from hiding rows" : "Allow mods to hide rows", "plugin.allow_hide_rows", () => this.act("hide-rows", { type: "plugin.allow_hide_rows", on: !hide }))))
            .when(folder !== "", (el) => el.action(action("folder", "folder-open", "Open the mods folder", "workspace.open", () => folder === this.folder && this.openFolder())))
            .action(IconButton.new("mods-close", "close", "Close Mods").variant("ghost").on_click(() => this.close()))
            .child(Stack.new().size_full().spacing("none").children(this.notices()).child(Stack.new().flex_1().min_h_0().child(mods.length === 0 ? this.none() : this.list(mods, summary)))),
        )
        .child(this.confirm()),
    );
  }

  reload() {
    this.act("reload", { type: "plugin.reload", which: { all: true } });
  }

  /** What is so for all of them. */
  notices() {
    const { enabled, paused } = this.power();
    const offline = this.offline.value === true;
    const notice = (text, tone, action) => Row.new().spacing("md").inset("lg", "sm").child(Text.new(text).ink(tone).wrap().flex_1().min_w_0()).when(!!action, (el) => el.child(action));
    const on = (key, label, type, press) => {
      const { off, click } = this.guard(type, null, press);
      return Button.new(`mods-${key}`).label(label).size("sm").disabled(off).loading(this.busy.has(key)).on_click(click);
    };
    return [
      ...(offline && this.plugins.value ? [notice("Deckhand is not connected. This is how the mods were.", "warning")] : []),
      ...(enabled ? [] : [notice("Mods are off.", "secondary", on("enable", "Turn mods on", "plugin.set_enabled", () => this.act("enable", { type: "plugin.set_enabled", on: true })))]),
      ...(enabled && paused ? [notice("Mods are paused. No mods are running.", "warning", on("resume", "Resume", "plugin.pause_all", () => this.act("resume", { type: "plugin.pause_all", paused: false })))] : []),
    ];
  }

  /** Not read yet, not to be read, and none are three things. */
  none() {
    const empty = (title) => EmptyState.new(title).icon("layout-dashboard");
    const again = (id, key, press) => {
      const { off, click } = this.guard(key === "read" ? "plugin.list" : "plugin.reload", null, press);
      return Button.new(id).label("Look again").icon("refresh-cw").disabled(off).loading(this.busy.has(key)).on_click(click);
    };
    if (!this.plugins.value) {
      if (this.offline.value) return empty("Not read yet").description("Deckhand is not connected.");
      if (!canSend("plugin.list")) return empty("Not read yet").description("This window cannot list mods.");
      return this.problem ? empty("The mods could not be read").description(this.problem).action(again("mods-again", "read", () => this.read())) : empty("Reading the mods…");
    }
    return empty("No mods installed")
      .description(`Add a mod folder containing plugin.toml to ${this.folder || "the plugins folder in Deckhand’s data folder"}. See examples/plugins in the Deckhand repository for examples.`)
      .action(again("mods-first", "reload", () => this.reload()));
  }

  list(mods, summary) {
    const shown = this.shownMods();
    // the chosen one while the filters leave it, else the first
    const current = shown.find((one) => one.plugin === this.chosen) ?? shown[0];
    if (this.compact && this.showDetail && current?.plugin === this.chosen) {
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

  /** @param {Mod} mod */
  row(mod, selected) {
    const [tone, word] = statusOf(mod, this.power());
    const caps = capsOf(mod);
    const id = mod.plugin.split("@")[0];
    return Row.new()
      .align("start")
      .spacing("sm")
      .inset("sm")
      .label(`${nameOf(mod)}, ${word}`)
      .selected(selected)
      .on_click((_, cx) => {
        this.hold(mod.plugin);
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
          .child(Text.new([id, mod.version && `v${mod.version}`, shortHash(mod.package), this.machineName(mod.plugin)].filter(Boolean).join(" · ")).size("sm").ink("muted").mono())
          .when(caps.length > 0, (el) => el.child(Row.new().spacing("xs").flex_wrap().children(caps.map((cap) => Badge.new(cap).tone(capability(cap)[1] ? "warning" : "neutral")))))
          .when(mod.errors > 0 || !!mod.last_error, (el) => el.child(Text.new(mod.errors > 0 ? `${mod.errors} of ${STRIKES} strikes` : "Failed before, no strikes now").size("sm").ink(mod.errors > 0 ? "danger" : "muted"))),
      );
  }

  confirm() {
    const { asked } = this;
    const { title = "", message = "", verb = "" } = this.asked ?? /** @type {Partial<Asked>} */ ({});
    return ConfirmModal.new(this.question, title, message).confirm_label(verb).danger().on_confirm(() => this.confirmed(asked)).on_close((_, cx) => cx.notify());
  }
}

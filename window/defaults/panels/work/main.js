// The work area: the session on screen, with its name and actions, a strip of tabs over each of its
// panes, and in the panes the terminals, editors and pages, which the window draws itself.

import { View, div } from "gpui-kit";
import {
  Badge, Button, CommandPalette, Divider, EmptyState, FormModal, Icon, IconButton, Input, InputState, OverlayState, PaletteState, Panel, Row, SegmentedControl, StatusPill, Text, Tooltip,
} from "deckhand-ui";
import { ModSlot, Surface, run, setUi, toast, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { Handoff } from "./handoff.js";
import {
  canArrange, describe, dragOf, droppedOf, harnessOf, iconOf, inIde, isAgent, isLoose, markOf, modPanesOf, panesOf, placeOf, renameOf, sessionIdOf, sessionOf, statusOf, surfaceKindOf,
  tabActionsOf, tabsOf, titleOf, treeOf,
} from "./model.js";
import { Notices } from "./notices.js";
import { follow, send } from "./send.js";

const HEADER = 44;
const STRIP = 32;
const TITLE_MIN = 140;
const DIVIDER = 5;

const newChat = () => setUi({ new_menu_open: true });

const sameRows = (a, b) => a.length === b.length && a.every((one, i) => shallow(one, b[i]));

export default class Work extends View {
  init() {
    this.session = watch(sessionOf, shallow);
    this.place = watch(placeOf, shallow);
    this.tabs = watch(tabsOf, shallow);
    this.tree = watch(treeOf);
    this.ide = watch(inIde);
    this.modPanes = watch(modPanesOf, sameRows);
    this.mainTab = watch((s) => s.tabs?.main_tab ?? 0);
    this.backSession = watch((s) => s.desk.back_session ?? 0);
    this.rightOpen = watch((s) => s.desk.right_open === true);
    this.ideOpen = watch((s) => s.ui.ide_open === true);
    // a session to put a new shell in, when none is on screen: the one shown last
    this.lastSession = watch((s) => (sessionIdOf(s) ? 0 : (s.sessions.open ?? []).filter((one) => !one.home).reduce((last, one) => ((one.shown_at ?? 0) > (last?.shown_at ?? -1) ? one : last), null)?.id ?? 0));

    this.renaming = OverlayState.new("modal");
    this.name = InputState.new("Name");
    this.name.on("change", (_, cx) => {
      this.renaming.set_dirty(this.name.value() !== (this.named?.title ?? ""));
      cx.notify();
    });
    /** The session being renamed, whatever comes on screen meanwhile. */
    this.named = null;
    /** Which opening of the form this is: an answer to what an earlier one sent is not for it. */
    this.renameGen = 0;

    this.notices = new Notices();
    this.handoff = new Handoff();
    this.unsent = OverlayState.new("modal");
    /** What waits for an answer about its unsent comments: a tab, or a session. */
    this.closing = null;
    const asked = follow((s) => s.tabs?.items?.find((tab) => tab.comments_ask)?.id, (tab_id) => (tab_id ? this.askComments({ tab_id }) : this.closing?.tab_id && this.unsent.close()));
    if (asked.value) this.askComments({ tab_id: asked.value }); // since before the panel was there

    this.appMenu = PaletteState.new();
    /** The session its apps were read for, which one of them opens in. */
    this.appsFor = 0;
    this.appsGen = 0;

    this.tabMenu = PaletteState.new();
    /** The tab whose menu it is. */
    this.menuTab = 0;
    /**
     * The mod's pane in front, `{ mod, pane, over }`. The core knows of no such tab: it is over the tab
     * the core has in front, and gone once that is no longer in front of a pane on screen: the tab
     * comes back without it.
     */
    this.modFront = null;
    follow((s) => panesOf(treeOf(s), tabsOf(s), inIde(s)).map((pane) => pane.active), (actives) => {
      if (!actives.includes(this.modFront?.over)) this.modFront = null;
    }, shallow);

    /** The divider being dragged, `{ split, share }`: the core hears of it when it is let go. */
    this.drag = null;
  }

  render() {
    const session = this.session.value;
    const work = Panel.new().spacing("none").size_full();
    const notices = this.notices.render(session, session && this.focusedTab());
    if (session) work.child(this.header(session)).child(Divider.new());
    if (notices) work.child(notices).child(Divider.new());
    work.child(session ? this.panes(session) : this.home());
    return work
      .child(this.renameForm())
      .child(this.handoff.render())
      .child(this.unsentComments())
      .child(CommandPalette.new(this.tabMenu).on_run((id) => void this.runTabAction(id)))
      .child(CommandPalette.new(this.appMenu).on_run((name) => void send({ type: "new_app_tab", session: this.appsFor, name })));
  }

  // ---- nothing on screen ----

  home() {
    const last = this.lastSession.value;
    return EmptyState.new("Nothing is open")
      .icon("deckhand")
      .description("Start a chat with an agent, or choose a session on the left.")
      .action(
        Row.new()
          .spacing("sm")
          .child(Button.new("home-chat").label("New chat").icon("plus").variant("primary").on_click(newChat))
          .child(Button.new("home-shell").label("New shell").icon("terminal").tooltip(last ? "In the session you used last" : "A shell needs an open session").disabled(!last).on_click(() => send({ type: "new_shell_tab", session: last })))
          .child(Button.new("home-project").label("Open project").icon("folder-open").on_click(() => run("add_project")))
          .child(Button.new("home-palette").label("Command palette").icon("search").on_click(() => setUi({ palette_open: true }))),
      );
  }

  // ---- the session ----

  header(session) {
    const { project, branch, worktree } = this.place.value;
    const back = this.backSession.value;
    const title = session.title || (session.agent === "files" ? "Files" : "Untitled session");
    const hasIde = this.ide.value || this.tabs.value.some((tab) => tab.set === "ide");
    return Row.new()
      .h(HEADER)
      .flex_none()
      .inset("md", "none")
      .spacing("sm")
      .when(back !== 0, (row) => row.child(IconButton.new("back", "arrow-left", "Back to the session you came from").variant("ghost").on_click(() => send({ type: "focus_session", session: back }))))
      .child(Icon.new(iconOf({ kind: session.agent, harness: harnessOf(session) })))
      .child(
        // the badges give way before the title does
        Row.new()
          .spacing("xs")
          .flex_1()
          .min_w(TITLE_MIN)
          .child(Text.new(title).weight("semibold").min_w_0())
          .when(renameOf(session, title) != null, (row) => row.child(IconButton.new("rename", "pencil", "Rename session").variant("ghost").size("sm").on_click(() => this.startRename(session)))),
      )
      .child(
        Row.new()
          .spacing("xs")
          .min_w_0()
          .overflow_hidden()
          .when(project !== "", (row) => row.child(Badge.new(project)))
          .when(branch !== "", (row) => row.child(Tooltip.new(worktree ? "Worktree" : "Branch").child(Row.new().spacing("xxs").child(Icon.new("worktree").size("sm").ink("muted")).child(Badge.new(branch).tone(worktree ? "info" : "neutral"))))),
      )
      .child(StatusPill.new(...statusOf(session)))
      .when(hasIde && session.agent !== "files", (row) =>
        row.child(
          SegmentedControl.new("set", ["Session", "Files"])
            .index(this.ide.value ? 1 : 0)
            .on_select((index) => void send({ type: "set_left_tab", tab: index ? "files" : "sessions", keep_layout: true })),
        ),
      )
      .child(this.actions(session));
  }

  startRename(session) {
    this.renameGen++;
    this.named = session;
    this.renaming.open();
    this.name.set_value(session.title ?? "");
    this.renaming.set_dirty(false);
    this.name.focus();
  }

  renameForm() {
    const name = this.name.value().trim();
    return FormModal.new(this.renaming, "Rename session")
      .submit_label("Rename")
      .submit_disabled(name === "")
      .on_submit(() => void this.rename(name))
      .on_close(() => void this.renameGen++)
      .child(Input.new(this.name).label("Name"));
  }

  async rename(name) {
    const gen = this.renameGen;
    const wanted = () => gen === this.renameGen;
    if ((await send(renameOf(this.named, name), wanted)).ok && wanted()) this.renaming.commit();
  }

  actions(session) {
    const tab = this.focusedTab();
    // the agent in front, or the session's own
    const agent = isAgent(tab) ? tab : this.tabs.value.find((one) => one.id === this.mainTab.value && isAgent(one));
    const row = Row.new().spacing("xxs").flex_none();
    if (canArrange(session)) row.children(this.splitButtons("header", this.focusedPane()));
    row
      .child(IconButton.new("ide", "folder", "Explorer").variant("ghost").selected(this.ideOpen.value).on_click(() => setUi({ ide_open: !this.ideOpen.value })))
      .child(IconButton.new("inspector", "panel-right", "Inspector").variant("ghost").selected(this.rightOpen.value).on_click(() => run("toggle_right")));
    if (tab?.kind === "browser" && tab.loading) row.child(IconButton.new("stop", "square", "Stop loading").variant("ghost").on_click(() => send({ type: "browser_stop", tab_id: tab.id })));
    if (tab?.kind === "app") row.child(IconButton.new("restart-app", "rotate-cw", "Restart the app").variant("ghost").on_click(() => send({ type: "app_restart", tab_id: tab.id })));
    if (agent) row.child(this.restartButton(session, agent));
    if (session.home) return row;
    if (session.agent !== "files") row.child(IconButton.new("handoff", "arrow-right", "Hand off").variant("ghost").on_click(() => setUi({ handoff_open: true })));
    if (session.pi_session_id) {
      row.child(
        IconButton.new("pin", session.pinned ? "star-fill" : "star", session.pinned ? "Unpin session" : "Pin session")
          .variant("ghost")
          .selected(session.pinned === true)
          .on_click(() => send({ type: "set_pinned", pi_session_id: session.pi_session_id, pinned: !session.pinned })),
      );
    }
    // a folder with no file open has no session yet
    if (!session.id) return row;
    return row.child(IconButton.new("close-session", "close", "Close session").variant("ghost").on_click(() => this.close({ session: session.id })));
  }

  /** The core has no command that only ends an agent's turn: it stops the agent and resumes the conversation. */
  restartButton(session, tab) {
    if (tab.status === "exited") {
      return IconButton.new("restart", "play", "Resume").variant("ghost").on_click(() => send({ type: tab.kind === "pi" ? "pi_restart" : "claude_restart", tab_id: tab.id }));
    }
    const working = tab.agent === "working";
    return IconButton.new("restart", working ? "square" : "rotate-cw", working ? "Stop and restart" : "Restart")
      .variant("ghost")
      .on_click(() => send({ type: "restart_session", session: session.id, tab_id: tab.id }));
  }

  // ---- its panes ----

  paneList() {
    return panesOf(this.tree.value, this.tabs.value, this.ide.value);
  }

  focusedPane() {
    const panes = this.paneList();
    return panes.find((pane) => pane.id === this.tree.value?.focused) ?? panes[0];
  }

  focusedTab() {
    const pane = this.focusedPane();
    return pane?.tabs.find((tab) => tab.id === pane.active);
  }

  /**
   * A new pane has a new shell in it; one of the IDE's takes the tab in front along, as a shell is not
   * a file's neighbour. A tab that is dropped on one goes into the new pane.
   */
  splitButtons(where, pane) {
    const alone = this.ide.value && !(pane?.tabs.length > 1);
    const split = (direction) => () => send({ type: "split_pane", direction, ...(pane?.id && { pane: pane.id }), ...(this.ide.value && { tab_id: pane.active }) });
    return [["split-h", "right", "Split right"], ["split-v", "down", "Split down"]].map(([icon, direction, label]) =>
      div()
        .id(`${where}-${icon}-drop`)
        .flex_none()
        .on_drop(({ paths }) => this.dropped(paths, (tab) => ({ type: "split_pane", direction, ...(pane?.id && { pane: pane.id }), tab_id: tab.id })))
        .child(IconButton.new(`${where}-${icon}`, icon, label).variant("ghost").size("sm").disabled(!pane || alone).on_click(split(direction))));
  }

  /** Sends what `request` makes of the tab that was dropped; nothing for a file, or a tab that is gone. */
  dropped(paths, request) {
    const tab = this.tabs.value.find((one) => one.id === droppedOf(paths));
    const command = tab && request(tab);
    if (command) send(command);
  }

  panes(session) {
    const tree = this.tree.value;
    const panes = this.paneList();
    const zoomed = tree?.zoomed ? panes.find((pane) => pane.id === tree.zoomed) : null;
    const shown = (pane) => this.pane(session, pane, panes.length > 1);
    let content;
    if (panes.length === 0) content = this.emptySet(session);
    else if (zoomed || panes.length === 1 || !tree?.layout) content = shown(zoomed ?? this.focusedPane());
    else content = this.split(tree.layout, (id) => shown(panes.find((pane) => pane.id === id)));
    return div().flex_1().min_h_0().w_full().child(content);
  }

  /** A node of the core's tree: a pane, or two nodes with a divider to drag between them. */
  split(node, shown) {
    if (!node.split) return shown(node.pane);
    const right = node.dir === "right";
    const dragged = this.drag?.split === node.split;
    const share = dragged ? this.drag.share : node.per_100k / 100_000;
    const side = (child, part) => div().flex_grow(part).flex_shrink(1).flex_basis(0).min_w_0().min_h_0().overflow_hidden().child(this.split(child, shown));
    const divider = div()
      .id(`divider-${node.split}`)
      .flex_none()
      .flex()
      .justify_center()
      .on_mouse_down("left", (_, cx) => {
        this.drag = { split: node.split, share };
        cx.notify();
      })
      .child(Divider.new().vertical(right));
    return div()
      .id(`split-${node.split}`)
      .size_full()
      .flex()
      .when(!right, (box) => box.flex_col())
      .when(dragged, (box) =>
        box
          .on_mouse_move(({ local_position, bounds, pressed_button }, cx) => {
            if (pressed_button !== "left") return;
            this.drag.share = Math.min(0.95, Math.max(0.05, right ? local_position.x / bounds.width : local_position.y / bounds.height));
            cx.notify();
          })
          .on_window_mouse_up("left", (_, cx) => this.letGo(cx)))
      .child(side(node.a, share))
      .child(right ? divider.w(DIVIDER).h_full().cursor_col_resize() : divider.h(DIVIDER).w_full().flex_col().cursor_row_resize())
      .child(side(node.b, 1 - share));
  }

  letGo(cx) {
    const { drag } = this;
    if (!drag) return;
    cx.spawn(async (cx) => {
      await send({ type: "set_split", split: drag.split, ratio: drag.share });
      // the core's own share is in the store by now
      if (this.drag === drag) this.drag = null;
      cx.notify();
    });
  }

  emptySet(session) {
    if (!this.ide.value) return EmptyState.new("No tab is open").action(Button.new("empty-shell").label("New shell").icon("terminal").on_click(() => send({ type: "new_shell_tab", session: session.id })));
    return EmptyState.new("No file is open").icon("file").action(Button.new("empty-explorer").label("Show the explorer").on_click(() => setUi({ ide_open: true, ide_tab: "explorer" })));
  }

  pane(session, pane, split) {
    const focused = !split || pane.id === this.tree.value.focused;
    const tab = pane.tabs.find((one) => one.id === pane.active);
    const front = this.modOver(pane);
    let content;
    if (front) content = ModSlot.new(`mod-${front.mod}-${front.pane}`, { mod: front.mod, pane: front.pane });
    else content = tab ? this.surface(session, tab) : EmptyState.new("This pane is empty");
    return div()
      .id(`pane-${pane.id}`)
      .size_full()
      .min_w_0()
      .min_h_0()
      .flex()
      .flex_col()
      .when(!focused, (box) => box.on_mouse_down("left", () => send({ type: "focus_pane", pane: pane.id })))
      .child(this.strip(session, pane, split, focused, front))
      .child(Divider.new())
      .child(
        div()
          .id(`body-${pane.id}`)
          .flex_1()
          .min_h_0()
          .w_full()
          .overflow_hidden()
          .when(split, (box) => box.on_drop(({ paths }) => this.dropped(paths, (one) => one.pane !== pane.id && { type: "move_tab", tab_id: one.id, pane: pane.id })))
          .child(content),
      );
  }

  /**
   * The mods' panes are in one strip only, as each is one view: that of the first pane, or of the one
   * that is zoomed.
   */
  hasMods(pane) {
    const panes = this.paneList();
    return pane.id === (panes.find((one) => one.id === this.tree.value?.zoomed) ?? panes[0]).id;
  }

  /** The mod's pane that is in front in `pane`. */
  modOver(pane) {
    const front = this.modFront;
    if (front?.over !== pane.active || !this.hasMods(pane)) return undefined;
    return this.modPanes.value.find((one) => one.mod === front.mod && one.pane === front.pane);
  }

  /** What a tab shows. Its id is the tab's own, so the window keeps the same one wherever the tab goes. */
  surface(session, tab) {
    if (tab.mod_id && tab.pane_id) return ModSlot.new(`mod-${tab.id}`, { mod: tab.mod_id, pane: tab.pane_id });
    const kind = surfaceKindOf(tab);
    if (kind) return Surface.new(`tab-${tab.id}`, { kind, tab: tab.id, session: session.id });
    return EmptyState.new(titleOf(tab)).description("This tab has a page of its own.");
  }

  // ---- a pane's strip ----

  strip(session, pane, split, focused, front) {
    const zoomed = this.tree.value?.zoomed === pane.id;
    const small = (id, icon, label) => IconButton.new(`${id}-${pane.id}`, icon, label).variant("ghost").size("sm");
    const strip = Row.new()
      .h(STRIP)
      .flex_none()
      .inset("xs", "none")
      .spacing("xxs")
      .child(
        div()
          .id(`tabs-${pane.id}`)
          .flex()
          .flex_1()
          .min_w_0()
          .overflow_x_scroll()
          .when(Boolean(pane.id) && canArrange(session), (box) => box.on_drop(({ paths }) => this.dropped(paths, (tab) => ({ type: "move_tab", tab_id: tab.id, pane: pane.id }))))
          .children([
            ...pane.tabs.map((tab, i) => this.tab(session, pane, tab, i, !front && tab.id === pane.active, focused)),
            ...(this.hasMods(pane) ? this.modPanes.value.map((one) => this.modTab(pane, one, one === front, focused)) : []),
          ]),
      );
    // under a mod's pane, the tab the core has in front is not the one that is seen
    if (pane.active && !front) strip.child(small("tab-menu", "ellipsis", "Tab actions").on_click(() => this.openTabMenu(pane.active)));
    if (!this.ide.value) {
      strip
        .child(small("new-shell", "terminal", "New shell").on_click(() => send({ type: "new_shell_tab", session: session.id, ...(pane.id && !session.machine && { pane: pane.id }) })))
        .child(small("new-browser", "browser", "New browser").disabled(Boolean(session.home || session.machine)).on_click(() => this.newBrowser(session, pane, focused)))
        .child(small("new-app", "app-tab", "Open one of the project's apps").disabled(Boolean(session.home || session.machine)).on_click(() => void this.chooseApp(session.id)));
    }
    strip.child(small("new-chat", "plus", "New chat").on_click(newChat));
    if (!split) return strip;
    return strip
      .child(Divider.new().vertical())
      .children(canArrange(session) ? this.splitButtons(`pane-${pane.id}`, pane) : [])
      .child(small("zoom", zoomed ? "minimize" : "maximize", zoomed ? "Show every pane" : "Zoom pane").on_click(() => send({ type: "zoom_pane", pane: pane.id, zoom: !zoomed })))
      .child(small("close-pane", "close", "Close pane, keep its tabs").on_click(() => send({ type: "close_pane", pane: pane.id })));
  }

  /** `browser_open` opens in the pane that has the focus. */
  async newBrowser(session, pane, focused) {
    if (!focused && !(await send({ type: "focus_pane", pane: pane.id })).ok) return;
    await send({ type: "browser_open", session: session.id, url: "" });
  }

  /** Offers the apps of `.deckhand/apps.json`: those of the press that came last, while its session is on screen. */
  async chooseApp(session) {
    const gen = ++this.appsGen;
    const { ok, data } = await send({ type: "app_declared", session });
    if (!ok || gen !== this.appsGen || this.session.value?.id !== session) return;
    // the core opens an app by its name, the first that has it (`app_entry`, src/core/app_tab_core.odin): another is out of reach
    const apps = (data?.apps ?? []).filter(({ name }, i, all) => all.findIndex((one) => one.name === name) === i);
    if (apps.length === 0) return toast("This project declares no apps: list them in .deckhand/apps.json");
    this.appsFor = session;
    this.appMenu.set_items(apps.map(({ name, argv }) => ({ id: name, label: name, section: "Apps", detail: (argv ?? []).join(" ") })));
    this.appMenu.open();
  }

  tab(session, pane, tab, index, active, focused) {
    const mark = markOf(tab);
    /** @type {"primary" | "secondary" | "muted"} */
    const ink = active && focused && !tab.preview ? "primary" : active ? "secondary" : "muted";
    const title = Text.new(titleOf(tab)).size("sm").ink(ink).weight(active && focused ? "medium" : "normal").min_w_0();
    const label = Row.new()
      .label(describe(tab))
      .selected(active)
      .spacing("xs")
      .inset("sm", "xxs")
      .min_w_0()
      .on_click(({ click_count }, cx) => {
        this.modFront = null;
        cx.notify();
        send(tab.preview && click_count > 1 ? { type: "keep_tab", tab_id: tab.id } : { type: "focus_tab", tab_id: tab.id });
      })
      .child(Icon.new(iconOf(tab)).size("sm").ink(ink))
      .child(tab.preview ? title.italic() : title)
      .when(mark != null, (row) => row.child(Icon.new(mark.icon).size("sm").ink(mark.ink)))
      .when(tab.dirty === true, (row) => row.child(Text.new("●").size("xs").ink("accent").flex_none()))
      .when(tab.pinned === true, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
    // beside the label, not in it: closing a tab does not focus it first
    const closes = isLoose(tab, this.mainTab.value);
    const row = Row.new()
      .child(label)
      .when(closes, (row) => row.child(IconButton.new(`close-${tab.id}`, "close", `Close ${titleOf(tab)}`).variant("ghost").size("sm").on_click(() => this.close({ tab_id: tab.id }))));
    // a tab that is dropped on this one takes its place
    const place = (one) => one.id !== tab.id && { type: "move_tab", tab_id: one.id, pane: pane.id, index };
    return div()
      .id(`strip-tab-${tab.id}`)
      .flex_none()
      .max_w(240)
      .on_mouse_down("right", () => this.openTabMenu(tab.id))
      .when(Boolean(pane.id) && canArrange(session), (box) => box.drag_paths(dragOf(tab)).on_drop(({ paths }) => this.dropped(paths, place)))
      .child(row);
  }

  /** A mod's pane among the tabs. It is there while its mod runs, so it has no close and no menu. */
  modTab(pane, one, active, focused) {
    /** @type {"primary" | "secondary" | "muted"} */
    const ink = active && focused ? "primary" : active ? "secondary" : "muted";
    return Row.new()
      .label(`${one.title}, mod ${one.mod}`)
      .selected(active)
      .spacing("xs")
      .inset("sm", "xxs")
      .flex_none()
      .max_w(240)
      .on_click((_, cx) => {
        this.closeTabMenu();
        this.modFront = { mod: one.mod, pane: one.pane, over: pane.active };
        cx.notify();
      })
      .child(Icon.new(iconOf({ kind: "mod" })).size("sm").ink(ink))
      .child(Text.new(one.title).size("sm").ink(ink).min_w_0());
  }

  // ---- a tab's menu ----

  /** By what is so now: the menu may have been open for a while. */
  tabActions() {
    const pane = this.paneList().find((one) => one.tabs.some((tab) => tab.id === this.menuTab));
    if (!pane) return [];
    return tabActionsOf(this.session.value, this.tree.value, pane, pane.tabs.find((tab) => tab.id === this.menuTab), this.mainTab.value);
  }

  openTabMenu(tab_id) {
    this.menuTab = tab_id;
    this.tabMenu.set_items(this.tabActions().map(({ commands, ...item }) => item));
    this.tabMenu.open();
  }

  /** A palette has no `close`: it goes with its state. */
  closeTabMenu() {
    if (!this.tabMenu.is_open()) return;
    this.tabMenu.release();
    this.tabMenu = PaletteState.new();
  }

  async runTabAction(id) {
    const action = this.tabActions().find((one) => one.id === id && !one.disabled);
    for (const command of action?.commands ?? []) {
      // one question about unsent comments at a time: the core keeps only the last
      if ((await send(command)).error === "pending_comments") return;
    }
  }

  // ---- closing ----

  /** `what`: `{ tab_id }` or `{ session }`. The core asks to confirm what would be lost. */
  async close(what, comments) {
    const { ok, error } = await send(closing(what, comments));
    // of a tab's the core says so in the store, also when a shortcut closed it
    if (error === "pending_comments" && what.session) this.askComments(what);
    return ok;
  }

  askComments(what) {
    this.closing = what;
    this.unsent.open();
  }

  unsentComments() {
    const tab = this.closing?.tab_id;
    const answer = async (comments) => {
      const what = this.closing;
      this.unsent.commit();
      // not closed after all: the core stops asking, so that the next try asks again
      if (!(await this.close(what, comments))) await send({ type: "comments_ask_cancel" });
    };
    return FormModal.new(this.unsent, tab ? "Send this tab's comments first?" : "Drop this session's comments?")
      .description(tab ? "The agent has not got the comments you made here." : "The agent has not got the comments you made. They go with the session.")
      .submit_label(tab ? "Send and close" : "Drop and close")
      .on_submit(() => void answer(tab ? "send" : "drop"))
      .when(Boolean(tab), (modal) => modal.footer_action(Button.new("drop-comments").label("Drop and close").variant("danger").on_click(() => answer("drop"))))
      .on_close((committed) => {
        this.closing = null;
        if (!committed) send({ type: "comments_ask_cancel" });
      });
  }
}

/** @returns {import("deckhand").Command} */
function closing({ tab_id, session }, comments) {
  const answer = comments ? { comments } : {};
  return tab_id ? { type: "close_tab", tab_id, ...answer } : { type: "close_session", session, ...answer };
}

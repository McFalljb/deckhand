// The work area: the session on screen, with its name and actions, a strip of tabs over each of its
// panes, and in the panes the terminals, editors and pages, which the window draws itself.

import { Background, View, div } from "gpui-kit";
import { Area, Badge, Button, Divider, DropArea, EmptyState, FormModal, HeaderBar, Icon, IconButton, Input, InputState, OverlayState, Panel, Row, Stack, Text, Tooltip } from "deckhand-ui";
import { ModSlot, Surface, command, run, setUi, store, toast, watch } from "deckhand";
import { pathsToType } from "../../lib/paths.js";
import { shallow } from "../../lib/store.js";
import { bar, waitsOf } from "../atlas/bar.js";
import { titleSpace, watchTitle } from "../sidebar/title.js";
import { refusalOf } from "../modals/agents.js";
import { deck, deckOf } from "./deck.js";
import { Handoff } from "./handoff.js";
import { Menus } from "./menu.js";
import {
  canArrange, describe, dragOf, droppedOf, harnessOf, iconOf, ideHostOf, inIde, isAgent, isAway, isLoose, machineOf, markOf, modPanesOf, modesOf, panesOf, placeOf, placesOf, renameOf, restartOf, sessionOf,
  splitOf, surfaceKindOf, tabActionsOf, tabsOf, tipOf, titleOf, treeOf,
} from "./model.js";
import { NewTab } from "./new_tab.js";
import { Notices } from "./notices.js";
import { rail, railNotices, railOf, railToggle } from "./rail.js";
import { follow, reopen, send } from "./send.js";

const HEADER = 45; // The shared window row ends where the pane outlines begin.
const STRIP = 36;
const UNDERLINE = 2; // as high as the accent's own (`Divider`)
const TITLE_MIN = 120;
const DIVIDER = 5;
/** Of files that are dropped on a pane together. */
const OPENED_MAX = 20;

const changesOf = (s) => s.files?.changes?.count ?? 0;
const sameRows = (a, b) => a.length === b.length && a.every((one, i) => shallow(one, b[i]));

export default class Work extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.titleHere = watchTitle();
    this.integrated = watch((s) => !!s.ui.traffic_lights);
    this.session = watch(sessionOf, shallow);
    this.place = watch(placeOf, shallow);
    this.tabs = watch(tabsOf, shallow);
    this.tree = watch(treeOf);
    this.ide = watch(inIde);
    this.modPanes = watch(modPanesOf, sameRows);
    this.mainTab = watch((s) => s.tabs?.main_tab ?? 0);
    this.backSession = watch((s) => s.desk.back_session ?? 0);
    this.rail = watch(railOf, shallow); // the agent sidebar, while it is shut
    // Close only on leaving, never on opening a drawer beside a session (or before Files arrives).
    // Wait until the store has finished notifying watchers; a reopen cancels the pending close.
    let move = 0;
    watch(ideHostOf, (was, now) => {
      if (was === now) return true;
      const here = ++move;
      if (was !== null && now !== null && now !== "ide") {
        void Promise.resolve().then(() => {
          if (move === here) setUi({ ide_open: false });
        });
      }
      return false;
    });
    this.modes = watch(modesOf, shallow);
    this.machine = watch(machineOf, shallow);
    this.sessions = watch(deckOf, sameRows); // while none of them is on screen
    this.atlasWidth = Infinity;
    this.atlas = watch((s) => (s.desk.home_open ? { name: s.atlas.name, waits: waitsOf(s) } : null), shallow); // while it is on screen
    this.ideCommit = watch((s) => /** @type {any} */ (s.ui.ide_commit) ?? null); // what a commit did to a file (ide/history.js)
    this.ideNote = watch((s) => /** @type {any} */ (s.ui.ide_note) ?? null); // why the IDE cannot show a change here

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
    this.savingName = false;

    this.notices = new Notices(cx);
    this.handoff = new Handoff();
    this.unsent = OverlayState.new("modal");
    /** What waits for an answer about its unsent comments: a tab, or a session. */
    this.closing = null;
    const asked = follow((s) => s.tabs?.items?.find((tab) => tab.comments_ask)?.id, (tab_id) => (tab_id ? this.askComments({ tab_id }) : this.closing?.tab_id && this.unsent.dismiss()));
    if (asked.value) this.askComments({ tab_id: asked.value }); // since before the panel was there

    this.menus = new Menus(cx);
    follow(changesOf, () => this.menus.palette.is_open() && this.menus.offer()); // counted since the + was pressed
    this.adding = new NewTab();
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

  render(cx) {
    const { colors, radius } = cx.theme();
    this.colors = colors;
    this.tabRadius = radius.md;
    const session = this.session.value;
    // One outline encloses the notices and the entire pane tree, below the shared title.
    const column = Stack.new().spacing("none").flex_1().min_w_0().h_full();
    const work = Panel.new().frame("work").spacing("none").flex_1().min_h_0();
    const notices = this.notices.render(session, session && this.focusedTab());
    if (session && !session.home) column.child(this.header(session));
    if (!session && this.integrated.value) column.child(Stack.new().h(HEADER).flex_none());
    if (notices) work.child(notices);
    const [note, commit] = [this.ideNote.value, this.ideCommit.value];
    if (commit) work.child(this.commitDiff(commit));
    else if (note) work.child(EmptyState.new(note.title).icon("replace").description(note.text).action(Button.new("note-explorer").label("Show the explorer").on_click(() => setUi({ ide_tab: "tree" }))));
    else work.child(session ? this.panes(session) : deck(this.sessions.value, (what) => void this.close(what)));
    column.child(work).child(this.renameForm()).child(this.handoff.render()).child(this.unsentComments()).child(this.adding.appDialog()).child(this.adding.fileDialog()).child(this.menus.render());
    const shut = session && this.rail.value;
    const row = div()
      .flex_1()
      .min_h_0()
      .w_full()
      .flex()
      .flex_row()
      .child(column)
      .children(shut ? [div().flex_none().w(1).h_full(), rail(shut, this.colors, () => this.menus.show("notices", () => railNotices(store.getState())), this.integrated.value, session.home)] : []);
    return Area.new(session?.home ? "atlas" : this.place.value.dock ? "dock" : "none")
      .size_full()
      .when(session?.home === true, (it) => it.child(this.atlasBar(session)))
      .child(row);
  }

  // ---- Atlas ----

  /** Over all of the work, the rail too, as over Atlas's pages. */
  atlasBar(session) {
    const { name, waits } = this.atlas.value ?? { waits: 0 };
    const chat = this.mainTab.value;
    const pane = this.focusedPane();
    return bar(
      this,
      {
        name,
        waits,
        on: pane?.active === chat && !this.modOver(pane) ? "chat" : "",
        go: (id) => (id === "chat" ? this.bringForward(chat) : setUi({ atlas_open: true, atlas_tab: id })),
        back: () => void send({ type: "set_home", open: false }),
      },
      IconButton.new("atlas-new-tab", "plus", "New tab").variant("ghost").on_click(() => this.menus.show("newTab", () => this.newTabs(session, pane, true))),
      IconButton.new("session-menu", "ellipsis", "Session actions").variant("ghost").on_click(() => this.menus.show("session", () => this.sessionActions(this.session.value))),
      IconButton.new("inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")),
      ...(this.integrated.value && this.rail.value ? [railToggle()] : []),
    );
  }

  bringForward(tab_id) {
    this.modFront = null;
    this.cx.notify();
    void send({ type: "focus_tab", tab_id });
  }

  // ---- the session ----

  /** Where the session is, the modes of its project, and what is done with all of it. */
  header(session) {
    const { project, branch, worktree, at, dock } = this.place.value;
    const back = this.backSession.value;
    const title = session.title || (session.agent === "files" ? "Files" : "Untitled session");
    const where = `${dock ? "Dry Dock · " : ""}${branch ? `${worktree ? "Worktree" : "Branch"} ${branch}` : project}`;
    return (this.integrated.value ? Row.new().flex_none().w_full() : HeaderBar.new())
      .min_h(HEADER)
      .flex_wrap()
      .inset("sm", "none")
      .spacing("sm")
      .when(!!this.titleHere.value, (row) => row.child(titleSpace(this.titleHere.value, 8)))
      .child(
        Row.new()
          .flex_1()
          .min_w(TITLE_MIN)
          .overflow_hidden()
          .spacing("xs")
          .when(back !== 0, (row) => row.child(IconButton.new("back", "arrow-left", "Back to the session you came from").variant("ghost").on_click(() => void send({ type: "focus_session", session: back }))))
          .child(Icon.new(iconOf({ kind: session.agent, harness: harnessOf(session) })).flex_none())
          .when(dock, (row) => row.child(Icon.new("dry-dock").ink("accent").flex_none()))
          .when(project !== "", (row) =>
            row.child(Button.new("project").label(project).tooltip(where).variant("ghost").size("sm").on_click(() => this.menus.show("project", () => this.places()))).child(Text.new("/").ink("muted").flex_none().mr(4)),
          )
          .child(Tooltip.new(title).min_w_0().child(Text.new(title).weight("semibold").min_w_0()))
          .when(renameOf(session, title) != null, (row) => row.child(IconButton.new("rename", "pencil", "Rename session").variant("ghost").size("sm").on_click(() => this.startRename(session))))
          .when(at !== "", (row) => row.child(Text.new(at).size("sm").ink("muted").flex_none())),
      )
      .child(this.actions(session).ml_auto());
  }

  /** Switches between the session's panes and the dedicated IDE view. */
  toggleIde(session) {
    if (this.ide.value) {
      const back = this.backSession.value;
      setUi({ ide_open: false });
      if (session.agent !== "files") void send({ type: "set_left_tab", tab: "sessions", keep_layout: true });
      else void send(back ? { type: "focus_session", session: back } : { type: "show_no_session" });
      return;
    }
    setUi({ ide_open: true, ide_tab: "tree" });
    void send({ type: "set_left_tab", tab: "files", keep_layout: true });
  }

  /** What the project's name opens: the other sessions of it, and the other projects. */
  places() {
    return [
      ...placesOf(store.getState()).map(({ id, label, section, detail }) => ({ id: `session-${id}`, label, section, detail, on: () => reopen(id) })),
      { id: "new", label: "New session…", section: "Open", on: () => setUi({ new_menu_open: true }) },
      { id: "open", label: "Open project…", section: "Open", on: () => run("add_project") },
    ];
  }

  startRename(session) {
    this.renameGen++;
    this.savingName = false;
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
      .submitting(this.savingName)
      .on_submit(() => void this.rename(name))
      .on_close(() => void this.renameGen++)
      .child(Input.new(this.name).label("Name").disabled(this.savingName));
  }

  async rename(name) {
    if (this.savingName || !name) return;
    const gen = this.renameGen;
    const wanted = () => gen === this.renameGen;
    this.savingName = true;
    this.cx.notify();
    const { ok } = await send(renameOf(this.named, name), wanted);
    if (!wanted()) return;
    this.savingName = false;
    if (ok) this.renaming.commit();
    this.cx.notify();
  }

  actions(session) {
    const away = Boolean(session.machine);
    const [, , jobsLabel = "Jobs", toolsLabel = "Tools"] = this.modes.value;
    return Row.new()
      .spacing("xxs")
      .flex_none()
      .justify("end")
      .child(
        Row.new()
          .spacing("xxs")
          .when(!away, (r) => r.child(IconButton.new("mode-ide", "square-code", this.ide.value ? "Return to session" : "Open IDE").variant("ghost").selected(this.ide.value === true).on_click(() => this.toggleIde(session))))
          .child(IconButton.new("mode-jobs", "calendar", jobsLabel).variant("ghost").on_click(() => run("show_jobs")))
          .child(IconButton.new("mode-tools", "wrench", toolsLabel).variant("ghost").on_click(() => run("show_tools")))
          .child(IconButton.new("mode-settings", "settings", "Project settings").variant("ghost").on_click(() => run("show_project_settings")))
          .child(Divider.new().vertical()),
      )
      .child(IconButton.new("inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")))
      .when(Boolean(session.pi_session_id), (row) =>
        row.child(
          IconButton.new("pin", session.pinned ? "star-fill" : "star", session.pinned ? "Unpin session" : "Pin session")
            .variant("ghost")
            .selected(session.pinned === true)
            .on_click(() => void send({ type: "set_pinned", pi_session_id: session.pi_session_id, pinned: !session.pinned })),
        ),
      )
      .child(IconButton.new("session-menu", "ellipsis", "Session actions").variant("ghost").on_click(() => this.menus.show("session", () => this.sessionActions(this.session.value))));
  }

  /** The `⋯` of the header: what is done with the pane that has the focus, and with the session. @returns {import("./menu.js").Item[]} */
  sessionActions(session) {
    if (!session) return []; // it closed while its menu was open
    const pane = this.focusedPane();
    const tab = this.focusedTab();
    // the agent in front, or the session's own
    const agent = isAgent(tab) ? tab : this.tabs.value.find((one) => one.id === this.mainTab.value && isAgent(one));
    /** @param {string} section @param {string} id @param {string} label @param {any} command null when it cannot be now */
    const item = (section, id, label, command) => ({ id, label, section, disabled: !command, on: () => void send(command) });
    const split = (direction) => splitOf(pane, this.ide.value, direction, this.ide.value ? tab : undefined);
    /** @type {import("./menu.js").Item[]} */
    const items = canArrange(session) ? [item("Pane", "split-right", "Split right", split("right")), item("Pane", "split-down", "Split down", split("down")), this.zoom(pane)] : [];
    if (tab?.kind === "browser" && tab.loading) items.push(item("Tab", "stop", "Stop loading", { type: "browser_stop", tab_id: tab.id }));
    if (tab?.kind === "app") {
      items.push(item("Tab", "restart-app", "Restart the app", { type: "app_restart", tab_id: tab.id }));
      items.push(item("Tab", "inspect-app", "Show the app's boxes", { type: "app_inspect", tab_id: tab.id, on: true }));
    }
    if (session.agent !== "files" && !session.home) items.push({ id: "handoff", label: "Hand off…", section: "Session", on: () => setUi({ handoff_open: true }) });
    if (agent) {
      const { label, command } = restartOf(session, agent);
      items.push(item("Session", "restart", label, command));
      if (agent.status === "exited" && agent.pick_model) items.push(item("Session", "restart-model", "Restart with model…", { ...command, pick_model: true }));
    }
    // a folder with no file open has no session yet
    if (!session.home && session.id) items.push({ id: "close-session", label: "Close session", section: "Session", on: () => void this.close({ session: session.id }) });
    return items;
  }

  /** One pane fills the work, or all of them are there again. */
  zoom(pane) {
    const zoomed = Boolean(this.tree.value?.zoomed);
    return { id: "zoom", label: zoomed ? "Unzoom" : "Zoom", section: "Pane", disabled: !zoomed && this.paneList().length < 2, on: () => void send({ type: "zoom_pane", ...(pane?.id && { pane: pane.id }), zoom: !zoomed }) };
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

  /** Sends what `request` makes of the tab that was dropped; nothing for a file, or a tab that is gone. */
  dropped(paths, request) {
    const tab = this.tabs.value.find((one) => one.id === droppedOf(paths));
    const command = tab && request(tab);
    if (command) void send(command);
  }

  /**
   * Files that were dropped on a pane, of the Explorer or of the Finder, by what it shows (`pane_drop_action`,
   * src/core/files_drops.odin): a terminal gets their quoted paths, an agent has them typed in its prompt and
   * never sent, and any other has them opened in it. The Finder's are typed whole: an agent takes an image by
   * its path.
   */
  async droppedFiles(session, pane, paths, finder) {
    const tab = pane?.tabs.find((one) => one.id === pane.active);
    if (tab && surfaceKindOf(tab) === "terminal") {
      if (tab.status === "exited") return toast("Its program is not running", "warning");
      const agent = isAgent(tab);
      const text = pathsToType(paths, { agent, cwd: finder ? "" : session.cwd });
      if (!text) return toast("A name has a character that cannot be typed", "warning");
      return void (await send({ type: "send_text", tab_id: tab.id, text, ...(agent && { generated: true }) }));
    }
    if (pane?.id && this.paneList().length > 1) await send({ type: "focus_pane", pane: pane.id });
    for (const path of paths.slice(0, OPENED_MAX)) await send({ type: "open_file", path });
  }

  /** Another machine has none of this Mac's files: they are for nothing there, and the window does not open them either. */
  takesDrops(session, pane, content) {
    if (session.machine) return div().size_full().on_drop(() => {}).child(content);
    const area = DropArea.new(`drop-${pane?.id ?? "none"}`).on_drop((paths, finder) => {
      if (!droppedOf(paths)) void this.droppedFiles(session, pane, paths, finder);
    });
    if (pane?.id && canArrange(session)) {
      // The core accounts for minimum sizes, the pane limit and a source that would disappear.
      const axes = this.tree.value?.split_axes?.[pane.id];
      const center = [], horizontal = [], vertical = [];
      for (const tab of this.tabs.value) {
        if ((tab.set === "ide") !== this.ide.value) continue;
        if (tab.pane !== pane.id) center.push(tab.id);
        const allowed = axes?.[tab.pane] ?? "";
        if (allowed.includes("x")) horizontal.push(tab.id);
        if (allowed.includes("y")) vertical.push(tab.id);
      }
      area.on_tab_drop((tab_id, zone) => {
        if (zone === "center") void send({ type: "move_tab", tab_id, pane: pane.id });
        else void send({ type: "split_pane", tab_id, pane: pane.id, direction: zone });
      }, center, horizontal, vertical);
    }
    return area.child(content);
  }

  panes(session) {
    const tree = this.tree.value;
    const panes = this.paneList();
    const zoomed = tree?.zoomed ? panes.find((pane) => pane.id === tree.zoomed) : null;
    const shown = (pane) => this.pane(session, pane, panes.length > 1);
    let content;
    if (panes.length === 0) content = this.takesDrops(session, null, this.emptySet(session));
    else if (zoomed || panes.length === 1 || !tree?.layout) content = shown(zoomed ?? this.focusedPane());
    else content = this.split(tree.layout, (id) => shown(panes.find((pane) => pane.id === id)));
    return Stack.new().spacing("none").flex_1().min_h_0().w_full().child(content);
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
      .on_mouse_down("left", ({ click_count }, cx) => {
        const twice = click_count > 1; // the two sides are made equal
        this.drag = twice ? null : { split: node.split, share };
        if (twice) void send({ type: "set_split", split: node.split, ratio: 0.5 });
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
    if (!this.ide.value) return EmptyState.new("No tab is open").action(Button.new("empty-shell").label("New shell").icon("terminal").on_click(() => void send({ type: "new_shell_tab", session: session.id })));
    return EmptyState.new("No file is open").icon("file").action(Button.new("empty-explorer").label("Show the explorer").on_click(() => setUi({ ide_open: true, ide_tab: "tree" })));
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
      .when(!focused, (box) => box.on_mouse_down("left", () => void send({ type: "focus_pane", pane: pane.id })))
      .children(this.strip(session, pane, focused, front))
      .child(
        div()
          .id(`body-${pane.id}`)
          .flex_1()
          .min_h_0()
          .w_full()
          .overflow_hidden()
          .child(front ? content : this.takesDrops(session, pane, content)),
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

  /** What a commit did to a file, over the tabs until it is closed. */
  commitDiff({ root, hash, short, subject, path, from }) {
    const close = () => setUi({ ide_commit: null });
    const box = div().flex_1().min_h_0().w_full().flex().flex_col();
    box.on_key_down((event, cx) => event.keystroke === "escape" && (cx.stop_propagation(), close()));
    return box
      .child(
        Row.new()
          .h(STRIP)
          .flex_none()
          .spacing("sm")
          .inset("md", "none")
          .child(Text.new(short).size("sm").ink("muted").mono().flex_none())
          .child(Text.new(subject).size("sm").flex_1().min_w_0().truncate())
          .child(IconButton.new("commit-close", "close", "Back to the tabs (Esc)").size("sm").variant("ghost").on_click(close)),
      )
      .child(Divider.new())
      .child(div().flex_1().min_h_0().w_full().child(Surface.new("commit-diff", { kind: "diff", root, commit: hash, path, ...(from && { from }) })));
  }

  /** What a tab shows. Its id is the tab's own, so the window keeps the same one wherever the tab goes. */
  surface(session, tab) {
    if (tab.mod_id && tab.pane_id) return ModSlot.new(`mod-${tab.id}`, { mod: tab.mod_id, pane: tab.pane_id });
    const kind = surfaceKindOf(tab);
    if (kind === "terminal" && isAway(this.machine.value)) {
      return EmptyState.new("Output unavailable").icon("network").description(`It shows again once ${this.machine.value.name} is connected.`);
    }
    if (kind) return Surface.new(`tab-${tab.id}`, { kind, tab: tab.id, session: session.id });
    return EmptyState.new(titleOf(tab)).description("This tab has a page of its own.");
  }

  // ---- a pane's strip ----

  newTabs(session, pane, focused) {
    return this.adding.items({ session, pane, focused, ide: this.ide.value, changes: changesOf(store.getState()), chat: this.place.value.chat });
  }

  /**
   * The tabs of a pane; `front`: the mod's pane that is over them. Atlas's chat is in Atlas's bar, so of its
   * one pane only the others are here, and without any there is no strip.
   */
  strip(session, pane, focused, front) {
    const inBar = (tab) => session.home && this.paneList().length === 1 && tab.id === this.mainTab.value;
    const tabs = pane.tabs.filter((tab) => !inBar(tab));
    const mods = this.hasMods(pane) ? this.modPanes.value : [];
    if (session.home && tabs.length + mods.length === 0) return [];
    const small = (id, icon, label) => IconButton.new(`${id}-${pane.id}`, icon, label).variant("ghost").size("sm");
    const strip = Row.new()
      .h(STRIP + 1) // keep the former divider's point in the strip, not the terminal
      .flex_none()
      .inset("xs", "none")
      .spacing("xxs")
      .child(
        div()
          .id(`tabs-${pane.id}`)
          .flex()
          .flex_1()
          .h_full()
          .min_w_0()
          .overflow_x_scroll()
          .when(Boolean(pane.id) && canArrange(session), (box) => box.on_drop(({ paths }) => this.dropped(paths, (tab) => ({ type: "move_tab", tab_id: tab.id, pane: pane.id }))))
          .children([
            ...tabs.map((tab) => this.tab(session, pane, tab, pane.tabs.indexOf(tab), !front && tab.id === pane.active, focused)),
            ...mods.map((one) => this.modTab(pane, one, one === front, focused)),
          ]),
      )
      .when(!session.home, (row) => row.child(small("new-tab", "plus", "New tab").on_click(() => {
        if (!session.machine) void command({ type: "changes_list" }); // counts them anew; its number comes in the store
        this.menus.show("newTab", () => this.newTabs(session, pane, focused));
      })))
      .child(small("tab-menu", "ellipsis", "Tab actions").on_click(() => this.menus.show("pane", () => this.paneActions(pane.id))));
    return [strip];
  }

  /** The `⋯` of a strip, by what is so when it is asked: what its tab in front has, and the pane. @returns {import("./menu.js").Item[]} */
  paneActions(id) {
    const panes = this.paneList();
    const pane = panes.find((one) => one.id === id);
    if (!pane) return [];
    return [
      // under a mod's pane, the tab the core has in front is not the one that is seen
      ...(pane.active && !this.modOver(pane) ? this.tabItems(pane.active) : []),
      ...(panes.length > 1 ? [this.zoom(pane), { id: "close-pane", label: "Close pane, keep its tabs", section: "Pane", on: () => void send({ type: "close_pane", pane: id }) }] : []),
    ];
  }

  tab(session, pane, tab, index, active, focused) {
    const mark = markOf(tab);
    const front = active && focused;
    /** @type {"primary" | "secondary" | "muted"} */
    const ink = front && !tab.preview ? "primary" : active ? "secondary" : "muted";
    const title = Text.new(titleOf(tab)).size("sm").ink(ink).weight(front ? "semibold" : "normal").min_w_0().truncate();
    const label = Row.new()
      .id(`tab-${tab.id}`)
      .label(describe(tab) + (active ? ", in front" : ""))
      .spacing("xs")
      .inset("sm", "xxs")
      .min_w_0()
      .on_click(({ click_count }, cx) => {
        this.modFront = null;
        cx.notify();
        void send(tab.preview && click_count > 1 ? { type: "keep_tab", tab_id: tab.id } : { type: "focus_tab", tab_id: tab.id });
      })
      .child(Icon.new(iconOf(tab)).size("sm").ink(front ? "accent" : ink))
      .child(tab.preview ? title.italic() : title)
      .when(tab.id === this.mainTab.value && isAgent(tab), (row) => row.child(Badge.new("Primary")))
      .when(tab.peer_muted === true, (row) => row.child(Badge.new("Muted")))
      .when(mark != null, (row) => row.child(Icon.new(mark.icon).size("sm").ink(mark.ink)))
      .when(Boolean(tab.opened_by_mod), (row) => row.child(Icon.new(iconOf({ kind: "mod" })).size("sm").ink("info")))
      .when(tab.dirty === true, (row) => row.child(Text.new("●").size("xs").ink("accent").flex_none()))
      .when(tab.pinned === true, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
    // a tab that is dropped on this one takes its place
    const place = (one) => one.id !== tab.id && { type: "move_tab", tab_id: one.id, pane: pane.id, index };
    return this.underlined(active, focused)
      .id(`strip-tab-${tab.id}`)
      .on_mouse_down("right", () => this.menus.show("tab", () => this.tabItems(tab.id)))
      .when(Boolean(pane.id) && canArrange(session), (box) => box.drag_paths(dragOf(tab)).on_drop(({ paths }) => this.dropped(paths, place)))
      // Let the title give up space before the close button or the next tab.
      .child(Tooltip.new(tipOf(tab)).id(`tab-tip-${tab.id}`).min_w_0().flex_shrink(1).overflow_hidden().child(label))
      // closing a tab does not focus it first
      .when(isLoose(tab, this.mainTab.value), (row) => row.child(IconButton.new(`close-${tab.id}`, "close", `Close ${titleOf(tab)}`).variant("ghost").size("sm").on_click(() => void this.close({ tab_id: tab.id }))));
  }

  /** The place of a tab in its strip, with a line under the one in front. */
  underlined(active, focused) {
    return div()
      .relative()
      .flex()
      .items_center()
      .flex_none()
      .h_full()
      .max_w(260)
      .rounded_t(this.tabRadius)
      .overflow_hidden()
      .when(active && focused, (box) => box.bg(Background.linear_gradient(0, this.colors.primary, this.colors.surface).opacity(0.16)))
      .when(active, (box) => box.child(div().absolute().bottom_0().left_0().right_0().h(UNDERLINE).child(focused ? Divider.new().accent() : div().size_full().bg(this.colors.border))));
  }

  /** A mod's pane among the tabs. It is there while its mod runs, so it has no close and no menu. */
  modTab(pane, one, active, focused) {
    /** @type {"primary" | "secondary" | "muted"} */
    const ink = active && focused ? "primary" : active ? "secondary" : "muted";
    return this.underlined(active, focused).child(
      Row.new()
        .label(`${one.title}, mod ${one.mod}${active ? ", in front" : ""}`)
        .spacing("xs")
        .inset("sm", "xxs")
        .min_w_0()
        .on_click((_, cx) => {
          this.modFront = { mod: one.mod, pane: one.pane, over: pane.active };
          cx.notify();
        })
        .child(Icon.new(iconOf({ kind: "mod" })).size("sm").ink(ink))
        .child(Text.new(one.title).size("sm").ink(ink).min_w_0().truncate()),
    );
  }

  // ---- a tab's menu ----

  /** The menu of a tab, by what is so when it is asked. @returns {import("./menu.js").Item[]} */
  tabItems(tab_id) {
    const pane = this.paneList().find((one) => one.tabs.some((tab) => tab.id === tab_id));
    if (!pane) return [];
    const tab = pane.tabs.find((tab) => tab.id === tab_id);
    const actions = tabActionsOf(this.session.value, this.tree.value, pane, tab, this.mainTab.value, this.ide.value, refusalOf(store.getState(), tab));
    return actions.map(({ commands, ui, ...item }) => ({ ...item, on: () => (ui ? setUi(ui) : void this.runAll(commands)) }));
  }

  async runAll(commands) {
    for (const command of commands) {
      if (command.type === "close_session") return this.close({ session: command.session });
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
      .when(Boolean(tab), (modal) => modal.footer_action(Button.new("drop-comments").label("Drop and close").variant("danger").on_click(() => void answer("drop"))))
      .on_close((committed) => {
        this.closing = null;
        if (!committed) void send({ type: "comments_ask_cancel" });
      });
  }
}

/** @returns {import("deckhand").Command} */
function closing({ tab_id, session }, comments) {
  const answer = comments ? { comments } : {};
  return tab_id ? { type: "close_tab", tab_id, ...answer } : { type: "close_session", session, ...answer };
}

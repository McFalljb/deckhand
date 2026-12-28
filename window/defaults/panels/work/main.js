// The work area: the session on screen, with its name and actions, a strip of tabs over each of its
// panes, and in the panes the terminals, editors and pages, which the window draws itself.

import { Background, View, div } from "gpui-kit";
import { Area, Badge, Button, Divider, DropArea, EmptyState, FormModal, HeaderBar, Icon, IconButton, Input, InputState, OverlayState, Row, Stack, Text, Tooltip } from "deckhand-ui";
import { ModSlot, Surface, run, setUi, store, toast, watch } from "deckhand";
import { pathsToType } from "../../lib/paths.js";
import { shallow } from "../../lib/store.js";
import { bar, waitsOf } from "../atlas/bar.js";
import { isOffline } from "../modals/parts.js";
import { went } from "../settings/model.js";
import { titleSpace, watchTitle } from "../sidebar/title.js";
import { Closing } from "./closing.js";
import { deck } from "./deck.js";
import { Handoff } from "./handoff.js";
import { Menus } from "./menu.js";
import {
  MOD_ICON, canArrange, deckOf, describe, dragOf, droppedOf, frontOf, iconOf, ideHostOf, inFiles, isAway, isEnded, isLoose, isUnread, markOf, modPanesOf, modesOf, nest, panesOf, placeOf, placesOf, restartOf, sameRows,
  sessionOf, splitOf, surfaceKindOf, tabActionsOf, tabsOf, tipOf, titleOf, treeOf, withModel,
} from "./model.js";
import { NewTab } from "./new_tab.js";
import { Notices } from "./notices.js";
import { rail, railNotices, railOf } from "./rail.js";
import { follow, may, send } from "./send.js";

/** @import { PaneId, SplitId, TabId } from "../../lib/protocol.gen.js" */
/** @import { DeckhandState, PanelCommand } from "../../lib/store.js" */
/** @import { Item } from "./menu.js" */
/** @import { Pane, Placed, Session, Tab } from "./model.js" */
/** What a commit did to a file (ide/history.js). @typedef {{ root: string, hash: string, short: string, subject: string, path: string, from?: string }} Commit */

const HEADER = 45; // HeaderBar includes its bottom border; the sidebar has a 44pt row plus a divider.
const STRIP = 36;
const UNDERLINE = 2; // as high as the accent's own (`Divider`)
const TITLE_MIN = 120;
const DIVIDER = 5;
/** Of files that are dropped on a pane together. */
const OPENED_MAX = 20;

/** What the IDE says to the work, in the window's own state: a commit's change to a file, and why it cannot show one here. @param {DeckhandState} s */
const saysOf = (s) => /** @type {{ ide_commit?: Commit, ide_note?: { title: string, text: string } }} */ (s.ui);

export default class Work extends View {
  init(_, cx) {
    this.cx = cx; // good across an `await`, which a handler's is not
    this.titleHere = watchTitle();
    this.unread = watch(isUnread);
    /** What may be sent from here, and whether anything can be: each button asks for its own command (`may`). */
    this.can = watch((s) => s.views.actions?.can);
    this.offline = watch(isOffline);
    this.session = watch(sessionOf, shallow);
    this.place = watch(placeOf, shallow);
    this.tabs = watch(tabsOf, sameRows);
    this.tree = watch(treeOf);
    this.files = watch(inFiles); // the panes for files are on screen, and not the session's own
    this.modPanes = watch(modPanesOf, sameRows);
    this.leftTab = watch((s) => s.views.desk?.left_tab);
    this.back = watch((s) => s.views.desk?.back_to);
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
    this.sessions = watch(deckOf, sameRows); // while none of them is on screen
    this.atlasWidth = Infinity;
    this.atlas = watch((s) => (s.views.desk?.atlas_open ? { name: s.views.atlas?.name, waits: waitsOf(s) } : null), shallow); // while it is on screen
    this.commit = watch((s) => saysOf(s).ide_commit ?? null);
    this.note = watch((s) => saysOf(s).ide_note ?? null);

    this.renaming = OverlayState.new("modal");
    this.name = InputState.new("Name");
    this.name.on("change", (_, cx) => {
      this.renaming.set_dirty(this.name.value() !== (this.named?.title ?? ""));
      cx.notify();
    });
    /** The session being renamed, whatever comes on screen meanwhile. @type {Session | null} */
    this.named = null;
    /** Which opening of the form this is: an answer to what an earlier one sent is not for it. */
    this.renameGen = 0;
    this.savingName = false;

    this.notices = new Notices(cx);
    this.handoff = new Handoff();
    this.closing = new Closing(cx);
    this.menus = new Menus(cx);
    this.adding = new NewTab();
    /**
     * The mod's pane in front. The core knows of no such tab: it is over the tab
     * the core has in front, and gone once that is no longer in front of a pane on screen: the tab
     * comes back without it.
     * @type {{ mod: string, pane: string, over: TabId | "" } | null}
     */
    this.modFront = null;
    follow((s) => panesOf(treeOf(s), tabsOf(s), sessionOf(s)?.front).map((pane) => pane.active), (actives) => {
      if (!actives.includes(this.modFront?.over)) this.modFront = null;
    }, shallow);

    /** The divider being dragged: the core hears of it when it is let go. @type {{ split: SplitId, share: number } | null} */
    this.drag = null;
  }

  render(cx) {
    this.colors = cx.theme().colors;
    const session = this.session.value;
    // on the window's own ground: the panes have theirs
    const work = Stack.new().spacing("none").flex_1().min_w_0().h_full();
    const notices = this.notices.render(session, session && this.focusedTab());
    if (session && !session.home) work.child(this.header(session));
    if (!session && this.titleHere.value) work.child(HeaderBar.new().h(HEADER).child(titleSpace(this.titleHere.value)));
    if (notices) work.child(notices).child(Divider.new());
    const [note, commit] = [this.note.value, this.commit.value];
    if (commit) work.child(this.commitDiff(commit));
    else if (note) work.child(EmptyState.new(note.title).icon("replace").description(note.text).action(Button.new("note-explorer").label("Show the explorer").on_click(() => setUi({ ide_tab: "tree" }))));
    // empty isn't unknown: what there is before the core said anything of it
    else if (this.unread.value) work.child(EmptyState.new("Not read yet").description(this.offline.value ? "Deckhand is not connected." : "Your sessions are shown here as soon as Deckhand has them."));
    else if (session) work.child(this.panes(session));
    else work.child(deck(this.sessions.value, (what) => void this.closing.close(what)));
    work.child(this.renameForm()).child(this.handoff.render()).child(this.closing.render()).child(this.adding.appDialog()).child(this.adding.fileDialog()).child(this.menus.render());
    const shut = session && this.rail.value;
    const row = div()
      .flex_1()
      .min_h_0()
      .w_full()
      .flex()
      .flex_row()
      .child(work)
      .children(shut ? [div().flex_none().w(1).h_full().bg(this.colors.border), rail(shut, this.colors, () => this.menus.show("notices", () => railNotices(store.getState())))] : []);
    return Area.new(session?.home ? "atlas" : this.place.value.dock ? "dock" : "none")
      .size_full()
      .when(session?.home === true, (it) => it.child(this.atlasBar(session)))
      .child(row);
  }

  // ---- Atlas ----

  /** Over all of the work, the rail too, as over Atlas's pages. */
  atlasBar(/** @type {Session} */ session) {
    const { name, waits } = this.atlas.value ?? { name: "", waits: 0 };
    const chat = session.main;
    const pane = this.focusedPane();
    return bar(
      this,
      {
        name,
        waits,
        on: pane?.active === chat && !this.modOver(pane) ? "chat" : "",
        go: (id) => (id === "chat" ? this.bringForward(chat) : setUi({ atlas_open: true, atlas_tab: id })),
        back: () => void send({ type: "atlas.show", open: false }),
      },
      IconButton.new("atlas-new-tab", "plus", "New tab").variant("ghost").on_click(() => this.menus.show("newTab", () => this.newTabs(session, pane, true))),
      IconButton.new("session-menu", "ellipsis", "Session actions").variant("ghost").on_click(() => this.menus.show("session", () => this.sessionActions(this.session.value))),
      IconButton.new("inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")),
    );
  }

  /** @param {TabId} tab */
  bringForward(tab) {
    this.modFront = null;
    this.cx.notify();
    void send({ type: "tab.focus", tab });
  }

  // ---- the session ----

  /** Where the session is, the modes of its project, and what is done with all of it. @param {Session} session */
  header(session) {
    const { project, branch, worktree, at, dock } = this.place.value;
    const back = this.back.value;
    const title = session.title || (session.files ? "Files" : "Untitled session");
    const where = `${dock ? "Dry Dock · " : ""}${branch ? `${worktree ? "Worktree" : "Branch"} ${branch}` : project}`;
    return HeaderBar.new()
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
          .when(back !== undefined, (row) => row.child(IconButton.new("back", "arrow-left", "Back to the session you came from").variant("ghost").disabled(!may("session.focus")).on_click(() => void send({ type: "session.focus", session: back }))))
          .child(Icon.new(session.icon).flex_none())
          .when(dock, (row) => row.child(Icon.new("dry-dock").ink("accent").flex_none()))
          .when(project !== "", (row) =>
            row.child(Button.new("project").label(project).tooltip(where).variant("ghost").size("sm").on_click(() => this.menus.show("project", () => this.places()))).child(Text.new("/").ink("muted").flex_none().mr(4)),
          )
          .child(Tooltip.new(title).min_w_0().child(Text.new(title).weight("semibold").min_w_0()))
          .when(session.renames, (row) => row.child(IconButton.new("rename", "pencil", "Rename session").variant("ghost").size("sm").disabled(!may("conversation.rename")).on_click(() => this.startRename(session))))
          .when(at !== "", (row) => row.child(Text.new(at).size("sm").ink("muted").flex_none())),
      )
      .child(this.actions(session).ml_auto());
  }

  /** Whether the IDE is there: its column, or the panes for files. */
  inIde() {
    return this.files.value || this.leftTab.value === "files";
  }

  /**
   * Switches between the session's own panes and the IDE. The core shows those that the tab in front is in, so one of the others
   * comes to the front.
   * @param {Session} session
   */
  async toggleIde(session) {
    const leaves = this.inIde();
    setUi(leaves ? { ide_open: false } : { ide_open: true, ide_tab: "tree" });
    if (leaves && session.files) {
      const back = this.back.value;
      return void (await send(back ? { type: "session.focus", session: back } : { type: "session.show_none" }));
    }
    const front = this.files.value === leaves ? frontOf(store.getState(), leaves ? "main" : "files") : undefined;
    if (went(await send({ type: "view.left_tab", tab: leaves ? "sessions" : "files", keep_layout: true })) && front) await send({ type: "tab.focus", tab: front });
  }

  /** What the project's name opens: the other sessions of it, and the other projects. @returns {Item[]} */
  places() {
    return [
      ...placesOf(store.getState()).map(({ id, label, section, detail }) => ({ id: `session-${id}`, label, section, detail, disabled: !may("session.focus"), on: () => void send({ type: "session.focus", session: id }) })),
      { id: "new", label: "New session…", section: "Open", on: () => setUi({ new_menu_open: true }) },
      { id: "open", label: "Open project…", section: "Open", on: () => run("add_project") },
    ];
  }

  startRename(/** @type {Session} */ session) {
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
      .submit_disabled(name === "" || !may("conversation.rename"))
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
    const ended = await send({ type: "conversation.rename", conversation: this.named.conversation, title: name }, wanted);
    if (!wanted()) return;
    this.savingName = false;
    if (went(ended)) this.renaming.commit();
    this.cx.notify();
  }

  /** @param {Session} session */
  actions(session) {
    const [jobs, tools] = this.modes.value;
    const mode = (id, icon, label, on) => IconButton.new(id, icon, label).variant("ghost").disabled(!may("view.left_tab")).on_click(on);
    return Row.new()
      .spacing("xxs")
      .flex_none()
      .justify("end")
      .child(
        Row.new()
          .spacing("xxs")
          .when(!session.remote, (row) => row.child(mode("mode-ide", "square-code", this.inIde() ? "Return to session" : "Open IDE", () => void this.toggleIde(session)).selected(this.inIde())))
          .child(mode("mode-jobs", "calendar", jobs, () => run("show_jobs")))
          .child(mode("mode-tools", "wrench", tools, () => run("show_tools")))
          .child(mode("mode-settings", "settings", "Project settings", () => run("show_project_settings")))
          .child(Divider.new().vertical()),
      )
      .child(IconButton.new("inspect-ui", "inspector", "Inspect UI").variant("ghost").on_click(() => run("inspect_ui")))
      .when(!session.files, (row) =>
        row.child(
          IconButton.new("pin", session.pinned ? "star-fill" : "star", session.pinned ? "Unpin session" : "Pin session")
            .variant("ghost")
            .selected(session.pinned)
            .disabled(!may("session.pin"))
            .on_click(() => void send({ type: "session.pin", what: { kind: "session", session: session.id }, pinned: !session.pinned })),
        ),
      )
      .child(IconButton.new("session-menu", "ellipsis", "Session actions").variant("ghost").on_click(() => this.menus.show("session", () => this.sessionActions(this.session.value))));
  }

  /** The `⋯` of the header: what is done with the pane that has the focus, and with the session. @param {Session | null} session @returns {Item[]} */
  sessionActions(session) {
    if (!session) return []; // it closed while its menu was open
    const pane = this.focusedPane();
    const tab = this.focusedTab();
    // the agent in front, or the session's own
    const agent = tab?.agent ? tab : this.tabs.value.find((one) => one.id === session.main && one.agent);
    /** @param {string} section @param {string} id @param {string} label @param {PanelCommand | null} command null when it cannot be now @returns {Item} */
    const item = (section, id, label, command) => ({ id, label, section, disabled: !command || !may(command.type), on: () => void send(command) });
    const split = (/** @type {"right" | "down"} */ direction) => splitOf(pane, this.files.value, direction, this.files.value ? tab : undefined);
    const items = canArrange(session) ? [item("Pane", "split-right", "Split right", split("right")), item("Pane", "split-down", "Split down", split("down")), this.zoom(pane)] : [];
    if (tab?.shows.kind === "browser" && tab.shows.loading) items.push(item("Tab", "stop", "Stop loading", { type: "browser.stop", tab: tab.id }));
    if (tab?.shows.kind === "app") {
      items.push(item("Tab", "restart-app", "Restart the app", { type: "app.restart", tab: tab.id }));
      items.push(item("Tab", "inspect-app", tab.shows.inspected ? "Hide the app's boxes" : "Show the app's boxes", { type: "app.inspect", tab: tab.id, on: !tab.shows.inspected }));
    }
    if (!session.files && !session.home) items.push({ id: "handoff", label: "Hand off…", section: "Session", on: () => setUi({ handoff_open: true }) });
    const restart = agent && restartOf(agent);
    if (restart) items.push(item("Session", "restart", restart.label, restart.command));
    if (agent?.picks_model) items.push(item("Session", "restart-model", "Restart with model…", withModel(agent)));
    if (!session.home) items.push({ id: "close-session", label: "Close session", section: "Session", disabled: !may("session.close"), on: () => void this.closing.close({ session: session.id }) });
    return items;
  }

  /** One pane fills the work, or all of them are there again. @param {Pane | undefined} pane @returns {Item} */
  zoom(pane) {
    const zoomed = Boolean(this.tree.value?.zoomed);
    const able = may("pane.zoom") && Boolean(pane?.id) && (zoomed || this.paneList().length > 1);
    return { id: "zoom", label: zoomed ? "Unzoom" : "Zoom", section: "Pane", disabled: !able, on: () => void send({ type: "pane.zoom", pane: /** @type {PaneId} */ (pane.id), zoom: !zoomed }) };
  }

  // ---- its panes ----

  paneList() {
    return panesOf(this.tree.value, this.tabs.value, this.session.value?.front);
  }

  focusedPane() {
    const panes = this.paneList();
    return panes.find((pane) => pane.id === this.tree.value?.focused) ?? panes[0];
  }

  focusedTab() {
    const pane = this.focusedPane();
    return pane?.tabs.find((tab) => tab.id === pane.active);
  }

  /** Sends what `request` makes of the tab that was dropped; nothing for a file, or a tab that is gone. @param {string[]} paths @param {(tab: Tab) => PanelCommand | false} request */
  dropped(paths, request) {
    const tab = this.tabs.value.find((one) => one.id === droppedOf(paths));
    const command = tab && request(tab);
    if (command) void send(command);
  }

  /** Whether the tab is in this pane now. @param {Pane} pane @param {Tab} tab */
  isIn(pane, tab) {
    return this.paneList().some((one) => one.id === pane.id && one.tabs.some(({ id }) => id === tab.id));
  }

  /**
   * Files that were dropped on a pane, of the Explorer or of the Finder, by what it shows: a terminal gets their quoted paths, an agent has them typed in its prompt and
   * never sent, and any other has them opened in it. The Finder's are typed whole: an agent takes an image by
   * its path.
   * @param {Session} session @param {Pane | null} pane @param {string[]} paths @param {boolean} finder
   */
  async droppedFiles(session, pane, paths, finder) {
    const tab = pane?.tabs.find((one) => one.id === pane.active);
    if (tab && surfaceKindOf(tab) === "terminal") {
      if (isEnded(tab)) return toast("Its program is not running", "warning");
      const agent = Boolean(tab.agent);
      const text = pathsToType(paths, { agent, cwd: finder ? "" : session.folder });
      if (!text) return toast("A name has a character that cannot be typed", "warning");
      return void (await send({ type: "terminal.send_text", tab: tab.id, text, ...(agent && { generated: true }) }));
    }
    if (pane?.id && this.paneList().length > 1 && !went(await send({ type: "pane.focus", pane: pane.id }))) return;
    for (const path of paths.slice(0, OPENED_MAX)) await send({ type: "file.open", session: session.id, path });
  }

  /** Another machine has none of this Mac's files: they are for nothing there, and the window does not open them either. @param {Session} session @param {Pane | null} pane @param {boolean} split */
  takesFiles(session, pane, split, content) {
    if (session.remote) return div().size_full().on_drop(() => {}).child(content);
    return DropArea.new(`drop-${pane?.id ?? "none"}`)
      .on_drop((paths, finder) => {
        if (!droppedOf(paths)) void this.droppedFiles(session, pane, paths, finder);
        else if (split) this.dropped(paths, (one) => !this.isIn(pane, one) && { type: "tab.move", tab: one.id, pane: /** @type {PaneId} */ (pane.id) });
      })
      .child(content);
  }

  /** @param {Session} session */
  panes(session) {
    const tree = this.tree.value;
    const panes = this.paneList();
    const zoomed = tree?.zoomed ? panes.find((pane) => pane.id === tree.zoomed) : null;
    const shown = (/** @type {Pane} */ pane) => this.pane(session, pane, panes.length > 1);
    let content;
    if (panes.every((pane) => pane.tabs.length === 0) && panes.length < 2) content = this.takesFiles(session, panes[0] ?? null, false, this.emptySet(session));
    else if (zoomed || panes.length === 1) content = shown(zoomed ?? this.focusedPane());
    else content = this.split(nest(tree), (id) => shown(panes.find((pane) => pane.id === id)));
    return div().flex_1().min_h_0().w_full().child(content);
  }

  /** A node of the core's tree: a pane, or two nodes with a divider to drag between them. @param {Placed} node @param {(pane: PaneId) => import("gpui-kit").Element} shown */
  split(node, shown) {
    if (!node.split) return shown(node.pane);
    const right = node.side_by_side;
    const dragged = this.drag?.split === node.split;
    const share = dragged ? this.drag.share : node.per_mille / 1000;
    const side = (child, part) => div().flex_grow(part).flex_shrink(1).flex_basis(0).min_w_0().min_h_0().overflow_hidden().child(this.split(child, shown));
    const divider = div()
      .id(`divider-${node.split}`)
      .flex_none()
      .flex()
      .justify_center()
      .on_mouse_down("left", ({ click_count }, cx) => {
        if (!may("pane.resize")) return;
        const twice = click_count > 1; // the two sides are made equal
        this.drag = twice ? null : { split: node.split, share };
        if (twice) void send({ type: "pane.resize", split: node.split, per_mille: 500 });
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
      .child(side(node.sides[0], share))
      .child(right ? divider.w(DIVIDER).h_full().cursor_col_resize() : divider.h(DIVIDER).w_full().flex_col().cursor_row_resize())
      .child(side(node.sides[1], 1 - share));
  }

  letGo(cx) {
    const { drag } = this;
    if (!drag) return;
    cx.spawn(async (cx) => {
      await send({ type: "pane.resize", split: drag.split, per_mille: Math.round(drag.share * 1000) });
      // the core's own share is in the store by now
      if (this.drag === drag) this.drag = null;
      cx.notify();
    });
  }

  /** @param {Session} session */
  emptySet(session) {
    if (!this.files.value) return EmptyState.new("No tab is open").action(Button.new("empty-shell").label("New shell").icon("terminal").disabled(!may("shell.open")).on_click(() => void send({ type: "shell.open", session: session.id })));
    return EmptyState.new("No file is open").icon("file").action(Button.new("empty-explorer").label("Show the explorer").on_click(() => setUi({ ide_open: true, ide_tab: "tree" })));
  }

  /** @param {Session} session @param {Pane} pane @param {boolean} split */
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
      .when(!focused && may("pane.focus"), (box) => box.on_mouse_down("left", () => void send({ type: "pane.focus", pane: /** @type {PaneId} */ (pane.id) })))
      .children(this.strip(session, pane, focused, front))
      .child(
        div()
          .id(`body-${pane.id}`)
          .flex_1()
          .min_h_0()
          .w_full()
          .overflow_hidden()
          .child(front ? content : this.takesFiles(session, pane, split, content)),
      );
  }

  /**
   * The mods' panes are in one strip only, as each is one view: that of the first pane, or of the one
   * that is zoomed.
   */
  hasMods(/** @type {Pane} */ pane) {
    const panes = this.paneList();
    return pane.id === (panes.find((one) => one.id === this.tree.value?.zoomed) ?? panes[0]).id;
  }

  /** The mod's pane that is in front in `pane`. @param {Pane} pane */
  modOver(pane) {
    const front = this.modFront;
    if (front?.over !== pane.active || !this.hasMods(pane)) return undefined;
    return this.modPanes.value.find((one) => one.mod === front.mod && one.pane === front.pane);
  }

  /** What a commit did to a file, over the tabs until it is closed. @param {Commit} commit */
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

  /** What a tab shows. Its id is the tab's own, so the window keeps the same one wherever the tab goes. @param {Session} session @param {Tab} tab */
  surface(session, tab) {
    const kind = surfaceKindOf(tab);
    if (kind === "terminal" && isAway(session)) {
      return EmptyState.new("Output unavailable").icon("network").description(`It shows again once ${session.machine || "its machine"} is connected.`);
    }
    if (kind) return Surface.new(`tab-${tab.id}`, { kind, tab: tab.id, session: session.id });
    return EmptyState.new(titleOf(tab)).description("This tab has a page of its own.");
  }

  // ---- a pane's strip ----

  /** @param {Session} session @param {Pane | undefined} pane @param {boolean} focused */
  newTabs(session, pane, focused) {
    return this.adding.items({ session, pane, focused, files: this.files.value, chat: this.place.value.chat });
  }

  /**
   * The tabs of a pane; `front`: the mod's pane that is over them. Atlas's chat is in Atlas's bar, so of its
   * one pane only the others are here, and without any there is no strip.
   * @param {Session} session @param {Pane} pane @param {boolean} focused @param {ReturnType<typeof modPanesOf>[number] | undefined} front
   */
  strip(session, pane, focused, front) {
    const inBar = (tab) => session.home && this.paneList().length === 1 && tab.id === session.main;
    const tabs = pane.tabs.filter((tab) => !inBar(tab));
    const mods = this.hasMods(pane) ? this.modPanes.value : [];
    if (session.home && tabs.length + mods.length === 0) return [];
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
          .h_full()
          .min_w_0()
          .overflow_x_scroll()
          .when(this.moves(session, pane), (box) => box.on_drop(({ paths }) => this.dropped(paths, (tab) => ({ type: "tab.move", tab: tab.id, pane: /** @type {PaneId} */ (pane.id) }))))
          .children([
            ...tabs.map((tab) => this.tab(session, pane, tab, pane.tabs.indexOf(tab), !front && tab.id === pane.active, focused)),
            ...mods.map((one) => this.modTab(pane, one, one === front, focused)),
          ]),
      )
      .when(!session.home, (row) => row.child(small("new-tab", "plus", "New tab").on_click(() => {
        void this.adding.count(session, () => this.menus.palette.is_open() && this.menus.offer());
        this.menus.show("newTab", () => this.newTabs(session, pane, focused));
      })))
      .child(small("tab-menu", "ellipsis", "Tab actions").on_click(() => this.menus.show("pane", () => this.paneActions(pane.id))));
    return [strip, Divider.new()];
  }

  /** Whether tabs are moved in and out of a pane from here. @param {Session} session @param {Pane} pane */
  moves(session, pane) {
    return pane.id !== "" && canArrange(session) && may("tab.move");
  }

  /** The `⋯` of a strip, by what is so when it is asked: what its tab in front has, and the pane. @param {Pane["id"]} id @returns {Item[]} */
  paneActions(id) {
    const panes = this.paneList();
    const pane = panes.find((one) => one.id === id);
    if (!pane) return [];
    return [
      // under a mod's pane, the tab the core has in front is not the one that is seen
      ...(pane.active && !this.modOver(pane) ? this.tabItems(pane.active) : []),
      ...(panes.length > 1 ? [this.zoom(pane), { id: "close-pane", label: "Close pane, keep its tabs", section: "Pane", disabled: !may("pane.close"), on: () => void send({ type: "pane.close", pane: /** @type {PaneId} */ (id) }) }] : []),
    ];
  }

  /** @param {Session} session @param {Pane} pane @param {Tab} tab @param {number} index @param {boolean} active @param {boolean} focused */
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
      .disabled(!may("tab.focus"))
      .on_click(({ click_count }, cx) => {
        this.modFront = null;
        cx.notify();
        void send({ type: tab.preview && click_count > 1 ? "tab.keep" : "tab.focus", tab: tab.id });
      })
      .child(Icon.new(iconOf(tab)).size("sm").ink(front ? "accent" : ink))
      .child(tab.preview ? title.italic() : title)
      .when(tab.id === session.main && Boolean(tab.agent), (row) => row.child(Badge.new("Primary")))
      .when(tab.muted, (row) => row.child(Badge.new("Muted")))
      .when(mark != null, (row) => row.child(Icon.new(mark.icon).size("sm").ink(mark.ink)))
      .when(tab.plugin !== "", (row) => row.child(Icon.new(MOD_ICON).size("sm").ink("info")))
      .when(tab.dirty, (row) => row.child(Text.new("●").size("xs").ink("accent").flex_none()))
      .when(tab.pinned, (row) => row.child(Icon.new("star-fill").size("sm").ink("muted")));
    // a tab that is dropped on this one takes its place
    const place = (/** @type {Tab} */ one) => one.id !== tab.id && /** @type {const} */ ({ type: "tab.move", tab: one.id, pane: /** @type {PaneId} */ (pane.id), index });
    return this.underlined(active, focused)
      .id(`strip-tab-${tab.id}`)
      .on_mouse_down("right", () => this.menus.show("tab", () => this.tabItems(tab.id)))
      .when(this.moves(session, pane), (box) => box.drag_paths(dragOf(tab)).on_drop(({ paths }) => this.dropped(paths, place)))
      // Let the title give up space before the close button or the next tab.
      .child(Tooltip.new(tipOf(tab)).id(`tab-tip-${tab.id}`).min_w_0().flex_shrink(1).overflow_hidden().child(label))
      // closing a tab does not focus it first
      .when(isLoose(tab, session.main), (row) => row.child(IconButton.new(`close-${tab.id}`, "close", `Close ${titleOf(tab)}`).variant("ghost").size("sm").disabled(!may("tab.close")).on_click(() => void this.closing.close({ tab: tab.id }))));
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
        .child(Icon.new(MOD_ICON).size("sm").ink(ink))
        .child(Text.new(one.title).size("sm").ink(ink).min_w_0().truncate()),
    );
  }

  // ---- a tab's menu ----

  /** The menu of a tab, by what is so when it is asked. @param {TabId} id @returns {Item[]} */
  tabItems(id) {
    const session = this.session.value;
    const pane = this.paneList().find((one) => one.tabs.some((tab) => tab.id === id));
    if (!pane) return [];
    const tab = pane.tabs.find((tab) => tab.id === id);
    return tabActionsOf(session, this.tree.value, pane, tab, this.files.value).map(({ commands, ui, disabled, ...item }) => ({
      ...item, disabled: disabled || !commands.every(({ type }) => may(type)), on: () => (ui ? setUi(ui) : void this.runAll(commands)),
    }));
  }

  /** One after the other: about each the user may be asked. What would be lost with one is asked last, as there is one form for that. @param {PanelCommand[]} commands */
  async runAll(commands) {
    for (const command of commands) {
      const { session } = /** @type {PanelCommand<"session.close">} */ (command), { tab } = /** @type {PanelCommand<"tab.close">} */ (command);
      if (command.type === "session.close") await this.closing.close({ session });
      else if (command.type !== "tab.close") await send(command);
      else if (store.getState().views.tabs?.[tab]) await this.closing.close({ tab }); // (it may have closed meanwhile)
      if (this.closing.asks) return;
    }
  }
}

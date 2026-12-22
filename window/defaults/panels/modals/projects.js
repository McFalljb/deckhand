// The projects: all of them in a list, and of the chosen one its folder, its checkouts and its sessions, with
// what can be done there. What is chosen here is only selected: the session on screen stays until one is opened.

import { Badge, Button, Icon, IconButton, InputState, OverlayState, SegmentedControl, Stack, StatusPill } from "deckhand-ui";
import { store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { HARNESSES, isTab, launch } from "../overlays/model.js";
import { browse, inner, lookAt, send, startIn } from "../sidebar/act.js";
import { Prompt } from "../sidebar/dialogs.js";
import { hideRow, newProject, pin, placement, renameProject } from "../sidebar/menus.js";
import { ago, branchOf, gitNotes, harness, placesOf, projectRows, savedId, savedSessions } from "../sidebar/model.js";
import { body, buttons, detail, empty, frame, group, header, inside, more, railNote, railRow, railTitle, row, split, toolbar } from "./chrome.js";
import { focusOn, note, sessionRow, words } from "./parts.js";

/** The scopes of the list: a name, and what is in it. @type {[string, (project: any) => boolean][]} */
export const SCOPES = [["All", () => true], ["Pinned", (project) => !!project.pinned], ["Remote", (project) => project.machine > 0]];
/** How many projects are drawn at first and with each "Show more"; and how many are asked for their branch when this opens. */
const PAGE = 40;
const ASKED = 20;
/** How many saved sessions of a project are offered. */
const FEW = 8;

/** @param {import("../../lib/store.js").DeckhandState} s */
const read = ({ workspaces, sessions, files, settings }) => ({
  items: workspaces.items, docks: workspaces.docks, selected: workspaces.selected, sort: workspaces.sort, forget: workspaces.can_forget_missing, folders: workspaces.recent_folders, allowed: workspaces.allowed,
  machines: workspaces.machines, enabled: workspaces.machines_enabled, open: sessions.open, history: sessions.history, current: sessions.current, worktrees: files?.worktrees, harnesses: settings.harnesses,
});

export class Projects {
  constructor(host, cx) {
    this.host = host;
    this.cx = cx; // good across an `await`, which a handler's is not
    this.modal = OverlayState.new("modal");
    this.prompt = new Prompt();
    this.scope = 0;
    this.limit = PAGE;
    this.chosen = 0; // the project whose detail is shown; 0: the core's selected one
    this.git = new Map(); // the checkouts of those that were asked for, by project
    this.turn = 0; // which opening this is: what an earlier one asked for is not wanted any more
    this.stale = false; // worktrees are asked for from render() so cx.notify() targets Modals
    this.search = InputState.new("Search projects");
    this.search.on("change", (_, cx) => {
      this.limit = PAGE;
      cx.notify();
    });
    this.state = watch(host.whileOpen("projects", read), shallow);
  }

  opened() {
    this.search.focus();
    this.turn++;
    this.stale = true;
  }

  /** Starts the worktree scan from render() so `cx.timer.after(0)` owns the Modals view. */
  arrive() {
    if (!this.stale) return;
    this.stale = false;
    const { turn } = this;
    this.cx.timer.after(0, (cx) => {
      if (turn !== this.turn || !this.modal.is_open()) return;
      cx.spawn(async (cx) => {
        // one after the other, for each runs git
        for (const { project } of this.rows(read(store.getState())).slice(0, ASKED)) if (turn === this.turn) await this.look(cx, project);
      });
    });
  }

  closed() {
    this.turn++;
    this.stale = false;
    this.prompt.modal.dismiss();
    this.chosen = 0;
    this.search.set_value("");
  }

  /** Asks for a project's checkouts. */
  look(cx, project) {
    const { turn } = this;
    return lookAt(cx, project, (worktrees) => {
      if (turn !== this.turn) return false;
      this.git.set(project.id, worktrees);
      cx.notify();
    });
  }

  /** The list. */
  rows(/** @type {any} */ { items, docks, open = [], history = [], sort }) {
    return projectRows({ places: placesOf(items, docks), open, history, query: this.search.value().trim(), machine: "all", hidden: false, sort }).filter(({ project }) => SCOPES[this.scope][1](project));
  }

  /** As they are now for the project on screen, else as they were last asked for. */
  checkouts(project) {
    const live = this.state.value.worktrees ?? [];
    return live.some((one) => one.path === project.cwd) ? live : (this.git.get(project.id) ?? []);
  }

  machineOf = (project) => (this.state.value.machines ?? []).find((one) => one.no === project.machine);
  reachable = (project) => !project.missing && (!project.machine || (this.state.value.enabled && this.machineOf(project)?.status === "online"));
  may = (type) => this.state.value.allowed?.[type] !== false;

  /** The core lists the saved sessions of the project that is selected. */
  choose(cx, project) {
    this.chosen = project.id;
    void send({ type: "select_project", project_id: project.id });
    cx.spawn((cx) => this.look(cx, project));
    cx.notify();
  }

  go(request) {
    this.host.leave("projects", () => void send(request));
  }

  // ---- drawing ----

  row(entry, chosen) {
    const { project, dock, name, sessions, needs } = entry;
    const own = this.checkouts(project).find((one) => one.path === project.cwd);
    return railRow(
      {
        icon: dock ? "dry-dock" : "folder",
        name,
        about: words(this.machineOf(project)?.name, ...(own ? [branchOf(own), ...gitNotes(own)] : [project.cwd ?? project.label])),
        alert: own?.dirty > 0,
        selected: chosen,
        go: (cx) => this.choose(cx, project),
      },
      !!project.missing && StatusPill.new("danger", "Missing"),
      needs > 0 ? Badge.new(`${needs} waiting`).tone("warning") : sessions.length > 0 && Badge.new(String(sessions.length)),
      IconButton.new(`projects-pin-${project.id}`, project.pinned ? "star-fill" : "star", `${project.pinned ? "Unpin" : "Pin"} ${name}`).size("sm").on_click(inner(() => pin({ project_id: project.id }, !project.pinned))),
    );
  }

  /** What starts here with one click: the command for each agent that can. @returns {[string, string, string, any][]} */
  starts(project) {
    if (project.machine) {
      const here = this.machineOf(project)?.harnesses ?? {};
      return HARNESSES.filter(([id]) => (id === "pi" || id === "claude") && here[id] !== false).map(([id, label, icon]) => [id, label, icon, { type: id === "pi" ? "new_chat" : "new_claude_session", ...placement(project) }]);
    }
    const state = store.getState();
    const there = new Set((this.state.value.harnesses ?? []).filter((one) => one.installed).map((one) => one.id));
    return HARNESSES.filter(([id]) => !isTab(id) && there.has(id)).map(([id, label, icon]) => [id, label, icon, launch(state, project.id, id, "")]);
  }

  close = () => this.host.end("projects");

  detail({ project, dock, name, sessions }) {
    const { history = [], current, items, docks } = this.state.value;
    const checkouts = this.checkouts(project);
    const own = checkouts.find((one) => one.path === project.cwd);
    const others = checkouts.filter((one) => one !== own && !one.bare);
    const saved = savedSessions(history.filter((s) => s.project_id === project.id), { places: placesOf(items, docks), query: "", pinned: false, hidden: false });
    const [machine, reachable] = [this.machineOf(project), this.reachable(project)];
    const starts = this.starts(project);
    const tool = (id, icon, label, act) => Button.new(`projects-${id}`).label(label).icon(icon).size("sm").on_click((_, cx) => act(cx));
    return detail(
      header(
        { id: "projects", icon: dock ? "dry-dock" : "folder", title: name, about: project.cwd ?? project.label ?? "", close: this.close },
        !!machine && StatusPill.new(reachable ? "success" : "neutral", machine.name),
        Button.new("projects-new").label(project.machine ? "New pi session" : "New session…").icon("plus").variant("primary").disabled(!this.startable(project)).on_click(() => this.start(project)),
      ),
      toolbar(
        !project.machine && !!project.cwd && tool("ide", "folder-open", "Open in IDE", () => this.host.leave("projects", () => browse(project.cwd))),
        tool("rename", "pencil", "Rename…", (cx) => this.prompt.open(cx, renameProject(project))),
        tool("remove", "eye-off", "Remove", () => hideRow({ project_id: project.id }, true)).tooltip("Takes it out of the list. Its files stay"),
        Stack.new().flex_1(),
        !!own && note(words(branchOf(own), ...gitNotes(own))),
      ),
      body("projects-detail", [
        starts.length > 0 &&
          group("Start an agent here", 0, inside(buttons(starts.map(([id, label, icon, request]) => Button.new(`projects-start-${id}`).label(label).icon(icon).size("sm").disabled(!reachable || !request || !this.may(request.type)).on_click(() => this.go(request)))))),
        sessions.length > 0 && group("Open sessions", sessions.length, sessions.map((s) => sessionRow(s, { about: words(harness(s)[1], ago(s.shown_at)), verb: "Focus", online: reachable, selected: s.id === current, go: () => this.go(focusOn(s.id)) }))),
        others.length > 0 && group("Worktrees", others.length, others.map((one) => this.checkoutRow(project, one))),
        saved.length > 0 &&
          group(
            "Saved sessions",
            saved.length,
            saved.slice(0, FEW).map((s) => sessionRow(s, { about: words(harness(s)[1], ago(s.updated_ts)), verb: "Resume", saved: true, go: () => this.go({ type: "open_session", project_id: s.project_id, pi_session_id: savedId(s) }) })),
          ),
      ]),
    );
  }

  /** Another checkout of the project's repository: a click browses it, and its `+` starts pi there. */
  checkoutRow(project, checkout) {
    const [{ path, missing }, branch] = [checkout, branchOf(checkout)];
    return row(
      { icon: Icon.new("worktree").ink("muted"), name: branch, mono: true, about: path, label: `Browse ${branch}`, disabled: !!missing, go: () => this.host.leave("projects", () => browse(path, project.cwd)) },
      note(words(missing && "missing", checkout.merged && "merged", ...gitNotes(checkout))).ink(checkout.dirty > 0 ? "warning" : "muted"),
      !missing && IconButton.new(`projects-work-${path}`, "plus", `New pi session in ${branch}`).size("sm").on_click(inner(() => this.go({ type: "worktree_session", project_id: project.id, path }))),
    );
  }

  /** On another machine only pi starts from here: what to start is not asked there. */
  remote = (project) => this.starts(project).find(([id]) => id === "pi")?.[3];
  startable = (project) => this.reachable(project) && (!project.machine || !!this.remote(project));

  start(project) {
    if (project.machine) this.go(this.remote(project));
    else this.host.leave("projects", () => void startIn(project));
  }

  draw() {
    this.arrive();
    const { items, selected, folders, forget } = this.state.value;
    const rows = this.rows(this.state.value);
    const shown = rows.find(({ project }) => project.id === (this.chosen || selected)) ?? rows[0];
    const some = items?.length > 0;
    const list = split("projects-shell", this.search).filter(
      SegmentedControl.new("projects-scope", SCOPES.map(([label]) => label))
        .index(this.scope)
        .on_select((index, cx) => {
          Object.assign(this, { scope: index, limit: PAGE });
          cx.notify();
        }),
    );
    const left = [
      railRow({ icon: "plus", name: "Add project…", disabled: !this.may("add_project"), go: (cx) => this.prompt.open(cx, newProject(folders)) }),
      railTitle("Projects"),
      ...rows.slice(0, this.limit).map((entry) => this.row(entry, entry === shown)),
      more("projects-more", rows.length - this.limit, () => (this.limit += PAGE)),
      rows.length === 0 && railNote(some ? "No matching projects." : "No projects yet."),
      !!forget && Button.new("projects-forget").label("Forget missing").size("sm").variant("ghost").tooltip("Takes out the projects whose folders are gone").on_click(() => void send({ type: "projects_forget_missing" })),
    ];
    for (const one of left) if (one) list.row(one);
    list.detail(
      shown
        ? this.detail(shown)
        : detail(header({ id: "projects", icon: "folder", title: "Projects", about: "Folders your agents work in.", close: this.close }), empty("folder", some ? "No matching projects" : "No projects yet", some ? "Try another word or scope." : "Add a folder to start agents in it.")),
    );
    // Enter in the search starts in the one that is shown
    return frame(this.modal, "Projects", "split")
      .submit_disabled(!shown || !this.startable(shown.project))
      .on_submit(() => this.start(shown.project))
      .child(list);
  }
}

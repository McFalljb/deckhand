// The projects: all of them in a list, and of the chosen one its folder, its checkouts and its sessions, with
// what can be done there. What is chosen here is only selected: the session on screen stays until one is opened.

import { Badge, Button, Icon, IconButton, InputState, OverlayState, SegmentedControl, Stack, StatusPill } from "deckhand-ui";
import { command, setUi, store, watch } from "deckhand";
import { shallow } from "../../lib/store.js";
import { went } from "../settings/model.js";
import { gitNotes, matches } from "../sidebar/model.js";
import { body, buttons, detail, empty, frame, group, header, inside, more, railNote, railRow, railTitle, row, split, toolbar } from "./chrome.js";
import { Ask, about, byUse, harnessName, iconOf, inRow, isAtlas, launch, machineIn, machineOf, may, note, online, runsIn, savedOf, savedRow, send, sessionRow, shows, since, startsIn, words } from "./parts.js";

/** @typedef {import("./parts.js").ProjectRow} ProjectRow */
/** @typedef {import("./parts.js").SessionRow} SessionRow */
/** @typedef {import("./parts.js").Context | import("gpui-kit").AsyncContext} Context */
/** @typedef {import("../../lib/protocol.gen.js").WorktreeRow} WorktreeRow */
/** @typedef {import("../../lib/store.js").PanelCommand} Request */

/** The scopes of the list: a name, and what is in it. @type {[string, (project: ProjectRow) => boolean][]} */
export const SCOPES = [["All", () => true], ["Pinned", ({ pinned }) => pinned !== undefined], ["Remote", ({ project }) => machineOf(project) !== ""]];
/** How many projects are drawn at first and with each "Show more"; and how many are asked for their branch when this opens. */
const PAGE = 40;
const ASKED = 20;
/** How often git is waited for, and for how long each time, in milliseconds. */
const [TRIES, WAIT] = [20, 250];
/** Saved sessions per page within one project. */
const FEW = 8;
/** What has the user as what it waits for. */
const NEEDS = ["waiting", "question", "error"];

const read = shows("projects", "workspaces", "sessions", "history", "tabs", "agents", "tools", "start", "atlas", "file_tree", "desk", "actions");
/** @typedef {ReturnType<typeof read>} Read */

/** The projects with every word of `query`, each with its open sessions: the pinned first, and then in the core's order. @param {Read} v */
export function projectsOf(v, query) {
  /** @type {Map<string, SessionRow[]>} */
  const open = new Map();
  for (const s of Object.values(v.sessions ?? {})) if (s.project && (!s.hidden || (online(v, s.session) && NEEDS.includes(s.mark))) && !isAtlas(v, s)) open.set(s.project, [...(open.get(s.project) ?? []), s]);
  const place = new Map(v.workspaces?.order.map((id, i) => [id, i]));
  return Object.values(v.projects ?? {})
    .map((project) => ({ project, sessions: byUse(open.get(project.project) ?? []) }))
    .filter(({ project, sessions }) => !project.hidden && (!project.temporary || sessions.length > 0 || query !== "") && matches(query, project.name, project.folder, project.branch, machineIn(v, project.project)?.name))
    .toSorted(({ project: a }, { project: b }) => (a.pinned ?? Infinity) - (b.pinned ?? Infinity) || (place.get(a.project) ?? Infinity) - (place.get(b.project) ?? Infinity) || a.name.localeCompare(b.name));
}

/** What a checkout has on. @param {WorktreeRow} checkout */
const branchOf = ({ git }) => git?.branch ?? (git?.bare ? "bare" : git?.commit ? `detached ${git.commit.slice(0, 7)}` : git ? "detached" : "Checkout");
/** What there is to say of it besides. @param {WorktreeRow} checkout */
const notesOf = ({ work }) => gitNotes({ dirty: work?.changed ?? 0, ahead: work?.ahead ?? 0, behind: work?.behind ?? 0 });

export class Projects {
  constructor(host, cx) {
    this.host = host;
    this.cx = cx; // good across an `await`, which a handler's is not
    this.modal = OverlayState.new("modal");
    this.prompt = new Ask();
    this.scope = 0;
    this.savedLimit = FEW;
    this.limit = PAGE;
    /** The project whose detail is shown; "": the core's selected one. @type {string} */
    this.chosen = "";
    /** The checkouts of those that were asked for, by project. @type {Map<string, WorktreeRow[]>} */
    this.git = new Map();
    this.turn = 0; // which opening this is: what an earlier one asked for is not wanted any more
    this.stale = false; // worktrees are asked for from render() so cx.notify() targets Modals
    this.search = InputState.new("Search projects");
    this.search.on("change", (_, cx) => {
      this.savedLimit = FEW;
      this.limit = PAGE;
      cx.notify();
    });
    /** @type {{ readonly value: Read }} */
    this.state = watch(host.whileOpen("projects", read), shallow);
  }

  opened() {
    this.savedLimit = FEW;
    this.search.focus();
    this.turn++;
    this.stale = true;
  }

  /** Starts the worktree scan from render() so `cx.timer.after(0)` owns the Modals view. */
  arrive() {
    if (!this.stale || !this.state.value.projects) return;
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
    this.chosen = "";
    this.search.set_value("");
  }

  /** Asks for a project's checkouts: the core says what it knows, and whether git is still running. @param {Context} cx @param {ProjectRow} project */
  async look(cx, { project, folder, repository, missing }) {
    const { turn } = this;
    if (machineOf(project) || !repository || missing) return;
    for (let tries = 0; tries < TRIES && may(read(store.getState()), "worktree.list"); tries++) {
      const ended = await command({ type: "worktree.list", path: folder });
      if (ended.end !== "ok" || turn !== this.turn) return;
      this.git.set(project, ended.reply.worktrees);
      cx.notify();
      if (!ended.reply.loading) return;
      await cx.sleep(WAIT);
    }
  }

  /** The list. @param {Read} v */
  rows(v) {
    return projectsOf(v, this.search.value().trim()).filter(({ project }) => SCOPES[this.scope][1](project));
  }

  /** As they are now for the project on screen, else as they were last asked for. @param {ProjectRow} project */
  checkouts({ project, folder }) {
    const live = this.state.value.file_tree?.checkouts ?? [];
    return live.some((one) => one.path === folder) ? live : (this.git.get(project) ?? []);
  }

  /** Whether something can be started there now. @param {ProjectRow} project */
  reachable({ project, missing }) {
    return !missing && may(this.state.value, "agent.start") && online(this.state.value, project);
  }

  /** The core has its Files and its settings of the project that is selected. @param {ProjectRow} project */
  choose(cx, project) {
    if (this.chosen !== project.project) this.savedLimit = FEW;
    this.chosen = project.project;
    if (may(this.state.value, "project.select")) void send({ type: "project.select", project: project.project });
    cx.spawn((cx) => this.look(cx, project));
    cx.notify();
  }

  go(/** @type {Request} */ request) {
    this.host.leave("projects", () => void send(request));
  }

  /** Shows a folder in the Explorer. `base`: the project's own folder, when it is another checkout of that. */
  browse(path, base = path) {
    this.host.leave("projects", () => {
      if (path !== base) void send({ type: "file_tree.set_root", path, base });
      setUi({ ide_open: true, ide_tab: "explorer", ide_root: path });
    });
  }

  /** Starts a session: with the form, which opens on the project that is selected; on another machine with pi, for the form has this Mac's alone. @param {ProjectRow} project */
  start(project) {
    if (machineOf(project.project)) return this.go(launch("pi", project));
    this.host.leave("projects", async () => {
      if (went(await send({ type: "project.select", project: project.project }))) setUi({ new_menu_open: true });
    });
  }

  // ---- drawing ----

  /** @param {ReturnType<typeof projectsOf>[number]} entry */
  row({ project, sessions }, chosen) {
    const { project: id, name, folder, dock, branch, missing, pinned } = project;
    const v = this.state.value;
    const own = this.checkouts(project).find((one) => one.path === folder);
    const needs = online(v, id) ? sessions.filter((s) => NEEDS.includes(s.mark)).length : 0;
    const what = { kind: /** @type {const} */ ("project"), project: id };
    return railRow(
      {
        icon: dock ? "dry-dock" : "folder",
        name,
        about: words(machineIn(v, id)?.name, ...(own ? [branchOf(own), ...notesOf(own)] : [branch, folder])),
        alert: own?.work?.changed > 0,
        selected: chosen,
        go: (cx) => this.choose(cx, project),
      },
      missing && StatusPill.new("danger", "Missing"),
      needs > 0 ? Badge.new(`${needs} waiting`).tone("warning") : sessions.length > 0 && Badge.new(String(sessions.length)),
      IconButton.new(`projects-pin-${id}`, pinned !== undefined ? "star-fill" : "star", `${pinned !== undefined ? "Unpin" : "Pin"} ${name}`).size("sm").disabled(!may(v, "session.pin")).on_click(inRow(() => void send({ type: "session.pin", what, pinned: pinned === undefined }))),
    );
  }

  close = () => this.host.end("projects");

  /** @param {ReturnType<typeof projectsOf>[number]} entry */
  detail({ project, sessions }) {
    const v = this.state.value;
    const { project: id, name, folder, dock } = project;
    const checkouts = this.checkouts(project);
    const own = checkouts.find((one) => one.path === folder);
    const others = checkouts.filter((one) => one !== own && !one.git?.bare);
    const saved = savedOf(v, (c) => c.project === id);
    const [machine, reachable, away] = [machineIn(v, id), this.reachable(project), machineOf(id) !== ""];
    const agents = startsIn(v, id);
    const tool = (key, icon, label, act, off = false) => Button.new(`projects-${key}`).label(label).icon(icon).size("sm").disabled(off).on_click((_, cx) => act(cx));
    const rename = { title: "Rename project", label: "Project name", submit: "Rename", value: name, blank: true, help: "Leave it empty to use the folder's name.", make: (name) => ({ type: "project.rename", project: id, name }) };
    return detail(
      header(this.cx,
        { id: "projects", icon: dock ? "dry-dock" : "folder", title: name, about: about(v.offline, folder), close: this.close },
        !!machine && StatusPill.new(online(v, id) ? "success" : "neutral", machine.name),
        Button.new("projects-new").label(away ? "New pi session" : "New session…").icon("plus").variant("primary").disabled(!reachable).on_click(() => this.start(project)),
      ),
      toolbar(
        !away && tool("ide", "folder-open", "Open in IDE", () => this.browse(folder)),
        tool("rename", "pencil", "Rename…", (cx) => this.prompt.open(cx, rename), !may(v, "project.rename")),
        tool("remove", "eye-off", "Remove", () => void send({ type: "session.hide", what: { kind: "project", project: id }, hidden: true }), !may(v, "session.hide")).tooltip("Takes it out of the list. Its files stay"),
        Stack.new().flex_1(),
        !!own && note(words(branchOf(own), ...notesOf(own))),
      ),
      body("projects-detail", [
        agents.length > 0 && group("Start an agent here", 0, inside(buttons(agents.map(({ harness, name }) => Button.new(`projects-start-${harness}`).label(name).icon(iconOf(harness)).size("sm").disabled(!reachable).on_click(() => this.go(launch(harness, project))))))),
        sessions.length > 0 &&
          group("Open sessions", sessions.length, sessions.map((s) => sessionRow(v, s, { about: words(runsIn(v, s)[1], since(s.used)), verb: "Focus", off: v.offline, selected: s.session === v.desk?.session, go: () => this.go({ type: "session.focus", session: s.session }) }))),
        others.length > 0 && group("Worktrees", others.length, others.map((one) => this.checkoutRow(project, one, reachable))),
        saved.length > 0 &&
          group(
            "Saved sessions",
            saved.length,
            saved.slice(0, this.savedLimit).map((c) => savedRow(v, c, { about: words(harnessName(v, c.harness), since(c.changed)), verb: "Resume", off: !may(v, "session.open"), go: () => this.go({ type: "session.open", conversation: c.conversation, project: id }) })),
            more("projects-more-saved", saved.length - this.savedLimit, () => (this.savedLimit += FEW)),
          ),
        (!v.sessions || !v.history) && note("Its sessions are not read yet."),
      ]),
    );
  }

  /** Another checkout of the project's repository: a click browses it, and its `+` starts pi there. @param {ProjectRow} project @param {WorktreeRow} checkout @param {boolean} reachable */
  checkoutRow(project, checkout, reachable) {
    const [{ path, git, work }, branch] = [checkout, branchOf(checkout)];
    return row(
      { icon: Icon.new("worktree").ink("muted"), name: branch, mono: true, about: path, label: `Browse ${branch}`, disabled: git?.missing === true || this.state.value.offline, go: () => this.browse(path, project.folder) },
      note(words(git?.missing && "missing", work?.merged && "merged", ...notesOf(checkout))).ink(work?.changed > 0 ? "warning" : "muted"),
      !git?.missing && IconButton.new(`projects-work-${path}`, "plus", `New pi session in ${branch}`).size("sm").disabled(!reachable).on_click(inRow(() => this.go({ type: "worktree.session", project: project.project, path, harness: "pi" }))),
    );
  }

  draw() {
    this.arrive();
    const v = this.state.value;
    const rows = this.rows(v);
    const shown = rows.find(({ project }) => project.project === (this.chosen || v.desk?.project)) ?? rows[0];
    const all = Object.values(v.projects ?? {});
    const some = all.some((one) => !one.hidden);
    const list = split("projects-shell", this.search).filter(
      SegmentedControl.new("projects-scope", SCOPES.map(([label]) => label))
        .index(this.scope)
        .on_select((index, cx) => {
          Object.assign(this, { scope: index, limit: PAGE, savedLimit: FEW });
          cx.notify();
        }),
    );
    const recent = (v.workspaces?.recent ?? []).filter((one) => !one.missing).map(({ name, folder }) => ({ label: name, path: folder }));
    const add = { title: "Add project", label: "Folder", submit: "Add project", folder: true, offers: recent, make: (folder) => ({ type: "project.add", what: { kind: "folder", folder } }) };
    const [none, how] = !v.projects ? ["Not read yet", "They are listed here as soon as Deckhand has them."] : some ? ["No matching projects", "Change the search or scope to see more projects."] : ["No projects yet", "Add a folder to start your first project."];
    const left = [
      railRow({ icon: "plus", name: "Add project…", disabled: !may(v, "project.add"), go: (cx) => this.prompt.open(cx, add) }),
      railTitle("Projects"),
      ...rows.slice(0, this.limit).map((entry) => this.row(entry, entry === shown)),
      more("projects-more", rows.length - this.limit, () => (this.limit += PAGE)),
      rows.length === 0 && railNote(`${none}.`),
      all.some((one) => one.missing && !machineOf(one.project)) &&
        Button.new("projects-forget").label("Forget missing").size("sm").variant("ghost").tooltip("Takes out the projects whose folders are gone").disabled(!may(v, "project.forget_missing")).on_click(() => void send({ type: "project.forget_missing", which: { all: true } })),
    ];
    for (const one of left) if (one) list.row(one);
    list.detail(shown ? this.detail(shown) : detail(header(this.cx, { id: "projects", icon: "folder", title: "Projects", about: about(v.offline, "Folders your agents work in."), close: this.close }), empty("folder", none, how)));
    // Enter in the search starts in the one that is shown
    return frame(this.modal, "Projects", "split")
      .submit_disabled(!shown || !this.reachable(shown.project))
      .on_submit(() => this.start(shown.project))
      .child(list);
  }
}

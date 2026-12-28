// The menu owns its targets for as long as it is open, including any prompt it opens.
import { setUi, store, toast } from "deckhand";
import { messageTo } from "../modals/agents.js";
import { startsIn } from "../modals/parts.js";
import { CHATS, defaultHarness, launch, machineOf, went } from "../overlays/model.js";
import { openPage, rename } from "../overlays/machines.js";
import { browse, canSend, current, send } from "./act.js";
import { FILTERS, NO_FILTER, SORTS, machineAction, pinned, reasonOf, titleOf } from "./model.js";

/** @import { PanelCommand } from "../../lib/store.js" */
/** @import { Context } from "gpui-kit" */
/** @typedef {{ detail?: string, shortcut?: string, off?: boolean }} More */
/** @typedef {[string, string, (cx: Context) => void, More?]} Entry */

export function under(section, entries, owner = null) {
  return entries.filter(Boolean).map(([id, label, act, { detail = "", shortcut = "", off = false } = {}]) => ({
    does: (cx) => { if (!owner || current(owner)) act(cx); },
    item: { id, label, section, ...(detail && { detail }), ...(shortcut && { shortcut }), ...(off && { disabled: true }) },
  }));
}

/** @param {PanelCommand} request @returns {Entry} */
function action(id, label, request, detail = "", off = false) {
  return [id, label, () => void send(request), { detail, off: off || !canSend(request.type) }];
}

const pin = (what, row) => action("pin", pinned(row) ? "Unpin" : "Pin", { type: "session.pin", what, pinned: !pinned(row) });
const hide = (what, row) => action("hide", row.hidden ? "Show" : "Hide", { type: "session.hide", what, hidden: !row.hidden });
const renameSession = (s) => ({
  title: "Rename session", label: "Session name", submit: "Rename", value: titleOf(s), owner: s,
  make: (title) => ({ type: "conversation.rename", conversation: s.conversation, title }),
});

/** The exact start offer and project the user saw. */
function start(v, row, project = null) {
  if (!row || v.start !== store.getState().views.start || (project && (!current(project) || project.missing))) return;
  if (project && machineOf(project.project) && !project.launch_revision) return;
  void send(launch(v, project?.project ?? CHATS, row));
}

export async function startIn(view, at, project) {
  if (!current(project) || !at.reachable(project) || !canSend("agent.start")) return;
  if (machineOf(project.project)) return start(at.v, startsIn(at.v, project.project).find((row) => row.harness === "pi"), project);
  const visit = ++view.selection;
  const ended = await send({ type: "project.select", project: project.project });
  if (went(ended) && visit === view.selection && current(project) && store.getState().views.desk?.project === project.project && canSend("agent.start")) setUi({ new_menu_open: true });
}

export function newChat(v, agents) {
  if (!canSend("agent.start")) return;
  const chosen = agents.find((row) => row.harness === defaultHarness(agents, v.start?.last));
  if (chosen) start(v, chosen);
  else toast(v.start ? "No agent is installed for a chat" : "The Chats folder is not available", "danger");
}

export function newMenu(view, at) {
  const { may, v } = at;
  const project = v.projects?.[v.desk?.project];
  const agents = startsIn(v);
  const session = () => {
    if (v.desk?.project !== store.getState().views.desk?.project || !canSend("agent.start")) return;
    if (project && !current(project)) return;
    if (project && machineOf(project.project)) void startIn(view, at, project);
    else setUi({ new_menu_open: true });
  };
  return [
    ...under("New", [
      ["session", "New session…", session, { shortcut: "shift-cmd-n", off: !may("agent.start") }],
      ["chat", "New chat", () => newChat(v, agents), { detail: "Outside your projects", off: !may("agent.start") }],
      ["dock", "New Dry Dock", () => setUi({ dry_dock_open: true }), { detail: "Folders from several places" }],
      ["project", "Add project…", (cx) => view.addProject(cx), { off: !may("project.add") }],
      ["folder", "Open folder…", (cx) => view.openFolder(cx), { detail: "In the IDE, without adding it", off: !may("workspace.open") }],
    ]),
    ...under("New chat with", agents.map((row) => [`chat-${row.harness}`, row.name, () => start(v, row), { off: !may("agent.start") }])),
  ];
}

const ticked = (is) => (is ? { detail: "✓" } : {});
const sorts = (by, choose, off = false) => under("Sort by", SORTS[0].map((value, i) => [`sort-${value}`, SORTS[1][i], (cx) => choose(value, cx), { ...ticked(value === by), off }]));

export function sessionsFilter(view, { v, running, waiting, pinned, hidden, grouped, attention, may }) {
  const only = (id, label, is, key = id) => [id, label, () => void send({ type: "view.filter", [key]: !is }), { ...ticked(is), off: !may("view.filter") }];
  return [
    ...under("Show sessions", [
      ["all", "All", () => view.showAll(), { ...ticked(!attention && !running && !waiting && !pinned), off: !may("view.filter") }],
      ["attention", "By what needs you", () => void send({ type: "view.sidebar", view: attention ? "projects" : "attention" }), { ...ticked(attention), off: !may("view.sidebar") }],
      only("running", "Running", running), only("waiting", "Waiting", waiting), only("pinned", "Pinned", pinned), only("hidden", "Hidden too", hidden, "show_hidden"),
    ]),
    ...sorts(v.navigation?.sort.sessions ?? "recent", (by) => void send({ type: "view.sort", section: "sessions", by }), !may("view.sort")),
    ...under("List", [
      ["grouped", "Group by project", (cx) => view.set(cx, { grouped: !grouped }), ticked(grouped)],
      ["dense", "Compact rows", (cx) => view.set(cx, { dense: !view.dense }), ticked(view.dense)],
      action("read-all", "Mark all as read", { type: "session.mark_all_read" }),
    ]),
  ];
}

/** The filter of "Chats" or of "Dry Docks", which is the sidebar's: `filter` as it is, `change` with what is new of it. */
export function kindFilter(title, filter, change) {
  const only = (id, label) => [id, label, (cx) => change(cx, { [id]: !filter[id] }), ticked(filter[id])];
  return [
    ...under(`Show ${title.toLowerCase()}`, [
      ["all", "All", (cx) => change(cx, NO_FILTER), ticked(!FILTERS.some(([id]) => filter[id]))],
      ...FILTERS.map(([id, label]) => only(id, label)),
      only("hidden", "Hidden too"),
    ]),
    ...sorts(filter.sort, (sort, cx) => change(cx, { sort })),
  ];
}

export const projectsFilter = ({ hidden, may }, by) => [
  ...under("Show projects", [["hidden", "Hidden too", () => void send({ type: "view.filter", show_hidden: !hidden }), { ...ticked(hidden), off: !may("view.filter") }]]),
  ...sorts(by, (to) => void send({ type: "view.sort", section: "projects", by: to }), !may("view.sort")),
];

/** A copy goes to this folder of this run of the other core. */
function handoffs(v, s) {
  if (!s.conversation || s.gone || s.tool !== "pi") return [];
  const targets = (s.place?.elsewhere ?? []).flatMap((id) => {
    const row = v.projects?.[id];
    const machine = machineOf(id) ? v.workspaces?.machines.find((one) => one.machine === machineOf(id)) : v.workspaces?.here;
    if (!row || !machine || !["here", "online"].includes(machine.state)) return [];
    const go = () => {
      if (!current(row) || v.workspaces !== store.getState().views.workspaces) return;
      void send({ type: "conversation.resume_copy", conversation: s.conversation, to: machine.machine, project: id, core: machine.core, folder: row.folder });
    };
    return [[`continue-${id}`, `Continue on ${machine.name} in ${row.name}`, go, { off: !canSend("conversation.resume_copy") }]];
  });
  return under("Go on elsewhere", targets, s);
}

function conversation(view, s) {
  if (!s.conversation || s.gone) return [];
  const local = !machineOf(s.conversation);
  const info = canSend("conversation.info");
  return [
    ["info", "Session info…", (cx) => view.showInfo(cx, s), { off: !info }],
    ["rename", "Rename…", (cx) => view.ask(cx, renameSession(s)), { off: !canSend("conversation.rename") }],
    ...(!local || s.session && !s.on_disk ? [] : [["reveal", "Reveal in Finder"], ["path", "Copy path"]].map(([id, label]) => {
      const type = id === "path" ? "file.copy_path" : "file.reveal_outside";
      const go = async () => {
        const ended = await send({ type: "conversation.info", conversation: s.conversation });
        if (ended.end === "ok" && ended.reply.conversation === s.conversation && ended.reply.file && current(s)) void send({ type, path: ended.reply.file });
      };
      return [id, label, () => void go(), { off: !info || !canSend(type) }];
    })),
  ];
}

export function sessionMenu(view, at, s) {
  const { session, active, agent } = s;
  /** @type {import("../../lib/protocol.gen.js").Pinnable} */
  const what = { kind: "session", session };
  const n = [...at.open, ...at.history, ...at.chats].filter(pinned).length;
  const moves = pinned(s) ? [["up", "Move up", s.pinned - 1], ["down", "Move down", s.pinned + 1]] : [];
  /** @type {PanelCommand<"agent.resume" | "agent.restart">} */
  const restart = agent?.activity.state === "exited" ? { type: "agent.resume", what: { kind: "agent", agent: agent.agent } } : { type: "agent.restart", which: { kind: "one", agent: agent?.agent } };
  const handoff = () => { if (store.getState().views.desk?.session === session) setUi({ handoff_open: true }); };
  return [
    ...under(titleOf(s), [
      ["why", reasonOf(s, at.online(s)), () => {}, { off: true }],
      ...conversation(view, s),
      agent && ["message", "Message…", () => setUi(messageTo({ session })), { off: !canSend("agent.send") || agent.activity.state === "exited" }],
      pin(what, s), ...moves.filter(([, , index]) => index >= 0 && index < n).map(([id, label, index]) => action(id, label, { type: "session.pin", what, pinned: true, index })),
      active && action(s.unseen ? "read" : "unread", s.unseen ? "Mark as read" : "Mark as unread", { type: "session.mark_unread", session, unread: !s.unseen, ...(!s.unseen && { tab: active }) }),
      agent && ["restart", "Restart session", () => { if (store.getState().views.agents?.[agent.agent] === agent) void send(restart); }, { off: !canSend(restart.type) }],
      action("close", "Close session", { type: "session.close", session }, at.places.get(s.project)?.name),
    ], s),
    ...under("More", [["focus", "Focus", () => view.focusSession(s), { off: !canSend("session.focus") }], hide(what, s),
      session === at.v.desk?.session && ["handoff", "Hand off…", handoff, { detail: "To another agent, with a note" }]], s),
    ...handoffs(at.v, s),
  ];
}

export function savedMenu(view, { v }, s) {
  /** @type {import("../../lib/protocol.gen.js").Pinnable} */
  const what = { kind: "conversation", conversation: s.conversation };
  return [...under(titleOf(s), [
    ["resume", "Resume", () => view.resume(s), { detail: s.gone ? "Its file is gone" : s.runs[1], off: s.gone || !canSend("session.open") }],
    ...conversation(view, s), pin(what, s), hide(what, s),
  ], s), ...handoffs(v, s)];
}

export const newProject = (offers) => ({
  title: "Add project", label: "Folder", submit: "Add project", folder: true, offers,
  make: (folder) => ({ type: "project.add", what: { kind: "folder", folder } }),
});

export function projectMenu(view, at, row, name) {
  const { project, folder, hidden, missing } = row;
  /** @type {import("../../lib/protocol.gen.js").Pinnable} */
  const what = { kind: "project", project };
  const local = !machineOf(project);
  const change = { title: "Rename project", label: "Project name", submit: "Rename", value: row.name, blank: true, owner: row,
    help: "Leave it empty to use the folder's name.", make: (name) => ({ type: "project.rename", project, name }) };
  return under(name, [
    ["start", "New session…", () => void startIn(view, at, row), { off: !at.reachable(row) }],
    ...startsIn(at.v, project).map((offer) => [offer.harness, `New ${offer.name} session`, () => start(at.v, offer, row), { off: missing || !canSend("agent.start") }]),
    local && ["files", "Browse files", () => void browse(row), { off: missing || !canSend("project.select") }],
    pin(what, row), ["rename", "Rename…", (cx) => view.ask(cx, change), { off: !canSend("project.rename") }],
    local && action("reveal", "Reveal in Finder", { type: "file.reveal_outside", path: folder }),
    local && action("path", "Copy path", { type: "file.copy_path", path: folder }),
    missing ? action("forget", "Forget", { type: "project.forget_missing", which: { projects: [project] } }, "Its folder is gone")
      : action("hide", hidden ? "Show in the list" : "Remove from the list", { type: "session.hide", what, hidden: !hidden }, hidden ? "" : "Its files stay"),
  ], row);
}

export function folderMenu(_, at, row) {
  const { name, folder: path, missing } = row;
  return under(name, [
    action("add", "Add as project", { type: "project.add", what: { kind: "folder", folder: path } }, "", missing),
    action("reveal", "Reveal in Finder", { type: "file.reveal_outside", path }, "", missing),
    action("forget", "Forget", { type: "workspace.forget", path }, "The folder stays"),
  ], row);
}

export const newFolder = (owner) => ({ title: `Add folder on ${owner.name}`, label: "Folder", submit: "Add folder", owner, help: "Its full path, or ~/folder.", make: (folder) => ({ type: "project.add", what: { kind: "folder", folder, machine: owner.machine } }) });

export function machineMenu(view, { may }, row) {
  const { machine, name, state } = row;
  const act = machineAction(row);
  const online = state === "online";
  return under(name, [
    act && ["act", act[0], (cx) => view.machineAct(cx, row), { off: !may(act[2]) }],
    online && ["folder", `Add folder on ${name}…`, (cx) => view.ask(cx, newFolder(row)), { off: !may("project.add") }],
    ["page", "Open web page…", (cx) => view.ask(cx, { ...openPage(row), owner: row }), { off: !online || !may("machine.open_page") }],
    ["rename", "Rename…", (cx) => view.ask(cx, { ...rename(row), owner: row }), { off: !may("machine.rename") }],
    action("remove", "Remove…", { type: "machine.remove", machine }),
    ["machines", "All machines…", () => setUi({ machines_open: true })],
  ], row);
}

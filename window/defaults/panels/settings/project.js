// Project Settings: the project of the session on screen, and all it does otherwise than the others.

import { EmptyState, Button } from "deckhand-ui";
import { run } from "deckhand";
import { memoryLinks } from "./atlas.js";
import { openFile } from "./files.js";
import { projectChoices } from "./harnesses.js";
import { projectFiles } from "./instructions.js";
import { HARNESSES, facts, harnessName } from "./model.js";
import { beside, button, group, hero, line, paged, parts, row, said, spot, wide } from "./parts.js";
import { activation, reading, why } from "./tools.js";

/** The project's own files of the agents, from its folder. */
const FILES = [
  ["project-pi-settings", "pi", "pi's settings in this project", ".pi/settings.json"],
  ["project-claude-settings", "claude", "Claude Code's, shared with everyone who works in it", ".claude/settings.json"],
  ["project-claude-local", "claude", "Claude Code's, only yours: Git ignores it", ".claude/settings.local.json"],
];

/** @returns {import("deckhand").Command} */
const session = (harness, project_id) => (harness === "pi" ? { type: "new_chat", project_id } : /** @type {any} */ ({ type: "new_claude_session", project_id, ...(harness !== "claude" && { harness }) }));

/** The project itself, and every agent that is here to start in it with one click, the last one first. */
function start(v, { id, name, workspace }) {
  const last = v.s.last_harness;
  const here = (v.s.harnesses ?? []).filter((h) => HARNESSES[h.id] && h.installed).toSorted((a, b) => Number(b.id === last) - Number(a.id === last));
  return group(
    "",
    "",
    hero("project-hero", { icon: "folder-open", title: name, about: workspace || "On another machine", mono: Boolean(workspace) }),
    spot(
      "project-start",
      here.length === 0
        ? said("No agent is installed here yet: Harnesses has the way.")
        : wide(line(here.map((h, i) => button(`project-start-${h.id}-go`, `Start ${harnessName(h.id)}`, (cx) => v.do(cx, session(h.id, id), () => v.leave()), { icon: HARNESSES[h.id].icon, variant: i === 0 ? "primary" : "secondary" })))),
    ),
  );
}

function harnesses(v, { id }) {
  const all = (v.s.harnesses ?? []).filter((h) => HARNESSES[h.id]).map((h) => [h, h.projects?.find((project) => project.project_id === id)]);
  const known = all.filter(([, project]) => project);
  return group(
    "Harness overrides",
    "What each agent starts with here, and what decided that.",
    known.length === 0 && spot("project-harness-pi", said("Nothing is known of the agents here yet.")),
    known.map(([h, project]) => projectChoices(v, h, project, `project-harness-${h.id}`, harnessName(h.id))),
  );
}

const files = (v, { workspace }) =>
  group(
    "Config files",
    "Each opens in an editor tab. One that is not there is made if you say so.",
    spot(
      "project_files",
      workspace ? wide(line(FILES.map(([id, icon, hint, file]) => button(`${id}-open`, file, (cx) => openFile(v, cx, `${workspace}/${file}`, true), { icon, tip: hint })))) : said("Its files can be opened only at the Mac that Deckhand runs on."),
    ),
  );

/** The tools of a kind at a time: what is on here, and why. */
const KINDS = [["skills", "Skills"], ["subagents", "Subagents"], ["extensions", "Extensions"], ["prompts", "Prompts"], ["mcp", "MCP servers"]];

function tools(v, { id }) {
  const now = reading(v);
  const { catalog } = now;
  /** The tools of each kind, in the order of `KINDS`. @type {any[][]} */
  const all = KINDS.map(() => []);
  for (const tool of catalog?.tools ?? []) all[KINDS.findIndex(([own]) => own === tool.resolution.kind)]?.push(tool);
  const kind = KINDS[v.tab] ? v.tab : 0;
  return [
    group(
      "Tools",
      "On or off here. What this project does not choose follows the library.",
      row(
        "project-tools",
        "Everything about them",
        "Their files, who gets them, and other projects.",
        button("project-tools-library", "Open in Tool Library", (cx) => {
          v.scope.set_value(String(id));
          v.show("tools", cx);
        }),
      ),
      catalog?.error && said(catalog.error, "danger"),
    ),
    parts("project-tool-kinds", KINDS.map(([, label], i) => `${label} (${all[i].length})`), kind, (tab, cx) => v.set(cx, { tab, pages: {} })),
    group(
      KINDS[kind][1],
      "",
      all[kind].length === 0 && said(catalog ? "None." : "Reading them…"),
      paged(v, "project-tools", all[kind], (tool, i) => row(`project-tool-${i}`, tool.name, facts(tool.owner, why(now, tool.resolution.id)), beside(activation(v, now, `project-tool-${i}`, tool.resolution.id)))),
    ),
  ];
}

export function project(v) {
  const here = v.planTarget;
  if (!here.id) {
    return [
      EmptyState.new("No project on screen")
        .icon("folder-open")
        .description("These are the settings of the project whose session is on screen. Open one of its sessions, or start one.")
        .action(Button.new("project-new-session").label("New session…").on_click(() => {
          v.leave();
          run("new_session");
        })),
    ];
  }
  return [start(v, here), harnesses(v, here), files(v, here), projectFiles(v, "project-instructions"), memoryLinks(v, "project-memory"), ...tools(v, here)];
}

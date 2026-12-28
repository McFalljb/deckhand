// Project Settings: one project, the one on screen at first, and all it does otherwise than the others.

import { EmptyState, Button } from "deckhand-ui";
import { run } from "deckhand";
import { memoryLinks } from "./atlas.js";
import { openFile } from "./files.js";
import { projectChoices } from "./harnesses.js";
import { projectFiles } from "./instructions.js";
import { counted } from "./library.js";
import { HARNESSES, harnessName } from "./model.js";
import { button, group, hero, lead, line, row, said, spot, wide } from "./parts.js";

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
        ? said("Install an agent in Settings → Harnesses to start a session.")
        : wide(line(here.map((h, i) => button(`project-start-${h.id}-go`, `Start ${harnessName(h.id)}`, (cx) => v.do(cx, session(h.id, id), () => v.leave()), { icon: HARNESSES[h.id].icon, variant: i === 0 ? "primary" : "secondary" })))),
    ),
  );
}

function harnesses(v, { id }) {
  const all = (v.s.harnesses ?? []).filter((h) => HARNESSES[h.id]).map((h) => [h, h.projects?.find((project) => project.project_id === id)]);
  const known = all.filter(([, project]) => project);
  return group(
    "Harness overrides",
    "This project inherits global defaults unless you override them here.",
    known.length === 0 && spot("project-harness-pi", said("No agent settings reported for this project yet.")),
    known.map(([h, project]) => projectChoices(v, h, project, `project-harness-${h.id}`, harnessName(h.id))),
  );
}

const files = (v, { workspace }) =>
  group(
    "Config files",
    "Open a file in the editor. Deckhand asks before creating a missing file.",
    spot(
      "project_files",
      workspace ? wide(line(FILES.map(([id, icon, hint, file]) => button(`${id}-open`, file, (cx) => openFile(v, cx, `${workspace}/${file}`, true), { icon, tip: hint })))) : said("Its files can be opened only at the Mac that Deckhand runs on."),
    ),
  );

/** How many tools it has, and the way to them. */
const tools = (v) =>
  group(
    "Tools",
    "",
    row(
      "project-tools",
      counted(v).said || (v.catalog?.error ?? "Loading project tools…"),
      "Skills, subagents, prompts and extensions available in this project.",
      button("project-tools-open", "Tools…", (cx) => v.show("project_tools", cx), { icon: "wrench" }),
    ),
  );

export function project(v) {
  const here = v.planTarget;
  if (!here.id) {
    return [
      EmptyState.new("Choose a project")
        .icon("folder-open")
        .description("Choose a project on the left, or start a session in one.")
        .action(Button.new("project-new-session").label("New session…").on_click(() => {
          v.leave();
          run("new_session");
        })),
    ];
  }
  return [lead(start(v, here)), tools(v), harnesses(v, here), files(v, here), projectFiles(v, "project-instructions"), memoryLinks(v, "project-memory")];
}

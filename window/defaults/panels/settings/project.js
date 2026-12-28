// Project Settings: one project, the one on screen at first, and all it does otherwise than the others.

import { EmptyState, Button } from "deckhand-ui";
import { run } from "deckhand";
import { memoryLinks } from "./atlas.js";
import { openFile } from "./files.js";
import { pageId, projectChoices, shownOf } from "./harnesses.js";
import { projectFiles } from "./instructions.js";
import { HARNESSES, facts, harnessName } from "./model.js";
import { button, group, hero, lead, line, row, said, spot, wide } from "./parts.js";

/** @typedef {import("./main.js").default} Settings */
/** @typedef {import("../../lib/protocol.gen.js").ProjectId} ProjectId */
/** @typedef {{ id: ProjectId, name: string, workspace: string }} Here */

/** The project's own files of the agents, from its folder. */
const FILES = [
  ["project-pi-settings", "pi", "pi's settings in this project", ".pi/settings.json"],
  ["project-claude-settings", "claude", "Claude Code's, shared with everyone who works in it", ".claude/settings.json"],
  ["project-claude-local", "claude", "Claude Code's, only yours: Git ignores it", ".claude/settings.local.json"],
];

/** The project itself, and every agent that is here to start in it with one click, the last one first. @param {Settings} v @param {Here} here */
function start(v, { id: project, name, workspace }) {
  const { start } = v.views;
  const own = start?.projects.find((one) => one.project === project)?.rows ?? [];
  const last = pageId(start?.last);
  const here = Object.keys(HARNESSES)
    .map((id) => ({ id, ...(own.find((one) => pageId(one.harness) === id) ?? shownOf(v, id).now) }))
    .filter(({ state }) => state === "ready")
    .toSorted((a, b) => Number(b.id === last) - Number(a.id === last));
  return group(
    "",
    "",
    hero("project-hero", { icon: "folder-open", title: name, about: workspace || "On another machine", mono: Boolean(workspace) }),
    spot(
      "project-start",
      here.length === 0
        ? said(start ? "Check agent setup in Settings → Harnesses to start a session." : "Not read yet")
        : wide(
            line(
              here.map((h, i) =>
                button(`project-start-${h.id}-go`, `Start ${harnessName(h.id)}`, (cx) => v.do(cx, { type: "agent.start", harness: h.harness, place: { kind: "session", project } }, () => v.leave()), { icon: HARNESSES[h.id].icon, variant: i === 0 ? "primary" : "secondary", disabled: !v.may("agent.start") }),
              ),
            ),
          ),
    ),
  );
}

/** @param {Settings} v @param {Here} here */
const harnesses = (v, here) =>
  group(
    "Harness overrides",
    "This project inherits global defaults unless you override them here.",
    Object.keys(HARNESSES).map((id) => projectChoices(v, shownOf(v, id), here, `project-harness-${id}`)),
  );

/** @param {Settings} v @param {Here} here */
const files = (v, { workspace }) =>
  group(
    "Config files",
    "Open a file in the editor. Deckhand asks before creating a missing file.",
    spot(
      "project_files",
      workspace
        ? wide(line(FILES.map(([id, icon, hint, file]) => button(`${id}-open`, file, (cx) => openFile(v, cx, `${workspace}/${file}`, true), { icon, tip: hint, disabled: !v.may("file.open") }))))
        : said("Its files can be opened only at the Mac that Deckhand runs on."),
    ),
  );

/** How many tools it has, and the way to them. @param {Settings} v @param {Here} here */
function tools(v, { id }) {
  const { tools, error } = v.projectTools?.project === id ? v.projectTools : {};
  const own = tools?.filter(({ here }) => here !== "inherit").length;
  return group(
    "Tools",
    "",
    row(
      "project-tools",
      tools ? facts(`${tools.filter(({ on }) => on).length} on`, own > 0 && `${own} set here`) : (error ?? "Loading project tools…"),
      "Skills, subagents, prompts and extensions available in this project.",
      button("project-tools-open", "Tools…", (cx) => v.show("project_tools", cx), { icon: "wrench" }),
    ),
  );
}

/** @param {Settings} v */
export function project(v) {
  const here = v.planTarget;
  if (!v.projectOf(here.id)) {
    return [
      EmptyState.new(v.views.projects ? "Choose a project" : "Not read yet")
        .icon("folder-open")
        .description("Choose a project on the left, or start a session in one.")
        .action(Button.new("project-new-session").label("New session…").on_click(() => {
          v.leave();
          run("new_session");
        })),
    ];
  }
  return [lead(start(v, here)), tools(v, here), harnesses(v, here), files(v, here), projectFiles(v, "project-instructions"), memoryLinks(v, "project-memory")];
}

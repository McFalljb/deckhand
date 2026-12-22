// Which projects something is for: all, the one that is chosen, or some that are ticked. The core takes their
// folders; an empty list of them is every project, so ticking none is not an answer.

import { nameOf } from "./model.js";

/** @returns {[string, string][]} */
const known = (v, paths) => {
  const projects = v.localProjects().filter((project) => project.cwd).map((project) => /** @type {[string, string]} */ ([project.cwd, nameOf(project)]));
  // one that is not a project any more is still in the list, or saving would drop it unsaid
  return [...projects, ...paths.filter((path) => !projects.some(([own]) => own === path)).map((path) => /** @type {[string, string]} */ ([path, path]))];
};

/**
 * The fields that ask it. `paths`: the folders it is for now; none is every project.
 * @param {string[]} paths
 * @returns {import("./main.js").Field[]}
 */
export function projectFields(v, paths = []) {
  const here = v.scoped ?? v.projectOf(v.planTarget.id);
  const only = here?.cwd && paths.length === 1 && paths[0] === here.cwd;
  return [
    { key: "access", label: "Projects", kind: "choice", value: paths.length === 0 ? "all" : only ? "here" : "some", options: [["all", "Every project"], ...(here?.cwd ? [["here", `Only ${here.name}`]] : []), ["some", "Only some…"]] },
    { key: "projects", label: "Which projects", kind: "many", value: paths.join("\n"), options: known(v, paths), when: ({ access }) => access === "some" },
  ];
}

/**
 * The folders that were chosen: none for every project. `here` is the folder that was offered when it was asked.
 * @param {Record<string, string>} values
 */
export const projectsIn = ({ access, projects }, here) => (access === "all" ? [] : access === "here" ? [here] : projects.split("\n").filter(Boolean));

/** Whether a project that was offered is still one. */
export const isThere = (v, project) => Boolean(project && v.projectOf(project.id));

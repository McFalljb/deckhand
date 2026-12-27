// What the sidebar's menus still start sessions with on the old core. (goes with the old core, or before that with T5)

/** What a session can start with: its id, its name, its icon. @type {[string, string, string][]} */
export const HARNESSES = [
  ["pi", "pi", "pi"],
  ["claude", "Claude Code", "claude"],
  ["codex", "Codex", "codex"],
  ["agy", "Antigravity", "antigravity"],
  ["copilot", "Copilot", "copilot"],
  ["shell", "Shell", "terminal"],
  ["browser", "Browser", "browser"],
];

/** Those that open a tab in a session there is already: the core starts no session of its own for them. */
export const isTab = (harness) => harness === "shell" || harness === "browser";

/** The one a new session starts with unless another is picked: the last one, or the first that is there. */
export function defaultHarness({ harnesses, last_harness }) {
  const there = (harnesses ?? []).filter((one) => one.installed).map((one) => one.id);
  if (there.includes(last_harness) && HARNESSES.some(([id]) => id === last_harness)) return last_harness;
  return HARNESSES.find(([id]) => there.includes(id))?.[0] ?? "pi";
}

/** The command that starts an agent; `null` while it cannot. */
export function launch(state, project, harness) {
  const found = (state.settings.harnesses ?? []).find((one) => one.id === harness);
  if (!project || (found && !found.installed)) return null;
  if (harness === "pi") return { type: "new_chat", project_id: project };
  return { type: "new_claude_session", project_id: project, ...(harness !== "claude" && { harness }) };
}

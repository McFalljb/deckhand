// "New session in worktree": lists the selected project's git worktrees, lets the user pick one and
// opens a session in it. Needs display (the picker, the hint), read_state (the projects and worktrees),
// run_process (worktree_session) and focus (focus_session).

const BAR = "wt_status";
const MOST = 64; // choices a picker can have

const say = (text, tone = "normal") => deck.bar.set({ session_id: 0, bar_id: BAR, text, tone });

async function start(project_id, path) {
  const { created_id: session } = await deck.call({ type: "worktree_session", project_id, path });
  await deck.call({ type: "focus_session", session });
  await deck.bar.remove(BAR, 0);
}

/** `path` or `worktree` in the action's event names the worktree, and nothing is asked: the core says whether it is one. */
async function open({ path: given, worktree = given } = {}) {
  const { selected_project: project_id, projects = [] } = await deck.state();
  if (!project_id) return say("Select a project first to open a worktree session.", "waiting");
  if (worktree) return start(project_id, worktree);
  const path = projects.find((one) => one.id === project_id)?.cwd;

  const { data } = await deck.call({ type: "list_worktrees", path });
  if (data?.loading) return say("Loading worktrees — try again in a moment");
  const worktrees = (data?.worktrees ?? []).filter((one) => one.path && !one.missing && !one.bare).slice(0, MOST);
  if (worktrees.length === 0) return say("No git worktrees in this project.", "waiting");

  // numbered: Deckhand cuts a long choice, and two paths may be the same up to there
  const items = worktrees.map((one, i) => `${i + 1}. ${one.branch ? `${one.branch} — ` : ""}${one.path}`);
  const picked = await deck.ui.pick({ prompt: "Pick a worktree for a new session", items });
  if (picked === null) return;
  await start(project_id, worktrees[Number.parseInt(picked, 10) - 1].path);
}

// What Deckhand refuses is for the user to read. Thrown, it would count as this mod's error.
deck.action("new_worktree_session", (event) => open(event).catch((error) => say(error.message, "error").catch((why) => deck.log(why.message))));

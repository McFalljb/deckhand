// Keep full checkout paths here. Only bounded labels and the last hint go to the pane.
/** @param {string} text @param {boolean} [error] */
async function hint(text, error = false) {
  await deck.store.set({ hint: text });
  if (!text) return deck.bar.remove("worktrees", { all: true }).catch(deck.log);
  const brief = Array.from(text).slice(0, 40).join(""); // the bar has 160 bytes
  await deck.bar.set({ id: "worktrees", on: { all: true }, text: brief, tone: error ? "danger" : "warning" }).catch(deck.log);
}

async function list() {
  let page = await deck.state();
  const project = page.project;
  while (project && !page.projects.some(row => row.project === project) && page.after) {
    page = await deck.call({ type: "state.get", after: page.after });
  }
  const selected = page.projects.find(row => row.project === project && !row.missing);
  if (!selected || selected.project.includes("@")) throw Error("Select a local project first.");
  const { folder } = selected;
  const { loading, worktrees, root, problem } = await deck.call({ type: "worktree.list", path: folder });
  if (loading) throw Error("Loading worktrees — try again shortly.");
  if (problem) throw Error(problem);
  const rows = worktrees.filter(row => row.path && row.git && !row.git.missing && !row.git.bare && !row.removing);
  const items = rows.slice(0, 64).map(({ path, git, main }, i) => {
    const label = `${git?.branch || "Detached"}${main ? " (main)" : ""}${path === root ? " (in Files)" : ""}`;
    return Array.from(`${i + 1}. ${label} — ${path}`).slice(0, 200).join("");
  });
  if (!items.length) throw Error("No git worktrees in this project.");
  await deck.store.set({ items });
  return { project: selected.project, folder, rows, items };
}

async function choices() {
  try {
    return await list();
  } catch (error) {
    await deck.store.set({ items: [] });
    throw error;
  }
}

/** @param {unknown} args */
async function open(args) {
  const original = await choices();
  let path;
  if (args && typeof args === "object" && "path" in args) {
    const given = args.path;
    if (typeof given !== "string" || !original.rows.some(row => row.path === given)) throw Error("Not a worktree of this project.");
    path = given;
  } else {
    const picked = await deck.ui.pick({ prompt: "Pick a worktree for a new session", items: original.items });
    if (picked === null) return;
    path = original.rows[original.items.indexOf(picked)]?.path;
  }
  const { project, folder, rows } = await choices();
  if (project !== original.project || folder !== original.folder || !rows.some(row => row.path === path)) throw Error("Project or worktree changed. Pick again.");
  const { session } = await deck.call({ type: "worktree.session", project, path });
  await deck.call({ type: "session.focus", session });
  await hint("");
}

/** @param {unknown} error */
const failed = error => hint(error instanceof Error ? error.message : String(error), true).catch(deck.log);
async function refresh() {
  try {
    await choices();
    await hint("");
  } catch (error) {
    await failed(error);
  }
}
deck.on("command", e => { if (e.ok && e.command === "project.select") return refresh(); });
deck.on("session.focused", refresh);
deck.on("missed", refresh);
deck.action("new_session", ({ args }) => open(args).catch(failed));
await refresh();

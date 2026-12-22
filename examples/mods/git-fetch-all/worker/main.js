// Runs `git fetch --all --prune` in every local project that is a repository, at most 4 at once
// (Deckhand queues the rest), fills a panel as each ends, and rings the bell once with the sum. Needs
// display (the panel, the notice), read_state (the projects) and exec (git).

const PANEL = "git_fetch_all";
const MOST = 32; // projects
const TIMEOUT = 300; // seconds for each

let running = false;

/** What Deckhand refuses is logged. Thrown, it would count as this mod's error: three of those turn it off. */
const quietly = (sent) => sent.catch((error) => deck.log(error.message));

const firstLine = (text) => (text ?? "").split(/[\r\n]+/).find((line) => line.trim() !== "")?.trim().slice(0, 120) ?? "";

function publish(rows) {
  const left = rows.filter((row) => row.result === "fetching…").length;
  return quietly(
    deck.panel.set({
      session_id: 0,
      panel_id: PANEL,
      kind: "table",
      title: left > 0 ? `Git fetch: ${left} running` : "Git fetch: done",
      columns: ["Project", "Result"],
      rows: rows.map(({ name, result }) => [name, result]),
    }),
  );
}

/** One fetch. It never rejects: a command that was refused is a result like any other. */
async function fetch(folder) {
  try {
    const { code, stderr, error, timed_out, cancelled } = await deck.exec("git", ["-C", folder, "fetch", "--all", "--prune"], { timeout_s: TIMEOUT });
    if (cancelled) return "cancelled";
    if (timed_out) return "timed out";
    if (error) return `not run: ${firstLine(error)}`;
    return code === 0 ? "fetched" : `failed: ${firstLine(stderr) || `exit ${code}`}`;
  } catch (error) {
    return `not run: ${firstLine(error.message)}`;
  }
}

async function fetchAll() {
  const { projects = [] } = await deck.state();
  const rows = projects
    .filter((one) => one.repo && !one.missing && !one.machine && one.cwd?.startsWith("/"))
    .slice(0, MOST)
    .map((one) => ({ folder: one.cwd, name: one.name || one.label || one.cwd, result: "fetching…" }));
  if (rows.length === 0) return quietly(deck.toast("No project has a git repository to fetch"));

  publish(rows);
  await Promise.all(
    rows.map(async (row) => {
      row.result = await fetch(row.folder);
      publish(rows);
    }),
  );
  const bad = rows.filter((row) => row.result !== "fetched");
  const sum = `Fetched ${rows.length - bad.length} of ${rows.length} projects`;
  const title = bad.length > 0 ? `${sum}. ${bad.map(({ name, result }) => `${name} ${result}`).join("; ")}` : sum;
  await quietly(deck.call({ type: "notify_post", title, kind: bad.length > 0 ? "error" : "finished" }));
}

deck.action("git_fetch_all", async () => {
  if (running) return deck.log("still fetching");
  running = true;
  try {
    await fetchAll();
  } finally {
    running = false;
  }
});

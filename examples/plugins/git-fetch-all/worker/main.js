// Only a live worker owns the exec promises. Never resume a command from the store.
const saved = await deck.store.get("batch", "summaries");
const previous = saved.batch;
let sequence = 0;
if (previous && typeof previous === "object" && "id" in previous && typeof previous.id === "number") {
  sequence = previous.id;
  if ("running" in previous && previous.running && "rows" in previous && Array.isArray(previous.rows)) {
    for (const row of previous.rows) row.result ||= "interrupted";
    await deck.store.set({ batch: { ...previous, running: false } });
  }
}
const summaries = Array.isArray(saved.summaries) ? saved.summaries : [];
let running = false;

async function repositories() {
  const projects = [];
  let page = await deck.state();
  for (;;) {
    for (const p of page.projects) {
      if (p.repository && !p.missing && !p.project.includes("@") && p.folder.startsWith("/")) projects.push(p);
      if (projects.length === 32) return projects;
    }
    if (!page.after) return projects;
    page = await deck.call({ type: "state.get", after: page.after });
  }
}

/** @param {string} folder */
async function fetchOne(folder) {
  try {
    const end = await deck.exec("git", ["-C", folder, "fetch", "--all", "--prune"], { timeout_s: 300 });
    if (end.cancelled) return "cancelled";
    if (end.timed_out) return "timed out";
    if (end.refusal) return `not run: ${end.refusal.message}`;
    if (end.code === 0) return "fetched";
    const why = end.stderr?.trim().split(/[\r\n]/, 1)[0];
    return `failed: ${why || (end.code == null ? "terminated" : `exit ${end.code}`)}`;
  } catch (error) {
    return `not run: ${error instanceof Error ? error.message : error}`;
  }
}

/** @param {string} text */
const short = text => Array.from(text.slice(0, 240).replace(/[\x00-\x1f\x7f-\x9f]/g, " ")).slice(0, 120).join("");

deck.action("fetch", async () => {
  if (running) return;
  running = true;
  try {
    const projects = await repositories();
    const rows = projects.map(p => ({ name: short(p.name || p.folder), result: "" }));
    const batch = { id: ++sequence, running: true, rows };
    if (rows.length) await deck.store.set({ batch });
    await Promise.all(projects.map(async (p, i) => {
      rows[i].result = short(await fetchOne(p.folder));
      if (rows.some(r => !r.result)) await deck.store.set({ batch }).catch(deck.log);
    }));
    const bad = rows.filter(r => r.result !== "fetched");
    const count = `Fetched ${rows.length - bad.length} of ${rows.length} projects`;
    const title = !rows.length ? "No project has a git repository to fetch" : bad.length ? `${count}. ${bad[0].name} ${bad[0].result}` : count;
    batch.running = false;
    summaries.unshift({ id: sequence, title, failed: !!bad.length });
    summaries.splice(5);
    await deck.store.set({ batch, summaries });
    await deck.call({ type: "notice.post", title, kind: bad.length ? "error" : "finished" }).catch(deck.log);
  } catch (error) {
    await deck.toast(String(error)).catch(deck.log);
  } finally {
    running = false;
  }
});

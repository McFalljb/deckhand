// Event times are milliseconds. A change of reason doesn't start a new wait.
/** @typedef {Awaited<ReturnType<typeof deck.state>>} Page */
/** @typedef {{tab: Page['tabs'][number]['tab'], session: Page['sessions'][number]['session'], since: number, reason: string, rung: boolean}} Wait */
const { waits } = await deck.store.get("waits");
/** @type {Wait[]} */
let blocked = Array.isArray(waits) ? waits : [];

/** @param {Error} error */
const quiet = error => deck.log(error.message);

/** @param {number} now @param {string} [tab] @param {string} [reason] */
async function refresh(now, tab, reason, restore = false) {
  const titles = new Map(), home = new Set();
  /** @type {Wait[]} */
  const next = [];
  let page = await deck.state();
  for (;;) {
    for (const row of page.sessions) titles.set(row.session, row.title || `Session ${row.session}`);
    for (const agent of page.agents) if (agent.role === "atlas") home.add(agent.session);
    for (const row of page.tabs) {
      if (row.mark !== "waiting" && row.mark !== "question") continue;
      const old = blocked.find(w => w.tab === row.tab && w.session === row.session);
      const detail = old?.reason === "question" ? undefined : old?.reason;
      const why = row.tab === tab && reason ? reason : row.mark === "question" ? "question" : detail || "waiting";
      next.push({ tab: row.tab, session: row.session, since: old?.since ?? now, rung: !!old?.rung, reason: why });
    }
    if (!page.after) break;
    page = await deck.call({ type: "state.get", after: page.after });
  }
  const previous = blocked;
  // Both waits and names fit in their own 64 KiB values.
  blocked = next.filter(w => titles.has(w.session) && !home.has(w.session)).slice(0, 128);
  for (const w of previous) {
    if (w.rung && !blocked.some(b => b.tab === w.tab)) await deck.bar.remove(w.tab, { session: w.session }).catch(quiet);
  }
  const rows = new Map();
  for (const w of blocked) {
    const title = Array.from(String(titles.get(w.session))).slice(0, 80).join("");
    rows.set(w.session, { title, question: w.reason === "question" });
    if (w.rung ? !restore : now - w.since < 300_000) continue;
    const text = `Tab ${w.tab} blocked (${w.reason}) for 5m`;
    await deck.bar.set({ id: w.tab, text, tone: "warning", on: { session: w.session } }).catch(quiet);
    if (w.rung) continue; // restore the bar on a new run, never repeat its notice
    w.rung = true;
    await deck.call({ type: "notice.post", title: text, kind: "waiting", session: w.session }).catch(quiet);
  }
  await deck.store.set({ waits: blocked, rows: [...rows.values()] });
}

await refresh(Date.now(), undefined, undefined, true);
deck.on("tab.changed", e => refresh(e.at, e.tab, e.waits_for).catch(quiet));
deck.on("tab.exited", e => refresh(e.at).catch(quiet));
deck.on("missed", () => refresh(Date.now()).catch(quiet));
deck.on("core.tick", ({ at }) => {
  if (blocked.some(w => !w.rung && at - w.since >= 300_000)) return refresh(at).catch(quiet);
});

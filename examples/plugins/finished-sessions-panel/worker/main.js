// A pane can send just an action id. Bind each slot once, so an old click never jumps to a new session.
/** @typedef {Awaited<ReturnType<typeof deck.state>>['sessions'][number]} Session */
/** @typedef {Session['session']} Id */
/** @type {Id[]} */
const slots = [];
const saved = await deck.store.get("latest");
/** @type {Id[]} */
let latest = Array.isArray(saved.latest) ? saved.latest : [];
/** @type {Set<Id>} */
let visible = new Set();
let revision = 0;

/** @param {Id} [remove] */
async function refresh(remove) {
  const reading = ++revision;
  const waiting = [], finished = [], home = new Set();
  let page = await deck.state();
  for (;;) {
    for (const row of page.sessions) {
      if (row.mark === "waiting" || row.mark === "question") waiting.push(row);
      else if (row.session !== remove && row.unseen && row.mark === "unseen") finished.push(row);
    }
    for (const agent of page.agents) if (agent.role === "atlas") home.add(agent.session);
    if (!page.after) break;
    page = await deck.call({ type: "state.get", after: page.after });
  }
  if (reading !== revision) return;
  const order = new Set([...latest, ...finished.map(row => row.session)]);
  const byId = new Map(finished.map(row => [row.session, row]));
  latest = [...order].filter(id => byId.has(id) && !home.has(id)).slice(0, 64);
  const rows = [...waiting.filter(row => !home.has(row.session)), ...latest.map(id => byId.get(id))].slice(0, 64);
  visible = new Set();
  const sessions = [];
  for (const row of rows) {
    if (!row || visible.has(row.session)) continue;
    visible.add(row.session);
    if (slots.length < 32 && !slots.includes(row.session)) slots.push(row.session);
    const index = slots.indexOf(row.session);
    sessions.push({ title: Array.from(row.title).slice(0, 120).join("") || `Session ${row.session}`,
      waiting: row.mark !== "unseen", jump: index < 0 ? null : `jump-${index + 1}` });
  }
  await deck.store.set({ sessions, latest });
}

/** @param {Id} [session] */
async function jump(session) {
  if (!session || (!visible.has(session) && latest[0] !== session)) return;
  try {
    await deck.call({ type: "session.focus", session });
    await refresh(session);
  } catch (error) {
    await deck.toast(String(error)).catch(deck.log);
  }
}

for (let i = 0; i < 32; i++) {
  deck.action({ id: `jump-${i + 1}`, title: `Go to listed session ${i + 1}`, handler: () => jump(slots[i]) });
}
deck.action("jump_latest", () => jump(latest[0]));
deck.on("turn.finished", ({ session }) => {
  if (session) latest = [session, ...latest.slice(0, 64)];
  return refresh().catch(deck.log);
});
deck.on("session.focused", e => refresh(e.session).catch(deck.log));
deck.on("session.closed", e => refresh(e.session).catch(deck.log));
deck.on("tab.changed", () => refresh().catch(deck.log));
deck.on("missed", () => refresh().catch(deck.log));
await refresh();

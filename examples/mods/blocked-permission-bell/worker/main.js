// Rings the bell once for a tab that has waited for the user for 5 minutes, and keeps a hint bar until
// it goes on. Needs display (bar.set, notify_post) and read_state (its events).

const PATIENCE = 300; // seconds
const BLOCKED = new Set(["waiting", "permission", "question", "auth"]);

const blocked = new Map(); // by tab: { since, session, reason, rung }

/** A notice too many is refused (one per mod in 5 seconds). That is no error of this mod's: three of those turn it off. */
const quietly = (sent) => sent.catch((error) => deck.log(error.message));

const bar = (tab) => `blocked_${tab}`;

function ring(tab, one, now) {
  if (one.rung || now - one.since < PATIENCE) return;
  one.rung = true;
  const text = `Tab ${tab} blocked (${one.reason || "permission"}) for ${Math.floor((now - one.since) / 60)}m`;
  quietly(deck.bar.set({ session_id: one.session, bar_id: bar(tab), text, tone: "waiting" }));
  quietly(deck.call({ type: "notify_post", title: text, kind: "waiting", session_id: one.session }));
}

function clear(tab) {
  const one = blocked.get(tab);
  blocked.delete(tab);
  if (one?.rung) quietly(deck.bar.remove(bar(tab), one.session));
}

deck.on("tab.status_changed", ({ tab_id, session_id = 0, to, reason, ts_unix }) => {
  if (!tab_id || !ts_unix) return;
  if (!BLOCKED.has(to)) return clear(tab_id);
  const one = blocked.get(tab_id) ?? { since: ts_unix, session: session_id, reason: "", rung: false };
  one.reason = reason || one.reason;
  blocked.set(tab_id, one);
  ring(tab_id, one, ts_unix);
});

deck.on("core.tick", ({ ts_unix }) => {
  for (const [tab, one] of blocked) ring(tab, one, ts_unix);
});

deck.on("tab.exited", ({ tab_id }) => clear(tab_id));

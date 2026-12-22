// Keeps the sessions that finished a turn since the user last looked at them, newest first, publishes
// them as a panel of buttons, and shows the one that is clicked. Needs display (the panel), read_state
// (its events and the sessions' names) and focus (focus_session).
//
// A pane's click comes here as an action too: ui/main.js runs `jump_<session>`.

const PANEL = "finished_sessions";
const SHOWN = 16; // as many buttons as a panel can have

let finished = []; // { session, title }

/** What Deckhand refuses is logged. Thrown, it would count as this mod's error: three of those turn it off. */
const quietly = (sent) => sent.catch((error) => deck.log(error.message));

function publish() {
  if (finished.length === 0) return quietly(deck.panel.remove(PANEL, 0));
  const buttons = finished.slice(0, SHOWN).map(({ session, title }) => ({ action_id: `jump_${session}`, label: title, tone: "accent" }));
  return quietly(deck.panel.set({ session_id: 0, panel_id: PANEL, kind: "buttons", title: "Finished Sessions", buttons }));
}

function forget(session) {
  if (!finished.some((one) => one.session === session)) return;
  finished = finished.filter((one) => one.session !== session);
  publish();
}

async function jump(session) {
  await quietly(deck.call({ type: "focus_session", session }));
  forget(session);
}

deck.on("turn.finished", async ({ session_id: session }) => {
  if (!session) return;
  const one = { session, title: `Session #${session}` };
  finished = [one, ...finished.filter((other) => other.session !== session)];
  const state = await quietly(deck.state());
  one.title = state?.open_sessions?.find(({ id }) => id === session)?.title || one.title;
  if (finished.includes(one)) publish(); // it may have been looked at meanwhile
});
deck.on("session.focused", ({ session_id }) => forget(session_id));
deck.on("session.closed", ({ session_id }) => forget(session_id));

deck.on("mod.action", ({ action_id }) => {
  const [, session] = /^jump_(\d+)$/.exec(action_id) ?? [];
  if (session) return jump(Number(session));
});
deck.action("jump_latest", () => {
  if (finished.length > 0) return jump(finished[0].session);
});

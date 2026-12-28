deck.action("next", async () => {
  // Focus is enough. Don't read the desk or send session details to the panes.
  let last;
  try {
    const { session } = await deck.call({ type: "session.next_needing_you" });
    last = session ? "Focused" : "Nothing waiting";
  } catch {
    last = "Focus unavailable";
  }
  await deck.store.set({ last });
});

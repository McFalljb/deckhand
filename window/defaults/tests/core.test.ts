// The test core of the panels keeps what lib/store.d.ts promises them.

import { expect, test } from "bun:test";
import { standIn } from "./core";

test("a panel sees the views and sends commands, as the window's user, and never sees a question", async () => {
  const { core, store, deckhand, settle } = await standIn({ views: { docs: {} } });
  expect(store.getState().views).toMatchObject({ docs: {}, client: { caller: { kind: "user_here" } } });
  core.asksFirst("holder.restart", "3 sessions.");
  let ended: any;
  deckhand.command({ type: "holder.restart" }).then((it: any) => (ended = it));
  await settle();
  expect([ended, core.did.length, core.asks().length, "confirmations" in store.getState().views]).toEqual([undefined, 0, 1, false]);
  core.userAnswersAll(true);
  await settle();
  expect([ended, core.did.length]).toEqual([{ end: "ok", reply: {} }, 1]);
});

test("what can't be fails the test: a view, a command, and one that is Deckhand's own prompt's to send", async () => {
  const sends = async (command: object) => {
    const { deckhand, settle } = await standIn({ views: { docs: {} } });
    void deckhand.command(command);
    return settle();
  };
  await expect(sends({ type: "tab.close", tabs: "tab_1" })).rejects.toThrow("bad_arguments");
  await expect(sends({ type: "close_tab", tab_id: 1 })).rejects.toThrow("not_allowed");
  await expect(sends({ type: "confirm.accept", ask: "ask_1", token: "x" })).rejects.toThrow("may not send confirm.accept");
  const { core, deckhand, settle } = await standIn({ views: { docs: {} } });
  expect([await deckhand.command({ type: "holder.replace", stop: true }), core.did.length]).toEqual([{ end: "not_run", why: "not_allowed" }, 0]);
  await expect(settle()).rejects.toThrow("may not send holder.replace");
  core.show({ docs: { doc_1: { title: "a" } } } as any);
  await expect(settle()).rejects.toThrow("title");
});

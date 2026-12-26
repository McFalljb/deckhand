// Atlas's memory. (What draws them: jobs.ts.)
import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import { all } from "./load";
import { Atlas, atlas, begin, cancel, choose, control, CORE, cx, end, everything, hold, last, named, notes, offers, open, page, panel, press, read, rig, row, rows, sent, settle, slice, store, submit, take, texts, toasts } from "./jobs";
beforeEach(begin);
afterEach(end);

describe("Memory", () => {
  test("notes with their project, and what can be done with one", async () => {
    await atlas("memory");
    expect(texts()).toEqual(expect.arrayContaining(["Indexing", "Preference · Every project", "Lesson · deckhand"]));
    await row("Wants clang");
    await press("note-lock");
    await press("note-move");
    await press("note-forget");
    await press("note-archive");
    const one = { type: "memory_curate", id: "mem_2", version: 5 };
    expect(take()).toEqual([{ ...one, op: "lock" }, { ...one, op: "move", to: "user" }, { ...one, op: "forget" }, { ...one, op: "archive" }]);
    slice("atlas", { memory: { recent: [{ id: "mem_2", version: 6, tier: "recall", kind: "lesson", title: "Wants clang", locked: true }] } });
    expect(["note-edit", "note-forget", "note-move"].map((id) => last(control(id), "disabled"))).toEqual([true, true, true]);
    await press("note-lock");
    expect(take()).toEqual([{ ...one, version: 6, op: "unlock" }]);
  });

  test("an edit keeps its draft on a refresh, and does not write over another's", async () => {
    await atlas("memory");
    await row("Small commits");
    await press("note-edit");
    expect(named("CodeEditor").map((one) => [one.args[0] === panel.pages.memory.text, one.args[0].args[0]])).toEqual([[true, "markdown"]]);
    panel.pages.memory.text.set_value("Very small commits.");
    slice("atlas", { unread: 9 });
    expect(panel.pages.memory.text.value()).toBe("Very small commits.");
    await press("note-save");
    expect(take()).toEqual([{ type: "memory_write", op: "update", id: "mem_1", version: 2, text: "Very small commits." }]);
    await press("note-edit");
    const { memory } = store.getState().atlas;
    slice("atlas", { memory: { ...memory, recent: [{ ...memory.recent[0], version: 3 }] } });
    expect(last(control("note-save"), "disabled")).toBe(true);
    await press("note-cancel");
    slice("atlas", { memory: { ...memory, recent: [{ ...memory.recent[0], body: "Token [REDACTED JWT]" }] } });
    expect(last(control("note-edit"), "disabled")).toBe(true);
  });

  test("a save that is answered late ends its own edit, and no more than was saved", async () => {
    await atlas("memory");
    const { memory } = panel.pages;
    const answer = hold("memory_write");
    const edit = async (title: string, text: string) => (await row(title), await press("note-edit"), memory.text.set_value(text));
    await edit("Small commits", "Smaller.");
    await press("note-save");
    await press("note-cancel");
    await edit("Wants clang", "Wants gcc.");
    await answer(0, { id: "mem_1", version: 3 });
    expect([memory.edited?.id, memory.text.value()]).toEqual(["mem_2", "Wants gcc."]);
    // the same note, left and begun again
    await press("note-save");
    await press("note-cancel");
    await press("note-edit");
    await answer(1, { id: "mem_2", version: 6 });
    expect(memory.edited?.id).toBe("mem_2");
    // typed on: the rest is an edit of what was saved
    memory.text.set_value("Wants zig.");
    await press("note-save");
    memory.text.set_value("Wants zig cc.");
    await answer(2, { id: "mem_2", version: 7 });
    expect([memory.edited, memory.text.value()]).toEqual([{ id: "mem_2", version: 7, text: "Wants zig." }, "Wants zig cc."]);
    const { recent } = store.getState().atlas.memory;
    slice("atlas", { memory: { recent: [recent[0], { ...recent[1], version: 7, body: "Wants zig." }] } });
    await press("note-save");
    await answer(3, { id: "mem_2", version: 8 });
    expect([memory.edited, everything.filter((one) => one.type === "memory_write").map((one) => one.version)]).toEqual([null, [2, 5, 5, 7]]);
  });

  test("what a search is kept to is a kind the core knows, and the notes' own kind is not sent", async () => {
    const [, rule] = read(`${CORE}memory_index.odin`).match(/^memory_search_apply ::[\s\S]*?\n\tif (c\.kind .*)\{/m)!;
    const known = [...rule.matchAll(/c\.kind != "(\w*)"/g)].map(([, kind]) => kind);
    expect(known).toContain("transcript");
    rig.answers = { memory_search: { total: 0, hits: [] } };
    await atlas("memory");
    const { memory } = panel.pages;
    memory.search.set_value("clang");
    const select = (label: string) => named("Select").find((one) => last(one, "label") === label)!;
    for (const kind of select("Kind").args[0].args[0]) {
      memory.kind.set_value(kind);
      memory.search.emit("submit");
      await settle();
    }
    expect(new Set(take().map((one) => one.kind))).toEqual(new Set([undefined]));
    const within = select("Search in");
    expect(within.args[0].args[0].filter((kind: string) => !known.includes(kind))).toEqual([]);
    expect(within.args[0].args[0].length).toBe(known.length);
    for (const kind of known) {
      within.args[0].set_value(kind);
      last(within, "on_change")(kind, cx); // it is searched already: the choice asks again
      await settle();
    }
    expect(take().map((one) => one.kind ?? "")).toEqual(known);
  });

  test("what was found within one kind is not shown for the same words within another", async () => {
    rig.answers = { memory_search: ({ kind = "all" }: any) => ({ total: 1, hits: [{ id: kind, kind: "skill", title: `Of ${kind}`, excerpt: "…" }] }) };
    await atlas("memory");
    const { memory } = panel.pages;
    const within = async (kind: string) => {
      const select = named("Select", memory.within)[0];
      memory.within.set_value(kind);
      last(select, "on_change")(kind, cx);
      await settle();
    };
    memory.search.set_value("clang");
    await within("skill");
    await press("memory-find");
    expect([take(), rows().includes("Of skill")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30, kind: "skill" }], true]);
    await press("memory-clear");
    memory.search.set_value("clang");
    expect([memory.within.value(), rows().includes("Of skill")]).toEqual(["", false]);
    await press("memory-find"); // it is offered: nothing is found for these words yet
    expect([take(), rows().includes("Of all"), rows().includes("Of skill")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30 }], true, false]);

    // same kind ("") across clear: cache invalidation alone clears results and offers a fresh search
    await press("memory-clear");
    memory.search.set_value("clang");
    expect([memory.within.value(), rows().includes("Of all"), !!control("memory-find")]).toEqual(["", false, true]);
    await press("memory-find");
    expect([take(), rows().includes("Of all")]).toEqual([[{ type: "memory_search", query: "clang", limit: 30 }], true]);

    // the kind chosen while other words were there
    memory.search.set_value("gcc");
    await within("skill");
    memory.search.set_value("clang");
    expect([take(), rows().includes("Of all"), !!control("memory-find")]).toEqual([[], false, true]);

    // cleared before it was answered (ok or refused): the stale reply is ignored and leaves no toast
    const answer = hold("memory_search");
    await press("memory-find");
    await press("memory-clear");
    memory.search.set_value("clang");
    await answer(0, { hits: [{ id: "late", kind: "skill", title: "Of before", excerpt: "…" }] });
    expect([rows().includes("Of before"), !!control("memory-find")]).toEqual([false, true]);
    const refused = hold("memory_search");
    await press("memory-find");
    await press("memory-clear");
    memory.search.set_value("clang");
    await press("memory-find");
    const beforeToasts = toasts.length;
    await refused(0, { ok: false, error: "stale failure" });
    expect([toasts.length, memory.asked]).toEqual([beforeToasts, { query: "clang", kind: "" }]);
    await refused(1, { hits: [{ id: "fresh", kind: "memory", title: "Fresh hit", excerpt: "…" }] });
    expect(rows().includes("Fresh hit")).toBe(true);
  });

  test("a search, a page and a hit that are answered late are not taken for the last one", async () => {
    await atlas("memory");
    const { memory } = panel.pages;
    const found = hold("memory_search");
    memory.search.set_value("clang");
    memory.search.emit("submit");
    memory.within.set_value("skill");
    memory.search.emit("submit");
    const hit = (id: string) => ({ id, kind: "skill", title: id, excerpt: id });
    await found(1, { hits: [hit("new"), hit("newer")] });
    await found(0, { hits: [hit("old")] });
    expect(rows()).toEqual(expect.arrayContaining(["new", "newer"]));
    expect(rows()).not.toContain("old");
    const opened = hold("memory_open");
    await row("new");
    await press("hit-open");
    await row("newer");
    await press("hit-open");
    await opened(1, { id: "newer", content: "All of newer" });
    await opened(0, { id: "new", content: "All of new" });
    expect(texts()).toContain("All of newer");
    await press("memory-clear");
    const page = hold("memory_list");
    await press("memory-more");
    await row("Small commits");
    await press("note-archive"); // what was read is old from here on
    await page(0, { items: [{ id: "mem_9", tier: "recall", kind: "fact", title: "Archived since" }] });
    expect(rows()).not.toContain("Archived since");
  });

  test("the search filters the notes, and asks the core for the conversations", async () => {
    rig.answers = { memory_search: { total: 1, hits: [{ id: "h1", kind: "transcript", title: "Fixing clang", excerpt: "…clang first…", project: "deckhand", date: "2025-12-01" }] }, memory_open: { id: "h1", content: "All of it" } };
    await atlas("memory");
    const { search } = panel.pages.memory;
    search.set_value("clang");
    expect(rows()).toEqual(["About Atlas’s memory", "Wants clang"]);
    search.emit("submit");
    await settle();
    expect(take()).toEqual([{ type: "memory_search", query: "clang", limit: 30 }]);
    await row("Fixing clang");
    await press("hit-open");
    expect([take(), texts().includes("All of it")]).toEqual([[{ type: "memory_open", id: "h1" }], true]);
    search.set_value("clang x"); // other words: those hits are not theirs
    expect(rows()).not.toContain("Fixing clang");
    await press("memory-clear");
    await choose("memory-tier", 1);
    expect(rows()).toEqual(["About Atlas’s memory", "Small commits"]);
  });

  test("switches, a new note, more notes and the index", async () => {
    rig.answers = { memory_list: { items: [{ id: "mem_3", version: 1, tier: "recall", kind: "fact", title: "A third" }], has_more: false } };
    await atlas("memory");
    await choose("memory-learns", false);
    await choose("memory-recall", true);
    expect([last(control("memory-remember"), "disabled"), last(control("memory-rebuild"), "disabled")]).toEqual([true, true]);
    panel.pages.memory.remember.set_value("Tea, not coffee");
    await press("memory-more");
    expect([rows().includes("A third"), control("memory-more")]).toEqual([true, undefined]);
    await press("memory-remember");
    slice("atlas", { memory_indexing: false });
    await press("memory-rebuild");
    expect(take()).toEqual([{ type: "set_atlas_learns", on: false }, { type: "set_prompt_recall", on: true }, { type: "memory_list", after: "pos:2" }, { type: "remember", text: "Tea, not coffee" }, { type: "memory_rebuild", async: true }]);
    expect(panel.pages.memory.remember.value()).toBe("");
  });

  test("timelines: all of them, one, into a block, and a summary forgotten", async () => {
    rig.answers = {
      memory_timeline: ({ pending_only, scope }: any) => (pending_only ? { total_pending: 2, scopes: [{ scope: "/w", project_id: 1, pending_count: 2, label: "deckhand" }] } : { scope: scope ?? "/w", lines: [{ lo: 0, hi: 3, width: 4, kind: "summary", text: "Four things" }, { lo: 4, hi: 4, width: 1, kind: "entry", text: "One" }] }),
    };
    await atlas("memory");
    await press("timelines-list");
    expect(control("timeline-7")).toBeUndefined(); // another machine's
    await press("timeline-1");
    expect(control("timeline-zoom-4")).toBeUndefined();
    await press("timeline-zoom-0");
    await press("timeline-forget-0");
    const zoomed = { type: "memory_timeline", scope: "/w", block: "0-3" };
    expect(take()).toEqual([{ type: "memory_timeline", pending_only: true }, { type: "memory_timeline", project_id: 1 }, zoomed, { type: "memory_forget_block", scope: "/w", lo: 0, width: 4 }, zoomed]);
  });
});

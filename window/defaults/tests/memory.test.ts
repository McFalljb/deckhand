// Atlas's memory page, on Deckhand's own engine (atlas_core.ts). The notes there are, and what is found, are this file's.
import { beforeEach, describe, expect, test } from "bun:test";
import type { MemoryHit, NoteOwner, NoteRow } from "../../../schema/v2/protocol.gen.js";
import { last, STATES } from "./load";
import { choose, control, controls, core, cx, draw, go, HASH, isOff, LATER, named, NOW, open, own, panel, press, refuse, row, rows, says, sent, settle, setUi, show, start, take, texts, toasts } from "./atlas_core";

const EVERYONE: NoteOwner = { kind: "everyone" }, SITE: NoteOwner = { kind: "project", project: "prj_2" };
const mine = (id: string, rev: number, text: string, more: Partial<NoteRow> = {}): NoteRow => ({ note: `note_${id}#0000000${rev}`, text, date: NOW, owner: EVERYONE, author: { kind: "user_here" }, pinned: false, locked: false, ...more });
const hitOf = ({ note, text, owner, owner_name, pinned, locked, date }: NoteRow): MemoryHit => ({ open: note, kind: "notes", title: text, snippet: text, date, owner, ...(owner_name && { owner_name }), pinned, locked });
const chat = (id: string, title: string, more: Partial<MemoryHit> = {}): MemoryHit => ({ open: `conv_${id}#3-4`, kind: "chats", title, snippet: "…clang first…", date: NOW, harness: "claude", project: "prj_1", turns: 12, failed_calls: 1, ...more });

/** The notes that there are. */
let notes: NoteRow[] = [];
const FIRST = [mine("a", 1, "Small commits"), mine("b", 5, "Wants clang", { owner: SITE, owner_name: "website", chats: ["conv_7"], error: "ld: not found" })];
const put = (...now: NoteRow[]) => (notes = now, news());
let changes = 20;
/** The core tells that a note was changed. */
const news = () => show({ atlas: { last_change: `chg_${++changes}` } });
const holds = () => {
  core.on("memory.search", ({ only }) => ({ hits: only === "notes" ? notes.map(hitOf) : [] }));
  core.on("memory.open", ({ what }) => {
    const note = notes.find((one) => one.note.split("#")[0] === what.split("#")[0]);
    return note ? { what, title: note.text, text: note.text, date: note.date, note } : refuse("not_found");
  });
};
/** What was asked of this kind since the last look, without the type. */
const asked = (type: string) => sent.splice(0).filter((one) => one.type === type).map(({ type, ...args }) => args);
const memory = () => panel.pages.memory;
/** The user chooses in a list of choices. */
async function select(state: any, value: string) {
  state.set_value(value);
  expect(state.value()).toBe(value); // it is offered
  last(named("Select", state)[0], "on_change")(value, cx);
  await settle();
}
const flip = async (id: string, on: boolean) => (last(control(id), "on_change")(on, cx), settle());
const words = (text: string) => memory().search.set_value(text);
const enter = async () => (memory().search.fire("submit"), settle());
const finish = async (type: any, at: number, reply: any) => (core.finish(core.runningAll(type)[at], reply), settle());
const draft = () => named("CodeEditor")[0]?.args[0];
const ABOUT = "About Atlas’s memory";

beforeEach(async () => {
  notes = FIRST;
  await open("memory");
  holds();
  await news();
  sent.length = 0;
});

describe("Memory", () => {
  test("notes with their project, and what can be done with one", async () => {
    expect([rows(), texts().filter((text) => text.startsWith("Every project ·") || text.startsWith("website ·")).length]).toEqual([[ABOUT, "Small commits", "Wants clang"], 2]);
    await row("Wants clang");
    expect(texts()).toEqual(expect.arrayContaining(["website", "You", "ld: not found", "note_b#00000005"]));
    const note = "note_b#00000005";
    core.on("memory.pin", ({ pinned }) => (put(FIRST[0], mine("b", 6, "Wants clang", { pinned })), { note: "note_b#00000006", owner: EVERYONE, change: "chg_90" }));
    core.on("memory.lock", ({ locked }) => (put(FIRST[0], mine("b", 7, "Wants clang", { pinned: true, locked })), { note: "note_b#00000007", owner: EVERYONE, change: "chg_91" }));
    await press("note-pin");
    await press("note-lock"); // each says the note as it is by then
    expect([take(), last(control("note-pin"), "label"), last(control("note-lock"), "label"), texts().includes("Pinned"), texts().includes("Locked")]).toEqual([[{ type: "memory.pin", note, pinned: true }, { type: "memory.lock", note: "note_b#00000006", locked: true }], "Unpin", "Unlock", true, true]);
    core.on("memory.forget", () => ({ note: "note_b", change: "chg_92", still_in: ["conv_7"], also: ["note_c#00000001", "note_d#00000001"] }));
    await press("note-forget");
    expect([take(), toasts, says("What stays: 1 chat where it was said, 2 other notes that say the same."), !!control("memory-learns")]).toEqual([[{ type: "memory.forget", what: "note_b#00000007" }], ["Forgotten. The Audit Log can undo it."], true, true]);
    core.on("ledger.undo", () => ({ undone: [], skipped: [], conflict: { target: "note_b", before: HASH, by_agent: HASH, now: HASH, why: "Atlas wrote it." } }));
    await press("memory-undo");
    expect([take(), toasts.at(-1), control("memory-undo")]).toEqual([[{ type: "ledger.undo", what: { kind: "change", change: "chg_92" } }], "note_b was changed since, so nothing was undone. Atlas wrote it.", undefined]);
  });

  test("a note goes to everyone, a project or a folder; one of nobody says so", async () => {
    await put(mine("a", 1, "Lost", { owner: { kind: "unknown" } }), FIRST[1]);
    expect(texts().some((text) => text.startsWith("Owner unknown ·"))).toBe(true);
    await row("Lost");
    expect([texts().includes("Owner unknown"), says("Nobody knows whose note this is"), isOff("note-move")]).toEqual([true, true, true]);
    core.on("memory.move", ({ owner }) => (notes = [mine("a", 2, "Lost", { owner })], { note: "note_a#00000002", owner, change: "chg_90" }));
    for (const [value, owner] of [["everyone", EVERYONE], ["prj_2", SITE], ["folder", { kind: "folder", folder: "/work" }]] as const) {
      await put(mine("a", 1, "Lost", { owner: { kind: "unknown" } }));
      await select(memory().to, value);
      own.folder = null;
      await press("note-move");
      if (value === "folder") {
        expect(take()).toEqual([]); // no folder was chosen
        own.folder = "/work";
        await press("note-move");
      }
      expect([take(), says("Nobody knows")]).toEqual([[{ type: "memory.move", note: "note_a#00000001", owner }], false]);
      if (value !== "folder") expect(isOff("note-move")).toBe(true); // it is there
    }
    expect(texts()).toContain("/work");
    // before the note is read again, it doesn't say the old owner's name of the new one
    await put(...FIRST);
    await row("Wants clang");
    core.on("memory.open", () => LATER);
    core.on("memory.move", ({ owner }) => ({ note: "note_b#00000006", owner, change: "chg_91" }));
    await select(memory().to, "prj_1");
    await press("note-move");
    expect(named("Badge")[0].args).toEqual(["deckhand"]);
  });

  test("an edit keeps its draft on a refresh, and does not write over another's", async () => {
    await row("Small commits");
    await press("note-edit");
    draft().set_value("Very small commits.");
    await show({ atlas: { unread: 9 } });
    await press("note-cancel");
    await press("note-edit");
    draft().set_value("Tiny commits.");
    await put(mine("a", 2, "Large commits"), FIRST[1]); // somebody else's
    expect([draft().value(), texts().includes("Large commits"), last(control("note-save"), "label")]).toEqual(["Tiny commits.", true, "Save over it"]);
    // and one that nobody has told of yet: it is refused, what is there now is shown, and the draft stays
    core.on("memory.note", () => refuse("stale", "No longer so."));
    notes = [mine("a", 3, "Huge commits")];
    await press("note-save");
    expect([take(), draft().value(), texts().includes("Huge commits"), toasts]).toEqual([[{ type: "memory.note", text: "Tiny commits.", replace: "note_a#00000002" }], "Tiny commits.", true, ["No longer so."]]);
    core.on("memory.note", ({ text }) => (notes = [mine("a", 4, text)], { note: "note_a#00000004", owner: EVERYONE, change: "chg_90" }));
    await press("note-save");
    expect([take(), draft(), texts().includes("Tiny commits.")]).toEqual([[{ type: "memory.note", text: "Tiny commits.", replace: "note_a#00000003" }], undefined, true]);
    // what is shown is without its secret: that is not written back
    await put(mine("a", 5, `Token ${"[REDA" + "CTED JWT]"}`));
    expect(isOff("note-edit")).toBe(true);
    // one that is gone can't be saved, and its draft can still be read
    await put(mine("a", 6, "Again"));
    await press("note-edit");
    draft().set_value("Half a thought");
    await put();
    expect([says("not there any more"), draft().value(), isOff("note-save"), isOff("note-cancel")]).toEqual([true, "Half a thought", true, false]);
  });

  test("a save that is answered late ends its own edit, and no more than was saved", async () => {
    core.on("memory.note", () => LATER);
    const edit = async (title: string, text: string) => (await row(title), await press("note-edit"), draft().set_value(text));
    await edit("Small commits", "Smaller.");
    await press("note-save");
    expect(isOff("note-save")).toBe(true);
    await edit("Wants clang", "Wants gcc."); // another note has a draft of its own
    await finish("memory.note", 0, { note: "note_a#00000002", owner: EVERYONE, change: "chg_90" });
    expect([draft().value(), texts().includes("Wants clang")]).toEqual(["Wants gcc.", true]);
    await row("Small commits");
    expect(draft()).toBeUndefined();
    await row("Wants clang");
    expect(draft().value()).toBe("Wants gcc.");
    // the same note, left and begun again
    await press("note-save");
    await press("note-cancel");
    await press("note-edit");
    draft().set_value("Wants tcc.");
    notes = [FIRST[0], mine("b", 6, "Wants gcc.")];
    await finish("memory.note", 0, { note: "note_b#00000006", owner: EVERYONE, change: "chg_91" });
    expect([draft().value(), last(control("note-save"), "label")]).toEqual(["Wants tcc.", "Save over it"]);
    // typed on: the rest is an edit of what was saved
    await press("note-save");
    draft().set_value("Wants tcc and zig.");
    notes = [FIRST[0], mine("b", 7, "Wants tcc.")];
    await finish("memory.note", 0, { note: "note_b#00000007", owner: EVERYONE, change: "chg_92" });
    expect([draft().value(), last(control("note-save"), "label")]).toEqual(["Wants tcc and zig.", "Save"]);
    sent.length = 0;
    await press("note-save");
    expect(take()).toEqual([{ type: "memory.note", text: "Wants tcc and zig.", replace: "note_b#00000007" }]);
  });

  test("what a search is kept to is a kind the core knows, and the notes' own kind is not sent", async () => {
    words("clang");
    await enter();
    expect(asked("memory.search")).toEqual([{ words: "clang", limit: 30 }]);
    for (const { value } of memory().within.options.slice(1)) {
      await select(memory().within, value); // (the engine refuses a kind that it doesn't know)
      expect(asked("memory.search")).toEqual([{ words: "clang", only: value, limit: 30 }]);
    }
    expect(memory().within.options.map((one: any) => one.value)).toEqual(["", "chats", "notes", "skills"]);
    await select(memory().within, "");
    sent.length = 0;
    await select(memory().project, "prj_2");
    await select(memory().harness, "claude");
    expect(asked("memory.search")).toEqual([{ words: "clang", project: "prj_2", limit: 30 }, { words: "clang", project: "prj_2", harness: "claude", limit: 30 }]);
    // without words it lists, the newest first
    await press("memory-clear");
    await select(memory().within, "chats");
    expect(asked("memory.search")).toEqual([{ only: "chats", limit: 30 }]);
    await select(memory().within, "");
    expect([asked("memory.search"), rows()]).toEqual([[], [ABOUT, "Small commits", "Wants clang"]]);
  });

  test("what was found within one kind is not shown for the same words within another", async () => {
    core.on("memory.search", ({ only = "all" }: any) => ({ hits: [chat("1", `Of ${only}`)] }));
    words("clang");
    await select(memory().within, "skills");
    expect(asked("memory.search")).toEqual([]); // these words nobody has searched for yet
    await press("memory-find");
    expect(rows()).toContain("Of skills");
    expect(says("1 result in skills")).toBe(true);
    await press("memory-clear");
    words("clang");
    expect([memory().within.value(), rows().includes("Of skills"), !!control("memory-find")]).toEqual(["", false, true]);
    await press("memory-find");
    expect([rows().includes("Of all"), rows().includes("Of skills")]).toEqual([true, false]);
    // cleared before it was answered, also with a refusal: nothing of that is shown
    core.on("memory.search", () => LATER);
    await press("memory-clear");
    words("clang");
    await press("memory-find");
    await press("memory-clear");
    words("clang");
    await finish("memory.search", 0, { hits: [chat("2", "Of before")] });
    expect([rows().includes("Of before"), !!control("memory-find")]).toEqual([false, true]);
    await press("memory-find");
    await press("memory-clear");
    words("clang");
    await press("memory-find");
    await finish("memory.search", 0, refuse("busy", "Stale failure"));
    expect([says("Stale failure"), toasts, texts().includes("Searching…")]).toEqual([false, [], true]);
    await finish("memory.search", 0, { hits: [chat("3", "Fresh hit")], nowhere: ["clnag"], indexed: 420 });
    expect([rows().includes("Fresh hit"), says("still indexing: 42 % is searched"), says("Found nowhere: clnag")]).toEqual([true, true, true]);
  });

  test("a search, a page and a hit that are answered late are not taken for the last one", async () => {
    core.on("memory.search", () => LATER);
    words("clang");
    await enter();
    await select(memory().within, "chats");
    await finish("memory.search", 1, { hits: [chat("1", "new"), chat("2", "newer")] });
    await finish("memory.search", 0, { hits: [chat("3", "old")] });
    expect(rows()).toEqual([ABOUT, "new", "newer"]);
    core.on("memory.open", () => LATER);
    await row("new");
    await press("hit-open");
    await row("newer");
    await press("hit-open");
    const said = (text: string) => ({ what: "conv_1#3-4", title: "", text, date: NOW }) as any;
    await finish("memory.open", 1, said("All of newer"));
    await finish("memory.open", 0, said("All of new"));
    expect([texts().includes("All of newer"), texts().includes("All of new")]).toEqual([true, false]);
    // a page of notes as they were before a change
    await press("memory-clear");
    core.on("memory.search", ({ after }) => (after ? LATER : { hits: notes.map(hitOf), after: "p2" }));
    await news();
    await press("memory-more");
    expect(isOff("memory-more")).toBe(true);
    await news();
    await finish("memory.search", 0, { hits: [hitOf(mine("c", 1, "Forgotten since"))] });
    expect([rows(), isOff("memory-more")]).toEqual([[ABOUT, "Small commits", "Wants clang"], false]);
  });

  test("the search filters the notes, and asks the core for the conversations", async () => {
    words("clang");
    expect([rows(), asked("memory.search")]).toEqual([[ABOUT, "Wants clang"], []]);
    core.on("memory.search", ({ after }) => ({ hits: [after ? chat("2", "More of it") : chat("1", "Fixing clang")], ...(!after && { after: "p2" }) }));
    await enter();
    expect([rows(), says("1+ results in all sources"), says("Chat · Claude Code · deckhand · 12 turns · 1 failed call")]).toEqual([[ABOUT, "Fixing clang"], true, true]);
    await press("memory-more");
    expect([asked("memory.search"), rows()]).toEqual([[{ words: "clang", limit: 30 }, { words: "clang", limit: 30, after: "p2" }], [ABOUT, "Fixing clang", "More of it"]]);
    // around the place, on from there, all of it, and one of its turns
    core.on("memory.open", ({ what, after }) => ({ what, title: "Fixing clang", text: after ? "And then" : `All of ${what}`, date: NOW, ...(!after && { after: "o2" }), ...(!what.includes("#") && { turns: [{ turn: 1, speaker: "user", first_line: "Why?" }] }) }));
    await row("Fixing clang");
    expect(texts()).toContain("…clang first…");
    await press("hit-open");
    await press("hit-more");
    expect([texts().includes("All of conv_1#3-4\nAnd then"), control("hit-more")]).toEqual([true, undefined]);
    await press("hit-all");
    expect(texts()).toContain("User: Why?");
    await press("hit-turn-1");
    expect(asked("memory.open")).toEqual([{ what: "conv_1#3-4" }, { what: "conv_1#3-4", after: "o2" }, { what: "conv_1" }, { what: "conv_1#1-1" }]);
    words("clang x"); // other words: those hits are not theirs
    expect(rows()).toEqual([ABOUT]);
    // from a note to the chat that it came from
    holds();
    await press("memory-clear");
    await row("Wants clang");
    core.on("memory.open", ({ what }) => ({ what, title: "The linker", text: "It said so.", date: NOW }));
    await press("note-chat-0");
    expect([asked("memory.open").at(-1), texts().includes("It said so.")]).toEqual([{ what: "conv_7" }, true]);
  });

  test("switches, a new note, more notes and the index", async () => {
    core.on("memory.search", ({ after }) => ({ hits: after ? [hitOf(mine("c", 1, "A third"))] : notes.map(hitOf), ...(!after && { after: "p2" }) }));
    await news();
    await press("memory-more");
    expect([rows(), control("memory-more")]).toEqual([[ABOUT, "Small commits", "Wants clang", "A third"], undefined]);
    await flip("memory-learns", false);
    await flip("memory-link-prj_2", true);
    await choose("memory-days", 3);
    await press("memory-rebuild");
    await press("memory-rebuild-all");
    expect(take()).toEqual([
      { type: "memory.set_enabled", on: false }, { type: "memory.link_projects", project: "prj_1", other: "prj_2", linked: true }, { type: "memory.set_retention", days: 0 }, { type: "memory.rebuild" }, { type: "memory.rebuild", from_scratch: true },
    ]);
    await show({ atlas: { memory_indexing: true }, settings: { memory_on: false, memory_days: 7, memory_links: [{ project: "prj_2", other: "prj_1" }] } });
    expect([isOff("memory-rebuild"), isOff("memory-rebuild-all"), texts().includes("Indexing"), last(control("memory-learns"), "checked"), last(control("memory-link-prj_2"), "checked"), control("memory-days").args[1].at(last(control("memory-days"), "index"))]).toEqual([true, true, true, false, true, "7 days"]);
    // a new note: whose it is goes with it, one that is refused stays, and what was typed since does too
    expect(isOff("memory-remember")).toBe(true);
    const { remember, owner } = memory();
    remember.set_value(" Tea, not coffee ");
    core.on("memory.note", () => refuse("similar_exists", "Nearly the same is there."));
    await press("memory-remember");
    expect([take(), remember.value(), toasts]).toEqual([[{ type: "memory.note", text: "Tea, not coffee", owner: EVERYONE }], " Tea, not coffee ", ["Nearly the same is there."]]);
    remember.set_value("Tea");
    expect(control("memory-both")).toBeUndefined(); // that was said of another text
    remember.set_value("Tea, not coffee");
    await select(owner, "prj_2");
    expect(control("memory-both")).toBeUndefined(); // another owner is not covered by the refusal for everyone
    await select(owner, "everyone");
    core.on("memory.note", () => LATER);
    await press("memory-both");
    remember.set_value("And cake");
    await finish("memory.note", 0, { note: "note_n#00000001", owner: EVERYONE, change: "chg_90" });
    expect([take(), remember.value(), texts().includes("Remembered.")]).toEqual([[{ type: "memory.note", text: "Tea, not coffee", owner: EVERYONE, keep_both: true }], "And cake", true]);
    await press("memory-done");
    await select(owner, "folder");
    own.folder = "/work";
    core.on("memory.note", () => ({ note: "note_o#00000001", owner: { kind: "folder", folder: "/work" } }));
    await press("memory-remember");
    expect([take(), remember.value(), control("memory-undo")]).toEqual([[{ type: "memory.note", text: "And cake", owner: { kind: "folder", folder: "/work" } }], "", undefined]);
  });

  test("a change to a text that is nearly another's can be kept beside it, unless the note moved on", async () => {
    await row("Small commits");
    await press("note-edit");
    draft().set_value("Wants clang!");
    core.on("memory.note", ({ keep_both }) => (keep_both ? { note: "note_a#00000002", owner: EVERYONE, change: "chg_90" } : refuse("similar_exists", "In any words at all.")));
    await press("note-save");
    expect(control("note-both")).toBeDefined();
    // a newer revision arrives: Keep both disappears until Save over it is explicitly pressed against the new revision
    core.on("memory.open", () => ({ what: "note_a#00000002", title: "Moved on.", text: "Moved on.", date: NOW, note: mine("a", 2, "Moved on.") }));
    await news();
    expect([control("note-both"), last(control("note-save"), "label")]).toEqual([undefined, "Save over it"]);
    // Save over it returns similar_exists on revision 2: Keep both now appears and succeeds against revision 2
    await press("note-save");
    expect(control("note-both")).toBeDefined();
    await press("note-both");
    expect([take().at(-1), draft()]).toEqual([{ type: "memory.note", text: "Wants clang!", replace: "note_a#00000002", keep_both: true }, undefined]);
  });

  test("review guards: vanished owner blocks Remember, filter/tab changes drop late opens, and drafts stay visible offline or gone", async () => {
    // 1. Disappearing selected project (whether native Select clears value or keeps stale id) blocks Remember and never widens to everyone
    const { remember, owner } = memory();
    remember.set_value("Project secret");
    await select(owner, "prj_2");
    await core.show({ projects: { prj_1: { project: "prj_1", name: "deckhand", folder: "/code/deckhand", repository: true, temporary: false, mark: "quiet", unseen: false, missing: false, hidden: false } } });
    await news();
    expect(isOff("memory-remember")).toBe(true);
    memory().add(cx);
    await settle();
    expect(take()).toEqual([]);
    owner.set_value("");
    expect(isOff("memory-remember")).toBe(true);
    memory().add(cx);
    await settle();
    expect(take()).toEqual([]);

    // 2. Clearing filters / changing kind without submitting / leaving Memory drops an in-flight chat open
    core.on("memory.search", () => ({ hits: [chat("1", "Fixing clang")] }));
    words("clang");
    await enter();
    await row("Fixing clang");
    core.on("memory.open", () => LATER);
    await press("hit-open");
    words("other");
    await select(memory().within, "notes");
    await finish("memory.open", 0, { what: "conv_1#3-4", title: "Fixing clang", text: "Kind-changed body", date: NOW });
    expect(texts().includes("Kind-changed body")).toBe(false);
    await press("memory-clear");
    words("clang");
    await enter();
    await row("Fixing clang");
    core.on("memory.open", () => LATER);
    await press("hit-open");
    await press("memory-clear");
    await finish("memory.open", 0, { what: "conv_1#3-4", title: "Fixing clang", text: "Stale chat body", date: NOW });
    expect(texts().includes("Stale chat body")).toBe(false);

    // 3. Leaving Memory drops an in-flight chat open too
    words("clang");
    await enter();
    await row("Fixing clang");
    core.on("memory.open", () => LATER);
    await press("hit-open");
    await go("log");
    await finish("memory.open", 0, { what: "conv_1#3-4", title: "Fixing clang", text: "Left tab body", date: NOW });
    await go("memory");
    expect(texts().includes("Left tab body")).toBe(false);

    // 4. Returning to an edited note while offline or after open refusal/not_found still shows the draft
    holds();
    await press("memory-clear");
    await news();
    await row("Small commits");
    await press("note-edit");
    draft().set_value("Unsaved thoughts");
    await row(ABOUT);
    setUi({ core: { state: "reconnecting" } });
    await settle();
    await row("Small commits");
    expect([draft()?.value(), control("note-cancel")]).toEqual(["Unsaved thoughts", expect.anything()]);
    setUi({ core: { state: "connected" } });
    await settle();
    core.on("memory.open", () => refuse("not_found", "Gone."));
    await row("Small commits");
    expect([says("This note is not there any more."), draft()?.value()]).toEqual([true, "Unsaved thoughts"]);
    await press("note-cancel");
    expect(draft()).toBeUndefined();
  });

  test("not read, not readable, and nothing there are three things", async () => {
    const list = () => ["Not read yet", "No notes yet.", "No note matches."].filter((text) => named("ListDetailShell")[0].calls.some(({ name, args }) => name === "row" && JSON.stringify(args[0].drawn, (_, one) => one?.drawn ?? one).includes(text)));
    await start({ core: { state: "offline" }, atlas_open: true, atlas_tab: "memory" }, { settings: undefined, atlas: undefined });
    expect([list(), isOff("memory-learns"), control("memory-days"), texts().filter((text) => text === "Not read yet").length]).toEqual([["Not read yet"], true, undefined, 5]);
    await open("memory");
    expect(list()).toEqual(["No notes yet."]);
    words("x");
    expect(list()).toEqual(["No note matches."]);
    words("");
    holds();
    await news();
    core.on("memory.search", () => refuse("internal", "It broke."));
    core.on("memory.open", () => refuse("internal", "It broke, too."));
    await news();
    expect([rows().length, says("Could not be read: It broke."), list()]).toEqual([3, true, []]); // the last ones stay
    await row("Small commits");
    expect([says("Could not be read: It broke, too."), control("note-forget")]).toEqual([true, undefined]);
  });

  test("without a link or the right to, nothing is sent and nothing typed is lost; one press sends once", async () => {
    await row("Small commits");
    await press("note-edit");
    draft().set_value("Mine");
    memory().remember.set_value("Tea");
    await row(ABOUT);
    const late = last(control("memory-remember"), "on_click"); // pressed as it was drawn, when the link is gone already
    setUi({ core: { state: "reconnecting" } });
    late({}, cx);
    await settle();
    expect([take(), toasts, memory().remember.value()]).toEqual([[], [], "Tea"]);
    setUi({ core: { state: "connected" } });
    await settle();
    await row("Small commits");
    for (const [off, on] of [[() => setUi({ core: { state: "reconnecting" } }), () => setUi({ core: { state: "connected" } })], [() => show({ actions: { can: ["view.focus"] } }), () => show({ actions: null })]] as const) {
      off();
      await settle();
      sent.length = 0;
      expect([isOff("note-save"), draft().value()]).toEqual([true, "Mine"]);
      words("clang");
      await enter();
      expect([isOff("memory-find"), sent]).toEqual([true, []]);
      words("");
      await row(ABOUT);
      expect(controls().map((one) => one.args[0]).filter((id) => /^memory-/.test(id) && id !== "memory-days" && !isOff(id))).toEqual([]);
      await choose("memory-days", 0); // (this one has no way to look as if it were off)
      expect(sent).toEqual([]);
      on();
      await settle();
      await row("Small commits");
      expect([draft().value(), memory().remember.value(), isOff("note-save")]).toEqual(["Mine", "Tea", false]);
    }
    core.on("memory.forget", () => LATER);
    await press("note-cancel");
    const twice = last(control("note-forget"), "on_click");
    await press("note-forget");
    twice({}, cx);
    await settle();
    expect([take(), isOff("note-forget")]).toEqual([[{ type: "memory.forget", what: "note_a#00000001" }], true]);
    // another note is chosen by the time it is answered: that one stays on screen; and refused, it is there as before
    await row("Wants clang");
    expect(isOff("note-forget")).toBe(false);
    await finish("memory.forget", 0, { note: "note_a", change: "chg_90" });
    expect([texts().includes("ld: not found"), says("Forgotten.")]).toEqual([true, true]);
    await go("log");
    await go("memory");
    expect(texts()).toContain("ld: not found");
  });

  test("no state and no id is in two places, and whatever is pressed is a command the core has", async () => {
    const looks: (() => Promise<any>)[] = [
      async () => {},
      async () => row("Wants clang"),
      async () => (await row("Wants clang"), await press("note-edit")),
      async () => (core.on("memory.search", () => ({ hits: [chat("1", "Found")], after: "p2" })), words("clang"), await enter(), await row("Found")),
    ];
    const types = new Set<string>();
    for (const look of looks) {
      const again = async () => (await open("memory"), holds(), await news(), await look(), memory().remember.set_value("Tea"));
      await again();
      const drawn = draw(), ids = controls().map((one) => one.args[0]);
      const states = drawn.flatMap((one) => one.args).filter((value) => STATES.includes(value?.kind));
      expect([ids.length - new Set(ids).size, states.length - new Set(states).size]).toEqual([0, 0]);
      for (const id of ids.filter((id) => /^(memory|note|hit)-/.test(id))) {
        await again();
        if (isOff(id)) continue;
        for (const type of ["memory.note", "memory.pin", "memory.lock"] as const) core.on(type, () => ({ note: "note_z#00000001", owner: EVERYONE }));
        core.on("memory.forget", () => ({ note: "note_z", change: "chg_90" }));
        if (control(id).component === "Switch") await flip(id, true);
        else if (control(id).component === "SegmentedControl") await choose(id, 1);
        else await press(id); // (`settle` fails for one that the protocol does not have)
        for (const { type } of sent) types.add(type);
      }
    }
    expect([...types].filter((type) => type.startsWith("memory.")).sort()).toEqual(["memory.forget", "memory.link_projects", "memory.lock", "memory.note", "memory.open", "memory.pin", "memory.rebuild", "memory.search", "memory.set_enabled", "memory.set_retention"]);
  });
});

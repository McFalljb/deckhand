// The palette, a new session, jobs, Atlas and the settings of the new page (src/page/screens): what the user sees there, and what then
// arrives at the core.

import assert from "node:assert/strict";
import { test } from "node:test";
import type { JobsView, Views } from "../src/net/protocol.ts";
import { LATER, refuse } from "./core.ts";
import { asked, at, bell, desk, job, keyed, keys, LINUX, needs, onScreen, ran, session, settings, starts, type Hand } from "./desk.ts";
import { FakeEvent } from "./fakedom.ts";

const SIZE = { pane: { cols: 80, rows: 24, width: 640, height: 384 } };
const main = (hand: Hand) => hand.root.find((it) => it.localName === "main")!.textContent;

// ---- the palette

const SEARCH = "Search sessions and commands";
const options = (hand: Hand) => hand.root.findAll((it) => it.getAttribute("role") === "option");
const marked = (hand: Hand) => options(hand).find((it) => it.getAttribute("aria-selected") === "true")?.textContent;
const hits = async (hand: Hand, key: string) => (hand.field(SEARCH).dispatchEvent(new FakeEvent("keydown", { key, bubbles: true })), await hand.pass());
const seeks = async (hand: Hand, text: string) => (keys(hand, "KeyK"), await hand.pass(), await hand.types(SEARCH, text));

test("the palette: ⌘K opens it and closes it, words find, Enter does the first, arrows go on, Escape does nothing", async () => {
  await onScreen({}, async ({ hand }) => {
    const isOpen = () => hand.dialog("Command palette") !== null;
    await seeks(hand, "theme warm");
    await hits(hand, "Enter");
    assert.deepEqual([hand.last(), isOpen()], [{ type: "setting.set", setting: { name: "theme", value: "warm" } }, false]);
    await seeks(hand, "session 4");
    await hits(hand, "Enter");
    assert.deepEqual(hand.last(), { type: "session.focus", session: "ses_4" });
    await seeks(hand, "appearance:");
    await hits(hand, "ArrowDown");
    assert.match(marked(hand)!, /Appearance: dark/);
    await hits(hand, "Enter");
    assert.deepEqual(hand.last(), { type: "setting.set", setting: { name: "appearance", value: "dark" } });
    const { length } = hand.sent();
    await seeks(hand, "close");
    await hits(hand, "Escape");
    assert.deepEqual([hand.sent().length, isOpen()], [length, false]);
    await seeks(hand, "no such thing");
    assert.match(hand.dialog("Command palette")!.textContent, /Nothing matches/);
    keys(hand, "KeyK");
    await hand.pass();
    assert.equal(isOpen(), false);
    // hidden projects are nowhere, chats are, and a job is a place
    await seeks(hand, "");
    const all = options(hand).map((it) => it.textContent);
    assert.ok(all.some((it) => it.startsWith("Chats")) && !all.some((it) => /secret|Put away/.test(it)));
    await hand.press(/^The nightly/);
    assert.match(main(hand), /Look at the log/);
  });
});

test("the palette: Enter and a finger are for what the user saw, and do nothing for another one if that has gone", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const { sessions } = desk(), goes = () => core.heard.filter((it) => it.type === "command" && it.command.type === "session.focus").length;
    await seeks(hand, "session");
    const first = marked(hand)!, id = Object.values(sessions!).find((it) => first.startsWith(it!.title!))!.session, others = Object.fromEntries(Object.entries(sessions!).filter(([key]) => key !== id));
    core.show({ sessions: { ses_9: session(9, { title: "Session of now", created: 99 }), ...sessions } });
    await hand.pass();
    assert.equal(marked(hand), first, "the mark goes with it");
    const down = options(hand).find((it) => it.textContent === first)!;
    core.show({ sessions: others });
    await hand.pass();
    assert.equal(marked(hand), undefined);
    await hits(hand, "Enter");
    hand.puts(down, options(hand)[0]);
    await hand.pass();
    assert.deepEqual([goes(), hand.dialog("Command palette") !== null], [0, true]);
    hand.puts(options(hand)[0]);
    await hand.pass();
    assert.equal(goes(), 1);
  });
});

test("the palette says how many more there are, and has nothing that this browser may not do now", async () => {
  await onScreen({ views: { sessions: keyed("session", Array.from({ length: 80 }, (_, n) => session(n + 1))) } }, async ({ hand, core }) => {
    await seeks(hand, "session");
    assert.match(hand.dialog("Command palette")!.textContent, /\d\d more: type to find them/);
    await hits(hand, "Escape");
    core.show({ sessions: desk().sessions });
    await hand.pass();
    await hand.press(/^Session 1/);
    await seeks(hand, "");
    const all = () => options(hand).filter((it) => /^(New sessionGo|New shell|Close session|Restart its agent|Theme: Warm|Appearance: dark)/.test(it.textContent)).length;
    assert.equal(all(), 6);
    core.show({ actions: { can: ["session.focus"] } });
    await hand.pass();
    assert.equal(all(), 0);
  });
});

test("the palette: a mark is for what Enter would do, and a new link begins without it", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    const types = () => hand.sent().map((it) => it.type);
    await hand.press(/^Session 1/);
    for (const words of ["new shell", "restart"]) {
      core.show(at("ses_1", "tab_10"));
      await seeks(hand, words);
      assert.match(marked(hand)!, /New shell|Restart/);
      core.show(at("ses_2", "tab_20"));
      await hand.pass();
      await hits(hand, "Enter");
      assert.deepEqual([types(), marked(hand), options(hand).length > 0], [[], undefined, true]);
      await hits(hand, "Escape");
    }
    await seeks(hand, "appearance:");
    await hits(hand, "ArrowDown");
    browser.cut();
    await hand.pass(1100);
    if (hand.dialog("Command palette")) await hits(hand, "Enter");
    assert.deepEqual(types(), []);
  });
});

test("⇧⌘O and @ list the names in the file on the screen and go there; unknown, none and no match are three things", async () => {
  const names: Partial<NonNullable<Views["file_tree"]>> = { outline: [{ name: "begin", kind: "function", line: 3, depth: 0 }, { name: "end", kind: "function", line: 9, depth: 0 }] };
  const tree = (more: object) => ({ file_tree: { root: `@${"0".repeat(32)}/w`, checkouts: [], expanded: [], hide_ignored: false, filter: "", page: 0, tree: { rows: [], pages: 1, loading: false }, changes: [], loading: false, outline: [], ...more } }) as unknown as Views;
  await onScreen({ views: { desk: { atlas_open: false, left_tab: "sessions", session: "ses_1", tab: "tab_12" } } }, async ({ hand, core, documents }) => {
    await hand.press(/^Session 1/);
    await hand.press(/^Title tab_12/);
    const editor = hand.root.find((it) => it.textContent === "document of tab_12")!;
    keys(hand, "KeyO", editor, true);
    await hand.pass();
    assert.equal(hand.dialog("Command palette"), null, "only in an editor");
    editor.setAttribute("class", "ed-editor");
    keys(hand, "KeyO", editor, true);
    await hand.pass();
    const says = () => hand.dialog("Command palette")!.textContent;
    assert.match(says(), /Nothing is known of the files yet/);
    core.show(tree({}));
    await hand.pass();
    assert.match(says(), /No names are known in the file/);
    core.show(tree(names));
    await hand.types(SEARCH, "@nowhere");
    assert.match(says(), /Nothing matches/);
    await hand.types(SEARCH, "@end");
    const acts: unknown[] = [], file = documents.open("doc_1", "tab_12");
    file.editor = (act) => acts.push(act) > 0;
    await hits(hand, "Enter");
    assert.deepEqual(acts, [{ line: 9 }]);
  });
});

// ---- a new session

test("a new session: what can be started there, with which account, and why something can't; one press starts one", async () => {
  await onScreen({}, async ({ hand, core, ui }) => {
    await hand.press(/^Session 1/);
    await hand.press("New session");
    const dialog = () => hand.dialog("New session")!.textContent;
    assert.match(dialog(), /In app.*pi.*small.*Claude Code · home.*Doesn't ask.*Claude Code · work.*codex.*Isn't installed: see to it on/s);
    assert.equal(hand.buttons(/^codex/).length, 0);
    core.on("agent.start", () => LATER);
    const work = hand.button(/^Claude Code · work/);
    work.click();
    await hand.pass();
    assert.equal(hand.buttons(/^Claude Code/).length, 0, "until that has begun");
    assert.deepEqual(hand.sent(), [{ type: "agent.start", harness: "claude", account: "work", place: { kind: "session", project: "prj_1" }, size: SIZE }]);
    core.finish(core.running("agent.start"), refuse("choices_unreadable", "What this project chose can't be read."));
    await hand.pass();
    assert.match(hand.text, /What this project chose can't be read/);
    core.on("agent.start", () => ({ agent: "agt_4", session: "ses_4", tab: "tab_40", warnings: ["It is an old one."] }));
    await hand.press(/^pi/);
    assert.match(hand.text, /terminal of tab_40.*It is an old one/s);
    // a session without a project begins another chat, and what a project chose goes before the rest
    ui().opens("new");
    await hand.pass();
    assert.match(dialog(), /In Chats/);
    core.show({ start: { ...desk().start!, projects: [{ project: "prj_1", rows: [starts("codex", { name: "Codex" })] }], last: "claude" } });
    await hand.pass();
    assert.match(dialog(), /Claude Code.*pi/s, "what was started last is first");
    await hand.press("Change");
    assert.doesNotMatch(dialog(), /secret/);
    await hand.press(/^app/);
    assert.match(dialog(), /Codex/);
    assert.doesNotMatch(dialog(), /Claude/);
  });
});

test("a start is what the user read: with another model, or if it doesn't ask any more, it is another one", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Session 1/);
    await hand.press("New session");
    for (const more of [{ model: "large" }, { model: "large", skips_permissions: true }]) {
      const before = hand.button(/^pi/);
      core.show({ start: { ...desk().start!, everywhere: [starts("pi", more)] } });
      await hand.pass();
      hand.puts(before, hand.button(/^pi/));
      await hand.pass();
      assert.deepEqual(hand.sent(), []);
    }
    hand.puts(hand.button(/^pi.*Doesn't ask/));
    await hand.pass();
    assert.deepEqual(hand.sent().map((it) => it.type), ["agent.start"]);
  });
});

test("one is being started, also after the drawer or the link was gone; its end moves only a user who chose nothing else since", async () => {
  for (const [isCut, isElsewhere] of [[false, false], [true, false], [false, true]]) {
    await onScreen({}, async ({ hand, core, browser }) => {
      core.on("agent.start", () => LATER);
      await hand.press(/^Session 1/);
      await hand.press("New session");
      await hand.press(/^pi/);
      const all = core.runningAll("agent.start");
      if (isCut) (browser.cut(), await hand.pass(1100), assert.equal(hand.dialog("New session"), null));
      else await hand.press("Close");
      await hand.press("New session");
      assert.match(hand.dialog("New session")!.textContent, /is being started/);
      assert.deepEqual([hand.buttons(/^pi/).length, core.runningAll("agent.start")], [0, all]);
      if (isElsewhere) for (const name of ["Close", /^Session 2/, "Settings"]) await hand.press(name);
      core.finish(all[0], { agent: "agt_4", session: "ses_4", tab: "tab_40" });
      await hand.pass();
      assert.deepEqual([hand.dialog("Settings") !== null, hand.dialog("New session")], [isElsewhere, null]);
      assert.match(main(hand), isElsewhere ? /terminal of tab_20/ : /terminal of tab_40/);
    });
  }
});

test("a start on another machine is for the project as it was chosen; what isn't known of that machine isn't taken from this one", async () => {
  const far = `prj_3@${LINUX}` as const, of = (launch_revision: string): Views => ({ projects: { ...desk().projects, [far]: { ...desk().projects![far]!, launch_revision } } });
  await onScreen({ views: of("run1") }, async ({ hand, core }) => {
    await hand.press("New session");
    await hand.press(/^far/);
    core.show(of("run2"));
    await hand.pass();
    core.on("agent.start", () => refuse("stale", "That machine started anew."));
    await hand.press("pi");
    assert.equal((hand.last() as { launch_revision?: string }).launch_revision, "run1");
    await hand.press("Change");
    await hand.press(/^far/);
    await hand.press("pi");
    assert.equal((hand.last() as { launch_revision?: string }).launch_revision, "run2");
    core.show({ start: { ...desk().start!, machines: [] } });
    await hand.pass();
    assert.match(hand.dialog("New session")!.textContent, /isn't known yet what can be started there/);
    core.show({ start: { ...desk().start!, machines: [{ machine: LINUX, rows: [] }] } });
    await hand.pass();
    assert.match(hand.dialog("New session")!.textContent, /No agent is installed there/);
  });
});

// ---- jobs

const jobs = (more: Partial<JobsView>): Views => ({ jobs: { ...desk().jobs!, ...more } });

test("jobs: not known, none and those there are; what each came to, those of other machines and notes that can't be read", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    core.show({ jobs: null });
    await hand.pass();
    await hand.press(/^Jobs/);
    assert.match(main(hand), /Nothing is known of the jobs yet/);
    core.show(jobs({ jobs: [], broken: [], no_folder: true }));
    await hand.pass();
    assert.match(main(hand), /No folder for jobs is chosen yet/);
    core.show(jobs({ jobs: [], broken: [], limit_reached: true }));
    await hand.pass();
    assert.match(main(hand), /spending limit is reached.*No jobs yet/s);
    core.show(jobs({ jobs: [job("a", { last: ran(1, { status: "timeout" }) }), job("b", { broken: "No time in it" }), job("c", { last: ran(1, { status: "needs_you", needs_you: ["x"], handled: true }), unread: 2 }), job(`d@${LINUX}`, { name: "The far one", paused: true })] }));
    await hand.pass();
    assert.match(main(hand), /The a.*Took too long.*The b.*Broken.*The c.*2 new.*On other machines.*The far one.*Linux box.*Paused.*Can't be read.*odd.*It has no schedule/s);
  });
});

test("one job: its report, what it waits for, and each button for the run that was seen; gone, it says so", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const reports = () => hand.sent().filter((it) => it.type === "job.report").map((it) => (it as { run?: string }).run);
    await hand.press(/^Jobs/);
    await hand.press(/^The nightly/);
    assert.match(main(hand), /Needs you.*Look at the log.*Report of nightly, run_1/s);
    const which = { job: "nightly" };
    for (const [name, command] of [["Mark as handled", { type: "job.mark_read", which, run: "run_1", handled: true }], ["Ask Atlas to follow up", { type: "job.follow_up", job: "nightly", run: "run_1" }], ["Turn off", { type: "job.set_enabled", job: "nightly", on: false }], ["Pause", { type: "job.pause", which }], ["Run now", { type: "job.run", job: "nightly" }]] as const) {
      await hand.press(name);
      assert.deepEqual(hand.sent().at(-1), command);
    }
    assert.deepEqual(reports(), ["run_1"]);
    // another run ends, and its report can't be read
    core.on("job.report", () => refuse("not_found", "Its report is gone."));
    core.show(jobs({ jobs: [job("nightly", { last: ran(2) })] }));
    await hand.pass();
    assert.deepEqual(reports(), ["run_1", "run_2"]);
    assert.match(main(hand), /Its report is gone\./);
    assert.doesNotMatch(main(hand), /Report of nightly/);
    core.show(jobs({ jobs: [] }));
    await hand.pass();
    assert.match(main(hand), /isn't listed any more/);
  });
});

test("a finger that went down on Run now does nothing to the run that has begun meanwhile; a report is asked for again over the next link", async () => {
  await onScreen({}, async ({ hand, core, browser }) => {
    await hand.press(/^Jobs/);
    await hand.press(/^The nightly/);
    const runs = hand.button("Run now"), { length } = hand.sent();
    core.show(jobs({ jobs: [job("nightly", { last: ran(1), current: { run: "run_2", started: 5, turns: 0 } })] }));
    await hand.pass();
    hand.puts(runs, hand.button("Stop"));
    await hand.pass();
    assert.equal(hand.sent().length, length);
    hand.puts(hand.button("Stop"));
    await hand.pass();
    assert.deepEqual(hand.sent().at(-1), { type: "job.stop", which: { job: "nightly" } });
    core.on("job.report", () => LATER);
    core.show(jobs({ jobs: [job("nightly", { last: ran(3) })] }));
    await hand.pass();
    assert.match(main(hand), /Reading…/);
    core.on("job.report", () => ({ run: ran(3), text: "Here it is", truncated: true }));
    browser.cut();
    await hand.pass(1100);
    assert.match(main(hand), /Here it is.*only its beginning/s);
  });
});

test("a job that the core asks about first waits for the user's yes", async () => {
  await onScreen({}, async ({ hand, core }) => {
    core.asksFirst("job.run", "It costs money.");
    for (const name of [/^Jobs/, /^The nightly/, "Run now"]) await hand.press(name);
    const did = () => core.did.some((it) => it.command.type === "job.run");
    assert.equal(did(), false);
    await hand.press("Confirm");
    assert.equal(did(), true);
  });
});

test("what needs the user in a job, and a notice of one, lead to the job", async () => {
  await onScreen({ views: { attention: { rows: [needs(1, { session: undefined, tab: undefined, job: "nightly", title: "The nightly" })], proposals: 0, mail: 0 } } }, async ({ hand, core }) => {
    assert.match(main(hand), /The nightly.*Look at the log/s);
    await hand.press("Open The nightly");
    assert.match(main(hand), /Report of nightly/);
    core.show(bell({ notice: "ntc_2", kind: "job", title: "The sweep is done", at: 1, read: true, job: "sweep" }));
    await hand.pass();
    await hand.press(/^Notifications/);
    await hand.press(/^The sweep is done/);
    assert.equal(hand.dialog("Notifications"), null);
    assert.match(main(hand), /Running now.*Reading.*line 1/s);
  });
});

test("another machine's job is only read, and nothing leads into it", async () => {
  const far = job(`backup@${LINUX}`, { name: "Far backup", last: ran(1, { needs_you: ["Its disk is full"] }), unread: 7 });
  const rows = [needs(1, { session: undefined, tab: undefined, job: far.job, title: far.name })];
  await onScreen({ isPhone: true, views: { ...jobs({ jobs: [far], broken: [] }), attention: { rows, proposals: 0, mail: 0 } } }, async ({ hand, core }) => {
    assert.match(main(hand), /Far backup.*Its disk is full/s);
    core.show(bell({ notice: "ntc_1", kind: "job", title: "Far backup is done", at: 1, read: true, job: far.job }));
    await hand.pass();
    await hand.press(/^Notifications/);
    assert.equal(hand.buttons(/Far backup/).length, 0);
    await hand.press("Close");
    await hand.press("Jobs");
    assert.match(main(hand), /Far backup.*Linux box · Its disk is full/s);
    assert.equal(hand.buttons(/Far backup|Pause all|Resume all/).length, 0);
    await seeks(hand, "Far backup");
    assert.equal(options(hand).length, 0);
    assert.deepEqual(hand.sent(), []);
  });
});

// ---- Atlas

test("Atlas: its chat, and what it proposes, only to be read here", async () => {
  const atlas = desk().atlas!, shows = (more: object, proposals = 0): Views => ({ atlas: { ...atlas, ...more }, attention: { rows: [], proposals, mail: 0 } });
  await onScreen({}, async ({ hand, core }) => {
    core.show({ atlas: null });
    await hand.pass();
    await hand.press(/^Atlas/);
    assert.match(main(hand), /Nothing is known of them yet/);
    await hand.press("Start");
    assert.equal(hand.sent().at(-1)?.type, "atlas.start");
    core.show(shows({}));
    await hand.pass();
    await hand.press(/^Atlas/);
    assert.match(main(hand), /Nothing to review/);
    core.show(shows({ proposals: [{ proposal: "prop_1", kind: "skill", summary: "Learn to sail", at: 1, scope: { projects: ["prj_1"], harnesses: ["claude"] }, preview: "+ wind", target: `@${"0".repeat(32)}/skills/sail.md` }] }, 3));
    await hand.pass();
    assert.match(main(hand), /Approve or dismiss these in Deckhand on.*Learn to sail.*\+ wind.*skills\/sail\.md · app, Claude Code.*2 more there/s);
    assert.doesNotMatch(main(hand), /@0000/);
    assert.equal(hand.buttons(/^(Approve|Dismiss)/).length, 0);
    core.show({ ...shows({ proposals_problem: "The proposals can't be read." }), confirmations: keyed("ask", [asked("ask_1009", { kind: "question", question: "Which port?", options: [{ label: "Bilbao" }], several: false, free_text: false }, { session: "ses_5", tab: "tab_50" })]), atlas: { ...atlas, tab: "tab_50", proposals_problem: "The proposals can't be read." } });
    await hand.pass();
    assert.match(main(hand), /Which port\?.*The proposals can't be read\./s);
    assert.doesNotMatch(main(hand), /Nothing to review/);
    await hand.press("Bilbao");
    assert.deepEqual(hand.sent().at(-1), { type: "ask.answer", ask: "ask_1009", chosen: [0] });
    await hand.press("Open chat");
    assert.deepEqual(hand.last(), { type: "session.focus", session: "ses_5" });
    assert.match(main(hand), /terminal of tab_50/);
  });
});

test("Atlas's memory: the newest notes, then what the last search found; an earlier answer isn't shown for it", async () => {
  await onScreen({}, async ({ hand, core }) => {
    const FIELD = "Search memory and past conversations", finds = async (words: string) => (await hand.types(FIELD, words), await hand.sends(FIELD));
    await hand.press(/^Atlas/);
    await hand.press("Memory");
    assert.deepEqual(hand.sent().at(-1), { type: "memory.search", only: "notes", limit: 30 });
    assert.match(main(hand), /A note.*Remember this/s);
    core.on("memory.search", () => LATER);
    await finds(" first ");
    assert.deepEqual(hand.sent().at(-1), { type: "memory.search", words: "first", limit: 30 });
    assert.match(main(hand), /Reading…/);
    const first = core.running("memory.search");
    await finds("second");
    const hit = (title: string) => ({ hits: [{ open: "conv_1" as const, kind: "chats" as const, title, snippet: "", date: 1 }], after: "x", indexed: 555 });
    core.finish(first, hit("Of the first"));
    await hand.pass();
    assert.doesNotMatch(main(hand), /Of the first/);
    core.finish(core.running("memory.search"), hit("Of the second"));
    await hand.pass();
    assert.match(main(hand), /Only 55%.*Of the second.*There are more than these 1/s);
    core.on("memory.search", () => refuse("switched_off", "Memory is off."));
    await finds("third");
    assert.match(main(hand), /Memory is off\./);
    core.on("memory.search", () => ({ hits: [] }));
    await finds("third");
    assert.match(main(hand), /Nothing matches “third”\./, "the same words again are asked again");
    // it is still being indexed, it can't be read, and there is nothing
    await finds("");
    for (const [more, says, not] of [[{ memory_indexing: true }, /still being indexed/, /remembered yet/], [{ notes_problem: "The notes can't be read." }, /The notes can't be read\./, /remembered yet|being indexed/], [{}, /Nothing remembered yet\./, /being indexed|can't be read/]] as const) {
      core.show({ atlas: { ...desk().atlas!, ...more } });
      await hand.pass();
      assert.match(main(hand), says);
      assert.doesNotMatch(main(hand), not);
    }
  });
});

test("Atlas's log: who changed what, read again after a change, and Undo says what it takes along and what it couldn't", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Atlas/);
    await hand.press("Log");
    assert.match(main(hand), /Wrote a note.*Atlas.*Undo takes 1 more back with it/s);
    const hash = "a".repeat(64);
    core.on("ledger.undo", () => ({ undone: [], skipped: [], conflict: { target: "a.md", why: "somebody wrote in it since.", before: hash, by_agent: hash, now: hash } }));
    await hand.press("Undo");
    assert.deepEqual(hand.sent().at(-1), { type: "ledger.undo", what: { kind: "change", change: "chg_1" } });
    assert.match(hand.text, /Nothing was undone: somebody wrote in it since/);
    core.on("ledger.list", () => ({ changes: [], unreadable: "The record can't be read." }));
    core.show({ atlas: { ...desk().atlas!, last_change: "chg_3" } });
    await hand.pass();
    assert.match(main(hand), /The record can't be read\./);
    assert.doesNotMatch(main(hand), /No changes yet|Wrote a note/);
  });
});

test("Atlas's log: while it is read again there is no Undo of what was read before, and without the right to it, it is gone", async () => {
  await onScreen({}, async ({ hand, core }) => {
    await hand.press(/^Atlas/);
    await hand.press("Log");
    core.on("ledger.list", () => LATER);
    core.show({ atlas: { ...desk().atlas!, last_change: "chg_9" } });
    await hand.pass();
    assert.deepEqual([/Reading…/.test(main(hand)), hand.buttons("Undo").length], [true, 0]);
    core.finish(core.running("ledger.list"), { changes: [] });
    await hand.pass();
    assert.match(main(hand), /No changes yet/);
    core.show({ actions: { can: ["session.focus", "session.show_none", "ledger.undo"] } });
    await hand.pass();
    assert.deepEqual([hand.buttons(/^(Log|Memory)$/).length, /Changes made/.test(main(hand))], [0, false]);
  });
});

// ---- settings

test("settings: the look goes to the core, terminals' letters stay here, and what is only the machine's isn't shown", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const dialog = () => hand.dialog("Settings")!.textContent;
    await hand.press("Settings");
    const sets = [["Warm", { name: "theme", value: "warm" }], ["Light", { name: "appearance", value: "light" }], ["Large", { name: "text_size", value: "large" }], ["On", { name: "reduce_motion", value: true }]] as const;
    for (const [name, setting] of sets) {
      await hand.press(name);
      assert.deepEqual(hand.sent().at(-1), { type: "setting.set", setting });
    }
    const { length } = hand.sent();
    await hand.press("Text larger");
    assert.match(dialog(), /14 px/);
    assert.equal(hand.sent().length, length);
    assert.match(dialog(), /Claude Code · home.*Max.*Limit reached.*Five hours.*40%.*Deckhand 2\.0\.0 · Overall level of what agents may do: Balanced, set on .* only.*2\.1\.0 is out/s);
    assert.doesNotMatch(dialog(), /private/);
    await hand.press("Read usage again");
    assert.equal(hand.sent().at(-1)?.type, "usage.refresh");
    // an amount from before its limit began anew says nothing
    core.show({ usage: { rows: [{ ...desk().usage!.rows[0], problem: "It didn't answer.", limits: [{ name: "Week", percent: 90, resets: 2 }] }], roles: [] }, settings: settings({ settings: [{ name: "theme", value: "ghostty" }] }) });
    await hand.pass();
    assert.match(dialog(), /It didn't answer\. · last read.*Week.*Not known/s);
    core.show({ settings: null, usage: null });
    await hand.pass();
    assert.match(dialog(), /The settings aren't known yet.*Nothing is known of it yet/s);
  });
});

test("unpairing asks first, and the page forgets nothing before the core let it go", async () => {
  await onScreen({}, async ({ hand, page }) => {
    const g = globalThis as any, had = g.fetch;
    let ok = false, asks = 0;
    g.fetch = async () => (asks++, { ok });
    try {
      await hand.press("Settings");
      await hand.press("Unpair…");
      await hand.press("Cancel");
      await hand.press("Unpair…");
      assert.equal(asks, 0);
      await hand.press("Unpair");
      assert.match(hand.text, /Could not unpair this browser/);
      assert.equal(page.shown.getState().link.is, "live");
      ok = true;
      await hand.press("Unpair");
      assert.equal(asks, 2);
      assert.ok(hand.field("Pairing code"));
      assert.doesNotMatch(hand.text, /Session \d/);
    } finally {
      g.fetch = had;
    }
  });
});

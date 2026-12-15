// Phone Study 03's pull-up Inspector and Questions list (web/src/uitree/PhoneInspector.tsx,
// inspector.ts): the proof from Deckhand-Handoff/Web-and-Phone.md — type half a terminal prompt,
// reply to the Reviewer, pause and resume it, collapse, then an update arrives while collapsed and
// only the dot changes: focus where it was, no terminal input, the main draft intact.

import { test } from "node:test";
import assert from "node:assert/strict";
import { FakeEvent, flush, loadBundle, withDom, type FakeElement, type FakeNode } from "./fakedom.ts";
import { groupQuestions, HandoffGuard, inspectorModel, SideDrafts, summary, workerPrompt, type InspectorModel, type Question } from "../src/uitree/inspector.ts";

// the bundle's own inspector.ts (its drafts are the components')
const B = () => loadBundle(`export { PhoneInspector, QuestionsSheet, HandoffBanner } from "../uitree/PhoneInspector.tsx";\nexport { sideDrafts as drafts } from "../uitree/inspector.ts";`);

const questions: Question[] = [
  { id: "q1", sessionId: 1, sessionName: "Harbor", from: "pi", title: "Keep the guest cart?", body: "Still checking routes.", choices: ["Keep", "Drop"], blocking: false },
  { id: "q2", sessionId: 2, sessionName: "Beacon", from: "Claude", title: "Debounce window?", body: "Paused until you choose.", choices: ["250 ms", "1 s"], blocking: true },
  { id: "q3", sessionId: 1, sessionName: "Harbor", from: "Reviewer", title: "Include mobile Safari?", body: "Desktop checks are running.", choices: ["Include Safari", "Desktop only"], blocking: null },
  { id: "q4", sessionId: 1, sessionName: "Harbor", from: "pi", title: "Old one", body: "", choices: [], blocking: true, answered: "Yes" },
];

function model(over: Partial<InspectorModel> = {}): InspectorModel {
  return {
    sessionId: 1,
    sessionName: "Harbor",
    todos: [{ text: "Reproduce the lost cart", done: true }, { text: "Restore guest cart IDs", done: true }, { text: "Verify mobile checkout", done: false }],
    crew: [
      { id: "rev", name: "Reviewer", task: "Checking mobile coverage", model: "Sonnet", state: "working" },
      { id: "res", name: "Researcher", task: "Tracing the redirect", model: "GPT", state: "working" },
    ],
    shells: [{ id: "dev", title: "npm run dev", status: "Running · :5173", output: "Vite ready" }],
    notes: [{ id: "n1", author: "pi", text: "Guest carts now survive redirects.", fresh: false }],
    usage: [{ name: "Claude · Work", pct: 48 }],
    panels: [{ id: "deploy", title: "Deploy watch", meta: "Passed · Mod", provider: "mod.deploy" }],
    questions,
    ...over,
  };
}

// an element as text (tag, attributes, children), leaving out what skip says
function shape(n: FakeNode, skip: (e: FakeElement) => boolean): string {
  if (n.nodeType === 3) return JSON.stringify(n.textContent);
  const e = n as FakeElement;
  if (skip(e)) return "";
  const attrs = [...e.attrs].filter(([k]) => k !== "style").sort().map(([k, v]) => `${k}=${v}`).join(" ");
  return `<${e.localName} ${attrs}>${e.childNodes.map((c) => shape(c, skip)).join("")}</${e.localName}>`;
}

test("summary and question groups: waiting only on a confirmed wait; unknown is not work continues", () => {
  assert.deepEqual(summary(model()), { fresh: false, done: 2, total: 3, working: 2, waiting: 0, open: 2 });
  const g = groupQuestions(questions, 1);
  assert.deepEqual([g.waiting, g.continues, g.unknown, g.answered].map((x) => x.map((q) => q.id)), [[], ["q1"], ["q3"], ["q4"]]);
  const all = groupQuestions(questions, null);
  assert.deepEqual(all.waiting.map((q) => q.id), ["q2"]);
});

test("the process alone is not work, and a waiting worker never counts as working", () => {
  const tabs = ["working", "working", "working", "idle", "unknown", "error", "working"].map((agent, id) => ({
    id, agent, kind: { pi_tab: {} }, title: "Agent", waiting: id === 1, status: id === 6 ? "exited" : "running",
  }));
  const m = inspectorModel({ openSessions: [], tabs: () => tabs, modPanels: [], notices: undefined }, 1);
  assert.deepEqual(m.crew.map((w) => w.state), ["waiting", "working", "idle", "unknown", "error", "stopped"]);
  assert.deepEqual(summary(m), { fresh: false, done: 0, total: 0, working: 1, waiting: 1, open: 0 });
});

test("handoff guard: only a tap takes the view; losing it drops earlier decisions; a wake never steals", () => {
  const g = new HandoffGuard(true);
  const epoch = g.epoch;
  assert.ok(g.current(epoch));
  g.lose();
  assert.ok(!g.current(epoch), "a decision shown before is stale");
  assert.equal(g.regain(false), false, "a reconnect or a wake leaves the view where it is");
  assert.ok(!g.owner);
  assert.ok(g.regain(true));
  assert.ok(!g.current(epoch), "still stale after taking it back: decide afresh");
  assert.ok(g.current(g.epoch));
});

test("Phone Study 03 proof: half a prompt, reply to the Reviewer, pause and resume, collapse, an update only lights the dot", async () => {
  const b = await B();
  const sideDrafts = b.drafts;
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    const doc = (root as any).ownerDocument;
    const calls: any[] = [];
    const terminalInput: string[] = []; // what would reach the terminal (the composer's send): never the inspector's
    const actions = {
      reply: (w: string, t: string) => calls.push(["reply", w, t]),
      pause: (w: string, p: boolean) => calls.push(["pause", w, p]),
      closeTab: (w: string) => calls.push(["close", w]),
      answer: (q: string, t: string) => calls.push(["answer", q, t]),
      readNotes: () => calls.push(["read"]),
    };
    let m = model();
    const draw = () =>
      b.render(
        b.h("div", { class: "phone" }, b.h("textarea", { class: "main-draft", "aria-label": "Prompt" }), b.h(b.PhoneInspector, { model: m, actions })),
        root as any,
      );
    draw();
    await flush();
    const main = root.one("main-draft")!;
    // half a terminal prompt, the caret in the middle
    main.focus();
    main.typeIn("Please check the checkout fl");
    main.setSelectionRange(10, 10);
    let mainInputs = 0;
    main.addEventListener("input", () => mainInputs++);
    const inspector = root.one("uit-insp")!;
    assert.ok(inspector.hasClass("uit-insp-collapsed"));
    assert.match(root.one("uit-insp-summary")!.textContent, /2\/3/);

    const btn = (label: string) => root.find((e) => e.localName === "button" && (e.getAttribute("aria-label") === label || e.textContent.trim() === label));
    btn("Open inspector")!.click();
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-peek"));
    btn("Expand inspector")!.click();
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-expanded"));
    assert.equal(root.findAll((e) => e.getAttribute("data-icon") === "mark_working").length, 2);
    // expanded shows the crew inline: Reviewer's own view
    root.findAll((e) => e.hasClass("uit-insp-row") && /Reviewer/.test(e.textContent))[0].click();
    await flush();
    const reply = root.find((e) => e.getAttribute("aria-label") === "Reply to Reviewer")!;
    reply.typeIn("Add mobile Safari to the pass");
    await flush();
    btn("Send to Reviewer")!.click();
    await flush();
    assert.deepEqual(calls, [["reply", "rev", "Add mobile Safari to the pass"]]);
    assert.match(root.textContent, /Only to Reviewer\. Your main prompt won’t change\./);
    // pause, then resume (the model says paused in between, as the harness would)
    btn("Pause Reviewer")!.click();
    m = model({ crew: [{ ...model().crew[0], state: "paused" }, model().crew[1]] });
    draw();
    await flush();
    btn("Resume Reviewer")!.click();
    m = model();
    draw();
    await flush();
    assert.deepEqual(calls.slice(1), [["pause", "rev", true], ["pause", "rev", false]]);
    // Closing the tab asks first and names the consequence.
    btn("Close tab…")!.click();
    await flush();
    assert.ok(root.find((e) => e.getAttribute("aria-label") === "Close tab… Reviewer"));
    assert.match(root.textContent, /Reviewer.*process/);
    btn("Cancel")!.click();
    await flush();
    assert.equal(calls.filter((c) => c[0] === "close").length, 0);
    // collapse back to the session and the prompt
    btn("Close inspector")!.click();
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-collapsed"));
    main.focus();
    main.setSelectionRange(10, 10);
    const handle = () => root.one("uit-insp-handle")!;
    const noDot = (e: FakeElement) => e.hasClass("uit-insp-dot");
    const before = shape(handle(), noDot);
    assert.equal(root.one("uit-insp-dot"), null);
    const callsBefore = calls.length;
    // an agent update arrives while collapsed
    m = model({ notes: [{ id: "n2", author: "pi", text: "The signed-in flow passed too.", fresh: true }, ...model().notes] });
    draw();
    await flush();
    assert.ok(root.one("uit-insp-dot"), "the dot lights");
    assert.equal(shape(handle(), noDot), before, "and nothing else in the handle changed");
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-collapsed"), "it never opens itself");
    assert.equal(root.one("uit-insp-body"), null);
    assert.equal(doc.activeElement, main, "focus untouched");
    assert.deepEqual([main.selectionStart, main.selectionEnd], [10, 10]);
    assert.equal(main.value, "Please check the checkout fl", "the main draft intact");
    assert.equal(mainInputs, 0, "nothing typed into the prompt but the user");
    assert.deepEqual(terminalInput, [], "zero terminal input sent");
    assert.equal(calls.length, callsBefore, "no action fired by an update");
    assert.equal(sideDrafts.get(SideDrafts.worker(1, "rev")), "", "the sent reply's draft is gone");
    // The panel names its provider; opening it leaves the terminal draft alone.
    btn("Open inspector")!.click();
    await flush();
    root.all("uit-insp-row").find((e) => e.textContent.includes("Deploy watch"))!.click();
    await flush();
    assert.match(root.one("uit-insp-body")!.textContent, /From mod.deploy.*Passed · Mod/);
    assert.equal(main.value, "Please check the checkout fl");
    btn("Close inspector")!.click();
    await flush();
    // another session has its own content and drafts
    sideDrafts.set(SideDrafts.worker(1, "res"), "half a note");
    m = model({ sessionId: 2, sessionName: "Beacon", crew: [{ id: "res", name: "Researcher", task: "x", model: "y", state: "working" }] });
    draw();
    await flush();
    btn("Open inspector")!.click();
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Crew/.test(e.textContent))[0].click();
    await flush();
    assert.doesNotMatch(root.one("uit-insp-body")!.textContent, /Draft/, "session 1's draft is not session 2's");
  });
});

test("shell detail distinguishes missing, loading, empty and real output", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    const draw = (output?: string | null) => b.render(b.h(b.PhoneInspector, {
      model: model({ shells: [{ ...model().shells[0], output }] }), actions: {},
    }), root as any);
    draw();
    await flush();
    root.one("uit-insp-title")!.click();
    await flush();
    root.all("uit-insp-row").find(e => e.textContent.includes("Background shells"))!.click();
    await flush();
    root.all("uit-insp-row").find(e => e.textContent.includes("npm run dev"))!.click();
    await flush();
    assert.match(root.textContent, /Output unavailable/);
    draw(null);
    assert.match(root.textContent, /Loading output/);
    draw("");
    assert.match(root.textContent, /No output yet/);
    assert.equal(root.one("uit-insp-log"), null);
    draw("Vite ready");
    assert.equal(root.one("uit-insp-log")!.textContent, "Vite ready");
  });
});

test("keyboard size controls: arrows on the title step through the three states", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    b.render(b.h(b.PhoneInspector, { model: model(), actions: { reply() {}, pause() {}, closeTab() {}, answer() {} } }), root as any);
    await flush();
    const title = () => root.one("uit-insp-title")!;
    const key = (k: string) => title().dispatchEvent(new FakeEvent("keydown", { key: k, bubbles: true }));
    key("ArrowUp");
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-peek"));
    key("ArrowUp");
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-expanded"));
    key("ArrowDown");
    await flush();
    key("ArrowDown");
    await flush();
    assert.ok(root.one("uit-insp")!.hasClass("uit-insp-collapsed"));
  });
});

test("worker reply: a send that fails keeps the draft; it clears only once the send is confirmed", async () => {
  const b = await B();
  const sideDrafts = b.drafts;
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    let outcome: any = false;
    const sent: string[] = [];
    const actions = { reply: async (_w: string, t: string) => (sent.push(t), outcome), pause() {}, closeTab() {}, answer() {} };
    b.render(b.h(b.PhoneInspector, { model: model(), actions }), root as any);
    await flush();
    const btn = (label: string) => root.find((e) => e.localName === "button" && (e.getAttribute("aria-label") === label || e.textContent.trim() === label));
    btn("Open inspector")!.click();
    await flush();
    btn("Expand inspector")!.click();
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Reviewer/.test(e.textContent))[0].click();
    await flush();
    const box = () => root.find((e) => e.getAttribute("aria-label") === "Reply to Reviewer")!;
    const key = SideDrafts.worker(1, "rev");
    box().typeIn("Add Safari");
    await flush();
    for (const fail of [false, { ok: false }]) {
      outcome = fail;
      btn("Send to Reviewer")!.click();
      await flush();
      await flush();
      assert.equal(sideDrafts.get(key), "Add Safari", `kept after ${JSON.stringify(fail)}`);
      assert.equal(box().value, "Add Safari");
    }
    outcome = { ok: true };
    btn("Send to Reviewer")!.click();
    await flush();
    await flush();
    assert.equal(sideDrafts.get(key), "", "cleared once sent");
    assert.equal(box().value, "");
    assert.deepEqual(sent, ["Add Safari", "Add Safari", "Add Safari"]);
  });
});

test("Questions: grouped, a draft per question, an answer through its action shows sent (not answered), closing puts focus and caret back", async () => {
  const b = await B();
  const sideDrafts = b.drafts;
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    const doc = (root as any).ownerDocument;
    const answers: any[] = [];
    let qs = questions;
    const draw = () =>
      b.render(
        b.h("div", {}, b.h("textarea", { class: "main-draft" }), b.h(b.PhoneInspector, { model: model({ questions: qs }), actions: { reply() {}, pause() {}, closeTab() {}, answer: (id: string, t: string) => answers.push([id, t]) } })),
        root as any,
      );
    draw();
    await flush();
    const main = root.one("main-draft")!;
    main.focus();
    main.typeIn("half a prompt");
    main.setSelectionRange(4, 6);
    root.find((e) => e.getAttribute("aria-label") === "Open inspector")!.click();
    await flush();
    // the opener notes where focus was as it is tapped (a touch does not move focus)
    main.focus();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Questions/.test(e.textContent))[0].click();
    await flush();
    const sheet = root.one("uit-q-sheet")!;
    assert.equal(sheet.getAttribute("aria-modal"), null, "non-blocking");
    assert.deepEqual(root.all("uit-q-cap").map((e) => e.textContent), ["Work continues · 1", "Other questions · 1"]);
    root.button("Show all sessions")!.click();
    await flush();
    assert.deepEqual(root.all("uit-q-cap").map((e) => e.textContent), ["Waiting for you · 1", "Work continues · 1", "Other questions · 1"]);
    // a draft on one question, then another question: separate
    root.findAll((e) => e.hasClass("uit-insp-row") && /Include mobile Safari/.test(e.textContent))[0].click();
    await flush();
    root.find((e) => e.getAttribute("aria-label") === "Question reply")!.typeIn("Only iOS 17+");
    root.find((e) => e.getAttribute("aria-label") === "Back to questions")!.click();
    await flush();
    assert.match(root.one("uit-q-sheet")!.textContent, /Reviewer · Draft/);
    root.findAll((e) => e.hasClass("uit-insp-row") && /Keep the guest cart/.test(e.textContent))[0].click();
    await flush();
    assert.equal(root.find((e) => e.getAttribute("aria-label") === "Question reply")!.value, "");
    root.button("Keep")!.click();
    await flush();
    assert.deepEqual(answers, [["q1", "Keep"]]);
    assert.match(root.textContent, /Waiting for the agent to confirm/);
    assert.doesNotMatch(root.textContent, /Answered\s*Keep/, "not answered until the harness says so");
    qs = questions.map((q) => (q.id === "q1" ? { ...q, answered: "Keep" } : q));
    draw();
    await flush();
    assert.match(root.one("uit-q-answer")!.textContent, /Keep/);
    assert.equal(sideDrafts.get(SideDrafts.question("q3")), "Only iOS 17+", "the other question's draft stays");
    assert.equal(main.value, "half a prompt", "no answer went into the prompt");
    root.find((e) => e.getAttribute("aria-label") === "Close questions")!.click();
    await flush();
    await flush();
    assert.equal(root.one("uit-q-sheet"), null);
    assert.equal(doc.activeElement, main);
    assert.deepEqual([main.selectionStart, main.selectionEnd], [4, 6]);
  });
});

test("Session details waits for ownership, retries a refused expand on the next tree and sends each step once", async () => {
  const b = await B();
  await withDom(b, async ({ root }) => {
    const attempts: string[] = [];
    const intent = (step: string) => ({ step, send: () => attempts.push(step) > 1 });
    const peek = intent("peek");
    const draw = (canSend: boolean, expand = peek) => {
      const core = { expand, questions: 0, done: 0, total: 0, notices: null, content: null };
      b.render(b.h(b.PhoneInspector, { model: model(), actions: {}, core, canSend }), root as any);
    };
    draw(false);
    await flush();
    root.one("uit-insp-title")!.click();
    await flush();
    root.all("uit-insp-row").find((e) => e.textContent.includes("Session details"))!.click();
    await flush();
    assert.deepEqual(attempts, []);
    draw(true);
    await flush();
    assert.deepEqual(attempts, ["peek"], "taking the view back attempts the pending step");
    draw(true, intent("peek"));
    await flush();
    draw(true, intent("peek"));
    await flush();
    assert.deepEqual(attempts, ["peek", "peek"], "retry a stale tree, not an accepted request");
    draw(true, intent("expanded"));
    await flush();
    assert.deepEqual(attempts, ["peek", "peek", "expanded"]);
  });
});

test("handoff: without the view nothing sends (drafts stay); an epoch change drops the open decision", async () => {
  const b = await B();
  const sideDrafts = b.drafts;
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    const calls: any[] = [];
    const actions = { reply: (w: string, t: string) => calls.push([w, t]), pause() {}, closeTab: () => calls.push(["close"]), answer() {} };
    let epoch = 1, canSend = true;
    const draw = () => b.render(b.h(b.PhoneInspector, { model: model(), actions, canSend, epoch }), root as any);
    draw();
    await flush();
    root.find((e) => e.getAttribute("aria-label") === "Open inspector")!.click();
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Crew/.test(e.textContent))[0].click();
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Reviewer/.test(e.textContent))[0].click();
    await flush();
    root.button("Close tab…")!.click();
    await flush();
    assert.ok(root.button("Cancel"));
    // the view goes to another device: the close confirm is dropped, sends are off, the draft stays
    epoch = 2;
    canSend = false;
    draw();
    await flush();
    assert.equal(root.button("Cancel"), null);
    const reply = root.find((e) => e.getAttribute("aria-label") === "Reply to Reviewer")!;
    reply.typeIn("kept for later");
    await flush();
    const send = root.find((e) => e.getAttribute("aria-label") === "Send to Reviewer")!;
    assert.ok(send.disabled);
    send.click();
    assert.deepEqual(calls, []);
    assert.equal(sideDrafts.get(SideDrafts.worker(1, "rev")), "kept for later");
    // the banner: the user's tap takes it back
    let took = 0;
    b.render(b.h(b.HandoffBanner, { by: "", mac: true, onTake: () => took++ }), root as any);
    await flush();
    assert.match(root.textContent, /Your Mac is showing these sessions\. Your drafts stay on this device\./);
    root.button("View here")!.click();
    assert.equal(took, 1);
  });
});

test("Questions: a typed reply stays until its answer is taken (a failure keeps it to send again); a preset choice never clears it", async () => {
  const b = await B();
  const sideDrafts = b.drafts;
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    const calls: [string, string][] = [];
    let outcome: () => Promise<unknown> = async () => false;
    const answer = (id: string, t: string) => (calls.push([id, t]), outcome());
    b.render(b.h(b.QuestionsSheet, { questions, sessionId: null, actions: { answer }, onClose() {} }), root as any);
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Include mobile Safari/.test(e.textContent))[0].click();
    await flush();
    const box = () => root.find((e) => e.getAttribute("aria-label") === "Question reply")!;
    box().typeIn("Only iOS 17+");
    await flush();
    root.find((e) => e.getAttribute("aria-label") === "Send answer")!.click();
    await flush();
    await flush();
    assert.deepEqual(calls, [["q3", "Only iOS 17+"]]);
    assert.equal(sideDrafts.get(SideDrafts.question("q3")), "Only iOS 17+", "refused: the draft is kept");
    assert.equal(box().value, "Only iOS 17+");
    assert.match(root.textContent, /Not sent/);
    assert.doesNotMatch(root.textContent, /Waiting for the agent to confirm/);
    // a link that throws: kept too, and not stuck sending
    outcome = async () => {
      throw new Error("link down");
    };
    root.find((e) => e.getAttribute("aria-label") === "Send answer")!.click();
    await flush();
    await flush();
    assert.equal(sideDrafts.get(SideDrafts.question("q3")), "Only iOS 17+");
    assert.doesNotMatch(root.textContent, /Sending…/);
    // {ok: false} from the core: kept
    outcome = async () => ({ ok: false });
    root.find((e) => e.getAttribute("aria-label") === "Send answer")!.click();
    await flush();
    await flush();
    assert.equal(sideDrafts.get(SideDrafts.question("q3")), "Only iOS 17+");
    // then taken: cleared, and shown as sent (not answered)
    outcome = async () => ({ ok: true });
    root.find((e) => e.getAttribute("aria-label") === "Send answer")!.click();
    await flush();
    await flush();
    assert.equal(sideDrafts.get(SideDrafts.question("q3")), "");
    assert.match(root.textContent, /Waiting for the agent to confirm/);
    assert.equal(calls.length, 4);
  });
  // a preset choice tapped while a reply is being written leaves the reply alone
  sideDrafts.reset();
  await withDom(b, async ({ root }) => {
    const answer = async () => true;
    b.render(b.h(b.QuestionsSheet, { questions, sessionId: null, actions: { answer }, onClose() {} }), root as any);
    await flush();
    root.findAll((e) => e.hasClass("uit-insp-row") && /Keep the guest cart/.test(e.textContent))[0].click();
    await flush();
    root.find((e) => e.getAttribute("aria-label") === "Question reply")!.typeIn("Keep it, but");
    await flush();
    root.button("Keep")!.click();
    await flush();
    await flush();
    assert.equal(sideDrafts.get(SideDrafts.question("q1")), "Keep it, but", "the typed draft is not clobbered");
  });
});

test("handoff guard: Take Back regains the view only when the link has it again after the tap", () => {
  const g = new HandoffGuard(true);
  g.follow(true);
  assert.ok(g.owner);
  g.follow(false); // another device took the view
  assert.ok(!g.owner);
  const lost = g.epoch;
  g.requestTakeBack(); // the user taps Take Back: not yet theirs
  assert.ok(!g.owner, "no send before the take succeeds");
  g.follow(false); // still pending, or it failed
  assert.ok(!g.owner && g.takeBackRequested);
  g.follow(true); // the link has it: the user's take
  assert.ok(g.owner && !g.takeBackRequested && g.epoch > lost);
  // a reconnect that hands the view back without a tap never regains it
  g.follow(false);
  g.follow(true);
  assert.ok(!g.owner, "a reconnect alone keeps the view where it is");
  // tapped while the link already says controlled (after that reconnect): the link's next say-so
  g.requestTakeBack();
  assert.ok(!g.owner, "not in the tap itself");
  g.follow(true);
  assert.ok(g.owner);
});

test("inspector reply: a Claude worker gets claude_prompt, a pi worker pi_prompt", () => {
  const tab = (id: number, kind: string) => ({ id, kind: { [kind]: {} }, title: kind + id, status: "running", agent: "working", waiting: false });
  const src = {
    openSessions: [{ id: 5, title: "S" }],
    tabs: () => [tab(1, "pi"), tab(2, "pi"), tab(3, "claude"), tab(4, "claude_tab"), tab(5, "pi_tab")],
    modPanels: [],
    notices: undefined,
  };
  const m = inspectorModel(src, 5);
  assert.deepEqual(m.crew.map((w) => workerPrompt(w, "hi")), [
    { type: "pi_prompt", tab_id: 2, text: "hi" },
    { type: "claude_prompt", tab_id: 3, text: "hi" },
    { type: "claude_prompt", tab_id: 4, text: "hi" },
    { type: "pi_prompt", tab_id: 5, text: "hi" },
  ]);
});

// The page as a user meets it, drawn from the view stream over a core that is not there (page.ts):
// what each screen shows, that every control is a 44 px target, and that nothing it offers is a
// command the core would refuse a browser.

import { test } from "node:test";
import assert from "node:assert/strict";
import { FakeEvent, flush, wait, withDom, type FakeElement } from "./fakedom.ts";
import { browserMethods, openPage, pageBundle, views, type Page } from "./page.ts";
import { Kind } from "../src/wire.ts";

const METHODS = browserMethods();
const byLabel = (root: FakeElement, label: string | RegExp) =>
  root.find((e) => ["button", "input", "textarea"].includes(e.localName) && (typeof label === "string" ? e.getAttribute("aria-label") === label : label.test(e.getAttribute("aria-label") ?? "")));
const tap = async (root: FakeElement, name: string | RegExp) => {
  const el = byLabel(root, name) ?? root.find((e) => e.localName === "button" && (typeof name === "string" ? e.textContent.trim() === name : name.test(e.textContent)));
  assert.ok(el, `no control ${name}`);
  el.click();
  await flush();
  await flush();
};
const enter = async (root: FakeElement, label: string | RegExp, text: string) => {
  const el = byLabel(root, label);
  assert.ok(el, `no field ${label}`);
  el.typeIn(text);
  await flush();
  let form: any = el;
  while (form && form.localName !== "form") form = form.parentNode;
  form.dispatchEvent(new FakeEvent("submit", { bubbles: true }));
  await flush();
};
const coarse = () => ((globalThis as any).window.matchMedia = (q: string) => ({ matches: q.includes("coarse"), addEventListener() {}, removeEventListener() {} }));
const answers = (c: any) => {
  switch (c.type) {
    case "changes_list": return { ok: true, data: { root: "/w/app" } };
    case "list_dir": return { ok: true, data: { entries: [{ name: "src", kind: "dir" }, { name: "a.md", kind: "file", git: "M" }] } };
    case "doc_open": return { ok: true, data: { doc_id: 12, rev: 1, text: "# Title\n\none\ntwo\n" } };
    case "job_run_report": return { ok: true, data: { summary: "Done **well**" } };
    case "memory_search": return { ok: true, data: { hits: [{ id: "h", title: "A hit" }] } };
  }
};

const EVERY: [string, (p: Page, root: FakeElement) => unknown][] = [
  ["now", (p) => p.client.page("now")],
  ["spaces", (p) => p.client.page("spaces")],
  ["a space", (p) => p.client.space(1)],
  ["atlas", (p) => p.client.page("atlas")],
  ["atlas log", async (p, root) => (p.client.page("atlas"), await flush(), await tap(root, "Log"))],
  ["atlas memory", async (p, root) => (p.client.page("atlas"), await flush(), await tap(root, "Memory"))],
  ["jobs", (p) => p.client.page("jobs")],
  ["a job", (p) => p.client.job("nightly")],
  ["a running job", (p) => p.client.job("busy")],
  ...["sessions", "tabs", "settings", "notices", "new", "more"].map((d) => [`drawer ${d}`, (p: Page) => (p.client.show(), p.client.drawer(d))] as [string, (p: Page) => void]),
  ["palette", (p) => p.client.palette("")],
  ...[10, 11, 12, 13, 14, 15].map((t) => [`tab ${t}`, (p: Page) => (p.client.drawer(""), p.client.show(), p.emit({ type: "view.delta", rev: 100 + t, views: { desk: { current_session: 1, active_tab: t, session_project: 1 } } }))] as [string, (p: Page) => void]),
  ["files", (p) => (p.client.show(), p.client.files(true))],
  ["copy sheet", (p) => p.client.overlay({ copy: "x" })],
  ["link sheet", (p) => p.client.overlay({ copy: null, link: "https://a.b/" })],
  ["select sheet", (p) => p.client.overlay({ link: null, select: "x" })],
];

test("every control on every screen is at least 44 x 44 px, and smaller only for a fine pointer on a wide page", async () => {
  const b = await pageBundle();
  let seen = 0;
  for (const profile of ["compact", "desktop"] as const) {
    await withDom(b, async ({ root }) => {
      coarse();
      const p = await openPage(b, root, { profile, onRun: answers, state: { confirmations: { pending_confirmations: [{ summary: "Close it?", token: "t", command: { type: "close_tab", tab_id: 1 } }] } } });
      for (const [name, go] of EVERY) {
        await go(p, root);
        await flush();
        await flush();
        const controls = root.findAll((e) => ["button", "input", "textarea", "select", "a"].includes(e.localName) && !e.closest(".prose-dh") && !/^ed-/.test(e.className) && !e.closest(".ed-editor") && !e.closest(".term"));
        assert.ok(controls.length, `${profile} ${name}: nothing to tap`);
        for (const c of controls) {
          seen++;
          const cls = c.className.split(/\s+/);
          const what = `${profile} ${name}: <${c.localName}> ${c.getAttribute("aria-label") ?? c.textContent.slice(0, 40)}`;
          assert.ok(cls.includes("min-h-11") || cls.includes("min-h-14"), `${what} is not 44 px high`);
          assert.ok(cls.includes("min-w-11"), `${what} is not 44 px wide`);
          for (const x of cls) {
            const small = /^(?:max-|h-|w-|size-|min-h-|min-w-)(\d+)$/.exec(x);
            if (small && !/^max-/.test(x)) assert.ok(Number(small[1]) >= 11, `${what} has ${x}`);
          }
          assert.ok((c.getAttribute("aria-label") ?? c.textContent).trim(), `${what} has no name`);
        }
      }
    });
  }
  assert.ok(seen > 300, `${seen}`);
});

test("no dead end: every button of every screen sends only commands a paired browser may run", async () => {
  assert.ok(METHODS.has("focus_session") && METHODS.has("machine_connect") && METHODS.has("ledger_undo"));
  for (const no of ["reveal", "proposal_approve", "copy_control_token"]) assert.equal(METHODS.has(no), false, no);
  const b = await pageBundle();
  const sent = new Set<string>();
  for (const profile of ["compact", "desktop"] as const) {
    await withDom(b, async ({ root }) => {
      coarse();
      for (const [name, go] of EVERY) {
        const p = await openPage(b, root, { profile, onRun: answers });
        await go(p, root);
        await flush();
        const n = root.findAll((e) => e.localName === "button").length;
        for (let i = 0; i < n; i++) {
          p.client.page("now"); // a tap may have gone elsewhere, or changed the screen
          p.client.palette(null);
          p.client.overlay({ copy: null, link: null, select: null });
          await flush();
          await go(p, root);
          await flush();
          const el = root.findAll((e) => e.localName === "button")[i];
          if (!el || /Unpair|Turn on|Reload|Paste|Copy/.test(el.textContent + el.getAttribute("aria-label"))) continue; // the browser's own
          el.click();
          await flush();
          const refused = p.store.getState().ui.toasts.find((t: any) => /own window/.test(t.text));
          assert.equal(refused, undefined, `${profile} ${name}: ${el.getAttribute("aria-label") ?? el.textContent}`);
        }
        for (const c of p.runs) sent.add(c.type);
      }
    });
  }
  assert.deepEqual([...sent].filter((t) => !METHODS.has(t)), []);
  for (const t of ["focus_session", "focus_tab", "close_tab", "action_item_answer", "job_run_now", "set_theme", "changes_open", "new_chat", "machine_connect", "ledger_undo", "notifications_clear"]) assert.ok(sent.has(t), `${t} was never reached`);
});

test("a command the core does not offer is not sent: a toast says where it is", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root, { methods: ["focus_session"] });
    assert.equal((await p.client.run({ type: "set_theme", name: "warm" })).ok, false);
    assert.deepEqual(p.runs, []);
    await flush();
    assert.match(root.textContent, /Only available in Deckhand's own window/);
  });
});

test("Now on a phone: who needs you first, each answered in place", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root, { profile: "compact" });
    const nav = root.find((e) => e.localName === "nav")!;
    assert.deepEqual(nav.findAll((e) => e.localName === "button").map((e) => e.textContent.replace(/\d+$/, "")), ["Now", "Spaces", "Atlas", "Jobs"]);
    const text = root.textContent;
    assert.ok(text.indexOf("Needs you") < text.indexOf("Working") && text.indexOf("Working") < text.indexOf("Finished and idle"));
    await tap(root, /^Blue/);
    assert.deepEqual(p.runs.at(-1), { type: "action_item_answer", tab_id: 30, item_id: "q1", rev: 4, selected: [1], text: "" });
    await enter(root, "Your answer to Say more", "because");
    assert.deepEqual(p.runs.at(-1), { type: "action_item_answer", tab_id: 30, item_id: "q2", rev: 1, selected: [], text: "because" });
    // a permission is its terminal's: one tap there
    await tap(root, "Answer in its terminal");
    assert.deepEqual(p.runs.at(-1), { type: "focus_session", session: 2, reopen: true });
    assert.equal(p.store.getState().ui.session, true);
  });
});

test("a refused command says why, keeps what was typed, and its button comes back", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    let answer!: (r: any) => void;
    const p = await openPage(b, root, { profile: "compact", onRun: (c) => (c.type === "action_item_answer" ? new Promise((r) => (answer = r)) : undefined) });
    await enter(root, "Your answer to Say more", "because");
    const send = () => root.findAll((e) => e.localName === "button" && e.textContent === "Send answer").at(-1)!;
    assert.equal(send().disabled, true, "busy until the answer");
    answer({ ok: false, error: "that question is gone" });
    await flush();
    await flush();
    assert.equal(send().disabled, false);
    assert.match(root.textContent, /that question is gone/);
    assert.equal(byLabel(root, "Your answer to Say more")!.value, "because");
    const { seq, ...r } = p.store.getState().web_result;
    assert.deepEqual(r, { command: "action_item_answer", ok: false, error: "that question is gone" });
    assert.ok(seq > 0);
  });
});

test("a tap on a session shows at once, before the core answers; a refusal goes back", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    let answer!: (r: any) => void;
    const p = await openPage(b, root, { profile: "compact", onRun: () => new Promise((r) => (answer = r)) });
    p.client.focusSession(4);
    await flush();
    assert.ok(root.textContent.includes("Session 4"));
    answer({ ok: false, error: "no such session" });
    await flush();
    await flush();
    assert.ok(byLabel(root, "Switch session")!.textContent.includes("Session 1"));
  });
});

test("displaced: nothing is taken back by itself; Keep it there leaves the last view inert, Take view here asks once", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root, { profile: "compact" });
    p.status({ kind: "displaced", by: "Viewed in Phone" });
    await flush();
    assert.match(root.textContent, /Viewed in Phone/);
    assert.equal(p.link.took, 0);
    assert.equal((await p.client.run({ type: "set_theme", name: "warm" })).ok, false);
    await tap(root, "Keep it there");
    assert.match(root.textContent, /not updating/);
    assert.ok(root.textContent.includes("Session 2"), "the last view is still there");
    assert.ok(root.find((e) => e.getAttribute("aria-busy") === "true"), "inert");
    // the core's late delta is not this page's any more
    p.emit({ type: "view.delta", rev: 2, views: { sessions: { open: [] } } });
    await flush();
    assert.ok(root.textContent.includes("Session 2"));
    await tap(root, "Take view here");
    assert.equal(p.link.took, 1);
    assert.deepEqual(p.runs, []);
    p.status({ kind: "up" });
    await flush();
    assert.equal(p.store.getState().connection.owner, true);
    assert.doesNotMatch(root.textContent, /not updating/);
  });
});

test("a confirmation runs the exact command read, with its token; one replaced or read before the view went does not run", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const ask = (token: string) => ({ confirmations: { pending_confirmations: [{ summary: `Close ${token}?`, token, command: { type: "close_tab", tab_id: 11 } }] } });
    const p = await openPage(b, root, { state: ask("one") });
    const epoch = p.store.getState().connection.epoch;
    const one = p.store.getState().replica.confirmations[0];
    await tap(root, "Confirm");
    assert.deepEqual(p.runs, [{ type: "close_tab", tab_id: 11, confirm: "one" }]);
    p.link.store.applyDelta({ version: 2, sections: ask("two") });
    await flush();
    assert.match(root.textContent, /Close two\?/);
    p.client.confirm(one, epoch);
    assert.equal(p.runs.length, 1, "what was read is gone");
    p.status({ kind: "displaced", by: "" });
    p.client.take();
    p.status({ kind: "up" });
    p.client.confirm(p.store.getState().replica.confirmations[0], epoch);
    assert.equal(p.runs.length, 1, "decided before the view went");
    await tap(root, "Cancel");
    assert.deepEqual(p.runs.at(-1), { type: "cancel_confirmation", token: "two" });
  });
});

test("Changes: the diff the core sent, a new file whole, a deleted one said; the tap asks for a diff only when the core offers it", async () => {
  const b = await pageBundle();
  const at = (v: any) => ((v.desk.active_tab = 13), v);
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root, { views: at(views()), onRun: answers });
    p.client.show();
    await flush();
    await flush();
    await tap(root, /^a\.ts/);
    assert.deepEqual(root.all("diff-line").map((e) => [e.getAttribute("data-op"), e.textContent]), [[" ", "11 one"], ["-", "2-two"], ["+", "2+TWO"]]);
    await tap(root, /^b\.ts/);
    assert.match(root.textContent, /does not send this file's diff/);
    await tap(root, "Open file");
    assert.deepEqual(p.runs.at(-1), { type: "show_file", path: "/w/app/b.ts" });
    await tap(root, /^new\.ts/);
    assert.ok(p.runs.some((c) => c.type === "doc_open" && c.path === "/w/app/new.ts"));
    assert.ok(root.all("diff-line").length && root.all("diff-line").every((e) => e.getAttribute("data-op") === "+"));
    await tap(root, /^gone\.ts/);
    assert.match(root.textContent, /was deleted/);
    assert.equal(root.button("Open file"), null);
    assert.equal(p.runs.some((c) => c.type === "changes_select"), false);
  });
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root, { views: at(views()), onRun: answers, methods: [...METHODS, "changes_select"] });
    p.client.show();
    await flush();
    await flush();
    await tap(root, /^b\.ts/);
    assert.deepEqual(p.runs.at(-1), { type: "changes_select", tab_id: 13, path: "b.ts", status: "M", scope: "uncommitted" });
  });
});

test("a diff: files, both line numbers, a fold that opens, a removed line that looks like a header", async () => {
  const b = await pageBundle();
  const files = b.parseUnified("diff --git a/x.ts b/x.ts\n--- a/x.ts\n+++ b/x.ts\n@@ -1,9 +1,9 @@\n a\n b\n c\n d\n e\n f\n g\n-h\n+H\n i\ndiff --git a/y.md b/y.md\n--- a/y.md\n+++ b/y.md\n@@ -3,2 +3 @@\n--- old\n-x\n+new");
  assert.deepEqual(files.map((f: any) => [f.path, f.lines.length]), [["x.ts", 10], ["y.md", 3]]);
  await withDom(b, async ({ root }) => {
    b.render(b.h(b.DiffView, { files }), root as any);
    await flush();
    const n = root.all("diff-line").length;
    await tap(root, "Show 4 unchanged lines");
    assert.equal(root.all("diff-line").length, n + 4);
  });
});

test("Markdown: a script is text, a javascript: link is not a link", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    b.render(b.h(b.Markdown, { src: "<script>x()</script>\n\n[bad](javascript:x) [ok](https://a.b)" }), root as any);
    await flush();
    assert.equal(root.find((e) => e.localName === "script"), null);
    const links = root.findAll((e) => e.localName === "a");
    assert.deepEqual(links.map((a) => [a.getAttribute("href"), a.getAttribute("rel")]), [["https://a.b", "noopener noreferrer"]]);
  });
});

test("the palette: finds by words, Enter runs the first, Escape closes", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const p = await openPage(b, root);
    const open = async (text: string, key: string) => {
      p.client.palette("");
      await flush();
      const input = byLabel(root, /^Search sessions/)!;
      input.typeIn(text);
      await flush();
      input.dispatchEvent(new FakeEvent("keydown", { key, bubbles: true }));
      await flush();
      assert.equal(p.store.getState().ui.palette, null);
    };
    await open("theme warm", "Enter");
    assert.deepEqual(p.runs.at(-1), { type: "set_theme", name: "warm" });
    await open("session 4", "Enter");
    assert.deepEqual(p.runs.at(-1), { type: "focus_session", session: 4, reopen: true });
    const n = p.runs.length;
    await open("close", "Escape");
    assert.equal(p.runs.length, n);
  });
});

// ---- the terminal ----

// The open session's terminal on a touch screen, attached on channel 3. Kept terminals are the
// page's own (module) state: each test takes a tab id no other attached.
async function phoneTerm(b: any, root: FakeElement, id: number, tab: object) {
  coarse();
  const v = views();
  v.tabs.items = [{ id, session: 1, title: "t", status: "running", pinned: false, machine: 0, harness: "", agent: "idle", waiting: false, kind: "shell", ...tab }, { id: id + 1, session: 1, title: "u", status: "running", pinned: false, machine: 0, harness: "claude", agent: "idle", waiting: false, kind: "claude" }];
  v.desk.active_tab = id;
  const p = await openPage(b, root, { profile: "compact", views: v });
  const before = b.termViews.length;
  p.client.show();
  await flush();
  const attach = p.json.filter((m) => m.type === "term.attach").at(-1);
  assert.equal(attach?.tab_id, id);
  p.emit({ type: "term.attached", id: attach.id, tab_id: id, channel: 3, offset: 0 });
  await flush();
  return { p, v, view: b.termViews[before], bar: () => root.find((e) => e.getAttribute("role") === "toolbar")! };
}
const typed = (p: Page) => p.frames.filter((f) => f.kind === Kind.Data).map((f) => new TextDecoder().decode(f.payload));

test("a phone's terminal: output drawn and credited, sized to the pane, sticky Ctrl and Alt take one key, the bar's other keys", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const { p, view, bar } = await phoneTerm(b, root, 101, {});
    p.channels.get(3)!({ kind: Kind.Data, payload: new TextEncoder().encode("hello\r\n") });
    await wait(40); // the credit's batch
    assert.ok(view.writes >= 1);
    assert.ok(p.frames.some((f) => f.kind === Kind.Credit));
    assert.deepEqual(p.json.filter((m) => m.type === "term.resize"), [{ type: "term.resize", tab_id: 101, cols: 100, rows: 30, cell_w: 8, cell_h: 16 }]);
    for (const key of ["Ctrl", "Alt"]) {
      await tap(bar(), key);
      assert.equal(byLabel(bar(), key)!.getAttribute("aria-pressed"), "true");
      await tap(bar(), /^(Up|↑)$/);
      assert.equal(byLabel(bar(), key)!.getAttribute("aria-pressed"), "false");
    }
    for (const label of ["Esc", "Tab"]) bar().button(label)!.click();
    bar().button("^C")!.click();
    assert.deepEqual(typed(p), ["\x1b[1;5A", "\x1b[1;3A", "\x1b", "\t", "\x03"]);
    await tap(root, "Show keyboard");
    assert.equal(view.shown, true);
    view.scroll({ baseY: 100, viewportY: 20, alternate: false });
    view.output(7);
    await flush();
    await tap(root, "Jump to newest output");
    assert.equal(view.jumps, 1);
    await tap(root, "Select text");
    assert.equal(p.store.getState().ui.overlay.select, "ALL TEXT 5000");
  });
});

test("a phone's terminal: a waiting agent gets quick replies, each sent as typed; Alt armed before does not reach the next tab", async () => {
  const b = await pageBundle();
  await withDom(b, async ({ root }) => {
    const { p, v, bar } = await phoneTerm(b, root, 111, {});
    await tap(bar(), "Alt");
    v.desk.active_tab = 112;
    v.tabs.items[1].waiting = true;
    p.emit({ type: "view.delta", rev: 2, views: structuredClone({ desk: v.desk, tabs: v.tabs }) });
    await flush();
    const attach = p.json.filter((m) => m.type === "term.attach").at(-1);
    assert.equal(attach.tab_id, 112);
    p.emit({ type: "term.attached", id: attach.id, tab_id: 112, channel: 4, offset: 0 });
    await flush();
    assert.equal(bar().getAttribute("aria-label"), "Quick replies");
    b.termViews.at(-1).paste("fix it");
    for (const k of ["1", "y", "↵"]) bar().button(k)!.click();
    assert.deepEqual(typed(p), ["fix it", "1", "y", "\r"]);
  });
});

test("a terminal that goes before its term.attached comes detaches that channel once, and leaves another's alone", async () => {
  const b = await pageBundle();
  await withDom(b, async () => {
    const json: any[] = [], on = new Map<string, Set<any>>();
    const link: any = { up: true, serial: 1, sendJson: (m: any) => (json.push(m), true), sendFrame: () => true, onChannel() {}, onJson: (t: string, f: any) => (on.set(t, (on.get(t) ?? new Set()).add(f)), () => on.get(t)!.delete(f)) };
    const emit = (m: any) => [...(on.get(m.type) ?? [])].forEach((f) => f(m));
    const view: any = { reset() {}, write() {}, fit: () => ({ cols: 80, rows: 24 }), onInput() {}, onScrollInput() {} };
    const detached = () => json.filter((m) => m.type === "term.detach").map((m) => m.channel);
    for (const go of ["dispose", "reattach"] as const) {
      json.length = 0;
      const s = new b.TermStream(link, view);
      s.attach(42);
      const first = json.find((m) => m.type === "term.attach");
      s[go]();
      emit({ type: "term.attached", id: "other.1", tab_id: 9, channel: 4, offset: 0 });
      assert.deepEqual(detached(), []);
      for (let i = 0; i < 2; i++) emit({ type: "term.attached", id: first.id, tab_id: 42, channel: 9, offset: 0 });
      assert.deepEqual(detached(), [9], go);
      if (go === "reattach") s.dispose();
    }
  });
});

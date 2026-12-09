// Settings in a browser, v0.23.1 polish: Skills, Subagents, Policies and Mods as a master-detail
// (settings/MasterDetail.tsx) per width (desktop, tablet = app.compact, phone = app.phone), the
// detail's sticky header holding its actions (the Mac's own greyed with "At your Mac"), the Archived
// lists, the skill filters ("All" leaves archived out), the copy fixes, and Sessions › Folders'
// "Missing project folders: N · Remove…" (projects_forget_missing).
//
// Only strings, numbers and booleans go to assert: a fake-DOM node is never an assert's value
// (fakedom.ts hideLinks keeps one cheap to inspect, but a failing diff on a deep tree is still big).
// Every FakeElement hides its links (parentNode, childNodes, ownerDocument) with hideLinks.

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { FakeEvent, flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { SettingsPage } from "./Settings.tsx";
  export { openSettingsSection } from "./settingsNav.ts";
`;
const text = (el: FakeElement | null | undefined) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");
const has = (el: FakeElement | null | undefined) => !!el;

const SECTIONS = [
  ["appearance", "General & Appearance"],
  ["sessions", "Sessions, Folders & Safety"],
  ["subagents", "Subagents"],
  ["skills", "Skills"],
  ["policies", "Policies & Guardrails"],
  ["mods", "Extensions & Mods"],
];
const AUTHORED = new Set(["subagents", "skills", "policies"]);
const setting = (id: string, section: string, card: string, label: string) => ({ id, section, card, label, hint: "", keywords: "", kind: "button", web: true, here: false, applies: "", choices: [], value: "", show: true, button: "Change…", items: [] });
const webset = {
  sections: SECTIONS.map(([id, name]) => ({ id, name, group: "G", note: "", empty: AUTHORED.has(id) ? "Manage this in Deckhand on your Mac." : "" })),
  settings: [setting("chats_dir", "sessions", "Folders", "Chats folder…")],
};

const skill = (name: string, over: object = {}) => ({ name, description: `${name} does things`, status: "active", created_by: "user", version: 2, usage_count: 3, scope_harnesses: [], scope_projects: [], assets: {}, shadowed_by: [], path: `/n/skills/${name}/SKILL.md`, ...over });
const SKILLS = {
  deckhand_skills: [
    skill("release-notes", { locked: true }),
    skill("learned-one", { created_by: "agent" }),
    skill("adopted-one", { created_by: "adopted" }),
    skill("old-one", { status: "stale" }),
    skill("gone-one", { status: "archived", created_by: "agent" }),
  ],
  native_skills: [{ name: "native-one", description: "a claude skill", harness: "claude", account: "default", source_path: "/h/.claude/skills/native-one", can_remove: true }],
};
const ADOPTIONS = {
  adoptions: [
    { id: "rm1", kind: "native_skill_removed", harness: "claude", account: "default", source_path: "/h/.claude/skills/was-native", ts: 1_700_000_000 },
    { id: "rm2", kind: "skill_removed", harness: "deckhand", source_path: "/n/skills/was-deckhand", ts: 1_700_100_000 },
    { id: "rm3", kind: "native_skill_removed", source_path: "/h/.claude/skills/came-back", ts: 1_700_000_000, restored: true },
    { id: "ad1", kind: "instructions", source_path: "/h/.claude/CLAUDE.md", ts: 1_700_000_000 },
  ],
};
const prof = (role: string, over: object = {}) => ({ role, slug: role, title: `The ${role} title`, is_builtin: false, scope_kind: "global", model: "openai/gpt", text: `---\nname: ${role}\n---\nbody`, ...over });
const SUBAGENTS = { profiles: [prof("reviewer", { is_builtin: true }), prof("my-helper", { skills: ["release-notes"], mcp_servers: ["github"], harnesses: ["claude"] })], custom_files: [], templates: [] };
const POLICIES = { count: 1, policies: [{ id: "p1", kind: "exact_retry_blocker", enabled: true, threshold: 3, max_triggers_per_session: 2, scope_projects: "", scope_harnesses: "claude,codex", scope_models: "", why: "loops" }] };

function answers(over: Record<string, any> = {}) {
  return (c: any) => {
    if (c.type in over) return over[c.type];
    switch (c.type) {
      case "skills_inventory":
        return { ok: true, data: SKILLS };
      case "adoption_list":
        return { ok: true, data: ADOPTIONS };
      case "subagent_profiles_get":
        return { ok: true, data: SUBAGENTS };
      case "policy_list":
        return { ok: true, data: POLICIES };
      case "mod_list":
        return { ok: true, data: { mods: [{ id: "m1", name: "Mod One", status: "active", version: "1", caps: ["ui"], errors: 0 }] } };
    }
    return { ok: true, data: {} };
  };
}

async function open(bundle: any, root: FakeElement, app: any, section: string) {
  bundle.openSettingsSection(app, section);
  bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
  await flush();
  await flush();
}
const rowTitles = (root: FakeElement) => root.all("set-md-row").map((r) => text(r.one("set-md-row-title")));
const chip = (root: FakeElement, label: string) => root.find((el) => el.hasClass("set-md-chip") && text(el) === label);
const row = (root: FakeElement, title: string) => root.all("set-md-row").find((r) => text(r.one("set-md-row-title")) === title);
const headActions = (root: FakeElement) => (root.one("set-md-head")?.findAll((el) => el.localName === "button") ?? []).map((b) => ({ label: text(b), disabled: b.disabled, title: b.getAttribute("title") ?? "" }));

test("Skills (desktop): list and detail panes, the body stops scrolling, the sticky header holds the actions greyed At your Mac", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "skills");
    assert.ok(root.one("set-body")!.hasClass("md"), "the page body is the master-detail's frame");
    const md = root.one("set-md")!;
    assert.equal(md.getAttribute("data-layout"), "desktop");
    assert.ok(has(md.one("set-md-list")) && has(md.one("set-md-detail")), "both panes");
    // "All": archived skills are left out, as the window does
    assert.deepEqual(rowTitles(root), ["release-notes", "learned-one", "adopted-one", "old-one", "native-one"]);
    // the first is shown; its header (title, badges, actions) sits on top of the detail
    const head = root.one("set-md-head")!;
    assert.equal(head.parentNode === root.one("set-md-detail"), true, "the header is the detail pane's own, first child");
    assert.equal(text(head.one("set-md-title")), "release-notes");
    assert.match(text(head), /Locked/);
    assert.deepEqual(headActions(root), [{ label: "Delete…", disabled: true, title: "At your Mac" }]);
    assert.match(text(head.one("set-md-actions")), /At your Mac/);
    // more information per item
    const facts = text(root.one("set-md-facts"));
    for (const f of ["Created by", "You", "Status", "Active", "Version", "v2", "Uses", "3 uses", "Last used", "Never", "Harnesses", "All harnesses", "Projects", "All projects", "Path", "/n/skills/release-notes/SKILL.md"]) assert.ok(facts.includes(f), `the facts say ${f}`);
    // a native skill: Adopt… and Delete…, at the Mac
    row(root, "native-one")!.click();
    await flush();
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Adopt…:true", "Delete…:true"]);
  });
});

test("Skills: the window's filters (Stale, Archived, Atlas learned = created_by agent); Archived lists archived and removed skills read-only", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "skills");
    assert.deepEqual(root.all("set-md-chip").map(text), ["All", "Deckhand", "Native", "Atlas learned", "Shadowed", "Stale", "Archived"]);
    chip(root, "Deckhand")!.click();
    await flush();
    assert.deepEqual(rowTitles(root), ["release-notes", "learned-one", "adopted-one", "old-one"]);
    chip(root, "Atlas learned")!.click();
    await flush();
    assert.deepEqual(rowTitles(root), ["learned-one"], "created_by agent only (not adopted), archived left out");
    chip(root, "Stale")!.click();
    await flush();
    assert.deepEqual(rowTitles(root), ["old-one"]);
    chip(root, "Archived")!.click();
    await flush();
    assert.deepEqual(rowTitles(root), ["gone-one", "was-deckhand", "was-native"], "archived, then removed (newest first); a restored one is gone");
    assert.deepEqual(root.all("set-md-group").map(text), ["Archived", "Removed"]);
    const wasNative = text(row(root, "was-native"));
    assert.match(wasNative, /Native/);
    assert.match(wasNative, /Removed /);
    assert.match(text(row(root, "was-deckhand")), /Deckhand/);
    assert.equal(text(root.one("set-md-title")), "gone-one");
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}:${a.title}`), ["Restore:true:At your Mac", "Delete permanently…:true:At your Mac"]);
    row(root, "was-native")!.click();
    await flush();
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Restore:true", "Delete permanently…:true"]);
    assert.ok(root.all("set-md-row").every((r) => r.hasClass("dim")), "archived rows are dimmed");
    // read-only: only reads went out
    assert.deepEqual([...new Set(commands.map((c) => c.type))].sort(), ["adoption_list", "skills_inventory", "web_settings"]);
  });
});

test("Skills (tablet, 761-1080 px): the same two panes with the narrower list", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers() });
    app.compact = true;
    await open(bundle, root, app, "skills");
    const md = root.one("set-md")!;
    assert.equal(md.getAttribute("data-layout"), "tablet");
    assert.ok(md.hasClass("tablet"));
    assert.ok(has(md.one("set-md-list")) && has(md.one("set-md-detail")));
  });
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  assert.match(css, /\.set-md \{[^}]*grid-template-columns: 320px minmax\(0, 1fr\)/);
  assert.match(css, /\.set-md\.tablet \{[^}]*grid-template-columns: 240px/);
  assert.match(css, /@media \(min-width: 761px\) and \(max-width: 1080px\) \{[^@]*\.set-md \{ grid-template-columns: 240px/);
});

test("Skills (phone): the list screen, then an item's screen with Back in the phone bar; the actions stay in a sticky header", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "skills");
    let md = root.one("set-md")!;
    assert.equal(md.getAttribute("data-layout"), "phone");
    assert.ok(has(md.one("set-md-list")) && !has(md.one("set-md-detail")), "the list alone");
    assert.equal(text(root.one("bar-title")), "Skills");
    // the list scrolled down: the item's screen starts at its top, Back returns to the same place
    const body = root.one("set-body")! as any;
    body.scrollTo = (_x: number, y: number) => (body.scrollTop = y);
    body.scrollTop = 240;
    body.dispatchEvent(new FakeEvent("scroll"));
    row(root, "learned-one")!.click();
    await flush();
    await flush(); // the phone bar's item, then its scroll (effects)
    md = root.one("set-md")!;
    assert.ok(!has(md.one("set-md-list")) && has(md.one("set-md-detail")), "the item alone");
    assert.equal(body.scrollTop, 0, "the item from its top");
    assert.equal(text(root.one("bar-title")), "learned-one");
    assert.equal(has(root.one("set-heading")) || has(root.one("set-search")), false, "the item's screen has no heading or search");
    assert.ok(has(root.one("set-md-item")), "the item's screen is marked (its page bars hidden by app.css)");
    for (const bar of root.all("atlas-panel-bar")) assert.equal((bar.parentNode as FakeElement).hasClass("set-md-page"), true, "a page bar the rule hides");
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Delete…:true"]);
    root.find((el) => el.localName === "button" && el.getAttribute("aria-label") === "Back")!.click();
    await flush();
    await flush();
    assert.equal(text(root.one("bar-title")), "Skills");
    assert.ok(has(root.one("set-md-list")) && !has(root.one("set-md-detail")), "back at the list");
    assert.equal(body.scrollTop, 240, "Back keeps the list's position");
    assert.equal(rowTitles(root).length, 5);
  });
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  assert.match(css, /\.set-md-head \{[^}]*position: sticky; top: 0/);
  assert.match(css, /\.settings-phone \.set-md-row \{[^}]*min-height: var\(--tap\)/);
  assert.match(css, /\.settings-phone \.set-md-chip \{[^}]*min-height: var\(--tap\)/);
  assert.match(css, /\.settings-phone \.set-md-head \.btn\.small \{[^}]*min-height: var\(--tap\)/);
  assert.match(css, /--tap: 44px/);
  assert.match(css, /\.settings-phone \.set-md-item \.set-md-page > \.atlas-panel-bar \{ display: none; \}/);
  assert.match(css, /\.settings-phone \.set-row\.missing-projects \.btn \{[^}]*min-height: var\(--tap\)/);
  // long text: in the detail's own scroll, never a scroller of its own; the panes scroll on their own
  assert.match(css, /\.set-md-long \{/);
  assert.doesNotMatch(css, /\.set-md-long \{[^}]*(max-height|overflow:|overflow-y|overscroll-behavior)/);
  assert.match(css, /\.set-md-list, \.set-md-detail \{[^}]*overflow-y: auto/);
  assert.match(css, /\.set-col\.md \{[^}]*width: min\(1280px, 100%\)/);
});

test("Subagents: rows lead with the slug; details carry model, thinking, harnesses, skills and MCP; Archived from the reply", async () => {
  const bundle = await loadBundle(EXPORTS);
  const archived = [{ ...prof("old-helper"), archived_ts: 1_700_000_000 }];
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers({ subagent_profiles_get: { ok: true, data: { ...SUBAGENTS, archived } } }) });
    await open(bundle, root, app, "subagents");
    assert.deepEqual(rowTitles(root), ["reviewer", "my-helper"], "slugs, not titles");
    assert.deepEqual(root.all("set-md-chip").map(text), ["All", "Built-in", "Global", "Project", "Native", "Archived (1)"]);
    row(root, "my-helper")!.click();
    await flush();
    assert.equal(text(root.one("set-md-title")), "my-helper");
    const facts = text(root.one("set-md-facts"));
    for (const f of ["Slug", "Title", "The my-helper title", "Model", "openai/gpt", "Thinking", "Harnesses", "Claude", "Skills", "release-notes", "MCP", "github"]) assert.ok(facts.includes(f), `the facts say ${f}`);
    assert.ok(has(root.one("set-md-long")), "its .md, all of it");
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Clone…:true", "Delete…:true"]);
    chip(root, "Archived (1)")!.click();
    await flush();
    assert.deepEqual(rowTitles(root), ["old-helper"]);
    assert.match(text(root.all("set-md-row")[0]), /Archived /);
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Restore:true", "Delete permanently…:true"]);
  });
  // an older core: no `archived` in the reply means none
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "subagents");
    chip(root, "Archived")!.click();
    await flush();
    assert.equal(root.all("set-md-row").length, 0);
    assert.match(text(root.one("set-md-list")), /No archived subagents\./);
  });
});

test("Policies: no \"(pi only)\"; a master-detail whose header holds Edit and Disable at the Mac; the empty line", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "policies");
    const body = text(root.one("set-body"));
    assert.match(body, /Runtime Policies & Guardrails/);
    assert.doesNotMatch(body, /pi only/);
    assert.match(body, /pi, Claude Code and Codex/);
    assert.equal(text(root.one("set-md-title")), "p1");
    assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}`), ["Edit:true", "Disable:true"]);
    const facts = text(root.one("set-md-facts"));
    assert.match(facts, /KindExact retry blocker/, "a friendly kind");
    assert.match(facts, /HarnessesClaude Code, Codex/);
    assert.match(facts, /ProjectsAll projects/);
    assert.match(text(root.one("set-md-head")), /Exact retry blocker/, "the kind in the header");
    assert.match(text(root.one("set-md-detail")), /After 3 identical tool calls in a row, Deckhand sends the agent a short reminder to read the error before retrying\./, "what it does");
    assert.equal(text(root.all("set-md-row")[0].one("set-md-row-sub")), "Exact retry blocker");
  });
  // a guardrail: its rule by name, and what it does
  await withDom(bundle, async ({ root }) => {
    const guard = { id: "g1", kind: "command_guard", rule: "prefer_rg_over_grep", enabled: true, threshold: 1, max_triggers_per_session: 3, scope_projects: "/u/app", scope_harnesses: "", scope_models: "" };
    const { app } = makeApp({ sections: { webset }, onRun: answers({ policy_list: { ok: true, data: { count: 1, policies: [guard] } } }) });
    await open(bundle, root, app, "policies");
    assert.equal(text(root.all("set-md-row")[0].one("set-md-row-sub")), "Command guardrail · Prefer rg over grep");
    const facts = text(root.one("set-md-facts"));
    assert.match(facts, /RulePrefer rg over grep/);
    assert.match(facts, /HarnessesAll: pi, Claude Code and Codex/);
    assert.match(facts, /Projectsapp/);
    assert.match(text(root.one("set-md-detail")), /Steps in when an agent runs a command this rule covers: prefer rg over grep\./);
    assert.doesNotMatch(text(root.one("set-md-detail")), /command_guard|prefer_rg_over_grep/, "no raw ids");
  });
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers({ policy_list: { ok: true, data: { count: 0, policies: [] } } }) });
    await open(bundle, root, app, "policies");
    assert.match(text(root.one("set-md-list")), /No runtime policies yet\. Create one at your Mac\./);
    assert.doesNotMatch(text(root.one("set-body")), /pi only|pi runtime/);
  });
});

test("Mods: a master-detail whose header Disable sends mod_disable (a browser may)", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { webset }, onRun: answers() });
    await open(bundle, root, app, "mods");
    assert.equal(root.one("set-md")!.getAttribute("data-md"), "Mods");
    assert.equal(text(root.one("set-md-title")), "Mod One");
    root.one("set-md-head")!.find((el) => el.localName === "button" && text(el) === "Disable")!.click();
    await flush();
    assert.ok(commands.some((c) => c.type === "mod_disable" && c.id === "m1"));
  });
});

// ---- Sessions › Folders: Missing project folders ----

const project = (id: number, cwd: string, over: object = {}): any => ({ id, machine: 0, group: "projects", name: cwd.split("/").pop(), cwd, label: cwd, ...over });
const PROJECTS = [
  project(1, "/u/app"),
  project(2, "/u/gone-a", { missing: true }),
  project(3, "/u/gone-b", { missing: true }),
  project(4, "/u/gone-pinned", { missing: true }),
  project(5, "/u/gone-open", { missing: true }),
  project(6, "/r/gone-remote", { missing: true, machine: 2 }),
];
const projState = (projects: any[]) => ({
  webset,
  projects: { projects },
  sessions: { open_sessions: [{ id: 9, machine: 0, agent: "pi", pi_session_id: "", project_id: 5, cwd: "/u/gone-open", active_tab: 0, title: "" }], current_session: 0, home: 0 },
  view: { sidebar: { pinned_projects: ["/u/gone-pinned"] } },
});
const CONFIRM = "Remove 2 missing projects from Deckhand's list? Their session history stays on disk; a project comes back if its folder does.";

test("Sessions › Folders: Missing project folders: N (local, not pinned, not open) · Remove… asks in the row, then sends projects_forget_missing", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands, toasts } = makeApp({ sections: projState(PROJECTS), onRun: answers({ projects_forget_missing: { ok: true, data: { ok: true, removed: 2 } } }) });
    await open(bundle, root, app, "sessions");
    const rowEl = () => root.find((el) => el.getAttribute("data-row") === "missing-projects");
    assert.ok(has(rowEl()), "the row shows");
    assert.equal(rowEl()!.closest(".set-card")?.one("set-card-title")?.textContent, "FOLDERS", "in the Folders card");
    assert.match(text(rowEl()), /^Missing project folders: 2/);
    rowEl()!.find((el) => el.localName === "button" && text(el) === "Remove…")!.click();
    await flush();
    assert.ok(text(rowEl()).includes(CONFIRM), "the confirmation, inline");
    assert.equal(commands.some((c) => c.type === "projects_forget_missing"), false, "nothing sent before the confirmation");
    assert.equal(toasts.length, 0);
    rowEl()!.find((el) => el.localName === "button" && text(el) === "Remove 2")!.click();
    await flush();
    const sent = commands.filter((c) => c.type === "projects_forget_missing");
    assert.equal(sent.length, 1);
    assert.deepEqual(sent[0].cwds, ["/u/gone-a", "/u/gone-b"], "the listed folders, and only those");
    assert.deepEqual(toasts, ["Removed 2 missing projects from Deckhand's list"], "the core's count, after its reply");
  });
  // Cancel sends nothing
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: projState(PROJECTS), onRun: answers() });
    await open(bundle, root, app, "sessions");
    root.button("Remove…")!.click();
    await flush();
    root.find((el) => el.getAttribute("data-row") === "missing-projects")!.find((el) => el.localName === "button" && text(el) === "Cancel")!.click();
    await flush();
    assert.equal(commands.some((c) => c.type === "projects_forget_missing"), false);
    assert.ok(has(root.button("Remove…")));
  });
});

test("Sessions › Folders: a failed projects_forget_missing makes exactly one toast; none missing hides the row", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, toasts } = makeApp({ sections: projState(PROJECTS), onRun: answers({ projects_forget_missing: { ok: false, error: "unknown command" } }) });
    await open(bundle, root, app, "sessions");
    root.button("Remove…")!.click();
    await flush();
    root.button("Remove 2")!.click();
    await flush();
    assert.deepEqual(toasts, ["unknown command"]);
  });
  await withDom(bundle, async ({ root }) => {
    const none = PROJECTS.filter((p) => !p.missing || p.machine || p.id === 4 || p.id === 5);
    const { app } = makeApp({ sections: projState(none), onRun: answers() });
    await open(bundle, root, app, "sessions");
    assert.equal(has(root.find((el) => el.getAttribute("data-row") === "missing-projects")), false);
    assert.ok(text(root.one("set-body")).includes("Chats folder"), "the Folders card is there");
  });
});

// ---- the window's wording (v0.23.1 parity) ----

const NOW = Math.floor(Date.now() / 1000);

test("Skills: the Deckhand badge (Created by You), Sync updated files at the Mac, Scope unreadable, Link, and dates without this year", async () => {
  const bundle = await loadBundle(EXPORTS);
  const inv = {
    deckhand_skills: [
      skill("synced", { assets: { has_assets: true, dirty: true, file_count: 2 } }),
      skill("bad-scope", { scope_invalid: true }),
      skill("shared", { scope_projects: ["/u/app"], scope_projects_other: 2 }),
    ],
    native_skills: [{ name: "linked", harness: "claude", account: "default", source_path: "/h/.claude/skills/linked", is_symlink: true }],
  };
  const adoptions = { adoptions: [{ id: "new", kind: "skill_removed", source_path: "/n/skills/this-year", ts: NOW }, { id: "old", kind: "skill_removed", source_path: "/n/skills/long-ago", ts: 1_600_000_000 }] };
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers({ skills_inventory: { ok: true, data: inv }, adoption_list: { ok: true, data: adoptions } }) });
    await open(bundle, root, app, "skills");
    assert.equal(text(root.find((el) => el.localName === "h3")), "Skills", "the page's heading, as native (not Unified Skills)");
    const head = text(root.one("set-md-head"));
    assert.match(head, /Deckhand/);
    assert.doesNotMatch(head, /User/);
    assert.match(text(root.one("set-md-facts")), /Created byYou/);
    assert.deepEqual(headActions(root), [
      { label: "Sync updated files", disabled: true, title: "At your Mac" },
      { label: "Delete…", disabled: true, title: "At your Mac" },
    ]);
    const body = text(root.one("set-md-detail"));
    assert.match(body, /Its files changed since they were last synced to your harnesses: Sync updated files\./);
    assert.doesNotMatch(body, /Sync Updated/);
    assert.match(text(row(root, "bad-scope")), /Scope unreadable/);
    assert.doesNotMatch(text(row(root, "synced")), /Scope unreadable/);
    assert.match(text(row(root, "linked")), /Link/);
    row(root, "linked")!.click();
    await flush();
    assert.match(text(root.one("set-md-head")), /Link/);
    assert.doesNotMatch(text(root.one("set-md-head")), /Symlink/);
    row(root, "shared")!.click();
    await flush();
    assert.match(text(root.one("set-md-facts")), /Projectsapp \(\+2 more\)/);
    chip(root, "Archived")!.click();
    await flush();
    const year = String(new Date().getFullYear());
    const thisYear = text(row(root, "this-year"));
    assert.match(thisYear, /Removed /);
    assert.ok(!thisYear.includes(year), `no year this year: ${thisYear}`);
    assert.match(text(row(root, "long-ago")), /2020/, "another year's has it");
  });
});

test("Subagents: the model in the header, the title under it, a lint count on rows, Archived (N)", async () => {
  const bundle = await loadBundle(EXPORTS);
  const archived = [{ ...prof("old-helper"), archived_ts: 1_700_000_000 }];
  const linty = prof("linty", { text: "---\nname: linty\nmode: boss\nthinking: turbo\n---\nbody" });
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers({ subagent_profiles_get: { ok: true, data: { ...SUBAGENTS, profiles: [...SUBAGENTS.profiles, linty], archived } } }) });
    await open(bundle, root, app, "subagents");
    assert.deepEqual(root.all("set-md-chip").map(text), ["All", "Built-in", "Global", "Project", "Native", "Archived (1)"]);
    assert.match(text(row(root, "linty")), /2 lint/);
    assert.doesNotMatch(text(row(root, "my-helper")), /lint/);
    row(root, "my-helper")!.click();
    await flush();
    const head = root.one("set-md-head")!;
    assert.match(text(head), /openai\/gpt/, "the model badge");
    assert.equal(text(head.one("set-md-subtitle")), "The my-helper title", "the title is the header's subtitle");
  });
});

test("Mods: while paused, Resume mods shows greyed with At your Mac; not otherwise", async () => {
  const bundle = await loadBundle(EXPORTS);
  const mods = { mods: [{ id: "m1", name: "Mod One", status: "active", version: "1", caps: [], errors: 0 }] };
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { webset }, onRun: answers({ mod_list: { ok: true, data: { ...mods, paused: true } } }) });
    await open(bundle, root, app, "mods");
    const resume = root.button("Resume mods");
    assert.ok(has(resume), "Resume mods shows");
    assert.equal(resume!.disabled, true);
    assert.equal(resume!.getAttribute("title"), "At your Mac");
    assert.match(text(root.one("atlas-panel-bar")), /PausedResume modsAt your Mac/);
    resume!.click();
    await flush();
    assert.equal(commands.some((c) => c.type === "set_mods_paused"), false, "nothing sent");
  });
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers({ mod_list: { ok: true, data: { ...mods, paused: false } } }) });
    await open(bundle, root, app, "mods");
    assert.equal(has(root.button("Resume mods")), false);
  });
});

test("dayLabel: \"Mar 4\" this year, with the year before", async () => {
  const bundle = await loadBundle(`export { dayLabel } from "./settings/MasterDetail.tsx";`);
  const now = new Date(2026, 11, 9);
  const thisYear = bundle.dayLabel(Math.floor(new Date(2026, 2, 4).getTime() / 1000), now);
  const before = bundle.dayLabel(Math.floor(new Date(2025, 2, 4).getTime() / 1000), now);
  assert.ok(!thisYear.includes("2026") && /4/.test(thisYear), thisYear);
  assert.ok(before.includes("2025"), before);
  assert.equal(bundle.dayLabel(0, now), "");
});

// The Settings master-detail's classes are its own: none is a class the Files Markdown preview uses
// (md-body there is the preview's centred, padded document), so neither restyles the other.
test("Settings' master-detail classes never reuse the Markdown preview's", () => {
  const classes = (file: string) => {
    const src = readFileSync(new URL(file, import.meta.url), "utf8");
    const out = new Set<string>();
    for (const m of src.matchAll(/class(?:Name)?=\{?([^>}]*)/g)) for (const t of m[1].match(/[a-z][a-z0-9-]*/g) ?? []) out.add(t);
    return out;
  };
  const preview = new Set<string>();
  for (const f of ["../src/app/Files.tsx", "../src/app/Code.tsx", "../src/app/ImageView.tsx"]) for (const c of classes(f)) if (c.startsWith("md-")) preview.add(c);
  assert.ok(preview.has("md-body") && preview.has("md-doc"), `the preview's classes found: ${[...preview].join(" ")}`);
  const settings = new Set<string>();
  for (const f of ["MasterDetail", "SkillsPage", "SubagentsPage", "PoliciesPage", "ModsList", "MissingProjects", "InstructionsPage"]) for (const c of classes(`../src/app/settings/${f}.tsx`)) settings.add(c);
  assert.ok(settings.has("set-md-body") && settings.has("set-md-row") && settings.has("set-md-head"), "the Settings classes found");
  const both = [...settings].filter((c) => preview.has(c) || c.startsWith("md-"));
  assert.deepEqual(both, [], "a Settings class in the Markdown preview's md- namespace");
  // and the stylesheet: the preview's rules name no Settings class, the Settings rules no preview class
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  for (const c of preview) assert.doesNotMatch(css, new RegExp(`\\.set-md[^{]*\\.${c}\\b`), `a Settings rule styles .${c}`);
  assert.match(css, /\.set-md-body \{/);
  assert.equal((css.match(/^\.md-body \{/gm) ?? []).length, 1, "one .md-body rule: the preview's");
});

test("Mods: Approve or Enable, and Reload, show greyed with At your Mac, as native offers them; Disable and Revert work", async () => {
  const bundle = await loadBundle(EXPORTS);
  const mod = (id: string, over: object) => ({ id, name: id, status: "loaded", version: "1", caps: [], pending_caps: [], errors: 0, hash: "abc", ...over });
  const cases: [object, string[]][] = [
    [mod("loaded", {}), ["Disable:false:", "Revert:false:", "Reload:true:At your Mac"]],
    [mod("off", { status: "disabled" }), ["Revert:false:", "Enable:true:At your Mac"]],
    [mod("off-unapproved", { status: "disabled", hash: "" }), ["Revert:false:"]],
    [mod("pending", { status: "pending_approval" }), ["Disable:false:", "Revert:false:", "Approve:true:At your Mac"]],
  ];
  for (const [m, want] of cases) {
    await withDom(bundle, async ({ root }) => {
      const { app } = makeApp({ sections: { webset }, onRun: answers({ mod_list: { ok: true, data: { mods: [m], paused: false } } }) });
      await open(bundle, root, app, "mods");
      assert.deepEqual(headActions(root).map((a) => `${a.label}:${a.disabled}:${a.title}`), want, (m as any).id);
      assert.equal(/At your Mac/.test(text(root.one("set-md-head"))), want.some((w) => w.endsWith("At your Mac")), (m as any).id);
    });
  }
});

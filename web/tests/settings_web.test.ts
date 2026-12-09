// Settings in a browser: the window's 4 groups and 12 pages (src/core/web_settings.odin sends each
// section's group), the authoring pages shown read-only from the commands a browser may read, and
// Atlas's links to a Settings page (settingsNav.ts).

import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { flush, loadBundle, makeApp, withDom, type FakeElement } from "./fakedom.ts";

const EXPORTS = `
  export { SettingsPage } from "./Settings.tsx";
  export { AtlasPage } from "./AtlasPage.tsx";
  export { openSettingsSection } from "./settingsNav.ts";
`;
const text = (el: FakeElement | null | undefined) => (el ? el.textContent.replace(/\s+/g, " ").trim() : "");

const SECTIONS: Array<[string, string, string]> = [
  ["appearance", "General & Appearance", "Workspace & App"],
  ["sessions", "Sessions, Folders & Safety", "Workspace & App"],
  ["notifications", "Notifications", "Workspace & App"],
  ["agents", "Harnesses & Accounts", "Coding Harnesses & Authoring"],
  ["instructions", "Instructions", "Coding Harnesses & Authoring"],
  ["subagents", "Subagents", "Coding Harnesses & Authoring"],
  ["skills", "Skills", "Coding Harnesses & Authoring"],
  ["atlas", "Atlas & Learning", "Atlas, Autonomy & Automation"],
  ["policies", "Policies & Guardrails", "Atlas, Autonomy & Automation"],
  ["jobs", "Automation & Jobs", "Atlas, Autonomy & Automation"],
  ["mods", "Extensions & Mods", "Atlas, Autonomy & Automation"],
  ["machines", "Machines & Web Access", "Connectivity"],
];
const AUTHORED = new Set(["instructions", "subagents", "skills", "policies"]);
const webset = {
  sections: SECTIONS.map(([id, name, group]) => ({ id, name, group, note: "", empty: AUTHORED.has(id) ? "Manage this in Deckhand on your Mac." : "" })),
  settings: [],
};
const SKILLS = {
  deckhand_skills: [{ name: "release-notes", description: "Write the release notes", status: "active", created_by: "user", scope_harnesses: [], scope_projects: [], assets: {}, shadowed_by: [] }],
  native_skills: [],
};
const answers = (c: any) =>
  c.type === "skills_inventory"
    ? { ok: true, data: SKILLS }
    : c.type === "policy_list"
      ? { ok: true, data: { count: 1, policies: [{ id: "p1", kind: "exact_retry_blocker", enabled: true, threshold: 3, max_triggers_per_session: 2, scope_projects: "", scope_harnesses: "", scope_models: "" }] } }
      : { ok: true, data: {} };

test("Settings (desktop): the window's 4 group headings over its 12 pages, in order; an authoring page is read-only", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { webset }, onRun: answers });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    assert.deepEqual(root.all("set-group-title").map(text), ["WORKSPACE & APP", "CODING HARNESSES & AUTHORING", "ATLAS, AUTONOMY & AUTOMATION", "CONNECTIVITY"]);
    const nav = root.one("set-nav")!;
    const order = nav.findAll((el) => el.hasClass("set-group-title") || el.hasClass("set-nav-item")).map((el) => (el.hasClass("set-group-title") ? `# ${text(el)}` : text(el.one("set-nav-name"))));
    assert.deepEqual(order.filter((x) => !x.startsWith("#")), SECTIONS.map(([, name]) => name), "12 pages in the window's order");
    assert.equal(order.indexOf("# CONNECTIVITY") + 1, order.indexOf("Machines & Web Access"));

    // Skills: the inventory, read-only (the Mac's note first, nothing but the read sent)
    root.all("set-nav-item").find((b) => text(b.one("set-nav-name")) === "Skills")!.click();
    await flush();
    await flush();
    const body = text(root.one("set-body"));
    assert.match(body, /Manage this in Deckhand on your Mac\..*Unified Skills.*release-notes/);
    const chips = root.one("set-body")!.findAll((el) => el.localName === "button" && el.getAttribute("aria-pressed") !== null);
    assert.ok(chips.length >= 2 && chips.filter((b) => b.getAttribute("aria-pressed") === "true").length === 1, "the skill filter chips say which is on");
    assert.deepEqual(commands.map((c) => c.type), ["web_settings", "skills_inventory", "adoption_list"]);
  });
});

test("Settings: a page asked for from elsewhere (Atlas's links) opens there; on a phone the groups head the section list", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app, commands } = makeApp({ sections: { webset }, onRun: answers });
    bundle.openSettingsSection(app, "policies");
    assert.equal(app.route.screen, "settings");
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    await flush();
    assert.equal(text(root.all("set-nav-item").find((b) => b.hasClass("on"))?.one("set-nav-name")), "Policies & Guardrails");
    assert.ok(commands.some((c) => c.type === "policy_list"));
    assert.match(text(root.one("set-body")), /Break identical retry loops/);
    // while it shows, another link moves it
    bundle.openSettingsSection(app, "mods");
    await flush();
    assert.equal(text(root.all("set-nav-item").find((b) => b.hasClass("on"))?.one("set-nav-name")), "Extensions & Mods");
    assert.ok(commands.some((c) => c.type === "mod_list"));
  });
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: { webset }, onRun: answers });
    app.setOverlay({ atlas: true });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    assert.deepEqual(root.all("set-group-title").map(text), ["WORKSPACE & APP", "CODING HARNESSES & AUTHORING", "ATLAS, AUTONOMY & AUTOMATION", "CONNECTIVITY"]);
    assert.equal(root.all("set-nav-row").length, 12);
    bundle.openSettingsSection(app, "skills");
    await flush();
    assert.equal(app.overlay.atlas, false, "the Atlas drawer closes for the Settings screen");
    assert.equal(text(root.one("bar-title")), "Skills");
  });
});

test("Settings: a group heading wraps rather than cutting off, and carries its full name as a title", async () => {
  const css = readFileSync(new URL("../src/app.css", import.meta.url), "utf8");
  const rule = css.match(/\.set-group-title \{[^}]*\}/)?.[0] ?? "";
  assert.ok(rule, "the .set-group-title rule");
  assert.doesNotMatch(rule, /nowrap|ellipsis/);
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ sections: { webset }, onRun: answers });
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    assert.deepEqual(root.all("set-group-title").map((el) => el.getAttribute("title")), ["Workspace & App", "Coding Harnesses & Authoring", "Atlas, Autonomy & Automation", "Connectivity"]);
  });
});

test("Settings (phone): Atlas & Learning's Open Atlas Operations opens the Atlas drawer at Insights", async () => {
  const bundle = await loadBundle(EXPORTS);
  await withDom(bundle, async ({ root }) => {
    const { app } = makeApp({ phone: true, sections: { webset: { ...webset, sections: webset.sections.map((s) => (s.id === "atlas" ? { ...s, empty: "" } : s)) } }, onRun: answers });
    bundle.openSettingsSection(app, "atlas");
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.SettingsPage, { onClose() {} })), root as unknown as Element);
    await flush();
    root.button("Open Atlas Operations →")!.click();
    await flush();
    assert.equal(app.route.screen, "home");
    assert.equal(app.overlay.atlas, true);
    bundle.render(bundle.h(bundle.AppCtx.Provider, { value: app }, bundle.h(bundle.AtlasPage, { phone: true })), root as unknown as Element);
    await flush();
    const on = root.find((el) => el.getAttribute("role") === "tab" && el.getAttribute("aria-selected") === "true");
    assert.match(text(on), /Insights/);
  });
});

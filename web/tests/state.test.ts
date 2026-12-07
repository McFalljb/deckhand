// The replica: state.full then state.delta (src/core/state_wire.odin), and the status dots read
// from it.

import { test } from "node:test";
import assert from "node:assert/strict";
import { atlasInboxBadge, atlasViewOf, isPinnedTab, isTerminalTab, sessionFilesDir, Store, type OpenSession, type Tab } from "../src/state.ts";
import { sessionView, tabView } from "../src/status.ts";

const tab = (id: number, extra: object = {}) => ({
  id,
  machine: 0,
  kind: { shell_tab: {} },
  title: "zsh",
  status: "running",
  agent: "unknown",
  waiting: false,
  question: false,
  unseen: false,
  prog: { state: "none", kind: "none" },
  ...extra,
});

function full() {
  return {
    v: 1,
    type: "state.full",
    version: 10,
    state: {
      projects: { projects: [{ id: 1, machine: 0, group: "none", name: "App", cwd: "/w/app", label: "~/w/app" }], selected_project: 1 },
      sessions: { open_sessions: [{ id: 3, machine: 0, project_id: 1, active_tab: 4, title: "fix link" }], current_session: 3 },
      confirmations: { pending_confirmations: [] },
      "tabs:3": [tab(4, { kind: { pi_tab: { readonly: false } }, agent: "idle" }), tab(5)],
      "panes:3": { panes: [], focused_pane: 1 },
      "panels:4": [],
    },
  };
}

test("state.full replaces everything; state.delta changes and removes sections", () => {
  const s = new Store();
  assert.equal(s.applyDelta({ version: 1, sections: {} }), false, "no delta before a full");
  let calls = 0;
  s.subscribe(() => calls++);
  assert.ok(s.applyFull(full()));
  assert.equal(s.version, 10);
  assert.equal(s.tabs(3).length, 2);
  assert.equal(s.session(3)?.title, "fix link");

  // a tab closed: its section goes, its session's tabs change
  assert.ok(s.applyDelta({ version: 11, sections: { "tabs:3": [tab(4, { kind: { pi_tab: {} }, agent: "working" })], "panels:5": null } }));
  assert.equal(s.version, 11);
  assert.equal(s.tabs(3).length, 1);
  assert.equal(s.sections.has("panels:5"), false);
  assert.equal(s.project(1)?.name, "App", "untouched sections stay");

  // the session closed
  assert.ok(s.applyDelta({ version: 12, sections: { sessions: { open_sessions: [], current_session: 0 }, "tabs:3": null, "panes:3": null, "panels:4": null } }));
  assert.equal(s.openSessions.length, 0);
  assert.deepEqual(s.tabs(3), []);
  assert.equal(calls, 3);

  // a fresh full (a reconnect) drops what the old one had
  const f = full();
  delete (f.state as any)["tabs:3"];
  assert.ok(s.applyFull(f));
  assert.deepEqual(s.tabs(3), []);
  assert.equal(s.applyDelta({ version: 13 }), false, "malformed");
});

test("status dots: the core's (webst:<session>), kept across deltas, gone with their session", () => {
  const s = new Store();
  const f = full();
  (f.state as any)["tabs:3"] = [tab(4, { kind: { pi_tab: {} }, agent: "working" }), tab(5, { prog: { state: "error", kind: "none" } })];
  (f.state as any)["webst:3"] = { from: 5, tabs: { "4": ["working", "working", -1], "5": ["error", "error", -1] } };
  s.applyFull(f);
  assert.equal(sessionView(s, s.session(3)!).dot, "error", "the tab the core says");
  assert.equal(tabView(s, s.tabs(3)[0]).dot, "working");
  assert.ok(s.applyDelta({ version: 11, sections: { "webst:3": { from: 4, tabs: { "4": ["working", "progress", 25], "5": ["none", "idle", -1] } } } }));
  assert.deepEqual([sessionView(s, s.session(3)!).mark, sessionView(s, s.session(3)!).progress], ["progress", 0.25]);
  assert.ok(s.applyDelta({ version: 12, sections: { "webst:3": null } }));
  assert.equal(tabView(s, s.tabs(3)[0]).dot, "none", "no marks: none");
});

test("stale-while-reconnecting: markStale keeps snapshot intact until fresh state.full arrives", () => {
  const s = new Store();
  let changes = 0;
  s.subscribe(() => changes++);
  // cold start: marking stale before ready is a no-op
  s.markStale(true);
  assert.equal(s.ready, false);
  assert.equal(s.stale, false);
  assert.equal(changes, 0);

  // initial full snapshot
  assert.ok(s.applyFull(full()));
  assert.equal(s.ready, true);
  assert.equal(s.stale, false);
  assert.equal(s.session(3)?.title, "fix link");

  // disconnect marks stale without wiping sections
  s.markStale(true);
  assert.equal(s.ready, true);
  assert.equal(s.stale, true);
  assert.equal(s.session(3)?.title, "fix link");
  assert.equal(s.tabs(3).length, 2);

  // duplicate markStale(true) does not spam listeners
  const before = changes;
  s.markStale(true);
  assert.equal(changes, before);

  // fresh state.full replaces sections in-place and clears stale
  const next = full();
  (next.state as any).sessions.open_sessions[0].title = "reconnected";
  assert.ok(s.applyFull(next));
  assert.equal(s.ready, true);
  assert.equal(s.stale, false);
  assert.equal(s.session(3)?.title, "reconnected");

  // clear resets both sections and stale
  s.markStale(true);
  s.clear();
  assert.equal(s.ready, false);
  assert.equal(s.stale, false);
});

test("Atlas unified tab helpers: atlasViewOf, isPinnedTab, isTerminalTab, sessionFilesDir, atlasInboxBadge", () => {
  const atlasSession: OpenSession = {
    id: 100,
    machine: 0,
    agent: "pi",
    pi_session_id: "home-1",
    project_id: 0,
    cwd: "/data/home",
    active_tab: 1,
    home: true,
    title: "Atlas",
  };
  const projSession: OpenSession = {
    id: 200,
    machine: 0,
    agent: "pi",
    pi_session_id: "p-1",
    project_id: 1,
    cwd: "/work/app",
    active_tab: 20,
    title: "App",
  };
  const remoteSession: OpenSession = { ...projSession, id: 300, machine: 2 };

  const mkTab = (id: number, kind: Record<string, any>, extra: Partial<Tab> = {}): Tab => ({
    id,
    machine: 0,
    kind,
    title: "",
    status: "running",
    agent: "idle",
    waiting: false,
    question: false,
    unseen: false,
    ...extra,
  });

  // All 6 core Atlas_View wire values
  const views = ["inbox", "memory", "skills_rules", "mods", "jobs", "history_safety"] as const;
  for (const [i, v] of views.entries()) {
    const t = mkTab(10 + i, { atlas_view_tab: { view: v } }, { pinned: true });
    assert.equal(atlasViewOf(t), v);
    assert.equal(isPinnedTab(t, atlasSession), true);
    assert.equal(isTerminalTab(t), false, `atlas_view_tab(${v}) is not a terminal`);
    assert.equal(isTerminalTab({ ...t, has_term: true }), false, `atlas_view_tab(${v}) stays non-terminal even with has_term`);
  }

  // Atlas Chat (pi_tab) is pinned and a terminal; even without explicit pinned flag when s.home is true
  const atlasChat = mkTab(1, { pi_tab: {} }, { title: "Chat", pinned: true });
  const atlasChatLegacy = mkTab(2, { pi_tab: {} }, { title: "Chat" });
  const projPi = mkTab(20, { pi_tab: {} }, { title: "pi" });
  assert.equal(atlasViewOf(atlasChat), null);
  assert.equal(isPinnedTab(atlasChat, atlasSession), true);
  assert.equal(isPinnedTab(atlasChatLegacy, atlasSession), true, "s.home pi_tab is pinned even if pinned omitted");
  assert.equal(isPinnedTab(projPi, projSession), false, "project pi_tab is not pinned");
  assert.equal(isTerminalTab(atlasChat), true);

  // Dynamic tabs in Atlas are not pinned; terminal dynamic tabs remain terminals
  for (const [kind, term] of [
    [{ shell_tab: {} }, true],
    [{ claude_tab: {} }, true],
    [{ agy_tab: {} }, true],
    [{ copilot_tab: {} }, true],
    [{ editor_tab: { path: "/data/atlas/ATLAS.md" } }, false],
    [{ markdown_tab: { path: "/data/atlas/ATLAS.md" } }, false],
    [{ browser_tab: {} }, false],
    [{ changes_tab: {} }, false],
    [{ app_tab: {} }, false],
  ] as const) {
    const t = mkTab(50, kind, { pinned: false });
    assert.equal(atlasViewOf(t), null);
    assert.equal(isPinnedTab(t, atlasSession), false);
    assert.equal(isTerminalTab(t), term);
  }

  // sessionFilesDir resolves Atlas's folder via web.atlas_files_dir (falling back to s.cwd)
  const store = new Store();
  store.applyFull({
    version: 1,
    state: {
      view: { atlas_pending: 0 },
      settings: { settings: { learning_paused: false, mods_paused: false } },
      web: { atlas_files_dir: "/data/atlas" },
    },
  });
  assert.equal(sessionFilesDir(store, atlasSession), "/data/atlas");
  assert.equal(sessionFilesDir(store, projSession), "/work/app");
  assert.equal(sessionFilesDir(store, remoteSession), "");
  assert.equal(sessionFilesDir(store, undefined), "");

  store.applyDelta({ version: 2, sections: { web: { atlas_files_dir: "" } } });
  assert.equal(sessionFilesDir(store, atlasSession), "/data/home", "falls back to s.cwd when atlas_files_dir absent");

  // atlasInboxBadge: pending count > paused indicator > none
  assert.equal(atlasInboxBadge(store), null);
  store.applyDelta({ version: 3, sections: { settings: { settings: { learning_paused: true, mods_paused: false } } } });
  assert.deepEqual(atlasInboxBadge(store), { label: "!", warn: true });
  store.applyDelta({ version: 4, sections: { view: { atlas_pending: 4 } } });
  assert.deepEqual(atlasInboxBadge(store), { label: "4", warn: true });
  store.applyDelta({ version: 5, sections: { view: { atlas_pending: 120 } } });
  assert.deepEqual(atlasInboxBadge(store), { label: "99+", warn: true });
});

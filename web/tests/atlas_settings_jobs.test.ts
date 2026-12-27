// Part X contracts: Settings/Harnesses (project.rescan, setup.refresh_shell_env, agent.reload,
// agent.reload_later, agent.account.rename, agent.account.remove, Mac-only gating), Atlas Library
// (library.instructions + Edit here opening editable source via doc.open, never Markdown preview;
// memory.open + Load more pagination + memory.note add/edit bound to NoteRef + memory.rebuild +
// sidebar filter independence; skill.write add/update/archive/unarchive bound to version/hash),
// and Jobs (job.runs, job.create, job.trash, job.set_owner, job.open, job.set_limits), plus
// multi-seed property tests for revision/identity binding.

import assert from "node:assert/strict";
import { test } from "node:test";
import fc from "fast-check";
import type { DocRow, MemoryHit, SkillRow, Views } from "../src/net/protocol.ts";
import { large, LATER, refuse } from "./core.ts";
import { at, desk, job, LINUX, onScreen, ran, session, settings } from "./desk.ts";
import { seeded } from "./seeds.ts";

const mainText = (hand: { root: { find(p: (it: { localName: string }) => boolean): { textContent: string } | null } }) =>
  hand.root.find((it) => it.localName === "main")!.textContent;

test("Settings Harnesses: rescan, refresh shell env, reload offers + later, rename/remove account, fleet reconnect/open, and no Mac-only leaks", async () => {
  const base = desk();
  const views: Views = {
    status: {
      ...base.status!,
      shell_env_problem: "PATH incomplete",
      offers: [{ harness: "pi", offer: "files", later: false, version: "1.2.3" }],
    },
    settings: settings({
      accounts: [
        { harness: "claude", account: "work", is_default: false, can_remove: true, signed_in: true, method: "oauth", folder: "/private/host-only/folder" },
        { harness: "pi", account: "main", is_default: true, can_remove: false, signed_in: true },
      ],
    }),
    workspaces: {
      ...base.workspaces!,
      machines: [
        { os: "linux", arch: "x86_64", machine: LINUX, name: "Linux box", state: "offline" },
        { os: "macos", arch: "arm64", machine: "2".repeat(16), name: "Mini", state: "online" },
      ],
    },
    sessions: {
      ...base.sessions,
      [`ses_9@${"2".repeat(16)}`]: session(9, { session: `ses_9@${"2".repeat(16)}`, title: "Remote work" }),
    },
  };

  await onScreen({ isPhone: true, views }, async ({ hand, core }) => {
    core.on("agent.reload", () => ({ now: ["agt_1"], once_idle: [], cant: [] }));
    core.on("session.focus", ({ session }) => {
      const [base, machine] = session.split("@");
      const tab = (machine ? `tab_${base.slice(4)}0@${machine}` : `tab_${base.slice(4)}0`) as `tab_${number}` | `tab_${number}@${string}`;
      core.show(at(session, tab));
      return {};
    });

    await hand.press("Settings");
    await hand.press("Harnesses");

    const dialog = () => hand.dialog("Settings")!.textContent;
    assert.match(dialog(), /PATH incomplete.*instruction files changed.*Claude Code · work.*Linux box.*Mini.*Online · 1 session/s);
    // Mac-only account folder path must never render, and Mac-only actions must not exist.
    assert.doesNotMatch(dialog(), /\/private\/host-only\/folder/);
    assert.equal(hand.buttons(/Add account|Set as default|Choose folder|Rename machine|Remove machine/).length, 0);

    // Rescan & Refresh shell env
    await hand.press("Rescan sessions");
    assert.deepEqual(hand.sent().at(-1), { type: "project.rescan" });
    await hand.press("Refresh shell environment");
    assert.deepEqual(hand.sent().at(-1), { type: "setup.refresh_shell_env" });

    // Agent reload offer + later + reload all for harness + restart Claude tabs
    await hand.press("Reload now");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.reload", which: { kind: "changed", harness: "pi", offer: "files" } });
    await hand.press("Later");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.reload_later", harness: "pi", offer: "files" });
    await hand.press("Reload pi tabs");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.reload", which: { kind: "all", harness: "pi" } });
    await hand.press("Restart Claude tabs");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.restart", which: { kind: "all", harness: "claude" } });

    // Find accounts again -> project.rescan
    await hand.press("Find accounts again");
    assert.deepEqual(hand.sent().at(-1), { type: "project.rescan" });

    // Account rename
    await hand.press("Rename claude work");
    await hand.types("Account name", "work-renamed");
    await hand.press("Save account name");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.account.rename", harness: "claude", account: "work", label: "work-renamed" });

    // Account remove (two-step confirmation; pi/main has can_remove=false so no remove button)
    assert.equal(hand.buttons("Remove pi main").length, 0);
    await hand.press("Remove claude work");
    await hand.press("Confirm remove account");
    assert.deepEqual(hand.sent().at(-1), { type: "agent.account.remove", harness: "claude", account: "work" });

    // Fleet reconnect & open remote session
    await hand.press("Reconnect");
    assert.deepEqual(hand.sent().at(-1), { type: "machine.connect", machine: LINUX });
    await hand.press("Open");
    assert.deepEqual(hand.last(), { type: "session.focus", session: `ses_9@${"2".repeat(16)}` });
  });
});

test("Atlas Instructions: previews plan, edits via Documents (no duplicate on save retry + handles doc.patch/doc.anew), creates missing file before open, and closes on checkout switch", async () => {
  const AGENTS_PATH = `@${"0".repeat(32)}/w/AGENTS.md`;
  const CLAUDE_PATH = `@${"0".repeat(32)}/w/CLAUDE.md`;
  const base = desk();
  const views: Views = {
    desk: { atlas_open: false, left_tab: "sessions", project: "prj_1" },
    tools: {
      place: { project: "prj_1" },
      harnesses: [],
      tools: [],
      managed_only: { everywhere: false, here: "inherit", on: false },
      instruction_files: [
        { name: "AGENTS.md", there: true, path: AGENTS_PATH },
        { name: "CLAUDE.md", there: false, path: CLAUDE_PATH },
      ],
      templates: [],
      links: [],
    },
  };

  await onScreen({ isPhone: true, views }, async ({ hand, core }) => {
    const existingFiles = new Map<string, string>([[AGENTS_PATH, "# Agents\nOriginal line"]]);
    let docRev = 1;
    let savedRev = 1;
    let docText = "# Agents\nOriginal line";
    let failFirstSave = true;

    const showDocRow = (path: string) => {
      const row: DocRow = { doc: "doc_9", path, rev: docRev, saved: savedRev, disk: "same", line_end: "lf", readonly: false, tabs: [], recovery: "kept" };
      core.show({ docs: { ...base.docs, doc_9: row } });
    };

    core.on("library.instructions", () => ({
      files: [
        { target: { kind: "everyone" }, mode: "inherit", text: "# Shared rules\nBe concise.", tokens: 12, read_only: true, warnings: ["too_long"] },
        { target: { kind: "harness", harness: "pi" }, mode: "append", text: "Use strict TS.", tokens: 8, read_only: false, warnings: [] },
      ],
      native: [{ kind: "instructions", name: "CLAUDE.md", harness: "claude", in_deckhand: false, can_archive: false, tokens: 5, shadows: true }],
    }));
    core.on("file.create", ({ path }) => {
      existingFiles.set(path, "");
      return { path };
    });
    core.on("doc.open", ({ target, attach, interactive }) => {
      assert.equal(attach, true);
      assert.equal(interactive, true, "Edit here must open interactive editable source");
      const path = target.kind === "path" ? target.path : AGENTS_PATH;
      if (!existingFiles.has(path)) return refuse("not_found", "File does not exist.");
      if (target.kind === "path" && target.path === CLAUDE_PATH) {
        docText = existingFiles.get(CLAUDE_PATH)!;
        docRev = 1;
        savedRev = 1;
      }
      showDocRow(path);
      return { doc: "doc_9", rev: docRev, line_end: "lf", readonly: false, serial: "1", oldest_base: 0, saved: savedRev, text: large(docText) };
    });
    core.on("doc.edit", ({ base_rev, changes }) => {
      assert.equal(base_rev, docRev, "doc.edit must always target current revision");
      const enc = new TextEncoder();
      const dec = new TextDecoder();
      let bytes = enc.encode(docText);
      for (const ch of [...changes].reverse()) {
        const ins = enc.encode(ch.insert);
        const next = new Uint8Array(bytes.length - ch.delete + ins.length);
        next.set(bytes.subarray(0, ch.at), 0);
        next.set(ins, ch.at);
        next.set(bytes.subarray(ch.at + ch.delete), ch.at + ins.length);
        bytes = next;
      }
      docText = dec.decode(bytes);
      docRev += 1;
      showDocRow(AGENTS_PATH);
      return { rev: docRev, rebased: false };
    });
    core.on("doc.save", ({ rev }) => {
      if (failFirstSave) {
        failFirstSave = false;
        return refuse("busy", "Disk busy, try again.");
      }
      assert.equal(rev, docRev);
      savedRev = rev;
      existingFiles.set(AGENTS_PATH, docText);
      showDocRow(AGENTS_PATH);
      return { saved: rev, disk: "a".repeat(64) };
    });
    core.on("doc.close", () => ({ closed: true }));

    await hand.press(/^Atlas/);
    await hand.press("Instructions");
    assert.deepEqual(hand.sent().filter((c) => c.type === "library.instructions").length, 1);
    assert.match(mainText(hand), /AGENTS\.md.*Present.*CLAUDE\.md.*Missing.*Everyone.*Too long.*# Shared rules/s);

    // 1. Clicking "Edit here" opens editable source via Documents/Editor (never doc.open_markdown!)
    await hand.press("Edit here");
    assert.equal(hand.sent().some((c) => c.type === "doc.open_markdown"), false);
    const editor = () => hand.field("w/AGENTS.md");
    assert.equal(editor().localName, "textarea");
    assert.equal(editor().readOnly, false);
    assert.equal(editor().value, "# Agents\nOriginal line");

    // 2. Regression (F1): doc.edit succeeds -> doc.save fails -> retry Save does NOT resend doc.edit or duplicate content!
    await hand.types("w/AGENTS.md", "# Agents\nUpdated line");
    const editsAfterType = hand.sent().filter((c) => c.type === "doc.edit").length;
    assert.equal(editsAfterType, 1);
    assert.equal(docText, "# Agents\nUpdated line");

    await hand.press("Save");
    assert.equal(hand.sent().filter((c) => c.type === "doc.save").length, 1);
    assert.match(mainText(hand), /Disk busy/);

    // Retry Save -> sends ONLY doc.save at rev 2, ZERO extra doc.edit, ZERO duplicated text!
    await hand.press("Save");
    assert.equal(hand.sent().filter((c) => c.type === "doc.edit").length, editsAfterType, "retrying failed save must not resend doc.edit");
    assert.equal(hand.sent().filter((c) => c.type === "doc.save").length, 2);
    assert.equal(docText, "# Agents\nUpdated line", "content must not be duplicated after save retry");

    // 3. Regression (F1): concurrent doc.patch and doc.anew update text and revision cleanly!
    docText = ">> # Agents\nUpdated line";
    docRev += 1;
    core.say({ type: "doc.patch", doc: "doc_9", rev: docRev, by: "99", changes: [{ at: 0, delete: 0, insert: ">> " }] });
    showDocRow(AGENTS_PATH);
    await hand.pass();
    assert.equal(editor().value, ">> # Agents\nUpdated line", "concurrent doc.patch must update editor text");

    docText = "# Agents\nReplaced externally";
    docRev += 5;
    savedRev = docRev;
    core.say({ type: "doc.anew", doc: "doc_9", rev: docRev });
    showDocRow(AGENTS_PATH);
    await hand.pass();
    assert.equal(editor().value, "# Agents\nReplaced externally", "concurrent doc.anew must reload latest text and rev");

    // 4. Regression (F8): switching Files to another checkout while editor is open closes/invalidates the editor!
    core.show({
      file_tree: {
        root: `@${"9".repeat(32)}/other-wt`,
        checkouts: [],
        expanded: [],
        hide_ignored: false,
        filter: "",
        page: 0,
        tree: { rows: [], pages: 1, loading: false },
        changes: [],
        loading: false,
        outline: [],
      },
    });
    await hand.pass();
    assert.match(mainText(hand), /Switch Files to the project checkout first/);
    assert.equal(hand.buttons("Edit here").length, 0);
    assert.equal(hand.buttons("Save").length, 0, "switching checkouts must close/invalidate open instruction editor");

    // 5. Regression (F8): switch Files back to project checkout, click "Create & edit" on missing CLAUDE.md -> creates file BEFORE doc.open!
    core.show({
      file_tree: {
        root: `@${"0".repeat(32)}/w`,
        checkouts: [],
        expanded: [],
        hide_ignored: false,
        filter: "",
        page: 0,
        tree: { rows: [], pages: 1, loading: false },
        changes: [],
        loading: false,
        outline: [],
      },
    });
    await hand.pass();
    const sentBeforeCreate = hand.sent().length;
    await hand.press("Create & edit");
    const afterCreate = hand.sent().slice(sentBeforeCreate);
    const createIdx = afterCreate.findIndex((c) => c.type === "file.create" && c.path === CLAUDE_PATH);
    const openIdx = afterCreate.findIndex((c) => c.type === "doc.open" && c.target.kind === "path" && c.target.path === CLAUDE_PATH);
    assert.ok(createIdx >= 0, "Create & edit must send file.create for missing file");
    assert.ok(openIdx > createIdx, "doc.open must happen AFTER file.create succeeds");
    assert.equal(hand.field("w/CLAUDE.md").value, "");
  });
});

test("Atlas Memory: Load more pagination, open/edit note bound to NoteRef, add note, rebuild index, and sidebar filter independence", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    const hit1: MemoryHit = { open: "note_1#1234abcd", kind: "notes", title: "Deploy checklist", snippet: "Run tests first", date: 10 };
    const hit2: MemoryHit = { open: "note_2#5678ef01", kind: "notes", title: "Release steps", snippet: "Tag release", date: 9 };

    core.on("memory.search", ({ after }) =>
      after === "page_2" ? { hits: [hit2] } : { hits: [hit1], after: "page_2" },
    );
    core.on("memory.open", ({ what, after }) =>
      after === "t2"
        ? { what, title: "Deploy checklist", text: "Page 2 text", date: 10, turns: [{ turn: 2, speaker: "agent", first_line: "Second turn" }] }
        : {
            what,
            title: "Deploy checklist",
            text: "Redacted note body",
            date: 10,
            after: "t2",
            turns: [{ turn: 1, speaker: "user", first_line: "First turn" }],
            note: {
              note: "note_1#1234abcd",
              text: "Redacted note body",
              date: 10,
              owner: { kind: "everyone" },
              author: { kind: "user_here" },
              pinned: false,
              locked: false,
            },
          },
    );
    // Enforce real deckhand-memory rule (note.rs:343-346): replace + owner is refused!
    core.on("memory.note", ({ replace, owner }) => {
      if (replace && owner) {
        return refuse("bad_arguments", "A note is replaced where it is. Leave out for whom it is, or move it.");
      }
      return { note: "note_1#9999aaaa", owner: owner ?? { kind: "everyone" } };
    });

    // First set a Spaces sidebar filter ("Waiting") to verify it does NOT narrow Atlas Memory search!
    await hand.press("Spaces");
    await hand.press(/^app/);
    await hand.press("Waiting");
    assert.doesNotMatch(mainText(hand), /Session 1/);

    // Switch to Atlas -> Memory: search args must NOT include any sidebar/project filter!
    await hand.press(/^Atlas/);
    await hand.press("Memory");
    const firstSearch = hand.sent().filter((c) => c.type === "memory.search").at(-1)!;
    assert.deepEqual(firstSearch, { type: "memory.search", only: "notes", limit: 30 });
    assert.match(mainText(hand), /Deploy checklist/);

    // Load more appends second page of redacted notes
    await hand.press("Load more");
    assert.deepEqual(hand.sent().filter((c) => c.type === "memory.search").at(-1), {
      type: "memory.search",
      only: "notes",
      limit: 30,
      after: "page_2",
    });
    assert.match(mainText(hand), /Deploy checklist.*Release steps/s);

    // Open note via memory.open, paginate its content, and edit bound to NoteRef
    await hand.press("Open Deploy checklist");
    assert.deepEqual(hand.sent().at(-1), { type: "memory.open", what: "note_1#1234abcd" });
    assert.match(hand.dialog("Memory item")!.textContent, /Redacted note body.*First turn/s);
    await hand.press("Load more");
    assert.deepEqual(hand.sent().at(-1), { type: "memory.open", what: "note_1#1234abcd", after: "t2" });
    assert.match(hand.dialog("Memory item")!.textContent, /Page 2 text.*Second turn/s);

    await hand.press("Edit note");
    await hand.types("Edit memory note", "Updated redacted note");
    await hand.press("Save edited note");
    const editNoteCmd = hand.sent().filter((c) => c.type === "memory.note").at(-1)!;
    assert.deepEqual(editNoteCmd, {
      type: "memory.note",
      text: "Updated redacted note",
      replace: "note_1#1234abcd",
    });
    assert.equal("owner" in editNoteCmd, false, "replacing an existing note must omit owner");
    await hand.press("Close");

    // Add a new memory note
    await hand.press("New note");
    await hand.types("Memory note", "Remember CI cache key");
    await hand.press("Save note");
    assert.deepEqual(hand.sent().filter((c) => c.type === "memory.note").at(-1), {
      type: "memory.note",
      text: "Remember CI cache key",
      owner: { kind: "everyone" },
    });

    // Rebuild index
    await hand.press("Rebuild index");
    assert.deepEqual(hand.sent().at(-1), { type: "memory.rebuild" });

    // Memory off: points to turning it on at the Mac and hides New note
    core.show({ settings: settings({ memory_on: false }) });
    await hand.pass();
    assert.match(mainText(hand), /Memory is off\. Turn it on in Deckhand on desk/);
    assert.equal(hand.buttons("New note").length, 0);
  });
});

test("Atlas Skills: create, edit via skill.list({ edit }) without injecting text in library view, archive, and unarchive with version and hash revision binding", async () => {
  const hash1 = "1".repeat(64);
  const hash2 = "2".repeat(64);
  // Real core library() uses Asked::default() so SkillRow.text is ABSENT in views.library!
  const viewSkillRow = (more: Partial<SkillRow> = {}): SkillRow => ({
    skill: "deploy-check",
    origin: "user",
    description: "Check deploy readiness",
    version: 2,
    status: "active",
    by_agent: false,
    locked: false,
    pinned: false,
    uses: 4,
    files: { count: 1, bytes: 120, trusted: true, changed: false },
    atlas_may_change: true,
    hash: hash1,
    ...more,
  });

  await onScreen({ isPhone: true, views: { library: { skills: [viewSkillRow()], profiles: [], native: [], refreshing: false } } }, async ({ hand, core }) => {
    let failSkillList = false;
    core.on("skill.list", ({ edit }) => {
      if (failSkillList) return refuse("not_now", "Skill file unreadable.");
      if (edit === "deploy-check") {
        return { skills: [{ ...viewSkillRow(), text: "1. Run build." }], native: [] };
      }
      return { skills: [viewSkillRow()], native: [] };
    });
    core.on("skill.write", ({ skill, op }) => ({
      skill,
      version: op === "add" ? 1 : 3,
      status: op === "archive" ? "archived" : "active",
    }));

    await hand.press(/^Atlas/);
    await hand.press("Skills");
    assert.match(mainText(hand), /deploy-check.*Check deploy readiness.*v2/s);

    // Create new skill (op: add with scope)
    await hand.press("Create skill");
    await hand.types("Skill name", "lint-guard");
    await hand.types("Skill description", "Verify lint rules");
    await hand.types("Skill instructions", "Run linter before commit.");
    await hand.press("Save new skill");
    assert.deepEqual(hand.sent().at(-1), {
      type: "skill.write",
      skill: "lint-guard",
      op: "add",
      scope: { all: true },
      description: "Verify lint rules",
      body: "Run linter before commit.",
    });

    // Regression (F3): Edit loads real skill body via skill.list({ edit })!
    // Editing ONLY description must NOT submit body: ""!
    await hand.press("Edit deploy-check");
    assert.deepEqual(hand.sent().filter((c) => c.type === "skill.list").at(-1), { type: "skill.list", edit: "deploy-check" });
    assert.equal(hand.field("Instructions for deploy-check").value, "1. Run build.");
    await hand.types("Description for deploy-check", "Updated description");
    await hand.press("Save skill changes");
    const descOnlyCmd = hand.sent().filter((c) => c.type === "skill.write").at(-1)!;
    assert.deepEqual(descOnlyCmd, {
      type: "skill.write",
      skill: "deploy-check",
      op: "update",
      description: "Updated description",
      version: 2,
      hash: hash1,
    });
    assert.equal("body" in descOnlyCmd, false, "description-only edit must not overwrite body");

    // Edit body (starts from loaded text, not empty!)
    await hand.press("Edit deploy-check");
    await hand.types("Instructions for deploy-check", "1. Run build.\n2. Run smoke.");
    await hand.press("Save skill changes");
    assert.deepEqual(hand.sent().at(-1), {
      type: "skill.write",
      skill: "deploy-check",
      op: "update",
      body: "1. Run build.\n2. Run smoke.",
      version: 2,
      hash: hash1,
    });

    // Regression (F3): if skill.list fails, Save is NEVER available so body: "" cannot be submitted!
    failSkillList = true;
    await hand.press("Edit deploy-check");
    assert.match(mainText(hand), /Skill file unreadable/);
    assert.equal(hand.buttons("Save skill changes").length, 0, "unloaded skill must never allow saving");
    await hand.press("Edit deploy-check");
    failSkillList = false;

    // Archive skill with current version/hash
    await hand.press("Archive deploy-check");
    assert.deepEqual(hand.sent().at(-1), {
      type: "skill.write",
      skill: "deploy-check",
      op: "archive",
      version: 2,
      hash: hash1,
    });

    // When archived with updated version/hash, Unarchive binds to new version/hash
    core.show({ library: { skills: [viewSkillRow({ status: "archived", version: 3, hash: hash2 })], profiles: [], native: [], refreshing: false } });
    await hand.pass();
    await hand.press("Unarchive deploy-check");
    assert.deepEqual(hand.sent().at(-1), {
      type: "skill.write",
      skill: "deploy-check",
      op: "unarchive",
      version: 3,
      hash: hash2,
    });
  });
});

test("Jobs: create job, set limits, view run history, open job file/report, change owner, and identity-bound trash", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core }) => {
    core.on("job.create", () => ({ job: "daily-audit" }));
    core.on("job.runs", () => ({
      runs: [
        ran(5, { headline: "Latest audit passed", turns: 3, cost_usd: 0.12 }),
        ran(4, { status: "failed", headline: "Earlier failure", turns: 7, cost_usd: 0.45 }),
      ],
    }));
    core.on("job.open", () => ({ tab: "tab_12" }));
    core.on("job.report", ({ job, run }) =>
      run === "run_4"
        ? { run: ran(4, { status: "failed", headline: "Earlier failure headline" }), text: "", truncated: false }
        : { run: ran(1, { headline: "Run 1 is done" }), text: `Report of ${job}, ${run}`, truncated: false },
    );

    await hand.press(/^Jobs/);

    // Create job
    await hand.press("New job");
    await hand.types("Job name", "Daily Audit");
    await hand.types("Job schedule", "0 8 * * *");
    await hand.types("Job prompt", "Check test coverage.");
    await hand.press("Atlas");
    await hand.press("Create job");
    assert.deepEqual(hand.sent().at(-1), {
      type: "job.create",
      name: "Daily Audit",
      schedule: "0 8 * * *",
      prompt: "Check test coverage.",
      owner: { kind: "atlas" },
    });

    // Adjust limits — Regression (F9): USD inputs must set step="any" so fractional USD passes HTML5 validation!
    await hand.press("Limits");
    for (const label of ["Per-run USD limit", "Daily USD limit", "Weekly USD limit", "Monthly USD limit"]) {
      assert.equal(hand.field(label).getAttribute("step"), "any", `${label} must allow fractional USD values`);
    }
    await hand.types("Per-run USD limit", "2.5");
    await hand.types("Max run turns", "25");
    await hand.press("Save limits");
    assert.deepEqual(hand.sent().at(-1), { type: "job.set_limits", run_usd: 2.5, run_turns: 25 });

    // Open job detail
    await hand.press(/^The nightly/);

    // Run history (job.runs) and Regression (F10): selecting older run with empty report uses run.headline, NOT last.headline!
    await hand.press("Run history");
    assert.deepEqual(hand.sent().filter((c) => c.type === "job.runs"), [{ type: "job.runs", job: "nightly", limit: 20 }]);
    assert.match(mainText(hand), /Latest audit passed.*Earlier failure.*Failed/s);
    await hand.press(/^Earlier failure/);
    assert.deepEqual(hand.sent().filter((c) => c.type === "job.report").at(-1), { type: "job.report", job: "nightly", run: "run_4" });
    assert.match(mainText(hand), /Earlier failure headline/, "empty older run report must fall back to selected run.headline");
    assert.doesNotMatch(mainText(hand), /Run 1 is done/, "older run report must never fall back to latest run headline");

    // Open job file & report
    await hand.press("Open job file");
    assert.deepEqual(hand.sent().filter((c) => c.type === "job.open").at(-1), { type: "job.open", job: "nightly", what: "note" });
    await hand.press("Back");
    await hand.press("Open report");
    assert.deepEqual(hand.sent().filter((c) => c.type === "job.open").at(-1), { type: "job.open", job: "nightly", what: "report" });
    await hand.press("Back");

    // Change owner
    await hand.press("Change owner");
    await hand.press("app");
    assert.deepEqual(hand.sent().at(-1), { type: "job.set_owner", job: "nightly", owner: { kind: "project", project: "prj_1" } });

    // Identity-bound trash: if job name changes before confirm, confirmation resets
    await hand.press("Trash job…");
    assert.equal(hand.buttons("Confirm trash").length, 1);
    core.show({ jobs: { ...desk().jobs!, jobs: [job("nightly", { name: "Renamed nightly", last: ran(1) })] } });
    await hand.pass();
    assert.equal(hand.buttons("Confirm trash").length, 0, "name change resets trash confirmation");

    await hand.press("Trash job…");
    await hand.press("Confirm trash");
    assert.deepEqual(hand.sent().at(-1), { type: "job.trash", job: "nightly" });
  });
});

test("Property (multi-seed): skill.write update always binds to displayed version/hash and drops stale drafts on revision change or unpair", async () => {
  for (const { seed, numRuns } of seeded(12)) {
    await fc.assert(
      fc.asyncProperty(
        fc.integer({ min: 1, max: 50 }),
        fc.stringMatching(/^[0-9a-f]{64}$/),
        fc.stringMatching(/^[0-9a-f]{64}$/),
        async (version, h1, h2) => {
          fc.pre(h1 !== h2);
          const mkSkill = (v: number, hash: string): SkillRow => ({
            skill: "check-api",
            origin: "user",
            description: `Desc v${v}`,
            version: v,
            status: "active",
            by_agent: false,
            locked: false,
            pinned: false,
            uses: 1,
            files: { count: 1, bytes: 10, trusted: true, changed: false },
            atlas_may_change: true,
            hash,
          });

          await onScreen({ isPhone: true, views: { library: { skills: [mkSkill(version, h1)], profiles: [], native: [], refreshing: false } } }, async ({ hand, core, browser, page }) => {
            let currentSkill = mkSkill(version, h1);
            core.on("skill.list", ({ edit }) => ({
              skills: edit === "check-api" ? [{ ...currentSkill, text: `Body v${currentSkill.version}` }] : [currentSkill],
              native: [],
            }));
            core.on("skill.write", () => LATER);
            await hand.press(/^Atlas/);
            await hand.press("Skills");
            await hand.press("Edit check-api");
            await hand.types("Instructions for check-api", "Edited locally");
            assert.equal(page.hasUnsent(), true);

            // External update bumps version & hash -> key remounts SkillCard, closing stale edit form!
            currentSkill = mkSkill(version + 1, h2);
            core.show({ library: { skills: [currentSkill], profiles: [], native: [], refreshing: false } });
            await hand.pass();
            assert.equal(hand.buttons("Save skill changes").length, 0, "external revision bump drops stale edit form");
            assert.equal(page.hasUnsent(), false);

            // Re-open on new revision and verify new version & hash are sent
            await hand.press("Edit check-api");
            await hand.types("Instructions for check-api", "Fresh edit");
            await hand.press("Save skill changes");
            const sent = hand.sent().filter((c) => c.type === "skill.write").at(-1) as { version: number; hash: string };
            assert.deepEqual([sent.version, sent.hash], [version + 1, h2]);

            // Unpair clears any remaining local draft
            browser.cut();
            browser.paired = null;
            await hand.pass(1100);
            assert.equal(page.hasUnsent(), false);
          });
        },
      ),
      { seed, numRuns },
    );
  }
});

test("Regression (F6): destructive account.remove and job.trash are link-bound and never replay across reconnect on not_run", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, browser }) => {
    core.on("agent.account.remove", () => ({}));
    core.on("job.trash", () => ({}));

    // 1. Account remove: cut link before command arrives; on reconnect core replies not_run -> must NOT replay!
    await hand.press("Settings");
    await hand.press("Harnesses");
    await hand.press("Remove claude private-account");
    hand.button("Confirm remove account").click();
    browser.cut();
    await hand.pass(1100);
    assert.equal(
      core.did.filter((it) => it.command.type === "agent.account.remove").length,
      0,
      "destructive agent.account.remove must not replay on new link after not_run",
    );

    // 2. Job trash: cut link before command arrives; on reconnect core replies not_run -> must NOT replay!
    await hand.press("Close");
    await hand.press(/^Jobs/);
    await hand.press(/^The nightly/);
    await hand.press("Trash job…");
    hand.button("Confirm trash").click();
    browser.cut();
    await hand.pass(1100);
    assert.equal(
      core.did.filter((it) => it.command.type === "job.trash").length,
      0,
      "destructive job.trash must not replay on new link after not_run",
    );
  });
});

test("Regression (F7): delayed job.open and job.trash replies never override newer navigation", async () => {
  await onScreen({ isPhone: true }, async ({ hand, core, page }) => {
    core.on("job.open", () => LATER);
    core.on("job.trash", () => LATER);

    // 1. job.open delayed after navigating to Session 2 -> must stay on Session 2!
    await hand.press(/^Jobs/);
    await hand.press(/^The nightly/);
    await hand.press("Open job file");
    const openReq = core.running("job.open");
    await hand.press(/^Now/);
    await hand.press("Open Session 2");
    assert.equal(page.shown.getState().views.desk?.session, "ses_2");
    core.finish(openReq, { tab: "tab_12" });
    await hand.pass();
    assert.equal(page.shown.getState().views.desk?.session, "ses_2", "delayed job.open must not hijack newer session navigation");

    // 2. job.trash delayed after navigating to Session 2 -> must stay on Session 2!
    await hand.press("Back");
    await hand.press(/^Jobs/);
    await hand.press(/^The nightly/);
    await hand.press("Trash job…");
    await hand.press("Confirm trash");
    const trashReq = core.running("job.trash");
    await hand.press(/^Now/);
    await hand.press("Open Session 2");
    assert.equal(page.shown.getState().views.desk?.session, "ses_2");
    core.finish(trashReq, {});
    await hand.pass();
    assert.equal(page.shown.getState().views.desk?.session, "ses_2", "delayed job.trash must not navigate back to Jobs after leaving");
  });
});

test("Regression (R2): closing inline editor mid-save toasts refusal, and pending file.create never replaces a newer editor selection", async () => {
  const AGENTS_PATH = `@${"0".repeat(32)}/w/AGENTS.md`;
  const CLAUDE_PATH = `@${"0".repeat(32)}/w/CLAUDE.md`;
  const toolsView: NonNullable<Views["tools"]> = {
    place: { project: "prj_1" },
    harnesses: [],
    tools: [],
    managed_only: { everywhere: false, here: "inherit", on: false },
    instruction_files: [
      { name: "AGENTS.md", there: true, path: AGENTS_PATH },
      { name: "CLAUDE.md", there: false, path: CLAUDE_PATH },
    ],
    templates: [],
    links: [],
  };
  await onScreen({ isPhone: true, views: { tools: toolsView } }, async ({ hand, core }) => {
    core.on("library.instructions", () => ({ files: [], native: [] }));
    core.on("doc.open", () => ({
      doc: "doc_11",
      rev: 1,
      line_end: "lf",
      readonly: false,
      serial: "1",
      oldest_base: 0,
      saved: 1,
      text: large("# Agents\n"),
    }));
    core.on("doc.edit", () => ({ rev: 2, rebased: false }));
    core.on("doc.save", () => LATER);
    core.on("doc.close", () => ({ closed: true }));
    core.on("file.create", () => LATER);

    await hand.press(/^Atlas/);
    await hand.press("Instructions");

    // 1. Start Create & edit on CLAUDE.md, then immediately select Edit here on AGENTS.md -> late file.create must NOT replace AGENTS.md!
    await hand.press("Create & edit");
    const createReq = core.running("file.create");
    await hand.press("Edit here");
    assert.match(mainText(hand), /Editing AGENTS\.md \(source\)/);
    core.finish(createReq, { path: CLAUDE_PATH });
    await hand.pass();
    assert.match(mainText(hand), /Editing AGENTS\.md \(source\)/, "late file.create must not replace newer AGENTS.md selection");
    assert.doesNotMatch(mainText(hand), /Editing CLAUDE\.md/);

    // 2. Edit AGENTS.md, press Save, close the editor BEFORE doc.save finishes, then refuse doc.save -> error toast MUST show!
    await hand.types("w/AGENTS.md", "# Agents\nEdited\n");
    await hand.press("Save");
    const saveReq = core.running("doc.save");
    await hand.press("Close editor");
    core.finish(saveReq, refuse("busy", "Disk busy after close"));
    await hand.pass();
    assert.match(hand.text, /Disk busy after close/, "closing inline editor mid-save must still surface a save refusal toast");
  });
});

# Deckhand Programmable IDE — W00–W15 Progress & Evidence Ledger

- **Base commit:** `643a9c1d419710a75b7ac17a0f461774065a4175` (`origin/main`, `v0.25.0`)
- **Integration branch:** `feat/programmable-ide`
- **Integration worktree:** `../deckhand-worktrees/programmable-ide` (a sibling of the main checkout)
- **Toolchain:** Odin `dev-2026-09` (`/nix/store/vgy4q9k86lszpf7ccc8isqgiyzw75pf6-odin-dev-2026-09/bin/odin`), Xcode clang (`/usr/bin/clang`), Node `v24.19.0`, Python `3.14.5`
- **Subagent model:** `claude-bridge-work/claude-opus-5-5`

## Locked Decisions (User-Approved 2026-12-13)
1. **L1 · Core-owned Document Service:** `src/core` owns open/unsaved editor buffers, base revisions, dirty sync, and crash-recovery copies. Native editor & desktop web edit the exact same authoritative buffer (including Mac window closed and Linux-only core); Settings inline editor shares the IDE buffer.
2. **L2 · Host-side Lua Composition (No WASM):** Lua defines shared UI composition, components, actions, themes, and mods. Native Odin (Clay/Sokol) and web TS/Preact render the same semantic tree via incremental reactive updates; typing/terminal/scroll/drag/focus/IME stay client-local. Runs windowless including headless Linux core.
3. **L3 · Live-Synced Reusable Setup Templates:** Setup templates live-sync across linked projects with provenance, compatibility preview, local-override respect, and grouped ledger undo.
4. **L4 · Themes:** Study 06 Dark/Light as default Lua themes + all existing Looks (`Graphite`, `Warm`, `Ghostty` dark/light) ported as selectable Lua themes.
5. **L5 · macOS Bundle ID Flip:** Flip `dev.pi-desk.app` → `dev.deckhand.app` with v3 signing, `WINDOW_IDS` update in `src/trust/trust.odin`, `HOLDER_REV` 9→10 bump, and data-dir move (`pi-desk` → `Deckhand` + symlink).
6. **L6 · Zero Legacy UI at W14 Cutover:** All superseded Odin screen builders and hardcoded Preact views deleted by W14. Every existing supported feature at `643a9c1d` preserved in the new Study 06 + Phone Study 03 IA; retired items from `#619–#621` stay retired. The `src/core` boundary and holder handshake remain frozen. Before 1.0 the window/core list may shrink by deliberately re-cutting `schema/released-v1.json`.

## Package Status Matrix

Commits are on `feat/programmable-ide` (`git log --oneline origin/main..b355fc68`: 73 commits over
`643a9c1d`). Each package lists its feature commit, its review-fix commits and its merge.

| ID | Package | Status | Commits | Evidence |
|---|---|---|---|---|
| W00 | Baseline, inventory, #577 check, worktree | **Done** | `1b666085` | Clean worktree at `643a9c1d`; `./build.sh` green; 2378/2378 Odin unit tests (incl. `#577`); 137/137 web tests; `W00-INVENTORY.md` |
| W01 | Architectural contracts; `src/uiir` (W01-A); `src/surface_registry.odin` (W01-B) | **Done** | `1b666085`; A: `f28558ff`, `967d307c`, merge `c819bdc7`; B: `20a0810e`, `d2804da8`, merge `f5105aeb`; map `38bea43d` | `W01-ARCHITECTURE.md`; `src/uiir` 13/13 tests after R2 (golden vectors `tests/ui-wire/v1/`); registry shadow-mode equivalence proof, shadow removed at W14 |
| W02 | Lua UI runtime (`src/lua_sandbox/ui_vm.odin`, `src/uilua`, `tools/deckhand-ui-host`, `src/core/ui_view.odin`, `src/core/ui_supervisor.odin`) | **Done** | `f1838861`, `9f33693b`, `ba8fa090`, merge `12fd5270` | Bundled/untrusted VM split, frozen `_ENV`s, registration caps, SIGPIPE-safe `posix_spawn` host; window/headless byte parity in `src/uilua` tests |
| W03 | Transactional reload, rollback, pre-Lua recovery & diagnostics | **Done** | with W02 (`f1838861`, `9f33693b`, `ba8fa090`) | Rollback with file and line, late-failure quarantine, crash loop → safe mode, 100 mixed reloads without a leaked VM (`src/uilua`) |
| W04 | Study 06 tokens/themes, native walker (`src/ui_tree.odin`), web/phone IR renderer (`web/src/uitree/`) | **Done** | native: `5daece1a`, `24420d36`, `897bbd09`, merge `4122c0f9`; web: `d6b53526`, `b01a48ea`, `c79ed3f6`, merge `c27118bd` | Study 06 + Graphite/Warm/Ghostty dark and light (`ui/deckhand/themes/`), contrast on every bundled palette; web renderer against the same golden vectors |
| W05 | Proof A: live Inspector section replacement, badge, broken reload recovery | **Done** | `9cccf7ca`, `c6970f7d`, `f420c451`, merge `e02b9db8` | `w05_proof_a_inspector_live` (`src/ui_proof_test.odin`) |
| W06 | Integrated desk proof (navigator, 2 tabs, split terminal/editor, Settings overlay, one-file user sidebar mod, desktop web windowless + Linux, phone Inspector, perf) | **Done** | with W05 (`9cccf7ca`, `c6970f7d`, `f420c451`, merge `e02b9db8`) | `w06_proof_b_integrated_desk_and_outside_mod`; `web/tests/w06_desk_proof.test.ts`; perf below |
| W07 | Core-owned Document Service, workspace/checkout IDs, IDE working sets, job owner vs run target; live `doc.patch` + native `Doc_Win` client | **Done** | `a7226c13`, `7dd9325a`, merge `41a0933e`; docwin: `2449de7c`, `b1756747`, `02ce73c2`, merge `5f34c693` | 61/61 combined W07+W08+W08A+docs+json_guard tests at merge |
| W08 | Harness capability matrix, tool catalog/resolver, instruction plans, live-synced Setup Templates, fixture adapter proof | **Done** | `006701de`, `a84b70e7`, merge `1809fb5d`; `50a2c83a` | 1098/1098 core tests at merge; fixture adapter proof |
| W08A | Delegated Agent Access D16 (`src/core/delegation.odin`, provenance, grouped undo, safety-dial migration) | **Done** | `8b2956cb`, `a911140e`, merge `af5f7a3e`; `4753e190` | 16/16 delegation tests, 42/42 contract tests, `.Harness_Overlay` hardened |
| W09 | Desk: The Bridge, tabs/panes, Project IDE, contextual Inspector (Crew), overlays, Palette, Notifications, Handoff, Onboarding | **Done** | `2977ce1e`, `5781841a`, `0facdc95`, merge `26094f76` | `src/uilua/w09_desk_test.odin`; uiir stable action slots |
| W10 | Control Plane: Settings overlay + shared inline editor, Instructions, Tools, Templates, Agent Access | **Done** | `b504bcca`, `3e92a67b` | `src/uilua/w10_control_plane_test.odin`; `deck.view` projections |
| W11 | Automation: Atlas Control Center, Ship's Log, Jobs, `job_owner_reassign` | **Done** | `b2414186`, `3e054258`, `99305516`, merge `0ac39c6a` | `src/uilua/w11_automation_test.odin`; any ledger write refreshes the Ship's Log |
| W12 | Dry Dock (Clone, Worktree, Copy, Symlink; no lifecycle) | **Done** | `3c8a0132`, `6871dc36`, `3bb736f2`, merge `77b5504d` | `src/uilua/dry_dock_test.odin`; core service tests (credential-safe copies, bounded git, fail-closed load) |
| W13 | Mod SDK, UI API reference, Edit UI component explorer, ported examples, packaged replacement proof | **Done** | `53c5749d`, `e2543c54`, `e9e2e322`, merge `5d32c9f1` | `docs/UI-API.md`; `src/uilua/w13_mod_sdk_test.odin`, `api_contract_test.odin` (drift guard) |
| W14 | Cutover: bundle id flip, Skipper icons, zero legacy native and web UI | **Done** | flip: `1a8f2605`, `05d8d9dd`, `3273d26b`, merge `ed4a82e3`; web: `7ad3390b`, `89a55b8d`, `20e53770`, merge `c163cd82`; native: `6a7b4280`, `d45ba3cb`, `f61d80c0`, `7b6cd631`, merge `b355fc68` | Counts below |
| W15 | Release candidate: CI, scenes, Linux, docs, adversarial review, evidence, owner-only checklist | **In progress** | docs/ledger/CI hygiene: `a854eb81` on `feat/pi-w15-docs`; parity: `4b7864d7`, review fixes `4180b381` on `feat/pi-w15-parity`; security: `20c415b7`, review fixes `5227fb56` on `feat/pi-w15-sec`; RC fixes on the sibling `w15-rc` lane | CI covers `src/uiir`, `src/uilua` and the UI host on macOS and Linux; `ui/` and `tools/deckhand-ui-host` are scene app inputs; DEVELOPING/TESTING document the programmable UI; RC audits and their fixes below |

## Verified metrics

- **W06 performance** (`w06_perf_budget_measurement`, `src/ui_proof_test.odin`; 200 runs, 243
  nodes, unoptimized test build): desk frame (`ui_tree_build` + `ui_tree_commit`) p95 **0.44 ms**
  against a 4 ms budget; incremental update (one selector change: `ui_view_json` + `host_update` +
  patch) p95 **3.61 ms** against an 8 ms budget; **0 leaks** (every VM closed under the test's
  tracking allocator). A W15 re-run at `b355fc68` on a loaded dev Mac (load average 8–13) printed
  frame p95 0.52 ms and update p95 4.73 ms, still inside both budgets.
- **W14 zero-legacy cutover**:
  - **124** legacy Odin files deleted under `src/` (`git diff --diff-filter=D e02b9db8 b355fc68 --
    src`); the `w14_no_legacy_screens` unit test fails if an Odin screen builder or a legacy hook
    (`FRAME_OVERLAY_NAMES`, the registry shadow, `ui_hit(`, `DECKHAND_UI_TREE`) comes back.
  - **11,858** legacy web lines deleted under `web/` (`git diff --numstat e02b9db8 c163cd82 --
    web`); `web/tests/w14_cutover.test.ts` is the reachability guard: no legacy Preact screen is
    reachable from the page.
  - **Web bundle** at `b355fc68`: **514.8 KiB JS** (146.5 KiB gz, −19%) and **42.2 KiB CSS** (9.3
    KiB gz, −46%), from `scripts/build-web.sh`; the reductions are against the pre-cutover bundle
    as measured in the W14 review. **176/176** web tests (`cd web && npm test`).
- **Bundle id flip** (W14 flip, decision L5): `dev.pi-desk.app` → `dev.deckhand.app`, `WINDOW_IDS`
  in `src/trust/trust.odin`, `HOLDER_REV` 9 → 10 (`src/holder/holder.odin`,
  `src/core/holder_install.odin`), v3 signing the default (the release gate refuses otherwise),
  the Skipper app icon, and the data-dir move `pi-desk` → `Deckhand` with a symlink at the old
  path (a pre-flip core is restarted, the old link collected).

## W15 RC audits and fixes

Two cross-lane audits of `origin/main..b355fc68` (read-only; the reports are
`review_w15_rc_features.md` and `review_w15_rc_security.md` in the run's scratch folder):

- **Features (verdict: block).** The cutover and the architecture contracts held (core boundary,
  schema checks, `HOLDER_REV`, bundle id, no retired item revived). L6 feature preservation
  did not: P0 no screen could download an update; P1 the navigator's row menus, pin/hide, sort,
  rename project and Attention view were gone, a tab's right click closed it, and pi's "continue
  on another machine", Settings › Machines actions, file create/rename and comment edit/delete
  had no control.
- **Security.** Every trust boundary traced held. Findings: P1 the web `DocClient` re-sent a
  batch whose reply was lost (duplicated text); P2 a mod's `ui/` files were left out of a
  proposal snapshot's hash; P3 backtracking Lua patterns in the untrusted UI VM; P4 redo stopped
  grouping on a full undo stack.

The fixes, each with tests that fail before it (not pushed or merged at the time of writing):

- **Parity, `feat/pi-w15-parity`:** `4b7864d7`, then review fixes `4180b381`. The update bar and
  Settings › Updates; the navigator view bar (All / Needs you, Sort, Hidden) and its right-click
  and phone `…` menus (Pin, Hide, Mark as unread, Rename project, Close session); the tab menu
  (Split right/down, Move to next pane, Keep open, Close tab), Restart for exited agent tabs,
  Reload / Restart to update (pi, Claude Code, Codex, Copilot), and the New tab menu (Codex,
  Antigravity, Copilot, App tab…); `pi_handoff` (**Continue elsewhere…**) and Settings › Machines
  (Connect/Reconnect, Log in, Open page…, Remove; this Mac only); IDE New file, New folder and
  Rename; comment Edit and Delete (Delete only for a browser's path-shortened text). Tests:
  `src/uilua/w15_parity_test.odin` (5) and `ui_view_w15_parity`; `odin test src/uilua`
  **79/79**; full `python3 tests/unit.py` 2136/2136 at `4b7864d7`.
- **Security, `feat/pi-w15-sec`:** `20c415b7`, then review fixes `5227fb56`. `DocClient` keeps a
  lost or in-flight batch as unsure and settles it by `mine_rev`; a proposal for an approved mod
  keeps the approved `ui/` (a dropped `ui/` file stays drift), and undo after a `ui/` change is a
  conflict; the untrusted UI VM's `string` pattern caps ([UI-API.md](../UI-API.md#where-components-live));
  redo joins one group and a full stack evicts one. Tests: `cd web && npm run check` **182/182**;
  `odin test src/lua_sandbox` **19/19**; the new core tests in `delegation_test` and
  `doc_service_test` (83/83 delegation, doc and mod tests).
- **Docs, `feat/pi-w15-docs`:** GUIDE documents the restored controls and drops them from Coming
  soon; UI-API documents the pattern caps; this ledger.

Still open from those lanes: `./build.sh scenes --changed` was not run on either; the shared
`link_serial` across `DocClient`s on one device (security review, P2) is not addressed; the
`finished-sessions-panel` example still calls `deck.panel.set` (a `lua_sandbox` test depends on it).

### W15 RC verification (`feat/programmable-ide`, RC part 2)

RC part 1 (`ccf3e5ef`) ported `panes`, `panes-capture`, `panes-drag`, `panes-restore` and
`menu`; RC part 2 folds in its six review fixes and ports the rest of the required tier
(`projects`, `menus`, `term-links`, `restore`, `markdown`, `settings`, `setup`, `jobs`) and
`tests/scripts/update.sh` to the Lua screens, with the product fixes they found (each with a test
that fails before it): a field's Enter right after typing sends its Change first; the Lua
desk's open-session titles; the window's Jobs Project scope; Project Files without a renamed or
deleted tracked file; the update bar in process; align/justify decoding; a grown dialog's
clipping. Verified on a dev Mac:

- `./build.sh` ok; `./build.sh test` ok (unit **2146/2146**, `odin test src/uilua` **79/79**,
  integrations **203 pass, 0 fail**; one earlier run had `agy-mcp.test.ts`'s timing test fail
  under load 26, untouched by this change, and passed on the rerun);
- `cd web && npm run check` **183/183**; `tests/ui-wire/w06/desk_*.jsonl` regenerated by
  `ui_proof_test` (the bundled package's hash and line numbers);
- `scripts/check-core-boundary.sh` and its test, `scripts/check-holder-rev.sh origin/main`
  (`HOLDER_REV` 9 → 10), `tests/scenes.py --check-map`, `scripts/check-env-reads.py`, the
  no-hooks and Linux `odin check`s, `tests/bundle-plist-test.sh`, `tests/scripts/update.sh`
  (runs 1–5) and `tests/scripts/release-checks.sh`: all ok;
- `./build.sh scenes --required`: **16/16** pass.

### Study 06 polish integration (`feat/programmable-ide`)

**Unify Study 06 palettes, status icons and Bridge navigation** is the single follow-up to
`9d1d5d5b` (desk `49330b35`, overlays `026fd7c5`, modes `eec29acd`, themes `7bdd6aa0`). It
aligns the six alternate palettes with Lua, separates browser status tones, fills the icon gaps,
restores the phone Look accent, and brings the Bridge footer, Atlas actions, Dry Dock field and
Guide together. Verified with the pinned Odin `dev-2026-09` toolchain:

- `./build.sh` and `TEST_JOBS=2 UNIT_JOBS=4 ./build.sh test` passed: **2150/2150** unit,
  **82/82** `uilua`, **15/15** `uiir`, **19/19** `lua_sandbox`, **203/203** integrations,
  plus wires, guards, link and target checks. The W06 proof regenerated both desk JSONL files.
- `cd web && npm run check` passed type checking, **197/197** tests (including the W06 replay
  and the tone/icon regression) and bundling. All eight Look/appearance combinations matched Lua
  across 21 native, 40 generated CSS and 20 terminal colours each.
- `./build.sh scenes --required` passed **16/16**. The separate `panes projects jobs menus
  settings setup -j 1` run passed **6/6** and refreshed all **40** expected PNGs in `build/shots/`.
  `--changed 9d1d5d5b --list` selected 12 scenes, including legacy full-tier scripts noted below;
  only the requested required and capture suites were run.
- `bash tests/scripts/update.sh` (runs 1–5), `bash tests/scripts/release-checks.sh`,
  `scripts/check-core-boundary.sh` and `odin check src -no-entry-point -define:DECKHAND_TEST_HOOKS=false`
  passed. The final `./build.sh` rebuilt `Deckhand.app`; all 13 `web/dist` assets matched the
  bytes embedded in its `deckhand-core-serve` helper.

## Owner-Only Release Checklist

These need the owner's hardware, accounts or credentials; no agent or CI job does them.

- [ ] **Physical-device testing** on a real iPhone (iOS Safari) and a real Android phone (Chrome),
  paired over web access: touch scroll in terminals (and **↓ Newest**), the dictation composer
  (autocorrect, Send, drafts kept per tab), the quick-reply bar while an agent waits, pinch-zoom
  of terminal text, **Web Push** (subscribe, a notification while backgrounded, tap to open), and
  the pull-up Inspector with **View here** / **Take Back**.
- [ ] **`git push`** of the integration branch, review and merge to `main`.
- [ ] **Version tag** (`v*`) on the merged commit.
- [ ] **Apple Developer ID** code signing and **notarization** of `Deckhand.app` (v3 signing with
  `dev.deckhand.app`; `scripts/release.sh`, [DEVELOPING.md](../DEVELOPING.md#releases)).
- [ ] **Release upload and publish**: the macOS release, the signed update manifest, and the Linux
  tarball (`release-linux.yml` on the tag).

### Scenes still on removed autotest steps

W14 removed the `assert_tip`, `assert_palette` and `files_time` script steps (`src/autotest.odin`;
an unknown step fails its scene). At `b355fc68` these scenes' scripts in `tests/scripts/` still
use them (found by listing every script line's step against `autotest.odin`'s cases); they need
porting to the Lua tree's steps before a full `./build.sh scenes --all` can pass:

- **full** tier: `agent` (`agent.txt`), `agent-status`, `agy` (`agy-1.txt`), `agy-accounts`,
  `bell`, `buttons`, `changes`, `claude-feeds`, `claude-runtime`, `claude-sessions`
  (`claude-sessions-1.txt`), `codex` (`codex-1.txt`), `copilot` (`copilot-1.txt`), `dead-tab`,
  `files` (`files-1.txt`: also `files_time`), `files-nested`, `harness-setup`
  (`harness-setup-missing.txt`, `harness-setup-nix.txt`), `keep-sessions`
  (`keep-sessions-2.txt`), `polish`, `reload`, `run-home` (`home.txt`), `sidebar`
  (`sidebar-1.txt`), `subagents-v2`, `update`, `usage-claude`, `usage-codex`
  (`usage-codex-1.txt`), `worktrees` (`worktrees-1.txt`);
- **required** tier: `jobs` (`jobs.txt`), `settings` (`settings.txt`), `setup` (`setup.txt`,
  `setup-accounts.txt`) — ported in RC part 2 (above), with `update`;
- **manual** tier: `looks` (`looks.txt`).

The sibling `w15-rc` lane owns `tests/scripts/`; this list is the state at `b355fc68`, not after
its fixes.

### Study 06 / Wave A + Wave B overhaul & UI freeze fix

- **Wave A (plumbing):** Added window-scoped command result delivery (`window.last_result`),
  project search, editor symbol outline, git worktrees/changes, saved session history, and
  control-plane projections for Settings, Tool Library, Atlas, Dry Docks, and Jobs while preserving
  web/hub redaction and trust boundaries.
- **Wave B (4 reviewed lanes, integrated locally):** Initial Study 06 visual and interaction pass
  plus legacy feature recovery across Bridge/Projects/Chats/Palette/Deck (Lane 1), Work/IDE/Jobs/Inspector/
  Changes/Answer (Lane 2), 20-section Settings + Tool Library + Mods/Skills/Crew/Policies/Overlays
  (Lane 3), and Violet Atlas + Sea-Glass Dry Docks (Lane 4). Fixed Clay leaf-node clip overflow,
  modal `Escape` dismissal when unfocused, and address-bar alignment.
- **UI freeze fix:** Eliminated 6.08 s periodic stalls on 1,500-project Macs: memoized `fs_real`
  during control-plane gathers, scoped instruction native discovery to the active workspace, checked
  existence before `realpath`/symlink-ancestor walks in customization/skill/subagent discovery
  (keeping credential & agy-profile guards first), moved heavy Settings/Tools disk inventory to
  on-demand cached refresh (60 s / store-bump / project-change), added trusted-VM decoded view
  caching invalidated on `host_set_view`, and restricted 500 ms async polls to the `files`
  selector when State & control-plane revisions are unchanged. Steady-state gather dropped from
  ~6,077 ms to ~3.5 ms (~1,700× faster) and click Lua recomposition dropped from ~32–36 ms to
  ~0.3–3 ms (~15× faster).

### Post-Wave B acceptance (in progress, local only)

- Against `e0ba5af8`, `./build.sh scenes --changed b41180d8 --no-build -j 3` passed 26 of 64
  scenes. The failures include retired screen selectors and missing behavior; neither counts
  as a pass. The earlier RC results above are not acceptance of the expanded interface.
- Through `84bf513c`: local Settings file editing and sharing, Crew authoring, independent
  project/session/chat flows, declared app selection, browser controls, the expanded Files tree
  and Changes navigation. The host check without test hooks and 102 Lua tests passed. Live
  interaction checks and native/web/phone comparisons remain necessary before a parity claim.

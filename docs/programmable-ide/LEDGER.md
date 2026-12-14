# Deckhand Programmable IDE — W00–W15 Progress & Evidence Ledger

- **Base commit:** `643a9c1d419710a75b7ac17a0f461774065a4175` (`origin/main`, `v0.25.0`)
- **Integration branch:** `feat/programmable-ide`
- **Integration worktree:** `/Users/mcfalljb/workspace/projects/deckhand-worktrees/programmable-ide`
- **Toolchain:** Odin `dev-2026-09` (`/nix/store/vgy4q9k86lszpf7ccc8isqgiyzw75pf6-odin-dev-2026-09/bin/odin`), Xcode clang (`/usr/bin/clang`), Node `v24.19.0`, Python `3.14.5`
- **Subagent model:** `claude-bridge-work/claude-opus-5-5`

## Locked Decisions (User-Approved 2026-12-13)
1. **L1 · Core-owned Document Service:** `src/core` owns open/unsaved editor buffers, base revisions, dirty sync, and crash-recovery copies. Native editor & desktop web edit the exact same authoritative buffer (including Mac window closed and Linux-only core); Settings inline editor shares the IDE buffer.
2. **L2 · Host-side Lua Composition (No WASM):** Lua defines shared UI composition, components, actions, themes, and mods. Native Odin (Clay/Sokol) and web TS/Preact render the same semantic tree via incremental reactive updates; typing/terminal/scroll/drag/focus/IME stay client-local. Runs windowless including headless Linux core.
3. **L3 · Live-Synced Reusable Setup Templates:** Setup templates live-sync across linked projects with provenance, compatibility preview, local-override respect, and grouped ledger undo.
4. **L4 · Themes:** Study 06 Dark/Light as default Lua themes + all existing Looks (`Graphite`, `Warm`, `Ghostty` dark/light) ported as selectable Lua themes.
5. **L5 · macOS Bundle ID Flip:** Flip `dev.pi-desk.app` → `dev.deckhand.app` with v3 signing, `WINDOW_IDS` update in `src/trust/trust.odin`, `HOLDER_REV` 9→10 bump, and data-dir move (`pi-desk` → `Deckhand` + symlink).
6. **L6 · Zero Legacy UI at W14 Cutover:** All superseded Odin screen builders and hardcoded Preact views deleted by W14. Every existing supported feature at `643a9c1d` preserved in the new Study 06 + Phone Study 03 IA; retired items from `#619–#621` stay retired. Grow-only wire schemas (`schema/released-v1.json`, `schema/released-holder.json`) and `src/core` boundary preserved.

## Package Status Matrix

| ID | Package | Status | Evidence / Commit |
|---|---|---|---|
| W00 | Baseline, inventory, #577 check, worktree | **Done** | Clean worktree at `643a9c1d`; `./build.sh` green; 2378/2378 Odin unit tests pass (incl. `#577` tests); 137/137 web tests pass; `W00-INVENTORY.md` |
| W01 | Architectural contracts, `src/uiir`, `src/surface_registry.odin` | **In progress** | `W01-ARCHITECTURE.md` complete; W01-A `src/uiir` merged after R2 clean pass (`967d307c`, 13/13 tests); W01-B `src/surface_registry.odin` running |
| W02 | Lua UI runtime (`src/lua_sandbox/ui_vm.odin`, `src/uilua`, `tools/deckhand-ui-host`, `src/core/ui_view.odin`, `src/core/ui_supervisor.odin`) | **In progress** | Wave 2 (`programmable-ide-uilua`) |
| W03 | Transactional reload, rollback, pre-Lua recovery & diagnostics | **In progress** | Wave 2 (`programmable-ide-uilua`) |
| W04 | Study 06 tokens/themes, native UI tree walker (`src/ui_tree.odin`), web/phone IR renderer (`web/src/uitree/`) | Pending | Wave 3A/3B |
| W05 | Proof A: live Inspector section replacement, badge, broken reload recovery | Pending | Wave 3A |
| W06 | Integrated desk proof: navigator, 2 tabs, split terminal/editor, Settings overlay, one-file user sidebar mod, desktop web (windowless + Linux), phone Inspector, perf/latency | Pending | Wave 3 |
| W07 | Core-owned Document Service (`src/core/doc_*`), workspace/checkout IDs, IDE working sets, job owner vs run target | **Done** | Merged after R2 clean pass (`7dd9325a`, 61/61 combined W07+W08+W08A+docs+json_guard tests passing) |
| W08 | Harness capability matrix, unified tool catalog/resolver, instruction plans, live-synced Setup Templates (`src/core/setup_templates.odin`), fixture adapter proof | **Done** | Merged after R2 clean pass (`a84b70e7`, 1098/1098 core tests, fixture adapter proof) |
| W08A | Delegated Agent Access D16 (`src/core/delegation.odin`, provenance, grouped undo, safety-dial migration) | **Done** | Merged after R2 security pass (`af5f7a3e`, 16/16 delegation tests, 42/42 contract tests, `.Harness_Overlay` hardened) |
| W09 | Full Desk, IDE, Inspector, Palette, Notifications, Handoff, Onboarding, Skipper (native + desktop web + phone) | Pending | Wave 4A |
| W10 | Control Plane: Settings overlay + inline shared editor, Instructions, Tool Library, Project Tools, Context, Setups, Agent Access | Pending | Wave 4B |
| W11 | Automation: Atlas Control Center, Ship's Log, Jobs | Pending | Wave 4C |
| W12 | Dry Dock (4 methods, no lifecycle) | Pending | Wave 4D |
| W13 | Mod SDK, API reference, component explorer, ported examples, packaged replacement proof | Pending | Wave 5A |
| W14 | Cutover: Bundle ID flip (`dev.deckhand.app`), Skipper icons, delete all superseded Odin & Preact UI screens | Pending | Wave 5B/C |
| W15 | Release Candidate: full CI/scenes/Linux/docs/adversarial review/evidence + owner-only checklist | Pending | Wave 5D |

# W01 — Architectural Contracts & Decision Records (implementation-ready spec)

Read-only analysis of worktree `programmable-ide` at `643a9c1d` (origin/main, v0.25.0) against the
handoff (Release-Plan.md §03–§10, Release-Preflight.md, Technology-Decision.md, Web-and-Phone.md)
and the six locked user decisions. No repository file was modified. Every `path:line` below was
read at `643a9c1d`.

Locked decisions this spec implements (L1–L6):
- **L1** Core-owned document service (`src/core`) owns open/unsaved buffers, base revisions, dirty
  sync and crash-recovery copies; native and desktop web edit the same authoritative buffer (Mac
  window closed or Linux-only core); the Settings inline editor shares the IDE buffer.
- **L2** Host-side Lua composition only (no browser Lua/WASM). One semantic tree, rendered by
  Odin (Clay/Sokol) and TS/Preact with incremental updates; typing/terminal/scroll/drag/focus/IME
  stay client-local; must run windowless, including a headless Linux core.
- **L3** Reusable agent-setup templates live-synced across projects (provenance, compatibility
  preview, local-override respect, undo).
- **L4** Themes: Study 06 Dark/Light default; every existing Look in `src/theme.odin` ported as a
  selectable Lua theme.
- **L5** Bundle ID flip `dev.pi-desk.app → dev.deckhand.app` (v3 signing, trust `WINDOW_IDS`,
  `HOLDER_REV` bump, data-dir move with link).
- **L6** Zero maintained legacy UI at W14; `schema/released-v1.json` and
  `schema/released-holder.json` stay grow-only; `src/core` never imports window code.

---

## 0. Verified facts that shape the contracts

| # | Fact (current code) | Where | Consequence |
|---|---|---|---|
| F1 | The whole shell is one hand-written Clay pass. `ui_layout` calls ~30 screen builders and overlay layouts in a fixed order | `src/ui.odin:617-686` | These calls are the "which children" decisions the Lua tree replaces. |
| F2 | Pane geometry is read back from **named** Clay elements (`"panes"`, `pid(p,"pane_body")`, `pid(p,"pane")`, `"terminal"`) | `src/ui.odin:2342-2369`, `src/main.odin:612-620` | If Lua renames or drops a node, `p.rect` becomes `{}` and `panes_fit_terms` resizes a terminal to nothing. The registry has to own these rects (§5). |
| F3 | Overlay paint order comes from scanning render commands for 25 hard-coded element names | `src/main.odin:516-528`, `src/ui.odin:2497-2501` | Every new overlay means editing this list. It is replaced by layers (§5). |
| F4 | Hit testing is a priority chain of ~60 `if … do return` checks over a 70-variant `Hit` union, mostly `clay.PointerOver(clay.ID("name"))` | `src/ui.odin:2034-2123, 2170-2248`; `src/ui_overlay.odin:39-63` | Paint order, hit order and modal blocking are three separate copies of one ordering. |
| F5 | Z-layers already exist as constants: `Z_POPOVER 8, Z_MODAL 20, Z_MODAL_PROMPT 24, Z_MODAL_POPOVER 30, Z_TOAST 40, Z_TOOLTIP 50` | `src/ui_overlay.odin:11-16` | They become the seed of the `Layer` enum. |
| F6 | A layout-time hit registry already exists (`UI_Hit_Entry{id, hit, tip, pane_id, clip_id}`) | `src/ui_kit.odin:20-28, 60-160` | The surface registry grows from it rather than starting from scratch. |
| F7 | Editor buffers (piece table, undo, dirty, disk hash) live in the window, keyed by tab id; saves and watch run in the window | `src/editor.odin:55-80`, `src/editor_buffer.odin:1-40`, `src/editor_file.odin:200-256` | Today a window crash loses unsaved edits ("unsaved edits are not kept", `docs/PERSISTENCE.md:~63`, `src/core/persist.odin:1090`). L1 moves authority to core. |
| F8 | `editor_buffer.odin` imports only `core:slice`, `core:strings` | `src/editor_buffer.odin:20-21` | The piece table can move into `src/core` unchanged. |
| F9 | Core only knows `Tab_Facts.dirty` and drives editor views through `Window_Op.View_Open/View_Goto/View_Drop/View_Moved/Files_Deleted` | `src/core/window_hooks.odin:68-99, 160-167` | With no window there is no buffer at all, so a web client cannot edit. |
| F10 | One link is attached at a time (window **or** browser **or** hub); a browser "views elsewhere until its user takes the view" | `src/core/window_link.odin:104-154, 1750-1757` | Concurrent native and web editing is not possible today. The doc service still has to accept N attachments (handoff, future multi-view), see §6.4. |
| F11 | The state stream rebuilds **every** section's JSON at each flush and diffs by string | `src/core/state_wire.odin:148-288` | That is fine for State. It is unsuitable for a 5–20k-node UI tree, so the UI tree gets its own patch messages (§3.4). |
| F12 | Core already computes browser-only keyed views (`web`, `webp:<key>`, `webs:<p>:<id>` …), "with these very procs" the native window uses | `src/core/web_view.odin:1-40`, `state_wire.odin:204-208` | This is the precedent for `deck.view` projections being computed by one shared proc set. |
| F13 | Unknown JSON message types are ignored by the web client (`jsonHandlers`) and new frame kinds are allowed | `web/src/link.ts:402-458`, `src/corewire/wire.odin:9-13` | `ui.*` and `doc.*` messages are purely additive. |
| F14 | `src/core` may import only `../ghostty ../zstd ../sqlite ../holderwire ../updatesig ../jsonguard ../shellguard ../trust ../corewire` | `scripts/check-core-boundary.sh` (`check_dir src/core …`) | Core **cannot** import `src/lua_sandbox` (it links `build/lua/liblua.a`). The headless UI host has to be a separate process, and the IR package has to be pure. |
| F15 | `deckhand-mod-host` already ships on macOS **and** Linux, config over an inherited fd, keepalive fd, never reads sources from disk; its `deck.call` is synchronous (35 s timeout) | `tools/deckhand-mod-host/main.odin:1-30, 284`; `scripts/pack-linux.sh:46`; `src/core/mod_host.odin:1167-1185` | The process model can be reused. The blocking call pattern cannot be used for UI. |
| F16 | Lua sandbox: 16 MiB alloc cap, instruction and wall budgets, text-only chunks, no io/os/package/debug | `src/lua_sandbox/sandbox.odin:1-50` | Kept as the base for both UI VMs. |
| F17 | Mod presentation today is three fixed schemas (panel table/markdown/buttons, bar, style), UI-only, never in `get_state` | `src/core/mod_surfaces.odin:1-80`; `state_wire.odin:112` | These get ported onto ordinary components. The isolation rule stays. |
| F18 | Looks: `Theme_Id {Graphite, Warm, Ghostty}` × dark/light in `THEMES`/`THEMES_LIGHT`, `EDITOR_COLORS(_LIGHT)`, `PANE_DIM(_LIGHT)`, `TERM_COLORS(_LIGHT)` (core) | `src/core/theme_core.odin:34-38`; `src/theme.odin:235-442, 313-393`; `src/core/term_palette.odin:18-92` | 3 looks × 2 appearances × 4 tables to port. `Settings.theme: Theme_Id` is on the released wire (`schema/released-v1.json` `Theme_Id` = graphite/warm/ghostty). |
| F19 | Study 06 ships **dark tokens only** (`style.css :root`, `finish.css :root[data-theme=Midnight]`, `modes.css` Graphite/Marine). It has no light palette | `Study06-source.zip` | The Study 06 **Light** values need a design source (open item Q4). |
| F20 | Bundle id is literal in 6 code sites and 4 test/scripts sites; `WINDOW_IDS` is compiled into the **holder** | §7 | Changing trust means a `HOLDER_REV` bump (9 → 10). |
| F21 | Authority: `Command_Who` (`.User_Here` = 96 commands, `.User` = 80); hub callers refused `User_Here`; browsers refused all `User_Here` except 3 and refused `WEB_REFUSED` | `src/core/command_table.odin:10-21`; `src/core/commands.odin:1158-1187, 1336-1356` | This is the input to the guardrail audit (§2). |

---

## 1. Keep / Refactor / Replace decision records

Format per record: **current failure · ideal contract · options (A recommended) · proof on the hardest
real example · migration & deletion gate · owner · decision date**. Owners are roles because people
are assigned at kickoff (Release-Plan §08). Decision date for all records: **2026-12-13
(proposed), ratify at W01 exit.**

### DR-01 · Screen builders and routing (`src/ui.odin`, `src/ui_*.odin`, `src/main.odin` frame)
- **Current failure:** F1/F4. Any UI change edits Odin builders, the `Hit` union, `ui_hit` and
  often `FRAME_OVERLAY_NAMES`. Screen-sync hooks (`deck_sync`, `settings_page_sync` …,
  `ui.odin:629-634`) are per-screen return hacks.
- **Ideal contract:** `ui_layout` becomes *apply deltas → evaluate invalidated components → commit
  `uiir.Tree` → walk committed tree into Clay → reconcile surfaces → paint by layer*. Odin owns
  primitives (one renderer per `Node_Kind`) and protected native controls only.
- **Options:** **A. Replace builders with a Lua-tree walker `ui_tree_layout(tree)` in a new
  `src/ui_tree.odin`; keep `ui_draw`, `draw_round_rect`, `draw_border`, text and icons.** B. Keep
  builders and add Lua slots inside them. B is rejected: it is the "screen-by-screen shim that
  quietly remains the real UI".
- **Hardest proof:** the split-pane desk (`pane_tree_layout`, `ui.odin:903`) with a tab drag
  ghost, peek scrim (`main.odin:651-660`), palette over a modal picker, and Settings
  master-detail. Committed-tree output has to produce rect-for-rect equal `p.rect/p.frame/app.centre`
  (§5.6 equivalence test).
- **Migration/deletion:** W02 walker behind dev switch `DECKHAND_UI_TREE=1` (dev builds only;
  `check-release-build.sh` forbids it in release). The switch is deleted at W14. Each Odin builder
  is deleted in the same PR that ports its screen. W14 gate: `rg 'clay.UI\(clay.ID\("' src/ui_*.odin`
  only matches primitive renderers.
- **Owner:** Native engine lead (W01/W02).

### DR-02 · Hit testing, overlay stack, focus, geometry → Surface & Layer Registry
- **Current failure:** F2–F5. Three orderings (paint, hit, event dispatch `overlay_modal_event`)
  are maintained by hand. Geometry is keyed by element names.
- **Ideal contract:** one committed `Surface_Registry` per frame drives paint partition, clip,
  hit, modal blocking, focus traversal and accessibility (§5).
- **Options:** **A. New `src/surface_registry.odin` (package main), populated by the tree walker
  and by native surfaces, in shadow mode first.** B. Extend `UI_Hit_Entry` only. B is rejected
  because it does not cover paint order or native surfaces.
- **Hardest proof:** peek over split panes with a tooltip above it. Mod prompt over the job sheet
  over a picker (Z 24/30/20). A Lua rename of the pane container must leave the terminal grid
  unchanged.
- **Migration/deletion:** shadow (W01) → consumers switch (W02–W04) → delete
  `FRAME_OVERLAY_NAMES`, `frame_overlay_start`, `ui_overlay_start`, the name chain in `ui_hit`,
  `overlay_modal_event`'s hand order (W14).
- **Owner:** Native engine lead.

### DR-03 · Native primitives (`src/ui_kit.odin`, `ui_overlay.odin` placement, scroll, text)
- **Current failure:** none functional. They are coupled to callers through `Hit` variants.
- **Ideal contract:** `ui_kit` procs become the renderers for `Node_Kind.Button/Field/Badge/…`,
  taking `^uiir.Node` plus resolved tokens. `place_popover` (`ui_overlay.odin:76`) stays the
  single placement algorithm, also mirrored in TS.
- **Options:** **A. Keep and adapt signatures.** B. Rewrite. B is rejected: no evidence it is needed.
- **Hardest proof:** `ui_text_input` caret scroll plus IME marked text in a Lua-placed field.
- **Gate:** Release-Plan §03 benchmark of measurement/clipping/overflow before W06.
- **Owner:** Native engine lead.

### DR-04 · Themes (`src/theme.odin`, `src/core/theme_core.odin`, `src/core/term_palette.odin`, `web/src/theme.gen.*`)
- **Current failure:** a look is a compiled enum (F18). Web themes are generated from Odin
  (`web/src/theme.gen.ts` header). Mods cannot add a look.
- **Ideal contract:** a theme is a Lua module `ui/themes/<id>.lua` returning
  `{id, name, appearance = {dark = Tokens, light = Tokens}}` where `Tokens` covers the `Theme`
  struct fields (`theme.odin:235-264`) plus `editor` (`Editor_Colors`), `term` (`Term_Colors`),
  `pane_dim`, `font_family`, and the Study 06 additions (`rail`, `pop`, `line`, `hi`, `green`,
  `warm`, `purple`, `sel`). Resolution (Lua → validated `uiir.Theme`) happens in the UI host. Native
  copies into the existing `Theme` struct, so `theme()` call sites are untouched. Web receives the
  same resolved token table as CSS custom properties.
- **Persistence:** add grow-only `Settings.look: string` (Lua theme id, `""` = default
  `deckhand.study06`). Keep `Settings.theme: Theme_Id` on the wire and in `workspace.json`, mirrored
  for downgrade: `look ∈ {graphite,warm,ghostty}` ⇒ `theme` = that value, else `theme = .Graphite`.
  Migration: a saved `"theme"` key (persist.odin:686/896) sets `look` to it. With no key, the
  user never chose, so they get Study 06 (the intended new default). `Set_Theme{name}` stays as
  an adapter; add `Set_Look{id: string}`.
- **Options:** **A. Lua source of truth + resolved-token copy (above).** B. Add `Study06` to
  `Theme_Id`. B is rejected because mods still could not add looks and it changes the zero-value default
  semantics.
- **Hardest proof:** switching look while a terminal prints: the palette swaps at a frame
  boundary, `term_fits_forget` only runs if `font_family` changed (`main.odin:596-603`), and the web
  matches by token hash.
- **Contrast invariant:** keep `flash_test`/`pane_motion_test` contrast assertions as a
  `theme_check(tokens)` run on every theme load. A failing user theme falls back to the default with a
  diagnostic.
- **Deletion:** `THEMES`, `THEMES_LIGHT`, `EDITOR_COLORS*`, `PANE_DIM*` tables → generated
  fallback `theme_builtin.odin` holding **only** the default theme for pre-Lua recovery (W14).
  `TERM_COLORS` stays in core as recovery fallback, with the canonical values coming from Lua.
  `web/tools/theme.mjs` is retargeted to the Lua themes.
- **Owner:** Design systems + Native engine. **Blocker:** Q4 (Study 06 light palette).

### DR-05 · Lua runtime (`src/lua_sandbox/*`)
- **Current failure:** two profiles (one-shot `run`, `Mod_VM`). Neither has a pure render phase,
  owned-string copy-out or keyed output. `deck.*` calls are synchronous.
- **Ideal contract:** a third profile, **`UI_VM`** (new `src/lua_sandbox/ui_vm.odin`), built on the
  same allocator/hook/safe-libs: load package → `render(component, props, state)` with
  **side effects disabled** (`deck.actions.dispatch`, `deck.exec`, timers raise inside render) →
  returns a Lua table that a C-side walker copies straight into a `uiir.Tree_Builder` (no JSON
  round trip in-process). Budgets per invalidation batch.
- **Options:** **A. New profile in the same package plus a new pure-Odin package `src/uilua`
  (component registry, invalidation, reconciliation, intents) importing `lua_sandbox` and
  `uiir`.** B. Fork the mod VM. B is rejected because it duplicates sandbox hardening.
- **Hardest proof:** 2,000-row virtual list (tool catalog) re-render after one row change. Only
  that component re-evaluates and the patch holds one `put`.
- **Owner:** Runtime lead (W02).

### DR-06 · Mod supervisor and fixed surface schemas (`src/core/mod_host.odin`, `mod_surfaces.odin`, `tools/deckhand-mod-host`)
- **Current failure:** presentation is limited to panel/bar/style. `mod_send_command` blocks
  (F15). Policy is dial-based (§2).
- **Ideal contract:** keep process isolation, token binding, quarantine. Add async messages
  `ui.render.req{slot, component, props_rev, profile}` → `ui.render.res{tree_fragment}`, bounded and
  revisioned, never awaited by a frame. `deck.panel/bar/style` become library code in the
  bundled Lua package that emits ordinary components (W13 port of shipped examples).
- **Options:** **A. Keep supervisor, add async UI channel.** B. Replace host implementation.
  B stays open only if W05 measurements fail the scheduling budget.
- **Deletion:** `Mod_Panel/Mod_Bar/Mod_Style` state sections and `MOD_SURFACE_PRELUDE` panel/bar
  helpers at W14 (`mods` state section kept on the wire, emptied, grow-only).
- **Owner:** Runtime lead + Security reviewer.

### DR-07 · Headless UI host (new `tools/deckhand-ui-host`)
- **Current failure:** web UI is a second implementation (`web/src/app/*.tsx`). It cannot be
  composed when the window is closed or on Linux.
- **Ideal contract:** §4. A core-supervised process running the **same** `src/uilua` + bundled
  package as the window, emitting `uiir` patches for each subscribed web client profile.
- **Options:** **A. Separate binary `deckhand-ui-host` (sibling of `deckhand-mod-host`,
  shipped in `Deckhand Core.app/Contents/MacOS/` and the Linux tarball).** B. A `--ui` mode of
  `deckhand-mod-host`. B is acceptable if the binary-count budget matters, but A keeps the
  trusted-package host separate from untrusted mod hosts.
- **Owner:** Runtime lead (W02 scaffold, W04 web).

### DR-08 · Shared UI IR (new pure `src/uiir`)
- **Ideal contract:** §3.3. Node structs, validation, Node_Id hashing, JSON codec for
  `ui.full/ui.patch`, `uiir_check()`. Imports `base:*`, `core:*`, `../jsonguard` only.
  Added to the core allowlist in `scripts/check-core-boundary.sh` (and
  `tests/check-core-boundary-test.sh`) as a pure package (`check_dir src/uiir "../jsonguard"`).
- **Owner:** Native engine lead.

### DR-09 · State projection and wire (`state_wire.odin`, `window_link.odin`, `web_view.odin`, `web/src/state.ts`)
- **Current failure:** F11. The Lua view would otherwise subscribe to whole serialized sections.
- **Ideal contract:** keep `state.full/state.delta` unchanged (grow-only). Add **`deck.view`
  projections** as pure procs in new `src/core/ui_view.odin`:
  `ui_view_json(s: ^State, selector: string, scope: Ui_View_Scope) -> (json, hash)`, used by
  (a) the window's local VM over its replica and (b) core for the headless host. Projections
  strip confirmation tokens, `harness_flags`, paths outside scope (same redaction rules as
  `state_sections` for hub/web, `state_wire.odin:152-162`).
- **Deletion:** `web_view.odin` sections (`web`, `webp:`, …) become `deck.view` selectors and
  are removed after the web Preact sidebar is deleted (W14). Wire names stay answerable while
  any released web bundle can request them (the core serves its own web assets, so it can
  drop them in the same release as the assets).
- **Owner:** Core services lead.

### DR-10 · Commands, palette actions, keybindings (`src/core/command_table.odin`, `src/actions.odin`, `src/menubar.odin`)
- **Current failure:** `ACTIONS` (window, 264 rows of closures, `actions.odin:67`) and
  `COMMAND_SPECS` (core) are two registries. Mods have `deck.action` only.
- **Ideal contract:** **one typed action registry** `Action_Spec` (§3.2 `deck.actions`) served to
  Lua, palette, macOS menu (`menubar.odin`), CLI `list_commands`. Core commands are actions of
  kind `.Core` whose args schema is the existing `cmd:` tag metadata. Window-only steps
  (`prepare`, `pick_folder`, `ui`) are actions of kind `.Native`.
- **Owner:** Core services lead.

### DR-11 · Editor and documents (`src/editor*.odin`, `src/core/editor*_core.odin`) — **Replace ownership**
- **Current failure:** F7/F9/F10. Second editor views are second writable copies. A crash loses edits.
- **Ideal contract:** §6. `src/core/doc_service.odin` owns text, revisions, undo, disk base,
  journal. Window and web hold replicas plus client-local cursor/selection/scroll/IME.
- **Options:** **A. Core authority + server-ordered op rebase (§6.3).** B. Window authority with
  core journal shadow. B is rejected: it is a permanent dual write and fails L1 (window closed).
- **Hardest proof:** Release-Preflight "Recover unsaved work" pass: kill only the window with
  dirty source, Settings and Lua buffers, change one original on disk, reopen, recover and
  compare. Never clobber, never resend input.
- **Deletion:** window `editor_file.odin` save/watch, `Editor.buf` authority, `Tab_Facts.dirty`
  writer (kept on the wire, written by core) at W07 exit.
- **Owner:** Core services lead (W07).

### DR-12 · Guardrails / Safety Dial / approvals (`safety_dial.odin`, `mod_host.odin` policy, confirm modes, ledger)
- **Current failure:** stacked dials, caps, approval queues and blanket user-only refusals (§2).
- **Ideal contract:** one decision point, the D16 delegation service (W08A), plus a small set of
  hard invariants enforced natively; everything else is replace-with-undo via `ledger.odin`
  groups. Classification in §2.
- **Owner:** Security reviewer + W08A lead.

### DR-13 · Trust / update / holder / signing — **Keep, additive change** (§7)
- **Owner:** Release lead. Gate: §7 checklist plus the `tests/scripts/update*.sh` scenes.

### DR-14 · Web client (`web/src`)
- **Ideal contract:** keep `wire.ts`, `link.ts`, `state.ts`, `term*.ts`, `push.ts`, pairing. Add
  `web/src/uitree/` (IR store applying `ui.full/ui.patch`, Preact renderer per `Node_Kind`,
  surface adapters: terminal → existing `Term.tsx`, editor → new web editor over `doc.*`,
  browser/app → placeholder card with "Open on Mac").
- **Deletion:** `Sidebar.tsx`, `Deck.tsx`, `Bars.tsx`, `TabBars.tsx`, `AtlasPage.tsx`, `Phone.tsx`
  screens at W14. `App.tsx` shrinks to link/pairing/route shell.
- **Owner:** Web lead.

### DR-15 · Agent setup templates (L3) (new `src/core/setup_templates.odin`)
- **Ideal contract:** `Setup_Template{id, rev, name, harness, model?, selections[] (catalog
  refs), provenance{source, author, created_from}}`; per project `Template_Link{template_id,
  mode: Live|Pinned(rev), overrides: map[selection_id]Inherit|On|Off}`. A template edit bumps `rev`,
  then the resolver computes a per-project **compatibility preview** (applies / blocked / missing /
  overridden-locally) and applies only to `Live` links, never touching keys present in
  `overrides`. Each sync is one ledger group (undo restores the exact previous resolution and
  refuses on intervening edits, matching `ledger_undo_refusal`, `ledger.odin:1042`). Templates store
  references only, never credentials, consent or copied instructions (Release-Plan §07).
- **Owner:** W08 harness services lead.

---

## 2. Guardrail Audit

Legend: **R** = remove · **U** = replace with undo · **S** = remembered scope (D16 grant) ·
**H** = hard invariant (with the concrete adverse outcome it prevents). Hub = another machine's
core (`caller_from_hub`); Web = paired browser (`caller_from_web`). "Material" = Release-Plan §04
step 4 (new external effect, wider scope, changed execution powers, irreversible).

### 2.1 Safety dial, master switches, pauses, breakers (`src/core/safety_dial.odin`)
| Guardrail | Where | Class | Decision / adverse outcome |
|---|---|---|---|
| `Safety_Dial` Strict/Balanced/Free × {Mods, Atlas_Memory, Atlas_Skills}, `set_safety_dial` User_Here | `safety_dial.odin:13-75` | **S** | Retire as authority. Migration: an explicitly chosen **Strict** becomes a standing "agents may only propose in this area" user preference (an explicit user decision is kept). Default Balanced becomes no grants. **Free** is never reinterpreted as a grant for new operations; it only keeps its current effect on already-loaded display mods until a grant replaces it. |
| `set_atlas_learns` / `set_mods_enabled` master switches (User_Here, default off) | `:77-100` | **R** (as guardrail) | Become ordinary preferences. Bundled UI is **not** subject to `mods_enabled` (it is the product). User mods/overrides on/off maps to recovery "bypass overrides". |
| `learning_paused` / `mods_paused` emergency pause | `:101-140` | keep as user control | It is the D16 "Pause" control. |
| Resume refused from hub/web ("only the local user can resume …") | `:102-104, 120-122` | **H** for hub · **R** for web | Hub: another machine resuming agent writes here is not this user's consent. Web is the paired user, so allow. |
| Learning undo circuit breaker (≥5 changes, >30 % undone / 7 d → global pause) | `:160-259` | **S** | Suspend only the offending grant (agent × scope) and post a receipt. A global pause punishes unrelated work. |
| Mod undo circuit breaker (same thresholds) | `mod_host.odin:1886-1918` | **S** | Same as above. |

### 2.2 Mod policy and lifecycle (`src/core/mod_host.odin`, `mod_surfaces.odin`)
| Guardrail | Where | Class | Decision / adverse outcome |
|---|---|---|---|
| Agents never overwrite user-owned mods (`created_by=="user"`) → "propose a separate mod id" | `:19, 2557-2558, 2580-2588` | **S** | Allowed inside a grant naming that mod ("Fix my compact-sidebar mod"), with history and undo. Without a grant, return a preview copy instead of a refusal. |
| Non-local callers cannot create `created_by="user"` | `:2597-2598` | **H** | Genuine origin labels: an agent forging user authorship would escape attribution, undo history and review. |
| Proposal policy by dial; `Pending_Approval` queue; `mod_approve` User_Here | `:1922-1942, 2003-2029` | **S** | Inside grant: apply, validate, hot-reload, one ledger group. Outside: proposal plus preview (Atlas background suggestions stay proposals). |
| Exec capability: every new version waits for approval on every dial (hash-pinned) | `:1926-1931` | **H** (narrowed) | Prevents an agent editing an exec mod to run arbitrary commands on the Mac. Narrow the pin to the **executable payload hash** (exec specs plus code reachable from `deck.exec` callers), so display-only edits in a separate `ui/` file of the same mod do not re-prompt (Release-Plan §05 "Reload mod"). |
| Capability increase needs approval | `:1936-1938` | **S** → ask once | Material change (execution powers): one plain-language decision, remembered for that version. |
| Elevated caps get an isolated host; display-only share one | `:11-14` | **H** | Prevents an elevated mod reading a co-hosted mod's token or state. Isolation is not a prompt. |
| `MOD_MAX_ACTIVE_AGENT_MODS = 20` cap | `:66, 1678-1700` | **R** | Replaced by per-host CPU/memory budgets and grant scope. A count cap says nothing about harm. |
| Post-crash: mods start paused with bell | `:22-23` | **U** | Quarantine only the provider whose generation crashed and keep a launch-time recovery path. **H** part: after N failed starts, do not load the same generation (Release-Plan §05.5). |
| 3 consecutive errors/overruns → `Disabled_Blame`, token revoked | `:24-26, 50` | **H** | Stops a broken mod spinning CPU or blocking frames. Shown with Retry/Restore. |
| Failed reload keeps last good load | `:26` | **H** | Prevents a broken save blanking the UI. |
| Symlink/escape/`O_NOFOLLOW`/size refusals; binary bytecode refused | `:960-1104` | **H** | Prevents path traversal outside the mods root and VM exploits via crafted bytecode. |
| `mod_reload` User_Here (explicit reload local-user only) | `command_table` | **S** | Inside grant an agent may reload that mod. Hub refused (**H**). |
| `mod_ui_prompt_reply` User_Here | `command_table` | **H** vs agents/hub · **R** for web | No agent or hub may answer this Mac's prompt for the user. A paired browser is the user. |
| `mod_allow_hide_rows` (default false) + urgent rows never hidden | `mod_surfaces.odin:14-16` | **R** toggle · **H** urgency | Remove the toggle: hiding non-urgent rows is ordinary customization with undo. **Keep** native enforcement that waiting/question/error/needing-you rows and the approval bar are never hidden, otherwise a mod hides a permission prompt and an agent stalls or an unsafe confirm goes unseen. |
| Mod surfaces never in `get_state` (prompt-injection isolation) | `mod_surfaces.odin:11-13` | **H** | Prevents mod-authored text entering agent context as fact. Applies equally to all Lua UI output and `deck.ui.inspect` (inspect returns labels/bounds/ids only, scoped). |
| Text sanitised (control chars, bidi overrides), bounded | `mod_surfaces.odin:9-10` | **H** | Prevents spoofed origin labels and approval text. |
| `.Mod` caller id/caps bound from token, never JSON | `commands.odin:1152-1154, 1342-1347` | **H** | Prevents a mod impersonating another mod. |

### 2.3 Harness overlays (`src/core/harness_overlay.odin`)
| Guardrail | Where | Class | Decision / adverse outcome |
|---|---|---|---|
| Guard 1: literal expanded install/update command logged | `:9-12` | **H** | Prevents hidden command execution. |
| Guard 2: version pins only tighten | `:13-16` | **H** | Prevents a downgrade to a vulnerable harness. |
| Guard 3: status mapping never downgrades Working/Waiting/Permission → Idle | `:17-19` | **H** | Prevents hiding a permission prompt. |
| Only local user or `.Harness_Overlay` mods set overlays; `harness_overlay_approve` queue | `:748, 920-960` | **S** → ask once for install/update cmd | A new external effect is material. Status rules inside a grant apply with undo. |
| Per-mod/global count limits (16/64) | `:41-43, 826-835` | keep as resource bounds | Not a permission. |

### 2.4 Confirmations and destructive commands (`state.odin:343-355`, `command_table.odin`)
| Guardrail | Class | Decision / adverse outcome |
|---|---|---|
| `Settings.confirm[Caller_Kind][Command_Class]` = Ask/Trusted/Auto + confirm bar + tokens | **U/S** | Classes with a real restore become **U** for granted agents: `tab_close` (closed-tab restore, `closed_tabs.odin`), `fs_write` inside the grant's project, `delete` → Trash with restore. Classes **without** undo stay ask-once: `session_restart` of a busy agent (loses in-flight turn), `app_quit` with running work, `delete` outside Trash, `worktree_cleanup`, `changes_discard` (irreversible). Existing explicit user settings migrate as-is. Tokens never reach Lua (`deck.view` strips them). The approval control is a protected native node (§3.2 `ui.native`). |
| `confirm_close[Tab_Kind]` Auto/Always/Never | keep (preference) | A shell running a program cannot be undone (process killed), so keep asking there. |
| `open_link` class confirm (`markdown_link`) | **H** for agent/mod callers | Prevents silent exfiltration via URL. A user click needs no prompt. |
| `"a caller cannot act on its own tab"` (×6) | **H** | Prevents an agent killing or restarting itself mid-task to escape a turn or loop restarts. |
| `"Home cannot be closed"` | **H** (product) | Atlas home has to stay reachable. |

### 2.5 `User_Here` (96 commands) and web refusals (`commands.odin:1158-1187, 1349-1350`)
Hub refusal of all 96 is **H**: another machine's core reconfiguring this Mac's accounts, flags,
reachability or policies is not this user's consent. Classification for **agents** and **web** by group:

| Group (commands) | Agents | Web (paired browser) |
|---|---|---|
| Authority/reachability: `copy_control_token set_machines_reachable set_web_access set_web_listen web_pair web_devices web_revoke set_remote_machines machine_add machine_remove machine_rename machine_install machine_linger machine_login pi_handoff holder_replace holder_recover` | **H**. These hand out or widen authority. "Never let a customization authorize itself." | **H** except `machine_connect`, `show_no_session`, `set_sidebar_view` (already allowed, `WEB_USER_HERE_OK`). `web_revoke` from web should be **allowed** for revoking *another* device (lost phone). Decision Q2. |
| Execution powers / who approves: `set_confirm_policy set_claude_default_flags set_harness_flags set_pi_extension set_pi_path install_agy add_claude_account set_claude_account_default add_antigravity_account set_antigravity_account_default set_claude_usage set_update_check` | **H**. Changes execution powers or approval routes. | **S**. Allowed with undo, except `set_*_default_flags` (may hold secrets; already blanked on the web stream, `state_wire.odin:152-160`). Keep **H** there. |
| Agent-access governance: `set_safety_dial set_atlas_learns set_mods_enabled set_review_* set_atlas_model set_review_model set_investigator_model set_atlas_auto_investigate set_memory_fts_retention set_prompt_recall set_memory_cross_project set_mod_allow_hide_rows` | **H** (grant management goes through D16's trusted route only) | **S** (the user, on their device). Grant *creation* from web is decision Q2. |
| Approval answers: `proposal_approve proposal_dismiss rule_approve mod_approve harness_overlay_approve mod_ui_prompt_reply action_item_answer panel.action atlas_case_* rejection_restore adoption_restore` | **H**. An agent approving its own proposal is self-authorization. | **R** (allow): the user answering from a phone is the point of web access. |
| Ordinary reversible authoring: `subagent_profile_set/create/clone subagent_adopt subagents_adopt_all skill_graduate skill_verify skill_remove policy_set policy_suggest synthesis_run ledger_record job_save set_home_dir set_folder set_files_hide_ignored set_notify set_notifications set_sidebar_view` | **S**. Inside a grant, apply with ledger undo. | **S/R**: allow. `WEB_REFUSED` (`instructions_set instructions_adopt skill_set_scope skill_trust_assets skill_adopt skills_adopt_all skills_trust_all`) is removed except `skill_trust_assets`/`skills_trust_all` (**H**: they mark executable assets trusted, which changes execution powers). |
| Irreversible: `subagent_profile_delete subagent_profile_purge skill_purge adoption_purge memory_curate` | **U** where an archive exists (`subagent_profile_archive`); purge stays user-only **H** (irreversible data loss). | allow with confirm |
| Browser consent bars: `browser_dialog browser_permission browser_popup browser_external browser_download browser_upload_answer browser_agent_take_over` | **H**. Web/OS consent stays authoritative. | **R**: allow (user's answer). |
| Retired: `set_chats_readonly` (always false), `agents_md_propose` (flow retired in #621) | **R**. Keep the wire names answering a fixed "retired" error (grow-only `released-v1.json`). | same |

### 2.6 Atlas, skills, memory, jobs, reports
| Guardrail | Where | Class | Decision / adverse outcome |
|---|---|---|---|
| Untrusted source (web/tool_output/pasted/job) cannot modify/supersede/archive loaded memory; Strict requires approval for memory/skill writes | memory/skills `fail(...)` strings | **H** for untrusted-source rule · **S** for the dial part | Prevents prompt-injected text becoming persistent instructions. |
| Locked skill: only local user edits/unarchives/unlocks | skills | **H** | A lock is an explicit user "no", and an agent unlocking it would override that decision. |
| "only the local user can adopt native subagents / delete profiles / trust assets" | subagents/skills | **S** (adopt) · **U** (delete → archive) · **H** (trust assets) | as §2.5 |
| Job-run control caller never creates/edits/deletes/runs jobs | `commands.odin:1348` | **H** | Prevents job self-replication or escalation. |
| "this job is disabled: only the user may run it now" | jobs | **H** | It is an explicit user decision. |
| `pi_report_refused` (web/hub cannot report pi status) | `commands.odin:1326-1328` | **H** | Prevents spoofed status firing the bell or releasing a pending paste/handoff early. |
| Atlas review-loop input-isolation taint (`agent_text_delivered`, `opened_existing_transcript`) | `state_wire.odin:66-67` | **H** | Prevents a review loop treating injected text as the user's. |
| `Loop_Finding_*` owner checks | `commands.odin:1354-1355` | **H** | |

### 2.7 Files, credentials, ledger, trust, sandbox
| Guardrail | Where | Class | Adverse outcome |
|---|---|---|---|
| `SAVE_REFUSED_CREDENTIAL`, `credential path refused` (×6), agy profile paths refused, restore to credential refused | `editor_file.odin:201`; ledger | **H** | Corrupting or exfiltrating sign-in tokens. The doc service inherits this. Such files are never journaled (§6.6). |
| `SAVE_REFUSED_CODEX` (Codex hooks read-only) | `editor_file.odin:202` | keep as adapter limitation | A truthful harness limitation, not a permission. |
| Ledger "finish interrupted Undo before changing this entry", `groups_invalid` recovery error, conflicting destination | `ledger.odin:1025-1056` | **H** | Undo overwriting a newer user change or half-restored groups. |
| Symlink refusals in skills/backups/adoption | skills | **H** | Writes escaping managed roots. |
| `trust.peer_dr_check` over `WINDOW_IDS`/`CORE_IDS`, token files | `src/trust/trust.odin`, `window_sock.odin:10,54` | **H** | Another local process driving the core or holder. |
| Lua sandbox limits (mem, instructions, deadline, safe libs, no bytecode) | `sandbox.odin:1-50` | **H** | A hang or escape from the Lua VM. |
| Instance guard vs running pi-desk / same data dir | `instance.odin:65-101` | **H** | Two cores corrupting one data dir. |
| CEF popups held/blocked | `browser_polish.odin` | keep (browser policy) | |

**Evidence requirement (W08A):** for every **H** row there is a test that shows the refusal, and for every
**S/U** row a test that a granted agent completes a 20-save customization with **zero** new prompts and **one**
ledger group (Release-Plan §04).

**D16 grant record (contract W01 fixes; W08A implements, `src/core/delegation.odin`):**
```odin
Grant :: struct {
	id: u64, user: string, agent: Agent_Ref /* stable harness profile id, never a pid */, machine: string,
	actions: bit_set[Grant_Action] /* Ui_Layout, Theme, Keybinding, Mod_Source, Mod_Reload, Skill, Subagent, Prompt, Instruction, Tool_Setting */,
	targets: [dynamic]Grant_Target /* {kind, id} e.g. {.Mod,"compact-sidebar"}, {.Project, 42} */,
	duration: enum {Once, Session, Until_Revoked}, created_from: Grant_Source /* UI action | harness user request */,
	created_ts, last_used_ts: i64, state: enum {Active, Paused, Revoked, Suspended_Breaker},
}
delegation_check :: proc(caller: Caller, action: Grant_Action, target: Grant_Target) -> (Grant_Decision /* Allow(id) | Propose | Ask_Material(why) | Deny(why) */)
```
`caller_may` (`commands.odin:1336`) keeps the static gates (H rows). `delegation_check` runs
after it for S rows and is re-checked at commit time against the file revision.

---

## 3. Shared Lua UI Contract

### 3.1 Package layout and identity
```
ui/                               (bundled, signed; Contents/Resources/ui, Linux share/deckhand/ui)
  api.lua                         -- generated: API_REVISION, node kinds, token names (from src/uiir)
  deckhand/                       -- provider "deckhand"
    root.lua                      -- deckhand.root: the shell layout (slots)
    components/<name>.lua         -- id deckhand.<name> (filename = default identity)
    themes/study06.lua graphite.lua warm.lua ghostty.lua
<data_dir>/ui/overrides/<provider>.<name>.lua   -- user-owned overrides (first edit copies here)
<data_dir>/ui/components/<name>.lua             -- user one-file components (provider "user")
<data_dir>/mods/<id>/ui/*.lua                   -- mod components (provider = mod id, isolated host)
```
- **Component id** `<provider>.<name>`. **Slot id** dotted (`workspace.navigator`,
  `workspace.inspector`, `tabs.bar`, `pane.header`, `status.bar`, `settings.section.<id>`).
  Both are independent of labels and file paths.
- **Node key namespace:** `Node_Id = fnv1a64(provider ‖ 0 ‖ parent_id ‖ 0 ‖ key)`. Keys are
  logical object ids (`"session:"..id`), never row positions.
- **Module shape:** a file returns `ui.component{...}`. `ui`, `deck` are injected globals (no
  `require` across providers; `ui.use("deckhand.button")` resolves components by id).

### 3.2 API families (API_REVISION 1; no pre-1.0 compatibility promise)

**`ui` constructors** return plain tables `{t=<kind>, key=…, …props, [1..n]=children}`:
```lua
ui.component{ id?, slot?, api=1, select=fn(view)->props, render=fn(props, st, ctx)->node,
              state={schema=1, defaults={}, persist={"field"}, migrate=fn(old, from)->new},
              intents={ name=fn(st, args) end }, compact=fn(props, st, ctx)->node? }
ui.row{} ui.column{} ui.stack{} ui.grid{cols=} ui.split{dir=, ratio_key=} ui.scroll{axis=}
ui.virtual_list{items=, key=fn(item), height=, render=fn(item)} ui.spacer{} ui.separator{}
ui.text{"…", tone=, weight=, wrap=, lines=} ui.icon{name=} ui.badge{} ui.markdown{src=} ui.diff{view=}
ui.button{label=, icon=, on_press=Action} ui.toggle{on=, on_change=Action} ui.field{value_key=, placeholder=, on_submit=Action}
ui.menu{items=} ui.menu_item{} ui.tree{} ui.tree_item{} ui.tabs{} ui.tab{} ui.table{cols=, rows=}
ui.dialog{title=, modal=true} ui.tooltip{text=} ui.focus_group{nav="vertical"|"grid"} ui.slot(id, {fallback=})
ui.native{kind="approval"|"origin_label"|"attention"|"recovery", ref=}   -- protected, Odin-owned
ui.tokens  -- read-only resolved theme tokens (names only; values resolved in host)
```
Common props: `key, grow, w, h, min_w, max_w, min_h, max_h, pad, gap, align, justify, bg, fg,
border, radius` (token names, e.g. `bg="rail"`), `role, label, desc, live` (semantics),
`focusable, focus_order`, `motion="hover"|"switch"|"slide"`, `hidden`.

**`ui.surface`** (Odin owns pixels, input, clipping, lifetime):
```lua
ui.surface{ key=, kind="terminal"|"editor"|"browser"|"image"|"diff"|"app"|"markdown", view="tab:123"|"doc:77", grow=1, min_w=, min_h= }
```
Rules: one **interactive** attachment per view per client (a second one renders as a
read-only mirror placeholder). A view missing from the committed tree is **hidden, not
closed, not resized** (§5.4). Lua never receives terminal text or document content.

**`deck.view`** (immutable, revisioned, scoped; computed by `src/core/ui_view.odin`):
```lua
local v = deck.view       -- passed to select(); fields are selector results
v.workspaces v.sessions v.agents v.tabs(session) v.panes(session) v.files(session) v.docs
v.jobs v.atlas v.settings v.status v.usage v.tools v.mods v.notifications v.attention v.client
-- v.client = {profile="desktop"|"compact", platform="macos"|"web", caps={...}}  (not device focus)
```
Each selector carries a revision. `select()` is re-run only when a selector it touched changes
(dependency tracking by access). Projections never include confirmation tokens, secrets,
harness flags, raw buffers or terminal output.

**`deck.actions`** (typed, discoverable; never callable during `render`):
```lua
deck.act(id, args) -> Action                -- data {action=id, args=…}, placed in on_press etc.
deck.actions.list(filter?) -> {Action_Spec}  -- id, title, kind, args schema, applicable, keys
deck.actions.applicable(id, args) -> bool
ui.intent(name, args) -> Action              -- local UI intent → component.intents[name](st,args)
```
`Action_Spec{id, kind: .Core|.Native|.Intent|.Mod, command_type?, args, title, icon, keys,
applicable_selector}`. The client dispatches on user activation: `.Core` goes to `client_send` /
web `link.send` with `Caller{kind=.UI}` plus provenance `{provider, component, node}`; `.Mod` goes to
`mod.action` with the mod's caller identity kept through callbacks. Results return as intent
`on_result` queued **after** dispatch.

**`deck.ui`** (composition, inspect, restore):
```lua
deck.ui.api                                   -- 1
deck.ui.extend(slot, component_id, {order=})  -- ordered extensions
deck.ui.replace(component_id, by_id, {wrap=true})  -- by may call ctx.original(props)
deck.ui.layout(name, fn)                      -- user-selected root layout
deck.ui.theme(id, tokens) deck.ui.command(id, spec) deck.ui.keybinding(chord, action_id)
deck.ui.inspect(node_key | component_id) -> {id, component, provider, source={file,line}, bounds, focus, overflow, generation, diag}
deck.ui.restore(component_id)                 -- drop override / replacement
```
Conflicting replacements are surfaced to the user to choose. Load order never decides.

**`ui.state`** (namespaced `provider/component/instance_key`, serializable):
`st` passed to render/intents; `persist` lists fields saved to `<data_dir>/ui-state.json`
(core-owned, debounced). Transient hover/drop never persisted. A failed `migrate` or schema
mismatch resets **that** instance and records a diagnostic.

### 3.3 Shared Odin UI IR (`src/uiir/ir.odin`, pure)
```odin
package uiir
API_REVISION :: 1
IR_WIRE :: 1
MAX_NODES :: 20_000; MAX_NODES_PER_COMPONENT :: 4_000; MAX_DEPTH :: 64
MAX_TEXT :: 16 * 1024; MAX_STRINGS :: 4 * 1024 * 1024; MAX_ACTIONS :: 8_192

Node_Id :: distinct u64
Node_Kind :: enum u8 {
	None, Row, Column, Stack, Grid, Split, Scroll, Virtual_List, Spacer, Separator,
	Text, Icon, Badge, Markdown, Diff, Button, Toggle, Field, Menu, Menu_Item,
	Tree, Tree_Item, Tabs, Tab, Table, Dialog, Tooltip, Focus_Group, Slot, Surface, Native,
}
Surface_Kind :: enum u8 {None, Terminal, Editor, Browser, Image, Diff, App, Markdown}
Native_Kind  :: enum u8 {None, Approval, Origin_Label, Attention, Recovery}
Token :: distinct u16                // index into Theme token table; 0 = unset
Size  :: struct {kind: enum u8 {Fit, Grow, Fixed, Percent}, v: f32, min, max: f32}
Layout :: struct {w, h: Size, pad: [4]u16, gap: u16, dir: enum u8 {Row, Column}, align, justify: u8, split_ratio_key: u32}
Style  :: struct {bg, fg, border, radius: Token, weight: u8, tone: u8, motion: u8}
Semantics :: struct {role: u8, label, desc: Str, live: u8}
Focus  :: struct {focusable: bool, order: i16, group_nav: u8}
Str    :: struct {off, len: u32}     // into Tree.strings (owned, generation-scoped)
Action_Ref :: distinct u32           // index into Tree.actions; 0 = none
Event_Kind :: enum u8 {Press, Change, Submit, Select, Toggle, Drop, Context}
Source_Loc :: struct {file: Str, line: u32}

Node :: struct {
	id: Node_Id, key: Str, kind: Node_Kind,
	parent, first_child, next_sibling: u32,  // indices; 0 = none (index 0 is a sentinel)
	provider: u16, component: u16,
	layout: Layout, style: Style, sem: Semantics, focus: Focus,
	text: Str, icon: Str,
	events: [Event_Kind]Action_Ref,
	surface: struct {kind: Surface_Kind, view: u64 /* tab id or doc id */, view_kind: u8},
	native: Native_Kind,
	flags: bit_set[enum u8 {Hidden, Virtual, Clip, Wrap, Selected, Disabled, Modal}; u16],
	src: Source_Loc,
}
Action :: struct {id: Str, args_json: Str, kind: u8}
Provider :: struct {id: Str, trust: enum u8 {Bundled, User, Mod}, generation: u64, hash: [32]u8}
Diagnostic :: struct {provider: u16, component: Str, src: Source_Loc, level: u8, text: Str}

Tree :: struct {
	generation: u64, base_generation: u64, view_rev: u64 /* State.version composed against */,
	api: u16, profile: u8, root: u32,
	nodes: [dynamic]Node, strings: [dynamic]u8, actions: [dynamic]Action,
	providers: [dynamic]Provider, diags: [dynamic]Diagnostic, theme_hash: u64,
}
uiir_check :: proc(t: ^Tree) -> string   // no cycles, unique Node_Id, parent/child consistency,
                                         // depth/limits, Str in bounds, valid tokens/kinds,
                                         // surfaces unique-interactive per view, Native only from Bundled
tree_diff  :: proc(old, new: ^Tree, out: ^[dynamic]Patch_Op)   // keyed by Node_Id
tree_apply :: proc(t: ^Tree, ops: []Patch_Op) -> (ok: bool, err: string)
encode_full, encode_patch :: proc(...) -> string; decode_* via jsonguard
```
Write-site assertions in the builder (O(1) per node) plus `uiir_check()` at commit in tests and simulations
(AGENTS.md rule 1). Round-trip property: `decode(encode(t)) == t` and
`apply(old, diff(old,new)) == new`, swept over generated trees (rule 2).

### 3.4 Incremental wire (additive to corewire / state_wire)
Carried as JSON on **channel 0, kind `Data`** (`corewire/wire.odin:28-35`). No new frame kind,
no change to `state.full/state.delta`. Gated by `CORE_FEATURES += "ui_tree_v1", "doc_service_v1"`
(`src/core/socket.odin:1861`) and hello `ui:{api:1, ir:1, profiles:["desktop","compact"]}`.

Client → core:
```json
{"v":1,"type":"ui.subscribe","root":"deckhand.root","profile":"desktop","have":0,"viewport":{"w":1280,"h":800,"scale":2}}
{"v":1,"type":"ui.event","gen":812,"node":"0x9f…","event":"press","args":{}}        // intents only; core actions go as normal commands
{"v":1,"type":"ui.ack","gen":812}                                                     // retire ≤ gen, credit
{"v":1,"type":"ui.unsubscribe"}
```
Core → client:
```json
{"v":1,"type":"ui.full","gen":812,"view_rev":4471,"api":1,"theme":{"hash":"…","tokens":{…}},"root":"0x…","nodes":[…],"actions":[…],"providers":[…],"part":1,"parts":1}
{"v":1,"type":"ui.patch","base":812,"gen":813,"view_rev":4472,"ops":[
   ["put","0x9f…",{"k":"button","key":"…","p":"0x…","l":{…},"s":{…},"t":"Rename","e":{"press":17}}],
   ["kids","0x7a…",["0x9f…","0x31…"]],
   ["text","0x31…","3 waiting"],
   ["del","0x55…"],
   ["act",17,{"id":"session.rename","args":{"session":12}}],
   ["theme",{"hash":"…","tokens":{…}}],
   ["diag",{"provider":"user","component":"user.sidebar","file":"sidebar.lua","line":14,"text":"…"}]]}
{"v":1,"type":"ui.reset","why":"api_mismatch|too_large|host_restart"}   // client re-subscribes
```
Rules: a patch whose `base` ≠ client `gen` is dropped and the client sends `ui.subscribe{have:gen}`
(the core answers `ui.full`). Patches ≤ 256 KiB; `ui.full` chunked by `part/parts` under
`MAX_PAYLOAD`. At most 2 unacked generations in flight per link (credit). Coalesce to ≤ 1 patch per
16 ms. `del` removes the subtree, and a node's children are listed only via `kids`. `view_rev` lets a
client hold a patch until its replica reaches that State version (coherent tree vs replica).

`web/src/uitree/store.ts` mirrors `tree_apply`. A shared golden-vector set
(`tests/ui-wire/v1/*.json`, like `tests/framed-wire/v1/`) is replayed by an Odin test and a JS
test (`scripts/test-js.sh`) so both decoders agree byte for byte.

---

## 4. Dual-Host Execution Architecture

```text
            Deckhand.app (window process, package main)                 Deckhand Core (core process / in-process)
┌──────────────────────────────────────────────────────────┐    ┌────────────────────────────────────────────────┐
│ src/uilua  + lua_sandbox.UI_VM  (trusted: bundled pkg)    │    │ src/core: State, commands, ui_view.odin,       │
│   select(deck.view from replica via core.ui_view_json) ─┐ │    │   doc_service.odin, ui_supervisor.odin         │
│   render → uiir.Tree_Builder → uiir.Tree (owned)        │ │    │   (imports ../uiir only: pure)                 │
│ ui_tree.odin: Tree → Clay → surface_registry → Sokol    │ │    │        │ spawn/keepalive/config fd             │
│ client-local: caret, IME, scroll, drag, focus, hover    │ │    │        ▼                                       │
└──────────────────────────────────────────────────────────┘ │    │ deckhand-ui-host (macOS Core.app + Linux)      │
        ▲ async ui.render.res fragments                     │    │   src/uilua + UI_VM (same bundled pkg bytes)   │
        │                                                   │    │   view.delta in → uiir patches out per client │
┌───────┴──────────────────────┐                            │    └──────────┬─────────────────────────────────────┘
│ deckhand-mod-host (isolated) │◄─── user/mod components ───┴──────────────►│ ui.full / ui.patch (channel 0)
│ UI_VM per provider, untrusted│                                            ▼
└──────────────────────────────┘                                web/src/uitree (Preact renderer), xterm.js, web editor
```

### 4.1 Hosts
| Host | Where | Trust | Inputs | Output | Runs when |
|---|---|---|---|---|---|
| **Window-local trusted VM** | window process (`src/uilua`, `src/lua_sandbox/ui_vm.odin`) | bundled package only (signed bundle) | `deck.view` from the window's replica via `core.ui_view_json` (package `core` is already imported by main) | `uiir.Tree` in-process (no JSON) | whenever the native window is up (in-process **and** split-core modes) |
| **Core-hosted headless UI host** | `deckhand-ui-host` child of core (macOS: `Deckhand Core.app/Contents/MacOS/`; Linux: tarball beside `deckhand-mod-host`) | bundled package only | `view.full/view.delta` JSON from `ui_supervisor.odin` (same `ui_view_json`) | `ui.full/ui.patch` per subscribed client and profile, relayed by core to the web link | only while ≥ 1 web link is subscribed. Stops after 60 s without a subscriber (no idle work). |
| **Mod hosts** | existing `deckhand-mod-host` (isolated per elevated mod; shared display host) | user/mod code | `ui.render.req{slot, component, props_json, props_rev, profile}` | `ui.render.res{fragment (uiir JSON), rev}` | async. Last good fragment is used until a newer one arrives. Never awaited in a frame. |

User overrides and one-file components (`<data_dir>/ui/...`) run in the **shared display mod
host** (provider trust `.User`), not in the trusted VMs (Release-Plan §05.1: "a release build only
trusts its bundled package; user code goes through the mod boundary"). The composing host
places their fragments into slots or replacement points. A dev build may opt into loading
overrides in the trusted VM (`DECKHAND_UI_DEV_ROOT`, dev builds only) for fast iteration.

### 4.2 Same package, same IR, zero boundary violations
- **Package bytes:** core's `ui_supervisor` reads the bundled `ui/` tree (O_NOFOLLOW, size-capped,
  like `mod_host` reads, `mod_host.odin:960-1016`) into a **package snapshot** `{files, sha256}`
  and sends it to the ui host over the config fd. The window loads its own bundle's `ui/` directly at
  start (pre-core recovery works) and compares hashes with core's hello `ui.package_hash`. A mismatch
  is shown in diagnostics (version skew `Core_Older`, `corewire/skew.odin:54-60`). Each host
  composes its own clients, so skew never mixes trees.
- **Projection code:** one set of procs, `core.ui_view_json`, feeds both hosts, so both see equal
  JSON for equal State (F12 precedent).
- **Imports:** `src/uiir` (pure; core-allowed). `src/uilua` and `src/lua_sandbox` are imported only
  by package main, `tools/deckhand-ui-host`, `tools/deckhand-mod-host`, `tools/deckhand-cli`.
  `src/core/ui_supervisor.odin` spawns the binary and speaks JSON lines. It never links Lua.
  `scripts/check-core-boundary.sh` gets `check_dir src/uiir "../jsonguard"` and adds `../uiir` to the
  `src/core` allowlist. No other boundary change.
- **Parity test (blocking, W02):** `tests/ui-parity`: fixed State fixtures (Small/Busy/Fleet per
  D15) → run window VM (in a headless test build) and `deckhand-ui-host` → `encode_full` byte-equal
  per profile. Then replay 200 random State deltas and assert equal patch sequences (metamorphic:
  `apply(full_0, patches) == full_n` on both).

### 4.3 Scheduling and budgets
- Invalidation: selector revision change → dirty components (dependency sets recorded during
  `select`) → evaluate at most `UI_BUDGET_WINDOW = 4 ms` per frame (the rest is deferred to the
  next frame, oldest first) / `UI_BUDGET_HEADLESS = 20 ms` per batch. Instruction cap per component
  render 2 M. VM memory 32 MiB (trusted), 16 MiB (mod).
- A terminal printing output changes no `deck.view` selector (terminal bytes are not in State),
  so the sidebar is not re-evaluated (Release-Plan §03 frame contract).
- Never hold a Lua string or callback across generations: the builder copies into
  `Tree.strings`. Trees are refcounted by (render, input, web-unacked) and freed at retire.
- Headless Linux: `deckhand-core-serve` on Linux supervises `deckhand-ui-host` the same way. The
  scene `tests/scenes/linux-headless-ui` runs core + ui host + a web client fixture with no window.

### 4.4 Version negotiation
`hello.features ∋ ui_tree_v1` plus `ui.api == API_REVISION` plus `ir == IR_WIRE`. Unknown api: core
sends `ui.reset{why:"api_mismatch"}` and the web shows the minimal recovery page (served by core
assets, no Lua). The window's local VM is unaffected by core skew.

---

## 5. Surface & Layer Registry (`src/surface_registry.odin`, package main)

### 5.1 Types
```odin
Layer :: enum u8 {
	Chrome = 0, Surfaces = 1, Chrome_Over = 2 /* tab drop/ghost, files drag */, Popover = 8,
	Modal = 20, Modal_Prompt = 24, Modal_Popover = 30, Toast = 40, Tooltip = 50, Recovery = 60,
}   // values = today's Z_* (ui_overlay.odin:11-16) so Clay zIndex stays numerically equal

Surface_Entry :: struct {
	view: u64, kind: uiir.Surface_Kind, pane: u64, node: uiir.Node_Id,
	rect, clip: [4]f32, layer: Layer,
	interactive: bool,           // the one attachment that takes input for this view
	visible: bool, last_rect: [4]f32, gen: u64,
}
Layer_Entry :: struct {
	layer: Layer, owner: uiir.Node_Id, rect: [4]f32,
	modal: bool, scrim: bool, blocks_below: bool,
	cmd_from, cmd_to: i32,       // Clay render-command range painted for this layer entry
	alpha: f32,                  // peek fade etc.
}
Hit_Region :: struct {
	rect, clip: [4]f32, layer: Layer, order: u32,   // order = paint order within layer
	node: uiir.Node_Id, event: uiir.Action_Ref, legacy: Hit,   // legacy only during migration
	pane: u64, tip: string, cursor: u8,
}
Surface_Registry :: struct {
	frame: u64,
	surfaces: [dynamic]Surface_Entry, by_view: map[u64]int,
	layers: [dynamic]Layer_Entry, hits: [dynamic]Hit_Region,
	focus_order: [dynamic]uiir.Node_Id,
	centre: [4]f32,
}
```

### 5.2 API
```odin
surface_registry_begin   :: proc(frame: u64)
surface_place            :: proc(view: u64, kind, node, pane, layer, interactive: bool)      // during tree walk
layer_open / layer_close :: proc(layer: Layer, owner: Node_Id, modal, scrim: bool)            // bracket Clay floating elements
hit_add                  :: proc(region: Hit_Region)
surface_registry_commit  :: proc(cmds: clay.ClayArray(clay.RenderCommand))   // resolve rects/clips from Clay by Node_Id-derived ElementId,
                                                                            // partition cmds into per-layer ranges, apply 5.4 rules
surface_rect             :: proc(view: u64) -> (rect: [4]f32, visible: bool)
surface_hit              :: proc(x, y: f32) -> ^Hit_Region   // topmost layer first; stops at first blocks_below layer
focus_next / focus_restore :: proc(...)                      // by stable Node_Id, then nearest focusable ancestor
paint_layers             :: proc(cmds, draw_surfaces: proc(layer: Layer))   // replaces main.odin:638-661 split
surface_registry_check   :: proc() -> string
```
Clay element ids for tree nodes come from `clay.IDI("n", u32(node_id))` plus a hash (no
names). Native-only chrome (traffic-light gap, recovery window) registers with fixed
`Node_Id`s from `uiir.native_id(.Recovery)`.

### 5.3 Paint contract (replaces F3)
`ui_draw` runs per layer range in enum order. Native surfaces (`panes_draw`, `peek_draw`,
`harness_term_draw`, browser/app textures) are drawn by the `draw_surfaces(layer)` callback
**after** Chrome/before Chrome_Over for `.Surfaces`, and inside their owning layer for surfaces
placed in a Modal (peek, setup sheet terminal). `term_search_overlay_start` becomes a Popover
layer entry.

### 5.4 Invariants (`surface_registry_check`, run every frame in test builds)
1. ≤ 1 `interactive` entry per `view`. A duplicate is downgraded to non-interactive with a diagnostic.
2. A view with an open tab that is **not placed** this frame keeps `last_rect`, `visible=false`.
   `panes_fit_terms` never fits a terminal to a rect smaller than `PANE_MIN_W × PANE_MIN_H`
   (`theme_core.odin:30-32`) from a missing placement, so a missing frame never resizes or closes.
3. Layer ranges are disjoint, cover `[0, cmds.length)`, and are ordered by `Layer`.
4. `surface_hit` never returns a region below a `blocks_below` layer (equivalent to today's
   `ui_hit` early returns, `ui.odin:2171-2186`).
5. Every `Hit_Region.clip` ⊆ its layer rect. Every focusable node in `focus_order` is visible.
Pair `always` with `sometimes` counters: hits on each layer, missing-placement keeps, duplicate
downgrades (AGENTS.md rule 5).

### 5.5 Focus and keys
Focus owner = `Node_Id` (chrome) or `view` (surface). Key routing: focused surface gets keys
(terminal, editor, browser). Otherwise focus group navigation, then actions keybindings. Esc
closes the topmost `modal` layer (replaces the `overlay_modal_event` hand order,
`ui_overlay.odin:39-63`). Restore after reload: same `Node_Id`, else nearest focusable ancestor,
else the focused pane's surface (Release-Plan §05.3). IME composition and active drag defer a
tree swap (the frame boundary waits) unless ownership transfers.

### 5.6 Migration with equivalence proof
1. **W01 shadow:** populate the registry from today's names (`"panes"`, `pid(p,"pane_body")`,
   `FRAME_OVERLAY_NAMES`, `ui_hits`). A test-build assertion compares registry results with the
   legacy ones each frame: `p.rect/p.frame/app.centre` equal (`ui.odin:2353-2369`), layer start
   == `frame_overlay_start` (`main.odin:524-529`), `surface_hit` == `ui_hit` for a pointer grid
   sweep (every 8 px) across the existing scenes (split panes, peek, palette over modal, job sheet +
   picker, mod prompt).
2. **W02–W04:** consumers switch (`panes_fit_terms`, frame paint, `ui_hit`, tooltips).
3. **W14:** delete names, `FRAME_OVERLAY_NAMES`, `ui_overlay_start`, `frame_overlay_start`, the
   `Hit` chain in `ui_hit`, and `pid()` lookups for geometry.

---

## 6. Core-Owned Document Service (`src/core/doc_service.odin`)

Files: `src/core/doc_service.odin` (model, commands), `src/core/doc_buffer.odin` (piece
table moved from `src/editor_buffer.odin`, unchanged API), `src/core/doc_journal.odin`
(recovery), `src/core/doc_service_test.odin`. No window imports.

### 6.1 Schema
```odin
Doc_Id :: distinct u64                         // from State.next_id
Doc_Key :: struct {                             // identity: at most one Doc per key
	machine: u64, checkout: u64 /* W07 workspace/checkout id; 0 until W07 */,
	path: string /* canonical realpath */, dev, ino: u64,
}
Doc_Op :: struct {at: int, del: int, ins: string}     // byte offsets on UTF-8 boundaries
Doc_Batch :: struct {rev: u64, origin: Doc_Client, group: u64, ops: []Doc_Op, ts: i64}
Doc_Client :: struct {link_serial: u64 /* window_link serial */, kind: enum u8 {Native, Web, Agent, Core}, caller: Caller}
Disk_Base :: struct {hash: [32]u8 /* sha256 */, size: i64, mtime_ns: i64, dev, ino: u64, missing: bool}
Doc_Conflict :: struct {disk: Disk_Base, detected_ts: i64, disk_text_held: bool}
Doc_Attach :: struct {client: Doc_Client, tab_id: u64, view: Editor_View, interactive: bool}
Doc :: struct {
	id: Doc_Id, key: Doc_Key,
	buf: Text_Buffer, rev: u64, saved_rev: u64, base: Disk_Base,
	eol: string, indent_tabs: bool, indent_w: int, readonly: bool, readonly_why: string,
	history: [dynamic]Doc_Batch /* bounded: DOC_HISTORY_MAX 4096 batches for rebase */,
	undo, redo: [dynamic]Doc_Undo_Group, saved_group: u64,
	attachments: [dynamic]Doc_Attach,
	conflict: Maybe(Doc_Conflict),
	recovery: enum u8 {Eligible, Excluded_Sensitive, Excluded_Size, Excluded_Readonly, Off_Storage},
	journal_rev: u64,
}
Doc_Row :: struct {id: Doc_Id, path: string, rev, saved_rev: u64, dirty: bool, conflict: bool, readonly: bool, tabs: []u64, recovery: u8}
```
`State.docs: [dynamic]Doc_Row` (grow-only new field, carried in a new state section `docs`).
Content is **never** in State or `get_state`. It goes only to attached clients via `doc.*`
messages (§6.3), like terminal streams.

`doc_service_check()` (O(n), run after every command in tests, AGENTS.md rule 1):
unique `Doc_Key`; every `Editor_Tab` of a file view maps to exactly one live `Doc` via an attachment;
`saved_rev ≤ rev`; `dirty == (rev != saved_rev || content_hash != base.hash)` consistency;
`history` revs contiguous; ≤ 1 interactive attachment per (client, doc).

### 6.2 Commands (additive to `COMMAND_SPECS`; existing commands become adapters)
| Command | Args | Result | Who |
|---|---|---|---|
| `doc_open` | `path` \| `tab_id`, `attach?` | `{doc_id, rev}` + `doc.snap` to caller | Own_Session |
| `doc_edit` | `doc_id, base_rev, ops[], group?` | `{rev}` or `{rebased:true, rev}` | Own_Session (agents through D16 for UI-source files) |
| `doc_save` | `doc_id, rev, overwrite_disk?: hex` | `{saved_rev, disk}` / `conflict` error | Own_Session (confirm class `fs_write` rules apply to control callers, as `Create_File`) |
| `doc_reload` | `doc_id, confirm?` | `{rev}` | Own_Session (confirm `tab_close` when dirty, as `Reload_File`) |
| `doc_keep` | `doc_id` | ok | Own_Session ("Keep mine": clears conflict, `base` := disk) |
| `doc_compare` | `doc_id, against: disk\|head\|recovery` | `{text}` (bounded) | Own_Session |
| `doc_undo` / `doc_redo` | `doc_id` | `{rev}` | Own_Session |
| `doc_close` | `doc_id, tab_id, discard?` | ok | Own_Session |
| `doc_recover` | `journal_id, action: restore\|discard\|compare` | `{doc_id?}` | User |
Adapters: `Save_File` → `doc_save`; `Reload_File` → `doc_reload`; `Keep_Buffer` → `doc_keep`;
`Editor_State` → reads `Doc` (cursor from the interactive attachment's last report);
`Open_File` → `doc_open` + tab; `Diff_File` → `doc_compare` view.
Window ops kept (grow-only): `View_Open/View_Goto/View_Drop/View_Moved/Files_Deleted` now carry `doc_id`.

### 6.3 Revisions and patch sync (server-ordered rebase)
- Core is the single sequencer: each accepted batch gets `rev = rev+1`.
- Client keeps `confirmed_rev`, a `pending` batch (sent, unacked) and a `buffer` batch (typed since).
  It applies local ops optimistically (typing stays local, no frame waits on core).
- `doc_edit{base_rev}`: if `base_rev == rev` apply. Else transform `ops` over
  `history[base_rev+1 ..= rev]` (insert/insert tie-break by `origin.link_serial`, delete ranges
  clipped) and apply. If `base_rev < rev - DOC_HISTORY_MAX`, refuse `stale_base` and the client
  re-snaps (`doc.snap`) and re-applies its pending ops as one new batch.
- Core → attached clients (channel 0): `{"type":"doc.snap","doc":77,"rev":40,"text":"…","eol":"\n"}`
  (chunked ≤ 1 MiB parts) and `{"type":"doc.patch","doc":77,"rev":41,"origin":3,"ops":[[at,del,"ins"]…]}`.
  The originator gets `doc.ack{doc, rev}` instead of its own patch.
- Validation (refuse the batch, never partial): ops sorted and non-overlapping, offsets on
  UTF-8 boundaries, never split `\r\n`, ≤ 1,000 ops and ≤ 1 MiB per batch, doc not readonly.
- IME marked text is never sent, only commits. Cursor/selection/scroll stay client-local. Each
  attachment may report `cursor` for `Editor_State` answers (debounced).
- Undo/redo: doc-level stacks of groups (merge window = `EDITOR_UNDO_BURST`, `theme.odin`),
  tagged by origin. `doc_undo` inverts the latest group and transforms it over later batches. A group
  whose range was since edited by another origin is undone by transform, never by overwrite.
- Latency budget: in-process window round trip < 1 ms. Split core measured over `core.sock`
  (target p95 ≤ 5 ms, Release-Plan §09). Web uses optimistic apply.

### 6.4 Attachments and the Settings inline editor
Opening the same `Doc_Key` from the IDE, Settings inline editor, an alias/symlink path (same
`dev, ino`) or a second pane creates a new **attachment**, not a buffer (Release-Plan §07). The
Settings editor (`ui_settings_md.odin` long text today) becomes a `ui.surface{kind="editor",
view="doc:<id>"}`. Native ↔ web handoff: the doc lives in core, so the new link attaches and gets
`doc.snap` at the current rev. Unsent client `buffer` ops are flushed on detach (window close
sends pending first; a crash loses at most the unsent ≤ 16 ms typing burst).

### 6.5 External edits and conflicts
- Detection: core stats attached docs every `EDITOR_POLL` (2 s, `editor_file_core.odin:8`) and
  on `Fs_Changed`/watch events. Own saves are recognized by hash (as `editor_file.odin:186-256`).
- Disk hash ≠ `base.hash`:
  - not dirty → auto-reload as a core-origin batch (rev+1; cursors transform), no prompt;
  - dirty → `conflict` set. UI shows **Compare / Reload / Keep mine / Save as**. `doc_save` refuses with
    `conflict` unless `overwrite_disk == current disk hash` (an explicit "Overwrite" from Compare).
- File deleted/moved: `missing=true`. Save recreates only with explicit `overwrite_disk:"missing"`.
  `View_Moved` re-keys on a Deckhand rename.
- Refused write (permissions, credential path, readonly): content stays dirty and is kept
  (journaled if eligible). It is never dropped.

### 6.6 Crash-recovery journal (`src/core/doc_journal.odin`)
- Location: `<data_dir>/recovery/` (0700), file per doc `<sha256(Doc_Key.path‖dev‖ino)[:16]>.djr`
  (0600, `O_NOFOLLOW|O_CLOEXEC`). Separate from `workspace.json`.
- Format: header line `{"v":1,"path":…,"dev":…,"ino":…,"base_sha256":…,"base_size":…,"created":…}`
  then records `{"rev":…,"ops":[…],"crc":…}`. Compaction to a `{"snap":…,"rev":…}` record when > 512
  records or > 1 MiB. A torn last record (bad crc) is ignored.
- Write policy: append after 500 ms idle since last batch, fsync at most every 2 s; flush+fsync
  on `core_handover`, SIGTERM save, window detach. No raw terminal input is ever journaled.
- **Eligibility:** text, ≤ 8 MiB per doc, ≤ 64 MiB total (LRU eviction of the oldest *saved* first).
  **Excluded:** credential set (`ledger_path_is_secret` / cred inodes, `CREDENTIALS_NOT_OPENED`), agy
  profile paths, `.env*`, `*.pem`, `*.key`, `id_*`, `*.keychain*`, readonly docs, and files under
  `<data_dir>` holding tokens. Exclusion is shown on the doc row (`recovery`).
- Deletion: on `doc_save` reaching `journal_rev`, `doc_close{discard}`, `doc_recover{discard}`.
  Retention 14 days for orphaned journals. Storage full or write error sets `recovery = Off_Storage`,
  one toast, editing continues.
- Startup: scan journals → `State.docs_recoverable` (grow-only). If disk hash == `base_sha256`, offer
  **Restore**. If different, offer **Compare** (journal text vs disk) and never write the original
  (Release-Preflight §2). Recovery never publishes an unfinished mod: a recovered `ui/` override opens dirty
  and is not loaded until saved.
- Handover/upgrade: the successor core restores docs from journals (flushed at handover)
  before accepting the window. Dirty docs reappear attached to their tabs at the same rev.

### 6.7 Migration and tests
W07: move `Text_Buffer` into core; window `Editor` keeps view state only (`cursor, anchor,
extra_cursors, unit, dragging, goal_col`, syntax tree, git gutter replica) and applies `doc.patch`
to a local replica buffer (same piece table type, imported from core). Delete window
`editor_save`, `editor_watch` disk logic. Tests: exhaustive 2-client × 3-op sequences (depth 4)
against a reference string model (rule 6), the Preflight §2 crash scene, an external-edit scene, and a
handover scene. Bug-fix test that fails today: kill the window with a dirty buffer, reattach, and the
buffer should be dirty with the same text.

---

## 7. Bundle ID Flip — file-by-file checklist (L5)

Pre-condition: the docs plan this as the rename's second step (`docs/DEVELOPING.md:90-126`). The
updater already accepts both ids and v3 (`src/core/update_core.odin:22-32`,
`src/updatesig/updatesig.odin:30-49`).

**Release A (pre-stage, any release before the flip; recommended at W02 checkpoint):**
| File | Change |
|---|---|
| `src/trust/trust.odin:39-41` | `WINDOW_IDS :: []string{"dev.pi-desk.app", "dev.deckhand.app"}`; update comment. |
| `src/holder/holder.odin:39` | `HOLDER_REV :: 10` (holder embeds `trust.WINDOW_IDS`, `holder.odin:72-82`). |
| `src/core/holder_install.odin:41` | `HOLDER_REV :: 10` (must match; `scripts/check-holder-rev.sh` enforces). |
| `src/core/window_sock_test.odin:322,401` | add the new id to test peer lists. |
| `src/trust/trust_test.odin:277-314` | already covers both ids; add a case that `WINDOW_IDS` contains both. |
| `src/coremain/core_macos.m:52-71` | try `dev.deckhand.app` first, then `dev.pi-desk.app`. |
Why pre-stage: a running pre-flip core rejects a `dev.deckhand.app` window at `trust.peer_dr_check`
(`window_sock.odin:10,54`) **before** the window can send `core_handover`
(`src/client_core.odin:420-450`). With Release A installed, every running core and holder already
accepts the new id.

**Release B (the flip):**
| File | Change |
|---|---|
| `scripts/bundle-app.sh:32` | `ID=dev.deckhand.app` (CEF helpers become `dev.deckhand.app.helper*`, `:115`). Update comment `:28-31`. |
| `build.sh:639` | `sign_code -i dev.deckhand.app "$OUT"` (non-bundled build). |
| `src/core/update_core.odin:22-32` | `UPDATE_BUNDLE_ID :: "dev.deckhand.app"`; rename `_NEXT` → `UPDATE_BUNDLE_ID_PREV :: "dev.pi-desk.app"`; `update_bundle_id_ok` keeps both (rollback release). |
| `tools/update-sign/main.odin:82,102,181` + `scripts/release.sh:377-378` | app zip signed **V3** by default (`deckhand update v3`); release.sh passes/asserts v3. 0.1.6 and older cannot take it (documented). |
| `scripts/release.sh` | add assert: built `Info.plist` `CFBundleIdentifier == dev.deckhand.app`; keep the `pi-desk-cli` link check `:213-214` (alias period not over). |
| `src/core/platform.odin:93-140` | **data-dir move**: at core start (macOS only), if `…/pi-desk` is a real dir and `…/Deckhand` absent, then `rename(old,new)` then `symlink(new, old)`. `data_dir_pick`: if `old` is a symlink resolving to `new`, return `new` (today "both exist" with a live holder under old would pick old, `:121-135`). Safe with a live holder: an open unix socket survives rename, and old paths (`DECKHAND_SOCKET` in kept tabs, `tools/deckhand-cli/api.odin:76`) resolve through the link. Linux: no change (`:109-113`). |
| `src/core/platform_test` (new cases) | pick with symlink; move with a live fake holder; downgrade build reading via the link. |
| `src/trust/trust.odin` | unchanged in B (both ids stay until the alias period ends; then a later release drops `dev.pi-desk.app` plus a `HOLDER_REV` bump). |
| `tests/bundle-plist-test.sh:19-20` | expect `dev.deckhand.app` and `dev.deckhand.app.helper`. |
| `tests/scripts/update.sh:48,76,89,161-177` | window signed `-i dev.deckhand.app`; default `mkapp` id new; keep the v3 case; **add** "running pi-desk-id bundle installs deckhand-id update under its own bundle name" and "rollback: deckhand-id running, pi-desk-id update accepted". |
| `tests/scripts/update-from-release.sh:78-109` | previous release keeps `dev.pi-desk.app`; assert the installed result is `dev.deckhand.app`, sessions kept (holder re-exec'd to rev 10), data dir moved with the link. |
| `src/update_test.odin:359,522,693` | uses the constant. Add one test with `UPDATE_BUNDLE_ID_PREV`. |
| scene (new) `tests/scenes/flip-handover` | old core running (rev 9 holder) → new bundle → window attaches or hands over, holder upgraded, kept tab's `DECKHAND_SOCKET` still works. |
| `docs/DEVELOPING.md:90-126,150`, `docs/BROWSER.md:109`, `docs/PERSISTENCE.md:31`, `docs/plans/background-core.md:1004,1018,1209` | mark the flip done, new DR example. |
| `docs/GUIDE.md:4483, 4527+` | user-visible: macOS asks **once more** for notifications (keyed by bundle id) and privacy grants (camera/mic/folders: the DR identifier changes, same certificate). |
| Unchanged by design | `scripts/sign.sh` (identity only), `CORE_IDS` `dev.deckhand.core`, `src/core/instance.odin:65-101` (pi-desk detection is permanent), `src/core/lock_holder.odin:65-72`, `src/core/app_tab_core.odin:143-206`, `PI_DESK_*` env aliases (`env_names.odin`). |
Checks to run per release: `./build.sh test`, `scripts/check-holder-rev.sh origin/main`,
`scripts/check-core-boundary.sh`, `./build.sh scenes --changed`, `tests/scripts/update.sh`,
`tests/scripts/update-from-release.sh`, `tests/bundle-plist-test.sh`.

---

## 8. Open decisions for the user (need answers before W02)
- **Q1** Pre-stage the trust change in an earlier release (A) or flip in one release with a
  "stop old core by pid" fallback? A is recommended. One-release is possible but unverified: a fresh
  bundle-id window may be refused by an old core before handover.
- **Q2** Paired browser authority: may a browser create D16 grants and revoke *other* devices? The
  recommendation is revoke-others yes and grant creation yes with a fresh pairing check. Today it is
  refused via `web_may_run` (`commands.odin:1182`).
- **Q3** Single-link model (F10): L1 only needs native and web to edit the same buffer
  *across handoff*. The doc service supports N attachments. Should concurrent native + web viewing
  be enabled (a window_link change), or stay sequential for this release? Sequential is recommended
  (smaller change).
- **Q4** Study 06 **Light** palette has no source in `Study06-source.zip` (dark only). Needs
  design values (or derive from Graphite light with Study 06 accents, pending approval).
- **Q5** Release-Preflight says "Preserve bundle identity and update continuity". L5 flips it.
  Confirm that a one-time re-prompt for notifications and privacy grants is accepted.

## 9. Residual risks
- The holder upgrade ordering (core upgrades rev-9 holder before the new window SUPERVISEs) is
  inferred from `background-core.md §7.3`, not executed here.
- Budgets in §4.3/§3.4 are proposals to ratify at W06 against W00 baselines.
- `deck.view` redaction parity with `state_sections` hub/web filtering needs its own test. The
  stream carries confirmation tokens (`state_wire.odin:31-32`).
- No commands were run beyond read-only inspection (`rg`, `sed`, `unzip` of the handoff zip into
  `/tmp/w01-study06`). No builds or tests were executed.

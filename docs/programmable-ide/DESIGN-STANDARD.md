# Deckhand design standard · Wave 4

A desk should answer three questions at a glance: **Where am I? What needs me? What will this action change?** Keep the three panes, real terminal and editor, project modes, Settings overlay and explicit device handoff. Desktop web follows native; compact changes the arrangement, not the facts or permissions. [Platform exceptions](PLATFORM-EXCEPTIONS.md) and [the polish plan](POLISH-PLAN.md) take precedence over any demo, including its copy, simulated data and retired Atlas actions.

## Reference and scale

Desktop Study 06 at normal density is the visual anchor. Read `style.css` through `finish.css` in `build.cjs` order, not the first `:root`. These are **measurements**, not extra per-screen tokens:

- Midnight canvas/rail/pop/line `#111419 / #181c22 / #1c212a / #2b303a`; ink/muted `#e6ebf3 / #a0acbd`; highlight/mint/amber/violet `#98c3ff / #7bdcc0 / #efbf7c / #c1b0ff`; selection `#24364f`, hover `#ffffff0c`. Mode fill `#93bfff13`, inset `#93bfff1c`; tab fill `#869dc011`, 2 px underline. Selected sessions use a 2 px leading edge.
- System sans 13/1.4, small 11.5/1.45, h2 19 (tracking −0.45), h3 14; strong 590, primary 600, session title 13/1.35 at 480 (selected 560), subtitle 11.5 at 400 with 3 px above. Inspector rows 12.5, task line-height 1.48. Eyebrow 10.5/630 with 1.1 px tracking; **not** a body or status style.
- Row gap 8; base button minimum 29, padding 5×8, radius 6 (primary 7); search minimum 33, inset 9, radius 7; head minimum 46, inset 13; mode and tab bars minimum 39; section minimum 34, gap 7; card padding 14, radius 9; footer minimum 48. Icons 16, stroke 1.6; section glyphs 14. Dialog width 530, radius 14, border `#414959`, shadow `0 28px 95px #0009, 0 3px 18px #0006`, backdrop `#02040a9c` with 3 px blur. Desk radius 12, shadow `0 12px 30px #0002`.
- Phone Study 03: 15/1.45 system sans, `#11151c` canvas, `#191f28` tray, `#2d3541` line, `#edf1f7` ink, `#a1afc2` support, `#9bc6ff` accent. Peek: 16 px top corners, 47 px handle, `0 -9px 17px #080b102b` shadow. Keep the peek/full Inspector, separate drafts, safe areas and tap alternatives to drags. Do not copy the demo frame or its sub-44 px targets.

Normalize to these **product defaults** (logical points on Mac, CSS px on web). Font metrics and text scaling win over fixed boxes. Use the system UI face; keep code, paths where alignment matters and terminal output in the configured mono face. Never shrink a status to fit.

| Role | Desktop size / line | Touch size / line | Weight |
|---|---|---|---|
| Surface title, once | 18 / 24 | 20 / 28 | semibold 600, −0.4 px tracking |
| Section or row title | 13 / 18 | 15 / 22 | medium 500, section semibold 600 |
| Body, field label, control | 13 / 18 | 15 / 22 (input 16 / 24) | regular 400, primary 600 |
| Supporting text, tabular meta | 11.5–12 / 16–17 | 13 / 18 | regular 400 |

- Space scale: 0, 4 (siblings), 8 (controls), 12 (row/card inset), 16 (panel inset), 24 (sections), 32 (large breaks). Hairlines 1, indicator 2. Radii `radius.sm` 4 (badge), `radius.md` 6 (control/row/menu item), `radius.lg` 10 (card/menu/popover), `radius.xl` 14 (dialog/desk). Pills round to half height. No nested outlines for decoration.
- Desktop minimums: dense toolbar 28, default button 30, field/search 32, header 46/48, two-line row 48. Touch **44×44 minimum hit area**, two-line row 56+, 48 header/footer minimum. Grow vertically or wrap actions; do not overlap hit areas. Keep the primary and dismissal reachable above the keyboard and inside safe areas in either orientation.
- Use one chrome scale: Settings → Appearance → Text size (not Terminal and editor text) drives native UI font metrics; web honors browser zoom and the user’s base font size. Derive kit minimums and padding from the same scale as text. Allow fit-height rows, wrapping and toolbar overflow; verify 100%, 130% and 150% without clipping or shrinking touch targets.
- Align leading icons in one column, centered on the first text line; 14 dense, 16 standard, 20 touch. Align titles, baselines and trailing counts across rows. Preserve status and trailing actions before truncating titles. Shorten paths in the middle; reveal the full value on focus and hover, or in touch detail.

## Semantic palette and elevation

Use the names below, not hex in components. The eight palettes live together in [the four themes](../../window/defaults/themes/); `dark` and `light` have identical roles, including overlays. Existing semantic names are reused. Short Study aliases are for migration, not a second palette.

| Role | Token | Use |
|---|---|---|
| Canvas / rail / panel | `bg_app` / `bg_sidebar` / `bg_panel` | Level 0; attached planes, subtle separator, no shadow. Canvas matches `term.bg`. |
| Field | `bg_field` | Recessed, strong boundary where needed, no shadow. |
| Raised | `bg_elevated` | Level 1; card or secondary button, 1 px subtle line, no floating shadow. |
| Overlay | `bg_overlay` | Level 2 menu/popover: strong edge, short `shadow`; level 3 modal: deeper shadow plus `scrim` behind. Native may approximate blur with an offset underlay. No modal scrim for menus. |
| Primary / secondary / tertiary | `text` / `text_secondary` / `text_muted` | Title and value / supporting sentence / timestamp. Selection keeps readable ink. |
| Disabled / on primary | `text_disabled` / `text_on_accent` | Inactive control only / on `accent` fill only. Explanations are not disabled. |
| Subtle / strong / focus | `border` / `line_strong` / `focus` | Divider / required control outline / keyboard ring. |
| Action / selection | `accent` / `sel` | Primary action, small edge or underline / quiet selected fill. `selection` is text selection, not a row. |
| Elevation | `shadow` / `scrim` | Floating underlay / modal backdrop. |
| Motion | `motion.fast` / `motion.base` / `motion.sheet` | 120 / 160 / 200 ms, respectively. |
| Transient | `hover` / `pressed` | Overlays on existing fill, not replacements. |
| Working / waiting / question | `running` / `waiting` / `question` | Cool activity / amber real wait / information, not an inferred wait. |
| Error / success / offline | `error` / `done` / `offline` | Red failure or destructive intent / positive outcome / neutral disconnected. |
| Atlas / Dry Dock | `atlas_accent` / `dock_accent` | Violet / teal identity only. Use corresponding `_bg`, `_line`, `_sel` for these destinations, not job or tool summaries. |

Palette anchors (canvas · rail · action · selected), dark then light; **do not** derive a light variant by opacity or inversion:

| Theme | Dark | Light |
|---|---|---|
| Study 06 | `111419 181c22 9dcaff 24364f` | `ffffff f6f7f9 1747ad d5e2f7` |
| Ghostty | `282c34 1c2027 a9d2ff 2d4058` | `ffffff f2f5f9 264f88 dbe7f7` |
| Graphite | `17171a 1e2025 a5c3ff 293b55` | `fafafa f1f3f6 20489f d6e2fb` |
| Warm | `1b1815 241f1b ffb88b 503428` | `fbf8f3 f5eee4 843617 f0d8c8` |

WCAG AA: target **≥4.5:1** for all readable text, including supporting, status, placeholder, selected title/subtitle and on-accent. **≥3:1** for necessary outlines, focus and meaningful glyphs against adjacent colors. Check actual composited pairs, not just swatches. Disabled controls are exempt, not their explanation. When a state color cannot carry readable text on a tint, use primary ink and a colored glyph. Never rely on color alone.

### Composited contrast minima (ratios to 1)

Minimum across the six surfaces and selection, Atlas and Dock planes, including the resting,
hovered and pressed states. Status and action inks include the 6% badge wash. Focus and
required outlines exclude decorative dividers. Terminal tests include normal and selected text;
ANSI covers the twelve chromatic foregrounds on the canvas, not arbitrary terminal color pairs.
Editor includes comments, line numbers, syntax and diff marks over the canvas, current line,
find and selection washes. Values are rounded for display; tests compare unrounded ratios.

| Appearance | Text incl. muted | Status/action | On primary | Focus/line | Terminal | Editor | ANSI |
|---|---:|---:|---:|---:|---:|---:|---:|
| study06 dark | 4.61 | 4.63 | 11.11 | 3.82 | 11.06 | 5.05 | 6.21 |
| study06 light | 5.06 | 4.77 | 8.26 | 3.52 | 10.88 | 5.38 | 4.93 |
| ghostty dark | 4.75 | 4.58 | 10.51 | 3.99 | 9.68 | 4.73 | 5.23 |
| ghostty light | 5.15 | 4.93 | 8.21 | 3.31 | 6.76 | 5.25 | 4.59 |
| graphite dark | 4.63 | 4.54 | 10.68 | 3.74 | 7.28 | 4.64 | 6.02 |
| graphite light | 5.13 | 4.69 | 8.44 | 3.29 | 11.44 | 5.64 | 4.81 |
| warm dark | 4.79 | 4.53 | 10.99 | 3.14 | 7.85 | 4.56 | 5.41 |
| warm light | 5.52 | 4.81 | 8.33 | 3.59 | 9.40 | 5.55 | 4.70 |

The bundled Lua files are canonical for shared chrome, editor (syntax, gutter, diffs,
selection and match treatments) and terminal colours (including all sixteen ANSI slots).
Only terminal or syntax colours not defined in Lua, such as the extended terminal cube,
are native-owned. The web build (`cd web && npm run check`) checks the mirrored constants
in `src/theme.odin` and `src/core/term_palette.odin` against each Lua variant **before**
generating the CSS and xterm tables. A mismatch reports the variant, token and both values.

See `w15_alternate_look_small_text_contrast` for the interaction/selection sweep. The checks
are for the shipped palette pairs, not arbitrary user overrides or mod-defined combinations.

## Interaction and navigation

| Signal | What changes |
|---|---|
| Project mode | Quiet selected button fill. Never a second tab underline. |
| Active tab | 2 px bottom underline. Clicking Context reveals active details even when already open; only the Inspector toggle hides them. |
| Selected list row | Quiet fill plus 2 px leading edge. Keep title and metadata positions stable. |
| Hover | Pointer only, local wash over the base fill; no relayout. Compact needs tap or row-menu access to every hover affordance. |
| Press | Immediate stronger wash on down, release or cancel clears it. Do not wait for a round trip. Preserve primary contrast. |
| Keyboard focus | 2 px ring with contrasting separation on filled controls. Keep visible on a selected item; never move selection just to indicate focus. |
| Disabled | Neutral ink and quiet surface; no hover, press, focus stop or dispatch. Explain why nearby. |
| Loading | Preserve size, disable only duplicate submissions, name the operation, announce changes politely. Keep last good content, caret, selection, scroll and focus during refresh. |

Ease out hover in 120 ms; switches/reveal 160 ms; sheet motion at most 200 ms, ease-out (`cubic-bezier(.2,.7,.2,1)`). Press and focus start at 0 ms. No endless decorative motion. Reduce Motion (macOS or Deckhand setting, web `prefers-reduced-motion`) snaps to the final state: no fade, slide or pulse. Do not keep scheduling frames when idle.

## Patterns

- **Buttons.** One primary per decision, at the end. Secondary is a raised alternative, quiet a low-priority action, danger red ink for loss or interruption, never default accent. Icon-only is a presentation, not an intent: require an accessible verb and target, e.g. “More actions for Nightly”; expose the name on focus and hover. Avoid icon-only destructive decisions. Every kit control requires `label`, including `icon_button`. Expose role and `aria-label` on web and a name tooltip on native. **Tracked gap: native AX** — the Clay tree does not expose a per-control NSAccessibility hierarchy to VoiceOver. A tooltip is not a substitute; verify the AX tree separately when that bridge lands.
- **Rows.** Stable logical key. Optional icon, title over secondary, trailing meta then glyph + status. Separate sibling menu; never nest a button in a button. Keep search/filters and machine groups still as counts change. At narrow widths show All, Needs you, Working, Filters; keep Waiting, Pinned and active filter discoverable. Critical notices stay visible.
- **Sections, facts and cards.** One heading per surface. Section header is a quiet label, optional count and trailing action. Key–value rows use a shared label column, values wrap or stack. Use a neutral card for a bounded set of related facts, not every line. A status pill always has a glyph and short text, never a colored dot alone.
- **Fields.** Permanent label, value, help and local error in reading order. Keep entered text and focus on failure; state what to correct. Read-only lists first; expand only the edited row, with Cancel then Save. Escape cancels that edit before dismissing its parent.
- **Feedback.** Empty: “No jobs yet” + “New job…” if available. Filtered: “No matching jobs” + “Clear filters”. First load: “Loading jobs…”; refresh: retain rows. Error: “Couldn’t load jobs” + reason + “Retry” when real. Unavailable: “Output unavailable” + reason or “Open shell”; not “No output yet” unless actually empty. Host-only: “Open this folder at your Mac · <host>” with reason, not an enabled dead end. Never fabricate host, progress or content.
- **Menus and toolbars.** Group related commands, align labels and right-hand shortcuts, separate destructive actions last. Context menu operates on its named target; also provide a named menu button. Support arrows, Enter, Escape and focus return. Toolbars keep stable order, one grouped navigation level and overflow for secondary actions; no disappearing keyboard-only commands.
- **Dialogs and sheets.** One title, accessible × via the dialog dismissal contract, scrollable content, stable footer with Cancel then the specific primary verb. Enter acts only where unambiguous. Restore focus to the invoker. Preserve host confirmation and non-dismissible flows. Launch order: project + machine, harness, account, flags, then Start; persistent changes are separate.
- **Open in IDE is navigation.** By user decision it stays beside Projects and Chats in the Bridge (including the short icon strip and phone drawer). It returns to saved work, so the single **New…** entry for creation does not replace it. Both routes open the same chooser.
- **Skipper is the brand, not a second Atlas.** Show the untinted [app tile](../../assets/icon/deckhand.svg) once: 64 px at Welcome, Setup (instead of Welcome underneath) or pairing; 126 px at the device handoff gate (hide at heights ≤520 px). The expanded phone navigator alone uses a 26 px [small mark](../../assets/icon/Mark.svg) on dark or the tile on light. No mascot in session headers, empty panes, status, approvals or errors. On the empty desk offer New session, Open in IDE… and New chat, then recent work or a short explanation; preserve saved pane geometry.

### Native accessibility boundary

`dh_mac_init` in `src/native/platform_macos.m` attaches input-method callbacks to a
single Sokol content `NSView`. The desk is drawn by Clay, not a hierarchy of AppKit
controls. `NSTextInputClient`, keyboard navigation, named tooltips and web ARIA labels
**do not expose the native desk to VoiceOver**. There is no per-control AX tree today.

A bridge needs a stable `NSAccessibilityElement` for each actionable or labelled IR node.
Use the IR's role, full semantic name (not the elided drawing), value and state. Resolve
frames after layout in screen coordinates, intersecting the same clip chain as hit testing.
`UI_Tree_State.items` in `src/ui_tree.odin` is rebuilt each layout: retain node IDs, not
its pointers. Revalidate against the current generation, visibility, modal scope and
provider before routing an AX action through normal focus and activation. Never synthesize
an approval or bypass a disabled action. Reconcile additions and removals, synchronize
keyboard and AX focus, and notify changes to layout, focus, values and live status.

Acceptance requires inspecting the **running** app's AX hierarchy and using VoiceOver to
navigate, edit and activate controls, including focus return after menus, dialogs and
reloads. Confirm that clipped, removed and background-modal items cannot be invoked.
Passing IR, keyboard, screenshot or browser accessibility checks alone does not qualify.

**Status:** a known gap in this release. Native VoiceOver support is scheduled as its own
work after the release (user decision, 2026-12-15); release notes list it as a limitation.

## Words and icons

| Label | Evidence required |
|---|---|
| Working | Active work reported, not just a live process. |
| Waiting for you | Execution really waits on the user. Count separately: “1 working · 1 waiting”. |
| Question | A request for input. May coexist with Working. |
| Approval | Explicit permission decision. Never infer from a question; protected host UI owns the answer. |
| Error | A reported failure; identify the failed operation. |
| Blocked | Confirmed impediment, with reason. Not shorthand for any open item. |
| Ready | Available to accept work. |
| Idle | No active work reported by an idle agent. |
| Stopped | Confirmed end of execution. Not a closed view or paused schedule. |
| Offline | Connection unavailable, not proof a remote process stopped. |

Separate **process** (e.g. “Process: Running”), **activity** and **attention**. Keep Draft beside the task. Unknown stays “Unknown” or “Not reported”, never zero, Ready, connected or a guessed percentage. “Enabled for this project” does not mean loaded. Name the active agent; label session-wide fallbacks.

| Glyph | Meaning |
|---|---|
| Plus / open folder / chat bubble | Create / open folder / chat |
| Triangle / square / pause bars | Start or resume execution / stop execution / pause future starts (label “Pause job”) |
| × / trash | Close or dismiss a view / delete data |
| Chevron right / down | Collapsed / expanded disclosure |
| Magnifier / ellipsis / sliders | Search / more actions / settings |
| Right pane / left pane | Toggle Inspector / toggle navigator |
| Activity mark / hourglass / question mark / shield | Working / waiting / question / permission |
| Check / error mark / disconnected link | Success / error / offline |
| Atlas mark / anchor | Atlas / Dry Docks |

Use sentence case and verb + object. “Stop run” affects this execution; “Pause job” and “Resume job” control future starts. Pausing also holds later steps of a running job without interrupting its current step. “Close tab…” is not Stop. Use a single ellipsis when further input or confirmation is needed before the named action completes, not for immediate actions or ordinary navigation. Confirmations name target and consequence. No “not implemented” buttons, unsupported Pause, fake log, or disabled copy masquerading as a link. Keep supported Steer and Message separate from Mac-only answers.

## Shared kit and migration

**Choose the mix (c).** Ship pure Lua as read-only `ui.kit` through the public UI API. Install once when each UI VM is created (bundled and untrusted VM per generation, **not** a VM per row). No filesystem imports, `require`, shared mutable defaults or browser Lua. `ui.use` and `ui.slot` still compose independently owned components, not utility functions. A helper returns ordinary nodes: same keys, events, trust, inspection, patching and validation as handwritten Lua. No new authority, core commands or native approval facsimiles.

Lua alone cannot know local pointer timing, OS motion preferences or final focus geometry. Keep these, theme resolution and elevation on existing primitives in Odin and TS. Conversely, implementing every card or empty state twice adds wire kinds and invites drift. Keep composition in one place, helpers stateless, no extra wrapper per simple control, and no Lua invocation per hover frame. Measure repeated busy-fixture frames before/after, separating VM setup from steady state. Ship `ui/deckhand/kit.lua` as part of the watched bundled package. Reload kit and components transactionally across both VMs, without a host rebuild. Mods consume, never replace, the bundled kit. Keep last-good generation, bad-file isolation, safe mode and host recovery independent of the kit. Version with `ui.api`; pre-1.0 changes go in `ui/api.lua` and [UI-API.md](../UI-API.md) together.

**Baseline:** lexical survey of all 41 component files at `22b8e9a7` (assignment prefixes, not runtime counts): `bg` 360, `fg` 230, `tone` 627, `radius` 128, `pad` 446, `h` 402, `weight` 230. `muted`/`secondary` account for 332/107 tones, `hi` for 99 foregrounds, `radius.md` for 115 radii, semibold for 138 weights. Heights 25/26/27/28/29/30 alone occur 254 times. Replace intent, not just literals:

| Today | Move to `ui.kit` | First owners |
|---|---|---|
| `hi` + `text_on_accent`; `pop` + fixed height; red text; unnamed icons | `button` with intent or named `icon_button` | Desk, Inspector, Pages |
| Grow button + copy column + hand-painted `sel`; separate badges | `list_row` with `selected`, `status`; `ui.tab` for actual tabs | Desk, Launch, IDE |
| Bold title, repeated muted key/value pairs, blue summary blocks | `section`, `key_value`, neutral `card` | Inspector, Pages, Settings |
| `bg_field` and remote toast, repeated empty text | `field` with help/error; `feedback` for empty, loading, failed, unavailable and Mac-only | Settings, Launch |
| Row of tiny buttons with custom gaps, ad hoc popup items | `toolbar`, `menu` and `menu_item` | IDE, Desk, Pages |
| Bespoke title, second ×, early Save/Start and fixed actions | `dialog` with `toolbar` footer; same order on a sheet | Launch, Settings, Pages |

Retire Study aliases after the six lanes and example mods have migrated: `bg/rail/pop/line` → `bg_app/bg_sidebar/bg_elevated/border`, `fg/muted/hi` → `text/text_secondary/accent`, `green/warm/purple` → `done/waiting/atlas_accent` where semantically appropriate. Keep `sel` for row selection. Remove alias mappings, API entries and compatibility styles together.

Migrate one keyed region at a time. Keep commands, selection, shortcuts, dismissal and authority intact. Remove redundant screen CSS and literals only when the kit owns that case. P1 demonstrates welcome and Inspector job presentation; P2 owns the workflows and audit findings. Verify the same data under all eight appearances, narrow and 130%/150% text, keyboard and touch, with local state preserved across updates.
